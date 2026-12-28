//! Fixed imports are build inputs, never a guest lookup service.
use super::{check_text, file_stem, limited_input};
use crate::game::{self, Game};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::ops::Range;
use std::path::Path;

type Import<'a> = (&'a str, &'a str, usize);

/// A temporary view for the upstream analyzer only. Its resolver understands
/// relative requires, while the Game receives only the linker's factories.
pub struct AnalysisFile {
    pub name: String,
    pub text: String,
    header: usize,
    inserted: Vec<usize>,
}

impl AnalysisFile {
    fn new(name: &str, source: &str, header: usize, imports: &[Import<'_>]) -> Self {
        let mut lines = source.split_inclusive('\n');
        let mut text: String = lines.by_ref().take(header).collect();
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        let mut inserted = Vec::new();
        let module = name != "main.luau";
        if module {
            // Match v[slot] = factory(...). Parentheses select one result,
            // including nil when a module runs only for its side effects.
            text.push_str("return ((function(...)\n");
            inserted.push(1);
        }
        // Prefix all stems so even a Game module named init is a regular file.
        for (alias, id, line) in imports {
            inserted.push(*line);
            writeln!(text, "local {alias} = require(\"./ax-{id}\");").unwrap();
        }
        text.extend(lines);
        if module {
            text.push_str("\nend)())\n");
        }
        Self {
            name: name.to_owned(),
            text,
            header,
            inserted,
        }
    }

    pub fn location(&self, line: usize, column: usize) -> (usize, usize) {
        if line <= self.header {
            (line, column)
        } else if let Some(at) = self.inserted.get(line - self.header - 1) {
            (*at, 1)
        } else {
            (line - self.inserted.len(), column)
        }
    }
}

fn imports<'a>(
    name: &str,
    source: &'a str,
    header: &str,
    optional_header: bool,
    analysis: Option<&mut Vec<AnalysisFile>>,
) -> Result<Vec<Import<'a>>, String> {
    // Admit text first, then diagnose declarations before any uses in the body.
    check_text(source.as_bytes(), 0)
        .map_err(|_| format!("{name}:1: expected nonempty text, not bytecode"))?;
    // A plain entry needs no declaration scan. The compiler worker applies
    // the same whole-chunk source policy before emitting any bytecode.
    let last = match source.rfind("--@") {
        Some(i) => i + 3,
        None if optional_header => {
            if let Some(files) = analysis {
                files.push(AnalysisFile::new(name, source, 0, &[]));
            }
            return Ok(Vec::new());
        }
        None => 0,
    };
    let mut names = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let mut edges = Vec::new();
    // Most files declare imports at the top. A large data table below
    // them needs no comment slots. The parser still sees the entire chunk.
    let mut comments = vec![0; source[..last].lines().count().max(1)];
    let status = game::source::parse_profile(source, &mut comments, header != GAME);
    for (index, (line, column)) in source.lines().zip(comments).enumerate() {
        let standalone = column as usize == line.len() - line.trim_ascii_start().len() + 1;
        let line = line.trim_ascii();
        let mut parts = line.split_ascii_whitespace();
        let directive = parts.next().filter(|_| standalone);
        let at = index + 1;
        if index != 0 && directive == Some("--@module") {
            return Err(format!(
                "{name}:{at}: unexpected --@module; declare it only on line 1"
            ));
        }
        if index == 0 && (!optional_header || directive == Some("--@module")) && line != header {
            return Err(format!(
                "{name}:1: expected {header}; check role and API revision"
            ));
        }
        if directive != Some("--@import") {
            continue;
        }
        let (Some(alias), Some(id), None) = (parts.next(), parts.next(), parts.next()) else {
            return Err(format!("{name}:{at}: use --@import name ID"));
        };
        // Only the ID names a file. Admit one token for the generated parameter
        // and let Luau enforce its grammar and Game's reserved names.
        if !alias
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || game::check_source(&format!("return function({alias}) end")).is_err()
        {
            return Err(format!(
                "{name}:{at}: invalid import binding, use one Game identifier such as drawTank"
            ));
        }
        if !file_stem(id) {
            return Err(format!(
                "{name}:{at}: the import ID must be a regular root file stem"
            ));
        }
        if !names.insert(alias) || !ids.insert(id) {
            return Err(format!(
                "{name}:{at}: ambiguous import {alias} {id}; use each name and ID once"
            ));
        }
        edges.push((alias, id, at));
    }
    // Each factory body must be a complete chunk on its own. Compile the
    // actual joined program once, including its generated parameters.
    let preamble = status.map_err(|error| {
        let reason = match error {
            // Ask the bounded compiler for its detailed syntax diagnostic.
            game::source::Rejection::Syntax(_) => game::validate_entry(source)
                .err()
                .unwrap_or_else(|| error.to_string()),
            _ => error.to_string(),
        };
        format!("{name}:{reason}")
    })?;
    if let Some(files) = analysis {
        files.push(AnalysisFile::new(name, source, preamble, &edges));
    }
    Ok(edges)
}

/// Authored lines only. Generated factory headers and calls have no source
/// address, and no module names or paths are added to the ROM.
#[derive(Clone)]
pub struct SourceMap(Vec<(Range<usize>, String)>);

impl SourceMap {
    pub fn location(&self, line: usize) -> Option<(&str, usize)> {
        self.0.iter().find_map(|(lines, file)| {
            lines
                .contains(&line)
                .then(|| (file.as_str(), line - lines.start + 1))
        })
    }
}

struct Factory {
    lines: Range<usize>,
    file: String,
    chain: String,
    imports: Vec<(String, usize)>,
}

#[derive(Default)]
struct Linker<'a> {
    analysis: Option<&'a mut Vec<AnalysisFile>>,
    limit: usize,
    chain: Vec<String>,
    slots: BTreeMap<String, usize>,
    original: usize,
    factories: String,
    origins: Vec<Factory>,
    calls: String,
}

impl Linker<'_> {
    fn diagnostic(&self, error: &str) -> Option<String> {
        let (line, reason) = error.strip_prefix("linked entry:")?.split_once(':')?;
        let line = line.parse::<usize>().ok()?;
        for factory in &self.origins {
            if line < factory.lines.start - 1 || line >= factory.lines.end {
                continue;
            }
            let mut offset = line + 1 - factory.lines.start;
            if offset == 0 {
                // Parameters share one generated line. Count only authored imports.
                let mut imports = factory.imports.iter();
                let (allocation, limit) = reason
                    .split_once("allocate ")?
                    .1
                    .split_once(": exceeded limit ")?;
                offset = if allocation.ends_with(" registers") {
                    // Aggregate failure: point to the first import beyond Luau's reported limit.
                    imports.nth(limit.parse().ok()?)?.1
                } else {
                    imports.find(|(alias, _)| alias == allocation)?.1
                };
            }
            return Some(format!(
                "{} -> {}:{offset}:{reason}",
                factory.chain, factory.file
            ));
        }
        None
    }

    fn visit<'s>(
        &mut self,
        read: &mut impl FnMut(&str, usize) -> Result<Cow<'s, str>, String>,
        id: &str,
        source: &str,
        edges: Vec<Import<'_>>,
        header: &str,
    ) -> Result<usize, String> {
        let mut params = Vec::new();
        let mut args = Vec::new();
        let mut declarations = Vec::new();
        for (alias, dep, line) in edges {
            declarations.push((alias.to_owned(), line));
            let slot = if let Some(&slot) = self.slots.get(dep) {
                slot
            } else {
                if self.chain.iter().any(|ancestor| ancestor == dep) {
                    return Err(format!("{dep}: cycle; remove the back edge"));
                }
                // Bound native recursion and diagnostic length, not the number of siblings.
                if self.chain.len() >= 32 {
                    return Err("flatten the import chain to at most 32 files".into());
                }
                self.chain.push(dep.to_owned());
                let name = format!("{dep}.luau");
                let text = read(dep, self.limit.min(Game::COMPILER_INPUT - self.original))?;
                self.original += text.len();
                let edges = imports(&name, &text, header, false, self.analysis.as_deref_mut())?;
                let slot = self.visit(read, dep, &text, edges, header)?;
                self.chain.pop();
                slot
            };
            params.push(alias);
            args.push(format!("v[{slot}]"));
        }
        let slot = self.slots.len() + 1;
        self.slots.insert(id.to_owned(), slot);
        // Like guestChunk(), each chunk sees zero varargs. Imports are named parameters.
        params.push("...");
        writeln!(
            self.factories,
            "function({})\n{source}\nend,",
            params.join(",")
        )
        .unwrap();
        // The first two lines declare f and open the first function. Between
        // sources the linker closes one function and opens the next.
        let first = self.origins.last().map_or(3, |prev| prev.lines.end + 2);
        self.origins.push(Factory {
            lines: first..first + source.split('\n').count(),
            file: format!("{id}.luau"),
            chain: self.chain.join(" -> "),
            imports: declarations,
        });
        writeln!(self.calls, "v[{slot}]=f[{slot}]({})", args.join(",")).unwrap();
        Ok(slot)
    }
}

pub(super) fn link(
    project: &Path,
    limit: usize,
    analysis: Option<&mut Vec<AnalysisFile>>,
) -> Result<(String, usize, usize, SourceMap), String> {
    link_entry(project, "main", GAME, limit, analysis)
}

const GAME: &str = "--@module game 1";
pub(super) const TEXTURE: &str = "--@module texture 1";

pub(super) fn link_entry(
    project: &Path,
    root: &str,
    header: &str,
    limit: usize,
    analysis: Option<&mut Vec<AnalysisFile>>,
) -> Result<(String, usize, usize, SourceMap), String> {
    link_from(
        root,
        header,
        limit,
        analysis,
        |id, limit| {
            limited_input(project, &format!("{id}.luau"), limit)
                .map(Cow::Owned)
                .map_err(|e| e.detail)
        },
        game::validate_entry,
    )
}

// The project and a closed cartridge use the same imports, traversal and
// factory numbering. A cartridge reader supplies only its own module table.
pub(super) fn link_from<'s, T>(
    root: &str,
    header: &str,
    limit: usize,
    mut analysis: Option<&mut Vec<AnalysisFile>>,
    mut read: impl FnMut(&str, usize) -> Result<Cow<'s, str>, String>,
    validate: impl FnOnce(&str) -> Result<T, String>,
) -> Result<(String, usize, T, SourceMap), String> {
    if !file_stem(root) {
        return Err("expected a module ID".into());
    }
    let name = format!("{root}.luau");
    let limit = limit.min(Game::COMPILER_INPUT);
    let source = read(root, limit)?;
    // Only a Game entry may omit its module header.
    let edges = imports(
        &name,
        &source,
        header,
        header == GAME,
        analysis.as_deref_mut(),
    )
    .map_err(|e| format!("{root}: {e}"))?;
    let original = source.len();
    if edges.is_empty() {
        let compiled = validate(&source).map_err(|e| format!("{root}: {name}:{e}"))?;
        let map = SourceMap(vec![(1..1 + source.split('\n').count(), name)]);
        return Ok((source.into_owned(), original, compiled, map));
    }
    let mut linker = Linker {
        analysis,
        limit,
        chain: vec![root.to_owned()],
        factories: "local f={\n".into(),
        original,
        ..Default::default()
    };
    let entry = linker
        .visit(&mut read, root, &source, edges, header)
        .map_err(|e| format!("{} -> {e}", linker.chain.join(" -> ")))?;
    // Neither local is in scope inside the factories. Only explicit arguments
    // cross module boundaries. Values and closure cells stay in the calling VM.
    let footer = format!("return v[{entry}]\n");
    let locals = "}\nlocal v={}\n";
    let length = linker.factories.len() + locals.len() + linker.calls.len() + footer.len();
    if length > Game::COMPILER_INPUT {
        return Err(format!("{name}: linked code exceeds the resident budget"));
    }
    let mut linked = std::mem::take(&mut linker.factories);
    linked.reserve_exact(length - linked.len());
    linked.push_str(locals);
    linked.push_str(&linker.calls);
    linked.push_str(&footer);
    let compiled = validate(&linked).map_err(|message| {
        let error = format!("linked entry:{message}");
        linker.diagnostic(&error).unwrap_or(error)
    })?;
    let map = SourceMap(
        linker
            .origins
            .into_iter()
            .map(|f| (f.lines, f.file))
            .collect(),
    );
    Ok((linked, linker.original, compiled, map))
}

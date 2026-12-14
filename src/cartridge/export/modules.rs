//! Fixed imports are build inputs, never a guest lookup service.
use super::{check_text, input, limited_input, trackers, valid_id};
use crate::game::{self, Game};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::Path;

fn validate(name: &str, source: &str) -> Result<usize, String> {
    for (index, line) in source.split_inclusive('\n').enumerate() {
        game::source::check_chunk(line, true).map_err(|_| {
            format!(
                "{name}:{}: use Game syntax without runtime imports or dynamic code",
                index + 1
            )
        })?;
    }
    game::compiler()
        .compile(source)
        .map(|code| code.len())
        .map_err(|error| match error {
            mlua::Error::SyntaxError { message, .. } => format!(
                "{name}:{}",
                message
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(200)
                    .collect::<String>()
            ),
            _ => format!("{name}:1: compilation failed"),
        })
}

fn imports<'a>(
    name: &str,
    source: &'a str,
    header: &str,
    root: bool,
) -> Result<Vec<(&'a str, &'a str)>, String> {
    // Admit text first, then diagnose declarations before any uses in the body.
    check_text(source.as_bytes(), 0)
        .map_err(|_| format!("{name}:1: expected nonempty text, not bytecode"))?;
    let mut names = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let mut edges = Vec::new();
    for (index, line) in source.lines().enumerate() {
        let line = line.trim_ascii();
        let mut parts = line.split_ascii_whitespace();
        let directive = parts.next();
        let at = index + 1;
        if index != 0 && directive == Some("--@module") {
            return Err(format!(
                "{name}:{at}: unexpected --@module; declare it only on line 1"
            ));
        }
        if index == 0 && (!root || directive == Some("--@module")) && line != header {
            return Err(format!(
                "{name}:1: expected {header}; check role and API revision"
            ));
        }
        if directive != Some("--@import") {
            continue;
        }
        let alias = parts.next().unwrap_or_default();
        let id = parts.next().unwrap_or_default();
        if !valid_id(alias)
            || alias.contains('-')
            || !trackers::filename(&format!("{id}.luau"), &["luau"])
            || parts.next().is_some()
        {
            return Err(format!(
                "{name}:{at}: use --@import name ID with a regular root file stem"
            ));
        }
        // Check the generated parameter here, while its original location is known.
        if validate(name, &format!("return function({alias}) end")).is_err() {
            return Err(format!(
                "{name}:{at}: invalid import binding '{alias}'; choose a Game identifier"
            ));
        }
        if !names.insert(alias) || !ids.insert(id) {
            return Err(format!(
                "{name}:{at}: ambiguous import {alias} {id}; use each name and ID once"
            ));
        }
        edges.push((alias, id));
    }
    Ok(edges)
}

#[derive(Default)]
struct Linker {
    chain: Vec<String>,
    slots: BTreeMap<String, usize>,
    original: usize,
    factories: String,
    origins: Vec<(usize, String)>,
    calls: String,
}

impl Linker {
    // Keep factory boundaries off-ROM. Only walk the emitted text on failure.
    fn diagnostic(&self, error: &str) -> Option<String> {
        let (line, reason) = error.strip_prefix("linked entry:")?.split_once(':')?;
        // The first factory starts on line two, after `local f={`.
        let mut offset = line.parse::<usize>().ok()?.checked_sub(2)?;
        let mut start = 0;
        for (end, origin) in &self.origins {
            let factory = &self.factories[start..*end];
            start = *end;
            let lines = factory.lines().count();
            if offset >= lines {
                offset -= lines;
                continue;
            }
            // The closing `end,` has no authored location.
            if offset == lines - 1 {
                return None;
            }
            if offset == 0 {
                // Parameters share one generated line. Count only authored imports.
                let mut imports = factory.lines().enumerate().filter_map(|(at, line)| {
                    let mut words = line.split_ascii_whitespace();
                    (words.next()? == "--@import").then_some((at, words.next()?))
                });
                let (allocation, limit) = reason
                    .split_once("allocate ")?
                    .1
                    .split_once(": exceeded limit ")?;
                offset = if allocation.ends_with(" registers") {
                    // Aggregate failure: point to the first import beyond Luau's reported limit.
                    imports.nth(limit.parse().ok()?)?.0
                } else {
                    imports.find(|&(_, alias)| alias == allocation)?.0
                };
            }
            return Some(format!("{origin}:{offset}:{reason}"));
        }
        None
    }

    fn visit(
        &mut self,
        project: &Path,
        id: &str,
        source: &str,
        edges: Vec<(&str, &str)>,
        header: &str,
    ) -> Result<usize, String> {
        let mut params = Vec::new();
        let mut args = Vec::new();
        for (alias, dep) in edges {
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
                let text = limited_input(project, &name, Game::COMPILER_INPUT - self.original)
                    .map_err(|e| e.detail)?;
                self.original += text.len();
                let edges = imports(&name, &text, header, false)?;
                // Each source must also parse independently: no closing a neighbour's scope.
                validate(&name, &text)?;
                let slot = self.visit(project, dep, &text, edges, header)?;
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
        self.origins.push((
            self.factories.len(),
            format!("{} -> {id}.luau", self.chain.join(" -> ")),
        ));
        writeln!(self.calls, "v[{slot}]=f[{slot}]({})", args.join(",")).unwrap();
        Ok(slot)
    }
}

pub(super) fn link(
    project: &Path,
    root: &str,
    header: &str,
) -> Result<(String, usize, usize), String> {
    let name = format!("{root}.luau");
    let source = input(project, &name)?;
    let edges = imports(&name, &source, header, true).map_err(|e| format!("{root}: {e}"))?;
    let compiled = validate(&name, &source)?;
    let original = source.len();
    if edges.is_empty() {
        return Ok((source, original, compiled));
    }
    if original > Game::COMPILER_INPUT {
        return Err(format!(
            "{name}: reduce linked source to the Player compiler allowance"
        ));
    }
    let mut linker = Linker {
        chain: vec![root.to_owned()],
        original,
        ..Default::default()
    };
    let entry = linker
        .visit(project, root, &source, edges, header)
        .map_err(|e| format!("{} -> {e}", linker.chain.join(" -> ")))?;
    // Neither local is in scope inside the factories. Only explicit arguments
    // cross module boundaries. Values and closure cells live in this Game heap.
    let linked = format!(
        "local f={{\n{}}}\nlocal v={{}}\n{}return v[{entry}]\n",
        linker.factories, linker.calls
    );
    if linked.len() > Game::COMPILER_INPUT {
        return Err(format!(
            "{name}: reduce linked source to the Player compiler allowance"
        ));
    }
    let compiled = validate("linked entry", &linked)
        .map_err(|error| linker.diagnostic(&error).unwrap_or(error))?;
    Ok((linked, linker.original, compiled))
}

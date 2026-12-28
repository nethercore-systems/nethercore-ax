//! Whole-chunk Game policy. The reader admits text, not executable code.
#[cfg(test)]
mod corpus;

use std::ffi::{CStr, c_char, c_void};
use std::fmt;

unsafe extern "C" {
    fn ax_parse(
        text: *const u8,
        size: usize,
        comments: *mut u32,
        lines: usize,
        header: *mut u32,
        reason: *mut *const c_char,
        reads: *mut u8,
        length: *mut usize,
        texture: bool,
        record: Option<unsafe extern "C" fn(*mut c_void, u32, u32, u32, u32, u32) -> bool>,
        output: *mut c_void,
        granted: Option<
            unsafe extern "C" fn(*const c_void, *const c_char, *const c_char, usize) -> bool,
        >,
        grants: *const c_void,
    ) -> i32;
}

// Take the profile from the real installer once in the isolated worker.
// Only the fully linked entry has lexical bindings for the imported names.
#[derive(Default)]
pub(super) struct Grants(std::collections::BTreeMap<Vec<u8>, Vec<Vec<u8>>>);

impl Grants {
    pub(super) fn texture() -> mlua::Result<Self> {
        let lua = mlua::Lua::new_with(mlua::StdLib::MATH, Default::default())?;
        let env = crate::cartridge::generation::texture_environment(&lua)?;
        let mut grants = Self::default();
        env.for_each::<String, mlua::Value>(|key, value| {
            let names = grants.0.entry(key.into_bytes()).or_default();
            if let mlua::Value::Table(t) = value {
                t.for_each::<String, mlua::Value>(|name, _| {
                    names.push(name.into_bytes());
                    Ok(())
                })?;
            }
            Ok(())
        })?;
        Ok(grants)
    }
}

unsafe extern "C" fn granted(
    grants: *const c_void,
    name: *const c_char,
    member: *const c_char,
    len: usize,
) -> bool {
    // SAFETY: ax_parse borrows the grant set and parser-owned names for this
    // call only. A literal index is length-delimited and may contain NUL.
    unsafe {
        let grants = &*grants.cast::<Grants>();
        grants
            .0
            .get(CStr::from_ptr(name).to_bytes())
            .is_some_and(|names| {
                member.is_null()
                    || names
                        .iter()
                        .any(|n| n == std::slice::from_raw_parts(member.cast::<u8>(), len))
            })
    }
}

#[derive(Debug)]
pub(crate) enum Rejection {
    Syntax(u32),
    Policy(u32, &'static str),
    Stopped,
}

impl fmt::Display for Rejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax(line) => write!(f, "{line}: invalid Game syntax"),
            Self::Policy(line, why) => write!(f, "{line}: {why}"),
            Self::Stopped => f.write_str("1: Game parser stopped"),
        }
    }
}

// Use the pinned parser's operand boundaries. Only the isolated compiler
// sees this expansion. Keep original line numbers, grouping, evaluation
// order and the single-result adjustment of a unary operand.
#[derive(Default)]
pub(super) struct Lengths {
    suffix: u32,
    edits: Vec<(u32, u32, bool)>,
}

unsafe extern "C" fn record(
    out: *mut c_void,
    suffix: u32,
    line: u32,
    col: u32,
    end: u32,
    column: u32,
) -> bool {
    // SAFETY: parse_with_reads supplies a unique live Lengths for this call.
    let ops = unsafe { &mut *out.cast::<Lengths>() };
    if ops.edits.try_reserve(2).is_err() {
        return false;
    }
    ops.suffix = suffix;
    ops.edits.extend([(line, col, true), (end, column, false)]);
    true
}

impl Lengths {
    pub(super) fn active(&self) -> bool {
        !self.edits.is_empty()
    }

    pub(super) fn lower(self, source: &str) -> Option<std::borrow::Cow<'_, str>> {
        if self.edits.is_empty() {
            return Some(source.into());
        }
        let mut edits = self.edits;
        edits.sort_unstable();
        let name = format!("__ax_len{}", self.suffix);
        // Bind the operation once. A helper defined on the first line of
        // Game source would also claim that line for every operand error.
        let prefix = format!("return function({name}, ...) ");
        let suffix = "\nend";
        let open = format!("({name}((");
        let close = ")))";
        let mut out = String::new();
        out.try_reserve_exact(
            source.len()
                + prefix.len()
                + suffix.len()
                + (open.len() + close.len() - 1) * (edits.len() / 2),
        )
        .ok()?;
        out.push_str(&prefix);
        let (mut line, mut start, mut from) = (0, 0, 0);
        for (row, col, begin) in edits {
            while line < row {
                start += source.get(start..)?.find('\n')? + 1;
                line += 1;
            }
            let pos = start + col as usize;
            out.push_str(source.get(from..pos)?);
            from = pos;
            if begin {
                if source.as_bytes().get(from) != Some(&b'#') {
                    return None;
                }
                out.push_str(&open);
                from += 1;
            } else {
                out.push_str(close);
            }
        }
        out.push_str(source.get(from..)?);
        out.push_str(suffix);
        Some(out.into())
    }
}

// Export needs real line comments even on failure: diagnose bad declarations
// before their uses. Return the last line of Luau's header directives so
// authoring tools can add local bindings without disabling --!strict.
pub(crate) fn parse(source: &str, comments: &mut [u32]) -> Result<usize, Rejection> {
    parse_profile(source, comments, false)
}

pub(crate) fn parse_profile(
    source: &str,
    comments: &mut [u32],
    texture: bool,
) -> Result<usize, Rejection> {
    parse_with_reads(source, comments, &mut [], texture, None, None).map(|(header, _)| header)
}

pub(super) fn parse_with_reads(
    source: &str,
    comments: &mut [u32],
    reads: &mut [u8],
    texture: bool,
    lengths: Option<&mut Lengths>,
    grants: Option<&Grants>,
) -> Result<(usize, usize), Rejection> {
    if source.len() > i32::MAX as usize
        || crate::cartridge::check_text(source.as_bytes(), 0).is_err()
    {
        return Err(Rejection::Syntax(1));
    }
    if let Some(index) = source.lines().position(|line| line.contains('\r')) {
        return Err(Rejection::Syntax(index as u32 + 1));
    }
    let mut reason = std::ptr::null();
    let mut header = 0;
    let mut length = reads.len();
    // SAFETY: ax_parse borrows these buffers only for the call, writes at
    // most comments.len() columns and reads.len() bytes, and catches C++ exceptions.
    let status = unsafe {
        ax_parse(
            source.as_ptr(),
            source.len(),
            comments.as_mut_ptr(),
            comments.len(),
            &mut header,
            &mut reason,
            reads.as_mut_ptr(),
            &mut length,
            texture,
            lengths.is_some().then_some(record),
            lengths.map_or(std::ptr::null_mut(), |s| std::ptr::from_mut(s).cast()),
            grants.map(|_| granted as _),
            grants.map_or(std::ptr::null(), |g| std::ptr::from_ref(g).cast()),
        )
    };
    match status {
        0 => Ok((header as usize, length)),
        i32::MIN => Err(Rejection::Stopped),
        n if n < 0 => Err(Rejection::Syntax(n.unsigned_abs())),
        _ if reason.is_null() => Err(Rejection::Stopped),
        n => {
            // SAFETY: the visitor returns only static, NUL-terminated messages.
            let why = unsafe { CStr::from_ptr(reason) }
                .to_str()
                .map_err(|_| Rejection::Stopped)?;
            Err(Rejection::Policy(n as u32, why))
        }
    }
}

pub fn check_source(source: &str) -> mlua::Result<()> {
    parse(source, &mut [])
        .map(|_| ())
        .map_err(|e| mlua::Error::runtime(e.to_string()))
}

#[test]
fn only_direct_literal_node_reads_can_narrow_the_catalog() {
    let reads = |source: &str| {
        let mut out = [0; 24];
        let (_, used) = parse_with_reads(source, &mut [], &mut out, false, None, None).unwrap();
        out[..used].to_vec()
    };
    assert_eq!(reads("ax.model(id, world)"), b"\0");
    assert_eq!(
        reads(r#"ax.nodes("cr\x61ne") ax.nodes([=[bay2]=])"#),
        b"\0crane\0bay2\0"
    );
    for source in [
        "local a = ax; a.nodes(id)",
        "local f = ax.nodes; f(id)",
        "return ax[key]('rig')",
        "return rawget(ax, 'nodes')",
        "return table.clone(ax).nodes",
        "return ax.nodes('hero'), ax.nodes(id)",
        "return ax.nodes('rig' .. which)",
        "return (ax.nodes)('hero')",
        "return ax:nodes('hero')",
        r#"return ax.nodes("bay\0002")"#,
        "return ax.nodes('a-literal-too-long-for-the-buffer')",
    ] {
        assert!(reads(source).is_empty(), "{source}");
    }
    assert!(
        parse_with_reads("return ax.nodes(", &mut [], &mut [0; 24], false, None, None).is_err()
    );
}

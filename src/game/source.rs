//! Whole-chunk Game policy. The reader admits text, not executable code.
#[cfg(test)]
mod corpus;

use std::ffi::{CStr, c_char};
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
    ) -> i32;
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

// Export needs real line comments even on failure: diagnose bad declarations
// before their uses. Return the last line of Luau's header directives so
// authoring tools can add local bindings without disabling --!strict.
pub(crate) fn parse(source: &str, comments: &mut [u32]) -> Result<usize, Rejection> {
    parse_with_reads(source, comments, &mut []).map(|(header, _)| header)
}

pub(super) fn parse_with_reads(
    source: &str,
    comments: &mut [u32],
    reads: &mut [u8],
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
        let (_, used) = parse_with_reads(source, &mut [], &mut out).unwrap();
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
    assert!(parse_with_reads("return ax.nodes(", &mut [], &mut [0; 24]).is_err());
}

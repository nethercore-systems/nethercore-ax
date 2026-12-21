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
    // SAFETY: ax_parse borrows these buffers only for the call, writes at
    // most comments.len() columns and catches all C++ exceptions.
    let status = unsafe {
        ax_parse(
            source.as_ptr(),
            source.len(),
            comments.as_mut_ptr(),
            comments.len(),
            &mut header,
            &mut reason,
        )
    };
    match status {
        0 => Ok(header as usize),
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

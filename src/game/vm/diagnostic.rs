//! A paired developer run can retain one fault outside the checkpoint arena.
use super::{CStr, Rc, State, ffi};
use std::cell::Cell;

#[derive(Default)]
struct Capture {
    line: Cell<Option<u32>>,
    memory: Cell<bool>,
    last: Cell<Option<(Option<u32>, String)>>,
}

/// Host-owned sink shared with one Game, including its load and init phases.
#[derive(Clone, Default)]
pub struct Diagnostics(Rc<Capture>);

impl Diagnostics {
    /// One-based line in the linked Game chunk, when available, and a short cause.
    pub fn take(&self) -> Option<(Option<u32>, String)> {
        self.0.last.take()
    }

    pub(super) unsafe fn attach(&self, l: State) {
        // Vm retains the Rc until after lua_close, including across restores.
        unsafe { ffi::lua_setthreaddata(l, Rc::as_ptr(&self.0).cast_mut().cast()) }
    }

    pub(super) fn take_memory(&self) -> bool {
        self.0.memory.take()
    }

    pub(super) unsafe fn finish(&self, l: State, failed: bool) {
        let line = self.0.line.take();
        self.0.last.set(failed.then(|| {
            // Inspect only a raw string. No tostring, metamethod or guest code.
            let message = unsafe {
                if ffi::lua_type(l, -1) == ffi::LUA_TSTRING {
                    let mut len = 0;
                    let p = ffi::lua_tolstring(l, -1, &mut len);
                    let bytes = std::slice::from_raw_parts(p.cast(), len.min(512));
                    cause(bytes, bytes.len() < len)
                } else {
                    "non-string Game error".into()
                }
            };
            (line, message)
        }));
    }
}

fn cause(bytes: &[u8], truncated: bool) -> String {
    let message = String::from_utf8_lossy(bytes);
    // Luau prepends the source of its error. The trusted callsite below
    // determines location, including when an AX wrapper raised the error.
    let text = [r#"[string "game"]:"#, r#"[string "authority"]:"#]
        .iter()
        .find_map(|prefix| {
            let (line, rest) = message.strip_prefix(prefix)?.split_once(": ")?;
            line.parse::<u32>().ok().map(|_| rest)
        })
        .unwrap_or(&message);
    if text.contains(['/', '\\']) {
        return "Game error (path omitted)".into();
    }
    let mut out = String::new();
    for c in text.chars() {
        if out.len() + c.len_utf8() > 240 {
            out.push_str(" [truncated]");
            return out;
        }
        if c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    if truncated {
        out.push_str(" [truncated]");
    }
    if out.trim().is_empty() {
        "Game error".into()
    } else {
        out
    }
}

#[test]
fn local_text_is_bounded_and_single_line() {
    assert_eq!(cause(b"bad\n\0\x1bvalue", false), "bad   value");
    assert_eq!(
        cause(b"fault C:\\private\\file", false),
        "Game error (path omitted)"
    );
    assert_eq!(
        cause(b"/home/name/file", false),
        "Game error (path omitted)"
    );
    assert_eq!(cause(b"\xff", false), "\u{fffd}");
    assert_eq!(cause("x\u{202e}y".as_bytes(), false), "x y");
    let long = format!("{}\u{2603}", "a".repeat(239));
    assert_eq!(
        cause(long.as_bytes(), false),
        format!("{} [truncated]", "a".repeat(239))
    );
}

// Called by Luau before it unwinds the failing stack. Do not allocate or
// change the error object, especially when the original fault was memory.
unsafe extern "C-unwind" fn location(l: State) -> i32 {
    unsafe {
        let capture = &*ffi::lua_getthreaddata(l).cast::<Capture>();
        for depth in 1..ffi::lua_stackdepth(l) {
            let mut frame: ffi::lua_Debug = std::mem::zeroed();
            if ffi::lua_getinfo(l, depth, c"sl".as_ptr(), &mut frame) != 0
                && !frame.source.is_null()
                && CStr::from_ptr(frame.source) == c"game"
                && frame.currentline > 0
            {
                capture.line.set(Some(frame.currentline as u32));
                break;
            }
        }
    }
    1
}

pub(super) unsafe fn install(l: State) {
    unsafe {
        // Reserve identical heap and stack space in both launch modes.
        ffi::lua_pushcfunction(l, location);
        ffi::lua_rawsetfield(l, ffi::LUA_REGISTRYINDEX, c"ax.location".as_ptr());
    }
}

/// Keep the outer cpcall for setup and allocation errors. Only the actual
/// guest boundary needs the pre-unwind callsite.
pub(super) unsafe fn guest_call(l: State, nargs: i32, results: i32) {
    unsafe {
        let capture = ffi::lua_getthreaddata(l).cast::<Capture>();
        let function = ffi::lua_gettop(l) - nargs;
        ffi::lua_rawgetfield(l, ffi::LUA_REGISTRYINDEX, c"ax.location".as_ptr());
        ffi::lua_insert(l, function);
        if capture.is_null() {
            ffi::lua_call(l, nargs, results);
        } else {
            let status = ffi::lua_pcall(l, nargs, results, function);
            if status != ffi::LUA_OK {
                (*capture).memory.set(status == ffi::LUA_ERRMEM);
                ffi::lua_error(l);
            }
        }
        ffi::lua_remove(l, function);
    }
}

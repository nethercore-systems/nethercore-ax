//! Whole-chunk Game policy. The reader admits text, not executable code.
#[cfg(test)]
mod corpus;

unsafe extern "C" {
    fn ax_parse(text: *const u8, size: usize, comments: *mut u32, lines: usize) -> i32;
}

// Export needs real line comments even on failure: diagnose bad declarations
// before their uses. Launch doesn't need to collect any locations.
pub(crate) fn parse(source: &str, comments: &mut [u32]) -> i32 {
    if source.len() > i32::MAX as usize
        || crate::cartridge::check_text(source.as_bytes(), 0).is_err()
    {
        return -1;
    }
    if let Some(index) = source.lines().position(|line| line.contains('\r')) {
        return -(index as i32 + 1);
    }
    // SAFETY: ax_parse only borrows the input and writes within the supplied
    // comment columns. It catches C++ exceptions and retains neither pointer.
    unsafe {
        ax_parse(
            source.as_ptr(),
            source.len(),
            comments.as_mut_ptr(),
            comments.len(),
        )
    }
}

pub fn check_source(source: &str) -> mlua::Result<()> {
    match parse(source, &mut []) {
        0 => Ok(()),
        line => Err(mlua::Error::runtime(format!(
            "{}: unsupported or invalid Game syntax",
            line.unsigned_abs()
        ))),
    }
}

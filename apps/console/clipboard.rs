//! Plain-text clipboard for copy buttons and invite paste. Windows uses the
//! Win32 clipboard. Linux uses arboard over X11, where the copying process
//! owns the selection, so one handle lives for the whole run.

/// Put `text` on the clipboard. `Err` means busy or unavailable; retry.
pub(crate) fn set(text: &str) -> Result<(), ()> {
    #[cfg(windows)]
    return clipboard_win::set_clipboard_string(text).map_err(|_| ());
    #[cfg(not(windows))]
    return with(|c| c.set_text(text.to_owned()).map_err(|_| ()));
}

/// Read clipboard text no longer than `limit` UTF-16 units, trimmed.
pub(crate) fn get(limit: usize) -> Option<String> {
    #[cfg(windows)]
    {
        use clipboard_win::{Clipboard, formats, raw};
        let _open = Clipboard::new_attempts(4).ok()?;
        let size = raw::size(formats::CF_UNICODETEXT)?;
        if size.get() > 2 * (limit + 1) {
            return None;
        }
        let mut bytes = Vec::new();
        raw::get_string(&mut bytes).ok()?;
        Some(std::str::from_utf8(&bytes).ok()?.trim().to_owned())
    }
    #[cfg(not(windows))]
    {
        let text = with(|c| c.get_text().map_err(|_| ())).ok()?;
        (text.encode_utf16().count() <= limit).then(|| text.trim().to_owned())
    }
}

#[cfg(not(windows))]
fn with<T>(f: impl FnOnce(&mut arboard::Clipboard) -> Result<T, ()>) -> Result<T, ()> {
    use std::sync::{Mutex, OnceLock};
    static CLIPBOARD: OnceLock<Mutex<Option<arboard::Clipboard>>> = OnceLock::new();
    let mut slot = CLIPBOARD
        .get_or_init(|| Mutex::new(None))
        .lock()
        .map_err(|_| ())?;
    if slot.is_none() {
        *slot = Some(arboard::Clipboard::new().map_err(|_| ())?);
    }
    f(slot.as_mut().unwrap())
}

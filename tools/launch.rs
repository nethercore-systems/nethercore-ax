//! Shared by the staged exporter and the standalone Player.
use std::{fs, io, path::Path};

pub const JSON_LIMIT: usize = 16 << 10;

pub fn regular(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false; // reparse point
        }
    }
    meta.is_file()
}

// Portable leaf names only, including on Unix. Exclude Win32 devices and streams.
pub fn leaf(name: &str) -> bool {
    if !(1..=128).contains(&name.len())
        || !name.as_bytes()[0].is_ascii_alphanumeric()
        || name.ends_with('.')
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return false;
    }
    let stem = name.split('.').next().unwrap().to_ascii_uppercase();
    !(matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || stem.len() == 4
            && matches!(&stem[..3], "COM" | "LPT")
            && stem.as_bytes()[3].is_ascii_digit())
}

pub fn create(name: &str) -> io::Result<&Path> {
    let builder = &mut fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(name)?;
    Ok(Path::new(name))
}

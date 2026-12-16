//! Shared by DevKit and the standalone Console.
use std::{fs, io, path::Path};

pub const JSON_LIMIT: usize = 16 << 10;
pub const MAX_TICKS: u16 = 4096;
pub const REPORT_LIMIT: usize = 64 << 10;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    pub version: u16,
    pub seed: u16,
    pub tick: u16,
    pub scores: Vec<i32>,
}

// Private output switch, not a credential. Older Consoles require literal
// --out and will refuse this before creating a receipt or admitting Game.
pub const DEVKIT_OUT: &str = concat!("--devkit-out=", env!("AX_BUILD_PAIR"));

#[cfg(windows)]
pub fn attach_cli(uses_stdout: bool) {
    use windows_sys::Win32::{
        Storage::FileSystem::{FILE_TYPE_UNKNOWN, GetFileType},
        System::Console::{
            ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE,
            STD_OUTPUT_HANDLE, SetStdHandle,
        },
    };
    // SAFETY: single-threaded startup. Attachment can replace all three handles.
    unsafe {
        let streams = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(|id| {
            let handle = GetStdHandle(id);
            (id, handle, GetFileType(handle) != FILE_TYPE_UNKNOWN)
        });
        if streams[2].2 && (!uses_stdout || streams[1].2) {
            return;
        }
        if AttachConsole(ATTACH_PARENT_PROCESS) != 0 {
            for (id, handle, valid) in streams {
                if valid {
                    SetStdHandle(id, handle);
                }
            }
        }
    }
}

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

pub fn create(name: &Path) -> io::Result<&Path> {
    let builder = &mut fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(name)?;
    Ok(name)
}

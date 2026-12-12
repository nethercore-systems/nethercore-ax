//! A stable, caller-owned working directory is the only root. No paths from the cart.
use super::{Failure, Result};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
};

pub const REPORT_LIMIT: usize = 64 << 10;

// Portable leaf names only, including on Unix. Exclude Win32 devices and streams.
fn leaf(name: &str) -> bool {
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

pub fn open(name: &str, field: &'static str) -> Result<File> {
    let unsafe_path = Failure::input("unsafe_path", field);
    if !leaf(name) {
        return Err(unsafe_path);
    }
    let meta = fs::symlink_metadata(name).map_err(|_| Failure::host("read_failed", field))?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(unsafe_path);
        } // reparse point
    }
    if !meta.is_file() {
        return Err(unsafe_path);
    }
    File::open(name).map_err(|_| Failure::host("read_failed", field))
}

pub fn bytes(name: &str, field: &'static str, limit: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    open(name, field)?
        .take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| Failure::host("read_failed", field))?;
    if data.len() > limit {
        return Err(Failure::input("too_large", field));
    }
    Ok(data)
}

pub fn create_output(name: &str) -> Result<&Path> {
    if !leaf(name) {
        return Err(Failure::input("unsafe_path", "out"));
    }
    let builder = &mut fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(name)
        .map_err(|_| Failure::host("create_failed", "out"))?;
    Ok(Path::new(name))
}

pub fn publish(dir: &Path, report: &[u8]) -> io::Result<()> {
    if report.len() > REPORT_LIMIT {
        return Err(io::Error::other("report too large"));
    }
    publish_bytes(dir, "report.json", report)
}

// Only host-generated leaf names, under the freshly created output directory.
pub fn publish_bytes(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let stage = dir.join(format!("{name}.partial"));
    let mut file = File::create_new(&stage)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        // Publish the complete bytes without replacing even a concurrent collision.
        fs::hard_link(&stage, dir.join(name))
    })();
    let _ = fs::remove_file(stage);
    result
}

pub fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

// Stream the exact bytes consumed by the bounded reader, not a second open.
pub struct Hashed(pub File, pub Sha256);
impl Read for Hashed {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(buf)?;
        self.1.update(&buf[..n]);
        Ok(n)
    }
}

pub fn player_hash() -> io::Result<String> {
    #[cfg(target_os = "linux")]
    let exe = File::open("/proc/self/exe")?;
    #[cfg(not(target_os = "linux"))]
    let exe = File::open(std::env::current_exe()?)?;
    let mut reader = Hashed(exe, Sha256::new());
    io::copy(&mut reader, &mut io::sink())?;
    Ok(format!("{:x}", reader.1.finalize()))
}

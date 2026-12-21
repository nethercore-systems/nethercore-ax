//! A stable, caller-owned working directory is the only root. No paths from the cart.
use super::{Failure, Result, launch};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
};

pub use launch::REPORT_LIMIT;

fn leaf(name: &str, field: &'static str) -> Result<()> {
    launch::leaf(name).map_err(|rule| Failure::input("unsafe_path", field).detail(rule.into()))
}

pub fn open(name: &str, field: &'static str) -> Result<File> {
    leaf(name, field)?;
    let meta = fs::symlink_metadata(name).map_err(|_| Failure::host("read_failed", field))?;
    if !launch::regular(&meta) {
        return Err(Failure::input("unsafe_path", field));
    }
    File::open(name).map_err(|_| Failure::host("read_failed", field))
}

pub fn bytes(name: &str, field: &'static str, limit: usize) -> Result<Vec<u8>> {
    bounded(open(name, field)?, field, limit)
}

pub fn bounded(file: File, field: &'static str, limit: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    (&file)
        .take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| Failure::host("read_failed", field))?;
    if data.len() > limit {
        let size = launch::input_size(file.metadata(), data.len());
        return Err(Failure::input("too_large", field)
            .detail(format!("Input is {size} bytes, limit {limit} bytes.")));
    }
    Ok(data)
}

pub fn create_output(name: &str) -> Result<&Path> {
    leaf(name, "out")?;
    launch::create(Path::new(name)).map_err(|_| Failure::host("create_failed", "out"))
}

pub fn publish(dir: &Path, report: &[u8]) -> io::Result<()> {
    if report.len() > REPORT_LIMIT {
        return Err(io::Error::other("report too large"));
    }
    publish_bytes(dir, "report.json", report)
}

// Only host-generated leaf names, under the freshly created output directory.
pub fn publish_bytes(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    publish_parts(dir, name, [bytes])
}

pub fn publish_parts<'a>(
    dir: &Path,
    name: &str,
    parts: impl IntoIterator<Item = &'a [u8]>,
) -> io::Result<()> {
    publish_with(dir, name, |file| {
        for part in parts {
            file.write_all(part)?;
        }
        Ok(())
    })
}

pub fn publish_with(
    dir: &Path,
    name: &str,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let stage = dir.join(format!("{name}.partial"));
    // Keep the failed operation and OS error without exposing a host path.
    let context = |op: &'static str| {
        move |e: io::Error| io::Error::new(e.kind(), format!("{op} {name}: {e}"))
    };
    let mut file = File::create_new(&stage).map_err(context("create staging file for"))?;
    let result = (|| {
        write(&mut file).map_err(context("write"))?;
        file.sync_all().map_err(context("sync"))?;
        drop(file);
        // Publish the complete bytes without replacing even a concurrent collision.
        fs::hard_link(&stage, dir.join(name)).map_err(context("publish hard link for"))
    })();
    let _ = fs::remove_file(stage);
    result
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub use ax_core::peer::Hashed;

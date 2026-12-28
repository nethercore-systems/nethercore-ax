//! Private to Core and DevKit. The final check runs after sync, immediately
//! before the directory operation, for both documents and compiled cartridges.
use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

pub(super) fn output_file(output: &Path) -> Result<(), String> {
    if output
        .extension()
        .is_none_or(|s| !s.eq_ignore_ascii_case("axrom"))
        || output
            .file_name()
            .is_none_or(|s| s.as_encoded_bytes().contains(&b':'))
        || output.symlink_metadata().is_ok_and(|m| !m.is_file())
    {
        return Err("choose a regular .axrom output file".into());
    }
    Ok(())
}

pub(super) fn replace<E>(
    output: &Path,
    bytes: &[u8],
    overwrite: bool,
    error: impl Fn(String) -> E,
    verify: impl FnOnce() -> Result<(), E>,
) -> Result<(), E> {
    let staged = Pending::write(output, bytes).map_err(&error)?;
    verify()?;
    staged.commit(output, overwrite).map_err(error)
}

// Workshop can stage on a worker. Only the event loop may commit, and
// dropping a completed but cancelled job must discard its own staging file.
pub(super) struct Pending(Option<PathBuf>);

impl Pending {
    pub(super) fn write(output: &Path, bytes: &[u8]) -> Result<Self, String> {
        let stage = output.with_added_extension("partial");
        let mut file =
            File::create_new(&stage).map_err(|e| format!("cannot create staging file: {e}"))?;
        let pending = Self(Some(stage));
        let result = (|| -> io::Result<()> {
            file.write_all(bytes)?;
            file.sync_all()?;
            if file.metadata()?.len() != bytes.len() as u64 {
                return Err(io::Error::other("staged length changed"));
            }
            Ok(())
        })();
        drop(file);
        result.map_err(|e| format!("cannot publish file: {e}"))?;
        Ok(pending)
    }

    pub(super) fn path(&self) -> &Path {
        self.0.as_deref().unwrap()
    }

    pub(super) fn commit(mut self, output: &Path, overwrite: bool) -> Result<(), String> {
        let failed = |e| format!("cannot publish file: {e}");
        if overwrite {
            fs::rename(self.path(), output).map_err(failed)?;
            self.0 = None;
        } else {
            fs::hard_link(self.path(), output).map_err(failed)?;
        }
        Ok(())
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(stage) = &self.0 {
            let _ = fs::remove_file(stage);
        }
    }
}

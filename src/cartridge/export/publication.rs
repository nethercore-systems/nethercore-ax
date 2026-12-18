//! Private to Core and DevKit. The final check runs after sync, immediately
//! before the directory operation, for both documents and compiled cartridges.
use std::{
    fs::{self, File},
    io::{self, Write},
    path::Path,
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
    let stage = output.with_added_extension("partial");
    let mut file =
        File::create_new(&stage).map_err(|e| error(format!("cannot create staging file: {e}")))?;
    let result = (|| -> io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        if file.metadata()?.len() != bytes.len() as u64 {
            return Err(io::Error::other("staged length changed"));
        }
        Ok(())
    })();
    drop(file);
    let failed = |e| error(format!("cannot publish file: {e}"));
    let result = result
        .map_err(failed)
        .and_then(|()| verify())
        .and_then(|()| {
            if overwrite {
                fs::rename(&stage, output)
            } else {
                fs::hard_link(&stage, output)
            }
            .map_err(failed)
        });
    if !overwrite || result.is_err() {
        let _ = fs::remove_file(stage);
    }
    result
}

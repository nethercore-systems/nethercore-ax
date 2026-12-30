//! The Windows guest picks one exact Console. This store has no selections,
//! project pins, creator tools or search for a substitute release.
use super::*;
use std::{os::windows::fs::OpenOptionsExt, process::Command};

#[cfg(test)]
mod tests;

const EXE: &str = "ax-console.exe";

pub struct Player {
    path: PathBuf,
    _lease: File,
    _image: File,
}

impl Player {
    pub fn command(&self) -> Command {
        let mut child = Command::new(&self.path);
        child.current_dir(self.path.parent().unwrap());
        child
    }
}

pub fn player(tag: &str, cancelled: impl Fn() -> bool) -> Result<Player> {
    let active = || {
        if cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    };
    player_at(
        &data()?.join("Players"),
        tag,
        &active,
        |tag, host| github::read_while(Some(tag), host, &active),
        |archive| github::download_while(archive, &active),
    )
}

fn player_at<R: Read>(
    root: &Path,
    tag: &str,
    active: &dyn Fn() -> Result<()>,
    lookup: impl FnOnce(&str, &str) -> Result<Publication>,
    download: impl FnOnce(&Archive) -> Result<R>,
) -> Result<Player> {
    if !valid_tag(tag) {
        return Err(Error::InvalidTag);
    }
    let host = platform()?;
    active()?;
    prepare(root, true)?;
    let _guard = lock(root)?;
    let dir = root.join(tag);
    if !directory(&dir)? {
        active()?;
        let release = lookup(tag, host)?;
        if release.checked.build != tag {
            return Err(Error::WrongRelease);
        }
        publish(root, Product::Player, &release, download, active)?;
    }
    active()?;
    // Even a new installation takes the retained path. Keep the executable
    // read-only against modification/replacement from verification to spawn.
    let held = lease(root, tag, true)?;
    let folder = dir.join(Product::Player.folder());
    if !directory(&folder)? {
        return Err(Error::Changed);
    }
    let path = folder.join(EXE);
    if !launch::regular(&path.symlink_metadata().map_err(|_| Error::Changed)?) {
        return Err(Error::Changed);
    }
    let image = File::options()
        .read(true)
        .share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ)
        .open(&path)?;
    retained(&dir, tag, host, None, Product::Player).map_err(|_| Error::Changed)?;
    active()?;
    Ok(Player {
        path,
        _lease: held,
        _image: image,
    })
}

/// Transfer lifetime ownership before acknowledging the handoff. The first
/// Console can now close without waiting for this process or losing the lease.
pub fn hold_player() -> Result<File> {
    let exe = env::current_exe()?;
    let root = data()?.join("Players");
    let tag = exe
        .ancestors()
        .nth(2)
        .and_then(Path::file_name)
        .and_then(|s| s.to_str())
        .filter(|tag| valid_tag(tag))
        .ok_or(Error::NotStaged)?;
    let folder = root.join(tag).join(Product::Player.folder());
    if !prepare(&folder, false)? || exe.canonicalize()? != folder.join(EXE).canonicalize()? {
        return Err(Error::NotStaged);
    }
    lease(&root, tag, true)
}

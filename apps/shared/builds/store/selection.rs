//! Only explicit managed operations read or change the per-user selection.
use super::{
    Error, Result, acquire, archive, cached, directory, launch, lock, open, platform, prepare,
    read, root, transition, valid_tag,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env,
    ffi::OsString,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
};

const STATE: &str = "selection.json";

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action<'a> {
    Select(&'a str),
    Revert,
    Pin(&'a Path, &'a str),
    Unpin(&'a Path),
    Remove(&'a str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice<'a> {
    Default,
    Project(&'a Path),
    Exact(&'a str),
}

#[derive(Serialize)]
pub struct Update {
    pub build: String,
    pub path: PathBuf,
    pub project: Option<PathBuf>,
    pub default: Option<String>,
    pub previous: Option<String>,
    pub changed: bool,
}

#[derive(Clone, Default, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub default: Option<String>,
    pub previous: Option<String>,
    pub pins: BTreeMap<PathBuf, String>,
}

impl Selection {
    pub(super) fn tags(&self) -> impl Iterator<Item = &String> {
        self.default
            .iter()
            .chain(&self.previous)
            .chain(self.pins.values())
    }

    pub(super) fn load(root: &Path) -> Result<Self> {
        let path = root.join(STATE);
        if let Err(e) = path.symlink_metadata()
            && e.kind() == io::ErrorKind::NotFound
        {
            return Ok(Self::default());
        }
        let bytes = read(&path, launch::INPUT_BYTES as u64).map_err(|_| Error::InvalidSelection)?;
        let state: Self = serde_json::from_slice(&bytes).map_err(|_| Error::InvalidSelection)?;
        // Only accept what our writer emits. Never silently discard duplicate
        // pins, unknown fields or a broken previous choice on the next save.
        if state.previous.is_some() && (state.default.is_none() || state.previous == state.default)
            || state.tags().any(|tag| !valid_tag(tag))
            || state.pins.keys().any(|p| !p.is_absolute())
            || state.bytes()? != bytes
        {
            return Err(Error::InvalidSelection);
        }
        Ok(state)
    }

    fn bytes(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(self).map_err(|_| Error::InvalidSelection)?;
        if bytes.len() > launch::INPUT_BYTES {
            return Err(Error::InvalidSelection);
        }
        Ok(bytes)
    }

    fn save(&self, root: &Path, old: &Self) -> Result<()> {
        let bytes = self.bytes()?;
        let mut next = tempfile::NamedTempFile::new_in(root)?;
        next.write_all(&bytes)?;
        next.as_file().sync_all()?;
        if &Self::load(root)? != old {
            return Err(Error::InvalidSelection);
        }
        next.persist(root.join(STATE)).map_err(|e| e.error)?;
        Ok(())
    }

    fn change(&mut self, action: Action<'_>) -> Result<(String, Option<PathBuf>)> {
        let mut project = None;
        let tag = match action {
            Action::Select(tag) => {
                if self.default.as_deref() != Some(tag) {
                    self.previous = self.default.replace(tag.to_owned());
                }
                tag.to_owned()
            }
            Action::Revert => {
                let tag = self.previous.clone().ok_or(Error::NoPrevious)?;
                std::mem::swap(&mut self.default, &mut self.previous);
                tag
            }
            Action::Pin(path, tag) => {
                let dir = project_dir(path)?;
                self.pins.insert(dir.clone(), tag.to_owned());
                project = Some(dir);
                tag.to_owned()
            }
            Action::Unpin(path) => {
                // An exact stored name still works after a project was moved.
                let dir = if self.pins.contains_key(path) {
                    path.to_owned()
                } else {
                    project_dir(path)?
                };
                let tag = self.pins.remove(&dir).ok_or(Error::NoPin)?;
                project = Some(dir);
                tag
            }
            Action::Remove(tag) => {
                if self.tags().any(|owner| owner == tag) {
                    return Err(Error::Protected);
                }
                tag.to_owned()
            }
        };
        if !valid_tag(&tag) {
            return Err(Error::InvalidTag);
        }
        Ok((tag, project))
    }

    fn choose(&self, choice: Choice<'_>) -> Result<String> {
        match choice {
            Choice::Default => self.default.clone().ok_or(Error::NoDefault),
            Choice::Project(path) => self
                .pins
                .get(&project_dir(path)?)
                .cloned()
                .ok_or(Error::NoPin),
            Choice::Exact(tag) if valid_tag(tag) => Ok(tag.to_owned()),
            Choice::Exact(_) => Err(Error::InvalidTag),
        }
    }
}

fn project_dir(path: &Path) -> Result<PathBuf> {
    if path.as_os_str().is_empty() {
        return Err(Error::Project);
    }
    let path = std::path::absolute(path).map_err(|_| Error::Project)?;
    #[cfg(windows)]
    local_drive(&path)?;
    let canonical = path.canonicalize().map_err(|_| Error::Project)?;
    #[cfg(windows)]
    local_drive(&canonical)?;
    if !canonical.is_dir() || canonical.to_str().is_none() {
        return Err(Error::Project);
    }
    #[cfg(windows)]
    if let Some(path) = canonical.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
        return Ok(PathBuf::from(path));
    }
    Ok(canonical)
}

#[cfg(windows)]
fn local_drive(path: &Path) -> Result<()> {
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return Err(Error::Project);
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return Err(Error::Project);
    };
    let root = [u16::from(letter), 58, 92, 0];
    // SAFETY: a NUL-terminated drive root, as for Console's local file picker.
    let kind = unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) };
    if matches!(kind, 2 | 3 | 5 | 6) {
        Ok(())
    } else {
        Err(Error::Project)
    }
}

// The stored attestation already exists on every generation of managed kit.
// A run reserves it while holding the short store lock, then verifies and
// waits without blocking changes to the selection or launches of other kits.
fn lease(root: &Path, tag: &str, shared: bool) -> Result<File> {
    let dir = root.join(tag);
    if !directory(&dir)? {
        return Err(Error::NotStaged);
    }
    acquire(
        open(&dir.join("dev.jsonl"), launch::INPUT_BYTES as u64)?,
        shared,
        Error::InUse,
    )
}

fn reserve(root: &Path, choice: Choice<'_>) -> Result<(String, File)> {
    let _guard = transition(root, true)?;
    let selection = match choice {
        Choice::Exact(_) => Selection::default(),
        _ => Selection::load(root)?,
    };
    let tag = selection.choose(choice)?;
    let held = lease(root, &tag, true)?;
    Ok((tag, held))
}

pub fn run(choice: Choice<'_>, args: &[OsString]) -> Result<ExitStatus> {
    let root = root()?;
    if !prepare(&root, false)? {
        return Err(Error::NotStaged);
    }
    let (tag, _held) = reserve(&root, choice)?;
    let (kit, _) = cached(&root, &tag, platform()?, None)?.ok_or(Error::NotStaged)?;
    let mut child = Command::new(kit.devkit)
        .args(args)
        .env_remove("AX_COMPILER_CHILD")
        .spawn()
        .map_err(|_| Error::Start)?;
    child.wait().map_err(|_| {
        let _ = child.kill();
        let _ = child.wait();
        Error::Start
    })
}

pub fn manage(action: Action<'_>) -> Result<Update> {
    manage_at(&root()?, action)
}

fn manage_at(root: &Path, action: Action<'_>) -> Result<Update> {
    let host = platform()?;
    if !prepare(root, false)? {
        return Err(Error::NotStaged);
    }
    let _guard = lock(root)?;
    let before = Selection::load(root)?;
    let mut state = before.clone();
    let (build, project) = state.change(action)?;
    let path = root.join(&build).join("kit");
    let changed = state != before;
    if matches!(action, Action::Remove(_)) {
        let dir = root.join(&build);
        // Windows exclusive locks would also block our own verification read.
        // The store lock prevents a new launch until removal commits.
        drop(lease(root, &build, false)?);
        if env::current_exe()?
            .canonicalize()?
            .starts_with(dir.canonicalize()?)
        {
            return Err(Error::InUse);
        }
        let (_, files) = cached(root, &build, host, None)?.ok_or(Error::NotStaged)?;
        if Selection::load(root)? != before {
            return Err(Error::InvalidSelection);
        }
        remove(root, &dir, files)?;
    } else {
        if !matches!(action, Action::Unpin(_)) {
            cached(root, &build, host, None)?.ok_or(Error::NotStaged)?;
        }
        if changed {
            state.save(root, &before)?;
        }
    }
    Ok(Update {
        build,
        path,
        project,
        default: state.default,
        previous: state.previous,
        changed: changed || matches!(action, Action::Remove(_)),
    })
}

fn remove(root: &Path, dir: &Path, files: Vec<String>) -> Result<()> {
    // Detach atomically. Never recursively delete a directory, even this
    // private one. Only the just-verified regular files and empty folders go.
    let temp = tempfile::Builder::new()
        .prefix(".removing-")
        .tempdir_in(root)?;
    let retired = temp.path().join("build");
    fs::rename(dir, &retired)?;
    let scratch = temp.keep();
    let kit = retired.join("kit");
    let cleanup = || -> Result<()> {
        for path in [retired.clone(), kit.clone()]
            .into_iter()
            .chain(archive::DIRS.map(|d| kit.join(d)))
        {
            if !directory(&path)? {
                return Err(Error::Cleanup);
            }
        }
        for name in files {
            fs::remove_file(kit.join(name))?;
        }
        for name in archive::DIRS.into_iter().rev() {
            fs::remove_dir(kit.join(name))?;
        }
        fs::remove_dir(kit)?;
        for name in ["archive", "dev.jsonl", "dev.json", "release.json"] {
            fs::remove_file(retired.join(name))?;
        }
        fs::remove_dir(retired)?;
        fs::remove_dir(scratch)?;
        Ok(())
    };
    cleanup().map_err(|_| Error::Cleanup)
}

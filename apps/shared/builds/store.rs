//! Private, immutable per-tag directories. Only a final rename publishes a build.
use super::{
    Archive, Checked, Error, Product, Result, archive,
    github::{self, Publication},
    platform, valid_tag,
};
use crate::launch;
use serde::Serialize;
use std::{
    env,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
};

mod selection;
#[cfg(windows)]
mod standalone;
use selection::Selection;
pub use selection::{Action, Choice, Update, manage, run};
#[cfg(windows)]
pub use standalone::{Player, hold_player, player};
#[cfg(test)]
pub(super) mod tests;

#[derive(Serialize)]
pub struct Installed {
    pub build: String,
    pub target: String,
    pub path: PathBuf,
    pub devkit: PathBuf,
    pub console: PathBuf,
}

impl Installed {
    fn new(dir: &Path, build: Checked) -> Self {
        let path = dir.join("kit");
        let app = |name: &str| {
            path.join("apps")
                .join(format!("{name}{}", env::consts::EXE_SUFFIX))
        };
        Self {
            build: build.build,
            target: build.target,
            devkit: app("ax-devkit"),
            console: app("ax-console"),
            path,
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Entry {
    Staged(Installed),
    Invalid {
        build: String,
        path: PathBuf,
        reason: Error,
        message: String,
    },
}

#[derive(Serialize)]
pub struct Listing {
    pub store: PathBuf,
    pub builds: Vec<Entry>,
    #[serde(flatten)]
    pub selection: Selection,
}

fn root() -> Result<PathBuf> {
    Ok(data()?.join("Builds"))
}

fn data() -> Result<PathBuf> {
    #[cfg(windows)]
    let base = env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(unix)]
    let base = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")));
    Ok(base.ok_or(Error::Storage)?.join("Nethercore/AX"))
}

pub(super) fn directory(path: &Path) -> Result<bool> {
    let meta = match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        result => result?,
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(Error::Changed);
        }
    }
    if !meta.is_dir() {
        return Err(Error::Changed);
    }
    Ok(true)
}

fn prepare(path: &Path, create: bool) -> Result<bool> {
    if !path.is_absolute()
        || path.to_str().is_none()
        || path.components().any(|p| p == Component::ParentDir)
    {
        return Err(Error::Storage);
    }
    let mut parent = PathBuf::new();
    for part in path.components() {
        parent.push(part);
        match part {
            #[cfg(windows)]
            Component::Prefix(prefix) if matches!(prefix.kind(), std::path::Prefix::Disk(_)) => {
                continue;
            }
            Component::RootDir => continue,
            Component::Normal(_) => {}
            _ => return Err(Error::Storage),
        }
        if !directory(&parent)? {
            if !create {
                return Ok(false);
            }
            if let Err(e) = launch::create(&parent)
                && (e.kind() != io::ErrorKind::AlreadyExists || !directory(&parent)?)
            {
                return Err(e.into());
            }
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if path.metadata()?.permissions().mode() & 0o077 != 0 {
            return Err(Error::Storage);
        }
    }
    Ok(true)
}

pub(super) fn open(path: &Path, limit: u64) -> Result<File> {
    let meta = path.symlink_metadata().map_err(|_| Error::Changed)?;
    if meta.len() > limit || !launch::regular(&meta) {
        return Err(Error::Changed);
    }
    Ok(File::open(path)?)
}

fn read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open(path, limit)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(Error::Changed);
    }
    Ok(bytes)
}

fn lock(root: &Path) -> Result<File> {
    transition(root, false)
}

fn transition(root: &Path, shared: bool) -> Result<File> {
    let path = root.join(".install.lock");
    let lease = match File::create_new(&path) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => open(&path, 0)?,
        result => result?,
    };
    acquire(lease, shared, Error::Busy)
}

fn acquire(lease: File, shared: bool, busy: Error) -> Result<File> {
    let result = if shared {
        lease.try_lock_shared()
    } else {
        lease.try_lock()
    };
    result.map_err(|e| match e {
        fs::TryLockError::WouldBlock => busy,
        fs::TryLockError::Error(e) => e.into(),
    })?;
    Ok(lease)
}

// The stored attestation already exists on every managed release. Hold it
// across the launch without blocking other tags or changes to the selection.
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

fn cached(
    root: &Path,
    tag: &str,
    host: &str,
    expected: Option<&[u8]>,
) -> Result<Option<(Installed, Vec<String>)>> {
    let dir = root.join(tag);
    if !directory(&dir)? {
        return Ok(None);
    }
    let (build, files) = retained(&dir, tag, host, expected, Product::Kit)?;
    Ok(Some((Installed::new(&dir, build), files)))
}

fn retained(
    dir: &Path,
    tag: &str,
    host: &str,
    expected: Option<&[u8]>,
    product: Product,
) -> Result<(Checked, Vec<String>)> {
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name();
        if name != product.folder()
            && !matches!(
                name.to_str(),
                Some("release.json" | "dev.json" | "dev.jsonl" | "archive")
            )
        {
            return Err(Error::Changed);
        }
    }
    let saved = github::publication(
        tag,
        None,
        host,
        read(&dir.join("release.json"), github::PAGE_BYTES)?,
        |asset| read(&dir.join(&asset.name), asset.size),
    )?;
    if expected.is_some_and(|m| m != saved.manifest) {
        return Err(Error::Changed);
    }
    let file = open(&dir.join("archive"), product.archive(&saved.checked)?.size)?;
    let files = archive::inspect(
        file,
        product,
        &saved.checked,
        &dir.join(product.folder()),
        false,
    )?;
    Ok((saved.checked, files))
}

pub fn list() -> Result<Listing> {
    list_at(root()?, platform()?)
}

fn list_at(store: PathBuf, host: &str) -> Result<Listing> {
    let mut builds = Vec::new();
    let mut selection = Selection::default();
    if prepare(&store, false)? {
        selection = Selection::load(&store)?;
        let mut tags: std::collections::BTreeSet<_> = selection.tags().cloned().collect();
        for item in fs::read_dir(&store)? {
            let name = item?.file_name();
            if let Some(tag) = name.to_str().filter(|s| valid_tag(s)) {
                tags.insert(tag.to_owned());
            }
        }
        for tag in tags {
            builds.push(
                match cached(&store, &tag, host, None).and_then(|r| r.ok_or(Error::NotStaged)) {
                    Ok((info, _)) => Entry::Staged(info),
                    Err(reason) => Entry::Invalid {
                        path: store.join(&tag),
                        build: tag,
                        reason,
                        message: reason.to_string(),
                    },
                },
            );
        }
    }
    Ok(Listing {
        store,
        builds,
        selection,
    })
}

pub fn install(exact: Option<&str>) -> Result<(Installed, bool)> {
    install_at(&root()?, exact, github::read, github::download)
}

fn install_at<R: Read>(
    root: &Path,
    exact: Option<&str>,
    lookup: impl FnOnce(Option<&str>, &str) -> Result<Publication>,
    download: impl FnOnce(&Archive) -> Result<R>,
) -> Result<(Installed, bool)> {
    let host = platform()?;
    if exact.is_some_and(|tag| !valid_tag(tag)) {
        return Err(Error::InvalidTag);
    }
    prepare(root, true)?;
    let _lease = lock(root)?;
    if let Some(tag) = exact
        && let Some((hit, _)) = cached(root, tag, host, None)?
    {
        return Ok((hit, true));
    }
    let release = lookup(exact, host)?;
    let build = &release.checked;
    let dir = root.join(&build.build);
    // Latest always queries the public directory. Reuse only this exact result.
    if exact.is_none()
        && let Some((hit, _)) = cached(root, &build.build, host, Some(&release.manifest))?
    {
        return Ok((hit, true));
    }
    publish(root, Product::Kit, &release, download, &|| Ok(()))?;
    Ok((Installed::new(&dir, release.checked), false))
}

fn publish<R: Read>(
    root: &Path,
    product: Product,
    release: &Publication,
    download: impl FnOnce(&Archive) -> Result<R>,
    active: &dyn Fn() -> Result<()>,
) -> Result<()> {
    let build = &release.checked;
    let archive = product.archive(build)?;
    let dir = root.join(&build.build);
    if archive.size > archive::MAX_DOWNLOAD {
        return Err(Error::InvalidArchive);
    }
    active()?;
    let stage = tempfile::Builder::new()
        .prefix(".install-")
        .tempdir_in(root)?;
    for (name, data) in [
        ("release.json", &release.directory),
        ("dev.json", &release.manifest),
        ("dev.jsonl", &release.bundle),
    ] {
        let mut file = File::create_new(stage.path().join(name))?;
        file.write_all(data)?;
        file.sync_all()?;
    }
    let mut file = File::create_new(stage.path().join("archive"))?;
    active()?;
    let mut reader = download(archive)?.take(archive.size + 1);
    let mut buffer = [0; 64 << 10];
    loop {
        active()?;
        let n = reader.read(&mut buffer).map_err(|_| Error::Network)?;
        if n == 0 {
            break;
        }
        file.write_all(&buffer[..n])?;
    }
    file.sync_all()?;
    active()?;
    archive::inspect(
        file,
        product,
        build,
        &stage.path().join(product.folder()),
        true,
    )?;
    active()?;
    if directory(&dir)? {
        return Err(Error::Changed);
    }
    fs::rename(stage.path(), &dir)?;
    let _ = stage.keep();
    Ok(())
}

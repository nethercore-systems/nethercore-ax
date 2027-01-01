//! Single-document authoring service. The host owns the project and grants;
//! Luau decides what constitutes an edit and when to undo, redo or save it.
use super::{
    Declarations, Diagnostic, SourceLimits, encode_manifest, limited_input, publication::replace,
};
use crate::host::{Bindings, HostVm, Meter, Profile, charge_native};
use mlua::{Lua, Table, Value};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    pin::Pin,
    rc::{Rc, Weak},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    task::{Context, Poll, Waker},
    thread::JoinHandle,
};
use toml_edit::{Document, Item};

pub mod script;

const NAME: &str = "ax.toml";

// Test and Assets record dependencies. Observe the actual
// bounded reads, including glTF sidecars and linked modules, not a directory scan.
use sha2::{Digest, Sha256};
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Inputs {
    files: BTreeMap<PathBuf, (usize, [u8; 32])>,
    // Only the editor's own file handles can populate this hint.
    #[serde(skip)]
    versions: BTreeMap<PathBuf, Option<FileVersion>>,
    // A catalog may read only WAV headers. Never use these for publication.
    #[serde(skip)]
    headers: BTreeMap<PathBuf, [u8; 32]>,
}
struct Reads {
    root: PathBuf,
    inputs: Inputs,
    cancel: Option<Arc<AtomicBool>>,
}
thread_local! {
    static READS: RefCell<Option<Reads>> = const { RefCell::new(None) };
}

pub(super) fn opened(path: &Path, file: &std::fs::File) {
    READS.with_borrow_mut(|reads| {
        if let Some(job) = reads
            && let Ok(relative) = path.strip_prefix(&job.root)
        {
            job.inputs
                .versions
                .insert(relative.to_owned(), version(file));
        }
    });
}

pub(super) fn observe_headers(name: &str, digest: [u8; 32]) {
    READS.with_borrow_mut(|reads| {
        if let Some(job) = reads {
            job.inputs.headers.insert(name.into(), digest);
        }
    });
}

pub(super) fn observe(root: &Path, name: &str, bytes: &[u8]) -> Result<(), Diagnostic> {
    observe_input(root, name, bytes.len(), || Sha256::digest(bytes).into())
}

pub(super) fn observe_input(
    root: &Path,
    name: &str,
    size: usize,
    digest: impl FnOnce() -> [u8; 32],
) -> Result<(), Diagnostic> {
    READS.with_borrow_mut(|reads| {
        if let Some(job) = reads {
            if job
                .cancel
                .as_ref()
                .is_some_and(|c| c.load(Ordering::Relaxed))
            {
                return Err("Cancelled".into());
            }
            let path = root
                .strip_prefix(&job.root)
                .map_err(|_| "Invalid source folder")?
                .join(name);
            let fingerprint = (size, digest());
            if job
                .inputs
                .files
                .insert(path, fingerprint)
                .is_some_and(|old| old != fingerprint)
            {
                return Err(format!("{name} changed during export; retry").into());
            }
        }
        Ok(())
    })
}

fn artwork(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|p| p.to_str()),
        Some("mesh.json" | "mesh.gltf" | "mesh.glb" | "mesh.bin")
    ) || path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
}

// File versions accelerate editing of a stable, local project. Only hashes
// of the actual bytes count for Save and publication. Without a reliable
// change indicator we fall back to checking the file every time.
#[derive(Clone, PartialEq)]
struct FileVersion {
    size: u64,
    modified: std::time::SystemTime,
    changed: i64,
    identity: u64,
}

fn version(file: &std::fs::File) -> Option<FileVersion> {
    // Linux can stamp several writes with the same coarse clock tick.
    // Only reuse a change time that was already past when we sampled it.
    #[cfg(target_os = "linux")]
    let tick = {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: ts is writable and remains live for the duration of the call.
        if unsafe { libc::clock_gettime(libc::CLOCK_REALTIME_COARSE, &mut ts) } != 0 {
            return None;
        }
        ts
    };
    let meta = file.metadata().ok()?;
    #[cfg(unix)]
    let (changed, identity) = {
        use std::os::unix::fs::MetadataExt;
        #[cfg(target_os = "linux")]
        if (meta.ctime(), meta.ctime_nsec()) >= (tick.tv_sec, tick.tv_nsec) {
            return None;
        }
        (
            meta.ctime()
                .wrapping_mul(1_000_000_000)
                .wrapping_add(meta.ctime_nsec()),
            meta.ino(),
        )
    };
    #[cfg(windows)]
    let (changed, identity) = {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::{
            Foundation::{GENERIC_READ, INVALID_HANDLE_VALUE},
            Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ, ReOpenFile},
            System::{
                IO::DeviceIoControl,
                Ioctl::{FSCTL_READ_FILE_USN_DATA, USN_RECORD_V2},
            },
        };
        // Windows can give consecutive saves the same timestamps, and
        // coalesces writes under one sequence number until the writer closes.
        // Query this file only. With an active writer, skip the cache.
        // SAFETY: the original file stays open. Own the new handle only on success.
        let handle = unsafe {
            ReOpenFile(
                file.as_raw_handle(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_DELETE,
                0,
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        // SAFETY: ReOpenFile returned a fresh handle that we close on scope exit.
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        // Leave room for the variable-length UTF-16 file name after the record.
        #[repr(C)]
        struct Record {
            info: USN_RECORD_V2,
            name: [u16; 255],
        }
        let mut record = Record {
            info: USN_RECORD_V2::default(),
            name: [0; 255],
        };
        let mut bytes = 0;
        // SAFETY: both the handle and the aligned output buffer live through
        // this synchronous call. No pointers in the result are dereferenced.
        if unsafe {
            DeviceIoControl(
                handle.as_raw_handle(),
                FSCTL_READ_FILE_USN_DATA,
                std::ptr::null(),
                0,
                (&raw mut record).cast(),
                size_of::<Record>() as u32,
                &mut bytes,
                std::ptr::null_mut(),
            )
        } == 0
            || bytes < size_of::<USN_RECORD_V2>() as u32
        {
            return None;
        }
        let info = record.info;
        if info.MajorVersion != 2 || info.Usn == 0 {
            return None;
        }
        (info.Usn, info.FileReferenceNumber)
    };
    #[cfg(not(any(windows, unix)))]
    let (changed, identity) = None?;
    Some(FileVersion {
        size: meta.len(),
        modified: meta.modified().ok()?,
        changed,
        identity,
    })
}

/// A single staged input between passes of one test run. Completion and
/// replay always read the bytes again with [`super::hash_input`].
#[derive(Clone, Default)]
pub struct StagedHash(Option<(PathBuf, FileVersion, sha2::digest::Output<Sha256>)>);

impl StagedHash {
    /// Reuse only an unchanged version of the same opened, regular file.
    pub fn hash(
        &mut self,
        path: &Path,
        label: impl std::fmt::Display,
        limit: usize,
    ) -> Result<(u64, sha2::digest::Output<Sha256>), String> {
        super::with_input(path, label, |file| {
            let before = version(&file);
            if let Some((known_path, known, digest)) = &self.0
                && path == known_path
                && before.as_ref() == Some(known)
                && known.size <= limit as u64
            {
                return Ok((known.size, *digest));
            }
            let (len, digest) = super::hash_file(&file, limit, || false)?;
            self.0 = before
                .filter(|v| v.size == len && version(&file).as_ref() == Some(v))
                .map(|v| (path.to_owned(), v, digest));
            Ok((len, digest))
        })
    }
}

fn source_name(relative: &Path) -> Result<String, Diagnostic> {
    Ok(relative
        .to_str()
        .ok_or("Invalid source name")?
        .replace(std::path::MAIN_SEPARATOR, "/"))
}

// A finished check can sit in an inactive window before the host commits.
// A change in metadata can veto publication then, but can never replace a
// content comparison on a drive without reliable file versions.
pub struct RefreshCheck(Vec<(String, Observation)>);

impl RefreshCheck {
    fn confirm(self, root: &Path) -> Result<(), Diagnostic> {
        for (name, before) in self.0 {
            let versioned = matches!(before, Observation::Version(_));
            if observe_file(root, &name, versioned)? != before {
                return Err(format!("{name} changed").into());
            }
        }
        Ok(())
    }
}

#[derive(PartialEq)]
enum Observation {
    Version(FileVersion),
    Unversioned(u64, Option<std::time::SystemTime>),
}

fn observation(file: &std::fs::File, try_version: bool) -> std::io::Result<Observation> {
    if try_version && let Some(v) = version(file) {
        return Ok(Observation::Version(v));
    }
    let stat = file.metadata()?;
    Ok(Observation::Unversioned(stat.len(), stat.modified().ok()))
}

fn observe_file(root: &Path, name: &str, try_version: bool) -> Result<Observation, Diagnostic> {
    let path = super::source_path(root, name)?;
    super::with_input(&path, format_args!("{name}:1"), |f| {
        observation(&f, try_version)
    })
    .map_err(|e| Diagnostic::new("io", e))
}

fn observe_handle(
    file: &std::fs::File,
    name: &str,
    try_version: bool,
) -> Result<Observation, Diagnostic> {
    observation(file, try_version).map_err(|error| {
        Diagnostic::new("io", super::input_error(&format_args!("{name}:1"), error))
    })
}

fn source_version(root: &Path, name: &str) -> Result<Option<FileVersion>, Diagnostic> {
    let path = super::source_path(root, name)?;
    super::with_input(&path, format_args!("{name}:1"), |f| Ok(version(&f)))
        .map_err(|e| Diagnostic::new("io", e))
}

fn check_digest(
    name: &str,
    size: usize,
    expected: &[u8; 32],
    length: u64,
    digest: &[u8],
) -> Result<(), Diagnostic> {
    if length != size as u64 || digest != expected.as_slice() {
        return Err(format!("{name} changed").into());
    }
    Ok(())
}

pub(super) fn verify_content(
    path: &Path,
    name: &str,
    size: usize,
    expected: &[u8; 32],
    work: Work,
) -> Result<(), Diagnostic> {
    let actual = super::hash_until(path, format_args!("{name}:1"), size, || work.cancelled())
        .map_err(|detail| Diagnostic::new("io", detail))?;
    check_digest(name, size, expected, actual.0, &actual.1[..])
}

fn verify_handle(
    file: &std::fs::File,
    name: &str,
    size: usize,
    expected: &[u8; 32],
    work: Work,
) -> Result<(), Diagnostic> {
    let actual = super::hash_file(file, size, || work.cancelled()).map_err(|error| {
        Diagnostic::new("io", super::input_error(&format_args!("{name}:1"), error))
    })?;
    check_digest(name, size, expected, actual.0, &actual.1[..])
}

impl Inputs {
    fn artwork(&self) -> impl Iterator<Item = (&PathBuf, &(usize, [u8; 32]))> {
        self.files.iter().filter(|(p, _)| artwork(p))
    }

    pub(super) fn module_sources(self) -> Result<BTreeMap<String, (usize, [u8; 32])>, Diagnostic> {
        self.files
            .into_iter()
            .map(|(path, stamp)| Ok((source_name(&path)?, stamp)))
            .collect()
    }

    pub(super) fn record<T, E>(
        root: &Path,
        cancel: Option<Arc<AtomicBool>>,
        read: impl FnOnce() -> Result<T, E>,
    ) -> Result<(T, Self), E> {
        let prior = READS.replace(Some(Reads {
            root: root.to_owned(),
            inputs: Self::default(),
            cancel,
        }));
        let result = read();
        let inputs = READS.replace(prior).unwrap().inputs;
        Ok((result?, inputs))
    }

    pub fn compile(
        root: &Path,
        limit: impl Into<SourceLimits>,
    ) -> Result<(super::Build, Self), String> {
        Self::compile_with_cancel(root, limit.into(), None)
    }

    /// Workshop can stop between dependencies, before hashing and converting the next one.
    pub fn compile_with_cancel(
        root: &Path,
        limits: SourceLimits,
        cancel: Option<Arc<AtomicBool>>,
    ) -> Result<(super::Build, Self), String> {
        Self::record(root, cancel, || super::build_with_limit(root, limits))
    }

    pub fn verify(&self, root: &Path, limits: impl Into<SourceLimits>) -> Result<(), String> {
        self.verify_with_cancel(root, limits.into(), None)
    }

    pub fn verify_with_cancel(
        &self,
        root: &Path,
        limits: SourceLimits,
        cancel: Option<&AtomicBool>,
    ) -> Result<(), String> {
        self.verify_files(
            root,
            limits,
            Work {
                meter: None,
                cancel,
            },
            None,
        )
        .map_err(|e| e.detail)
    }

    /// Compare every byte in the worker's ledger with the source. Only
    /// this process's file handles can provide version and header hints.
    pub fn verify_for_refresh(
        &mut self,
        root: &Path,
        limits: SourceLimits,
        cancel: Option<&AtomicBool>,
    ) -> Result<(), String> {
        let ((), checked) =
            Self::record(root, None, || self.verify_with_cancel(root, limits, cancel))?;
        self.versions = checked.versions;
        self.headers = checked.headers;
        Ok(())
    }

    /// Close the gap between the full local comparison and the event-loop
    /// swap. A missing or changed version always requires another full hash.
    pub fn recheck_refresh(&self, root: &Path, limits: SourceLimits) -> Result<(), String> {
        self.recheck_refresh_until(root, limits, None).map(drop)
    }

    pub fn recheck_refresh_until(
        &self,
        root: &Path,
        limits: SourceLimits,
        cancel: Option<&AtomicBool>,
    ) -> Result<RefreshCheck, String> {
        let mut check = RefreshCheck(Vec::with_capacity(self.files.len()));
        self.verify_files(
            root,
            limits,
            Work {
                meter: None,
                cancel,
            },
            Some(&mut check),
        )
        .map_err(|e| e.detail)?;
        Ok(check)
    }

    /// Final event-loop guard. The manifest can have been restored after
    /// Refresh prepared a new editor, so always compare its exact bytes.
    pub fn confirm_refresh(&self, root: &Path, check: RefreshCheck) -> Result<(), Diagnostic> {
        check_root(root)?;
        let (size, digest) = self
            .files
            .get(Path::new(NAME))
            .ok_or("Missing project revision")?;
        verify_content(&root.join(NAME), NAME, *size, digest, Work::default())?;
        check.confirm(root)
    }

    fn verify_files(
        &self,
        root: &Path,
        limits: SourceLimits,
        work: Work,
        mut recheck: Option<&mut RefreshCheck>,
    ) -> Result<(), Diagnostic> {
        if !self.files.contains_key(Path::new(NAME)) {
            return Err("Missing project revision".into());
        }
        check_root(root)?;
        for (relative, (size, expected)) in &self.files {
            if work.cancelled() {
                return Err("Source check cancelled".into());
            }
            if !relative
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
            {
                return Err("Invalid source path".into());
            }
            let file = root.join(relative);
            let parent = file.parent().ok_or("Invalid source folder")?;
            let name = source_name(relative)?;
            if super::source_folder(root, relative.parent().ok_or("Invalid source folder")?)
                .is_err()
                || parent.canonicalize().ok().as_deref() != Some(parent)
            {
                return Err(Diagnostic::new(
                    "io",
                    format!("{name}: project folder changed; restore the folder"),
                ));
            }
            // Recheck exactly the observed length within the original grant.
            let limit_error =
                || Diagnostic::new("limit", format!("{name} exceeds the import allowance"));
            let mut classified = None;
            let limit = if parent == root && relative.extension().is_some_and(|ext| ext == "luau") {
                limits.code_bytes
            } else if relative == Path::new(NAME) {
                limits.input_bytes
            } else if artwork(relative) || relative.extension().is_some_and(|e| e == "axbake") {
                // A bake is an input to a particular export. It must not
                // become a prerequisite for editing or saving the recipe.
                limits.artwork_bytes
            } else if super::streams::source_name(&name) {
                let media = limits.media_bytes();
                let pcm = limits.pcm_bytes.max(media);
                if *size > pcm {
                    return Err(limit_error());
                }
                if *size > media && limits.pcm_bytes > media {
                    // Only RIFF/WAVE relies on the extra PCM grant. Classify
                    // the handle we will hash, never the suffix or a hint.
                    let (limit, handle) =
                        super::with_input(&file, format_args!("{name}:1"), |mut handle| {
                            let (_, wave) = super::streams::classify(&mut handle)?;
                            Ok((super::streams::recording_limit(wave, limits), handle))
                        })
                        .map_err(|detail| Diagnostic::new("io", detail))?;
                    classified = Some(handle);
                    limit
                } else {
                    media
                }
            } else {
                limits.media_bytes()
            };
            if *size > limit {
                return Err(limit_error());
            }
            if let Some(check) = recheck.as_mut() {
                let current = match classified.as_ref() {
                    Some(handle) => observe_handle(handle, &name, true)?,
                    None => observe_file(root, &name, true)?,
                };
                let unchanged = matches!(&current, Observation::Version(v)
                    if self.versions.get(relative).and_then(Option::as_ref) == Some(v));
                if name != NAME {
                    check.0.push((name.clone(), current));
                }
                if unchanged {
                    continue;
                }
            }
            if let Some(mut handle) = classified {
                verify_handle(&handle, &name, *size, expected, work)?;
                if READS.with_borrow(Option::is_some)
                    && std::io::Seek::rewind(&mut handle).is_ok()
                    && let Ok(headers) = super::streams::wav_header(handle, *size, limits, work)
                {
                    observe_headers(&name, headers);
                }
            } else {
                // Header reuse is optional. The full comparison below owns the
                // publication decision and names the changed file even if its
                // replacement is no longer a valid recording.
                if READS.with_borrow(Option::is_some)
                    && super::streams::source_name(&name)
                    && let Ok(Some(headers)) =
                        super::streams::wav_headers(root, &name, limits, work)
                {
                    observe_headers(&name, headers);
                }
                verify_content(&file, &name, *size, expected, work)?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub struct Limits {
    /// Each source read or candidate, before parsing.
    pub input_bytes: usize,
    /// Retained version bytes including both endpoints of the latest edit.
    pub history_bytes: usize,
}

// The host's file allowance can span gigabytes. A larger grant must
// never make a read or edit of the same document cost more work.
fn document_units(bytes: usize) -> u32 {
    u32::try_from(bytes.div_ceil(1024))
        .unwrap_or(u32::MAX)
        .max(1)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Access {
    Read,
    /// Read and change the in-memory document, including undo and redo.
    Edit,
    EditAndSave,
}

pub struct Project(Rc<RefCell<Buffer>>);

fn project_root(path: &Path) -> Result<PathBuf, Diagnostic> {
    path.canonicalize()
        .map_err(|_| Diagnostic::new("io", "cannot open project"))
}

type Placement<'a, T> =
    Pin<Box<dyn Future<Output = Result<(T, super::Prepared), Diagnostic>> + 'a>>;

/// The worker owns file reads and conversion. Only the caller can place a
/// mesh or bind the finished document. Neither a VM nor a GPU crosses threads.
pub struct Opening<'a, T> {
    ready: Receiver<Option<super::Prepared>>,
    resume: Option<SyncSender<Option<super::Prepared>>>,
    stop: Arc<AtomicBool>,
    task: Option<JoinHandle<Result<Buffer, Diagnostic>>>,
    placing: Option<Placement<'a, T>>,
    assets: Vec<T>,
}

impl<'a, T> Opening<'a, T> {
    pub fn start(
        path: &Path,
        sources: SourceLimits,
        history_bytes: usize,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Self, Diagnostic> {
        let path = path.to_owned();
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let (send, ready) = sync_channel(1);
        let (resume, placed) = sync_channel(1);
        let task = std::thread::Builder::new()
            .spawn(move || {
                let handoff = |mesh| -> Result<(), Diagnostic> {
                    send.send(mesh).map_err(|_| "Open cancelled.")?;
                    wake();
                    // Reclaim the decoded pixels here, before converting the
                    // next model. Large page releases stall window redraws.
                    placed
                        .recv()
                        .map(drop)
                        .map_err(|_| "Open cancelled.".into())
                };
                let document = Buffer::load(
                    project_root(&path)?,
                    sources,
                    history_bytes,
                    Some(cancel.clone()),
                    |mesh| handoff(Some(mesh)),
                )?;
                // Even an audio-only project may have waited for an inactive
                // window. Start the last check on a fresh event-loop turn.
                handoff(None)?;
                document.recheck(Work {
                    meter: None,
                    cancel: Some(&cancel),
                })?;
                Ok(document)
            })
            .map_err(|e| Diagnostic::new("io", e.to_string()))?;
        Ok(Self {
            ready,
            resume: Some(resume),
            stop,
            task: Some(task),
            placing: None,
            assets: Vec::new(),
        })
    }

    pub fn cancel(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.resume.take();
        self.placing = None;
    }

    pub fn uploading(&self) -> bool {
        self.placing.is_some()
    }

    /// Call once per event-loop turn. Keep the old project until this and
    /// the new Editor binding both succeed. Drop the job on any error.
    pub fn poll(
        &mut self,
        place: impl AsyncFnOnce(crate::cartridge::MeshAsset<'_>) -> Result<T, String> + 'a,
    ) -> Result<Option<(Project, Vec<T>)>, Diagnostic> {
        let task = self.task.as_ref().ok_or("Open already finished.")?;
        if let Some(resume) = &self.resume {
            if self.placing.is_none()
                && let Ok(mesh) = self.ready.try_recv()
            {
                if let Some(mesh) = mesh {
                    self.placing = Some(Box::pin(async move {
                        let asset = place(mesh.asset()?).await.map_err(Diagnostic::from)?;
                        Ok((asset, mesh))
                    }));
                } else {
                    resume.send(None).map_err(|_| "Project reader stopped.")?;
                }
            }
            if let Some(placing) = &mut self.placing
                && let Poll::Ready(asset) = placing
                    .as_mut()
                    .poll(&mut Context::from_waker(Waker::noop()))
            {
                let (asset, mesh) = asset?;
                self.assets.push(asset);
                self.placing = None;
                resume
                    .send(Some(mesh))
                    .map_err(|_| "Project reader stopped.")?;
            }
        }
        if !task.is_finished() {
            return Ok(None);
        }
        let result = self.task.take().unwrap().join();
        if self.resume.is_none() {
            return Err(Diagnostic::new("cancelled", "Open cancelled."));
        }
        let document = result.map_err(|_| "Project reader stopped.")??;
        document.unchanged()?;
        Ok(Some((
            Project(Rc::new(RefCell::new(document))),
            std::mem::take(&mut self.assets),
        )))
    }
}

impl<T> Drop for Opening<'_, T> {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            self.cancel();
            let _ = task.join();
        }
    }
}

/// Host-only lease. Dropping it revokes even a cached guest function.
#[must_use]
pub struct Grant(Rc<Lease>);

struct Lease {
    access: Access,
    project: Weak<RefCell<Buffer>>,
    deferred: Option<Cell<Option<Save>>>,
}

enum Check<'a> {
    Save,
    Edit,
    VersionsOnly,
    Deferred(&'a mut RefreshCheck),
}

enum Edit {
    Text(Arc<str>),
    History(usize),
}

/// A check of one immutable document. Only the submitting Editor can
/// apply it. Dropping the operation leaves history and the file alone.
pub struct Save {
    grant: Weak<Lease>,
    edit: Option<Edit>,
    cancel: Arc<AtomicBool>,
    task: Option<JoinHandle<Result<(Buffer, RefreshCheck), Diagnostic>>>,
    resume: Option<std::sync::mpsc::SyncSender<()>>,
}

impl Grant {
    /// Only the built-in scene editor can defer an edit to the window loop.
    pub fn take_edit(&self) -> Option<Save> {
        self.0.deferred.as_ref()?.take()
    }

    /// Check a scene Save without running file scans on the window thread.
    pub fn save(&self, revision: &str) -> Result<Save, Diagnostic> {
        if self.0.access != Access::EditAndSave {
            return Err(Diagnostic::new("denied", "operation not granted"));
        }
        let project = self.0.project.upgrade().ok_or("project closed")?;
        let snapshot = project.borrow().clone();
        if revision != snapshot.revision {
            return Err(Diagnostic::new("stale", "read the current revision"));
        }
        Save::start(&self.0, snapshot, None)
    }
}

impl Save {
    fn start(
        grant: &Rc<Lease>,
        mut snapshot: Buffer,
        edit: Option<Edit>,
    ) -> Result<Self, Diagnostic> {
        let saving = edit.is_none();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let (resume, active) = std::sync::mpsc::sync_channel(0);
        let task = std::thread::Builder::new()
            .spawn(move || {
                let current = snapshot.versions[snapshot.cursor].clone();
                // Bound revalidation of changed recordings as in an edit. No
                // VM or dispatch deadline is involved in reading the artwork.
                let meter = Meter::budget(crate::host::FIXTURE_WORK);
                let work = Work {
                    meter: Some((&meter, document_units(current.len()))),
                    cancel: Some(&stop),
                };
                if saving {
                    snapshot.validate(&current, work, true)?;
                }
                // The window can be inactive for a long time. Wait for a
                // fresh poll before the final check. Even one changed file
                // (or a filesystem without versions) can need a full reread.
                active.recv().map_err(|_| "save cancelled")?;
                let mut guard = RefreshCheck(Vec::new());
                if saving {
                    snapshot.recheck(work)?;
                } else {
                    // The dispatch already checked the edit's syntax, scope
                    // and local versions. Wait for the poll to read bytes once.
                    snapshot.catalog(work, Check::Deferred(&mut guard))?;
                }
                Ok((snapshot, guard))
            })
            .map_err(|e| Diagnostic::new("io", e.to_string()))?;
        Ok(Save {
            grant: Rc::downgrade(grant),
            edit,
            cancel,
            task: Some(task),
            resume: Some(resume),
        })
    }

    /// Called by the event loop, serialized with cancellation and other edits.
    pub fn poll(&mut self) -> Result<bool, Diagnostic> {
        let task = self.task.as_ref().ok_or("save already finished")?;
        if !task.is_finished() {
            // A zero-capacity channel accepts only a waiting worker.
            let _ = self.resume.as_ref().unwrap().try_send(());
            return Ok(false);
        }
        let (checked, guard) = self
            .task
            .take()
            .unwrap()
            .join()
            .map_err(|_| "save check stopped")??;
        let grant = self
            .grant
            .upgrade()
            .ok_or_else(|| Diagnostic::new("expired", "grant expired"))?;
        let project = grant.project.upgrade().ok_or("project closed")?;
        let mut live = project.borrow_mut();
        if live.revision != checked.revision || live.saved != checked.saved {
            return Err(Diagnostic::new("stale", "document changed during check"));
        }
        // Refresh can replace the catalog without editing the scene.
        if live
            .dependencies
            .artwork()
            .ne(checked.dependencies.artwork())
        {
            return Err(Diagnostic::new("stale", "assets changed during check"));
        }
        if let Some(edit) = self.edit.take() {
            live.unchanged()?;
            guard.confirm(&live.root).map_err(|mut e| {
                e.detail.push_str(". Refresh Assets.");
                e
            })?;
            live.apply(edit)?;
        } else {
            live.commit(Work::default())?;
        }
        live.dependencies = checked.dependencies;
        Ok(true)
    }
}

impl Drop for Save {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            self.cancel.store(true, Ordering::Relaxed);
            self.resume.take(); // wake a worker waiting for a poll
            let _ = task.join();
        }
    }
}

#[derive(Clone)]
struct Buffer {
    root: PathBuf,
    sources: SourceLimits,
    limits: Limits,
    declarations: Arc<Declarations>,
    dependencies: Inputs,
    opening_warning: Option<String>,
    saved: Arc<str>,
    versions: VecDeque<Arc<str>>,
    cursor: usize,
    revision: String,
}

// Authoring only. Neither a process counter nor a content hash distinguishes
// a reopened document from an earlier lifetime with the same saved bytes.
fn revision() -> Result<String, Diagnostic> {
    let mut bytes = [0; 16];
    getrandom::getrandom(&mut bytes)
        .map_err(|_| Diagnostic::new("io", "cannot issue document revision"))?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

// Reserve work where validation actually reads a source. A path can change
// from PCM to a buffered format between two Editor calls.
#[derive(Clone, Copy, Default)]
pub(super) struct Work<'a> {
    meter: Option<(&'a Meter, u32)>,
    cancel: Option<&'a AtomicBool>,
}

impl Work<'_> {
    fn cancelled(self) -> bool {
        self.cancel.is_some_and(|stop| stop.load(Ordering::Relaxed))
    }

    pub(super) fn reserve(self, bytes: usize) -> Result<(), &'static str> {
        if self.cancelled() {
            return Err("save cancelled");
        }
        let Some((meter, reply)) = self.meter else {
            return Ok(());
        };
        // Checking a replacement file is optional in this dispatch. Leave
        // room to read the revised document, or defer to the import worker
        // before a charge would stop the VM and discard the active gesture.
        let units = u32::try_from(bytes.div_ceil(1024)).unwrap_or(u32::MAX);
        if units >= meter.remaining().saturating_sub(reply) {
            return Err("Refresh Assets to check changed recordings");
        }
        meter.charge(units).map_err(|_| "VM work budget exhausted")
    }
}

impl super::Prepared {
    fn asset(&self) -> Result<crate::cartridge::MeshAsset<'_>, Diagnostic> {
        let model = (!self.directory.is_empty())
            .then(|| super::model::Model::read(&mut self.directory.as_slice()))
            .transpose()?;
        let mut parts = Vec::with_capacity(self.parts.len());
        for (i, bytes) in self.parts.iter().enumerate() {
            let mut part = crate::cartridge::StaticMesh::layout(bytes)?.link_rig(model, i)?;
            if model.is_some_and(|m| m.rig.is_some()) {
                part.validate_weights()?;
            }
            if let Some(owner) = model.and_then(|m| m.paint(i)) {
                part = part.with_paint(
                    crate::cartridge::StaticMesh::layout(&self.parts[owner])?,
                    i - owner,
                )?;
            } else if part.missing_layers() {
                return Err("missing material layers".into());
            }
            parts.push(part);
        }
        if let Some(rig) = model.and_then(|m| m.rig) {
            rig.check_geometry(|i| parts[i].has_weights())?;
        }
        Ok(crate::cartridge::MeshAsset::new(parts, model))
    }
}

impl Buffer {
    fn manifest(
        root: PathBuf,
        sources: SourceLimits,
        history_bytes: usize,
    ) -> Result<Self, Diagnostic> {
        let sources = sources.bounded();
        let limits = Limits {
            input_bytes: sources.input_bytes,
            history_bytes,
        };
        let saved: Arc<str> = input(&root, NAME, limits)?.into();
        let declarations = encode_manifest(&saved)?;
        Ok(Self {
            sources,
            dependencies: Inputs::default(),
            opening_warning: None,
            root,
            limits,
            declarations: Arc::new(declarations),
            versions: VecDeque::from([saved.clone()]),
            saved,
            cursor: 0,
            revision: revision()?,
        })
    }

    fn load(
        root: PathBuf,
        sources: SourceLimits,
        history_bytes: usize,
        cancel: Option<Arc<AtomicBool>>,
        mut visit: impl FnMut(super::Prepared) -> Result<(), Diagnostic>,
    ) -> Result<Self, Diagnostic> {
        let mut buffer = Self::manifest(root, sources, history_bytes)?;
        let sources = buffer.sources;
        // Observe exact inputs, including sidecars chosen by glTF. WAV
        // validation visits only the headers. Export checks the full file.
        let (warning, inputs) = Inputs::record(&buffer.root, cancel.clone(), || {
            let limit = sources.artwork_bytes;
            super::skies::pack(&buffer.root, &buffer.declarations.skies, limit, None)?;
            let (_, surface) = super::pack_shaders(
                &buffer.root,
                &buffer.declarations.manifest,
                &buffer.declarations.shaders,
                &buffer.declarations.atlases,
                sources.input_bytes,
            )?;
            super::pack_atlases(&buffer.root, &buffer.declarations.atlases, limit, None)?;
            buffer.recordings(Work {
                cancel: cancel.as_deref(),
                meter: None,
            })?;
            let mut warning = None;
            for mesh in &buffer.declarations.mesh {
                if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
                    return Err(Diagnostic::new("cancelled", "Open cancelled."));
                }
                check_root(&buffer.root)?;
                let mut prepared = mesh.prepare(
                    &buffer.root,
                    limit,
                    super::MeshTargets {
                        slots: &Default::default(),
                        surface,
                    },
                )?;
                if warning.is_none() {
                    warning = prepared.warning.take();
                }
                visit(prepared)?;
            }
            Ok(warning)
        })?;
        buffer.dependencies = inputs;
        buffer.opening_warning = warning;
        Ok(buffer)
    }

    // Run on the worker. Even one missing local version may need an
    // entire file read. Reject any change to the checked catalog.
    fn recheck(&self, work: Work<'_>) -> Result<(), Diagnostic> {
        check_root(&self.root)?;
        for (path, before) in &self.dependencies.versions {
            if work.cancelled() {
                return Err(Diagnostic::new("cancelled", "Check cancelled."));
            }
            let name = source_name(path)?;
            let now = source_version(&self.root, &name)?;
            if before.is_none() || *before != now {
                self.verify_dependency(path, &name, work)?;
            }
        }
        Ok(())
    }

    fn catalog_table(&self, lua: &Lua) -> mlua::Result<Table> {
        let t = lua.create_table()?;
        t.set("documents", lua.create_sequence_from([NAME])?)?;
        let assets = lua.create_table()?;
        for mesh in &self.declarations.mesh {
            assets.set(mesh.id.as_str(), mesh.name())?;
        }
        for (id, source) in &self.declarations.trackers {
            assets.set(id.as_str(), source.as_str())?;
        }
        for (id, stream) in &self.declarations.streams {
            assets.set(id.as_str(), stream.name.as_str())?;
        }
        t.set("assets", assets)?;
        if !self.declarations.mesh.is_empty() {
            t.set(
                "meshes",
                lua.create_sequence_from(self.declarations.mesh.iter().map(|m| m.id.as_str()))?,
            )?;
        }
        Ok(t)
    }

    // Each list, edit and undo reopens the declared regular files. Reuse
    // validation only while they still have the same local file versions.
    // Only the interactive editor can yield (false) when a file needs reading.
    fn catalog(&mut self, work: Work, mut check: Check) -> Result<bool, Diagnostic> {
        check_root(&self.root)?;
        let mut current = BTreeMap::new();
        let mut audio_changed = false;
        let streams = self
            .declarations
            .streams
            .iter()
            .map(|(id, s)| (Path::new(&s.name), Some((s.section(), id))));
        let trackers = self
            .declarations
            .trackers
            .iter()
            .map(|(id, name)| (Path::new(name), Some(("trackers", id))));
        let art = self
            .dependencies
            .artwork()
            .map(|(p, _)| (p.as_path(), None));
        for (relative, audio) in streams.chain(trackers).chain(art) {
            if current.contains_key(relative) {
                continue;
            }
            work.reserve(1)?;
            let name = source_name(relative)?;
            let observed = observe_file(&self.root, &name, true).map_err(|e| match audio {
                Some((section, id)) => Diagnostic::at(section, id, &name, &e.detail),
                None => e,
            })?;
            let state = match &observed {
                Observation::Version(v) => Some(v.clone()),
                Observation::Unversioned(..) => None,
            };
            if let Check::Deferred(guard) = &mut check {
                guard.0.push((name.clone(), observed));
            }
            let changed =
                state.is_none() || Some(&state) != self.dependencies.versions.get(relative);
            if changed && matches!(check, Check::VersionsOnly) {
                return Ok(false);
            }
            current.insert(relative.to_owned(), state);
            if audio.is_some() {
                // If the recording did change, revalidate the catalog once.
                if changed && !audio_changed {
                    audio_changed = self.verify_dependency(relative, &name, work).is_err();
                }
            } else if matches!(check, Check::Save) || changed {
                self.verify_dependency(relative, &name, work)?;
            }
        }
        if audio_changed {
            if work.cancelled() {
                return Err("save cancelled".into());
            }
            let ((), inputs) = Inputs::record(&self.root, None, || self.recordings(work))?;
            self.dependencies.files.retain(|path, _| artwork(path));
            self.dependencies.files.extend(inputs.files);
            self.dependencies.headers = inputs.headers;
        }
        self.dependencies.versions = current;
        Ok(true)
    }

    fn verify_dependency(&self, path: &Path, name: &str, work: Work) -> Result<(), Diagnostic> {
        if let Some(expected) = self.dependencies.headers.get(path) {
            let actual = super::streams::wav_headers(&self.root, name, self.sources, work)?;
            return if actual.as_ref() == Some(expected) {
                Ok(())
            } else {
                Err(format!("{name} changed. Refresh Assets.").into())
            };
        }
        let (size, digest) = self
            .dependencies
            .files
            .get(path)
            .ok_or("missing source digest")?;
        verify_content(&self.root.join(path), name, *size, digest, work).map_err(|mut e| {
            if e.code == "invalid" {
                e.detail.push_str(". Refresh Assets.");
            }
            e
        })
    }

    fn recordings(&self, work: Work) -> Result<(), Diagnostic> {
        let limits = self.sources;
        if !self.declarations.streams.is_empty() {
            check_root(&self.root)?;
            super::streams::process(&self.root, &self.declarations.streams, limits, None, work)?;
        }
        let mut seen = std::collections::BTreeSet::new();
        for (id, name) in &self.declarations.trackers {
            if seen.insert(name) {
                check_root(&self.root)?;
                super::trackers::load(&self.root, id, name, limits.media_bytes(), work)?;
            }
        }
        Ok(())
    }

    fn unchanged(&self) -> Result<(), Diagnostic> {
        if input(&self.root, NAME, self.limits)? != *self.saved {
            return Err(Diagnostic::new("external", "ax.toml changed on disk"));
        }
        Ok(())
    }

    fn validate_source(&self, source: &str) -> Result<(), Diagnostic> {
        let candidate = encode_manifest(source)?;
        let base = &self.declarations;
        // Edits can bind declared assets and use the existing field and generator schemas.
        if candidate.fields != base.fields
            || !candidate.materials.same_generators(&base.materials)
            || candidate.mesh != base.mesh
            || candidate.skies != base.skies
            || candidate.atlases != base.atlases
            || candidate.shaders != base.shaders
            || candidate.fonts != base.fonts
            || candidate.trackers != base.trackers
            || candidate.streams != base.streams
            || candidate.actions != base.actions
            || candidate.manifest != base.manifest
        {
            return Err(Diagnostic::new("scope", "changed project declarations"));
        }
        Ok(())
    }

    fn validate(&mut self, source: &str, work: Work, saving: bool) -> Result<(), Diagnostic> {
        self.validate_source(source)?;
        self.catalog(work, if saving { Check::Save } else { Check::Edit })?;
        self.unchanged()
    }

    fn publish(
        &self,
        text: &str,
        verify: impl FnOnce() -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        replace(
            &self.root.join(NAME),
            text.as_bytes(),
            true,
            |e| Diagnostic::new("io", e),
            || {
                self.unchanged()?;
                verify()
            },
        )
    }

    fn commit(&mut self, work: Work) -> Result<(), Diagnostic> {
        let current = self.versions[self.cursor].clone();
        self.publish(&current, || {
            // A synchronous tool must not publish after its deadline.
            if let Some((meter, _)) = work.meter {
                meter.interrupt().map_err(|_| "save interrupted")?;
            }
            Ok(())
        })?;
        self.saved = current;
        Ok(())
    }

    fn history_target(&self, op: &str) -> Option<usize> {
        if op == "undo" {
            self.cursor.checked_sub(1)
        } else {
            (self.cursor + 1 < self.versions.len()).then_some(self.cursor + 1)
        }
    }

    // Only Workshop accepts a pending (false) reply. Nothing moves the live
    // history cursor until the worker has returned and the caller is current.
    fn change(
        &mut self,
        op: &str,
        revision_read: &Value,
        candidate: &Value,
        work: Work,
        lease: &Rc<Lease>,
    ) -> Result<bool, Diagnostic> {
        if !matches!(revision_read, Value::String(s) if *s == self.revision.as_str()) {
            return Err(Diagnostic::new("stale", "read the current revision"));
        }
        let edit = match op {
            "save" => {
                let current = self.versions[self.cursor].clone();
                self.validate(&current, work, true)?;
                self.commit(work)?;
                return Ok(true);
            }
            "edit" => {
                let Value::String(s) = candidate else {
                    return Err("expected document text".into());
                };
                if s.as_bytes().len() > self.limits.input_bytes {
                    return Err(Diagnostic::new("limit", "candidate exceeds host allowance"));
                }
                let source = s.to_str().map_err(|_| "expected UTF-8 text")?;
                self.validate_source(&source)?;
                Edit::Text(Arc::from(&*source))
            }
            "undo" | "redo" => {
                let i = self
                    .history_target(op)
                    .ok_or_else(|| Diagnostic::new("history_empty", "no such version"))?;
                self.validate_source(&self.versions[i])?;
                Edit::History(i)
            }
            _ => unreachable!(),
        };
        if let Some(slot) = &lease.deferred {
            if !self.catalog(work, Check::VersionsOnly)? {
                slot.set(Some(Save::start(lease, self.clone(), Some(edit))?));
                return Ok(false);
            }
        } else {
            self.catalog(work, Check::Edit)?;
        }
        self.unchanged()?;
        self.apply(edit)?;
        Ok(true)
    }

    fn apply(&mut self, edit: Edit) -> Result<(), Diagnostic> {
        match edit {
            Edit::Text(source) => {
                if source == self.versions[self.cursor] {
                    return Ok(());
                }
                // Plan eviction before discarding even the redo branch. The cursor
                // can then move either way without allocating another snapshot.
                let mut left = self.limits.history_bytes.checked_sub(source.len());
                let mut keep = 0;
                for v in self.versions.range(..=self.cursor).rev() {
                    left = left.and_then(|n| n.checked_sub(v.len()));
                    if left.is_none() {
                        break;
                    }
                    keep += 1;
                }
                if keep == 0 {
                    return Err(Diagnostic::new(
                        "history_limit",
                        "edit would not be undoable",
                    ));
                }
                let next = revision()?;
                self.versions.truncate(self.cursor + 1);
                self.versions.drain(..self.cursor + 1 - keep);
                self.versions.push_back(source);
                self.cursor = keep;
                self.revision = next;
            }
            Edit::History(i) => {
                self.revision = revision()?;
                self.cursor = i;
            }
        }
        Ok(())
    }
}

fn check_root(root: &Path) -> Result<(), Diagnostic> {
    if root.canonicalize().ok().as_deref() != Some(root) {
        return Err(Diagnostic::new("scope", "project root changed"));
    }
    Ok(())
}

fn input(root: &Path, name: &str, limits: Limits) -> Result<String, Diagnostic> {
    check_root(root)?;
    limited_input(root, name, limits.input_bytes)
}

// Copy only the already validated authoring tree, not flattened Game transforms.
fn copy_item(lua: &Lua, item: &Item, canonical_zero: bool) -> mlua::Result<Value> {
    let scalar = |v: &toml_edit::Value| -> mlua::Result<Value> {
        if let Some(s) = v.as_str() {
            Ok(Value::String(lua.create_string(s)?))
        } else if let Some(b) = v.as_bool() {
            Ok(Value::Boolean(b))
        } else {
            let n = super::scene::number(v).expect("validated number");
            Ok(Value::Number(if canonical_zero && n == 0. {
                0.
            } else {
                n
            }))
        }
    };
    if let Some(t) = item.as_table_like() {
        let out = lua.create_table()?;
        for (key, child) in t.iter() {
            out.raw_set(key, copy_item(lua, child, canonical_zero)?)?;
        }
        Ok(Value::Table(out))
    } else if let Some(n) = item
        .as_array()
        .map(|a| a.len())
        .or_else(|| item.as_array_of_tables().map(|a| a.len()))
    {
        let out = lua.create_table_with_capacity(n, 0)?;
        for i in 0..n {
            out.raw_set(i + 1, copy_item(lua, &item[i], canonical_zero)?)?;
        }
        Ok(Value::Table(out))
    } else {
        scalar(item.as_value().unwrap())
    }
}

fn refused(lua: &Lua, error: Diagnostic) -> mlua::Result<(Value, Option<Table>)> {
    let t = lua.create_table()?;
    t.set("code", error.code)?;
    t.set("context", error.context)?;
    t.set("record", error.record.as_deref())?;
    t.set("field", error.field.as_deref())?;
    t.set("detail", &*error.detail)?;
    if let Some(first) = lua.app_data_ref::<script::Refusal>() {
        first.borrow_mut().get_or_insert(error);
    }
    Ok((Value::Nil, Some(t)))
}

impl Project {
    /// Charge trusted Editor callbacks before parsing or copying a document.
    pub fn charge_source(&self, lua: &Lua, source: &mlua::LuaString) -> mlua::Result<()> {
        let limits = self.0.borrow().limits;
        charge_native(
            lua,
            document_units(source.as_bytes().len().min(limits.input_bytes)),
        )?;
        if source.as_bytes().len() > limits.input_bytes {
            return Err(mlua::Error::runtime("document too large"));
        }
        Ok(())
    }

    /// Parse one complete inspector token using the baker's numeric policy.
    pub fn number(token: &str) -> Option<f64> {
        let text = format!("n={token}");
        let doc = Document::parse(text.as_str()).ok()?;
        let value = doc.as_table().get("n")?.as_value()?;
        (value.span()? == (2..text.len())).then(|| super::scene::number(value))?
    }

    /// Bind the editor to the same names as the already loaded preview.
    /// Explicit list requests and edits still check live files.
    pub fn initial_catalog(&self, lua: &Lua) -> mlua::Result<Table> {
        let b = self.0.borrow();
        charge_native(lua, document_units(b.saved.len()))?;
        charge_native(
            lua,
            (b.declarations.streams.len()
                + b.declarations.trackers.len()
                + b.dependencies.versions.len()) as u32,
        )?;
        b.catalog_table(lua)
    }

    /// First notice from opening the document. Export reports list all affected materials.
    pub fn opening_warning(&self) -> Option<String> {
        self.0.borrow().opening_warning.clone()
    }

    /// Preview a candidate with the production baker, without publishing a revision.
    pub fn preview(
        &self,
        source: &str,
        mut visit: impl FnMut(&str, [f32; 12]),
    ) -> Result<(), Diagnostic> {
        if source.len() > self.0.borrow().limits.input_bytes {
            return Err("document too large".into());
        }
        let data = encode_manifest(source)?;
        if !data.scene.is_empty() {
            super::scene::scan(
                &data.scene,
                Some(&data.mesh.iter().map(|m| m.id.as_str()).collect::<Vec<_>>()),
                |r| visit(r.id, r.world),
            )?;
        }
        Ok(())
    }

    pub fn open(root: &Path, limits: Limits) -> Result<Self, Diagnostic> {
        Self::open_with_sources(root, limits.input_bytes.into(), limits.history_bytes)
    }

    pub fn open_with_sources(
        root: &Path,
        sources: SourceLimits,
        history_bytes: usize,
    ) -> Result<Self, Diagnostic> {
        Self::open_tool(project_root(root)?, sources, history_bytes, None)
    }

    fn open_tool(
        root: PathBuf,
        sources: SourceLimits,
        history_bytes: usize,
        cancel: Option<Arc<AtomicBool>>,
    ) -> Result<Self, Diagnostic> {
        let document = Buffer::load(root, sources, history_bytes, cancel, |mesh| {
            mesh.asset().map(drop)
        })?;
        Ok(Self(Rc::new(RefCell::new(document))))
    }

    /// Deliberate host reconciliation. Failed reload leaves the dirty session intact.
    pub fn reload(&self) -> Result<(), Diagnostic> {
        let mut b = self.0.borrow_mut();
        *b = Buffer::load(
            b.root.clone(),
            b.sources,
            b.limits.history_bytes,
            None,
            |mesh| mesh.asset().map(drop),
        )?;
        Ok(())
    }

    /// A successful import has already prepared every dependency. If a
    /// clean editor needs the new manifest, bind only that exact document.
    pub fn reopened(&self, checked: &Inputs) -> Result<Self, Diagnostic> {
        let b = self.0.borrow();
        let mut document = Buffer::manifest(b.root.clone(), b.sources, b.limits.history_bytes)?;
        let saved = document.saved.as_bytes();
        if checked.files.get(Path::new(NAME)) != Some(&(saved.len(), Sha256::digest(saved).into()))
        {
            return Err("ax.toml changed. Refresh again.".into());
        }
        document.dependencies = checked.clone();
        Ok(Self(Rc::new(RefCell::new(document))))
    }

    /// Adopt a successful import's verified assets without losing live edits.
    pub fn refresh_artwork(&self, inputs: Inputs) {
        self.0.borrow_mut().dependencies = inputs;
    }

    /// Host-only: preview saved inputs under the original grant, not the dirty buffer.
    pub fn revision(&self) -> String {
        self.0.borrow().revision.clone()
    }

    pub fn saved_current(&self) -> bool {
        self.0.borrow().unchanged().is_ok()
    }

    pub fn preview_inputs(&self) -> Result<(PathBuf, usize), Diagnostic> {
        self.preview_sources()
            .map(|(root, limits)| (root, limits.input_bytes))
    }

    pub fn preview_sources(&self) -> Result<(PathBuf, SourceLimits), Diagnostic> {
        let b = self.0.borrow();
        check_root(&b.root)?;
        Ok((b.root.clone(), b.sources))
    }

    pub fn entry(&self) -> Result<String, Diagnostic> {
        let b = self.0.borrow();
        check_root(&b.root)?;
        limited_input(&b.root, "main.luau", b.sources.bounded().code_bytes)
    }

    /// Workshop can browse bundled sources before a project is granted.
    pub fn editor() -> mlua::Result<HostVm> {
        Self::environment(HostVm::fixture(
            Profile::Editor { allow_clock: false },
            false,
        )?)
    }

    fn environment(vm: HostVm) -> mlua::Result<HostVm> {
        vm.run(|lua| {
            let env = Bindings::Document.environment(lua)?;
            #[cfg(test)]
            lua.set_named_registry_value("ax.trusted", lua.globals())?;
            lua.set_globals(env)
        })?;
        Ok(vm)
    }

    /// Bind only to a fresh metered Editor VM, before any trusted Luau runs.
    pub fn grant(&self, access: Access) -> mlua::Result<(HostVm, Grant)> {
        self.bind(Self::editor()?, access)
    }

    /// Workshop handles a pending edit in its existing Save slot. Normal
    /// grants, including scripts, always complete their calls synchronously.
    pub fn workshop(&self) -> mlua::Result<(HostVm, Grant)> {
        self.bind_editor(Self::editor()?, Access::EditAndSave, true)
    }

    fn bind(&self, vm: HostVm, access: Access) -> mlua::Result<(HostVm, Grant)> {
        self.bind_editor(vm, access, false)
    }

    fn bind_editor(
        &self,
        vm: HostVm,
        access: Access,
        interactive: bool,
    ) -> mlua::Result<(HostVm, Grant)> {
        let grant = Rc::new(Lease {
            access,
            project: Rc::downgrade(&self.0),
            deferred: interactive.then(Cell::default),
        });
        vm.run(|lua| {
            let api = lua.create_table()?;
            for op in ["list", "read", "edit", "undo", "redo", "save"] {
                let lease = Rc::downgrade(&grant);
                let call = lua.create_function(
                    move |lua, (name, rev, candidate): (Value, Value, Value)| {
                        let Some(lease) = lease.upgrade() else {
                            return refused(lua, Diagnostic::new("expired", "grant expired"));
                        };
                        let Some(project) = lease.project.upgrade() else {
                            return refused(lua, Diagnostic::new("expired", "grant expired"));
                        };
                        if (!matches!(op, "list" | "read") && lease.access == Access::Read)
                            || (op == "save" && lease.access != Access::EditAndSave)
                        {
                            return refused(
                                lua,
                                Diagnostic::new("denied", "operation not granted"),
                            );
                        }
                        if (op == "list" && !name.is_nil())
                            || (op != "list" && !matches!(&name, Value::String(s) if s == NAME))
                        {
                            let mut issue =
                                Diagnostic::new("scope", "Only ax.toml is granted to this tool.");
                            if let Value::String(s) = &name {
                                issue.field =
                                    Some(Diagnostic::address(&s.to_string_lossy()).into_owned());
                            }
                            return refused(lua, issue);
                        }
                        let mut b = project.borrow_mut();
                        let bytes = match (op, &candidate) {
                            ("edit", Value::String(s)) => {
                                s.as_bytes().len().min(b.limits.input_bytes)
                            }
                            ("undo" | "redo", _) => {
                                b.history_target(op).map_or(0, |i| b.versions[i].len())
                            }
                            _ => b.versions[b.cursor].len(),
                        };
                        let units = document_units(if op == "read" {
                            bytes
                        } else {
                            bytes.max(b.saved.len())
                        });
                        charge_native(lua, units)?;
                        if op != "read" {
                            charge_native(
                                lua,
                                (b.declarations.streams.len() + b.declarations.trackers.len())
                                    as u32,
                            )?;
                            let meter = lua.app_data_ref::<Rc<Meter>>().expect("active dispatch");
                            let reply = if op == "list" { 0 } else { units };
                            let work = Work {
                                meter: Some((&meter, reply)),
                                cancel: None,
                            };
                            let result = if op == "list" {
                                b.catalog(work, Check::Edit)
                            } else {
                                b.change(op, &rev, &candidate, work, &lease)
                            };
                            match result {
                                Err(e) => return refused(lua, e),
                                Ok(false) => return Ok((Value::Boolean(false), None)),
                                Ok(true) => (),
                            }
                        }
                        let result = match op {
                            "list" => Value::Table(b.catalog_table(lua)?),
                            "read" => {
                                let source = &b.versions[b.cursor];
                                let t = lua.create_table()?;
                                t.set("source", &**source)?;
                                t.set("revision", b.revision.as_str())?;
                                t.set("dirty", source != &b.saved)?;
                                let doc = Document::parse(&**source).expect("validated document");
                                for key in ["scene", "generators", "materials"] {
                                    if let Some(item) = doc.as_table().get(key) {
                                        // Canonicalize material settings only. Scene data retains its sign.
                                        t.set(key, copy_item(lua, item, key != "scene")?)?;
                                    }
                                }
                                if let Some(materials) = t.get::<Option<Table>>("materials")? {
                                    for row in materials.pairs::<Value, Table>() {
                                        let (_, row) = row?;
                                        if !row.contains_key("mode")? {
                                            row.raw_set("mode", super::materials::DEFAULT_MODE)?;
                                        }
                                    }
                                }
                                Value::Table(t)
                            }
                            _ => Value::Boolean(true),
                        };
                        Ok((result, None))
                    },
                )?;
                api.set(op, call)?;
            }
            api.set_readonly(true);
            lua.globals().set("project", api)
        })?;
        Ok((vm, Grant(grant)))
    }
}

#[cfg(test)]
#[test]
fn compressed_classified_handle_replacement() {
    use sha2::{Digest, Sha256};

    let original = include_bytes!("../../../tests/fixtures/media-kit/pickup.wav");
    assert!(original.len() > 4096);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let path = root.join("theme.wav");
    std::fs::write(&path, original).unwrap();
    let limits = SourceLimits {
        pcm_bytes: original.len() + 10,
        ..4096.into()
    };
    let expected_header = super::streams::wav_headers(&root, "theme.wav", limits, Work::default())
        .unwrap()
        .unwrap();
    let (limit, mut handle) = super::with_input(&path, "theme.wav:1", |mut handle| {
        let (_, wave) = super::streams::classify(&mut handle)?;
        Ok((super::streams::recording_limit(wave, limits), handle))
    })
    .unwrap();
    assert_eq!(limit, limits.pcm_bytes);
    let expected: [u8; 32] = Sha256::digest(original).into();
    let replacement = [original.as_ref(), &[0]].concat();
    let next = root.join("next.wav");
    std::fs::write(&next, &replacement).unwrap();
    std::fs::rename(&next, &path).unwrap();
    match observe_handle(&handle, "theme.wav", true).unwrap() {
        Observation::Version(v) => assert_eq!(v.size, original.len() as u64),
        Observation::Unversioned(size, _) => assert_eq!(size, original.len() as u64),
    }
    match observe_file(&root, "theme.wav", true).unwrap() {
        Observation::Version(v) => assert_eq!(v.size, replacement.len() as u64),
        Observation::Unversioned(size, _) => assert_eq!(size, replacement.len() as u64),
    }
    verify_handle(
        &handle,
        "theme.wav",
        original.len(),
        &expected,
        Work::default(),
    )
    .unwrap();
    assert!(
        verify_content(
            &path,
            "theme.wav",
            original.len(),
            &expected,
            Work::default()
        )
        .is_err()
    );
    assert!(std::io::Seek::rewind(&mut handle).is_ok());
    let header =
        super::streams::wav_header(handle, original.len(), limits, Work::default()).unwrap();
    assert_eq!(header, expected_header);
}

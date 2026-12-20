//! Single-document authoring service. The host owns the project and grants;
//! Luau decides what constitutes an edit and when to undo, redo or save it.
use super::{
    Declarations, Diagnostic, SourceLimits, encode_manifest, limited_input, publication::replace,
};
use crate::host::{Bindings, HostVm, Meter, Profile, charge_native};
use mlua::{Lua, Table, Value};
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    rc::Rc,
};
use toml_edit::{Document, Item};

const NAME: &str = "ax.toml";

// Test and Assets record dependencies. Observe the actual
// bounded reads, including glTF sidecars and linked modules, not a directory scan.
use sha2::{Digest, Sha256};
#[derive(Default, serde::Serialize, serde::Deserialize)]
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
#[derive(PartialEq)]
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

fn verify_content(
    path: &Path,
    name: &str,
    size: usize,
    expected: &[u8; 32],
) -> Result<(), Diagnostic> {
    let actual = super::hash_input(path, format_args!("{name}:1"), size)
        .map_err(|detail| Diagnostic::new("io", detail))?;
    if actual.0 != size as u64 || actual.1[..] != expected[..] {
        return Err(format!("{name} changed").into());
    }
    Ok(())
}

impl Inputs {
    fn record<T, E>(root: &Path, read: impl FnOnce() -> Result<T, E>) -> Result<(T, Self), E> {
        let prior = READS.replace(Some(Reads {
            root: root.to_owned(),
            inputs: Self::default(),
        }));
        let result = read();
        let inputs = READS.replace(prior).unwrap().inputs;
        Ok((result?, inputs))
    }

    pub fn compile(
        root: &Path,
        limit: impl Into<SourceLimits>,
    ) -> Result<(super::Build, Self), String> {
        Self::record(root, || super::build_with_limit(root, limit))
    }

    pub fn verify(&self, root: &Path, limits: impl Into<SourceLimits>) -> Result<(), String> {
        if !self.files.contains_key(Path::new(NAME)) {
            return Err("Missing project revision".into());
        }
        self.verify_files(root, limits.into()).map_err(|e| e.detail)
    }

    /// Verify worker output from scratch and keep the local file versions
    /// observed during that comparison for subsequent in-memory edits.
    pub fn verify_for_refresh(&mut self, root: &Path, limits: SourceLimits) -> Result<(), String> {
        let ((), checked) = Self::record(root, || self.verify(root, limits))?;
        self.versions = checked.versions;
        self.headers = checked.headers;
        Ok(())
    }

    fn verify_files(&self, root: &Path, limits: SourceLimits) -> Result<(), Diagnostic> {
        check_root(root)?;
        for (relative, (size, expected)) in &self.files {
            if !relative
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
            {
                return Err("Invalid source path".into());
            }
            let file = root.join(relative);
            let parent = file.parent().ok_or("Invalid source folder")?;
            let name = relative
                .to_str()
                .ok_or("Invalid source name")?
                .replace(std::path::MAIN_SEPARATOR, "/");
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
            let limit = if parent == root && relative.extension().is_some_and(|ext| ext == "luau") {
                limits.code_bytes
            } else if relative == Path::new(NAME) {
                limits.input_bytes
            } else if artwork(relative) {
                limits.artwork_bytes
            } else if super::streams::source_name(&name) {
                limits.media_bytes().max(limits.pcm_bytes)
            } else {
                limits.media_bytes()
            };
            if *size > limit {
                return Err(Diagnostic::new(
                    "limit",
                    format!("{name} exceeds the import allowance"),
                ));
            }
            // Header reuse is optional. The full comparison below owns the
            // publication decision and names the changed file even if its
            // replacement is no longer a valid recording.
            if READS.with_borrow(Option::is_some)
                && super::streams::source_name(&name)
                && let Ok(Some(headers)) =
                    super::streams::wav_headers(root, &name, limits, Work::default())
            {
                observe_headers(&name, headers);
            }
            verify_content(&file, &name, *size, expected)?;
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

impl Limits {
    fn units(self) -> u32 {
        u32::try_from(self.input_bytes.div_ceil(1024))
            .unwrap_or(u32::MAX)
            .max(1)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Access {
    Read,
    /// Read and change the in-memory document, including undo and redo.
    Edit,
    EditAndSave,
}

pub struct Project(Rc<RefCell<Buffer>>);

/// Host-only lease. Dropping it revokes even a cached guest function.
#[must_use]
pub struct Grant(Rc<Access>);

struct Buffer {
    root: PathBuf,
    sources: SourceLimits,
    limits: Limits,
    declarations: Declarations,
    dependencies: Inputs,
    saved: Rc<str>,
    versions: VecDeque<Rc<str>>,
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
pub(super) struct Work<'a>(Option<(&'a Meter, u32)>);

impl Work<'_> {
    pub(super) fn reserve(self, bytes: usize) -> Result<(), &'static str> {
        let Some((meter, reply)) = self.0 else {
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

impl Buffer {
    fn visit_meshes<T>(
        &self,
        mut visit: impl FnMut(crate::cartridge::MeshAsset<'_>) -> Result<T, String>,
    ) -> Result<Vec<T>, Diagnostic> {
        let limit = self.sources.artwork_bytes;
        self.declarations
            .mesh
            .iter()
            .map(|mesh| {
                check_root(&self.root)?;
                let prepared = mesh.prepare(&self.root, limit)?;
                let model = (!prepared.directory.is_empty())
                    .then(|| super::model::Model::read(&mut prepared.directory.as_slice()))
                    .transpose()?;
                let mut parts = Vec::with_capacity(prepared.parts.len());
                for (i, bytes) in prepared.parts.iter().enumerate() {
                    let mut part =
                        crate::cartridge::StaticMesh::layout(bytes)?.link_rig(model, i)?;
                    if model.is_some_and(|m| m.rig.is_some()) {
                        part.validate_weights()?;
                    }
                    if let Some(owner) = model.and_then(|m| m.paint(i)) {
                        part = part.with_paint(
                            crate::cartridge::StaticMesh::layout(&prepared.parts[owner])?,
                            i - owner,
                        )?;
                    } else if part.missing_layers() {
                        return Err("missing material layers".into());
                    }
                    parts.push(part);
                }
                visit(crate::cartridge::MeshAsset::new(parts, model)).map_err(Diagnostic::from)
            })
            .collect()
    }

    fn load<T>(
        root: PathBuf,
        sources: SourceLimits,
        history_bytes: usize,
        visit: impl FnMut(crate::cartridge::MeshAsset<'_>) -> Result<T, String>,
    ) -> Result<(Self, Vec<T>), Diagnostic> {
        let sources = sources.bounded();
        let limits = Limits {
            input_bytes: sources.input_bytes,
            history_bytes,
        };
        let saved: Rc<str> = input(&root, NAME, limits)?.into();
        let declarations = encode_manifest(&saved)?;
        let mut buffer = Self {
            sources,
            dependencies: Inputs::default(),
            root,
            limits,
            declarations,
            versions: VecDeque::from([saved.clone()]),
            saved,
            cursor: 0,
            revision: revision()?,
        };
        // Observe exact inputs, including sidecars chosen by glTF. WAV
        // validation visits only the headers. Export checks the full file.
        let (meshes, inputs) = Inputs::record(&buffer.root, || {
            let limit = sources.artwork_bytes;
            super::skies::pack(&buffer.root, &buffer.declarations.skies, limit, None)?;
            super::pack_atlases(&buffer.root, &buffer.declarations.atlases, limit, None)?;
            buffer.recordings(Work::default())?;
            buffer.visit_meshes(visit)
        })?;
        buffer.dependencies = inputs;
        Ok((buffer, meshes))
    }

    // Each list, edit and undo reopens the declared regular files. Reuse
    // validation only while they still have the same local file versions.
    fn catalog(&mut self, work: Work, saving: bool) -> Result<(), Diagnostic> {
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
            .files
            .keys()
            .filter(|path| artwork(path))
            .map(|p| (p.as_path(), None));
        for (relative, audio) in streams.chain(trackers).chain(art) {
            if current.contains_key(relative) {
                continue;
            }
            work.reserve(1)?;
            let name = relative
                .to_str()
                .ok_or("Invalid source name")?
                .replace(std::path::MAIN_SEPARATOR, "/");
            let state = super::source_path(&self.root, &name)
                .and_then(|path| {
                    super::with_input(&path, format_args!("{name}:1"), |f| Ok(version(&f)))
                        .map_err(|e| Diagnostic::new("io", e))
                })
                .map_err(|e| match audio {
                    Some((section, id)) => Diagnostic::at(section, id, &name, &e.detail),
                    None => e,
                })?;
            let changed =
                state.is_none() || Some(&state) != self.dependencies.versions.get(relative);
            current.insert(relative.to_owned(), state);
            let check = || {
                let (size, digest) = self
                    .dependencies
                    .files
                    .get(relative)
                    .ok_or("missing source digest")?;
                verify_content(&self.root.join(relative), &name, *size, digest)
            };
            if audio.is_some() {
                // Reuse the validation for a recording open in another app
                // if the bytes used by the catalog are still the same.
                if changed && !audio_changed {
                    audio_changed = match self.dependencies.headers.get(relative) {
                        Some(old) => {
                            super::streams::wav_headers(&self.root, &name, self.sources, work)
                                .ok()
                                .flatten()
                                .as_ref()
                                != Some(old)
                        }
                        None => check().is_err(),
                    };
                }
            } else if saving || changed {
                check().map_err(|mut e| {
                    if e.code == "invalid" {
                        e.detail.push_str(". Refresh Assets.");
                    }
                    e
                })?;
            }
        }
        if audio_changed {
            let ((), inputs) = Inputs::record(&self.root, || self.recordings(work))?;
            self.dependencies.files.retain(|path, _| artwork(path));
            self.dependencies.files.extend(inputs.files);
            self.dependencies.headers = inputs.headers;
        }
        self.dependencies.versions = current;
        Ok(())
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

    fn validate(&mut self, source: &str, work: Work, saving: bool) -> Result<(), Diagnostic> {
        let candidate = encode_manifest(source)?;
        let base = &self.declarations;
        // A record grant cannot rewrite its own schema, asset ID or Game contract.
        if candidate.fields != base.fields
            || candidate.mesh != base.mesh
            || candidate.skies != base.skies
            || candidate.atlases != base.atlases
            || candidate.trackers != base.trackers
            || candidate.streams != base.streams
            || candidate.actions != base.actions
            || candidate.manifest != base.manifest
        {
            return Err(Diagnostic::new("scope", "changed project declarations"));
        }
        self.catalog(work, saving)?;
        self.unchanged()
    }

    fn change(
        &mut self,
        op: &str,
        revision_read: &Value,
        candidate: &Value,
        work: Work,
    ) -> Result<(), Diagnostic> {
        if !matches!(revision_read, Value::String(s) if *s == self.revision.as_str()) {
            return Err(Diagnostic::new("stale", "read the current revision"));
        }
        let current = self.versions[self.cursor].clone();
        match op {
            "save" => {
                self.validate(&current, work, true)?;
                replace(
                    &self.root.join(NAME),
                    current.as_bytes(),
                    true,
                    |e| Diagnostic::new("io", e),
                    || self.unchanged(),
                )?;
                self.saved = current;
            }
            "edit" => {
                let Value::String(s) = candidate else {
                    return Err("expected document text".into());
                };
                if s.as_bytes().len() > self.limits.input_bytes {
                    return Err(Diagnostic::new("limit", "candidate exceeds host allowance"));
                }
                let source = s.to_str().map_err(|_| "expected UTF-8 text")?;
                self.validate(&source, work, false)?;
                if *source == *current {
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
                self.versions.push_back(Rc::from(&*source));
                self.cursor = keep;
                self.revision = next;
            }
            "undo" | "redo" => {
                let i = if op == "undo" {
                    self.cursor.checked_sub(1)
                } else {
                    Some(self.cursor + 1)
                }
                .filter(|&i| i < self.versions.len())
                .ok_or_else(|| Diagnostic::new("history_empty", "no such version"))?;
                self.validate(&self.versions[i].clone(), work, false)?;
                self.revision = revision()?;
                self.cursor = i;
            }
            _ => unreachable!(),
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
fn copy_scene(lua: &Lua, item: &Item) -> mlua::Result<Value> {
    if let Some(t) = item.as_table_like() {
        let out = lua.create_table()?;
        for (key, child) in t.iter() {
            out.raw_set(key, copy_scene(lua, child)?)?;
        }
        Ok(Value::Table(out))
    } else if let Some(a) = item.as_array() {
        Ok(Value::Table(lua.create_sequence_from(a.iter().map(
            |v| super::scene::number(v).expect("validated transform"),
        ))?))
    } else if let Some(s) = item.as_str() {
        Ok(Value::String(lua.create_string(s)?))
    } else {
        Ok(Value::Number(
            super::scene::number(item.as_value().unwrap()).expect("validated number"),
        ))
    }
}

fn refused(lua: &Lua, error: Diagnostic) -> mlua::Result<(Value, Option<Table>)> {
    let t = lua.create_table()?;
    t.set("code", error.code)?;
    t.set("context", error.context)?;
    t.set("record", error.record)?;
    t.set("field", error.field)?;
    t.set("detail", error.detail)?;
    Ok((Value::Nil, Some(t)))
}

impl Project {
    /// Charge trusted Editor callbacks before parsing or copying a document.
    pub fn charge_source(&self, lua: &Lua, source: &mlua::LuaString) -> mlua::Result<()> {
        let limits = self.0.borrow().limits;
        charge_native(lua, limits.units())?;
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

    /// Borrow the same validated geometry used for export without loading Game source.
    pub fn visit_meshes<T>(
        &self,
        visit: impl FnMut(crate::cartridge::MeshAsset<'_>) -> Result<T, String>,
    ) -> Result<Vec<T>, Diagnostic> {
        self.0.borrow().visit_meshes(visit)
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
        Self::open_with_media(root, limits, 0)
    }

    pub fn open_with_media(
        root: &Path,
        limits: Limits,
        extra_media: usize,
    ) -> Result<Self, Diagnostic> {
        Self::open_with_sources(
            root,
            SourceLimits {
                extra_media,
                artwork_bytes: limits.input_bytes.saturating_add(extra_media),
                ..limits.input_bytes.into()
            },
            limits.history_bytes,
        )
    }

    pub fn open_with_sources(
        root: &Path,
        sources: SourceLimits,
        history_bytes: usize,
    ) -> Result<Self, Diagnostic> {
        Ok(Self::open_with_meshes(root, sources, history_bytes, |_| Ok(()))?.0)
    }

    /// Place each validated mesh during the initial read. The host controls
    /// what to retain, and an error drops all provisional placements.
    pub fn open_with_meshes<T>(
        root: &Path,
        sources: SourceLimits,
        history_bytes: usize,
        visit: impl FnMut(crate::cartridge::MeshAsset<'_>) -> Result<T, String>,
    ) -> Result<(Self, Vec<T>), Diagnostic> {
        let root = root
            .canonicalize()
            .map_err(|_| Diagnostic::new("io", "cannot open project"))?;
        let (document, meshes) = Buffer::load(root, sources, history_bytes, visit)?;
        Ok((Self(Rc::new(RefCell::new(document))), meshes))
    }

    /// Deliberate host reconciliation. Failed reload leaves the dirty session intact.
    pub fn reload(&self) -> Result<(), Diagnostic> {
        let mut b = self.0.borrow_mut();
        *b = Buffer::load(
            b.root.clone(),
            b.sources,
            b.limits.history_bytes,
            |_| Ok(()),
        )?
        .0;
        Ok(())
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
        let vm = HostVm::fixture(Profile::Editor { allow_clock: false }, false)?;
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
        let vm = Self::editor()?;
        let grant = Grant(Rc::new(access));
        vm.run(|lua| {
            let api = lua.create_table()?;
            for op in ["list", "read", "edit", "undo", "redo", "save"] {
                let project = Rc::downgrade(&self.0);
                let lease = Rc::downgrade(&grant.0);
                let call = lua.create_function(
                    move |lua, (name, rev, candidate): (Value, Value, Value)| {
                        let (Some(project), Some(access)) = (project.upgrade(), lease.upgrade())
                        else {
                            return refused(lua, Diagnostic::new("expired", "grant expired"));
                        };
                        if (!matches!(op, "list" | "read") && *access == Access::Read)
                            || (op == "save" && *access != Access::EditAndSave)
                        {
                            return refused(
                                lua,
                                Diagnostic::new("denied", "operation not granted"),
                            );
                        }
                        if (op == "list" && !name.is_nil())
                            || (op != "list" && !matches!(name, Value::String(s) if s == NAME))
                        {
                            return refused(lua, Diagnostic::new("scope", "unknown document"));
                        }
                        let mut b = project.borrow_mut();
                        charge_native(lua, b.limits.units())?;
                        if op != "read" {
                            charge_native(
                                lua,
                                (b.declarations.streams.len() + b.declarations.trackers.len())
                                    as u32,
                            )?;
                            let meter = lua.app_data_ref::<Rc<Meter>>().expect("active dispatch");
                            let reply = if op == "list" { 0 } else { b.limits.units() };
                            let work = Work(Some((&meter, reply)));
                            let check = if op == "list" {
                                b.catalog(work, false)
                            } else {
                                b.change(op, &rev, &candidate, work)
                            };
                            if let Err(e) = check {
                                return refused(lua, e);
                            }
                        }
                        let result = match op {
                            "list" => {
                                let t = lua.create_table()?;
                                t.set("documents", lua.create_sequence_from([NAME])?)?;
                                let assets = lua.create_table()?;
                                for mesh in &b.declarations.mesh {
                                    assets.set(mesh.id.as_str(), mesh.name())?;
                                }
                                for (id, source) in &b.declarations.trackers {
                                    assets.set(id.as_str(), source.as_str())?;
                                }
                                for (id, stream) in &b.declarations.streams {
                                    assets.set(id.as_str(), stream.name.as_str())?;
                                }
                                t.set("assets", assets)?;
                                if !b.declarations.mesh.is_empty() {
                                    t.set(
                                        "meshes",
                                        lua.create_sequence_from(
                                            b.declarations.mesh.iter().map(|m| m.id.as_str()),
                                        )?,
                                    )?;
                                }
                                Value::Table(t)
                            }
                            "read" => {
                                let source = &b.versions[b.cursor];
                                let t = lua.create_table()?;
                                t.set("source", &**source)?;
                                t.set("revision", b.revision.as_str())?;
                                t.set("dirty", source != &b.saved)?;
                                let doc = Document::parse(&**source).expect("validated document");
                                if let Some(scene) = doc.as_table().get("scene") {
                                    t.set("scene", copy_scene(lua, scene)?)?;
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
        Ok((vm, grant))
    }
}

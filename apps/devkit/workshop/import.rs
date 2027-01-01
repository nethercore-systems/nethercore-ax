//! One cancellable DevKit export per open Workshop. No importer runs on a
//! background VM thread. The event loop alone commits the validated result.
use super::{App, Budgets, INPUT_BYTES, Pool, Reservation, Result, projects::Scratch};
use crate::devkit::{DIAGNOSTIC, IMPORT_TIMEOUT as TIMEOUT};
use ax_core::cartridge::{
    MAX_PACKAGED_BYTES, Preview,
    budget::{OwnedReservation, Package, Packages},
    export::{
        SourceLimits,
        document::{Inputs, RefreshCheck},
    },
};
use ax_core::game::limit_worker;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
#[cfg(test)]
use std::time::Duration;
#[expect(dead_code, reason = "Core also uses the synchronous replace wrapper")]
#[path = "../../../src/cartridge/export/publication.rs"]
mod publication;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    pin::Pin,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Waker},
    thread::JoinHandle,
    time::Instant,
};

const LEDGER: usize = 2 * INPUT_BYTES;
const REPLY: usize = LEDGER + DIAGNOSTIC;
const STAGING: usize = MAX_PACKAGED_BYTES + REPLY;
// The parent owns the staged output and ledger. An export also needs the
// verified bytes and a sibling .partial. The OS bounds the worker separately.
pub(super) const JOB: usize = STAGING + 2 * MAX_PACKAGED_BYTES;
const TOO_LARGE: &str =
    "Import report exceeds the staging budget. Reduce the asset list and refresh.";

#[derive(Serialize, Deserialize)]
struct Ledger {
    digest: [u8; 32],
    inputs: Inputs,
    report: String,
    budget: String,
    warnings: bool,
    streams: String,
    samples: String,
    trackers: String,
    total: usize,
    sizes: BTreeMap<String, String>,
}

// A failure keeps its diagnostic allowance. A refused ROM can also use the
// ledger allowance for compiler rows, never a candidate for publication.
// Never redirect arbitrary runtime stderr (including panics) into staging.
pub(crate) fn worker(root: &Path, output: &Path, mut out: impl Write) -> Result<()> {
    let limits = ax_core::cartridge::export::import_memory()
        .filter(|&bytes| bytes > 0)
        .and_then(|bytes| limit_worker(TIMEOUT.as_secs(), bytes));
    let result = if limits.is_some() {
        export(root, output, &mut out)
    } else {
        Err("Cannot bound import worker. Check host resources and retry.".into())
    };
    if let Err(e) = result {
        let text = e.to_string();
        let message = &text[..text.floor_char_boundary(DIAGNOSTIC)];
        out.write_all(message.as_bytes())?;
        return Err(message.into());
    }
    Ok(())
}

pub(super) fn export(root: &Path, output: &Path, mut out: impl Write) -> Result<()> {
    let root = root.canonicalize()?;
    let (build, inputs) = Inputs::compile(&root, super::SOURCES)?;
    let report = build.report();

    let mut bytes = vec![0; LEDGER];
    let mut reply = std::io::Cursor::new(bytes.as_mut_slice());
    let mut project = String::new();
    if let Err(error) = ax_core::cartridge::check_packaged_size(build.bytes()) {
        // Put the cause and remedy ahead of potentially many pages of assets.
        // The worker appends the bounded publication diagnostic and exits 1.
        report.write_summary(&mut project)?;
        project.push('\n');
        build.write_project(&mut project)?;
        write!(
            reply,
            "{project}{}{}{}",
            report.trackers, report.streams, report.samples
        )
        .map_err(|_| TOO_LARGE)?;
        let len = reply.position() as usize;
        out.write_all(&bytes[..len])?;
        return Err(error.into());
    }
    build.write_project(&mut project)?;
    report.write_totals(&mut project)?;
    let mut budget = String::new();
    report.write_budget(&mut budget)?;
    let mut sizes = BTreeMap::new();
    for m in &report.meshes {
        sizes.insert(
            m.id.clone(),
            format!(
                "Source {}   Compiled {}   Stored {}",
                m.original, m.resident, m.stored
            ),
        );
    }
    let ledger = Ledger {
        digest: Sha256::digest(build.bytes()).into(),
        inputs,
        report: project,
        budget,
        warnings: report.warnings().next().is_some(),
        streams: report.streams.to_string(),
        samples: report.samples.to_string(),
        trackers: report.trackers.to_string(),
        total: report.final_bytes,
        sizes,
    };
    serde_json::to_writer(&mut reply, &ledger).map_err(|_| TOO_LARGE)?;
    let len = reply.position() as usize;
    build.publish_after(output, || ledger.inputs.verify(&root, super::SOURCES))?;
    out.write_all(&bytes[..len])?;
    Ok(())
}

// Like Duplicate, accept one portable leaf under the host's working folder.
// Only the host keeps the resolved path and the bytes authorized for replacement.
pub(super) struct Destination {
    path: PathBuf,
    previous: Option<[u8; 32]>,
}

impl Destination {
    fn choose(base: &Path, name: &str) -> Result<Self> {
        crate::launch::leaf(name)?;
        let path = base.join(name);
        publication::output_file(&path)?;
        let previous = Self::snapshot(&path)?;
        Ok(Self { path, previous })
    }

    fn snapshot(path: &Path) -> Result<Option<[u8; 32]>> {
        match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Ok(m) if crate::launch::regular(&m) => (),
            _ => return Err("Choose a regular .axrom output file.".into()),
        }
        let mut hash = Sha256::new();
        let len = std::io::copy(
            &mut File::open(path)?.take(MAX_PACKAGED_BYTES as u64 + 1),
            &mut hash,
        )?;
        if len > MAX_PACKAGED_BYTES as u64 {
            return Err("File exceeds ROM limit. Choose another name.".into());
        }
        Ok(Some(hash.finalize().into()))
    }
}

// Unpublished candidate. The thread owns the independent source comparison
// and normal Console admission. No project, VM or device crosses the boundary.
struct Staged {
    ledger: Ledger,
    package: Package,
    preview: Preview,
}

struct Checked {
    ledger: Ledger,
    sources: RefreshCheck,
    pending: Option<publication::Pending>,
}

impl Staged {
    fn read(
        dir: &Path,
        root: &Path,
        limits: SourceLimits,
        temporary: usize,
        stop: &AtomicBool,
    ) -> Result<Self> {
        let mut bytes = Vec::with_capacity(LEDGER + 1);
        File::open(dir.join("ledger"))?
            .take((LEDGER + 1) as u64)
            .read_to_end(&mut bytes)?;
        if bytes.len() > LEDGER {
            return Err(TOO_LARGE.into());
        }
        let mut ledger: Ledger = serde_json::from_slice(&bytes)?;
        drop(bytes);
        let file = File::open(dir.join("preview.axrom"))?;
        if ledger.total > MAX_PACKAGED_BYTES || file.metadata()?.len() != ledger.total as u64 {
            return Err("Incomplete import. Refresh again.".into());
        }
        let package = Packages::default()
            .read(file, ledger.total)?
            .ok_or("Not enough space to stage import.")?;
        if package.digest() != ledger.digest {
            return Err("Staged ROM changed. Retry export.".into());
        }
        ledger
            .inputs
            .verify_for_refresh(root, limits, Some(stop))
            .map_err(|e| format!("{e}. Refresh again."))?;
        if stop.load(Ordering::Relaxed) {
            return Err("Import cancelled.".into());
        }
        let preview = Preview::read(&package, temporary)?;
        Ok(Self {
            ledger,
            package,
            preview,
        })
    }

    fn reserve(budgets: &Budgets) -> Result<OwnedReservation> {
        budgets
            .hold_temporary(LEDGER + INPUT_BYTES + 1)
            .map_err(|_| "Not enough space to verify import. Close the preview and retry.".into())
    }

    async fn upload<T>(
        mut self: Box<Self>,
        mut place: impl AsyncFnMut(ax_core::cartridge::MeshAsset<'_>) -> std::result::Result<T, String>,
    ) -> Result<(Box<Self>, Vec<T>)> {
        let mut assets = Vec::new();
        while let Some(mesh) = self.preview.next_asset() {
            if !self.ledger.sizes.contains_key(mesh.id) {
                return Err("Mesh report changed. Refresh again.".into());
            }
            assets.push(place(mesh).await?);
            // Keep one placement per turn, including a fresh turn for
            // final source verification after the last placement.
            crate::surface::next_turn().await;
        }
        if assets.len() != self.ledger.sizes.len() {
            return Err("Incomplete mesh report".into());
        }
        Ok((self, assets))
    }

    // The last upload has drained. Release the decoded preview here rather
    // than during the swap, then check the sources after syncing any output.
    fn finish(
        self,
        output: Option<&Path>,
        root: &Path,
        limits: SourceLimits,
        stop: &AtomicBool,
    ) -> std::result::Result<Checked, String> {
        drop(self.preview);
        if stop.load(Ordering::Relaxed) {
            return Err("Import cancelled.".into());
        }
        let pending = output
            .map(|path| publication::Pending::write(path, &self.package))
            .transpose()?;
        drop(self.package);
        let sources = self
            .ledger
            .inputs
            .recheck_refresh_until(root, limits, Some(stop))
            .map_err(|e| format!("{e}. Refresh again."))?;
        Ok(Checked {
            ledger: self.ledger,
            sources,
            pending,
        })
    }
}

// Device resources stay on the event loop. Keep the worker's reservations
// with this candidate until the final check is joined, even on Stop.
struct Charges {
    _read: OwnedReservation,
    _resident: OwnedReservation,
}

type Upload<'a, T> = Pin<Box<dyn Future<Output = Result<(Box<Staged>, Vec<T>)>> + 'a>>;

enum Stage<'a, T> {
    Launching(JoinHandle<std::io::Result<Child>>),
    Building(Child),
    Checking {
        task: JoinHandle<std::result::Result<Box<Staged>, String>>,
        read: OwnedReservation,
    },
    Uploading {
        task: Upload<'a, T>,
        charges: Charges,
    },
    Finalizing {
        task: JoinHandle<std::result::Result<Checked, String>>,
        assets: Vec<T>,
        _charges: Charges,
    },
}

pub(super) struct Import<'a, T = ()> {
    stage: Option<Stage<'a, T>>,
    stop: Arc<AtomicBool>,
    output: Option<Destination>,
    scratch: Scratch,
    revision: String,
    started: Instant,
    _staging: Reservation<'a>,
}

impl<T> Drop for Import<'_, T> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let mut child = match self.stage.take() {
            Some(Stage::Launching(task)) => match task.join() {
                Ok(Ok(child)) => child,
                _ => return,
            },
            Some(Stage::Building(child)) => child,
            Some(Stage::Checking { task, read: _read }) => {
                let _ = task.join();
                return;
            }
            Some(Stage::Finalizing { task, _charges, .. }) => {
                let _ = task.join();
                return;
            }
            _ => return,
        };
        if !matches!(child.try_wait(), Ok(Some(_))) {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl<'a, T> Import<'a, T> {
    fn start(
        app: &App,
        budgets: &'a Budgets,
        executable: &Path,
        output: Option<Destination>,
    ) -> Result<Self> {
        let project = app.project.as_ref().ok_or("Open a project first")?;
        let (root, _) = project.preview_inputs().map_err(|e| e.detail)?;
        let staging = budgets
            .reserve(
                Pool::Temporary,
                if output.is_some() { JOB } else { STAGING },
            )
            .map_err(
                |_| "Not enough import space. Wait for the current import to finish and retry.",
            )?;
        let scratch = Scratch::new()?;
        let mut command = Command::new(executable);
        // The offline sky baker uses scoped workers. glibc's per-thread
        // arenas otherwise exhaust the importer's address space on many cores.
        #[cfg(target_os = "linux")]
        command
            .env("MALLOC_ARENA_MAX", "1")
            .env("RUST_MIN_STACK", "524288");
        command
            .current_dir(&scratch.0)
            .arg("export")
            .arg(root)
            .args(["preview.axrom", "--workshop"])
            .stdin(Stdio::null())
            .stdout(File::create_new(scratch.0.join("ledger"))?)
            .stderr(Stdio::null());
        // Windows can spend hundreds of milliseconds starting a fresh build.
        let launch = std::thread::Builder::new().spawn(move || command.spawn())?;
        Ok(Self {
            stage: Some(Stage::Launching(launch)),
            stop: Arc::new(AtomicBool::new(false)),
            output,
            scratch,
            revision: project.revision(),
            started: Instant::now(),
            _staging: staging,
        })
    }

    fn poll(
        &mut self,
        app: &mut App,
        budgets: &Budgets,
        place: impl AsyncFnMut(ax_core::cartridge::MeshAsset<'_>) -> std::result::Result<T, String> + 'a,
    ) -> Result<Option<(Option<App>, Vec<T>)>>
    where
        T: 'a,
    {
        match self.stage.as_mut().expect("active import") {
            Stage::Launching(_) | Stage::Building(_) => {
                if !self.ready()? {
                    return Ok(None);
                }
                let project = app.project.as_ref().ok_or("Project closed")?;
                let (root, limits) = project.preview_sources().map_err(|e| e.detail)?;
                let read = Staged::reserve(budgets)?;
                let temporary = budgets.remaining(Pool::Temporary);
                let dir = self.scratch.0.clone();
                let cancel = self.stop.clone();
                let task = std::thread::Builder::new().spawn(move || {
                    Staged::read(&dir, &root, limits, temporary, &cancel)
                        .map(Box::new)
                        .map_err(|e| e.to_string())
                })?;
                self.stage = Some(Stage::Checking { task, read });
            }
            Stage::Checking { task, .. } => {
                if !task.is_finished() {
                    return Ok(None);
                }
                let Some(Stage::Checking { task, read }) = self.stage.take() else {
                    unreachable!()
                };
                let staged = task.join().map_err(|_| "Source check stopped.")??;
                let resident = staged.preview.retain(budgets)?;
                self.stage = Some(Stage::Uploading {
                    task: Box::pin(staged.upload(place)),
                    charges: Charges {
                        _read: read,
                        _resident: resident,
                    },
                });
            }
            Stage::Uploading { task, .. } => {
                let Poll::Ready(done) = task.as_mut().poll(&mut Context::from_waker(Waker::noop()))
                else {
                    return Ok(None);
                };
                let (staged, assets) = done?;
                let project = app.project.as_ref().ok_or("Project closed")?;
                let (root, limits) = project.preview_sources().map_err(|e| e.detail)?;
                let Some(Stage::Uploading { charges, .. }) = self.stage.take() else {
                    unreachable!()
                };
                let output = self.output.as_ref().map(|dest| dest.path.clone());
                let stop = self.stop.clone();
                let task = std::thread::Builder::new()
                    .spawn(move || staged.finish(output.as_deref(), &root, limits, &stop))?;
                self.stage = Some(Stage::Finalizing {
                    task,
                    assets,
                    _charges: charges,
                });
            }
            Stage::Finalizing { task, .. } => {
                if !task.is_finished() {
                    return Ok(None);
                }
                let Some(Stage::Finalizing {
                    task,
                    assets,
                    _charges,
                }) = self.stage.take()
                else {
                    unreachable!()
                };
                let checked = task.join().map_err(|_| "Source check stopped.")??;
                let digest = checked.ledger.digest;
                let replacement = app.adopt(self.output.as_ref(), &self.revision, checked)?;
                app.published = self.output.as_ref().map(|d| (d.path.clone(), digest));
                return Ok(Some((replacement, assets)));
            }
        }
        Ok(None)
    }

    pub(super) fn uploading(&self) -> bool {
        matches!(self.stage, Some(Stage::Uploading { .. }))
    }

    pub(super) fn finalizing(&self) -> bool {
        matches!(self.stage, Some(Stage::Finalizing { .. }))
    }

    fn cancelling(&self) -> bool {
        self.stop.store(true, Ordering::Relaxed);
        match &self.stage {
            Some(Stage::Launching(task)) => !task.is_finished(),
            Some(Stage::Checking { task, .. }) => !task.is_finished(),
            Some(Stage::Finalizing { task, .. }) => !task.is_finished(),
            _ => false,
        }
    }

    fn child(&mut self) -> Result<Option<&mut Child>> {
        if let Some(Stage::Launching(task)) = &self.stage {
            if !task.is_finished() {
                return Ok(None);
            }
            let Some(Stage::Launching(task)) = self.stage.take() else {
                unreachable!()
            };
            self.stage = Some(Stage::Building(
                task.join().map_err(|_| "Importer stopped.")??,
            ));
        }
        let Some(Stage::Building(child)) = &mut self.stage else {
            unreachable!()
        };
        Ok(Some(child))
    }

    fn ready(&mut self) -> Result<bool> {
        let Some(child) = self.child()? else {
            return Ok(false);
        };
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                let mut text = String::new();
                let reply = File::open(self.scratch.0.join("ledger"))?;
                if reply.metadata()?.len() > REPLY as u64 {
                    return Err(TOO_LARGE.into());
                }
                reply.take(REPLY as u64).read_to_string(&mut text)?;
                if text.is_empty() {
                    return Err("Import stopped. Check available memory and retry.".into());
                }
                return Err(text.into());
            }
            return Ok(true);
        }
        if self.started.elapsed() > TIMEOUT {
            return Err("Import timed out. Reduce the source size and retry.".into());
        }
        Ok(false)
    }
}

#[test]
#[ignore = "build ax-devkit beside deps before testing the import process"]
fn import_process() -> Result<()> {
    let exe = std::env::current_exe()?;
    let kit = exe
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("ax-devkit{}", std::env::consts::EXE_SUFFIX));
    let scratch = Scratch::new()?;
    let root = scratch.0.join("room");
    crate::examples::EXAMPLES
        .iter()
        .find(|e| e.name == "room")
        .unwrap()
        .copy(&root)?;
    // Refresh a saved module larger than the editor's document window.
    let main = root.join("main.luau");
    let room = root.join("room.luau");
    let mut code = format!("--@module game 1\n{}", std::fs::read_to_string(&main)?).into_bytes();
    code.resize(INPUT_BYTES + 1, b' ');
    std::fs::write(&room, &code)?;
    std::fs::write(&main, "--@import level room\nreturn level\n")?;
    let app = App::start(Some(&root))?;
    let budgets = Budgets::new(32 << 20);
    let jobs = Budgets::new(JOB);
    let start = || Import::start(&app, &jobs, &kit, None);
    let pressure = jobs.reserve(Pool::Temporary, JOB - STAGING + 1).unwrap();
    assert!(start().is_err());
    drop(pressure);
    let released = |path: &Path| -> Result<()> {
        assert!(!path.try_exists()?);
        for pool in [Pool::Temporary, Pool::Resident, Pool::PlannedGraphics] {
            assert_eq!(jobs.usage(pool).live, 0);
            assert_eq!(budgets.usage(pool).live, 0);
        }
        Ok(())
    };
    let discard = |job: Import<'_>| {
        let path = job.scratch.0.clone();
        drop(job);
        released(&path)
    };
    #[cfg(not(windows))]
    {
        let cancelled = start()?;
        assert_eq!(jobs.usage(Pool::Temporary).live, STAGING);
        discard(cancelled)?;
        assert!(!app.state.get::<bool>("costs")?);
    }
    #[cfg(windows)]
    for attempt in 1..=3 {
        use std::os::windows::io::{AsHandle, AsRawHandle};
        use windows_sys::Win32::{
            Foundation::WAIT_OBJECT_0,
            System::Threading::{GetExitCodeProcess, WaitForSingleObject},
        };
        let mut cancelled = start()?;
        let path = cancelled.scratch.0.clone();
        let child = loop {
            if let Some(child) = cancelled.child()? {
                break child;
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        let process = child.as_handle().try_clone_to_owned()?;
        let reply = File::open(path.join("ledger"))?;
        assert_eq!(jobs.usage(Pool::Temporary).live, STAGING);
        let running = child.try_wait()?.is_none();
        let before = Instant::now();
        drop(cancelled);
        let elapsed = before.elapsed();
        let handle = process.as_raw_handle();
        let mut code = 0;
        // SAFETY: the owned duplicate keeps this exact process handle open for
        // both calls; code is writable. A zero wait cannot finish Drop's job.
        unsafe {
            assert_eq!(WaitForSingleObject(handle, 0), WAIT_OBJECT_0);
            assert_ne!(GetExitCodeProcess(handle, &mut code), 0);
        }
        released(&path)?;
        assert!(!app.state.get::<bool>("costs")?);
        // Windows kill and ordinary worker errors both exit 1. A complete
        // ledger can precede either normal exit or a late kill; neither counts.
        assert!(matches!(code, 0 | 1), "unexpected worker exit: {code}");
        let len = reply.metadata()?.len();
        if len == 0 {
            assert_eq!(code, 1);
            assert!(running, "worker stopped before cancellation");
            eprintln!("live import drop: {elapsed:?}");
            break;
        }
        assert!(len <= LEDGER as u64);
        let _: Ledger = serde_json::from_reader(std::io::BufReader::new(reply.take(len)))?;
        assert!(
            attempt < 3,
            "inconclusive: worker completed its ledger before cancellation"
        );
    }
    let run = || -> Result<_> {
        let mut job = start()?;
        while !job.ready()? {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(job)
    };
    let commit = |job: &Import<'_>| {
        app.refresh(None, &job.revision, &job.scratch.0, &budgets, |m| {
            Ok(m.parts.iter().map(|p| p.geometry().len()).sum::<usize>())
        })
    };
    // Closing after the worker exits but before publication discards staging.
    let ready = run()?;
    assert!(ready.scratch.0.join("preview.axrom").is_file());
    assert_eq!(jobs.usage(Pool::Temporary).live, STAGING);
    discard(ready)?;
    assert!(!app.state.get::<bool>("costs")?);
    let job = run()?;
    assert_eq!(jobs.usage(Pool::Temporary).live, STAGING);
    let ledger = job.scratch.0.join("ledger");
    let mut reply = std::fs::read(&ledger)?;
    let parsed: Ledger = serde_json::from_slice(&reply)?;
    assert!(serde_json::to_string(&parsed.inputs)?.contains("ax.toml"));
    reply.resize(LEDGER, b' ');
    std::fs::write(&ledger, &reply)?;
    assert_eq!(commit(&job)?.1, [240, 384]);
    let prior = app.state.get::<mlua::Table>("costs")?;
    let report = prior.get::<String>(2)?;
    reply.push(b' ');
    std::fs::write(&ledger, &reply)?;
    assert_eq!(commit(&job).err().unwrap().to_string(), TOO_LARGE);
    std::fs::write(&ledger, &reply[..LEDGER])?;
    let failed = app.refresh(None, &job.revision, &job.scratch.0, &budgets, |m| {
        if m.id == "globe" {
            Err("upload refused".into())
        } else {
            Ok(())
        }
    });
    assert_eq!(failed.err().unwrap().to_string(), "upload refused");
    assert_eq!(prior, app.state.get::<mlua::Table>("costs")?);
    code[INPUT_BYTES] = b'\n';
    std::fs::write(&room, &code)?;
    assert!(
        commit(&job)
            .err()
            .unwrap()
            .to_string()
            .contains("room.luau changed. Refresh again.")
    );
    code[INPUT_BYTES] = b' ';
    std::fs::write(&room, &code)?;
    let source = root.join("globe/mesh.json");
    let mut bytes = std::fs::read(&source)?;
    bytes.push(b' ');
    std::fs::write(&source, &bytes)?;
    assert!(
        commit(&job)
            .err()
            .unwrap()
            .to_string()
            .contains("mesh.json changed. Refresh again.")
    );
    assert_eq!(prior, app.state.get::<mlua::Table>("costs")?);
    discard(job)?;

    // A valid catalog can exhaust the report budget before the source budget.
    let manifest = root.join("ax.toml");
    let original = std::fs::read_to_string(&manifest)?;
    let mut rows = String::from("[meshes]\n");
    for i in 0..1900 {
        let name = format!("prop{i:04}");
        let dir = root.join(&name);
        std::fs::create_dir(&dir)?;
        std::fs::write(
            dir.join("mesh.json"),
            r#"{"positions":[[0,0,0],[0,0,1],[1,0,0]],"triangles":[[0,1,2]]}"#,
        )?;
        rows.push_str(&format!("{name} = \"{name}/mesh.json\"\n"));
    }
    std::fs::write(&manifest, original.replace("[meshes]", &rows))?;
    assert!(run().err().unwrap().to_string().contains(TOO_LARGE));
    assert_eq!(prior, app.state.get::<mlua::Table>("costs")?);
    std::fs::write(&manifest, &original)?;
    // Recover from malformed artwork with a source larger than the old 8 MiB grant.
    let allowance = (8 << 20) + 1;
    let saved_len = bytes.len() - 1;
    std::fs::write(&source, b"[]")?;
    let refusal = run().err().unwrap().to_string();
    assert!(refusal.contains("expected an object"), "{refusal}");
    std::fs::write(&source, &bytes[..saved_len])?;
    assert_eq!(prior, app.state.get::<mlua::Table>("costs")?);

    // New scene changes the live document, not the worker's saved inputs.
    let job = run()?;
    let project = app.project.as_ref().unwrap();
    assert_eq!(job.revision, project.revision());
    let key = |event, text| app.dispatch(event, text, [0.; 2], [1152, 768]);
    key("Down", "")?;
    key("Enter", "")?;
    key("text", "annex")?;
    key("Enter", "")?;
    let reject_stale = |dirty| -> Result<()> {
        assert_eq!(app.state.get::<bool>("dirty")?, dirty);
        assert_ne!(job.revision, project.revision());
        assert_eq!(
            commit(&job).err().unwrap().to_string(),
            "Document changed. Refresh again."
        );
        assert_eq!(prior, app.state.get::<mlua::Table>("costs")?);
        assert_eq!(prior.get::<String>(2)?, report);
        Ok(())
    };
    reject_stale(true)?;
    for _ in 0..4 {
        key("Tab", "")?;
    }
    assert_eq!(app.state.get::<String>("focus")?, "undo");
    key("Enter", "")?;
    reject_stale(false)?;
    discard(job)?;

    bytes.resize(allowance, b' ');
    std::fs::write(&source, &bytes)?;
    let retry = run()?;
    assert_eq!(commit(&retry)?.1, [240, 384]);
    let current = app.state.get::<mlua::Table>("costs")?;
    assert_ne!(current, prior);
    assert!(
        current
            .get::<String>("globe")?
            .starts_with(&format!("Source {allowance} "))
    );
    discard(retry)?;

    // Release Cancel on either side of publication. Service each request immediately.
    let mut app = app;
    let geometry = async |m: ax_core::cartridge::MeshAsset<'_>| {
        Ok(m.parts.iter().map(|p| p.geometry().len()).sum::<usize>())
    };
    let mut slot = None;
    let mut assets = Vec::new();
    app.click("assets")?;
    app.click("nextMesh")?;
    let size = [1152, 768];
    let release = |app: &App, point: [f64; 2]| -> Result<()> {
        app.dispatch("up", "", point, size)?;
        assert!(!app.state.get::<bool>("capture")?);
        assert_eq!(app.state.get::<String>("mesh")?, "globe");
        Ok(())
    };
    for cancel_first in [true, false] {
        app.click("refresh")?;
        app.request_import(&mut slot, &jobs, &kit, &root)?;
        let job = slot.as_mut().unwrap();
        let path = job.scratch.0.clone();
        while !job.ready()? {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!app.poll_import(&mut slot, &mut assets, &budgets, geometry)?);
        assert!(matches!(
            slot.as_ref().unwrap().stage,
            Some(Stage::Checking { .. })
        ));
        assert_eq!(
            budgets.usage(Pool::Temporary).live,
            LEDGER + INPUT_BYTES + 1
        );
        // A second Refresh cannot replace the completed but still
        // cancellable job. The event-loop slot owns this exclusion.
        app.state.set("request", "refresh")?;
        assert_eq!(
            app.request_import(&mut slot, &jobs, &kit, &root)
                .unwrap_err()
                .to_string(),
            "Import already running"
        );
        assert_eq!(slot.as_ref().unwrap().scratch.0, path);
        let cancel = app.point("cancelImport")?;
        app.dispatch("down", "", cancel, size)?;
        assert_eq!(app.state.get::<String>("capture")?, "cancelImport");
        if cancel_first {
            release(&app, cancel)?;
            assert_eq!(app.state.get::<String>("request")?, "cancelImport");
            app.request_import(&mut slot, &jobs, &kit, &root)?;
            while slot.is_some() {
                app.poll_import(&mut slot, &mut assets, &budgets, async |_| {
                    panic!("cancelled")
                })?;
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(app.state.get::<String>("message")?, "Refresh cancelled.");
            assert_eq!(current, app.state.get::<mlua::Table>("costs")?);
            assert!(assets.is_empty());
        } else {
            while !app.poll_import(&mut slot, &mut assets, &budgets, geometry)? {
                std::thread::sleep(Duration::from_millis(5));
            }
            release(&app, cancel)?;
            assert!(!app.state.get::<bool>("request")?);
            assert_eq!(app.state.get::<String>("message")?, "Already committed.");
            assert_ne!(current, app.state.get::<mlua::Table>("costs")?);
            assert_eq!(assets, [240, 384]);
        }
        app.highlighted("refresh", size)?;
        assert!(slot.is_none() && !app.state.get::<bool>("importing")?);
        released(&path)?;
    }
    // Slot-level guard: a late cancellation cannot undo a committed import.
    app.state.set("request", "cancelImport")?;
    app.request_import(&mut slot, &jobs, &kit, &root)?;
    assert_eq!(app.state.get::<String>("message")?, "Already committed.");
    assert_eq!(assets, [240, 384]);
    // A failed worker must not displace either the report or live placements.
    let good = app.state.get::<mlua::Table>("costs")?;
    let moved = root.join("ball");
    std::fs::rename(root.join("globe"), &moved)?;
    for corrected in [false, true] {
        if corrected {
            std::fs::write(
                &manifest,
                original.replace("globe/mesh.json", "ball/mesh.json"),
            )?;
        }
        app.click("refresh")?;
        app.request_import(&mut slot, &jobs, &kit, &root)?;
        let path = slot.as_ref().unwrap().scratch.0.clone();
        let cancel = app.point("cancelImport")?;
        app.dispatch("down", "", cancel, size)?;
        while !app.poll_import(&mut slot, &mut assets, &budgets, geometry)? {
            std::thread::sleep(Duration::from_millis(5));
        }
        release(&app, cancel)?;
        assert!(!app.state.get::<bool>("request")?);
        app.highlighted("refresh", size)?;
        released(&path)?;
        assert_eq!(assets, [240, 384]);
        let costs = app.state.get::<mlua::Table>("costs")?;
        if corrected {
            assert_eq!(app.state.get::<String>("message")?, "Already committed.");
            assert!(costs.get::<String>(2)?.contains("ball/mesh.json"));
            assert!(!app.state.get::<bool>("importError")?);
        } else {
            assert_eq!(costs, good);
            let error = app.state.get::<String>("importError")?;
            assert!(
                app.state
                    .get::<String>("message")?
                    .starts_with("Refresh failed")
            );
            assert!(
                error.contains("globe/mesh.json") && error.contains("restore"),
                "{error}"
            );
        }
    }
    let output = scratch.0.join("room.axrom");
    let partial = output.with_added_extension("partial");
    let prior = b"last good";
    let start_export = |app: &mut App| -> Result<_> {
        let mut slot = None;
        app.click("export")?;
        app.dispatch("text", "room.axrom", [0.; 2], size)?;
        app.dispatch("Enter", "", [0.; 2], size)?;
        app.request_import(&mut slot, &jobs, &kit, &scratch.0)?;
        assert!(slot.is_none());
        app.click("replace")?;
        app.request_import(&mut slot, &jobs, &kit, &scratch.0)?;
        assert_eq!(jobs.usage(Pool::Temporary).live, JOB);
        Ok(slot)
    };
    for case in [
        "live",
        "cancel",
        "cancelBand",
        "cancelAfter",
        "cancelReady",
        "partial",
        "destination",
        "partialReady",
        "destinationReady",
        "source",
        "sourceAfter",
        "sourceReady",
        "manifestReady",
        "truncated",
        "corrupt",
        "commit",
    ] {
        std::fs::write(&output, prior)?;
        let saved_manifest = std::fs::read(&manifest)?;
        if case == "manifestReady" {
            // Restore the editor's original document after the worker has
            // checked a different one. saved_current() alone would pass.
            std::fs::write(&manifest, [saved_manifest.as_slice(), b" "].concat())?;
        }
        let placed = std::cell::Cell::new(0);
        let mut slot = start_export(&mut app)?;
        let job = slot.as_mut().unwrap();
        let dir = job.scratch.0.clone();
        if case != "live" {
            while !job.ready()? {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let cancel = app.point("cancelExport")?;
        let src = root.join("main.luau");
        let saved = std::fs::read(&src)?;
        let staged = dir.join("preview.axrom");
        // Keep a writer open for the same-length edit. On Windows even an
        // unchanged timestamp/USN then requires reading the actual bytes.
        let writer = (case == "sourceAfter")
            .then(|| std::fs::OpenOptions::new().write(true).open(&src))
            .transpose()?;
        if matches!(case, "cancelBand" | "cancelAfter" | "sourceAfter") {
            while placed.get() == 0 {
                assert!(
                    !app.poll_import(&mut slot, &mut assets, &budgets, async |m| {
                        placed.set(placed.get() + 1);
                        if case == "cancelBand" {
                            crate::surface::next_turn().await;
                            panic!("resumed cancelled upload");
                        }
                        geometry(m).await
                    })?
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(placed.get(), 1, "{case}: expected one placement");
            assert!(slot.is_some());
            assert_eq!(std::fs::read(&output)?, prior);
            assert_eq!(assets, [240, 384]);
        }
        if case.ends_with("Ready") {
            // Suspend the window after the worker finishes. It can stage,
            // but it cannot swap the preview or publish the ROM itself.
            while !slot.as_ref().unwrap().finalizing() {
                assert!(!app.poll_import(&mut slot, &mut assets, &budgets, geometry)?);
                std::thread::sleep(Duration::from_millis(5));
            }
            let Some(Stage::Finalizing { task, .. }) = &slot.as_ref().unwrap().stage else {
                unreachable!()
            };
            while !task.is_finished() {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(std::fs::read(&partial)?, std::fs::read(&staged)?);
            assert_eq!(std::fs::read(&output)?, prior);
            assert!(budgets.usage(Pool::Resident).live > 0);
            assert_eq!(assets, [240, 384]);
        }
        app.dispatch("down", "", cancel, size)?;
        let expected = match case {
            "live" | "cancel" | "cancelBand" | "cancelAfter" | "cancelReady" => {
                app.dispatch("up", "", cancel, size)?;
                app.request_import(&mut slot, &jobs, &kit, &scratch.0)?;
                while slot.is_some() {
                    app.poll_import(&mut slot, &mut assets, &budgets, async |_| {
                        panic!("cancelled")
                    })?;
                    std::thread::sleep(Duration::from_millis(5));
                }
                assert_eq!(app.state.get::<String>("message")?, "Export cancelled.");
                assert_eq!(std::fs::read(&output)?, prior);
                assert!(!partial.try_exists()?);
                assert_eq!(assets, [240, 384]);
                released(&dir)?;
                continue;
            }
            "partial" => {
                std::fs::write(&partial, b"other")?;
                "cannot create staging file"
            }
            "destination" | "destinationReady" => {
                std::fs::write(&output, b"different")?;
                "Output changed"
            }
            "partialReady" => {
                let mut bytes = std::fs::read(&partial)?;
                bytes[0] ^= 1;
                std::fs::write(&partial, bytes)?;
                "Staged ROM changed"
            }
            "manifestReady" => {
                std::fs::write(&manifest, saved_manifest)?;
                "ax.toml changed"
            }
            "source" => {
                std::fs::write(&src, [saved.as_slice(), b" "].concat())?;
                "main.luau changed"
            }
            "sourceAfter" | "sourceReady" => {
                let mut changed = saved.clone();
                changed[0] ^= 1;
                let modified = std::fs::metadata(&src)?.modified()?;
                std::fs::write(&src, changed)?;
                if let Some(file) = &writer {
                    file.set_modified(modified)?;
                }
                "main.luau changed"
            }
            "truncated" => {
                std::fs::write(&staged, prior)?;
                "Incomplete import"
            }
            "corrupt" => {
                let mut data = std::fs::read(&staged)?;
                data[0] ^= 1;
                std::fs::write(&staged, data)?;
                "Staged ROM changed"
            }
            _ => "",
        };
        let before = std::fs::read(&output)?;
        let candidate = std::fs::read(&staged)?;
        while !app.poll_import(&mut slot, &mut assets, &budgets, geometry)? {
            std::thread::sleep(Duration::from_millis(5));
            assert_eq!(std::fs::read(&output)?, before, "{case}: published early");
            assert_eq!(assets, [240, 384], "{case}: swapped early");
        }
        app.dispatch("up", "", cancel, size)?;
        assert!(!app.state.get::<bool>("request")?);
        assert_eq!(assets, [240, 384]);
        assert_eq!(
            app.state.get::<mlua::Table>("costs")?.get::<bool>(3)?,
            case != "commit"
        );
        if case == "commit" {
            assert_eq!(app.state.get::<String>("message")?, "Already committed.");
            assert_eq!(std::fs::read(&output)?, candidate);
        } else {
            let error = app.state.get::<String>("importError")?;
            assert!(error.contains(expected), "{case}: {error}");
            assert_eq!(std::fs::read(&output)?, before);
        }
        if case == "partial" {
            assert_eq!(std::fs::read(&partial)?, b"other");
            std::fs::remove_file(&partial)?;
        }
        assert!(!partial.try_exists()?);
        if matches!(case, "source" | "sourceAfter" | "sourceReady") {
            std::fs::write(&src, &saved)?;
            assert_eq!(std::fs::read(&src)?, saved);
        }
        released(&dir)?;
        app.click("back")?;
    }
    eprintln!(
        "Import peaks: parent staging and publication {}, temporary {}, resident {}, graphics {}",
        jobs.usage(Pool::Temporary).peak,
        budgets.usage(Pool::Temporary).peak,
        budgets.usage(Pool::Resident).peak,
        budgets.usage(Pool::PlannedGraphics).peak
    );
    Ok(())
}

impl App {
    pub(super) fn import_failed(&self, error: &dyn std::fmt::Display) -> Result<()> {
        let text = error.to_string();
        // Failure replies are bounded plain text. Only a complete size header
        // from a refused build can be pinned, never an asset diagnostic.
        let refused = text
            .lines()
            .next()
            .and_then(|s| s.strip_prefix("ROM size [################] "))
            .and_then(|s| s.strip_suffix(&format!(" / {MAX_PACKAGED_BYTES} B")))
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|&n| n > MAX_PACKAGED_BYTES);
        self.state.set("refusedSize", refused)?;
        self.state.set("section", mlua::Nil)?;
        self.state
            .set("importError", &text[..text.floor_char_boundary(REPLY)])?;
        let panel = self.state.get::<Option<String>>("panel")?;
        let export = panel.as_deref() == Some("export");
        self.state.set("exportFailed", export)?;
        let message = if export {
            self.state.set("panel", "ledger")?;
            self.state.set("focus", "back")?;
            "Export failed. No file published."
        } else if panel.as_deref() == Some("ledger") {
            ""
        } else {
            "Refresh failed. See Assets / Import error."
        };
        self.state.set("message", message)?;
        Ok(())
    }

    fn stage_ledger(&self, ledger: &Ledger) -> Result<mlua::Table> {
        Ok(self.vm.run(|lua| {
            let table = lua.create_table()?;
            for (id, text) in &ledger.sizes {
                table.set(id.as_str(), text.as_str())?;
            }
            table.set(
                1,
                format!(
                    "ROM {}   Remaining {} bytes",
                    ledger.total,
                    MAX_PACKAGED_BYTES - ledger.total
                ),
            )?;
            table.set(2, ledger.report.as_str())?;
            table.set(8, ledger.warnings)?;
            table.set(9, ledger.budget.as_str())?;
            table.set(10, ledger.total)?;
            // String keys belong to mesh IDs, including "streams" and "trackers".
            for (slot, text) in [
                (4, &ledger.streams),
                (5, &ledger.trackers),
                (7, &ledger.samples),
            ] {
                if !text.is_empty() {
                    table.set(slot, text.as_str())?;
                }
            }
            Ok(table)
        })?)
    }

    #[cfg(test)]
    pub(super) fn refresh<T>(
        &self,
        output: Option<&Destination>,
        revision: &str,
        dir: &Path,
        budgets: &Budgets,
        place: impl FnMut(ax_core::cartridge::MeshAsset<'_>) -> std::result::Result<T, String>,
    ) -> Result<(Option<App>, Vec<T>)> {
        let (root, limits) = self
            .project
            .as_ref()
            .unwrap()
            .preview_sources()
            .map_err(|e| e.detail)?;
        let _read = Staged::reserve(budgets)?;
        let staged = Staged::read(
            dir,
            &root,
            limits,
            budgets.remaining(Pool::Temporary),
            &AtomicBool::new(false),
        )?;
        let _resident = staged.preview.retain(budgets)?;
        let mut place = place;
        let (staged, assets) =
            pollster::block_on(Box::new(staged).upload(async |mesh| place(mesh)))?;
        let checked = staged.finish(
            output.map(|d| d.path.as_path()),
            &root,
            limits,
            &AtomicBool::new(false),
        )?;
        Ok((self.adopt(output, revision, checked)?, assets))
    }

    fn adopt(
        &self,
        output: Option<&Destination>,
        revision: &str,
        Checked {
            ledger,
            pending,
            sources,
        }: Checked,
    ) -> Result<Option<App>> {
        let project = self.project.as_ref().ok_or("Project closed")?;
        if project.revision() != revision || self._lease.is_none() {
            return Err("Document changed. Refresh again.".into());
        }
        let (root, _) = project.preview_sources().map_err(|e| e.detail)?;
        if output.is_some() && self.state.get::<bool>("dirty")? {
            return Err("Save changes before export.".into());
        }
        let replacement = if project.saved_current() {
            None
        } else {
            if output.is_some() {
                return Err("ax.toml changed. Reopen the project.".into());
            }
            if self.state.get::<bool>("dirty")? || self.state.get::<bool>("typing")? {
                return Err("ax.toml changed. Resolve unsaved edits before refreshing.".into());
            }
            if !self.state.get::<bool>("assets")? || self.state.get::<bool>("panel")? {
                return Err("ax.toml changed. Return to Assets and refresh.".into());
            }
            let reopened = project.reopened(&ledger.inputs).map_err(|e| e.detail)?;
            let next = App::bind(Some(std::rc::Rc::new(reopened)))?;
            for key in [
                "selected",
                "mesh",
                "angle",
                "zoom",
                "sceneAngle",
                "sceneZoom",
                "sizePin",
                "high",
                "assets",
                "focus",
                "group",
            ] {
                match self.state.get::<mlua::Value>(key)? {
                    mlua::Value::String(s) => next.state.set(key, s.to_str()?.as_ref())?,
                    mlua::Value::Number(n) => next.state.set(key, n)?,
                    mlua::Value::Integer(n) => next.state.set(key, n)?,
                    mlua::Value::Boolean(b) => next.state.set(key, b)?,
                    _ => (),
                }
            }
            Some(next)
        };
        let target = replacement.as_ref().unwrap_or(self);
        let data = target.stage_ledger(&ledger)?;
        ledger
            .inputs
            .confirm_refresh(&root, sources)
            .map_err(|e| format!("{}. Refresh again.", e.detail))?;
        if let Some(dest) = output {
            data.set(6, format!("{} bytes", ledger.total))?;
            let pending = pending.ok_or("Missing staged output.")?;
            // Both files may have changed while the window was inactive.
            if Destination::snapshot(pending.path())? != Some(ledger.digest) {
                return Err("Staged ROM changed. Retry export.".into());
            }
            if Destination::snapshot(&dest.path)? != dest.previous {
                return Err("Output changed. Choose the destination again.".into());
            }
            pending.commit(&dest.path, dest.previous.is_some())?;
        }
        target.state.set("costs", data)?;
        target.state.set("importError", mlua::Nil)?;
        target.state.set("refusedSize", mlua::Nil)?;
        target.state.set("section", mlua::Nil)?;
        if replacement.is_none() {
            project.refresh_artwork(ledger.inputs);
        }
        Ok(replacement)
    }

    fn cancel_import<T>(&self, slot: &mut Option<Import<'_, T>>, refresh: bool) -> Result<()> {
        // Keep the stage and its reservations alive until the reader exits.
        // A running decoder must not hold up the window on Cancel.
        if slot.as_ref().is_some_and(Import::cancelling) {
            self.state.set("message", "Cancelling...")?;
            return Ok(());
        }
        let message = match slot.take() {
            Some(job) if job.output.is_none() => "Refresh cancelled.",
            None if refresh => "Already committed.",
            _ => "Export cancelled.",
        };
        self.state.set("importing", false)?;
        self.state.set("message", message)?;
        Ok(())
    }

    pub(super) fn request_import<'a, T>(
        &mut self,
        slot: &mut Option<Import<'a, T>>,
        budgets: &'a Budgets,
        executable: &Path,
        base: &Path,
    ) -> Result<()> {
        let state = &self.state;
        let request = state.get::<String>("request")?;
        state.set("request", mlua::Nil)?;
        let pending = self.destination.take();
        if matches!(request.as_str(), "cancelImport" | "cancelExport") {
            return self.cancel_import(slot, request == "cancelImport");
        }
        if slot.is_some() {
            return Err("Import already running".into());
        }
        let output = match request.as_str() {
            "refresh" => None,
            "replace" => Some(pending.ok_or("Choose an output file first")?),
            "export" => {
                let dest = match Destination::choose(base, &state.get::<String>("input")?) {
                    Ok(d) => d,
                    Err(e) => {
                        state.set("message", e.to_string())?;
                        return Ok(());
                    }
                };
                if dest.previous.is_some() {
                    self.destination = Some(dest);
                    state.set("replacing", true)?;
                    state.set("typing", false)?;
                    state.set("focus", "cancelExport")?;
                    state.set("message", "")?;
                    return Ok(());
                }
                Some(dest)
            }
            _ => return Err("Unknown import request".into()),
        };
        if output.is_some() {
            state.set("typing", false)?;
            state.set("replacing", false)?;
            state.set("focus", "cancelExport")?;
            if state.get::<bool>("dirty")? || self._lease.is_none() {
                return self.import_failed(&"Save changes before export.");
            }
            // Like Refresh, keep the last report but trust it again only after commit.
            if let Some(costs) = state.get::<Option<mlua::Table>>("costs")? {
                costs.set(3, true)?;
            }
        }
        let job = match Import::start(self, budgets, executable, output) {
            Ok(job) => job,
            Err(e) => return self.import_failed(&e),
        };
        state.set(
            "message",
            if job.output.is_some() {
                "Exporting saved project..."
            } else {
                "Refreshing saved assets..."
            },
        )?;
        state.set("importing", true)?;
        *slot = Some(job);
        Ok(())
    }
    // Take the same slot as Cancel, on the event loop. A finished worker is
    // still cancellable until this point; no window or device owns its result.
    pub(super) fn poll_import<'a, T: 'a>(
        &mut self,
        slot: &mut Option<Import<'a, T>>,
        current: &mut Vec<T>,
        budgets: &Budgets,
        place: impl AsyncFnMut(ax_core::cartridge::MeshAsset<'_>) -> std::result::Result<T, String> + 'a,
    ) -> Result<bool> {
        let Some(job) = slot else { return Ok(false) };
        if job.stop.load(Ordering::Relaxed) {
            self.cancel_import(slot, false)?;
            return Ok(slot.is_none());
        }
        let result = match job.poll(self, budgets, place) {
            Ok(None) => return Ok(false),
            Ok(Some(done)) => Ok(done),
            Err(error) => Err(error),
        };
        let job = slot.take().unwrap();
        self.state.set("importing", false)?;
        match result {
            Ok((replacement, assets)) => {
                // A replacement VM drops the pointer capture. Check the pressed
                // control before swapping, without turning release into Refresh.
                let pressed = self.state.get::<Option<String>>("capture")?;
                let message = match pressed.as_deref() {
                    Some("cancelImport" | "cancelExport") => "Already committed.",
                    _ if job.output.is_some() && self.state.get::<bool>("playtesting")? => {
                        "Export complete. In Console, use Open replacement between rounds."
                    }
                    _ if job.output.is_some() => "Export complete.",
                    _ => "Assets refreshed.",
                };
                if let Some(app) = replacement {
                    self.replace_editor(app)?;
                }
                *current = assets;
                if job.output.is_some() {
                    self.state.set("panel", "ledger")?;
                    self.state.set("focus", "back")?;
                }
                self.state.set("message", message)?;
            }
            Err(e) => self.import_failed(&e)?,
        }
        Ok(true)
    }
}

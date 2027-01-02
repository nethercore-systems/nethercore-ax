//! Only a fresh stage can launch Console. CLI waits; Workshop polls.
use crate::{examples, launch};
pub mod script;
pub mod suite;
pub mod validate;
use ax_core::cartridge::{
    self,
    export::{Build, SourceLimits, SourceMap, build, build_with_limit, document::Inputs},
};
use ax_core::peer::Hashed;
use launch::bytes_hash as hash;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{Arc, atomic::AtomicBool},
};

pub(crate) use launch::INPUT_BYTES;
pub(crate) const DIAGNOSTIC: usize = 2048;
pub(crate) const IMPORT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

// Like Workshop's importer these headless commands exit after one job.
// Keep the OS guard alive through compilation and atomic publication.
pub(crate) fn authoring<T, E: From<&'static str>>(
    run: impl FnOnce(usize) -> Result<T, E>,
) -> Result<T, E> {
    let memory = cartridge::export::import_memory()
        .filter(|&n| n > 0)
        .ok_or("Cannot measure available memory.")?;
    let Some(_worker) = ax_core::game::limit_worker(IMPORT_TIMEOUT.as_secs(), memory) else {
        return Err("Cannot bound the authoring process. Check host resources and retry.".into());
    };
    run(memory)
}

pub struct Scratch(pub PathBuf);
impl Scratch {
    pub fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let mut bytes = [0; 16];
        getrandom::getrandom(&mut bytes).map_err(|_| "Cannot allocate temporary folder")?;
        let id = u128::from_be_bytes(bytes);
        let path = std::env::temp_dir().join(format!("ax-preview-{id:032x}"));
        launch::create(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug)]
pub enum Error {
    Build(String),
    Publish(String),
    Stage(String),
    Open(io::Error),
    InvalidFile,
    Inspect(cartridge::RomError),
    MissingConsole,
    Output(String, io::Error),
    Start(PathBuf, io::Error),
    Wait(PathBuf, io::Error),
    NoReceipt(ExitStatus, PathBuf),
    Child(ExitStatus, PathBuf, Option<String>),
}

// Resolve only against the exact linked source staged for this child. Neither
// current editor contents nor a location supplied in a guest string is trusted.
fn game_diagnostic(
    report: &serde_json::Value,
    status: ExitStatus,
    rom: &str,
    map: &SourceMap,
) -> Option<String> {
    let exit = status.code()?;
    if report["version"] != 1 || report["exit"] != exit || report["identity"]["rom_sha256"] != rom {
        return None;
    }
    let detail = report["detail"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 252 && !s.chars().any(char::is_control));
    let watchdog = exit == 5
        && report["status"] == "host_fault"
        && report["reason"] == "watchdog"
        && report["field"] == "game";
    let guest = exit == 4
        && report["status"] == "guest_fault"
        && matches!(
            report["reason"].as_str(),
            Some("guest_error" | "work_budget" | "memory_budget")
        );
    if !watchdog && !guest {
        return None;
    }
    if watchdog && report["phase"] != "draw" {
        return detail.map(str::to_owned);
    }
    let phase = report["phase"].as_str()?;
    let mut at = match phase {
        "load" | "init" => phase.to_owned(),
        "draw" if report["failed_tick"].is_null() || report["failed_tick"] == -1 => {
            "draw initial".into()
        }
        "update" | "draw" => format!("{phase} tick {}", report["failed_tick"].as_i64()?),
        _ => return None,
    };
    if phase == "draw"
        && let Some(views) = report["limits"]["draw_breakdown"].as_array()
        && views.last().is_some_and(|v| v["complete"] == false)
    {
        if let Some(groups) = report["limits"]["draw_groups"].as_array()
            && groups.len() > 1
            && let Some(slots) = groups.last()?["slots"].as_array()
        {
            at.push_str(&format!(", slots {}-{}", slots.first()?, slots.last()?));
        }
        at.push_str(&format!(", view {}", views.len()));
        // A disagreement between two layouts has no single source line.
        if report["game_line"].is_null() || detail.is_none() {
            let cause = detail.unwrap_or(report["reason"].as_str()?);
            return Some(format!("{at}: {cause}"));
        }
    }
    let cause = detail?;
    if matches!(phase, "load" | "init")
        && report["game_line"].is_null()
        && report["reason"] != "guest_error"
    {
        return Some(cause.to_owned());
    }
    let (file, line) = map.location(report["game_line"].as_u64()?.try_into().ok()?)?;
    Some(format!("{file}:{line}: {at}: {cause}"))
}

fn open_rom(path: &Path) -> Result<Hashed<fs::File>, Error> {
    if !launch::regular(&path.symlink_metadata().map_err(Error::Open)?) {
        return Err(Error::InvalidFile);
    }
    Ok(Hashed(
        fs::File::open(path).map_err(Error::Open)?,
        Sha256::new(),
    ))
}

pub fn inspect(
    path: &Path,
    visit: impl FnOnce(&cartridge::MeshAsset<'_>),
) -> Result<(serde_json::Value, [u8; 32]), Error> {
    let mut input = open_rom(path)?;
    let report = cartridge::inspect_mesh(&mut input, visit).map_err(Error::Inspect)?;
    Ok((report, input.1.finalize().into()))
}

fn changed_rom() -> Error {
    Error::Stage("ROM changed. Export or inspect it again.".into())
}

/// Reopen only on selection. Check the exact stream admitted, before any upload.
pub fn preview_mesh(
    path: &Path,
    digest: &[u8; 32],
    index: usize,
    visit: impl FnOnce(&cartridge::MeshAsset<'_>),
) -> Result<(), Error> {
    let mut file = open_rom(path)?.0;
    let size = file.metadata().map_err(Error::Open)?.len();
    if size > cartridge::MAX_PACKAGED_BYTES as u64 {
        return Err(changed_rom());
    }
    let package = cartridge::budget::Packages::default()
        .read(&mut file, size as usize)
        .map_err(Error::Open)?
        .ok_or_else(|| Error::Stage("Not enough space to preview this ROM.".into()))?;
    if package.digest() != *digest || file.read(&mut [0]).map_err(Error::Open)? != 0 {
        return Err(changed_rom());
    }
    let mut preview = cartridge::Preview::read(&package, 32 << 20).map_err(Error::Inspect)?;
    for _ in 0..index {
        preview.next_asset().ok_or_else(changed_rom)?;
    }
    visit(&preview.next_asset().ok_or_else(changed_rom)?);
    Ok(())
}

pub fn open_inspected(
    dir: &Path,
    path: &Path,
    digest: &[u8; 32],
    cancel: Option<&AtomicBool>,
) -> Result<Console, Error> {
    let input = open_rom(path)?;
    let copy = fs::File::create_new(dir.join("game.axrom")).map_err(copy_error)?;
    copy_inspected(input, copy, digest)?;
    if cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed)) {
        return Err(Error::Stage("Cancelled".into()));
    }
    console(dir, &["open", "game.axrom"])
}

fn copy_error(error: io::Error) -> Error {
    Error::Stage(format!("cannot copy ROM to temporary file: {error}"))
}

fn copy_inspected(
    mut input: Hashed<fs::File>,
    mut copy: fs::File,
    digest: &[u8; 32],
) -> Result<(), Error> {
    let size = io::copy(
        &mut (&mut input).take(cartridge::MAX_PACKAGED_BYTES as u64 + 1),
        &mut copy,
    )
    .map_err(copy_error)?;
    if size > cartridge::MAX_PACKAGED_BYTES as u64 || input.1.finalize()[..] != digest[..] {
        return Err(changed_rom());
    }
    Ok(())
}

#[test]
fn moved_rom_write_failure() -> Result<(), Box<dyn std::error::Error>> {
    let source = Scratch::new()?;
    let path = source.0.join("source.axrom");
    fs::write(&path, b"original")?;
    let digest = Sha256::digest(b"original").into();
    let failed = Scratch::new()?;
    let dest = failed.0.join("game.axrom");
    fs::write(&dest, b"")?;
    let error = copy_inspected(open_rom(&path)?, fs::File::open(&dest)?, &digest)
        .unwrap_err()
        .to_string();
    assert!(
        error.starts_with("cannot copy ROM to temporary file:") && error.contains("os error"),
        "{error}"
    );
    drop(failed);
    assert!(!dest.try_exists()?);
    let retry = Scratch::new()?;
    let dest = retry.0.join("game.axrom");
    copy_inspected(open_rom(&path)?, fs::File::create_new(&dest)?, &digest)?;
    assert_eq!(fs::read(dest)?, b"original");
    Ok(())
}

pub struct Job<'a> {
    pub candidate: Build,
    output: PathBuf,
    sources: Option<(PathBuf, Inputs)>,
    play: Option<(&'a Path, bool)>,
}

impl<'a> Job<'a> {
    pub fn export(project: &Path, output: &Path) -> Result<Self, Error> {
        let root = project.canonicalize().map_err(Error::Open)?;
        let (candidate, inputs) = Inputs::compile(&root, usize::MAX).map_err(Error::Build)?;
        Ok(Self {
            candidate,
            output: output.to_owned(),
            sources: Some((root, inputs)),
            play: None,
        })
    }

    pub fn example(
        example: &examples::Example,
        dir: &'a Path,
        limit: usize,
    ) -> Result<Self, Error> {
        example.copy(dir).map_err(Error::Stage)?;
        Self::stage(
            dir,
            example.window,
            build_with_limit(dir, limit).map_err(Error::Build)?,
        )
    }

    pub fn project(
        project: &Path,
        dir: &'a Path,
        window: bool,
        workshop: Option<(SourceLimits, Arc<AtomicBool>)>,
    ) -> Result<Self, Error> {
        // Workshop previews and exports use the same source grants.
        let (candidate, limit) = if let Some((grant, cancel)) = workshop {
            let (candidate, _) =
                Inputs::compile_with_cancel(project, grant, Some(cancel)).map_err(Error::Build)?;
            (candidate, grant.input_bytes)
        } else {
            (build(project).map_err(Error::Build)?, usize::MAX)
        };
        let bytes = session(project, &candidate, limit, session_file(project, None))?;
        Self::stage_session(dir, &bytes)?;
        Self::stage(dir, window, candidate)
    }

    fn stage_session(dir: &Path, bytes: &[u8]) -> Result<(), Error> {
        launch::create(dir)
            .map_err(|e| Error::Stage(format!("Cannot create folder: {e}. Choose a new name.")))?;
        examples::write(dir, "session.json", bytes).map_err(Error::Stage)
    }

    fn stage(dir: &'a Path, window: bool, candidate: Build) -> Result<Self, Error> {
        Ok(Self {
            candidate,
            output: dir.join("game.axrom"),
            sources: None,
            play: Some((dir, window)),
        })
    }

    pub fn publish(self) -> Result<Option<Console>, Error> {
        self.candidate
            .publish_after(&self.output, || match self.sources {
                Some((root, inputs)) => inputs.verify(&root, usize::MAX),
                None => Ok(()),
            })
            .map_err(Error::Publish)?;
        self.play
            .map(|(dir, window)| {
                let (mode, ticks, input) = if window {
                    ("window", launch::PLAY_TICKS, "--split-kbm")
                } else {
                    ("run", 14, "--neutral")
                };
                let ticks = ticks.to_string();
                let mut args = vec![
                    mode,
                    "game.axrom",
                    "--session",
                    "session.json",
                    "--ticks",
                    &ticks,
                    input,
                ];
                if !window {
                    args.push("--check-draw");
                }
                let mut child = console(dir, &args)?;
                child.source = Some((
                    hash(self.candidate.bytes()),
                    self.candidate.source_map().clone(),
                ));
                Ok(child)
            })
            .transpose()
    }
}

fn exists(root: &Path, name: &str) -> bool {
    !fs::symlink_metadata(root.join(name)).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

// An explicit session is required even when it names the default file.
// Only omission and a missing session.json select the in-memory preview.
fn session_file<'a>(dir: &Path, explicit: Option<&'a str>) -> Option<&'a str> {
    explicit.or_else(|| exists(dir, "session.json").then_some("session.json"))
}

fn session(dir: &Path, build: &Build, cap: usize, file: Option<&str>) -> Result<Vec<u8>, Error> {
    if let Some(name) = file {
        return input(dir, name, cap.min(launch::SESSION_LIMIT));
    }
    Ok(serde_json::to_vec(&launch::Session::from(build.preview()))
        .expect("a declared layout serializes as a session"))
}

// Only the logical name may reach Workshop, never the host directory.
fn input(dir: &Path, name: impl AsRef<Path>, cap: usize) -> Result<Vec<u8>, Error> {
    let path = dir.join(&name);
    let name = name.as_ref().display();
    let bytes = cartridge::export::read_input(&path, &name, cap).map_err(Error::Stage)?;
    if bytes.len() > cap {
        return Err(Error::Stage(if cap < launch::JSON_LIMIT {
            format!("{name}: input exceeds host allowance")
        } else {
            let size = launch::input_size(fs::symlink_metadata(&path), bytes.len());
            format!("{name}: {size} bytes, limit {cap}")
        }));
    }
    Ok(bytes)
}

fn console(dir: &Path, args: &[&str]) -> Result<Console, Error> {
    spawn(dir, args, "receipt", Stdio::inherit())
}

fn executable() -> Result<PathBuf, Error> {
    // The installation directory is trusted, not the project or PATH.
    let name = format!("ax-console{}", env::consts::EXE_SUFFIX);
    let exe = env::current_exe()
        .map_err(|e| Error::Stage(format!("cannot locate ax-devkit: {e}")))?
        .with_file_name(&name);
    match exe.symlink_metadata() {
        Ok(m) if launch::regular(&m) => Ok(exe),
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            Err(Error::Stage(format!("cannot inspect {name}: {e}")))
        }
        _ => Err(Error::MissingConsole),
    }
}

fn spawn(dir: &Path, args: &[&str], out: &str, stderr: Stdio) -> Result<Console, Error> {
    spawn_input(dir, args, out, stderr, false)
}

// Paired direct-peer diagnostics carry tickets on private stdin on both hosts.
fn spawn_peer(dir: &Path, args: &[&str], out: &str) -> Result<Console, Error> {
    spawn_input(dir, args, out, Stdio::inherit(), true)
}

fn spawn_input(
    dir: &Path,
    args: &[&str],
    out: &str,
    stderr: Stdio,
    tickets: bool,
) -> Result<Console, Error> {
    let receipt = Path::new(out).join("report.json");
    let child = Command::new(executable()?)
        .current_dir(dir)
        .stdin(if tickets || cfg!(windows) {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::null())
        .stderr(stderr)
        .args(args)
        .args([launch::DEVKIT_OUT, out])
        .spawn()
        .map_err(|e| Error::Start(receipt.clone(), e))?;
    let console = Console {
        child,
        dir: dir.to_owned(),
        receipt,
        source: None,
        #[cfg(windows)]
        job: None,
    };
    #[cfg(windows)]
    let console = console
        .admit()
        .map_err(|e| Error::Stage(format!("cannot admit ax-console ({out}): {e}")))?;
    Ok(console)
}

// A wake hint only. Both callers own the child, recheck their limits and
// collect its status with try_wait. Fall back to a short sleep on older hosts.
struct ExitWake {
    #[cfg(target_os = "linux")]
    pidfd: Option<std::os::fd::OwnedFd>,
}

impl ExitWake {
    #[cfg(target_os = "linux")]
    fn new(child: &Child) -> Self {
        use std::os::fd::{FromRawFd, OwnedFd};
        // SAFETY: pidfd_open takes no pointers; the caller hasn't reaped this child.
        let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, child.id() as libc::pid_t, 0_u32) };
        let pidfd = if raw >= 0 {
            // SAFETY: pidfd_open returned a fresh descriptor we now own.
            Some(unsafe { OwnedFd::from_raw_fd(raw as libc::c_int) })
        } else {
            None
        };
        Self { pidfd }
    }

    #[cfg(not(target_os = "linux"))]
    fn new(_: &Child) -> Self {
        Self {}
    }

    #[cfg(windows)]
    fn pause(&self, child: &Child) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::WAIT_FAILED;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        let start = std::time::Instant::now();
        // SAFETY: child remains alive and unreaped for this wait; no handle is retained.
        if unsafe { WaitForSingleObject(child.as_raw_handle(), 10) } == WAIT_FAILED {
            std::thread::sleep(std::time::Duration::from_millis(2).saturating_sub(start.elapsed()));
        }
    }

    #[cfg(target_os = "linux")]
    fn pause(&self, _: &Child) {
        use std::os::fd::AsRawFd;
        let start = std::time::Instant::now();
        if let Some(fd) = &self.pidfd {
            let mut p = libc::pollfd {
                fd: fd.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: p is valid for one entry and poll only writes revents.
            let result = unsafe { libc::poll(&mut p, 1, 10) };
            if result == 0 || (result > 0 && p.revents & libc::POLLIN != 0) {
                return;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(2).saturating_sub(start.elapsed()));
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    fn pause(&self, _: &Child) {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

pub struct Console {
    child: Child,
    dir: PathBuf,
    receipt: PathBuf,
    source: Option<(String, SourceMap)>,
    #[cfg(windows)]
    job: Option<std::os::windows::io::OwnedHandle>,
}

impl Console {
    // Only ticket bytes may enter this private pipe. Never include them in errors.
    pub(super) fn provision(&mut self, bytes: &[u8]) -> io::Result<()> {
        use std::io::Write as _;
        let stdin = self
            .child
            .stdin
            .as_mut()
            .ok_or_else(|| io::Error::other("missing private stdin"))?;
        stdin.write_all(bytes)
    }

    pub(super) fn close_stdin(&mut self) {
        self.child.stdin.take();
    }

    #[cfg(windows)]
    fn admit(mut self) -> io::Result<Self> {
        use std::{
            io::Write,
            os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
            ptr,
        };
        use windows_sys::Win32::System::JobObjects::*;
        let limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
            BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION {
                LimitFlags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: one unnamed non-inheritable job per session. Console waits
        // for the byte below before it can start its own compiler process.
        unsafe {
            let job = CreateJobObjectW(ptr::null(), ptr::null());
            if job.is_null() {
                return Err(io::Error::last_os_error());
            }
            self.job = Some(OwnedHandle::from_raw_handle(job));
            if SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                ptr::from_ref(&limits).cast(),
                size_of_val(&limits) as u32,
            ) == 0
                || AssignProcessToJobObject(job, self.child.as_raw_handle()) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        self.child.stdin.as_mut().unwrap().write_all(&[1])?;
        Ok(self)
    }

    pub fn wait(&mut self) -> Result<PathBuf, Error> {
        let _keep_open = self.child.stdin.take();
        let status = self
            .child
            .wait()
            .map_err(|e| Error::Wait(self.receipt.clone(), e))?;
        self.result(status)
    }

    fn try_wait(&mut self) -> Result<Option<ExitStatus>, Error> {
        self.child
            .try_wait()
            .map_err(|e| Error::Wait(self.receipt.clone(), e))
    }

    pub fn poll(&mut self) -> Result<Option<PathBuf>, Error> {
        self.try_wait()?.map(|s| self.result(s)).transpose()
    }

    fn no_receipt(&self, status: ExitStatus) -> Error {
        // Only identify the fresh stage, never Workshop's host path.
        let stage = Path::new(self.dir.file_name().unwrap_or_default());
        Error::NoReceipt(status, stage.join(&self.receipt))
    }

    fn result(&self, status: ExitStatus) -> Result<PathBuf, Error> {
        let receipt = self.dir.join(&self.receipt);
        if !receipt
            .symlink_metadata()
            .is_ok_and(|m| launch::regular(&m))
        {
            return Err(self.no_receipt(status));
        }
        if !status.success() {
            let message = self.source.as_ref().and_then(|(rom, map)| {
                if !matches!(status.code(), Some(4 | 5)) {
                    return None;
                }
                let data = input(&self.dir, &self.receipt, launch::REPORT_LIMIT).ok()?;
                game_diagnostic(&serde_json::from_slice(&data).ok()?, status, rom, map)
            });
            return Err(Error::Child(status, receipt, message));
        }
        Ok(receipt)
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        #[cfg(windows)]
        if self.child.stdin.take().is_some() {
            let start = std::time::Instant::now();
            while matches!(self.child.try_wait(), Ok(None)) && start.elapsed().as_millis() < 500 {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

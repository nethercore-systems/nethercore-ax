//! One cancellable DevKit export per open Workshop. No importer runs on a
//! background VM thread. The event loop alone commits the validated result.
use super::{App, Budgets, INPUT_BYTES, Pool, Reservation, Result, Screen, projects::Scratch};
use ax_core::cartridge::{MAX_PACKAGED_BYTES, budget::CartridgeSlot, export::document::Inputs};
use ax_core::game::{Game, limit_worker};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const LEDGER: usize = 2 * INPUT_BYTES;
const DIAGNOSTIC: usize = 2048;
const TIMEOUT: Duration = Duration::from_secs(60);
const STAGING: usize = MAX_PACKAGED_BYTES + LEDGER + DIAGNOSTIC;
pub(super) const JOB: usize = STAGING + Game::COMPILER_BYTES;
const TOO_LARGE: &str =
    "Import report exceeds the staging budget. Reduce the asset list and refresh.";

#[derive(Serialize, Deserialize)]
struct Ledger {
    inputs: Inputs,
    report: String,
    total: usize,
    sizes: BTreeMap<String, String>,
}

// The private reply is either a complete ledger or a bounded diagnostic.
// Never redirect arbitrary runtime stderr (including panics) into staging.
pub(crate) fn worker(root: &Path, output: &Path, mut out: impl Write) -> Result<()> {
    let limits = limit_worker(TIMEOUT.as_secs());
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
    let (build, inputs) = Inputs::compile(root, INPUT_BYTES)?;
    let report = build.report();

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
    let mut bytes = vec![0; LEDGER];
    let mut reply = std::io::Cursor::new(bytes.as_mut_slice());
    serde_json::to_writer(
        &mut reply,
        &Ledger {
            inputs,
            report: report.to_string(),
            total: report.final_bytes,
            sizes,
        },
    )
    .map_err(|_| TOO_LARGE)?;
    let len = reply.position() as usize;
    if let Err(error) = build.publish(output) {
        return Err(format!(
            "{}: {error}",
            report.to_string().lines().last().unwrap_or_default()
        )
        .into());
    }
    out.write_all(&bytes[..len])?;
    Ok(())
}

pub(super) struct Import<'a> {
    child: Child,
    scratch: Scratch,
    revision: String,
    started: Instant,
    _staging: Reservation<'a>,
    worker: Option<Reservation<'a>>,
}

impl Drop for Import<'_> {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

impl<'a> Import<'a> {
    pub(super) fn start(app: &App, budgets: &'a Budgets, executable: &Path) -> Result<Self> {
        let project = app.project.as_ref().ok_or("Open a project first")?;
        let (root, _) = project.preview_inputs().map_err(|e| e.detail)?;
        let reserve = |n| {
            budgets.reserve(Pool::Temporary, n).map_err(
                |_| "Not enough import space. Wait for the current import to finish and retry.",
            )
        };
        let staging = reserve(STAGING)?;
        let worker = reserve(Game::COMPILER_BYTES)?;
        let scratch = Scratch::new()?;
        let child = Command::new(executable)
            .current_dir(&scratch.0)
            .arg("export")
            .arg(root)
            .args(["preview.axrom", "--workshop"])
            .stdin(Stdio::null())
            .stdout(File::create_new(scratch.0.join("ledger"))?)
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self {
            child,
            scratch,
            revision: project.revision(),
            started: Instant::now(),
            _staging: staging,
            worker: Some(worker),
        })
    }

    fn ready(&mut self) -> Result<bool> {
        if let Some(status) = self.child.try_wait()? {
            self.worker.take(); // Staging stays charged until scratch is removed.
            if !status.success() {
                let mut text = String::new();
                File::open(self.scratch.0.join("ledger"))?
                    .take(DIAGNOSTIC as u64)
                    .read_to_string(&mut text)?;
                if text.is_empty() {
                    return Err("Import stopped. Reduce source size and retry.".into());
                }
                return Err(format!(
                    "{} Check the source and refresh.",
                    text.trim().trim_start_matches("ax-devkit: ")
                )
                .into());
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
    let app = App::start(Some(&root))?;
    let budgets = Budgets::new(32 << 20);
    let jobs = Budgets::new(JOB);
    let start = || Import::start(&app, &jobs, &kit);
    let pressure = jobs.reserve(Pool::Temporary, 1).unwrap();
    assert!(start().is_err());
    drop(pressure);
    let cancelled = start()?;
    let path = cancelled.scratch.0.clone();
    assert_eq!(jobs.usage(Pool::Temporary).live, JOB);
    drop(cancelled);
    assert!(!path.exists());
    assert_eq!(jobs.usage(Pool::Temporary).live, 0);
    assert_eq!(budgets.usage(Pool::Temporary).live, 0);
    let run = || -> Result<_> {
        let mut job = start()?;
        while !job.ready()? {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(job)
    };
    let commit = |job: &Import<'_>| {
        app.refresh(&job.revision, &job.scratch.0, &budgets, |m| {
            Ok(m.geometry().len())
        })
    };
    // Closing after the worker exits but before publication discards staging.
    let ready = run()?;
    let staged = ready.scratch.0.clone();
    assert!(staged.join("preview.axrom").is_file());
    drop(ready);
    assert!(!staged.exists());
    assert_eq!(jobs.usage(Pool::Temporary).live, 0);
    assert!(!app.state.get::<bool>("costs")?);
    let job = run()?;
    assert_eq!(jobs.usage(Pool::Temporary).live, STAGING);
    assert!(start().is_err());
    let ledger = job.scratch.0.join("ledger");
    let mut reply = std::fs::read(&ledger)?;
    let parsed: Ledger = serde_json::from_slice(&reply)?;
    assert!(serde_json::to_string(&parsed.inputs)?.contains("ax.toml"));
    reply.resize(LEDGER, b' ');
    std::fs::write(&ledger, &reply)?;
    assert_eq!(commit(&job)?.1, [240, 384]);
    let prior = app.state.get::<mlua::Table>("costs")?;
    reply.push(b' ');
    std::fs::write(&ledger, &reply)?;
    assert_eq!(commit(&job).err().unwrap().to_string(), TOO_LARGE);
    std::fs::write(&ledger, &reply[..LEDGER])?;
    let failed = app.refresh(&job.revision, &job.scratch.0, &budgets, |m| {
        if m.id == "globe" {
            Err("upload refused".into())
        } else {
            Ok(())
        }
    });
    assert_eq!(failed.err().unwrap().to_string(), "upload refused");
    assert_eq!(prior, app.state.get::<mlua::Table>("costs")?);
    assert!(
        app.refresh("stale", &job.scratch.0, &budgets, |_| Ok(()))
            .is_err()
    );
    assert_eq!(prior, app.state.get::<mlua::Table>("costs")?);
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
    drop(job);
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
    std::fs::write(&manifest, original)?;
    let allowance = INPUT_BYTES - std::fs::metadata(root.join("block/mesh.json"))?.len() as usize;
    bytes.resize(allowance + 1, b' ');
    std::fs::write(&source, &bytes)?;
    assert!(
        run()
            .err()
            .unwrap()
            .to_string()
            .contains("reduce source size")
    );
    std::fs::write(&source, &bytes[..allowance])?;
    assert_eq!(commit(&run()?)?.1, [240, 384]);
    assert_eq!(jobs.usage(Pool::Temporary).live, 0);
    assert_eq!(budgets.usage(Pool::Temporary).live, 0);
    Ok(())
}

impl App {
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
            Ok(table)
        })?)
    }

    pub(super) fn refresh<T>(
        &self,
        revision: &str,
        dir: &Path,
        budgets: &Budgets,
        mut place: impl FnMut(ax_core::cartridge::StaticMesh<'_>) -> std::result::Result<T, String>,
    ) -> Result<(Option<App>, Vec<T>)> {
        let project = self.project.as_ref().ok_or("Project closed")?;
        if project.revision() != revision || self._lease.is_none() {
            return Err("Document changed. Refresh again.".into());
        }
        let (root, limit) = project.preview_inputs().map_err(|e| e.detail)?;
        let _read = budgets
            .reserve(Pool::Temporary, LEDGER + limit + 1)
            .map_err(|_| "Not enough space to verify import. Close the preview and retry.")?;
        let mut bytes = Vec::with_capacity(LEDGER + 1);
        File::open(dir.join("ledger"))?
            .take((LEDGER + 1) as u64)
            .read_to_end(&mut bytes)?;
        if bytes.len() > LEDGER {
            return Err(TOO_LARGE.into());
        }
        let ledger: Ledger = serde_json::from_slice(&bytes)?;
        drop(bytes);
        let file = File::open(dir.join("preview.axrom"))?;
        if ledger.total > MAX_PACKAGED_BYTES || file.metadata()?.len() != ledger.total as u64 {
            return Err("Incomplete import. Refresh again.".into());
        }
        let mut slot = CartridgeSlot::new(budgets);
        slot.read_rom(file, None)?;
        let mut assets = Vec::new();
        for mesh in slot.installed().unwrap().meshes() {
            if !ledger.sizes.contains_key(mesh.id) {
                return Err("Mesh report changed. Refresh again.".into());
            }
            assets.push(place(mesh)?);
        }
        if assets.len() != ledger.sizes.len() {
            return Err("Incomplete mesh report".into());
        }
        let replacement = if project.saved_current() {
            None
        } else {
            if self.state.get::<bool>("dirty")? || self.state.get::<bool>("typing")? {
                return Err("ax.toml changed. Resolve unsaved edits before refreshing.".into());
            }
            if !self.state.get::<bool>("assets")? || self.state.get::<bool>("panel")? {
                return Err("ax.toml changed. Return to Assets and refresh.".into());
            }
            let next = App::start(Some(&root))?;
            for key in [
                "selected",
                "mesh",
                "angle",
                "zoom",
                "sceneAngle",
                "sceneZoom",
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
            .verify(&root, limit)
            .map_err(|e| format!("{e}. Refresh again."))?;
        target.state.set("costs", data)?;
        Ok((replacement, assets))
    }
}

impl<'a> Screen<'a> {
    pub(super) fn request_import(&mut self, budgets: &'a Budgets) -> Result<()> {
        let state = &self.app.state;
        let cancel = state.get::<String>("request")? == "cancelImport";
        state.set("request", mlua::Nil)?;
        let message = if cancel {
            if self.import.take().is_some() {
                "Refresh cancelled."
            } else {
                "Already committed."
            }
            .to_owned()
        } else {
            match Import::start(&self.app, budgets, &std::env::current_exe()?) {
                Ok(job) => {
                    self.import = Some(job);
                    "Refreshing saved assets...".to_owned()
                }
                Err(e) => e.to_string(),
            }
        };
        state.set("importing", self.import.is_some())?;
        state.set("message", message)?;
        Ok(())
    }
    pub(super) fn poll_import(&mut self, budgets: &'a Budgets) -> Result<()> {
        let Some(job) = &mut self.import else {
            return Ok(());
        };
        let ready = job.ready();
        if matches!(ready, Ok(false)) {
            return Ok(());
        }
        let job = self.import.take().unwrap();
        let revision = job.revision.clone();
        let scratch = &job.scratch.0;
        self.app.state.set("importing", false)?;
        let result = ready.and_then(|_| {
            self.app.refresh(&revision, scratch, budgets, |mesh| {
                super::placement(&self.native.display.device, budgets, mesh)
            })
        });
        match result {
            Ok((replacement, assets)) => {
                if let Some(app) = replacement {
                    self.app = app;
                }
                self.assets = assets;
                self.app.state.set("message", "Assets refreshed.")?;
            }
            Err(e) => self.app.state.set("message", e.to_string())?,
        }
        self.window.request_redraw();
        Ok(())
    }
}

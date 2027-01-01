//! The trusted shell consumes one request after protected delivery. No project
//! code, handles or filesystem paths are passed into the Workshop VM.
use super::{App, Project, Result};
pub(super) use crate::devkit::Scratch;
use crate::{
    devkit::{Console, Error, Job, suite},
    examples::{self, EXAMPLES},
};
use mlua::{Lua, Nil, Table};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{SyncSender, sync_channel},
    },
    thread::JoinHandle,
};

pub(super) fn catalog(lua: &Lua) -> mlua::Result<Table> {
    let list = lua.create_table()?;
    for e in EXAMPLES {
        let item = lua.create_table()?;
        item.set("name", e.name)?;
        item.set("capability", e.capability)?;
        item.set("description", e.description)?;
        item.set("window", e.window)?;
        item.set(
            "files",
            lua.create_sequence_from(e.sources().map(|(name, _)| name))?,
        )?;
        // The editor's document shares its heap with this catalog. Only bring
        // the selected bundled file into Luau, never a path from the project.
        item.set(
            "source",
            lua.create_function(move |lua, index: usize| {
                let (_, bytes) = index
                    .checked_sub(1)
                    .and_then(|i| e.sources().nth(i))
                    .ok_or_else(|| mlua::Error::runtime("Unknown example file"))?;
                super::charge_native(lua, bytes.len().div_ceil(1024).max(1) as u32)?;
                Ok(std::str::from_utf8(bytes)
                    .unwrap_or("Binary asset. Duplicate the project to edit it externally."))
            })?,
        )?;
        list.push(item)?;
    }
    Ok(list)
}

// Field order matters: reap the process before deleting its working directory.
pub(super) struct Preview(pub Console, pub Scratch);

enum PreviewSource {
    Example(&'static examples::Example),
    Project(PathBuf, super::SourceLimits),
    Export(PathBuf, [u8; 32]),
}

impl PreviewSource {
    fn build(
        self,
        stage: Scratch,
        window: bool,
        cancel: Arc<AtomicBool>,
    ) -> std::result::Result<Preview, Error> {
        let dir = stage.0.join("run");
        let job = match self {
            Self::Export(path, digest) => {
                let child = crate::devkit::open_inspected(&stage.0, &path, &digest, Some(&cancel))?;
                return Ok(Preview(child, stage));
            }
            Self::Example(example) => Job::example(example, &dir, super::INPUT_BYTES)?,
            Self::Project(root, limit) => {
                Job::project(&root, &dir, window, Some((limit, cancel.clone())))?
            }
        };
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Stage("Cancelled".into()));
        }
        let child = job
            .publish()?
            .ok_or_else(|| Error::Stage("Missing preview".into()))?;
        Ok(Preview(child, stage))
    }
}

fn outcome(path: &Path) -> Result<String> {
    let data: serde_json::Value = serde_json::from_reader(fs::File::open(path)?.take(64 << 10))?;
    Ok(match data["reason"].as_str() {
        Some("window_closed") => "Stopped".into(),
        Some(reason) => format!(
            "Console: {} / {reason}",
            data["field"].as_str().unwrap_or("Game")
        ),
        None if data["identity"]["application"] == "Console" => "Console closed".into(),
        None => {
            let outcome = &data["result"]["outcome"];
            let values = &outcome["values"];
            if outcome["kind"] == "scores"
                && outcome["teams"] == false
                && values.as_object().is_some_and(|v| v.len() == 2)
                && let (Some(one), Some(two)) = (values["1"].as_i64(), values["2"].as_i64())
            {
                format!("Scores: {one} / {two}")
            } else {
                "Run complete".into()
            }
        }
    })
}

use ax_graphics::canvas;

impl suite::Comparison {
    pub(super) fn sprite(&self) -> canvas::Image {
        canvas::Image::Sprite(3, [0, 0, self.size[0], self.size[1]])
    }
    pub(super) fn quad_count(&self) -> usize {
        if self.samples.is_some() { 3 } else { 1 }
    }

    fn layer_count(&self) -> usize {
        1 + usize::from(self.samples.is_some())
    }

    fn layers(&self) -> [canvas::Atlas<'_>; 2] {
        [
            canvas::Atlas {
                id: 3,
                size: self.size,
                pixels: &self.pixels,
            },
            canvas::Atlas {
                id: 4,
                size: [2, 1],
                pixels: self.samples.as_ref().map_or(&[], |s| s.as_flattened()),
            },
        ]
    }

    pub(super) fn atlases(&self) -> impl ExactSizeIterator<Item = canvas::Atlas<'_>> + Clone {
        self.layers().into_iter().take(self.layer_count())
    }

    pub(super) fn draw(&self, ui: &mut canvas::Frame, size @ [w, h]: [u32; 2], rect: [i32; 4]) {
        let quad = |image, dst| canvas::Quad {
            image,
            dst,
            rgba: u32::MAX,
            clip: [0, 0, w as i32, h as i32],
        };
        let sample = |i, x| {
            quad(
                canvas::Image::Sprite(4, [i, 0, 1, 1]),
                [x, rect[1] - 38, 264, 32],
            )
        };
        let quads = [quad(self.sprite(), rect), sample(0, 8), sample(1, 280)];
        ui.view_with_atlases(
            size,
            canvas::Canvas::new([0, 0, w, h], None),
            &quads[..self.quad_count()],
            &self.layers().map(|atlas| atlas.info())[..self.layer_count()],
        );
    }
}

#[derive(Default)]
pub(super) struct Panel {
    snapshot: Option<Arc<suite::Tests>>,
    failure: Option<suite::Run>,
    pub(super) comparison: Option<suite::Comparison>,
}

enum Completed {
    Cancelled,
    Preview(std::result::Result<Preview, Error>),
    Reload(std::result::Result<Arc<suite::Tests>, Error>),
    Run {
        run: Box<suite::Run>,
        result: std::result::Result<(), Error>,
        checked: std::result::Result<(), Error>,
    },
}

pub(super) struct Worker {
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<Completed>>,
    verify: Option<SyncSender<()>>,
    focus: String,
}

impl Worker {
    pub(super) fn finished(&self) -> bool {
        self.thread.as_ref().unwrap().is_finished()
    }

    fn stop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.verify.take();
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            self.stop();
            // Release any verification wait before joining. A pending preview owns its child.
            let _ = thread.join();
        }
    }
}

impl App {
    pub(super) fn busy(&self) -> bool {
        self.play.is_some() || self.worker.is_some()
    }

    fn test_project(&self) -> std::result::Result<&Project, Error> {
        let project = self
            .project
            .as_deref()
            .ok_or_else(|| Error::Stage("Open a project first".into()))?;
        if !project.saved_current() {
            return Err(Error::Stage("ax.toml changed. Reopen the project.".into()));
        }
        Ok(project)
    }

    fn test_request(&mut self, op: &str, base: &Path) -> Result<()> {
        let state = &self.state;
        self.tests.comparison = None;
        state.set("sample", Nil)?;
        state.set("comparing", false)?;
        let previous = self.tests.failure.take();
        if op == "replay" {
            state.set("focus", "reload")?;
        }
        state.set("canReplay", false)?;
        state.set("report", Nil)?;
        if op == "reload" {
            self.tests = Panel::default();
            state.set("cases", Nil)?;
            state.set("focus", "reload")?;
        }
        if state.get::<bool>("dirty")? {
            return Err("Save changes before testing.".into());
        }
        let (root, limit) = self
            .test_project()?
            .preview_sources()
            .map_err(|e| e.detail)?;
        if op == "reload" {
            let cancel = Arc::new(AtomicBool::new(false));
            let stop = cancel.clone();
            let (verify, active) = sync_channel(0);
            let thread = std::thread::Builder::new().spawn(move || {
                let result = suite::open(
                    &root,
                    suite::DEFAULT,
                    None,
                    false,
                    Some((limit, stop.clone())),
                )
                .and_then(|tests| {
                    // Like Save, wait for a fresh poll before checking the saved inputs.
                    active
                        .recv()
                        .map_err(|_| Error::Stage("Cancelled".into()))?;
                    tests.verify_reload(&stop)?;
                    Ok(Arc::new(tests))
                });
                Completed::Reload(result)
            })?;
            return self.start_worker(op, cancel, thread, Some(verify));
        }
        let tests = self.tests.snapshot.clone().ok_or("Reload tests.")?;
        let replay = if op == "replay" {
            Some(previous.ok_or("Run tests again.")?)
        } else {
            None
        };
        let selected = if let Some(run) = &replay {
            Some(run.failed.clone().ok_or("Run tests again.")?)
        } else if op == "case" {
            let cases = state.get::<Table>("cases")?;
            Some(cases.get::<String>(state.get::<usize>("index")?)?)
        } else {
            None
        };
        let mut run = suite::Run::default();
        run.capture = state.get::<bool>("frames")?;
        if let Some(previous) = &replay {
            run.cancel = previous.cancel.clone();
        }
        let cancel = run.cancel.clone();
        let base = base.to_owned();
        let (verify, active) = sync_channel(0);
        let thread = std::thread::Builder::new().spawn(move || {
            let result = suite::execute(
                &mut run,
                &tests,
                selected.as_deref(),
                &base,
                replay.as_ref(),
                &mut std::io::sink(),
            );
            // The new run has finished using the previous failure's files.
            drop(replay);
            // Verify once after the UI has polled since execution. Stop drops the
            // sender, but even a partial run still needs its retention pass.
            let _ = active.recv();
            let checked = run.finish(&tests, result.is_ok());
            Completed::Run {
                run: Box::new(run),
                result,
                checked,
            }
        })?;
        self.start_worker(op, cancel, thread, Some(verify))
    }

    fn start_worker(
        &mut self,
        op: &str,
        cancel: Arc<AtomicBool>,
        thread: JoinHandle<Completed>,
        verify: Option<SyncSender<()>>,
    ) -> Result<()> {
        self.worker = Some(Worker {
            cancel,
            thread: Some(thread),
            verify,
            focus: op.into(),
        });
        let state = &self.state;
        state.set(
            "preparing",
            matches!(op, "reload" | "run" | "check" | "playtest"),
        )?;
        state.set("running", true)?;
        state.set("focus", "stop")?;
        Ok(())
    }

    fn test_report(&self, text: &str) -> Result<()> {
        let text = if text.len() > 8192 {
            format!("{}... [truncated]", &text[..text.floor_char_boundary(8192)])
        } else {
            text.into()
        };
        self.state.set("report", text)?;
        Ok(())
    }

    fn finish_worker(&mut self) -> Result<()> {
        let mut worker = self.worker.take().unwrap();
        let mut done = worker.thread.take().unwrap().join();
        if worker.cancel.load(Ordering::Relaxed) {
            // Cancel can win after admission but before the handoff. Console may
            // wait for a graceful exit on Windows. Keep the worker slot busy until
            // both the child and its directory have gone, even on window close.
            if let Ok(Completed::Preview(Ok(child))) = done
                && let Ok(thread) = std::thread::Builder::new().spawn(move || {
                    drop(child);
                    Completed::Cancelled
                })
            {
                worker.thread = Some(thread);
                self.worker = Some(worker);
                return Ok(());
            }
            // On thread creation failure the closure drops its child here.
            done = Ok(Completed::Cancelled);
        }
        let state = &self.state;
        state.set("capture", Nil)?;
        state.set("running", false)?;
        state.set("preparing", false)?;
        state.set("stopping", false)?;
        state.set(
            "focus",
            match worker.focus.as_str() {
                "replay" => "reload",
                "playtest" => "back",
                other => other,
            },
        )?;
        if worker.focus == "playtest" {
            let message = match done {
                Ok(Completed::Preview(Ok(child))) => {
                    self.play = Some(child);
                    state.set("playtesting", true)?;
                    "In Console choose Play with friends. Keep it open while editing.".to_owned()
                }
                Ok(Completed::Preview(Err(e))) => e.to_string(),
                Ok(Completed::Cancelled) => "Cancelled".into(),
                _ => "Playtest worker stopped. Try again.".into(),
            };
            state.set("message", message)?;
            return Ok(());
        }
        let preview = matches!(worker.focus.as_str(), "run" | "check");
        let (mut run, result, checked) = match done {
            Ok(Completed::Cancelled) if preview => return self.finish("Cancelled"),
            Ok(Completed::Cancelled) => return self.test_report("Cancelled"),
            Err(_) if preview => return self.finish("Preview worker stopped. Try again."),
            Err(_) => return self.test_report("Test worker stopped. Reload tests."),
            Ok(Completed::Preview(Ok(child))) => return self.show_preview(child),
            Ok(Completed::Preview(Err(e))) => return self.finish(&e.to_string()),
            Ok(Completed::Reload(Err(e))) => return self.test_report(&e.to_string()),
            Ok(Completed::Reload(Ok(tests))) => {
                if let Err(e) = self.test_project() {
                    return self.test_report(&format!("Results discarded: {e}"));
                }
                let cases = match self.vm.run(|lua| lua.create_sequence_from(tests.names())) {
                    Ok(cases) => cases,
                    Err(error) => return self.test_report(&error.to_string()),
                };
                state.set("cases", cases)?;
                state.set("index", 1)?;
                state.set("focus", "suite")?;
                self.tests.snapshot = Some(tests);
                return Ok(());
            }
            Ok(Completed::Run {
                run,
                result,
                checked,
            }) => (*run, result, checked),
        };
        if let Err(e) = self
            .test_project()
            .and(checked)
            .and_then(|_| run.unchanged())
        {
            return self.test_report(&format!("Results discarded: {e}"));
        }
        if (result.is_ok() || run.failed.is_some())
            && let Some(image) = run.comparison.take()
        {
            let [width, height] = image.size;
            state.set(
                "sample",
                self.vm.run(|lua| {
                    let sample = lua.create_table()?;
                    sample.set("caseIndex", image.case_index + 1)?;
                    sample.set("label", image.label.as_str())?;
                    if let Some([expected, actual]) = image.samples {
                        sample.set("expected", format!("Expected {expected:?}"))?;
                        sample.set("actual", format!("Actual {actual:?}"))?;
                    }
                    sample.set("width", width)?;
                    sample.set("height", height)?;
                    Ok(sample)
                })?,
            )?;
            self.tests.comparison = Some(image);
        }
        let status = match result {
            Ok(()) if worker.focus == "replay" => "Failure not reproduced".into(),
            Ok(()) => "Last run: passed".into(),
            Err(_) if run.failed.is_some() => {
                if worker.focus == "replay" {
                    "Console replay".into()
                } else {
                    "Last run".into()
                }
            }
            Err(e) => format!("Failed: {e}"),
        };
        self.test_report(&format!("{status}\n{}", run.summary))?;
        if run.failed.is_some() {
            state.set("canReplay", true)?;
            if worker.focus == "replay" {
                state.set("focus", "replay")?;
            }
            self.tests.failure = Some(run);
        }
        Ok(())
    }

    // Signal a redraw only on worker or child completion, independently of asset imports.
    pub(super) fn poll(&mut self) -> Result<bool> {
        if let Some(worker) = &self.worker {
            if worker.finished() {
                self.finish_worker()?;
                return Ok(self.worker.is_none());
            }
            if let Some(verify) = &worker.verify {
                let _ = verify.try_send(());
            }
            return Ok(false);
        }
        let Some(Preview(child, _stage)) = &mut self.play else {
            return Ok(false);
        };
        let result = match child.poll() {
            Ok(None) => return Ok(false),
            Err(Error::Child(_, _, Some(message))) => Ok(message),
            Ok(Some(path)) | Err(Error::Child(_, path, None)) => outcome(&path),
            Err(e) => Err(e.into()),
        };
        self.finish(&result.unwrap_or_else(|e| e.to_string()))?;
        Ok(true)
    }

    fn show_preview(&mut self, preview: Preview) -> Result<()> {
        self.play = Some(preview);
        self.state.set("running", true)?;
        self.state.set("focus", "stop")?;
        Ok(())
    }

    fn finish(&mut self, message: &str) -> Result<()> {
        self.play.take();
        if self.state.get::<bool>("playtesting")? {
            self.state.set("playtesting", false)?;
            if self.state.get::<Option<String>>("focus")?.as_deref() == Some("endTest") {
                self.state.set(
                    "focus",
                    if self.state.get::<bool>("panel")? {
                        "back"
                    } else {
                        "export"
                    },
                )?;
            }
            // An independently closed Console must not interrupt an edit or export.
            if !self.state.get::<bool>("typing")? && !self.state.get::<bool>("importing")? {
                self.state.set("message", message)?;
            }
            return Ok(());
        }
        self.state.set("running", false)?;
        self.state.set("capture", Nil)?;
        let check = self.state.get::<Option<String>>("mode")?.as_deref() == Some("check");
        self.state
            .set("focus", if check { "check" } else { "run" })?;
        self.state.set("message", message)?;
        Ok(())
    }

    pub(super) fn serve(&mut self, base: &Path) -> Result<Option<PathBuf>> {
        if self.entry.is_some() && !self.state.get::<bool>("source")? {
            self.entry = None;
        }
        let Some(op) = self.state.get::<Option<String>>("request")? else {
            return Ok(None);
        };
        self.state.set("request", Nil)?;
        let selected = self.state.get::<Option<usize>>("example")?;
        let example = selected
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| EXAMPLES.get(i));
        let project = self.project.clone().ok_or("Open a project first");
        if self.play.is_some() && self.state.get::<bool>("playtesting")? {
            match op.as_str() {
                "endTest" => {
                    self.finish("Playtest ended")?;
                    return Ok(None);
                }
                "source" => (),
                _ => return Err("End the current playtest first.".into()),
            }
        }
        match op.as_str() {
            "reload" | "suite" | "case" | "replay" => {
                if let Err(e) = self.test_request(&op, base) {
                    self.test_report(&e.to_string())?;
                }
            }
            "leaveTests" => self.tests = Panel::default(),
            "stop" if self.worker.is_some() => {
                self.worker.as_mut().unwrap().stop();
                self.state.set("stopping", true)?;
            }
            "stop" => self.finish("Stopped")?,
            "run" | "check" | "playtest" => {
                self.finish("")?;
                let source = if op == "playtest" {
                    let (path, digest) = self
                        .published
                        .clone()
                        .ok_or("Export the saved project first.")?;
                    PreviewSource::Export(path, digest)
                } else if selected.is_some() {
                    PreviewSource::Example(example.ok_or("Select an example")?)
                } else {
                    let (root, limit) = project?.preview_sources().map_err(|e| e.detail)?;
                    PreviewSource::Project(root, limit)
                };
                let window = op == "run";
                let cancel = Arc::new(AtomicBool::new(false));
                let stop = cancel.clone();
                let thread = std::thread::Builder::new().spawn(move || {
                    let result = Scratch::new()
                        .map_err(|e| Error::Stage(e.to_string()))
                        .and_then(|stage| source.build(stage, window, stop));
                    Completed::Preview(result)
                })?;
                self.start_worker(&op, cancel, thread, None)?;
            }
            "console" => {
                self.finish("")?;
                let stage = Scratch::new()?;
                let rom = self.rom.as_ref().ok_or("Drop a ROM first")?;
                let child = crate::devkit::open_inspected(&stage.0, &rom.path, &rom.hash, None)?;
                self.show_preview(Preview(child, stage))?;
            }
            "copy" => {
                if self.state.get::<bool>("dirty")? {
                    return Err("Save changes before opening a copy".into());
                }
                let name = self.state.get::<String>("input")?;
                let path = base.join(examples::leaf(&name)?);
                example.ok_or("Select an example")?.copy(&path)?;
                self.state.set("typing", Nil)?;
                return Ok(Some(path));
            }
            "source" => {
                // Like the ROM inspector, keep the snapshot outside the Editor heap.
                // Closing the panel releases it without waiting for Luau collection.
                let text = Rc::new(project?.entry().map_err(|e| e.detail)?);
                let source = Rc::downgrade(&text);
                self.vm.run(|lua| {
                    let file = lua.create_table()?;
                    file.set("bytes", text.len())?;
                    let row = lua.create_function(
                        move |lua, (pos, column, width): (usize, usize, usize)| {
                            super::charge_native(lua, 1)?;
                            let text = source
                                .upgrade()
                                .ok_or_else(|| mlua::Error::runtime("Source closed"))?;
                            let rest = text
                                .get(pos.saturating_sub(1)..)
                                .ok_or_else(|| mlua::Error::runtime("Invalid source offset"))?;
                            let line = rest.split_once('\n').map_or(rest, |(line, _)| line);
                            let end = pos + line.len();
                            let line = line.strip_suffix('\r').unwrap_or(line).as_bytes();
                            let remaining = line.get(column..).unwrap_or_default();
                            let visible = &remaining[..width.min(remaining.len())];
                            Ok((lua.create_string(visible)?, end, remaining.len() > width))
                        },
                    )?;
                    file.set("row", row)?;
                    self.state.set("source", file)
                })?;
                self.entry = Some(text);
                self.state.set("panel", op)?;
                self.state.set("focus", "back")?;
            }

            _ => return Err("Unknown Workshop command".into()),
        }
        Ok(None)
    }
}

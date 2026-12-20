//! Stage data only. The matching Console admits inputs and judges the result.
use super::*;
use ax_core::cartridge::export::document::Inputs;
use ax_core::{
    Sample,
    input::{ActionKind, ActionSchema, MAX_SLOTS},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::{
    collections::BTreeSet,
    io::Write,
    time::{Duration, Instant},
};

use launch::{
    Object,
    frames::{Request, png_limit},
};
mod media;
mod retention;
pub use media::Comparison;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Suite {
    version: u16,
    buttons: Vec<String>,
    scenarios: Vec<Object<Case>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    name: String,
    ticks: u16,
    held: Vec<u64>,
    #[serde(default)]
    changes: Vec<(u16, Vec<u64>)>,
    #[serde(default)]
    axes: Vec<(u16, u8, String, ValueAtTick)>,
    #[serde(skip)]
    inputs: Vec<u8>,
    replay: Option<Object<Replay>>,
    frames: Option<String>,
    audio: Option<String>,
    #[serde(skip)]
    mix: Option<Vec<u8>>,
    #[serde(skip)]
    pictures: Option<Result<media::Pictures, Error>>,
    expect: Option<Object<launch::Expect>>,
}

#[derive(Deserialize)]
#[serde(
    untagged,
    expecting = "a scalar (0 to 65535) or an [x,y] pair (-32768 to 32767)"
)]
enum ValueAtTick {
    Scalar(u16),
    Pair([i16; 2]),
}

impl Case {
    fn window(&self) -> usize {
        let Some(Object(r)) = &self.replay else {
            return launch::WINDOW;
        };
        // GGRS counts from the last confirmed frame, or zero before the first
        // confirmation. At the window boundary it stalls instead of advancing.
        let needed = usize::from(r.depth) + usize::from(r.from != 0);
        if r.stalls == 0 {
            needed.max(launch::WINDOW)
        } else {
            needed
        }
    }

    fn expand(&self, schema: &ActionSchema) -> Result<Vec<u8>, Error> {
        let invalid = |reason: String| Error::Stage(format!("tests.json: {}: {reason}", self.name));
        let mut rows = vec![Sample::default(); self.held.len()];
        let mut bytes = Vec::with_capacity(usize::from(self.ticks) * rows.len() * Sample::BYTE_LEN);
        let mut held = &self.held;
        let mut changes = self.changes.iter().peekable();
        let mut axes = self.axes.iter().peekable();
        let mut assigned = BTreeSet::new();
        for tick in 0..self.ticks {
            if let Some((_, row)) = changes.next_if(|(at, _)| *at == tick) {
                held = row;
            }
            assigned.clear();
            while let Some((_, slot, name, value)) = axes.next_if(|(at, ..)| *at == tick) {
                let Some(sample) = slot
                    .checked_sub(1)
                    .and_then(|i| rows.get_mut(usize::from(i)))
                else {
                    return Err(invalid(format!("axes tick {tick}: unknown slot {slot}")));
                };
                if !assigned.insert((slot, name)) {
                    return Err(invalid(format!(
                        "axes tick {tick}: duplicate {name:?} for slot {slot}"
                    )));
                }
                match (schema.lookup(name), value) {
                    (Some((ActionKind::Scalar, i)), ValueAtTick::Scalar(v)) => {
                        sample.scalars[i] = *v;
                    }
                    (Some((ActionKind::Vector, i)), ValueAtTick::Pair(xy)) => {
                        sample.vectors[i] = *xy;
                        // Check the stick disk here for a source diagnostic. Console
                        // still admits each complete sample, including button masks.
                        schema
                            .bind(Sample {
                                vectors: sample.vectors,
                                ..Sample::default()
                            })
                            .map_err(|e| {
                                invalid(format!("axes tick {tick}: {name:?} slot {slot}: {e}"))
                            })?;
                    }
                    (Some((ActionKind::Delta, i)), ValueAtTick::Pair(xy)) => {
                        sample.deltas[i] = *xy;
                    }
                    (None, _) => {
                        return Err(invalid(format!(
                            "axes tick {tick}: unknown action {name:?} in ax.toml"
                        )));
                    }
                    (Some((ActionKind::Button, _)), _) => {
                        return Err(invalid(format!(
                            "axes tick {tick}: set button {name:?} in held or changes"
                        )));
                    }
                    _ => {
                        return Err(invalid(format!(
                            "axes tick {tick}: {name:?} needs an unsigned scalar or [x,y] for vector or delta"
                        )));
                    }
                }
            }
            for (&mask, sample) in held.iter().zip(&mut rows) {
                let previous = sample.buttons.held;
                sample.buttons.held = mask;
                sample.buttons.pressed = mask & !previous;
                sample.buttons.released = previous & !mask;
                bytes.extend(sample.to_le_bytes());
                // Only displacement expires. Stick and trigger positions persist.
                sample.deltas = Default::default();
            }
        }
        if let Some((tick, ..)) = axes.next() {
            return Err(invalid(format!(
                "axes tick {tick}: use chronological ticks from 0 to {}",
                self.ticks - 1
            )));
        }
        Ok(bytes)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Replay {
    remote: Option<u8>,
    #[serde(default)]
    from: u16,
    #[serde(default)]
    depth: u16,
    #[serde(default)]
    stalls: u16,
    watches: Vec<(String, Option<u8>)>,
    checks: Vec<(u16, Vec<i32>)>,
}

// Bind each run to the saved inputs that produced its cartridge.
pub struct Tests {
    suite: Suite,
    schema: Vec<u8>,
    spec: Vec<u8>,
    session: Vec<u8>,
    build: Build,
    sources: Inputs,
    root: PathBuf,
    limit: SourceLimits,
}

pub fn open(
    project: &Path,
    selected: Option<&str>,
    capture: bool,
    limit: Option<SourceLimits>,
) -> Result<Tests, Error> {
    // Workshop supplies its canonical grant; CLI also accepts relative folders.
    let root = if limit.is_some() {
        project.to_owned()
    } else {
        project
            .canonicalize()
            .map_err(|e| Error::Stage(format!("Cannot open project: {e}")))?
    };
    let project = root.as_path();
    let limits = limit.unwrap_or_else(|| usize::MAX.into());
    let document_bytes = limits.input_bytes.min(INPUT_BYTES);
    let data = input(project, "tests.json", document_bytes)?;
    let Object(mut suite): Object<Suite> =
        serde_json::from_slice(&data).map_err(|e| Error::Stage(format!("tests.json: {e}")))?;
    if suite.version != 1 || !(1..=32).contains(&suite.scenarios.len()) {
        return Err(Error::Stage(
            "tests.json: use version 1 and 1–32 scenarios".into(),
        ));
    }
    let mut names = BTreeSet::new();
    let mut total = 0;
    for (index, Object(case)) in suite.scenarios.iter_mut().enumerate() {
        let invalid = |rule: &str| Error::Stage(format!("tests.json: scenarios[{index}]: {rule}"));
        launch::identifier(&case.name).map_err(|rule| invalid(&format!("name: {rule}")))?;
        if !names.insert(case.name.as_str()) {
            return Err(invalid(&format!("duplicate name: {}", case.name)));
        }
        if !(1..=launch::SCRIPT_TICKS).contains(&case.ticks) {
            return Err(invalid(&format!(
                "ticks must be 1–{}",
                launch::SCRIPT_TICKS
            )));
        }
        if !(1..=MAX_SLOTS).contains(&case.held.len())
            || case
                .expect
                .as_ref()
                .is_some_and(|Object(e)| case.held.len() != e.scores.len())
        {
            return Err(invalid(&format!(
                "held and scores must cover the same 1–{MAX_SLOTS} slots"
            )));
        }
        if case.changes.windows(2).any(|w| w[0].0 >= w[1].0)
            || case
                .changes
                .iter()
                .any(|(t, row)| *t == 0 || *t >= case.ticks || row.len() != case.held.len())
        {
            return Err(invalid(
                "changes need increasing ticks after 0 and before the end, with one mask per slot",
            ));
        }
        if case.expect.is_none() && case.replay.is_none() {
            return Err(invalid("supply expect or a mid-match replay with checks"));
        }
        if let Some(Object(r)) = &case.replay {
            if r.checks.is_empty() {
                return Err(invalid("replay needs checks"));
            }
            launch::check_observations(&r.watches, &r.checks, case.ticks)
                .map_err(|e| Error::Stage(format!("tests.json: scenarios[{index}].replay.{e}")))?;
            if let Some(slot) = r.remote {
                if case.held.len() == 1 {
                    return Err(invalid(
                        "replay.remote: solo play needs a local seat. Keep watches and checks. Omit remote, from, depth and stalls.",
                    ));
                }
                if !(1..=case.held.len()).contains(&usize::from(slot)) {
                    return Err(invalid("replay.remote must name a player slot"));
                }
                if r.depth == 0 || r.from.saturating_add(r.depth) >= case.ticks {
                    return Err(invalid(
                        "remote replay needs positive depth and from + depth below ticks",
                    ));
                }
            } else if (r.from, r.depth, r.stalls) != (0, 0, 0) {
                return Err(invalid(
                    "local replay: omit from, depth and stalls. A delay needs a remote seat and at least two players.",
                ));
            }
        }
        let window = case.window();
        if window < *launch::REPLAY_WINDOWS.start() {
            return Err(invalid("replay from tick 0 at depth 1 needs stalls = 0"));
        }
        if window > *launch::REPLAY_WINDOWS.end() {
            return Err(invalid(&format!(
                "replay depth needs a {window}-tick prediction window, maximum {}. Reduce depth.",
                launch::REPLAY_WINDOWS.end()
            )));
        }
        if let Some(file) = &case.audio {
            launch::leaf(file).map_err(invalid)?;
            if limit.is_some() || selected.is_none_or(|name| name == case.name) {
                case.mix = Some(input(project, file, document_bytes)?);
            }
        }
        if let Some(file) = &case.frames {
            launch::leaf(file).map_err(invalid)?;
            if limit.is_some() || capture && selected.is_none_or(|name| name == case.name) {
                case.pictures = Some(media::Pictures::read(project, file, case, document_bytes));
            }
        }
        total += usize::from(case.ticks) * case.held.len() * Sample::BYTE_LEN;
        if total > 64 << 20 {
            return Err(invalid("expanded inputs exceed 64 MiB across this suite"));
        }
    }
    if let Some(name) = selected {
        launch::identifier(name).map_err(|rule| Error::Stage(format!("--scenario: {rule}")))?;
        if !names.contains(name) {
            return Err(Error::Stage(format!(
                "scenario not found in tests.json: {name}"
            )));
        }
    }
    let (build, sources) = Inputs::compile(project, limits).map_err(Error::Build)?;
    let declared = build
        .actions()
        .ok_or_else(|| Error::Stage("ax.toml: declare actions to run tests".into()))?;
    let declarations = declared.declarations();
    let buttons = declarations
        .iter()
        .filter(|(_, kind)| *kind == ActionKind::Button)
        .map(|(name, _)| name.as_ref());
    if !buttons.eq(suite.buttons.iter().map(String::as_str)) {
        return Err(Error::Stage(
            "tests.json: buttons must match ax.toml button names in declaration order".into(),
        ));
    }
    let schema = declared.recording_json();
    if schema.len() > launch::JSON_LIMIT {
        return Err(Error::Stage(
            "tests.json: input schema exceeds the Console limit".into(),
        ));
    }
    // The whole suite is bounded above. Reject malformed rows before staging
    // output or starting the first Console, even on a selected-case run.
    for Object(case) in &mut suite.scenarios {
        case.inputs = case.expand(declared)?;
    }
    Ok(Tests {
        suite,
        schema,
        spec: data,
        session: input(project, "session.json", launch::JSON_LIMIT)?,
        build,
        sources,
        root,
        limit: limits,
    })
}

impl Tests {
    pub fn matches_envelope(&self, report: &Value, window: usize) -> bool {
        report["version"] == 1
            && report["phase"] == "complete"
            && report["partial"] == false
            && report["identity"]["hz"] == ax_core::scheduler::TICK_HZ
            && report["identity"]["runtime"] == launch::RUNTIME
            && report["identity"]["prediction_window"] == window
            && report["identity"]["input_delay"] == launch::INPUT_DELAY
            && report["identity"]["session_file_sha256"] == hash(&self.session)
            && report["identity"]["schema_file_sha256"] == hash(&self.schema)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.suite.scenarios.iter().map(|Object(c)| c.name.as_str())
    }

    fn verify(&self) -> Result<(), Error> {
        self.sources
            .verify(&self.root, self.limit)
            .map_err(|e| Error::Stage(format!("{e}. Reload tests.")))?;
        for (name, expected, cap) in [
            (
                "tests.json",
                &self.spec,
                self.limit.input_bytes.min(INPUT_BYTES),
            ),
            ("session.json", &self.session, launch::JSON_LIMIT),
        ] {
            if input(&self.root, name, cap)? != *expected {
                return Err(Error::Stage(format!("{name} changed. Reload tests.")));
            }
        }
        Ok(())
    }
}

type FileRecord = (PathBuf, usize, String);

#[derive(Default)]
pub struct Run {
    pub capture: bool,
    pub comparison: Option<Comparison>,
    selection: Option<String>,
    verified: Option<std::time::SystemTime>,
    pub cancel: Arc<AtomicBool>,
    pub summary: String,
    pub failed: Option<String>,
    dir: PathBuf,
    receipts: Vec<PathBuf>,
    files: Vec<FileRecord>,
    recorded: Option<Value>,
    // Keep the directory live while Workshop offers Replay failure.
    lease: Option<fs::File>,
    console: String,
}

pub fn run(
    project: &Path,
    selected: Option<&str>,
    capture: bool,
    out: &mut impl Write,
) -> Result<(), Error> {
    let tests = open(project, selected, capture, None)?;
    let mut run = Run {
        capture,
        ..Default::default()
    };
    let result = execute(&mut run, &tests, selected, Path::new(""), None, out);
    run.finish(&tests, result)?;
    // Do not print a pass before the project and all staged outputs are verified.
    for (index, name) in tests.names().enumerate() {
        if selected.is_none_or(|s| s == name) {
            let receipt =
                Path::new(run.dir.file_name().unwrap()).join(format!("case-{index}/report.json"));
            writeln!(out, "{name} passed: {}", receipt.display())
                .map_err(|e| Error::Output(name.into(), e))?;
        }
    }
    Ok(())
}

impl Run {
    fn captures(&self, case: &Case) -> bool {
        self.capture && case.frames.is_some()
    }

    pub fn verify_inputs(&self, tests: &Tests) -> Result<(), Error> {
        tests.verify()?;
        let document_bytes = tests.limit.input_bytes.min(INPUT_BYTES);
        for Object(case) in &tests.suite.scenarios {
            if self.selection.as_ref().is_some_and(|n| *n != case.name) {
                continue;
            }
            if self.captures(case) {
                case.pictures()?.verify(&tests.root, document_bytes)?;
            }
            if let Some(file) = &case.audio
                && case.mix.as_ref() != Some(&input(&tests.root, file, document_bytes)?)
            {
                return Err(Error::Stage(format!("{file} changed. Reload tests.")));
            }
        }
        Ok(())
    }

    fn remember(&mut self, name: impl AsRef<Path>, data: &[u8]) {
        self.files
            .push((name.as_ref().to_owned(), data.len(), hash(data)));
    }

    // A worker can finish between redraws. Check for later edits before displaying
    // its snapshot. Both completion and replay still hash every file in full.
    pub fn unchanged(&self) -> Result<(), Error> {
        let Some(start) = self.verified else {
            return Ok(());
        };
        for (name, len, _) in &self.files {
            self.check_folder(name)?;
            if !self.dir.join(name).symlink_metadata().is_ok_and(|meta| {
                launch::regular(&meta)
                    && meta.len() == *len as u64
                    && meta.modified().is_ok_and(|m| m <= start)
            }) {
                return Err(Error::Stage(format!(
                    "{} changed. Run tests again.",
                    name.display()
                )));
            }
        }
        Ok(())
    }

    pub fn finish(&mut self, tests: &Tests, result: Result<(), Error>) -> Result<(), Error> {
        if self.dir.as_os_str().is_empty() {
            return result;
        }
        let start = std::time::SystemTime::now();
        let checked = self.verify().and_then(|()| self.verify_inputs(tests));
        if checked.is_ok() {
            self.verified = Some(start);
        } else {
            self.failed = None;
        }
        let complete = checked.is_ok() && (result.is_ok() || self.failed.is_some());
        if let Err(e) = self.retain(&tests.root, complete) {
            self.warn(e);
        }
        checked.and(result)
    }

    fn warn(&mut self, e: io::Error) {
        let warning = format!("Could not rotate test results: {e}");
        self.summary.push_str(&format!("{warning}\n"));
        eprintln!("{warning}");
    }

    fn verify(&self) -> Result<(), Error> {
        self.verify_files(0..0)
    }

    fn check_folder(&self, name: &Path) -> Result<(), Error> {
        let parent = self.dir.join(name.parent().unwrap_or(Path::new("")));
        if parent.canonicalize().ok().as_ref() != Some(&parent) {
            return Err(Error::Stage("Test folder changed. Run tests again.".into()));
        }
        Ok(())
    }

    fn verify_files(&self, skip: std::ops::Range<usize>) -> Result<(), Error> {
        for (i, (name, len, digest)) in self.files.iter().enumerate() {
            if skip.contains(&i) {
                continue;
            }
            self.check_cancel()?;
            self.check_folder(name)?;
            let (size, actual) =
                cartridge::export::hash_input(&self.dir.join(name), name.display(), *len)
                    .map_err(Error::Stage)?;
            if size != *len as u64 || format!("{actual:x}") != *digest {
                return Err(Error::Stage(format!(
                    "{} changed. Run tests again.",
                    name.display()
                )));
            }
        }
        Ok(())
    }

    fn collect(&self, child: &mut Console, case: &str) -> Result<(ExitStatus, Vec<u8>), Error> {
        let start = Instant::now();
        loop {
            self.check_cancel()?;
            if let Some(status) = child.try_wait()? {
                // Only a new report can describe this invocation.
                let data = self
                    .check_folder(&child.receipt)
                    .and_then(|()| input(&self.dir, &child.receipt, launch::REPORT_LIMIT))
                    .map_err(|_| child.no_receipt(status))?;
                return Ok((status, data));
            }
            if start.elapsed() > Duration::from_secs(75) {
                return Err(Error::Stage(format!("{case}: Console timed out")));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn check_cancel(&self) -> Result<(), Error> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(Error::Stage("Cancelled".into()));
        }
        Ok(())
    }
}

pub fn execute(
    run: &mut Run,
    tests: &Tests,
    selected: Option<&str>,
    base_dir: &Path,
    replay: Option<&Run>,
    out: &mut impl Write,
) -> Result<(), Error> {
    if selected.is_some_and(|name| !tests.names().any(|n| n == name)) {
        return Err(Error::Stage("Selection changed. Reload tests.".into()));
    }
    run.selection = selected.map(str::to_owned);
    run.verify_inputs(tests)?;
    run.check_cancel()?;
    let suite = &tests.suite;
    // Replay follows the failing case, even when another case requested pictures.
    if run.capture
        && replay.is_none()
        && !suite.scenarios.iter().any(|Object(case)| {
            case.frames.is_some() && selected.is_none_or(|name| name == case.name)
        })
    {
        return Err(Error::Stage(
            "Capture unsupported. Select a scenario with frames in tests.json or turn capture off."
                .into(),
        ));
    }
    let schema = &tests.schema;
    let path = executable()?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let file =
        fs::File::open(&path).map_err(|e| Error::Stage(format!("cannot open {name}: {e}")))?;
    let digest =
        launch::file_hash(file).map_err(|e| Error::Stage(format!("cannot hash {name}: {e}")))?;
    let console = format!("{digest:x}");
    let mut nonce = [0; 8];
    getrandom::getrandom(&mut nonce)
        .map_err(|e| Error::Stage(format!("cannot name test folder: {e}")))?;
    let folder = format!("ax-test-{:016x}", u64::from_le_bytes(nonce));
    let dir = base_dir.join(&folder);
    if let Some(previous) = replay {
        if previous.capture != run.capture
            || previous.console != console
            || previous.failed.as_deref() != selected
        {
            return Err(Error::Stage(
                "Console or selection changed. Run tests again.".into(),
            ));
        }
        previous.verify()?;
    }
    run.check_cancel()?;
    // Retire a previous interruption while this launch can still be stopped
    // without leaving new staging files. Keep complete results until verified.
    if let Err(e) = run.supersede(base_dir, &tests.root, false) {
        run.warn(e);
    }
    run.check_cancel()?;
    Job::stage_session(&dir, &tests.session)?;
    run.dir = dir
        .canonicalize()
        .map_err(|e| Error::Stage(format!("Cannot locate test folder: {e}")))?;
    run.summary.push_str(&format!("Folder: {folder}\n"));
    let dir = run.dir.clone();
    let rom = hash(tests.build.bytes());
    tests
        .build
        .publish(&dir.join("game.axrom"))
        .map_err(Error::Publish)?;
    run.remember("game.axrom", tests.build.bytes());
    run.remember("session.json", &tests.session);
    let write = |name: &str, bytes: &[u8]| examples::write(&dir, name, bytes).map_err(Error::Stage);
    write("schema.json", schema)?;
    run.remember("schema.json", schema);
    let shared = run.files.len();

    writeln!(out, "Test folder: {folder}").map_err(|e| Error::Output(folder.clone(), e))?;

    let seed = serde_json::from_slice::<Value>(&tests.session)
        .ok()
        .and_then(|s| s["seed"].as_u64());
    for (index, Object(case)) in suite.scenarios.iter().enumerate() {
        let output = |e| Error::Output(case.name.clone(), e);
        if selected.is_some_and(|s| s != case.name) {
            continue;
        }
        let start_case = run.files.len();
        let window = case.window();
        let bytes = &case.inputs;
        // A staged null asserts the match is still running. Omitting --expect
        // would let an early finish pass, including on detached replay.
        let expected = serde_json::to_vec(&case.expect).unwrap();
        let result = json!(case.expect.as_ref().map(|Object(e)| e.result()));
        let inputs = format!("inputs-{index}.bin");
        let expect = format!("expect-{index}.json");

        write(&inputs, bytes)?;
        write(&expect, &expected)?;
        run.remember(&inputs, bytes);
        run.remember(&expect, &expected);
        let audio = format!("audio-{index}.toml");
        if let Some(plan) = &case.mix {
            write(&audio, plan)?;
            run.remember(&audio, plan);
        }
        let frames = format!("frames-{index}.json");
        let pictures = run.captures(case).then(|| case.pictures()).transpose()?;
        if let Some(p) = pictures {
            write(&frames, &p.bytes)?;
            run.remember(&frames, &p.bytes);
        }
        let ticks = case.ticks.to_string();
        let base = [
            "run",
            "game.axrom",
            "--session",
            "session.json",
            "--ticks",
            &ticks,
            "--input-schema",
            "schema.json",
            "--inputs",
            &inputs,
            "--expect",
            &expect,
        ];
        let mut first = replay.and_then(|r| r.recorded.clone());
        let recording = format!("case-{index}.axr");
        let passes = if let (Some(original), Some(previous)) = (&first, replay) {
            let data = input(&previous.dir, &recording, launch::RECORDING_BYTES)?;
            let item = match original["artifacts"].as_array().map(Vec::as_slice) {
                Some([item]) if case.mix.is_none() => item,
                Some([cues, mix, item])
                    if case.mix.is_some() && cues["role"] == "cues" && mix["role"] == "audio" =>
                {
                    item
                }
                _ => {
                    return Err(Error::Stage(
                        "Missing or ambiguous recording. Run tests again.".into(),
                    ));
                }
            };
            if item["role"] != "recording" || item["sha256"] != hash(&data) {
                return Err(Error::Stage("Recording changed. Run tests again.".into()));
            }
            write(&recording, &data)?;
            run.remember(&recording, &data);
            1..2
        } else if let Some(Object(r)) = &case.replay {
            // Local recording already uses straight inputs. Only delayed delivery
            // or a second frame comparison needs another run after detached replay.
            if r.remote.is_some() || pictures.is_some() {
                0..3
            } else {
                0..2
            }
        } else {
            0..1
        };
        for pass in passes {
            let stage = ["case", "replay", "straight"][pass];
            let receipt = format!("{stage}-{index}");
            let plan_file = format!("{receipt}.json");
            let mut args = base.to_vec();
            let mut schedule = None;
            let straight = pass == 2;
            let work = match &case.replay {
                Some(Object(r)) if !straight && r.remote.is_some() => ax_core::game::Work {
                    restores: 1,
                    max_depth: r.depth.into(),
                    resimulated: r.depth.into(),
                    stalls: r.stalls.into(),
                },
                _ => Default::default(),
            };
            if pass == 1 {
                args = vec!["run", "game.axrom", "--replay", &recording];
            } else if let Some(Object(r)) = &case.replay {
                let remote = r.remote.filter(|_| !straight);
                let mut arrivals = Vec::new();
                if remote.is_some() {
                    let resume = r.from + r.depth;
                    for t in 0..case.ticks {
                        arrivals.push(if t < r.from {
                            u32::from(t)
                        } else {
                            u32::from(t.max(resume)) + u32::from(r.stalls)
                        });
                    }
                }
                let plan = launch::Plan {
                    version: 1,
                    remote,
                    arrivals,
                    prediction_window: (window != launch::WINDOW).then_some(window),
                    expected_work: Some(json!(work)),
                    watches: r.watches.clone(),
                    checks: r.checks.clone(),
                };
                let data = serde_json::to_vec(&plan).unwrap();
                if data.len() > launch::REPLAY_PLAN_BYTES {
                    return Err(Error::Stage(format!(
                        "tests.json: {}: replay plan is {} bytes, Console limit is {}. Reduce checks or split the scenario.",
                        case.name,
                        data.len(),
                        launch::REPLAY_PLAN_BYTES
                    )));
                }
                write(&plan_file, &data)?;
                run.remember(&plan_file, &data);
                schedule = Some(hash(&data));
                args.extend(["--record", &plan_file]);
            }
            // Compare corrected and straight pictures. Replaying the trace
            // here needs no third set of images.
            let media = pictures.filter(|_| pass != 1);
            let media_start = args.len();
            if media.is_some() {
                args.extend(["--frames", &frames]);
            }
            if case.mix.is_some() {
                args.extend(["--audio", &audio]);
            }
            writeln!(
                out,
                "{}: ax-console {} --out rerun-{receipt}",
                case.name,
                args.join(" ")
            )
            .map_err(output)?;
            run.check_cancel()?;
            // Recheck shared inputs and this case before Console opens them.
            run.verify_files(shared..start_case)?;
            run.check_cancel()?;
            let stage = dir.join(&receipt);
            if stage
                .try_exists()
                .map_err(|e| Error::Stage(e.to_string()))?
            {
                return Err(Error::Stage(format!("{receipt} already exists")));
            }
            let mut child = spawn(&dir, &args, &receipt)?;
            run.receipts.push(stage);
            let response = run.collect(&mut child, &case.name);
            // Reap Console before inspecting the fresh output it was writing.
            let report_path = child.receipt.clone();
            drop(child);
            let remember = |run: &mut Run, items: Option<&[Value]>| {
                media::remember_outputs(
                    run,
                    &receipt,
                    items,
                    case.mix.is_some(),
                    media,
                    pass != 1 && case.replay.is_some(),
                );
            };
            let (status, data) = response.inspect_err(|_| remember(run, None))?;
            run.remember(&report_path, &data);
            let invalid = || {
                Error::Stage(format!(
                    "invalid Console receipt: {}",
                    Path::new(&folder).join(&report_path).display()
                ))
            };
            let report: Value = serde_json::from_slice(&data).map_err(|_| invalid())?;
            let id = &report["identity"];
            let mut artifacts = report["artifacts"]
                .as_array()
                .cloned()
                .ok_or_else(invalid)?;
            let completed = matches!(status.code(), Some(0 | 1));
            remember(run, Some(&artifacts));
            if let Some(plan) = &case.mix
                && completed
            {
                media::check_mix(run, &receipt, plan, &report, &mut artifacts, first.as_ref())?;
            }
            if let Some(p) = media
                && completed
            {
                p.check(
                    run,
                    index,
                    &receipt,
                    &report,
                    &mut artifacts,
                    first.as_ref(),
                )?;
            }
            let mut complete = tests.matches_envelope(&report, window)
                && (media.is_some()
                    || report.get("capture").is_none() && report.get("graphics").is_none())
                && report["initialized"] == true
                && report["requested"] == case.ticks
                && report["forward"] == case.ticks
                && report["last_confirmed"] == case.ticks - 1
                && id["rom_sha256"] == rom
                && id["player_sha256"] == console
                && id["inputs_sha256"] == hash(bytes)
                && id["expect_sha256"] == hash(&expected)
                && seed.is_some_and(|n| id["seed"] == n)
                && case
                    .expect
                    .as_ref()
                    .is_none_or(|Object(e)| id["seed"] == e.seed)
                && id["slots"] == case.held.len()
                && id["neutral"] == false
                && id["paced"] == false
                && id["format"]["sample_bytes"] == Sample::BYTE_LEN
                && id["format"]["manifest"] == launch::MANIFEST_VERSION
                && id["format"]["contract"] == cartridge::MATCH_CONTRACT_VERSION
                && ["rules_sha256", "context_sha256", "actions_sha256"]
                    .iter()
                    .all(|key| {
                        id[*key].as_str().is_some_and(|v| {
                            v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit())
                        })
                    })
                && id["required"] == json!(["cpu_game"])
                && id["effective"] == id["required"];
            let passed = status.success()
                && report["exit"] == 0
                && report["status"] == "ok"
                && report.get("failed_tick") == Some(&Value::Null)
                && report.get("reason") == Some(&Value::Null)
                && report.get("field") == Some(&Value::Null)
                && report["restores"] == work.restores
                && report["max_depth"] == work.max_depth
                && report["resimulated"] == work.resimulated
                && report["stalls"] == work.stalls
                && report["attempts"] == u64::from(case.ticks) + work.stalls
                && report.get("first_difference") == Some(&Value::Null)
                && report.get("result") == Some(&result);
            if let Some(Object(r)) = &case.replay {
                complete &= report["trace_sha256"]
                    .as_str()
                    .is_some_and(|s| s.len() == 64);
                if let Some(original) = &first {
                    let mut wanted = original["identity"].clone();
                    if straight {
                        wanted["roster"] = json!("local");
                        wanted["schedule_sha256"] = json!(schedule);
                    }
                    complete &= launch::compare_identity(&wanted, id).is_ok()
                        && original["trace_sha256"] == report["trace_sha256"];
                } else {
                    let roster = match r.remote {
                        Some(slot) => json!({"remote":slot}),
                        None => json!("local"),
                    };
                    complete &= id["schedule_sha256"] == json!(schedule) && id["roster"] == roster;
                    first = Some(report.clone());
                }
                if pass != 1 && completed {
                    let data = input(&dir, format!("{receipt}/run.axr"), launch::RECORDING_BYTES)?;
                    if Value::Array(artifacts)
                        != json!([{"role":"recording","path":"run.axr","bytes":data.len(),"sha256":hash(&data),"complete":true}])
                    {
                        return Err(Error::Stage("Invalid Console recording".into()));
                    }
                    if pass == 0 {
                        write(&recording, &data)?;
                        run.remember(&recording, &data);
                        let mut command =
                            vec!["ax-console", "run", "game.axrom", "--replay", &recording];
                        command.extend_from_slice(&args[media_start..]);
                        writeln!(
                            out,
                            "Reproduce: {} --out reproduce-{index}",
                            command.join(" ")
                        )
                        .map_err(output)?;
                    }
                } else {
                    complete &= artifacts.is_empty();
                }
            } else {
                complete &= id["roster"] == "local" && artifacts.is_empty();
            }
            if completed && (!complete || status.success() && !passed) {
                return Err(invalid());
            }
            if !passed {
                let at = report["failed_tick"].as_i64().map_or_else(
                    || report["phase"].as_str().unwrap_or("receipt").to_owned(),
                    |tick| {
                        if tick == -1 {
                            "initial".into()
                        } else {
                            format!("tick {tick}")
                        }
                    },
                );
                let mut diagnostic = format!(
                    "{} failed: {}: {} {} ({})",
                    case.name,
                    at,
                    report["reason"]
                        .as_str()
                        .unwrap_or("invalid Console receipt"),
                    if report["first_difference"].is_null() {
                        &report["field"]
                    } else {
                        &report["first_difference"]
                    },
                    Path::new(&folder).join(&report_path).display()
                );
                let replay_error = status.code() == Some(2)
                    && report["exit"] == 2
                    && report["status"] == "invalid_input"
                    && report["reason"]
                        .as_str()
                        .is_some_and(launch::replay_diagnostic);
                let capture_error = status.code() == Some(5)
                    && report["exit"] == 5
                    && report["status"] == "host_fault"
                    && ((report["reason"] == "audio_memory" && case.mix.is_some())
                        || (report["reason"] == "gpu_wait" && media.is_some()));
                if (replay_error || capture_error)
                    && let Some(message) = report["detail"].as_str()
                    && message.len() <= 3072
                    && message.bytes().all(|b| b == b' ' || b.is_ascii_graphic())
                {
                    diagnostic.push_str(&format!("\n{message}"));
                }
                if status.code() == Some(4)
                    && let Some(message) = game_fault(&report, &rom, tests.build.source_map())
                {
                    diagnostic.insert_str(0, &format!("{message}\n"));
                }
                if let Some(pictures) = media {
                    diagnostic.push_str(&format!(" [{}]", pictures.request.profile));
                }
                writeln!(out, "{diagnostic}").map_err(output)?;
                // Console already explains the profile on stderr. Workshop
                // needs the same advice from its own validated request.
                if status.code() == Some(6)
                    && report["exit"] == 6
                    && report["phase"] == "presentation"
                    && let Some(pictures) = media
                    && let Some(reason) = report["reason"].as_str()
                    && let Some(hint) = pictures.request.adapter_help(reason)
                {
                    diagnostic.push_str(&format!("\n{hint}"));
                }
                run.summary.insert_str(0, &format!("{diagnostic}\n"));
                if status.code() == Some(1)
                    && report["exit"] == 1
                    && report["status"] == "mismatch"
                    && report["failed_tick"].is_i64()
                    && report["first_difference"]["tick"] == report["failed_tick"]
                {
                    run.console = console;
                    run.failed = Some(case.name.clone());
                    if report["first_difference"]["view"].is_null() {
                        // A passing picture from an earlier case cannot explain this failure.
                        run.comparison = None;
                    }
                    if pass != 2 && pictures.is_none() {
                        run.recorded = first;
                    }
                }
                return Err(Error::Stage("project test failed".into()));
            }
        }
        run.summary.push_str(&format!("{} passed\n", case.name));
    }
    Ok(())
}

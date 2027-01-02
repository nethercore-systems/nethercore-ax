//! Stage data only. The matching Console admits inputs and judges the result.
use super::*;
use ax_core::cartridge::export::document::{Inputs, StagedHash};
use ax_core::{
    Sample,
    input::{ActionKind, ActionSchema, MAX_SLOTS},
};
use ggrs::InputPredictor;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    time::Instant,
};

use launch::{
    Object,
    frames::{Request, png_limit},
};
pub mod explore;
mod media;
pub mod peers;
mod retention;
pub use media::Comparison;

pub const DEFAULT: &str = "tests.json";

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Suite {
    version: u16,
    #[serde(
        default,
        deserialize_with = "launch::present",
        skip_serializing_if = "Option::is_none"
    )]
    session: Option<String>,
    buttons: Vec<String>,
    scenarios: Vec<Object<Case>>,
}

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Case {
    name: String,
    ticks: u16,
    held: Vec<u64>,
    #[serde(default)]
    changes: Vec<(u16, Vec<u64>)>,
    #[serde(default)]
    axes: Vec<(u16, u8, String, ValueAtTick)>,
    replay: Option<Object<Replay>>,
    frames: Option<String>,
    audio: Option<String>,
    expect: Option<Expectation>,
}

#[derive(serde::Serialize)]
enum Expectation {
    #[serde(rename = "observed")]
    Observed,
    #[serde(untagged)]
    Exact(launch::Expect),
}

// Dispatch by JSON type. An untagged enum would discard field-specific
// errors from the existing result parser, including duplicate scores.
impl<'de> Deserialize<'de> for Expectation {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Expected;

        impl<'de> serde::de::Visitor<'de> for Expected {
            type Value = Expectation;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a result object or the string 'observed'")
            }

            fn visit_str<E: serde::de::Error>(self, mode: &str) -> Result<Self::Value, E> {
                if mode == "observed" {
                    Ok(Expectation::Observed)
                } else {
                    Err(E::custom(
                        "expect needs a result object, null or 'observed'",
                    ))
                }
            }

            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                map: M,
            ) -> Result<Self::Value, M::Error> {
                launch::Expect::deserialize(serde::de::value::MapAccessDeserializer::new(map))
                    .map(Expectation::Exact)
            }
        }
        d.deserialize_any(Expected)
    }
}

#[derive(Deserialize, serde::Serialize)]
#[serde(
    untagged,
    expecting = "a scalar (0 to 65535) or an [x,y] pair (-32768 to 32767)"
)]
enum ValueAtTick {
    Scalar(u16),
    Pair([i16; 2]),
}

#[derive(Clone, Copy)]
struct Delay {
    slot: u8,
    from: u16,
    depth: u16,
    stalls: u16,
}

impl Delay {
    fn work(self) -> ax_core::game::Work {
        ax_core::game::Work {
            restores: 1,
            max_depth: self.depth.into(),
            resimulated: self.depth.into(),
            stalls: self.stalls.into(),
        }
    }

    fn arrivals(self, ticks: u16) -> Vec<u32> {
        let resume = self.from + self.depth;
        (0..ticks)
            .map(|tick| {
                if tick < self.from {
                    u32::from(tick)
                } else {
                    u32::from(tick.max(resume)) + u32::from(self.stalls)
                }
            })
            .collect()
    }
}

impl Case {
    fn observed(&self) -> bool {
        matches!(self.expect, Some(Expectation::Observed))
    }

    fn exact(&self) -> Option<&launch::Expect> {
        match &self.expect {
            Some(Expectation::Exact(e)) => Some(e),
            _ => None,
        }
    }

    fn check_players(&self, file: &str, roster: &str, slots: u64) -> Result<(), Error> {
        if slots != self.held.len() as u64 {
            return Err(Error::Stage(format!(
                "{file}: {}: held has {} {}, {roster} player_count is {slots}. Supply one input per player.",
                self.name,
                self.held.len(),
                if self.held.len() == 1 {
                    "entry"
                } else {
                    "entries"
                }
            )));
        }
        Ok(())
    }

    fn plans(&self, capture: bool) -> impl Iterator<Item = &String> {
        self.audio
            .iter()
            .chain(self.frames.iter().filter(move |_| capture))
    }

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

    // Validate the saved events once, without expanding long holds. A selected
    // case visits the same spans again on the worker to stage its recording.
    fn rows(
        &self,
        file: &str,
        schema: &ActionSchema,
        mut emit: impl FnMut(std::ops::Range<u16>, &[Sample]),
    ) -> Result<(), Error> {
        let invalid = |reason: String| Error::Stage(format!("{file}: {}: {reason}", self.name));
        let mut rows = vec![Sample::default(); self.held.len()];
        let mut held = &self.held;
        let mut changes = self.changes.iter().peekable();
        let mut axes = self.axes.iter().peekable();
        let mut assigned = BTreeSet::new();
        let mut tick = 0;
        while tick < self.ticks {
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
            }
            let next = changes
                .peek()
                .map_or(self.ticks, |c| c.0)
                .min(axes.peek().map_or(self.ticks, |a| a.0));
            if next <= tick || next > self.ticks {
                return Err(invalid(format!(
                    "axes tick {next}: use chronological ticks from 0 to {}",
                    self.ticks - 1
                )));
            }
            emit(tick..tick + 1, &rows);
            // Button edges and displacement expire after one tick. Stick and
            // trigger positions persist until the next authored change.
            for sample in &mut rows {
                sample.buttons.pressed = 0;
                sample.buttons.released = 0;
                sample.deltas = Default::default();
            }
            if next > tick + 1 {
                emit(tick + 1..next, &rows);
            }
            tick = next;
        }
        if let Some((tick, ..)) = axes.next() {
            return Err(invalid(format!(
                "axes tick {tick}: use chronological ticks from 0 to {}",
                self.ticks - 1
            )));
        }
        Ok(())
    }

    fn expand(&self, file: &str, schema: &ActionSchema) -> Result<(Vec<u8>, Option<Delay>), Error> {
        let mut bytes =
            Vec::with_capacity(usize::from(self.ticks) * self.held.len() * Sample::BYTE_LEN);
        let mut predicted = [Sample::default(); MAX_SLOTS];
        let mut delay = None;
        self.rows(file, schema, |span, row| {
            // Prefer a change during play. A final-tick change cannot be
            // corrected without extending the author's recording.
            let from = span.start;
            if row.len() >= 2
                && from + 1 < self.ticks
                && let Some(i) = row.iter().zip(&predicted).position(|(a, b)| a != b)
            {
                delay = Some(Delay {
                    slot: i as u8 + 1,
                    from,
                    depth: (self.ticks - from - 1).min((launch::WINDOW - 1) as u16),
                    stalls: 0,
                });
            }
            for (prediction, &sample) in predicted.iter_mut().zip(row) {
                *prediction = ax_core::Ax::<()>::predict(sample);
            }
            for _ in span {
                for &sample in row {
                    bytes.extend(sample.to_le_bytes());
                }
            }
        })?;
        Ok((bytes, delay))
    }

    fn observations(&self) -> bool {
        self.replay
            .as_ref()
            .is_some_and(|Object(r)| !r.checks.is_empty() || !r.properties.is_empty())
    }

    fn plan_bytes(
        &self,
        file: &str,
        delay: Option<Delay>,
        window: usize,
    ) -> Result<Vec<u8>, Error> {
        let declared = self.replay.as_ref().map(|Object(r)| r);
        let work = delay.map(Delay::work).unwrap_or_default();
        let plan = launch::Plan {
            version: 1,
            remote: delay.map(|d| d.slot),
            arrivals: delay.map(|d| d.arrivals(self.ticks)).unwrap_or_default(),
            prediction_window: (window != launch::WINDOW).then_some(window),
            expected_work: Some(json!(work)),
            watches: declared.map(|r| r.watches.clone()).unwrap_or_default(),
            checks: declared.map(|r| r.checks.clone()).unwrap_or_default(),
            properties: declared.map(|r| r.properties.clone()).unwrap_or_default(),
        };
        let data = serde_json::to_vec(&plan).unwrap();
        if data.len() > launch::REPLAY_PLAN_BYTES {
            return Err(Error::Stage(format!(
                "{file}: {}: replay plan is {} bytes, Console limit is {}. Reduce checks or split the scenario.",
                self.name,
                data.len(),
                launch::REPLAY_PLAN_BYTES
            )));
        }
        Ok(data)
    }
}

#[derive(Deserialize, serde::Serialize)]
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
    #[serde(default)]
    checks: Vec<(u16, Vec<i32>)>,
    #[serde(default)]
    properties: Vec<Object<launch::Property>>,
}

// Bind each run to the saved inputs that produced its cartridge.
pub struct Tests {
    suite_file: String,
    suite: Suite,
    schema: Vec<u8>,
    schema_hash: String,
    spec: (usize, String),
    plans: BTreeMap<String, Result<String, String>>,
    session_file: Option<String>,
    session: Vec<u8>,
    session_hash: String,
    build: Build,
    sources: Inputs,
    root: PathBuf,
    limit: SourceLimits,
}

pub(super) struct Specification {
    suite: Suite,
    spec: (usize, String),
    plans: BTreeMap<String, Result<String, String>>,
}

impl Specification {
    pub(super) fn saved(project: &Path) -> Result<Self, Error> {
        specification(project, DEFAULT, None, true, None, None)
    }

    pub(super) fn session(&self) -> Option<&str> {
        self.suite.session.as_deref()
    }
}

fn json_leaf(name: &str, field: &str) -> Result<(), Error> {
    launch::leaf(name).map_err(|rule| Error::Stage(format!("{field}: {rule}")))?;
    if !name.ends_with(".json") {
        return Err(Error::Stage(format!(
            "{field}: use a .json file in the project folder"
        )));
    }
    Ok(())
}

fn check_cancel(cancel: Option<&AtomicBool>) -> Result<(), Error> {
    if cancel.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
        return Err(Error::Stage("Cancelled".into()));
    }
    Ok(())
}

fn specification(
    project: &Path,
    file: &str,
    selected: Option<&str>,
    capture: bool,
    limit: Option<SourceLimits>,
    cancel: Option<&AtomicBool>,
) -> Result<Specification, Error> {
    check_cancel(cancel)?;
    let limits = limit.unwrap_or_else(|| usize::MAX.into());
    let document_bytes = limits.input_bytes.min(INPUT_BYTES);
    let suite_bytes = cartridge::export::import_memory().unwrap_or(INPUT_BYTES);
    json_leaf(file, "--suite")?;
    let data = input(project, file, suite_bytes)?;
    let Object(suite): Object<Suite> =
        serde_json::from_slice(&data).map_err(|e| Error::Stage(format!("{file}: {e}")))?;
    if let Some(name) = &suite.session {
        json_leaf(name, &format!("{file}: session"))?;
    }
    let spec = (data.len(), hash(&data));
    drop(data);
    if suite.version != 1 || suite.scenarios.is_empty() {
        return Err(Error::Stage(format!(
            "{file}: use version 1 and at least one scenario"
        )));
    }
    let mut names = BTreeSet::new();
    let mut plans = BTreeMap::new();
    for (index, Object(case)) in suite.scenarios.iter().enumerate() {
        check_cancel(cancel)?;
        let invalid = |rule: &str| Error::Stage(format!("{file}: scenarios[{index}]: {rule}"));
        launch::check_name(&case.name, false).map_err(|rule| invalid(&format!("name: {rule}")))?;
        if !names.insert(case.name.as_str()) {
            return Err(invalid(&format!("duplicate name: {}", case.name)));
        }
        if !(1..=launch::SCRIPT_TICKS).contains(&case.ticks) {
            return Err(invalid(&format!(
                "ticks must be 1–{}",
                launch::SCRIPT_TICKS
            )));
        }
        if !(1..=MAX_SLOTS).contains(&case.held.len()) {
            return Err(invalid(&format!("held must cover 1–{MAX_SLOTS} slots")));
        }
        if let Some(expect) = case.exact() {
            expect
                .result(case.held.len(), None)
                .map_err(|rule| invalid(&rule))?;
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
        if matches!(case.expect, Some(Expectation::Observed))
            && case
                .replay
                .as_ref()
                .is_none_or(|Object(r)| r.properties.is_empty())
        {
            return Err(invalid("expect 'observed' needs replay.properties"));
        }
        if case.expect.is_none() && case.replay.is_none() {
            return Err(invalid(
                "supply expect or a mid-match replay with checks or properties",
            ));
        }
        if let Some(Object(r)) = &case.replay {
            if r.checks.is_empty() && r.properties.is_empty() {
                return Err(invalid("replay needs checks or properties"));
            }
            launch::check_observations(&r.watches, &r.checks, &r.properties, case.ticks)
                .map_err(|e| Error::Stage(format!("{file}: scenarios[{index}].replay.{e}")))?;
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
        for file in case.plans(true) {
            launch::leaf(file).map_err(invalid)?;
        }
        // Workshop can select any saved case and toggle pictures after
        // opening. Pin each distinct document once, without retaining its
        // bytes or making a picture error block CPU-only play.
        if limit.is_some() || selected.is_none_or(|name| name == case.name) {
            for file in case.plans(capture || limit.is_some()) {
                check_cancel(cancel)?;
                let plan = plans.entry(file.clone()).or_insert_with(|| {
                    input(project, file, document_bytes)
                        .map(|bytes| hash(&bytes))
                        .map_err(|e| e.to_string())
                });
                if case.audio.as_ref() == Some(file)
                    && let Err(reason) = plan
                {
                    return Err(Error::Stage(reason.clone()));
                }
            }
        }
    }
    if let Some(name) = selected {
        launch::check_name(name, false)
            .map_err(|rule| Error::Stage(format!("--scenario: {rule}")))?;
        if !names.contains(name) {
            return Err(Error::Stage(format!(
                "scenario not found in {file}: {name}"
            )));
        }
    }
    Ok(Specification { suite, spec, plans })
}

fn schema(file: &str, suite: &Suite, actions: Option<&ActionSchema>) -> Result<Vec<u8>, Error> {
    let declared =
        actions.ok_or_else(|| Error::Stage("ax.toml: declare actions to run tests".into()))?;
    let declarations = declared.declarations();
    let buttons = declarations
        .iter()
        .filter(|(_, kind)| *kind == ActionKind::Button)
        .map(|(name, _)| name.as_ref());
    if !buttons.eq(suite.buttons.iter().map(String::as_str)) {
        return Err(Error::Stage(format!(
            "{file}: buttons must match ax.toml button names in declaration order"
        )));
    }
    let schema = declared.recording_json();
    if schema.len() > launch::JSON_LIMIT {
        return Err(Error::Stage(format!(
            "{file}: input schema exceeds the Console limit"
        )));
    }
    // Validate every case before any output, even with --scenario.
    for Object(case) in &suite.scenarios {
        case.rows(file, declared, |_, _| {})?;
    }
    Ok(schema)
}

pub(super) fn validate(
    project: &Path,
    spec: &Specification,
    checks: Option<&cartridge::export::DeclarationsCheck>,
    session: Option<(&str, &ax_core::game::Context)>,
) -> Result<(), Error> {
    let Specification { suite, plans, .. } = spec;
    if let Some(checks) = checks {
        schema(DEFAULT, suite, checks.actions.as_ref())?;
    }
    for Object(case) in &suite.scenarios {
        if let Some((roster, session)) = session {
            case.check_players(DEFAULT, roster, session.teams.len() as u64)?;
            if let Some(expect) = case.exact() {
                expect.validate(session, case.ticks).map_err(|reason| {
                    Error::Stage(format!("{DEFAULT}: {}: {reason}", case.name))
                })?;
            }
        }
        if let Some(file) = &case.audio {
            let bytes = plan(plans, project, INPUT_BYTES, file)?;
            launch::mix::Plan::parse(&bytes)
                .and_then(|mix| {
                    mix.validate(case.ticks, case.held.len())
                        .map_err(str::to_owned)
                })
                .map_err(|detail| Error::Stage(format!("{file}: {detail}")))?;
        }
        if let Some(file) = &case.frames {
            let bytes = plan(plans, project, INPUT_BYTES, file)?;
            media::Pictures::parse(file, bytes, case)?;
        }
    }
    Ok(())
}

pub fn open(
    project: &Path,
    file: &str,
    selected: Option<&str>,
    capture: bool,
    editor: Option<(SourceLimits, Arc<AtomicBool>)>,
) -> Result<Tests, Error> {
    let (limit, cancel) = editor.unzip();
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
    let Specification { suite, spec, plans } =
        specification(project, file, selected, capture, limit, cancel.as_deref())?;
    let (build, sources) =
        Inputs::compile_with_cancel(project, limits, cancel).map_err(Error::Build)?;
    let schema = schema(file, &suite, build.actions())?;
    let roster = session_file(project, suite.session.as_deref());
    let session = session(project, &build, limits.input_bytes, roster)?;
    Ok(Tests {
        suite_file: file.into(),
        schema_hash: hash(&schema),
        schema,
        spec,
        plans,
        session_file: roster.map(str::to_owned),
        session_hash: hash(&session),
        session,
        suite,
        build,
        sources,
        root,
        limit: limits,
    })
}

fn plan(
    plans: &BTreeMap<String, Result<String, String>>,
    root: &Path,
    cap: usize,
    file: &str,
) -> Result<Vec<u8>, Error> {
    let expected = plans
        .get(file)
        .ok_or_else(|| Error::Stage(format!("{file} missing. Reload tests.")))?
        .as_ref()
        .map_err(|reason| Error::Stage(reason.clone()))?;
    let bytes = input(root, file, cap)?;
    if &hash(&bytes) != expected {
        return Err(Error::Stage(format!("{file} changed. Reload tests.")));
    }
    Ok(bytes)
}

impl Tests {
    fn plan(&self, file: &str) -> Result<Vec<u8>, Error> {
        plan(
            &self.plans,
            &self.root,
            self.limit.input_bytes.min(INPUT_BYTES),
            file,
        )
    }

    pub fn matches_envelope(&self, report: &Value, window: usize) -> bool {
        report["version"] == 1
            && report["phase"] == "complete"
            && report["partial"] == false
            && report["identity"]["hz"] == ax_core::scheduler::TICK_HZ
            && report["identity"]["runtime"] == launch::RUNTIME
            && report["identity"]["prediction_window"] == window
            && report["identity"]["input_delay"] == launch::INPUT_DELAY
            && report["identity"]["session_file_sha256"] == self.session_hash
            && report["identity"]["schema_file_sha256"] == self.schema_hash
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.suite.scenarios.iter().map(|Object(c)| c.name.as_str())
    }

    pub fn verify_reload(&self, cancel: &AtomicBool) -> Result<(), Error> {
        self.verify(cancel)?;
        // Reload pins every case, even pictures which are optional for CPU-only runs.
        // Missing picture plans stay deferred errors until capture.
        for (file, expected) in &self.plans {
            check_cancel(Some(cancel))?;
            if expected.is_ok() {
                self.plan(file)?;
            }
        }
        Ok(())
    }

    fn verify(&self, cancel: &AtomicBool) -> Result<(), Error> {
        self.sources
            .verify_with_cancel(&self.root, self.limit, Some(cancel))
            .map_err(|e| Error::Stage(format!("{e}. Reload tests.")))?;
        let file = &self.suite_file;
        let (size, actual) =
            cartridge::export::hash_until(&self.root.join(file), file, self.spec.0, || {
                cancel.load(Ordering::Relaxed)
            })
            .map_err(Error::Stage)?;
        if size != self.spec.0 as u64 || format!("{actual:x}") != self.spec.1 {
            return Err(Error::Stage(format!("{file} changed. Reload tests.")));
        }
        let roster = session_file(&self.root, self.suite.session.as_deref());
        if roster != self.session_file.as_deref()
            || session(&self.root, &self.build, self.limit.input_bytes, roster)? != self.session
        {
            let name = self.session_file.as_deref().unwrap_or("session.json");
            return Err(Error::Stage(format!("{name} changed. Reload tests.")));
        }
        Ok(())
    }
}

type FileRecord = (PathBuf, usize, String);

#[derive(Default)]
pub struct Run {
    pub capture: bool,
    paced: bool,
    pub comparison: Option<Comparison>,
    selection: Option<String>,
    exploration: Option<Box<explore::Trial>>,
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
    file: &str,
    selected: Option<&str>,
    capture: bool,
    paced: bool,
    out: &mut impl Write,
) -> Result<(), Error> {
    let tests = open(project, file, selected, capture, None)?;
    let mut run = Run {
        capture,
        paced,
        ..Default::default()
    };
    let result = execute(&mut run, &tests, selected, Path::new(""), None, out);
    if !run.dir.as_os_str().is_empty() {
        run.finish(&tests, result.is_ok())?;
    }
    result?;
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
    pub fn verify_inputs(&self, tests: &Tests) -> Result<(), Error> {
        tests.verify(&self.cancel)?;
        let mut seen = BTreeSet::new();
        for Object(case) in &tests.suite.scenarios {
            if self.selection.as_ref().is_some_and(|n| *n != case.name) {
                continue;
            }
            for file in case.plans(self.capture) {
                self.check_cancel()?;
                if seen.insert(file) {
                    tests.plan(file)?;
                }
            }
        }
        Ok(())
    }

    fn remember(&mut self, name: impl AsRef<Path>, data: &[u8]) -> &str {
        self.files
            .push((name.as_ref().to_owned(), data.len(), hash(data)));
        &self.files.last().unwrap().2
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

    // Keep the input verdict distinct from a game failure that can be replayed.
    pub fn finish(&mut self, tests: &Tests, passed: bool) -> Result<(), Error> {
        if self.dir.as_os_str().is_empty() {
            return self.verify_inputs(tests);
        }
        let start = std::time::SystemTime::now();
        let checked = self.verify().and_then(|()| self.verify_inputs(tests));
        if checked.is_ok() {
            self.verified = Some(start);
        } else {
            self.failed = None;
        }
        let complete = checked.is_ok() && (passed || self.failed.is_some());
        if let Err(e) = self.retain(&tests.root, complete) {
            self.warn(e);
        }
        checked
    }

    fn warn(&mut self, e: io::Error) {
        let warning = format!("Could not rotate test results: {e}");
        self.summary.push_str(&format!("{warning}\n"));
        eprintln!("{warning}");
    }

    fn verify(&self) -> Result<(), Error> {
        self.verify_files(&mut [], 0)
    }

    fn check_folder(&self, name: &Path) -> Result<(), Error> {
        let parent = self.dir.join(name.parent().unwrap_or(Path::new("")));
        if parent.canonicalize().ok().as_ref() != Some(&parent) {
            return Err(Error::Stage("Test folder changed. Run tests again.".into()));
        }
        Ok(())
    }

    fn verify_files(&self, shared: &mut [StagedHash], start_case: usize) -> Result<(), Error> {
        for (i, (name, len, digest)) in self.files[..shared.len()]
            .iter()
            .chain(&self.files[start_case..])
            .enumerate()
        {
            self.check_cancel()?;
            self.check_folder(name)?;
            let path = self.dir.join(name);
            let (size, actual) = match shared.get_mut(i) {
                Some(staged) => staged.hash(&path, name.display(), *len),
                None => cartridge::export::hash_input(&path, name.display(), *len),
            }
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

    fn collect(&self, child: &mut Console, case: &Case) -> Result<(ExitStatus, Vec<u8>), Error> {
        let start = Instant::now();
        let timeout = launch::timed_run_timeout(case.ticks) + launch::COLLECT_GRACE;
        let wake = ExitWake::new(&child.child);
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
            if start.elapsed() > timeout {
                return Err(Error::Stage(format!(
                    "{}: Console timed out after {} s in {} mode",
                    case.name,
                    timeout.as_secs(),
                    if self.paced { "paced" } else { "fast" }
                )));
            }
            wake.pause(&child.child);
        }
    }

    fn check_cancel(&self) -> Result<(), Error> {
        if let Some(trial) = &self.exploration {
            trial.check_cancel()?;
        }
        check_cancel(Some(&self.cancel))
    }
}

#[test]
fn changes_between_passes() -> Result<(), Box<dyn std::error::Error>> {
    let stage = tempfile::tempdir()?;
    let mut run = Run {
        dir: stage.path().canonicalize()?,
        ..Run::default()
    };
    let path = run.dir.join("game.axrom");
    fs::write(&path, b"good")?;
    run.remember("game.axrom", b"good");
    let mut shared = [StagedHash::default()];
    run.verify_files(&mut shared, 1)?;
    let modified = path.metadata()?.modified()?;
    // A different payload with the same size, identity and mtime must
    // still invalidate the next pass, completion and replay.
    {
        let mut file = fs::OpenOptions::new().write(true).open(&path)?;
        file.write_all(b"edit")?;
        file.set_modified(modified)?;
    }
    for result in [run.verify_files(&mut shared, 1), run.verify()] {
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("game.axrom changed")
        );
    }
    fs::write(path, b"good")?;
    run.verify_files(&mut shared, 1)?;
    run.verify()?;
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Case,
    Replay,
    Straight,
    Correction,
}

impl Pass {
    fn name(self) -> &'static str {
        match self {
            Self::Case => "case",
            Self::Replay => "replay",
            Self::Straight => "straight",
            Self::Correction => "corrected",
        }
    }
}

// Read only the observation rows, and only on a disagreement between two
// otherwise valid recordings. Console owns playback and the AXR format.
fn watch_difference(original: &[u8], other: &[u8], replay: &Replay) -> Option<String> {
    #[derive(Deserialize)]
    struct Observations {
        rows: Vec<Vec<i32>>,
    }
    let rows = |data: &[u8]| {
        let end = data
            .iter()
            .take(launch::RECORDING_HEADER + 1)
            .position(|&b| b == b'\n')?;
        serde_json::from_slice::<Observations>(&data[..end]).ok()
    };
    for (i, (a, b)) in rows(original)?
        .rows
        .iter()
        .zip(&rows(other)?.rows)
        .enumerate()
    {
        if let Some(j) = a.iter().zip(b).position(|(x, y)| x != y) {
            let (name, index) = replay.watches.get(j)?;
            let name = launch::watch_label(name, *index);
            let at = i
                .checked_sub(1)
                .map_or_else(|| "initial".into(), |t| format!("tick {t}"));
            return Some(format!("{at}: {name} was {} vs {}", a[j], b[j]));
        }
    }
    None
}

// Each group can independently choose shared or split. The detailed costs
// cover the last display, so validate the complete roster before reporting it.
fn first_screen(limits: &Value, slots: usize) -> Option<(usize, usize)> {
    let groups = limits["draw_groups"].as_array()?;
    let costs = limits["draw_breakdown"].as_array()?;
    if limits["draw_tick"] != 0
        || groups.len() != slots.div_ceil(launch::GAMEPADS)
        || groups.last()?["views"] != costs.len()
        || costs.iter().any(|v| v["complete"] != true)
    {
        return None;
    }
    let mut total = 0;
    for (index, group) in groups.iter().enumerate() {
        let start = index * launch::GAMEPADS;
        let end = (start + launch::GAMEPADS).min(slots);
        let views = usize::try_from(group["views"].as_u64()?).ok()?;
        if group["slots"] != json!((start + 1..=end).collect::<Vec<_>>())
            || (views != 1 && views != end - start)
        {
            return None;
        }
        total += views;
    }
    Some((total, groups.len()))
}

// Console messages appear in the terminal and Workshop's bounded summary.
fn report_line(text: &str) -> bool {
    text.len() <= 3072 && text.bytes().all(|b| b == b' ' || b.is_ascii_graphic())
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
    let file = &tests.suite_file;
    let roster = tests.session_file.as_deref().unwrap_or("preview");
    // Replay follows the failing case, even when another case requested pictures.
    if run.capture
        && replay.is_none()
        && !suite.scenarios.iter().any(|Object(case)| {
            case.frames.is_some() && selected.is_none_or(|name| name == case.name)
        })
    {
        return Err(Error::Stage(format!(
            "Capture unsupported. Select a scenario with frames in {file} or turn capture off."
        )));
    }
    if let Err(error) = cartridge::check_packaged_size(tests.build.bytes()) {
        // Workshop displays the summary. The CLI gets the same ledger as export.
        tests
            .build
            .report()
            .write_summary(&mut run.summary)
            .expect("writing to a String cannot fail");
        writeln!(out, "{}", tests.build).map_err(|e| Error::Output("size report".into(), e))?;
        return Err(Error::Publish(error.to_string()));
    }
    let schema = &tests.schema;
    let path = executable()?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let binary =
        fs::File::open(&path).map_err(|e| Error::Stage(format!("cannot open {name}: {e}")))?;
    let digest =
        launch::file_hash(binary).map_err(|e| Error::Stage(format!("cannot hash {name}: {e}")))?;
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
    tests
        .build
        .publish(&dir.join("game.axrom"))
        .map_err(Error::Publish)?;
    let rom = run.remember("game.axrom", tests.build.bytes()).to_owned();
    run.files.push((
        "session.json".into(),
        tests.session.len(),
        tests.session_hash.clone(),
    ));
    let write = |name: &str, bytes: &[u8]| examples::write(&dir, name, bytes).map_err(Error::Stage);
    write("schema.json", schema)?;
    run.files.push((
        "schema.json".into(),
        schema.len(),
        tests.schema_hash.clone(),
    ));
    // Only this shared prefix can reuse hashes between Console launches.
    // Inputs, artifacts and reports for the current case are always read.
    let mut shared = vec![StagedHash::default(); run.files.len()];

    writeln!(out, "Test folder: {folder}").map_err(|e| Error::Output(folder.clone(), e))?;
    let identity = format!("Suite {file:?}, session {roster:?}, ROM {rom}\n");
    write!(out, "{identity}").map_err(|e| Error::Output(folder.clone(), e))?;
    run.summary.push_str(&identity);
    // Leave room for the test results in Workshop's summary. The full
    // material list is available from Assets and the export report.
    if let Some(warning) = tests.build.report().warnings().next() {
        writeln!(out, "warning {warning}").map_err(|e| Error::Output(folder.clone(), e))?;
        run.summary.push_str(&format!("warning {warning}\n"));
    }

    // Keep only the fields used by the runner. The staged session, including
    // any starting saves, goes through Console admission for each case.
    let session = serde_json::from_slice::<Object<launch::Session>>(&tests.session)
        .ok()
        .map(|Object(s)| (s.seed, u64::from(s.player_count), s.teams));
    let mut warned_shader = false;
    for (index, Object(case)) in suite.scenarios.iter().enumerate() {
        let output = |e| Error::Output(case.name.clone(), e);
        if selected.is_some_and(|s| s != case.name) {
            continue;
        }
        let scenario = format!("Scenario {:?}, {} ticks\n", case.name, case.ticks);
        write!(out, "{scenario}").map_err(output)?;
        run.summary.push_str(&scenario);
        if let Some((_, slots, _)) = &session {
            case.check_players(file, roster, *slots)?;
        }
        let start_case = run.files.len();
        let window = case.window();
        run.check_cancel()?;
        let (data, automatic) = case.expand(file, tests.build.actions().unwrap())?;
        let bytes = &data;
        // A staged null still asserts an unfinished match. Only an explicit
        // "observed" result lets the properties decide success without an
        // exact finish tick. The recording and comparison retain the outcome.
        let observe = matches!(case.expect, Some(Expectation::Observed));
        let teams = session.as_ref().map(|(_, _, teams)| teams.as_slice());
        let result = json!(
            case.exact()
                .map(|e| e.result(case.held.len(), teams))
                .transpose()
                .map_err(|rule| Error::Stage(format!("{file}: {}: {rule}", case.name)))?
        );
        let inputs = format!("inputs-{index}.bin");
        let expect = format!("expect-{index}.json");

        write(&inputs, bytes)?;
        let inputs_hash = run.remember(&inputs, bytes).to_owned();
        let expected = if observe {
            None
        } else {
            let data = serde_json::to_vec(&case.exact()).unwrap();
            write(&expect, &data)?;
            Some(run.remember(&expect, &data).to_owned())
        };
        let audio = format!("audio-{index}.toml");
        let mix = case
            .audio
            .as_deref()
            .map(|file| tests.plan(file))
            .transpose()?;
        if let Some(plan) = &mix {
            write(&audio, plan)?;
            run.remember(&audio, plan);
        }
        let frames = format!("frames-{index}.json");
        let pictures = case
            .frames
            .as_deref()
            .filter(|_| run.capture)
            .map(|file| {
                media::Pictures::parse(file, tests.plan(file)?, case)
                    .map_err(|e| Error::Stage(format!("{}: {e}", case.name)))
            })
            .transpose()?;
        if let Some(p) = &pictures {
            write(&frames, &p.bytes)?;
            run.remember(&frames, &p.bytes);
        }
        let ticks = case.ticks.to_string();
        let mut base = vec![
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
        ];
        if expected.is_some() {
            base.extend(["--expect", &expect]);
        }
        let declared = case.replay.as_ref().map(|Object(r)| r);
        let authored = declared.and_then(|r| {
            r.remote.map(|slot| Delay {
                slot,
                from: r.from,
                depth: r.depth,
                stalls: r.stalls,
            })
        });
        // A developer's delayed recording already exercises correction.
        // Keep their original case and detached replay intact. Only add
        // the missing comparison, using the same recording inputs.
        let comparison = if authored.is_some() {
            Some(Pass::Straight)
        } else if automatic.is_some() {
            Some(Pass::Correction)
        } else if declared.is_some() && pictures.is_some() {
            Some(Pass::Straight)
        } else {
            None
        };
        let mut first = replay.and_then(|r| r.recorded.clone());
        let recording = format!("case-{index}.axr");
        let passes = if let (Some(original), Some(previous)) = (&first, replay) {
            let data = input(&previous.dir, &recording, launch::RECORDING_BYTES)?;
            let item = match original["artifacts"].as_array().map(Vec::as_slice) {
                Some([item]) if mix.is_none() => item,
                Some([cues, wave, item])
                    if mix.is_some() && cues["role"] == "cues" && wave["role"] == "audio" =>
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
            [Some(Pass::Replay), None, None]
        } else {
            [Some(Pass::Case), declared.map(|_| Pass::Replay), comparison]
        };
        let mut checked_views = None;
        for pass in passes.into_iter().flatten() {
            let receipt = format!("{}-{index}", pass.name());
            let plan_file = format!("{receipt}.json");
            let mut args = base.clone();
            let mut schedule = None;
            let delay = match pass {
                Pass::Case | Pass::Replay => authored,
                Pass::Correction => automatic,
                Pass::Straight => None,
            };
            let work = delay.map(Delay::work).unwrap_or_default();
            let record = pass != Pass::Replay && (declared.is_some() || delay.is_some());
            if pass == Pass::Replay {
                args = vec!["run", "game.axrom", "--replay", &recording];
            } else if record {
                let data = case.plan_bytes(file, delay, window)?;
                write(&plan_file, &data)?;
                schedule = Some(run.remember(&plan_file, &data).to_owned());
                args.extend(["--record", &plan_file]);
            }
            // Compare corrected and straight pictures. Replaying the trace
            // here needs no third set of images.
            let media = pictures.as_ref().filter(|_| pass != Pass::Replay);
            let media_start = args.len();
            let check_draw = pass == Pass::Case && media.is_none();
            if media.is_some() {
                args.extend(["--frames", &frames]);
            } else if check_draw {
                args.push("--check-draw");
            }
            if mix.is_some() {
                args.extend(["--audio", &audio]);
            }
            if run.paced {
                args.push("--paced");
            }
            let command = format!("ax-console {} --out rerun-{receipt}", args.join(" "));
            writeln!(out, "{}: {command}", case.name).map_err(output)?;
            let stderr = if let Some(trial) = &mut run.exploration {
                trial.commands.push(command);
                Stdio::null()
            } else {
                Stdio::inherit()
            };
            run.check_cancel()?;
            // Recheck shared inputs and this case before Console opens them.
            run.verify_files(&mut shared, start_case)?;
            run.check_cancel()?;
            let stage = dir.join(&receipt);
            if stage
                .try_exists()
                .map_err(|e| Error::Stage(e.to_string()))?
            {
                return Err(Error::Stage(format!("{receipt} already exists")));
            }
            let mut child = spawn(&dir, &args, &receipt, stderr)?;
            run.receipts.push(stage);
            let response = run.collect(&mut child, case);
            // Reap Console before inspecting the fresh output it was writing.
            let report_path = child.receipt.clone();
            drop(child);
            let remember = |run: &mut Run, items: Option<&[Value]>| {
                media::remember_outputs(run, &receipt, items, mix.is_some(), media, record);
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
            let failure = |run: &mut Run, difference: &Value| {
                if let Some(trial) = &mut run.exploration {
                    trial.record(&receipt, &report, difference);
                }
            };
            let mut artifacts = report["artifacts"]
                .as_array()
                .cloned()
                .ok_or_else(invalid)?;
            let completed = matches!(status.code(), Some(0 | 1));
            remember(run, Some(&artifacts));
            if let Some(plan) = &mix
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
                && id["inputs_sha256"] == inputs_hash
                && match &expected {
                    Some(digest) => id["expect_sha256"] == *digest,
                    None => id.get("expect_sha256").is_none(),
                }
                && session
                    .as_ref()
                    .is_some_and(|(seed, _, _)| id["seed"] == *seed)
                && case.exact().is_none_or(|e| id["seed"] == e.seed)
                && id["slots"] == case.held.len()
                && id["neutral"] == false
                && id["paced"] == run.paced
                && id["format"]["sample_bytes"] == Sample::BYTE_LEN
                && id["format"]["manifest"] == tests.build.manifest_version()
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
            if check_draw && completed {
                checked_views = first_screen(&report["limits"], case.held.len());
                complete &= checked_views.is_some();
            }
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
                && report.get("result").is_some_and(|actual| {
                    if observe {
                        first
                            .as_ref()
                            .is_none_or(|r| r.get("result") == Some(actual))
                    } else {
                        actual == &result
                    }
                });
            if declared.is_some() {
                complete &= report["trace_sha256"]
                    .as_str()
                    .is_some_and(|s| s.len() == 64);
            }
            if let Some(original) = &first {
                let mut wanted = original["identity"].clone();
                if pass != Pass::Replay {
                    wanted["roster"] = delay.map_or(json!("local"), |d| json!({"remote": d.slot}));
                    wanted["schedule_sha256"] = json!(schedule);
                }
                complete &= launch::compare_identity(&wanted, id).is_ok();
                if complete && status.success() {
                    if pass == Pass::Replay && original["trace_sha256"] != report["trace_sha256"] {
                        failure(run, &json!("confirmed trace"));
                        complete = false;
                    } else if observe && original["result"] != report["result"] {
                        failure(
                            run,
                            &json!({"expected":original["result"],"actual":report["result"]}),
                        );
                    }
                }
            } else {
                let roster = delay.map_or(json!("local"), |d| json!({"remote": d.slot}));
                complete &= id["schedule_sha256"] == json!(schedule) && id["roster"] == roster;
                if record || comparison.is_some() {
                    first = Some(report.clone());
                }
            }
            if completed {
                if complete && report["confirmed_inputs_sha256"] != id["inputs_sha256"] {
                    failure(run, &json!("confirmed inputs"));
                    return Err(Error::Stage(format!(
                        "{}: {receipt} confirmed inputs differ from {inputs}",
                        case.name
                    )));
                }
                if record {
                    let data = input(&dir, format!("{receipt}/run.axr"), launch::RECORDING_BYTES)?;
                    if Value::Array(artifacts)
                        != json!([{"role":"recording","path":"run.axr","bytes":data.len(),"sha256":hash(&data),"complete":true}])
                    {
                        return Err(Error::Stage("Invalid Console recording".into()));
                    }
                    if complete
                        && status.success()
                        && pass != Pass::Case
                        && let (Some(original), Some(plan)) = (&first, declared)
                        && original["trace_sha256"] != report["trace_sha256"]
                    {
                        let baseline = input(&dir, &recording, launch::RECORDING_BYTES)?;
                        let mismatch =
                            watch_difference(&baseline, &data, plan).ok_or_else(invalid)?;
                        failure(run, &json!(mismatch));
                        return Err(Error::Stage(format!(
                            "{} failed: {mismatch} (case-{index} vs {receipt})",
                            case.name
                        )));
                    }
                    if pass == Pass::Case {
                        write(&recording, &data)?;
                        run.remember(&recording, &data);
                        let mut command =
                            vec!["ax-console", "run", "game.axrom", "--replay", &recording];
                        command.extend_from_slice(&args[media_start..]);
                        let reproduce =
                            format!("Reproduce: {} --out reproduce-{index}", command.join(" "));
                        writeln!(out, "{reproduce}").map_err(output)?;
                        if !passed {
                            run.summary.insert_str(0, &format!("{reproduce}\n"));
                        }
                    }
                } else {
                    complete &= artifacts.is_empty();
                }
            }
            if completed && (!complete || status.success() && !passed) {
                return Err(invalid());
            }
            if completed
                && !warned_shader
                && let Some(detail) = media.and_then(|p| p.shader_warning(&report))
            {
                let warning = format!("warning {} {detail}\n", case.name);
                write!(out, "{warning}").map_err(output)?;
                run.summary.insert_str(0, &warning);
                warned_shader = true;
            }
            if !passed {
                let mismatch = status.code() == Some(1)
                    && report["exit"] == 1
                    && report["status"] == "mismatch"
                    && report["failed_tick"].is_i64()
                    && report["first_difference"]["tick"] == report["failed_tick"];
                if mismatch
                    || status.code() == Some(4)
                        && report["exit"] == 4
                        && report["status"] == "guest_fault"
                        && report["partial"] == true
                        && report["version"] == 1
                        && id["rom_sha256"] == rom
                        && id["player_sha256"] == console
                        && id["session_file_sha256"] == tests.session_hash
                        && id["schema_file_sha256"] == tests.schema_hash
                        && id["inputs_sha256"] == inputs_hash
                {
                    failure(run, &report["first_difference"]);
                }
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
                    && ((report["reason"] == "audio_memory" && mix.is_some())
                        || (report["reason"] == "gpu_wait" && media.is_some()));
                if (replay_error || capture_error)
                    && let Some(message) = report["detail"].as_str()
                    && report_line(message)
                {
                    diagnostic.push_str(&format!("\n{message}"));
                }
                if let Some(message) =
                    game_diagnostic(&report, status, &rom, tests.build.source_map())
                {
                    diagnostic.insert_str(0, &format!("{message}\n"));
                }
                if let Some(pictures) = media {
                    diagnostic.push_str(&format!(" [{}]", pictures.request.profile));
                }
                if report["reason"] == "watchdog" {
                    diagnostic.push_str(if run.paced {
                        " [paced mode]"
                    } else {
                        " [fast mode]"
                    });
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
                if let Some(trial) = &mut run.exploration {
                    trial.message =
                        diagnostic.replace(&format!("{folder}{}", std::path::MAIN_SEPARATOR), "");
                }
                run.summary.insert_str(0, &format!("{diagnostic}\n"));
                if mismatch {
                    run.console = console;
                    run.failed = Some(case.name.clone());
                    if report["first_difference"]["view"].is_null() {
                        // A passing picture from an earlier case cannot explain this failure.
                        run.comparison = None;
                    }
                    if matches!(pass, Pass::Case | Pass::Replay)
                        && declared.is_some()
                        && pictures.is_none()
                    {
                        run.recorded = first;
                    }
                }
                return Err(Error::Stage("project test failed".into()));
            }
        }
        if let Some(trial) = &mut run.exploration {
            trial.corrected = comparison == Some(Pass::Correction);
        }
        let rollback = if matches!(passes[0], Some(Pass::Replay)) {
            "detached replay only".to_owned()
        } else if let Some(d) = authored.or(automatic) {
            format!(
                "rollback verified: slot {} at tick {}, {} {} repeated. Matched {}.",
                d.slot,
                d.from,
                d.depth,
                if d.depth == 1 { "update" } else { "updates" },
                if declared.is_some() {
                    "confirmed inputs, watched values and result"
                } else {
                    "confirmed inputs and result"
                }
            )
        } else if case.held.len() == 1 {
            "rollback not exercised: single-player case".into()
        } else {
            "rollback not exercised: no differing predicted input before the last tick".into()
        };
        writeln!(out, "{}: {rollback}", case.name).map_err(output)?;
        run.summary
            .push_str(&format!("{} passed\n{rollback}\n", case.name));
        let summary = if let Some((count, groups)) = checked_views {
            let unit = if count == 1 { "view" } else { "views" };
            let across = if groups > 1 {
                format!(" across {groups} groups")
            } else {
                String::new()
            };
            let hint = if case.frames.is_some() {
                "\nFrame plan skipped. Use --capture or turn on Frames in Workshop."
            } else {
                ""
            };
            format!("Checked draw tick 0 after confirmation for {count} {unit}{across}.{hint}")
        } else if let Some(pictures) = &pictures
            && !matches!(passes[0], Some(Pass::Replay))
        {
            let frames = &pictures.request.frames;
            let checked = frames.iter().filter(|p| !p.0.pixels.is_empty()).count();
            let count = frames.len();
            let unit = if count == 1 { "frame" } else { "frames" };
            format!(
                "Captured {count} {unit} for {} ({checked} with reference pixels).",
                case.name
            )
        } else {
            continue;
        };
        writeln!(out, "{summary}").map_err(output)?;
        run.summary.push_str(&summary);
        run.summary.push('\n');
    }
    Ok(())
}

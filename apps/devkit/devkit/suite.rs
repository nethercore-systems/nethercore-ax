//! Stage data only. The matching Console admits inputs and judges the result.
use super::*;
use ax_core::cartridge::export::document::Inputs;
use ax_core::{Sample, input::MAX_SLOTS};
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

// Derived structs also accept positional sequences. Ask Serde for a map
// without collecting it into a Value, which would discard duplicate keys.
struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Named<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Named<T> {
            type Value = Object<T>;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a JSON object with named fields")
            }

            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                map: M,
            ) -> Result<Self::Value, M::Error> {
                T::deserialize(serde::de::value::MapAccessDeserializer::new(map)).map(Object)
            }
        }
        d.deserialize_map(Named(std::marker::PhantomData))
    }
}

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
    replay: Option<Object<Correction>>,
    expect: Object<launch::Expect>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Correction {
    remote: u8,
    from: u16,
    depth: u16,
    stalls: u16,
    watches: Vec<(String, Option<u8>)>,
    checks: Vec<(u16, Vec<i32>)>,
}

fn hash(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

// Keep the editor's selection bound to the exact saved inputs it describes.
pub struct Tests {
    suite: Suite,
    schema: Vec<u8>,
    spec: Vec<u8>,
    session: Vec<u8>,
    build: Build,
    sources: Option<Inputs>,
    root: PathBuf,
    limit: usize,
}

pub fn open(project: &Path, selected: Option<&str>, limit: Option<usize>) -> Result<Tests, Error> {
    let data = input(project, "tests.json", launch::JSON_LIMIT)?;
    let Object(suite): Object<Suite> =
        serde_json::from_slice(&data).map_err(|e| Error::Stage(format!("tests.json: {e}")))?;
    let mut names = BTreeSet::new();
    let mut total = 0;
    for (index, Object(case)) in suite.scenarios.iter().enumerate() {
        let invalid = |rule: &str| Error::Stage(format!("tests.json: scenarios[{index}]: {rule}"));
        launch::identifier(&case.name).map_err(|rule| invalid(&format!("name: {rule}")))?;
        if !names.insert(case.name.as_str()) {
            return Err(invalid(&format!("duplicate name: {}", case.name)));
        }
        if !(1..=launch::MAX_TICKS).contains(&case.ticks) {
            return Err(invalid(&format!("ticks must be 1–{}", launch::MAX_TICKS)));
        }
        if !(1..=MAX_SLOTS).contains(&case.held.len())
            || case.held.len() != case.expect.0.scores.len()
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
        if case.replay.as_ref().is_some_and(|Object(r)| {
            r.depth == 0 || r.checks.is_empty() || r.from.saturating_add(r.depth) >= case.ticks
        }) {
            return Err(invalid(
                "replay needs checks, positive depth and from + depth below ticks",
            ));
        }
        total += usize::from(case.ticks) * case.held.len() * Sample::BYTE_LEN;
    }
    // Bound child launches and total expanded scripts, not the size of a game.
    if suite.version != 1 || !(1..=32).contains(&names.len()) || total > 8 << 20 {
        return Err(Error::Stage(
            "tests.json: use version 1, 1–32 scenarios and at most 8 MiB of inputs".into(),
        ));
    }
    if let Some(name) = selected {
        launch::identifier(name).map_err(|rule| Error::Stage(format!("--scenario: {rule}")))?;
        if !names.contains(name) {
            return Err(Error::Stage(format!(
                "scenario not found in tests.json: {name}"
            )));
        }
    }
    let actions: Vec<_> = suite
        .buttons
        .iter()
        .map(|name| json!({"kind":"button","name":name}))
        .collect();
    let schema = serde_json::to_vec(&json!({"version":1,"actions":actions})).unwrap();
    if schema.len() > launch::JSON_LIMIT {
        return Err(Error::Stage(
            "tests.json: input schema exceeds the Console limit".into(),
        ));
    }
    let (build, sources) = if let Some(limit) = limit {
        let (build, inputs) = Inputs::compile(project, limit).map_err(Error::Build)?;
        (build, Some(inputs))
    } else {
        (build(project).map_err(Error::Build)?, None)
    };
    Ok(Tests {
        suite,
        schema,
        spec: data,
        session: input(project, "session.json", launch::JSON_LIMIT)?,
        build,
        sources,
        root: project.into(),
        limit: limit.unwrap_or(usize::MAX),
    })
}

impl Tests {
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.suite.scenarios.iter().map(|Object(c)| c.name.as_str())
    }

    pub fn verify(&self) -> Result<(), Error> {
        if let Some(inputs) = &self.sources {
            inputs
                .verify(&self.root, self.limit)
                .map_err(|e| Error::Stage(format!("{e}. Reload tests.")))?;
            for (name, expected) in [("tests.json", &self.spec), ("session.json", &self.session)] {
                if input(&self.root, name, launch::JSON_LIMIT)? != *expected {
                    return Err(Error::Stage(format!("{name} changed. Reload tests.")));
                }
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Run {
    pub cancel: Arc<AtomicBool>,
    pub summary: String,
    pub failed: Option<String>,
    dir: PathBuf,
    files: Vec<(PathBuf, usize, String)>,
    recorded: Option<Value>,
    console: String,
}

pub fn run(project: &Path, selected: Option<&str>, out: &mut impl Write) -> Result<(), Error> {
    let tests = open(project, selected, None)?;
    let mut run = Run::default();
    execute(&mut run, &tests, selected, Path::new(""), None, out)?;
    run.verify()
}

impl Run {
    fn remember(&mut self, name: impl AsRef<Path>, data: &[u8]) {
        self.files
            .push((name.as_ref().to_owned(), data.len(), hash(data)));
    }

    pub fn verify(&self) -> Result<(), Error> {
        self.verify_files(0..0)
    }

    fn verify_files(&self, skip: std::ops::Range<usize>) -> Result<(), Error> {
        if !self.files.is_empty() && self.dir.canonicalize().ok().as_ref() != Some(&self.dir) {
            return Err(Error::Stage("Test folder changed. Run tests again.".into()));
        }
        for (i, (name, len, digest)) in self.files.iter().enumerate() {
            if skip.contains(&i) {
                continue;
            }
            self.check_cancel()?;
            let bytes = cartridge::export::read_input(&self.dir.join(name), name.display(), *len)
                .map_err(Error::Stage)?;
            if bytes.len() != *len || hash(&bytes) != *digest {
                return Err(Error::Stage(format!(
                    "{} changed. Run tests again.",
                    name.display()
                )));
            }
        }
        Ok(())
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
    tests.verify()?;
    run.check_cancel()?;
    let suite = &tests.suite;
    let schema = &tests.schema;
    let path = executable()?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let file =
        fs::File::open(&path).map_err(|e| Error::Stage(format!("cannot open {name}: {e}")))?;
    let mut exe = Hashed(file, Sha256::new());
    io::copy(&mut exe, &mut io::sink())
        .map_err(|e| Error::Stage(format!("cannot hash {name}: {e}")))?;
    let console = format!("{:x}", exe.1.finalize());
    let mut nonce = [0; 8];
    getrandom::getrandom(&mut nonce)
        .map_err(|e| Error::Stage(format!("cannot name test folder: {e}")))?;
    let folder = format!("ax-test-{:016x}", u64::from_le_bytes(nonce));
    let dir = base_dir.join(&folder);
    if let Some(previous) = replay {
        if previous.console != console || previous.failed.as_deref() != selected {
            return Err(Error::Stage(
                "Console or selection changed. Run tests again.".into(),
            ));
        }
        previous.verify()?;
    }
    run.check_cancel()?;
    Job::stage_session(&dir, &tests.session)?;
    run.dir = dir
        .canonicalize()
        .map_err(|e| Error::Stage(format!("Cannot locate test folder: {e}")))?;
    run.summary = format!("Folder: {folder}\n");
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
    let session = hash(&tests.session);
    writeln!(out, "Test folder: {folder}").map_err(|e| Error::Output(folder.clone(), e))?;

    for (index, Object(case)) in suite.scenarios.iter().enumerate() {
        let output = |e| Error::Output(case.name.clone(), e);
        let Object(expectation) = &case.expect;
        if selected.is_some_and(|s| s != case.name) {
            continue;
        }
        let start_case = run.files.len();
        let mut bytes = Vec::new();
        let mut previous = vec![0; case.held.len()];
        let mut held = &case.held;
        let mut changes = case.changes.iter().peekable();
        for tick in 0..case.ticks {
            if let Some((_, row)) = changes.next_if(|(at, _)| *at == tick) {
                held = row;
            }
            for (&mask, last) in held.iter().zip(&mut previous) {
                let mut sample = Sample::default();
                sample.buttons.held = mask;
                sample.buttons.pressed = mask & !*last;
                sample.buttons.released = *last & !mask;
                *last = mask;
                bytes.extend(sample.to_le_bytes());
            }
        }
        let expected = serde_json::to_vec(expectation).unwrap();
        let inputs = format!("inputs-{index}.bin");
        let expect = format!("expect-{index}.json");

        write(&inputs, &bytes)?;
        write(&expect, &expected)?;
        run.remember(&inputs, &bytes);
        run.remember(&expect, &expected);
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
            let data = input(&previous.dir, &recording, 8 << 20)?;
            if original["artifacts"][0]["sha256"] != hash(&data) {
                return Err(Error::Stage("Recording changed. Run tests again.".into()));
            }
            write(&recording, &data)?;
            run.remember(&recording, &data);
            1..2
        } else if case.replay.is_some() {
            0..3
        } else {
            0..1
        };
        for pass in passes {
            let stage = ["case", "replay", "straight"][pass];
            let receipt = format!("{stage}-{index}");
            let plan_file = format!("{receipt}.json");
            let mut args = base.to_vec();
            let mut schedule = None;
            let late = pass != 2;
            let work = match &case.replay {
                Some(Object(r)) if late => ax_core::game::Work {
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
                let remote = (pass == 0).then_some(r.remote);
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
                    expected_work: Some(json!(work)),
                    watches: r.watches.clone(),
                    checks: r.checks.clone(),
                };
                let data = serde_json::to_vec(&plan).unwrap();
                write(&plan_file, &data)?;
                run.remember(&plan_file, &data);
                schedule = Some(hash(&data));
                args.extend(["--record", &plan_file]);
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
            let mut child = spawn(&dir, &args, &receipt)?;
            let start = Instant::now();
            let status = loop {
                run.check_cancel()?;
                if let Some(status) = child.try_wait()? {
                    break status;
                }
                if start.elapsed() > Duration::from_secs(75) {
                    return Err(Error::Stage(format!("{}: Console timed out", case.name)));
                }
                std::thread::sleep(Duration::from_millis(10));
            };
            let data = input(&dir, &child.receipt, launch::REPORT_LIMIT)?;
            run.remember(&child.receipt, &data);
            let report: Value = serde_json::from_slice(&data).map_err(|_| {
                Error::Stage(format!(
                    "invalid Console receipt: {}",
                    Path::new(&folder).join(&child.receipt).display()
                ))
            })?;
            let id = &report["identity"];
            let mut complete = report["version"] == 1
                && report["phase"] == "complete"
                && report["partial"] == false
                && report["initialized"] == true
                && report["requested"] == case.ticks
                && report["forward"] == case.ticks
                && report["last_confirmed"] == case.ticks - 1
                && id["rom_sha256"] == rom
                && id["player_sha256"] == console
                && id["inputs_sha256"] == hash(&bytes)
                && id["expect_sha256"] == hash(&expected)
                && id["seed"] == expectation.seed
                && id["slots"] == case.held.len()
                && id["neutral"] == false
                && id["paced"] == false
                && id["format"]["sample_bytes"] == Sample::BYTE_LEN
                && id["format"]["contract"].is_u64()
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
                && report["result"] == json!(expectation.result());
            if let Some(Object(r)) = &case.replay {
                complete &= report["trace_sha256"]
                    .as_str()
                    .is_some_and(|s| s.len() == 64)
                    && id["session_file_sha256"] == session
                    && id["schema_file_sha256"] == hash(schema);
                if let Some(original) = &first {
                    let mut wanted = original["identity"].clone();
                    if !late {
                        wanted["roster"] = json!("local");
                        wanted["schedule_sha256"] = json!(schedule);
                    }
                    complete &= launch::compare_identity(&wanted, id).is_ok()
                        && original["trace_sha256"] == report["trace_sha256"];
                } else {
                    complete &= id["schedule_sha256"] == json!(schedule)
                        && id["roster"] == json!({"remote":r.remote});
                    first = Some(report.clone());
                }
                if pass != 1 && matches!(status.code(), Some(0 | 1)) {
                    let data = input(&dir, format!("{receipt}/run.axr"), 8 << 20)?;
                    run.remember(format!("{receipt}/run.axr"), &data);
                    if report["artifacts"]
                        != json!([{"role":"recording","path":"run.axr","bytes":data.len(),"sha256":hash(&data),"complete":true}])
                    {
                        return Err(Error::Stage("Invalid Console recording".into()));
                    }
                    if pass == 0 {
                        write(&recording, &data)?;
                        run.remember(&recording, &data);
                        writeln!(out, "Reproduce: ax-console run game.axrom --replay {recording} --out reproduce-{index}").map_err(output)?;
                    }
                } else {
                    complete &= report["artifacts"] == json!([]);
                }
            } else {
                complete &= id["roster"] == "local" && report["artifacts"] == json!([]);
            }
            if !complete || !passed {
                let at = report["failed_tick"].as_i64().map_or_else(
                    || report["phase"].as_str().unwrap_or("receipt").to_owned(),
                    |tick| format!("tick {tick}"),
                );
                let diagnostic = format!(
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
                    Path::new(&folder).join(&child.receipt).display()
                );
                writeln!(out, "{diagnostic}").map_err(output)?;
                run.summary.insert_str(0, &format!("{diagnostic}\n"));
                if status.code() == Some(1)
                    && report["exit"] == 1
                    && report["status"] == "mismatch"
                    && complete
                    && report["failed_tick"].is_u64()
                    && report["first_difference"]["tick"] == report["failed_tick"]
                {
                    run.console = console;
                    run.failed = Some(case.name.clone());
                    if pass != 2 {
                        run.recorded = first;
                    }
                }
                return Err(Error::Stage("project test failed".into()));
            }
        }
        run.summary.push_str(&format!("{} passed\n", case.name));
        writeln!(
            out,
            "{} passed: {}",
            case.name,
            Path::new(&folder)
                .join(format!("case-{index}/report.json"))
                .display()
        )
        .map_err(output)?;
    }
    Ok(())
}

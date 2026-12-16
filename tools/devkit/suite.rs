//! Stage data only. The matching Console admits inputs and judges the result.
use super::*;
use ax_bench::{Sample, input::MAX_SLOTS};
use serde::Deserialize;
use serde_json::{Value, json};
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

pub fn run(project: &Path, selected: Option<&str>, out: &mut impl Write) -> Result<(), Error> {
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
    let path = executable()?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let file =
        fs::File::open(&path).map_err(|e| Error::Stage(format!("cannot open {name}: {e}")))?;
    let mut exe = Hashed(file, Sha256::new());
    io::copy(&mut exe, &mut io::sink())
        .map_err(|e| Error::Stage(format!("cannot hash {name}: {e}")))?;
    let player = format!("{:x}", exe.1.finalize());
    let mut nonce = [0; 8];
    getrandom::getrandom(&mut nonce)
        .map_err(|e| Error::Stage(format!("cannot name test folder: {e}")))?;
    let dir = PathBuf::from(format!("ax-test-{:016x}", u64::from_le_bytes(nonce)));
    let job = Job::project(project, &dir, false, usize::MAX)?;
    let rom = hash(job.candidate.bytes());
    job.candidate.publish(&job.output).map_err(Error::Publish)?;
    let write = |name: &str, bytes: &[u8]| examples::write(&dir, name, bytes).map_err(Error::Stage);
    write("schema.json", &schema)?;
    let session = hash(&input(&dir, "session.json", launch::JSON_LIMIT)?);
    writeln!(out, "Test folder: {}", dir.display())
        .map_err(|e| Error::Output(dir.display().to_string(), e))?;

    for (index, Object(case)) in suite.scenarios.iter().enumerate() {
        let output = |e| Error::Output(case.name.clone(), e);
        let Object(expectation) = &case.expect;
        if selected.is_some_and(|s| s != case.name) {
            continue;
        }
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
        let mut first = None::<Value>;
        let recording = format!("case-{index}.axr");
        for pass in 0..if case.replay.is_some() { 3 } else { 1 } {
            let stage = ["case", "replay", "straight"][pass];
            let receipt = format!("{stage}-{index}");
            let plan_file = format!("{receipt}.json");
            let mut args = base.to_vec();
            let mut schedule = None;
            let late = pass != 2;
            let work = match &case.replay {
                Some(Object(r)) if late => ax_bench::game::Work {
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
            let mut child = spawn(&dir, &args, &receipt)?;
            let start = Instant::now();
            let status = loop {
                if let Some(status) = child.try_wait()? {
                    break status;
                }
                if start.elapsed() > Duration::from_secs(75) {
                    return Err(Error::Stage(format!("{}: Console timed out", case.name)));
                }
                std::thread::sleep(Duration::from_millis(10));
            };
            let data = input(&dir, &child.receipt, launch::REPORT_LIMIT)?;
            let report: Value = serde_json::from_slice(&data).map_err(|_| {
                Error::Stage(format!(
                    "invalid Console receipt: {}",
                    dir.join(&child.receipt).display()
                ))
            })?;
            let id = &report["identity"];
            let mut ok = status.success()
                && report["version"] == 1
                && report["exit"] == 0
                && report["status"] == "ok"
                && report["phase"] == "complete"
                && report.get("failed_tick") == Some(&Value::Null)
                && report.get("reason") == Some(&Value::Null)
                && report.get("field") == Some(&Value::Null)
                && report["partial"] == false
                && report["initialized"] == true
                && report["requested"] == case.ticks
                && report["forward"] == case.ticks
                && report["restores"] == work.restores
                && report["max_depth"] == work.max_depth
                && report["resimulated"] == work.resimulated
                && report["stalls"] == work.stalls
                && report["attempts"] == u64::from(case.ticks) + work.stalls
                && report["last_confirmed"] == case.ticks - 1
                && report.get("first_difference") == Some(&Value::Null)
                && report["result"] == json!(expectation.result())
                && id["rom_sha256"] == rom
                && id["player_sha256"] == player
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
            if let Some(Object(r)) = &case.replay {
                ok &= report["trace_sha256"]
                    .as_str()
                    .is_some_and(|s| s.len() == 64)
                    && id["session_file_sha256"] == session
                    && id["schema_file_sha256"] == hash(&schema);
                if let Some(original) = &first {
                    let mut wanted = original["identity"].clone();
                    if !late {
                        wanted["roster"] = json!("local");
                        wanted["schedule_sha256"] = json!(schedule);
                    }
                    ok &= launch::compare_identity(&wanted, id).is_ok()
                        && original["trace_sha256"] == report["trace_sha256"];
                } else {
                    ok &= id["schedule_sha256"] == json!(schedule)
                        && id["roster"] == json!({"remote":r.remote});
                    first = Some(report.clone());
                }
                if pass != 1 && matches!(status.code(), Some(0 | 1)) {
                    let data = input(&dir, format!("{receipt}/run.axr"), 8 << 20)?;
                    ok &= report["artifacts"]
                        == json!([{"role":"recording","path":"run.axr","bytes":data.len(),"sha256":hash(&data),"complete":true}]);
                    if pass == 0 {
                        write(&recording, &data)?;
                        writeln!(out, "Reproduce: ax-console run game.axrom --replay {recording} --out reproduce-{index}").map_err(output)?;
                    }
                } else {
                    ok &= report["artifacts"] == json!([]);
                }
            } else {
                ok &= id["roster"] == "local" && report["artifacts"] == json!([]);
            }
            if !ok {
                let at = report["failed_tick"].as_i64().map_or_else(
                    || report["phase"].as_str().unwrap_or("receipt").to_owned(),
                    |tick| format!("tick {tick}"),
                );
                writeln!(
                    out,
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
                    dir.join(&child.receipt).display()
                )
                .map_err(output)?;
                return Err(Error::Stage("project test failed".into()));
            }
        }
        writeln!(
            out,
            "{} passed: {}",
            case.name,
            dir.join(format!("case-{index}/report.json")).display()
        )
        .map_err(output)?;
    }
    Ok(())
}

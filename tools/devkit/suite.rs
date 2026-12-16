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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Suite {
    version: u16,
    buttons: Vec<String>,
    scenarios: Vec<Case>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    name: String,
    ticks: u16,
    held: Vec<u64>,
    expect: launch::Expect,
}

fn hash(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

pub fn run(project: &Path, selected: Option<&str>, out: &mut impl Write) -> Result<(), Error> {
    let data = input(
        &project.join("tests.json"),
        "tests.json",
        launch::JSON_LIMIT,
    )?;
    let suite: Suite =
        serde_json::from_slice(&data).map_err(|e| Error::Stage(format!("tests.json: {e}")))?;
    let mut names = BTreeSet::new();
    let mut total = 0;
    for case in &suite.scenarios {
        if !launch::leaf(&case.name)
            || !names.insert(case.name.as_str())
            || !(1..=launch::MAX_TICKS).contains(&case.ticks)
            || !(1..=MAX_SLOTS).contains(&case.held.len())
            || case.held.len() != case.expect.scores.len()
        {
            return Err(Error::Stage(
                "tests.json: check scenario names, slots and tick counts".into(),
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
    if selected.is_some_and(|name| !names.contains(name)) {
        return Err(Error::Stage("scenario not found in tests.json".into()));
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
    let mut exe = Hashed(
        fs::File::open(executable()?).map_err(Error::Start)?,
        Sha256::new(),
    );
    io::copy(&mut exe, &mut io::sink()).map_err(Error::Start)?;
    let player = format!("{:x}", exe.1.finalize());
    let mut nonce = [0; 8];
    getrandom::getrandom(&mut nonce).map_err(|_| Error::Stage("cannot name test folder".into()))?;
    let dir = PathBuf::from(format!("ax-test-{:016x}", u64::from_le_bytes(nonce)));
    let job = Job::project(project, &dir, false, usize::MAX)?;
    let rom = hash(job.candidate.bytes());
    job.candidate.publish(&job.output).map_err(Error::Publish)?;
    let write =
        |name: &str, bytes: &[u8]| examples::write(&dir.join(name), bytes).map_err(Error::Stage);
    write("schema.json", &schema)?;
    writeln!(out, "Test folder: {}", dir.display()).map_err(Error::Start)?;

    for (index, case) in suite.scenarios.iter().enumerate() {
        if selected.is_some_and(|s| s != case.name) {
            continue;
        }
        let mut bytes = Vec::new();
        for tick in 0..case.ticks {
            for &held in &case.held {
                let mut sample = Sample::default();
                sample.buttons.held = held;
                if tick == 0 {
                    sample.buttons.pressed = held;
                }
                bytes.extend(sample.to_le_bytes());
            }
        }
        let expected = serde_json::to_vec(&case.expect).unwrap();
        let inputs = format!("inputs-{index}.bin");
        let expect = format!("expect-{index}.json");
        let receipt = format!("case-{index}");
        write(&inputs, &bytes)?;
        write(&expect, &expected)?;
        let ticks = case.ticks.to_string();
        let args = [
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
        writeln!(
            out,
            "{}: ax-console {} --out rerun-{index}",
            case.name,
            args.join(" ")
        )
        .map_err(Error::Start)?;
        let mut child = spawn(&dir, &args, &receipt)?;
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.child.try_wait().map_err(Error::Start)? {
                break status;
            }
            if start.elapsed() > Duration::from_secs(75) {
                return Err(Error::Stage(format!("{}: Console timed out", case.name)));
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let data = input(&child.receipt, "report.json", launch::REPORT_LIMIT)?;
        let report: Value = serde_json::from_slice(&data)
            .map_err(|_| Error::Stage("invalid Console receipt".into()))?;
        let id = &report["identity"];
        let ok = status.success()
            && report["version"] == 1
            && report["exit"] == 0
            && report["status"] == "ok"
            && report["partial"] == false
            && report["initialized"] == true
            && report["requested"] == case.ticks
            && report["forward"] == case.ticks
            && report["last_confirmed"] == case.ticks - 1
            && report.get("first_difference") == Some(&Value::Null)
            && report["result"].is_object()
            && id["rom_sha256"] == rom
            && id["player_sha256"] == player
            && id["inputs_sha256"] == hash(&bytes)
            && id["expect_sha256"] == hash(&expected)
            && id["seed"] == case.expect.seed
            && id["required"] == json!(["cpu_game"])
            && id["effective"] == id["required"];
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
                child.receipt.display()
            )
            .map_err(Error::Start)?;
            return Err(Error::Stage("project test failed".into()));
        }
        writeln!(out, "{} passed: {}", case.name, child.receipt.display()).map_err(Error::Start)?;
    }
    Ok(())
}

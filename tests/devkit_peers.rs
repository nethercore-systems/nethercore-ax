//! Opt-in stock-process checks for ax-devkit peers. Each test uses loopback.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn expected_scores(ticks: u16, held: &[u64], changes: &[(u16, Vec<u64>)]) -> Vec<i32> {
    let mut scores = vec![0i32; held.len()];
    let mut current = held;
    for tick in 0..ticks {
        if let Some((_, row)) = changes.iter().find(|(at, _)| *at == tick) {
            current = row;
        }
        for (score, mask) in scores.iter_mut().zip(current) {
            if mask & 1 != 0 {
                *score += 1;
            }
        }
    }
    scores
}

fn scores_json(scores: &[i32]) -> Value {
    let mut map = serde_json::Map::new();
    for (index, score) in scores.iter().enumerate() {
        map.insert((index + 1).to_string(), json!(score));
    }
    Value::Object(map)
}

#[derive(Clone, Copy)]
struct Fixture<'a> {
    seats: u8,
    ticks: u16,
    finish: u16,
    seed: u16,
    button: &'a str,
    held: &'a [u64],
    changes: &'a [(u16, Vec<u64>)],
}

fn write_fixture(root: &Path, fixture: &Fixture<'_>) {
    let Fixture {
        seats,
        ticks,
        finish,
        seed,
        button,
        held,
        changes,
    } = *fixture;
    let project = root.join("project");
    fs::create_dir_all(&project).unwrap();
    fs::write(
        project.join("ax.toml"),
        format!(
            "contract = 1\nentry = \"main.luau\"\nactions = [[\"{button}\", \"button\"]]\n[modes]\narena = [[{seats}]]\n"
        ),
    )
    .unwrap();
    fs::write(
        project.join("main.luau"),
        "local tick = 0
local finish = ax.session().params.finish_tick
assert(finish and finish >= 0)
local score = {}
for i = 1, ax.session().player_count do score[i] = 0 end
local function update()
    for i = 1, ax.session().player_count do
        if ax.input(i).buttons.held[1] == 1 then score[i] += 1 end
    end
    if tick == finish then ax.finish_match({scores = score}) end
    tick += 1
end
local function draw()
    ax.rect(1 + (tick % 10), 1, 1, 1, 16777215)
end
return {init = function() end, update = update, draw = draw}
",
    )
    .unwrap();
    let slots: Vec<u8> = (1..=seats).collect();
    let teams = vec![Value::Null; usize::from(seats)];
    let saves = vec![Value::Null; usize::from(seats)];
    let session = json!({
        "version": 1,
        "mode": "arena",
        "player_count": seats,
        "slots": slots,
        "teams": teams,
        "seed": seed,
        "params": {"finish_tick": finish},
        "starting_saves": saves,
    });
    fs::write(
        project.join("session.json"),
        serde_json::to_vec(&session).unwrap(),
    )
    .unwrap();
    let scores = expected_scores(finish + 1, held, changes);
    let mut scenario = json!({
        "name": "round",
        "ticks": ticks,
        "held": held,
        "expect": {"version": 1, "seed": seed, "tick": finish, "scores": scores},
    });
    if !changes.is_empty() {
        scenario["changes"] = json!(changes);
    }
    let suite = json!({
        "version": 1,
        "buttons": [button],
        "scenarios": [scenario],
    });
    fs::write(
        project.join("tests.json"),
        serde_json::to_vec(&suite).unwrap(),
    )
    .unwrap();
}

fn write_project(root: &Path, seats: u8, ticks: u16, held: &[u64], changes: &[(u16, Vec<u64>)]) {
    write_fixture(
        root,
        &Fixture {
            seats,
            ticks,
            finish: ticks - 1,
            seed: 2,
            button: "move",
            held,
            changes,
        },
    );
}

fn run_peers(root: &Path, project: &str, out: &str, scenario: &str, extra: &[&str]) -> Output {
    let _ = env!("CARGO_BIN_EXE_ax-console");
    Command::new(env!("CARGO_BIN_EXE_ax-devkit"))
        .current_dir(root)
        .args(["peers", project, out, "--scenario", scenario])
        .args(extra)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

fn run_devkit(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ax-devkit"))
        .current_dir(root)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

fn copy_pickup(root: &Path) {
    let output = run_devkit(root, &["copy", "pickup", "p"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn edit_scenario(root: &Path, name: &str, edit: impl FnOnce(&mut Value)) {
    let path = root.join("p/tests.json");
    let mut suite = read_json(&path);
    let scenario = suite["scenarios"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|scenario| scenario["name"] == json!(name))
        .unwrap();
    edit(scenario);
    fs::write(path, serde_json::to_vec(&suite).unwrap()).unwrap();
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn check_reports(root: &Path, out: &str, evidence: &Value, seats: usize, ticks: u16) {
    let folder = root.join(out);
    let mut expected_owners = Vec::new();
    for entry in evidence["inputs"]["owners"].as_array().unwrap() {
        let file = &entry["file"];
        let path = folder.join(file["path"].as_str().unwrap());
        let bytes = fs::read(&path).unwrap();
        assert_eq!(bytes.len() as u64, file["bytes"].as_u64().unwrap());
        assert_eq!(hash(&bytes), file["sha256"].as_str().unwrap());
        let expected_len = usize::from(ticks) * entry["slots"].as_array().unwrap().len() * 44;
        assert_eq!(bytes.len(), expected_len);
        expected_owners.push(entry["slots"].as_array().unwrap().len());
    }
    assert_eq!(expected_owners.iter().sum::<usize>(), seats);
    for stage in ["clean", "impaired"] {
        if let Some(peers) = evidence["stages"][stage]["peers"].as_array() {
            for peer in peers {
                let report = &peer["report"];
                let report_path = folder.join(report["path"].as_str().unwrap());
                let bytes = fs::read(&report_path).unwrap();
                assert_eq!(bytes.len() as u64, report["bytes"].as_u64().unwrap());
                assert_eq!(hash(&bytes), report["sha256"].as_str().unwrap());
                let parsed: Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(parsed["peer"]["agreed"], true);
                assert_eq!(peer["identity"]["rom_sha256"], evidence["rom"]["sha256"]);
                let sidecar = &peer["sidecar"];
                let side_bytes = fs::read(folder.join(sidecar["path"].as_str().unwrap())).unwrap();
                assert_eq!(side_bytes.len() as u64, sidecar["bytes"].as_u64().unwrap());
                assert_eq!(hash(&side_bytes), sidecar["sha256"].as_str().unwrap());
            }
        }
    }
}

#[test]
#[ignore = "runs stock processes on loopback"]
fn two_seats_complete_and_existing_output_is_untouched() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let held = vec![1, 0];
    let changes = vec![(2, vec![0, 1])];
    write_project(root, 2, 12, &held, &changes);
    let output = run_peers(root, "project", "out", "round", &["--suite", "tests.json"]);
    assert!(output.status.success(), "{:?}", output);
    let evidence = read_json(&root.join("out/peers.json"));
    assert_eq!(evidence["version"], 1);
    assert_eq!(evidence["ticks"], 12);
    assert_eq!(evidence["seed"], 2);
    assert_eq!(evidence["stage"], "complete");
    assert_eq!(evidence["outcome"], "complete");
    assert_eq!(evidence["ownership"]["owners"], json!([0, 1]));
    assert_eq!(evidence["stages"]["clean"]["paced"], false);
    assert_eq!(evidence["comparison"]["clean_peers"]["common_ticks"], 12);
    assert_eq!(
        evidence["comparison"]["clean_peers"]["first_difference"],
        Value::Null
    );
    check_reports(root, "out", &evidence, 2, 12);
    let canonical = fs::read(root.join("out/inputs.bin")).unwrap();
    assert_eq!(canonical.len(), 12 * 2 * 44);
    assert_eq!(
        evidence["inputs"]["canonical"]["sha256"],
        evidence["stages"]["straight"]["confirmed_inputs_sha256"]
    );
    let scores = expected_scores(12, &held, &changes);
    let straight = read_json(&root.join("out/straight/report.json"));
    assert_eq!(straight["partial"], false);
    assert_eq!(straight["result"]["tick"], 11);
    assert_eq!(
        straight["result"]["outcome"]["values"],
        scores_json(&scores)
    );
    for owner in 0..2 {
        let report = read_json(&root.join(format!("out/clean-{owner}/report.json")));
        assert_eq!(report["result"], straight["result"]);
        assert_eq!(
            report["peer"]["confirmed_inputs_sha256"],
            evidence["inputs"]["canonical"]["sha256"]
        );
        assert_eq!(report["identity"]["paced"], false);
        let sidecar = fs::read(root.join(format!("out/clean-{owner}/peer-trace.bin"))).unwrap();
        assert_eq!(sidecar.len(), 8 + 64 * 12);
    }
    // A second run cannot replace an existing output directory or any file in it.
    let before = fs::read(root.join("out/peers.json")).unwrap();
    let again = run_peers(root, "project", "out", "round", &[]);
    assert!(!again.status.success());
    assert!(String::from_utf8_lossy(&again.stderr).contains("already exists"));
    assert_eq!(fs::read(root.join("out/peers.json")).unwrap(), before);
}

#[test]
#[ignore = "runs stock processes on loopback"]
fn four_seats_default_and_split_with_delay_and_jitter() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let held = vec![1, 0, 1, 0];
    let changes = vec![(3, vec![0, 0, 1, 0]), (7, vec![1, 1, 1, 1])];
    write_project(root, 4, 20, &held, &changes);
    let scores = expected_scores(20, &held, &changes);

    let default = run_peers(root, "project", "default", "round", &[]);
    assert!(default.status.success(), "{:?}", default);
    let evidence = read_json(&root.join("default/peers.json"));
    assert_eq!(evidence["ownership"]["owners"], json!([0, 1, 2, 3]));
    assert_eq!(evidence["ownership"]["consoles"], 4);
    check_reports(root, "default", &evidence, 4, 20);
    assert_eq!(
        evidence["stages"]["straight"]["result"]["outcome"]["values"],
        scores_json(&scores)
    );

    let split = run_peers(
        root,
        "project",
        "split",
        "round",
        &[
            "--owners",
            "0,0,1,2",
            "--delay-ms",
            "12",
            "--jitter-ms",
            "6",
            "--seed",
            "17",
        ],
    );
    assert!(split.status.success(), "{:?}", split);
    let evidence = read_json(&root.join("split/peers.json"));
    assert_eq!(evidence["ownership"]["owners"], json!([0, 0, 1, 2]));
    assert_eq!(evidence["ownership"]["consoles"], 3);
    assert_eq!(
        evidence["ownership"]["seats"],
        json!([
            {"console": 0, "slots": [1, 2]},
            {"console": 1, "slots": [3]},
            {"console": 2, "slots": [4]}
        ])
    );
    assert_eq!(evidence["stages"]["clean"]["paced"], false);
    assert_eq!(evidence["stages"]["impaired"]["paced"], true);
    assert_eq!(evidence["stages"]["impaired"]["outcome"], "complete");
    assert_eq!(evidence["settings"]["delay_ms"], 12);
    assert_eq!(evidence["settings"]["jitter_ms"], 6);
    assert_eq!(evidence["settings"]["seed"], 17);
    assert_eq!(
        evidence["comparison"]["clean_vs_impaired"]["common_ticks"],
        20
    );
    assert_eq!(
        evidence["comparison"]["clean_vs_impaired"]["first_difference"],
        Value::Null
    );
    assert_eq!(
        evidence["stages"]["impaired"]["relay"]["fault"]["applied"],
        false
    );
    check_reports(root, "split", &evidence, 4, 20);
    for owner in 0..3 {
        let report = read_json(&root.join(format!("split/impaired-{owner}/report.json")));
        assert_eq!(report["identity"]["paced"], true);
        assert_eq!(report["peer"]["agreed"], true);
        assert_eq!(report["result"]["outcome"]["values"], scores_json(&scores));
    }
}

#[test]
#[ignore = "runs stock processes on loopback"]
fn loss_and_disconnect_leave_matching_partial_evidence() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let held = vec![1, 0];
    write_project(root, 2, 20, &held, &[]);
    for (name, flag, direction) in [("loss", "--loss-at", "5"), ("cut", "--disconnect-at", "5")] {
        let output = run_peers(root, "project", name, "round", &[flag, direction]);
        assert!(!output.status.success(), "{name}: {:?}", output);
        let evidence = read_json(&root.join(name).join("peers.json"));
        assert_eq!(evidence["stage"], "interrupted");
        assert_eq!(evidence["outcome"], "interrupted");
        let stage = &evidence["stages"]["impaired"];
        assert_eq!(stage["outcome"], "interrupted");
        let fault = &stage["relay"]["fault"];
        assert_eq!(fault["applied"], true);
        assert_eq!(fault["stage"], "input");
        assert_eq!(fault["tick"], 5);
        if name == "loss" {
            assert_eq!(fault["reason"], "loss");
            assert_eq!(fault["directions"], json!([[0, 1]]));
        } else {
            assert_eq!(fault["reason"], "disconnect");
            assert_eq!(fault["directions"], json!([[0, 1], [1, 0]]));
        }
        let peers = stage["peers"].as_array().unwrap();
        assert_eq!(peers.len(), 2);
        for peer in peers {
            assert_eq!(peer["partial"], true);
            assert_eq!(peer["result"], Value::Null);
            assert_eq!(peer["agreed"], true);
            assert_ne!(peer["status"], "ok");
            assert!(peer["exit"].as_i64().unwrap() != 0);
            assert_eq!(peer["phase"], "play");
            assert_eq!(peer["field"], "peer");
            assert!(peer["failed_tick"].as_i64().unwrap() >= 5);
            let report_path = root
                .join(name)
                .join(peer["report"]["path"].as_str().unwrap());
            let report = read_json(&report_path);
            assert_eq!(report["partial"], true);
            assert_eq!(report["result"], Value::Null);
            assert_eq!(report["identity"]["paced"], true);
        }
        assert!(
            evidence["comparison"]["clean_vs_impaired"]["common_ticks"]
                .as_u64()
                .unwrap()
                <= 5
        );
        assert_eq!(
            evidence["comparison"]["clean_vs_impaired"]["first_difference"],
            Value::Null
        );
        let straight = read_json(&root.join(name).join("straight/report.json"));
        assert_eq!(straight["partial"], false);
        assert!(straight["result"].is_object());
    }

    // A split four-seat run leaves an unaffected Console able to confirm every
    // tick while the cut Console pair stays partial. All still lack a result.
    let split = root.join("split");
    write_project(&split, 4, 20, &[1, 0, 1, 0], &[]);
    let output = run_peers(
        &split,
        "project",
        "cut",
        "round",
        &["--owners", "0,0,1,2", "--disconnect-at", "5"],
    );
    assert!(!output.status.success());
    let evidence = read_json(&split.join("cut/peers.json"));
    assert_eq!(evidence["outcome"], "interrupted");
    let stage = &evidence["stages"]["impaired"];
    assert_eq!(stage["relay"]["fault"]["applied"], true);
    let peers = stage["peers"].as_array().unwrap();
    assert_eq!(peers.len(), 3);
    assert!(peers.iter().any(|peer| peer["phase"] == "complete"));
    let canonical = evidence["inputs"]["canonical"]["sha256"].as_str().unwrap();
    for peer in peers {
        assert_eq!(peer["partial"], true);
        assert_eq!(peer["result"], Value::Null);
        assert_ne!(peer["exit"], json!(0));
        if let Some(digest) = peer["confirmed_inputs_sha256"].as_str() {
            assert_eq!(digest, canonical);
        }
        let report = read_json(
            &split
                .join("cut")
                .join(peer["report"]["path"].as_str().unwrap()),
        );
        assert_eq!(report["partial"], true);
        assert_eq!(report["result"], Value::Null);
    }
    assert!(
        evidence["comparison"]["clean_vs_impaired"]["common_ticks"]
            .as_u64()
            .unwrap()
            <= 5
    );
}

#[test]
#[ignore = "runs stock processes on loopback"]
fn stop_cancels_active_children_and_a_fresh_run_recovers() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let held = vec![1, 0];
    write_project(root, 2, 240, &held, &[]);
    let mut child = Command::new(env!("CARGO_BIN_EXE_ax-devkit"))
        .current_dir(root)
        .args([
            "peers",
            "project",
            "stopped",
            "--scenario",
            "round",
            "--delay-ms",
            "10",
            "--jitter-ms",
            "5",
            "--seed",
            "3",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if root.join("stopped/impaired-0").exists() {
            break;
        }
        assert!(Instant::now() < deadline, "impaired console did not start");
        thread::sleep(Duration::from_millis(2));
    }
    let stopped_at = Instant::now();
    fs::write(root.join("stopped/STOP"), b"stop").unwrap();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(
            stopped_at.elapsed() < Duration::from_secs(8),
            "STOP did not cancel promptly"
        );
        thread::sleep(Duration::from_millis(5));
    };
    assert!(!status.success());
    let output = child.wait_with_output().unwrap();
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("STOP")
            || String::from_utf8_lossy(&output.stderr).contains("cancelled"),
        "{:?}",
        output
    );
    assert!(!root.join("stopped/peers.json").exists());

    let recovered = run_peers(
        root,
        "project",
        "recovered",
        "round",
        &["--delay-ms", "10", "--jitter-ms", "5", "--seed", "3"],
    );
    assert!(
        recovered.status.success(),
        "recovery failed: {}",
        String::from_utf8_lossy(&recovered.stderr)
    );
    let evidence = read_json(&root.join("recovered/peers.json"));
    assert_eq!(evidence["outcome"], "complete");
    assert_eq!(
        evidence["comparison"]["clean_vs_impaired"]["common_ticks"],
        240
    );
}

#[test]
#[ignore = "runs stock processes on loopback"]
fn malformed_stale_and_existing_inputs_do_not_replace_files() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();

    let bad = root.join("bad");
    write_project(&bad, 2, 12, &[1, 0], &[]);
    fs::write(bad.join("project/tests.json"), b"{bad").unwrap();
    let output = run_peers(&bad, "project", "out", "round", &[]);
    assert!(!output.status.success());
    assert!(!bad.join("out").exists());

    let save = root.join("save");
    write_project(&save, 2, 12, &[1, 0], &[]);
    let mut session = read_json(&save.join("project/session.json"));
    session["starting_saves"] = json!(["MTQ=", null]);
    fs::write(
        save.join("project/session.json"),
        serde_json::to_vec(&session).unwrap(),
    )
    .unwrap();
    let output = run_peers(&save, "project", "out", "round", &[]);
    assert!(!output.status.success());
    assert!(!save.join("out").exists());
    assert!(String::from_utf8_lossy(&output.stderr).contains("starting saves"));

    let owner = root.join("owner");
    write_project(&owner, 2, 12, &[1, 0], &[]);
    let output = run_peers(&owner, "project", "out", "round", &["--owners", "0,0"]);
    assert!(!output.status.success());
    assert!(!owner.join("out").exists());

    let local = root.join("local-limit");
    write_project(&local, 3, 12, &[1, 0, 0], &[]);
    let mut toml = fs::read_to_string(local.join("project/ax.toml")).unwrap();
    toml.push_str("[max_local_players]\narena = 1\n");
    fs::write(local.join("project/ax.toml"), toml).unwrap();
    let output = run_peers(&local, "project", "out", "round", &["--owners", "0,0,1"]);
    assert!(!output.status.success());
    assert!(!local.join("out").exists());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("local seats"), "{stderr}");

    let existing = root.join("existing");
    write_project(&existing, 2, 12, &[1, 0], &[]);
    fs::create_dir_all(existing.join("out")).unwrap();
    fs::write(existing.join("out/peers.json"), b"keep").unwrap();
    let output = run_peers(&existing, "project", "out", "round", &[]);
    assert!(!output.status.success());
    assert_eq!(fs::read(existing.join("out/peers.json")).unwrap(), b"keep");
    assert_eq!(
        fs::read_dir(existing.join("out")).unwrap().count(),
        1,
        "existing output received new files"
    );

    let stale = root.join("stale");
    write_project(&stale, 2, 240, &[1, 0], &[]);
    let mut child = Command::new(env!("CARGO_BIN_EXE_ax-devkit"))
        .current_dir(&stale)
        .args(["peers", "project", "out", "--scenario", "round"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while !stale.join("out/straight").exists() {
        assert!(Instant::now() < deadline, "straight console did not start");
        thread::sleep(Duration::from_millis(1));
    }
    let mut main = fs::OpenOptions::new()
        .append(true)
        .open(stale.join("project/main.luau"))
        .unwrap();
    writeln!(main, "-- stale edit").unwrap();
    drop(main);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "stale run did not end");
        thread::sleep(Duration::from_millis(5));
    };
    assert!(!status.success());
    let output = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Reload tests") || stderr.contains("changed"),
        "{stderr}"
    );
    assert!(!stale.join("out/peers.json").exists());
    assert!(!stale.join("out/clean-0").exists());
}

#[test]
#[ignore = "runs stock processes on loopback"]
fn straight_replay_checks_stop_before_clean_peers() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    copy_pickup(root);
    edit_scenario(root, "late", |case| {
        case["replay"]["checks"][2][1][3] = json!(0);
    });

    let output = run_peers(root, "p", "bad", "late", &[]);
    assert!(!output.status.success());
    let diagnostic = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(diagnostic.contains("179"), "{diagnostic}");
    assert!(diagnostic.contains("score.2"), "{diagnostic}");
    assert!(diagnostic.contains("straight/report.json"), "{diagnostic}");
    assert!(diagnostic.contains("straight.axr"), "{diagnostic}");
    assert!(!root.join("bad/peers.json").exists());
    assert!(!root.join("bad/clean-0").exists());
    assert!(root.join("bad/inputs.bin").exists());
    assert!(root.join("bad/expect.json").exists());

    let report = read_json(&root.join("bad/straight/report.json"));
    assert_eq!(report["status"], "mismatch");
    assert_eq!(report["reason"], "trace_mismatch");
    assert_eq!(report["field"], "recording");
    assert_eq!(report["failed_tick"], 179);
    assert_eq!(report["first_difference"]["tick"], 179);
    assert_eq!(report["first_difference"]["watch"], "score.2");
    assert_eq!(report["first_difference"]["expected"], 0);
    assert_eq!(report["first_difference"]["actual"], 1);
    let plan_path = root.join("bad/straight-plan.json");
    let plan_bytes = fs::read(&plan_path).unwrap();
    let plan: Value = serde_json::from_slice(&plan_bytes).unwrap();
    assert!(plan["remote"].is_null());
    assert_eq!(plan["arrivals"], json!([]));
    assert!(plan.get("prediction_window").is_none());
    assert_eq!(
        plan["expected_work"],
        json!({"restores": 0, "max_depth": 0, "resimulated": 0, "stalls": 0})
    );
    assert_eq!(plan["checks"][2][1][3], 0);
    assert_eq!(plan["watches"].as_array().unwrap().len(), 7);
    assert_eq!(report["identity"]["schedule_sha256"], hash(&plan_bytes));
    let console_recording = fs::read(root.join("bad/straight/run.axr")).unwrap();
    let straight_recording = fs::read(root.join("bad/straight.axr")).unwrap();
    assert_eq!(straight_recording, console_recording);
    assert_eq!(report["artifacts"][0]["path"], "run.axr");
    assert_eq!(report["artifacts"][0]["bytes"], console_recording.len());
    assert_eq!(report["artifacts"][0]["sha256"], hash(&console_recording));

    edit_scenario(root, "late", |case| {
        case["replay"]["checks"][2][1][3] = json!(1);
    });
    let output = run_peers(root, "p", "good", "late", &[]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Straight recording"), "{stdout}");
    assert!(stdout.contains("straight.axr"), "{stdout}");
    assert!(stdout.contains("Reproduce straight"), "{stdout}");
    let evidence = read_json(&root.join("good/peers.json"));
    assert_eq!(evidence["outcome"], "complete");
    assert_eq!(
        evidence["stages"]["straight"]["straight_recording"]["label"],
        "straight"
    );
    assert_eq!(
        evidence["stages"]["straight"]["straight_recording"]["path"],
        "straight.axr"
    );
    assert_eq!(
        evidence["stages"]["straight"]["plan"]["path"],
        "straight-plan.json"
    );
    assert_eq!(
        evidence["stages"]["straight"]["straight_recording"]["console_path"],
        "straight/run.axr"
    );
    assert_eq!(
        evidence["stages"]["straight"]["straight_recording"]["sha256"],
        hash(&fs::read(root.join("good/straight.axr")).unwrap())
    );
    let clean = read_json(&root.join("good/clean-0/report.json"));
    assert_eq!(clean["artifacts"], json!([]));
    assert!(!root.join("good/clean-0/run.axr").exists());
}

#[test]
#[ignore = "runs stock processes on loopback"]
fn straight_observed_properties_control_peers() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    copy_pickup(root);
    edit_scenario(root, "late", |case| {
        case["expect"] = json!("observed");
        let replay = case["replay"].as_object_mut().unwrap();
        replay.remove("checks");
        replay.insert(
            "properties".into(),
            json!([{"watch":"score.2","rule":"eventually","value":7,"through":182}]),
        );
    });

    let output = run_peers(root, "p", "bad", "late", &[]);
    assert!(!output.status.success());
    let diagnostic = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(diagnostic.contains("182"), "{diagnostic}");
    assert!(diagnostic.contains("score.2"), "{diagnostic}");
    assert!(diagnostic.contains("property 0"), "{diagnostic}");
    assert!(!root.join("bad/peers.json").exists());
    assert!(!root.join("bad/clean-0").exists());
    let report = read_json(&root.join("bad/straight/report.json"));
    assert_eq!(report["status"], "mismatch");
    assert_eq!(report["failed_tick"], 182);
    assert_eq!(report["first_difference"]["tick"], 182);
    assert_eq!(report["first_difference"]["watch"], "score.2");
    assert_eq!(report["first_difference"]["property"], 0);
    assert_eq!(report["first_difference"]["actual"], 0);
    let plan: Value =
        serde_json::from_slice(&fs::read(root.join("bad/straight-plan.json")).unwrap()).unwrap();
    assert!(plan["remote"].is_null());
    assert_eq!(plan["arrivals"], json!([]));
    assert!(plan.get("checks").is_none() || plan["checks"] == json!([]));
    assert_eq!(plan["properties"][0]["value"], 7);
    assert_eq!(plan["properties"][0]["watch"], "score.2");

    edit_scenario(root, "late", |case| {
        case["replay"]["properties"][0]["value"] = json!(1);
    });
    let output = run_peers(root, "p", "good", "late", &[]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let evidence = read_json(&root.join("good/peers.json"));
    assert_eq!(evidence["outcome"], "complete");
    assert_eq!(evidence["observe"], true);
    assert_eq!(evidence["expected_result"], Value::Null);
    let straight = read_json(&root.join("good/straight/report.json"));
    assert!(straight["result"].is_object());
    let plan: Value =
        serde_json::from_slice(&fs::read(root.join("good/straight-plan.json")).unwrap()).unwrap();
    assert_eq!(plan["properties"][0]["value"], 1);
    assert_eq!(
        evidence["stages"]["straight"]["straight_recording"]["path"],
        "straight.axr"
    );
    assert_eq!(
        evidence["comparison"]["clean_peers"]["first_difference"],
        Value::Null
    );
    for owner in 0..2 {
        let peer = read_json(&root.join(format!("good/clean-{owner}/report.json")));
        assert_eq!(peer["result"], straight["result"]);
    }
}

#[test]
#[ignore = "runs stock processes on loopback"]
fn opening_null_result_with_replay_checks_passes() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    copy_pickup(root);
    let output = run_peers(root, "p", "opening", "opening", &[]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let evidence = read_json(&root.join("opening/peers.json"));
    assert_eq!(evidence["outcome"], "complete");
    assert_eq!(evidence["expected_result"], Value::Null);
    assert_eq!(evidence["stages"]["straight"]["result"], Value::Null);
    assert_eq!(
        evidence["comparison"]["straight_vs_clean"]["result"],
        "match"
    );
    assert_eq!(evidence["comparison"]["clean_peers"]["common_ticks"], 15);
    let plan: Value =
        serde_json::from_slice(&fs::read(root.join("opening/straight-plan.json")).unwrap())
            .unwrap();
    assert!(plan["remote"].is_null());
    assert_eq!(plan["arrivals"], json!([]));
    assert!(plan.get("prediction_window").is_none());
    assert_eq!(plan["checks"].as_array().unwrap().len(), 3);
    assert_eq!(
        evidence["stages"]["straight"]["straight_recording"]["path"],
        "straight.axr"
    );
    for owner in 0..2 {
        let peer = read_json(&root.join(format!("opening/clean-{owner}/report.json")));
        assert_eq!(peer["result"], Value::Null);
        assert_eq!(peer["artifacts"], json!([]));
    }
}

fn check_partial_rows(peer: &Value, report: &Value) {
    let rows = peer["trace_rows"].as_u64().unwrap();
    let expected = match report["last_confirmed"].as_i64() {
        Some(last) => last as u64 + 1,
        None => 0,
    };
    assert_eq!(rows, expected);
    assert_eq!(
        report["peer"]["confirmed"].as_array().unwrap().len() as u64,
        rows.min(8)
    );
}

#[test]
#[ignore = "runs stock processes on loopback"]
fn tail_jitter_keeps_done_after_last_input() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let changes = vec![
        (4, vec![1, 0]),
        (8, vec![1, 1]),
        (13, vec![0, 1]),
        (26, vec![0, 0]),
    ];
    write_fixture(
        root,
        &Fixture {
            seats: 2,
            ticks: 120,
            finish: 111,
            seed: 3192,
            button: "tap",
            held: &[0, 0],
            changes: &changes,
        },
    );
    let output = run_peers(
        root,
        "project",
        "jitter",
        "round",
        &["--delay-ms", "1", "--jitter-ms", "110", "--seed", "21"],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let evidence = read_json(&root.join("jitter/peers.json"));
    assert_eq!(evidence["stage"], "complete");
    assert_eq!(evidence["outcome"], "complete");
    let stage = &evidence["stages"]["impaired"];
    assert_eq!(stage["outcome"], "complete");
    assert_eq!(stage["relay"]["fault"]["applied"], false);
    assert!(stage["relay"]["max_queue"].as_u64().unwrap() >= 1);
    assert_eq!(stage["relay"]["queued"], 0);
    assert_eq!(
        evidence["comparison"]["clean_vs_impaired"]["common_ticks"],
        120
    );
    assert_eq!(
        evidence["comparison"]["impaired_peers"]["common_ticks"],
        120
    );
    for owner in 0..2 {
        let peer = stage["peers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|peer| peer["console"] == json!(owner))
            .unwrap();
        assert_eq!(peer["trace_rows"], 120);
        assert_eq!(peer["last_confirmed"], 119);
        let report = read_json(
            &root
                .join("jitter")
                .join(peer["report"]["path"].as_str().unwrap()),
        );
        assert_eq!(report["partial"], false);
        assert_eq!(report["identity"]["paced"], true);
        assert_eq!(report["forward"], 120);
        assert_eq!(report["last_confirmed"], 119);
        assert_eq!(report["peer"]["publications"], 1);
        assert_eq!(report["result"]["tick"], 111);
        assert_eq!(
            report["result"]["outcome"]["values"],
            json!({"1": 9, "2": 18})
        );
        let sidecar = fs::read(
            root.join("jitter")
                .join(peer["sidecar"]["path"].as_str().unwrap()),
        )
        .unwrap();
        assert_eq!(sidecar.len(), 8 + 64 * 120);
    }
}

#[test]
#[ignore = "runs stock processes on loopback"]
fn pickup_late_survives_relay_delay_jitter_and_reports_final_loss() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    copy_pickup(root);
    let link = ["--delay-ms", "170", "--jitter-ms", "40", "--seed", "42"];
    let output = run_peers(root, "p", "wide", "late", &link);
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let evidence = read_json(&root.join("wide/peers.json"));
    assert_eq!(evidence["stage"], "complete");
    assert_eq!(evidence["outcome"], "complete");
    assert_eq!(evidence["ticks"], 183);
    assert_eq!(evidence["settings"]["delay_ms"], 170);
    assert_eq!(evidence["settings"]["jitter_ms"], 40);
    assert_eq!(evidence["settings"]["seed"], 42);
    let stage = &evidence["stages"]["impaired"];
    assert_eq!(stage["outcome"], "complete");
    assert_eq!(stage["relay"]["fault"]["applied"], false);
    assert_eq!(stage["relay"]["queued"], 0);
    assert_eq!(
        evidence["comparison"]["clean_vs_impaired"]["common_ticks"],
        183
    );
    assert_eq!(
        evidence["comparison"]["impaired_peers"]["common_ticks"],
        183
    );
    assert_eq!(
        evidence["comparison"]["clean_vs_impaired"]["first_difference"],
        Value::Null
    );
    assert_eq!(
        evidence["comparison"]["impaired_peers"]["first_difference"],
        Value::Null
    );
    check_reports(root, "wide", &evidence, 2, 183);
    for owner in 0..2 {
        let peer = stage["peers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|peer| peer["console"] == json!(owner))
            .unwrap();
        assert_eq!(peer["trace_rows"], 183);
        assert_eq!(peer["last_confirmed"], 182);
        assert_eq!(peer["partial"], false);
        assert_eq!(peer["result"]["outcome"]["values"], json!({"1": 0, "2": 1}));
        let report = read_json(
            &root
                .join("wide")
                .join(peer["report"]["path"].as_str().unwrap()),
        );
        assert_eq!(report["identity"]["paced"], true);
        assert_eq!(report["forward"], 183);
        assert_eq!(report["last_confirmed"], 182);
        assert_eq!(report["partial"], false);
        assert_eq!(report["result"], peer["result"]);
    }

    let mut loss = link.to_vec();
    loss.extend(["--loss-at", "119"]);
    let output = run_peers(root, "p", "loss119", "late", &loss);
    assert!(!output.status.success());
    let evidence = read_json(&root.join("loss119/peers.json"));
    assert_eq!(evidence["stage"], "interrupted");
    assert_eq!(evidence["outcome"], "interrupted");
    assert_eq!(
        evidence["comparison"]["straight_vs_impaired"]["outcome"],
        "interrupted"
    );
    assert_eq!(
        evidence["comparison"]["straight_vs_impaired"]["full_result"],
        false
    );
    let stage = &evidence["stages"]["impaired"];
    assert_eq!(stage["outcome"], "interrupted");
    let fault = &stage["relay"]["fault"];
    assert_eq!(fault["applied"], true);
    assert_eq!(fault["stage"], "input");
    assert_eq!(fault["reason"], "loss");
    assert_eq!(fault["tick"], 119);
    assert_eq!(fault["dropped"], 1);
    assert_eq!(fault["directions"], json!([[0, 1]]));
    check_reports(root, "loss119", &evidence, 2, 183);
    for owner in 0..2 {
        let peer = stage["peers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|peer| peer["console"] == json!(owner))
            .unwrap();
        assert_eq!(peer["partial"], true);
        assert_eq!(peer["result"], Value::Null);
        assert_ne!(peer["exit"], 0);
        let report = read_json(
            &root
                .join("loss119")
                .join(peer["report"]["path"].as_str().unwrap()),
        );
        assert_eq!(report["partial"], true);
        assert_eq!(report["result"], Value::Null);
        assert_eq!(report["peer"]["agreed"], true);
    }
}

#[test]
#[ignore = "runs stock processes on loopback"]
fn final_input_loss_and_edge_disconnects_are_bounded() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let changes = vec![
        (4, vec![1, 0]),
        (8, vec![1, 1]),
        (13, vec![0, 1]),
        (26, vec![0, 0]),
    ];
    write_fixture(
        root,
        &Fixture {
            seats: 2,
            ticks: 120,
            finish: 111,
            seed: 3192,
            button: "tap",
            held: &[0, 0],
            changes: &changes,
        },
    );

    let output = run_peers(root, "project", "loss", "round", &["--loss-at", "119"]);
    assert!(!output.status.success());
    let evidence = read_json(&root.join("loss/peers.json"));
    assert_eq!(evidence["outcome"], "interrupted");
    let stage = &evidence["stages"]["impaired"];
    let fault = &stage["relay"]["fault"];
    assert_eq!(fault["applied"], true);
    assert_eq!(fault["stage"], "input");
    assert_eq!(fault["reason"], "loss");
    assert_eq!(fault["tick"], 119);
    assert_eq!(fault["dropped"], 1);
    assert_eq!(fault["directions"], json!([[0, 1]]));
    let canonical = evidence["inputs"]["canonical"]["sha256"].as_str().unwrap();
    for owner in 0..2 {
        let peer = stage["peers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|peer| peer["console"] == json!(owner))
            .unwrap();
        let report = read_json(
            &root
                .join("loss")
                .join(peer["report"]["path"].as_str().unwrap()),
        );
        assert_eq!(peer["partial"], true);
        assert_eq!(peer["result"], Value::Null);
        assert_eq!(report["partial"], true);
        assert_eq!(report["result"], Value::Null);
        assert_eq!(report["peer"]["agreed"], true);
        assert_eq!(report["peer"]["publications"], 1);
        assert_ne!(report["exit"], 0);
        check_partial_rows(peer, &report);
        if owner == 0 {
            assert_eq!(peer["phase"], "complete");
            assert_eq!(peer["reason"], "peer_timeout");
            assert_eq!(peer["failed_tick"], Value::Null);
            assert_eq!(peer["last_confirmed"], 119);
            assert_eq!(peer["trace_rows"], 120);
            assert_eq!(peer["confirmed_inputs_sha256"], canonical);
        } else {
            assert_eq!(peer["phase"], "play");
            assert_eq!(peer["reason"], "peer_length");
            assert_eq!(peer["field"], "peer");
            assert_eq!(peer["failed_tick"], 119);
            assert!(peer["last_confirmed"].as_u64().unwrap() < 119);
            assert_eq!(peer["confirmed_inputs_sha256"], Value::Null);
        }
    }
    assert_eq!(
        evidence["comparison"]["clean_vs_impaired"]["first_difference"],
        Value::Null
    );

    let output = run_peers(root, "project", "cut0", "round", &["--disconnect-at", "0"]);
    assert!(!output.status.success());
    let evidence = read_json(&root.join("cut0/peers.json"));
    assert_eq!(evidence["outcome"], "interrupted");
    let stage = &evidence["stages"]["impaired"];
    assert_eq!(stage["relay"]["fault"]["applied"], true);
    assert_eq!(stage["relay"]["fault"]["tick"], 0);
    assert_eq!(
        stage["relay"]["fault"]["directions"],
        json!([[0, 1], [1, 0]])
    );
    for owner in 0..2 {
        let peer = stage["peers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|peer| peer["console"] == json!(owner))
            .unwrap();
        let report = read_json(
            &root
                .join("cut0")
                .join(peer["report"]["path"].as_str().unwrap()),
        );
        assert_eq!(peer["partial"], true);
        assert_eq!(peer["result"], Value::Null);
        assert_eq!(report["partial"], true);
        assert_eq!(report["result"], Value::Null);
        assert_ne!(report["exit"], 0);
        assert_eq!(peer["trace_rows"], 0);
        assert_eq!(peer["last_confirmed"], Value::Null);
        check_partial_rows(peer, &report);
    }

    let output = run_peers(
        root,
        "project",
        "cutafter",
        "round",
        &["--disconnect-at", "116"],
    );
    assert!(!output.status.success());
    let evidence = read_json(&root.join("cutafter/peers.json"));
    assert_eq!(evidence["outcome"], "interrupted");
    let straight = read_json(&root.join("cutafter/straight/report.json"));
    assert_eq!(straight["result"]["tick"], 111);
    let stage = &evidence["stages"]["impaired"];
    assert_eq!(stage["relay"]["fault"]["applied"], true);
    assert_eq!(stage["relay"]["fault"]["tick"], 116);
    for owner in 0..2 {
        let peer = stage["peers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|peer| peer["console"] == json!(owner))
            .unwrap();
        let report = read_json(
            &root
                .join("cutafter")
                .join(peer["report"]["path"].as_str().unwrap()),
        );
        assert_eq!(peer["partial"], true);
        assert_eq!(peer["result"], Value::Null);
        assert_eq!(report["partial"], true);
        assert_eq!(report["result"], Value::Null);
        assert_eq!(report["peer"]["publications"], 1);
        assert!(peer["last_confirmed"].as_u64().unwrap() < 116);
        check_partial_rows(peer, &report);
    }
}

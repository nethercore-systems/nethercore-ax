use super::*;
use ax_core::{Sample, input::DigitalSample};

fn receipt(c: &Case, name: &str) -> Value {
    let data = fs::read(c.cwd.join(name).join("report.json")).unwrap();
    assert!(data.len() <= 65536);
    serde_json::from_slice(&data).unwrap()
}

fn replay(c: &Case, name: &str, args: &str, exit: i32) -> Value {
    let child = Command::new(CONSOLE)
        .current_dir(&c.cwd)
        .args([c.command, "game.axrom", "--replay", "run.axr"])
        .args(args.split_ascii_whitespace())
        .args(["--out", name])
        .output()
        .unwrap();
    let report = receipt(c, name);
    assert_eq!(child.status.code(), Some(exit), "{name}: {report}");
    assert!(child.stdout.is_empty() && child.stderr.len() <= 4096);
    assert_eq!(report["exit"], exit);
    assert_eq!(report["artifacts"], json!([]));
    if exit == 2 {
        assert_eq!(report["initialized"], false);
        assert_eq!(report["first_difference"], Value::Null);
    }
    report
}

#[test]
fn playable_pickup_checks_the_seeded_target_even_when_scores_match() {
    let c = Case::with_project(
        "target",
        PROJECT,
        include_str!("../../examples/pickup/round.luau"),
    );
    let mut session: Value = serde_json::from_str(SESSION).unwrap();
    c.put("both.bin", script(b"PPHHHHRR"));
    // The original center still admits this distance as an integer watch.
    session["seed"] = json!(1);
    session["params"]["spawn_distance"] = json!(i32::MAX - 80);
    c.put("session.json", session.to_string());
    let edge = json!({"version":1,"remote":null,"arrivals":[],
        "watches":[["x",2]],"checks":[[0,[2147483646]]]});
    c.put("plan.json", edge.to_string());
    c.invoke("edge", "4", &format!("{BOTH} --record plan.json"), 0);

    session["params"]["spawn_distance"] = json!(1);
    let mut result = score(1, 0);
    result["tick"] = json!(2);
    for (name, seed, target, spawn, contact, exit) in [
        ("even", 2, 80, [79, 81], 80, 0),
        ("wrong", 1, 80, [78, 80], 79, 1),
        ("fixed", 1, 79, [78, 80], 79, 0),
    ] {
        session["seed"] = json!(seed);
        c.put("session.json", session.to_string());
        let [left, right] = spawn;
        let plan = json!({"version":1,"remote":null,"arrivals":[],
            "watches":[["x",1],["x",2],["score",1],["score",2],["pickup",null]],
            "checks":[[0,[left,right,0,0,target]],[1,[left,right,0,0,contact]],
                      [2,[contact,contact,1,0,contact]],[3,[contact,contact,1,0,contact]]]});
        c.put("plan.json", plan.to_string());
        c.invoke(name, "4", &format!("{BOTH} --record plan.json"), exit);
        let run = receipt(&c, name);
        assert_eq!(run["result"], result);
        fs::copy(c.cwd.join(name).join("run.axr"), c.cwd.join("run.axr")).unwrap();
        let again = replay(
            &c,
            &format!("{name}-replay"),
            "--inspect initial --watch pickup",
            exit,
        );
        assert_eq!(again["inspection"]["value"], contact);
        assert_eq!(again["result"], result);
        assert_eq!(again["first_difference"], run["first_difference"]);
        if exit == 1 {
            assert_eq!(
                run["first_difference"],
                json!({"tick":0,"watch":"pickup","expected":80,"actual":79})
            );
        }
    }
}

#[test]
fn corrected_streaks_replay_without_the_session_file() {
    let c = Case::with_project(
        "streaks",
        PROJECT,
        include_str!("../../examples/pickup/round.luau"),
    );
    let mut session: Value = serde_json::from_str(SESSION).unwrap();
    session["params"]["spawn_distance"] = json!(1);
    // Pickup stores the version digit followed by the winner's streak.
    session["starting_saves"] = json!(["MTQ=", "MTI="]);
    c.put("session.json", session.to_string());
    c.put("both.bin", script(b"PPHHRH.R"));
    let plan = json!({"version":1,"remote":1,"arrivals":[0,1,3,3],
        "watches":[["streak",1],["streak",2]],
        "checks":[[0,[4,2]],[1,[4,2]],[2,[0,3]],[3,[0,3]]]});
    c.put("plan.json", plan.to_string());
    c.invoke("saved", "4", &format!("{BOTH} --record plan.json"), 0);
    let run = receipt(&c, "saved");
    assert_eq!(run["resimulated"], 1);
    fs::rename(c.cwd.join("saved/run.axr"), c.cwd.join("run.axr")).unwrap();
    fs::remove_file(c.cwd.join("session.json")).unwrap();
    let again = replay(&c, "diskless", "--inspect initial --watch streak.1", 0);
    assert_eq!(again["inspection"]["value"], 4);
    assert_eq!(again["result"], run["result"]);
    assert_eq!(again["identity"], run["identity"]);
}

#[test]
fn scheduled_pickup() {
    let mut c = Case::new("scheduled");
    let mut plan = json!({"version":1,"watches":[["x",1],["x",2],["score",1],["score",2]],
        "checks":[[0,[-1,1,0,0]],[1,[-1,0,0,1]],[2,[-2,2,0,1]],[3,[-1,1,0,1]]],
        "remote":1,"arrivals":[0,4,4,4]});
    let record = |name: &str, script: &str, plan: &Value, exit| {
        c.put("plan.json", plan.to_string());
        c.invoke(name, "4", &format!("{script} --record plan.json"), exit);
        receipt(&c, name)
    };
    let mut malformed = plan.clone();
    malformed["expected_work"] = json!({"restores":1,"max_depth":2,"resimulated":2,"stalls":8193});
    assert_eq!(
        record("bad-work", WAIT, &malformed, 2)["reason"],
        "invalid_schedule"
    );
    for window in [0, 1, 19] {
        let mut bad = plan.clone();
        bad["prediction_window"] = json!(window);
        let result = record(&format!("window-{window}"), WAIT, &bad, 2);
        assert_eq!(result["reason"], "invalid_schedule");
        assert_eq!(result["field"], "prediction_window");
        assert_eq!(result["initialized"], false);
    }
    let goals = json!([
        {"watch":"x.1","through":3,"value":[-2,-1],"rule":"always"},
        {"watch":"score.2","from":2,"through":3,"value":1,"rule":{"enter":0}},
        {"watch":"score.2","through":1,"value":1,"rule":{"enter":1}},
        {"watch":"x.1","through":0,"value":-2,"rule":{"enter":0}}
    ]);
    let mut conditions = plan.clone();
    conditions["properties"] = goals;
    let actual = record("combined", WAIT, &conditions, 0);
    assert_eq!(actual["resimulated"], 2);
    // A missed deadline at tick zero precedes an exact check and a
    // different property, even when the latter comes first in the list.
    conditions["checks"][1][1][0] = json!(10);
    conditions["properties"][0]["value"] = json!(-1);
    conditions["properties"][2]["rule"] = json!("eventually");
    conditions["properties"][2]["through"] = json!(0);
    let failed = record("earliest", WAIT, &conditions, 1);
    assert_eq!(failed["failed_tick"], 0);
    assert_eq!(failed["first_difference"]["property"], 2);
    assert_eq!(failed["first_difference"]["actual"], 0);
    for (field, value) in [
        ("from", json!(4)),
        ("through", json!(4)),
        ("value", json!([2, 1])),
        ("watch", json!("score.0")),
    ] {
        let mut bad = conditions.clone();
        bad["properties"][1][field] = value;
        let input = record(&format!("bad-{field}"), WAIT, &bad, 2);
        assert_eq!(input["initialized"], false);
        assert_eq!(input["reason"], "invalid_schedule");
        assert!(
            input["detail"]
                .as_str()
                .unwrap()
                .starts_with("properties[1]")
        );
    }
    let late = record("late", WAIT, &plan, 0);
    assert_eq!(late["result"], score(0, 1));
    assert_eq!(late["restores"], 1);
    assert_eq!(late["max_depth"], 2);
    assert_eq!(late["resimulated"], 2);
    assert_eq!(late["stalls"], 1);
    for key in ["absent", "x"] {
        let mut missing = plan.clone();
        missing["checks"] = json!([]);
        missing["watches"] = json!([[key, null]]);
        missing["properties"] = json!([{"watch":key,"through":3,"value":0,"rule":"never"}]);
        let partial = record(key, WAIT, &missing, 2);
        assert_eq!(partial["reason"], "missing_integer_watch");
        let why = if key == "absent" {
            "missing"
        } else {
            "not a number"
        };
        let detail = partial["detail"].as_str().unwrap();
        assert!(detail.contains(&format!("Watch 1 (sample.{key}) is {why} at init")));
        assert_eq!(partial["failed_tick"], -1);
        assert_eq!(partial["partial"], true);
        assert_eq!(partial["result"], Value::Null);
        assert!(!c.cwd.join(key).join("run.axr").exists());
    }
    let data = fs::read(c.cwd.join("late/run.axr")).unwrap();
    let end = data.iter().position(|&b| b == b'\n').unwrap();
    let header: Value = serde_json::from_slice(&data[..end]).unwrap();
    assert_eq!(&data[end + 1..], script(b"PPRHIRPP"));
    assert_eq!(
        header["boundaries"],
        json!([[1, 0], [2, 0], [3, 0], [3, 0], [4, 3]])
    );
    assert_eq!(header["rows"][0], json!([-2, 2, 0, 0]));
    // A recording must carry one row per boundary, in order. Keep the
    // envelope canonical so only the history under test changes.
    let mut rows = header["rows"].as_array().unwrap().clone();
    let replace = |rows: &[Value]| {
        let mut bytes = String::from_utf8_lossy(&data[..end])
            .replacen(
                &header["rows"].to_string(),
                &serde_json::to_string(rows).unwrap(),
                1,
            )
            .into_bytes();
        bytes.extend_from_slice(&data[end..]);
        c.put("run.axr", bytes);
    };
    replace(&rows[..4]);
    assert_eq!(
        replay(&c, "missing-row", "", 2)["reason"],
        "invalid_recording"
    );
    rows.swap(2, 3);
    replace(&rows);
    assert_eq!(
        replay(&c, "swapped-rows", "", 1)["first_difference"],
        json!({"tick":1,"watch":"x.1","expected":-2,"actual":-1})
    );
    rows.push(rows[0].clone());
    replace(&rows);
    assert_eq!(
        replay(&c, "extra-row", "", 2)["reason"],
        "invalid_recording"
    );
    c.put("run.axr", &data);
    let init = replay(&c, "init", "--watch x.1 --inspect initial", 0);
    assert_eq!(
        init["inspection"],
        json!({"tick":-1,"watch":"x.1","value":-2,"result":null})
    );
    let paced = record("paced", &format!("{WAIT} --paced"), &plan, 0);
    assert_eq!(paced["trace_sha256"], late["trace_sha256"]);
    assert_eq!(paced["max_depth"], 2);
    for (i, value) in [(3, -1), (2, -2), (0, -1), (1, -1)] {
        let r = replay(
            &c,
            &format!("seek{i}"),
            &format!("--inspect confirmed:{i} --watch x.1"),
            0,
        );
        assert_eq!(r["inspection"]["value"], value);
        assert_eq!(r["inspection"]["result"].is_null(), i == 0);
        assert_eq!(r["identity"], late["identity"]);
        assert_eq!(r["trace_sha256"], late["trace_sha256"]);
        assert_eq!(r["max_depth"], 2);
    }
    c.put("one.bin", script(b"PPHHIRPP"));
    let bad = record(
        "changed",
        "--input-schema move.json --inputs one.bin",
        &plan,
        1,
    );
    assert_eq!(
        bad["first_difference"],
        json!({"tick":1,"watch":"x.1","expected":-1,"actual":0})
    );
    assert_eq!(bad["last_confirmed"], 3);
    assert_eq!(bad["partial"], false);
    assert_eq!(bad["result"], score(1, 0));
    c.put("run.axr", fs::read(c.cwd.join("changed/run.axr")).unwrap());
    assert_eq!(
        replay(&c, "again", "", 1)["first_difference"],
        bad["first_difference"]
    );
    plan["remote"] = Value::Null;
    plan["arrivals"] = json!([]);
    let straight = record("straight", WAIT, &plan, 0);
    assert_eq!(straight["trace_sha256"], late["trace_sha256"]);
    assert_eq!(straight["restores"], 0);
    plan["remote"] = json!(1);
    plan["arrivals"] = json!([0, 50, 50, 50]);
    let stall = record("stall", WAIT, &plan, 5);
    assert_eq!(stall["reason"], "stall_limit");
    assert_eq!(stall["last_confirmed"], 0);
    assert_eq!(stall["forward"], 3);
    assert_eq!(stall["stalls"], 32);
    assert!(!c.cwd.join("stall/run.axr").exists());
    for (n, arrivals) in [
        json!([0, 1]),
        json!([0, 4, 3, 4]),
        json!([0, 4, 4, 8192]),
        json!([0, 1, 2, 4294967296u64]),
    ]
    .into_iter()
    .enumerate()
    {
        plan["arrivals"] = arrivals;
        assert_eq!(
            record(&format!("range{n}"), WAIT, &plan, 2)["initialized"],
            false
        );
    }
    for key in [
        "player_sha256",
        "rules_sha256",
        "context_sha256",
        "actions_sha256",
        "rom_sha256",
        "inputs_sha256",
        "schedule_sha256",
    ] {
        let mut changed = data.clone();
        let pos = std::str::from_utf8(&data[..end])
            .unwrap()
            .find(key)
            .unwrap()
            + key.len()
            + 3;
        changed[pos] = b'!';
        c.put("run.axr", changed);
        let report = replay(&c, key, "", 2);
        assert_eq!(report["reason"], "identity_mismatch");
        assert!(
            report["detail"]
                .as_str()
                .unwrap()
                .contains(&format!("{key} recorded invalid"))
        );
    }
    let mut version = data.clone();
    let original = std::str::from_utf8(&data[..end]).unwrap();
    for (name, before, after, reason) in [
        ("unknown", "\"contract\":1,", "", "unknown_identity"),
        (
            "window",
            "\"prediction_window\":3",
            "\"prediction_window\":4",
            "identity_mismatch",
        ),
        ("noncanonical", "0.25]", "0.250]", "invalid_recording"),
        ("bounds", "0.25]", "0.26]", "identity_mismatch"),
        (
            "contract",
            "\"contract\":1",
            "\"contract\":2",
            "identity_mismatch",
        ),
        (
            "badbound",
            "[3,0],[3,0]",
            "[3,0],[4,4]",
            "invalid_recording",
        ),
    ] {
        assert!(original.contains(before));
        let mut changed = original.replacen(before, after, 1).into_bytes();
        changed.extend_from_slice(&data[end..]);
        c.put("run.axr", changed);
        assert_eq!(replay(&c, name, "", 2)["reason"], reason);
    }
    assert!(version.starts_with(b"{\"version\":1,"));
    version[11] = b'2';
    c.put("run.axr", version);
    replay(&c, "version", "", 2);
    c.put("run.axr", &data[..data.len() - 1]);
    replay(&c, "short", "", 2);
    fs::File::create(c.cwd.join("run.axr"))
        .unwrap()
        .set_len((54 << 20) + 1)
        .unwrap();
    assert_eq!(replay(&c, "oversize", "", 2)["reason"], "too_large");
    // A tape's unvalidated names must never reach inspection output.
    let mut bad = original
        .replacen(r#"["x",1]"#, r#"["bad\nname",1]"#, 1)
        .into_bytes();
    bad.extend_from_slice(&data[end..]);
    c.put("run.axr", bad);
    let error = replay(&c, "badname", "--inspect initial --watch absent", 2);
    assert_eq!(error["reason"], "invalid_schedule");
    assert!(
        error["detail"]
            .as_str()
            .unwrap()
            .starts_with("watches[0][0]")
    );
    c.put("run.axr", data);
    replay(&c, "past", "--inspect confirmed:4 --watch x.1", 2);
    let error = replay(&c, "eval", "--inspect confirmed:0 --watch x()", 2);
    assert_eq!(error["reason"], "unknown_watch");
    let hint = error["detail"].as_str().unwrap();
    assert!(hint.contains("x.1, x.2, score.1, score.2") && hint.contains("record again"));
    replay(&c, "recovered", "", 0);
    c.export(PROJECT, &ENTRY.replace("+= 1", "+= 2"));
    let changed = replay(&c, "wrong-rom", "", 2);
    let detail = changed["detail"].as_str().unwrap();
    for key in ["rom_sha256", "rules_sha256"] {
        assert!(detail.contains(&format!(
            "{key} recorded {}, current {}",
            late["identity"][key].as_str().unwrap(),
            changed["identity"][key].as_str().unwrap()
        )));
    }
    assert!(!detail.contains("player_sha256"));
    c.export(
        PROJECT,
        &ENTRY.replace(
            "reset()\n            return",
            "while true do end\n            return",
        ),
    );
    plan["arrivals"] = json!([0, 4, 4, 4]);
    let fault = record("fault", WAIT, &plan, 4);
    assert_eq!(fault["forward"], 2);
    assert_eq!(fault["failed_tick"], 2);
    assert_eq!(fault["reason"], "work_budget");
    assert_eq!(fault["artifacts"], json!([]));
    assert!(!c.cwd.join("fault/run.axr").exists());
    c.export(
        PROJECT,
        &ENTRY.replace(
            "update = function()",
            "update = function() if ax.released(1, 1) then while true do end end",
        ),
    );
    let repeated = record("repeated", WAIT, &plan, 4);
    assert_eq!(repeated["reason"], "work_budget");
    assert_eq!(repeated["forward"], 3);
    assert_eq!(repeated["failed_tick"], 1);
    assert_eq!(repeated["last_confirmed"], 0);
    assert_eq!(repeated["restores"], 1);
    assert_eq!(repeated["resimulated"], 0);
    assert_eq!(repeated["result"], Value::Null);
    assert!(!c.cwd.join("repeated/run.axr").exists());
    // A fractional position in a predicted win is discarded on correction.
    c.export(
        PROJECT,
        &ENTRY.replace(
            "ax.finish_match({scores = score})",
            "ax.finish_match({scores = score}) if slot == 1 then duel.x[1] += 0.5 end",
        ),
    );
    let corrected = record("fraction-corrected", WAIT, &plan, 0);
    assert_eq!(corrected["trace_sha256"], late["trace_sha256"]);
    assert_eq!(corrected["max_depth"], 2);
    let fraction = record("fraction", BOTH, &plan, 2);
    assert_eq!(fraction["failed_tick"], 1);
    assert!(
        fraction["detail"]
            .as_str()
            .unwrap()
            .contains("sample.x[1]) is not a signed 32-bit integer")
    );
    c.export(PROJECT, ENTRY);
    replay(&c, "after-fault", "", 0);

    // Window presentation must not weaken the same-build recording check.
    c.command = "window";
    c.export(PROJECT, &ENTRY.replace("+= 1", "+= 2"));
    let denied = replay(&c, "changed-window", "--local-slots 2 --mute", 2);
    assert_eq!(denied["reason"], "identity_mismatch");
    assert_eq!(denied["forward"], 0);
}

#[test]
#[ignore = "requires a desktop and GPU, no live controls"]
fn watch_corrected_pickup() {
    let mut c = Case::with_project(
        "watch",
        PROJECT,
        &ENTRY.replace(
            "local s = view.sample",
            "local s = view.sample\n        assert(s.score[1] == 0)",
        ),
    );
    c.put(
        "plan.json",
        json!({"version":1, "remote":1, "arrivals":[0,4,4,4],
        "watches":[["score",2]], "checks":[[1,[1]]]})
        .to_string(),
    );
    for (name, input, code) in [("late", WAIT, 0), ("changed", BOTH, 1)] {
        c.invoke(name, "4", &format!("{input} --record plan.json"), code);
    }
    c.command = "window";
    c.put("run.axr", fs::read(c.cwd.join("late/run.axr")).unwrap());
    let source = receipt(&c, "late");
    let seen = replay(&c, "seen", "", 0);
    for key in ["identity", "trace_sha256", "result", "attempts", "stalls"] {
        assert_eq!(seen[key], source[key], "{key}");
    }
    assert_eq!(seen["max_depth"], 2);
    let last = &seen["graphics"]["last_frame"];
    assert_eq!(last["views"], 2);
    assert_eq!(last["tick"], 3);
    assert_eq!(last["presented"], true);
    assert!(last["submission"].as_u64().unwrap() >= 2);
    // The delayed input predicted P1. Drawing that win would fail the
    // assertion, as it does when player one actually keeps holding.
    c.put("run.axr", fs::read(c.cwd.join("changed/run.axr")).unwrap());
    let wrong = replay(&c, "wrong", "--local-slots 2", 4);
    assert_eq!(wrong["phase"], "draw");
    assert_eq!(wrong["result"], Value::Null);
}

fn sample_full(
    held: u64,
    pressed: u64,
    released: u64,
    vector: [i16; 2],
    scalar: u16,
    delta: [i16; 2],
) -> [u8; Sample::BYTE_LEN] {
    Sample {
        buttons: DigitalSample {
            held,
            pressed,
            released,
        },
        vectors: [vector, [0; 2]],
        scalars: [scalar, 0],
        deltas: [delta, [0; 2]],
    }
    .to_le_bytes()
}

fn sample(held: u64, pressed: u64, released: u64) -> [u8; Sample::BYTE_LEN] {
    sample_full(held, pressed, released, [0; 2], 0, [0; 2])
}

fn branch(c: &mut Case, out: &str, replay: &str, replace: &str, exit: i32) -> Value {
    c.command = "branch";
    c.invoke_options(out, &format!("--replay {replay} --replace {replace}"), exit);
    c.command = "run";
    receipt(c, out)
}

fn branch_raw(c: &mut Case, out: &str, args: &str) -> std::process::Output {
    c.command = "branch";
    let output = c.execute(out, args);
    c.command = "run";
    output
}

fn axr(path: &Path) -> (Value, Vec<u8>) {
    let data = fs::read(path).unwrap();
    let end = data.iter().position(|&b| b == b'\n').unwrap();
    (
        serde_json::from_slice(&data[..end]).unwrap(),
        data[end + 1..].to_vec(),
    )
}

fn late_inputs() -> Vec<u8> {
    let mut data = Vec::with_capacity(183 * 2 * Sample::BYTE_LEN);
    for tick in 0..183 {
        let masks = match tick {
            0 => [(1, 1, 0); 2],
            1..=178 => [(1, 0, 0); 2],
            179 => [(0, 0, 1), (1, 0, 0)],
            180 => [(0, 0, 0), (0, 0, 1)],
            181 => [(1, 1, 0); 2],
            182 => [(0, 0, 1); 2],
            _ => unreachable!(),
        };
        for (held, pressed, released) in masks {
            data.extend_from_slice(&sample(held, pressed, released));
        }
    }
    data
}

const AXES_MANIFEST: &str = r#"contract = 1
entry = "main.luau"
actions = [["fire", "button"], ["aim", "vector"], ["strain", "scalar"], ["wheel", "delta"]]

[modes]
lab = [[2, 1, 1]]
"#;

const AXES_ENTRY: &str = r#"local s = {
    held = {0, 0}, pressed = {0, 0}, released = {0, 0},
    ax = {0, 0}, ay = {0, 0}, scalar = {0, 0}, dx = {0, 0},
}
local function update()
    for i = 1, 2 do
        local input = ax.input(i)
        if input.vectors[1][1] == 7777 then error("authored input refused") end
        s.held[i] = if input.buttons.held[1] == 1 then 1 else 0
        s.pressed[i] = if input.buttons.pressed[1] == 1 then 1 else 0
        s.released[i] = if input.buttons.released[1] == 1 then 1 else 0
        s.ax[i] = input.vectors[1][1]
        s.ay[i] = input.vectors[1][2]
        s.scalar[i] = input.scalars[1]
        s.dx[i] = input.deltas[1][1]
    end
end
local function draw() end
return {sample = s, init = function() end, update = update, draw = draw}
"#;

fn axes_fixture() -> (Vec<u8>, String) {
    type AxisRow = (u64, u64, u64, [i16; 2], u16, [i16; 2]);
    let rows: [AxisRow; 12] = [
        (1, 1, 0, [100, 200], 10, [5, -5]),
        (0, 0, 0, [0, 0], 0, [0, 0]),
        (1, 0, 0, [100, 200], 10, [0, 0]),
        (1, 1, 0, [-32767, 0], 1, [1, 1]),
        (0, 0, 1, [300, 400], 20, [-7, 7]),
        (1, 0, 0, [-1000, 2000], 2, [0, 0]),
        (0, 0, 0, [300, 400], 20, [0, 0]),
        (0, 0, 1, [0, 32767], 3, [-1, 2]),
        (1, 1, 0, [-100, -200], 65535, [32767, -32768]),
        (0, 0, 0, [-32000, 0], 40000, [0, 0]),
        (1, 0, 0, [0, 0], 0, [0, 0]),
        (1, 1, 0, [0, 32767], 65535, [0, 0]),
    ];
    let mut data = Vec::with_capacity(rows.len() * Sample::BYTE_LEN);
    for (held, pressed, released, vector, scalar, delta) in rows {
        data.extend_from_slice(&sample_full(held, pressed, released, vector, scalar, delta));
    }
    let schema = r#"{"version":1,"actions":[{"name":"fire","kind":"button"},{"name":"aim","kind":"vector"},{"name":"strain","kind":"scalar"},{"name":"wheel","kind":"delta"}]}"#;
    (data, schema.to_owned())
}

#[test]
fn branch_late_pickup_hands_tick_179_to_seat_one() {
    let mut c = Case::with_project(
        "branch-late",
        PROJECT,
        include_str!("../../examples/pickup/round.luau"),
    );
    c.put(
        "session.json",
        SESSION.replace("\"spawn_distance\":2", "\"spawn_distance\":60"),
    );
    c.put("late.bin", late_inputs());
    let arrivals: Vec<u32> = (0..183u32)
        .map(|t| if t < 179 { t } else { t.max(181) + 1 })
        .collect();
    let plan = json!({
        "version": 1, "remote": 1, "arrivals": arrivals,
        "watches": [["x", 1], ["x", 2], ["score", 1], ["score", 2], ["pickup", null], ["streak", 1], ["streak", 2]],
        "checks": [[0, [20, 140, 0, 0, 80, 0, 0]], [178, [79, 81, 0, 0, 80, 0, 0]],
            [179, [79, 80, 0, 1, 80, 0, 1]], [180, [79, 80, 0, 1, 80, 0, 1]],
            [181, [20, 140, 0, 0, 80, 0, 1]], [182, [20, 140, 0, 0, 80, 0, 1]]],
        "expected_work": {"restores": 1, "max_depth": 2, "resimulated": 2, "stalls": 1}
    });
    c.put("plan.json", plan.to_string());
    c.put(
        "expect.json",
        r#"{"version":1,"seed":2,"tick":179,"scores":[0,1]}"#,
    );
    c.invoke(
        "base",
        "183",
        "--input-schema move.json --inputs late.bin --record plan.json --expect expect.json",
        0,
    );
    let base = receipt(&c, "base");
    assert_eq!(base["result"]["tick"], 179);
    assert_eq!(base["result"]["outcome"]["values"], json!({"1": 0, "2": 1}));
    assert_eq!(
        (
            &base["restores"],
            &base["max_depth"],
            &base["resimulated"],
            &base["stalls"]
        ),
        (&json!(1), &json!(2), &json!(2), &json!(1))
    );
    c.put("base.axr", fs::read(c.cwd.join("base/run.axr")).unwrap());
    let base_hash = hash(c.cwd.join("base.axr"));
    c.put("track.json", r#"{"version":1,"slot":1,"from":179,"held":1,"changes":[[180,0],[181,1],[182,0]],"axes":[]}"#);
    let report = branch(&mut c, "branched", "base.axr", "track.json", 0);
    assert_eq!(hash(c.cwd.join("base.axr")), base_hash);
    assert_eq!(report["result"]["tick"], 179);
    assert_eq!(
        report["result"]["outcome"]["values"],
        json!({"1": 1, "2": 0})
    );
    for key in ["restores", "max_depth", "resimulated", "stalls"] {
        assert_eq!(report[key], 0, "{key}");
    }
    assert_eq!(
        report["branch"],
        json!({"label": "authored", "parent_sha256": base_hash, "track_sha256": hash(c.cwd.join("track.json")), "slot": 1, "from": 179})
    );
    assert!(
        report["identity"].get("branch").is_none()
            && report["identity"].get("parent_sha256").is_none()
    );
    let artifact = &report["artifacts"][0];
    assert_eq!(
        (artifact["path"].as_str(), artifact["complete"].as_bool()),
        (Some("run.axr"), Some(true))
    );
    assert_eq!(artifact["sha256"], hash(c.cwd.join("branched/run.axr")));
    let (old_header, old_samples) = axr(&c.cwd.join("base.axr"));
    let (new_header, new_samples) = axr(&c.cwd.join("branched/run.axr"));
    for key in ["version", "ticks", "paced", "session", "schema"] {
        assert_eq!(new_header[key], old_header[key], "{key}");
    }
    let plan = &new_header["plan"];
    assert_eq!(plan["watches"], old_header["plan"]["watches"]);
    assert_eq!(
        (
            plan["checks"].clone(),
            plan["remote"].clone(),
            plan["arrivals"].clone()
        ),
        (json!([]), Value::Null, json!([]))
    );
    assert!(
        plan.get("properties").is_none()
            && plan.get("expected_work").is_none()
            && plan.get("prediction_window").is_none()
    );
    assert_eq!(new_header["expect"], Value::Null);
    assert!(new_header.get("branch").is_none() && new_header["identity"] != old_header["identity"]);
    assert_eq!(
        new_header["work"],
        json!({"restores": 0, "max_depth": 0, "resimulated": 0, "stalls": 0})
    );
    let old_rows = old_header["rows"].as_array().unwrap();
    let new_rows = new_header["rows"].as_array().unwrap();
    assert_eq!(new_rows.len(), 184);
    assert_eq!(new_rows[..180], old_rows[..180]);
    assert_ne!(new_rows[180], old_rows[180]);
    assert_eq!(new_rows[182], json!([20, 140, 0, 0, 80, 1, 0]));
    assert_eq!(new_samples.len(), old_samples.len());
    for tick in 0..183 {
        for slot in 0..2 {
            let at = (tick * 2 + slot) * Sample::BYTE_LEN;
            if tick < 179 || slot == 1 {
                assert_eq!(
                    &new_samples[at..at + Sample::BYTE_LEN],
                    &old_samples[at..at + Sample::BYTE_LEN],
                    "tick {tick} slot {slot}"
                );
            }
        }
    }
    for (tick, expected) in [
        (179, sample(1, 0, 0)),
        (180, sample(0, 0, 1)),
        (181, sample(1, 1, 0)),
        (182, sample(0, 0, 1)),
    ] {
        let at = tick * 2 * Sample::BYTE_LEN;
        assert_eq!(&new_samples[at..at + Sample::BYTE_LEN], &expected);
    }
    c.put("run.axr", fs::read(c.cwd.join("branched/run.axr")).unwrap());
    let fresh = replay(&c, "fresh", "", 0);
    assert_eq!(
        (&fresh["identity"], &fresh["result"], &fresh["trace_sha256"]),
        (
            &report["identity"],
            &report["result"],
            &report["trace_sha256"]
        )
    );
    assert_eq!(
        replay(&c, "score", "--inspect confirmed:179 --watch score.1", 0)["inspection"]["value"],
        1
    );
}

#[test]
fn branch_axes_keep_zero_last_and_held_seams() {
    let mut c = Case::with_sources("branch-axes", AXES_MANIFEST, AXES_ENTRY, &[]);
    c.put("session.json", r#"{"version":1,"mode":"lab","player_count":2,"slots":[1,2],"teams":[1,2],"seed":2,"params":{},"starting_saves":[null,null]}"#);
    let (inputs, schema) = axes_fixture();
    c.put("axes.bin", inputs);
    c.put("axes.json", schema);
    let plan = json!({
        "version": 1, "remote": null, "arrivals": [], "checks": [],
        "watches": [["held", 1], ["pressed", 1], ["released", 1], ["ax", 1], ["ay", 1],
            ["scalar", 1], ["dx", 1], ["held", 2], ["ax", 2], ["scalar", 2], ["dx", 2]]
    });
    c.put("axes-plan.json", plan.to_string());
    c.invoke(
        "base",
        "6",
        "--input-schema axes.json --inputs axes.bin --record axes-plan.json",
        0,
    );
    c.put(
        "axes-base.axr",
        fs::read(c.cwd.join("base/run.axr")).unwrap(),
    );
    let base_hash = hash(c.cwd.join("axes-base.axr"));
    let (base_header, base_samples) = axr(&c.cwd.join("axes-base.axr"));

    c.put("last.json", r#"{"version":1,"slot":1,"from":5,"held":1,"changes":[],"axes":[[5,"aim",[1234,-5678]],[5,"strain",4321],[5,"wheel",[-100,200]]]}"#);
    let last = branch(&mut c, "last", "axes-base.axr", "last.json", 0);
    assert_eq!(
        (
            last["branch"]["slot"].as_u64(),
            last["branch"]["from"].as_u64()
        ),
        (Some(1), Some(5))
    );
    let (last_header, last_samples) = axr(&c.cwd.join("last/run.axr"));
    assert_eq!(last_samples.len(), base_samples.len());
    for tick in 0..6 {
        for slot in 0..2 {
            let at = (tick * 2 + slot) * Sample::BYTE_LEN;
            if tick < 5 || slot == 1 {
                assert_eq!(
                    &last_samples[at..at + Sample::BYTE_LEN],
                    &base_samples[at..at + Sample::BYTE_LEN]
                );
            }
        }
    }
    let at = 5 * 2 * Sample::BYTE_LEN;
    assert_eq!(
        &last_samples[at..at + Sample::BYTE_LEN],
        &sample_full(1, 0, 0, [1234, -5678], 4321, [-100, 200])
    );
    assert_eq!(
        last_header["rows"].as_array().unwrap()[..6],
        base_header["rows"].as_array().unwrap()[..6]
    );
    assert_eq!(
        last_header["rows"][6],
        json!([1, 0, 0, 1234, -5678, 4321, -100, 1, 0, 65535, 0])
    );
    assert_eq!(hash(c.cwd.join("axes-base.axr")), base_hash);

    c.put("zero.json", r#"{"version":1,"slot":2,"from":0,"held":1,"changes":[[2,0],[4,1]],"axes":[[0,"aim",[0,32767]],[1,"strain",65535],[1,"wheel",[32767,0]],[3,"aim",[0,0]]]}"#);
    let zero = branch(&mut c, "zero", "axes-base.axr", "zero.json", 0);
    assert_eq!(
        (
            zero["branch"]["slot"].as_u64(),
            zero["branch"]["from"].as_u64()
        ),
        (Some(2), Some(0))
    );
    let (zero_header, zero_samples) = axr(&c.cwd.join("zero/run.axr"));
    for tick in 0..6 {
        let slot1 = tick * 2 * Sample::BYTE_LEN;
        assert_eq!(
            &zero_samples[slot1..slot1 + Sample::BYTE_LEN],
            &base_samples[slot1..slot1 + Sample::BYTE_LEN]
        );
    }
    let expected = [
        sample_full(1, 1, 0, [0, 32767], 0, [0, 0]),
        sample_full(1, 0, 0, [0, 32767], 65535, [32767, 0]),
        sample_full(0, 0, 1, [0, 32767], 65535, [0, 0]),
        sample_full(0, 0, 0, [0, 0], 65535, [0, 0]),
        sample_full(1, 1, 0, [0, 0], 65535, [0, 0]),
        sample_full(1, 0, 0, [0, 0], 65535, [0, 0]),
    ];
    for (tick, want) in expected.iter().enumerate() {
        let at = (tick * 2 + 1) * Sample::BYTE_LEN;
        assert_eq!(
            &zero_samples[at..at + Sample::BYTE_LEN],
            want,
            "tick {tick}"
        );
    }
    assert_eq!(
        zero_header["rows"].as_array().unwrap()[..1],
        base_header["rows"].as_array().unwrap()[..1]
    );
    assert_eq!(
        zero_header["rows"][1],
        json!([1, 1, 0, 100, 200, 10, 5, 1, 0, 0, 0])
    );
    assert_eq!(hash(c.cwd.join("axes-base.axr")), base_hash);

    let bad = [
        (
            "shape",
            r#"{"version":1,"slot":1,"from":1,"held":0,"axes":[[1,"aim",1]]}"#,
        ),
        (
            "unknown",
            r#"{"version":1,"slot":1,"from":1,"held":0,"axes":[[1,"jump",0]]}"#,
        ),
        (
            "disk",
            r#"{"version":1,"slot":1,"from":1,"held":0,"axes":[[1,"aim",[32767,32767]]]}"#,
        ),
        (
            "duplicate",
            r#"{"version":1,"slot":1,"from":1,"held":0,"axes":[[1,"aim",[1,0]],[1,"aim",[0,1]]]}"#,
        ),
        (
            "before",
            r#"{"version":1,"slot":1,"from":2,"held":0,"axes":[[1,"aim",[1,0]]]}"#,
        ),
    ];
    for (name, track) in bad {
        c.put("bad.json", track);
        let out = format!("bad-{name}");
        let report = branch(&mut c, &out, "axes-base.axr", "bad.json", 2);
        assert_eq!(report["reason"], "invalid_schedule", "{name}");
        assert_eq!(report["initialized"], false, "{name}");
        let dir = c.cwd.join(&out);
        assert!(
            !dir.join("run.axr").exists() && !dir.join("run.axr.partial").exists(),
            "{name}"
        );
        assert_eq!(dir.read_dir().unwrap().count(), 1, "{name}");
        assert_eq!(hash(c.cwd.join("axes-base.axr")), base_hash, "{name}");
    }

    c.put(
        "fault.json",
        r#"{"version":1,"slot":1,"from":0,"held":0,"axes":[[0,"aim",[7777,0]]]}"#,
    );
    let fault = branch(&mut c, "fault", "axes-base.axr", "fault.json", 4);
    assert_eq!(
        (&fault["partial"], &fault["result"]),
        (&json!(true), &Value::Null)
    );
    let fault_dir = c.cwd.join("fault");
    assert!(!fault_dir.join("run.axr").exists() && !fault_dir.join("run.axr.partial").exists());
    assert_eq!(fault_dir.read_dir().unwrap().count(), 1);
    assert_eq!(hash(c.cwd.join("axes-base.axr")), base_hash);
    let recovered = branch(&mut c, "recovered", "axes-base.axr", "last.json", 0);
    assert_eq!(recovered["status"], "ok");
    c.put(
        "run.axr",
        fs::read(c.cwd.join("recovered/run.axr")).unwrap(),
    );
    let fresh = replay(&c, "fresh-axes", "", 0);
    assert_eq!(
        (&fresh["identity"], &fresh["trace_sha256"]),
        (&recovered["identity"], &recovered["trace_sha256"])
    );
}

#[test]
fn branch_nonfirst_seat_reads_the_previous_tick_held_mask() {
    let actions: Vec<String> = (1..=64)
        .map(|i| format!("[\"b{i}\", \"button\"]"))
        .collect();
    let manifest = format!(
        "contract = 1\nentry = \"main.luau\"\nactions = [{}]\n\n[modes]\nlab = [[16]]\n",
        actions.join(", ")
    );
    let schema = json!({"version": 1, "actions": (1..=64).map(|i| json!({"name": format!("b{i}"), "kind": "button"})).collect::<Vec<_>>()}).to_string();
    let entry = r#"local s = { high = 0, low = 0, presses = 0 }
local function update()
    if ax.held(16, 64) then s.high += 1 end
    if ax.held(16, 1) then s.low += 1 end
    if ax.pressed(16, 64) then s.presses += 1 end
end
local function draw() end
return {sample = s, init = function() end, update = update, draw = draw}
"#;
    let mut c = Case::with_sources("branch-wide", &manifest, entry, &[]);
    c.put(
        "session.json",
        json!({
            "version": 1, "mode": "lab", "player_count": 16,
            "slots": (1..=16).collect::<Vec<_>>(), "teams": vec![Value::Null; 16],
            "seed": 2, "params": {}, "starting_saves": vec![Value::Null; 16]
        })
        .to_string(),
    );
    c.put("buttons.json", schema);
    let high = 1u64 << 63;
    let mut inputs = Vec::with_capacity(6 * 16 * Sample::BYTE_LEN);
    for tick in 0..6u64 {
        for seat in 0..16u64 {
            let bytes = if seat == 15 && tick == 1 {
                sample(high, high, 0)
            } else {
                let bit = 1u64 << ((seat + tick * 3 + 1) % 64);
                sample(0, bit, bit)
            };
            inputs.extend_from_slice(&bytes);
        }
    }
    c.put("inputs.bin", inputs);
    c.put("plan.json", r#"{"version":1,"remote":null,"arrivals":[],"watches":[["high",null],["low",null],["presses",null]],"checks":[]}"#);
    c.invoke(
        "base",
        "6",
        "--input-schema buttons.json --inputs inputs.bin --record plan.json",
        0,
    );
    c.put("base.axr", fs::read(c.cwd.join("base/run.axr")).unwrap());
    let base_hash = hash(c.cwd.join("base.axr"));
    let (base_header, base_samples) = axr(&c.cwd.join("base.axr"));
    c.put("wide.json", r#"{"version":1,"slot":16,"from":2,"held":18446744073709551615,"changes":[[3,9223372036854775808],[5,0]]}"#);
    let report = branch(&mut c, "wide", "base.axr", "wide.json", 0);
    assert_eq!(hash(c.cwd.join("base.axr")), base_hash);
    let (new_header, new_samples) = axr(&c.cwd.join("wide/run.axr"));
    assert_eq!(new_header["rows"].as_array().unwrap()[6], json!([4, 1, 1]));
    assert_eq!(
        new_header["rows"].as_array().unwrap()[..3],
        base_header["rows"].as_array().unwrap()[..3]
    );
    for tick in 0..6 {
        for seat in 0..16 {
            let at = (tick * 16 + seat) * Sample::BYTE_LEN;
            if tick < 2 || seat != 15 {
                assert_eq!(
                    &new_samples[at..at + Sample::BYTE_LEN],
                    &base_samples[at..at + Sample::BYTE_LEN],
                    "tick {tick} seat {seat}"
                );
            }
        }
    }
    let low = !high;
    for (tick, expected) in [
        (2, sample(u64::MAX, low, 0)),
        (3, sample(high, 0, low)),
        (4, sample(high, 0, 0)),
        (5, sample(0, 0, high)),
    ] {
        let at = (tick * 16 + 15) * Sample::BYTE_LEN;
        assert_eq!(
            &new_samples[at..at + Sample::BYTE_LEN],
            &expected,
            "tick {tick}"
        );
    }
    c.put("run.axr", fs::read(c.cwd.join("wide/run.axr")).unwrap());
    assert_eq!(
        replay(&c, "fresh-wide", "", 0)["identity"],
        report["identity"]
    );
}

#[test]
fn branch_rejects_stale_source_and_bad_tracks() {
    let mut c = Case::new("branch-refuse");
    c.put("plan.json", r#"{"version":1,"remote":null,"arrivals":[],"watches":[["x",1],["x",2]],"checks":[],"expected_work":{"restores":0,"max_depth":0,"resimulated":0,"stalls":0}}"#);
    c.invoke("base", "4", &format!("{BOTH} --record plan.json"), 0);
    c.put("base.axr", fs::read(c.cwd.join("base/run.axr")).unwrap());
    let base_hash = hash(c.cwd.join("base.axr"));
    let original = fs::read(c.cwd.join("base.axr")).unwrap();
    let end = original.iter().position(|&b| b == b'\n').unwrap();
    let header = String::from_utf8(original[..end].to_vec()).unwrap();
    let samples = &original[end + 1..];
    let parsed: Value = serde_json::from_str(&header).unwrap();
    c.put("track.json", r#"{"version":1,"slot":1,"from":1,"held":0}"#);

    let mut rows = parsed["rows"].as_array().unwrap().clone();
    rows[0][0] = json!(if rows[0][0].as_i64().unwrap() == 999 {
        998
    } else {
        999
    });
    let stale = header.replacen(
        &parsed["rows"].to_string(),
        &serde_json::to_string(&rows).unwrap(),
        1,
    );
    let mut stale_bytes = stale.into_bytes();
    stale_bytes.push(b'\n');
    stale_bytes.extend_from_slice(samples);
    c.put("stale.axr", stale_bytes);
    let stale_report = branch(&mut c, "stale", "stale.axr", "track.json", 1);
    assert_eq!(stale_report["first_difference"]["tick"], -1);
    assert_eq!(stale_report["first_difference"]["watch"], "x.1");
    assert_eq!(stale_report["first_difference"]["expected"], rows[0][0]);
    assert!(!c.cwd.join("stale/run.axr").exists());

    let needle = "\"rom_sha256\":\"";
    let at = header.find(needle).unwrap() + needle.len();
    let mut changed = header.clone().into_bytes();
    changed[at] = if changed[at] == b'0' { b'1' } else { b'0' };
    changed.push(b'\n');
    changed.extend_from_slice(samples);
    c.put("identity.axr", changed);
    let identity = branch(&mut c, "identity", "identity.axr", "track.json", 2);
    assert_eq!(identity["reason"], "identity_mismatch");
    assert!(!c.cwd.join("identity/run.axr").exists());

    let bad = [
        (
            "json",
            r#"{"version":1,"slot":1,"from":1,"held":0"#,
            "invalid_json",
        ),
        (
            "duplicate",
            r#"{"version":1,"slot":1,"from":1,"held":0,"held":0}"#,
            "invalid_json",
        ),
        (
            "unknown",
            r#"{"version":1,"slot":1,"from":1,"held":0,"other":1}"#,
            "invalid_json",
        ),
        (
            "version",
            r#"{"version":2,"slot":1,"from":1,"held":0}"#,
            "invalid_schedule",
        ),
        (
            "seat",
            r#"{"version":1,"slot":3,"from":1,"held":0}"#,
            "invalid_schedule",
        ),
        (
            "from",
            r#"{"version":1,"slot":1,"from":4,"held":0}"#,
            "invalid_schedule",
        ),
        (
            "mask",
            r#"{"version":1,"slot":1,"from":1,"held":2}"#,
            "invalid_schedule",
        ),
        (
            "changes",
            r#"{"version":1,"slot":1,"from":1,"held":0,"changes":[[2,0],[2,1]]}"#,
            "invalid_schedule",
        ),
        (
            "axis",
            r#"{"version":1,"slot":1,"from":1,"held":0,"axes":[[1,"jump",0]]}"#,
            "invalid_schedule",
        ),
    ];
    for (name, body, reason) in bad {
        c.put("bad.json", body);
        let out = format!("bad-{name}");
        let report = branch(&mut c, &out, "base.axr", "bad.json", 2);
        assert_eq!(
            (&report["reason"], &report["initialized"]),
            (&json!(reason), &json!(false)),
            "{name}"
        );
        let dir = c.cwd.join(&out);
        assert!(
            !dir.join("run.axr").exists() && !dir.join("run.axr.partial").exists(),
            "{name}"
        );
        assert_eq!(dir.read_dir().unwrap().count(), 1, "{name}");
        assert_eq!(hash(c.cwd.join("base.axr")), base_hash, "{name}");
    }

    let missing = branch_raw(&mut c, "missing", "--replay base.axr");
    assert_eq!(missing.status.code(), Some(2));
    assert!(!c.cwd.join("missing/run.axr").exists());
    let taken = c.cwd.join("taken");
    fs::create_dir(&taken).unwrap();
    fs::write(taken.join("keep.txt"), b"keep").unwrap();
    let existing = branch_raw(&mut c, "taken", "--replay base.axr --replace track.json");
    assert_ne!(existing.status.code(), Some(0));
    assert_eq!(
        (
            fs::read(taken.join("keep.txt")).unwrap(),
            taken.read_dir().unwrap().count()
        ),
        (b"keep".to_vec(), 1)
    );

    c.export(PROJECT, &ENTRY.replace("+= 1", "+= 2"));
    let wrong = branch(&mut c, "wrong-rom", "base.axr", "track.json", 2);
    assert_eq!(wrong["reason"], "identity_mismatch");
    assert!(
        wrong["detail"]
            .as_str()
            .unwrap()
            .contains("rom_sha256 recorded")
    );
    assert!(!c.cwd.join("wrong-rom/run.axr").exists());
}

#[test]
#[ignore = "requires a paced replay window for a real-time re-export"]
fn branch_rejects_a_cartridge_changed_between_passes() {
    let c = Case::new("branch-cart-swap");
    c.put("long.bin", vec![0u8; 480 * 2 * Sample::BYTE_LEN]);
    c.put(
        "plan.json",
        r#"{"version":1,"remote":null,"arrivals":[],"watches":[],"checks":[]}"#,
    );
    c.invoke(
        "base",
        "480",
        "--input-schema move.json --inputs long.bin --record plan.json --paced",
        0,
    );
    let original = fs::read(c.cwd.join("game.axrom")).unwrap();
    c.put("base.axr", fs::read(c.cwd.join("base/run.axr")).unwrap());
    c.export(PROJECT, &ENTRY.replace("+= 1", "+= 2"));
    let alternate = fs::read(c.cwd.join("game.axrom")).unwrap();
    assert_ne!(alternate, original);
    c.put("game.axrom", &original);
    c.put("track.json", r#"{"version":1,"slot":1,"from":0,"held":0}"#);
    let child = Command::new(CONSOLE)
        .current_dir(&c.cwd)
        .args([
            "branch",
            "game.axrom",
            "--replay",
            "base.axr",
            "--replace",
            "track.json",
            "--out",
            "raced",
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1500));
    c.put("game.axrom", &alternate);
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let report = receipt(&c, "raced");
    assert_eq!(
        (&report["reason"], &report["field"], &report["partial"]),
        (&json!("changed_rom"), &json!("rom"), &json!(true))
    );
    assert_eq!(
        (
            &report["initialized"],
            &report["forward"],
            &report["artifacts"]
        ),
        (&json!(false), &json!(0), &json!([]))
    );
    assert!(
        report["detail"]
            .as_str()
            .unwrap()
            .contains("Verified rom_sha256")
    );
    let dir = c.cwd.join("raced");
    assert!(!dir.join("run.axr").exists() && !dir.join("run.axr.partial").exists());
    assert_eq!(dir.read_dir().unwrap().count(), 1);
}

fn failure_run(
    c: &mut Case,
    command: &'static str,
    out: &str,
    args: &str,
) -> (Value, std::process::Output) {
    c.command = command;
    let output = c.execute(out, args);
    c.command = "run";
    assert_eq!(output.status.code(), Some(4), "{out}: {output:?}");
    assert!(output.stdout.is_empty() && output.stderr.len() <= 4096);
    let report = receipt(c, out);
    assert_eq!(report["exit"], 4, "{out}: {report}");
    (report, output)
}

fn paired_failure(
    c: &mut Case,
    command: &'static str,
    out: &str,
    args: &str,
) -> (Value, std::process::Output) {
    let flag = format!("--devkit-out={}", env!("AX_BUILD_PAIR"));
    let mut child = Command::new(CONSOLE)
        .current_dir(&c.cwd)
        .args([command, "game.axrom"])
        .args(args.split_ascii_whitespace())
        .args([&flag, out])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        let _ = stdin.write_all(&[1]);
    }
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(4), "{out}: {output:?}");
    assert!(output.stdout.is_empty() && output.stderr.len() <= 4096);
    let report = receipt(c, out);
    assert_eq!(report["exit"], 4, "{out}: {report}");
    (report, output)
}

fn failure_policy(report: &Value) -> Value {
    json!({
        "exit": report["exit"], "status": report["status"], "reason": report["reason"],
        "field": report["field"], "phase": report["phase"], "failed_tick": report["failed_tick"],
        "partial": report["partial"], "initialized": report["initialized"],
        "forward": report["forward"], "last_confirmed": report["last_confirmed"],
        "attempts": report["attempts"], "restores": report["restores"],
        "max_depth": report["max_depth"], "resimulated": report["resimulated"],
        "stalls": report["stalls"], "result": report["result"],
        "artifacts": report["artifacts"], "detail": report["detail"],
        "game_line": report.get("game_line").cloned().unwrap_or(Value::Null)
    })
}

fn only_report(c: &Case, name: &str) -> String {
    let dir = c.cwd.join(name);
    assert!(!dir.join("run.axr").exists() && !dir.join("run.axr.partial").exists());
    assert_eq!(dir.read_dir().unwrap().count(), 1, "{name}");
    fs::read_to_string(dir.join("report.json")).unwrap()
}

#[test]
fn branch_parent_failure_matches_ordinary_and_child_policy() {
    use sha2::{Digest, Sha256};

    let manifest = r#"contract = 1
entry = "main.luau"
actions = [["fire", "button"]]

[modes]
solo = [[1]]
"#;
    let entry = r#"local function update()
    if ax.pressed(1, 1) then error("synthetic update failure") end
end
return {sample = {}, init = function() end, update = update, draw = function() end}
"#;
    let mut c = Case::with_sources("replay-failure-policy", manifest, entry, &[]);
    c.put("session.json", r#"{"version":1,"mode":"solo","player_count":1,"slots":[1],"teams":[null],"seed":2,"params":{},"starting_saves":[null]}"#);
    c.put(
        "fire.json",
        r#"{"version":1,"actions":[{"name":"fire","kind":"button"}]}"#,
    );
    c.put(
        "plan.json",
        r#"{"version":1,"remote":null,"arrivals":[],"watches":[],"checks":[]}"#,
    );
    c.put("neutral.bin", vec![0u8; 2 * Sample::BYTE_LEN]);
    c.invoke(
        "base",
        "2",
        "--input-schema fire.json --inputs neutral.bin --record plan.json",
        0,
    );
    let base = fs::read(c.cwd.join("base/run.axr")).unwrap();
    let end = base.iter().position(|&b| b == b'\n').unwrap();
    let header = String::from_utf8(base[..end].to_vec()).unwrap();
    let parsed: Value = serde_json::from_str(&header).unwrap();
    let old_digest = parsed["identity"]["inputs_sha256"].as_str().unwrap();
    let mut pressed = Vec::with_capacity(2 * Sample::BYTE_LEN);
    pressed.extend_from_slice(&sample(0, 0, 0));
    pressed.extend_from_slice(&sample(1, 1, 0));
    let new_digest = format!("{:x}", Sha256::digest(&pressed));
    assert_eq!(header.matches(old_digest).count(), 1);
    let mut parent = header.replace(old_digest, &new_digest).into_bytes();
    parent.push(b'\n');
    parent.extend_from_slice(&pressed);
    c.put("parent.axr", parent);
    c.put("base.axr", base);
    c.put("hold.json", r#"{"version":1,"slot":1,"from":0,"held":0}"#);
    c.put("press.json", r#"{"version":1,"slot":1,"from":1,"held":1}"#);

    let runs = [
        ("ordinary", "run", "--replay parent.axr"),
        (
            "parent-branch",
            "branch",
            "--replay parent.axr --replace hold.json",
        ),
        (
            "child-branch",
            "branch",
            "--replay base.axr --replace press.json",
        ),
    ];
    let mut standalone = Vec::new();
    for (name, command, args) in runs {
        let (report, output) = failure_run(&mut c, command, name, args);
        assert_eq!(report["identity"]["inputs_sha256"], new_digest, "{name}");
        assert_eq!(report["status"], "guest_fault", "{name}");
        assert_eq!(report["reason"], "guest_error", "{name}");
        assert_eq!(report["phase"], "update", "{name}");
        assert_eq!(report["failed_tick"], 1, "{name}");
        assert_eq!(report["partial"], true, "{name}");
        assert_eq!(report["result"], Value::Null, "{name}");
        assert_eq!(report["artifacts"], json!([]), "{name}");
        assert!(report.get("game_line").is_none(), "{name}: {report}");
        assert!(report["detail"].is_null(), "{name}: {report}");
        let raw = only_report(&c, name);
        assert!(!raw.contains("synthetic update failure"), "{name}");
        assert!(
            !String::from_utf8_lossy(&output.stderr).contains("synthetic update failure"),
            "{name}"
        );
        standalone.push(report);
    }
    let policy = failure_policy(&standalone[0]);
    assert_eq!(failure_policy(&standalone[1]), policy);
    assert_eq!(failure_policy(&standalone[2]), policy);

    let mut paired = Vec::new();
    for (name, command, args) in [
        ("ordinary-paired", "run", "--replay parent.axr"),
        (
            "parent-branch-paired",
            "branch",
            "--replay parent.axr --replace hold.json",
        ),
        (
            "child-branch-paired",
            "branch",
            "--replay base.axr --replace press.json",
        ),
    ] {
        let (report, output) = paired_failure(&mut c, command, name, args);
        assert_eq!(report["status"], "guest_fault", "{name}");
        assert_eq!(report["reason"], "guest_error", "{name}");
        assert_eq!(report["phase"], "update", "{name}");
        assert_eq!(report["failed_tick"], 1, "{name}");
        assert_eq!(report["result"], Value::Null, "{name}");
        assert_eq!(report["artifacts"], json!([]), "{name}");
        assert!(report["game_line"].is_u64(), "{name}: {report}");
        assert!(
            report["detail"]
                .as_str()
                .is_some_and(|detail| detail.contains("synthetic update failure")),
            "{name}: {report}"
        );
        assert!(output.stderr.len() <= 4096 && output.stdout.is_empty());
        only_report(&c, name);
        paired.push(report);
    }
    let paired_policy = failure_policy(&paired[0]);
    assert_eq!(failure_policy(&paired[1]), paired_policy);
    assert_eq!(failure_policy(&paired[2]), paired_policy);
}

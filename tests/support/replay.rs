use super::*;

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

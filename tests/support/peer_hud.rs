use super::*;

fn round(distance: usize, entry: &str) -> TempDir {
    let receipts = prepare_inputs();
    let root = receipts.path();
    let author = root.join("author");
    fs::create_dir(&author).unwrap();
    let devkit = |args: [&str; 3]| {
        let output = Command::new(env!("CARGO_BIN_EXE_ax-devkit"))
            .current_dir(&author)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
    };
    devkit(["copy", "pickup", "source"]);
    let path = author.join("source/main.luau");
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        include_str!("../../examples/pickup/round.luau")
    );
    fs::write(path, entry).unwrap();
    devkit(["export", "source", "pickup.axrom"]);
    fs::rename(author.join("pickup.axrom"), root.join("pickup.axrom")).unwrap();
    fs::copy(root.join("actions.json"), root.join("schema.json")).unwrap();
    let session = root.join("duel.json");
    let mut context: Value = serde_json::from_slice(&fs::read(&session).unwrap()).unwrap();
    context["params"]["spawn_distance"] = json!(distance);
    fs::write(session, context.to_string()).unwrap();
    let contact = distance * 3 - 1;
    for (name, end) in [("hold", contact + 3), ("release", contact)] {
        let mut bytes = vec![0; (contact + 3) * 44];
        for (tick, row) in bytes.chunks_exact_mut(44).enumerate() {
            row[0] = u8::from(tick < end);
            row[8] = u8::from(tick == 0);
            row[16] = u8::from(tick == end);
        }
        fs::write(root.join(format!("{name}.bin")), bytes).unwrap();
    }
    receipts
}

fn play(
    root: &Path,
    ticks: usize,
    release: bool,
    late: bool,
    swap: bool,
    options: &[&str],
) -> [Value; 2] {
    let contact = ticks - 3;
    let launch = |id, first| {
        let name = format!(
            "{}-{release}-{late}-{swap}-{id}",
            options.first().unwrap_or(&"cpu").trim_start_matches('-')
        );
        Console::with_options(
            root,
            &name,
            ["--bind", "0"],
            "duel.json",
            if first && release {
                "release.bin"
            } else {
                "hold.bin"
            },
            (ticks, late.then_some(contact)),
            options,
        )
    };
    let reports = finish_pair(launch('a', !swap), launch('b', swap), [0, 0], swap, [0; 2]);
    for r in &reports {
        let peer = &r["peer"];
        assert_eq!(r["forward"], ticks);
        assert_eq!(r["last_confirmed"], ticks - 1);
        assert_eq!(peer["publications"], 1);
        assert_eq!(r["result"]["tick"], contact);
        assert_eq!(
            r["result"]["outcome"]["values"],
            if release {
                json!({"1":0,"2":2})
            } else {
                json!({"1":2,"2":0})
            }
        );
        for field in ["restores", "max_depth", "resimulated"] {
            assert_eq!(r[field], u8::from(late && release && peer["slot"] == 2));
        }
        if options == ["--no-draw"] {
            assert_eq!(peer["trace_sha256"], Value::Null);
            assert_eq!(peer["confirmed"], json!([]));
            assert_eq!(peer["prediction"], Value::Null);
            continue;
        }
        if late {
            assert_eq!(peer["prediction"]["confirmed"], contact - 1);
            assert_eq!(peer["prediction"]["publications"], 0);
        }
        assert_eq!(peer["confirmed"], json!([[], [], [], [], [], [], [], []]));
        assert_eq!(peer["hud_trace"]["rows"], ticks);
        // Spectator: 18 quads before contact, then 28 including the streak mark.
        assert_eq!(peer["hud_trace"]["quads"], contact * 18 + 3 * 28);
        assert_eq!(peer["hud_trace"]["sha256"].as_str().unwrap().len(), 64);
        assert_eq!(
            peer["trace_sha256"],
            format!("{:x}", Sha256::digest("[]".repeat(ticks)))
        );
        println!(
            "scores={} rectangles={} hud={}",
            r["result"]["outcome"]["values"], peer["trace_sha256"], peer["hud_trace"]
        );
    }
    assert_eq!(
        reports[0]["peer"]["hud_trace"],
        reports[1]["peer"]["hud_trace"]
    );
    reports
}

fn edited() -> String {
    include_str!("../../examples/pickup/round.luau").replace("local reward = 1", "local reward = 2")
}

#[test]
fn lost_final_exchange() {
    let entry = edited()
        .replace(
            "local function update()",
            "local function update() duel.n = (duel.n or 0) + 1",
        )
        .replace(
            "local s = view.sample",
            "local s = view.sample assert(s.n ~= 8)",
        );
    let dir = round(2, &entry);
    let launch = |name, options: &[&str]| {
        Console::with_options(
            dir.path(),
            name,
            ["--bind", "0"],
            "duel.json",
            "hold.bin",
            (8, None),
            options,
        )
    };
    let [draw, other] = finish_pair(
        launch("draw", &[]),
        launch("silent", &["--no-draw"]),
        [0, 0],
        false,
        [4, 5],
    );
    assert_eq!(draw["phase"], "draw");
    assert_eq!(other["phase"], "complete");
    assert!(matches!(
        other["reason"].as_str(),
        Some("peer_io" | "peer_timeout")
    ));
    for r in [draw, other] {
        assert_eq!(r["last_confirmed"], 7);
        assert_eq!(r["peer"]["publications"], 1);
        assert_eq!(r["result"], Value::Null);
    }
    // The identical cart and recordings still finish on a fresh pair.
    play(dir.path(), 8, false, false, false, &["--no-draw"]);
}

#[test]
fn paced_release() {
    // Contact at tick 17. Neither Console sees the other seat until it has
    // sent tick 18. This reaches the prediction limit without a timed sleep.
    let dir = round(6, &edited());
    let root = dir.path();
    let straight = play(root, 20, true, false, false, &[]);
    let mut pair = ["release.bin", "hold.bin"].map(|seat| {
        Console::with_options(
            root,
            &format!("paced-{seat}"),
            ["--bind", "0"],
            "duel.json",
            seat,
            (20, None),
            &["--paced"],
        )
    });
    let key = ticket();
    let sockets = [0, 1].map(|i| {
        let socket = UdpSocket::bind((LOCAL, 0)).unwrap();
        socket.connect((LOCAL, pair[i].port())).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(6)))
            .unwrap();
        pair[i].provision(
            i as u8,
            i as u8 + 1,
            socket.local_addr().unwrap().port(),
            &key,
        );
        socket
    });
    // Offer, Ready, Loaded, the withheld inputs, last input, Done. Forward only
    // exact opaque datagrams between these two private loopback endpoints.
    for count in [1, 1, 1, 19, 1, 1] {
        let mut held = Vec::new();
        for _ in 0..count {
            for i in [0, 1] {
                let mut bytes = [0; 512];
                let n = sockets[i].recv(&mut bytes).unwrap();
                held.push((&sockets[1 - i], bytes[..n].to_vec()));
            }
        }
        for (to, bytes) in held {
            assert_eq!(to.send(&bytes).unwrap(), bytes.len());
        }
    }
    for (console, reference) in pair.iter_mut().zip(straight) {
        let r = console.finish(0);
        assert_eq!(r["last_confirmed"], 19);
        assert_eq!(r["max_depth"], 18);
        assert_eq!(r["peer"]["peak_unconfirmed"], 18);
        assert_eq!(r["result"], reference["result"]);
        for field in [
            "publications",
            "hud_trace",
            "trace_sha256",
            "sent_bytes",
            "received_bytes",
        ] {
            assert_eq!(r["peer"][field], reference["peer"][field], "{field}");
        }
    }
}

#[test]
fn confirmed_round() {
    let entry = edited();
    let root = round(60, &entry);
    let held = play(root.path(), 182, false, false, false, &[]);
    let straight = play(root.path(), 182, true, false, false, &[]);
    let correct = &straight[0]["peer"]["hud_trace"];
    assert_ne!(correct["sha256"], held[0]["peer"]["hud_trace"]["sha256"]);
    let swapped = play(root.path(), 182, true, false, true, &[]);
    assert_eq!(&swapped[0]["peer"]["hud_trace"], correct);
    for swap in [false, true] {
        let late = play(root.path(), 182, true, true, swap, &[]);
        assert_eq!(&late[0]["peer"]["hud_trace"], correct);
    }
    let unchanged = play(root.path(), 182, false, true, false, &[]);
    play(root.path(), 182, true, true, false, &["--no-draw"]);
    assert_eq!(
        unchanged[0]["peer"]["hud_trace"],
        held[0]["peer"]["hud_trace"]
    );

    // Only change the winning digit. A different ROM with identical commands
    // must still compare equal; neither ROM nor inputs are the observation.
    for (digits, visible) in [(r#""0", "1", "1""#, true), (r#""0", "1", ("2")"#, false)] {
        let variant = round(60, &entry.replace(r#""0", "1", "2""#, digits));
        let other = play(variant.path(), 182, true, false, false, &[]);
        for (a, b) in straight.iter().zip(other) {
            assert_ne!(a["identity"]["rom_sha256"], b["identity"]["rom_sha256"]);
            assert_eq!(
                a["identity"]["inputs_sha256"],
                b["identity"]["inputs_sha256"]
            );
            assert_eq!(a["result"], b["result"]);
            assert_eq!(
                correct["sha256"] != b["peer"]["hud_trace"]["sha256"],
                visible
            );
        }
    }
}

#[test]
#[ignore = "requires an offscreen graphics adapter"]
fn texture_round() {
    let root = round(2, &edited());
    let cpu = play(root.path(), 8, true, false, false, &[]);
    let texture = &["--check-texture"];
    let held = play(root.path(), 8, false, false, false, texture);
    let straight = play(root.path(), 8, true, false, false, texture);
    let late = play(root.path(), 8, true, true, false, texture);
    for (a, b) in straight.iter().zip(late) {
        for r in [a, &b] {
            assert_eq!(r["peer"]["hud_trace"], cpu[0]["peer"]["hud_trace"]);
        }
        let frames = b["artifacts"].as_array().unwrap();
        assert_eq!(frames.len(), 17);
        assert_eq!(frames[10]["frame"]["predicted"], true);
        if b["peer"]["slot"] == 2 {
            assert_eq!(frames[10]["sha256"], held[1]["artifacts"][10]["sha256"]);
        }
        assert_eq!(
            frames[10]["sha256"] != frames[12]["sha256"],
            b["peer"]["slot"] == 2
        );
        for (index, tick) in [(12, 5), (13, 6)] {
            assert_eq!(frames[index]["frame"]["tick"], tick);
            assert_eq!(frames[index]["frame"]["predicted"], false);
            assert_eq!(frames[index]["sha256"], a["artifacts"][tick * 2]["sha256"]);
        }
    }
}

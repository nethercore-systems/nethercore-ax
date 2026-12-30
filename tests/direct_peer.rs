//! Two production Consoles. Each receives only its own action stream. The parent
//! distributes ephemeral tickets. The paced delay test also holds unopened
//! packets in order. Only the Consoles run Game or determine a result.
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    net::{Ipv4Addr, UdpSocket},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

#[path = "support/peer_hud.rs"]
mod peer_hud;
#[path = "support/rollback_presentation.rs"]
mod rollback_presentation;

const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;
const WAIT: Duration = Duration::from_secs(30);

struct Console {
    child: Child,
    dir: PathBuf,
    start: Instant,
}
impl Drop for Console {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
impl Console {
    fn launch(root: &Path, name: &str, port: u16, session: &str, input: &str, late: bool) -> Self {
        Self::with_options(
            root,
            name,
            ["--bind", &port.to_string()],
            session,
            input,
            (4, late.then_some(1)),
            &[],
        )
    }
    fn with_options(
        root: &Path,
        name: &str,
        link: [&str; 2],
        session: &str,
        input: &str,
        (ticks, late): (usize, Option<usize>),
        options: &[&str],
    ) -> Self {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ax-console"));
        cmd.stdin(Stdio::piped())
            .args([
                "peer",
                "pickup.axrom",
                "--session",
                session,
                "--ticks",
                &ticks.to_string(),
                "--input-schema",
                "actions.json",
                "--inputs",
                input,
            ])
            .args(link);
        if let Some(tick) = late {
            cmd.args(["--late", &tick.to_string()]);
        }
        Self::spawn(root, name, cmd.args(options))
    }
    fn spawn(root: &Path, name: &str, cmd: &mut Command) -> Self {
        let start = Instant::now();
        let child = cmd
            .current_dir(root)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .args(["--out", name])
            .spawn()
            .unwrap();
        Self {
            child,
            dir: root.join(name),
            start,
        }
    }
    fn port(&mut self) -> u16 {
        self.ports::<1>()[0]
    }
    fn ports<const N: usize>(&mut self) -> [u16; N] {
        loop {
            if let Ok(bytes) = fs::read(self.dir.join("bound")) {
                assert_eq!(bytes.len(), 2 * N);
                return std::array::from_fn(|i| {
                    u16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]])
                });
            }
            assert!(
                self.child.try_wait().unwrap().is_none(),
                "Console exited before binding loopback"
            );
            self.pause();
        }
    }
    fn pause(&self) {
        assert!(self.start.elapsed() < WAIT, "Console deadline");
        thread::sleep(Duration::from_millis(5));
    }
    fn provision(&mut self, id: u8, slot: u8, port: u16, ticket: &[u8; 40]) {
        self.provision_links(id, slot, &[(port, ticket)]);
    }
    fn provision_links(&mut self, id: u8, slot: u8, links: &[(u16, &[u8; 40])]) {
        let mut pipe = self.child.stdin.take().unwrap();
        for (port, ticket) in links {
            pipe.write_all(&[id, slot]).unwrap();
            pipe.write_all(&port.to_le_bytes()).unwrap();
            pipe.write_all(*ticket).unwrap();
        }
    }
    fn finish(&mut self, exit: i32) -> Value {
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            self.pause();
        };
        let mut diagnostic = Vec::new();
        self.child
            .stderr
            .take()
            .unwrap()
            .take(4097)
            .read_to_end(&mut diagnostic)
            .unwrap();
        assert!(diagnostic.len() <= 4096);
        assert_eq!(diagnostic.is_empty(), exit == 0);
        let bytes = fs::read(self.dir.join("report.json")).unwrap();
        assert!(bytes.len() <= 65536 && !self.dir.join("bound").exists());
        for output in [&diagnostic, &bytes] {
            assert!(!String::from_utf8_lossy(output).contains("GuestMarker283"));
        }
        let r: Value = serde_json::from_slice(&bytes).unwrap();
        println!(
            "{} pid={} {:?} reason={} forward={} confirmed={} restores={} depth={} repeated={} wire={} queue={} peak_step_us={}",
            self.dir.file_name().unwrap().to_string_lossy(),
            self.child.id(),
            self.start.elapsed(),
            r["reason"],
            r["forward"],
            r["last_confirmed"],
            r["restores"],
            r["max_depth"],
            r["resimulated"],
            r["peer"]["sent_bytes"],
            r["peer"]["queue_peak"],
            r["peer"]["max_step_us"]
        );
        assert_eq!(status.code(), Some(exit), "{r}");
        assert_eq!(r["exit"], exit);
        assert_eq!(r["partial"], exit != 0);
        if let Some(peer) = r.get("peer")
            && (exit != 0
                || matches!(
                    r["identity"]["presentation"].as_str(),
                    Some("disabled" | "slow")
                ))
        {
            assert_eq!(peer.get("hud_trace"), Some(&Value::Null));
        }
        r
    }
}

fn ticket() -> [u8; 40] {
    let mut bytes = [0; 40];
    getrandom::getrandom(&mut bytes).unwrap();
    bytes
}

fn receipt_root() -> TempDir {
    tempfile::Builder::new()
        .prefix("direct-peer-")
        .tempdir()
        .unwrap()
}

fn prepare() -> TempDir {
    let root = prepare_inputs();
    let cart = ax_core::cartridge::export::build(Path::new("examples/pickup")).unwrap();
    cart.publish(&root.path().join("pickup.axrom")).unwrap();
    root
}

fn prepare_inputs() -> TempDir {
    let receipts = receipt_root();
    let root = receipts.path();
    let session = json!({"version":1,"mode":"pickup-duel","player_count":2,"slots":[1,2],"teams":[1,2],"seed":2,"params":{"spawn_distance":2},"starting_saves":[null,null]});
    fs::write(root.join("duel.json"), session.to_string()).unwrap();
    fs::write(
        root.join("actions.json"),
        r#"{"version":1,"actions":[{"name":"move","kind":"button"}]}"#,
    )
    .unwrap();
    for (name, moves) in [("wait", b"PRIP"), ("move", b"PHRP"), ("release", b"PRII")] {
        let mut bytes = [0; 176];
        for (row, &action) in bytes.chunks_exact_mut(44).zip(moves) {
            row[0] = u8::from(matches!(action, b'P' | b'H'));
            row[8] = u8::from(action == b'P');
            row[16] = u8::from(action == b'R');
        }
        fs::write(root.join(name), bytes).unwrap();
    }
    receipts
}

fn pair(
    root: &Path,
    ports: [u16; 2],
    name: &str,
    swap: bool,
    late: bool,
    first: &str,
    session: &str,
) -> [Value; 2] {
    let inputs = if swap {
        ["move", first]
    } else {
        [first, "move"]
    };
    let a = Console::launch(
        root,
        &format!("{name}-a"),
        ports[0],
        "duel.json",
        inputs[0],
        late,
    );
    let b = Console::launch(
        root,
        &format!("{name}-b"),
        ports[1],
        session,
        inputs[1],
        late,
    );
    let exit = if session == "duel.json" { 0 } else { 2 };
    finish_pair(a, b, ports, swap, [exit; 2])
}

fn finish_pair(
    mut a: Console,
    mut b: Console,
    requested: [u16; 2],
    swap: bool,
    exit: [i32; 2],
) -> [Value; 2] {
    assert_ne!(a.child.id(), b.child.id());
    let ports = [a.port(), b.port()];
    if requested != [0, 0] {
        assert_eq!(ports, requested);
    }
    let key = ticket();
    let slot = 1 + u8::from(swap);
    a.provision(0, slot, ports[1], &key);
    b.provision(1, 3 - slot, ports[0], &key);
    let reports = [a.finish(exit[0]), b.finish(exit[1])];
    for (report, seat) in reports.iter().zip([slot, 3 - slot]) {
        assert_eq!(report["peer"]["slot"], seat);
    }
    reports
}

#[test]
fn two_local_seats_correct_together_and_must_cover_the_roster() {
    let receipts = prepare_inputs();
    let root = receipts.path();
    fs::write(
        root.join("ax.toml"),
        "contract=1\nentry='main.luau'\nactions=[['move','button']]\n[modes]\nrace=[[3]]",
    )
    .unwrap();
    fs::write(
        root.join("main.luau"),
        r#"
        local tick, steps = 0, {0,0,0}
        return {init=function() end, draw=function() end, update=function()
            tick += 1
            for i=1,3 do if ax.held(i,1) then steps[i]+=1 end end
            if tick == 4 then ax.finish_match({scores=steps}) end
        end}
    "#,
    )
    .unwrap();
    ax_core::cartridge::export::build(root)
        .unwrap()
        .publish(&root.join("pickup.axrom"))
        .unwrap();
    let context = json!({"version":1,"mode":"race","player_count":3,"slots":[1,2,3],
        "teams":[null,null,null],"seed":2,"params":{},"starting_saves":[null,null,null]});
    fs::write(root.join("duel.json"), context.to_string()).unwrap();

    let mut row = Vec::new();
    let read = |name| fs::read(root.join(name)).unwrap();
    for (one, three) in read("release")
        .chunks_exact(44)
        .zip(read("wait").chunks_exact(44))
    {
        row.extend_from_slice(one);
        row.extend_from_slice(three);
    }
    fs::write(root.join("both"), row).unwrap();
    let launch = |slots: &str, input: &str, name: &str, late| {
        Console::with_options(
            root,
            name,
            ["--bind", "0"],
            "duel.json",
            input,
            (4, late),
            &["--local-slots", slots],
        )
    };
    for (slots, late, exit) in [("1,2", None, 2), ("1,3", None, 0), ("3,1", Some(1), 0)] {
        let name = slots.replace(',', "");
        let a = launch(slots, "both", &format!("a-{name}"), late);
        let b = launch("2", "move", &format!("b-{name}"), late);
        let [a, b] = finish_pair(a, b, [0, 0], false, [exit; 2]);
        for r in [&a, &b] {
            if exit != 0 {
                assert_eq!(r["reason"], "incompatible_setup");
                assert_eq!(r["initialized"], false);
            } else {
                assert_eq!(r["result"]["outcome"]["values"], json!({"1":1,"2":3,"3":2}));
                assert_eq!(r["peer"]["publications"], 1);
                assert_eq!(r["identity"]["owners"], json!([[1, 0], [2, 1], [3, 0]]));
            }
        }
        if late.is_some() {
            assert_eq!(b["restores"], 1);
            assert_eq!(a["identity"]["local_slots"], json!([1, 3]));
        }
    }

    // The same three seats, now on three independent Consoles. Each lists
    // its other owners in order. Only the session ID is common to all links.
    for stream in [false, true] {
        three_owners(root, stream);
    }
    assert_eq!(invited_owners(root, false), invited_owners(root, true));
}

fn invited_owners(root: &Path, paced: bool) -> (Value, Value) {
    let hash = format!(
        "{:x}",
        Sha256::digest(fs::read(root.join("pickup.axrom")).unwrap())
    );
    let mode = if paced { "paced" } else { "late" };
    let mut invite = Vec::new();
    let mut players = [0, 1, 2].map(|id| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ax-console"));
        cmd.stdin(Stdio::piped()).arg("peer");
        if id == 0 {
            cmd.args([
                "pickup.axrom",
                "--session",
                "duel.json",
                "--share",
                "127.0.0.1",
                "--advertise",
                "127.0.0.1:0",
                "--owners",
                "0,1,2",
            ]);
        } else {
            cmd.args(["--receive", &hash, "--owner", &id.to_string()]);
        }
        cmd.args([
            "--input-schema",
            "actions.json",
            "--inputs",
            ["release", "move", "wait"][id],
            "--ticks",
            "4",
        ]);
        if paced {
            cmd.arg("--paced");
        } else {
            cmd.args(["--late", "1"]);
        }
        let mut player = Console::spawn(root, &format!("invite-{mode}-{id}"), &mut cmd);
        if id == 0 {
            let pipe = player.child.stdout.as_mut().unwrap();
            let mut header = [0; 2];
            pipe.read_exact(&mut header).unwrap();
            let n = usize::from(u16::from_le_bytes(header));
            assert!((1..=2048).contains(&n));
            invite.extend(header);
            invite.resize(n + 2, 0);
            pipe.read_exact(&mut invite[2..]).unwrap();
        } else {
            player
                .child
                .stdin
                .take()
                .unwrap()
                .write_all(&invite)
                .unwrap();
        }
        player
    });
    let results = players.each_mut().map(|player| player.finish(0));
    for (id, r) in results.iter().enumerate() {
        assert_eq!(r["identity"]["transport"], "player_relay_tls");
        assert_eq!(r["last_confirmed"], 3);
        assert_eq!(r["result"]["outcome"]["values"], json!({"1":1,"2":3,"3":2}));
        assert_eq!(
            r["peer"]["confirmed_inputs_sha256"],
            results[0]["peer"]["confirmed_inputs_sha256"]
        );
        assert_eq!(r["peer"]["publications"], 1);
        if id == 0 {
            let relay = &r["peer"]["relay_inputs"];
            // Each tick the host sends to two guests and forwards
            // each guest's record to just the other guest.
            assert_eq!(relay["broadcasts"], 4 * 3);
            assert_eq!(relay["records"], 4 * 4);
            assert_eq!(relay["bytes"], 4 * 4 * 65);
            let writes = relay["writes"].as_u64().unwrap();
            if paced {
                assert!((8..=16).contains(&writes));
            } else {
                assert_eq!(writes, 16);
            }
        } else {
            assert!(r["peer"].get("relay_inputs").is_none());
        }
    }
    if !paced {
        assert_eq!(results[1]["restores"], 1);
    }
    (
        results[0]["peer"]["confirmed_inputs_sha256"].clone(),
        results[0]["result"].clone(),
    )
}

fn three_owners(root: &Path, stream: bool) {
    let mut players = [0, 1, 2].map(|owner| {
        let input = ["release", "move", "wait"][owner];
        let mut options = vec!["--owners", "0,1,2"];
        let link = match (stream, owner) {
            (false, _) => ["--bind", "0"],
            (true, 0) => ["--lan-host", "127.0.0.1:0,127.0.0.1,127.0.0.1"],
            (true, 1) => {
                options.extend(["--lan-host", "127.0.0.1:0,127.0.0.1", "--no-draw"]);
                ["--lan-join", "127.0.0.1"]
            }
            (true, _) => ["--lan-join", "127.0.0.1,127.0.0.1"],
        };
        Console::with_options(
            root,
            &format!("own-{stream}-{input}"),
            link,
            "duel.json",
            input,
            (4, Some(1)),
            &options,
        )
    });
    let [[ab, ac], [ba, bc], [ca, cb]] = players.each_mut().map(Console::ports);
    let (ba, ca, cb) = if stream {
        assert_eq!([ba, ca, cb], [0, 0, 0]);
        assert_ne!(ab, ac);
        (ab, ac, bc)
    } else {
        (ba, ca, cb)
    };
    let key_ab = ticket();
    let [key_ac, key_bc] = std::array::from_fn(|_| {
        let mut key = ticket();
        key[..8].copy_from_slice(&key_ab[..8]);
        key
    });
    players[0].provision_links(0, 1, &[(ba, &key_ab), (ca, &key_ac)]);
    players[1].provision_links(1, 2, &[(ab, &key_ab), (cb, &key_bc)]);
    players[2].provision_links(2, 3, &[(ac, &key_ac), (bc, &key_bc)]);
    for (id, player) in players.iter_mut().enumerate() {
        let r = player.finish(0);
        if stream {
            assert_eq!(r["identity"]["transport"], "direct_tcp");
        }
        assert_eq!(r["identity"]["owners"], json!([[1, 0], [2, 1], [3, 2]]));
        assert_eq!(r["identity"]["local_slots"], json!([id + 1]));
        assert_eq!(r["result"]["outcome"]["values"], json!({"1":1,"2":3,"3":2}));
        assert_eq!(r["last_confirmed"], 3);
        assert_eq!(r["peer"]["publications"], 1);
        if id == 1 {
            assert_eq!(r["restores"], 1);
        }
    }
}

fn peer_limits(r: &Value, presentation: &str, ticks: u16) {
    assert_eq!(r["version"], 1);
    let limits = &r["limits"];
    assert_eq!(limits["ticks"], ticks);
    assert_eq!(limits["timeout_seconds"], 60);
    assert_eq!(limits["wait_timeout_seconds"], 5);
    assert_eq!(limits["sync_timeout_seconds"], 2);
    assert_eq!(limits["stall_retries"], 0);
    for local in ["attempts", "updates", "consecutive_stalls"] {
        assert!(limits.get(local).is_none(), "{local}");
    }
    assert_eq!(r["identity"]["presentation"], presentation);
}

#[test]
fn peer_limits_before_admission() {
    let receipts = receipt_root();
    let root = receipts.path();
    let attempt = |ticks: &str, flag: &str, exit| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ax-console"));
        cmd.args(["peer", "missing", "--session", "missing", "--ticks", ticks])
            .args(["--input-schema", "missing", "--inputs", "missing"])
            .args(["--bind", "0", flag]);
        Console::spawn(root, &format!("peer{flag}-{ticks}"), &mut cmd).finish(exit)
    };
    // Never silently replace a requested window with an offscreen run,
    // or combine live controls with a recording.
    assert_eq!(attempt("4", "--live", 2)["reason"], "usage");
    #[cfg(not(windows))]
    assert_eq!(attempt("4", "--window", 6)["reason"], "peer_window");
    for ticks in ["0", "65536"] {
        assert_eq!(attempt(ticks, "--paced", 2)["reason"], "usage");
    }
    for (ticks, timeout) in [(4096, 60), (4097, 61), (36_000, 326), (65_535, 572)] {
        let r = attempt(&ticks.to_string(), "--paced", 5);
        assert_eq!(r["reason"], "read_failed");
        assert_eq!(r["requested"], ticks);
        assert_eq!(r["limits"]["ticks"], u16::MAX);
        assert_eq!(r["limits"]["timeout_seconds"], timeout);
        assert_eq!(r["limits"]["wait_timeout_seconds"], 5);
    }
    for (flag, sink) in [("--check-slow", "slow"), ("--check-texture", "texture")] {
        for (ticks, exit, reason) in [("8", 5, "read_failed"), ("9", 2, "texture_tick_range")] {
            let r = attempt(ticks, flag, exit);
            assert_eq!(r["reason"], reason);
            peer_limits(&r, sink, 8);
            assert!(r["identity"].get("rom_sha256").is_none());
            assert_eq!(
                r["requested"],
                if ticks == "8" { json!(8) } else { Value::Null }
            );
            assert_eq!(r["initialized"], false);
            assert_eq!(r["attempts"], 0);
            assert!(r.get("peer").is_none() && r.get("graphics").is_none());
        }
    }
}

#[test]
fn agreed_start_matches_local_console() {
    let receipts = prepare_inputs();
    let root = receipts.path();
    let project = root.join("source");
    fs::create_dir(&project).unwrap();
    for file in ["ax.toml", "mesh.json"] {
        fs::copy(Path::new("examples/pickup").join(file), project.join(file)).unwrap();
    }
    fs::write(root.join("idle"), [0; 4 * 44]).unwrap();
    let session = include_str!("../examples/pickup/session.json");
    fs::write(root.join("explicit.json"), session).unwrap();
    let mut implicit: Value = serde_json::from_str(session).unwrap();
    implicit["params"] = json!({});
    fs::write(root.join("implicit.json"), implicit.to_string()).unwrap();
    let pickup = include_str!("../examples/pickup/main.luau");
    let missing = pickup.replace("draw = function()", "not_draw = function()");
    let fault = pickup.replace(
        "init = function()",
        "init = function() error('GuestMarker283')",
    );
    let mut padded = format!("{pickup}\n--");
    padded.push_str(&"x".repeat(65_536 - padded.len()));
    let mut confirmed = None;
    for (name, entry, exit) in [
        ("draw", missing, 3),
        ("init", fault, 4),
        ("over", format!("{padded}x"), 0),
        ("limit", padded, 0),
    ] {
        fs::write(project.join("main.luau"), &entry).unwrap();
        let cart = ax_core::cartridge::export::build(&project).unwrap();
        assert_eq!(cart.report().source_bytes, entry.len());
        cart.publish(&root.join("pickup.axrom")).unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ax-console"));
        cmd.args([
            "run",
            "pickup.axrom",
            "--session",
            "implicit.json",
            "--ticks",
            "4",
            "--neutral",
        ]);
        let local = Console::spawn(root, name, &mut cmd).finish(exit);
        let rom = fs::read(root.join("pickup.axrom")).unwrap();
        assert_eq!(
            local["identity"]["rom_sha256"],
            format!("{:x}", Sha256::digest(rom))
        );
        assert_eq!(local["limits"]["ticks"], 65535);
        assert_eq!(local["limits"]["attempts"], 8192);
        assert_eq!(local["limits"]["updates"], 8192);
        assert_eq!(local["limits"]["consecutive_stalls"], 32);
        assert!(local["limits"].get("sync_timeout_seconds").is_none());
        // Explicitly supplying a cartridge default must not split the match.
        let launch = |id, session| {
            let out = format!("{name}-{id}");
            Console::launch(root, &out, 0, session, "idle", false)
        };
        let a = launch('a', "implicit.json");
        let b = launch('b', "explicit.json");
        for r in finish_pair(a, b, [0, 0], false, [exit; 2]) {
            peer_limits(&r, "rects", u16::MAX);
            assert_eq!(r["peer"]["agreed"], true);
            assert!(r["identity"]["context_sha256"].is_string());
            assert_eq!(
                r["identity"]["context_sha256"],
                local["identity"]["context_sha256"]
            );
            assert_eq!(r["identity"]["rom_sha256"], local["identity"]["rom_sha256"]);
            for field in ["status", "reason", "field", "phase"] {
                assert_eq!(r[field], local[field], "{name}: {field}");
            }
            assert_eq!(r["initialized"], exit == 0);
            assert_eq!(r["forward"], if exit == 0 { 4 } else { 0 });
            assert_eq!(r["attempts"], r["forward"]);
            assert_eq!(r["peer"]["publications"], 0);
            assert_eq!(r.get("result"), Some(&Value::Null));
            if exit == 0 {
                assert_eq!(r["last_confirmed"], 3);
                // Both peers see exactly the same confirmed draws across
                // the former source cutoff, even though the ROM hashes differ.
                let trace = r["peer"]["trace_sha256"].as_str().unwrap();
                assert_eq!(confirmed.get_or_insert_with(|| trace.to_owned()), trace);
            } else {
                for field in ["last_confirmed", "failed_tick", "detail"] {
                    assert_eq!(r.get(field), Some(&Value::Null));
                }
                for field in ["restores", "max_depth", "resimulated", "stalls"] {
                    assert_eq!(r[field], 0);
                }
                assert_eq!(r["peer"]["sent_bytes"], 367);
                assert_eq!(r["peer"]["received_bytes"], 367);
            }
        }
    }
}

fn state(rects: &Value) -> [i64; 5] {
    let x = |i: usize| (rects[i][0].as_i64().unwrap() - 80) / 12;
    let score = |i: usize| (rects[i][2].as_i64().unwrap() - 1) / 8;
    [x(0), x(1), x(2), score(3), score(4)]
}

#[test]
fn failed_update_during_correction() {
    check_failed_update(false);
}

#[test]
fn failed_update_after_publication() {
    check_failed_update(true);
}

fn check_failed_update(publish: bool) {
    let receipts = prepare();
    let root = receipts.path();
    let dir = root.join("fault");
    fs::create_dir(&dir).unwrap();
    for file in ["duel.json", "actions.json", "release"] {
        fs::copy(root.join(file), dir.join(file)).unwrap();
    }
    for file in ["ax.toml", "mesh.json"] {
        fs::copy(Path::new("examples/pickup").join(file), dir.join(file)).unwrap();
    }
    // Both players press on tick 0, before any delayed input.
    let finish = if publish {
        "if ax.input(1).pressed == 1 then ax.finish_match({winners={2}}) end"
    } else {
        ""
    };
    // Only tick 1 has two releases. Prediction clears the remote edge, so
    // late delivery reaches this fault only after a successful restore.
    let entry = include_str!("../examples/pickup/main.luau").replace(
        "update = function()",
        &format!(
            "update = function()\n{finish}\nassert(ax.input(1).released + ax.input(2).released < 2)"
        ),
    );
    fs::write(dir.join("main.luau"), entry).unwrap();
    ax_core::cartridge::export::build(&dir)
        .unwrap()
        .publish(&dir.join("pickup.axrom"))
        .unwrap();
    for late in [false, true] {
        let launch = |id| {
            let name = format!("late-{late}-{id}");
            Console::launch(&dir, &name, 0, "duel.json", "release", late)
        };
        let (mut a, mut b) = (launch('a'), launch('b'));
        assert_ne!(a.child.id(), b.child.id());
        let ports = [a.port(), b.port()];
        let key = ticket();
        a.provision(0, 1, ports[1], &key);
        b.provision(1, 2, ports[0], &key);
        for r in [a.finish(4), b.finish(4)] {
            assert_eq!(r["reason"], "guest_error");
            assert_eq!(r["phase"], "update");
            assert_eq!(r["forward"], if late { 2 } else { 1 });
            assert_eq!(r["last_confirmed"], 0);
            assert_eq!(r["peer"]["publications"], u8::from(publish));
            assert_eq!(r["peer"]["confirmed"].as_array().unwrap().len(), 1);
            assert_eq!(state(&r["peer"]["confirmed"][0]), [0, -1, 1, 0, 0]);
            assert_eq!(r["failed_tick"], 1);
            assert_eq!(r["restores"], u8::from(late));
            assert_eq!(r["max_depth"], u8::from(late));
            assert_eq!(r["resimulated"], 0);
            assert_eq!(r.get("result"), Some(&Value::Null));
        }
    }
}

#[test]
fn private_stream_compares_confirmed_inputs_including_a_correction() {
    let files = prepare();
    let root = files.path();
    let mut host = Console::with_options(
        root,
        "host",
        ["--lan-host", "127.0.0.1:0,127.0.0.1"],
        "duel.json",
        "wait",
        (4, Some(1)),
        &["--no-draw"],
    );
    let mut join = Console::with_options(
        root,
        "join",
        ["--lan-join", "127.0.0.1"],
        "duel.json",
        "move",
        (4, Some(1)),
        &[],
    );
    let port = host.port();
    assert_eq!(join.port(), 0);
    let key = ticket();
    host.provision(0, 1, port, &key);
    join.provision(1, 2, port, &key);
    let mut expected = Sha256::new();
    for (one, two) in fs::read(root.join("wait"))
        .unwrap()
        .chunks_exact(44)
        .zip(fs::read(root.join("move")).unwrap().chunks_exact(44))
    {
        expected.update(one);
        expected.update(two);
    }
    let hash = format!("{:x}", expected.finalize());
    let pair = [host.finish(0), join.finish(0)];
    assert_eq!(pair[1]["restores"], 1);
    for r in pair {
        assert_eq!(r["last_confirmed"], 3);
        assert_eq!(r["peer"]["confirmed_inputs_sha256"], hash);
        assert_eq!(r["result"]["outcome"]["values"], json!({"1":0,"2":1}));
        assert_eq!(r["peer"]["publications"], 1);
    }
}

#[cfg(windows)]
#[test]
#[ignore = "opens two Windows Console play windows"]
fn live_player_joins_a_recording() {
    let files = prepare();
    let root = files.path();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ax-console"));
    cmd.stdin(Stdio::piped()).args([
        "peer",
        "pickup.axrom",
        "--session",
        "duel.json",
        "--live",
        "--mute",
        "--lan-host",
        "127.0.0.1:0,127.0.0.1",
    ]);
    let mut host = Console::spawn(root, "live", &mut cmd);
    let mut guest = Console::with_options(
        root,
        "recording",
        ["--lan-join", "127.0.0.1"],
        "duel.json",
        "move",
        (4, None),
        &["--window", "--mute", "--paced"],
    );
    let port = host.port();
    assert_eq!(guest.port(), 0);
    let key = ticket();
    host.provision(0, 1, port, &key);
    guest.provision(1, 2, port, &key);

    // No F8. Only seat two can have pressed a button.
    let mut expected = Sha256::new();
    for sample in fs::read(root.join("move")).unwrap().chunks_exact(44) {
        expected.update([0; 44]);
        expected.update(sample);
    }
    let hash = format!("{:x}", expected.finalize());
    for (r, mode) in [(host.finish(0), "live"), (guest.finish(0), "recording")] {
        assert_eq!(r["identity"]["window"], mode);
        // A window alone never opts a peer command into launcher diagnostics.
        for field in [
            "load",
            "draw_breakdown",
            "peak_update_work",
            "query_scratch",
        ] {
            assert!(r["limits"].get(field).is_none(), "{mode}: {field}");
        }
        assert_eq!(r["requested"], 4);
        assert_eq!(r["last_confirmed"], 3);
        assert_eq!(r["peer"]["confirmed_inputs_sha256"], hash);
        assert_eq!(r["peer"]["hud_trace"].is_null(), mode == "live");
    }
}

#[test]
fn direct_peer() {
    let receipts = prepare();
    let root = receipts.path();
    let mut reference = None;
    for swap in [false, true] {
        for late in [false, true] {
            let name = format!("swap-{swap}-late-{late}");
            for r in pair(root, [0, 0], &name, swap, late, "wait", "duel.json") {
                let peer = &r["peer"];
                assert_eq!(r["identity"]["hz"], 120);
                let correction = late && peer["slot"] == 2;
                assert_eq!(peer["agreed"], true);
                assert_eq!(peer["sent_bytes"], 811);
                assert_eq!(peer["hud_trace"]["rows"], 4);
                assert_eq!(peer["hud_trace"]["quads"], 0);
                assert_eq!(
                    peer["hud_trace"]["sha256"],
                    format!("{:x}", Sha256::digest([0; 4 * 12]))
                );
                assert_eq!(peer["received_bytes"], 811);
                assert!((1..=64).contains(&peer["queue_peak"].as_u64().unwrap()));
                assert_eq!(r["last_confirmed"], 3);
                assert_eq!(r["forward"], 4);
                for field in ["max_depth", "restores", "resimulated"] {
                    assert_eq!(r[field], u8::from(correction));
                }
                assert_eq!(r["result"]["tick"], 1);
                assert_eq!(r["result"]["outcome"]["values"], json!({"1":0,"2":1}));
                assert_eq!(peer["publications"], 1);
                assert_eq!(state(&peer["initial"]), [0, -2, 2, 0, 0]);
                let rows = peer["confirmed"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(state)
                    .collect::<Vec<_>>();
                assert_eq!(
                    rows,
                    [
                        [0, -1, 1, 0, 0],
                        [0, -1, 0, 0, 1],
                        [0, -2, 2, 0, 1],
                        [0, -1, 1, 0, 1]
                    ]
                );
                if late {
                    assert_eq!(peer["prediction"]["confirmed"], 0);
                    assert_eq!(peer["prediction"]["publications"], 0);
                    if correction {
                        assert_eq!(state(&peer["prediction"]["rects"]), [0, 0, 0, 1, 0]);
                    }
                }
                let receipt = json!([
                    r["identity"]["context_sha256"],
                    r["identity"]["rom_sha256"],
                    peer["initial"],
                    peer["confirmed"],
                    peer["trace_sha256"],
                    r["result"]
                ]);
                assert_eq!(reference.get_or_insert(receipt.clone()), &receipt);
            }
        }
    }
    for (fault, reason) in [
        ("tamper", "peer_authentication"),
        ("phase", "peer_authentication"),
        ("reflection", "peer_authentication"),
        ("short", "peer_length"),
        ("session", "peer_packet"),
        ("owner", "peer_packet"),
        ("malformed", "peer_packet"),
        ("stale", "peer_packet"),
        ("invalid-sample", "peer_packet"),
        ("bad-offer", "peer_authentication"),
        ("bad-ready", "peer_authentication"),
        ("bad-loaded", "peer_authentication"),
    ] {
        refusal(root, fault, reason);
    }
    // Only restart checks reuse addresses. An unrelated session can take
    // either ephemeral port as soon as the previous sockets close.
    let ports = refusal(root, "unreachable", "peer_timeout");
    for r in pair(root, ports, "unchanged", false, true, "move", "duel.json") {
        assert_eq!(r["restores"], 0);
        assert_eq!(r["result"]["outcome"]["values"], json!({"1":1,"2":0}));
        assert_eq!(r["peer"]["publications"], 1);
    }
    contexts(root);
}

// Independent endpoint for negative controls only. Verify outgoing records
// and sign the opposite direction with the disposable test key.
fn refusal(root: &Path, fault: &str, reason: &str) -> [u16; 2] {
    let socket = UdpSocket::bind((LOCAL, 0)).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(8)))
        .unwrap();
    socket
        .set_write_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut console = Console::launch(root, fault, 0, "duel.json", "move", true);
    let ports = [console.port(), socket.local_addr().unwrap().port()];
    socket.connect((LOCAL, ports[0])).unwrap();
    let key = ticket();
    console.provision(0, 2, ports[1], &key);
    let mut agreement = [0; 32];
    let mut previous = Vec::new();
    for (round, phase) in [1, 2, 5, 3, 3].into_iter().enumerate() {
        let mut buf = [0; 512];
        let n = socket.recv(&mut buf).unwrap();
        let (tag, data) = buf[..n].split_at(32);
        let auth = |sender, phase, body: &[u8]| {
            let mut mac = Hmac::<Sha256>::new_from_slice(&key[8..]).unwrap();
            mac.update(b"AX.direct.1");
            mac.update(&key[..8]);
            mac.update(&[sender, phase]);
            mac.update(&agreement);
            mac.update(body);
            mac
        };
        auth(0, phase, data).verify_slice(tag).unwrap();
        if fault == "unreachable" {
            break;
        }
        let mut body = data.to_vec();
        if phase == 3 {
            body[9] = 1;
        }
        let mut kind = phase;
        let mut sender = 1;
        if round == 4 {
            match fault {
                "owner" => body[9] = 2,
                "session" => body[1] ^= 1,
                "malformed" => body[18] = 0,
                "phase" => kind = 1,
                "reflection" => sender = 0,
                "invalid-sample" => body[19] |= 2,
                "stale" | "tamper" | "short" => (),
                _ => unreachable!(),
            }
        }
        let mut response = auth(sender, kind, &body).finalize().into_bytes().to_vec();
        response.extend(&body);
        if phase == 5 && fault == "bad-loaded" {
            // Replay a valid empty Ready. It must not stand in for Loaded.
            socket.send(&previous).unwrap();
            break;
        }
        if (phase == 1 && fault == "bad-offer") || (phase == 2 && fault == "bad-ready") {
            response[0] ^= 1;
            socket.send(&response).unwrap();
            break;
        }
        if round == 4 {
            match fault {
                "stale" => response = previous.clone(),
                "tamper" => response[51] ^= 1,
                "short" => {
                    response.pop();
                }
                _ => (),
            }
        }
        assert_eq!(socket.send(&response).unwrap(), response.len());
        previous = response;
        if phase == 1 {
            agreement = Sha256::digest(data).into();
        }
    }
    let start = Instant::now();
    let report = console.finish(if reason == "peer_timeout" { 5 } else { 2 });
    assert!(start.elapsed() < Duration::from_secs(8));
    assert_eq!(report["reason"], reason);
    assert_eq!(report["peer"]["publications"], 0);
    assert_eq!(report["result"], Value::Null);
    if matches!(fault, "unreachable" | "bad-offer" | "bad-ready") {
        assert_eq!(report["phase"], "admission");
        assert_eq!(report["initialized"], false);
        assert_eq!(report["peer"]["agreed"], false);
        assert_eq!(report["peer"]["queue_peak"], 0);
        assert_eq!(report["last_confirmed"], Value::Null);
    } else if fault == "bad-loaded" {
        assert_eq!(report["initialized"], true);
        assert_eq!(report["peer"]["agreed"], true);
        assert_eq!(report["forward"], 0);
        assert_eq!(report["last_confirmed"], Value::Null);
    } else {
        assert_eq!(report["failed_tick"], 1);
        assert_eq!(report["forward"], 2);
        assert_eq!(report["last_confirmed"], 0);
        assert_eq!(
            state(&report["peer"]["prediction"]["rects"]),
            [0, 0, 0, 1, 0]
        );
    }
    ports
}

fn contexts(root: &Path) {
    // Probe the actual guest binding, not just the host hash. A second legal
    // mode lets both offers pass local admission even on disagreement.
    let source = root.join("probe");
    fs::create_dir(&source).unwrap();
    for file in ["duel.json", "actions.json", "wait", "move"] {
        fs::copy(root.join(file), source.join(file)).unwrap();
    }
    let root = source.as_path();
    fs::write(
        source.join("ax.toml"),
        format!(
            "{}\nother = [[2,1,1]]\n",
            include_str!("../examples/pickup/ax.toml")
        ),
    )
    .unwrap();
    fs::write(
        source.join("mesh.json"),
        include_bytes!("../examples/pickup/mesh.json"),
    )
    .unwrap();
    let entry = include_str!("../examples/pickup/main.luau").replace(
        "init = function()",
        r#"init = function()
        local c = ax.session()
        assert(c.version == 1 and c.mode == "pickup-duel" and c.player_count == 2)
        assert(c.slots[1] == 1 and c.slots[2] == 2 and c.teams[1] == 1 and c.teams[2] == 2)
        assert(c.seed == 2 and c.params.spawn_distance == 2)"#,
    );
    assert!(entry.contains("assert(c.version"));
    fs::write(source.join("main.luau"), &entry).unwrap();
    ax_core::cartridge::export::build(&source)
        .unwrap()
        .publish(&root.join("pickup.axrom"))
        .unwrap();
    for (field, value) in [
        ("mode", json!("other")),
        ("teams", json!([2, 1])),
        ("seed", json!(3)),
        ("params", json!({"spawn_distance":3})),
    ] {
        let mut changed: Value =
            serde_json::from_slice(&fs::read(root.join("duel.json")).unwrap()).unwrap();
        changed[field] = value;
        fs::write(root.join(field), changed.to_string()).unwrap();
        for r in pair(root, [0, 0], field, false, false, "wait", field) {
            assert_eq!(r["field"], field);
            assert_eq!(r["reason"], "incompatible_context");
            assert_eq!(r["peer"]["agreed"], false);
            assert_eq!(r["peer"]["queue_peak"], 0);
            assert_eq!(r["initialized"], false);
            assert_eq!(r["forward"], 0);
            assert_eq!(r["last_confirmed"], Value::Null);
        }
    }
    for swap in [false, true] {
        for r in pair(
            root,
            [0, 0],
            &format!("init-{swap}"),
            swap,
            swap,
            "wait",
            "duel.json",
        ) {
            assert_eq!(r["initialized"], true);
            assert_eq!(r["peer"]["agreed"], true);
            assert_eq!(r["last_confirmed"], 3);
        }
    }
    // Only the owner of slot 1 sees its release before the delayed send.
    // Stop that Game in update; the real second Console must not finalize
    // its predicted pickup just because the first process disappeared.
    let loss = root.join("loss");
    fs::create_dir(&loss).unwrap();
    for file in [
        "ax.toml",
        "mesh.json",
        "duel.json",
        "actions.json",
        "wait",
        "move",
    ] {
        fs::copy(root.join(file), loss.join(file)).unwrap();
    }
    fs::write(
        loss.join("main.luau"),
        entry.replace(
            "update = function()",
            "update = function()\n        assert(ax.input(1).buttons.released[1] == 0)",
        ),
    )
    .unwrap();
    ax_core::cartridge::export::build(&loss)
        .unwrap()
        .publish(&loss.join("pickup.axrom"))
        .unwrap();
    let mut a = Console::launch(&loss, "exit", 0, "duel.json", "wait", true);
    let mut b = Console::launch(&loss, "disconnect", 0, "duel.json", "move", true);
    let ports = [a.port(), b.port()];
    let key = ticket();
    a.provision(0, 1, ports[1], &key);
    b.provision(1, 2, ports[0], &key);
    let start = Instant::now();
    let exit = a.finish(4);
    assert_eq!(exit["reason"], "guest_error");
    assert_eq!(exit["failed_tick"], 1);
    let report = b.finish(5);
    assert!(start.elapsed() < Duration::from_secs(8));
    assert!(matches!(
        report["reason"].as_str(),
        Some("peer_io" | "peer_timeout")
    ));
    assert_eq!(report["phase"], "play");
    assert_eq!(report["failed_tick"], 1);
    assert_eq!(report["forward"], 2);
    assert_eq!(report["last_confirmed"], 0);
    assert_eq!(report["peer"]["publications"], 0);
    assert_eq!(report["result"], Value::Null);
    assert_eq!(
        state(&report["peer"]["prediction"]["rects"]),
        [0, 0, 0, 1, 0]
    );
    for r in pair(root, ports, "recovered", false, true, "wait", "duel.json") {
        assert_eq!(r["last_confirmed"], 3);
    }
    for port in ports {
        UdpSocket::bind((LOCAL, port)).unwrap();
    }
}

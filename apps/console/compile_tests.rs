//! Exercise the real command in a fresh test host. Only its compiler child sees
//! the compiler probe; the shipped Console has neither switches nor alternate grants.
use super::*;
use std::{fs, process::Command};

// Run inside the installed OS limits, on the exact entry handed to Luau.
// Without the corresponding limit both probes fall through to normal play.
pub fn probe(entry: &str, compiler: &mlua::chunk::Compiler) {
    match env::var("AX_TEST_COMPILE").as_deref() {
        Ok("memory") => {
            // One fallible reservation, no writes or exhaustion loop.
            if Vec::<u8>::new()
                .try_reserve_exact(Game::COMPILER_BYTES)
                .is_err()
            {
                fs::write("denied", []).unwrap();
                std::process::exit(5);
            }
        }
        Ok("cpu") => {
            compiler.compile(entry).unwrap();
            fs::write("compiling", []).unwrap();
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(4) {
                compiler.compile(entry).unwrap();
            }
        }
        _ => (),
    }
}

// Stop before touching a real device, event loop or socket. Explicit graphics
// commands are positive controls for the same trap used by CPU commands.
pub fn device_boundary() {
    if env::var_os("AX_TEST_COMPILE").is_some() {
        std::process::exit(90);
    }
}

#[test]
fn compiler_quota_refusal_and_retry() {
    if let Ok(probe) = env::var("AX_TEST_COMPILE") {
        ax_compile_worker();
        let mode = match probe.as_str() {
            "draw" | "window" | "check-texture" => probe.as_str(),
            _ => "run",
        };
        let args = [
            mode,
            "pickup.axrom",
            "--session",
            "session.json",
            "--ticks",
            "4",
            "--neutral",
            "--out",
            "receipt",
        ]
        .map(Into::into);
        let result = command(&args);
        std::process::exit(result.err().map_or(0, |e| e.exit.into()));
    }
    let root = env::var_os("TMPDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(env::temp_dir)
        .join(format!("ax-compile-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let project = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/pickup");
    let build = ax_core::cartridge::export::build(&project).unwrap();
    build.publish(&root.join("pickup.axrom")).unwrap();
    fs::write(root.join("session.json"), r#"{"version":1,"mode":"pickup-duel","player_count":2,"slots":[1,2],"teams":[1,2],"seed":2,"params":{"spawn_distance":2},"starting_saves":[null,null]}"#).unwrap();
    for probe in ["memory", "cpu", "retry", "draw", "window", "check-texture"] {
        let start = Instant::now();
        let mut child = Command::new(env::current_exe().unwrap())
            .current_dir(&root)
            .env("AX_TEST_COMPILE", probe)
            .args(["--exact", "compile_tests::compiler_quota_refusal_and_retry"])
            .spawn()
            .unwrap();
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if start.elapsed() > Duration::from_secs(30) {
                let _ = child.kill();
                child.wait().unwrap();
                panic!("{probe} did not exit");
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        if matches!(probe, "window" | "check-texture") {
            assert_eq!(status.code(), Some(90));
            fs::rename(root.join("receipt"), root.join(probe)).unwrap();
            continue;
        }
        let bytes = fs::read(root.join("receipt/report.json")).unwrap();
        let r: Value = serde_json::from_slice(&bytes).unwrap();
        println!(
            "{probe}: {:?}, {} bytes, {} / {}, forward={}",
            start.elapsed(),
            bytes.len(),
            r["phase"],
            r["reason"],
            r["forward"]
        );
        assert!(bytes.len() <= files::REPORT_LIMIT);
        assert_eq!(r["identity"]["rom_sha256"], files::hash(build.bytes()));
        if matches!(probe, "retry" | "draw") {
            assert!(status.success());
            assert_eq!(r["last_confirmed"], 3);
        } else {
            assert_eq!(status.code(), Some(5));
            assert!(
                root.join(if probe == "memory" {
                    "denied"
                } else {
                    "compiling"
                })
                .exists()
            );
            assert_eq!(r["phase"], "compile");
            assert_eq!(r["reason"], "compiler_stopped");
            assert_eq!(r["partial"], true);
            assert_eq!(r["initialized"], false);
            assert_eq!(r["attempts"], 0);
            assert_eq!(r["forward"], 0);
            for key in ["last_confirmed", "failed_tick", "result"] {
                assert_eq!(r.get(key), Some(&Value::Null));
            }
        }
        fs::rename(root.join("receipt"), root.join(probe)).unwrap();
    }
    fs::remove_dir_all(root).unwrap();
}

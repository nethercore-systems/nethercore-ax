//! Exercise the real command in a fresh test host. Only its compiler child sees
//! the probe; the shipped Player has neither switches nor alternate grants.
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

#[test]
fn compiler_quota_refusal_and_retry() {
    if env::var_os("AX_TEST_COMPILE").is_some() {
        ax_compile_worker();
        let args = "run pickup.axrom --session session.json --ticks 4 --neutral --out receipt";
        let result = command(args.split_whitespace().map(Into::into));
        std::process::exit(result.err().map_or(0, |e| e.exit.into()));
    }
    let root = env::var_os("TMPDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(env::temp_dir)
        .join(format!("ax-compile-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let project = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/pickup");
    let build = ax_bench::cartridge::export::build(&project).unwrap();
    build.publish(&root.join("pickup.axrom")).unwrap();
    fs::write(root.join("session.json"), r#"{"version":1,"mode":"pickup-duel","player_count":2,"slots":[1,2],"teams":[1,2],"seed":2,"params":{"spawn_distance":2},"starting_saves":[null,null]}"#).unwrap();
    for probe in ["memory", "cpu", "retry"] {
        let start = Instant::now();
        let child = Command::new(env::current_exe().unwrap())
            .current_dir(&root)
            .env("AX_TEST_COMPILE", probe)
            .args(["--exact", "compile_tests::compiler_quota_refusal_and_retry"])
            .output()
            .unwrap();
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
        if probe == "retry" {
            assert!(child.status.success());
            assert_eq!(r["last_confirmed"], 3);
        } else {
            assert_eq!(child.status.code(), Some(5));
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

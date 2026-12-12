//! Ordinary main, not libtest: a second application startup is observable even
//! when the caller expects compilation to fail.
use ax_bench::{
    cartridge::{
        Layout, Manifest, Mode,
        budget::{Budgets, CartridgeSlot},
        export,
    },
    game::{Context, Delivery::OfflineReplay, Game, init_compiler},
};
use std::{env, fs, io::Write, path::Path, process::Command};

fn main() {
    let Ok(mode) = env::var("AX_TEST_EMBED") else {
        let root = env::var_os("TMPDIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(env::temp_dir)
            .join(format!("ax-embed-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        for mode in ["unconfigured", "configured"] {
            let log = root.join("starts");
            fs::File::create_new(&log).unwrap();
            let status = Command::new(env::current_exe().unwrap())
                .current_dir(&root)
                .env("AX_TEST_EMBED", mode)
                .status()
                .unwrap();
            assert_eq!(fs::read(&log).unwrap(), b"1", "{mode}");
            assert!(status.success(), "{mode}: {status}");
            fs::remove_file(log).unwrap();
        }
        fs::remove_dir(root).unwrap();
        return;
    };
    let configured = mode == "configured";
    if configured {
        init_compiler();
    }
    let mut starts = fs::OpenOptions::new().append(true).open("starts").unwrap();
    starts.write_all(b"1").unwrap();
    if starts.metadata().unwrap().len() != 1 {
        return; // Record accidental re-entry without recursively launching Game.
    }

    let manifest = Manifest {
        contract_version: 1,
        modes: &[Mode {
            id: "race",
            layouts: &[Layout {
                players: 2,
                team_sizes: &[],
            }],
        }],
        expected_match_duration: None,
    };
    let context = Context {
        version: 1,
        mode: "race".into(),
        teams: vec![None; 2],
        seed: 19,
        params: Default::default(),
    };
    let entry = "local function f() end; return {init=f,update=f,draw=f}";
    let source = Game::start(&manifest, context, entry, OfflineReplay).map(|g| g.frame());

    let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/pickup");
    let build = export::build(&project).unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    let pickup = Context {
        version: 1,
        mode: "pickup-duel".into(),
        teams: vec![Some(1), Some(2)],
        seed: 2,
        params: [("spawn_distance".into(), 2)].into(),
    };
    slot.read_rom(build.bytes(), Some(&pickup)).unwrap();
    let rom = Game::from_rom(slot.installed().unwrap(), &pickup, OfflineReplay)
        .map(|g| g.frame())
        .map_err(String::from);
    println!("{mode}: source={source:?}, rom={rom:?}");
    let expected = if configured {
        Ok(0)
    } else {
        Err("call game::init_compiler first in main".into())
    };
    assert_eq!(source, expected);
    assert_eq!(rom, expected);
}

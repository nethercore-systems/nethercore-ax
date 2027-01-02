//! No in-process Console, exporter or sample encoder as the oracle.
#[path = "support/compact.rs"]
mod compact;
#[path = "support/document.rs"]
mod document;
#[path = "support/frame.rs"]
mod frame;
#[path = "support/glb.rs"]
mod glb;
#[path = "support/link.rs"]
mod link;
#[path = "support/modules.rs"]
mod modules;
#[path = "support/opus.rs"]
mod opus;
#[path = "support/queries.rs"]
mod queries;
#[path = "support/replay.rs"]
mod replay;
#[path = "support/rom_trace.rs"]
mod rom_trace;
#[path = "support/skinned.rs"]
mod skinned;
#[path = "support/trackers.rs"]
mod trackers;

#[test]
fn ax_compile_worker() {
    ax_core::game::init_test_compiler(|_, _| {});
}

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

const CONSOLE: &str = env!("CARGO_BIN_EXE_ax-console");
const DEVKIT: &str = env!("CARGO_BIN_EXE_ax-devkit");

fn export_command() -> Command {
    let mut command = Command::new(DEVKIT);
    command.arg("export");
    command
}
const PROJECT: &str = include_str!("support/pickup.toml");
const ENTRY: &str = include_str!("../examples/pickup/main.luau");
const MESH: &str = include_str!("../examples/pickup/mesh.json");
const SESSION: &str = r#"{"version":1,"mode":"pickup-duel","player_count":2,"slots":[1,2],"teams":[1,2],"seed":2,"params":{"spawn_distance":2},"starting_saves":[null,null]}"#;
const SCHEMA: &str = r#"{"version":1,"actions":[{"name":"move","kind":"button"}]}"#;
const BOTH: &str = "--input-schema move.json --inputs both.bin";
const WAIT: &str = "--input-schema move.json --inputs wait.bin";

fn hash(path: impl AsRef<Path>) -> String {
    format!("{:x}", Sha256::digest(fs::read(path).unwrap()))
}

// One logical asset: first primitive, three Vec headers and two reservations.
// Then one offset per joint, one end per clip and a target/offset per channel.
fn animation_index(joints: usize, clips: usize, channels: usize) -> usize {
    14 * size_of::<usize>() + 4 * (joints + clips) + 8 * channels
}

fn script(pairs: &[u8; 8]) -> Vec<u8> {
    let mut data = vec![0; 352];
    for (sample, pair) in data.chunks_exact_mut(44).zip(pairs) {
        sample[0] = u8::from(matches!(pair, b'P' | b'H'));
        sample[8] = u8::from(*pair == b'P');
        sample[16] = u8::from(*pair == b'R');
    }
    data
}

struct Case {
    root: PathBuf,
    cwd: PathBuf,
    command: &'static str,
}

impl Case {
    fn empty(name: &str) -> Self {
        let root = std::env::var_os("TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(format!("ax-console-{name}-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let cwd = root.join("private-workspace");
        Self {
            root,
            cwd,
            command: "run",
        }
    }

    fn new(name: &str) -> Self {
        Self::with_project(name, PROJECT, ENTRY)
    }

    fn with_project(name: &str, manifest: &str, entry: &str) -> Self {
        Self::with_sources(name, manifest, entry, &[("mesh.json", MESH.as_bytes())])
    }

    fn with_sources(name: &str, manifest: &str, entry: &str, files: &[(&str, &[u8])]) -> Self {
        let case = Self::empty(name);
        fs::create_dir(&case.cwd).unwrap();
        case.export_sources(manifest, entry, files);
        assert_eq!(case.cwd.read_dir().unwrap().count(), 1);
        case.put("session.json", SESSION);
        case.put("move.json", SCHEMA);
        case.put("both.bin", script(b"PPHHRRPP"));
        case.put("wait.bin", script(b"PPRHIRPP"));
        case
    }

    fn put(&self, name: &str, bytes: impl AsRef<[u8]>) {
        fs::write(self.cwd.join(name), bytes).unwrap();
    }

    fn export(&self, manifest: &str, entry: &str) {
        self.export_mesh(manifest, entry, MESH);
    }

    fn export_mesh(&self, manifest: &str, entry: &str, mesh: &str) {
        self.export_sources(manifest, entry, &[("mesh.json", mesh.as_bytes())]);
    }

    fn export_sources(&self, manifest: &str, entry: &str, files: &[(&str, &[u8])]) {
        let project = self.root.join("source");
        fs::create_dir(&project).unwrap();
        fs::write(project.join("ax.toml"), manifest).unwrap();
        fs::write(project.join("main.luau"), entry).unwrap();
        for (name, data) in files {
            let path = project.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, data).unwrap();
        }
        let cart = project.join("game.axrom");
        let out = export_command().arg(&project).arg(&cart).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        fs::rename(cart, self.cwd.join("game.axrom")).unwrap();
        fs::remove_dir_all(project).unwrap();
    }

    fn inspect(&self) -> Value {
        let out = Command::new(DEVKIT)
            .current_dir(&self.cwd)
            .args(["inspect", "rom", "game.axrom"])
            .output()
            .unwrap();
        assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
        serde_json::from_slice(&out.stdout).unwrap()
    }

    fn invoke(&self, out: &str, ticks: &str, args: &str, exit: i32) -> Duration {
        self.invoke_options(
            out,
            &format!("--session session.json --ticks {ticks} {args}"),
            exit,
        )
    }

    fn execute(&self, out: &str, args: &str) -> std::process::Output {
        Command::new(CONSOLE)
            .current_dir(&self.cwd)
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .args([self.command, "game.axrom"])
            .args(args.split_ascii_whitespace())
            .args(["--out", out])
            .output()
            .unwrap()
    }

    fn invoke_options(&self, out: &str, args: &str, exit: i32) -> Duration {
        let start = Instant::now();
        let child = self.execute(out, args);
        let elapsed = start.elapsed();
        assert_eq!(child.status.code(), Some(exit), "{out} {child:?}");
        assert!(child.stdout.is_empty() && child.stderr.len() <= 4096);
        assert_eq!(child.stderr.is_empty(), exit == 0);
        assert!(!String::from_utf8_lossy(&child.stderr).contains("private"));
        elapsed
    }

    fn run(&self, out: &str, ticks: &str, args: &str, exit: i32) -> Value {
        let elapsed = self.invoke(out, ticks, args, exit);
        let dir = self.cwd.join(out);
        assert_eq!(dir.read_dir().unwrap().count(), 1);
        let bytes = fs::read_to_string(dir.join("report.json")).unwrap();
        assert!(bytes.len() <= 65536 && !bytes.contains("private"));
        let r: Value = serde_json::from_str(&bytes).unwrap();
        assert_eq!(r["version"], 1);
        assert_eq!(r["exit"], exit);
        assert_eq!(r["partial"], exit != 0);
        assert_eq!(r["artifacts"], json!([]));
        if exit == 0 {
            let n: i32 = ticks.parse().unwrap();
            assert_eq!(r["status"], "ok");
            assert_eq!(r["initialized"], true);
            assert_eq!(r["requested"], n);
            assert_eq!(r["forward"], n);
            assert_eq!(r["attempts"], n);
            assert_eq!(r["last_confirmed"], n - 1);
            for key in ["restores", "max_depth", "resimulated", "stalls"] {
                assert_eq!(r[key], 0);
            }
            assert_eq!(
                r["identity"]["rom_sha256"],
                hash(self.cwd.join("game.axrom"))
            );
            if args.split_ascii_whitespace().any(|arg| arg == "--paced") {
                assert!(elapsed.as_nanos() * 120 >= n as u128 * 1_000_000_000);
            }
        } else {
            assert!(r["result"].is_null());
            if exit != 4 || r["phase"] != "update" {
                assert_eq!(r["initialized"], false);
                assert_eq!(r["forward"], 0);
                assert_eq!(r["attempts"], 0);
                assert_eq!(r.get("last_confirmed"), Some(&Value::Null));
            }
        }
        if matches!(
            out,
            "both" | "wait" | "edited" | "neutral" | "work" | "renamed" | "long"
        ) {
            println!("{out}: {elapsed:?}, {} bytes, {}", bytes.len(), r);
        }
        r
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

fn score(one: i32, two: i32) -> Value {
    json!({"tick":1,"outcome":{"kind":"scores","teams":false,"values":{"1":one,"2":two}}})
}

#[test]
fn winch_keeps_model_bytes_charged_through_arena_restore() {
    use ax_core::{
        cartridge::budget::{Budgets, CartridgeSlot, Pool},
        game::{Context, Delivery, Diagnostics, Game},
    };
    ax_compile_worker();
    let c = Case::empty("winch");
    fs::create_dir(&c.cwd).unwrap();
    let devkit = |args: [&str; 3]| {
        let out = Command::new(DEVKIT)
            .current_dir(&c.cwd)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    devkit(["copy", "winch", "dock"]);
    let ledger = devkit(["export", "dock", "game.axrom"]);
    let report = c.inspect();
    let directory = report["models"]["decoded"].as_u64().unwrap();
    let prepared = report["models"]["prepared"].as_u64().unwrap();
    assert!(ledger.contains(&format!(
        "nodes=18 directory_decoded={directory} prepared={prepared}"
    )));
    let context = Context {
        version: 1,
        mode: "pickup-duel".into(),
        teams: vec![Some(1), Some(2)],
        seed: 2,
        params: Default::default(),
    };
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    slot.read_rom(
        fs::File::open(c.cwd.join("game.axrom")).unwrap(),
        Some(&context),
    )
    .unwrap();
    let rom = slot.installed().unwrap();
    assert_eq!(rom.assets().count(), 2);
    let diagnostics = Diagnostics::limits_only();
    let mut game = Game::from_rom_with_diagnostics(
        rom,
        &context,
        Delivery::OfflineReplay,
        Some(diagnostics.clone()),
    )
    .unwrap();
    fs::copy(c.cwd.join("dock/session.json"), c.cwd.join("session.json")).unwrap();
    let original_load = &c.run("original", "1", "--neutral", 0)["limits"]["load"];
    let view = game.draw(&[Some(1), Some(2)]).unwrap();
    assert_eq!(view.len(), 1);
    assert_eq!(view[0].meshes.len(), 34);
    // Each independently posed crane is followed by its ordinary ax.mesh
    // attachment. Both start fully visible, with all four named clocks.
    let crane = &report["models"]["assets"]["crane"];
    let work = &crane["draw_work"];
    let finishes = &crane["materials"];
    let first = crane["first"].as_u64().unwrap() as usize - 1;
    let band = finishes["names"]
        .as_array()
        .unwrap()
        .iter()
        .position(|s| s == "Ivory")
        .unwrap()
        + 1;
    assert_eq!(finishes["slots"].as_array().unwrap().len(), 16);
    assert_eq!(work["instances"], 16);
    let (a, b) = view[0].meshes.split_at(17);
    assert_eq!(a[16].rgb, Some(0x32efff));
    assert_eq!(b[16].rgb, Some(0xff9950));
    assert_ne!(a[16].offset, b[16].offset);
    assert!(a.iter().zip(b).all(|(a, b)| a.asset == b.asset));
    let draw = serde_json::to_value(diagnostics.draw_usage().unwrap()).unwrap();
    for (parts, color) in [(a, 0x32efff), (b, 0xff9950)] {
        let mut bands = 0;
        for part in &parts[..16] {
            let ivory = finishes["slots"][part.asset - first] == band;
            assert_eq!(part.factors.map(|f| f.tint), ivory.then_some(color));
            bands += usize::from(ivory);
        }
        assert_eq!(bands, 3);
        assert!(parts[16].factors.is_none());
    }
    assert_eq!(
        draw[0]["model"],
        2 * (work["with_clocks"].as_u64().unwrap() + 3)
    );
    assert!(view[0].work_units as u64 > draw[0]["model"].as_u64().unwrap());
    slot.unload();
    assert_eq!(budgets.usage(Pool::PlannedGraphics).live, 0);
    let index = animation_index(0, 4, 5) as u64;
    assert_eq!(report["animation_index_bytes"], index);
    assert_eq!(
        report["models"]["decoded"].as_u64().unwrap()
            + report["models"]["prepared"].as_u64().unwrap()
            + index,
        budgets.usage(Pool::Resident).live as u64
    );
    assert_eq!(game.draw(&[Some(1), Some(2)]).unwrap(), view);
    drop(game);
    assert_eq!(budgets.usage(Pool::Resident).live, 0);

    // Use the same game with more selectable assets. A preparation batch
    // ends partway through a crane. Read every Lamp socket before play.
    let dock = c.cwd.join("dock");
    let manifest = dock.join("ax.toml");
    let mut declarations = String::new();
    for i in 2..=40 {
        fs::create_dir(dock.join(format!("bay{i}"))).unwrap();
        fs::copy(
            dock.join("crane/mesh.glb"),
            dock.join(format!("bay{i}/mesh.glb")),
        )
        .unwrap();
        declarations.push_str(&format!("bay{i}='bay{i}/mesh.glb'\n"));
    }
    let text = fs::read_to_string(&manifest).unwrap();
    fs::write(
        manifest,
        text.replace("[meshes]", &format!("{declarations}\n[meshes]")),
    )
    .unwrap();
    // Each declaration, its four clip slots and all 18 hierarchy rows
    // are charged once, including rows left in the ROM.
    fs::remove_file(c.cwd.join("game.axrom")).unwrap();
    devkit(["export", "dock", "game.axrom"]);
    let catalog = &c.run("catalog", "1", "--neutral", 0)["limits"]["load"];
    assert_eq!(
        catalog["setup_work"],
        original_load["setup_work"].as_u64().unwrap() + 39 * (3 + 4 + 18 * 14)
    );
    for key in ["module_work", "init_work"] {
        assert!(original_load[key].as_u64().unwrap() > 0);
        assert_eq!(catalog[key], original_load[key]);
    }

    let entry = dock.join("main.luau");
    let source = fs::read_to_string(&entry).unwrap();
    // Only the entry's crane and a linked module's bay39 expose their rows.
    // The remaining bays must still support poses and named controls. Make
    // the first module read in update, including the corrected input.
    fs::write(
        dock.join("rig.luau"),
        r#"--@module game 1
return function() return ax.nodes("bay\x33\057") end"#,
    )
    .unwrap();
    let selected = source
        .replace(
            "local function update()",
            r#"local function update()
    if ax.pressed(1, 1) then
        local n = rig39()
        assert(n == rig39() and n[n.index.Lamp].parent == n.index.Lower)
    end"#,
        )
        .replace(
            "    ax.canvas(320, 180)",
            r#"    local w = ax.record("left").world
    local a = ax.model("bay40", w, {visible=false, nodes={Reach={translation={0,0,2}}}})
    local b = ax.model("crane", w, {visible=false, nodes={Reach={translation={0,0,2}}}})
    for i=1,12 do assert(a.Reach[i] == b.Reach[i] and a.Lamp[i] == b.Lamp[i]) end
    ax.canvas(320, 180)"#,
        );
    fs::write(&entry, format!("--@import rig39 rig\n{selected}")).unwrap();
    fs::remove_file(c.cwd.join("game.axrom")).unwrap();
    devkit(["export", "dock", "game.axrom"]);
    c.put("move.json", SCHEMA.replace("move", "drop"));
    c.put("both.bin", script(b"..P.H.R."));
    let before = c.run("selected", "4", &format!("{BOTH} --check-draw"), 0);
    assert_eq!(before["limits"]["load"]["model_nodes"], 720);
    let record = |name: &str, remote: Value, arrivals: Value| -> Value {
        c.put(
            "plan.json",
            json!({"version":1,"remote":remote,"arrivals":arrivals,
                   "watches":[["drops",1]],"checks":[[0,[0]],[1,[2]],[3,[2]]]})
            .to_string(),
        );
        c.invoke(name, "4", &format!("{BOTH} --record plan.json"), 0);
        serde_json::from_slice(&fs::read(c.cwd.join(name).join("report.json")).unwrap()).unwrap()
    };
    let straight = record("straight", Value::Null, json!([]));
    let corrected = record("corrected", json!(1), json!([0, 4, 4, 4]));
    assert_eq!(straight["restores"], 0);
    assert_eq!(corrected["resimulated"], 2);
    assert_eq!(straight["trace_sha256"], corrected["trace_sha256"]);
    assert_eq!(
        corrected["identity"]["inputs_sha256"],
        before["identity"]["inputs_sha256"]
    );

    let check = r#"local crane = ax.nodes("crane")
    local read = ax.nodes
    for i=2,40 do
        local n = ax.nodes("bay"..i)
        assert(n == read("bay"..i) and n ~= crane)
        local lamp = n[n.index.Lamp]
        assert(lamp.parent == n.index.Lower and lamp ~= crane[crane.index.Lamp])
        assert(lamp.translation == crane[crane.index.Lamp].translation)
        assert(lamp.translation ~= n[n.index.Lower].translation)
        assert(n[n.index.Swing].rotation == crane[crane.index.Swing].rotation)
        assert(n[n.index.Stem].scale == crane[crane.index.Stem].scale)
    end
"#;
    // Draw a later model several ways. A reflected, nonuniform basis makes
    // reassociating parent multiplications visible in the final transforms.
    let placements = r#"    local w = {0.12,0,-1.75, 0,0.7,0, -0.9,0,-0.08, 3.1,0,-12.2}
    ax.mesh("bay40", w, {glow=0.25}, {cast_shadow=false})
    local a = ax.model("bay40", w, {glow=0.25, cast_shadow=false})
    local b = ax.model("bay40", w, {glow=0.25, nodes={
        Crane={cast_shadow=false}, Freight={cast_shadow=true},
    }})
    local edits = {Ivory={tint=0xff8800, emission_scale=0}}
    local seed = ax.session().seed
    if seed == 101 then edits.Missing = {}
    elseif seed == 102 then edits[IVORY] = {}
    elseif seed == 103 then edits.Ivory.emission_scale = 2 end
    local paint = if seed == 104 then 0xffffff else {glow=0.25}
    ax.mesh("bay40", w, paint, {materials=edits, cast_shadow=false})
    local dim = ax.model("bay40", w, {materials=edits, glow=0.25, cast_shadow=false})
    edits.Ivory.emission_scale = 1
    local rest = ax.model("bay40", w, {visible=false})
    local hidden = ax.model("bay40", w, {visible=false, glow=1, nodes={Lamp={visible=true}}})
    for i=1,12 do
        assert(dim.Lamp[i] == a.Lamp[i] and dim[ax.nodes("bay40").index.Lamp][i] == a.Lamp[i])
        assert(a.Lamp[i] == b.Lamp[i] and a.Lamp[i] == hidden.Lamp[i] and a.Lamp[i] == rest.Lamp[i])
    end
    local swing = ax.model("bay40", w, {visible=false, clips={SwingMotion=0.5}})
    local clocks = {SwingMotion=0.5, ReachMotion=0.5}
    local moving = ax.model("bay40", w, {visible=false, clips=clocks})
    local held = ax.model("bay40", w, {visible=false, clips=clocks, nodes={Reach={translation={0,0,2}}}})
    assert(swing.Swing[1] ~= rest.Swing[1] and swing.Swing[1] == moving.Swing[1])
    assert(swing.Reach[10] ~= moving.Reach[10] and moving.Reach[10] ~= held.Reach[10])
    for i=1,3 do
        assert(math.abs(held.Reach[9+i] - (moving.Boom[9+i] + 2*moving.Boom[6+i])) < 0.000001)
    end
    ax.canvas(320, 180)"#.replace("IVORY", &band.to_string());
    fs::write(
        &entry,
        check.to_owned() + &source.replace("    ax.canvas(320, 180)", &placements),
    )
    .unwrap();
    fs::remove_file(c.cwd.join("game.axrom")).unwrap();
    devkit(["export", "dock", "game.axrom"]);
    let bay_first = c.inspect()["models"]["assets"]["bay40"]["first"]
        .as_u64()
        .unwrap() as usize
        - 1;
    let loaded = &c.run("roster", "1", "--neutral", 0)["limits"]["load"];
    assert_eq!(loaded["model_nodes"], 720);
    let luau = loaded["luau_bytes"].as_u64().unwrap();
    let selected_bytes = before["limits"]["load"]["luau_bytes"].as_u64().unwrap();
    assert!(
        selected_bytes + 100_000 < luau,
        "{selected_bytes} vs {luau}"
    );
    assert!(luau > 0 && loaded["heap_peak_bytes"].as_u64().unwrap() > luau);
    assert!(loaded.get("refusal").is_none());
    slot.read_rom(
        fs::File::open(c.cwd.join("game.axrom")).unwrap(),
        Some(&context),
    )
    .unwrap();
    for (seed, reason) in [
        (101, "ax.mesh: unknown material"),
        (102, "ax.mesh: two controls for material"),
        (103, "expected emission scale"),
        (
            104,
            "materials require a model or skin with imported finishes",
        ),
    ] {
        let faults = Diagnostics::default();
        let mut invalid = Game::from_rom_with_diagnostics(
            slot.installed().unwrap(),
            &Context {
                seed,
                ..context.clone()
            },
            Delivery::OfflineReplay,
            Some(faults.clone()),
        )
        .unwrap();
        assert!(invalid.draw(&[Some(1)]).is_err());
        let (_, detail) = faults.take().unwrap();
        assert!(detail.contains(reason), "{detail}");
    }
    let mut game = Game::from_rom_with_diagnostics(
        slot.installed().unwrap(),
        &context,
        Delivery::OfflineReplay,
        Some(diagnostics.clone()),
    )
    .unwrap();
    slot.unload();
    let original_mesh = draw[0]["mesh"].as_u64().unwrap();
    let original_model = draw[0]["model"].as_u64().unwrap();
    let views = game.draw(&[Some(1)]).unwrap();
    let parts = &views[0].meshes;
    assert_eq!(parts.len(), 5 * 16 + 34);
    assert_eq!(parts[..16], parts[16..32]);
    assert_eq!(parts[..16], parts[32..48]);
    assert_eq!(parts[48..64], parts[64..80]);
    let mut dimmed = 0;
    for (base, dim) in parts[..16].iter().zip(&parts[48..64]) {
        assert!(base.factors.is_none());
        let mut expected = *base;
        if finishes["slots"][base.asset - bay_first] == band {
            expected.factors = Some(ax_core::game::MaterialFactors {
                tint: 0xff8800,
                emission_scale: 0.,
                shader: None,
            });
            dimmed += 1;
        }
        assert_eq!(*dim, expected);
    }
    assert_eq!(dimmed, 3);
    assert_ne!(parts[0].asset, parts[80].asset);
    // A disabled root also excludes descendants. Other placements still cast.
    assert!(parts[..80].iter().all(|p| !p.casts_shadow()));
    assert!(parts[80..].iter().all(|p| p.casts_shadow()));
    let draw = serde_json::to_value(diagnostics.draw_usage().unwrap()).unwrap();
    assert_eq!(
        draw[0]["mesh"],
        original_mesh + 2 * work["mesh"].as_u64().unwrap() + 3 * 27 + 3
    );
    // Five resting poses and three hidden animated poses. Each active
    // clock has one channel and rebuilds one local matrix, even with an override.
    assert_eq!(
        draw[0]["model"],
        original_model + 8 * work["rest"].as_u64().unwrap() + 3 * (1 + 2 + 2) + 3
    );
    assert_eq!(game.draw(&[Some(1)]).unwrap(), views);
    drop(game);
    assert_eq!(budgets.usage(Pool::Resident).live, 0);
}

#[test]
fn winch_studio_lighting_changes_draw_only() {
    use ax_core::{
        Sample,
        cartridge::budget::{Budgets, CartridgeSlot},
        game::{Context, Delivery, Diagnostics, Game, MatchResult, View},
    };
    use ggrs::InputStatus;

    ax_compile_worker();

    fn expected_lights(ambient: f64, directional: f64) -> ax_graphics::Lights {
        let mut lights = ax_graphics::Lights::default();
        lights.add_ambient(glam::Vec3::from(ax_graphics::Draw::rgb24(0xadc9ff)) * (ambient as f32));
        assert!(
            lights
                .add_directional(
                    glam::Vec3::new(3., 4., 4.),
                    glam::Vec3::from(ax_graphics::Draw::rgb24(0xffffff)) * (directional as f32),
                )
                .is_some()
        );
        lights
    }

    fn expected_local_lights(
        base: &View,
        stage: usize,
        point: f64,
        spot: f64,
    ) -> Vec<ax_graphics::LocalLight> {
        let color = glam::Vec3::from(ax_graphics::Draw::rgb24(0x32efff));
        let lamp = base
            .meshes
            .iter()
            .find(|mesh| mesh.rgb == Some(0x32efff))
            .map(|mesh| glam::Vec3::from(mesh.offset))
            .expect("seat one lamp mesh");
        match stage {
            0 => Vec::new(),
            1 => vec![ax_graphics::LocalLight::new(
                glam::Vec3::new(lamp.x, lamp.y, (lamp.z as f64 + 0.38) as f32),
                0.95,
                color * (spot as f32),
                glam::Vec3::new(0., -1., -0.6),
                0.25,
                0.72,
            )],
            2 | 3 => {
                let age = (stage - 2) as f64;
                let intensity = (point * (1.0 - age / 24.0)) as f32;
                vec![ax_graphics::LocalLight::new(
                    glam::Vec3::new(lamp.x, (lamp.y as f64 + 0.1) as f32, lamp.z),
                    0.65,
                    color * intensity,
                    glam::Vec3::ZERO,
                    0.0,
                    0.0,
                )]
            }
            _ => unreachable!(),
        }
    }

    fn run(path: &Path, context: &Context) -> (Vec<View>, MatchResult, [u8; 32]) {
        let budgets = Budgets::new(32 << 20);
        let mut slot = CartridgeSlot::new(&budgets);
        slot.read_rom(fs::File::open(path).unwrap(), Some(context))
            .unwrap();
        let rom = slot.installed().unwrap();
        let diagnostics = Diagnostics::limits_only();
        let mut game = Game::from_rom_with_diagnostics(
            rom,
            context,
            Delivery::OfflineReplay,
            Some(diagnostics),
        )
        .unwrap();
        game.trace_inputs().unwrap();
        let draw = |game: &mut Game| -> View {
            let mut views = game.draw(&[Some(1), Some(2)]).unwrap();
            assert_eq!(views.len(), 1);
            views.remove(0)
        };
        let mut views = vec![draw(&mut game)];
        let mut published = Vec::new();
        for tick in 0..440u32 {
            let mut pair = [Sample::default(); 2];
            match tick {
                198 => {
                    pair[0].buttons.held = 1;
                    pair[0].buttons.pressed = 1;
                }
                199 => pair[0].buttons.released = 1,
                259 => {
                    pair[1].buttons.held = 1;
                    pair[1].buttons.pressed = 1;
                }
                260 => pair[1].buttons.released = 1,
                _ => (),
            }
            let step = (
                vec![rom_trace::advance(pair, InputStatus::Confirmed)],
                tick as i32,
            );
            let mut step = Some(step);
            let ran = game
                .dispatch_checked(
                    Duration::from_nanos(ax_core::scheduler::tick_deadline_ns(tick)),
                    1,
                    |_| Ok(step.take().unwrap()),
                    |r| published.push(r.clone()),
                )
                .unwrap();
            assert_eq!(ran, 1, "tick {tick} advance");
            assert_eq!(game.frame(), tick as i32 + 1, "tick {tick} frame");
            assert_eq!(
                game.last_confirmed(),
                Some(tick as i32),
                "tick {tick} confirmed"
            );
            if matches!(tick, 197..=199) {
                views.push(draw(&mut game));
            }
        }
        assert!(published.is_empty(), "offline replay published a result");
        let result = game
            .confirmed_result()
            .expect("Winch must finish at tick 439")
            .clone();
        let inputs = game
            .confirmed_inputs_sha256()
            .expect("confirmed inputs at tick 439");
        (views, result, inputs)
    }

    let c = Case::empty("winch-studio");
    fs::create_dir(&c.cwd).unwrap();
    let devkit = |args: &[&str]| {
        let out = Command::new(DEVKIT)
            .current_dir(&c.cwd)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    devkit(&["copy", "winch", "dock"]);
    let project = c.cwd.join("dock");
    let manifest_path = project.join("ax.toml");
    let entry_path = project.join("main.luau");
    let manifest = fs::read_to_string(&manifest_path).unwrap();
    let entry = fs::read_to_string(&entry_path).unwrap();
    assert_eq!(entry.matches("ax.record(\"studio\").properties").count(), 1);
    let literal = entry.replace(
        "ax.record(\"studio\").properties",
        "{ ambient = 0.18, directional = 3.9, point = 0.35, spot = 1.35 }",
    );
    assert_ne!(literal, entry);
    let edit = |field: &str, old: &str, new: &str| {
        let from = format!("{field} = {old}");
        let to = format!("{field} = {new}");
        assert_eq!(manifest.matches(&from).count(), 1, "{from}");
        manifest.replace(&from, &to)
    };
    let fields = ["ambient", "directional", "point", "spot"];
    let defaults = [0.18, 3.9, 0.35, 1.35];
    let variants = [
        ("default", defaults),
        ("literal", defaults),
        ("ambient", [0.5, 3.9, 0.35, 1.35]),
        ("directional", [0.18, 2.25, 0.35, 1.35]),
        ("spot", [0.18, 3.9, 0.35, 4.5]),
        ("point", [0.18, 3.9, 0.75, 1.35]),
    ];
    for (name, values) in &variants {
        let config = match *name {
            "default" | "literal" => manifest.clone(),
            field => {
                let index = fields.iter().position(|name| *name == field).unwrap();
                edit(
                    field,
                    &defaults[index].to_string(),
                    &values[index].to_string(),
                )
            }
        };
        let source = if *name == "literal" { &literal } else { &entry };
        fs::write(&manifest_path, &config).unwrap();
        fs::write(&entry_path, source).unwrap();
        let output = format!("{name}.axrom");
        devkit(&["export", "dock", &output]);
    }
    let moved = c.root.join("moved");
    fs::create_dir(&moved).unwrap();
    for (name, _) in &variants {
        let dir = moved.join(name);
        fs::create_dir(&dir).unwrap();
        fs::rename(c.cwd.join(format!("{name}.axrom")), dir.join("game.axrom")).unwrap();
    }
    fs::remove_dir_all(&project).unwrap();
    assert_eq!(fs::read_dir(&c.cwd).unwrap().count(), 0);

    let context = Context {
        version: 1,
        mode: "pickup-duel".into(),
        teams: vec![Some(1), Some(2)],
        seed: 2,
        params: Default::default(),
    };
    let load = |name: &str| run(&moved.join(name).join("game.axrom"), &context);
    let (default_views, default_result, default_inputs) = load("default");
    assert_eq!(default_views.len(), 4);
    let mut expected_result = score(99, 100);
    expected_result["tick"] = json!(439);
    assert_eq!(
        serde_json::to_value(&default_result).unwrap(),
        expected_result
    );
    assert_ne!(default_inputs, [0; 32]);
    for (stage, view) in default_views.iter().enumerate() {
        assert_eq!(
            view.lights,
            Some(expected_lights(defaults[0], defaults[1])),
            "default stage {stage} lights"
        );
        assert_eq!(
            view.local_lights,
            expected_local_lights(view, stage, defaults[2], defaults[3]),
            "default stage {stage} local lights"
        );
    }
    assert_eq!(default_views[0].local_lights.len(), 0);
    assert_eq!(default_views[1].local_lights.len(), 1);
    assert_eq!(default_views[2].local_lights.len(), 1);
    assert_eq!(default_views[3].local_lights.len(), 1);
    assert_ne!(default_views[2].local_lights, default_views[3].local_lights);

    for (name, values) in &variants {
        let name = *name;
        if name == "default" {
            continue;
        }
        let (mut views, result, inputs) = load(name);
        assert_eq!(result, default_result, "{name} result");
        assert_eq!(inputs, default_inputs, "{name} inputs");
        for (stage, (view, base)) in views.iter_mut().zip(&default_views).enumerate() {
            let lights_change = matches!(name, "ambient" | "directional");
            let local_change = match name {
                "spot" => stage == 1,
                "point" => stage >= 2,
                _ => false,
            };
            assert_eq!(
                view.lights,
                Some(expected_lights(values[0], values[1])),
                "{name} stage {stage} lights"
            );
            assert_eq!(
                view.local_lights,
                expected_local_lights(base, stage, values[2], values[3]),
                "{name} stage {stage} local lights"
            );
            assert_eq!(
                view.lights == base.lights,
                !lights_change,
                "{name} stage {stage} lights change pattern"
            );
            assert_eq!(
                view.local_lights == base.local_lights,
                !local_change,
                "{name} stage {stage} local change pattern"
            );
            view.lights = base.lights;
            view.local_lights.clone_from(&base.local_lights);
            assert_eq!(&*view, base, "{name} stage {stage} full view");
        }
    }
}

#[test]
fn inspect_moved_round_without_a_session() {
    let c = Case::empty("inspect");
    fs::create_dir(&c.cwd).unwrap();
    c.export(
        include_str!("../examples/pickup/ax.toml"),
        include_str!("../examples/pickup/round.luau"),
    );
    let path = c.cwd.join("game.axrom");
    let good = fs::read(&path).unwrap();
    let view = c.inspect();
    assert_eq!(view["packaged"], good.len());
    assert_eq!(view["envelope"], 3);
    assert_eq!(view["manifest"], 6);
    assert_eq!(view["default_params"], json!({"spawn_distance": 60}));
    assert_eq!(view["contract"], 1);
    assert_eq!(view["duration_seconds"], Value::Null);
    assert_eq!(view["actions"], json!([["move", "button"]]));
    assert_eq!(
        view["modes"]["pickup-duel"],
        json!([{ "seats":2,"teams":[] },{ "seats":2,"teams":[1,1] }])
    );
    assert_eq!(view["mesh"]["id"], "pickup");
    assert_eq!(view["mesh"]["stored"], 135);
    assert_eq!(view["mesh"]["decoded"], 151);
    assert_eq!(view["planned_gpu"], 108);
    assert_eq!(
        view["resident"],
        55 + include_bytes!("../examples/pickup/round.luau").len() + 151
    );
    assert_eq!(fs::read(&path).unwrap(), good);
    assert_eq!(c.cwd.read_dir().unwrap().count(), 1);
    for len in [12, 16_777_217] {
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(len)
            .unwrap();
        let out = Command::new(DEVKIT)
            .current_dir(&c.cwd)
            .args(["inspect", "rom", "game.axrom"])
            .output()
            .unwrap();
        assert!(!out.status.success() && out.stdout.is_empty());
        assert!(
            String::from_utf8(out.stderr)
                .unwrap()
                .contains(if len == 12 {
                    "truncated header"
                } else {
                    "exceeds 16777216"
                })
        );
    }
    c.put("game.axrom", &good);
    assert_eq!(c.inspect(), view);
    c.put("session.json", SESSION.replace("pickup-duel", "other"));
    assert_eq!(
        c.run("mismatch", "4", "--neutral", 2)["reason"],
        "context_mismatch"
    );
    c.put(
        "session.json",
        SESSION.replace("distance\":2", "distance\":1"),
    );
    c.put("move.json", SCHEMA);
    c.put("both.bin", script(b"PPHHHHRR"));
    assert_eq!(
        c.run("round", "4", BOTH, 0)["result"],
        json!({"tick":2,"outcome":{"kind":"scores","teams":false,"values":{"1":1,"2":0}}})
    );
    assert_eq!(fs::read(path).unwrap(), good);
}

#[test]
fn menu_widgets_match_shared_source() {
    assert_eq!(
        include_str!("../examples/menu/widgets.luau"),
        include_str!("../apps/shared/widgets.luau"),
        "refresh examples/menu/widgets.luau from apps/shared/widgets.luau"
    );
}

#[test]
#[ignore = "requires an offscreen GPU adapter"]
fn menu_pixels() {
    let mut c = Case::empty("menu");
    fs::create_dir(&c.cwd).unwrap();
    assert!(
        export_command()
            .arg("examples/menu")
            .arg(c.cwd.join("game.axrom"))
            .status()
            .unwrap()
            .success()
    );
    c.put(
        "session.json",
        include_bytes!("../examples/menu/session.json"),
    );
    c.put("move.json", SCHEMA);
    c.put("both.bin", script(b"IIPIRIIP"));
    c.command = "check-texture";
    for (out, input) in [("first", "--neutral"), ("second", BOTH)] {
        c.invoke(out, "4", input, 0);
        // The texture check replays the first and last tick at each size.
        for (name, w, h) in [("frame-2.raw", 640, 256), ("frame-4.raw", 768, 320)] {
            let bytes = fs::read(c.cwd.join(out).join(name)).unwrap();
            assert_eq!(bytes.len(), w * h * 4);
            // One centered menu at 2x, with neither previous seat copy.
            let edge = |y: usize| (h - 256) / 2 + y * 2;
            for (row, top) in [("first", 24), ("second", 64)] {
                let mut gold = false;
                for y in edge(top + 2)..edge(top + 30) {
                    for x in 0..w {
                        let i = (y * w + x) * 4;
                        let [b, g, r, _] = bytes[i..i + 4] else {
                            unreachable!()
                        };
                        if y == edge(top + 16) && [w / 4, w / 2, 3 * w / 4].contains(&x) {
                            assert_eq!(b > 150 && g > 120, x == w / 2 && row == out);
                        }
                        if r > 240 && g > 200 && b < 150 {
                            assert!(x.abs_diff(w / 2) < 96);
                            gold = true;
                        }
                    }
                }
                assert_eq!(gold, row == out, "{out} {name} row {row}");
            }
        }
    }
    // The first row begins at logical y=24. At 1080p the integer grid is
    // 8x with a 28-pixel top bar. Fit puts the top edge exactly at 202.5.
    for (name, option, top) in [("integer", "", 220), ("fit", " --fit", 202)] {
        c.invoke(name, "1", &format!("--neutral --size 1920x1080{option}"), 0);
        let image = fs::read(c.cwd.join(name).join("frame-1.raw")).unwrap();
        assert_eq!(image.len(), 1920 * 1080 * 4);
        for y in [top - 1, top] {
            let i = (y * 1920 + 960) * 4;
            assert_eq!(image[i] > 150 && image[i + 1] > 120, y == top);
        }
    }
}

#[test]
fn staged_examples_use_portable_projects_and_fresh_outputs() {
    let c = Case::empty("examples");
    let cli = |args: &str, success: bool| {
        let out = Command::new(DEVKIT)
            .current_dir(&c.root)
            .args(args.split_ascii_whitespace())
            .output()
            .unwrap();
        assert_eq!(out.status.success(), success, "{args}: {out:?}");
        String::from_utf8([out.stdout, out.stderr].concat()).unwrap()
    };
    let guidance = [
        "beside the tools",
        "whole folder",
        "work/ax.toml",
        "ax-devkit check work out",
    ];
    let list = cli("examples", true);
    assert!(list.contains("export PROJECT_DIR OUTPUT.axrom"));
    for label in [
        "pickup: Focus the game window",
        "Space",
        "right mouse",
        "queries: Nonvisual",
        "tide",
        "fleet",
    ]
    .into_iter()
    .chain(guidance)
    {
        assert!(list.contains(label), "missing {label}: {list}");
    }
    assert!(!list.contains("F8"));
    for args in ["copy tide work", "try fleet work"] {
        let hint = cli(args, false);
        for label in ["unknown example", "ax-devkit examples"]
            .into_iter()
            .chain(guidance)
        {
            assert!(hint.contains(label), "{args}: {hint}");
        }
        assert!(!c.root.join("work").exists());
    }
    for invalid in ["../escape", "NUL.txt", "a:b", "a/b", "a."] {
        cli(&format!("copy pickup {invalid}"), false);
    }
    cli("try queries sensor", true);
    let report = |dir: &str| -> Value {
        serde_json::from_slice(&fs::read(c.root.join(dir).join("receipt/report.json")).unwrap())
            .unwrap()
    };
    assert_eq!(
        report("sensor")["result"]["outcome"]["values"],
        json!({"1":126,"2":3})
    );
    cli("copy pickup source", true);
    for args in [
        "source bad.axrom",
        "unknown source bad.axrom",
        "export source",
        "export source bad.axrom extra",
        "inspect source bad.axrom",
        "try pickup",
        "copy pickup bad extra",
    ] {
        assert!(cli(args, false).contains("usage:"));
        assert!(!c.root.join("bad.axrom").exists() && !c.root.join("bad").exists());
    }
    fs::rename(c.root.join("source"), &c.cwd).unwrap();
    let entry = c.cwd.join("main.luau");
    let round = include_str!("../examples/pickup/round.luau");
    assert_eq!(fs::read_to_string(&entry).unwrap(), round);
    assert_eq!(fs::read_to_string(c.cwd.join("mesh.json")).unwrap(), MESH);
    c.put("edit.luau", "error('not a Game input')");
    cli("check private-workspace one", true);
    let first = hash(c.root.join("one/game.axrom"));
    c.put("main.luau", round.replace("reward = 1", "reward = )"));
    let bad = hash(&entry);
    cli("copy pickup private-workspace", false);
    assert_eq!(hash(&entry), bad);
    assert!(cli("play private-workspace two", false).contains("main.luau:2:"));
    assert!(!c.root.join("two").exists());
    c.put("main.luau", round.replace("reward = 1", "reward = 2^0"));
    let hint = cli("check private-workspace two", false);
    assert!(
        hint.contains("main.luau:2:")
            && hint.contains("x * x")
            && hint.contains("math.pow(x, n)")
            && hint.contains("bit32.lshift")
            && hint.contains("docs/luau-reference.md")
    );
    assert!(!c.root.join("two").exists());
    c.put("main.luau", round.replace("reward = 1", "reward = #false"));
    let message = cli("check private-workspace bad-length", false);
    assert!(
        message.contains("main.luau:2:") && message.contains("expected a list"),
        "{message}"
    );
    c.put("main.luau", round.replace("reward = 1", "reward = 2"));
    cli("check private-workspace one", false);
    cli("check private-workspace two", true);
    assert_eq!(hash(c.root.join("one/game.axrom")), first);
    assert_ne!(report("two")["identity"]["rom_sha256"], first);
    assert_eq!(report("two")["identity"]["player_sha256"], hash(CONSOLE));
    assert_eq!(
        fs::read_to_string(c.cwd.join("edit.luau")).unwrap(),
        "error('not a Game input')"
    );
}

#[test]
fn display_checks_require_a_valid_texture_size() {
    let mut c = Case::new("display-flags");
    c.command = "check-texture";
    for size in ["0x720", "1280x0", "16:9", "1920x1080x2", "99999999999x1"] {
        let args = format!("--neutral --size {size}");
        assert_eq!(
            c.run(size.replace(':', "-").as_str(), "1", &args, 2)["reason"],
            "usage"
        );
    }
    c.command = "run";
    c.run("fit", "1", "--neutral --fit", 2);
    c.run("size", "1", "--neutral --size 1920x1080", 2);
    c.command = "draw";
    let tiny = "--neutral --size 1x1";
    let game = ENTRY.replace(
        "local s = view.sample",
        r#"
        ax.camera("orthographic", {0,3,5}, {0,1,0}, math.max(32, 28 / view.aspect), 0.1, 180)
        ax.canvas(view.width, view.height)
        local s = view.sample"#,
    );
    c.export(PROJECT, &game);
    // A one-pixel target cannot split between two seats. Reach that check
    // with every documented option, without requiring a graphics adapter.
    c.put("first.bin", [0; 88]);
    let full =
        "--input-schema move.json --inputs first.bin --paced --local-slots 1,2 --size 1x1 --fit";
    for mode in ["check-texture", "draw"] {
        c.command = mode;
        for (i, args) in [
            format!("--session session.json --ticks 1 {tiny}"),
            format!("--session session.json --ticks 1 {full}"),
            "--session session.json --local-slots 1,2 --ticks 1 --neutral --size 1x1".into(),
        ]
        .iter()
        .enumerate()
        {
            let name = format!("{mode}-{i}");
            c.invoke_options(&name, args, 6);
            let failure: Value =
                serde_json::from_slice(&fs::read(c.cwd.join(name).join("report.json")).unwrap())
                    .unwrap();
            assert_eq!(failure["reason"], "target_size");
            assert_eq!(failure["forward"], 1);
            assert!(failure["views"].is_null() && failure["result"].is_null());
        }
        let extra = format!("{mode}-extra");
        c.invoke(&extra, "1", &format!("{full} --fit"), 2);
        assert!(!c.cwd.join(extra).exists());
    }
    for (i, (options, hint)) in [
        ("--local-slots 1 --neutral --local-slots 2", "--local-slots"),
        ("--local-slots 1 --neutral --spectator", "--spectator"),
        ("--size --neutral", "--size"),
        ("--neutral --private", "Unexpected"),
    ]
    .iter()
    .enumerate()
    {
        let failure = c.run(&format!("flags-{i}"), "1", options, 2);
        assert_eq!(failure["reason"], "usage");
        assert!(failure["detail"].as_str().unwrap().contains(hint));
    }
    c.export(PROJECT, &game.replace("ax.view()", "ax.view(\"shared\")"));
    assert_eq!(c.run("shared", "1", tiny, 0)["views"][0]["shared"], true);
}

#[test]
fn large_matches_check_each_couch_and_preview_one() {
    let mut c = Case::with_project(
        "couches",
        &PROJECT.replace("[2, 1, 1]", "[16]"),
        r#"return {init=function() end, update=function() end, draw=function()
            local v = ax.view("grid")
            ax.rect(0,0,1,1,v.slot)
        end}"#,
    );
    c.put(
        "session.json",
        json!({"version":1,"mode":"pickup-duel","player_count":16,
        "slots": (1..=16).collect::<Vec<_>>(), "teams": vec![();16],
        "seed":2,"params":{},"starting_saves":vec![();16]})
        .to_string(),
    );
    c.command = "run";
    let smoke = c.run("first", "2", "--neutral --check-draw", 0);
    assert_eq!(
        smoke["limits"]["draw_breakdown"].as_array().unwrap().len(),
        4
    );
    assert_eq!(
        smoke["limits"]["draw_groups"],
        json!([
            {"slots": [1, 2, 3, 4], "views": 4},
            {"slots": [5, 6, 7, 8], "views": 4},
            {"slots": [9, 10, 11, 12], "views": 4},
            {"slots": [13, 14, 15, 16], "views": 4}
        ])
    );
    c.command = "draw";
    for (out, args, slots) in [
        ("here", "--neutral", [1, 2, 3, 4]),
        ("mixed", "--neutral --local-slots 2,5,8,16", [2, 5, 8, 16]),
    ] {
        let report = c.run(out, "2", args, 0);
        let views = report["views"].as_array().unwrap();
        assert_eq!(views.len(), 4);
        for (v, slot) in views.iter().zip(slots) {
            assert_eq!(v["rects"][0][4], slot);
        }
    }
}

#[test]
fn grid_uses_local_seat_order_and_whole_pixels() {
    let mut c = Case::with_project(
        "grid",
        &PROJECT.replace("[2, 1, 1]", "[4, 1, 1, 1, 1]"),
        r#"return {init=function() end, update=function() end, draw=function()
            local v = ax.view("grid")
            assert(v == ax.view() and v.aspect == v.width / v.height)
            ax.rect(0, 0, v.width, v.height, v.slot)
        end}"#,
    );
    c.put("session.json", r#"{"version":1,"mode":"pickup-duel","player_count":4,"slots":[1,2,3,4],"teams":[1,2,3,4],"seed":2,"params":{},"starting_saves":[null,null,null,null]}"#);
    c.command = "draw";
    let args = "--neutral --local-slots 1,3,4 --size 641x359";
    let report = c.run("odd", "1", args, 0);
    let views = report["views"].as_array().unwrap();
    assert_eq!(views.len(), 3);
    for (v, (w, h, slot)) in views
        .iter()
        .zip([(320, 179, 1), (321, 179, 3), (320, 180, 4)])
    {
        assert_eq!(v["grid"], true);
        assert_eq!(v["rects"][0], json!([0, 0, w, h, slot]));
    }
    c.run("tiny-grid", "1", "--neutral --size 2x2", 0);
    c.invoke("tiny-row", "1", "--neutral --size 4x1", 6);
}

#[test]
fn pickup_draws_in_the_requested_view_without_changing_the_match() {
    // Record doubled canvas offsets to distinguish half pixels from rounding.
    let game = ENTRY.replace(
        "local view = ax.view()",
        r#"local view = ax.view("split")
        assert(view.aspect == view.width / view.height)
        local c = ax.canvas(160, 90)
        ax.rect(math.round(c.x*2), math.round(c.y*2), view.width, view.height, math.round(c.width))"#,
    );
    let mut c = Case::with_project("view-extent", PROJECT, &game);
    c.command = "draw";
    for (name, extra, right) in [
        ("integer", "", [1, 180, 321, 360, 320]),
        ("fit", " --fit", [0, 179, 321, 360, 321]),
    ] {
        let report = c.run(name, "4", &format!("{BOTH} --size 641x360{extra}"), 0);
        assert_eq!(
            report["views"][0]["rects"][0],
            json!([0, 180, 320, 360, 320])
        );
        assert_eq!(report["views"][1]["rects"][0], json!(right));
        assert_eq!(report["result"], score(1, 0));
    }
    for (name, options) in [
        ("solo", "--fit --size 641x360 --local-slots 2 --paced"),
        ("watch", "--paced --spectator --size 641x360 --fit"),
        ("spectator", "--spectator --size 641x360"),
        ("shared", "--size 641x360"),
    ] {
        if name == "shared" {
            c.export(PROJECT, &game.replace("\"split\"", "\"shared\""));
        }
        let report = c.run(name, "4", &format!("{BOTH} {options}"), 0);
        assert_eq!(report["views"].as_array().unwrap().len(), 1);
        match name {
            "solo" => assert_eq!(report["views"][0]["slot"], 2),
            "shared" => assert_eq!(report["views"][0]["shared"], true),
            _ => assert_eq!(report["identity"]["spectator"], true),
        }
        assert_eq!(report["views"][0]["rects"][0], json!([1, 0, 641, 360, 640]));
        assert_eq!(report["result"], score(1, 0));
    }
}

#[test]
fn live_input_requires_an_explicit_window_and_exclusive_source() {
    let mut c = Case::new("split-mode");
    for mode in ["run", "draw", "check-window", "check-texture"] {
        c.command = mode;
        assert_eq!(c.run(mode, "4", "--split-kbm", 2)["reason"], "usage");
    }
    c.command = "window";
    let long = c.run("live-long", "4097", "--split-kbm --mute", 2);
    assert_eq!(long["reason"], "tick_range");
    assert_eq!(long["limits"]["ticks"], 4096);
    c.run("mixed", "4", "--split-kbm --neutral", 2);
    c.export(&PROJECT.replace("button", "vector"), ENTRY);
    assert_eq!(
        c.run(
            "wrong",
            "4",
            "--split-kbm --inputs inputs.bin --input-schema schema.json",
            2
        )["reason"],
        "usage"
    );
    #[cfg(not(windows))]
    assert_eq!(
        c.run("unsupported", "4", "--split-kbm", 6)["reason"],
        "split_kbm"
    );
}

#[test]
#[cfg(windows)]
#[ignore = "requires a Windows desktop and GPU; do not enable input"]
fn unarmed_window_records_and_replays_without_devices() {
    let mut c = Case::new("split-window");
    c.command = "window";
    c.invoke("first", "1", "--split-kbm", 0);
    let first: Value =
        serde_json::from_slice(&fs::read(c.cwd.join("first/report.json")).unwrap()).unwrap();
    assert_eq!(first["graphics"]["last_frame"]["tick"], 0);
    c.invoke("live", "120", "--split-kbm", 0);
    let dir = c.cwd.join("live");
    let live: Value = serde_json::from_slice(&fs::read(dir.join("report.json")).unwrap()).unwrap();
    assert_eq!(live["graphics"]["last_frame"]["presented"], true);
    let frame = &live["graphics"]["last_frame"];
    assert!(
        frame["tick"].as_i64().unwrap() >= 0,
        "only the initial draw was shown"
    );
    assert_eq!(frame["views"], 2);
    assert_eq!(frame["predicted"], false);
    assert_eq!(frame["mesh_upload"], false);
    for pool in ["resident", "temporary", "planned_graphics"] {
        assert_eq!(live["graphics"]["unloaded"][pool]["live"], 0);
    }
    assert_eq!(live["identity"]["neutral"], false);
    assert_eq!(live["identity"]["paced"], true);
    assert_eq!(live["artifacts"].as_array().unwrap().len(), 2);
    for (i, name) in ["schema.json", "inputs.bin"].into_iter().enumerate() {
        let path = dir.join(name);
        assert_eq!(live["artifacts"][i]["sha256"], hash(&path));
        fs::copy(path, c.cwd.join(name)).unwrap();
    }
    let recorded = fs::read(c.cwd.join("inputs.bin")).unwrap();
    assert_eq!(recorded, vec![0; 120 * 2 * 44]);
    c.command = "run";
    let script = "--input-schema schema.json --inputs inputs.bin";
    c.put("inputs.bin", &recorded[1..]);
    assert_eq!(c.run("bad", "120", script, 2)["reason"], "truncated");
    c.put("inputs.bin", recorded);
    let replay = c.run("replay", "120", script, 0);
    for key in ["forward", "last_confirmed", "result"] {
        assert_eq!(live[key], replay[key]);
    }
    for key in [
        "inputs_sha256",
        "actions_sha256",
        "context_sha256",
        "rom_sha256",
        "player_sha256",
    ] {
        assert_eq!(live["identity"][key], replay["identity"][key]);
    }
}

#[test]
#[cfg(windows)]
#[ignore = "requires a Windows desktop and GPU; do not enable input"]
fn unarmed_window_retains_split_capability_when_lighting_changes() {
    let mut c = Case::new("split-lit");
    c.command = "window";
    let entry = ENTRY
        .replace(
            "local pickup, x, score",
            "duel.lit = true; local pickup, x, score",
        )
        .replace(
            "ax.mesh(0.25, 0, 0, 16711680)",
            "if s.lit then ax.mesh(0.25, 0, 0, {}) else ax.mesh(0.25, 0, 0, 16711680) end",
        );
    c.export(PROJECT, &entry);
    c.invoke("lit", "120", "--split-kbm", 0);
    let r: Value =
        serde_json::from_slice(&fs::read(c.cwd.join("lit/report.json")).unwrap()).unwrap();
    assert!(r["graphics"]["last_frame"]["tick"].as_i64().unwrap() >= 0);
    let expected = json!(["cpu_game", "standard_mesh", "window", "split_kbm"]);
    assert_eq!(r["identity"]["required"], expected);
    assert_eq!(r["identity"]["effective"], expected);
}

#[test]
#[cfg(windows)]
#[ignore = "requires a Windows desktop and GPU; do not enable input"]
fn unarmed_window_fault_keeps_observed_capabilities_and_boundary() {
    let mut c = Case::new("split-fault");
    c.command = "window";
    let entry = ENTRY
        .replace("local duel = {}", "local duel = {n = 0}")
        .replace(
            "local pickup, x, score",
            "duel.n += 1; local pickup, x, score",
        )
        .replace("16711680)", "if s.n > 0 then {} else 16711680)");
    let expected = json!(["cpu_game", "standard_mesh", "window", "split_kbm"]);
    for (phase, anchor, counter) in [
        ("draw", "local s = view.sample", "s.n"),
        ("update", "duel.n += 1", "duel.n"),
    ] {
        // A paced dispatch may cross several ticks before the next draw.
        let fault = format!("{anchor}; if {counter} >= 48 then error('private') end");
        c.export(PROJECT, &entry.replace(anchor, &fault));
        for (name, ticks, exit) in [("before", "32", 0), ("fault", "120", 4), ("after", "32", 0)] {
            let out = format!("{phase}-{name}");
            c.invoke(&out, ticks, "--split-kbm", exit);
            let dir = c.cwd.join(out);
            let bytes = fs::read_to_string(dir.join("report.json")).unwrap();
            assert!(!bytes.contains("private"));
            let r: Value = serde_json::from_str(&bytes).unwrap();
            assert_eq!(r["identity"]["required"], expected);
            assert_eq!(r["identity"]["effective"], expected);
            if exit == 0 {
                assert_eq!(r["forward"], 32);
                assert_eq!(r["artifacts"].as_array().unwrap().len(), 2);
                continue;
            }
            assert_eq!(r["phase"], phase);
            assert_eq!(r["partial"], true);
            assert!(r["result"].is_null());
            assert_eq!(r["artifacts"], json!([]));
            assert_eq!(dir.read_dir().unwrap().count(), 1);
            let forward = r["forward"].as_i64().unwrap();
            assert_eq!(r["last_confirmed"], forward - 1);
            if phase == "draw" {
                assert!(forward >= 48);
                assert_eq!(r["failed_tick"], forward - 1);
            } else {
                assert_eq!(forward, 47);
                assert_eq!(r["failed_tick"], 47);
            }
        }
    }
}

#[test]
fn moved_records_drive_pickups_without_changing_the_game_or_mesh() {
    let c = Case::new("records");
    let plain = c.run("plain", "1", "--neutral", 0);
    let project = include_str!("../examples/pickup/records.toml");
    let entry = include_str!("../examples/pickup/records.luau");
    let edited = project
        .replace("amount = 25", "amount = 40")
        .replace("[2, 1, 3]", "[1, 1, 3]");
    let entry = &entry.replace(
        "local x, score",
        r#"
        local function check(record, expected)
            for i = 1, 12 do assert(record.world[i] == expected[i]) end
        end
        check(lane, {-2,0,0, 0,1,0, 0,0,-1, 5,2,-1})
        check(east, {1,0,0, 0,1,0, 0,0,1, 6,3,-4})
        check(west, {-2,0,0, 0,1,0, 0,0,-1, if west.properties.amount == 25 then 1 else 3,3,-4})
        assert(lane.properties.start == "west" and west.parent == nil)
        local x, score"#,
    );
    c.export(project, entry);
    let first = c.run("first", "4", "--neutral", 0);
    let first_scene_work = c.inspect()["scene"]["load_work"].as_u64().unwrap();
    c.export(&edited, entry);
    let moved = c.run("moved", "4", "--neutral", 0);
    // Parent T(5,2,-1) Ry(pi) S(2,1,1): world X goes from 1 to 3.
    for (receipt, tick, amount) in [(&first, 0, 25), (&moved, 2, 40)] {
        assert_eq!(receipt["identity"]["format"]["envelope"], 4);
        assert_eq!(receipt["identity"]["mesh"]["id"], "pickup");
        let mut expected = score(amount, 10);
        expected["tick"] = json!(tick);
        println!("expected {expected}, confirmed {}", receipt["result"]);
        assert_eq!(receipt["result"], expected);
    }
    for key in ["player_sha256", "rules_sha256", "inputs_sha256", "mesh"] {
        assert_eq!(first["identity"][key], moved["identity"][key]);
    }
    assert_ne!(
        first["identity"]["rom_sha256"],
        moved["identity"]["rom_sha256"]
    );

    let mut bad = fs::read(c.cwd.join("game.axrom")).unwrap();
    let scene = frame::script_end(&bad) + 4;
    frame::edit(&mut bad, scene, |raw| {
        let id = raw.windows(5).position(|w| w == b"\x04west").unwrap();
        raw[id + 1] = b'W';
    });
    c.put("game.axrom", bad);
    assert_eq!(c.run("invalid", "4", "--neutral", 3)["reason"], "admission");
    c.export(&project.replacen("healthpack", "key", 1), entry);
    assert!(c.run("key", "4", "--neutral", 0)["result"].is_null());

    for (i, write) in [
        "west.id = 'east'",
        "west.world[10] = 9",
        "local p = west.properties; p.amount = 0",
    ]
    .iter()
    .enumerate()
    {
        c.export(project, &entry.replace("collect(1, west, 1)", write));
        let r = c.run(&format!("write-{i}"), "1", "--neutral", 4);
        assert_eq!(r["phase"], "update");
        assert_eq!(r["forward"], 0);
    }
    // Fill the scene without changing the rules. Unused markers shouldn't
    // leave the game paying for a second traversal in Luau.
    let mut full = project.to_owned();
    for i in 0..252 {
        full.push_str(&format!(
            "\n[scene.records.m{i}]\nkind='marker'\ntranslation=[{i},0,0]\n"
        ));
    }
    c.export(&full, entry);
    let crowded = c.run("full", "4", "--neutral", 0);
    assert_eq!(crowded["result"], first["result"]);
    let inspected = c.inspect();
    assert_eq!(
        inspected["scene"]["records"].as_object().unwrap().len(),
        255
    );
    let scene_work = inspected["scene"]["load_work"].as_u64().unwrap();
    let setup_work = |r: &Value| r["limits"]["load"]["setup_work"].as_u64().unwrap();
    assert!(scene_work > first_scene_work);
    assert_eq!(
        setup_work(&crowded) - setup_work(&first),
        scene_work - first_scene_work
    );
    for key in ["module_work", "init_work"] {
        assert_eq!(crowded["limits"]["load"][key], first["limits"]["load"][key]);
    }

    // The same valid scene used to exhaust the separate setup allowance.
    let mut heavy = format!("{PROJECT}\n[scene.fields]\n");
    let name = "x".repeat(255);
    let mut values = String::new();
    for i in 0..240 {
        heavy.push_str(&format!("f{i}='string'\n"));
        values.push_str(&format!("f{i}='{name}'\n"));
    }
    for id in 0..9 {
        heavy.push_str(&format!(
            "[scene.records.bay{id}]\nkind='marker'\n[scene.records.bay{id}.properties]\n{values}"
        ));
    }
    c.export(&heavy, ENTRY);
    let r = c.run("heavy", "1", "--neutral", 0);
    let work = c.inspect()["scene"]["load_work"].as_u64().unwrap();
    assert!(work > 32_000);
    assert_eq!(setup_work(&r) - setup_work(&plain), work);
    for key in ["module_work", "init_work"] {
        assert_eq!(r["limits"]["load"][key], plain["limits"]["load"][key]);
    }
    c.export(project, entry);
    assert_eq!(first, c.run("retry", "4", "--neutral", 0));
}

#[test]
fn moved_mesh_changes_geometry_not_the_rules() {
    let c = Case::new("mesh");
    let first = c.run("pickup", "4", BOTH, 0);
    assert_eq!(first["identity"]["format"]["envelope"], 3);
    let mut bad = fs::read(c.cwd.join("game.axrom")).unwrap();
    bad.pop();
    c.put("game.axrom", bad);
    assert_eq!(c.run("truncated", "4", BOTH, 3)["reason"], "admission");
    c.export_mesh(PROJECT, ENTRY, &MESH.replace("0.25", "0.5"));
    let edited = c.run("raised", "4", BOTH, 0);
    for (r, height) in [(&first, 0.25f32), (&edited, 0.5)] {
        let mut geometry = Sha256::new();
        // Midpoints round up one half-step. Vertices follow first fetch.
        let x = 0.5f32 / 65535.;
        let y = 0.75f32 / 65535.;
        for component in [
            x, 0.75, 0., -0.5, y, 0., x, y, height, x, -0.75, 0., 0.5, y, 0.,
        ] {
            geometry.update(component.to_le_bytes());
        }
        for index in [0u32, 1, 2, 1, 3, 2, 3, 4, 2, 4, 0, 2] {
            geometry.update(index.to_le_bytes());
        }
        assert_eq!(
            r["identity"]["mesh"],
            json!({
                "id":"pickup", "vertices":5, "indices":12,
                "bounds":[[-0.5,-0.75,0.0],[0.5,0.75,height]],
                "geometry_sha256":format!("{:x}",geometry.finalize())
            })
        );
        assert_eq!(r["result"], score(1, 0));
    }
    for key in ["player_sha256", "rules_sha256", "inputs_sha256"] {
        assert_eq!(first["identity"][key], edited["identity"][key]);
    }
    assert_ne!(
        first["identity"]["rom_sha256"],
        edited["identity"]["rom_sha256"]
    );
}

#[test]
fn texture_pickup_displays_both_confirmed_pictures() {
    pickup_pictures(Case::new("texture-pickup"), Picture::Clear);
}

#[test]
fn texture_pickup_switches_fog_between_local_views() {
    // Leave the front token unlit. The dim red standard material behind
    // it needs the ambient light to cross the display threshold.
    let entry = ENTRY
        .replace(
            "local s = view.sample",
            r#"local s = view.sample
        local hazy = if s.x[1] == s.pickup then 2 else 1
        local fog = if view.slot == hazy then {color=0x0000ff, start=1, finish=2} else nil
        ax.camera("orthographic", {0,0,4}, {0,0,0}, 2, 0.1, 10, fog)
        ax.light("ambient", {intensity=4})"#,
        )
        .replace(
            "ax.mesh(0.25, 0, 0, 16711680)",
            "ax.mesh(0.25, 0, 0, {base=0x400000})",
        );
    pickup_pictures(
        Case::with_project("texture-fog", PROJECT, &entry),
        Picture::Fog,
    );
}

#[test]
fn texture_pickup_filters_fogged_scenery_through_glass() {
    // Keep the transmitting layout installed. Skip the pass, copy without
    // sampling, sample once, then filter a small pane and a full-size pane.
    for pane in [
        Pane::Opaque,
        Pane::Metal,
        Pane::Smooth,
        Pane::Small,
        Pane::Rough,
    ] {
        glass_pictures(pane);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pane {
    Opaque,
    Metal,
    Smooth,
    Small,
    Rough,
}

fn glass_pictures(pane: Pane) {
    // Install the ordinary finish first. Both assets share the same layout.
    let mut doc: Value = serde_json::from_str(&glb::pickup()).unwrap();
    let mut bin = include_bytes!("../examples/pickup/mesh.bin").to_vec();
    doc["bufferViews"]
        .as_array_mut()
        .unwrap()
        .push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":60}));
    doc["accessors"]
        .as_array_mut()
        .unwrap()
        .push(json!({"bufferView":2,"componentType":5126,"count":5,"type":"VEC3"}));
    for _ in 0..5 {
        bin.extend([0_f32, 0., 1.].into_iter().flat_map(f32::to_le_bytes));
    }
    doc["buffers"][0]["byteLength"] = json!(bin.len());
    doc["meshes"][0]["primitives"][0]["attributes"]["NORMAL"] = json!(2);
    doc["meshes"][0]["primitives"][0]["material"] = json!(0);
    doc["materials"] = json!([{"doubleSided":true,"pbrMetallicRoughness":{
        "baseColorFactor":[0,1,1,1],"roughnessFactor":0.8,"metallicFactor":0
    }}]);
    let back = glb::pack(&doc.to_string(), &bin);
    doc["extensionsUsed"] = json!(["KHR_materials_transmission"]);
    doc["materials"][0]["extensions"] =
        json!({"KHR_materials_transmission":{"transmissionFactor":1}});
    let finish = &mut doc["materials"][0]["pbrMetallicRoughness"];
    match pane {
        Pane::Metal => finish["metallicFactor"] = json!(1),
        Pane::Smooth => finish["roughnessFactor"] = json!(0),
        _ => {}
    }
    let glass = glb::pack(&doc.to_string(), &bin);
    let manifest = PROJECT.replace("mesh = \"pickup\"\n", "")
        + "\n[meshes]\nback='back/mesh.glb'\npane='pane/mesh.glb'\n";
    let entry = ENTRY
        .replace(
            "local s = view.sample",
            r#"local s = view.sample
        local fog = if view.slot == 2 then {color=0xff00ff, start=3.5, finish=4.5} else nil
        ax.camera("orthographic", {0,0,4}, {0,0,0}, 2, 0.1, 10, fog)
        ax.light("ambient", {intensity=0})"#,
        )
        .replace(
            "ax.mesh(-0.25, 0, 1, tint)",
            match pane {
                Pane::Opaque => {
                    r#"ax.mesh("pane", {1,0,0,0,1,0,0,0,1,0,0,1}, {base=0, emission={0,1,0}})"#
                }
                Pane::Small => r#"ax.mesh("pane", {0.25,0,0,0,0.25,0,0,0,1,0,0,1})"#,
                _ => r#"ax.mesh("pane", {1,0,0,0,1,0,0,0,1,0,0,1})"#,
            },
        )
        .replace(
            "ax.mesh(0.25, 0, 0, 16711680)",
            r#"ax.mesh("back", {1,0,0,0,1,0,0,0,1,0,0,-1}, 0xffffff)"#,
        );
    let c = Case::with_sources(
        &format!("texture-glass-{pane:?}"),
        &manifest,
        &entry,
        &[("back/mesh.glb", &back), ("pane/mesh.glb", &glass)],
    );
    pickup_pictures(c, Picture::Glass(pane));
}

#[derive(Debug)]
enum Picture {
    Clear,
    Fog,
    Glass(Pane),
}

fn pickup_pictures(mut c: Case, picture: Picture) {
    eprintln!("Capturing {picture:?}");
    c.command = "check-texture";
    c.put("both.bin", &script(b"PPHHRRPP")[..88 * 2]);
    let child = c.execute("2", &format!("--session session.json --ticks 2 {BOTH}"));
    let out = c.cwd.join("2");
    let bytes = fs::read(out.join("report.json"))
        .unwrap_or_else(|e| panic!("{picture:?} missing report ({e}) {child:?}"));
    let report: Value = serde_json::from_slice(&bytes).unwrap();
    if child.status.code() == Some(6) && report["reason"] == "adapter" {
        assert_eq!(report["status"], "unsupported");
        assert_eq!(report["artifacts"], json!([]));
        return;
    }
    let artifacts = report["artifacts"].as_array().unwrap();
    assert!(
        child.status.success(),
        "{picture:?} phase={} failed_tick={} last_confirmed={} completed_frames={} {child:?}",
        report["phase"],
        report["failed_tick"],
        report["last_confirmed"],
        artifacts.len()
    );
    assert_eq!(report["last_confirmed"], 1);
    // Both cameras and both sizes share the installed mesh layout.
    for kind in ["mesh_pipelines", "blend_pipelines", "shadow_pipelines"] {
        assert_eq!(report["graphics"][kind], 1, "{kind}");
    }
    assert_eq!(artifacts.len(), 4);
    for (i, artifact) in artifacts.iter().enumerate() {
        let [w, h] = [[640usize, 256], [768, 320]][i / 2];
        let tick = i % 2;
        assert_eq!(artifact["frame"]["submission"], i + 1);
        assert_eq!(artifact["frame"]["tick"], tick);
        assert_eq!(artifact["frame"]["size"], json!([w, h]));
        let frame = &artifact["frame"];
        match picture {
            Picture::Glass(pane) if tick == 0 && pane != Pane::Opaque => {
                assert_eq!(frame["transmission"]["instances"], json!([1, 1]));
                assert_eq!(frame["transmission"]["passes"], 2);
                assert_eq!(frame["transmission"]["backdrop_bytes"], w * h * 4);
            }
            Picture::Glass(_) | Picture::Clear => assert!(frame.get("transmission").is_none()),
            Picture::Fog => assert_eq!(frame["standard_draws"], 2),
        }
        let pixels = fs::read(out.join(format!("frame-{}.raw", i + 1))).unwrap();
        assert_eq!(pixels.len(), w * h * 4);
        // Cyan and green at the two view centers. Contact on tick 1
        // removes the pickup, revealing the red mesh in both seats.
        // In the second game the blue fog follows the change of seat.
        for seat in [1, 3] {
            let p = (h / 2 * w + seat * w / 4) * 4;
            let [b, g, r, a] = pixels[p..p + 4] else {
                unreachable!()
            };
            let expected = match picture {
                Picture::Glass(Pane::Opaque) if tick == 0 => [false, true, false, true],
                Picture::Glass(Pane::Metal) if tick == 0 => [false, false, false, true],
                // Cyan glass removes red from white and fogged magenta.
                // Both backgrounds return on the next tick.
                Picture::Glass(_) => [true, seat == 1, tick == 1, true],
                Picture::Fog if seat / 2 == tick => [true, false, false, true],
                _ => [tick == 0 && seat == 1, tick == 0, tick == 1, true],
            };
            assert_eq!(
                [b > 150, g > 150, r > 150, a == 255],
                expected,
                "{picture:?} frame {i} at {p}"
            );
            // Halfway out, only the smaller pane should reveal the red
            // channel of the wall while the pickup is present.
            if let Picture::Glass(pane) = picture {
                let red = pixels[p + 4 * (h / 8) + 2];
                assert_eq!(
                    red > 150,
                    tick == 1 || pane == Pane::Small,
                    "{picture:?} frame {i}"
                );
            }
        }
    }
}

#[test]
fn texture_draw_fault_identifies_the_confirmed_picture() {
    let entry = ENTRY.replace(
        "local s = view.sample",
        "local s = view.sample; assert(s.x[1] ~= s.pickup)",
    );
    let mut c = Case::with_project("texture-fault", PROJECT, &entry);
    c.command = "check-texture";
    // Contact occurs only on tick 1. Check it as both the final and
    // penultimate picture, including on hosts without a graphics adapter.
    for ticks in [2, 3] {
        let name = ticks.to_string();
        c.put("both.bin", &script(b"PPHHRRPP")[..88 * ticks]);
        c.invoke(&name, &name, BOTH, 4);
        let r: Value =
            serde_json::from_slice(&fs::read(c.cwd.join(name).join("report.json")).unwrap())
                .unwrap();
        assert_eq!(r["phase"], "draw");
        assert_eq!(r["failed_tick"], 1);
        assert_eq!(r["last_confirmed"], ticks - 1);
    }
}

#[test]
fn mesh_draw_without_an_asset_is_rejected_before_opening_devices() {
    let mut c = Case::new("mesh-required");
    c.export(&PROJECT.replace("mesh = \"pickup\"\n", ""), ENTRY);
    for mode in ["window", "check-window", "check-texture"] {
        c.command = mode;
        c.invoke(mode, "4", BOTH, 3);
        let report: Value =
            serde_json::from_slice(&fs::read(c.cwd.join(mode).join("report.json")).unwrap())
                .unwrap();
        assert_eq!(report["reason"], "missing_mesh");
        assert_eq!(report["failed_tick"], if mode == "window" { 3 } else { 2 });
        assert_eq!(report["phase"], "presentation");
        assert_eq!(report["forward"], 4);
        assert!(report.get("graphics").is_none() && report["artifacts"] == json!([]));
    }
    c.command = "run";
    assert_eq!(c.run("cpu", "4", BOTH, 0)["result"], score(1, 0));
}

#[test]
fn moved_rom_draws_both_local_huds_only_on_request() {
    let mut c = Case::new("views");
    let binary = hash(CONSOLE);
    for (name, points) in [("original", 1), ("double", 2)] {
        if points == 2 {
            c.export(
                PROJECT,
                &ENTRY.replace("score[slot] += 1", "score[slot] += 2"),
            );
        }
        c.command = "run";
        let cpu = c.run(name, "4", WAIT, 0);
        assert!(cpu.get("views").is_none());
        c.command = "draw";
        let draw = c.run(&format!("draw-{name}"), "4", WAIT, 0);
        assert_eq!(draw["identity"]["player_sha256"], binary);
        assert_eq!(
            draw["identity"]["effective"],
            json!(["cpu_game", "draw_rects"])
        );
        assert_eq!(
            draw["identity"]["inputs_sha256"],
            cpu["identity"]["inputs_sha256"]
        );
        assert_eq!(draw["result"], score(0, points));
        assert_eq!(cpu["result"], draw["result"]);
        // Seed 2, wait: reset then move to -1/+1. Only slot two scored.
        let [p, a, b] = [
            [80, 40, 4, 4, 16777215],
            [68, 32, 6, 6, 65535],
            [92, 48, 6, 6, 16776960],
        ];
        assert_eq!(
            draw["views"],
            json!([
                {"slot":1,"rects":[p,a,b,[8,8,1,4,65535],[8,16,1+points*8,2,16776960]]},
                {"slot":2,"rects":[p,a,b,[8,8,1,2,65535],[8,16,1+points*8,4,16776960]]}
            ])
        );
        let solo = c.run(
            &format!("solo-{name}"),
            "4",
            &format!("{WAIT} --local-slots 2"),
            0,
        );
        assert_eq!(solo["result"], cpu["result"]);
        assert_eq!(solo["identity"]["local_slots"], json!([2]));
        assert_eq!(solo["views"], json!([draw["views"][1]]));
    }
    for (n, slots) in ["0", "3", "1,1", "1,", "2,,1", "+1", "02"]
        .iter()
        .enumerate()
    {
        let bad = c.run(
            &format!("bad-roster-{n}"),
            "4",
            &format!("{WAIT} --local-slots {slots}"),
            2,
        );
        assert_eq!(bad["reason"], "local_slots");
        assert_eq!(bad["initialized"], false);
        assert_eq!(bad["forward"], 0);
        assert!(bad.get("views").is_none());
    }
    // A second-view write must not leak the first view or a partial result.
    let bad = ENTRY.replace(
        "local s = view.sample",
        "local s = view.sample; if view.slot == 2 then s.score[1] = 9 end",
    );
    c.export(PROJECT, &bad);
    c.invoke("refused", "4", WAIT, 4);
    let r: Value =
        serde_json::from_slice(&fs::read(c.cwd.join("refused/report.json")).unwrap()).unwrap();
    assert_eq!(r["phase"], "draw");
    assert_eq!(r["forward"], 4);
    assert_eq!(r["partial"], true);
    assert!(r.get("views").is_none() && r["result"].is_null());
    c.command = "run";
    assert_eq!(c.run("still-headless", "4", WAIT, 0)["result"], score(0, 1));
}

#[test]
fn ordinary_edit_changes_confirmed_play_not_the_console() {
    let binary = hash(CONSOLE);
    let c = Case::new("rules");
    let script_only = PROJECT.replace("mesh = \"pickup\"\n", "");
    c.export(&script_only, ENTRY);
    let rom = fs::read(c.cwd.join("game.axrom")).unwrap();
    assert_eq!(&rom[4..12], b"\x02\0\x02\0\x23\0\0\0");
    assert_eq!(&rom[44..51], b"\x01\x04move\0");
    for (name, args, want, inputs) in [
        ("neutral", "--neutral", Value::Null, vec![0; 352]),
        ("both", BOTH, score(1, 0), script(b"PPHHRRPP")),
        ("wait", WAIT, score(0, 1), script(b"PPRHIRPP")),
    ] {
        let mut straight = c.run(name, "4", args, 0);
        assert_eq!(straight["result"], want);
        let id = &straight["identity"];
        assert_eq!(id["format"]["envelope"], 2);
        assert!(id.get("mesh").is_none());
        assert_eq!(id["player_sha256"], binary);
        assert_eq!(id["seed"], 2);
        assert_eq!(id["inputs_sha256"], format!("{:x}", Sha256::digest(inputs)));
        assert_eq!(id["hz"], 120);
        assert_eq!(id["paced"], false);
        straight["identity"]["paced"] = json!(true);
        assert_eq!(
            straight,
            c.run(&format!("{name}-paced"), "4", &format!("{args} --paced"), 0)
        );
    }
    let edited = ENTRY.replace("score[slot] += 1", "score[slot] += 2");
    c.export(&script_only, &edited);
    let changed = c.run("edited", "4", BOTH, 0);
    assert_eq!(changed["result"], score(2, 0));
    assert_eq!(changed["identity"]["player_sha256"], binary);
    assert_eq!(hash(CONSOLE), binary);
    assert_eq!(changed["limits"]["timeout_seconds"], 60);
    let long = c.run("long", "4097", "--neutral", 0);
    assert_eq!(long["limits"]["attempts"], 8194);
    assert_eq!(long["limits"]["updates"], 8194);
    assert_eq!(long["limits"]["timeout_seconds"], 61);
}

#[test]
fn compiler_limits_are_separate_from_entry_size_and_gameplay() {
    let c = Case::new("compile");
    let mut entry = String::new();
    for name in ["comment", "literals"] {
        if name == "literals" {
            entry = format!("local data = {{{}}}\n", "1234,".repeat(12_000));
        }
        entry.push_str(ENTRY);
        entry.push_str("\n--");
        entry.push_str(&"x".repeat(65536 - entry.len()));
        c.export(PROJECT, &entry);
        let r = c.run(name, "4", BOTH, 0);
        assert_eq!(r["result"], score(1, 0));
        assert_eq!(r["limits"]["compiler_process_bytes"], 128 << 20);
        assert_eq!(r["limits"]["compiler_cpu_seconds"], 1);
    }
    entry.push('x');
    c.export(PROJECT, &entry);
    assert_eq!(c.run("over", "4", BOTH, 0)["result"], score(1, 0));

    // A small compressed ROM can still exceed the private bytecode pipe.
    // Refuse before replacing the playable file, regardless of input length.
    let cart = c.cwd.join("game.axrom");
    let previous = hash(&cart);
    c.put("ax.toml", PROJECT);
    c.put("mesh.json", MESH);
    c.put(
        "main.luau",
        format!(
            "local text = [[{}]]\nassert(text ~= '')\n{ENTRY}",
            "x".repeat(ax_core::game::Game::COMPILER_REPLY)
        ),
    );
    let out = export_command().arg(&c.cwd).arg(&cart).output().unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Game compiler stopped"),
        "{out:?}"
    );
    assert_eq!(hash(&cart), previous);
    assert_eq!(c.run("preserved", "4", BOTH, 0)["result"], score(1, 0));
}

#[test]
fn canonical_actions_and_compatibility_aliases_reach_the_console() {
    let c = Case::new("canonical");
    let mut actions: Vec<_> = (0..33).map(|i| (format!("b{i}"), "button")).collect();
    actions.extend([("look".into(), "delta"), ("wheel".into(), "delta")]);
    let project = PROJECT.replace(r#"[["move", "button"]]"#, &json!(actions).to_string());
    let entry = r#"
        local first = ax.random_u16()
        local second
        return {
            init = function() second = random_u16() end,
            update = function()
                local s = ax.input(1)
                assert(s.buttons.held[1] == 256 and s.buttons.held[2] == 1 and s.held == 0)
                assert(s.buttons.pressed[1] == 256 and s.pressed == 0)
                assert(ax.held(1,9) and ax.pressed(1,9) and ax.held(1,33))
                assert(not ax.pressed(1,33) and ax.held(1,64)==false)
                assert(not ax.held(2,1) and ax.pressed(2,1)==true and ax.released(2,1)==true)
                assert(s.deltas[1][1] == -18 and s.deltas[1][2] == 19)
                assert(s.deltas[2][1] == 32767 and s.deltas[2][2] == -21)
                assert(s.motion[1] == -18 and s.motion[2] == 19)
                ax.finish_match({scores = {first, second}})
            end,
            draw = function() end,
        }
    "#;
    c.export(&project, entry);
    let schema: Vec<_> = actions
        .iter()
        .map(|(name, kind)| json!({"name":name,"kind":kind}))
        .collect();
    c.put(
        "actions.json",
        json!({"version":1,"actions":schema}).to_string(),
    );
    // Slot 1 holds bits 8 and 32, newly pressing bit 8. Slot 2 taps within the tick.
    let mut tick = [0; 88];
    tick[44 + 8] = 1;
    tick[44 + 16] = 1;
    tick[1] = 1;
    tick[4] = 1;
    tick[9] = 1;
    tick[36..44].copy_from_slice(&[0xee, 0xff, 19, 0, 0xff, 0x7f, 0xeb, 0xff]);
    c.put("tick.bin", tick);
    let r = c.run(
        "mixed",
        "1",
        "--input-schema actions.json --inputs tick.bin",
        0,
    );
    // First two pinned Luau draws for seed 2, not two separately seeded streams.
    assert_eq!(r["result"]["tick"], 0);
    assert_eq!(
        r["result"]["outcome"]["values"],
        json!({"1":16692,"2":18192})
    );
}

#[test]
fn declarations_are_independent_and_ordered() {
    let c = Case::new("actions");
    let declaration = r#"actions = [["move", "button"]]"#;
    c.export(&PROJECT.replace(declaration, ""), ENTRY);
    assert_eq!(c.run("absent", "4", BOTH, 3)["reason"], "missing_schema");
    c.export(&PROJECT.replace(declaration, "actions = []"), ENTRY);
    c.run("empty", "4", "--neutral", 0);
    c.run("not-empty", "4", BOTH, 2);

    let two = PROJECT.replace(
        declaration,
        "actions = [['move','button'],['aim','vector']]",
    );
    c.export(&two, ENTRY);
    let ordered = r#"{"version":1,"actions":[{"name":"move","kind":"button"},{"name":"aim","kind":"vector"}]}"#;
    c.put("move.json", ordered);
    assert_eq!(c.run("ordered", "4", BOTH, 0)["result"], score(1, 0));
    c.put("move.json", ordered.replace("vector", "delta"));
    assert_eq!(c.run("kind", "4", BOTH, 2)["field"], "actions[1].kind");
    c.put("move.json", ordered);
    c.export(
        &two.replace(
            "['move','button'],['aim','vector']",
            "['aim','vector'],['move','button']",
        ),
        ENTRY,
    );
    assert_eq!(c.run("order", "4", BOTH, 2)["field"], "actions[0].name");
    let mut bad = fs::read(c.cwd.join("game.axrom")).unwrap();
    bad[44] = 1;
    c.put("game.axrom", bad);
    c.run("trailing", "4", BOTH, 3);
}

#[test]
fn session_roster() {
    let c = Case::with_project(
        "query-roster",
        include_str!("../examples/queries/ax.toml"),
        include_str!("../examples/queries/main.luau"),
    );
    let session = include_str!("../examples/pickup/session.json");
    c.put("session.json", session);
    let good = c.run("control", "14", "--neutral", 0);
    assert_eq!(good["result"]["outcome"]["values"], json!({"1":126,"2":3}));
    for (name, field, value) in [
        ("zero", "player_count", json!(0)),
        ("over", "player_count", json!(17)),
        ("teams", "teams", json!([1])),
        ("saves", "starting_saves", json!([null])),
        ("slots", "slots", json!([2, 1])),
        ("multiple", "teams", json!([])),
    ] {
        let mut bad: Value = serde_json::from_str(session).unwrap();
        bad[field] = value;
        if name == "multiple" {
            bad["starting_saves"] = json!([]);
            bad["slots"] = json!([]);
        }
        c.put("session.json", bad.to_string());
        let r = c.run(name, "14", "--neutral", 2);
        assert_eq!(r["reason"], "invalid_roster");
        assert_eq!(r["field"], format!("session.{field}"));
    }
    c.put("session.json", session);
    assert_eq!(c.run("recovered", "14", "--neutral", 0), good);
}

#[test]
fn admission_and_output_fail_closed() {
    let c = Case::new("admission");
    c.export(&PROJECT.replace("mesh = \"pickup\"\n", ""), ENTRY);
    let good = fs::read(c.cwd.join("game.axrom")).unwrap();
    for (name, at, byte) in [
        ("magic", 0, 0),
        ("version", 4, 3),
        ("schema", 6, 3),
        ("count", 44, 71),
        ("name", 45, 255),
        ("kind", 50, 4),
    ] {
        let mut bad = good.clone();
        bad[at] = byte;
        c.put("game.axrom", bad);
        c.run(name, "4", BOTH, 3);
    }
    let inject = |code: &[u8]| {
        let compressed = frame::encode(code, 1);
        let mut bad = good[..51].to_vec();
        bad[12..16].copy_from_slice(&(compressed.len() as u32).to_le_bytes());
        bad.extend((code.len() as u32).to_le_bytes());
        bad.extend(compressed);
        c.put("game.axrom", bad);
    };
    inject(b"return require('private')");
    assert_eq!(c.run("import", "4", BOTH, 3)["phase"], "compile");
    for (name, prefix) in [
        ("optimize", "--!optimize 2"),
        ("native", "--!native"),
        ("attribute", "@native local function f() end"),
        ("iteration", "for k in {} do end"),
        ("length", "local n=#(2^3)"),
        ("interp", "local s=`{ipairs}`"),
        ("type-interp", "type A = typeof(`id {2^3}`)"),
        ("type-pack", "type F = () -> (number, typeof(#{ipairs}))"),
        ("numeric", "local n=2^3"),
        ("cr", "-- comment\rhidden"),
    ] {
        inject(format!("{prefix}\n{ENTRY}").as_bytes());
        let report = c.run(name, "4", BOTH, 3);
        assert_eq!(report["reason"], "invalid_source");
        assert_eq!(report["phase"], "compile");
    }
    inject(b"return { private = ");
    assert_eq!(c.run("syntax", "4", BOTH, 3)["reason"], "invalid_source");
    inject(&mlua::chunk::Compiler::new().compile(ENTRY).unwrap());
    assert!(
        c.run("bytecode", "4", BOTH, 3)["detail"]
            .as_str()
            .unwrap()
            .contains("bytecode")
    );
    let mut oversize = good.clone();
    oversize.resize(16_777_217, 0);
    c.put("game.axrom", oversize);
    assert!(
        c.run("oversize", "4", BOTH, 3)["detail"]
            .as_str()
            .unwrap()
            .contains("exceeds")
    );
    c.put("game.axrom", good);
    for n in ["0", "65536"] {
        c.run(n, n, "--neutral", 2);
    }
    for (name, from, to) in [
        ("slots", "[1,2]", "[2,1]"),
        ("teams", "\"teams\":[1,2]", "\"teams\":[1,1]"),
        ("seed", "\"seed\":2,", ""),
        ("save", "null,null", "null,1"),
        ("dup", "\"spawn_distance\":2", "\"a\":1,\"a\":2"),
    ] {
        c.put("session.json", SESSION.replace(from, to));
        c.run(name, "4", BOTH, 2);
    }
    c.put("session.json", SESSION);
    c.put("move.json", SCHEMA.replace("move", "fire"));
    let r = c.run("renamed", "4", BOTH, 2);
    assert_eq!(r["reason"], "schema_mismatch");
    assert_eq!(r["field"], "actions[0].name");
    assert!(r["failed_tick"].is_null());
    c.put(
        "move.json",
        r#"{"version":1,"actions":[["move","button"]]}"#,
    );
    c.run("unnamed", "4", BOTH, 2);
    c.put(
        "move.json",
        SCHEMA.replace(r#""button""#, r#"{"button":null}"#),
    );
    c.run("wrong-type", "4", BOTH, 2);
    c.put("move.json", format!("{SCHEMA}{}", " ".repeat(16384)));
    c.run("oversize-json", "4", BOTH, 2);
    c.put("move.json", SCHEMA);
    let mut data = script(b"PPHHRRPP");
    c.put("both.bin", &data[..351]);
    assert_eq!(c.run("short", "4", BOTH, 2)["failed_tick"], 3);
    data[44 * 5] = 2;
    c.put("both.bin", &data);
    assert_eq!(c.run("undeclared", "4", BOTH, 2)["failed_tick"], 2);
    data.push(0);
    c.put("both.bin", data);
    c.run("extra", "4", BOTH, 2);
    c.run("missing", "4", "--inputs both.bin", 2);
    c.run("device", "4", "--input-schema NUL --inputs both.bin", 2);
    c.run(
        "absent",
        "4",
        "--input-schema absent.json --inputs both.bin",
        5,
    );
    let before = hash(c.cwd.join("short/report.json"));
    c.invoke("short", "4", WAIT, 5);
    assert_eq!(hash(c.cwd.join("short/report.json")), before);
    c.invoke("../escape", "4", WAIT, 2);
    assert!(!c.root.join("escape").exists());
    c.invoke(c.root.to_str().unwrap(), "4", WAIT, 2);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("wait.bin", c.cwd.join("link")).unwrap();
        c.run("symlink", "4", "--input-schema move.json --inputs link", 2);
        std::os::unix::fs::symlink("..", c.cwd.join("dirlink")).unwrap();
        c.invoke("dirlink", "4", WAIT, 5);
        assert!(!c.root.join("report.json").exists());
    }
    assert_eq!(c.run("retry", "4", WAIT, 0)["result"], score(0, 1));
}

#[test]
fn collected_updates_or_terminal_fault() {
    // Each call creates a different 2 MiB string plus its predecessors.
    // Six successful calls cannot fit without reclaiming the dead strings.
    let entry = r#"
        local n=0
        return {init=function() end, draw=function() end, update=function()
            n+=1
            if n==2 then ax.finish_match({scores={n,7}}) end
            local x=n..''
            for i=1,21 do x=x..x end
        end}
    "#;
    let c = Case::with_project("collection", PROJECT, entry);
    let ok = c.run("at", "6", "--neutral", 0);
    assert_eq!(ok["result"], score(2, 7));
    assert_eq!(ok["limits"]["vm_heap_bytes"], 8 << 20);
    assert_eq!(ok["limits"]["startup_work"], 25_096_000);
    let load = &ok["limits"]["load"];
    let peak = load["init_heap_peak_bytes"].as_u64().unwrap();
    assert!((load["luau_bytes"].as_u64().unwrap()..=8 << 20).contains(&peak));
    assert_eq!(ok["limits"]["base_work"], 10_000);
    assert_eq!(ok["limits"]["work_per_update"], 25_000);
    assert_eq!(ok["limits"]["work_per_view"], 40_000);
    let peak = ok["limits"]["peak_update_luau_bytes"].as_u64().unwrap();
    assert!(peak > 0 && peak <= 8 << 20);
    // The same pressure before init has no post-collection measurement.
    c.export(
        PROJECT,
        &format!("local x='x' for i=1,24 do x=x..x end\n{entry}"),
    );
    let failed = c.run("load-heap", "6", "--neutral", 4);
    assert_eq!(failed["phase"], "load");
    assert_eq!(failed["reason"], "memory_budget");
    let load = &failed["limits"]["load"];
    let peak = load["heap_peak_bytes"].as_u64().unwrap();
    let used = load["refusal"]["used_bytes"].as_u64().unwrap();
    let request = load["refusal"]["requested_bytes"].as_u64().unwrap();
    assert!(used > 0 && used <= peak && peak <= 8 << 20);
    assert!(
        request > 0
            && failed["detail"]
                .as_str()
                .unwrap()
                .contains(&request.to_string())
    );
    assert!(load.get("luau_bytes").is_none());
    assert!(failed["limits"].get("peak_update_luau_bytes").is_none());
    assert!(load["module_work"].as_u64().unwrap() > 0);
    assert!(load.get("init_work").is_none());
    for (reason, body) in [
        ("memory_budget", "x=x..x"),
        ("work_budget", "for i=1,25000 do end"),
    ] {
        c.export(
            PROJECT,
            &entry.replace(
                "do x=x..x end",
                &format!("do x=x..x end; if n==2 then {body} end"),
            ),
        );
        let r = c.run(reason, "6", "--neutral", 4);
        assert_eq!(r["reason"], reason);
        assert_eq!(r["phase"], "update");
        assert!(r["limits"]["load"].get("refusal").is_none());
        assert_eq!(r["failed_tick"], 1);
        assert_eq!(r["forward"], 1);
        assert_eq!(r["last_confirmed"], 0);
        assert!(r["limits"]["peak_update_luau_bytes"].is_u64());
        assert_eq!(r, c.run(&format!("repeat-{reason}"), "6", "--neutral", 4));
    }
    c.export(
        PROJECT,
        "return {init=function() end, draw=function() end, update=function() error('first update') end}",
    );
    let first = c.run("first-fault", "6", "--neutral", 4);
    assert_eq!(first["phase"], "update");
    assert_eq!(first["failed_tick"], 0);
    assert_eq!(first["forward"], 0);
    assert_eq!(first["last_confirmed"], Value::Null);
    assert!(first["limits"].get("peak_update_luau_bytes").is_none());
    c.export(PROJECT, entry);
    assert_eq!(ok, c.run("fresh", "6", "--neutral", 0));
}

#[path = "support/access_diff.rs"]
mod access_diff;
#[allow(dead_code)]
#[path = "support/conformance.rs"]
mod conformance;
const ACCESS_TEST: &str = "--test console profile_access";

fn access_report(c: &Case, name: &str, exit: i32) -> Value {
    // Keep the shared exit, privacy and report assertions intact. A failed
    // invocation has no trustworthy report to include in the diagnostic.
    std::panic::catch_unwind(|| c.run(name, "4", BOTH, exit)).unwrap_or_else(|_| {
        panic!(
            "{}",
            access_diff::diff(
                "Game",
                name,
                json!({"exit":exit,"report":"valid"}),
                json!({"fault":"Console invocation or report failed"})
            )
        )
    })
}

fn access_value(path: &str, expected: Value, actual: &Value) {
    if actual != &expected {
        panic!(
            "{}",
            access_diff::diff("Game", path, expected, actual.clone())
        );
    }
}

#[test]
fn luau_conformance_shared_fragment() {
    ax_compile_worker();
    let fragment = conformance::load_fragment();
    assert_eq!(fragment.slices.len(), 2);
    let source = conformance::game_source(&fragment.fixture, &fragment.expected);
    let c = Case::with_project("luau-fragment", PROJECT, &source);
    let report = c.run("fragment", "1", "--neutral", 0);
    assert_eq!(report["result"]["tick"], 0);
    assert_eq!(report["result"]["outcome"]["kind"], "draw");
    assert_eq!(report["result"]["outcome"]["values"], json!({}));
    println!(
        "fragment {}: {} {}",
        fragment.id, report["identity"]["rom_sha256"], report["result"]
    );
    let wrong = conformance::mismatched(&fragment.expected, "guard.arithmetic");
    assert_eq!(wrong["guard.arithmetic"]["readonly"], json!(true));
    let bad = conformance::game_source(&fragment.fixture, &wrong);
    let c = Case::with_project("luau-fragment-mismatch", PROJECT, &bad);
    let fault = c.run("mismatch", "1", "--neutral", 4);
    assert_eq!(fault["phase"], "init");
    assert_eq!(fault["reason"], "guest_error");
    assert_eq!(fault["initialized"], false);
    println!("deliberate readonly mismatch: {}", fault["reason"]);
}

#[test]
fn profile_access() {
    let entry = include_str!("fixtures/access.luau");
    let mut c = Case::with_project("access", PROJECT, entry);
    c.command = "draw";
    let report = access_report(&c, "access", 0);
    access_value("finish_match.result", score(2, 3), &report["result"]);
    access_value(
        "draw.rect",
        json!([[1, 2, 3, 4, 5]]),
        &report["views"][0]["rects"],
    );
    println!("access: {} {}", report["identity"], report["result"]);
    c.command = "run";
    for (name, statement) in [
        ("phase", "ax.input(1)"),
        ("held", "ax.held(1,1)"),
        ("pressed", "ax.pressed(1,1)"),
        ("released", "ax.released(1,1)"),
        ("readonly", "ax.session = error"),
        ("method", "local replaced = ('abc'):gsub('a', '%2')"),
        ("frozen-string", "rawset(string, 'len', error)"),
        ("frozen-table", "table.clone = error"),
        ("length-type", "local n = string.len({})"),
        (
            "length-overflow",
            "local t={} local k=1 for i=0,31 do t[k]=i k*=2 end local n=#t",
        ),
        ("insert-arg", "table.insert({}, 0.5, 1)"),
        ("remove-arg", "table.remove({1}, 1/0)"),
        ("insert-frozen", "table.insert(table, 2)"),
        ("remove-frozen", "table.remove(ax.session().slots)"),
        ("clone-type", "local t = table.clone('text')"),
        ("identity", "local s = ('%s'):format({})"),
        ("clock", "local t = os.clock()"),
        ("debug", "local d = debug; local trace = d.traceback()"),
        (
            "output",
            "local log = {write = print}; log.write('private')",
        ),
        ("builtin", "local n = math.sinh(-1)"),
        ("angle-type", "math.sin({})"),
        ("angle-arity", "math.atan2(1)"),
        ("power-arity", "math.pow(2)"),
        ("power-type", "math.pow(2,{})"),
        ("lerp-type", "math.lerp(1, 2, {})"),
        ("map-arity", "math.map(1, 2, 3, 4)"),
        ("fmod-type", "math.fmod({}, 3)"),
        ("angle-frozen", "rawset(math, 'cos', error)"),
        ("remainder-type", "local n = 1 % {}"),
        ("reseed", "math.randomseed(1)"),
        ("frozen-math", "local m = math; m.abs = error"),
        ("frozen-bits", "rawset(bit32, 'band', error)"),
    ] {
        c.export(
            PROJECT,
            &entry.replace(
                "init = function()",
                &format!("init = function() {statement}"),
            ),
        );
        let fault = access_report(&c, name, 4);
        access_value(&format!("{name}.phase"), json!("init"), &fault["phase"]);
        access_value(
            &format!("{name}.reason"),
            json!("guest_error"),
            &fault["reason"],
        );
    }
}

#[test]
fn callbacks_and_failed_tick_are_not_guest_diagnostics() {
    let c = Case::new("faults");
    for name in ["init", "update", "draw"] {
        let source = format!(
            "local function f() error('private') end; local c={{init=f,update=f,draw=f}}; c.{name}=false; return c"
        );
        c.export(PROJECT, &source);
        assert_eq!(c.run(name, "4", BOTH, 3)["field"], name);
    }
    c.export(PROJECT, "error('private')");
    assert_eq!(c.inspect()["execution"], "not run");
    c.put("move.json", SCHEMA.replace("move", "fire"));
    assert_eq!(
        c.run("before-load", "4", BOTH, 2)["reason"],
        "schema_mismatch"
    );
    c.put("move.json", SCHEMA);
    assert_eq!(c.run("load", "4", BOTH, 4)["phase"], "load");
    c.export(
        PROJECT,
        "local function f() end; return {init=function() error('private') end,update=f,draw=f}",
    );
    assert_eq!(c.run("bad-init", "4", BOTH, 4)["phase"], "init");
    let source = r#"
        local n
        return {init=function() assert(n==nil); n=0 end,
            draw=function() error('private draw') end,
            update=function()
                assert(fixture==nil and fixture_session==nil and os==nil and io==nil and print==nil)
                assert(ax.session().teams[2]==2 and ax.session().params.spawn_distance==2)
                n+=1
                if n==1 then ax.finish_match({scores={ax.session().seed}}) end
                if n==3 then while true do end end
                assert(n<=4)
            end}
    "#;
    c.export(PROJECT, source);
    let work = c.run("work", "4", WAIT, 4);
    assert_eq!(work["failed_tick"], 2);
    assert_eq!(work["forward"], 2);
    assert_eq!(work["last_confirmed"], 1);
    assert_eq!(work["reason"], "work_budget");
    assert_eq!(work, c.run("repeat", "4", WAIT, 4));
    c.export(
        PROJECT,
        &source.replace(
            "while true do end",
            "error('private VM work budget exhausted',0)",
        ),
    );
    assert_eq!(c.run("guest", "4", WAIT, 4)["reason"], "guest_error");
    c.export(
        PROJECT,
        &source.replace("while true do end", "local x='x'; for i=1,24 do x=x..x end"),
    );
    assert_eq!(c.run("heap", "4", WAIT, 4)["reason"], "memory_budget");
    // A fresh installation and its compiler still work after a failed Game.
    c.export(PROJECT, &format!("{ENTRY}--{}", "x".repeat(65536)));
    assert_eq!(c.run("compiler", "4", WAIT, 0)["result"], score(0, 1));
    c.export(PROJECT, &source.replace("while true do end", ""));
    c.put("session.json", SESSION.replace("\"seed\":2", "\"seed\":73"));
    let r = c.run("retry", "4", WAIT, 0);
    assert_eq!(r["result"]["tick"], 0);
    assert_eq!(r["result"]["outcome"]["values"], json!({"1":73}));
}

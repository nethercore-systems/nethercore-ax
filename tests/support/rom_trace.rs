//! Production Game observations, not checkpoint bytes or a cartridge API.
use super::*;
use ax_core::{
    Sample, Step,
    cartridge::budget::{Budgets, CartridgeSlot},
    game::{Checkpoint, Context, Delivery, Fault, Game, MatchResult, View},
};
use ax_graphics::canvas::Image;
use ggrs::{GameStateCell, GgrsRequest::*, InputStatus};

// View's public receipt deliberately projects only rectangles. Preserve painter
// order and exact binary32 components (including the sign of zero) here.
fn observe(view: &View, at: &str) -> Value {
    let meshes: Vec<_> = view
        .meshes
        .iter()
        .map(|m| {
            let s = m.surface;
            let (clip, seconds) = match m.motion {
                ax_core::game::Motion::Rest => (0, None),
                ax_core::game::Motion::Clip(slot, t) => (slot, Some(t)),
                ax_core::game::Motion::Joints { .. } => panic!("{at} unexpected edited pose"),
            };
            json!({"offset":m.offset.map(f32::to_bits), "rgb":m.rgb, "clip":clip,
            "seconds":seconds.map(f32::to_bits), "standard":m.standard.map(|v| v.map(f32::to_bits)),
            "surface":[s.opacity.to_bits(),s.ao.to_bits(),s.glow.to_bits(),s.flags,s.maps,s.emissive.map(f32::to_bits)]})
        })
        .collect();
    let mut bytes = vec![];
    let hud: Vec<_> = view
        .hud
        .iter()
        .map(|q| {
            let image = match q.image {
                Image::Sprite(id, src) => json!(["sprite", id, src]),
                Image::Glyph(font, code) => {
                    bytes.extend_from_slice(
                        char::from_u32(code)
                            .unwrap_or_else(|| panic!("{at} hud glyph {code}"))
                            .encode_utf8(&mut [0; 4])
                            .as_bytes(),
                    );
                    json!(["glyph", font, code])
                }
            };
            json!([image, q.dst, q.rgba, q.clip])
        })
        .collect();
    assert_eq!(bytes, "A\0é".as_bytes(), "{at} bytes");
    assert_eq!(view.rects.len(), 13, "{at} rects");
    let tags: Vec<_> = view.rects[2..].iter().map(|r| r[1]).collect();
    assert_eq!(tags, (1..=11).collect::<Vec<_>>(), "{at} tags");
    json!({"slot":view.slot,"rects":view.rects,"meshes":meshes,"canvas":view.canvas,
        "hud":hud,"bytes":bytes,"tags":tags})
}

fn dispatch(
    game: &mut Game,
    step: Step<Checkpoint>,
    published: &mut Vec<MatchResult>,
) -> Result<u16, Fault> {
    let mut step = Some(step);
    game.dispatch_checked(
        Duration::from_secs(1),
        1,
        |_| Ok(step.take().unwrap()),
        |r| published.push(r.clone()),
    )
}

fn checked<T>(
    result: Result<T, Fault>,
    at: &str,
    operation: &str,
    identity: &Value,
) -> Result<T, String> {
    result.map_err(|e| format!("{at} {operation}: {e:?}; {identity}"))
}

pub(super) fn advance(
    pair: [Sample; 2],
    status: InputStatus,
) -> ggrs::GgrsRequest<ax_core::Ax<Checkpoint>> {
    AdvanceFrame {
        inputs: pair.into_iter().map(|s| (s, status)).collect(),
    }
}

#[test]
fn pickup_round_buttons() {
    let c = Case::with_project(
        "round-buttons",
        PROJECT,
        include_str!("../../examples/pickup/round.luau"),
    );
    println!("DevKit {}", hash(DEVKIT));
    // Six held ticks reach the pickup. Release seat one a tick early to lose the tie.
    for (name, finish, mut want) in [
        ("tie", b"HHHHRRII", score(1, 0)),
        ("early", b"HHRHIRII", score(0, 1)),
    ] {
        c.put("race.bin", [script(b"PPHHHHHH"), script(finish)].concat());
        let r = c.run(name, "8", "--input-schema move.json --inputs race.bin", 0);
        assert_eq!(r["identity"]["player_sha256"], hash(CONSOLE));
        assert_eq!(r["identity"]["inputs_sha256"], hash(c.cwd.join("race.bin")));
        want["tick"] = json!(5);
        assert_eq!(r["result"], want);
        println!("{name}: {} {}", r["identity"], r["result"]);
    }
}

#[test]
fn production_rom() {
    ax_compile_worker();
    let source = include_str!("../fixtures/trace.luau");
    let mut c = Case::with_project("rom-trace", PROJECT, source);
    c.put("session.json", SESSION.replace("\"seed\":2", "\"seed\":7"));
    let mut trace = json!({"build":{"console":hash(CONSOLE),"devkit":hash(DEVKIT),
        "test":hash(std::env::current_exe().unwrap()),"os":std::env::consts::OS},
        "rom":hash(c.cwd.join("game.axrom")),"seed":7,"inputs":hash(c.cwd.join("wait.bin")),
        "session":hash(c.cwd.join("session.json"))});
    println!("ROM trace identity {trace}");
    let identity = trace.clone();
    let mut want = score(320, 149480); // seed 7: init and three pinned PCG draws
    want["tick"] = json!(2);
    let cpu = c.run("no-draw", "4", WAIT, 0);
    assert_eq!(cpu["result"], want, "no_draw tick 2 result: {identity}");
    assert_eq!(
        cpu["identity"]["inputs_sha256"], trace["inputs"],
        "no_draw inputs"
    );
    assert_eq!(
        cpu["identity"]["player_sha256"], trace["build"]["console"],
        "no_draw build"
    );
    trace["no_draw"] = cpu["result"].clone();
    c.command = "draw";
    let cold = c.run("cold", "4", WAIT, 0);
    let repeat = c.run("repeat", "4", WAIT, 0);
    assert_eq!(cold["result"], want, "cold tick 2 result: {identity}");
    assert_eq!(repeat["result"], want, "repeat tick 2 result: {identity}");
    assert_eq!(
        cold["views"], repeat["views"],
        "cold/repeat tick 3 views: {identity}"
    );
    trace["cold"] = cold["views"].clone();
    let changed = c.run("changed-input", "4", BOTH, 0);
    assert_eq!(
        changed["identity"]["inputs_sha256"],
        hash(c.cwd.join("both.bin"))
    );
    assert_eq!(
        changed["result"],
        score(33, 121159),
        "changed_input tick 1 result: {}",
        changed["identity"]
    );
    trace["changed_input"] = json!([changed["identity"]["inputs_sha256"], changed["result"]]);
    c.put("session.json", SESSION);
    let seed = c.run("changed-seed", "4", WAIT, 0);
    assert_eq!(seed["identity"]["seed"], 2);
    let mut other = score(320, 152980);
    other["tick"] = json!(2);
    assert_eq!(
        seed["result"], other,
        "changed_seed tick 2 result: {}",
        seed["identity"]
    );
    trace["changed_seed"] = json!([seed["identity"]["seed"], seed["result"]]);
    c.put("session.json", SESSION.replace("\"seed\":2", "\"seed\":7"));
    c.put("fault.bin", script(b"PPRRIIPP"));
    c.command = "run";
    let fault = c.run(
        "immutable",
        "4",
        "--input-schema move.json --inputs fault.bin",
        4,
    );
    trace["fault"] = json!([
        fault["failed_tick"],
        fault["reason"],
        fault["phase"],
        fault["identity"]["inputs_sha256"]
    ]);
    assert_eq!(fault["failed_tick"], 1);
    assert_eq!(fault["reason"], "guest_error");
    assert_eq!(fault["phase"], "update");
    assert_eq!(
        fault["identity"]["inputs_sha256"],
        hash(c.cwd.join("fault.bin"))
    );

    let ctx = Context {
        version: 1,
        mode: "pickup-duel".into(),
        teams: vec![Some(1), Some(2)],
        seed: 7,
        params: [("spawn_distance".into(), 2)].into(),
    };
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    slot.read_rom(
        fs::File::open(c.cwd.join("game.axrom")).unwrap(),
        Some(&ctx),
    )
    .unwrap();
    let start = || Game::from_rom(slot.installed().unwrap(), &ctx, Delivery::Live).unwrap();
    let mut samples = [[Sample::default(); 2]; 4];
    for (s, b) in samples.iter_mut().flatten().zip(b"PPRHIRPP") {
        s.buttons.held = u64::from(matches!(b, b'P' | b'H'));
        s.buttons.pressed = u64::from(*b == b'P');
        s.buttons.released = u64::from(*b == b'R');
    }
    assert_eq!(
        samples
            .iter()
            .flatten()
            .flat_map(|s| s.to_le_bytes())
            .collect::<Vec<_>>(),
        script(b"PPRHIRPP")
    );
    let mut published = vec![];
    // The same failing update during correction must not publish the prediction.
    let mut faulty = start();
    let confirmed = InputStatus::Confirmed;
    let first = advance(samples[0], confirmed);
    dispatch(&mut faulty, (vec![first], 0), &mut published).expect("fault tick 0 advance");
    let cell = GameStateCell::default();
    let save = SaveGameState {
        cell: cell.clone(),
        frame: 1,
    };
    let held = advance([samples[1][1]; 2], InputStatus::Predicted);
    dispatch(&mut faulty, (vec![save, held], 0), &mut published).expect("fault tick 1 prediction");
    let load = LoadGameState { cell, frame: 1 };
    let released = advance([samples[1][0]; 2], confirmed);
    let error = dispatch(&mut faulty, (vec![load, released], 1), &mut published);
    assert!(
        matches!(error, Err(Fault::Guest("update", None))),
        "fault tick 1 replay: {error:?}"
    );
    // Exercise the same pre-trace diagnostic on a real failed dispatch.
    let mut fault_identity = identity.clone();
    fault_identity["inputs"] = trace["fault"][3].clone();
    let diagnostic = checked(error, "fault tick 1", "replay", &fault_identity).unwrap_err();
    assert!(diagnostic.starts_with("fault tick 1 replay: Guest(\"update\", None)"));
    assert!(diagnostic.contains(&fault_identity.to_string()));
    assert_eq!(faulty.frame(), 1);
    assert_eq!(faulty.work().restores, 1);
    assert!(published.is_empty());

    let mut foreign = start();
    for (name, draws, restores) in [("straight", 1, 0), ("frequent", 3, 0), ("corrected", 1, 2)] {
        let mut game = start();
        let mut rows = vec![];
        published.clear();
        for (tick, pair) in samples.into_iter().enumerate() {
            let frame = tick as i32;
            let at = format!("{name} tick {tick}");
            let run = |result: Result<u16, Fault>, operation: &str, expected| {
                let ran =
                    checked(result, &at, operation, &identity).unwrap_or_else(|e| panic!("{e}"));
                assert_eq!(ran, expected, "{at} {operation}");
            };
            let draw = |game: &mut Game, slot, operation: &str| {
                let views = checked(game.draw(&[slot]), &at, operation, &identity)
                    .unwrap_or_else(|e| panic!("{e}"));
                assert_eq!(views.len(), 1, "{at} {operation} views");
                observe(&views[0], &format!("{at} {operation}"))
            };
            let actual = || advance(pair, InputStatus::Confirmed);
            if restores > 0 {
                let cell = GameStateCell::default();
                let save = SaveGameState {
                    cell: cell.clone(),
                    frame,
                };
                let load = || LoadGameState {
                    cell: cell.clone(),
                    frame,
                };
                // Predict held without edges at tick 1. This branch allocates
                // extra tables and finishes early, just like changed-input.
                let mut guess = pair;
                if tick == 1 {
                    guess[0] = pair[1];
                }
                let before = published.clone();
                let predicted = advance(guess, InputStatus::Predicted);
                let step = (vec![save, predicted], frame - 1);
                run(dispatch(&mut game, step, &mut published), "prediction", 1);
                if tick == 0 {
                    let error = dispatch(&mut foreign, (vec![load()], -1), &mut published);
                    assert!(
                        matches!(error, Err(Fault::Host(s)) if s == "incompatible Game checkpoint"),
                        "{at} foreign restore"
                    );
                }
                if tick == 1 {
                    let prediction = draw(&mut game, None, "prediction draw");
                    assert_eq!(prediction["rects"][0][1], 33, "{at} prediction rects");
                    trace["prediction"] = prediction;
                }
                for _ in 0..restores {
                    let replay = (vec![load(), actual()], frame - 1);
                    run(dispatch(&mut game, replay, &mut published), "replay", 0);
                }
                if tick == 2 {
                    // The pending result must survive a checkpoint too. Clearing
                    // every candidate would pass the earlier retraction check.
                    let cell = GameStateCell::default();
                    let save = SaveGameState {
                        cell: cell.clone(),
                        frame: 3,
                    };
                    let load = LoadGameState { cell, frame: 3 };
                    let pending = (vec![save, load], 1);
                    run(
                        dispatch(&mut game, pending, &mut published),
                        "pending restore",
                        0,
                    );
                }
                assert_eq!(published, before, "{at} premature publication");
                run(
                    dispatch(&mut game, (vec![], frame), &mut published),
                    "confirmation",
                    0,
                );
            } else {
                let step = (vec![actual()], frame);
                run(dispatch(&mut game, step, &mut published), "dispatch", 1);
            }
            assert_eq!(game.last_confirmed(), Some(frame), "{at} last_confirmed");
            let result = json!(game.confirmed_result());
            assert_eq!(
                result,
                if tick < 2 { Value::Null } else { want.clone() },
                "{name} tick {tick} result"
            );
            assert!(
                published.iter().eq(game.confirmed_result()),
                "{at} publication"
            );
            let view = draw(&mut game, Some(1), "draw");
            for _ in 1..draws {
                let redraw = draw(&mut game, Some(1), "redraw");
                assert_eq!(redraw, view, "{at} redraw");
            }
            if name != "straight" {
                for field in ["rects", "meshes", "canvas", "hud"] {
                    assert_eq!(
                        view[field], trace["straight"][tick]["draw"][field],
                        "{at} {field}"
                    );
                }
            }
            let rects = &view["rects"];
            assert_eq!(rects[0][1], [3, 32, 320, 3203][tick], "{at} rects history");
            if tick == 3 {
                assert_eq!(rects[1][0], rects[0][4], "{at} rects bonus");
                assert_eq!(rects, &cold["views"][0]["rects"], "{at} cold rects");
                run(
                    dispatch(&mut game, (vec![], frame), &mut published),
                    "repeat confirmation",
                    0,
                );
            }
            rows.push(json!({"tick":tick,"result":result,"draw":view}));
        }
        assert_eq!(json!(published), json!([want]), "{name} tick 3 publication");
        let w = game.work();
        let counts = (w.restores, w.resimulated, w.max_depth);
        assert_eq!(counts, if restores > 0 { (9, 8, 1) } else { (0, 0, 0) });
        if restores > 0 {
            trace["work"] = json!(w);
        }
        trace[name] = json!(rows);
    }
    // A second layout, not a different seed or input. Retain otherwise inert
    // objects across collections, including the last forward branch.
    let padded = source.replace(
        "local alias = state",
        "local alias = state\nstate.pad = {}\nfor i=1,64 do state.pad[i] = {i} end",
    );
    c.export(PROJECT, &padded);
    c.command = "draw";
    let allocated = c.run("allocated", "4", WAIT, 0);
    assert_ne!(allocated["identity"]["rom_sha256"], trace["rom"]);
    assert_eq!(
        allocated["result"], want,
        "allocated tick 2 result: {}",
        allocated["identity"]
    );
    assert_eq!(
        allocated["views"], cold["views"],
        "allocated tick 3 views: {}",
        allocated["identity"]
    );
    trace["allocated"] = json!([allocated["identity"]["rom_sha256"], allocated["views"]]);
    if let Some(path) = std::env::var_os("AX_ROM_TRACE") {
        fs::write(path, serde_json::to_vec(&trace).unwrap()).unwrap();
    }
}

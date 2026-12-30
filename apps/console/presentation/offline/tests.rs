use super::super::Screen;
use super::*;
use crate::{
    Pool,
    launcher::{Choice, Launcher, route},
};
use ax_core::cartridge::export::build;
use std::fs;

#[test]
fn pause_preserves_both_tick_phase_and_existing_debt() {
    let ns = Duration::from_nanos;
    let mut clock = ax_core::scheduler::FixedClock::default();
    let mut pause = Pause::default();
    let start = Instant::now();
    let mut origin = start;
    let wall = |n| start + ns(n);
    pause.set(true, &mut origin, wall(8_333_333), None);
    pause.set(true, &mut origin, wall(1_000_000_000), None);
    assert_eq!(pause.input_time(wall(3_100_000_000)), wall(8_333_333));
    let active = |p: &Pause, t| ns(t) - p.duration(wall(t));
    assert_eq!(active(&pause, 3_100_000_000), ns(8_333_333));
    pause.set(false, &mut origin, wall(3_123_456_789), None);
    assert_eq!(crate::tick_wait(0, wall(3_123_456_789) - origin), ns(1));
    assert_eq!(clock.run_due(wall(3_123_456_790) - origin, 8, |_| true), 1);
    let second = wall(3_265_123_456);
    assert_eq!(clock.run_due(second - origin, 8, |_| true), 8);
    pause.set(true, &mut origin, second, None);
    pause.set(false, &mut origin, wall(6_987_654_321), None);
    assert_eq!(clock.run_due(wall(6_987_654_322) - origin, 8, |_| true), 8);
    assert_eq!(clock.run_due(wall(6_987_654_323) - origin, 8, |_| true), 1);
    assert_eq!(
        crate::tick_wait(18, wall(6_987_654_323) - origin),
        ns(8_333_332)
    );
    assert_eq!(active(&pause, 6_987_654_323), wall(6_987_654_323) - origin);
}

fn copy_pickup(root: &Path) -> String {
    let pickup = Path::new("examples/pickup");
    for name in ["ax.toml", "mesh.json"] {
        fs::copy(pickup.join(name), root.join(name)).unwrap();
    }
    fs::read_to_string(pickup.join("round.luau")).unwrap()
}

#[test]
fn explain_stopped_pickup_and_play_again() {
    crate::ax_compile_worker();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let source = copy_pickup(root);
    let rom = root.join("pickup.axrom");
    let budgets = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    let button = |m: &mut Launcher<'_>, key| m.event(key, [-1.; 2], |_| unreachable!()).unwrap();
    for (anchor, phase, ticks) in [
        ("local duel = {}", "load", 0),
        ("local function reset()", "init", 0),
        ("local function update()", "update   tick 6", 7),
        ("local function draw()", "draw   initial frame", 0),
        ("local function draw()", "draw   tick 0", 1),
        ("local function draw()", "draw   tick 2", 3),
        ("", "", 1),
    ] {
        let mut entry = source.clone();
        if !anchor.is_empty() {
            let stop = if ticks == 7 {
                fs::write(
                    root.join("controls.luau"),
                    "--@module game 1\r\nreturn function()\r\n    ax.input(0)\r\nend\r\n",
                )
                .unwrap();
                entry.insert_str(0, "--@import steer controls\n");
                "duel.n = (duel.n or 0) + 1 if duel.n == 7 then steer() end"
            } else {
                "assert(false, 'PRIVATE')"
            };
            entry = entry.replacen(anchor, &format!("{anchor}\n{stop}"), 1);
        }
        fs::write(root.join("main.luau"), entry).unwrap();
        let built = build(root).unwrap();
        fs::write(&rom, built.bytes()).unwrap();
        menu.select(rom.clone()).unwrap();
        button(&mut menu, "reset");
        assert!(button(&mut menu, "Enter"));
        let result = menu.play(|_, game, schema, _| {
            let mut seats = Seats::<u8>::new(&schema, 2, 0)?;
            let mut live = Offline::new(game, schema, 2)?;
            if ticks > 0 {
                live.advance(
                    Duration::from_nanos(crate::tick_deadline_ns(ticks - 1)),
                    &mut seats,
                )?;
            }
            if ticks == 3 {
                // Timed peer recordings also draw a spectator at the confirmed row.
                let _picture = crate::replay::Boundaries::default().record(
                    &mut live.game,
                    2,
                    &[None],
                    Screen::HEADLESS,
                    &budgets,
                )?;
            } else {
                Generation::default().draw(
                    &mut live.game,
                    &live.locals,
                    Screen::HEADLESS,
                    &budgets,
                )?;
            }
            Ok(false)
        });
        assert_eq!(result.is_ok(), phase.is_empty());
        menu.finish_play(result);
        button(&mut menu, "reset");
        if !phase.is_empty() {
            menu.check_report_keys();
            assert!(menu.button("copy_report").is_some());
            let lines = menu.report.join("\n");
            assert!(menu.shows(&format!("Stage    {phase}")), "{lines}");
            assert!(menu.shows("Reason   guest_error") && lines.contains("ROM "));
            assert!(!lines.contains("PRIVATE") && !lines.contains("pickup.axrom"));
            let line = menu
                .report
                .iter()
                .find_map(|s| s.strip_prefix("Linked Game line "))
                .unwrap_or_else(|| panic!("{lines}"))
                .parse::<usize>()
                .unwrap();
            if ticks == 7 {
                assert_eq!(
                    built.source_map().location(line),
                    Some(("controls.luau", 3))
                );
                assert!(!lines.contains("controls.luau"));
                assert!(menu.shows("AX call"));
            } else {
                assert_eq!(built.source_map().location(line).unwrap().0, "main.luau");
            }
            assert!(menu.report.len() <= 10 && menu.report.iter().all(|s| s.len() <= 56));
            assert!(!button(
                &mut menu,
                if ticks == 0 { "Escape" } else { "Enter" }
            ));
        }
        assert!(menu.report.is_empty() && menu.shows("My games"));
    }

    // Even a local adapter label is private. The report uses the operation
    // at which the callback was observed, never a previous Game line.
    let gpu = Generation::default();
    gpu.failure_callback()("GPU validation error");
    let adapter = serde_json::json!({"adapter":"PRIVATE", "backend":"Dx12"});
    for (submitted, step) in [(None, "loading the scene"), (Some(1), "displaying a frame")] {
        let err = gpu.check_device(&adapter, submitted).unwrap_err();
        assert!(err.detail.as_deref().unwrap().contains("PRIVATE"));
        menu.select(rom.clone()).unwrap();
        menu.finish_play(Err(err.into()));
        button(&mut menu, "reset");
        menu.check_report_keys();
        let lines = menu.report.join("\n");
        assert!(
            lines.contains("device_error") && lines.contains(step),
            "{lines}"
        );
        assert!(
            lines.contains("Graphics") && !lines.contains("PRIVATE") && !lines.contains("Linked")
        );
        assert!(!button(&mut menu, "Escape"));
    }
}

#[test]
fn pickup_progress_follows_profiles_and_builds() {
    crate::ax_compile_worker();
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let a = root.join("original.axrom");
    let moved = root.join("moved.axrom");
    let b = root.join("next.axrom");
    fs::write(root.join("main.luau"), copy_pickup(root)).unwrap();
    build(root).unwrap().publish(&a).unwrap();
    let manifest = fs::read_to_string(root.join("ax.toml")).unwrap();
    fs::write(
        root.join("ax.toml"),
        format!("title='Next build'\n{manifest}"),
    )
    .unwrap();
    build(root).unwrap().publish(&b).unwrap();

    let budgets = Budgets::new(32 << 20);
    let open = |path: &Path, standalone: bool| {
        let mut menu = Launcher::new(&budgets).unwrap();
        menu.open_library(root);
        if standalone {
            menu.progress = Some(crate::launcher::progress::Progress::open(Some(root)));
        }
        menu.select(path.to_owned()).unwrap();
        menu
    };
    // Read the actual streak marks presented to the players before any input.
    let play = |menu: &mut Launcher<'_>, rounds: &[[usize; 2]], score: bool| {
        let mut run = 0;
        menu.play(|menu, game, schema, presented| {
            let mut seats = Seats::<u8>::new(&schema, 2, 0).unwrap();
            let mut live = Offline::new(game, schema, 2).unwrap();
            live.progress = menu.local_player().progress;
            let views = live.game.draw(&[Some(1), Some(2)]).unwrap();
            *presented = true;
            let mut marks = [0; 2];
            for q in &views[0].hud {
                if let [x, 36, 6, 3] = q.dst {
                    marks[usize::from(x > 80)] += 1;
                }
            }
            assert_eq!(marks, rounds[run]);
            if score {
                seats.hold_pickup();
                for tick in 1..=180 {
                    live.advance(
                        Duration::from_nanos(crate::tick_deadline_ns(tick)),
                        &mut seats,
                    )
                    .unwrap();
                }
                assert_eq!(live.game.confirmed_result().unwrap().tick, 179);
            }
            run += 1;
            Ok(run < rounds.len()) // F5 restarts with a fresh installation.
        })
        .unwrap();
        assert_eq!(run, rounds.len());
    };
    {
        let mut menu = open(&a, true);
        assert!(menu.shows("Profiles  1, 2"));
        assert!(menu.event("Enter", [-1.; 2], |_| unreachable!()).unwrap());
        play(&mut menu, &[[0, 0], [1, 0]], true);
    }
    fs::rename(&a, &moved).unwrap();
    {
        let mut menu = open(&moved, true);
        for id in ["progress", "1", "bind", "2", "done"] {
            menu.click(id, None);
        }
        assert!(menu.shows("Profiles  2, 1"));
    }
    let mut menu = open(&moved, true);
    play(&mut menu, &[[0, 2]], true);
    play(&mut menu, &[[1, 0]], false); // winner 2 saved, loser 1 explicitly cleared.
    let mut preview = open(&moved, false);
    assert!(preview.button("progress").is_none());
    play(&mut preview, &[[0, 0]], true);
    menu.click("advanced", None);
    menu.click("session", Some(Path::new("examples/pickup/session.json")));
    assert!(menu.button("progress").is_none());
    play(&mut menu, &[[0, 0]], true);
    let mut original = open(&moved, true);
    play(&mut original, &[[1, 0]], false);
    for id in ["back", "manage", "1", "remove_game"] {
        original.click(id, None);
    }

    // Copy even after forgetting the original library shortcut.
    let mut next = open(&b, true);
    play(&mut next, &[[0, 0]], false);
    for id in [
        "progress", "2", "list", "1", "cancel", "1", "confirm", "done",
    ] {
        next.click(id, None);
    }
    play(&mut open(&b, true), &[[0, 1]], false);
    for id in ["progress", "2", "reset", "confirm", "done"] {
        next.click(id, None);
    }
    play(&mut open(&b, true), &[[0, 0]], false);
    play(&mut open(&moved, true), &[[1, 0]], false);
    original.select(moved.clone()).unwrap();
    for id in ["progress", "defaults", "confirm", "done"] {
        original.click(id, None);
    }
    play(&mut open(&moved, true), &[[0, 1]], false);
    let id = crate::files::hash(&fs::read(&moved).unwrap());
    let damaged = root.join("Nethercore/AX/Progress").join(format!("{id}.2"));
    fs::write(&damaged, b"incomplete").unwrap();
    let mut menu = open(&moved, true);
    play(&mut menu, &[[0, 0]], true);
    menu.back("");
    assert!(menu.shows("Invalid progress"));
    assert_eq!(fs::read(damaged).unwrap(), b"incomplete");
}

#[test]
#[ignore = "requires an offscreen GPU adapter"]
fn room_switch() {
    use super::super::Scene;
    crate::ax_compile_worker();
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let source = root.join("source");
    fs::create_dir(&source).unwrap();
    let pickup = Path::new("examples/pickup");
    for folder in ["block", "globe"] {
        fs::create_dir(source.join(folder)).unwrap();
        let file = format!("{folder}/mesh.json");
        fs::copy(pickup.join(&file), source.join(file)).unwrap();
    }
    fs::copy(pickup.join("room.toml"), source.join("ax.toml")).unwrap();
    fs::copy(pickup.join("room.luau"), source.join("main.luau")).unwrap();
    let a = root.join("a.axrom");
    let b = root.join("b.axrom");
    build(&source).unwrap().publish(&a).unwrap();
    let file = source.join("globe/mesh.json");
    let mut globe: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    for point in globe["positions"].as_array_mut().unwrap() {
        point[0] = (point[0].as_f64().unwrap() * 0.5).into();
    }
    fs::write(file, globe.to_string()).unwrap();
    build(&source).unwrap().publish(&b).unwrap();
    // Reopen this room with a single sky, then resize without any capture.
    let sky = root.join("sky.axrom");
    let mut image =
        oxiarc_png::Encoder::new(fs::File::create(source.join("sky.png")).unwrap(), 8, 8);
    image.set_color(oxiarc_png::ColorType::Rgb);
    let mut writer = image.write_header().unwrap();
    writer.write_image_data(&[180; 8 * 8 * 3]).unwrap();
    writer.finish().unwrap();
    let mut config = fs::read_to_string(source.join("ax.toml")).unwrap();
    config.push_str("\n[skies.studio]\n");
    for face in ["px", "nx", "py", "ny", "pz", "nz"] {
        config.push_str(&format!("{face} = 'sky.png'\n"));
    }
    fs::write(source.join("ax.toml"), config).unwrap();
    let main = source.join("main.luau");
    let code = fs::read_to_string(&main).unwrap().replace(
        "local view = ax.view()",
        "local view = ax.view()\n    ax.light('sky',{id='studio'})",
    );
    fs::write(main, code).unwrap();
    build(&source).unwrap().publish(&sky).unwrap();
    let riders = root.join("riders.axrom");
    let flight = root.join("flight.axrom");
    for folder in ["kite", "wing"] {
        fs::create_dir(source.join(folder)).unwrap();
        for name in ["mesh.gltf", "mesh.bin"] {
            let file = Path::new(folder).join(name);
            fs::copy(pickup.join(&file), source.join(file)).unwrap();
        }
    }
    fs::copy(pickup.join("riders.png"), source.join("riders.png")).unwrap();
    fs::copy(pickup.join("riders.luau"), source.join("main.luau")).unwrap();
    for (manifest, cart) in [("riders.toml", &riders), ("flight.toml", &flight)] {
        fs::copy(pickup.join(manifest), source.join("ax.toml")).unwrap();
        build(&source).unwrap().publish(cart).unwrap();
    }
    fs::remove_dir_all(source).unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    let mut images = Vec::new();
    for (i, path) in [&a, &b, &a, &riders, &flight, &riders, &sky]
        .into_iter()
        .enumerate()
    {
        let mut restart = false;
        menu.select(path.clone()).unwrap();
        menu.event("reset", [-1.; 2], |_| unreachable!()).unwrap();
        assert!(menu.event("Enter", [-1.; 2], |_| unreachable!()).unwrap());
        menu.play(|launcher, mut game, _, _| {
            let dir = root.join(format!("{i}-{restart}"));
            fs::create_dir(&dir).unwrap();
            let generation = Generation::default();
            let frame = generation.record(
                -1,
                game.draw_at(&[Some(1), Some(2)], Screen::new([640, 256]))
                    .unwrap(),
            );
            let (_, mut art) = launcher.media();
            let mut scene = Scene::offscreen(&mut art, &budgets, generation).unwrap();
            let mut artifacts = vec![];
            scene
                .frame(
                    &frame,
                    [640, 256],
                    None,
                    &mut Proof {
                        check: true,
                        dir: &dir,
                        artifacts: &mut artifacts,
                    },
                )
                .unwrap();
            scene.drain().unwrap();
            let flat = path == &riders;
            assert_eq!(
                frame.views.len(),
                if flat || path == &flight { 1 } else { 2 }
            );
            assert_eq!(scene.report["mesh_uploads"], if flat { 0 } else { 2 });
            assert_eq!(
                artifacts[0]["frame"]["indexed_draws"],
                if flat {
                    0
                } else if path == &flight {
                    3
                } else {
                    6
                }
            );
            if flat || path == &flight {
                assert_eq!(scene.report["cpu_artwork"]["atlases_uploaded"], 1);
                assert_eq!(artifacts[0]["frame"]["hud"]["texture_upload"], false);
            }
            if path == &sky {
                let size = [3840, 2160];
                let frame = scene.generation.record(
                    -1,
                    game.draw_at(&[Some(1), Some(2)], Screen::new(size))
                        .unwrap(),
                );
                scene.hdr_copy = false;
                let mut live = Proof {
                    check: false,
                    dir: &dir,
                    artifacts: &mut artifacts,
                };
                scene.frame(&frame, size, None, &mut live).unwrap();
                scene.drain().unwrap();
                let last = &scene.report["last_frame"];
                assert_eq!(last["render_size"], serde_json::json!(size));
                assert_eq!(last["sky_draws"], 2);
                assert_eq!(scene.capture_work, [1, 1]);
                assert_eq!(artifacts.len(), 1);
            }
            let frame = fs::read(dir.join("frame-1.raw")).unwrap();
            if restart {
                assert!(images.last() == Some(&frame));
                return Ok(false);
            }
            images.push(frame);
            // Recreate both the mesh and the authored HUD on a local reset.
            restart = path == &flight || path == &sky;
            Ok(restart)
        })
        .unwrap();
        menu.back("");
        menu.event("reset", [-1.; 2], |_| unreachable!()).unwrap();
        assert!(menu.select(pickup.join("session.json")).is_err());
        for pool in [Pool::Resident, Pool::Temporary, Pool::PlannedGraphics] {
            assert_eq!(budgets.usage(pool).live, 0);
        }
    }
    assert!(images[0] == images[2]);
    assert!(images[3] != images[4] && images[3] == images[5]);
    for (x, y, same) in [(68, 150, true), (184, 124, false), (236, 155, true)] {
        let k = (640 * y + x) * 4;
        assert_eq!(images[0][k..k + 4] == images[1][k..k + 4], same);
    }
}

#[test]
fn reset_and_switch() {
    crate::ax_compile_worker();
    let scratch = tempfile::Builder::new()
        .prefix("AX offline ")
        .tempdir()
        .unwrap();
    let root = scratch.path();
    let project = root.join("source");
    fs::create_dir(&project).unwrap();
    let pickup = Path::new("examples/pickup");
    for name in ["ax.toml", "mesh.json"] {
        fs::copy(pickup.join(name), project.join(name)).unwrap();
    }
    let session = root.join("two players.json");
    fs::copy(pickup.join("session.json"), &session).unwrap();
    let solo = root.join("solo.json");
    fs::write(&solo, r#"{"version":1,"mode":"pickup-duel","player_count":1,"slots":[1],"teams":[1],"seed":2,"params":{},"starting_saves":[null]}"#).unwrap();
    let save = root.join("progress.sav");
    fs::write(&save, b"keep").unwrap();
    let a = root.join("A race.axrom");
    let b = root.join("B sprint.axrom");
    for (source, path) in [
        (pickup.join("round.luau"), &a),
        ("tests/fixtures/sprint.luau".into(), &b),
    ] {
        fs::copy(source, project.join("main.luau")).unwrap();
        if path == &b {
            let manifest = project.join("ax.toml");
            let source = fs::read_to_string(&manifest).unwrap();
            fs::write(manifest, source.replace("[[2],", "[[1, 1], [2],")).unwrap();
            let module = project.join("probe.luau");
            let entry = project.join("main.luau");
            let body = fs::read_to_string(&entry).unwrap();
            fs::write(
                &entry,
                format!("--@import check probe\nassert(check)\n{body}"),
            )
            .unwrap();
            fs::write(&module, "--@module system 1\nreturn true").unwrap();
            assert!(
                build(&project)
                    .err()
                    .unwrap()
                    .contains("expected --@module game 1")
            );
            fs::write(module, "--@module game 1\nreturn not project and not editor_clock and not launcher and not ax.launch").unwrap();
        }
        build(&project).unwrap().publish(path).unwrap();
    }
    fs::remove_dir_all(project).unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    let mut initial = [None, None, None];
    let race = (&a, &session);
    let duel = (&b, &session);
    let rounds = [race, duel, race, (&b, &solo), race, duel, race];
    for (turn, (path, setup)) in rounds.into_iter().enumerate() {
        let sprint = path == &b;
        let count = if setup == &solo { 1 } else { 2 };
        if turn == 0 {
            menu.select(route(&[path.into()]).unwrap().unwrap())
                .unwrap();
        } else if turn == 1 {
            assert!(
                !menu
                    .event("Enter", [-1.; 2], |s| {
                        assert_eq!(s, Choice::Cartridge);
                        Ok(Some(path.clone()))
                    })
                    .unwrap()
            );
        } else {
            for key in ["Down", "Down", "Enter"] {
                assert!(!menu.event(key, [-1.; 2], |_| unreachable!()).unwrap());
            }
        }
        // Use a fixed seed to compare views across different plays.
        if sprint {
            assert_eq!(menu.slots(), 1);
            menu.owner = 1;
            assert!(menu.button("friends").is_none());
            menu.click("settings", None);
            menu.click("layouts", None);
            menu.click("2", None);
            menu.click("return", None);
            assert!(menu.button("join").is_some());
            menu.owner = 0;
            menu.select(path.clone()).unwrap();
            menu.click("friends", None);
            assert_eq!(menu.slots(), 2);
            menu.click("return", None);
            assert_eq!(menu.slots(), 1);
            menu.click("friends", None);
            assert_eq!(menu.slots(), 2);
            assert!(!menu.event("Escape", [-1.; 2], |_| unreachable!()).unwrap());
            assert_eq!(menu.slots(), 1);
            menu.click("friends", None);
            menu.click("lan_share", None);
            menu.click("lan_leave", None);
            assert_eq!(menu.slots(), 1);
        }
        menu.click("advanced", None);
        menu.click("session", Some(setup));
        assert!(menu.event("Enter", [-1.; 2], |_| unreachable!()).unwrap());
        let mut launches = 0;
        menu.play(|menu, game, schema, presented| {
            let mut seats = Seats::<u8>::new(&schema, menu.slots(), 0).unwrap();
            let mut live = Offline::new(game, schema, menu.slots()).unwrap();
            assert_eq!(live.game.frame(), 0);
            assert!(live.game.confirmed_result().is_none());
            let slots = &[Some(1), Some(2)][..count];
            assert_eq!(live.locals, slots);
            let clean = live.game.draw(slots).unwrap();
            *presented = true;
            let reference = initial[if sprint { count } else { 0 }].get_or_insert(clean);
            assert_eq!(&live.game.draw(slots).unwrap(), reference);
            seats.queue_sprint();
            // Early wakes, exact boundaries and a catch-up burst across
            // multiple presses must preserve the same input rows and result.
            let wakes: &[(u64, i32)] = if launches == 0 {
                &[(8, 0), (16, 1), (40, 4), (70, 8), (100, 12)]
            } else {
                &[(8, 0), (16, 1), (25, 3), (25, 3), (100, 11), (100, 12)]
            };
            for &(ms, frame) in wakes {
                let elapsed = Duration::from_millis(ms);
                let wait = live.advance(elapsed, &mut seats).unwrap();
                assert_eq!(live.game.frame(), frame);
                assert_eq!(wait, crate::tick_wait(frame, elapsed));
            }
            seats.check_live();
            assert_ne!(&live.game.draw(slots).unwrap(), reference);
            if sprint {
                let result = live.game.confirmed_result().unwrap();
                assert_eq!(result.tick, 6);
                let points = [(1, 3), (2, 0)];
                assert_eq!(
                    result.outcome.values,
                    points[..count].iter().copied().collect()
                );
            } else {
                assert!(live.game.confirmed_result().is_none());
            }
            launches += 1;
            Ok(launches == 1)
        })
        .unwrap();
        assert_eq!(launches, 2);
        menu.back("");
        menu.event("reset", [-1.; 2], |_| unreachable!()).unwrap();
        for pool in [Pool::Resident, Pool::Temporary, Pool::PlannedGraphics] {
            assert_eq!(budgets.usage(pool).live, 0);
        }
        assert_eq!(fs::read(&save).unwrap(), b"keep");
    }
    assert_ne!(initial[0], initial[1]);
    assert_ne!(initial[1], initial[2]);
}
#[test]
#[ignore = "requires an offscreen GPU adapter"]
fn peer_progress() {
    use super::super::Scene;
    let budgets = Budgets::new(32 << 20);
    let mut slot = crate::CartridgeSlot::new(&budgets);
    let origin = Instant::now();
    let game = crate::pickup(&mut slot);
    let asset = slot.installed().unwrap();
    let schema = asset.actions().unwrap().unwrap();
    let mut seats = Seats::<u8>::new(&schema, 2, 0).unwrap();
    seats.queue_sprint();
    let mut live = Offline::new(game, schema.clone(), 2).unwrap();
    let (_, mut art) = slot.take_media().unwrap();
    let mut scene = Scene::offscreen(&mut art, &budgets, Generation::default()).unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let dir = scratch.path();
    let mut artifacts = vec![];
    let mut ticks = vec![];
    let mut screen = Screen::new([640, 256]);
    let mut current = scene.generation.pending();
    let available = budgets.remaining(Pool::Temporary);
    let mut saved = crate::replay::Boundaries::default();
    let mut display = super::super::PeerDisplay {
        required: true,
        ..Default::default()
    };
    let mut refused = None;
    let mut retries = vec![];
    let mut submit = |scene: &mut Scene<'_>, frame: &super::super::Recording| {
        let key = (frame.tick, frame.predicted);
        if matches!(frame.tick, -1 | 12 | 13 | 16 | 17) && refused != Some(key) {
            refused = Some(key);
            return Ok(());
        }
        scene.frame(
            frame,
            frame.screen.size,
            None,
            &mut Proof {
                check: true,
                dir,
                artifacts: &mut artifacts,
            },
        )?;
        ticks.push((frame.tick, frame.predicted));
        Ok(())
    };
    println!("startup {:?} frames {}", origin.elapsed(), dir.display());
    // Feed actual Pickup updates through the peer pacing and display path.
    // Mark the boundary here; direct_peer independently proves restoration.
    let polls = std::cell::Cell::new(0);
    let mut peer = Peer {
        work: &mut WindowWork::default(),
        ready_route: Some("Direct"),
        roster: &[],
        realign: &Default::default(),
        slots: &[1, 2],
        end_frame: None,
        samples: &[],
        step: Box::new(|request| {
            let sample = match request {
                PeerFrame::Tick(sample) => sample,
                PeerFrame::Redraw(frame, screen) => {
                    frame.draw_peer(&mut live.game, &saved, &live.locals, screen, &budgets)?;
                    return Ok(None);
                }
                PeerFrame::Controls(false) => {
                    polls.set(polls.get() + 1);
                    return Ok(None);
                }
                PeerFrame::Controls(true) | PeerFrame::Labels(_) => unreachable!(),
            };
            let tick = live.game.frame();
            live.game.dispatch_checked(
                Duration::MAX,
                1,
                |f| {
                    let step = live.history.step(f, &live.schema, sample)?;
                    saved.remember(0, &step.0);
                    Ok(step)
                },
                |_| {},
            )?;
            let inspection = match tick {
                12 | 16 => Inspection::Predicted,
                13 | 17 => Inspection::Corrected,
                _ => Inspection::Ordinary,
            };
            Ok(Some((tick, inspection)))
        }),
    };
    // A hidden first prompt polls the room without claiming controls or
    // spending the one-second retry reserved for required submissions.
    let mut prompt = super::super::PeerDisplay {
        required: true,
        ..Default::default()
    };
    let mut pump = |seconds, size, minimized, occluded| -> Result<()> {
        prompt.occluded = occluded;
        let visible = prompt.visible(size, Some(minimized));
        if !prompt.wait_for_prompt(&mut peer, visible)? {
            prompt.refresh(&mut current, &mut peer, screen)?;
            let now = origin + Duration::from_secs(seconds);
            prompt.submit(&mut scene, &current, now, |_, _| Ok(()))?;
        }
        Ok(())
    };
    pump(0, [0, 0], false, false).unwrap();
    pump(2, screen.size, true, false).unwrap();
    pump(3, screen.size, false, true).unwrap();
    assert_eq!(polls.get(), 3);
    // After one real refusal, minimizing cannot disarm the deadline.
    pump(4, screen.size, false, false).unwrap();
    let err = pump(5, screen.size, true, false).unwrap_err();
    assert_eq!(err.reason, "presentation_timeout");
    assert_eq!(polls.get(), 3);
    assert!(prompt.required);
    peer.ready_route = None;
    peer.end_frame = Some(18);
    assert!(!display.wait_for_prompt(&mut peer, false).unwrap());
    let mut elapsed = Duration::ZERO;
    let mut last_pad_tick = None;
    while !display.finished(&current, peer.end_frame) {
        if !display.required {
            let batch = peer
                .advance(current.tick + 1, elapsed, &mut seats, &mut last_pad_tick)
                .unwrap()
                .unwrap();
            if display.advance(&scene.generation, &mut current, screen, batch) {
                display.refresh(&mut current, &mut peer, screen).unwrap();
                submit(&mut scene, &current).unwrap();
            }
        }
        if display.required {
            display.refresh(&mut current, &mut peer, screen).unwrap();
            let now = origin + elapsed;
            if let Some(next) = display
                .submit(&mut scene, &current, now, &mut submit)
                .unwrap()
            {
                let held = display.correction.as_ref().unwrap_or(&current);
                retries.push((held.tick, held.predicted));
                if display.correction.is_some() {
                    // Resize during a refused correction. Both pictures must be
                    // repainted at the same ticks before the retry deadline.
                    let room = super::super::PeerDisplay::max_views(2)
                        * ax_core::game::View::RECORDING_BYTES;
                    let pressure = budgets.reserve(Pool::Temporary, available - room).unwrap();
                    screen.size[0] += 1;
                    display.refresh(&mut current, &mut peer, screen).unwrap();
                    drop(pressure);
                    assert_eq!(current.screen, screen);
                    assert_eq!(display.correction.as_ref().unwrap().screen, screen);
                }
                assert!(!display.redraw_allowed([640, 256], Some(false)));
                assert!(!display.finished(&current, peer.end_frame));
                assert_eq!(
                    display
                        .submit(&mut scene, &current, now, |_, _| unreachable!())
                        .unwrap(),
                    Some(next)
                );
                elapsed = next - origin;
                continue;
            }
        }
        if current.tick >= 0 {
            elapsed += Duration::from_millis(17);
        }
    }
    assert_eq!(
        retries,
        [
            (-1, false),
            (12, true),
            (12, false),
            (13, false),
            (16, true),
            (16, false),
            (17, false)
        ]
    );
    assert!(ticks.ends_with(&[(16, true), (16, false), (17, false)]));
    assert_eq!(scene.submissions, ticks.len() as u64);
    // Include the initial frame. Resizing each refused correction repaints
    // two pictures. Retries at an unchanged size reuse the same recordings.
    assert_eq!(peer.work.recordings, scene.submissions + 4);
    assert_eq!(peer.work.draws, 2 * peer.work.recordings);
    scene.drain().unwrap();
    // A slow exchange may yield an extra ordinary frame; never miss a
    // mandatory one, or submit a stale tick on the next redraw.
    assert!(
        ticks
            .windows(3)
            .any(|w| w == [(12, true), (12, false), (13, false)])
    );
    assert_eq!(ticks.last(), Some(&(17, false)));
    assert!(
        ticks
            .windows(2)
            .all(|w| w[0].0 < w[1].0 || w[0] == (12, true) || w[0] == (16, true))
    );
    for expected in [1, 3, 5, 7, 9, 11] {
        assert!(
            ticks
                .iter()
                .any(|&(tick, _)| tick == expected || tick == expected - 1)
        );
    }
    assert!(!display.redraw_allowed([0, 0], None));
    assert!(!display.redraw_allowed([640, 256], Some(true)));
    display.occluded = true;
    assert!(!display.redraw_allowed([640, 256], Some(false)));
    display.occluded = false;
    assert!(display.redraw_allowed([640, 256], Some(false)));
    display.required = true;
    let now = Instant::now();
    let err = display
        .submit(&mut scene, &current, now, |_, _| {
            Err(super::super::fault("surface_lost"))
        })
        .unwrap_err();
    assert_eq!(err.reason, "surface_lost");
    assert!(
        display
            .submit(&mut scene, &current, now, |_, _| Ok(()))
            .unwrap()
            .is_some()
    );
    let err = display
        .submit(
            &mut scene,
            &current,
            now + Duration::from_secs(1),
            |_, _| unreachable!(),
        )
        .unwrap_err();
    assert_eq!(err.reason, "presentation_timeout");
    assert!(!display.finished(&current, peer.end_frame));
    drop(current);
    assert_eq!(budgets.remaining(Pool::Temporary), available);
    // Capture numbers include the initial frame and may vary with yields.
    let pixels = |tick| {
        let index = ticks.iter().position(|&(t, _)| t >= tick).unwrap() + 1;
        fs::read(dir.join(format!("frame-{index}.raw"))).unwrap()
    };
    assert!(pixels(7) != pixels(0), "frozen seat view");
}

#[test]
fn pad_reads_follow_input_boundaries_while_one_row_waits() {
    let mut last = None;
    // Repeated retries, then a gap over a whole interval. Resume once at
    // 42 ms and keep the next boundary at 50 ms.
    let reads: Vec<_> = [
        8_333_334, 8_333_334, 9_333_334, 16_666_666, 16_666_667, 24_999_999, 25_000_000,
        42_000_000, 49_999_999, 50_000_000,
    ]
    .into_iter()
    .filter(|&ns| pad_read_due(&mut last, ns))
    .collect();
    assert_eq!(
        reads,
        [8_333_334, 16_666_667, 25_000_000, 42_000_000, 50_000_000]
    );
}

#[test]
fn every_redraw() {
    use ax_core::input::{
        Action,
        ActionKind::{Button, Vector},
    };
    let actions = [
        ("fire", Button),
        ("guard", Button),
        ("drive", Vector),
        ("aim", Vector),
    ]
    .map(|(name, kind)| Action { name, kind });
    for (count, recorded, late, multi) in [
        (65_544, false, None, false),
        (4096, false, None, false),
        (4096, true, Some(179), false),
        (4096, false, Some(179), false),
        (4096, true, Some(4094), false),
        (9, true, Some(7), false),
        (2, true, Some(0), false),
        (1, false, None, false),
        (1, true, None, false),
        (9, false, Some(7), true),
        (9, true, Some(7), true),
    ] {
        let schema = ActionSchema::new(if multi { &actions } else { &actions[..1] }).unwrap();
        let mut seats = Seats::<u8>::new(&schema, 1, 0).unwrap();
        seats.queue_sprint();
        if multi {
            seats.aim_and_guard(7);
            let title = seats.peer_title(&[2], recorded);
            assert!(title.contains("Seat 2") && !title.contains("P1"));
            assert_eq!(title.contains("Arrows"), !recorded);
        }
        let samples = vec![crate::Sample::default(); if recorded { count as usize } else { 0 }];
        let mut calls = 0;
        let mut waits = 0;
        let mut peer = Peer {
            work: &mut WindowWork::default(),
            ready_route: None,
            roster: &[],
            realign: &Default::default(),
            slots: if multi { &[2] } else { &[1] },
            end_frame: (recorded || late.is_some()).then_some(count),
            samples: &samples,
            step: Box::new(|request| {
                let PeerFrame::Tick(sample) = request else {
                    panic!("unexpected redraw")
                };
                let [sample] = sample else {
                    panic!("expected one seat")
                };
                if recorded {
                    assert_eq!(*sample, crate::Sample::default());
                } else if multi && calls == 7 {
                    assert_eq!(sample.vectors, [[-32767, 0], [32767, 0]]);
                    assert_eq!((sample.buttons.held, sample.buttons.pressed), (3, 2));
                } else if calls < 7 {
                    let bytes = sample.to_le_bytes();
                    assert_eq!(
                        (bytes[8], bytes[16]),
                        [(0, 0), (0, 0), (1, 0), (0, 1), (1, 0), (0, 1), (1, 0)][calls as usize]
                    );
                }
                // Split delivery. Wait on the first press mid-burst, correct
                // the previous picture, then wait again with the same edge.
                if multi && !recorded && calls == 2 && waits < 3 {
                    waits += 1;
                    return Ok((waits == 2).then_some((calls - 1, Inspection::Ordinary)));
                }
                let frame = calls;
                calls += 1;
                let inspection = if Some(frame) == late {
                    Inspection::Predicted
                } else {
                    Inspection::Ordinary
                };
                Ok(Some((frame, inspection)))
            }),
        };
        let mut tick = 0;
        if count == 1 {
            peer.realign.set(Some(Instant::now()));
        }
        let mut elapsed = Duration::from_millis(730);
        let mut redraws = 0;
        let mut replacements = 0;
        let mut offset = Duration::ZERO;
        let mut last_pad_tick = None;
        while tick < count {
            let start = tick;
            elapsed =
                elapsed.max(offset + Duration::from_nanos(crate::tick_deadline_ns(tick as u32)));
            let Some((frame, step, draw)) = peer
                .advance(tick, elapsed - offset, &mut seats, &mut last_pad_tick)
                .unwrap()
            else {
                assert_eq!(tick, 2);
                elapsed += Duration::from_millis(1);
                continue;
            };
            if frame < start {
                assert_eq!((frame, start), (1, 2));
                assert!(draw == Paint::Request && step == Inspection::Ordinary);
                replacements += 1;
                continue;
            }
            let pause = step == Inspection::Predicted && !peer.samples.is_empty();
            assert_eq!(step == Inspection::Predicted, Some(frame) == late);
            if late.is_some_and(|t| start <= t) {
                assert!(frame <= late.unwrap());
            }
            tick = frame + 1;
            if count == 1 {
                // A hidden window may skip the first live frame. A recording
                // ending at that same boundary still owes its final frame.
                assert!(
                    draw == if recorded {
                        Paint::Required
                    } else {
                        Paint::Request
                    }
                );
            } else if peer.end_frame.is_none() {
                assert!(draw != Paint::Required);
            }
            if draw != Paint::Yield {
                redraws += 1;
                elapsed += Duration::from_millis(16 + redraws % 2);
            } else {
                assert!(
                    step == Inspection::Ordinary && peer.end_frame.is_none_or(|end| tick < end)
                );
            }
            assert!((1..=8).contains(&(tick - start)));
            assert_eq!(pause, recorded && Some(tick - 1) == late);
            if !recorded && Some(tick - 1) == late {
                // Mixed delivery: the recorded partner holds the prediction.
                elapsed += Duration::from_millis(500);
            }
            if pause {
                let base = Instant::now();
                offset = super::super::inspection_origin(base + elapsed, tick - 1) - base;
                assert!(
                    offset + Duration::from_nanos(crate::tick_deadline_ns(tick as u32))
                        >= elapsed + Duration::from_millis(500)
                );
            }
        }
        drop(peer);
        assert_eq!(last_pad_tick.is_some(), !recorded);
        assert_eq!(calls, tick);
        assert_eq!(replacements, usize::from(multi && !recorded));
        assert_eq!(waits, 3 * replacements);
        println!(
            "ticks={count} recorded={recorded} late={late:?} redraws={redraws} elapsed={elapsed:?}"
        );
        if count <= i32::from(crate::LIVE_TICKS) {
            assert!(elapsed < crate::TIMEOUT);
        } else {
            assert!(tick > i32::from(u16::MAX) && elapsed > crate::TIMEOUT);
        }
    }
}
// Recorded-delivery pacing. Charge each redraw before that host can
// exchange again. This does not model real-time prediction or GPU timings.
#[test]
fn paired_redraw() {
    let ms = Duration::from_millis;
    let due = |t| Duration::from_nanos(crate::tick_deadline_ns(t as u32));
    let mut worst = Duration::ZERO;
    for (display, us, mixed) in [
        ([16, 17], [1400; 2], false),
        ([17, 17], [4000; 2], false),
        ([16, 17], [4000; 2], false),
        ([16, 17], [4000; 2], true),
        ([17, 16], [3600, 4400], true),
    ] {
        let mut origin = [ms(0), ms(10)];
        let mut now = [ms(display[0]), origin[1] + ms(display[1])];
        let mut begin = now;
        let mut first = [0; 2];
        let mut shown = [-1; 2];
        let mut draws = [0; 2];
        for tick in 0..4096 {
            for j in 0..2 {
                if first[j] == tick {
                    now[j] = now[j].max(origin[j] + due(tick));
                    begin[j] = now[j];
                }
            }
            let service = us[tick as usize % 2];
            let sync = now[0].max(now[1]) + Duration::from_micros(service);
            for j in 0..2 {
                now[j] = sync;
                let required = tick == 4095 || mixed && matches!(tick, 179 | 180);
                if let Some(draw) = redraw(tick, begin[j] - origin[j], sync - begin[j], required) {
                    assert!(tick - first[j] < 8);
                    first[j] = tick + 1;
                    if draw != Paint::Yield {
                        assert!(tick - shown[j] <= 8);
                        shown[j] = tick;
                        draws[j] += 1;
                        now[j] += ms(display[j]);
                        if mixed && tick == 180 {
                            now[j] += ms(display[j]);
                        }
                        if mixed && tick == 179 && j == 0 {
                            now[j] += ms(500);
                            origin[j] = now[j] - due(tick);
                        }
                    }
                }
            }
        }
        assert_eq!(shown, [4095; 2]);
        println!("{display:?} {us:?}us mixed={mixed} {draws:?} {now:?}");
        worst = worst.max(now[0]).max(now[1]);
    }
    assert!(worst < crate::TIMEOUT, "{worst:?}");
}

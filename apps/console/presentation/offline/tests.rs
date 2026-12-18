use super::*;
use crate::{
    Pool,
    launcher::{Choice, Launcher, route},
};
use ax_core::cartridge::export::build;
use std::fs;

#[test]
#[ignore = "requires an offscreen GPU adapter"]
fn room_switch() {
    use super::super::Scene;
    crate::ax_compile_worker();
    let root = std::env::temp_dir().join(format!("ax-room-switch-{}", std::process::id()));
    let source = root.join("source");
    fs::create_dir_all(&source).unwrap();
    let pickup = Path::new("examples/pickup");
    for folder in ["block", "globe"] {
        fs::create_dir(source.join(folder)).unwrap();
        let file = format!("{folder}/mesh.json");
        fs::copy(pickup.join(&file), source.join(file)).unwrap();
    }
    fs::copy(pickup.join("room.toml"), source.join("ax.toml")).unwrap();
    fs::copy(pickup.join("room.luau"), source.join("main.luau")).unwrap();
    let session = root.join("session.json");
    fs::copy(pickup.join("session.json"), &session).unwrap();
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
    for (i, path) in [&a, &b, &a, &riders, &flight, &riders]
        .into_iter()
        .enumerate()
    {
        let dir = root.join(i.to_string());
        fs::create_dir(&dir).unwrap();
        menu.select(path.clone()).unwrap();
        menu.event("reset", [-1.; 2], |_| unreachable!()).unwrap();
        menu.event("Enter", [-1.; 2], |setup| {
            assert_eq!(setup, Choice::Session);
            Ok(Some(session.clone()))
        })
        .unwrap();
        assert!(menu.event("Enter", [-1.; 2], |_| unreachable!()).unwrap());
        menu.play(|launcher, mut game, _| {
            let generation = Generation::default();
            let frame = generation.record(-1, game.draw(&[Some(1), Some(2)]).unwrap());
            let mut scene = Scene::offscreen(launcher.rom(), &budgets, generation).unwrap();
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
            assert_eq!(scene.report["mesh_uploads"], if flat { 0 } else { 2 });
            assert_eq!(
                artifacts[0]["frame"]["indexed_draws"],
                if flat { 0 } else { 6 }
            );
            if flat || path == &flight {
                assert_eq!(artifacts[0]["frame"]["hud"]["texture_upload"], true);
            }
            images.push(fs::read(dir.join("frame-1.raw")).unwrap());
            Ok(false)
        })
        .unwrap();
        menu.back("");
        menu.event("reset", [-1.; 2], |_| unreachable!()).unwrap();
        assert!(menu.select(session.clone()).is_err());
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
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn reset_and_switch() {
    crate::ax_compile_worker();
    let root = std::env::temp_dir().join(format!("AX offline {}", std::process::id()));
    let project = root.join("source");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&project).unwrap();
    let pickup = Path::new("examples/pickup");
    for name in ["ax.toml", "mesh.json"] {
        fs::copy(pickup.join(name), project.join(name)).unwrap();
    }
    let session = root.join("two players.json");
    fs::copy(pickup.join("session.json"), &session).unwrap();
    let save = root.join("progress.sav");
    fs::write(&save, b"keep").unwrap();
    let a = root.join("A race.axrom");
    let b = root.join("B sprint.axrom");
    for (source, path) in [
        (pickup.join("round.luau"), &a),
        ("apps/console/launcher/sprint.luau".into(), &b),
    ] {
        fs::copy(source, project.join("main.luau")).unwrap();
        if path == &b {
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
    let mut initial = [None, None];
    for (turn, path) in [&a, &b, &a, &b, &a].into_iter().enumerate() {
        let sprint = path == &b;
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
        assert!(
            !menu
                .event("Enter", [-1.; 2], |s| {
                    assert_eq!(s, Choice::Session);
                    Ok(Some(session.clone()))
                })
                .unwrap()
        );
        assert!(menu.event("Enter", [-1.; 2], |_| unreachable!()).unwrap());
        let mut launches = 0;
        menu.play(|_, game, schema| {
            let mut seats = Seats::<u8>::new(&schema, 2, 0).unwrap();
            let mut live = Offline::new(game, schema).unwrap();
            assert_eq!(live.game.frame(), 0);
            assert!(live.game.confirmed_result().is_none());
            let slots = &[Some(1), Some(2)];
            let clean = live.game.draw(slots).unwrap();
            let reference = initial[usize::from(sprint)].get_or_insert(clean);
            assert_eq!(&live.game.draw(slots).unwrap(), reference);
            seats.queue_sprint();
            for ms in [8, 16, 40, 70, 100] {
                live.advance(Duration::from_millis(ms), &mut seats).unwrap();
            }
            seats.check_live();
            assert_ne!(&live.game.draw(slots).unwrap(), reference);
            if sprint {
                let result = live.game.confirmed_result().unwrap();
                assert_eq!(result.tick, 6);
                assert_eq!(result.outcome.values, [(1, 3), (2, 0)].into());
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
    fs::remove_dir_all(root).unwrap();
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
    let mut live = Offline::new(game, schema).unwrap();
    let mut scene = Scene::offscreen(asset, &budgets, Generation::default()).unwrap();
    let dir = std::env::temp_dir().join(format!("peer-progress-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut artifacts = vec![];
    let mut ticks = vec![];
    let mut current = scene
        .generation
        .record(-1, live.game.draw(&[Some(1)]).unwrap());
    let mut pending = false;
    let mut submit = |scene: &mut Scene<'_>, frame: &super::super::Recording| {
        scene.frame(
            frame,
            [640, 256],
            None,
            &mut Proof {
                check: true,
                dir: &dir,
                artifacts: &mut artifacts,
            },
        )?;
        ticks.push((frame.tick, frame.predicted));
        Ok(())
    };
    println!("startup {:?} frames {}", origin.elapsed(), dir.display());
    // Two display schedules against the same real seat draws. Here we check
    // submission order, not prediction correctness (direct_peer does that).
    for tick in 0..18 {
        let previous = if tick == 13 {
            live.game.draw(&[Some(1)]).unwrap().pop()
        } else {
            None
        };
        live.game
            .dispatch_checked(
                Duration::MAX,
                1,
                |f| live.history.step(f, &live.schema, seats.row(f)?),
                |_| {},
            )
            .unwrap();
        let next = live.game.draw(&[Some(1)]).unwrap().pop();
        scene
            .peer_frames(
                &mut current,
                tick == 17,
                (previous, next, tick == 12),
                || pending = true,
                &mut submit,
            )
            .unwrap();
        assert_eq!(current.tick, tick);
        if tick % 3 == 1 && std::mem::take(&mut pending) {
            submit(&mut scene, &current).unwrap();
        }
    }
    scene.drain().unwrap();
    assert_eq!(
        ticks,
        [
            (1, false),
            (4, false),
            (7, false),
            (10, false),
            (12, true),
            (12, false),
            (13, false),
            (13, false),
            (16, false),
            (17, false)
        ]
    );
    let first = fs::read(dir.join("frame-1.raw")).unwrap();
    assert!(
        fs::read(dir.join("frame-4.raw")).unwrap() != first,
        "frozen seat view"
    );
}

use super::*;
use crate::{
    Pool,
    launcher::{Launcher, route},
};
use ax_bench::cartridge::export::build;
use std::fs;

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
        ("tools/player/launcher/sprint.luau".into(), &b),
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
                        assert!(!s);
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
                    assert!(s);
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

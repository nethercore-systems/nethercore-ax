use super::document::run;
use super::*;
use ax_bench::{
    InputSession, Sample,
    cartridge::budget::{Budgets, CartridgeSlot},
    cartridge::export::document::{Access, Project},
    game::{Checkpoint, Context, Delivery, Game},
};
use ggrs::{
    PlayerType::{Local, Remote},
    SessionState,
};
use std::{cell::RefCell, rc::Rc};

const CART: &str = include_str!("../../examples/queries/ax.toml");
const SOURCE: &str = include_str!("../../examples/queries/main.luau");

// Axis-box rows: metres x 2, ID for all three hits, dimension,
// mask/exclusion winners, then invalid/unsupported/budget status digits.
// The ray grazes y=0. Gate 9 at 1.5 m moves to 5.5 m on press;
// 3 and 7 both enter at 3 m. No backend or captured output as oracle.
fn expected(tick: usize, moved: bool, balls: bool) -> [[i32; 5]; 2] {
    let dim = 2 + (tick % 2) as i32;
    if balls {
        // Unit radii: travel = target centre minus two. Witness is one metre further.
        let sign = if dim == 2 { 1 } else { -1 };
        return if moved && tick >= 1 {
            [[4, 3, 4, 7, dim], [8, 9, 1, 3, 1000 + 155 * sign]]
        } else {
            [[2, 9, 4, 3, dim], [4, 7, 2, 3, 1000 + 133 * sign]]
        };
    }
    if moved && tick >= 1 {
        [[6, 3, 6, 7, dim], [11, 9, 3, 3, 123]]
    } else {
        [[3, 9, 6, 3, dim], [6, 7, 3, 3, 123]]
    }
}

fn difference(rows: &[[i32; 5]], moved: bool, balls: bool) -> Option<(usize, &'static str)> {
    for (tick, row) in rows.chunks_exact(2).enumerate() {
        let expected = expected(tick, moved, balls);
        for (range, name) in [
            (0..2, "nearest"),
            (2..4, "second"),
            (4..5, "dimension"),
            (5..7, "third"),
            (7..8, if balls { "overlap/contact" } else { "mask" }),
            (8..9, "exclude"),
            (9..10, if balls { "normal/witnesses" } else { "errors" }),
        ] {
            if row.as_flattened()[range.clone()] != expected.as_flattened()[range] {
                return Some((tick, name));
            }
        }
    }
    None
}

#[test]
fn session_roster() {
    let c = Case::with_project("query-roster", CART, SOURCE);
    let session = include_str!("../../examples/pickup/session.json");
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
fn admission_and_recovery() {
    let mut c = Case::with_project("query-errors", CART, include_str!("invalid_queries.luau"));
    c.command = "draw";
    let r = c.run("validation", "10", "--neutral", 0);
    assert_eq!(r["result"]["tick"], 9);
    c.export(CART, include_str!("ball_queries.luau"));
    let balls = c.run("balls", "16", "--neutral", 0);
    assert_eq!(balls["result"]["tick"], 15);
    c.command = "run";
    let full = r#"
        local t = {}
        for i=1,16 do t[i] = {"box",i,1,{1,0},{2,1}} end
        for i=1,4 do
            local hits = ax.query({"ray",2,{0,0},{1,0},1,t,0,{},0})
            assert(hits[1] == nil)
        end
    "#;
    // Pinned two-seat update: 72 input/result units, four 128 + 16*96
    // casts and 385 interpreter interrupts. Removing one target per cast
    // (not one loop iteration) must buy exactly 4*96 extra loop edges.
    let fewer = full.replace("for i=1,4", "t[16]=nil; for i=1,4");
    let ball_batch = r#"
        local t = {}
        for i=1,16 do t[i] = {"ball",i,1,{1,0},1} end
        assert(ax.query({"contact",2,{0,0},1,{0,0},t,0,{},0})[1] == nil)
    "#;
    for (name, body, exit) in [
        ("control", "for i=1,4000 do end", 0),
        ("wrong-type", "for i=1,80 do ax.query(false) end", 4),
        ("ball-control", ball_batch, 0),
        (
            "ball-work",
            &format!("for i=1,7000 do end; {ball_batch}"),
            4,
        ),
        (
            "ball-empty",
            &format!("for i=1,7000 do end; {}", ball_batch.replace(",t,", ",{},")),
            0,
        ),
        ("full", full, 0),
        ("below", &format!("for i=1,2886 do end; {full}"), 0),
        ("at", &format!("for i=1,2887 do end; {full}"), 0),
        ("one-over", &format!("for i=1,2888 do end; {full}"), 4),
        ("fewer", &format!("for i=1,3271 do end; {fewer}"), 0),
        ("fewer-over", &format!("for i=1,3272 do end; {fewer}"), 4),
        ("over", &format!("for i=1,4000 do end; {full}"), 4),
        ("fresh", full, 0),
    ] {
        c.export(
            CART,
            &format!(
                "return {{init=function() end,draw=function() end,update=function() {body} end}}"
            ),
        );
        let r = c.run(name, "2", "--neutral", exit);
        if exit == 4 {
            assert_eq!(r["reason"], "work_budget");
            assert_eq!(r["failed_tick"], 0);
            assert_eq!(r["forward"], 0);
        }
    }
}

#[test]
fn moved_rom_and_deep_correction() {
    ax_compile_worker();
    replay("axis-box-v1", SOURCE, false);
    replay(
        "ball-v1",
        include_str!("../../examples/queries/balls.luau"),
        true,
    );
}

fn replay(profile: &str, source: &str, balls: bool) {
    println!("query profile {profile}");
    let mut c = Case::with_project(profile, CART, source);
    let difference = |rows: &[[i32; 5]], moved| difference(rows, moved, balls);
    let mut samples = [[Sample::default(); 2]; 14];
    samples[1][0].buttons.held = 1;
    samples[1][0].buttons.pressed = 1;
    samples[2][0].buttons.released = 1;
    c.put(
        "press.bin",
        samples
            .iter()
            .flatten()
            .flat_map(|s| s.to_le_bytes())
            .collect::<Vec<_>>(),
    );
    let args = "--input-schema move.json --inputs press.bin";
    let cpu = c.run("cpu", "14", args, 0);
    assert_eq!(
        cpu["identity"]["inputs_sha256"],
        hash(c.cwd.join("press.bin"))
    );
    assert_eq!(cpu["identity"]["player_sha256"], hash(PLAYER));
    println!("Player SHA-256: {}", cpu["identity"]["player_sha256"]);
    assert!(cpu["identity"].get("mesh").is_none());
    let mut want = score(48, if balls { 10 } else { 11 });
    want["tick"] = json!(13);
    assert_eq!(cpu["result"], want);
    // Keep the author's working copy outside the Player's directory.
    fs::write(c.root.join("ax.toml"), CART).unwrap();
    let project = Project::open(&c.root, document::LIMITS).unwrap();
    let (editor, lease) = project.grant(Access::Edit).unwrap();
    run(
        &editor,
        r#"
        name = 'ax.toml'
        function edit(note)
            local d = assert(project.read(name))
            assert(project.edit(name, d.revision, d.source .. '\n# ' .. note))
            return assert(project.read(name))
        end
        function check(expected)
            local d = assert(project.read(name))
            assert(d.dirty and d.source == expected.source and d.revision == expected.revision)
            assert(not ax and not random_u16 and not editor_clock)
            local ok, err = project.save(name, d.revision)
            assert(not ok and err.code == 'denied')
        end
        first = edit('before launch')
    "#,
    );
    c.command = "draw";
    let straight = c.run("straight", "14", args, 0);
    run(&editor, "check(first)");
    assert_eq!(straight["result"], want);
    let rows: Vec<[i32; 5]> =
        serde_json::from_value(straight["views"][0]["rects"].clone()).unwrap();
    assert_eq!(rows.len(), 28);
    assert_eq!(difference(&rows, true), None, "straight {rows:?}");
    let mut wrong = rows.clone();
    wrong[2].swap(1, 3);
    assert_eq!(difference(&wrong, true), Some((1, "nearest")));

    let ctx = Context {
        version: 1,
        mode: "pickup-duel".into(),
        teams: vec![Some(1), Some(2)],
        seed: 2,
        params: [("spawn_distance".into(), 2)].into(),
    };
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    slot.read_rom(
        fs::File::open(c.cwd.join("game.axrom")).unwrap(),
        Some(&ctx),
    )
    .unwrap();
    let rom = slot.installed().unwrap();
    let schema = rom.actions().unwrap().unwrap();
    let mut a = Game::from_rom(rom, &ctx, Delivery::Live).unwrap();
    let mut b = Game::from_rom(rom, &ctx, Delivery::OfflineReplay).unwrap();
    let bus = Rc::<RefCell<link::Link>>::default();
    let peer = |id, roster: [_; 2]| {
        InputSession::<Checkpoint>::new(&roster, 18, schema.clone(), link::Port(id, bus.clone()))
            .unwrap()
    };
    let mut receiver = peer(0, [Remote(1), Local]);
    let mut sender = peer(1, [Local, Remote(0)]);
    let end = Instant::now() + Duration::from_secs(5);
    while (receiver.poll().unwrap(), sender.poll().unwrap())
        != (SessionState::Running, SessionState::Running)
    {
        assert!(Instant::now() < end);
    }
    let mut publications = vec![];
    let mut prediction = vec![];
    let mut correction = Duration::ZERO;
    for (tick, pair) in samples.iter().enumerate() {
        bus.borrow_mut().hold_a = (1..=12).contains(&tick);
        for (game, history, input) in [
            (&mut b, &mut sender, pair[0]),
            (&mut a, &mut receiver, pair[1]),
        ] {
            let started = Instant::now();
            assert_eq!(
                game.dispatch(
                    Duration::from_secs(1),
                    1,
                    |f| history.step(f, &schema, &[input]),
                    |r| publications.push(r.clone())
                )
                .unwrap(),
                1
            );
            if tick == 13 && game.work().restores > 0 {
                correction = started.elapsed();
            }
        }
        // Draw the on-time peer every tick, the late peer only around correction.
        assert_eq!(b.draw(&[None]).unwrap()[0].rects, rows[..2 * (tick + 1)]);
        if tick == 12 {
            assert_eq!(a.last_confirmed(), Some(0));
            assert!(publications.is_empty());
            prediction = a.draw(&[None]).unwrap().remove(0).rects;
            assert_eq!(prediction.len(), 26);
            assert_eq!(difference(&prediction, false), None);
            assert_eq!(difference(&prediction, true), Some((1, "nearest")));
            run(
                &editor,
                "pending = edit('after prediction'); assert(pending.revision ~= first.revision and pending.source ~= first.source)",
            );
        }
    }
    let work = a.work();
    assert_eq!(
        (work.restores, work.max_depth, work.resimulated),
        (1, 12, 12)
    );
    assert_eq!(a.last_confirmed(), Some(13));
    assert_eq!(publications.len(), 1);
    assert_eq!(
        serde_json::to_value(&publications[0]).unwrap(),
        cpu["result"]
    );
    assert_eq!(
        serde_json::to_value(a.confirmed_result().unwrap()).unwrap(),
        want
    );
    let corrected = a.draw(&[None]).unwrap().remove(0).rects;
    assert_eq!(
        difference(&corrected, true),
        None,
        "corrected {corrected:?}"
    );
    assert_eq!(corrected, rows);
    run(&editor, "check(pending)");
    drop((a, b, receiver, sender));
    slot.unload();
    run(
        &editor,
        r#"
        check(pending)
        assert(project.undo(name, pending.revision))
        assert(project.read(name).source == first.source)
    "#,
    );
    drop(lease);
    run(
        &editor,
        "local d,e = project.read(name); assert(not d and e.code == 'expired')",
    );
    assert_eq!(fs::read_to_string(c.root.join("ax.toml")).unwrap(), CART);
    println!("12 repeated updates + forward (including GGRS): {correction:?}");
    println!(
        "AX-QUERIES {}",
        json!({
            "profile":profile, "rom":cpu["identity"]["rom_sha256"],
            "input":cpu["identity"]["inputs_sha256"], "seed":2,
            "straight":rows, "prediction":prediction, "corrected":corrected,
            "result":publications[0], "work":work
        })
    );
}

#[path = "support/input.rs"]
mod input;
use ax_core::{
    InputSession, Sample, Step,
    cartridge::{Layout, Manifest, Mode},
    game::{Checkpoint, Context, Delivery, Game, OutcomeKind},
    input::DigitalSample,
};
use ggrs::{Frame, GameStateCell, GgrsRequest, InputStatus};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc, time::Duration};

#[test]
fn ax_compile_worker() {
    ax_core::game::init_test_compiler(|_, _| {});
}

const MANIFEST: Manifest = Manifest {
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
fn context(seed: u16) -> Context {
    ax_compile_worker();
    Context {
        version: 1,
        mode: "race".into(),
        teams: vec![None, None],
        seed,
        params: BTreeMap::from([("length".into(), 3)]),
    }
}
const ENTRY: &str = r#"
local ctx=ax.session()
local n, x, r = 0, 0, random_u16()
local state={x=0, bytes=buffer.create(4)}; local alias=state
local bytes=state.bytes
return {
    init=function() assert(n==0 and ctx.params.length==3 and ctx.slots[2]==2); n=1 end,
    draw=function() error('unexpected draw') end,
    update=function()
        n+=1
        local a,b=ax.input(1),ax.input(2)
        x+=a.axis+b.held+a.motion[2]+b.pressed-b.released
        assert(bytes==state.bytes and buffer.tostring(bytes)==string.pack("<i4", state.x))
        alias.x+=x
        buffer.writei32(bytes, 0, alias.x)
        r=random_u16()+r
        if n==2 and x<0 then ax.finish_match({winners={1}}) end
        if n==4 then ax.finish_match({scores={buffer.readi32(state.bytes,0),r}}) end
    end
}
"#;
fn advance(v: i8) -> GgrsRequest<ax_core::Ax<Checkpoint>> {
    GgrsRequest::AdvanceFrame {
        inputs: vec![
            (
                Sample {
                    vectors: [[v.into(), 0], [0; 2]],
                    deltas: [[0, 1], [0; 2]],
                    ..Default::default()
                },
                InputStatus::Confirmed,
            ),
            (
                Sample {
                    buttons: DigitalSample {
                        held: 2,
                        pressed: 2,
                        released: 1,
                    },
                    ..Default::default()
                },
                InputStatus::Confirmed,
            ),
        ],
    }
}
fn run(
    game: &mut Game,
    step: Step<Checkpoint>,
    emitted: &mut Vec<(Frame, OutcomeKind)>,
) -> Result<u16, String> {
    let mut step = Some(step);
    game.dispatch(
        Duration::from_secs(1),
        1,
        |_| Ok(step.take().unwrap()),
        |r| emitted.push((r.tick, r.outcome.kind)),
    )
}
#[test]
fn corrected_game_restores_vm_and_candidate_through_next_forward_tick() -> Result<(), String> {
    let straight = |seed| -> Result<_, String> {
        let mut g = Game::start(&MANIFEST, context(seed), ENTRY, Delivery::OfflineReplay)?;
        let mut emitted = vec![];
        for (f, v) in [1, 2, 3].into_iter().enumerate() {
            run(&mut g, (vec![advance(v)], f as Frame), &mut emitted)?;
        }
        assert!(emitted.is_empty());
        Ok(g.confirmed_result().unwrap().clone())
    };
    let want = straight(7)?;
    assert_eq!(want.tick, 2);
    // Four pinned Luau PCG draws at seed 7: one at load, three in update.
    assert_eq!(want.outcome.values, BTreeMap::from([(1, 34), (2, 149480)]));
    assert_ne!(want, straight(8)?);
    let mut g = Game::start(&MANIFEST, context(7), ENTRY, Delivery::Live)?;
    let initial = GameStateCell::default();
    let mut emitted = vec![];
    run(
        &mut g,
        (
            vec![
                GgrsRequest::SaveGameState {
                    cell: initial.clone(),
                    frame: 0,
                },
                advance(-10),
            ],
            -1,
        ),
        &mut emitted,
    )?;
    run(&mut g, (vec![advance(-9)], -1), &mut emitted)?;
    assert!(emitted.is_empty());
    assert_eq!(
        run(
            &mut g,
            (
                vec![
                    GgrsRequest::LoadGameState {
                        cell: initial,
                        frame: 0
                    },
                    advance(1),
                    advance(2),
                    advance(3)
                ],
                2
            ),
            &mut emitted
        )?,
        1
    );
    assert_eq!(g.frame(), 3);
    assert_eq!(g.last_confirmed(), Some(2));
    assert_eq!(g.work().restores, 1);
    assert_eq!(g.work().max_depth, 2);
    assert_eq!(g.work().resimulated, 2);
    assert_eq!(g.work().stalls, 0);
    assert_eq!(g.confirmed_result(), Some(&want));
    assert_eq!(run(&mut g, (vec![], 2), &mut emitted)?, 0);
    assert_eq!(emitted, [(2, OutcomeKind::Scores)]);
    Ok(())
}

#[test]
fn records_survive_failed_alias_writes_and_input_correction() -> Result<(), String> {
    use ax_core::cartridge::{
        budget::{Budgets, CartridgeSlot},
        export,
    };
    use std::fs;
    let dir = std::env::temp_dir().join(format!("ax-records-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("ax.toml"),
        r#"
        contract = 1
        entry = "main.luau"
        actions = [["travel", "vector"]]
        [modes]
        race = [[2]]
        [scene.fields]
        laps = "number"
        [scene.records.finish]
        kind = "region"
        translation = [4, 0, 0]
        properties = {laps = 3}
        shape = {kind="box", id=7, category=1, half=[1,1,1]}
    "#,
    )
    .unwrap();
    fs::write(
        dir.join("main.luau"),
        r#"
        local goal = ax.record("finish")
        local laps = goal.properties
        local finish = goal.shape
        local x = 0
        return {
            init = function() assert(goal.world[10] == 4 and laps.laps == 3) end,
            draw = function()
                if x < 0 then finish.min[1] = 99 else laps.laps = 99 end
            end,
            update = function()
                assert(goal == ax.record("finish") and laps.laps == 3)
                x += ax.input(1).axis
                assert(finish == goal.shape and finish.min[1] == 3)
                local hits = assert(ax.query({"ray",3,{x,0,0},{1,0,0},10,{finish},1,{},1}))
                assert(hits[1][2] == 7 and hits[1][1] == math.max(0,3-x))
                ax.finish_match({scores={x * laps.laps, goal.world[10]}})
            end,
        }
    "#,
    )
    .unwrap();
    let build = export::build(&dir)?;
    fs::remove_dir_all(dir).unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    slot.read_rom(build.bytes(), None).unwrap();
    let start = || Game::from_rom(slot.installed().unwrap(), &context(7), Delivery::Live).unwrap();
    let mut straight = start();
    let mut corrected = start();
    slot.unload();
    // Both Games retain the same charged geometry after the ROM is gone.
    let resident = || {
        budgets
            .usage(ax_core::cartridge::budget::Pool::Resident)
            .live
    };
    assert!(resident() > 0);
    run(&mut straight, (vec![advance(2)], 0), &mut vec![])?;
    let mut emitted = vec![];
    let cell = GameStateCell::default();
    let save = GgrsRequest::SaveGameState {
        cell: cell.clone(),
        frame: 0,
    };
    run(&mut corrected, (vec![save, advance(-5)], -1), &mut emitted)?;
    assert!(emitted.is_empty());
    assert!(corrected.draw(&[None]).is_err());
    let restore = GgrsRequest::LoadGameState { cell, frame: 0 };
    run(
        &mut corrected,
        (vec![restore, advance(2), advance(1)], 1),
        &mut emitted,
    )?;
    assert!(corrected.draw(&[None]).is_err());
    run(&mut corrected, (vec![advance(1)], 2), &mut emitted)?;
    assert_eq!(corrected.work().restores, 1);
    assert_eq!(corrected.work().resimulated, 1);
    assert_eq!(emitted, [(0, OutcomeKind::Scores)]);
    assert_eq!(corrected.confirmed_result(), straight.confirmed_result());
    assert_eq!(
        corrected.confirmed_result().unwrap().outcome.values,
        [(1, 6), (2, 4)].into()
    );
    drop((straight, corrected));
    assert_eq!(resident(), 0);
    Ok(())
}

#[path = "support/frame.rs"]
mod frame;
#[path = "support/shaders.rs"]
mod shaders;

#[test]
fn bitmap_fonts_share_the_uploaded_atlas_and_survive_rom_release() {
    use ax_core::cartridge::{
        budget::{Budgets, CartridgeSlot, Pool},
        export,
    };
    use ax_graphics::canvas::Image;
    use std::fs;

    let ctx = context(7);
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    fs::copy("examples/pickup/riders.png", dir.join("hud.png")).unwrap();
    let config = r#"
contract = 1
entry = "main.luau"
[modes]
race = [[2]]
[atlases]
17 = "hud.png"
[fonts.9]
atlas = 17
line_height = 8
baseline = 8
glyphs = { "?" = [8, 0, 0, 8, 8] }
[fonts.3]
atlas = 17
line_height = 10
baseline = 7
[fonts.3.glyphs]
"A" = [6, 0, 0, 4, 5, -1, -5]
"?" = [8, 8, 0, 8, 8]
" " = [3]
"#;
    fs::write(
        dir.join("main.luau"),
        r#"
local function noop() end
return { init=noop, update=noop, draw=function()
    local s = "A ♥ \n?"
    local w,h=ax.text_size(3,s)
    assert(w==20 and h==20)
    ax.text(3,s,50,20,0xffffffff,nil,"center")
    ax.text(9,"?",13,20,0xff00ffff,{5,20,11,30},"right")
end }
"#,
    )
    .unwrap();
    let build = |s: &str| {
        fs::write(dir.join("ax.toml"), s).unwrap();
        export::build(dir)
    };
    assert!(
        build(&config.replace("8, 8, 0, 8, 8", "8, 9, 0, 8, 8"))
            .err()
            .unwrap()
            .contains("outside atlas 17")
    );
    let cart = build(config).unwrap();
    let b = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&b);
    slot.read_rom(cart.bytes(), None).unwrap();
    assert_eq!(cart.report().planned_graphics(), 512);
    let summary = cart.report().to_string();
    assert!(
        summary.contains("font id=9 atlas=17 glyphs=1 original=shared compiled=52 stored=shared")
    );
    assert!(summary.contains("font id=3 atlas=17"));
    assert_eq!(cart.report().resident_bytes(), b.usage(Pool::Resident).live);

    // A valid Zstd frame cannot smuggle an invalid glyph past admission.
    let at = frame::script_end(cart.bytes()) + 4;
    for (offset, word) in [(0, u32::MAX), (20, 999), (44, 0xd800), (44 + 32 + 8, 9)] {
        let mut bad = cart.bytes().to_vec();
        frame::edit(&mut bad, at, |raw| {
            raw[offset..offset + 4].copy_from_slice(&word.to_le_bytes())
        });
        assert!(slot.read_rom(&bad[..], None).is_err());
    }
    let mut game = Game::from_rom(slot.installed().unwrap(), &ctx, Delivery::Live).unwrap();
    let (sound, mut art) = slot.take_media().unwrap();
    art.finish_upload();
    drop((sound, art));
    assert_eq!(b.usage(Pool::Resident).live, cart.report().font_bytes);
    let view = game.draw(&[Some(1)]).unwrap().pop().unwrap();
    assert_eq!(
        view.hud.iter().map(|q| q.dst).collect::<Vec<_>>(),
        [
            [39, 22, 4, 5],
            [49, 19, 8, 8],
            [46, 29, 8, 8],
            [5, 20, 8, 8]
        ]
    );
    assert_eq!(view.hud[1].image, Image::Sprite(17, [8, 0, 8, 8]));
    assert_eq!(view.hud[3].clip, [5, 20, 11, 30]);
    drop(game);
    assert_eq!(b.usage(Pool::Resident).live, 0);
}

#[test]
fn ordered_actions_reach_update_and_corrected_replay() {
    let entry = r#"
        local travel, wheel, previous
        return {init=function() end, draw=function() end, update=function()
            local edge = ax.pressed(1,64)
            local a,b=ax.input(1),ax.input(2)
            assert(ax.input(1)==a and a~=b and edge==(a.buttons.pressed[2]==2147483648))
            if travel == nil then
                previous = a
                assert(a.held==3 and a.pressed==2 and a.released==4 and a.axis==-13 and a.motion[2]==19)
                assert(b.scalars and b.deltas, 'missing travel or wheel')
                travel, wheel = b.scalars[1], b.deltas[2][2]
                local m = a.buttons
                assert(m.held[1]==2147483907 and m.held[2]==2147483649)
                assert(m.pressed[1]==2147483906 and m.pressed[2]==2147483648)
                assert(m.released[1]==2147483652 and m.released[2]==3221225472)
                assert(ax.held(1,1)==true and ax.pressed(1,1)==false and ax.held(2,1)==false)
                assert(ax.held(1,32) and ax.pressed(1,32) and ax.released(1,32))
                assert(ax.held(1,33) and not ax.pressed(1,33) and not ax.released(1,33))
                assert(ax.held(1,64) and ax.pressed(1,64) and ax.released(1,64))
                assert(not ax.held(1,63) and not ax.pressed(1,63) and ax.released(1,63))
                assert(a.scalars[1]==31 and a.scalars[2]==65534)
                assert(a.vectors[1][1]==-13 and a.vectors[1][2]==14)
                assert(a.vectors[2][1]==15 and a.vectors[2][2]==-16)
                assert(a.deltas[1][1]==-18 and a.deltas[1][2]==19)
                assert(a.deltas[2][1]==32767 and a.deltas[2][2]==-21)
            else
                assert(previous~=a and previous.buttons.pressed[2]==2147483648)
                assert(ax.held(1,64) and ax.pressed(1,64)==false and ax.released(1,64)==false)
                ax.finish_match({scores={travel+b.scalars[1], wheel+b.deltas[2][2]}})
            end
        end}
    "#;
    let local = Sample {
        buttons: DigitalSample {
            held: 0x80000001_80000103,
            pressed: 0x80000000_80000102,
            released: 0xc0000000_80000004,
        },
        scalars: [31, 65534],
        vectors: [[-13, 14], [15, -16]],
        deltas: [[-18, 19], [32767, -21]],
    };
    let remote = |travel, wheel| Sample {
        scalars: [travel, 0],
        deltas: [[0; 2], [0, wheel]],
        ..Default::default()
    };
    let tick = |a, b, status| GgrsRequest::AdvanceFrame {
        inputs: vec![(a, InputStatus::Confirmed), (b, status)],
    };
    let play = |late, sample| -> Result<_, String> {
        let mut game = Game::start(&MANIFEST, context(7), entry, Delivery::Live)?;
        let mut emitted = vec![];
        let actual = tick(local, sample, InputStatus::Confirmed);
        if late {
            let cell = GameStateCell::default();
            let save = GgrsRequest::SaveGameState {
                cell: cell.clone(),
                frame: 0,
            };
            let prediction = tick(local, Sample::default(), InputStatus::Predicted);
            run(&mut game, (vec![save, prediction], -1), &mut emitted)?;
            let load = GgrsRequest::LoadGameState { cell, frame: 0 };
            assert_eq!(run(&mut game, (vec![load, actual], 0), &mut emitted)?, 0);
        } else {
            run(&mut game, (vec![actual], 0), &mut emitted)?;
        }
        assert!(emitted.is_empty());
        let predicted = <ax_core::Ax<Checkpoint> as ggrs::InputPredictor<Sample>>::predict(local);
        let next = tick(predicted, remote(7, 11), InputStatus::Confirmed);
        assert_eq!(run(&mut game, (vec![next], 1), &mut emitted)?, 1);
        assert_eq!(emitted, [(1, OutcomeKind::Scores)]);
        let scores = &game.confirmed_result().unwrap().outcome.values;
        Ok([scores[&1], scores[&2]])
    };
    // Each correction differs from neutral in just one field of slot two.
    let results =
        [false, true].map(|late| [play(late, remote(65535, 0)), play(late, remote(0, -32768))]);
    let expected = [Ok([65542, 11]), Ok([7, -32757])];
    assert_eq!(results, [expected.clone(), expected]);
}

fn callbacks(update: &str) -> String {
    format!("return {{ init=function() end, draw=function() end, update=function() {update} end }}")
}

#[test]
fn rom_launch_rechecks_version_before_reporting_a_missing_mode() {
    use ax_core::cartridge::{
        budget::{Budgets, CartridgeSlot},
        export,
    };
    use ax_core::game::Fault;

    let build = export::build(std::path::Path::new("examples/duel")).unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    let mut valid = context(7);
    valid.mode = "pickup-duel".into();
    let invalid = Context {
        version: 2,
        mode: "missing".into(),
        ..valid.clone()
    };
    let reason = "session contract version does not match manifest";
    let err = slot.read_rom(build.bytes(), Some(&invalid)).unwrap_err();
    assert!(err.is_session_error() && err.to_string().contains(reason));
    for inspected in [None, Some(&valid)] {
        slot.read_rom(build.bytes(), inspected).unwrap();
        let rom = slot.installed().unwrap();
        assert!(matches!(
            Game::from_rom(rom, &invalid, Delivery::Live),
            Err(Fault::Invalid(message)) if message == reason
        ));
        Game::from_rom(rom, &valid, Delivery::Live).unwrap();
    }
}

#[test]
fn invalid_context_and_callback_are_load_errors_before_init() {
    let mut invalid = context(7);
    invalid.teams = vec![Some(1), Some(1)];
    let err = Game::start(&MANIFEST, invalid, "error('guest ran')", Delivery::Live)
        .err()
        .unwrap();
    assert!(err.contains("layout"), "{err}");
    for (callback, value) in [
        ("init", "nil"),
        ("init", "false"),
        ("update", "nil"),
        ("update", "false"),
        ("draw", "false"),
        ("draw", "true"),
        ("draw", "nil"),
    ] {
        let src = format!(
            "local c={{init=function() error('init ran') end, update=function() end, draw=function() end}}; c.{callback}={value}; return c"
        );
        let err = Game::start(&MANIFEST, context(7), &src, Delivery::Live)
            .err()
            .unwrap();
        assert_eq!(err, format!("missing or non-callable callback: {callback}"));
    }
}

#[test]
fn module_and_init_share_one_seeded_stream() -> Result<(), String> {
    let source = r#"
        local first, second = ax.random_u16(), nil
        return {
            init=function() second=ax.random_u16() end,
            update=function() ax.finish_match({scores={first,second}}) end,
            draw=function() end,
        }
    "#;
    // First two draws from the pinned Luau math.randomseed(seed); math.random(0,65535).
    // Seeding only at init would put the first draw in the second slot.
    for (seed, first, second) in [(2, 16692, 18192), (7, 63054, 57259)] {
        let mut game = Game::start(&MANIFEST, context(seed), source, Delivery::OfflineReplay)?;
        let mut emitted = vec![];
        run(&mut game, (vec![advance(0)], 0), &mut emitted)?;
        assert!(emitted.is_empty());
        assert_eq!(
            game.confirmed_result().unwrap().outcome.values,
            [(1, first), (2, second)].into()
        );
    }
    Ok(())
}

#[test]
fn protected_calls_cannot_commit_a_stopped_tick() -> Result<(), String> {
    for (operation, reason) in [
        ("table.create(1000000)", "VM work budget exhausted"),
        ("table.create(600000)", "VM memory budget exhausted"),
        ("while true do end", "VM work budget exhausted"),
    ] {
        // The smaller request fits the work allowance but not the arena.
        let body = format!(
            r#"ax.finish_match({{draw=true}})
            xpcall(function() {operation} end, function() return "handled" end)"#
        );
        let mut game = Game::start(&MANIFEST, context(7), &callbacks(&body), Delivery::Live)?;
        let mut published = vec![];
        let err = run(&mut game, (vec![advance(0)], 0), &mut published).unwrap_err();
        assert_eq!(err, reason, "{operation}");
        assert_eq!((game.frame(), game.last_confirmed()), (0, None));
        assert!(game.confirmed_result().is_none() && published.is_empty());
    }
    let body = "local ok, why = pcall(error, 'VM memory budget exhausted', 0)
        assert(not ok and why == 'VM memory budget exhausted')
        ax.finish_match({draw=true})";
    let mut game = Game::start(&MANIFEST, context(7), &callbacks(body), Delivery::Live)?;
    let mut published = vec![];
    run(&mut game, (vec![advance(0)], 0), &mut published)?;
    assert_eq!(published, [(0, OutcomeKind::Draw)]);
    Ok(())
}

#[test]
fn guest_fault_stops_catch_up_and_a_fresh_game_can_start() -> Result<(), String> {
    let mut other = Game::start(&MANIFEST, context(7), ENTRY, Delivery::Live)?;
    let mut emitted = vec![];
    run(&mut other, (vec![advance(1)], 0), &mut emitted)?;
    for body in [
        "ax.session().params.length=5",
        "ax.session().slots[1]=2",
        "ax.input(1).axis=1",
        "ax.input(1).buttons.held={}",
        "ax.input(1).buttons.held[2]=1",
        "ax.input(1).scalars[1]=1",
        "ax.input(2).vectors[1]={}",
        "ax.input(1).motion[1]=1",
        "ax.input(2).deltas[2][1]=1",
        "rawset(ax.input(1).buttons.held,1,3)",
        "rawset(ax.session().params,'length',5)",
        "table.create(0/0)",
        "table.move({},1,2,2147483647)",
        "table.move({1},1,1,1,ax.session().slots)",
        "table.find({},1,0)",
        "table.find({[2147483647]=true},false,2147483647)",
        "table.concat({1,nil,3},',',1,3)",
        "table.concat({},'',-2147483648,0)",
        "unpack({},1,math.huge)",
        "table.freeze(ax.session())",
        "table.sort({1,2,nil,4})",
        "table.sort({1,'a'})",
        "local t={4,3,2,1}; table.sort(t,function(a,b) if not table.isfrozen(t) then table.freeze(t) end; return a<b end)",
        "table.sort({1,2}, function() while true do end end)",
        "rawset(math,'randomseed',error)",
        "bit32.band=error",
        "rawset(ax,'session',error)",
        "math.clamp(1,2,0)",
        "math.random(0/0)",
        "math.random(1,2147483648)",
        "math.random(3,2)",
        "math.random(-2147483648,2147483647)",
        "math.frexp('1')",
        "math.frexp(math.huge)",
        "math.frexp(0/0)",
        "math.ldexp('1',1)",
        "math.ldexp(1,'1')",
        "math.ldexp(1,0/0)",
        "math.ldexp(1,-2147483649)",
        "math.ldexp(1,2147483648)",
        "math.noise('1')",
        "math.noise(nil)",
        "math.noise(0/0)",
        "math.noise(1, math.huge)",
        "math.noise(0, nil, -2147483776.0000005)",
        "math.noise(2147483584)",
        "bit32.band(1,0/0)",
        "bit32.bor(1,2,nil)",
        "bit32.bxor('1',2)",
        "bit32.bnot(0x8000000000000000)",
        "bit32.lshift(1,-2147483648)",
        "bit32.rrotate(1,1/0)",
        "bit32.extract(1,31,2)",
        "bit32.extract(1,2147483647,2)",
        "bit32.replace(1,2,0,0)",
        "rawset(buffer,'create',error)",
        "tostring(buffer.create(1))",
        "buffer.create(-1)",
        "buffer.create(0/0)",
        "buffer.readu8(buffer.create(1),-1)",
        "buffer.writei32(buffer.create(4),2147483648,0)",
        "buffer.writeu32(buffer.create(4),0,0x8000000000000000)",
        "buffer.writef32(buffer.create(4),0,1e39)",
        "buffer.writef64(buffer.create(8),0,0/0)",
        "buffer.readf64(buffer.create(8),1)",
        "buffer.readbits(buffer.create(5),0,33)",
        "buffer.writebits(buffer.create(1),7,2,0)",
        "buffer.readbits(buffer.create(1),1,-1)",
        "buffer.writestring(buffer.create(2),0,'a',2)",
        "buffer.readstring(buffer.create(1),0,2)",
        "buffer.fill(buffer.create(2),-2147483648,1)",
        "local b=buffer.create(1); buffer.copy(b,1,b)",
        "local b=buffer.create(1); buffer.copy(b,0,b,2,0)",
        "rawset(string,'format',error)",
        "rawset(string,'lower',error)",
        "string.upper({})",
        "('abc').lower(false)",
        "string.reverse()",
        "string.char(1,2,0/0)",
        "string.char(-1)",
        "('x'):rep('2147483648')",
        "('x'):rep(0/0)",
        "('x'):rep(256):rep(1073741824)",
        "('x'):find('x',2147483648,true)",
        "('Aa'):find('%')",
        "('abc'):match('[')",
        "string.match('abc','.',1/0)",
        "('abc'):gsub('.', {}, 2147483648)",
        "('abc'):gsub('.',function() return {} end)",
        "string.gsub('', '', 'x', 0/0)",
        "local next_match=('xx'):gmatch('('); next_match()",
        "string.split('x', false)",
        "string.pack('I8',0/0)",
        "string.pack('xi2', '9223372036854775808')",
        "string.pack('XhI4',math.huge)",
        "string.pack('f',1e39)",
        "('d'):pack(0/0)",
        "('s2'):packsize()",
        "('I4'):unpack('xx')",
        "string.unpack('B','x',0/0)",
        "rawset(utf8, 'charpattern', '.')",
        "local s=('a'):rep(8192); s:find(s:sub(2,4096)..'b',1,true)",
        "rawset(utf8,'codes',error)",
        "utf8.char(65,'2147483648')",
        "utf8.char(1114112)",
        "utf8.codepoint('\\255'..('\\128'):rep(7))",
        "utf8.codepoint('ü',2)",
        "utf8.codepoint('text',-2147483649)",
        "local x=('a'):rep(524288); utf8.codepoint(x,1,-1)",
        "local f,s=utf8.codes('abc'); f(s,-2147483648)",
        "local f,s=utf8.codes('abc'); f(s,0/0)",
        "local f=utf8.codes('a'); f('abc\\255'..('\\128'):rep(7),3)",
        "for i in utf8.codes('a\\255'..('\\128'):rep(7)) do end",
        "for i in utf8.codes('a\\128') do end",
        "string.byte('abc',0/0)",
        "('abc'):byte(1,'2147483648')",
        "string.sub('abc',2147483648)",
        "('abc'):sub(1,-2147483649)",
        "string.sub('abc',nil)",
        "string.byte('abc',false)",
        "('abc'):sub(1,'oops')",
        "local x='x'; for i=1,19 do x=x..x end; string.byte(x,1,-1)",
        "rawset(utf8,'len',error)",
        "utf8.len('abc',1,2147483648)",
        "utf8.len('\\255',0)",
        "utf8.len('\\255',1,2)",
        "utf8.offset('abc',-2147483649)",
        "utf8.offset('abc',1,0/0)",
        "utf8.offset('a\\128',1,2)",
        "tostring({})",
        "local label = `{ax.session()}`",
        "local label=tostring; label(ax.input)",
        "('%%\\0%*'):format(ax.session())",
        "local fmt=('').format; fmt('%d / %*', 1, fmt)",
        "string.format('%f', 0.125)",
        "string.format('%d', 0/0)",
        "string.format('%d', 0x8000000000000000)",
        "string.format('%x', 18446744073709551616)",
        "string.format('%c', 2147483648)",
        "string.format('%100d', 7)",
        "string.format('%d%', 2)",
        "local x='\\0'; for i=1,21 do x=x..x end; string.format('%q',x)",
        "ax.held(0,1)",
        "ax.pressed(3,1)",
        "ax.released(1.5,1)",
        "ax.held(1,0)",
        "ax.pressed(1,65)",
        "ax.released(1,2.5)",
        "ax.held(1,'1')",
        "ax.pressed(1)",
        "ax.finish_match({winners={3}})",
        "ax.finish_match({winners={1,1}})",
        "ax.finish_match({draw=true,scores={0,0}})",
        "ax.finish_match({ranks={0,1}})",
        "ax.finish_match({scores={2147483648}})",
        "ax.finish_match({draw=true}); error('failed tick')",
        "ax.finish_match({draw=true}); while true do end",
        "ax.finish_match({draw=true}); local x='x'; for i=1,24 do x=x..x end",
        "while true do end",
        "local x='x'; for i=1,24 do x=x..x end",
    ] {
        let mut game = Game::start(&MANIFEST, context(7), &callbacks(body), Delivery::Live)?;
        let elapsed = Duration::from_secs(1);
        let mut attempted = Vec::new();
        let err = game.dispatch(
            elapsed,
            4,
            |f| {
                attempted.push(f);
                Ok((vec![advance(0)], f))
            },
            |_| panic!("published a failed tick"),
        );
        let message = err.expect_err(body);
        if body.starts_with("while") {
            assert!(message.contains("work budget"), "{message}");
        }
        if body.starts_with("local x=") {
            assert!(message.to_lowercase().contains("memory"), "{message}");
        }
        assert_eq!(attempted, [0]);
        assert_eq!(game.frame(), 0);
        assert_eq!(game.last_confirmed(), None);
        assert!(game.confirmed_result().is_none());
        assert!(
            game.dispatch(
                elapsed,
                1,
                |_| panic!("retried a fault"),
                |_| unreachable!()
            )
            .is_err()
        );
    }
    // Faults in one VM must leave an already running match intact.
    for i in 1..=2 {
        run(
            &mut other,
            (vec![advance(i + 1)], Frame::from(i)),
            &mut emitted,
        )?;
    }
    assert_eq!(emitted, [(2, OutcomeKind::Scores)]);
    assert_eq!(
        other.confirmed_result().unwrap().outcome.values,
        [(1, 34), (2, 149480)].into()
    );
    // The baseline now checks the reserved names on the guest environment.
    let body = "assert(os==nil and io==nil and getfenv==nil and debug==nil and math.randomseed==nil and ax.session().viewer==nil); ax.finish_match({draw=true})";
    let mut game = Game::start(&MANIFEST, context(7), &callbacks(body), Delivery::Live)?;
    let mut emitted = vec![];
    run(&mut game, (vec![advance(1)], 0), &mut emitted)?;
    assert_eq!(emitted, [(0, OutcomeKind::Draw)]);
    Ok(())
}

#[test]
fn paused_clock_drains_real_input_session_without_skipping_a_tick() -> Result<(), String> {
    use ggrs::{GgrsError, PlayerType};
    let schema = input::schema();
    let mut session = InputSession::new(
        &[PlayerType::Local; 2],
        4,
        schema.clone(),
        link::Port(0, Default::default()),
    )
    .unwrap();
    let mut game = Game::start(
        &MANIFEST,
        context(2),
        include_str!("../examples/duel/main.luau"),
        Delivery::Live,
    )?;
    let moves = [1, -1].map(|axis| Sample {
        vectors: [[axis, 0], [0; 2]],
        ..Default::default()
    });
    let mut winners = Vec::new();
    let mut supplied = Vec::new();
    let mut blocked = true;
    for (ns, budget, ran) in [
        (8_333_333, 1, 0),
        (8_333_334, 1, 1),
        (50_000_000, 3, 0),
        (50_000_000, 3, 3),
        (50_000_000, 3, 2),
    ] {
        let actual = game.dispatch(
            Duration::from_nanos(ns),
            budget,
            |frame| {
                supplied.push(frame);
                if frame == 1 && blocked {
                    blocked = false;
                    return Err(GgrsError::NotSynchronized);
                }
                session.step(frame, &schema, &moves)
            },
            |result| winners.push(result.clone()),
        )?;
        assert_eq!(actual, ran);
        assert_eq!(winners.len(), usize::from(game.frame() >= 2));
    }
    assert_eq!(supplied, [0, 1, 1, 2, 3, 4, 5]);
    assert_eq!((game.frame(), game.last_confirmed()), (6, Some(5)));
    assert_eq!(winners[0].tick, 1);
    assert_eq!(winners[0].outcome.kind, OutcomeKind::Winners);
    assert!(!winners[0].outcome.teams);
    assert_eq!(winners[0].outcome.values, [(1, 1)].into());
    Ok(())
}
#[path = "support/link.rs"]
mod link;

#[test]
fn foreign_and_mistagged_checkpoints_are_refused() -> Result<(), String> {
    let start = || Game::start(&MANIFEST, context(7), ENTRY, Delivery::Live);
    let cell = GameStateCell::default();
    let mut owner = start()?;
    let mut results = vec![];
    let mut missing = start()?;
    missing.set_checkpoint_policy(ax_core::game::CheckpointPolicy::RollbackOnly);
    let load = GgrsRequest::LoadGameState {
        cell: cell.clone(),
        frame: 0,
    };
    assert_eq!(
        run(&mut missing, (vec![load], -1), &mut results),
        Err("missing checkpoint".into())
    );
    run(
        &mut owner,
        (
            vec![
                GgrsRequest::SaveGameState {
                    cell: cell.clone(),
                    frame: 0,
                },
                advance(-10),
            ],
            -1,
        ),
        &mut results,
    )?;
    let mut foreign = start()?;
    assert!(
        run(
            &mut foreign,
            (
                vec![GgrsRequest::LoadGameState {
                    cell: cell.clone(),
                    frame: 0
                }],
                -1
            ),
            &mut results
        )
        .is_err()
    );
    assert!(
        run(
            &mut owner,
            (vec![GgrsRequest::LoadGameState { cell, frame: 1 }], -1),
            &mut results
        )
        .is_err()
    );
    assert!(results.is_empty());
    Ok(())
}

#[test]
fn a_corrected_replay_without_an_ending_retracts_a_prediction() -> Result<(), String> {
    let mut game = Game::start(
        &MANIFEST,
        context(3),
        &callbacks("if ax.input(1).axis<0 then ax.finish_match({draw=true}) end"),
        Delivery::Live,
    )?;
    let cell = GameStateCell::default();
    let mut emitted = vec![];
    run(
        &mut game,
        (
            vec![
                GgrsRequest::SaveGameState {
                    cell: cell.clone(),
                    frame: 0,
                },
                advance(-1),
            ],
            -1,
        ),
        &mut emitted,
    )?;
    assert_eq!(
        run(
            &mut game,
            (
                vec![GgrsRequest::LoadGameState { cell, frame: 0 }, advance(1)],
                0
            ),
            &mut emitted
        )?,
        0
    );
    assert_eq!(run(&mut game, (vec![advance(0)], 1), &mut emitted)?, 1);
    assert_eq!(game.frame(), 2);
    assert!(game.confirmed_result().is_none());
    assert!(emitted.is_empty());
    Ok(())
}

#[test]
fn first_outcome_is_copied_at_call_and_can_use_team_ids() -> Result<(), String> {
    let manifest = Manifest {
        modes: &[Mode {
            id: "race",
            layouts: &[Layout {
                players: 2,
                team_sizes: &[1, 1],
            }],
        }],
        ..MANIFEST
    };
    let mut ctx = context(2);
    ctx.teams = vec![Some(10), Some(20)];
    let entry = callbacks(
        "local p={teams=true,ranks={[10]=1,[20]=1}}; ax.finish_match(p); p.ranks[10]=2; ax.finish_match({draw=true})",
    );
    let mut game = Game::start(&manifest, ctx, &entry, Delivery::Live)?;
    let mut emitted = vec![];
    run(&mut game, (vec![advance(0)], -1), &mut emitted)?;
    assert!(emitted.is_empty());
    run(&mut game, (vec![], 0), &mut emitted)?;
    assert_eq!(emitted, [(0, OutcomeKind::Ranks)]);
    let outcome = &game.confirmed_result().unwrap().outcome;
    assert!(outcome.teams);
    assert_eq!(outcome.values, BTreeMap::from([(10, 1), (20, 1)]));

    // Winner keys are list positions, even when the IDs are sparse.
    let mut ctx = context(2);
    ctx.teams = vec![Some(20), Some(10)];
    let entry = callbacks(
        "assert(not pcall(ax.finish_match, {teams=true,winners={[20]=10}}))
        ax.finish_match({teams=true,winners={[2]=10}})",
    );
    let mut game = Game::start(&manifest, ctx, &entry, Delivery::Live)?;
    run(&mut game, (vec![advance(0)], 0), &mut vec![])?;
    let outcome = &game.confirmed_result().unwrap().outcome;
    assert!(outcome.teams);
    assert_eq!(outcome.values, BTreeMap::from([(10, 1)]));
    Ok(())
}

fn connected_sessions(
    wire: Rc<RefCell<link::Link>>,
    schema: &ax_core::input::ActionSchema,
    window: usize,
) -> (InputSession<Checkpoint>, InputSession<Checkpoint>) {
    use ggrs::{
        PlayerType::{Local, Remote},
        SessionState,
    };
    use std::time::Instant;
    let mut receiver = InputSession::new(
        &[Remote(1), Local],
        window,
        schema.clone(),
        link::Port(0, wire.clone()),
    )
    .unwrap();
    let mut sender = InputSession::new(
        &[Local, Remote(0)],
        window,
        schema.clone(),
        link::Port(1, wire),
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while (receiver.poll().unwrap(), sender.poll().unwrap())
        != (SessionState::Running, SessionState::Running)
    {
        assert!(Instant::now() < deadline);
    }
    (receiver, sender)
}

#[test]
fn confirmed_saves_are_optional_but_partial_corrections_keep_the_tail() -> Result<(), String> {
    use ax_core::{cartridge::budget::Budgets, game::Screen};
    let schema = input::schema();
    let entry = "local sum=0; return {init=function() end, update=function() sum+=ax.input(1).axis end, draw=function() ax.rect(sum,0,1,1,0) end}";
    let mut digest = None;
    for partial in [false, true] {
        for redraw in [true, false] {
            let (mut receiver, mut sender) = connected_sessions(Default::default(), &schema, 18);
            let mut game = Game::start(&MANIFEST, context(7), entry, Delivery::Live)?;
            let mut other = Game::start(&MANIFEST, context(7), entry, Delivery::Live)?;
            if !redraw {
                game.set_checkpoint_policy(ax_core::game::CheckpointPolicy::RollbackOnly);
            }
            game.trace_inputs().unwrap();
            // Send nothing for twelve ticks. In the split case only ticks 0..=5
            // arrive first. The next packet changes the prediction at tick 6.
            let mut emitted = Vec::new();
            for tick in 0..14 {
                let end = match tick {
                    12 if partial => 6,
                    12 | 13 => tick + 1,
                    _ => 0,
                };
                for f in sender.tick()..end {
                    let mut sample = Sample::default();
                    sample.vectors[0][0] = if f < 6 { 1 } else { 2 };
                    let next = sender.step(f, &schema, &[sample]).unwrap();
                    run(&mut other, next, &mut emitted)?;
                }
                let step = receiver.step(tick, &schema, &[Sample::default()]).unwrap();
                let cells = step
                    .0
                    .iter()
                    .filter_map(|request| match request {
                        GgrsRequest::SaveGameState { frame, cell } => Some((*frame, cell.clone())),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                run(&mut game, step, &mut emitted)?;
                if tick == 12 {
                    let confirmed = if partial { 5 } else { 12 };
                    assert_eq!(game.last_confirmed(), Some(confirmed));
                    assert_eq!(game.work().max_depth, 12);
                    assert_eq!(cells.len(), 12);
                    for (frame, cell) in cells {
                        let image = cell.data();
                        assert_eq!(
                            image.is_some(),
                            redraw || frame > confirmed,
                            "frame {frame}"
                        );
                        if redraw && frame == 5 {
                            let (views, _charge) = game
                                .record_confirmed_at(
                                    4,
                                    &image.unwrap(),
                                    &[None],
                                    Screen::HEADLESS,
                                    &Budgets::new(32 << 20),
                                )
                                .unwrap();
                            assert_eq!(views[0].rects[0][0], 5);
                        }
                    }
                }
            }
            assert_eq!(game.work().restores, if partial { 2 } else { 1 });
            assert_eq!(game.draw(&[None]).unwrap()[0].rects[0][0], 22);
            let inputs = game.confirmed_inputs_sha256().unwrap();
            assert_eq!(*digest.get_or_insert(inputs), inputs);
        }
    }
    Ok(())
}

#[test]
fn real_session_releases_wrong_prediction_at_the_window() -> Result<(), String> {
    let wire = Rc::<RefCell<link::Link>>::default();
    let schema = input::schema();
    let (mut receiver, mut sender) = connected_sessions(wire.clone(), &schema, 3);
    let entry = "local n,s=0,0; return {init=function() end, draw=function() end, update=function() n+=1; s+=ax.input(1).axis; if n==2 and s==2 then ax.finish_match({draw=true}) end; if n==4 then ax.finish_match({scores={s}}) end end}";
    let mut receiving = Game::start(&MANIFEST, context(7), entry, Delivery::Live)?;
    let mut sending = Game::start(&MANIFEST, context(7), entry, Delivery::OfflineReplay)?;
    let mut published = vec![];
    let drive = |g: &mut Game,
                 session: &mut InputSession<Checkpoint>,
                 remote_sender: bool,
                 published: &mut Vec<_>| {
        g.dispatch(
            Duration::from_secs(1),
            1,
            |f| {
                let axis = if remote_sender {
                    if f == 0 { 1 } else { 4 }
                } else {
                    0
                };
                session.step(
                    f,
                    &schema,
                    &[Sample {
                        vectors: [[axis, 0], [0; 2]],
                        ..Default::default()
                    }],
                )
            },
            |r| published.push(r.clone()),
        )
    };
    drive(&mut sending, &mut sender, true, &mut published)?;
    drive(&mut receiving, &mut receiver, false, &mut published)?;
    wire.borrow_mut().hold_a = true;
    for _ in 0..4 {
        drive(&mut sending, &mut sender, true, &mut published)?;
        drive(&mut receiving, &mut receiver, false, &mut published)?;
    }
    assert_eq!(receiving.frame(), 3);
    assert_eq!(receiving.last_confirmed(), Some(0));
    assert_eq!(receiving.work().stalls, 2);
    assert!(published.is_empty());
    wire.borrow_mut().hold_a = false;
    for _ in 0..10 {
        drive(&mut sending, &mut sender, true, &mut published)?;
        drive(&mut receiving, &mut receiver, false, &mut published)?;
        if receiving.confirmed_result().is_some() {
            break;
        }
    }
    assert_eq!(published.len(), 1);
    assert_eq!(receiving.work().restores, 1);
    assert_eq!(receiving.work().max_depth, 2);
    assert_eq!(receiving.work().resimulated, 2);
    assert_eq!(published[0].tick, 3);
    assert_eq!(published[0].outcome.values, BTreeMap::from([(1, 13)]));
    Ok(())
}

#[test]
fn module_and_init_stop_runaway_work_and_recover_on_a_fresh_launch() -> Result<(), String> {
    // Both valid calls can now exceed the old 32,000-unit phase limit.
    let entry = "local function sum() local s=0; for i=1,40000 do s+=i end; return s end; local first=sum(); return {init=function() assert(sum()==first) end, update=function() end, draw=function() end}";
    Game::start(&MANIFEST, context(7), entry, Delivery::Live)?;
    for (body, fault) in [
        ("while true do end", "VM work budget exhausted"),
        ("buffer.create(8*1024*1024)", "VM memory budget exhausted"),
        (
            "local s='a'; for i=1,24 do s=s..s end",
            "VM memory budget exhausted",
        ),
    ] {
        for source in [
            format!("{body}\n{entry}"),
            entry.replace("assert(sum()==first)", body),
        ] {
            let error = Game::start(&MANIFEST, context(7), &source, Delivery::Live)
                .err()
                .unwrap();
            assert_eq!(error, fault);
        }
    }
    let bad_init = entry.replace("assert(sum()==first)", "error('init failed')");
    assert_eq!(
        Game::start(&MANIFEST, context(7), &bad_init, Delivery::Live)
            .err()
            .unwrap(),
        "Game error during init"
    );
    Game::start(&MANIFEST, context(7), entry, Delivery::Live)?;
    Ok(())
}

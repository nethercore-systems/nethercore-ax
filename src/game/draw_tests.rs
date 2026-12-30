//! Production Game, ordinary pickup rules, socket-free GGRS delivery.
use super::*;
use crate::{
    InputSession, Sample, ax_compile_worker,
    cartridge::{Layout, Mode},
    input::{Action, ActionKind, ActionSchema, DigitalSample, MAX_SLOTS},
};
use ggrs::{
    PlayerType::{Local, Remote},
    SessionState,
};
use std::{cell::RefCell, rc::Rc, time::Instant};

mod correction;
#[path = "../../tests/support/link.rs"]
mod link;
mod progress;
use link::{Link, Port};

const PICKUP: &str = include_str!("../../examples/pickup/main.luau");
const BOTH: &[Option<u8>] = &[Some(1), Some(2)];
const SWAPPED: &[Option<u8>] = &[Some(2), Some(1)];

#[test]
fn menu_cadence() {
    use crate::cartridge::{
        budget::{Budgets, CartridgeSlot, Pool},
        export,
    };
    ax_compile_worker();
    let build = export::build(std::path::Path::new("examples/menu")).unwrap();
    let budgets = Budgets::new(32 << 20);
    let mut slot = CartridgeSlot::new(&budgets);
    let context = Context {
        version: 1,
        mode: "pickup-duel".into(),
        teams: vec![Some(1), Some(2)],
        seed: 2,
        params: Default::default(),
    };
    slot.read_rom(std::io::Cursor::new(build.bytes()), Some(&context))
        .unwrap();
    for draws in [0, 1, 8] {
        let mut game =
            Game::from_rom(slot.installed().unwrap(), &context, Delivery::OfflineReplay).unwrap();
        let schema = schema();
        let mut local =
            InputSession::new(&[Local; 2], 3, schema.clone(), Port(0, Default::default())).unwrap();
        for (tick, pair) in [*b"II", *b"PI", *b"RI", *b"IP", *b"IR"]
            .into_iter()
            .enumerate()
        {
            let input = buttons(pair);
            let before = game.vm.as_ref().unwrap().requested_bytes();
            let now = Instant::now();
            game.dispatch(
                Duration::MAX,
                1,
                |f| local.step(f, &schema, &input),
                |_| unreachable!(),
            )
            .unwrap();
            assert_eq!(game.state.candidate.is_some(), tick >= 3);
            for _ in 0..draws {
                let views = game.draw(BOTH).unwrap();
                let [view] = views.as_slice() else {
                    panic!("expected a single menu")
                };
                assert!(view.shared && view.slot.is_none());
                let tiles = |color| {
                    view.hud
                        .iter()
                        .filter(move |q| q.rgba == color)
                        .map(|q| q.dst)
                };
                let selected_y = if tick < 3 { 25 } else { 65 };
                let focus_y = if tick == 0 { 34 } else { 74 };
                assert!(tiles(0x116699ff).eq([[33, selected_y, 94, 30]]));
                assert!(tiles(0xffcc33ff).eq([[42, focus_y, 6, 10]]));
            }
            println!(
                "menu {pair:?} draws={draws} {:?} VM requested={} resident={} temporary peak={}",
                now.elapsed(),
                game.vm.as_ref().unwrap().requested_bytes() - before,
                budgets.usage(Pool::Resident).live,
                budgets.usage(Pool::Temporary).peak
            );
        }
        assert_eq!(game.state.candidate.as_ref().unwrap().outcome.values[&1], 2);
    }
}

pub(super) fn start(source: &str, delivery: Delivery) -> Game {
    start_seeded(source, delivery, 2)
}

fn start_seeded(source: &str, delivery: Delivery, seed: u16) -> Game {
    ax_compile_worker();
    let manifest = Manifest {
        contract_version: 1,
        modes: &[Mode {
            id: "pickup-duel",
            layouts: &[Layout {
                players: 2,
                team_sizes: &[1, 1],
            }],
        }],
        expected_match_duration: None,
    };
    let context = Context {
        version: 1,
        mode: "pickup-duel".into(),
        teams: vec![Some(1), Some(2)],
        seed,
        params: [("spawn_distance".into(), 2)].into(),
    };
    let mut game = Game::start(&manifest, context, source, delivery).unwrap();
    assert_eq!(take_calls(&mut game), ["load", "init"]);
    game
}

// Count protected calls outside the VM so restoring an image cannot hide a callback.
fn take_calls(game: &mut Game) -> Vec<&'static str> {
    std::mem::take(&mut game.vm.as_mut().unwrap().calls)
}

#[test]
fn draw_reserves_fixed_results_then_charges_each_recording() {
    let mut game = start(
        r#"
        local function noop() end
        return {init=noop, update=noop, draw=function()
            ax.canvas(320,180)
            for i=1,32 do
                ax.rect(i,0,1,1,0)
                ax.mesh(i,0,0,0)
                ax.text(1,'8',i,0,4294967295)
            end
        end}
        "#,
        Delivery::Live,
    );
    // Eight paint results, nine camera fields, five view inputs and three
    // fit values precede the records and Luau interrupts.
    let records = 25 + 32 * (6 + 27 + 4);
    for (available, expected_calls) in [(25, 1), (24, 0), (records, 1), (records - 1, 1)] {
        game.vm.as_mut().unwrap().spent = Game::DRAW_WORK - available;
        assert!(matches!(
            game.draw(&[None]),
            Err(Fault::Guest("draw", Some(Stop::Work)))
        ));
        assert_eq!(take_calls(&mut game).len(), expected_calls, "{available}");

        game.vm.as_mut().unwrap().spent = 0;
        let views = game.draw(&[None]).unwrap();
        let view = &views[0];
        assert_eq!(
            (view.rects.len(), view.meshes.len(), view.hud.len()),
            (32, 32, 32)
        );
        assert_eq!(take_calls(&mut game), ["draw"]);
    }
}

#[test]
fn the_game_can_share_a_screen_without_changing_local_input_or_state() {
    let source = r#"
        local sample = {together = true}
        local function init()
            assert(ax.view() == nil and ax.session().local_slots == nil)
        end
        local function update()
            init()
            sample.together = false
        end
        local function draw()
            local v = ax.view(if ax.view().sample.together then "shared" else "split")
            assert(v == ax.view())
            if v.shared then ax.mouse_mode("free") end
            if v.slot then ax.mouse_mode(if v.slot == 1 then "captured" else "confined") end
            local x,y = ax.project({0,0,0})
            assert(x == v.width/2 and y == v.height/2)
            local center = v.slot or 3
            ax.camera("orthographic", {center,0,4}, {center,0,0}, 4, 1, 8)
            x,y = ax.project({center,1,0})
            assert(x == v.width/2 and y == v.height/4)
            assert(ax.project({center,2,0}) == x)
            assert(ax.project({center,-2,0}) == nil)
            local seats = v.local_slots
            local mask = (if ax.is_local(1) then 1 else 0) + (if ax.is_local(2) then 2 else 0)
            ax.rect(v.slot or 0, seats[1] or 0, 1+v.local_count, 1, mask)
        end
        return {sample=sample,init=init,update=update,draw=draw}
    "#;
    let mut game = start(source, Delivery::Live);
    for (slots, first, count, mask) in [
        (BOTH, 1, 2, 3),
        (SWAPPED, 2, 2, 3),
        (&[Some(2)][..], 2, 1, 2),
        (&[None], 0, 0, 0),
    ] {
        let screen = game.draw(slots).unwrap();
        assert_eq!(take_calls(&mut game), ["draw"]);
        assert_eq!(screen.len(), 1);
        assert_eq!(screen[0].slot, None);
        assert_eq!(screen[0].shared, count != 0);
        assert_eq!(MouseMode::requested(&screen), MouseMode::Free);
        assert_eq!(screen[0].rects, [[0, first, 1 + count, 1, mask]]);
    }
    let mut control = start(source, Delivery::Live);
    let schema = schema();
    for g in [&mut game, &mut control] {
        let mut history =
            InputSession::new(&[Local; 2], 3, schema.clone(), Port(0, Default::default())).unwrap();
        g.dispatch(
            Duration::MAX,
            1,
            |f| history.step(f, &schema, &buttons(*b"II")),
            |_| unreachable!(),
        )
        .unwrap();
    }
    let views = game.draw(BOTH).unwrap();
    assert_eq!(views, control.draw(BOTH).unwrap());
    assert_eq!(views.len(), 2);
    assert_eq!(MouseMode::requested(&views), MouseMode::Captured);
    assert_eq!(
        MouseMode::requested(&game.draw(SWAPPED).unwrap()),
        MouseMode::Confined
    );
    assert_eq!(
        MouseMode::requested(&game.draw(&[None]).unwrap()),
        MouseMode::Free
    );
    for (i, v) in views.iter().enumerate() {
        assert!(!v.shared);
        assert_eq!(v.slot, BOTH[i]);
        assert_eq!(v.rects, [[i as i32 + 1, 1, 3, 1, 3]]);
    }
}

#[test]
fn camera_fog_is_copied_per_view_and_discarded_on_failure() {
    let source = r#"
        local function noop() end
        local function draw()
            local f = {color=0x246878, start=0, finish=288}
            local v = ax.view()
            ax.camera("perspective", {0,0,4}, {0,0,0}, 1, .1, 400, if v.slot == 1 then f else nil)
            f.color, f.start, f.finish = 0, 5, 6
            local x,y = ax.project({0,0,0})
            assert(x == v.width/2 and y == v.height/2)
            if v.slot == 1 and v.local_count == 1 then error("after recording") end
        end
        return {init=noop, update=noop, draw=draw}
    "#;
    let expected = Some(ax_graphics::Fog {
        color: 0x246878,
        start: 0.,
        finish: 288.,
    });
    for delivery in [Delivery::Live, Delivery::OfflineReplay] {
        let mut game = start(source, delivery);
        assert!(matches!(
            game.draw(&[Some(1)]),
            Err(Fault::Guest("draw", None))
        ));
        for slots in [SWAPPED, BOTH] {
            let views = game.draw(slots).unwrap();
            assert_eq!(views[0].camera, views[1].camera);
            for view in views {
                assert_eq!(view.fog, if view.slot == Some(1) { expected } else { None });
                assert!(view.lights.is_none());
            }
        }
    }
}

#[test]
fn local_membership_is_frozen_and_only_visible_in_draw() {
    for bad in [
        "ax.view().local_slots[1] = 2",
        "ax.view().width = 2",
        "ax.project({0,0/0,1})",
        "ax.camera('perspective',{0,0,4},{0,0,0},1,.1,8,false)",
        "ax.camera('perspective',{0,0,4},{0,0,0},1,.1,8,{start=0,finish=3})",
        "ax.camera('perspective',{0,0,4},{0,0,0},1,.1,8,{color=0.5,start=0,finish=3})",
        "ax.camera('perspective',{0,0,4},{0,0,0},1,.1,8,{color=0,start=-1,finish=3})",
        "ax.camera('perspective',{0,0,4},{0,0,0},1,.1,8,{color=0,start=3,finish=3})",
        "ax.camera('perspective',{0,0,4},{0,0,0},1,.1,8,{color=0,start=3,finish=3.00000001})",
        "ax.camera('perspective',{0,0,4},{0,0,0},1,.1,8,{color=0,start=0,finish=1/0})",
        "ax.camera('perspective',{0,0,4},{0,0,0},1,.1,8,{color=0,start=0,finish=3,density=2})",
        "ax.canvas(160, 128).scale = 0",
        "ax.is_local(3)",
        "ax.binding(3,'no')",
        "ax.binding(1,'no',0)",
        "ax.binding(1,2)",
        "ax.mouse_mode('locked')",
        "ax.mouse_mode('captured\\0')",
        "ax.mouse_mode(nil)",
        "ax.view('other')",
        "ax.canvas(160,128); ax.view('grid')",
        "ax.view('grid'); ax.view('shared')",
        "if ax.view().slot == 2 then ax.view('grid') end",
        "if ax.view().slot == 1 then ax.view('grid') end",
        "ax.light('ambient',{}); ax.view('shared')",
        "ax.light('spot',{})",
        "ax.light('point',{position={0,0,1},range=1,shadows=true})",
        "ax.light('ambient',{shadows=true})",
        "ax.mesh(0,0,0,nil,{cast_shadow=0})",
        "ax.mesh(0,0,0,nil,{source={0,0,1,1}})",
        "ax.mesh(0,0,0,123,{cast_shadows=false})",
        "ax.light('directional',{toward={1,0,0},shadows=1})",
        "ax.light('spot',{position={0,0,0},direction={1,0,0},range=2,outer=math.pi/2,shadows=true})",
        "for i=1,5 do ax.light('spot',{position={0,0,0},direction={1,0,0},range=2,shadows=true}) end",
        "ax.light('point',{position={0,0,1},range=0})",
        "ax.light('point',{position={0,0/0,1},range=1})",
        "ax.light('point',{position={0,0,1},range=1,outer=1})",
        "ax.light('spot',{position={0,0,1},range=1,direction={0,0,0}})",
        "ax.light('spot',{position={0,0,1},range=1,direction={0,-1,0},inner=1,outer=1})",
        "ax.light('spot',{position={0,0,1},range=1,direction={0,-1,0},outer=1.58})",
        "for i=1,129 do ax.light('point',{position={0,0,1},range=1}) end",
        "ax.light('ambient',{intensity=1/0})",
        "ax.light('ambient',{color=0.5})",
        "ax.light('directional',{toward={0,0,0}})",
        "ax.light('directional',{toward={0,0/0,1}})",
        "for i=1,5 do ax.light('directional',{toward={1,0,0}}) end",
        "ax.rect(1,1,1,1,0); ax.view('shared')",
        "ax.view('shared'); ax.view('split')",
        "ax.view('split'); ax.view('shared')",
        "if ax.view().slot == 2 then ax.view('shared') end",
    ] {
        let mut game = start(
            &format!(
                r#"
            local function noop() end
            return {{init=noop, update=noop, draw=function()
                if ax.is_local(2) then {bad} end
            end}}
        "#
            ),
            Delivery::Live,
        );
        assert!(
            matches!(game.draw(BOTH), Err(Fault::Guest("draw", None))),
            "{bad}"
        );
        assert!(game.draw(&[Some(1)]).is_ok());
    }
}

#[test]
fn standard_material_copies_and_rejects_overrides() {
    let source = r#"
        local function noop() end
        return {init=noop, update=noop, draw=function()
            local m = {}
            ax.mesh(0,0,0,m)
            m.base, m.roughness, m.metallic, m.specular = 255, 0, 0.5, 0
            ax.mesh(0,0,0,m)
            m.specular = 1
            local signal = {glow = 0.5}
            ax.mesh(0,0,0,signal)
            signal.glow = 0
            local rgb = {0.5, 0.89, 6}
            ax.mesh(0,0,0,{base=0, emission=rgb, blend="additive", vertex_color=true},
                {cast_shadow=ax.view().slot==2})
            rgb[1] = 0
            -- A rejected spot must neither select explicit lighting nor consume a shadow.
            assert(not pcall(ax.light, "spot", {position={1,2,3},direction={1,0,0},range=0,shadows=true}))
            if ax.view().slot == 1 then
                local t = {3e150,0,4e150}
                ax.light("directional",{toward=t, intensity=3.5, shadows=true})
                ax.light("spot",{position={1,2,3},direction=t,range=9,shadows=true})
                t[1] = 0
            end
        end}
    "#;
    let mut game = start(source, Delivery::Live);
    let views = game.draw(BOTH).unwrap();
    assert_eq!(views[0].meshes.len(), 4);
    assert_eq!(
        views[0].lights,
        Some(ax_graphics::Lights::direct(glam::Vec3::new(3., 0., 4.)))
    );
    assert_eq!(views[1].lights, None);
    assert!(views[1].local_lights.is_empty());
    use ax_graphics::ShadowLight::{Directional, Spot};
    assert_eq!(
        views[0].shadows,
        [Some(Directional(0)), Some(Spot(0)), None, None]
    );
    assert!(views[1].shadows.iter().all(Option::is_none));
    assert_eq!(
        views[0].local_lights,
        [ax_graphics::LocalLight::new(
            glam::Vec3::new(1., 2., 3.),
            9.,
            glam::Vec3::ONE,
            glam::Vec3::new(0.75, 0., 1.),
            0.,
            std::f32::consts::FRAC_PI_4
        )]
    );
    let draws = &views[0].meshes;
    assert_eq!(
        (draws[0].rgb, draws[0].standard),
        (Some(0xffffff), Some([0.8, 0., 1.]))
    );
    assert_eq!(
        (draws[1].rgb, draws[1].standard),
        (Some(255), Some([0., 0.5, 0.]))
    );
    assert_eq!((draws[2].rgb, draws[2].surface.glow), (None, 0.5));
    assert_eq!(draws[3].surface.emissive, [0.5, 0.89, 6.]);
    assert_eq!(draws[3].surface.glow, 0.);
    assert!(!draws[3].casts_shadow());
    assert!(views[1].meshes[3].casts_shadow());
    assert_eq!(
        draws[3].color_surface().flags,
        ax_graphics::Surface::ADDITIVE | ax_graphics::Surface::VERTEX_COLOR
    );
    for invalid in [
        "specular=0/0",
        "specular=1/0",
        "roughness=-0.01",
        "metallic=1.00000001",
        "base=0.5",
        "specular=false",
        "metal=1",
        "ao=1.1",
        "opacity=false",
        "blend=true",
        "blend='multiply'",
        "emission=-1",
        "emission=1/0",
        "glow=-1",
        "glow=1/0",
        "glow=1, base=0",
        "vertex_color=1",
        "base_map=1",
        "orm=0",
        "emissive_map=1",
        "emission={1,1}",
        "emission={-1,0,0}",
        "emission={1,0/0,1}",
        "emission={1,2,3,4}",
        "normal=0.5",
    ] {
        let mut bad = start(
            &source.replace("m = {}", &format!("m = {{{invalid}}}")),
            Delivery::Live,
        );
        assert!(matches!(bad.draw(BOTH), Err(Fault::Guest("draw", None))));
    }
    assert_eq!(game.draw(BOTH).unwrap(), views);
}

#[test]
fn draw_effects_are_discarded_even_on_error() {
    let probe = r#"
        local nested = {value=7}
        local key, keyed = {{value=11}}, {value=13}
        key[2]=key[1]
        local bytes = buffer.fromstring("A\0B")
        local sample = {a=nested, b=nested, [key]=keyed, pixels=bytes}
        sample.self = sample
        table.freeze(sample)
        local hidden, retained, n = {{value=9}}, nil, 0
        local function clean()
            assert(ax.view()==nil and ax.session().viewer==nil and retained==nil)
            assert(table.isfrozen(sample) and not table.isfrozen(nested))
            assert(hidden[1].value==9 and nested.value==7)
            assert(buffer.tostring(bytes)=="A\0B")
            assert(key[3]==nil and key[1]==key[2] and key[1].value==11 and keyed.value==13)
        end
        clean()
        return {sample=sample,
            init=function(...) clean(); assert(select('#',...)==0 and n==0); n=1 end,
            update=function(...)
                clean(); assert(select('#',...)==0 and n==1)
                nested.value+=1
                key[3]=0
                key[1].value+=1
                keyed.value+=1
                assert(key[3]==0 and key[1].value==12 and keyed.value==14)
                ax.finish_match({scores={nested.value, ax.random_u16()}})
            end,
            draw=function(...)
                assert(select('#',...)==0 and retained==nil and n==1)
                local v=ax.view()
                assert(v.sample.self.a==nested and v.sample.b==nested)
                assert(table.isfrozen(nested) and table.isfrozen(key) and table.isfrozen(keyed))
                assert(v.sample.pixels==bytes and buffer.tostring(bytes)=="A\0B")
                buffer.fill(v.sample.pixels, 0, 255)
                assert(buffer.tostring(bytes)=="\255\255\255")
                retained=v; n=42; hidden[1].value=0
                ax.rect(v.slot, ax.random_u16(), 1, 1, 0)
                if v.slot==2 then BAD end
            end}
    "#;
    let forward = |g: &mut Game| {
        let schema = schema();
        let mut history =
            InputSession::new(&[Local; 2], 3, schema.clone(), Port(0, Default::default())).unwrap();
        let mut results = vec![];
        let ran = g
            .dispatch(
                Duration::MAX,
                1,
                |f| history.step(f, &schema, &wait(f)),
                |r| results.push(r.clone()),
            )
            .unwrap();
        assert_eq!(ran, 1);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].outcome.values[&1], 8);
        results
    };
    let control = forward(&mut start(&probe.replace("BAD", ""), Delivery::Live));
    for bad in [
        "",
        "nested.value=8",
        "key[3]=0",
        "key[1].value=8",
        "keyed.value=8",
        "local alias=v.sample.self.b; alias.value=8",
        "table.move({8},1,1,1,key)",
        "table.sort(key, function() return false end)",
        "v.sample.a={}",
        "v.sample.pixels=buffer.create(0)",
        "v.slot=1",
        "ax.session().teams[1]=2",
        "ax.session().starting_saves[1]='x'",
        "ax.save(1,'x')",
        "ax.clear_save(1)",
        "ax.input(1)",
        "ax.held(1,1)",
        "ax.pressed(1,1)",
        "ax.released(1,1)",
        "ax.finish_match({draw=true})",
        "ax.rect(0,0,1,1,0/0)",
        "ax.rect('3',0,1,1,1)",
        "ax.rect(1.5,0,1,1,1)",
        "ax.rect(1,2,0,4,5)",
        "ax.rect(1,2,3,4,16777216)",
        "ax.canvas(0,180)",
        "ax.canvas(320,180,'unknown')",
        "ax.canvas(320,180); ax.canvas(640,360)",
        "ax.sprite(1,0,0,0,1,0,0,1,1,0)",
        "ax.sprite(1,0,0,1,1,0,0,1.5,1,0)",
        "ax.sprite(1,-1,0,1,1,0,0,1,1,0)",
        "ax.text('1','8',0,0,0)",
        "ax.text(1,'8',0,0,4294967296)",
        "ax.text(1,'8',0,0,0,{1,2,3})",
        r"ax.text(2,'A\255',0,0,0)",
        "ax.text(1,'8',0,0,0,{1,2,3,0/0})",
        "ax.text(2,'AB',2147483647,0,0)",
        "ax.text(1,'1',0,0,0,nil,'middle')",
        r"ax.text_size(2,'A\255')",
        "for i=1,32 do ax.rect(i,0,1,1,1) end",
        "while true do end",
        "local s='x'; for i=1,24 do s=s..s end",
    ] {
        let mut game = start(&probe.replace("BAD", bad), Delivery::Live);
        let views = game.draw(BOTH);
        if bad.is_empty() {
            let views = views.unwrap();
            assert_eq!(views.len(), 2);
            for (i, view) in views.iter().enumerate() {
                assert_eq!(
                    view.rects,
                    [[i as i32 + 1, control[0].outcome.values[&2], 1, 1, 0]]
                );
            }
        } else {
            let stop = if bad.starts_with("while") {
                Some(Stop::Work)
            } else if bad.starts_with("local s=") {
                Some(Stop::Memory)
            } else {
                None
            };
            assert!(
                matches!(views, Err(Fault::Guest("draw", why)) if why==stop),
                "{bad}: {views:?}"
            );
        }
        assert_eq!(game.draw(&[Some(1)]).unwrap()[0].rects.len(), 1);
        assert_eq!(game.last_confirmed(), None);
        assert_eq!(forward(&mut game), control, "{bad}");
    }
}

#[test]
fn uniform_canvas_centers_in_each_view_at_the_smallest_scale() {
    let mut game = start(
        r#"
        local function noop() end
        return {init=noop,update=noop,draw=function()
            if ax.view().slot ~= ax.view().local_slots[1] then
                assert(not pcall(ax.view, "shared"))
            end
            local v = ax.view("grid")
            local c = ax.canvas(240, 240, "uniform")
            assert(c.scale == 2 and c.width == 480 and c.height == 480)
            assert(c.x == (v.width - 480) / 2 and c.y == 160)
        end}
        "#,
        Delivery::Live,
    );
    let views = game.draw_at(SWAPPED, Screen::new([1439, 800])).unwrap();
    assert_eq!(views.len(), 2);
    assert!(views.iter().all(|v| v.uniform_canvas));
}

#[test]
fn bitmap_recording_is_view_local_and_copies_clip_and_scalars() {
    let mut game = start(
        r#"
        local function noop() end
        return {init=noop,update=noop,draw=function()
            local clip={-1,0,12,10}
            ax.text(1,'☃1',-2,0,4294967295,clip)
            clip[1]=99
            if ax.view().slot == 1 then ax.canvas(320,180)
            else assert(not pcall(ax.view, "grid")) end
            for i=1,30 do ax.sprite(2,1,1,1,1,i,0,1,1,0) end
        end}
    "#,
        Delivery::Live,
    );
    let views = game.draw(BOTH).unwrap();
    assert_eq!(views[0].canvas, Some([320, 180]));
    assert_eq!(views[1].canvas, None);
    assert_eq!(views[0].canvas_start, 2);
    assert_eq!(views[1].canvas_start, 0);
    assert_eq!(views[0].hud, views[1].hud);
    let items = &views[0].hud;
    assert_eq!(items.len(), 32);
    assert_eq!(
        items[0].image,
        ax_graphics::canvas::Image::Glyph(1, '☃' as u32)
    );
    assert_eq!(items[0].clip, [-1, 0, 12, 10]);
    assert_eq!(items[0].rgba, u32::MAX);
    assert_eq!(items[1].dst, [6, 0, 6, 10]);
    assert_eq!(game.draw(BOTH).unwrap(), views);
}

#[test]
fn a_full_scene_can_share_work_with_labels_and_recover_after_a_long_line() {
    let mut game = start(
        &format!(
            r#"
        local function noop() end
        return {{init=noop,update=noop,draw=function()
            for i=1,36 do ax.mesh(i,0,0,0) end
            ax.text(1,'123456789012345678901234567890123',0,0,0)
            for i=1,4 do ax.text(2,'P1 SKIPPER  HP 100  READY',0,10*i,0) end
            if ax.view().slot==2 then ax.text(2,'{}',0,0,0) end
        end}}
        "#,
            " ".repeat(Game::DRAW_WORK as usize / View::HUD_QUAD)
        ),
        Delivery::Live,
    );
    let first = game.draw(&[Some(1)]).unwrap();
    assert_eq!(first[0].meshes.len(), 36);
    let hud = &first[0].hud;
    assert_eq!(hud.len(), 33 + 4 * 25);
    assert_eq!(hud[32].dst, [256, 0, 6, 10]);
    assert_eq!(hud[33].dst, [0, 10, 8, 8]);
    assert!(matches!(
        game.draw(BOTH),
        Err(Fault::Guest("draw", Some(Stop::Work)))
    ));
    assert_eq!(game.draw(&[Some(1)]).unwrap(), first);
}

#[test]
fn recording_is_bounded_and_only_available_in_draw() {
    let noop = "local function f() end; return {init=f,update=f,draw=f}";
    let mut game = start(noop, Delivery::Live);
    for invalid in [
        &[Some(0)][..],
        &[Some(3)],
        &[None; MAX_SLOTS + 1],
        &[Some(1), Some(1)],
        &[None, Some(1)],
    ] {
        assert!(game.draw(invalid).is_err());
    }
    assert!(take_calls(&mut game).is_empty());
    assert!(game.draw(&[None]).unwrap()[0].rects.is_empty());
    let full = noop.replace(
        "draw=f",
        "draw=function() for i=1,32 do ax.rect(i,0,1,1,0) end end",
    );
    let mut game = start(&full, Delivery::Live);
    assert_eq!(game.draw(&[Some(1)]).unwrap()[0].rects.len(), 32);

    for (count, args, valid) in [
        (32, "0.25,0,1,16777215", true),
        (33, "0.25,0,1,16777215", true),
        (1, "0/0,0,0,0", false),
        (1, "0,1000000000000000000000000000000000000000,0,0", false),
        (1, "0,0,0,-1", false),
        (1, "0,0,0,0,'missing',0", false),
        (1, "0,0,0,0,nil,0", false),
    ] {
        let entry = noop.replace(
            "draw=f",
            &format!("draw=function() for i=1,{count} do ax.mesh({args}) end end"),
        );
        let mut game = start(&entry, Delivery::Live);
        let result = game.draw(BOTH);
        if valid {
            assert_eq!(
                result.unwrap()[1].meshes,
                vec![
                    MeshDraw {
                        offset: [0.25, 0., 1.],
                        asset: 0,
                        basis: glam::Mat3::IDENTITY.to_cols_array(),
                        rgb: Some(0xffffff),
                        factors: None,
                        motion: Motion::Rest,
                        standard: None,
                        surface: Default::default(),
                    };
                    count
                ]
            );
        } else {
            assert!(matches!(result, Err(Fault::Guest("draw", None))));
        }
    }

    for call in [
        "ax.rect(0,0,1,1,0)",
        "ax.is_local(1)",
        "ax.binding(1,'move')",
        "ax.mouse_mode('captured')",
        "ax.project({0,0,0})",
        "ax.view('shared')",
        "ax.light('ambient',{})",
    ] {
        let fault = noop.replace("update=f", &format!("update=function() {call} end"));
        let mut game = start(&fault, Delivery::Live);
        game.draw(BOTH).unwrap();
        let schema = schema();
        let mut history =
            InputSession::new(&[Local; 2], 3, schema.clone(), Port(0, Default::default())).unwrap();
        let failed = game.dispatch_checked(
            Duration::MAX,
            4,
            |f| history.step(f, &schema, &wait(f)),
            |_| panic!("published a failed update"),
        );
        assert!(
            matches!(failed, Err(Fault::Guest("update", None))),
            "{call}"
        );
        assert_eq!((game.frame(), game.last_confirmed()), (0, None));
        assert!(game.draw(BOTH).is_err());
    }
}

// Check every post-update row *inside* the ordinary cart, including skipped
// redraws and intermediate resimulation. No watches or draws inside dispatch.
fn pickup() -> Game {
    let checked = format!("local function entry()\n{PICKUP}\nend\n")
        + r#"
        local cart = entry()
        local update, n = cart.update, 0
        local wait = {{-1,1,0,0}, {-1,0,0,1}, {-2,2,0,1}, {-1,1,0,1}, {0,0,1,1}}
        local predicted = {[2]={0,0,1,0}, [3]={-2,2,1,0}}
        local draw = cart.draw
        cart.draw = function()
            draw()
            local score = ax.view().sample.score
            ax.mesh(0,0,0,{metallic=score[1], specular=score[2], emission=score[1]*2, opacity=1-score[2]*0.5})
        end
        cart.update = function()
            assert(ax.view()==nil)
            update()
            n+=1
            local row = if predicted[n] and ax.input(1).held==1 then predicted[n] else wait[n]
            local s = cart.sample
            assert(s.pickup==0 and s.x[1]==row[1] and s.x[2]==row[2])
            assert(s.score[1]==row[3] and s.score[2]==row[4])
        end
        return cart
    "#;
    start(&checked, Delivery::Live)
}

fn schema() -> ActionSchema {
    ActionSchema::new(&[Action {
        name: "move",
        kind: ActionKind::Button,
    }])
    .unwrap()
}

fn wait(frame: Frame) -> [Sample; 2] {
    buttons(*[b"PP", b"RH", b"IR", b"PP"][frame as usize])
}

fn buttons(pair: [u8; 2]) -> [Sample; 2] {
    pair.map(|key| Sample {
        buttons: DigitalSample {
            held: u64::from(matches!(key, b'P' | b'H')),
            pressed: u64::from(key == b'P'),
            released: u64::from(key == b'R'),
        },
        ..Default::default()
    })
}

fn present(game: &mut Game, slots: &[Option<u8>], predicted: bool) {
    // Independently specified marker positions and bar lengths, initial then 0..3.
    let [x1, x2, w1, w2] = match (game.frame(), predicted) {
        (2, true) => [80, 80, 9, 1],
        (3, true) => [56, 104, 9, 1],
        (n, _) => [
            [56, 104, 1, 1],
            [68, 92, 1, 1],
            [68, 80, 1, 9],
            [56, 104, 1, 9],
            [68, 92, 1, 9],
        ][n as usize],
    };
    let views = game.draw(slots).unwrap();
    assert_eq!(take_calls(game), vec!["draw"; slots.len()]);
    assert_eq!(views.len(), slots.len());
    for (view, &slot) in views.iter().zip(slots) {
        assert_eq!(view.slot, slot);
        let mut expected = vec![];
        if x1 != 80 && x2 != 80 {
            let tint = if slot == Some(2) { 0x00ff00 } else { 0x00ffff };
            expected.push(MeshDraw {
                offset: [-0.25, 0., 1.],
                asset: 0,
                basis: glam::Mat3::IDENTITY.to_cols_array(),
                rgb: Some(tint),
                factors: None,
                motion: Motion::Rest,
                standard: None,
                surface: Default::default(),
            });
        }
        expected.push(MeshDraw {
            offset: [0.25, 0., 0.],
            asset: 0,
            basis: glam::Mat3::IDENTITY.to_cols_array(),
            rgb: Some(0xff0000),
            factors: None,
            motion: Motion::Rest,
            standard: None,
            surface: Default::default(),
        });
        expected.push(MeshDraw {
            offset: [0.; 3],
            asset: 0,
            basis: glam::Mat3::IDENTITY.to_cols_array(),
            rgb: Some(0xffffff),
            factors: None,
            motion: Motion::Rest,
            standard: Some([0.8, f32::from(w1 == 9), f32::from(w2 == 9)]),
            surface: ax_graphics::Surface {
                glow: if w1 == 9 { 2. } else { 0. },
                opacity: if w2 == 9 { 0.5 } else { 1. },
                ..Default::default()
            },
        });
        assert_eq!(view.meshes, expected);
        assert_eq!(
            view.rects,
            [
                [80, 40, 4, 4, 16777215],
                [x1, 32, 6, 6, 65535],
                [x2, 48, 6, 6, 16776960],
                [8, 8, w1, if slot == Some(1) { 4 } else { 2 }, 65535],
                [8, 16, w2, if slot == Some(2) { 4 } else { 2 }, 16776960],
            ]
        );
    }
}

fn watch_pickup(game: &mut Game) {
    game.watch(vec![
        ("pickup".into(), None),
        ("x".into(), Some(1)),
        ("x".into(), Some(2)),
        ("score".into(), Some(1)),
        ("score".into(), Some(2)),
    ])
    .unwrap();
    assert_eq!(take_calls(game), ["observe"]);
}

fn winner(slot: u8) -> MatchResult {
    MatchResult {
        tick: 1,
        outcome: Outcome {
            kind: OutcomeKind::Scores,
            teams: false,
            values: [(1, i32::from(slot == 1)), (2, i32::from(slot == 2))].into(),
        },
    }
}

#[test]
fn pickup_round_retracts_a_predicted_tie() {
    let source = include_str!("../../examples/pickup/round.luau");
    let schema = schema();
    let wire = Rc::<RefCell<Link>>::default();
    let session =
        |roster, id| InputSession::new(roster, 3, schema.clone(), Port(id, wire.clone())).unwrap();
    let mut receiver = session(&[Remote(1), Local], 0);
    let mut sender = session(&[Local, Remote(0)], 1);
    let mut local =
        InputSession::new(&[Local; 2], 3, schema.clone(), Port(0, Default::default())).unwrap();
    let mut peer = start(source, Delivery::OfflineReplay);
    let mut game = start(source, Delivery::Live);
    let mut straight = start(source, Delivery::OfflineReplay);
    let deadline = Instant::now() + Duration::from_secs(5);
    while (receiver.poll().unwrap(), sender.poll().unwrap())
        != (SessionState::Running, SessionState::Running)
    {
        assert!(Instant::now() < deadline);
    }
    let mut published = vec![];
    let mut saved = vec![];
    // Two pixels at three ticks each. Slot one releases just before contact.
    // Overlap both presses to reset, hold the chord, release, then race again.
    let one = b"PHHHHRIPHHRPHHHHH";
    let two = b"PHHHHHRIPHRIIIIII";
    for (tick, (&a, &b)) in one.iter().zip(two).enumerate() {
        let inputs = buttons([a, b]);
        wire.borrow_mut().hold_a = tick == 5;
        peer.dispatch(
            Duration::MAX,
            1,
            |f| sender.step(f, &schema, &inputs[..1]),
            |_| unreachable!(),
        )
        .unwrap();
        straight
            .dispatch(
                Duration::MAX,
                1,
                |f| local.step(f, &schema, &inputs),
                |_| unreachable!(),
            )
            .unwrap();
        game.dispatch_effects(
            Duration::MAX,
            1,
            |f| receiver.step(f, &schema, &inputs[1..]),
            |r| published.push(r.clone()),
            |_| {},
            |request| saved.push(request),
        )
        .unwrap();
        let views = game.draw(BOTH).unwrap();
        let clean = straight.draw(BOTH).unwrap();
        if tick == 5 {
            assert!(saved.is_empty());
            assert!(published.is_empty() && game.confirmed_result().is_none());
            assert_eq!(game.state.candidate.as_ref().unwrap().outcome.values[&1], 1);
            assert_ne!(views, clean);
        } else {
            assert_eq!(views, clean);
        }
        // Winner highlight, then cleared scores and the diamond, then the other winner.
        let has = |dst| views[0].hud.iter().any(|q| q.dst == dst);
        match tick {
            6 | 7 => assert!(has([100, 6, 52, 22])),
            8..=10 => {
                assert!(has([73, 62, 14, 4]) && !has([100, 6, 52, 22]));
                assert_eq!(has([53, 89, 2, 9]), tick < 10);
            }
            15 => assert!(has([73, 62, 14, 4])),
            16 => assert!(has([8, 6, 52, 22])),
            _ => {}
        }
    }
    assert_eq!(game.last_confirmed(), Some(16));
    assert_eq!(
        saved,
        [
            ConfirmedSave {
                tick: 5,
                slot: 2,
                bytes: Some(b"11".to_vec())
            },
            ConfirmedSave {
                tick: 16,
                slot: 1,
                bytes: Some(b"11".to_vec())
            },
            ConfirmedSave {
                tick: 16,
                slot: 2,
                bytes: None
            },
        ]
    );
    let work = game.work();
    assert_eq!((work.restores, work.max_depth, work.resimulated), (1, 1, 1));
    assert_eq!(
        published,
        [MatchResult {
            tick: 5,
            ..winner(2)
        }]
    );
    assert_eq!(game.confirmed_result(), straight.confirmed_result());
}

#[test]
fn local_views_across_a_real_late_correction() {
    let schema = schema();
    for slots in [&[][..], &[Some(1)], &[Some(2)], BOTH, SWAPPED, &[None]] {
        for late in [false, true] {
            let wire = Rc::<RefCell<Link>>::default();
            let roster = if late { [Remote(1), Local] } else { [Local; 2] };
            let mut history =
                InputSession::new(&roster, 3, schema.clone(), Port(0, wire.clone())).unwrap();
            let mut game = pickup();
            let mut published = vec![];
            let mut attempts = vec![];
            let mut advances = vec![];
            let mut peer = late.then(|| {
                let mut sender = InputSession::new(
                    &[Local, Remote(0)],
                    3,
                    schema.clone(),
                    Port(1, wire.clone()),
                )
                .unwrap();
                // The sender predicts slot two, not the receiver's slot one.
                let other = start(PICKUP, Delivery::OfflineReplay);
                let deadline = Instant::now() + Duration::from_secs(5);
                while (history.poll().unwrap(), sender.poll().unwrap())
                    != (SessionState::Running, SessionState::Running)
                {
                    assert!(Instant::now() < deadline);
                }
                (sender, other)
            });
            assert_eq!(
                game.dispatch(Duration::ZERO, 2, |_| unreachable!(), |_| unreachable!())
                    .unwrap(),
                0
            );
            present(&mut game, slots, false);
            for attempt in 0..if late { 5 } else { 4 } {
                if let Some((sender, other)) = &mut peer {
                    wire.borrow_mut().hold_a = (1..=3).contains(&attempt);
                    if attempt < 4 {
                        assert_eq!(
                            other
                                .dispatch(
                                    Duration::MAX,
                                    1,
                                    |f| sender.step(f, &schema, &wait(f)[..1]),
                                    |_| panic!("offline publication")
                                )
                                .unwrap(),
                            1
                        );
                    }
                }
                // Three ticks at 25 ms. Both the stall and the corrected retry
                // of frame 3 happen at the first nanosecond it is due.
                let ns = if attempt < 3 { 25_000_000 } else { 33_333_334 };
                let ran = game
                    .dispatch(
                        Duration::from_nanos(ns),
                        1,
                        |f| {
                            attempts.push(f);
                            let step = history.step(f, &schema, &wait(f)[usize::from(late)..])?;
                            for request in &step.0 {
                                if let GgrsRequest::AdvanceFrame { inputs } = request {
                                    advances.push([inputs[0].0, inputs[1].0]);
                                }
                            }
                            Ok(step)
                        },
                        |r| published.push(r.clone()),
                    )
                    .unwrap();
                let stalled = late && attempt == 3;
                assert_eq!(ran, u16::from(!stalled));
                let updates = if attempt == 4 { 3 } else { ran.into() };
                assert_eq!(take_calls(&mut game), vec!["update"; updates]);
                let predicted = late && (1..=3).contains(&attempt);
                if predicted {
                    assert_eq!(game.last_confirmed(), Some(0));
                    assert!(game.confirmed_result().is_none() && published.is_empty());
                }
                present(&mut game, slots, predicted);
                if slots.len() == 2 {
                    present(
                        &mut game,
                        if slots == BOTH { SWAPPED } else { BOTH },
                        predicted,
                    );
                }
            }
            assert_eq!(
                attempts,
                if late {
                    vec![0, 1, 2, 3, 3]
                } else {
                    vec![0, 1, 2, 3]
                }
            );
            let w = game.work();
            // The two speculative rows carry held, but not pressed. The
            // remaining suffix must be the exact actual samples, in order.
            let mut expected = vec![wait(0)];
            if late {
                let held = wait(1)[1];
                expected.extend([[held, held], [held, wait(2)[1]]]);
            }
            expected.extend([wait(1), wait(2), wait(3)]);
            assert_eq!(advances, expected);
            assert_eq!(
                (w.stalls, w.restores, w.max_depth, w.resimulated),
                if late { (1, 1, 2, 2) } else { (0, 0, 0, 0) }
            );
            assert_eq!((game.frame(), game.last_confirmed()), (4, Some(3)));
            assert_eq!(game.confirmed_result(), Some(&winner(2)));
            // Reject stale direct input; only the session can replace history.
            assert!(
                history
                    .step(1, &schema, &wait(1)[usize::from(late)..])
                    .is_err()
            );
            // Replaying frames 1 and 2 must neither rewind nor consume clock time.
            for (ns, expected) in [(33_333_334, 0), (41_666_666, 0), (41_666_667, 1)] {
                let ran = game
                    .dispatch(
                        Duration::from_nanos(ns),
                        2,
                        |f| {
                            assert_eq!((expected, f), (1, 4));
                            history.step(f, &schema, &buttons(*b"HH")[usize::from(late)..])
                        },
                        |r| published.push(r.clone()),
                    )
                    .unwrap();
                assert_eq!(ran, expected);
                assert_eq!(take_calls(&mut game), vec!["update"; ran.into()]);
            }
            assert_eq!(game.frame(), 5);
            assert_eq!(published, [winner(2)]);
        }
    }
}

#[test]
fn selected_draws_restore_current_even_after_an_error() {
    let entry = PICKUP.replace(
        "local s = view.sample",
        "local s = view.sample; if s.x[2] == 0 then error('contact') end",
    );
    let mut game = start(&entry, Delivery::OfflineReplay);
    let schema = schema();
    let mut history =
        InputSession::new(&[Local; 2], 3, schema.clone(), Port(0, Default::default())).unwrap();
    let mut cells = Vec::new();
    game.dispatch(
        Duration::MAX,
        4,
        |f| {
            let step = history.step(f, &schema, &wait(f))?;
            for request in &step.0 {
                if let GgrsRequest::SaveGameState { cell, frame } = request
                    && *frame > 0
                {
                    cells.push(cell.clone());
                }
            }
            Ok(step)
        },
        |_| panic!("offline publication"),
    )
    .unwrap();
    assert_eq!(take_calls(&mut game), ["update"; 4]);
    let current = game.draw(BOTH).unwrap();
    let budgets = Budgets::new(32 << 20);
    let draw = |game: &mut Game, index: usize, tick, slot| {
        let checkpoint = cells[index].data().unwrap();
        game.record_confirmed_at(tick, &checkpoint, &[slot], Screen::HEADLESS, &budgets)
            .map(|(mut views, _)| views.remove(0))
    };
    assert!(draw(&mut game, 1, 0, None).is_err());
    let first = draw(&mut game, 0, 0, Some(2)).unwrap();
    assert_eq!((first.slot, first.meshes[0].rgb), (Some(2), Some(65280)));
    assert!(matches!(
        draw(&mut game, 1, 1, None),
        Err(Fault::Guest("draw", _))
    ));
    assert_eq!(game.draw(BOTH).unwrap(), current);
    let reset = draw(&mut game, 2, 2, None).unwrap();
    assert_eq!((reset.slot, reset.meshes[0].rgb), (None, Some(65535)));
    assert_eq!(game.draw(BOTH).unwrap(), current);
}

#[test]
fn pickup_cadence() {
    use std::io::Write;
    let schema = schema();
    for mode in ["disabled", "slow", "irregular", "uncapped"] {
        let mut game = pickup();
        let mut history =
            InputSession::new(&[Local; 2], 3, schema.clone(), Port(0, Default::default())).unwrap();
        let mut published = vec![];
        let mut ticks = vec![];
        let (mut frames, mut dispatches, mut catch_up, mut burst) = (0, 0usize, 0, Duration::ZERO);
        let mut longest_draw = Duration::ZERO;
        let start = Instant::now();
        while game.frame() < 4 {
            assert!(start.elapsed() < Duration::from_secs(5) && dispatches < 100_000);
            let due = if mode == "uncapped" {
                start.elapsed()
            } else {
                Duration::from_millis([0, 3, 11, 12, 55, 55][dispatches])
            };
            let begin = Instant::now();
            let ran = game
                .dispatch(
                    due,
                    (4 - game.frame() as u16).min(2),
                    |f| {
                        ticks.push(f);
                        history.step(f, &schema, &wait(f))
                    },
                    |r| published.push(r.clone()),
                )
                .unwrap();
            if ran > 0 {
                burst = burst.max(begin.elapsed());
            }
            if mode != "uncapped" {
                assert_eq!(ran, [0, 0, 1, 0, 2, 1][dispatches]);
            }
            assert_eq!(take_calls(&mut game), vec!["update"; ran.into()]);
            dispatches += 1;
            catch_up += usize::from(ran > 1);
            if mode != "disabled" && (mode != "slow" || dispatches.is_multiple_of(3)) {
                let begin = Instant::now();
                present(&mut game, BOTH, false);
                longest_draw = longest_draw.max(begin.elapsed());
                frames += 1;
            }
        }
        assert_eq!(ticks, [0, 1, 2, 3]);
        assert_eq!(game.last_confirmed(), Some(3));
        assert_eq!(published, [winner(2)]);
        // Visible in ordinary workspace CI, separate from the straight trace.
        writeln!(std::io::stderr(), "Game {mode}: ticks={} frames={frames} dispatches={dispatches} catch_up={catch_up} max_update_burst={burst:?} max_frame_check={longest_draw:?}", game.frame()).unwrap();
    }
}

#[test]
#[ignore = "extended pacing and catch-up coverage via ./tools/check.sh cadence"]
fn pickup_cadence_stress() {
    let schema = schema();
    // Cumulative two-step Pickup, not the editable round's restart rule.
    let no_draw = PICKUP.replace("draw = function()", "draw = function() do return end");
    // Only the first contact can go to slot 2; subsequent ties go to slot 1.
    for (seed, contest, release, contact, final_row) in [
        (2, *b"HH", *b"RR", [0, 0, 0, 1, 0], [0, -1, 1, 180, 0]),
        (2, *b"RH", *b"IR", [0, -1, 0, 0, 1], [0, -1, 1, 179, 1]),
        (1, *b"HH", *b"RR", [1, 1, 1, 1, 0], [1, 0, 2, 180, 0]),
    ] {
        let run = |source: &str| {
            let mut game = start_seeded(source, Delivery::OfflineReplay, seed);
            watch_pickup(&mut game);
            let mut history =
                InputSession::new(&[Local; 2], 3, schema.clone(), Port(0, Default::default()))
                    .unwrap();
            // Keep supplying beyond tick 719 so an extra update cannot hide at EOF.
            let schema = &schema;
            let supply = move |f: Frame| {
                let pair = match f % 4 {
                    0 if f != 0 => *b"HH",
                    1 => contest,
                    2 => release,
                    _ => *b"PP",
                };
                history.step(f, schema, &buttons(pair))
            };
            (game, supply)
        };
        let (mut straight, supply) = run(PICKUP);
        assert_eq!(
            straight
                .dispatch(Duration::MAX, 720, supply, |_| unreachable!())
                .unwrap(),
            720
        );
        let rows = straight.confirmed_rows();
        assert_eq!(rows.len(), 721);
        let p = contact[0];
        assert_eq!(rows[0], [p, p - 2, p + 2, 0, 0].map(Ok));
        assert_eq!(rows[1], [p, p - 1, p + 1, 0, 0].map(Ok));
        assert_eq!(rows[2], contact.map(Ok));
        assert_eq!(rows[3], [p, p - 2, p + 2, contact[3], contact[4]].map(Ok));
        assert_eq!(rows[4], [p, p - 1, p + 1, contact[3], contact[4]].map(Ok));
        assert_eq!(rows[720], final_row.map(Ok));
        // Race four ticks under the real clock too. Redraws may repeat a
        // boundary or skip one, but must never change the watched trajectory.
        let reordered = PICKUP.replace("local duel = {}", "local duel = {x=false, pickup=false}");
        for redraw in [false, true] {
            let (mut game, mut supply) = run(&reordered);
            let (mut frames, mut dispatches, mut catch_up, mut burst) = (0, 0, 0, Duration::ZERO);
            let clock = Instant::now();
            while game.frame() < 4 {
                let due = clock.elapsed();
                assert!(due < Duration::from_secs(5));
                let begin = Instant::now();
                let ran = game
                    .dispatch(
                        due,
                        (4 - game.frame() as u16).min(2),
                        &mut supply,
                        |_| unreachable!(),
                    )
                    .unwrap();
                if ran > 0 {
                    burst = burst.max(begin.elapsed());
                }
                dispatches += 1;
                catch_up += usize::from(ran > 1);
                if redraw {
                    let view = game.draw(&[Some(1)]).unwrap();
                    let x = rows[game.frame() as usize][1].unwrap();
                    assert_eq!(view[0].rects[1][0], 80 + 12 * x);
                    frames += 1;
                } else if ran == 0 {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            assert_eq!(game.confirmed_rows(), &rows[..=4]);
            assert_eq!(game.confirmed_result(), straight.confirmed_result());
            eprintln!(
                "paced: 4 ticks, {dispatches} dispatches, {frames} frames, catch-up dispatches={catch_up}, max update burst {burst:?}"
            );
        }
        for (source, visible) in [(PICKUP, true), (no_draw.as_str(), false)] {
            let (mut game, mut supply) = run(source);
            let (mut frames, mut dispatches, mut catch_up, mut burst) = (0, 0, 0, Duration::ZERO);
            let schedule = [(9, 1, false), (10, 0, true), (11, 0, true)]
                .into_iter()
                .chain(std::iter::repeat_n((6000, 2, false), 359))
                .chain([(6000, 1, true), (6001, 0, true), (6002, 0, true)]);
            for (ms, expected, redraw) in schedule {
                let begin = Instant::now();
                let ran = game
                    .dispatch(
                        Duration::from_millis(ms),
                        2,
                        &mut supply,
                        |_| unreachable!(),
                    )
                    .unwrap();
                if ran > 0 {
                    burst = burst.max(begin.elapsed());
                }
                assert_eq!(ran, expected);
                assert_eq!(
                    take_calls(&mut game),
                    ["update", "observe"].repeat(ran.into())
                );
                dispatches += 1;
                catch_up += usize::from(ran > 1);
                if redraw {
                    let views = game.draw(&[Some(1)]).unwrap();
                    assert_eq!(take_calls(&mut game), ["draw"]);
                    frames += views.len();
                    if visible {
                        let x = rows[game.frame() as usize][1].unwrap();
                        assert_eq!(views[0].rects[1][0], 80 + 12 * x);
                    } else {
                        assert!(views[0].rects.is_empty());
                    }
                }
            }
            assert_eq!(game.confirmed_rows(), rows);
            assert_eq!(
                (game.frame(), dispatches, frames, catch_up),
                (720, 365, 5, 359)
            );
            eprintln!(
                "fake clock: {} ticks, {dispatches} dispatches, {frames} frames, catch-up dispatches={catch_up}, max update burst {burst:?}",
                game.frame()
            );
        }
    }
}

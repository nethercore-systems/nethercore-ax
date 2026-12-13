use ax_bench::host::{Editor, Event, HostVm, Profile};
use mlua::{Error, ErrorContext, Function, IntoLua, Result, Table, Value};
mod duel_surface;

struct Game {
    vm: HostVm,
    update: Function,
    fixture: Table,
}

impl Game {
    fn tick(&self, input: impl IntoLua) -> Result<()> {
        self.vm.run(|_| {
            self.fixture.raw_set("input", input)?;
            self.update.call(())
        })
    }
}

fn start(source: &str, seed: u16) -> Result<Game> {
    start_with_saves(source, seed, &[None; 2], &[None; 2])
}

fn start_with_saves(
    source: &str,
    seed: u16,
    proposed: &duel_surface::StartingSaves<'_>,
    peer: &duel_surface::StartingSaves<'_>,
) -> Result<Game> {
    start_game(source, seed, proposed, peer, |_, _| Ok(()))
}

fn start_game(
    source: &str,
    seed: u16,
    proposed: &duel_surface::StartingSaves<'_>,
    peer: &duel_surface::StartingSaves<'_>,
    install: impl FnOnce(&mlua::Lua, &Table) -> Result<()>,
) -> Result<Game> {
    // Trusted duel fixture limits only, not production save quotas.
    ax_bench::save_slot::check_starting_save_agreement(2, proposed, peer, 1, 16, 24)
        .map_err(|e| Error::runtime(format!("starting saves: {e:?}")))?;
    let vm = HostVm::fixture(Profile::Game, false)?;
    let (init, update, fixture) = vm.run(|lua| {
        let (cart, fixture) =
            duel_surface::load(lua, source, seed, proposed, |env| install(lua, env))?;
        let callback = |name: &str| {
            cart.raw_get::<Function>(name)
                .with_context(|_| format!("callback {name}"))
        };
        let init = callback("init")?;
        let update = callback("update")?;
        let _draw = callback("draw")?; // Required even when headless. Never called here.
        Ok((init, update, fixture))
    })?;
    vm.run(|_| init.call::<()>(()))?;
    Ok(Game {
        vm,
        update,
        fixture,
    })
}

fn observed_i32(value: Value) -> Result<i32> {
    // mlua preserves negative zero as a float; both zeros have one wire encoding.
    if matches!(value, Value::Number(n) if n == 0.0) {
        return Ok(0);
    }
    value
        .as_i32()
        .ok_or_else(|| Error::runtime("expected an i32 observation"))
}

fn tick(source: &str, input: i32) -> Result<i32> {
    let game = start(source, duel::SEED)?;
    game.tick(input)?;
    observed_i32(game.fixture.raw_get("score")?).context("fixture.score")
}

const CART: &str = r#"return {
    init = function(...)
        assert(select('#', ...) == 0 and fixture.score == nil and fixture.input == nil)
        fixture.score = fixture_session.player_count
    end,
    update = function(...)
        assert(select('#', ...) == 0)
        fixture.score += fixture.input
    end,
    draw = function() error('headless draw ran') end,
}"#;

fn main() -> Result<()> {
    match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [] => println!("{}", tick(CART, 5)?),
        [cmd, recording, seed]
            if matches!(cmd.as_str(), "trace" | "trace-paced" | "trace-paced-draw") =>
        {
            duel::trace(cmd, recording, seed.parse().map_err(Error::external)?)?
        }
        [cmd] if cmd == "editor" => {
            let mut app = Editor::start(include_str!("../fixtures/editor-clock.luau"), true, true)?;
            for event in [Event::Press, Event::FocusLost, Event::Redraw] {
                app.dispatch(event)?;
            }
            app.cancel();
            println!("editor: press, blur, redraw, stopped");
        }
        _ => {
            return Err(Error::runtime(
                "usage: trusted-tick [editor | (trace|trace-paced|trace-paced-draw) (both|wait|loadout|loadout-swapped) SEED]",
            ));
        }
    }
    Ok(())
}

#[path = "../fixtures/duel/replay.rs"]
mod duel;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agreed_saves_reach_init() -> Result<()> {
        let saves = [Some((1, b"loadout".as_slice())), None];
        let source = CART.replace(
            "fixture.score = fixture_session.player_count",
            "local s = fixture_session.starting_saves; assert(s[1] == 'loadout' and s[2] == nil)",
        );
        start_with_saves(&source, duel::SEED, &saves, &saves)?;
        let swapped = [None, saves[0]];
        assert!(matches!(
            start_with_saves(&source, duel::SEED, &saves, &swapped),
            Err(e) if e.to_string().contains("starting saves: Disagreement")
        ));
        Ok(())
    }

    #[test]
    fn fixture_surface() -> Result<()> {
        let update = "fixture.score += fixture.input";
        for call in [
            "editor_clock()",
            "os.clock()",
            "math.random()",
            "math.randomseed(1)",
            "require('module')",
            "loadstring('return 1')",
            "gcinfo()",
            "collectgarbage()",
            "setmetatable({}, {})",
            "getfenv()",
            "pairs({})",
            "next({})",
            "tostring({})",
        ] {
            let error = tick(&CART.replace(update, call), 5)
                .unwrap_err()
                .to_string();
            assert!(error.contains("nil"), "{call}: {error}");
        }
        for syntax in [
            "for k in {} do end",
            "local x = `text`",
            "local x = #{}",
            "local x = 2 ^ 3",
            "local x = [=[string]=]",
        ] {
            let error = tick(&CART.replace(update, syntax), 5)
                .unwrap_err()
                .to_string();
            assert!(
                error.contains("unsupported fixture syntax"),
                "{syntax}: {error}"
            );
        }
        for write in [
            "fixture_session = {}",
            "s.seed = 0",
            "s.slots[1] = 2",
            "s.teams[1] = 2",
            "local p = s.params; p.spawn_distance = 99",
        ] {
            let body = format!(
                "if fixture.input == 0 then {write} end
                assert(s == fixture_session and s.player_count == 2 and s.seed == 2)
                assert(s.mode == 'pickup-duel' and s.params.spawn_distance == 2)
                assert(s.slots[1] == 1 and s.slots[2] == 2)
                assert(s.teams[1] == 1 and s.teams[2] == 2)
                {update}"
            );
            let source = format!("local s = fixture_session; {CART}").replace(update, &body);
            let game = start(&source, duel::SEED)?;
            let error = game.tick(0).unwrap_err().to_string();
            assert!(error.contains("readonly"), "{write}: {error}");
            game.tick(5)?; // Same guest, after the failed write.
            assert_eq!(game.fixture.get::<Value>("score")?.as_i32(), Some(7));
        }
        for (expr, expected) in [
            ("-2147483648", Some(i32::MIN)),
            ("2147483647", Some(i32::MAX)),
            ("-0.0", Some(0)),
            ("2147483648", None),
            ("0 / 0", None),
            ("1 / 0", None),
            ("-1 / 0", None),
            ("0.5", None),
            ("'1'", None),
        ] {
            let result = tick(&CART.replace(update, &format!("fixture.score = {expr}")), 5);
            match expected {
                Some(n) => assert_eq!(result?, n, "{expr}"),
                None => assert!(
                    result.unwrap_err().to_string().contains("expected an i32"),
                    "{expr}"
                ),
            }
        }
        Ok(())
    }

    #[test]
    fn trusted_parry_box_casts_return_ranked_hits_in_both_dimensions() -> Result<()> {
        let update = "fixture.score += fixture.input";
        let source = CART.replace(
            update,
            "local a = {7, {2, -1}, {3, 1}}
             local b = {3, {2, -1}, {3, 1}}
             local c = {9, {1, -1}, {2, 1}}
             local hits = fixture_ray_boxes(2, {0, 1}, {2, 0}, 2, {a, b, c}, nil, 3)
             assert(hits[1][1] == 1 and hits[1][2] == 9)
             assert(hits[2][1] == 2 and hits[2][2] == 3)
             assert(hits[3][1] == 2 and hits[3][2] == 7 and hits[4] == nil)
             hits = fixture_ray_boxes(2, {0, 1}, {2, 0}, 2, {c, b, a}, 9, 1)
             assert(hits[1][1] == 2 and hits[1][2] == 3 and hits[2] == nil)
             local box = {5, {1, -1, 2}, {2, 1, 3}}
             hits = fixture_ray_boxes(3, {0, 0, 0}, {1, 0, 0}, 2, {box}, nil, 1)
             assert(hits[1] == nil)
             hits = fixture_ray_boxes(3, {0, 0, 2}, {1, 0, 0}, 2, {box}, nil, 1)
             assert(hits[1][1] == 1 and hits[1][2] == 5)
             hits = fixture_ray_boxes(3, {1, 0, 2}, {1, 0, 0}, -0.0, {box}, nil, 1)
             assert(hits[1][1] == 0 and 1 / hits[1][1] > 0)
             fixture.score = hits[1][2]",
        );
        assert_eq!(tick(&source, 0)?, 5);
        Ok(())
    }

    #[test]
    fn trusted_ray_cast_spends_dispatch_work() -> Result<()> {
        let update = "fixture.score += fixture.input";
        let cast = "fixture_ray_box({3,0,0}, {-1,0,0}, 2, {-1,-1,-1}, {1,1,1})";
        let valid = CART.replace(update, &format!("fixture.score = {cast}"));
        assert_eq!(tick(&valid, 0)?, 2);
        let repeat = |expr| {
            let many = format!("for i = 1, 313 do fixture.score = {expr} end");
            CART.replace(update, &many)
        };
        assert_eq!(tick(&repeat("2"), 0)?, 2);
        let error = tick(&repeat(cast), 0).unwrap_err();
        assert_eq!(error.downcast_ref(), Some(&ax_bench::host::Stop::Work));
        assert_eq!(tick(&valid, 0)?, 2);
        Ok(())
    }

    #[test]
    fn trusted_parry_box_casts_charge_candidates_even_with_zero_output() -> Result<()> {
        let update = "fixture.score += fixture.input";
        let source = |cap, calls| {
            CART.replace(
                update,
                &format!(
                    "local o, d = {{0, 0}}, {{1, 0}}
                     local boxes = {{{{1, {{2, -1}}, {{3, 1}}}}}}
                     for i = 1, {calls} do
                         local hits = fixture_ray_boxes(2, o, d, 2, boxes, nil, {cap})
                         fixture.score = if hits[1] then hits[1][1] else 0
                     end"
                ),
            )
        };
        assert_eq!(tick(&source(0, 1), 0)?, 0);
        let error = tick(&source(0, 79), 0).unwrap_err();
        assert_eq!(error.downcast_ref(), Some(&ax_bench::host::Stop::Work));
        assert_eq!(tick(&source(1, 1), 0)?, 2);
        Ok(())
    }

    #[test]
    fn each_guest_entry_has_a_work_budget() {
        let work = "for i = 1, 50000 do fixture.counter = i end";
        for source in [
            format!("{work}; {CART}"),
            CART.replace("fixture.score = fixture_session.player_count", work),
            CART.replace("fixture.score += fixture.input", work),
        ] {
            let error = tick(&source, 5).unwrap_err();
            assert_eq!(
                error.downcast_ref(),
                Some(&ax_bench::host::Stop::Work),
                "{error}"
            );
            assert_eq!(tick(CART, 5).unwrap(), 7);
        }
    }

    #[test]
    fn guest_heap_exhaustion_discards_only_that_instance() -> Result<()> {
        let source = CART.replace(
            "fixture.score += fixture.input",
            "local s = 'a'; for i = 1, 24 do s = s .. s end",
        );
        let healthy = start(CART, duel::SEED)?;
        for _ in 0..3 {
            let failed = start(&source, duel::SEED)?;
            for _ in 0..2 {
                let error = failed.tick(0).unwrap_err();
                assert_eq!(
                    error.downcast_ref(),
                    Some(&ax_bench::host::Stop::Memory),
                    "{error}"
                );
            }
            healthy.tick(1)?;
        }
        assert_eq!(healthy.fixture.raw_get::<i32>("score")?, 5);
        assert_eq!(tick(CART, 5)?, 7);
        Ok(())
    }

    #[test]
    fn trusted_tick_and_error_recovery() {
        assert_eq!(tick(CART, 5).unwrap(), 7);
        assert_eq!(tick(CART, -3).unwrap(), -1);
        assert_eq!(tick(CART, 5).unwrap(), 7);
        for (source, diagnostic) in [
            ("return {".to_string(), "trusted-fixture"),
            (CART.replace("draw =", "other ="), "callback draw"),
            (
                CART.replace("update =", "update = false, other ="),
                "callback update",
            ),
            (CART.replace("init =", "other ="), "callback init"),
            (
                CART.replace(
                    "fixture.score = fixture_session.player_count",
                    "error('init failed')",
                ),
                "init failed",
            ),
            (
                CART.replace("fixture.score += fixture.input", "fixture.score = 7.5"),
                "fixture.score",
            ),
            (
                CART.replace("fixture.score += fixture.input", "error('fixture failed')"),
                "fixture failed",
            ),
        ] {
            let error = tick(&source, 5).unwrap_err().to_string();
            assert!(error.contains(diagnostic), "{error}");
            assert_eq!(tick(CART, 5).unwrap(), 7);
        }
    }
}

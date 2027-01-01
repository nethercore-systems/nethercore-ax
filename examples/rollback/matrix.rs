//! Measure the #7 whole-arena technique on the fixed two-player snapshot workload.
use super::*;
use std::time::Duration;

const CART: &str = include_str!("../../fixtures/duel/duel.luau");
fn source(capacity: usize, heavy: bool) -> String {
    let bytes = capacity / 2;
    let writes = if heavy { 64 } else { 1 };
    format!(
        r#"
fixture_session = {{ player_count=2, mode='pickup-duel', params={{spawn_distance=2}} }}
fixture = {{ input={{0,0}} }}
function random_u16() return math.random(0,65535) end
local cart = (function() {CART} end)()
local pad, tick, keep, latest
function init(seed)
    math.randomseed(seed); cart.init(); pad=buffer.create({bytes}); tick=0; latest=0
end
function update(move)
    tick+=1; fixture.input[1]=move; fixture.input[2]=-1; cart.update()
    local first=(tick*997)%{bytes}
    for i=0,{writes}-1 do
        local p=(first+i*4096)%{bytes}; local v=(buffer.readu8(pad,p)+1)%256
        buffer.writeu8(pad,p,v); latest=v
    end
    if {heavy} then
        local a={{}}; for i=1,96 do a[i]={{tick,i}} end; keep=a
    end
end
function observe()
    local d=fixture.duel
    return d.pickup,d.x[1],d.x[2],d.score[1],d.score[2],tick,latest,if keep then keep[96][1] else 0
end
function probe() return buffer.readu8(pad,((tick+1)*997)%{bytes}) end
"#
    )
}
fn percentile(values: &mut [u128], p: usize) -> u128 {
    values.sort_unstable();
    values[(values.len() * p).div_ceil(100) - 1]
}
fn unsupported_row(hz: usize, mib: usize, workload: &str, status: &str) -> String {
    format!("{hz},{mib},{workload},{status},0,,,,,,,,,,,,")
}
fn start(capacity: usize, src: &str) -> Result<Option<Game>> {
    match Game::fixture(2, capacity, src, Some((c"buffer", ffi::luaopen_buffer))) {
        Ok(game) => Ok(Some(game)),
        Err(e) if is_arena_refusal(&*e) => Ok(None),
        Err(e) => Err(e),
    }
}
fn cell(mib: usize, hz: usize, heavy: bool, src: &str, samples: usize, paced: bool) -> Result<()> {
    let capacity = mib << 20;
    let workload = if heavy { "churn" } else { "sparse" };
    let Some(mut live) = start(capacity, src)? else {
        println!(
            "{}",
            unsupported_row(hz, mib, workload, "unsupported_at_init")
        );
        return Ok(());
    };
    // The first instance already started with identical inputs; a second failure is fatal.
    let mut straight = Game::fixture(2, capacity, src, Some((c"buffer", ffi::luaopen_buffer)))?;
    let mut times: [Vec<u128>; 3] = Default::default();
    let mut requested = 0;
    let mut max_used = 0;
    let interval = Duration::from_secs_f64(1.0 / hz as f64);
    let start = Instant::now();
    for i in 0..samples + 8 {
        // Run at the declared cadence. Verification work and sleeps are not stage costs.
        if paced {
            std::thread::sleep(
                (start + interval * i as u32).saturating_duration_since(Instant::now()),
            );
        }
        let movement = if (i / 3) % 2 == 0 { 1 } else { 0 };
        let want = if i == 0 {
            match straight.update(movement) {
                Ok(()) => straight.observe()?,
                Err(e) if is_arena_refusal(&*e) => {
                    println!(
                        "{}",
                        unsupported_row(hz, mib, workload, "unsupported_at_update")
                    );
                    return Ok(());
                }
                Err(e) => return Err(e),
            }
        } else {
            straight.step(movement)?
        };
        let before = live.call::<1>(c"probe", None)?;
        let t = Instant::now();
        let snap = black_box(live.save());
        let capture = t.elapsed().as_nanos();
        let bytes = live.arena.requested.get();
        let t = Instant::now();
        let actual = live.step(movement)?;
        let tick = t.elapsed().as_nanos();
        let growth = live.arena.requested.get() - bytes;
        assert_eq!(actual, want);
        let used = unsafe {
            ffi::lua_gc(live.l, ffi::LUA_GCCOUNT, 0) * 1024
                + ffi::lua_gc(live.l, ffi::LUA_GCCOUNTB, 0)
        };
        let t = Instant::now();
        live.restore(black_box(&snap))?;
        let restore = t.elapsed().as_nanos();
        assert_eq!(live.call::<1>(c"probe", None)?, before);
        assert_eq!(live.step(movement)?, want);
        if i >= 8 {
            for (v, t) in times.iter_mut().zip([tick, capture, restore]) {
                v.push(t);
            }
            requested += growth;
            max_used = max_used.max(used);
        }
    }
    print!(
        "{hz},{mib},{workload},ok,{samples},{requested},{max_used},{}",
        if heavy { 64 } else { 1 }
    );
    for mut v in times {
        for p in [50, 95, 99] {
            print!(",{}", percentile(&mut v, p));
        }
    }
    println!();
    Ok(())
}
pub(super) fn run() -> Result<()> {
    println!(
        "hz,mib,workload,status,samples,allocator_growth_bytes,peak_post_gc_vm_bytes,dirty_payload_bytes_per_tick,tick_p50_ns,tick_p95_ns,tick_p99_ns,capture_p50_ns,capture_p95_ns,capture_p99_ns,restore_p50_ns,restore_p95_ns,restore_p99_ns"
    );
    for hz in [60, 120] {
        for mib in [1, 2, 4, 8, 16] {
            for heavy in [false, true] {
                let src = source(mib << 20, heavy);
                cell(mib, hz, heavy, &src, 2 * hz, true)?;
            }
        }
    }
    Ok(())
}
#[test]
fn restores_duel_and_payload() {
    for heavy in [false, true] {
        let src = source(2 << 20, heavy);
        cell(2, 60, heavy, &src, 3, false).unwrap();
    }
}

// #169 used this workload to check host-side save ordering. Keep that
// regression here until #225 can replay the same slots through a real cart.
#[test]
fn agreed_loadouts_follow_the_slot() -> Result<()> {
    use ax_core::save_slot::{AdmissionError, check_starting_save_agreement};
    use mlua::{Function, Table};

    let loadout = Some((1, b"loadout".as_slice()));
    for (slots, initial, final_scores) in [
        ([loadout, None], [2, 0], [3, 0]),
        ([None, loadout], [0, 2], [1, 2]),
    ] {
        let agree = |peer: &[_]| check_starting_save_agreement(2, &slots, peer, 1, 16, 24);
        assert_eq!(
            agree(&[slots[1], slots[0]]),
            Err(AdmissionError::Disagreement)
        );
        assert_eq!(agree(&[None, None]), Err(AdmissionError::Disagreement));
        assert_eq!(agree(&slots), Ok(7));

        let lua = mlua::Lua::new();
        lua.load(source(1 << 20, false)).exec()?;
        let globals = lua.globals();
        let saves = lua.create_table()?;
        for (i, entry) in slots.iter().enumerate() {
            if let Some((_, bytes)) = entry {
                saves.raw_set(i + 1, lua.create_string(bytes)?)?;
            }
        }
        saves.set_readonly(true);
        globals
            .get::<Table>("fixture_session")?
            .set("starting_saves", saves)?;
        globals.get::<Function>("init")?.call::<()>(2)?;
        let observe = globals.get::<Function>("observe")?;
        let scores = || -> Result<[i32; 2]> {
            let (_, _, _, a, b): (i32, i32, i32, i32, i32) = observe.call(())?;
            Ok([a, b])
        };
        assert_eq!(scores()?, initial);
        let update = globals.get::<Function>("update")?;
        for held in [1, 1, 0, 1] {
            update.call::<()>(held)?;
        }
        assert_eq!(scores()?, final_scores);
    }
    Ok(())
}

#[test]
fn unsupported_rows_match_matrix_columns() {
    for status in ["unsupported_at_init", "unsupported_at_update"] {
        let row = unsupported_row(60, 1, "sparse", status);
        let cells: Vec<_> = row.split(',').collect();
        assert_eq!(cells.len(), 17);
        assert_eq!(
            (cells[0], cells[1], cells[2], cells[3], cells[4]),
            ("60", "1", "sparse", status, "0")
        );
        assert!(cells[5..].iter().all(|cell| cell.is_empty()));
    }
}

#[test]
fn confirmed_refusals_are_distinct_from_other_failures() {
    let capacity = 1 << 20;
    let refuses = r#"
function init(seed)
    buffer.create(2097152)
end
function update(move) end
function observe() return 0,0,0,0,0,0,0,0 end
function probe() return 0 end
"#;
    assert!(start(capacity, refuses).unwrap().is_none());

    let update = r#"
function init(seed) end
function update(move)
    buffer.create(4194304)
end
"#;
    let mut refused = start(2 << 20, update).unwrap().expect("init fits");
    assert!(is_arena_refusal(&*refused.step(0).unwrap_err()));

    let fault = r#"
function init(seed) end
function update(move)
    error('boom')
end
"#;
    let mut failed = start(2 << 20, fault).unwrap().expect("init fits");
    assert!(!is_arena_refusal(&*failed.step(0).unwrap_err()));

    let broken = "function init(seed) end\nfunction";
    assert!(start(2 << 20, broken).is_err());

    let plain = std::io::Error::from(std::io::ErrorKind::OutOfMemory);
    assert!(!is_arena_refusal(&plain));
}

#[test]
fn observer_refusal_propagates_in_cell() {
    let src = source(2 << 20, false).replace(
        "function observe()",
        "function observe()\n    buffer.create(4194304)",
    );
    let error = cell(2, 60, false, &src, 1, false).unwrap_err();
    assert!(is_arena_refusal(&*error), "{error}");
}

#[test]
fn unsupported_workload_then_valid_cell() -> Result<()> {
    let (mib, heavy) = (1, true);
    cell(mib, 60, heavy, &source(mib << 20, heavy), 1, false)?;
    let (mib, heavy) = (2, false);
    cell(mib, 60, heavy, &source(mib << 20, heavy), 1, false)
}

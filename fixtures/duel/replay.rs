use super::*;

// Each tick is [slot 1 movement, slot 2 movement]. Only slot 1's contest input changes.
const BOTH_ARRIVE: [[i8; 2]; 4] = [[1, -1], [1, -1], [0, 0], [1, -1]];
const FIRST_WAITS: [[i8; 2]; 4] = [[1, -1], [0, -1], [0, 0], [1, -1]];

pub const SEED: u16 = 2;
const CART: &str = include_str!("duel.luau");
type Observation = [i32; 5]; // pickup, x1, x2, score1, score2

fn replay(source: &str, seed: u16, inputs: &[[i8; 2]]) -> Result<Vec<Observation>> {
    let game = start(source, seed)?;
    let state: Table = game.fixture.raw_get("duel")?;
    let observe = || observe(&state);
    let mut trace = vec![observe()?];
    for &moves in inputs {
        game.tick(moves)?;
        trace.push(observe()?);
    }
    Ok(trace)
}

fn observe(state: &Table) -> Result<Observation> {
    let x: Table = state.raw_get("x")?;
    let score: Table = state.raw_get("score")?;
    Ok([
        observed_i32(state.raw_get("pickup")?)?,
        observed_i32(x.raw_get(1)?)?,
        observed_i32(x.raw_get(2)?)?,
        observed_i32(score.raw_get(1)?)?,
        observed_i32(score.raw_get(2)?)?,
    ])
}

pub fn trace(recording: &str, seed: u16) -> Result<()> {
    let inputs = match recording {
        "both" => BOTH_ARRIVE,
        "wait" => FIRST_WAITS,
        _ => return Err(Error::runtime("expected recording both or wait")),
    };
    let states = replay(CART, seed, &inputs)?;
    print!("seed {seed} inputs ");
    for [a, b] in inputs {
        print!("{:02x}", ((a as u8) << 4) | (b as u8 & 15));
    }
    println!();
    for (tick, state) in states[1..].iter().enumerate() {
        print!("{tick} ");
        for byte in state.iter().flat_map(|n| n.to_le_bytes()) {
            print!("{byte:02x}");
        }
        println!();
    }
    Ok(())
}

#[test]
fn paced_duel_matches_straight_replay() -> Result<()> {
    use ax_bench::scheduler::FixedClock;
    use std::time::Duration;

    for inputs in [BOTH_ARRIVE, FIRST_WAITS] {
        let game = start(CART, SEED)?;
        let state: Table = game.fixture.raw_get("duel")?;
        let mut trace = vec![observe(&state)?];
        let mut clock = FixedClock::default();
        for (ms, expected) in [(8, 0), (9, 1), (34, 2), (34, 1)] {
            let ran = clock.try_run_due(Duration::from_millis(ms), 2, |tick| {
                game.tick(inputs[tick as usize])?;
                trace.push(observe(&state)?);
                Ok::<_, Error>(true)
            })?;
            assert_eq!(ran, expected);
        }
        assert_eq!(trace, replay(CART, SEED, &inputs)?);
    }
    Ok(())
}

#[test]
fn uncapped_headless_pacing_smoke() -> Result<()> {
    use ax_bench::scheduler::FixedClock;
    use std::time::{Duration, Instant};

    let game = start(CART, SEED)?;
    let state: Table = game.fixture.raw_get("duel")?;
    let mut trace = vec![observe(&state)?];
    let mut clock = FixedClock::default();
    let (mut frames, mut catch_up) = (0, 0);
    let mut max_burst = Duration::ZERO;
    let origin = Instant::now();
    while trace.len() <= BOTH_ARRIVE.len() {
        let frame = Instant::now();
        let elapsed = frame.duration_since(origin);
        let ran = clock.try_run_due(elapsed, 2, |tick| {
            let Some(&moves) = BOTH_ARRIVE.get(tick as usize) else {
                return Ok::<_, Error>(false);
            };
            game.tick(moves)?;
            trace.push(observe(&state)?);
            Ok(true)
        })?;
        frames += 1;
        catch_up += (ran > 1) as usize;
        if ran > 0 {
            max_burst = max_burst.max(frame.elapsed());
        } else if elapsed >= Duration::from_secs(5) {
            return Err(Error::runtime("headless pacing stopped advancing"));
        }
    }
    eprintln!(
        "headless: {} ticks, {frames} dispatches, {catch_up} catch-up dispatches, max burst {max_burst:?}",
        trace.len() - 1
    );
    assert_eq!(trace, replay(CART, SEED, &BOTH_ARRIVE)?);
    Ok(())
}

#[test]
fn paced_duel_corrects_late_input_without_rewinding_clock() -> Result<()> {
    use ax_bench::scheduler::FixedClock;
    use std::time::Duration;

    let expected = replay(CART, SEED, &FIRST_WAITS)?;
    let game = start(CART, SEED)?;
    let state: Table = game.fixture.raw_get("duel")?;
    let mut trace = vec![observe(&state)?];
    let mut clock = FixedClock::default();
    let ran = clock.try_run_due(Duration::from_millis(25), 3, |tick| {
        game.tick(BOTH_ARRIVE[tick as usize])?;
        trace.push(observe(&state)?);
        Ok::<_, Error>(true)
    })?;
    assert_eq!(ran, 3);
    assert_ne!(trace[2], expected[2]);

    // The duel uses RNG only at init; these five fields are its mutable game state.
    let [pickup, x1, x2, score1, score2] = trace[1];
    game.vm.run(|lua| {
        state.raw_set("pickup", pickup)?;
        state.raw_set("x", lua.create_sequence_from([x1, x2])?)?;
        state.raw_set("score", lua.create_sequence_from([score1, score2])?)
    })?;
    trace.truncate(2);
    for &moves in &FIRST_WAITS[1..3] {
        game.tick(moves)?;
        trace.push(observe(&state)?);
    }

    let ran = clock.try_run_due(Duration::from_millis(34), 3, |tick| {
        assert_eq!(tick, 3);
        game.tick(FIRST_WAITS[tick as usize])?;
        trace.push(observe(&state)?);
        Ok::<_, Error>(true)
    })?;
    assert_eq!(ran, 1);
    assert_eq!(trace, expected);
    Ok(())
}

#[test]
fn pickup_duel() -> Result<()> {
    for (inputs, contact, score) in [
        (BOTH_ARRIVE, [0, 0], [1, 0]),
        (FIRST_WAITS, [-1, 0], [0, 1]),
    ] {
        let trace = replay(CART, SEED, &inputs)?;
        let [a, b] = score;
        assert_eq!(
            trace,
            [
                [0, -2, 2, 0, 0],
                [0, -1, 1, 0, 0],
                [0, contact[0], contact[1], a, b],
                [0, -2, 2, a, b],
                [0, -1, 1, a, b]
            ]
        );
        assert_eq!(replay(CART, SEED, &inputs)?, trace);
        let reordered = CART.replace(
            "local duel = {}",
            "local duel = {score = false, x = false, pickup = false}",
        );
        assert_eq!(replay(&reordered, SEED, &inputs)?, trace);
        assert_eq!(replay(CART, 1, &inputs)?[0], [1, -1, 3, 0, 0]);
    }
    Ok(())
}

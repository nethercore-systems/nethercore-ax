use super::*;
use ax_bench::input::{Action, ActionKind, ActionSample, ActionSchema};
#[cfg(test)]
use ax_bench::input::{ActionSampler, Button, DigitalEvent, Source, TimedDigitalEvent};

// Each tick is [slot 1 movement, slot 2 movement]. Only slot 1's contest input changes.
#[cfg(test)]
const BOTH_ARRIVE: [[i8; 2]; 4] = [[1, -1], [1, -1], [0, 0], [1, -1]];
#[cfg(test)]
const FIRST_WAITS: [[i8; 2]; 4] = [[1, -1], [0, -1], [0, 0], [1, -1]];

pub const SEED: u16 = 2;
const CART: &str = include_str!("duel.luau");
type Observation = [i32; 5]; // pickup, x1, x2, score1, score2
const LOADOUT: Option<(u32, &[u8])> = Some((1, b"loadout"));

#[cfg(test)]
fn replay(source: &str, seed: u16, inputs: &[[i8; 2]]) -> Result<Vec<Observation>> {
    replay_with_saves(source, seed, inputs, &[None; 2])
}

fn replay_with_saves(
    source: &str,
    seed: u16,
    inputs: &[[i8; 2]],
    saves: &duel_surface::StartingSaves<'_>,
) -> Result<Vec<Observation>> {
    let game = start_with_saves(source, seed, saves, saves)?;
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

struct DuelView {
    vm: HostVm,
    draw: Function,
    fixture: Table,
}

impl DuelView {
    fn new(source: &str, seed: u16) -> Result<Self> {
        let vm = HostVm::fixture(Profile::Game, false)?;
        let (draw, fixture) = vm.run(|lua| {
            let (cart, fixture) = duel_surface::load(lua, source, seed, &[None; 2])?;
            Ok((cart.raw_get::<Function>("draw")?, fixture))
        })?;
        Ok(Self { vm, draw, fixture })
    }

    fn frame(&self, [_, x1, x2, ..]: Observation, slot: usize) -> Result<()> {
        self.vm.run(|lua| {
            let x = lua.create_sequence_from([x1, x2])?;
            x.set_readonly(true);
            let view = lua.create_table()?;
            view.raw_set("x", x)?;
            view.raw_set("slot", slot)?;
            view.set_readonly(true);
            self.fixture.raw_set("view", view)?;
            self.draw.call(())
        })
    }
}

type RecordedTick = [[u8; ActionSample::BYTE_LEN]; 2];

fn duel_schema() -> ActionSchema {
    ActionSchema::new(&[Action {
        name: "move",
        kind: ActionKind::Button,
    }])
    .unwrap()
}

const fn button_record(held: u8, pressed: u8, released: u8) -> [u8; ActionSample::BYTE_LEN] {
    let mut bytes = [0; ActionSample::BYTE_LEN];
    bytes[0] = held;
    bytes[8] = pressed;
    bytes[16] = released;
    bytes
}

const PRESS: [u8; ActionSample::BYTE_LEN] = button_record(1, 1, 0);
const HOLD: [u8; ActionSample::BYTE_LEN] = button_record(1, 0, 0);
const RELEASE: [u8; ActionSample::BYTE_LEN] = button_record(0, 0, 1);
const IDLE: [u8; ActionSample::BYTE_LEN] = button_record(0, 0, 0);
const BOTH_RECORDING: [RecordedTick; 4] = [[PRESS; 2], [HOLD; 2], [RELEASE; 2], [PRESS; 2]];
const WAIT_RECORDING: [RecordedTick; 4] =
    [[PRESS; 2], [RELEASE, HOLD], [IDLE, RELEASE], [PRESS; 2]];
const RECORDING_SCHEMA: [Action<'static>; 1] = [Action {
    name: "move",
    kind: ActionKind::Button,
}];

#[cfg(test)]
fn record_inputs(wait: bool) -> Result<(ActionSchema, [RecordedTick; 4])> {
    let schema = duel_schema();
    let mut recorded = [[[0; ActionSample::BYTE_LEN]; 2]; 4];
    // Synthetic physical-key logs; device IDs never enter the recording.
    for slot in 0..2 {
        let key = Button {
            device: slot as u16,
            control: 0,
        };
        let release = if wait && slot == 0 {
            8_333_334
        } else {
            16_666_667
        };
        let events =
            [(0, true), (release, false), (25_000_000, true)].map(|(ns, down)| TimedDigitalEvent {
                ns,
                event: DigitalEvent::Button(key, down),
            });
        let mut sampler =
            ActionSampler::new(120, schema.clone(), None, &[("move", Source::Button(key))])
                .map_err(|e| Error::runtime(format!("duel bindings: {e:?}")))?;
        let mut pending = events.as_slice();
        for tick in &mut recorded {
            tick[slot] = sampler
                .sample(&mut pending)
                .map_err(|e| Error::runtime(format!("duel input log: {e:?}")))?
                .to_le_bytes();
        }
    }
    Ok((schema, recorded))
}

fn replay_inputs(wait: bool) -> Result<[[i8; 2]; 4]> {
    let recorded_schema = ActionSchema::new(&RECORDING_SCHEMA).unwrap();
    let recorded = if wait {
        &WAIT_RECORDING
    } else {
        &BOTH_RECORDING
    };
    decode_inputs(&recorded_schema, recorded)
}

fn decode_inputs(
    recorded_schema: &ActionSchema,
    recorded: &[RecordedTick; 4],
) -> Result<[[i8; 2]; 4]> {
    let expected_schema = duel_schema();
    let mut moves = [[0; 2]; 4];
    for (tick, bytes) in moves.iter_mut().zip(recorded) {
        let samples = expected_schema
            .decode_tick(recorded_schema, 2, bytes)
            .map_err(|e| Error::runtime(format!("duel replay: {e}")))?;
        let held = |slot: usize| i8::from(samples[slot].buttons.held & 1 != 0);
        *tick = [held(0), -held(1)];
    }
    Ok(moves)
}

#[test]
fn duel_replay_refuses_undeclared_actions() -> Result<()> {
    let schema = ActionSchema::new(&RECORDING_SCHEMA).unwrap();
    let mut recorded = BOTH_RECORDING;
    recorded[2][1][0] |= 2;
    let error = decode_inputs(&schema, &recorded).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("nonzero input for an undeclared action")
    );
    Ok(())
}

pub fn trace(mode: &str, recording: &str, seed: u16) -> Result<()> {
    let (wait, saves) = match recording {
        "both" => (false, [None; 2]),
        "wait" => (true, [None; 2]),
        "loadout" => (false, [LOADOUT, None]),
        _ => return Err(Error::runtime("expected recording both, wait or loadout")),
    };
    let inputs = replay_inputs(wait)?;
    let states = match mode {
        "trace" => replay_with_saves(CART, seed, &inputs, &saves)?,
        "trace-paced" => replay_paced(seed, &inputs, &saves, None)?,
        "trace-paced-draw" => {
            replay_paced(seed, &inputs, &saves, Some(&DuelView::new(CART, seed)?))?
        }
        _ => return Err(Error::runtime("unknown trace mode")),
    };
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

    const DRAW_SLOT: usize = 2;

    for inputs in [BOTH_ARRIVE, FIRST_WAITS] {
        let expected = replay(CART, SEED, &inputs)?;
        let game = start(CART, SEED)?;
        let view = DuelView::new(CART, SEED)?;
        let state: Table = game.fixture.raw_get("duel")?;
        let mut trace = vec![observe(&state)?];
        let mut ticks = Vec::new();
        let mut draws = Vec::new();
        let mut clock = FixedClock::default();
        // The late redraw has three ticks due. Drain the remaining tick on a
        // separate dispatch at the same elapsed time without drawing again.
        for (ms, expected_ticks, redraw) in
            [(8, 0, false), (9, 1, true), (34, 2, true), (34, 1, false)]
        {
            let ran = clock.try_run_due(Duration::from_millis(ms), 2, |tick| {
                game.tick(inputs[tick as usize])?;
                ticks.push(tick);
                trace.push(observe(&state)?);
                Ok::<_, Error>(true)
            })?;
            assert_eq!(ran, expected_ticks);
            if redraw {
                view.fixture.raw_set("marker", Value::Nil)?;
                view.frame(trace[trace.len() - 1], DRAW_SLOT)?;
                draws.push(view.fixture.raw_get::<i32>("marker")?);
            }
        }
        assert_eq!(ticks, [0, 1, 2, 3]);
        assert_eq!(trace, expected);
        // Slot 2's position differs from the preceding tick at each redraw.
        assert_ne!(expected[1][DRAW_SLOT], expected[0][DRAW_SLOT]);
        assert_ne!(expected[3][DRAW_SLOT], expected[2][DRAW_SLOT]);
        assert_eq!(draws, [expected[1][DRAW_SLOT], expected[3][DRAW_SLOT]]);
    }
    Ok(())
}

fn replay_paced(
    seed: u16,
    inputs: &[[i8; 2]],
    saves: &duel_surface::StartingSaves<'_>,
    view: Option<&DuelView>,
) -> Result<Vec<Observation>> {
    use ax_bench::scheduler::FixedClock;
    use std::time::{Duration, Instant};

    let game = start_with_saves(CART, seed, saves, saves)?;
    let state: Table = game.fixture.raw_get("duel")?;
    let mut trace = vec![observe(&state)?];
    let mut clock = FixedClock::default();
    let (mut frames, mut catch_up) = (0, 0);
    let mut max_burst = Duration::ZERO;
    let origin = Instant::now();
    while trace.len() <= inputs.len() {
        let frame = Instant::now();
        let elapsed = frame.duration_since(origin);
        let ran = clock.try_run_due(elapsed, 2, |tick| {
            let Some(&moves) = inputs.get(tick as usize) else {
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
            return Err(Error::runtime("pacing stopped advancing"));
        }
        if let Some(view) = view {
            view.frame(trace[trace.len() - 1], 1)?;
        }
    }
    eprintln!(
        "paced: {} ticks, {frames} dispatches, {catch_up} catch-up dispatches, max burst {max_burst:?}",
        trace.len() - 1
    );
    Ok(trace)
}

#[test]
fn uncapped_headless_pacing_smoke() -> Result<()> {
    for inputs in [BOTH_ARRIVE, FIRST_WAITS] {
        let expected = replay(CART, SEED, &inputs)?;
        assert_eq!(replay_paced(SEED, &inputs, &[None; 2], None)?, expected);
        let view = DuelView::new(CART, SEED)?;
        assert_eq!(
            replay_paced(SEED, &inputs, &[None; 2], Some(&view))?,
            expected
        );
        assert_eq!(view.fixture.raw_get::<i32>("marker")?, expected[4][1]);
    }
    Ok(())
}

#[test]
fn paced_duel_corrects_late_input_without_rewinding_clock() -> Result<()> {
    paced_duel_correction(CART, |_| Ok(()))
}

#[cfg(test)]
fn paced_duel_correction(
    source: &str,
    mut present: impl FnMut(Observation) -> Result<()>,
) -> Result<()> {
    use ax_bench::scheduler::FixedClock;
    use std::time::Duration;

    let expected = replay(CART, SEED, &FIRST_WAITS)?;
    let game = start(source, SEED)?;
    let state: Table = game.fixture.raw_get("duel")?;
    let mut trace = vec![observe(&state)?];
    present(trace[0])?;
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

    // Do not draw inside the replay loop. Present only at the restored frontier.
    present(observe(&state)?)?;
    assert!(game.fixture.raw_get::<Value>("view")?.is_nil());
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
fn isolated_duel_draw_records_local_views_without_changing_ticks() -> Result<()> {
    let source = CART
        .replace("local duel = {}", "local duel = {}\nlocal retained")
        .replace(
            "update = function()",
            "update = function()\n        assert(retained == nil)",
        )
        .replace(
            "local sample = fixture.view",
            "local sample = fixture.view
                if fixture.try_write then sample.x[1] = 99 end
                fixture.previous_slot = if retained then retained.slot else nil
                retained = sample",
        );
    let view = DuelView::new(&source, SEED)?;
    let fixture = &view.fixture;
    let expected = replay(CART, SEED, &FIRST_WAITS)?;
    let mut previous_slot = None;
    for slots in [&[][..], &[1][..], &[1, 2][..], &[2, 1][..]] {
        let mut present = |sample: Observation| -> Result<()> {
            for &slot in slots {
                fixture.raw_set("try_write", true)?;
                let error = view.frame(sample, slot).unwrap_err();
                assert!(error.to_string().contains("readonly"), "{error}");
                fixture.raw_set("try_write", false)?;
                fixture.raw_set("marker", Value::Nil)?;
                view.frame(sample, slot)?;
                assert_eq!(fixture.raw_get::<i32>("marker")?, sample[slot]);
                assert_eq!(
                    fixture.raw_get::<Option<usize>>("previous_slot")?,
                    previous_slot
                );
                previous_slot = Some(slot);
            }
            Ok(())
        };
        let game = start(&source, SEED)?;
        let state: Table = game.fixture.raw_get("duel")?;
        assert_eq!(observe(&state)?, expected[0]);
        for (moves, after) in FIRST_WAITS.into_iter().zip(&expected[1..]) {
            let sample = observe(&state)?;
            assert_ne!(sample[1], sample[2]);
            present(sample)?;
            assert!(game.fixture.raw_get::<Value>("view")?.is_nil());
            game.tick(moves)?;
            assert_eq!(observe(&state)?, *after);
        }
        paced_duel_correction(&source, present)?;
    }
    Ok(())
}

#[test]
fn draw_rng_does_not_advance_gameplay_rng() -> Result<()> {
    let source = "local next_sample = random_u16
        return {
            init = function() end,
            update = function() fixture.sample = next_sample() end,
            draw = function() return next_sample() end,
        }";
    let headless = start(source, SEED)?;
    let mut expected = [0_u16; 4];
    for sample in &mut expected {
        headless.tick(0)?;
        *sample = headless.fixture.raw_get("sample")?;
    }
    assert_ne!(expected[0], expected[1]);

    let game = start(source, SEED)?;
    let render = HostVm::fixture(Profile::Game, false)?;
    let draw = render.run(|lua| {
        let (cart, _) = duel_surface::load(lua, source, SEED, &[None; 2])?;
        cart.raw_get::<Function>("draw")
    })?;
    let mut draws = 0;
    for (sample, count) in expected.into_iter().zip([0, 1, 3, 0]) {
        for _ in 0..count {
            assert_eq!(render.run(|_| draw.call::<u16>(()))?, expected[draws]);
            draws += 1;
        }
        game.tick(0)?;
        assert_eq!(game.fixture.raw_get::<u16>("sample")?, sample);
    }
    assert_eq!(draws, expected.len());
    Ok(())
}

#[test]
fn pickup_duel_replays_starting_saves_in_slot_order() -> Result<()> {
    for (saves, initial, final_scores) in [
        ([LOADOUT, None], [2, 0], [3, 0]),
        ([None, LOADOUT], [0, 2], [1, 2]),
    ] {
        let states = replay_with_saves(CART, SEED, &BOTH_ARRIVE, &saves)?;
        assert_eq!(states[0][3..], initial);
        assert_eq!(states[4][3..], final_scores);
    }
    Ok(())
}

#[test]
fn pickup_duel() -> Result<()> {
    for (wait, golden, contact, score) in [
        (false, BOTH_ARRIVE, [0, 0], [1, 0]),
        (true, FIRST_WAITS, [-1, 0], [0, 1]),
    ] {
        let (schema, captured) = record_inputs(wait)?;
        assert_eq!(schema, ActionSchema::new(&RECORDING_SCHEMA).unwrap());
        assert_eq!(captured, if wait { WAIT_RECORDING } else { BOTH_RECORDING });
        let inputs = replay_inputs(wait)?;
        assert_eq!(inputs, golden);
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

use super::*;
use ax_core::input::{Action, ActionKind, ActionSample, ActionSchema};
#[cfg(test)]
use ax_core::input::{ActionSampler, Button, DigitalEvent, Source, TimedDigitalEvent};
use ax_core::scheduler::FixedClock;
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};

// Each tick is [slot 1 movement, slot 2 movement]. Only slot 1's contest input changes.
#[cfg(test)]
const BOTH_ARRIVE: [[i8; 2]; 4] = [[1, -1], [1, -1], [0, 0], [1, -1]];
#[cfg(test)]
const FIRST_WAITS: [[i8; 2]; 4] = [[1, -1], [0, -1], [0, 0], [1, -1]];

#[cfg(test)]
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
    let mut trace = vec![observe(&state)?];
    for &moves in inputs {
        record_tick(&game, &state, &mut trace, moves)?;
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
    draws: std::cell::Cell<usize>,
}

impl DuelView {
    fn new(source: &str, seed: u16, saves: &duel_surface::StartingSaves<'_>) -> Result<Self> {
        let vm = HostVm::fixture(Profile::Game, false)?;
        let (draw, fixture) = vm.run(|lua| {
            // Only the simulation VM receives authoritative host capabilities.
            let (cart, fixture) = duel_surface::load(lua, source, seed, saves, |_| Ok(()))?;
            Ok((cart.raw_get::<Function>("draw")?, fixture))
        })?;
        Ok(Self {
            vm,
            draw,
            fixture,
            draws: Default::default(),
        })
    }

    fn frame(&self, [pickup, x1, x2, score1, score2]: Observation, slot: usize) -> Result<()> {
        self.vm.run(|lua| {
            let x = lua.create_sequence_from([x1, x2])?;
            x.set_readonly(true);
            let score = lua.create_sequence_from([score1, score2])?;
            score.set_readonly(true);
            let view = lua.create_table()?;
            view.raw_set("pickup", pickup)?;
            view.raw_set("x", x)?;
            view.raw_set("score", score)?;
            view.raw_set("slot", slot)?;
            view.set_readonly(true);
            self.fixture.raw_set("view", view)?;
            self.draw.call::<()>(())
        })?;
        self.draws.set(self.draws.get() + 1);
        Ok(())
    }
}

struct PacedDuel {
    game: Game,
    state: Table,
    clock: FixedClock,
    trace: Vec<Observation>,
}

impl PacedDuel {
    fn new(game: Game) -> Result<Self> {
        let state = game.fixture.raw_get("duel")?;
        let trace = vec![observe(&state)?];
        Ok(Self {
            game,
            state,
            clock: FixedClock::default(),
            trace,
        })
    }

    fn advance(&mut self, elapsed: Duration, inputs: &[[i8; 2]]) -> Result<u16> {
        self.clock.try_run_due(elapsed, 2, |tick| {
            // The trace starts with the initial state. After replay replaces
            // its corrected suffix, this still checks the next forward index.
            assert_eq!(tick, self.trace.len() as u64 - 1, "scheduled tick index");
            let Some(&moves) = inputs.get(tick as usize) else {
                return Ok(false);
            };
            record_tick(&self.game, &self.state, &mut self.trace, moves)?;
            Ok(true)
        })
    }

    fn dispatch(
        &mut self,
        elapsed: Duration,
        inputs: &[[i8; 2]],
        slots: &[usize],
        mut draw: impl FnMut(Observation, usize) -> Result<()>,
    ) -> Result<(u16, Duration)> {
        let start = Instant::now();
        let ran = self.advance(elapsed, inputs)?;
        let burst = if ran > 0 {
            start.elapsed()
        } else {
            Duration::ZERO
        };
        let sample = self.sample();
        for &slot in slots {
            draw(sample, slot)?;
        }
        Ok((ran, burst))
    }

    // The duel uses RNG only at init; these five fields are its mutable game state.
    #[cfg(test)]
    fn correct(&mut self, tick: usize, inputs: &[[i8; 2]]) -> Result<Vec<usize>> {
        let frontier = self.trace.len() - 1;
        if tick >= frontier || frontier > inputs.len() {
            return Err(Error::runtime("invalid late input correction"));
        }
        let [pickup, x1, x2, score1, score2] = self.trace[tick];
        self.game.vm.run(|lua| {
            self.state.raw_set("pickup", pickup)?;
            self.state
                .raw_set("x", lua.create_sequence_from([x1, x2])?)?;
            self.state
                .raw_set("score", lua.create_sequence_from([score1, score2])?)
        })?;
        self.trace.truncate(tick + 1);
        let mut replayed = Vec::new();
        for &moves in &inputs[tick..frontier] {
            replayed.push(self.trace.len() - 1);
            record_tick(&self.game, &self.state, &mut self.trace, moves)?;
        }
        Ok(replayed)
    }

    fn sample(&self) -> Observation {
        *self.trace.last().unwrap()
    }
}

fn record_tick(
    game: &Game,
    state: &Table,
    trace: &mut Vec<Observation>,
    moves: [i8; 2],
) -> Result<()> {
    game.tick(moves)?;
    trace.push(observe(state)?);
    Ok(())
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
        "loadout-swapped" => (false, [None, LOADOUT]),
        _ => {
            return Err(Error::runtime(
                "expected recording both, wait, loadout or loadout-swapped",
            ));
        }
    };
    let inputs = replay_inputs(wait)?;
    let states = match mode {
        "trace" => replay_with_saves(CART, seed, &inputs, &saves)?,
        "trace-paced" => replay_paced(seed, &inputs, &saves, false)?,
        "trace-paced-draw" => replay_paced(seed, &inputs, &saves, true)?,
        _ => return Err(Error::runtime("unknown trace mode")),
    };
    print!("seed {seed} inputs ");
    for [a, b] in inputs {
        print!("{:02x}", ((a as u8) << 4) | (b as u8 & 15));
    }
    print!(" saves");
    for save in saves {
        if let Some((version, bytes)) = save {
            let id = Sha256::new()
                .chain_update(version.to_le_bytes())
                .chain_update(bytes);
            print!(" {:x}", id.finalize());
        } else {
            print!(" -");
        }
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
    const MARKER: &str = "fixture.marker = sample.x[sample.slot]";
    assert_eq!(CART.matches(MARKER).count(), 1);
    let no_op = CART.replace(MARKER, "");

    for inputs in [BOTH_ARRIVE, FIRST_WAITS] {
        // A six-second pause at 120 Hz owes 720 ticks. Leave input for the next
        // four ticks too, so exhausting the recording cannot hide an extra tick.
        let inputs = inputs.repeat(181);
        let expected = replay(CART, SEED, &inputs[..720])?;
        for (source, outputs) in [
            (
                CART,
                [
                    Some(expected[1][1]),
                    Some(expected[1][1]),
                    Some(expected[720][1]),
                    Some(expected[720][1]),
                    Some(expected[720][1]),
                ],
            ),
            (no_op.as_str(), [None; 5]),
        ] {
            let mut duel = PacedDuel::new(start(source, SEED)?)?;
            let view = DuelView::new(source, SEED, &[None; 2])?;
            let mut draws = Vec::new();
            let mut max_burst = Duration::ZERO;
            let mut catch_up = 0;
            // One tick ran at 9 ms: drain all 719 overdue ticks at one timestamp.
            let schedule = [(9, 1, false), (10, 0, true), (11, 0, true)]
                .into_iter()
                .chain(std::iter::repeat_n((6000, 2, false), 359))
                .chain([(6000, 1, true), (6001, 0, true), (6002, 0, true)]);
            let mut dispatches = 0;
            for (ms, expected_ticks, redraw) in schedule {
                dispatches += 1;
                view.fixture.raw_set("marker", Value::Nil)?;
                let slots: &[usize] = if redraw { &[1] } else { &[] };
                let (ran, burst) =
                    duel.dispatch(Duration::from_millis(ms), &inputs, slots, |sample, slot| {
                        view.frame(sample, slot)
                    })?;
                assert_eq!(ran, expected_ticks);
                catch_up += usize::from(ran > 1);
                max_burst = max_burst.max(burst);
                let marker = view.fixture.raw_get::<Option<i32>>("marker")?;
                if redraw {
                    draws.push(marker);
                } else {
                    assert_eq!(marker, None);
                }
            }
            assert_eq!(duel.trace, expected);
            assert_eq!(draws, outputs);
            assert_eq!(view.draws.get(), outputs.len());
            assert_eq!(catch_up, 359);
            eprintln!(
                "fake clock: {} ticks, {dispatches} dispatches, {} frames, catch-up dispatches={catch_up}, max update burst {max_burst:?}",
                duel.trace.len() - 1,
                draws.len()
            );
        }
        assert_ne!(expected[1][1], expected[0][1]);
        assert_ne!(expected[3][1], expected[2][1]);
    }
    Ok(())
}

fn replay_paced(
    seed: u16,
    inputs: &[[i8; 2]],
    saves: &duel_surface::StartingSaves<'_>,
    redraw: bool,
) -> Result<Vec<Observation>> {
    let game = start_with_saves(CART, seed, saves, saves)?;
    let mut duel = PacedDuel::new(game)?;
    let view = redraw
        .then(|| DuelView::new(CART, seed, saves))
        .transpose()?;
    let (mut dispatches, mut catch_up) = (0, 0);
    let slots: &[usize] = if redraw { &[1] } else { &[] };
    let mut max_burst = Duration::ZERO;
    let origin = Instant::now();
    let mut last_tick = origin;
    while duel.trace.len() <= inputs.len() {
        let (ran, burst) = duel.dispatch(origin.elapsed(), inputs, slots, |sample, slot| {
            view.as_ref()
                .expect("redraw has a view")
                .frame(sample, slot)
        })?;
        if ran > 0 {
            last_tick = Instant::now();
        } else if last_tick.elapsed() >= Duration::from_secs(5) {
            return Err(Error::runtime("paced trace timed out without progress"));
        }
        dispatches += 1;
        catch_up += (ran > 1) as usize;
        max_burst = max_burst.max(burst);
    }
    let frames = view.as_ref().map_or(0, |view| view.draws.get());
    if let Some(view) = &view {
        assert_eq!(view.fixture.raw_get::<i32>("marker")?, duel.sample()[1]);
    }
    eprintln!(
        "paced: {} ticks, {dispatches} dispatches, {frames} frames, catch-up dispatches={catch_up}, max update burst {max_burst:?}",
        duel.trace.len() - 1
    );
    Ok(duel.trace)
}

#[test]
fn uncapped_pacing_smoke() -> Result<()> {
    for inputs in [BOTH_ARRIVE, FIRST_WAITS] {
        let expected = replay(CART, SEED, &inputs)?;
        for redraw in [false, true] {
            assert_eq!(replay_paced(SEED, &inputs, &[None; 2], redraw)?, expected);
        }
    }
    Ok(())
}

#[test]
fn paced_duel_corrects_late_input_without_rewinding_clock() -> Result<()> {
    paced_duel_correction(CART, &[], |_, _| unreachable!("headless draw"))
}

#[cfg(test)]
fn paced_duel_correction(
    source: &str,
    slots: &[usize],
    mut draw: impl FnMut(Observation, usize) -> Result<()>,
) -> Result<()> {
    let expected = replay(CART, SEED, &FIRST_WAITS)?;
    let mut duel = PacedDuel::new(start(source, SEED)?)?;
    let before = Duration::from_millis(25);
    assert_eq!(
        duel.dispatch(Duration::ZERO, &BOTH_ARRIVE, slots, &mut draw)?
            .0,
        0
    );
    assert_eq!(duel.dispatch(before, &BOTH_ARRIVE, slots, &mut draw)?.0, 2);
    assert_eq!(duel.advance(before, &BOTH_ARRIVE)?, 1);
    assert_ne!(duel.trace[2], expected[2]);

    assert!(duel.correct(3, &FIRST_WAITS).is_err());
    assert_eq!(duel.correct(1, &FIRST_WAITS)?, [1, 2]);
    assert_eq!(duel.trace, expected[..4]);
    assert!(duel.game.fixture.raw_get::<Value>("view")?.is_nil());
    assert_eq!(duel.dispatch(before, &FIRST_WAITS, slots, &mut draw)?.0, 0);
    // With three post-update samples, advance must dispatch index 3.
    assert_eq!(
        duel.dispatch(Duration::from_millis(34), &FIRST_WAITS, slots, &mut draw)?
            .0,
        1
    );
    assert_eq!(duel.trace, expected);
    Ok(())
}

#[test]
fn isolated_duel_draw_records_local_views_without_changing_ticks() -> Result<()> {
    let source = [
        (
            "local duel = {}",
            "local duel = {}\nlocal retained\nlocal nested = { {0} }\nlocal alias = nested[1]",
        ),
        (
            "init = function()",
            "init = function()
                assert(retained == nil and fixture.view == nil and fixture.duel == nil)",
        ),
        (
            "update = function()",
            "update = function()
                assert(retained == nil and nested[1][1] == 0)
                assert(fixture.view == nil and fixture.presentation == nil)",
        ),
        (
            "draw = function()",
            "draw = function(...)\n        assert(select('#', ...) == 0)",
        ),
        (
            "local sample = fixture.view",
            "local sample = fixture.view
                local x = sample.x
                if fixture.try_write == 1 then x[1] = 99 end
                if fixture.try_write == 2 then sample.score[1] = 99 end
                fixture.previous_slot = if retained then retained.slot else nil
                retained = sample
                alias[1] += 1
                fixture.draw_count = alias[1]
                fixture.presentation = {
                    camera = x[sample.slot], hud = sample.score[sample.slot], pickup = sample.pickup,
                    clip = sample.slot * 10, projection = 60 + sample.slot,
                }",
        ),
    ]
    .iter()
    .fold(CART.to_owned(), |source, &(anchor, probe)| {
        assert_eq!(
            source.matches(anchor).count(),
            1,
            "fixture anchor: {anchor}"
        );
        source.replacen(anchor, probe, 1)
    });
    let expected = replay(CART, SEED, &FIRST_WAITS)?;
    for slots in [&[][..], &[1][..], &[2][..], &[1, 2][..], &[2, 1][..]] {
        let view = DuelView::new(&source, SEED, &[None; 2])?;
        let fixture = &view.fixture;
        let mut previous_slot = None;
        let mut draws = Vec::new();
        let mut draw = |sample: Observation, slot: usize| -> Result<()> {
            for field in [1, 2] {
                fixture.raw_set("try_write", field)?;
                let error = view.frame(sample, slot).unwrap_err();
                assert!(error.to_string().contains("readonly"), "{error}");
            }
            fixture.raw_set("try_write", Value::Nil)?;
            fixture.raw_set("marker", Value::Nil)?;
            view.frame(sample, slot)?;
            assert_eq!(fixture.raw_get::<i32>("marker")?, sample[slot]);
            draws.push((sample, slot));
            assert_eq!(fixture.raw_get::<usize>("draw_count")?, draws.len());
            let record: Table = fixture.raw_get("presentation")?;
            assert_eq!(record.raw_get::<i32>("camera")?, sample[slot]);
            assert_eq!(record.raw_get::<i32>("hud")?, sample[slot + 2]);
            assert_eq!(record.raw_get::<i32>("pickup")?, sample[0]);
            assert_eq!(record.raw_get::<usize>("clip")?, slot * 10);
            assert_eq!(record.raw_get::<usize>("projection")?, 60 + slot);
            assert_eq!(
                fixture.raw_get::<Option<usize>>("previous_slot")?,
                previous_slot
            );
            previous_slot = Some(slot);
            Ok(())
        };
        let game = start(&source, SEED)?;
        let state: Table = game.fixture.raw_get("duel")?;
        assert_eq!(observe(&state)?, expected[0]);
        for (moves, after) in FIRST_WAITS.into_iter().zip(&expected[1..]) {
            let sample = observe(&state)?;
            assert_ne!(sample[1], sample[2]);
            for &slot in slots {
                draw(sample, slot)?;
            }
            assert!(game.fixture.raw_get::<Value>("view")?.is_nil());
            game.tick(moves)?;
            assert_eq!(observe(&state)?, *after);
        }
        paced_duel_correction(&source, slots, draw)?;
        let predicted = replay(CART, SEED, &BOTH_ARRIVE)?;
        assert_eq!(
            draws[4 * slots.len()..],
            [expected[0], predicted[2], expected[3], expected[4]]
                .into_iter()
                .flat_map(|sample| slots.iter().map(move |&slot| (sample, slot)))
                .collect::<Vec<_>>()
        );
    }
    Ok(())
}

#[test]
fn draw_rng_does_not_advance_gameplay_rng() -> Result<()> {
    let source = "local next_sample = random_u16
        return {
            init = function() end,
            update = function() fixture.sample = next_sample() end,
            draw = function() fixture.sample = next_sample() end,
        }";
    let headless = start(source, SEED)?;
    let mut expected = [0_u16; 4];
    for sample in &mut expected {
        headless.tick(0)?;
        *sample = headless.fixture.raw_get("sample")?;
    }
    assert_ne!(expected[0], expected[1]);

    let game = start(source, SEED)?;
    let view = DuelView::new(source, SEED, &[None; 2])?;
    let mut draws = 0;
    for (sample, count) in expected.into_iter().zip([0, 1, 3, 0]) {
        for _ in 0..count {
            view.frame([0; 5], 1)?;
            assert_eq!(view.fixture.raw_get::<u16>("sample")?, expected[draws]);
            draws += 1;
        }
        game.tick(0)?;
        assert_eq!(game.fixture.raw_get::<u16>("sample")?, sample);
    }
    assert_eq!(draws, expected.len());
    Ok(())
}

#[test]
fn draw_cannot_call_authoritative_host_setter() -> Result<()> {
    use std::{cell::Cell, rc::Rc};

    // The test capability writes a Rust-owned register and returns its old value.
    // A write from draw would also change the next observed gameplay tick.
    fn start_probe(source: &str, register: &Rc<Cell<i32>>) -> Result<Game> {
        start_game(source, SEED, &[None; 2], &[None; 2], |lua, env| {
            let register = Rc::clone(register);
            env.set(
                "set_register",
                lua.create_function(move |_, value: i32| Ok(register.replace(value)))?,
            )
        })
    }

    let source = "local set = set_register
        return {
            init = function() fixture.last = 0 end,
            update = function() fixture.last = set(fixture.input) end,
            draw = function() set(99) end,
        }";
    let expected = Rc::new(Cell::new(0));
    let actual = Rc::new(Cell::new(0));
    let headless = start_probe(source, &expected)?;
    let game = start_probe(source, &actual)?;
    let view = DuelView::new(source, SEED, &[None; 2])?;
    let mut last = 0;
    for (input, frames) in [(3, 0), (5, 1), (7, 3)] {
        for _ in 0..frames {
            let error = view.frame([0; 5], 2).unwrap_err();
            assert!(
                error.to_string().contains("attempt to call a nil value"),
                "{error}"
            );
            assert_eq!(actual.get(), last);
        }
        headless.tick(input)?;
        game.tick(input)?;
        assert_eq!(headless.fixture.raw_get::<i32>("last")?, last);
        assert_eq!(game.fixture.raw_get::<i32>("last")?, last);
        assert_eq!(actual.get(), input);
        assert_eq!(actual.get(), expected.get());
        last = input;
    }
    Ok(())
}

#[test]
fn presentation_loads_with_the_agreed_context_and_skips_init() -> Result<()> {
    const CAPTURE: &str = "local match = fixture_session";
    assert_eq!(CART.matches(CAPTURE).count(), 1);
    let source = CART.replace(
        CAPTURE,
        "local match = fixture_session
         assert(match.mode == 'pickup-duel' and match.seed == 2)
         assert(match.slots[1] == 1 and match.slots[2] == 2)
         assert(match.starting_saves[1] == 'loadout' and match.starting_saves[2] == nil)",
    );
    let saves = [LOADOUT, None];
    let game = start_with_saves(&source, SEED, &saves, &saves)?;
    let duel = PacedDuel::new(game)?;
    let view = DuelView::new(&source, SEED, &saves)?;
    view.frame(duel.sample(), 1)?;
    assert_eq!(duel.sample()[3], 2);
    assert_eq!(view.fixture.raw_get::<i32>("marker")?, duel.sample()[1]);
    assert!(view.fixture.raw_get::<Value>("duel")?.is_nil());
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

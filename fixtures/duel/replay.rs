use super::*;

// Each tick is [slot 1 movement, slot 2 movement]. Only slot 1's contest input changes.
#[cfg(test)]
const BOTH_ARRIVE: [[i8; 2]; 4] = [[1, -1], [1, -1], [0, 0], [1, -1]];
#[cfg(test)]
const FIRST_WAITS: [[i8; 2]; 4] = [[1, -1], [0, -1], [0, 0], [1, -1]];

pub const SEED: u16 = 2;
const CART: &str = include_str!("duel.luau");
type Observation = [i32; 5]; // pickup, x1, x2, score1, score2

fn replay(source: &str, seed: u16, inputs: &[[i8; 2]]) -> Result<Vec<Observation>> {
    let game = start(source, seed)?;
    let state: Table = game.fixture.raw_get("duel")?;
    let observe = || -> Result<Observation> {
        let x: Table = state.raw_get("x")?;
        let score: Table = state.raw_get("score")?;
        Ok([
            observed_i32(state.raw_get("pickup")?)?,
            observed_i32(x.raw_get(1)?)?,
            observed_i32(x.raw_get(2)?)?,
            observed_i32(score.raw_get(1)?)?,
            observed_i32(score.raw_get(2)?)?,
        ])
    };
    let mut trace = vec![observe()?];
    for &moves in inputs {
        game.tick(moves)?;
        trace.push(observe()?);
    }
    Ok(trace)
}

fn replay_inputs(wait: bool) -> Result<[[i8; 2]; 4]> {
    use ax_bench::input::{
        Button, ButtonAction, DigitalEvent, DigitalSampler, TickSample, TimedDigitalEvent,
    };
    let mut recorded = [[[0; 44]; 2]; 4];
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
        let actions = [ButtonAction {
            name: "move",
            defaults: &[key],
        }];
        let mut sampler = DigitalSampler::from_button_actions(120, &actions)
            .map_err(|e| Error::runtime(format!("duel bindings: {e:?}")))?;
        let mut pending = events.as_slice();
        for tick in &mut recorded {
            tick[slot] = sampler
                .sample_tick(&mut pending)
                .map_err(|e| Error::runtime(format!("duel input log: {e:?}")))?
                .to_le_bytes();
        }
    }
    Ok(recorded.map(|[a, b]| {
        let held = |sample| i8::from(TickSample::from_le_bytes(sample).buttons.held & 1 != 0);
        [held(a), -held(b)]
    }))
}

pub fn trace(recording: &str, seed: u16) -> Result<()> {
    let inputs = match recording {
        "both" => replay_inputs(false)?,
        "wait" => replay_inputs(true)?,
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
fn pickup_duel() -> Result<()> {
    for (wait, golden, contact, score) in [
        (false, BOTH_ARRIVE, [0, 0], [1, 0]),
        (true, FIRST_WAITS, [-1, 0], [0, 1]),
    ] {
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

use super::*;

// Each tick is [slot 1 movement, slot 2 movement]. Only slot 1's contest input changes.
const BOTH_ARRIVE: [[i8; 2]; 4] = [[1, -1], [1, -1], [0, 0], [1, -1]];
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
    recorded_saves: &duel_surface::StartingSaves<'_>,
) -> Result<Vec<Observation>> {
    // A replay has one recorded roster and no live peer or local store.
    let game = start_with_saves(source, seed, recorded_saves, recorded_saves)?;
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

pub fn trace(recording: &str, seed: u16) -> Result<()> {
    let (inputs, saves) = match recording {
        "both" => (BOTH_ARRIVE, [None; 2]),
        "wait" => (FIRST_WAITS, [None; 2]),
        "loadout" => (BOTH_ARRIVE, [LOADOUT, None]),
        _ => return Err(Error::runtime("expected recording both, wait or loadout")),
    };
    let states = replay_with_saves(CART, seed, &inputs, &saves)?;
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

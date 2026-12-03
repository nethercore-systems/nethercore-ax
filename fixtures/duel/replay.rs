use super::*;

// Each tick is [slot 1 movement, slot 2 movement]. Only slot 1's contest input changes.
const BOTH_ARRIVE: [[i8; 2]; 4] = [[1, -1], [1, -1], [0, 0], [1, -1]];
const FIRST_WAITS: [[i8; 2]; 4] = [[1, -1], [0, -1], [0, 0], [1, -1]];

type Observation = ([f64; 2], [f64; 2]); // positions, scores

fn replay(inputs: &[[i8; 2]]) -> Result<Vec<Observation>> {
    let lua = Lua::new();
    let update = start(&lua, include_str!("duel.luau"))?;
    let state: Table = lua.globals().raw_get("fixture_duel")?;
    let observe = || -> Result<Observation> { Ok((state.raw_get("x")?, state.raw_get("score")?)) };
    let mut trace = vec![observe()?];
    for &moves in inputs {
        lua.globals().set("fixture_input", moves)?;
        update.call::<()>(())?;
        trace.push(observe()?);
    }
    Ok(trace)
}

#[test]
fn pickup_duel() -> Result<()> {
    for (inputs, contact, score) in [
        (BOTH_ARRIVE, [0., 0.], [1., 0.]),
        (FIRST_WAITS, [-1., 0.], [0., 1.]),
    ] {
        let spawn = [-2., 2.];
        let approach = [-1., 1.];
        let trace = replay(&inputs)?;
        assert_eq!(
            trace,
            [
                (spawn, [0., 0.]),
                (approach, [0., 0.]),
                (contact, score),
                (spawn, score),
                (approach, score)
            ]
        );
        assert_eq!(replay(&inputs)?, trace);
    }
    Ok(())
}

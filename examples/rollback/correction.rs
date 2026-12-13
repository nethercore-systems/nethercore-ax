//! Straight control through production Game. See game::draw_tests::correction for late inputs.
use super::{Result, input_schema, link::Port};
use ax_bench::{
    InputSession, Sample,
    cartridge::{Layout, Manifest, Mode},
    game::{Context, Delivery, Game, MatchResult, Outcome, OutcomeKind},
};
use ggrs::PlayerType::Local;
use std::time::Duration;

pub(super) fn demo() -> Result<()> {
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
        seed: 2,
        params: [("spawn_distance".into(), 2)].into(),
    };
    let mut game = Game::start(
        &manifest,
        context,
        include_str!("../duel/main.luau"),
        Delivery::Live,
    )?;
    let schema = input_schema();
    let mut history =
        InputSession::new(&[Local; 2], 18, schema.clone(), Port(0, Default::default()))?;
    let samples = [1, -1].map(|axis| Sample {
        vectors: [[axis, 0], [0; 2]],
        ..Default::default()
    });
    let mut results = vec![];
    let ticks = game.dispatch(
        Duration::MAX,
        6,
        |frame| history.step(frame, &schema, &samples),
        |result| results.push(result.clone()),
    )?;
    let expected = MatchResult {
        tick: 1,
        outcome: Outcome {
            kind: OutcomeKind::Winners,
            teams: false,
            values: [(1, 1)].into(),
        },
    };
    if ticks != 6 || game.last_confirmed() != Some(5) || results != [expected] {
        return Err(format!("unexpected duel after {ticks} ticks: {results:?}").into());
    }
    println!("confirmed pickup: slot 1; one result across {ticks} ticks");
    Ok(())
}

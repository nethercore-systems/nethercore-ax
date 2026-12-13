//! Compare every confirmed prefix, including rows replaced in a single dispatch.
use super::*;

// Adapt only the bundled duel's inputs and observations. Game owns the session,
// RNG, callbacks, checkpoints and result. One rectangle per tick fits this run.
const DUEL: &str = concat!(
    "local fixture_session, fixture = ax.session(), {}\nlocal cart = (function()\n",
    include_str!("../../../fixtures/duel/duel.luau"),
    r#"
    end)()
    local step, rows, n = cart.update, {}, 0
    cart.update = function()
        fixture.input = {ax.input(1).vectors[1][1], ax.input(2).vectors[1][1]}
        step()
        local d = fixture.duel
        n += 1
        rows[n] = {d.x[1], d.x[2], d.score[1]+1, d.score[2]+1, d.pickup}
        if d.score[1]+d.score[2] > 0 then
            local hand = {winners={if d.score[1]>0 then 1 else 2}}
            ax.finish_match(hand)
            hand.winners[1] = 99
        end
    end
    cart.draw = function()
        for i=1,n do
            local r = rows[i]
            ax.rect(r[1],r[2],r[3],r[4],r[5])
        end
    end
    return cart
    "#
);

fn trace(game: &mut Game) -> Vec<[i32; 5]> {
    let rows = game.draw(&[None]).unwrap().remove(0).rects;
    assert_eq!(rows.len(), game.frame() as usize);
    rows
}

fn win(slot: u8) -> MatchResult {
    MatchResult {
        tick: 1,
        outcome: Outcome {
            kind: OutcomeKind::Winners,
            teams: false,
            values: [(slot, 1)].into(),
        },
    }
}

#[test]
fn corrected_duels() {
    // After the opening move, alternate slot one's actual axis between 0 and -1.
    for (late, depth) in [(6, 6), (9, 9), (12, 12), (18, 17)] {
        contest(late, 18, [0, -1], -1, depth, Some(2));
    }
    contest(9, 9, [0, -1], 0, 8, None); // Retract the finish.
    contest(6, 9, [1, 1], -1, 0, Some(1)); // Correct prediction.
}

fn contest(
    late: Frame,
    window: usize,
    remote: [i16; 2],
    local: i16,
    depth: Frame,
    slot: Option<u8>,
) {
    let schema = ActionSchema::new(&[Action {
        name: "move",
        kind: ActionKind::Vector,
    }])
    .unwrap();
    let samples = |f: Frame| {
        let axes = if f == 0 {
            [1, -1]
        } else {
            [remote[(f as usize - 1) % 2], local]
        };
        axes.map(|axis| Sample {
            vectors: [[axis, 0], [0; 2]],
            ..Default::default()
        })
    };
    let end = late + 8;
    let want = slot.map(win);
    let wire = Rc::<RefCell<Link>>::default();
    let session = |roster, id| {
        InputSession::new(roster, window, schema.clone(), Port(id, wire.clone())).unwrap()
    };
    let expected = {
        let mut straight = start(DUEL, Delivery::Live);
        let mut history = session(&[Local; 2], 0);
        let mut results = vec![];
        let ran = straight
            .dispatch(
                Duration::MAX,
                end as u16,
                |f| history.step(f, &schema, &samples(f)),
                |r| results.push(r.clone()),
            )
            .unwrap();
        assert_eq!(Frame::from(ran), end);
        assert_eq!(straight.last_confirmed(), Some(end - 1));
        assert_eq!(straight.confirmed_result(), want.as_ref());
        assert_eq!(results.as_slice(), want.as_slice());
        assert_eq!(straight.work().restores, 0);
        let rows = trace(&mut straight);
        assert_eq!(rows[0], [-1, 1, 1, 1, 0]);
        assert_eq!(
            rows[1],
            match slot {
                Some(1) => [0, 0, 2, 1, 0],
                Some(2) => [-1, 0, 1, 2, 0],
                None => [-1, 1, 1, 1, 0],
                _ => unreachable!(),
            }
        );
        rows
    };
    let mut receiver = session(&[Remote(1), Local], 0);
    let mut sender = session(&[Local, Remote(0)], 1);
    let mut game = start(DUEL, Delivery::Live);
    let mut other = start(DUEL, Delivery::OfflineReplay);
    let deadline = Instant::now() + Duration::from_secs(5);
    while (receiver.poll().unwrap(), sender.poll().unwrap())
        != (SessionState::Running, SessionState::Running)
    {
        assert!(Instant::now() < deadline);
    }
    let mut published = vec![];
    let mut old = vec![];
    let stalls = Frame::from(late == window as Frame);
    for attempt in 0..end + stalls {
        let held = (1..=late).contains(&attempt);
        wire.borrow_mut().hold_a = held;
        if other.frame() < end {
            other
                .dispatch(
                    Duration::MAX,
                    1,
                    |f| sender.step(f, &schema, &samples(f)[..1]),
                    |_| panic!("offline publication"),
                )
                .unwrap();
        } else {
            sender.poll().unwrap();
        }
        let before = game.frame();
        if before == end - 1 {
            // Replay the stale batch after finality, then drive a real forward step.
            assert!(game.last_confirmed().unwrap() >= late);
            wire.borrow_mut().inbox[0].append(&mut old);
            receiver.poll().unwrap();
            assert!(receiver.step(1, &schema, &[samples(0)[0]]).is_err());
        }
        let repeated = game.work().resimulated;
        let ran = game
            .dispatch(
                Duration::MAX,
                1,
                |f| receiver.step(f, &schema, &samples(f)[1..]),
                |r| published.push(r.clone()),
            )
            .unwrap();
        let stalled = held && attempt == window as Frame;
        assert_eq!(ran, u16::from(!stalled));
        assert_eq!(game.frame(), before + Frame::from(ran));
        assert_eq!(game.frame(), receiver.tick());
        let updates = game.work().resimulated - repeated + u64::from(ran);
        assert_eq!(take_calls(&mut game), vec!["update"; updates as usize]);
        let rows = trace(&mut game);
        assert_eq!(take_calls(&mut game), ["draw"]);
        let confirmed = game.last_confirmed().unwrap();
        let n = confirmed as usize + 1;
        assert_eq!(rows[..n], expected[..n]);
        if held {
            assert_eq!(confirmed, 0);
            assert_eq!(game.state.candidate, Some(win(1)));
            assert!(game.confirmed_result().is_none() && published.is_empty());
            if attempt == late {
                assert_eq!(game.frame() - 1, late.min(window as Frame - 1));
                assert_eq!(rows[1], [0, 1 + i32::from(local), 2, 1, 0]);
                assert_eq!(rows[1] == expected[1], slot == Some(1));
                old = wire.borrow().inbox[0].clone();
                assert!(!old.is_empty());
            }
            if stalled {
                assert!(receiver.step(before, &schema, &[samples(0)[0]]).is_err());
            }
        } else if attempt > late {
            assert_eq!(game.state.candidate, want);
            assert_eq!(game.confirmed_result(), want.as_ref());
            assert_eq!(published.as_slice(), want.as_slice());
        }
    }
    assert_eq!((game.frame(), other.frame()), (end, end));
    assert_eq!(other.confirmed_result(), want.as_ref());
    assert_eq!(game.last_confirmed(), Some(end - 1));
    assert_eq!(trace(&mut game), expected);
    let work = game.work();
    assert_eq!(work.stalls, stalls as u64);
    assert_eq!(work.restores, u64::from(depth != 0));
    assert_eq!((work.max_depth, work.resimulated), (depth, depth as u64));
    // Even an explicit repeat of the same frontier cannot publish again.
    let ran = game
        .dispatch(
            Duration::MAX,
            1,
            |_| Ok((vec![], end - 1)),
            |r| published.push(r.clone()),
        )
        .unwrap();
    assert_eq!(ran, 0);
    assert_eq!(trace(&mut game), expected);
    assert_eq!(game.confirmed_result(), want.as_ref());
    assert_eq!(published.as_slice(), want.as_slice());
    println!(
        "late={late} window={window} work={work:?} confirmed={} winner={slot:?}",
        end - 1
    );
}

#[test]
fn offline_outcomes_are_local_and_invalid_teams_fail_the_tick() {
    use OutcomeKind::{Draw, Ranks, Scores};
    let schema = schema();
    for (body, expected) in [
        ("{draw=true}", Some((Draw, false, vec![]))),
        (
            "{teams=true,ranks={1,1}}",
            Some((Ranks, true, vec![(1, 1), (2, 1)])),
        ),
        (
            "{scores={-1,0}}",
            Some((Scores, false, vec![(1, -1), (2, 0)])),
        ),
        ("{teams=true,winners={0}}", None),
        ("{teams=true,winners={3}}", None),
    ] {
        let entry = format!(
            "local function noop() end; return {{init=noop,draw=noop,update=function() ax.finish_match({body}) end}}"
        );
        let mut game = start(&entry, Delivery::OfflineReplay);
        let mut history =
            InputSession::new(&[Local; 2], 3, schema.clone(), Port(0, Default::default())).unwrap();
        let result = game.dispatch_checked(
            Duration::MAX,
            3,
            |f| history.step(f, &schema, &[Sample::default(); 2]),
            |_| panic!("offline publication"),
        );
        if let Some((kind, teams, values)) = expected {
            assert_eq!(result.unwrap(), 3);
            let outcome = Outcome {
                kind,
                teams,
                values: values.into_iter().collect(),
            };
            assert_eq!(
                game.confirmed_result(),
                Some(&MatchResult { tick: 0, outcome })
            );
        } else {
            assert!(matches!(result, Err(Fault::Guest("update", None))));
            assert_eq!(game.frame(), 0);
            assert!(game.confirmed_result().is_none());
        }
    }
}

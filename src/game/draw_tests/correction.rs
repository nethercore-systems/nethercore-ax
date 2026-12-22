//! Compare corrected Pickup with an on-time game, including whole confirmed prefixes.
use super::*;

#[test]
fn corrected_duels() {
    for delivery in [Delivery::Live, Delivery::OfflineReplay] {
        for (late, depth) in [(6, 6), (9, 9), (12, 12), (18, 17)] {
            contest(delivery, late, 18, depth, Some(2));
        }
        contest(delivery, 9, 9, 8, None); // Both release. Retract the finish.
        contest(delivery, 6, 9, 0, Some(1)); // Both hold. Correct prediction.
    }
}

fn contest(delivery: Delivery, late: Frame, window: usize, depth: Frame, slot: Option<u8>) {
    let schema = schema();
    // Begin with both already holding. Slot 1 releases before contact, then
    // alternates press and release while slot 2 continues to play.
    let samples = |f: Frame| {
        buttons(match (f, slot) {
            (0, _) | (_, Some(1)) => *b"HH",
            (1, None) => *b"RR",
            (_, None) => *b"II",
            _ if f % 2 == 1 => *b"RH",
            _ => *b"PH",
        })
    };
    let end = late + 8;
    let want = slot.map(winner);
    let publications = if delivery == Delivery::Live {
        want.as_slice()
    } else {
        &[]
    };
    let wire = Rc::<RefCell<Link>>::default();
    let session = |roster, id| {
        InputSession::new(roster, window, schema.clone(), Port(id, wire.clone())).unwrap()
    };
    let (expected, latest, inputs) = {
        let mut straight = start(PICKUP, Delivery::OfflineReplay);
        watch_pickup(&mut straight);
        straight.trace_inputs().unwrap();
        let mut history = session(&[Local; 2], 0);
        let ran = straight
            .dispatch(
                Duration::MAX,
                end as u16,
                |f| history.step(f, &schema, &samples(f)),
                |_| panic!("offline publication"),
            )
            .unwrap();
        assert_eq!(Frame::from(ran), end);
        assert_eq!(straight.last_confirmed(), Some(end - 1));
        assert_eq!(straight.confirmed_result(), want.as_ref());
        assert_eq!(straight.work().restores, 0);
        let rows = straight.confirmed_rows().to_vec();
        assert_eq!(rows[0], [0, -2, 2, 0, 0].map(Ok));
        assert_eq!(rows[1], [0, -1, 1, 0, 0].map(Ok));
        assert_eq!(
            rows[2],
            match slot {
                Some(1) => [0, 0, 0, 1, 0],
                Some(2) => [0, -1, 0, 0, 1],
                None => [0, -1, 1, 0, 0],
                _ => unreachable!(),
            }
            .map(Ok)
        );
        (
            rows,
            straight.draw(BOTH).unwrap(),
            straight.confirmed_inputs_sha256().unwrap(),
        )
    };
    let mut receiver = session(&[Remote(1), Local], 0);
    let mut sender = session(&[Local, Remote(0)], 1);
    let mut game = start(PICKUP, delivery);
    let replay = delivery == Delivery::OfflineReplay;
    if replay {
        watch_pickup(&mut game);
    }
    game.trace_inputs().unwrap();
    let mut other = start(PICKUP, Delivery::OfflineReplay);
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
        let calls = if replay {
            &["update", "observe"][..]
        } else {
            &["update"][..]
        };
        assert_eq!(take_calls(&mut game), calls.repeat(updates as usize));
        let views = game.draw(BOTH).unwrap();
        assert_eq!(take_calls(&mut game), ["draw", "draw"]);
        let confirmed = game.last_confirmed().unwrap();
        if replay {
            assert_eq!(game.confirmed_rows(), &expected[..confirmed as usize + 2]);
        }
        if held {
            assert_eq!(confirmed, 0);
            assert_eq!(game.state.candidate, Some(winner(1)));
            assert!(game.confirmed_result().is_none() && published.is_empty());
            if attempt == 1 {
                // Slot one is predicted to win. Slot two stops if it released too.
                assert_eq!(views[0].rects[1][0], 80);
                assert_eq!(views[0].rects[2][0], if slot.is_some() { 80 } else { 92 });
                assert_eq!(views[0].rects[3][2], 9);
            }
            if attempt == late {
                assert_eq!(game.frame() - 1, late.min(window as Frame - 1));
                old = wire.borrow().inbox[0].clone();
                assert!(!old.is_empty());
            }
            if stalled {
                let changed = buttons(*b"PP")[1];
                assert_ne!(changed, samples(before)[1]);
                assert!(receiver.step(before, &schema, &[changed]).is_err());
            }
        } else if attempt > late {
            assert_eq!(game.state.candidate, want);
            assert_eq!(game.confirmed_result(), want.as_ref());
            assert_eq!(published.as_slice(), publications);
        }
    }
    assert_eq!((game.frame(), other.frame()), (end, end));
    assert_eq!(other.confirmed_result(), want.as_ref());
    assert_eq!(game.last_confirmed(), Some(end - 1));
    assert_eq!(game.draw(BOTH).unwrap(), latest);
    assert_eq!(game.confirmed_inputs_sha256(), Some(inputs));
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
    assert_eq!(game.draw(BOTH).unwrap(), latest);
    assert_eq!(game.confirmed_inputs_sha256(), Some(inputs));
    assert_eq!(game.confirmed_result(), want.as_ref());
    assert_eq!(published.as_slice(), publications);
    println!(
        "late={late} window={window} work={work:?} confirmed={} winner={slot:?}",
        end - 1
    );
}

#[test]
fn failed_update_keeps_the_last_confirmed_input_hash() {
    let mut game = start(
        "local n = 0; local function noop() end; return {init=noop,draw=noop,
         update=function() assert(n == 0); n += 1 end}",
        Delivery::OfflineReplay,
    );
    game.trace_inputs().unwrap();
    let schema = schema();
    let mut history =
        InputSession::new(&[Local; 2], 3, schema.clone(), Port(0, Default::default())).unwrap();
    let mut step = |game: &mut Game| {
        game.dispatch_checked(
            Duration::MAX,
            1,
            |f| history.step(f, &schema, &wait(f)),
            |_| panic!("offline publication"),
        )
    };
    assert_eq!(step(&mut game).unwrap(), 1);
    let first = game.confirmed_inputs_sha256().unwrap();
    assert!(matches!(step(&mut game), Err(Fault::Guest("update", None))));
    assert_eq!((game.frame(), game.last_confirmed()), (1, Some(0)));
    assert_eq!(game.confirmed_inputs_sha256(), Some(first));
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

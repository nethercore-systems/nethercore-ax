#[path = "support/input.rs"]
mod input;
use ax_bench::{
    InputSession, Sample,
    input::{ActionSchema, DigitalSample},
};
use ggrs::{Frame, GgrsRequest, InputStatus, PlayerType, SessionState};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

#[path = "support/link.rs"]
mod link;
use link::{Link, Port};

#[derive(Default)]
struct Game {
    tick: Frame,
    score: i64,
    restores: Vec<Frame>,
    seen: Vec<(Frame, usize, Sample, InputStatus)>,
}
impl Game {
    fn step(
        &mut self,
        session: &mut InputSession<i64>,
        schema: &ActionSchema,
        local: &[Sample],
    ) -> Frame {
        let (requests, confirmed) = session.step(self.tick, schema, local).unwrap();
        for r in requests {
            match r {
                GgrsRequest::SaveGameState { cell, frame } => {
                    assert_eq!(frame, self.tick);
                    cell.save(frame, Some(self.score), None);
                }
                GgrsRequest::LoadGameState { cell, frame } => {
                    self.score = cell.load().unwrap();
                    self.tick = frame;
                    self.restores.push(frame);
                }
                GgrsRequest::AdvanceFrame { inputs } => {
                    for (slot, (s, status)) in inputs.into_iter().enumerate() {
                        self.seen.push((self.tick, slot, s, status));
                        self.score += (slot as i64 + 1)
                            * (s.buttons.held as i64
                                + i64::from(s.vectors[0][0])
                                + 10 * s.buttons.pressed as i64
                                + 20 * s.buttons.released as i64
                                + 100 * i64::from(s.deltas[0][0])
                                + 200 * i64::from(s.deltas[0][1]));
                    }
                    self.tick += 1;
                }
            }
        }
        assert_eq!(self.tick, session.tick());
        confirmed
    }
}

#[test]
fn bounded_input_history() {
    use PlayerType::{Local, Remote};
    let schema = input::schema();
    let bus = Rc::<RefCell<Link>>::default();
    let port = Port(0, bus.clone());
    for (roster, window) in [
        (&[][..], 3),
        (&[Local; 17], 3),
        (&[Remote(1)], 3),
        (&[Local], 0),
        (&[Local], 19),
    ] {
        assert!(InputSession::<i64>::new(roster, window, schema.clone(), port.clone()).is_err());
    }
    let mut solo = InputSession::new(&[Local], 18, schema.clone(), port).unwrap();
    let mut game = Game::default();
    let quiet = Sample::default();
    assert!(solo.step(0, &schema, &[]).is_err());
    assert!(solo.step(1, &schema, &[quiet]).is_err());
    for tick in 0..260 {
        assert_eq!(
            game.step(
                &mut solo,
                &schema,
                &[Sample {
                    vectors: [[(tick % 7) as i16, 0], [0; 2]],
                    ..quiet
                }]
            ),
            tick
        );
    }
    assert_eq!(game.score, (0..260).map(|t| t % 7).sum::<i64>());
    assert!(solo.step(0, &schema, &[quiet]).is_err());

    for slots in [2, 16] {
        let bus = Rc::<RefCell<Link>>::default();
        let make = |id: u8| {
            let roster = (0..slots)
                .map(|j| {
                    if j % 2 == usize::from(id) {
                        Local
                    } else {
                        Remote(1 - id)
                    }
                })
                .collect::<Vec<_>>();
            InputSession::new(&roster, 3, schema.clone(), Port(id, bus.clone())).unwrap()
        };
        let (mut a, mut b) = (make(0), make(1));
        // A refused pre-handshake call must not latch a sample for tick zero.
        let early = vec![
            Sample {
                buttons: DigitalSample {
                    held: 1,
                    pressed: 1,
                    released: 0
                },
                ..quiet
            };
            slots / 2
        ];
        assert!(matches!(
            a.step(0, &schema, &early),
            Err(ggrs::GgrsError::NotSynchronized)
        ));
        let (mut x, mut y) = (Game::default(), Game::default());
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let states = (a.poll().unwrap(), b.poll().unwrap());
            if states == (SessionState::Running, SessionState::Running) {
                break;
            }
            assert!(Instant::now() < until);
        }
        let mut al = vec![quiet; slots / 2];
        let mut bl = al.clone();
        // Distinct values for every local seat detect a shuffled handle-to-sample mapping.
        for (i, (a, b)) in al.iter_mut().zip(&mut bl).enumerate() {
            a.vectors[0][0] = (2 * i) as i16;
            b.vectors[0][0] = (2 * i + 1) as i16;
        }
        let base = (0..slots as i64).map(|j| j * (j + 1)).sum::<i64>();
        // Cross the underlying ring boundary *while* waiting for tick 128.
        for tick in 0..128 {
            if tick == 127 {
                bl[0] = Sample {
                    buttons: DigitalSample {
                        held: 1,
                        pressed: 1,
                        released: 0,
                    },
                    scalars: [510, 0],
                    vectors: [[1, 0], [0; 2]],
                    deltas: [[2, -1], [2, 4]],
                };
            }
            y.step(&mut b, &schema, &bl);
            x.step(&mut a, &schema, &al);
        }
        assert_eq!(x.score, 128 * base + 2 * 11);
        x.restores.clear();
        bus.borrow_mut().hold_a = true;
        bl[0] = Sample {
            buttons: DigitalSample {
                released: 1,
                ..Default::default()
            },
            vectors: [[1, 0], [0; 2]],
            deltas: [[3, 0], [0; 2]],
            ..quiet
        };
        y.step(&mut b, &schema, &bl);
        bl[0] = Sample {
            vectors: [[1, 0], [0; 2]],
            ..quiet
        };
        y.step(&mut b, &schema, &bl);
        let mut current = al.clone();
        for _ in 0..8 {
            if x.tick == 130 {
                current[0].deltas[1] = [12, -34];
            }
            assert_eq!(x.step(&mut a, &schema, &current), 127);
        }
        assert_eq!(x.tick, 130);
        assert!(x.restores.is_empty());
        let predicted = Sample {
            buttons: DigitalSample {
                held: 1,
                ..Default::default()
            },
            scalars: [510, 0],
            vectors: [[1, 0], [0; 2]],
            ..quiet
        };
        for tick in [128, 129] {
            assert!(
                x.seen
                    .contains(&(tick, 1, predicted, InputStatus::Predicted))
            );
        }
        let mut conflict = al.clone();
        conflict[0].deltas[1] = [1, -1];
        assert!(a.step(130, &schema, &conflict).is_err());
        assert!(a.step(129, &schema, &al).is_err());
        assert!(a.step(131, &schema, &al).is_err());
        {
            let mut l = bus.borrow_mut();
            let q = &mut l.inbox[0];
            assert!(q.len() >= 2);
            q.reverse();
            q.push(q[0].clone());
            l.hold_a = false;
        }
        let (mut ca, mut cb) = (-1, -1);
        for _ in 0..16 {
            if x.tick < 134 {
                let samples = if x.tick == 130 { &current } else { &al };
                ca = x.step(&mut a, &schema, samples);
            } else {
                a.poll().unwrap();
            }
            if y.tick < 134 {
                cb = y.step(&mut b, &schema, &bl);
            } else {
                b.poll().unwrap();
            }
        }
        assert_eq!(x.restores, [128]);
        assert!(
            x.seen
                .contains(&(130, 0, current[0], InputStatus::Confirmed))
        );
        assert!(
            y.seen
                .contains(&(130, 0, current[0], InputStatus::Confirmed))
        );
        assert_eq!(x.score, y.score);
        assert_eq!((x.tick, x.score), (134, 134 * base + 2 * (11 + 320)));
        assert!(ca >= 132 && cb >= 132);
    }
}

#[test]
fn local_and_replay_admit_the_same_schema_and_vectors() {
    use ax_bench::input::{Action, ActionError, ActionKind, ActionSchema};
    use ggrs::GgrsError;

    let schema = ActionSchema::new(&[Action {
        name: "move",
        kind: ActionKind::Vector,
    }])
    .unwrap();
    let other = ActionSchema::new(&[Action {
        name: "look",
        kind: ActionKind::Vector,
    }])
    .unwrap();
    let mut session = InputSession::<i64>::new(
        &[PlayerType::Local; 2],
        3,
        schema.clone(),
        Port(0, Rc::default()),
    )
    .unwrap();
    let neutral = Sample::default();
    let mut invalid = neutral;
    invalid.vectors[0] = [32767, 32767];
    let local = session.step(0, &schema, &[neutral, invalid]).err().unwrap();
    let replay = schema.decode_tick(&schema, 2, &[neutral.to_le_bytes(), invalid.to_le_bytes()]);
    assert_eq!(replay, Err(ActionError::VectorRange));
    assert!(
        matches!(local, GgrsError::InvalidRequest { info } if info == ActionError::VectorRange.to_string())
    );
    let local = session.step(0, &other, &[neutral; 2]).err().unwrap();
    assert!(
        matches!(local, GgrsError::InvalidRequest { info } if info == ActionError::SchemaMismatch.to_string())
    );
    assert_eq!(
        schema.decode_tick(&other, 2, &[neutral.to_le_bytes(); 2]),
        Err(ActionError::SchemaMismatch)
    );
    assert_eq!(session.tick(), 0);
    let samples = schema
        .decode_tick(&schema, 2, &[neutral.to_le_bytes(); 2])
        .unwrap();
    let (requests, confirmed) = session.step(0, &schema, &samples).unwrap();
    assert_eq!(confirmed, 0);
    assert!(requests.into_iter().any(|req| matches!(req, GgrsRequest::AdvanceFrame { inputs } if inputs == [(neutral, InputStatus::Confirmed); 2])));
}

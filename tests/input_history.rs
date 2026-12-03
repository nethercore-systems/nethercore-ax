use ax_bench::{InputSession, Sample};
use ggrs::{Frame, GgrsRequest, InputStatus, Message, NonBlockingSocket, PlayerType, SessionState};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Link {
    inbox: [Vec<(u8, Message)>; 2],
    hold_a: bool,
}
#[derive(Clone)]
struct Port(u8, Rc<RefCell<Link>>);
impl NonBlockingSocket<u8> for Port {
    fn send_to(&mut self, msg: &Message, to: &u8) {
        let mut link = self.1.borrow_mut();
        let q = &mut link.inbox[usize::from(*to)];
        assert!(q.len() < 256, "fixture message bound");
        q.push((self.0, msg.clone()));
    }
    fn receive_all_messages(&mut self) -> Vec<(u8, Message)> {
        let mut link = self.1.borrow_mut();
        if self.0 == 0 && link.hold_a {
            return vec![];
        }
        std::mem::take(&mut link.inbox[usize::from(self.0)])
    }
}

#[derive(Default)]
struct Game {
    tick: Frame,
    score: i64,
    restores: Vec<Frame>,
    seen: Vec<(Frame, Sample, InputStatus)>,
}
impl Game {
    fn step(&mut self, session: &mut InputSession<i64>, local: &[Sample]) -> Frame {
        let (requests, confirmed) = session.step(self.tick, local).unwrap();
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
                    if inputs.len() > 1 {
                        self.seen.push((self.tick, inputs[1].0, inputs[1].1));
                    }
                    for (slot, (s, _)) in inputs.into_iter().enumerate() {
                        self.score += (slot as i64 + 1)
                            * (i64::from(s.held)
                                + i64::from(s.axis)
                                + 10 * i64::from(s.pressed)
                                + 20 * i64::from(s.released)
                                + 100 * i64::from(s.motion[0])
                                + 200 * i64::from(s.motion[1]));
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
    let bus = Rc::<RefCell<Link>>::default();
    let port = Port(0, bus.clone());
    for (roster, window) in [
        (&[][..], 3),
        (&[Local; 17], 3),
        (&[Remote(1)], 3),
        (&[Local], 0),
        (&[Local], 19),
    ] {
        assert!(InputSession::<i64>::new(roster, window, port.clone()).is_err());
    }
    let mut solo = InputSession::new(&[Local], 18, port).unwrap();
    let mut game = Game::default();
    let quiet = Sample::default();
    assert!(solo.step(0, &[]).is_err());
    assert!(solo.step(1, &[quiet]).is_err());
    for tick in 0..260 {
        assert_eq!(
            game.step(
                &mut solo,
                &[Sample {
                    axis: (tick % 7) as i8,
                    ..quiet
                }]
            ),
            tick
        );
    }
    assert_eq!(game.score, (0..260).map(|t| t % 7).sum::<i64>());
    assert!(solo.step(0, &[quiet]).is_err());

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
            InputSession::new(&roster, 3, Port(id, bus.clone())).unwrap()
        };
        let (mut a, mut b) = (make(0), make(1));
        // A refused pre-handshake call must not latch a sample for tick zero.
        let early = vec![
            Sample {
                pressed: 1,
                ..quiet
            };
            slots / 2
        ];
        assert!(matches!(
            a.step(0, &early),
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
            a.axis = (2 * i) as i8;
            b.axis = (2 * i + 1) as i8;
        }
        let base = (0..slots as i64).map(|j| j * (j + 1)).sum::<i64>();
        // Cross the underlying ring boundary *while* waiting for tick 128.
        for tick in 0..128 {
            if tick == 127 {
                bl[0] = Sample {
                    held: 1,
                    axis: 1,
                    pressed: 1,
                    motion: [2, -1],
                    ..quiet
                };
            }
            y.step(&mut b, &bl);
            x.step(&mut a, &al);
        }
        assert_eq!(x.score, 128 * base + 2 * 11);
        x.restores.clear();
        bus.borrow_mut().hold_a = true;
        bl[0] = Sample {
            axis: 1,
            released: 1,
            motion: [3, 0],
            ..quiet
        };
        y.step(&mut b, &bl);
        bl[0] = Sample { axis: 1, ..quiet };
        y.step(&mut b, &bl);
        for _ in 0..8 {
            assert_eq!(x.step(&mut a, &al), 127);
        }
        assert_eq!(x.tick, 130);
        assert!(x.restores.is_empty());
        let predicted = Sample {
            held: 1,
            axis: 1,
            ..quiet
        };
        for tick in [128, 129] {
            assert!(x.seen.contains(&(tick, predicted, InputStatus::Predicted)));
        }
        let mut conflict = al.clone();
        conflict[0].pressed = 1;
        assert!(a.step(130, &conflict).is_err());
        assert!(a.step(129, &al).is_err());
        assert!(a.step(131, &al).is_err());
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
                ca = x.step(&mut a, &al);
            } else {
                a.poll().unwrap();
            }
            if y.tick < 134 {
                cb = y.step(&mut b, &bl);
            } else {
                b.poll().unwrap();
            }
        }
        assert_eq!(x.restores, [128]);
        assert_eq!(x.score, y.score);
        assert_eq!((x.tick, x.score), (134, 134 * base + 2 * (11 + 320)));
        assert!(ca >= 132 && cb >= 132);
    }
}

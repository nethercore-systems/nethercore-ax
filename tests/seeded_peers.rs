//! Socket-free, deterministic delivery slots around the real GGRS input session.
#[path = "support/input.rs"]
mod input;
use ax_core::{InputSession, Sample, game::CheckpointPolicy};
use ggrs::{Frame, GgrsRequest, InputStatus, Message, NonBlockingSocket, PlayerType, SessionState};
use std::{
    cell::RefCell,
    fmt::Write as _,
    rc::Rc,
    time::{Duration, Instant},
};

const FRAMES: usize = 32;
const WINDOW: usize = 8;
const SEED: u32 = 4129;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Clean,
    Before,
    After,
    Partition,
}
struct Wire {
    round: u32,
    start: u32,
    mode: Mode,
    seed: u32,
    queues: Vec<Vec<(u32, u8, Message)>>,
}
// All messages on this directed link share a virtual slot. Timing is independent of
// wall time and the order GGRS visits its peer map. Only the 1 -> 0 link is impaired.
fn delivery(seed: u32, mode: Mode, round: u32) -> (Option<u32>, bool) {
    if mode == Mode::Clean || round < 4 {
        return (Some(round + 1), false);
    }
    if mode == Mode::Partition {
        return (None, false);
    }
    let release = if mode == Mode::Before { 8 } else { 18 };
    if round < release {
        return (if round == 4 { Some(release) } else { None }, false);
    }
    let key = seed
        .wrapping_add(round.wrapping_mul(2654435761))
        .rotate_left(11);
    if round < release + 8 && key.is_multiple_of(5) {
        return (None, false);
    }
    (
        Some(round + 1 + (key % 4)),
        round == release || key.is_multiple_of(7),
    )
}
struct Port(u8, Rc<RefCell<Wire>>);
impl NonBlockingSocket<u8> for Port {
    fn send_to(&mut self, msg: &Message, to: &u8) {
        let mut w = self.1.borrow_mut();
        let (at, dup) = if self.0 == 1 && *to == 0 {
            {
                let (at, dup) = delivery(w.seed, w.mode, w.round - w.start);
                (at.map(|v| v + w.start), dup)
            }
        } else {
            (Some(w.round + 1), false)
        };
        if let Some(at) = at {
            let q = &mut w.queues[*to as usize];
            assert!(
                q.len() + 1 + usize::from(dup) <= 1024,
                "fixture queue capacity"
            );
            q.push((at, self.0, msg.clone()));
            if dup {
                q.push((at, self.0, msg.clone()));
            }
        }
    }
    fn receive_all_messages(&mut self) -> Vec<(u8, Message)> {
        let mut w = self.1.borrow_mut();
        let now = w.round;
        let q = &mut w.queues[self.0 as usize];
        let mut out = vec![];
        q.retain(|(at, from, msg)| {
            if *at <= now {
                out.push((*from, msg.clone()));
                false
            } else {
                true
            }
        });
        out
    }
}
fn axis(f: Frame, slot: usize) -> i8 {
    ((f as usize * 3 + slot * 5) % 11) as i8 - 5
}
// Per-slot points are the entire state; no transport-arrival fields or native padding.
type Score = [i32; 16];
struct Peer {
    session: InputSession<Score>,
    frame: Frame,
    confirmed: Frame,
    state: Score,
    history: Vec<Score>,
    restores: usize,
    stalled: bool,
}
struct Receipt {
    result: String,
    confirmed: Frame,
    restores: usize,
    stalled: bool,
}
fn run(seed: u32, n: usize, mode: Mode, wrong: bool) -> Receipt {
    let wire = Rc::new(RefCell::new(Wire {
        round: 0,
        start: 0,
        seed,
        mode: Mode::Clean,
        queues: vec![vec![]; n],
    }));
    let schema = input::schema();
    let mut peers = (0..n)
        .map(|id| {
            let roster = (0..n)
                .map(|j| {
                    if j == id {
                        PlayerType::Local
                    } else {
                        PlayerType::Remote(j as u8)
                    }
                })
                .collect::<Vec<_>>();
            Peer {
                session: InputSession::new(
                    &roster,
                    WINDOW,
                    schema.clone(),
                    Port(id as u8, wire.clone()),
                )
                .unwrap(),
                frame: 0,
                confirmed: -1,
                state: [0; 16],
                history: vec![],
                restores: 0,
                stalled: false,
            }
        })
        .collect::<Vec<_>>();
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        wire.borrow_mut().round += 1;
        let mut ready = true;
        for p in &mut peers {
            ready &= p.session.poll().unwrap() == SessionState::Running;
        }
        if ready {
            break;
        }
        assert!(Instant::now() < deadline, "handshake timeout");
    }
    // Drain the successful handshake under the original clock before starting the test clock.
    for _ in 0..3 {
        wire.borrow_mut().round += 1;
        for p in &mut peers {
            p.session.poll().unwrap();
        }
    }
    wire.borrow_mut().mode = mode;
    let offset = wire.borrow().round;
    wire.borrow_mut().start = offset;
    let mut oracle = Vec::new();
    let mut acc = [0; 16];
    for f in 0..FRAMES as Frame {
        for (j, x) in acc[..n].iter_mut().enumerate() {
            *x += i32::from(axis(f, j));
        }
        oracle.push(acc);
    }
    let mut first = None;
    let mut schedule = format!(
        "seed={seed} peers={n} mode={mode:?} inject={wrong}\nround,delivery_on_1_to_0,duplicate\n"
    );
    // 96 virtual rounds is the deadline, not a disconnected player's replacement input.
    'outer: for round in 0..96 {
        wire.borrow_mut().round = offset + round;
        let (at, dup) = delivery(seed, mode, round);
        writeln!(schedule, "{round},{at:?},{dup}").unwrap();
        for (id, p) in peers.iter_mut().enumerate() {
            // The receiver on the impaired link never redraws old frames.
            let policy = if id == 0 {
                CheckpointPolicy::RollbackOnly
            } else {
                CheckpointPolicy::Redraw
            };
            let tick = p.session.tick();
            let mut value = axis(tick, id);
            if wrong && id == 1 && tick == 6 {
                value += 1;
            }
            let (req, confirmed) = p
                .session
                .step(
                    tick,
                    &schema,
                    &[Sample {
                        vectors: [[value.into(), 0], [0; 2]],
                        ..Default::default()
                    }],
                )
                .unwrap();
            for q in req {
                match q {
                    GgrsRequest::SaveGameState { frame, cell } => {
                        assert_eq!(frame, p.frame);
                        cell.save(
                            frame,
                            policy.retains(frame, confirmed).then_some(p.state),
                            None,
                        )
                    }
                    GgrsRequest::LoadGameState { frame, cell } => {
                        assert!(frame > p.confirmed);
                        p.state = cell.load().unwrap();
                        p.frame = frame;
                        p.history.truncate(frame as usize);
                        p.restores += 1;
                    }
                    GgrsRequest::AdvanceFrame { inputs } => {
                        for (j, (v, status)) in inputs.iter().enumerate() {
                            assert_ne!(*status, InputStatus::Disconnected);
                            p.state[j] += i32::from(v.vectors[0][0]);
                        }
                        p.history.push(p.state);
                        p.frame += 1;
                    }
                }
            }
            assert_eq!(p.frame, p.session.tick());
            p.stalled |= tick == p.frame;
            assert!(confirmed >= p.confirmed && confirmed < p.frame);
            for f in p.confirmed + 1..=confirmed.min(FRAMES as Frame - 1) {
                if p.history[f as usize] != oracle[f as usize] {
                    first = Some(format!(
                        "divergence peer={id} frame={f} expected={:?} actual={:?}",
                        oracle[f as usize], p.history[f as usize]
                    ));
                    break 'outer;
                }
            }
            p.confirmed = confirmed;
        }
        if peers.iter().all(|p| p.confirmed >= FRAMES as Frame - 1) {
            break;
        }
    }
    let p = &peers[0];
    let min = peers.iter().map(|p| p.confirmed).min().unwrap();
    let result = first.unwrap_or_else(|| {
        if min >= FRAMES as Frame - 1 {
            "converged".into()
        } else {
            format!("timeout frontier={min}")
        }
    });
    let target = std::env::var_os("CARGO_TARGET_DIR").unwrap_or_else(|| "target".into());
    let dir = std::path::Path::new(&target).join("peer-schedules");
    std::fs::create_dir_all(&dir).unwrap();
    writeln!(schedule, "{result}").unwrap();
    std::fs::write(
        dir.join(format!("{seed}-{n}-{mode:?}-{wrong}.txt")),
        schedule,
    )
    .unwrap();
    Receipt {
        result,
        confirmed: p.confirmed,
        restores: p.restores,
        stalled: p.stalled,
    }
}
#[test]
fn seeded_peer_delivery() {
    for n in [2, 16] {
        for mode in [Mode::Clean, Mode::Before, Mode::After, Mode::Partition] {
            let r = run(SEED, n, mode, false);
            println!(
                "{n} {mode:?}: {} peer0_frontier={} restores={} stalled={}",
                r.result, r.confirmed, r.restores, r.stalled
            );
            if mode == Mode::Partition {
                assert!(r.result.starts_with("timeout") && r.confirmed < 4 && r.stalled);
            } else {
                assert_eq!(r.result, "converged");
                if mode != Mode::Clean {
                    assert!(r.restores > 0);
                }
                if matches!(mode, Mode::Before | Mode::After) {
                    assert_eq!(r.stalled, mode == Mode::After);
                }
            }
        }
    }
    let first = run(SEED, 2, Mode::After, true).result;
    assert!(first.starts_with("divergence") && first.contains("frame=6 "));
    assert_eq!(first, run(SEED, 2, Mode::After, true).result);
}

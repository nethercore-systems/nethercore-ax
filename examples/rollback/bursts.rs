//! Measure one receiver, from arrival through restore, repeated saves/updates, and present.
use super::*;
use ax_core::{InputSession, Sample, game::CheckpointPolicy};
use ggrs::{GgrsRequest, InputStatus, PlayerType, SessionState};
use std::{cell::RefCell, time::Duration};

const WINDOW: usize = 18;
const SCENARIO: &str = "correction-reuse-v2";
fn game(mib: usize, slots: usize) -> Result<Game> {
    let size = mib << 20;
    let source = include_str!("bursts.luau")
        .replace(
            "-- DUEL_CART",
            include_str!("../../fixtures/duel/duel.luau"),
        )
        .replace("PAIR_COUNT", &(slots / 2).to_string())
        .replace("PAD_BYTES", &(size / 2).to_string());
    Game::fixture(2, size, &source, Some((c"buffer", ffi::luaopen_buffer)))
}
fn axis(f: i32, slot: usize) -> i8 {
    if slot % 2 == 1 {
        -1
    } else {
        ((f + (slot / 2) as i32) % 2) as i8
    }
}
fn sample(f: i32, slot: usize) -> Sample {
    Sample {
        vectors: [[axis(f, slot).into(), 0], [0; 2]],
        ..Default::default()
    }
}
fn pack(v: impl DoubleEndedIterator<Item = i8>) -> i32 {
    v.rev().fold(0, |a, n| a * 3 + i32::from(n) + 1)
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct State {
    primary: [i32; 8],
    others: [[i32; 5]; 7],
}
fn verify_pickups(trace: &[State], slots: usize) {
    for pair in 0..slots / 2 {
        let pose = |s: &State| -> [i32; 5] {
            if pair == 0 {
                s.primary[..5].try_into().unwrap()
            } else {
                s.others[pair - 1]
            }
        };
        let mut resets = 0;
        for ticks in trace.windows(2) {
            let [p, a, b, sa, sb] = pose(&ticks[0]);
            if a == p || b == p {
                assert!(sa + sb > 0);
                assert_eq!(pose(&ticks[1]), [p, p - 2, p + 2, sa, sb]);
                resets += 1;
            }
        }
        assert!(
            resets > 0,
            "pair {pair}: measured no completed pickup/reset"
        );
    }
}
fn simulate(vm: &mut Game, input: i32, slots: usize) -> Result<State> {
    let mut state = State {
        primary: vm.step(input)?,
        ..Default::default()
    };
    for i in 1..slots / 2 {
        state.others[i - 1] = vm.call(c"pair_state", Some(i as i32 + 1))?;
    }
    Ok(state)
}
struct Receiver {
    schema: ActionSchema,
    vm: Game,
    session: InputSession<Snapshot>,
    policy: CheckpointPolicy,
    slots: usize,
    frame: i32,
    confirmed: i32,
    peak: usize,
    trace: Vec<State>,
}
#[derive(Default)]
struct Work {
    restores: usize,
    replayed: usize,
    saves: usize,
    captures: usize,
    ns: u128,
}
impl Receiver {
    fn step(&mut self) -> Result<Work> {
        let hi = self.frame;
        let local = (1..self.slots)
            .step_by(2)
            .map(|i| sample(hi, i))
            .collect::<Vec<_>>();
        let mut w = Work::default();
        let start = Instant::now();
        let (requests, confirmed) = self.session.step(hi, &self.schema, &local)?;
        for req in requests {
            match req {
                GgrsRequest::SaveGameState { cell, frame } => {
                    assert_eq!(frame, self.frame);
                    w.saves += 1;
                    let snapshot = self.policy.retains(frame, confirmed).then(|| {
                        w.captures += 1;
                        let snap = self.vm.save();
                        self.peak = self
                            .peak
                            .max(Rc::weak_count(&self.vm.arena) * snap.image.len());
                        snap
                    });
                    cell.save(frame, snapshot, None);
                }
                GgrsRequest::LoadGameState { cell, frame } => {
                    assert!(frame > self.confirmed && frame < hi);
                    let snapshot = cell.data().ok_or("missing history")?;
                    self.vm.restore(&snapshot)?;
                    self.frame = frame;
                    self.trace.truncate(frame as usize);
                    w.restores += 1;
                }
                GgrsRequest::AdvanceFrame { inputs } => {
                    assert_eq!(inputs.len(), self.slots);
                    assert!(inputs.iter().all(|(_, s)| *s != InputStatus::Disconnected));
                    let packed = pack(inputs.iter().map(|(s, _)| s.vectors[0][0] as i8));
                    self.trace.push(simulate(&mut self.vm, packed, self.slots)?);
                    w.replayed += usize::from(self.frame < hi);
                    self.frame += 1;
                }
            }
        }
        w.ns = start.elapsed().as_nanos();
        assert_eq!(self.frame, self.session.tick());
        assert!(confirmed >= self.confirmed && confirmed < self.frame);
        self.confirmed = confirmed;
        Ok(w)
    }
}
fn send(peer: &mut InputSession<()>, schema: &ActionSchema, slots: usize) -> Result<()> {
    let f = peer.tick();
    let inputs = (0..slots)
        .step_by(2)
        .map(|i| sample(f, i))
        .collect::<Vec<_>>();
    for req in peer.step(f, schema, &inputs)?.0 {
        if let GgrsRequest::SaveGameState { cell, frame } = req {
            cell.save(frame, Some(()), None);
        }
    }
    Ok(())
}
fn cell(
    hz: usize,
    mib: usize,
    slots: usize,
    ms: usize,
    samples: usize,
    compare: Option<CheckpointPolicy>,
) -> Result<()> {
    let depth = ms * hz / 1000;
    let prefix = format!("{SCENARIO},{hz},{mib},{slots},{ms},{depth}");
    let vm = match game(mib, slots) {
        Ok(x) => x,
        Err(e)
            if compare.is_none()
                && e.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::OutOfMemory) =>
        {
            println!("{prefix},unsupported_at_init,,,,,");
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    let mut straight = game(mib, slots)?;
    let mut oracle = Vec::new();
    let bus = Rc::<RefCell<link::Link>>::default();
    let roster = |id: usize| {
        (0..slots)
            .map(|s| {
                if s % 2 != id {
                    PlayerType::Local
                } else {
                    PlayerType::Remote(1 - id as u8)
                }
            })
            .collect::<Vec<_>>()
    };
    let schema = input_schema();
    let mut a = InputSession::new(
        &roster(0),
        WINDOW,
        schema.clone(),
        link::Port(0, bus.clone()),
    )?;
    let mut b = InputSession::new(
        &roster(1),
        WINDOW,
        schema.clone(),
        link::Port(1, bus.clone()),
    )?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while (a.poll()?, b.poll()?) != (SessionState::Running, SessionState::Running) {
        assert!(Instant::now() < deadline);
    }
    let mut x = Receiver {
        schema: schema.clone(),
        vm,
        session: a,
        policy: compare.unwrap_or_default(),
        slots,
        frame: 0,
        confirmed: -1,
        peak: 0,
        trace: Vec::new(),
    };
    let mut checked = 0;
    let mut verify = |x: &Receiver| -> Result<()> {
        while checked <= x.confirmed {
            let packed = pack((0..slots).map(|i| axis(checked, i)));
            oracle.push(simulate(&mut straight, packed, slots)?);
            assert_eq!(
                x.trace[checked as usize], oracle[checked as usize],
                "confirmed frame {checked}"
            );
            checked += 1;
        }
        Ok(())
    };
    send(&mut b, &schema, slots)?;
    x.step()?;
    verify(&x)?;
    for i in 0..samples + 4 {
        let first = x.frame;
        assert_eq!(first, b.tick());
        bus.borrow_mut().hold_a = depth != 0;
        for _ in 0..depth {
            send(&mut b, &schema, slots)?;
            let predicted = x.step()?;
            assert_eq!(predicted.restores, 0);
            assert!(x.confirmed < first);
        }
        let actual = (x.frame - first) as usize;
        bus.borrow_mut().hold_a = false;
        send(&mut b, &schema, slots)?;
        let burst = x.step()?;
        verify(&x)?;
        assert_eq!(burst.restores, usize::from(depth != 0));
        assert_eq!(burst.replayed, actual);
        assert!(x.confirmed >= first + actual as i32 - 1);
        if actual != depth {
            assert_eq!((depth, actual), (18, 17));
            verify_pickups(&x.trace[..=x.confirmed as usize], slots);
            println!("{prefix},prediction_stall,,{actual},,,{}", x.peak);
            return Ok(());
        }
        assert_eq!(x.frame, first + depth as i32 + 1);
        if i < 4 {
            continue;
        }
        if let Some(policy) = compare {
            println!(
                "{policy:?},{slots},{},{},{},{},{},{}",
                i - 4,
                burst.replayed,
                burst.saves,
                burst.captures,
                burst.ns,
                x.peak
            );
        } else {
            println!(
                "{prefix},ok,{},{},{},{},{}",
                i - 4,
                burst.replayed,
                burst.ns,
                usize::from(burst.ns * hz as u128 > 1_000_000_000),
                x.peak
            );
        }
    }
    verify_pickups(&x.trace[..=x.confirmed as usize], slots);
    Ok(())
}
pub(super) fn run() -> Result<()> {
    println!(
        "scenario,hz,mib,slots,late_ms,requested_ticks,status,sample,replayed,burst_ns,missed_deadline,peak_image_bytes"
    );
    for hz in [60, 120] {
        for mib in [1, 2, 4, 8, 16] {
            for slots in [2, 16] {
                for ms in [0, 100, 150] {
                    cell(hz, mib, slots, ms, 100, None)?;
                }
            }
        }
    }
    Ok(())
}
pub(super) fn retention() -> Result<()> {
    println!("policy,slots,sample,replayed,saves,captures,burst_ns,peak_image_bytes");
    for slots in [2, 16] {
        for policy in [CheckpointPolicy::Redraw, CheckpointPolicy::RollbackOnly] {
            cell(120, 4, slots, 100, 100, Some(policy))?;
        }
    }
    Ok(())
}
#[test]
fn qualifies_actual_depth() -> Result<()> {
    cell(60, 2, 2, 0, 1, None)?;
    cell(60, 2, 16, 100, 1, None)?;
    cell(120, 2, 2, 150, 1, None)
}

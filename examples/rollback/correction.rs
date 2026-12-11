//! Drive the bundled pickup duel through the session's actual save/load/advance requests.
use super::*;
use ax_bench::{InputSession, Sample, Step};
use ggrs::{Frame, GgrsRequest, InputStatus, Message, NonBlockingSocket, PlayerType};

const CART: &str = include_str!("../../fixtures/duel/duel.luau");
const ENDING: &str = "if d.score[1]+d.score[2]>0 then local hand={winners={if d.score[1]>0 then 1 else 2}}; ax.finish_match(hand); hand.winners[1]=99 end";
struct Duel {
    vm: Game,
    frame: Frame,
    confirmed: Frame,
    high: Frame,
    restores: usize,
    replayed: usize,
    published: bool,
}
impl Duel {
    fn new(ending: &str) -> Result<Self> {
        let cart = format!(
            "local game=(function() {CART} end)(); local step=game.update; game.update=function() step(); local d=fixture.duel; {ending} end; return game"
        );
        let src = include_str!("match.luau").replace("-- CART_BODY", &cart);
        Ok(Self {
            vm: Game::fixture(2, CAPACITY, &src, Some((c"table", ffi::luaopen_table)))?,
            frame: 0,
            confirmed: -1,
            high: 0,
            restores: 0,
            replayed: 0,
            published: false,
        })
    }
    fn apply(
        &mut self,
        (requests, confirmed): Step<Snapshot>,
        mut live_sink: Option<&mut dyn FnMut([i32; 6])>,
        mut observe: impl FnMut(Frame, [i32; 8]),
    ) -> Result<()> {
        if confirmed < self.confirmed {
            return Err("regressing confirmation".into());
        }
        for req in requests {
            match req {
                GgrsRequest::SaveGameState { cell, frame } => {
                    if frame != self.frame {
                        return Err("checkpoint frame mismatch".into());
                    }
                    cell.save(frame, Some(self.vm.save()), None);
                }
                GgrsRequest::LoadGameState { cell, frame } => {
                    if frame <= self.confirmed || frame > self.frame {
                        return Err("outside unconfirmed history".into());
                    }
                    let snap = cell.data().ok_or("checkpoint not retained")?;
                    self.vm.restore(&snap)?;
                    self.frame = frame;
                    self.restores += 1;
                }
                GgrsRequest::AdvanceFrame { inputs } => {
                    let [(a, sa), (b, sb)] = inputs.as_slice() else {
                        return Err("duel needs two seats".into());
                    };
                    if [*sa, *sb].contains(&InputStatus::Disconnected) {
                        return Err("session lost".into());
                    }
                    let packed =
                        (i32::from(a.vectors[0][0]) + 128) * 256 + i32::from(b.vectors[0][0]) + 128;
                    let state = self.vm.step(packed)?;
                    observe(self.frame, state);
                    self.replayed += usize::from(self.frame < self.high);
                    self.frame += 1;
                    self.high = self.high.max(self.frame);
                }
            }
        }
        if confirmed >= self.frame {
            return Err("confirmation beyond simulation".into());
        }
        self.confirmed = confirmed;
        if !self.published
            && let Some(sink) = live_sink.as_mut()
        {
            let result = self.vm.call::<6>(c"candidate", None)?;
            if result[0] >= 0 && result[0] <= confirmed {
                self.published = true;
                sink(result);
            }
        }
        Ok(())
    }
}
struct Offline;
impl NonBlockingSocket<u8> for Offline {
    fn send_to(&mut self, _: &Message, _: &u8) {
        unreachable!("local seats have no peers")
    }
    fn receive_all_messages(&mut self) -> Vec<(u8, Message)> {
        vec![]
    }
}
pub(super) fn demo() -> Result<()> {
    let schema = input_schema();
    let mut session = InputSession::new(&[PlayerType::Local; 2], 18, schema.clone(), Offline)?;
    let mut duel = Duel::new(ENDING)?;
    let mut results = Vec::new();
    for _ in 0..6 {
        let samples = [1, -1].map(|axis| Sample {
            vectors: [[axis, 0], [0; 2]],
            ..Default::default()
        });
        duel.apply(
            session.step(duel.frame, &schema, &samples)?,
            Some(&mut |v| results.push(v)),
            |_, _| {},
        )?;
    }
    if results != [[1, 2, 0, 1, 1, 0]] {
        return Err(format!("wrong confirmed result: {results:?}").into());
    }
    println!(
        "confirmed pickup: slot 1; one result across {} ticks",
        duel.frame
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ggrs::{
        PlayerType::{Local, Remote},
        SessionState,
    };
    use std::{
        cell::RefCell,
        rc::Rc,
        time::{Duration, Instant},
    };
    fn sample(axis: i8) -> Sample {
        Sample {
            vectors: [[axis.into(), 0], [0; 2]],
            ..Default::default()
        }
    }
    fn contest(late: i32, window: usize, no_finish: bool, correct: bool) -> Result<()> {
        let schema = input_schema();
        let bus = Rc::<RefCell<link::Link>>::default();
        let mut a = InputSession::new(
            &[Remote(1), Local],
            window,
            schema.clone(),
            link::Port(0, bus.clone()),
        )?;
        let mut b = InputSession::new(
            &[Local, Remote(0)],
            window,
            schema.clone(),
            link::Port(1, bus.clone()),
        )?;
        let deadline = Instant::now() + Duration::from_secs(5);
        while (a.poll()?, b.poll()?) != (SessionState::Running, SessionState::Running) {
            assert!(Instant::now() < deadline);
        }
        let (mut x, mut y, mut straight) =
            (Duel::new(ENDING)?, Duel::new(ENDING)?, Duel::new(ENDING)?);
        let mut baseline = InputSession::new(&[Local; 2], window, schema.clone(), Offline)?;
        let upper = late + 8;
        let axes = |f: Frame| {
            [
                if f == 0 || !correct {
                    1
                } else if f % 2 == 0 {
                    -1
                } else {
                    0
                },
                if no_finish && f != 0 { 0 } else { -1 },
            ]
            .map(sample)
        };
        let (mut expected, mut want) = (Vec::new(), Vec::new());
        for f in 0..upper {
            straight.apply(
                baseline.step(f, &schema, &axes(f))?,
                Some(&mut |v| want.push(v)),
                |_, s| expected.push(s),
            )?;
        }
        let mut actual = vec![[0; 8]; upper as usize];
        let mut received = vec![];
        let stepa = |x: &mut Duel,
                     a: &mut InputSession<Snapshot>,
                     actual: &mut Vec<[i32; 8]>,
                     received: &mut Vec<[i32; 6]>|
         -> Result<()> {
            let next = a.step(x.frame, &schema, &[axes(x.frame)[1]])?;
            x.apply(next, Some(&mut |v| received.push(v)), |f, s| {
                actual[f as usize] = s
            })?;
            if x.confirmed >= 0 {
                let n = x.confirmed as usize + 1;
                assert_eq!(actual[..n], expected[..n]);
            }
            Ok(())
        };
        let stepb = |y: &mut Duel, b: &mut InputSession<Snapshot>| -> Result<()> {
            y.apply(
                b.step(y.frame, &schema, &[axes(y.frame)[0]])?,
                None,
                |_, _| {},
            )
        };
        stepb(&mut y, &mut b)?;
        stepa(&mut x, &mut a, &mut actual, &mut received)?;
        bus.borrow_mut().hold_a = true;
        for _ in 0..late {
            stepb(&mut y, &mut b)?;
            stepa(&mut x, &mut a, &mut actual, &mut received)?;
        }
        let predicted = x.vm.call::<6>(c"candidate", None)?;
        assert_eq!(predicted, [1, 2, 0, 1, 1, 0]);
        assert_eq!(x.confirmed, 0);
        assert!(received.is_empty());
        let predicted_ticks = x.frame - 1;
        let stalled = predicted_ticks < late;
        assert_eq!(predicted_ticks, late.min(window as i32 - 1));
        let old_packets = bus.borrow().inbox[0].clone();
        bus.borrow_mut().hold_a = false;
        for _ in 0..upper * 3 {
            if y.frame < upper {
                stepb(&mut y, &mut b)?;
            } else {
                b.poll()?;
            }
            if x.frame < upper {
                stepa(&mut x, &mut a, &mut actual, &mut received)?;
            } else {
                a.poll()?;
            }
            if x.frame == upper && y.frame == upper {
                break;
            }
        }
        assert_eq!((x.frame, y.frame), (upper, upper));
        assert!(x.confirmed >= upper - 2);
        assert_eq!(actual, expected);
        assert_eq!(received, want);
        assert_eq!(
            received,
            if no_finish {
                vec![]
            } else if correct {
                vec![[1, 2, 0, 2, 0, 1]]
            } else {
                vec![[1, 2, 0, 1, 1, 0]]
            }
        );
        assert_eq!(x.restores, usize::from(correct));
        assert_eq!(
            x.replayed,
            if correct { predicted_ticks as usize } else { 0 }
        );
        // A retransmission from the old batch and a rejected old submission cannot reopen the match.
        bus.borrow_mut().inbox[0].extend(old_packets);
        a.poll()?;
        assert!(a.step(1, &schema, &[sample(42)]).is_err());
        let frontier = x.confirmed;
        x.apply(
            (vec![], frontier),
            Some(&mut |v| received.push(v)),
            |_, _| {},
        )?;
        assert_eq!(received, want);
        println!(
            "late={late} window={window} stalled={stalled} restores={} replayed={}",
            x.restores, x.replayed
        );
        Ok(())
    }
    #[test]
    fn invalid_draw_is_named_before_init() {
        for draw in ["nil", "true"] {
            let cart = format!(
                "return {{init=function() error('init ran') end, update=function() end, draw={draw}}}"
            );
            let src = include_str!("match.luau").replace("-- CART_BODY", &cart);
            let err = Game::fixture(2, CAPACITY, &src, Some((c"table", ffi::luaopen_table)))
                .err()
                .expect("invalid draw accepted");
            assert!(err.to_string().contains("callback: draw"), "{err}");
        }
    }
    #[test]
    fn corrected_duels() -> Result<()> {
        for late in [6, 9, 12, 18] {
            contest(late, 18, false, true)?;
        }
        contest(9, 9, true, true)?;
        contest(6, 9, false, false)
    }
    #[test]
    fn outcome_contract() -> Result<()> {
        let schema = input_schema();
        for (body, want) in [
            ("ax.finish_match({draw=true})", [0, 1, 0, 0, 0, 0]),
            (
                "ax.finish_match({teams=true,ranks={1,1}})",
                [0, 4, 1, 3, 1, 1],
            ),
            ("ax.finish_match({scores={-1,0}})", [0, 3, 0, 3, -1, 0]),
        ] {
            let mut d = Duel::new(body)?;
            let mut s = InputSession::new(&[Local; 2], 3, schema.clone(), Offline)?;
            for _ in 0..3 {
                d.apply(s.step(d.frame, &schema, &[sample(0); 2])?, None, |_, _| {})?;
            }
            assert_eq!(d.vm.call::<6>(c"candidate", None)?, want);
            assert!(!d.published);
        }
        for bad in [
            "{winners={3}}",
            "{teams=true,winners={0}}",
            "{draw=true,scores={0,0}}",
            "{ranks={0,1}}",
        ] {
            let mut d = Duel::new(&format!("ax.finish_match({bad})"))?;
            assert!(d.vm.step(0).is_err());
        }
        Ok(())
    }
}

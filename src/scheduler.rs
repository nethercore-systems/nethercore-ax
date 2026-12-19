//! Fixed-tick pacing for the 120 Hz development profile.
use std::time::Duration;

pub const TICK_HZ: u16 = 120;
/// Wall-clock guard for a bounded Console run, independent of simulation time.
pub const RUN_TIMEOUT: Duration = Duration::from_secs(60);

/// First elapsed nanosecond at which a zero-based Game frame is due.
/// Round the full interval up, not each period. Even u32::MAX fits in u64 here.
pub fn tick_deadline_ns(frame: u32) -> u64 {
    ((u64::from(frame) + 1) * 1_000_000_000).div_ceil(u64::from(TICK_HZ))
}

#[derive(Default)]
pub struct FixedClock {
    next: u64,
    due: u64,
}

impl FixedClock {
    /// Count full ticks since the monotonic origin, without rounding the
    /// period. Do at most `budget` updates per dispatch and retain the rest.
    /// Return false from `step` if the current tick cannot advance (e.g.
    /// waiting for input); that same tick is retried at the next dispatch.
    pub fn run_due(
        &mut self,
        elapsed: Duration,
        budget: u16,
        mut step: impl FnMut(u64) -> bool,
    ) -> u16 {
        self.try_run_due(elapsed, budget, |tick| {
            Ok::<_, std::convert::Infallible>(step(tick))
        })
        .unwrap()
    }

    /// As in `run_due`, `Ok(false)` is a stall before applying the tick.
    /// An error aborts the dispatch without consuming the failed tick.
    /// The caller must discard the game or restore state before retrying.
    pub fn try_run_due<E>(
        &mut self,
        elapsed: Duration,
        budget: u16,
        mut step: impl FnMut(u64) -> Result<bool, E>,
    ) -> Result<u16, E> {
        let due = elapsed.as_nanos() * u128::from(TICK_HZ) / 1_000_000_000;
        self.due = self.due.max(u64::try_from(due).unwrap_or(u64::MAX));
        let mut ran = 0;
        while ran < budget && self.next < self.due && step(self.next)? {
            self.next += 1;
            ran += 1;
        }
        Ok(ran)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_error_stops_catch_up() -> mlua::Result<()> {
        use crate::host::{HostVm, Profile};

        let vm = HostVm::fixture(Profile::Game, false)?;
        let update = vm.run(|lua| {
            lua.load(
                "local n = 0; return function() n += 1; if n == 3 then error('update failed') end end",
            )
            .eval::<mlua::Function>()
        })?;
        let mut clock = FixedClock::default();
        let mut attempted = Vec::new();
        let result = clock.try_run_due(Duration::from_millis(50), 6, |tick| {
            attempted.push(tick);
            vm.run(|_| update.call::<()>(())).map(|()| true)
        });
        assert!(result.unwrap_err().to_string().contains("update failed"));
        assert_eq!(attempted, [0, 1, 2]);
        assert_eq!(clock.next, 2);
        Ok(())
    }

    #[test]
    fn late_wake_retains_overdue_deadlines_until_caught_up() {
        let mut clock = FixedClock::default();
        let deadline = |clock: &FixedClock| tick_deadline_ns(clock.next as u32);
        assert_eq!(deadline(&clock), 8_333_334);
        let late = Duration::from_millis(25);
        assert_eq!(clock.run_due(late, 1, |_| true), 1);
        assert_eq!(deadline(&clock), 16_666_667);
        assert_eq!(clock.run_due(late, 8, |_| false), 0);
        assert_eq!(deadline(&clock), 16_666_667);
        assert_eq!(clock.run_due(late, 1, |_| true), 1);
        assert_eq!(deadline(&clock), 25_000_000);
        assert_eq!(clock.run_due(late, 8, |_| true), 1);
        assert_eq!(deadline(&clock), 33_333_334);
    }

    #[test]
    fn irregular_frames_retain_ticks_and_retry_stalled_input() {
        let mut clock = FixedClock::default();
        let mut ticks = Vec::new();
        for (ns, budget, blocked, expected) in [
            (8_333_333, 2, false, 0),
            (8_333_334, 2, false, 1),
            (50_000_000, 2, false, 2),
            (50_000_000, 2, true, 0),
            (50_000_000, 2, false, 2),
            (50_000_000, 2, false, 1),
        ] {
            let ran = clock.run_due(Duration::from_nanos(ns), budget, |tick| {
                if blocked {
                    assert_eq!(tick, 3);
                    return false;
                }
                ticks.push(tick);
                true
            });
            assert_eq!(ran, expected);
        }
        assert_eq!(ticks, [0, 1, 2, 3, 4, 5]);
    }
}

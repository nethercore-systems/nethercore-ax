//! Fixed-tick pacing for the 120 Hz development profile.
use std::time::Duration;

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
        let due = elapsed.as_nanos() * 120 / 1_000_000_000;
        self.due = self.due.max(u64::try_from(due).unwrap_or(u64::MAX));
        let mut ran = 0;
        while ran < budget && self.next < self.due && step(self.next) {
            self.next += 1;
            ran += 1;
        }
        ran
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

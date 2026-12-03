use mlua::{Error, Lua, Result, StdLib, VmState};
use std::{
    cell::Cell,
    fmt,
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Work,
    Memory,
    HostTimeout,
}

impl fmt::Display for Stop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Work => "VM work budget exhausted",
            Self::Memory => "VM memory budget exhausted",
            Self::HostTimeout => "fatal host timeout (no game result)",
        })
    }
}
impl std::error::Error for Stop {}

#[derive(Default)]
struct Meter {
    remaining: Cell<u32>,
    deadline: Cell<Option<Instant>>,
    stopped: Cell<Option<Stop>>,
}

impl Meter {
    fn stop(&self, reason: Stop) -> Error {
        self.stopped.set(Some(reason));
        Error::external(reason)
    }
}

pub struct GameVm {
    pub lua: Lua,
    meter: Rc<Meter>,
    work: u32,
    watchdog: Duration,
}

impl GameVm {
    pub fn fixture() -> Result<Self> {
        // Experimental fixture settings, not AX machine limits.
        Self::new(2 << 20, 10_000, Duration::from_secs(5))
    }

    fn new(bytes: usize, work: u32, watchdog: Duration) -> Result<Self> {
        let lua = Lua::new_with(StdLib::MATH, Default::default())?;
        if bytes < lua.used_memory() {
            return Err(Error::external(Stop::Memory));
        }
        lua.set_memory_limit(bytes)?;
        lua.gc_stop();
        let meter = Rc::<Meter>::default();
        let hook = Rc::clone(&meter);
        lua.set_interrupt(move |_| {
            if let Some(deadline) = hook.deadline.get() {
                if Instant::now() >= deadline {
                    return Err(hook.stop(Stop::HostTimeout));
                }
                let left = hook
                    .remaining
                    .get()
                    .checked_sub(1)
                    .ok_or_else(|| hook.stop(Stop::Work))?;
                hook.remaining.set(left);
            }
            Ok(VmState::Continue)
        });
        Ok(Self {
            lua,
            meter,
            work,
            watchdog,
        })
    }

    pub fn run<T>(&self, call: impl FnOnce() -> Result<T>) -> Result<T> {
        if let Some(reason) = self.meter.stopped.get() {
            return Err(Error::external(reason));
        }
        let deadline = Instant::now() + self.watchdog;
        self.meter.remaining.set(self.work);
        self.meter.deadline.set(Some(deadline));
        let result = call();
        self.meter.deadline.set(None);
        // Collect at a fixed boundary, not on a machine-dependent pacing schedule.
        let result = result.and_then(|value| {
            self.lua.gc_collect()?;
            self.lua.gc_stop();
            Ok(value)
        });
        // Native work may finish without another interpreter interrupt.
        if Instant::now() >= deadline {
            return Err(self.meter.stop(Stop::HostTimeout));
        }
        if let Some(reason) = self.meter.stopped.get() {
            return Err(Error::external(reason));
        }
        match result {
            Err(err)
                if std::iter::successors(Some(&err), |e| e.parent())
                    .any(|e| matches!(e, Error::MemoryError(_))) =>
            {
                Err(self.meter.stop(Stop::Memory))
            }
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_allowance_resets_only_at_host_entry() -> Result<()> {
        let vm = GameVm::new(2 << 20, 100, Duration::from_secs(5))?;
        let f = vm.lua.load("for i = 1, 60 do end").into_function()?;
        for _ in 0..3 {
            vm.run(|| f.call::<()>(()))?;
        }
        let error = vm
            .run(|| {
                f.call::<()>(())?;
                f.call::<()>(())
            })
            .unwrap_err();
        assert_eq!(error.downcast_ref(), Some(&Stop::Work));
        assert_eq!(
            vm.run(|| Ok(())).unwrap_err().downcast_ref(),
            Some(&Stop::Work)
        );
        Ok(())
    }

    #[test]
    fn aggregate_heap_boundary() -> Result<()> {
        let pair = |vm: &GameVm| -> Result<usize> {
            let _first = vm.lua.create_buffer_with_capacity(64 << 10)?;
            let _second = vm.lua.create_buffer_with_capacity(64 << 10)?;
            Ok(vm.lua.used_memory())
        };
        let peak = pair(&GameVm::fixture()?)?;
        for bytes in [peak, peak - 1, peak - 1, peak] {
            let vm = GameVm::new(bytes, 100, Duration::from_secs(5))?;
            let result = vm.run(|| pair(&vm));
            if bytes == peak {
                assert_eq!(result?, peak);
            } else {
                let error = result.unwrap_err();
                assert_eq!(error.downcast_ref(), Some(&Stop::Memory), "{error}");
                assert_eq!(
                    vm.run(|| Ok(())).unwrap_err().downcast_ref(),
                    Some(&Stop::Memory)
                );
            }
        }
        Ok(())
    }

    #[test]
    fn stop_latency() -> Result<()> {
        for native in [false, true] {
            let mut worst = Duration::ZERO;
            for _ in 0..16 {
                let vm = GameVm::new(2 << 20, u32::MAX, Duration::from_millis(2))?;
                // Test-only bounded host call: no interpreter interrupt during the call.
                let f = if native {
                    vm.lua.create_function(|_, ()| {
                        std::thread::sleep(Duration::from_millis(8));
                        Ok(())
                    })?
                } else {
                    vm.lua.load("for i = 1, 100000000 do end").into_function()?
                };
                let mut cutoff = None;
                let error = vm
                    .run(|| {
                        cutoff = vm.meter.deadline.get();
                        f.call::<()>(())
                    })
                    .unwrap_err();
                worst = worst.max(cutoff.unwrap().elapsed());
                assert_eq!(error.downcast_ref(), Some(&Stop::HostTimeout));
                assert_eq!(
                    vm.run(|| Ok(())).unwrap_err().downcast_ref(),
                    Some(&Stop::HostTimeout)
                );
            }
            eprintln!("watchdog deadline to host return: native={native}, n=16, max={worst:?}");
        }
        Ok(())
    }
}

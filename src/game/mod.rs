//! Fixed authority for an already admitted Game entry. The caller owns input history;
//! this component applies its ordered work, not its transport or presentation.
mod contract;
mod source;
mod vm;
pub use source::check_source;

use crate::{Step, cartridge::Manifest, scheduler::FixedClock};
pub use contract::{Context, Outcome, OutcomeKind};
use ggrs::{Frame, GgrsError, GgrsRequest, InputStatus};
use std::time::Duration;
use vm::{Image, Vm};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchResult {
    pub tick: Frame,
    pub outcome: Outcome,
}

pub struct Checkpoint {
    frame: Frame,
    image: Image,
    candidate: Option<MatchResult>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    Live,
    OfflineReplay,
}

struct Authority {
    vm: Vm,
    slots: usize,
    frame: Frame,
    confirmed: Frame,
    candidate: Option<MatchResult>,
    final_result: Option<MatchResult>,
}

pub struct Game {
    clock: FixedClock,
    state: Authority,
    delivery: Delivery,
    stopped: bool,
}

impl Game {
    /// `entry` is admitted compiler input, not untrusted bytecode or a packaged ROM.
    pub fn start(
        manifest: &Manifest<'_>,
        context: Context,
        entry: &str,
        delivery: Delivery,
    ) -> Result<Self, String> {
        contract::validate(manifest, &context)?;
        check_source(entry).map_err(|e| e.to_string())?;
        Ok(Self {
            clock: FixedClock::default(),
            state: Authority {
                vm: Vm::new(entry, &context)?,
                slots: context.teams.len(),
                frame: 0,
                confirmed: -1,
                candidate: None,
                final_result: None,
            },
            delivery,
            stopped: false,
        })
    }

    /// Next logical tick. A stall or a correction-only batch does not consume it.
    pub fn frame(&self) -> Frame {
        self.state.frame
    }
    pub fn confirmed_result(&self) -> Option<&MatchResult> {
        self.state.final_result.as_ref()
    }

    /// Supply one `InputSession::step` batch per due forward tick. Live results leave
    /// only after the entire batch succeeds. Offline replay exposes them locally only.
    pub fn dispatch(
        &mut self,
        elapsed: Duration,
        budget: u16,
        mut supply: impl FnMut(Frame) -> Result<Step<Checkpoint>, GgrsError>,
        mut publish: impl FnMut(&MatchResult),
    ) -> Result<u16, String> {
        if self.stopped {
            return Err("Game instance stopped".into());
        }
        let result = self.clock.try_run_due(elapsed, budget, |tick| {
            let frame = self.state.frame;
            debug_assert_eq!(frame as u64, tick);
            let step = match supply(frame) {
                Ok(step) => step,
                Err(GgrsError::NotSynchronized | GgrsError::PredictionThreshold) => {
                    return Ok(false);
                }
                Err(err) => return Err(err.to_string()),
            };
            if let Some(result) = self.state.apply(step)?
                && self.delivery == Delivery::Live
            {
                publish(result);
            }
            Ok(self.state.frame > frame)
        });
        self.stopped = result.is_err();
        result
    }
}

impl Authority {
    fn apply(
        &mut self,
        (requests, confirmed): Step<Checkpoint>,
    ) -> Result<Option<&MatchResult>, String> {
        let forward = self.frame;
        if confirmed < self.confirmed {
            return Err("regressing confirmation".into());
        }
        for request in requests {
            match request {
                GgrsRequest::SaveGameState { cell, frame } => {
                    if frame != self.frame {
                        return Err("save frame mismatch".into());
                    }
                    cell.save(
                        frame,
                        Some(Checkpoint {
                            frame,
                            image: self.vm.save(),
                            candidate: self.candidate.clone(),
                        }),
                        None,
                    );
                }
                GgrsRequest::LoadGameState { cell, frame } => {
                    if frame <= self.confirmed || frame > self.frame {
                        return Err("load outside unconfirmed history".into());
                    }
                    let snapshot = cell.data().ok_or("missing checkpoint")?;
                    if snapshot.frame != frame {
                        return Err("load frame mismatch".into());
                    }
                    self.vm.restore(&snapshot.image)?;
                    self.frame = frame;
                    self.candidate = snapshot.candidate.clone();
                }
                GgrsRequest::AdvanceFrame { inputs } => {
                    if self.frame > forward {
                        return Err("more than one forward tick in step".into());
                    }
                    if inputs.len() != self.slots
                        || inputs.iter().any(|(_, s)| *s == InputStatus::Disconnected)
                    {
                        return Err("invalid input roster or session lost".into());
                    }
                    let next = self.frame.checked_add(1).ok_or("tick overflow")?;
                    let samples = inputs.into_iter().map(|(s, _)| s).collect::<Vec<_>>();
                    if let Some(outcome) = self.vm.update(&samples)?
                        && self.candidate.is_none()
                    {
                        self.candidate = Some(MatchResult {
                            tick: self.frame,
                            outcome,
                        });
                    }
                    self.frame = next;
                }
            }
        }
        if self.frame < forward || confirmed >= self.frame {
            return Err("incomplete replay or confirmation beyond simulation".into());
        }
        self.confirmed = confirmed;
        if self.final_result.is_none()
            && let Some(candidate) = &self.candidate
            && candidate.tick <= confirmed
        {
            self.final_result = Some(candidate.clone());
            return Ok(self.final_result.as_ref());
        }
        Ok(None)
    }
}

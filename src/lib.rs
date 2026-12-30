//! First-playable host input policy. This fixture layout is not the cartridge ABI or wire format.
pub mod cartridge;
mod collision;
pub mod game;
pub mod host;
pub mod input;
pub mod peer;
pub mod save_slot;
pub mod scheduler;
use ggrs::{
    Config, Frame, GgrsError, GgrsEvent, GgrsRequest, InputPredictor, NonBlockingSocket,
    P2PSession, PlayerType, SessionBuilder, SessionState,
};
pub use input::ActionSample as Sample;
use input::{ActionSchema, MAX_SLOTS};
use std::marker::PhantomData;

pub const MAX_PREDICTION: usize = 18;
/// Ticks added to each local input before the simulation consumes it.
pub const INPUT_DELAY: usize = 0;

pub struct Ax<S>(PhantomData<S>);
impl<S: 'static> Config for Ax<S> {
    type Input = Sample;
    type InputPredictor = Self;
    type State = S;
    type Address = u8;
}
impl<S> InputPredictor<Sample> for Ax<S> {
    fn predict(last: Sample) -> Sample {
        Sample {
            buttons: input::DigitalSample {
                held: last.buttons.held,
                ..Default::default()
            },
            scalars: last.scalars,
            vectors: last.vectors,
            ..Sample::default()
        }
    }
}

/// Ordered host work and the last tick confirmed after that work is applied.
pub type Step<S> = (Vec<GgrsRequest<Ax<S>>>, Frame);

pub struct InputSession<S: 'static> {
    session: P2PSession<Ax<S>>,
    local: Vec<usize>,
    schema: ActionSchema,
    // Only the current local samples: retries may not overwrite them while waiting.
    pending: Vec<Sample>,
    lost: bool,
}
fn invalid(info: &str) -> GgrsError {
    GgrsError::InvalidRequest { info: info.into() }
}

impl<S: 'static> InputSession<S> {
    /// The roster is in stable slot order. Only trusted in-process transports are qualified here.
    pub fn new(
        roster: &[PlayerType<u8>],
        window: usize,
        schema: ActionSchema,
        transport: impl NonBlockingSocket<u8> + 'static,
    ) -> Result<Self, GgrsError> {
        if !(1..=MAX_SLOTS).contains(&roster.len())
            || !roster.contains(&PlayerType::Local)
            || roster.iter().any(|p| matches!(p, PlayerType::Spectator(_)))
        {
            return Err(invalid(
                "expected 1–16 player slots, including a local seat",
            ));
        }
        if !(1..=MAX_PREDICTION).contains(&window) {
            return Err(invalid(&format!(
                "prediction window must be 1–{MAX_PREDICTION} ticks"
            )));
        }
        let mut builder = SessionBuilder::new()
            .with_num_players(roster.len())?
            .with_fps(usize::from(scheduler::TICK_HZ))?
            .with_input_delay(INPUT_DELAY)
            // Both GGRS endpoints live in this process. Loading a cart or waiting
            // for a real peer can outlast GGRS's default two seconds. Console
            // owns the run deadline and the shorter network wait.
            .with_disconnect_timeout(scheduler::RUN_TIMEOUT)
            .with_max_prediction_window(window);
        for (slot, &player) in roster.iter().enumerate() {
            builder = builder.add_player(player, slot)?;
        }
        let session = builder.start_p2p_session(transport)?;
        let mut local = session.local_player_handles();
        local.sort_unstable();
        Ok(Self {
            pending: Vec::with_capacity(local.len()),
            local,
            session,
            schema,
            lost: false,
        })
    }
    pub fn tick(&self) -> Frame {
        self.session.current_frame()
    }
    /// One-based Game slots in the same order as the local input row.
    pub fn local_slots(&self) -> impl ExactSizeIterator<Item = u8> + '_ {
        self.local.iter().map(|&handle| (handle + 1) as u8)
    }
    pub fn poll(&mut self) -> Result<SessionState, GgrsError> {
        self.session.poll_remote_clients();
        self.check_connection()?;
        Ok(self.session.current_state())
    }
    fn check_connection(&mut self) -> Result<(), GgrsError> {
        self.lost |= self
            .session
            .events()
            .any(|e| matches!(e, GgrsEvent::Disconnected { .. }));
        if self.lost {
            Err(invalid("input session disconnected"))
        } else {
            Ok(())
        }
    }
    /// Supply the current tick's local samples in ascending local-slot order. On a stall, retry
    /// unchanged. Apply *all* returned requests in order before publishing confirmation.
    /// The batch frontier can guide checkpoint retention during replay.
    pub fn step(
        &mut self,
        tick: Frame,
        schema: &ActionSchema,
        samples: &[Sample],
    ) -> Result<Step<S>, GgrsError> {
        if self.lost {
            return Err(invalid("input session disconnected"));
        }
        if tick != self.tick() {
            return Err(invalid("expected the current tick"));
        }
        self.schema
            .validate_tick(schema, self.local.len(), samples)
            .map_err(|e| invalid(&e.to_string()))?;
        // Startup can pause after synchronization. Collect a disconnect before
        // GGRS can request a rollback to frame zero on its first advance.
        if tick == 0 && self.poll()? != SessionState::Running {
            return Err(GgrsError::NotSynchronized);
        }
        if self.pending.is_empty() {
            for (&slot, &sample) in self.local.iter().zip(samples) {
                self.session.add_local_input(slot, sample)?;
            }
            self.pending.extend_from_slice(samples);
        } else if self.pending != samples {
            return Err(invalid("conflicting input for pending tick"));
        }
        let requests = self.session.advance_frame()?;
        self.check_connection()?;
        if self.tick() != tick {
            self.pending.clear();
        }
        let confirmed = self.session.confirmed_frame().min(self.tick() - 1);
        Ok((requests, confirmed))
    }
}

#[test]
fn ax_compile_worker() {
    game::init_test_compiler(|_, _| {});
}

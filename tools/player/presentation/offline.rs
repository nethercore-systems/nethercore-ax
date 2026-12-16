//! One live local installation. No recording files, transport or tick deadline.
use super::{
    Budgets, EventLoop, Failure, Generation, Host, Instant, Path, Proof, Result, StaticMesh,
};
use crate::{
    ActionSchema, Checkpoint, Game, InputSession, LocalOnly, MAX_STALLS, PlayerType, WINDOW,
    local::Seats, reserve_views,
};
use std::time::Duration;
use winit::platform::run_on_demand::EventLoopExtRunOnDemand;

#[cfg(test)]
mod tests;

pub(super) struct Offline {
    pub(super) reset: bool,
    pub(super) game: Game,
    history: InputSession<Checkpoint>,
    schema: ActionSchema,
}

impl Offline {
    fn new(game: Game, schema: ActionSchema) -> Result<Self> {
        let history = InputSession::new(&[PlayerType::Local; 2], WINDOW, schema.clone(), LocalOnly)
            .map_err(|_| Failure::host("session_failed", "game"))?;
        Ok(Self {
            reset: false,
            game,
            history,
            schema,
        })
    }
    pub(super) fn advance<Id: Copy + Eq>(
        &mut self,
        elapsed: Duration,
        seats: &mut Seats<Id>,
    ) -> Result<()> {
        self.game.dispatch_checked(
            elapsed,
            8,
            |frame| self.history.step(frame, &self.schema, seats.row(frame)?),
            |_| {},
        )?;
        if self.game.work().stalls >= MAX_STALLS {
            return Err(Failure::host("stall_limit", "game"));
        }
        Ok(())
    }
}

pub fn play(
    events: &mut EventLoop<()>,
    asset: StaticMesh<'_>,
    budgets: &Budgets,
    mut game: Game,
    schema: ActionSchema,
) -> Result<bool> {
    let seats = Seats::new(&schema, 2, 0)?;
    let _charge = reserve_views(budgets, 2)?;
    let generation = Generation::default();
    let mut frames = [generation.record(-1, game.draw(&[Some(1), Some(2)])?)];
    let mut artifacts = Vec::new();
    let mut host = Host::new(
        asset,
        budgets,
        generation,
        &mut frames,
        Proof {
            check: false,
            dir: Path::new(""),
            artifacts: &mut artifacts,
        },
    );
    host.offline = Some(Offline::new(game, schema)?);
    host.local = Some((Instant::now(), seats));
    events
        .run_app_on_demand(&mut host)
        .map_err(|_| super::unsupported("event_loop"))?;
    if let Some(error) = host.failure {
        return Err(error);
    }
    let (_, _, scene) = host
        .active
        .as_ref()
        .ok_or_else(|| super::fault("no_window"))?;
    scene.drain()?;
    Ok(host.offline.unwrap().reset)
}

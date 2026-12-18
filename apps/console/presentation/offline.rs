//! One desktop installation per play. Return to the same System event loop.
use super::{Budgets, EventLoop, Failure, Generation, Host, Instant, Path, Proof, Result, Rom};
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
    pub(super) locals: Vec<Option<u8>>,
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
            locals: history.local_slots().map(Some).collect(),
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
    asset: &Rom<'_>,
    budgets: &Budgets,
    game: Game,
    schema: ActionSchema,
) -> Result<bool> {
    let seats = Seats::new(&schema, 2, 0)?;
    let mut offline = Offline::new(game, schema)?;
    let _charge = reserve_views(budgets, offline.locals.len())?;
    let generation = Generation::default();
    let mut frames = [generation.record(-1, offline.game.draw(&offline.locals)?)];
    install(
        events,
        asset,
        budgets,
        generation,
        &mut frames,
        seats,
        (Some(offline), None),
    )
}

pub(super) type Views = (Option<crate::View>, Option<crate::View>, bool);
type Step<'a> = dyn FnMut(&crate::Sample) -> Result<Views> + 'a;

pub(crate) struct Peer<'a> {
    pub slot: u8,
    pub schema: &'a ActionSchema,
    pub ticks: u16,
    pub samples: &'a [crate::Sample],
    pub step: Box<Step<'a>>,
}

#[derive(PartialEq)]
pub(super) enum Paint {
    Yield,
    Request,
    Required,
}

// None continues this pump; on return, tell the window whether to redraw.
fn redraw(tick: i32, elapsed: Duration, spent: Duration, required: bool) -> Option<Paint> {
    // Anchor the eight-tick bound to committed ticks, not pump starts: a
    // blocking exchange may yield for input dispatch several times in a row.
    if required {
        Some(Paint::Required)
    } else if tick % 8 == 7 || !crate::tick_wait(tick + 1, elapsed).is_zero() {
        Some(Paint::Request)
    } else {
        (spent >= Duration::from_nanos(crate::tick_deadline_ns(2))).then_some(Paint::Yield)
    }
}

impl Peer<'_> {
    // Same eight-tick ceiling as offline. Use the already committed frame as
    // cursor; never predict more elapsed time while a peer exchange blocks.
    pub(super) fn advance<Id: Copy + Eq>(
        &mut self,
        first: i32,
        elapsed: Duration,
        seats: &mut Seats<Id>,
    ) -> Result<(i32, Views, Paint)> {
        let start = Instant::now();
        let mut tick = first;
        loop {
            let sample = if self.samples.is_empty() {
                &seats.row(tick).map_err(|_| super::fault("local_input"))?[0]
            } else {
                &self.samples[tick as usize]
            };
            let step = (self.step)(sample)?;
            let last = tick + 1 == i32::from(self.ticks);
            if let Some(draw) = redraw(
                tick,
                elapsed,
                start.elapsed(),
                last || step.2 || step.0.is_some(),
            ) {
                return Ok((tick, step, draw));
            }
            tick += 1;
        }
    }
}

pub(crate) fn peer(
    events: &mut EventLoop<()>,
    asset: &Rom<'_>,
    budgets: &Budgets,
    initial: Vec<crate::View>,
    peer: Peer<'_>,
) -> Result<()> {
    let seats = Seats::peer(peer.schema)?;
    let generation = Generation::default();
    let mut frames = [generation.record(-1, initial)];
    install(
        events,
        asset,
        budgets,
        generation,
        &mut frames,
        seats,
        (None, Some(peer)),
    )
    .map(|_| ())
}

fn install<'a>(
    events: &mut EventLoop<()>,
    asset: &'a Rom<'a>,
    budgets: &'a Budgets,
    generation: Generation,
    frames: &mut [super::Recording],
    seats: Seats,
    (offline, peer): (Option<Offline>, Option<Peer<'_>>),
) -> Result<bool> {
    let mut artifacts = Vec::new();
    let mut host = Host::new(
        asset,
        budgets,
        generation,
        frames,
        Proof {
            check: false,
            dir: Path::new(""),
            artifacts: &mut artifacts,
        },
    );
    host.offline = offline;
    host.display.required = peer.is_some();
    host.peer = peer;
    host.local = Some((Instant::now(), seats));
    events
        .run_app_on_demand(&mut host)
        .map_err(|_| super::unsupported("event_loop"))?;
    if let Some((_, _, scene)) = &host.active {
        scene.drain()?;
    }
    if let Some(error) = host.failure {
        return Err(error);
    }
    if let Some(peer) = host.peer {
        if !host.display.finished(&host.frames[0], peer.ticks) {
            return Err(Failure::host("window_closed", "peer"));
        }
        return Ok(false);
    }
    host.active
        .as_ref()
        .ok_or_else(|| super::fault("no_window"))?;
    Ok(host.offline.unwrap().reset)
}

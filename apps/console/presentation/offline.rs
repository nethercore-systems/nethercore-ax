//! One desktop installation per play. Return to the same System event loop.
use super::{Artwork, Budgets, EventLoop, Failure, Generation, Host, Instant, Path, Proof, Result};
use crate::{
    ActionSchema, Checkpoint, CheckpointPolicy, Game, InputSession, MAX_STALLS, WINDOW,
    direct::{Inspection, PeerFrame},
    local::Seats,
    local_history,
};
use std::time::Duration;
use winit::platform::run_on_demand::EventLoopExtRunOnDemand;

#[cfg(test)]
mod tests;

// Input timestamps, fixed steps and the live test watchdog use the same
// pause interval. Move the origin only on resume so fractional ticks and
// work due before the pause survive, including across a window resize.
#[derive(Default)]
pub(super) struct Pause {
    since: Option<Instant>,
    spent: Duration,
}

impl Pause {
    pub(super) fn active(&self) -> bool {
        self.since.is_some()
    }

    pub(super) fn input_time(&self, now: Instant) -> Instant {
        self.since.unwrap_or(now)
    }

    pub(super) fn duration(&self, now: Instant) -> Duration {
        self.spent + now.duration_since(self.input_time(now))
    }

    pub(super) fn set(
        &mut self,
        paused: bool,
        origin: &mut Instant,
        now: Instant,
        sound: Option<&crate::audio::Playback>,
    ) {
        if self.active() == paused {
            return;
        }
        if let Some(start) = self.since.take() {
            let duration = now.duration_since(start);
            self.spent += duration;
            *origin += duration;
        } else {
            self.since = Some(now);
        }
        if let Some(sound) = sound {
            sound.set_paused(paused);
        }
    }
}

pub(super) struct Offline<'a> {
    progress: Option<crate::launcher::progress::Sink>,
    sound: Option<crate::audio::Output<'a>>,
    pub(super) reset: bool,
    pub(super) game: Game,
    pub(super) locals: Vec<Option<u8>>,
    history: InputSession<Checkpoint>,
    schema: ActionSchema,
}

impl Offline<'_> {
    fn new(game: Game, schema: ActionSchema, slots: usize) -> Result<Self> {
        let history = local_history(&schema, slots, WINDOW)?;
        Ok(Self {
            progress: None,
            sound: None,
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
    ) -> Result<Duration> {
        // Input events can wake the window early. Poll controllers only for
        // due work, using the observation time even when catching up.
        let wait = crate::tick_wait(self.game.frame(), elapsed);
        if !wait.is_zero() {
            return Ok(wait);
        }
        seats.poll_pads(elapsed.as_nanos() as u64)?;
        self.game
            .dispatch_effects(
                elapsed,
                8,
                |frame| self.history.step(frame, &self.schema, seats.row(frame)?),
                |_| {},
                |tick| {
                    if let Some(output) = self.sound.as_mut() {
                        output.tick(tick)
                    }
                },
                |effect| {
                    if let Some(progress) = &self.progress {
                        progress.submit(effect);
                    }
                },
            )
            .map_err(|fault| Failure::from(fault).phase("update").at(self.game.frame()))?;
        if self.game.work().stalls >= MAX_STALLS {
            return Err(Failure::host("stall_limit", "game")
                .phase("update")
                .at(self.game.frame()));
        }
        Ok(crate::tick_wait(self.game.frame(), elapsed))
    }
}

pub fn play(
    events: &mut EventLoop<()>,
    media: (ax_core::cartridge::SoundBank<'_>, Artwork),
    budgets: &Budgets,
    (game, schema): (Game, ActionSchema),
    slots: usize,
    player: crate::video::Player<'_>,
    presented: &mut bool,
) -> Result<bool> {
    let players: Vec<_> = (1..=slots as u8).collect();
    let seats = Seats::live(&schema, &players, player.controls, true)?;
    let (audio, mut art) = media;
    let mut offline = Offline::new(game, schema, slots)?;
    offline
        .game
        .set_checkpoint_policy(CheckpointPolicy::RollbackOnly);
    offline.progress = player.progress;
    offline.game.set_binding_labels(seats.labels(&players));
    offline.sound = crate::audio::Output::new(
        &audio,
        budgets,
        offline.locals.first().copied().flatten(),
        crate::audio::Route::Live,
    )?;
    let playback = offline
        .sound
        .as_ref()
        .and_then(crate::audio::Output::playback);
    install(
        events,
        &mut art,
        budgets,
        (seats, player.live),
        Some((offline, presented)),
        None,
        playback,
    )
}

#[derive(Default, serde::Serialize)]
pub(crate) struct WindowWork {
    pub(super) recordings: u64,
    pub(super) draws: u64,
    submissions: u64,
}

// The actual displayed tick can be the last one again after correction.
type Step<'a> = dyn FnMut(PeerFrame<'_>) -> Result<Option<(i32, Inspection)>> + 'a;

pub(crate) struct Peer<'a> {
    pub work: &'a mut WindowWork,
    pub ready_route: Option<&'static str>,
    pub roster: &'a [String],
    pub slots: &'a [u8],
    pub end_frame: Option<i32>,
    pub samples: &'a [crate::Sample],
    pub realign: &'a std::cell::Cell<Option<Instant>>,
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

// A blocked tick retries the same sealed row, but WinRT reports current
// state. Still sample once per elapsed input interval for later rows.
fn pad_read_due(last: &mut Option<u64>, ns: u64) -> bool {
    let tick = ax_core::input::tick_at(ns, crate::TICK_HZ);
    last.replace(tick) != Some(tick)
}

impl Peer<'_> {
    // Keep the last committed tick when the next tick in a catch-up burst
    // has to wait. Seats::row retains that tick's exact sample for the retry.
    pub(super) fn advance<Id: Copy + Eq>(
        &mut self,
        first: i32,
        elapsed: Duration,
        seats: &mut Seats<Id>,
        last_pad_tick: &mut Option<u64>,
    ) -> Result<Option<(i32, Inspection, Paint)>> {
        let start = Instant::now();
        let ns = elapsed.as_nanos() as u64;
        if self.samples.is_empty() && pad_read_due(last_pad_tick, ns) {
            seats.poll_pads(ns)?;
        }
        let mut tick = first;
        let mut latest = None;
        loop {
            let sample = if self.samples.is_empty() {
                seats.row(tick).map_err(|_| super::fault("local_input"))?
            } else {
                let width = self.slots.len();
                let start = tick as usize * width;
                &self.samples[start..start + width]
            };
            let Some((shown, step)) = (self.step)(PeerFrame::Tick(sample))? else {
                return Ok(latest);
            };
            if shown != tick {
                debug_assert_eq!(shown, tick - 1);
                return Ok(Some((shown, step, Paint::Request)));
            }
            let last = Some(tick + 1) == self.end_frame;
            let required = last || step != Inspection::Ordinary;
            // Stop this burst before the next sample, without forcing a
            // minimized window to present an ordinary frame.
            if !required && self.realign.get().is_some() {
                return Ok(Some((tick, step, Paint::Request)));
            }
            if let Some(draw) = redraw(tick, elapsed, start.elapsed(), required) {
                return Ok(Some((tick, step, draw)));
            }
            latest = Some((tick, step, Paint::Request));
            tick += 1;
        }
    }
}

pub(crate) fn peer(
    events: &mut EventLoop<()>,
    asset: &mut Artwork,
    budgets: &Budgets,
    peer: Peer<'_>,
    playback: Option<crate::audio::Playback>,
    controls: (Seats, crate::video::Live),
) -> Result<()> {
    install(events, asset, budgets, controls, None, Some(peer), playback).map(|_| ())
}

fn install<'a>(
    events: &mut EventLoop<()>,
    asset: &'a mut Artwork,
    budgets: &'a Budgets,
    (mut seats, mut live): (Seats, crate::video::Live),
    offline: Option<(Offline<'a>, &mut bool)>,
    peer: Option<Peer<'_>>,
    playback: Option<crate::audio::Playback>,
) -> Result<bool> {
    let mut artifacts = Vec::new();
    let generation = Generation::default();
    let mut frames = [generation.pending()];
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
    if let Some(menu) = &mut live.menu {
        seats.enable_menu();
        if let Some(sound) = &playback {
            menu.attach_audio(sound.clone());
        }
    }
    host.live = Some(live);
    host.sound = playback;
    let (offline, presented) = offline.unzip();
    host.offline = offline;
    host.display.required = peer.is_some();
    host.peer = peer;
    host.local = Some((Instant::now(), seats));
    let result = events.run_app_on_demand(&mut host);
    // The final live submission can still own staging on reset, exit or failure.
    if let Some((_, _, scene)) = &host.active {
        // Live local submissions always present a surface. Capture this
        // before reporting a later event-loop, draw or drain failure.
        if let Some(presented) = presented {
            *presented = scene.submissions != 0;
        }
        scene.drain()?;
    }
    result.map_err(|_| super::unsupported("event_loop"))?;
    if let Some(error) = host.failure {
        return Err(error);
    }
    if let Some(peer) = host.peer {
        if !host.display.finished(&host.frames[0], peer.end_frame) {
            return Err(Failure::host("window_closed", "peer"));
        }
        if let Some((_, _, scene)) = &host.active {
            peer.work.submissions = scene.submissions;
        }
        return Ok(false);
    }
    host.active
        .as_ref()
        .ok_or_else(|| super::fault("no_window"))?;
    Ok(host.offline.unwrap().reset)
}

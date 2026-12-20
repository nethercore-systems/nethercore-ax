//! Two-owner development transport. Only validated #29 seat rows cross
//! into the in-process GGRS link; the remote input producer has no Game.
mod wire;

use super::*;
use ax_core::{
    MAX_PREDICTION,
    game::Context,
    input::MAX_SLOTS,
    peer::{Installation, Peers, Setup, TICK_PACKET},
};
use ggrs::SessionState;
use std::path::Path;
#[cfg(windows)]
pub(super) use wire::Invitation;
use wire::Phase;
pub(super) use wire::Wire;

const PREFIX: usize = 8;
const SYNC_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Sink {
    Rects,
    Disabled,
    Slow,
    Texture,
}

#[derive(Default, Serialize)]
pub(super) struct Receipt {
    slot: u8,
    agreed: bool,
    sent_bytes: usize,
    received_bytes: usize,
    queue_peak: usize,
    peak_unconfirmed: Frame,
    max_step_us: u128,
    elapsed_us: u128,
    publications: u32,
    initial: Vec<[i32; 5]>,
    prediction: Option<Prediction>,
    confirmed: Vec<Vec<[i32; 5]>>,
    trace_sha256: Option<String>,
    hud_trace: Option<HudTrace>,
}

#[derive(Serialize)]
struct Prediction {
    tick: Frame,
    confirmed: Option<Frame>,
    publications: u32,
    rects: Vec<[i32; 5]>,
}

#[derive(Serialize)]
struct HudTrace {
    rows: u16,
    quads: u32,
    sha256: String,
}

#[derive(Default)]
struct Trace {
    rects: Sha256,
    hud: Sha256,
    rows: u16,
    quads: u32,
}

impl Receipt {
    fn retained_bytes(&self) -> usize {
        let rects = self.initial.capacity()
            + self.prediction.as_ref().map_or(0, |p| p.rects.capacity())
            + self.confirmed.iter().map(Vec::capacity).sum::<usize>();
        self.confirmed.capacity() * size_of::<Vec<[i32; 5]>>() + rects * size_of::<[i32; 5]>()
    }

    fn predict(&mut self, tick: Frame, confirmed: Option<Frame>, view: View) {
        self.prediction = Some(Prediction {
            tick,
            confirmed,
            publications: self.publications,
            rects: view.rects,
        });
    }

    fn record(&mut self, trace: &mut Trace, view: View) {
        use ax_graphics::canvas::Image;

        // View serialization intentionally omits HUD. Frame the validated
        // commands in painter order, independent of Rust layout and GPU state.
        let mut word = |n: u32| trace.hud.update(n.to_le_bytes());
        let [width, height] = view.canvas.unwrap_or([0, 0]);
        word(width);
        word(height);
        word(view.hud.len() as u32);
        for quad in view.hud {
            match quad.image {
                Image::Sprite(id, src) => {
                    word(0);
                    word(id);
                    src.into_iter().for_each(&mut word);
                }
                Image::Glyph(font, code) => {
                    word(1);
                    word(font);
                    word(code);
                }
            }
            for n in quad.dst {
                word(n as u32);
            }
            word(quad.rgba);
            for n in quad.clip {
                word(n as u32);
            }
            trace.quads += 1;
        }
        trace.rows += 1;
        serde_json::to_writer(&mut trace.rects, &view.rects).unwrap();
        // Keep the same short diagnostic prefix for every recording.
        if self.confirmed.len() < PREFIX {
            self.confirmed.push(view.rects);
        }
    }
}

fn agree<'a>(
    wire: &mut Wire,
    setup: Setup<'a>,
    first_slot: u8,
    ticks: Option<u16>,
    late: Option<u16>,
) -> Result<(Peers<'a>, Option<u16>)> {
    // The field digests diagnose disagreement. Only #29 admits the offer.
    let mut offer = setup.offer().to_vec();
    let context = setup.context();
    let fields = [
        ("mode", json!(context.mode)),
        ("teams", json!(context.teams)),
        ("seed", json!(context.seed)),
        ("params", json!(context.params)),
    ];
    for (_, part) in &fields {
        offer.extend(Sha256::digest(serde_json::to_vec(part).unwrap()));
    }
    let length = offer.len();
    offer.extend(ticks.unwrap_or(0).to_le_bytes());
    offer.extend(late.unwrap_or(u16::MAX).to_le_bytes());
    let reply = wire.exchange(Phase::Offer, &offer, offer.len())?;
    let n = setup.offer().len();
    if reply[n..length] != offer[n..length] {
        let field = fields
            .into_iter()
            .zip(offer[n..].chunks_exact(32).zip(reply[n..].chunks_exact(32)))
            .find(|(_, (a, b))| a != b)
            .map_or("context", |((name, _), _)| name);
        return Err(Failure::input("incompatible_context", field));
    }
    // Zero is live input. A live seat can play against a recording, but
    // two recordings must end together. Bind Ready to the resolved length.
    let remote = u16::from_le_bytes(reply[length..length + 2].try_into().unwrap());
    if ticks.is_some_and(|t| remote != 0 && t != remote)
        || reply[length + 2..] != offer[length + 2..]
    {
        return Err(Failure::input("incompatible_context", "schedule"));
    }
    let ticks = ticks.or((remote != 0).then_some(remote));
    offer[length..length + 2].copy_from_slice(&ticks.unwrap_or(0).to_le_bytes());
    let peers = setup
        .agree(&[(wire.remote, &reply[..n])])
        .map_err(|_| Failure::input("incompatible_setup", "peer"))?;
    // Never enter Ready on a bad parent assignment, even with a matching
    // remote offer. Both owners must have the ticket for their first seat.
    if wire.slot != first_slot {
        return Err(Failure::input("invalid_ticket", "peer"));
    }
    wire.ready(Sha256::digest(&offer).into())?;
    wire.timeout = ticks.map(timed_run_timeout);
    Ok((peers, ticks))
}

#[cfg(windows)]
pub(super) fn prepare<'a>(
    budgets: &'a Budgets,
    context: &Context,
    file: std::fs::File,
    recording: Option<(&[u8], &[u8])>,
    late: Option<u16>,
    digest: [u8; 32],
    locals: Option<Vec<u8>>,
) -> Result<Round<'a>> {
    let setup = load(budgets, file, context)?;
    if setup.rom_sha256() != digest {
        return Err(Failure::input("changed_rom", "rom"));
    }

    let (ticks, samples) = if let Some((schema, bytes)) = recording {
        let source = input::schema_bytes(schema, setup.schema())?;
        let width = locals.as_ref().map_or(1, Vec::len);
        let ticks = u16::try_from(bytes.len() / Sample::BYTE_LEN / width)
            .ok()
            .filter(|n| (1..=SCRIPT_TICKS).contains(n))
            .ok_or_else(|| Failure::input("recording_length", "inputs"))?;
        (
            Some(ticks),
            input::decode(bytes, setup.schema(), &source, width, ticks)?.0,
        )
    } else {
        // Only the explicit delay demonstration needs a fixed live run.
        (late.map(|_| LIVE_TICKS), Vec::new())
    };
    if late.zip(ticks).is_some_and(|(t, n)| t >= n - 1) {
        return Err(Failure::input("late_range", "inputs"));
    }
    Ok(Round {
        installation: setup,
        locals,
        ticks,
        late,
        paced: samples.is_empty() && late.is_none(),
        samples,
    })
}

#[cfg(windows)]
pub(super) fn window(
    events: &mut winit::event_loop::EventLoop<()>,
    budgets: &Budgets,
    wire: Wire,
    round: Round<'_>,
) -> Result<Vec<String>> {
    let seats = crate::local::seat_names(round.locals.as_deref().unwrap_or(&[wire.slot]));
    let mut run = Run::default();
    play(
        &mut run,
        budgets,
        wire,
        round,
        Path::new(""),
        Sink::Rects,
        Some(events),
    )?;
    Ok(report(run, seats))
}
#[cfg(windows)]
fn report(run: Run<'_>, seats: String) -> Vec<String> {
    let peer = run.peer.unwrap();
    let hud = peer.hud_trace.unwrap();
    let timing = format!(
        "Confirmed ticks: {}   Rollback depth: {}",
        hud.rows, run.work.max_depth
    );
    let mut lines = if seats.len() + 3 + timing.len() <= 56 {
        vec![format!("{seats}   {timing}")]
    } else {
        vec![seats, timing]
    };
    if let Some(result) = run.result {
        let mut line = format!(
            "Tick {} {:?} {}",
            result.tick,
            result.outcome.kind,
            if result.outcome.teams { "team" } else { "seat" },
        );
        for (id, score) in result.outcome.values {
            let entry = format!("{id}:{score}");
            if line.len() + 1 + entry.len() > 56 {
                lines.push(line);
                line = entry;
            } else {
                line.push(' ');
                line.push_str(&entry);
            }
        }
        lines.push(line);
    }
    for (name, hash) in [
        ("HUD", hud.sha256),
        ("Rects", peer.trace_sha256.unwrap()),
        (
            "ROM",
            run.identity["rom_sha256"].as_str().unwrap().to_string(),
        ),
        (
            "Build",
            run.identity["player_sha256"].as_str().unwrap().to_string(),
        ),
    ] {
        lines.push(format!("{name:6} {}", &hash[..32]));
        lines.push(format!("       {}", &hash[32..]));
    }
    lines
}

fn history_error(_: GgrsError) -> Failure {
    Failure::host("peer_history", "peer")
}

// Only validated input goes to the state-free GGRS endpoint. It never
// executes Game. Its tick is also the next remote row we need on the wire.
struct Inputs<'a> {
    peers: Peers<'a>,
    producer: InputSession<()>,
    // Never sample or send a second local row for a stalled tick.
    sent: bool,
    missing: Option<Instant>,
}

impl Inputs<'_> {
    fn accept(&mut self, wire: &Wire, frame: Frame, bytes: &[u8]) -> Result<()> {
        let tick = self.producer.tick();
        let mut row = [Sample::default(); MAX_SLOTS];
        let width = self.producer.local_slots().len();
        // Wire checked the exact peer-specific length. A packet's samples
        // are consecutive times for one seat, never parallel players.
        for ((slot, packet), sample) in self
            .producer
            .local_slots()
            .zip(bytes.chunks_exact(TICK_PACKET))
            .zip(&mut row)
        {
            let batch = self
                .peers
                .receive(wire.remote, frame, packet)
                .map_err(|reason| Failure::input("peer_packet", "peer").detail(reason.into()))?;
            if batch.slot != slot || batch.first != tick {
                return Err(
                    Failure::input("peer_packet", "peer").detail("unexpected seat or tick".into())
                );
            }
            *sample = batch.samples()[0];
        }
        let (requests, _) = self
            .producer
            .step(tick, self.peers.schema(), &row[..width])
            .map_err(history_error)?;
        for request in requests {
            match request {
                GgrsRequest::SaveGameState { cell, frame } => cell.save(frame, Some(()), None),
                GgrsRequest::LoadGameState { cell, .. } => cell
                    .load()
                    .ok_or_else(|| Failure::host("peer_checkpoint", "peer"))?,
                GgrsRequest::AdvanceFrame { .. } => (),
            }
        }
        if self.producer.tick() != tick + 1 {
            return Err(Failure::host("peer_stall", "peer")
                .detail(format!("Input producer did not advance at tick {tick}.")));
        }
        Ok(())
    }

    fn exchange(&mut self, wire: &mut Wire, frame: Frame, packet: &[u8]) -> Result<bool> {
        let bytes = wire.exchange(
            Phase::Input,
            packet,
            self.producer.local_slots().len() * TICK_PACKET,
        )?;
        self.accept(wire, frame, &bytes)?;
        Ok(true)
    }

    // Stop at the local tick even if the other Console is ahead. This keeps
    // both the producer and the number of reads bounded by the Game history.
    fn poll(
        &mut self,
        wire: &mut Wire,
        tick: Frame,
        packet: Option<&[u8]>,
        last: bool,
    ) -> Result<bool> {
        if let Some(packet) = packet {
            wire.send(Phase::Input, packet)?;
            self.sent = true;
        }
        let len = self.producer.local_slots().len() * TICK_PACKET;
        let before = self.producer.tick();
        while self.producer.tick() <= tick {
            if self.missing.is_some_and(|at| at.elapsed() >= wire::WAIT) {
                return Err(wire::timeout());
            }
            let Some(bytes) = wire.receive(Phase::Input, len)? else {
                self.missing.get_or_insert_with(Instant::now);
                // Wait for the last real row before ending the round. On any
                // other retry, wake GGRS only if there is new input to apply.
                return Ok(!last && (packet.is_some() || self.producer.tick() > before));
            };
            self.accept(wire, tick, &bytes)?;
            self.missing = None;
        }
        Ok(true)
    }
}

// Index the GGRS cells by post-update tick. A correction replaces each
// affected save before we read it. These are handles, never extra VM copies.
#[derive(Default)]
struct Boundaries {
    cells: [Option<ggrs::GameStateCell<Checkpoint>>; MAX_PREDICTION + 1],
}

pub(super) type Picture = (Vec<View>, OwnedReservation);

impl Boundaries {
    fn remember(&mut self, first: Frame, requests: &[GgrsRequest<ax_core::Ax<Checkpoint>>]) {
        for request in requests {
            if let GgrsRequest::SaveGameState { cell, frame } = request
                && *frame > first
            {
                self.cells[(*frame - 1) as usize % self.cells.len()] = Some(cell.clone());
            }
        }
    }

    fn record(
        &self,
        game: &mut Game,
        tick: Frame,
        slots: &[Option<u8>],
        screen: Screen,
        budgets: &Budgets,
    ) -> Result<Picture> {
        if tick + 1 == game.frame() {
            return Ok(game.record_at(slots, screen, budgets)?);
        }
        let image = self.cells[tick as usize % self.cells.len()]
            .as_ref()
            .and_then(|cell| cell.data())
            .ok_or_else(|| Failure::host("peer_checkpoint", "game"))?;
        Ok(game.record_confirmed_at(tick, &image, slots, screen, budgets)?)
    }
}

pub(super) fn execute<'a>(
    run: &mut Run<'a>,
    args: &[&str],
    dir: &Path,
    budgets: &'a Budgets,
) -> Result<()> {
    run.limits["wait_timeout_seconds"] = json!(wire::WAIT.as_secs());
    run.limits["sync_timeout_seconds"] = json!(SYNC_TIMEOUT.as_secs());
    let ["peer", path, words @ ..] = args else {
        return Err(usage("Supply the ROM file name after peer."));
    };
    let mut options = Options::new(words);
    let session = options.required("--session")?;
    let count = options.required("--ticks")?;
    let schema = options.required("--input-schema")?;
    let input = options.required("--inputs")?;
    let port = options.required("--bind")?;
    let local_list = options.value("--local-slots")?;
    let paced = options.flag("--paced")?;
    let late = options.value("--late")?;
    if paced && late.is_some() {
        return Err(usage("Choose either --paced or --late."));
    }
    // Local sink only: not part of the session or wire agreement. Bound raw
    // readbacks and their receipt entries independently of the CPU tick limit.
    let sink = if options.flag("--no-draw")? {
        Sink::Disabled
    } else if options.flag("--check-slow")? {
        Sink::Slow
    } else if options.flag("--check-texture")? {
        Sink::Texture
    } else {
        Sink::Rects
    };
    options.finish()?;
    run.identity["paced"] = json!(paced);
    if !paced {
        run.limits["stall_retries"] = json!(0);
    }
    let graphics = matches!(sink, Sink::Slow | Sink::Texture);
    run.identity["presentation"] = json!(sink);
    run.limits["ticks"] = json!(if graphics {
        PREFIX
    } else {
        usize::from(SCRIPT_TICKS)
    });
    let ticks = count
        .parse::<u16>()
        .ok()
        .filter(|n| (1..=SCRIPT_TICKS).contains(n))
        .ok_or_else(|| usage(format!("Use --ticks from 1 to {SCRIPT_TICKS}.")))?;
    if graphics && usize::from(ticks) > PREFIX {
        return Err(Failure::input("texture_tick_range", "ticks"));
    }
    let late = late
        .map(|n| {
            n.parse::<u16>()
                .ok()
                .filter(|&t| t < ticks - 1)
                .ok_or_else(|| usage("Use --late with a tick before the final tick."))
        })
        .transpose()?;
    run.requested = Some(ticks);
    run.limits["timeout_seconds"] = json!(timed_run_timeout(ticks).as_secs());
    let (context, hash) = input::session(session)?;
    let locals = local_list
        .map(|list| input::local_slots(list, context.teams.len()))
        .transpose()?;
    let wire = Wire::open(
        dir,
        port.parse()
            .map_err(|_| usage("Supply a port number after --bind."))?,
    )?;
    let installation = load(budgets, files::open(path, "rom")?, &context)?;
    let source = input::script_schema(schema, installation.schema())?;
    let width = locals.as_ref().map_or(1, Vec::len);
    let (samples, inputs) =
        input::samples(Some(input), installation.schema(), &source, width, ticks)?;
    run.identity["context_sha256"] = json!(hash);
    run.identity["inputs_sha256"] = json!(inputs);
    play(
        run,
        budgets,
        wire,
        Round {
            installation,
            locals,
            ticks: Some(ticks),
            late,
            paced,
            samples,
        },
        dir,
        sink,
        #[cfg(windows)]
        None,
    )
}

pub(super) struct Round<'a> {
    installation: Installation<'a>,
    // The two-player launcher learns its single seat from the ticket.
    locals: Option<Vec<u8>>,
    ticks: Option<u16>,
    late: Option<u16>,
    paced: bool,
    samples: Vec<Sample>,
}
fn admission(e: String) -> Failure {
    Failure::input("peer_admission", "session").detail(e)
}
fn load<'a>(
    budgets: &'a Budgets,
    file: std::fs::File,
    context: &Context,
) -> Result<Installation<'a>> {
    Installation::read(budgets, file, context).map_err(admission)
}

pub(super) enum PeerFrame<'a> {
    Tick(&'a [Sample]),
    #[cfg(windows)]
    Redraw {
        correction: bool,
    },
}

fn play<'a>(
    run: &mut Run<'a>,
    budgets: &'a Budgets,
    mut wire: Wire,
    round: Round<'_>,
    dir: &Path,
    sink: Sink,
    #[cfg(windows)] window: Option<&mut winit::event_loop::EventLoop<()>>,
) -> Result<()> {
    let Round {
        installation,
        locals,
        ticks,
        late,
        paced,
        samples,
    } = round;
    let build = launch::current_hash().map_err(|_| Failure::host("hash_failed", "console"))?;
    let local_capture = locals.is_some();
    let locals = locals.unwrap_or_else(|| vec![wire.slot]);
    let count = installation.slot_count();
    if locals.is_empty()
        || locals.len() >= count
        || !locals.is_sorted_by(|a, b| a < b)
        || locals
            .iter()
            .any(|&slot| !(1..=count as u8).contains(&slot))
    {
        return Err(admission("invalid peer roster".into()));
    }
    let seats: Vec<_> = (1..=count as u8)
        .map(|slot| {
            (
                slot,
                if locals.contains(&slot) {
                    wire.local.peer
                } else {
                    wire.remote.peer
                },
            )
        })
        .collect();
    let setup = installation
        .bind(&seats, wire.local, build.into())
        .map_err(admission)?;
    let source = setup.schema().clone();
    let graphics = matches!(sink, Sink::Slow | Sink::Texture);
    run.identity["player_sha256"] = json!(format!("{build:x}"));
    run.identity["rom_sha256"] = json!(
        setup
            .rom_sha256()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    run.identity["hz"] = json!(TICK_HZ);
    run.identity["owners"] = json!(seats);
    run.identity["local_slots"] = json!(locals);
    run.identity["local_peer"] = json!(wire.local.peer);
    run.identity["late"] = json!(late);
    run.identity["prediction_window"] = json!(MAX_PREDICTION);
    // Each spectator draw drains before the next. Only the rectangle lists
    // survive in the initial, predicted and confirmed parts of the receipt.
    let prefix = if matches!(sink, Sink::Rects | Sink::Texture) {
        PREFIX.min(ticks.map_or(PREFIX, usize::from))
    } else {
        0
    };
    let lists = prefix + usize::from(sink == Sink::Rects) + usize::from(late.is_some());
    let bytes =
        prefix * size_of::<Vec<[i32; 5]>>() + lists * View::RECT_LIMIT * size_of::<[i32; 5]>();
    let mut charge = (sink != Sink::Disabled)
        .then(|| budgets.hold_temporary(bytes))
        .transpose()
        .map_err(|_| Fault::RecordingMemory)?;
    let mut receipt = Receipt {
        slot: wire.slot,
        confirmed: Vec::with_capacity(prefix),
        ..Default::default()
    };
    let link = link::Link::new(64);
    let result = (|| {
        let (mut peers, ticks) = agree(&mut wire, setup, locals[0], ticks, late)?;
        receipt.agreed = true;
        // A live pair never consumes a timed spectator receipt. Draw only
        // the players' actual views and keep no diagnostic frame history.
        let sink = if ticks.is_some() {
            sink
        } else {
            Sink::Disabled
        };
        let end_frame = ticks.map(i32::from);
        let (mut game, mut history) =
            peers
                .start(link.port(wire.local.peer))
                .map_err(|fault| match fault {
                    Fault::Host(_) => Failure::host("peer_start", "game"),
                    other => Failure::from(other),
                })?;
        run.initialized = true;
        let (bank, mut art) = peers.take_media().expect("sole agreed installation");
        let mut display = Some(&mut art);
        let mut scene = if graphics {
            Some(presentation::Scene::offscreen(
                display.take().unwrap(),
                budgets,
                Default::default(),
            )?)
        } else {
            None
        };
        let roster: Vec<_> = seats
            .iter()
            .map(|&(_, id)| {
                if id == wire.remote.peer {
                    PlayerType::Local
                } else {
                    PlayerType::Remote(id)
                }
            })
            .collect();
        let mut producer = InputSession::<()>::new(
            &roster,
            MAX_PREDICTION,
            source.clone(),
            link.port(wire.remote.peer),
        )
        .map_err(history_error)?;
        let deadline = Instant::now() + SYNC_TIMEOUT;
        while (
            history.poll().map_err(history_error)?,
            producer.poll().map_err(history_error)?,
        ) != (SessionState::Running, SessionState::Running)
        {
            if link.overflow() || Instant::now() >= deadline {
                return Err(Failure::host("peer_sync", "peer"));
            }
            std::thread::yield_now();
        }
        let mut inputs = Inputs {
            peers,
            producer,
            sent: false,
            missing: None,
        };
        if paced {
            wire.nonblocking(true)?;
        }
        // Spectator observations must stay identical across local window sizes.
        let probe = Screen::new(presentation::CHECK_SIZES[0]);
        if sink == Sink::Rects {
            receipt.initial = game.record_at(&[None], probe, budgets)?.0.remove(0).rects;
        }
        let mut trace = matches!(sink, Sink::Rects | Sink::Texture).then(Trace::default);
        let screens: Vec<_> = locals.iter().copied().map(Some).collect();
        #[cfg(windows)]
        let desktop = window.is_some();
        #[cfg(not(windows))]
        let desktop = false;
        let route = if desktop {
            // Keep the usual three ticks of device lead. A larger prediction
            // ceiling must not add 125 ms to every sound on a healthy link.
            crate::audio::Route::Network(WINDOW)
        } else {
            crate::audio::Route::Silent
        };
        let mut sound = crate::audio::Output::new(&bank, budgets, Some(wire.slot), route, None)?;
        #[cfg(windows)]
        let mute = sound.as_ref().and_then(crate::audio::Output::mute);
        let mut saved = Boundaries::default();
        let mut step = |request: PeerFrame<'_>, screen: Screen| -> Result<_> {
            #[cfg(not(windows))]
            let PeerFrame::Tick(sample) = request;
            #[cfg(windows)]
            let sample = match request {
                PeerFrame::Tick(sample) => sample,
                PeerFrame::Redraw { correction } => {
                    let previous = if correction {
                        let tick = game.frame() - 2;
                        Some(saved.record(&mut game, tick, &screens, screen, budgets)?)
                    } else {
                        None
                    };
                    return Ok(Some((
                        game.frame() - 1,
                        (
                            previous,
                            Some(game.record_at(&screens, screen, budgets)?),
                            false,
                        ),
                    )));
                }
            };
            let tick = game.frame();
            let predict = late.map(i32::from) == Some(tick);
            let packet = if !inputs.sent {
                Some(
                    inputs
                        .peers
                        .encode_tick(&locals, tick, &source, sample)
                        .map_err(|_| Failure::input("local_packet", "inputs").at(tick))?,
                )
            } else {
                None
            };
            let mut deliver = |frame| {
                let result = if paced {
                    inputs.poll(
                        &mut wire,
                        frame,
                        packet.as_deref(),
                        Some(tick + 1) == end_frame,
                    )
                } else {
                    inputs.exchange(&mut wire, frame, packet.as_ref().unwrap())
                };
                result.map_err(|e| e.phase("play").at(tick))
            };
            if !predict && !deliver(history.tick())? {
                return Ok(None);
            }
            let start = Instant::now();
            let first = run.last_confirmed.map_or(0, |t| t + 1);
            run.attempts += 1;
            let restores = run.work.restores;
            let dispatch = game.dispatch_audio(
                Duration::MAX,
                1,
                |f| {
                    let step = history.step(f, &source, sample)?;
                    if sink != Sink::Disabled {
                        saved.remember(first, &step.0);
                    }
                    Ok(step)
                },
                |_| receipt.publications += 1,
                |tick| {
                    if let Some(output) = sound.as_mut() {
                        output.tick(tick)
                    }
                },
            );
            // A restore can succeed before a replayed update faults. Its
            // cursor identifies that update, not completed forward progress.
            run.work = game.work();
            dispatch.map_err(|e| {
                let failed = match e {
                    Fault::Guest("update", _) => game.frame(),
                    _ => tick,
                };
                Failure::from(e).phase("update").at(failed)
            })?;
            receipt.max_step_us = receipt.max_step_us.max(start.elapsed().as_micros());
            run.forward = game.frame();
            run.last_confirmed = game.last_confirmed();
            if link.overflow()
                || (Some(run.forward) == end_frame && run.last_confirmed != Some(tick))
                || (!paced
                    && (run.forward != tick + 1 || (!predict && run.last_confirmed != Some(tick))))
            {
                return Err(Failure::host("peer_stall", "peer").at(tick));
            }
            let confirmed = run.last_confirmed.unwrap_or(-1);
            receipt.peak_unconfirmed = receipt.peak_unconfirmed.max(run.forward - confirmed - 1);
            let after = late.map(i32::from) == Some(tick - 1);
            let mut previous = None;
            // Only the explicit delayed-tick control asks for a speculative
            // spectator picture. Ordinary receipts hash confirmed rows once,
            // after the whole correction, including a confirmation-only step.
            let end = if predict { tick } else { confirmed };
            if sink != Sink::Disabled {
                for row in first..=end {
                    if sink == Sink::Slow && row % 2 == 0 && !predict && !after {
                        continue;
                    }
                    let speculative = row > confirmed;
                    let mut draw = || -> Result<View> {
                        let (mut spectator, _charge) =
                            saved.record(&mut game, row, &[None], probe, budgets)?;
                        if let Some(scene) = &mut scene {
                            // Preserve one common spectator trace. Explicit local
                            // captures exercise the same cameras as the window.
                            if local_capture {
                                let (views, _local) =
                                    saved.record(&mut game, row, &screens, probe, budgets)?;
                                scene.check_views(
                                    row,
                                    speculative,
                                    views,
                                    dir,
                                    &mut run.artifacts,
                                )?;
                            } else {
                                spectator = scene.check_views(
                                    row,
                                    speculative,
                                    spectator,
                                    dir,
                                    &mut run.artifacts,
                                )?;
                            }
                        }
                        Ok(spectator.remove(0))
                    };
                    let view = draw()?;
                    if speculative {
                        receipt.predict(row, run.last_confirmed, view);
                    } else if let Some(trace) = &mut trace {
                        receipt.record(trace, view);
                    }
                    if sink == Sink::Texture && (!after || row == tick) {
                        draw()?;
                    }
                }
            }
            if predict {
                // Withhold both datagrams until the speculative step is complete.
                deliver(history.tick())?;
            }
            if run.forward == tick {
                // The first real row can correct the entire startup window
                // without freeing the next tick. Replace the discarded view,
                // but keep the already sent local sample for that tick.
                if !desktop || run.work.restores == restores {
                    return Ok(None);
                }
            } else {
                inputs.sent = false;
            }
            let mut current = None;
            if desktop {
                if after {
                    previous =
                        Some(saved.record(&mut game, tick - 1, &screens, screen, budgets)?);
                }
                current = Some(game.record_at(&screens, screen, budgets)?);
            }
            Ok(Some((run.forward - 1, (previous, current, predict))))
        };
        #[cfg(windows)]
        if let Some(events) = window {
            presentation::peer(
                events,
                display.take().unwrap(),
                budgets,
                presentation::Peer {
                    slots: &locals,
                    end_frame,
                    samples: &samples,
                    step: Box::new(&mut step),
                    schema: &source,
                },
                mute,
            )?;
        }
        if !desktop {
            let origin = Instant::now();
            for (tick, sample) in samples.chunks_exact(locals.len()).enumerate() {
                if paced {
                    std::thread::sleep(tick_wait(tick as Frame, origin.elapsed()));
                }
                while step(PeerFrame::Tick(sample), probe)?.is_none() {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
        if let Some(output) = sound {
            output.finish(dir, run)?;
        }
        let hud_trace = trace.map(|trace| {
            receipt.trace_sha256 = Some(format!("{:x}", trace.rects.finalize()));
            HudTrace {
                rows: trace.rows,
                quads: trace.quads,
                sha256: format!("{:x}", trace.hud.finalize()),
            }
        });
        run.graphics = scene.map(presentation::Scene::finish);
        if paced {
            wire.nonblocking(false).map_err(|e| e.phase("complete"))?;
        }
        wire.exchange(Phase::Done, &[], 0)
            .map_err(|e| e.phase("complete"))?;
        receipt.hud_trace = hud_trace;
        // Live publication survives a later fault; only a complete run reports a winner.
        run.result = game.confirmed_result().cloned();
        Ok(())
    })();
    // The scene and draw scratch are gone. Keep the receipt through serialization.
    if let Some(charge) = &mut charge {
        charge.shrink_to(receipt.retained_bytes());
    }
    if let Some(graphics) = &mut run.graphics {
        graphics["unloaded"] = presentation::usage(budgets);
    }
    receipt.sent_bytes = wire.sent;
    receipt.received_bytes = wire.received;
    receipt.elapsed_us = wire.started.elapsed().as_micros();
    receipt.queue_peak = link.peak();
    run.peer = Some(receipt);
    run.view_charge = charge;
    result
}

#[test]
fn bound_peer_readbacks_before_opening_files_or_sockets() {
    let budgets = Budgets::new(0);
    for sink in ["--check-slow", "--check-texture"] {
        let args = [
            "peer",
            "missing",
            "--session",
            "missing",
            "--ticks",
            "9",
            "--input-schema",
            "missing",
            "--inputs",
            "missing",
            "--bind",
            "0",
            sink,
        ];
        let err = execute(&mut Run::default(), &args, Path::new("."), &budgets).unwrap_err();
        assert_eq!(err.reason, "texture_tick_range");
    }
}
#[cfg(all(test, windows))]
#[test]
fn peer_report() {
    use ax_core::game::{Outcome, OutcomeKind::*};
    let budgets = Budgets::new(32 << 20);
    let mut menu = crate::launcher::Launcher::new(&budgets).unwrap();
    for kind in [Some(Scores), Some(Winners), Some(Ranks), Some(Draw), None] {
        for (teams, count) in [(false, 2), (true, 2), (false, 16)] {
            let first = if teams { 254 } else { 1 };
            let result = kind.map(|kind| MatchResult {
                tick: 4095,
                outcome: Outcome {
                    kind,
                    teams,
                    values: if kind == Draw {
                        Default::default()
                    } else {
                        (0..count)
                            .map(|i| (first + i, if i == 0 { i32::MIN + 2 } else { i32::MIN }))
                            .collect()
                    },
                },
            });
            let hash = "0123456789abcdef".repeat(4);
            let run = Run {
                result,
                identity: json!({"rom_sha256":hash,"player_sha256":hash}),
                peer: Some(Receipt {
                    slot: 2,
                    hud_trace: Some(HudTrace {
                        sha256: hash.clone(),
                        rows: 4096,
                        quads: 0,
                    }),
                    trace_sha256: Some(hash.clone()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let names = crate::local::seat_names(&(2..=count).collect::<Vec<_>>());
            menu.report = report(run, names);
            assert!(menu.report.iter().all(|line| line.len() <= 56));
            if count == 16 && kind.is_some() {
                assert!(menu.report.len() > 10);
                menu.event("reset", [-1.; 2], |_| unreachable!()).unwrap();
                assert!(!menu.paint(&budgets).unwrap().0.is_empty());
                menu.event("Enter", [-1.; 2], |_| unreachable!()).unwrap();
                assert!(!menu.paint(&budgets).unwrap().0.is_empty());
                continue;
            }
            if kind.is_some_and(|k| k != Draw) {
                assert!(menu.report[1].ends_with(":-2147483648"));
            }
            let (quads, _charge) = menu.paint(&budgets).unwrap();
            let mut bottom = 0;
            let mut rows = 0;
            for q in quads {
                let [x, y, w, h] = q.dst;
                let [left, top, right, end] = q.clip;
                assert!(
                    x >= left && x + w <= right && y >= top && y + h <= end && end <= 270,
                    "{:?}: {:?}",
                    menu.report,
                    q.dst
                );
                if matches!(q.image, ax_graphics::canvas::Image::Sprite(..)) {
                    assert!(y >= bottom);
                    bottom = y + h;
                    rows += 1;
                } else {
                    assert_eq!([w, h], [8, 8]);
                    assert_eq!(end, bottom);
                }
            }
            assert_eq!(rows, menu.report.len() + 2);
            assert_eq!(
                menu.report
                    .iter()
                    .filter(|line| line.ends_with(&hash[..32]))
                    .count(),
                8
            );
        }
    }
}

//! Direct peers and player-hosted rooms. Only validated #29 seat rows cross
//! into the in-process GGRS link; the remote input producer has no Game.
mod release;
#[path = "../shared/roster.rs"]
mod roster;
#[path = "../shared/tickets.rs"]
mod tickets;
mod wire;
pub(super) use roster::{local_seats, valid_owners};

use super::*;
use ax_core::{
    MAX_PREDICTION,
    game::Context,
    input::MAX_SLOTS,
    peer::{Endpoint, Installation, Peers, Selection, Setup, TICK_PACKET},
};
use ggrs::SessionState;
use release::Build;
use std::{io::Write as _, path::Path};
#[cfg(windows)]
pub(super) use wire::Invitation;
use wire::Phase;
pub(super) use wire::Wire;
pub(super) use wire::room;

const PREFIX: usize = 8;
const SYNC_TIMEOUT: Duration = launch::PEER_SYNC;

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Sink {
    Rects,
    Disabled,
    Slow,
    Texture,
}

#[derive(Clone, Copy, Default, Serialize)]
struct RelayInputs {
    broadcasts: usize,
    records: usize,
    bytes: usize,
    writes: usize,
}

#[derive(Default, Serialize)]
pub(super) struct Receipt {
    slot: u8,
    agreed: bool,
    sent_bytes: usize,
    received_bytes: usize,
    queue_peak: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    room_peak_bytes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    relay_inputs: Option<RelayInputs>,
    #[cfg(windows)]
    #[serde(skip_serializing_if = "Option::is_none")]
    window: Option<presentation::WindowWork>,
    peak_unconfirmed: Frame,
    max_step_us: u128,
    elapsed_us: u128,
    publications: u32,
    initial: Vec<[i32; 5]>,
    prediction: Option<Prediction>,
    confirmed: Vec<Vec<[i32; 5]>>,
    trace_sha256: Option<String>,
    confirmed_inputs_sha256: Option<String>,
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
        if view.canvas_start != 0 {
            word(2); // Distinct from both quad tags. Preserve rows without a transition.
            word(view.canvas_start);
        }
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

// A private, bounded per-confirmed-tick digest stream for DevKit paired
// local scripted peer runs. Ordinary Console output never opens it.
struct PeerTrace(std::fs::File);

const _: () = assert!(launch::PEER_TRACE_ROW == 64);

impl PeerTrace {
    fn create(dir: &Path) -> std::io::Result<Self> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join(launch::PEER_TRACE))?;
        file.write_all(launch::PEER_TRACE_MAGIC)?;
        Ok(Self(file))
    }

    fn record(&mut self, trace: &Trace) -> std::io::Result<()> {
        let rects = trace.rects.clone();
        let hud = trace.hud.clone();
        self.0.write_all(&rects.finalize())?;
        self.0.write_all(&hud.finalize())?;
        Ok(())
    }
}

// Compare each confirmed tick to its scheduled time on this Console.
// The smallest delay includes the link and any persistent head start,
// without charging an isolated late packet to the rest of the match.
struct Startup {
    origin: Instant,
    shortest: Duration,
}

impl Startup {
    fn new(origin: Instant) -> Self {
        Self {
            origin,
            shortest: Duration::MAX,
        }
    }

    fn observe(&mut self, confirmed: Frame, now: Instant) {
        let due = Duration::from_nanos(tick_deadline_ns(confirmed as u32));
        self.shortest = self
            .shortest
            .min(now.duration_since(self.origin).saturating_sub(due));
    }

    fn aligned(&self, agreement: Duration) -> Option<Instant> {
        // Ready depends on the other Console receiving our Offer. Treat
        // half the exchange as transit time and never move a clock ahead.
        let shift = self.shortest.saturating_sub(agreement / 2);
        (!shift.is_zero()).then(|| self.origin + shift)
    }
}

#[test]
fn startup_ignores_a_late_packet_and_allows_for_transit() {
    let origin = Instant::now();
    let mut startup = Startup::new(origin);
    let ms = Duration::from_millis;
    for (tick, delay) in [(0, 164), (3, 155), (17, 219)] {
        startup.observe(
            tick,
            origin + Duration::from_nanos(tick_deadline_ns(tick as u32)) + ms(delay),
        );
    }
    // A 50 ms stagger and 105 ms each way.
    assert_eq!(startup.aligned(ms(210)), Some(origin + ms(50)));
    assert_eq!(startup.aligned(ms(500)), None);
}

fn ready_digest<'a>(
    local: Endpoint,
    offer: &'a [u8],
    n: usize,
    mut others: Vec<(Endpoint, &'a [u8])>,
) -> [u8; 32] {
    if others.iter().all(|(_, bytes)| *bytes == &offer[..n]) {
        return Sha256::digest(offer).into();
    }
    // Bind each owner's actual offer, including our own, then the common
    // diagnostics and schedule. Owner numbers never index the transcript.
    others.push((local, &offer[..n]));
    others.sort_unstable_by_key(|(owner, _)| owner.peer);
    let mut digest = Sha256::new();
    digest.update(b"AX.direct.paired.1");
    for (_, bytes) in others {
        digest.update(bytes);
    }
    digest.update(&offer[n..]);
    digest.finalize().into()
}

#[test]
fn ready_binds_who_runs_each_approved_build() {
    let [a, b, c] = [0, 1, 2].map(|peer| Endpoint { session: 1, peer });
    // One byte stands for each complete, admitted offer. The suffix is
    // the common schedule. Swapping B and C keeps the same pair of builds.
    let expected = ready_digest(a, b"W1", 1, vec![(b, b"L"), (c, b"W")]);
    assert_eq!(
        expected,
        ready_digest(b, b"L1", 1, vec![(a, b"W"), (c, b"W")])
    );
    assert_eq!(
        expected,
        ready_digest(c, b"W1", 1, vec![(a, b"W"), (b, b"L")])
    );
    assert_ne!(
        expected,
        ready_digest(a, b"W1", 1, vec![(b, b"W"), (c, b"L")])
    );
    assert_ne!(
        expected,
        ready_digest(a, b"W2", 1, vec![(b, b"L"), (c, b"W")])
    );
}

fn agree<'a>(
    wire: &mut Wire,
    setup: Setup<'a>,
    companion: Option<[u8; 32]>,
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
    let replies = wire.exchange(Phase::Offer, &offer)?;
    let n = setup.offer().len();
    let mut ticks = ticks;
    let mut offers = Vec::with_capacity(replies.len() + 1);
    for (from, reply) in &replies {
        if reply[n..length] != offer[n..length] {
            let field = fields
                .iter()
                .zip(offer[n..].chunks_exact(32).zip(reply[n..].chunks_exact(32)))
                .find(|(_, (a, b))| a != b)
                .map_or("context", |((name, _), _)| *name);
            return Err(Failure::input("incompatible_context", field));
        }
        // Zero means live play. All recordings must agree on the end tick.
        let remote = u16::from_le_bytes(reply[length..length + 2].try_into().unwrap());
        if ticks.is_some_and(|t| remote != 0 && t != remote)
            || reply[length + 2..] != offer[length + 2..]
        {
            return Err(Failure::input("incompatible_context", "schedule"));
        }
        ticks = ticks.or((remote != 0).then_some(remote));
        offers.push((*from, &reply[..n]));
    }
    offer[length..length + 2].copy_from_slice(&ticks.unwrap_or(0).to_le_bytes());
    let peers = setup
        .agree_with_companion(&offers, companion)
        .map_err(|_| Failure::input("incompatible_setup", "peer"))?;
    // Each owner needs a ticket for its first seat before anyone can start.
    if wire.slot != first_slot {
        return Err(Failure::input("invalid_ticket", "peer"));
    }
    wire.ready(ready_digest(wire.local, &offer, n, offers))?;
    wire.timeout = ticks.map(timed_run_timeout);
    Ok((peers, ticks))
}

#[cfg(windows)]
pub(super) fn prepare<'a>(
    setup: Installation<'a>,
    recording: Option<(&[u8], &[u8])>,
    late: Option<u16>,
    digest: [u8; 32],
    seats: Option<(&[u8], u8)>,
) -> Result<Round<'a>> {
    let locals = seats.map(|(ids, owner)| local_seats(ids, owner));
    if setup.rom_sha256() != digest {
        return Err(Failure::input("changed_rom", "rom"));
    }

    if let Some((owners, _)) = seats {
        check_seats(owners, &setup)?;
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
        owners: seats.map(|(ids, _)| ids.to_vec()),
        locals,
        ticks,
        late,
        paced: samples.is_empty() && late.is_none(),
        samples,
    })
}

#[cfg(windows)]
struct Window<'a> {
    events: &'a mut winit::event_loop::EventLoop<()>,
    muted: bool,
    invited: bool,
    player: crate::video::Player<'a>,
    // Only the launcher consumes a stop report. A peer command may also
    // open a window, but must keep the same receipts as headless play.
    stop_report: Option<Diagnostics>,
}

#[cfg(windows)]
pub(super) fn window(
    events: &mut winit::event_loop::EventLoop<()>,
    budgets: &Budgets,
    wire: Wire,
    round: Round<'_>,
    player: crate::video::Player<'_>,
    diagnostics: Diagnostics,
) -> (Option<Frame>, Result<Vec<String>>) {
    let seats = crate::local::seat_names(round.locals.as_deref().unwrap_or(&[wire.slot]));
    let mut run = Run::default();
    // Same-desktop play uses datagrams. Invites use streams.
    let invited = wire.transport().is_some();
    let result = play(
        &mut run,
        budgets,
        wire,
        round,
        Path::new(""),
        Sink::Rects,
        Some(Window {
            events,
            muted: false,
            invited,
            player,
            stop_report: Some(diagnostics),
        }),
    );
    (run.last_confirmed, result.map(|()| report(run, seats)))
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

struct Source {
    owner: Endpoint,
    loaded: bool,
    // Game slot and its position in the combined remote row.
    slots: Vec<(u8, usize)>,
}

// Only validated input goes to the state-free GGRS endpoint. It never
// executes Game. Its tick is also the next remote row we need on the wire.
struct Inputs<'a> {
    peers: Peers<'a>,
    producer: InputSession<()>,
    sources: Vec<Source>,
    next_source: usize,
    row: [Sample; MAX_SLOTS],
    // Never sample or send a second local row for a stalled tick.
    sent: bool,
    missing: Option<Instant>,
}

impl Inputs<'_> {
    // The window is already pumping events. Use the same one-record cursor
    // as input delivery so waiting for another display never blocks it.
    fn poll_loaded(&mut self, wire: &mut Wire, controls: Option<bool>) -> Result<bool> {
        if controls.is_some() {
            wire.check_room()?;
        } else if self
            .missing
            .is_some_and(|start| start.elapsed() >= wire::WAIT)
        {
            return Err(wire::timeout());
        }
        if self.missing.is_none() && controls != Some(false) {
            self.missing = Some(Instant::now());
            wire.send(Phase::Loaded, &[], None)?;
        }
        // Read invitations in any order. A later player can ready up and
        // leave while an earlier player is still finding a controller.
        // Finish a partial record before reusing the single wire buffer.
        for _ in 0..self.sources.len() {
            let source = &mut self.sources[self.next_source];
            if !source.loaded {
                source.loaded = wire
                    .receive(self.next_source, Phase::Loaded, 0, None)?
                    .is_some();
                if !source.loaded && (controls.is_none() || wire.partial_record()) {
                    return Ok(false);
                }
            }
            self.next_source = (self.next_source + 1) % self.sources.len();
        }
        if self.missing.is_none() || self.sources.iter().any(|s| !s.loaded) {
            return Ok(false);
        }
        self.next_source = 0;
        self.missing = None;
        Ok(true)
    }

    fn receive_row(
        &mut self,
        wire: &mut Wire,
        frame: Frame,
        wait: Option<Instant>,
    ) -> Result<bool> {
        let tick = self.producer.tick();
        // Keep at most one partial tick. A faster owner cannot fill the history
        // or advance confirmation while another owner's row is outstanding.
        while let Some(source) = self.sources.get(self.next_source) {
            let len = source.slots.len() * TICK_PACKET;
            let Some(bytes) = wire.receive(self.next_source, Phase::Input, len, wait)? else {
                return Ok(false);
            };
            for (&(slot, index), packet) in source.slots.iter().zip(bytes.chunks_exact(TICK_PACKET))
            {
                let batch = self
                    .peers
                    .receive(source.owner, frame, packet)
                    .map_err(|reason| {
                        Failure::input("peer_packet", "peer").detail(reason.into())
                    })?;
                if batch.slot != slot || batch.first != tick {
                    return Err(Failure::input("peer_packet", "peer")
                        .detail("unexpected seat or tick".into()));
                }
                self.row[index] = batch.samples()[0];
            }
            wire.forward_input(len, wait)?;
            self.next_source += 1;
        }
        // Give guests a complete row before advancing our producer, even
        // when we're catching up on several ticks in this poll.
        wire.flush_inputs()?;
        self.next_source = 0;
        let width = self.producer.local_slots().len();
        let (requests, _) = self
            .producer
            .step(tick, self.peers.schema(), &self.row[..width])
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
        Ok(true)
    }

    fn exchange(&mut self, wire: &mut Wire, frame: Frame, packet: &[u8]) -> Result<bool> {
        let start = Instant::now();
        wire.send(Phase::Input, packet, Some(start))?;
        if !self.receive_row(wire, frame, Some(start))? {
            return Err(wire::timeout());
        }
        Ok(true)
    }

    // Stop at the local tick even if other Consoles are ahead. This keeps
    // both the producer and the number of reads bounded by the Game history.
    fn poll(
        &mut self,
        wire: &mut Wire,
        tick: Frame,
        packet: Option<&[u8]>,
        last: bool,
    ) -> Result<bool> {
        if let Some(packet) = packet {
            wire.send(Phase::Input, packet, None)?;
            self.sent = true;
        }
        let before = self.producer.tick();
        while self.producer.tick() <= tick {
            if self.missing.is_some_and(|at| at.elapsed() >= wire::WAIT) {
                return Err(wire::timeout());
            }
            if !self.receive_row(wire, tick, None)? {
                // A missing owner must never delay other owners' records.
                wire.flush_inputs()?;
                self.missing.get_or_insert_with(Instant::now);
                // Wait for the last real row before ending the round. On any
                // other retry, wake GGRS only if there is new input to apply.
                return Ok(!last && (packet.is_some() || self.producer.tick() > before));
            }
            self.missing = None;
        }
        // A fresh local packet can also arrive with no remote tick due.
        wire.flush_inputs()?;
        Ok(true)
    }
}

// A trusted parent supplies one zero-based owner per slot. Dense IDs give
// every process the same socket order without putting addresses in the ROM.
fn seat_owners(list: &str, count: usize) -> Result<Vec<u8>> {
    let invalid = || {
        usage(
            "Use consecutive Console numbers from 0, at least two Consoles and at most five players per Console.",
        )
    };
    let owners: Vec<_> = list
        .split(',')
        .take(count + 1)
        .map(|v| v.parse::<u8>().map_err(|_| invalid()))
        .collect::<Result<_>>()?;
    if !valid_owners(&owners, count, input::MAX_LOCAL) {
        return Err(invalid());
    }
    Ok(owners)
}

fn check_seats(owners: &[u8], installation: &Installation<'_>) -> Result<()> {
    if !valid_owners(
        owners,
        installation.slot_count(),
        installation.local_limit(),
    ) {
        return Err(input::local_capacity(installation.local_limit()));
    }
    Ok(())
}

pub(super) fn execute<'a>(
    run: &mut Run<'a>,
    args: &[&str],
    dir: &Path,
    budgets: &'a Budgets,
) -> Result<()> {
    run.limits["wait_timeout_seconds"] = json!(wire::WAIT.as_secs());
    run.limits["sync_timeout_seconds"] = json!(SYNC_TIMEOUT.as_secs());
    let (path, receive, words) = match args {
        ["peer", "--receive", hash, words @ ..]
            if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            ("", Some(hash.to_ascii_lowercase()), words)
        }
        ["peer", path, words @ ..] if !path.starts_with("--") => (*path, None, words),
        _ => {
            return Err(usage(
                "Supply a ROM file name or --receive ROM_SHA256 after peer.",
            ));
        }
    };
    let mut options = Options::new(words);
    let share = options.value("--share")?;
    let advertise = if share.is_some() {
        options.value("--advertise")?
    } else {
        None
    };
    #[cfg(windows)]
    let invited = share.is_some() || receive.is_some();
    let session = if receive.is_none() {
        Some(options.required("--session")?)
    } else {
        None
    };
    let owner = if receive.is_some() {
        options
            .required("--owner")?
            .parse::<u8>()
            .ok()
            .filter(|&n| n > 0 && usize::from(n) < MAX_SLOTS)
            .ok_or_else(|| usage("Supply the invited Console's nonzero owner number."))?
    } else {
        0
    };
    let live = options.flag("--live")?;
    let show = options.flag("--window")? || live;
    let muted = show && options.flag("--mute")?;
    let ticks = options
        .value("--ticks")?
        .map(|count| {
            count
                .parse::<u16>()
                .ok()
                .filter(|n| (1..=SCRIPT_TICKS).contains(n))
                .ok_or_else(|| usage(format!("Use --ticks from 1 to {SCRIPT_TICKS}.")))
        })
        .transpose()?;
    let recording = if live {
        None
    } else {
        Some((
            options.required("--input-schema")?,
            options.required("--inputs")?,
            ticks.ok_or_else(|| usage("Supply --ticks and its value."))?,
        ))
    };
    let port = options.value("--bind")?;
    let host = options.value("--lan-host")?;
    let join = options.value("--lan-join")?;
    let local_list = options.value("--local-slots")?;
    let owner_list = options.value("--owners")?;
    if (receive.is_some() || share.is_some())
        && (port.is_some()
            || host.is_some()
            || join.is_some()
            || local_list.is_some()
            || owner_list.is_some() != share.is_some()
            || receive.is_some() && share.is_some())
    {
        return Err(usage(
            "Use --share with --owners, or --receive with --owner, without other network options.",
        ));
    }
    if local_list.is_some() && owner_list.is_some() {
        return Err(usage("Choose either --local-slots or --owners."));
    }
    let paced = options.flag("--paced")? || live;
    let late = options.value("--late")?;
    if paced && late.is_some() {
        return Err(usage("--late requires a recording without --paced."));
    }
    // Local sink only: not part of the session or wire agreement. Bound raw
    // readbacks and their receipt entries independently of the CPU tick limit.
    let sink = if live {
        // Only draw the players' views. No timed spectator diagnostics.
        Sink::Disabled
    } else if show {
        Sink::Rects
    } else if options.flag("--no-draw")? {
        Sink::Disabled
    } else if options.flag("--check-slow")? {
        Sink::Slow
    } else if options.flag("--check-texture")? {
        Sink::Texture
    } else {
        Sink::Rects
    };
    options.finish()?;
    if show {
        run.identity["window"] = json!(if live { "live" } else { "recording" });
        run.identity["muted"] = json!(muted);
        #[cfg(not(windows))]
        return Err(presentation::unsupported("peer_window"));
    }
    run.identity["paced"] = json!(paced);
    if !paced {
        run.limits["stall_retries"] = json!(0);
    }
    let graphics = matches!(sink, Sink::Slow | Sink::Texture);
    run.identity["presentation"] = json!(sink);
    run.limits["ticks"] = json!(ticks.map(|_| if graphics {
        PREFIX
    } else {
        usize::from(SCRIPT_TICKS)
    }));
    if graphics && ticks.is_some_and(|t| usize::from(t) > PREFIX) {
        return Err(Failure::input("texture_tick_range", "ticks"));
    }
    let late = late
        .map(|n| {
            n.parse::<u16>()
                .ok()
                .filter(|&t| ticks.is_some_and(|n| t < n - 1))
                .ok_or_else(|| usage("Use --late with a tick before the final tick."))
        })
        .transpose()?;
    run.requested = ticks;
    run.limits["timeout_seconds"] = json!(ticks.map(|t| timed_run_timeout(t).as_secs()));
    let mut locals = None;
    let (wire, installation, owners) = if let Some(expected) = receive {
        let invite = room::receive_code()?;
        let (wire, (installation, owners)) = invite.receive(
            &ax_core::cartridge::budget::Packages::default(),
            owner,
            &room::Stop::default(),
            |preview, _| {
                Ok(
                    (preview.owner == owner && files::hex(&preview.digest) == expected).then_some(
                        room::Approval {
                            local: None,
                            names: vec![],
                        },
                    ),
                )
            },
            |preview, rom| {
                let installation = preview.admit(budgets, &rom)?;
                Ok(((installation, preview.owners), None))
            },
        )?;
        (wire, installation, Some(owners))
    } else {
        let context = input::session(session.unwrap())?;
        let owners = owner_list
            .map(|list| seat_owners(list, context.teams.len()))
            .transpose()?;
        let (wire, installation) = if let Some(ip) = share {
            let (game, installation) = room::Game::read(
                budgets,
                &ax_core::cartridge::budget::Packages::default(),
                files::open(path, "rom")?,
                &context,
                owners.as_deref().unwrap(),
                None,
            )?;
            let (host, listener) = match advertise {
                Some(endpoint) => room::Host::single_port(
                    ip.parse()
                        .map_err(|_| usage("Use --share LOCAL_IP with --advertise IP:PORT."))?,
                    endpoint
                        .parse()
                        .map_err(|_| usage("Use --advertise IP:PORT or [IPV6]:PORT."))?,
                )?,
                None => room::Host::open(
                    ip.parse()
                        .map_err(|_| usage("Use --share PRIVATE_IPV4 with --owners."))?,
                )?,
            };
            room::publish(&host.invite)?;
            (
                host.share(listener, game, &room::Stop::default(), &[], None, None)?,
                installation,
            )
        } else {
            let remotes = owners
                .as_ref()
                .and_then(|v| v.iter().max())
                .map_or(1, |max| usize::from(*max));
            locals = local_list
                .map(|list| input::local_slots(list, context.teams.len()))
                .transpose()?;
            let installation = load(budgets, files::open(path, "rom")?, &context)?;
            if let Some(owners) = &owners {
                check_seats(owners, &installation)?;
            } else {
                // The two-peer shorthand assigns every other slot to the other Console.
                let here = locals.as_ref().map_or(1, Vec::len);
                if here.max(context.teams.len() - here) > installation.local_limit() {
                    return Err(input::local_capacity(installation.local_limit()));
                }
            }
            (Wire::open(dir, remotes, port, host, join)?, installation)
        };
        (wire, installation, owners)
    };
    if let Some(transport) = wire.transport() {
        run.identity["transport"] = json!(transport);
    }
    if let Some(ids) = &owners {
        locals = Some(local_seats(ids, wire.local.peer));
    }
    run.identity["context_sha256"] = json!(input::context_hash(
        installation.context(),
        wire.saves.as_deref().unwrap_or_default()
    ));
    let samples = if let Some((schema, input, count)) = recording {
        let source = input::script_schema(schema, installation.schema())?;
        let width = locals.as_ref().map_or(1, Vec::len);
        let (samples, inputs) =
            input::samples(Some(input), installation.schema(), &source, width, count)?;
        run.identity["inputs_sha256"] = json!(inputs);
        samples
    } else {
        Vec::new()
    };
    #[cfg(windows)]
    let mut events = show
        .then(winit::event_loop::EventLoop::new)
        .transpose()
        .map_err(|_| presentation::unsupported("event_loop"))?;
    play(
        run,
        budgets,
        wire,
        Round {
            installation,
            owners,
            locals,
            ticks,
            late,
            paced,
            samples,
        },
        dir,
        sink,
        #[cfg(windows)]
        events.as_mut().map(|events| Window {
            events,
            muted,
            invited,
            player: Default::default(),
            stop_report: None,
        }),
    )
}

pub(super) struct Round<'a> {
    installation: Installation<'a>,
    owners: Option<Vec<u8>>,
    // The two-player launcher learns its single seat from the ticket.
    locals: Option<Vec<u8>>,
    ticks: Option<u16>,
    late: Option<u16>,
    paced: bool,
    samples: Vec<Sample>,
}
#[cfg(windows)]
impl Round<'_> {
    pub(super) fn digest(&self) -> &[u8; 32] {
        self.installation
            .rom_sha256()
            .try_into()
            .expect("ROM digest")
    }

    pub(super) fn live_layout(&self) -> Option<(&[u8; 32], &crate::ActionSchema, usize)> {
        self.samples.is_empty().then(|| {
            (
                self.digest(),
                self.installation.schema(),
                self.locals.as_ref().map_or(1, Vec::len),
            )
        })
    }
}

fn admission(e: String) -> Failure {
    Failure::input("peer_admission", "session").detail(e)
}

// The file can change after selection. Verify the exact bytes being offered
// before moving the original, charged installation into the chosen session.
#[cfg(windows)]
pub(super) fn reuse<'a>(
    selected: Selection<'a>,
    file: impl std::io::Read,
    context: &Context,
) -> Result<Installation<'a>> {
    let digest = launch::file_hash(file.take(MAX_PACKAGED_BYTES as u64 + 1))
        .map_err(|_| Failure::host("read_failed", "rom"))?;
    reuse_verified(selected, digest.into(), context)
}

fn reuse_verified<'a>(
    selected: Selection<'a>,
    digest: [u8; 32],
    context: &Context,
) -> Result<Installation<'a>> {
    if digest != selected.digest() {
        return Err(Failure::input("changed_rom", "rom"));
    }
    selected.admit(context).map_err(admission)
}

pub(super) fn load<'a>(
    budgets: &'a Budgets,
    file: impl std::io::Read,
    context: &Context,
) -> Result<Installation<'a>> {
    Installation::read(budgets, file, context).map_err(admission)
}

// Only the explicit delayed-input inspection requires both sides of a
// correction on screen. Ordinary rollback replaces the current picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Inspection {
    Ordinary,
    Predicted,
    Corrected,
}

pub(super) enum PeerFrame<'a> {
    #[cfg(windows)]
    Labels(std::rc::Rc<dyn ax_core::game::BindingLabels>),
    #[cfg(windows)]
    Controls(bool),
    Tick(&'a [Sample]),
    #[cfg(windows)]
    Redraw(&'a mut presentation::Recording, Screen),
}

fn play<'a>(
    run: &mut Run<'a>,
    budgets: &'a Budgets,
    mut wire: Wire,
    round: Round<'_>,
    dir: &Path,
    sink: Sink,
    #[cfg(windows)] window: Option<Window<'_>>,
) -> Result<()> {
    let Round {
        mut installation,
        owners,
        locals,
        ticks,
        late,
        paced,
        samples,
    } = round;
    let build = Build::current()?;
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
    let owners = owners.unwrap_or_else(|| {
        (1..=count as u8)
            .map(|slot| {
                if locals.contains(&slot) {
                    wire.local.peer
                } else {
                    1 - wire.local.peer
                }
            })
            .collect()
    });
    check_seats(&owners, &installation)?;
    let seats: Vec<_> = (1..=count as u8).zip(owners).collect();
    if let Some(saves) = wire.saves.take() {
        installation.set_starting_saves(saves).map_err(admission)?;
    }
    let setup = installation
        .bind(&seats, wire.local, build.local)
        .map_err(admission)?;
    let source = setup.schema().clone();
    let graphics = matches!(sink, Sink::Slow | Sink::Texture);
    run.identity["player_sha256"] = json!(files::hex(&build.local));
    run.identity["rom_sha256"] = json!(files::hex(setup.rom_sha256()));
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
        let offered = Instant::now();
        let (mut peers, ticks) = agree(&mut wire, setup, build.companion, locals[0], ticks, late)?;
        let agreement = offered.elapsed();
        receipt.agreed = true;
        // A live Console can join a timed recording. Report its agreed end.
        if run.requested.is_none()
            && let Some(ticks) = ticks
        {
            run.requested = Some(ticks);
            run.limits["ticks"] = json!(SCRIPT_TICKS);
            run.limits["timeout_seconds"] = json!(timed_run_timeout(ticks).as_secs());
        }
        // A live pair never consumes a timed spectator receipt. Draw only
        // the players' actual views and keep no diagnostic frame history.
        let sink = if ticks.is_some() {
            sink
        } else {
            Sink::Disabled
        };
        let end_frame = ticks.map(i32::from);
        #[cfg(windows)]
        let diagnostics = window.as_ref().and_then(|w| w.stop_report.clone());
        #[cfg(not(windows))]
        let diagnostics = None;
        let (mut game, mut history) = peers
            .start_with_diagnostics(link.port(0), 1, diagnostics)
            .map_err(|fault| match fault {
                Fault::Host(_) => Failure::host("peer_start", "game"),
                other => Failure::from(other),
            })?;
        if sink == Sink::Disabled {
            game.set_checkpoint_policy(CheckpointPolicy::RollbackOnly);
        }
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
                if id != wire.local.peer {
                    PlayerType::Local
                } else {
                    PlayerType::Remote(0)
                }
            })
            .collect();
        let mut producer =
            InputSession::<()>::new(&roster, MAX_PREDICTION, source.clone(), link.port(1))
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
        let sources = wire
            .remotes()
            .map(|owner| Source {
                owner,
                loaded: false,
                slots: producer
                    .local_slots()
                    .enumerate()
                    .filter_map(|(index, slot)| {
                        (seats[usize::from(slot - 1)].1 == owner.peer).then_some((slot, index))
                    })
                    .collect(),
            })
            .collect();
        let mut inputs = Inputs {
            peers,
            sources,
            next_source: 0,
            row: [Sample::default(); MAX_SLOTS],
            producer,
            sent: false,
            missing: None,
        };
        // Spectator observations must stay identical across local window sizes.
        let probe = Screen::new(presentation::CHECK_SIZES[0]);
        if sink == Sink::Rects {
            receipt.initial = game.record_at(&[None], probe, budgets)?.0.remove(0).rects;
        }
        let mut trace = matches!(sink, Sink::Rects | Sink::Texture).then(Trace::default);
        let mut fingerprint = if run.paired
            && wire.transport().is_none()
            && matches!(sink, Sink::Rects | Sink::Texture)
            && !samples.is_empty()
            && ticks.is_some()
            && run.identity.get("window").is_none()
        {
            Some(PeerTrace::create(dir).map_err(|_| Failure::host("peer_trace", "peer"))?)
        } else {
            None
        };
        let screens: Vec<_> = locals.iter().copied().map(Some).collect();
        #[cfg(windows)]
        let (desktop, route) = match &window {
            None => (false, audio::Route::Silent),
            Some(w) if w.muted => (true, audio::Route::Muted),
            // Keep the usual three ticks of device lead. A larger prediction
            // ceiling must not add 125 ms to every sound on a healthy link.
            Some(_) => (true, audio::Route::Network(WINDOW)),
        };
        #[cfg(not(windows))]
        let (desktop, route) = (false, audio::Route::Silent);
        let mut sound = crate::audio::Output::new(&bank, budgets, Some(wire.slot), route)?;
        #[cfg(windows)]
        let playback = sound.as_ref().and_then(crate::audio::Output::playback);
        // Ready agrees on the session before init. Wait for every owner to
        // finish loading as well, or a faster Console can spend the whole
        // round at the prediction limit waiting for the last one to start.
        #[cfg(windows)]
        let ready_route = window
            .as_ref()
            .filter(|w| w.invited && end_frame.is_none())
            .and_then(|_| wire.transport())
            .map(|transport| match transport {
                wire::Transport::DirectTls => "Direct",
                wire::Transport::PlayerRelayTls => "Via host",
                wire::Transport::DirectTcp => "LAN mesh",
            });
        let mut waiting_for_display = desktop && paced;
        #[cfg(windows)]
        let roster = std::mem::take(&mut wire.roster);
        if !waiting_for_display {
            wire.exchange(Phase::Loaded, &[])?;
        }
        if paced {
            wire.nonblocking(true)?;
        }
        let mut origin = Instant::now();
        let mut startup = (paced && !desktop).then(|| Startup::new(origin));
        let realign = std::cell::Cell::new(None);
        let mut saved = replay::Boundaries::default();
        #[cfg(windows)]
        let mut window = window;
        #[cfg(windows)]
        let progress = window.as_mut().and_then(|w| w.player.progress.take());
        #[cfg(windows)]
        let counters = window.as_mut().map(|w| {
            let counters = &mut w.player.live.counters;
            counters.connection = Some(Default::default());
            counters.clone()
        });
        #[cfg(windows)]
        let window = window
            .map(|w| -> Result<_> {
                let seats = if samples.is_empty() {
                    let seats = crate::local::Seats::live(
                        &source,
                        &locals,
                        w.player.controls,
                        ready_route.is_none(),
                    )?;
                    game.set_binding_labels(seats.labels(&locals));
                    seats
                } else {
                    crate::local::Seats::new(&source, locals.len(), 0)?
                };
                Ok((w.events, (seats, w.player.live)))
            })
            .transpose()?;
        let mut step = |request: PeerFrame<'_>| -> Result<_> {
            let (sample, controls) = match request {
                PeerFrame::Tick(sample) => (Some(sample), None),
                #[cfg(windows)]
                PeerFrame::Labels(labels) => {
                    game.set_binding_labels(labels);
                    return Ok(None);
                }
                #[cfg(windows)]
                PeerFrame::Controls(ready) => (None, Some(ready)),
                #[cfg(windows)]
                PeerFrame::Redraw(frame, screen) => {
                    let begin = Instant::now();
                    frame.draw_peer(&mut game, &saved, &screens, screen, budgets)?;
                    if let Some(counters) = &counters {
                        counters.draw(begin.elapsed());
                    }
                    return Ok(None);
                }
            };
            if waiting_for_display {
                // An open playtest also waits for the people at each display.
                if !inputs.poll_loaded(&mut wire, controls)? {
                    return Ok(None);
                }
                waiting_for_display = false;
                let start = Instant::now() - Duration::from_nanos(tick_deadline_ns(0));
                realign.set(Some(start));
                startup = Some(Startup::new(start));
            }
            let Some(sample) = sample else {
                // The caller rebases physical inputs before sampling tick zero.
                return Ok(None);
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
                #[cfg(windows)]
                if let Some(link) = counters.as_ref().and_then(|c| c.connection.as_ref()) {
                    link.set(crate::video::Connection {
                        waiting: true,
                        ..link.get()
                    });
                }
                return Ok(None);
            }
            let start = Instant::now();
            let first = run.last_confirmed.map_or(0, |t| t + 1);
            run.attempts += 1;
            let restores = run.work.restores;
            let dispatch = game.dispatch_effects(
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
                |effect| {
                    #[cfg(windows)]
                    if let Some(sink) = &progress {
                        sink.submit(effect);
                    }
                    #[cfg(not(windows))]
                    let _ = effect;
                },
            );
            // A restore can succeed before a replayed update faults. Its
            // cursor identifies that update, not completed forward progress.
            #[cfg(windows)]
            if let Some(counters) = &counters {
                counters.update(start.elapsed(), game.frame() - tick, run.work, game.work());
            }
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
            let predicted = run.forward - confirmed - 1;
            receipt.peak_unconfirmed = receipt.peak_unconfirmed.max(predicted);
            #[cfg(windows)]
            if let Some(link) = counters.as_ref().and_then(|c| c.connection.as_ref()) {
                link.set(crate::video::Connection {
                    confirmed: confirmed + 1,
                    predicted,
                    peak: receipt.peak_unconfirmed,
                    work: run.work,
                    waiting: run.forward == tick,
                });
            }
            let after = late.map(i32::from) == Some(tick - 1);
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
                        if let Some(fingerprint) = &mut fingerprint {
                            fingerprint.record(trace).map_err(|_| {
                                Failure::host("peer_trace", "peer").phase("play").at(row)
                            })?;
                        }
                    }
                    if sink == Sink::Texture && (!after || row == tick) {
                        draw()?;
                    }
                }
            }
            if predict {
                // Withhold the entire row until the speculative step is complete.
                deliver(history.tick())?;
            }
            let inspection = if run.forward == tick {
                // The first real row can correct the entire startup window
                // without freeing the next tick. Replace the discarded view,
                // but keep the already sent local sample for that tick.
                if !desktop || run.work.restores == restores {
                    return Ok(None);
                }
                // --late requires lockstep, which rejects a stalled step above.
                // A restore alone replaces this tick, never its predecessor.
                debug_assert!(paced && late.is_none());
                Inspection::Ordinary
            } else {
                inputs.sent = false;
                if predict {
                    Inspection::Predicted
                } else if after {
                    Inspection::Corrected
                } else {
                    Inspection::Ordinary
                }
            };
            if let Some(clock) = &mut startup
                && confirmed >= 0
            {
                // Exclude update, correction and any GPU readback time.
                clock.observe(confirmed, start);
                // Make a single decision after the first prediction
                // window of actual inputs. Later gaps use normal catch-up.
                if confirmed + 1 >= MAX_PREDICTION as Frame {
                    if run.work.stalls != 0 {
                        realign.set(clock.aligned(agreement));
                    }
                    startup = None;
                }
            }
            Ok(Some((run.forward - 1, inspection)))
        };
        #[cfg(windows)]
        let mut window_work = None;
        #[cfg(windows)]
        if let Some((events, controls)) = window {
            presentation::peer(
                events,
                display.take().unwrap(),
                budgets,
                presentation::Peer {
                    work: window_work.insert(Default::default()),
                    ready_route,
                    roster: &roster,
                    slots: &locals,
                    end_frame,
                    samples: &samples,
                    realign: &realign,
                    step: Box::new(&mut step),
                },
                playback,
                controls,
            )?;
        }
        if !desktop {
            for (tick, sample) in samples.chunks_exact(locals.len()).enumerate() {
                if paced {
                    std::thread::sleep(tick_wait(tick as Frame, origin.elapsed()));
                }
                while step(PeerFrame::Tick(sample))?.is_none() {
                    std::thread::sleep(Duration::from_millis(1));
                }
                if let Some(start) = realign.take() {
                    origin = start;
                }
            }
        }
        #[cfg(windows)]
        {
            receipt.window = window_work;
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
        let inputs = game.confirmed_inputs_sha256();
        receipt.confirmed_inputs_sha256 = inputs.map(|hash| files::hex(&hash));
        // Preserve the empty loopback Done. Each connected Console compares
        // what each Game consumed and reported, even with drawing disabled.
        let mut done = Vec::new();
        if wire.transport().is_some() {
            let hash =
                inputs.ok_or_else(|| Failure::host("peer_stall", "peer").phase("complete"))?;
            done.extend(hash);
            done.extend(Sha256::digest(
                serde_json::to_vec(&game.confirmed_result()).unwrap(),
            ));
        }
        if wire
            .exchange(Phase::Done, &done)
            .map_err(|e| e.phase("complete"))?
            .iter()
            .any(|(_, other)| *other != done)
        {
            return Err(Failure::input("peer_disagreement", "peer").phase("complete"));
        }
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
    wire.report_traffic(&mut receipt);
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
                assert!(menu.shows("More results"));
                menu.event("Enter", [-1.; 2], |_| unreachable!()).unwrap();
                assert!(menu.shows("First page") && menu.shows("Build"));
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
                // A row may have no fill or several slices. Its ink and
                // decoration must share a clip and never cover another row.
                if end != bottom {
                    assert!(top >= bottom && end > top);
                    bottom = end;
                    rows += 1;
                }
                if matches!(q.image, ax_graphics::canvas::Image::Glyph(..)) {
                    assert!(matches!([w, h], [8, 8] | [16, 16]));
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

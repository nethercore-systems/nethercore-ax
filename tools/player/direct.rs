//! Two-owner, one-seat-each development transport. Only #29 samples cross
//! into the in-process GGRS link; the remote input producer has no Game.
mod wire;

use super::*;
use ax_bench::{
    game::Context,
    peer::{Peers, Setup},
};
use ggrs::SessionState;
use std::{cell::RefCell, path::Path, rc::Rc};
use wire::{Phase, Wire};

const PREFIX: usize = 8;

#[derive(Default)]
struct Link {
    inbox: [Vec<(u8, Message)>; 2],
    peak: usize,
    overflow: bool,
}

struct Port(u8, Rc<RefCell<Link>>);
impl NonBlockingSocket<u8> for Port {
    fn send_to(&mut self, msg: &Message, to: &u8) {
        let mut link = self.1.borrow_mut();
        let queue = &mut link.inbox[usize::from(*to)];
        if queue.len() == 64 {
            link.overflow = true;
            return;
        }
        queue.push((self.0, msg.clone()));
        let queued = queue.len();
        link.peak = link.peak.max(queued);
    }
    fn receive_all_messages(&mut self) -> Vec<(u8, Message)> {
        std::mem::take(&mut self.1.borrow_mut().inbox[usize::from(self.0)])
    }
}

#[derive(Default, Serialize)]
pub(super) struct Receipt {
    slot: u8,
    agreed: bool,
    sent_bytes: usize,
    received_bytes: usize,
    queue_peak: usize,
    max_step_us: u128,
    elapsed_us: u128,
    publications: u32,
    initial: Vec<[i32; 5]>,
    prediction: Value,
    confirmed: Vec<Vec<[i32; 5]>>,
    trace_sha256: Option<String>,
}

impl Receipt {
    fn record(&mut self, trace: &mut Sha256, view: View) {
        serde_json::to_writer(trace, &view.rects).unwrap();
        // Keep a short diagnostic prefix even for a full 4096-tick run.
        if self.confirmed.len() < PREFIX {
            self.confirmed.push(view.rects);
        }
    }
}

fn agree<'a>(
    wire: &mut Wire,
    setup: Setup<'a>,
    context: &Context,
    ticks: u16,
    late: Option<u16>,
) -> Result<Peers<'a>> {
    // The field digests diagnose disagreement. Only #29 admits the offer.
    let mut offer = setup.offer().to_vec();
    let fields = [
        ("mode", json!(context.mode)),
        ("teams", json!(context.teams)),
        ("seed", json!(context.seed)),
        ("params", json!(context.params)),
    ];
    for (_, part) in &fields {
        offer.extend(Sha256::digest(serde_json::to_vec(part).unwrap()));
    }
    offer.extend(ticks.to_le_bytes());
    offer.extend(late.unwrap_or(u16::MAX).to_le_bytes());
    let reply = wire.exchange(Phase::Offer, &offer)?;
    let n = setup.offer().len();
    if reply[n..] != offer[n..] {
        let field = fields
            .into_iter()
            .zip(offer[n..].chunks_exact(32).zip(reply[n..].chunks_exact(32)))
            .find(|(_, (a, b))| a != b)
            .map_or("schedule", |((name, _), _)| name);
        return Err(Failure::input("incompatible_context", field));
    }
    let peers = setup
        .agree(&[(wire.remote, &reply[..n])])
        .map_err(|_| Failure::input("incompatible_setup", "peer"))?;
    wire.ready(Sha256::digest(&offer).into())?;
    Ok(peers)
}

fn history_error(_: GgrsError) -> Failure {
    Failure::host("peer_history", "peer")
}

// GGRS exposes local submission, not a remote sample setter. This endpoint
// only produces trusted messages. Its state is (), never a second Game.
fn exchange_input(
    wire: &mut Wire,
    peers: &mut Peers<'_>,
    producer: &mut InputSession<()>,
    frame: Frame,
    packet: &[u8],
) -> Result<()> {
    let bytes = wire.exchange(Phase::Input, packet)?;
    let batch = peers
        .receive(wire.remote, frame, &bytes)
        .map_err(|reason| Failure::input("peer_packet", "peer").detail(reason.into()))?;
    let (requests, _) = producer
        .step(batch.first, peers.schema(), batch.samples())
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
    Ok(())
}

pub(super) fn execute<'a>(
    run: &mut Run<'a>,
    args: &[&str],
    dir: &Path,
    budgets: &'a Budgets,
) -> Result<()> {
    let usage = || Failure::input("usage", "arguments");
    let [
        "peer",
        path,
        "--session",
        session,
        "--ticks",
        count,
        "--input-schema",
        schema,
        "--inputs",
        input,
        "--bind",
        port,
        rest @ ..,
    ] = args
    else {
        return Err(usage());
    };
    let ticks = count
        .parse::<u16>()
        .ok()
        .filter(|n| (1..=MAX_TICKS).contains(n))
        .ok_or_else(usage)?;
    let late = match rest {
        [] => None,
        ["--late", n] => Some(
            n.parse::<u16>()
                .ok()
                .filter(|&t| t < ticks - 1)
                .ok_or_else(usage)?,
        ),
        _ => return Err(usage()),
    };
    run.requested = Some(ticks);
    let (context, hash) = input::session(session)?;
    let build = files::player_hash().map_err(|_| Failure::host("hash_failed", "player"))?;
    let mut wire = Wire::open(dir, port.parse().map_err(|_| usage())?)?;
    let owner = if wire.slot == 1 {
        wire.local.peer
    } else {
        wire.remote.peer
    };
    let seats = [(1, owner), (2, 1 - owner)];
    let setup = Setup::read(
        budgets,
        files::open(path, "rom")?,
        &context,
        &seats,
        wire.local,
        build.into(),
    )
    .map_err(|e| Failure::input("peer_admission", "session").detail(e))?;
    let source = input::script_schema(schema, setup.schema())?;
    let (samples, inputs) = input::samples(Some(input), setup.schema(), &source, 1, ticks)?;
    run.identity = json!({
        "player_sha256": format!("{build:x}"), "context_sha256": hash,
        "rom_sha256": setup.offer()[43..75].iter().map(|b| format!("{b:02x}")).collect::<String>(),
        "inputs_sha256": inputs, "hz":120, "owners": seats, "local_peer": wire.local.peer, "late":late
    });
    // Hold the receipt's prefix, initial/predicted views and one scratch view.
    let charge = reserve_views(budgets, PREFIX + 3)?;
    let mut receipt = Receipt {
        slot: wire.slot,
        ..Default::default()
    };
    let link = Rc::<RefCell<Link>>::default();
    let result = (|| {
        let mut peers = agree(&mut wire, setup, &context, ticks, late)?;
        receipt.agreed = true;
        let (mut game, mut history) = peers
            .start(Port(wire.local.peer, link.clone()))
            .map_err(|_| Failure::host("peer_start", "game"))?;
        run.initialized = true;
        let roster = seats.map(|(_, id)| {
            if id == wire.remote.peer {
                PlayerType::Local
            } else {
                PlayerType::Remote(id)
            }
        });
        let mut producer = InputSession::<()>::new(
            &roster,
            WINDOW,
            source.clone(),
            Port(wire.remote.peer, link.clone()),
        )
        .map_err(history_error)?;
        let deadline = Instant::now() + Duration::from_secs(2);
        while (
            history.poll().map_err(history_error)?,
            producer.poll().map_err(history_error)?,
        ) != (SessionState::Running, SessionState::Running)
        {
            if link.borrow().overflow || Instant::now() >= deadline {
                return Err(Failure::host("peer_sync", "peer"));
            }
            std::thread::yield_now();
        }
        receipt.initial = game.draw(&[None])?.remove(0).rects;
        let mut trace = Sha256::new();
        for (index, sample) in samples.iter().enumerate() {
            let tick = index as Frame;
            let predict = Some(index as u16) == late;
            let packet = peers
                .encode(wire.slot, tick, &source, std::slice::from_ref(sample))
                .map_err(|_| Failure::input("local_packet", "inputs").at(tick))?;
            let mut deliver = |frame| {
                exchange_input(&mut wire, &mut peers, &mut producer, frame, &packet)
                    .map_err(|e| e.phase("play").at(tick))
            };
            if !predict {
                deliver(history.tick())?;
            }
            let start = Instant::now();
            let mut boundary = None;
            run.attempts += 1;
            let dispatch = game.dispatch_checked(
                Duration::MAX,
                1,
                |f| {
                    let step = history.step(f, &source, std::slice::from_ref(sample))?;
                    for request in &step.0 {
                        if let GgrsRequest::SaveGameState { cell, frame } = request
                            && *frame == tick
                        {
                            boundary = Some(cell.clone());
                        }
                    }
                    Ok(step)
                },
                |result| {
                    receipt.publications += 1;
                    run.result = Some(result.clone());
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
            if link.borrow().overflow
                || run.forward != tick + 1
                || (!predict && run.last_confirmed != Some(tick))
            {
                return Err(Failure::host("peer_stall", "peer").at(tick));
            }
            if predict {
                receipt.prediction = json!({"tick":tick,"confirmed":run.last_confirmed,"publications":receipt.publications,"rects":game.draw(&[None])?[0].rects});
                // Withhold both datagrams until the speculative step is complete.
                deliver(history.tick())?;
            } else {
                if late.map(i32::from) == Some(tick - 1) {
                    let image = boundary
                        .as_ref()
                        .and_then(|cell| cell.data())
                        .ok_or_else(|| Failure::host("peer_checkpoint", "game"))?;
                    receipt.record(&mut trace, game.draw_previous(&image)?);
                }
                receipt.record(&mut trace, game.draw(&[None])?.remove(0));
            }
        }
        receipt.trace_sha256 = Some(format!("{:x}", trace.finalize()));
        wire.exchange(Phase::Done, &[])?;
        Ok(())
    })();
    receipt.sent_bytes = wire.sent;
    receipt.received_bytes = wire.received;
    receipt.elapsed_us = wire.started.elapsed().as_micros();
    receipt.queue_peak = link.borrow().peak;
    run.peer = Some(receipt);
    run.view_charge = Some(charge);
    result
}

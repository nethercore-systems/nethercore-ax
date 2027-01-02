//! Loopback-only parent relay with FIFO input scheduling and injected faults.
use super::{Error, Roster, duration_ms};
use crate::launch;
use ax_core::{MAX_PREDICTION, input::MAX_SLOTS, peer::TICK_PACKET};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeSet, VecDeque},
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket},
    time::{Duration, Instant},
};

const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;
// Opaque wire bound from the existing protocol: HMAC tag plus one packet per seat.
const MAX_DGRAM: usize = 32 + (MAX_SLOTS - 1) * TICK_PACKET;
const RECEIVE_BATCH: usize = 16;
// The stock direct Console creates both its Game history and its state-free
// Inputs.producer with MAX_PREDICTION. One relay direction can cover both
// Consoles' prediction windows: B can predict ahead of what A sent through,
// and A can then use released B rows to advance a further window. Each
// Console can retain one pending current row, and the terminal Done marker
// queues behind every input row without overtaking it. Include the shared
// INPUT_DELAY lead in each window (zero for stock scripted peers) so changing
// it cannot make this bound too small. The queue stays lazy and bounded;
// exceeding it remains an error.
pub(super) const QUEUE_LIMIT: usize = 2 * (MAX_PREDICTION + launch::INPUT_DELAY) + 2 + 1;
pub(super) const HANDSHAKE: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct LinkSettings {
    pub(super) delay_ms: u64,
    pub(super) jitter_ms: u64,
    pub(super) seed: Option<u64>,
    pub(super) loss_at: Option<u16>,
    pub(super) disconnect_at: Option<u16>,
}

impl LinkSettings {
    pub(super) fn faults(self) -> bool {
        self.loss_at.is_some() || self.disconnect_at.is_some()
    }
}

pub(super) fn jitter_ms(seed: u64, from: u8, to: u8, tick: u16, max_ms: u64) -> u64 {
    if max_ms == 0 {
        return 0;
    }
    let mut hash = Sha256::new();
    hash.update(b"AX.devkit.peers.jitter.1");
    hash.update(seed.to_le_bytes());
    hash.update([from, to]);
    hash.update(tick.to_le_bytes());
    let digest = hash.finalize();
    u64::from_le_bytes(digest[..8].try_into().unwrap()) % (max_ms + 1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Decision {
    Forward,
    Enqueue { delay_ms: u64 },
}

#[derive(Default)]
pub(super) struct LinkState {
    seen: usize,
    cut: bool,
    queue: VecDeque<Queued>,
}

pub(super) struct Queued {
    pub(super) due: Instant,
    pub(super) bytes: Vec<u8>,
}

impl LinkState {
    pub(super) fn enqueue(&mut self, item: Queued) -> Result<(), Error> {
        if self.queue.len() >= QUEUE_LIMIT {
            return Err(Error::Stage(
                "Loopback relay input queue exceeded the prediction window.".into(),
            ));
        }
        self.queue.push_back(item);
        Ok(())
    }

    pub(super) fn release(&mut self, now: Instant) -> Option<Queued> {
        if self.queue.front().is_some_and(|item| item.due <= now) {
            self.queue.pop_front()
        } else {
            None
        }
    }
}

pub(super) struct FaultEvidence {
    requested: Option<&'static str>,
    tick: Option<u16>,
    configured: Vec<(u8, u8)>,
    directions: BTreeSet<(u8, u8)>,
    dropped: usize,
}

impl FaultEvidence {
    pub(super) fn new(settings: LinkSettings) -> Self {
        let (requested, tick, configured) = if settings.loss_at.is_some() {
            (Some("loss"), settings.loss_at, vec![(0, 1)])
        } else if settings.disconnect_at.is_some() {
            (
                Some("disconnect"),
                settings.disconnect_at,
                vec![(0, 1), (1, 0)],
            )
        } else {
            (None, None, Vec::new())
        };
        Self {
            requested,
            tick,
            configured,
            directions: BTreeSet::new(),
            dropped: 0,
        }
    }

    pub(super) fn applied(&self) -> bool {
        self.requested.is_some() && self.dropped > 0
    }

    pub(super) fn json(&self) -> Value {
        let directions: Vec<_> = self
            .directions
            .iter()
            .map(|&(from, to)| json!([from, to]))
            .collect();
        json!({
            "requested": self.requested,
            "stage": if self.applied() { json!("input") } else { Value::Null },
            "reason": self.requested,
            "tick": self.tick,
            "directions": directions,
            "configured_directions": self.configured.iter().map(|&(a,b)| json!([a,b])).collect::<Vec<_>>(),
            "applied": self.applied(),
            "dropped": self.dropped,
        })
    }
}

pub(super) struct Relay {
    pub(super) proxy: Vec<UdpSocket>,
    pub(super) bound: Vec<Vec<u16>>,
    pub(super) remote: Vec<Vec<u8>>,
    pub(super) links: Vec<LinkState>,
    pub(super) settings: LinkSettings,
    pub(super) ticks: u16,
    pub(super) fault: FaultEvidence,
    pub(super) received: usize,
    pub(super) forwarded: usize,
    pub(super) max_queue: usize,
    pub(super) started: Instant,
}

pub(super) fn bind_proxy(count: usize) -> Result<(Vec<UdpSocket>, Vec<u16>), Error> {
    let mut sockets = Vec::with_capacity(count);
    let mut ports = Vec::with_capacity(count);
    for _ in 0..count {
        let socket = UdpSocket::bind((LOCAL, 0))
            .map_err(|_| Error::Stage("Cannot open loopback relay port.".into()))?;
        socket
            .set_nonblocking(true)
            .map_err(|_| Error::Stage("Cannot configure loopback relay port.".into()))?;
        ports.push(
            socket
                .local_addr()
                .map_err(|_| Error::Stage("Cannot read loopback relay port.".into()))?
                .port(),
        );
        sockets.push(socket);
    }
    Ok((sockets, ports))
}

pub(super) fn proxy_rows(proxy_ports: &[u16], roster: &Roster) -> Vec<Vec<u8>> {
    (0..roster.consoles)
        .map(|owner| {
            roster
                .remotes(owner)
                .into_iter()
                .flat_map(|remote| proxy_ports[usize::from(remote)].to_le_bytes())
                .collect()
        })
        .collect()
}

pub(super) fn bound_rows(bound: &[Vec<u16>]) -> Vec<Vec<u8>> {
    bound
        .iter()
        .map(|ports| ports.iter().flat_map(|p| p.to_le_bytes()).collect())
        .collect()
}

impl Relay {
    pub(super) fn new(
        proxy: Vec<UdpSocket>,
        bound: Vec<Vec<u16>>,
        roster: &Roster,
        settings: LinkSettings,
        ticks: u16,
    ) -> Self {
        let count = roster.consoles;
        let remote = (0..count).map(|owner| roster.remotes(owner)).collect();
        let links = (0..count * count).map(|_| LinkState::default()).collect();
        Self {
            proxy,
            bound,
            remote,
            links,
            settings,
            ticks,
            fault: FaultEvidence::new(settings),
            received: 0,
            forwarded: 0,
            max_queue: 0,
            started: Instant::now(),
        }
    }

    fn target_port(&self, from: usize, to: usize) -> u16 {
        let k = self.remote[to]
            .iter()
            .position(|&id| usize::from(id) == from)
            .expect("remote owner");
        self.bound[to][k]
    }

    fn send_direct(&mut self, from: usize, to: usize, bytes: &[u8]) -> Result<(), Error> {
        let port = self.target_port(from, to);
        match self.proxy[to].send_to(bytes, (LOCAL, port)) {
            Ok(n) if n == bytes.len() => {
                self.forwarded += 1;
                Ok(())
            }
            Ok(_) => Err(Error::Stage("Loopback relay made a short send.".into())),
            #[cfg(windows)]
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionRefused
                ) =>
            {
                Ok(())
            }
            Err(_) => Err(Error::Stage("Loopback relay send failed.".into())),
        }
    }

    pub(super) fn decide(&mut self, from: usize, to: usize) -> Option<Decision> {
        let index = from * self.remote.len() + to;
        let seen = self.links[index].seen;
        self.links[index].seen += 1;
        if seen < HANDSHAKE {
            return Some(Decision::Forward);
        }
        let input_index = seen - HANDSHAKE;
        if input_index >= usize::from(self.ticks) {
            if self.links[index].cut {
                self.fault.dropped += 1;
                return None;
            }
            if !self.links[index].queue.is_empty() {
                return Some(Decision::Enqueue { delay_ms: 0 });
            }
            return Some(Decision::Forward);
        }
        let tick = input_index as u16;
        if self.settings.disconnect_at.is_some_and(|t| tick >= t)
            && matches!((from, to), (0, 1) | (1, 0))
        {
            self.links[index].cut = true;
            self.fault.directions.insert((from as u8, to as u8));
            self.fault.dropped += 1;
            return None;
        }
        if self.settings.loss_at == Some(tick) && (from, to) == (0, 1) {
            self.fault.directions.insert((from as u8, to as u8));
            self.fault.dropped += 1;
            return None;
        }
        let jitter = jitter_ms(
            self.settings.seed.unwrap_or(0),
            from as u8,
            to as u8,
            tick,
            self.settings.jitter_ms,
        );
        let delay = self.settings.delay_ms.saturating_add(jitter);
        if delay == 0 && self.links[index].queue.is_empty() {
            return Some(Decision::Forward);
        }
        Some(Decision::Enqueue { delay_ms: delay })
    }

    fn handle(
        &mut self,
        from: usize,
        source: SocketAddrV4,
        bytes: Vec<u8>,
        now: Instant,
    ) -> Result<(), Error> {
        let Some(k) = self.bound[from].iter().position(|&p| p == source.port()) else {
            return Err(Error::Stage(
                "Loopback relay received a datagram from an unknown local port.".into(),
            ));
        };
        self.received += 1;
        let to = usize::from(self.remote[from][k]);
        match self.decide(from, to) {
            None => Ok(()),
            Some(Decision::Forward) => self.send_direct(from, to, &bytes),
            Some(Decision::Enqueue { delay_ms }) => {
                let index = from * self.remote.len() + to;
                let link = &mut self.links[index];
                link.enqueue(Queued {
                    due: now + Duration::from_millis(delay_ms),
                    bytes,
                })?;
                self.max_queue = self.max_queue.max(link.queue.len());
                Ok(())
            }
        }
    }

    pub(super) fn pump(&mut self) -> Result<(), Error> {
        let mut buf = [0u8; MAX_DGRAM + 1];
        let now = Instant::now();
        for owner in 0..self.proxy.len() {
            for _ in 0..RECEIVE_BATCH {
                let read = self.proxy[owner].recv_from(&mut buf);
                let (len, source) = match read {
                    Ok(item) => item,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    #[cfg(windows)]
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionRefused
                        ) =>
                    {
                        continue;
                    }
                    Err(_) => return Err(Error::Stage("Loopback relay receive failed.".into())),
                };
                if len > MAX_DGRAM {
                    return Err(Error::Stage(
                        "Loopback relay received an oversized datagram.".into(),
                    ));
                }
                let SocketAddr::V4(source) = source else {
                    return Err(Error::Stage(
                        "Loopback relay received a non-IPv4 source.".into(),
                    ));
                };
                if *source.ip() != LOCAL {
                    return Err(Error::Stage(
                        "Loopback relay received a non-loopback source.".into(),
                    ));
                }
                let bytes = buf[..len].to_vec();
                self.handle(owner, source, bytes, now)?;
            }
        }
        self.flush_due(Instant::now())
    }

    fn flush_due(&mut self, now: Instant) -> Result<(), Error> {
        let count = self.remote.len();
        let mut ready = Vec::new();
        for from in 0..count {
            for to in 0..count {
                if from == to {
                    continue;
                }
                let index = from * count + to;
                while let Some(q) = self.links[index].release(now) {
                    ready.push((from, to, q.bytes));
                }
            }
        }
        for (from, to, bytes) in ready {
            self.send_direct(from, to, &bytes)?;
        }
        Ok(())
    }

    pub(super) fn summary(&self) -> Value {
        let queued: usize = self.links.iter().map(|l| l.queue.len()).sum();
        json!({
            "max_queue": self.max_queue,
            "received": self.received,
            "forwarded": self.forwarded,
            "queued": queued,
            "measured_ms": duration_ms(self.started.elapsed()),
            "fault": self.fault.json(),
        })
    }
}

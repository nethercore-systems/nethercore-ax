//! One authenticated, fixed-width record per remote owner and phase.
//! Direct links use a datagram or stream per pair. Invited players can
//! instead keep a single TLS connection each to the hosting Console.
mod hosted;
mod lan;
pub(crate) mod room;
use super::{Failure, Instant, Result, TIMEOUT, files};
use ax_core::{
    input::MAX_SLOTS,
    peer::{Endpoint, TICK_PACKET},
};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpStream, UdpSocket},
    path::Path,
    sync::mpsc,
    thread,
    time::Duration,
};

const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;
pub(super) const WAIT: Duration = Duration::from_secs(5);
const TAG: usize = 32;
// Each owner has at least one seat. Even 15 one-tick packets fit in 945 bytes.
const MAX_PAYLOAD: usize = (MAX_SLOTS - 1) * TICK_PACKET;

#[derive(Clone, Copy, PartialEq)]
pub enum Phase {
    Offer = 1,
    Ready,
    Input,
    Done,
    Loaded,
    Probe,
}

enum Socket {
    Loopback(UdpSocket),
    Lan(TcpStream),
}

struct Connection {
    socket: Socket,
    key: Hmac<Sha256>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    DirectTcp,
    DirectTls,
    PlayerRelayTls,
}

enum Links {
    Direct(Vec<Connection>),
    Hosted(Box<hosted::Hosted>),
}

pub struct Wire {
    links: Links,
    // Ephemeral labels for the invited ready screen, outside the match context.
    pub(crate) roster: Vec<String>,
    pub(crate) saves: Option<ax_core::save_slot::Saves>,
    pub local: Endpoint,
    pub slot: u8,
    sent: usize,
    received: usize,
    pub started: Instant,
    pub(super) timeout: Option<Duration>,
    agreement: [u8; 32],
    // Both exchange and the input cursor finish the current owner before
    // advancing. One partial record suffices, plus one byte for oversized UDP.
    partial: usize,
    incoming: [u8; TAG + MAX_PAYLOAD + 1],
}

// Every link and input list is in peer order, skipping this Console.
fn remote(local: Endpoint, index: usize) -> Endpoint {
    Endpoint {
        peer: index as u8 + u8::from(index >= usize::from(local.peer)),
        session: local.session,
    }
}

pub(super) fn timeout() -> Failure {
    Failure::host("peer_timeout", "peer")
}

fn time_left(deadline: Instant) -> Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|v| !v.is_zero())
        .ok_or_else(timeout)
}

fn lost(_: io::Error) -> Failure {
    Failure::host("peer_io", "peer")
}

// Bootstrap is a trusted parent pipe, not a CLI secret, file or network
// message. On timeout the one-shot Console exits; the reader owns no socket.
fn tickets(dir: &Path, ports: &[u8]) -> Result<Vec<[u8; 44]>> {
    files::publish_bytes(dir, "bound", ports).map_err(lost)?;
    let result = read_tickets(ports.len() / 2);
    std::fs::remove_file(dir.join("bound")).map_err(lost)?;
    result
}

fn issue(owners: &[u8], ports: &[Vec<u8>], lan: bool) -> Result<Vec<Vec<[u8; 44]>>> {
    let remotes = ports.len() - 1;
    let random = |bytes: &mut [u8]| {
        getrandom::getrandom(bytes).map_err(|_| Failure::host("peer_random", "peer"))
    };
    let mut session = [0; 8];
    random(&mut session)?;
    let mut tickets = vec![vec![]; remotes + 1];
    let first: Vec<_> = (0..=remotes)
        .map(|id| {
            owners
                .iter()
                .position(|&peer| usize::from(peer) == id)
                .expect("dense ownership") as u8
                + 1
        })
        .collect();
    // Visit each pair once. This fills both lists in ascending remote order,
    // the same order as the provisioned peer command. Skip each row's own ID.
    for a in 0..remotes {
        for b in a + 1..=remotes {
            let mut bytes = [0; 44];
            bytes[4..12].copy_from_slice(&session);
            random(&mut bytes[12..])?;
            for (local, other) in [(a, b), (b, a)] {
                // On LAN only the lower owner listens. Both ends need its port.
                let (row, column) = if lan {
                    (a, b - 1)
                } else {
                    (other, local - usize::from(local > other))
                };
                let k = 2 * column;
                bytes[..2].copy_from_slice(&[local as u8, first[local]]);
                bytes[2..4].copy_from_slice(&ports[row][k..k + 2]);
                tickets[local].push(bytes);
            }
        }
    }
    Ok(tickets)
}

fn read_tickets(count: usize) -> Result<Vec<[u8; 44]>> {
    from_parent(move |pipe| {
        let mut bytes = vec![[0; 44]; count];
        pipe.read_exact(bytes.as_flattened_mut())?;
        Ok(bytes)
    })
}

fn from_parent<T: Send + 'static>(
    read: impl FnOnce(&mut io::Stdin) -> io::Result<T> + Send + 'static,
) -> Result<T> {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .spawn(move || {
            if let Ok(bytes) = read(&mut io::stdin()) {
                let _ = tx.send(bytes);
            }
        })
        .map_err(lost)?;
    rx.recv_timeout(WAIT)
        .map_err(|_| Failure::host("missing_ticket", "peer"))
}

impl Wire {
    fn bind(port: u16, count: usize) -> Result<(Vec<UdpSocket>, Vec<u8>)> {
        #[cfg(test)]
        crate::compile_tests::device_boundary();
        let mut sockets = Vec::with_capacity(count);
        let mut ports = Vec::with_capacity(2 * count);
        for i in 0..count {
            let socket = UdpSocket::bind((LOCAL, if i == 0 { port } else { 0 })).map_err(lost)?;
            ports.extend(socket.local_addr().map_err(lost)?.port().to_le_bytes());
            sockets.push(socket);
        }
        Ok((sockets, ports))
    }

    pub fn open(
        dir: &Path,
        count: usize,
        port: Option<&str>,
        host: Option<&str>,
        join: Option<&str>,
    ) -> Result<Self> {
        let port = match (port, host, join) {
            (Some(port), None, None) => port
                .parse()
                .map_err(|_| crate::usage("Supply a port number after --bind."))?,
            (None, _, _) if host.is_some() || join.is_some() => {
                return lan::open(dir, count, host, join);
            }
            _ => {
                return Err(crate::usage(
                    "Choose --bind PORT for loopback or --lan-host and/or --lan-join for a private LAN.",
                ));
            }
        };
        let started = Instant::now();
        let (sockets, ports) = Self::bind(port, count)?;
        Self::from_tickets(sockets, tickets(dir, &ports)?, started)
    }

    fn from_tickets(
        sockets: Vec<UdpSocket>,
        tickets: Vec<[u8; 44]>,
        started: Instant,
    ) -> Result<Self> {
        if sockets.len() != tickets.len() {
            return Err(Failure::input("invalid_ticket", "peer"));
        }
        let mut sockets = sockets.into_iter();
        Self::connect(tickets, started, |other| {
            let socket = sockets.next().unwrap();
            if other == socket.local_addr().map_err(lost)?.port() {
                return Err(Failure::input("invalid_ticket", "peer"));
            }
            socket.connect((LOCAL, other)).map_err(lost)?;
            Ok(Socket::Loopback(socket))
        })
    }

    fn connect(
        tickets: Vec<[u8; 44]>,
        started: Instant,
        mut connect: impl FnMut(u16) -> Result<Socket>,
    ) -> Result<Self> {
        let invalid = || Failure::input("invalid_ticket", "peer");
        let first = tickets.first().ok_or_else(invalid)?;
        let peer = first[0];
        let slot = first[1];
        if tickets.len() >= MAX_SLOTS
            || usize::from(peer) > tickets.len()
            || !(1..=MAX_SLOTS as u8).contains(&slot)
        {
            return Err(invalid());
        }
        let session = u64::from_le_bytes(first[4..12].try_into().unwrap());
        let mut links = Vec::with_capacity(tickets.len());
        for bytes in &tickets {
            let other = u16::from_le_bytes([bytes[2], bytes[3]]);
            if bytes[..2] != first[..2] || bytes[4..12] != first[4..12] || other == 0 {
                return Err(invalid());
            }
            let socket = connect(other)?;
            links.push(Connection {
                socket,
                key: Hmac::new_from_slice(&bytes[12..]).expect("32-byte session key"),
            });
        }
        Ok(Self::new(
            Links::Direct(links),
            Endpoint { session, peer },
            slot,
            started,
        ))
    }

    fn hosted(
        owners: &[u8],
        peer: u8,
        session: u64,
        channels: Vec<Box<dyn hosted::Channel>>,
    ) -> Self {
        let slot = owners.iter().position(|&p| p == peer).unwrap() as u8 + 1;
        let links = Links::Hosted(Box::new(hosted::Hosted::new(owners, peer, channels)));
        Self::new(links, Endpoint { session, peer }, slot, Instant::now())
    }

    fn new(links: Links, local: Endpoint, slot: u8, started: Instant) -> Self {
        Self {
            links,
            roster: Vec::new(),
            saves: None,
            local,
            slot,
            sent: 0,
            received: 0,
            started,
            timeout: Some(TIMEOUT),
            agreement: [0; 32],
            partial: 0,
            incoming: [0; TAG + MAX_PAYLOAD + 1],
        }
    }

    pub fn transport(&self) -> Option<Transport> {
        match &self.links {
            Links::Hosted(group) if group.count() == 2 => Some(Transport::DirectTls),
            Links::Hosted(_) => Some(Transport::PlayerRelayTls),
            Links::Direct(links) if matches!(links[0].socket, Socket::Lan(_)) => {
                Some(Transport::DirectTcp)
            }
            Links::Direct(_) => None,
        }
    }

    pub fn report_traffic(&self, receipt: &mut super::Receipt) {
        match &self.links {
            Links::Hosted(group) => {
                receipt.sent_bytes = group.sent;
                receipt.received_bytes = group.received;
                receipt.room_peak_bytes = Some(group.peak);
                if group.channels.len() > 1 {
                    receipt.relay_inputs = Some(group.relay.inputs);
                }
            }
            Links::Direct(_) => {
                receipt.sent_bytes = self.sent;
                receipt.received_bytes = self.received;
            }
        }
    }

    // A person can take longer to enable controls than a network exchange.
    // Also check peers whose Loaded message has already been consumed.
    pub fn check_room(&self) -> Result<()> {
        if self.started.elapsed() >= room::LIFETIME {
            return Err(timeout());
        }
        match &self.links {
            Links::Hosted(group) => {
                for stream in &group.channels {
                    lan::pending(stream.tcp())?;
                }
            }
            Links::Direct(links) => {
                for link in links {
                    if let Socket::Lan(tcp) = &link.socket {
                        lan::pending(tcp)?;
                    }
                }
            }
        }
        Ok(())
    }

    pub fn partial_record(&self) -> bool {
        match &self.links {
            Links::Hosted(group) => group.partial != 0,
            Links::Direct(_) => self.partial != 0,
        }
    }

    pub fn remotes(&self) -> impl Iterator<Item = Endpoint> + use<> {
        let local = self.local;
        let count = match &self.links {
            Links::Hosted(group) => group.count(),
            Links::Direct(links) => links.len() + 1,
        };
        (0..count - 1).map(move |index| remote(local, index))
    }

    fn mac(
        agreement: &[u8; 32],
        link: &Connection,
        from: Endpoint,
        phase: Phase,
        payload: &[u8],
    ) -> Hmac<Sha256> {
        let mut mac = link.key.clone();
        mac.update(b"AX.direct.1");
        mac.update(&from.session.to_le_bytes());
        mac.update(&[from.peer, phase as u8]);
        mac.update(agreement);
        mac.update(payload);
        mac
    }

    pub fn ready(&mut self, agreement: [u8; 32]) -> Result<()> {
        self.agreement = agreement;
        // Direct links bind the digest in the per-pair MAC. In an already
        // authenticated TLS room the players compare the digest explicitly.
        let digest: &[u8] = if matches!(self.links, Links::Hosted(_)) {
            &agreement
        } else {
            &[]
        };
        if self
            .exchange(Phase::Ready, digest)?
            .iter()
            .any(|(_, v)| v != digest)
        {
            return Err(Failure::input("incompatible_setup", "peer"));
        }
        Ok(())
    }

    // Every blocking send and receive in a round shares one wait. Paced
    // inputs are nonblocking and track the missing row across polls instead.
    fn deadline(&self, wait: Option<Instant>) -> Result<Instant> {
        let end = wait.unwrap_or_else(Instant::now) + WAIT;
        let end = self.timeout.map_or(end, |t| end.min(self.started + t));
        time_left(end)?;
        Ok(end)
    }

    pub fn exchange(&mut self, phase: Phase, payload: &[u8]) -> Result<Vec<(Endpoint, Vec<u8>)>> {
        let started = Instant::now();
        self.send(phase, payload, Some(started))?;
        self.remotes()
            .enumerate()
            .map(|(i, remote)| {
                let data = self
                    .receive(i, phase, payload.len(), Some(started))?
                    .ok_or_else(timeout)?
                    .to_vec();
                Ok((remote, data))
            })
            .collect()
    }

    pub fn nonblocking(&self, enabled: bool) -> Result<()> {
        let links = match &self.links {
            Links::Hosted(group) => {
                return group
                    .channels
                    .iter()
                    .try_for_each(|stream| stream.tcp().set_nonblocking(enabled).map_err(lost));
            }
            Links::Direct(links) => links,
        };
        for link in links {
            match &link.socket {
                Socket::Loopback(s) => s.set_nonblocking(enabled),
                Socket::Lan(s) => s.set_nonblocking(enabled),
            }
            .map_err(lost)?;
        }
        Ok(())
    }

    pub fn forward_input(&mut self, len: usize, wait: Option<Instant>) -> Result<()> {
        let deadline = wait.map(|start| self.deadline(Some(start))).transpose()?;
        if let Links::Hosted(group) = &mut self.links {
            group.forward(len, deadline)?;
        }
        Ok(())
    }

    pub fn flush_inputs(&mut self) -> Result<()> {
        if let Links::Hosted(group) = &mut self.links {
            group.flush_inputs()?;
        }
        Ok(())
    }

    pub fn send(&mut self, phase: Phase, payload: &[u8], wait: Option<Instant>) -> Result<()> {
        if payload.len() > MAX_PAYLOAD {
            return Err(Failure::input("peer_length", "peer"));
        }
        let deadline = self.deadline(wait)?;
        let links = match &mut self.links {
            Links::Hosted(group) => return group.send(phase, payload, wait.map(|_| deadline)),
            Links::Direct(links) => &*links,
        };
        let mut buf = [0; TAG + MAX_PAYLOAD];
        let size = TAG + payload.len();
        buf[TAG..size].copy_from_slice(payload);
        for link in links {
            let tag = Self::mac(&self.agreement, link, self.local, phase, payload)
                .finalize()
                .into_bytes();
            buf[..TAG].copy_from_slice(&tag);
            let left = time_left(deadline)?;
            match &link.socket {
                Socket::Loopback(s) => {
                    if wait.is_some() {
                        s.set_write_timeout(Some(left)).map_err(lost)?;
                    }
                    if s.send(&buf[..size]).map_err(lost)? != size {
                        return Err(Failure::host("short_send", "peer"));
                    }
                }
                Socket::Lan(s) => {
                    let mut s = s;
                    if wait.is_some() {
                        s.set_write_timeout(Some(left)).map_err(lost)?;
                    }
                    s.write_all(&buf[..size]).map_err(lan::io_error)?;
                }
            }
            self.sent += size;
        }
        Ok(())
    }

    pub fn receive(
        &mut self,
        i: usize,
        phase: Phase,
        len: usize,
        wait: Option<Instant>,
    ) -> Result<Option<&[u8]>> {
        if len > MAX_PAYLOAD {
            return Err(Failure::input("peer_length", "peer"));
        }
        let deadline = self.deadline(wait)?;
        let source = remote(self.local, i);
        let link = match &mut self.links {
            Links::Hosted(group) => {
                return group.receive(source.peer, phase, len, wait.map(|_| deadline));
            }
            Links::Direct(links) => &links[i],
        };
        let size = TAG + len;
        // Only completed records reach the MAC or the input cursor. A TCP read
        // can end mid-record or deliver several ticks in a single burst.
        loop {
            let left = time_left(deadline)?;
            let read = match &link.socket {
                Socket::Loopback(s) => {
                    if wait.is_some() {
                        s.set_read_timeout(Some(left)).map_err(lost)?;
                    }
                    s.recv(&mut self.incoming[..=size])
                }
                Socket::Lan(s) => {
                    if wait.is_some() {
                        s.set_read_timeout(Some(left)).map_err(lost)?;
                    }
                    let mut s = s;
                    s.read(&mut self.incoming[self.partial..size])
                }
            };
            let n = match read {
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && wait.is_none() => {
                    return Ok(None);
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) =>
                {
                    return Err(timeout());
                }
                Err(e) if matches!(link.socket, Socket::Lan(_)) => return Err(lan::io_error(e)),
                Err(e) => return Err(lost(e)),
            };
            self.received += n;
            time_left(deadline)?;
            if self.partial + n == size {
                self.partial = 0;
                break;
            }
            if matches!(link.socket, Socket::Loopback(_)) {
                return Err(Failure::input("peer_length", "peer"));
            }
            if n == 0 {
                return Err(Failure::host("peer_disconnected", "peer"));
            }
            self.partial += n;
        }
        let (tag, data) = self.incoming[..size].split_at(TAG);
        Self::mac(&self.agreement, link, source, phase, data)
            .verify_slice(tag)
            .map_err(|_| Failure::input("peer_authentication", "peer"))?;
        Ok(Some(data))
    }
}

#[cfg(desktop)]
mod invitation;
#[cfg(desktop)]
pub(crate) use invitation::Invitation;

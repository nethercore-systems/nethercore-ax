//! One connected loopback socket per other owner, in peer order. No retry queue:
//! a missing, unexpected or invalid record terminates this development run.
use super::{Failure, Instant, Result, TIMEOUT, files};
use ax_core::{
    input::MAX_SLOTS,
    peer::{Endpoint, TICK_PACKET},
};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::{
    io::{self, Read},
    net::{Ipv4Addr, UdpSocket},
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

#[derive(Clone, Copy)]
pub enum Phase {
    Offer = 1,
    Ready,
    Input,
    Done,
}

struct Connection {
    socket: UdpSocket,
    key: Hmac<Sha256>,
    remote: Endpoint,
}

pub struct Wire {
    links: Vec<Connection>,
    pub local: Endpoint,
    pub slot: u8,
    pub sent: usize,
    pub received: usize,
    pub started: Instant,
    pub(super) timeout: Option<Duration>,
    agreement: [u8; 32],
    // Reuse one datagram for every owner and tick. The extra byte detects truncation.
    incoming: [u8; TAG + MAX_PAYLOAD + 1],
}

pub(super) fn timeout() -> Failure {
    Failure::host("peer_timeout", "peer")
}

fn lost(_: io::Error) -> Failure {
    Failure::host("peer_io", "peer")
}

// Bootstrap is a trusted parent pipe, not a CLI secret, file or network
// message. On timeout the one-shot Console exits; the reader owns no socket.
fn tickets(count: usize) -> Result<Vec<[u8; 44]>> {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .spawn(move || {
            let mut bytes = vec![[0; 44]; count];
            if io::stdin().read_exact(bytes.as_flattened_mut()).is_ok() {
                let _ = tx.send(bytes);
            }
        })
        .map_err(lost)?;
    rx.recv_timeout(WAIT)
        .map_err(|_| Failure::host("missing_ticket", "peer"))
}

impl Wire {
    pub fn open(dir: &Path, port: u16, count: usize) -> Result<Self> {
        #[cfg(test)]
        crate::compile_tests::device_boundary();
        let started = Instant::now();
        let mut sockets = Vec::with_capacity(count);
        let mut ports = Vec::with_capacity(2 * count);
        for i in 0..count {
            let socket = UdpSocket::bind((LOCAL, if i == 0 { port } else { 0 })).map_err(lost)?;
            ports.extend(socket.local_addr().map_err(lost)?.port().to_le_bytes());
            sockets.push(socket);
        }
        files::publish_bytes(dir, "bound", &ports).map_err(lost)?;
        let bytes = tickets(count);
        std::fs::remove_file(dir.join("bound")).map_err(lost)?;
        Self::from_tickets(sockets, bytes?, started)
    }

    #[cfg(windows)]
    fn connect(socket: UdpSocket, bytes: [u8; 44], started: Instant) -> Result<Self> {
        Self::from_tickets(vec![socket], vec![bytes], started)
    }

    fn from_tickets(
        sockets: Vec<UdpSocket>,
        tickets: Vec<[u8; 44]>,
        started: Instant,
    ) -> Result<Self> {
        let invalid = || Failure::input("invalid_ticket", "peer");
        let first = tickets.first().ok_or_else(invalid)?;
        let peer = first[0];
        let slot = first[1];
        if sockets.len() != tickets.len()
            || tickets.len() >= MAX_SLOTS
            || usize::from(peer) > tickets.len()
            || !(1..=MAX_SLOTS as u8).contains(&slot)
        {
            return Err(invalid());
        }
        let session = u64::from_le_bytes(first[4..12].try_into().unwrap());
        let mut links = Vec::with_capacity(tickets.len());
        for (i, (socket, bytes)) in sockets.into_iter().zip(&tickets).enumerate() {
            let other = u16::from_le_bytes([bytes[2], bytes[3]]);
            if bytes[..2] != first[..2]
                || bytes[4..12] != first[4..12]
                || other == 0
                || other == socket.local_addr().map_err(lost)?.port()
            {
                return Err(invalid());
            }
            socket.connect((LOCAL, other)).map_err(lost)?;
            socket.set_write_timeout(Some(WAIT)).map_err(lost)?;
            // Skip our own ID. The parent supplies one pairwise ticket per link.
            let remote = i as u8 + u8::from(i >= usize::from(peer));
            links.push(Connection {
                socket,
                key: Hmac::new_from_slice(&bytes[12..]).expect("32-byte session key"),
                remote: Endpoint {
                    session,
                    peer: remote,
                },
            });
        }
        Ok(Self {
            links,
            local: Endpoint { session, peer },
            slot,
            sent: 0,
            received: 0,
            started,
            timeout: Some(TIMEOUT),
            agreement: [0; 32],
            incoming: [0; TAG + MAX_PAYLOAD + 1],
        })
    }

    pub fn remotes(&self) -> impl Iterator<Item = Endpoint> + '_ {
        self.links.iter().map(|link| link.remote)
    }

    fn mac(&self, link: &Connection, from: Endpoint, phase: Phase, payload: &[u8]) -> Hmac<Sha256> {
        let mut mac = link.key.clone();
        mac.update(b"AX.direct.1");
        mac.update(&from.session.to_le_bytes());
        mac.update(&[from.peer, phase as u8]);
        mac.update(&self.agreement);
        mac.update(payload);
        mac
    }

    pub fn ready(&mut self, agreement: [u8; 32]) -> Result<()> {
        self.agreement = agreement;
        self.exchange(Phase::Ready, &[]).map(|_| ())
    }

    fn remaining(&self) -> Result<Duration> {
        let Some(limit) = self.timeout else {
            // Live play ends on exit or a lost peer. Every exchange and
            // missing input still has its own deadline.
            return Ok(WAIT);
        };
        limit
            .checked_sub(self.started.elapsed())
            .filter(|d| !d.is_zero())
            .ok_or_else(timeout)
    }

    pub fn exchange(&mut self, phase: Phase, payload: &[u8]) -> Result<Vec<(Endpoint, Vec<u8>)>> {
        let started = Instant::now();
        self.send(phase, payload)?;
        (0..self.links.len())
            .map(|i| {
                let data = self
                    .receive(i, phase, payload.len(), Some(started))?
                    .ok_or_else(timeout)?
                    .to_vec();
                Ok((self.links[i].remote, data))
            })
            .collect()
    }

    pub fn nonblocking(&self, enabled: bool) -> Result<()> {
        for link in &self.links {
            link.socket.set_nonblocking(enabled).map_err(lost)?;
        }
        Ok(())
    }

    pub fn send(&mut self, phase: Phase, payload: &[u8]) -> Result<()> {
        self.remaining()?;
        if payload.len() > MAX_PAYLOAD {
            return Err(Failure::input("peer_length", "peer"));
        }
        let mut buf = [0; TAG + MAX_PAYLOAD];
        let size = TAG + payload.len();
        buf[TAG..size].copy_from_slice(payload);
        for link in &self.links {
            let tag = self
                .mac(link, self.local, phase, payload)
                .finalize()
                .into_bytes();
            buf[..TAG].copy_from_slice(&tag);
            if link.socket.send(&buf[..size]).map_err(lost)? != size {
                return Err(Failure::host("short_send", "peer"));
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
        let remaining = self.remaining()?;
        if len > MAX_PAYLOAD {
            return Err(Failure::input("peer_length", "peer"));
        }
        let link = &self.links[i];
        if let Some(started) = wait {
            // One deadline for the entire round, regardless of the owner count.
            let left = WAIT
                .checked_sub(started.elapsed())
                .filter(|d| !d.is_zero())
                .ok_or_else(timeout)?;
            link.socket
                .set_read_timeout(Some(remaining.min(left)))
                .map_err(lost)?;
        }
        let size = TAG + len;
        let n = match link.socket.recv(&mut self.incoming[..=size]) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => return Err(timeout()),
            Err(e) => return Err(lost(e)),
        };
        self.received += n;
        self.remaining()?;
        if n != size {
            return Err(Failure::input("peer_length", "peer"));
        }
        let (tag, data) = self.incoming[..n].split_at(TAG);
        self.mac(link, link.remote, phase, data)
            .verify_slice(tag)
            .map_err(|_| Failure::input("peer_authentication", "peer"))?;
        Ok(Some(data))
    }
}

#[cfg(windows)]
mod invitation;
#[cfg(windows)]
pub(crate) use invitation::Invitation;

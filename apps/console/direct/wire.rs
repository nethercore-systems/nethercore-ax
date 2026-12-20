//! One private loopback datagram per direction per phase or input tick. No retry queue:
//! a missing, unexpected or invalid record terminates this development run.
use super::{Failure, Instant, Result, TIMEOUT, files};
use ax_core::peer::{Endpoint, MAX_PACKET};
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

#[derive(Clone, Copy)]
pub enum Phase {
    Offer = 1,
    Ready,
    Input,
    Done,
}

pub struct Wire {
    socket: UdpSocket,
    key: Hmac<Sha256>,
    pub local: Endpoint,
    pub remote: Endpoint,
    pub slot: u8,
    pub sent: usize,
    pub received: usize,
    pub started: Instant,
    pub(super) timeout: Option<Duration>,
    agreement: [u8; 32],
}

pub(super) fn timeout() -> Failure {
    Failure::host("peer_timeout", "peer")
}

fn lost(_: io::Error) -> Failure {
    Failure::host("peer_io", "peer")
}

// Bootstrap is a trusted parent pipe, not a CLI secret, file or network
// message. On timeout the one-shot Console exits; the reader owns no socket.
fn ticket() -> Result<[u8; 44]> {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .spawn(move || {
            let mut bytes = [0; 44];
            if io::stdin().read_exact(&mut bytes).is_ok() {
                let _ = tx.send(bytes);
            }
        })
        .map_err(lost)?;
    rx.recv_timeout(WAIT)
        .map_err(|_| Failure::host("missing_ticket", "peer"))
}

impl Wire {
    pub fn open(dir: &Path, port: u16) -> Result<Self> {
        #[cfg(test)]
        crate::compile_tests::device_boundary();
        let started = Instant::now();
        let socket = UdpSocket::bind((LOCAL, port)).map_err(lost)?;
        let port = socket.local_addr().map_err(lost)?.port();
        files::publish_bytes(dir, "bound", &port.to_le_bytes()).map_err(lost)?;
        let bytes = ticket();
        std::fs::remove_file(dir.join("bound")).map_err(lost)?;
        Self::connect(socket, bytes?, started)
    }

    pub(super) fn seats(&self) -> [(u8, u8); 2] {
        let owner = if self.slot == 1 {
            self.local.peer
        } else {
            self.remote.peer
        };
        [(1, owner), (2, 1 - owner)]
    }

    fn connect(socket: UdpSocket, bytes: [u8; 44], started: Instant) -> Result<Self> {
        let port = socket.local_addr().map_err(lost)?.port();
        let peer = bytes[0];
        let slot = bytes[1];
        let other = u16::from_le_bytes([bytes[2], bytes[3]]);
        if peer > 1 || !(1..=2).contains(&slot) || other == port || other == 0 {
            return Err(Failure::input("invalid_ticket", "peer"));
        }
        let session = u64::from_le_bytes(bytes[4..12].try_into().unwrap());
        socket.connect((LOCAL, other)).map_err(lost)?;
        Ok(Self {
            socket,
            key: Hmac::new_from_slice(&bytes[12..]).expect("32-byte session key"),
            local: Endpoint { session, peer },
            remote: Endpoint {
                session,
                peer: 1 - peer,
            },
            slot,
            sent: 0,
            received: 0,
            started,
            timeout: Some(TIMEOUT),
            agreement: [0; 32],
        })
    }

    fn mac(&self, from: Endpoint, phase: Phase, payload: &[u8]) -> Hmac<Sha256> {
        let mut mac = self.key.clone();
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

    pub fn exchange(&mut self, phase: Phase, payload: &[u8]) -> Result<Vec<u8>> {
        self.socket
            .set_write_timeout(Some(self.remaining()?.min(WAIT)))
            .map_err(lost)?;
        self.send(phase, payload)?;
        self.socket
            .set_read_timeout(Some(self.remaining()?.min(WAIT)))
            .map_err(lost)?;
        self.receive(phase, payload.len())?.ok_or_else(timeout)
    }

    pub fn nonblocking(&self, enabled: bool) -> Result<()> {
        self.socket.set_nonblocking(enabled).map_err(lost)
    }

    pub fn send(&mut self, phase: Phase, payload: &[u8]) -> Result<()> {
        self.remaining()?;
        if payload.len() > MAX_PACKET {
            return Err(Failure::input("peer_length", "peer"));
        }
        let tag = self.mac(self.local, phase, payload).finalize().into_bytes();
        let mut buf = [0; TAG + MAX_PACKET];
        let size = TAG + payload.len();
        buf[..TAG].copy_from_slice(&tag);
        buf[TAG..size].copy_from_slice(payload);
        if self.socket.send(&buf[..size]).map_err(lost)? != size {
            return Err(Failure::host("short_send", "peer"));
        }
        self.sent += size;
        Ok(())
    }

    pub fn receive(&mut self, phase: Phase, len: usize) -> Result<Option<Vec<u8>>> {
        self.remaining()?;
        if len > MAX_PACKET {
            return Err(Failure::input("peer_length", "peer"));
        }
        let size = TAG + len;
        // One extra byte detects truncation on systems that return a prefix.
        let mut buf = [0; TAG + MAX_PACKET + 1];
        let n = match self.socket.recv(&mut buf[..=size]) {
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
        let (tag, data) = buf[..n].split_at(TAG);
        self.mac(self.remote, phase, data)
            .verify_slice(tag)
            .map_err(|_| Failure::input("peer_authentication", "peer"))?;
        Ok(Some(data.to_vec()))
    }
}

#[cfg(windows)]
mod invitation;
#[cfg(windows)]
pub(crate) use invitation::Invitation;

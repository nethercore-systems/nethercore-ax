//! One pinned TLS connection per guest, reused after ROM admission. No
//! guest-to-guest addresses or listeners. Only the host forwards records.
//! Each Console still authenticates its setup and validates every input.
use super::{Failure, MAX_PAYLOAD, Phase, Result, TICK_PACKET, lan, time_left, timeout};
use ax_core::MAX_PREDICTION;
use rustls::StreamOwned;
use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    net::TcpStream,
    time::Instant,
};

pub(super) trait Channel: Read + Write + Send {
    fn tcp(&self) -> &TcpStream;
}

impl<C> Channel for StreamOwned<C, TcpStream>
where
    Self: Read + Write + Send,
{
    fn tcp(&self) -> &TcpStream {
        &self.sock
    }
}

// TLS authenticates both the header and content. The session and peer widths
// come from the agreed roster. No length or destination comes from a packet.
const HEADER: usize = 2;
type Record = [u8; HEADER + MAX_PAYLOAD];

pub(super) struct Hosted {
    local: u8,
    pub channels: Vec<Box<dyn Channel>>,
    widths: Vec<usize>,
    incoming: Record,
    pub partial: usize,
    // A host may send its next local tick before another guest's previous
    // tick arrives. Only guests can receive these out of order. Keep a
    // single prediction window and never block forwarding on a slow owner.
    deferred: VecDeque<Record>,
    held: usize,
    pub peak: usize,
    pub sent: usize,
    pub received: usize,
}

fn invalid() -> Failure {
    Failure::input("peer_packet", "peer")
}

impl Hosted {
    pub fn new(owners: &[u8], local: u8, channels: Vec<Box<dyn Channel>>) -> Self {
        let peers = usize::from(*owners.iter().max().unwrap()) + 1;
        let mut widths = vec![0; peers];
        for &owner in owners {
            widths[usize::from(owner)] += TICK_PACKET;
        }
        let capacity = if local != 0 && peers > 2 {
            MAX_PREDICTION
        } else {
            0
        };
        Self {
            local,
            channels,
            widths,
            incoming: [0; HEADER + MAX_PAYLOAD],
            partial: 0,
            deferred: VecDeque::with_capacity(capacity),
            held: 0,
            peak: 0,
            sent: 0,
            received: 0,
        }
    }

    pub fn count(&self) -> usize {
        self.widths.len()
    }

    pub fn send(&mut self, phase: Phase, data: &[u8], deadline: Option<Instant>) -> Result<()> {
        let mut record = [0; HEADER + MAX_PAYLOAD];
        record[..HEADER].copy_from_slice(&[phase as u8, self.local]);
        record[HEADER..HEADER + data.len()].copy_from_slice(data);
        self.sent += broadcast(&mut self.channels, &record[..HEADER + data.len()], deadline)?;
        Ok(())
    }

    // Caller has checked every seat, sequence, tick and sample in this row
    // with the regular peer codec. Never forward a partially valid row.
    pub fn forward(&mut self, len: usize, deadline: Option<Instant>) -> Result<()> {
        if self.local == 0 && self.channels.len() > 1 {
            self.sent += broadcast(&mut self.channels, &self.incoming[..HEADER + len], deadline)?;
        }
        Ok(())
    }

    pub fn receive(
        &mut self,
        from: u8,
        phase: Phase,
        len: usize,
        deadline: Option<Instant>,
    ) -> Result<Option<&[u8]>> {
        if let Some(i) = self.deferred.iter().position(|r| r[1] == from) {
            self.incoming = self.deferred.remove(i).unwrap();
            if self.incoming[0] != phase as u8 || self.partial != 0 {
                return Err(invalid());
            }
            self.held -= HEADER + len;
            return Ok(Some(&self.incoming[HEADER..HEADER + len]));
        }
        let index = if self.local == 0 {
            usize::from(from) - 1
        } else {
            0
        };
        loop {
            if !self.read_to(index, HEADER, deadline)? {
                return Ok(None);
            }
            let sender = self.incoming[1];
            if self.incoming[0] != phase as u8
                || sender == self.local
                || usize::from(sender) >= self.widths.len()
                || (self.local == 0 && sender != from)
            {
                return Err(invalid());
            }
            let size = if phase == Phase::Input {
                self.widths[usize::from(sender)]
            } else {
                len
            };
            let end = HEADER + size;
            if !self.read_to(index, end, deadline)? {
                return Ok(None);
            }
            self.partial = 0;
            if sender == from {
                if size != len {
                    return Err(invalid());
                }
                if phase != Phase::Input {
                    self.forward(len, deadline)?;
                }
                return Ok(Some(&self.incoming[HEADER..end]));
            }
            // Forwarded inputs are ordered. Only the host can be ahead.
            // Displays can become ready in any order.
            if !(phase == Phase::Loaded || (phase == Phase::Input && sender == 0))
                || self.deferred.len() >= MAX_PREDICTION
            {
                return Err(invalid());
            }
            self.deferred.push_back(self.incoming);
            self.held += end;
        }
    }

    fn read_to(&mut self, index: usize, end: usize, deadline: Option<Instant>) -> Result<bool> {
        let transport = &mut self.channels[index];
        while self.partial < end {
            if let Some(at) = deadline {
                transport
                    .tcp()
                    .set_read_timeout(Some(time_left(at)?))
                    .map_err(lan::io_error)?;
            }
            match transport.read(&mut self.incoming[self.partial..end]) {
                Ok(0) => return Err(Failure::host("peer_disconnected", "peer")),
                Ok(n) => {
                    self.partial += n;
                    self.received += n;
                    self.peak = self.peak.max(self.held + self.partial);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    return if deadline.is_none() {
                        Ok(false)
                    } else {
                        Err(timeout())
                    };
                }
                Err(e) => return Err(lan::io_error(e)),
            }
        }
        Ok(true)
    }
}

fn broadcast(
    channels: &mut [Box<dyn Channel>],
    record: &[u8],
    deadline: Option<Instant>,
) -> Result<usize> {
    let mut bytes = 0;
    let forward = channels.len() > 1;
    for (i, stream) in channels.iter_mut().enumerate() {
        // Channel i at the host belongs to guest i+1. A guest has exactly
        // one channel back to the host, including when the guest is #1.
        if forward && usize::from(record[1]) == i + 1 {
            continue;
        }
        if let Some(at) = deadline {
            stream
                .tcp()
                .set_write_timeout(Some(time_left(at)?))
                .map_err(lan::io_error)?;
        }
        stream
            .write_all(record)
            .and_then(|()| stream.flush())
            .map_err(lan::io_error)?;
        bytes += record.len();
    }
    Ok(bytes)
}

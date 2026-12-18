//! The hosting Console is the trusted parent. Only #223's bound port and
//! ticket cross the private launch pipes; all agreement and play use Wire.
use super::*;
use std::{
    io::Write,
    os::windows::io::AsRawHandle,
    process::{Child, Command, Stdio},
};

const MARKER: &str = "AX_CONSOLE_INVITED";

#[derive(Default)]
pub struct Invitation {
    child: Option<Child>,
    join: Option<UdpSocket>,
    started: Option<Instant>,
}

impl Invitation {
    pub fn invited() -> bool {
        std::env::var_os(MARKER).is_some() && crate::pipe_bytes(&io::stdin()).is_some()
    }

    pub fn begin(&mut self, join: bool) -> Result<()> {
        if join {
            let socket = UdpSocket::bind((LOCAL, 0)).map_err(lost)?;
            let port = socket.local_addr().map_err(lost)?.port();
            let mut output = io::stdout().lock();
            output
                .write_all(&port.to_le_bytes())
                .and_then(|_| output.flush())
                .map_err(lost)?;
            self.join = Some(socket);
        } else if self
            .child
            .as_mut()
            .map(Child::try_wait)
            .transpose()
            .map_err(lost)?
            .is_none_or(|exit| exit.is_some())
        {
            self.child = Some(
                Command::new(std::env::current_exe().map_err(lost)?)
                    .env(MARKER, "1")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .spawn()
                    .map_err(lost)?,
            );
        }
        self.started = Some(Instant::now());
        Ok(())
    }

    pub fn poll(&mut self, slot: u8) -> Result<Option<Wire>> {
        let Some(started) = self.started else {
            return Ok(None);
        };
        if let Some(child) = &mut self.child {
            let output = child.stdout.as_mut().unwrap();
            if !available(output, 2, started, TIMEOUT)? {
                return Ok(None);
            }
            let result = host(slot, output, child.stdin.as_mut().unwrap());
            self.started = None;
            return result.map(Some);
        }
        let mut bytes = [0; 44];
        let input = io::stdin();
        if !available(&input, 44, started, WAIT)? {
            return Ok(None);
        }
        input.lock().read_exact(&mut bytes).map_err(lost)?;
        if bytes[0] != 1 {
            return Err(Failure::input("invalid_ticket", "peer"));
        }
        self.started = None;
        Wire::connect(self.join.take().unwrap(), bytes, Instant::now()).map(Some)
    }
}

fn available(pipe: &impl AsRawHandle, len: u32, since: Instant, limit: Duration) -> Result<bool> {
    if since.elapsed() >= limit {
        return Err(Failure::host("peer_timeout", "peer"));
    }
    match crate::pipe_bytes(pipe) {
        Some(n) if n <= len => Ok(n == len),
        _ => Err(Failure::host("peer_io", "peer")),
    }
}

fn host(slot: u8, mut output: impl Read, mut input: impl Write) -> Result<Wire> {
    let mut bytes = [0; 44];
    let mut bound = [0; 2];
    output.read_exact(&mut bound).map_err(lost)?;
    let socket = UdpSocket::bind((LOCAL, 0)).map_err(lost)?;
    let port = socket.local_addr().map_err(lost)?.port();
    getrandom::getrandom(&mut bytes[4..]).map_err(|_| Failure::host("peer_random", "peer"))?;
    bytes[..2].copy_from_slice(&[1, 3 - slot]);
    bytes[2..4].copy_from_slice(&port.to_le_bytes());
    input.write_all(&bytes).map_err(lost)?;
    bytes[..2].copy_from_slice(&[0, slot]);
    bytes[2..4].copy_from_slice(&bound);
    Wire::connect(socket, bytes, Instant::now())
}

#[test]
fn private_tickets() {
    let (mut reader, mut writer) = io::pipe().unwrap();
    let (mut tickets, mut send) = io::pipe().unwrap();
    let mut last = None;
    for slot in [1, 2] {
        let start = Instant::now();
        let join = UdpSocket::bind((LOCAL, 0)).unwrap();
        assert!(!available(&reader, 2, start, WAIT).unwrap());
        writer
            .write_all(&join.local_addr().unwrap().port().to_le_bytes())
            .unwrap();
        assert!(available(&reader, 2, start, WAIT).unwrap());
        let a = host(slot, &mut reader, &mut send).unwrap();
        assert!(available(&tickets, 44, start, WAIT).unwrap());
        let mut bytes = [0; 44];
        tickets.read_exact(&mut bytes).unwrap();
        let b = Wire::connect(join, bytes, start).unwrap();
        assert_eq!((a.slot, b.slot), (slot, 3 - slot));
        assert_eq!(a.seats(), b.seats());
        assert!(a.local == b.remote);
        assert_eq!(
            a.socket.peer_addr().unwrap(),
            b.socket.local_addr().unwrap()
        );
        assert_eq!(
            b.socket.peer_addr().unwrap(),
            a.socket.local_addr().unwrap()
        );
        assert_ne!(last, Some(a.local.session));
        last = Some(a.local.session);
    }
    drop(writer);
    assert!(available(&reader, 2, Instant::now(), WAIT).is_err());
}

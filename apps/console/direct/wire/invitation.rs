//! The hosting Console is the trusted parent. Invitations suggest a seat
//! layout. Only the private pipes carry ports and tickets. Wire checks the
//! complete agreement, including every seat, before Game starts.
use super::*;
use std::{
    io::Write,
    os::windows::io::AsRawHandle,
    process::{Child, Command, Stdio},
};

const MARKER: &str = "AX_CONSOLE_INVITED";

#[derive(Default)]
pub struct Invitation {
    children: Vec<Child>,
    join: Vec<UdpSocket>,
    started: Option<Instant>,
    pub(crate) roster: Vec<u8>,
}

impl Invitation {
    pub fn connected() -> bool {
        crate::pipe_bytes(&io::stdin()).is_some()
    }

    // This non-secret hint preselects seats in the invited launcher. The
    // expected owner must still match the ticket read from the parent pipe.
    pub fn guest() -> Option<(u8, Self)> {
        let hint = std::env::var(MARKER).ok()?;
        let (id, list) = hint.split_once(':')?;
        let id = id.parse::<u8>().ok()?;
        let slots = list.split(',').count();
        if id == 0 || slots > MAX_SLOTS || !Self::connected() {
            return None;
        }
        let roster = super::super::seat_owners(list, slots).ok()?;
        roster.contains(&id).then_some((
            id,
            Self {
                roster,
                ..Self::default()
            },
        ))
    }

    fn invite(&mut self, owners: &[u8], remotes: usize) -> Result<()> {
        // A rejected seed or cartridge can be corrected in the same windows.
        if self.roster == owners && self.children.len() == remotes {
            let mut alive = true;
            for child in &mut self.children {
                alive &= child.try_wait().map_err(lost)?.is_none();
            }
            if alive {
                return Ok(());
            }
        }
        self.children.clear();
        let exe = std::env::current_exe().map_err(lost)?;
        let seats = owners
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(",");
        for id in 1..=remotes {
            self.children.push(
                Command::new(&exe)
                    .env(MARKER, format!("{id}:{seats}"))
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .spawn()
                    .map_err(lost)?,
            );
        }
        self.roster = owners.to_vec();
        Ok(())
    }

    pub fn poll(&mut self, owners: &[u8], owner: u8) -> Result<Option<Wire>> {
        let remotes = usize::from(*owners.iter().max().expect("validated multiplayer seats"));
        if self.started.is_none() {
            if owner == 0 {
                self.invite(owners, remotes)?;
            } else {
                self.join = publish(io::stdout().lock(), remotes)?;
            }
            self.started = Some(Instant::now());
        }
        let started = self.started.unwrap();
        // Allow time for every invited person to select a ROM and session.
        // The short Wire deadline begins only once everyone has joined.
        let selection = TIMEOUT * remotes as u32;
        if owner == 0 {
            let mut ready = true;
            for child in &mut self.children {
                // Exited children can leave unread ports buffered in stdout.
                if child.try_wait().map_err(lost)?.is_some() {
                    return Err(Failure::host("peer_io", "peer"));
                }
                ready &= available(
                    child.stdout.as_ref().unwrap(),
                    2 * remotes as u32,
                    started,
                    selection,
                )?;
            }
            if !ready {
                return Ok(None);
            }
            let pipes = self
                .children
                .iter_mut()
                .map(|child| {
                    (
                        child.stdout.as_mut().unwrap() as &mut dyn Read,
                        child.stdin.as_mut().unwrap() as &mut dyn Write,
                    )
                })
                .collect();
            self.started = None;
            return host(owners, pipes).map(Some);
        }
        let input = io::stdin();
        let limit = if remotes == 1 { WAIT } else { selection };
        if !available(&input, 44 * remotes as u32, started, limit)? {
            return Ok(None);
        }
        let mut bytes = vec![[0; 44]; remotes];
        input
            .lock()
            .read_exact(bytes.as_flattened_mut())
            .map_err(lost)?;
        if bytes[0][0] != owner {
            return Err(Failure::input("invalid_ticket", "peer"));
        }
        self.started = None;
        Wire::from_tickets(std::mem::take(&mut self.join), bytes, Instant::now()).map(Some)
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

fn publish(mut output: impl Write, remotes: usize) -> Result<Vec<UdpSocket>> {
    let (sockets, ports) = Wire::bind(0, remotes)?;
    output
        .write_all(&ports)
        .and_then(|_| output.flush())
        .map_err(lost)?;
    Ok(sockets)
}

fn host(owners: &[u8], mut guests: Vec<(&mut dyn Read, &mut dyn Write)>) -> Result<Wire> {
    let remotes = guests.len();
    let (sockets, bound) = Wire::bind(0, remotes)?;
    let mut ports = vec![bound];
    for (output, _) in &mut guests {
        let mut row = vec![0; 2 * remotes];
        output.read_exact(&mut row).map_err(lost)?;
        ports.push(row);
    }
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
                let k = 2 * (local - usize::from(local > other));
                bytes[..2].copy_from_slice(&[local as u8, first[local]]);
                bytes[2..4].copy_from_slice(&ports[other][k..k + 2]);
                tickets[local].push(bytes);
            }
        }
    }
    for ((_, input), row) in guests.iter_mut().zip(&tickets[1..]) {
        input.write_all(row.as_flattened()).map_err(lost)?;
    }
    Wire::from_tickets(sockets, tickets.swap_remove(0), Instant::now())
}

#[test]
fn private_tickets() {
    let (mut reader, mut writer) = io::pipe().unwrap();
    let (mut tickets, mut send) = io::pipe().unwrap();
    let mut last = None;
    for first in [[1, 2], [2, 1], [1, 3], [4, 1], [1, 16]] {
        let start = Instant::now();
        assert!(!available(&reader, 2, start, WAIT).unwrap());
        let join = publish(&mut writer, 1).unwrap();
        assert!(available(&reader, 2, start, WAIT).unwrap());
        let mut owners = vec![u8::from(first[1] == 1); *first.iter().max().unwrap() as usize];
        *owners.last_mut().unwrap() = 1 - owners[0];
        let a = host(&owners, vec![(&mut reader, &mut send)]).unwrap();
        assert!(available(&tickets, 44, start, WAIT).unwrap());
        let mut bytes = [0; 44];
        tickets.read_exact(&mut bytes).unwrap();
        let b = Wire::from_tickets(join, vec![bytes], start).unwrap();
        assert_eq!([a.slot, b.slot], first);
        assert_eq!(a.links[0].remote, b.local);
        assert_eq!(a.local, b.links[0].remote);
        assert_eq!(
            a.links[0].socket.peer_addr().unwrap(),
            b.links[0].socket.local_addr().unwrap()
        );
        assert_eq!(
            b.links[0].socket.peer_addr().unwrap(),
            a.links[0].socket.local_addr().unwrap()
        );
        assert_ne!(last, Some(a.local.session));
        last = Some(a.local.session);
    }
    drop(writer);
    assert!(available(&reader, 2, Instant::now(), WAIT).is_err());
}
#[test]
fn three_consoles() {
    let owners = [0, 1, 0, 2];
    let mut p1 = vec![];
    let mut p2 = vec![];
    let one = publish(&mut p1, 2).unwrap();
    let two = publish(&mut p2, 2).unwrap();
    let mut keys1 = vec![];
    let mut keys2 = vec![];
    let a = host(
        &owners,
        vec![
            (&mut p1.as_slice(), &mut keys1),
            (&mut p2.as_slice(), &mut keys2),
        ],
    )
    .unwrap();
    let connect = |sockets, bytes: Vec<u8>| {
        let rows = bytes
            .chunks_exact(44)
            .map(|r| r.try_into().unwrap())
            .collect();
        Wire::from_tickets(sockets, rows, Instant::now()).unwrap()
    };
    let b = connect(one, keys1);
    let c = connect(two, keys2);
    assert_eq!([a.slot, b.slot, c.slot], [1, 2, 4]);
    let mut consoles = [a, b, c];
    for console in &mut consoles {
        console
            .send(Phase::Offer, &[console.local.peer], Some(Instant::now()))
            .unwrap();
    }
    for console in &mut consoles {
        for i in 0..2 {
            let from = console.links[i].remote.peer;
            assert_eq!(
                console
                    .receive(i, Phase::Offer, 1, Some(Instant::now()))
                    .unwrap()
                    .unwrap(),
                [from]
            );
        }
    }
}
#[test]
fn cancelled_pipes() {
    let start = Instant::now();
    let (mut port, output) = io::pipe().unwrap();
    let (input, mut ticket) = io::pipe().unwrap();
    assert_eq!(
        available(&port, 2, start, Duration::ZERO)
            .unwrap_err()
            .reason,
        "peer_timeout"
    );
    let socket = publish(output, 1).unwrap();
    assert!(available(&port, 2, start, WAIT).unwrap());
    assert_eq!(
        available(&input, 44, start, Duration::ZERO)
            .unwrap_err()
            .reason,
        "peer_timeout"
    );
    // Child exit with a queued port cannot complete even a racing Host.
    drop((input, socket));
    assert!(host(&[0, 1], vec![(&mut port, &mut ticket)]).is_err());
    assert!(available(&port, 2, start, WAIT).is_err());
    // Host cancellation before publication, then with a pending Join.
    for after in [false, true] {
        let (port, mut output) = io::pipe().unwrap();
        let (input, ticket) = io::pipe().unwrap();
        let _join = after.then(|| publish(&mut output, 1).unwrap());
        drop((port, ticket));
        assert!(available(&input, 44, start, WAIT).is_err());
        assert!(publish(output, 1).is_err());
    }
}

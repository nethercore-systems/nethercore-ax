//! The hosting Console is the trusted parent. Invitations suggest a seat
//! layout. Only the private pipes carry ports and tickets. Wire checks the
//! complete agreement, including every seat, before Game starts.
use super::*;
use crate::input;
use ax_core::game::Context;
use std::{
    io::Write,
    process::{Child, Command, Stdio},
};

const MARKER: &str = "AX_CONSOLE_INVITED";

#[derive(Default)]
pub struct Invitation {
    children: Vec<Child>,
    join: Vec<UdpSocket>,
    announced: bool,
    pub(crate) roster: Vec<u8>,
    // Non-secret menu hints only. The agreement still checks the full context.
    pub(crate) preset: Option<([u8; 32], usize, Context)>,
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
        let (list, preset) = match list.split_once(':') {
            Some((list, hint)) => {
                let (digest, index, session): ([u8; 32], usize, input::Session) =
                    serde_json::from_str(hint).ok()?;
                let context = input::checked_session(session).ok()?;
                (list, Some((digest, index, context)))
            }
            None => (list, None),
        };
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
                preset,
                ..Self::default()
            },
        ))
    }

    fn invite(
        &mut self,
        owners: &[u8],
        remotes: usize,
        preset: Option<([u8; 32], usize, &Context)>,
    ) -> Result<()> {
        // A rejected seed or cartridge can be corrected in the same windows.
        if self.roster == owners
            && self.children.len() == remotes
            && self.preset.as_ref().map(|(digest, i, c)| (*digest, *i, c)) == preset
        {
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
        let hint = preset.map_or_else(String::new, |(digest, index, context)| {
            let choice = (digest, index, input::Session::from(context));
            format!(":{}", serde_json::to_string(&choice).unwrap())
        });
        for id in 1..=remotes {
            self.children.push(
                Command::new(&exe)
                    .env(MARKER, format!("{id}:{seats}{hint}"))
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .spawn()
                    .map_err(lost)?,
            );
        }
        self.roster = owners.to_vec();
        self.preset = preset.map(|(digest, i, c)| (digest, i, c.clone()));
        Ok(())
    }

    pub fn poll(
        &mut self,
        owners: &[u8],
        owner: u8,
        preset: Option<([u8; 32], usize, &Context)>,
    ) -> Result<Option<Wire>> {
        let remotes = usize::from(*owners.iter().max().expect("validated multiplayer seats"));
        if !self.announced {
            if owner == 0 {
                self.invite(owners, remotes, preset)?;
            } else {
                self.join = publish(io::stdout().lock(), remotes)?;
            }
            self.announced = true;
        }
        // File selection is interactive. Cancel and closed pipes end the
        // invitation. Wire's deadlines start after everyone has joined.
        if owner == 0 {
            let mut ready = true;
            for child in &mut self.children {
                // Exited children can leave unread ports buffered in stdout.
                if child.try_wait().map_err(lost)?.is_some() {
                    return Err(Failure::host("peer_io", "peer"));
                }
                ready &= available(child.stdout.as_ref().unwrap(), 2 * remotes as u32)?;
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
            self.announced = false;
            return host(owners, pipes).map(Some);
        }
        let input = io::stdin();
        if !available(&input, 44 * remotes as u32)? {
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
        self.announced = false;
        Wire::from_tickets(std::mem::take(&mut self.join), bytes, Instant::now()).map(Some)
    }
}

fn available(pipe: &impl crate::RawPipe, len: u32) -> Result<bool> {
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
    let mut tickets = issue(owners, &ports, false)?;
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
        assert!(!available(&reader, 2).unwrap());
        let join = publish(&mut writer, 1).unwrap();
        assert!(available(&reader, 2).unwrap());
        let mut owners = vec![u8::from(first[1] == 1); *first.iter().max().unwrap() as usize];
        *owners.last_mut().unwrap() = 1 - owners[0];
        let a = host(&owners, vec![(&mut reader, &mut send)]).unwrap();
        assert!(available(&tickets, 44).unwrap());
        let mut bytes = [0; 44];
        tickets.read_exact(&mut bytes).unwrap();
        let b = Wire::from_tickets(join, vec![bytes], start).unwrap();
        assert_eq!([a.slot, b.slot], first);
        assert_eq!(a.remotes().next(), Some(b.local));
        assert_eq!(b.remotes().next(), Some(a.local));
        let (super::Links::Direct(left), super::Links::Direct(right)) = (&a.links, &b.links) else {
            panic!("desktop invitations must stay direct");
        };
        let (Socket::Loopback(host), Socket::Loopback(join)) = (&left[0].socket, &right[0].socket)
        else {
            panic!("desktop invitations must stay on loopback");
        };
        assert_eq!(host.peer_addr().unwrap(), join.local_addr().unwrap());
        assert_eq!(join.peer_addr().unwrap(), host.local_addr().unwrap());
        assert_ne!(last, Some(a.local.session));
        last = Some(a.local.session);
    }
    drop(writer);
    // A child another test forks shares the write end until it execs.
    let closed = Instant::now();
    while available(&reader, 2).is_ok() {
        assert!(closed.elapsed().as_secs() < 5, "a closed pipe must hang up");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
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
            let from = console.remotes().nth(i).unwrap().peer;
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
    let (mut port, output) = io::pipe().unwrap();
    let (input, mut ticket) = io::pipe().unwrap();
    assert!(!available(&port, 2).unwrap());
    let socket = publish(output, 1).unwrap();
    assert!(available(&port, 2).unwrap());
    assert!(!available(&input, 44).unwrap());
    // Child exit with a queued port cannot complete even a racing Host.
    drop((input, socket));
    assert!(host(&[0, 1], vec![(&mut port, &mut ticket)]).is_err());
    assert!(available(&port, 2).is_err());
    // Host cancellation before publication, then with a pending Join.
    for after in [false, true] {
        let (port, mut output) = io::pipe().unwrap();
        let (input, ticket) = io::pipe().unwrap();
        let _join = after.then(|| publish(&mut output, 1).unwrap());
        drop((port, ticket));
        assert!(available(&input, 44).is_err());
        assert!(publish(output, 1).is_err());
    }
}

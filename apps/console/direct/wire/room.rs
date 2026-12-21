//! An invited playtest first stages a cartridge over a private TLS connection.
//! Admit the exact bytes locally, then hand the ordinary LAN player the same
//! independent input streams and pair tickets as the provisioned peer command.
mod tls;

use super::{Failure, Result, WAIT, Wire, issue, lan, lost, timeout};
use crate::{
    MAX_PACKAGED_BYTES,
    direct::{self, Installation},
    input, launch, usage,
};
use ax_core::{
    cartridge::budget::{Package, Packages},
    game::Context,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpListener},
    sync::Arc,
    time::Instant,
};
pub(crate) use tls::{CODE_LIMIT, Host, Invite, LIFETIME, Stop};

#[cfg(windows)]
fn pipe(handle: &impl std::os::windows::io::AsRawHandle) -> bool {
    use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};
    // SAFETY: the standard stream retains ownership throughout this call.
    unsafe { GetFileType(handle.as_raw_handle()) == FILE_TYPE_PIPE }
}
#[cfg(unix)]
fn pipe(handle: &impl std::os::fd::AsFd) -> bool {
    use std::os::unix::fs::FileTypeExt;
    handle
        .as_fd()
        .try_clone_to_owned()
        .and_then(|fd| std::fs::File::from(fd).metadata())
        .is_ok_and(|m| m.file_type().is_fifo())
}

// Scripted play uses one length-prefixed code on a private pipe. Never
// accept secrets in argv or write them to a terminal, file or receipt.
pub(crate) fn publish(invite: &Invite) -> Result<()> {
    let output = io::stdout();
    if !pipe(&output) {
        return Err(usage("Share requires a private output pipe."));
    }
    let code = invite.code();
    let mut out = output.lock();
    send(&mut out, &(code.len() as u16).to_le_bytes())?;
    send(&mut out, code.as_bytes())
}

pub(crate) fn receive_code() -> Result<Invite> {
    if !pipe(&io::stdin()) {
        return Err(usage("Receive requires a private input pipe."));
    }
    let bytes = super::from_parent(|stream| {
        let mut header = [0; 2];
        stream.read_exact(&mut header)?;
        let mut buf = vec![0; usize::from(u16::from_le_bytes(header)).min(CODE_LIMIT + 1)];
        stream.read_exact(&mut buf)?;
        Ok(buf)
    })?;
    Invite::parse(std::str::from_utf8(&bytes).map_err(|_| invalid())?)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Offer {
    title: String,
    bytes: usize,
    digest: [u8; 32],
    session: input::Session,
    owners: Vec<u8>,
    peers: Vec<Ipv4Addr>,
}

// Never send project paths or the original session file. Even a locally
// supplied session is reduced to the validated fields of the match.
#[derive(Clone)]
pub(crate) struct Game {
    pub owners: Vec<u8>,
    pub context: Context,
    pub digest: [u8; 32],
    pub title: String,
    rom: Arc<Package>,
}

fn title(installation: &Installation<'_>) -> String {
    installation
        .title()
        .unwrap_or("Untitled cartridge")
        .chars()
        .take(48)
        .collect()
}

fn allocate(storage: &Packages, size: usize) -> Result<Package> {
    storage
        .allocate(size)
        .ok_or_else(|| Failure::host("memory_budget", "rom"))
}

impl Game {
    // Read exactly one regular file, once. The host may explicitly offer the
    // same immutable bytes again even after the author replaces the file.
    pub fn read<'a>(
        budgets: &'a crate::Budgets,
        storage: &Packages,
        mut file: File,
        context: &Context,
        owners: &[u8],
    ) -> Result<(Self, Installation<'a>)> {
        if !direct::valid_owners(owners, context.teams.len()) {
            return Err(invalid());
        }
        let failed = |_| Failure::host("read_failed", "rom");
        let size = file.metadata().map_err(failed)?.len();
        if size > MAX_PACKAGED_BYTES as u64 {
            return Err(Failure::input("too_large", "rom"));
        }
        let mut rom = allocate(storage, size as usize)?;
        file.read_exact(&mut rom).map_err(failed)?;
        if file.read(&mut [0]).map_err(failed)? != 0 {
            return Err(Failure::input("changed_rom", "rom"));
        }
        let installation =
            Installation::staged(budgets, &rom, context).map_err(direct::admission)?;
        let game = Self {
            title: title(&installation),
            context: context.clone(),
            owners: owners.to_vec(),
            digest: installation.rom_sha256().try_into().unwrap(),
            rom: Arc::new(rom),
        };
        Ok((game, installation))
    }

    #[cfg(windows)]
    pub fn reinstall<'a>(&self, budgets: &'a crate::Budgets) -> Result<Installation<'a>> {
        Installation::staged(budgets, &self.rom, &self.context).map_err(direct::admission)
    }
    pub fn size(&self) -> usize {
        self.rom.len()
    }
}

#[derive(Clone)]
pub(crate) struct Preview {
    pub title: String,
    pub bytes: usize,
    pub digest: [u8; 32],
    pub context: Context,
    pub hash: String,
    pub owners: Vec<u8>,
    pub owner: u8,
    pub peers: Vec<Ipv4Addr>,
}

impl Preview {
    pub fn admit<'a>(
        &self,
        budgets: &'a crate::Budgets,
        bytes: &Package,
    ) -> Result<Installation<'a>> {
        if self.bytes != bytes.len() {
            return Err(invalid());
        }
        let installation =
            Installation::staged(budgets, bytes, &self.context).map_err(direct::admission)?;
        if installation.rom_sha256() != self.digest || title(&installation) != self.title {
            return Err(Failure::input("changed_rom", "rom"));
        }
        Ok(installation)
    }
}

fn invalid() -> Failure {
    Failure::input("invalid_offer", "peer")
}
fn incompatible() -> Failure {
    Failure::input("incompatible_setup", "peer")
}
fn build() -> Result<[u8; 32]> {
    launch::current_hash()
        .map(Into::into)
        .map_err(|_| Failure::host("hash_failed", "console"))
}
fn send(stream: &mut impl Write, bytes: &[u8]) -> Result<()> {
    stream
        .write_all(bytes)
        .and_then(|()| stream.flush())
        .map_err(lan::io_error)
}
fn read(stream: &mut impl Read, bytes: &mut [u8]) -> Result<()> {
    stream.read_exact(bytes).map_err(lan::io_error)
}
fn agree(stream: &mut impl Read) -> Result<bool> {
    let mut reply = [0];
    read(stream, &mut reply)?;
    Ok(reply == [1])
}

impl Host {
    pub fn share(
        &self,
        listener: TcpListener,
        game: Game,
        stop: &Stop,
        mut joined: impl FnMut(usize),
    ) -> Result<Wire> {
        let remotes = usize::from(*game.owners.iter().max().unwrap());
        let mut guests: Vec<tls::Guest> = Vec::with_capacity(remotes);
        let build = build()?;
        while guests.len() < remotes {
            let (addr, mut stream) = self.accept(&listener, stop, || {
                for (_, _, stream) in &guests {
                    stream.sock.ready()?;
                }
                Ok(())
            })?;
            let mut other = [0; 32];
            read(&mut stream, &mut other)?;
            let mut seat = [0];
            read(&mut stream, &mut seat)?;
            let next = (1..=remotes as u8).find(|&id| {
                (seat[0] == 0 || seat[0] == id) && !guests.iter().any(|(n, _, _)| *n == id)
            });
            if build != other || next.is_none() {
                send(&mut stream, &[0])?;
                return Err(incompatible());
            }
            let id = next.unwrap();
            send(&mut stream, &[id])?;
            stream.sock.wait();
            guests.push((id, addr, stream));
            joined(guests.len());
        }
        drop(listener);
        guests.sort_by_key(|(id, _, _)| *id);
        let mut peers = vec![*self.invite.address.ip()];
        peers.extend(guests.iter().map(|(_, ip, _)| *ip));
        let offer = Offer {
            bytes: game.size(),
            title: game.title,
            digest: game.digest,
            session: (&game.context).into(),
            owners: game.owners,
            peers,
        };
        let card = serde_json::to_vec(&offer).map_err(|_| invalid())?;
        let len = u16::try_from(card.len()).map_err(|_| invalid())?;
        for (_, _, stream) in &mut guests {
            send(stream, &len.to_le_bytes())?;
            send(stream, &card)?;
        }
        // Notice a decline or disconnect immediately, even if a different
        // player is still reading their prompt. Never start a partial group.
        let mut approved = vec![false; guests.len()];
        loop {
            for (yes, (_, _, stream)) in approved.iter_mut().zip(&mut guests) {
                if stream.sock.ready()? && !*yes {
                    if !agree(stream)? {
                        return Err(Failure::input("invite_declined", "peer"));
                    }
                    *yes = true;
                }
            }
            if approved.iter().all(|&b| b) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        for (_, _, stream) in &mut guests {
            send(stream, &game.rom)?;
        }

        // Each guest binds its game sockets only after digest verification
        // and local admission. Withhold every ticket until all are ready.
        let routes = lan::group(&offer.peers, 0)?;
        let mut ports = vec![lan::ports(&routes)?];
        for (_, _, stream) in &mut guests {
            let mut row = vec![0; 2 * remotes];
            read(stream, &mut row)?;
            ports.push(row);
        }
        let mut tickets = issue(&offer.owners, &ports, true)?;
        for ((_, _, stream), row) in guests.iter_mut().zip(&tickets[1..]) {
            send(stream, row.as_flattened())?;
        }
        drop(guests);
        lan::connect(routes, tickets.swap_remove(0), Instant::now())
    }
}

impl Invite {
    pub fn receive<T>(
        &self,
        storage: &Packages,
        requested: u8,
        stop: &Stop,
        approve: impl FnOnce(&Preview, &dyn Fn() -> Result<()>) -> Result<bool>,
        admit: impl FnOnce(Preview, Package) -> Result<T>,
    ) -> Result<(Wire, T)> {
        let build = build()?;
        let mut link = self.join(stop)?;
        send(&mut link, &build)?;
        send(&mut link, &[requested])?;
        let mut assigned = [0];
        read(&mut link, &mut assigned)?;
        let owner = assigned[0];
        if owner == 0 || (requested != 0 && requested != owner) {
            return Err(incompatible());
        }
        link.sock.wait();
        let mut header = [0; 2];
        read(&mut link, &mut header)?;
        let mut card = vec![0; u16::from_le_bytes(header) as usize];
        read(&mut link, &mut card)?;
        let Offer {
            title,
            bytes,
            digest,
            session,
            owners,
            peers,
        } = input::parse(&card, "offer")?;
        let (context, hash) = input::checked_session(session)?;
        let here = usize::from(owner);
        if !(1..=MAX_PACKAGED_BYTES).contains(&bytes)
            || !direct::valid_owners(&owners, context.teams.len())
            || peers.len() != usize::from(*owners.iter().max().unwrap()) + 1
            || peers.get(here) != Some(&link.sock.local()?)
            || peers.first() != Some(self.address.ip())
            || peers
                .iter()
                .any(|ip| !lan::private(*ip) || ip.is_loopback() != self.address.ip().is_loopback())
            || title.chars().count() > 48
            || title.chars().any(char::is_control)
        {
            return Err(invalid());
        }
        let preview = Preview {
            title,
            bytes,
            digest,
            context,
            hash,
            owners,
            owner,
            peers,
        };
        let yes = approve(&preview, &|| link.sock.ready().map(drop))?;
        send(&mut link, &[u8::from(yes)])?;
        if !yes {
            return Err(Failure::input("invite_declined", "peer"));
        }
        let mut rom = allocate(storage, bytes)?;
        read(&mut link, &mut rom)?;
        let peers = preview.peers.clone();
        let accepted = admit(preview, rom)?;
        let routes = lan::group(&peers, here)?;
        send(&mut link, &lan::ports(&routes)?)?;
        let mut tickets = vec![[0; 44]; routes.len()];
        read(&mut link, tickets.as_flattened_mut())?;
        drop(link);
        if tickets[0][0] != owner {
            return Err(invalid());
        }
        Ok((lan::connect(routes, tickets, Instant::now())?, accepted))
    }
}

#[test]
fn changed_offer_stops_before_pairing_and_allows_retry() {
    use std::{path::Path, thread};
    crate::ax_compile_worker();
    let root = Path::new("examples/pickup");
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("game.axrom");
    ax_core::cartridge::export::build(root)
        .unwrap()
        .publish(&file)
        .unwrap();
    let (context, _) =
        input::session_bytes(&std::fs::read(root.join("session.json")).unwrap()).unwrap();
    let budget = crate::Budgets::new(32 << 20);
    let (game, _installation) = Game::read(
        &budget,
        &Packages::default(),
        File::open(file).unwrap(),
        &context,
        &[0, 1],
    )
    .unwrap();
    let (host, first) = Host::open(Ipv4Addr::LOCALHOST).unwrap();
    let invite = Invite::parse(&host.invite.code()).unwrap();
    // The replacement bytes are a valid cartridge. Only the full digest can reject them.
    let mut changed = game.clone();
    changed.digest[31] ^= 1;
    let mut listener = Some(first);
    for (candidate, reject) in [(changed, true), (game, false)] {
        let bound = listener.take().unwrap_or_else(|| host.reopen().unwrap());
        let stop = Stop::default();
        thread::scope(|scope| {
            let serve = scope.spawn(|| host.share(bound, candidate, &stop, |_| {}));
            let local = crate::Budgets::new(32 << 20);
            let storage = Packages::default();
            let received = invite.receive(
                &storage,
                1,
                &stop,
                |_, _| Ok(true),
                |p, bytes| p.admit(&local, &bytes),
            );
            assert_eq!(storage.usage().live, 0);
            assert!(storage.usage().peak > 0);
            if received.is_err() {
                stop.cancel();
            }
            let sent = serve.join().unwrap();
            if reject {
                assert_eq!(received.err().unwrap().reason, "changed_rom");
                assert!(sent.is_err());
            } else {
                assert!(received.is_ok() && sent.is_ok());
            }
        });
    }
}

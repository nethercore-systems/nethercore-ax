//! An invited playtest first stages a cartridge over a private TLS connection.
//! Admit the exact bytes locally before choosing a direct or forwarded route.
mod tls;

use super::{Failure, Result, WAIT, Wire, issue, lan, lost, timeout};
use crate::{
    MAX_PACKAGED_BYTES,
    direct::{self, Build, Installation},
    input, usage,
};
use ax_core::{
    cartridge::budget::{Package, Packages},
    game::Context,
    save_slot::{SLOT_BYTES, Saves},
};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, TcpListener},
    sync::Arc,
    time::Instant,
};
#[cfg(windows)]
pub(crate) use tls::public;
pub(crate) use tls::{CODE_LIMIT, Host, Invite, LIFETIME, Stop};

#[cfg(windows)]
pub(crate) fn pipe(handle: &impl std::os::windows::io::AsRawHandle) -> bool {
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
    write_code(&mut output.lock(), invite)
}

pub(crate) fn write_code(out: &mut impl Write, invite: &Invite) -> Result<()> {
    let code = invite.code();
    send(out, &(code.len() as u16).to_le_bytes())?;
    send(out, code.as_bytes())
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
    consoles: [[u8; 32]; 2],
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

fn title(installation: &Installation<'_>) -> Option<String> {
    installation
        .title()
        .map(|s| s.trim().chars().take(48).collect())
}

fn stage(
    storage: &Packages,
    reader: impl Read,
    size: usize,
    failed: fn(io::Error) -> Failure,
) -> Result<Package> {
    storage
        .read(reader, size)
        .map_err(failed)?
        .ok_or_else(|| Failure::host("memory_budget", "rom"))
}

fn package(storage: &Packages, mut file: File) -> Result<Package> {
    let failed = |_| Failure::host("read_failed", "rom");
    let size = file.metadata().map_err(failed)?.len();
    if size > MAX_PACKAGED_BYTES as u64 {
        return Err(Failure::input("too_large", "rom"));
    }
    let rom = stage(storage, &mut file, size as usize, failed)?;
    if file.read(&mut [0]).map_err(failed)? != 0 {
        return Err(Failure::input("changed_rom", "rom"));
    }
    Ok(rom)
}

impl Game {
    // Read exactly one regular file, once. The host may explicitly offer the
    // same immutable bytes again even after the author replaces the file.
    pub fn read<'a>(
        budgets: &'a crate::Budgets,
        storage: &Packages,
        file: File,
        context: &Context,
        owners: &[u8],
        selected: Option<direct::Selection<'a>>,
    ) -> Result<(Self, Installation<'a>)> {
        if !direct::valid_owners(owners, context.teams.len(), crate::input::MAX_LOCAL) {
            return Err(invalid());
        }
        let rom = package(storage, file)?;
        let installation = match selected {
            Some(selected) => direct::reuse_verified(selected, rom.digest(), context)?,
            None => Installation::staged(budgets, &rom, context).map_err(direct::admission)?,
        };
        direct::check_seats(owners, &installation)?;
        let game = Self {
            title: title(&installation).unwrap_or_else(|| context.mode.clone()),
            context: installation.context().clone(),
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
    pub fn bytes(&self) -> &[u8] {
        &self.rom
    }
}

#[derive(Clone)]
pub(crate) struct Preview {
    pub title: String,
    pub bytes: usize,
    pub digest: [u8; 32],
    pub context: Context,
    pub owners: Vec<u8>,
    pub owner: u8,
    pub peers: Vec<Ipv4Addr>,
}

impl Preview {
    // Hold the bytes we actually hashed until admission. Never trust a
    // library label, digest filename or a second read of a changing export.
    #[cfg(any(test, windows))]
    pub fn local(&self, storage: &Packages, file: File) -> Option<Package> {
        let bytes = package(storage, file).ok()?;
        (self.bytes == bytes.len() && bytes.digest() == self.digest).then_some(bytes)
    }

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
        direct::check_seats(&self.owners, &installation)?;
        // A declared title always wins. For untitled builds the host's
        // display label is advisory and never used to identify or open a file.
        if installation.rom_sha256() != self.digest
            || title(&installation).is_some_and(|name| name != self.title)
        {
            return Err(Failure::input("changed_rom", "rom"));
        }
        if installation.context() != &self.context {
            return Err(invalid());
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
fn transmit(stream: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    stream.write_all(bytes)?;
    stream.flush()
}
fn send(stream: &mut impl Write, bytes: &[u8]) -> Result<()> {
    transmit(stream, bytes).map_err(lan::io_error)
}
fn read(stream: &mut impl Read, bytes: &mut [u8]) -> Result<()> {
    stream.read_exact(bytes).map_err(lan::io_error)
}
fn agree(stream: &mut impl Read) -> Result<bool> {
    let mut reply = [0];
    read(stream, &mut reply)?;
    match reply {
        [1] => Ok(true),
        [0] => Ok(false),
        _ => Err(invalid()),
    }
}

// The accepted roster fixes the count and order. A peer sends no slot
// numbers and cannot replace another owner's value. Zero means absent,
// one means a present empty save. Reject oversize lengths before allocation.
fn send_saves(
    stream: &mut impl Write,
    owners: &[u8],
    saves: &[Option<Vec<u8>>],
    include: impl Fn(u8) -> bool,
) -> Result<()> {
    if owners.len() != saves.len() {
        return Err(invalid());
    }
    for (&owner, save) in owners.iter().zip(saves) {
        if include(owner) {
            match save {
                None => send(stream, &0u32.to_le_bytes())?,
                Some(bytes) if bytes.len() <= SLOT_BYTES => {
                    stream
                        .write_all(&(bytes.len() as u32 + 1).to_le_bytes())
                        .map_err(lan::io_error)?;
                    send(stream, bytes)?;
                }
                _ => return Err(invalid()),
            }
        }
    }
    Ok(())
}

fn read_saves(
    stream: &mut impl Read,
    owners: &[u8],
    saves: &mut [Option<Vec<u8>>],
    include: impl Fn(u8) -> bool,
) -> Result<()> {
    if owners.len() != saves.len() {
        return Err(invalid());
    }
    for (&owner, save) in owners.iter().zip(saves) {
        if include(owner) {
            let mut header = [0; 4];
            read(stream, &mut header)?;
            *save = match (u32::from_le_bytes(header) as usize).checked_sub(1) {
                None => None,
                Some(len) if len <= SLOT_BYTES => {
                    let mut bytes = vec![0; len];
                    read(stream, &mut bytes)?;
                    Some(bytes)
                }
                _ => return Err(invalid()),
            };
        }
    }
    Ok(())
}

// Two columns of eight seats fit the ready screen, including player numbers.
// Only the host assigns seats. Each peer supplies names in local seat order.
pub(crate) const NAME_BYTES: usize = 16;
type Label = [u8; NAME_BYTES];

fn labels(count: usize, names: &[String]) -> Result<Vec<Label>> {
    let mut labels = vec![[b' '; NAME_BYTES]; count];
    for (label, name) in labels.iter_mut().zip(names) {
        label
            .get_mut(..name.len())
            .ok_or_else(invalid)?
            .copy_from_slice(name.as_bytes());
    }
    Ok(labels)
}

fn roster(labels: &[Label]) -> Result<Vec<String>> {
    if !labels
        .as_flattened()
        .iter()
        .all(|b| (b' '..=b'~').contains(b))
    {
        return Err(invalid());
    }
    Ok(labels
        .iter()
        .map(|label| std::str::from_utf8(label).unwrap().trim().to_owned())
        .collect())
}

// Only a connectivity failure can rule out a direct route. An invalid
// ticket, failed authentication or changed agreement still ends the offer.
fn reachable<T>(candidate: Result<T>) -> Result<Option<T>> {
    match candidate {
        Ok(value) => Ok(Some(value)),
        Err(e) if matches!(e.reason, "peer_io" | "peer_disconnected" | "peer_timeout") => Ok(None),
        Err(e) => Err(e),
    }
}

fn plan(peers: &[Ipv4Addr], owner: usize) -> Result<Option<(Vec<lan::Route>, Vec<u8>)>> {
    if peers.is_empty() {
        return Ok(None);
    }
    reachable(lan::group(peers, owner).and_then(|routes| {
        let ports = lan::ports(&routes)?;
        Ok((routes, ports))
    }))
}

fn probe(routes: Vec<lan::Route>, tickets: Vec<[u8; 44]>, stop: &Stop) -> Result<Option<Wire>> {
    let candidate = lan::connect(routes, tickets, Instant::now(), || stop.cancelled());
    let result = candidate.and_then(|mut wire| {
        // Send once. Polling the normal record reader preserves a partial
        // tag and lets Cancel interrupt a silent peer without replaying it.
        let deadline = Instant::now() + WAIT;
        wire.nonblocking(true)?;
        wire.send(super::Phase::Probe, &[], None)?;
        for (i, _) in wire.remotes().enumerate() {
            loop {
                let record = wire.receive(i, super::Phase::Probe, 0, None)?;
                if stop.cancelled() || Instant::now() >= deadline {
                    return Err(timeout());
                }
                if record.is_some() {
                    break;
                }
                let super::Links::Direct(links) = &wire.links else {
                    return Err(invalid());
                };
                let super::Socket::Lan(stream) = &links[i].socket else {
                    return Err(invalid());
                };
                lan::wait([stream], lan::READ, 2).map_err(lan::io_error)?;
            }
        }
        wire.nonblocking(false)?;
        Ok(wire)
    });
    if stop.cancelled() {
        return Err(timeout());
    }
    reachable(result)
}

// All guests first acknowledge ordinary ROM admission on their original
// stream. Keep those streams until each mesh link has carried a verified
// record and everyone has the same route decision. Never change mid-game.
fn pair(mut guests: Vec<tls::Guest>, offer: &Offer, stop: &Stop) -> Result<Wire> {
    let mut mesh = plan(&offer.peers, 0)?;
    let mut ports = Vec::with_capacity(guests.len() + 1);
    for (_, _, stream) in &mut guests {
        if agree(stream)? {
            if offer.peers.is_empty() {
                return Err(invalid());
            }
            let mut row = vec![0; 2 * (offer.peers.len() - 1)];
            read(stream, &mut row)?;
            ports.push(row);
        } else {
            mesh = None;
        }
    }
    if let Some((routes, local)) = mesh {
        ports.insert(0, local);
        let mut tickets = issue(&offer.owners, &ports, true)?;
        for ((_, _, stream), row) in guests.iter_mut().zip(&tickets[1..]) {
            send(stream, &[1])?;
            send(stream, row.as_flattened())?;
        }
        let direct = probe(routes, tickets.swap_remove(0), stop)?;
        let mut use_mesh = direct.is_some();
        for (_, _, stream) in &mut guests {
            use_mesh &= agree(stream)?;
        }
        for (_, _, stream) in &mut guests {
            send(stream, &[u8::from(use_mesh)])?;
        }
        if use_mesh {
            return direct.ok_or_else(invalid);
        }
    } else {
        for (_, _, stream) in &mut guests {
            send(stream, &[0])?;
        }
    }

    let mut session = [0; 8];
    getrandom::getrandom(&mut session).map_err(|_| Failure::host("peer_random", "peer"))?;
    let mut channels = Vec::with_capacity(guests.len());
    for (_, _, mut stream) in guests {
        send(&mut stream, &session)?;
        channels.push(play(stream)?);
    }
    Ok(Wire::hosted(
        &offer.owners,
        0,
        u64::from_le_bytes(session),
        channels,
    ))
}

// Carry the established TLS state, including any buffered bytes, across
// admission. Gameplay uses the normal peer deadlines and nonblocking poll.
fn play<C>(stream: rustls::StreamOwned<C, tls::Socket>) -> Result<Box<dyn super::hosted::Channel>>
where
    C: 'static,
    rustls::StreamOwned<C, std::net::TcpStream>: super::hosted::Channel,
{
    stream.sock.tcp.set_nonblocking(false).map_err(lost)?;
    Ok(Box::new(rustls::StreamOwned {
        conn: stream.conn,
        sock: stream.sock.tcp,
    }))
}

// Before the seat reply succeeds, a closed link belongs only to this
// arrival. Distinguish EOF before it becomes the generic peer_io fault.
fn arrival_complete(result: io::Result<()>, interactive: bool) -> Result<bool> {
    let Err(error) = result else {
        return Ok(true);
    };
    let eof = error.kind() == io::ErrorKind::UnexpectedEof;
    let failure = lan::io_error(error);
    if interactive && (eof || failure.reason == "peer_disconnected") {
        return Ok(false);
    }
    Err(failure)
}

impl Host {
    pub fn share(
        &self,
        listener: TcpListener,
        game: Game,
        stop: &Stop,
        names: &[String],
        local_saves: Option<Saves>,
        interactive: Option<&dyn Fn(usize)>,
    ) -> Result<Wire> {
        let remotes = usize::from(*game.owners.iter().max().unwrap());
        let mut guests: Vec<tls::Guest> = Vec::with_capacity(remotes);
        let build = Build::current()?;
        let mut consoles = [build.local; 2];
        while guests.len() < remotes {
            let (addr, mut stream) = self.accept(&listener, stop, || {
                for (_, _, stream) in &guests {
                    stream.sock.ready()?;
                }
                Ok(())
            })?;
            let mut other = [0; 32];
            let mut seat = [0];
            let request = stream
                .read_exact(&mut other)
                .and_then(|()| stream.read_exact(&mut seat));
            if !arrival_complete(request, interactive.is_some())? {
                continue;
            }
            let next = (1..=remotes as u8).find(|&id| {
                (seat[0] == 0 || seat[0] == id) && !guests.iter().any(|(n, _, _)| *n == id)
            });
            let Some(id) = next else {
                send(&mut stream, &[0])?;
                return Err(incompatible());
            };
            if !build.accepts(other) {
                let refusal = send(&mut stream, &[0]);
                if interactive.is_some() {
                    // This guest never held a seat. Even if it left before
                    // reading the refusal, keep the original room deadline.
                    continue;
                }
                refusal?;
                return Err(incompatible());
            }
            if !arrival_complete(transmit(&mut stream, &[id]), interactive.is_some())? {
                continue;
            }
            if other != build.local {
                consoles[1] = other;
            }
            stream.sock.wait();
            guests.push((id, addr, stream));
            if let Some(joined) = interactive {
                joined(guests.len());
            }
        }
        drop(listener);
        guests.sort_by_key(|(id, _, _)| *id);
        let mut peers = Vec::new();
        if !self.invite.single_port && remotes > 1 {
            let IpAddr::V4(ip) = self.invite.address.ip() else {
                return Err(invalid());
            };
            peers.push(ip);
            for (_, addr, _) in &guests {
                let IpAddr::V4(ip) = addr else {
                    return Err(invalid());
                };
                peers.push(*ip);
            }
        }
        let offer = Offer {
            consoles,
            bytes: game.bytes().len(),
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
        let mut seats = vec![[b' '; NAME_BYTES]; offer.owners.len()];
        let home = direct::local_seats(&offer.owners, 0);
        let local = labels(home.len(), names)?;
        for (slot, label) in home.into_iter().zip(local) {
            seats[usize::from(slot - 1)] = label;
        }
        let mut requests = vec![0; guests.len()];
        loop {
            for (request, (owner, _, stream)) in requests.iter_mut().zip(&mut guests) {
                if stream.sock.ready()? && *request == 0 {
                    read(stream, std::slice::from_mut(request))?;
                    match *request {
                        0 => return Err(Failure::input("invite_declined", "peer")),
                        1 | 2 => {}
                        3 => return Err(incompatible()),
                        _ => return Err(invalid()),
                    }
                    for slot in direct::local_seats(&offer.owners, *owner) {
                        read(stream, &mut seats[usize::from(slot - 1)])?;
                    }
                }
            }
            if !requests.contains(&0) {
                break;
            }
            let pending = guests
                .iter()
                .zip(&requests)
                .filter_map(|((_, _, stream), &r)| (r == 0).then_some(&stream.sock.tcp));
            lan::wait(pending, lan::READ, 50).map_err(lan::io_error)?;
        }
        let players = roster(&seats)?;
        // A guest with a verified copy can admit it while others download.
        for (_, _, stream) in &mut guests {
            send(stream, seats.as_flattened())?;
        }
        for (request, (_, _, stream)) in requests.into_iter().zip(&mut guests) {
            if request == 1 {
                send(stream, &game.rom)?;
            }
        }

        // Collect complete saves only after everyone accepted the game.
        // Use the same admission connection for mesh and forwarded rooms.
        let mut saves = local_saves.unwrap_or_else(|| vec![None; offer.owners.len()]);
        for (id, _, stream) in &mut guests {
            read_saves(stream, &offer.owners, &mut saves, |owner| owner == *id)?;
        }
        for (id, _, stream) in &mut guests {
            send_saves(stream, &offer.owners, &saves, |owner| owner != *id)?;
        }
        let mut wire = pair(guests, &offer, stop)?;
        wire.saves = Some(saves);
        wire.roster = players;
        Ok(wire)
    }
}

pub(crate) struct Approval {
    pub local: Option<Package>,
    pub names: Vec<String>,
}

impl Invite {
    pub fn receive<T>(
        &self,
        storage: &Packages,
        requested: u8,
        stop: &Stop,
        approve: impl FnOnce(&Preview, &dyn Fn() -> Result<()>) -> Result<Option<Approval>>,
        admit: impl FnOnce(Preview, Package) -> Result<(T, Option<Saves>)>,
    ) -> Result<(Wire, T)> {
        let build = Build::current()?;
        let mut link = self.join(stop)?;
        send(&mut link, &build.local)?;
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
            consoles,
            title,
            bytes,
            digest,
            session,
            owners,
            peers,
        } = input::parse(&card, "offer")?;
        // A same-platform guest still needs its own signed list when
        // another guest runs the companion. Check before accepting bytes.
        if !consoles.contains(&build.local) || !consoles.into_iter().all(|h| build.accepts(h)) {
            send(&mut link, &[3])?;
            return Err(incompatible());
        }
        let context = input::checked_session(session)?;
        let here = usize::from(owner);
        if !(1..=MAX_PACKAGED_BYTES).contains(&bytes)
            || !ax_core::cartridge::valid_id(&context.mode)
            || context
                .params
                .keys()
                .any(|key| !ax_core::cartridge::valid_id(key))
            || !direct::valid_owners(&owners, context.teams.len(), crate::input::MAX_LOCAL)
            || !owners.contains(&owner)
            || title.trim().is_empty()
            || title.chars().count() > 48
            || title.chars().any(char::is_control)
        {
            return Err(invalid());
        }
        let count = usize::from(*owners.iter().max().unwrap()) + 1;
        if self.single_port || count == 2 {
            if !peers.is_empty() {
                return Err(invalid());
            }
        } else if peers.len() != count
            || peers[here] != link.sock.local()?
            || IpAddr::V4(peers[0]) != self.address.ip()
            || peers
                .iter()
                .any(|ip| !lan::private(*ip) || ip.is_loopback() != self.address.ip().is_loopback())
        {
            return Err(invalid());
        }
        let preview = Preview {
            title,
            bytes,
            digest,
            context,
            owners,
            owner,
            peers,
        };
        let Some(approval) = approve(&preview, &|| link.sock.ready().map(drop))? else {
            send(&mut link, &[0])?;
            return Err(Failure::input("invite_declined", "peer"));
        };
        let slots = direct::local_seats(&preview.owners, owner);
        let ours = labels(slots.len(), &approval.names)?;
        let mut reply = vec![if approval.local.is_some() { 2 } else { 1 }];
        reply.extend_from_slice(ours.as_flattened());
        send(&mut link, &reply)?;
        let mut seats = vec![[0; NAME_BYTES]; preview.owners.len()];
        read(&mut link, seats.as_flattened_mut())?;
        if slots
            .iter()
            .zip(ours)
            .any(|(&slot, name)| seats[usize::from(slot - 1)] != name)
        {
            return Err(invalid());
        }
        let players = roster(&seats)?;
        let rom = if let Some(rom) = approval.local {
            rom
        } else {
            stage(storage, &mut link, bytes, lan::io_error)?
        };
        let peers = preview.peers.clone();
        let owners = preview.owners.clone();
        let (accepted, local_saves) = admit(preview, rom)?;
        let mut saves = local_saves.unwrap_or_else(|| vec![None; owners.len()]);
        send_saves(&mut link, &owners, &saves, |id| id == owner)?;
        read_saves(&mut link, &owners, &mut saves, |id| id != owner)?;
        let route = plan(&peers, here)?;
        send(&mut link, &[u8::from(route.is_some())])?;
        if let Some((_, ports)) = &route {
            send(&mut link, ports)?;
        }
        if agree(&mut link)? {
            let (routes, _) = route.ok_or_else(invalid)?;
            let mut tickets = vec![[0; 44]; routes.len()];
            read(&mut link, tickets.as_flattened_mut())?;
            if tickets[0][0] != owner {
                return Err(invalid());
            }
            let direct = probe(routes, tickets, stop)?;
            send(&mut link, &[u8::from(direct.is_some())])?;
            if agree(&mut link)? {
                let mut wire = direct.ok_or_else(invalid)?;
                wire.saves = Some(saves);
                wire.roster = players;
                return Ok((wire, accepted));
            }
        }
        let mut session = [0; 8];
        read(&mut link, &mut session)?;
        let mut wire = Wire::hosted(
            &owners,
            owner,
            u64::from_le_bytes(session),
            vec![play(link)?],
        );
        wire.saves = Some(saves);
        wire.roster = players;
        Ok((wire, accepted))
    }
}

#[test]
fn saves_follow_the_roster_and_refuse_oversized_lengths_before_reading() {
    let owners = [0, 1, 0, 1];
    let mut saves = vec![None, Some(vec![2]), None, Some(vec![])];
    let mut stream = Vec::new();
    send_saves(&mut stream, &owners, &saves, |id| id == 1).unwrap();
    let mut input = &stream[..];
    read_saves(&mut input, &owners, &mut saves, |id| id == 0).unwrap();
    assert_eq!(
        saves,
        [Some(vec![2]), Some(vec![2]), Some(vec![]), Some(vec![])]
    );
    assert!(input.is_empty());
    let mut oversized = &((SLOT_BYTES + 2) as u32).to_le_bytes()[..];
    assert_eq!(
        read_saves(&mut oversized, &owners, &mut saves, |_| true)
            .unwrap_err()
            .reason,
        invalid().reason,
    );
}

#[test]
fn slow_reader_can_finish_a_full_size_transfer() {
    let (host, listener) = Host::open(Ipv4Addr::LOCALHOST).unwrap();
    let stop = Stop::default();
    std::thread::scope(|scope| {
        let server = scope.spawn(|| {
            let (_, mut link) = host.accept(&listener, &stop, || Ok(())).unwrap();
            send(&mut link, &[1]).unwrap();
            send(&mut link, &vec![42; MAX_PACKAGED_BYTES]).unwrap();
            assert!(agree(&mut link).unwrap());
        });
        let mut guest = host.invite.join(&stop).unwrap();
        assert!(agree(&mut guest).unwrap());
        // Hold the receive window shut past the former 200 ms write timeout.
        std::thread::sleep(std::time::Duration::from_millis(400));
        let mut bytes = vec![0; MAX_PACKAGED_BYTES];
        read(&mut guest, &mut bytes).unwrap();
        assert!(bytes.iter().all(|&b| b == 42));
        send(&mut guest, &[1]).unwrap();
        server.join().unwrap();
    });
}

#[cfg(test)]
fn three_seat_offer() -> Game {
    use std::fs;
    crate::ax_compile_worker();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("ax.toml"),
        "contract=1\nentry='main.luau'\nactions=[['move','button']]\n[modes]\nrace=[[3]]",
    )
    .unwrap();
    fs::write(
        root.join("main.luau"),
        "return {init=function() end,update=function() end,draw=function() end}",
    )
    .unwrap();
    let file = root.join("race.axrom");
    ax_core::cartridge::export::build(root)
        .unwrap()
        .publish(&file)
        .unwrap();
    let context = input::session_bytes(
        br#"{"version":1,"mode":"race","player_count":3,
        "slots":[1,2,3],"teams":[null,null,null],"seed":2,"params":{},
        "starting_saves":[null,null,null]}"#,
    )
    .unwrap();
    let budget = crate::Budgets::new(32 << 20);
    let (game, _installation) = Game::read(
        &budget,
        &Packages::default(),
        File::open(file).unwrap(),
        &context,
        &[0, 1, 2],
        None,
    )
    .unwrap();
    game
}

#[test]
fn interactive_room_keeps_the_first_guest_across_a_build_refusal() {
    use std::{net::Shutdown, sync::mpsc, thread};

    let game = three_seat_offer();
    let (host, listener) =
        Host::single_port(Ipv4Addr::LOCALHOST.into(), (Ipv4Addr::LOCALHOST, 0).into()).unwrap();
    let invite = Invite::parse(&host.invite.code()).unwrap();
    let stop = Stop::default();
    let (tx, arrivals) = mpsc::channel();
    let join = |name: &str| {
        invite.receive(
            &Packages::default(),
            0,
            &stop,
            |_, _| {
                Ok(Some(Approval {
                    local: None,
                    names: vec![name.into()],
                }))
            },
            |p, bytes| {
                let local = crate::Budgets::new(32 << 20);
                p.admit(&local, &bytes)?;
                Ok((p.owner, None))
            },
        )
    };
    thread::scope(|scope| {
        let server = scope.spawn(|| {
            host.share(
                listener,
                game,
                &stop,
                &[],
                None,
                Some(&|n| {
                    tx.send(n).unwrap();
                }),
            )
        });
        let first = scope.spawn(|| join("First"));
        assert_eq!(arrivals.recv_timeout(WAIT).unwrap(), 1);
        // Interrupt each read in turn. Wait for the host to drop just
        // that link before trying the same room again.
        for sent in [31, 32] {
            let mut interrupted = invite.join(&stop).unwrap();
            send(&mut interrupted, &[0; 32][..sent]).unwrap();
            interrupted.sock.tcp.shutdown(Shutdown::Write).unwrap();
            let closed = agree(&mut interrupted).unwrap_err();
            assert!(matches!(closed.reason, "peer_io" | "peer_disconnected"));
        }
        for disconnect in [true, false] {
            let mut outdated = invite.join(&stop).unwrap();
            // Unknown executable hash, automatic assignment. One guest
            // closes without waiting for the refusal.
            send(&mut outdated, &[0; 33]).unwrap();
            if !disconnect {
                assert!(!agree(&mut outdated).unwrap());
            }
        }
        let retry = join("Retry");
        let wire = server.join().unwrap().unwrap();
        let (first, one) = first.join().unwrap().unwrap();
        let (retry, two) = retry.unwrap();
        assert_eq!((one, two), (1, 2));
        assert_eq!(wire.roster, ["", "First", "Retry"]);
        assert_eq!(first.roster, wire.roster);
        assert_eq!(retry.roster, wire.roster);
        assert_eq!(arrivals.try_iter().collect::<Vec<_>>(), [2]);
    });
}

#[test]
fn arrival_preserves_scripted_and_seated_disconnects() {
    let game = three_seat_offer();
    let build = Build::current().unwrap();
    let stop = Stop::default();
    for (seated, reason) in [(false, "peer_io"), (true, "peer_disconnected")] {
        let (host, listener) = Host::open(Ipv4Addr::LOCALHOST).unwrap();
        std::thread::scope(|scope| {
            let server = scope.spawn(|| {
                let joined: &dyn Fn(usize) = &|n| assert_eq!(n, 1);
                let progress = seated.then_some(joined);
                host.share(listener, game.clone(), &stop, &[], None, progress)
            });
            let mut guest = host.invite.join(&stop).unwrap();
            send(&mut guest, &build.local).unwrap();
            if seated {
                send(&mut guest, &[0]).unwrap();
                assert!(agree(&mut guest).unwrap());
            }
            guest.sock.tcp.shutdown(std::net::Shutdown::Write).unwrap();
            let failure = server.join().unwrap().err().unwrap();
            assert_eq!((failure.exit, failure.reason), (5, reason));
        });
    }
}

#[test]
fn arrival_only_ignores_disconnects() {
    use io::ErrorKind::{ConnectionReset, InvalidData, TimedOut};
    let failed = |kind: io::ErrorKind, interactive| arrival_complete(Err(kind.into()), interactive);
    assert!(!failed(ConnectionReset, true).unwrap());
    assert_eq!(
        failed(ConnectionReset, false).unwrap_err().reason,
        "peer_disconnected"
    );
    assert_eq!(failed(TimedOut, true).unwrap_err().reason, "peer_timeout");
    assert_eq!(failed(InvalidData, true).unwrap_err().reason, "peer_io");
}

#[test]
fn only_interactive_build_refusal_waits_for_retry_or_stop() {
    let game = three_seat_offer();
    let build = Build::current().unwrap();
    for (interactive, hash, seat, reason) in [
        (false, [0; 32], 1, "incompatible_setup"),
        (true, build.local, 3, "incompatible_setup"),
        (true, [0; 32], 3, "incompatible_setup"),
        (true, [0; 32], 0, "peer_timeout"),
    ] {
        let (host, listener) = Host::open(Ipv4Addr::LOCALHOST).unwrap();
        let stop = Stop::default();
        std::thread::scope(|scope| {
            let server = scope.spawn(|| {
                let joined: &dyn Fn(usize) = &|_| panic!("assigned a refused seat");
                host.share(
                    listener,
                    game.clone(),
                    &stop,
                    &[],
                    None,
                    interactive.then_some(joined),
                )
            });
            let mut guest = host.invite.join(&stop).unwrap();
            send(&mut guest, &hash).unwrap();
            send(&mut guest, &[seat]).unwrap();
            assert!(!agree(&mut guest).unwrap());
            stop.cancel();
            assert_eq!(server.join().unwrap().err().unwrap().reason, reason);
        });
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
    let context = input::session_bytes(&std::fs::read(root.join("session.json")).unwrap()).unwrap();
    let budget = crate::Budgets::new(32 << 20);
    let (game, _installation) = Game::read(
        &budget,
        &Packages::default(),
        File::open(&file).unwrap(),
        &context,
        &[0, 1],
        None,
    )
    .unwrap();
    let (host, first) = Host::open(Ipv4Addr::LOCALHOST).unwrap();
    let invite = Invite::parse(&host.invite.code()).unwrap();
    // The replacement bytes are a valid cartridge. Only the full digest can reject them.
    let mut changed = game.clone();
    changed.digest[31] ^= 1;
    let mut listener = Some(first);
    for (candidate, reject, reuse) in [
        (changed, true, false),
        (game.clone(), false, false),
        (game, false, true),
    ] {
        let bound = listener.take().unwrap_or_else(|| host.reopen().unwrap());
        let stop = Stop::default();
        thread::scope(|scope| {
            let rook = (!reuse).then(|| vec![0xA5; SLOT_BYTES]);
            let nix = Some(if reuse {
                vec![]
            } else {
                vec![0x5A; SLOT_BYTES]
            });
            let local = Some(vec![rook.clone(), None]);
            let serve =
                scope.spawn(|| host.share(bound, candidate, &stop, &["Rook".into()], local, None));
            let local = crate::Budgets::new(32 << 20);
            let storage = Packages::default();
            let received = invite.receive(
                &storage,
                1,
                &stop,
                |p, _| {
                    let cached = p.local(&storage, File::open(&file).unwrap());
                    assert_eq!(cached.is_some(), !reject);
                    // A changed digest must request a transfer and still fail
                    // admission. A verified repeat skips the transfer entirely.
                    Ok(Some(Approval {
                        local: cached.filter(|_| reuse),
                        names: vec!["Nix 2".into()],
                    }))
                },
                |p, bytes| Ok((p.admit(&local, &bytes)?, Some(vec![None, nix.clone()]))),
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
                let mut host = sent.unwrap();
                let mut guest = received.unwrap().0;
                assert_eq!(host.roster, ["Rook", "Nix 2"]);
                assert_eq!(guest.roster, host.roster);
                assert_eq!(host.saves, Some(vec![rook, nix]));
                assert_eq!(guest.saves, host.saves);
                // Even after a valid transfer, different Ready digests must
                // stop both ends before the game starts. Reuse then succeeds.
                let ready = scope.spawn(move || host.ready([1; 32]));
                let joined = guest.ready([if reuse { 1 } else { 2 }; 32]);
                for result in [joined, ready.join().unwrap()] {
                    if reuse {
                        result.unwrap();
                    } else {
                        assert_eq!(result.unwrap_err().reason, "incompatible_setup");
                    }
                }
            }
        });
    }
}

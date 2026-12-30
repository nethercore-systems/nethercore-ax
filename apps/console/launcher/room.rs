//! Native services for the bundled launcher. Only the System UI can request
//! clipboard access or network I/O. No socket or credential enters Luau.
mod player;

use super::{Cartridge, Launcher, Result, file, peer_message, progress::Progress};
use crate::{
    Failure,
    direct::{
        self, Wire,
        room::{self, Game, Host, Invite, Preview, Stop},
    },
    files,
};
use ax_core::cartridge::budget::{Package, Packages};
use mlua::{Lua, Table};
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender, TryRecvError},
    },
};

// For an untitled export the host approves this short display name on the
// Start hosting screen. Never send a directory or use the name as a path.
impl Cartridge {
    fn room_name(&self) -> String {
        let label = self.label.trim();
        let stem = label
            .rsplit_once('.')
            .filter(|(_, ext)| ext.eq_ignore_ascii_case("axrom"))
            .map_or(label, |(stem, _)| stem)
            .trim();
        if stem.is_empty() || stem.contains(['/', '\\', ':']) || stem.chars().any(char::is_control)
        {
            return format!("Game {}", &files::hex(&self.digest)[..12]);
        }
        stem.chars().take(38).collect()
    }
}

const ROOM_PORT: u16 = 42670;
const ADDRESS: &str = "Copy a public IPv4 address or IPv4:port.";
const PASTE: &str = "Copy a private AX invite, then paste it here.";
const RETRY: &str = "Connection lost. Check the host and try again.";

#[derive(Default)]
enum Page {
    #[default]
    Closed,
    Host,
    Join,
    Player(String),
    Sharing(usize),
    Connecting,
    Review(Box<Preview>),
    Receiving,
}

#[derive(Default)]
pub(super) struct Lobby {
    storage: Packages,
    page: Page,
    addresses: Vec<IpAddr>,
    internet: bool,
    external: Option<SocketAddr>,
    host: Option<Host>,
    guest: Option<Invite>,
    last: Option<Game>,
    offering: Option<Game>,
    task: Option<Task>,
    wake: Option<Wake>,
    cached: bool,
    save: bool,
    names: [String; ax_core::input::MAX_SLOTS],
    pub(super) redraw: bool,
}

// The event thread owns the installation and its budget. The room worker
// loads local profiles and exchanges only the admitted cartridge's saves.
struct Joined {
    wire: Wire,
    progress: Option<Progress>,
}

enum Notice {
    PlayerReady,
    PlayerDone(&'static str),
    Joined(usize),
    Review(Box<Preview>, bool),
    Admit(Box<Preview>, Arc<Package>),
    Saved(Option<Cartridge>),
    Done(crate::Result<Box<Joined>>),
}

enum Reply {
    OpenPlayer,
    Decline,
    Join(Vec<String>),
    Ready { save: bool },
}

type Wake = Arc<dyn Fn() + Send + Sync>;

// Notify after the last sender drops, even if the worker unwinds. Otherwise
// an idle launcher could sleep through the disconnect.
struct WakeOnExit(Option<Wake>);
impl WakeOnExit {
    fn notify(&self) {
        if let Some(wake) = &self.0 {
            wake();
        }
    }
}
impl Drop for WakeOnExit {
    fn drop(&mut self) {
        self.notify();
    }
}

struct Task {
    stop: Stop,
    inbox: Receiver<Notice>,
    reply: Sender<Reply>,
}
impl Drop for Task {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}
impl Task {
    fn start(
        wake: Option<Wake>,
        work: impl FnOnce(&Stop, &dyn Fn(Notice) -> bool, Receiver<Reply>) -> crate::Result<Joined>
        + Send
        + 'static,
    ) -> Result<Self> {
        Self::worker(wake, move |stop, post, reply| {
            Notice::Done(work(stop, post, reply).map(Box::new))
        })
    }

    fn worker(
        wake: Option<Wake>,
        work: impl FnOnce(&Stop, &dyn Fn(Notice) -> bool, Receiver<Reply>) -> Notice + Send + 'static,
    ) -> Result<Self> {
        let stop = Stop::default();
        let signal = stop.clone();
        let (tx, inbox) = mpsc::channel();
        let (reply, rx) = mpsc::channel();
        std::thread::Builder::new()
            .spawn(move || {
                let exit = WakeOnExit(wake);
                let sender = tx;
                let post = |notice| {
                    if sender.send(notice).is_err() {
                        return false;
                    }
                    exit.notify();
                    true
                };
                let result = work(&signal, &post, rx);
                let _ = sender.send(result);
            })
            .map_err(|_| "Cannot start the playtest.")?;
        Ok(Self { stop, inbox, reply })
    }
}

pub(super) fn clipboard() -> Result<String> {
    use clipboard_win::{Clipboard, formats, raw};
    let _open = Clipboard::new_attempts(4).map_err(|_| PASTE)?;
    let size = raw::size(formats::CF_UNICODETEXT).ok_or(PASTE)?;
    if size.get() > 2 * (room::CODE_LIMIT + 1) {
        return Err(PASTE);
    }
    let mut bytes = Vec::new();
    raw::get_string(&mut bytes).map_err(|_| PASTE)?;
    Ok(std::str::from_utf8(&bytes)
        .map_err(|_| PASTE)?
        .trim()
        .to_owned())
}

fn public_address(text: &str) -> Result<SocketAddr> {
    let addr: SocketAddr = if let Ok(ip) = text.parse::<Ipv4Addr>() {
        SocketAddr::new(ip.into(), ROOM_PORT)
    } else {
        text.parse().map_err(|_| ADDRESS)?
    };
    if addr.is_ipv4() && room::public(addr.ip()) && addr.port() >= 1024 {
        Ok(addr)
    } else {
        Err(ADDRESS)
    }
}

// Ask Windows for the route to an off-link documentation address. This reads
// the routing table locally. No packet, DNS lookup or public IP service.
fn preferred_network() -> Option<u32> {
    use windows_sys::Win32::NetworkManagement::IpHelper::GetBestInterface;
    let mut index = 0;
    // SAFETY: IPv4 in network byte order, with writable storage for the index.
    let error = unsafe { GetBestInterface(u32::from_ne_bytes([192, 0, 2, 1]), &mut index) };
    (error == 0).then_some(index)
}

fn networks(
    interfaces: impl IntoIterator<Item = (IpAddr, Option<u32>)>,
    preferred: Option<u32>,
    internet: bool,
) -> Vec<IpAddr> {
    let mut addresses = Vec::new();
    let mut primary = None;
    for (ip, index) in interfaces {
        if matches!(ip, IpAddr::V4(v) if v.is_private()) || internet && room::public(ip) {
            if ip.is_ipv4() && preferred.is_some() && index == preferred && primary.is_none() {
                primary = Some(ip);
            }
            addresses.push(ip);
        }
    }
    addresses.sort_unstable_by_key(|ip| (Some(*ip) != primary, ip.is_ipv6(), *ip));
    addresses.dedup();
    if !internet {
        addresses.push(Ipv4Addr::LOCALHOST.into());
    }
    addresses
}

fn message(e: &Failure) -> &'static str {
    if e.phase == "connect" {
        return if e.reason == "peer_timeout" {
            "No answer. Check the host port and firewall."
        } else {
            "Host unreachable. Check the address and port."
        };
    }
    match e.reason {
        "invalid_invite" | "invalid_offer" => "Invalid invite or offer. Ask for a new invite.",
        "invite_declined" => "Offer declined. You can try again.",
        "incompatible_setup" => "Extract the same Console release on every PC.",
        "peer_io" | "peer_timeout" | "peer_disconnected" => RETRY,
        "changed_rom" => "Build changed. Open the cartridge again.",
        _ => peer_message(e),
    }
}

impl Lobby {
    pub(super) fn set_name(&mut self, position: usize, name: &str) -> Result<()> {
        let target = self
            .names
            .get_mut(position)
            .ok_or("Choose a local player.")?;
        if name.len() > room::NAME_BYTES || !name.bytes().all(|c| c.is_ascii_graphic() || c == b' ')
        {
            return Err("Use up to 16 printable English characters.");
        }
        *target = name.trim().to_owned();
        Ok(())
    }

    pub(super) fn choosing_offer(&self) -> bool {
        matches!(self.page, Page::Host)
    }

    fn active_host(&self) -> Option<&Host> {
        self.host.as_ref().filter(|h| !h.expired())
    }

    pub(super) fn active_seats(&self) -> &[u8] {
        if self.active_host().is_some()
            && let Some(game) = &self.last
        {
            &game.owners
        } else {
            &[]
        }
    }

    pub(super) fn view(&self, lua: &Lua, menu: &Launcher<'_>) -> mlua::Result<Table> {
        let data = lua.create_table()?;
        data.set("names", self.names.as_slice())?;
        data.set("nameBytes", room::NAME_BYTES)?;
        let digest = |value: &[u8; 32]| {
            let text = files::hex(value);
            data.set("build", &text[..12])?;
            data.set("digest", [&text[..32], &text[32..]])
        };
        let mode = match &self.page {
            Page::Closed => {
                data.set("resume", self.last.is_some())?;
                data.set("rejoin", self.guest.is_some())?;
                return Ok(data);
            }
            Page::Host => {
                if let Some(game) = &menu.selected {
                    let name = menu
                        .rom()
                        .and_then(|rom| rom.title())
                        .map(|t| t.trim().chars().take(48).collect())
                        .unwrap_or_else(|| game.room_name());
                    data.set("displayName", name)?;
                    if self.last.is_some() {
                        digest(&menu.digest)?;
                    }
                }
                "host"
            }
            Page::Join => {
                data.set("canSwitch", menu.can_switch_player())?;
                "join"
            }
            Page::Player(tag) => {
                // The complete dev-<revision> and the two decimal IDs each
                // fit one label. System has no string library.
                data.set("tag", [&tag[..44], &tag[44..]])?;
                "player"
            }
            Page::Sharing(n) => {
                data.set("joined", *n)?;
                "sharing"
            }
            Page::Connecting => "connecting",
            Page::Review(p) => {
                data.set("cached", self.cached)?;
                data.set("title", p.title.as_str())?;
                data.set("game", super::settings::view(lua, &p.context)?)?;
                data.set("bytes", p.bytes)?;
                digest(&p.digest)?;
                data.set("seats", direct::local_seats(&p.owners, p.owner))?;
                data.set(
                    "peers",
                    p.peers
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| *i != usize::from(p.owner))
                        .map(|(_, ip)| ip.to_string())
                        .collect::<Vec<_>>(),
                )?;
                "review"
            }
            Page::Receiving if menu.pending.is_some() => "admitted",
            Page::Receiving => "receiving",
        };
        data.set("mode", mode)?;
        if matches!(self.page, Page::Host | Page::Sharing(_)) {
            if let Some(ip) = self.addresses.first() {
                data.set("ip", ip.to_string())?;
                data.set("loopback", ip.is_loopback())?;
                data.set("internet", self.internet)?;
                if self.internet {
                    let endpoint = self.address();
                    data.set("endpoint", endpoint.map(|addr| addr.to_string()))?;
                    data.set("forward", !room::public(*ip))?;
                    data.set("v6", ip.is_ipv6())?;
                    data.set("port", endpoint.map_or(ROOM_PORT, |addr| addr.port()))?;
                }
            }
            data.set("switch", self.addresses.len() > 1)?;
            data.set("reuse", self.active_host().is_some())?;
            if let Some(g) = self.last.as_ref() {
                data.set("last", files::hex(&g.digest)[..12].to_owned())?;
                data.set("lastGame", super::settings::view(lua, &g.context)?)?;
            }
            if let Some(g) = self.offering.as_ref() {
                data.set("title", g.title.as_str())?;
                data.set("game", super::settings::view(lua, &g.context)?)?;
                data.set("bytes", g.bytes().len())?;
                digest(&g.digest)?;
                data.set("count", *g.owners.iter().max().unwrap())?;
            }
        } else if let Some(invite) = &self.guest {
            data.set("address", invite.address.to_string())?;
            data.set("loopback", invite.address.ip().is_loopback())?;
            data.set("internet", room::public(invite.address.ip()))?;
        }
        Ok(data)
    }

    fn address(&self) -> Option<SocketAddr> {
        let ip = *self.addresses.first()?;
        if room::public(ip) {
            Some(SocketAddr::new(ip, ROOM_PORT))
        } else {
            self.external
        }
    }

    fn networks(&mut self, internet: bool) -> Result<()> {
        let interfaces = if_addrs::get_if_addrs()
            .map_err(|_| "Cannot list local networks.")?
            .into_iter()
            .filter(if_addrs::Interface::is_oper_up)
            .map(|a| (a.ip(), a.index));
        let mut addresses = networks(interfaces, preferred_network(), internet);
        if addresses.is_empty() {
            return Err("No Internet network found. Check your connection.");
        }
        if self.internet != internet {
            self.host = None;
            self.external = None;
        }
        if let Some(h) = &self.host {
            if let Some(i) = addresses.iter().position(|ip| *ip == h.bound.ip()) {
                addresses.rotate_left(i);
            } else {
                self.host = None;
                self.external = None;
            }
        }
        self.internet = internet;
        self.addresses = addresses;
        self.page = Page::Host;
        Ok(())
    }
}

impl<'a> Launcher<'a> {
    pub(crate) fn set_room_wake(&mut self, wake: impl Fn() + Send + Sync + 'static) {
        self.lobby.wake = Some(Arc::new(wake));
    }

    pub(crate) fn waiting_on_pipe(&self) -> bool {
        self.waiting && self.lobby.task.is_none()
    }

    pub(super) fn played(&mut self, confirmed: bool, progress: Option<Progress>) {
        if let Some(game) = self.lobby.offering.take()
            && confirmed
        {
            // Resuming A while B is selected does not make B a played game.
            if game.digest == self.digest {
                self.remember_selection(Some(game.bytes()));
            }
            self.lobby.last = Some(game);
        }
        // Remembering a cartridge can replace the library message. Always
        // show a failed save, including one detected during the final flush.
        if let Some(mut progress) = progress {
            self.library_warning = progress.finish().or(self.library_warning);
        }
    }

    fn paste_invite(&mut self, text: Result<String>) {
        self.lobby.page = Page::Join;
        self.message = match text.ok().and_then(|code| Invite::parse(&code).ok()) {
            Some(invite) => {
                self.lobby.guest = Some(invite);
                ""
            }
            None if self.lobby.guest.is_some() => "Paste failed. Previous invite still selected.",
            None => PASTE,
        };
    }

    pub(super) fn lobby(&mut self, action: &[u8]) -> Result<()> {
        self.message = "";
        match action {
            b"share" | b"internet" if self.selected.is_some() && self.slots() >= 2 => {
                self.lobby.networks(action == b"internet")?;
            }
            b"resume" if self.lobby.last.is_some() => self.lobby.networks(self.lobby.internet)?,
            b"external" if self.lobby.internet => {
                let address = public_address(&clipboard().map_err(|_| ADDRESS)?)?;
                self.lobby.host = None;
                self.lobby.external = Some(address);
            }
            b"find" => self.lobby.page = Page::Join,
            b"network" if !self.lobby.addresses.is_empty() => {
                self.lobby.host = None;
                self.lobby.external = None;
                self.lobby.addresses.rotate_left(1);
            }
            b"offer" | b"again" => self.offer(action == b"again")?,
            b"paste" | b"invite" => self.paste_invite(clipboard()),
            b"tag" if self.can_switch_player() => {
                self.choose_player(clipboard().map_err(|_| player::TAG)?)?;
            }
            b"player" => {
                self.open_player(|tag, stop| crate::builds::player(tag, || stop.cancelled()))?
            }
            b"connect" => self.connect()?,
            b"accept" | b"once" | b"decline" if matches!(self.lobby.page, Page::Review(_)) => {
                self.lobby.save =
                    action == b"accept" && self.library.is_some() && !self.lobby.cached;
                self.lobby
                    .task
                    .as_ref()
                    .ok_or(RETRY)?
                    .reply
                    .send(if action == b"decline" {
                        Reply::Decline
                    } else {
                        Reply::Join(self.lobby.names.to_vec())
                    })
                    .map_err(|_| RETRY)?;
                self.lobby.page = Page::Receiving;
            }
            b"copy" => {
                let host = self.lobby.host.as_ref().ok_or(RETRY)?;
                if host.expired() {
                    return Err("Invite expired. Offer again.");
                }
                clipboard_win::set_clipboard_string(&host.invite.code())
                    .map_err(|_| "Cannot copy. Try again.")?;
                self.message = "Copied. Send privately to your testers.";
            }
            b"forget" => self.lobby.guest = None,
            b"end" | b"leave" => {
                if action == b"end" {
                    self.end_offer("");
                    self.lobby.host = None;
                    self.lobby.last = None;
                }
                self.lobby.page = Page::Closed;
                if let Some(index) = self.preset.as_ref().and_then(|p| p.return_to) {
                    self.choose(Some(index), self.setup.as_ref().unwrap().0.seed)?;
                }
            }
            b"stop" => self.end_offer(""),
            _ => return Err("Choose a playtest action."),
        }
        Ok(())
    }

    fn offer(&mut self, previous: bool) -> Result<()> {
        let l = &mut self.lobby;
        let ip = *l.addresses.first().ok_or(RETRY)?;
        let (game, installation) = if previous {
            self.inspection = None;
            let game = l.last.clone().ok_or(RETRY)?;
            let installation = game.reinstall(self.budgets).map_err(|e| message(&e))?;
            (game, installation)
        } else {
            let selected = self.selected.as_ref().ok_or(RETRY)?;
            let source = file(&selected.path, "axrom")?;
            let context = &self.setup.as_ref().ok_or(RETRY)?.0;
            let mut pair = Game::read(
                self.budgets,
                &l.storage,
                source,
                context,
                &self.owners,
                self.inspection.take(),
            )
            .map_err(|e| message(&e))?;
            if pair.0.digest != self.digest {
                return Err("Cartridge changed. Open it again.");
            }
            if pair.1.title().is_none() {
                pair.0.title = selected.room_name();
            }
            pair
        };
        let round = direct::prepare(
            installation,
            None,
            None,
            game.digest,
            Some((&game.owners, 0)),
        )
        .map_err(|e| message(&e))?;
        let pending = self.stage_round(round, None).map_err(|e| message(&e))?;
        let l = &mut self.lobby;
        let active = l.active_host();
        let new_invite = active.is_none() && (l.last.is_some() || l.host.is_some());
        let (host, listener) = match active {
            Some(h) => (
                h.clone(),
                h.reopen()
                    .map_err(|_| "Cannot reopen. End the room and try again.")?,
            ),
            _ if l.internet => Host::single_port(ip, l.address().ok_or(ADDRESS)?)
                .map_err(|_| "Cannot host. Check the network and TCP port.")?,
            _ => {
                let IpAddr::V4(ip) = ip else {
                    return Err(RETRY);
                };
                Host::open(ip).map_err(|_| "Cannot host. Check the chosen network.")?
            }
        };
        let copy = game.clone();
        let serving = host.clone();
        let names = l.names.clone();
        let mut progress = self.progress.as_ref().map(Progress::for_room);
        l.task = Some(Task::start(l.wake.clone(), move |stop, post, _| {
            let values = progress
                .as_mut()
                .map(|p| p.launch_room(&copy.digest, &copy.owners, 0));
            let wire = serving.share(
                listener,
                copy,
                stop,
                &names,
                values,
                Some(&|n| {
                    post(Notice::Joined(n));
                }),
            )?;
            Ok(Joined { wire, progress })
        })?);
        l.host = Some(host);
        l.offering = Some(game);
        l.page = Page::Sharing(0);
        if new_invite {
            self.message = "New invite. Copy it and share privately.";
        }
        self.pending = Some(pending);
        self.waiting = true;
        Ok(())
    }

    fn connect(&mut self) -> Result<()> {
        let invite = self.lobby.guest.clone().ok_or(PASTE)?;
        let storage = self.lobby.storage.clone();
        let library = self.library.clone();
        let mut progress = self.progress.as_ref().map(Progress::for_room);
        let wake = self.lobby.wake.clone();
        self.lobby.task = Some(Task::start(wake, move |stop, post, rx| {
            let (wire, ()) = invite.receive(
                &storage,
                0,
                stop,
                |p, check| {
                    let local = library
                        .as_ref()
                        .and_then(|lib| lib.find(p.digest))
                        .and_then(|game| file(&game.path, "axrom").ok())
                        .and_then(|f| p.local(&storage, f));
                    if !post(Notice::Review(Box::new(p.clone()), local.is_some())) {
                        return Ok(None);
                    }
                    loop {
                        match rx.recv_timeout(std::time::Duration::from_millis(200)) {
                            Ok(Reply::Join(names)) => {
                                return Ok(Some(room::Approval { local, names }));
                            }
                            Ok(_) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                                return Ok(None);
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => check()?,
                        }
                    }
                },
                |p, rom| {
                    let rom = Arc::new(rom);
                    let digest = p.digest;
                    let label = p.title.clone();
                    let owners = p.owners.clone();
                    let owner = p.owner;
                    if post(Notice::Admit(Box::new(p), Arc::clone(&rom)))
                        && let Ok(Reply::Ready { save }) = rx.recv()
                    {
                        if save && let Some(lib) = &library {
                            post(Notice::Saved(lib.save(digest, label, &rom)));
                        }
                        let values = progress
                            .as_mut()
                            .map(|p| p.launch_room(&digest, &owners, owner));
                        Ok(((), values))
                    } else {
                        Err(Failure::input("peer_admission", "rom"))
                    }
                },
            )?;
            Ok(Joined { wire, progress })
        })?);
        self.lobby.page = Page::Connecting;
        self.waiting = true;
        Ok(())
    }

    fn end_offer(&mut self, message: &'static str) {
        let l = &mut self.lobby;
        l.task = None;
        l.page = if l.offering.take().is_some() || matches!(l.page, Page::Host) {
            Page::Host
        } else {
            Page::Join
        };
        self.waiting = false;
        self.pending = None;
        self.message = message;
    }

    pub(super) fn poll_lobby(&mut self) -> Option<bool> {
        let mut next = self.lobby.task.as_ref()?.inbox.try_recv();
        self.lobby.redraw |= !matches!(next, Err(TryRecvError::Empty));
        while let Ok(notice) = next {
            match notice {
                Notice::PlayerReady => {
                    // Only the still-current task gets a launch permit. Back
                    // drops the channels even if the result was already queued.
                    let _ = self.lobby.task.as_ref()?.reply.send(Reply::OpenPlayer);
                    return Some(false);
                }
                Notice::PlayerDone(message) => {
                    self.end_offer(message);
                    return Some(false);
                }
                Notice::Joined(count) => self.lobby.page = Page::Sharing(count),
                Notice::Review(preview, cached) => {
                    self.lobby.cached = cached;
                    self.lobby.page = Page::Review(preview);
                }
                Notice::Saved(Some(game)) => self.remember(game),
                Notice::Saved(None) => self.library_warning = Some(super::library::NOT_SAVED),
                Notice::Admit(preview, rom) => {
                    match preview
                        .admit(self.budgets, &rom)
                        .and_then(|installation| {
                            direct::prepare(
                                installation,
                                None,
                                None,
                                preview.digest,
                                Some((&preview.owners, preview.owner)),
                            )
                        })
                        .and_then(|round| self.stage_round(round, None))
                    {
                        Ok(pending) => {
                            self.pending = Some(pending);
                            let _ = self.lobby.task.as_ref()?.reply.send(Reply::Ready {
                                save: self.lobby.save,
                            });
                        }
                        Err(e) => self.end_offer(message(&e)),
                    }
                    // The worker was blocked on Ready. Any notices it can now
                    // produce belong to the next wake, after admission.
                    return Some(false);
                }
                Notice::Done(Err(e)) => {
                    self.end_offer(
                        if matches!(self.lobby.page, Page::Connecting)
                            && e.reason == "incompatible_setup"
                        {
                            "Check seats or match the host's Console. Retry."
                        } else {
                            message(&e)
                        },
                    );
                    return Some(false);
                }
                Notice::Done(Ok(joined)) => {
                    self.waiting = false;
                    self.lobby.task = None;
                    self.lobby.page = Page::Closed;
                    let Some(pending) = &mut self.pending else {
                        self.end_offer(RETRY);
                        return Some(false);
                    };
                    pending.progress = joined.progress;
                    self.connection = Some(joined.wire);
                    return Some(true);
                }
            }
            next = self.lobby.task.as_ref()?.inbox.try_recv();
        }
        if matches!(next, Err(TryRecvError::Disconnected)) {
            self.end_offer(RETRY);
        }
        Some(false)
    }
}

#[test]
fn forwarding_uses_the_routed_adapter_even_with_virtual_networks_and_ipv6() {
    let physical = IpAddr::from([192, 168, 1, 10]);
    let virtual_lan = IpAddr::from([172, 16, 0, 1]);
    let v6 = "2600::1".parse().unwrap();
    let cards = [
        (virtual_lan, Some(1)),
        (v6, Some(2)),
        (physical, Some(2)),
        (virtual_lan, Some(3)),
    ];
    assert_eq!(networks(cards, Some(2), true), [physical, virtual_lan, v6]);
    assert_eq!(
        networks(cards, Some(2), false),
        [physical, virtual_lan, Ipv4Addr::LOCALHOST.into()]
    );
    assert_eq!(networks([(v6, Some(2))], None, true), [v6]);
    assert_eq!(networks([], None, false), [IpAddr::V4(Ipv4Addr::LOCALHOST)]);
}

#[test]
fn internet_offer_needs_a_reachable_address() {
    let lan = "192.168.2.5".parse().unwrap();
    let mut lobby = Lobby {
        addresses: vec![lan],
        internet: true,
        ..Lobby::default()
    };
    assert_eq!(lobby.address(), None);
    for bad in [
        "127.0.0.1",
        "10.1.2.3",
        "100.66.1.2",
        "23.45.67.89:22",
        "https://example.org",
    ] {
        assert!(public_address(bad).is_err());
    }
    let forwarded = public_address("23.45.67.89:43210").unwrap();
    lobby.external = Some(forwarded);
    assert_eq!(lobby.address(), Some(forwarded));
    lobby.addresses[0] = "2600::1".parse().unwrap();
    assert_eq!(
        lobby.address(),
        Some(SocketAddr::new(lobby.addresses[0], ROOM_PORT))
    );
}

#[test]
fn room_arrivals_share_one_redraw_and_worker_exit_wakes_the_launcher() {
    use std::time::Duration;

    let budgets = crate::Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    let (event, wakes) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let guests = ax_core::input::MAX_SLOTS - 1;
    menu.set_room_wake(move || {
        let _ = event.send(());
    });
    menu.lobby.task = Some(
        Task::start(menu.lobby.wake.clone(), move |_, post, _| {
            for n in 1..=guests {
                post(Notice::Joined(n));
            }
            let _ = wait.recv();
            Err(Failure::input("invite_declined", "peer"))
        })
        .unwrap(),
    );
    menu.waiting = true;
    for _ in 0..guests {
        wakes.recv_timeout(Duration::from_secs(5)).unwrap();
    }
    assert!(!menu.poll() && menu.take_redraw());
    assert!(matches!(menu.lobby.page, Page::Sharing(n) if n == guests));
    assert!(!menu.poll() && !menu.take_redraw());

    release.send(()).unwrap();
    wakes.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(!menu.poll() && menu.take_redraw());
    assert!(!menu.waiting && menu.lobby.task.is_none());
    assert!(menu.message.contains("declined"));
}

#[test]
fn failed_replacement_does_not_connect_the_previous_room() {
    let budgets = crate::Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    // Read only the action IDs. Stand in for the clipboard and never connect.
    let action = |menu: &Launcher<'_>, event: &str| {
        menu.dispatch(event, [-1.; 2])
            .unwrap()
            .0
            .as_string()
            .unwrap()
            .to_string_lossy()
    };
    assert_eq!(action(&menu, "Paste"), "lan_invite");
    menu.paste_invite(Err(PASTE));
    assert!(menu.shows(PASTE) && menu.lobby.guest.is_none());
    assert_eq!(action(&menu, "Enter"), "lan_paste");
    let original = Invite::example();
    menu.paste_invite(Ok(original.code()));
    assert_eq!(action(&menu, "Enter"), "lan_connect");

    assert_eq!(action(&menu, "Paste"), "lan_paste");
    menu.paste_invite(Ok(format!("dev-{}-1-1", "a".repeat(40))));
    assert!(menu.shows("Paste failed. Previous invite still selected."));
    assert_eq!(action(&menu, "Enter"), "lan_paste");
    menu.click("lan_leave", None);
    assert_eq!(action(&menu, "Paste"), "lan_invite");
    menu.paste_invite(Err(PASTE));
    assert_eq!(action(&menu, "Enter"), "lan_paste");
    assert!(menu.lobby.guest.as_ref().unwrap().code() == original.code());

    let mut replacement = original;
    replacement.address.set_port(replacement.address.port() + 1);
    menu.paste_invite(Ok(replacement.code()));
    assert!(menu.message.is_empty());
    assert!(menu.lobby.guest.as_ref().unwrap().code() == replacement.code());
    assert_eq!(action(&menu, "Enter"), "lan_connect");
    assert!(!menu.waiting && menu.lobby.task.is_none() && menu.connection.is_none());
}

#[test]
fn refused_guest_can_paste_the_invite_again() {
    let budgets = crate::Budgets::new(32 << 20);
    let mut menu = Launcher::new(&budgets).unwrap();
    let profile = tempfile::tempdir().unwrap();
    menu.open_profile(Some(profile.path().to_owned()), true);
    menu.lobby.guest = Some(Invite::example());
    let (event, wake) = mpsc::channel();
    menu.set_room_wake(move || {
        let _ = event.send(());
    });
    menu.lobby.page = Page::Connecting;
    menu.waiting = true;
    menu.lobby.task = Some(
        Task::start(menu.lobby.wake.clone(), |_, _, _| {
            Err(Failure::input("incompatible_setup", "peer"))
        })
        .unwrap(),
    );
    wake.recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    assert!(!menu.poll() && !menu.waiting);
    assert!(menu.lobby.guest.is_some());
    assert!(menu.button("lan_tag").is_some());
    assert!(menu.shows("Check seats or match the host's Console. Retry."));
    assert!(menu.button("lan_paste").is_some());
}

#[test]
fn cancelled_worker_holds_the_candidate_until_it_exits() {
    use crate::MAX_PACKAGED_BYTES as MAX;
    use std::{sync::Arc, time::Duration};

    let storage = Packages::default();
    let stage = |n| storage.read(std::io::repeat(0), n).unwrap();
    let last = stage(MAX).unwrap();
    let candidate = Arc::new(stage(MAX).unwrap());
    let worker = candidate.clone();
    let (release, wait) = mpsc::channel();
    let (done, drained) = mpsc::channel();
    let task = Task::start(None, move |_, _, _| {
        let _ = wait.recv();
        drop(worker);
        let _ = done.send(());
        Err(Failure::input("invite_declined", "peer"))
    })
    .unwrap();
    drop(task);
    drop(candidate);
    assert_eq!(storage.usage().live, 2 * MAX);
    assert!(stage(1).is_none());
    release.send(()).unwrap();
    drained.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(storage.usage().live, MAX);
    drop(stage(MAX).unwrap());
    drop(last);
    assert_eq!(storage.usage().live, 0);
    assert_eq!(storage.usage().peak, 2 * MAX);
}

#[test]
fn a_room_needing_five_pads_stops_before_the_invite() {
    use crate::local::{Layout, Profile, Target};
    crate::ax_compile_worker();
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let project = dir.path();
    std::fs::write(
        project.join("ax.toml"),
        "entry='main.luau'\ncontract=1\nactions=[['fire','button']]\n[modes]\narena=[[6]]\n",
    )
    .unwrap();
    std::fs::write(
        project.join("main.luau"),
        "return {init=function() end,update=function() end,draw=function() end}",
    )
    .unwrap();
    let rom = project.join("arena.axrom");
    ax_core::cartridge::export::build(project)
        .unwrap()
        .publish(&rom)
        .unwrap();
    let budgets = crate::Budgets::new(32 << 20);
    let mut host = Launcher::new(&budgets).unwrap();
    host.open_library(home.path());
    host.select(rom).unwrap();
    host.owners = vec![0, 0, 0, 0, 0, 1];
    host.lobby.addresses = vec![IpAddr::V4(Ipv4Addr::LOCALHOST)];
    let schema = host.schema().unwrap();
    let profile = Profile::default();
    let layout = Layout::with_profile(&schema, 5, &profile);
    // Remove Space. The pad binding still applies when this profile is reloaded.
    let (changed, _) = profile
        .edit(&layout, Target { seat: 0, action: 0 }, 0, None)
        .unwrap();
    host.library
        .as_ref()
        .unwrap()
        .save_controls(&host.digest, &changed)
        .unwrap();
    assert!(host.offer(false).unwrap_err().contains("Controls"));
    assert!(host.pending.is_none() && host.lobby.host.is_none() && !host.waiting);

    host.library
        .as_ref()
        .unwrap()
        .save_controls(&host.digest, &profile)
        .unwrap();
    host.offer(false).unwrap();
    assert!(host.pending.is_some() && host.waiting);
    host.end_offer("");
}

// Use the actual launcher actions and sockets, substituting an in-memory
// handoff only for the user's shared system clipboard.
#[test]
fn invite_again_after_decline_and_file_replacement() {
    use crate::Budgets;
    use ax_core::cartridge::export::build;
    use std::{
        os::windows::fs::OpenOptionsExt,
        path::Path,
        time::{Duration, Instant},
    };
    crate::ax_compile_worker();

    fn click(menu: &mut Launcher<'_>, x: f64, y: f64) {
        for event in ["down", "up"] {
            assert!(
                !menu
                    .event(event, [x, y], |_| unreachable!())
                    .unwrap_or_else(|_| panic!("menu at {event} {x} {y}"))
            );
        }
    }
    fn poll(
        host: &mut Launcher<'_>,
        guest: &mut Launcher<'_>,
        wakes: &Receiver<()>,
        review: bool,
    ) -> bool {
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut checked = false;
        while wakes
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .is_ok()
        {
            host.poll();
            guest.poll();
            if guest.waiting && guest.pending.is_some() && !checked {
                assert!(guest.shows("Game checked") && guest.shows("Cancel"));
                assert!(guest.connection.is_none());
                checked = true;
            }
            if matches!(guest.lobby.page, Page::Review(_)) && review
                || !host.waiting && !guest.waiting && !review
            {
                return checked;
            }
        }
        panic!(
            "waiting for playtest. Host {} guest {}",
            host.message, guest.message
        );
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("export.axrom");
    let host_budget = Budgets::new(32 << 20);
    let guest_budget = Budgets::new(32 << 20);
    let mut host = Launcher::new(&host_budget).unwrap();
    let mut guest = Launcher::new(&guest_budget).unwrap();
    let host_home = tempfile::tempdir().unwrap();
    host.open_library(host_home.path());
    host.progress = Some(Progress::open(Some(host_home.path())));
    guest.open_library(dir.path());
    guest.progress = Some(Progress::open(Some(dir.path())));
    let mut code = None;
    let mut first = None;
    let mut kept = 0;
    let mut host_peak = 0;
    for (name, again, yes) in [
        ("pickup", false, true),
        ("pulse", false, false),
        ("pulse", true, true),
        ("pulse", false, true),
    ] {
        let (event, wakes) = mpsc::channel();
        let wake = move || {
            let _ = event.send(());
        };
        host.set_room_wake(wake.clone());
        guest.set_room_wake(wake);
        let root = Path::new("examples").join(name);
        let build = build(&root).unwrap();
        std::fs::write(&path, build.bytes()).unwrap();
        let replace = first.is_some() && !again && yes;
        if first.is_some() {
            assert_eq!(host.recent.len(), 1);
        }
        if first.is_none() {
            host.select(path.clone()).unwrap();
            // Both players bring their first local profile, even with the
            // host in seat two and the guest joining without a library copy.
            let saved_game = host.digest;
            for (menu, value) in [(&mut host, b"14"), (&mut guest, b"12")] {
                let p = menu.progress.as_mut().unwrap();
                p.select(&saved_game);
                assert_eq!(p.launch(1), [None]);
                p.sink().unwrap().submit(ax_core::game::ConfirmedSave {
                    slot: 1,
                    tick: 0,
                    bytes: Some(value.to_vec()),
                });
                assert_eq!(p.finish(), None);
            }
            // Preferences can precede a download. Only the guest customized
            // the original ROM, with no saved game or selection on joining.
            let mut earlier = Launcher::new(&guest_budget).unwrap();
            earlier.open_library(dir.path());
            earlier.select(path.clone()).unwrap();
            for id in ["controls", "1", "1"] {
                earlier.click(id, None);
            }
            earlier.bind_button(crate::local::Control::keyboard(
                winit::keyboard::KeyCode::KeyI,
            ));
            assert!(earlier.local_controls().profile.changed(0));
        } else if replace {
            // The old and new games have the same visible filename. Picking a
            // replacement must not offer it or discard the confirmed build.
            host.click("lan_resume", None);
            host.click("open", None);
            assert!(host.selected.is_none() && host.button("lan_again").is_some());
            host.click("open", Some(&path));
            assert!(!host.waiting && host.lobby.task.is_none());
            assert!(host.shows("Same invite"));
            let old = host.lobby.last.as_ref().unwrap().digest;
            assert_ne!(old, host.digest);
            assert!(host.shows(&format!("Host last build  {}", &files::hex(&old)[..12])));
            assert!(host.shows(&format!(
                "Start hosting  {}",
                &files::hex(&host.digest)[..12]
            )));
        } else if host.button("1").is_some() {
            host.click("1", None);
        } else {
            // Declining the new export leaves the old identity on file.
            host.click("manage", None);
            host.click("1", None);
            assert!(host.shows("Changed"));
            host.click("retry_game", None);
        }
        assert_eq!(host.selected.as_ref().unwrap().path, path);
        if !replace {
            host.click("friends", None);
        }
        if first.is_none() {
            host.click("seat", None); // Host player 2.
            host.click("settings", None);
            host.click("seed", None);
            super::tests::enter(&mut host, "42");
            host.click("params", None);
            host.click("1", None);
            super::tests::enter(&mut host, "20");
            host.click("return", None);
            host.click("return", None);
        }
        assert_eq!(host.owners, [1, 0]);
        if !yes {
            host.click("seat", None); // A declined swap must not stick.
        }
        if first.is_none() {
            host.click("players", None);
            super::tests::enter(&mut host, "Sky Pilot");
        }
        if !replace {
            click(&mut host, 300., 117.); // Same network
        }
        assert!(matches!(host.lobby.page, Page::Host));
        assert!(host.shows("Share as   export"));
        assert!(host.shows("Everyone gets your full saves"));
        while host.lobby.addresses[0] != IpAddr::V4(Ipv4Addr::LOCALHOST) {
            click(&mut host, 32., 58.);
        }
        click(&mut host, 32., if again { 148. } else { 126. });
        assert!(host.waiting, "{}", host.message);
        assert!(host.shows("This PC only"));
        let offered = if again { kept } else { build.bytes().len() };
        let live = if again { kept } else { kept + offered };
        host_peak = host_peak.max(live);
        assert_eq!(host.lobby.storage.usage().live, live);
        assert_eq!(host.lobby.storage.usage().peak, host_peak);
        let token = host.lobby.host.as_ref().unwrap().invite.code();
        assert!(code.get_or_insert_with(|| token.clone()) == &token);
        click(&mut guest, 32., 204.);
        if guest.lobby.guest.is_none() {
            guest.lobby.guest = Some(Invite::parse(&token).unwrap());
        }
        assert!(guest.shows("Connect on this PC"));
        click(&mut guest, 32., 94.);
        assert!(
            host.waiting && guest.waiting && !host.waiting_on_pipe() && !guest.waiting_on_pipe()
        );
        assert!(!poll(&mut host, &mut guest, &wakes, true));
        let Page::Review(p) = &guest.lobby.page else {
            unreachable!()
        };
        assert!(guest.pending.is_none() && guest.connection.is_none());
        assert!(guest.shows("Everyone gets your full saves"));
        assert_eq!(p.owner, 1);
        assert_eq!(p.owners, if yes { [1, 0] } else { [0, 1] });
        assert_eq!(p.bytes, offered);
        assert_eq!(p.title, "export");
        if name == "pickup" || again {
            assert_eq!(p.context.seed, 42);
            assert_eq!(p.context.params["spawn_distance"], 20);
        }
        assert_eq!(guest.lobby.cached, again);
        assert_eq!(
            guest.lobby.storage.usage().live,
            if again { offered } else { 0 }
        );
        assert_eq!(
            guest.lobby.storage.usage().peak,
            if again { offered } else { 0 }
        );
        assert_eq!(p.digest, if again { first.unwrap() } else { host.digest });
        assert!(!guest.paint(&guest_budget).unwrap().0.is_empty());
        let digest = p.digest;
        guest.click("players", None);
        super::tests::enter(&mut guest, "Rae");
        for menu in [&mut host, &mut guest] {
            menu.click("settings", None);
            assert!(menu.button("seed").is_none());
            if name == "pickup" || again {
                let rows = menu.dispatch("paint", [-1.; 2]).unwrap().1.unwrap();
                assert!(rows.sequence_values::<mlua::Table>().any(|row| {
                    row.unwrap().get::<String>(5).unwrap().trim() == "spawn_distance    20"
                }));
            }
            menu.click("return", None);
        }
        host.click("build", None);
        let details = host.dispatch("paint", [-1.; 2]).unwrap().1.unwrap();
        let text = details
            .sequence_values::<mlua::Table>()
            .map(|row| row.unwrap().get::<String>(5).unwrap())
            .collect::<Vec<_>>()
            .join(" ");
        let hex = files::hex(&digest);
        assert!(text.contains("Unverified") && text.contains(&format!("{offered} bytes")));
        assert!(text.contains(&hex[..32]) && text.contains(&hex[32..]));
        host.click("build", None);
        if let Some(old) = first {
            assert_eq!(old == digest, again);
        }
        first.get_or_insert(digest);
        if yes && !again && name == "pulse" {
            guest.click("lan_once", None);
        } else {
            click(&mut guest, 32., if yes { 208. } else { 186. });
        }
        assert_eq!(poll(&mut host, &mut guest, &wakes, false), yes);
        if yes {
            let changed = |m: &Launcher<'_>| m.pending.as_ref().unwrap().profile.changed(0);
            assert!(!changed(&host));
            assert_eq!(changed(&guest), first == Some(digest));
        }
        for m in [&mut host, &mut guest] {
            assert_eq!(m.connection.is_some(), yes, "{}", m.message);
            assert_eq!(m.pending.is_some(), yes);
            if yes {
                let wire = m.connection.as_ref().unwrap();
                assert_eq!(wire.roster, ["Rae", "Sky Pilot"]);
                let expected = if Some(digest) == first {
                    vec![Some(b"12".to_vec()), Some(b"14".to_vec())]
                } else {
                    vec![None, None]
                };
                assert_eq!(wire.saves.as_ref(), Some(&expected));
                let pending = m.pending.as_ref().unwrap();
                assert!(pending.progress.as_ref().unwrap().sink().is_some());
                m.cancel("");
            } else {
                click(m, 32., 208.);
            }
        }
        if yes {
            assert_eq!(host.lobby.storage.usage().live, live);
            if name == "pulse" && !again {
                // A still belongs to the room. Repair the saved B from the
                // admitted offer even after its source has changed again.
                let copy = host
                    .library
                    .as_ref()
                    .unwrap()
                    .save(host.digest, "export".into(), build.bytes())
                    .unwrap();
                std::fs::write(&copy.path, b"partial").unwrap();
                std::fs::write(&path, b"re-exporting").unwrap();
                host.played(true, None);
                assert!(std::fs::read(&copy.path).unwrap() == build.bytes());
                assert_eq!(host.lobby.storage.usage().peak, host_peak);
                std::fs::write(&path, build.bytes()).unwrap();
            } else if !again {
                // Saving failed while the library can still remember the game.
                let mut failed = Progress::open(None);
                failed.launch(1);
                let warning = *failed.warning.get().unwrap();
                host.played(true, Some(failed));
                assert_eq!(host.library_warning, Some(warning));
            } else {
                host.played(true, None);
            }
            kept = offered;
        } else {
            assert_eq!(host.lobby.last.as_ref().unwrap().digest, first.unwrap());
        }
        assert_eq!(guest.lobby.storage.usage().live, 0);
        assert_eq!(
            guest.lobby.storage.usage().peak,
            if yes { offered } else { 0 }
        );
        // A fresh guest can rejoin A without receiving it again. Declining B
        // or playing it once must never put B in the library.
        guest = Launcher::new(&guest_budget).unwrap();
        guest.open_library(dir.path());
        guest.progress = Some(Progress::open(Some(dir.path())));
        assert_eq!(guest.recent.len(), 1);
        assert_eq!(guest.recent[0].digest, first.unwrap());
        assert_eq!(guest.recent[0].label, "export");
        assert_eq!(host.lobby.storage.usage().live, kept);
        host.back("");
        guest.back("");
    }
    assert_ne!(host.lobby.last.as_ref().unwrap().digest, first.unwrap());
    click(&mut host, 310., 203.);
    click(&mut host, 32., 190.);
    assert!(host.lobby.host.is_none() && host.lobby.last.is_none());
    assert_eq!(host.lobby.storage.usage().live, 0);
    let cached = guest.recent[0].path.clone();
    guest.click("1", None);
    assert_eq!(guest.digest, first.unwrap());
    guest.play_to_frame();
    guest.back("");
    // Do not play a different valid game under the downloaded identity.
    std::fs::copy(&path, &cached).unwrap();
    guest.click("1", None);
    assert!(guest.message.contains("changed"));
    assert!(guest.selected.is_none());
    // Playing a good external copy must restore the previously saved game.
    let good = dir.path().join("original.axrom");
    build(Path::new("examples/pickup"))
        .unwrap()
        .publish(&good)
        .unwrap();
    let lock = |p: &Path, share| {
        std::fs::File::options()
            .read(true)
            .share_mode(share)
            .open(p)
            .unwrap()
    };
    let record = cached.with_extension("game");
    let owned = std::fs::read(&record).unwrap();
    // Deny reading the index, then allow reads but deny replacing the ROM.
    for (target, share) in [(&record, 0), (&cached, 1)] {
        let held = lock(target, share);
        guest.select(good.clone()).unwrap();
        guest.play_to_frame();
        guest.back("");
        assert!(guest.shows("repair") && guest.recent[0].path == cached);
        drop(held);
        assert_eq!(std::fs::read(&record).unwrap(), owned);
        guest = Launcher::new(&guest_budget).unwrap();
        guest.open_library(dir.path());
        assert!(guest.recent[0].downloaded);
    }
    let moved = dir.path().join("moved.axrom");
    std::fs::rename(good, &moved).unwrap();
    guest.click("1", None);
    assert!(guest.selected.is_none() && guest.shows("rejoin"));
    // Workshop's checked preview can also repair a managed download.
    guest.select_startup(moved.clone(), false).unwrap();
    guest.play_to_frame();
    guest.back("");
    assert!(!guest.shows("repair"));
    assert_eq!(guest.recent[0].path, cached);
    guest = Launcher::new(&guest_budget).unwrap();
    guest.open_library(dir.path());
    guest.click("1", None);
    assert_eq!(guest.digest, first.unwrap());
    guest.play_to_frame();
    guest.back("");
    assert!(moved.is_file());
    // Lose the whole library while playing an external copy. Manage must
    // still delete the saved copy when access returns in the same process.
    let library = dir.path().join("Nethercore");
    let offline = dir.path().join("offline");
    std::fs::rename(&library, &offline).unwrap();
    guest.select(moved.clone()).unwrap();
    guest.play_to_frame();
    guest.back("");
    assert!(guest.library_warning.is_some());
    std::fs::rename(offline, library).unwrap();
    assert!(guest.recent[0].downloaded && guest.recent[0].path == cached);
    for target in [&cached, &record] {
        let held = lock(target, 1);
        guest.click("manage", None);
        guest.click("1", None);
        assert!(guest.shows("Delete game"));
        guest.click("remove_game", None);
        assert!(guest.shows("Cannot remove") && guest.recent.len() == 1);
        drop(held);
        guest = Launcher::new(&guest_budget).unwrap();
        guest.open_library(dir.path());
        guest.click("1", None);
        assert_eq!(guest.digest, first.unwrap());
        guest.play_to_frame();
        guest.back("");
    }
    guest.click("manage", None);
    guest.click("1", None);
    guest.click("remove_game", None);
    assert!(!cached.exists() && !record.exists() && guest.recent.is_empty());
    assert!(path.is_file() && moved.is_file());
    assert_eq!(host.recent.len(), 1);
    host.open_library(host_home.path());
    assert_eq!(host.recent.len(), 1);
    assert!(host.recent[0].downloaded);
    click(&mut host, 32., 72.);
    assert_eq!(host.owners, [0, 1]);
}

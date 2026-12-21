//! Native services for the bundled launcher. Only the System UI can request
//! clipboard access or network I/O. No socket or credential enters Luau.
use super::{Launcher, Result, file, peer_message};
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
    sync::mpsc::{self, Receiver, Sender, TryRecvError},
};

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
    pub(super) redraw: bool,
}

// The event thread owns the installation and its budget. The worker holds
// only socket state, immutable host data and a single bounded transfer.
enum Notice {
    Joined(usize),
    Review(Box<Preview>),
    Admit(Box<Preview>, Package),
    Done(crate::Result<Box<Wire>>),
}

struct Task {
    stop: Stop,
    inbox: Receiver<Notice>,
    reply: Sender<bool>,
}
impl Drop for Task {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}
impl Task {
    fn start(
        work: impl FnOnce(&Stop, &Sender<Notice>, Receiver<bool>) -> crate::Result<Wire>
        + Send
        + 'static,
    ) -> Result<Self> {
        let stop = Stop::default();
        let signal = stop.clone();
        let (tx, inbox) = mpsc::channel();
        let (reply, rx) = mpsc::channel();
        std::thread::Builder::new()
            .spawn(move || {
                let result = work(&signal, &tx, rx);
                let _ = tx.send(Notice::Done(result.map(Box::new)));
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
        "incompatible_setup" => "Use the same Console build on every computer.",
        "peer_io" | "peer_timeout" | "peer_disconnected" => RETRY,
        "changed_rom" => "Build changed. Open the cartridge again.",
        _ => peer_message(e),
    }
}

impl Lobby {
    pub(super) fn active_seats(&self) -> &[u8] {
        if self.host.as_ref().is_some_and(|host| !host.expired())
            && let Some(game) = &self.last
        {
            &game.owners
        } else {
            &[]
        }
    }

    pub(super) fn view(&self, lua: &Lua) -> mlua::Result<Table> {
        let data = lua.create_table()?;
        let digest = |value: &[u8; 32]| {
            let text = files::hex(value);
            data.set("digest", [&text[..32], &text[32..]])
        };
        let mode = match &self.page {
            Page::Closed => {
                data.set("resume", self.last.is_some())?;
                data.set("rejoin", self.guest.is_some())?;
                return Ok(data);
            }
            Page::Host => "host",
            Page::Join => "join",
            Page::Sharing(n) => {
                data.set("joined", *n)?;
                "sharing"
            }
            Page::Connecting => "connecting",
            Page::Review(p) => {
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
            Page::Receiving => "receiving",
        };
        data.set("mode", mode)?;
        if matches!(self.page, Page::Host | Page::Sharing(_)) {
            if let Some(ip) = self.addresses.first() {
                data.set("ip", ip.to_string())?;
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
            data.set("reuse", self.host.as_ref().is_some_and(|h| !h.expired()))?;
            if let Some(g) = self.last.as_ref() {
                data.set("last", files::hex(&g.digest)[..12].to_owned())?;
                data.set("lastGame", super::settings::view(lua, &g.context)?)?;
            }
            if let Some(g) = self.offering.as_ref() {
                data.set("title", g.title.as_str())?;
                data.set("game", super::settings::view(lua, &g.context)?)?;
                data.set("bytes", g.size())?;
                digest(&g.digest)?;
                data.set("count", *g.owners.iter().max().unwrap())?;
            }
        } else if let Some(invite) = &self.guest {
            data.set("address", invite.address.to_string())?;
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
    pub(super) fn played(&mut self, confirmed: bool) {
        if let Some(game) = self.lobby.offering.take()
            && confirmed
        {
            // Resuming A while B is selected does not make B a played game.
            if game.digest == self.digest {
                self.remember_selection();
            }
            self.lobby.last = Some(game);
        }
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
            b"paste" => {
                self.lobby.guest = None;
                self.lobby.guest = Some(Invite::parse(&clipboard()?).map_err(|_| PASTE)?);
            }
            b"connect" => self.connect()?,
            b"accept" | b"decline" => {
                let yes = action == b"accept";
                self.lobby
                    .task
                    .as_ref()
                    .ok_or(RETRY)?
                    .reply
                    .send(yes)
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
        self.slot.unload();
        let (game, installation) = if previous {
            let game = l.last.clone().ok_or(RETRY)?;
            let installation = game.reinstall(self.budgets).map_err(|e| message(&e))?;
            (game, installation)
        } else {
            let source = file(&self.selected.as_ref().ok_or(RETRY)?.path, "axrom")?;
            let context = &self.setup.as_ref().ok_or(RETRY)?.0;
            let pair = Game::read(self.budgets, &l.storage, source, context, &self.owners)
                .map_err(|e| message(&e))?;
            if pair.0.digest != self.digest {
                return Err("Cartridge changed. Open it again.");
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
        let (host, listener) = match &l.host {
            Some(h) if !h.expired() => (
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
        l.task = Some(Task::start(move |stop, tx, _| {
            serving.share(listener, copy, stop, |n| {
                let _ = tx.send(Notice::Joined(n));
            })
        })?);
        l.host = Some(host);
        l.offering = Some(game);
        l.page = Page::Sharing(0);
        self.pending = Some((round, None));
        self.waiting = true;
        Ok(())
    }

    fn connect(&mut self) -> Result<()> {
        let invite = self.lobby.guest.clone().ok_or(PASTE)?;
        let storage = self.lobby.storage.clone();
        self.lobby.task = Some(Task::start(move |stop, tx, rx| {
            let (wire, ()) = invite.receive(
                &storage,
                0,
                stop,
                |p, check| {
                    if tx.send(Notice::Review(Box::new(p.clone()))).is_err() {
                        return Ok(false);
                    }
                    loop {
                        match rx.recv_timeout(std::time::Duration::from_millis(200)) {
                            Ok(yes) => return Ok(yes),
                            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(false),
                            Err(mpsc::RecvTimeoutError::Timeout) => check()?,
                        }
                    }
                },
                |p, rom| {
                    if tx.send(Notice::Admit(Box::new(p), rom)).is_ok()
                        && rx.recv().unwrap_or(false)
                    {
                        Ok(())
                    } else {
                        Err(Failure::input("peer_admission", "rom"))
                    }
                },
            )?;
            Ok(wire)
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
        let task = self.lobby.task.as_mut()?;
        let update = match task.inbox.try_recv() {
            Err(TryRecvError::Empty) => return Some(false),
            Err(TryRecvError::Disconnected) => {
                self.end_offer(RETRY);
                return Some(false);
            }
            Ok(update) => update,
        };
        self.lobby.redraw = true;
        match update {
            Notice::Joined(count) => self.lobby.page = Page::Sharing(count),
            Notice::Review(preview) => self.lobby.page = Page::Review(preview),
            Notice::Admit(preview, rom) => {
                match preview.admit(self.budgets, &rom).and_then(|installation| {
                    direct::prepare(
                        installation,
                        None,
                        None,
                        preview.digest,
                        Some((&preview.owners, preview.owner)),
                    )
                }) {
                    Ok(round) => {
                        self.pending = Some((round, None));
                        let _ = task.reply.send(true);
                    }
                    Err(e) => self.end_offer(message(&e)),
                }
            }
            Notice::Done(Err(e)) => self.end_offer(message(&e)),
            Notice::Done(Ok(wire)) => {
                self.waiting = false;
                self.lobby.task = None;
                self.lobby.page = Page::Closed;
                self.connection = Some(*wire);
                return Some(true);
            }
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
fn cancelled_worker_holds_the_candidate_until_it_exits() {
    use crate::MAX_PACKAGED_BYTES as MAX;
    use std::{sync::Arc, time::Duration};

    let storage = Packages::default();
    let last = storage.allocate(MAX).unwrap();
    let candidate = Arc::new(storage.allocate(MAX).unwrap());
    let worker = candidate.clone();
    let (release, wait) = mpsc::channel();
    let (done, drained) = mpsc::channel();
    let task = Task::start(move |_, _, _| {
        let _ = wait.recv();
        drop(worker);
        let _ = done.send(());
        Err(Failure::input("invite_declined", "peer"))
    })
    .unwrap();
    drop(task);
    drop(candidate);
    assert_eq!(storage.usage().live, 2 * MAX);
    assert!(storage.allocate(1).is_none());
    release.send(()).unwrap();
    drained.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(storage.usage().live, MAX);
    drop(storage.allocate(MAX).unwrap());
    drop(last);
    assert_eq!(storage.usage().live, 0);
    assert_eq!(storage.usage().peak, 2 * MAX);
}

// Use the actual launcher actions and sockets, substituting an in-memory
// handoff only for the user's shared system clipboard.
#[test]
fn invite_again_after_decline_and_file_replacement() {
    use crate::Budgets;
    use ax_core::cartridge::export::build;
    use std::{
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
    fn poll(host: &mut Launcher<'_>, guest: &mut Launcher<'_>, review: bool) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(15) {
            host.poll();
            guest.poll();
            if matches!(guest.lobby.page, Page::Review(_)) && review {
                return;
            }
            if !host.waiting && !guest.waiting && !review {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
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
    let mut code = None;
    let mut first = None;
    let mut kept = 0;
    let mut host_peak = 0;
    let mut guest_peak = 0;
    for (name, again, yes) in [
        ("pickup", false, true),
        ("pulse", false, false),
        ("pulse", true, true),
        ("pulse", false, true),
    ] {
        let root = Path::new("examples").join(name);
        let build = build(&root).unwrap();
        std::fs::write(&path, build.bytes()).unwrap();
        if first.is_none() {
            host.select(path.clone()).unwrap();
        } else {
            assert_eq!(host.recent.len(), 1);
            click(&mut host, 32., 72.); // Reopen the host's replaced export.
            assert_eq!(host.selected.as_ref().unwrap().path, path);
        }
        if first.is_none() {
            click(&mut host, 32., 138.); // Host player 2.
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
            click(&mut host, 32., 138.); // A declined swap must not stick.
        }
        click(&mut host, 300., 88.); // Play with friends
        click(&mut host, 300., 117.); // Same network
        assert!(matches!(host.lobby.page, Page::Host));
        while host.lobby.addresses[0] != IpAddr::V4(Ipv4Addr::LOCALHOST) {
            click(&mut host, 32., 58.);
        }
        click(&mut host, 32., if again { 148. } else { 126. });
        assert!(host.waiting, "{}", host.message);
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
        click(&mut guest, 32., 94.);
        poll(&mut host, &mut guest, true);
        let Page::Review(p) = &guest.lobby.page else {
            unreachable!()
        };
        assert!(guest.pending.is_none() && guest.connection.is_none());
        assert_eq!(p.owner, 1);
        assert_eq!(p.owners, if yes { [1, 0] } else { [0, 1] });
        assert_eq!(p.bytes, offered);
        if name == "pickup" || again {
            assert_eq!(p.context.seed, 42);
            assert_eq!(p.context.params["spawn_distance"], 20);
        }
        assert_eq!(guest.lobby.storage.usage().live, 0);
        assert_eq!(guest.lobby.storage.usage().peak, guest_peak);
        assert_eq!(p.digest, if again { first.unwrap() } else { host.digest });
        assert!(!guest.paint(&guest_budget).unwrap().0.is_empty());
        let digest = p.digest;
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
        click(&mut guest, 32., if yes { 208. } else { 186. });
        poll(&mut host, &mut guest, false);
        for m in [&mut host, &mut guest] {
            assert_eq!(m.connection.is_some(), yes, "{}", m.message);
            assert_eq!(m.pending.is_some(), yes);
            if yes {
                m.cancel("");
            } else {
                click(m, 32., 208.);
            }
        }
        if yes {
            assert_eq!(host.lobby.storage.usage().live, live);
            host.played(true);
            kept = offered;
            guest_peak = guest_peak.max(offered);
        } else {
            assert_eq!(host.lobby.last.as_ref().unwrap().digest, first.unwrap());
        }
        assert_eq!(guest.lobby.storage.usage().live, 0);
        assert_eq!(guest.lobby.storage.usage().peak, guest_peak);
        assert_eq!(host.lobby.storage.usage().live, kept);
        host.back("");
        guest.back("");
    }
    assert_ne!(host.lobby.last.as_ref().unwrap().digest, first.unwrap());
    click(&mut host, 310., 203.);
    click(&mut host, 32., 190.);
    assert!(host.lobby.host.is_none() && host.lobby.last.is_none());
    assert_eq!(host.lobby.storage.usage().live, 0);
    assert!(guest.recent.is_empty());
    assert_eq!(host.recent.len(), 1);
    click(&mut host, 32., 72.);
    assert_eq!(host.owners, [0, 1]);
}

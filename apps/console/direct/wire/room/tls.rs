//! Pin the room's ephemeral TLS identity for staging and play. No public CA,
//! custom certificate verifier, project path or Game handle participates.
use super::{Failure, Result, WAIT, lan, lost, timeout};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as CODE};
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection, StreamOwned,
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
};
use std::{
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;

pub(super) type Guest = (u8, IpAddr, StreamOwned<ServerConnection, Socket>);

const LAN: &str = "ax2-";
const SINGLE_PORT: &str = "ax2s-";
pub(crate) const CODE_LIMIT: usize = 2048;
pub(crate) const LIFETIME: Duration = Duration::from_secs(15 * 60);

#[derive(Clone)]
pub(crate) struct Invite {
    pub address: SocketAddr,
    pub single_port: bool,
    token: [u8; 32],
    cert: CertificateDer<'static>,
}

fn invalid() -> Failure {
    Failure::input("invalid_invite", "peer")
}

/// Public invites use a literal unicast endpoint. No DNS, local services,
/// link-local scope IDs or v4-mapped IPv6 aliases in a pasteable code.
pub(crate) fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            // Also exclude shared carrier NAT and benchmarking addresses.
            !matches!(
                v.octets(),
                [0 | 224..=255, ..] | [100, 64..=127, ..] | [198, 18 | 19, ..]
            ) && !v.is_private()
                && !v.is_loopback()
                && !v.is_link_local()
                && !v.is_documentation()
        }
        IpAddr::V6(v) => v.octets()[0] & 0xe0 == 0x20 && v.segments()[..2] != [0x2001, 0xdb8],
    }
}

fn allowed(address: SocketAddr, single_port: bool) -> bool {
    matches!(address.ip(), IpAddr::V4(ip) if lan::private(ip))
        || single_port
            && public(address.ip())
            && !matches!(address, SocketAddr::V6(v) if v.scope_id() != 0)
}

impl Invite {
    #[cfg(all(test, windows))]
    pub(crate) fn example() -> Self {
        Self {
            address: (std::net::Ipv4Addr::LOCALHOST, 42670).into(),
            single_port: false,
            token: [1; 32],
            cert: CertificateDer::from(vec![2]),
        }
    }

    // Copy only through the explicit clipboard action or a private parent pipe.
    pub fn code(&self) -> String {
        let prefix = if self.single_port { SINGLE_PORT } else { LAN };
        let mut bytes = self.token.to_vec();
        bytes.extend(self.cert.as_ref());
        format!("{prefix}{}-{}", self.address, CODE.encode(bytes))
    }

    pub fn parse(code: &str) -> Result<Self> {
        if code.len() > CODE_LIMIT {
            return Err(invalid());
        }
        let (single_port, rest) = if let Some(rest) = code.strip_prefix(SINGLE_PORT) {
            (true, rest)
        } else {
            (false, code.strip_prefix(LAN).ok_or_else(invalid)?)
        };
        let (address, body) = rest.split_once('-').ok_or_else(invalid)?;
        let address: SocketAddr = address.parse().map_err(|_| invalid())?;
        if address.port() < 1024 || !allowed(address, single_port) {
            return Err(invalid());
        }
        let raw = CODE.decode(body).map_err(|_| invalid())?;
        let (token, cert) = raw.split_at_checked(32).ok_or_else(invalid)?;
        if cert.is_empty() {
            return Err(invalid());
        }
        Ok(Self {
            address,
            single_port,
            token: token.try_into().unwrap(),
            cert: CertificateDer::from(cert.to_vec()),
        })
    }

    pub(super) fn join(&self, stop: &Stop) -> Result<StreamOwned<ClientConnection, Socket>> {
        let mut roots = RootCertStore::empty();
        roots.add(self.cert.clone()).map_err(|_| invalid())?;
        let config = ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|_| invalid())?
        .with_root_certificates(roots)
        .with_no_client_auth();
        let client = ClientConnection::new(Arc::new(config), self.address.ip().into())
            .map_err(|_| invalid())?;
        #[cfg(test)]
        crate::compile_tests::device_boundary();
        let tcp = TcpStream::connect_timeout(&self.address, WAIT)
            .map_err(|e| lan::io_error(e).phase("connect"))?;
        let mut link = StreamOwned::new(client, Socket::new(tcp, stop)?);
        link.write_all(&self.token)
            .and_then(|_| link.flush())
            .map_err(lan::io_error)?;
        Ok(link)
    }
}

#[derive(Clone)]
pub(crate) struct Host {
    pub invite: Invite,
    pub bound: SocketAddr,
    config: Arc<ServerConfig>,
    until: Instant,
}

impl Host {
    pub fn open(ip: Ipv4Addr) -> Result<(Self, TcpListener)> {
        if !lan::private(ip) {
            return Err(invalid());
        }
        Self::listen(SocketAddr::new(ip.into(), 0), None)
    }

    // Only this explicit host action may open a non-LAN room. A router may
    // forward the advertised IPv4 port to this machine on the same port.
    pub fn single_port(ip: IpAddr, address: SocketAddr) -> Result<(Self, TcpListener)> {
        if matches!(address.port(), 1..1024)
            || !allowed(address, true)
            || !(ip == address.ip()
                || matches!(ip, IpAddr::V4(v) if v.is_private())
                    && address.is_ipv4()
                    && !address.ip().is_loopback())
        {
            return Err(invalid());
        }
        Self::listen(SocketAddr::new(ip, address.port()), Some(address))
    }

    fn listen(bind: SocketAddr, advertise: Option<SocketAddr>) -> Result<(Self, TcpListener)> {
        #[cfg(test)]
        crate::compile_tests::device_boundary();
        let listener = TcpListener::bind(bind).map_err(lost)?;
        let bound = listener.local_addr().map_err(lost)?;
        let address = SocketAddr::new(advertise.unwrap_or(bound).ip(), bound.port());
        let io = || Failure::host("invite_failed", "peer");
        let identity =
            rcgen::generate_simple_self_signed(vec![address.ip().to_string()]).map_err(|_| io())?;
        let cert = identity.cert.der().clone();
        let key = PrivatePkcs8KeyDer::from(identity.signing_key.serialize_der());
        let config = ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|_| io())?
        .with_no_client_auth()
        .with_single_cert(vec![cert.clone()], key.into())
        .map_err(|_| io())?;
        let mut token = [0; 32];
        getrandom::getrandom(&mut token).map_err(|_| io())?;
        let invite = Invite {
            address,
            single_port: advertise.is_some(),
            token,
            cert,
        };
        Ok((
            Self {
                invite,
                bound,
                config: Arc::new(config),
                until: Instant::now() + LIFETIME,
            },
            listener,
        ))
    }

    pub fn expired(&self) -> bool {
        Instant::now() >= self.until
    }

    // Nothing listens during play or between offers.
    #[cfg(any(test, windows))]
    pub fn reopen(&self) -> Result<TcpListener> {
        if self.expired() {
            return Err(timeout());
        }
        TcpListener::bind(self.bound).map_err(lost)
    }

    pub(super) fn accept(
        &self,
        listener: &TcpListener,
        stop: &Stop,
        present: impl Fn() -> Result<()>,
    ) -> Result<(IpAddr, StreamOwned<ServerConnection, Socket>)> {
        listener.set_nonblocking(true).map_err(lost)?;
        loop {
            if self.expired() || stop.cancelled() {
                return Err(timeout());
            }
            let (tcp, addr) = match listener.accept() {
                Ok(pair) => pair,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    present()?;
                    lan::wait([listener], lan::READ, 50).map_err(lan::io_error)?;
                    continue;
                }
                Err(e) => return Err(lost(e)),
            };
            let ip = addr.ip();
            if !public(self.invite.address.ip())
                && (!matches!(ip, IpAddr::V4(v) if lan::private(v))
                    || ip.is_loopback() != self.bound.ip().is_loopback())
            {
                continue;
            }
            let server = ServerConnection::new(self.config.clone()).map_err(|_| invalid())?;
            let mut link = StreamOwned::new(server, Socket::new(tcp, stop)?);
            link.sock.until = link.sock.until.min(self.until);
            let mut token = [0; 32];
            if link.read_exact(&mut token).is_ok() && bool::from(token.ct_eq(&self.invite.token)) {
                return Ok((ip, link));
            }
        }
    }
}

// Poll cancellation and one absolute deadline even when bytes arrive slowly.
#[derive(Clone, Default)]
pub(crate) struct Stop(Arc<AtomicBool>);

impl Stop {
    #[cfg(any(test, windows))]
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub(crate) fn cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

pub(super) struct Socket {
    pub(super) tcp: TcpStream,
    stop: Stop,
    until: Instant,
}
impl Socket {
    fn new(tcp: TcpStream, stop: &Stop) -> Result<Self> {
        // A timed-out blocking send can leave a Winsock stream indeterminate.
        // Only retry WouldBlock, before the OS has accepted any more bytes.
        tcp.set_nonblocking(true).map_err(lost)?;
        tcp.set_nodelay(true).map_err(lost)?;
        Ok(Self {
            tcp,
            stop: stop.clone(),
            until: Instant::now() + WAIT,
        })
    }
    pub fn local(&self) -> Result<Ipv4Addr> {
        let SocketAddr::V4(addr) = self.tcp.local_addr().map_err(lost)? else {
            return Err(invalid());
        };
        Ok(*addr.ip())
    }
    // Between protocol messages we can lose a different guest from the
    // one we're waiting on. Probe without consuming any TLS records.
    pub fn ready(&self) -> Result<bool> {
        if self.stop.cancelled() || Instant::now() >= self.until {
            return Err(timeout());
        }
        lan::pending(&self.tcp)
    }

    pub fn wait(&mut self) {
        self.until = Instant::now() + LIFETIME;
    }
    fn attempt(
        &mut self,
        events: i16,
        mut f: impl FnMut(&mut TcpStream) -> io::Result<usize>,
    ) -> io::Result<usize> {
        while !self.stop.cancelled() && Instant::now() < self.until {
            match f(&mut self.tcp) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    lan::wait([&self.tcp], events, 2)?;
                }
                result => return result,
            }
        }
        Err(io::ErrorKind::TimedOut.into())
    }
}
impl Read for Socket {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.attempt(lan::READ, |s| s.read(buf))
    }
}
impl Write for Socket {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.attempt(lan::WRITE, |s| s.write(buf))
    }
    fn flush(&mut self) -> io::Result<()> {
        self.tcp.flush()
    }
}

#[test]
fn public_endpoints_need_an_explicit_host_choice() {
    // Classify literals only. Nothing here should open a public listener.
    let v4 = "23.45.67.89:42670".parse().unwrap();
    let v6 = "[2600::1]:42670".parse().unwrap();
    for address in [v4, v6] {
        assert!(allowed(address, true));
        assert!(!allowed(address, false));
    }
    for ip in [
        "0.0.0.0",
        "127.0.0.1",
        "10.0.0.1",
        "100.64.1.2",
        "169.254.1.2",
        "192.0.2.1",
        "224.0.0.1",
        "::",
        "::1",
        "fe80::1",
        "fc00::1",
        "::ffff:127.0.0.1",
    ] {
        assert!(!public(ip.parse().unwrap()));
    }
}

#[test]
fn expired_stopped_and_unreachable_invites() {
    let (mut host, listener) = Host::open(Ipv4Addr::LOCALHOST).unwrap();
    let stop = Stop::default();
    stop.cancel();
    assert!(host.accept(&listener, &stop, || Ok(())).is_err());
    host.until = Instant::now();
    assert!(host.accept(&listener, &Stop::default(), || Ok(())).is_err());
    drop(listener);
    assert!(host.reopen().is_err());
    assert!(host.invite.join(&Stop::default()).is_err());
    let mut outside = host.invite;
    outside.address.set_ip(Ipv4Addr::UNSPECIFIED.into());
    assert!(Invite::parse(&outside.code()).is_err());
    assert!(Invite::parse("ax2-").is_err());
}

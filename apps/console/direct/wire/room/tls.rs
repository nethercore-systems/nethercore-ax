//! Invitation-private TLS is only for staging and pairing. No public CA,
//! custom certificate verifier, project path or Game handle participates.
use super::{Failure, Result, WAIT, lan, lost, timeout};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as CODE};
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection, StreamOwned,
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
};
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;

pub(super) type Guest = (u8, Ipv4Addr, StreamOwned<ServerConnection, Socket>);

const PREFIX: &str = "ax1-";
pub(crate) const CODE_LIMIT: usize = 2048;
const LIFETIME: Duration = Duration::from_secs(15 * 60);
const SLICE: Duration = Duration::from_millis(200);

#[derive(Clone)]
pub(crate) struct Invite {
    pub address: SocketAddrV4,
    token: [u8; 32],
    cert: CertificateDer<'static>,
}

fn invalid() -> Failure {
    Failure::input("invalid_invite", "peer")
}

impl Invite {
    // Copy only through the explicit clipboard action or a private parent pipe.
    pub fn code(&self) -> String {
        let mut bytes = self.address.ip().octets().to_vec();
        bytes.extend(self.address.port().to_be_bytes());
        bytes.extend(self.token);
        bytes.extend(self.cert.as_ref());
        format!("{PREFIX}{}", CODE.encode(bytes))
    }

    pub fn parse(code: &str) -> Result<Self> {
        if code.len() > CODE_LIMIT {
            return Err(invalid());
        }
        let raw = CODE
            .decode(code.strip_prefix(PREFIX).ok_or_else(invalid)?)
            .map_err(|_| invalid())?;
        let (header, cert) = raw.split_at_checked(38).ok_or_else(invalid)?;
        let ip = Ipv4Addr::new(header[0], header[1], header[2], header[3]);
        let port = u16::from_be_bytes([header[4], header[5]]);
        if !lan::private(ip) || port < 1024 || cert.is_empty() {
            return Err(invalid());
        }
        Ok(Self {
            address: SocketAddrV4::new(ip, port),
            token: header[6..].try_into().unwrap(),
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
        let client = ClientConnection::new(Arc::new(config), (*self.address.ip()).into())
            .map_err(|_| invalid())?;
        #[cfg(test)]
        crate::compile_tests::device_boundary();
        let tcp = TcpStream::connect_timeout(&self.address.into(), WAIT).map_err(lan::io_error)?;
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
    config: Arc<ServerConfig>,
    until: Instant,
}

impl Host {
    pub fn open(ip: Ipv4Addr) -> Result<(Self, TcpListener)> {
        if !lan::private(ip) {
            return Err(invalid());
        }
        #[cfg(test)]
        crate::compile_tests::device_boundary();
        let listener = TcpListener::bind((ip, 0)).map_err(lost)?;
        let address = SocketAddrV4::new(ip, listener.local_addr().map_err(lost)?.port());
        let io = || Failure::host("invite_failed", "peer");
        let identity =
            rcgen::generate_simple_self_signed(vec![ip.to_string()]).map_err(|_| io())?;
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
            token,
            cert,
        };
        Ok((
            Self {
                invite,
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
        TcpListener::bind(self.invite.address).map_err(lost)
    }

    pub(super) fn accept(
        &self,
        listener: &TcpListener,
        stop: &Stop,
        present: impl Fn() -> Result<()>,
    ) -> Result<(Ipv4Addr, StreamOwned<ServerConnection, Socket>)> {
        listener.set_nonblocking(true).map_err(lost)?;
        loop {
            if self.expired() || stop.cancelled() {
                return Err(timeout());
            }
            let (tcp, addr) = match listener.accept() {
                Ok(pair) => pair,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    present()?;
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                }
                Err(e) => return Err(lost(e)),
            };
            let SocketAddr::V4(addr) = addr else { continue };
            let ip = *addr.ip();
            if !lan::private(ip) || ip.is_loopback() != self.invite.address.ip().is_loopback() {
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
    fn cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

pub(super) struct Socket {
    tcp: TcpStream,
    stop: Stop,
    until: Instant,
}
impl Socket {
    fn new(tcp: TcpStream, stop: &Stop) -> Result<Self> {
        tcp.set_nonblocking(false).map_err(lost)?;
        tcp.set_nodelay(true).map_err(lost)?;
        tcp.set_read_timeout(Some(SLICE)).map_err(lost)?;
        tcp.set_write_timeout(Some(SLICE)).map_err(lost)?;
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
        self.tcp.set_nonblocking(true).map_err(lost)?;
        let pending = self.tcp.peek(&mut [0]);
        self.tcp.set_nonblocking(false).map_err(lost)?;
        match pending {
            Ok(0) => Err(Failure::host("peer_disconnected", "peer")),
            Ok(_) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(false),
            Err(e) => Err(lan::io_error(e)),
        }
    }

    pub fn wait(&mut self) {
        self.until = Instant::now() + LIFETIME;
    }
    fn attempt(
        &mut self,
        mut f: impl FnMut(&mut TcpStream) -> io::Result<usize>,
    ) -> io::Result<usize> {
        while !self.stop.cancelled() && Instant::now() < self.until {
            match f(&mut self.tcp) {
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    continue;
                }
                result => return result,
            }
        }
        Err(io::ErrorKind::TimedOut.into())
    }
}
impl Read for Socket {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.attempt(|s| s.read(buf))
    }
}
impl Write for Socket {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.attempt(|s| s.write(buf))
    }
    fn flush(&mut self) -> io::Result<()> {
        self.tcp.flush()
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
    outside.address.set_ip(Ipv4Addr::UNSPECIFIED);
    assert!(Invite::parse(&outside.code()).is_err());
    assert!(Invite::parse("ax1-").is_err());
}

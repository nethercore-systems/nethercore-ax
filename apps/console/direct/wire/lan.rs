//! One private TCP stream per provisioned pair. TCP owns ordering and retries.
//! Gameplay listeners close before setup agreement. Tickets arrive separately
//! through private parent pipes or the authenticated invitation channel.
use super::{Failure, Instant, Result, Socket, WAIT, Wire, io, lost, thread, tickets, timeout};
use crate::usage;
use std::{
    net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream},
    path::Path,
    time::Duration,
};

pub(super) fn io_error(e: io::Error) -> Failure {
    use io::ErrorKind::*;
    match e.kind() {
        ConnectionAborted | ConnectionReset | BrokenPipe | NotConnected => {
            Failure::host("peer_disconnected", "peer")
        }
        TimedOut => timeout(),
        _ => lost(e),
    }
}

// Inspect a nonblocking stream without consuming an invitation or input record.
pub(super) fn pending(tcp: &TcpStream) -> Result<bool> {
    match tcp.peek(&mut [0]) {
        Ok(0) => Err(Failure::host("peer_disconnected", "peer")),
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(false),
        Err(e) => Err(io_error(e)),
    }
}

pub(super) fn private(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip == Ipv4Addr::LOCALHOST
}

pub(super) enum Route {
    Host(TcpListener, Ipv4Addr),
    Join(Ipv4Addr),
}

// In remote owner order, join the lower IDs and listen for the higher ones.
// Validate the whole list before opening any sockets.
fn routes(count: usize, host: Option<&str>, join: Option<&str>) -> Result<(Vec<Route>, usize)> {
    let invalid = || {
        usage(
            "Supply one private IPv4 address per other Console in owner order. Use --lan-join HOST_IP,... then --lan-host LOCAL_IP:PORT,GUEST_IP,... as needed.",
        )
    };
    let (local, guests) = match host {
        Some(value) => {
            let (addr, guests) = value.split_once(',').ok_or_else(invalid)?;
            (
                Some(addr.parse::<SocketAddrV4>().map_err(|_| invalid())?),
                Some(guests),
            )
        }
        None => (None, None),
    };
    let hosts = join.into_iter().flat_map(|s| s.split(','));
    let joins = hosts.clone().count();
    let addresses = hosts.chain(guests.into_iter().flat_map(|s| s.split(',')));
    if addresses.clone().count() != count {
        return Err(invalid());
    }
    let peers = addresses
        .map(|s| s.parse::<Ipv4Addr>().map_err(|_| invalid()))
        .collect::<Result<Vec<_>>>()?;
    Ok((bind(local, joins, &peers)?, joins))
}

fn bind(local: Option<SocketAddrV4>, joins: usize, peers: &[Ipv4Addr]) -> Result<Vec<Route>> {
    let invalid = || usage("Only private IPv4 addresses on the same network type are allowed.");
    let first = peers.first().ok_or_else(invalid)?;
    if peers
        .iter()
        .chain(local.iter().map(|addr| addr.ip()))
        .any(|ip| !private(*ip) || ip.is_loopback() != first.is_loopback())
    {
        return Err(invalid());
    }

    let mut routes = Vec::with_capacity(peers.len());
    routes.extend(peers[..joins].iter().copied().map(Route::Join));
    if let Some(mut addr) = local {
        #[cfg(test)]
        crate::compile_tests::device_boundary();
        for &ip in &peers[joins..] {
            routes.push(Route::Host(TcpListener::bind(addr).map_err(lost)?, ip));
            addr.set_port(0);
        }
    }
    Ok(routes)
}

// The invitation supplies the same ordered peers as the provisioned CLI.
pub(super) fn group(ips: &[Ipv4Addr], owner: usize) -> Result<Vec<Route>> {
    let mut peers = ips.to_vec();
    let here = peers.remove(owner);
    let addr = (owner < peers.len()).then(|| SocketAddrV4::new(here, 0));
    bind(addr, owner, &peers)
}

pub(super) fn ports(routes: &[Route]) -> Result<Vec<u8>> {
    let mut ports = Vec::with_capacity(2 * routes.len());
    for route in routes {
        let port = match route {
            Route::Host(s, _) => s.local_addr().map_err(lost)?.port(),
            Route::Join(_) => 0,
        };
        ports.extend(port.to_le_bytes());
    }
    Ok(ports)
}

pub(super) fn open(
    dir: &Path,
    count: usize,
    host: Option<&str>,
    join: Option<&str>,
) -> Result<Wire> {
    let started = Instant::now();
    let (routes, joins) = routes(count, host, join)?;
    let tickets = tickets(dir, &ports(&routes)?)?;
    // In the original two-Console form either owner can listen.
    if count > 1 && usize::from(tickets[0][0]) != joins {
        return Err(Failure::input("invalid_ticket", "peer"));
    }
    connect(routes, tickets, started)
}

pub(super) fn connect(
    routes: Vec<Route>,
    tickets: Vec<[u8; 44]>,
    started: Instant,
) -> Result<Wire> {
    let mut routes = routes.into_iter();
    let deadline = Instant::now() + WAIT;
    Wire::connect(tickets, started, |target| {
        // All listeners are bound before any tickets. Pair in ascending owner
        // order with a single connection deadline for the entire group.
        routes.next().unwrap().connect(target, deadline)
    })
}

impl Route {
    fn connect(self, target: u16, deadline: Instant) -> Result<Socket> {
        let stream = match self {
            Self::Host(listener, guest) => {
                if target != listener.local_addr().map_err(lost)?.port() {
                    return Err(Failure::input("invalid_ticket", "peer"));
                }
                listener.set_nonblocking(true).map_err(lost)?;
                loop {
                    if Instant::now() >= deadline {
                        return Err(timeout());
                    }
                    match listener.accept() {
                        Ok((stream, addr)) if addr.ip() == guest => break stream,
                        Ok(_) => return Err(Failure::input("unexpected_guest", "peer")),
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(1))
                        }
                        Err(e) => return Err(lost(e)),
                    }
                }
            }
            Self::Join(host) => {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(timeout());
                }
                TcpStream::connect_timeout(&(host, target).into(), left).map_err(io_error)?
            }
        };
        stream.set_nonblocking(false).map_err(lost)?;
        stream.set_nodelay(true).map_err(lost)?;
        Ok(Socket::Lan(stream))
    }
}

#[test]
fn only_explicit_private_endpoints() {
    for addr in ["0.0.0.0", "192.0.2.42", "224.0.0.1", "localhost", "::1"] {
        assert!(routes(1, None, Some(addr)).is_err());
        assert!(routes(1, Some(&format!("{addr}:0,10.0.0.1")), None).is_err());
        assert!(routes(1, Some(&format!("10.0.0.1:0,{addr}")), None).is_err());
        assert!(routes(2, None, Some(&format!("10.0.0.1,{addr}"))).is_err());
    }
    assert!(routes(1, Some("127.0.0.1:0,10.0.0.1"), None).is_err());
    assert!(routes(2, Some("10.0.0.1:0,10.0.0.2"), Some("127.0.0.1")).is_err());
    assert!(routes(2, None, Some("10.0.0.1")).is_err());
    assert!(routes(1, None, Some("10.0.0.1,10.0.0.2")).is_err());
    assert!(routes(2, None, Some("172.16.0.1,192.168.1.3")).is_ok());
}

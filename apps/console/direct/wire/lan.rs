//! One private stream for two provisioned Consoles. TCP owns ordering and retries.
//! The listener is gone before the first offer. Neither side transmits a ticket.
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

fn private(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip == Ipv4Addr::LOCALHOST
}

pub(super) enum Route {
    Host(TcpListener, Ipv4Addr),
    Join(Ipv4Addr),
}

impl Route {
    pub(super) fn host(value: &str) -> Result<Self> {
        let invalid =
            || usage("Use --lan-host LOCAL_IP:PORT,GUEST_IP with private IPv4 addresses.");
        let (address, guest) = value.split_once(',').ok_or_else(invalid)?;
        let local: SocketAddrV4 = address.parse().map_err(|_| invalid())?;
        let guest: Ipv4Addr = guest.parse().map_err(|_| invalid())?;
        if !private(*local.ip())
            || !private(guest)
            || local.ip().is_loopback() != guest.is_loopback()
        {
            return Err(invalid());
        }
        #[cfg(test)]
        crate::compile_tests::device_boundary();
        Ok(Self::Host(TcpListener::bind(local).map_err(lost)?, guest))
    }

    pub(super) fn join(value: &str) -> Result<Self> {
        value
            .parse()
            .ok()
            .filter(|&ip| private(ip))
            .map(Self::Join)
            .ok_or_else(|| usage("Use --lan-join HOST_IP with a private IPv4 address."))
    }

    pub(super) fn open(self, dir: &Path) -> Result<Wire> {
        let started = Instant::now();
        let port = match &self {
            Self::Host(s, _) => s.local_addr().map_err(lost)?.port(),
            Self::Join(_) => 0,
        };
        Wire::connect(tickets(dir, &port.to_le_bytes())?, started, |target| {
            let stream = match &self {
                Self::Host(listener, guest) => {
                    if target != port {
                        return Err(Failure::input("invalid_ticket", "peer"));
                    }
                    listener.set_nonblocking(true).map_err(lost)?;
                    let wait = Instant::now();
                    loop {
                        if wait.elapsed() >= WAIT {
                            return Err(timeout());
                        }
                        match listener.accept() {
                            Ok((stream, addr)) if addr.ip() == *guest => break stream,
                            Ok(_) => return Err(Failure::input("unexpected_guest", "peer")),
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                                thread::sleep(Duration::from_millis(1))
                            }
                            Err(e) => return Err(lost(e)),
                        }
                    }
                }
                Self::Join(host) => {
                    TcpStream::connect_timeout(&(*host, target).into(), WAIT).map_err(io_error)?
                }
            };
            stream.set_nonblocking(false).map_err(lost)?;
            stream.set_nodelay(true).map_err(lost)?;
            Ok(Socket::Lan(stream))
        })
    }
}

#[test]
fn only_explicit_private_endpoints() {
    for addr in ["0.0.0.0", "192.0.2.42", "224.0.0.1", "localhost", "::1"] {
        assert!(Route::join(addr).is_err());
        assert!(Route::host(&format!("{addr}:0,10.0.0.1")).is_err());
        assert!(Route::host(&format!("10.0.0.1:0,{addr}")).is_err());
    }
    assert!(Route::host("127.0.0.1:0,10.0.0.1").is_err());
    assert!(Route::join("172.16.0.1").is_ok());
}

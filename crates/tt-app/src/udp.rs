//! The UDP command server (`udp` in `src/electron.js`), transport only.
//! The command logic (`handleClientMessage`, including the key check) stays
//! in tt-host and is passed in as a [`UdpHandler`].
//!
//! Framing: one datagram is one message; the reply is one datagram sent
//! back to the sender's address and port. Every message gets a reply: the
//! handler's text, as is (JavaScript sent `` `${response}` ``, so an
//! `undefined` response went out as `"undefined"`). Messages are handled
//! independently, so replies go out in the order the handlers finish.
//!
//! The server binds to 127.0.0.1 (JavaScript's `localhost` on a `udp4`
//! socket) unless `udpRemote` is on, then to every address. It tries the
//! base port, then base + 13137, then base + 1603, keeping those that are
//! whole numbers from 1 to 65535.
//!
//! Message contents are never logged here: they carry the UDP key (plan
//! 9, item 17).
//!
//! Must be used inside a `tokio::task::LocalSet`.

use futures::future::LocalBoxFuture;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::rc::Rc;
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::task::{JoinHandle, spawn_local};

/// The default for the `udpPortStart` setting.
pub const DEFAULT_PORT: u16 = 14715;
/// The largest datagram we read.
const MAX_DATAGRAM: usize = 64 * 1024;

/// `handleClientMessage(message, remote)` for UDP: the message text and
/// the sender in, the reply text out.
pub type UdpHandler = Rc<dyn Fn(String, SocketAddr) -> LocalBoxFuture<'static, String>>;

/// The ports `udp.start(port)` tries, in order: `Number(port)`, then
/// +13137, then +1603, keeping whole numbers from 1 to 65535.
pub fn candidate_ports(base: f64) -> Vec<u16> {
    [base, base + 13137.0, base + 1603.0]
        .into_iter()
        .filter(|p| p.fract() == 0.0 && *p > 0.0 && *p <= 65535.0)
        .map(|p| p as u16)
        .collect()
}

/// A running UDP server.
pub struct UdpServer {
    local_addr: SocketAddr,
    task: JoinHandle<()>,
}

impl UdpServer {
    /// `udp.start(port)`: bind the first free candidate port and serve.
    /// `port` is the number JavaScript would get from `Number(port)`.
    /// `remote` is the `udpRemote` setting. The caller saves
    /// [`UdpServer::port`] as `udpPortActive`.
    pub fn start(port: f64, remote: bool, handler: UdpHandler) -> io::Result<Self> {
        log::info!("[UDP] Starting local UDP Server...");
        let ports = candidate_ports(port);
        if ports.is_empty() {
            log::info!("[UDP] No valid ports were available.");
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "No valid ports were available",
            ));
        }
        let address = if remote {
            Ipv4Addr::UNSPECIFIED
        } else {
            Ipv4Addr::LOCALHOST
        };
        let mut last_error = None;
        for port in ports {
            match bind(SocketAddrV4::new(address, port)) {
                Ok(socket) => {
                    let local_addr = socket.local_addr()?;
                    log::info!(
                        "[UDP] UDP server listening at {}:{}",
                        local_addr.ip(),
                        local_addr.port()
                    );
                    let task = spawn_local(serve(Rc::new(socket), handler));
                    return Ok(Self { local_addr, task });
                }
                Err(e) => {
                    log::info!("[UDP] UDP server error:\n{e}");
                    last_error = Some(e);
                }
            }
        }
        Err(last_error.unwrap_or_else(|| io::Error::other("no port")))
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// The port it listens on (`udpPortActive`).
    pub fn port(&self) -> u16 {
        self.local_addr.port()
    }

    /// `udp.stop()`.
    pub fn stop(&self) {
        if !self.task.is_finished() {
            log::info!("[UDP] Stopping local UDP Server.");
        }
        self.task.abort();
    }
}

impl Drop for UdpServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn bind(addr: SocketAddrV4) -> io::Result<UdpSocket> {
    let socket = std::net::UdpSocket::bind(addr)?;
    socket.set_nonblocking(true)?;
    UdpSocket::from_std(socket)
}

async fn serve(socket: Rc<UdpSocket>, handler: UdpHandler) {
    let mut buf = vec![0u8; MAX_DATAGRAM];
    loop {
        let (n, remote) = match socket.recv_from(&mut buf).await {
            Ok(received) => received,
            // A reply to a client that had gone already comes back as an
            // ICMP error on the next read. libuv ignores it; so do we.
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset => continue,
            Err(e) => {
                log::info!("[UDP] UDP server error:\n{e}");
                return;
            }
        };
        let message = String::from_utf8_lossy(&buf[..n]).into_owned();
        let handler = handler.clone();
        let socket = socket.clone();
        spawn_local(async move {
            let reply = handler(message, remote).await;
            let _ = socket.send_to(reply.as_bytes(), remote).await;
        });
    }
}

/// `udpSendCommand`: send `message` to 127.0.0.1:`port` and return the
/// first datagram that comes back, within `timeout`. For the second
/// instance (`--List --UDP`) and tests.
pub async fn send_command(port: u16, message: &str, timeout: Duration) -> io::Result<String> {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    socket
        .send_to(message.as_bytes(), (Ipv4Addr::LOCALHOST, port))
        .await?;
    let mut buf = vec![0u8; MAX_DATAGRAM];
    let n = tokio::time::timeout(timeout, socket.recv(&mut buf))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "No response"))??;
    Ok(String::from_utf8_lossy(&buf[..n]).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::FutureExt;

    fn run_local<F: Future>(f: F) -> F::Output {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        tokio::task::LocalSet::new().block_on(&rt, f)
    }

    fn echo() -> UdpHandler {
        Rc::new(|message: String, remote: SocketAddr| {
            async move {
                assert!(remote.ip().is_loopback());
                format!("got {message}")
            }
            .boxed_local()
        })
    }

    /// A base port whose fallbacks are all in range, unlikely to be in use.
    fn free_base() -> u16 {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let seed = std::process::id().wrapping_mul(7919);
        loop {
            let n = seed.wrapping_add(NEXT.fetch_add(101, Ordering::Relaxed));
            let base = 20000 + (n % 30000) as u16;
            let free = candidate_ports(f64::from(base))
                .iter()
                .all(|p| std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, *p)).is_ok());
            if free {
                return base;
            }
        }
    }

    #[test]
    fn lists_fallback_ports() {
        assert_eq!(candidate_ports(14715.0), [14715, 27852, 16318]);
        assert_eq!(candidate_ports(60000.0), [60000, 61603]);
        assert!(candidate_ports(f64::NAN).is_empty());
        assert!(candidate_ports(14715.5).is_empty());
        assert_eq!(candidate_ports(0.0), [13137, 1603]);
    }

    #[test]
    fn replies_to_the_sender() {
        run_local(async {
            let base = free_base();
            let server = UdpServer::start(f64::from(base), false, echo()).unwrap();
            assert_eq!(server.port(), base);
            assert_eq!(server.local_addr().ip(), Ipv4Addr::LOCALHOST);
            let reply = send_command(server.port(), r#"{"type":"list"}"#, Duration::from_secs(5))
                .await
                .unwrap();
            assert_eq!(reply, r#"got {"type":"list"}"#);
        });
    }

    #[test]
    fn falls_back_when_the_port_is_taken() {
        run_local(async {
            let base = free_base();
            let _taken = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, base)).unwrap();
            let server = UdpServer::start(f64::from(base), false, echo()).unwrap();
            // The second candidate (base + 13137), unless that was taken too
            assert_ne!(server.port(), base);
            assert!(candidate_ports(f64::from(base))[1..].contains(&server.port()));
            let reply = send_command(server.port(), "hi", Duration::from_secs(5))
                .await
                .unwrap();
            assert_eq!(reply, "got hi");
        });
    }

    #[test]
    fn keeps_serving_after_a_client_goes_away() {
        run_local(async {
            let server = UdpServer::start(f64::from(free_base()), false, echo()).unwrap();
            // A client that leaves before its reply: the reply bounces
            {
                let gone = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
                gone.send_to(b"bye", (Ipv4Addr::LOCALHOST, server.port()))
                    .unwrap();
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            let reply = send_command(server.port(), "still there", Duration::from_secs(5))
                .await
                .unwrap();
            assert_eq!(reply, "got still there");
        });
    }

    #[test]
    fn stop_closes_the_port() {
        run_local(async {
            let server = UdpServer::start(f64::from(free_base()), false, echo()).unwrap();
            let port = server.port();
            server.stop();
            tokio::task::yield_now().await;
            // The port is free again
            std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
        });
    }
}

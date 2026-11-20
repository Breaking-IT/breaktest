//! Connected UDP sockets owned by a single virtual user.
use bt_plan::duration::Dur;
use bytes::Bytes;
use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::rc::Rc;
use std::time::Duration;
use tokio::net::{UdpSocket, lookup_host};
use tokio::sync::Mutex;
use tokio::time::{Instant, timeout_at};

const MAX_V4: usize = 65_507;
const MAX_V6: usize = 65_527;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Operation {
    name: Option<String>,
    socket_id: Option<String>,
    host: Option<String>,
    port: Option<u16>,
    bind_address: Option<IpAddr>,
    bind_port: Option<u16>,
    timeout: Option<Dur>,
    wait_for_response: Option<bool>,
    #[serde(default)]
    response: ResponseBody,
    #[serde(default)]
    fail_on_timeout: bool,
    #[serde(default)]
    close_socket: bool,
    #[serde(skip)]
    pub payload: Option<Vec<u8>>,
    #[serde(skip)]
    pub matcher: Option<Vec<u8>>,
    #[serde(skip)]
    pub read_once: bool,
}

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum ResponseBody {
    #[default]
    Keep,
    Discard,
}

#[derive(Debug)]
pub(crate) struct Datagram {
    pub size: usize,
    pub body: Option<Bytes>,
}

impl Operation {
    pub fn keep_body(&self) -> bool {
        matches!(self.response, ResponseBody::Keep)
    }

    pub fn label(&self) -> &str {
        self.name.as_deref().unwrap_or(if self.payload.is_some() {
            "UDP Send"
        } else {
            "UDP Receive"
        })
    }

    pub fn optional_timeout(&self) -> bool {
        self.payload.is_none() && !self.fail_on_timeout
    }

    fn send_only(&self) -> bool {
        self.payload.is_some() && self.wait_for_response == Some(false)
    }

    fn timeout(&self) -> Duration {
        self.timeout.map_or(Duration::from_secs(60), |d| d.0)
    }
}

struct Connected {
    socket: UdpSocket,
    host: String,
    peer: SocketAddr,
    bind: SocketAddr,
}

impl Connected {
    async fn open(op: &Operation) -> io::Result<Self> {
        let (Some(host), Some(port)) = (&op.host, op.port) else {
            return Err(io::Error::other(format!(
                "UDP socket {:?} is not open; supply host and port to open it",
                op.socket_id.as_deref().unwrap_or("")
            )));
        };
        if port == 0 || host.is_empty() {
            return Err(io::Error::other(
                "UDP requires a hostname or IP and a nonzero port",
            ));
        }
        let mut last = io::Error::other("no remote address matches the UDP bind address family");
        for peer in lookup_host((host.as_str(), port)).await? {
            let ip = op.bind_address.unwrap_or_else(|| {
                if peer.is_ipv4() {
                    Ipv4Addr::UNSPECIFIED.into()
                } else {
                    Ipv6Addr::UNSPECIFIED.into()
                }
            });
            if ip.is_ipv4() != peer.is_ipv4() {
                continue;
            }
            let bind = SocketAddr::new(ip, op.bind_port.unwrap_or(0));
            let connected = async {
                let socket = UdpSocket::bind(bind).await?;
                socket.connect(peer).await?;
                #[cfg(target_os = "linux")]
                allow_fragmentation(&socket, peer)?;
                Ok(socket)
            }
            .await;
            match connected {
                Ok(socket) => {
                    return Ok(Self {
                        socket,
                        host: host.clone(),
                        peer,
                        bind,
                    });
                }
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    fn check(&self, op: &Operation) -> io::Result<()> {
        if op.host.is_some() != op.port.is_some()
            || op
                .host
                .as_ref()
                .is_some_and(|host| !host.eq_ignore_ascii_case(&self.host))
            || op.port.is_some_and(|port| port != self.peer.port())
            || op.bind_address.is_some_and(|ip| ip != self.bind.ip())
            || op.bind_port.is_some_and(|port| port != self.bind.port())
        {
            return Err(io::Error::other(
                "UDP socket ID already has different endpoint or bind settings",
            ));
        }
        Ok(())
    }

    async fn send(&self, payload: &[u8]) -> io::Result<usize> {
        let limit = if self.peer.is_ipv4() { MAX_V4 } else { MAX_V6 };
        if payload.len() > limit {
            return Err(io::Error::other(format!(
                "UDP payload exceeds {limit} bytes"
            )));
        }
        // Darwin's default per-socket send buffer can be smaller than one legal datagram.
        #[cfg(target_vendor = "apple")]
        if payload.len() > 8192 {
            let socket = socket2::SockRef::from(&self.socket);
            if socket.send_buffer_size()? < payload.len() {
                socket.set_send_buffer_size(payload.len())?;
            }
        }
        self.socket.send(payload).await
    }

    async fn receive(&self, matcher: &[u8], deadline: Instant, keep_body: bool) -> io::Result<Datagram> {
        // One scratch buffer per worker. Copy only the matching datagram, and never
        // hold the scratch borrow across an await or retain 64 KiB per waiting VU.
        thread_local! { static BUFFER: RefCell<Box<[u8]>> = RefCell::new(vec![0; MAX_V6].into_boxed_slice()); }
        let finder = memchr::memmem::Finder::new(matcher);
        loop {
            self.socket.readable().await?;
            let packet: io::Result<Option<Datagram>> = BUFFER.with(|buffer| {
                let mut buffer = buffer.borrow_mut();
                let count = self.socket.try_recv(&mut buffer)?;
                let data = &buffer[..count];
                Ok(finder.find(data).map(|_| Datagram {
                    size: count,
                    body: keep_body.then(|| Bytes::copy_from_slice(data)),
                }))
            });
            match packet {
                Ok(Some(bytes)) => return Ok(bytes),
                Ok(None) if Instant::now() >= deadline => return Err(timed_out()),
                Ok(None) => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) => return Err(error),
            }
        }
    }
}

// Linux normally uses path MTU discovery and can reject a legal oversized-for-link
// datagram with EMSGSIZE. Let IP fragment it without changing datagram boundaries.
#[cfg(target_os = "linux")]
fn allow_fragmentation(socket: &UdpSocket, peer: SocketAddr) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let (level, option) = if peer.is_ipv4() {
        (libc::IPPROTO_IP, libc::IP_MTU_DISCOVER)
    } else {
        (libc::IPPROTO_IPV6, libc::IPV6_MTU_DISCOVER)
    };
    let mode = libc::IP_PMTUDISC_DONT;
    // SAFETY: the descriptor is live and the option takes a c_int of the supplied size.
    let result = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            level,
            option,
            (&raw const mode).cast(),
            std::mem::size_of_val(&mode) as _,
        )
    };
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[derive(Default)]
struct Slot {
    // Opening, consuming replies and closing are exclusive. A send-only sampler
    // may write to an already-open socket while a receiver waits on it.
    operation: Mutex<()>,
    connected: RefCell<Option<Rc<Connected>>>,
}

#[derive(Default)]
pub(crate) struct Sockets(RefCell<HashMap<String, Rc<Slot>>>);

// Remove unused names on close, failed initialization, or cancellation. Queued
// operations keep the slot alive and can reopen it with a new configuration.
struct Lease<'a> {
    sockets: &'a Sockets,
    id: Option<&'a str>,
    slot: Rc<Slot>,
    close: bool,
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        if self.close {
            self.slot.connected.borrow_mut().take();
        }
        if let Some(id) = self.id
            && Rc::strong_count(&self.slot) == 2
            && self.slot.connected.borrow().is_none()
        {
            self.sockets.0.borrow_mut().remove(id);
        }
    }
}

#[derive(Default)]
pub(crate) struct Transfer {
    pub sent: usize,
    pub peer: Option<SocketAddr>,
}

impl Sockets {
    pub async fn exchange(
        &self,
        op: &Operation,
        transfer: &mut Transfer,
        inspect_body: bool,
    ) -> io::Result<Option<Datagram>> {
        let id = op.socket_id.as_deref();
        if id.is_some_and(|id| id.trim().is_empty()) {
            return Err(io::Error::other("UDP socketId must not be blank"));
        }
        let slot = match id {
            Some(id) => self
                .0
                .borrow_mut()
                .entry(id.to_owned())
                .or_default()
                .clone(),
            None => Rc::default(),
        };
        let mut lease = Lease {
            sockets: self,
            id,
            slot,
            close: false,
        };
        let deadline = || {
            Instant::now()
                .checked_add(op.timeout())
                .ok_or_else(|| io::Error::other("UDP timeout is too large"))
        };
        let receive_deadline = op.payload.is_none().then(deadline).transpose()?;
        let can_share =
            op.send_only() && !op.close_socket && lease.slot.connected.borrow().is_some();
        let _exclusive = if can_share {
            None
        } else {
            Some(match receive_deadline {
                Some(end) => timeout_at(end, lease.slot.operation.lock())
                    .await
                    .map_err(|_| timed_out())?,
                None => lease.slot.operation.lock().await,
            })
        };
        let existing = lease.slot.connected.borrow().clone();
        let connection = match existing {
            Some(connection) => {
                connection.check(op)?;
                connection
            }
            None => {
                let opened = Rc::new(Connected::open(op).await?);
                lease.slot.connected.replace(Some(opened.clone()));
                opened
            }
        };
        lease.close = op.close_socket;
        transfer.peer = Some(connection.peer);
        if let Some(payload) = &op.payload {
            transfer.sent = connection.send(payload).await?;
            crate::startup::byte_sent();
            if op.wait_for_response == Some(false) {
                return Ok(None);
            }
        }
        let end = match receive_deadline {
            Some(end) => end,
            None => deadline()?,
        };
        timeout_at(
            end,
            connection.receive(op.matcher.as_deref().unwrap_or_default(), end, op.keep_body() || inspect_body),
        )
        .await
        .map_err(|_| timed_out())?
        .map(Some)
    }
}

fn timed_out() -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        "no matching UDP datagram received before timeout",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn full_size_ipv4_and_ipv6_datagrams() {
        for (ip, max) in [("127.0.0.1", MAX_V4), ("::1", MAX_V6)] {
            let ip: IpAddr = ip.parse().unwrap();
            let server = match UdpSocket::bind(SocketAddr::new(ip, 0)).await {
                Ok(socket) => socket,
                Err(e) if ip.is_ipv6() && e.kind() == io::ErrorKind::AddrNotAvailable => continue,
                Err(e) => panic!("binding {ip}: {e}"),
            };
            let mut op: Operation = serde_json::from_value(serde_json::json!({
                "host": ip, "port": server.local_addr().unwrap().port(), "socketId": "full-size",
                "bindAddress": ip, "waitForResponse": false
            }))
            .unwrap();
            assert_eq!(op.timeout(), Duration::from_secs(60));
            op.payload = Some(vec![0xde; max]);
            let sockets = Sockets::default();
            let mut transfer = Transfer::default();
            sockets.exchange(&op, &mut transfer, false).await.unwrap();
            let mut buffer = vec![0; max + 1];
            let (count, peer) =
                tokio::time::timeout(Duration::from_secs(2), server.recv_from(&mut buffer))
                    .await
                    .unwrap()
                    .unwrap();
            assert_eq!(peer.ip(), ip);
            assert_eq!(transfer.sent, max);
            assert_eq!(&buffer[..count], op.payload.as_ref().unwrap());

            op.payload.as_mut().unwrap().push(0);
            assert!(
                sockets
                    .exchange(&op, &mut transfer, false)
                    .await
                    .unwrap_err()
                    .to_string()
                    .contains("exceeds")
            );
            drop(sockets);
            UdpSocket::bind(peer)
                .await
                .expect("VU released its source port");
        }
    }
}

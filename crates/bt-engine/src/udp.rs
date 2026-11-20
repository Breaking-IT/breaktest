//! Connected UDP sockets owned by a single virtual user.
use bt_plan::duration::Dur;
use bytes::Bytes;
use std::cell::{Cell, RefCell};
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
/// Named sockets one VU may hold open. Sockets live until the VU ends, so a script
/// that keeps opening new IDs fails here instead of exhausting the process's descriptors.
const MAX_OPEN: usize = 64;

#[derive(serde::Deserialize)]
#[serde(from = "Options")]
pub struct Operation {
    name: Option<String>,
    socket_id: Option<String>,
    host: Option<String>,
    port: Option<u16>,
    bind_address: Option<IpAddr>,
    bind_port: Option<u16>,
    timeout: Option<Duration>,
    wait_for_response: Option<bool>,
    response: ResponseBody,
    fail_on_timeout: bool,
    close_socket: bool,
    /// The first option whose value cannot be used. The operation then fails as a sample.
    invalid: Option<String>,
    pub payload: Option<Vec<u8>>,
    pub matcher: Option<Vec<u8>>,
    pub read_once: bool,
}

/// The options as the script wrote them. Values that often come from test data (ports,
/// addresses, durations) are checked afterwards: a bad one fails that sample under the
/// flow's error policy instead of throwing in the script.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Options {
    name: Option<String>,
    socket_id: Option<String>,
    host: Option<String>,
    port: Option<serde_json::Value>,
    bind_address: Option<serde_json::Value>,
    bind_port: Option<serde_json::Value>,
    timeout: Option<serde_json::Value>,
    wait_for_response: Option<bool>,
    #[serde(default)]
    response: ResponseBody,
    #[serde(default)]
    fail_on_timeout: bool,
    #[serde(default)]
    close_socket: bool,
}

impl From<Options> for Operation {
    fn from(o: Options) -> Self {
        let mut invalid = None;
        let mut checked = |result: Result<(), String>| {
            if let Err(message) = result {
                invalid.get_or_insert(message);
            }
        };
        let mut port = None;
        let mut bind_port = None;
        for (name, min, value, out) in [("port", 1, o.port, &mut port), ("bindPort", 0, o.bind_port, &mut bind_port)] {
            let Some(value) = value else { continue };
            *out = value.as_u64().filter(|p| (min..=65_535).contains(p)).map(|p| p as u16);
            if out.is_none() {
                checked(Err(format!("{name} must be an integer from {min} to 65535, got {value}")));
            }
        }
        let bind_address = o.bind_address.and_then(|value| {
            let ip = value.as_str().and_then(|text| text.parse().ok());
            if ip.is_none() {
                checked(Err(format!("bindAddress must be an IPv4 or IPv6 address, got {value}")));
            }
            ip
        });
        let timeout = o.timeout.and_then(|value| match serde_json::from_value::<Dur>(value) {
            Ok(duration) => Some(duration.0),
            Err(error) => {
                checked(Err(format!("timeout is invalid: {error}")));
                None
            }
        });
        Self {
            name: o.name,
            socket_id: o.socket_id,
            host: o.host,
            port,
            bind_address,
            bind_port,
            timeout,
            wait_for_response: o.wait_for_response,
            response: o.response,
            fail_on_timeout: o.fail_on_timeout,
            close_socket: o.close_socket,
            invalid,
            payload: None,
            matcher: None,
            read_once: false,
        }
    }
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
        self.timeout.unwrap_or(Duration::from_secs(60))
    }
}

struct Connected {
    socket: UdpSocket,
    host: String,
    peer: SocketAddr,
    bind: SocketAddr,
    /// The host's other addresses, tried in order while this one refuses datagrams.
    rest: Vec<SocketAddr>,
    /// A datagram has arrived from this peer.
    answered: Cell<bool>,
    /// The peer reported a datagram as undeliverable and has not answered since.
    refused: Cell<bool>,
}

/// An ICMP report that a datagram sent earlier on a connected socket was not delivered.
fn refusal(error: &io::Error) -> bool {
    use io::ErrorKind::*;
    matches!(error.kind(), ConnectionRefused | ConnectionReset | HostUnreachable | NetworkUnreachable)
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
        let peers = lookup_host((host.as_str(), port))
            .await?
            .filter(|peer| op.bind_address.is_none_or(|ip| ip.is_ipv4() == peer.is_ipv4()))
            .collect();
        Self::connect(host.clone(), op.bind_address, op.bind_port.unwrap_or(0), peers).await
    }

    /// Connect to the first address that accepts a socket. The others stay as fallbacks:
    /// connecting a UDP socket sends nothing, so only a later refusal shows that nothing
    /// listens on an address (`localhost` resolving to `::1` before an IPv4-only server).
    async fn connect(host: String, bind_address: Option<IpAddr>, bind_port: u16, peers: Vec<SocketAddr>) -> io::Result<Self> {
        let mut last = io::Error::other("no remote address matches the UDP bind address family");
        let mut peers = peers.into_iter();
        while let Some(peer) = peers.next() {
            let ip = bind_address.unwrap_or_else(|| {
                if peer.is_ipv4() {
                    Ipv4Addr::UNSPECIFIED.into()
                } else {
                    Ipv6Addr::UNSPECIFIED.into()
                }
            });
            let bind = SocketAddr::new(ip, bind_port);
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
                        host,
                        peer,
                        bind,
                        rest: peers.collect(),
                        answered: Cell::new(false),
                        refused: Cell::new(false),
                    });
                }
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    /// Whether to give up this address for the host's next one: it refused a datagram
    /// and has never answered.
    fn should_move(&self) -> bool {
        self.refused.get() && !self.answered.get() && !self.rest.is_empty()
    }

    /// Clear a delivery failure reported for an earlier datagram, so that it is not
    /// blamed on the operation that starts now.
    fn clear_stale_error(&self) {
        if let Ok(Some(error)) = self.socket.take_error()
            && refusal(&error)
        {
            self.refused.set(true);
        }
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

    /// Send the payload, if any, and wait for the response the operation asks for.
    async fn run(&self, op: &Operation, transfer: &mut Transfer, end: Instant, keep_body: bool) -> io::Result<Option<Datagram>> {
        let result = async {
            if let Some(payload) = &op.payload {
                transfer.sent = self.send(payload).await?;
                crate::startup::byte_sent();
                if op.wait_for_response == Some(false) {
                    return Ok(None);
                }
            }
            // A refusal that arrives while only receiving belongs to an earlier send:
            // a datagram can still come, so the wait keeps its deadline.
            let patient = op.payload.is_none();
            timeout_at(end, self.receive(op.matcher.as_deref().unwrap_or_default(), end, keep_body, patient))
                .await
                .map_err(|_| self.timed_out())?
                .map(Some)
        }
        .await;
        if result.as_ref().is_err_and(refusal) {
            self.refused.set(true);
        }
        result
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

    async fn receive(&self, matcher: &[u8], deadline: Instant, keep_body: bool, patient: bool) -> io::Result<Datagram> {
        // One scratch buffer per worker. Copy only the matching datagram, and never
        // hold the scratch borrow across an await or retain 64 KiB per waiting VU.
        thread_local! { static BUFFER: RefCell<Box<[u8]>> = RefCell::new(vec![0; MAX_V6].into_boxed_slice()); }
        let finder = memchr::memmem::Finder::new(matcher);
        loop {
            self.socket.readable().await?;
            let packet: io::Result<Option<Datagram>> = BUFFER.with(|buffer| {
                let mut buffer = buffer.borrow_mut();
                let count = self.socket.try_recv(&mut buffer)?;
                self.answered.set(true);
                self.refused.set(false);
                let data = &buffer[..count];
                Ok(finder.find(data).map(|_| Datagram {
                    size: count,
                    body: keep_body.then(|| Bytes::copy_from_slice(data)),
                }))
            });
            match packet {
                Ok(Some(bytes)) => return Ok(bytes),
                Ok(None) if Instant::now() >= deadline => return Err(self.timed_out()),
                Ok(None) => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) if patient && refusal(&error) => self.refused.set(true),
                Err(error) => return Err(error),
            }
        }
    }

    fn timed_out(&self) -> io::Error {
        io::Error::new(
            io::ErrorKind::TimedOut,
            if self.refused.get() {
                "no matching UDP datagram received before timeout; the peer refused an earlier datagram"
            } else {
                "no matching UDP datagram received before timeout"
            },
        )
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
        if let Some(message) = &op.invalid {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, message.clone()));
        }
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
        // One deadline for the whole operation: waiting for the socket, opening it and
        // the response. A busy socket cannot hold an operation beyond its own timeout.
        let end = Instant::now()
            .checked_add(op.timeout())
            .ok_or_else(|| io::Error::other("UDP timeout is too large"))?;
        let late = |what| io::Error::new(io::ErrorKind::TimedOut, what);
        let can_share =
            op.send_only() && !op.close_socket && lease.slot.connected.borrow().is_some();
        let _exclusive = if can_share {
            None
        } else {
            Some(
                timeout_at(end, lease.slot.operation.lock())
                    .await
                    .map_err(|_| late("UDP socket was busy with another operation until the timeout"))?,
            )
        };
        let existing = lease.slot.connected.borrow().clone();
        let mut connection = match existing {
            Some(connection) => {
                connection.check(op)?;
                connection
            }
            None => {
                if id.is_some() && self.open_count() >= MAX_OPEN {
                    return Err(io::Error::other(format!(
                        "this VU already holds {MAX_OPEN} open UDP sockets; set closeSocket: true on the last operation of each socket it no longer needs"
                    )));
                }
                let opened = timeout_at(end, Connected::open(op))
                    .await
                    .map_err(|_| late("UDP socket could not be opened before the timeout"))??;
                let opened = Rc::new(opened);
                lease.slot.connected.replace(Some(opened.clone()));
                opened
            }
        };
        lease.close = op.close_socket;
        loop {
            connection.clear_stale_error();
            // Only an exclusive operation replaces the socket other operations share.
            if !can_share && connection.should_move() {
                lease.slot.connected.take();
                let (host, bind, rest) = (connection.host.clone(), connection.bind, connection.rest.clone());
                // Release the local port before binding it again.
                drop(connection);
                let ip = (!bind.ip().is_unspecified()).then_some(bind.ip());
                connection = Rc::new(Connected::connect(host, ip, bind.port(), rest).await?);
                lease.slot.connected.replace(Some(connection.clone()));
            }
            transfer.peer = Some(connection.peer);
            match connection.run(op, transfer, end, op.keep_body() || inspect_body).await {
                // The refused payload is still at hand: send it to the next address.
                Err(error) if refusal(&error) && op.payload.is_some() && !can_share && connection.should_move() => {}
                result => return result,
            }
        }
    }

    fn open_count(&self) -> usize {
        self.0.borrow().values().filter(|slot| slot.connected.borrow().is_some()).count()
    }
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

    fn operation(options: serde_json::Value, payload: Option<&str>) -> Operation {
        let mut op: Operation = serde_json::from_value(options).unwrap();
        op.payload = payload.map(|text| text.as_bytes().to_vec());
        op
    }

    /// A loopback address nothing listens on: sending to it is refused.
    async fn closed_port() -> SocketAddr {
        UdpSocket::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap()
    }

    fn with_socket(id: &str, connected: Connected) -> Sockets {
        let sockets = Sockets::default();
        let slot = Slot::default();
        slot.connected.replace(Some(Rc::new(connected)));
        sockets.0.borrow_mut().insert(id.into(), Rc::new(slot));
        sockets
    }

    #[tokio::test]
    async fn a_refusing_address_gives_way_to_the_hosts_next_address() {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let live = server.local_addr().unwrap();
        let echo = async {
            let mut buffer = [0; 16];
            let (count, peer) = server.recv_from(&mut buffer).await.unwrap();
            server.send_to(&buffer[..count], peer).await.unwrap();
        };
        let connected = Connected::connect("host".into(), None, 0, vec![closed_port().await, live]).await.unwrap();
        let sockets = with_socket("s", connected);
        let op = operation(serde_json::json!({"socketId": "s", "timeout": "2s"}), Some("hello"));
        let mut transfer = Transfer::default();
        let (reply, ()) = tokio::join!(sockets.exchange(&op, &mut transfer, false), echo);
        assert_eq!(reply.unwrap().unwrap().body.unwrap(), "hello");
        assert_eq!(transfer.peer, Some(live));
    }

    #[tokio::test]
    async fn an_earlier_refusal_does_not_fail_a_later_receive_but_fails_its_own_send() {
        let connected = Connected::connect("host".into(), None, 0, vec![closed_port().await]).await.unwrap();
        let sockets = with_socket("s", connected);
        let mut transfer = Transfer::default();
        let send = operation(serde_json::json!({"socketId": "s", "waitForResponse": false}), Some("lost"));
        assert!(sockets.exchange(&send, &mut transfer, false).await.unwrap().is_none());
        tokio::time::sleep(Duration::from_millis(50)).await;
        // The refusal of that datagram is no failure of this wait: it runs to its deadline.
        let receive = operation(serde_json::json!({"socketId": "s", "timeout": "100ms"}), None);
        let started = Instant::now();
        let error = sockets.exchange(&receive, &mut transfer, false).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error}");
        assert!(started.elapsed() >= Duration::from_millis(100));
        // A send that waits is refused itself and fails at once.
        let ask = operation(serde_json::json!({"socketId": "s", "timeout": "5s"}), Some("ask"));
        let started = Instant::now();
        let error = sockets.exchange(&ask, &mut transfer, false).await.unwrap_err();
        assert!(refusal(&error), "{error}");
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[tokio::test]
    async fn a_busy_socket_holds_an_operation_no_longer_than_its_timeout() {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let connected = Connected::connect("host".into(), None, 0, vec![server.local_addr().unwrap()]).await.unwrap();
        let sockets = with_socket("s", connected);
        let receive = operation(serde_json::json!({"socketId": "s", "timeout": "400ms"}), None);
        let ask = operation(serde_json::json!({"socketId": "s", "timeout": "50ms"}), Some("ask"));
        let (mut first, mut second) = (Transfer::default(), Transfer::default());
        let queued = async {
            let started = Instant::now();
            let error = sockets.exchange(&ask, &mut second, false).await.unwrap_err();
            (error, started.elapsed())
        };
        let (_, (error, waited)) = tokio::join!(sockets.exchange(&receive, &mut first, false), queued);
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(error.to_string().contains("busy"), "{error}");
        assert!(waited < Duration::from_millis(300), "{waited:?}");
        assert_eq!(second.sent, 0);
    }

    #[tokio::test]
    async fn a_vu_holds_a_bounded_number_of_named_sockets() {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = server.local_addr().unwrap().port();
        let sockets = Sockets::default();
        let mut transfer = Transfer::default();
        let open = |id: usize, close: bool| {
            operation(serde_json::json!({"host": "127.0.0.1", "port": port, "socketId": id.to_string(),
                "waitForResponse": false, "closeSocket": close}), Some("x"))
        };
        for id in 0..MAX_OPEN {
            sockets.exchange(&open(id, false), &mut transfer, false).await.unwrap();
        }
        let error = sockets.exchange(&open(MAX_OPEN, false), &mut transfer, false).await.unwrap_err();
        assert!(error.to_string().contains("closeSocket"), "{error}");
        sockets.exchange(&open(0, true), &mut transfer, false).await.unwrap();
        sockets.exchange(&open(MAX_OPEN, false), &mut transfer, false).await.unwrap();
    }

    #[tokio::test]
    async fn unusable_option_values_fail_the_operation_and_name_the_value() {
        for (options, part) in [
            (serde_json::json!({"host": "127.0.0.1", "port": "NaN"}), "port must be an integer from 1 to 65535, got \"NaN\""),
            (serde_json::json!({"host": "127.0.0.1", "port": 70000}), "got 70000"),
            (serde_json::json!({"host": "127.0.0.1", "port": 9, "bindPort": 1.5}), "bindPort"),
            (serde_json::json!({"host": "127.0.0.1", "port": 9, "bindAddress": "localhost"}), "bindAddress"),
            (serde_json::json!({"host": "127.0.0.1", "port": 9, "timeout": "later"}), "timeout"),
        ] {
            let error = Sockets::default()
                .exchange(&operation(options, Some("x")), &mut Transfer::default(), false)
                .await
                .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            assert!(error.to_string().contains(part), "{error}");
        }
    }
}

//! Named and connected UDP sockets owned by a single virtual user.
mod handlers;
#[cfg(test)]
mod stress;

use crate::websocket::Pattern;
use crate::{http::DnsCache, settings::HttpSettings};
use bt_plan::{duration::Dur, model::ReportPolicy};
use bytes::Bytes;
use handlers::{Dispatch, Handlers, Listening};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::rc::Rc;
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::sync::Mutex;
use tokio::time::{Instant, timeout_at};

const MAX_V4: usize = 65_507;
const MAX_V6: usize = 65_527;
/// Named sockets one VU may hold open. Sockets live until the VU ends, so a script
/// that keeps opening new IDs fails here instead of exhausting the process's descriptors.
const MAX_OPEN: usize = 64;
/// At most 4 MiB of unread payloads per queue, even with full IPv6 datagrams.
const MAX_BUFFER_PACKETS: usize = 64;

fn buffer_limit(configured: Option<usize>, has_handlers: bool) -> usize {
    configured.unwrap_or(if has_handlers { MAX_BUFFER_PACKETS } else { 1 })
}

#[derive(serde::Deserialize)]
#[serde(from = "Options")]
pub struct Operation {
    pub report: ReportPolicy,
    handlers: Vec<Pattern>,
    generation: Option<u64>,
    name: Option<String>,
    socket_id: Option<String>,
    host: Option<String>,
    port: Option<u16>,
    pub(crate) bind_address: Option<IpAddr>,
    bind_port: Option<u16>,
    receive_buffer_size: Option<usize>,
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
    pub metadata_only: bool,
}

/// The options as the script wrote them. Values that often come from test data (ports,
/// addresses, durations) are checked afterwards: a bad one fails that sample under the
/// flow's error policy instead of throwing in the script.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Options {
    report: Option<ReportPolicy>,
    #[serde(default)]
    handlers: Vec<Pattern>,
    generation: Option<u64>,
    name: Option<String>,
    socket_id: Option<String>,
    host: Option<String>,
    port: Option<serde_json::Value>,
    bind_address: Option<serde_json::Value>,
    bind_port: Option<serde_json::Value>,
    receive_buffer_size: Option<serde_json::Value>,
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
        for (name, min, value, out) in [
            ("port", 1, o.port, &mut port),
            ("bindPort", 0, o.bind_port, &mut bind_port),
        ] {
            let Some(value) = value else { continue };
            *out = value
                .as_u64()
                .filter(|p| (min..=65_535).contains(p))
                .map(|p| p as u16);
            if out.is_none() {
                checked(Err(format!(
                    "{name} must be an integer from {min} to 65535, got {value}"
                )));
            }
        }
        let receive_buffer_size = o.receive_buffer_size.and_then(|value| {
            let size = value
                .as_u64()
                .filter(|n| (1..=MAX_BUFFER_PACKETS as u64).contains(n));
            if size.is_none() {
                checked(Err(format!(
                    "receiveBufferSize must be an integer from 1 to {MAX_BUFFER_PACKETS}, got {value}"
                )));
            } else if o.socket_id.is_none() {
                checked(Err("receiveBufferSize requires a socketId".into()));
            }
            size.map(|n| n as usize)
        });
        let bind_address = o.bind_address.and_then(|value| {
            let ip = value.as_str().and_then(|text| text.parse().ok());
            if ip.is_none() {
                checked(Err(format!(
                    "bindAddress must be an IPv4 or IPv6 address, got {value}"
                )));
            }
            ip
        });
        let timeout = o
            .timeout
            .and_then(|value| match serde_json::from_value::<Dur>(value) {
                Ok(duration) => Some(duration.0),
                Err(error) => {
                    checked(Err(format!("timeout is invalid: {error}")));
                    None
                }
            });
        Self {
            handlers: o.handlers,
            generation: o.generation,
            report: o.report.unwrap_or(ReportPolicy::Always),
            name: o.name,
            socket_id: o.socket_id,
            host: o.host,
            port,
            bind_address,
            bind_port,
            receive_buffer_size,
            timeout,
            wait_for_response: o.wait_for_response,
            response: o.response,
            fail_on_timeout: o.fail_on_timeout,
            close_socket: o.close_socket,
            invalid,
            payload: None,
            matcher: None,
            read_once: false,
            metadata_only: false,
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
    matches!(
        error.kind(),
        ConnectionRefused | ConnectionReset | HostUnreachable | NetworkUnreachable
    )
}

impl Connected {
    async fn open(
        op: &Operation,
        settings: &HttpSettings,
        dns: &DnsCache,
        slot: &Slot,
    ) -> io::Result<Self> {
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
        let target = settings
            .hosts
            .get(&host.to_ascii_lowercase())
            .unwrap_or(host);
        let bound = slot.bound.borrow().clone();
        let local = bound.as_ref().map(|s| s.local_addr()).transpose()?;
        if let Some(addr) = local
            && (op.bind_address.is_some_and(|ip| ip != addr.ip())
                || op.bind_port.is_some_and(|port| port != addr.port()))
        {
            return Err(io::Error::other(
                "UDP socket ID already has different bind settings",
            ));
        }
        let family = local.map(|addr| addr.ip()).or(op.bind_address);
        let peers: Vec<_> = dns
            .lookup(target, port, settings)
            .await?
            .into_iter()
            .filter(|peer| family.is_none_or(|ip| ip.is_ipv4() == peer.is_ipv4()))
            .collect();
        if let (Some(socket), Some(bind)) = (bound, local) {
            // Keep the reservation in the slot across DNS, errors and cancellation.
            // Never reopen an advertised socket for address fallback.
            let peer = peers.first().copied().ok_or_else(|| {
                io::Error::other("no remote address matches the UDP bind address family")
            })?;
            #[cfg(target_os = "linux")]
            allow_fragmentation(&socket, peer)?;
            socket.connect(peer).await?;
            slot.bound.take();
            return Ok(Self {
                socket: Rc::into_inner(socket).expect("exclusive UDP open"),
                host: host.clone(),
                peer,
                bind,
                rest: Vec::new(),
                answered: Cell::new(false),
                refused: Cell::new(false),
            });
        }
        Self::connect(
            host.clone(),
            op.bind_address,
            op.bind_port.unwrap_or(0),
            peers,
        )
        .await
    }

    /// Connect to the first address that accepts a socket. The others stay as fallbacks:
    /// connecting a UDP socket sends nothing, so only a later refusal shows that nothing
    /// listens on an address (`localhost` resolving to `::1` before an IPv4-only server).
    async fn connect(
        host: String,
        bind_address: Option<IpAddr>,
        bind_port: u16,
        peers: Vec<SocketAddr>,
    ) -> io::Result<Self> {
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
    fn can_replace(self: &Rc<Self>, listening: bool) -> bool {
        // The slot, this operation, and its optional reader may own the socket.
        // A shared write must release the old port before a rebind.
        self.refused.get()
            && !self.answered.get()
            && !self.rest.is_empty()
            && Rc::strong_count(self) == 2 + usize::from(listening)
    }

    /// Clear a delivery failure reported for an earlier datagram, so that it is not
    /// blamed on the operation that starts now.
    fn clear_stale_error(&self) {
        if let Ok(Some(error)) = self.socket.take_error()
            && refusal(&error)
        {
            self.refused.set(true);
        }
        // Winsock can surface a pending UDP refusal on a receive instead of SO_ERROR.
        // Peek without consuming a reply that a later sampler needs.
        #[cfg(windows)]
        if !self.rest.is_empty() && !self.answered.get() {
            let mut buffer = [std::mem::MaybeUninit::uninit(); MAX_V6];
            match socket2::SockRef::from(&self.socket).peek(&mut buffer) {
                Ok(_) => {
                    self.answered.set(true);
                    self.refused.set(false);
                }
                Err(error) if refusal(&error) => self.refused.set(true),
                Err(_) => {}
            }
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
    async fn run(
        &self,
        op: &Operation,
        transfer: &mut Transfer,
        end: Instant,
        keep_body: bool,
        dispatch: Option<&Dispatch>,
    ) -> io::Result<Option<Datagram>> {
        let result = async {
            if let Some(payload) = &op.payload {
                transfer.sent += timeout_at(end, self.send(payload))
                    .await
                    .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "UDP send timed out"))??;
                crate::startup::byte_sent();
                if op.wait_for_response == Some(false) {
                    return Ok(None);
                }
                // The local reader may have buffered more packets while the send
                // waited for writability. None can answer this request.
                if let Some(dispatch) = dispatch {
                    dispatch.discard_pending();
                }
            }
            // A refusal that arrives while only receiving belongs to an earlier send:
            // a datagram can still come, so the wait keeps its deadline.
            let patient = op.payload.is_none();
            if let Some(dispatch) = dispatch {
                let body = timeout_at(
                    end,
                    dispatch.receive(op.matcher.as_deref().unwrap_or_default(), !patient),
                )
                .await
                .map_err(|_| self.timed_out())??;
                return Ok(Some(Datagram {
                    size: body.len(),
                    body: keep_body.then_some(body),
                }));
            }
            let finder = memchr::memmem::Finder::new(op.matcher.as_deref().unwrap_or_default());
            timeout_at(
                end,
                self.receive(Some(end), patient, |data| {
                    finder.find(data).map(|_| Datagram {
                        size: data.len(),
                        body: keep_body.then(|| Bytes::copy_from_slice(data)),
                    })
                }),
            )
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

    /// Inspect each packet in the worker's scratch buffer. The consumer can
    /// skip it or reuse its own storage without allocating on every read.
    async fn receive<T>(
        &self,
        deadline: Option<Instant>,
        patient: bool,
        mut consume: impl FnMut(&[u8]) -> Option<T>,
    ) -> io::Result<T> {
        thread_local! { static BUFFER: RefCell<Box<[u8]>> = RefCell::new(vec![0; MAX_V6].into_boxed_slice()); }
        loop {
            use tokio::io::Interest;
            let ready = self
                .socket
                .ready(Interest::READABLE | Interest::ERROR)
                .await?;
            let packet: io::Result<Option<T>> = if ready.is_readable() {
                BUFFER.with(|buffer| {
                    let mut buffer = buffer.borrow_mut();
                    // A reserved socket can still have packets from other senders
                    // queued before connect. Never dispatch those as peer replies.
                    let (count, source) = self.socket.try_recv_from(&mut buffer)?;
                    if source != self.peer {
                        return Ok(None);
                    }
                    self.answered.set(true);
                    self.refused.set(false);
                    Ok(consume(&buffer[..count]))
                })
            } else {
                // Linux can signal a connected UDP refusal with EPOLLERR alone.
                // Clear cached error readiness on a spurious or already-consumed event.
                self.socket.try_io(Interest::ERROR, || {
                    Err(self
                        .socket
                        .take_error()?
                        .unwrap_or_else(|| io::ErrorKind::WouldBlock.into()))
                })
            };
            match packet {
                Ok(Some(value)) => return Ok(value),
                Ok(None) if deadline.is_some_and(|end| Instant::now() >= end) => {
                    return Err(self.timed_out());
                }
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
    bound: RefCell<Option<Rc<UdpSocket>>>,
    connected: RefCell<Option<Rc<Connected>>>,
    listening: RefCell<Option<Listening>>,
    // Keep the opening setting through reader restarts and address fallback.
    receive_buffer_size: Cell<Option<usize>>,
}

impl Slot {
    fn handlers(&self) -> Option<Rc<Handlers>> {
        self.listening.borrow().as_ref()?.dispatch.handlers()
    }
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
    // Remove newly installed handlers if the registering send fails or is cancelled.
    registering: bool,
    rebinding_fixed_port: bool,
    // During an ephemeral-port switch, keep the previous socket out of reach of
    // shared senders. Restore it if opening the replacement fails or is cancelled.
    previous: Option<Rc<Connected>>,
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        if self.close || self.rebinding_fixed_port {
            self.slot.listening.borrow_mut().take();
        } else if self.registering
            && let Some(listener) = self.slot.listening.borrow().as_ref()
        {
            listener.dispatch.unregister();
        }
        if self.close {
            self.slot.connected.borrow_mut().take();
        } else if let Some(previous) = self.previous.take() {
            previous.refused.set(false);
            if let Some(listening) = self.slot.listening.borrow_mut().as_mut() {
                listening.reconnect(&previous);
            }
            self.slot.connected.replace(Some(previous));
        }
        if let Some(id) = self.id
            && Rc::strong_count(&self.slot) == 2
            && self.slot.connected.borrow().is_none()
            && self.slot.bound.borrow().is_none()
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

#[derive(serde::Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Control {
    Bind {
        socket_id: String,
        bind_address: Option<IpAddr>,
        #[serde(default)]
        bind_port: u16,
        port_range: Option<[u16; 2]>,
    },
    Close {
        socket_id: String,
    },
}

async fn bind_available(
    ports: impl Iterator<Item = u16>,
    mut bind: impl FnMut(u16) -> io::Result<std::net::UdpSocket>,
) -> io::Result<std::net::UdpSocket> {
    for (index, port) in ports.enumerate() {
        // Keep a full firewall range from monopolizing a single-threaded worker.
        if index != 0 && index.is_multiple_of(32) {
            tokio::task::yield_now().await;
        }
        match bind(port) {
            Err(e) if e.kind() == io::ErrorKind::AddrInUse => continue,
            result => return result,
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AddrInUse,
        "no available UDP port in portRange",
    ))
}

impl Sockets {
    fn lease<'a>(&'a self, id: Option<&'a str>, slot: Rc<Slot>) -> Lease<'a> {
        Lease {
            sockets: self,
            id,
            slot,
            close: false,
            registering: false,
            rebinding_fixed_port: false,
            previous: None,
        }
    }

    pub async fn control(&self, action: Control) -> io::Result<Option<SocketAddr>> {
        let id = match &action {
            Control::Bind { socket_id, .. } | Control::Close { socket_id } => socket_id,
        };
        if id.trim().is_empty() {
            return Err(io::Error::other("UDP socketId must not be blank"));
        }
        let Control::Bind {
            bind_address,
            bind_port,
            port_range,
            ..
        } = action
        else {
            let mut slots = self.0.borrow_mut();
            // An outstanding lease can still be using or opening this socket.
            if slots.get(id).is_some_and(|slot| Rc::strong_count(slot) > 1) {
                return Err(io::Error::other("UDP socket is busy"));
            }
            slots.remove(id);
            return Ok(None);
        };
        // Reserve capacity and serialize sends while a range search yields.
        // Dropping the lease also cleans up a failed or cancelled search.
        let lease = {
            let mut slots = self.0.borrow_mut();
            if slots.contains_key(id) {
                return Err(io::Error::other(format!(
                    "UDP socket {id:?} is already open"
                )));
            }
            if slots.len() >= MAX_OPEN {
                return Err(io::Error::other(format!(
                    "this VU already holds {MAX_OPEN} open or opening UDP sockets"
                )));
            }
            let slot = Rc::new(Slot::default());
            slots.insert(id.clone(), slot.clone());
            self.lease(Some(id), slot)
        };
        let _exclusive = lease.slot.operation.lock().await;
        let ip = bind_address.unwrap_or(Ipv4Addr::UNSPECIFIED.into());
        let bind = |port| std::net::UdpSocket::bind(SocketAddr::new(ip, port));
        let socket = if let Some([low, high]) = port_range {
            if low == 0 || low > high || bind_port != 0 {
                return Err(io::Error::other(
                    "portRange requires 1 <= min <= max <= 65535 and bindPort omitted or zero",
                ));
            }
            let start = fastrand::u16(low..=high);
            let ports = (start..=high).chain(low..start);
            bind_available(ports, bind).await?
        } else {
            bind(bind_port)?
        };
        socket.set_nonblocking(true)?;
        let addr = socket.local_addr()?;
        lease
            .slot
            .bound
            .replace(Some(Rc::new(UdpSocket::from_std(socket)?)));
        Ok(Some(addr))
    }

    pub async fn next_match(
        &self,
        id: &str,
        generation: u64,
        handler: usize,
    ) -> io::Result<Option<Bytes>> {
        let handlers = self.0.borrow().get(id).and_then(|slot| slot.handlers());
        match handlers {
            Some(h) if h.generation == generation => h.next_match(handler).await,
            _ => Ok(None),
        }
    }

    #[cfg(test)]
    pub async fn exchange(
        &self,
        op: &Operation,
        transfer: &mut Transfer,
        inspect_body: bool,
    ) -> io::Result<Option<Datagram>> {
        self.exchange_routed(
            op,
            transfer,
            inspect_body,
            &HttpSettings::default(),
            &DnsCache::default(),
        )
        .await
    }
    pub async fn exchange_routed(
        &self,
        op: &Operation,
        transfer: &mut Transfer,
        inspect_body: bool,
        settings: &HttpSettings,
        dns: &DnsCache,
    ) -> io::Result<Option<Datagram>> {
        if let Some(message) = &op.invalid {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, message.clone()));
        }
        let id = op.socket_id.as_deref();
        if id.is_some_and(|id| id.trim().is_empty()) {
            return Err(io::Error::other("UDP socketId must not be blank"));
        }
        if !op.handlers.is_empty() && (id.is_none() || op.generation.is_none() || op.close_socket) {
            return Err(io::Error::other(
                "UDP Match requires a named socket that stays open",
            ));
        }
        let slot = match id {
            Some(id) => {
                // Inserting the slot reserves capacity before DNS or socket creation can yield.
                // Lease removes the reservation on a failed or cancelled open.
                let mut slots = self.0.borrow_mut();
                if let Some(slot) = slots.get(id) {
                    slot.clone()
                } else {
                    if op.host.is_none() || op.port.is_none() {
                        return Err(io::Error::other(format!(
                            "UDP socket {id:?} is not open; supply host and port to open it"
                        )));
                    }
                    if slots.len() >= MAX_OPEN {
                        return Err(io::Error::other(format!(
                            "this VU already holds {MAX_OPEN} open or opening UDP sockets; set closeSocket: true on the last operation of each socket it no longer needs"
                        )));
                    }
                    let slot = Rc::new(Slot::default());
                    slots.insert(id.to_owned(), slot.clone());
                    slot
                }
            }
            None => Rc::default(),
        };
        let mut lease = self.lease(id, slot);
        // A later operation restarts a failed reader and can register new handlers.
        if lease
            .slot
            .listening
            .borrow()
            .as_ref()
            .is_some_and(|l| l.dispatch.is_closed())
        {
            lease.slot.listening.borrow_mut().take();
        }
        // One deadline for the whole operation: waiting for the socket, opening it and
        // the response. A busy socket cannot hold an operation beyond its own timeout.
        let end = Instant::now()
            .checked_add(op.timeout())
            .ok_or_else(|| io::Error::other("UDP timeout is too large"))?;
        let late = |what| io::Error::new(io::ErrorKind::TimedOut, what);
        let can_share = op.send_only()
            && !op.close_socket
            && (op.handlers.is_empty() || lease.slot.handlers().is_some())
            && lease.slot.connected.borrow().is_some();
        let exclusive = if can_share {
            // An idle sender owns the socket and may advance past a refused peer.
            // While a receiver holds it, a send-only sampler can still wake that receiver.
            lease.slot.operation.try_lock().ok()
        } else {
            Some(
                timeout_at(end, lease.slot.operation.lock())
                    .await
                    .map_err(|_| {
                        late("UDP socket was busy with another operation until the timeout")
                    })?,
            )
        };
        let registration = if !op.handlers.is_empty() && lease.slot.handlers().is_none() {
            Some(Handlers::new(
                &op.handlers,
                op.generation.expect("validated generation"),
            )?)
        } else {
            None
        };
        let existing = lease.slot.connected.borrow().clone();
        let mut connection = match existing {
            Some(connection) => {
                connection.check(op)?;
                if let Some(size) = op.receive_buffer_size {
                    let current = buffer_limit(
                        lease.slot.receive_buffer_size.get(),
                        registration.is_some() || lease.slot.handlers().is_some(),
                    );
                    if size != current {
                        return Err(io::Error::other(format!(
                            "UDP socket already has receiveBufferSize {current}, got {size}"
                        )));
                    }
                }
                connection
            }
            None => {
                let opened = timeout_at(end, Connected::open(op, settings, dns, &lease.slot))
                    .await
                    .map_err(|_| late("UDP socket could not be opened before the timeout"))??;
                let opened = Rc::new(opened);
                lease.slot.receive_buffer_size.set(op.receive_buffer_size);
                lease.slot.connected.replace(Some(opened.clone()));
                opened
            }
        };
        lease.close = op.close_socket;
        let dispatch = if id.is_some() {
            let mut listening = lease.slot.listening.borrow_mut();
            let listener = listening.get_or_insert_with(|| {
                Listening::new(&connection, lease.slot.receive_buffer_size.get())
            });
            if let Some(handlers) = registration {
                listener.dispatch.register(handlers);
                lease.registering = true;
            }
            Some(listener.dispatch.clone())
        } else {
            None
        };
        loop {
            connection.clear_stale_error();
            // Only an exclusive operation replaces the socket other operations share.
            if exclusive.is_some() && connection.can_replace(dispatch.is_some()) {
                let (host, bind, rest) = (
                    connection.host.clone(),
                    connection.bind,
                    connection.rest.clone(),
                );
                // Only a fixed local port has to be released before rebinding.
                lease.rebinding_fixed_port = bind.port() != 0;
                lease.previous = lease.slot.connected.take().filter(|_| bind.port() == 0);
                if let Some(listening) = lease.slot.listening.borrow_mut().as_mut() {
                    listening.pause();
                }
                drop(connection);
                let ip = (!bind.ip().is_unspecified()).then_some(bind.ip());
                let next = timeout_at(end, Connected::connect(host, ip, bind.port(), rest))
                    .await
                    .map_err(|_| {
                        late("UDP fallback socket could not be opened before the timeout")
                    })??;
                connection = Rc::new(next);
                lease.slot.connected.replace(Some(connection.clone()));
                if let Some(listening) = lease.slot.listening.borrow_mut().as_mut() {
                    listening.reconnect(&connection);
                }
                lease.rebinding_fixed_port = false;
                lease.previous = None;
            }
            transfer.peer = Some(connection.peer);
            match connection
                .run(
                    op,
                    transfer,
                    end,
                    op.keep_body() || inspect_body,
                    dispatch.as_deref(),
                )
                .await
            {
                // The refused payload is still at hand: send it to the next address.
                Err(error)
                    if refusal(&error)
                        && op.payload.is_some()
                        && exclusive.is_some()
                        && connection.can_replace(dispatch.is_some()) =>
                {
                    if Instant::now() >= end {
                        return Err(connection.timed_out());
                    }
                }
                result => {
                    if result.is_ok() {
                        lease.registering = false;
                    }
                    return result;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn exhausted_port_search_yields_before_finishing() {
        let attempts = Cell::new(0);
        let mut search = std::pin::pin!(bind_available(1..=128, |_| {
            attempts.set(attempts.get() + 1);
            Err(io::ErrorKind::AddrInUse.into())
        }));
        assert!(futures_util::poll!(&mut search).is_pending());
        assert!((1..128).contains(&attempts.get()));
        assert_eq!(search.await.unwrap_err().kind(), io::ErrorKind::AddrInUse);
        assert_eq!(attempts.get(), 128);
    }

    #[tokio::test(flavor = "local")]
    async fn reserved_socket_ignores_packets_queued_from_other_peers() {
        let sockets = Sockets::default();
        let addr = sockets
            .control(Control::Bind {
                socket_id: "media".into(),
                bind_address: Some(Ipv4Addr::LOCALHOST.into()),
                bind_port: 0,
                port_range: None,
            })
            .await
            .unwrap()
            .unwrap();
        let other = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let peer = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        other.send_to(b"unrelated", addr).await.unwrap();
        // Confirm the packet is queued before the first send connects the socket.
        {
            let socket = sockets.0.borrow()["media"].bound.borrow().clone().unwrap();
            tokio::time::timeout(Duration::from_secs(2), socket.peek_from(&mut [0; 16]))
                .await
                .unwrap()
                .unwrap();
        }
        let send = operation(
            serde_json::json!({
                "socketId":"media", "host":"127.0.0.1", "port":peer.local_addr().unwrap().port(),
                "waitForResponse":false, "receiveBufferSize":4
            }),
            Some("start"),
        );
        let mut transfer = Transfer::default();
        sockets.exchange(&send, &mut transfer, false).await.unwrap();
        peer.send_to(b"expected", addr).await.unwrap();
        let receive = operation(serde_json::json!({"socketId":"media","timeout":"2s"}), None);
        let reply = sockets
            .exchange(&receive, &mut transfer, true)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(reply.body.unwrap().as_ref(), b"expected");
    }

    #[tokio::test(flavor = "local")]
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

    #[tokio::test(flavor = "local")]
    async fn idle_reader_keeps_only_the_latest_and_protects_an_active_match() {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let sockets = Sockets::default();
        let mut transfer = Transfer::default();
        let open = operation(
            serde_json::json!({"socketId":"s", "host":"127.0.0.1",
                "port":server.local_addr().unwrap().port(), "waitForResponse":false}),
            Some("open"),
        );
        sockets.exchange(&open, &mut transfer, false).await.unwrap();
        let (_, client) = server.recv_from(&mut [0; 4]).await.unwrap();
        let reader = sockets.0.borrow()["s"]
            .listening
            .borrow()
            .as_ref()
            .unwrap()
            .dispatch
            .clone();
        // Synchronize on the reader, without consuming anything or relying on sleeps.
        let drained = async |last: u8| {
            tokio::time::timeout(Duration::from_secs(2), async {
                while reader.latest().as_deref() != Some(&[last][..]) {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("socket was not drained");
        };
        for n in 0..=127 {
            server.send_to(&[n], client).await.unwrap();
            if n % 16 == 15 {
                drained(n).await;
            }
        }
        let receive = operation(serde_json::json!({"socketId":"s","timeout":"100ms"}), None);
        let last = sockets
            .exchange(&receive, &mut transfer, false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(last.body.unwrap()[..], [127]);
        assert!(reader.latest().is_none());

        // Discard a nonmatching buffered packet, then leave the receive unpolled
        // while more packets arrive after its first match.
        server.send_to(&[9], client).await.unwrap();
        drained(9).await;
        let mut matching = operation(serde_json::json!({"socketId":"s","timeout":"2s"}), None);
        matching.matcher = Some(vec![1]);
        {
            let mut wait = std::pin::pin!(sockets.exchange(&matching, &mut transfer, false));
            assert!(futures_util::poll!(&mut wait).is_pending());
            for data in [&[0][..], &[1, 2], &[1, 3], &[4]] {
                server.send_to(data, client).await.unwrap();
            }
            drained(4).await;
            assert_eq!(wait.await.unwrap().unwrap().body.unwrap()[..], [1, 2]);
        }
        let last = sockets
            .exchange(&receive, &mut transfer, false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(last.body.unwrap()[..], [4]);

        // Cancelling a signalled receive releases its reservation.
        {
            let mut wait = std::pin::pin!(sockets.exchange(&matching, &mut transfer, false));
            assert!(futures_util::poll!(&mut wait).is_pending());
            server.send_to(&[1], client).await.unwrap();
            server.send_to(&[5], client).await.unwrap();
            drained(5).await;
        }
        let last = sockets
            .exchange(&receive, &mut transfer, false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(last.body.unwrap()[..], [5]);
        let error = sockets
            .exchange(&receive, &mut transfer, false)
            .await
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }

    #[tokio::test(flavor = "local")]
    async fn buffered_receives_drop_oldest_and_consume_matches_in_order() {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        for handlers in [false, true] {
            let sockets = Sockets::default();
            let mut transfer = Transfer::default();
            let mut options = serde_json::json!({"socketId":"s", "host":"127.0.0.1",
                "port":server.local_addr().unwrap().port(), "waitForResponse":false,
                "receiveBufferSize":4});
            if handlers {
                options["generation"] = 1.into();
                options["handlers"] = serde_json::json!([{"contains":"update"}]);
            }
            let open = operation(options, Some("open"));
            sockets.exchange(&open, &mut transfer, false).await.unwrap();
            let (_, client) = server.recv_from(&mut [0; 4]).await.unwrap();
            let reader = sockets.0.borrow()["s"]
                .listening
                .borrow()
                .as_ref()
                .unwrap()
                .dispatch
                .clone();
            for message in ["update0", "update1", "noise", "update2", "update3"] {
                server.send_to(message.as_bytes(), client).await.unwrap();
            }
            tokio::time::timeout(Duration::from_secs(2), async {
                while reader.received() < 5 {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            assert_eq!(reader.buffered(), 4);
            if handlers {
                assert_eq!(
                    sockets.next_match("s", 1, 0).await.unwrap().unwrap(),
                    "update0"
                );
            }
            // A conflicting send must leave the buffered replies intact.
            let conflict = operation(
                serde_json::json!({"socketId":"s","receiveBufferSize":2}),
                Some("bad"),
            );
            let error = sockets
                .exchange(&conflict, &mut transfer, false)
                .await
                .unwrap_err();
            assert!(error.to_string().contains("receiveBufferSize"));
            let mut receive =
                operation(serde_json::json!({"socketId":"s","timeout":"100ms"}), None);
            for expected in ["update1", "update2", "update3"] {
                let packet = sockets
                    .exchange(&receive, &mut transfer, false)
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(packet.body.unwrap(), expected);
                receive.matcher = Some(b"update".to_vec());
            }
            assert_eq!(reader.buffered(), 0);
        }
    }

    #[tokio::test]
    async fn udp_handler_registration_rolls_back_and_close_releases_pending_waits() {
        tokio::task::LocalSet::new().run_until(async {
            let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let port = server.local_addr().unwrap().port();
            let sockets = Sockets::default();
            let open = |generation, wait| operation(serde_json::json!({
                "socketId": "s", "host":"127.0.0.1", "port":port, "timeout":"20ms",
                "waitForResponse":wait, "generation":generation, "handlers":[{"exact":"push"}]
            }), Some("open"));
            // A timeout and a dropped send must both release their handler reservations.
            assert_eq!(sockets.exchange(&open(1, true), &mut Transfer::default(), false)
                .await.unwrap_err().kind(), io::ErrorKind::TimedOut);
            {
                let cancelled = open(2, true);
                let mut transfer = Transfer::default();
                let mut wait = std::pin::pin!(sockets.exchange(&cancelled, &mut transfer, false));
                assert!(futures_util::poll!(&mut wait).is_pending());
            }
            sockets.exchange(&open(3, false), &mut Transfer::default(), false).await.unwrap();
            // Reusing a live registration keeps its generation.
            sockets.exchange(&open(4, false), &mut Transfer::default(), false).await.unwrap();
            for generation in [1, 2, 4] {
                assert!(sockets.next_match("s", generation, 0).await.unwrap().is_none());
            }
            let mut buf = [0; 8];
            let (_, client) = server.recv_from(&mut buf).await.unwrap();
            server.send_to(b"push", client).await.unwrap();
            let matched = tokio::time::timeout(Duration::from_secs(2), sockets.next_match("s", 3, 0))
                .await.unwrap().unwrap().unwrap();
            assert_eq!(matched, "push");
            let mut waiting = std::pin::pin!(sockets.next_match("s", 3, 0));
            assert!(futures_util::poll!(&mut waiting).is_pending());
            let close = operation(serde_json::json!({"socketId":"s","waitForResponse":false,"closeSocket":true}), Some("bye"));
            sockets.exchange(&close, &mut Transfer::default(), false).await.unwrap();
            assert!(waiting.await.unwrap().is_none());
            let _released = UdpSocket::bind(client).await.expect("reader retained the closed port");
        }).await;
    }

    #[tokio::test]
    async fn a_reader_error_reaches_handlers_once_and_the_socket_recovers() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
                let port = server.local_addr().unwrap().port();
                let sockets = Sockets::default();
                let open = |generation| {
                    operation(
                        serde_json::json!({"socketId":"s", "host":"127.0.0.1", "port":port,
                            "waitForResponse":false, "generation":generation,
                            "handlers":[{"contains":"push"}]}),
                        Some("open"),
                    )
                };
                sockets
                    .exchange(&open(1), &mut Transfer::default(), false)
                    .await
                    .unwrap();
                let mut buf = [0; 16];
                let (_, client) = server.recv_from(&mut buf).await.unwrap();
                sockets.0.borrow()["s"]
                    .listening
                    .borrow_mut()
                    .as_mut()
                    .unwrap()
                    .fail_reader(io::Error::other("injected socket error"));
                let error = sockets.next_match("s", 1, 0).await.unwrap_err();
                assert_eq!(error.to_string(), "injected socket error");
                // The next receive restarts the reader without the failed handlers.
                server.send_to(b"reply", client).await.unwrap();
                let receive = operation(serde_json::json!({"socketId":"s", "timeout":"2s"}), None);
                let reply = sockets
                    .exchange(&receive, &mut Transfer::default(), false)
                    .await;
                assert_eq!(reply.unwrap().unwrap().body.unwrap(), "reply");
                assert!(sockets.next_match("s", 1, 0).await.unwrap().is_none());
                // And a new `on` registers fresh handlers.
                sockets
                    .exchange(&open(2), &mut Transfer::default(), false)
                    .await
                    .unwrap();
                server.recv_from(&mut buf).await.unwrap();
                server.send_to(b"push", client).await.unwrap();
                let pushed =
                    tokio::time::timeout(Duration::from_secs(2), sockets.next_match("s", 2, 0))
                        .await
                        .unwrap()
                        .unwrap()
                        .unwrap();
                assert_eq!(pushed, "push");
            })
            .await;
    }

    #[tokio::test]
    async fn a_reply_wait_skips_datagrams_queued_while_handlers_ran() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
                let port = server.local_addr().unwrap().port();
                let sockets = Sockets::default();
                let subscribe = operation(
                    serde_json::json!({"socketId":"s", "host":"127.0.0.1", "port":port,
                        "waitForResponse":false, "generation":1, "handlers":[{"exact":"last"}]}),
                    Some("subscribe"),
                );
                sockets
                    .exchange(&subscribe, &mut Transfer::default(), false)
                    .await
                    .unwrap();
                let mut buf = [0; 16];
                let (_, client) = server.recv_from(&mut buf).await.unwrap();
                // More pushes than the foreground queue holds, none read by the flow.
                for n in 0..100 {
                    server
                        .send_to(format!("push:{n}").as_bytes(), client)
                        .await
                        .unwrap();
                }
                server.send_to(b"last", client).await.unwrap();
                // The reader dispatches in order: once "last" is handled, all pushes are queued.
                let last =
                    tokio::time::timeout(Duration::from_secs(2), sockets.next_match("s", 1, 0))
                        .await
                        .unwrap()
                        .unwrap()
                        .unwrap();
                assert_eq!(last, "last");
                let ask = operation(
                    serde_json::json!({"socketId":"s", "timeout":"2s"}),
                    Some("ping"),
                );
                let answer = async {
                    let n = server.recv(&mut buf).await.unwrap();
                    assert_eq!(&buf[..n], b"ping");
                    server.send_to(b"pong", client).await.unwrap();
                };
                let mut transfer = Transfer::default();
                let (reply, ()) =
                    tokio::join!(sockets.exchange(&ask, &mut transfer, false), answer);
                assert_eq!(reply.unwrap().unwrap().body.unwrap(), "pong");
            })
            .await;
    }

    #[tokio::test]
    async fn udp_handlers_follow_a_fixed_port_to_its_fallback_peer() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
                let live = server.local_addr().unwrap();
                let mut connected =
                    Connected::connect("host".into(), None, 0, vec![closed_port().await, live])
                        .await
                        .unwrap();
                connected.bind = connected.socket.local_addr().unwrap();
                let fixed_port = connected.bind.port();
                let sockets = with_socket("s", connected);
                let echo = async {
                    let mut buf = [0; 8];
                    let (n, client) = server.recv_from(&mut buf).await.unwrap();
                    assert_eq!(client.port(), fixed_port);
                    server.send_to(&buf[..n], client).await.unwrap();
                };
                let ask = operation(
                    serde_json::json!({"socketId":"s","generation":1,
                "handlers":[{"contains":"hi"}], "timeout":"2s"}),
                    Some("hi"),
                );
                let mut transfer = Transfer::default();
                let (reply, ()) = tokio::time::timeout(Duration::from_secs(3), async {
                    tokio::join!(sockets.exchange(&ask, &mut transfer, false), echo)
                })
                .await
                .unwrap();
                assert_eq!(reply.unwrap().unwrap().body.unwrap(), "hi");
                assert_eq!(sockets.next_match("s", 1, 0).await.unwrap().unwrap(), "hi");
                assert_eq!(transfer.sent, 4);
            })
            .await;
    }

    /// A loopback address nothing listens on: sending to it is refused.
    async fn closed_port() -> SocketAddr {
        UdpSocket::bind("127.0.0.1:0")
            .await
            .unwrap()
            .local_addr()
            .unwrap()
    }

    fn with_socket(id: &str, connected: Connected) -> Sockets {
        let sockets = Sockets::default();
        let slot = Slot::default();
        slot.connected.replace(Some(Rc::new(connected)));
        sockets.0.borrow_mut().insert(id.into(), Rc::new(slot));
        sockets
    }

    #[tokio::test(flavor = "local")]
    async fn a_refusing_address_gives_way_to_the_hosts_next_address() {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let live = server.local_addr().unwrap();
        let echo = async {
            let mut buffer = [0; 16];
            let (count, peer) = server.recv_from(&mut buffer).await.unwrap();
            server.send_to(&buffer[..count], peer).await.unwrap();
        };
        let connected = Connected::connect("host".into(), None, 0, vec![closed_port().await, live])
            .await
            .unwrap();
        let sockets = with_socket("s", connected);
        let op = operation(
            serde_json::json!({"socketId": "s", "timeout": "2s"}),
            Some("hello"),
        );
        let mut transfer = Transfer::default();
        let (reply, ()) = tokio::time::timeout(Duration::from_secs(3), async {
            tokio::join!(sockets.exchange(&op, &mut transfer, false), echo)
        })
        .await
        .expect("fallback peer did not receive a datagram");
        assert_eq!(reply.unwrap().unwrap().body.unwrap(), "hello");
        assert_eq!(transfer.peer, Some(live));
        assert_eq!(transfer.sent, 2 * "hello".len());
    }

    #[tokio::test(flavor = "local")]
    async fn send_only_on_an_idle_socket_advances_after_a_refusal() {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let live = server.local_addr().unwrap();
        let connected = Connected::connect("host".into(), None, 0, vec![closed_port().await, live])
            .await
            .unwrap();
        let sockets = with_socket("s", connected);
        let op = operation(
            serde_json::json!({"socketId":"s", "waitForResponse":false}),
            Some("hello"),
        );
        let send = || async {
            let mut transfer = Transfer::default();
            sockets.exchange(&op, &mut transfer, false).await.unwrap();
            assert_eq!(transfer.sent, 5);
            transfer.peer.unwrap()
        };
        assert_ne!(send().await, live);
        // Give the OS time to deliver the asynchronous refusal. The next sends exercise
        // the same error probe as a real send-only script, even on systems where
        // a refusal alone does not signal readable().
        let fallback = async {
            loop {
                tokio::time::sleep(Duration::from_millis(10)).await;
                if send().await == live {
                    break;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(2), fallback)
            .await
            .expect("idle sender never tried the next address");
        let mut buffer = [0; 5];
        let received = tokio::time::timeout(Duration::from_secs(2), server.recv(&mut buffer))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&buffer[..received], b"hello");
    }

    #[tokio::test(flavor = "local")]
    async fn failed_ephemeral_fallback_preserves_the_named_socket_and_its_port() {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let peer = server.local_addr().unwrap();
        // The explicit IPv4 bind cannot connect to this synthetic IPv6 alternative.
        let connected = Connected::connect(
            "host".into(),
            Some(peer.ip()),
            0,
            vec![peer, "[::1]:9".parse().unwrap()],
        )
        .await
        .unwrap();
        let original_port = connected.socket.local_addr().unwrap().port();
        connected.refused.set(true);
        let sockets = with_socket("s", connected);
        let op = operation(
            serde_json::json!({"socketId":"s", "waitForResponse":false}),
            Some("hello"),
        );
        assert!(
            sockets
                .exchange(&op, &mut Transfer::default(), false)
                .await
                .is_err()
        );
        sockets
            .exchange(&op, &mut Transfer::default(), false)
            .await
            .unwrap();
        let mut packet = [0; 5];
        let (_, from) = tokio::time::timeout(Duration::from_secs(1), server.recv_from(&mut packet))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&packet, b"hello");
        assert_eq!(from.port(), original_port);
    }

    #[tokio::test(flavor = "local")]
    async fn a_shared_sender_leaves_the_fixed_port_with_its_receiver() {
        let first = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let next = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let first_peer = first.local_addr().unwrap();
        let next_peer = next.local_addr().unwrap();
        // Pin the port the OS assigned to this socket for subsequent binds.
        let mut connected = Connected::connect(
            "host".into(),
            Some(first_peer.ip()),
            0,
            vec![first_peer, next_peer],
        )
        .await
        .unwrap();
        connected.bind = connected.socket.local_addr().unwrap();
        let local_port = connected.bind.port();
        let sockets = with_socket("s", connected);
        let receive = operation(serde_json::json!({"socketId":"s", "timeout":"100ms"}), None);
        let send = operation(
            serde_json::json!({"socketId":"s", "waitForResponse":false, "timeout":"1s"}),
            Some("x"),
        );
        let mut transfer = Transfer::default();
        {
            let mut waiting = std::pin::pin!(sockets.exchange(&receive, &mut transfer, false));
            assert!(futures_util::poll!(&mut waiting).is_pending());
            // Model a refusal delivered while the receive owns the socket.
            sockets.0.borrow()["s"]
                .connected
                .borrow()
                .as_ref()
                .unwrap()
                .refused
                .set(true);
            let mut shared = Transfer::default();
            sockets.exchange(&send, &mut shared, false).await.unwrap();
            assert_eq!(shared.peer, Some(first_peer));
        }
        let mut idle = Transfer::default();
        sockets.exchange(&send, &mut idle, false).await.unwrap();
        assert_eq!(idle.peer, Some(next_peer));
        for server in [first, next] {
            let mut packet = [0];
            let (_, from) =
                tokio::time::timeout(Duration::from_secs(1), server.recv_from(&mut packet))
                    .await
                    .unwrap()
                    .unwrap();
            assert_eq!(from.port(), local_port);
        }
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "local")]
    async fn send_only_times_out_when_the_socket_stays_unwritable() {
        use std::io::Write;
        use std::os::fd::OwnedFd;
        use std::os::unix::net::UnixStream;
        // Force write readiness to stay pending. A full Unix stream reliably returns
        // WouldBlock here, whereas a full UDP queue can report ENOBUFS or drop packets.
        let (mut writer, _reader) = UnixStream::pair().unwrap();
        writer.set_nonblocking(true).unwrap();
        let payload = [0; 256];
        let error = loop {
            match writer.write(&payload) {
                Ok(n) => assert!(n > 0),
                Err(error) => break error,
            }
        };
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        let peer: SocketAddr = "127.0.0.1:9".parse().unwrap();
        let socket = UdpSocket::from_std(OwnedFd::from(writer).into()).unwrap();
        let sockets = with_socket(
            "s",
            Connected {
                socket,
                host: "host".into(),
                peer,
                bind: peer,
                rest: vec![],
                answered: Cell::new(false),
                refused: Cell::new(false),
            },
        );
        let mut op = operation(
            serde_json::json!({"socketId":"s", "waitForResponse":false, "timeout":"20ms"}),
            None,
        );
        op.payload = Some(payload.to_vec());
        let mut transfer = Transfer::default();
        let error = tokio::time::timeout(
            Duration::from_secs(2),
            sockets.exchange(&op, &mut transfer, false),
        )
        .await
        .expect("write exceeded the sampler deadline")
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert_eq!(transfer.sent, 0);
    }

    #[tokio::test(flavor = "local")]
    async fn an_earlier_refusal_does_not_fail_a_later_receive_but_fails_its_own_send() {
        let connected = Connected::connect("host".into(), None, 0, vec![closed_port().await])
            .await
            .unwrap();
        let sockets = with_socket("s", connected);
        let mut transfer = Transfer::default();
        let send = operation(
            serde_json::json!({"socketId": "s", "waitForResponse": false}),
            Some("lost"),
        );
        assert!(
            sockets
                .exchange(&send, &mut transfer, false)
                .await
                .unwrap()
                .is_none()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
        // The refusal of that datagram is no failure of this wait: it runs to its deadline.
        let receive = operation(
            serde_json::json!({"socketId": "s", "timeout": "100ms"}),
            None,
        );
        let started = Instant::now();
        let error = sockets
            .exchange(&receive, &mut transfer, false)
            .await
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error}");
        assert!(started.elapsed() >= Duration::from_millis(100));
        // A send that waits is refused itself and fails at once.
        let ask = operation(
            serde_json::json!({"socketId": "s", "timeout": "5s"}),
            Some("ask"),
        );
        let started = Instant::now();
        let error = sockets
            .exchange(&ask, &mut transfer, false)
            .await
            .unwrap_err();
        assert!(refusal(&error), "{error}");
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[tokio::test(flavor = "local")]
    async fn a_busy_socket_holds_an_operation_no_longer_than_its_timeout() {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let connected =
            Connected::connect("host".into(), None, 0, vec![server.local_addr().unwrap()])
                .await
                .unwrap();
        let sockets = with_socket("s", connected);
        let receive = operation(
            serde_json::json!({"socketId": "s", "timeout": "400ms"}),
            None,
        );
        let ask = operation(
            serde_json::json!({"socketId": "s", "timeout": "50ms"}),
            Some("ask"),
        );
        let (mut first, mut second) = (Transfer::default(), Transfer::default());
        let queued = async {
            let started = Instant::now();
            let error = sockets
                .exchange(&ask, &mut second, false)
                .await
                .unwrap_err();
            (error, started.elapsed())
        };
        let (_, (error, waited)) =
            tokio::join!(sockets.exchange(&receive, &mut first, false), queued);
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(error.to_string().contains("busy"), "{error}");
        assert!(waited < Duration::from_millis(300), "{waited:?}");
        assert_eq!(second.sent, 0);
    }

    #[tokio::test(flavor = "local")]
    async fn a_vu_holds_a_bounded_number_of_named_sockets() {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = server.local_addr().unwrap().port();
        let sockets = Sockets::default();
        let mut transfer = Transfer::default();
        let open = |id: usize, close: bool| {
            operation(
                serde_json::json!({"host": "127.0.0.1", "port": port, "socketId": id.to_string(),
                "waitForResponse": false, "closeSocket": close}),
                Some("x"),
            )
        };
        // Hostname lookup yields, so opens for different IDs overlap on the same VU.
        let opens = (0..MAX_OPEN + 8).map(|id| {
            let mut op = open(id, false);
            op.host = Some("localhost".into());
            op.bind_address = Some(Ipv4Addr::LOCALHOST.into());
            let sockets = &sockets;
            async move { sockets.exchange(&op, &mut Transfer::default(), false).await }
        });
        let results = futures_util::future::join_all(opens).await;
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), MAX_OPEN);
        assert!(
            results
                .iter()
                .filter_map(|r| r.as_ref().err())
                .all(|e| e.to_string().contains("closeSocket"))
        );
        let missing = operation(serde_json::json!({"socketId":"unknown"}), None);
        assert!(
            sockets
                .exchange(&missing, &mut transfer, false)
                .await
                .unwrap_err()
                .to_string()
                .contains("not open")
        );
        let refused = results.iter().position(Result::is_err).unwrap();
        let admitted = results.iter().position(Result::is_ok).unwrap();
        let error = sockets
            .exchange(&open(refused, false), &mut transfer, false)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("closeSocket"), "{error}");
        let close = operation(
            serde_json::json!({"socketId":admitted.to_string(), "waitForResponse":false, "closeSocket":true}),
            Some("x"),
        );
        sockets
            .exchange(&close, &mut transfer, false)
            .await
            .unwrap();
        sockets
            .exchange(&open(refused, false), &mut transfer, false)
            .await
            .unwrap();
    }

    #[test]
    fn cancelling_a_pending_lookup_releases_the_named_slot() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .max_blocking_threads(1)
            .build()
            .unwrap();
        runtime.block_on(async {
            // Hold the DNS worker so the exchange is cancelled at a known point.
            let (release, hold) = std::sync::mpsc::channel::<()>();
            let (started, running) = tokio::sync::oneshot::channel();
            let worker = tokio::task::spawn_blocking(move || {
                let _ = started.send(());
                let _ = hold.recv();
            });
            running.await.unwrap();
            let sockets = Sockets::default();
            let op = operation(
                serde_json::json!({"host":"localhost", "port":9, "socketId":"s"}),
                Some("x"),
            );
            let mut transfer = Transfer::default();
            {
                let mut opening = std::pin::pin!(sockets.exchange(&op, &mut transfer, false));
                assert!(futures_util::poll!(&mut opening).is_pending());
                assert!(sockets.0.borrow().contains_key("s"));
            }
            assert!(sockets.0.borrow().is_empty());
            drop(release);
            worker.await.unwrap();
        });
    }

    #[tokio::test]
    async fn unusable_option_values_fail_the_operation_and_name_the_value() {
        for (options, part) in [
            (
                serde_json::json!({"socketId":"s","receiveBufferSize":0}),
                "receiveBufferSize",
            ),
            (
                serde_json::json!({"socketId":"s","receiveBufferSize":1.5}),
                "receiveBufferSize",
            ),
            (
                serde_json::json!({"socketId":"s","receiveBufferSize":65}),
                "receiveBufferSize",
            ),
            (
                serde_json::json!({"receiveBufferSize":1}),
                "requires a socketId",
            ),
            (
                serde_json::json!({"host": "127.0.0.1", "port": "NaN"}),
                "port must be an integer from 1 to 65535, got \"NaN\"",
            ),
            (
                serde_json::json!({"host": "127.0.0.1", "port": 70000}),
                "got 70000",
            ),
            (
                serde_json::json!({"host": "127.0.0.1", "port": 9, "bindPort": 1.5}),
                "bindPort",
            ),
            (
                serde_json::json!({"host": "127.0.0.1", "port": 9, "bindAddress": "localhost"}),
                "bindAddress",
            ),
            (
                serde_json::json!({"host": "127.0.0.1", "port": 9, "timeout": "later"}),
                "timeout",
            ),
        ] {
            let error = Sockets::default()
                .exchange(
                    &operation(options, Some("x")),
                    &mut Transfer::default(),
                    false,
                )
                .await
                .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            assert!(error.to_string().contains(part), "{error}");
        }
    }
}

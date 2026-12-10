//! The HTTP client of one virtual user: its own connections and cookies, like a browser.
//!
//! Everything here runs on one worker thread, so nothing is locked. HTTP/2 is used when the
//! server offers it through ALPN, HTTP/1.1 otherwise.

use crate::lean::{Buffers, Failure, LeanConn};
use crate::settings::{Challenge, Credentials, HttpSettings};
use bt_plan::model::AuthMechanism;
use bytes::{Bytes, BytesMut};
use http::header::{ACCEPT_ENCODING, CONTENT_ENCODING, COOKIE, HOST, LOCATION, SET_COOKIE};
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request};
use http_body_util::Full;
use hyper::client::conn::{http1, http2};
use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use url::Url;

mod connect;
mod content_encoding;
mod cookies;
mod dns;
mod event_stream;
mod exchange;
mod h2_client;
mod ntlm_auth;
mod pool;
mod preflight;
pub(crate) use preflight::PreflightCors;
mod read_ahead;
mod request;
mod tls;
pub(crate) use content_encoding::BODY_LIMIT;
use content_encoding::decode;
pub use content_encoding::diagnostic_text;
use cookies::Cookie;
pub(crate) use dns::DnsCache;
use tls::{H2Authority, Offer, UserSessions};
pub use tls::{Tls, Versions};

trait Stream: AsyncRead + AsyncWrite + Unpin {}
impl<T: AsyncRead + AsyncWrite + Unpin> Stream for T {}

#[derive(Clone)]
struct LocalExec;

impl<F: Future + 'static> hyper::rt::Executor<F> for LocalExec {
    fn execute(&self, future: F) {
        tokio::task::spawn_local(async move {
            future.await;
        });
    }
}

#[derive(Clone, Hash, PartialEq, Eq)]
pub struct Origin {
    https: bool,
    host: Box<str>,
    port: u16,
    /// The HTTP version asked for; connections for different versions are kept apart.
    version: Versions,
    route: usize,
    // Authenticated HTTP/1.1 sockets can only be reused by the same credential scope.
    ntlm: Option<Arc<Credentials>>,
}

type H3Sender = h3::client::SendRequest<h3_quinn::OpenStreams, Bytes>;

struct Conn {
    transport: Transport,
    info: ConnectionInfo,
    h2_authority: Option<Arc<H2Authority>>,
    started: Instant,
}

impl Conn {
    /// Another handle to a multiplexed (HTTP/2 or HTTP/3) connection; `None` for HTTP/1.1.
    fn share(&self) -> Option<Conn> {
        let transport = match &self.transport {
            Transport::H2(sender) => Transport::H2(sender.clone()),
            Transport::H3(sender) => Transport::H3(sender.clone()),
            Transport::Lean(_) => return None,
        };
        Some(Conn {
            transport,
            info: self.info.clone(),
            started: self.started,
            h2_authority: self.h2_authority.clone(),
        })
    }
}

/// Whether requests to `host` go through the plan's proxy.
fn proxied(settings: &HttpSettings, host: &str) -> bool {
    settings.proxy.as_ref().is_some_and(|p| p.applies(host))
}

/// Bytes a header block takes on the wire, counted as `name: value\r\n` per field.
fn header_bytes(headers: &HeaderMap) -> u64 {
    headers
        .iter()
        .map(|(k, v)| k.as_str().len() + v.len() + 4)
        .sum::<usize>() as u64
}

#[derive(Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionInfo {
    pub dns_ms: Option<f64>,
    pub connection_ms: Option<f64>,
    pub ssl_ms: Option<f64>,
    pub source: Option<SocketAddr>,
    pub destination: Option<SocketAddr>,
    pub tls_version: Option<String>,
}

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResponseStats {
    #[serde(skip)]
    pub started: Option<Instant>,
    #[serde(flatten)]
    pub connection: ConnectionInfo,
    pub reused: bool,
    /// Cumulative latency, including connection setup.
    pub ttfb_ms: f64,
    /// Send/wait phase after DNS, TCP/QUIC and TLS setup.
    pub wait_ms: f64,
    /// Preparation, before scripts and decoding, excluded from response time.
    pub overhead_ms: f64,
    /// Post-response JavaScript processing, excluded from HTTP duration.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_duration_ms: Option<f64>,
    /// Network time for earlier redirect/authentication/retry exchanges.
    pub prior_ms: f64,
    /// Gaps within the network interval before request sending.
    pub gap_ms: f64,
    pub receive_ms: f64,
    pub total_ms: f64,
    /// The body's bytes on the wire. Always known for bt's own requests; a browser's can be
    /// unknown (see `exec/browser_sample.rs`).
    pub encoded_bytes: Option<u64>,
    pub decoded_bytes: Option<u64>,
    pub compression: Option<String>,
    /// What was measured where `after` set the sample's times or status itself
    /// (`sample.setDuration` and the like): the values it replaced.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured: Option<Measured>,
}

/// The measured values a sample's `after` replaced; only those it set.
#[derive(Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Measured {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttfb_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
}

/// What a request's `after` set on its sample, in place of what was measured:
/// `sample.setDuration`, `sample.setLatency` and `sample.setStatus`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SampleOverride {
    pub duration_ms: Option<f64>,
    pub latency_ms: Option<f64>,
    pub status: Option<u16>,
}

impl SampleOverride {
    pub fn is_empty(&self) -> bool {
        self.duration_ms.is_none() && self.latency_ms.is_none() && self.status.is_none()
    }

    /// Records `response` with these values. The latency never exceeds the response time: a
    /// duration set below the latency lowers the latency to it. The phases (DNS, connect,
    /// TLS) stay as measured; wait and receive follow the new times.
    pub fn apply(&self, response: &mut Response) {
        if self.is_empty() {
            return;
        }
        // To the nearest nanosecond: `from_secs_f64` truncates, so 1234.4 would read back as
        // 1234.3999999999999.
        let duration = |ms: f64| Duration::from_nanos((ms * 1_000_000.0).round() as u64);
        let mut measured = Measured::default();
        if let Some(ms) = self.duration_ms {
            measured.total_ms = Some(millis(response.elapsed));
            response.elapsed = duration(ms);
        }
        if let Some(ms) = self.latency_ms {
            measured.ttfb_ms = Some(millis(response.latency));
            response.latency = duration(ms);
        }
        if response.latency > response.elapsed {
            measured.ttfb_ms.get_or_insert(millis(response.latency));
            response.latency = response.elapsed;
        }
        if let Some(status) = self.status {
            measured.status = Some(response.status);
            response.status = status;
        }
        if let Some(stats) = &mut response.stats {
            stats.total_ms = millis(response.elapsed);
            stats.ttfb_ms = millis(response.latency);
            stats.finish_wait();
            stats.receive_ms = (stats.total_ms - stats.ttfb_ms).max(0.0);
            stats.measured = Some(measured);
        }
    }
}

/// A duration in milliseconds, as the nearest `f64`: one rounding, where
/// `as_secs_f64() * 1000.0` rounds twice (1234.4 ms gives 1234.3999999999999).
pub(crate) fn millis(duration: Duration) -> f64 {
    duration.as_nanos() as f64 / 1_000_000.0
}

impl ResponseStats {
    /// DNS, connection and TLS set-up time of this exchange's connection.
    fn setup_ms(&self) -> f64 {
        self.connection.dns_ms.unwrap_or(0.0)
            + self.connection.connection_ms.unwrap_or(0.0)
            + self.connection.ssl_ms.unwrap_or(0.0)
    }

    fn finish_wait(&mut self) {
        self.wait_ms = (self.ttfb_ms - self.setup_ms() - self.gap_ms).max(0.0);
    }

    fn sending(&mut self, elapsed: Duration) {
        self.gap_ms = (elapsed.as_secs_f64() * 1000.0 - self.setup_ms()).max(0.0);
    }

    pub(crate) fn finish_sample(&mut self, wall: Duration) {
        self.overhead_ms = (wall.as_secs_f64() * 1000.0 - self.total_ms).max(0.0);
    }

    fn finish(
        &mut self,
        elapsed: Duration,
        latency: Duration,
        headers: &HeaderMap,
        encoded: u64,
        decoded_bytes: Option<u64>,
    ) {
        self.total_ms = elapsed.as_secs_f64() * 1000.0;
        self.ttfb_ms = latency.as_secs_f64() * 1000.0;
        self.finish_wait();
        self.receive_ms = (self.total_ms - self.ttfb_ms).max(0.0);
        self.encoded_bytes = Some(encoded);
        self.decoded_bytes = decoded_bytes;
        let encodings = headers
            .get_all(CONTENT_ENCODING)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect::<Vec<_>>()
            .join(", ");
        self.compression = (!encodings.is_empty() && encodings != "identity").then_some(encodings);
    }
}

enum Transport {
    H3(H3Sender),
    Lean(Box<LeanConn>),
    H2(h2_client::H2Client),
}

#[derive(Default)]
struct Pool {
    connections: Vec<Conn>,
    // Allocated only for plans that can execute concurrent requests.
    gate: Option<Arc<tokio::sync::Semaphore>>,
    upgrade: Option<Rc<tokio::sync::Mutex<()>>>,
    negotiated: bool,
    multiplexed: bool,
}

/// What the connections of one worker thread share: resolved names, which servers speak
/// HTTP/2, and the read buffers.
#[derive(Default)]
pub struct Net {
    dns: DnsCache,
    /// Reuse identical certificate chains across user connections on this worker.
    last_h2_authority: RefCell<std::sync::Weak<H2Authority>>,
    /// Whether an HTTPS server chose HTTP/2 the first time it was asked.
    http2: RefCell<HashMap<Origin, bool>>,
    /// Servers that advertised HTTP/3 (Alt-Svc), with the UDP port they named.
    http3: RefCell<HashMap<Origin, (u16, Instant)>>,
    /// Back off after a failed automatic QUIC handshake, even if TCP advertises it again.
    h3_retry_after: RefCell<HashMap<Origin, (u16, Instant)>>,
    /// QUIC sockets of this thread: one for IPv4, one for IPv6, shared by all connections.
    quic: RefCell<HashMap<SocketAddr, quinn::Endpoint>>,
    buffers: Buffers,
}

pub type Dns = Rc<Net>;

pub struct Client {
    tls: Arc<Tls>,
    /// This user's resumable TLS sessions.
    sessions: UserSessions,
    net: Dns,
    private_dns: DnsCache,
    idle: RefCell<HashMap<Origin, Pool>>,
    /// Origins that rejected coalescing stay on dedicated connections for this user.
    dedicated: RefCell<HashSet<Origin>>,
    cookies: RefCell<Vec<Cookie>>,
    use_cookies: bool,
    connect_timeout: Duration,
    pub(crate) settings: Arc<HttpSettings>,
    /// Digest challenges this user has seen, by server.
    challenges: RefCell<HashMap<String, Challenge>>,
    /// Credentials the user registered (`vu.auth.add`), in order, one per URL prefix.
    auth: RefCell<Vec<Credentials>>,
    /// Keep the request and response heads of every exchange (validation runs).
    pub capture: std::cell::Cell<bool>,
}

tokio::task_local! {
    static ATTEMPTED_PEER: std::cell::Cell<Option<SocketAddr>>;
}

/// Each scope future below holds `operation`, so a large one is passed pinned (`Pin<&mut _>`),
/// not by value.
pub(crate) async fn measure_network_operation<F: Future>(
    capture_peer: bool,
    operation: F,
) -> (F::Output, Option<std::net::IpAddr>, Duration) {
    dns::SETUP_TIME
        .scope(Default::default(), async {
            let (result, peer) = if capture_peer {
                ATTEMPTED_PEER
                    .scope(Default::default(), async {
                        let result = operation.await;
                        (
                            result,
                            ATTEMPTED_PEER.with(|peer| peer.get()).map(|addr| addr.ip()),
                        )
                    })
                    .await
            } else {
                (operation.await, None)
            };
            (result, peer, dns::SETUP_TIME.with(|time| time.get()))
        })
        .await
}

fn attempted_peer(address: SocketAddr) {
    let _ = ATTEMPTED_PEER.try_with(|peer| peer.set(Some(address)));
}

/// Request headers, either shared from a compiled static template or owned when dynamic/mutated.
#[derive(Clone, Debug)]
pub enum PreparedHeaders {
    Shared(Arc<[(HeaderName, HeaderValue)]>),
    Owned(Vec<(HeaderName, HeaderValue)>),
}

impl Default for PreparedHeaders {
    fn default() -> Self {
        Self::Owned(Vec::new())
    }
}

impl From<Vec<(HeaderName, HeaderValue)>> for PreparedHeaders {
    fn from(headers: Vec<(HeaderName, HeaderValue)>) -> Self {
        Self::Owned(headers)
    }
}

impl std::ops::Deref for PreparedHeaders {
    type Target = [(HeaderName, HeaderValue)];
    #[inline]
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Shared(slice) => slice,
            Self::Owned(vec) => vec,
        }
    }
}

impl<'a> IntoIterator for &'a PreparedHeaders {
    type Item = &'a (HeaderName, HeaderValue);
    type IntoIter = std::slice::Iter<'a, (HeaderName, HeaderValue)>;
    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl FromIterator<(HeaderName, HeaderValue)> for PreparedHeaders {
    fn from_iter<T: IntoIterator<Item = (HeaderName, HeaderValue)>>(iter: T) -> Self {
        Self::Owned(iter.into_iter().collect())
    }
}

impl PreparedHeaders {
    pub fn clear(&mut self) {
        match self {
            Self::Owned(vec) => vec.clear(),
            Self::Shared(_) => *self = Self::Owned(Vec::new()),
        }
    }

    pub fn to_mut(&mut self) -> &mut Vec<(HeaderName, HeaderValue)> {
        if let Self::Shared(slice) = self {
            let owned = slice.to_vec();
            *self = Self::Owned(owned);
        }
        match self {
            Self::Owned(vec) => vec,
            Self::Shared(_) => unreachable!(),
        }
    }

    pub fn push(&mut self, item: (HeaderName, HeaderValue)) {
        self.to_mut().push(item);
    }

    pub fn retain<F>(&mut self, mut f: F)
    where
        F: FnMut(&(HeaderName, HeaderValue)) -> bool,
    {
        if self.iter().all(&mut f) {
            return;
        }
        self.to_mut().retain(f);
    }

    pub fn iter_mut(&mut self) -> std::slice::IterMut<'_, (HeaderName, HeaderValue)> {
        self.to_mut().iter_mut()
    }
}

/// Request URL, either shared from a cached `KeptUrl` (with lazily cached `http::Uri`) or owned.
#[derive(Clone, Debug)]
pub struct PreparedUrl(PreparedUrlInner);

#[derive(Clone, Debug)]
enum PreparedUrlInner {
    Shared(Arc<crate::program::KeptUrl>),
    Owned(Url),
}

impl From<Url> for PreparedUrl {
    fn from(url: Url) -> Self {
        Self(PreparedUrlInner::Owned(url))
    }
}

impl std::str::FromStr for PreparedUrl {
    type Err = url::ParseError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Url::parse(s).map(|url| Self(PreparedUrlInner::Owned(url)))
    }
}

impl std::fmt::Display for PreparedUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&**self, f)
    }
}

impl std::ops::Deref for PreparedUrl {
    type Target = Url;
    #[inline]
    fn deref(&self) -> &Self::Target {
        match &self.0 {
            PreparedUrlInner::Shared(kept) => &kept.url,
            PreparedUrlInner::Owned(url) => url,
        }
    }
}

impl std::ops::DerefMut for PreparedUrl {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.to_mut()
    }
}

impl PreparedUrl {
    pub(crate) fn shared(kept: Arc<crate::program::KeptUrl>) -> Self {
        Self(PreparedUrlInner::Shared(kept))
    }

    pub(crate) fn owned(url: Url) -> Self {
        Self(PreparedUrlInner::Owned(url))
    }

    #[inline]
    pub(crate) fn cached_uri(&self) -> Option<&http::Uri> {
        match &self.0 {
            PreparedUrlInner::Shared(kept) => kept.uri(),
            PreparedUrlInner::Owned(_) => None,
        }
    }

    pub(crate) fn to_mut(&mut self) -> &mut Url {
        if let PreparedUrlInner::Shared(kept) = &self.0 {
            let owned = kept.url.clone();
            self.0 = PreparedUrlInner::Owned(owned);
        }
        match &mut self.0 {
            PreparedUrlInner::Owned(url) => url,
            PreparedUrlInner::Shared(_) => unreachable!(),
        }
    }
}

pub struct Prepared {
    pub is_preflight: bool,
    pub header_names: Option<Arc<HashMap<HeaderName, String>>>,
    pub route: Option<Arc<HttpSettings>>,
    pub response_timeout: Duration,
    /// Accumulated queue time, including redirects, excluded from sample timing.
    pub queued: std::cell::Cell<Duration>,
    pub method: Method,
    pub url: PreparedUrl,
    pub headers: PreparedHeaders,
    pub body: Bytes,
    /// Keep the connection open afterwards.
    pub keep_alive: bool,
    /// Time allowed to open a connection; the plan default when absent.
    pub connect_timeout: Option<Duration>,
    /// HTTP version for this request; the plan default when absent.
    pub version: Option<Versions>,
    /// Credentials for the server, when the plan has some for this URL.
    pub credentials: Option<Credentials>,
}

impl Prepared {
    pub(crate) fn preflight(&self, flow_base: &str, cors: Option<&PreflightCors>) -> Self {
        Self {
            is_preflight: true,
            method: Method::OPTIONS,
            url: self.url.clone(),
            headers: PreparedHeaders::Owned(preflight::headers(self, flow_base, cors)),
            body: Bytes::new(),
            credentials: None,
            header_names: None,
            queued: Default::default(),
            route: self.route.clone(),
            response_timeout: self.response_timeout,
            keep_alive: self.keep_alive,
            connect_timeout: self.connect_timeout,
            version: self.version,
        }
    }
}

#[derive(Clone, Copy)]
pub enum BodyMode {
    Discard,
    Keep,
    /// Keep the decoded body for a script that may read it. A body over [`BODY_LIMIT`] or
    /// one that cannot be decoded is dropped instead of failing the request.
    Retain,
    OnError,
    /// Keep the displayed error-body prefix for metadata checks. Content-coded bodies
    /// still use the full decoder so damaged streams report the same errors.
    ErrorPreview,
    /// The DB writer may need the start of the response once the verdict is known. Only the
    /// first [`DIAGNOSTIC_LIMIT`] wire bytes are kept and nothing is decoded: a request that
    /// passes drops them, one that fails decodes them with [`diagnostic_text`].
    Diagnostics,
}

/// Wire bytes kept for a failed request's diagnostics. Compressed, they decode to at least
/// as much text as the DB stores (64 KiB).
pub const DIAGNOSTIC_LIMIT: usize = 64 * 1024;

impl BodyMode {
    pub fn keeps(self, status: u16) -> bool {
        matches!(
            self,
            Self::Keep | Self::Retain | Self::Diagnostics | Self::ErrorPreview
        ) || matches!(self, Self::OnError) && status >= 400
    }

    /// Most wire bytes of the body to keep.
    pub fn limit(self, headers: &HeaderMap) -> usize {
        if matches!(self, Self::Diagnostics) {
            DIAGNOSTIC_LIMIT
        } else if matches!(self, Self::ErrorPreview) && !headers.contains_key(CONTENT_ENCODING) {
            // One lookahead byte lets the text formatter distinguish a truncated
            // multibyte character from a malformed end of input.
            DIAGNOSTIC_LIMIT + 1
        } else {
            BODY_LIMIT
        }
    }

    fn decoded_bytes(
        self,
        headers: &HeaderMap,
        encoded: u64,
        body: &Bytes,
        complete: bool,
    ) -> Option<u64> {
        if matches!(self, Self::ErrorPreview) && !headers.contains_key(CONTENT_ENCODING) {
            // The full uncompressed length is known even when keeping just its prefix.
            (encoded <= BODY_LIMIT as u64).then_some(encoded)
        } else {
            complete.then_some(body.len() as u64)
        }
    }

    /// The decoded body, for [`BodyMode::Diagnostics`] the undecoded start of it, and for
    /// [`BodyMode::Retain`] why a body was dropped.
    fn body(
        self,
        status: u16,
        headers: &HeaderMap,
        bytes: Bytes,
        encoded: u64,
    ) -> Result<KeptBody, String> {
        let body = |body, diagnostic| KeptBody {
            body,
            diagnostic,
            unavailable: None,
        };
        match self {
            _ if !self.keeps(status) => Ok(body(Bytes::new(), Bytes::new())),
            Self::Diagnostics => Ok(body(Bytes::new(), bytes)),
            Self::Keep | Self::Retain if encoded > BODY_LIMIT as u64 => Ok(KeptBody {
                // Native analysis may inspect the prefix; a script must never receive it as a full body.
                body: if matches!(self, Self::Keep) {
                    decode(headers, bytes)?
                } else {
                    Bytes::new()
                },
                diagnostic: Bytes::new(),
                unavailable: Some(format!(
                    "response body exceeds the {} MiB retention limit",
                    BODY_LIMIT / (1024 * 1024)
                )),
            }),
            Self::Retain => Ok(match decode(headers, bytes) {
                Ok(decoded) => body(decoded, Bytes::new()),
                Err(reason) => KeptBody {
                    unavailable: Some(reason),
                    ..body(Bytes::new(), Bytes::new())
                },
            }),
            _ => Ok(body(decode(headers, bytes)?, Bytes::new())),
        }
    }
}

/// A response body as [`BodyMode::body`] gives it.
struct KeptBody {
    body: Bytes,
    diagnostic: Bytes,
    unavailable: Option<String>,
}

pub struct Response {
    /// Network exchanges only: first required network operation through the last received byte.
    pub elapsed: Duration,
    pub stats: Option<ResponseStats>,
    pub status: u16,
    pub headers: HeaderMap,
    /// Decoded body when it was asked for, empty otherwise.
    pub body: Bytes,
    /// [`BodyMode::Diagnostics`] only: the undecoded start of the body.
    pub diagnostic: Bytes,
    /// Why the script cannot read the complete body.
    pub body_unavailable: Option<String>,
    /// Time to the first byte of the response, connect time included.
    pub latency: Duration,
    /// Set when this request opened a connection.
    pub connect: Option<Duration>,
    pub sent: u64,
    pub received: u64,
    pub http2: bool,
    pub http3: bool,
    /// What went over the wire, when the client was asked to keep it.
    pub wire: Option<Wire>,
}

/// The request and response heads as they were on the wire. HTTP/1.1 is text and is kept
/// byte for byte. HTTP/2 and HTTP/3 are binary; their heads are shown as the header fields
/// that were sent, pseudo-headers (`:method`, `:path`, `:status`) first.
pub struct Wire {
    pub protocol: &'static str,
    pub request: String,
    pub response: String,
}

pub(crate) fn fields(pseudo: &[(&str, &str)], headers: &HeaderMap) -> String {
    let mut out = String::new();
    for (name, value) in pseudo {
        out.push_str(&format!("{name}: {value}\n"));
    }
    for (name, value) in headers {
        out.push_str(&format!("{name}: {}\n", value.to_str().unwrap_or("")));
    }
    out
}

impl Client {
    pub(crate) fn dns(&self, settings: &HttpSettings) -> &DnsCache {
        if settings.dns_per_user {
            &self.private_dns
        } else {
            &self.net.dns
        }
    }

    pub(crate) fn websocket_tls(&self, port: u16) -> tokio_rustls::TlsConnector {
        self.sessions.config(&self.tls, Offer::Http11, port).into()
    }
    pub fn new(
        tls: Arc<Tls>,
        dns: Dns,
        settings: Arc<HttpSettings>,
        use_cookies: bool,
        connect_timeout: Duration,
    ) -> Client {
        Client {
            tls,
            sessions: UserSessions::default(),
            net: dns,
            private_dns: DnsCache::default(),
            idle: RefCell::new(HashMap::new()),
            dedicated: RefCell::new(HashSet::new()),
            cookies: RefCell::new(Vec::new()),
            use_cookies,
            connect_timeout,
            settings,
            challenges: RefCell::new(HashMap::new()),
            auth: RefCell::new(Vec::new()),
            capture: std::cell::Cell::new(false),
        }
    }

    /// Registers credentials for this user's requests whose URL starts with their prefix;
    /// credentials registered for the same prefix before are replaced.
    pub(crate) fn register_auth(&self, credentials: Credentials) {
        let mut registered = self.auth.borrow_mut();
        match registered
            .iter_mut()
            .find(|known| known.prefix == credentials.prefix)
        {
            Some(known) => *known = credentials,
            None => registered.push(credentials),
        }
    }

    /// Forgets the credentials registered for `prefix`; false when there were none.
    pub(crate) fn remove_auth(&self, prefix: &str) -> bool {
        let mut registered = self.auth.borrow_mut();
        let before = registered.len();
        registered.retain(|known| known.prefix != prefix);
        registered.len() != before
    }

    /// Forgets every registered credential.
    pub(crate) fn clear_auth(&self) {
        self.auth.borrow_mut().clear();
    }

    /// The first registered credentials that go with a request to `url`.
    pub(crate) fn registered_auth(&self, url: &url::Url) -> Option<Credentials> {
        self.auth
            .borrow()
            .iter()
            .find(|known| known.apply_to(url))
            .cloned()
    }

    /// Become a new user: no connections, no cookies.
    #[cfg(test)]
    pub fn reset(&self) {
        self.idle.borrow_mut().clear();
        self.dedicated.borrow_mut().clear();
        self.cookies.borrow_mut().clear();
        self.challenges.borrow_mut().clear();
        self.auth.borrow_mut().clear();
    }
}

#[cfg(test)]
mod coalescing_tests;
#[cfg(test)]
mod resumption_tests;

#[cfg(test)]
mod retain_tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn retained_script_bodies_drop_what_does_not_fit_instead_of_failing() {
        let plain = HeaderMap::new();
        let mode = BodyMode::Retain;
        assert_eq!(mode.limit(&plain), BODY_LIMIT);
        let small = mode
            .body(200, &plain, Bytes::from_static(b"ok"), 2)
            .unwrap();
        assert_eq!((small.body.as_ref(), small.unavailable), (&b"ok"[..], None));

        let over = mode
            .body(
                200,
                &plain,
                Bytes::from(vec![b'x'; BODY_LIMIT]),
                BODY_LIMIT as u64 + 1,
            )
            .unwrap();
        assert!(over.body.is_empty());
        assert!(over.unavailable.unwrap().contains("retention limit"));

        let mut gzip = HeaderMap::new();
        gzip.insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(&vec![b'x'; BODY_LIMIT + 1]).unwrap();
        let large = Bytes::from(encoder.finish().unwrap());
        let decoded = mode
            .body(200, &gzip, large.clone(), large.len() as u64)
            .unwrap();
        assert!(decoded.body.is_empty());
        assert!(decoded.unavailable.unwrap().contains("body limit"));
        // Native body checks still report decoding errors.
        assert!(
            BodyMode::Keep
                .body(200, &gzip, large.clone(), large.len() as u64)
                .is_err()
        );
    }
}

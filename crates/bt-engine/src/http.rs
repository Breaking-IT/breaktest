//! The HTTP client of one virtual user: its own connections and cookies, like a browser.
//!
//! Everything here runs on one worker thread, so nothing is locked. HTTP/2 is used when the
//! server offers it through ALPN, HTTP/1.1 otherwise.

use crate::lean::{Buffers, Failure, LeanConn};
use crate::lean_h2::LeanH2;
use crate::settings::{Challenge, Credentials, HttpSettings};
use bt_plan::model::AuthMechanism;
use bytes::{Bytes, BytesMut};
use http::header::{ACCEPT_ENCODING, CONTENT_ENCODING, COOKIE, HOST, LOCATION, SET_COOKIE};
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request};
use http_body_util::{BodyExt, Full};
use hyper::client::conn::{http1, http2};
use hyper_util::rt::TokioIo;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use url::Url;

mod content_encoding;
mod event_stream;
mod ntlm_auth;
pub(crate) use content_encoding::BODY_LIMIT;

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

/// TLS settings shared by all users. Sessions are not resumed across users: every new
/// connection is a full handshake.
pub struct Tls {
    config: Arc<rustls::ClientConfig>,
    /// The same settings offering only HTTP/1.1, for the lean connection.
    http11: Arc<rustls::ClientConfig>,
    /// Offering only HTTP/2.
    http2: Arc<rustls::ClientConfig>,
    /// The same settings for QUIC, offering HTTP/3.
    quic: quinn::ClientConfig,
    versions: Versions,
    verifier: Arc<dyn rustls::client::danger::ServerCertVerifier>,
    client_auth: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Versions {
    Auto,
    Http11,
    Http2,
    Http3,
}

impl Tls {
    /// `client` is the certificate chain and key this client presents when a server asks.
    pub fn new(
        versions: Versions,
        insecure: bool,
        client: Option<(
            Vec<CertificateDer<'static>>,
            rustls::pki_types::PrivateKeyDer<'static>,
        )>,
    ) -> Result<Tls, String> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let builder = rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .expect("tls versions");
        let verifier: Arc<dyn rustls::client::danger::ServerCertVerifier> = if insecure {
            Arc::new(NoVerify(provider.clone()))
        } else {
            let mut roots = rustls::RootCertStore::empty();
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            rustls::client::WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
                .build()
                .map_err(|e| format!("cannot build TLS verifier: {e}"))?
        };
        let verified = builder
            .dangerous()
            .with_custom_certificate_verifier(verifier.clone());
        let client_auth = client.is_some();
        let mut config = match client {
            Some((chain, key)) => verified
                .with_client_auth_cert(chain, key)
                .map_err(|e| format!("the client certificate cannot be used: {e}"))?,
            None => verified.with_no_client_auth(),
        };
        config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        config.resumption = rustls::client::Resumption::disabled();
        let mut http11 = config.clone();
        http11.alpn_protocols = vec![b"http/1.1".to_vec()];
        let mut http2 = config.clone();
        http2.alpn_protocols = vec![b"h2".to_vec()];
        let mut http3 = config.clone();
        http3.alpn_protocols = vec![b"h3".to_vec()];
        let quic = quinn::ClientConfig::new(Arc::new(
            quinn::crypto::rustls::QuicClientConfig::try_from(http3).expect("TLS 1.3 is enabled"),
        ));
        Ok(Tls {
            config: Arc::new(config),
            http11: Arc::new(http11),
            http2: Arc::new(http2),
            quic,
            versions,
            verifier,
            client_auth,
        })
    }
}

#[derive(Debug)]
struct NoVerify(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for NoVerify {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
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

/// The TLS identity belongs to the physical connection, not a pooled hostname alias.
struct H2Authority {
    host: Box<str>,
    certificates: Vec<CertificateDer<'static>>,
}

impl H2Authority {
    fn covers(&self, tls: &Tls, host: &str) -> bool {
        let Ok(name) = ServerName::try_from(host) else {
            return false;
        };
        let Some((leaf, chain)) = self.certificates.split_first() else {
            return false;
        };
        // Even --insecure must not authorize unrelated names on a shared connection.
        let Ok(parsed) = rustls::server::ParsedCertificate::try_from(leaf) else {
            return false;
        };
        rustls::client::verify_server_name(&parsed, &name).is_ok()
            && tls
                .verifier
                .verify_server_cert(leaf, chain, &name, &[], UnixTime::now())
                .is_ok()
    }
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
    pub encoded_bytes: u64,
    pub decoded_bytes: Option<u64>,
    pub compression: Option<String>,
}

impl ResponseStats {
    fn finish_wait(&mut self) {
        let setup = self.connection.dns_ms.unwrap_or(0.0)
            + self.connection.connection_ms.unwrap_or(0.0)
            + self.connection.ssl_ms.unwrap_or(0.0);
        self.wait_ms = (self.ttfb_ms - setup - self.gap_ms).max(0.0);
    }

    fn sending(&mut self, elapsed: Duration) {
        let setup = self.connection.dns_ms.unwrap_or(0.0)
            + self.connection.connection_ms.unwrap_or(0.0)
            + self.connection.ssl_ms.unwrap_or(0.0);
        self.gap_ms = (elapsed.as_secs_f64() * 1000.0 - setup).max(0.0);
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
        body: &Bytes,
        complete: bool,
    ) {
        self.total_ms = elapsed.as_secs_f64() * 1000.0;
        self.ttfb_ms = latency.as_secs_f64() * 1000.0;
        self.finish_wait();
        self.receive_ms = (self.total_ms - self.ttfb_ms).max(0.0);
        self.encoded_bytes = encoded;
        self.decoded_bytes = complete.then_some(body.len() as u64);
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
    Lean2(Box<Lean2>),
    H1(http1::SendRequest<Full<Bytes>>),
    H2(http2::SendRequest<Full<Bytes>>),
}

/// A lean HTTP/2 connection. It serves one request at a time, so it is taken out of the
/// pool while in use and always put back under the origin it was opened for; other names
/// it was verified for (connection coalescing) borrow it from there.
struct Lean2 {
    conn: LeanH2,
    home: Origin,
    aliases: Vec<Origin>,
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

struct Cookie {
    name: String,
    value: String,
    domain: String,
    host_only: bool,
    path: String,
    secure: bool,
}

/// What the connections of one worker thread share: resolved names, which servers speak
/// HTTP/2, and the read buffers.
#[derive(Default)]
pub struct Net {
    names: RefCell<HashMap<(Box<str>, u16), SocketAddr>>,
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
    net: Dns,
    idle: RefCell<HashMap<Origin, Pool>>,
    /// Origins that rejected coalescing stay on dedicated connections for this user.
    dedicated: RefCell<HashSet<Origin>>,
    cookies: RefCell<Vec<Cookie>>,
    use_cookies: bool,
    connect_timeout: Duration,
    settings: Arc<HttpSettings>,
    /// Digest challenges this user has seen, by server.
    challenges: RefCell<HashMap<String, Challenge>>,
    /// Keep the request and response heads of every exchange (validation runs).
    pub capture: std::cell::Cell<bool>,
}

pub struct Prepared {
    pub header_names: Option<Arc<HashMap<HeaderName, String>>>,
    pub route: Option<Arc<HttpSettings>>,
    pub response_timeout: Duration,
    /// Accumulated queue time, including redirects, excluded from sample timing.
    pub queued: std::cell::Cell<Duration>,
    pub method: Method,
    pub url: Url,
    pub headers: Vec<(HeaderName, HeaderValue)>,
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

#[derive(Clone, Copy)]
pub enum BodyMode {
    Discard,
    Keep,
    OnError,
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
        matches!(self, Self::Keep | Self::Diagnostics)
            || matches!(self, Self::OnError) && status >= 400
    }

    /// Most wire bytes of the body to keep.
    pub fn limit(self) -> usize {
        if matches!(self, Self::Diagnostics) {
            DIAGNOSTIC_LIMIT
        } else {
            BODY_LIMIT
        }
    }

    /// The decoded body and, for [`BodyMode::Diagnostics`], the undecoded start of it.
    fn body(
        self,
        status: u16,
        headers: &HeaderMap,
        bytes: Bytes,
    ) -> Result<(Bytes, Bytes), String> {
        match self {
            _ if !self.keeps(status) => Ok((Bytes::new(), Bytes::new())),
            Self::Diagnostics => Ok((Bytes::new(), bytes)),
            _ => Ok((decode(headers, bytes)?, Bytes::new())),
        }
    }
}

/// Decodes as much of a body's start as its content codings allow, up to `limit` bytes. A
/// cut-off or damaged stream gives what decoded before the damage.
pub fn diagnostic_text(headers: &HeaderMap, raw: &[u8], limit: usize) -> Bytes {
    let encodings: Vec<String> = headers
        .get_all(CONTENT_ENCODING)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| {
            v.split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .collect::<Vec<_>>()
        })
        .collect();
    let mut body = Bytes::copy_from_slice(
        &raw[..raw.len().min(
            if encodings.iter().all(|e| e.is_empty() || e == "identity") {
                limit
            } else {
                raw.len()
            },
        )],
    );
    for encoding in encodings.iter().rev() {
        body = content_encoding::decode_prefix(encoding, &body, limit);
    }
    body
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
    pub(crate) fn websocket_tls(&self) -> tokio_rustls::TlsConnector {
        self.tls.http11.clone().into()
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
            net: dns,
            idle: RefCell::new(HashMap::new()),
            dedicated: RefCell::new(HashSet::new()),
            cookies: RefCell::new(Vec::new()),
            use_cookies,
            connect_timeout,
            settings,
            challenges: RefCell::new(HashMap::new()),
            capture: std::cell::Cell::new(false),
        }
    }

    /// Become a new user: no connections, no cookies.
    pub fn reset(&self) {
        self.idle.borrow_mut().clear();
        self.dedicated.borrow_mut().clear();
        self.cookies.borrow_mut().clear();
        self.challenges.borrow_mut().clear();
    }

    /// Sends a request and reads the whole response, following redirects when asked.
    /// `request` is left as it was last sent, so after a redirect it holds the final URL.
    pub async fn send(
        &self,
        request: &mut Prepared,
        mode: BodyMode,
        follow: bool,
    ) -> Result<Response, String> {
        let started = Instant::now();
        let mut connect = None;
        let mut sent = 0;
        let mut received = 0;
        let mut elapsed = Duration::ZERO;
        let mut first_started = None;
        let mut challenged = false;
        for _ in 0..10 {
            let mut response = self.once(request, mode, started).await?;
            elapsed += response.elapsed;
            first_started =
                first_started.or(response.stats.as_ref().and_then(|stats| stats.started));
            // A server that asks for Digest credentials gets them on a second try.
            if response.status == 401
                && !challenged
                && request
                    .credentials
                    .as_ref()
                    .is_some_and(|c| c.mechanism == AuthMechanism::Digest)
            {
                let challenge = response
                    .headers
                    .get_all("www-authenticate")
                    .iter()
                    .filter_map(|v| v.to_str().ok())
                    .find_map(Challenge::parse);
                if let Some(challenge) = challenge {
                    challenged = true;
                    sent += response.sent;
                    received += response.received;
                    connect = connect.or(response.connect);
                    self.challenges
                        .borrow_mut()
                        .insert(request.url.authority().to_owned(), challenge);
                    continue;
                }
            }
            connect = connect.or(response.connect);
            sent += response.sent;
            received += response.received;
            let redirect = matches!(response.status, 301 | 302 | 303 | 307 | 308);
            let location = response
                .headers
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|l| request.url.join(l).ok());
            match location {
                Some(next) if follow && redirect => {
                    if matches!(response.status, 301..=303)
                        && request.method != Method::GET
                        && request.method != Method::HEAD
                    {
                        request.method = Method::GET;
                        request.body = Bytes::new();
                        request.headers.retain(|(name, _)| {
                            name != http::header::CONTENT_TYPE
                                && name != http::header::CONTENT_LENGTH
                        });
                    }
                    if request.credentials.as_ref().is_some_and(|c| {
                        c.mechanism == AuthMechanism::Ntlm
                            && (next.origin() != request.url.origin()
                                || !next.as_str().starts_with(&c.prefix))
                    }) {
                        request.credentials = None;
                        request
                            .headers
                            .retain(|(name, _)| name != http::header::AUTHORIZATION);
                    }
                    request.url = next;
                }
                _ => {
                    response.elapsed = elapsed;
                    if let Some(stats) = response.stats.as_mut() {
                        stats.started = first_started;
                        stats.prior_ms = (elapsed.as_secs_f64() * 1000.0 - stats.total_ms).max(0.0);
                        stats.total_ms = elapsed.as_secs_f64() * 1000.0;
                    }
                    response.connect = connect;
                    response.sent = sent;
                    response.received = received;
                    return Ok(response);
                }
            }
        }
        Err("more than 10 redirects".into())
    }

    async fn once(
        &self,
        request: &Prepared,
        mode: BodyMode,
        started: Instant,
    ) -> Result<Response, String> {
        let settings = request.route.as_deref().unwrap_or(&self.settings);
        let ntlm = request.credentials.as_ref().filter(|c| {
            c.mechanism == AuthMechanism::Ntlm
                && !request
                    .headers
                    .iter()
                    .any(|(k, _)| k == http::header::AUTHORIZATION)
        });
        let mut version = request.version.unwrap_or(self.tls.versions);
        if ntlm.is_some() {
            if !matches!(version, Versions::Auto | Versions::Http11) {
                return Err("NTLM requires HTTP/1.1. Set HTTP version to auto or 1.1.".into());
            }
            version = Versions::Http11;
        }
        let origin = Origin {
            ntlm: ntlm.cloned().map(Arc::new),
            https: match request.url.scheme() {
                "https" => true,
                "http" => false,
                other => return Err(format!("unsupported URL scheme `{other}`")),
            },
            host: request.url.host_str().ok_or("the URL has no host")?.into(),
            port: request.url.port_or_known_default().unwrap_or(80),
            version,
            route: request
                .route
                .as_ref()
                .map_or(0, |r| Arc::as_ptr(r) as usize),
        };
        let gate = if settings.max_connections_per_host.is_some() {
            let mut pools = self.idle.borrow_mut();
            let pool = pools.entry(origin.clone()).or_default();
            if pool.multiplexed {
                None
            } else {
                Some(
                    pool.gate
                        .get_or_insert_with(|| Arc::new(tokio::sync::Semaphore::new(1)))
                        .clone(),
                )
            }
        } else {
            None
        };
        let mut permit = match gate {
            Some(gate) => {
                let waiting = Instant::now();
                let permit = gate
                    .acquire_owned()
                    .await
                    .map_err(|_| "connection pool closed")?;
                request.queued.set(request.queued.get() + waiting.elapsed());
                Some(permit)
            }
            None => None,
        };
        let remaining = request
            .response_timeout
            .saturating_sub(started.elapsed().saturating_sub(request.queued.get()));
        tokio::time::timeout(remaining, async {
            let mut prior = Duration::ZERO;
            // A kept-alive connection can have been closed by the server; retry once on a new one.
            let mut attempt = 0;
            let mut force_dedicated = false;
            loop {
                attempt += 1;
                let connect_timeout = request.connect_timeout.unwrap_or(self.connect_timeout);
                let (mut conn, connect) = if let Some(result) = self
                    .advertised_h3(&origin, settings, connect_timeout.min(remaining / 2))
                    .await
                {
                    result
                } else {
                    let pooled = if force_dedicated {
                        force_dedicated = false;
                        None
                    } else {
                        match self.checkout(&origin) {
                            Some(conn) => Some(conn),
                            None => self.coalesce(&origin, settings, connect_timeout).await,
                        }
                    };
                    match pooled {
                        Some(conn) => (conn, None),
                        None => {
                            let conn = tokio::time::timeout(
                                connect_timeout,
                                self.connect(&origin, settings),
                            )
                            .await
                            .map_err(|_| {
                                format!("connect to {}:{} timed out", origin.host, origin.port)
                            })??;
                            let elapsed = conn.started.elapsed();
                            (conn, Some(elapsed))
                        }
                    }
                };
                let mut begin = if connect.is_some() {
                    conn.started
                } else {
                    Instant::now()
                };
                let mut reused = connect.is_none();
                let mut stats = ResponseStats {
                    connection: if self.capture.get() {
                        conn.info.clone()
                    } else {
                        ConnectionInfo::default()
                    },
                    reused,
                    ..Default::default()
                };
                if reused {
                    stats.connection.dns_ms = None;
                    stats.connection.connection_ms = None;
                    stats.connection.ssl_ms = None;
                }
                if !reused
                    && (settings.max_connections_per_host.is_some()
                        || matches!(conn.transport, Transport::H3(_)))
                {
                    let multiplexed =
                        matches!(&conn.transport, Transport::H2(_) | Transport::H3(_));
                    let mut pools = self.idle.borrow_mut();
                    let pool = pools.entry(origin.clone()).or_default();
                    if !pool.negotiated {
                        pool.negotiated = true;
                        if !multiplexed {
                            if let Some(gate) = &pool.gate {
                                gate.add_permits(
                                    settings
                                        .max_connections_per_host
                                        .unwrap_or(6)
                                        .saturating_sub(1),
                                );
                            }
                        }
                    }
                    pool.multiplexed = multiplexed;
                    match &conn.transport {
                        Transport::H2(sender) => {
                            pool.connections.push(Conn {
                                transport: Transport::H2(sender.clone()),
                                info: conn.info.clone(),
                                started: conn.started,
                                h2_authority: conn.h2_authority.clone(),
                            });
                            reused = true;
                        }
                        Transport::H3(sender) => {
                            pool.connections.push(Conn {
                                transport: Transport::H3(sender.clone()),
                                info: conn.info.clone(),
                                started: conn.started,
                                h2_authority: conn.h2_authority.clone(),
                            });
                            reused = true;
                        }
                        _ => {}
                    }
                }
                if matches!(&conn.transport, Transport::H2(_) | Transport::H3(_)) {
                    drop(permit.take());
                }
                if let Transport::H3(sender) = &mut conn.transport {
                    match self
                        .exchange_h3(sender, request, mode, connect.map(|_| begin), stats)
                        .await
                    {
                        Ok(mut response) => {
                            self.note_alt_svc(&origin, &response.headers);
                            if self.use_cookies {
                                self.store_cookies(&origin, request.url.path(), &response.headers);
                            }
                            response.connect = connect;
                            response.elapsed += prior;
                            self.checkin(origin, conn, reused);
                            return Ok(response);
                        }
                        Err(_) if connect.is_none() && attempt == 1 => {
                            prior += begin.elapsed();
                            // The connection died while idle: forget it and open a new one.
                            if let Some(conns) = self.idle.borrow_mut().get_mut(&origin) {
                                conns
                                    .connections
                                    .retain(|c| !matches!(&c.transport, Transport::H3(_)));
                            }
                            continue;
                        }
                        Err(message) => return Err(message),
                    }
                }
                if let Transport::Lean2(lean) = &mut conn.transport {
                    let mut headers = self.headers(request, &origin, false, true)?;
                    // Connection-specific fields have no meaning in HTTP/2 (RFC 9113 8.2.2).
                    for name in [
                        http::header::CONNECTION,
                        HeaderName::from_static("keep-alive"),
                        HeaderName::from_static("proxy-connection"),
                        http::header::TRANSFER_ENCODING,
                        http::header::UPGRADE,
                    ] {
                        headers.remove(name);
                    }
                    if headers
                        .get(http::header::TE)
                        .is_some_and(|te| te != "trailers")
                    {
                        headers.remove(http::header::TE);
                    }
                    if !headers.contains_key(http::header::CONTENT_LENGTH)
                        && (!request.body.is_empty()
                            || matches!(request.method, Method::POST | Method::PUT | Method::PATCH))
                    {
                        headers.insert(
                            http::header::CONTENT_LENGTH,
                            HeaderValue::from(request.body.len()),
                        );
                    }
                    let pseudo = [
                        (":method", request.method.as_str()),
                        (":scheme", request.url.scheme()),
                        (
                            ":authority",
                            &request.url[url::Position::BeforeHost..url::Position::AfterPort],
                        ),
                        (
                            ":path",
                            &request.url[url::Position::BeforePath..url::Position::AfterQuery],
                        ),
                    ];
                    if connect.is_none() {
                        begin = Instant::now();
                    }
                    stats.started = Some(begin);
                    stats.sending(begin.elapsed());
                    match lean
                        .conn
                        .exchange(&self.net.buffers, pseudo, &headers, &request.body, mode)
                        .await
                    {
                        Ok(reply) => {
                            if reply.status == 421
                                && conn
                                    .h2_authority
                                    .as_ref()
                                    .is_some_and(|authority| authority.host != origin.host)
                            {
                                // Misdirected on a shared connection: retry once on a dedicated one,
                                // as 421 permits even for a non-idempotent request (RFC 9110).
                                self.dedicated.borrow_mut().insert(origin.clone());
                                lean.aliases.retain(|alias| alias != &origin);
                                prior += begin.elapsed();
                                self.checkin(origin.clone(), conn, reused);
                                force_dedicated = true;
                                continue;
                            }
                            let received_in = reply.last_byte.saturating_duration_since(begin);
                            if self.use_cookies {
                                self.store_cookies(&origin, request.url.path(), &reply.headers);
                            }
                            let latency = reply.first_byte.saturating_duration_since(begin);
                            let want_body = mode.keeps(reply.status);
                            let encoded = reply.body_bytes;
                            let complete = want_body && encoded == reply.body.len() as u64;
                            let (body, diagnostic) =
                                mode.body(reply.status, &reply.headers, Bytes::from(reply.body))?;
                            if self.capture.get() {
                                stats.finish(
                                    received_in,
                                    latency,
                                    &reply.headers,
                                    encoded,
                                    &body,
                                    complete,
                                );
                            }
                            self.note_alt_svc(&origin, &reply.headers);
                            let wire = self.capture.get().then(|| Wire {
                                protocol: "HTTP/2",
                                request: fields(&pseudo, &headers),
                                response: fields(
                                    &[(":status", &reply.status.to_string())],
                                    &reply.headers,
                                ),
                            });
                            self.checkin(origin, conn, reused);
                            return Ok(Response {
                                elapsed: prior + received_in,
                                stats: self.capture.get().then_some(stats),
                                status: reply.status,
                                headers: reply.headers,
                                body,
                                diagnostic,
                                latency,
                                connect,
                                sent: reply.sent,
                                received: reply.received,
                                http2: true,
                                http3: false,
                                wire,
                            });
                        }
                        Err(Failure::Stale) if attempt == 1 => {
                            prior += begin.elapsed();
                            continue;
                        }
                        Err(Failure::Stale) => {
                            return Err("the server closed the connection".into());
                        }
                        Err(Failure::Error(message)) => return Err(message),
                    }
                }
                if let Transport::Lean(lean) = &mut conn.transport {
                    let mut headers = self.headers(request, &origin, true, true)?;
                    if ntlm.is_some() {
                        headers.remove(http::header::CONNECTION);
                    }
                    let mut head =
                        Self::http11_head(request, &origin, settings, &headers, request.body.len());
                    let capture = self.capture.get();
                    if connect.is_none() {
                        begin = Instant::now();
                    }
                    stats.started = Some(begin);
                    stats.sending(begin.elapsed());
                    match lean
                        .exchange(
                            &self.net.buffers,
                            &head,
                            &request.body,
                            request.method == Method::HEAD,
                            mode,
                            capture,
                        )
                        .await
                    {
                        Ok(mut reply) => {
                            if let Some(credentials) = ntlm
                                && reply.status == 401
                                && ntlm_auth::offered(&reply.headers)
                            {
                                // The bare 401 may close its socket. Only Types 1, 2 and 3
                                // are tied to the same physical connection.
                                if lean.closed {
                                    let fresh = tokio::time::timeout(
                                        connect_timeout,
                                        self.connect(&origin, settings),
                                    )
                                    .await
                                    .map_err(|_| "NTLM reconnect timed out")??;
                                    let Transport::Lean(socket) = fresh.transport else {
                                        unreachable!("NTLM requires HTTP/1.1")
                                    };
                                    *lean = socket;
                                    conn.info = fresh.info;
                                }
                                (reply, head) = self
                                    .ntlm_handshake(
                                        request,
                                        &origin,
                                        settings,
                                        lean,
                                        mode,
                                        credentials,
                                        reply,
                                    )
                                    .await?;
                            }
                            let received_in = reply.last_byte.saturating_duration_since(begin);
                            if self.use_cookies {
                                self.store_cookies(&origin, request.url.path(), &reply.headers);
                            }
                            let latency = reply.first_byte.saturating_duration_since(begin);
                            let want_body = mode.keeps(reply.status);
                            let encoded = reply.body_bytes;
                            let complete = want_body && encoded == reply.body.len() as u64;
                            let (body, diagnostic) =
                                mode.body(reply.status, &reply.headers, Bytes::from(reply.body))?;
                            if self.capture.get() {
                                stats.finish(
                                    received_in,
                                    latency,
                                    &reply.headers,
                                    encoded,
                                    &body,
                                    complete,
                                );
                            }
                            self.note_alt_svc(&origin, &reply.headers);
                            if !request.keep_alive || (ntlm.is_some() && reply.status == 401) {
                                lean.closed = true;
                            }
                            let (status, headers, sent, received) =
                                (reply.status, reply.headers, reply.sent, reply.received);
                            self.checkin(origin, conn, reused);
                            let wire = reply.head.map(|response| Wire {
                                protocol: "HTTP/1.1",
                                request: String::from_utf8_lossy(&head).into_owned(),
                                response,
                            });
                            return Ok(Response {
                                elapsed: prior + received_in,
                                stats: self.capture.get().then_some(stats),
                                status,
                                headers,
                                body,
                                diagnostic,
                                latency,
                                connect,
                                sent,
                                received,
                                http2: false,
                                http3: false,
                                wire,
                            });
                        }
                        Err(Failure::Stale) if attempt == 1 => {
                            prior += begin.elapsed();
                            continue;
                        }
                        Err(Failure::Stale) => {
                            return Err("the server closed the connection".into());
                        }
                        Err(Failure::Error(message)) => return Err(message),
                    }
                }
                let (built, sent) = self.build(
                    request,
                    &origin,
                    matches!(&conn.transport, Transport::H2(_)),
                )?;
                let sent_headers = if self.capture.get() {
                    built.headers().clone()
                } else {
                    HeaderMap::new()
                };
                if connect.is_none() {
                    begin = Instant::now();
                }
                stats.started = Some(begin);
                stats.sending(begin.elapsed());
                let result = match &mut conn.transport {
                    Transport::Lean(_) | Transport::Lean2(_) | Transport::H3(_) => {
                        unreachable!("handled above")
                    }
                    Transport::H1(sender) => match sender.ready().await {
                        Ok(()) => sender.send_request(built).await,
                        Err(e) => Err(e),
                    },
                    Transport::H2(sender) => sender.send_request(built).await,
                };
                let response = match result {
                    Ok(response) => response,
                    Err(_) if reused && attempt == 1 => {
                        prior += begin.elapsed();
                        continue;
                    }
                    Err(e) => return Err(describe(&e)),
                };
                if response.status() == http::StatusCode::MISDIRECTED_REQUEST
                    && conn
                        .h2_authority
                        .as_ref()
                        .is_some_and(|authority| authority.host != origin.host)
                {
                    // Dropping the body cancels this stream without closing the shared connection.
                    // 421 explicitly permits retrying even a non-idempotent request (RFC 9110).
                    self.dedicated.borrow_mut().insert(origin.clone());
                    if let Some(pool) = self.idle.borrow_mut().get_mut(&origin) {
                        pool.connections.retain(|c| {
                            !c.h2_authority
                                .as_ref()
                                .is_some_and(|a| a.host != origin.host)
                        });
                    }
                    prior += begin.elapsed();
                    drop(response);
                    force_dedicated = true;
                    continue;
                }
                let latency = begin.elapsed();
                let mut last_received = Instant::now();
                let (parts, mut body) = response.into_parts();
                let mut received: u64 = 20
                    + parts
                        .headers
                        .iter()
                        .map(|(k, v)| k.as_str().len() + v.len() + 4)
                        .sum::<usize>() as u64;
                let want_body = mode.keeps(parts.status.as_u16());
                let mut kept = BytesMut::new();
                let mut encoded = 0u64;
                while let Some(frame) = body.frame().await {
                    let frame = frame.map_err(|e| describe(&e))?;
                    last_received = Instant::now();
                    if let Some(data) = frame.data_ref() {
                        received += data.len() as u64;
                        encoded += data.len() as u64;
                        if want_body && kept.len() < mode.limit() {
                            kept.extend_from_slice(
                                &data[..data.len().min(mode.limit() - kept.len())],
                            );
                        }
                    }
                }
                if self.use_cookies {
                    self.store_cookies(&origin, request.url.path(), &parts.headers);
                }
                self.note_alt_svc(&origin, &parts.headers);
                let http2 = matches!(&conn.transport, Transport::H2(_));
                self.checkin(origin, conn, reused);
                let received_in = last_received.saturating_duration_since(begin);
                let complete = want_body && encoded == kept.len() as u64;
                let (body, diagnostic) =
                    mode.body(parts.status.as_u16(), &parts.headers, kept.freeze())?;
                if self.capture.get() {
                    stats.finish(
                        received_in,
                        latency,
                        &parts.headers,
                        encoded,
                        &body,
                        complete,
                    );
                }
                let wire = self.capture.get().then(|| {
                    let status = parts.status.as_u16().to_string();
                    if http2 {
                        Wire {
                            protocol: "HTTP/2",
                            request: fields(
                                &[
                                    (":method", request.method.as_str()),
                                    (":scheme", request.url.scheme()),
                                    (":authority", request.url.authority()),
                                    (":path", &request.url[url::Position::BeforePath..]),
                                ],
                                &sent_headers,
                            ),
                            response: fields(&[(":status", &status)], &parts.headers),
                        }
                    } else {
                        Wire {
                            protocol: "HTTP/1.1",
                            request: format!(
                                "{} {} HTTP/1.1\n{}",
                                request.method,
                                &request.url[url::Position::BeforePath..],
                                fields(&[], &sent_headers)
                            ),
                            response: format!(
                                "HTTP/1.1 {}\n{}",
                                parts.status,
                                fields(&[], &parts.headers)
                            ),
                        }
                    }
                });
                return Ok(Response {
                    elapsed: prior + received_in,
                    stats: self.capture.get().then_some(stats),
                    status: parts.status.as_u16(),
                    headers: parts.headers,
                    body,
                    diagnostic,
                    latency,
                    connect,
                    sent,
                    received,
                    http2,
                    http3: false,
                    wire,
                });
            }
        })
        .await
        .unwrap_or_else(|_| {
            Err(format!(
                "no complete response within {}",
                crate::metrics::human(request.response_timeout)
            ))
        })
    }

    fn checkout(&self, origin: &Origin) -> Option<Conn> {
        let mut idle = self.idle.borrow_mut();
        let conns = &mut idle.get_mut(origin)?.connections;
        loop {
            let conn = conns.last()?;
            let transport = match &conn.transport {
                Transport::H2(sender) if !sender.is_closed() => Some(Transport::H2(sender.clone())),
                Transport::H3(sender) if origin.version == Versions::Http3 => {
                    Some(Transport::H3(sender.clone()))
                }
                Transport::H1(sender) if !sender.is_closed() => return conns.pop(),
                Transport::Lean(lean) if !lean.closed => return conns.pop(),
                Transport::Lean2(lean) if !lean.conn.closed => return conns.pop(),
                _ => None,
            };
            if let Some(transport) = transport {
                return Some(Conn {
                    transport,
                    info: conn.info.clone(),
                    started: conn.started,
                    h2_authority: conn.h2_authority.clone(),
                });
            }
            conns.pop();
        }
    }

    /// Reuse a direct TLS HTTP/2 connection only when DNS and the TLS identity agree.
    async fn coalesce(
        &self,
        origin: &Origin,
        settings: &HttpSettings,
        connect_timeout: Duration,
    ) -> Option<Conn> {
        if !origin.https
            || !matches!(origin.version, Versions::Auto | Versions::Http2)
            || self.tls.client_auth
            || self.dedicated.borrow().contains(origin)
            || settings
                .proxy
                .as_ref()
                .is_some_and(|p| p.applies(&origin.host))
        {
            return None;
        }
        let shareable = |other: &Origin| {
            other.https
                && other.host != origin.host
                && other.port == origin.port
                && other.version == origin.version
                && other.route == origin.route
                && !settings
                    .proxy
                    .as_ref()
                    .is_some_and(|p| p.applies(&other.host))
        };
        // A lean connection already verified for this name is borrowed without asking again.
        if let Some(conn) = self.take_lean2(|home, _, lean| {
            shareable(home) && !lean.conn.closed && lean.aliases.contains(origin)
        }) {
            return Some(conn);
        }
        // Snapshot candidates before resolving DNS; never hold a pool borrow across an await.
        let lean: Vec<(Origin, SocketAddr, Arc<H2Authority>)> = self
            .idle
            .borrow()
            .iter()
            .filter(|(other, _)| shareable(other))
            .flat_map(|(other, pool)| pool.connections.iter().map(move |conn| (other, conn)))
            .filter_map(|(other, conn)| {
                match (&conn.transport, conn.info.destination, &conn.h2_authority) {
                    (Transport::Lean2(l), Some(peer), Some(authority)) if !l.conn.closed => {
                        Some((other.clone(), peer, authority.clone()))
                    }
                    _ => None,
                }
            })
            .collect();
        let candidates: Vec<_> = self
            .idle
            .borrow()
            .iter()
            .filter(|(other, _)| shareable(other))
            .flat_map(|(_, pool)| &pool.connections)
            .filter_map(|conn| match &conn.transport {
                Transport::H2(sender) if !sender.is_closed() => Some(Conn {
                    transport: Transport::H2(sender.clone()),
                    info: conn.info.clone(),
                    started: conn.started,
                    h2_authority: conn.h2_authority.clone(),
                }),
                _ => None,
            })
            .collect();
        if candidates.is_empty() && lean.is_empty() {
            return None;
        }
        let cached = self
            .net
            .names
            .borrow()
            .get(&(origin.host.clone(), origin.port))
            .copied();
        let addresses: Vec<_> = match settings.hosts.get(&*origin.host) {
            Some(ip) => vec![SocketAddr::new(*ip, origin.port)],
            None => match cached {
                Some(address) => vec![address],
                None => tokio::time::timeout(
                    connect_timeout,
                    tokio::net::lookup_host((&*origin.host, origin.port)),
                )
                .await
                .ok()?
                .ok()?
                .collect(),
            },
        };
        // Another request may have established or rejected an alias while DNS was pending.
        if let Some(conn) = self.checkout(origin) {
            return Some(conn);
        }
        if self.dedicated.borrow().contains(origin) {
            return None;
        }
        if let Some((_, _, authority)) = lean.iter().find(|(_, peer, authority)| {
            addresses.contains(peer) && authority.covers(&self.tls, &origin.host)
        }) {
            let authority = authority.clone();
            let conn = self.take_lean2(|home, conn, lean| {
                shareable(home)
                    && !lean.conn.closed
                    && conn
                        .h2_authority
                        .as_ref()
                        .is_some_and(|a| Arc::ptr_eq(a, &authority))
            });
            if let Some(mut conn) = conn {
                if let Transport::Lean2(lean) = &mut conn.transport {
                    lean.aliases.push(origin.clone());
                }
                return Some(conn);
            }
        }
        let conn = candidates.into_iter().find(|conn| {
            conn.info
                .destination
                .is_some_and(|peer| addresses.contains(&peer))
                && conn
                    .h2_authority
                    .as_ref()
                    .is_some_and(|authority| authority.covers(&self.tls, &origin.host))
        })?;
        let Transport::H2(sender) = &conn.transport else {
            return None;
        };
        // Cache the authorized alias so subsequent requests do not repeat DNS/certificate work.
        let mut pools = self.idle.borrow_mut();
        let pool = pools.entry(origin.clone()).or_default();
        pool.negotiated = true;
        pool.multiplexed = true;
        pool.connections.push(Conn {
            transport: Transport::H2(sender.clone()),
            info: conn.info.clone(),
            started: conn.started,
            h2_authority: conn.h2_authority.clone(),
        });
        Some(conn)
    }

    /// Takes an idle lean HTTP/2 connection out of whichever pool holds it.
    fn take_lean2(&self, wanted: impl Fn(&Origin, &Conn, &Lean2) -> bool) -> Option<Conn> {
        let mut idle = self.idle.borrow_mut();
        for (home, pool) in idle.iter_mut() {
            let found = pool.connections.iter().position(|conn| matches!(&conn.transport, Transport::Lean2(lean) if wanted(home, conn, lean)));
            if let Some(index) = found {
                return Some(pool.connections.remove(index));
            }
        }
        None
    }

    fn checkin(&self, origin: Origin, conn: Conn, reused: bool) {
        if let Transport::Lean2(lean) = &conn.transport {
            if !lean.conn.closed {
                let home = lean.home.clone();
                self.idle
                    .borrow_mut()
                    .entry(home)
                    .or_default()
                    .connections
                    .push(conn);
            }
            return;
        }
        let keep = match &conn.transport {
            Transport::H2(_) | Transport::H3(_) => !reused,
            Transport::Lean(lean) => !lean.closed,
            Transport::Lean2(_) => unreachable!("handled above"),
            Transport::H1(sender) => !sender.is_closed(),
        };
        if keep {
            self.idle
                .borrow_mut()
                .entry(origin)
                .or_default()
                .connections
                .push(conn);
        }
    }

    /// Prefer the advertised protocol even when this VU already has a warm TCP connection.
    /// Serialize just the handshake so a parallel batch can share its first QUIC session.
    async fn advertised_h3(
        &self,
        origin: &Origin,
        settings: &HttpSettings,
        timeout: Duration,
    ) -> Option<(Conn, Option<Duration>)> {
        if origin.version != Versions::Auto
            || settings
                .proxy
                .as_ref()
                .is_some_and(|p| p.applies(&origin.host))
        {
            return None;
        }
        let advertised_port = || {
            self.net
                .http3
                .borrow()
                .get(origin)
                .and_then(|(port, expires)| (Instant::now() < *expires).then_some(*port))
        };
        let port = advertised_port()?;
        let backed_off = || {
            self.net
                .h3_retry_after
                .borrow()
                .get(origin)
                .is_some_and(|(failed, until)| *failed == port && Instant::now() < *until)
        };
        let pooled = || {
            self.idle
                .borrow()
                .get(origin)?
                .connections
                .iter()
                .rev()
                .find_map(|conn| {
                    let Transport::H3(sender) = &conn.transport else {
                        return None;
                    };
                    if conn.info.destination?.port() != port {
                        return None;
                    }
                    Some(Conn {
                        transport: Transport::H3(sender.clone()),
                        info: conn.info.clone(),
                        started: conn.started,
                        h2_authority: None,
                    })
                })
        };
        if let Some(conn) = pooled() {
            return Some((conn, None));
        }
        if backed_off() {
            return None;
        }
        let lock = self
            .idle
            .borrow_mut()
            .entry(origin.clone())
            .or_default()
            .upgrade
            .get_or_insert_with(Default::default)
            .clone();
        let _guard = lock.lock().await;
        if advertised_port() != Some(port) {
            return None;
        }
        if let Some(conn) = pooled() {
            return Some((conn, None));
        }
        if backed_off() {
            return None;
        }
        // Leave time for TCP fallback on networks that silently drop UDP.
        match tokio::time::timeout(
            timeout.min(Duration::from_secs(2)),
            Box::pin(self.connect_h3(origin, port, settings)),
        )
        .await
        {
            Ok(Ok(conn)) => {
                let elapsed = conn.started.elapsed();
                Some((conn, Some(elapsed)))
            }
            _ => {
                self.net.h3_retry_after.borrow_mut().insert(
                    origin.clone(),
                    (port, Instant::now() + Duration::from_secs(60)),
                );
                None
            }
        }
    }

    async fn connect(&self, origin: &Origin, settings: &HttpSettings) -> Result<Conn, String> {
        let version = origin.version;
        let proxied = settings
            .proxy
            .as_ref()
            .is_some_and(|p| p.applies(&origin.host));
        if origin.https && !proxied && version == Versions::Http3 {
            return Box::pin(self.connect_h3(origin, origin.port, settings)).await;
        }
        let mut info = ConnectionInfo::default();
        let (tcp, started) = self.open(origin, settings, &mut info).await?;
        // Plain HTTP, and HTTPS servers known to speak HTTP/1.1, get the lean connection.
        let lean = !origin.https
            || version == Versions::Http11
            || (version == Versions::Auto && self.net.http2.borrow().get(origin) == Some(&false));
        if lean {
            let tls = if origin.https {
                let name = ServerName::try_from(origin.host.to_string())
                    .map_err(|_| format!("`{}` is not a valid server name", origin.host))?;
                Some((self.tls.http11.clone(), name))
            } else {
                None
            };
            let start = Instant::now();
            let conn = LeanConn::connect(tcp, tls, &self.net.buffers).await?;
            if origin.https {
                info.ssl_ms = Some(start.elapsed().as_secs_f64() * 1000.0);
                info.tls_version = conn.tls_version();
            }
            return Ok(Conn {
                transport: Transport::Lean(Box::new(conn)),
                info,
                started,
                h2_authority: None,
            });
        }
        // A user that never has two requests in flight gets the lean connection for HTTP/2
        // too; one that can (parallel steps, a connection limit) gets hyper's multiplexing.
        if origin.https && settings.max_connections_per_host.is_none() {
            let name = ServerName::try_from(origin.host.to_string())
                .map_err(|_| format!("`{}` is not a valid server name", origin.host))?;
            let config = if matches!(version, Versions::Http2 | Versions::Http3) {
                self.tls.http2.clone()
            } else {
                self.tls.config.clone()
            };
            let start = Instant::now();
            let conn = LeanConn::connect(tcp, Some((config, name)), &self.net.buffers).await?;
            info.ssl_ms = Some(start.elapsed().as_secs_f64() * 1000.0);
            info.tls_version = conn.tls_version();
            let http2 = conn.alpn_h2();
            self.net.http2.borrow_mut().insert(origin.clone(), http2);
            if !http2 {
                return Ok(Conn {
                    transport: Transport::Lean(Box::new(conn)),
                    info,
                    started,
                    h2_authority: None,
                });
            }
            let h2_authority = Some(Arc::new(H2Authority {
                host: origin.host.clone(),
                certificates: conn.peer_certificates(),
            }));
            let lean = Lean2 {
                conn: LeanH2::new(conn),
                home: origin.clone(),
                aliases: Vec::new(),
            };
            return Ok(Conn {
                transport: Transport::Lean2(Box::new(lean)),
                info,
                started,
                h2_authority,
            });
        }
        // hyper writes from here on: the TLS hello goes out next.
        crate::startup::byte_sent();
        let mut h2_authority = None;
        let (stream, http2): (Box<dyn Stream>, bool) = if origin.https {
            let name = ServerName::try_from(origin.host.to_string())
                .map_err(|_| format!("`{}` is not a valid server name", origin.host))?;
            let config = if matches!(version, Versions::Http2 | Versions::Http3) {
                self.tls.http2.clone()
            } else {
                self.tls.config.clone()
            };
            let start = Instant::now();
            let tls = tokio_rustls::TlsConnector::from(config)
                .connect(name, tcp)
                .await
                .map_err(|e| format!("TLS handshake with {} failed: {e}", origin.host))?;
            info.ssl_ms = Some(start.elapsed().as_secs_f64() * 1000.0);
            info.tls_version = tls.get_ref().1.protocol_version().map(|v| format!("{v:?}"));
            let http2 = tls.get_ref().1.alpn_protocol() == Some(b"h2");
            self.net.http2.borrow_mut().insert(origin.clone(), http2);
            if !http2 {
                let (tcp, session) = tls.into_inner();
                return Ok(Conn {
                    transport: Transport::Lean(Box::new(LeanConn::from_tls(tcp, session))),
                    info,
                    started,
                    h2_authority: None,
                });
            }
            h2_authority = Some(Arc::new(H2Authority {
                host: origin.host.clone(),
                certificates: tls
                    .get_ref()
                    .1
                    .peer_certificates()
                    .unwrap_or_default()
                    .to_vec(),
            }));
            (Box::new(tls), http2)
        } else {
            (Box::new(tcp), false)
        };
        let io = TokioIo::new(stream);
        if http2 {
            let (sender, connection) = http2::handshake(LocalExec, io)
                .await
                .map_err(|e| describe(&e))?;
            tokio::task::spawn_local(async move {
                let _ = connection.await;
            });
            Ok(Conn {
                transport: Transport::H2(sender),
                info,
                started,
                h2_authority,
            })
        } else {
            let (sender, connection) = http1::handshake(io).await.map_err(|e| describe(&e))?;
            tokio::task::spawn_local(async move {
                let _ = connection.await;
            });
            Ok(Conn {
                transport: Transport::H1(sender),
                info,
                started,
                h2_authority: None,
            })
        }
    }

    /// Remembers that a server offers HTTP/3, from its `Alt-Svc` header (`h3=":443"`).
    fn note_alt_svc(&self, origin: &Origin, headers: &HeaderMap) {
        if origin.version != Versions::Auto || !origin.https {
            return;
        }
        for value in headers
            .get_all("alt-svc")
            .iter()
            .filter_map(|v| v.to_str().ok())
        {
            if value.trim() == "clear" {
                self.net.http3.borrow_mut().remove(origin);
            }
            for entry in value.split(',') {
                let Some(rest) = entry.trim().strip_prefix("h3=\"") else {
                    continue;
                };
                let Some(authority) = rest.split('"').next() else {
                    continue;
                };
                // Only the same host on another port is followed; another host would need its own certificate check.
                if let Some(port) = authority
                    .strip_prefix(':')
                    .and_then(|p| p.parse::<u16>().ok())
                {
                    let max_age = rest
                        .split(';')
                        .skip(1)
                        .filter_map(|param| param.trim().split_once('='))
                        .find(|(name, _)| name.eq_ignore_ascii_case("ma"))
                        .map_or(Some(86400), |(_, value)| {
                            value.trim().trim_matches('"').parse::<u64>().ok()
                        });
                    if let Some(expires) =
                        max_age.and_then(|s| Instant::now().checked_add(Duration::from_secs(s)))
                    {
                        self.net
                            .http3
                            .borrow_mut()
                            .insert(origin.clone(), (port, expires));
                    }
                }
            }
        }
    }

    async fn connect_h3(
        &self,
        origin: &Origin,
        port: u16,
        settings: &HttpSettings,
    ) -> Result<Conn, String> {
        // QUIC gets no "connection refused": an address nobody listens on just stays silent.
        // So each address but the last gets a short time to answer, and the one that does is
        // remembered. `localhost` is the usual case: IPv6 first, server on IPv4 only.
        let mut info = ConnectionInfo::default();
        let dns_start = Instant::now();
        let key = (origin.host.clone(), port);
        let cached = self.net.names.borrow().get(&key).copied();
        let candidates: Vec<SocketAddr> = match cached {
            _ if settings.hosts.contains_key(&*origin.host) => {
                vec![SocketAddr::new(settings.hosts[&*origin.host], port)]
            }
            Some(address) => vec![address],
            None => tokio::net::lookup_host((&*origin.host, port))
                .await
                .map_err(|e| format!("cannot resolve {}: {e}", origin.host))?
                .collect(),
        };
        let resolving = cached.is_none()
            && origin.host.parse::<std::net::IpAddr>().is_err()
            && !settings.hosts.contains_key(&*origin.host);
        info.dns_ms = resolving.then(|| dns_start.elapsed().as_secs_f64() * 1000.0);
        let start = Instant::now();
        let started = if resolving { dns_start } else { start };
        let mut connection = Err(format!("{} has no address", origin.host));
        for (index, address) in candidates.iter().enumerate() {
            let local: SocketAddr = match settings.source {
                Some(ip) => SocketAddr::new(ip, 0),
                None if address.is_ipv6() => "[::]:0".parse().unwrap(),
                None => "0.0.0.0:0".parse().unwrap(),
            };
            let existing = self.net.quic.borrow().get(&local).cloned();
            let endpoint = match existing {
                Some(endpoint) => endpoint,
                None => {
                    let endpoint = quinn::Endpoint::client(local)
                        .map_err(|e| format!("cannot open a UDP socket for HTTP/3: {e}"))?;
                    self.net.quic.borrow_mut().insert(local, endpoint.clone());
                    endpoint
                }
            };
            info.source = endpoint.local_addr().ok();
            let connecting = endpoint
                .connect_with(self.tls.quic.clone(), *address, &origin.host)
                .map_err(|e| format!("cannot start HTTP/3 to {}: {e}", origin.host))?;
            crate::startup::byte_sent();
            let last = index + 1 == candidates.len();
            let patience = if last {
                self.connect_timeout
            } else {
                std::time::Duration::from_millis(400)
            };
            connection = match tokio::time::timeout(patience, connecting).await {
                Ok(Ok(connection)) => Ok(connection),
                Ok(Err(e)) => Err(format!(
                    "HTTP/3 connection to {}:{port} ({address}) failed: {e}",
                    origin.host
                )),
                Err(_) => Err(format!(
                    "HTTP/3 connection to {}:{port} ({address}) got no answer",
                    origin.host
                )),
            };
            if connection.is_ok() {
                self.net.names.borrow_mut().insert(key.clone(), *address);
                break;
            }
        }
        let connection = connection?;
        info.connection_ms = Some(start.elapsed().as_secs_f64() * 1000.0);
        // QUIC integrates TLS into connection establishment; no separate SSL phase.
        info.tls_version = Some("TLSv1_3".into());
        info.destination = Some(connection.remote_address());
        if let Some(local) = info.source.as_mut() {
            // Quinn may report no local IP on a client wildcard socket. Ask the OS
            // which interface routes to this peer, without sending any packets.
            let ip = connection.local_ip().or_else(|| {
                let route = std::net::UdpSocket::bind(SocketAddr::new(local.ip(), 0)).ok()?;
                route.connect(connection.remote_address()).ok()?;
                Some(route.local_addr().ok()?.ip())
            });
            if let Some(ip) = ip {
                local.set_ip(ip);
            }
            if local.ip().is_unspecified() {
                info.source = None;
            }
        }
        let (mut driver, sender) = h3::client::new(h3_quinn::Connection::new(connection))
            .await
            .map_err(|e| format!("HTTP/3 set-up with {} failed: {e}", origin.host))?;
        tokio::task::spawn_local(async move {
            let _ = std::future::poll_fn(|cx| driver.poll_close(cx)).await;
        });
        Ok(Conn {
            transport: Transport::H3(sender),
            info,
            started,
            h2_authority: None,
        })
    }

    async fn exchange_h3(
        &self,
        sender: &mut H3Sender,
        request: &Prepared,
        mode: BodyMode,
        begin: Option<Instant>,
        mut stats: ResponseStats,
    ) -> Result<Response, String> {
        use bytes::Buf;
        let origin = Origin {
            ntlm: None,
            https: true,
            host: request.url.host_str().unwrap_or("").into(),
            port: request.url.port_or_known_default().unwrap_or(443),
            version: request.version.unwrap_or(self.tls.versions),
            route: request
                .route
                .as_ref()
                .map_or(0, |r| Arc::as_ptr(r) as usize),
        };
        let headers = self.headers(request, &origin, false, true)?;
        let mut sent =
            (request.method.as_str().len() + request.url.path().len() + 12 + request.body.len())
                as u64
                + headers
                    .iter()
                    .map(|(k, v)| k.as_str().len() + v.len() + 4)
                    .sum::<usize>() as u64;
        let mut built = Request::builder()
            .method(request.method.clone())
            .uri(request.url.as_str());
        let sent_headers = if self.capture.get() {
            headers.clone()
        } else {
            HeaderMap::new()
        };
        *built.headers_mut().ok_or("invalid request")? = headers;
        let built = built
            .body(())
            .map_err(|e| format!("invalid request: {e}"))?;
        let begin = begin.unwrap_or_else(Instant::now);
        stats.started = Some(begin);
        stats.sending(begin.elapsed());
        let mut stream = sender
            .send_request(built)
            .await
            .map_err(|e| format!("HTTP/3 request failed: {e}"))?;
        if !request.body.is_empty() {
            stream
                .send_data(request.body.clone())
                .await
                .map_err(|e| format!("HTTP/3 request failed: {e}"))?;
        }
        stream
            .finish()
            .await
            .map_err(|e| format!("HTTP/3 request failed: {e}"))?;
        let response = stream
            .recv_response()
            .await
            .map_err(|e| format!("HTTP/3 response failed: {e}"))?;
        let latency = begin.elapsed();
        let (parts, ()) = response.into_parts();
        let mut received: u64 = 20
            + parts
                .headers
                .iter()
                .map(|(k, v)| k.as_str().len() + v.len() + 4)
                .sum::<usize>() as u64;
        let want_body = mode.keeps(parts.status.as_u16());
        let mut kept = BytesMut::new();
        let mut encoded = 0u64;
        while let Some(mut chunk) = stream
            .recv_data()
            .await
            .map_err(|e| format!("HTTP/3 response failed: {e}"))?
        {
            received += chunk.remaining() as u64;
            encoded += chunk.remaining() as u64;
            while chunk.has_remaining() {
                let piece = chunk.chunk();
                let length = piece.len();
                if want_body && kept.len() < mode.limit() {
                    kept.extend_from_slice(&piece[..piece.len().min(mode.limit() - kept.len())]);
                }
                chunk.advance(length);
            }
        }
        sent += 0;
        let received_in = begin.elapsed();
        let complete = want_body && encoded == kept.len() as u64;
        let (body, diagnostic) = mode.body(parts.status.as_u16(), &parts.headers, kept.freeze())?;
        if self.capture.get() {
            stats.finish(
                received_in,
                latency,
                &parts.headers,
                encoded,
                &body,
                complete,
            );
        }
        let wire = self.capture.get().then(|| {
            let status = parts.status.as_u16().to_string();
            Wire {
                protocol: "HTTP/3",
                request: fields(
                    &[
                        (":method", request.method.as_str()),
                        (":scheme", "https"),
                        (":authority", request.url.authority()),
                        (":path", &request.url[url::Position::BeforePath..]),
                    ],
                    &sent_headers,
                ),
                response: fields(&[(":status", &status)], &parts.headers),
            }
        });
        Ok(Response {
            elapsed: received_in,
            stats: self.capture.get().then_some(stats),
            status: parts.status.as_u16(),
            headers: parts.headers,
            body,
            diagnostic,
            latency,
            connect: None,
            sent,
            received,
            http2: false,
            http3: true,
            wire,
        })
    }

    /// Opens a TCP connection. A name can have several addresses (`localhost` is often both
    /// IPv6 and IPv4); they are tried in order and the one that answers is remembered.
    async fn open(
        &self,
        origin: &Origin,
        settings: &HttpSettings,
        info: &mut ConnectionInfo,
    ) -> Result<(TcpStream, Instant), String> {
        // Through a proxy the connection goes to the proxy; for HTTPS it is then asked to
        // open a tunnel to the server.
        let proxy = settings.proxy.as_ref().filter(|p| p.applies(&origin.host));
        let (host, port): (&str, u16) = match proxy {
            Some(proxy) => (&proxy.host, proxy.port),
            None => (&origin.host, origin.port),
        };
        let dns_start = Instant::now();
        let key: (Box<str>, u16) = (host.into(), port);
        let cached = self.net.names.borrow().get(&key).copied();
        let candidates: Vec<SocketAddr> = match (cached, settings.hosts.get(host)) {
            (_, Some(ip)) => vec![SocketAddr::new(*ip, port)],
            (Some(address), _) => vec![address],
            (None, None) => tokio::net::lookup_host((host, port))
                .await
                .map_err(|e| format!("cannot resolve {host}: {e}"))?
                .collect(),
        };
        let resolving = cached.is_none()
            && host.parse::<std::net::IpAddr>().is_err()
            && !settings.hosts.contains_key(host);
        info.dns_ms = resolving.then(|| dns_start.elapsed().as_secs_f64() * 1000.0);
        let start = Instant::now();
        let started = if resolving { dns_start } else { start };
        let mut last = format!("{host} has no address");
        for address in candidates {
            let attempt = match settings.source {
                // Send from the address the plan names.
                Some(source) => {
                    let socket = if address.is_ipv6() {
                        tokio::net::TcpSocket::new_v6()
                    } else {
                        tokio::net::TcpSocket::new_v4()
                    };
                    match socket
                        .and_then(|socket| socket.bind(SocketAddr::new(source, 0)).map(|()| socket))
                    {
                        Ok(socket) => socket.connect(address).await,
                        Err(e) => Err(e),
                    }
                }
                None => TcpStream::connect(address).await,
            };
            match attempt {
                Ok(tcp) => {
                    info.connection_ms = Some(start.elapsed().as_secs_f64() * 1000.0);
                    info.source = tcp.local_addr().ok();
                    info.destination = tcp.peer_addr().ok();
                    let _ = tcp.set_nodelay(true);
                    self.net.names.borrow_mut().insert(key, address);
                    if let Some(proxy) = proxy.filter(|_| origin.https) {
                        tunnel(
                            &tcp,
                            &origin.host,
                            origin.port,
                            proxy.authorization.as_deref(),
                        )
                        .await?;
                    }
                    return Ok((tcp, started));
                }
                Err(e) => last = format!("cannot connect to {host}:{port} ({address}): {e}"),
            }
        }
        self.net.names.borrow_mut().remove(&key);
        Err(last)
    }

    fn build(
        &self,
        request: &Prepared,
        origin: &Origin,
        http2: bool,
    ) -> Result<(Request<Full<Bytes>>, u64), String> {
        let path = match request.url.query() {
            Some(query) => format!("{}?{query}", request.url.path()),
            None => request.url.path().to_owned(),
        };
        // HTTP/2 carries scheme and authority in the request; HTTP/1.1 sends the path and a Host header.
        let target = if http2 {
            request.url.as_str().to_owned()
        } else {
            path.clone()
        };
        let mut builder = Request::builder()
            .method(request.method.clone())
            .uri(target);
        let mut sent =
            (request.method.as_str().len() + path.len() + 12) as u64 + request.body.len() as u64;
        let headers = self.headers(request, origin, !http2, true)?;
        sent += headers
            .iter()
            .map(|(k, v)| k.as_str().len() + v.len() + 4)
            .sum::<usize>() as u64;
        *builder.headers_mut().ok_or("invalid request")? = headers;
        let built = builder
            .body(Full::new(request.body.clone()))
            .map_err(|e| format!("invalid request: {e}"))?;
        Ok((built, sent))
    }

    fn http11_head(
        request: &Prepared,
        origin: &Origin,
        settings: &HttpSettings,
        headers: &HeaderMap,
        body_len: usize,
    ) -> Vec<u8> {
        let mut head = Vec::with_capacity(512);
        head.extend_from_slice(request.method.as_str().as_bytes());
        head.push(b' ');
        // Through a proxy, a plain HTTP request names the whole URL.
        let proxied = !origin.https
            && settings
                .proxy
                .as_ref()
                .is_some_and(|p| p.applies(&origin.host));
        if proxied {
            head.extend_from_slice(request.url[..url::Position::BeforePath].as_bytes());
        }
        head.extend_from_slice(request.url.path().as_bytes());
        if let Some(query) = request.url.query() {
            head.push(b'?');
            head.extend_from_slice(query.as_bytes());
        }
        head.extend_from_slice(b" HTTP/1.1\r\n");
        for (name, value) in headers {
            head.extend_from_slice(
                request
                    .header_names
                    .as_ref()
                    .and_then(|names| names.get(name))
                    .map(String::as_str)
                    .unwrap_or(name.as_str())
                    .as_bytes(),
            );
            head.extend_from_slice(b": ");
            head.extend_from_slice(value.as_bytes());
            head.extend_from_slice(b"\r\n");
        }
        if let Some(authorization) = settings
            .proxy
            .as_ref()
            .filter(|_| proxied)
            .and_then(|p| p.authorization.as_deref())
        {
            head.extend_from_slice(format!("proxy-authorization: {authorization}\r\n").as_bytes());
        }
        if !headers.contains_key(http::header::CONTENT_LENGTH)
            && (body_len > 0
                || matches!(request.method, Method::POST | Method::PUT | Method::PATCH))
        {
            head.extend_from_slice(format!("content-length: {}\r\n", body_len).as_bytes());
        }
        head.extend_from_slice(b"\r\n");
        head
    }

    /// The request line and headers of a request that failed, put together again only then so
    /// that requests that pass pay nothing for it. Cookies are the jar as it is now, so they
    /// include any the failed response set; a digest answer is not computed again.
    pub fn describe_request(&self, request: &Prepared) -> String {
        let mut out = format!("{} {}\n", request.method, request.url);
        let origin = Origin {
            ntlm: None,
            https: request.url.scheme() == "https",
            host: request.url.host_str().unwrap_or("").into(),
            port: request.url.port_or_known_default().unwrap_or(80),
            version: request.version.unwrap_or(self.tls.versions),
            route: 0,
        };
        let headers = self
            .headers(request, &origin, true, false)
            .unwrap_or_else(|_| request.headers.iter().cloned().collect());
        for (name, value) in &headers {
            let name = request
                .header_names
                .as_ref()
                .and_then(|names| names.get(name))
                .map(String::as_str)
                .unwrap_or(name.as_str());
            out.push_str(&format!("{name}: {}\n", value.to_str().unwrap_or("")));
        }
        out
    }

    /// The headers to send: the request's own, plus Host, Accept-Encoding and cookies.
    /// `answer` computes a digest answer; it changes the challenge's nonce count.
    fn headers(
        &self,
        request: &Prepared,
        origin: &Origin,
        host: bool,
        answer: bool,
    ) -> Result<HeaderMap, String> {
        let mut headers = HeaderMap::with_capacity(request.headers.len() + 3);
        for (name, value) in &request.headers {
            headers.append(name.clone(), value.clone());
        }
        if host && !headers.contains_key(HOST) {
            let default_port = if origin.https { 443 } else { 80 };
            let host = if origin.port == default_port {
                origin.host.to_string()
            } else {
                format!("{}:{}", origin.host, origin.port)
            };
            headers.insert(
                HOST,
                HeaderValue::from_str(&host).map_err(|_| "invalid host")?,
            );
        }
        if !headers.contains_key(ACCEPT_ENCODING) {
            headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("gzip"));
        }
        if !request.keep_alive && host {
            headers.insert(http::header::CONNECTION, HeaderValue::from_static("close"));
        }
        if let Some(credentials) = request
            .credentials
            .as_ref()
            .filter(|_| !headers.contains_key(http::header::AUTHORIZATION))
        {
            let value = if credentials.mechanism == AuthMechanism::Ntlm {
                None
            } else if credentials.mechanism == AuthMechanism::Digest && !answer {
                Some("Digest (answer to the server's challenge)".to_owned())
            } else if credentials.mechanism == AuthMechanism::Digest {
                // Answer the challenge this server gave earlier, if it gave one.
                let target = &request.url[url::Position::BeforePath..];
                self.challenges
                    .borrow_mut()
                    .get_mut(request.url.authority())
                    .map(|challenge| {
                        challenge.answer(
                            credentials,
                            request.method.as_str(),
                            target,
                            fastrand::u64(..),
                        )
                    })
            } else {
                Some(crate::settings::basic(
                    &credentials.username,
                    &credentials.password,
                ))
            };
            if let Some(value) = value {
                headers.insert(
                    http::header::AUTHORIZATION,
                    HeaderValue::from_str(&value)
                        .map_err(|_| "the credentials contain characters that cannot be sent")?,
                );
            }
        }
        if self.use_cookies
            && !headers.contains_key(COOKIE)
            && let Some(cookies) = self.cookie_header(origin, request.url.path())
        {
            headers.insert(
                COOKIE,
                HeaderValue::from_str(&cookies).map_err(|_| "invalid cookie value")?,
            );
        }
        Ok(headers)
    }

    pub(crate) fn websocket_cookie(&self, url: &url::Url) -> Option<String> {
        if !self.use_cookies {
            return None;
        }
        self.cookies_for(url.host_str()?, url.path(), url.scheme() == "wss")
    }

    fn cookie_header(&self, origin: &Origin, path: &str) -> Option<String> {
        self.cookies_for(&origin.host, path, origin.https)
    }

    fn cookies_for(&self, host: &str, path: &str, secure: bool) -> Option<String> {
        let cookies = self.cookies.borrow();
        let mut out = String::new();
        for cookie in cookies.iter() {
            let domain_ok = if cookie.host_only {
                host == cookie.domain.as_str()
            } else {
                host == cookie.domain.as_str() || host.ends_with(&format!(".{}", cookie.domain))
            };
            if domain_ok && path.starts_with(&cookie.path) && (!cookie.secure || secure) {
                if !out.is_empty() {
                    out.push_str("; ");
                }
                out.push_str(&cookie.name);
                out.push('=');
                out.push_str(&cookie.value);
            }
        }
        if out.is_empty() { None } else { Some(out) }
    }

    pub(crate) fn store_websocket_cookies(&self, url: &Url, headers: &HeaderMap) {
        if self.use_cookies
            && let Some(host) = url.host_str()
        {
            self.store_cookies_for(host, url.path(), headers);
        }
    }

    fn store_cookies(&self, origin: &Origin, request_path: &str, headers: &HeaderMap) {
        self.store_cookies_for(&origin.host, request_path, headers);
    }

    fn store_cookies_for(&self, host: &str, request_path: &str, headers: &HeaderMap) {
        for header in headers.get_all(SET_COOKIE) {
            let Ok(text) = header.to_str() else { continue };
            let mut parts = text.split(';');
            let Some((name, value)) = parts.next().and_then(|pair| pair.split_once('=')) else {
                continue;
            };
            let mut cookie = Cookie {
                name: name.trim().to_owned(),
                value: value.trim().to_owned(),
                domain: host.to_owned(),
                host_only: true,
                path: request_path
                    .rsplit_once('/')
                    .map(|(dir, _)| if dir.is_empty() { "/" } else { dir })
                    .unwrap_or("/")
                    .to_owned(),
                secure: false,
            };
            let mut expired = false;
            for attribute in parts {
                let (key, value) = attribute
                    .split_once('=')
                    .map(|(k, v)| (k.trim(), v.trim()))
                    .unwrap_or((attribute.trim(), ""));
                match key.to_ascii_lowercase().as_str() {
                    "domain" if !value.is_empty() => {
                        cookie.domain = value.trim_start_matches('.').to_ascii_lowercase();
                        cookie.host_only = false;
                    }
                    "path" if value.starts_with('/') => cookie.path = value.to_owned(),
                    "secure" => cookie.secure = true,
                    "max-age" => expired = value.parse::<i64>().is_ok_and(|age| age <= 0),
                    _ => {}
                }
            }
            let mut cookies = self.cookies.borrow_mut();
            cookies.retain(|c| {
                !(c.name == cookie.name && c.domain == cookie.domain && c.path == cookie.path)
            });
            if !expired {
                cookies.push(cookie);
            }
        }
    }
}

/// The cookie jar as scripts see it (`cookies.*`).
impl Client {
    /// The value of cookie `name`: the one that would be sent to `url`, or the first of that
    /// name when no URL is given.
    pub fn script_cookie(&self, name: &str, url: Option<&url::Url>) -> Option<String> {
        let cookies = self.cookies.borrow();
        let mut matching = cookies.iter().filter(|c| c.name == name);
        match url {
            None => matching.next(),
            Some(url) => {
                let host = url.host_str().unwrap_or("").to_ascii_lowercase();
                let https = url.scheme() == "https";
                matching.find(|c| {
                    let domain_ok = if c.host_only {
                        host == c.domain
                    } else {
                        host == c.domain || host.ends_with(&format!(".{}", c.domain))
                    };
                    domain_ok && url.path().starts_with(&c.path) && (!c.secure || https)
                })
            }
        }
        .map(|c| c.value.clone())
    }

    /// Adds or replaces a cookie, as a `Set-Cookie` with `Domain` would.
    pub fn script_set_cookie(
        &self,
        name: String,
        value: String,
        domain: String,
        path: String,
        secure: bool,
    ) {
        let domain = domain.trim_start_matches('.').to_ascii_lowercase();
        let mut cookies = self.cookies.borrow_mut();
        cookies.retain(|c| !(c.name == name && c.domain == domain && c.path == path));
        cookies.push(Cookie {
            name,
            value,
            domain,
            host_only: false,
            path,
            secure,
        });
    }

    pub fn script_clear_cookies(&self) {
        self.cookies.borrow_mut().clear();
    }
}

/// Asks a proxy to open a tunnel to `host:port` (HTTP CONNECT) and waits for its answer.
async fn tunnel(
    tcp: &TcpStream,
    host: &str,
    port: u16,
    authorization: Option<&str>,
) -> Result<(), String> {
    let authority = if host.parse::<std::net::Ipv6Addr>().is_ok() {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let mut request = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n");
    if let Some(authorization) = authorization {
        request.push_str(&format!("Proxy-Authorization: {authorization}\r\n"));
    }
    request.push_str("\r\n");
    let mut out = request.as_bytes();
    while !out.is_empty() {
        tcp.writable().await.map_err(|e| e.to_string())?;
        match tcp.try_write(out) {
            Ok(n) => out = &out[n..],
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(format!("the proxy closed the connection: {e}")),
        }
    }
    // Read exactly up to the blank line: what follows belongs to the tunnel.
    let mut answer = Vec::with_capacity(128);
    let mut byte = [0u8; 1];
    while !answer.ends_with(b"\r\n\r\n") {
        tcp.readable().await.map_err(|e| e.to_string())?;
        match tcp.try_read(&mut byte) {
            Ok(0) => return Err("the proxy closed the connection before opening a tunnel".into()),
            Ok(_) => answer.push(byte[0]),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(format!("the proxy closed the connection: {e}")),
        }
        if answer.len() > 8192 {
            return Err("the proxy sent an answer that is too long".into());
        }
    }
    let status = String::from_utf8_lossy(&answer);
    let line = status.lines().next().unwrap_or("");
    if line.split(' ').nth(1) == Some("200") {
        Ok(())
    } else {
        Err(format!(
            "the proxy refused the tunnel to {authority}: {line}"
        ))
    }
}

fn decode(headers: &HeaderMap, mut body: Bytes) -> Result<Bytes, String> {
    let encodings: Vec<_> = headers
        .get_all(CONTENT_ENCODING)
        .iter()
        .map(|v| {
            v.to_str()
                .map_err(|_| "invalid Content-Encoding".to_owned())
        })
        .collect::<Result<Vec<_>, _>>()?
        .iter()
        .flat_map(|v| v.split(',').map(|s| s.trim().to_ascii_lowercase()))
        .collect();
    for encoding in encodings.iter().rev() {
        body = content_encoding::decode_one(encoding, body)?;
    }
    Ok(body)
}

fn describe(error: &hyper::Error) -> String {
    let mut text = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(inner) = source {
        text = format!("{text}: {inner}");
        source = inner.source();
    }
    text
}

#[cfg(test)]
mod decoding_tests {
    use super::*;
    use std::io::Write;
    fn unpack(encoding: &str, data: Vec<u8>) -> Result<Bytes, String> {
        let mut h = HeaderMap::new();
        h.insert(CONTENT_ENCODING, encoding.parse().unwrap());
        decode(&h, Bytes::from(data))
    }
    fn gzip(plain: &[u8]) -> Vec<u8> {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(plain).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn gzip_preserves_multiple_members_and_alias() {
        let mut encoded = gzip(b"first ");
        encoded.extend(gzip(b""));
        encoded.extend(gzip("Café 🦀".as_bytes()));
        for encoding in ["gzip", "x-gzip"] {
            assert_eq!(
                unpack(encoding, encoded.clone()).unwrap().as_ref(),
                "first Café 🦀".as_bytes()
            );
        }
    }

    #[test]
    fn gzip_rejects_corrupt_truncated_and_trailing_data() {
        let encoded = gzip(b"response body");
        let mut bad_crc = encoded.clone();
        let crc_at = bad_crc.len() - 8;
        bad_crc[crc_at] ^= 1;
        let mut bad_size = encoded.clone();
        let size_at = bad_size.len() - 4;
        bad_size[size_at] ^= 1;
        let mut bad_second_member = gzip(b"valid first member");
        bad_second_member.extend(&bad_crc);
        let mut trailing = encoded.clone();
        trailing.extend_from_slice(b"not another gzip member");
        for bytes in [
            bad_crc,
            bad_size,
            encoded[..encoded.len() - 1].to_vec(),
            encoded[..12].to_vec(),
            bad_second_member,
            trailing,
        ] {
            assert!(
                unpack("gzip", bytes)
                    .unwrap_err()
                    .contains("compressed response is damaged")
            );
        }
    }

    #[test]
    fn gzip_enforces_decoded_limit_across_members() {
        let at_limit = vec![b'x'; BODY_LIMIT];
        let encoded = gzip(&at_limit);
        assert_eq!(unpack("gzip", encoded.clone()).unwrap().as_ref(), at_limit);
        let mut over_limit = encoded;
        over_limit.extend(gzip(b"x"));
        assert!(
            unpack("gzip", over_limit)
                .unwrap_err()
                .contains("decoded response exceeds the body limit")
        );
        let too_large = gzip(&vec![b'x'; BODY_LIMIT + 1]);
        assert!(
            unpack("gzip", too_large)
                .unwrap_err()
                .contains("decoded response exceeds the body limit")
        );
    }

    #[test]
    fn decodes_supported_encodings_and_stacked_headers() {
        let plain = b"<html>Ticket AB00123 &amp; decoded response</html>";
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gzip.write_all(plain).unwrap();
        let gzip = gzip.finish().unwrap();
        let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        zlib.write_all(plain).unwrap();
        let mut raw = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
        raw.write_all(plain).unwrap();
        let mut br = Vec::new();
        {
            let mut writer = brotli::CompressorWriter::new(&mut br, 4096, 3, 22);
            writer.write_all(plain).unwrap();
        }
        let zstd = zstd::stream::encode_all(&plain[..], 1).unwrap();
        for (encoding, bytes) in [
            ("gzip", gzip.clone()),
            ("deflate", zlib.finish().unwrap()),
            ("deflate", raw.finish().unwrap()),
            ("br", br),
            ("zstd", zstd),
        ] {
            assert_eq!(&unpack(encoding, bytes).unwrap()[..], plain, "{encoding}");
        }
        let mut stacked = Vec::new();
        {
            let mut writer = brotli::CompressorWriter::new(&mut stacked, 4096, 3, 22);
            writer.write_all(&gzip).unwrap();
        }
        assert_eq!(&unpack("gzip, br", stacked).unwrap()[..], plain);
        assert!(
            unpack("unsupported", vec![1])
                .unwrap_err()
                .contains("unsupported")
        );
        assert!(unpack("gzip", vec![1, 2, 3]).is_err());
    }
}

#[cfg(test)]
#[path = "http/coalescing_tests.rs"]
mod coalescing_tests;

#[cfg(test)]
#[path = "http/lean_h2_tests.rs"]
mod lean_h2_tests;

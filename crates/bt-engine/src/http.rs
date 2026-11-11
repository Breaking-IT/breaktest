//! The HTTP client of one virtual user: its own connections and cookies, like a browser.
//!
//! Everything here runs on one worker thread, so nothing is locked. HTTP/2 is used when the
//! server offers it through ALPN, HTTP/1.1 otherwise.

use crate::lean::{Buffers, Failure, LeanConn};
use bytes::{Bytes, BytesMut};
use http::header::{ACCEPT_ENCODING, CONTENT_ENCODING, COOKIE, HOST, LOCATION, SET_COOKIE};
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request};
use http_body_util::{BodyExt, Full};
use hyper::client::conn::{http1, http2};
use hyper_util::rt::TokioIo;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Read;
use std::net::SocketAddr;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use url::Url;

/// Largest response body kept for extractors and checks.
pub(crate) const BODY_LIMIT: usize = 16 * 1024 * 1024;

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
    /// The same settings for QUIC, offering HTTP/3.
    quic: quinn::ClientConfig,
    versions: Versions,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Versions {
    Auto,
    Http11,
    Http2,
    Http3,
}

impl Tls {
    pub fn new(versions: Versions, insecure: bool) -> Tls {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let builder = rustls::ClientConfig::builder_with_provider(provider.clone()).with_safe_default_protocol_versions().expect("tls versions");
        let mut config = if insecure {
            builder.dangerous().with_custom_certificate_verifier(Arc::new(NoVerify(provider))).with_no_client_auth()
        } else {
            let mut roots = rustls::RootCertStore::empty();
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            builder.with_root_certificates(roots).with_no_client_auth()
        };
        config.alpn_protocols = match versions {
            Versions::Auto => vec![b"h2".to_vec(), b"http/1.1".to_vec()],
            Versions::Http11 => vec![b"http/1.1".to_vec()],
            Versions::Http2 | Versions::Http3 => vec![b"h2".to_vec()],
        };
        config.resumption = rustls::client::Resumption::disabled();
        let mut http11 = config.clone();
        http11.alpn_protocols = vec![b"http/1.1".to_vec()];
        let mut http3 = config.clone();
        http3.alpn_protocols = vec![b"h3".to_vec()];
        let quic = quinn::ClientConfig::new(Arc::new(quinn::crypto::rustls::QuicClientConfig::try_from(http3).expect("TLS 1.3 is enabled")));
        Tls { config: Arc::new(config), http11: Arc::new(http11), quic, versions }
    }
}

#[derive(Debug)]
struct NoVerify(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for NoVerify {
    fn verify_server_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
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
}

type H3Sender = h3::client::SendRequest<h3_quinn::OpenStreams, Bytes>;

enum Conn {
    H3(H3Sender),
    Lean(Box<LeanConn>),
    H1(http1::SendRequest<Full<Bytes>>),
    H2(http2::SendRequest<Full<Bytes>>),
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
    http3: RefCell<HashMap<Origin, u16>>,
    /// QUIC sockets of this thread: one for IPv4, one for IPv6, shared by all connections.
    quic: RefCell<[Option<quinn::Endpoint>; 2]>,
    buffers: Buffers,
}

pub type Dns = Rc<Net>;

pub struct Client {
    tls: Arc<Tls>,
    net: Dns,
    idle: RefCell<HashMap<Origin, Vec<Conn>>>,
    cookies: RefCell<Vec<Cookie>>,
    use_cookies: bool,
    connect_timeout: Duration,
    /// Keep the request and response heads of every exchange (validation runs).
    pub capture: std::cell::Cell<bool>,
}

pub struct Prepared {
    pub method: Method,
    pub url: Url,
    pub headers: Vec<(HeaderName, HeaderValue)>,
    pub body: Bytes,
}

pub struct Response {
    pub status: u16,
    pub headers: HeaderMap,
    /// Decoded body when it was asked for, empty otherwise.
    pub body: Bytes,
    /// Time to the first byte of the response, connect time included.
    pub latency: Duration,
    /// Set when this request opened a connection.
    pub connect: Option<Duration>,
    pub sent: u64,
    pub received: u64,
    pub http2: bool,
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

fn fields(pseudo: &[(&str, &str)], headers: &HeaderMap) -> String {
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
    pub fn new(tls: Arc<Tls>, dns: Dns, use_cookies: bool, connect_timeout: Duration) -> Client {
        Client { tls, net: dns, idle: RefCell::new(HashMap::new()), cookies: RefCell::new(Vec::new()), use_cookies, connect_timeout, capture: std::cell::Cell::new(false) }
    }

    /// Become a new user: no connections, no cookies.
    pub fn reset(&self) {
        self.idle.borrow_mut().clear();
        self.cookies.borrow_mut().clear();
    }

    /// Sends a request and reads the whole response, following redirects when asked.
    /// `request` is left as it was last sent, so after a redirect it holds the final URL.
    pub async fn send(&self, request: &mut Prepared, want_body: bool, follow: bool) -> Result<Response, String> {
        let mut connect = None;
        let mut sent = 0;
        let mut received = 0;
        for _ in 0..10 {
            let mut response = self.once(request, want_body).await?;
            connect = connect.or(response.connect);
            sent += response.sent;
            received += response.received;
            let redirect = matches!(response.status, 301 | 302 | 303 | 307 | 308);
            let location = response.headers.get(LOCATION).and_then(|v| v.to_str().ok()).and_then(|l| request.url.join(l).ok());
            match location {
                Some(next) if follow && redirect => {
                    if matches!(response.status, 301..=303) && request.method != Method::GET && request.method != Method::HEAD {
                        request.method = Method::GET;
                        request.body = Bytes::new();
                        request.headers.retain(|(name, _)| name != http::header::CONTENT_TYPE && name != http::header::CONTENT_LENGTH);
                    }
                    request.url = next;
                }
                _ => {
                    response.connect = connect;
                    response.sent = sent;
                    response.received = received;
                    return Ok(response);
                }
            }
        }
        Err("more than 10 redirects".into())
    }

    async fn once(&self, request: &Prepared, want_body: bool) -> Result<Response, String> {
        let origin = Origin {
            https: match request.url.scheme() {
                "https" => true,
                "http" => false,
                other => return Err(format!("unsupported URL scheme `{other}`")),
            },
            host: request.url.host_str().ok_or("the URL has no host")?.into(),
            port: request.url.port_or_known_default().unwrap_or(80),
        };
        let begin = Instant::now();
        // A kept-alive connection can have been closed by the server; retry once on a new one.
        let mut attempt = 0;
        loop {
            attempt += 1;
            let (mut conn, connect) = match self.checkout(&origin) {
                Some(conn) => (conn, None),
                None => {
                    let conn = tokio::time::timeout(self.connect_timeout, self.connect(&origin)).await.map_err(|_| format!("connect to {}:{} timed out", origin.host, origin.port))??;
                    (conn, Some(begin.elapsed()))
                }
            };
            let reused = connect.is_none();
            if let Conn::H3(sender) = &mut conn {
                match self.exchange_h3(sender, request, want_body, begin).await {
                    Ok(mut response) => {
                        if self.use_cookies {
                            self.store_cookies(&origin, request.url.path(), &response.headers);
                        }
                        response.connect = connect;
                        self.checkin(origin, conn, reused);
                        return Ok(response);
                    }
                    Err(_) if reused && attempt == 1 => {
                        // The connection died while idle: forget it and open a new one.
                        if let Some(conns) = self.idle.borrow_mut().get_mut(&origin) {
                            conns.retain(|c| !matches!(c, Conn::H3(_)));
                        }
                        continue;
                    }
                    Err(message) => return Err(message),
                }
            }
            if let Conn::Lean(lean) = &mut conn {
                let headers = self.headers(request, &origin, true)?;
                let mut head = Vec::with_capacity(512);
                head.extend_from_slice(request.method.as_str().as_bytes());
                head.push(b' ');
                head.extend_from_slice(request.url.path().as_bytes());
                if let Some(query) = request.url.query() {
                    head.push(b'?');
                    head.extend_from_slice(query.as_bytes());
                }
                head.extend_from_slice(b" HTTP/1.1\r\n");
                for (name, value) in &headers {
                    head.extend_from_slice(name.as_str().as_bytes());
                    head.extend_from_slice(b": ");
                    head.extend_from_slice(value.as_bytes());
                    head.extend_from_slice(b"\r\n");
                }
                if !request.body.is_empty() || matches!(request.method, Method::POST | Method::PUT | Method::PATCH) {
                    head.extend_from_slice(format!("content-length: {}\r\n", request.body.len()).as_bytes());
                }
                head.extend_from_slice(b"\r\n");
                let capture = self.capture.get();
                match lean.exchange(&self.net.buffers, &head, &request.body, request.method == Method::HEAD, want_body, capture).await {
                    Ok(reply) => {
                        if self.use_cookies {
                            self.store_cookies(&origin, request.url.path(), &reply.headers);
                        }
                        let latency = reply.first_byte.saturating_duration_since(begin);
                        let body = if want_body { decode(&reply.headers, Bytes::from(reply.body))? } else { Bytes::new() };
                        self.note_alt_svc(&origin, &reply.headers);
                        let (status, headers, sent, received) = (reply.status, reply.headers, reply.sent, reply.received);
                        self.checkin(origin, conn, reused);
                        let wire = reply.head.map(|response| Wire { protocol: "HTTP/1.1", request: String::from_utf8_lossy(&head).into_owned(), response });
                        return Ok(Response { status, headers, body, latency, connect, sent, received, http2: false, wire });
                    }
                    Err(Failure::Stale) if attempt == 1 => continue,
                    Err(Failure::Stale) => return Err("the server closed the connection".into()),
                    Err(Failure::Error(message)) => return Err(message),
                }
            }
            let (built, sent) = self.build(request, &origin, matches!(conn, Conn::H2(_)))?;
            let sent_headers = if self.capture.get() { built.headers().clone() } else { HeaderMap::new() };
            let result = match &mut conn {
                Conn::Lean(_) | Conn::H3(_) => unreachable!("handled above"),
                Conn::H1(sender) => match sender.ready().await {
                    Ok(()) => sender.send_request(built).await,
                    Err(e) => Err(e),
                },
                Conn::H2(sender) => sender.send_request(built).await,
            };
            let response = match result {
                Ok(response) => response,
                Err(_) if reused && attempt == 1 => continue,
                Err(e) => return Err(describe(&e)),
            };
            let latency = begin.elapsed();
            let (parts, mut body) = response.into_parts();
            let mut received: u64 = 20 + parts.headers.iter().map(|(k, v)| k.as_str().len() + v.len() + 4).sum::<usize>() as u64;
            let mut kept = BytesMut::new();
            while let Some(frame) = body.frame().await {
                let frame = frame.map_err(|e| describe(&e))?;
                if let Some(data) = frame.data_ref() {
                    received += data.len() as u64;
                    if want_body && kept.len() < BODY_LIMIT {
                        kept.extend_from_slice(data);
                    }
                }
            }
            if self.use_cookies {
                self.store_cookies(&origin, request.url.path(), &parts.headers);
            }
            self.note_alt_svc(&origin, &parts.headers);
            let http2 = matches!(conn, Conn::H2(_));
            self.checkin(origin, conn, reused);
            let body = if want_body { decode(&parts.headers, kept.freeze())? } else { Bytes::new() };
            let wire = self.capture.get().then(|| {
                let status = parts.status.as_u16().to_string();
                if http2 {
                    Wire { protocol: "HTTP/2", request: fields(&[(":method", request.method.as_str()), (":scheme", request.url.scheme()), (":authority", request.url.authority()), (":path", &request.url[url::Position::BeforePath..])], &sent_headers), response: fields(&[(":status", &status)], &parts.headers) }
                } else {
                    Wire { protocol: "HTTP/1.1", request: format!("{} {} HTTP/1.1\n{}", request.method, &request.url[url::Position::BeforePath..], fields(&[], &sent_headers)), response: format!("HTTP/1.1 {}\n{}", parts.status, fields(&[], &parts.headers)) }
                }
            });
            return Ok(Response { status: parts.status.as_u16(), headers: parts.headers, body, latency, connect, sent, received, http2, wire });
        }
    }

    fn checkout(&self, origin: &Origin) -> Option<Conn> {
        let mut idle = self.idle.borrow_mut();
        let conns = idle.get_mut(origin)?;
        loop {
            match conns.last() {
                Some(Conn::H2(sender)) if !sender.is_closed() => return Some(Conn::H2(sender.clone())),
                Some(Conn::H3(sender)) => return Some(Conn::H3(sender.clone())),
                Some(Conn::H1(sender)) if !sender.is_closed() => return conns.pop(),
                Some(Conn::Lean(lean)) if !lean.closed => return conns.pop(),
                Some(_) => {
                    conns.pop();
                }
                None => return None,
            }
        }
    }

    fn checkin(&self, origin: Origin, conn: Conn, reused: bool) {
        match conn {
            // A multiplexed connection stays in the pool while in use; only a new one is added.
            Conn::H2(_) | Conn::H3(_) if reused => {}
            Conn::H3(sender) => self.idle.borrow_mut().entry(origin).or_default().push(Conn::H3(sender)),
            Conn::H2(sender) => self.idle.borrow_mut().entry(origin).or_default().push(Conn::H2(sender)),
            Conn::Lean(lean) => {
                if !lean.closed {
                    self.idle.borrow_mut().entry(origin).or_default().push(Conn::Lean(lean));
                }
            }
            Conn::H1(sender) => {
                if !sender.is_closed() {
                    self.idle.borrow_mut().entry(origin).or_default().push(Conn::H1(sender));
                }
            }
        }
    }

    async fn connect(&self, origin: &Origin) -> Result<Conn, String> {
        // HTTP/3 when the plan asks for it, or when this server advertised it earlier.
        let advertised = self.net.http3.borrow().get(origin).copied();
        if origin.https && (self.tls.versions == Versions::Http3 || (self.tls.versions == Versions::Auto && advertised.is_some())) {
            match self.connect_h3(origin, advertised.unwrap_or(origin.port)).await {
                Ok(sender) => return Ok(Conn::H3(sender)),
                Err(message) if self.tls.versions == Versions::Http3 => return Err(message),
                Err(_) => {
                    // The advertisement did not hold (UDP blocked, for instance): stay on TCP.
                    self.net.http3.borrow_mut().remove(origin);
                }
            }
        }
        let tcp = self.open(origin).await?;
        // Plain HTTP, and HTTPS servers known to speak HTTP/1.1, get the lean connection.
        let lean = !origin.https || self.tls.versions == Versions::Http11 || self.net.http2.borrow().get(origin) == Some(&false);
        if lean {
            let tls = if origin.https {
                let name = ServerName::try_from(origin.host.to_string()).map_err(|_| format!("`{}` is not a valid server name", origin.host))?;
                Some((self.tls.http11.clone(), name))
            } else {
                None
            };
            return Ok(Conn::Lean(Box::new(LeanConn::connect(tcp, tls, &self.net.buffers).await?)));
        }
        // hyper writes from here on: the TLS hello goes out next.
        crate::startup::byte_sent();
        let (stream, http2): (Box<dyn Stream>, bool) = if origin.https {
            let name = ServerName::try_from(origin.host.to_string()).map_err(|_| format!("`{}` is not a valid server name", origin.host))?;
            let tls = tokio_rustls::TlsConnector::from(self.tls.config.clone()).connect(name, tcp).await.map_err(|e| format!("TLS handshake with {} failed: {e}", origin.host))?;
            let http2 = tls.get_ref().1.alpn_protocol() == Some(b"h2");
            self.net.http2.borrow_mut().insert(origin.clone(), http2);
            (Box::new(tls), http2)
        } else {
            (Box::new(tcp), false)
        };
        let io = TokioIo::new(stream);
        if http2 {
            let (sender, connection) = http2::handshake(LocalExec, io).await.map_err(|e| describe(&e))?;
            tokio::task::spawn_local(async move {
                let _ = connection.await;
            });
            Ok(Conn::H2(sender))
        } else {
            let (sender, connection) = http1::handshake(io).await.map_err(|e| describe(&e))?;
            tokio::task::spawn_local(async move {
                let _ = connection.await;
            });
            Ok(Conn::H1(sender))
        }
    }

    /// Remembers that a server offers HTTP/3, from its `Alt-Svc` header (`h3=":443"`).
    fn note_alt_svc(&self, origin: &Origin, headers: &HeaderMap) {
        if self.tls.versions != Versions::Auto || !origin.https {
            return;
        }
        for value in headers.get_all("alt-svc").iter().filter_map(|v| v.to_str().ok()) {
            if value.trim() == "clear" {
                self.net.http3.borrow_mut().remove(origin);
            }
            for entry in value.split(',') {
                let Some(rest) = entry.trim().strip_prefix("h3=\"") else { continue };
                let Some(authority) = rest.split('"').next() else { continue };
                // Only the same host on another port is followed; another host would need its own certificate check.
                if let Some(port) = authority.strip_prefix(':').and_then(|p| p.parse::<u16>().ok()) {
                    self.net.http3.borrow_mut().insert(origin.clone(), port);
                }
            }
        }
    }

    async fn connect_h3(&self, origin: &Origin, port: u16) -> Result<H3Sender, String> {
        // QUIC gets no "connection refused": an address nobody listens on just stays silent.
        // So each address but the last gets a short time to answer, and the one that does is
        // remembered. `localhost` is the usual case: IPv6 first, server on IPv4 only.
        let key = (origin.host.clone(), port);
        let cached = self.net.names.borrow().get(&key).copied();
        let candidates: Vec<SocketAddr> = match cached {
            Some(address) => vec![address],
            None => tokio::net::lookup_host((&*origin.host, port)).await.map_err(|e| format!("cannot resolve {}: {e}", origin.host))?.collect(),
        };
        let mut connection = Err(format!("{} has no address", origin.host));
        for (index, address) in candidates.iter().enumerate() {
            let slot = usize::from(address.is_ipv6());
            let existing = self.net.quic.borrow()[slot].clone();
            let endpoint = match existing {
                Some(endpoint) => endpoint,
                None => {
                    let local: SocketAddr = if address.is_ipv6() { "[::]:0".parse().unwrap() } else { "0.0.0.0:0".parse().unwrap() };
                    let endpoint = quinn::Endpoint::client(local).map_err(|e| format!("cannot open a UDP socket for HTTP/3: {e}"))?;
                    self.net.quic.borrow_mut()[slot] = Some(endpoint.clone());
                    endpoint
                }
            };
            let connecting = endpoint.connect_with(self.tls.quic.clone(), *address, &origin.host).map_err(|e| format!("cannot start HTTP/3 to {}: {e}", origin.host))?;
            crate::startup::byte_sent();
            let last = index + 1 == candidates.len();
            let patience = if last { self.connect_timeout } else { std::time::Duration::from_millis(400) };
            connection = match tokio::time::timeout(patience, connecting).await {
                Ok(Ok(connection)) => Ok(connection),
                Ok(Err(e)) => Err(format!("HTTP/3 connection to {}:{port} ({address}) failed: {e}", origin.host)),
                Err(_) => Err(format!("HTTP/3 connection to {}:{port} ({address}) got no answer", origin.host)),
            };
            if connection.is_ok() {
                self.net.names.borrow_mut().insert(key.clone(), *address);
                break;
            }
        }
        let connection = connection?;
        let (mut driver, sender) = h3::client::new(h3_quinn::Connection::new(connection)).await.map_err(|e| format!("HTTP/3 set-up with {} failed: {e}", origin.host))?;
        tokio::task::spawn_local(async move {
            let _ = std::future::poll_fn(|cx| driver.poll_close(cx)).await;
        });
        Ok(sender)
    }

    async fn exchange_h3(&self, sender: &mut H3Sender, request: &Prepared, want_body: bool, begin: Instant) -> Result<Response, String> {
        use bytes::Buf;
        let origin = Origin { https: true, host: request.url.host_str().unwrap_or("").into(), port: request.url.port_or_known_default().unwrap_or(443) };
        let headers = self.headers(request, &origin, false)?;
        let mut sent = (request.method.as_str().len() + request.url.path().len() + 12 + request.body.len()) as u64 + headers.iter().map(|(k, v)| k.as_str().len() + v.len() + 4).sum::<usize>() as u64;
        let mut built = Request::builder().method(request.method.clone()).uri(request.url.as_str());
        let sent_headers = if self.capture.get() { headers.clone() } else { HeaderMap::new() };
        *built.headers_mut().ok_or("invalid request")? = headers;
        let built = built.body(()).map_err(|e| format!("invalid request: {e}"))?;
        let mut stream = sender.send_request(built).await.map_err(|e| format!("HTTP/3 request failed: {e}"))?;
        if !request.body.is_empty() {
            stream.send_data(request.body.clone()).await.map_err(|e| format!("HTTP/3 request failed: {e}"))?;
        }
        stream.finish().await.map_err(|e| format!("HTTP/3 request failed: {e}"))?;
        let response = stream.recv_response().await.map_err(|e| format!("HTTP/3 response failed: {e}"))?;
        let latency = begin.elapsed();
        let (parts, ()) = response.into_parts();
        let mut received: u64 = 20 + parts.headers.iter().map(|(k, v)| k.as_str().len() + v.len() + 4).sum::<usize>() as u64;
        let mut kept = BytesMut::new();
        while let Some(mut chunk) = stream.recv_data().await.map_err(|e| format!("HTTP/3 response failed: {e}"))? {
            received += chunk.remaining() as u64;
            while chunk.has_remaining() {
                let piece = chunk.chunk();
                let length = piece.len();
                if want_body && kept.len() < BODY_LIMIT {
                    kept.extend_from_slice(piece);
                }
                chunk.advance(length);
            }
        }
        sent += 0;
        let body = if want_body { decode(&parts.headers, kept.freeze())? } else { Bytes::new() };
        let wire = self.capture.get().then(|| {
            let status = parts.status.as_u16().to_string();
            Wire { protocol: "HTTP/3", request: fields(&[(":method", request.method.as_str()), (":scheme", "https"), (":authority", request.url.authority()), (":path", &request.url[url::Position::BeforePath..])], &sent_headers), response: fields(&[(":status", &status)], &parts.headers) }
        });
        Ok(Response { status: parts.status.as_u16(), headers: parts.headers, body, latency, connect: None, sent, received, http2: false, wire })
    }

    /// Opens a TCP connection. A name can have several addresses (`localhost` is often both
    /// IPv6 and IPv4); they are tried in order and the one that answers is remembered.
    async fn open(&self, origin: &Origin) -> Result<TcpStream, String> {
        let key = (origin.host.clone(), origin.port);
        let cached = self.net.names.borrow().get(&key).copied();
        let candidates: Vec<SocketAddr> = match cached {
            Some(address) => vec![address],
            None => tokio::net::lookup_host((&*origin.host, origin.port)).await.map_err(|e| format!("cannot resolve {}: {e}", origin.host))?.collect(),
        };
        let mut last = format!("{} has no address", origin.host);
        for address in candidates {
            match TcpStream::connect(address).await {
                Ok(tcp) => {
                    let _ = tcp.set_nodelay(true);
                    self.net.names.borrow_mut().insert(key, address);
                    return Ok(tcp);
                }
                Err(e) => last = format!("cannot connect to {}:{} ({address}): {e}", origin.host, origin.port),
            }
        }
        self.net.names.borrow_mut().remove(&key);
        Err(last)
    }

    fn build(&self, request: &Prepared, origin: &Origin, http2: bool) -> Result<(Request<Full<Bytes>>, u64), String> {
        let path = match request.url.query() {
            Some(query) => format!("{}?{query}", request.url.path()),
            None => request.url.path().to_owned(),
        };
        // HTTP/2 carries scheme and authority in the request; HTTP/1.1 sends the path and a Host header.
        let target = if http2 { request.url.as_str().to_owned() } else { path.clone() };
        let mut builder = Request::builder().method(request.method.clone()).uri(target);
        let mut sent = (request.method.as_str().len() + path.len() + 12) as u64 + request.body.len() as u64;
        let headers = self.headers(request, origin, !http2)?;
        sent += headers.iter().map(|(k, v)| k.as_str().len() + v.len() + 4).sum::<usize>() as u64;
        *builder.headers_mut().ok_or("invalid request")? = headers;
        let built = builder.body(Full::new(request.body.clone())).map_err(|e| format!("invalid request: {e}"))?;
        Ok((built, sent))
    }

    /// The headers to send: the request's own, plus Host, Accept-Encoding and cookies.
    fn headers(&self, request: &Prepared, origin: &Origin, host: bool) -> Result<HeaderMap, String> {
        let mut headers = HeaderMap::with_capacity(request.headers.len() + 3);
        for (name, value) in &request.headers {
            headers.append(name.clone(), value.clone());
        }
        if host && !headers.contains_key(HOST) {
            let default_port = if origin.https { 443 } else { 80 };
            let host = if origin.port == default_port { origin.host.to_string() } else { format!("{}:{}", origin.host, origin.port) };
            headers.insert(HOST, HeaderValue::from_str(&host).map_err(|_| "invalid host")?);
        }
        if !headers.contains_key(ACCEPT_ENCODING) {
            headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("gzip"));
        }
        if self.use_cookies && !headers.contains_key(COOKIE)
            && let Some(cookies) = self.cookie_header(origin, request.url.path()) {
                headers.insert(COOKIE, HeaderValue::from_str(&cookies).map_err(|_| "invalid cookie value")?);
            }
        Ok(headers)
    }

    fn cookie_header(&self, origin: &Origin, path: &str) -> Option<String> {
        let cookies = self.cookies.borrow();
        let mut out = String::new();
        for cookie in cookies.iter() {
            let domain_ok = if cookie.host_only { *origin.host == *cookie.domain } else { *origin.host == *cookie.domain || origin.host.ends_with(&format!(".{}", cookie.domain)) };
            if domain_ok && path.starts_with(&cookie.path) && (!cookie.secure || origin.https) {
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

    fn store_cookies(&self, origin: &Origin, request_path: &str, headers: &HeaderMap) {
        for header in headers.get_all(SET_COOKIE) {
            let Ok(text) = header.to_str() else { continue };
            let mut parts = text.split(';');
            let Some((name, value)) = parts.next().and_then(|pair| pair.split_once('=')) else { continue };
            let mut cookie = Cookie {
                name: name.trim().to_owned(),
                value: value.trim().to_owned(),
                domain: origin.host.to_string(),
                host_only: true,
                path: request_path.rsplit_once('/').map(|(dir, _)| if dir.is_empty() { "/" } else { dir }).unwrap_or("/").to_owned(),
                secure: false,
            };
            let mut expired = false;
            for attribute in parts {
                let (key, value) = attribute.split_once('=').map(|(k, v)| (k.trim(), v.trim())).unwrap_or((attribute.trim(), ""));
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
            cookies.retain(|c| !(c.name == cookie.name && c.domain == cookie.domain && c.path == cookie.path));
            if !expired {
                cookies.push(cookie);
            }
        }
    }
}

fn decode(headers: &HeaderMap, body: Bytes) -> Result<Bytes, String> {
    let gzip = headers.get(CONTENT_ENCODING).is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"gzip"));
    if !gzip {
        return Ok(body);
    }
    let mut out = Vec::with_capacity(body.len() * 4);
    flate2::read::GzDecoder::new(&body[..]).take(BODY_LIMIT as u64).read_to_end(&mut out).map_err(|e| format!("the gzip body is damaged: {e}"))?;
    Ok(Bytes::from(out))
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

use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures_util::{SinkExt, StreamExt};
use hyper::{Request, Response};
use rustls::{
    ClientConfig, ServerConfig,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime, pem::PemObject},
};
use std::{
    io,
    net::SocketAddr,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
use subtle::ConstantTimeEq;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};
use url::Url;
use yawc::{Frame, OpCode, Options, WebSocket};

static NEXT: AtomicU64 = AtomicU64::new(1);
// Keep each write bounded so a slow connection can still process heartbeats
// while transferring a large package. Only one partial message per direction.
const CHUNK: usize = 64 * 1024;
// Protocol 1 peers originally required exactly 512 KiB per non-final fragment.
// Advertise the smaller size in the first header in each direction.
const LEGACY_CHUNK: usize = 512 * 1024;
fn options() -> Options {
    Options::default()
        .with_low_latency_compression()
        .with_compression_threshold(256)
        .with_limits(LEGACY_CHUNK + 65536, LEGACY_CHUNK + 65536)
}

struct Transfer {
    packet: Packet,
    offset: usize,
}
impl Transfer {
    fn next(&mut self, chunk: usize) -> Result<Frame> {
        let total = self.packet.data.len();
        if total > MAX_PACKAGE {
            return Err("Message exceeds 128 MiB".into());
        }
        let mut data = if self.offset == 0 {
            self.packet.meta["bytes"] = json!(total);
            self.packet.meta["chunkBytes"] = json!(CHUNK);
            serde_json::to_vec(&self.packet.meta)?
        } else {
            Vec::new()
        };
        if data.len() > 65535 {
            return Err("Oversized message header".into());
        }
        data.push(b'\n');
        let end = total.min(self.offset + chunk);
        data.extend_from_slice(&self.packet.data[self.offset..end]);
        self.offset = end;
        Ok(Frame::binary(data))
    }
}

#[derive(Default)]
struct Assembly {
    small_chunks: bool,
    header: Option<Value>,
    data: Vec<u8>,
}
impl Assembly {
    fn accept(&mut self, data: &[u8]) -> Result<Option<Packet>> {
        let n = data
            .iter()
            .take(65536)
            .position(|b| *b == b'\n')
            .ok_or("Missing header")?;
        if n > 0 {
            let meta: Value = serde_json::from_slice(&data[..n])?;
            if meta["type"] == "beat" {
                return Ok(None);
            }
            if self.header.is_some() || !meta["type"].is_string() {
                return Err("Invalid message header".into());
            }
            self.small_chunks |= meta["chunkBytes"] == CHUNK;
            self.header = Some(meta);
        }
        let total = self
            .header
            .as_ref()
            .and_then(|v| v["bytes"].as_u64())
            .ok_or("Missing length")?;
        let body = &data[n + 1..];
        if total > MAX_PACKAGE as u64
            || body.len() > LEGACY_CHUNK
            || self.data.len() + body.len() > total as usize
        {
            return Err("Invalid payload length".into());
        }
        self.data.extend_from_slice(body);
        if self.data.len() == total as usize {
            return Ok(Some(Packet {
                meta: self.header.take().unwrap(),
                data: std::mem::take(&mut self.data).into(),
            }));
        }
        if body.len() != CHUNK && body.len() != LEGACY_CHUNK {
            return Err("Incomplete fragment".into());
        }
        Ok(None)
    }
}

async fn pump<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    ws: WebSocket<S>,
    bus: Bus,
    label: String,
    addresses: Addresses,
) -> Result<()> {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (send, mut rx) = mpsc::channel(8);
    bus.send(Event::Online(id, send, label, addresses)).await?;
    // Read heartbeats even when TCP has buffered several chunks and a
    // flush takes longer than the peer liveness interval. A full event
    // bus only suspends reads, never the independent outbound direction.
    let (mut sink, mut stream) = ws.split();
    let small = AtomicBool::new(false);
    let read = async {
        let mut incoming = Assembly::default();
        while let Some(frame) = timeout(Duration::from_secs(7), stream.next()).await? {
            if frame.opcode() == OpCode::Close {
                break;
            }
            if frame.opcode() == OpCode::Binary {
                let packet = incoming.accept(frame.payload())?;
                small.store(incoming.small_chunks, Ordering::Relaxed);
                if let Some(packet) = packet {
                    bus.send(Event::Message(id, packet)).await?;
                }
            }
        }
        Ok(())
    };
    let write = async {
        let mut heartbeat = tokio::time::interval(Duration::from_secs(2));
        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut outgoing: Option<Transfer> = None;
        loop {
            let out = tokio::select! {
                biased;
                _ = heartbeat.tick() => Frame::binary(b"{\"type\":\"beat\"}\n".to_vec()),
                next = rx.recv(), if outgoing.is_none() => {
                    let Some(packet) = next else {break};
                    outgoing=Some(Transfer{ packet,offset:0 });
                    continue;
                }
                () = std::future::ready(()), if outgoing.is_some() => {
                    let part=outgoing.as_mut().unwrap();
                    let frame=part.next(if small.load(Ordering::Relaxed) {CHUNK} else {LEGACY_CHUNK})?;
                    if part.offset == part.packet.data.len() { outgoing=None; }
                    frame
                }
            };
            // Incoming traffic must still prove liveness every seven seconds.
            // Bound even a one-way stall where the peer keeps sending beats.
            timeout(GRACE, sink.send(out)).await??;
        }
        Ok(())
    };
    let result: Result<()> = tokio::select! {
        result = read => result,
        result = write => result,
    };
    let _ = bus.send(Event::Offline(id)).await;
    result
}
#[derive(Debug)]
struct Untrusted;
impl ServerCertVerifier for Untrusted {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        s: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            m,
            c,
            s,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        s: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            m,
            c,
            s,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}
use std::{
    pin::Pin,
    task::{Context, Poll},
};
use tokio::io::ReadBuf;
// Between WebSocket framing and TLS, so these are compressed bytes in
// each direction, excluding TCP/TLS overhead and traffic to the test target.
#[derive(Default)]
pub(super) struct Traffic {
    rx: AtomicU64,
    tx: AtomicU64,
}
impl Traffic {
    pub(super) fn sample(&self, seconds: f64) -> (f64, f64) {
        (
            self.rx.swap(0, Ordering::Relaxed) as f64 / seconds,
            self.tx.swap(0, Ordering::Relaxed) as f64 / seconds,
        )
    }
}
struct Metered {
    io: Box<dyn Io>,
    traffic: Arc<Traffic>,
}
impl AsyncRead for Metered {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let result = Pin::new(&mut self.io).poll_read(cx, buf);
        self.traffic
            .rx
            .fetch_add((buf.filled().len() - before) as u64, Ordering::Relaxed);
        result
    }
}
impl AsyncWrite for Metered {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.io).poll_write(cx, buf);
        if let Poll::Ready(Ok(n)) = result {
            self.traffic.tx.fetch_add(n as u64, Ordering::Relaxed);
        }
        result
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}
trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}
fn addresses(stream: &TcpStream, proxy: bool) -> Addresses {
    // A CONNECT proxy is never the generator. Use its reported IP instead.
    Addresses {
        traffic: Some(Arc::default()),
        local: stream.local_addr().ok().map(|a| a.ip().to_canonical()),
        peer: if proxy {
            None
        } else {
            stream.peer_addr().ok().map(|a| a.ip().to_canonical())
        },
    }
}
async fn dial(n: &Network) -> Result<(WebSocket<Box<dyn Io>>, Addresses)> {
    let url = Url::parse(&n.url)?;
    if !n.trusted_cert.is_empty() && (url.scheme() != "wss" || n.insecure) {
        return Err("Pinned connections require verified WSS".into());
    }
    if !matches!(url.scheme(), "ws" | "wss")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Expected ws:// or wss:// without embedded credentials".into());
    }
    let host = url.host_str().ok_or("missing hostname")?;
    let dest = format!("{}:{}", host, url.port_or_known_default().unwrap());
    let stream = if !n.proxy.is_empty() {
        let proxy = Url::parse(&n.proxy)?;
        if proxy.scheme() != "http" {
            return Err("Expected an http:// proxy".into());
        }
        let mut s = TcpStream::connect(format!(
            "{}:{}",
            proxy.host_str().ok_or("proxy host missing")?,
            proxy.port_or_known_default().unwrap()
        ))
        .await?;
        s.set_nodelay(true)?;
        let auth = if !proxy.username().is_empty() {
            let user = STANDARD.encode(format!(
                "{}:{}",
                proxy.username(),
                proxy.password().unwrap_or_default()
            ));
            format!("Proxy-Authorization: Basic {user}\r\n")
        } else {
            String::new()
        };
        s.write_all(format!("CONNECT {dest} HTTP/1.1\r\nHost: {dest}\r\n{auth}\r\n").as_bytes())
            .await?;
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            if head.len() > 16384 {
                return Err("invalid proxy reply".into());
            }
            head.push(s.read_u8().await?)
        }
        match std::str::from_utf8(&head)?.split_whitespace().nth(1) {
            Some("200") => {}
            Some("407") => return Err("HTTP proxy authentication failed".into()),
            _ => return Err("HTTP proxy refused CONNECT".into()),
        }
        s
    } else {
        let stream = TcpStream::connect(dest).await?;
        stream.set_nodelay(true)?;
        stream
    };
    let addrs = addresses(&stream, !n.proxy.is_empty());
    let mut io: Box<dyn Io> = Box::new(stream);
    if url.scheme() == "wss" {
        let roots = if let Some(pem) = &n.monitoring_ca {
            let mut store = rustls::RootCertStore::empty();
            for cert in CertificateDer::pem_slice_iter(pem.as_bytes()) {
                store.add(cert?)?
            }
            store
        } else if !n.trusted_cert.is_empty() {
            use base64::{Engine, engine::general_purpose::STANDARD};
            let mut roots = rustls::RootCertStore::empty();
            roots.add(rustls::pki_types::CertificateDer::from(
                STANDARD.decode(&n.trusted_cert)?,
            ))?;
            roots
        } else {
            rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned())
        };
        let mut tls =
            ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()?
                .with_root_certificates(roots)
                .with_no_client_auth();
        if n.insecure {
            tls.dangerous()
                .set_certificate_verifier(Arc::new(Untrusted));
        }
        let name = ServerName::try_from(host.trim_matches(['[', ']']).to_owned())?;
        io = Box::new(
            tokio_rustls::TlsConnector::from(Arc::new(tls))
                .connect(name, io)
                .await?,
        );
    }
    io = Box::new(Metered {
        io,
        traffic: addrs.traffic.clone().unwrap(),
    });
    let mut request = Request::builder();
    if !n.token.is_empty() {
        request = request.header("Authorization", format!("Bearer {}", n.token))
    }
    match WebSocket::handshake_with_request(url, io, options(), request).await {
        Err(yawc::WebSocketError::InvalidStatusCode(401 | 403)) => {
            Err("WebSocket authentication failed. Check the bearer token.".into())
        }
        Err(e) => Err(e.into()),
        Ok(ws) => Ok((ws, addrs)),
    }
}
pub(super) const PORT_HINT: &str =
    "Generators now default to port 7357. Check the listening address printed by the generator.";

pub(super) fn legacy_port(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| u.port() == Some(7358))
}

pub(super) fn connect(n: Network, bus: Bus, label: String) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if n.insecure || n.url.starts_with("ws:") {
            eprintln!(
                "Warning: generator connection is unencrypted or peer verification is disabled"
            )
        }
        // A generator dials without a label. Controller endpoints always have one.
        let reverse = label.is_empty();
        let suggest_port = !reverse && legacy_port(&n.url);
        let mut delay = Duration::ZERO;
        let mut warned = false;
        while !bus.is_closed() {
            let attempt = timeout(Duration::from_secs(if reverse { 3 } else { 8 }), dial(&n)).await;
            let reason = match attempt {
                Ok(Ok((ws, addrs))) => {
                    let since = Instant::now();
                    let result = pump(ws, bus.clone(), label.clone(), addrs).await;
                    // Repeated immediate closes (e.g. rejected identities) are one outage.
                    if since.elapsed() >= Duration::from_secs(1) {
                        warned = false;
                        delay = Duration::ZERO;
                    }
                    result
                        .err()
                        .map_or_else(|| "connection closed".into(), |e| e.to_string())
                }
                Ok(Err(e)) if suggest_port => format!("{e}. {PORT_HINT}"),
                Ok(Err(e)) => e.to_string(),
                Err(_) if suggest_port => format!("Connection timed out. {PORT_HINT}"),
                Err(_) => "connection timed out".into(),
            };
            if !reverse || !warned {
                let message = if reverse {
                    format!("{reason}. Retrying automatically every 0.25–5 seconds.")
                } else {
                    reason
                };
                if bus
                    .send(Event::NetworkError(label.clone(), message))
                    .await
                    .is_err()
                {
                    break;
                }
                warned = true;
            }
            delay = if reverse {
                (delay * 2).clamp(Duration::from_millis(250), Duration::from_secs(5))
            } else {
                Duration::from_secs(1)
            };
            tokio::time::sleep(delay).await;
        }
    })
}

/// Whether connections to `addr` already reach a listener. macOS lets a wildcard and a loopback
/// listener share a port, and then sends loopback connections to the more specific one. Binding
/// alone does not report that conflict. Connecting does, and ignores ports in TIME_WAIT.
async fn is_taken(addr: SocketAddr) -> bool {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    let targets = match addr.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => vec![Ipv4Addr::LOCALHOST.into()],
        // An IPv6 wildcard listener can accept IPv4 as well.
        IpAddr::V6(ip) if ip.is_unspecified() => {
            vec![Ipv6Addr::LOCALHOST.into(), Ipv4Addr::LOCALHOST.into()]
        }
        ip => vec![ip],
    };
    for ip in targets {
        let connect = TcpStream::connect(SocketAddr::new(ip, addr.port()));
        // Windows retries a refused connection for seconds. A local listener answers at once.
        if matches!(
            timeout(Duration::from_millis(250), connect).await,
            Ok(Ok(_))
        ) {
            return true;
        }
    }
    false
}

async fn bind_available(addresses: &[SocketAddr]) -> io::Result<TcpListener> {
    for addr in addresses {
        if addr.port() != 0 && is_taken(*addr).await {
            return Err(io::Error::new(
                io::ErrorKind::AddrInUse,
                format!("{addr} is already in use"),
            ));
        }
    }
    TcpListener::bind(addresses).await
}

/// Only the default port can move, so an explicit service port stays predictable.
async fn bind_listener(address: &str, default_port: u16, fixed: bool) -> io::Result<TcpListener> {
    let address = if let Ok(ip) = address.parse::<std::net::IpAddr>() {
        SocketAddr::new(ip, default_port).to_string()
    } else if !address.contains(':') || address.ends_with(']') {
        format!("{address}:{default_port}")
    } else {
        address.to_owned()
    };
    let mut addresses: Vec<_> = tokio::net::lookup_host(address).await?.collect();
    let mut port = addresses
        .first()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "No listen address resolved"))?
        .port();
    let fallback = !fixed && port == default_port;
    if fixed && port == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Specify a nonzero controller port",
        ));
    }
    loop {
        match bind_available(&addresses).await {
            Err(e) if fallback && e.kind() == io::ErrorKind::AddrInUse && port < u16::MAX => {
                port += 1;
                for addr in &mut addresses {
                    addr.set_port(port);
                }
            }
            Err(e) if fixed && e.kind() == io::ErrorKind::AddrInUse => {
                return Err(io::Error::new(
                    e.kind(),
                    format!(
                        "Controller port {port} is busy. Close Studio or free the port, or change both --lg-listen and --connect."
                    ),
                ));
            }
            result => return result,
        }
    }
}

pub(super) async fn listen(
    n: Network,
    bus: Bus,
    label: String,
    default_port: u16,
) -> Result<(tokio::task::JoinHandle<()>, SocketAddr)> {
    if n.cert.is_empty() != n.key.is_empty() {
        return Err("Specify both certificate and private key".into());
    }
    let tls = if n.cert.is_empty() {
        eprintln!("Warning: listening without TLS");
        None
    } else {
        let chain =
            CertificateDer::pem_file_iter(n.cert)?.collect::<std::result::Result<Vec<_>, _>>()?;
        let config =
            ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()?
                .with_no_client_auth()
                .with_single_cert(chain, PrivateKeyDer::from_pem_file(n.key)?)?;
        Some(tokio_rustls::TlsAcceptor::from(Arc::new(config)))
    };
    let listener = bind_listener(&n.url, default_port, n.fixed_port).await?;
    let bound = listener.local_addr()?;
    eprintln!("Listening on {bound}");
    let expected = (!n.token.is_empty()).then(|| format!("Bearer {}", n.token));
    let task = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let _ = stream.set_nodelay(true);
            let addrs = addresses(&stream, false);
            let label = label.clone();
            let (bus, tls, expected) = (bus.clone(), tls.clone(), expected.clone());
            tokio::spawn(async move {
                let _ = timeout(Duration::from_secs(10), async move {
                    let io: Box<dyn Io> = if let Some(tls) = tls {
                        Box::new(tls.accept(stream).await?)
                    } else {
                        Box::new(stream)
                    };
                    let io = Metered {
                        io,
                        traffic: addrs.traffic.clone().unwrap(),
                    };
                    let service = hyper::service::service_fn(
                        move |mut req: Request<hyper::body::Incoming>| {
                            let addrs = addrs.clone();
                            let bus = bus.clone();
                            let label = label.clone();
                            let allowed = !req.headers().contains_key("origin")
                                && expected.as_ref().is_none_or(|auth| {
                                    req.headers().get("authorization").is_some_and(|v| {
                                        bool::from(v.as_bytes().ct_eq(auth.as_bytes()))
                                    })
                                });
                            async move {
                                let reject = |code| {
                                    Response::builder()
                                        .status(code)
                                        .body(http_body_util::Empty::new())
                                        .unwrap()
                                };
                                let response = if !allowed {
                                    reject(401)
                                } else if let Ok((r, upgrade)) =
                                    WebSocket::upgrade_with_options(&mut req, options())
                                {
                                    tokio::spawn(async move {
                                        if let Ok(ws) = upgrade.await {
                                            let _ = pump(ws, bus, label, addrs).await;
                                        }
                                    });
                                    r
                                } else {
                                    reject(400)
                                };
                                Ok::<_, std::convert::Infallible>(response)
                            }
                        },
                    );
                    hyper::server::conn::http1::Builder::new()
                        .serve_connection(hyper_util::rt::TokioIo::new(io), service)
                        .with_upgrades()
                        .await?;
                    Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
                })
                .await;
            });
        }
    });
    Ok((task, bound))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn wildcard_and_loopback_listeners_do_not_share_a_port() {
        for (first, second) in [("127.0.0.1", "0.0.0.0"), ("0.0.0.0", "127.0.0.1")] {
            let held = TcpListener::bind((first, 0)).await.unwrap();
            let port = held.local_addr().unwrap().port();
            // The default port moves on to the next free one.
            let moved = bind_listener(second, port, false).await.unwrap();
            assert!(
                moved.local_addr().unwrap().port() > port,
                "{first}, {second}"
            );
            // A controller's fixed port and an explicit other port are refused.
            let address = format!("{second}:{port}");
            for (default_port, fixed) in [(port, true), (GENERATOR_PORT, false)] {
                let error = bind_listener(&address, default_port, fixed)
                    .await
                    .unwrap_err();
                assert_eq!(error.kind(), io::ErrorKind::AddrInUse, "{first}, {second}");
            }
            // The port is free again once its listener has gone.
            drop(held);
            let bound = bind_listener(second, port, false).await.unwrap();
            assert_eq!(bound.local_addr().unwrap().port(), port);
        }
    }

    #[tokio::test]
    async fn stalled_package_upload_does_not_delay_another_generator() {
        async fn connect() -> (Link, WebSocket<tokio::io::DuplexStream>) {
            // The pipe cannot buffer even one complete package fragment.
            let (a, b) = tokio::io::duplex(8192);
            let ws = WebSocket::from_stream(a, yawc::Role::Server, Options::default()).unwrap();
            let peer = WebSocket::from_stream(b, yawc::Role::Client, Options::default()).unwrap();
            let (bus, mut events) = mpsc::channel(1);
            tokio::spawn(pump(ws, bus, String::new(), Addresses::default()));
            let Some(Event::Online(_, link, _, _)) = events.recv().await else {
                panic!("generator did not connect")
            };
            (link, peer)
        }

        async fn finish(
            peer: &mut WebSocket<tokio::io::DuplexStream>,
            mut reader: Assembly,
        ) -> Packet {
            loop {
                let frame = peer.next_frame().await.unwrap();
                if let Some(packet) = reader.accept(frame.payload()).unwrap() {
                    return packet;
                }
            }
        }

        let (slow, mut first) = connect().await;
        let (fast, mut second) = connect().await;
        let package = Packet {
            meta: json!({"type":"prepare"}),
            data: vec![42; LEGACY_CHUNK * 2].into(),
        };
        timeout(Duration::from_secs(5), async {
            slow.try_send(package.clone()).unwrap();
            let mut partial = Assembly::default();
            while partial.header.is_none() {
                let frame = first.next_frame().await.unwrap();
                assert!(partial.accept(frame.payload()).unwrap().is_none());
            }
            // Leave the first writer blocked until the second upload completes.
            fast.try_send(package.clone()).unwrap();
            let received = finish(&mut second, Assembly::default()).await;
            assert_eq!(received.kind(), "prepare");
            assert!(received.data == package.data);
            assert!(finish(&mut first, partial).await.data == package.data);
        })
        .await
        .expect("package uploads stalled");
    }

    #[tokio::test]
    async fn a_pinned_connection_cannot_disable_peer_verification() {
        for (url, insecure) in [("ws://127.0.0.1", false), ("wss://127.0.0.1", true)] {
            let config: Network = serde_json::from_value(serde_json::json!({
                "url":url, "insecure":insecure, "trustedCert":"test"
            }))
            .unwrap();
            let error = dial(&config).await.err().unwrap();
            assert!(error.to_string().contains("verified WSS"));
        }
    }

    #[tokio::test]
    async fn full_bus_does_not_block_outbound_frames() {
        let (bus, mut events) = mpsc::channel(1);
        let mut network = Network {
            url: "127.0.0.1:0".into(),
            ..Default::default()
        };
        let (listener, addr) = listen(network.clone(), bus.clone(), "test".into(), GENERATOR_PORT)
            .await
            .unwrap();
        network.url = format!("ws://{addr}");
        let (mut client, _) = dial(&network).await.unwrap();
        let Some(Event::Online(_, link, _, _)) = events.recv().await else {
            panic!()
        };
        bus.send(Event::Exit).await.unwrap();
        client
            .send(Frame::binary(
                br#"{"type":"tick","bytes":0}
"#
                .to_vec(),
            ))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        timeout(Duration::from_secs(2), async {
            for _ in 0..16 {
                link.send(json!({"type":"ack"}).into()).await.unwrap();
            }
            let mut reader = Assembly::default();
            while reader
                .accept(client.next_frame().await.unwrap().payload())
                .unwrap()
                .is_none()
            {}
        })
        .await
        .expect("outbound link stalled behind the full bus");
        assert!(matches!(events.recv().await, Some(Event::Exit)));
        assert!(matches!(events.recv().await,Some(Event::Message(_,p)) if p.kind()=="tick"));
        listener.abort();
    }

    #[test]
    fn reassemble_with_heartbeat() {
        let mut reader = Assembly::default();
        let data = vec![42; CHUNK + 7];
        let mut transfer = Transfer {
            packet: Packet {
                meta: json!({"type":"prepare"}),
                data: data.clone().into(),
            },
            offset: 0,
        };
        assert!(
            reader
                .accept(transfer.next(CHUNK).unwrap().payload())
                .unwrap()
                .is_none()
        );
        assert!(reader.accept(b"{\"type\":\"beat\"}\n").unwrap().is_none());
        let packet = reader
            .accept(transfer.next(CHUNK).unwrap().payload())
            .unwrap()
            .unwrap();
        assert_eq!(&*packet.data, &data);
        assert!(reader.small_chunks);
        // Old peers omit the negotiation field and use full-size fragments.
        let mut old = Assembly::default();
        let mut frame =
            format!("{{\"type\":\"prepare\",\"bytes\":{}}}\n", LEGACY_CHUNK + 1).into_bytes();
        frame.resize(frame.len() + LEGACY_CHUNK, 0);
        assert!(old.accept(&frame).unwrap().is_none());
        assert!(!old.small_chunks);
        assert_eq!(
            old.accept(b"\nx").unwrap().unwrap().data.len(),
            LEGACY_CHUNK + 1
        );
        assert!(
            reader
                .accept(b"{\"type\":\"prepare\",\"bytes\":999999999}\n")
                .is_err()
        );
    }
}

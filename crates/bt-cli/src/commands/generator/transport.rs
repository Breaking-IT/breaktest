use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures_util::SinkExt;
use hyper::{Request, Response};
use rustls::{
    ClientConfig, ServerConfig,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime, pem::PemObject},
};
use std::{
    io,
    net::SocketAddr,
    sync::atomic::{AtomicU64, Ordering},
};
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
const CHUNK: usize = 512 * 1024;
fn options() -> Options {
    Options::default()
        .with_low_latency_compression()
        .with_compression_threshold(256)
        .with_limits(CHUNK + 131072, CHUNK + 131072)
}

struct Transfer {
    packet: Packet,
    offset: usize,
}
impl Transfer {
    fn next(&mut self) -> Result<Frame> {
        let total = self.packet.data.len();
        if total > MAX_PACKAGE {
            return Err("Message exceeds 128 MiB".into());
        }
        let mut data = if self.offset == 0 {
            self.packet.meta["bytes"] = json!(total);
            serde_json::to_vec(&self.packet.meta)?
        } else {
            Vec::new()
        };
        if data.len() > 65535 {
            return Err("Oversized message header".into());
        }
        data.push(b'\n');
        let end = total.min(self.offset + CHUNK);
        data.extend_from_slice(&self.packet.data[self.offset..end]);
        self.offset = end;
        Ok(Frame::binary(data))
    }
}

#[derive(Default)]
struct Assembly {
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
            self.header = Some(meta);
        }
        let total = self
            .header
            .as_ref()
            .and_then(|v| v["bytes"].as_u64())
            .ok_or("Missing length")?;
        let body = &data[n + 1..];
        if total > MAX_PACKAGE as u64
            || body.len() > CHUNK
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
        if body.len() != CHUNK {
            return Err("Incomplete fragment".into());
        }
        Ok(None)
    }
}

async fn pump<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    mut ws: WebSocket<S>,
    bus: Bus,
    label: String,
    addresses: Addresses,
) -> Result<()> {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (send, mut rx) = mpsc::channel(8);
    bus.send(Event::Online(id, send, label, addresses)).await?;
    let result: Result<()> = async {
        let mut heartbeat = tokio::time::interval(Duration::from_secs(2));
        let mut last = Instant::now();
        let mut incoming = Assembly::default();
        let mut outgoing: Option<Transfer> = None;
        loop {
            let out = tokio::select! {
                frame = ws.next_frame() => {
                    let frame = frame?;
                    last = Instant::now();
                    if frame.opcode() == OpCode::Close { break }
                    if frame.opcode() == OpCode::Binary
                        && let Some(p) = incoming.accept(frame.payload())? {
                        bus.send(Event::Message(id,p)).await?;
                    }
                    continue;
                }
                next = rx.recv(), if outgoing.is_none() => {
                    let Some(packet) = next else {break};
                    outgoing=Some(Transfer{ packet,offset:0 });
                    continue;
                }
                () = std::future::ready(()), if outgoing.is_some() => {
                    let part=outgoing.as_mut().unwrap();
                    let frame=part.next()?;
                    if part.offset == part.packet.data.len() { outgoing=None; }
                    frame
                }
                _ = heartbeat.tick() => {
                    if last.elapsed() > Duration::from_secs(7) { break }
                    Frame::binary(b"{\"type\":\"beat\"}\n".to_vec())
                }
            };
            timeout(Duration::from_secs(8), ws.send(out)).await??;
        }
        Ok(())
    }
    .await;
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
trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}
fn addresses(stream: &TcpStream, proxy: bool) -> Addresses {
    // A CONNECT proxy is never the generator. Use its reported IP instead.
    Addresses {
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
        let roots =
            rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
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
pub(super) fn connect(n: Network, bus: Bus, label: String) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if n.insecure || n.url.starts_with("ws:") {
            eprintln!(
                "Warning: generator connection is unencrypted or peer verification is disabled"
            )
        }
        // A generator dials without a label. Controller endpoints always have one.
        let reverse = label.is_empty();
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
                Ok(Err(e)) => e.to_string(),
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

/// Bind directly rather than probing then reopening the port. Only the default
/// port can move, so an explicit service port stays predictable.
async fn bind_listener(address: &str, default_port: u16) -> io::Result<TcpListener> {
    let mut addresses: Vec<_> = tokio::net::lookup_host(address).await?.collect();
    let mut port = addresses
        .first()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "No listen address resolved"))?
        .port();
    let fallback = port == default_port;
    loop {
        match TcpListener::bind(&addresses[..]).await {
            Err(e) if fallback && e.kind() == io::ErrorKind::AddrInUse && port < u16::MAX => {
                port += 1;
                for addr in &mut addresses {
                    addr.set_port(port);
                }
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
    let listener = bind_listener(&n.url, default_port).await?;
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
                    let service = hyper::service::service_fn(
                        move |mut req: Request<hyper::body::Incoming>| {
                            let bus = bus.clone();
                            let label = label.clone();
                            let allowed = !req.headers().contains_key("origin")
                                && expected.as_ref().is_none_or(|auth| {
                                    req.headers()
                                        .get("authorization")
                                        .is_some_and(|v| v == auth)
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
                .accept(transfer.next().unwrap().payload())
                .unwrap()
                .is_none()
        );
        assert!(reader.accept(b"{\"type\":\"beat\"}\n").unwrap().is_none());
        let packet = reader
            .accept(transfer.next().unwrap().payload())
            .unwrap()
            .unwrap();
        assert_eq!(&*packet.data, &data);
        assert!(
            reader
                .accept(b"{\"type\":\"prepare\",\"bytes\":999999999}\n")
                .is_err()
        );
    }
}

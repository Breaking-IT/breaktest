//! The target of the benchmark rig (`benches/rig`): one process that answers over plain
//! HTTP, HTTPS (HTTP/1.1 or HTTP/2, chosen by ALPN) and HTTP/3, with a fixed body.
//!
//!     bench_target [--http 18080] [--https 18443] [--body 1024] [--threads 2]
//!
//! HTTP/3 listens on the UDP port with the HTTPS number. `/__stats` returns the number of
//! requests answered and connections accepted since the start. Only binds to 127.0.0.1.

use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::{TokioExecutor, TokioIo};
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static REQUESTS: AtomicU64 = AtomicU64::new(0);
static CONNECTIONS: AtomicU64 = AtomicU64::new(0);

fn option(name: &str, default: u64) -> u64 {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn answer(path: &str, body: &Bytes) -> Bytes {
    if path == "/__stats" {
        return Bytes::from(format!(
            "{{\"requests\":{},\"connections\":{}}}",
            REQUESTS.load(Ordering::Relaxed),
            CONNECTIONS.load(Ordering::Relaxed)
        ));
    }
    REQUESTS.fetch_add(1, Ordering::Relaxed);
    body.clone()
}

async fn serve<S>(socket: S, body: Bytes)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    CONNECTIONS.fetch_add(1, Ordering::Relaxed);
    let service = service_fn(move |request: Request<Incoming>| {
        let bytes = answer(request.uri().path(), &body);
        async move {
            Ok::<_, std::convert::Infallible>(
                Response::builder()
                    .header("content-type", "application/octet-stream")
                    .body(Full::new(bytes))
                    .unwrap(),
            )
        }
    });
    let _ = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new())
        .serve_connection(TokioIo::new(socket), service)
        .await;
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (http, https) = (
        option("--http", 18080) as u16,
        option("--https", 18443) as u16,
    );
    let body = Bytes::from(vec![b'x'; option("--body", 1024) as usize]);
    let made = rcgen::generate_simple_self_signed(vec!["localhost".into(), "127.0.0.1".into()])?;
    let tls = |alpn: &[&[u8]]| -> Result<rustls::ServerConfig, Box<dyn std::error::Error>> {
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(made.signing_key.serialize_der()));
        let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(vec![made.cert.der().clone()], key)?;
        config.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
        Ok(config)
    };
    let tcp_tls = Arc::new(tls(&[b"h2", b"http/1.1"])?);
    let quic_tls = tls(&[b"h3"])?;

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(option("--threads", 2) as usize)
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        let plain = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, http)).await?;
        let secure = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, https)).await?;
        let mut quic = quinn::ServerConfig::with_crypto(Arc::new(quinn::crypto::rustls::QuicServerConfig::try_from(quic_tls)?));
        Arc::get_mut(&mut quic.transport).unwrap().max_idle_timeout(Some(std::time::Duration::from_secs(300).try_into()?));
        let endpoint = quinn::Endpoint::server(quic, (Ipv4Addr::LOCALHOST, https).into())?;
        println!("bench target: http://127.0.0.1:{http}, https://127.0.0.1:{https} (HTTP/1.1, HTTP/2, HTTP/3), {} byte body", body.len());

        let for_plain = body.clone();
        tokio::spawn(async move {
            while let Ok((socket, _)) = plain.accept().await {
                let _ = socket.set_nodelay(true);
                tokio::spawn(serve(socket, for_plain.clone()));
            }
        });
        let for_secure = body.clone();
        tokio::spawn(async move {
            let acceptor = tokio_rustls::TlsAcceptor::from(tcp_tls);
            while let Ok((socket, _)) = secure.accept().await {
                let _ = socket.set_nodelay(true);
                let (acceptor, body) = (acceptor.clone(), for_secure.clone());
                tokio::spawn(async move {
                    if let Ok(socket) = acceptor.accept(socket).await {
                        serve(socket, body).await;
                    }
                });
            }
        });
        while let Some(incoming) = endpoint.accept().await {
            let body = body.clone();
            tokio::spawn(async move {
                let Ok(connection) = incoming.await else { return };
                CONNECTIONS.fetch_add(1, Ordering::Relaxed);
                let Ok(mut h3) = h3::server::Connection::<_, Bytes>::new(h3_quinn::Connection::new(connection)).await else { return };
                while let Ok(Some(resolver)) = h3.accept().await {
                    let body = body.clone();
                    tokio::spawn(async move {
                        let Ok((request, mut stream)) = resolver.resolve_request().await else { return };
                        let bytes = answer(request.uri().path(), &body);
                        let _ = stream.send_response(Response::builder().status(200).body(()).unwrap()).await;
                        let _ = stream.send_data(bytes).await;
                        let _ = stream.finish().await;
                    });
                }
            });
        }
        Ok(())
    })
}

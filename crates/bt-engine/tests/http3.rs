//! HTTP/3: a plan that asks for it, and the upgrade a server advertises with Alt-Svc.

use bt_engine::metrics::Kind;
use bt_engine::{Options, Summary};
use bytes::Bytes;
use http_body_util::Full;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::sync::Arc;

fn tls(alpn: &[u8]) -> rustls::ServerConfig {
    let made = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let cert: CertificateDer<'static> = made.cert.der().clone();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(made.signing_key.serialize_der()));
    let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .unwrap();
    config.alpn_protocols = vec![alpn.to_vec()];
    config
}

/// Starts an HTTP/3 server and an HTTPS server that advertises it. Returns (TCP port, UDP port).
fn servers() -> (u16, u16) {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let quic = quinn::ServerConfig::with_crypto(Arc::new(quinn::crypto::rustls::QuicServerConfig::try_from(tls(b"h3")).unwrap()));
            let endpoint = quinn::Endpoint::server(quic, "127.0.0.1:0".parse().unwrap()).unwrap();
            let udp = endpoint.local_addr().unwrap().port();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send((listener.local_addr().unwrap().port(), udp)).unwrap();

            // HTTPS over TCP: answers "tcp" and says HTTP/3 is available on the UDP port.
            let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(tls(b"http/1.1")));
            tokio::spawn(async move {
                loop {
                    let Ok((stream, _)) = listener.accept().await else { continue };
                    let acceptor = acceptor.clone();
                    tokio::spawn(async move {
                        let Ok(stream) = acceptor.accept(stream).await else { return };
                        let service = service_fn(move |_request| async move {
                            Ok::<_, std::convert::Infallible>(hyper::Response::builder().header("alt-svc", format!("h3=\":{udp}\"; ma=3600")).body(Full::new(Bytes::from_static(b"{\"proto\":\"tcp\"}"))).unwrap())
                        });
                        let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), service).await;
                    });
                }
            });

            // HTTP/3: answers "h3" and echoes the size of the request body.
            while let Some(incoming) = endpoint.accept().await {
                tokio::spawn(async move {
                    let Ok(connection) = incoming.await else { return };
                    let Ok(mut h3) = h3::server::Connection::<_, Bytes>::new(h3_quinn::Connection::new(connection)).await else { return };
                    while let Ok(Some(resolver)) = h3.accept().await {
                        tokio::spawn(async move {
                            let Ok((_request, mut stream)) = resolver.resolve_request().await else { return };
                            let mut size = 0;
                            while let Ok(Some(chunk)) = stream.recv_data().await {
                                size += bytes::Buf::remaining(&chunk);
                            }
                            let _ = stream.send_response(hyper::Response::builder().status(200).body(()).unwrap()).await;
                            let _ = stream.send_data(Bytes::from(format!("{{\"proto\":\"h3\",\"received\":{size}}}"))).await;
                            let _ = stream.finish().await;
                        });
                    }
                });
            }
        });
    });
    rx.recv().unwrap()
}

fn run(name: &str, yaml: String) -> Summary {
    let dir = std::env::temp_dir().join(format!("bt-h3-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("plan.yaml");
    std::fs::write(&path, yaml).unwrap();
    let loaded = bt_plan::check(&path);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics.iter().map(|d| d.to_string()).collect::<Vec<_>>());
    let program = bt_engine::compile(&loaded).unwrap_or_else(|errors| panic!("{}", errors.join("\n")));
    bt_engine::run(Arc::new(program), &Options { test: Some("one".into()), workers: Some(2), insecure: true, validate: false, quiet: true, writer: None, events: false, csv: None, stop: None }).unwrap()
}

fn count(summary: &Summary, name: &str) -> (u64, u64) {
    summary.entries.get(&(Kind::Request, name.to_owned())).map(|s| (s.count, s.errors)).unwrap_or((0, 0))
}

#[test]
fn a_plan_can_ask_for_http3() {
    let (_, udp) = servers();
    let yaml = format!(
        r#"
version: 3
name: Forced HTTP/3
profiles: {{local: {{http: {{version: "3"}}}}}}
flows:
  main:
    steps:
      - request: {{name: Get, url: 'https://localhost:{udp}/', assert: [{{jsonpath: $.proto, equals: h3}}]}}
      - request: {{name: Post, method: POST, url: 'https://localhost:{udp}/', body: '0123456789', assert: [{{jsonpath: $.received, equals: 10}}]}}
tests:
  one: {{duration: 1m, flows: [{{flow: main, stages: [{{users: 4}}], loops: 10}}]}}
"#
    );
    let summary = run("forced", yaml);
    assert_eq!(count(&summary, "Get"), (40, 0), "{summary}");
    assert_eq!(count(&summary, "Post"), (40, 0), "{summary}");
}

#[test]
fn an_advertised_http3_is_used_for_the_next_connection() {
    let (tcp, _) = servers();
    // Every iteration is a new user, so every iteration opens a new connection. The first ones
    // go over TCP and learn about HTTP/3 from Alt-Svc; later ones use it.
    let yaml = format!(
        r#"
version: 3
name: Upgrade
flows:
  main:
    steps:
      - request: {{name: Probe, url: 'https://localhost:{tcp}/', extract: {{proto: {{jsonpath: $.proto}}}}}}
      - request: {{name: 'Over ${{proto}}', url: 'https://localhost:{tcp}/'}}
tests:
  one: {{duration: 1m, flows: [{{flow: main, loops: 6, newUserEachIteration: true}}]}}
"#
    );
    let summary = run("upgrade", yaml);
    assert_eq!(summary.errors(), 0, "{summary}");
    assert_eq!(count(&summary, "Over tcp").0, 1, "only the first user had to start on TCP\n{summary}");
    assert_eq!(count(&summary, "Over h3").0, 5, "{summary}");
}

/// A proxy that only opens tunnels (HTTP CONNECT), and counts them.
fn tunnel_proxy() -> (u16, Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let tunnels = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = tunnels.clone();
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let counter = counter.clone();
            std::thread::spawn(move || {
                let mut client = client;
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if client.read(&mut byte).unwrap_or(0) == 0 {
                        return;
                    }
                    head.push(byte[0]);
                }
                let text = String::from_utf8_lossy(&head).into_owned();
                let Some(target) = text.strip_prefix("CONNECT ").and_then(|rest| rest.split(' ').next()) else { return };
                // The proxy resolves the name itself, as a real one does.
                let Ok(mut server) = std::net::TcpStream::connect(target.replace("localhost", "127.0.0.1")) else { return };
                counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let _ = client.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n");
                let (mut client_read, mut server_write) = (client.try_clone().unwrap(), server.try_clone().unwrap());
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut client_read, &mut server_write);
                });
                let _ = std::io::copy(&mut server, &mut client);
            });
        }
    });
    (port, tunnels)
}

#[test]
fn https_goes_through_a_proxy_tunnel_and_a_request_can_pick_its_version() {
    let (tcp, udp) = servers();
    let (proxy_port, tunnels) = tunnel_proxy();
    let yaml = format!(
        r#"
version: 3
name: Tunnel
profiles:
  local:
    http:
      version: "1.1"
      proxy: {{url: 'http://127.0.0.1:{proxy_port}', exclude: [127.0.0.1]}}
flows:
  main:
    steps:
      - request: {{name: Tunnelled, url: 'https://localhost:{tcp}/', assert: [{{jsonpath: $.proto, equals: tcp}}]}}
      - request: {{name: Tunnelled again, url: 'https://localhost:{tcp}/', assert: [{{jsonpath: $.proto, equals: tcp}}]}}
      # HTTP/3 does not go through a proxy: this request to an excluded address picks it for itself.
      - request: {{name: Own version, url: 'https://127.0.0.1:{udp}/', version: "3", assert: [{{jsonpath: $.proto, equals: h3}}]}}
tests:
  one: {{duration: 1m, flows: [{{flow: main, stages: [{{users: 2}}], loops: 2}}]}}
"#
    );
    let summary = run("tunnel", yaml);
    assert_eq!(summary.errors(), 0, "{summary}");
    assert_eq!(count(&summary, "Own version"), (4, 0), "{summary}");
    // One tunnel per user: the second request reuses the kept-alive connection inside it.
    assert_eq!(tunnels.load(std::sync::atomic::Ordering::Relaxed), 2, "{summary}");
}

#[test]
fn validation_stats_keep_tls_and_endpoints_on_reused_connections() {
    use bt_engine::http::{BodyMode, Client, Net, Prepared, Tls, Versions};
    use bt_engine::settings::HttpSettings;
    use std::{rc::Rc, time::Duration};
    let (tcp, udp) = servers();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, async {
        for (version, port) in [(Versions::Http11, tcp), (Versions::Auto, tcp), (Versions::Http3, udp)] {
            let client = Client::new(Arc::new(Tls::new(version, true, None).unwrap()), Rc::new(Net::default()), Arc::new(HttpSettings { max_connections_per_host: Some(6), ..Default::default() }), false, Duration::from_secs(3));
            client.capture.set(true);
            let mut request = Prepared {
                method: http::Method::GET, url: format!("https://127.0.0.1:{port}/").parse().unwrap(), headers: Vec::new(), body: Bytes::new(),
                keep_alive: true, connect_timeout: None, version: None, credentials: None,
                header_names: None, route: None, response_timeout: Duration::from_secs(3), queued: Default::default(),
            };
            let first = client.send(&mut request, BodyMode::Keep, false).await.unwrap().stats.unwrap();
            let second = client.send(&mut request, BodyMode::Keep, false).await.unwrap().stats.unwrap();
            assert!(!first.reused);
            assert!(second.reused);
            assert_eq!(first.connection.tls_version.as_deref(), Some("TLSv1_3"));
            assert_eq!(first.connection.tls_version, second.connection.tls_version);
            assert_eq!(first.connection.source, second.connection.source);
            assert!(!first.connection.source.unwrap().ip().is_unspecified());
            assert_eq!(first.connection.destination.unwrap().port(), port);
            assert!(first.connection.connection_ms.is_some());
            assert_eq!(first.connection.ssl_ms.is_some(), version != Versions::Http3);
            assert!(second.connection.ssl_ms.is_none());
            assert!(second.connection.connection_ms.is_none());
            assert_eq!(first.decoded_bytes, Some(first.encoded_bytes));
            assert!(first.compression.is_none());
        }
    });
}

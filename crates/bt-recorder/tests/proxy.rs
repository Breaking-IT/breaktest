//! The recording proxy against local servers: plain HTTP/1.1, and HTTPS opened with the
//! recorder's certificate authority and spoken in HTTP/2.

use bt_import::har;
use bt_recorder::proxy;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper_util::rt::{TokioExecutor, TokioIo};
use std::io::{Read, Write};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn temp(name: &str) -> bt_test_support::TestDir {
    bt_test_support::TestDir::new(&format!("proxy-{name}"))
}

/// Plain HTTP: a form with a fresh token, and a POST that needs it.
fn plain_server() -> std::net::SocketAddr {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut socket in listener.incoming().flatten() {
            let mut buf = [0; 8192];
            let n = socket.read(&mut buf).unwrap_or(0);
            let text = String::from_utf8_lossy(&buf[..n]).into_owned();
            let body = if text.starts_with("GET /form") {
                r#"<form><input type="hidden" name="_csrf" value="token-123456789"></form>"#
            } else {
                "saved"
            };
            let _ = socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
        }
    });
    address
}

/// HTTPS with HTTP/2 and HTTP/1.1, a self-signed certificate for localhost.
async fn tls_server() -> u16 {
    let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let key =
        rustls::pki_types::PrivateKeyDer::try_from(certified.signing_key.serialize_der()).unwrap();
    let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![certified.cert.der().clone()], key)
    .unwrap();
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let Ok(tls) = acceptor.accept(stream).await else {
                    return;
                };
                let service = hyper::service::service_fn(
                    |request: hyper::Request<hyper::body::Incoming>| async move {
                        let body = format!(
                            r#"{{"access_token":"secret-abcdef-123","version":"{:?}"}}"#,
                            request.version()
                        );
                        Ok::<_, std::convert::Infallible>(
                            hyper::Response::builder()
                                .header("content-type", "application/json")
                                .body(Full::new(Bytes::from(body)))
                                .unwrap(),
                        )
                    },
                );
                let _ = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new())
                    .serve_connection(TokioIo::new(tls), service)
                    .await;
            });
        }
    });
    port
}

/// A request through the proxy in absolute form, as a browser sends plain HTTP.
fn via_proxy(proxy: std::net::SocketAddr, raw: &str) -> String {
    let mut socket = std::net::TcpStream::connect(proxy).unwrap();
    socket.write_all(raw.as_bytes()).unwrap();
    let mut out = String::new();
    socket
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    let _ = socket.read_to_string(&mut out);
    out
}

#[test]
fn reuses_valid_legacy_ca_and_replaces_unusable_pairs() {
    let key = rcgen::KeyPair::generate().unwrap();
    // (expired, mismatched, expires within the reuse margin)
    for (expired, mismatched, expiring) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        let expired = expired || expiring;
        let dir = tempfile::tempdir().unwrap();
        let mut params = rcgen::CertificateParams::default();
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        if expired {
            params.not_after = rcgen::date_time_ymd(2001, 1, 1);
        }
        if expiring {
            params.not_after = time::OffsetDateTime::now_utc() + time::Duration::minutes(30);
        }
        let cert = params.self_signed(&key).unwrap();
        let key_pem = if mismatched {
            rcgen::KeyPair::generate().unwrap().serialize_pem()
        } else {
            key.serialize_pem()
        };
        std::fs::write(dir.path().join("ca.pem"), cert.pem()).unwrap();
        std::fs::write(dir.path().join("ca-key.pem"), key_pem).unwrap();
        let authority = proxy::Authority::load_or_create(dir.path(), 365).unwrap();
        let exported = std::fs::read(authority.cert_path()).unwrap();
        assert_eq!(exported == cert.der().as_ref(), !expired && !mismatched);
        let again = proxy::Authority::load_or_create(dir.path(), 1).unwrap();
        assert_eq!(std::fs::read(again.cert_path()).unwrap(), exported);
    }
}

#[test]
fn the_proxy_records_http1_and_intercepted_http2_into_transactions() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let tls_port = runtime.block_on(tls_server());
    let plain = plain_server();
    let ca_dir = temp("ca");
    let mut options = proxy::ProxyOptions::new(0);
    options.ca_dir = ca_dir.to_path_buf();
    options.exclude = vec!["ignored.invalid".into()];
    let authority = proxy::Authority::load_or_create(&options.ca_dir, options.ca_days).unwrap();
    let ca_path = authority.cert_path().to_owned();
    drop(authority);
    let recording = proxy::start(options).unwrap();
    let address = recording.address;
    assert_eq!(address.ip(), std::net::Ipv4Addr::LOCALHOST);
    assert_eq!(ca_path, recording.ca_path());
    assert_eq!(ca_path.parent(), Some(&*ca_dir));

    // A transaction marker, as Studio sends it.
    let marked = via_proxy(
        address,
        "GET /__bt/transaction?name=Open%20form HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    );
    assert!(marked.starts_with("HTTP/1.1 200"), "{marked}");
    let page = via_proxy(
        address,
        &format!("GET http://{plain}/form HTTP/1.1\r\nHost: {plain}\r\nConnection: close\r\n\r\n"),
    );
    assert!(page.contains("token-123456789"), "{page}");
    via_proxy(
        address,
        "GET http://bt.recorder/transaction?name=Save HTTP/1.1\r\nHost: bt.recorder\r\nConnection: close\r\n\r\n",
    );
    let saved = via_proxy(
        address,
        &format!(
            "POST http://{plain}/save HTTP/1.1\r\nHost: {plain}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 28\r\nConnection: close\r\n\r\n_csrf=token-123456789&item=7"
        ),
    );
    assert!(saved.ends_with("saved"), "{saved}");

    // HTTPS through CONNECT, trusting the recorder's authority, in HTTP/2.
    let response = via_proxy(
        address,
        "GET http://bt.recorder/ca.pem HTTP/1.1\r\nHost: bt.recorder\r\nConnection: close\r\n\r\n",
    );
    let pem = response.split_once("\r\n\r\n").unwrap().1.to_owned();
    let der = std::fs::read(&ca_path).unwrap();
    assert_eq!(pem_der(&pem), der);
    let body = runtime.block_on(async move {
        let mut tcp = tokio::net::TcpStream::connect(address).await.unwrap();
        tcp.write_all(
            format!("CONNECT localhost:{tls_port} HTTP/1.1\r\nHost: localhost:{tls_port}\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
        let mut head = [0u8; 1024];
        let n = tcp.read(&mut head).await.unwrap();
        assert!(String::from_utf8_lossy(&head[..n]).starts_with("HTTP/1.1 200"));
        let mut roots = rustls::RootCertStore::empty();
        let der = pem_der(&pem);
        roots
            .add(rustls::pki_types::CertificateDer::from(der))
            .unwrap();
        let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
        config.alpn_protocols = vec![b"h2".to_vec()];
        let tls = tokio_rustls::TlsConnector::from(Arc::new(config))
            .connect(
                rustls::pki_types::ServerName::try_from("localhost").unwrap(),
                tcp,
            )
            .await
            .expect("the recorder's certificate is trusted");
        assert_eq!(tls.get_ref().1.alpn_protocol(), Some(&b"h2"[..]));
        let (mut sender, connection) =
            hyper::client::conn::http2::handshake(TokioExecutor::new(), TokioIo::new(tls))
                .await
                .unwrap();
        tokio::spawn(connection);
        let request = hyper::Request::builder()
            .uri(format!("https://localhost:{tls_port}/api/token"))
            .body(Full::new(Bytes::new()))
            .unwrap();
        let response = sender.send_request(request).await.unwrap();
        String::from_utf8(
            response
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .to_vec(),
        )
        .unwrap()
    });
    assert!(
        body.contains("secret-abcdef-123") && body.contains("HTTP/2"),
        "the server is reached over HTTP/2: {body}"
    );

    assert_eq!(recording.requests(), 3);
    let text = recording.stop();
    let parsed = har::parse(&text).unwrap();
    assert_eq!(parsed.entries.len(), 3);
    assert_eq!(
        parsed.entries[2].url,
        format!("https://localhost:{tls_port}/api/token")
    );
    let converted = har::convert(&parsed, &har::Options::default());
    let plan = &converted.plan;
    assert_eq!(converted.transactions, 2, "{plan:#}");
    let steps = plan["flows"]["recorded"]["steps"].as_array().unwrap();
    assert_eq!(
        steps
            .iter()
            .map(|t| t["transaction"]["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["Open form", "Save"]
    );
    // The recorded responses feed correlation, as for a HAR file.
    assert!(
        plan.to_string()
            .contains("\"_csrf\":\"${spring_csrf_token}\""),
        "{plan:#}"
    );
    // It reads as the import representation and prints, as `bt record` does with it.
    bt_codegen::emit(&bt_codegen::ir::decode(plan).unwrap()).unwrap();

    let mut next = proxy::ProxyOptions::new(0);
    next.listen_address = std::net::Ipv4Addr::UNSPECIFIED;
    next.ca_dir = ca_dir.to_path_buf();
    let again = proxy::start(next).unwrap();
    assert_eq!(again.address.ip(), std::net::Ipv4Addr::UNSPECIFIED);
    assert_eq!(again.ca_path(), ca_path);
    assert_eq!(std::fs::read(again.ca_path()).unwrap(), der);
    again.stop();
}

fn pem_der(pem: &str) -> Vec<u8> {
    let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    let mut out = Vec::new();
    let (mut buffer, mut bits) = (0u32, 0u32);
    for c in body.bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    out
}

#[test]
fn websocket_upgrade_retains_wire_opcodes_and_assembles_fragmented_data() {
    use std::io::{BufRead, BufReader};
    use std::net::{TcpListener, TcpStream};
    use std::time::Duration;

    fn read_headers(socket: &mut BufReader<TcpStream>) -> String {
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            assert_ne!(socket.read_line(&mut head).unwrap(), 0);
        }
        head
    }

    let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = upstream.local_addr().unwrap();
    // Two masked fragments of the text "ab", followed by a ping and a close.
    let outgoing = [
        0x01, 0x81, 0, 0, 0, 0, b'a', 0x80, 0x81, 0, 0, 0, 0, b'b', 0x89, 0x81, 0, 0, 0, 0, 0xff,
        0x88, 0x80, 0, 0, 0, 0,
    ];
    let incoming = [0x82, 2, 0, 0xff, 0x8a, 1, 0xff, 0x88, 0];
    let peer = std::thread::spawn(move || {
        let mut stream = BufReader::new(upstream.accept().unwrap().0);
        stream
            .get_ref()
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        assert!(read_headers(&mut stream).starts_with("GET /stream HTTP/1.1"));
        stream.get_mut().write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n").unwrap();
        let mut wire = [0; 27];
        stream.read_exact(&mut wire).unwrap();
        assert_eq!(&wire[..], &outgoing[..]);
        stream.get_mut().write_all(&incoming).unwrap();
    });
    let ca = tempfile::tempdir().unwrap();
    let mut options = proxy::ProxyOptions::new(0);
    options.ca_dir = ca.path().to_owned();
    let recording = proxy::start(options).unwrap();
    let mut stream = BufReader::new(TcpStream::connect(recording.address).unwrap());
    stream
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(stream.get_mut(), "GET ws://{address}/stream HTTP/1.1\r\nHost: {address}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n").unwrap();
    assert!(read_headers(&mut stream).starts_with("HTTP/1.1 101"));
    stream.get_mut().write_all(&outgoing).unwrap();
    stream
        .get_mut()
        .shutdown(std::net::Shutdown::Write)
        .unwrap();
    let mut received = Vec::new();
    stream.read_to_end(&mut received).unwrap();
    assert_eq!(received, incoming);
    peer.join().unwrap();
    let har: serde_json::Value = serde_json::from_str(&recording.stop()).unwrap();
    let messages = har["log"]["entries"][0]["_webSocketMessages"]
        .as_array()
        .unwrap();
    let trail = |direction| {
        messages
            .iter()
            .filter(|m| m["type"] == direction)
            .map(|m| (m["opcode"].as_u64().unwrap(), m["data"].as_str().unwrap()))
            .collect::<Vec<_>>()
    };
    assert_eq!(trail("send"), [(1, "ab"), (9, "/w=="), (8, "")]);
    assert_eq!(trail("receive"), [(2, "AP8="), (10, "/w=="), (8, "")]);
}

#[test]
fn sse_proxy_forwards_and_records_events_while_the_origin_is_still_open() {
    use std::io::{BufRead, BufReader};
    let upstream = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = upstream.local_addr().unwrap();
    let (release, when_read) = std::sync::mpsc::channel();
    let peer = std::thread::spawn(move || {
        let (mut tcp, _) = upstream.accept().unwrap();
        let mut req = BufReader::new(tcp.try_clone().unwrap());
        let mut lines = String::new();
        while req.read_line(&mut lines).unwrap() > 0 && !lines.ends_with("\r\n\r\n") {}
        tcp.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\nid: 7\nevent: started\ndata: first\n\n").unwrap();
        when_read
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("proxy buffered the open event stream");
        tcp.write_all(b"data: second\n\ndata: never dispatched")
            .unwrap();
    });
    let dir = tempfile::tempdir().unwrap();
    let mut options = proxy::ProxyOptions::new(0);
    options.ca_dir = dir.path().to_owned();
    let recording = proxy::start(options).unwrap();
    let mut tcp = std::net::TcpStream::connect(recording.address).unwrap();
    tcp.set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    write!(
        tcp,
        "POST http://{address}/feed HTTP/1.0\r\nHost: {address}\r\nContent-Length: 2\r\n\r\n"
    )
    .unwrap();
    tcp.write_all(&[255, 0]).unwrap();
    let mut stream = BufReader::new(tcp);
    let mut received = String::new();
    while !received.contains("data: first\n\n") {
        assert_ne!(stream.read_line(&mut received).unwrap(), 0);
    }
    release.send(()).unwrap();
    stream.read_to_string(&mut received).unwrap();
    peer.join().unwrap();
    assert!(received.ends_with("data: never dispatched"));
    let text = recording.stop();
    let root: serde_json::Value = serde_json::from_str(&text).unwrap();
    let events = &root["log"]["entries"][0]["_serverSentEvents"];
    assert_eq!(events.as_array().unwrap().len(), 2);
    assert_eq!(events[1]["event"], "message");
    assert_eq!(events[1]["id"], "7");
    let converted = har::convert(&har::parse(&text).unwrap(), &har::Options::default());
    let ts = bt_codegen::emit(&bt_codegen::ir::decode(&converted.plan).unwrap()).unwrap();
    assert!(ts.contains("vu.sseConnect(") && ts.contains("vu.sseClose("));
    assert!(ts.contains("new Uint8Array([255,0])"), "{ts}");
    assert_eq!(ts.matches("vu.sseReceive(").count(), 2);
    assert_eq!(
        bt_import::recorded::from_har(&root, &converted.recorded, "proxy")[0]
            .server_sent_events
            .len(),
        2
    );
}

#[test]
fn slow_request_keeps_its_start_order_and_transaction() {
    let slow = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let slow_addr = slow.local_addr().unwrap();
    let fast_addr = plain_server();
    let ca = temp("start-order");
    let mut options = proxy::ProxyOptions::new(0);
    options.monitor_requests = true;
    options.ca_dir = ca.to_path_buf();
    let recording = proxy::start(options).unwrap();
    let proxy_addr = recording.address;
    recording.mark("First");
    let first = std::thread::spawn(move || {
        via_proxy(
            proxy_addr,
            &format!(
                "POST http://{slow_addr}/slow HTTP/1.1\r\nHost: {slow_addr}\r\nX-Test: pending\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello"
            ),
        )
    });
    let (mut pending, _) = slow.accept().unwrap();
    assert!(matches!(recording.request_updates(0).as_slice(),
        [proxy::RequestUpdate::Transaction { name }, proxy::RequestUpdate::Start { id: 0, method, url }] if name == "First" && method == "POST" && url == &format!("http://{slow_addr}/slow")));
    let detail = recording.request_detail(0, None).unwrap().unwrap();
    assert_eq!(detail["requestBody"]["text"], "hello");
    assert!(
        detail["requestHeaders"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h["name"] == "x-test" && h["value"] == "pending")
    );
    assert!(detail["responseHeaders"].is_null());
    let revision = detail["revision"].as_u64().unwrap() as usize;
    assert!(
        recording
            .request_detail(0, Some(revision))
            .unwrap()
            .is_none()
    );
    recording.mark("Second");
    let fast = via_proxy(
        proxy_addr,
        &format!(
            "GET http://{fast_addr}/fast HTTP/1.1\r\nHost: {fast_addr}\r\nConnection: close\r\n\r\n"
        ),
    );
    assert!(fast.starts_with("HTTP/1.1 200"));
    assert!(matches!(
        recording.request_updates(2).as_slice(),
        [
            proxy::RequestUpdate::Transaction { name },
            proxy::RequestUpdate::Start { id: 1, .. },
            proxy::RequestUpdate::Finish {
                id: 1,
                status: Some(200),
                body_bytes: Some(5)
            }
        ] if name == "Second"
    ));
    pending
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
        .unwrap();
    assert!(first.join().unwrap().starts_with("HTTP/1.1 200"));
    assert!(matches!(
        recording.request_updates(5).as_slice(),
        [proxy::RequestUpdate::Finish {
            id: 0,
            status: Some(200),
            body_bytes: Some(0)
        }]
    ));
    let slow_detail = recording
        .request_detail(0, Some(revision))
        .unwrap()
        .unwrap();
    assert_eq!(slow_detail["responseBody"]["text"], "");
    let fast_detail = recording.request_detail(1, None).unwrap().unwrap();
    assert_eq!(fast_detail["responseBody"]["text"], "saved");
    assert!(
        fast_detail["responseHeaders"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h["name"] == "content-type" && h["value"] == "text/html")
    );
    let har: serde_json::Value = serde_json::from_str(&recording.stop()).unwrap();
    let entries = har["log"]["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(
        entries[0]["request"]["url"],
        format!("http://{slow_addr}/slow")
    );
    assert_eq!(entries[0]["_breaktest"]["transactionName"], "First");
    assert_eq!(
        entries[1]["request"]["url"],
        format!("http://{fast_addr}/fast")
    );
    assert_eq!(entries[1]["_breaktest"]["transactionName"], "Second");
}

#[test]
fn binary_and_gzip_posts_survive_recording_and_project_import() {
    use bt_import::har_project::{Source, create};
    let temp = tempfile::tempdir().unwrap();
    let mut options = proxy::ProxyOptions::new(0);
    options.ca_dir = temp.path().join("ca");
    let recording = proxy::start(options).unwrap();
    let upstream = plain_server();
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(b"action=save").unwrap();
    let gzip = encoder.finish().unwrap();
    let bodies: [(&str, &str, &[u8]); 2] = [
        ("application/binary", "", &[0xff, 0x00, 0x42]),
        (
            "application/x-www-form-urlencoded",
            "Content-Encoding: gzip\r\n",
            &gzip,
        ),
    ];
    for (i, (mime, encoding, bytes)) in bodies.iter().enumerate() {
        let mut client = std::net::TcpStream::connect(recording.address).unwrap();
        write!(client, "POST http://{upstream}/upload/{i} HTTP/1.1\r\nHost: {upstream}\r\nContent-Type: {mime}\r\n{encoding}Content-Length: {}\r\nConnection: close\r\n\r\n", bytes.len()).unwrap();
        client.write_all(bytes).unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        assert!(response.ends_with("saved"));
    }
    let capture = temp.path().join("capture.har");
    std::fs::write(&capture, recording.stop()).unwrap();
    let project = temp.path().join("project");
    let imported = create(
        Source::Har {
            path: &capture,
            options: har::Options::default(),
        },
        &project,
        "upload",
    )
    .unwrap();
    let module = std::fs::read_to_string(imported.path).unwrap();
    assert!(
        module.contains("content-encoding") && module.contains("gzip"),
        "{module}"
    );
    for (i, (mime, _, bytes)) in bodies.iter().enumerate() {
        let path = format!("files/upload/request-bodies/{i}.bin");
        assert!(module.contains(&path) && module.contains(mime), "{module}");
        assert_eq!(std::fs::read(project.join(path)).unwrap(), *bytes);
    }
}

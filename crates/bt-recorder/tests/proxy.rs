//! The recording proxy against local servers: plain HTTP/1.1, and HTTPS opened with the
//! recorder's certificate authority and spoken in HTTP/2.

use bt_recorder::{har, proxy};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper_util::rt::{TokioExecutor, TokioIo};
use std::io::{Read, Write};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("bt-proxy-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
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
            let body = if text.starts_with("GET /form") { r#"<form><input type="hidden" name="_csrf" value="token-123456789"></form>"# } else { "saved" };
            let _ = socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
        }
    });
    address
}

/// HTTPS with HTTP/2 and HTTP/1.1, a self-signed certificate for localhost.
async fn tls_server() -> u16 {
    let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let key = rustls::pki_types::PrivateKeyDer::try_from(certified.signing_key.serialize_der()).unwrap();
    let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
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
            let Ok((stream, _)) = listener.accept().await else { break };
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let Ok(tls) = acceptor.accept(stream).await else { return };
                let service = hyper::service::service_fn(|request: hyper::Request<hyper::body::Incoming>| async move {
                    let body = format!(r#"{{"access_token":"secret-abcdef-123","version":"{:?}"}}"#, request.version());
                    Ok::<_, std::convert::Infallible>(hyper::Response::builder().header("content-type", "application/json").body(Full::new(Bytes::from(body))).unwrap())
                });
                let _ = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new()).serve_connection(TokioIo::new(tls), service).await;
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
    socket.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
    let _ = socket.read_to_string(&mut out);
    out
}

#[test]
fn the_proxy_records_http1_and_intercepted_http2_into_transactions() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let tls_port = runtime.block_on(tls_server());
    let plain = plain_server();
    let ca_dir = temp("ca");
    let mut options = proxy::ProxyOptions::new(0);
    options.ca_dir = ca_dir.clone();
    options.insecure_upstream = true;
    options.exclude = vec!["ignored.invalid".into()];
    let recording = proxy::start(options).unwrap();
    let address = recording.address;
    assert!(ca_dir.join("ca.pem").is_file() && ca_dir.join("ca-key.pem").is_file());

    // A transaction marker, as Studio sends it.
    let marked = via_proxy(address, "GET /__bt/transaction?name=Open%20form HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    assert!(marked.starts_with("HTTP/1.1 200"), "{marked}");
    let page = via_proxy(address, &format!("GET http://{plain}/form HTTP/1.1\r\nHost: {plain}\r\nConnection: close\r\n\r\n"));
    assert!(page.contains("token-123456789"), "{page}");
    via_proxy(address, "GET http://bt.recorder/transaction?name=Save HTTP/1.1\r\nHost: bt.recorder\r\nConnection: close\r\n\r\n");
    let saved = via_proxy(address, &format!("POST http://{plain}/save HTTP/1.1\r\nHost: {plain}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 28\r\nConnection: close\r\n\r\n_csrf=token-123456789&item=7"));
    assert!(saved.ends_with("saved"), "{saved}");

    // HTTPS through CONNECT, trusting the recorder's authority, in HTTP/2.
    let ca_pem = std::fs::read_to_string(ca_dir.join("ca.pem")).unwrap();
    let pem = ca_pem.clone();
    let body = runtime.block_on(async move {
        let mut tcp = tokio::net::TcpStream::connect(address).await.unwrap();
        tcp.write_all(format!("CONNECT localhost:{tls_port} HTTP/1.1\r\nHost: localhost:{tls_port}\r\n\r\n").as_bytes()).await.unwrap();
        let mut head = [0u8; 1024];
        let n = tcp.read(&mut head).await.unwrap();
        assert!(String::from_utf8_lossy(&head[..n]).starts_with("HTTP/1.1 200"));
        let mut roots = rustls::RootCertStore::empty();
        let der = pem_der(&pem);
        roots.add(rustls::pki_types::CertificateDer::from(der)).unwrap();
        let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider())).with_safe_default_protocol_versions().unwrap().with_root_certificates(roots).with_no_client_auth();
        config.alpn_protocols = vec![b"h2".to_vec()];
        let tls = tokio_rustls::TlsConnector::from(Arc::new(config)).connect(rustls::pki_types::ServerName::try_from("localhost").unwrap(), tcp).await.expect("the recorder's certificate is trusted");
        assert_eq!(tls.get_ref().1.alpn_protocol(), Some(&b"h2"[..]));
        let (mut sender, connection) = hyper::client::conn::http2::handshake(TokioExecutor::new(), TokioIo::new(tls)).await.unwrap();
        tokio::spawn(connection);
        let request = hyper::Request::builder().uri(format!("https://localhost:{tls_port}/api/token")).body(Full::new(Bytes::new())).unwrap();
        let response = sender.send_request(request).await.unwrap();
        String::from_utf8(response.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap()
    });
    assert!(body.contains("secret-abcdef-123") && body.contains("HTTP/2"), "the server is reached over HTTP/2: {body}");

    assert_eq!(recording.requests(), 3);
    let text = recording.stop();
    let parsed = har::parse(&text).unwrap();
    assert_eq!(parsed.entries.len(), 3);
    assert_eq!(parsed.entries[2].url, format!("https://localhost:{tls_port}/api/token"));
    let converted = har::convert(&parsed, &har::Options::default());
    let plan = &converted.plan;
    assert_eq!(converted.transactions, 2, "{plan:#}");
    let steps = plan["flows"]["recorded"]["steps"].as_array().unwrap();
    assert_eq!(steps.iter().map(|t| t["transaction"]["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Open form", "Save"]);
    // The recorded responses feed correlation, as for a HAR file.
    assert!(plan.to_string().contains("\"_csrf\":\"${spring_csrf_token}\""), "{plan:#}");
    let dir = temp("plan");
    let loaded = bt_plan::from_json(&dir.join("plan.json"), plan);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);

    // The authority is reused, not made again.
    let again = proxy::Authority::load_or_create(&ca_dir).unwrap();
    assert_eq!(again.cert_pem, ca_pem);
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

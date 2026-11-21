//! The lean HTTP/2 connection against hyper's server: flow control both ways, header
//! compression over many requests, interim responses and a server going away.

use super::*;
use hyper::service::service_fn;
use hyper_util::rt::TokioExecutor;
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Server {
    port: u16,
    connections: Arc<AtomicUsize>,
}

async fn server() -> Server {
    let made = rcgen::generate_simple_self_signed(vec!["a.test".to_owned()]).unwrap();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(made.signing_key.serialize_der()));
    let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![made.cert.der().clone()], key)
    .unwrap();
    config.alpn_protocols = vec![b"h2".to_vec()];
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let connections = Arc::new(AtomicUsize::new(0));
    let count = connections.clone();
    let requests = Arc::new(AtomicUsize::new(0));
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else {
                break;
            };
            count.fetch_add(1, Ordering::SeqCst);
            let (acceptor, requests) = (acceptor.clone(), requests.clone());
            tokio::spawn(async move {
                let Ok(stream) = acceptor.accept(tcp).await else {
                    return;
                };
                let bye = Arc::new(tokio::sync::Notify::new());
                let notify = bye.clone();
                let service = service_fn(move |request: hyper::Request<hyper::body::Incoming>| {
                    let (requests, notify) = (requests.clone(), notify.clone());
                    async move {
                        let n = requests.fetch_add(1, Ordering::SeqCst);
                        let path = request.uri().path().to_owned();
                        let query = request.uri().query().unwrap_or("").to_owned();
                        let seen = request.headers().get("x-token").cloned();
                        let body = request.into_body().collect().await.unwrap().to_bytes();
                        let mut response = match path.as_str() {
                            "/big" => hyper::Response::new(Full::new(Bytes::from(
                                (0..query.parse::<usize>().unwrap())
                                    .map(|i| (i % 251) as u8)
                                    .collect::<Vec<_>>(),
                            ))),
                            "/echo" => hyper::Response::new(Full::new(Bytes::from(format!(
                                "{} {}",
                                body.len(),
                                body.iter().map(|&b| b as u64).sum::<u64>()
                            )))),
                            "/bye" => {
                                notify.notify_one();
                                hyper::Response::new(Full::new(Bytes::from_static(b"bye")))
                            }
                            _ => hyper::Response::new(Full::new(Bytes::from_static(b"ok"))),
                        };
                        // A different value every time keeps the decoder's table changing.
                        response
                            .headers_mut()
                            .insert("x-n", n.to_string().parse().unwrap());
                        if let Some(seen) = seen {
                            response.headers_mut().insert("x-seen", seen);
                        }
                        Ok::<_, std::convert::Infallible>(response)
                    }
                });
                let conn = hyper::server::conn::http2::Builder::new(TokioExecutor::new())
                    .serve_connection(TokioIo::new(stream), service);
                tokio::pin!(conn);
                tokio::select! {
                    _ = conn.as_mut() => {}
                    _ = bye.notified() => { conn.as_mut().graceful_shutdown(); let _ = conn.await; }
                }
            });
        }
    });
    Server { port, connections }
}

fn client() -> Client {
    let tls = Tls::new(Versions::Http2, true, None).unwrap();
    let settings = HttpSettings {
        hosts: [("a.test".to_owned(), "127.0.0.1".parse().unwrap())]
            .into_iter()
            .collect(),
        ..Default::default()
    };
    Client::new(
        Arc::new(tls),
        Default::default(),
        Arc::new(settings),
        true,
        Duration::from_secs(2),
    )
}

fn request(server: &Server, target: &str) -> Prepared {
    Prepared {
        method: Method::GET,
        url: format!("https://a.test:{}{target}", server.port)
            .parse()
            .unwrap(),
        headers: vec![],
        body: Bytes::new(),
        keep_alive: true,
        connect_timeout: None,
        version: None,
        credentials: None,
        header_names: None,
        route: None,
        response_timeout: Duration::from_secs(10),
        queued: Default::default(),
    }
}

fn run(future: impl Future<Output = ()>) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(tokio::task::LocalSet::new().run_until(future));
}

fn lean_in_pool(client: &Client) -> bool {
    client
        .idle
        .borrow()
        .values()
        .flat_map(|p| &p.connections)
        .any(|c| matches!(c.transport, Transport::Lean2(_)))
}

#[test]
fn large_bodies_flow_both_ways() {
    run(async {
        let server = server().await;
        let client = client();
        // 9 MB is past both the 2 MB stream window and the 5 MB connection window.
        let big = client
            .send(&mut request(&server, "/big?9000000"), BodyMode::Keep, false)
            .await
            .unwrap();
        assert!(big.http2);
        assert_eq!(big.body.len(), 9_000_000);
        assert!(
            big.body
                .iter()
                .enumerate()
                .all(|(i, &b)| b == (i % 251) as u8)
        );
        assert!(lean_in_pool(&client));
        // 3 MB up is past the server's 64 KB initial window: sending waits for its updates.
        let mut post = request(&server, "/echo");
        post.method = Method::POST;
        let payload: Vec<u8> = (0..3_000_000u32).map(|i| (i % 7) as u8).collect();
        let sum: u64 = payload.iter().map(|&b| b as u64).sum();
        post.body = Bytes::from(payload);
        let echoed = client.send(&mut post, BodyMode::Keep, false).await.unwrap();
        assert_eq!(
            std::str::from_utf8(&echoed.body).unwrap(),
            format!("3000000 {sum}")
        );
        // A discarded body is still read to the end.
        let discarded = client
            .send(
                &mut request(&server, "/big?100000"),
                BodyMode::Discard,
                false,
            )
            .await
            .unwrap();
        assert!(discarded.body.is_empty() && discarded.received > 100_000);
        assert_eq!(server.connections.load(Ordering::SeqCst), 1);
    });
}

#[test]
fn diagnostics_keep_only_the_undecoded_start_of_a_body() {
    run(async {
        let server = server().await;
        let client = client();
        let kept = client
            .send(
                &mut request(&server, "/big?500000"),
                BodyMode::Diagnostics,
                false,
            )
            .await
            .unwrap();
        // Nothing decoded for a request that may pass; the start stays for one that fails.
        assert!(kept.body.is_empty());
        assert_eq!(kept.diagnostic.len(), crate::http::DIAGNOSTIC_LIMIT);
        assert!(kept.received > 500_000);
        let probe = request(&server, "/big?1");
        let origin = Origin {
            ntlm: None,
            https: true,
            host: probe.url.host_str().unwrap().into(),
            port: server.port,
            version: client.tls.versions,
            route: 0,
        };
        let mut set = HeaderMap::new();
        set.insert(SET_COOKIE, HeaderValue::from_static("session=abc; Path=/"));
        client.store_cookies(&origin, "/", &set);
        // Put together only for a failed request, with what the transport adds.
        let head = client.describe_request(&probe);
        assert!(
            head.starts_with("GET https://")
                && head.contains("host: ")
                && head.contains("accept-encoding: gzip")
                && head.contains("cookie: session=abc"),
            "{head}"
        );
    });
}

#[test]
fn many_requests_keep_header_compression_in_step() {
    run(async {
        let server = server().await;
        let client = client();
        for i in 0..2000 {
            let mut r = request(&server, &format!("/item/{}?q={}", i % 37, i));
            // Values long enough that the 4 KB tables keep evicting.
            r.headers.push((
                HeaderName::from_static("x-token"),
                HeaderValue::from_str(&format!("{i}-{}", "t".repeat(i % 300))).unwrap(),
            ));
            let response = client.send(&mut r, BodyMode::Keep, false).await.unwrap();
            assert_eq!((response.status, &response.body[..]), (200, &b"ok"[..]));
            assert_eq!(
                response.headers["x-seen"],
                format!("{i}-{}", "t".repeat(i % 300)).as_str()
            );
            assert!(response.headers.contains_key("x-n"));
        }
        assert_eq!(server.connections.load(Ordering::SeqCst), 1);
    });
}

#[test]
fn a_server_going_away_costs_a_new_connection_not_an_error() {
    run(async {
        let server = server().await;
        let client = client();
        client.capture.set(true);
        for round in 0..3 {
            let bye = client
                .send(&mut request(&server, "/bye"), BodyMode::Keep, false)
                .await
                .unwrap();
            assert_eq!(&bye.body[..], b"bye");
            tokio::time::sleep(Duration::from_millis(50)).await;
            let next = client
                .send(&mut request(&server, "/"), BodyMode::Keep, false)
                .await
                .unwrap();
            assert_eq!(next.status, 200, "round {round}");
            let wire = next.wire.unwrap();
            assert_eq!(wire.protocol, "HTTP/2");
            assert!(
                wire.request
                    .starts_with(":method: GET\n:scheme: https\n:authority: a.test:"),
                "{}",
                wire.request
            );
        }
        assert_eq!(server.connections.load(Ordering::SeqCst), 4);
    });
}

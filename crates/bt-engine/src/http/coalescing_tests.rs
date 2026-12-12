use super::*;
use http_body_util::BodyExt;
use hyper::service::service_fn;
use hyper_util::rt::TokioExecutor;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::sync::{
    Mutex,
    atomic::{AtomicUsize, Ordering},
};

type Seen = (usize, String, String, Bytes);
struct Server {
    port: u16,
    certificates: Vec<CertificateDer<'static>>,
    connections: Arc<AtomicUsize>,
    seen: Arc<Mutex<Vec<Seen>>>,
}

async fn server(names: &[&str], reject_shared: bool, reject_dedicated: bool) -> Server {
    let made =
        rcgen::generate_simple_self_signed(names.iter().map(|s| s.to_string()).collect::<Vec<_>>())
            .unwrap();
    let certificates = vec![made.cert.der().clone()];
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(made.signing_key.serialize_der()));
    let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(certificates.clone(), key)
    .unwrap();
    config.alpn_protocols = vec![b"h2".to_vec()];
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let connections = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (count, log) = (connections.clone(), seen.clone());
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else {
                break;
            };
            let id = count.fetch_add(1, Ordering::SeqCst);
            let (acceptor, log) = (acceptor.clone(), log.clone());
            tokio::spawn(async move {
                let Ok(stream) = acceptor.accept(tcp).await else {
                    return;
                };
                let sni = stream.get_ref().1.server_name().unwrap().to_owned();
                let service = service_fn(move |request: hyper::Request<hyper::body::Incoming>| {
                    let (log, sni) = (log.clone(), sni.clone());
                    async move {
                        let host = request.uri().host().unwrap().to_owned();
                        let method = request.method().to_string();
                        if request.uri().path() == "/verify-preflight" {
                            let headers = request.headers();
                            assert_eq!(request.method(), "OPTIONS");
                            assert_eq!(headers["origin"], "https://page.test");
                            assert_eq!(headers["access-control-request-method"], "PUT");
                            assert_eq!(
                                headers["access-control-request-headers"],
                                "authorization,content-type,x-trace"
                            );
                            assert_eq!(headers["accept"], "*/*");
                            for omitted in [
                                "content-length",
                                "cookie",
                                "authorization",
                                "content-type",
                                "x-trace",
                            ] {
                                assert!(!headers.contains_key(omitted), "{omitted}");
                            }
                        }
                        let echo = request.uri().path() == "/echo";
                        let large_header = request.headers().get("x-large").cloned();
                        let body = request.into_body().collect().await.unwrap().to_bytes();
                        log.lock()
                            .unwrap()
                            .push((id, host.clone(), method, body.clone()));
                        let reject = (reject_shared && host != sni)
                            || (reject_dedicated && host == "b.test");
                        let mut response = hyper::Response::new(Full::new(if echo {
                            body
                        } else {
                            Bytes::from_static(b"ok")
                        }));
                        if let Some(value) = large_header {
                            response
                                .headers_mut()
                                .insert("x-echo-size", value.as_bytes().len().into());
                        }
                        if reject {
                            *response.status_mut() = http::StatusCode::MISDIRECTED_REQUEST;
                        }
                        Ok::<_, std::convert::Infallible>(response)
                    }
                });
                let _ = hyper::server::conn::http2::Builder::new(TokioExecutor::new())
                    .max_header_list_size(64 * 1024)
                    .serve_connection(TokioIo::new(stream), service)
                    .await;
            });
        }
    });
    Server {
        port,
        certificates,
        connections,
        seen,
    }
}

fn client(server: &Server, insecure: bool) -> Client {
    let mut tls = Tls::new(Versions::Http2, insecure, None).unwrap();
    if !insecure {
        // Trust only this fixture's certificate, exercising the production WebPKI verifier.
        let mut roots = rustls::RootCertStore::empty();
        roots.add(server.certificates[0].clone()).unwrap();
        let verifier = rustls::client::WebPkiServerVerifier::builder_with_provider(
            Arc::new(roots),
            Arc::new(rustls::crypto::ring::default_provider()),
        )
        .build()
        .unwrap();
        let mut config = (*tls.http2).clone();
        config
            .dangerous()
            .set_certificate_verifier(verifier.clone());
        tls.http2 = Arc::new(config);
        tls.verifier = verifier;
    }
    let settings = HttpSettings {
        hosts: ["a.test", "b.test", "c.test"]
            .into_iter()
            .map(|name| (name.to_owned(), "127.0.0.1".parse().unwrap()))
            .collect(),
        ..Default::default()
    };
    let client = Client::new(
        Arc::new(tls),
        Default::default(),
        Arc::new(settings),
        true,
        Duration::from_secs(2),
    );
    client.capture.set(true);
    client
}

fn request(server: &Server, host: &str) -> Prepared {
    Prepared {
        is_preflight: false,
        method: Method::GET,
        url: format!("https://{host}:{}/", server.port).parse().unwrap(),
        headers: vec![],
        body: Bytes::new(),
        keep_alive: true,
        connect_timeout: None,
        version: None,
        credentials: None,
        header_names: None,
        route: None,
        response_timeout: Duration::from_secs(3),
        queued: Default::default(),
    }
}

fn run(future: impl Future<Output = ()>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, future);
}

#[test]
fn h2_preflight_sends_cors_headers_without_content_length() {
    run(async {
        let server = server(&["a.test"], false, false).await;
        let client = client(&server, false);
        let mut main = request(&server, "a.test");
        main.url.set_path("/verify-preflight");
        main.method = Method::PUT;
        main.headers = [
            ("origin", "https://page.test"),
            ("authorization", "example"),
            ("x-trace", "123"),
            ("content-type", "application/json"),
            ("cookie", "a=b"),
            ("sec-fetch-mode", "cors"),
            ("accept-language", "en-GB"),
        ]
        .into_iter()
        .map(|(k, v)| (HeaderName::from_static(k), HeaderValue::from_static(v)))
        .collect();
        let mut probe = main.preflight("https://other.test", None);
        let response = client
            .send(&mut probe, BodyMode::Keep, false)
            .await
            .unwrap();
        assert!(response.http2);
        assert_eq!(response.status, 200);
    });
}

#[test]
fn a_connection_opened_without_capture_reports_its_addresses_once_captured() {
    run(async {
        let server = server(&["a.test"], false, false).await;
        let client = client(&server, false);
        client.capture.set(false);
        client
            .send(&mut request(&server, "a.test"), BodyMode::Keep, false)
            .await
            .unwrap();
        // A check on request headers turns capture on for one request only.
        client.capture.set(true);
        let response = client
            .send(&mut request(&server, "a.test"), BodyMode::Keep, false)
            .await
            .unwrap();
        let stats = response.stats.unwrap();
        assert!(stats.reused);
        let source = stats.connection.source.expect("source address");
        assert!(source.ip().is_loopback() && source.port() != 0);
        assert_eq!(
            stats.connection.destination,
            Some(std::net::SocketAddr::from(([127, 0, 0, 1], server.port)))
        );
        assert_eq!(server.connections.load(Ordering::SeqCst), 1);
    });
}

#[test]
fn coalesces_verified_names_with_and_without_capture() {
    run(async {
        for capture in [false, true] {
            let server = server(&["a.test", "b.test"], false, false).await;
            let client = client(&server, false);
            client.capture.set(capture);
            let first = client
                .send(&mut request(&server, "a.test"), BodyMode::Keep, false)
                .await
                .unwrap();
            for host in ["b.test", "b.test", "a.test"] {
                let response = client
                    .send(&mut request(&server, host), BodyMode::Keep, false)
                    .await
                    .unwrap();
                assert_eq!(response.status, 200);
                assert!(response.connect.is_none());
                if capture {
                    let stats = response.stats.unwrap();
                    assert!(stats.reused);
                    assert!(stats.connection.ssl_ms.is_none());
                    assert_eq!(
                        stats.connection.source,
                        first.stats.as_ref().unwrap().connection.source
                    );
                }
            }
            assert_eq!(server.connections.load(Ordering::SeqCst), 1);
            assert_eq!(
                server
                    .seen
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|r| r.1.as_str())
                    .collect::<Vec<_>>(),
                ["a.test", "b.test", "b.test", "a.test"]
            );
        }
    });
}

#[test]
fn certificate_mismatch_never_coalesces_even_in_insecure_mode() {
    run(async {
        for insecure in [false, true] {
            let server = server(&["a.test"], false, false).await;
            let client = client(&server, insecure);
            client
                .send(&mut request(&server, "a.test"), BodyMode::Keep, false)
                .await
                .unwrap();
            let response = client
                .send(&mut request(&server, "b.test"), BodyMode::Keep, false)
                .await;
            if insecure {
                assert!(!response.unwrap().stats.unwrap().reused);
            } else {
                assert!(response.is_err());
            }
            assert_eq!(server.connections.load(Ordering::SeqCst), 2);
        }
    });
}

#[test]
fn misdirected_post_retries_once_then_keeps_a_dedicated_connection() {
    run(async {
        for reject_dedicated in [false, true] {
            let server = server(&["a.test", "b.test", "c.test"], true, reject_dedicated).await;
            let client = client(&server, false);
            let first = client
                .send(&mut request(&server, "a.test"), BodyMode::Keep, false)
                .await
                .unwrap();
            let mut post = request(&server, "b.test");
            post.method = Method::POST;
            post.body = Bytes::from_static(b"payload to replay");
            let response = client.send(&mut post, BodyMode::Keep, false).await.unwrap();
            assert_eq!(response.status, if reject_dedicated { 421 } else { 200 });
            let stats = response.stats.unwrap();
            assert!(!stats.reused);
            assert!(stats.connection.ssl_ms.is_some());
            assert_ne!(
                stats.connection.source,
                first.stats.unwrap().connection.source
            );
            let subsequent = client.send(&mut post, BodyMode::Keep, false).await.unwrap();
            assert!(subsequent.stats.unwrap().reused);
            client
                .send(&mut request(&server, "a.test"), BodyMode::Keep, false)
                .await
                .unwrap();
            assert_eq!(server.connections.load(Ordering::SeqCst), 2);
            let seen = server.seen.lock().unwrap();
            assert_eq!(
                seen.iter().map(|r| r.0).collect::<Vec<_>>(),
                [0, 0, 1, 1, 0]
            );
            for entry in &seen[1..4] {
                assert_eq!(
                    (&*entry.1, &*entry.2, entry.3.as_ref()),
                    ("b.test", "POST", b"payload to replay".as_slice())
                );
            }
        }
    });
}

#[test]
fn route_and_destination_mismatches_do_not_share_connections() {
    run(async {
        let server = server(&["a.test", "b.test"], false, false).await;
        let client = client(&server, false);
        client
            .send(&mut request(&server, "a.test"), BodyMode::Keep, false)
            .await
            .unwrap();
        let mut other_route = request(&server, "b.test");
        other_route.route = Some(Arc::new((*client.settings).clone()));
        let response = client
            .send(&mut other_route, BodyMode::Keep, false)
            .await
            .unwrap();
        assert!(!response.stats.unwrap().reused);
        assert_eq!(server.connections.load(Ordering::SeqCst), 2);

        // A different DNS answer must not reuse a connection merely because its certificate covers B.
        let mut settings = (*client.settings).clone();
        settings
            .hosts
            .insert("b.test".into(), "127.0.0.2".parse().unwrap());
        let origin = Origin {
            https: true,
            host: "b.test".into(),
            port: server.port,
            version: Versions::Http2,
            route: 0,
            ntlm: None,
        };
        assert!(
            client
                .coalesce(&origin, &settings, Duration::from_secs(2))
                .await
                .is_none()
        );
        let other_port = Origin {
            port: server.port.wrapping_add(1),
            ..origin.clone()
        };
        assert!(
            client
                .coalesce(&other_port, &client.settings, Duration::from_secs(2))
                .await
                .is_none()
        );
        let http1 = Origin {
            version: Versions::Http11,
            ..origin
        };
        assert!(
            client
                .coalesce(&http1, &client.settings, Duration::from_secs(2))
                .await
                .is_none()
        );
    });
}

#[test]
fn certificate_check_requires_trust_and_handles_wildcards() {
    run(async {
        let server = server(&["*.example.test"], false, false).await;
        let trusted = client(&server, false);
        let authority = H2Authority {
            host: "a.test".into(),
            certificates: server.certificates.clone(),
        };
        assert!(authority.covers(&trusted.tls, "b.example.test"));
        assert!(!authority.covers(&trusted.tls, "nested.b.example.test"));
        assert!(!authority.covers(
            &Tls::new(Versions::Http2, false, None).unwrap(),
            "b.example.test"
        ));
    });
}

#[test]
fn parallel_origins_share_a_warmed_connection_and_reset_starts_fresh() {
    run(async {
        let server = server(&["a.test", "b.test", "c.test"], false, false).await;
        let client = client(&server, false);
        client
            .send(&mut request(&server, "a.test"), BodyMode::Keep, false)
            .await
            .unwrap();
        let responses = futures_util::future::join_all((0..12).map(|i| {
            let (client, server) = (&client, &server);
            async move {
                client
                    .send(
                        &mut request(server, if i % 2 == 0 { "b.test" } else { "c.test" }),
                        BodyMode::Keep,
                        false,
                    )
                    .await
                    .unwrap()
            }
        }))
        .await;
        assert!(
            responses
                .iter()
                .all(|r| r.status == 200 && r.stats.as_ref().unwrap().reused)
        );
        assert_eq!(server.connections.load(Ordering::SeqCst), 1);
        client.reset();
        let response = client
            .send(&mut request(&server, "b.test"), BodyMode::Keep, false)
            .await
            .unwrap();
        assert!(!response.stats.unwrap().reused);
        assert_eq!(server.connections.load(Ordering::SeqCst), 2);
    });
}

#[test]
fn proxy_and_client_certificate_connections_are_not_coalesced() {
    run(async {
        let server = server(&["a.test", "b.test"], false, false).await;
        let mut client = client(&server, false);
        client
            .send(&mut request(&server, "a.test"), BodyMode::Keep, false)
            .await
            .unwrap();
        let origin = Origin {
            https: true,
            host: "b.test".into(),
            port: server.port,
            version: Versions::Http2,
            route: 0,
            ntlm: None,
        };
        let mut settings = (*client.settings).clone();
        settings.proxy = Some(
            crate::settings::ProxySetting::parse("http://localhost:8080", None, None, &[]).unwrap(),
        );
        assert!(
            client
                .coalesce(&origin, &settings, Duration::from_secs(2))
                .await
                .is_none()
        );
        // Even if B bypasses the proxy, A's tunneled connection cannot carry B.
        settings
            .proxy
            .as_mut()
            .unwrap()
            .exclude
            .push("b.test".into());
        assert!(
            client
                .coalesce(&origin, &settings, Duration::from_secs(2))
                .await
                .is_none()
        );
        Arc::get_mut(&mut client.tls).unwrap().client_auth = true;
        assert!(
            client
                .coalesce(&origin, &client.settings, Duration::from_secs(2))
                .await
                .is_none()
        );
    });
}

#[test]
fn timing_phases_exclude_client_overhead_from_response_time() {
    let mut stats = ResponseStats {
        connection: ConnectionInfo {
            dns_ms: Some(61.0),
            connection_ms: Some(62.0),
            ssl_ms: Some(77.0),
            ..Default::default()
        },
        ..Default::default()
    };
    stats.finish(
        Duration::from_millis(646),
        Duration::from_millis(416),
        &HeaderMap::new(),
        0,
        Some(0),
    );
    stats.finish_sample(Duration::from_millis(668));
    assert_eq!(stats.ttfb_ms, 416.0); // cumulative TTFB remains available
    assert_eq!(stats.wait_ms, 216.0);
    assert_eq!(stats.receive_ms, 230.0);
    assert_eq!(stats.overhead_ms, 22.0);
    assert_eq!(
        61.0 + 62.0 + 77.0 + stats.wait_ms + stats.receive_ms,
        stats.total_ms
    );
    assert_eq!(stats.total_ms, 646.0);
}

#[test]
fn h2_authority_reuse_requires_the_same_host_and_complete_chain() {
    let net = Net::default();
    let chain = [CertificateDer::from(vec![1]), CertificateDer::from(vec![2])];
    let first = net.h2_authority("a.test", &chain);
    assert!(Arc::ptr_eq(&first, &net.h2_authority("a.test", &chain)));
    let rotated = net.h2_authority("a.test", &chain[..1]);
    assert!(!Arc::ptr_eq(&first, &rotated));
    assert_eq!(first.certificates, chain);
    let other = net.h2_authority("b.test", &chain[..1]);
    assert!(!Arc::ptr_eq(&rotated, &other));
    drop(other);
    assert!(net.last_h2_authority.borrow().upgrade().is_none());
}

#[test]
fn multiplexed_large_bodies_release_flow_control_for_the_next_request() {
    run(async {
        let server = server(&["a.test"], false, false).await;
        let client = client(&server, false);
        let mut a = request(&server, "a.test");
        a.method = Method::POST;
        a.url.set_path("/echo");
        a.body = Bytes::from(vec![7; 3 * 1024 * 1024]);
        let mut b = request(&server, "a.test");
        b.method = Method::POST;
        b.url.set_path("/echo");
        b.body = Bytes::from(vec![8; 3 * 1024 * 1024]);
        let (first, second) = tokio::join!(
            client.send(&mut a, BodyMode::Keep, false),
            client.send(&mut b, BodyMode::Keep, false)
        );
        assert_eq!(first.unwrap().body, a.body);
        assert_eq!(second.unwrap().body, b.body);
        assert_eq!(
            client
                .send(&mut a, BodyMode::Keep, false)
                .await
                .unwrap()
                .body,
            a.body
        );
        assert_eq!(server.connections.load(Ordering::SeqCst), 1);
    });
}

#[test]
fn h2_write_buffer_grows_across_continuation_frames() {
    run(async {
        let server = server(&["a.test"], false, false).await;
        let client = client(&server, false);
        let mut req = request(&server, "a.test");
        // Even with HPACK Huffman coding this value exceeds one 16 KiB frame.
        let value = vec![b'Z'; 32 * 1024];
        req.headers.push((
            HeaderName::from_static("x-large"),
            HeaderValue::from_bytes(&value).unwrap(),
        ));
        let response = client.send(&mut req, BodyMode::Keep, false).await.unwrap();
        assert_eq!(response.headers["x-echo-size"], "32768");
        req.headers.clear();
        assert_eq!(
            client
                .send(&mut req, BodyMode::Keep, false)
                .await
                .unwrap()
                .body,
            "ok"
        );
        assert_eq!(server.connections.load(Ordering::SeqCst), 1);
    });
}

#[test]
fn idle_h2_client_preserves_a_fragmented_ping() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    run(async {
        let (client_io, mut peer) = tokio::io::duplex(8192);
        let (_sender, mut connection) = h2::client::handshake(client_io).await.unwrap();
        // Empty server SETTINGS, then one PING split inside its header and payload.
        peer.write_all(&[0, 0, 0, 4, 0, 0, 0, 0, 0]).await.unwrap();
        let mut ping = [0, 0, 8, 6, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8];
        for piece in [&ping[..2], &ping[2..11], &ping[11..]] {
            peer.write_all(piece).await.unwrap();
            assert!(futures_util::poll!(&mut connection).is_pending());
        }
        drop(connection);
        let mut reply = Vec::new();
        peer.read_to_end(&mut reply).await.unwrap();
        ping[4] = 1; // ACK
        assert!(
            reply.ends_with(&ping),
            "expected an ACK echoing the complete PING"
        );
    });
}

#[test]
fn h2_receive_queue_preserves_headers_push_data_and_trailers() {
    run(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            let (client_io, server_io) = tokio::io::duplex(8192);
            let request = |path| http::Request::get(path).body(()).unwrap();
            let response = |status| http::Response::builder().status(status).body(()).unwrap();

            let server = tokio::spawn(async move {
                let mut server = h2::server::handshake(server_io).await.unwrap();
                let (req, mut reply) = server.accept().await.unwrap().unwrap();
                assert_eq!(req.uri().path(), "/page");
                let mut push = reply.push_request(request("https://test/asset")).unwrap();
                push.send_response(response(204), true).unwrap();
                reply.send_informational(response(103)).unwrap();
                let mut body = reply.send_response(response(200), false).unwrap();
                body.send_data(Bytes::from_static(b"content"), false)
                    .unwrap();
                let mut trailers = http::HeaderMap::new();
                trailers.insert("x-result", "done".parse().unwrap());
                body.send_trailers(trailers).unwrap();
                // Drive queued frames until the client closes its connection.
                assert!(server.accept().await.is_none());
            });

            let (mut client, connection) = h2::client::handshake(client_io).await.unwrap();
            let driver = tokio::spawn(connection);
            let (mut reply, send) = client
                .send_request(request("https://test/page"), true)
                .unwrap();
            let mut promises = reply.push_promises();
            let promise = promises.push_promise().await.unwrap().unwrap();
            let (asset, pushed) = promise.into_parts();
            assert_eq!(asset.uri().path(), "/asset");
            assert_eq!(pushed.await.unwrap().status(), 204);

            let info = std::future::poll_fn(|cx| reply.poll_informational(cx))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(info.status(), 103);
            assert!(
                std::future::poll_fn(|cx| reply.poll_informational(cx))
                    .await
                    .is_none()
            );
            let response = reply.await.unwrap();
            assert_eq!(response.status(), 200);
            let mut body = response.into_body();
            assert_eq!(body.data().await.unwrap().unwrap(), &b"content"[..]);
            assert!(body.data().await.is_none());
            assert_eq!(body.trailers().await.unwrap().unwrap()["x-result"], "done");

            drop((body, send, promises, client));
            driver.await.unwrap().unwrap();
            server.await.unwrap();
        })
        .await
        .unwrap();
    });
}

#[test]
fn h2_response_handle_survives_body_drop_and_late_push_access() {
    run(async {
        tokio::time::timeout(Duration::from_secs(5), async {
            let (client_io, server_io) = tokio::io::duplex(8192);
            let request = |path| http::Request::get(path).body(()).unwrap();
            let server = tokio::spawn(async move {
                let mut server = h2::server::handshake(server_io).await.unwrap();
                let (_, mut reply) = server.accept().await.unwrap().unwrap();
                let mut push = reply.push_request(request("https://test/asset")).unwrap();
                push.send_response(http::Response::new(()), true).unwrap();
                reply.send_response(http::Response::new(()), true).unwrap();
                assert!(server.accept().await.is_none());
            });
            let (mut client, connection) = h2::client::handshake(client_io).await.unwrap();
            let driver = tokio::spawn(connection);
            let (mut reply, send) = client
                .send_request(request("https://test/page"), true)
                .unwrap();
            let id = reply.stream_id();
            drop(send);
            drop((&mut reply).await.unwrap());
            assert_eq!(reply.stream_id(), id);
            let mut promises = reply.push_promises();
            drop((reply, client));
            let (asset, pushed) = promises.push_promise().await.unwrap().unwrap().into_parts();
            assert_eq!(asset.uri().path(), "/asset");
            assert_eq!(pushed.await.unwrap().status(), 200);
            drop(promises);
            driver.await.unwrap().unwrap();
            server.await.unwrap();
        })
        .await
        .unwrap();
    });
}

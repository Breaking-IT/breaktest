//! TLS sessions: a user resumes its own sessions, never another user's.

use super::*;
use hyper::service::service_fn;
use hyper_util::rt::TokioExecutor;
use rustls::HandshakeKind;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::sign::CertifiedKey;
use std::sync::Mutex;

/// A TLS server that closes every HTTP/1.1 connection after one response, so each request
/// needs a new handshake. It records how each handshake went.
struct Server {
    port: u16,
    certificate: CertificateDer<'static>,
    handshakes: Arc<Mutex<Vec<HandshakeKind>>>,
}

/// Presents one certificate and signs the handshake with `key`.
#[derive(Debug)]
struct Identity(Arc<CertifiedKey>);

impl rustls::server::ResolvesServerCert for Identity {
    fn resolve(&self, _: rustls::server::ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.0.clone())
    }
}

/// With `forged`, the server signs the handshake with a key that does not belong to its
/// certificate, which a client that checks signatures rejects.
async fn server(alpn: &[&[u8]], forged: bool) -> Server {
    servers(alpn, forged, 1).await.remove(0)
}

/// `count` servers on their own ports with one TLS configuration, so each accepts the
/// others' sessions, as one server behind several ports would.
async fn servers(alpn: &[&[u8]], forged: bool, count: usize) -> Vec<Server> {
    let made = rcgen::generate_simple_self_signed(vec!["a.test".to_owned()]).unwrap();
    let certificates: Vec<CertificateDer<'static>> = vec![made.cert.der().clone()];
    let signer = if forged {
        rcgen::KeyPair::generate().unwrap()
    } else {
        made.signing_key
    };
    let provider = rustls::crypto::ring::default_provider();
    let key = provider
        .key_provider
        .load_private_key(PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
            signer.serialize_der(),
        )))
        .unwrap();
    let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(Identity(Arc::new(CertifiedKey::new(
            certificates.clone(),
            key,
        )))));
    config.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let mut servers = Vec::new();
    for _ in 0..count {
        servers.push(listen(acceptor.clone(), certificates[0].clone()).await);
    }
    servers
}

async fn listen(
    acceptor: tokio_rustls::TlsAcceptor,
    certificate: CertificateDer<'static>,
) -> Server {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let handshakes = Arc::new(Mutex::new(Vec::new()));
    let log = handshakes.clone();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (acceptor, log) = (acceptor.clone(), log.clone());
            tokio::spawn(async move {
                let Ok(stream) = acceptor.accept(tcp).await else {
                    return;
                };
                let session = &stream.get_ref().1;
                log.lock().unwrap().push(session.handshake_kind().unwrap());
                let h2 = session.alpn_protocol() == Some(b"h2");
                let service = service_fn(|_| async {
                    Ok::<_, std::convert::Infallible>(hyper::Response::new(Full::new(
                        Bytes::from_static(b"ok"),
                    )))
                });
                let io = TokioIo::new(stream);
                if h2 {
                    let _ = hyper::server::conn::http2::Builder::new(TokioExecutor::new())
                        .serve_connection(io, service)
                        .await;
                } else {
                    let _ = hyper::server::conn::http1::Builder::new()
                        .keep_alive(false)
                        .serve_connection(io, service)
                        .await;
                }
            });
        }
    });
    Server {
        port,
        certificate,
        handshakes,
    }
}

fn client(tls: &Arc<Tls>) -> Client {
    let settings = HttpSettings {
        hosts: [("a.test".to_owned(), "127.0.0.1".parse().unwrap())]
            .into_iter()
            .collect(),
        ..Default::default()
    };
    Client::new(
        tls.clone(),
        Default::default(),
        Arc::new(settings),
        true,
        Duration::from_secs(2),
    )
}

async fn try_get(client: &Client, server: &Server) -> Result<u16, String> {
    let mut request = Prepared {
        is_preflight: false,
        method: Method::GET,
        url: format!("https://a.test:{}/", server.port).parse().unwrap(),
        headers: Default::default(),
        body: Bytes::new(),
        keep_alive: true,
        connect_timeout: None,
        version: None,
        credentials: None,
        header_names: None,
        route: None,
        response_timeout: Duration::from_secs(3),
        queued: Default::default(),
    };
    client
        .send(&mut request, BodyMode::Keep, false)
        .await
        .map(|response| response.status)
        .map_err(|e| format!("{e:?}"))
}

async fn get(client: &Client, server: &Server) {
    assert_eq!(try_get(client, server).await, Ok(200));
}

fn run(future: impl Future<Output = ()>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, future);
}

fn kinds(server: &Server) -> Vec<HandshakeKind> {
    server.handshakes.lock().unwrap().clone()
}

const FULL: HandshakeKind = HandshakeKind::Full;
const RESUMED: HandshakeKind = HandshakeKind::Resumed;

#[test]
fn a_user_resumes_its_own_sessions_on_http11_and_auto() {
    for versions in [Versions::Http11, Versions::Auto] {
        run(async {
            let server = server(&[b"http/1.1"], false).await;
            let tls = Arc::new(Tls::new(versions, true, None).unwrap());
            let first = client(&tls);
            for _ in 0..3 {
                get(&first, &server).await;
            }
            assert_eq!(kinds(&server), [FULL, RESUMED, RESUMED], "{versions:?}");
            // A new user starts without sessions, although it shares the worker's settings.
            let second = client(&tls);
            get(&second, &server).await;
            get(&second, &server).await;
            assert_eq!(
                kinds(&server)[3..],
                [FULL, RESUMED],
                "a new user must not resume another user's session ({versions:?})"
            );
        });
    }
}

#[test]
fn sessions_are_kept_per_port() {
    run(async {
        let servers = servers(&[b"http/1.1"], false, 2).await;
        let tls = Arc::new(Tls::new(Versions::Http11, true, None).unwrap());
        let user = client(&tls);
        get(&user, &servers[0]).await;
        // The second port would accept the first port's session, but a browser does not offer it.
        get(&user, &servers[1]).await;
        get(&user, &servers[1]).await;
        get(&user, &servers[0]).await;
        assert_eq!(kinds(&servers[0]), [FULL, RESUMED]);
        assert_eq!(kinds(&servers[1]), [FULL, RESUMED]);
    });
}

#[test]
fn an_http2_user_resumes_a_new_connection() {
    run(async {
        let server = server(&[b"h2"], false).await;
        let tls = Arc::new(Tls::new(Versions::Http2, true, None).unwrap());
        let user = client(&tls);
        get(&user, &server).await;
        // The user loses its connections, as after a server close; the next one resumes.
        user.idle.borrow_mut().clear();
        get(&user, &server).await;
        assert_eq!(kinds(&server), [FULL, RESUMED]);
        get(&client(&tls), &server).await;
        assert_eq!(kinds(&server)[2..], [FULL]);
    });
}

/// A client that trusts only `server`'s certificate, through the production WebPKI verifier.
fn checking_client(server: &Server) -> Client {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(server.certificate.clone()).unwrap();
    let verifier = rustls::client::WebPkiServerVerifier::builder_with_provider(
        Arc::new(roots),
        Arc::new(rustls::crypto::ring::default_provider()),
    )
    .build()
    .unwrap();
    let mut tls = Tls::new(Versions::Http11, false, None).unwrap();
    let mut config = (*tls.http11).clone();
    config
        .dangerous()
        .set_certificate_verifier(verifier.clone());
    tls.http11 = Arc::new(config);
    tls.verifier = verifier;
    client(&Arc::new(tls))
}

#[test]
fn sessions_resume_with_certificate_checks_on() {
    run(async {
        let server = server(&[b"http/1.1"], false).await;
        let user = checking_client(&server);
        get(&user, &server).await;
        get(&user, &server).await;
        assert_eq!(kinds(&server), [FULL, RESUMED]);
    });
}

#[test]
fn without_checks_the_handshake_signature_is_not_verified() {
    run(async {
        let server = server(&[b"http/1.1"], true).await;
        let error = try_get(&checking_client(&server), &server)
            .await
            .unwrap_err();
        assert!(error.to_lowercase().contains("signature"), "{error}");
        let tls = Arc::new(Tls::new(Versions::Http11, true, None).unwrap());
        assert_eq!(try_get(&client(&tls), &server).await, Ok(200));
    });
}

/// The server's session cache, counting the sessions it resumed. QUIC does not report how a
/// handshake went, so the HTTP/3 test counts on the server.
#[derive(Debug)]
struct CountingSessions {
    cache: Arc<rustls::server::ServerSessionMemoryCache>,
    resumed: Arc<std::sync::atomic::AtomicUsize>,
}

impl rustls::server::StoresServerSessions for CountingSessions {
    fn put(&self, key: Vec<u8>, value: Vec<u8>) -> bool {
        self.cache.put(key, value)
    }
    fn get(&self, key: &[u8]) -> Option<Vec<u8>> {
        self.cache.get(key)
    }
    fn take(&self, key: &[u8]) -> Option<Vec<u8>> {
        let value = self.cache.take(key);
        if value.is_some() {
            self.resumed
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        value
    }
    fn can_cache(&self) -> bool {
        self.cache.can_cache()
    }
}

#[test]
fn an_http3_user_resumes_a_new_connection() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    run(async {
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
        config.alpn_protocols = vec![b"h3".to_vec()];
        let resumed = Arc::new(AtomicUsize::new(0));
        config.session_storage = Arc::new(CountingSessions {
            cache: rustls::server::ServerSessionMemoryCache::new(256),
            resumed: resumed.clone(),
        });
        let quic = quinn::ServerConfig::with_crypto(Arc::new(
            quinn::crypto::rustls::QuicServerConfig::try_from(config).unwrap(),
        ));
        let endpoint = quinn::Endpoint::server(quic, "127.0.0.1:0".parse().unwrap()).unwrap();
        let port = endpoint.local_addr().unwrap().port();
        let connections = Arc::new(AtomicUsize::new(0));
        let accepted = connections.clone();
        tokio::spawn(async move {
            while let Some(incoming) = endpoint.accept().await {
                accepted.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let Ok(connection) = incoming.await else {
                        return;
                    };
                    let Ok(mut h3) = h3::server::Connection::<_, Bytes>::new(
                        h3_quinn::Connection::new(connection),
                    )
                    .await
                    else {
                        return;
                    };
                    while let Ok(Some(resolver)) = h3.accept().await {
                        tokio::spawn(async move {
                            let Ok((_, mut stream)) = resolver.resolve_request().await else {
                                return;
                            };
                            let _ = stream
                                .send_response(
                                    hyper::Response::builder().status(200).body(()).unwrap(),
                                )
                                .await;
                            let _ = stream.send_data(Bytes::from_static(b"ok")).await;
                            let _ = stream.finish().await;
                        });
                    }
                });
            }
        });
        let server = Server {
            port,
            certificate: made.cert.der().clone(),
            handshakes: Default::default(),
        };
        let tls = Arc::new(Tls::new(Versions::Http3, true, None).unwrap());
        let user = client(&tls);
        get(&user, &server).await;
        assert_eq!(resumed.load(Ordering::SeqCst), 0);
        // The user loses its connection, as after a server close; the next one resumes.
        user.idle.borrow_mut().clear();
        get(&user, &server).await;
        assert_eq!(connections.load(Ordering::SeqCst), 2);
        assert_eq!(resumed.load(Ordering::SeqCst), 1);
        // A new user does not resume the first user's session.
        get(&client(&tls), &server).await;
        assert_eq!(connections.load(Ordering::SeqCst), 3);
        assert_eq!(resumed.load(Ordering::SeqCst), 1);
    });
}

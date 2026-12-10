//! TLS settings shared by all users, each user's resumable sessions, and the identity check
//! for a shared HTTP/2 connection.

use super::Net;
use rustls::client::{ClientSessionStore, Tls12ClientSessionValue, Tls13ClientSessionValue};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use std::cell::{OnceCell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

/// TLS settings shared by all users. These never resume a session; a user connects with
/// [`UserSessions`], which resumes the user's own sessions only.
pub struct Tls {
    pub(super) config: Arc<rustls::ClientConfig>,
    /// The same settings offering only HTTP/1.1, for the lean connection.
    pub(super) http11: Arc<rustls::ClientConfig>,
    /// Offering only HTTP/2.
    pub(super) http2: Arc<rustls::ClientConfig>,
    /// Offering only HTTP/3, for QUIC.
    pub(super) http3: Arc<rustls::ClientConfig>,
    pub(super) versions: Versions,
    pub(super) verifier: Arc<dyn rustls::client::danger::ServerCertVerifier>,
    pub(super) client_auth: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Versions {
    Auto,
    Http11,
    Http2,
    Http3,
}

// BoringSSL prefers hardware AES-GCM when both AES and GHASH are accelerated.
fn has_aes_gcm_hardware() -> bool {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        std::is_x86_feature_detected!("aes")
            && std::is_x86_feature_detected!("pclmulqdq")
            && std::is_x86_feature_detected!("ssse3")
    }
    #[cfg(target_arch = "aarch64")]
    {
        std::arch::is_aarch64_feature_detected!("aes")
            && std::arch::is_aarch64_feature_detected!("pmull")
    }
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64", target_arch = "aarch64")))]
    {
        false
    }
}

fn client_provider(accelerated: bool) -> rustls::crypto::CryptoProvider {
    use rustls::CipherSuite::*;

    let mut provider = rustls::crypto::ring::default_provider();
    let (aes128, aes256, chacha) = if accelerated { (0, 1, 2) } else { (1, 2, 0) };
    // Chrome offers TLS 1.3 first, then TLS 1.2 with ECDSA before RSA for each cipher.
    provider
        .cipher_suites
        .sort_by_key(|suite| match suite.suite() {
            TLS13_AES_128_GCM_SHA256 => (0, aes128, 0),
            TLS13_AES_256_GCM_SHA384 => (0, aes256, 0),
            TLS13_CHACHA20_POLY1305_SHA256 => (0, chacha, 0),
            TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256 => (1, aes128, 0),
            TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256 => (1, aes128, 1),
            TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384 => (1, aes256, 0),
            TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384 => (1, aes256, 1),
            TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256 => (1, chacha, 0),
            TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256 => (1, chacha, 1),
            _ => (2, 0, 0),
        });
    provider
}

impl Tls {
    /// `client` is the certificate chain and key this client presents when a server asks.
    pub fn new(
        versions: Versions,
        insecure: bool,
        client: Option<(
            Vec<CertificateDer<'static>>,
            rustls::pki_types::PrivateKeyDer<'static>,
        )>,
    ) -> Result<Tls, String> {
        let provider = Arc::new(client_provider(has_aes_gcm_hardware()));
        let builder = rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .expect("tls versions");
        let verifier: Arc<dyn rustls::client::danger::ServerCertVerifier> = if insecure {
            Arc::new(NoVerify(provider.clone()))
        } else {
            let mut roots = rustls::RootCertStore::empty();
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            rustls::client::WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
                .build()
                .map_err(|e| format!("cannot build TLS verifier: {e}"))?
        };
        let verified = builder
            .dangerous()
            .with_custom_certificate_verifier(verifier.clone());
        let client_auth = client.is_some();
        let mut config = match client {
            Some((chain, key)) => verified
                .with_client_auth_cert(chain, key)
                .map_err(|e| format!("the client certificate cannot be used: {e}"))?,
            None => verified.with_no_client_auth(),
        };
        config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        config.resumption = rustls::client::Resumption::disabled();
        let mut http11 = config.clone();
        http11.alpn_protocols = vec![b"http/1.1".to_vec()];
        let mut http2 = config.clone();
        http2.alpn_protocols = vec![b"h2".to_vec()];
        let mut http3 = config.clone();
        http3.alpn_protocols = vec![b"h3".to_vec()];
        Ok(Tls {
            config: Arc::new(config),
            http11: Arc::new(http11),
            http2: Arc::new(http2),
            http3: Arc::new(http3),
            versions,
            verifier,
            client_auth,
        })
    }
}

/// Which ALPN offer a connection makes.
#[derive(Clone, Copy)]
pub(super) enum Offer {
    /// HTTP/2 and HTTP/1.1, for `Versions::Auto`.
    Any,
    Http11,
    Http2,
}

/// The TLS settings of one user. A browser resumes a session on its later connections to a
/// server, so a user's first connection to a server is a full handshake and the next ones
/// resume. Users never share sessions, and like a browser's cache, sessions are kept per
/// host and port: rustls names a session by host only, so each port gets its own stores.
#[derive(Default)]
pub(super) struct UserSessions {
    ports: RefCell<Vec<(u16, Rc<PortSessions>)>>,
}

/// One user's settings and sessions for the servers on one port. Built on the first TLS
/// connection to that port.
#[derive(Default)]
struct PortSessions {
    any: OnceCell<Arc<rustls::ClientConfig>>,
    http11: OnceCell<Arc<rustls::ClientConfig>>,
    http2: OnceCell<Arc<rustls::ClientConfig>>,
    quic: OnceCell<quinn::ClientConfig>,
    /// Shared by the two offers that can end on HTTP/1.1: after an `Any` connection learns that
    /// a server speaks only HTTP/1.1, the user's next connections offer only HTTP/1.1.
    http11_sessions: OnceCell<Arc<SessionStore>>,
}

impl UserSessions {
    fn port(&self, port: u16) -> Rc<PortSessions> {
        let mut ports = self.ports.borrow_mut();
        if let Some((_, sessions)) = ports.iter().find(|(p, _)| *p == port) {
            return sessions.clone();
        }
        let sessions = Rc::<PortSessions>::default();
        ports.push((port, sessions.clone()));
        sessions
    }

    pub(super) fn config(&self, tls: &Tls, offer: Offer, port: u16) -> Arc<rustls::ClientConfig> {
        let sessions = self.port(port);
        // Every TLS 1.3 ticket holds its own copy of the server's certificate chain, so keep
        // only as many as the next connections can use. HTTP/1.1 opens parallel connections;
        // HTTP/2 usually needs a second one only after the first was closed.
        let http11_sessions = || {
            sessions
                .http11_sessions
                .get_or_init(|| Arc::new(SessionStore::new(2)))
                .clone()
        };
        let (cell, shared) = match offer {
            Offer::Any => (&sessions.any, &tls.config),
            Offer::Http11 => (&sessions.http11, &tls.http11),
            Offer::Http2 => (&sessions.http2, &tls.http2),
        };
        cell.get_or_init(|| {
            let store = match offer {
                Offer::Any | Offer::Http11 => http11_sessions(),
                Offer::Http2 => Arc::new(SessionStore::new(1)),
            };
            let mut config = (**shared).clone();
            config.resumption = rustls::client::Resumption::store(store);
            Arc::new(config)
        })
        .clone()
    }

    /// QUIC settings offering HTTP/3. Like HTTP/2, a user usually has one connection to a
    /// server and needs a second only after the first was closed.
    pub(super) fn quic(&self, tls: &Tls, port: u16) -> quinn::ClientConfig {
        self.port(port)
            .quic
            .get_or_init(|| {
                let mut config = (*tls.http3).clone();
                config.resumption =
                    rustls::client::Resumption::store(Arc::new(SessionStore::new(1)));
                quinn::ClientConfig::new(Arc::new(
                    quinn::crypto::rustls::QuicClientConfig::try_from(config)
                        .expect("TLS 1.3 is enabled"),
                ))
            })
            .clone()
    }
}

/// How many servers one user keeps sessions for; the oldest is forgotten first.
const SESSION_SERVERS: usize = 16;

/// One user's resumable sessions, by server. Like a browser, a TLS 1.3 ticket is used once.
struct SessionStore {
    tickets: usize,
    servers: Mutex<Vec<ServerSessions>>,
}

struct ServerSessions {
    name: ServerName<'static>,
    kx_hint: Option<rustls::NamedGroup>,
    tls12: Option<Tls12ClientSessionValue>,
    tls13: VecDeque<Tls13ClientSessionValue>,
}

impl SessionStore {
    fn new(tickets: usize) -> SessionStore {
        SessionStore {
            tickets,
            servers: Mutex::new(Vec::new()),
        }
    }

    fn with<T>(
        &self,
        name: &ServerName<'_>,
        f: impl FnOnce(&mut ServerSessions) -> T,
    ) -> Option<T> {
        let mut servers = self.servers.lock().unwrap();
        servers.iter_mut().find(|s| s.name == *name).map(f)
    }

    fn edit(&self, name: ServerName<'static>, f: impl FnOnce(&mut ServerSessions)) {
        let mut servers = self.servers.lock().unwrap();
        let index = match servers.iter().position(|s| s.name == name) {
            Some(index) => index,
            None => {
                if servers.len() == SESSION_SERVERS {
                    servers.remove(0);
                }
                servers.push(ServerSessions {
                    name,
                    kx_hint: None,
                    tls12: None,
                    tls13: VecDeque::new(),
                });
                servers.len() - 1
            }
        };
        f(&mut servers[index]);
    }
}

impl std::fmt::Debug for SessionStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionStore").finish_non_exhaustive()
    }
}

impl ClientSessionStore for SessionStore {
    fn set_kx_hint(&self, name: ServerName<'static>, group: rustls::NamedGroup) {
        self.edit(name, |s| s.kx_hint = Some(group));
    }

    fn kx_hint(&self, name: &ServerName<'_>) -> Option<rustls::NamedGroup> {
        self.with(name, |s| s.kx_hint).flatten()
    }

    fn set_tls12_session(&self, name: ServerName<'static>, value: Tls12ClientSessionValue) {
        self.edit(name, |s| s.tls12 = Some(value));
    }

    fn tls12_session(&self, name: &ServerName<'_>) -> Option<Tls12ClientSessionValue> {
        self.with(name, |s| s.tls12.clone()).flatten()
    }

    fn remove_tls12_session(&self, name: &ServerName<'static>) {
        self.with(name, |s| s.tls12 = None);
    }

    fn insert_tls13_ticket(&self, name: ServerName<'static>, value: Tls13ClientSessionValue) {
        let tickets = self.tickets;
        self.edit(name, |s| {
            if s.tls13.len() == tickets {
                s.tls13.pop_front();
            }
            s.tls13.push_back(value);
        });
    }

    fn take_tls13_ticket(&self, name: &ServerName<'static>) -> Option<Tls13ClientSessionValue> {
        self.with(name, |s| s.tls13.pop_back()).flatten()
    }
}

/// Without certificate checks a load test only needs the session keys. It accepts any
/// certificate and skips the server's handshake signature, which costs the client a public-key
/// operation per connection (an RSA-4096 verification on some servers). Nothing changes on the
/// wire: the server still signs, and the offered signature schemes stay the same.
#[derive(Debug)]
struct NoVerify(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for NoVerify {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// The TLS identity belongs to the physical connection, not a pooled hostname alias.
pub(super) struct H2Authority {
    pub(super) host: Box<str>,
    pub(super) certificates: Vec<CertificateDer<'static>>,
}

impl Net {
    pub(super) fn h2_authority(
        &self,
        host: &str,
        certificates: &[CertificateDer<'static>],
    ) -> Arc<H2Authority> {
        let mut last = self.last_h2_authority.borrow_mut();
        if let Some(authority) = last.upgrade()
            && authority.host.as_ref() == host
            && authority.certificates == certificates
        {
            return authority;
        }
        let authority = Arc::new(H2Authority {
            host: host.into(),
            certificates: certificates.to_vec(),
        });
        *last = Arc::downgrade(&authority);
        authority
    }
}

impl H2Authority {
    pub(super) fn covers(&self, tls: &Tls, host: &str) -> bool {
        let Ok(name) = ServerName::try_from(host) else {
            return false;
        };
        let Some((leaf, chain)) = self.certificates.split_first() else {
            return false;
        };
        // Even without certificate checks (the default), unrelated names never share a connection.
        let Ok(parsed) = rustls::server::ParsedCertificate::try_from(leaf) else {
            return false;
        };
        rustls::client::verify_server_name(&parsed, &name).is_ok()
            && tls
                .verifier
                .verify_server_cert(leaf, chain, &name, &[], UnixTime::now())
                .is_ok()
    }
}

#[cfg(test)]
mod cipher_order_tests {
    use super::*;

    #[test]
    fn client_hello_follows_chrome_order_with_and_without_accelerated_aes() {
        for (accelerated, expected) in [
            (
                true,
                [
                    0x1301, 0x1302, 0x1303, 0xc02b, 0xc02f, 0xc02c, 0xc030, 0xcca9, 0xcca8,
                ],
            ),
            (
                false,
                [
                    0x1303, 0x1301, 0x1302, 0xcca9, 0xcca8, 0xc02b, 0xc02f, 0xc02c, 0xc030,
                ],
            ),
        ] {
            let config =
                rustls::ClientConfig::builder_with_provider(Arc::new(client_provider(accelerated)))
                    .with_safe_default_protocol_versions()
                    .unwrap()
                    .with_root_certificates(rustls::RootCertStore::empty())
                    .with_no_client_auth();
            let mut client =
                rustls::ClientConnection::new(Arc::new(config), "localhost".try_into().unwrap())
                    .unwrap();
            let mut hello = Vec::new();
            client.write_tls(&mut hello).unwrap();
            let mut server = rustls::server::Acceptor::default();
            server.read_tls(&mut hello.as_slice()).unwrap();
            let accepted = server.accept().unwrap().unwrap();
            let offered: Vec<_> = accepted
                .client_hello()
                .cipher_suites()
                .iter()
                .copied()
                .map(u16::from)
                .filter(|id| *id != 0x00ff)
                .collect(); // renegotiation SCSV
            assert_eq!(offered, expected);
        }
    }
}

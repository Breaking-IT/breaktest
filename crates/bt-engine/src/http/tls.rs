//! TLS settings shared by all users, and the identity check for a shared HTTP/2 connection.

use super::Net;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use std::sync::Arc;

/// TLS settings shared by all users. Sessions are not resumed across users: every new
/// connection is a full handshake.
pub struct Tls {
    pub(super) config: Arc<rustls::ClientConfig>,
    /// The same settings offering only HTTP/1.1, for the lean connection.
    pub(super) http11: Arc<rustls::ClientConfig>,
    /// Offering only HTTP/2.
    pub(super) http2: Arc<rustls::ClientConfig>,
    /// The same settings for QUIC, offering HTTP/3.
    pub(super) quic: quinn::ClientConfig,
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
        let quic = quinn::ClientConfig::new(Arc::new(
            quinn::crypto::rustls::QuicClientConfig::try_from(http3).expect("TLS 1.3 is enabled"),
        ));
        Ok(Tls {
            config: Arc::new(config),
            http11: Arc::new(http11),
            http2: Arc::new(http2),
            quic,
            versions,
            verifier,
            client_auth,
        })
    }
}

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
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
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

//! A minimal HTTP/3 server for measurements: answers every request with a 1 KB body.
//!
//!     cargo run --release -p bt-engine --example h3_server        (UDP 127.0.0.1:18445)

use bytes::Bytes;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::sync::Arc;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let made = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let cert: CertificateDer<'static> = made.cert.der().clone();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(made.signing_key.serialize_der()));
    let mut tls = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .unwrap();
    tls.alpn_protocols = vec![b"h3".to_vec()];
    let mut config = quinn::ServerConfig::with_crypto(Arc::new(quinn::crypto::rustls::QuicServerConfig::try_from(tls).unwrap()));
    Arc::get_mut(&mut config.transport).unwrap().max_idle_timeout(Some(std::time::Duration::from_secs(120).try_into().unwrap()));
    let endpoint = quinn::Endpoint::server(config, "127.0.0.1:18445".parse().unwrap()).expect("UDP port 18445 is in use");
    println!("HTTP/3 server on https://localhost:18445");
    let body = Bytes::from(vec![b'x'; 1024]);
    while let Some(incoming) = endpoint.accept().await {
        let body = body.clone();
        tokio::spawn(async move {
            let Ok(connection) = incoming.await else { return };
            let Ok(mut h3) = h3::server::Connection::<_, Bytes>::new(h3_quinn::Connection::new(connection)).await else { return };
            while let Ok(Some(resolver)) = h3.accept().await {
                let body = body.clone();
                tokio::spawn(async move {
                    let Ok((_request, mut stream)) = resolver.resolve_request().await else { return };
                    let _ = stream.send_response(hyper::Response::builder().status(200).body(()).unwrap()).await;
                    let _ = stream.send_data(body).await;
                    let _ = stream.finish().await;
                });
            }
        });
    }
}

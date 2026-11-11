//! Local HTTPS-only fixture for the k6/BreakTest comparison. Never contacts remote hosts.
use bytes::Bytes;
use http_body_util::Full;
use hyper::{Request,Response,body::Incoming,service::service_fn};
use hyper_util::rt::TokioIo;
use rustls::pki_types::{PrivateKeyDer,PrivatePkcs8KeyDer};
use std::sync::{Arc,atomic::{AtomicU64,Ordering}};

fn main()->Result<(),Box<dyn std::error::Error>> {
    let port=std::env::args().nth(1).unwrap_or_else(||"18443".into()).parse::<u16>()?;
    let made=rcgen::generate_simple_self_signed(vec!["localhost".into(),"127.0.0.1".into()])?;
    let mut tls=rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider())).with_safe_default_protocol_versions()?.with_no_client_auth().with_single_cert(vec![made.cert.der().clone()],PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(made.signing_key.serialize_der())))?;
    tls.alpn_protocols=vec![b"http/1.1".to_vec()];
    let counts=Arc::new((0..40).map(|_|AtomicU64::new(0)).collect::<Vec<_>>());
    let connections=Arc::new(AtomicU64::new(0));
    let runtime=tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async move {
        let listener=tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST,port)).await?;
        let acceptor=tokio_rustls::TlsAcceptor::from(Arc::new(tls));
        let payload=Bytes::from(vec![b'x';256]);
        println!("HTTPS mock listening on https://127.0.0.1:{port} (HTTP/1.1, 256-byte body)");
        loop {
            let (socket,_)=listener.accept().await?;socket.set_nodelay(true)?;
            let acceptor=acceptor.clone();let counts=counts.clone();let connections=connections.clone();let payload=payload.clone();
            tokio::spawn(async move {
                let Ok(socket)=acceptor.accept(socket).await else{return;};connections.fetch_add(1,Ordering::Relaxed);
                let service=service_fn(move |req:Request<Incoming>| {
                    let path=req.uri().path();
                    let (status,body)=if path=="/__stats" {
                        (200,Bytes::from(serde_json::json!({"counts":counts.iter().map(|v|v.load(Ordering::Relaxed)).collect::<Vec<_>>(),"connections":connections.load(Ordering::Relaxed)}).to_string()))
                    } else if path=="/__reset" {
                        for count in counts.iter(){count.store(0,Ordering::Relaxed);}connections.store(0,Ordering::Relaxed);(200,Bytes::from_static(b"reset"))
                    } else if let Some(index)=path.strip_prefix("/request/").and_then(|s|s.parse::<usize>().ok()).filter(|n|*n<40) {
                        counts[index].fetch_add(1,Ordering::Relaxed);(200,payload.clone())
                    } else {(404,Bytes::from_static(b"not found"))};
                    async move {Ok::<_,std::convert::Infallible>(Response::builder().status(status).header("content-type","application/octet-stream").body(Full::new(body)).unwrap())}
                });
                let _=hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(socket),service).await;
            });
        }
        #[allow(unreachable_code)] Ok::<(),std::io::Error>(())
    })?;
    Ok(())
}

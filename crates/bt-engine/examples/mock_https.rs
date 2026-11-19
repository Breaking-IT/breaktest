//! Local HTTPS-only fixture for the k6/BreakTest comparison. Never contacts remote hosts.
use bytes::Bytes;
use base64::Engine;
use http_body_util::Full;
use hyper::{Request,Response,body::Incoming,service::service_fn};
use hyper_util::rt::{TokioIo,TokioExecutor};
use rustls::pki_types::{PrivateKeyDer,PrivatePkcs8KeyDer};
use std::sync::{Arc,Mutex,atomic::{AtomicU64,AtomicBool,Ordering}};

fn main()->Result<(),Box<dyn std::error::Error>> {
    let port=std::env::args().nth(1).unwrap_or_else(||"18443".into()).parse::<u16>()?;
    let compressed = std::env::args().nth(2).map(|p| std::fs::read(p)).transpose()?;
    let small = std::env::args().nth(3).map(|p| std::fs::read(p)).transpose()?.map(Bytes::from);
    let tiny = std::env::args().nth(4).map(|p| std::fs::read(p)).transpose()?.map(Bytes::from);
    let variants = std::env::args().nth(5).filter(|p| p != "-").map(|p| -> Result<Arc<Vec<Bytes>>,Box<dyn std::error::Error>> {
        let paths:Vec<String>=serde_json::from_slice(&std::fs::read(p)?)?;
        if paths.is_empty() {return Err("empty variant manifest".into());}
        Ok(Arc::new(paths.into_iter().map(|p|std::fs::read(p).map(Bytes::from)).collect::<Result<Vec<_>,_>>()?))
    }).transpose()?;
    // Optional page manifest: ten prebuilt assets, each with its own encoding.
    let assets = std::env::args().nth(6).map(|p| -> Result<Arc<Vec<(Bytes,bool)>>,Box<dyn std::error::Error>> {
        let entries:Vec<(String,bool)>=serde_json::from_slice(&std::fs::read(p)?)?;
        if entries.len()!=10 {return Err("page manifest needs ten assets".into());}
        Ok(Arc::new(entries.into_iter().map(|(p,gz)|std::fs::read(p).map(|b|(Bytes::from(b),gz))).collect::<Result<Vec<_>,_>>()?))
    }).transpose()?;
    let counters=Arc::new(Mutex::new(std::collections::HashMap::<String,u64>::new()));
    let active_assets=Arc::new(AtomicU64::new(0));
    let peak_assets=Arc::new(AtomicU64::new(0));
    // Only validation runs add latency, to prove actual overlap independently of client APIs.
    let asset_delay=std::env::var("BENCH_ASSET_DELAY_MS").ok().and_then(|s|s.parse::<u64>().ok()).unwrap_or(0);
    let variant_count=Arc::new(AtomicU64::new(0));
    let made=rcgen::generate_simple_self_signed(vec!["localhost".into(),"127.0.0.1".into()])?;
    let mut tls=rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider())).with_safe_default_protocol_versions()?.with_no_client_auth().with_single_cert(vec![made.cert.der().clone()],PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(made.signing_key.serialize_der())))?;
    let http2 = std::env::var("BENCH_HTTP_VERSION").is_ok_and(|v| v == "2");
    tls.alpn_protocols=if http2 {vec![b"h2".to_vec(),b"http/1.1".to_vec()]} else {vec![b"http/1.1".to_vec()]};
    let h2_requests=Arc::new(AtomicU64::new(0));
    let h1_requests=Arc::new(AtomicU64::new(0));
    let data_connections=Arc::new(AtomicU64::new(0));
    let counts=Arc::new((0..40).map(|_|AtomicU64::new(0)).collect::<Vec<_>>());
    let audit_errors=Arc::new(AtomicU64::new(0));
    let connections=Arc::new(AtomicU64::new(0));
    // Keep accepting independently of TLS handshakes and response work during ramps.
    let workers=tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build()?;
    let runtime=tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async move {
        let listener=tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST,port)).await?;
        let acceptor=tokio_rustls::TlsAcceptor::from(Arc::new(tls));
        let gzip = compressed.is_some();
        let payload=Bytes::from(compressed.unwrap_or_else(||vec![b'x';256]));
        println!("HTTPS mock listening on https://127.0.0.1:{port} (HTTP/1.1, prebuilt response bodies)");
        loop {
            let Ok((socket,_))=listener.accept().await else {continue;}; if socket.set_nodelay(true).is_err() {continue;}
            let acceptor=acceptor.clone();let counts=counts.clone();let connections=connections.clone();let payload=payload.clone();let small=small.clone();let tiny=tiny.clone();let audit_errors=audit_errors.clone();let variants=variants.clone();let variant_count=variant_count.clone();let assets=assets.clone();let counters=counters.clone();let active_assets=active_assets.clone();let peak_assets=peak_assets.clone();
            let Ok(socket)=socket.into_std() else {continue;};
            let (h2_requests,h1_requests,data_connections)=(h2_requests.clone(),h1_requests.clone(),data_connections.clone());
            workers.spawn(async move {
                let Ok(socket)=tokio::net::TcpStream::from_std(socket) else {return;};
                let Ok(socket)=acceptor.accept(socket).await else{return;};connections.fetch_add(1,Ordering::Relaxed);
                let negotiated_h2=socket.get_ref().1.alpn_protocol()==Some(b"h2");
                let has_data=AtomicBool::new(false);
                let previous_counter=AtomicU64::new(0);
                let service=service_fn(move |req:Request<Incoming>| {
                    let path=req.uri().path();
                    let asset_index=path.strip_prefix("/request/").and_then(|s|s.parse::<usize>().ok()).filter(|i|assets.is_some() && (6..26).contains(i));
                    let encoded = asset_index.map(|i|assets.as_ref().unwrap()[(i-6)%10].1).unwrap_or(gzip && path.starts_with("/request/"));
                    let (status,body)=if path=="/__stats" {
                        (200,Bytes::from(serde_json::json!({"h2Requests":h2_requests.load(Ordering::Relaxed),"h1Requests":h1_requests.load(Ordering::Relaxed),"dataConnections":data_connections.load(Ordering::Relaxed),"counts":counts.iter().map(|v|v.load(Ordering::Relaxed)).collect::<Vec<_>>(),"peakConcurrentAssets":peak_assets.load(Ordering::Relaxed),"auditedUsers":counters.lock().unwrap().len(),"variantRequests":variant_count.load(Ordering::Relaxed),"auditErrors":audit_errors.load(Ordering::Relaxed),"connections":connections.load(Ordering::Relaxed)}).to_string()))
                    } else if path=="/__reset" {
                        h2_requests.store(0,Ordering::Relaxed);h1_requests.store(0,Ordering::Relaxed);data_connections.store(0,Ordering::Relaxed);
                        counters.lock().unwrap().clear();peak_assets.store(0,Ordering::Relaxed);variant_count.store(0,Ordering::Relaxed);audit_errors.store(0,Ordering::Relaxed);for count in counts.iter(){count.store(0,Ordering::Relaxed);}connections.store(0,Ordering::Relaxed);(200,Bytes::from_static(b"reset"))
                    } else if let Some(index)=path.strip_prefix("/request/").and_then(|s|s.parse::<usize>().ok()).filter(|n|*n<40) {
                        counts[index].fetch_add(1,Ordering::Relaxed);
                        if !has_data.swap(true,Ordering::Relaxed) {data_connections.fetch_add(1,Ordering::Relaxed);}
                        let is_h2=req.version()==hyper::Version::HTTP_2;
                        if is_h2 {h2_requests.fetch_add(1,Ordering::Relaxed);} else {h1_requests.fetch_add(1,Ordering::Relaxed);}
                        let mut valid=!http2 || is_h2;
                        if small.is_some() {
                            valid &= req.headers().get("accept-encoding").and_then(|v|v.to_str().ok()).is_some_and(|v|v.contains("gzip"));
                            if index%3==0 && asset_index.is_none() {
                                let decoded=req.headers().get("x-bench-encoded").and_then(|v|base64::engine::general_purpose::STANDARD.decode(v.as_bytes()).ok()).and_then(|v|String::from_utf8(v).ok()).unwrap_or_default();
                                let fields=decoded.split('|').collect::<Vec<_>>();
                                let user=req.headers().get("x-bench-user").and_then(|v|v.to_str().ok()).unwrap_or("");
                                let mut users=counters.lock().unwrap();
                                let previous=if assets.is_some() {if user.is_empty(){valid=false;} *users.get(user).unwrap_or(&0)} else {previous_counter.load(Ordering::Relaxed)};
                                valid &= fields.len()==4 && fields[0]=="benchmark-token-0123456789" && fields[1].parse::<u64>().ok()==Some(previous+1) && fields[2].len()==24 && fields[2].ends_with('Z') && fields[3].parse::<u32>().is_ok_and(|v|v<1000000);
                                if assets.is_some(){users.insert(user.to_owned(),previous+1);} else {previous_counter.fetch_add(1,Ordering::Relaxed);}
                            }
                        }
                        if !valid {audit_errors.fetch_add(1,Ordering::Relaxed);}
                        let body=if let Some(i)=asset_index {&assets.as_ref().unwrap()[(i-6)%10].0} else {match index%3 {1=>small.as_ref().unwrap_or(&payload),2=>tiny.as_ref().unwrap_or(&payload),_=>match &variants {Some(v)=>&v[variant_count.fetch_add(1,Ordering::Relaxed) as usize%v.len()],None=>&payload}}};
                        (if valid {200} else {400},body.clone())
                    } else {(404,Bytes::from_static(b"not found"))};
                    let active=active_assets.clone();
                    if asset_index.is_some(){let n=active.fetch_add(1,Ordering::Relaxed)+1;peak_assets.fetch_max(n,Ordering::Relaxed);}
                    async move {
                        if asset_index.is_some(){if asset_delay>0 {tokio::time::sleep(std::time::Duration::from_millis(asset_delay)).await;}active.fetch_sub(1,Ordering::Relaxed);}
                        Ok::<_,std::convert::Infallible>({let mut builder=Response::builder().status(status).header("content-type","application/octet-stream"); if encoded {builder=builder.header("content-encoding","gzip");} builder.body(Full::new(body)).unwrap()})}
                });
                if negotiated_h2 {
                    let _=hyper::server::conn::http2::Builder::new(TokioExecutor::new()).max_concurrent_streams(100).serve_connection(TokioIo::new(socket),service).await;
                } else {
                    let _=hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(socket),service).await;
                }
            });
        }
        #[allow(unreachable_code)] Ok::<(),std::io::Error>(())
    })?;
    Ok(())
}

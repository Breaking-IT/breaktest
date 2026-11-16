//! Request parity: wire bytes, connection queues, response retention and reporting.
use bt_engine::{Options, Summary};
use bt_engine::metrics::Kind;
use std::{sync::{Arc,Mutex,atomic::{AtomicUsize,Ordering}}, time::Duration};
use tokio::io::{AsyncReadExt,AsyncWriteExt};

struct Server { url: String, heads: Arc<Mutex<Vec<String>>>, peak: Arc<AtomicUsize>, connections: Arc<AtomicUsize> }
fn server(delay: Duration, body: &'static str, status: u16) -> Server {
    let heads=Arc::new(Mutex::new(Vec::new()));let active=Arc::new(AtomicUsize::new(0));let peak=Arc::new(AtomicUsize::new(0));let connections=Arc::new(AtomicUsize::new(0));
    let (tx,rx)=std::sync::mpsc::channel();
    let (h,a,p,c)=(heads.clone(),active.clone(),peak.clone(),connections.clone());
    std::thread::spawn(move||tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async move{
        let l=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();tx.send(l.local_addr().unwrap()).unwrap();
        loop { let Ok((mut socket,_))=l.accept().await else{return};c.fetch_add(1,Ordering::Relaxed);let(h,a,p)=(h.clone(),a.clone(),p.clone());
            tokio::spawn(async move { loop {
                let mut head=Vec::new();let mut byte=[0];
                while !head.ends_with(b"\r\n\r\n") { if socket.read_exact(&mut byte).await.is_err(){return}head.push(byte[0]); }
                h.lock().unwrap().push(String::from_utf8_lossy(&head).into_owned());let n=a.fetch_add(1,Ordering::Relaxed)+1;p.fetch_max(n,Ordering::Relaxed);
                tokio::time::sleep(delay).await;
                let response=format!("HTTP/1.1 {status} Status\r\nContent-Length: {}\r\nContent-Type: text/plain\r\n\r\n{body}",body.len());
                let sent=socket.write_all(response.as_bytes()).await;a.fetch_sub(1,Ordering::Relaxed);if sent.is_err(){return}
            }});
        }
    }));
    Server{url:format!("http://{}",rx.recv().unwrap()),heads,peak,connections}
}
fn run(yaml:&str)->Summary { run_with(yaml,|_|{}) }
/// Runs the plan's test `test`; `change` adjusts the compiled program first.
fn run_with(yaml:&str,change:impl FnOnce(&mut bt_engine::Program))->Summary {
    let loaded=bt_plan::check_text(std::path::Path::new("/tmp/wp1-plan.yaml"),yaml);
    assert!(!loaded.has_errors(),"{:?}",loaded.diagnostics);
    let mut program=bt_engine::compile(&loaded).unwrap_or_else(|e|panic!("{e:?}"));
    change(&mut program);
    bt_engine::run(Arc::new(program),&Options{test:Some("test".into()),workers:Some(1),insecure:true,validate:false,quiet:true,writer:None,events:false,csv:None,stop:None}).unwrap()
}
fn plan(url:&str,extra:&str,steps:&str)->String {format!("version: 3\nname: WP1\nprofiles:\n  local:\n    http: {{baseUrl: '{url}'{extra}}}\nflows:\n  main:\n    onError: continue\n    steps:\n{steps}\ntests:\n  test:\n    duration: 30s\n    flows: [{{flow: main, loops: 1}}]\n")}
#[test]
fn h1_connection_limit_excludes_queue_from_timeout_and_timing() {
    let s=server(Duration::from_millis(40),"ok",200);
    let requests=(0..18).map(|n|format!("            - request: {{name: r{n}, path: /, timeout: 150ms}}\n")).collect::<String>();
    let yaml=plan(&s.url,", maxConnectionsPerHost: 2",&format!("      - parallel:\n          maxConcurrency: 18\n          steps:\n{requests}"));
    let result=run(&yaml);assert_eq!(result.requests(),18);assert_eq!(result.errors(),0,"{result}");
    assert_eq!(s.peak.load(Ordering::Relaxed),2);assert_eq!(s.connections.load(Ordering::Relaxed),2);
    assert!(result.entries.values().all(|stats| stats.times.max() < 150_000), "queue time leaked into request timing");
}
#[test]
fn header_names_are_preserved_and_last_spelling_wins() {
    let s=server(Duration::ZERO,"ok",200);
    let yaml=plan(&s.url,"","      - request: {path: /, headers: {X-Custom-Case: value, x-MiXeD: original}}\n      - request: {path: /, headers: {X-Custom-Case: second}, before: [{script: {inline: 'request.setHeader(\"x-Script-Case\", \"script\");'}}]}\n").replace("  local:\n", "  local:\n    headers: {x-custom-case: default}\n");
    assert_eq!(run(&yaml).errors(),0);
    let h=s.heads.lock().unwrap();assert!(h[0].contains("X-Custom-Case: value\r\n"));assert!(h[0].contains("x-MiXeD: original\r\n"));assert!(!h[0].contains("x-custom-case: default"));assert!(h[1].contains("x-Script-Case: script\r\n"));assert_eq!(s.connections.load(Ordering::Relaxed),1);
}
#[test]
fn reporting_is_applied_after_hooks_and_assertions_without_disabling_error_actions() {
    let s=server(Duration::ZERO,"payload",200);
    let yaml=plan(&s.url,"",r#"      - transaction:
          name: parent
          steps:
            - request: {name: hidden, path: /, report: never, assert: [{contains: missing}], after: [{script: {inline: 'vars.set("ran", "yes");'}}]}
            - request: {name: successful, path: /, report: onError}
            - request: {name: failed, path: /, report: onError, assert: [{contains: missing}]}
      - if:
          condition: '${ran} == "yes"'
          then:
            - request: {name: after-hook, path: /}
"#);
    let result=run(&yaml);assert_eq!(result.requests(),2);assert_eq!(result.entries[&(Kind::Transaction,"parent".into())].errors,1);assert!(!result.entries.contains_key(&(Kind::Request,"hidden".into())));
    let yaml=plan(&s.url,"","      - transaction: {name: ignored, steps: [{request: {path: /, report: never, assert: [{contains: missing}]}}]}\n");
    let result=run(&yaml);assert_eq!(result.requests(),0);assert_eq!(result.entries[&(Kind::Transaction,"ignored".into())].errors,0);
}
#[test]
fn discard_still_allows_analysis_and_scoped_proxy_source_and_hosts_work() {
    let a=server(Duration::ZERO,"alpha",200);let b=server(Duration::ZERO,"beta",200);
    let steps=format!("      - request: {{url: 'http://unresolvable.invalid/a', proxy: {{url: '{}'}}, sourceAddress: 127.0.0.1, response: discard, assert: [{{contains: alpha}}]}}\n      - request: {{url: 'http://unresolvable.invalid/b', proxy: {{url: '{}'}}, assert: [{{contains: beta}}]}}\n",a.url,b.url);
    let result=run(&plan(&a.url,"",&steps));assert_eq!(result.errors(),0,"{result}");assert!(a.heads.lock().unwrap()[0].starts_with("GET http://unresolvable.invalid/a HTTP/1.1"));
}
#[test]
fn invalid_request_options_are_rejected_before_running() {
    let loaded=bt_plan::check_text(std::path::Path::new("/tmp/wp1-invalid.yaml"),&plan("http://localhost",", maxConnectionsPerHost: 0","      - request: {path: /, sourceAddress: invalid, proxy: {url: socks://localhost}}\n"));
    for code in ["connection-limit","address","proxy"]{assert!(loaded.diagnostics.iter().any(|d|d.code==code),"{:?}",loaded.diagnostics);}
}

#[test]
fn keep_on_error_buffers_only_error_status_when_no_analysis_needs_the_body() {
    use bt_engine::http::{BodyMode,Client,Prepared,Tls,Versions};
    let ok=server(Duration::ZERO,"successful body",200);let bad=server(Duration::ZERO,"error body",503);
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
        let client=Client::new(Arc::new(Tls::new(Versions::Http11,true,None).unwrap()),Default::default(),Default::default(),false,Duration::from_secs(1));
        for (url,mode,expected) in [(&ok.url,BodyMode::OnError,""),(&bad.url,BodyMode::OnError,"error body"),(&ok.url,BodyMode::Keep,"successful body"),(&bad.url,BodyMode::Discard,"")] {
            let mut request=Prepared {method:http::Method::GET,url:url.parse().unwrap(),headers:vec![],body:bytes::Bytes::new(),keep_alive:true,connect_timeout:None,version:None,credentials:None,header_names:Default::default(),route:None,response_timeout:Duration::from_secs(1),queued:std::cell::Cell::new(Duration::ZERO)};
            let response=client.send(&mut request,mode,false).await.unwrap();assert_eq!(response.body.as_ref(),expected.as_bytes());
        }
    });
}
fn tls_config(alpn:&[u8])->rustls::ServerConfig {
    use rustls::pki_types::{CertificateDer,PrivateKeyDer,PrivatePkcs8KeyDer};
    let made=rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();let cert:CertificateDer<'static>=made.cert.der().clone();let key=PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(made.signing_key.serialize_der()));
    let mut config=rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider())).with_safe_default_protocol_versions().unwrap().with_no_client_auth().with_single_cert(vec![cert],key).unwrap();config.alpn_protocols=vec![alpn.to_vec()];config
}
#[test]
fn parallel_http2_uses_one_connection_and_is_not_limited_to_h1_slots() {
    use hyper::service::service_fn;use http_body_util::Full;use bytes::Bytes;use hyper_util::rt::{TokioIo,TokioExecutor};
    let connections=Arc::new(AtomicUsize::new(0));let active=Arc::new(AtomicUsize::new(0));let peak=Arc::new(AtomicUsize::new(0));let(c,a,p)=(connections.clone(),active.clone(),peak.clone());let(tx,rx)=std::sync::mpsc::channel();
    std::thread::spawn(move||tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async move{
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();tx.send(listener.local_addr().unwrap().port()).unwrap();let acceptor=tokio_rustls::TlsAcceptor::from(Arc::new(tls_config(b"h2")));
        loop {let Ok((tcp,_))=listener.accept().await else{return};c.fetch_add(1,Ordering::Relaxed);let(acceptor,a,p)=(acceptor.clone(),a.clone(),p.clone());tokio::spawn(async move {
            let stream=acceptor.accept(tcp).await.unwrap();let service=service_fn(move |_req|{let(a,p)=(a.clone(),p.clone());async move{let n=a.fetch_add(1,Ordering::Relaxed)+1;p.fetch_max(n,Ordering::Relaxed);tokio::time::sleep(Duration::from_millis(50)).await;a.fetch_sub(1,Ordering::Relaxed);Ok::<_,std::convert::Infallible>(hyper::Response::new(Full::new(Bytes::from_static(b"ok"))))}});
            let _=hyper::server::conn::http2::Builder::new(TokioExecutor::new()).serve_connection(TokioIo::new(stream),service).await;
        });}
    }));
    let url=format!("https://localhost:{}",rx.recv().unwrap());let steps=(0..8).map(|n|format!("            - request: {{name: h{n}, path: /}}\n")).collect::<String>();
    let result=run(&plan(&url,", maxConnectionsPerHost: 2",&format!("      - parallel:\n          maxConcurrency: 8\n          steps:\n{steps}")));assert_eq!(result.errors(),0,"{result}");assert_eq!(connections.load(Ordering::Relaxed),1);assert!(peak.load(Ordering::Relaxed)>2);
    // Pool publication must not make the first multiplexed response look reused.
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, async {
        use bt_engine::http::{BodyMode, Client, Prepared, Tls, Versions};
        let client = Client::new(Arc::new(Tls::new(Versions::Http2, true, None).unwrap()), Default::default(),
            Arc::new(bt_engine::settings::HttpSettings { max_connections_per_host: Some(2), ..Default::default() }), false, Duration::from_secs(2));
        client.capture.set(true);
        let mut request = Prepared { method: http::Method::GET, url: url.parse().unwrap(), headers: vec![], body: bytes::Bytes::new(),
            keep_alive: true, connect_timeout: None, version: None, credentials: None, header_names: None, route: None,
            response_timeout: Duration::from_secs(2), queued: Default::default() };
        let first = client.send(&mut request, BodyMode::Keep, false).await.unwrap().stats.unwrap();
        let second = client.send(&mut request, BodyMode::Keep, false).await.unwrap().stats.unwrap();
        assert!(!first.reused);
        assert!(first.connection.ssl_ms.is_some());
        assert!(second.reused);
        assert!(second.connection.ssl_ms.is_none());
        assert_eq!(first.connection.source, second.connection.source);
    });
}

#[test]
fn negotiated_https_h1_preserves_casing_on_the_first_request() {
    let (tx,rx)=std::sync::mpsc::channel();let (sent,received)=std::sync::mpsc::channel();
    std::thread::spawn(move||tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async move{
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();tx.send(listener.local_addr().unwrap().port()).unwrap();
        let (tcp,_)=listener.accept().await.unwrap();let acceptor=tokio_rustls::TlsAcceptor::from(Arc::new(tls_config(b"http/1.1")));let mut socket=acceptor.accept(tcp).await.unwrap();let mut head=Vec::new();let mut byte=[0];while !head.ends_with(b"\r\n\r\n"){socket.read_exact(&mut byte).await.unwrap();head.push(byte[0]);}sent.send(String::from_utf8(head).unwrap()).unwrap();socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").await.unwrap();
    }));
    let url=format!("https://localhost:{}",rx.recv().unwrap());let result=run(&plan(&url,"","      - request: {path: /, headers: {X-First-TLS: preserved}}\n"));assert_eq!(result.errors(),0,"{result}");assert!(received.recv().unwrap().contains("X-First-TLS: preserved\r\n"));
}

#[test]
fn scoped_auth_and_fixed_hosts_override_defaults_without_changing_other_requests() {
    let s=server(Duration::ZERO,"ok",200);let port=s.url.rsplit(':').next().unwrap();
    let yaml=plan(&s.url,"",&format!(r#"      - request:
          url: http://alias.test:{port}/
          hosts: {{alias.test: 127.0.0.1}}
          auth: [{{url: 'http://${{host}}', username: one, password: pass}}]
      - request:
          url: http://alias.test:{port}/
          hosts: {{alias.test: 127.0.0.1}}
          auth: [{{url: '', username: two, password: pass}}]
"#)).replace("  local:\n", "  local:\n    variables: {host: alias.test}\n");
    assert_eq!(run(&yaml).errors(),0);let heads=s.heads.lock().unwrap();assert!(heads[0].contains("authorization: Basic b25lOnBhc3M="));assert!(heads[1].contains("authorization: Basic dHdvOnBhc3M="));assert_eq!(s.connections.load(Ordering::Relaxed),1);
}
#[test]
fn ignored_failure_still_stops_the_user_when_requested() {
    let s=server(Duration::ZERO,"ok",200);
    let yaml=plan(&s.url,"","      - request: {name: ignored, path: /, report: never, assert: [{contains: missing}]}\n      - request: {name: never-reached, path: /}\n").replace("loops: 1","loops: 2");
    // Stopping the user is not a flow setting any more; the engine still does it when told.
    let result=run_with(&yaml,|program|program.flows["main"].on_error=bt_engine::program::OnError::StopUser);assert_eq!(result.requests(),0);assert_eq!(s.heads.lock().unwrap().len(),1);
}

#[test]
fn implicit_connection_gate_covers_flow_containers_fragments_and_lifecycle() {
    let parallel = "{parallel: {steps: [{request: {path: /}}]}}";
    let wrappers = [
        format!("- {parallel}"),
        format!("- once: [{parallel}]"),
        format!("- choose: {{by: random, options: [{{steps: [{parallel}]}}]}}"),
    ];
    for field in ["steps", "setup", "teardown"] {
        for steps in &wrappers {
            let empty_steps = if field == "steps" { "" } else { "    steps: []\n" };
            let yaml = format!("version: 3\nname: nested\nprofiles: {{local: {{http: {{baseUrl: 'http://localhost'}}}}}}\nflows:\n  main:\n{empty_steps}    {field}:\n      {steps}\n");
            let loaded = bt_plan::check_text(std::path::Path::new("/tmp/gate.yaml"), &yaml);
            assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
            assert_eq!(bt_engine::compile(&loaded).unwrap().http.max_connections_per_host, Some(6), "{field}: {steps}");
        }
    }
    for (fragment, expected) in [(format!("shared:\n  transactions:\n    shared:\n      steps: [{parallel}]\n"), Some(6)), (String::new(), None)] {
        let yaml = format!("version: 3\nname: fragments\nprofiles: {{local: {{http: {{baseUrl: 'http://localhost'}}}}}}\n{fragment}flows:\n  main:\n    steps: [{{request: {{path: /}}}}]\n");
        let loaded = bt_plan::check_text(std::path::Path::new("/tmp/gate.yaml"), &yaml);
        assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
        assert_eq!(bt_engine::compile(&loaded).unwrap().http.max_connections_per_host, expected);
    }
}

#[test]
fn tls_h1_fragmented_records_keep_discard_and_both_eof_styles() {
    use bt_engine::http::{BodyMode, Client, Prepared, Tls, Versions};
    use bytes::Bytes;
    // Non-compressible binary data exercises many TLS records and rejects accidental text copying.
    let mut state = 123456789u32;
    let body: Vec<u8> = (0..192 * 1024).map(|_| {
        state ^= state << 13; state ^= state >> 17; state ^= state << 5; state as u8
    }).collect();
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    std::io::Write::write_all(&mut encoder, &body).unwrap();
    let compressed = encoder.finish().unwrap();
    for clean_close in [true, false] {
        let (tx, rx) = std::sync::mpsc::channel();
        let expected = body.clone();
        let compressed = compressed.clone();
        let server = std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                tx.send(listener.local_addr().unwrap().port()).unwrap();
                let (tcp, _) = listener.accept().await.unwrap();
                let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(tls_config(b"http/1.1")));
                let mut stream = acceptor.accept(tcp).await.unwrap();
                for index in 0..5 {
                    let mut head = Vec::new();
                    while !head.ends_with(b"\r\n\r\n") {
                        head.push(stream.read_u8().await.unwrap());
                    }
                    if index == 0 {
                        let mut upload = vec![0; expected.len()];
                        stream.read_exact(&mut upload).await.unwrap();
                        assert_eq!(upload, expected);
                    }
                    let mut response = match index {
                        0 => format!("HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n", compressed.len()).into_bytes(),
                        1 | 2 => format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", expected.len()).into_bytes(),
                        3 => b"HTTP/1.1 503 Error\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec(),
                        _ => b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec(),
                    };
                    if index == 0 { response.extend_from_slice(&compressed); }
                    else if index == 3 {
                        for chunk in expected.chunks(997) {
                            response.extend_from_slice(format!("{:x}\r\n", chunk.len()).as_bytes());
                            response.extend_from_slice(chunk); response.extend_from_slice(b"\r\n");
                        }
                        response.extend_from_slice(b"0\r\nX-Trailer: yes\r\n\r\n");
                    } else { response.extend_from_slice(&expected); }
                    // Deliberately split chunk framing and bodies across TLS records.
                    for chunk in response.chunks(4093) {
                        stream.write_all(chunk).await.unwrap();
                        stream.flush().await.unwrap();
                    }
                }
                if clean_close { stream.shutdown().await.unwrap(); }
                else {
                    let (mut tcp, _) = stream.into_inner();
                    tcp.shutdown().await.unwrap(); // Preserve existing close-delimited raw-FIN behavior.
                }
            });
        });
        let url = format!("https://localhost:{}/", rx.recv().unwrap());
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let client = Client::new(Arc::new(Tls::new(Versions::Http11, true, None).unwrap()), Default::default(),
                Arc::new(Default::default()), false, Duration::from_secs(5));
            client.capture.set(true);
            let mut request = Prepared { method: http::Method::POST, url: url.parse().unwrap(), headers: vec![],
                body: Bytes::copy_from_slice(&body), keep_alive: true, connect_timeout: None, version: None,
                credentials: None, header_names: None, route: None, response_timeout: Duration::from_secs(5), queued: Default::default() };
            for (index, mode) in [BodyMode::Keep, BodyMode::Discard, BodyMode::OnError, BodyMode::OnError, BodyMode::Keep].into_iter().enumerate() {
                let response = client.send(&mut request, mode, false).await.unwrap();
                assert_eq!(response.status, if index == 3 {503} else {200});
                if index == 1 || index == 2 { assert!(response.body.is_empty()); }
                else { assert_eq!(response.body.as_ref(), body.as_slice()); }
                assert!(response.received > body.len() as u64);
                assert_eq!(response.stats.unwrap().reused, index > 0);
                request.method = http::Method::GET; request.body = Bytes::new();
            }
        });
        server.join().unwrap();
    }
}

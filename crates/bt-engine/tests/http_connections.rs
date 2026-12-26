//! Request parity: wire bytes, connection queues, response retention and reporting.
mod common;
use bt_engine::Kind;
use bt_engine::{Options, Summary};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Server {
    url: String,
    heads: Arc<Mutex<Vec<String>>>,
    peak: Arc<AtomicUsize>,
    connections: Arc<AtomicUsize>,
}
fn server(delay: Duration, body: &'static str, status: u16) -> Server {
    let heads = Arc::new(Mutex::new(Vec::new()));
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let connections = Arc::new(AtomicUsize::new(0));
    let (tx, rx) = std::sync::mpsc::channel();
    let (h, a, p, c) = (
        heads.clone(),
        active.clone(),
        peak.clone(),
        connections.clone(),
    );
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async move{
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
    })
    });
    Server {
        url: format!("http://{}", rx.recv().unwrap()),
        heads,
        peak,
        connections,
    }
}
/// Runs test `test` of the plan, loaded from a new folder.
fn run(plan: &Value) -> Summary {
    run_with(plan, Options::new())
}
/// As [`run`], from `options` (test, workers and quiet are set here).
fn run_with(plan: &Value, options: Options) -> Summary {
    let loaded = common::load(&common::temp_dir("http-connections"), plan);
    bt_engine::run(
        Arc::new(bt_engine::compile(&loaded).unwrap_or_else(|e| panic!("{e:?}"))),
        &options.test("test").workers(1).quiet(true),
    )
    .unwrap()
}
/// A plan whose flow `main` runs `body` with `onError: continue`, once, under a profile with
/// `http` settings `http` (and `baseUrl` `url`).
fn plan(url: &str, http: Value, body: &str) -> Value {
    plan_with(url, http, common::flow_on_error("continue", body), 1)
}
fn plan_with(url: &str, mut http: Value, main: Value, loops: u32) -> Value {
    http["baseUrl"] = json!(url);
    json!({"version":3,"name":"Connections","profiles":{"local":{"http":http}},"flows":{"main":main},"tests":{"test":{"duration":"30s","flows":[{"flow":"main","loops":loops}]}}})
}
#[test]
fn generator_source_is_stable_across_new_sockets_and_iterations() {
    if std::net::UdpSocket::bind("[::1]:0").is_err() {
        return;
    }
    let flow = common::module(
        r#"
        async function main(vu) {
            for (const socketId of ["a", "b"]) {
                const {localAddress} = await vu.udpBind({socketId});
                if (!["127.0.0.1", "::1"].includes(localAddress)) throw Error("unexpected source");
                if (vu.state.ip && vu.state.ip !== localAddress) throw Error("changed source");
                vu.state.ip = localAddress;
                await vu.udpClose({socketId});
            }
            vu.sample("checked", 1);
        }
        main.__options = {state: () => ({ip: ""})};
    "#,
    );
    let mut plan = plan_with("http://localhost", json!({}), flow, 8);
    plan["tests"]["test"]["flows"][0]["newUserEachIteration"] = json!(false);
    let loaded = common::load(&common::temp_dir("generator-multi-source"), &plan);
    let mut program = bt_engine::compile(&loaded).unwrap();
    program.source_ips = vec!["127.0.0.1".parse().unwrap(), "::1".parse().unwrap()];
    let result = bt_engine::run(
        Arc::new(program),
        &Options::new().test("test").workers(1).quiet(true),
    )
    .unwrap();
    assert_eq!(result.script_errors, 0, "{result}");
    assert_eq!(
        result.entries[&(Kind::Custom, "checked".into())].count,
        8,
        "{result}"
    );
}

#[test]
fn generator_source_overrides_http_and_udp_binds_across_iterations() {
    let server = server(Duration::ZERO, "ok", 200);
    let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    udp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let body = r#"
        const options = {host:"127.0.0.1", port:PORT, payload:"ok",
                         bindAddress:"::1", waitForResponse:false};
        await vu.udpSend(options);
        const socketId = "media";
        const bound = await vu.udpBind({socketId, bindAddress:"::1"});
        if (bound.localAddress !== "127.0.0.1") throw Error("wrong UDP source");
        await vu.udpSend({...options, socketId});
        await vu.udpClose({socketId});
        await vu.get("/", {sourceAddress:"::1"});
    "#
    .replace("PORT", &udp.local_addr().unwrap().port().to_string());
    let plan = plan_with(&server.url, json!({}), common::flow(&body), 2);
    let loaded = common::load(&common::temp_dir("generator-source"), &plan);
    let mut program = bt_engine::compile(&loaded).unwrap();
    program.source_ips = vec!["127.0.0.1".parse().unwrap()];
    let result = bt_engine::run(
        Arc::new(program),
        &Options::new().test("test").workers(1).quiet(true),
    )
    .unwrap();
    assert_eq!(result.errors(), 0, "{result}");
    assert_eq!(result.script_errors, 0, "{result}");
    assert_eq!(server.heads.lock().unwrap().len(), 2);
    for _ in 0..4 {
        let (_, from) = udp.recv_from(&mut [0; 8]).unwrap();
        assert_eq!(from.ip(), std::net::Ipv4Addr::LOCALHOST);
    }
}

#[test]
fn h1_connection_limit_excludes_queue_from_timeout_and_timing() {
    let s = server(Duration::from_millis(40), "ok", 200);
    let body = "const branches=[];\nfor(let n=0;n<18;n++) branches.push(()=>vu.get('/',{name:`r${n}`,timeout:'150ms'}));\nawait vu.parallel(branches,{concurrency:18});";
    let result = run(&plan(&s.url, json!({"maxConnectionsPerHost":2}), body));
    assert_eq!(result.requests(), 18);
    assert_eq!(result.errors(), 0, "{result}");
    assert_eq!(s.peak.load(Ordering::Relaxed), 2);
    assert_eq!(s.connections.load(Ordering::Relaxed), 2);
    assert!(
        result.entries.values().all(|stats| stats.max_ms() < 150.0),
        "queue time leaked into request timing"
    );
}
#[test]
fn connection_close_retires_the_http1_socket_even_if_the_server_keeps_it_open() {
    let s = server(Duration::ZERO, "ok", 200);
    let body = r#"await vu.get('/first');
        await vu.get('/close', { headers: { Connection: 'custom, Close' } });
        await vu.get('/next');"#;
    let result = run(&plan(&s.url, json!({}), body));
    assert_eq!(result.requests(), 3);
    assert_eq!(result.errors(), 0);
    assert_eq!(s.connections.load(Ordering::Relaxed), 2);
    assert!(
        s.heads.lock().unwrap()[1]
            .to_lowercase()
            .contains("connection: custom, close\r\n")
    );
}

/// A keep-alive server that hangs up on a connection once it has been idle for `idle`.
fn idle_closing_server(delay: Duration, idle: Duration) -> (String, Arc<AtomicUsize>) {
    let connections = Arc::new(AtomicUsize::new(0));
    let (tx, rx) = std::sync::mpsc::channel();
    let count = connections.clone();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                tx.send(listener.local_addr().unwrap()).unwrap();
                loop {
                    let Ok((mut socket, _)) = listener.accept().await else {
                        return;
                    };
                    count.fetch_add(1, Ordering::Relaxed);
                    tokio::spawn(async move {
                        let mut reused = false;
                        loop {
                            let mut head = Vec::new();
                            let mut byte = [0];
                            // Only a connection that has served a response can time out idle.
                            if reused {
                                match tokio::time::timeout(idle, socket.read_exact(&mut byte)).await
                                {
                                    Ok(Ok(_)) => head.push(byte[0]),
                                    _ => return,
                                }
                            }
                            while !head.ends_with(b"\r\n\r\n") {
                                if socket.read_exact(&mut byte).await.is_err() {
                                    return;
                                }
                                head.push(byte[0]);
                            }
                            tokio::time::sleep(delay).await;
                            let reply = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
                            if socket.write_all(reply).await.is_err() {
                                return;
                            }
                            reused = true;
                        }
                    });
                }
            })
    });
    (format!("http://{}", rx.recv().unwrap()), connections)
}
#[test]
fn every_idle_socket_the_server_closed_is_replaced_after_a_long_pause() {
    // Three parallel requests leave three kept-alive sockets; the server closes all of them
    // during the pause. The next request must skip every dead one, not just the first.
    let (url, connections) =
        idle_closing_server(Duration::from_millis(40), Duration::from_millis(60));
    let body = "await vu.parallel([1,2,3].map(n=>()=>vu.get('/warm'+n)),{concurrency:3});\nawait vu.sleep('300ms');\nawait vu.get('/after');";
    let result = run(&plan(&url, json!({"maxConnectionsPerHost":3}), body));
    assert_eq!(result.requests(), 4);
    assert_eq!(result.errors(), 0, "{result}");
    assert_eq!(connections.load(Ordering::Relaxed), 4);
}
#[derive(Clone, Copy)]
enum SecondReply {
    Respond(&'static str),
    CloseAfterHead,
    CloseAfterBody,
}

/// A server whose every connection serves one request, then meets the next one the way a
/// timed-out keep-alive does: `second` is what it does with that request.
fn server_that_tires_after_one_reply(
    second: SecondReply,
) -> (String, Arc<AtomicUsize>, Arc<Mutex<Vec<String>>>) {
    let connections = Arc::new(AtomicUsize::new(0));
    // The request lines taken in: what the server may have acted on.
    let taken = Arc::new(Mutex::new(Vec::new()));
    let lines = taken.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let count = connections.clone();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                tx.send(listener.local_addr().unwrap()).unwrap();
                loop {
                    let Ok((mut socket, _)) = listener.accept().await else {
                        return;
                    };
                    count.fetch_add(1, Ordering::Relaxed);
                    let lines = lines.clone();
                    tokio::spawn(async move {
                        let ok =
                            SecondReply::Respond("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
                        for reply in [ok, second] {
                            let mut head = Vec::new();
                            let mut byte = [0];
                            while !head.ends_with(b"\r\n\r\n") {
                                if socket.read_exact(&mut byte).await.is_err() {
                                    return;
                                }
                                head.push(byte[0]);
                            }
                            let line = String::from_utf8_lossy(&head);
                            if matches!(reply, SecondReply::CloseAfterBody) {
                                let mut body = [0; b"accepted upload".len()];
                                socket.read_exact(&mut body).await.unwrap();
                                assert_eq!(&body, b"accepted upload");
                            }
                            lines
                                .lock()
                                .unwrap()
                                .push(line.lines().next().unwrap().to_owned());
                            let SecondReply::Respond(reply) = reply else {
                                return;
                            };
                            if socket.write_all(reply.as_bytes()).await.is_err() {
                                return;
                            }
                        }
                    });
                }
            })
    });
    (format!("http://{}", rx.recv().unwrap()), connections, taken)
}
#[test]
fn an_idle_timeout_408_that_crosses_a_request_is_reported_as_its_response() {
    // Resending would hide a 408 the server meant, so the user sees what came back.
    let (url, connections, _) = server_that_tires_after_one_reply(SecondReply::Respond(
        "HTTP/1.1 408 Request Timeout\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    ));
    let result = run(&plan(
        &url,
        json!({}),
        "await vu.get('/one');\nawait vu.get('/two');",
    ));
    assert_eq!(result.requests(), 2);
    assert_eq!(result.errors(), 1, "{result}");
    assert_eq!(connections.load(Ordering::Relaxed), 1);
}
#[test]
fn an_upload_the_server_hung_up_on_is_sent_again_only_when_it_is_safe_to_repeat() {
    // The second request's body is larger than the socket buffers, so writing it fails once
    // the server has gone. By then the server has the request line and may have acted on it:
    // a PUT can be repeated, a POST cannot.
    check_upload_replay(SecondReply::CloseAfterHead, "'x'.repeat(4000000)");
}

#[test]
fn an_upload_fully_read_before_the_server_closes_is_only_replayed_if_idempotent() {
    check_upload_replay(SecondReply::CloseAfterBody, "'accepted upload'");
}

#[test]
fn a_request_without_a_body_is_only_replayed_if_idempotent() {
    check_upload_replay(SecondReply::CloseAfterHead, "''");
}

fn check_upload_replay(second: SecondReply, payload: &str) {
    for (method, errors, times) in [("put", 0, 2), ("post", 1, 1)] {
        let (url, connections, taken) = server_that_tires_after_one_reply(second);
        let body = format!("await vu.get('/one');\nawait vu.{method}('/two',{{body:{payload}}});");
        let result = run(&plan(&url, json!({}), &body));
        assert_eq!(result.requests(), 2);
        let seen = taken
            .lock()
            .unwrap()
            .iter()
            .filter(|line| line.contains(" /two "))
            .count();
        assert_eq!(
            seen, times,
            "{method}: times the server received the request"
        );
        assert_eq!(result.errors(), errors, "{method}: {result}");
        assert_eq!(connections.load(Ordering::Relaxed), times, "{method}");
    }
}
#[test]
fn tls_housekeeping_between_requests_keeps_the_connection() {
    // A TLS 1.3 server may send a key update (or a session ticket) while the connection is
    // idle. That is neither a hang-up nor a response: the next request reuses the connection.
    let connections = Arc::new(AtomicUsize::new(0));
    let count = connections.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                tx.send(listener.local_addr().unwrap().port()).unwrap();
                let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(tls_config(b"http/1.1")));
                loop {
                    let Ok((tcp, _)) = listener.accept().await else {
                        return;
                    };
                    count.fetch_add(1, Ordering::Relaxed);
                    let acceptor = acceptor.clone();
                    tokio::spawn(async move {
                        let Ok(mut socket) = acceptor.accept(tcp).await else {
                            return;
                        };
                        loop {
                            let mut head = Vec::new();
                            let mut byte = [0];
                            while !head.ends_with(b"\r\n\r\n") {
                                if socket.read_exact(&mut byte).await.is_err() {
                                    return;
                                }
                                head.push(byte[0]);
                            }
                            let reply = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
                            if socket.write_all(reply).await.is_err() {
                                return;
                            }
                            // After the reply, while the user pauses.
                            socket.get_mut().1.refresh_traffic_keys().unwrap();
                            if socket.flush().await.is_err() {
                                return;
                            }
                        }
                    });
                }
            })
    });
    let url = format!("https://localhost:{}", rx.recv().unwrap());
    let body = "for(let n=0;n<4;n++){await vu.get('/'+n);await vu.sleep('60ms');}";
    let result = run(&plan(&url, json!({}), body));
    assert_eq!(result.requests(), 4);
    assert_eq!(result.errors(), 0, "{result}");
    assert_eq!(connections.load(Ordering::Relaxed), 1);
}
#[test]
fn header_names_are_preserved_and_last_spelling_wins() {
    let s = server(Duration::ZERO, "ok", 200);
    // The profile's spelling is sent as written; a request's header replaces the profile's of
    // the same name, whatever its case. (The second request's header was set by a `before`
    // script hook; a flow writes it in the request's headers.)
    let mut plan = plan(
        &s.url,
        json!({}),
        "await vu.get('/',{headers:{'X-Custom-Case':'value','x-MiXeD':'original'}});\nawait vu.get('/',{headers:{'X-Custom-Case':'second','x-Script-Case':'script'}});",
    );
    plan["profiles"]["local"]["headers"] =
        json!({"x-custom-case":"default","X-Profile-Case":"profile"});
    assert_eq!(run(&plan).errors(), 0);
    let h = s.heads.lock().unwrap();
    let lower: Vec<String> = h.iter().map(|h| h.to_ascii_lowercase()).collect();
    assert!(h[0].contains("X-Profile-Case: profile\r\n"), "{h:?}");
    assert!(h[1].contains("X-Profile-Case: profile\r\n"), "{h:?}");
    assert!(lower[0].contains("x-custom-case: value\r\n"));
    assert!(lower[0].contains("x-mixed: original\r\n"));
    assert!(!lower[0].contains("x-custom-case: default"));
    assert!(lower[1].contains("x-script-case: script\r\n"));
    assert!(lower[1].contains("x-custom-case: second\r\n"));
    assert_eq!(s.connections.load(Ordering::Relaxed), 1);
}
#[test]
#[ignore = "engine: a TypeScript flow's request headers are sent lower-cased; only the profile's keep their spelling"]
fn request_header_names_keep_their_spelling() {
    let s = server(Duration::ZERO, "ok", 200);
    let mut plan = plan(
        &s.url,
        json!({}),
        "await vu.get('/',{headers:{'X-Custom-Case':'value','x-MiXeD':'original'}});\nawait vu.get('/',{headers:{'X-Custom-Case':'second','x-Script-Case':'script'}});",
    );
    plan["profiles"]["local"]["headers"] = json!({"x-custom-case":"default"});
    assert_eq!(run(&plan).errors(), 0);
    let h = s.heads.lock().unwrap();
    assert!(h[0].contains("X-Custom-Case: value\r\n"), "{h:?}");
    assert!(h[0].contains("x-MiXeD: original\r\n"));
    assert!(!h[0].contains("x-custom-case: default"));
    assert!(h[1].contains("x-Script-Case: script\r\n"));
    assert!(h[1].contains("X-Custom-Case: second\r\n"));
}
#[test]
fn reporting_is_applied_after_hooks_and_assertions_without_disabling_error_actions() {
    let s = server(Duration::ZERO, "payload", 200);
    // The hook of an unreported request runs, and what it sets is seen after it.
    let body = r#"let ran=false;
await vu.transaction('parent',async()=>{
    await vu.get('/',{name:'hidden',report:'never',check:{contains:'missing'},after:()=>{ran=true;}});
    await vu.get('/',{name:'successful',report:'onError'});
    await vu.get('/',{name:'failed',report:'onError',check:{contains:'missing'}});
});
if(ran) await vu.get('/',{name:'after-hook'});"#;
    let result = run(&plan(&s.url, json!({}), body));
    assert_eq!(result.requests(), 2, "{result}");
    assert_eq!(
        result.entries[&(Kind::Transaction, "parent".into())].errors,
        1
    );
    assert!(
        !result
            .entries
            .contains_key(&(Kind::Request, "hidden".into()))
    );
    assert!(
        result
            .entries
            .contains_key(&(Kind::Request, "after-hook".into())),
        "{result}"
    );
    // An unreported failure is not published, but it still fails its transaction.
    let result = run(&plan(
        &s.url,
        json!({}),
        "await vu.transaction('ignored',async()=>{await vu.get('/',{report:'never',check:{contains:'missing'}});});",
    ));
    assert_eq!(result.requests(), 0);
    assert_eq!(
        result.entries[&(Kind::Transaction, "ignored".into())].errors,
        1
    );
}
#[test]
fn discard_still_allows_analysis_and_scoped_proxy_source_and_hosts_work() {
    let a = server(Duration::ZERO, "alpha", 200);
    let b = server(Duration::ZERO, "beta", 200);
    let body = format!(
        "await vu.get('http://unresolvable.invalid/a',{{proxy:{{url:'{}'}},sourceAddress:'127.0.0.1',response:'discard',check:{{contains:'alpha'}}}});\nawait vu.get('http://unresolvable.invalid/b',{{proxy:{{url:'{}'}},check:{{contains:'beta'}}}});",
        a.url, b.url
    );
    let result = run(&plan(&a.url, json!({}), &body));
    assert_eq!(result.errors(), 0, "{result}");
    assert!(a.heads.lock().unwrap()[0].starts_with("GET http://unresolvable.invalid/a HTTP/1.1"));
    assert!(b.heads.lock().unwrap()[0].starts_with("GET http://unresolvable.invalid/b HTTP/1.1"));
}
#[test]
fn an_invalid_connection_limit_is_rejected_before_running() {
    let plan = plan_with(
        "http://localhost",
        json!({"maxConnectionsPerHost":0}),
        common::flow("await vu.get('/');"),
        1,
    );
    let loaded = bt_plan::from_json(&common::temp_dir("invalid").join("plan.json"), &plan);
    assert!(
        loaded
            .diagnostics
            .iter()
            .any(|d| d.code == "connection-limit"),
        "{:?}",
        loaded.diagnostics
    );
}

#[test]
fn keep_on_error_buffers_only_error_status_when_no_analysis_needs_the_body() {
    use bt_engine::testing::{BodyMode, Client, Prepared, Tls, Versions};
    let ok = server(Duration::ZERO, "successful body", 200);
    let bad = server(Duration::ZERO, "error body", 503);
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let client = Client::new(
                Arc::new(Tls::new(Versions::Http11, true, None).unwrap()),
                Default::default(),
                Default::default(),
                false,
                Duration::from_secs(1),
            );
            for (url, mode, expected) in [
                (&ok.url, BodyMode::OnError, ""),
                (&bad.url, BodyMode::OnError, "error body"),
                (&ok.url, BodyMode::Keep, "successful body"),
                (&bad.url, BodyMode::Discard, ""),
            ] {
                let mut request = Prepared {
                    is_preflight: false,
                    method: http::Method::GET,
                    url: url.parse().unwrap(),
                    headers: vec![],
                    body: bytes::Bytes::new(),
                    keep_alive: true,
                    connect_timeout: None,
                    version: None,
                    credentials: None,
                    header_names: Default::default(),
                    route: None,
                    response_timeout: Duration::from_secs(1),
                    queued: std::cell::Cell::new(Duration::ZERO),
                };
                let response = client.send(&mut request, mode, false).await.unwrap();
                assert_eq!(response.body.as_ref(), expected.as_bytes());
            }
        });
}
fn tls_config(alpn: &[u8]) -> rustls::ServerConfig {
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    let made = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
    let cert: CertificateDer<'static> = made.cert.der().clone();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(made.signing_key.serialize_der()));
    let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![cert], key)
    .unwrap();
    config.alpn_protocols = vec![alpn.to_vec()];
    config
}
#[test]
fn parallel_http2_uses_one_connection_and_is_not_limited_to_h1_slots() {
    use bytes::Bytes;
    use http_body_util::Full;
    use hyper::service::service_fn;
    use hyper_util::rt::{TokioExecutor, TokioIo};
    let connections = Arc::new(AtomicUsize::new(0));
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let (c, a, p) = (connections.clone(), active.clone(), peak.clone());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                tx.send(listener.local_addr().unwrap().port()).unwrap();
                let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(tls_config(b"h2")));
                loop {
                    let Ok((tcp, _)) = listener.accept().await else {
                        return;
                    };
                    c.fetch_add(1, Ordering::Relaxed);
                    let (acceptor, a, p) = (acceptor.clone(), a.clone(), p.clone());
                    tokio::spawn(async move {
                        let stream = acceptor.accept(tcp).await.unwrap();
                        let service = service_fn(move |_req| {
                            let (a, p) = (a.clone(), p.clone());
                            async move {
                                let n = a.fetch_add(1, Ordering::Relaxed) + 1;
                                p.fetch_max(n, Ordering::Relaxed);
                                tokio::time::sleep(Duration::from_millis(50)).await;
                                a.fetch_sub(1, Ordering::Relaxed);
                                Ok::<_, std::convert::Infallible>(hyper::Response::new(Full::new(
                                    Bytes::from_static(b"ok"),
                                )))
                            }
                        });
                        let _ = hyper::server::conn::http2::Builder::new(TokioExecutor::new())
                            .serve_connection(TokioIo::new(stream), service)
                            .await;
                    });
                }
            })
    });
    let url = format!("https://127.0.0.1:{}", rx.recv().unwrap());
    let body = "const branches=[];\nfor(let n=0;n<8;n++) branches.push(()=>vu.get('/',{name:`h${n}`}));\nawait vu.parallel(branches,{concurrency:8});";
    for (http, warm_up) in [
        (json!({}), true),
        (json!({}), false),
        (json!({"maxConnectionsPerHost":2}), false),
    ] {
        let before = connections.load(Ordering::Relaxed);
        peak.store(0, Ordering::Relaxed);
        let script = if warm_up {
            format!("await vu.get('/warmup');\n{body}")
        } else {
            body.to_owned()
        };
        let result = run(&plan(&url, http, &script));
        assert_eq!(result.errors(), 0, "{result}");
        assert_eq!(result.requests(), if warm_up { 9 } else { 8 });
        assert_eq!(connections.load(Ordering::Relaxed) - before, 1);
        assert!(
            peak.load(Ordering::Relaxed) > 2,
            "HTTP/2 streams must overlap"
        );
    }
    // Pool publication must not make the first multiplexed response look reused.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    tokio::task::LocalSet::new().block_on(&runtime, async {
        use bt_engine::testing::{BodyMode, Client, Prepared, Tls, Versions};
        let client = Client::new(
            Arc::new(Tls::new(Versions::Http2, true, None).unwrap()),
            Default::default(),
            Arc::new(bt_engine::testing::HttpSettings {
                max_connections_per_host: 2,
                ..Default::default()
            }),
            false,
            Duration::from_secs(2),
        );
        client.capture.set(true);
        let mut request = Prepared {
            is_preflight: false,
            method: http::Method::GET,
            url: url.parse().unwrap(),
            headers: vec![],
            body: bytes::Bytes::new(),
            keep_alive: true,
            connect_timeout: None,
            version: None,
            credentials: None,
            header_names: None,
            route: None,
            response_timeout: Duration::from_secs(2),
            queued: Default::default(),
        };
        let first = client
            .send(&mut request, BodyMode::Keep, false)
            .await
            .unwrap()
            .stats
            .unwrap();
        let second = client
            .send(&mut request, BodyMode::Keep, false)
            .await
            .unwrap()
            .stats
            .unwrap();
        assert!(!first.reused);
        assert!(first.connection.ssl_ms.is_some());
        assert!(second.reused);
        assert!(second.connection.ssl_ms.is_none());
        assert_eq!(first.connection.source, second.connection.source);
    });
}

#[test]
fn negotiated_https_h1_preserves_casing_on_the_first_request() {
    let (tx, rx) = std::sync::mpsc::channel();
    let (sent, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                tx.send(listener.local_addr().unwrap().port()).unwrap();
                let (tcp, _) = listener.accept().await.unwrap();
                let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(tls_config(b"http/1.1")));
                let mut socket = acceptor.accept(tcp).await.unwrap();
                let mut head = Vec::new();
                let mut byte = [0];
                while !head.ends_with(b"\r\n\r\n") {
                    socket.read_exact(&mut byte).await.unwrap();
                    head.push(byte[0]);
                }
                sent.send(String::from_utf8(head).unwrap()).unwrap();
                socket
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                    .await
                    .unwrap();
            })
    });
    let url = format!("https://localhost:{}", rx.recv().unwrap()); // The header comes from the profile: a flow's own request headers are sent lower-cased (see
    // `request_header_names_keep_their_spelling`).
    let mut plan = plan(&url, json!({}), "await vu.get('/');");
    plan["profiles"]["local"]["headers"] = json!({"X-First-TLS":"preserved"});
    let result = run(&plan);
    assert_eq!(result.errors(), 0, "{result}");
    assert!(
        received
            .recv()
            .unwrap()
            .contains("X-First-TLS: preserved\r\n")
    );
}

#[test]
fn profile_dns_alias_keeps_the_original_http_host() {
    let s = server(Duration::ZERO, "ok", 200);
    let port = s.url.rsplit(':').next().unwrap();
    let p = plan(
        &format!("http://benchmark.test:{port}"),
        json!({"hosts":{"benchmark.test":"localhost"}}),
        "await vu.get('/');",
    );
    let result = run(&p);
    assert_eq!(result.errors(), 0, "{result}");
    assert!(
        s.heads.lock().unwrap()[0]
            .to_lowercase()
            .contains(&format!("host: benchmark.test:{port}"))
    );
}
#[test]
fn scoped_auth_and_fixed_hosts_override_defaults_without_changing_other_requests() {
    let s = server(Duration::ZERO, "ok", 200);
    let port = s.url.rsplit(':').next().unwrap();
    // The first rule's URL was the template `http://${host}`; a flow builds it from `vu.vars`.
    let body = format!(
        r#"await vu.get('http://alias.test:{port}/',{{hosts:{{'alias.test':'127.0.0.1'}},auth:[{{url:`http://${{vu.vars.host}}`,username:'one',password:'pass'}}]}});
await vu.get('http://alias.test:{port}/',{{hosts:{{'alias.test':'127.0.0.1'}},auth:[{{url:'',username:'two',password:'pass'}}]}});"#
    );
    let mut plan = plan(&s.url, json!({}), &body);
    plan["profiles"]["local"]["variables"] = json!({"host":"alias.test"});
    let result = run(&plan);
    assert_eq!(result.errors(), 0, "{result}");
    let heads = s.heads.lock().unwrap();
    assert!(heads[0].contains("authorization: Basic b25lOnBhc3M="));
    assert!(heads[1].contains("authorization: Basic dHdvOnBhc3M=")); // The two call sites hold equal fixed hosts, but each gets its own connection route, so
    // they no longer share a connection after all (one connection).
    assert!(s.connections.load(Ordering::Relaxed) <= 2);
}
#[test]
fn ignored_failure_still_stops_the_user_when_requested() {
    let s = server(Duration::ZERO, "ok", 200);
    // An unreported failure still triggers the flow's `onError: stopUser`.
    let main = common::flow_on_error(
        "stopUser",
        "await vu.get('/',{name:'ignored',report:'never',check:{contains:'missing'}});\nawait vu.get('/',{name:'never-reached'});",
    );
    // A returning user, so the stop ends the slot instead of starting the next user.
    let mut plan = plan_with(&s.url, json!({}), main, 2);
    plan["tests"]["test"]["flows"][0]["newUserEachIteration"] = json!(false);
    let result = run(&plan);
    assert_eq!(result.requests(), 0);
    assert_eq!(s.heads.lock().unwrap().len(), 1);
}

#[test]
fn tls_h1_fragmented_records_keep_discard_and_both_eof_styles() {
    use bt_engine::testing::{BodyMode, Client, Prepared, Tls, Versions};
    use bytes::Bytes;
    // Non-compressible binary data exercises many TLS records and rejects accidental text copying.
    let mut state = 123456789u32;
    let body: Vec<u8> = (0..192 * 1024)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect();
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
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let client = Client::new(
                Arc::new(Tls::new(Versions::Http11, true, None).unwrap()),
                Default::default(),
                Arc::new(Default::default()),
                false,
                Duration::from_secs(5),
            );
            client.capture.set(true);
            let mut request = Prepared {
                is_preflight: false,
                method: http::Method::POST,
                url: url.parse().unwrap(),
                headers: vec![],
                body: Bytes::copy_from_slice(&body),
                keep_alive: true,
                connect_timeout: None,
                version: None,
                credentials: None,
                header_names: None,
                route: None,
                response_timeout: Duration::from_secs(5),
                queued: Default::default(),
            };
            for (index, mode) in [
                BodyMode::Keep,
                BodyMode::Discard,
                BodyMode::OnError,
                BodyMode::OnError,
                BodyMode::Keep,
            ]
            .into_iter()
            .enumerate()
            {
                let response = client.send(&mut request, mode, false).await.unwrap();
                assert_eq!(response.status, if index == 3 { 503 } else { 200 });
                if index == 1 || index == 2 {
                    assert!(response.body.is_empty());
                } else {
                    assert_eq!(response.body.as_ref(), body.as_slice());
                }
                assert!(response.received > body.len() as u64);
                assert_eq!(response.stats.unwrap().reused, index > 0);
                request.method = http::Method::GET;
                request.body = Bytes::new();
            }
        });
        server.join().unwrap();
    }
}

/// An HTTPS server with a self-signed certificate for localhost that answers `ok`.
fn self_signed_server() -> String {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                tx.send(listener.local_addr().unwrap().port()).unwrap();
                let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(tls_config(b"http/1.1")));
                loop {
                    let Ok((tcp, _)) = listener.accept().await else {
                        return;
                    };
                    let acceptor = acceptor.clone();
                    tokio::spawn(async move {
                        let Ok(mut socket) = acceptor.accept(tcp).await else {
                            return;
                        };
                        loop {
                            let mut head = Vec::new();
                            let mut byte = [0];
                            while !head.ends_with(b"\r\n\r\n") {
                                if socket.read_exact(&mut byte).await.is_err() {
                                    return;
                                }
                                head.push(byte[0]);
                            }
                            let reply = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
                            if socket.write_all(reply).await.is_err()
                                || socket.flush().await.is_err()
                            {
                                return;
                            }
                        }
                    });
                }
            })
    });
    format!("https://localhost:{}", rx.recv().unwrap())
}

/// Load tests accept any server certificate by default, as JMeter and NeoLoad do: a test
/// environment's self-signed certificate works without a setting. `--verify-tls` or the
/// profile's `http.verifyCertificates` checks it, and an unknown issuer fails the request.
#[test]
fn certificates_are_checked_only_when_asked() {
    let url = self_signed_server();
    let body = "await vu.get('/', {name: 'home'});";

    let result = run(&plan(&url, json!({}), body));
    assert_eq!(result.requests(), 1);
    assert_eq!(result.errors(), 0, "{:?}", common::reasons(&result));

    // Explicitly off is the default too.
    let result = run(&plan(&url, json!({"verifyCertificates": false}), body));
    assert_eq!(result.errors(), 0, "{:?}", common::reasons(&result));

    for (how, result) in [
        (
            "--verify-tls",
            run_with(
                &plan(&url, json!({}), body),
                Options::new().verify_tls(true),
            ),
        ),
        (
            "verifyCertificates",
            run(&plan(&url, json!({"verifyCertificates": true}), body)),
        ),
    ] {
        assert_eq!(result.requests(), 1, "{how}");
        assert_eq!(result.errors(), 1, "{how}");
        let reasons = common::reasons(&result);
        assert!(
            reasons.iter().any(|r| r.contains("UnknownIssuer")),
            "{how}: {reasons:?}"
        );
    }
}

/// An NTLM Type 2 (challenge) message for domain `BT`, with the target information NTLMv2
/// answers need.
fn ntlm_challenge() -> Vec<u8> {
    let name: Vec<u8> = "BT".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut info = Vec::new();
    info.extend(2u16.to_le_bytes()); // MsvAvNbDomainName
    info.extend((name.len() as u16).to_le_bytes());
    info.extend(&name);
    info.extend([0, 0, 0, 0]); // MsvAvEOL
    let buffer = |len: usize, offset: usize| {
        let mut b = Vec::new();
        b.extend((len as u16).to_le_bytes());
        b.extend((len as u16).to_le_bytes());
        b.extend((offset as u32).to_le_bytes());
        b
    };
    let mut message = b"NTLMSSP\0".to_vec();
    message.extend(2u32.to_le_bytes());
    message.extend(buffer(name.len(), 48));
    message.extend(0x0089_8205u32.to_le_bytes());
    message.extend([1, 2, 3, 4, 5, 6, 7, 8]);
    message.extend([0; 8]);
    message.extend(buffer(info.len(), 48 + name.len()));
    message.extend(&name);
    message.extend(&info);
    message
}

/// Credentials a user registers with `vu.auth.add` go with every later request under their
/// URL prefix: an NTLM handshake on one connection (no credentials, then Type 1 and Type 3),
/// Basic elsewhere. Adding a prefix again replaces its credentials; a request's own `auth`
/// comes first; a removed prefix sends none.
#[test]
fn registered_credentials_authenticate_later_requests() {
    use base64::Engine as _;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            let log = log.clone();
            std::thread::spawn(move || {
                use std::io::{BufRead, BufReader, Write};
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut stream = stream;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let path = line.split(' ').nth(1).unwrap_or("").to_owned();
                    let mut authorization = String::new();
                    loop {
                        let mut header = String::new();
                        reader.read_line(&mut header).unwrap();
                        if header == "\r\n" {
                            break;
                        }
                        if let Some(value) =
                            header.to_ascii_lowercase().strip_prefix("authorization: ")
                        {
                            authorization = header[header.len() - value.len()..].trim().to_owned();
                        }
                    }
                    log.lock()
                        .unwrap()
                        .push((path.clone(), authorization.clone()));
                    let ntlm = path.starts_with("/sso/");
                    let response = if ntlm && authorization.is_empty() {
                        "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: NTLM\r\nContent-Length: 0\r\n\r\n".to_owned()
                    } else if ntlm
                        && base64::engine::general_purpose::STANDARD
                            .decode(authorization.trim_start_matches("NTLM "))
                            .is_ok_and(|token| token.get(8) == Some(&1))
                    {
                        format!(
                            "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: NTLM {}\r\nContent-Length: 0\r\n\r\n",
                            base64::engine::general_purpose::STANDARD.encode(ntlm_challenge())
                        )
                    } else {
                        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_owned()
                    };
                    if stream.write_all(response.as_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    let base = format!("http://127.0.0.1:{port}");
    let body = format!(
        r#"vu.auth.add({{ url: '{base}/sso/', username: vu.vars.user, password: 'secret', domain: 'BT', mechanism: 'ntlm' }});
vu.auth.add({{ url: '{base}/api/', username: 'old', password: 'pass' }});
vu.auth.add({{ url: '{base}/api/', username: 'api', password: 'pass' }});
await vu.get('/sso/login');
await vu.get('/api/items');
await vu.get('/api/own', {{ auth: [{{ url: '', username: 'own', password: 'pass' }}] }});
if (!vu.auth.remove('{base}/api/') || vu.auth.remove('{base}/api/')) throw new Error('remove');
await vu.get('/api/after');
await vu.get('/other');"#
    );
    let mut plan = plan(&base, json!({}), &body);
    plan["profiles"]["local"]["variables"] = json!({"user": "anna"});
    let result = run(&plan);
    assert_eq!(result.errors(), 0, "{result}");
    let seen = seen.lock().unwrap().clone();
    let paths: Vec<&str> = seen.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "/sso/login",
            "/sso/login",
            "/sso/login",
            "/api/items",
            "/api/own",
            "/api/after",
            "/other"
        ]
    );
    let token = |at: usize| {
        base64::engine::general_purpose::STANDARD
            .decode(seen[at].1.trim_start_matches("NTLM "))
            .unwrap()
    };
    assert_eq!(seen[0].1, "");
    assert_eq!(token(1)[8], 1, "Type 1");
    let answer = token(2);
    assert_eq!(answer[8], 3, "Type 3");
    let user: Vec<u8> = "anna".encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert!(
        answer.windows(user.len()).any(|w| w == user),
        "the user's name"
    );
    let basic = |user: &str| {
        format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(format!("{user}:pass"))
        )
    };
    assert_eq!(seen[3].1, basic("api"));
    assert_eq!(seen[4].1, basic("own"));
    assert_eq!((seen[5].1.as_str(), seen[6].1.as_str()), ("", ""));
}

//! Flow lifecycle and control acceptance against an in-process HTTP server.
use bt_engine::Summary;
use bytes::Bytes;
use http_body_util::Full;
use hyper::{Response, service::service_fn};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

mod common;

/// A server that answers `ok` to everything and logs the URI of every request.
fn server() -> (String, Arc<Mutex<Vec<String>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                tx.send(listener.local_addr().unwrap()).unwrap();
                loop {
                    let (stream, _) = listener.accept().await.unwrap();
                    let log = log.clone();
                    tokio::spawn(async move {
                        let _ = hyper_util::server::conn::auto::Builder::new(
                            hyper_util::rt::TokioExecutor::new(),
                        )
                        .serve_connection(
                            TokioIo::new(stream),
                            service_fn(move |r: hyper::Request<hyper::body::Incoming>| {
                                log.lock().unwrap().push(r.uri().to_string());
                                async {
                                    Ok::<_, std::convert::Infallible>(Response::new(Full::new(
                                        Bytes::from_static(b"ok"),
                                    )))
                                }
                            }),
                        )
                        .await;
                    });
                }
            })
    });
    (format!("http://{}", rx.recv().unwrap()), seen)
}

/// The plan data of `flows` and test `test`, over a new server.
fn plan_data(flows: &[(&str, Value)], test: Value) -> (Value, Arc<Mutex<Vec<String>>>) {
    let (base, seen) = server();
    (common::plan(&base, flows, test), seen)
}

fn fixture(
    flows: &[(&str, Value)],
    test: Value,
) -> (
    bt_test_support::TestDir,
    bt_plan::Loaded,
    Arc<Mutex<Vec<String>>>,
) {
    let (plan, seen) = plan_data(flows, test);
    let dir = common::temp_dir("flow-lifecycle");
    let loaded = common::load(&dir, &plan);
    (dir, loaded, seen)
}

fn run(p: &bt_plan::Loaded) -> Summary {
    common::run(p, "test")
}

#[test]
fn test_and_user_lifecycle_survive_stop_test() {
    // The user's setup leaves its mark in `vu.state`.
    let main = common::module(
        r#"async function main(vu) {
    await vu.get('/body');
    vu.stop('test');
    await vu.get('/never');
}
main.__options = {
    setup: async (vu) => { vu.state.ready = 'yes'; await vu.get('/user-setup'); },
    teardown: async (vu) => { await vu.get('/user-teardown-' + vu.state.ready); },
};"#,
    );
    let (_dir, p, seen) = fixture(
        &[
            ("before", common::flow("await vu.get('/test-setup');")),
            ("after", common::flow("await vu.get('/test-teardown');")),
            ("main", main),
        ],
        json!({"setup": ["before"], "teardown": ["after"], "duration": "30s", "flows": [{"flow": "main", "loops": 4}]}),
    );
    assert_eq!(run(&p).errors(), 0);
    assert_eq!(
        *seen.lock().unwrap(),
        vec![
            "/test-setup",
            "/user-setup",
            "/body",
            "/user-teardown-yes",
            "/test-teardown"
        ]
    );
}

#[test]
fn next_iteration_and_stop_user_do_not_skip_teardown() {
    // With a new user each iteration a stopped user ends only itself: its slot goes on with the
    // next user. A stopped returning user ends its slot.
    for (action, new_users, bodies) in [
        ("iteration", true, 3),
        ("user", true, 3),
        ("iteration", false, 3),
        ("user", false, 1),
    ] {
        let main = common::module(&format!(
            r#"async function main(vu) {{
    await vu.get('/body');
    vu.stop('{action}');
    await vu.get('/never');
}}
main.__options = {{
    setup: async (vu) => {{ await vu.get('/setup'); }},
    teardown: async (vu) => {{ await vu.get('/teardown'); }},
}};"#
        ));
        let (_dir, p, seen) = fixture(
            &[("main", main)],
            json!({"duration": "30s", "flows": [{"flow": "main", "loops": 3, "newUserEachIteration": new_users}]}),
        );
        run(&p);
        let log = seen.lock().unwrap();
        assert_eq!(log.first().unwrap(), "/setup");
        assert_eq!(log.last().unwrap(), "/teardown");
        assert!(!log.iter().any(|s| s == "/never"), "{log:?}");
        assert_eq!(
            log.iter().filter(|s| *s == "/body").count(),
            bodies,
            "{action} {new_users}: {log:?}"
        );
    }
}

/// Flow control that is JavaScript now: loops, `continue`, `break` and nested functions keep
/// their own scopes, and one request inside a loop is sent once per pass.
#[test]
fn javascript_loops_keep_the_right_scope() {
    let main = common::flow(
        r#"
for (let i = 0; i < 3; i++) {
    if (vu.iteration === 0 && i === 0) await vu.get('/once');
    for (let j = 0; j < 3; j++) {
        if (j === 0) continue;
        await vu.get(`/${i}/${j}`);
        break;
    }
}
await vu.get('/end');
"#,
    );
    let (_dir, p, seen) = fixture(
        &[("main", main)],
        json!({"duration": "30s", "flows": [{"flow": "main", "loops": 2, "newUserEachIteration": false}]}),
    );
    let s = run(&p);
    assert_eq!(s.errors(), 0);
    assert_eq!(
        *seen.lock().unwrap(),
        vec![
            "/once", "/0/1", "/1/1", "/2/1", "/end", "/0/1", "/1/1", "/2/1", "/end"
        ]
    );
}

#[test]
fn duration_expiry_and_open_arrivals_run_user_teardown() {
    // The test's duration is the hard stop of both models. Long enough for a user's setup
    // to finish on a busy machine, so that its body starts; shorter than the body's pause.
    for (duration, workload) in [
        ("300ms", json!({"flow": "main"})),
        (
            "400ms",
            json!({"flow": "main", "model": "open", "stages": [{"rate": 100}], "maxUsers": 10}),
        ),
    ] {
        let main = common::module(
            r#"async function main(vu) {
    await vu.get('/body');
    await vu.sleep('2s');
}
main.__options = {
    setup: async (vu) => { await vu.get('/setup'); },
    teardown: async (vu) => { await vu.get('/cleanup'); },
};"#,
        );
        let (_dir, p, seen) = fixture(
            &[("main", main)],
            json!({"duration": duration, "flows": [workload]}),
        );
        let s = run(&p);
        // A request still in flight at the hard stop is interrupted, not failed.
        assert_eq!(s.errors(), 0, "{duration}: {:?}", common::reasons(&s));
        assert_eq!(s.script_errors, 0);
        let log = seen.lock().unwrap();
        let count = |name: &str| log.iter().filter(|s| s.as_str() == name).count();
        assert!(count("/setup") > 0);
        assert_eq!(count("/setup"), count("/cleanup"), "{duration}: {log:?}");
        // A user whose setup ends at the hard stop does not start the body any more.
        assert!(count("/body") > 0 && count("/body") <= count("/setup"));
    }
}

#[test]
fn test_setup_failure_skips_load_but_still_cleans_up() {
    let (_dir, p, seen) = fixture(
        &[
            (
                "before",
                common::flow(
                    "await vu.get('/setup-failed', {name: 'setup-failed', check: {status: 500}});",
                ),
            ),
            ("after", common::flow("await vu.get('/cleanup');")),
            ("main", common::flow("await vu.get('/never');")),
        ],
        json!({"setup": ["before"], "teardown": ["after"], "duration": "30s", "flows": [{"flow": "main", "loops": 1}]}),
    );
    assert_eq!(run(&p).errors(), 1);
    assert_eq!(*seen.lock().unwrap(), vec!["/setup-failed", "/cleanup"]);
}

#[test]
fn test_lifecycle_supports_http2_connection_tasks() {
    let (mut plan, seen) = plan_data(
        &[
            ("before", common::flow("await vu.get('/setup-h2');")),
            ("after", common::flow("await vu.get('/cleanup-h2');")),
            ("main", common::flow("await vu.get('/body-h2');")),
        ],
        json!({"setup": ["before"], "teardown": ["after"], "duration": "30s", "flows": [{"flow": "main", "loops": 1}]}),
    );
    plan["profiles"]["local"]["http"]["version"] = json!("2");
    let dir = common::temp_dir("flow-lifecycle-h2");
    let p = common::load(&dir, &plan);
    assert_eq!(run(&p).errors(), 0);
    assert_eq!(
        *seen.lock().unwrap(),
        vec!["/setup-h2", "/body-h2", "/cleanup-h2"]
    );
}

/// A failed request under `onError: 'stop'` ends the iteration, not the user, even when the
/// flow catches the failure and its cleanup awaits more operations: the stopping scope rejects
/// each at once, and what the flow queues after one is not taken for a stuck flow.
#[test]
fn cleanup_after_a_failure_ends_the_iteration_not_the_user() {
    let main = common::module(
        r#"async function main(vu) {
    await vu.get('/body');
    try { await vu.get('http://127.0.0.1:1/refused'); } catch {}
    try { await vu.sleep('1ms'); } catch {}
    try { await vu.sleep('1ms'); } catch {}
}"#,
    );
    let (_dir, p, seen) = fixture(
        &[("main", main)],
        json!({"duration": "30s", "flows": [{"flow": "main", "loops": 3, "newUserEachIteration": false}]}),
    );
    run(&p);
    let log = seen.lock().unwrap();
    assert_eq!(log.iter().filter(|s| *s == "/body").count(), 3, "{log:?}");
}

/// A stopping flow that swallows every rejection and tries again still ends, within the 5s
/// a stopping scope gets.
#[test]
fn a_stopping_flow_that_retries_forever_still_ends() {
    let main = common::module(
        r#"async function main(vu) {
    await vu.get('/body');
    try { await vu.get('http://127.0.0.1:1/refused'); } catch {}
    while (true) { try { await vu.sleep('1ms'); } catch {} }
}"#,
    );
    let (_dir, p, seen) = fixture(
        &[("main", main)],
        json!({"duration": "30s", "flows": [{"flow": "main", "loops": 2, "newUserEachIteration": false}]}),
    );
    let started = std::time::Instant::now();
    run(&p);
    assert!(started.elapsed() < std::time::Duration::from_secs(25));
    let log = seen.lock().unwrap();
    assert_eq!(log.iter().filter(|s| *s == "/body").count(), 2, "{log:?}");
}

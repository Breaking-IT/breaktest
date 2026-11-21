//! Flow lifecycle and control acceptance against an in-process HTTP server.
use bt_engine::Summary;
use bytes::Bytes;
use http_body_util::Full;
use hyper::{Response, service::service_fn};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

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
) -> (PathBuf, bt_plan::Loaded, Arc<Mutex<Vec<String>>>) {
    let (plan, seen) = plan_data(flows, test);
    let dir = common::temp_dir("wp2");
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
    let (dir, p, seen) = fixture(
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
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn next_iteration_and_stop_user_do_not_skip_teardown() {
    for action in ["iteration", "user"] {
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
        let (dir, p, seen) = fixture(
            &[("main", main)],
            json!({"duration": "30s", "flows": [{"flow": "main", "loops": 3}]}),
        );
        run(&p);
        let log = seen.lock().unwrap();
        assert_eq!(log.first().unwrap(), "/setup");
        assert_eq!(log.last().unwrap(), "/teardown");
        assert!(!log.iter().any(|s| s == "/never"), "{log:?}");
        assert_eq!(
            log.iter().filter(|s| *s == "/body").count(),
            if action == "user" { 1 } else { 3 }
        );
        std::fs::remove_dir_all(dir).unwrap();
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
    let (dir, p, seen) = fixture(
        &[("main", main)],
        json!({"duration": "30s", "flows": [{"flow": "main", "loops": 2}]}),
    );
    let s = run(&p);
    assert_eq!(s.errors(), 0);
    assert_eq!(
        *seen.lock().unwrap(),
        vec![
            "/once", "/0/1", "/1/1", "/2/1", "/end", "/0/1", "/1/1", "/2/1", "/end"
        ]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn checks_reject_cycles_missing_calls_and_bad_choices() {
    // Static checks of native step data, as the importers produce it.
    let plan = json!({
        "version": 3,
        "name": "invalid",
        "shared": {"transactions": {
            "a": {"steps": [{"call": "b"}]},
            "b": {"steps": [{"call": "a"}]},
        }},
        "flows": {"main": {"steps": [
            {"call": "absent"},
            {"stop": "loop"},
            {"percent": {"of": 101, "steps": []}},
            {"choose": {"by": "weight", "options": [{"weight": 0, "steps": []}]}},
            {"timeBox": {"for": "0ms", "steps": []}},
        ]}},
        "tests": {},
    });
    let p = bt_plan::from_json(std::path::Path::new("/tmp/wp2-invalid.json"), &plan);
    for code in [
        "call-cycle",
        "unknown-fragment",
        "loop-control",
        "percentage",
        "choice-weight",
        "time-box",
    ] {
        assert!(
            p.diagnostics.iter().any(|d| d.code == code),
            "{code}: {:?}",
            p.diagnostics
        );
    }
}

#[test]
fn duration_expiry_and_open_arrivals_run_user_teardown() {
    // The test's duration is the hard stop of both models.
    for (duration, workload) in [
        ("20ms", json!({"flow": "main"})),
        (
            "30ms",
            json!({"flow": "main", "model": "open", "stages": [{"rate": 100}], "maxUsers": 10}),
        ),
    ] {
        let main = common::module(
            r#"async function main(vu) {
    await vu.get('/body');
    await vu.sleep('40ms');
}
main.__options = {
    setup: async (vu) => { await vu.get('/setup'); },
    teardown: async (vu) => { await vu.get('/cleanup'); },
};"#,
        );
        let (dir, p, seen) = fixture(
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
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn test_setup_failure_skips_load_but_still_cleans_up() {
    let (dir, p, seen) = fixture(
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
    std::fs::remove_dir_all(dir).unwrap();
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
    let dir = common::temp_dir("wp2-h2");
    let p = common::load(&dir, &plan);
    assert_eq!(run(&p).errors(), 0);
    assert_eq!(
        *seen.lock().unwrap(),
        vec!["/setup-h2", "/body-h2", "/cleanup-h2"]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

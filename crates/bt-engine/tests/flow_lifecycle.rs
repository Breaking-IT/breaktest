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

/// What a request of `run_data_flow` says about its user, from its query.
#[derive(Debug, Clone)]
struct Seen {
    phase: String,
    slot: u64,
    slot_iteration: u64,
    id: u64,
    iteration: u64,
    test_started: f64,
    user_started: f64,
    iteration_started: f64,
    now: f64,
    flow: String,
    workload: String,
}

fn parse_run_data(uri: &str) -> Option<Seen> {
    let (path, query) = uri.split_once('?')?;
    let value = |key: &str| {
        query
            .split('&')
            .find_map(|pair| pair.strip_prefix(&format!("{key}=")))
            .unwrap_or_else(|| panic!("{uri} has no {key}"))
            .to_owned()
    };
    let number = |key: &str| value(key).parse::<f64>().unwrap();
    Some(Seen {
        phase: path.trim_start_matches('/').to_owned(),
        slot: number("slot") as u64,
        slot_iteration: number("si") as u64,
        id: number("id") as u64,
        iteration: number("it") as u64,
        test_started: number("t"),
        user_started: number("u"),
        iteration_started: number("i"),
        now: number("now"),
        flow: value("f"),
        workload: value("w"),
    })
}

/// Every phase of a user sends what its `vu` says about it.
const RUN_DATA: &str = r#"const report = (vu, phase) => vu.get(`/${phase}?slot=${vu.slot}&si=${vu.slotIteration}&id=${vu.id}&it=${vu.iteration}&t=${vu.testStartedAt}&u=${vu.userStartedAt}&i=${vu.iterationStartedAt}&now=${Date.now()}&f=${vu.flow}&w=${vu.workload}`);
async function main(vu) {
    await vu.sleep("5ms");
    await report(vu, 'body');
}
main.__options = {
    setup: async (vu) => { await report(vu, 'setup'); },
    teardown: async (vu) => { await report(vu, 'teardown'); },
};"#;

fn run_data(new_users: bool, workers: usize) -> Vec<Seen> {
    let (_dir, p, seen) = fixture(
        &[
            ("main", common::module(RUN_DATA)),
            ("before", common::module(RUN_DATA)),
        ],
        json!({"setup": ["before"], "duration": "30s", "flows": [{"flow": "main", "name": "Shoppers", "loops": 3, "newUserEachIteration": new_users, "stages": [{"users": 3}]}]}),
    );
    let s = bt_engine::run(
        Arc::new(bt_engine::compile(&p).unwrap()),
        &common::options("test").workers(workers),
    )
    .unwrap();
    assert_eq!(s.errors(), 0, "{:?}", common::reasons(&s));
    let log = seen.lock().unwrap();
    log.iter().filter_map(|uri| parse_run_data(uri)).collect()
}

#[test]
fn a_slot_keeps_its_number_and_counts_its_iterations_across_new_users() {
    for new_users in [true, false] {
        let seen = run_data(new_users, 2);
        let context = format!("newUserEachIteration {new_users}: {seen:#?}");
        // The test's setup user is a slot of its own, named after its flow.
        let (lifecycle, load): (Vec<_>, Vec<_>) = seen.iter().partition(|s| s.flow == "before");
        assert_eq!(lifecycle.len(), 3, "{context}");
        for s in &lifecycle {
            assert_eq!(
                (s.slot, s.slot_iteration, s.workload.as_str()),
                (1, 0, "before")
            );
        }
        let bodies: Vec<_> = load.iter().filter(|s| s.phase == "body").collect();
        assert_eq!(bodies.len(), 9, "{context}");
        for slot in 1..=3 {
            let mut of_slot: Vec<_> = bodies.iter().filter(|s| s.slot == slot).collect();
            of_slot.sort_by_key(|s| s.slot_iteration);
            assert_eq!(
                of_slot.iter().map(|s| s.slot_iteration).collect::<Vec<_>>(),
                vec![0, 1, 2],
                "slot {slot}: {context}"
            );
            for s in &of_slot {
                assert_eq!(s.iteration, if new_users { 0 } else { s.slot_iteration });
                assert_eq!(s.id, if new_users { s.id } else { of_slot[0].id });
            }
            // Iterations of one slot start one after the other.
            for pair in of_slot.windows(2) {
                assert!(
                    pair[0].iteration_started <= pair[1].iteration_started,
                    "{context}"
                );
            }
        }
        // Ids stay unique per user: one per iteration with new users, one per slot without.
        let mut ids: Vec<_> = bodies.iter().map(|s| s.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), if new_users { 9 } else { 3 }, "{context}");
        let test_started = seen[0].test_started;
        for s in &seen {
            assert_eq!(s.test_started, test_started, "{context}");
            assert!(s.test_started <= s.user_started, "{s:?}");
            assert!(s.user_started <= s.iteration_started, "{s:?}");
            // Windows V8 wall time can lag the native user-creation clock by a timer tick.
            let resolution_ms = if cfg!(windows) { 16.0 } else { 0.0 };
            assert!(s.iteration_started <= s.now + resolution_ms, "{s:?}");
        }
        for s in &load {
            assert_eq!((s.flow.as_str(), s.workload.as_str()), ("main", "Shoppers"));
        }
        // Setup, the iterations and teardown of a user agree on what it is.
        for s in load.iter().filter(|s| s.phase != "body") {
            assert!(
                bodies
                    .iter()
                    .any(|b| b.id == s.id && b.slot == s.slot && b.user_started == s.user_started),
                "{s:?}: {context}"
            );
        }
    }
}

/// A validation runs each flow with one user in slot 1; a background branch sees its user's
/// run data.
#[test]
fn validation_and_background_branches_see_the_run_data() {
    let main = common::module(
        r#"async function main(vu) {
    await vu.get(`/main?slot=${vu.slot}&si=${vu.slotIteration}&w=${vu.workload}&f=${vu.flow}&u=${vu.userStartedAt}`);
    await vu.background({key: 'side', onIterationEnd: 'wait'}, async bg => {
        await bg.get(`/bg?slot=${bg.slot}&si=${bg.slotIteration}&w=${bg.workload}&f=${bg.flow}&u=${bg.userStartedAt}`);
    });
}"#,
    );
    let (_dir, p, seen) = fixture(
        &[("main", main)],
        json!({"duration": "30s", "flows": [{"flow": "main", "loops": 1}]}),
    );
    let s = bt_engine::run(
        Arc::new(bt_engine::compile(&p).unwrap()),
        &common::options("test").validate(true),
    )
    .unwrap();
    assert_eq!(s.errors(), 0, "{:?}", common::reasons(&s));
    let log = seen.lock().unwrap();
    let query = |path: &str| {
        log.iter()
            .find(|u| u.starts_with(path))
            .unwrap_or_else(|| panic!("{path}: {log:?}"))
            .split_once('?')
            .unwrap()
            .1
            .to_owned()
    };
    let main = query("/main");
    assert!(main.starts_with("slot=1&si=0&w=main&f=main&u="), "{main}");
    assert_eq!(query("/bg"), main);
}

#[test]
fn test_started_at_is_a_wall_clock_time() {
    let seen = run_data(false, 1);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as f64;
    assert!(seen[0].test_started > now - 60_000.0 && seen[0].test_started <= now);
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

//! `vu.background` (JMeter's fork controller) against an in-process HTTP server.
//! `/slow…` answers after 50 ms, `/fail…` with 500, anything else at once with 200.
use bt_engine::metrics::Kind;
use bt_engine::{Options, Summary};
use bytes::Bytes;
use http_body_util::Full;
use hyper::{Response, StatusCode, service::service_fn};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

mod common;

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
                                let path = r.uri().path().to_owned();
                                log.lock().unwrap().push(path.clone());
                                async move {
                                    if path.starts_with("/slow") {
                                        tokio::time::sleep(Duration::from_millis(50)).await;
                                    }
                                    let mut response =
                                        Response::new(Full::new(Bytes::from_static(b"ok")));
                                    if path.starts_with("/fail") {
                                        *response.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
                                    }
                                    Ok::<_, std::convert::Infallible>(response)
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

/// A plan whose flow `main` is `flow`, run by test `test` for `loops` iterations of one user.
fn fixture_flow(flow: Value, loops: u64) -> (PathBuf, bt_plan::Loaded, Arc<Mutex<Vec<String>>>) {
    let (base, seen) = server();
    let dir = common::temp_dir("background");
    let plan = common::plan(
        &base,
        &[("main", flow)],
        json!({"duration": "1m", "flows": [{"flow": "main", "loops": loops}]}),
    );
    let loaded = common::load(&dir, &plan);
    (dir, loaded, seen)
}

/// As [`fixture_flow`], for a flow with the default `onError: stop` that runs `body`.
fn fixture(body: &str, loops: u64) -> (PathBuf, bt_plan::Loaded, Arc<Mutex<Vec<String>>>) {
    fixture_flow(common::flow(body), loops)
}

fn run(p: &bt_plan::Loaded) -> Summary {
    common::run(p, "test")
}

fn count(seen: &Arc<Mutex<Vec<String>>>, prefix: &str) -> usize {
    seen.lock()
        .unwrap()
        .iter()
        .filter(|p| p.starts_with(prefix))
        .count()
}

/// Samples recorded for an unnamed GET request to `path`, and how many failed.
fn recorded(s: &Summary, path: &str) -> (u64, u64) {
    s.entries
        .get(&(Kind::Request, path.to_owned()))
        .map_or((0, 0), |stats| (stats.count, stats.errors))
}

#[test]
fn keep_alive_polls_beside_the_flow_with_shared_variables() {
    // The corpus's fork pattern: poll while the main flow says the player is playing.
    let (dir, p, seen) = fixture(
        r#"
        vu.vars.playing = 'true';
        await vu.background({key: 'Keep alive'}, async bg => {
            while (bg.vars.playing === 'true') {
                await bg.get('/ping');
                await bg.sleep('20ms');
            }
        });
        await vu.get('/start');
        await vu.sleep('150ms');
        vu.vars.playing = 'false';
        await vu.sleep('60ms');
        await vu.get('/end');
        "#,
        1,
    );
    let s = run(&p);
    assert_eq!(s.errors(), 0, "{:?}", common::reasons(&s));
    let log = seen.lock().unwrap().clone();
    let pings = count(&seen, "/ping");
    assert!(pings >= 3, "the background polled beside the flow: {log:?}");
    // It saw `playing` turn false: no ping after the flow's last request.
    let end = log.iter().position(|p| p == "/end").unwrap();
    assert!(!log[end..].iter().any(|p| p == "/ping"), "{log:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn iteration_end_stops_after_the_request_in_flight_or_cancels_it() {
    let body = |end: &str| {
        format!(
            r#"
            await vu.background({{key: 'Busy', onIterationEnd: '{end}'}}, async bg => {{
                for (let i = 0; i < 1000; i++) await bg.get('/slow');
            }});
            await vu.sleep('120ms');
            "#
        )
    };
    // stop: the request in flight finishes and is recorded, then the branch ends.
    let (dir, p, seen) = fixture(&body("stop"), 2);
    let s = run(&p);
    let sent = count(&seen, "/slow");
    assert!(
        (2..20).contains(&sent),
        "two short iterations, not 1000 requests: {sent}"
    );
    assert_eq!(
        recorded(&s, "/slow"),
        (sent as u64, 0),
        "every request sent was finished and recorded"
    );
    assert_eq!(s.errors(), 0, "{:?}", common::reasons(&s));
    std::fs::remove_dir_all(dir).unwrap();
    // cancel: the request in flight is dropped; in a TypeScript flow it is recorded once, as
    // failed (a cancelled request that was sent).
    let (dir, p, seen) = fixture(&body("cancel"), 2);
    let s = run(&p);
    std::thread::sleep(Duration::from_millis(100));
    let sent = count(&seen, "/slow") as u64;
    let (count, errors) = recorded(&s, "/slow");
    assert!(
        (2..20).contains(&sent),
        "two short iterations, not 1000 requests: {sent}"
    );
    assert_eq!(count, sent, "every request sent is recorded once");
    assert_eq!(
        errors, 2,
        "the one in flight at the end of each iteration was cancelled"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn wait_holds_the_iteration_and_keep_survives_it() {
    // wait: each iteration ends only when its background is done.
    let (dir, p, seen) = fixture(
        r#"
        await vu.background({key: 'Finish first', onIterationEnd: 'wait'}, async bg => {
            for (let i = 0; i < 3; i++) await bg.get('/slow-wait');
        });
        await vu.get('/main');
        "#,
        2,
    );
    let s = run(&p);
    assert_eq!(count(&seen, "/slow-wait"), 6);
    assert_eq!(s.errors(), 0, "{:?}", common::reasons(&s));
    std::fs::remove_dir_all(dir).unwrap();
    // keep + skip: started once, it runs on through the user's later iterations.
    let (dir, p, seen) = fixture(
        r#"
        await vu.background({key: 'Session', onIterationEnd: 'keep'}, async bg => {
            await bg.get('/begin');
            for (let i = 0; i < 1000; i++) {
                await bg.get('/tick');
                await bg.sleep('10ms');
            }
        });
        await vu.get('/main');
        await vu.sleep('30ms');
        "#,
        3,
    );
    let s = run(&p);
    assert_eq!(count(&seen, "/main"), 3);
    assert_eq!(count(&seen, "/begin"), 1, "skipped while still running");
    assert!(count(&seen, "/tick") >= 4, "{}", count(&seen, "/tick"));
    assert_eq!(s.errors(), 0, "{:?}", common::reasons(&s));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn if_running_restart_starts_again_and_skip_does_not() {
    let body = |if_running: &str| {
        format!(
            r#"
            for (let n = 0; n < 3; n++) {{
                await vu.background({{key: 'Poll', ifRunning: '{if_running}', onIterationEnd: 'stop'}}, async bg => {{
                    await bg.get('/begin');
                    for (let i = 0; i < 1000; i++) {{
                        await bg.get('/tick');
                        await bg.sleep('10ms');
                    }}
                }});
                await vu.sleep('30ms');
            }}
            "#
        )
    };
    let (dir, p, seen) = fixture(&body("restart"), 1);
    run(&p);
    assert_eq!(
        count(&seen, "/begin"),
        3,
        "restarted each time it was started"
    );
    std::fs::remove_dir_all(dir).unwrap();
    let (dir, p, seen) = fixture(&body("skip"), 1);
    run(&p);
    assert_eq!(count(&seen, "/begin"), 1, "skipped while running");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn on_error_continues_by_default_or_ends_the_branch_or_the_iteration() {
    let body = |on_error: &str| {
        format!(
            r#"
            await vu.background({{key: 'Checker', onError: '{on_error}'}}, async bg => {{
                await bg.get('/fail');
                await bg.get('/after-failure');
            }});
            await vu.sleep('150ms');
            await vu.get('/main-end');
            "#
        )
    };
    let cases = [
        ("continue", 1, 1),
        ("stop", 0, 1),
        ("endIteration", 0, 0),
        ("endIterationNow", 0, 0),
    ];
    for (on_error, after_failure, main_end) in cases {
        let (dir, p, seen) = fixture(&body(on_error), 1);
        let s = run(&p);
        assert_eq!(count(&seen, "/after-failure"), after_failure, "{on_error}");
        assert_eq!(count(&seen, "/main-end"), main_end, "{on_error}");
        assert_eq!(
            s.errors(),
            1,
            "{on_error}: the failure is recorded once: {:?}",
            common::reasons(&s)
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn background_failures_do_not_follow_the_workload_error_policy() {
    // The flow stops the user on errors; a failure in the background does not.
    let (dir, p, seen) = fixture_flow(
        common::flow_on_error(
            "stopUser",
            r#"
            await vu.background({key: 'Checker'}, bg => bg.get('/fail'));
            await vu.sleep('50ms');
            await vu.get('/main');
            "#,
        ),
        2,
    );
    let s = run(&p);
    assert_eq!(count(&seen, "/main"), 2);
    assert_eq!(s.errors(), 2, "{:?}", common::reasons(&s));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn checks_keep_loop_control_inside_the_background() {
    // A static check of native plan data, as importers produce and check it.
    let dir = common::temp_dir("background-check");
    let plan = json!({
        "version": 3,
        "name": "B",
        "profiles": {"local": {"http": {"baseUrl": "http://localhost"}}},
        "flows": {"main": {"steps": [
            {"repeat": {"count": 2, "steps": [{"background": {"name": "B", "steps": [{"stop": "loop"}]}}]}},
        ]}},
    });
    let loaded = bt_plan::from_json(&dir.join("plan.json"), &plan);
    assert!(
        loaded.diagnostics.iter().any(|d| d.code == "loop-control"),
        "{:?}",
        loaded.diagnostics
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn validation_runs_backgrounds_and_ends_them_with_the_iteration() {
    // Validation skips pauses, so a keep-alive loop spins; it still ends with its iteration.
    let (dir, p, seen) = fixture(
        r#"
        vu.vars.playing = 'true';
        await vu.background({key: 'Keep alive'}, async bg => {
            while (bg.vars.playing === 'true') {
                await bg.get('/ping');
                await bg.sleep('5s');
            }
        });
        await vu.get('/slow-main');
        vu.vars.playing = 'false';
        "#,
        1,
    );
    let target = bt_engine::Target {
        validate: true,
        ..Default::default()
    };
    let options = Options {
        validate: true,
        ..common::options("test")
    };
    let s = bt_engine::run(
        Arc::new(bt_engine::compile_for(&p, &target).unwrap()),
        &options,
    )
    .unwrap();
    assert_eq!(s.errors(), 0, "{:?}", common::reasons(&s));
    let pings = count(&seen, "/ping");
    assert!((1..1000).contains(&pings), "{pings}");
    std::fs::remove_dir_all(dir).unwrap();
}

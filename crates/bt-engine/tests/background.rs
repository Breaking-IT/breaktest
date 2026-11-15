//! `background` steps (JMeter's fork controller) against an in-process HTTP server.
//! `/slow…` answers after 50 ms, `/fail…` with 500, anything else at once with 200.
use bt_engine::metrics::Kind;
use bt_engine::{Options, Summary};
use bytes::Bytes;
use http_body_util::Full;
use hyper::{Response, StatusCode, service::service_fn};
use hyper_util::rt::TokioIo;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn fixture(body: &str) -> (PathBuf, bt_plan::load::Loaded, Arc<Mutex<Vec<String>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(listener.local_addr().unwrap()).unwrap();
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let log = log.clone();
                tokio::spawn(async move {
                    let _ = hyper_util::server::conn::auto::Builder::new(hyper_util::rt::TokioExecutor::new())
                        .serve_connection(
                            TokioIo::new(stream),
                            service_fn(move |r: hyper::Request<hyper::body::Incoming>| {
                                let path = r.uri().path().to_owned();
                                log.lock().unwrap().push(path.clone());
                                async move {
                                    if path.starts_with("/slow") {
                                        tokio::time::sleep(Duration::from_millis(50)).await;
                                    }
                                    let mut response = Response::new(Full::new(Bytes::from_static(b"ok")));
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
    let dir = std::env::temp_dir().join(format!("bt-background-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    let yaml = format!("version: 3\nname: Background\nprofiles: {{local: {{http: {{baseUrl: 'http://{}'}}}}}}\n{body}", rx.recv().unwrap());
    let path = dir.join("plan.yaml");
    std::fs::write(&path, &yaml).unwrap();
    let loaded = bt_plan::check(&path);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    (dir, loaded, seen)
}

fn run(p: &bt_plan::load::Loaded) -> Summary {
    let options = Options { test: Some("test".into()), workers: Some(1), insecure: false, validate: false, quiet: true, writer: None, events: false, csv: None, stop: None };
    bt_engine::run(Arc::new(bt_engine::compile(p).unwrap()), &options).unwrap()
}

fn count(seen: &Arc<Mutex<Vec<String>>>, prefix: &str) -> usize {
    seen.lock().unwrap().iter().filter(|p| p.starts_with(prefix)).count()
}

/// Samples recorded for an unnamed GET request to `path`.
fn recorded(s: &Summary, path: &str) -> u64 {
    s.entries.get(&(Kind::Request, path.to_owned())).map_or(0, |stats| stats.count)
}

#[test]
fn keep_alive_polls_beside_the_flow_with_shared_variables() {
    // The corpus's fork pattern: poll while the main flow says the player is playing.
    let (dir, p, seen) = fixture(
        r#"
flows:
  main:
    steps:
      - set: {playing: "true"}
      - background:
          name: Keep alive
          steps:
            - while:
                condition: '"${playing}" == "true"'
                steps:
                  - request: {path: /ping}
                  - think: 20ms
      - request: {path: /start}
      - think: 150ms
      - set: {playing: "false"}
      - think: 60ms
      - request: {path: /end}
tests: {test: {duration: 1m, flows: [{flow: main, loops: 1}]}}
"#,
    );
    let s = run(&p);
    assert_eq!(s.errors(), 0);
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
    let plan = |end: &str| {
        format!(
            r#"
flows:
  main:
    steps:
      - background:
          name: Busy
          onIterationEnd: {end}
          steps:
            - repeat: {{count: 1000, steps: [{{request: {{path: /slow}}}}]}}
      - think: 120ms
tests: {{test: {{duration: 1m, flows: [{{flow: main, loops: 2}}]}}}}
"#
        )
    };
    // stop: the request in flight finishes and is recorded, then the branch ends.
    let (dir, p, seen) = fixture(&plan("stop"));
    let s = run(&p);
    let sent = count(&seen, "/slow");
    assert!((2..20).contains(&sent), "two short iterations, not 1000 requests: {sent}");
    assert_eq!(recorded(&s, "/slow"), sent as u64, "every request sent was finished and recorded");
    assert_eq!(s.errors(), 0);
    std::fs::remove_dir_all(dir).unwrap();
    // cancel: the request in flight is dropped, unrecorded.
    let (dir, p, seen) = fixture(&plan("cancel"));
    let s = run(&p);
    std::thread::sleep(Duration::from_millis(100));
    let sent = count(&seen, "/slow") as u64;
    assert!(recorded(&s, "/slow") < sent, "recorded {} of {sent}", recorded(&s, "/slow"));
    assert_eq!(s.errors(), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn wait_holds_the_iteration_and_keep_survives_it() {
    // wait: each iteration ends only when its background is done.
    let (dir, p, seen) = fixture(
        r#"
flows:
  main:
    steps:
      - background:
          name: Finish first
          onIterationEnd: wait
          steps:
            - repeat: {count: 3, steps: [{request: {path: /slow-wait}}]}
      - request: {path: /main}
tests: {test: {duration: 1m, flows: [{flow: main, loops: 2}]}}
"#,
    );
    let s = run(&p);
    assert_eq!(count(&seen, "/slow-wait"), 6);
    assert_eq!(s.errors(), 0);
    std::fs::remove_dir_all(dir).unwrap();
    // keep + skip: started once, it runs on through the user's later iterations.
    let (dir, p, seen) = fixture(
        r#"
flows:
  main:
    steps:
      - background:
          name: Session
          onIterationEnd: keep
          steps:
            - request: {path: /begin}
            - repeat: {count: 1000, steps: [{request: {path: /tick}}, {think: 10ms}]}
      - request: {path: /main}
      - think: 30ms
tests: {test: {duration: 1m, flows: [{flow: main, loops: 3}]}}
"#,
    );
    let s = run(&p);
    assert_eq!(count(&seen, "/main"), 3);
    assert_eq!(count(&seen, "/begin"), 1, "skipped while still running");
    assert!(count(&seen, "/tick") >= 4, "{}", count(&seen, "/tick"));
    assert_eq!(s.errors(), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn if_running_restart_starts_again_and_default_stop_restarts_each_iteration() {
    let plan = |if_running: &str, end: &str| {
        format!(
            r#"
flows:
  main:
    steps:
      - repeat:
          count: 3
          steps:
            - background:
                name: Poll
                ifRunning: {if_running}
                onIterationEnd: {end}
                steps:
                  - request: {{path: /begin}}
                  - repeat: {{count: 1000, steps: [{{request: {{path: /tick}}}}, {{think: 10ms}}]}}
            - think: 30ms
tests: {{test: {{duration: 1m, flows: [{{flow: main, loops: 1}}]}}}}
"#
        )
    };
    let (dir, p, seen) = fixture(&plan("restart", "stop"));
    run(&p);
    assert_eq!(count(&seen, "/begin"), 3, "restarted each time the step was reached");
    std::fs::remove_dir_all(dir).unwrap();
    let (dir, p, seen) = fixture(&plan("skip", "stop"));
    run(&p);
    assert_eq!(count(&seen, "/begin"), 1, "skipped while running");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn on_error_continues_by_default_or_ends_the_branch_or_the_iteration() {
    let plan = |on_error: &str| {
        format!(
            r#"
flows:
  main:
    steps:
      - background:
          name: Checker
          onError: {on_error}
          steps:
            - request: {{path: /fail}}
            - request: {{path: /after-failure}}
      - think: 150ms
      - request: {{path: /main-end}}
tests: {{test: {{duration: 1m, flows: [{{flow: main, loops: 1}}]}}}}
"#
        )
    };
    let cases = [("continue", 1, 1), ("stop", 0, 1), ("endIteration", 0, 0), ("endIterationNow", 0, 0)];
    for (on_error, after_failure, main_end) in cases {
        let (dir, p, seen) = fixture(&plan(on_error));
        let s = run(&p);
        assert_eq!(count(&seen, "/after-failure"), after_failure, "{on_error}");
        assert_eq!(count(&seen, "/main-end"), main_end, "{on_error}");
        assert_eq!(s.errors(), 1, "{on_error}: the failure is recorded once");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn background_failures_do_not_follow_the_workload_error_policy() {
    // The workload stops the user on errors; a failure in the background does not.
    let (dir, p, seen) = fixture(
        r#"
flows:
  main:
    steps:
      - background: {name: Checker, steps: [{request: {path: /fail}}]}
      - think: 50ms
      - request: {path: /main}
tests: {test: {duration: 1m, flows: [{flow: main, loops: 2}]}}
"#,
    );
    let mut program = bt_engine::compile(&p).unwrap();
    program.flows["main"].on_error = bt_engine::program::OnError::StopUser;
    let options = Options { test: Some("test".into()), workers: Some(1), insecure: false, validate: false, quiet: true, writer: None, events: false, csv: None, stop: None };
    let s = bt_engine::run(Arc::new(program), &options).unwrap();
    assert_eq!(count(&seen, "/main"), 2);
    assert_eq!(s.errors(), 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn checks_keep_loop_control_inside_the_background() {
    let dir = std::env::temp_dir().join(format!("bt-background-check-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("plan.yaml");
    std::fs::write(
        &path,
        "version: 3\nname: B\nprofiles: {local: {http: {baseUrl: 'http://localhost'}}}\nflows:\n  main:\n    steps:\n      - repeat:\n          count: 2\n          steps:\n            - background: {name: B, steps: [{stop: loop}]}\n",
    )
    .unwrap();
    let loaded = bt_plan::check(&path);
    assert!(loaded.diagnostics.iter().any(|d| d.code == "loop-control"), "{:?}", loaded.diagnostics);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn validation_runs_backgrounds_and_ends_them_with_the_iteration() {
    // Validation skips pauses, so a keep-alive loop spins; it still ends with its iteration.
    let (dir, p, seen) = fixture(
        r#"
flows:
  main:
    steps:
      - set: {playing: "true"}
      - background:
          name: Keep alive
          steps:
            - while: {condition: "${playing} == 'true'", steps: [{request: {path: /ping}}, {think: 5s}]}
      - request: {path: /slow-main}
      - set: {playing: "false"}
tests: {test: {duration: 1m, flows: [{flow: main, loops: 1}]}}
"#,
    );
    let options = Options { test: Some("test".into()), workers: Some(1), insecure: false, validate: true, quiet: true, writer: None, events: false, csv: None, stop: None };
    let s = bt_engine::run(Arc::new(bt_engine::compile(&p).unwrap()), &options).unwrap();
    assert_eq!(s.errors(), 0);
    let pings = count(&seen, "/ping");
    assert!((1..1000).contains(&pings), "{pings}");
    std::fs::remove_dir_all(dir).unwrap();
}

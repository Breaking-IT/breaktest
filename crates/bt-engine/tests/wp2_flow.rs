//! Native control flow acceptance against an in-process HTTP server.
use bt_engine::metrics::Kind;
use bt_engine::{Options, Summary};
use bytes::Bytes;
use http_body_util::Full;
use hyper::{Response, service::service_fn};
use hyper_util::rt::TokioIo;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
static NEXT: AtomicUsize = AtomicUsize::new(0);
fn fixture(body: &str) -> (PathBuf, bt_plan::load::Loaded, Arc<Mutex<Vec<String>>>) {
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
    let dir = std::env::temp_dir().join(format!(
        "bt-wp2-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let yaml = format!(
        "version: 2\nname: Flow control\ndefaults: {{http: {{baseUrl: 'http://{}'}}}}\n{body}",
        rx.recv().unwrap()
    );
    let path = dir.join("plan.yaml");
    std::fs::write(&path, &yaml).unwrap();
    let loaded = bt_plan::check(&path);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    (dir, loaded, seen)
}
fn options() -> Options {
    Options {
        scenario: None,
        profile: None,
        workers: Some(1),
        insecure: false,
        validate: false,
        quiet: true,
        writer: None,
        events: false,
        csv: None,
        stop: None,
    }
}
fn run(p: &bt_plan::load::Loaded) -> Summary {
    bt_engine::run(Arc::new(bt_engine::compile(p).unwrap()), &options()).unwrap()
}
#[test]
fn calls_nested_loops_once_and_loop_control_keep_the_right_scope() {
    let (dir, p, seen) = fixture(
        r#"
fragments:
  skip: {steps: [{stop: next}]}
  exit: {steps: [{stop: loop}]}
flows:
  main:
    steps:
      - repeat:
          count: 3
          index: i
          steps:
            - once: [{request: {path: /once}}]
            - repeat:
                count: 3
                index: j
                steps:
                  - if: {condition: '${j} == "0"', then: [{call: skip}]}
                  - request: {path: '/${i}/${j}'}
                  - call: exit
                  - request: {path: /never}
      - request: {path: /end}
scenarios: {test: {workloads: [{flow: main, users: 1, iterations: 2}]}}
"#,
    );
    let compiled = bt_engine::compile(&p).unwrap();
    assert!(compiled.scripts.is_empty());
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
fn choices_percentage_and_seed_are_native_and_repeatable() {
    let (dir, p, seen) = fixture(
        r#"
seed: 42
flows:
  main:
    steps:
      - percent: {of: 0, steps: [{request: {path: /never}}]}
      - percent: {of: 100, steps: [{request: {path: /always}}]}
      - choose:
          by: roundRobin
          options:
            - {steps: [{request: {path: /a}}]}
            - {steps: [{request: {path: /b}}]}
      - choose:
          by: weight
          options:
            - {weight: 0, steps: [{request: {path: /never}}]}
            - {weight: 1, steps: [{request: {path: /weighted}}]}
      - choose:
          by: value
          value: other
          options:
            - {when: gold, steps: [{request: {path: /never}}]}
            - {default: true, steps: [{request: {path: /fallback}}]}
      - choose:
          by: random
          options:
            - {steps: [{request: {path: /random-a}}]}
            - {steps: [{request: {path: /random-b}}]}
scenarios: {test: {workloads: [{flow: main, users: 1, iterations: 6}]}}
"#,
    );
    assert_eq!(run(&p).errors(), 0);
    let a = std::mem::take(&mut *seen.lock().unwrap());
    run(&p);
    assert_eq!(a, *seen.lock().unwrap());
    assert_eq!(a.iter().filter(|s| *s == "/a").count(), 3);
    assert!(!a.iter().any(|s| s == "/never"));
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn scenario_and_user_lifecycle_survive_stop_test() {
    let (dir, p, seen) = fixture(
        r#"
flows:
  before: {steps: [{request: {path: /scenario-setup}}]}
  after: {steps: [{request: {path: /scenario-teardown}}]}
  main:
    setup: [{set: {ready: yes}}, {request: {path: /user-setup}}]
    teardown: [{request: {path: '/user-teardown-${ready}'}}]
    steps:
      - request: {path: /body}
      - stop: test
      - request: {path: /never}
scenarios:
  test:
    setup: [before]
    teardown: [after]
    workloads: [{flow: main, users: 1, iterations: 4}]
"#,
    );
    assert_eq!(run(&p).errors(), 0);
    assert_eq!(
        *seen.lock().unwrap(),
        vec![
            "/scenario-setup",
            "/user-setup",
            "/body",
            "/user-teardown-yes",
            "/scenario-teardown"
        ]
    );
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn next_iteration_and_stop_user_do_not_skip_teardown() {
    for action in ["iteration", "user"] {
        let (dir, p, seen) = fixture(&format!(
            r#"
flows:
  main:
    setup: [{{request: {{path: /setup}}}}]
    teardown: [{{request: {{path: /teardown}}}}]
    steps: [{{request: {{path: /body}}}}, {{stop: {action}}}, {{request: {{path: /never}}}}]
scenarios: {{test: {{workloads: [{{flow: main, users: 1, iterations: 3}}]}}}}
"#
        ));
        run(&p);
        let log = seen.lock().unwrap();
        assert_eq!(log.first().unwrap(), "/setup");
        assert_eq!(log.last().unwrap(), "/teardown");
        assert_eq!(
            log.iter().filter(|s| *s == "/body").count(),
            if action == "user" { 1 } else { 3 }
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
#[test]
fn time_box_and_synthetic_samples_report_once_and_propagate_errors() {
    let (dir, p, seen) = fixture(
        r#"
flows:
  main:
    steps:
      - timeBox: {for: 20ms, steps: [{think: 1ms}, {request: {path: /timed}}]}
      - transaction:
          name: synthetic
          steps:
            - dummy: {name: simulated, body: hello, status: 201, latency: 2ms}
            - sample: {name: script-ok, script: {inline: 'vars.set("sample", "ok");'}}
            - sample: {name: script-fails, script: {inline: 'fail("expected");'}}
      - request: {path: '/after-${sample}'}
scenarios: {test: {workloads: [{flow: main, users: 1, iterations: 1}]}}
"#,
    );
    let s = run(&p);
    assert_eq!(s.entries[&(Kind::Request, "script-fails".into())].count, 1);
    assert_eq!(s.entries[&(Kind::Request, "script-fails".into())].errors, 1);
    assert_eq!(
        s.entries[&(Kind::Transaction, "synthetic".into())].errors,
        1
    );
    assert_eq!(s.entries[&(Kind::Request, "simulated".into())].received, 5);
    assert_eq!(seen.lock().unwrap().last().unwrap(), "/after-ok");
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn checks_reject_cycles_missing_calls_and_bad_choices() {
    let text = r#"version: 2
name: invalid
fragments:
  a: {steps: [{call: b}]}
  b: {steps: [{call: a}]}
flows:
  main:
    steps:
      - call: absent
      - stop: loop
      - percent: {of: 101, steps: []}
      - choose: {by: weight, options: [{weight: 0, steps: []}]}
      - timeBox: {for: 0ms, steps: []}
scenarios: {}
"#;
    let p = bt_plan::check_text(std::path::Path::new("/tmp/wp2-invalid.yaml"), text);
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
    for workload in [
        "{flow: main, users: 1, duration: 20ms}",
        "{flow: main, rate: 100/s, duration: 30ms, maxUsers: 10}",
    ] {
        let (dir, p, seen) = fixture(&format!(
            r#"
flows:
  main:
    setup: [{{request: {{path: /setup}}}}]
    teardown: [{{request: {{path: /cleanup}}}}]
    steps: [{{request: {{path: /body}}}}, {{think: 40ms}}]
scenarios: {{test: {{workloads: [{workload}]}}}}
"#
        ));
        let s = run(&p);
        assert_eq!(s.errors(), 0);
        let log = seen.lock().unwrap();
        let count = |name: &str| log.iter().filter(|s| s.as_str() == name).count();
        assert!(count("/setup") > 0);
        assert_eq!(count("/setup"), count("/cleanup"));
        assert_eq!(count("/setup"), count("/body"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
#[test]
fn scenario_setup_failure_skips_load_but_still_cleans_up() {
    let (dir, p, seen) = fixture(
        r#"
flows:
  before: {steps: [{dummy: {name: setup-failed, status: 500}}]}
  after: {steps: [{request: {path: /cleanup}}]}
  main: {steps: [{request: {path: /never}}]}
scenarios: {test: {setup: [before], teardown: [after], workloads: [{flow: main, users: 1, iterations: 1}]}}
"#,
    );
    assert_eq!(run(&p).errors(), 1);
    assert_eq!(*seen.lock().unwrap(), vec!["/cleanup"]);
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn native_busy_loop_cannot_escape_time_box() {
    let (dir, p, seen) = fixture(
        r#"
flows:
  main:
    steps:
      - timeBox: {for: 5ms, steps: [{repeat: {count: 1000000000, steps: [{set: {x: y}}]}}]}
      - request: {path: /after}
scenarios: {test: {workloads: [{flow: main, users: 1, iterations: 1}]}}
"#,
    );
    let start = std::time::Instant::now();
    assert_eq!(run(&p).errors(), 0);
    assert!(start.elapsed() < std::time::Duration::from_secs(1));
    assert_eq!(*seen.lock().unwrap(), vec!["/after"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn foreach_and_while_consume_only_their_own_loop_signals() {
    let (dir, p, seen) = fixture(
        r#"
flows:
  main:
    steps:
      - forEach:
          in: [skip, take, last]
          as: item
          steps:
            - if: {condition: '${item} == "skip"', then: [{stop: next}]}
            - request: {path: '/${item}'}
            - stop: loop
      - while:
          condition: 'true'
          steps: [{request: {path: /while}}, {stop: loop}, {request: {path: /never}}]
      - request: {path: /after}
scenarios: {test: {workloads: [{flow: main, users: 1, iterations: 1}]}}
"#,
    );
    assert_eq!(run(&p).errors(), 0);
    assert_eq!(*seen.lock().unwrap(), vec!["/take", "/while", "/after"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn switch_selects_dynamic_indices_names_and_both_default_rules() {
    let (dir, p, seen) = fixture(
        r#"
flows:
  main:
    steps:
      - forEach:
          in: ['1', '90', '', named, missing]
          as: selector
          steps:
            - choose:
                by: switch
                value: '${selector}'
                options:
                  - {when: first, steps: [{request: {path: /first}}]}
                  - {when: named, steps: [{request: {path: /named}}]}
                  - {when: default, default: true, steps: [{request: {path: /fallback}}]}
scenarios: {test: {workloads: [{flow: main, users: 1, iterations: 1}]}}
"#,
    );
    assert_eq!(run(&p).errors(), 0);
    assert_eq!(
        *seen.lock().unwrap(),
        vec!["/named", "/first", "/first", "/named", "/fallback"]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn scenario_lifecycle_supports_http2_connection_tasks() {
    let (dir, mut p, seen) = fixture(
        r#"
flows:
  before: {steps: [{request: {path: /setup-h2}}]}
  after: {steps: [{request: {path: /cleanup-h2}}]}
  main: {steps: [{request: {path: /body-h2}}]}
scenarios: {test: {setup: [before], teardown: [after], workloads: [{flow: main, users: 1, iterations: 1}]}}
"#,
    );
    p.plan.as_mut().unwrap().defaults.http.version = Some(bt_plan::model::HttpVersion::Http2);
    assert_eq!(run(&p).errors(), 0);
    assert_eq!(
        *seen.lock().unwrap(),
        vec!["/setup-h2", "/body-h2", "/cleanup-h2"]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

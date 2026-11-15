//! `retry` and `endIfFailed` against an in-process HTTP server.
//! `/fail…` answers 500, `/flaky<N>-<key>` answers 500 the first N times that exact path is
//! asked for and 200 after, `/slow…` answers after 50 ms; anything else answers 200 at once.
use bt_engine::metrics::Kind;
use bt_engine::{Options, Summary};
use bytes::Bytes;
use http_body_util::Full;
use hyper::{Response, StatusCode, service::service_fn};
use hyper_util::rt::TokioIo;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

static NEXT: AtomicUsize = AtomicUsize::new(0);

type Seen = Arc<Mutex<Vec<(String, Instant)>>>;

fn fixture(body: &str) -> (PathBuf, bt_plan::load::Loaded, Seen) {
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(listener.local_addr().unwrap()).unwrap();
            let asked: Arc<Mutex<HashMap<String, usize>>> = Arc::default();
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let (log, asked) = (log.clone(), asked.clone());
                tokio::spawn(async move {
                    let _ = hyper_util::server::conn::auto::Builder::new(hyper_util::rt::TokioExecutor::new())
                        .serve_connection(
                            TokioIo::new(stream),
                            service_fn(move |r: hyper::Request<hyper::body::Incoming>| {
                                let path = r.uri().path().to_owned();
                                log.lock().unwrap().push((path.clone(), Instant::now()));
                                let times = {
                                    let mut asked = asked.lock().unwrap();
                                    let n = asked.entry(path.clone()).or_default();
                                    *n += 1;
                                    *n
                                };
                                async move {
                                    if path.starts_with("/slow") {
                                        tokio::time::sleep(Duration::from_millis(50)).await;
                                    }
                                    let fails = path.starts_with("/fail")
                                        || path.strip_prefix("/flaky").and_then(|rest| rest.split('-').next()?.parse::<usize>().ok()).is_some_and(|n| times <= n);
                                    let mut response = Response::new(Full::new(Bytes::from_static(b"ok")));
                                    if fails {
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
    let dir = std::env::temp_dir().join(format!("bt-retry-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    // These plans go on after a failed step unless a test says otherwise (`run_with`).
    let body = body.replace("  main:\n", "  main:\n    onError: continue\n").replace("{main: {steps:", "{main: {onError: continue, steps:");
    let yaml = format!("version: 3\nname: Retry\nprofiles: {{local: {{http: {{baseUrl: 'http://{}'}}}}}}\n{body}", rx.recv().unwrap());
    let path = dir.join("plan.yaml");
    std::fs::write(&path, &yaml).unwrap();
    let loaded = bt_plan::check(&path);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    (dir, loaded, seen)
}

fn options(csv: Option<PathBuf>) -> Options {
    Options { test: Some("test".into()), workers: Some(1), insecure: false, validate: false, quiet: true, writer: None, events: false, csv, stop: None }
}

fn run(p: &bt_plan::load::Loaded) -> Summary {
    bt_engine::run(Arc::new(bt_engine::compile(p).unwrap()), &options(None)).unwrap()
}

/// Runs with what a failed step does set for every flow.
fn run_with(p: &bt_plan::load::Loaded, on_error: bt_engine::program::OnError) -> Summary {
    let mut program = bt_engine::compile(p).unwrap();
    for flow in program.flows.values_mut() {
        flow.on_error = on_error;
    }
    bt_engine::run(Arc::new(program), &options(None)).unwrap()
}

/// Runs with a CSV file; returns its rows as (name, success, attempt).
fn run_csv(dir: &std::path::Path, p: &bt_plan::load::Loaded) -> (Summary, String, Vec<(String, bool, String)>) {
    let csv = dir.join("results.csv");
    let s = bt_engine::run(Arc::new(bt_engine::compile(p).unwrap()), &options(Some(csv.clone()))).unwrap();
    let text = std::fs::read_to_string(&csv).unwrap();
    let header = text.lines().next().unwrap().to_owned();
    let rows = text
        .lines()
        .skip(1)
        .map(|line| {
            let fields: Vec<&str> = line.split(',').collect();
            (fields[2].to_owned(), fields[4] == "true", fields.get(12).unwrap_or(&"-").to_string())
        })
        .collect();
    (s, header, rows)
}

/// Requests for this path, or for paths under it (`/fail` counts `/fail-bg`).
fn count(seen: &Seen, prefix: &str) -> usize {
    seen.lock().unwrap().iter().filter(|(p, _)| p == prefix || p.starts_with(&format!("{prefix}-"))).count()
}

fn times(seen: &Seen, prefix: &str) -> Vec<Instant> {
    seen.lock().unwrap().iter().filter(|(p, _)| p.starts_with(prefix)).map(|(_, at)| *at).collect()
}

fn stats<'s>(s: &'s Summary, kind: Kind, name: &str) -> Option<&'s bt_engine::metrics::Stats> {
    s.entries.get(&(kind, name.to_owned()))
}

/// Samples and failures recorded for an unnamed GET request to `path`.
fn recorded(s: &Summary, path: &str) -> (u64, u64) {
    stats(s, Kind::Request, &path.to_owned()).map_or((0, 0), |stats| (stats.count, stats.errors))
}

#[test]
fn success_on_a_retry_runs_the_steps_again_and_numbers_the_attempts() {
    let (dir, p, seen) = fixture(
        r#"
flows:
  main:
    steps:
      - retry:
          times: 3
          steps:
            - request: {path: /a}
            - request: {path: /flaky2-x}
            - request: {path: /b}
      - request: {path: /after}
tests: {test: {duration: 1m, flows: [{flow: main, loops: 1}]}}
"#,
    );
    let (s, header, rows) = run_csv(&dir, &p);
    // Two failed attempts, the third passes; the step after the retry runs once.
    assert_eq!((count(&seen, "/a"), count(&seen, "/flaky2-x"), count(&seen, "/b"), count(&seen, "/after")), (3, 3, 1, 1));
    assert_eq!(recorded(&s, "/flaky2-x"), (3, 2));
    assert_eq!(recorded(&s, "/a"), (3, 0));
    assert!(header.ends_with(",error,attempt"), "{header}");
    let attempts: Vec<(&str, &str)> = rows.iter().map(|(name, _, attempt)| (name.as_str(), attempt.as_str())).collect();
    assert_eq!(
        attempts,
        [("/a", "1"), ("/flaky2-x", "1"), ("/a", "2"), ("/flaky2-x", "2"), ("/a", "3"), ("/flaky2-x", "3"), ("/b", "3"), ("/after", "")]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn plans_without_retry_have_no_attempt_column() {
    let (dir, p, _) = fixture("flows: {main: {steps: [{request: {path: /a}}]}}\ntests: {test: {duration: 1m, flows: [{flow: main, loops: 1}]}}\n");
    let (_, header, rows) = run_csv(&dir, &p);
    assert!(header.ends_with(",error"), "{header}");
    assert_eq!(rows[0].2, "-");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn all_attempts_failing_ends_each_attempt_at_its_first_failure_then_applies_on_error() {
    let plan = || {
        format!(
            r#"
flows:
  main:
    steps:
      - retry:
          times: 2
          steps:
            - request: {{path: /fail}}
            - request: {{path: /never}}
      - request: {{path: /after}}
tests: {{test: {{duration: 1m, flows: [{{flow: main, loops: 2}}]}}}}
"#
        )
    };
    use bt_engine::program::OnError;
    // `continue`: the steps after the retry still run, but not the rest of a failed attempt.
    let (dir, p, seen) = fixture(&plan());
    let s = run_with(&p, OnError::Continue);
    assert_eq!((count(&seen, "/fail"), count(&seen, "/never"), count(&seen, "/after")), (6, 0, 2));
    assert_eq!(recorded(&s, "/fail"), (6, 6));
    std::fs::remove_dir_all(dir).unwrap();
    // The flow's `onError: stop` (the next iteration) applies once all attempts failed.
    let (dir, p, seen) = fixture(&plan());
    run_with(&p, OnError::NextIteration);
    assert_eq!((count(&seen, "/fail"), count(&seen, "/after")), (6, 0));
    std::fs::remove_dir_all(dir).unwrap();
    // `stopUser`: the user stops after the first retry gave up.
    let (dir, p, seen) = fixture(&plan());
    run_with(&p, OnError::StopUser);
    assert_eq!((count(&seen, "/fail"), count(&seen, "/after")), (3, 0));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn report_last_records_only_the_last_attempt() {
    let (dir, p, seen) = fixture(
        r#"
flows:
  main:
    steps:
      - retry:
          times: 3
          report: last
          steps:
            - request: {path: /a}
            - request: {path: /flaky2-x}
      - retry:
          times: 1
          report: last
          steps:
            - request: {path: /fail}
tests: {test: {duration: 1m, flows: [{flow: main, loops: 1}]}}
"#,
    );
    let (s, _, rows) = run_csv(&dir, &p);
    assert_eq!((count(&seen, "/a"), count(&seen, "/flaky2-x"), count(&seen, "/fail")), (3, 3, 2));
    // Only the passing attempt counts, and of the one that never passed only the final one.
    assert_eq!(recorded(&s, "/a"), (1, 0));
    assert_eq!(recorded(&s, "/flaky2-x"), (1, 0));
    assert_eq!(recorded(&s, "/fail"), (1, 1));
    assert_eq!(s.requests(), 3);
    let attempts: Vec<(&str, bool, &str)> = rows.iter().map(|(n, ok, a)| (n.as_str(), *ok, a.as_str())).collect();
    assert_eq!(attempts, [("/a", true, "3"), ("/flaky2-x", true, "3"), ("/fail", false, "2")]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn nested_report_last_keeps_inner_attempts_of_the_outer_last_attempt_only() {
    let (dir, p, seen) = fixture(
        r#"
flows:
  main:
    steps:
      - retry:
          times: 1
          report: last
          steps:
            - retry:
                times: 1
                steps: [{request: {path: /fail}}]
tests: {test: {duration: 1m, flows: [{flow: main, loops: 1}]}}
"#,
    );
    let (s, _, rows) = run_csv(&dir, &p);
    assert_eq!(count(&seen, "/fail"), 4);
    // The outer retry's first attempt is dropped whole; its last keeps both inner attempts.
    assert_eq!(recorded(&s, "/fail"), (2, 2));
    assert_eq!(rows.iter().map(|r| r.2.as_str()).collect::<Vec<_>>(), ["1", "2"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn waits_grow_with_backoff_and_random_waits_stay_in_range() {
    let (dir, p, seen) = fixture(
        r#"
flows:
  main:
    steps:
      - retry:
          times: 3
          wait: 60ms
          backoff: 2
          steps: [{request: {path: /fail-backoff}}]
      - retry:
          times: 2
          wait: {min: 40ms, max: 50ms}
          steps: [{request: {path: /fail-random}}]
tests: {test: {duration: 1m, flows: [{flow: main, loops: 1}]}}
"#,
    );
    run(&p);
    let gaps = |at: Vec<Instant>| at.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>();
    let backoff = gaps(times(&seen, "/fail-backoff"));
    assert_eq!(backoff.len(), 3);
    for (gap, want) in backoff.iter().zip([60, 120, 240]) {
        let want = Duration::from_millis(want);
        assert!(*gap >= want && *gap < want + Duration::from_millis(60), "{backoff:?}");
    }
    let random = gaps(times(&seen, "/fail-random"));
    assert_eq!(random.len(), 2);
    assert!(random.iter().all(|g| *g >= Duration::from_millis(40) && *g < Duration::from_millis(90)), "{random:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_transaction_around_a_retry_takes_the_last_attempt_and_all_the_time() {
    let (dir, p, _) = fixture(
        r#"
flows:
  main:
    steps:
      - transaction:
          name: Pay
          steps:
            - retry:
                times: 2
                wait: 80ms
                steps: [{request: {path: /flaky1-pay}}]
      - transaction:
          name: Never
          steps:
            - retry:
                times: 1
                steps: [{request: {path: /fail}}]
      - retry:
          times: 1
          steps:
            - transaction:
                name: Inside
                steps: [{request: {path: /flaky1-inside}}]
tests: {test: {duration: 1m, flows: [{flow: main, loops: 1}]}}
"#,
    );
    let s = run(&p);
    let pay = stats(&s, Kind::Transaction, "Pay").unwrap();
    assert_eq!((pay.count, pay.errors), (1, 0), "the last attempt passed");
    assert!(pay.times.min() >= 80_000, "the wait between attempts is in its time: {} µs", pay.times.min());
    let never = stats(&s, Kind::Transaction, "Never").unwrap();
    assert_eq!((never.count, never.errors), (1, 1));
    // A transaction inside the retry is a result of each attempt.
    let inside = stats(&s, Kind::Transaction, "Inside").unwrap();
    assert_eq!((inside.count, inside.errors), (2, 1));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn end_if_failed_iteration_skips_the_rest_of_a_failed_iteration_only() {
    let (dir, p, seen) = fixture(
        r#"
flows:
  main:
    steps:
      - request: {path: /flaky1-first}
      - endIfFailed: iteration
      - request: {path: /after}
tests: {test: {duration: 1m, flows: [{flow: main, loops: 3}]}}
"#,
    );
    run(&p);
    // The first iteration failed and ended; the next ones did not fail and went on.
    assert_eq!((count(&seen, "/flaky1-first"), count(&seen, "/after")), (3, 2));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn end_if_failed_user_stops_the_user_after_its_teardown() {
    let (dir, p, seen) = fixture(
        r#"
flows:
  main:
    teardown: [{request: {path: /teardown}}]
    steps:
      - request: {path: /fail}
      - endIfFailed: user
      - request: {path: /after}
tests: {test: {duration: 1m, flows: [{flow: main, stages: [{users: 2}], loops: 3}]}}
"#,
    );
    run(&p);
    assert_eq!((count(&seen, "/fail"), count(&seen, "/after"), count(&seen, "/teardown")), (2, 0, 2));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn end_if_failed_acts_under_on_error_continue_and_is_never_reached_under_stop() {
    // The same steps in two flows (named so the fixture leaves their `onError` alone).
    // `goes-on` continues after the failed request, reaches `endIfFailed: user` and leaves
    // for good after its first iteration. `halts` has the default `onError: stop`: the
    // failure ends the iteration at the request, `endIfFailed` never acts, and the user runs
    // all three iterations.
    let (dir, p, seen) = fixture(
        r#"
flows:
  goes-on:
    onError: continue
    steps:
      - request: {path: /fail-continue}
      - request: {path: /between-continue}
      - endIfFailed: user
      - request: {path: /after-continue}
  halts:
    steps:
      - request: {path: /fail-stop}
      - request: {path: /between-stop}
      - endIfFailed: user
      - request: {path: /after-stop}
tests: {test: {duration: 1m, flows: [{flow: goes-on, loops: 3}, {flow: halts, loops: 3}]}}
"#,
    );
    // `bt check` warns about the one that can never act, and only about that one.
    let unreached: Vec<&str> = p.diagnostics.iter().filter(|d| d.code == "end-if-failed-unreached").map(|d| d.path.as_str()).collect();
    assert_eq!(unreached, ["flows.halts.steps[2].endIfFailed"], "{:?}", p.diagnostics);
    run(&p);
    assert_eq!((count(&seen, "/fail-continue"), count(&seen, "/between-continue"), count(&seen, "/after-continue")), (1, 1, 0));
    assert_eq!((count(&seen, "/fail-stop"), count(&seen, "/between-stop"), count(&seen, "/after-stop")), (3, 0, 0));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn end_if_failed_test_stops_the_test() {
    let (dir, p, seen) = fixture(
        r#"
flows:
  main:
    teardown: [{request: {path: /teardown}}]
    steps:
      - request: {path: /slow}
      - request: {path: /flaky1-t}
      - endIfFailed: test
      - request: {path: /after}
tests: {test: {duration: 1m, flows: [{flow: main, stages: [{users: 2}], loops: 20}]}}
"#,
    );
    run(&p);
    // The first user to fail stops the test; the other finishes the iteration it is in.
    assert!(count(&seen, "/flaky1-t") <= 3, "{}", count(&seen, "/flaky1-t"));
    assert!(count(&seen, "/slow") <= 3, "{}", count(&seen, "/slow"));
    assert_eq!(count(&seen, "/teardown"), 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_retry_that_passed_is_not_a_failure_of_the_iteration() {
    let (dir, p, seen) = fixture(
        r#"
flows:
  main:
    steps:
      - retry:
          times: 1
          steps: [{request: {path: /flaky1-x}}]
      - endIfFailed: iteration
      - request: {path: /after}
      - retry:
          times: 1
          steps: [{request: {path: /fail}}]
      - endIfFailed: iteration
      - request: {path: /never}
tests: {test: {duration: 1m, flows: [{flow: main, loops: 1}]}}
"#,
    );
    run(&p);
    assert_eq!((count(&seen, "/after"), count(&seen, "/fail"), count(&seen, "/never")), (1, 2, 0));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn background_failures_do_not_count_for_end_if_failed() {
    let (dir, p, seen) = fixture(
        r#"
flows:
  main:
    steps:
      - background:
          name: Poll
          onIterationEnd: wait
          steps:
            - retry:
                times: 1
                steps: [{request: {path: /fail-bg}}]
      - request: {path: /slow}
      - endIfFailed: iteration
      - request: {path: /after}
tests: {test: {duration: 1m, flows: [{flow: main, loops: 1}]}}
"#,
    );
    let s = run(&p);
    assert_eq!((count(&seen, "/fail-bg"), count(&seen, "/after")), (2, 1));
    assert_eq!(recorded(&s, "/fail-bg"), (2, 2));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn stop_inside_a_retry_is_not_a_failure_and_loop_control_passes_through() {
    let (dir, p, seen) = fixture(
        r#"
flows:
  main:
    steps:
      - repeat:
          count: 3
          steps:
            - retry:
                times: 2
                steps:
                  - request: {path: /loop}
                  - stop: loop
      - retry:
          times: 2
          steps:
            - request: {path: /flaky1-stop}
            - request: {path: /stop}
            - stop: iteration
      - request: {path: /after}
tests: {test: {duration: 1m, flows: [{flow: main, loops: 1}]}}
"#,
    );
    run(&p);
    assert_eq!(count(&seen, "/loop"), 1, "`stop: loop` broke the repeat around the retry");
    // The first attempt failed, the second reached `stop: iteration`: no third attempt.
    assert_eq!((count(&seen, "/flaky1-stop"), count(&seen, "/stop"), count(&seen, "/after")), (2, 1, 0));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn retries_in_parallel_branches_and_a_failing_branch_ends_the_attempt() {
    let (dir, p, seen) = fixture(
        r#"
flows:
  main:
    steps:
      - parallel:
          steps:
            - retry: {times: 2, steps: [{request: {path: /flaky1-p1}}]}
            - retry: {times: 2, steps: [{request: {path: /flaky2-p2}}]}
            - request: {path: /ok}
      - retry:
          times: 1
          steps:
            - parallel:
                steps:
                  - request: {path: /flaky1-q}
                  - request: {path: /slow-q}
tests: {test: {duration: 1m, flows: [{flow: main, loops: 1}]}}
"#,
    );
    let s = run(&p);
    assert_eq!((count(&seen, "/flaky1-p1"), count(&seen, "/flaky2-p2"), count(&seen, "/ok")), (2, 3, 1));
    // A failed branch fails the attempt; the other branch drains, then the whole parallel runs again.
    assert_eq!((count(&seen, "/flaky1-q"), count(&seen, "/slow-q")), (2, 2));
    assert_eq!(s.errors(), 4);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn check_rejects_wrong_use() {
    let dir = std::env::temp_dir().join(format!("bt-retry-check-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("plan.yaml");
    std::fs::write(
        &path,
        r#"version: 3
name: Wrong
profiles: {local: {http: {baseUrl: 'http://localhost'}}}
shared:
  transactions:
    give-up: {steps: [{endIfFailed: test}]}
flows:
  main:
    steps:
      - retry: {times: 0, steps: [{request: {path: /a}}]}
      - retry: {times: 1, backoff: 0.5, wait: {min: 2s, max: 1s}, steps: [{request: {path: /a}}]}
      - retry: {times: 1, backoff: 2, steps: []}
      - background:
          name: Poll
          steps: [{endIfFailed: iteration}, {call: give-up}]
"#,
    )
    .unwrap();
    let loaded = bt_plan::check(&path);
    let codes: Vec<(&str, String)> = loaded.diagnostics.iter().map(|d| (d.code, d.path.clone())).collect();
    let has = |code: &str, at: &str| codes.iter().any(|(c, p)| *c == code && p.contains(at));
    assert!(has("retry-times", "steps[0]"), "{codes:?}");
    assert!(has("retry-backoff", "steps[1]"), "{codes:?}");
    assert!(has("retry-wait", "steps[1]"), "{codes:?}");
    assert!(has("retry-backoff", "steps[2]"), "{codes:?}");
    assert!(has("empty-steps", "steps[2]"), "{codes:?}");
    assert_eq!(codes.iter().filter(|(c, _)| *c == "end-if-failed-background").count(), 2, "{codes:?}");
    assert!(loaded.has_errors());
    std::fs::remove_dir_all(dir).unwrap();
}

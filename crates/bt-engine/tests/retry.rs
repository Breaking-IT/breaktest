//! `vu.retry` against an in-process HTTP server.
//! `/fail…` answers 500, `/flaky<N>-<key>` answers 500 the first N times that exact path is
//! asked for and 200 after, `/slow…` answers after 50 ms; anything else answers 200 at once.
use bt_engine::metrics::Kind;
use bt_engine::{Options, Summary};
use bytes::Bytes;
use http_body_util::Full;
use hyper::{Response, StatusCode, service::service_fn};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

mod common;

type Seen = Arc<Mutex<Vec<(String, Instant)>>>;

/// Starts the server; returns its base URL and the paths it was asked for.
fn server() -> (String, Seen) {
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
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
                let asked: Arc<Mutex<HashMap<String, usize>>> = Arc::default();
                loop {
                    let (stream, _) = listener.accept().await.unwrap();
                    let (log, asked) = (log.clone(), asked.clone());
                    tokio::spawn(async move {
                        let _ = hyper_util::server::conn::auto::Builder::new(
                            hyper_util::rt::TokioExecutor::new(),
                        )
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
                                        || path
                                            .strip_prefix("/flaky")
                                            .and_then(|rest| {
                                                rest.split('-').next()?.parse::<usize>().ok()
                                            })
                                            .is_some_and(|n| times <= n);
                                    let mut response =
                                        Response::new(Full::new(Bytes::from_static(b"ok")));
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
    (format!("http://{}", rx.recv().unwrap()), seen)
}

/// A plan with flow `main` (the given flow) run by test `test` with `loops` iterations of
/// `users` users; its folder; and what the server saw.
fn fixture_with(flow: Value, loops: u64, users: u64) -> (PathBuf, bt_plan::Loaded, Seen) {
    let (base, seen) = server();
    let dir = common::temp_dir("retry");
    let plan = common::plan(
        &base,
        &[("main", flow)],
        json!({"duration": "1m", "flows": [{"flow": "main", "stages": [{"users": users}], "loops": loops}]}),
    );
    let loaded = common::load(&dir, &plan);
    (dir, loaded, seen)
}

/// One user, going on after a failed request
/// (`onError: continue`).
fn fixture(body: &str, loops: u64) -> (PathBuf, bt_plan::Loaded, Seen) {
    fixture_with(common::flow_on_error("continue", body), loops, 1)
}

fn options(csv: Option<PathBuf>) -> Options {
    Options {
        csv,
        ..common::options("test")
    }
}

fn run(p: &bt_plan::Loaded) -> Summary {
    common::run(p, "test")
}

/// Runs with a CSV file; returns its rows as (name, success, attempt).
fn run_csv(
    dir: &std::path::Path,
    p: &bt_plan::Loaded,
) -> (Summary, String, Vec<(String, bool, String)>) {
    let csv = dir.join("results.csv");
    let s = bt_engine::run(
        Arc::new(bt_engine::compile(p).unwrap()),
        &options(Some(csv.clone())),
    )
    .unwrap();
    let text = std::fs::read_to_string(&csv).unwrap();
    let header = text.lines().next().unwrap().to_owned();
    let rows = text
        .lines()
        .skip(1)
        .map(|line| {
            let fields: Vec<&str> = line.split(',').collect();
            (
                fields[2].to_owned(),
                fields[4] == "true",
                fields.get(12).unwrap_or(&"-").to_string(),
            )
        })
        .collect();
    (s, header, rows)
}

/// Requests for this path, or for paths under it (`/fail` counts `/fail-bg`).
fn count(seen: &Seen, prefix: &str) -> usize {
    seen.lock()
        .unwrap()
        .iter()
        .filter(|(p, _)| p == prefix || p.starts_with(&format!("{prefix}-")))
        .count()
}

fn times(seen: &Seen, prefix: &str) -> Vec<Instant> {
    seen.lock()
        .unwrap()
        .iter()
        .filter(|(p, _)| p.starts_with(prefix))
        .map(|(_, at)| *at)
        .collect()
}

fn stats<'s>(s: &'s Summary, kind: Kind, name: &str) -> Option<&'s bt_engine::metrics::Stats> {
    s.entries.get(&(kind, name.to_owned()))
}

/// Samples and failures recorded for an unnamed GET request to `path`.
fn recorded(s: &Summary, path: &str) -> (u64, u64) {
    stats(s, Kind::Request, path).map_or((0, 0), |stats| (stats.count, stats.errors))
}

#[test]
fn success_on_a_retry_runs_the_steps_again_and_numbers_the_attempts() {
    let (dir, p, seen) = fixture(
        r#"
        await vu.retry({times: 3}, async () => {
            await vu.get('/a');
            await vu.get('/flaky2-x');
            await vu.get('/b');
        });
        await vu.get('/after');
        "#,
        1,
    );
    let (s, header, rows) = run_csv(&dir, &p);
    // Two failed attempts, the third passes; the request after the retry runs once.
    assert_eq!(
        (
            count(&seen, "/a"),
            count(&seen, "/flaky2-x"),
            count(&seen, "/b"),
            count(&seen, "/after")
        ),
        (3, 3, 1, 1)
    );
    assert_eq!(recorded(&s, "/flaky2-x"), (3, 2));
    assert_eq!(recorded(&s, "/a"), (3, 0));
    assert!(header.ends_with(",error,attempt"), "{header}");
    let attempts: Vec<(&str, &str)> = rows
        .iter()
        .map(|(name, _, attempt)| (name.as_str(), attempt.as_str()))
        .collect();
    assert_eq!(
        attempts,
        [
            ("/a", "1"),
            ("/flaky2-x", "1"),
            ("/a", "2"),
            ("/flaky2-x", "2"),
            ("/a", "3"),
            ("/flaky2-x", "3"),
            ("/b", "3"),
            ("/after", "")
        ]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn requests_outside_a_retry_have_an_empty_attempt() {
    // Any flow may call `vu.retry`, so every CSV has the `attempt` column.
    let (dir, p, _) = fixture("await vu.get('/a');", 1);
    let (_, header, rows) = run_csv(&dir, &p);
    assert!(header.ends_with(",error,attempt"), "{header}");
    assert_eq!(rows[0].2, "");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn all_attempts_failing_ends_each_attempt_at_its_first_failure_then_applies_on_error() {
    let flow = |on_error: &str| {
        common::flow_on_error(
            on_error,
            r#"
            await vu.retry({times: 2}, async () => {
                await vu.get('/fail');
                await vu.get('/never');
            });
            await vu.get('/after');
            "#,
        )
    };
    // `continue`: the requests after the retry still run, but not the rest of a failed attempt.
    let (dir, p, seen) = fixture_with(flow("continue"), 2, 1);
    let s = run(&p);
    assert_eq!(
        (
            count(&seen, "/fail"),
            count(&seen, "/never"),
            count(&seen, "/after")
        ),
        (6, 0, 2)
    );
    assert_eq!(recorded(&s, "/fail"), (6, 6));
    std::fs::remove_dir_all(dir).unwrap();
    // The flow's `onError: stop` (the next iteration) applies once all attempts failed.
    let (dir, p, seen) = fixture_with(flow("stop"), 2, 1);
    run(&p);
    assert_eq!((count(&seen, "/fail"), count(&seen, "/after")), (6, 0));
    std::fs::remove_dir_all(dir).unwrap();
    // `stopUser`: the user stops after the first retry gave up.
    let (dir, p, seen) = fixture_with(flow("stopUser"), 2, 1);
    run(&p);
    assert_eq!((count(&seen, "/fail"), count(&seen, "/after")), (3, 0));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn report_last_records_only_the_last_attempt() {
    let (dir, p, seen) = fixture(
        r#"
        await vu.retry({times: 3, report: 'last'}, async () => {
            await vu.get('/a');
            await vu.get('/flaky2-x');
        });
        await vu.retry({times: 1, report: 'last'}, () => vu.get('/fail'));
        "#,
        1,
    );
    let (s, _, rows) = run_csv(&dir, &p);
    assert_eq!(
        (
            count(&seen, "/a"),
            count(&seen, "/flaky2-x"),
            count(&seen, "/fail")
        ),
        (3, 3, 2)
    );
    // Only the passing attempt counts, and of the one that never passed only the final one.
    assert_eq!(recorded(&s, "/a"), (1, 0));
    assert_eq!(recorded(&s, "/flaky2-x"), (1, 0));
    assert_eq!(recorded(&s, "/fail"), (1, 1));
    assert_eq!(s.requests(), 3);
    let attempts: Vec<(&str, bool, &str)> = rows
        .iter()
        .map(|(n, ok, a)| (n.as_str(), *ok, a.as_str()))
        .collect();
    assert_eq!(
        attempts,
        [
            ("/a", true, "3"),
            ("/flaky2-x", true, "3"),
            ("/fail", false, "2")
        ]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn nested_report_last_keeps_inner_attempts_of_the_outer_last_attempt_only() {
    let (dir, p, seen) = fixture(
        r#"
        await vu.retry({times: 1, report: 'last'}, async () => {
            // Under `onError: continue` a retry that gave up returns `{ok: false}`; throwing
            // fails the outer attempt.
            const inner = await vu.retry({times: 1}, () => vu.get('/fail'));
            if (!inner.ok) throw inner.error;
        });
        "#,
        1,
    );
    let (s, _, rows) = run_csv(&dir, &p);
    assert_eq!(count(&seen, "/fail"), 4);
    // The outer retry's first attempt is dropped whole; its last keeps both inner attempts.
    assert_eq!(recorded(&s, "/fail"), (2, 2));
    assert_eq!(
        rows.iter().map(|r| r.2.as_str()).collect::<Vec<_>>(),
        ["1", "2"]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn waits_grow_with_backoff_and_random_waits_stay_in_range() {
    // `vu.retry` waits a fixed `wait` (times `backoff`); a random wait between attempts is a
    // `vu.sleep` at the start of every attempt but the first.
    let (dir, p, seen) = fixture(
        r#"
        await vu.retry({times: 3, wait: '60ms', backoff: 2}, () => vu.get('/fail-backoff'));
        let attempt = 0;
        await vu.retry({times: 2}, async () => {
            if (attempt++ > 0) await vu.sleep({random: {min: '40ms', max: '50ms'}});
            await vu.get('/fail-random');
        });
        "#,
        1,
    );
    run(&p);
    let gaps = |at: Vec<Instant>| at.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>();
    let backoff = gaps(times(&seen, "/fail-backoff"));
    assert_eq!(backoff.len(), 3);
    for (gap, want) in backoff.iter().zip([60, 120, 240]) {
        let want = Duration::from_millis(want);
        assert!(
            *gap >= want && *gap < want + Duration::from_millis(60),
            "{backoff:?}"
        );
    }
    let random = gaps(times(&seen, "/fail-random"));
    assert_eq!(random.len(), 2);
    assert!(
        random
            .iter()
            .all(|g| *g >= Duration::from_millis(40) && *g < Duration::from_millis(90)),
        "{random:?}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_transaction_around_a_retry_takes_the_last_attempt_and_all_the_time() {
    let (dir, p, _) = fixture(
        r#"
        await vu.transaction('Pay', () => vu.retry({times: 2, wait: '80ms'}, () => vu.get('/flaky1-pay')));
        await vu.transaction('Never', () => vu.retry({times: 1}, () => vu.get('/fail')));
        await vu.retry({times: 1}, () => vu.transaction('Inside', () => vu.get('/flaky1-inside')));
        "#,
        1,
    );
    let s = run(&p);
    let pay = stats(&s, Kind::Transaction, "Pay").unwrap();
    assert_eq!((pay.count, pay.errors), (1, 0), "the last attempt passed");
    assert!(
        pay.min_ms() >= 80.0,
        "the wait between attempts is in its time: {} ms",
        pay.min_ms()
    );
    let never = stats(&s, Kind::Transaction, "Never").unwrap();
    assert_eq!((never.count, never.errors), (1, 1));
    // A transaction inside the retry is a result of each attempt.
    let inside = stats(&s, Kind::Transaction, "Inside").unwrap();
    assert_eq!((inside.count, inside.errors), (2, 1));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_retry_that_passed_is_not_a_failure_of_the_iteration() {
    // The flow's `onError: stop` (the default): a retry that passed goes on, one that gave up
    // ends the iteration.
    let (dir, p, seen) = fixture_with(
        common::flow(
            r#"
            await vu.retry({times: 1}, () => vu.get('/flaky1-x'));
            await vu.get('/after');
            await vu.retry({times: 1}, () => vu.get('/fail'));
            await vu.get('/never');
            "#,
        ),
        1,
        1,
    );
    run(&p);
    assert_eq!(
        (
            count(&seen, "/after"),
            count(&seen, "/fail"),
            count(&seen, "/never")
        ),
        (1, 2, 0)
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn background_failures_do_not_end_the_iteration() {
    // A retry that gives up in a background (`onError: continue`, its default) leaves the
    // flow's `onError: stop` alone.
    let (dir, p, seen) = fixture_with(
        common::flow(
            r#"
            await vu.background({key: 'Poll', onIterationEnd: 'wait'}, async bg => {
                await bg.retry({times: 1}, () => bg.get('/fail-bg'));
            });
            await vu.get('/slow');
            await vu.get('/after');
            "#,
        ),
        1,
        1,
    );
    let s = run(&p);
    assert_eq!((count(&seen, "/fail-bg"), count(&seen, "/after")), (2, 1));
    assert_eq!(recorded(&s, "/fail-bg"), (2, 2));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn stop_inside_a_retry_is_not_a_failure() {
    let (dir, p, seen) = fixture(
        r#"
        await vu.retry({times: 2}, async () => {
            await vu.get('/flaky1-stop');
            await vu.get('/stop');
            vu.stop('iteration');
        });
        await vu.get('/after');
        "#,
        1,
    );
    run(&p);
    // The first attempt failed, the second reached `vu.stop('iteration')`: no third attempt.
    assert_eq!(
        (
            count(&seen, "/flaky1-stop"),
            count(&seen, "/stop"),
            count(&seen, "/after")
        ),
        (2, 1, 0)
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn retries_in_parallel_branches_and_a_failing_branch_ends_the_attempt() {
    let (dir, p, seen) = fixture(
        r#"
        await vu.parallel([
            () => vu.retry({times: 2}, () => vu.get('/flaky1-p1')),
            () => vu.retry({times: 2}, () => vu.get('/flaky2-p2')),
            () => vu.get('/ok'),
        ]);
        await vu.retry({times: 1}, () => vu.parallel([() => vu.get('/flaky1-q'), () => vu.get('/slow-q')]));
        "#,
        1,
    );
    let s = run(&p);
    assert_eq!(
        (
            count(&seen, "/flaky1-p1"),
            count(&seen, "/flaky2-p2"),
            count(&seen, "/ok")
        ),
        (2, 3, 1)
    );
    // A failed branch fails the attempt; the other branch drains, then the whole parallel runs again.
    assert_eq!((count(&seen, "/flaky1-q"), count(&seen, "/slow-q")), (2, 2));
    assert_eq!(s.errors(), 4);
    std::fs::remove_dir_all(dir).unwrap();
}

// Static checks of native plan data, as importers produce and check it.
#[test]
fn check_rejects_wrong_use() {
    let dir = common::temp_dir("retry-check");
    let plan = json!({
        "version": 3,
        "name": "Wrong",
        "profiles": {"local": {"http": {"baseUrl": "http://localhost"}}},
        "shared": {"transactions": {"give-up": {"steps": [{"endIfFailed": "test"}]}}},
        "flows": {"main": {"steps": [
            {"retry": {"times": 0, "steps": [{"request": {"path": "/a"}}]}},
            {"retry": {"times": 1, "backoff": 0.5, "wait": {"min": "2s", "max": "1s"}, "steps": [{"request": {"path": "/a"}}]}},
            {"retry": {"times": 1, "backoff": 2, "steps": []}},
            {"background": {"name": "Poll", "steps": [{"endIfFailed": "iteration"}, {"call": "give-up"}]}},
        ]}},
    });
    let loaded = bt_plan::from_json(&dir.join("plan.json"), &plan);
    let codes: Vec<(&str, String)> = loaded
        .diagnostics
        .iter()
        .map(|d| (d.code, d.path.clone()))
        .collect();
    let has = |code: &str, at: &str| codes.iter().any(|(c, p)| *c == code && p.contains(at));
    assert!(has("retry-times", "steps[0]"), "{codes:?}");
    assert!(has("retry-backoff", "steps[1]"), "{codes:?}");
    assert!(has("retry-wait", "steps[1]"), "{codes:?}");
    assert!(has("retry-backoff", "steps[2]"), "{codes:?}");
    assert!(has("empty-steps", "steps[2]"), "{codes:?}");
    assert_eq!(
        codes
            .iter()
            .filter(|(c, _)| *c == "end-if-failed-background")
            .count(),
        2,
        "{codes:?}"
    );
    assert!(loaded.has_errors());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn check_warns_about_an_end_if_failed_that_never_acts() {
    // Of the same steps in two flows, only the one under `onError: stop` (the default) can
    // never reach its `endIfFailed`.
    let dir = common::temp_dir("retry-check");
    let steps = |name: &str| {
        json!([
            {"request": {"path": format!("/fail-{name}")}},
            {"request": {"path": format!("/between-{name}")}},
            {"endIfFailed": "user"},
            {"request": {"path": format!("/after-{name}")}},
        ])
    };
    let plan = json!({
        "version": 3,
        "name": "Unreached",
        "profiles": {"local": {"http": {"baseUrl": "http://localhost"}}},
        "flows": {
            "goes-on": {"onError": "continue", "steps": steps("continue")},
            "halts": {"steps": steps("stop")},
        },
        "tests": {"test": {"duration": "1m", "flows": [{"flow": "goes-on", "loops": 3}, {"flow": "halts", "loops": 3}]}},
    });
    let loaded = bt_plan::from_json(&dir.join("plan.json"), &plan);
    let unreached: Vec<&str> = loaded
        .diagnostics
        .iter()
        .filter(|d| d.code == "end-if-failed-unreached")
        .map(|d| d.path.as_str())
        .collect();
    assert_eq!(
        unreached,
        ["flows.halts.steps[2].endIfFailed"],
        "{:?}",
        loaded.diagnostics
    );
    std::fs::remove_dir_all(dir).unwrap();
}

//! Requests in flight when the test ends (its duration's hard stop) are interrupted: no sample,
//! no failure, counted in `Summary::interrupted`. Requests cancelled for a reason that is a
//! failure (a per-request timeout, an error policy, a background whose owner failed) still fail.
//!
//! The in-process server answers `/slow/<ms>` after that many milliseconds, `/fail…` with 500,
//! anything else at once with 200.
use bt_engine::Summary;
use bt_engine::metrics::Kind;
use bytes::Bytes;
use http_body_util::Full;
use hyper::{Response, StatusCode, service::service_fn};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::time::Duration;

mod common;

const CANCELED: &str = "request canceled when flow scope closed";

fn server() -> String {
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
                    tokio::spawn(async move {
                        let _ = hyper_util::server::conn::auto::Builder::new(
                            hyper_util::rt::TokioExecutor::new(),
                        )
                        .serve_connection(
                            TokioIo::new(stream),
                            service_fn(move |r: hyper::Request<hyper::body::Incoming>| {
                                let path = r.uri().path().to_owned();
                                async move {
                                    if let Some(ms) =
                                        path.strip_prefix("/slow/").and_then(|ms| ms.parse().ok())
                                    {
                                        tokio::time::sleep(Duration::from_millis(ms)).await;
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
    format!("http://{}", rx.recv().unwrap())
}

/// Runs test `test` whose flow `main` is `flow`.
fn run(flow: Value, test: Value) -> Summary {
    let dir = common::temp_dir("interrupted");
    let plan = common::plan(&server(), &[("main", flow)], test);
    let summary = common::run(&common::load(&dir, &plan), "test");
    std::fs::remove_dir_all(dir).unwrap();
    summary
}

/// Samples and failures recorded under `name`.
fn recorded(s: &Summary, kind: Kind, name: &str) -> (u64, u64) {
    s.entries
        .get(&(kind, name.to_owned()))
        .map_or((0, 0), |stats| (stats.count, stats.errors))
}

#[test]
fn a_timed_run_ending_with_slow_requests_in_flight_has_no_failures() {
    // Three users, each in a 2 s request inside a transaction when the 300 ms duration ends.
    let flow = common::flow(
        "await vu.transaction('Visit', async () => { await vu.get('/slow/2000', {name: 'Slow'}); });",
    );
    let s = run(
        flow,
        json!({"duration": "300ms", "flows": [{"flow": "main", "stages": [{"users": 3}]}]}),
    );
    assert_eq!(s.errors(), 0, "{:?}", common::reasons(&s));
    assert_eq!(s.script_errors, 0, "{s}");
    assert_eq!(s.interrupted, 3, "{s}");
    // Neither the request nor its transaction is a sample: both were cut off, not finished.
    assert_eq!(recorded(&s, Kind::Request, "Slow"), (0, 0), "{s}");
    assert_eq!(recorded(&s, Kind::Transaction, "Visit"), (0, 0), "{s}");
    assert!(
        s.elapsed < Duration::from_millis(1500),
        "the hard stop did not wait for the responses: {s}"
    );
    assert!(
        s.to_string()
            .contains("3 requests in flight when the test ended were interrupted"),
        "{s}"
    );
    assert_eq!(s.to_json()["interrupted"], 3);
}

#[test]
fn users_leaving_on_a_ramp_down_finish_their_request_normally() {
    // The stage removes both users at 100 ms, in the middle of a 300 ms request: they finish
    // their iteration, well before the test's duration. Nothing is interrupted.
    let flow = common::flow("await vu.get('/slow/300', {name: 'Slow'});");
    let s = run(
        flow,
        json!({"duration": "10s", "flows": [{"flow": "main", "stages": [{"users": 2, "hold": "100ms"}, {"users": 0}]}]}),
    );
    assert_eq!(recorded(&s, Kind::Request, "Slow"), (2, 0), "{s}");
    assert_eq!(s.interrupted, 0, "{s}");
}

#[test]
fn the_hard_stop_interrupts_parallel_branches_and_background_work() {
    let flow = common::flow(
        r#"
        await vu.background({key: 'Cancelled', onTestEnd: 'cancel'}, async bg => {
            for (;;) await bg.get('/slow/2000', {name: 'Background'});
        });
        await vu.parallel([
            () => vu.get('/slow/2000', {name: 'A'}),
            () => vu.get('/slow/2000', {name: 'B'}),
        ]);
        "#,
    );
    let s = run(
        flow,
        json!({"duration": "300ms", "flows": [{"flow": "main", "loops": 1}]}),
    );
    assert_eq!(s.errors(), 0, "{:?}", common::reasons(&s));
    assert_eq!(s.script_errors, 0, "{s}");
    assert_eq!(
        s.interrupted, 3,
        "both branches and the background's request: {s}"
    );
    assert!(s.elapsed < Duration::from_millis(1500), "{s}");
}

#[test]
fn a_per_request_timeout_is_still_a_failure() {
    let flow = common::flow("await vu.get('/slow/2000', {name: 'Timeout', timeout: '100ms'});");
    let s = run(
        flow,
        json!({"duration": "1m", "flows": [{"flow": "main", "loops": 1}]}),
    );
    assert_eq!(recorded(&s, Kind::Request, "Timeout"), (1, 1), "{s}");
    assert_eq!(s.interrupted, 0, "{s}");
}

#[test]
fn a_failed_branch_under_on_error_stop_is_still_a_failure() {
    // The first branch fails; `onError: stop` closes the iteration while the sibling is in
    // flight. Whether the sibling drains or is cancelled, that is the error's doing, not the
    // test's end: nothing is interrupted, and the failure counts.
    let flow = common::flow_on_error(
        "stop",
        "await vu.parallel([() => vu.get('/fail', {name: 'Fail'}), () => vu.get('/slow/300', {name: 'Sibling'})]);\nawait vu.get('/', {name: 'After'});",
    );
    let s = run(
        flow,
        json!({"duration": "1m", "flows": [{"flow": "main", "loops": 1}]}),
    );
    assert_eq!(recorded(&s, Kind::Request, "Fail"), (1, 1), "{s}");
    assert_eq!(recorded(&s, Kind::Request, "After"), (0, 0), "{s}");
    assert_eq!(s.interrupted, 0, "{s}");
}

#[test]
fn background_cancelled_because_its_owner_failed_is_still_a_failure() {
    // The owner's request fails under `onError: stop`: its iteration ends, and the branch
    // (`onIterationEnd: cancel`) is cancelled with its request in flight. That is a failure.
    let flow = common::flow(
        r#"
        await vu.background({key: 'Poll', onIterationEnd: 'cancel'}, async bg => {
            for (;;) await bg.get('/slow/2000', {name: 'Background'});
        });
        await vu.sleep('50ms');
        await vu.get('/fail', {name: 'Owner'});
        await vu.sleep('5s');
        "#,
    );
    let s = run(
        flow,
        json!({"duration": "1m", "flows": [{"flow": "main", "loops": 1}]}),
    );
    assert_eq!(recorded(&s, Kind::Request, "Owner"), (1, 1), "{s}");
    assert_eq!(recorded(&s, Kind::Request, "Background"), (1, 1), "{s}");
    assert!(
        s.entries[&(Kind::Request, "Background".to_owned())]
            .reasons
            .contains_key(CANCELED),
        "{:?}",
        common::reasons(&s)
    );
    assert_eq!(s.interrupted, 0, "{s}");
    assert!(s.elapsed < Duration::from_secs(3), "{s}");
}

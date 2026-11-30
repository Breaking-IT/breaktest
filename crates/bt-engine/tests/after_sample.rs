//! A request's `after(response, sample)` sets the times and status its sample is recorded with:
//! `sample.setDuration`, `setLatency` and `setStatus`. What is set is what the results, the
//! transaction that sums its samples, the thresholds and the validation event show.
use bt_engine::{Kind, Options, Summary};
use bt_plan::model::MetricsPrecision;
use bt_test_support::{HttpServer, Response};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

mod common;

/// The server reports its own processing time; the script records it as the response time.
const FLOW: &str = r#"
const check = (ok, what) => { if (!ok) throw new Error(what); };
let kept;
await vu.transaction("sum", async () => {
    const r = await vu.get("/report", {name: "timed", after(response, sample) {
        // While after() runs, the response reads as measured.
        check(response.status === 200 && response.duration < 1000, "measured " + response.duration);
        sample.setDuration(Number(response.header("x-processing-ms")));
        sample.setLatency(5000);
        sample.setStatus(299);
        kept = sample;
    }});
    // Once it has returned, as recorded; the latency is capped at the response time.
    check(r.duration === 1234.4 && r.latency === 1234.4 && r.status === 299 && r.ok,
        `recorded ${r.duration} ${r.latency} ${r.status} ${r.ok}`);
    let threw = false;
    try { kept.setDuration(1); } catch (e) { threw = String(e).includes("finalized"); }
    check(threw, "a setter after after() returned");
}, {timing: "sumSamples"});
await vu.get("/report", {name: "both", after(response, sample) { sample.setLatency(12.5); sample.setDuration(50); }});
await vu.get("/report", {name: "invalid", after(response, sample) { sample.setDuration(-1); }});
await vu.get("/report", {name: "status 600", after(response, sample) { sample.setStatus(600); }});
"#;

struct Fixture {
    _server: HttpServer,
    dir: bt_test_support::TestDir,
    loaded: bt_plan::Loaded,
}

fn fixture(name: &str, thresholds: Value) -> Fixture {
    let server = HttpServer::start(|_| Response::ok("done").header("x-processing-ms", "1234.4"));
    let dir = common::temp_dir(name);
    let loaded = common::load(
        &dir,
        &common::plan(
            &server.base_url(),
            &[("main", common::flow_on_error("continue", FLOW))],
            json!({"duration": "30s", "flows": [{"flow": "main", "loops": 1}], "thresholds": thresholds}),
        ),
    );
    Fixture {
        _server: server,
        dir,
        loaded,
    }
}

fn run(f: &Fixture, csv: PathBuf) -> Summary {
    bt_engine::run(
        Arc::new(bt_engine::compile(&f.loaded).unwrap()),
        &common::options("test").sink(Arc::new(bt_writer_csv::Sink::new(csv))),
    )
    .unwrap()
}

/// The CSV row of the request `name`, by column.
fn row(csv: &str, name: &str) -> Vec<String> {
    csv.lines()
        .map(|line| line.split(',').map(str::to_owned).collect::<Vec<_>>())
        .find(|row| row[1] == "request" && row[2] == name)
        .unwrap_or_else(|| panic!("no row {name} in\n{csv}"))
}

#[test]
fn after_sets_the_recorded_response_time_latency_and_status() {
    let mut f = fixture(
        "after-sample",
        json!([
            {"scope": "request", "name": "timed", "metric": "avgMs", "condition": ">=", "limit": 1234},
            {"scope": "request", "name": "timed", "metric": "maxMs", "condition": "<", "limit": 1000},
        ]),
    );
    for (precision, scale, elapsed) in [
        // Whole milliseconds, half a millisecond rounded up, as a measured time is.
        (MetricsPrecision::Milliseconds, 1.0, "1234"),
        (MetricsPrecision::Microseconds, 1000.0, "1234400"),
    ] {
        f.loaded
            .plan
            .as_mut()
            .unwrap()
            .tests
            .get_mut("test")
            .unwrap()
            .metrics_precision = precision;
        let csv = f.dir.join(format!("{precision:?}.csv"));
        let s = run(&f, csv.clone());
        assert_eq!(s.script_errors, 0, "{:#?}", common::reasons(&s));
        let csv = std::fs::read_to_string(csv).unwrap();

        // end, kind, name, transaction, success, code, elapsed, latency, ...
        let timed = row(&csv, "timed");
        assert_eq!(timed[3], "sum");
        assert_eq!(timed[4], "true");
        assert_eq!(timed[5], "299");
        assert_eq!(timed[6], elapsed);
        assert_eq!(timed[7], elapsed, "the latency is capped at the duration");
        let both = row(&csv, "both");
        assert_eq!(both[5], "200");
        assert_eq!(both[6], if scale == 1.0 { "50" } else { "50000" });
        // Stored as a measured latency is: the CSV writes whole milliseconds of it.
        assert_eq!(both[7], if scale == 1.0 { "12" } else { "12500" });

        // The transaction adds up the times recorded, not the times measured.
        let stats = |kind, name: &str| &s.entries[&(kind, name.to_owned())];
        let sum = stats(Kind::Transaction, "sum").mean_ms();
        assert!((1234.0..1234.0 + 1000.0).contains(&sum), "sum {sum}");
        assert_eq!(stats(Kind::Request, "timed").errors, 0);
        assert!((stats(Kind::Request, "timed").mean_ms() - 1234.4).abs() <= 0.5);

        // Invalid values fail the request with an after-script error.
        for (name, reason) in [
            ("invalid", "setDuration takes a number of milliseconds"),
            (
                "status 600",
                "setStatus takes a status code from 100 to 599",
            ),
        ] {
            let entry = stats(Kind::Request, name);
            assert_eq!(entry.errors, 1, "{name}");
            assert!(
                entry
                    .reasons
                    .keys()
                    .any(|r| r.contains("after-script error") && r.contains(reason)),
                "{name}: {:?}",
                entry.reasons
            );
            assert_eq!(row(&csv, name)[5], "200");
        }

        // The thresholds see the time set.
        let results = &s.thresholds.results;
        assert!(results[0].passed, "{:?}", results[0].observed);
        assert!(!results[1].passed);
        assert!(results[1].observed.unwrap() >= 1234.0);
    }
}

/// A validation's `sample` event shows the values set, and keeps the measured ones.
#[test]
fn a_validation_event_shows_the_values_after_set() {
    if std::env::var("BT_AFTER_SAMPLE_CHILD").is_ok() {
        let f = fixture("after-sample-validation", json!([]));
        let target = bt_engine::Target {
            validate: true,
            ..Default::default()
        };
        bt_engine::run(
            Arc::new(bt_engine::compile_for(&f.loaded, &target).unwrap()),
            &Options::new()
                .test("test")
                .workers(1)
                .validate(true)
                .events(true),
        )
        .unwrap();
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "a_validation_event_shows_the_values_after_set",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("BT_AFTER_SAMPLE_CHILD", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let events: Vec<Value> = stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|event| event["type"] == "sample")
        .collect();
    let event = |name: &str| {
        events
            .iter()
            .find(|e| e["name"] == name)
            .unwrap_or_else(|| panic!("no sample {name} in\n{stdout}"))
    };

    let timed = event("timed");
    assert_eq!(timed["ok"], true, "{timed}");
    assert_eq!(timed["status"], 299);
    // A validation measures in microseconds.
    assert_eq!(timed["ms"], 1234.4);
    let stats = &timed["responseStats"];
    assert_eq!(stats["totalMs"], 1234.4, "{stats}");
    assert_eq!(stats["ttfbMs"], 1234.4);
    assert_eq!(stats["receiveMs"], 0.0);
    let measured = &stats["measured"];
    assert_eq!(measured["status"], 200, "{stats}");
    assert!(measured["totalMs"].as_f64().unwrap() < 1000.0);
    assert!(measured["ttfbMs"].is_number());

    let invalid = event("invalid");
    assert_eq!(invalid["ok"], false);
    assert!(
        invalid["error"]
            .as_str()
            .unwrap()
            .contains("setDuration takes a number of milliseconds"),
        "{invalid}"
    );
    assert!(invalid["responseStats"].get("measured").is_none());

    let sum = events
        .iter()
        .find(|e| e["kind"] == "transaction" && e["name"] == "sum")
        .unwrap();
    assert!(sum["ms"].as_f64().unwrap() >= 1234.0, "{sum}");
}

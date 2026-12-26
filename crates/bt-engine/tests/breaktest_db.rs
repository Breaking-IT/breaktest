//! Writes a run to a real BreakTest DB and reads it back.
//!
//! Either set `BREAKTEST_DB_BIN` to the `breaktest-db` executable (the test starts its own
//! store), or set `BREAKTEST_DB_URL` and `BREAKTEST_DB_ADMIN_TOKEN` to use a store that is
//! already running; the test then creates its own uniquely named run in it. Without either the
//! test passes without doing anything, and says so.

mod common;

use bt_engine::Options;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

const ADMIN: &str = "test-admin-token-0123456789abcdef0123456789";

struct Store(Option<Child>);

impl Drop for Store {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn post(url: &str, admin: &str, body: &str) -> serde_json::Value {
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build(),
    );
    let response = agent
        .post(url)
        .header("Authorization", format!("Bearer {admin}"))
        .header("Content-Type", "application/json")
        .send(body)
        .unwrap();
    serde_json::from_str(&response.into_body().read_to_string().unwrap()).unwrap()
}

#[test]
fn a_run_arrives_complete_in_breaktest_db() {
    round_trip(false);
}

#[test]
fn tagged_run_round_trip() {
    if std::env::var_os("BREAKTEST_DB_BIN").is_some() {
        round_trip(true);
    }
}

fn round_trip(tagged: bool) {
    let dir = bt_test_support::TestDir::new("db-test");
    let (store, url, admin) = if let Ok(binary) = std::env::var("BREAKTEST_DB_BIN") {
        let port = bt_test_support::free_port();
        let store = Store(Some(
            Command::new(binary)
                .args(["serve", dir.to_str().unwrap(), &format!("127.0.0.1:{port}")])
                .env("BREAKTEST_DB_ADMIN_TOKEN", ADMIN)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        ));
        for _ in 0..50 {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        (store, format!("http://127.0.0.1:{port}"), ADMIN.to_owned())
    } else if let (Ok(url), Ok(admin)) = (
        std::env::var("BREAKTEST_DB_URL"),
        std::env::var("BREAKTEST_DB_ADMIN_TOKEN"),
    ) {
        (Store(None), url.trim_end_matches('/').to_owned(), admin)
    } else {
        eprintln!(
            "skipped: set BREAKTEST_DB_BIN to the breaktest-db executable, or BREAKTEST_DB_URL and BREAKTEST_DB_ADMIN_TOKEN for a running store, to run this test"
        );
        return;
    };

    let shop = common::shop_server();

    // Two of every five requests fail: one with a wrong status, one on a check.
    let mut main = common::flow_on_error(
        "continue",
        r#"
        if (vu.vars.firstTimestamp === undefined) vu.vars.firstTimestamp = Date.now();
        await vu.transaction('Visit', async () => {
            if (!vu.vars.reportedFailure) {
                vu.sample("Rejected item", 21, false, {status:422, error:"Missing ID",
                    latencyMs:8, connectMs:2, sentBytes:4, receivedBytes:7});
                vu.vars.reportedFailure = "yes";
            }
            vu.sample("Script timing", 12.5, Number(vu.vars.firstTimestamp));
            await vu.get('/api/home', {name: 'Home'});
            await vu.get('/api/categories', {name: 'Categories'});
            await vu.get('/api/products', {name: 'Products'});
        });
        await vu.get('/nope', {name: 'Missing'});
        await vu.get('/api/home', {name: 'Wrong', check: {contains: 'Bank'}});
        "#,
    );
    // The rejection and timestamp below are recorded once per persistent user.
    if tagged {
        main["tags"] = serde_json::json!({"service":"shop"});
        let src = main["script"]["inline"].as_str().unwrap();
        main["script"]["inline"] = src
            .replace("await vu.transaction", "vu.vars.device = vu.vars.device === 'desktop' ? 'mobile' : 'desktop'; await vu.transaction")
            .replace(
                "name: 'Home'",
                "name: 'Home',tags:{page:'home',device:vu.vars.device},metadata:{trace:'123'}",
            )
            .replace(
                "status:422",
                "tags:{page:'reject'},metadata:{trace:'reject'},status:422",
            )
            .into();
    }
    let test = serde_json::json!({"duration": "4s", "flows": [{"flow": "main", "newUserEachIteration": false, "stages": [{"users": 20, "ramp": "1s"}], "pacing": "50ms"}]});
    let loaded = common::load(&dir, &common::plan(&shop, &[("main", main)], test));
    let program = Arc::new(bt_engine::compile(&loaded).unwrap());

    // Unique per execution, so a shared store never sees a clash; two lanes, two sources.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let run_id = format!("bt-it-{nanos:x}-{}", std::process::id());
    let run_id = run_id.as_str();
    let token = format!(
        "source-one-{nanos:032x}{:08x},source-two-{nanos:032x}{:08x}",
        std::process::id(),
        std::process::id()
    );
    let token = token.as_str();
    bt_writer_db::create_run(&url, &admin, run_id, token).unwrap();
    let writer = bt_writer_db::Config {
        local: None,
        url: url.clone(),
        run_id: run_id.into(),
        token: token.into(),
        location: "Test".into(),
        node_name: "node-1".into(),
        error_details: true,
        response_bodies: true,
        queue_bytes: bt_writer_db::DEFAULT_QUEUE_BYTES,
    };
    let summary = bt_engine::run(
        program,
        &Options::new()
            .test("test")
            .workers(3)
            .quiet(true)
            .sink(std::sync::Arc::new(bt_writer_db::Sink::new(writer))),
    )
    .unwrap();

    let totals = summary
        .written
        .clone()
        .expect("writer was on")
        .expect("everything was written");
    assert!(
        summary.entries.is_empty(),
        "database-only runs leave per-series summaries to the store"
    );
    assert!(summary.requests() > 1000, "{summary}");
    // Read it back: every second complete, the source finished, the same counts.
    let snapshot = post(&format!("{url}/runs/{run_id}/snapshot"), &admin, "{}");
    let sources = snapshot["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 2);
    assert!(sources.iter().all(|s| s["finished"] == true), "{sources:?}");
    assert!(
        snapshot["gaps"].as_array().is_none_or(|g| g.is_empty()),
        "{}",
        snapshot["gaps"]
    );
    assert!(
        snapshot["buckets"]
            .as_array()
            .unwrap()
            .iter()
            .all(|b| b["complete"] == true)
    );
    let rows = snapshot["rows"].as_array().unwrap();
    let sum = |kind: u64, field: &str| {
        rows.iter()
            .filter(|r| r["kind"] == kind)
            .map(|r| r[field].as_u64().unwrap_or(0))
            .sum::<u64>()
    };
    assert_eq!(sum(0, "count"), totals.rows, "samples in the store");
    assert_eq!(
        sum(0, "errors"),
        summary.errors(),
        "failed requests in the store"
    );
    // Two of the five pages always fail. The deadline can interrupt a VU partway through its
    // iteration, so the exact counts come from the store's rows rather than a fixed ratio.
    assert!(
        summary.errors() > 0 && summary.errors() < summary.requests(),
        "{summary}"
    );
    let window = format!(r#""start_us":0,"end_us":{},"limit":100000"#, i64::MAX / 2);
    let transactions = post(
        &format!("{url}/runs/{run_id}/query"),
        &admin,
        &format!(r#"{{"table":"transactions",{window}}}"#),
    );
    // One Visit per five-request iteration. The deadline can cut each of the 20 users off in one,
    // with or without its Visit recorded, so allow 20 either way.
    let visits = transactions["rows"].as_array().map_or(0, Vec::len) as u64;
    assert!(
        visits.abs_diff(summary.requests() / 5) <= 20,
        "{visits} visits in the store for {} requests: {}",
        summary.requests(),
        transactions
            .to_string()
            .chars()
            .take(400)
            .collect::<String>()
    );

    let requests = post(
        &format!("{url}/runs/{run_id}/query"),
        &admin,
        &format!(r#"{{"table":"requests_raw",{window}}}"#),
    );
    if tagged {
        let q = |v: serde_json::Value| {
            post(
                &format!("{url}/runs/{run_id}/query"),
                &admin,
                &v.to_string(),
            )
        };
        let report = q(
            serde_json::json!({"table":"requests_by_tag","start_us":0,"end_us":i64::MAX/2,"group_by":["page"],"tag_filters":{"service":"shop","page":"home"}}),
        );
        assert_eq!(report["rows"][0][1], "home", "{report}");
        assert_eq!(
            report["rows"][0][2],
            requests["rows"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r[4] == "Home")
                .count()
        );
        let devices = q(
            serde_json::json!({"table":"requests_by_tag","start_us":0,"end_us":i64::MAX/2,"group_by":["device"],"tag_filters":{"page":"home"}}),
        );
        assert_eq!(devices["rows"][0][1], "desktop");
        assert_eq!(devices["rows"][1][1], "mobile");
        assert_eq!(
            devices["rows"][0][2].as_u64().unwrap() + devices["rows"][1][2].as_u64().unwrap(),
            report["rows"][0][2]
        );
        let tx = q(
            serde_json::json!({"table":"transactions_by_tag","start_us":0,"end_us":i64::MAX/2,"group_by":["service"],"tag_filters":{"service":"shop"}}),
        );
        assert_eq!(tx["rows"][0][2], visits, "{tx}");
        let meta = q(
            serde_json::json!({"table":"request_metadata","start_us":0,"end_us":i64::MAX/2,"limit":1000}),
        );
        let rows = meta["rows"].as_array().unwrap();
        assert!(
            rows.iter()
                .any(|r| r[1] == "Home" && r[4]["trace"] == "123"),
            "{meta}"
        );
        assert!(
            rows.iter()
                .any(|r| r[1] == "Rejected item" && r[4]["trace"] == "reject")
        );
    }
    let rejected_row = requests["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r[4] == "Rejected item")
        .unwrap();
    assert_eq!(rejected_row[3], "Visit");
    assert_eq!(
        &rejected_row.as_array().unwrap()[5..12],
        serde_json::json!([false, 4, 7, "422", 2, 8, 21])
            .as_array()
            .unwrap()
    );
    let custom_rows: Vec<_> = requests["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r[4] == "Script timing")
        .collect();
    assert!(
        custom_rows.len() > 20,
        "each VU reports its original timestamp over multiple iterations"
    );
    let rejected = requests["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r[4] == "Rejected item")
        .count() as u64;
    assert_eq!(rejected, 20);
    let failed_visits = transactions["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| {
            row.as_array()
                .unwrap()
                .contains(&serde_json::Value::Bool(false))
        })
        .count() as u64;
    assert_eq!(failed_visits, rejected);
    assert_eq!(
        totals.rows,
        summary.requests() + custom_rows.len() as u64 + rejected
    );
    let timestamps: std::collections::HashSet<_> =
        custom_rows.iter().map(|row| row[0].to_string()).collect();
    assert!(
        timestamps.len() <= 20,
        "stored completion times must match each VU's first observation"
    );
    assert!(
        custom_rows
            .iter()
            .all(|row| row[3] == "Visit" && row[8] == "CUSTOM" && row[11] == 13)
    );
    // A failed request is stored with what was sent and received.
    let errors = post(
        &format!("{url}/runs/{run_id}/query"),
        &admin,
        &format!(r#"{{"table":"requests_error",{window}}}"#),
    );
    let rows = errors["rows"].as_array().unwrap();
    assert_eq!(rows.len() as u64, summary.errors());
    assert!(
        rows.iter()
            .all(|r| r[5] == "Missing" || r[5] == "Wrong" || r[5] == "Rejected item"),
        "only the broken pages fail"
    );
    let rejected_detail = rows.iter().find(|r| r[5] == "Rejected item").unwrap();
    assert_eq!(rejected_detail[11], "Missing ID");
    let missing = rows.iter().find(|r| r[5] == "Missing").unwrap();
    assert!(
        missing[12]
            .as_str()
            .unwrap()
            .to_ascii_lowercase()
            .contains("host:")
    );
    assert!(
        missing[14].as_str().unwrap().contains("not found"),
        "status-only failure captures its body"
    );
    let wrong = rows.iter().find(|r| r[5] == "Wrong").unwrap();
    assert_eq!(wrong[6], "200");
    assert_eq!(wrong[10], "the body does not contain `Bank`");
    assert!(wrong[9].as_str().unwrap().ends_with("/api/home"));
    assert!(
        wrong[14].as_str().unwrap().contains("Shop"),
        "the response body is stored: {}",
        wrong[14]
    );
    let users = post(
        &format!("{url}/runs/{run_id}/query"),
        &admin,
        &format!(r#"{{"table":"virtual_users",{window}}}"#),
    );
    let user_rows = users["rows"].as_array().unwrap();
    assert!(
        user_rows
            .iter()
            .any(|r| r[2] == "Test" && r[3] == "node-1" && r[4].as_i64().unwrap() > 0)
    );
    assert!(
        user_rows
            .iter()
            .any(|r| r[4] == 0 && r[5] == 20 && r[6] == 20)
    );
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let metrics = post(
            &format!("{url}/runs/{run_id}/query"),
            &admin,
            &format!(r#"{{"table":"runtime_metrics",{window}}}"#),
        );
        let rows = metrics["rows"].as_array().unwrap();
        for metric in ["process_cpu_seconds", "process_peak_rss_bytes"] {
            assert!(
                rows.iter()
                    .any(|r| r[4] == "breaktest" && r[5] == metric && r[6].as_f64().unwrap() > 0.0)
            );
        }
    }
    drop(store);
}

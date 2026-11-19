//! Writes a run to a real BreakTest DB and reads it back.
//!
//! Needs the store's binary: set `BREAKTEST_DB_BIN` to the `breaktest-db` executable. Without
//! it the test passes without doing anything, and says so.

#[path = "../examples/shop_server.rs"]
mod shop_server;
mod common;

use bt_engine::metrics::Kind;
use bt_engine::Options;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

const ADMIN: &str = "test-admin-token-0123456789abcdef0123456789";

struct Store(Child);

impl Drop for Store {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn post(url: &str, body: &str) -> serde_json::Value {
    let agent = ureq::Agent::new_with_config(ureq::Agent::config_builder().http_status_as_error(false).build());
    let response = agent.post(url).header("Authorization", format!("Bearer {ADMIN}")).header("Content-Type", "application/json").send(body).unwrap();
    serde_json::from_str(&response.into_body().read_to_string().unwrap()).unwrap()
}

#[test]
fn a_run_arrives_complete_in_breaktest_db() {
    let Ok(binary) = std::env::var("BREAKTEST_DB_BIN") else {
        eprintln!("skipped: set BREAKTEST_DB_BIN to the breaktest-db executable to run this test");
        return;
    };
    let dir = std::env::temp_dir().join(format!("bt-db-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let port = free_port();
    let store = Store(Command::new(binary).args(["serve", dir.to_str().unwrap(), &format!("127.0.0.1:{port}")]).env("BREAKTEST_DB_ADMIN_TOKEN", ADMIN).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
    let url = format!("http://127.0.0.1:{port}");
    for _ in 0..50 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(listener.local_addr().unwrap()).unwrap();
            shop_server::serve(listener).await;
        });
    });
    let shop = format!("http://{}", rx.recv().unwrap());

    // Two of every five requests fail: one with a wrong status, one on a check.
    let main = common::flow_on_error(
        "continue",
        r#"
        await vu.transaction('Visit', async () => {
            await vu.get('/api/home', {name: 'Home'});
            await vu.get('/api/categories', {name: 'Categories'});
            await vu.get('/api/products', {name: 'Products'});
        });
        await vu.get('/nope', {name: 'Missing'});
        await vu.get('/api/home', {name: 'Wrong', check: {contains: 'Bank'}});
        "#,
    );
    let test = serde_json::json!({"duration": "4s", "flows": [{"flow": "main", "stages": [{"users": 20, "ramp": "1s"}], "pacing": "50ms"}]});
    let loaded = common::load(&dir, &common::plan(&shop, &[("main", main)], test));
    let program = Arc::new(bt_engine::compile(&loaded).unwrap());

    let run_id = "stored-run-1";
    let token = "source-one-0123456789abcdef0123456789,source-two-0123456789abcdef0123456789";
    bt_writer_db::create_run(&url, ADMIN, run_id, token).unwrap();
    let writer = bt_writer_db::Config { url: url.clone(), run_id: run_id.into(), token: token.into(), location: "Test".into(), node_name: "node-1".into(), error_details: true, response_bodies: true, queue_bytes: bt_writer_db::DEFAULT_QUEUE_BYTES };
    let summary = bt_engine::run(program, &Options { test: Some("test".into()), workers: Some(3), insecure: false, validate: false, quiet: true, writer: Some(writer), events: false, csv: None, stop: None }).unwrap();

    let totals = summary.written.clone().expect("writer was on").expect("everything was written");
    assert_eq!(totals.request_rows, summary.requests(), "{summary}");
    assert!(summary.requests() > 1000, "{summary}");
    // The deadline can interrupt a VU partway through its five-request iteration.
    let expected_errors: u64 = ["Missing", "Wrong"].iter()
        .map(|name| summary.entries[&(Kind::Request, (*name).to_owned())].count)
        .sum();
    assert_eq!(summary.errors(), expected_errors, "{summary}");

    // Read it back: every second complete, the source finished, the same counts.
    let snapshot = post(&format!("{url}/runs/{run_id}/snapshot"), "{}");
    let sources = snapshot["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 2);
    assert!(sources.iter().all(|s| s["finished"] == true), "{sources:?}");
    assert!(snapshot["gaps"].as_array().is_none_or(|g| g.is_empty()), "{}", snapshot["gaps"]);
    assert!(snapshot["buckets"].as_array().unwrap().iter().all(|b| b["complete"] == true));
    let rows = snapshot["rows"].as_array().unwrap();
    let sum = |kind: u64, field: &str| rows.iter().filter(|r| r["kind"] == kind).map(|r| r[field].as_u64().unwrap_or(0)).sum::<u64>();
    assert_eq!(sum(0, "count"), summary.requests(), "requests in the store");
    assert_eq!(sum(0, "errors"), summary.errors(), "failed requests in the store");
    let visits = summary.entries.get(&(Kind::Transaction, "Visit".to_owned())).unwrap().count;
    let window = format!(r#""start_us":0,"end_us":{},"limit":100000"#, i64::MAX / 2);
    let transactions = post(&format!("{url}/runs/{run_id}/query"), &format!(r#"{{"table":"transactions",{window}}}"#));
    assert_eq!(transactions["rows"].as_array().map(Vec::len), Some(visits as usize), "transactions in the store: {}", transactions.to_string().chars().take(400).collect::<String>());
    // A failed request is stored with what was sent and received.
    let errors = post(&format!("{url}/runs/{run_id}/query"), &format!(r#"{{"table":"requests_error",{window}}}"#));
    let rows = errors["rows"].as_array().unwrap();
    assert_eq!(rows.len() as u64, summary.errors());
    let missing = rows.iter().find(|r| r[5] == "Missing").unwrap();
    assert!(missing[12].as_str().unwrap().to_ascii_lowercase().contains("host:"));
    assert!(missing[14].as_str().unwrap().contains("not found"), "status-only failure captures its body");
    let wrong = rows.iter().find(|r| r[5] == "Wrong").unwrap();
    assert_eq!(wrong[6], "200");
    assert_eq!(wrong[10], "the body does not contain `Bank`");
    assert!(wrong[9].as_str().unwrap().ends_with("/api/home"));
    assert!(wrong[14].as_str().unwrap().contains("Shop"), "the response body is stored: {}", wrong[14]);
    let users = post(&format!("{url}/runs/{run_id}/query"), &format!(r#"{{"table":"virtual_users",{window}}}"#));
    let user_rows = users["rows"].as_array().unwrap();
    assert!(user_rows.iter().any(|r| r[2] == "Test" && r[3] == "node-1" && r[4].as_i64().unwrap() > 0));
    assert!(user_rows.iter().any(|r| r[4] == 0 && r[5] == 20 && r[6] == 20));
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let metrics = post(&format!("{url}/runs/{run_id}/query"), &format!(r#"{{"table":"runtime_metrics",{window}}}"#));
        let rows = metrics["rows"].as_array().unwrap();
        for metric in ["process_cpu_seconds", "process_peak_rss_bytes"] {
            assert!(rows.iter().any(|r| r[4] == "breaktest-rs" && r[5] == metric && r[6].as_f64().unwrap() > 0.0));
        }
    }
    drop(store);
}

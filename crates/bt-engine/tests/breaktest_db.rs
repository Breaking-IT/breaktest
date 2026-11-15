//! Writes a run to a real BreakTest DB and reads it back.
//!
//! Needs the store's binary: set `BREAKTEST_DB_BIN` to the `breaktest-db` executable. Without
//! it the test passes without doing anything, and says so.

#[path = "../examples/shop_server.rs"]
mod shop_server;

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
    let yaml = format!(
        r#"
version: 3
name: Stored
profiles: {{local: {{http: {{baseUrl: {shop}}}}}}}
flows:
  main:
    onError: continue
    steps:
      - transaction:
          name: Visit
          steps:
            - request: {{name: Home, path: /api/home}}
            - request: {{name: Categories, path: /api/categories}}
            - request: {{name: Products, path: /api/products}}
      - request: {{name: Missing, path: /nope}}
      - request: {{name: Wrong, path: /api/home, assert: [{{contains: Bank}}]}}
tests:
  load:
    duration: 4s
    flows:
      - {{flow: main, stages: [{{users: 20, ramp: 1s}}], pacing: 50ms}}
"#
    );
    let plan = dir.join("plan.yaml");
    std::fs::write(&plan, yaml).unwrap();
    let loaded = bt_plan::check(&plan);
    assert!(!loaded.has_errors());
    let program = Arc::new(bt_engine::compile(&loaded).unwrap());

    let run_id = "stored-run-1";
    let token = "producer-token-0123456789abcdef0123456789";
    bt_writer_db::create_run(&url, ADMIN, run_id, token).unwrap();
    let writer = bt_writer_db::Config { url: url.clone(), run_id: run_id.into(), token: token.into(), location: "Test".into(), node_name: "node-1".into(), response_bodies: true };
    let summary = bt_engine::run(program, &Options { test: Some("load".into()), workers: Some(3), insecure: false, validate: false, quiet: true, writer: Some(writer), events: false, csv: None, stop: None }).unwrap();

    let totals = summary.written.clone().expect("writer was on").expect("everything was written");
    assert_eq!(totals.request_rows, summary.requests(), "{summary}");
    assert!(summary.requests() > 1000, "{summary}");
    assert_eq!(summary.errors() * 5, summary.requests() * 2, "{summary}");

    // Read it back: every second complete, the source finished, the same counts.
    let snapshot = post(&format!("{url}/runs/{run_id}/snapshot"), "{}");
    assert_eq!(snapshot["sources"][0]["finished"], true, "{snapshot}");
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
    let wrong = rows.iter().find(|r| r[5] == "Wrong").unwrap();
    assert_eq!(wrong[6], "200");
    assert_eq!(wrong[10], "the body does not contain `Bank`");
    assert!(wrong[9].as_str().unwrap().ends_with("/api/home"));
    assert!(wrong[14].as_str().unwrap().contains("Shop"), "the response body is stored: {}", wrong[14]);
    drop(store);
}

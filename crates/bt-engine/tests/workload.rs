//! Workload settings run for real against the example shop server: stages, sequences, start
//! delays, rate limits and command-line overrides.

#[path = "../examples/shop_server.rs"]
mod shop_server;

use bt_engine::metrics::Kind;
use bt_engine::program::Overrides;
use bt_engine::{Options, Program, Summary};
use std::sync::Arc;
use std::time::Duration;

fn server() -> String {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(listener.local_addr().unwrap()).unwrap();
            shop_server::serve(listener).await;
        });
    });
    format!("http://{}", rx.recv().unwrap())
}

fn compile(name: &str, yaml: &str) -> Program {
    let dir = std::env::temp_dir().join(format!("bt-workload-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("plan.yaml");
    std::fs::write(&path, yaml.replace("BASE", &server())).unwrap();
    let loaded = bt_plan::check(&path);
    let problems: Vec<String> = loaded.diagnostics.iter().filter(|d| d.severity == bt_plan::Severity::Error).map(|d| d.to_string()).collect();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    bt_engine::compile(&loaded).unwrap_or_else(|errors| panic!("{}", errors.join("\n")))
}

fn options() -> Options {
    Options { scenario: None, profile: None, workers: Some(2), insecure: false, validate: false, quiet: true, writer: None, events: false, csv: None, stop: None }
}

fn run(name: &str, yaml: &str) -> Summary {
    bt_engine::run(Arc::new(compile(name, yaml)), &options()).unwrap()
}

fn requests(summary: &Summary, name: &str) -> u64 {
    let entry = summary.entries.get(&(Kind::Request, name.to_owned()));
    assert_eq!(entry.map_or(0, |e| e.errors), 0, "{summary}");
    entry.map_or(0, |e| e.count)
}

#[test]
fn closed_stages_ramp_hold_and_let_users_finish_their_iteration() {
    // Two users from the start; the stages drop to none at 250 ms, in the middle of the first
    // iteration. Users leaving on a ramp down finish it, so both requests run for both users.
    let summary = run(
        "stages-down",
        r#"
version: 2
name: Stages
defaults: {http: {baseUrl: BASE}}
flows:
  main:
    steps:
      - think: 200ms
      - request: {name: First, path: /api/home}
      - think: 200ms
      - request: {name: Second, path: /api/home}
scenarios:
  load:
    workloads:
      - flow: main
        stages:
          - {rampTo: 2}
          - {hold: 250ms}
          - {rampTo: 0}
"#,
    );
    assert_eq!((requests(&summary, "First"), requests(&summary, "Second")), (2, 2), "{summary}");

    // Ramp 0 → 4 users over 400 ms, hold 600 ms, down to 1 over 200 ms, hold 200 ms; every
    // iteration takes 100 ms. About 0.6 + 2.4 + 0.5 + 0.2 user-seconds: 37 iterations.
    let summary = run(
        "stages-ramp",
        r#"
version: 2
name: Stages
defaults: {http: {baseUrl: BASE}}
flows:
  main:
    steps:
      - request: {name: Ping, path: /api/home}
      - think: 100ms
scenarios:
  load:
    workloads:
      - flow: main
        stages:
          - {rampTo: 4, over: 400ms}
          - {hold: 600ms}
          - {rampTo: 1, over: 200ms}
          - {hold: 200ms}
"#,
    );
    let pings = requests(&summary, "Ping");
    assert!((28..=46).contains(&pings), "pings {pings}\n{summary}");
    assert!(summary.elapsed < Duration::from_millis(1800), "{summary}");
}

#[test]
fn open_stages_follow_the_rate_schedule() {
    // 0 → 40/s over 1 s brings 20 arrivals, then 20/s for 0.5 s another 10.
    let summary = run(
        "open-stages",
        r#"
version: 2
name: Open stages
defaults: {http: {baseUrl: BASE}}
flows:
  arrive: {steps: [{request: {name: Arrive, path: /api/home}}]}
scenarios:
  load:
    workloads:
      - flow: arrive
        stages:
          - {rampRate: 40/s, over: 1s}
          - {rate: 20/s, for: 500ms}
"#,
    );
    let arrivals = requests(&summary, "Arrive");
    assert!((27..=32).contains(&arrivals), "arrivals {arrivals}\n{summary}");
    assert!(summary.elapsed < Duration::from_millis(2500), "{summary}");
}

#[test]
fn sequence_waits_for_the_workload_before_and_start_after_delays() {
    // `first` takes about 600 ms. In sequence, `second` starts after it plus 200 ms and takes
    // 300 ms: at least 1.1 s in all. Together, the run takes about 600 ms.
    let yaml = r#"
version: 2
name: Order
defaults: {http: {baseUrl: BASE}}
flows:
  a: {steps: [{request: {name: A, path: /api/home}}, {think: 300ms}]}
  b: {steps: [{request: {name: B, path: /api/home}}, {think: 300ms}]}
scenarios:
  load:
    order: ORDER
    workloads:
      - {flow: a, users: 2, iterations: 2}
      - {flow: b, users: 1, iterations: 1, startAfter: 200ms}
"#;
    let summary = run("sequence", &yaml.replace("ORDER", "sequence"));
    assert_eq!((requests(&summary, "A"), requests(&summary, "B")), (4, 1));
    assert!(summary.elapsed >= Duration::from_millis(1100), "{:?}", summary.elapsed);
    let summary = run("together", &yaml.replace("ORDER", "together"));
    assert_eq!((requests(&summary, "A"), requests(&summary, "B")), (4, 1));
    assert!(summary.elapsed < Duration::from_millis(1000), "{:?}", summary.elapsed);

    // `duration` counts from the delayed start: 300 ms of requests after waiting 300 ms.
    let summary = run(
        "start-after",
        r#"
version: 2
name: Delay
defaults: {http: {baseUrl: BASE}}
flows:
  a: {steps: [{request: {name: A, path: /api/home}}, {think: 100ms}]}
scenarios:
  load:
    workloads:
      - {flow: a, users: 1, duration: 300ms, startAfter: 300ms}
"#,
    );
    assert!((2..=4).contains(&requests(&summary, "A")), "{summary}");
    assert!(summary.elapsed >= Duration::from_millis(550), "{:?}", summary.elapsed);
}

#[test]
fn max_rate_and_throttle_hold_requests_to_a_rate() {
    // Shared by the workload: 4 busy users, 20 requests a second, for 1 s.
    // Per user: 2 users at 10 a second each. Throttle step: 3 users through 10 a second.
    let summary = run(
        "max-rate",
        r#"
version: 2
name: Limits
defaults: {http: {baseUrl: BASE}}
flows:
  shared: {steps: [{request: {name: Shared, path: /api/home}}]}
  own: {steps: [{request: {name: Own, path: /api/home}}]}
  step: {steps: [{throttle: 10/s}, {request: {name: Step, path: /api/home}}, {request: {name: Free, path: /api/home}}]}
scenarios:
  load:
    workloads:
      - {flow: shared, users: 4, duration: 1s, maxRate: 20/s}
      - {flow: own, users: 2, duration: 1s, maxRate: 10/s, rateScope: user}
      - {flow: step, users: 3, duration: 1s}
"#,
    );
    for (name, low, high) in [("Shared", 17, 22), ("Own", 17, 22), ("Step", 8, 12), ("Free", 8, 12)] {
        let count = requests(&summary, name);
        assert!((low..=high).contains(&count), "{name}: {count}\n{summary}");
    }
}

#[test]
fn overrides_change_users_duration_and_rate() {
    let yaml = r#"
version: 2
name: Overrides
defaults: {http: {baseUrl: BASE}}
flows:
  closed: {steps: [{request: {name: Closed, path: /api/home}}, {think: 100ms}]}
  open: {steps: [{request: {name: Open, path: /api/home}}]}
scenarios:
  load:
    workloads:
      - flow: closed
        stages: [{rampTo: 1}, {hold: 300ms}]
      - {flow: open, rate: 5/s, duration: 300ms}
"#;
    // 3 users for 500 ms at one request per 100 ms; arrivals at 40/s for 500 ms.
    let mut program = compile("overrides", yaml);
    program.apply(&Overrides { users: Some(3), duration: Some(Duration::from_millis(500)), rate: Some(40.0), ..Default::default() }).unwrap();
    let summary = bt_engine::run(Arc::new(program), &options()).unwrap();
    let (closed, open) = (requests(&summary, "Closed"), requests(&summary, "Open"));
    assert!((12..=18).contains(&closed), "closed {closed}\n{summary}");
    assert!((18..=21).contains(&open), "open {open}\n{summary}");

    let mut program = compile("overrides-wrong", yaml);
    let error = program.apply(&Overrides { users: Some(2), workload: Some("open".into()), ..Default::default() }).err().unwrap();
    assert!(error.contains("closed workloads"), "{error}");
    let error = program.apply(&Overrides { rate: Some(2.0), workload: Some("nope".into()), ..Default::default() }).err().unwrap();
    assert!(error.contains("no workload is called `nope`"), "{error}");
}

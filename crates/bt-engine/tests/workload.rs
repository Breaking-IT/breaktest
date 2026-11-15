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
    Options { test: Some("load".into()), workers: Some(2), insecure: false, validate: false, quiet: true, writer: None, events: false, csv: None, stop: None }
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
    // iteration. Users leaving on a ramp down finish it, so both requests run for both users,
    // and the run ends long before the test's duration.
    let summary = run(
        "stages-down",
        r#"
version: 3
name: Stages
profiles: {local: {http: {baseUrl: BASE}}}
flows:
  main:
    steps:
      - think: 200ms
      - request: {name: First, path: /api/home}
      - think: 200ms
      - request: {name: Second, path: /api/home}
tests:
  load:
    duration: 30s
    flows:
      - flow: main
        stages:
          - {users: 2, hold: 250ms}
          - {users: 0}
"#,
    );
    assert_eq!((requests(&summary, "First"), requests(&summary, "Second")), (2, 2), "{summary}");
    assert!(summary.elapsed < Duration::from_secs(5), "{summary}");

    // Ramp 0 to 4 users over 400 ms, hold 600 ms, down to 1 over 200 ms; the last stage holds
    // until the test stops at 1.4 s. Every iteration takes 100 ms. About 0.6 + 2.4 + 0.5 + 0.2
    // user-seconds: 37 iterations.
    let summary = run(
        "stages-ramp",
        r#"
version: 3
name: Stages
profiles: {local: {http: {baseUrl: BASE}}}
flows:
  main:
    steps:
      - request: {name: Ping, path: /api/home}
      - think: 100ms
tests:
  load:
    duration: 1400ms
    flows:
      - flow: main
        stages:
          - {users: 4, ramp: 400ms, hold: 600ms}
          - {users: 1, ramp: 200ms}
"#,
    );
    let pings = requests(&summary, "Ping");
    assert!((28..=46).contains(&pings), "pings {pings}\n{summary}");
    assert!(summary.elapsed < Duration::from_millis(1800), "{summary}");
}

#[test]
fn the_test_duration_is_the_hard_stop_and_user_limits_end_users_earlier() {
    // No limit: one user (the default without stages) iterates until the test stops, in the
    // middle of an iteration.
    let yaml = r#"
version: 3
name: Limits
profiles: {local: {http: {baseUrl: BASE}}}
flows:
  main:
    steps:
      - request: {name: Ping, path: /api/home}
      - think: 100ms
tests:
  load:
    duration: 550ms
    flows:
      - flow: main
        LIMIT
"#;
    let summary = run("no-limit", &yaml.replace("LIMIT", "name: Main"));
    assert!((5..=6).contains(&requests(&summary, "Ping")), "{summary}");
    assert!(summary.elapsed >= Duration::from_millis(540) && summary.elapsed < Duration::from_millis(900), "{:?}", summary.elapsed);
    // `loops`: each of the two users leaves after two iterations, long before the stop.
    let summary = run("loops", &yaml.replace("550ms", "30s").replace("LIMIT", "loops: 2\n        stages: [{users: 2}]"));
    assert_eq!(requests(&summary, "Ping"), 4, "{summary}");
    assert!(summary.elapsed < Duration::from_secs(5), "{:?}", summary.elapsed);
    // Per-user `duration`: no new iteration once the user has run 250 ms; the one it is in
    // finishes. The second user starts 200 ms later and gets its own 250 ms.
    let summary = run("user-duration", &yaml.replace("550ms", "30s").replace("LIMIT", "duration: 250ms\n        stages: [{users: 2, ramp: 400ms}]"));
    assert!((5..=7).contains(&requests(&summary, "Ping")), "{summary}");
    assert!(summary.elapsed >= Duration::from_millis(450) && summary.elapsed < Duration::from_secs(5), "{:?}", summary.elapsed);
    // Pacing: iterations start 300 ms apart, whatever they take.
    for pacing in ["300ms", "{min: 300ms, distribution: fixed}", "{min: 280ms, max: 320ms}", "{min: 280ms, max: 320ms, distribution: gaussian}"] {
        let summary = run("pacing", &yaml.replace("550ms", "1s").replace("LIMIT", &format!("pacing: {pacing}")));
        assert!((3..=4).contains(&requests(&summary, "Ping")), "{pacing}: {summary}");
    }
}

#[test]
fn open_stages_follow_the_rate_schedule() {
    // 0 to 40/s over 1 s brings 20 arrivals, then 20/s until the test stops at 1.5 s: 10 more.
    let summary = run(
        "open-stages",
        r#"
version: 3
name: Open stages
profiles: {local: {http: {baseUrl: BASE}}}
flows:
  arrive: {steps: [{request: {name: Arrive, path: /api/home}}]}
tests:
  load:
    duration: 1500ms
    flows:
      - flow: arrive
        model: open
        stages:
          - {rate: 0, rampTo: 40, ramp: 1s}
          - {rate: 20/s}
"#,
    );
    let arrivals = requests(&summary, "Arrive");
    assert!((27..=32).contains(&arrivals), "arrivals {arrivals}\n{summary}");
    assert!(summary.elapsed < Duration::from_millis(2500), "{summary}");

    // An arrival still busy when the test stops is cut off there.
    let summary = run(
        "open-hard-stop",
        r#"
version: 3
name: Open stop
profiles: {local: {http: {baseUrl: BASE}}}
flows:
  arrive: {steps: [{request: {name: Arrive, path: /api/home}}, {think: 10s}, {request: {name: Never, path: /api/home}}]}
tests:
  load:
    duration: 500ms
    flows:
      - {flow: arrive, model: open, stages: [{rate: 10}]}
"#,
    );
    assert!((4..=6).contains(&requests(&summary, "Arrive")), "{summary}");
    assert_eq!(requests(&summary, "Never"), 0, "{summary}");
    assert!(summary.elapsed < Duration::from_secs(3), "{:?}", summary.elapsed);
}

#[test]
fn sequence_waits_for_the_workload_before_and_start_after_delays() {
    // `first` takes about 600 ms. In sequence, `second` starts after it plus 200 ms and takes
    // 300 ms: at least 1.1 s in all. Together, the run takes about 600 ms.
    let yaml = r#"
version: 3
name: Order
profiles: {local: {http: {baseUrl: BASE}}}
flows:
  a: {steps: [{request: {name: A, path: /api/home}}, {think: 300ms}]}
  b: {steps: [{request: {name: B, path: /api/home}}, {think: 300ms}]}
tests:
  load:
    duration: 30s
    order: ORDER
    flows:
      - {flow: a, stages: [{users: 2}], loops: 2}
      - {flow: b, loops: 1, startAfter: 200ms}
"#;
    let summary = run("sequence", &yaml.replace("ORDER", "sequence"));
    assert_eq!((requests(&summary, "A"), requests(&summary, "B")), (4, 1));
    assert!(summary.elapsed >= Duration::from_millis(1100), "{:?}", summary.elapsed);
    let summary = run("together", &yaml.replace("ORDER", "together"));
    assert_eq!((requests(&summary, "A"), requests(&summary, "B")), (4, 1));
    assert!(summary.elapsed < Duration::from_millis(1000), "{:?}", summary.elapsed);

    // A user's own `duration` counts from its delayed start: 300 ms of requests after
    // waiting 300 ms.
    let summary = run(
        "start-after",
        r#"
version: 3
name: Delay
profiles: {local: {http: {baseUrl: BASE}}}
flows:
  a: {steps: [{request: {name: A, path: /api/home}}, {think: 100ms}]}
tests:
  load:
    duration: 30s
    flows:
      - {flow: a, duration: 300ms, startAfter: 300ms}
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
version: 3
name: Limits
profiles: {local: {http: {baseUrl: BASE}}}
flows:
  shared: {steps: [{request: {name: Shared, path: /api/home}}]}
  own: {steps: [{request: {name: Own, path: /api/home}}]}
  step: {steps: [{throttle: 10/s}, {request: {name: Step, path: /api/home}}, {request: {name: Free, path: /api/home}}]}
tests:
  load:
    duration: 1s
    flows:
      - {flow: shared, stages: [{users: 4}], maxRate: 20/s}
      - {flow: own, stages: [{users: 2}], maxRate: 10/s, rateScope: user}
      - {flow: step, stages: [{users: 3}]}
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
version: 3
name: Overrides
profiles: {local: {http: {baseUrl: BASE}}}
flows:
  closed: {steps: [{request: {name: Closed, path: /api/home}}, {think: 100ms}]}
  open: {steps: [{request: {name: Open, path: /api/home}}]}
tests:
  load:
    duration: 300ms
    flows:
      - flow: closed
      - {flow: open, model: open, stages: [{rate: 5/s}]}
"#;
    // 3 users for 500 ms at one request per 100 ms; arrivals at 40/s for 500 ms.
    let mut program = compile("overrides", yaml);
    program.apply(&Overrides { users: Some(3), duration: Some(Duration::from_millis(500)), rate: Some(40.0), ..Default::default() }).unwrap();
    let summary = bt_engine::run(Arc::new(program), &options()).unwrap();
    let (closed, open) = (requests(&summary, "Closed"), requests(&summary, "Open"));
    assert!((12..=18).contains(&closed), "closed {closed}\n{summary}");
    assert!((18..=21).contains(&open), "open {open}\n{summary}");

    // `--duration` alone: the open flow keeps its rate until the new end.
    let mut program = compile("overrides-duration", yaml);
    program.apply(&Overrides { duration: Some(Duration::from_secs(1)), ..Default::default() }).unwrap();
    let summary = bt_engine::run(Arc::new(program), &options()).unwrap();
    assert!((4..=6).contains(&requests(&summary, "Open")), "{summary}");

    let mut program = compile("overrides-wrong", yaml);
    let error = program.apply(&Overrides { users: Some(2), workload: Some("open".into()), ..Default::default() }).err().unwrap();
    assert!(error.contains("closed flows"), "{error}");
    let error = program.apply(&Overrides { rate: Some(2.0), workload: Some("nope".into()), ..Default::default() }).err().unwrap();
    assert!(error.contains("no flow of a test is called `nope`"), "{error}");
}

#[test]
fn a_run_needs_a_test_and_uses_its_profile() {
    let yaml = r#"
version: 3
name: Profiles
tests:
  load:
    duration: 10s
    profile: other
    flows: [{flow: main, loops: 1}]
  plain:
    duration: 10s
    flows: [{flow: main, loops: 1}, {flow: special, loops: 1}]
profiles:
  local:
    default: true
    http: {baseUrl: BASE}
    headers: {X-Profile: local, X-Kept: kept}
    variables: {where: local, extra: profile}
  other:
    http: {baseUrl: BASE}
    headers: {X-Profile: other}
    variables: {where: other, extra: profile}
shared:
  headers:
    set: {X-Set: from-set, X-Profile: set}
  transactions:
    echo:
      steps:
        - request: {name: 'Shared ${where}', path: /headers, extract: {seen: {jsonpath: "$['x-flow']", default: none}}}
        - request: {name: 'Seen ${seen}', path: /api/home}
flows:
  main:
    steps:
      - request:
          name: 'Main ${where}'
          path: /headers
          assert: [{jsonpath: "$['x-profile']", equals: '${where}'}]
      - call: echo
  special:
    overrides:
      headers: {x-profile: flow, X-Flow: special}
      variables: {extra: flow}
    steps:
      - request:
          name: 'Special ${extra}'
          path: /headers
          assert:
            - {jsonpath: "$['x-profile']", equals: flow}
            - {jsonpath: "$['x-kept']", equals: kept}
      - request:
          name: Set wins
          path: /headers
          useHeaders: [set]
          assert: [{jsonpath: "$['x-profile']", equals: set}, {jsonpath: "$['x-set']", equals: from-set}]
      - request:
          name: Request wins
          path: /headers
          useHeaders: [set]
          headers: {X-Profile: request}
          assert: [{jsonpath: "$['x-profile']", equals: request}]
      - call: echo
"#;
    let dir = std::env::temp_dir().join(format!("bt-workload-{}-profiles", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("plan.yaml");
    std::fs::write(&path, yaml.replace("BASE", &server())).unwrap();
    let loaded = bt_plan::check(&path);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    let compile = |target: bt_engine::Target| Arc::new(bt_engine::compile_for(&loaded, &target).unwrap_or_else(|errors| panic!("{}", errors.join("\n"))));
    let names = |summary: &Summary| {
        let mut names: Vec<String> = summary.entries.keys().filter(|(kind, _)| *kind == Kind::Request).map(|(_, name)| name.clone()).collect();
        names.sort();
        assert_eq!(summary.errors(), 0, "{summary}");
        names
    };

    // No test named: a clear error that lists them.
    let error = bt_engine::run(compile(Default::default()), &Options { test: None, ..options() }).err().unwrap();
    assert!(error.contains("--test") && error.contains("`load`") && error.contains("`plain`"), "{error}");
    // The test's profile applies to its flows.
    let summary = bt_engine::run(compile(bt_engine::Target { test: Some("load"), ..Default::default() }), &options()).unwrap();
    assert_eq!(names(&summary), ["Main other", "Seen none", "Shared other"]);
    // A program compiled without knowing the test would use the wrong profile: refused.
    let error = bt_engine::run(compile(Default::default()), &options()).err().unwrap();
    assert!(error.contains("profile `other`"), "{error}");
    // A test without profile runs with the default one; a flow's overrides go on top, also
    // inside the shared transaction it calls.
    let summary = bt_engine::run(compile(bt_engine::Target { test: Some("plain"), ..Default::default() }), &Options { test: Some("plain".into()), ..options() }).unwrap();
    assert_eq!(names(&summary), ["Main local", "Request wins", "Seen none", "Seen special", "Set wins", "Shared local", "Special flow"]);
    // `--profile` replaces the test's.
    let summary = bt_engine::run(compile(bt_engine::Target { test: Some("load"), profile: Some("local"), ..Default::default() }), &options()).unwrap();
    assert_eq!(names(&summary), ["Main local", "Seen none", "Shared local"]);
}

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
    program.apply("load", &Overrides { users: Some(3), duration: Some(Duration::from_millis(500)), rate: Some(40.0), ..Default::default() }).unwrap();
    let summary = bt_engine::run(Arc::new(program), &options()).unwrap();
    let (closed, open) = (requests(&summary, "Closed"), requests(&summary, "Open"));
    assert!((12..=18).contains(&closed), "closed {closed}\n{summary}");
    assert!((18..=21).contains(&open), "open {open}\n{summary}");

    // `--duration` alone: the open flow keeps its rate until the new end.
    let mut program = compile("overrides-duration", yaml);
    program.apply("load", &Overrides { duration: Some(Duration::from_secs(1)), ..Default::default() }).unwrap();
    let summary = bt_engine::run(Arc::new(program), &options()).unwrap();
    assert!((4..=6).contains(&requests(&summary, "Open")), "{summary}");

    let mut program = compile("overrides-wrong", yaml);
    let error = program.apply("load", &Overrides { users: Some(2), workload: Some("open".into()), ..Default::default() }).err().unwrap();
    assert!(error.contains("closed flows"), "{error}");
    let error = program.apply("load", &Overrides { rate: Some(2.0), workload: Some("nope".into()), ..Default::default() }).err().unwrap();
    assert!(error.contains("test `load` has no flow called `nope`; it has: `closed`, `open`"), "{error}");
}

#[test]
fn overrides_apply_to_the_test_that_runs_only() {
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
      - {flow: open, model: open, stages: [{rate: 5/s}]}
  other:
    duration: 7s
    flows:
      - {flow: closed, name: Elsewhere, stages: [{users: 2}]}
      - {flow: open, name: Arrivals, model: open, stages: [{rate: 5/s}]}
"#;
    let users_of = |program: &Program, test: &str, index: usize| match &program.tests[test].workloads[index].shape {
        bt_engine::program::Shape::Closed { users, .. } => users.len(),
        bt_engine::program::Shape::Open { .. } => 0,
    };
    // An entry of another test is not one `--workload` can name.
    let mut program = compile("overrides-selected", yaml);
    let error = program.apply("load", &Overrides { users: Some(4), workload: Some("Elsewhere".into()), ..Default::default() }).err().unwrap();
    assert!(error.contains("test `load` has no flow called `Elsewhere`; it has: `open`"), "{error}");
    // `--users` needs a closed flow in the test that runs: one in another test does not count.
    let error = program.apply("load", &Overrides { users: Some(4), ..Default::default() }).err().unwrap();
    assert!(error.contains("--users and --ramp-up apply to closed flows, and test `load` has none"), "{error}");
    assert_eq!((users_of(&program, "other", 0), program.tests["other"].duration), (2, Duration::from_secs(7)), "the other test is untouched");
    // Applied to `other`, they change `other` and leave `load` alone.
    program.apply("other", &Overrides { users: Some(4), duration: Some(Duration::from_secs(1)), workload: Some("Elsewhere".into()), ..Default::default() }).unwrap();
    assert_eq!((users_of(&program, "other", 0), program.tests["other"].duration), (4, Duration::from_secs(1)));
    assert_eq!(program.tests["load"].duration, Duration::from_millis(300));
    let error = program.apply("nope", &Overrides { users: Some(4), ..Default::default() }).err().unwrap();
    assert!(error.contains("test `nope` does not exist"), "{error}");
}

#[test]
fn a_sequence_goes_on_after_an_open_entry_whose_stages_end_on_zero() {
    // 20 arrivals a second for 300 ms, then none: the entry is done, and the next one starts
    // long before the test's duration.
    let summary = run(
        "sequence-open",
        r#"
version: 3
name: Order
profiles: {local: {http: {baseUrl: BASE}}}
flows:
  a: {steps: [{request: {name: A, path: /api/home}}]}
  b: {steps: [{request: {name: B, path: /api/home}}]}
tests:
  load:
    duration: 30s
    order: sequence
    flows:
      - {flow: a, model: open, stages: [{rate: 20, ramp: 300ms}, {rate: 0}]}
      - {flow: b, loops: 1}
"#,
    );
    assert!((4..=7).contains(&requests(&summary, "A")), "{summary}");
    assert_eq!(requests(&summary, "B"), 1, "{summary}");
    assert!(summary.elapsed < Duration::from_secs(5), "{:?}", summary.elapsed);
}

#[test]
fn max_users_holds_for_the_workload_whatever_the_number_of_workers() {
    // About 50 arrivals in 250 ms, spread over 8 workers; every user lives for a second, so
    // exactly `maxUsers` of them get in and the rest is dropped and counted.
    for max_users in [5u64, 20] {
        let yaml = r#"
version: 3
name: Max users
profiles: {local: {http: {baseUrl: BASE}}}
flows:
  arrive: {steps: [{think: 1s}, {request: {name: Arrive, path: /api/home}}]}
tests:
  load:
    duration: 30s
    flows:
      - {flow: arrive, model: open, stages: [{rate: 200, ramp: 250ms}, {rate: 0}], maxUsers: MAX}
"#
        .replace("MAX", &max_users.to_string());
        let program = compile(&format!("max-users-{max_users}"), &yaml);
        let summary = bt_engine::run(Arc::new(program), &Options { workers: Some(8), ..options() }).unwrap();
        assert_eq!(requests(&summary, "Arrive"), max_users, "{summary}");
        // About 50 arrivals; the exact number depends on timing, so the bounds are wide.
        assert!((15..=60).contains(&summary.dropped_arrivals), "dropped {}\n{summary}", summary.dropped_arrivals);
    }
}

#[test]
fn pacing_is_not_waited_after_the_last_iteration() {
    // Two iterations start one second apart; after the second the user is done at once.
    let summary = run(
        "pacing-last",
        r#"
version: 3
name: Pacing
profiles: {local: {http: {baseUrl: BASE}}}
flows:
  main: {steps: [{request: {name: Ping, path: /api/home}}]}
tests:
  load:
    duration: 30s
    flows:
      - {flow: main, loops: 2, pacing: 1s}
"#,
    );
    assert_eq!(requests(&summary, "Ping"), 2, "{summary}");
    assert!(summary.elapsed >= Duration::from_millis(1000) && summary.elapsed < Duration::from_millis(1700), "{:?}", summary.elapsed);
}

fn loaded(name: &str, yaml: &str) -> bt_plan::load::Loaded {
    let dir = std::env::temp_dir().join(format!("bt-workload-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("plan.yaml");
    std::fs::write(&path, yaml).unwrap();
    bt_plan::check(&path)
}

#[test]
fn a_flows_own_profile_does_not_inherit_from_the_default_profile() {
    // Validation: `own` runs under `bare`, which sets no timeouts and no version. Those are
    // the built-in ones, not the default profile's.
    let loaded = loaded(
        "own-profile",
        r#"
version: 3
name: Own profile
profiles:
  strict:
    default: true
    http: {baseUrl: http://localhost:1, responseTimeout: 5s, connectTimeout: 2s, version: "2"}
  bare:
    http: {baseUrl: http://localhost:2}
  same:
    http: {baseUrl: http://localhost:3, responseTimeout: 5s, connectTimeout: 2s, version: "2"}
flows:
  plain: {steps: [{request: {path: /}}]}
  own: {profile: bare, steps: [{request: {path: /}}, {request: {path: /set, timeout: 1s, connectTimeout: 3s, version: "1.1"}}]}
  over: {profile: bare, overrides: {http: {responseTimeout: 7s}}, steps: [{request: {path: /}}]}
  same: {profile: same, steps: [{request: {path: /}}]}
tests: {load: {duration: 1m, flows: [{flow: own, loops: 1}]}}
"#,
    );
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    use bt_plan::model::HttpVersion;
    let settings = |program: &Program, flow: &str, index: usize| match &program.flows[flow].steps[index] {
        bt_engine::program::Node::Request(request) => (request.timeout, request.connect_timeout, request.version),
        _ => panic!("not a request"),
    };
    let secs = |n| Some(Duration::from_secs(n));
    let program = bt_engine::compile_for(&loaded, &bt_engine::Target { validate: true, ..Default::default() }).unwrap_or_else(|errors| panic!("{}", errors.join("\n")));
    assert_eq!((program.response_timeout, program.connect_timeout, program.http_version), (Duration::from_secs(5), Duration::from_secs(2), HttpVersion::Http2));
    // The default profile's flow takes the run's values.
    assert_eq!(settings(&program, "plain", 0), (None, None, None));
    assert_eq!(settings(&program, "own", 0), (secs(60), secs(10), Some(HttpVersion::Auto)));
    // What the request sets itself still wins, and a flow override goes on top of `bare`.
    assert_eq!(settings(&program, "own", 1), (secs(1), secs(3), Some(HttpVersion::Http11)));
    assert_eq!(settings(&program, "over", 0), (secs(7), secs(10), Some(HttpVersion::Auto)));
    // Another profile with the same values needs nothing of its own.
    assert_eq!(settings(&program, "same", 0), (None, None, None));
    // A load test decides the profile: every flow runs under the test's (here the default).
    let program = bt_engine::compile_for(&loaded, &bt_engine::Target { test: Some("load"), ..Default::default() }).unwrap_or_else(|errors| panic!("{}", errors.join("\n")));
    assert_eq!(settings(&program, "own", 0), (None, None, None));
}

#[test]
fn several_profiles_without_a_default_do_not_run_without_a_profile() {
    let loaded = loaded(
        "no-default",
        r#"
version: 3
name: No default
profiles:
  local: {http: {baseUrl: http://localhost:1}}
  acceptance: {http: {baseUrl: http://localhost:2}}
flows:
  named: {profile: local, steps: [{request: {path: /}}]}
  plain: {steps: [{request: {path: /}}]}
tests:
  chosen: {duration: 1m, profile: acceptance, flows: [{flow: plain, loops: 1}]}
  open: {duration: 1m, flows: [{flow: plain, loops: 1}]}
"#,
    );
    // `bt check` says so for the test and for the flow.
    let found: Vec<(&str, &str)> = loaded.diagnostics.iter().filter(|d| d.severity == bt_plan::Severity::Error).map(|d| (d.code, d.path.as_str())).collect();
    assert_eq!(found, [("no-default-profile", "flows.plain"), ("no-default-profile", "tests.open")], "{:?}", loaded.diagnostics);
    // And the compiler refuses rather than run with the built-in settings.
    let compile = |target: bt_engine::Target| bt_engine::compile_for(&loaded, &target).map(|_| ()).map_err(|errors| errors.join("\n"));
    let error = compile(bt_engine::Target { validate: true, ..Default::default() }).unwrap_err();
    assert!(error.contains("flow `plain` has no profile") && error.contains("`default: true`"), "{error}");
    let error = compile(bt_engine::Target { test: Some("open"), ..Default::default() }).unwrap_err();
    assert!(error.contains("test `open` has no profile"), "{error}");
    assert!(compile(Default::default()).unwrap_err().contains("the run has no profile"));
    // A profile from the test or from `--profile` is a choice.
    compile(bt_engine::Target { test: Some("chosen"), ..Default::default() }).unwrap();
    compile(bt_engine::Target { test: Some("open"), profile: Some("local"), ..Default::default() }).unwrap();
    compile(bt_engine::Target { profile: Some("local"), validate: true, ..Default::default() }).unwrap();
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
    // Compiled for `load`, the flows hold profile `other`: `plain` runs with the default one.
    let error = bt_engine::run(compile(bt_engine::Target { test: Some("load"), ..Default::default() }), &Options { test: Some("plain".into()), ..options() }).err().unwrap();
    assert!(error.contains("test `plain` runs with profile `local`, and the plan was compiled for profile `other`"), "{error}");
    // A test without profile runs with the default one; a flow's overrides go on top, also
    // inside the shared transaction it calls.
    let summary = bt_engine::run(compile(bt_engine::Target { test: Some("plain"), ..Default::default() }), &Options { test: Some("plain".into()), ..options() }).unwrap();
    assert_eq!(names(&summary), ["Main local", "Request wins", "Seen none", "Seen special", "Set wins", "Shared local", "Special flow"]);
    // `--profile` replaces the test's.
    let summary = bt_engine::run(compile(bt_engine::Target { test: Some("load"), profile: Some("local"), ..Default::default() }), &options()).unwrap();
    assert_eq!(names(&summary), ["Main local", "Seen none", "Shared local"]);
}

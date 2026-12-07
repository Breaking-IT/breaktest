//! Workload settings run for real against the example shop server: stages, sequences, start
//! delays, rate limits and command-line overrides.

mod common;

use bt_engine::Kind;
use bt_engine::Overrides;
use bt_engine::{Options, Program, Summary};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

fn server() -> String {
    common::shop_server()
}

/// A plan with profile `local` against a new shop server, the flows given and the tests given.
fn plan(flows: &[(&str, Value)], tests: Value) -> Value {
    json!({
        "version": 3,
        "name": "Workload",
        "profiles": {"local": {"http": {"baseUrl": server()}}},
        "flows": flows.iter().map(|(id, flow)| (id.to_string(), flow.clone())).collect::<serde_json::Map<_, _>>(),
        "tests": tests,
    })
}

/// A flow that runs `body`, with more settings (`profile`, `overrides`) merged in.
fn flow_with(body: &str, settings: Value) -> Value {
    let mut flow = common::flow(body);
    for (key, value) in settings.as_object().unwrap() {
        flow[key] = value.clone();
    }
    flow
}

fn compile(name: &str, plan: &Value) -> Program {
    let loaded = common::load(&common::temp_dir(&format!("workload-{name}")), plan);
    bt_engine::compile(&loaded).unwrap_or_else(|error| panic!("{error}"))
}

fn options() -> Options {
    Options::new().test("load").workers(2).quiet(true)
}

/// Runs test `load` of a plan whose flows are `flows` and whose test `load` is `test`.
fn run(name: &str, flows: &[(&str, Value)], test: Value) -> Summary {
    bt_engine::run(
        Arc::new(compile(name, &plan(flows, json!({"load": test})))),
        &options(),
    )
    .unwrap()
}

/// The requests called `name` that completed, none of them failed. A request still in flight
/// at the test's hard stop is interrupted: no sample, no failure.
fn requests(summary: &Summary, name: &str) -> u64 {
    let Some(entry) = summary.entries.get(&(Kind::Request, name.to_owned())) else {
        return 0;
    };
    assert_eq!(entry.errors, 0, "{summary}\n{:?}", common::reasons(summary));
    entry.count
}

#[test]
fn closed_stages_ramp_hold_and_let_users_finish_their_iteration() {
    // Two users from the start; the stages drop to none at 250 ms, in the middle of the first
    // iteration. Users leaving on a ramp down finish it, so both requests run for both users,
    // and the run ends long before the test's duration.
    let main = common::flow(
        "await vu.sleep('200ms');\nawait vu.get('/api/home', {name: 'First'});\nawait vu.sleep('200ms');\nawait vu.get('/api/home', {name: 'Second'});",
    );
    let summary = run(
        "stages-down",
        &[("main", main)],
        json!({"duration": "30s", "flows": [{"flow": "main", "stages": [{"users": 2, "hold": "250ms"}, {"users": 0}]}]}),
    );
    assert_eq!(
        (requests(&summary, "First"), requests(&summary, "Second")),
        (2, 2),
        "{summary}"
    );
    assert!(summary.elapsed < Duration::from_secs(5), "{summary}");

    // Ramp 0 to 4 users over 400 ms, hold 600 ms, down to 1 over 200 ms; the last stage holds
    // until the test stops at 1.4 s. Every iteration takes 100 ms. About 0.6 + 2.4 + 0.5 + 0.2
    // user-seconds: 37 iterations.
    let main = common::flow("await vu.get('/api/home', {name: 'Ping'});\nawait vu.sleep('100ms');");
    let summary = run(
        "stages-ramp",
        &[("main", main)],
        json!({"duration": "1400ms", "flows": [{"flow": "main", "stages": [{"users": 4, "ramp": "400ms", "hold": "600ms"}, {"users": 1, "ramp": "200ms"}]}]}),
    );
    let pings = requests(&summary, "Ping");
    assert!((28..=46).contains(&pings), "pings {pings}\n{summary}");
    assert!(summary.elapsed < Duration::from_millis(1800), "{summary}");
}

#[test]
fn the_test_duration_is_the_hard_stop_and_user_limits_end_users_earlier() {
    let main =
        || common::flow("await vu.get('/api/home', {name: 'Ping'});\nawait vu.sleep('100ms');");
    let entry = |limit: Value| {
        let mut entry = json!({"flow": "main"});
        for (key, value) in limit.as_object().unwrap() {
            entry[key] = value.clone();
        }
        entry
    };
    // No limit: one user (the default without stages) iterates until the test stops, in the
    // middle of an iteration.
    let summary = run(
        "no-limit",
        &[("main", main())],
        json!({"duration": "550ms", "flows": [entry(json!({"name": "Main"}))]}),
    );
    assert!((5..=6).contains(&requests(&summary, "Ping")), "{summary}");
    assert!(
        summary.elapsed >= Duration::from_millis(540)
            && summary.elapsed < Duration::from_millis(900),
        "{:?}",
        summary.elapsed
    );
    // `loops`: each of the two users leaves after two iterations, long before the stop.
    let summary = run(
        "loops",
        &[("main", main())],
        json!({"duration": "30s", "flows": [entry(json!({"loops": 2, "stages": [{"users": 2}]}))]}),
    );
    assert_eq!(requests(&summary, "Ping"), 4, "{summary}");
    assert!(
        summary.elapsed < Duration::from_secs(5),
        "{:?}",
        summary.elapsed
    );
    // Per-user `duration`: no new iteration once the user has run 250 ms; the one it is in
    // finishes. The second user starts 200 ms later and gets its own 250 ms.
    let summary = run(
        "user-duration",
        &[("main", main())],
        json!({"duration": "30s", "flows": [entry(json!({"duration": "250ms", "stages": [{"users": 2, "ramp": "400ms"}]}))]}),
    );
    assert!((5..=7).contains(&requests(&summary, "Ping")), "{summary}");
    assert!(
        summary.elapsed >= Duration::from_millis(450) && summary.elapsed < Duration::from_secs(5),
        "{:?}",
        summary.elapsed
    );
    // Pacing: iterations start 300 ms apart, whatever they take.
    for pacing in [
        json!("300ms"),
        json!({"min": "300ms", "distribution": "fixed"}),
        json!({"min": "280ms", "max": "320ms"}),
        json!({"min": "280ms", "max": "320ms", "distribution": "gaussian"}),
    ] {
        let summary = run(
            "pacing",
            &[("main", main())],
            json!({"duration": "1s", "flows": [entry(json!({"pacing": pacing}))]}),
        );
        assert!(
            (3..=4).contains(&requests(&summary, "Ping")),
            "{pacing}: {summary}"
        );
    }
}

#[test]
fn open_stages_follow_the_rate_schedule() {
    // 0 to 40/s over 1 s brings 20 arrivals, then 20/s until the test stops at 1.5 s: 10 more.
    let arrive = common::flow("await vu.get('/api/home', {name: 'Arrive'});");
    let summary = run(
        "open-stages",
        &[("arrive", arrive)],
        json!({"duration": "1500ms", "flows": [{"flow": "arrive", "model": "open", "stages": [{"rate": 0, "rampTo": 40, "ramp": "1s"}, {"rate": "20/s"}]}]}),
    );
    let arrivals = requests(&summary, "Arrive");
    assert!(
        (27..=32).contains(&arrivals),
        "arrivals {arrivals}\n{summary}"
    );
    assert!(summary.elapsed < Duration::from_millis(2500), "{summary}");

    // An arrival still busy when the test stops is cut off there.
    let arrive = common::flow(
        "await vu.get('/api/home', {name: 'Arrive'});\nawait vu.sleep('10s');\nawait vu.get('/api/home', {name: 'Never'});",
    );
    let summary = run(
        "open-hard-stop",
        &[("arrive", arrive)],
        json!({"duration": "500ms", "flows": [{"flow": "arrive", "model": "open", "stages": [{"rate": 10}]}]}),
    );
    assert!((4..=6).contains(&requests(&summary, "Arrive")), "{summary}");
    assert_eq!(requests(&summary, "Never"), 0, "{summary}");
    assert!(
        summary.elapsed < Duration::from_secs(3),
        "{:?}",
        summary.elapsed
    );
}

#[test]
fn sequence_waits_for_the_workload_before_and_initial_stage_delays() {
    // `first` takes about 600 ms. In sequence, `second` starts after it plus 200 ms and takes
    // 300 ms: at least 1.1 s in all. Together, the run takes about 600 ms.
    let flows = || {
        [
            (
                "a",
                common::flow("await vu.get('/api/home', {name: 'A'});\nawait vu.sleep('300ms');"),
            ),
            (
                "b",
                common::flow("await vu.get('/api/home', {name: 'B'});\nawait vu.sleep('300ms');"),
            ),
        ]
    };
    let test = |order: &str| json!({"duration": "30s", "order": order, "flows": [{"flow": "a", "stages": [{"users": 2}], "loops": 2}, {"flow": "b", "loops": 1, "stages": [{"users":0,"hold":"200ms"},{"users":1}]}]});
    let summary = run("sequence", &flows(), test("sequence"));
    assert_eq!((requests(&summary, "A"), requests(&summary, "B")), (4, 1));
    assert!(
        summary.elapsed >= Duration::from_millis(1100),
        "{:?}",
        summary.elapsed
    );
    let summary = run("together", &flows(), test("together"));
    assert_eq!((requests(&summary, "A"), requests(&summary, "B")), (4, 1));
    assert!(
        summary.elapsed < Duration::from_millis(1000),
        "{:?}",
        summary.elapsed
    );

    // A user's own `duration` counts from its delayed start: 300 ms of requests after
    // waiting 300 ms.
    let a = common::flow("await vu.get('/api/home', {name: 'A'});\nawait vu.sleep('100ms');");
    let summary = run(
        "start-after",
        &[("a", a)],
        json!({"duration": "30s", "flows": [{"flow": "a", "duration": "300ms", "stages": [{"users":0,"hold":"300ms"},{"users":1}]}]}),
    );
    assert!((2..=4).contains(&requests(&summary, "A")), "{summary}");
    assert!(
        summary.elapsed >= Duration::from_millis(550),
        "{:?}",
        summary.elapsed
    );
}

fn closed_and_open() -> [(&'static str, Value); 2] {
    [
        (
            "closed",
            common::flow("await vu.get('/api/home', {name: 'Closed'});\nawait vu.sleep('100ms');"),
        ),
        (
            "open",
            common::flow("await vu.get('/api/home', {name: 'Open'});"),
        ),
    ]
}

#[test]
fn overrides_change_users_duration_and_rate() {
    let plan = plan(
        &closed_and_open(),
        json!({"load": {"duration": "300ms", "flows": [{"flow": "closed"}, {"flow": "open", "model": "open", "stages": [{"rate": "5/s"}]}]}}),
    );
    // 3 users for 500 ms at one request per 100 ms; arrivals at 40/s for 500 ms.
    let mut program = compile("overrides", &plan);
    program
        .apply(
            "load",
            &Overrides {
                users: Some(3),
                duration: Some(Duration::from_millis(500)),
                rate: Some(40.0),
                ..Default::default()
            },
        )
        .unwrap();
    let summary = bt_engine::run(Arc::new(program), &options()).unwrap();
    let (closed, open) = (requests(&summary, "Closed"), requests(&summary, "Open"));
    assert!((12..=18).contains(&closed), "closed {closed}\n{summary}");
    assert!((18..=21).contains(&open), "open {open}\n{summary}");

    // `--duration` alone: the open flow keeps its rate until the new end.
    let mut program = compile("overrides-duration", &plan);
    program
        .apply(
            "load",
            &Overrides {
                duration: Some(Duration::from_secs(1)),
                ..Default::default()
            },
        )
        .unwrap();
    let summary = bt_engine::run(Arc::new(program), &options()).unwrap();
    assert!((4..=6).contains(&requests(&summary, "Open")), "{summary}");

    let mut program = compile("overrides-wrong", &plan);
    let error = program
        .apply(
            "load",
            &Overrides {
                users: Some(2),
                workload: Some("open".into()),
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("closed flows"), "{error}");
    let error = program
        .apply(
            "load",
            &Overrides {
                rate: Some(2.0),
                workload: Some("nope".into()),
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("test `load` has no flow called `nope`; it has: `closed`, `open`"),
        "{error}"
    );
}

#[test]
fn overrides_apply_to_the_test_that_runs_only() {
    let plan = plan(
        &closed_and_open(),
        json!({
            "load": {"duration": "300ms", "flows": [{"flow": "open", "model": "open", "stages": [{"rate": "5/s"}]}]},
            "other": {"duration": "7s", "flows": [
                {"flow": "closed", "name": "Elsewhere", "stages": [{"users": 2}]},
                {"flow": "open", "name": "Arrivals", "model": "open", "stages": [{"rate": "5/s"}]},
            ]},
        }),
    );
    let users_of = |program: &Program, test: &str, index: usize| match &program.tests[test]
        .workloads[index]
        .shape
    {
        bt_engine::Shape::Closed { users, .. } => users.len(),
        bt_engine::Shape::Open { .. } => 0,
    };
    // An entry of another test is not one `--workload` can name.
    let mut program = compile("overrides-selected", &plan);
    let error = program
        .apply(
            "load",
            &Overrides {
                users: Some(4),
                workload: Some("Elsewhere".into()),
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("test `load` has no flow called `Elsewhere`; it has: `open`"),
        "{error}"
    );
    // `--users` needs a closed flow in the test that runs: one in another test does not count.
    let error = program
        .apply(
            "load",
            &Overrides {
                users: Some(4),
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("--users and --ramp-up apply to closed flows, and test `load` has none"),
        "{error}"
    );
    assert_eq!(
        (
            users_of(&program, "other", 0),
            program.tests["other"].duration
        ),
        (2, Duration::from_secs(7)),
        "the other test is untouched"
    );
    // Applied to `other`, they change `other` and leave `load` alone.
    program
        .apply(
            "other",
            &Overrides {
                users: Some(4),
                duration: Some(Duration::from_secs(1)),
                workload: Some("Elsewhere".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        (
            users_of(&program, "other", 0),
            program.tests["other"].duration
        ),
        (4, Duration::from_secs(1))
    );
    assert_eq!(program.tests["load"].duration, Duration::from_millis(300));
    let error = program
        .apply(
            "nope",
            &Overrides {
                users: Some(4),
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("test `nope` does not exist"), "{error}");
}

#[test]
fn a_sequence_goes_on_after_an_open_entry_whose_stages_end_on_zero() {
    // 20 arrivals a second for 300 ms, then none: the entry is done, and the next one starts
    // long before the test's duration.
    let summary = run(
        "sequence-open",
        &[
            ("a", common::flow("await vu.get('/api/home', {name: 'A'});")),
            ("b", common::flow("await vu.get('/api/home', {name: 'B'});")),
        ],
        json!({"duration": "30s", "order": "sequence", "flows": [
            {"flow": "a", "model": "open", "stages": [{"rate": 20, "ramp": "300ms"}, {"rate": 0}]},
            {"flow": "b", "loops": 1},
        ]}),
    );
    assert!((4..=7).contains(&requests(&summary, "A")), "{summary}");
    assert_eq!(requests(&summary, "B"), 1, "{summary}");
    assert!(
        summary.elapsed < Duration::from_secs(5),
        "{:?}",
        summary.elapsed
    );
}

#[test]
fn max_users_holds_for_the_workload_whatever_the_number_of_workers() {
    // About 50 arrivals in 250 ms, spread over 8 workers; every user lives for a second, so
    // exactly `maxUsers` of them get in and the rest is dropped and counted.
    for max_users in [5u64, 20] {
        let arrive =
            common::flow("await vu.sleep('1s');\nawait vu.get('/api/home', {name: 'Arrive'});");
        let plan = plan(
            &[("arrive", arrive)],
            json!({"load": {"duration": "30s", "flows": [{"flow": "arrive", "model": "open", "stages": [{"rate": 200, "ramp": "250ms"}, {"rate": 0}], "maxUsers": max_users}]}}),
        );
        let program = compile(&format!("max-users-{max_users}"), &plan);
        let summary = bt_engine::run(Arc::new(program), &options().workers(8)).unwrap();
        assert_eq!(requests(&summary, "Arrive"), max_users, "{summary}");
        // About 50 arrivals; the exact number depends on timing, so the bounds are wide.
        assert!(
            (15..=60).contains(&summary.dropped_arrivals),
            "dropped {}\n{summary}",
            summary.dropped_arrivals
        );
    }
}

#[test]
fn open_arrivals_share_test_capacity_with_closed_users() {
    let slow =
        common::flow("await vu.sleep('600ms'); await vu.get('/api/home', {name: 'Closed'});");
    let arrive =
        common::flow("await vu.sleep('500ms'); await vu.get('/api/home', {name: 'Open'});");
    let summary = run(
        "mixed-capacity",
        &[("slow", slow), ("arrive", arrive)],
        json!({
            "duration": "5s", "maxUsers": 2, "flows": [
                {"flow": "slow", "loops": 1},
                {"flow": "arrive", "model": "open", "stages": [
                    {"rate": 0, "hold": "100ms"}, {"rate": 100, "hold": "250ms"}, {"rate": 0}
                ]}
            ]
        }),
    );
    assert_eq!(summary.max_users, 2);
    assert_eq!(requests(&summary, "Closed"), 1);
    assert_eq!(requests(&summary, "Open"), 1);
    assert!(summary.dropped_arrivals > 0);
}

#[test]
fn closed_users_wait_for_test_and_flow_capacity_across_workers() {
    let flow = common::flow("await vu.sleep('50ms'); await vu.get('/api/home', {name: 'Visit'});");
    for (test_max, flow_max, expected_peak) in [(3, 2, 3), (8, 1, 2)] {
        let entry = |flow| json!({"flow": flow, "loops": 1, "stages": [{"users": 4}], "maxUsers": flow_max});
        let plan = plan(
            &[("a", flow.clone()), ("b", flow.clone())],
            json!({"load": {"duration": "20s", "maxUsers": test_max, "flows": [entry("a"), entry("b")]}}),
        );
        let program = compile("closed-capacity", &plan);
        let summary = bt_engine::run(Arc::new(program), &options().workers(4)).unwrap();
        assert_eq!(requests(&summary, "Visit"), 8);
        assert_eq!(summary.max_users, expected_peak);
        assert_eq!(summary.dropped_arrivals, 0);
    }
}

#[test]
fn pacing_is_not_waited_after_the_last_iteration() {
    // Two iterations start one second apart; after the second the user is done at once.
    let summary = run(
        "pacing-last",
        &[(
            "main",
            common::flow("await vu.get('/api/home', {name: 'Ping'});"),
        )],
        json!({"duration": "30s", "flows": [{"flow": "main", "loops": 2, "pacing": "1s"}]}),
    );
    assert_eq!(requests(&summary, "Ping"), 2, "{summary}");
    assert!(
        summary.elapsed >= Duration::from_millis(1000)
            && summary.elapsed < Duration::from_millis(1700),
        "{:?}",
        summary.elapsed
    );
}

#[test]
fn script_stop_wakes_other_workers_during_pacing() {
    let summary = run(
        "stop-during-pacing",
        &[(
            "main",
            common::flow(
                "await vu.get('/api/home', {name:'Ping'}); if (vu.id === 1) { await vu.sleep('500ms'); vu.stop('test'); }",
            ),
        )],
        json!({"duration":"30s", "flows":[{"flow":"main", "stages":[{"users":8}], "pacing":"20s"}]}),
    );
    assert_eq!(requests(&summary, "Ping"), 8);
    assert!(summary.elapsed < Duration::from_secs(5), "{summary}");
}

/// The user counts a run reports to its results database, about once a second.
#[derive(Clone, Default)]
struct UserCounts(Arc<std::sync::Mutex<Vec<bt_sink::Users>>>);

impl bt_sink::Sink for UserCounts {
    fn role(&self) -> bt_sink::Role {
        bt_sink::Role::Database { local: true }
    }
    fn start(&self, _: &bt_sink::RunInfo) -> Result<Box<dyn bt_sink::RunSink>, String> {
        Ok(Box::new(self.clone()))
    }
}

impl bt_sink::RunSink for UserCounts {
    fn worker(&self, _: usize) -> Box<dyn bt_sink::WorkerSink> {
        Box::new(self.clone())
    }
    fn users(&self, users: bt_sink::Users) {
        self.0.lock().unwrap().push(users);
    }
    fn finish(self: Box<Self>) -> Result<bt_sink::Written, String> {
        Ok(Default::default())
    }
}

impl bt_sink::WorkerSink for UserCounts {
    fn hand_over(&mut self, _: &bt_sink::Batch, _: bt_sink::Handover) {}
}

/// Runs `flow` with three closed users from the start, a new user each iteration and 400 ms
/// pacing, for 3.2 s. The active-user counts reported while the load ran, and the summary.
fn paced_new_users(name: &str, flow: Value) -> (Vec<i32>, Summary, bt_sink::Users) {
    paced_new_users_with(name, flow, &[])
}

/// As [`paced_new_users`], with `files` (name, contents) next to the plan.
fn paced_new_users_with(
    name: &str,
    flow: Value,
    files: &[(&str, &str)],
) -> (Vec<i32>, Summary, bt_sink::Users) {
    let counts = UserCounts::default();
    let dir = common::temp_dir(&format!("workload-{name}"));
    for (file, contents) in files {
        std::fs::write(dir.join(file), contents).unwrap();
    }
    let loaded = common::load(
        &dir,
        &plan(
            &[("main", flow)],
            json!({"load": {"duration": "3200ms", "flows": [{"flow": "main", "stages": [{"users": 3}], "pacing": "400ms", "newUserEachIteration": true}]}}),
        ),
    );
    let program = bt_engine::compile(&loaded).unwrap_or_else(|error| panic!("{error}"));
    let began = std::time::SystemTime::now();
    let summary =
        bt_engine::run(Arc::new(program), &options().sink(Arc::new(counts.clone()))).unwrap();
    let rows = counts.0.lock().unwrap();
    // Well inside the run: after the users started, before the test's hard stop.
    let during = rows
        .iter()
        .filter(|u| {
            u.at.duration_since(began)
                .is_ok_and(|d| d >= Duration::from_millis(600) && d <= Duration::from_millis(2800))
        })
        .map(|u| u.active)
        .collect();
    (during, summary, *rows.last().unwrap())
}

#[test]
fn new_users_each_iteration_keep_their_slot_active_through_pacing() {
    // Each iteration takes a few milliseconds of its 400 ms: the slot waits most of the time,
    // and is still one active user while it does.
    let (during, summary, last) = paced_new_users(
        "paced-new-users",
        common::flow("await vu.get('/api/home', {name: 'Ping'});"),
    );
    assert!(!during.is_empty(), "{summary}");
    assert!(during.iter().all(|&n| n == 3), "{during:?}");
    assert_eq!(summary.max_users, 3);
    let pings = requests(&summary, "Ping");
    assert!((21..=27).contains(&pings), "pings {pings}\n{summary}");
    // Every user is counted, started and finished; none is active after the run.
    assert_eq!(last.active, 0, "{last:?}");
    assert_eq!(last.started as u64, pings, "{last:?}");
    assert_eq!(last.finished, last.started, "{last:?}");
}

#[test]
fn failed_iterations_under_the_default_policy_keep_every_slot() {
    // A failed request or an error the flow throws (as a failed browser step does) ends the
    // iteration under `onError: "stop"`; the slot goes on with a new user at its next pacing
    // time.
    let failed_request = common::flow(
        "await vu.get('/missing', {name: 'Ping'});\nawait vu.get('/api/home', {name: 'Never'});",
    );
    let thrown = common::flow(
        "await vu.get('/api/home', {name: 'Ping'});\nthrow new Error('boom');\nawait vu.get('/api/home', {name: 'Never'});",
    );
    for (name, flow, failed) in [
        ("fail-request", failed_request, true),
        ("fail-throw", thrown, false),
    ] {
        let (during, summary, last) = paced_new_users(name, flow);
        assert!(!during.is_empty(), "{name}: {summary}");
        assert!(during.iter().all(|&n| n == 3), "{name}: {during:?}");
        assert_eq!(summary.max_users, 3, "{name}");
        let ping = &summary.entries[&(Kind::Request, "Ping".to_owned())];
        assert_eq!(ping.errors, if failed { ping.count } else { 0 }, "{name}");
        assert!((21..=27).contains(&ping.count), "{name}: {summary}");
        assert_eq!(last.started as u64, ping.count, "{name}: {last:?}");
        assert!(
            !summary
                .entries
                .contains_key(&(Kind::Request, "Never".to_owned())),
            "{name}: {summary}"
        );
    }
}

#[test]
fn a_stopped_user_ends_only_itself_with_a_new_user_each_iteration() {
    // A failed setup, `onError: "stopUser"` and `vu.stop("user")` stop that user; as every
    // iteration has a new user anyway, the slot starts the next one at its pacing time.
    let setup = common::module(
        r#"async function main(vu) { await vu.get('/api/home', {name: 'Never'}); }
main.__options = { setup: async (vu) => { await vu.get('/missing', {name: 'Ping'}); } };"#,
    );
    let on_error = common::flow_on_error(
        "stopUser",
        "await vu.get('/missing', {name: 'Ping'});\nawait vu.get('/api/home', {name: 'Never'});",
    );
    let stop = common::flow(
        "await vu.get('/api/home', {name: 'Ping'});\nvu.stop('user');\nawait vu.get('/api/home', {name: 'Never'});",
    );
    for (name, flow) in [
        ("stop-setup", setup),
        ("stop-on-error", on_error),
        ("stop-user", stop),
    ] {
        let (during, summary, last) = paced_new_users(name, flow);
        assert!(!during.is_empty(), "{name}: {summary}");
        assert!(during.iter().all(|&n| n == 3), "{name}: {during:?}");
        let pings = summary.entries[&(Kind::Request, "Ping".to_owned())].count;
        assert!((21..=27).contains(&pings), "{name}: {summary}");
        assert_eq!(last.started as u64, pings, "{name}: {last:?}");
        assert_eq!((last.active, last.finished), (0, last.started), "{name}");
        assert!(
            !summary
                .entries
                .contains_key(&(Kind::Request, "Never".to_owned())),
            "{name}: {summary}"
        );
    }
}

#[test]
fn a_data_file_that_ran_out_ends_the_slot_of_a_new_user_each_iteration() {
    // Every new user would stop on the empty file too: the slot ends, and the run with it once
    // every slot has.
    let flow = common::flow(
        "const row = vu.csv('data.csv', {onEnd: 'stopUser'});\nawait vu.get('/api/home', {name: `Ping`});",
    );
    let (_, summary, last) =
        paced_new_users_with("data-end", flow, &[("data.csv", "id\na\nb\nc\nd\ne\n")]);
    assert_eq!(requests(&summary, "Ping"), 5, "{summary}");
    assert!(summary.elapsed < Duration::from_secs(2), "{summary}");
    assert_eq!((last.active, last.finished), (0, last.started), "{last:?}");
}

fn loaded(name: &str, plan: &Value) -> bt_plan::load::Loaded {
    bt_plan::from_json(
        &common::temp_dir(&format!("workload-{name}")).join("plan.json"),
        plan,
    )
}

#[test]
fn a_flows_own_profile_does_not_inherit_from_the_default_profile() {
    // Validation: `own` runs under `bare`, which sets no timeouts and no version. Those are
    // the built-in ones, not the default profile's. A flow's requests start from its template,
    // which carries what differs from the run's settings.
    let get = "await vu.get('/');";
    let loaded = loaded(
        "own-profile",
        &json!({
            "version": 3,
            "name": "Own profile",
            "profiles": {
                "strict": {"default": true, "http": {"baseUrl": "http://localhost:1", "responseTimeout": "5s", "connectTimeout": "2s", "version": "2"}},
                "bare": {"http": {"baseUrl": "http://localhost:2"}},
                "same": {"http": {"baseUrl": "http://localhost:3", "responseTimeout": "5s", "connectTimeout": "2s", "version": "2"}},
            },
            "flows": {
                "plain": common::flow(get),
                "own": flow_with(get, json!({"profile": "bare"})),
                "over": flow_with(get, json!({"profile": "bare", "overrides": {"http": {"responseTimeout": "7s"}}})),
                "same": flow_with(get, json!({"profile": "same"})),
            },
            "tests": {"load": {"duration": "1m", "flows": [{"flow": "own", "loops": 1}]}},
        }),
    );
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    use bt_plan::model::HttpVersion;
    let settings = |program: &Program, flow: &str| {
        let request = &program.flows[flow].steps.template;
        (request.timeout, request.connect_timeout, request.version)
    };
    let secs = |n| Some(Duration::from_secs(n));
    let program = bt_engine::compile_for(
        &loaded,
        &bt_engine::Target {
            validate: true,
            ..Default::default()
        },
    )
    .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(
        (
            program.response_timeout,
            program.connect_timeout,
            program.http_version
        ),
        (
            Duration::from_secs(5),
            Duration::from_secs(2),
            HttpVersion::Http2
        )
    );
    // The default profile's flow takes the run's values.
    assert_eq!(settings(&program, "plain"), (None, None, None));
    assert_eq!(
        settings(&program, "own"),
        (secs(60), secs(10), Some(HttpVersion::Auto))
    );
    // A flow override goes on top of `bare`.
    assert_eq!(
        settings(&program, "over"),
        (secs(7), secs(10), Some(HttpVersion::Auto))
    );
    // Another profile with the same values needs nothing of its own.
    assert_eq!(settings(&program, "same"), (None, None, None));
    // Every phase of the flow starts from the same template.
    assert_eq!(program.flows["own"].setup.template.timeout, secs(60));
    assert_eq!(program.flows["own"].teardown.template.timeout, secs(60));
    // A load test decides the profile: every flow runs under the test's (here the default).
    let program = bt_engine::compile_for(
        &loaded,
        &bt_engine::Target {
            test: Some("load"),
            ..Default::default()
        },
    )
    .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(settings(&program, "own"), (None, None, None));
}

#[test]
fn several_profiles_without_a_default_do_not_run_without_a_profile() {
    let get = "await vu.get('/');";
    let loaded = loaded(
        "no-default",
        &json!({
            "version": 3,
            "name": "No default",
            "profiles": {"local": {"http": {"baseUrl": "http://localhost:1"}}, "acceptance": {"http": {"baseUrl": "http://localhost:2"}}},
            "flows": {"named": flow_with(get, json!({"profile": "local"})), "plain": common::flow(get)},
            "tests": {
                "chosen": {"duration": "1m", "profile": "acceptance", "flows": [{"flow": "plain", "loops": 1}]},
                "open": {"duration": "1m", "flows": [{"flow": "plain", "loops": 1}]},
            },
        }),
    );
    // `bt check` says so for the test and for the flow.
    let found: Vec<(&str, &str)> = loaded
        .diagnostics
        .iter()
        .filter(|d| d.severity == bt_plan::Severity::Error)
        .map(|d| (d.code, d.path.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            ("no-default-profile", "flows.plain"),
            ("no-default-profile", "tests.open")
        ],
        "{:?}",
        loaded.diagnostics
    );
    // And the compiler refuses rather than run with the built-in settings.
    let compile = |target: bt_engine::Target| {
        bt_engine::compile_for(&loaded, &target)
            .map(|_| ())
            .map_err(|error| error.to_string())
    };
    let error = compile(bt_engine::Target {
        validate: true,
        ..Default::default()
    })
    .unwrap_err();
    assert!(
        error.contains("flow `plain` has no profile") && error.contains("`default: true`"),
        "{error}"
    );
    let error = compile(bt_engine::Target {
        test: Some("open"),
        ..Default::default()
    })
    .unwrap_err();
    assert!(error.contains("test `open` has no profile"), "{error}");
    assert!(
        compile(Default::default())
            .unwrap_err()
            .contains("the run has no profile")
    );
    // A profile from the test or from `--profile` is a choice.
    compile(bt_engine::Target {
        test: Some("chosen"),
        ..Default::default()
    })
    .unwrap();
    compile(bt_engine::Target {
        test: Some("open"),
        profile: Some("local"),
        ..Default::default()
    })
    .unwrap();
    compile(bt_engine::Target {
        profile: Some("local"),
        validate: true,
        ..Default::default()
    })
    .unwrap();
}

#[test]
fn a_run_needs_a_test_and_uses_its_profile() {
    // What a shared transaction was: a function both flows call. Its second request is named
    // after a value the first extracts, with a default when the header is not there.
    let echo = r#"
async function echo(vu) {
    await vu.get('/headers', {name: `Shared ${vu.vars.where}`, extract: {seen: {jsonpath: "$['x-flow']", default: 'none'}}});
    await vu.get('/api/home', {name: `Seen ${vu.vars.seen}`});
}"#;
    let main = common::module(&format!(
        r#"{echo}
async function main(vu) {{
    await vu.get('/headers', {{name: `Main ${{vu.vars.where}}`, check: [{{jsonpath: "$['x-profile']", equals: vu.vars.where}}]}});
    await echo(vu);
}}"#
    ));
    let special = common::module(&format!(
        r#"{echo}
async function main(vu) {{
    await vu.get('/headers', {{name: `Special ${{vu.vars.extra}}`, check: [{{jsonpath: "$['x-profile']", equals: 'flow'}}, {{jsonpath: "$['x-kept']", equals: 'kept'}}]}});
    await vu.get('/headers', {{name: 'Request wins', headers: {{'X-Profile': 'request'}}, check: [{{jsonpath: "$['x-profile']", equals: 'request'}}]}});
    await echo(vu);
}}"#
    ));
    let mut special = special;
    special["overrides"] = json!({"headers": {"x-profile": "flow", "X-Flow": "special"}, "variables": {"extra": "flow"}});
    let base = server();
    let plan = json!({
        "version": 3,
        "name": "Profiles",
        "tests": {
            "load": {"duration": "10s", "profile": "other", "flows": [{"flow": "main", "loops": 1}]},
            "plain": {"duration": "10s", "flows": [{"flow": "main", "loops": 1}, {"flow": "special", "loops": 1}]},
        },
        "profiles": {
            "local": {"default": true, "http": {"baseUrl": base}, "headers": {"X-Profile": "local", "X-Kept": "kept"}, "variables": {"where": "local", "extra": "profile"}},
            "other": {"http": {"baseUrl": base}, "headers": {"X-Profile": "other"}, "variables": {"where": "other", "extra": "profile"}},
        },
        "flows": {"main": main, "special": special},
    });
    let loaded = common::load(&common::temp_dir("workload-profiles"), &plan);
    let compile = |target: bt_engine::Target| {
        Arc::new(bt_engine::compile_for(&loaded, &target).unwrap_or_else(|error| panic!("{error}")))
    };
    let names = |summary: &Summary| {
        let mut names: Vec<String> = summary
            .entries
            .keys()
            .filter(|(kind, _)| *kind == Kind::Request)
            .map(|(_, name)| name.clone())
            .collect();
        names.sort();
        assert_eq!(
            summary.errors(),
            0,
            "{summary}\n{:?}",
            common::reasons(summary)
        );
        names
    };

    // No test named: a clear error that lists them.
    let error = bt_engine::run(compile(Default::default()), &{
        let mut options = options();
        options.test = None;
        options
    })
    .err()
    .unwrap()
    .to_string();
    assert!(
        error.contains("--test") && error.contains("`load`") && error.contains("`plain`"),
        "{error}"
    );
    // The test's profile applies to its flows.
    let summary = bt_engine::run(
        compile(bt_engine::Target {
            test: Some("load"),
            ..Default::default()
        }),
        &options(),
    )
    .unwrap();
    assert_eq!(names(&summary), ["Main other", "Seen none", "Shared other"]);
    // A program compiled without knowing the test would use the wrong profile: refused.
    let error = bt_engine::run(compile(Default::default()), &options())
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("profile `other`"), "{error}");
    // Compiled for `load`, the flows hold profile `other`: `plain` runs with the default one.
    let error = bt_engine::run(
        compile(bt_engine::Target {
            test: Some("load"),
            ..Default::default()
        }),
        &options().test("plain"),
    )
    .err()
    .unwrap()
    .to_string();
    assert!(
        error.contains(
            "test `plain` runs with profile `local`, and the plan was compiled for profile `other`"
        ),
        "{error}"
    );
    // A test without profile runs with the default one; a flow's overrides go on top, also
    // in the functions it calls.
    let summary = bt_engine::run(
        compile(bt_engine::Target {
            test: Some("plain"),
            ..Default::default()
        }),
        &options().test("plain"),
    )
    .unwrap();
    assert_eq!(
        names(&summary),
        [
            "Main local",
            "Request wins",
            "Seen none",
            "Seen special",
            "Shared local",
            "Special flow"
        ]
    );
    // `--profile` replaces the test's.
    let summary = bt_engine::run(
        compile(bt_engine::Target {
            test: Some("load"),
            profile: Some("local"),
            ..Default::default()
        }),
        &options(),
    )
    .unwrap();
    assert_eq!(names(&summary), ["Main local", "Seen none", "Shared local"]);
}

#[test]
fn pause_holds_arrivals_and_ramps_while_active_users_continue() {
    use bt_test_support::{HttpServer, Response};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    for (open, ramp_down) in [(true, false), (false, false), (false, true)] {
        let pause = Arc::new(bt_engine::Pause::new());
        let control = pause.clone();
        let first = AtomicBool::new(true);
        let (began, paused) = mpsc::channel();
        let server = HttpServer::start(move |request| {
            if (!ramp_down || request.target == "/start/2") && first.swap(false, Ordering::Relaxed)
            {
                control.set(true);
                began.send(()).unwrap();
            }
            Response::ok("ok")
        });
        let workload = if open {
            json!({"flow":"main", "model":"open", "stages":[{"rate":5}]})
        } else if ramp_down {
            json!({"flow":"main", "newUserEachIteration":false, "pacing":"50ms", "stages":[{"users":2,"hold":"250ms"},{"users":1,"hold":"250ms"},{"users":0}]})
        } else {
            json!({"flow":"main", "newUserEachIteration":false, "pacing":"50ms", "stages":[{"users":1,"hold":"250ms"},{"users":2,"hold":"250ms"},{"users":0}]})
        };
        // The first open arrival works past the original test deadline.
        let delay = if open { "750ms" } else { "20ms" };
        let main = common::flow(&format!(
            "await vu.get('/start/' + vu.id); await vu.sleep('{delay}'); await vu.get('/end/' + vu.id);"
        ));
        let spec = common::plan(
            &server.base_url(),
            &[("main", main)],
            json!({"duration":"700ms","flows":[workload]}),
        );
        let program = Arc::new(compile(
            if open { "pause-open" } else { "pause-closed" },
            &spec,
        ));
        let options = common::options("test").pause(pause.clone());
        let handle = std::thread::spawn(move || bt_engine::run(program, &options).unwrap());
        paused.recv_timeout(Duration::from_secs(5)).unwrap();
        std::thread::sleep(Duration::from_millis(1000));
        let held = server.requests();
        let still_running = !handle.is_finished();
        let resumed = std::time::Instant::now();
        pause.set(false);
        let summary = handle.join().unwrap();
        assert!(resumed.elapsed() >= Duration::from_millis(200), "{summary}");
        assert!(still_running, "{summary}");
        if ramp_down {
            for id in [1, 2] {
                assert!(
                    held.iter()
                        .filter(|r| r.target == format!("/start/{id}"))
                        .count()
                        >= 10,
                    "{held:?}"
                );
            }
        } else {
            assert!(held.iter().all(|r| r.target.ends_with("/1")), "{held:?}");
        }
        if open {
            assert_eq!(held.len(), 2, "{held:?}");
        } else {
            assert!(held.len() >= 20, "{held:?}");
        }
        assert!(server.requests().iter().any(|r| r.target == "/start/2"));
    }
}

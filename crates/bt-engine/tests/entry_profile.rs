//! A flow entry of a test may name its own profile: it runs with that one, the other entries
//! with the test's. `--profile` still runs every flow with the profile it names.

mod common;

use bt_test_support::HttpServer;
use serde_json::{Value, json};
use std::sync::Arc;

/// Two profiles on one server, told apart by the base URL's path (settings compiled into the
/// requests), a variable (set on each user) and a header: `acc` (the default) and `prod`.
fn plan(base: &str, test: Value) -> Value {
    let profile = |name: &str| {
        json!({
            "http": {"baseUrl": format!("{base}/{name}")},
            "headers": {"X-Env": name},
            "variables": {"env": name},
        })
    };
    let mut acc = profile("acc");
    acc["default"] = json!(true);
    json!({
        "version": 3,
        "name": "Entry profiles",
        "profiles": {"acc": acc, "prod": profile("prod")},
        "flows": {"main": common::flow("await vu.get(`/page/${vu.vars.env}`, {name: 'Page'});")},
        "tests": {"load": test},
    })
}

/// Runs test `load` once per entry, with `profile` as `--profile`, and returns what the server
/// saw: path and `X-Env` header, sorted.
fn run(name: &str, test: Value, profile: Option<&str>) -> Vec<String> {
    let server = HttpServer::ok();
    let dir = common::temp_dir(&format!("entry-profile-{name}"));
    let loaded = common::load(&dir, &plan(&server.base_url(), test));
    let program = bt_engine::compile_for(
        &loaded,
        &bt_engine::Target {
            proxy: None,
            test: Some("load"),
            profile,
            validate: false,
        },
    )
    .unwrap_or_else(|e| panic!("{e:?}"));
    let summary = bt_engine::run(Arc::new(program), &common::options("load")).unwrap();
    assert_eq!(summary.errors(), 0, "{:?}", common::reasons(&summary));
    let mut seen: Vec<String> = server
        .requests()
        .iter()
        .map(|r| format!("{} {}", r.target, r.header("x-env").unwrap_or("")))
        .collect();
    seen.sort();
    seen
}

fn entries(first: Value, second: Value) -> Vec<Value> {
    let mut a = json!({"flow": "main", "name": "First", "loops": 1});
    let mut b = json!({"flow": "main", "name": "Second", "loops": 1});
    for (entry, more) in [(&mut a, first), (&mut b, second)] {
        for (key, value) in more.as_object().unwrap() {
            entry[key] = value.clone();
        }
    }
    vec![a, b]
}

#[test]
fn an_entry_without_a_profile_runs_with_the_tests() {
    let test =
        json!({"duration": "10s", "profile": "prod", "flows": entries(json!({}), json!({}))});
    assert_eq!(
        run("fallback", test, None),
        ["/prod/page/prod prod", "/prod/page/prod prod"]
    );
    // A test that names none runs with the default profile.
    let test = json!({"duration": "10s", "flows": entries(json!({}), json!({}))});
    assert_eq!(
        run("default", test, None),
        ["/acc/page/acc acc", "/acc/page/acc acc"]
    );
}

#[test]
fn an_entry_with_a_profile_runs_with_it() {
    let test = json!({"duration": "10s", "flows": entries(json!({}), json!({"profile": "prod"}))});
    assert_eq!(
        run("override", test, None),
        ["/acc/page/acc acc", "/prod/page/prod prod"]
    );
    // The test's own profile, named again on an entry, changes nothing.
    let test = json!({"duration": "10s", "profile": "prod", "flows": entries(json!({"profile": "acc"}), json!({"profile": "prod"}))});
    assert_eq!(
        run("both", test, None),
        ["/acc/page/acc acc", "/prod/page/prod prod"]
    );
}

#[test]
fn the_command_line_profile_runs_every_entry() {
    let test = json!({"duration": "10s", "flows": entries(json!({}), json!({"profile": "prod"}))});
    assert_eq!(
        run("command-line", test, Some("acc")),
        ["/acc/page/acc acc", "/acc/page/acc acc"]
    );
}

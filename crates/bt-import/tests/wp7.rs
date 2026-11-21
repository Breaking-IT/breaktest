//! WP7: one hand-written JMX per converter in `fixtures/`. Each plan must pass `bt check`,
//! and the test pins what the JMeter elements became.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// Imports a fixture, checks the plan (with the files it names beside it) and returns it as
/// data with the report.
fn import(name: &str) -> (Value, bt_import::Imported) {
    let out = std::env::temp_dir().join(format!("bt-wp7-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let source = fixture(name);
    let stem = source.file_stem().unwrap().to_string_lossy().into_owned();
    let imported = bt_import::convert(
        &bt_import::jmx::read(&source).expect("a test plan"),
        source.parent(),
        &stem,
    );
    for (relative, bytes) in &imported.files {
        let path = out.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    let loaded = bt_plan::from_json(&out.join("plan.json"), &imported.plan);
    let errors: Vec<String> = loaded
        .diagnostics
        .iter()
        .filter(|d| d.severity == bt_plan::Severity::Error)
        .map(|d| d.to_string())
        .collect();
    assert!(
        errors.is_empty(),
        "{}\n{:#}",
        errors.join("\n"),
        imported.plan
    );
    let plan = imported.plan.clone();
    let _ = std::fs::remove_dir_all(&out);
    (plan, imported)
}

fn tally(imported: &bt_import::Imported, class: &str) -> bt_import::report::Tally {
    imported
        .report
        .elements
        .get(class)
        .cloned()
        .unwrap_or_default()
}

/// Steps of the first flow.
fn steps(plan: &Value) -> &Vec<Value> {
    plan["flows"].as_object().unwrap().values().next().unwrap()["steps"]
        .as_array()
        .unwrap()
}

#[test]
fn throughput_timers_become_rate_limits_and_timers_take_variables() {
    let (plan, imported) = import("throughput.jmx");
    let workload = &plan["tests"]["load"]["flows"][0];
    // At the top of the thread group: the whole workload's rate.
    assert_eq!(workload["maxRate"], "120/min", "{:#}", imported.plan);
    assert!(workload.get("rateScope").is_none());
    let steps = steps(&plan);
    // In a controller: one throttle at its start, the rate shared over its two samplers.
    let group = &steps[0]["group"]["steps"];
    assert_eq!(
        group[0],
        json!({ "throttle": { "rate": "30/min", "scope": "user" } }),
        "{:#}",
        imported.plan
    );
    // In a sampler: a throttle right before it. 30 per 60 seconds is 30/min.
    assert_eq!(steps[1], json!({ "throttle": "30/min" }));
    assert_eq!(
        steps[2]["think"],
        json!({ "random": { "min": "${thinkBase}ms", "max": "${sum(${thinkBase},${thinkExtra})}ms" } })
    );
    assert_eq!(steps[3]["request"]["path"], "/search");
    assert_eq!(
        steps[4]["think"],
        json!({ "random": { "min": "300ms", "max": "500ms" } })
    );
    assert_eq!(steps[5]["think"], "${seconds}000ms");
    assert_eq!(tally(&imported, "ConstantThroughputTimer").converted, 1);
    assert_eq!(
        tally(&imported, "ConstantThroughputTimer").review,
        1,
        "the split over two samplers is noted"
    );
    assert_eq!(tally(&imported, "PreciseThroughputTimer").converted, 1);
    assert_eq!(
        (
            tally(&imported, "UniformRandomTimer").converted,
            tally(&imported, "ConstantTimer").converted
        ),
        (1, 1)
    );
    assert_eq!(tally(&imported, "PoissonRandomTimer").review, 1);
}

#[test]
fn thread_groups_become_test_flows_with_delays_stages_and_open_models() {
    let (plan, imported) = import("workloads.jmx");
    let test = &plan["tests"]["load"];
    assert_eq!(test["order"], "sequence", "Run Thread Groups consecutively");
    let workloads = test["flows"].as_array().unwrap();
    let by_flow = |flow: &str| {
        workloads
            .iter()
            .find(|w| w["flow"] == flow)
            .unwrap_or_else(|| panic!("no {flow} in {:#}", imported.plan))
    };
    // The hard stop: every schedule after the other, and an hour for the group that only loops.
    assert_eq!(test["duration"], "1h24m30s", "{:#}", imported.plan);
    // `${__P(users,4)}` writes its default; `bt run --users` overrides it as -J did. The group
    // ran for 120s: the last stage would hold until the test ends, so a stage without users
    // closes it.
    assert_eq!(
        by_flow("delayed"),
        &json!({ "flow": "delayed", "stages": [{ "users": 4, "ramp": "10s", "hold": "110s" }, { "users": 0 }], "startAfter": "30s" })
    );
    // A phase that keeps the number of users is the `hold` of the stage before it.
    assert_eq!(
        by_flow("stepped"),
        &json!({ "flow": "stepped", "stages": [
        { "users": 10, "ramp": "1m", "hold": "5m" }, { "users": 50, "ramp": "2m" }, { "users": 0, "ramp": "30s" }
    ] })
    );
    // A stage says where its rate starts and ends; per second is a number.
    assert_eq!(
        by_flow("arrivals"),
        &json!({ "flow": "arrivals", "model": "open", "stages": [
        { "rate": 10, "rampTo": 20, "ramp": "1m" }, { "rate": 20, "ramp": "2m" }, { "rate": 0, "ramp": "30s" }
    ], "arrivals": "random", "maxUsers": 200 })
    );
    assert_eq!(
        by_flow("steady"),
        &json!({ "flow": "steady", "model": "open", "stages": [{ "rate": "6/min", "ramp": "10m" }, { "rate": 0 }] })
    );
    assert_eq!(
        by_flow("virtual_users"),
        &json!({ "flow": "virtual_users", "stages": [{ "users": 3, "ramp": "3s" }], "loops": 2 })
    );
    // The error action is the flow's: JMeter goes on unless told otherwise, a flow stops its
    // iteration unless told otherwise. `stop` (start next loop) is the default and not written.
    assert_eq!(plan["flows"]["delayed"]["onError"], "continue");
    assert!(
        plan["flows"]["stepped"].get("onError").is_none(),
        "{:#}",
        imported.plan
    );
    // Written order: tests and profiles first, flows last; no `enabled`, no `model: closed`.
    assert_eq!(
        plan.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["version", "name", "tests", "profiles", "flows"]
    );
    assert_eq!(plan["version"], 3);
    let text = plan.to_string();
    for old in [
        "\"enabled\"",
        "\"model\":\"closed\"",
        "\"workloads\"",
        "\"defaults\"",
        "\"onError\":\"stop\"",
        "\"version\":\"auto\"",
        "\"method\":\"GET\"",
    ] {
        assert!(!text.contains(old), "unexpected `{old}` in {plan:#}");
    }
    for class in ["ThreadGroup", "OpenModelThreadGroup", "CustomThreadGroup"] {
        assert_eq!(
            tally(&imported, class).review,
            0,
            "{class}: {:?}",
            imported.report.review
        );
    }
}

#[test]
fn assertions_keep_field_not_or_and_ignore_status() {
    let (plan, imported) = import("assertions.jmx");
    let steps = steps(&plan);
    let page = &steps[0]["request"]["assert"];
    assert_eq!(
        page,
        &json!([
            // Equals, or, Ignore Status on the code: the codes accepted.
            { "status": [200, 404] },
            // Not, on the code: any code but 500; 4xx and 5xx other than that still fail.
            { "not": { "status": 500 } },
            // Or between two substrings: one pattern, each literal.
            { "regex": "(?:\\QWelcome\\E|\\QHello (again)\\E)" },
            { "contains": "Content-Type: application/json", "in": "headers" },
            { "not": { "contains": "/error", "in": "url" } },
            // On a variable, with Ignore Status: the status alone passes nothing or fails nothing.
            { "regex": "ok", "in": { "variable": "state" } },
            { "status": ["1xx", "2xx", "3xx", "4xx", "5xx"] },
            { "size": { "min": 100 } },
            { "not": { "size": { "min": 0, "max": 0 } } },
        ]),
        "{:#}",
        imported.plan
    );
    let feed = &steps[1]["request"];
    // An XPath assertion is an XPath extractor that must find something.
    assert_eq!(
        feed["extract"]["assert_has_items"],
        json!({ "xpath": "//atom:entry", "namespaces": { "atom": "http://www.w3.org/2005/Atom" }, "required": true })
    );
    assert_eq!(
        feed["assert"],
        json!([{ "not": { "jsonpath": "$.error" } }, { "duration": { "max": "1500ms" } }])
    );
    let tally = |class: &str| tally(&imported, class);
    assert_eq!(
        (
            tally("ResponseAssertion").converted,
            tally("ResponseAssertion").review
        ),
        (6, 1),
        "the response message cannot be tested"
    );
    assert_eq!(tally("SizeAssertion").converted, 2);
    assert_eq!(
        (
            tally("XPath2Assertion").converted,
            tally("XPathAssertion").review
        ),
        (1, 1),
        "a boolean XPath is left for review"
    );
    assert_eq!(
        (
            tally("JSONPathAssertion").converted,
            tally("DurationAssertion").converted
        ),
        (1, 1)
    );
}

#[test]
fn extractors_take_templates_variables_headers_and_namespaces() {
    let (plan, imported) = import("extractors.jmx");
    let steps = steps(&plan);
    let extract = &steps[0]["request"]["extract"];
    // Extractors keep the order written: `name` reads what `pair` just set.
    let names: Vec<&String> = extract.as_object().unwrap().keys().collect();
    assert_eq!(names, ["pair", "name", "session", "inner"]);
    assert_eq!(
        extract["pair"],
        json!({ "regex": "id=(\\d+)&name=(\\w+)", "template": "$2$,$1$", "default": "none" })
    );
    assert_eq!(
        extract["name"],
        json!({ "regex": "^(\\w+),", "required": false, "from": { "variable": "pair" } })
    );
    assert_eq!(
        extract["session"],
        json!({ "from": "headers", "regex": "X-Session: (\\S+)", "default": "" })
    );
    assert_eq!(
        extract["inner"],
        json!({ "jsonpath": "$.id", "default": "NOT_FOUND", "from": { "variable": "pair" } })
    );
    assert_eq!(
        steps[1]["group"]["steps"][0]["request"]["extract"]["entry"],
        json!({
            "xpath": "//atom:entry",
            "namespaces": { "atom": "http://www.w3.org/2005/Atom", "media": "http://search.yahoo.com/mrss/" },
            "fragment": true,
            "compat": "jmeterNames",
            "which": "all",
            "required": false,
        })
    );
    // Match number -1 leaves `entry` itself at the default in JMeter; only entry_1 … hold matches.
    assert_eq!(
        steps[1]["group"]["steps"][1],
        json!({ "set": { "entry": "none" } })
    );
    let tally = |class: &str| tally(&imported, class);
    assert_eq!(
        (
            tally("RegexExtractor").converted,
            tally("JSONPostProcessor").converted,
            tally("XPath2Extractor").converted
        ),
        (3, 1, 1),
        "{:?}",
        imported.report.review
    );
}

#[test]
fn controllers_foreach_while_index_weighted_include_and_conditions() {
    let (plan, imported) = import("controllers.jmx");
    let steps = steps(&plan);
    let each = bt_import::convert::loop_index_name("Each item");
    let poll = bt_import::convert::loop_index_name("Poll");
    // ForEach reads the list `which: all` wrote, and counts its index from 0.
    assert_eq!(
        steps[1],
        json!({ "set": { &each: "-1" } }),
        "{:#}",
        imported.plan
    );
    assert_eq!(steps[2]["forEach"]["in"], "${id}");
    assert_eq!(steps[2]["forEach"]["as"], "item");
    assert_eq!(
        steps[2]["forEach"]["steps"][0],
        json!({ "set": { &each: format!("${{sum(${{{each}}},1)}}") } })
    );
    assert_eq!(steps[3], json!({ "set": { &poll: "-1" } }));
    assert_eq!(steps[4]["while"]["condition"], "${state} != \"done\"");
    assert_eq!(steps[5]["choose"]["by"], "weight");
    let weights: Vec<&Value> = steps[5]["choose"]["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| &o["weight"])
        .collect();
    assert_eq!(weights, [70.0, 30.0]);
    assert_eq!(steps[6]["group"]["name"], "Any order");
    assert_eq!(steps[7]["group"]["name"], "One at a time");
    assert_eq!(
        steps[8]["if"]["condition"],
        "${random('1', '1000000')} <= 250000"
    );
    // The included plan's fragment is converted where the Include Controller stands.
    assert_eq!(
        steps[8]["if"]["then"][0]["group"]["steps"][0]["request"]["path"],
        "/logout"
    );
    assert_eq!(
        steps[9]["if"]["condition"], "false",
        "an If without a condition never runs"
    );
    let tally = |class: &str| tally(&imported, class);
    assert_eq!(
        (
            tally("ForeachController").converted,
            tally("WhileController").converted,
            tally("WeightedSwitchController").converted
        ),
        (1, 1, 1),
        "{:?}",
        imported.report.review
    );
    assert_eq!(
        (
            tally("IfController").converted,
            tally("IncludeController").converted
        ),
        (2, 1)
    );
    assert_eq!(
        (
            tally("RandomOrderController").review,
            tally("CriticalSectionController").review
        ),
        (1, 1)
    );
}

#[test]
fn counters_reset_each_iteration_and_user_parameters_are_set() {
    let (plan, imported) = import("data.jmx");
    let steps = steps(&plan);
    // A sharing key of its own is the plan's default: one position for everyone.
    assert_eq!(
        steps[0]["csv"],
        json!({ "file": "data/customers.csv", "variables": ["email", "plan"] }),
        "{:#}",
        imported.plan
    );
    assert_eq!(
        steps[1],
        json!({ "set": { "currency": "EUR", "country": "NL" } })
    );
    let pages = &steps[2]["repeat"]["steps"];
    assert_eq!(
        pages[0]["counter"],
        json!({ "variable": "page", "perUser": true, "start": 1, "step": 1, "resetEachIteration": true })
    );
    // The counter that is not converted says so where it stood.
    assert_eq!(pages[1]["enabled"], false);
    assert!(
        pages[1]["group"]["name"]
            .as_str()
            .unwrap()
            .starts_with("CounterConfig \"Computed\", not converted: the start `${first}`"),
        "{}",
        pages[1]
    );
    assert_eq!(
        pages[2]["request"]["path"],
        "/list?page=${page}&cur=${currency}&c=${country}&m=${email}"
    );
    let tally = |class: &str| tally(&imported, class);
    assert_eq!(
        (
            tally("CounterConfig").converted,
            tally("CounterConfig").review
        ),
        (1, 1),
        "a computed start is left for review"
    );
    assert_eq!(
        (
            tally("UserParameters").converted,
            tally("CSVDataSet").converted
        ),
        (1, 1),
        "{:?}",
        imported.report.review
    );
}

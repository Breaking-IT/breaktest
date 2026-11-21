//! Static checks of plan data, given as JSON (what a TypeScript project's configuration
//! resolves to and what the importers build).

use bt_plan::Severity;
use bt_plan::json::{from_json, from_json_text};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn plan(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/plans")
        .join(name)
}

/// Checks a plan given as JSON, standing at `path`: relative files are found from its folder.
fn check_at(path: &Path, text: &str) -> bt_plan::Loaded {
    from_json_text(path, text)
}

fn check(name: &str) -> bt_plan::Loaded {
    let path = plan(name);
    check_at(&path, &std::fs::read_to_string(&path).unwrap())
}

fn codes(name: &str) -> Vec<(&'static str, String)> {
    check(name)
        .diagnostics
        .iter()
        .map(|d| (d.code, d.path.clone()))
        .collect()
}

#[test]
fn broken_plan_reports_every_problem_with_its_place() {
    let found = codes("broken.json");
    for (code, path) in [
        ("several-default-profiles", "profiles.b.default"),
        ("unknown-profile", "flows.main.profile"),
        (
            "flow-override",
            "flows.main.overrides.http.maxConnectionsPerHost",
        ),
        ("no-base-url", "flows.main.steps[0].request.path"),
        ("method", "flows.main.steps[0].request.method"),
        (
            "unknown-header-profile",
            "flows.main.steps[0].request.useHeaders[0]",
        ),
        ("id", "flows.main.steps[0].request.id"),
        (
            "extract-source",
            "flows.main.steps[0].request.extract.token",
        ),
        ("regex", "flows.main.steps[0].request.extract.token.regex"),
        ("variable-name", "flows.main.steps[0].request.extract.2bad"),
        ("empty-assert", "flows.main.steps[0].request.assert[0]"),
        (
            "out-of-range",
            "flows.main.steps[0].request.assert[1].status",
        ),
        ("request-target", "flows.main.steps[1].request"),
        ("out-of-range", "flows.main.steps[2].think.random"),
        ("missing-file", "flows.main.steps[3].csv.file"),
        ("template", "flows.main.steps[4].set.greeting"),
        ("out-of-range", "tests.one.duration"),
        ("unknown-profile", "tests.one.profile"),
        ("unknown-flow", "tests.one.flows[0].flow"),
        ("duplicate-workload-name", "tests.one.flows[2]"),
        ("workload", "tests.one.flows[2].arrivals"),
        ("rate", "tests.one.flows[3].stages[0].rate"),
        ("workload", "tests.one.flows[3].loops"),
        ("duplicate-workload-name", "tests.one.flows[4]"),
    ] {
        assert!(
            found.iter().any(|(c, p)| *c == code && p == path),
            "missing {code} at {path}: {found:?}"
        );
    }
    assert!(check("broken.json").has_errors());
}

#[test]
fn unknown_key_points_at_the_key() {
    let found = codes("unknown_key.json");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "schema");
    assert!(found[0].1.ends_with("request.methd"), "{found:?}");
    let message = &check("unknown_key.json").diagnostics[0].message;
    assert!(
        message.contains("unknown key `methd`") && message.contains("method"),
        "{message}"
    );
}

#[test]
fn unknown_step_lists_the_step_kinds() {
    let loaded = check("unknown_step.json");
    assert_eq!(loaded.diagnostics.len(), 1);
    let d = &loaded.diagnostics[0];
    assert_eq!((d.code, d.path.as_str()), ("schema", "flows.main.steps[0]"));
    assert!(
        d.message.contains("`reqest`") && d.message.contains("`request`"),
        "{}",
        d.message
    );
}

#[test]
fn json_syntax_error_has_a_line() {
    let loaded = check_at(&plan("bad.json"), "{\n  \"version\": 3,\n  \"name\": [\n");
    assert_eq!(loaded.diagnostics.len(), 1);
    assert_eq!(loaded.diagnostics[0].code, "json-syntax");
    assert!(loaded.diagnostics[0].line >= 3);
}

#[test]
fn unknown_variable_is_a_warning() {
    let loaded = check("unknown_variable.json");
    let warnings: Vec<_> = loaded
        .diagnostics
        .iter()
        .filter(|d| d.code == "unknown-variable")
        .collect();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].severity, Severity::Warning);
    assert!(warnings[0].message.contains("mystery"));
    assert!(!loaded.has_errors());
}

#[test]
fn schema_describes_the_plan() {
    let schema = bt_plan::schema();
    let text = schema.to_string();
    for key in [
        "flows",
        "tests",
        "shared",
        "transactions",
        "useHeaders",
        "rampTo",
        "overrides",
        "onError",
        "id",
        "rec",
        "forEach",
    ] {
        assert!(text.contains(key), "schema lacks {key}");
    }
}

/// The schema file Studio's forms use must match the model. Regenerate with `bt schema`.
#[test]
fn committed_schema_is_current() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let committed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("plan.schema.json")).unwrap())
            .unwrap();
    assert_eq!(
        committed,
        bt_plan::schema(),
        "schemas/plan.schema.json is out of date"
    );
}

#[test]
fn disabled_steps_round_trip() {
    use bt_plan::model::Step;
    let plan = json!({
        "version": 3, "name": "Disabled",
        "flows": {"main": {"steps": [
            {"enabled": false, "transaction": {"name": "Paused", "steps": [{"think": "1s"}]}},
            {"think": "1s", "enabled": true},
        ]}},
        "tests": {"run": {"duration": "1m", "flows": [{"flow": "main", "loops": 1}]}},
    });
    let loaded = from_json(Path::new("/tmp/disabled-plan.json"), &plan);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    let plan = loaded.plan.unwrap();
    assert!(matches!(plan.flows["main"].steps[0], Step::Disabled(_)));
    assert!(!matches!(plan.flows["main"].steps[1], Step::Disabled(_)));
    let value = serde_json::to_value(&plan).unwrap();
    assert_eq!(value["flows"]["main"]["steps"][0]["enabled"], false);
    assert!(value["flows"]["main"]["steps"][1].get("enabled").is_none());
    let decoded: bt_plan::model::Plan = serde_json::from_value(value).unwrap();
    assert!(matches!(decoded.flows["main"].steps[0], Step::Disabled(_)));
}

#[test]
fn step_metadata_rejects_multiple_elements_unknown_fields_and_invalid_flags() {
    for text in [
        r#"{"request":{},"think":"1s"}"#,
        r#"{"request":{},"enabld":false}"#,
        r#"{"think":"1s","enabled":"false"}"#,
        r#"{"enabled":false}"#,
    ] {
        assert!(
            serde_json::from_str::<bt_plan::model::Step>(text).is_err(),
            "accepted {text}"
        );
    }
}

/// A folder with the files a plan names; the plan stands in it as `plan.json`.
fn folder(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bt-check-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (file, contents) in files {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    dir.join("plan.json")
}

/// A plan with these profiles whose one flow uses the variables profile files set.
fn profile_plan(profiles: Value) -> Value {
    json!({
        "version": 3, "name": "Files", "profiles": profiles,
        "flows": {"main": {"steps": [{"request": {"path": "/${db.host}/${region}/${name}/${order}", "headers": {"X-Key": "${key}"}}}]}},
        "tests": {"run": {"duration": "1m", "flows": [{"flow": "main", "loops": 1}]}},
    })
}

#[test]
fn profile_files_define_their_variables() {
    let plan = folder(
        "profile-files",
        &[
            (
                "env/acceptance.json",
                r#"{"baseUrl": "https://acc.example.com", "db": {"host": "db1"}}"#,
            ),
            ("env/more.json", r#"{"timeout": 30}"#),
            ("env/region.xml", "<env><region>eu</region></env>"),
            ("data/users.csv", "name,password\nann,secret\n"),
            ("data/orders.txt", "order\no1\n"),
        ],
    );
    let profiles = json!({"acceptance": {
        "default": true, "http": {"baseUrl": "${baseUrl}"}, "variables": {"key": "k-${region}"},
        "files": ["env/acceptance.json", "env/more.json", "env/region.xml", "data/users.csv", {"file": "data/orders.txt", "sharing": "user", "onEnd": "stopUser"}],
    }});
    let loaded = from_json(&plan, &profile_plan(profiles));
    let text: Vec<String> = loaded.diagnostics.iter().map(|d| d.to_string()).collect();
    assert!(text.is_empty(), "{}", text.join("\n"));
    // `bt pack` packs what the checker found.
    let mut named: Vec<&str> = loaded
        .references
        .iter()
        .map(|r| r.relative.as_str())
        .collect();
    named.sort_unstable();
    assert_eq!(
        named,
        [
            "data/orders.txt",
            "data/users.csv",
            "env/acceptance.json",
            "env/more.json",
            "env/region.xml"
        ]
    );
}

#[test]
fn profile_file_problems_point_at_the_entry() {
    let plan = folder(
        "profile-file-problems",
        &[
            ("env/broken.json", "{\"a\": ["),
            ("env/list.json", r#"{"hosts": ["a", "b"]}"#),
            ("env/broken.xml", "<env><a></env>"),
            ("env/notes.txt", "x"),
            ("env/old.yaml", "region: eu\n"),
            ("env/good.json", r#"{"db": {"host": "db1"}, "key": "k"}"#),
            ("data/users.csv", "name,order\nann,o1\n"),
        ],
    );
    let profiles = json!({
        "acceptance": {
            "default": true, "http": {"baseUrl": "http://localhost"},
            "files": ["env/missing.json", "env/broken.json", "env/list.json", "env/broken.xml", "env/notes.txt", {"file": "data/missing.csv", "sharing": "user"}, "env/old.yaml", "env/good.json", "data/users.csv"],
        },
        "production": {"http": {"baseUrl": "http://localhost"}, "variables": {"region": "us"}},
    });
    let loaded = from_json(&plan, &profile_plan(profiles));
    let found: Vec<(&str, Severity, String, String)> = loaded
        .diagnostics
        .iter()
        .map(|d| (d.code, d.severity, d.path.clone(), d.message.clone()))
        .collect();
    for (code, path, words) in [
        (
            "missing-file",
            "profiles.acceptance.files[0]",
            "profile file `env/missing.json` does not exist",
        ),
        (
            "profile-file",
            "profiles.acceptance.files[1]",
            "is not valid JSON",
        ),
        (
            "profile-file",
            "profiles.acceptance.files[2]",
            "holds a list at `hosts`",
        ),
        (
            "profile-file",
            "profiles.acceptance.files[3]",
            "is not valid XML",
        ),
        (
            "profile-file",
            "profiles.acceptance.files[4]",
            "is not a `.json`, `.xml` or `.csv` file",
        ),
        (
            "missing-file",
            "profiles.acceptance.files[5].file",
            "CSV file `data/missing.csv` does not exist",
        ),
        (
            "profile-file",
            "profiles.acceptance.files[6]",
            "for a YAML dataset",
        ),
    ] {
        assert!(
            found.iter().any(|(c, s, p, m)| *c == code
                && *s == Severity::Error
                && p == path
                && m.contains(words)),
            "missing {code} at {path} ({words}): {found:#?}"
        );
    }
    // What a profile's files set counts when profiles are compared.
    let missing: Vec<&String> = found
        .iter()
        .filter(|(c, ..)| *c == "profile-missing-variable")
        .map(|(.., m)| m)
        .collect();
    assert_eq!(missing.len(), 2, "{found:#?}");
    assert!(
        missing
            .iter()
            .any(|m| m.contains("profile `acceptance` does not set `region`")),
        "{missing:?}"
    );
    assert!(
        missing
            .iter()
            .any(|m| m
                .contains("profile `production` does not set `db.host`, `key`, `name`, `order`")),
        "{missing:?}"
    );
    // Every variable the flow uses is set by some profile, file or column.
    assert_eq!(found.len(), 9, "{found:#?}");
}

/// A pause that is one `${name}` is checked against every profile that sets the variable.
#[test]
fn think_variables_are_checked_against_the_profiles() {
    let plan = |profiles: Value, mut steps: Vec<Value>| {
        steps.push(json!({"request": {"url": "http://localhost/"}}));
        json!({"version": 3, "name": "Think", "profiles": profiles, "flows": {"main": {"steps": steps}}, "tests": {"run": {"duration": "1m", "flows": [{"flow": "main", "loops": 1}]}}})
    };
    let problems = |plan: Value| -> Vec<String> {
        from_json(Path::new("/nowhere/plan.json"), &plan)
            .diagnostics
            .iter()
            .map(|d| format!("{:?} {}: {}", d.severity, d.code, d.message))
            .collect()
    };
    let range = || json!({"think": {"random": {"min": "${thinkMin}", "max": "${thinkMax}"}}});
    // No unit.
    let found = problems(plan(
        json!({"local": {"default": true, "variables": {"thinkMin": 5, "thinkMax": "10s"}}}),
        vec![range()],
    ));
    assert!(
        found.iter().any(|p| p.contains("think-duration")
            && p.contains("`${thinkMin}` is `5` in profile `local`")
            && p.contains("needs a unit, e.g. 5s")),
        "{found:?}"
    );
    // min above max, in one of two profiles.
    let found = problems(plan(
        json!({"ok": {"default": true, "variables": {"thinkMin": "1s", "thinkMax": "2s"}}, "bad": {"variables": {"thinkMin": "50s", "thinkMax": "25s"}}}),
        vec![range()],
    ));
    assert_eq!(
        found.iter().filter(|p| p.contains("out-of-range")).count(),
        1,
        "{found:?}"
    );
    assert!(
        found
            .iter()
            .any(|p| p.contains("profile `bad`") && p.contains("`${thinkMin}` (`50s`)")),
        "{found:?}"
    );
    // A single variable as a whole pause, and a transaction's delay.
    let found = problems(plan(
        json!({"local": {"variables": {"wait": "soon"}}}),
        vec![
            json!({"think": "${wait}"}),
            json!({"transaction": {"name": "T", "delay": "${wait}", "steps": [{"think": "1s"}]}}),
        ],
    ));
    assert_eq!(
        found
            .iter()
            .filter(|p| p.contains("think-duration") && p.contains("`${wait}` is `soon`"))
            .count(),
        2,
        "{found:?}"
    );
    // Good values, and variables set while the test runs, are not reported.
    let found = problems(plan(
        json!({"local": {"variables": {"thinkMin": "1s", "thinkMax": "2s"}}}),
        vec![range()],
    ));
    assert!(
        found
            .iter()
            .all(|p| !p.contains("think-duration") && !p.contains("out-of-range")),
        "{found:?}"
    );
    let found = problems(plan(
        json!({"local": {"variables": {"thinkMin": "1s", "thinkMax": "2s"}}}),
        vec![json!({"set": {"thinkMin": "5"}}), range()],
    ));
    assert!(
        found
            .iter()
            .all(|p| !p.contains("think-duration") && !p.contains("out-of-range")),
        "{found:?}"
    );
    // A template that is more than one variable is left to the run.
    let found = problems(plan(
        json!({"local": {"variables": {"wait": "5"}}}),
        vec![json!({"think": "${wait}ms"})],
    ));
    assert!(
        found.iter().all(|p| !p.contains("think-duration")),
        "{found:?}"
    );
}

fn id_plan(second: Value) -> Value {
    json!({"version": 3, "name": "Ids", "flows": {"main": {"steps": [
        {"request": {"url": "http://localhost/a", "id": "first"}},
        {"request": second},
        {"request": {"url": "http://localhost/c"}},
    ]}}})
}

/// A request's `id` and its old spelling `rec` mean the same: both link to the recording.
#[test]
fn rec_is_still_read_as_the_id_of_a_request() {
    let at = Path::new("/tmp/ids-plan.json");
    let loaded = from_json(
        at,
        &id_plan(json!({"url": "http://localhost/b", "rec": "second"})),
    );
    assert!(
        loaded.diagnostics.iter().all(|d| d.code == "no-tests"),
        "{:?}",
        loaded.diagnostics
    );
    assert_eq!(loaded.rec_uses(), ["first", "second"]);
    // Written back, a request has `id`.
    let value = serde_json::to_value(loaded.plan.unwrap()).unwrap();
    assert_eq!(
        value["flows"]["main"]["steps"][1]["request"]["id"],
        "second"
    );
    // Both on one request is an error, not a silent pick.
    let both = from_json(
        at,
        &id_plan(json!({"url": "http://localhost/b", "id": "second", "rec": "x"})),
    );
    assert!(both.has_errors(), "{:?}", both.diagnostics);
    // The id is checked like the old rec was.
    let bad = from_json(
        at,
        &id_plan(json!({"url": "http://localhost/b", "id": "not an id"})),
    );
    assert!(
        bad.diagnostics
            .iter()
            .any(|d| d.code == "id" && d.severity == Severity::Error),
        "{:?}",
        bad.diagnostics
    );
}

#[test]
fn two_requests_with_one_id_are_a_warning_naming_both() {
    let loaded = from_json(
        Path::new("/tmp/ids-plan.json"),
        &id_plan(json!({"url": "http://localhost/b", "rec": "first"})),
    );
    let duplicates: Vec<_> = loaded
        .diagnostics
        .iter()
        .filter(|d| d.code == "duplicate-id")
        .collect();
    assert_eq!(duplicates.len(), 1, "{:?}", loaded.diagnostics);
    assert_eq!(duplicates[0].severity, Severity::Warning);
    assert_eq!(duplicates[0].path, "flows.main.steps[1].request.id");
    assert!(
        duplicates[0].message.contains("first")
            && duplicates[0].message.contains("steps.0.request"),
        "{}",
        duplicates[0].message
    );
    assert!(!loaded.has_errors());
}

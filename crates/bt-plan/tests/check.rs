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
    assert!(found[0].1.ends_with("local.headrs"), "{found:?}");
    let message = &check("unknown_key.json").diagnostics[0].message;
    assert!(
        message.contains("unknown key `headrs`") && message.contains("headers"),
        "{message}"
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
fn schema_describes_the_plan() {
    let schema = bt_plan::schema();
    let text = schema.to_string();
    for key in [
        "flows",
        "tests",
        "shared",
        "useHeaders",
        "rampTo",
        "overrides",
        "onError",
        "script",
        "id",
    ] {
        assert!(text.contains(key), "schema lacks {key}");
    }
    // The YAML-era step tree is no part of a plan.
    for gone in ["\"Step\"", "\"transactions\"", "\"forEach\"", "\"steps\""] {
        assert!(!text.contains(gone), "schema has {gone}");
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

/// A plan with these profiles and one flow.
fn profile_plan(profiles: Value) -> Value {
    json!({
        "version": 3, "name": "Files", "profiles": profiles,
        "flows": {"main": bt_plan::json::script_flow(&bt_plan::json::flow_script("await vu.get('/');"))},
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
    assert_eq!(found.len(), 9, "{found:#?}");
}

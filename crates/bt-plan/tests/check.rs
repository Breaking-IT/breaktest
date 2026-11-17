use bt_plan::{Severity, check};
use std::path::{Path, PathBuf};

fn plan(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/plans").join(name)
}

fn codes(name: &str) -> Vec<(&'static str, usize, String)> {
    check(&plan(name)).diagnostics.iter().map(|d| (d.code, d.line, d.path.clone())).collect()
}

#[test]
fn legacy_example_plan_is_clean() {
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/shop/breaktest.yaml");
    let loaded = check(&example);
    let text: Vec<String> = loaded.diagnostics.iter().map(|d| d.to_string()).collect();
    assert!(text.is_empty(), "{}", text.join("\n"));
    assert_eq!(loaded.plan.as_ref().unwrap().shared.transactions.len(), 1);
    assert_eq!(loaded.plan.as_ref().unwrap().shared.headers.keys().collect::<Vec<_>>(), ["api", "json"]);
    assert_eq!(loaded.plan.unwrap().flows.len(), 2);
}

#[test]
fn broken_plan_reports_every_problem_with_its_place() {
    let found = codes("broken.yaml");
    for (code, line) in [
        ("several-default-profiles", 10),
        ("unknown-profile", 13),
        ("flow-override", 15),
        ("no-base-url", 18),
        ("method", 19),
        ("unknown-header-profile", 20),
        ("id", 21),
        ("extract-source", 23),
        ("regex", 23),
        ("variable-name", 24),
        ("empty-assert", 26),
        ("request-target", 28),
        ("missing-file", 31),
        ("template", 33),
        ("out-of-range", 39),
        ("unknown-profile", 40),
        ("unknown-flow", 42),
        ("duplicate-workload-name", 44),
        ("workload", 44),
        ("rate", 45),
        ("workload", 45),
        ("duplicate-workload-name", 46),
    ] {
        assert!(found.iter().any(|(c, l, _)| *c == code && *l == line), "missing {code} at line {line}: {found:?}");
    }
    assert!(check(&plan("broken.yaml")).has_errors());
}

#[test]
fn unknown_key_points_at_the_key() {
    let found = codes("unknown_key.yaml");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((found[0].0, found[0].1), ("schema", 8));
    assert!(found[0].2.ends_with("request.methd"), "{found:?}");
    let message = &check(&plan("unknown_key.yaml")).diagnostics[0].message;
    assert!(message.contains("unknown key `methd`") && message.contains("method"), "{message}");
}

#[test]
fn unknown_step_lists_the_step_kinds() {
    let loaded = check(&plan("unknown_step.yaml"));
    assert_eq!(loaded.diagnostics.len(), 1);
    let d = &loaded.diagnostics[0];
    assert_eq!((d.code, d.line), ("schema", 6));
    assert!(d.message.contains("`reqest`") && d.message.contains("`request`"), "{}", d.message);
}

#[test]
fn yaml_syntax_error_has_a_line() {
    let loaded = check(&plan("bad_yaml.yaml"));
    assert_eq!(loaded.diagnostics.len(), 1);
    assert_eq!(loaded.diagnostics[0].code, "yaml-syntax");
    assert!(loaded.diagnostics[0].line >= 2);
}

#[test]
fn include_cycle_is_reported_once() {
    let found = codes("cycle.yaml");
    assert_eq!(found.iter().filter(|(code, _, _)| *code == "include-cycle").count(), 1, "{found:?}");
}

#[test]
fn unknown_variable_is_a_warning() {
    let loaded = check(&plan("unknown_variable.yaml"));
    let warnings: Vec<_> = loaded.diagnostics.iter().filter(|d| d.code == "unknown-variable").collect();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].severity, Severity::Warning);
    assert!(warnings[0].message.contains("mystery"));
    assert!(!loaded.has_errors());
}

#[test]
fn schema_describes_the_plan() {
    let schema = bt_plan::schema();
    let text = schema.to_string();
    for key in ["flows", "tests", "shared", "transactions", "useHeaders", "rampTo", "overrides", "onError", "id", "rec", "forEach"] {
        assert!(text.contains(key), "schema lacks {key}");
    }
}

/// The schema files editors use must match the model. Regenerate with `bt schema`.
#[test]
fn committed_schemas_are_current() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    for (file, schema) in [("plan.schema.json", bt_plan::schema()), ("fragment.schema.json", bt_plan::fragment_schema()), ("flow.schema.json", bt_plan::flow_schema()), ("headers.schema.json", bt_plan::headers_schema())] {
        let committed: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join(file)).unwrap()).unwrap();
        assert_eq!(committed, schema, "schemas/{file} is out of date");
    }
}

#[test]
fn disabled_steps_round_trip_and_keep_editor_paths() {
    use bt_plan::model::Step;
    let text = "version: 3\nname: Disabled\nflows:\n  main:\n    steps:\n      - enabled: false\n        transaction:\n          name: Paused\n          steps:\n            - include: missing.yaml\n      - think: 1s\n        enabled: true\ntests:\n  run:\n    duration: 1m\n    flows: [{flow: main, loops: 1}]\n";
    let loaded = bt_plan::check_text(std::path::Path::new("/tmp/disabled-plan.yaml"), text);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    let outline = bt_plan::outline::outline(&loaded);
    let flow = outline.iter().find(|n| n.kind == "flow").unwrap();
    let node = &flow.children[0];
    assert!(node.disabled);
    assert_eq!(node.kind, "transaction");
    assert_eq!(node.path, ["flows", "main", "steps", "0", "transaction"]);
    assert_eq!(node.children[0].kind, "include");
    assert!(!flow.children[1].disabled);
    let plan = loaded.plan.unwrap();
    assert!(matches!(plan.flows["main"].steps[0], Step::Disabled(_)));
    let value = serde_json::to_value(&plan).unwrap();
    assert_eq!(value["flows"]["main"]["steps"][0]["enabled"], false);
    assert!(value["flows"]["main"]["steps"][1].get("enabled").is_none());
    let decoded: bt_plan::model::Plan = serde_json::from_value(value).unwrap();
    assert!(matches!(decoded.flows["main"].steps[0], Step::Disabled(_)));
}

#[test]
fn step_metadata_rejects_multiple_elements_unknown_fields_and_invalid_flags() {
    for text in [r#"{"request":{},"think":"1s"}"#, r#"{"request":{},"enabld":false}"#, r#"{"think":"1s","enabled":"false"}"#, r#"{"enabled":false}"#] {
        assert!(serde_json::from_str::<bt_plan::model::Step>(text).is_err(), "accepted {text}");
    }
}

/// A folder with a plan and the files next to it.
fn folder(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bt-check-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (file, contents) in files {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    dir.join("plan.yaml")
}

const PROFILE_FLOW: &str = "flows:\n  main:\n    steps:\n      - request: {path: '/${db.host}/${region}/${name}/${order}', headers: {X-Key: '${key}'}}\ntests:\n  run:\n    duration: 1m\n    flows: [{flow: main, loops: 1}]\n";

#[test]
fn profile_files_define_their_variables() {
    let plan = folder("profile-files", &[
        ("plan.yaml", &format!("version: 3\nname: Files\nprofiles:\n  acceptance:\n    default: true\n    http: {{baseUrl: '${{baseUrl}}'}}\n    variables: {{key: 'k-${{region}}'}}\n    files:\n      - env/acceptance.yaml\n      - env/more.json\n      - env/region.xml\n      - data/users.csv\n      - {{file: data/orders.txt, sharing: user, onEnd: stopUser}}\n{PROFILE_FLOW}")),
        ("env/acceptance.yaml", "baseUrl: https://acc.example.com\ndb:\n  host: db1\n"),
        ("env/more.json", r#"{"timeout": 30}"#),
        ("env/region.xml", "<env><region>eu</region></env>"),
        ("data/users.csv", "name,password\nann,secret\n"),
        ("data/orders.txt", "order\no1\n"),
    ]);
    let loaded = check(&plan);
    let text: Vec<String> = loaded.diagnostics.iter().map(|d| d.to_string()).collect();
    assert!(text.is_empty(), "{}", text.join("\n"));
    // `bt pack` packs what the checker found.
    let mut named: Vec<&str> = loaded.references.iter().map(|r| r.relative.as_str()).collect();
    named.sort_unstable();
    assert_eq!(named, ["data/orders.txt", "data/users.csv", "env/acceptance.yaml", "env/more.json", "env/region.xml"]);
}

#[test]
fn profile_file_problems_point_at_the_entry() {
    let plan = folder("profile-file-problems", &[
        ("plan.yaml", &format!("version: 3\nname: Files\nprofiles:\n  acceptance:\n    default: true\n    http: {{baseUrl: 'http://localhost'}}\n    files:\n      - env/missing.yaml\n      - env/broken.yaml\n      - env/list.json\n      - env/broken.xml\n      - env/notes.txt\n      - {{file: data/missing.csv, sharing: user}}\n      - env/good.yaml\n      - data/users.csv\n  production:\n    http: {{baseUrl: 'http://localhost'}}\n    variables: {{region: us}}\n{PROFILE_FLOW}")),
        ("env/broken.yaml", "a: [\n"),
        ("env/list.json", r#"{"hosts": ["a", "b"]}"#),
        ("env/broken.xml", "<env><a></env>"),
        ("env/notes.txt", "x"),
        ("env/good.yaml", "db: {host: db1}\nkey: k\n"),
        ("data/users.csv", "name,order\nann,o1\n"),
    ]);
    let loaded = check(&plan);
    let found: Vec<(&str, Severity, String, String)> = loaded.diagnostics.iter().map(|d| (d.code, d.severity, d.path.clone(), d.message.clone())).collect();
    for (code, path, words) in [
        ("missing-file", "profiles.acceptance.files[0]", "profile file `env/missing.yaml` does not exist"),
        ("profile-file", "profiles.acceptance.files[1]", "is not valid YAML"),
        ("profile-file", "profiles.acceptance.files[2]", "holds a list at `hosts`"),
        ("profile-file", "profiles.acceptance.files[3]", "is not valid XML"),
        ("profile-file", "profiles.acceptance.files[4]", "is not a `.yaml`"),
        ("missing-file", "profiles.acceptance.files[5].file", "CSV file `data/missing.csv` does not exist"),
    ] {
        assert!(found.iter().any(|(c, s, p, m)| *c == code && *s == Severity::Error && p == path && m.contains(words)), "missing {code} at {path} ({words}): {found:#?}");
    }
    // What a profile's files set counts when profiles are compared.
    let missing: Vec<&String> = found.iter().filter(|(c, ..)| *c == "profile-missing-variable").map(|(.., m)| m).collect();
    assert_eq!(missing.len(), 2, "{found:#?}");
    assert!(missing.iter().any(|m| m.contains("profile `acceptance` does not set `region`")), "{missing:?}");
    assert!(missing.iter().any(|m| m.contains("profile `production` does not set `db.host`, `key`, `name`, `order`")), "{missing:?}");
    // Every variable the flow uses is set by some profile, file or column.
    assert_eq!(found.len(), 8, "{found:#?}");
}

/// A pause that is one `${name}` is checked against every profile that sets the variable.
#[test]
fn think_variables_are_checked_against_the_profiles() {
    let plan = |profiles: &str, steps: &str| format!("version: 3\nname: Think\nprofiles:\n{profiles}flows:\n  main:\n    steps:\n{steps}      - request: {{url: 'http://localhost/'}}\ntests:\n  run:\n    duration: 1m\n    flows: [{{flow: main, loops: 1}}]\n");
    let problems = |text: &str| -> Vec<String> {
        bt_plan::check_text(Path::new("/nowhere/plan.yaml"), text).diagnostics.iter().map(|d| format!("{:?} {}: {}", d.severity, d.code, d.message)).collect()
    };
    let range = "      - think: {random: {min: '${thinkMin}', max: '${thinkMax}'}}\n";
    // No unit.
    let found = problems(&plan("  local:\n    default: true\n    variables: {thinkMin: 5, thinkMax: 10s}\n", range));
    assert!(found.iter().any(|p| p.contains("think-duration") && p.contains("`${thinkMin}` is `5` in profile `local`") && p.contains("needs a unit, e.g. 5s")), "{found:?}");
    // min above max, in one of two profiles.
    let found = problems(&plan("  ok:\n    default: true\n    variables: {thinkMin: 1s, thinkMax: 2s}\n  bad:\n    variables: {thinkMin: 50s, thinkMax: 25s}\n", range));
    assert_eq!(found.iter().filter(|p| p.contains("out-of-range")).count(), 1, "{found:?}");
    assert!(found.iter().any(|p| p.contains("profile `bad`") && p.contains("`${thinkMin}` (`50s`)")), "{found:?}");
    // A single variable as a whole pause, and a transaction's delay.
    let found = problems(&plan("  local:\n    variables: {wait: soon}\n", "      - think: '${wait}'\n      - transaction: {name: T, delay: '${wait}', steps: [{think: 1s}]}\n"));
    assert_eq!(found.iter().filter(|p| p.contains("think-duration") && p.contains("`${wait}` is `soon`")).count(), 2, "{found:?}");
    // Good values, and variables set while the test runs, are not reported.
    let found = problems(&plan("  local:\n    variables: {thinkMin: 1s, thinkMax: 2s}\n", range));
    assert!(found.iter().all(|p| !p.contains("think-duration") && !p.contains("out-of-range")), "{found:?}");
    let runtime = format!("      - set: {{thinkMin: '5'}}\n{range}");
    let found = problems(&plan("  local:\n    variables: {thinkMin: 1s, thinkMax: 2s}\n", &runtime));
    assert!(found.iter().all(|p| !p.contains("think-duration") && !p.contains("out-of-range")), "{found:?}");
    // A template that is more than one variable is left to the run.
    let found = problems(&plan("  local:\n    variables: {wait: '5'}\n", "      - think: '${wait}ms'\n"));
    assert!(found.iter().all(|p| !p.contains("think-duration")), "{found:?}");
}

const ID_PLAN: &str = "version: 3\nname: Ids\nflows:\n  main:\n    steps:\n      - request: {url: 'http://localhost/a', id: first}\n      - request: {url: 'http://localhost/b', rec: second}\n      - request: {url: 'http://localhost/c'}\n";

/// A request's `id` and its old spelling `rec` mean the same: both link to the recording.
#[test]
fn rec_is_still_read_as_the_id_of_a_request() {
    let loaded = bt_plan::check_text(Path::new("/tmp/ids-plan.yaml"), ID_PLAN);
    assert!(loaded.diagnostics.iter().all(|d| d.code == "no-tests"), "{:?}", loaded.diagnostics);
    assert_eq!(loaded.rec_uses(), ["first", "second"]);
    // Written back, a request has `id`.
    assert!(bt_plan::write::yaml(&serde_json::to_value(&loaded.plan.unwrap()).unwrap()).contains("id: second"));
    // Both on one request is an error, not a silent pick.
    let both = bt_plan::check_text(Path::new("/tmp/ids-plan.yaml"), &ID_PLAN.replace("id: first", "id: first, rec: x"));
    assert!(both.has_errors(), "{:?}", both.diagnostics);
    // The id is checked like the old rec was.
    let bad = bt_plan::check_text(Path::new("/tmp/ids-plan.yaml"), &ID_PLAN.replace("id: first", "id: 'not an id'"));
    assert!(bad.diagnostics.iter().any(|d| d.code == "id" && d.severity == Severity::Error), "{:?}", bad.diagnostics);
}

#[test]
fn two_requests_with_one_id_are_a_warning_naming_both() {
    let text = ID_PLAN.replace("rec: second", "rec: first");
    let loaded = bt_plan::check_text(Path::new("/tmp/ids-plan.yaml"), &text);
    let duplicates: Vec<_> = loaded.diagnostics.iter().filter(|d| d.code == "duplicate-id").collect();
    assert_eq!(duplicates.len(), 1, "{:?}", loaded.diagnostics);
    assert_eq!(duplicates[0].severity, Severity::Warning);
    assert_eq!(duplicates[0].line, 7);
    assert!(duplicates[0].message.contains("first") && duplicates[0].message.contains("steps.0.request"), "{}", duplicates[0].message);
    assert!(!loaded.has_errors());
}

#[test]
fn a_think_step_in_the_outline_shows_its_duration_or_average() {
    fn details(steps: &str) -> Vec<String> {
        let dir = std::env::temp_dir().join(format!("bt-think-outline-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let text = format!("version: 3\nname: T\nprofiles:\n  p: {{default: true, http: {{baseUrl: 'http://x'}}, variables: {{a: 1s}}}}\nflows:\n  f:\n    name: F\n    steps:\n{steps}tests:\n  t: {{duration: 1s, flows: [{{flow: f}}]}}\n");
        let loaded = bt_plan::check_text(&dir.join("plan.yaml"), &text);
        fn collect(nodes: &[bt_plan::outline::Node], out: &mut Vec<String>) {
            for n in nodes {
                if n.kind == "think" { out.push(format!("{} {}", n.label, n.detail)); }
                collect(&n.children, out);
            }
        }
        let mut out = Vec::new();
        collect(&bt_plan::outline::outline(&loaded), &mut out);
        out
    }
    let found = details("      - think: 5s\n      - think: {fixed: 750ms}\n      - think: {random: {min: 10s, max: 20s}}\n      - think: {gaussian: {min: 1s, max: 2s}}\n      - think: '${a}'\n      - think: {random: {min: '${a}', max: 2s}}\n");
    assert_eq!(found, ["Think 5s", "Think 750ms", "Think ~15s", "Think ~1500ms", "Think ${a}", "Think random"]);
}

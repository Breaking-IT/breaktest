use bt_plan::{Severity, check};
use std::path::{Path, PathBuf};

fn plan(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/plans").join(name)
}

fn codes(name: &str) -> Vec<(&'static str, usize, String)> {
    check(&plan(name)).diagnostics.iter().map(|d| (d.code, d.line, d.path.clone())).collect()
}

#[test]
fn example_plan_is_clean() {
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/shop/shop.yaml");
    let loaded = check(&example);
    let text: Vec<String> = loaded.diagnostics.iter().map(|d| d.to_string()).collect();
    assert!(text.is_empty(), "{}", text.join("\n"));
    assert_eq!(loaded.fragments.len(), 1);
    assert_eq!(loaded.plan.unwrap().flows.len(), 2);
}

#[test]
fn broken_plan_reports_every_problem_with_its_place() {
    let found = codes("broken.yaml");
    for (code, line) in [
        ("several-default-profiles", 11),
        ("no-base-url", 16),
        ("method", 17),
        ("unknown-header-profile", 18),
        ("extract-source", 20),
        ("regex", 20),
        ("variable-name", 21),
        ("empty-assert", 23),
        ("request-target", 25),
        ("missing-file", 28),
        ("template", 30),
        ("unknown-flow", 37),
        ("duplicate-workload-name", 39),
        ("rate", 40),
        ("unknown-profile", 41),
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
    for key in ["flows", "scenarios", "headerProfiles", "useHeaders", "rampUp", "forEach"] {
        assert!(text.contains(key), "schema lacks {key}");
    }
}

/// The schema files editors use must match the model. Regenerate with `bt schema`.
#[test]
fn committed_schemas_are_current() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    for (file, schema) in [("plan.schema.json", bt_plan::schema()), ("fragment.schema.json", bt_plan::fragment_schema())] {
        let committed: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join(file)).unwrap()).unwrap();
        assert_eq!(committed, schema, "schemas/{file} is out of date");
    }
}

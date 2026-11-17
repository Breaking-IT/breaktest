//! What `bt` opens: a TypeScript project, or a packed one. A plan in the old text format, or
//! a folder of one, is refused with a message that says what to use instead.

use std::path::PathBuf;

fn scratch(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bt-project-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (file, text) in files {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

fn only_error(loaded: &bt_plan::Loaded) -> (&'static str, String) {
    assert!(loaded.plan.is_none());
    assert_eq!(loaded.diagnostics.len(), 1, "{:?}", loaded.diagnostics);
    let d = &loaded.diagnostics[0];
    assert_eq!(d.severity, bt_plan::Severity::Error);
    (d.code, d.message.clone())
}

#[test]
fn a_plan_file_of_the_old_format_is_refused() {
    let dir = scratch("old-file", &[("plan.yaml", "version: 3\nname: Old\n"), ("other.YML", "version: 3\n")]);
    for file in ["plan.yaml", "other.YML", "never-written.yaml"] {
        let (code, message) = only_error(&bt_plan::check(&dir.join(file)));
        assert_eq!(code, "unsupported-format");
        assert!(message.ends_with(bt_plan::load::UNSUPPORTED), "{message}");
        assert!(message.contains(file), "{message}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_project_folder_of_the_old_format_is_refused() {
    let dir = scratch("old-folder", &[("breaktest.yaml", "version: 3\nname: Old\ninclude: [flows/]\n"), ("flows/main.yaml", "steps: []\n")]);
    let (code, message) = only_error(&bt_plan::check(&dir));
    assert_eq!(code, "unsupported-format");
    assert!(message.contains("YAML plans are no longer supported") && message.contains("breaktest.config.ts"), "{message}");
    assert!(bt_plan::load::refuse_legacy(&dir).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_typescript_manifest_wins_over_an_old_one_in_the_same_folder() {
    let dir = scratch("both", &[("breaktest.yaml", "version: 3\n"), (bt_plan::typescript::MANIFEST, "export default {};\n")]);
    assert!(!bt_plan::load::is_legacy(&dir));
    let loaded = bt_plan::load(&dir);
    assert!(loaded.diagnostics.iter().all(|d| d.code != "unsupported-format"), "{:?}", loaded.diagnostics);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_folder_without_a_project_says_what_it_needs() {
    let dir = scratch("empty", &[("notes.txt", "x")]);
    let (code, message) = only_error(&bt_plan::check(&dir));
    assert_eq!(code, "not-a-project");
    assert!(message.contains("has no breaktest.config.ts"), "{message}");
    let (code, message) = only_error(&bt_plan::check(&dir.join("notes.txt")));
    assert_eq!(code, "not-a-project");
    assert!(message.contains("is not a TypeScript project"), "{message}");
    std::fs::remove_dir_all(dir).unwrap();
}

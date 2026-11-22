//! What `bt` opens: a TypeScript project, or a packed one. Anything else says what it needs.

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
fn a_folder_without_a_project_says_what_it_needs() {
    let dir = scratch(
        "empty",
        &[("notes.txt", "x"), ("breaktest.yaml", "name: Old\n")],
    );
    let (code, message) = only_error(&bt_plan::check(&dir));
    assert_eq!(code, "not-a-project");
    assert!(message.contains("has no breaktest.config.ts"), "{message}");
    let (code, message) = only_error(&bt_plan::check(&dir.join("notes.txt")));
    assert_eq!(code, "not-a-project");
    assert!(message.contains("is not a TypeScript project"), "{message}");
    let (code, message) = only_error(&bt_plan::check(&dir.join("breaktest.yaml")));
    assert_eq!(code, "not-a-project");
    assert!(message.contains("is not a TypeScript project"), "{message}");
    std::fs::remove_dir_all(dir).unwrap();
}

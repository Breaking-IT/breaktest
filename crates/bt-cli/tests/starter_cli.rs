//! `bt init` writes Studio's starter project, which then checks clean.
use std::{fs, path::Path, process::Command};

/// `bt` with no terminal on standard input, as scripts and IDE tasks run it.
fn bt(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_bt"))
        .args(args)
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

fn assert_ok(output: &std::process::Output) {
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn init_creates_a_checked_project_in_a_new_folder_and_never_overwrites_one() {
    let dir = tempfile::tempdir().unwrap();
    assert_ok(&bt(dir.path(), &["init", "My Shop"]));
    let project = dir.path().join("My Shop");
    for file in [
        "breaktest.config.ts",
        "flows/main.ts",
        "breaktest.d.ts",
        "tsconfig.json",
    ] {
        assert!(project.join(file).is_file(), "{file}");
    }
    let config = fs::read_to_string(project.join("breaktest.config.ts")).unwrap();
    assert!(config.contains("name: \"My Shop\""), "{config}");
    assert_ok(&bt(dir.path(), &["check", "My Shop", "--strict"]));

    let again = bt(dir.path(), &["init", "My Shop", "--yes"]);
    assert!(!again.status.success());
    assert!(String::from_utf8_lossy(&again.stderr).contains("already holds a project"));
    assert_eq!(
        fs::read_to_string(project.join("breaktest.config.ts")).unwrap(),
        config
    );

    let output = bt(dir.path(), &["init", "a/b/api", "--format", "json"]);
    assert_ok(&output);
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["name"], "api");
    assert!(dir.path().join("a/b/api/flows/main.ts").is_file());
}

#[test]
fn init_names_the_current_folder_and_asks_before_writing_beside_other_files() {
    let dir = tempfile::tempdir().unwrap();
    let empty = dir.path().join("checkout-api");
    fs::create_dir(&empty).unwrap();
    assert_ok(&bt(&empty, &["init"]));
    let config = fs::read_to_string(empty.join("breaktest.config.ts")).unwrap();
    assert!(config.contains("name: \"checkout-api\""), "{config}");
    assert_ok(&bt(&empty, &["check", "."]));

    // Without a terminal to ask on, a folder with files needs --yes.
    let repo = dir.path().join("repo");
    fs::create_dir(&repo).unwrap();
    fs::write(repo.join("README.md"), "mine").unwrap();
    let refused = bt(&repo, &["init"]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--yes"));
    assert_eq!(fs::read_dir(&repo).unwrap().count(), 1);

    assert_ok(&bt(&repo, &["init", "--yes", "--name", "Other API"]));
    let config = fs::read_to_string(repo.join("breaktest.config.ts")).unwrap();
    assert!(config.contains("name: \"Other API\""), "{config}");
    assert_eq!(fs::read_to_string(repo.join("README.md")).unwrap(), "mine");
}

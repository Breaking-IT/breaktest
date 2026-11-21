//! The imports Studio offers, through the CLI: HAR, curl and JMX become TypeScript projects that
//! `bt check` accepts without contacting a server.
use std::{
    path::Path,
    process::{Command, Output},
};

fn bt(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bt"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

fn ok(output: &Output) {
    assert!(
        output.status.success(),
        "{} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn har_curl_and_jmx_imports_make_projects_that_check_passes() {
    let dir = std::env::temp_dir().join(format!("bt-cli-ts-import-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let entry = |second: u32, url: &str| {
        serde_json::json!({
            "startedDateTime": format!("2026-11-10T10:00:{second:02}.000Z"), "time": 50.0, "serverIPAddress": "10.0.0.1",
            "request": {"method": "GET", "url": url, "headers": [{"name": "Accept", "value": "application/json"}]},
            "response": {"status": 200, "headers": [{"name": "Content-Type", "value": "application/json"}], "content": {"mimeType": "application/json", "text": "{}"}},
        })
    };
    let har = serde_json::json!({"log": {"entries": [entry(0, "https://shop.example.com/api/home"), entry(1, "https://shop.example.com/api/products")]}});
    std::fs::write(dir.join("shop.har"), har.to_string()).unwrap();

    ok(&bt(
        &dir,
        &["import-har", "shop.har", "--out", "har/breaktest.config.ts"],
    ));
    assert!(
        dir.join("har/recorded").is_dir() && dir.join("har/flows/shop.ts").is_file(),
        "the flow is a module, the recordings are in the project's recorded/"
    );
    ok(&bt(&dir, &["check", "har"]));
    // Without --out: a new folder beside the HAR file, laid out the same way.
    ok(&bt(&dir, &["import-har", "shop.har"]));
    assert!(
        dir.join("shop-plan/flows/shop.ts").is_file() && dir.join("shop-plan/recorded").is_dir()
    );
    ok(&bt(&dir, &["check", "shop-plan"]));
    // A plan file is not a project folder.
    assert!(
        !bt(&dir, &["import-har", "shop.har", "--out", "shop.ts"])
            .status
            .success()
    );
    assert!(!dir.join("shop.ts").exists());

    ok(&bt(
        &dir,
        &[
            "import-curl",
            "--out",
            "api",
            "--name",
            "api",
            "curl https://api.example.com/items -H 'accept: application/json'",
        ],
    ));
    assert!(dir.join("api/flows/api.ts").is_file());
    ok(&bt(&dir, &["check", "api"]));
    // And into that project as another flow.
    ok(&bt(
        &dir,
        &[
            "import-curl",
            "--into",
            "api",
            "--flow",
            "more",
            "curl https://api.example.com/more",
        ],
    ));
    assert!(dir.join("api/flows/more.ts").is_file());
    ok(&bt(&dir, &["check", "api"]));

    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../bt-import/tests/fixtures");
    std::fs::copy(fixtures.join("extractors.jmx"), dir.join("shop.jmx")).unwrap();
    ok(&bt(&dir, &["import-jmx", "shop.jmx"]));
    assert!(dir.join("shop/breaktest.config.ts").is_file());
    ok(&bt(&dir, &["check", "shop"]));
    std::fs::remove_dir_all(dir).unwrap();
}

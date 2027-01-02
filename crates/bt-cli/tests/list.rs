//! Discovery must use the same flow identifiers as validation, including exports
//! that aren't part of a load test.
use bt_test_support::{HttpServer, TestDir};
use serde_json::{Value, json};
use std::process::{Command, Output};

fn bt(dir: &TestDir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bt"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn success(dir: &TestDir, args: &[&str]) -> String {
    let output = bt(dir, args);
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn listed_ids_work_from_the_current_directory_and_an_archive() {
    let server = HttpServer::ok();
    let dir = TestDir::new("cli-list");
    std::fs::create_dir(dir.join("flows")).unwrap();
    std::fs::write(
        dir.join("flows/shop.ts"),
        r#"import { flow, env } from 'breaktest';
export default flow({name: env('LABEL', 'Browse')}, async vu => { await vu.get('/'); });
export const other = flow({name: 'Not in a test'}, async vu => { await vu.get('/other'); });
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("breaktest.config.ts"),
        format!(
            r#"import {{ defineProject }} from 'breaktest';
import browse from './flows/shop';
export default defineProject({{
  name: 'Shop',
  profiles: {{ local: {{ http: {{ baseUrl: 'http://{}' }} }} }},
  tests: {{ smoke: {{ duration: '5s', flows: [{{ flow: browse, loops: 1 }}] }} }}
}});
"#,
            server.address()
        ),
    )
    .unwrap();
    let text = success(&dir, &["list"]);
    assert!(
        text.contains("flows/shop.ts#default") && text.contains("Browse") && text.contains("smoke"),
        "{text}"
    );
    let listing: Value =
        serde_json::from_str(&success(&dir, &["list", "--format", "json"])).unwrap();
    assert_eq!(
        listing["tests"][0]["flows"],
        json!(["flows/shop.ts#default"])
    );
    assert_eq!(listing["flows"].as_array().unwrap().len(), 2);
    let id = listing["flows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "Not in a test")
        .unwrap()["id"]
        .as_str()
        .unwrap();
    assert_eq!(id, "flows/shop.ts#other");
    let test = listing["tests"][0]["name"].as_str().unwrap();
    success(&dir, &["check"]);
    success(&dir, &["validate"]);
    success(&dir, &["validate", "--flow", id]);
    success(&dir, &["validate", "--flow", "Not in a test"]);
    let duplicate = bt(
        &dir,
        &[
            "validate",
            "--flow",
            "Not in a test",
            "--param",
            "LABEL=Not in a test",
        ],
    );
    assert!(!duplicate.status.success());
    let error = String::from_utf8_lossy(&duplicate.stderr);
    assert!(
        error.contains("ambiguous")
            && error.contains("flows/shop.ts#default")
            && error.contains(id),
        "{error}"
    );
    success(
        &dir,
        &["validate", "--flow", id, "--param", "LABEL=Not in a test"],
    );
    success(&dir, &["validate", "--test", test]);
    success(&dir, &["run", "--test", test, "--quiet", "--no-db"]);
    success(&dir, &["pack", "-o", "shop.btz"]);
    let archive: Value =
        serde_json::from_str(&success(&dir, &["--format", "json", "list", "shop.btz"])).unwrap();
    assert_eq!(archive, listing);
    success(&dir, &["validate", "shop.btz", "--flow", "Browse"]);
    let bad = bt(&dir, &["validate", "--flow", "missing"]);
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("bt list flows"));
}

#[test]
fn filtered_lists_read_parameters_without_running_flows_or_requiring_secrets() {
    let dir = TestDir::new("cli-list-filter");
    std::fs::create_dir(dir.join("site")).unwrap();
    std::fs::write(dir.join("site/breaktest.config.ts"), r#"import { flow, env, defineProject } from 'breaktest';
export const login = flow({name: env('LABEL', 'Login')}, async vu => { throw new Error('must not run'); });
export default defineProject({ name: 'Site', secrets: ['PASSWORD'], tests: {} });
"#).unwrap();
    std::fs::write(dir.join("params.json"), r#"{"LABEL":"From file"}"#).unwrap();
    let flows: Value = serde_json::from_str(&success(
        &dir,
        &[
            "list",
            "flows",
            "site",
            "--param-file",
            "params.json",
            "--param",
            "LABEL=Sign in",
            "--format",
            "json",
        ],
    ))
    .unwrap();
    assert_eq!(
        flows["flows"],
        json!([{"id":"breaktest.config.ts#login","name":"Sign in"}])
    );
    assert!(flows.get("tests").is_none());
    let tests: Value = serde_json::from_str(&success(
        &dir,
        &[
            "--format",
            "json",
            "list",
            "tests",
            "site/breaktest.config.ts",
        ],
    ))
    .unwrap();
    assert_eq!(tests["tests"], json!([]));
    assert!(tests.get("flows").is_none());
    assert!(success(&dir, &["list", "tests", "site"]).contains("No tests defined"));
    let bad = bt(&dir, &["list"]);
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("breaktest.config.ts"));
}

#[test]
fn human_output_names_the_test_and_each_flow_in_execution_order() {
    let dir = TestDir::new("cli-flow-names");
    std::fs::write(
        dir.join("breaktest.config.ts"),
        r#"import { defineProject, flow } from 'breaktest';
export const pre = flow({ name: 'Sign in' }, async vu => {});
export const buy = flow({ name: 'Purchase' }, async vu => {});
export const post = flow({ name: 'Sign out' }, async vu => {});
export default defineProject({ name: 'Shop', tests: {
  smoke: { duration: '1s', setup: [pre], teardown: [post], flows: [{ flow: buy, name: 'Shoppers', loops: 1 }] }
} });
"#,
    )
    .unwrap();
    let listing = success(&dir, &["list", "tests"]);
    assert!(
        listing.contains("Sign in (setup), Purchase, Sign out (teardown)"),
        "{listing}"
    );
    let validation = success(&dir, &["validate", "--test", "smoke"]);
    assert!(validation.contains("Test `smoke`"), "{validation}");
    let run = bt(&dir, &["run", "--test", "smoke", "--no-db"]);
    let banner = String::from_utf8(run.stderr).unwrap();
    assert!(run.status.success(), "{banner}");
    assert!(banner.contains("Shoppers (Purchase)"), "{banner}");
    for text in [listing, validation, banner] {
        for name in ["smoke", "Sign in", "Purchase", "Sign out"] {
            assert!(text.contains(name), "{text}");
        }
        assert!(!text.contains("breaktest.config.ts#"), "{text}");
    }
}

#[test]
fn a_folder_limits_the_listing() {
    let dir = TestDir::new("cli-list-folder");
    std::fs::create_dir_all(dir.join("flows/checkout-benchmark/eu")).unwrap();
    for (file, name) in [
        ("login", "Login"),
        ("checkout-benchmark/guest", "Guest"),
        ("checkout-benchmark/eu/vat", "VAT"),
    ] {
        std::fs::write(
            dir.join(format!("flows/{file}.ts")),
            format!("import {{ flow }} from 'breaktest';\nexport default flow({{name: '{name}'}}, async vu => {{ await vu.get('/'); }});\n"),
        )
        .unwrap();
    }
    let config = |folder: &str| {
        std::fs::write(
            dir.join("breaktest.config.ts"),
            format!(
                "import {{ defineProject }} from 'breaktest';
import login from './flows/login';
import guest from './flows/checkout-benchmark/guest';
import './flows/checkout-benchmark/eu/vat';
export default defineProject({{
  profiles: {{ local: {{ folder: 'Checkout benchmark', http: {{ baseUrl: 'http://127.0.0.1:1' }} }} }},
  tests: {{
    smoke: {{ duration: '5s', flows: [{{ flow: login, loops: 1 }}] }},
    peak: {{ folder: '{folder}', duration: '5s', flows: [{{ flow: guest, loops: 1 }}] }},
  }},
}});
"
            ),
        )
        .unwrap();
    };
    config("Checkout benchmark/Peak");
    let all = success(&dir, &["list", "tests"]);
    assert!(
        all.contains("Folder") && all.contains("Checkout benchmark/Peak"),
        "{all}"
    );
    let listing: Value = serde_json::from_str(&success(
        &dir,
        &["list", "--folder", "checkout benchmark", "--format", "json"],
    ))
    .unwrap();
    assert_eq!(listing["tests"].as_array().unwrap().len(), 1);
    assert_eq!(listing["tests"][0]["name"], "peak");
    assert_eq!(listing["tests"][0]["folder"], "Checkout benchmark/Peak");
    let mut folders: Vec<_> = listing["flows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|flow| flow["folder"].as_str().unwrap())
        .collect();
    folders.sort();
    assert_eq!(folders, ["checkout-benchmark", "checkout-benchmark/eu"]);
    let only = success(
        &dir,
        &["list", "flows", "--folder", "Checkout benchmark/EU"],
    );
    assert!(only.contains("VAT") && !only.contains("Guest"), "{only}");
    let missing = bt(&dir, &["list", "--folder", "Search"]);
    assert!(!missing.status.success());
    let error = String::from_utf8_lossy(&missing.stderr);
    assert!(error.contains("Checkout benchmark/Peak"), "{error}");
    config("Checkout//Peak");
    let wrong = bt(&dir, &["check"]);
    assert!(!wrong.status.success());
}

use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "bt-codegen-ts-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[test]
fn emitted_large_recording_prepares_resolves_and_preserves_workload() {
    let requests: Vec<Value> = (0..300)
        .map(|i| json!({"request": {"path": format!("/item/{i}"), "id": format!("r{i}"), "assert": [{"status": 200}]}}))
        .collect();
    let source = json!({
        "version": 3,
        "name": "Recorded",
        "profiles": {"local": {"http": {"baseUrl": "http://localhost:8080"}}},
        "flows": {"browse": {"name": "Browse", "steps": [{"transaction": {"name": "Recorded page", "steps": requests}}]}},
        "tests": {"smoke": {"duration": "30s", "profile": "local", "flows": [{"flow": "browse", "loops": 1}]}},
    });
    let output = bt_codegen::emit(&bt_codegen::ir::decode(&source).unwrap()).unwrap();
    assert_eq!(output.matches("vu.get(").count(), 300);
    let folder = Folder::new();
    let path = folder.0.join("breaktest.config.ts");
    std::fs::write(&path, output).unwrap();
    let project = bt_plan::typescript::prepare(&path).unwrap();
    let script = format!(
        "process.stdout.write(eval({}));",
        serde_json::to_string(&project.evaluation_script()).unwrap()
    );
    let result = std::process::Command::new("node")
        .arg("-e")
        .arg(script)
        .output()
        .expect("Node is used by this test only");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let loaded = project
        .resolve(&String::from_utf8(result.stdout).unwrap())
        .unwrap();
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    let plan = loaded.plan.unwrap();
    assert_eq!(plan.tests["smoke"].flows[0].loops, Some(1));
    assert_eq!(plan.flows.len(), 1);
}
#[test]
fn inline_after_and_lifecycle_emit_structured_callbacks() {
    let source = json!({"version": 3, "name": "X", "flows": {"x": {
        "setup": [{"request": {"path": "/setup"}}],
        "teardown": [{"request": {"path": "/cleanup"}}],
        "steps": [{"request": {"path": "/", "after": [{"script": {"inline": r#"response.ok = false; response.message = "bad cart"; vars.set("cart", response.json().id);"#}}]}}],
    }}});
    let output = bt_codegen::emit(&bt_codegen::ir::decode(&source).unwrap()).unwrap();
    assert!(output.contains("setup: async (vu)"));
    assert!(output.contains("teardown: async (vu)"));
    assert!(output.contains("after(received, sample)"));
    assert!(output.contains("sample.fail(message)"));
    let folder = Folder::new();
    let path = folder.0.join("flow.ts");
    std::fs::write(&path, output).unwrap();
    assert!(bt_plan::typescript::prepare(&path).is_ok());
}
#[test]
fn force_success_is_never_written_as_a_passing_hook() {
    let source = json!({"version": 3, "name": "X", "flows": {"x": {"steps": [{"request": {"path": "/", "after": [{"script": {"inline": "response.ok = true;"}}]}}]}}});
    let emitted = bt_codegen::emit_project(
        &bt_codegen::ir::decode(&source).unwrap(),
        &Default::default(),
    )
    .unwrap();
    // `sample.fail` cannot clear a failure: the script is a TODO with its code, not a hook.
    assert!(
        emitted
            .source
            .contains("// TODO(bt import): translate this script"),
        "{}",
        emitted.source
    );
    assert!(
        emitted.source.contains("//     response.ok = true;"),
        "{}",
        emitted.source
    );
    assert!(
        !emitted.source.contains("after(received"),
        "{}",
        emitted.source
    );
    assert_eq!(emitted.manual.len(), 1);
    assert_eq!(emitted.manual[0].status, bt_codegen::Status::Todo);
}

#[test]
fn shaped_think_uses_native_seeded_sleep() {
    let source = json!({"version": 3, "name": "Delays", "flows": {"main": {"steps": [
        {"think": {"random": {"min": "1ms", "max": "2ms"}}},
        {"think": {"gaussian": {"min": "3ms", "max": "4ms"}}},
    ]}}});
    let output = bt_codegen::emit(&bt_codegen::ir::decode(&source).unwrap()).unwrap();
    assert!(output.contains("await vu.sleep({ random"));
    assert!(output.contains("await vu.sleep({ gaussian"));
    assert!(!output.contains("Math.random"));
    let folder = Folder::new();
    let path = folder.0.join("flow.ts");
    std::fs::write(&path, output).unwrap();
    assert!(bt_plan::typescript::prepare(&path).is_ok());
}

#[test]
fn extracted_values_are_read_from_vu_vars_without_after() {
    let source = json!({"version": 3, "name": "Vars", "flows": {"main": {"steps": [
        {"request": {"path": "/login", "extract": {"csrf": {"regex": r"csrf=(\w+)"}, "session-id": {"from": "headers", "regex": r"sid=(\w+)"}}}},
        {"request": {"path": "/account/${csrf}", "headers": {"x-session": "${session-id}"}, "query": {"token": "${csrf}"}}},
    ]}}});
    let output = bt_codegen::emit(&bt_codegen::ir::decode(&source).unwrap()).unwrap();
    assert!(!output.contains("after("), "{output}");
    assert!(!output.contains("state"), "{output}");
    assert!(
        output.contains(r#"vu.get(`/account/${vu.vars.csrf}`"#),
        "{output}"
    );
    assert!(
        output.contains(r#""x-session": vu.vars["session-id"] }"#),
        "{output}"
    );
    assert!(output.contains(r#"token: vu.vars.csrf }"#), "{output}");
    assert!(
        !output.contains("??") && !output.contains("String("),
        "{output}"
    );
    let folder = Folder::new();
    let path = folder.0.join("flow.ts");
    std::fs::write(&path, output).unwrap();
    assert!(bt_plan::typescript::prepare(&path).is_ok());
}
#[test]
fn plans_with_scripts_keep_their_vars_through_a_shim_over_vu_vars() {
    let source = json!({"version": 3, "name": "Scripted", "flows": {"main": {"steps": [
        {"request": {"path": "/login", "extract": {"csrf": {"regex": r"csrf=(\w+)"}}}},
        {"script": {"inline": r#"vars.set("seen", "1");"#}},
        {"request": {"path": "/account/${csrf}"}},
    ]}}});
    let output = bt_codegen::emit(&bt_codegen::ir::decode(&source).unwrap()).unwrap();
    // The script's `vars` reads and writes `vu.vars`; the flow reads `vu.vars` as anywhere else.
    assert!(
        output.contains("const vars = { get: (key: string): any => vu.vars[key], set: put, put,"),
        "{output}"
    );
    // Nothing reaches for engine globals, which flows do not have.
    assert!(!output.contains("globalThis"), "{output}");
    assert!(output.contains(r#"vars.set("seen", "1");"#), "{output}");
    assert!(
        output.contains(r#"vu.get(`/account/${vu.vars.csrf}`)"#),
        "{output}"
    );
    assert!(
        !output.contains("vu.state") && !output.contains("response.extracted"),
        "{output}"
    );
    let folder = Folder::new();
    let path = folder.0.join("flow.ts");
    std::fs::write(&path, output).unwrap();
    assert!(bt_plan::typescript::prepare(&path).is_ok());
}
/// Studio's new-project starter (`apps/studio/src/lib/new-project.ts`) is written the way the
/// emitter writes the same plan.
#[test]
fn the_studio_starter_project_is_what_the_emitter_writes_for_the_same_plan() {
    let plan = json!({
        "version": 3,
        "name": "shop",
        "profiles": {"local": {"default": true, "http": {"baseUrl": "http://localhost"}}},
        "flows": {"main": {"name": "Main", "steps": [{"request": {"path": "/"}}]}},
        "tests": {"load": {"duration": "1m", "flows": [{"flow": "main", "loops": 1}]}},
    });
    assert_eq!(
        bt_codegen::emit(&bt_codegen::ir::decode(&plan).unwrap()).unwrap(),
        "import { defineProject, flow } from \"breaktest\";\n\nexport const main = flow({ name: \"Main\" }, async (vu) => {\n    await vu.get(\"/\");\n});\n\nexport default defineProject({\n    name: \"shop\",\n    profiles: { local: { default: true, http: { baseUrl: \"http://localhost\" } } },\n    tests: { load: { duration: \"1m\", flows: [{ flow: main, loops: 1 }] } },\n});\n"
    );
}

#[test]
fn a_flow_module_has_the_flow_and_what_it_uses_and_no_project() {
    let source = json!({
        "version": 3,
        "name": "Shop",
        "profiles": {"local": {"default": true, "http": {"baseUrl": "http://localhost"}}},
        "shared": {
            "headers": {"recorded-common": {"accept": "application/json"}},
            "transactions": {"login": {"steps": [{"request": {"path": "/login", "id": "login-1", "useHeaders": ["recorded-common"]}}]}},
        },
        "flows": {"recorded-shop": {"name": "Recorded shop", "steps": [
            {"call": "login"},
            {"request": {"path": "/cart", "id": "cart-1", "useHeaders": ["recorded-common"]}},
        ]}},
        "tests": {"load": {"duration": "1m", "flows": [{"flow": "recorded-shop", "loops": 1}]}},
    });
    // The project's `shop` is taken: the module's names are its own and need not avoid it.
    let module =
        bt_codegen::flow_module(&bt_codegen::ir::decode(&source).unwrap(), "shop").unwrap();
    assert!(module.starts_with("import { flow, type VU } from \"breaktest\";\n\n// Headers the recorded requests share.\nconst recordedCommon = { \"accept\": \"application/json\" };\n\nasync function login(vu: VU) {\n"), "{module}");
    assert!(module.contains("\nexport const shop = flow({ name: \"Recorded shop\" }, async (vu) => {\n    await login(vu);\n"), "{module}");
    assert!(
        !module.contains("defineProject") && !module.contains("export default"),
        "{module}"
    );
    // Without shared transactions `VU` is not imported.
    let plain = bt_codegen::flow_module(&bt_codegen::ir::decode(&json!({"version": 3, "name": "A", "flows": {"a": {"steps": [{"request": {"path": "/"}}]}}})).unwrap(), "a").unwrap();
    assert!(
        plain.starts_with("import { flow } from \"breaktest\";\n"),
        "{plain}"
    );
    let mut two = source.clone();
    two["flows"]["other"] = json!({"steps": [{"request": {"path": "/x"}}]});
    assert!(
        bt_codegen::flow_module(&bt_codegen::ir::decode(&two).unwrap(), "x").is_err(),
        "one flow per module"
    );

    // Imported from a project's configuration, the loader reads it without diagnostics.
    let folder = Folder::new();
    std::fs::create_dir_all(folder.0.join("flows")).unwrap();
    std::fs::write(folder.0.join("flows/recorded-shop.ts"), &module).unwrap();
    let config = folder.0.join("breaktest.config.ts");
    std::fs::write(&config, "import { defineProject } from \"breaktest\";\nimport { shop } from \"./flows/recorded-shop\";\n\nexport default defineProject({\n    profiles: { local: { default: true, http: { baseUrl: \"http://localhost\" } } },\n    tests: { load: { duration: \"1m\", flows: [{ flow: shop, loops: 1 }] } },\n});\n").unwrap();
    let project = bt_plan::typescript::prepare(&config).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(project.files.len(), 2);
    let loaded = project.static_loaded();
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    assert_eq!(project.recording_uses().ids, ["login-1", "cart-1"]);
}

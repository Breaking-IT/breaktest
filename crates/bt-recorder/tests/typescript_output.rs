use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "bt-recorder-ts-{}-{}",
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
    let mut source = String::from(
        "version: 3\nname: Recorded\nprofiles:\n  local: {http: {baseUrl: 'http://localhost:8080'}}\nflows:\n  browse:\n    name: Browse\n    steps:\n      - transaction:\n          name: Recorded page\n          steps:\n",
    );
    for i in 0..300 {
        source.push_str(&format!(
            "            - request: {{path: /item/{i}, rec: r{i}, assert: [{{status: 200}}]}}\n"
        ));
    }
    source.push_str(
        "tests:\n  smoke: {duration: 30s, profile: local, flows: [{flow: browse, loops: 1}]}\n",
    );
    let output = bt_recorder::typescript::from_yaml(&source).unwrap();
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
    let source = r#"version: 3
name: X
flows:
  x:
    setup:
      - request: {path: /setup}
    teardown:
      - request: {path: /cleanup}
    steps:
      - request:
          path: /
          after:
            - script: {inline: 'response.ok = false; response.message = "bad cart"; vars.set("cart", response.json().id);'}
"#;
    let output = bt_recorder::typescript::from_yaml(source).unwrap();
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
fn force_success_is_diagnosed_before_har_assets_are_written() {
    let source = "version: 3\nname: X\nflows:\n  x:\n    steps:\n      - request:\n          path: /\n          after: [{script: {inline: 'response.ok = true;'}}]\n";
    let problem = bt_recorder::typescript::from_yaml(source).unwrap_err();
    assert!(problem.contains("forces success"));
}

#[test]
fn shaped_think_uses_native_seeded_sleep() {
    let source="version: 3\nname: Delays\nflows:\n  main:\n    steps:\n      - think: {random: {min: 1ms, max: 2ms}}\n      - think: {gaussian: {min: 3ms, max: 4ms}}\n";
    let output=bt_recorder::typescript::from_yaml(source).unwrap();
    assert!(output.contains("await vu.sleep({ random"));
    assert!(output.contains("await vu.sleep({ gaussian"));
    assert!(!output.contains("Math.random"));
    let folder=Folder::new();let path=folder.0.join("flow.ts");std::fs::write(&path,output).unwrap();
    assert!(bt_plan::typescript::prepare(&path).is_ok());
}

#[test]
fn extracted_values_are_read_from_vu_vars_without_after() {
    let source = r#"version: 3
name: Vars
flows:
  main:
    steps:
      - request:
          path: /login
          extract: {csrf: {regex: 'csrf=(\w+)'}, session-id: {from: headers, regex: 'sid=(\w+)'}}
      - request:
          path: /account/${csrf}
          headers: {x-session: '${session-id}'}
          query: {token: '${csrf}'}
"#;
    let output = bt_recorder::typescript::from_yaml(source).unwrap();
    assert!(!output.contains("after("), "{output}");
    assert!(!output.contains("state"), "{output}");
    assert!(output.contains(r#"vu.get(`/account/${vu.vars.csrf}`"#), "{output}");
    assert!(output.contains(r#""x-session": vu.vars["session-id"] }"#), "{output}");
    assert!(output.contains(r#"token: vu.vars.csrf }"#), "{output}");
    assert!(!output.contains("??") && !output.contains("String("), "{output}");
    let folder = Folder::new();
    let path = folder.0.join("flow.ts");
    std::fs::write(&path, output).unwrap();
    assert!(bt_plan::typescript::prepare(&path).is_ok());
}
#[test]
fn plans_with_scripts_keep_their_vars_through_a_shim_over_vu_vars() {
    let source = r#"version: 3
name: Scripted
flows:
  main:
    steps:
      - request:
          path: /login
          extract: {csrf: {regex: 'csrf=(\w+)'}}
      - script: {inline: 'vars.set("seen", "1");'}
      - request: {path: '/account/${csrf}'}
"#;
    let output = bt_recorder::typescript::from_yaml(source).unwrap();
    // The script's `vars` reads and writes `vu.vars`; the flow reads `vu.vars` as anywhere else.
    assert!(output.contains("Object.hasOwn(vu.vars, key) ? vu.vars[key] : nativeVars.get(key)"), "{output}");
    assert!(output.contains(r#"vars.set("seen", "1");"#), "{output}");
    assert!(output.contains(r#"vu.get(`/account/${vu.vars.csrf}`)"#), "{output}");
    assert!(!output.contains("vu.state") && !output.contains("response.extracted"), "{output}");
    let folder = Folder::new();
    let path = folder.0.join("flow.ts");
    std::fs::write(&path, output).unwrap();
    assert!(bt_plan::typescript::prepare(&path).is_ok());
}
/// Studio's new-project starter (`apps/studio/src/lib/new-project.ts`) is written the way the
/// emitter writes the same plan.
#[test]
fn the_studio_starter_project_is_what_the_emitter_writes_for_the_same_plan() {
    let yaml = "version: 3\nname: shop\nprofiles:\n  local: {default: true, http: {baseUrl: 'http://localhost'}}\nflows:\n  main:\n    name: Main\n    steps:\n      - request: {path: /}\ntests:\n  load: {duration: 1m, flows: [{flow: main, loops: 1}]}\n";
    assert_eq!(
        bt_recorder::typescript::from_yaml(yaml).unwrap(),
        "import { defineProject, flow } from \"breaktest\";\n\nexport const main = flow({ name: \"Main\" }, async (vu) => {\n    await vu.get(\"/\");\n});\n\nexport default defineProject({\n    name: \"shop\",\n    profiles: { local: { default: true, http: { baseUrl: \"http://localhost\" } } },\n    tests: { load: { duration: \"1m\", flows: [{ flow: main, loops: 1 }] } },\n});\n"
    );
}

#[test]
fn a_flow_module_has_the_flow_and_what_it_uses_and_no_project() {
    let source = r#"version: 3
name: Shop
profiles:
  local: {default: true, http: {baseUrl: 'http://localhost'}}
shared:
  headers:
    recorded-common: {accept: application/json}
  transactions:
    login:
      steps:
        - request: {path: /login, id: login-1, useHeaders: [recorded-common]}
flows:
  recorded-shop:
    name: Recorded shop
    steps:
      - call: login
      - request: {path: /cart, id: cart-1, useHeaders: [recorded-common]}
tests:
  load: {duration: 1m, flows: [{flow: recorded-shop, loops: 1}]}
"#;
    // The project's `shop` is taken: the module's names are its own and need not avoid it.
    let module = bt_recorder::typescript::flow_module(source, "shop").unwrap();
    assert!(module.starts_with("import { flow, type VU } from \"breaktest\";\n\n// Headers the recorded requests share.\nconst recordedCommon = { \"accept\": \"application/json\" };\n\nasync function login(vu: VU) {\n"), "{module}");
    assert!(module.contains("\nexport const shop = flow({ name: \"Recorded shop\" }, async (vu) => {\n    await login(vu);\n"), "{module}");
    assert!(!module.contains("defineProject") && !module.contains("export default"), "{module}");
    // Without shared transactions `VU` is not imported.
    let plain = bt_recorder::typescript::flow_module("version: 3\nname: A\nflows:\n  a:\n    steps:\n      - request: {path: /}\n", "a").unwrap();
    assert!(plain.starts_with("import { flow } from \"breaktest\";\n"), "{plain}");
    assert!(bt_recorder::typescript::flow_module(&source.replace("flows:\n", "flows:\n  other: {steps: [{request: {path: /x}}]}\n"), "x").is_err(), "one flow per module");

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
    assert_eq!(project.recording_uses().0, ["login-1", "cart-1"]);
}

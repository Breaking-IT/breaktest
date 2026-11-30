//! HAR, curl and JMX imports make TypeScript projects that bt-plan accepts, with the
//! recordings they use all present (formerly checked through Studio's browser server).
use bt_import::recorded;
use serde_json::json;
use std::path::Path;

fn accepted(config: &Path) -> usize {
    assert!(
        std::fs::read_to_string(config)
            .unwrap()
            .contains("defineProject")
    );
    let project = bt_plan::typescript::prepare(config).unwrap_or_else(|e| panic!("{e:?}"));
    let used = project.recording_uses().ids;
    let status = recorded::status(&recorded::dir_for(config), &used);
    assert!(
        status.missing.is_empty() && status.orphaned.is_empty(),
        "{status:?}"
    );
    used.len()
}

#[test]
fn imports_make_typescript_projects_that_bt_plan_accepts() {
    let root = bt_test_support::TestDir::new("import-accepted");
    let root = root.canonicalize().unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../bt-import/tests/fixtures");
    let entry = |second: u32, url: &str| {
        json!({
            "startedDateTime": format!("2026-11-10T10:00:{second:02}.000Z"), "time": 50.0, "serverIPAddress": "10.0.0.1",
            "request": {"method": "GET", "url": url, "headers": [{"name": "Accept", "value": "application/json"}]},
            "response": {"status": 200, "headers": [{"name": "Content-Type", "value": "application/json"}], "content": {"mimeType": "application/json", "text": "{}"}},
        })
    };
    let har = json!({"log": {"entries": [entry(0, "https://shop.example.com/api/home"), entry(1, "https://shop.example.com/api/products")]}});
    let har_path = root.join("shop.har");
    std::fs::write(&har_path, har.to_string()).unwrap();

    // A HAR into a new project: the configuration and the flow module `flows/shop.ts`.
    let har_config = root.join("har/breaktest.config.ts");
    let source = bt_import::har_project::Source::Har {
        path: &har_path,
        options: Default::default(),
    };
    let created = bt_import::har_project::create(source, &root.join("har"), "shop").unwrap();
    assert_eq!(created.requests, 2);
    assert_eq!(accepted(&har_config), 2);
    assert!(root.join("har/recorded").is_dir());
    // The import spreads its header set into `headers`; that hides no id, so an orphan is
    // found and removed.
    assert!(
        std::fs::read_to_string(root.join("har/flows/shop.ts"))
            .unwrap()
            .contains("headers: { ...browserHeaders")
    );
    let gone = recorded::Recording {
        version: recorded::VERSION,
        id: "gone".into(),
        ..Default::default()
    };
    recorded::save(&root.join("har/recorded"), &[gone]).unwrap();
    let used = bt_plan::typescript::prepare(&har_config)
        .unwrap()
        .recording_uses();
    assert!(used.certain());
    let status = recorded::status(&recorded::dir_for(&har_config), &used.ids);
    assert_eq!(status.orphaned, vec!["gone".to_string()]);
    recorded::remove(Path::new(&status.dir), &status.orphaned).unwrap();
    accepted(&har_config);

    // A curl command.
    let source = bt_import::har_project::Source::Curl {
        text: "curl https://api.example.com/items",
        dir: &root,
        name: "api",
    };
    bt_import::har_project::create(source, &root.join("curl"), "api").unwrap();
    accepted(&root.join("curl/breaktest.config.ts"));

    // A JMeter plan beside its source.
    let jmx = root.join("shop.jmx");
    std::fs::copy(fixtures.join("extractors.jmx"), &jmx).unwrap();
    let (config, _) = bt_import::import_typescript_beside(&jmx).unwrap();
    assert_eq!(config, root.join("shop-plan/breaktest.config.ts"));
    accepted(&config);

    // A HAR into the open project as a new flow, and a JMeter plan into it too.
    std::fs::create_dir_all(root.join("open")).unwrap();
    let open = root.join("open/breaktest.config.ts");
    std::fs::write(&open, "import { defineProject, flow } from \"breaktest\";\n\nexport const main = flow({ name: \"Main\" }, async (vu) => {\n    await vu.get(\"/\");\n});\n\nexport default defineProject({\n    name: \"Open\",\n    profiles: { local: { default: true, http: { baseUrl: \"http://localhost\" } } },\n    tests: { load: { duration: \"1m\", flows: [{ flow: main, loops: 1 }] } },\n});\n").unwrap();
    let imported =
        bt_import::har_project::import(&har_path, &open, "shop", Default::default()).unwrap();
    assert_eq!(
        serde_json::to_value(&imported).unwrap()["path"],
        json!(root.join("open/flows/shop.ts"))
    );
    assert!(
        std::fs::read_to_string(&open)
            .unwrap()
            .contains("import { shop } from \"./flows/shop\";")
    );
    assert_eq!(accepted(&open), 2);
    assert!(bt_import::har_project::import(&har_path, &open, "shop", Default::default()).is_err());
    let source = root.join("scripts.jmx");
    std::fs::copy(fixtures.join("untranslated.jmx"), &source).unwrap();
    std::fs::copy(fixtures.join("customers.csv"), root.join("customers.csv")).unwrap();
    let old_main = std::fs::read_to_string(&open).unwrap();
    std::fs::write(&open, old_main.replacen("default: true, ", "", 1)).unwrap();
    let (module, report) = bt_import::import_typescript_into(&source, &open).unwrap();
    // Each flow a module of its own, in a folder of the import's own.
    assert_eq!(module, root.join("open/flows/jmx-scripts"));
    let module = module.join("users.ts");
    let script = report.scripts[0].file.as_str();
    assert!(script.starts_with("scripts/jmx-scripts/"));
    assert!(root.join("open").join(script).is_file());
    assert!(std::fs::read_to_string(&module).unwrap().contains(script));
    let after = std::fs::read_to_string(&open).unwrap();
    assert!(
        after.contains("name: \"Open\"")
            && after.contains("flow: main")
            && after.contains("import { shop } from \"./flows/shop\";"),
        "{old_main}\n{after}"
    );
    assert!(root.join("open/data/jmx-scripts/customers.csv").is_file());
    let (second, _) = bt_import::import_typescript_into(&source, &open).unwrap();
    assert_eq!(second, root.join("open/flows/jmx-scripts-2"));
    assert_eq!(accepted(&open), 2);
    let (_, resolved) = bt_check::project(&open, Default::default(), &Default::default());
    let loaded = resolved.expect("merged project runs its TypeScript configuration");
    assert!(
        !loaded
            .diagnostics
            .iter()
            .any(|issue| issue.severity == bt_plan::Severity::Error),
        "{:?}",
        loaded.diagnostics
    );
    let plan = loaded.plan.expect("merged plan");
    // The HAR's flow has no test of its own; the JMeter plans bring theirs.
    assert_eq!(plan.tests.len(), 3);
    assert!(plan.flows.contains_key("flows/shop.ts#shop"));
    assert!(plan.profiles["local"].default);
    assert!(!root.join("scripts-plan").exists());
    assert_eq!(
        std::fs::read(source).unwrap(),
        std::fs::read(fixtures.join("untranslated.jmx")).unwrap()
    );

    // Editor support, written for each imported project, is idempotent.
    for project in ["har", "open", "shop-plan"] {
        bt_plan::editor_support::enable(&root.join(project)).unwrap();
        for file in [
            "tsconfig.json",
            "breaktest.d.ts",
            "vars.d.ts",
            "native.d.ts",
            "playwright.d.ts",
            "expect.d.ts",
        ] {
            assert!(root.join(project).join(file).is_file(), "{project}/{file}");
        }
    }
    let custom = "{ \"files\": [\"breaktest.config.ts\"] }";
    std::fs::write(root.join("open/tsconfig.json"), custom).unwrap();
    for _ in 0..2 {
        bt_plan::editor_support::enable(&root.join("open")).unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(root.join("open/tsconfig.json")).unwrap(),
        custom
    );
    assert!(
        root.join("open/node_modules/breaktest/index.d.ts")
            .is_file()
    );
}

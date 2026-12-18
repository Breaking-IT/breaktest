//! A HAR recording imported into an open TypeScript project as a new flow module.
use bt_import::har_project::import;
use serde_json::json;
use std::path::{Path, PathBuf};

/// The `breaktest.config.ts` Studio writes for a new project (`newTypeScriptProject` in
/// apps/studio/src/lib/new-project.ts), with comments of the user's.
const STARTER: &str = r#"import { defineProject, flow } from "breaktest";

// My own flow, kept as it is.
export const main = flow({ name: "Main" }, async (vu) => {
    await vu.get("/");
});

export default defineProject({
    name: "Shop",
    profiles: { local: { default: true, http: { baseUrl: "http://localhost" } } }, // where it goes
    tests: { load: { duration: "1m", flows: [{ flow: main, loops: 1 }] } },
});
"#;

fn recording(base: &str) -> String {
    let entry = |second: u32, url: &str| {
        json!({
            "startedDateTime": format!("2026-11-10T10:00:{second:02}.000Z"), "time": 50.0, "serverIPAddress": "10.0.0.1",
            "request": {"method": "GET", "url": url, "headers": [{"name": "Accept", "value": "application/json"}, {"name": "X-Shop", "value": "1"}]},
            "response": {"status": 200, "headers": [{"name": "Content-Type", "value": "application/json"}], "content": {"mimeType": "application/json", "text": format!("{{\"at\":{second}}}")}},
        })
    };
    // Two transactions: the second starts ten seconds after the first.
    json!({"log": {"entries": [entry(0, &format!("{base}/api/home")), entry(11, &format!("{base}/api/products?page=1"))]}}).to_string()
}

fn project(name: &str, config: &str) -> bt_test_support::TestDir {
    let dir = bt_test_support::TestDir::new(&format!("import-har-ts-{name}"));
    std::fs::write(dir.join("breaktest.config.ts"), config).unwrap();
    dir
}

/// Every file of a folder and its text, to see that nothing changed.
fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        if entry.path().is_dir() {
            out.extend(snapshot(&entry.path()))
        } else {
            out.push((entry.path(), std::fs::read(entry.path()).unwrap()))
        }
    }
    out.sort();
    out
}

/// The project as `bt` validates it: prepared by the loader, its configuration evaluated (by
/// Node here, as bt-plan's loader tests do) and resolved into a plan with every flow.
fn resolved(config: &Path) -> bt_plan::Loaded {
    let project = bt_plan::typescript::prepare(config).unwrap_or_else(|e| panic!("{e:?}"));
    let script = format!(
        "process.stdout.write(eval({}));",
        serde_json::to_string(&project.evaluation_script_with_flows(&Default::default())).unwrap()
    );
    let result = std::process::Command::new("node")
        .arg("-e")
        .arg(script)
        .output()
        .expect("Node evaluates the configuration in this test");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let loaded = project
        .resolve(std::str::from_utf8(&result.stdout).unwrap())
        .unwrap_or_else(|e| panic!("{e:?}"));
    let problems: Vec<String> = loaded
        .diagnostics
        .iter()
        .chain(&project.duplicate_ids())
        .map(ToString::to_string)
        .collect();
    assert!(problems.is_empty(), "{problems:?}");
    loaded
}

fn think() -> bt_import::har::Options {
    bt_import::har::Options {
        delay: bt_import::har::Delay::Random {
            min_ms: 5000,
            max_ms: 25000,
        },
        think_variables: Some(Default::default()),
        ..Default::default()
    }
}

#[test]
fn unset_base_preserves_recorded_urls_without_a_flow_override() {
    let dir = project("unset-base", STARTER);
    let config = dir.join("breaktest.config.ts");
    let har = dir.join("shop.har");
    std::fs::write(&har, recording("https://shop.example")).unwrap();
    let options = bt_import::har::Options {
        base_url: Some(String::new()),
        ..Default::default()
    };
    let result = import(&har, &config, "checkout", options).unwrap();
    let module = std::fs::read_to_string(result.path).unwrap();
    assert!(module.contains("https://shop.example/api/home"), "{module}");
    assert!(!module.contains("baseUrl"), "{module}");
    resolved(&config);
}

#[test]
fn selected_base_applies_to_the_imported_flow_in_an_existing_project() {
    let dir = project("chosen-base", STARTER);
    let config = dir.join("breaktest.config.ts");
    let har = dir.join("shop.har");
    let base = "https://shop.example:8443";
    let source = "https://production.example";
    std::fs::write(&har, recording(source)).unwrap();
    let options = bt_import::har::Options {
        recorded_origin: Some(source.into()),
        base_url: Some(base.into()),
        ..Default::default()
    };
    let result = import(&har, &config, "checkout", options).unwrap();
    let module = std::fs::read_to_string(result.path).unwrap();
    assert!(
        module.contains("baseUrl: \"https://shop.example:8443\""),
        "{module}"
    );
    assert!(module.contains("\"/api/home\""), "{module}");
    assert!(
        std::fs::read_to_string(&config)
            .unwrap()
            .contains("baseUrl: \"http://localhost\"")
    );
    resolved(&config);
}

#[test]
fn a_recording_becomes_a_flow_module_the_configuration_imports_and_runs() {
    let dir = project("starter", STARTER);
    let config = dir.join("breaktest.config.ts");
    let har = dir.join("shop.har");
    std::fs::write(&har, recording("http://localhost")).unwrap();
    // A file the project does not import still names ids: they stay taken.
    std::fs::create_dir_all(dir.join("flows")).unwrap();
    std::fs::write(
        dir.join("flows/old.ts"),
        "// vu.get(\"/api/home\", { id: \"api-home\" }); vu.get(\"/x\", { id: 'api-products' });\n",
    )
    .unwrap();
    let imported = import(&har, &config, "recorded-shop", think()).unwrap();
    assert_eq!(
        Path::new(&imported.path),
        dir.join("flows/recorded-shop.ts")
    );
    assert_eq!(imported.requests, 2);

    let after = std::fs::read_to_string(&config).unwrap();
    let expected = STARTER
        .replace("from \"breaktest\";\n", "from \"breaktest\";\nimport { recordedShop } from \"./flows/recorded-shop\";\n")
        .replace("http: { baseUrl: \"http://localhost\" } }", "http: { baseUrl: \"http://localhost\" }, variables: {\n        thinkMin: \"5s\",\n        thinkMax: \"25s\",\n    } }");
    assert_eq!(
        after, expected,
        "only the import and the variables are added, no test; comments stay"
    );
    assert!(
        imported
            .notes
            .iter()
            .any(|n| n.contains("`thinkMin`, `thinkMax` added") && n.contains("profile `local`")),
        "{:?}",
        imported.notes
    );
    assert!(
        imported
            .notes
            .iter()
            .any(|n| n.contains("added as flow `recordedShop`")
                && n.contains("add it to a test to run it under load")),
        "{:?}",
        imported.notes
    );

    let module = std::fs::read_to_string(&imported.path).unwrap();
    assert!(
        module.starts_with(
            "// Imported from the HAR recording shop.har.\nimport { flow } from \"breaktest\";\n"
        ),
        "{module}"
    );
    assert!(
        module.contains("export const recordedShop = flow(") && !module.contains("defineProject"),
        "{module}"
    );
    // The project goes to the recorded host: paths, with the project's base URL.
    assert!(
        module.contains("vu.get(\"/api/home\"") && !module.contains("http://localhost"),
        "{module}"
    );
    assert!(
        !module.contains("\"api-home\"") && !module.contains("\"api-products\""),
        "ids the project has are not used again: {module}"
    );

    let loaded = resolved(&config);
    let plan = loaded.plan.unwrap();
    assert!(
        plan.flows
            .contains_key("flows/recorded-shop.ts#recordedShop"),
        "{:?}",
        plan.flows.keys()
    );
    assert_eq!(plan.tests.keys().collect::<Vec<_>>(), ["load"]);
    assert_eq!(plan.profiles["local"].variables.len(), 2);
    // One recording per request, under the ids the module names.
    let store = dir.join("recorded");
    let used = bt_plan::typescript::prepare(&config)
        .unwrap()
        .recording_uses()
        .ids;
    let status = bt_import::recorded::status(&store, &used);
    assert_eq!(status.stored.len(), 2);
    assert!(
        status.missing.is_empty() && status.orphaned.is_empty() && status.shared.is_empty(),
        "{status:?}"
    );

    // The same flow id again: refused, and the project is as it was.
    let before = snapshot(&dir);
    let error = import(&har, &config, "recorded-shop", think())
        .unwrap_err()
        .to_string();
    assert!(error.contains("flows/recorded-shop.ts"), "{error}");
    assert_eq!(snapshot(&dir), before);
    // Another id: its own export and recordings; the variables the profile has are kept.
    let again = import(&har, &config, "recordedShop", think()).unwrap();
    assert!(
        std::fs::read_to_string(&again.path)
            .unwrap()
            .contains("export const recordedShop2 = flow(")
    );
    assert!(
        again
            .notes
            .iter()
            .any(|n| n.contains("already defines `thinkMin`")),
        "{:?}",
        again.notes
    );
    resolved(&config);
    let used = bt_plan::typescript::prepare(&config)
        .unwrap()
        .recording_uses()
        .ids;
    assert_eq!(used.len(), 4);
    let status = bt_import::recorded::status(&store, &used);
    assert!(
        status.stored.len() == 4
            && status.missing.is_empty()
            && status.orphaned.is_empty()
            && status.shared.is_empty(),
        "{status:?}"
    );
}

#[test]
fn requests_keep_their_address_when_the_project_goes_elsewhere() {
    let config_text = "import { defineProject, flow } from \"breaktest\";\n\nexport const main = flow({ name: \"Main\" }, async (vu) => {\n    await vu.get(\"/\");\n});\n\nexport default defineProject({\n    profiles: {\n        local: {\n            default: true,\n            http: { baseUrl: \"http://localhost\", followRedirects: true },\n        },\n    },\n    tests: {\n        load: { duration: \"1m\", flows: [{ flow: main, loops: 1 }] },\n    },\n});\n";
    let dir = project("elsewhere", config_text);
    let config = dir.join("breaktest.config.ts");
    let har = dir.join("shop.har");
    std::fs::write(&har, recording("https://shop.recorded.example")).unwrap();
    let imported = import(&har, &config, "shop", Default::default()).unwrap();
    let module = std::fs::read_to_string(&imported.path).unwrap();
    assert!(
        module.contains("\"https://shop.recorded.example/api/home\""),
        "{module}"
    );
    assert!(
        module.contains("followRedirects: false"),
        "the project follows redirects, the recording did not: {module}"
    );
    assert!(
        imported
            .notes
            .iter()
            .any(|n| n.contains("base URL is not https://shop.recorded.example")),
        "{:?}",
        imported.notes
    );
    // No test of its own: the tests are as they were.
    assert!(std::fs::read_to_string(&config).unwrap().contains("    tests: {\n        load: { duration: \"1m\", flows: [{ flow: main, loops: 1 }] },\n    },"));
    assert!(
        resolved(&config)
            .plan
            .unwrap()
            .flows
            .contains_key("flows/shop.ts#shop")
    );
}

#[test]
fn a_computed_project_gets_the_module_and_import() {
    let config_text = "import { defineProject, flow } from \"breaktest\";\n\nexport const main = flow({ name: \"Main\" }, async (vu) => {\n    await vu.get(\"/\");\n});\n\nconst settings = { tests: { load: { duration: \"1m\", flows: [{ flow: main, loops: 1 }] } } };\nexport default defineProject(settings);\n";
    let dir = project("computed", config_text);
    let config = dir.join("breaktest.config.ts");
    let har = dir.join("shop.har");
    std::fs::write(&har, recording("http://localhost")).unwrap();
    let imported = import(&har, &config, "shop", think()).unwrap();
    assert_eq!(
        std::fs::read_to_string(&config).unwrap(),
        config_text.replace(
            "from \"breaktest\";\n",
            "from \"breaktest\";\nimport { shop } from \"./flows/shop\";\n"
        )
    );
    assert!(
        imported
            .notes
            .iter()
            .any(|n| n.contains("added as flow `shop`")),
        "{:?}",
        imported.notes
    );
    assert!(
        imported
            .notes
            .iter()
            .any(|n| n.contains("think time variables")
                && n.contains("thinkMin: \"5s\", thinkMax: \"25s\"")),
        "{:?}",
        imported.notes
    );
    assert!(dir.join("flows/shop.ts").is_file());
    bt_plan::typescript::prepare(&config).unwrap_or_else(|e| panic!("{e:?}"));
}

#[test]
fn a_configuration_that_does_not_parse_is_refused_before_anything_is_written() {
    let dir = project("broken", "export default defineProject({ tests: { \n");
    let config = dir.join("breaktest.config.ts");
    let har = dir.join("shop.har");
    std::fs::write(&har, recording("http://localhost")).unwrap();
    let before = snapshot(&dir);
    assert!(
        import(&har, &config, "shop", Default::default())
            .unwrap_err()
            .to_string()
            .contains("does not parse")
    );
    assert_eq!(snapshot(&dir), before);
}

#[test]
fn a_project_that_would_not_read_afterwards_is_put_back_as_it_was() {
    // An import the loader cannot resolve: found only once the files are written.
    let text = STARTER.replace(
        "from \"breaktest\";\n",
        "from \"breaktest\";\nimport { gone } from \"./missing\";\nexport const kept = gone;\n",
    );
    let dir = project("rollback", &text);
    let config = dir.join("breaktest.config.ts");
    let har = dir.join("shop.har");
    std::fs::write(&har, recording("http://localhost")).unwrap();
    let before = snapshot(&dir);
    let error = import(&har, &config, "shop", think())
        .unwrap_err()
        .to_string();
    assert!(error.contains("nothing was imported"), "{error}");
    assert_eq!(snapshot(&dir), before);
    assert!(!dir.join("flows").exists() && !dir.join("recorded").exists());
}

#[test]
fn the_first_import_into_an_empty_project_gives_its_profile_the_recorded_address() {
    // `newTypeScriptProject` in apps/studio/src/lib/new-project.ts.
    let empty = "import { defineProject } from \"breaktest\";\n\nexport default defineProject({\n    name: \"Shop\",\n    profiles: { local: { default: true } },\n    tests: {},\n});\n";
    let dir = project("empty", empty);
    let config = dir.join("breaktest.config.ts");
    let har = dir.join("shop.har");
    std::fs::write(&har, recording("https://shop.recorded.example")).unwrap();
    let imported = import(&har, &config, "shop", Default::default()).unwrap();
    let module = std::fs::read_to_string(&imported.path).unwrap();
    assert!(
        module.contains("vu.get(\"/api/home\""),
        "requests keep their paths: {module}"
    );
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(
        text.contains(
            "local: { default: true, http: { baseUrl: \"https://shop.recorded.example\" } }"
        ),
        "{text}"
    );
    assert!(text.contains("    tests: {},\n"), "{text}");
    assert!(
        imported
            .notes
            .iter()
            .any(|n| n.contains("now sends to https://shop.recorded.example")),
        "{:?}",
        imported.notes
    );
    resolved(&config);
}

#[test]
fn only_an_untouched_studio_starter_is_replaced() {
    let template: serde_json::Value = serde_json::from_str(include_str!(
        "../../../packages/breaktest/templates/starter.json"
    ))
    .unwrap();
    let current = template["config"]
        .as_str()
        .unwrap()
        .replace("__NAME__", "\"Starter\"");
    for (name, config, touched) in [
        ("replace-main", current.as_str(), false),
        ("kept-main", current.as_str(), true),
    ] {
        let dir = project(name, config);
        std::fs::create_dir(dir.join("flows")).unwrap();
        let mut flow = template["flow"].as_str().unwrap().to_owned();
        if touched {
            flow.push_str("// mine\n");
        }
        std::fs::write(dir.join("flows/main.ts"), flow).unwrap();
        let har = dir.join("recording.har");
        std::fs::write(&har, recording("https://shop.example")).unwrap();
        import(
            &har,
            &dir.join("breaktest.config.ts"),
            "recording",
            Default::default(),
        )
        .unwrap();
        let plan = resolved(&dir.join("breaktest.config.ts")).plan.unwrap();
        assert_eq!(plan.tests.contains_key("smoke"), touched);
        assert_eq!(dir.join("flows/main.ts").exists(), touched);
        assert_eq!(
            plan.profiles["local"].http.base_url.as_deref(),
            Some(if touched {
                "http://localhost"
            } else {
                "https://shop.example"
            })
        );
    }
}

#[test]
fn traceparent_choice_applies_to_shared_and_overridden_headers() {
    use bt_import::{
        TracePrompt, Traceparent,
        har_project::{Source, add_with_traces},
    };
    let dir = project("trace", STARTER);
    let config = dir.join("breaktest.config.ts");
    let har = dir.join("shop.har");
    let mut data: serde_json::Value =
        serde_json::from_str(&recording("https://shop.example")).unwrap();
    let trace = "0123456789abcdef0123456789abcdef";
    let other = "fedcba9876543210fedcba9876543210";
    let entries = data["log"]["entries"].as_array_mut().unwrap();
    let mut third = entries[1].clone();
    third["startedDateTime"] = json!("2026-11-10T10:00:12.000Z");
    third["request"]["url"] = json!("https://shop.example/api/other");
    entries.push(third);
    for (i, entry) in entries.iter_mut().enumerate() {
        let trace = if i == 2 { other } else { trace };
        let span = format!("{:016x}", i + 1);
        entry["request"]["headers"] = json!([
            {"name":"TraceParent","value":format!("00-{trace}-{span}-01")},
            {"name":"Request-ID","value":if i == 0 { format!("|{trace}.{span}") } else { "independent".into() }},
            {"name":"Accept","value":"application/json"}
        ]);
    }
    let import = |flow: &str, ask: TracePrompt| {
        let result = add_with_traces(
            Source::Har {
                path: &har,
                options: Default::default(),
            },
            &config,
            flow,
            ask,
        )
        .unwrap();
        std::fs::read_to_string(result.path).unwrap()
    };
    std::fs::write(&har, data.to_string()).unwrap();
    let generated = import("generated", || Traceparent::Generate);
    assert!(
        !generated.contains(trace) && !generated.contains(other),
        "{generated}"
    );
    assert_eq!(
        generated.matches(r#"vu.traceHeaders("trace2")"#).count(),
        1,
        "{generated}"
    );
    assert_eq!(
        generated.matches(r#"vu.traceHeaders("trace1""#).count(),
        2,
        "{generated}"
    );
    assert!(
        generated.contains(", true)") && generated.contains("independent"),
        "{generated}"
    );
    assert!(!generated.contains("0000000000000001"));
    let removed = import("removed", || Traceparent::Remove);
    assert!(
        !removed.contains(trace)
            && removed.contains("independent")
            && removed.contains("application/json"),
        "{removed}"
    );
    let recorded = import("recorded", || Traceparent::Recorded);
    assert!(
        recorded.contains(&format!("00-{trace}-0000000000000002-01")),
        "{recorded}"
    );
    std::fs::write(&har, recording("https://shop.example")).unwrap();
    import("ordinary", || panic!("unexpected trace prompt"));
    resolved(&config);
}

//! Imports a hand-written JMX that uses every element the importer converts, plus some it
//! does not. The fixture is written by `fixtures/make_classic.py`.
mod common;

use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// Converts a fixture and writes the files the plan names into a new folder, where the plan
/// (`plan.json`, not written) is checked.
fn import(name: &str, test: &str) -> (bt_test_support::TestDir, bt_import::Imported) {
    let out = bt_test_support::TestDir::new(&format!("import-{test}"));
    let source = fixture(name);
    let stem = source.file_stem().unwrap().to_string_lossy().into_owned();
    let imported = bt_import::convert(
        &bt_import::jmx::read(&source).expect("a test plan"),
        source.parent(),
        &stem,
    );
    for (relative, bytes) in &imported.files {
        let path = out.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    (out, imported)
}

/// Every request in the plan, wherever it is, in order.
fn requests(value: &Value) -> Vec<&Map<String, Value>> {
    fn walk<'a>(value: &'a Value, out: &mut Vec<&'a Map<String, Value>>) {
        match value {
            Value::Object(map) => {
                for (key, inner) in map {
                    match (key.as_str(), inner) {
                        ("request", Value::Object(request)) => out.push(request),
                        _ => walk(inner, out),
                    }
                }
            }
            Value::Array(items) => items.iter().for_each(|item| walk(item, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(value, &mut out);
    out
}

#[test]
fn a_classic_plan_becomes_a_plan_that_checks_clean() {
    let (out, imported) = import("classic.jmx", "plan");
    let plan = &imported.plan;
    common::imported(plan);
    let text = plan.to_string();
    let lacks = |key: &str| {
        assert!(
            !text.contains(&format!("\"{key}\"")),
            "unexpected `{key}` in:\n{plan:#}"
        )
    };
    let all = requests(plan);
    let request = |name: &str| {
        *all.iter()
            .find(|r| r["name"] == name)
            .unwrap_or_else(|| panic!("no request {name}: {plan:#}"))
    };

    // The plan's order: tests and the profile first, flows last.
    assert_eq!(
        plan.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["version", "name", "tests", "profiles", "flows"],
        "{plan:#}"
    );
    // Settings every request starts from live on the one profile: connection, headers, variables.
    assert!(
        plan["version"] == 3 && plan["name"] == "Shop test",
        "{plan:#}"
    );
    let profile = &plan["profiles"]["default"];
    assert_eq!(profile["default"], true);
    assert_eq!(
        profile["http"],
        json!({"followRedirects": false, "baseUrl": "https://shop.example.com", "connectTimeout": "5s", "responseTimeout": "30s"})
    );
    assert_eq!(
        profile["headers"],
        json!({"User-Agent": "Fixture/1.0", "Accept": "*/*"})
    );
    lacks("defaults");
    assert_eq!(profile["variables"]["password"], "secret");
    lacks("cookies");

    // The flow: data first, then steps with the pause that applies to every request.
    let flow = &plan["flows"]["shop_users"];
    assert_eq!(flow["name"], "Shop users");
    assert_eq!(
        flow["steps"][0],
        json!({"csv": {"file": "data/customers.csv", "variables": ["email", "plan"], "quoted": false, "sharing": "perUser"}})
    );
    assert_eq!(
        std::fs::read_to_string(out.join("data/customers.csv"))
            .unwrap()
            .lines()
            .count(),
        3
    );
    // JMeter applies a timer to every sampler in its scope, the Flow Control Action included.
    assert_eq!(
        text.matches(r#"{"think":"250ms"}"#).count(),
        10,
        "one pause before each of the 9 requests and the pause action\n{plan:#}"
    );
    assert_eq!(flow["steps"][1]["transaction"]["name"], "Open shop");
    // A disabled sampler sends nothing; the TypeScript says where it stood.
    assert!(text.contains(r#""enabled":false,"group":{"name":"HTTPSamplerProxy \"Old page\", disabled","steps":[{"request":{"name":"Old page","path":"/old""#), "{plan:#}");

    // Requests: tables where they send the same bytes, raw text where they would not.
    assert!(
        request("Search")["path"] == "/search"
            && request("Search")["query"] == json!({"q": "red shoes", "page": "1"}),
        "{plan:#}"
    );
    assert_eq!(request("Raw query")["path"], "/search?q=a%20b");
    let login = request("Login");
    assert!(
        login["method"] == "POST" && login["path"] == "/login",
        "{plan:#}"
    );
    assert_eq!(
        login["body"],
        json!({"form": {"user": "${email}", "pass": "${password}"}})
    );
    let order = request("Order");
    assert_eq!(order["body"], r#"{"item": 7, "price": "$$$$5"}"#);
    assert_eq!(order["headers"]["Content-Type"], "application/json");
    assert_eq!(request("Cdn")["url"], "https://cdn.example.net/app.js");
    assert!(
        text.contains(r#"{"think":{"random":{"min":"100ms","max":"500ms"}}}"#),
        "{plan:#}"
    );

    // Extractors and assertions.
    let home = request("Home");
    assert_eq!(
        home["extract"]["token"],
        json!({"from": "headers", "regex": r"x-token: (\w+)", "default": "none"})
    );
    assert_eq!(
        request("Search")["extract"],
        json!({"first": {"jsonpath": "$.items[0].id"}, "any": {"jsonpath": "$.items[*].id", "which": "random"}})
    );
    // All matches with JMeter's numbered names; no default, so a miss keeps the variable.
    assert_eq!(
        login["extract"]["csrf"],
        json!({"boundary": {"left": "name=\"csrf\" value=\"", "right": "\""}, "compat": "jmeterNames", "which": "all", "required": false})
    );
    assert_eq!(
        home["assert"],
        json!([{"contains": "Welcome"}, {"not": {"contains": "Error"}}])
    );
    assert_eq!(login["assert"], json!([{"status": [200, 201]}]));
    assert_eq!(order["assert"], json!([{"duration": {"max": "2s"}}]));

    // Controllers. Simple Controller retains its untimed group.
    let steps = flow["steps"].as_array().unwrap();
    assert!(
        steps.iter().any(|step| step["repeat"]["count"] == 2),
        "{plan:#}"
    );
    assert!(
        all.iter().all(|r| r["followRedirects"] == true),
        "samplers that follow redirects say so: {plan:#}"
    );
    assert!(text.contains("${plan}"), "simple conditions stay native");
    // A simple JEXL condition becomes a native one.
    assert!(
        steps
            .iter()
            .any(|step| step["while"]["condition"] == r#""${state}" != "done""#),
        "{plan:#}"
    );
    assert!(steps.contains(&json!({"think": "1500ms"})), "{plan:#}");
    assert!(
        steps.iter().any(|step| step["group"]["name"] == "Group"),
        "{plan:#}"
    );

    // The workload.
    // The test: no duration in the JMX, so the hard stop is an hour; the loops end it earlier.
    // "Start next loop" is a flow's default `onError: stop`, which is not written.
    assert_eq!(
        plan["tests"],
        json!({"load": {"duration": "1h", "flows": [{"flow": "shop_users", "stages": [{"users": 5, "ramp": "10s"}], "loops": 3}]}})
    );
    lacks("onError");
    // The disabled sampler, and the UDP sampler and the unknown element, which are not converted.
    assert_eq!(text.matches("\"enabled\"").count(), 3, "{plan:#}");
    // A name is written only where it says more than the path.
    assert!(home["name"] == "Home" && home["path"] == "/", "{plan:#}");

    // Scripts are written out with a placeholder that fails.
    assert!(
        login["after"][0]["script"]["file"]
            .as_str()
            .unwrap()
            .starts_with("scripts/remember_order-"),
        "{plan:#}"
    );
    let script = &imported.report.scripts[0];
    assert_eq!(
        (
            script.language.as_str(),
            script.lines,
            script.uses,
            script.status
        ),
        ("groovy", 2, 1, "untranslated")
    );
    assert!(
        std::fs::read_to_string(out.join(&script.file))
            .unwrap()
            .contains("prev.getResponseDataAsString()")
    );
    assert!(
        std::fs::read_to_string(out.join(script.file.replace(".groovy", ".js")))
            .unwrap()
            .contains("fail(\"script not translated yet")
    );
}

#[test]
fn the_report_accounts_for_every_element() {
    let (_, imported) = import("classic.jmx", "report");
    let report = &imported.report;
    assert_eq!((report.requests, report.flows), (9, 1));
    let tally = |class: &str| report.elements.get(class).cloned().unwrap_or_default();
    assert_eq!(
        (
            tally("HTTPSamplerProxy").converted,
            tally("HTTPSamplerProxy").disabled
        ),
        (9, 1)
    );
    assert_eq!(tally("GenericController").converted, 1);
    assert_eq!(tally("ResultCollector").ignored, 1);
    assert_eq!(tally("ConstantThroughputTimer").review, 1);
    assert_eq!(tally("ModuleController").review, 1);
    assert_eq!(tally("UDPSampler").unsupported, 1);
    assert_eq!(tally("SomethingNew").unsupported, 1);
    // All-matches naming and the simple jexl condition convert cleanly; the script keeps a note.
    assert_eq!(
        (
            tally("BoundaryExtractor").converted,
            tally("WhileController").converted,
            tally("JSR223PostProcessor").review
        ),
        (1, 1, 1)
    );
    assert!(
        report
            .review
            .iter()
            .any(|n| n.element == "ModuleController" && n.reason.contains("target"))
    );
    // Every element of the file is in exactly one column.
    let counted: usize = report
        .elements
        .values()
        .map(|t| t.converted + t.review + t.pending + t.ignored + t.unsupported + t.disabled)
        .sum();
    assert_eq!(counted, 37, "{:#?}", report.elements);
    assert!(report.summary().starts_with("9 requests in 1 flows"));
}

#[test]
fn a_breaktest_archive_is_read_like_a_plain_file() {
    use std::io::Write;
    let plain = std::fs::read(fixture("classic.jmx")).unwrap();
    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    archive.start_file("testplan.jmx", options).unwrap();
    archive.write_all(&plain).unwrap();
    archive.start_file("files/customers.csv", options).unwrap();
    archive
        .write_all(b"email,plan\nzoe@example.com,gold\n")
        .unwrap();
    archive
        .start_file("recordings/captures/big.json", options)
        .unwrap();
    archive.write_all(b"{}").unwrap();
    let bytes = archive.finish().unwrap().into_inner();
    let source = bt_import::jmx::read_bytes(&bytes).unwrap();
    assert_eq!(
        source
            .archive
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        vec!["files/customers.csv"]
    );
    // The data file comes from the archive, not from the folder of the JMX.
    let imported = bt_import::convert(&source, None, "Archived");
    let (_, data) = imported
        .files
        .iter()
        .find(|(path, _)| path == "data/customers.csv")
        .expect("data file");
    assert!(String::from_utf8_lossy(data).contains("zoe@example.com"));
    assert_eq!(imported.report.requests, 9);
}

#[test]
fn archived_data_keeps_utf8_and_legacy_cp437_names() {
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("testplan.jmx", options).unwrap();
    zip.write_all(&std::fs::read(fixture("classic.jmx")).unwrap())
        .unwrap();
    zip.start_file("files/東京.csv", options).unwrap();
    zip.write_all(b"first").unwrap();
    // In a CP437 filename, 0x82 represents é.
    zip.start_file_with_options(options.name(b"files/caf\x82.csv"))
        .unwrap();
    zip.write_all(b"second").unwrap();

    let bytes = zip.finish().unwrap().into_inner();
    let source = bt_import::jmx::read_bytes(&bytes).unwrap();
    assert_eq!(
        source.archive,
        [
            ("files/東京.csv".to_owned(), b"first".to_vec()),
            ("files/café.csv".to_owned(), b"second".to_vec()),
        ]
    );
}

#[test]
fn files_that_are_not_test_plans_are_refused_with_a_reason() {
    let error = bt_import::jmx::read_bytes(b"<html></html>").unwrap_err();
    assert!(
        matches!(&error, bt_import::Error::NotAJmeterPlan { root } if root == "html"),
        "{error}"
    );
    assert!(
        error.to_string().contains("not a JMeter test plan"),
        "{error}"
    );
    let error = bt_import::jmx::read_bytes(b"not xml at all").unwrap_err();
    assert!(
        matches!(error, bt_import::Error::Xml { line: 1, .. }),
        "{error}"
    );
    assert!(error.to_string().contains("not valid XML"), "{error}");
    assert!(
        bt_import::jmx::read_bytes(b"PK\x03\x04broken")
            .unwrap_err()
            .to_string()
            .contains("archive")
    );
}

#[test]
fn native_functions_counters_and_csv_options_are_mapped_without_scripts() {
    let xml = r#"<jmeterTestPlan><hashTree><TestPlan testclass="TestPlan" testname="Native"/><hashTree>
<Profile testclass="Profile" testname="Default"><boolProp name="Profile.default">true</boolProp></Profile><hashTree>
<CookieManager testclass="CookieManager" testname="Cookies"><boolProp name="CookieManager.clearEachIteration">true</boolProp><boolProp name="CookieManager.controlledByThreadGroup">false</boolProp></CookieManager><hashTree/>
<CSVDataSet testclass="CSVDataSet" testname="Accounts"><stringProp name="filename">accounts.csv</stringProp><stringProp name="variableNames">name,id</stringProp><boolProp name="randomOrder">true</boolProp></CSVDataSet><hashTree/>
</hashTree><ThreadGroup testclass="ThreadGroup" testname="Users"><stringProp name="ThreadGroup.num_threads">1</stringProp></ThreadGroup><hashTree>
<CounterConfig testclass="CounterConfig" testname="Counter"><stringProp name="CounterConfig.name">n</stringProp><stringProp name="CounterConfig.start">1</stringProp><stringProp name="CounterConfig.end">10</stringProp><stringProp name="CounterConfig.incr">1</stringProp><boolProp name="CounterConfig.per_user">true</boolProp></CounterConfig><hashTree/>
<RandomVariableConfig testclass="RandomVariableConfig" testname="Random"><stringProp name="variableName">r</stringProp><stringProp name="minimumValue">1</stringProp><stringProp name="maximumValue">9</stringProp><stringProp name="randomSeed">42</stringProp></RandomVariableConfig><hashTree/>
<CSVDataSet testclass="CSVDataSet" testname="CSV"><stringProp name="filename">data.csv</stringProp><stringProp name="variableNames">name</stringProp><stringProp name="shareMode">shareMode.group</stringProp><boolProp name="ignoreFirstLine">true</boolProp><boolProp name="quotedData">true</boolProp></CSVDataSet><hashTree/>
<HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="${__P(label,sample)}"><stringProp name="HTTPSampler.domain">localhost</stringProp><stringProp name="HTTPSampler.protocol">http</stringProp><stringProp name="HTTPSampler.path">/${__UUID}/${__Random(1,9,saved)}/${__V(saved)}/${n}</stringProp></HTTPSamplerProxy><hashTree/>
</hashTree></hashTree></hashTree></jmeterTestPlan>"#;
    let source = bt_import::jmx::read_bytes(xml.as_bytes()).unwrap();
    let imported = bt_import::convert(&source, None, "native");
    let plan: serde_json::Value = imported.plan.clone();
    assert_eq!(plan["flows"]["users"]["clearCookies"], true);
    let steps = &plan["flows"]["users"]["steps"];
    assert_eq!(
        plan["profiles"]["default"]["files"],
        serde_json::json!([{
            "file": "data/accounts.csv", "variables": ["name", "id"],
            "quoted": false, "order": "random"
        }])
    );
    assert_eq!(steps[0]["counter"]["variable"], "n");
    assert_eq!(steps[1]["random"]["seed"], 42);
    assert_eq!(steps[2]["csv"]["sharing"], "workload");
    assert_eq!(steps[2]["csv"]["header"], true);
    let path = steps[3]["request"]["path"].as_str().unwrap();
    for name in ["uuid", "random", "store", "var"] {
        assert!(path.contains(&format!("${{{name}(")), "{path}");
    }
    assert!(bt_plan::template::call_problems(path).is_empty());
    assert_eq!(imported.report.elements["CounterConfig"].converted, 1);
    assert_eq!(
        imported.report.elements["RandomVariableConfig"].converted,
        1
    );
}

#[test]
fn fragments_loop_indices_actions_and_lifecycle_are_native() {
    let xml = r#"<jmeterTestPlan><hashTree><TestPlan testclass="TestPlan" testname="Plan"/><hashTree>
<TestFragmentController testclass="TestFragmentController" testname="Login"/><hashTree>
<HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="Login request"><stringProp name="HTTPSampler.domain">localhost</stringProp><stringProp name="HTTPSampler.path">/login</stringProp></HTTPSamplerProxy><hashTree/>
</hashTree>
<SetupThreadGroup testclass="SetupThreadGroup" testname="Before"/><hashTree><GenericController testclass="GenericController" testname="Setup group"/><hashTree/></hashTree>
<PostThreadGroup testclass="PostThreadGroup" testname="After"/><hashTree><GenericController testclass="GenericController" testname="Cleanup group"/><hashTree/></hashTree>
<ThreadGroup testclass="ThreadGroup" testname="Users"><stringProp name="ThreadGroup.num_threads">1</stringProp></ThreadGroup><hashTree>
<ModuleController testclass="ModuleController" testname="Call login"><collectionProp name="ModuleController.node_path"><stringProp name="0">Test Plan</stringProp><stringProp name="1">Plan</stringProp><stringProp name="2">Login</stringProp></collectionProp></ModuleController><hashTree/>
<LoopController testclass="LoopController" testname="A loop"><stringProp name="LoopController.loops">2</stringProp></LoopController><hashTree>
<HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="Index"><stringProp name="HTTPSampler.domain">localhost</stringProp><stringProp name="HTTPSampler.path">/${__jm__A loop__idx}</stringProp></HTTPSamplerProxy><hashTree/>
<TestAction testclass="TestAction" testname="Next"><stringProp name="ActionProcessor.action">4</stringProp></TestAction><hashTree/>
</hashTree></hashTree></hashTree></hashTree></jmeterTestPlan>"#;
    let source = bt_import::jmx::read_bytes(xml.as_bytes()).unwrap();
    let imported = bt_import::convert(&source, None, "fragments");
    let p = common::imported(&imported.plan);
    // Shared transactions sit between the profiles and the flows.
    let keys: Vec<&String> = imported.plan.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        ["version", "name", "tests", "profiles", "shared", "flows"],
        "{:#}",
        imported.plan
    );
    assert_eq!(
        imported.plan["shared"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        ["transactions"]
    );
    assert!(
        imported.plan["shared"]["transactions"]["login"].is_object(),
        "{:#}",
        imported.plan
    );
    assert!(p.shared.transactions.contains_key("login"));
    let bt_codegen::ir::Step::Call(id) = &p.flows["users"].steps[0] else {
        panic!("no call")
    };
    assert!(p.shared.transactions.contains_key(id));
    let bt_codegen::ir::Step::Repeat(r) = &p.flows["users"].steps[1] else {
        panic!("no repeat")
    };
    let bt_codegen::ir::Step::Request(request) = &r.steps[0] else {
        panic!("no request")
    };
    assert_eq!(
        request.path.as_deref(),
        Some(format!("/${{{}}}", r.index.as_ref().unwrap()).as_str())
    );
    let test = p.tests.values().next().unwrap();
    assert_eq!(test.setup, vec!["before"]);
    assert_eq!(test.teardown, vec!["after"]);
    assert_eq!(test.flows.len(), 1);
    assert_eq!(imported.report.elements["ModuleController"].converted, 1);
    assert_eq!(
        imported.report.elements["TestFragmentController"].converted,
        1
    );
}

#[test]
fn module_targets_inherit_call_site_headers_and_cycles_are_left_out() {
    let xml = r#"<jmeterTestPlan><hashTree><TestPlan testclass="TestPlan" testname="Plan"/><hashTree>
<ThreadGroup testclass="ThreadGroup" testname="Users"><stringProp name="ThreadGroup.num_threads">1</stringProp></ThreadGroup><hashTree>
<GenericController testclass="GenericController" testname="Original"/><hashTree>
<HeaderManager testclass="HeaderManager" testname="Original headers"><collectionProp name="HeaderManager.headers"><elementProp name="" elementType="Header"><stringProp name="Header.name">X-Scope</stringProp><stringProp name="Header.value">original</stringProp></elementProp></collectionProp></HeaderManager><hashTree/>
<GenericController testclass="GenericController" testname="Target"/><hashTree>
<HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="Work"><stringProp name="HTTPSampler.domain">localhost</stringProp><stringProp name="HTTPSampler.path">/work</stringProp></HTTPSamplerProxy><hashTree/>
</hashTree></hashTree>
<GenericController testclass="GenericController" testname="Caller"/><hashTree>
<HeaderManager testclass="HeaderManager" testname="Caller headers"><collectionProp name="HeaderManager.headers"><elementProp name="" elementType="Header"><stringProp name="Header.name">X-Scope</stringProp><stringProp name="Header.value">caller</stringProp></elementProp></collectionProp></HeaderManager><hashTree/>
<ModuleController testclass="ModuleController" testname="Invoke"><collectionProp name="ModuleController.node_path"><stringProp name="0">Plan</stringProp><stringProp name="1">Users</stringProp><stringProp name="2">Original</stringProp><stringProp name="3">Target</stringProp></collectionProp></ModuleController><hashTree/>
</hashTree></hashTree></hashTree></hashTree></jmeterTestPlan>"#;
    let source = bt_import::jmx::read_bytes(xml.as_bytes()).unwrap();
    let imported = bt_import::convert(&source, None, "scope");
    let plan = common::imported(&imported.plan);
    let fragment = plan.shared.transactions.values().next().unwrap();
    let bt_codegen::ir::Step::Group(g) = &fragment.steps[0] else {
        panic!("group")
    };
    let bt_codegen::ir::Step::Request(r) = &g.steps[0] else {
        panic!("request")
    };
    assert_eq!(r.headers["X-Scope"], "caller");
    assert_eq!(
        imported.report.elements["HTTPSamplerProxy"].converted, 1,
        "target source is accounted once"
    );
    let cyclic = xml.replace(
        "<stringProp name=\"2\">Original</stringProp><stringProp name=\"3\">Target</stringProp>",
        "<stringProp name=\"2\">Caller</stringProp>",
    );
    let source = bt_import::jmx::read_bytes(cyclic.as_bytes()).unwrap();
    let imported = bt_import::convert(&source, None, "cycle");
    // The call that would never end is not written.
    let typescript = common::typescript(&imported.plan);
    assert!(typescript.contains("it calls back to here"), "{typescript}");
}

#[test]
fn redirect_flags_inherit_independently_and_sampler_false_overrides_defaults() {
    let flags = |follow: Option<bool>, auto: Option<bool>| {
        [("follow_redirects", follow), ("auto_redirects", auto)]
            .into_iter()
            .filter_map(|(key, value)| {
                value.map(|v| format!(r#"<boolProp name="HTTPSampler.{key}">{v}</boolProp>"#))
            })
            .collect::<String>()
    };
    for (default_follow, default_auto, follow, auto, expected) in [
        (None, None, None, None, false),
        (None, None, Some(false), Some(false), false),
        (None, None, Some(true), None, true),
        (None, None, None, Some(true), true),
        (Some(true), None, None, None, true),
        (Some(true), None, Some(false), None, false),
        (Some(true), Some(true), Some(false), None, true),
        (None, Some(true), None, Some(false), false),
    ] {
        let defaults = flags(default_follow, default_auto);
        let sampler = flags(follow, auto);
        let xml = format!(
            r#"<jmeterTestPlan><hashTree><TestPlan testname="Redirects"/><hashTree>
<ConfigTestElement testname="Defaults"><stringProp name="HTTPSampler.domain">shop.test</stringProp>{defaults}</ConfigTestElement><hashTree/>
<ThreadGroup testname="Users"/><hashTree><HTTPSamplerProxy testname="Login"><stringProp name="HTTPSampler.path">/login</stringProp>{sampler}</HTTPSamplerProxy><hashTree/>
</hashTree></hashTree></hashTree></jmeterTestPlan>"#
        );
        let source = bt_import::jmx::read_bytes(xml.as_bytes()).unwrap();
        let imported = bt_import::convert(&source, None, "redirects");
        let profile_default = default_follow.unwrap_or(false) || default_auto.unwrap_or(false);
        assert_eq!(
            imported.plan["profiles"]["default"]["http"]["followRedirects"],
            profile_default
        );
        let setting = requests(&imported.plan)[0]
            .get("followRedirects")
            .and_then(Value::as_bool);
        assert_eq!(
            setting,
            (expected != profile_default).then_some(expected),
            "{xml}"
        );
        assert_eq!(
            common::typescript(&imported.plan)
                .matches("followRedirects:")
                .count(),
            1 + usize::from(setting.is_some())
        );
    }
}

#[test]
fn a_group_redirect_default_only_overrides_the_profile_inside_that_group() {
    let xml = r#"<jmeterTestPlan><hashTree><TestPlan/><hashTree>
<ProfilesSection/><hashTree><SharedProfile/><hashTree><ConfigTestElement><stringProp name="HTTPSampler.domain">shop.test</stringProp><boolProp name="HTTPSampler.follow_redirects">true</boolProp></ConfigTestElement><hashTree/></hashTree></hashTree>
<ThreadGroup testname="Scoped"/><hashTree><ConfigTestElement><boolProp name="HTTPSampler.follow_redirects">false</boolProp></ConfigTestElement><hashTree/>
<HTTPSamplerProxy testname="Login"><stringProp name="HTTPSampler.path">/login</stringProp></HTTPSamplerProxy><hashTree/></hashTree>
<ThreadGroup testname="Other"/><hashTree><HTTPSamplerProxy testname="Home"><stringProp name="HTTPSampler.path">/</stringProp></HTTPSamplerProxy><hashTree/></hashTree>
</hashTree></hashTree></jmeterTestPlan>"#;
    let source = bt_import::jmx::read_bytes(xml.as_bytes()).unwrap();
    let plan = bt_import::convert(&source, None, "scoped").plan;
    assert_eq!(plan["profiles"]["default"]["http"]["followRedirects"], true);
    assert_eq!(
        requests(&plan["flows"]["scoped"])[0]["followRedirects"],
        false
    );
    assert!(!requests(&plan["flows"]["other"])[0].contains_key("followRedirects"));
}

#[test]
fn transport_managers_and_reporting_keep_their_scope() {
    let xml = r#"<jmeterTestPlan><hashTree><TestPlan testclass="TestPlan" testname="Transport"/><hashTree><ThreadGroup testclass="ThreadGroup" testname="Users"><stringProp name="ThreadGroup.num_threads">1</stringProp></ThreadGroup><hashTree>
<DNSCacheManager testclass="DNSCacheManager" testname="DNS"><collectionProp name="DNSCacheManager.hosts"><elementProp name="host" elementType="StaticHost"><stringProp name="StaticHost.Name">app.test</stringProp><stringProp name="StaticHost.Address">127.0.0.1</stringProp></elementProp></collectionProp></DNSCacheManager><hashTree/>
<AuthManager testclass="AuthManager" testname="Auth"><collectionProp name="AuthManager.auth_list"><elementProp name="entry" elementType="Authorization"><stringProp name="Authorization.url">http://app.test</stringProp><stringProp name="Authorization.username">demo</stringProp><stringProp name="Authorization.password">example-only</stringProp><stringProp name="Authorization.mechanism">DIGEST</stringProp></elementProp></collectionProp></AuthManager><hashTree/>
<CacheManager testclass="CacheManager" testname="Cache"><boolProp name="useExpires">true</boolProp></CacheManager><hashTree/>
<HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="A"><stringProp name="HTTPSampler.domain">app.test</stringProp><stringProp name="HTTPSampler.path">/</stringProp><stringProp name="HTTPSampler.proxyHost">127.0.0.1</stringProp><stringProp name="HTTPSampler.proxyPort">8080</stringProp><stringProp name="HTTPSampler.ipSource">127.0.0.1</stringProp><boolProp name="HTTPSampler.use_keepalive">false</boolProp><stringProp name="HTTPSampler.responseProcessingMode">response_processing_store_on_error</stringProp><stringProp name="Sampler.ignore_policy">on_success</stringProp></HTTPSamplerProxy><hashTree/>
</hashTree><ThreadGroup testclass="ThreadGroup" testname="Other"><stringProp name="ThreadGroup.num_threads">1</stringProp></ThreadGroup><hashTree><HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="B"><stringProp name="HTTPSampler.domain">app.test</stringProp><stringProp name="HTTPSampler.path">/</stringProp></HTTPSamplerProxy><hashTree/></hashTree></hashTree></hashTree></jmeterTestPlan>"#;
    let source = bt_import::jmx::read_bytes(xml.as_bytes()).unwrap();
    let imported = bt_import::convert(&source, None, "transport");
    let plan = imported.plan.clone();
    // The Authorization Manager is registered once where its scope starts, for the user.
    let registered = &plan["flows"]["users"]["steps"][0]["auth"];
    assert_eq!(registered[0]["mechanism"], "digest", "{plan:#}");
    let a = &plan["flows"]["users"]["steps"][1]["request"];
    let b = &plan["flows"]["other"]["steps"][0]["request"];
    assert!(a["auth"].is_null());
    assert_eq!(a["hosts"]["app.test"], "127.0.0.1");
    assert!(a["cache"].is_null() && a["cacheExpires"].is_null());
    assert_eq!(a["proxy"]["url"], "http://127.0.0.1:8080");
    assert_eq!(a["sourceAddress"], "127.0.0.1");
    assert_eq!(a["headers"]["Connection"], "close");
    assert!(a.get("keepAlive").is_none());
    assert!(a.get("response").is_none());
    let typescript = common::typescript(&plan);
    assert!(!typescript.contains("keepOnError"));
    // The scoped transport settings are options of the request in TypeScript too.
    for expected in [
        "hosts: { \"app.test\": \"127.0.0.1\" }",
        "proxy: { url: \"http://127.0.0.1:8080\" }",
        "sourceAddress: \"127.0.0.1\"",
        "vu.auth.add({ url: \"http://app.test\", username: \"demo\", password: \"example-only\", mechanism: \"digest\" });",
    ] {
        assert!(typescript.contains(expected), "{expected} in {typescript}");
    }
    assert!(
        !typescript.contains("left out: the request option"),
        "{typescript}"
    );
    assert_eq!(a["report"], "onError");
    assert!(b["hosts"].is_null() && b["auth"].is_null() && b["cache"].is_null());
    assert_eq!(
        typescript.matches("vu.auth.add(").count(),
        1,
        "{typescript}"
    );
    common::imported(&imported.plan);
    for class in ["DNSCacheManager", "AuthManager"] {
        assert_eq!(imported.report.elements[class].converted, 1);
    }
    let with_domain = xml.replace(
        "<stringProp name=\"Authorization.mechanism\">DIGEST</stringProp>",
        "<stringProp name=\"Authorization.mechanism\">DIGEST</stringProp><stringProp name=\"Authorization.domain\">DEMO</stringProp>",
    );
    let source = bt_import::jmx::read_bytes(with_domain.as_bytes()).unwrap();
    let ntlm = bt_import::convert(&source, None, "ntlm");
    let rule = &ntlm.plan["flows"]["users"]["steps"][0]["auth"][0];
    assert_eq!(rule["mechanism"], "ntlm");
    assert_eq!(rule["domain"], "DEMO");
    // The HTTP Cache Manager is dropped with a note: requests are sent as written.
    let cache = &imported.report.elements["CacheManager"];
    assert_eq!((cache.converted, cache.unsupported), (0, 1));
    assert!(
        imported
            .report
            .unsupported
            .iter()
            .any(|n| n.element == "CacheManager"
                && n.reason.contains("does not emulate a browser cache")),
        "{:?}",
        imported.report.unsupported
    );
}

#[test]
fn a_jmx_opened_in_the_studio_converts_into_a_new_folder_beside_it() {
    let dir = bt_test_support::TestDir::new("import-beside");
    let source = dir.join("Shop test.jmx");
    std::fs::copy(fixture("classic.jmx"), &source).unwrap();
    let original = std::fs::read(&source).unwrap();
    let first = bt_import::folder_beside(&source);
    assert_eq!(first, dir.join("Shop test-plan"));
    // What TypeScript cannot say as the JMX did is marked in the project, not refused.
    let imported = bt_import::import_typescript(&source, &first).unwrap();
    assert!(first.join("breaktest.config.ts").is_file() && !imported.report.manual.is_empty());
    // Opening it again never overwrites the earlier conversion, which may have been edited.
    assert_eq!(
        bt_import::folder_beside(&source),
        dir.join("Shop test-plan-2")
    );
    assert_eq!(
        std::fs::read(&source).unwrap(),
        original,
        "the JMX is left as it was"
    );
}

#[test]
fn fork_controllers_parallel_samplers_and_structured_conditions_are_native() {
    let request = |name: &str| {
        format!(
            r#"<HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="{name}"><stringProp name="HTTPSampler.domain">localhost</stringProp><stringProp name="HTTPSampler.path">/{name}</stringProp></HTTPSamplerProxy><hashTree/>"#
        )
    };
    let condition = |prefix: &str, a: &str, op: &str, b: &str| {
        format!(
            r#"<elementProp name="" elementType="{prefix}Condition"><stringProp name="{prefix}.condition.operand1">{a}</stringProp><stringProp name="{prefix}.condition.operator">{op}</stringProp><stringProp name="{prefix}.condition.operand2">{b}</stringProp></elementProp>"#
        )
    };
    let xml = format!(
        r#"<jmeterTestPlan><hashTree><TestPlan testclass="TestPlan" testname="Plan"/><hashTree>
<ThreadGroup testclass="ThreadGroup" testname="Users"><stringProp name="ThreadGroup.num_threads">1</stringProp></ThreadGroup><hashTree>
<ForkController testclass="ForkController" testname="Keep alive"/><hashTree>
<WhileController testclass="WhileController" testname="Playing"><stringProp name="WhileController.condition"/><stringProp name="WhileController.conditionMatch">all</stringProp><collectionProp name="WhileController.conditions">{playing}</collectionProp></WhileController><hashTree>{ping}</hashTree>
</hashTree>
<ForkController testclass="ForkController" testname="Session"><stringProp name="ForkController.iteration_end_action">KEEP_RUNNING</stringProp><stringProp name="ForkController.running_action">RESTART</stringProp><stringProp name="ForkController.error_action">END_ITERATION_IMMEDIATE</stringProp><stringProp name="ForkController.final_stop_action">IMMEDIATE</stringProp></ForkController><hashTree>{tick}</hashTree>
<com.blazemeter.jmeter.controller.ParallelSampler testclass="com.blazemeter.jmeter.controller.ParallelSampler" testname="Resources"><intProp name="MAX_THREAD_NUMBER">4</intProp><boolProp name="PARENT_SAMPLE">true</boolProp><boolProp name="LIMIT_MAX_THREAD_NUMBER">true</boolProp></com.blazemeter.jmeter.controller.ParallelSampler><hashTree>{a}{b}</hashTree>
<com.blazemeter.jmeter.controller.ParallelSampler testclass="com.blazemeter.jmeter.controller.ParallelSampler" testname="Unlimited"><intProp name="MAX_THREAD_NUMBER">2</intProp><boolProp name="PARENT_SAMPLE">false</boolProp><boolProp name="LIMIT_MAX_THREAD_NUMBER">false</boolProp></com.blazemeter.jmeter.controller.ParallelSampler><hashTree>{a}{b}{c}</hashTree>
<IfController testclass="IfController" testname="Any"><stringProp name="IfController.condition"/><stringProp name="IfController.conditionMatch">any</stringProp><collectionProp name="IfController.conditions">{count}{absent}</collectionProp></IfController><hashTree>{c}</hashTree>
</hashTree></hashTree></hashTree></jmeterTestPlan>"#,
        playing = condition("WhileController", "${playing}", "equals", "true"),
        count = condition("IfController", "${n}", "greater_than_or_equal", "1"),
        absent = condition("IfController", "${token}", "not_exists", ""),
        ping = request("ping"),
        tick = request("tick"),
        a = request("a"),
        b = request("b"),
        c = request("c"),
    );
    let source = bt_import::jmx::read_bytes(xml.as_bytes()).unwrap();
    let imported = bt_import::convert(&source, None, "fork");
    common::imported(&imported.plan);
    let plan: serde_json::Value = imported.plan.clone();
    let steps = &plan["flows"]["users"]["steps"];
    // Defaults are the plan's defaults, so the first fork writes none of them.
    assert_eq!(steps[0]["background"]["name"], "Keep alive");
    assert!(steps[0]["background"].get("onIterationEnd").is_none());
    assert_eq!(
        steps[0]["background"]["steps"][0]["while"]["condition"],
        "${playing} == 'true'"
    );
    let session = &steps[1]["background"];
    assert_eq!(
        (
            session["onIterationEnd"].as_str(),
            session["ifRunning"].as_str(),
            session["onError"].as_str(),
            session["onTestEnd"].as_str()
        ),
        (
            Some("keep"),
            Some("restart"),
            Some("endIterationNow"),
            Some("cancel")
        )
    );
    // PARENT_SAMPLE reports the branches as one transaction; the thread limit is kept.
    assert_eq!(steps[2]["transaction"]["name"], "Resources");
    assert_eq!(
        steps[2]["transaction"]["steps"][0]["parallel"]["maxConcurrency"],
        4
    );
    // Without the limit, every child runs at once.
    // No limit: nothing is written, the default of 100 at once covers the three children.
    assert!(
        steps[3]["parallel"].get("maxConcurrency").is_none(),
        "{:#}",
        imported.plan
    );
    // `not_exists` has no native form: the condition is JavaScript.
    assert_eq!(
        steps[4]["if"]["condition"],
        r#"(Number(String(vars.get("n") ?? "")) >= Number("1")) || (!vars.has("token"))"#
    );
    for element in ["ForkController", "ParallelSampler"] {
        assert_eq!(imported.report.elements[element].pending, 0, "{element}");
        assert!(imported.report.elements[element].converted > 0, "{element}");
    }
}

#[test]
fn script_assertions_become_after_hooks_behind_post_processors() {
    // The assertion stands before the post-processor in the tree; JMeter still runs it after.
    let xml = r#"<jmeterTestPlan><hashTree><TestPlan testclass="TestPlan" testname="Plan"/><hashTree>
<ThreadGroup testclass="ThreadGroup" testname="Users"><stringProp name="ThreadGroup.num_threads">1</stringProp></ThreadGroup><hashTree>
<HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="Order"><stringProp name="HTTPSampler.domain">localhost</stringProp><stringProp name="HTTPSampler.path">/order</stringProp></HTTPSamplerProxy><hashTree>
<JSR223Assertion testclass="JSR223Assertion" testname="Order confirmed"><stringProp name="scriptLanguage">groovy</stringProp><stringProp name="script">if (!prev.getResponseDataAsString().contains("CONFIRMED")) { AssertionResult.setFailure(true); AssertionResult.setFailureMessage("not confirmed") }</stringProp></JSR223Assertion><hashTree/>
<JSR223PostProcessor testclass="JSR223PostProcessor" testname="Keep id"><stringProp name="scriptLanguage">groovy</stringProp><stringProp name="script">vars.put("id", "1")</stringProp></JSR223PostProcessor><hashTree/>
</hashTree></hashTree></hashTree></hashTree></jmeterTestPlan>"#;
    let source = bt_import::jmx::read_bytes(xml.as_bytes()).unwrap();
    let imported = bt_import::convert(&source, None, "assertion");
    common::imported(&imported.plan);
    let plan: serde_json::Value = imported.plan.clone();
    let after = &plan["flows"]["users"]["steps"][0]["request"]["after"];
    let files: Vec<&str> = after
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["script"]["file"].as_str().unwrap())
        .collect();
    assert_eq!(files.len(), 2, "{after}");
    assert!(
        files[0].starts_with("scripts/keep_id-")
            && files[1].starts_with("scripts/order_confirmed-"),
        "{files:?}"
    );
    let tally = &imported.report.elements["JSR223Assertion"];
    assert_eq!(
        (tally.pending, tally.review),
        (0, 1),
        "converted, with the translation to review"
    );
    let placeholder = imported
        .files
        .iter()
        .find(|(path, _)| path.starts_with("scripts/order_confirmed-") && path.ends_with(".js"))
        .unwrap();
    assert!(String::from_utf8_lossy(&placeholder.1).contains("response.ok = false"));
    assert!(
        imported
            .report
            .scripts
            .iter()
            .any(|s| s.file.starts_with("scripts/order_confirmed-"))
    );
}

#[test]
fn a_request_is_named_only_when_the_name_differs_from_its_default_name() {
    let sampler = |name: &str, domain: &str, path: &str| {
        format!(
            r#"<HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="{name}"><stringProp name="HTTPSampler.domain">{domain}</stringProp><stringProp name="HTTPSampler.protocol">https</stringProp><stringProp name="HTTPSampler.path">{path}</stringProp></HTTPSamplerProxy><hashTree/>"#
        )
    };
    let xml = format!(
        r#"<jmeterTestPlan><hashTree><TestPlan testclass="TestPlan" testname="Names"/><hashTree>
<ThreadGroup testclass="ThreadGroup" testname="Users"><stringProp name="ThreadGroup.num_threads">1</stringProp><stringProp name="ThreadGroup.on_sample_error">startnextloop</stringProp></ThreadGroup><hashTree>
{}{}{}{}{}{}
</hashTree></hashTree></hashTree></jmeterTestPlan>"#,
        sampler("/api/orders", "shop.test", "/api/orders"),
        sampler("/api/search", "shop.test", "/api/search?q=shoes"),
        sampler("/api/search?q=boots", "shop.test", "/api/search?q=boots"),
        sampler("/api/orders/${id}", "shop.test", "/api/orders/${id}"),
        sampler("Named", "shop.test", "/api/named"),
        sampler("/asset.js", "cdn.test", "/asset.js")
    );
    let source = bt_import::jmx::read_bytes(xml.as_bytes()).unwrap();
    let imported = bt_import::convert(&source, None, "names");
    let plan = common::imported(&imported.plan);
    let requests: Vec<&bt_plan::model::Request> = plan.flows["users"]
        .steps
        .iter()
        .filter_map(|step| match step {
            bt_codegen::ir::Step::Request(r) => Some(r),
            _ => None,
        })
        .collect();
    // An unnamed request of a TypeScript project is named after its URL argument as evaluated,
    // query included when it is in the text.
    let names: Vec<Option<&str>> = requests.iter().map(|r| r.name.as_deref()).collect();
    assert_eq!(
        names,
        [
            None,
            // The engine would name it with the query.
            Some("/api/search"),
            Some("/api/search"),
            // A variable in the path: unnamed, the results would get a name per value.
            Some("/api/orders/{id}"),
            Some("Named"),
            // A full URL would be the name.
            Some("/asset.js"),
        ],
        "{:#}",
        imported.plan
    );
    assert!(requests.iter().all(|r| r.follow_redirects.is_none()));
    assert!(requests[5].url.is_some(), "{:#}", imported.plan);
    // Start-next-loop is the flow's default; nothing equal to a default is written.
    let text = imported.plan.to_string();
    for unwanted in [
        "\"onError\"",
        "\"method\":\"GET\"",
        "\"version\":\"",
        "\"model\"",
        "\"maxConcurrency\"",
    ] {
        assert!(
            !text.contains(unwanted),
            "unexpected `{unwanted}` in {:#}",
            imported.plan
        );
    }
}

#[test]
fn the_error_action_of_a_thread_group_becomes_the_flows_on_error() {
    // Continue, Start Next Thread Loop, Stop Thread, Stop Test, Stop Test Now.
    for (action, expected, note) in [
        ("continue", Some("continue"), false),
        ("startnextloop", None, false),
        ("stopthread", Some("stopUser"), false),
        ("stoptest", Some("stopTest"), false),
        ("stoptestnow", Some("stopTest"), true),
    ] {
        let xml = format!(
            r#"<jmeterTestPlan><hashTree><TestPlan testclass="TestPlan" testname="Stop"/><hashTree>
<ThreadGroup testclass="ThreadGroup" testname="Users"><stringProp name="ThreadGroup.num_threads">1</stringProp><stringProp name="ThreadGroup.on_sample_error">{action}</stringProp></ThreadGroup><hashTree>
<HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="Home"><stringProp name="HTTPSampler.domain">shop.test</stringProp><stringProp name="HTTPSampler.protocol">https</stringProp><stringProp name="HTTPSampler.path">/</stringProp></HTTPSamplerProxy><hashTree/>
</hashTree></hashTree></hashTree></jmeterTestPlan>"#
        );
        let imported = bt_import::convert(
            &bt_import::jmx::read_bytes(xml.as_bytes()).unwrap(),
            None,
            "stop",
        );
        let flows = imported.plan["flows"].as_object().unwrap();
        assert_eq!(flows.len(), 1);
        // `stop` (the next iteration) is the default and not written.
        assert_eq!(
            flows.values().next().unwrap()["onError"].as_str(),
            expected,
            "{action}: {:#}",
            imported.plan
        );
        let notes: Vec<&str> = imported
            .report
            .review
            .iter()
            .map(|note| note.reason.as_str())
            .filter(|reason| reason.contains("sampler error"))
            .collect();
        assert_eq!(
            notes.len(),
            usize::from(note),
            "{action}: {:?}",
            imported.report.review
        );
        if note {
            assert!(
                notes[0].contains("in flight") && notes[0].contains("stopTest"),
                "{}",
                notes[0]
            );
        }
        assert!(
            !imported
                .report
                .review
                .iter()
                .any(|n| n.reason.contains("endIfFailed")),
            "{:?}",
            imported.report.review
        );
        common::imported(&imported.plan);
        // The TypeScript project says it on the flow, and the loader accepts it.
        let dir = bt_test_support::TestDir::new(&format!("import-on-error-{action}"));
        std::fs::write(dir.join("stop.jmx"), &xml).unwrap();
        bt_import::import_typescript(&dir.join("stop.jmx"), &dir.join("project")).unwrap();
        let config = dir.join("project").join(bt_plan::typescript::MANIFEST);
        let mut source = String::new();
        for entry in walk(&dir.join("project")) {
            if entry.extension().is_some_and(|e| e == "ts")
                && !entry.to_string_lossy().ends_with(".d.ts")
            {
                source.push_str(&std::fs::read_to_string(entry).unwrap());
            }
        }
        match expected {
            Some(policy) => assert!(
                source.contains(&format!("onError: \"{policy}\"")),
                "{source}"
            ),
            None => assert!(!source.contains("onError"), "{source}"),
        }
        bt_plan::typescript::prepare(&config).unwrap_or_else(|e| panic!("{e:?}"));
    }
}

fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

#[test]
fn imported_dummy_records_the_configured_measurement_without_sleeping() {
    let xml = r#"<jmeterTestPlan><hashTree><TestPlan testclass="TestPlan" testname="Offline"/><hashTree>
<ThreadGroup testclass="ThreadGroup" testname="Users"/><hashTree>
<kg.apc.jmeter.samplers.DummySampler testclass="kg.apc.jmeter.samplers.DummySampler" testname="Synthetic">
<boolProp name="SUCCESFULL">false</boolProp><stringProp name="RESPONSE_CODE">200</stringProp><stringProp name="RESPONSE_TIME">250</stringProp>
</kg.apc.jmeter.samplers.DummySampler><hashTree/></hashTree></hashTree></hashTree></jmeterTestPlan>"#;
    let imported = bt_import::convert(
        &bt_import::jmx::read_bytes(xml.as_bytes()).unwrap(),
        None,
        "Offline",
    );
    let source = bt_codegen::emit_project(
        &bt_codegen::ir::decode(&imported.plan).unwrap(),
        &Default::default(),
    )
    .unwrap()
    .source;
    assert!(
        source.contains(r#"vu.sample("Synthetic", 250, false, { status: 200 });"#),
        "{source}"
    );
    assert!(!source.contains("vu.sleep("));
}

#[test]
fn udp_receive_buffer_is_scoped_to_the_enabled_receiver_and_its_thread_group() {
    let xml = r#"<jmeterTestPlan><hashTree><TestPlan testname="UDP"/><hashTree>
<TestFragmentController testname="Read"/><hashTree>
<UDPReceiverSampler testname="Reply"><stringProp name="socket_id"> target </stringProp></UDPReceiverSampler><hashTree/>
</hashTree>
<ThreadGroup testname="Users"/><hashTree>
<UDPSampler testname="Open"><stringProp name="socket_id">target</stringProp></UDPSampler><hashTree/>
<UDPSampler testname="Other"><stringProp name="socket_id">other</stringProp></UDPSampler><hashTree/>
<UDPReceiverSampler testname="Off" enabled="false"><stringProp name="socket_id">other</stringProp></UDPReceiverSampler><hashTree/>
<ModuleController testname="Get reply"><collectionProp name="ModuleController.node_path"><stringProp name="0">Read</stringProp></collectionProp></ModuleController><hashTree/>
</hashTree>
<ThreadGroup testname="Send only"/><hashTree>
<UDPSampler testname="Independent"><stringProp name="socket_id">target</stringProp></UDPSampler><hashTree/>
</hashTree></hashTree></hashTree></jmeterTestPlan>"#;
    let source = bt_import::jmx::read_bytes(xml.as_bytes()).unwrap();
    let imported = bt_import::convert(&source, None, "udp");
    let flows = &imported.plan["flows"];
    let open = &flows["users"]["steps"][0]["udpSend"]["options"];
    assert_eq!(open["socketId"], "target");
    assert_eq!(open["receiveBufferSize"], 64);
    let ts = common::typescript(&imported.plan);
    assert_eq!(ts.matches("receiveBufferSize: 64").count(), 1, "{ts}");
}

#[test]
fn udp_samplers_emit_socket_options_binary_payloads_and_receive_steps() {
    let xml = r#"<jmeterTestPlan><hashTree><TestPlan testname="UDP"/><hashTree>
<ThreadGroup testname="Users"/><hashTree>
<kg.apc.jmeter.samplers.UDPSampler testname="Send">
<stringProp name="hostname">${host}</stringProp><stringProp name="port">${port}</stringProp>
<stringProp name="socket_id">sip</stringProp><stringProp name="bind_address">127.0.0.1</stringProp>
<stringProp name="bind_port">5060</stringProp><stringProp name="data">${packet}</stringProp>
<stringProp name="encodeclass">kg.apc.jmeter.samplers.HexStringUDPDecoder</stringProp>
<boolProp name="waitresponse">false</boolProp><stringProp name="timeout">${deadline}</stringProp>
</kg.apc.jmeter.samplers.UDPSampler><hashTree/>
<UDPSampler testname="Reuse"><stringProp name="socket_id">sip</stringProp>
<stringProp name="data">ping</stringProp><boolProp name="closechannel">true</boolProp></UDPSampler><hashTree/>
<UDPReceiverSampler testname="Receive"><stringProp name="socket_id">sip</stringProp>
<boolProp name="fail_on_timeout">true</boolProp></UDPReceiverSampler><hashTree/>
</hashTree></hashTree></hashTree></jmeterTestPlan>"#;
    let source = bt_import::jmx::read_bytes(xml.as_bytes()).unwrap();
    let imported = bt_import::convert(&source, None, "udp");
    assert_eq!(imported.report.requests, 3);
    let ts = common::typescript(&imported.plan);
    assert_eq!(ts.matches("await vu.udpSend(").count(), 2);
    assert_eq!(ts.matches("await vu.udpReceive(").count(), 1);
    assert_eq!(ts.matches("receiveBufferSize: 64").count(), 2, "{ts}");
    for option in [
        "host: vu.vars.host",
        "port: Number(vu.vars.port)",
        "bindPort: 5060",
        "bindAddress: \"127.0.0.1\"",
        "socketId: \"sip\"",
        "waitForResponse: false",
        "closeSocket: true",
        "failOnTimeout: true",
        "Uint8Array.from(",
        "vu.vars.packet",
        "timeout: `${Number(vu.vars.deadline)}ms`",
        "payload: \"ping\"",
    ] {
        assert!(ts.contains(option), "{option} missing from {ts}");
    }
}

#[test]
fn breaktest_websocket_samplers_become_socket_calls() {
    let xml = r#"<jmeterTestPlan><hashTree><TestPlan testclass="TestPlan" testname="Plan"/><hashTree>
<ThreadGroup testclass="ThreadGroup" testname="Users"><stringProp name="ThreadGroup.num_threads">1</stringProp></ThreadGroup><hashTree>
<HeaderManager testclass="HeaderManager" testname="Headers"><collectionProp name="HeaderManager.headers"><elementProp name="" elementType="Header"><stringProp name="Header.name">Origin</stringProp><stringProp name="Header.value">https://shop.test</stringProp></elementProp></collectionProp></HeaderManager><hashTree/>
<WebSocketConnectSampler testclass="WebSocketConnectSampler" testname="Open"><stringProp name="sessionName">live</stringProp><stringProp name="url">wss://shop.test/live?u=${user}</stringProp><stringProp name="existingSessionAction">Reuse if connected</stringProp><collectionProp name="headers"><elementProp name="" elementType="Header"><stringProp name="Header.name">X-Token</stringProp><stringProp name="Header.value">${token}</stringProp></elementProp></collectionProp></WebSocketConnectSampler><hashTree/>
<WebSocketSendWaitSampler testclass="WebSocketSendWaitSampler" testname="Hello"><stringProp name="sessionName">live</stringProp><stringProp name="action">Send only</stringProp><stringProp name="payload">hi ${user}</stringProp></WebSocketSendWaitSampler><hashTree/>
<WebSocketSendWaitSampler testclass="WebSocketSendWaitSampler" testname="Ask"><stringProp name="sessionName">live</stringProp><stringProp name="action">Send and Wait</stringProp><stringProp name="waitMode">Message matching regular expression</stringProp><stringProp name="responsePattern">"ok":true</stringProp><stringProp name="payload">ask</stringProp><intProp name="waitTimeout">5000</intProp></WebSocketSendWaitSampler><hashTree/>
<WebSocketCloseSampler testclass="WebSocketCloseSampler" testname="Bye"><stringProp name="sessionName">live</stringProp></WebSocketCloseSampler><hashTree/>
</hashTree></hashTree></hashTree></jmeterTestPlan>"#;
    let source = bt_import::jmx::read_bytes(xml.as_bytes()).unwrap();
    let imported = bt_import::convert(&source, None, "sockets");
    assert_eq!(imported.report.requests, 4);
    assert!(
        imported.report.unsupported.is_empty(),
        "{:#?}",
        imported.report.unsupported
    );
    let source = common::typescript(&imported.plan);
    for expected in [
        "await vu.wsConnect({",
        r#"socketId: "live","#,
        "url: `wss://shop.test/live?u=${vu.vars.user}`,",
        r#"existingSessionAction: "reuse","#,
        r#"headers: { "Origin": "https://shop.test", "X-Token": vu.vars.token },"#,
        "payload: `hi ${vu.vars.user}`, waitForResponse: false",
        r#"match: { regex: "\"ok\":true" },"#,
        r#"timeout: "5s","#,
        "await vu.wsClose({",
    ] {
        assert!(source.contains(expected), "{expected}\n{source}");
    }
}

/// A JMeter test plan of one thread group around `body`.
fn one_group(body: &str) -> String {
    format!(
        r#"<jmeterTestPlan><hashTree><TestPlan testclass="TestPlan" testname="Plan"/><hashTree><ThreadGroup testclass="ThreadGroup" testname="Users"><stringProp name="ThreadGroup.num_threads">1</stringProp></ThreadGroup><hashTree>{body}</hashTree></hashTree></hashTree></jmeterTestPlan>"#
    )
}

/// An argument JMeter encodes is encoded when it is sent, `${…}` in it included: the
/// function in it is not sent as encoded text.
#[test]
fn encoded_arguments_encode_their_variables_when_sent() {
    let xml = one_group(
        r#"<HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="Sign in"><stringProp name="HTTPSampler.domain">app.test</stringProp><stringProp name="HTTPSampler.path">/trust</stringProp><stringProp name="HTTPSampler.method">POST</stringProp><elementProp name="HTTPsampler.Arguments" elementType="Arguments"><collectionProp name="Arguments.arguments">
<elementProp name="wresult" elementType="HTTPArgument"><boolProp name="HTTPArgument.always_encode">true</boolProp><stringProp name="Argument.name">wresult</stringProp><stringProp name="Argument.value">a b=${__unescapeHtml(${wresult})}/${user}</stringProp></elementProp>
<elementProp name="wctx" elementType="HTTPArgument"><boolProp name="HTTPArgument.always_encode">false</boolProp><stringProp name="Argument.name">wctx</stringProp><stringProp name="Argument.value">https://app.test/x?y=1</stringProp></elementProp>
</collectionProp></elementProp></HTTPSamplerProxy><hashTree/>"#,
    );
    let source = bt_import::jmx::read_bytes(xml.as_bytes()).unwrap();
    let plan = bt_import::convert(&source, None, "encoded").plan;
    let body = &requests(&plan)[0]["body"];
    assert_eq!(
        body,
        r#"wresult=a+b%3D${urlEncode('${unescapeHtml(\'${wresult}\')}')}%2F${urlEncode('${user}')}&wctx=https://app.test/x?y=1"#,
        "{plan:#}"
    );
    common::imported(&plan);
    let typescript = common::typescript(&plan);
    assert!(
        typescript.contains("wresult=a+b%3D${formEncode(unescapeHtml(vu.vars.wresult))}%2F${formEncode(vu.vars.user)}&wctx="),
        "{typescript}"
    );
}

/// A file name with variables in it: the files next to the JMX that fit it are copied, and
/// the plan keeps the variables.
#[test]
fn computed_file_names_copy_the_files_that_fit() {
    let dir = bt_test_support::TestDir::new("import-computed-file");
    for name in ["10KB.docx", "250KB.docx", "notes.txt", "KB.docx"] {
        std::fs::write(dir.join(name), name).unwrap();
    }
    let xml = one_group(
        r#"<HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="Upload"><stringProp name="HTTPSampler.domain">app.test</stringProp><stringProp name="HTTPSampler.path">/upload</stringProp><stringProp name="HTTPSampler.method">POST</stringProp><elementProp name="HTTPsampler.Files" elementType="HTTPFileArgs"><collectionProp name="HTTPFileArgs.files"><elementProp name="f" elementType="HTTPFileArg"><stringProp name="File.path">${sizeKB}KB.docx</stringProp><stringProp name="File.paramname"></stringProp></elementProp></collectionProp></elementProp></HTTPSamplerProxy><hashTree/>"#,
    );
    let source = bt_import::jmx::read_bytes(xml.as_bytes()).unwrap();
    let imported = bt_import::convert(&source, Some(&dir), "upload");
    let copied: Vec<&str> = imported
        .files
        .iter()
        .map(|(path, _)| path.as_str())
        .collect();
    assert_eq!(copied, ["files/10KB.docx", "files/250KB.docx"]);
    assert_eq!(
        requests(&imported.plan)[0]["body"]["file"],
        "files/${sizeKB}KB.docx"
    );
    assert!(
        !imported
            .report
            .review
            .iter()
            .any(|n| n.reason.contains("computed")),
        "{:?}",
        imported.report.review
    );
}

/// A regex extractor taking one match, whose groups the plan reads as `${name_g2}`, keeps
/// JMeter's names with `compat`; one whose groups nobody reads does not get it.
#[test]
fn group_variables_the_plan_reads_keep_jmeter_names() {
    let extractor = |name: &str| {
        format!(
            r#"<RegexExtractor testclass="RegexExtractor" testname="{name}"><stringProp name="RegexExtractor.refname">{name}</stringProp><stringProp name="RegexExtractor.regex">id=(\w+)-(\w+)</stringProp><stringProp name="RegexExtractor.template">$1$,$2$</stringProp><stringProp name="RegexExtractor.match_number">1</stringProp></RegexExtractor><hashTree/>"#
        )
    };
    let xml = one_group(&format!(
        r#"<HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="Find"><stringProp name="HTTPSampler.domain">app.test</stringProp><stringProp name="HTTPSampler.path">/find</stringProp></HTTPSamplerProxy><hashTree>{}{}</hashTree>
<HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="Open"><stringProp name="HTTPSampler.domain">app.test</stringProp><stringProp name="HTTPSampler.path">/open/${{parts_g1}}/${{parts_g2}}</stringProp></HTTPSamplerProxy><hashTree/>"#,
        extractor("parts"),
        extractor("other")
    ));
    let source = bt_import::jmx::read_bytes(xml.as_bytes()).unwrap();
    let plan = bt_import::convert(&source, None, "groups").plan;
    let extract = &requests(&plan)[0]["extract"];
    assert_eq!(extract["parts"]["compat"], "jmeterNames", "{plan:#}");
    assert!(extract["other"].get("compat").is_none(), "{plan:#}");
    common::imported(&plan);
}

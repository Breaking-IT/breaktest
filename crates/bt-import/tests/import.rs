//! Imports a hand-written JMX that uses every element the importer converts, plus some it
//! does not. The fixture is written by `fixtures/make_classic.py`.

use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

fn import(name: &str, test: &str) -> (PathBuf, bt_import::Imported) {
    let out = std::env::temp_dir().join(format!("bt-import-{}-{test}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let imported = bt_import::import(&fixture(name), &out).expect("import");
    (out, imported)
}

#[test]
fn a_classic_plan_becomes_a_plan_that_checks_clean() {
    let (out, imported) = import("classic.jmx", "plan");
    let yaml = &imported.yaml;
    let loaded = bt_plan::check(&out.join("plan.yaml"));
    let problems: Vec<String> = loaded.diagnostics.iter().filter(|d| d.code != "unknown-fragment").map(|d| d.to_string()).collect();
    assert_eq!(problems, Vec::<String>::new(), "{yaml}");
    let normal = |s: &str| s.lines().map(str::trim).collect::<Vec<_>>().join("\n");
    let has = |text: &str| assert!(normal(yaml).contains(&normal(text)), "missing `{text}` in:\n{yaml}");
    let lacks = |text: &str| assert!(!yaml.contains(text), "unexpected `{text}` in:\n{yaml}");

    // The written order: tests and the profile first, flows last.
    let plan = bt_plan::source::Source::parse(yaml).unwrap_or_else(|e| panic!("{}", e.message)).value;
    assert_eq!(plan.as_object().unwrap().keys().collect::<Vec<_>>(), ["version", "name", "tests", "profiles", "flows"], "{yaml}");
    // Settings every request starts from live on the one profile: connection, headers, variables.
    has("version: 3\nname: Shop test");
    has("profiles:\n  default:\n    default: true\n    http:\n      baseUrl: https://shop.example.com");
    has("baseUrl: https://shop.example.com");
    has("connectTimeout: 5s");
    has("responseTimeout: 30s");
    has("    headers:\n      User-Agent: Fixture/1.0\n      Accept: \"*/*\"");
    lacks("defaults:");
    has("      password: secret");
    lacks("cookies:");

    // The flow: data first, then steps with the pause that applies to every request.
    has("  shop_users:\n    name: Shop users\n    steps:\n      - csv:\n          file: data/customers.csv\n          variables:\n            - email\n            - plan\n          quoted: false\n          sharing: perUser");
    assert_eq!(std::fs::read_to_string(out.join("data/customers.csv")).unwrap().lines().count(), 3);
    // JMeter applies a timer to every sampler in its scope, the Flow Control Action included.
    assert_eq!(yaml.matches("- think: 250ms").count(), 10, "one pause before each of the 9 requests and the pause action\n{yaml}");
    has("      - transaction:\n          name: Open shop");
    lacks("Old page");

    // Requests: tables where they send the same bytes, raw text where they would not.
    has("path: /search\n                query:\n                  q: red shoes\n                  page: \"1\"");
    has("path: /search?q=a%20b");
    has("method: POST\n          path: /login\n          body:\n            form:\n              user: ${email}\n              pass: ${password}");
    has("body: \"{\\\"item\\\": 7, \\\"price\\\": \\\"$$$$5\\\"}\"");
    has("Content-Type: application/json");
    has("url: https://cdn.example.net/app.js");
    has("- think:\n          random:\n            min: 100ms\n            max: 500ms");

    // Extractors and assertions.
    has("token:\n                    from: headers\n                    regex: \"x-token: (\\\\w+)\"\n                    default: none");
    has("first:\n                    jsonpath: $.items[0].id\n");
    has("any:\n                    jsonpath: $.items[*].id\n                    which: random");
    // All matches with JMeter's numbered names; no default, so a miss keeps the variable.
    has("csrf:\n              boundary:\n                left: name=\"csrf\" value=\"\n                right: \"\\\"\"\n              compat: jmeterNames\n              which: all\n              required: false");
    has("- contains: Welcome");
    has("- not:\n                    contains: Error");
    has("- status:\n                - 200\n                - 201");
    has("- duration:\n                max: 2s");

    // Controllers. Simple Controller retains its untimed group.
    has("      - repeat:\n          count: 2");
    assert!(yaml.contains("followRedirects: true") && !yaml.contains("followRedirects: false"), "samplers that follow redirects say so: {yaml}");
    assert!(yaml.contains("${plan}"), "simple conditions stay native");
    // A simple JEXL condition becomes a native one.
    has("      - while:\n          condition: \"\\\"${state}\\\" != \\\"done\\\"\"");
    has("      - think: 1500ms");
    has("name: Group");

    // The workload.
    // The test: no duration in the JMX, so the hard stop is an hour; the loops end it earlier.
    // "Start next loop" is a flow's default `onError: stop`, which is not written.
    has("tests:\n  load:\n    duration: 1h\n    flows:\n      - flow: shop_users\n        stages:\n          - users: 5\n            ramp: 10s\n        loops: 3\n        newUserEachIteration: true");
    lacks("onError");
    lacks("enabled:");
    // A name is written only where it says more than the path.
    has("name: Home\n                path: /");

    // Scripts are written out with a placeholder that fails.
    has("after:\n            - script:\n                file: scripts/remember_order-");
    let script = &imported.report.scripts[0];
    assert_eq!((script.language.as_str(), script.lines, script.uses, script.status), ("groovy", 2, 1, "untranslated"));
    assert!(std::fs::read_to_string(out.join(&script.file)).unwrap().contains("prev.getResponseDataAsString()"));
    assert!(std::fs::read_to_string(out.join(script.file.replace(".groovy", ".js"))).unwrap().contains("fail(\"script not translated yet"));
}

#[test]
fn the_report_accounts_for_every_element() {
    let (_, imported) = import("classic.jmx", "report");
    let report = &imported.report;
    assert_eq!((report.requests, report.flows), (9, 1));
    let tally = |class: &str| report.elements.get(class).cloned().unwrap_or_default();
    assert_eq!((tally("HTTPSamplerProxy").converted, tally("HTTPSamplerProxy").disabled), (9, 1));
    assert_eq!(tally("GenericController").converted, 1);
    assert_eq!(tally("ResultCollector").ignored, 1);
    // At the top of the thread group the Constant Throughput Timer limits the whole workload.
    assert_eq!(tally("ConstantThroughputTimer").converted, 1);
    assert!(imported.yaml.contains("maxRate: 60/min"), "{}", imported.yaml);
    assert_eq!(tally("ModuleController").review, 1);
    assert_eq!(tally("UDPSampler").unsupported, 1);
    assert_eq!(tally("SomethingNew").unsupported, 1);
    // All-matches naming and the simple jexl condition convert cleanly; the script keeps a note.
    assert_eq!((tally("BoundaryExtractor").converted, tally("WhileController").converted, tally("JSR223PostProcessor").review), (1, 1, 1));
    assert!(report.review.iter().any(|n| n.element == "ModuleController" && n.reason.contains("target")));
    // Every element of the file is in exactly one column.
    let counted: usize = report.elements.values().map(|t| t.converted + t.review + t.pending + t.ignored + t.unsupported + t.disabled).sum();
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
    archive.write_all(b"email,plan\nzoe@example.com,gold\n").unwrap();
    archive.start_file("recordings/captures/big.json", options).unwrap();
    archive.write_all(b"{}").unwrap();
    let bytes = archive.finish().unwrap().into_inner();
    let source = bt_import::jmx::read_bytes(&bytes).unwrap();
    assert_eq!(source.archive.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), vec!["files/customers.csv"]);
    // The data file comes from the archive, not from the folder of the JMX.
    let imported = bt_import::convert(&source, None, "Archived");
    let (_, data) = imported.files.iter().find(|(path, _)| path == "data/customers.csv").expect("data file");
    assert!(String::from_utf8_lossy(data).contains("zoe@example.com"));
    assert_eq!(imported.report.requests, 9);
}

#[test]
fn files_that_are_not_test_plans_are_refused_with_a_reason() {
    assert!(bt_import::jmx::read_bytes(b"<html></html>").unwrap_err().contains("not a JMeter test plan"));
    assert!(bt_import::jmx::read_bytes(b"not xml at all").unwrap_err().contains("not valid XML"));
    assert!(bt_import::jmx::read_bytes(b"PK\x03\x04broken").unwrap_err().contains("archive"));
}

#[test]
fn native_functions_counters_and_csv_options_are_mapped_without_scripts() {
    let xml=r#"<jmeterTestPlan><hashTree><TestPlan testclass="TestPlan" testname="Native"/><hashTree><ThreadGroup testclass="ThreadGroup" testname="Users"><stringProp name="ThreadGroup.num_threads">1</stringProp></ThreadGroup><hashTree>
<CounterConfig testclass="CounterConfig" testname="Counter"><stringProp name="CounterConfig.name">n</stringProp><stringProp name="CounterConfig.start">1</stringProp><stringProp name="CounterConfig.end">10</stringProp><stringProp name="CounterConfig.incr">1</stringProp><boolProp name="CounterConfig.per_user">true</boolProp></CounterConfig><hashTree/>
<RandomVariableConfig testclass="RandomVariableConfig" testname="Random"><stringProp name="variableName">r</stringProp><stringProp name="minimumValue">1</stringProp><stringProp name="maximumValue">9</stringProp><stringProp name="randomSeed">42</stringProp></RandomVariableConfig><hashTree/>
<CSVDataSet testclass="CSVDataSet" testname="CSV"><stringProp name="filename">data.csv</stringProp><stringProp name="variableNames">name</stringProp><stringProp name="shareMode">shareMode.group</stringProp><boolProp name="ignoreFirstLine">true</boolProp><boolProp name="quotedData">true</boolProp></CSVDataSet><hashTree/>
<HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="${__P(label,sample)}"><stringProp name="HTTPSampler.domain">localhost</stringProp><stringProp name="HTTPSampler.protocol">http</stringProp><stringProp name="HTTPSampler.path">/${__UUID}/${__Random(1,9,saved)}/${__V(saved)}/${n}</stringProp></HTTPSamplerProxy><hashTree/>
</hashTree></hashTree></hashTree></jmeterTestPlan>"#;
    let source=bt_import::jmx::read_bytes(xml.as_bytes()).unwrap();let imported=bt_import::convert(&source,None,"native");let plan:serde_json::Value=bt_plan::source::Source::parse(&imported.yaml).unwrap_or_else(|e|panic!("{}",e.message)).value;
    let steps=&plan["flows"]["users"]["steps"];
    assert_eq!(steps[0]["counter"]["variable"],"n");assert_eq!(steps[1]["random"]["seed"],42);assert_eq!(steps[2]["csv"]["sharing"],"workload");assert_eq!(steps[2]["csv"]["header"],true);
    let path=steps[3]["request"]["path"].as_str().unwrap();for name in ["uuid","random","store","var"]{assert!(path.contains(&format!("${{{name}(")),"{path}");}assert!(bt_plan::template::call_problems(path).is_empty());
    assert_eq!(imported.report.elements["CounterConfig"].converted,1);assert_eq!(imported.report.elements["RandomVariableConfig"].converted,1);
}

#[test]
fn wp2_fragments_loop_indices_actions_and_lifecycle_are_native() {
    let xml=r#"<jmeterTestPlan><hashTree><TestPlan testclass="TestPlan" testname="Plan"/><hashTree>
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
    let source=bt_import::jmx::read_bytes(xml.as_bytes()).unwrap();let imported=bt_import::convert(&source,None,"wp2");
    let plan=bt_plan::check_text(Path::new("/tmp/wp2-import.yaml"),&imported.yaml);
    assert!(!plan.has_errors(),"{:?}\n{}",plan.diagnostics,imported.yaml);
    // Shared transactions sit between the profiles and the flows.
    let keys: Vec<String> = bt_plan::source::Source::parse(&imported.yaml).unwrap_or_else(|e| panic!("{}", e.message)).value.as_object().unwrap().keys().cloned().collect();
    assert_eq!(keys, ["version", "name", "tests", "profiles", "shared", "flows"], "{}", imported.yaml);
    assert!(imported.yaml.contains("shared:\n  transactions:\n    login:"), "{}", imported.yaml);
    let p=plan.plan.unwrap();assert!(p.shared.transactions.contains_key("login"));
    let bt_plan::model::Step::Call(id)=&p.flows["users"].steps[0] else {panic!("no call")};assert!(p.shared.transactions.contains_key(id));
    let bt_plan::model::Step::Repeat(r)=&p.flows["users"].steps[1] else {panic!("no repeat")};
    let bt_plan::model::Step::Request(request)=&r.steps[0] else {panic!("no request")};assert_eq!(request.path.as_deref(),Some(format!("/${{{}}}",r.index.as_ref().unwrap()).as_str()));
    let test=p.tests.values().next().unwrap();assert_eq!(test.setup,vec!["before"]);assert_eq!(test.teardown,vec!["after"]);assert_eq!(test.flows.len(),1);
    assert_eq!(imported.report.elements["ModuleController"].converted,1);
    assert_eq!(imported.report.elements["TestFragmentController"].converted,1);
}

#[test]
fn module_targets_inherit_call_site_headers_and_cycles_fail_checks() {
    let xml=r#"<jmeterTestPlan><hashTree><TestPlan testclass="TestPlan" testname="Plan"/><hashTree>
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
    let source=bt_import::jmx::read_bytes(xml.as_bytes()).unwrap();let imported=bt_import::convert(&source,None,"scope");
    let p=bt_plan::check_text(Path::new("/tmp/wp2-scopes.yaml"),&imported.yaml);assert!(!p.has_errors(),"{:?}",p.diagnostics);
    let plan=p.plan.unwrap();let fragment=plan.shared.transactions.values().next().unwrap();
    let bt_plan::model::Step::Group(g)=&fragment.steps[0] else {panic!("group")};
    let bt_plan::model::Step::Request(r)=&g.steps[0] else {panic!("request")};assert_eq!(r.headers["X-Scope"],"caller");
    assert_eq!(imported.report.elements["HTTPSamplerProxy"].converted,1,"target source is accounted once");
    let cyclic=xml.replace("<stringProp name=\"2\">Original</stringProp><stringProp name=\"3\">Target</stringProp>","<stringProp name=\"2\">Caller</stringProp>");
    let source=bt_import::jmx::read_bytes(cyclic.as_bytes()).unwrap();let imported=bt_import::convert(&source,None,"cycle");
    let p=bt_plan::check_text(Path::new("/tmp/wp2-cycle.yaml"),&imported.yaml);assert!(p.diagnostics.iter().any(|d|d.code=="call-cycle"),"{:?}",p.diagnostics);
}

#[test]
fn wp1_transport_managers_and_reporting_keep_their_scope() {
    let xml=r#"<jmeterTestPlan><hashTree><TestPlan testclass="TestPlan" testname="WP1"/><hashTree><ThreadGroup testclass="ThreadGroup" testname="Users"><stringProp name="ThreadGroup.num_threads">1</stringProp></ThreadGroup><hashTree>
<DNSCacheManager testclass="DNSCacheManager" testname="DNS"><collectionProp name="DNSCacheManager.hosts"><elementProp name="host" elementType="StaticHost"><stringProp name="StaticHost.Name">app.test</stringProp><stringProp name="StaticHost.Address">127.0.0.1</stringProp></elementProp></collectionProp></DNSCacheManager><hashTree/>
<AuthManager testclass="AuthManager" testname="Auth"><collectionProp name="AuthManager.auth_list"><elementProp name="entry" elementType="Authorization"><stringProp name="Authorization.url">http://app.test</stringProp><stringProp name="Authorization.username">demo</stringProp><stringProp name="Authorization.password">example-only</stringProp><stringProp name="Authorization.mechanism">DIGEST</stringProp></elementProp></collectionProp></AuthManager><hashTree/>
<CacheManager testclass="CacheManager" testname="Cache"><boolProp name="useExpires">true</boolProp></CacheManager><hashTree/>
<HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="A"><stringProp name="HTTPSampler.domain">app.test</stringProp><stringProp name="HTTPSampler.path">/</stringProp><stringProp name="HTTPSampler.proxyHost">127.0.0.1</stringProp><stringProp name="HTTPSampler.proxyPort">8080</stringProp><stringProp name="HTTPSampler.ipSource">127.0.0.1</stringProp><stringProp name="HTTPSampler.responseProcessingMode">response_processing_store_on_error</stringProp><stringProp name="Sampler.ignore_policy">on_success</stringProp></HTTPSamplerProxy><hashTree/>
</hashTree><ThreadGroup testclass="ThreadGroup" testname="Other"><stringProp name="ThreadGroup.num_threads">1</stringProp></ThreadGroup><hashTree><HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="B"><stringProp name="HTTPSampler.domain">app.test</stringProp><stringProp name="HTTPSampler.path">/</stringProp></HTTPSamplerProxy><hashTree/></hashTree></hashTree></hashTree></jmeterTestPlan>"#;
    let source=bt_import::jmx::read_bytes(xml.as_bytes()).unwrap();let imported=bt_import::convert(&source,None,"wp1");
    let plan=bt_plan::source::Source::parse(&imported.yaml).unwrap_or_else(|e|panic!("{}",e.message)).value;
    let a=&plan["flows"]["users"]["steps"][0]["request"];let b=&plan["flows"]["other"]["steps"][0]["request"];
    assert_eq!(a["hosts"]["app.test"],"127.0.0.1");assert_eq!(a["auth"][0]["mechanism"],"digest");assert!(a["cache"].is_null()&&a["cacheExpires"].is_null());assert_eq!(a["proxy"]["url"],"http://127.0.0.1:8080");assert_eq!(a["sourceAddress"],"127.0.0.1");assert_eq!(a["response"],"keepOnError");assert_eq!(a["report"],"onError");
    assert!(b["hosts"].is_null()&&b["auth"].is_null()&&b["cache"].is_null());
    let checked=bt_plan::check_text(std::path::Path::new("/tmp/wp1-import.yaml"),&imported.yaml);assert!(!checked.has_errors(),"{:?}",checked.diagnostics);
    for class in ["DNSCacheManager","AuthManager"] {assert_eq!(imported.report.elements[class].converted,1);}
    // The HTTP Cache Manager is dropped with a note: requests are sent as written.
    let cache=&imported.report.elements["CacheManager"];assert_eq!((cache.converted,cache.unsupported),(0,1));
    assert!(imported.report.unsupported.iter().any(|n|n.element=="CacheManager"&&n.reason.contains("does not emulate a browser cache")),"{:?}",imported.report.unsupported);
}

#[test]
fn a_jmx_opened_in_the_studio_converts_into_a_new_folder_beside_it() {
    let dir = std::env::temp_dir().join(format!("bt-import-beside-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("Shop test.jmx");
    std::fs::copy(fixture("classic.jmx"), &source).unwrap();
    let original = std::fs::read(&source).unwrap();
    let first = bt_import::folder_beside(&source);
    assert_eq!(first, dir.join("Shop test-plan"));
    bt_import::import(&source, &first).unwrap();
    // Opening it again never overwrites the earlier conversion, which may have been edited.
    assert_eq!(bt_import::folder_beside(&source), dir.join("Shop test-plan-2"));
    assert!(first.join("plan.yaml").is_file());
    assert_eq!(std::fs::read(&source).unwrap(), original, "the JMX is left as it was");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn fork_controllers_parallel_samplers_and_structured_conditions_are_native() {
    let request = |name: &str| format!(r#"<HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="{name}"><stringProp name="HTTPSampler.domain">localhost</stringProp><stringProp name="HTTPSampler.path">/{name}</stringProp></HTTPSamplerProxy><hashTree/>"#);
    let condition = |prefix: &str, a: &str, op: &str, b: &str| format!(r#"<elementProp name="" elementType="{prefix}Condition"><stringProp name="{prefix}.condition.operand1">{a}</stringProp><stringProp name="{prefix}.condition.operator">{op}</stringProp><stringProp name="{prefix}.condition.operand2">{b}</stringProp></elementProp>"#);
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
    let checked = bt_plan::check_text(Path::new("/tmp/fork-import.yaml"), &imported.yaml);
    assert!(!checked.has_errors(), "{:?}\n{}", checked.diagnostics, imported.yaml);
    let plan: serde_json::Value = bt_plan::source::Source::parse(&imported.yaml).unwrap_or_else(|e| panic!("{}", e.message)).value;
    let steps = &plan["flows"]["users"]["steps"];
    // Defaults are the plan's defaults, so the first fork writes none of them.
    assert_eq!(steps[0]["background"]["name"], "Keep alive");
    assert!(steps[0]["background"].get("onIterationEnd").is_none());
    assert_eq!(steps[0]["background"]["steps"][0]["while"]["condition"], "${playing} == 'true'");
    let session = &steps[1]["background"];
    assert_eq!((session["onIterationEnd"].as_str(), session["ifRunning"].as_str(), session["onError"].as_str(), session["onTestEnd"].as_str()), (Some("keep"), Some("restart"), Some("endIterationNow"), Some("cancel")));
    // PARENT_SAMPLE reports the branches as one transaction; the thread limit is kept.
    assert_eq!(steps[2]["transaction"]["name"], "Resources");
    assert_eq!(steps[2]["transaction"]["steps"][0]["parallel"]["maxConcurrency"], 4);
    // Without the limit, every child runs at once.
    // No limit: nothing is written, the default of 100 at once covers the three children.
    assert!(steps[3]["parallel"].get("maxConcurrency").is_none(), "{}", imported.yaml);
    // `not_exists` has no native form: the condition is JavaScript.
    assert_eq!(steps[4]["if"]["condition"], r#"(Number(String(vars.get("n") ?? "")) >= Number("1")) || (!vars.has("token"))"#);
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
    let checked = bt_plan::check_text(Path::new("/tmp/assertion-import.yaml"), &imported.yaml);
    // Only converted in memory: the script files are not on disk.
    let errors: Vec<_> = checked.diagnostics.iter().filter(|d| d.severity == bt_plan::Severity::Error && d.code != "missing-file").collect();
    assert!(errors.is_empty(), "{errors:?}\n{}", imported.yaml);
    let plan: serde_json::Value = bt_plan::source::Source::parse(&imported.yaml).unwrap_or_else(|e| panic!("{}", e.message)).value;
    let after = &plan["flows"]["users"]["steps"][0]["request"]["after"];
    let files: Vec<&str> = after.as_array().unwrap().iter().map(|h| h["script"]["file"].as_str().unwrap()).collect();
    assert_eq!(files.len(), 2, "{after}");
    assert!(files[0].starts_with("scripts/keep_id-") && files[1].starts_with("scripts/order_confirmed-"), "{files:?}");
    let tally = &imported.report.elements["JSR223Assertion"];
    assert_eq!((tally.pending, tally.review), (0, 1), "converted, with the translation to review");
    let placeholder = imported.files.iter().find(|(path, _)| path.starts_with("scripts/order_confirmed-") && path.ends_with(".js")).unwrap();
    assert!(String::from_utf8_lossy(&placeholder.1).contains("response.ok = false"));
    assert!(imported.report.scripts.iter().any(|s| s.file.starts_with("scripts/order_confirmed-")));
}

#[test]
fn a_request_is_named_only_when_the_name_differs_from_its_path() {
    let sampler = |name: &str, domain: &str, path: &str| format!(r#"<HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="{name}"><stringProp name="HTTPSampler.domain">{domain}</stringProp><stringProp name="HTTPSampler.protocol">https</stringProp><stringProp name="HTTPSampler.path">{path}</stringProp></HTTPSamplerProxy><hashTree/>"#);
    let xml = format!(r#"<jmeterTestPlan><hashTree><TestPlan testclass="TestPlan" testname="Names"/><hashTree>
<ThreadGroup testclass="ThreadGroup" testname="Users"><stringProp name="ThreadGroup.num_threads">1</stringProp><stringProp name="ThreadGroup.on_sample_error">startnextloop</stringProp></ThreadGroup><hashTree>
{}{}{}{}{}
</hashTree></hashTree></hashTree></jmeterTestPlan>"#,
        sampler("/api/orders", "shop.test", "/api/orders"),
        sampler("/api/search", "shop.test", "/api/search?q=shoes"),
        sampler("/api/orders/${id}", "shop.test", "/api/orders/${id}"),
        sampler("Named", "shop.test", "/api/named"),
        sampler("/asset.js", "cdn.test", "/asset.js"));
    let source = bt_import::jmx::read_bytes(xml.as_bytes()).unwrap();
    let imported = bt_import::convert(&source, None, "names");
    let loaded = bt_plan::check_text(Path::new("/tmp/names-import.yaml"), &imported.yaml);
    assert!(!loaded.has_errors(), "{:?}\n{}", loaded.diagnostics, imported.yaml);
    let plan = loaded.plan.unwrap();
    let requests: Vec<&bt_plan::model::Request> = plan.flows["users"].steps.iter().filter_map(|step| match step { bt_plan::model::Step::Request(r) => Some(r), _ => None }).collect();
    let names: Vec<(Option<&str>, String)> = requests.iter().map(|r| (r.name.as_deref(), r.default_name())).collect();
    assert_eq!(names, [
        (None, "/api/orders".to_owned()),
        // The default name has no query string.
        (None, "/api/search".to_owned()),
        // A variable in the path stays as written.
        (None, "/api/orders/${id}".to_owned()),
        (Some("Named"), "/api/named".to_owned()),
        // A full URL is named after the part behind the host.
        (None, "/asset.js".to_owned()),
    ], "{}", imported.yaml);
    assert!(requests[4].url.is_some(), "{}", imported.yaml);
    // Start-next-loop is the flow's default; nothing equal to a default is written.
    for unwanted in ["onError", "method: GET", "  version:", "model:", "followRedirects: false", "maxConcurrency"] {
        assert!(!imported.yaml.contains(unwanted), "unexpected `{unwanted}` in {}", imported.yaml);
    }
}

#[test]
fn stop_thread_and_stop_test_get_a_note_that_can_be_followed() {
    // The flow keeps the default `onError: stop`. Under it an `endIfFailed` step is never
    // reached, so the note must not offer that step alone: it names `--on-error`, or
    // `onError: continue` together with the step.
    for (action, level, option) in [("stopthread", "user", "--on-error stopUser"), ("stoptest", "test", "--on-error stopTest"), ("stoptestnow", "test", "--on-error stopTest")] {
        let xml = format!(r#"<jmeterTestPlan><hashTree><TestPlan testclass="TestPlan" testname="Stop"/><hashTree>
<ThreadGroup testclass="ThreadGroup" testname="Users"><stringProp name="ThreadGroup.num_threads">1</stringProp><stringProp name="ThreadGroup.on_sample_error">{action}</stringProp></ThreadGroup><hashTree>
<HTTPSamplerProxy testclass="HTTPSamplerProxy" testname="Home"><stringProp name="HTTPSampler.domain">shop.test</stringProp><stringProp name="HTTPSampler.protocol">https</stringProp><stringProp name="HTTPSampler.path">/</stringProp></HTTPSamplerProxy><hashTree/>
</hashTree></hashTree></hashTree></jmeterTestPlan>"#);
        let imported = bt_import::convert(&bt_import::jmx::read_bytes(xml.as_bytes()).unwrap(), None, "stop");
        assert!(!imported.yaml.contains("onError") && !imported.yaml.contains("endIfFailed"), "the import itself is unchanged: {}", imported.yaml);
        let notes: Vec<&str> = imported.report.review.iter().map(|note| note.reason.as_str()).filter(|reason| reason.contains("sampler error")).collect();
        assert_eq!(notes.len(), 1, "{:?}", imported.report.review);
        let note = notes[0];
        assert!(note.contains("not reached under `onError: stop`") && note.contains(option), "{note}");
        assert!(note.contains(&format!("set `onError: continue` on the flow and put `endIfFailed: {level}`")), "{note}");
        // What the note says is what `bt check` says about such a flow.
        let loaded = bt_plan::check_text(Path::new("/tmp/stop-import.yaml"), &imported.yaml);
        assert!(!loaded.has_errors() && !loaded.diagnostics.iter().any(|d| d.code == "end-if-failed-unreached"), "{:?}", loaded.diagnostics);
    }
}

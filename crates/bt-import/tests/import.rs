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
    let problems: Vec<String> = loaded.diagnostics.iter().map(|d| d.to_string()).collect();
    assert_eq!(problems, Vec::<String>::new(), "{yaml}");
    let has = |text: &str| assert!(yaml.contains(text), "missing `{text}` in:\n{yaml}");
    let lacks = |text: &str| assert!(!yaml.contains(text), "unexpected `{text}` in:\n{yaml}");

    // Plan-wide settings: defaults, shared headers, variables.
    has("name: Shop test");
    has("baseUrl: https://shop.example.com");
    has("connectTimeout: 5s");
    has("responseTimeout: 30s");
    has("  headers:\n    User-Agent: Fixture/1.0\n    Accept: \"*/*\"");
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
    has("token:\n                    source: responseHeaders\n                    regex: \"x-token: (\\\\w+)\"\n                    default: none");
    has("first:\n                    jsonpath: $.items[0].id\n");
    has("any:\n                    jsonpath: $.items[*].id\n                    match: random");
    has("csrf:\n              boundary:\n                left: name=\"csrf\" value=\"\n                right: \"\\\"\"\n              match: all");
    has("- contains: Welcome");
    has("- notContains: Error");
    has("- status:\n                - 200\n                - 201");
    has("- maxDuration: 2s");

    // Controllers. The Simple Controller leaves no trace; its requests stand in the flow.
    has("      - repeat:\n          count: 2");
    assert!(yaml.contains("${plan}"), "simple conditions stay native");
    has("      - while:\n          condition: vars.get(\"state\") != \"done\"");
    has("      - think: 1500ms");
    lacks("Group");

    // The workload.
    has("      - flow: shop_users\n        users: 5\n        rampUp: 10s\n        iterations: 3\n        onError: nextIteration\n        newUserEachIteration: true");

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
    assert_eq!((tally("ConstantThroughputTimer").pending, tally("ConstantThroughputTimer").package), (1, Some("WP3")));
    assert_eq!((tally("ModuleController").pending, tally("ModuleController").package), (1, Some("WP2")));
    assert_eq!(tally("UDPSampler").unsupported, 1);
    assert_eq!(tally("SomethingNew").unsupported, 1);
    // Converted with a note: all-matches naming, the jexl condition, the script.
    assert_eq!((tally("BoundaryExtractor").review, tally("WhileController").review, tally("JSR223PostProcessor").review), (1, 1, 1));
    assert!(report.review.iter().any(|n| n.path.ends_with("Shop users / Group / Login / Csrf") && n.reason.contains("all matches")), "{:?}", report.review);
    assert!(report.unsupported.iter().any(|n| n.element == "ModuleController" && n.reason.contains("WP2")));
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

//! A BreakTest archive keeps the recorded responses; the import correlates from them.
use std::io::Write;

fn sampler(name: &str, method: &str, path: &str, exchange: &str, args: &str) -> String {
    format!(
        r#"<HTTPSamplerProxy guiclass="HttpTestSampleGui" testclass="HTTPSamplerProxy" testname="{name}" enabled="true">
  <stringProp name="BreakTest.recording.exchangeId">{exchange}</stringProp>
  <stringProp name="HTTPSampler.domain">shop.example.com</stringProp>
  <stringProp name="HTTPSampler.protocol">https</stringProp>
  <stringProp name="HTTPSampler.path">{path}</stringProp>
  <stringProp name="HTTPSampler.method">{method}</stringProp>
  <elementProp name="HTTPsampler.Arguments" elementType="Arguments"><collectionProp name="Arguments.arguments">{args}</collectionProp></elementProp>
</HTTPSamplerProxy><hashTree/>"#
    )
}

fn argument(name: &str, value: &str) -> String {
    format!(
        r#"<elementProp name="{name}" elementType="HTTPArgument"><boolProp name="HTTPArgument.always_encode">true</boolProp><stringProp name="Argument.name">{name}</stringProp><stringProp name="Argument.value">{value}</stringProp><boolProp name="HTTPArgument.use_equals">true</boolProp></elementProp>"#
    )
}

fn archive() -> Vec<u8> {
    let jmx = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<jmeterTestPlan version="1.2"><hashTree>
<TestPlan testclass="TestPlan" testname="Shop" enabled="true"/><hashTree>
<ThreadGroup testclass="ThreadGroup" testname="Users" enabled="true"><stringProp name="ThreadGroup.num_threads">1</stringProp><elementProp name="ThreadGroup.main_controller" elementType="LoopController"><stringProp name="LoopController.loops">1</stringProp></elementProp></ThreadGroup><hashTree>
{}{}{}
</hashTree></hashTree></hashTree></jmeterTestPlan>"#,
        sampler("Login page", "GET", "/login.aspx", "ex-1", ""),
        sampler(
            "Log in",
            "POST",
            "/login.aspx",
            "ex-2",
            &(argument("__VIEWSTATE", "fixture-viewstate-0001==") + &argument("user", "alice"))
        ),
        sampler("Orders", "GET", "/api/orders", "ex-3", ""),
    );
    let exchanges = serde_json::json!({"format": "breaktest-exchanges", "version": 1, "exchanges": [
        {"id": "ex-1", "response": {"status": 200, "headers": [{"name": "content-type", "value": "text/html"}],
            "content": {"mimeType": "text/html", "_breaktestBodyRef": "recordings/bodies/page", "_breaktestBodyEncoding": "utf8"}}},
        {"id": "ex-2", "response": {"status": 302, "headers": [{"name": "Location", "value": "/api/orders"}], "content": {}}},
        {"id": "ex-3", "response": {"status": 200, "headers": [], "content": {"text": "[]"}}},
    ]});
    let manifest = serde_json::json!({"format": "breaktest-recording", "version": 1, "activeCaptureId": "c1",
        "captures": [{"id": "c1", "exchanges": "recordings/captures/c1/exchanges.json"}]});
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for (name, bytes) in [
        ("testplan.jmx", jmx.into_bytes()),
        ("recordings/manifests/r1.json", manifest.to_string().into_bytes()),
        ("recordings/captures/c1/exchanges.json", exchanges.to_string().into_bytes()),
        ("recordings/bodies/page", br#"<form><input type="hidden" name="__VIEWSTATE" value="fixture-viewstate-0001==" /></form>"#.to_vec()),
    ] {
        zip.start_file(name, options).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn recorded_responses_of_an_archive_drive_the_correlation_rules() {
    let source = bt_import::jmx::read_bytes(&archive()).unwrap();
    assert_eq!(source.recorded.len(), 3);
    assert!(
        source.recorded["ex-1"]
            .body
            .as_deref()
            .unwrap()
            .contains("__VIEWSTATE")
    );
    let imported = bt_import::convert(&source, None, "Shop");
    let plan = &imported.plan;
    let text = plan.to_string();
    assert!(
        text.contains(r#""aspnet_viewstate":{"#) && text.contains(r#""regex":"#),
        "{plan:#}"
    );
    assert!(
        text.contains("${aspnet_viewstate}") && !text.contains("fixture-viewstate-0001"),
        "{plan:#}"
    );
    assert!(!text.contains("__breaktestExchange"), "{plan:#}");
    assert_eq!(
        imported.report.correlations.len(),
        1,
        "{:?}",
        imported.report.correlations
    );
    assert!(
        imported
            .report
            .summary()
            .ends_with("1 correlations applied")
    );
    let dir = std::env::temp_dir().join(format!("bt-import-corr-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let loaded = bt_plan::from_json(&dir.join("plan.json"), plan);
    assert!(!loaded.has_errors(), "{:?}\n{plan:#}", loaded.diagnostics);
}

#[test]
fn a_plain_jmx_has_no_exchange_ids_left() {
    let bytes = archive();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut jmx = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("testplan.jmx").unwrap(), &mut jmx).unwrap();
    let imported = bt_import::convert(
        &bt_import::jmx::read_bytes(jmx.as_bytes()).unwrap(),
        None,
        "Shop",
    );
    let text = imported.plan.to_string();
    assert!(
        !text.contains("__breaktestExchange") && !text.contains("\"extract\""),
        "{:#}",
        imported.plan
    );
    assert!(imported.report.correlations.is_empty());
}

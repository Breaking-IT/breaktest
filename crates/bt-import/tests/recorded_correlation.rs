//! A BreakTest archive keeps the recorded responses; the import correlates from them.
mod common;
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
    versioned_archive(false)
}

fn versioned_archive(linked: bool) -> Vec<u8> {
    let mut jmx = format!(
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
    if linked {
        jmx = jmx.replace("<stringProp name=\"ThreadGroup.num_threads\">",
            "<stringProp name=\"BreakTest.recording.manifest\">recordings/manifests/r1.json</stringProp><stringProp name=\"ThreadGroup.num_threads\">");
    }
    let exchanges = serde_json::json!({"format": "breaktest-exchanges", "version": 1, "exchanges": [
        {"id": "ex-1", "response": {"status": 200, "headers": [{"name": "content-type", "value": "text/html"}],
            "content": {"mimeType": "text/html", "_breaktestBodyRef": "recordings/bodies/page", "_breaktestBodyEncoding": "utf8"}}},
        {"id": "ex-2", "response": {"status": 302, "headers": [{"name": "Location", "value": "/api/orders"}], "content": {}}},
        {"id": "ex-3", "response": {"status": 200, "headers": [], "content": {"text": "[]"}}},
    ]});
    let mut manifest = serde_json::json!({"format": "breaktest-recording", "version": 1, "activeCaptureId": "c1",
        "captures": [{"id": "c1", "exchanges": "recordings/captures/c1/exchanges.json"}]});
    let old = serde_json::json!({"id":"old","exchanges":"recordings/captures/old/missing.json"});
    let versions = manifest["captures"].as_array_mut().unwrap();
    if linked {
        versions.push(old); // Active selection wins over array order.
    } else {
        versions.insert(0, old);
        manifest.as_object_mut().unwrap().remove("activeCaptureId");
    }
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for (name, bytes) in [
        ("versions/99/testplan.jmx", b"historical invalid XML".to_vec()),
        ("testplan.jmx", jmx.into_bytes()),
        ("recordings/manifests/removed.json", br#"{"captures":[{"id":"removed","exchanges":"recordings/captures/removed/exchanges.json"}]}"#.to_vec()),
        ("recordings/captures/removed/exchanges.json", br#"{"exchanges":[{"id":"EmergencyPDF"}]}"#.to_vec()),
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
fn only_current_plan_and_capture_are_imported() {
    for linked in [true, false] {
        let source = bt_import::jmx::read_bytes(&versioned_archive(linked)).unwrap();
        assert_eq!(source.history.len(), 3);
        assert!(!source.recorded.contains_key("EmergencyPDF"));
        assert!(
            source.recording_warnings.is_empty(),
            "{:?}",
            source.recording_warnings
        );
    }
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
    common::imported(plan);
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

#[test]
fn archived_exchanges_are_available_offline_after_import() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("shop.jmx");
    std::fs::write(&source, archive()).unwrap();
    let project = dir.path().join("project");
    let updates = std::cell::RefCell::new(Vec::new());
    let imported = bt_import::import_typescript_with_progress(
        &source,
        &project,
        bt_import::Traceparent::default,
        bt_import::ImportProgress(&|stage, done, total| {
            updates.borrow_mut().push((stage, done, total))
        }),
    )
    .unwrap();
    let updates = updates.into_inner();
    for stage in [
        "Reading JMeter archive files",
        "Reading recording manifests",
        "Converting flows",
    ] {
        assert!(
            updates
                .iter()
                .any(|&(label, done, total)| label == stage && done == total && total > 0),
            "{updates:?}"
        );
    }
    let id = imported.plan["flows"]["users"]["steps"][0]["request"]["id"]
        .as_str()
        .unwrap();
    assert!(id.starts_with("jmx-"), "{id}");
    let store = project.join("recorded");
    let entry = bt_import::recorded::load(&store, id).unwrap();
    assert!(
        entry
            .response
            .body
            .unwrap()
            .as_text()
            .unwrap()
            .contains("__VIEWSTATE")
    );
    assert_eq!(entry.response.status, 200);
    let status = bt_import::recorded::status(&store, &[]);
    assert_eq!(status.stored.len(), 3);
    assert!(status.orphaned.is_empty());
    let config = project.join("breaktest.config.ts");
    let original = std::fs::read_to_string(&config).unwrap();
    assert!(original.contains("followRedirects: false"));
    std::fs::write(
        &config,
        original.replace("followRedirects: false", "followRedirects: true"),
    )
    .unwrap();
    let (module, _) = bt_import::import_typescript_into(&source, &config).unwrap();
    let config_text = std::fs::read_to_string(config).unwrap();
    assert!(config_text.contains("followRedirects: true"));
    assert!(config_text.contains("followRedirects: false"));
    for entry in std::fs::read_dir(module).unwrap() {
        assert!(
            !std::fs::read_to_string(entry.unwrap().path())
                .unwrap()
                .contains("followRedirects")
        );
    }

    assert_eq!(bt_import::recorded::stored(&store).len(), 6);
}

use bt_results::{Edit, Outcome, Run};
use bt_writer_db::{Config, ErrorDetail, Message, RequestRow, Rows, Writer};
use serde_json::{Value, json};
use std::time::{Duration, SystemTime};

#[test]
fn aggregate_report_survives_clearing_raw_samples_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut config = Config {
        url: String::new(),
        local: None,
        run_id: String::new(),
        token: String::new(),
        location: "test".into(),
        node_name: "test".into(),
        error_details: true,
        response_bodies: true,
        queue_bytes: bt_writer_db::DEFAULT_QUEUE_BYTES,
    };
    let run = Run::start(
        root.into(),
        "load",
        "Checkout",
        "private description",
        &mut config,
    )
    .unwrap();
    let id = run.id().to_owned();
    assert!(bt_report::load(root, &id).is_err());
    let writer = Writer::start(config.clone(), 1, Default::default()).unwrap();
    let mut rows = Rows::new(&config);
    let name = "https://user:private@example.com/cart?key=private";
    let end = SystemTime::now();
    for (ok, ms) in [(true, 1), (true, 5), (false, 500)] {
        let detail = ErrorDetail {
            url: name,
            assertions: "private check",
            message: "private error",
            request_headers: "Authorization: private",
            response_headers: "Set-Cookie: private",
            request_body: Some("private request"),
            response_body: Some("private response"),
            protocol: "HTTP/1.1",
            screenshot: None,
        };
        rows.request(
            &RequestRow {
                end,
                transaction: Some("Checkout"),
                name,
                ok,
                sent: 20,
                received: 30,
                code: if ok { "200" } else { "503" },
                connect: None,
                latency: Duration::ZERO,
                elapsed: Duration::from_millis(ms),
            },
            (!ok).then_some(&detail),
        );
    }
    rows.transaction(end, "Checkout", true, 60, 90, Duration::from_millis(603));
    writer
        .sender()
        .send(Message::Rows {
            worker: 0,
            chunk: rows.take(),
            last: true,
        })
        .unwrap();
    writer.finish().unwrap();
    let outcome = Outcome {
        delivered: Ok(()),
        failed: false,
        thresholds_failed: true,
        fields: vec![
            ("seconds", json!(1.0)),
            ("browserResources", json!("external")),
            ("thresholdWarmupSeconds", json!(60.0)),
            (
                "thresholds",
                json!([{"scope":"request","transaction":"Checkout","name":name,
                "metric":"failedCount","limit":0,"observed":1,"passed":false,"extra":"private"}]),
            ),
        ],
    };
    run.finish(&Ok(outcome), false).unwrap();
    drop(config);
    assert!(
        bt_results::dashboard(root, &id)
            .unwrap()
            .json()
            .contains("private response")
    );
    let empty = bt_report::load(root, &id).unwrap();
    assert!(
        !bt_report::html(&empty, None)
            .unwrap()
            .contains(r#"class="written-summary""#)
    );
    bt_results::edit(root, Edit::Summary {
        id: id.clone(),
        previous: String::new(),
        markdown: "## Findings\n\n- **Slow** checkout\n\n| Metric | Value |\n| --- | --- |\n| p95 | 320 ms |\n\n<script>alert(1)</script>\n\n![pixel](https://bad.example/pixel) [bad](javascript:alert(1))".into(),
    }).unwrap();
    let before = bt_report::load(root, &id).unwrap();
    let page = bt_report::html(&before, None).unwrap();
    assert!(page.find("<h2>Findings</h2>").unwrap() < page.find(r#"id="overview""#).unwrap());
    assert!(page.contains("<strong>Slow</strong>"));
    assert!(page.contains("<td>320 ms</td>"));
    assert!(page.contains("&lt;script&gt;"));
    assert!(
        !page.contains("<script>alert")
            && !page.contains("bad.example")
            && !page.contains("javascript:alert")
    );
    assert!(!bt_report::json(&before).unwrap().contains("Findings"));
    let comparison = bt_report::comparison_html(&empty, &before, None).unwrap();
    assert!(comparison.contains(r#"class="written-summary" data-side="1""#));
    assert!(!comparison.contains(r#"class="written-summary" data-side="0""#));
    for output in [
        bt_report::json(&before),
        bt_report::html(&before, None),
        bt_report::markdown(&before),
    ] {
        let output = output.unwrap();
        assert!(!output.contains("private response"));
    }
    let summary = bt_report::markdown(&before).unwrap();
    assert!(summary.contains("| Description | private description |"));
    assert!(summary.contains("| HTTP 503 | 1 |"));
    assert!(summary.contains("Without the warm-up: the first 60 s of the load."));
    assert!(
        !bt_report::html(&before, None)
            .unwrap()
            .contains("private description")
    );
    let text = bt_report::json(&before).unwrap();
    assert!(!text.contains("private"));
    let data: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(data["schemaVersion"], 1);
    assert_eq!(data["run"]["browserResources"], "external");
    assert_eq!(data["run"]["status"], "failed");
    assert_eq!(data["run"]["thresholdWarmupSeconds"], 60.0);
    assert_eq!(data["totals"]["requests"]["count"], 3);
    assert_eq!(data["totals"]["requests"]["errors"], 1);
    assert_eq!(data["totals"]["transactions"]["count"], 1);
    assert_eq!(data["thresholds"][0]["passed"], false);
    assert_eq!(data["thresholds"][0]["condition"], "<=");
    let label = &data["finalStatistics"]["requests"][0]["name"];
    assert_eq!(label, &data["thresholds"][0]["name"]);
    assert_eq!(label, &data["series"][0][1]);
    assert!(
        before
            .ticks
            .iter()
            .any(|tick| tick.error_types.contains_key("HTTP 503"))
    );
    assert_eq!(before.ticks.iter().map(|t| t.sent_bytes).sum::<u64>(), 60);
    assert_eq!(before.totals.requests.p95, Some(4.8));
    bt_results::edit(
        root,
        Edit::Clear {
            id: id.clone(),
            raw: true,
            errors: true,
        },
    )
    .unwrap();
    let after = bt_report::load(root, &id).unwrap();
    assert!(after.run.raw_cleared && after.run.errors_cleared);
    assert_eq!(after.totals, before.totals);
    assert_eq!(after.final_statistics, before.final_statistics);
    assert_eq!(after.ticks.last().unwrap().requests, 3);
    assert!(after.ticks.iter().all(|t| t.error_types.is_empty()));
}

#[test]
fn server_metrics_and_limits_are_part_of_every_format() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut config = Config {
        url: String::new(),
        local: None,
        run_id: String::new(),
        token: String::new(),
        location: "test".into(),
        node_name: "test".into(),
        error_details: false,
        response_bodies: false,
        queue_bytes: bt_writer_db::DEFAULT_QUEUE_BYTES,
    };
    let run = Run::start(root.into(), "load", "Checkout", "", &mut config).unwrap();
    let id = run.id().to_owned();
    let writer = Writer::start(config.clone(), 1, Default::default()).unwrap();
    writer
        .sender()
        .send(Message::Rows {
            worker: 0,
            chunk: Rows::new(&config).take(),
            last: true,
        })
        .unwrap();
    writer.finish().unwrap();
    let start = run.started_ms();
    let store = bt_results::monitoring::Store::create(&run.directory(), start).unwrap();
    let fields: Vec<_> = bt_results::monitoring::fields("linux_memory")
        .unwrap()
        .iter()
        .map(|c| json!({"metric":c,"column":c,"kind":"gauge","unit":"B"}))
        .collect();
    store
        .append(
            "catalog",
            &[json!([start,"0",{"target":"<b>web</b>","table":"linux_memory","instance":"","interval":5,"labels":{},"fields":fields}])],
        )
        .unwrap();
    store
        .append("linux_memory", &[json!([start, "0", 100, 60, 0, 0, 0, 0])])
        .unwrap();
    store.seal().unwrap();
    let outcome = Outcome {
        delivered: Ok(()),
        failed: false,
        thresholds_failed: true,
        fields: vec![
            ("seconds", json!(1.0)),
            (
                "serverLimits",
                json!([{"scope":"server","name":"web","metric":"Average memory (%)",
                "condition":"<=","limit":30,"observed":40.0,"passed":false}]),
            ),
        ],
    };
    run.finish(&Ok(outcome), false).unwrap();
    drop(config);
    let report = bt_report::load(root, &id).unwrap();
    let data: Value = serde_json::from_str(&bt_report::json(&report).unwrap()).unwrap();
    assert_eq!(data["servers"][0]["points"], json!([[0.0, 40.0]]));
    assert_eq!(data["thresholds"][0]["passed"], false);
    let summary = bt_report::markdown(&report).unwrap();
    assert!(summary.contains("### Servers"));
    assert!(summary.contains("| memory | 40.00 % | 40.00 % | 40.00 % |"));
    assert!(!summary.contains("<b>"));
    assert!(summary.contains("0 of 1 passed"));
    bt_report::comparison_html(&report, &report, None).unwrap();
}

#[test]
fn dynamic_tag_aggregates_survive_native_delivery_and_archive_round_trip() {
    use std::sync::Arc;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut config = Config {
        url: String::new(),
        local: None,
        run_id: String::new(),
        token: String::new(),
        location: "test".into(),
        node_name: "worker".into(),
        error_details: false,
        response_bodies: false,
        queue_bytes: bt_writer_db::DEFAULT_QUEUE_BYTES,
    };
    let run = Run::start(root.into(), "load", "Inventory", "", &mut config).unwrap();
    let id = run.id().to_owned();
    let writer = Writer::negotiated(
        config.clone(),
        1,
        Default::default(),
        Default::default(),
        false,
    )
    .unwrap();
    let mut rows = writer.worker_rows(&config, Default::default());
    let end = SystemTime::now();
    for (device, time) in [("mobile", 20), ("mobile", 40), ("desktop", 10)] {
        let labels = Arc::new(bt_sink::Labels {
            tags: vec![
                ("device".into(), device.into()),
                ("service".into(), "api".into()),
            ],
            metadata: vec![("trace".into(), "private-identifier".into())],
        });
        rows.add(&bt_sink::Row {
            labels: Some(&labels),
            kind: bt_sink::Kind::Request,
            end,
            name: "Products",
            transaction: None,
            ok: true,
            status: 200,
            elapsed: Duration::from_millis(time),
            latency: Duration::ZERO,
            connect: None,
            sent: 1,
            received: 2,
            error: None,
            attempt: None,
            detail: None,
        });
    }
    writer
        .sender()
        .send(Message::Rows {
            worker: 0,
            chunk: rows.take(),
            last: true,
        })
        .unwrap();
    writer.finish().unwrap();
    let outcome = Outcome {
        delivered: Ok(()),
        failed: false,
        thresholds_failed: false,
        fields: vec![
            ("seconds", json!(1.)),
            (
                "thresholds",
                json!([{"scope":"request","metric":"avgMs",
            "tags":{"device":"mobile"},"observed":30,"limit":35,"passed":true}]),
            ),
        ],
    };
    run.finish(&Ok(outcome), false).unwrap();
    drop(config);
    let report = bt_report::load(root, &id).unwrap();
    let text = bt_report::json(&report).unwrap();
    assert!(!text.contains("private-identifier"));
    assert!(
        bt_report::markdown(&report)
            .unwrap()
            .contains("device=mobile")
    );
    let tags = report.tag_breakdown.as_ref().unwrap();
    assert_eq!(tags.keys, ["device", "service"]);
    assert_eq!(tags.cardinality["device"], 2);
    assert_eq!(tags.buckets.iter().map(|b| b.2).sum::<u64>(), 3);
    let mobile = tags
        .buckets
        .iter()
        .find(|b| tags.sets[b.1][0].as_deref() == Some("mobile"))
        .unwrap();
    assert_eq!((mobile.2, mobile.4), (2, Some(30.)));
    let file = root.join("export.btresult");
    bt_results::export(root, &id, &file).unwrap();
    let second = tempfile::tempdir().unwrap();
    let imported = bt_results::import(second.path(), &file).unwrap();
    let copy = bt_report::load(second.path(), imported.id()).unwrap();
    assert_eq!(
        serde_json::to_value(report.tag_breakdown.as_ref()).unwrap(),
        serde_json::to_value(copy.tag_breakdown.as_ref()).unwrap()
    );
    assert!(
        bt_report::comparison_html(&report, &copy, None)
            .unwrap()
            .contains("metric-tags")
    );
}

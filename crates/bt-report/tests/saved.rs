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
    let before = bt_report::load(root, &id).unwrap();
    for format in [bt_report::json, bt_report::html, bt_report::markdown] {
        let output = format(&before).unwrap();
        assert!(!output.contains("private response"));
    }
    let summary = bt_report::markdown(&before).unwrap();
    assert!(summary.contains("| Description | private description |"));
    assert!(summary.contains("| HTTP 503 | 1 |"));
    assert!(
        !bt_report::html(&before)
            .unwrap()
            .contains("private description")
    );
    let text = bt_report::json(&before).unwrap();
    assert!(!text.contains("private"));
    let data: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(data["schemaVersion"], 1);
    assert_eq!(data["run"]["browserResources"], "external");
    assert_eq!(data["run"]["status"], "failed");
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

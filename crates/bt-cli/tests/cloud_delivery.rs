//! Exercise the real CLI and embedded local database alongside the external DB protocol.
use bt_test_support::{HttpServer, Response};
use serde_json::{Value, json};
use std::process::Command;

#[test]
fn cloud_delivery_is_independent_of_local_results() {
    let dir = tempfile::tempdir().unwrap();
    let target = HttpServer::ok();
    std::fs::write(
        dir.path().join("breaktest.config.ts"),
        format!(
            r#"
import {{ defineProject }} from 'breaktest';
import main from './main';
export default defineProject({{
  name:'Cloud test',
  profiles:{{ local:{{http:{{baseUrl:'{}'}}}} }},
  tests:{{ load:{{duration:'10s',profile:'local',flows:[{{flow:main,loops:1}}]}} }},
}});
"#,
            target.base_url()
        ),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("main.ts"),
        r#"
import { flow } from 'breaktest';
export default flow({name:'main'}, async (vu) => {await vu.get('/');});
"#,
    )
    .unwrap();

    for (failure, required, success) in [
        ("", true, true),
        ("register", false, true),
        ("register", true, false),
        ("hello", false, true),
        ("batch", true, false),
        ("batch", false, true),
        ("auth", false, false),
    ] {
        let service = HttpServer::start(move |request| {
            let path = &request.target;
            if path.starts_with("/api/external-ingest/runs/run1/") {
                assert_eq!(request.header("authorization"), Some("Bearer producer"));
                if path.ends_with("/hello") {
                    if failure == "hello" {
                        return Response::ok("").status(401);
                    }
                    return Response::json(
                        r#"{"incarnation":"a","sealed":false,"accepted_sequence":0,"checkpoint_sequence":0}"#,
                    );
                }
                if path.ends_with("/batch") && failure == "batch" {
                    return Response::ok("").status(403);
                }
                let sequence = request
                    .header("x-sequence")
                    .unwrap()
                    .parse::<u64>()
                    .unwrap();
                return Response::json(
                    &json!({"accepted":sequence,"watermark_us":i64::MAX,"finished":true})
                        .to_string(),
                );
            }
            assert_eq!(request.header("authorization"), Some("Bearer api-token"));
            if path == "/api/external-runs" {
                match failure {
                    "auth" => return Response::ok("").status(403),
                    "register" => return Response::ok("").status(503),
                    _ => {}
                }
                let body: Value = serde_json::from_slice(&request.body).unwrap();
                assert_eq!(body["metadata"]["source"], "GitHub Actions");
                assert_eq!(body["users"], 1);
                assert_eq!(body["test"], "load");
                assert_eq!(body["settings"]["profile"], "local");
                return Response::json(
                    r#"{"runId":"run1","resultsUrl":"/test-summary/run1","ingestion":{"url":"/api/external-ingest","token":"producer"}}"#,
                );
            }
            Response::json("{}")
        });
        let name = format!("case-{failure}-{required}");
        let report = dir.path().join(format!("{name}.html"));
        let summary = dir.path().join(format!("{name}.md"));
        let result = Command::new(env!("CARGO_BIN_EXE_bt"))
            .current_dir(dir.path())
            .env("BT_CLOUD_URL", service.base_url())
            .env("BT_CLOUD_TOKEN", "api-token")
            .env("BT_CLOUD_REQUIRED", required.to_string())
            .env("BT_CLOUD_UPLOAD_SCENARIO", "false")
            .env("GITHUB_ACTIONS", "true")
            .env("GITHUB_STEP_SUMMARY", &summary)
            .args([
                "run",
                ".",
                "--test",
                "load",
                "--cloud",
                "--github-summary",
                "--report",
            ])
            .arg(&report)
            .output()
            .unwrap();
        assert_eq!(result.status.success(), success, "{name}: {result:?}");
        assert!(!format!("{result:?}").contains("api-token"));
        let ran = success || failure == "batch";
        assert_eq!(report.exists(), ran, "{name}: {result:?}");
        assert_eq!(!target.take_requests().is_empty(), ran);
        if failure.is_empty() {
            let md = std::fs::read_to_string(summary).unwrap();
            assert!(md.contains("/test-summary/run1"));
            assert!(
                service
                    .requests()
                    .iter()
                    .any(|r| r.target.ends_with("/ingest/batch"))
            );
            assert!(
                service
                    .requests()
                    .iter()
                    .any(|r| r.target == "/api/external-runs/run1/finish"
                        && r.body_text().contains("passed"))
            );
        } else if matches!(failure, "batch" | "hello") {
            assert!(
                service
                    .requests()
                    .iter()
                    .any(|r| r.target == "/api/external-runs/run1/abort")
            );
        }
    }
}

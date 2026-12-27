//! Platform-facing network discovery and startup contract.
use bt_test_support::TestDir;
use serde_json::{Value, json};
use std::process::{Command, Output};

fn bt(dir: &TestDir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bt"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn events(out: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|_| panic!("Expected JSON: {line}")))
        .collect()
}

fn project(expected: &str) -> TestDir {
    let dir = TestDir::new("network-cli");
    std::fs::write(
        dir.join("breaktest.config.ts"),
        r#"
        import {defineProject, flow} from 'breaktest';
        export const main = flow({name:'source'}, async vu => {
            const {localAddress} = await vu.udpBind({socketId:"local"});
            if (localAddress !== "EXPECTED") throw Error("wrong source " + localAddress);
            await vu.udpClose({socketId:"local"});
            vu.sample("checked", 1);
        });
        export default defineProject({profiles:{local:{http:{baseUrl:"http://127.0.0.1"}}},
            tests:{smoke:{duration:"5s",flows:[{flow:main,loops:2}]}}});
    "#
        .replace("EXPECTED", expected),
    )
    .unwrap();
    dir
}

#[test]
fn discovery_and_schema_advertise_source_ips() {
    let dir = TestDir::new("network-list");
    let out = bt(&dir, &["network", "list", "--json"]);
    assert!(out.status.success(), "{out:?}");
    let listing: Value = serde_json::from_slice(&out.stdout).unwrap();
    let interfaces = listing["interfaces"].as_object().unwrap();
    assert!(
        interfaces
            .values()
            .any(|ips| ips.as_array().unwrap().contains(&json!("127.0.0.1")))
    );
    let out = bt(&dir, &["schema"]);
    let schema: Value = serde_json::from_slice(&out.stdout).unwrap();
    let caps = &schema["x-breaktest"]["capabilities"]["network"];
    assert_eq!(caps["strictSourceIps"], true);
    assert_eq!(caps["startupEvent"], "sourceIps");
}

#[test]
fn standalone_filters_duplicates_and_binds_the_accepted_address() {
    let dir = project("127.0.0.1");
    for strict in [false, true] {
        let mut args = vec![
            "run",
            "--test",
            "smoke",
            "--no-db",
            "--format",
            "json",
            "--source-ip",
            "127.0.0.1",
            "--source-ip",
            "127.0.0.1,127.0.0.1",
        ];
        if strict {
            args.push("--strict-source-ips");
        } else {
            args.extend(["--source-ip", "0.0.0.0"]);
        }
        let out = bt(&dir, &args);
        assert!(out.status.success(), "{out:?}");
        let rows = events(&out);
        assert_eq!(
            rows[0],
            json!({"type":"sourceIps","accepted":["127.0.0.1"],
            "rejected": if strict {json!([])} else {json!(["0.0.0.0"])}, "strict":strict})
        );
        assert!(rows.iter().any(|row| row["type"] == "summary"));
    }
}

#[test]
fn strict_rejection_precedes_project_loading_and_result_creation() {
    let dir = TestDir::new("network-strict");
    let out = bt(
        &dir,
        &[
            "run",
            "--test",
            "smoke",
            "--events",
            "--source-ip",
            "127.0.0.1,0.0.0.0",
            "--strict-source-ips",
        ],
    );
    assert!(!out.status.success());
    assert_eq!(
        events(&out),
        [json!({"type":"sourceIps","accepted":["127.0.0.1"],"rejected":["0.0.0.0"],"strict":true})]
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("0.0.0.0"));
    assert!(!dir.join("results").exists());
    for bad in [
        &["--source-ip", "invalid"][..],
        &["--strict-source-ips"][..],
    ] {
        let out = bt(&dir, &[&["run", "--test", "smoke"][..], bad].concat());
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("--source-ip"));
    }
}

#[test]
fn distributed_strict_rejects_missing_sources_before_start() {
    let dir = project("127.0.0.1");
    let out = bt(
        &dir,
        &[
            "run",
            "--test",
            "smoke",
            "--events",
            "--strict-source-ips",
            "--lg-config",
            r#"{"generators":[{"url":"local","sourceIps":["127.0.0.1","0.0.0.0"]}]}"#,
        ],
    );
    assert!(!out.status.success());
    let rows = events(&out);
    assert!(
        rows.iter().any(|row| row["type"] == "sourceIps"
            && row["generator"] == "local"
            && row["rejected"] == json!(["0.0.0.0"])
            && row["strict"] == true),
        "{out:?}"
    );
    assert!(!rows.iter().any(|row| row["type"] == "running"));
}

#[test]
fn no_sources_and_all_missing_sources_keep_default_routing() {
    let dir = project("0.0.0.0");
    for missing in [false, true] {
        let mut args = vec!["run", "--test", "smoke", "--events", "--no-db"];
        if missing {
            args.push("--source-ips=0.0.0.0");
        }
        let out = bt(&dir, &args);
        assert!(out.status.success(), "{out:?}");
        let rows = events(&out);
        let report = rows.iter().find(|row| row["type"] == "sourceIps");
        assert_eq!(report.is_some(), missing);
        if let Some(report) = report {
            assert_eq!(report["accepted"], json!([]));
            assert_eq!(report["rejected"], json!(["0.0.0.0"]));
        }
    }
}

#[test]
fn distributed_worker_reports_its_effective_sources() {
    let dir = project("127.0.0.1");
    let out = bt(
        &dir,
        &[
            "run",
            "--test",
            "smoke",
            "--events",
            "--lg-config",
            r#"{"generators":[{"url":"local","sourceIps":["127.0.0.1","0.0.0.0"]}]}"#,
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let rows = events(&out);
    assert!(
        rows.iter().any(|row| row["type"] == "sourceIps"
            && row["generator"] == "local"
            && row["accepted"] == json!(["127.0.0.1"])
            && row["rejected"] == json!(["0.0.0.0"])
            && row["strict"] == false),
        "{out:?}"
    );
}

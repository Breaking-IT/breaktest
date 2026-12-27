use bt_test_support::{HttpServer, Response, TestDir};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn help_and_license_are_available_without_a_project() {
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_bt"))
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap()
    };
    let help = run(&["--help"]);
    for item in [
        "Apache License 2.0",
        "https://breaktest.io",
        "https://www.breakingit.nl/contact",
        "info@breakingit.nl",
    ] {
        assert!(help.contains(item), "{help}");
    }
    let text = include_str!("../../../LICENSE");
    assert_eq!(run(&["license"]), text);
    let json: serde_json::Value =
        serde_json::from_str(&run(&["license", "--format", "json"])).unwrap();
    assert_eq!(json["license"], "Apache-2.0");
    assert_eq!(json["text"], text);
}

/// The flow of the fixture project: one request in a transaction.
const VISIT: &str = "  await vu.transaction('Visit', async () => {\n    await vu.get('/', { name: 'Home' });\n  });";

/// A TypeScript project in `dir`: `flows/main.ts` runs `body` as `main(vu)`, and
/// `breaktest.config.ts` has profile `local` on `address` and test `load` with `workload`.
/// Returns the configuration's path.
fn project(dir: &Path, address: impl std::fmt::Display, body: &str, workload: &str) -> PathBuf {
    std::fs::create_dir_all(dir.join("flows")).unwrap();
    let plan = dir.join("breaktest.config.ts");
    std::fs::write(
        &plan,
        format!(
            r#"import {{ defineProject }} from 'breaktest';
import main from './flows/main';
export default defineProject({{
  name: 'Process test',
  profiles: {{ local: {{ http: {{ baseUrl: 'http://{address}' }} }} }},
  tests: {{ load: {{ duration: '30s', profile: 'local', flows: [{workload}] }} }},
}});
"#
        ),
    )
    .unwrap();
    write_flow(&plan, body);
    plan
}

/// Replaces the flow module of the project at `plan` with one whose `main(vu)` runs `body`.
fn write_flow(plan: &Path, body: &str) {
    write_module(
        plan,
        &format!(
            "import {{ flow }} from 'breaktest';\nexport default flow({{ name: 'main' }}, async (vu) => {{\n{body}\n}});\n"
        ),
    );
}

fn write_module(plan: &Path, source: &str) {
    std::fs::write(plan.with_file_name("flows").join("main.ts"), source).unwrap();
}

/// Replaces `from`, which must be there, in the configuration at `plan`.
fn edit_config(plan: &Path, from: &str, to: &str) {
    let text = std::fs::read_to_string(plan).unwrap();
    assert!(text.contains(from), "{from} is not in {text}");
    std::fs::write(plan, text.replace(from, to)).unwrap();
}

fn fixture() -> (TestDir, PathBuf, PathBuf) {
    fixture_with_delay(Duration::ZERO)
}

/// A project against a server that answers `ok` after `delay`: its folder, the configuration's
/// path and the path for a CSV file.
fn fixture_with_delay(delay: Duration) -> (TestDir, PathBuf, PathBuf) {
    let server = HttpServer::start(move |_| {
        std::thread::sleep(delay);
        Response::ok("ok").close()
    });
    let dir = TestDir::new("process");
    let plan = project(
        &dir,
        server.address(),
        VISIT,
        "{ flow: main, pacing: '10ms' }",
    );
    let csv = dir.join("results.csv");
    (dir, plan, csv)
}

fn events(stdout: Vec<u8>) -> Vec<serde_json::Value> {
    String::from_utf8(stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn local_progress_interval_controls_console_rows() {
    let (_dir, plan, _) = fixture();
    let run = |interval: &str| {
        Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg("run")
            .arg(&plan)
            .args([
                "--test",
                "load",
                "--duration",
                "3s",
                "--progress-interval",
                interval,
            ])
            .env_remove("BT_DB_URL")
            .output()
            .unwrap()
    };
    let invalid = run("0s");
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("at least 1s"));
    let output = run("1s");
    let log = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{log}");
    let rows = log
        .lines()
        .skip_while(|line| !line.starts_with("Timestamp"))
        .skip(1);
    let elapsed: Vec<_> = rows
        .take(2)
        .filter_map(|row| row.split_whitespace().nth(2))
        .collect();
    assert_eq!(elapsed, ["00:01", "00:02"], "{log}");
}

#[test]
fn text_validation_reports_individual_measurements_and_run_reports_intervals() {
    let (_dir, plan, _) = fixture_with_delay(Duration::from_millis(15));
    edit_config(
        &plan,
        "{ flow: main, pacing: '10ms' }",
        "{ flow: main, loops: 1 }",
    );
    write_module(
        &plan,
        r#"import { flow } from 'breaktest';
export default flow({ name: 'main', onError: 'continue' }, async (vu) => {
    await vu.get('/', { name: 'Probe' });
    await vu.get('/', { name: 'Probe', check: { status: 201 } });
    await vu.sleep('12s');
});"#,
    );
    let invoke = |command| {
        Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg(command)
            .arg(&plan)
            .args(["--test", "load"])
            .env_remove("BT_DB_URL")
            .output()
            .unwrap()
    };
    let validation = invoke("validate");
    let text = String::from_utf8(validation.stdout).unwrap();
    assert!(!text.contains("p95"), "{text}");
    let rows: Vec<_> = text
        .lines()
        .filter(|line| line.ends_with("  Probe"))
        .collect();
    assert_eq!(rows.len(), 2, "{text}");
    assert!(rows[0].contains("ok") && rows[1].contains("FAIL"), "{text}");
    for row in rows {
        assert!(row.contains("ms") && row.contains(" B "), "{row}");
    }

    let load = invoke("run");
    let log = String::from_utf8(load.stderr).unwrap();
    assert!(load.status.success(), "{log}");
    let mut lines = log
        .lines()
        .skip_while(|line| !line.starts_with("Timestamp"));
    assert!(lines.next().unwrap().contains("Total errors (%)"));
    let first: Vec<_> = lines.next().unwrap().split_whitespace().collect();
    assert_eq!(first[3], "1", "{log}");
    assert!(first[4].parse::<f64>().unwrap() >= 15.0, "{log}");
    assert!(first[5].parse::<f64>().unwrap() > 0.0, "{log}");
    assert_eq!(&first[6..], ["1", "1", "(50.00%)"], "{log}");
    let idle: Vec<_> = lines.next().unwrap().split_whitespace().collect();
    assert_eq!(&idle[4..], ["—", "0.0", "0", "1", "(50.00%)"], "{log}");
    let summary = String::from_utf8(load.stdout).unwrap();
    assert!(summary.contains("p95"));
    assert_eq!(
        summary.lines().last(),
        Some("No thresholds were configured to validate this run.")
    );
}

#[test]
fn standalone_validate_streams_events_and_csv_and_refuses_overwrite() {
    let (_dir, plan, csv) = fixture();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg("validate")
            .arg(&plan)
            .arg("--events")
            .arg("--csv")
            .arg(&csv)
            .output()
            .unwrap()
    };
    let output = run();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let events = events(output.stdout);
    assert_eq!(events.last().unwrap()["csv"]["rows"], 2);
    let request = events
        .iter()
        .find(|e| e["type"] == "sample" && e["kind"] == "request")
        .unwrap();
    let transaction = events
        .iter()
        .find(|e| e["type"] == "sample" && e["kind"] == "transaction")
        .unwrap();
    assert!(request["transactionId"].as_str().is_some());
    assert_eq!(request["transactionId"], transaction["transactionId"]);
    assert!(request["startMs"].as_f64().unwrap() >= 0.0);
    assert_eq!(request["transactionStartMs"], transaction["startMs"]);
    assert!(transaction["startMs"].as_f64().unwrap() <= request["startMs"].as_f64().unwrap());

    let contents = std::fs::read(&csv).unwrap();
    assert_eq!(String::from_utf8_lossy(&contents).lines().count(), 3);
    assert!(!run().status.success());
    assert_eq!(std::fs::read(&csv).unwrap(), contents);
}

#[test]
fn load_run_uses_the_selected_tests_metrics_precision() {
    let (_dir, plan, _) = fixture_with_delay(Duration::from_micros(2500));
    let dir = plan.parent().unwrap();
    edit_config(
        &plan,
        "load: { duration: '30s', profile: 'local', flows: [{ flow: main, pacing: '10ms' }] }",
        "coarse: { duration: '1s', flows: [{ flow: main, loops: 1 }] }, fine: { duration: '1s', metricsPrecision: 'microseconds', flows: [{ flow: main, loops: 1 }] }",
    );
    for (name, unit, ticks_per_ms) in [("coarse", "ms", 1.0), ("fine", "us", 1000.0)] {
        let csv = dir.join(format!("{name}.csv"));
        let output = Command::new(env!("CARGO_BIN_EXE_bt"))
            .env("BT_STUDIO_RUN_DETAILS", "1")
            .arg("run")
            .arg(&plan)
            .args(["--test", name, "--events", "--workers", "1"])
            .arg("--csv")
            .arg(&csv)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let csv = std::fs::read_to_string(csv).unwrap();
        let mut lines = csv.lines();
        let header = lines.next().unwrap();
        assert!(header.starts_with(&format!("end_time_unix_{unit},")));
        assert!(header.contains(&format!("elapsed_{unit},latency_{unit},connect_{unit}")));
        let row: Vec<_> = lines
            .find(|row| row.contains(",request,"))
            .unwrap()
            .split(',')
            .collect();
        let timestamp: f64 = row[0].parse().unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64();
        assert!(
            (now - timestamp / ticks_per_ms / 1000.0).abs() < 30.0,
            "{header}\n{row:?}"
        );
        let elapsed: f64 = row[6].parse().unwrap();
        let events = events(output.stdout);
        let summary = events
            .iter()
            .find(|event| event["type"] == "summary")
            .unwrap();
        let precision = if unit == "ms" {
            "milliseconds"
        } else {
            "microseconds"
        };
        for kind in ["runClock", "tick", "summary"] {
            let event = events
                .iter()
                .find(|event| event["type"] == kind)
                .unwrap_or_else(|| panic!("missing {kind}: {events:?}"));
            assert_eq!(event["metricsPrecision"], precision);
        }
        let request = summary["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["kind"] == "request")
            .unwrap();
        assert_eq!(request["count"], 1);
        assert_eq!(request["avgMs"].as_f64().unwrap(), elapsed / ticks_per_ms);
    }
}

#[test]
fn terminal_sleep_preserves_iteration_time_and_background_work() {
    let dir = tempfile::tempdir().unwrap();
    let plan = project(dir.path(), "127.0.0.1", "", "{ flow: main, loops: 2 }");
    for (body, name) in [
        ("vu.sample('ready', 1); await vu.sleep('80ms');", "ready"),
        (
            r#"
          await vu.background({key:'worker', onIterationEnd:'stop'}, async bg => {
            await bg.sleep('10ms');
            bg.sample('background', 1);
          });
          await vu.sleep('80ms');
        "#,
            "background",
        ),
    ] {
        write_flow(&plan, body);
        let output = Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg("run")
            .arg(&plan)
            .args(["--test", "load", "--events", "--no-db", "--workers", "1"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let events = events(output.stdout);
        let summary = events.last().unwrap();
        assert_eq!(summary["scriptErrors"], 0, "{events:?}");
        assert!(summary["seconds"].as_f64().unwrap() >= 0.15, "{summary}");
        assert!(
            summary["rows"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["name"] == name && row["count"] == 2),
            "{summary}"
        );
    }
}

#[test]
fn terminal_sleep_keeps_a_udp_socket_bound_until_iteration_end() {
    use std::net::UdpSocket;
    let server = UdpSocket::bind("127.0.0.1:0").unwrap();
    server
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let plan = project(
        dir.path(),
        "127.0.0.1",
        &format!(
            r#"
            const socketId = 'media';
            await vu.udpBind({{socketId, bindAddress:'127.0.0.1', bindPort:0}});
            await vu.udpSend({{socketId, host:'127.0.0.1', port:{}, payload:'ready', timeout:'2s'}});
            await vu.sleep('400ms');
            "#,
            server.local_addr().unwrap().port()
        ),
        "{ flow: main, loops: 1 }",
    );
    let child = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("run")
        .arg(&plan)
        .args(["--test", "load", "--events", "--no-db", "--workers", "1"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let (_, peer) = server.recv_from(&mut [0; 32]).unwrap();
    server.send_to(b"ok", peer).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let during_sleep = UdpSocket::bind(peer);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let events = events(output.stdout);
    assert_eq!(events.last().unwrap()["scriptErrors"], 0, "{events:?}");
    assert_eq!(
        during_sleep.unwrap_err().kind(),
        std::io::ErrorKind::AddrInUse
    );
}

#[test]
fn calling_another_flow_keeps_its_final_sleep_inside_the_caller() {
    let dir = tempfile::tempdir().unwrap();
    let plan = project(dir.path(), "127.0.0.1", "", "{ flow: main, loops: 1 }");
    write_module(
        &plan,
        r#"
        import {flow} from 'breaktest';
        const helper = flow({name:'helper'}, async vu => { await vu.sleep('80ms'); });
        export default flow({name:'main'}, async vu => {
            const start = Date.now();
            await helper(vu);
            vu.sample('inside caller', Date.now()-start);
        });
    "#,
    );
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("run")
        .arg(&plan)
        .args(["--test", "load", "--events", "--no-db", "--workers", "1"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let events = events(output.stdout);
    let summary = events.last().unwrap();
    assert!(
        summary["rows"][0]["avgMs"].as_f64().unwrap() >= 70.0,
        "{summary}"
    );
}

#[test]
fn studio_reports_during_setup_load_and_teardown() {
    let dir = tempfile::tempdir().unwrap();
    let plan = project(
        dir.path(),
        "127.0.0.1",
        "vu.sample('started', 1); await vu.sleep('1100ms');",
        "{ flow: main, loops: 1 }",
    );
    edit_config(
        &plan,
        "flows: [",
        "setup: [main], teardown: [main], flows: [",
    );
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .env("BT_STUDIO_RUN_DETAILS", "1")
        .arg("run")
        .arg(&plan)
        .args(["--test", "load", "--events", "--no-db", "--workers", "1"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let events = events(output.stdout);
    let counts: Vec<_> = events
        .iter()
        .filter(|e| e["type"] == "tick")
        .skip(1)
        .take(3)
        .map(|tick| tick["rows"][0]["count"].as_u64())
        .collect();
    assert_eq!(counts, [Some(1); 3], "{events:?}");
}

#[test]
fn studio_starts_with_a_vu_and_reports_complete_intervals_from_the_first_second() {
    let (_dir, plan, _) = fixture_with_delay(Duration::from_millis(35));
    edit_config(&plan, "duration: '30s'", "duration: '3s'");
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .env("BT_STUDIO_RUN_DETAILS", "1")
        .arg("run")
        .arg(&plan)
        .args(["--test", "load", "--events", "--control", "--workers", "1"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let events = events(output.stdout);
    let workload = events
        .iter()
        .find(|event| event["type"] == "workloadStarted")
        .unwrap();
    assert_eq!(workload["durationSeconds"].as_f64(), Some(3.0));
    assert!(workload["startMs"].as_u64().is_some());
    let ticks: Vec<_> = events.iter().filter(|e| e["type"] == "tick").collect();
    assert_eq!(ticks[0]["users"], 1);
    assert_eq!(ticks[0]["requests"], 0);
    assert!(ticks[0]["rows"].as_array().unwrap().is_empty());
    assert!(events.iter().all(|event| event["type"] != "rawPoints"));
    let first_interval = ticks[1];
    assert!(
        (first_interval["seconds"].as_f64().unwrap() - ticks[0]["seconds"].as_f64().unwrap() - 1.0)
            .abs()
            < 1e-6
    );
    let first_row = first_interval["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "request")
        .unwrap();
    assert!(first_row["count"].as_u64().unwrap() > 1);
    let mut total = 0;
    for tick in ticks {
        for row in tick["rows"].as_array().unwrap() {
            assert!(row["points"].as_array().unwrap().is_empty());
            if row["kind"] == "request" {
                total += row["count"].as_u64().unwrap();
            }
        }
    }
    let summary = events.iter().find(|e| e["type"] == "summary").unwrap();
    assert_eq!(total, summary["requests"].as_u64().unwrap());
}

#[test]
fn live_and_final_percentiles_accumulate_separately_for_each_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let plan = project(
        dir.path(),
        listener.local_addr().unwrap(),
        r#"
      await vu.transaction("First", async () => {
        vu.sample("Shared", 12);
        await vu.get("/", { name: "HTTP smoke" });
        vu.sample("Shared", 60);
      });
      await vu.transaction("Second", async () => {
        vu.sample("Shared", 120);
      });
      vu.sample("Shared", 150);
      vu.sample("Failed only", 999, false);
    "#,
        "{ flow: main, loops: 1 }",
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_bt"))
        .env("BT_STUDIO_RUN_DETAILS", "1")
        .arg("run")
        .arg(&plan)
        .args(["--test", "load", "--events", "--workers", "2"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut events = Vec::new();
    let mut released = false;
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let event: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
        if !released
            && event["type"] == "tick"
            && event["finished"] == false
            && event["rows"].as_array().is_some_and(|rows| {
                rows.iter()
                    .any(|row| row["name"] == "Shared" && row["parent"] == "First")
            })
        {
            // The two samples belong in different reporting intervals. Complete the HTTP
            // request only once the CLI has actually published the first sample.
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            assert!(socket.read(&mut request).unwrap() > 0);
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .unwrap();
            released = true;
        }
        events.push(event);
    }
    assert!(child.wait().unwrap().success());
    assert!(
        released,
        "no live percentile was published during the first transaction"
    );
    let summary = events.last().unwrap();
    let first_tick = events
        .iter()
        .find(|event| {
            event["type"] == "tick"
                && event["rows"]
                    .as_array()
                    .is_some_and(|rows| !rows.is_empty())
        })
        .unwrap();
    assert_eq!(first_tick["finished"], false);
    assert!(
        first_tick["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["parent"] == "First" && row["p50Ms"].is_number())
    );
    let rows = summary["rows"].as_array().unwrap();
    let failed = rows.iter().find(|r| r["name"] == "Failed only").unwrap();
    assert_eq!(failed["errors"], 1);
    assert!(failed["p50Ms"].is_null() && failed["p95Ms"].is_null() && failed["p99Ms"].is_null());
    assert_eq!(rows.iter().filter(|row| row["name"] == "Shared").count(), 3);
    for parent in [Some("First"), Some("Second"), None] {
        let matches =
            |row: &&serde_json::Value| row["name"] == "Shared" && row["parent"].as_str() == parent;
        let row = rows.iter().find(matches).unwrap();
        let ticks: Vec<_> = events
            .iter()
            .filter(|event| event["type"] == "tick")
            .flat_map(|event| event["rows"].as_array().unwrap())
            .filter(matches)
            .collect();
        let count = if parent == Some("First") { 2 } else { 1 };
        assert_eq!(ticks.len(), count);
        assert_eq!(row["count"], count);
        for tick in &ticks {
            assert_eq!(tick["latencyBins"], serde_json::json!([[tick["maxMs"], 1]]));
        }
        if parent == Some("First") {
            assert_eq!(row["p50Ms"], 36.0);
            assert!((row["p95Ms"].as_f64().unwrap() - 57.6).abs() < 1e-10);
        } else {
            assert_eq!(row["p50Ms"], ticks[0]["maxMs"], "{row}");
        }
        for percentile in ["p50Ms", "p95Ms", "p99Ms"] {
            assert_eq!(row[percentile], ticks[count - 1][percentile], "{row}");
        }
    }
}

#[test]
fn standalone_stop_flushes_csv_before_exit() {
    check_load_stop(false);
}

#[test]
fn standalone_stop_wakes_sleep_and_skips_the_next_request() {
    check_load_stop(true);
}

fn check_load_stop(during_sleep: bool) {
    let (_dir, plan, csv) = fixture();
    // Stop during an iteration must skip the rest of the flow and pending ramp-up users.
    if during_sleep {
        write_flow(
            &plan,
            &format!("{VISIT}\n  await vu.sleep('20s');\n  await vu.get('/after-stop');"),
        );
    }
    edit_config(
        &plan,
        "{ flow: main, pacing: '10ms' }",
        "{ flow: main, stages: [{ users: 2, ramp: '20s' }], pacing: '10s' }",
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("run")
        .arg(&plan)
        .args(["--test", "load", "--events", "--control", "--workers", "1"])
        .arg("--csv")
        .arg(&csv)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut events = Vec::new();
        for line in BufReader::new(stdout).lines() {
            let event: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
            if event["type"] == "tick"
                && event["rows"]
                    .as_array()
                    .is_some_and(|rows| rows.iter().any(|row| row["kind"] == "request"))
            {
                let _ = tx.send(());
            }
            events.push(event);
        }
        events
    });
    if rx.recv_timeout(Duration::from_secs(10)).is_err() {
        let _ = child.kill();
        panic!("no live events from standalone engine");
    }
    child.stdin.as_mut().unwrap().write_all(b"stop\n").unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("engine did not drain and exit");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let events = reader.join().unwrap();
    if during_sleep {
        let first = events
            .iter()
            .find(|event| {
                event["type"] == "tick"
                    && event["rows"]
                        .as_array()
                        .is_some_and(|rows| !rows.is_empty())
            })
            .unwrap();
        assert!(first["seconds"].as_f64().unwrap() < 1.0, "{first}");
        assert_eq!(first["rows"][0]["name"], "Home");
        assert_eq!(first["rows"][0]["count"], 1);
        assert_eq!(
            events
                .iter()
                .filter(|event| event["type"] == "tick")
                .flat_map(|event| event["rows"].as_array().unwrap())
                .filter(|row| row["kind"] == "request")
                .map(|row| row["count"].as_u64().unwrap())
                .sum::<u64>(),
            1
        );
    }
    let summary = events.last().unwrap();
    assert_eq!(summary["type"], "summary");
    let rows = summary["csv"]["rows"].as_u64().unwrap();
    if during_sleep {
        assert_eq!(summary["requests"], 1);
    }
    assert!(rows > 0);
    assert_eq!(
        std::fs::read_to_string(&csv).unwrap().lines().count() as u64,
        rows + 1
    );
}

#[test]
fn validation_skips_think_time_and_streams_before_slow_response() {
    let (_dir, plan, csv) = fixture_with_delay(Duration::from_secs(3));
    write_flow(&plan, &format!("  await vu.sleep('30s');\n{VISIT}"));
    let mut child = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("validate")
        .arg(&plan)
        .arg("--events")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            tx.send(serde_json::from_str::<serde_json::Value>(&line.unwrap()).unwrap())
                .unwrap();
        }
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let event = match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(event) => event,
            Err(_) => {
                let _ = child.kill();
                panic!("validation did not start requests immediately");
            }
        };
        assert_ne!(
            event["type"], "sample",
            "request must be announced before completion"
        );
        if event["type"] == "requestStart" {
            assert_eq!(event["name"], "Home");
            break;
        }
    }
    let tick = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(tick["type"], "tick");
    assert_eq!(tick["requests"], 0);
    assert!(child.wait().unwrap().success());
    reader.join().unwrap();
    let events: Vec<_> = rx.try_iter().collect();
    assert!(events.iter().any(|e| e["type"] == "sample"));
    assert_eq!(events.last().unwrap()["type"], "summary");
    assert!(!csv.exists());
}

#[test]
fn validation_error_override_and_source_paths_work_with_duplicate_names() {
    let (_dir, plan, _) = fixture();
    write_flow(
        &plan,
        "  await vu.transaction('Visit', async () => {\n    await vu.get('/', { name: 'Same', check: { status: 201 } });\n    await vu.get('/', { name: 'Same' });\n  });",
    );
    let source = std::fs::read(plan.with_file_name("flows").join("main.ts")).unwrap();
    // A source path names the module and the byte range of the call in it.
    let call = |event: &serde_json::Value| -> String {
        let path = &event["sourcePath"];
        assert_eq!(
            (&path[0], &path[1]),
            (
                &serde_json::json!("@ts"),
                &serde_json::json!("flows/main.ts")
            ),
            "{event}"
        );
        let [start, end] =
            [&path[2], &path[3]].map(|n| n.as_str().unwrap().parse::<usize>().unwrap());
        String::from_utf8_lossy(&source[start..end]).into_owned()
    };
    // A flow stops its iteration at a failed request unless told to go on.
    let by_default = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("validate")
        .arg(&plan)
        .arg("--events")
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8(by_default.stdout)
            .unwrap()
            .lines()
            .filter(|line| line.contains("\"type\":\"sample\"")
                && line.contains("\"kind\":\"request\""))
            .count(),
        1
    );
    for (policy, expected) in [("continue", 2), ("stop", 1), ("stopTest", 1)] {
        let output = Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg("validate")
            .arg(&plan)
            .args(["--events", "--on-error", policy])
            .output()
            .unwrap();
        assert!(!output.status.success());
        let events = events(output.stdout);
        let requests: Vec<_> = events
            .iter()
            .filter(|e| e["type"] == "sample" && e["kind"] == "request")
            .collect();
        assert_eq!(requests.len(), expected, "{policy}");
        assert_eq!(
            call(requests[0]),
            "vu.get('/', { name: 'Same', check: { status: 201 } })"
        );
        if expected == 2 {
            assert_eq!(call(requests[1]), "vu.get('/', { name: 'Same' })");
        }
        assert!(
            events.iter().any(|e| e["type"] == "sample"
                && e["kind"] == "transaction"
                && e["name"] == "Visit")
        );
    }
}

#[test]
fn parameters_from_the_file_and_the_cli_reach_configuration_inputs() {
    let (_dir, plan, _) = fixture();
    edit_config(
        &plan,
        "import { defineProject }",
        "import { defineProject, env }",
    );
    edit_config(
        &plan,
        "' } } },",
        "' }, variables: { label: env('label', 'missing'), other: env('other', 'fallback') } } },",
    );
    write_flow(
        &plan,
        "  await vu.get('/', { name: `${vu.vars.label}-${vu.vars.other}` });",
    );
    let file = plan.with_file_name("parameters.json");
    std::fs::write(&file, r#"{"label": "from-file", "other": 42}"#).unwrap();
    let checked = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("check")
        .arg(&plan)
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stdout)
    );
    let validate = |extra: &[&std::ffi::OsStr]| {
        let output = Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg("validate")
            .arg(&plan)
            .args(extra)
            .arg("--events")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        events(output.stdout)
            .into_iter()
            .find(|e| e["type"] == "sample")
            .unwrap()["name"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(validate(&[]), "missing-fallback");
    assert_eq!(
        validate(&["--param-file".as_ref(), file.as_os_str()]),
        "from-file-42"
    );
    assert_eq!(
        validate(&[
            "--param-file".as_ref(),
            file.as_os_str(),
            "--param".as_ref(),
            "label=override=a".as_ref()
        ]),
        "override=a-42"
    );
    // A parameter or secret file that is not JSON is refused and says JSON is expected.
    let old = plan.with_file_name("parameters.yaml");
    std::fs::write(&old, "label: from-file\n").unwrap();
    for (flag, said) in [
        ("--param-file", "parameters are not valid JSON"),
        ("--secret-file", "expected a JSON name/value mapping"),
    ] {
        let refused = Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg("validate")
            .arg(&plan)
            .arg(flag)
            .arg(&old)
            .output()
            .unwrap();
        assert!(!refused.status.success());
        assert!(
            String::from_utf8_lossy(&refused.stderr).contains(said),
            "{flag}: {}",
            String::from_utf8_lossy(&refused.stderr)
        );
    }
    for arg in ["missing-equals", "=no-name"] {
        let failed = Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg("validate")
            .arg(&plan)
            .args(["--param", arg])
            .output()
            .unwrap();
        assert!(!failed.status.success());
    }
}

#[test]
fn validation_reports_destination_ip_when_tls_connect_times_out() {
    // TCP accepts the connection, but no server completes the TLS handshake.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let plan = project(
        dir.path(),
        address,
        &format!(
            "await vu.get('https://target.test:{}/', {{hosts: {{'target.test': '127.0.0.1'}}, connectTimeout: '200ms'}});",
            address.port()
        ),
        "{ flow: main, loops: 1 }",
    );
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("validate")
        .arg(plan)
        .arg("--events")
        .output()
        .unwrap();
    let records = events(output.stdout);
    let sample = records
        .iter()
        .find(|event| event["type"] == "sample")
        .unwrap();
    assert!(
        sample["error"].as_str().unwrap().contains("timed out"),
        "{sample}"
    );
    assert_eq!(sample["attemptedIp"], "127.0.0.1");
    assert!(sample["responseStats"].is_null());
}

#[test]
fn validation_reports_compressed_body_timings_and_reused_socket() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let body: &[u8] = &[
            31, 139, 8, 0, 0, 0, 0, 0, 2, 255, 171, 86, 202, 77, 45, 46, 78, 76, 79, 85, 178, 82,
            202, 72, 205, 201, 201, 87, 24, 37, 137, 33, 149, 106, 1, 213, 253, 237, 40, 58, 1, 0,
            0,
        ];
        for _ in 0..2 {
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                socket.read_exact(&mut byte).unwrap();
                head.push(byte[0]);
            }
            std::thread::sleep(Duration::from_millis(20));
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
            std::thread::sleep(Duration::from_millis(30));
            socket.write_all(body).unwrap();
        }
    });
    let dir = bt_test_support::TestDir::new("stats");
    let plan = project(
        &dir,
        address,
        "  await vu.get('/', { name: 'First' });\n  await vu.get('/', { name: 'Second' });",
        "{ flow: main, loops: 1 }",
    );
    let csv = dir.join("samples.csv");
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("validate")
        .arg(&plan)
        .arg("--events")
        .arg("--csv")
        .arg(&csv)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    server.join().unwrap();
    let all = events(output.stdout);
    let summary = all.iter().find(|e| e["type"] == "summary").unwrap();
    let events: Vec<_> = all.iter().filter(|e| e["type"] == "sample").collect();
    let csv_text = std::fs::read_to_string(&csv).unwrap();
    let csv_rows: Vec<Vec<_>> = csv_text
        .lines()
        .skip(1)
        .map(|line| line.split(',').collect())
        .collect();
    assert_eq!(events.len(), 2);
    let first = &events[0]["responseStats"];
    let second = &events[1]["responseStats"];
    assert_eq!(first["reused"], false);
    assert!(first["dnsMs"].is_null());
    assert!(first["connectionMs"].is_number());
    assert!(first["sslMs"].is_null());
    assert!(first["tlsVersion"].is_null());
    assert_eq!(first["destination"], address.to_string());
    assert!(first["source"].as_str().unwrap().starts_with("127.0.0.1:"));
    assert_eq!(second["reused"], true);
    assert!(second["dnsMs"].is_null());
    assert!(second["connectionMs"].is_null());
    assert_eq!(first["source"], second["source"]);
    for (event, row) in events.iter().zip(&csv_rows) {
        assert_eq!(event["attemptedIp"], "127.0.0.1");
        let csv_us: u64 = row[6].parse().unwrap();
        assert!((csv_us as f64 / 1000.0 - event["ms"].as_f64().unwrap()).abs() < 0.001);
        let aggregate = summary["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["name"] == event["name"])
            .unwrap();
        assert_eq!(aggregate["avgMs"].as_f64().unwrap(), csv_us as f64 / 1000.0);
        for field in ["p50Ms", "p95Ms", "p99Ms"] {
            assert_eq!(aggregate[field], (csv_us / 1000) as f64);
        }
        let stats = &event["responseStats"];
        assert_eq!(stats["encodedBytes"], 43);
        assert_eq!(stats["decodedBytes"], 314);
        assert_eq!(stats["compression"], "gzip");
        assert!(stats["ttfbMs"].as_f64().unwrap() >= 15.0);
        assert!(stats["receiveMs"].as_f64().unwrap() >= 25.0);
        let total: f64 = [
            "dnsMs",
            "connectionMs",
            "sslMs",
            "gapMs",
            "waitMs",
            "receiveMs",
            "priorMs",
        ]
        .iter()
        .map(|field| stats[field].as_f64().unwrap_or(0.0))
        .sum();
        assert!((stats["totalMs"].as_f64().unwrap() - event["ms"].as_f64().unwrap()).abs() < 0.001);
        assert!(stats["overheadMs"].as_f64().unwrap() > 0.0);
        assert!((stats["totalMs"].as_f64().unwrap() - total).abs() < 0.001);
        assert_eq!(event["responseBody"].as_str().unwrap().len(), 314);
    }
}

#[test]
fn response_retention_is_visible_in_validation_and_report_filters_csv() {
    let (_dir, plan, csv) = fixture();
    write_flow(
        &plan,
        r#"  await vu.transaction('Visit', async () => {
    await vu.get('/', { name: 'Keep' });
    await vu.get('/', { name: 'Discard', response: 'discard' });
    await vu.get('/', { name: 'Default' });
    await vu.get('/', { name: 'Bad', check: { contains: 'missing' } });
    await vu.get('/', { name: 'Hidden', report: 'never' });
    await vu.get('/', { name: 'HiddenSuccess', report: 'onError' });
  });"#,
    );
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("validate")
        .arg(&plan)
        .args(["--events", "--on-error", "continue", "--csv"])
        .arg(&csv)
        .output()
        .unwrap();
    let events = events(output.stdout);
    let samples = events
        .iter()
        .filter(|e| e["type"] == "sample")
        .collect::<Vec<_>>();
    let sample = |name: &str| {
        samples
            .iter()
            .find(|e| e["name"] == name)
            .unwrap_or_else(|| panic!("no {name}: {samples:?}"))
    };
    assert_eq!(sample("Keep")["responseBody"], "ok");
    assert_eq!(sample("Discard")["responseBody"], "ok");
    // Validation keeps the body of a request that does not say, and of a failed one.
    assert_eq!(sample("Default")["responseBody"], "ok");
    assert_eq!(sample("Bad")["responseBody"], "ok");
    let rows = std::fs::read_to_string(csv).unwrap();
    assert!(!rows.contains("Hidden"), "{rows}");
    assert_eq!(rows.lines().count(), 6, "{rows}");
}

#[test]
fn validation_csv_stdout_contains_only_csv() {
    let (_dir, plan, _) = fixture();
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("validate")
        .arg(&plan)
        .args(["--csv", "-"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<_> = stdout.lines().collect();
    assert!(lines[0].starts_with("end_time_unix_us,kind,name,"));
    assert_eq!(lines.len(), 3);
    assert!(lines[1].contains(",request,Home,"));
    assert!(lines[2].contains(",transaction,Visit,"));
    let conflict = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("validate")
        .arg(&plan)
        .args(["--csv", "-", "--events"])
        .output()
        .unwrap();
    assert!(!conflict.status.success());
    assert!(conflict.stdout.is_empty());
}

#[test]
fn validation_stop_interrupts_parallel_requests_and_skips_teardown() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (sent, accepted) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            socket.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
        sent.send(()).unwrap();
        // Never respond: stopping must cancel the read rather than wait for a response timeout.
        let mut byte = [0];
        let _ = socket.read(&mut byte);
    });
    let dir = bt_test_support::TestDir::new("cancel");
    let plan = project(&dir, address, "", "{ flow: main, loops: 1 }");
    edit_config(&plan, "' } } },", "', responseTimeout: '30s' } } },");
    write_module(
        &plan,
        r#"import { flow } from 'breaktest';
export default flow({
  name: 'main',
  teardown: async (vu) => { await vu.get('/', { name: 'must-not-cleanup' }); },
}, async (vu) => {
  await vu.parallel([
    () => vu.get('/', { name: 'hanging' }),
    () => vu.get('/', { name: 'also-hanging' }),
  ]);
  await vu.get('/', { name: 'must-not-run' });
});
"#,
    );
    let csv = dir.join("results.csv");
    let mut child = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("validate")
        .arg(&plan)
        .args(["--control", "--events"])
        .arg("--csv")
        .arg(&csv)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if accepted.recv_timeout(Duration::from_secs(10)).is_err() {
        let _ = child.kill();
        panic!(
            "validation never reached the test server: {}",
            String::from_utf8_lossy(&child.wait_with_output().unwrap().stderr)
        );
    }
    let start = Instant::now();
    child.stdin.as_mut().unwrap().write_all(b"stop\n").unwrap();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(2) {
            let _ = child.kill();
            panic!("validation ignored Stop");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    // Stopped by the user, nothing failed before: a clean exit.
    assert!(
        output.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!stdout.contains("must-not-run"));
    assert!(!stdout.contains("must-not-cleanup"));
    // The two requests Stop cut off are no samples and no failures: the summary counts them
    // as interrupted, and the CSV has only its header.
    let events = events(stdout.into_bytes());
    assert!(!events.iter().any(|e| e["type"] == "sample"), "{events:?}");
    let summary = events
        .iter()
        .find(|e| e["type"] == "summary")
        .expect("summary");
    assert_eq!(
        (
            summary["errors"].as_u64(),
            summary["requests"].as_u64(),
            summary["interrupted"].as_u64()
        ),
        (Some(0), Some(0), Some(2)),
        "{summary}"
    );
    assert_eq!(std::fs::read_to_string(csv).unwrap().lines().count(), 1);
    server.join().unwrap();
}

#[test]
fn validation_stopped_after_a_real_failure_still_fails() {
    // `/fail` answers 500 at once; any other request is never answered.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (sent, accepted) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for mut socket in listener.incoming().flatten() {
            let sent = sent.clone();
            std::thread::spawn(move || {
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    if socket.read_exact(&mut byte).is_err() {
                        return;
                    }
                    head.push(byte[0]);
                }
                if head.starts_with(b"GET /fail") {
                    let _ = socket.write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    return;
                }
                let _ = sent.send(());
                let mut byte = [0];
                let _ = socket.read(&mut byte);
            });
        }
    });
    let dir = bt_test_support::TestDir::new("stop-failed");
    let plan = project(&dir, address, "", "{ flow: main, loops: 1 }");
    edit_config(&plan, "' } } },", "', responseTimeout: '30s' } } },");
    write_module(
        &plan,
        r#"import { flow } from 'breaktest';
export default flow({ name: 'main', onError: 'continue' }, async (vu) => {
  await vu.get('/fail', { name: 'Broken' });
  await vu.get('/hang', { name: 'hanging' });
});
"#,
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("validate")
        .arg(&plan)
        .args(["--control", "--events"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if accepted.recv_timeout(Duration::from_secs(10)).is_err() {
        let _ = child.kill();
        panic!(
            "validation never reached the hanging request: {}",
            String::from_utf8_lossy(&child.wait_with_output().unwrap().stderr)
        );
    }
    child.stdin.as_mut().unwrap().write_all(b"stop\n").unwrap();
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(2) {
            let _ = child.kill();
            panic!("validation ignored Stop");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    let events = events(output.stdout);
    // The failure before Stop counts; the request Stop cut off does not.
    assert!(!output.status.success(), "{events:?}");
    let summary = events
        .iter()
        .find(|e| e["type"] == "summary")
        .expect("summary");
    assert_eq!(
        (
            summary["errors"].as_u64(),
            summary["requests"].as_u64(),
            summary["interrupted"].as_u64()
        ),
        (Some(1), Some(1), Some(1)),
        "{summary}"
    );
}

#[test]
fn validate_without_tests_runs_each_flow_once() {
    let (_dir, plan, _) = fixture();
    let config = std::fs::read_to_string(&plan).unwrap();
    let config = format!(
        "{}  flows: {{ main, second }},\n  tests: {{}},\n}});\n",
        config.split("  tests:").next().unwrap()
    )
    .replace(
        "import main from './flows/main';",
        "import main from './flows/main';\nimport second from './flows/second';",
    );
    std::fs::write(&plan, &config).unwrap();
    std::fs::write(plan.with_file_name("flows").join("second.ts"), "import { flow } from 'breaktest';\nexport default flow({ name: 'second' }, async (vu) => {\n  await vu.get('/second', { name: 'Second' });\n});\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("validate")
        .arg(&plan)
        .arg("--events")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let events = events(output.stdout);
    let requests: Vec<_> = events
        .iter()
        .filter(|e| e["type"] == "sample" && e["kind"] == "request")
        .collect();
    assert_eq!(requests.len(), 2, "{events:?}");
    assert_eq!(std::fs::read_to_string(&plan).unwrap(), config);
    for args in [vec!["run"], vec!["validate", "--test", "missing"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_bt"))
            .args(args)
            .arg(&plan)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("test"));
    }
}

#[test]
fn import_curl_sends_what_the_command_sends() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        for mut socket in listener.incoming().flatten() {
            socket
                .set_read_timeout(Some(Duration::from_millis(500)))
                .unwrap();
            let mut seen = Vec::new();
            let mut buf = [0; 4096];
            while let Ok(n) = socket.read(&mut buf) {
                if n == 0 {
                    break;
                }
                seen.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&seen);
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let length = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if body.len() >= length {
                        break;
                    }
                }
            }
            let _ = tx.send(String::from_utf8_lossy(&seen).into_owned());
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
        }
    });
    let dir = bt_test_support::TestDir::new("curl-cli");
    let _ = std::fs::remove_dir_all(dir.join("plan"));
    let plan = dir.join("plan");
    let command = format!(
        "curl 'http://{address}/api/items?x=1' -X PATCH -H 'X-Token: abc' -b 'sid=42' --data-raw '{{\"n\":1}}' -H 'Content-Type: application/json'"
    );
    // An import makes a project folder, never a plan file.
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .args(["import-curl", &command, "--out"])
        .arg(dir.join("plan.yaml"))
        .output()
        .unwrap();
    assert!(
        !output.status.success()
            && String::from_utf8_lossy(&output.stderr).contains("an import makes a project"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!dir.join("plan.yaml").exists());
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .args(["import-curl", &command, "--out"])
        .arg(&plan)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("validate")
        .arg(&plan)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let sent = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let lower = sent.to_ascii_lowercase();
    assert!(sent.starts_with("PATCH /api/items?x=1 HTTP/1.1"), "{sent}");
    assert!(
        lower.contains("x-token: abc")
            && lower.contains("cookie: sid=42")
            && lower.contains("content-type: application/json"),
        "{sent}"
    );
    assert!(sent.ends_with("{\"n\":1}"), "{sent}");
}

/// A server that hands out a new CSRF token with every form and accepts only the latest.
fn token_server() -> std::net::SocketAddr {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let mut issued = 0u32;
        for mut socket in listener.incoming().flatten() {
            socket
                .set_read_timeout(Some(Duration::from_millis(500)))
                .unwrap();
            let mut seen = Vec::new();
            let mut buf = [0; 4096];
            while let Ok(n) = socket.read(&mut buf) {
                if n == 0 {
                    break;
                }
                seen.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&seen);
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let length = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if body.len() >= length {
                        break;
                    }
                }
            }
            let text = String::from_utf8_lossy(&seen).into_owned();
            let (status, body) = if text.starts_with("GET /form") {
                issued += 1;
                (
                    "200 OK",
                    format!(
                        r#"<form><input type="hidden" name="_csrf" value="live-token-{issued:06}"></form>"#
                    ),
                )
            } else if text.ends_with(&format!("_csrf=live-token-{issued:06}&item=7")) {
                ("200 OK", "saved".to_owned())
            } else {
                ("403 Forbidden", "bad token".to_owned())
            };
            let _ = socket.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
        }
    });
    address
}

#[test]
fn har_import_correlates_a_csrf_token_so_the_replay_passes() {
    let address = token_server();
    let dir = bt_test_support::TestDir::new("har-correlate");
    let har = serde_json::json!({"log": {"entries": [
        {"startedDateTime": "2026-11-10T10:00:00.000Z", "time": 20, "serverIPAddress": "127.0.0.1",
         "request": {"method": "GET", "url": format!("http://{address}/form"), "headers": []},
         "response": {"status": 200, "headers": [{"name": "Content-Type", "value": "text/html"}],
                      "content": {"mimeType": "text/html", "text": r#"<form><input type="hidden" name="_csrf" value="recorded-token-1"></form>"#}}},
        {"startedDateTime": "2026-11-10T10:00:01.000Z", "time": 20, "serverIPAddress": "127.0.0.1",
         "request": {"method": "POST", "url": format!("http://{address}/save"), "headers": [{"name": "Content-Type", "value": "application/x-www-form-urlencoded"}],
                     "postData": {"mimeType": "application/x-www-form-urlencoded", "text": "_csrf=recorded-token-1&item=7"}},
         "response": {"status": 200, "headers": [], "content": {"mimeType": "text/plain", "text": "saved"}}},
    ]}});
    let file = dir.join("recording.har");
    std::fs::write(&file, har.to_string()).unwrap();
    let import = |out: &str, extra: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg("import-har")
            .arg(&file)
            .arg("--out")
            .arg(dir.join(out))
            .args(["--delay", "none"])
            .args(extra)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg("validate")
            .arg(dir.join(out))
            .output()
            .unwrap()
    };
    let _ = std::fs::remove_dir_all(dir.join("correlated"));
    let _ = std::fs::remove_dir_all(dir.join("recorded"));
    let flow = dir.join("correlated/flows/recording.ts");
    let correlated = import("correlated", &[]);
    assert!(
        correlated.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&correlated.stdout),
        std::fs::read_to_string(&flow).unwrap()
    );
    assert!(
        std::fs::read_to_string(&flow)
            .unwrap()
            .contains("vu.vars.spring_csrf_token")
    );
    let recorded = import("recorded", &["--no-correlate"]);
    assert!(
        !recorded.status.success(),
        "the recorded token is refused: {}",
        String::from_utf8_lossy(&recorded.stdout)
    );
    let listed = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("import-har")
        .arg(&file)
        .arg("--correlations")
        .output()
        .unwrap();
    let proposals: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(proposals[0]["id"], "spring-csrf-token@0:1");
    assert_eq!(proposals[0]["targetLabels"][0], "POST /save");
}

#[test]
fn record_proxies_marks_transactions_from_stdin_and_writes_the_plan() {
    let address = token_server();
    let dir = bt_test_support::TestDir::new("record-cli");
    let mut child = Command::new(env!("CARGO_BIN_EXE_bt"))
        .args(["record", "--port", "0", "--name", "Shop", "--out"])
        .arg(dir.join("plan"))
        .arg("--ca-dir")
        .arg(dir.join("ca"))
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut stderr = BufReader::new(child.stderr.take().unwrap());
    let mut line = String::new();
    stderr.read_line(&mut line).unwrap();
    let proxy = line
        .trim()
        .strip_prefix("Recording on ")
        .and_then(|r| r.split_whitespace().next())
        .expect(&line)
        .to_owned();
    let mut stdin = child.stdin.take().unwrap();
    let send = |raw: String| {
        let mut socket = std::net::TcpStream::connect(&proxy).unwrap();
        socket.write_all(raw.as_bytes()).unwrap();
        let mut out = String::new();
        let _ = socket.read_to_string(&mut out);
        out
    };
    // Each line is a transaction name; wait until the recorder has taken it.
    let mut mark = |name: &str| {
        writeln!(stdin, "{name}").unwrap();
        let mut seen = String::new();
        stderr.read_line(&mut seen).unwrap();
        while !seen.contains(&format!("transaction `{name}`")) {
            seen.clear();
            stderr.read_line(&mut seen).unwrap();
        }
    };
    mark("Open form");
    assert!(
        send(format!(
            "GET http://{address}/form HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n"
        ))
        .contains("live-token-")
    );
    mark("Save");
    send(format!(
        "POST http://{address}/save HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 30\r\nConnection: close\r\n\r\n_csrf=live-token-000001&item=7"
    ));
    writeln!(stdin, "stop").unwrap();
    let status = child.wait().unwrap();
    assert!(status.success());
    // A project: the flow `flows/shop.ts`, named after the recording.
    let plan = std::fs::read_to_string(dir.join("plan/flows/shop.ts")).unwrap();
    assert!(
        plan.contains("vu.transaction(\"Open form\"")
            && plan.contains("vu.transaction(\"Save\"")
            && plan.contains("vu.vars.spring_csrf_token"),
        "{plan}"
    );
    assert!(
        dir.join("plan/shop.har").is_file()
            && std::fs::read_dir(dir.join("ca"))
                .unwrap()
                .flatten()
                .any(|entry| entry.path().extension().is_some_and(|ext| ext == "cer"))
    );
    // The recorded plan replays: the token is taken from the form each time.
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("validate")
        .arg(dir.join("plan"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{plan}",
        String::from_utf8_lossy(&output.stdout)
    );
    // What was recorded is kept beside the plan, and a validation run for the Studio names
    // the recording of each request.
    let store = dir.join("plan/recorded");
    let stored: Vec<String> = std::fs::read_dir(&store)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".json"))
        .collect();
    assert_eq!(stored.len(), 2, "{stored:?}");
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("validate")
        .arg(dir.join("plan"))
        .arg("--events")
        .output()
        .unwrap();
    let events: Vec<serde_json::Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let requests: Vec<_> = events
        .iter()
        .filter(|e| e["type"] == "sample" && e["kind"] == "request")
        .collect();
    assert_eq!(requests.len(), 2);
    for request in &requests {
        let recording: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(
                store.join(format!("{}.json", request["rec"].as_str().expect("rec"))),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            recording["request"]["url"]
                .as_str()
                .unwrap()
                .split('?')
                .next(),
            request["url"].as_str().unwrap().split('?').next()
        );
    }
    let form: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            store.join(format!("{}.json", requests[0]["rec"].as_str().unwrap())),
        )
        .unwrap(),
    )
    .unwrap();
    assert!(
        form["response"]["body"]["text"]
            .as_str()
            .unwrap()
            .contains("live-token-"),
        "{form}"
    );
}

#[test]
fn validation_events_carry_the_variables_after_each_request_and_what_it_changed() {
    let (_dir, plan, _) = fixture();
    edit_config(
        &plan,
        "' } } },",
        "' }, variables: { tenant: 'acme', long: 'é'.repeat(3000) } } },",
    );
    write_flow(
        &plan,
        r#"  await vu.transaction('Visit', async () => {
    await vu.get('/', { name: 'Home', id: 'ka1', extract: { word: { regex: '(o.)' } } });
    await vu.get(`/${vu.vars.word}`, { name: 'Next' });
    await vu.get('/', { name: 'Last' });
  });"#,
    );
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("validate")
        .arg(&plan)
        .arg("--events")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let events = events(output.stdout);
    let requests: Vec<_> = events
        .iter()
        .filter(|e| e["type"] == "sample" && e["kind"] == "request")
        .collect();
    assert_eq!(requests.len(), 3);
    // By name: the value, and whether this request set or changed it.
    let variables = |event: &serde_json::Value| -> Vec<(String, String, bool)> {
        event["variables"]
            .as_array()
            .expect("variables")
            .iter()
            .map(|v| {
                (
                    v["name"].as_str().unwrap().to_owned(),
                    v["value"].as_str().unwrap().to_owned(),
                    v["changed"].as_bool().unwrap(),
                )
            })
            .collect()
    };
    let long = || ("long".to_owned(), "é".repeat(2048), false);
    assert_eq!(requests[0]["rec"], "ka1");
    // Extractor timing is confined to the editor preview.
    assert!(requests.iter().all(|r| r.get("extractorUs").is_none()));
    // The profile's variables are there and unchanged by the request; a long value is cut.
    assert_eq!(
        variables(requests[0]),
        [
            long(),
            ("tenant".into(), "acme".into(), false),
            ("word".into(), "ok".into(), true)
        ]
    );
    assert_eq!(requests[0]["variables"][0]["truncated"], true);
    assert!(requests[0]["variables"][1].get("truncated").is_none());
    // The same value extracted again is not a change; a request without an id names none.
    assert!(requests[1].get("rec").is_none());
    assert_eq!(
        requests[1]["url"].as_str().unwrap().rsplit('/').next(),
        Some("ok")
    );
    assert_eq!(
        variables(requests[1]),
        [
            long(),
            ("tenant".into(), "acme".into(), false),
            ("word".into(), "ok".into(), false)
        ]
    );
    assert_eq!(variables(requests[2]), variables(requests[1]));
    // Transactions carry no variables, and neither does a run that is not for the Studio.
    let transaction = events
        .iter()
        .find(|e| e["type"] == "sample" && e["kind"] == "transaction")
        .unwrap();
    assert!(transaction.get("variables").is_none() && transaction.get("rec").is_none());
}

#[test]
fn validate_waits_for_think_time_only_with_think_time() {
    let (_dir, plan, _) = fixture();
    write_flow(&plan, &format!("  await vu.sleep('3s');\n{VISIT}"));
    let run = |extra: &[&str]| {
        let started = Instant::now();
        let output = Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg("validate")
            .arg(&plan)
            .args(extra)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        started.elapsed()
    };
    let skipped = run(&[]);
    assert!(
        skipped < Duration::from_millis(2500),
        "default validation waited {skipped:?}"
    );
    let honoured = run(&["--think-time"]);
    assert!(
        honoured >= Duration::from_secs(3),
        "--think-time did not wait: {honoured:?}"
    );
}

/// A HAR of two transactions, ten seconds apart, whose requests go to the fixture server.
fn two_transaction_har(plan: &std::path::Path) -> std::path::PathBuf {
    let text = std::fs::read_to_string(plan).unwrap();
    let start = text.find("http://127.0.0.1:").unwrap();
    let base = &text[start..start + text[start..].find('\'').unwrap()];
    let entry = |second: u32, path: &str| {
        serde_json::json!({
            "startedDateTime": format!("2026-11-10T10:00:{second:02}.000Z"), "time": 10.0, "serverIPAddress": "127.0.0.1",
            "request": {"method": "GET", "url": format!("{base}{path}"), "headers": []},
            "response": {"status": 200, "headers": [], "content": {"mimeType": "text/plain", "text": "ok"}},
        })
    };
    let har = plan.with_file_name("recording.har");
    std::fs::write(
        &har,
        serde_json::json!({"log": {"entries": [entry(0, "/one"), entry(10, "/two")]}}).to_string(),
    )
    .unwrap();
    har
}

#[test]
fn imported_think_time_variables_drive_the_pause_under_think_time() {
    let (_dir, plan, _) = fixture();
    let har = two_transaction_har(&plan);
    // A new project each time: its configuration has the variables, its flow uses them.
    let out = plan.with_file_name("imported");
    let config = out.join("breaktest.config.ts");
    let read = || {
        std::fs::read_to_string(&config).unwrap()
            + &std::fs::read_to_string(out.join("flows/recording.ts")).unwrap()
    };
    let import = |extra: &[&str]| {
        let _ = std::fs::remove_dir_all(&out);
        let output = Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg("import-har")
            .arg(&har)
            .arg("--out")
            .arg(&out)
            .args(extra)
            .output()
            .unwrap();
        (
            output.status.success(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    };
    let validate = |extra: &[&str]| {
        let started = Instant::now();
        let output = Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg("validate")
            .arg(&out)
            .args(extra)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        started.elapsed()
    };
    // Equal minimum and maximum make the random pause exact: the variables decide it.
    let (ok, stderr) = import(&[
        "--delay",
        "random",
        "--min-ms",
        "1000",
        "--max-ms",
        "1000",
        "--think-variables",
    ]);
    assert!(
        ok && stderr.contains("`thinkMin` (1s) and `thinkMax` (1s)"),
        "{stderr}"
    );
    let ts = read();
    assert!(
        ts.contains(
            "variables: {\n                thinkMin: \"1s\",\n                thinkMax: \"1s\","
        ) && ts.contains("vu.vars.thinkMin"),
        "{ts}"
    );
    let skipped = validate(&[]);
    assert!(
        skipped < Duration::from_millis(900),
        "default validation waited {skipped:?}"
    );
    let one = validate(&["--think-time"]);
    assert!(
        one >= Duration::from_millis(950) && one < Duration::from_millis(2800),
        "pause of 1s took {one:?}"
    );
    // Changing the profile's variables changes the pause, the flow stays as it is.
    std::fs::write(
        &config,
        std::fs::read_to_string(&config)
            .unwrap()
            .replace(r#"thinkMin: "1s""#, r#"thinkMin: "3s""#)
            .replace(r#"thinkMax: "1s""#, r#"thinkMax: "3s""#),
    )
    .unwrap();
    let three = validate(&["--think-time"]);
    assert!(
        three >= Duration::from_millis(2950) && three < Duration::from_secs(8),
        "pause of 3s took {three:?}"
    );
    // Gaussian with renamed variables, and a fixed pause with its own name.
    let (ok, stderr) = import(&[
        "--delay",
        "gaussian",
        "--min-ms",
        "2000",
        "--max-ms",
        "2000",
        "--think-min-var",
        "shortest",
        "--think-max-var",
        "longest",
    ]);
    assert!(ok, "{stderr}");
    let ts = read();
    assert!(
        ts.contains(r#"shortest: "2s""#)
            && ts.contains("vu.vars.longest")
            && !ts.contains("thinkMin"),
        "{ts}"
    );
    let two = validate(&["--think-time"]);
    assert!(
        two >= Duration::from_millis(1950) && two < Duration::from_secs(6),
        "{two:?}"
    );
    let (ok, stderr) = import(&[
        "--delay",
        "fixed",
        "--fixed-ms",
        "1500",
        "--think-var",
        "wait",
    ]);
    assert!(ok, "{stderr}");
    let ts = read();
    assert!(
        ts.contains(r#"wait: "1500ms""#) && ts.contains("vu.vars.wait"),
        "{ts}"
    );
    let fixed = validate(&["--think-time"]);
    assert!(
        fixed >= Duration::from_millis(1450) && fixed < Duration::from_secs(5),
        "{fixed:?}"
    );
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, text.replace(r#"wait: "1500ms""#, r#"wait: "2s""#)).unwrap();
    assert!(validate(&["--think-time"]) >= Duration::from_millis(1950));
    // Refusals: a bad name, a range the wrong way round, a mode without a range.
    let (ok, stderr) = import(&["--delay", "random", "--think-min-var", "2fast"]);
    assert!(!ok && stderr.contains("`2fast`"), "{stderr}");
    let (ok, stderr) = import(&[
        "--delay",
        "random",
        "--min-ms",
        "9000",
        "--max-ms",
        "1000",
        "--think-variables",
    ]);
    assert!(
        !ok && stderr.contains("longer than the maximum"),
        "{stderr}"
    );
    let (ok, stderr) = import(&["--delay", "none", "--think-variables"]);
    assert!(!ok && stderr.contains("only apply"), "{stderr}");
    // A name the delay mode does not use is refused, not ignored.
    let (ok, stderr) = import(&["--delay", "random", "--think-var", "wait"]);
    assert!(
        !ok && stderr.contains("`--think-var` does not apply to the random delay"),
        "{stderr}"
    );
    let (ok, stderr) = import(&[
        "--delay",
        "fixed",
        "--think-min-var",
        "a",
        "--think-max-var",
        "a",
    ]);
    assert!(!ok && stderr.contains("`--think-min-var` and `--think-max-var` do not apply to the fixed delay, which uses `--think-var`"), "{stderr}");
}

#[test]
fn websocket_validation_captures_a_rejection_body_sent_after_the_headers() {
    let (_dir, plan, _) = fixture();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let peer = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut reader = BufReader::new(&mut socket);
        loop {
            let mut line = String::new();
            assert!(reader.read_line(&mut line).unwrap() > 0);
            if line == "\r\n" {
                break;
            }
        }
        socket.write_all(b"HTTP/1.1 401 Unauthorized\r\nTransfer-Encoding: chunked\r\nX-Reason: token\r\nConnection: close\r\n\r\n").unwrap();
        std::thread::sleep(Duration::from_millis(75));
        socket
            .write_all(b"4\r\nbad \r\n6\r\ntoken!\r\n0\r\n\r\n")
            .unwrap();
    });
    write_module(
        &plan,
        &format!(
            r#"import {{ flow }} from "breaktest";
export default flow({{ name: "main", onError: "continue" }}, async vu => {{
    const reply = await vu.wsConnect({{ socketId: "test", url: "ws://{address}/upgrade", timeout: "3s" }});
    if (reply.ok || reply.status !== 401 || reply.header("X-Reason") !== "token" || reply.text() !== "bad token!") {{
        throw Error("missing handshake rejection data");
    }}
    vu.sample("Read rejected handshake", 0);
}});"#
        ),
    );
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("validate")
        .arg(&plan)
        .arg("--events")
        .output()
        .unwrap();
    peer.join().unwrap();
    let events = events(output.stdout);
    let sample = events
        .iter()
        .find(|e| e["name"] == "WS Connect" && e["type"] == "sample")
        .unwrap();
    assert_eq!(sample["status"], 401);
    assert!(
        sample["requestHeaders"]
            .as_str()
            .unwrap()
            .starts_with("GET /upgrade HTTP/1.1")
    );
    assert!(
        sample["responseHeaders"]
            .as_str()
            .unwrap()
            .contains("x-reason: token")
    );
    assert_eq!(sample["responseBody"], "bad token!");
    assert_eq!(sample["received"], 10);
    assert!(
        events
            .iter()
            .any(|e| e["type"] == "sample" && e["name"] == "Read rejected handshake"),
        "{events:?}"
    );
}

#[test]
fn validation_events_carry_the_request_as_sent() {
    let (_dir, plan, _) = fixture();
    write_flow(
        &plan,
        "  await vu.transaction('Visit', async () => {\n    await vu.post('/submit', { name: 'Home', headers: { 'X-Sent': 'hello' }, body: 'a=1&b=2' });\n    await vu.post('/bin', { name: 'Bin', body: { file: 'bin.dat' } });\n  });",
    );
    std::fs::write(plan.parent().unwrap().join("bin.dat"), [0xff, 0x00, 0x80]).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("validate")
        .arg(&plan)
        .arg("--events")
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    let samples: Vec<serde_json::Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .filter(|e: &serde_json::Value| e["type"] == "sample" && e["kind"] == "request")
        .collect();
    assert_eq!(
        samples.len(),
        2,
        "{text}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let first = &samples[0];
    assert_eq!(first["method"], "POST");
    assert!(first["url"].as_str().unwrap().ends_with("/submit"));
    let head = first["requestHeaders"].as_str().unwrap().to_lowercase();
    assert!(head.starts_with("post /submit http/1.1"), "{head}");
    assert!(head.contains("x-sent: hello"), "{head}");
    assert_eq!(first["requestBody"], "a=1&b=2");
    assert_eq!(first["requestBodySize"], 7);
    assert!(first.get("requestBodyBase64").is_none());
    let binary = &samples[1];
    assert!(binary["requestBody"].is_null());
    assert_eq!(binary["requestBodyBase64"], "/wCA");
    assert_eq!(binary["requestBodySize"], 3);
}

#[test]
fn validation_events_keep_complete_text_and_image_bodies() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let raw_text = format!("{{\"text\":\"{}response end\"}}", "x".repeat(70_000));
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><!--{}--></svg>",
        "x".repeat(1_100_000)
    );
    let (expected_text, image_size) = (raw_text.clone(), svg.len());
    let server = std::thread::spawn(move || {
        for (mime, body) in [
            ("application/json", raw_text.as_bytes()),
            ("image/svg+xml", svg.as_bytes()),
            ("application/octet-stream", &[0xff, 0xd8, 0xff, 0x01][..]),
        ] {
            let (mut socket, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&mut socket);
            let mut len = 0;
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = value.trim().parse().unwrap();
                }
            }
            reader.read_exact(&mut vec![0; len]).unwrap();
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            socket.write_all(body).unwrap();
        }
    });
    let dir = bt_test_support::TestDir::new("validation-bodies");
    let plan = project(
        &dir,
        address,
        "  await vu.post('/text', { body: 'x'.repeat(70_000) + 'request end' });\n  await vu.get('/svg');\n  await vu.get('/jpeg');",
        "{ flow: main, loops: 1 }",
    );
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("validate")
        .arg(&plan)
        .arg("--events")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let samples: Vec<_> = events(output.stdout)
        .into_iter()
        .filter(|e| e["type"] == "sample")
        .collect();
    assert_eq!(samples.len(), 3);
    server.join().unwrap();
    assert_eq!(
        samples[0]["requestBody"].as_str().unwrap(),
        "x".repeat(70_000) + "request end"
    );
    assert_eq!(samples[0]["responseBody"].as_str().unwrap(), expected_text);
    assert_eq!(samples[0]["responseBodyTruncated"], false);
    assert!(samples[1]["responseBody"].is_null());
    assert_eq!(samples[1]["responseImage"]["mimeType"], "image/svg+xml");
    assert_eq!(samples[1]["responseImage"]["size"], image_size);
    assert_eq!(
        samples[1]["responseImage"]["base64"]
            .as_str()
            .unwrap()
            .len(),
        image_size.div_ceil(3) * 4
    );
    assert_eq!(samples[2]["responseImage"]["mimeType"], "image/jpeg");
    assert_eq!(samples[2]["responseImage"]["base64"], "/9j/AQ==");
}

#[test]
fn a_project_checks_the_same_from_inside_its_folder() {
    let dir = bt_test_support::TestDir::new("process-relative");
    project(
        &dir,
        "localhost",
        "  await vu.get('/', { name: 'Home' });",
        "{ flow: main, loops: 1 }",
    );
    for (folder, target) in [
        (dir.to_path_buf(), "breaktest.config.ts"),
        (dir.to_path_buf(), "./breaktest.config.ts"),
        (dir.to_path_buf(), "."),
        (dir.join("flows"), "../breaktest.config.ts"),
        (dir.join("flows"), ".."),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_bt"))
            .current_dir(folder)
            .arg("check")
            .arg(target)
            .args(["--format", "json"])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "{target}: {text}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(report["errors"], 0, "{target}: {text}");
    }
}

/// A folder with only a `breaktest.yaml` is not a project: every command says it needs a
/// `breaktest.config.ts`, and nothing is written.
#[test]
fn a_folder_without_a_typescript_config_is_not_a_project() {
    let dir = bt_test_support::TestDir::new("process-no-config");
    std::fs::write(dir.join("breaktest.yaml"), "name: P\n").unwrap();
    let before: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    for args in [
        vec!["check"],
        vec!["validate"],
        vec!["run", "--test", "load", "--quiet"],
        vec!["pack"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg(args[0])
            .arg(&dir)
            .args(&args[1..])
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!output.status.success(), "{args:?}: {text}");
        assert!(
            text.contains("breaktest.config.ts") && text.contains("not a"),
            "{args:?}: {text}"
        );
    }
    let after: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(before.len(), after.len(), "nothing was written: {after:?}");
}

#[test]
fn studio_load_run_details_show_a_failed_response_without_wire_capture_or_db() {
    let (_dir, plan, _) = fixture();
    write_flow(
        &plan,
        "  await vu.get('/', { name: 'Wrong status', check: { status: 201 } });",
    );
    edit_config(
        &plan,
        "{ flow: main, pacing: '10ms' }",
        "{ flow: main, loops: 1 }",
    );
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("run")
        .arg(&plan)
        .args(["--test", "load", "--events", "--workers", "1"])
        .env("BT_STUDIO_RUN_DETAILS", "1")
        .env_remove("BT_DB_URL")
        .output()
        .unwrap();
    let events = events(output.stdout);
    let error = events
        .iter()
        .filter(|e| e["type"] == "tick")
        .flat_map(|e| e["recentErrors"].as_array().cloned().unwrap_or_default())
        .find(|e| e["name"] == "Wrong status")
        .unwrap_or_else(|| panic!("no live error: {events:?}"));
    assert_eq!(error["responseBody"], "ok", "{error}");
    assert_eq!(error["protocol"], "HTTP/1.1", "{error}");
    assert!(
        error["responseHeaders"]
            .as_str()
            .unwrap()
            .starts_with("HTTP/1.1 200"),
        "{error}"
    );
}

#[test]
fn saved_results_keep_failed_response_bodies_unless_the_test_or_run_says_no() {
    let (dir, plan, _) = fixture();
    write_flow(
        &plan,
        "  await vu.get('/', { name: 'Wrong status', check: { status: 201 } });",
    );
    edit_config(
        &plan,
        "load: { duration: '30s', profile: 'local', flows: [{ flow: main, pacing: '10ms' }] }",
        "usual: { duration: '30s', profile: 'local', flows: [{ flow: main, loops: 1 }] },
         off: { duration: '30s', profile: 'local', saveFailedResponseBodies: false, flows: [{ flow: main, loops: 1 }] }",
    );
    for (index, (test, args, env, expected)) in [
        ("usual", &[][..], None, true),
        ("off", &[], None, false),
        ("usual", &["--db-response-bodies=false"], None, false),
        ("off", &["--db-response-bodies"], None, true),
        ("usual", &[], Some("false"), false),
        ("off", &[], Some("true"), true),
        // The controller and its generator read the same setting.
        ("usual", &["--lg", "local"], None, true),
        ("off", &["--lg", "local"], None, false),
        (
            "usual",
            &["--lg", "local", "--db-response-bodies=false"],
            None,
            false,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let root = dir.join(format!("results-{index}"));
        let mut command = Command::new(env!("CARGO_BIN_EXE_bt"));
        command
            .arg("run")
            .arg(&plan)
            .args(["--test", test, "--quiet", "--workers", "1", "--results-dir"])
            .arg(&root)
            .args(args)
            .env_remove("BT_DB_URL")
            .env_remove("BT_DB_RESPONSE_BODIES");
        if let Some(value) = env {
            command.env("BT_DB_RESPONSE_BODIES", value);
        }
        let output = command.output().unwrap();
        let runs = bt_results::list(&root).unwrap();
        assert_eq!(
            runs.len(),
            1,
            "{test} {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let dashboard =
            serde_json::to_value(bt_results::dashboard(&root, runs[0].id()).unwrap()).unwrap();
        let error = dashboard["runErrors"]
            .as_array()
            .and_then(|errors| errors.iter().find(|e| e["name"] == "Wrong status"))
            .unwrap_or_else(|| panic!("{test} {args:?}: no saved error: {dashboard}"));
        assert_eq!(
            error["responseBody"],
            if expected {
                serde_json::json!("ok")
            } else {
                serde_json::Value::Null
            },
            "{test} {args:?} {env:?}: {error}"
        );
        assert!(!error["responseHeaders"].is_null(), "{error}");
    }
}

#[test]
fn sampler_name_rewrites_group_load_results_and_preserve_validation_names() {
    let (_dir, plan, _) = fixture();
    edit_config(&plan, "pacing: '10ms'", "loops: 1");
    edit_config(
        &plan,
        "profiles:",
        "samplerNameRewrites: [{pattern:'/guide/[0-9]+/',replacement:'/guide/{channel}/'}, {pattern:'/thumb/[0-9]+',replacement:'/thumb/$id'}], profiles:",
    );
    write_flow(
        &plan,
        "for (const n of [1, 2]) await vu.get('/', {name: 'GET /guide/' + n + '/thumb/' + n});",
    );
    let run = |cmd, args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg(cmd)
            .arg(&plan)
            .args(args)
            .arg("--events")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        events(out.stdout)
    };
    let validation = run("validate", &[]);
    for n in [1, 2] {
        assert!(
            validation
                .iter()
                .any(|e| e["type"] == "sample" && e["name"] == format!("GET /guide/{n}/thumb/{n}"))
        );
    }
    let load = run("run", &["--test", "load"]);
    let rows = load.last().unwrap()["rows"].as_array().unwrap();
    let grouped = rows
        .iter()
        .find(|r| r["name"] == "GET /guide/{channel}/thumb/$id")
        .unwrap();
    assert_eq!(grouped["count"], 2);
    assert!(!rows.iter().any(|r| r["name"] == "GET /guide/1/thumb/1"));
    edit_config(&plan, "/guide/[0-9]+/", "(");
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("check")
        .arg(&plan)
        .output()
        .unwrap();
    assert!(!output.status.success());
}

#[test]
fn request_thresholds_distinguish_transactions_with_the_same_request_name() {
    let (_dir, plan, _) = fixture();
    edit_config(&plan, "pacing: '10ms'", "loops: 1");
    edit_config(
        &plan,
        "duration: '30s'",
        "duration: '5s', thresholds: ['Pass', 'Fail'].map(transaction => ({scope:'request', name:'Home', transaction, metric:'failedCount', lte:0}))",
    );
    write_flow(
        &plan,
        "await vu.transaction('Pass', async () => {await vu.get('/', {name:'Home'});}); await vu.transaction('Fail', async () => {await vu.get('/', {name:'Home', check:{status:404}});});",
    );
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("run")
        .arg(&plan)
        .args(["--test", "load", "--events"])
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let summary = events(output.stdout).pop().unwrap();
    for (parent, errors) in [("Pass", 0.0), ("Fail", 1.0)] {
        let rule = summary["thresholds"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["transaction"] == parent)
            .unwrap();
        assert_eq!(rule["observed"], errors);
        assert_eq!(rule["passed"], errors == 0.0);
        let row = summary["thresholdBaseline"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["transaction"] == parent && r["name"] == "Home")
            .unwrap();
        assert_eq!(row["count"], 1);
    }
    let text = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("run")
        .arg(&plan)
        .args(["--test", "load"])
        .output()
        .unwrap();
    let report = String::from_utf8_lossy(&text.stdout);
    assert_eq!(
        report.lines().last(),
        Some("Thresholds FAIL: 1 of 2 passed")
    );
    assert!(
        report.contains("Threshold PASS: Request Pass › Home")
            && report.contains("Threshold FAIL: Request Fail › Home"),
        "{report}"
    );
}

#[test]
fn duration_equal_to_warmup_excludes_teardown_and_saves_an_empty_baseline() {
    let (dir, plan, _) = fixture();
    edit_config(
        &plan,
        "duration: '30s'",
        "duration: '30s', thresholdWarmup: '500ms', teardown: [main], thresholds: [{ scope: 'transaction', name: 'Visit', metric: 'errorPct', lte: 0 }]",
    );
    let root = dir.join("results");
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("run")
        .arg(&plan)
        .args([
            "--test",
            "load",
            "--duration",
            "500ms",
            "--events",
            "--results-dir",
        ])
        .arg(&root)
        .env_remove("BT_DB_URL")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let summary = events(output.stdout).pop().unwrap();
    assert!(summary["requests"].as_u64().unwrap() > 0);
    assert_eq!(summary["thresholds"][0]["reason"], "no matching samples");
    let runs = bt_results::list(&root).unwrap();
    let dashboard =
        serde_json::to_value(bt_results::dashboard(&root, runs[0].id()).unwrap()).unwrap();
    assert_eq!(dashboard["summary"]["thresholdWarmupSeconds"], 0.5);
    assert_eq!(
        dashboard["summary"]["thresholdBaseline"],
        serde_json::json!([])
    );
}

#[test]
fn a_warmup_leaves_setup_and_the_start_of_the_load_out_of_the_thresholds_only() {
    let first = std::sync::OnceLock::new();
    let server = HttpServer::start(move |request| {
        // Setup and the first part of the load are slow.
        if request.target == "/prepare"
            || first.get_or_init(Instant::now).elapsed() < Duration::from_millis(800)
        {
            std::thread::sleep(Duration::from_millis(600));
        }
        Response::ok("ok").close()
    });
    let dir = TestDir::new("process");
    let plan = project(
        &dir,
        server.address(),
        "await vu.get('/', { name: 'Home' });",
        "{ flow: main, pacing: '20ms' }",
    );
    std::fs::write(
        dir.join("flows/prepare.ts"),
        "import { flow } from 'breaktest';\nexport default flow({ name: 'prepare' }, async (vu) => { await vu.get('/prepare', { name: 'Prepare' }); });\n",
    )
    .unwrap();
    edit_config(
        &plan,
        "import main",
        "import prepare from './flows/prepare';\nimport main",
    );
    edit_config(
        &plan,
        "duration: '30s'",
        "duration: '3s', thresholdWarmup: '2s', setup: [prepare], thresholds: [{ scope: 'request', metric: 'maxMs', lt: 500 }, { scope: 'request', aggregation: 'individual', metric: 'errorPct', lte: 0 }]",
    );
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg("run")
            .arg(&plan)
            .args(["--test", "load"])
            .args(args)
            .env_remove("BT_DB_URL")
            .output()
            .unwrap()
    };
    let output = run(&["--events"]);
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "{stderr}");
    let summary = events(output.stdout).pop().unwrap();
    assert_eq!(summary["thresholdWarmupSeconds"], 2.0);
    // Only the thresholds leave the warm-up out: not even the name of the setup request is judged.
    assert_eq!(summary["thresholds"].as_array().unwrap().len(), 2);
    assert_eq!(summary["thresholds"][1]["name"], "Home");
    let row = |name: &str| {
        let rows = summary["rows"].as_array().unwrap();
        rows.iter().find(|r| r["name"] == name).unwrap().clone()
    };
    assert!(row("Prepare")["maxMs"].as_f64().unwrap() >= 600.0);
    assert!(row("Home")["maxMs"].as_f64().unwrap() >= 600.0);
    let judged = summary["thresholdBaseline"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["scope"] == "request" && r["name"].is_null())
        .unwrap()["count"]
        .as_u64()
        .unwrap();
    assert!(judged > 0 && judged < row("Home")["count"].as_u64().unwrap());

    // A run that ends in its warm-up proves nothing, and says so.
    let output = run(&["--duration", "500ms"]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("leave out the first 2s of the load, and this run lasts 500ms"),
        "{stderr}"
    );
    let report = String::from_utf8_lossy(&output.stdout);
    assert!(
        report.contains("Thresholds leave out the warm-up: the first 2s of the load")
            && report.contains("no matching samples"),
        "{report}"
    );
}

#[test]
fn load_thresholds_gate_ci_after_the_run_and_report_baselines() {
    let (_dir, plan, _) = fixture_with_delay(Duration::from_millis(5));
    edit_config(&plan, "pacing: '10ms'", "loops: 1");
    edit_config(
        &plan,
        "duration: '30s'",
        r#"duration: '5s', thresholds: [
        { scope: 'request', metric: 'errorPct', lte: 50 },
        { scope: 'request', metric: 'peakRpm', gte: 1 },
        { scope: 'transaction', name: 'Visit', metric: 'p95Ms', condition: '>', limit: 0 },
    ]"#,
    );
    write_flow(
        &plan,
        r#"await vu.transaction('Visit', async () => {
        await vu.get('/', { name: 'Good' });
    });
    await vu.get('/', { name: 'Bad', check: {status: 404} });"#,
    );
    let run = |command: &str| {
        Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg(command)
            .arg(&plan)
            .args(["--test", "load", "--events"])
            .output()
            .unwrap()
    };
    let pass = run("run");
    assert!(
        pass.status.success(),
        "{}",
        String::from_utf8_lossy(&pass.stderr)
    );
    let summary = events(pass.stdout).pop().unwrap();
    assert_eq!(summary["thresholds"][0]["observed"], 50.0);
    assert_eq!(summary["thresholds"][1]["passed"], true);
    let all = summary["thresholdBaseline"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["scope"] == "request" && r["name"].is_null())
        .unwrap();
    assert_eq!(all["count"], 2);
    assert_eq!(all["values"]["errorPct"], 50.0);
    assert_eq!(all["values"]["peakRpm"], 1.0);
    let bad = summary["thresholdBaseline"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "Bad")
        .unwrap();
    assert!(bad["values"].get("p95Ms").is_none());
    let good = summary["thresholdBaseline"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "Good")
        .unwrap();
    assert!(good["values"]["p95Ms"].is_number());
    assert_eq!(all["values"]["p95Ms"], good["values"]["p95Ms"]);
    let combined = "{ scope: 'request', metric: 'errorPct', lte: 50 }";
    let individual = "{ scope: 'request', aggregation: 'individual', metric: 'errorPct', lte: 50 }";
    edit_config(&plan, combined, &format!("{combined}, {individual}"));
    let mixed = run("run");
    assert_eq!(mixed.status.code(), Some(1));
    let summary = events(mixed.stdout).pop().unwrap();
    let results = summary["thresholds"].as_array().unwrap();
    assert_eq!(results[0]["passed"], true);
    for (name, passed) in [("Good", true), ("Bad", false)] {
        let row = results.iter().find(|r| r["name"] == name).unwrap();
        assert_eq!(row["passed"], passed);
    }
    edit_config(&plan, &format!("{combined}, {individual}"), combined);
    edit_config(&plan, "lte: 50", "lt: 50");
    edit_config(&plan, "gte: 1", "gt: 1");
    edit_config(&plan, "name: 'Visit'", "name: 'Missing'");
    let fail = run("run");
    assert_eq!(fail.status.code(), Some(1));
    let summary = events(fail.stdout).pop().unwrap();
    assert_eq!(summary["thresholds"][0]["passed"], false);
    assert_eq!(summary["thresholds"][1]["passed"], false);
    assert_eq!(summary["thresholds"][2]["reason"], "no matching samples");
    write_flow(&plan, VISIT);
    let validate = run("validate");
    assert!(validate.status.success());
    assert_eq!(
        events(validate.stdout).pop().unwrap()["thresholds"],
        serde_json::json!([])
    );
    edit_config(&plan, "lt: 50", "lt: 101");
    let bad = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("check")
        .arg(&plan)
        .output()
        .unwrap();
    assert!(!bad.status.success());
}

#[test]
fn saved_overall_p95_pools_fast_and_slow_samples() {
    let tmp = tempfile::tempdir().unwrap();
    let plan = project(
        tmp.path(),
        "localhost",
        // Custom samplers use the same stored request distribution and give exact timings.
        r#"
        for (let i = 0; i < 80; i++) vu.sample("Fast", 5);
        for (let i = 0; i < 20; i++) vu.sample("Slow", 105);
        for (let i = 0; i < 40; i++) vu.sample("Slow", 999, false);
        "#,
        "{ flow: main, loops: 1 }",
    );
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("run")
        .arg(&plan)
        .args(["--test", "load"])
        .env_remove("BT_DB_URL")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let root = tmp.path().join("results");
    let runs = bt_results::list(&root).unwrap();
    assert_eq!(runs.len(), 1);
    let run = &runs[0];
    let detail = bt_results::statistics(&root, run.id()).unwrap();
    let samplers: Vec<_> = detail
        .requests
        .iter()
        .map(|r| (r.name.as_str(), r.count, r.p95))
        .collect();
    assert_eq!(
        samplers,
        [("Fast", 80, Some(5.0)), ("Slow", 60, Some(105.0))]
    );
    let overall = run.totals().unwrap().requests;
    assert_eq!(overall.count, 140);
    assert_eq!(overall.avg, Some(25.0));
    assert_eq!(overall.p95, Some(105.0));
    assert_eq!(
        bt_results::record(&root, run.id())
            .unwrap()
            .totals()
            .unwrap()
            .requests
            .p95,
        Some(105.0)
    );
}

#[test]
fn concurrent_local_runs_seal_and_reopen_from_the_project_catalog() {
    let tmp = tempfile::tempdir().unwrap();
    let plan = project(
        tmp.path(),
        "localhost",
        r#"
        await vu.transaction("Visit", async () => {
            vu.sample("Page", 10);
            vu.sample("Page", 20);
            vu.sample("Page", 900, false);
        });
    "#,
        "{ flow: main, loops: 1 }",
    );
    let run = |name: &str, json: bool| {
        Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg("run")
            .arg(&plan)
            .args([
                "--test",
                "load",
                "--run-name",
                name,
                "--description",
                "comparison",
            ])
            .env_remove("BT_DB_URL")
            .args(json.then_some("--events"))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let children = [(run("Baseline", false), false), (run("Repeat", true), true)];
    for (child, json) in children {
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        if !json {
            let text = String::from_utf8(output.stdout).unwrap();
            let row = text.lines().find(|line| line.starts_with("Page ")).unwrap();
            let cells: Vec<_> = row.split_whitespace().collect();
            assert!(
                cells
                    .windows(6)
                    .any(|w| w == ["15.00", "ms", "19.50", "ms", "19.90", "ms"]),
                "{row}"
            );
            continue;
        }
        let summary = events(output.stdout).pop().unwrap();
        let row = summary["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["name"] == "Page")
            .unwrap();
        assert_eq!(row["count"], 3);
        assert_eq!(row["errors"], 1);
        assert_eq!(row["p95Ms"], 19.5);
    }
    // `bt --format json results <args> --results-dir <root>`.
    let results = |root: &Path, args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_bt"))
            .args(["--format", "json", "results"])
            .args(args)
            .arg("--results-dir")
            .arg(root)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    let history = |root: &Path| results(root, &["list"]);
    let root = tmp.path().join("results");
    let list = history(&root);
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert_ne!(list[0]["id"], list[1]["id"]);
    assert_ne!(list[0]["name"], list[1]["name"]);
    for record in list.as_array().unwrap() {
        assert_eq!(record["description"], "comparison");
        assert_eq!(record["status"], "finished");
        assert_eq!(record["maxVus"], 1);
        assert_eq!(record["totals"]["requests"]["p95"], 19.5);
        let id = record["id"].as_str().unwrap();
        let shown = results(&root, &["show", id]);
        assert_eq!(shown["run"], *record);
        assert_eq!(shown["requests"][0]["parent"], "Visit");
        assert_eq!(shown["requests"][0]["p95"], 19.5);
        assert_eq!(shown["transactions"][0]["count"], 1);
        let detail = bt_results::statistics(&root, id).unwrap();
        // Studio's view of the run, read in process.
        let studio = |root: &Path| -> serde_json::Value {
            serde_json::from_str(bt_results::dashboard(root, id).unwrap().json()).unwrap()
        };
        let final_statistics = |dashboard: &serde_json::Value| -> bt_results::Statistics {
            serde_json::from_value(dashboard["finalStatistics"].clone()).unwrap()
        };
        let check_chart = |root: &Path| {
            let data = results(root, &["dashboard", id]);
            let ticks = data["ticks"].as_array().unwrap();
            assert_eq!(
                ticks.iter().filter_map(|t| t["users"].as_i64()).max(),
                Some(1)
            );
            let rows: Vec<_> = ticks
                .iter()
                .flat_map(|t| t["rows"].as_array().unwrap())
                .collect();
            assert_eq!(
                rows.iter()
                    .filter(|r| r["kind"] == "custom")
                    .map(|r| r["count"].as_i64().unwrap())
                    .sum::<i64>(),
                3
            );
            assert_eq!(
                rows.iter()
                    .filter(|r| r["kind"] == "transaction")
                    .map(|r| r["count"].as_i64().unwrap())
                    .sum::<i64>(),
                1
            );
            assert_eq!(data["summary"]["requests"], 0);
            assert_eq!(data["summary"]["errors"], 1);
            let series = ("custom".into(), "Page".into(), Some("Visit".into()));
            let points = bt_results::scatter(root, id, &series, None).unwrap().points;
            assert_eq!(points.len(), 3);
            assert!(points.iter().any(|p| p.duration_us == 900000 && !p.ok));
            let range = results(root, &["show", id, "--from", "0", "--to", "60"]);
            assert!(
                range["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r["name"] == "Page"
                        && r["count"] == 3
                        && r["errors"] == 1
                        && r["p95Ms"] == 19.5)
            );
        };
        let cache = root.join(id).join("studio-dashboard-v1.zst");
        assert!(
            cache.is_file(),
            "projection must be ready when the run finishes"
        );
        let cached = studio(&root);
        assert!(
            cached["summary"]["thresholdBaseline"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["scope"] == "transaction" && row["name"] == "Visit")
        );
        assert_eq!(final_statistics(&cached), detail);
        assert!(
            cached["series"]
                .as_array()
                .unwrap()
                .contains(&serde_json::json!(["custom", "Page", "Visit"]))
        );
        std::fs::write(&cache, b"truncated").unwrap();
        assert_eq!(studio(&root), cached);
        check_chart(&root);
        let totals = &record["totals"]["requests"];
        assert_eq!(totals["count"], 3);
        assert_eq!(totals["errors"], 1);
        assert_eq!(totals["avg"], 15.0);

        let archive = tmp.path().join(format!("{id}.btresult"));
        let archive_path = archive.to_str().unwrap();
        results(&root, &["export", id, archive_path]);
        let standalone = tempfile::tempdir().unwrap();
        for _ in 0..2 {
            // The run's whole record, its threshold baseline too.
            let mut imported = results(standalone.path(), &["import", archive_path]);
            let original: serde_json::Value =
                serde_json::from_slice(&std::fs::read(root.join(id).join("run.json")).unwrap())
                    .unwrap();
            assert!(imported["thresholdBaseline"].is_array());
            assert_eq!(imported["breaktestDbVersion"], bt_local_db::VERSION);
            assert_eq!(imported["scenario"]["profile"], "local");
            assert_eq!(imported, original);
            // The compact catalog excludes these full-run fields.
            for field in ["thresholdBaseline", "scenario"] {
                imported.as_object_mut().unwrap().remove(field);
            }
            assert_eq!(imported, *record);
        }
        assert_eq!(history(standalone.path()), serde_json::json!([record]));
        let log = bt_results::log_page(&root, id, 0).unwrap();
        assert!(
            log["lines"]
                .as_array()
                .unwrap()
                .iter()
                .any(|line| line.as_str().unwrap().contains("Engine finished"))
        );
        assert_eq!(bt_results::log_page(standalone.path(), id, 0).unwrap(), log);
        assert_eq!(studio(standalone.path()), cached);
        check_chart(standalone.path());

        // Enterprise publishes just the sealed data directory under its storage ID.
        let imported = tempfile::tempdir().unwrap();
        std::fs::rename(root.join(id).join("data"), imported.path().join(id)).unwrap();
        let published = history(imported.path());
        assert_eq!(published[0]["totals"], record["totals"]);
        assert_eq!(published[0]["maxVus"], 1);
        assert_eq!(bt_results::statistics(imported.path(), id).unwrap(), detail);
        check_chart(imported.path());
        let imported_chart = studio(imported.path());
        assert_eq!(final_statistics(&imported_chart), detail);
        assert!(
            !imported
                .path()
                .join(id)
                .join("studio-dashboard-v1.zst")
                .exists()
        );
        assert!(!imported.path().join(id).join("run.json").exists());
    }
}

#[test]
fn opening_scatter_after_a_series_ends_reads_its_stored_successes_and_errors() {
    let root = tempfile::tempdir().unwrap();
    let plan = project(
        root.path(),
        "localhost",
        r#"
        await vu.transaction("Visit", async () => {
            vu.sample("Page", 10);
            vu.sample("Page", 20, false);
        });
        await vu.transaction("Other", async () => { vu.sample("Page", 99); });
        await vu.sleep("5s");
    "#,
        "{ flow: main, loops: 1 }",
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("run")
        .arg(plan)
        .args(["--test", "load", "--control", "--events", "--workers", "1"])
        .env("BT_STUDIO_RUN_DETAILS", "1")
        .env_remove("BT_DB_URL")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut subscribed = false;
    let mut recovered = Vec::new();
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let event: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
        if !subscribed
            && event["type"] == "tick"
            && event["rows"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["name"] == "Other")
        {
            writeln!(
                child.stdin.as_mut().unwrap(),
                r#"{{"scatter":["custom","Page","Visit"]}}"#
            )
            .unwrap();
            subscribed = true;
        }
        if recovered.is_empty()
            && event["type"] == "scatterHistory"
            && event["points"].as_array().unwrap().len() == 2
        {
            recovered = event["points"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| (p[1].as_i64().unwrap(), p[2].as_bool().unwrap()))
                .collect();
            writeln!(child.stdin.as_mut().unwrap(), "stop").unwrap();
        }
    }
    assert!(child.wait().unwrap().success());
    recovered.sort_unstable();
    assert_eq!(recovered, [(10_000, true), (20_000, false)]);
}

#[test]
fn run_metrics_and_earlier_errors_survive_the_live_detail_limit() {
    let dir = tempfile::tempdir().unwrap();
    let server = HttpServer::start(|_| Response::ok("unavailable").status(503));
    let plan = project(
        dir.path(),
        server.address(),
        r#"
        logs.info("Starting the flow");
        await vu.get("/", {name: "Early", check: {status: 200}});
        await vu.sleep("250ms");
        for (let i = 0; i < 24; i++) vu.sample("Late", 10, false);
        await vu.sleep("4s");
    "#,
        "{ flow: main, loops: 1 }",
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("run")
        .arg(plan)
        .args(["--test", "load", "--control", "--events", "--workers", "1"])
        .args(["--on-error", "continue"])
        .env("BT_STUDIO_RUN_DETAILS", "1")
        .env("BT_CONTROLLER_PID", std::process::id().to_string())
        .env_remove("BT_DB_URL")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ticks = Vec::new();
    let mut first = None;
    let mut recovered = false;
    let mut id = String::new();
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let event: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
        match event["type"].as_str() {
            Some("tick") => {
                if event["errorTypes"]["Custom sample"] == 24 {
                    let late = event["recentErrors"][0]["endMs"].as_i64().unwrap();
                    // Of one type: the earlier error, though the range holds the later ones.
                    writeln!(
                        child.stdin.as_mut().unwrap(),
                        "{}",
                        serde_json::json!({"errorRange":[late-60_000,late+100],"errorTypes":["HTTP 503"]})
                    )
                    .unwrap();
                }
                ticks.push(event);
            }
            Some("errorHistory") if event["errors"][0]["name"] == "Early" => {
                first = event["errors"][0]["endMs"].as_i64();
                assert_eq!(event["errors"].as_array().unwrap().len(), 1);
                assert_eq!(event["types"], serde_json::json!(["HTTP 503"]));
                if !recovered {
                    writeln!(child.stdin.as_mut().unwrap(), "stop").unwrap();
                }
                recovered = true;
            }
            Some("savedRun") => id = event["id"].as_str().unwrap().into(),
            _ => {}
        }
    }
    assert!(child.wait().unwrap().success());
    assert!(
        recovered,
        "first={first:?}, groups={:?}",
        ticks.iter().map(|t| &t["errorTypes"]).collect::<Vec<_>>()
    );
    let root = dir.path().join("results");
    // Keep the flow's own logs, but leave request and check failures in the results.
    let log = bt_results::log_page(&root, &id, 0).unwrap();
    let lines = log["lines"].as_array().unwrap();
    assert!(
        lines
            .iter()
            .any(|line| line.as_str().unwrap().contains("[info] Starting the flow"))
    );
    assert!(
        !lines
            .iter()
            .any(|line| line.as_str().unwrap().contains("[error] Early:"))
    );
    let data: serde_json::Value =
        serde_json::from_str(bt_results::dashboard(&root, &id).unwrap().json()).unwrap();
    let saved = data["ticks"].as_array().unwrap();
    let bytes = |ticks: &[serde_json::Value], key: &str| {
        ticks.iter().filter_map(|t| t[key].as_u64()).sum::<u64>()
    };
    for key in ["sentBytes", "receivedBytes"] {
        assert!(bytes(&ticks, key) > 0);
        assert_eq!(bytes(&ticks, key), bytes(saved, key));
    }
    for reports in [&ticks, saved] {
        // A run without a browser has no browser figures and no state for them.
        assert!(reports.iter().all(|t| {
            t.get("browserResources").is_none()
                && t["resources"]
                    .as_object()
                    .is_none_or(|r| !r.keys().any(|k| k.starts_with("browser_")))
        }));
        for key in [
            "generator_rss_bytes",
            "controller_rss_bytes",
            "controller_cpu_percent",
            "generator_cpu_percent",
        ] {
            assert!(
                reports.iter().any(|t| t["resources"][key].is_number()),
                "missing {key}"
            );
        }
        for (kind, count) in [("HTTP 503", 1), ("Custom sample", 24)] {
            assert_eq!(
                reports
                    .iter()
                    .filter_map(|t| t["errorTypes"][kind].as_u64())
                    .sum::<u64>(),
                count
            );
        }
    }
    assert_eq!(data["runErrors"].as_array().unwrap().len(), 20);
    assert!(
        data["runErrors"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["name"] == "Late")
    );
    // The errors of a type: the one earlier error, though the latest 20 are of another.
    let whole = [0., 3600.];
    let typed = |kind: &str| bt_results::window_errors(&root, &id, whole, &[kind.into()]).unwrap();
    let early = typed("HTTP 503");
    assert_eq!(early.len(), 1);
    assert_eq!(
        (&early[0]["name"], &early[0]["errorType"]),
        (&"Early".into(), &"HTTP 503".into())
    );
    let late = typed("Custom sample");
    assert_eq!(late.len(), 20);
    assert!(late.iter().all(|e| e["errorType"] == "Custom sample"));
    assert!(typed("DNS").is_empty());
    let start = (first.unwrap() - data["startMs"].as_i64().unwrap()) as f64 / 1000.;
    // The stored origin retains submillisecond precision.
    let range = [start - 0.001, start + 0.002];
    let errors = bt_results::window_errors(&root, &id, range, &[]).unwrap();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0]["name"], "Early");
    assert!(
        bt_results::window_errors(&root, &id, [start + 0.01, start + 0.02], &[])
            .unwrap()
            .is_empty()
    );
    let raw = bt_results::chart_window(&root, &id, range, 0.1).unwrap();
    assert_eq!(
        bytes(raw.0["ticks"].as_array().unwrap(), "receivedBytes"),
        bytes(saved, "receivedBytes")
    );
}

#[test]
fn opening_a_force_stopped_run_seals_it_once_and_updates_its_history_row() {
    let (dir, plan, _) = fixture();
    let mut child = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("run")
        .arg(plan)
        .args(["--test", "load", "--events"])
        .env_remove("BT_DB_URL")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let id = loop {
        let mut line = String::new();
        assert!(stdout.read_line(&mut line).unwrap() > 0);
        let event: serde_json::Value = serde_json::from_str(&line).unwrap();
        if event["type"] == "runCreated" {
            break event["id"].as_str().unwrap().to_owned();
        }
    };
    let root = dir.join("results");
    assert!(
        bt_results::recover(&root, &id)
            .unwrap_err()
            .message()
            .contains("still writing")
    );
    // Reading a run never seals it.
    assert!(bt_results::record(&root, &id).unwrap().totals().is_none());
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(
        bt_results::list(&root).unwrap()[0].status().as_str(),
        "interrupted"
    );
    assert!(bt_results::dashboard(&root, &id).is_err());
    assert!(bt_results::record(&root, &id).unwrap().totals().is_none());
    let recovered = bt_results::recover(&root, &id).unwrap().into_json();
    assert_eq!(recovered["status"], "incomplete");
    assert!(recovered["totals"]["requests"]["count"].is_number());
    assert_eq!(
        bt_results::recover(&root, &id).unwrap().into_json(),
        recovered
    );
    assert_eq!(
        bt_results::record(&root, &id).unwrap().into_json(),
        recovered
    );
    assert_eq!(
        bt_results::list(&root).unwrap().remove(0).into_json(),
        recovered
    );
    assert!(bt_results::dashboard(&root, &id).is_ok());
}

#[test]
fn editing_saved_runs_keeps_originals_and_published_statistics_consistent() {
    use serde_json::{Value, json};
    let (_dir, plan, _) = fixture();
    let dir = plan.parent().unwrap();
    write_flow(
        &plan,
        "  vu.sample('Warmup', 400); await vu.sleep('800ms'); vu.sample('Measure', 12); await vu.get('/', {name:'Failed check', check:{status:201}}); await vu.sleep('400ms');",
    );
    edit_config(
        &plan,
        "{ flow: main, pacing: '10ms' }",
        "{ flow: main, loops: 1 }",
    );
    let run = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("run")
        .arg(&plan)
        .args(["--test", "load"])
        .env_remove("BT_DB_URL")
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    // The project's saved runs, as `bt --format json results <project>` lists them.
    let results = || -> Value {
        let output = Command::new(env!("CARGO_BIN_EXE_bt"))
            .args(["--format", "json", "results"])
            .arg(&plan)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    };
    // Studio edits and reads charts in process.
    let root = bt_results::directory(&plan);
    let edit = |change: Value, success: bool| {
        let outcome = serde_json::from_value(change.clone())
            .map_err(|e| e.to_string())
            .and_then(|change| bt_results::edit(&root, change).map_err(String::from));
        assert_eq!(outcome.is_ok(), success, "editing {change}: {outcome:?}");
    };
    let series = |id: &str, name: &str| {
        let series = ("custom".to_owned(), name.to_owned(), None);
        bt_results::scatter(&root, id, &series, None)
            .unwrap()
            .points
    };
    let dashboard = |id: &str| -> Value {
        serde_json::from_str(bt_results::dashboard(&root, id).unwrap().json()).unwrap()
    };
    let chart = |id: &str, range: [f64; 2], width: f64| {
        serde_json::to_value(bt_results::chart_window(&root, id, range, width).unwrap()).unwrap()
    };
    let window =
        |id: &str, range: [f64; 2]| bt_results::window_statistics(&root, id, range).unwrap().0;
    let original = results()[0]["id"].as_str().unwrap().to_owned();
    edit(
        json!({"action":"rename","id":original,"name":"Baseline","description":"A saved run"}),
        true,
    );
    let initial = results();
    assert_eq!(initial[0]["name"], "Baseline");
    let duration = (initial[0]["endedMs"].as_i64().unwrap()
        - initial[0]["startedMs"].as_i64().unwrap()) as f64
        / 1000.0;
    // Startup can take longer than the gap assumed by a fixed trim boundary.
    // Pick an actual point between the two recorded samples.
    let sample_ms = |name: &str| series(&original, name)[0].at_ms;
    let start = (sample_ms("Warmup") + sample_ms("Measure")
        - 2 * initial[0]["startedMs"].as_i64().unwrap()) as f64
        / 2000.;
    edit(
        json!({"action":"trim","id":original,"start":start,"end":duration,"copy":true}),
        true,
    );
    let list = results();
    let copy = list
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] != original)
        .unwrap();
    let id = copy["id"].as_str().unwrap();
    assert_eq!(copy["description"], "A saved run");
    assert!((copy["seconds"].as_f64().unwrap() - (duration - start)).abs() < 0.00001);
    let before = dashboard(id);
    assert_eq!(before["startMs"], copy["startedMs"]);
    assert!(!before["runErrors"].as_array().unwrap().is_empty());
    assert_eq!(series(id, "Measure").len(), 1);
    assert!(
        before["finalStatistics"]["requests"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["name"] != "Warmup")
    );
    edit(
        json!({"action":"clear","id":id,"raw":false,"errors":true}),
        true,
    );
    assert!(dashboard(id)["runErrors"].as_array().unwrap().is_empty());
    assert_eq!(series(id, "Measure").len(), 1);
    let zoom = chart(id, [0., 5.], 0.01);
    assert_eq!(zoom["width"], 0.01);
    assert!(
        zoom["observed"]
            .as_array()
            .unwrap()
            .iter()
            .any(|series| series[0] == "custom"
                && series[1] == "Measure"
                && series[2][0][1] == 12.)
    );
    assert!(
        zoom["ticks"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|t| t["rows"].as_array().unwrap())
            .any(|r| r["name"] == "Measure" && r["avgMs"] == 12.)
    );
    edit(
        json!({"action":"clear","id":id,"raw":true,"errors":false}),
        true,
    );
    assert!(series(id, "Measure").is_empty());
    assert!(
        window(id, [0., 5.])
            .iter()
            .any(|r| r["name"] == "Measure" && r["count"] == 1 && r["p95Ms"].is_null())
    );
    let fallback = chart(id, [0., 5.], 0.01);
    assert_eq!(fallback["width"], 1.);
    let after = dashboard(id);
    assert_eq!(before["finalStatistics"], after["finalStatistics"]);
    assert_eq!(before["summary"], after["summary"]);
    edit(
        json!({"action":"trim","id":id,"start":0,"end":0.5,"copy":false}),
        false,
    );
    edit(json!({"action":"delete","ids":[id,"../invalid"]}), false);
    assert_eq!(results().as_array().unwrap().len(), 2);
    assert_eq!(
        dashboard(&original)["runErrors"].as_array().unwrap().len(),
        1
    );
    // Studio keeps the run it shows open between reads; an edit of it is read anew.
    bt_results::prepare(&root, &original).unwrap();
    assert_eq!(series(&original, "Warmup").len(), 1);
    edit(
        json!({"action":"trim","id":original,"start":start,"end":duration,"copy":false}),
        true,
    );
    assert!(series(&original, "Warmup").is_empty());
    assert_eq!(series(&original, "Measure").len(), 1);
    let trimmed = dashboard(&original);
    assert!(
        trimmed["finalStatistics"]["requests"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["name"] != "Warmup")
    );
    assert_eq!(results().as_array().unwrap().len(), 2);
    edit(json!({"action":"delete","ids":[id,original]}), true);
    let orphan = "interrupted-test";
    let run_dir = dir.join("results").join(orphan);
    std::fs::create_dir_all(run_dir.join("data")).unwrap();
    std::fs::write(
        run_dir.join("run.json"),
        json!({"id":orphan,"status":"unfinalized","name":"Interrupted"}).to_string(),
    )
    .unwrap();
    let owner = std::fs::File::create(run_dir.join("data/writer.lock")).unwrap();
    owner.lock().unwrap();
    assert_eq!(results()[0]["status"], "unfinalized");
    edit(json!({"action":"delete","ids":[orphan]}), false);
    drop(owner);
    assert_eq!(results()[0]["status"], "interrupted");
    edit(json!({"action":"delete","ids":[orphan]}), true);
    assert_eq!(results(), json!([]));
}

#[test]
fn invalid_local_archive_mode_stops_before_load() {
    let (_dir, plan, _) = fixture();
    edit_config(&plan, "pacing: '10ms'", "loops: 1");
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("run")
        .arg(&plan)
        .args(["--test", "load"])
        .env("BT_DB_COMPACT_REQUEST_COLUMNS", "invalid")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("BT_DB_COMPACT_REQUEST_COLUMNS must be 0 or 1"));
    assert!(!stderr.contains("running without local results"));
}

#[test]
fn default_local_results_never_block_a_run_but_requested_storage_does() {
    let (_dir, plan, _) = fixture();
    edit_config(&plan, "pacing: '10ms'", "loops: 1");
    edit_config(
        &plan,
        "duration: '30s'",
        "duration: '5s', thresholds: [{ scope: 'request', metric: 'errorPct', lte: 0 }]",
    );
    // A file where the results directory belongs: the store cannot open, like a read-only checkout.
    std::fs::write(plan.with_file_name("results"), "not a directory").unwrap();
    let run = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg("run")
            .arg(&plan)
            .args(["--test", "load"])
            .env_remove("BT_DB_COMPACT_REQUEST_COLUMNS")
            .args(extra)
            .output()
            .unwrap()
    };
    let plain = run(&[]);
    let stderr = String::from_utf8_lossy(&plain.stderr);
    assert!(plain.status.success(), "{stderr}");
    assert!(stderr.contains("running without local results"), "{stderr}");
    assert!(
        String::from_utf8_lossy(&plain.stdout)
            .lines()
            .last()
            .unwrap()
            .starts_with("Threshold PASS:")
    );
    for extra in [&["--events"][..], &["--run-name", "nightly"][..]] {
        let required = run(extra);
        assert_eq!(required.status.code(), Some(1), "{extra:?}");
        assert!(
            !String::from_utf8_lossy(&required.stderr).contains("running without local results")
        );
    }
}

#[test]
fn report_after_a_failed_threshold_matches_saved_and_portable_results() {
    let dir = tempfile::tempdir().unwrap();
    let server = HttpServer::start(|_| Response::ok("secret response").close());
    let plan = project(
        dir.path(),
        server.address(),
        r#"await vu.transaction("Visit", async () => {
            vu.sample("Custom", 40);
            await vu.get('/list', {name:'List'});
            await vu.get('/private?key=private-value', {name:'Details',check:{status:404}});
        });"#,
        "{ flow: main, loops: 1 }",
    );
    edit_config(
        &plan,
        "duration: '30s'",
        "duration: '5s', thresholds: [{scope:'request',metric:'failedCount',lte:0}]",
    );
    let root = dir.path().join("store");
    let summary = dir.path().join("step-summary");
    std::fs::write(&summary, "Previous summary\n").unwrap();
    let command = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_bt"));
        c.current_dir(dir.path())
            .env_remove("BT_DB_URL")
            .env("GITHUB_STEP_SUMMARY", &summary);
        c
    };
    let run = command()
        .args([
            "run",
            ".",
            "--test",
            "load",
            "--results-dir",
            "store",
            "--events",
            "--report",
            "out/result.html",
            "--report",
            "out/result.json",
            "--report",
            "out/result.md",
            "--github-summary",
            "--description",
            "Warm cache | second pass",
            "--export-result",
            "portable/run.btresult",
        ])
        .output()
        .unwrap();
    assert_eq!(
        run.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let events = events(run.stdout);
    let last = events.last().unwrap();
    assert_eq!(last["type"], "summary");
    assert_eq!(last["thresholds"][0]["passed"], false);
    let id = events.iter().find(|e| e["type"] == "savedRun").unwrap()["id"]
        .as_str()
        .unwrap();
    let read = |name: &str| {
        std::fs::read_to_string(dir.path().join(name))
            .unwrap_or_else(|e| panic!("{name}: {e}: {}", String::from_utf8_lossy(&run.stderr)))
    };
    let json: serde_json::Value = serde_json::from_str(&read("out/result.json")).unwrap();
    assert_eq!(json["schemaVersion"], 1);
    assert_eq!(json["run"]["id"], id);
    assert_eq!(json["scenario"]["durationSeconds"], 5.0);
    assert_eq!(json["scenario"]["workloads"][0]["browser"], false);
    assert_eq!(json["scenario"]["profile"], "local");
    assert_eq!(json["run"]["status"], "failed");
    assert_eq!(json["thresholds"][0]["observed"], 1.0);
    // The custom sample contributes to totals, but not request thresholds.
    assert_eq!(json["thresholds"][0]["sampleCount"], 2);
    assert_eq!(json["totals"]["requests"]["count"], 3, "{json}");
    assert_eq!(json["finalStatistics"]["transactions"][0]["name"], "Visit");
    assert!(read("step-summary").starts_with("Previous summary\n"));
    assert!(read("step-summary").contains(&read("out/result.md")));
    let markdown = read("out/result.md");
    for expected in [
        "| Test | load |",
        "Warm cache &#124; second pass",
        "| Started | 20",
        "| Ended | 20",
        "| Avg | P50 | P95 | Max |",
        "### Scenario settings",
        "| HTTP | Closed |",
    ] {
        assert!(markdown.contains(expected), "{markdown}");
    }
    assert!(!markdown.contains("P99"));
    assert!(read("out/result.md").contains("0 of 1 passed"));
    assert!(read("out/result.html").contains("<!doctype html>"));
    for (i, source) in [id, "portable/run.btresult"].into_iter().enumerate() {
        let mut cmd = command();
        cmd.args([
            "results",
            "report",
            source,
            "-o",
            "saved.html",
            "-o",
            "saved.json",
            "-o",
            "saved.md",
            "--format",
            "json",
        ]);
        if i == 0 {
            cmd.arg("--results-dir").arg(&root);
        }
        let output = cmd.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()["id"],
            id
        );
        for ext in ["html", "md", "json"] {
            let original = read(&format!("out/result.{ext}"));
            assert_eq!(original.contains("Warm cache"), ext == "md");
            for secret in ["private-value", "secret response"] {
                assert!(!original.contains(secret));
            }
            assert!(
                original == read(&format!("saved.{ext}")),
                "different {ext} for {source}"
            );
        }
    }
    let comparison = command()
        .args([
            "results",
            "report",
            id,
            "--compare",
            "portable/run.btresult",
            "-o",
            "compare.html",
            "--results-dir",
        ])
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        comparison.status.success(),
        "{}",
        String::from_utf8_lossy(&comparison.stderr)
    );
    let html = read("compare.html");
    let data = html
        .split_once(r#"<script id="report-data" type="application/octet-stream">"#)
        .unwrap()
        .1
        .split_once("</script>")
        .unwrap()
        .0;
    use base64::Engine as _;
    let packed = base64::engine::general_purpose::STANDARD
        .decode(data)
        .unwrap();
    let pair: serde_json::Value =
        serde_json::from_reader(flate2::read::GzDecoder::new(packed.as_slice())).unwrap();
    assert_eq!(pair[0][0], json);
    assert_eq!(pair[0][1], json);
    assert_eq!(pair[1].as_array().unwrap().len(), 2);
    assert!(!dir.path().join("results").exists());
    let again = command()
        .args([
            "results",
            "report",
            id,
            "--results-dir",
            "store",
            "-o",
            "markdown:step-summary",
        ])
        .output()
        .unwrap();
    assert!(again.status.success());
    assert_eq!(read("step-summary").matches("## BreakTest").count(), 2);
}

#[test]
fn report_output_failures_do_not_suppress_other_artifacts() {
    let dir = tempfile::tempdir().unwrap();
    let plan = project(
        dir.path(),
        "localhost",
        r#"vu.sample('Test', 42);"#,
        "{ flow: main, loops: 1 }",
    );
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_bt"))
            .current_dir(dir.path())
            .env_remove("GITHUB_STEP_SUMMARY")
            .env_remove("BT_DB_URL")
            .arg("run")
            .arg(&plan)
            .args(["--test", "load"])
            .args(args)
            .output()
            .unwrap()
    };
    for args in [
        &["--report", "x.xml"][..],
        &["--report", "x.md", "--no-db"],
        &["--github-summary"],
        &["--report", "a.md", "--report", "a.md"],
        &["--export-result", "a.zip"],
        &["--report", "x.md", "--db-url", "http://localhost"],
    ] {
        assert!(!run(args).status.success(), "{args:?}");
    }
    assert!(!dir.path().join("results").exists());
    let result = run(&[
        "--report",
        "breaktest.config.ts/no.html",
        "--report",
        "other.json",
        "--export-result",
        "a.btresult",
    ]);
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&result.stderr).contains("cannot write report"));
    assert!(dir.path().join("a.btresult").is_file());
    let data: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("other.json")).unwrap()).unwrap();
    assert_eq!(data["run"]["status"], "finished");
}

#[test]
fn dropped_arrivals_during_the_warmup_do_not_fail_the_threshold() {
    let dir = TestDir::new("warm-drops");
    let plan = dir.join("breaktest.config.ts");
    // Arrivals find the only user busy. A user of its own keeps the run going past the warm-up.
    std::fs::write(&plan, r#"import {defineProject, flow} from 'breaktest';
export const ok=flow({name:'Working'},async vu=>{await vu.sleep('70ms');vu.sample('good',1)});
export const stay=flow({name:'Stay'},async vu=>{await vu.sleep('1800ms')});
const thresholds=[{scope:'test',metric:'droppedArrivals',lte:0}];
const test=(stages)=>({duration:'2500ms',thresholdWarmup:'1200ms',flows:[{flow:ok,model:'open',stages,maxUsers:1},{flow:stay,loops:1}],thresholds});
export default defineProject({name:'probe',tests:{
 early:test([{rate:50,hold:'500ms'},{rate:0}]),
 late:test([{rate:50}]),
}});"#).unwrap();
    let run = |args: &[&str]| {
        let result = Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg("run")
            .arg(&plan)
            .args(["--events", "--test"])
            .args(args)
            .output()
            .unwrap();
        let summary = events(result.stdout).pop().unwrap();
        assert!(
            summary["droppedArrivals"].as_u64().unwrap() > 0,
            "{summary}"
        );
        (result.status.code(), summary)
    };
    let (code, early) = run(&["early"]);
    assert_eq!(code, Some(0), "{early}");
    assert_eq!(early["thresholds"][0]["observed"], 0.0);
    assert_eq!(early["thresholdDroppedArrivals"], 0);

    let (code, late) = run(&["late"]);
    assert_eq!(code, Some(1), "{late}");
    let judged = late["thresholdDroppedArrivals"].as_u64().unwrap();
    assert!(judged > 0 && judged < late["droppedArrivals"].as_u64().unwrap());
    assert_eq!(late["thresholds"][0]["observed"], judged as f64);

    // A run that ends during its warm-up has judged nothing, which is not a pass.
    let (code, short) = run(&["early", "--duration", "800ms"]);
    assert_eq!(code, Some(1), "{short}");
    assert!(short["thresholds"][0]["observed"].is_null());
    assert_eq!(short["thresholds"][0]["reason"], "no matching samples");
}

#[test]
fn dropped_arrivals_gate_the_whole_test_and_disabled_flows_are_never_scheduled() {
    let dir = TestDir::new("drops");
    let plan = dir.join("breaktest.config.ts");
    std::fs::write(&plan, r#"import {defineProject, flow} from 'breaktest';
export const off=flow({name:'Off',disabled:true},async vu=>{throw Error("disabled executed")});
export const ok=flow({name:'Working'},async vu=>{await vu.sleep('70ms');vu.sample('good',1)});
export default defineProject({name:'probe',tests:{load:{duration:'500ms',setup:[off],teardown:[off],flows:[{flow:off},{flow:ok,model:'open',stages:[{rate:100}],maxUsers:1}],thresholds:[{scope:'test',metric:'droppedArrivals',lte:0}]}}});"#).unwrap();
    let report = dir.join("report.json");
    let result = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("run")
        .arg(&plan)
        .args(["--test", "load", "--events", "--report"])
        .arg(&report)
        .output()
        .unwrap();
    assert_eq!(
        result.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let summary = events(result.stdout).pop().unwrap();
    assert_eq!(summary["scriptErrors"], 0);
    assert!(summary["droppedArrivals"].as_u64().unwrap() > 0);
    assert_eq!(
        summary["thresholds"][0]["observed"].as_f64(),
        summary["droppedArrivals"].as_f64()
    );
    assert_eq!(summary["thresholds"][0]["passed"], false);
    let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(report).unwrap()).unwrap();
    assert_eq!(doc["run"]["metadata"], summary["runMetadata"]);
    assert_eq!(doc["run"]["metadata"]["version"], bt_plan::VERSION);
    assert_eq!(doc["scenario"]["workloads"].as_array().unwrap().len(), 1);
    edit_config(&plan, "scope:'test'", "scope:'request'");
    assert!(
        !Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg("check")
            .arg(&plan)
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn migration_strict_checks_comments_and_merged_reports_without_changing_normal_check() {
    let dir = TestDir::new("migration");
    let plan = project(
        &dir,
        "localhost",
        "// TODO(bt import): fix the assertion",
        "{flow:main,loops:1}",
    );
    let check = |strict| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_bt"));
        cmd.arg("check").arg(&plan).args(["--format", "json"]);
        if strict {
            cmd.arg("--migration-strict");
        }
        let result = cmd.output().unwrap();
        let data: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(result.status.success(), data["errors"] == 0);
        data
    };
    assert_eq!(check(false)["errors"], 0);
    assert_eq!(check(true)["diagnostics"][0]["code"], "migration-marker");
    write_flow(
        &plan,
        "/** REVIEW(bt import): approximated counter */\n/**\n * TODO(bt import): repair\n */",
    );
    assert_eq!(check(true)["errors"], 2);
    write_flow(
        &plan,
        "const body = '/** REVIEW(bt import): recorded text */';",
    );
    assert_eq!(check(true)["errors"], 0);
    write_flow(&plan, VISIT);
    let nested = dir.join("imports/shop");
    std::fs::create_dir_all(&nested).unwrap();
    let file = nested.join("import-report.json");
    std::fs::write(
        &file,
        r#"{"unsupported":[{"reason":"unsupported schedule"}]}"#,
    )
    .unwrap();
    assert_eq!(check(true)["errors"], 1);
    std::fs::write(&file, r#"{"unsupported":[{"resolved":true}]}"#).unwrap();
    assert_eq!(check(true)["errors"], 0);
}

#[test]
fn shared_iterations_are_per_entry_and_wake_waiting_users() {
    let dir = TestDir::new("shared-iterations");
    let plan = dir.join("breaktest.config.ts");
    std::fs::write(
        &plan,
        r#"import {defineProject, flow} from 'breaktest';
export const main=flow({name:'Task'},async vu=>{vu.sample('good',1)});
export default defineProject({name:'shared',tests:{load:{duration:'10s',order:'sequence',flows:[
 {flow:main,maxIterations:101,stages:[{users:10}],newUserEachIteration:false},
 {flow:main,name:'Fresh',maxIterations:101,stages:[{users:10}],maxUsers:4},
 {flow:main,name:'Limited',loops:2,maxIterations:10,stages:[{users:3}]},
 {flow:main,name:'Delayed',maxIterations:1,stages:[{users:5,ramp:'8s'}],pacing:'8s'},
 {flow:main,name:'Open',maxIterations:7,model:'open',stages:[{rate:100}]}
]}}});"#,
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("run")
        .arg(&plan)
        .args(["--test", "load", "--events"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let summary = events(result.stdout).pop().unwrap();
    assert_eq!(summary["rows"][0]["count"], 216, "{summary}");
    assert!(summary["seconds"].as_f64().unwrap() < 5.0, "{summary}");
    edit_config(&plan, "maxIterations:1,stages", "maxIterations:0,stages");
    let invalid = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("check")
        .arg(&plan)
        .output()
        .unwrap();
    assert!(!invalid.status.success());
}

/// A run in the background with a control directory of its own.
fn spawn_run(dir: &Path, plan: &Path, args: &[&str]) -> std::process::Child {
    Command::new(env!("CARGO_BIN_EXE_bt"))
        .env("BT_RUN_CONTROL_DIR", dir.join("control"))
        .env_remove("BT_DB_URL")
        .arg("run")
        .arg(plan)
        .args(["--test", "load", "--workers", "1", "--run-name=Night run"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

fn follow_run(dir: &Path, id: &str) -> std::process::Child {
    Command::new(env!("CARGO_BIN_EXE_bt"))
        .env("BT_RUN_CONTROL_DIR", dir.join("control"))
        .args(["control", "follow", id])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// The record of the only stored run of the project at `plan`, and its ID.
fn stored_run(plan: &Path) -> (String, serde_json::Value) {
    let root = bt_results::directory(plan);
    let runs = serde_json::to_value(bt_results::list(&root).unwrap()).unwrap();
    let run = runs[0].clone();
    (run["id"].as_str().unwrap().to_owned(), run)
}

fn next_of(
    events: &mut impl Iterator<Item = serde_json::Value>,
    wanted: impl Fn(&serde_json::Value) -> bool,
) -> serde_json::Value {
    events.find(wanted).expect("the run ended first")
}

fn json_lines(child: &mut std::process::Child) -> impl Iterator<Item = serde_json::Value> + use<> {
    BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
}

#[test]
fn a_run_outlives_the_studio_that_started_it_and_is_followed_by_another() {
    let (dir, plan, _) = fixture();
    let mut run = spawn_run(&dir, &plan, &["--control", "--events"]);
    let mut events = json_lines(&mut run);
    next_of(&mut events, |e| e["type"] == "tick" && e["requests"] != 0);
    // Studio crashes: every pipe of the run closes.
    drop(events);
    drop((run.stdin.take(), run.stderr.take()));
    std::thread::sleep(Duration::from_millis(1500));

    let (id, _) = stored_run(&plan);
    let mut follower = follow_run(&dir, &id);
    let mut commands = follower.stdin.take().unwrap();
    let mut events = json_lines(&mut follower);
    let attached = events.next().unwrap();
    assert_eq!(attached["type"], "attached");
    let so_far = &attached["run"];
    assert_eq!(
        (&so_far["test"], &so_far["name"]),
        (&"load".into(), &"Night run".into())
    );
    assert!(
        so_far["ticks"][""].as_array().unwrap().len() >= 2,
        "{so_far}"
    );
    assert!(so_far.to_string().contains(&id));

    next_of(&mut events, |e| e["type"] == "tick" && e["requests"] != 0);
    writeln!(commands, "pause").unwrap();
    next_of(&mut events, |e| e["type"] == "paused");
    writeln!(commands, "resume").unwrap();
    next_of(&mut events, |e| e["type"] == "resumed");
    writeln!(commands, r#"{{"scatter":["request","GET /",null]}}"#).unwrap();
    next_of(&mut events, |e| e["type"] == "scatterHistory");
    writeln!(commands, "stop").unwrap();
    next_of(&mut events, |e| e["type"] == "stopping");
    assert_eq!(
        next_of(&mut events, |e| e["type"] == "savedRun")["id"],
        id.as_str()
    );
    next_of(&mut events, |e| e["type"] == "summary");
    assert!(run.wait().unwrap().success());
    assert!(follower.wait().unwrap().success(), "exits as the run does");
    let (_, record) = stored_run(&plan);
    assert_eq!(record["status"], "stopped", "{record}");
    // Nothing is left to follow.
    assert!(!follow_run(&dir, &id).wait().unwrap().success());
}

#[test]
fn a_run_started_in_a_terminal_is_followed_and_can_be_ended_at_once() {
    let (dir, plan, _) = fixture();
    let run = spawn_run(&dir, &plan, &["--progress-interval", "1s"]);
    let mut id = None;
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(100));
        let root = bt_results::directory(&plan);
        id = bt_results::list(&root)
            .ok()
            .and_then(|runs| Some(runs.first()?.id().to_owned()));
        if id.is_some() {
            break;
        }
    }
    std::thread::sleep(Duration::from_millis(2500));
    let mut follower = follow_run(&dir, &id.expect("the run is listed"));
    let mut commands = follower.stdin.take().unwrap();
    let mut events = json_lines(&mut follower);
    let attached = events.next().unwrap();
    let ticks = attached["run"]["ticks"][""].as_array().unwrap();
    assert!(
        ticks
            .iter()
            .any(|t| t["rows"][0]["p95Ms"].is_number() && t["rows"][0]["latencyBins"].is_array()),
        "{attached}"
    );
    next_of(&mut events, |e| e["type"] == "tick" && e["requests"] != 0);
    writeln!(commands, "kill").unwrap();
    assert_eq!(events.find(|e| e["type"] == "summary"), None);
    assert!(!follower.wait().unwrap().success());
    let output = run.wait_with_output().unwrap();
    assert!(!output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        !text.contains(r#""type":"#),
        "events are not printed: {text}"
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("Elapsed"));
}

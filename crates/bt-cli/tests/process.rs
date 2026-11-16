use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn fixture() -> (std::path::PathBuf, std::path::PathBuf) { fixture_with_delay(Duration::ZERO) }

fn fixture_with_delay(delay: Duration) -> (std::path::PathBuf, std::path::PathBuf) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut socket in listener.incoming().flatten() {
            let mut buf = [0; 4096];
            let _ = socket.read(&mut buf);
            std::thread::sleep(delay);
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
        }
    });
    let dir = std::env::temp_dir().join(format!(
        "bt-process-{}-{}",
        std::process::id(),
        address.port()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let plan = dir.join("plan.yaml");
    std::fs::write(
        &plan,
        format!(
            r#"version: 3
name: Process test
profiles: {{local: {{http: {{baseUrl: 'http://{address}'}}}}}}
flows:
  main:
    steps:
      - transaction:
          name: Visit
          steps:
            - request: {{name: Home, path: /}}
tests:
  load:
    duration: 30s
    flows:
      - {{flow: main, pacing: 10ms}}
"#
        ),
    )
    .unwrap();
    (plan, dir.join("results.csv"))
}

#[test]
fn standalone_validate_streams_events_and_csv_and_refuses_overwrite() {
    let (plan, csv) = fixture();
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
    let events: Vec<serde_json::Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(events.last().unwrap()["csv"]["rows"], 2);
    let request = events.iter().find(|e| e["type"] == "sample" && e["kind"] == "request").unwrap();
    let transaction = events.iter().find(|e| e["type"] == "sample" && e["kind"] == "transaction").unwrap();
    assert!(request["transactionId"].as_str().is_some());
    assert_eq!(request["transactionId"], transaction["transactionId"]);
    assert!(request["startMs"].as_f64().unwrap() >= 0.0);
    assert_eq!(request["transactionStartMs"], transaction["startMs"]);
    assert!(transaction["startMs"].as_f64().unwrap() <= request["startMs"].as_f64().unwrap());

    let contents = std::fs::read(&csv).unwrap();
    assert_eq!(String::from_utf8_lossy(&contents).lines().count(), 3);
    assert!(!run().status.success());
    assert_eq!(std::fs::read(&csv).unwrap(), contents);
    std::fs::remove_dir_all(plan.parent().unwrap()).unwrap();
}

#[test]
fn standalone_stop_flushes_csv_before_exit() {
    let (plan, csv) = fixture();
    // Stop must interrupt both pacing and pending ramp-up users.
    let yaml = std::fs::read_to_string(&plan).unwrap().replace("{flow: main, pacing: 10ms}", "{flow: main, stages: [{users: 2, ramp: 20s}], pacing: 10s}");
    assert!(yaml.contains("ramp: 20s"));
    std::fs::write(&plan, yaml).unwrap();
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
            if event["type"] == "tick" {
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
    let summary = events.last().unwrap();
    assert_eq!(summary["type"], "summary");
    let rows = summary["csv"]["rows"].as_u64().unwrap();
    assert!(rows > 0);
    assert_eq!(
        std::fs::read_to_string(&csv).unwrap().lines().count() as u64,
        rows + 1
    );
    std::fs::remove_dir_all(plan.parent().unwrap()).unwrap();
}

#[test]
fn validation_skips_think_time_and_streams_before_slow_response() {
    let (plan, csv) = fixture_with_delay(Duration::from_secs(3));
    let yaml = std::fs::read_to_string(&plan).unwrap().replace("      - transaction:", "      - think: 30s\n      - transaction:");
    std::fs::write(&plan, yaml).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_bt")).arg("validate").arg(&plan).arg("--events").stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            tx.send(serde_json::from_str::<serde_json::Value>(&line.unwrap()).unwrap()).unwrap();
        }
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let event = match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(event) => event,
            Err(_) => { let _ = child.kill(); panic!("validation did not start requests immediately"); }
        };
        assert_ne!(event["type"], "sample", "request must be announced before completion");
        if event["type"] == "requestStart" { assert_eq!(event["name"], "Home"); break; }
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
    std::fs::remove_dir_all(plan.parent().unwrap()).unwrap();
}

#[test]
fn validation_error_override_and_source_paths_work_with_duplicate_names() {
    let (plan,_) = fixture();
    let original=std::fs::read_to_string(&plan).unwrap();
    let yaml=original.replace("- request: {name: Home, path: /}","- request: {name: Same, path: /, assert: [{status: 201}]}\n            - request: {name: Same, path: /}");
    std::fs::write(&plan,yaml).unwrap();
    // A flow stops its iteration at a failed step unless told to go on.
    let by_default=Command::new(env!("CARGO_BIN_EXE_bt")).arg("validate").arg(&plan).arg("--events").output().unwrap();
    assert_eq!(String::from_utf8(by_default.stdout).unwrap().lines().filter(|line|line.contains("\"type\":\"sample\"")&&line.contains("\"kind\":\"request\"")).count(),1);
    for (policy,expected) in [("continue",2),("stop",1),("stopTest",1)] {
        let output=Command::new(env!("CARGO_BIN_EXE_bt")).arg("validate").arg(&plan).args(["--events","--on-error",policy]).output().unwrap();
        assert!(!output.status.success());
        let events:Vec<serde_json::Value>=String::from_utf8(output.stdout).unwrap().lines().map(|s|serde_json::from_str(s).unwrap()).collect();
        let requests:Vec<_>=events.iter().filter(|e|e["type"]=="sample"&&e["kind"]=="request").collect();
        assert_eq!(requests.len(),expected);
        assert_eq!(requests[0]["sourcePath"],serde_json::json!(["flows","main","steps","0","transaction","steps","0","request"]));
        if expected==2 {assert_eq!(requests[1]["sourcePath"][6],"1");}
        let tx=events.iter().find(|e|e["type"]=="sample"&&e["kind"]=="transaction").unwrap();
        assert_eq!(tx["sourcePath"],serde_json::json!(["flows","main","steps","0","transaction"]));
    }
    std::fs::remove_dir_all(plan.parent().unwrap()).unwrap();
}

#[test]
fn disabled_steps_are_skipped_by_check_validate_and_run() {
    let (plan, _) = fixture();
    let yaml = std::fs::read_to_string(&plan).unwrap()
        .replace("{flow: main, pacing: 10ms}", "{flow: main, loops: 1}")
        .replace("      - transaction:", "      - enabled: false\n        include: missing.yaml\n      - script: {file: missing.js}\n        enabled: false\n      - enabled: false\n        transaction:\n          name: Disabled controller\n          steps:\n            - request: {name: Never, url: 'http://127.0.0.1:1/'}\n      - think: 1h\n        enabled: false\n      - transaction:");
    std::fs::write(&plan, yaml).unwrap();
    for command in ["check", "validate", "run"] {
        let mut process = Command::new(env!("CARGO_BIN_EXE_bt"));
        process.arg(command).arg(&plan);
        if command != "check" { process.arg("--events"); }
        if command == "run" { process.args(["--test", "load", "--workers", "1"]); }
        let output = process.output().unwrap();
        assert!(output.status.success(), "{command}: {}", String::from_utf8_lossy(&output.stderr));
        if command != "check" {
            let events: Vec<serde_json::Value> = String::from_utf8(output.stdout).unwrap().lines().map(|line|serde_json::from_str(line).unwrap()).collect();
            let summary = events.iter().find(|e|e["type"]=="summary").unwrap();
            assert_eq!(summary["requests"], 1, "only Home should execute: {summary}");
            if command == "validate" {
                let samples: Vec<_> = events.iter().filter(|e|e["type"]=="sample").collect();
                assert_eq!(samples.len(), 2, "only Home and Visit should execute: {samples:?}");
                assert!(samples.iter().any(|s|s["name"]=="Home"));
            }
        }
    }
    std::fs::remove_dir_all(plan.parent().unwrap()).unwrap();
}

#[test]
fn native_parameters_are_listed_and_cli_overrides_the_file() {
    let (plan, _) = fixture();
    let yaml=std::fs::read_to_string(&plan).unwrap().replace("name: Home", "name: '${param(label,missing)}-${param(other,fallback)}'");
    std::fs::write(&plan,yaml).unwrap();let file=plan.parent().unwrap().join("parameters.yaml");std::fs::write(&file,"label: from-file\nother: 42\n").unwrap();
    let checked=Command::new(env!("CARGO_BIN_EXE_bt")).arg("check").arg(&plan).args(["--format","json"]).output().unwrap();assert!(checked.status.success());
    let check:serde_json::Value=serde_json::from_slice(&checked.stdout).unwrap();assert_eq!(check["parameters"],serde_json::json!(["label","other"]));
    let output=Command::new(env!("CARGO_BIN_EXE_bt")).arg("validate").arg(&plan).arg("--params").arg(&file).args(["--param","label=override=a","--events"]).output().unwrap();assert!(output.status.success(),"{}",String::from_utf8_lossy(&output.stderr));
    let events:Vec<serde_json::Value>=String::from_utf8(output.stdout).unwrap().lines().map(|s|serde_json::from_str(s).unwrap()).collect();assert!(events.iter().any(|e|e["type"]=="sample"&&e["name"]=="override=a-42"));
    for arg in ["missing-equals","=no-name"] { let failed=Command::new(env!("CARGO_BIN_EXE_bt")).arg("validate").arg(&plan).args(["--param",arg]).output().unwrap();assert!(!failed.status.success()); }
    std::fs::remove_dir_all(plan.parent().unwrap()).unwrap();
}

#[test]
fn validation_reports_compressed_body_timings_and_reused_socket() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let body: &[u8] = &[31, 139, 8, 0, 0, 0, 0, 0, 2, 255, 171, 86, 202, 77, 45, 46, 78, 76, 79, 85, 178, 82, 202, 72, 205, 201, 201, 87, 24, 37, 137, 33, 149, 106, 1, 213, 253, 237, 40, 58, 1, 0, 0];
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
    let dir = std::env::temp_dir().join(format!("bt-stats-{}-{}", std::process::id(), address.port()));
    std::fs::create_dir_all(&dir).unwrap();
    let plan = dir.join("plan.yaml");
    std::fs::write(&plan, format!("version: 3\nname: Stats\nprofiles: {{local: {{http: {{baseUrl: 'http://{address}'}}}}}}\nflows:\n  main:\n    steps:\n      - request: {{name: First, path: /, before: [{{script: {{inline: '{{ const until = Date.now() + 80; while (Date.now() < until) {{}} }}'}}}}]}}\n      - request: {{name: Second, path: /}}\ntests:\n  one: {{duration: 1m, flows: [{{flow: main, loops: 1}}]}}\n")).unwrap();
    let csv = dir.join("samples.csv");
    let output = Command::new(env!("CARGO_BIN_EXE_bt")).arg("validate").arg(&plan).arg("--events").arg("--csv").arg(&csv).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    server.join().unwrap();
    let all: Vec<serde_json::Value> = String::from_utf8(output.stdout).unwrap().lines().map(|s| serde_json::from_str(s).unwrap()).collect();
    let summary = all.iter().find(|e| e["type"] == "summary").unwrap();
    let events: Vec<_> = all.iter().filter(|e| e["type"] == "sample").collect();
    let csv_text = std::fs::read_to_string(&csv).unwrap();
    let csv_rows: Vec<Vec<_>> = csv_text.lines().skip(1).map(|line| line.split(',').collect()).collect();
    assert_eq!(events.len(), 2);
    let first = &events[0]["responseStats"];
    let second = &events[1]["responseStats"];
    assert!(first["overheadMs"].as_f64().unwrap() >= 70.0, "before script should be overhead");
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
        let csv_us: u64 = row[6].parse().unwrap();
        assert!((csv_us as f64 / 1000.0 - event["ms"].as_f64().unwrap()).abs() < 0.001);
        let aggregate = summary["rows"].as_array().unwrap().iter().find(|r| r["name"] == event["name"]).unwrap();
        assert_eq!(aggregate["avgMs"].as_f64().unwrap(), csv_us as f64 / 1000.0);
        for field in ["p50Ms", "p95Ms", "p99Ms"] {
            // HDR percentiles have three significant digits; they must still use network-only samples.
            let value = aggregate[field].as_f64().unwrap();
            assert!((value - event["ms"].as_f64().unwrap()).abs() < event["ms"].as_f64().unwrap() * 0.002 + 0.001);
        }
        let stats = &event["responseStats"];
        assert_eq!(stats["encodedBytes"], 43);
        assert_eq!(stats["decodedBytes"], 314);
        assert_eq!(stats["compression"], "gzip");
        assert!(stats["ttfbMs"].as_f64().unwrap() >= 15.0);
        assert!(stats["receiveMs"].as_f64().unwrap() >= 25.0);
        let total: f64 = ["dnsMs", "connectionMs", "sslMs", "gapMs", "waitMs", "receiveMs", "priorMs"]
            .iter().map(|field| stats[field].as_f64().unwrap_or(0.0)).sum();
        assert!((stats["totalMs"].as_f64().unwrap() - event["ms"].as_f64().unwrap()).abs() < 0.001);
        assert!(stats["overheadMs"].as_f64().unwrap() > 0.0);
        assert!((stats["totalMs"].as_f64().unwrap() - total).abs() < 0.001);
        assert_eq!(event["responseBody"].as_str().unwrap().len(), 314);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn wp1_response_retention_is_visible_in_validation_and_report_filters_csv() {
    let (plan,csv)=fixture();
    let original=std::fs::read_to_string(&plan).unwrap();
    let yaml=original.replace("- request: {name: Home, path: /}",r#"- request: {name: Keep, path: /, response: keep}
            - request: {name: Discard, path: /, response: discard}
            - request: {name: Good, path: /, response: keepOnError}
            - request: {name: Bad, path: /, response: keepOnError, assert: [{contains: missing}]}
            - request: {name: Hidden, path: /, report: never}
            - request: {name: HiddenSuccess, path: /, report: onError}"#);
    std::fs::write(&plan,yaml).unwrap();
    let output=Command::new(env!("CARGO_BIN_EXE_bt")).arg("validate").arg(&plan).args(["--events","--csv"]).arg(&csv).output().unwrap();
    let events=String::from_utf8(output.stdout).unwrap().lines().map(|l|serde_json::from_str::<serde_json::Value>(l).unwrap()).collect::<Vec<_>>();
    let samples=events.iter().filter(|e|e["type"]=="sample").collect::<Vec<_>>();
    let sample=|name:&str|samples.iter().find(|e|e["name"]==name).unwrap();
    assert_eq!(sample("Keep")["responseBody"],"ok");
    assert!(sample("Discard")["responseBody"].is_null());
    assert!(sample("Good")["responseBody"].is_null());
    assert_eq!(sample("Bad")["responseBody"],"ok");
    let rows=std::fs::read_to_string(csv).unwrap();assert!(!rows.contains("Hidden"));assert_eq!(rows.lines().count(),6);
    std::fs::remove_dir_all(plan.parent().unwrap()).unwrap();
}

#[test]
fn validation_csv_stdout_contains_only_csv() {
    let (plan, _) = fixture();
    let output = Command::new(env!("CARGO_BIN_EXE_bt")).arg("validate").arg(&plan)
        .args(["--csv", "-"]).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<_> = stdout.lines().collect();
    assert!(lines[0].starts_with("end_time_unix_us,kind,name,"));
    assert_eq!(lines.len(), 3);
    assert!(lines[1].contains(",request,Home,"));
    assert!(lines[2].contains(",transaction,Visit,"));
    let conflict = Command::new(env!("CARGO_BIN_EXE_bt")).arg("validate").arg(&plan)
        .args(["--csv", "-", "--events"]).output().unwrap();
    assert!(!conflict.status.success());
    assert!(conflict.stdout.is_empty());
    std::fs::remove_dir_all(plan.parent().unwrap()).unwrap();
}

#[test]
fn validation_stop_interrupts_parallel_requests_and_skips_teardown() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (sent, accepted) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") { let mut byte = [0]; socket.read_exact(&mut byte).unwrap(); head.push(byte[0]); }
        sent.send(()).unwrap();
        // Never respond: stopping must cancel the read rather than wait for a response timeout.
        let mut byte = [0];
        let _ = socket.read(&mut byte);
    });
    let dir = std::env::temp_dir().join(format!("bt-cancel-{}-{}", std::process::id(), address.port()));
    std::fs::create_dir_all(&dir).unwrap();
    let plan = dir.join("plan.yaml");
    let csv = dir.join("results.csv");
    std::fs::write(&plan, format!(r#"version: 3
name: Cancel validation
profiles: {{local: {{http: {{baseUrl: 'http://{address}', responseTimeout: 30s}}}}}}
flows:
  main:
    steps:
      - parallel:
          steps:
            - request: {{name: hanging, path: /}}
            - request: {{name: also-hanging, path: /}}
      - request: {{name: must-not-run, path: /}}
    teardown:
      - request: {{name: must-not-cleanup, path: /}}
tests:
  one: {{duration: 1m, flows: [{{flow: main, loops: 1}}]}}
"#)).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_bt")).arg("validate").arg(&plan)
        .args(["--control", "--events"]).arg("--csv").arg(&csv)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    if accepted.recv_timeout(Duration::from_secs(10)).is_err() {
        let _ = child.kill();
        panic!("validation never reached the test server: {}", String::from_utf8_lossy(&child.wait_with_output().unwrap().stderr));
    }
    let start = Instant::now();
    child.stdin.as_mut().unwrap().write_all(b"stop\n").unwrap();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(2) { let _ = child.kill(); panic!("validation ignored Stop"); }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(!stdout.contains("must-not-run"));
    assert!(!stdout.contains("must-not-cleanup"));
    assert!(stdout.contains("\"type\":\"summary\""));
    assert_eq!(std::fs::read_to_string(csv).unwrap().lines().count(), 1);
    server.join().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn validate_without_tests_runs_each_flow_once() {
    let (plan, _) = fixture();
    let original = std::fs::read_to_string(&plan).unwrap();
    let yaml = format!("{}  second:\n    steps:\n      - request: {{name: Second, path: /second}}\n", original.split("tests:").next().unwrap());
    std::fs::write(&plan, &yaml).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("validate").arg(&plan).arg("--events").output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let events: Vec<serde_json::Value> = String::from_utf8(output.stdout).unwrap()
        .lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    let requests: Vec<_> = events.iter().filter(|e| e["type"] == "sample" && e["kind"] == "request").collect();
    assert_eq!(requests.len(), 2, "{events:?}");
    assert_eq!(std::fs::read_to_string(&plan).unwrap(), yaml);
    for args in [vec!["run"], vec!["validate", "--test", "missing"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_bt")).args(args).arg(&plan).output().unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("test"));
    }
    std::fs::remove_dir_all(plan.parent().unwrap()).unwrap();
}

#[test]
fn import_curl_sends_what_the_command_sends() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        for mut socket in listener.incoming().flatten() {
            socket.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
            let mut seen = Vec::new();
            let mut buf = [0; 4096];
            while let Ok(n) = socket.read(&mut buf) {
                if n == 0 { break; }
                seen.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&seen);
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
                    if body.len() >= length { break; }
                }
            }
            let _ = tx.send(String::from_utf8_lossy(&seen).into_owned());
            let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
        }
    });
    let dir = std::env::temp_dir().join(format!("bt-curl-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let plan = dir.join("plan.yaml");
    let command = format!("curl 'http://{address}/api/items?x=1' -X PATCH -H 'X-Token: abc' -b 'sid=42' --data-raw '{{\"n\":1}}' -H 'Content-Type: application/json'");
    let output = Command::new(env!("CARGO_BIN_EXE_bt")).args(["import-curl", &command, "--out"]).arg(&plan).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let output = Command::new(env!("CARGO_BIN_EXE_bt")).arg("validate").arg(&plan).output().unwrap();
    assert!(output.status.success(), "{}\n{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    let sent = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let lower = sent.to_ascii_lowercase();
    assert!(sent.starts_with("PATCH /api/items?x=1 HTTP/1.1"), "{sent}");
    assert!(lower.contains("x-token: abc") && lower.contains("cookie: sid=42") && lower.contains("content-type: application/json"), "{sent}");
    assert!(sent.ends_with("{\"n\":1}"), "{sent}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A server that hands out a new CSRF token with every form and accepts only the latest.
fn token_server() -> std::net::SocketAddr {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let mut issued = 0u32;
        for mut socket in listener.incoming().flatten() {
            socket.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
            let mut seen = Vec::new();
            let mut buf = [0; 4096];
            while let Ok(n) = socket.read(&mut buf) {
                if n == 0 { break; }
                seen.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&seen);
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
                    if body.len() >= length { break; }
                }
            }
            let text = String::from_utf8_lossy(&seen).into_owned();
            let (status, body) = if text.starts_with("GET /form") {
                issued += 1;
                ("200 OK", format!(r#"<form><input type="hidden" name="_csrf" value="live-token-{issued:06}"></form>"#))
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
    let dir = std::env::temp_dir().join(format!("bt-har-correlate-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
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
        let output = Command::new(env!("CARGO_BIN_EXE_bt")).arg("import-har").arg(&file).arg("--out").arg(dir.join(out)).args(["--delay", "none"]).args(extra).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        Command::new(env!("CARGO_BIN_EXE_bt")).arg("validate").arg(dir.join(out)).output().unwrap()
    };
    let correlated = import("correlated.yaml", &[]);
    assert!(correlated.status.success(), "{}\n{}", String::from_utf8_lossy(&correlated.stdout), std::fs::read_to_string(dir.join("correlated.yaml")).unwrap());
    assert!(std::fs::read_to_string(dir.join("correlated.yaml")).unwrap().contains("${spring_csrf_token}"));
    let recorded = import("recorded.yaml", &["--no-correlate"]);
    assert!(!recorded.status.success(), "the recorded token is refused: {}", String::from_utf8_lossy(&recorded.stdout));
    let listed = Command::new(env!("CARGO_BIN_EXE_bt")).arg("import-har").arg(&file).arg("--correlations").output().unwrap();
    let proposals: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(proposals[0]["id"], "spring-csrf-token@0:1");
    assert_eq!(proposals[0]["targetLabels"][0], "POST /save");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn record_proxies_marks_transactions_from_stdin_and_writes_the_plan() {
    let address = token_server();
    let dir = std::env::temp_dir().join(format!("bt-record-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_bt"))
        .args(["record", "--port", "0", "--name", "Shop", "--out"]).arg(dir.join("plan.yaml"))
        .arg("--ca-dir").arg(dir.join("ca"))
        .stdin(Stdio::piped()).stderr(Stdio::piped()).stdout(Stdio::null())
        .spawn().unwrap();
    let mut stderr = BufReader::new(child.stderr.take().unwrap());
    let mut line = String::new();
    stderr.read_line(&mut line).unwrap();
    let proxy = line.trim().strip_prefix("Recording on ").and_then(|r| r.split_whitespace().next()).expect(&line).to_owned();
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
    assert!(send(format!("GET http://{address}/form HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n")).contains("live-token-"));
    mark("Save");
    send(format!("POST http://{address}/save HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 30\r\nConnection: close\r\n\r\n_csrf=live-token-000001&item=7"));
    writeln!(stdin, "stop").unwrap();
    let status = child.wait().unwrap();
    assert!(status.success());
    let plan = std::fs::read_to_string(dir.join("plan.yaml")).unwrap();
    assert!(plan.contains("name: Open form") && plan.contains("name: Save") && plan.contains("${spring_csrf_token}"), "{plan}");
    assert!(dir.join("plan.har").is_file() && dir.join("ca/ca.pem").is_file());
    // The recorded plan replays: the token is taken from the form each time.
    let output = Command::new(env!("CARGO_BIN_EXE_bt")).arg("validate").arg(dir.join("plan.yaml")).output().unwrap();
    assert!(output.status.success(), "{}\n{plan}", String::from_utf8_lossy(&output.stdout));
    // What was recorded is kept beside the plan, and a validation run for the Studio names
    // the recording of each request.
    let store = dir.join("plan.recorded");
    let stored: Vec<String> = std::fs::read_dir(&store).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".json")).collect();
    assert_eq!(stored.len(), 2, "{stored:?}");
    let output = Command::new(env!("CARGO_BIN_EXE_bt")).arg("validate").arg(dir.join("plan.yaml")).arg("--events").output().unwrap();
    let events: Vec<serde_json::Value> = String::from_utf8(output.stdout).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    let requests: Vec<_> = events.iter().filter(|e| e["type"] == "sample" && e["kind"] == "request").collect();
    assert_eq!(requests.len(), 2);
    for request in &requests {
        let recording: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(store.join(format!("{}.json", request["rec"].as_str().expect("rec")))).unwrap()).unwrap();
        assert_eq!(recording["request"]["url"].as_str().unwrap().split('?').next(), request["url"].as_str().unwrap().split('?').next());
    }
    let form: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(store.join(format!("{}.json", requests[0]["rec"].as_str().unwrap()))).unwrap()).unwrap();
    assert!(form["response"]["body"]["text"].as_str().unwrap().contains("live-token-"), "{form}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn validation_events_carry_the_variables_after_each_request_and_what_it_changed() {
    let (plan, _) = fixture();
    let yaml = std::fs::read_to_string(&plan).unwrap().replace(
        "            - request: {name: Home, path: /}",
        "            - set: {tenant: acme}\n            - request: {name: Home, path: /, rec: ka1, extract: {word: {regex: '(o.)'}}}\n            - request: {name: Next, path: '/${word}'}\n            - script: {inline: 'vars.set(\"fromScript\", \"é\".repeat(3000))'}\n            - request: {name: Last, path: /}",
    );
    std::fs::write(&plan, yaml).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_bt")).arg("validate").arg(&plan).arg("--events").output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stdout));
    let events: Vec<serde_json::Value> = String::from_utf8(output.stdout).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    let requests: Vec<_> = events.iter().filter(|e| e["type"] == "sample" && e["kind"] == "request").collect();
    assert_eq!(requests.len(), 3);
    // By name: the value, and whether this request set or changed it.
    let variables = |event: &serde_json::Value| -> Vec<(String, String, bool)> {
        event["variables"].as_array().expect("variables").iter().map(|v| (v["name"].as_str().unwrap().to_owned(), v["value"].as_str().unwrap().to_owned(), v["changed"].as_bool().unwrap())).collect()
    };
    assert_eq!(requests[0]["rec"], "ka1");
    assert_eq!(variables(requests[0]), [("tenant".into(), "acme".into(), false), ("word".into(), "ok".into(), true)]);
    // The same value extracted again is not a change; a request without `rec` names none.
    assert!(requests[1].get("rec").is_none());
    assert_eq!(requests[1]["url"].as_str().unwrap().rsplit('/').next(), Some("ok"));
    assert_eq!(variables(requests[1]), [("tenant".into(), "acme".into(), false), ("word".into(), "ok".into(), false)]);
    // What a script set between two requests is there, unchanged by the request; a long value is cut.
    let last = variables(requests[2]);
    assert_eq!(last.iter().map(|(name, _, changed)| (name.as_str(), *changed)).collect::<Vec<_>>(), [("fromScript", false), ("tenant", false), ("word", false)]);
    assert_eq!(last[0].1, "é".repeat(2048));
    assert_eq!(requests[2]["variables"][0]["truncated"], true);
    assert!(requests[0]["variables"][0].get("truncated").is_none());
    // Transactions carry no variables, and neither does a run that is not for the Studio.
    let transaction = events.iter().find(|e| e["type"] == "sample" && e["kind"] == "transaction").unwrap();
    assert!(transaction.get("variables").is_none() && transaction.get("rec").is_none());
    std::fs::remove_dir_all(plan.parent().unwrap()).unwrap();
}

#[test]
fn validate_waits_for_think_time_only_with_think_time() {
    let (plan, _) = fixture();
    let yaml = std::fs::read_to_string(&plan).unwrap().replace("      - transaction:", "      - think: 3s\n      - transaction:");
    std::fs::write(&plan, yaml).unwrap();
    let run = |extra: &[&str]| {
        let started = Instant::now();
        let output = Command::new(env!("CARGO_BIN_EXE_bt")).arg("validate").arg(&plan).args(extra).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        started.elapsed()
    };
    let skipped = run(&[]);
    assert!(skipped < Duration::from_millis(2500), "default validation waited {skipped:?}");
    let honoured = run(&["--think-time"]);
    assert!(honoured >= Duration::from_secs(3), "--think-time did not wait: {honoured:?}");
    std::fs::remove_dir_all(plan.parent().unwrap()).unwrap();
}

/// A HAR of two transactions, ten seconds apart, whose requests go to the fixture server.
fn two_transaction_har(plan: &std::path::Path) -> std::path::PathBuf {
    let text = std::fs::read_to_string(plan).unwrap();
    let start = text.find("http://127.0.0.1:").unwrap();
    let base = &text[start..start + text[start..].find('\'').unwrap()];
    let entry = |second: u32, path: &str| serde_json::json!({
        "startedDateTime": format!("2026-11-10T10:00:{second:02}.000Z"), "time": 10.0, "serverIPAddress": "127.0.0.1",
        "request": {"method": "GET", "url": format!("{base}{path}"), "headers": []},
        "response": {"status": 200, "headers": [], "content": {"mimeType": "text/plain", "text": "ok"}},
    });
    let har = plan.with_file_name("recording.har");
    std::fs::write(&har, serde_json::json!({"log": {"entries": [entry(0, "/one"), entry(10, "/two")]}}).to_string()).unwrap();
    har
}

#[test]
fn imported_think_time_variables_drive_the_pause_under_think_time() {
    let (plan, _) = fixture();
    let har = two_transaction_har(&plan);
    let out = plan.with_file_name("imported.yaml");
    let import = |extra: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_bt")).arg("import-har").arg(&har).arg("--out").arg(&out).args(extra).output().unwrap();
        (output.status.success(), String::from_utf8_lossy(&output.stderr).into_owned())
    };
    let validate = |extra: &[&str]| {
        let started = Instant::now();
        let output = Command::new(env!("CARGO_BIN_EXE_bt")).arg("validate").arg(&out).args(extra).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        started.elapsed()
    };
    // Equal minimum and maximum make the random pause exact: the variables decide it.
    let (ok, stderr) = import(&["--delay", "random", "--min-ms", "1000", "--max-ms", "1000", "--think-variables"]);
    assert!(ok && stderr.contains("`thinkMin` (1s) and `thinkMax` (1s)"), "{stderr}");
    let yaml = std::fs::read_to_string(&out).unwrap();
    assert!(yaml.contains("variables:\n      thinkMin: 1s\n      thinkMax: 1s") && yaml.contains("${thinkMin}"), "{yaml}");
    let skipped = validate(&[]);
    assert!(skipped < Duration::from_millis(900), "default validation waited {skipped:?}");
    let one = validate(&["--think-time"]);
    assert!(one >= Duration::from_millis(950) && one < Duration::from_millis(2800), "pause of 1s took {one:?}");
    // Changing the profile's variables changes the pause, the flow stays as it is.
    std::fs::write(&out, yaml.replace("thinkMin: 1s", "thinkMin: 3s").replace("thinkMax: 1s", "thinkMax: 3s")).unwrap();
    let three = validate(&["--think-time"]);
    assert!(three >= Duration::from_millis(2950) && three < Duration::from_secs(8), "pause of 3s took {three:?}");
    // Gaussian with renamed variables, and a fixed pause with its own name.
    let (ok, stderr) = import(&["--delay", "gaussian", "--min-ms", "2000", "--max-ms", "2000", "--think-min-var", "shortest", "--think-max-var", "longest"]);
    assert!(ok, "{stderr}");
    let yaml = std::fs::read_to_string(&out).unwrap();
    assert!(yaml.contains("shortest: 2s") && yaml.contains("${longest}") && !yaml.contains("thinkMin"), "{yaml}");
    let two = validate(&["--think-time"]);
    assert!(two >= Duration::from_millis(1950) && two < Duration::from_secs(6), "{two:?}");
    let (ok, stderr) = import(&["--delay", "fixed", "--fixed-ms", "1500", "--think-var", "wait"]);
    assert!(ok, "{stderr}");
    let yaml = std::fs::read_to_string(&out).unwrap();
    assert!(yaml.contains("wait: 1500ms") && yaml.contains("delay: \"${wait}\""), "{yaml}");
    let fixed = validate(&["--think-time"]);
    assert!(fixed >= Duration::from_millis(1450) && fixed < Duration::from_secs(5), "{fixed:?}");
    std::fs::write(&out, yaml.replace("wait: 1500ms", "wait: 2s")).unwrap();
    assert!(validate(&["--think-time"]) >= Duration::from_millis(1950));
    // Refusals: a bad name, a range the wrong way round, a mode without a range.
    let (ok, stderr) = import(&["--delay", "random", "--think-min-var", "2fast"]);
    assert!(!ok && stderr.contains("`2fast`"), "{stderr}");
    let (ok, stderr) = import(&["--delay", "random", "--min-ms", "9000", "--max-ms", "1000", "--think-variables"]);
    assert!(!ok && stderr.contains("longer than the maximum"), "{stderr}");
    let (ok, stderr) = import(&["--delay", "none", "--think-variables"]);
    assert!(!ok && stderr.contains("only apply"), "{stderr}");
    // A name the delay mode does not use is refused, not ignored.
    let (ok, stderr) = import(&["--delay", "random", "--think-var", "wait"]);
    assert!(!ok && stderr.contains("`--think-var` does not apply to the random delay"), "{stderr}");
    let (ok, stderr) = import(&["--delay", "fixed", "--think-min-var", "a", "--think-max-var", "a"]);
    assert!(!ok && stderr.contains("`--think-min-var` and `--think-max-var` do not apply to the fixed delay, which uses `--think-var`"), "{stderr}");
    // A bad think variable in the profile is found by `bt check`, before anything runs.
    std::fs::write(&out, yaml.replace("wait: 1500ms", "wait: '5'")).unwrap();
    let check = Command::new(env!("CARGO_BIN_EXE_bt")).arg("check").arg(&out).output().unwrap();
    let checked = String::from_utf8_lossy(&check.stdout).into_owned() + &String::from_utf8_lossy(&check.stderr);
    assert!(!check.status.success() && checked.contains("`${wait}` is `5`") && checked.contains("needs a unit"), "{checked}");
    std::fs::remove_dir_all(plan.parent().unwrap()).unwrap();
}

#[test]
fn validate_waits_for_throttle_steps_only_with_think_time() {
    let (plan, _) = fixture();
    // Three passes of a 1/s throttle step: the second and third wait a second each.
    let yaml = std::fs::read_to_string(&plan).unwrap().replace("      - transaction:", "      - repeat: {count: 3, steps: [{throttle: 1/s}]}\n      - transaction:");
    std::fs::write(&plan, yaml).unwrap();
    let run = |extra: &[&str]| {
        let started = Instant::now();
        let output = Command::new(env!("CARGO_BIN_EXE_bt")).arg("validate").arg(&plan).args(extra).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        started.elapsed()
    };
    let skipped = run(&[]);
    assert!(skipped < Duration::from_millis(1500), "default validation waited {skipped:?}");
    let honoured = run(&["--think-time"]);
    assert!(honoured >= Duration::from_millis(1900), "--think-time did not wait for the throttle step: {honoured:?}");
    std::fs::remove_dir_all(plan.parent().unwrap()).unwrap();
}

#[test]
fn validation_events_carry_the_request_as_sent() {
    let (plan, _) = fixture();
    let yaml = std::fs::read_to_string(&plan).unwrap().replace(
        "- request: {name: Home, path: /}",
        "- request: {name: Home, method: POST, path: /submit, headers: {X-Sent: hello}, body: 'a=1&b=2'}\n            - request: {name: Bin, method: POST, path: /bin, body: {file: bin.dat}}",
    );
    std::fs::write(&plan, yaml).unwrap();
    std::fs::write(plan.parent().unwrap().join("bin.dat"), [0xff, 0x00, 0x80]).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_bt")).arg("validate").arg(&plan).arg("--events").output().unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    let samples: Vec<serde_json::Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).filter(|e: &serde_json::Value| e["type"] == "sample" && e["kind"] == "request").collect();
    assert_eq!(samples.len(), 2, "{text}{}", String::from_utf8_lossy(&output.stderr));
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
    std::fs::remove_dir_all(plan.parent().unwrap()).unwrap();
}

#[test]
fn a_project_checks_the_same_from_inside_its_folder() {
    let dir = std::env::temp_dir().join(format!("bt-process-relative-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("flows")).unwrap();
    std::fs::write(dir.join("breaktest.yaml"), "version: 3\nname: P\ninclude: ['*/*.yaml', '**/*.yaml']\nprofiles: {local: {http: {baseUrl: 'http://localhost'}}}\n").unwrap();
    std::fs::write(dir.join("flows/main.yaml"), "steps:\n  - request: {name: Home, path: /}\n").unwrap();
    for (folder, target) in [(&dir, "breaktest.yaml"), (&dir, "./breaktest.yaml"), (&dir, "."), (&dir.join("flows"), "../breaktest.yaml")] {
        let output = Command::new(env!("CARGO_BIN_EXE_bt")).current_dir(folder).arg("check").arg(target).args(["--format", "json"]).output().unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{target}: {text}{}", String::from_utf8_lossy(&output.stderr));
        assert!(!text.contains("include-empty") && !text.contains("include-kind") && !text.contains("not-included"), "{target}: {text}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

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
            r#"version: 2
name: Process test
defaults: {{http: {{baseUrl: 'http://{address}'}}}}
flows:
  main:
    steps:
      - transaction:
          name: Visit
          steps:
            - request: {{name: Home, path: /}}
scenarios:
  load:
    workloads:
      - {{flow: main, users: 1, duration: 30s, pacing: {{fixed: 10ms}}}}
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
    let yaml = std::fs::read_to_string(&plan).unwrap().replace("users: 1, duration: 30s, pacing: {fixed: 10ms}", "users: 2, rampUp: 20s, duration: 30s, pacing: {fixed: 10s}");
    std::fs::write(&plan, yaml).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("run")
        .arg(&plan)
        .args(["--events", "--control", "--workers", "1"])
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
    for (policy,expected) in [("continue",2),("stopTest",1)] {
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
        .replace("users: 1, duration: 30s, pacing: {fixed: 10ms}", "users: 1, iterations: 1")
        .replace("      - transaction:", "      - enabled: false\n        include: missing.yaml\n      - script: {file: missing.js}\n        enabled: false\n      - enabled: false\n        transaction:\n          name: Disabled controller\n          steps:\n            - request: {name: Never, url: 'http://127.0.0.1:1/'}\n      - think: 1h\n        enabled: false\n      - transaction:");
    std::fs::write(&plan, yaml).unwrap();
    for command in ["check", "validate", "run"] {
        let mut process = Command::new(env!("CARGO_BIN_EXE_bt"));
        process.arg(command).arg(&plan);
        if command != "check" { process.arg("--events"); }
        if command == "run" { process.args(["--workers", "1"]); }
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
    std::fs::write(&plan, format!("version: 2\nname: Stats\ndefaults: {{http: {{baseUrl: 'http://{address}'}}}}\nflows:\n  main:\n    steps:\n      - request: {{name: First, path: /}}\n      - request: {{name: Second, path: /}}\nscenarios:\n  one: {{workloads: [{{flow: main, users: 1, iterations: 1}}]}}\n")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_bt")).arg("validate").arg(&plan).arg("--events").output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    server.join().unwrap();
    let events: Vec<serde_json::Value> = String::from_utf8(output.stdout).unwrap().lines().map(|s| serde_json::from_str(s).unwrap()).filter(|s: &serde_json::Value| s["type"] == "sample").collect();
    assert_eq!(events.len(), 2);
    let first = &events[0]["responseStats"];
    let second = &events[1]["responseStats"];
    assert_eq!(first["reused"], false);
    assert!(first["dnsMs"].is_number());
    assert!(first["connectionMs"].is_number());
    assert!(first["sslMs"].is_null());
    assert!(first["tlsVersion"].is_null());
    assert_eq!(first["destination"], address.to_string());
    assert!(first["source"].as_str().unwrap().starts_with("127.0.0.1:"));
    assert_eq!(second["reused"], true);
    assert!(second["dnsMs"].is_null());
    assert!(second["connectionMs"].is_null());
    assert_eq!(first["source"], second["source"]);
    for event in &events {
        let stats = &event["responseStats"];
        assert_eq!(stats["encodedBytes"], 43);
        assert_eq!(stats["decodedBytes"], 314);
        assert_eq!(stats["compression"], "gzip");
        assert!(stats["ttfbMs"].as_f64().unwrap() >= 15.0);
        assert!(stats["receiveMs"].as_f64().unwrap() >= 25.0);
        let total = stats["ttfbMs"].as_f64().unwrap() + stats["receiveMs"].as_f64().unwrap();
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

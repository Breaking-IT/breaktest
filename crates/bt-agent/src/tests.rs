use super::*;
use std::io::Cursor;
use std::sync::atomic::{AtomicUsize, Ordering};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Fixture {
    path: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "bt-agent-tests-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
    fn server(&self) -> Server {
        Server::new(&self.path, PathBuf::from("unused-engine"), false, false).unwrap()
    }
    fn write(&self, name: &str, text: &str) {
        fs::write(self.path.join(name), text).unwrap();
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
fn initialize() -> Value {
    json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","clientInfo":{"name":"tests","version":"1"},"capabilities":{}}})
}
fn initialized() -> Value {
    json!({"jsonrpc":"2.0","method":"notifications/initialized"})
}
fn rpc(f: &Fixture, messages: &[Value]) -> Vec<Value> {
    let input = messages
        .iter()
        .map(|v| format!("{v}\n"))
        .collect::<String>();
    let mut output = Vec::new();
    serve_io(f.server(), Cursor::new(input), &mut output).unwrap();
    String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}
#[test]
fn protocol_handshake_notifications_and_tool_discovery() {
    let f = Fixture::new();
    let responses = rpc(
        &f,
        &[
            json!({"jsonrpc":"2.0","id":0,"method":"tools/list"}),
            initialize(),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            initialized(),
            json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":999}}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/list"}),
        ],
    );
    assert_eq!(
        responses.len(),
        4,
        "notifications must never receive responses"
    );
    assert_eq!(responses[0]["error"]["code"], -32002);
    assert_eq!(responses[1]["result"]["serverInfo"]["name"], "breaktest");
    assert_eq!(responses[2]["error"]["code"], -32002);
    let names = responses[3]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert!(names.contains(&"plan_open"));
    assert!(!names.contains(&"run_start"));
}
#[test]
fn protocol_parse_errors_invalid_params_unknown_tools_recover() {
    let f = Fixture::new();
    let mut output = Vec::new();
    let input = format!(
        "{{bad json\n{}\n{}\n{}\n{}\n{}\n",
        initialize(),
        initialized(),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"node_get","arguments":[]}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"not-a-tool"}}),
        json!({"jsonrpc":"2.0","id":5,"method":"ping"})
    );
    serve_io(f.server(), Cursor::new(input), &mut output).unwrap();
    let replies = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(replies.len(), 5);
    assert_eq!(replies[0]["error"]["code"], -32700);
    assert_eq!(replies[2]["error"]["code"], -32602);
    assert_eq!(replies[3]["error"]["code"], -32602);
    assert_eq!(replies[4]["result"], json!({}));
}
#[test]
fn tool_failures_are_mcp_results_and_stale_writes_preserve_disk() {
    let f = Fixture::new();
    f.write("plan.yaml", "version: 3\nname: Test\nflows: {}\n");
    let responses = rpc(
        &f,
        &[
            initialize(),
            initialized(),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"plan_open","arguments":{"path":"plan.yaml"}}}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"node_set","arguments":{"path":["name"],"value":"changed","expectedText":"stale"}}}),
        ],
    );
    assert_eq!(responses[1]["result"]["isError"], false);
    assert_eq!(responses[2]["result"]["isError"], true);
    assert!(
        fs::read_to_string(f.path.join("plan.yaml"))
            .unwrap()
            .contains("name: Test")
    );
}
#[test]
fn filesystem_tools_reject_traversal_and_absolute_outside_paths() {
    let f = Fixture::new();
    let outside = Fixture::new();
    outside.write("secret.js", "secret");
    let mut server = f.server();
    assert!(
        server
            .call("script_get", &json!({"path":"../secret.js"}))
            .is_err()
    );
    assert!(
        server
            .call(
                "script_get",
                &json!({"path":outside.path.join("secret.js")})
            )
            .is_err()
    );
    assert!(
        server
            .call(
                "script_set",
                &json!({"path":outside.path.join("new.js"),"text":"new","expectedText":""})
            )
            .is_err()
    );
}
#[cfg(unix)]
#[test]
fn filesystem_tools_reject_symlink_escape_for_reads_and_new_writes() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    let outside = Fixture::new();
    outside.write("secret.js", "secret");
    symlink(&outside.path, f.path.join("outside")).unwrap();
    let mut server = f.server();
    assert!(
        server
            .call("script_get", &json!({"path":"outside/secret.js"}))
            .is_err()
    );
    assert!(
        server
            .call(
                "script_set",
                &json!({"path":"outside/new.js","text":"new","expectedText":""})
            )
            .is_err()
    );
    assert!(!outside.path.join("new.js").exists());
}
#[test]
fn nested_include_escape_is_rejected_before_engine_check() {
    let f = Fixture::new();
    let outside = Fixture::new();
    outside.write("outside.yaml", "steps:\n  - think: 1s\n");
    f.write(
        "nested.yaml",
        &format!(
            "steps:\n  - include: {}\n",
            outside.path.join("outside.yaml").display()
        ),
    );
    f.write(
        "plan.yaml",
        "version: 3\nname: Test\nflows:\n  main:\n    steps:\n      - include: nested.yaml\n",
    );
    let mut server = f.server();
    let opened = server
        .call("plan_open", &json!({"path":"plan.yaml"}))
        .unwrap();
    assert!(
        opened["fileProblems"][0]
            .as_str()
            .unwrap()
            .contains("outside the plan folder"),
        "{opened}"
    );
    // Checking would read the include, so it is refused rather than reported.
    let error = server.call("plan_check", &json!({})).unwrap_err();
    assert!(error.contains("outside the plan folder"), "{error}");
}
#[test]
fn json_payload_file_keys_are_data_not_filesystem_references() {
    let f = Fixture::new();
    f.write("plan.yaml","version: 3\nname: Test\nflows:\n  main:\n    steps:\n      - request:\n          method: POST\n          url: https://example.invalid/\n          body:\n            json:\n              file: /outside/application-data.json\n              nested:\n                include: ../../application-data\n");
    let mut server = f.server();
    assert!(
        server
            .call("plan_open", &json!({"path":"plan.yaml"}))
            .is_ok()
    );
}
#[test]
fn request_body_files_are_confined_to_root() {
    let f = Fixture::new();
    let outside = Fixture::new();
    outside.write("secret.txt", "secret");
    f.write("plan.yaml",&format!("version: 3\nname: Test\nflows:\n  main:\n    steps:\n      - request:\n          method: POST\n          url: https://example.invalid/\n          body:\n            file: {}\n",outside.path.join("secret.txt").display()));
    let mut server = f.server();
    let opened = server
        .call("plan_open", &json!({"path":"plan.yaml"}))
        .unwrap();
    assert_eq!(opened["fileProblems"].as_array().unwrap().len(), 1);
    let error = server.call("validate", &json!({})).unwrap_err();
    assert!(error.contains("body file"), "{error}");
}
#[test]
fn outside_csv_is_reported_named_and_repairable() {
    // An imported plan whose CSV step still points at the original file outside the folder,
    // while the import placed a copy in `data/`.
    let f = Fixture::new();
    let outside = Fixture::new();
    outside.write("users.csv", "name\nalice\n");
    fs::create_dir_all(f.path.join("data")).unwrap();
    f.write("data/users.csv", "name\nalice\n");
    let external = outside.path.join("users.csv");
    f.write("plan.yaml",&format!("version: 3\nname: Test\nflows:\n  main:\n    steps:\n      - csv:\n          file: {}\n      - think: 1ms\n",external.display()));
    let mut server = f.server();
    let opened = server
        .call("plan_open", &json!({"path":"plan.yaml"}))
        .unwrap();
    let problem = opened["fileProblems"][0].as_str().unwrap();
    assert!(problem.contains(&external.to_string_lossy().to_string()), "{problem}");
    assert!(problem.contains("`data/users.csv`"), "{problem}");
    assert_eq!(server.call("plan_check", &json!({})).unwrap()["ok"], false);
    assert!(server.call("plan_outline", &json!({})).is_ok());
    let error = server.call("validate", &json!({})).unwrap_err();
    assert!(error.contains("csv file") && error.contains("data/users.csv"), "{error}");
    // Edits that leave the existing reference alone are allowed; adding another is not.
    let text = opened["text"].as_str().unwrap().to_owned();
    let renamed = server
        .call("node_set", &json!({"path":["name"],"value":"Renamed","expectedText":text}))
        .unwrap();
    let text = renamed["text"].as_str().unwrap().to_owned();
    let error = server
        .call("node_set", &json!({"path":["flows","main","steps","0","csv","file"],"value":outside.path.join("other.csv"),"expectedText":text}))
        .unwrap_err();
    assert!(error.contains("other.csv") && !error.contains("users.csv"), "{error}");
    // Pointing it at the copy repairs the plan.
    let fixed = server
        .call("node_set", &json!({"path":["flows","main","steps","0","csv","file"],"value":"data/users.csv","expectedText":text}))
        .unwrap();
    assert!(fixed["text"].as_str().unwrap().contains("data/users.csv"), "{fixed}");
    assert_eq!(server.call("plan_check", &json!({})).unwrap()["ok"], true);
}

#[cfg(unix)]
fn fake_engine(f: &Fixture, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = f.path.join("fake-engine");
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    path
}
const RUN_PLAN: &str = "version: 3\nname: Test\nflows:\n  main:\n    steps:\n      - think: 1ms\ntests:\n  smoke:\n    duration: 1m\n    flows:\n      - flow: main\n        loops: 1\n";
#[cfg(unix)]
#[test]
fn validation_watchdog_reaps_child_without_status_polling() {
    let f = Fixture::new();
    f.write("plan.yaml", RUN_PLAN);
    let exe = fake_engine(&f, "exec sleep 30");
    let mut server = Server::new(&f.path, exe, false, false).unwrap();
    server
        .call("plan_open", &json!({"path":"plan.yaml"}))
        .unwrap();
    let started = server
        .call("validate", &json!({"timeoutSeconds":1}))
        .unwrap();
    assert_eq!(started["started"], true, "{started}");
    std::thread::sleep(Duration::from_millis(1300));
    let run = server.run.as_ref().unwrap();
    assert!(
        run.child.lock().unwrap().try_wait().unwrap().is_some(),
        "watchdog must terminate even when client does not poll status"
    );
}
#[cfg(unix)]
#[test]
fn script_execution_opt_in_covers_included_fragments() {
    let f = Fixture::new();
    f.write(
        "fragment.yaml",
        "steps:\n  - script: {inline: \"log.info('hello');\"}\n",
    );
    f.write(
        "plan.yaml",
        &RUN_PLAN.replace("- think: 1ms", "- include: fragment.yaml"),
    );
    let exe = fake_engine(&f, "exit 0");
    let mut denied = Server::new(&f.path, exe.clone(), false, false).unwrap();
    denied
        .call("plan_open", &json!({"path":"plan.yaml"}))
        .unwrap();
    let error = denied.call("validate", &json!({})).unwrap_err();
    assert!(error.contains("--allow-scripts"), "{error}");
    let mut allowed = Server::new(&f.path, exe, false, true).unwrap();
    allowed
        .call("plan_open", &json!({"path":"plan.yaml"}))
        .unwrap();
    assert_eq!(
        allowed.call("validate", &json!({})).unwrap()["started"],
        true
    );
}
#[cfg(unix)]
#[test]
fn load_start_is_denied_by_default_and_stop_reaps_child() {
    let f = Fixture::new();
    f.write("plan.yaml", RUN_PLAN);
    let exe = fake_engine(&f, "exec sleep 30");
    let mut server = Server::new(&f.path, exe, false, false).unwrap();
    server
        .call("plan_open", &json!({"path":"plan.yaml"}))
        .unwrap();
    assert!(
        server
            .call("run_start", &json!({}))
            .unwrap_err()
            .contains("--allow-load")
    );
    assert_eq!(
        server.call("validate", &json!({})).unwrap()["started"],
        true
    );
    let stopped = server.call("run_stop", &json!({})).unwrap();
    assert_eq!(stopped["state"], "finished");
    assert!(
        server
            .run
            .as_ref()
            .unwrap()
            .child
            .lock()
            .unwrap()
            .try_wait()
            .unwrap()
            .is_some()
    );
}

#[test]
fn correlation_apply_changes_only_explicit_target_and_keeps_comments() {
    let f = Fixture::new();
    let text = "# correlation fixture\nversion: 3\nname: Test\nflows:\n  main:\n    steps:\n      - request:\n          name: Source\n          url: https://example.invalid/token # source comment\n      - request:\n          name: Target\n          url: https://example.invalid/use?token=recorded-value # target comment\n          headers:\n            X-Unrelated: recorded-value # keep literal\ntests:\n  smoke:\n    duration: 1m\n    flows:\n      - {flow: main, loops: 1}\n";
    f.write("plan.yaml", text);
    let mut server = f.server();
    server
        .call("plan_open", &json!({"path":"plan.yaml"}))
        .unwrap();
    let result=server.call("correlation_apply",&json!({"expectedText":text,"sourcePath":["flows","main","steps","0","request"],"variable":"token","value":"recorded-value","extractor":{"jsonpath":"$.token"},"targetPaths":[["flows","main","steps","1","request","url"]]})).unwrap();
    assert_eq!(result["status"], "saved");
    let next = fs::read_to_string(f.path.join("plan.yaml")).unwrap();
    let parsed = bt_plan::source::Source::parse(&next)
        .map_err(|e| e.message)
        .unwrap()
        .value;
    assert_eq!(
        parsed["flows"]["main"]["steps"][0]["request"]["extract"]["token"]["jsonpath"],
        "$.token"
    );
    assert_eq!(
        parsed["flows"]["main"]["steps"][1]["request"]["url"],
        "https://example.invalid/use?token=${token}"
    );
    assert_eq!(
        parsed["flows"]["main"]["steps"][1]["request"]["headers"]["X-Unrelated"],
        "recorded-value"
    );
    for comment in [
        "# correlation fixture",
        "# source comment",
        "# target comment",
        "# keep literal",
    ] {
        assert!(next.contains(comment), "lost {comment}");
    }
    // A missing token in any explicitly selected target aborts the entire edit.
    let failed=server.call("correlation_apply",&json!({"expectedText":next,"sourcePath":["flows","main","steps","0","request"],"variable":"other","value":"does-not-exist","extractor":{"jsonpath":"$.other"},"targetPaths":[["flows","main","steps","1","request","url"]]}));
    assert!(failed.is_err());
    assert_eq!(fs::read_to_string(f.path.join("plan.yaml")).unwrap(), next);
}
fn minimal_har() -> String {
    json!({"log":{"entries":[{"startedDateTime":"2026-01-01T00:00:00Z","time":2,"request":{"method":"GET","url":"https://example.invalid/hello","headers":[]},"response":{"status":200,"headers":[]},"timings":{"send":0,"wait":1,"receive":1}}]}}).to_string()
}
#[test]
fn har_import_takes_the_delay_and_think_time_variables_of_the_cli() {
    let f = Fixture::new();
    let entry = |at: &str, path: &str| json!({"startedDateTime":at,"time":2,"request":{"method":"GET","url":format!("https://example.invalid/{path}"),"headers":[]},"response":{"status":200,"headers":[]},"timings":{"send":0,"wait":1,"receive":1}});
    f.write("two.har", &json!({"log":{"entries":[entry("2026-01-01T00:00:00Z","one"),entry("2026-01-01T00:00:10Z","two")]}}).to_string());
    let mut server = f.server();
    let mut import = |args: Value| {
        let mut call = json!({"path":"two.har"});
        call.as_object_mut().unwrap().extend(args.as_object().unwrap().clone());
        server.call("import_har", &call)
    };
    let random = import(json!({"delay":"random","minMs":1000,"maxMs":3000,"thinkVariables":true})).unwrap();
    let yaml = random["yaml"].as_str().unwrap();
    assert!(yaml.contains("${thinkMin}") && yaml.contains("thinkMax: 3s"), "{yaml}");
    let fixed = import(json!({"delay":"fixed","fixedMs":1500,"thinkVar":"wait"})).unwrap();
    assert!(fixed["yaml"].as_str().unwrap().contains("wait: 1500ms"), "{fixed}");
    assert_eq!(fixed["report"]["variables"], json!([["wait", "1500ms"]]));
    // The same refusals as the CLI.
    let error = import(json!({"delay":"random","thinkVar":"wait"})).unwrap_err();
    assert!(error.contains("`thinkVar` does not apply to the random delay"), "{error}");
    let error = import(json!({"delay":"fixed","thinkMinVar":"a","thinkMaxVar":"a"})).unwrap_err();
    assert!(error.contains("`thinkMinVar` and `thinkMaxVar` do not apply to the fixed delay"), "{error}");
    assert!(import(json!({"thinkVariables":true})).unwrap_err().contains("only apply"));
    assert!(import(json!({"delay":"random","thinkMinVar":"2bad"})).unwrap_err().contains("`2bad`"));
    assert!(import(json!({"delay":"random","minMs":9000,"maxMs":1000,"thinkVariables":true})).unwrap_err().contains("longer than the maximum"));
    assert!(import(json!({"delay":"sometimes"})).unwrap_err().contains("`sometimes`"));
    // Without the options: the default delay, as before.
    assert!(!import(json!({})).unwrap()["yaml"].as_str().unwrap().contains("thinkMin"));
}
#[test]
fn har_preview_is_read_only_and_export_stays_in_root() {
    let f = Fixture::new();
    let outside = Fixture::new();
    f.write("recording.har", &minimal_har());
    let mut server = f.server();
    let preview = server
        .call("import_har", &json!({"path":"recording.har"}))
        .unwrap();
    assert_eq!(preview["report"]["requests"], 1);
    assert!(preview["yaml"].as_str().unwrap().contains("hello"));
    assert_eq!(fs::read_dir(&f.path).unwrap().count(), 1);
    assert!(
        server
            .call(
                "import_har",
                &json!({"path":"recording.har","out":outside.path.join("export")})
            )
            .is_err()
    );
    assert!(!outside.path.join("export").exists());
    let exported = server
        .call(
            "import_har",
            &json!({"path":"recording.har","out":"export"}),
        )
        .unwrap();
    assert_eq!(
        fs::read_to_string(f.path.join("export/plan.yaml")).unwrap(),
        preview["yaml"].as_str().unwrap()
    );
    assert!(
        exported["path"]
            .as_str()
            .unwrap()
            .ends_with("export/plan.yaml")
    );
    assert!(f.path.join("export/import-report.json").is_file());
    assert!(
        server
            .call(
                "import_har",
                &json!({"path":"recording.har","out":"export"})
            )
            .is_err()
    );
}
#[test]
fn curl_import_previews_writes_and_never_reads_named_files() {
    let f = Fixture::new();
    f.write("secret.txt", "TOP_SECRET_FILE_CONTENT");
    let mut server = f.server();
    let preview = server
        .call("import_curl", &json!({"command":"curl -X POST https://example.invalid/api -H 'X-Key: 1' -d @secret.txt"}))
        .unwrap();
    let yaml = preview["yaml"].as_str().unwrap();
    assert!(yaml.contains("method: POST") && yaml.contains("x-key"), "{yaml}");
    assert!(!yaml.contains("TOP_SECRET"), "{yaml}");
    assert!(preview["report"]["notes"].to_string().contains("not read here"));
    server
        .call("import_curl", &json!({"command":"curl https://example.invalid/","out":"from-curl"}))
        .unwrap();
    assert!(f.path.join("from-curl/plan.yaml").is_file());
    assert!(server.call("import_curl", &json!({"command":"wget https://example.invalid/"})).is_err());
    assert!(super::tools_list(false).iter().any(|t| t["name"] == "import_curl"), "import_curl is advertised");
}
#[cfg(unix)]
#[test]
fn correlation_suggest_lists_rule_matches_with_their_extractor() {
    let f = Fixture::new();
    f.write("plan.yaml", RUN_PLAN);
    let first = json!({"type":"sample","kind":"request","name":"token","ok":true,"sourcePath":["flows","main","steps","0"],"url":"https://example.invalid/oauth/token","responseBody":"{\"access_token\":\"tok-abcdef123\"}"});
    let second = json!({"type":"sample","kind":"request","name":"orders","ok":true,"sourcePath":["flows","main","steps","1"],"url":"https://example.invalid/orders","requestHeaders":"GET /orders HTTP/1.1\nauthorization: Bearer tok-abcdef123\n"});
    let exe = fake_engine(&f, &format!("printf '%s\\n' '{first}' '{second}'"));
    let mut server = Server::new(&f.path, exe, false, false).unwrap();
    server.call("plan_open", &json!({"path":"plan.yaml"})).unwrap();
    assert_eq!(server.call("validate", &json!({})).unwrap()["started"], true);
    let deadline = Instant::now() + Duration::from_secs(3);
    while server.call("run_status", &json!({})).unwrap()["state"] != "finished" {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    let suggested = server.call("correlation_suggest", &json!({})).unwrap();
    let rule = &suggested["rules"][0];
    assert_eq!(rule["rule"], "oauth-access-token", "{suggested}");
    assert_eq!(rule["extractor"], json!({"jsonpath":"$.access_token"}));
    assert_eq!(rule["laterRequests"][0]["name"], "orders");
}
#[test]
fn jmx_preview_does_not_read_external_assets_or_inflate_zip() {
    let f = Fixture::new();
    let outside = Fixture::new();
    outside.write("secret.csv", "TOP_SECRET_ASSET_CONTENT\n");
    let jmx = format!(
        r#"<?xml version="1.0"?><jmeterTestPlan version="1.2" properties="5.0" jmeter="5.6.3"><hashTree><TestPlan testname="Test" enabled="true"/><hashTree><ThreadGroup testname="Users" enabled="true"><stringProp name="ThreadGroup.num_threads">1</stringProp></ThreadGroup><hashTree><CSVDataSet testname="External data" enabled="true"><stringProp name="filename">{}</stringProp><stringProp name="variableNames">value</stringProp></CSVDataSet><hashTree/><HTTPSamplerProxy testname="Request" enabled="true"><stringProp name="HTTPSampler.domain">example.invalid</stringProp><stringProp name="HTTPSampler.protocol">https</stringProp><stringProp name="HTTPSampler.path">/</stringProp><stringProp name="HTTPSampler.method">GET</stringProp></HTTPSamplerProxy><hashTree/></hashTree></hashTree></hashTree></jmeterTestPlan>"#,
        outside.path.join("secret.csv").display()
    );
    f.write("recording.jmx", &jmx);
    let mut server = f.server();
    let error = server
        .call("import_jmx", &json!({"path":"recording.jmx"}))
        .unwrap_err();
    assert!(error.contains("Absolute JMX file references"));
    f.write(
        "recording.jmx",
        &jmx.replace(
            &outside
                .path
                .join("secret.csv")
                .to_string_lossy()
                .to_string(),
            "missing.csv",
        ),
    );
    let preview = server
        .call("import_jmx", &json!({"path":"recording.jmx"}))
        .unwrap();
    assert!(!preview.to_string().contains("TOP_SECRET_ASSET_CONTENT"));
    assert!(preview["files"].as_array().unwrap().is_empty());
    assert_eq!(fs::read_dir(&f.path).unwrap().count(), 1);
    fs::write(f.path.join("archive.jmx"), [b'P', b'K', 3, 4, 0xff]).unwrap();
    assert!(
        server
            .call("import_jmx", &json!({"path":"archive.jmx"}))
            .is_err()
    );
}
#[cfg(unix)]
#[test]
fn validate_from_runs_selected_suffix_and_removes_temporary_on_drop() {
    let f = Fixture::new();
    let text = "version: 3\nname: Test\nflows:\n  main:\n    steps:\n      - think: 1ms\n      - think: 2ms\n      - think: 3ms\n  other:\n    steps:\n      - think: 4ms\ntests:\n  all:\n    duration: 1m\n    flows:\n      - {flow: main, stages: [{users: 10}], loops: 8}\n      - {flow: other, stages: [{users: 20}], loops: 5}\n";
    f.write("plan.yaml", text);
    let exe = fake_engine(
        &f,
        r#"printf '%s\n' '{"type":"sample","sourcePath":["flows","main","steps","0","request"],"responseBody":"selected"}'
exec sleep 30"#,
    );
    let mut server = Server::new(&f.path, exe, false, false).unwrap();
    server
        .call("plan_open", &json!({"path":"plan.yaml"}))
        .unwrap();
    let started = server
        .call(
            "validate_from",
            &json!({"path":["flows","main","steps","1"]}),
        )
        .unwrap();
    assert_eq!(started["started"], true, "{started}");
    let temporary = server.run.as_ref().unwrap().temporary.clone().unwrap();
    assert!(temporary.starts_with(f.path.canonicalize().unwrap()));
    let value = bt_plan::source::Source::parse(&fs::read_to_string(&temporary).unwrap())
        .map_err(|e| e.message)
        .unwrap()
        .value;
    assert_eq!(
        value["flows"]["main"]["steps"],
        json!([{"think":"2ms"},{"think":"3ms"}])
    );
    assert_eq!(
        value["tests"],
        json!({"agent":{"duration":"1h","flows":[{"flow":"main","loops":1}]}})
    );
    assert_eq!(fs::read_to_string(f.path.join("plan.yaml")).unwrap(), text);
    let deadline = Instant::now() + Duration::from_secs(2);
    let status = loop {
        let status = server.call("run_events", &json!({})).unwrap();
        if status["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["type"] == "sample")
        {
            break status;
        }
        assert!(
            Instant::now() < deadline,
            "sample event not received: {status}"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    let sample = status["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["type"] == "sample")
        .unwrap();
    assert_eq!(
        sample["sourcePath"],
        json!(["flows", "main", "steps", "1", "request"])
    );
    let matches = server
        .call("response_search", &json!({"query":"selected"}))
        .unwrap();
    assert_eq!(matches["matches"][0]["sourcePath"][3], "1");
    assert_eq!(matches["matches"][0]["hits"][0]["field"], "responseBody");
    drop(server);
    assert!(!temporary.exists());
}
#[test]
fn boolean_jsonrpc_request_id_is_rejected() {
    let f = Fixture::new();
    let responses = rpc(&f, &[json!({"jsonrpc":"2.0","id":true,"method":"ping"})]);
    assert_eq!(responses.len(), 1);
    assert_eq!(responses[0]["error"]["code"], -32600);
}

#[cfg(unix)]
#[test]
fn unsaved_studio_validation_uses_live_snapshot_and_preserves_disk() {
    let f = Fixture::new();
    f.write("plan.yaml", RUN_PLAN);
    f.write("fragment.yaml", "steps:\n  - think: 2ms\n");
    let live = RUN_PLAN.replace("- think: 1ms", "- include: fragment.yaml");
    let exe = fake_engine(&f, "exec sleep 30");
    let mut server = Server::new(&f.path, exe, false, false).unwrap();
    server
        .call("plan_open", &json!({"path":"plan.yaml"}))
        .unwrap();
    let path = server.plan.clone().unwrap();
    let started = server
        .start_plan(&json!({}), false, path.clone(), live.clone(), true)
        .unwrap();
    assert_eq!(started["started"], true, "{started}");
    let temporary = server.run.as_ref().unwrap().temporary.clone().unwrap();
    assert_eq!(temporary.parent(), path.parent());
    assert_eq!(fs::read_to_string(&temporary).unwrap(), live);
    assert_eq!(fs::read_to_string(&path).unwrap(), RUN_PLAN);
    drop(server);
    assert!(!temporary.exists());
}

#[cfg(unix)]
#[test]
fn studio_mcp_edits_acknowledge_live_buffer_and_relay_validation_output() {
    use std::net::TcpListener;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::AtomicBool;
    let f = Fixture::new();
    f.write("plan.yaml", RUN_PLAN);
    let path = f.path.join("plan.yaml").canonicalize().unwrap();
    let live = Arc::new(Mutex::new(RUN_PLAN.to_owned()));
    let forwarded = Arc::new(Mutex::new(Vec::<Value>::new()));
    let done = Arc::new(AtomicBool::new(false));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    fs::create_dir(f.path.join(".bt")).unwrap();
    let discovery = f.path.join(".bt/studio.json");
    fs::write(
        &discovery,
        json!({"port":listener.local_addr().unwrap().port(),"token":"test"}).to_string(),
    )
    .unwrap();
    fs::set_permissions(&discovery, fs::Permissions::from_mode(0o600)).unwrap();
    let worker = {
        let live = live.clone();
        let forwarded = forwarded.clone();
        let done = done.clone();
        std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !done.load(Ordering::Relaxed) && Instant::now() < deadline {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(1)))
                    .unwrap();
                let mut line = String::new();
                BufReader::new(stream.try_clone().unwrap())
                    .read_line(&mut line)
                    .unwrap();
                let request: Value = serde_json::from_str(&line).unwrap();
                assert_eq!(request["token"], "test");
                let result = match request["method"].as_str().unwrap() {
                    "snapshot" => json!({"path":path,"text":*live.lock().unwrap()}),
                    "propose_edit" => {
                        let mut text = live.lock().unwrap();
                        assert_eq!(request["params"]["expected"], *text);
                        *text = request["params"]["text"].as_str().unwrap().into();
                        json!({"status":"applied","text":*text,"saved":false})
                    }
                    "validation" => {
                        forwarded.lock().unwrap().push(request["params"].clone());
                        json!({"status":"validation"})
                    }
                    other => panic!("Unexpected bridge request: {other}"),
                };
                writeln!(stream, "{}", json!({"result":result})).unwrap();
            }
        })
    };
    let exe = fake_engine(
        &f,
        r#"printf '%s\n' '{"type":"sample","name":"live validation","ok":true}'"#,
    );
    let mut server = Server::new(&f.path, exe, false, false).unwrap();
    let opened = server
        .call("plan_open", &json!({"path":"plan.yaml"}))
        .unwrap();
    assert_eq!(opened["studio"], true);
    let edit = server
        .call(
            "plan_patch",
            &json!({"find":"name: Test","replace":"name: Updated live","expectedText":RUN_PLAN}),
        )
        .unwrap();
    assert_eq!(edit["status"], "applied");
    assert_eq!(edit["saved"], false);
    assert!(live.lock().unwrap().contains("Updated live"));
    assert_eq!(
        server.call("validate", &json!({})).unwrap()["started"],
        true
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let status = server.call("run_status", &json!({})).unwrap();
        if status["state"] == "finished" {
            let events = server.call("run_events", &json!({})).unwrap();
            assert_eq!(events["events"][0]["name"], "live validation");
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        forwarded
            .lock()
            .unwrap()
            .iter()
            .any(|v| v["result"]["events"][0]["name"] == "live validation")
    );
    // Reading results through response_search alone also relays the finished run to Studio.
    forwarded.lock().unwrap().clear();
    let found = server
        .call("response_search", &json!({"query":"live validation"}))
        .unwrap();
    assert_eq!(found["matches"].as_array().unwrap().len(), 1);
    assert!(
        forwarded
            .lock()
            .unwrap()
            .iter()
            .any(|v| v["result"]["state"] == "finished")
    );
    assert_eq!(
        fs::read_to_string(f.path.join("plan.yaml")).unwrap(),
        RUN_PLAN
    );
    drop(server);
    done.store(true, Ordering::Relaxed);
    worker.join().unwrap();
}
#[test]
fn init_agent_adds_allow_scripts_only_when_asked() {
    let plain = Fixture::new();
    let v = init_agent(&plain.path, Path::new("/bin/bt"), false).unwrap();
    let args = v["mcp"]["mcpServers"]["breaktest"]["args"].as_array().unwrap().clone();
    assert!(!args.contains(&json!("--allow-scripts")));
    let scripts = Fixture::new();
    let v = init_agent(&scripts.path, Path::new("/bin/bt"), true).unwrap();
    assert_eq!(v["mcp"]["mcpServers"]["breaktest"]["args"].as_array().unwrap().last(), Some(&json!("--allow-scripts")));
    let written: Value = serde_json::from_str(&fs::read_to_string(scripts.path.join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(written["mcpServers"]["breaktest"]["args"][3], "--allow-scripts");
    assert!(init_agent(&scripts.path, Path::new("/bin/bt"), true).is_err());
}
#[test]
fn stale_validation_temporaries_of_dead_servers_are_removed() {
    let f = Fixture::new();
    // pid 0x7fff_fff0 cannot be a live process; this server's own files stay.
    let dead = format!(".bt-validate-{}-1.yaml", 0x7fff_fff0u32);
    let own = format!(".bt-validate-{}-2.yaml", std::process::id());
    for name in [&dead, &own, &".bt-validate-notapid.yaml".to_string(), &"plan.yaml".to_string()] {
        f.write(name, "x");
    }
    drop(f.server());
    assert!(!f.path.join(&dead).exists());
    assert!(f.path.join(&own).exists());
    assert!(f.path.join(".bt-validate-notapid.yaml").exists());
    assert!(f.path.join("plan.yaml").exists());
}

const MANIFEST: &str = "version: 3\nname: Project\ninclude: [flows/, shared/transactions/]\ntests:\n  smoke:\n    duration: 1m\n    flows:\n      - {flow: main, loops: 1}\n";
const MAIN_FLOW: &str = "# the main flow\nname: Main\nsteps:\n  - call: home\n  - think: 1ms\n";
const HOME: &str = "steps:\n  - think: 2ms\n";
fn project(f: &Fixture) {
    fs::create_dir_all(f.path.join("flows")).unwrap();
    fs::create_dir_all(f.path.join("shared/transactions")).unwrap();
    f.write("breaktest.yaml", MANIFEST);
    f.write("flows/main.yaml", MAIN_FLOW);
    f.write("shared/transactions/home.yaml", HOME);
}

#[test]
fn project_tools_open_edit_create_and_delete_files() {
    let f = Fixture::new();
    project(&f);
    let mut server = f.server();
    // The folder opens at its manifest and lists the project's files.
    let opened = server.call("plan_open", &json!({"path":"."})).unwrap();
    assert!(opened["path"].as_str().unwrap().ends_with("breaktest.yaml"));
    assert_eq!(opened["text"], MANIFEST);
    let files: Vec<&str> = opened["files"].as_array().unwrap().iter().map(|f| f["file"].as_str().unwrap()).collect();
    assert_eq!(files, ["breaktest.yaml", "flows/main.yaml", "shared/transactions/home.yaml"]);
    assert_eq!(server.call("plan_check", &json!({})).unwrap()["ok"], true);

    // A flow file is edited by its own paths; comments stay.
    let flow = server.call("plan_open", &json!({"path":".","file":"flows/main.yaml"})).unwrap();
    assert_eq!(flow["text"], MAIN_FLOW);
    assert_eq!(server.call("node_get", &json!({"file":"flows/main.yaml","path":["steps","1","think"]})).unwrap(), json!("1ms"));
    let saved = server.call("node_set", &json!({"file":"flows/main.yaml","path":["steps","1","think"],"value":"5ms","expectedText":MAIN_FLOW})).unwrap();
    assert_eq!(saved["status"], "saved");
    let on_disk = fs::read_to_string(f.path.join("flows/main.yaml")).unwrap();
    assert!(on_disk.starts_with("# the main flow") && on_disk.contains("5ms"), "{on_disk}");

    // The outline names each node's file; diagnostics point into the file.
    let outline = server.call("plan_outline", &json!({})).unwrap();
    assert!(outline["nodes"].as_array().unwrap().iter().any(|n| n["file"] == "flows/main.yaml" && n["kind"] == "flow"));
    server.call("plan_patch", &json!({"file":"shared/transactions/home.yaml","find":"think: 2ms","replace":"think: nonsense","expectedText":HOME})).unwrap();
    let checked = server.call("plan_check", &json!({})).unwrap();
    assert_eq!(checked["ok"], false);
    assert!(checked["diagnostics"].as_array().unwrap().iter().any(|d| d["file"].as_str().unwrap().ends_with("shared/transactions/home.yaml")), "{checked}");

    // Search covers every file and says which.
    let found = server.call("plan_search", &json!({"query":"think"})).unwrap();
    let in_files: Vec<&str> = found["matches"].as_array().unwrap().iter().map(|m| m["file"].as_str().unwrap()).collect();
    assert_eq!(in_files, ["flows/main.yaml", "shared/transactions/home.yaml"]);

    // New flows are files; a second one with the same id is refused, and so are bad names.
    let created = server.call("file_create", &json!({"file":"flows/checkout.yaml","text":"name: Checkout\nsteps:\n  - think: 1ms\n"})).unwrap();
    assert_eq!(created["status"], "created");
    assert!(server.call("file_create", &json!({"file":"flows/checkout.yaml","text":"steps: []\n"})).unwrap_err().contains("already exists"));
    assert!(server.call("file_create", &json!({"file":"data/x.yaml","text":"steps: []\n"})).is_err());
    // Shared transactions and header sets have their own folders; `shared/` itself holds none.
    assert!(server.call("file_create", &json!({"file":"shared/login.yaml","text":"steps: []\n"})).unwrap_err().contains("shared/transactions/<id>.yaml"));
    assert_eq!(server.call("file_create", &json!({"file":"shared/transactions/login.yaml","text":"steps:\n  - think: 1ms\n"})).unwrap()["status"], "created");
    // The manifest does not include `shared/headers/` yet: creating a file there adds it.
    let created = server.call("file_create", &json!({"file":"shared/headers/api.yaml","text":"Accept: application/json\n"})).unwrap();
    assert_eq!(created["status"], "created");
    assert!(created["included"].as_str().unwrap().contains("shared/headers/"), "{created}");
    assert!(fs::read_to_string(f.path.join("breaktest.yaml")).unwrap().contains("include: [flows/, shared/transactions/, shared/headers/]"));
    let listed = server.call("plan_open", &json!({"path":"."})).unwrap();
    let kinds: Vec<(&str, &str)> = listed["files"].as_array().unwrap().iter().map(|f| (f["file"].as_str().unwrap(), f["kind"].as_str().unwrap())).collect();
    assert!(kinds.contains(&("shared/transactions/login.yaml", "shared")) && kinds.contains(&("shared/headers/api.yaml", "headers")), "{kinds:?}");
    let api = fs::read_to_string(f.path.join("shared/headers/api.yaml")).unwrap();
    assert_eq!(server.call("file_delete", &json!({"file":"shared/headers/api.yaml","expectedText":api})).unwrap()["status"], "deleted");
    assert!(server.call("file_create", &json!({"file":"flows/../x.yaml","text":"steps: []\n"})).is_err());
    // A reference outside the folder is refused before anything is written.
    let outside = server.call("file_create", &json!({"file":"flows/leak.yaml","text":"steps:\n  - csv: {file: /etc/passwd}\n"})).unwrap_err();
    assert!(outside.contains("outside the plan folder"), "{outside}");
    assert!(!f.path.join("flows/leak.yaml").exists());

    // Deleting needs the current text; what still names the flow shows up in diagnostics.
    let text = fs::read_to_string(f.path.join("flows/main.yaml")).unwrap();
    assert!(server.call("file_delete", &json!({"file":"flows/main.yaml","expectedText":"stale"})).is_err());
    let deleted = server.call("file_delete", &json!({"file":"flows/main.yaml","expectedText":text})).unwrap();
    assert!(!f.path.join("flows/main.yaml").exists());
    assert!(deleted["diagnostics"].as_array().unwrap().iter().any(|d| d["code"] == "unknown-flow"), "{deleted}");
    assert!(server.call("file_delete", &json!({"file":"breaktest.yaml","expectedText":MANIFEST})).is_err());
}

#[test]
fn single_file_plans_have_no_project_files() {
    let f = Fixture::new();
    f.write("plan.yaml", RUN_PLAN);
    let mut server = f.server();
    let opened = server.call("plan_open", &json!({"path":"plan.yaml"})).unwrap();
    assert!(opened.get("files").is_none());
    assert!(server.call("node_get", &json!({"file":"flows/main.yaml","path":["steps"]})).unwrap_err().contains("single file"));
    assert!(server.call("file_create", &json!({"file":"flows/a.yaml","text":"steps: []\n"})).is_err());
}

#[cfg(unix)]
#[test]
fn project_with_studio_edits_live_file_saves_others_and_validates_the_whole() {
    use std::net::TcpListener;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::AtomicBool;
    let f = Fixture::new();
    project(&f);
    let manifest = f.path.join("breaktest.yaml").canonicalize().unwrap();
    let flow = f.path.join("flows/main.yaml").canonicalize().unwrap();
    let home = f.path.join("shared/transactions/home.yaml").canonicalize().unwrap();
    // Studio shows flows/main.yaml with an unsaved change, and has unsaved text for home.
    let live_text = MAIN_FLOW.replace("think: 1ms", "think: 7ms");
    let live = Arc::new(Mutex::new(live_text.clone()));
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let done = Arc::new(AtomicBool::new(false));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    fs::create_dir(f.path.join(".bt")).unwrap();
    let discovery = f.path.join(".bt/studio.json");
    fs::write(&discovery, json!({"port":listener.local_addr().unwrap().port(),"token":"test"}).to_string()).unwrap();
    fs::set_permissions(&discovery, fs::Permissions::from_mode(0o600)).unwrap();
    let worker = {
        let (live, requests, done) = (live.clone(), requests.clone(), done.clone());
        let (manifest, flow, home) = (manifest.clone(), flow.clone(), home.clone());
        std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !done.load(Ordering::Relaxed) && Instant::now() < deadline {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                };
                stream.set_nonblocking(false).unwrap();
                let mut line = String::new();
                BufReader::new(stream.try_clone().unwrap()).read_line(&mut line).unwrap();
                let request: Value = serde_json::from_str(&line).unwrap();
                requests.lock().unwrap().push(request.clone());
                let result = match request["method"].as_str().unwrap() {
                    "snapshot" => json!({"path":manifest,"file":flow,"text":*live.lock().unwrap(),"dirtyFiles":{home.to_string_lossy():"steps:\n  - think: 9ms\n"}}),
                    "propose_edit" => {
                        assert_eq!(request["params"]["file"], json!(flow));
                        *live.lock().unwrap() = request["params"]["text"].as_str().unwrap().into();
                        json!({"status":"applied","saved":false})
                    }
                    "files_changed" | "validation" => json!({"status":"ok"}),
                    other => panic!("Unexpected bridge request: {other}"),
                };
                writeln!(stream, "{}", json!({"result":result})).unwrap();
            }
        })
    };
    let ran = f.path.join("ran.yaml");
    let exe = fake_engine(&f, &format!(r#"cp "$2" '{}'; printf '%s\n' '{{"type":"sample","name":"Think","ok":true,"sourcePath":["flows","main","steps","1","think"]}}'"#, ran.display()));
    let mut server = Server::new(&f.path, exe, false, false).unwrap();
    let opened = server.call("plan_open", &json!({"path":".","file":"flows/main.yaml"})).unwrap();
    assert_eq!(opened["studio"], true);
    assert_eq!(opened["text"], live_text);

    // The editor's file is edited live in Studio.
    let edit = server.call("plan_patch", &json!({"file":"flows/main.yaml","find":"name: Main","replace":"name: Live","expectedText":live_text})).unwrap();
    assert_eq!(edit["status"], "applied");
    assert_eq!(fs::read_to_string(&flow).unwrap(), MAIN_FLOW);
    // A file with unsaved text in Studio that is not in its editor is not written.
    let unsaved = server.call("plan_patch", &json!({"file":"shared/transactions/home.yaml","find":"9ms","replace":"3ms","expectedText":"steps:\n  - think: 9ms\n"})).unwrap_err();
    assert!(unsaved.contains("unsaved changes in Studio"), "{unsaved}");
    // Any other file is saved, and Studio is told.
    let saved = server.call("plan_patch", &json!({"find":"name: Project","replace":"name: Renamed","expectedText":MANIFEST})).unwrap();
    assert_eq!(saved["status"], "saved");
    assert!(fs::read_to_string(&manifest).unwrap().contains("name: Renamed"));
    assert!(requests.lock().unwrap().iter().any(|r| r["method"] == "files_changed" && r["params"]["files"][0] == json!(manifest)));

    // Validation runs the project as Studio shows it, in the project folder.
    assert_eq!(server.call("validate", &json!({})).unwrap()["started"], true);
    let deadline = Instant::now() + Duration::from_secs(3);
    let status = loop {
        let status = server.call("run_status", &json!({})).unwrap();
        if status["state"] == "finished" { break status; }
        assert!(Instant::now() < deadline, "{status}");
        std::thread::sleep(Duration::from_millis(10));
    };
    let plan = fs::read_to_string(&ran).unwrap();
    assert!(plan.contains("name: Live") && plan.contains("think: 7ms") && plan.contains("think: 9ms") && plan.contains("name: Renamed"), "{plan}");
    assert_eq!(status["state"], "finished");
    let events = server.call("run_events", &json!({})).unwrap();
    assert_eq!(events["events"][0]["sourceFile"], "flows/main.yaml");
    assert_eq!(events["events"][0]["sourceFilePath"], json!(["steps", "1", "think"]));
    drop(server);
    done.store(true, Ordering::Relaxed);
    worker.join().unwrap();
}

#[cfg(unix)]
#[test]
fn packed_plan_opens_checks_and_validates_read_only() {
    let f = Fixture::new();
    f.write("fragment.yaml", "steps:\n  - think: 1ms\n");
    f.write("plan.yaml", &RUN_PLAN.replace("- think: 1ms", "- include: fragment.yaml"));
    bt_plan::pack::pack(&f.path.join("plan.yaml"), &bt_plan::pack::Options { output: Some(f.path.join("shop.btz")), ..Default::default() }).unwrap();
    fs::remove_file(f.path.join("fragment.yaml")).unwrap();
    // Written whole, then renamed into place: the test reads it as soon as it exists.
    let exe = fake_engine(&f, "echo \"$2\" > args.tmp && mv args.tmp args.txt");
    let mut server = Server::new(&f.path, exe, false, false).unwrap();
    let opened = server.call("plan_open", &json!({"path":"shop.btz"})).unwrap();
    assert!(opened["text"].as_str().unwrap().contains("include: fragment.yaml"), "{opened}");
    assert_eq!(opened["fileProblems"], json!([]));
    let checked = server.call("plan_check", &json!({})).unwrap();
    assert_eq!(checked["ok"], true, "{checked}");
    let text = opened["text"].as_str().unwrap();
    let error = server.call("node_set", &json!({"path":["name"],"value":"x","expectedText":text})).unwrap_err();
    assert!(error.contains("read-only"), "{error}");
    assert_eq!(server.call("validate", &json!({})).unwrap()["started"], true);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !f.path.join("args.txt").exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let argument = fs::read_to_string(f.path.join("args.txt")).unwrap();
    assert!(argument.trim().ends_with("shop.btz/plan.yaml"), "{argument}");
}

#[cfg(unix)]
fn finished(server: &mut Server) -> Value {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let status = server.call("run_status", &json!({})).unwrap();
        if status["state"] == "finished" {
            return status;
        }
        assert!(Instant::now() < deadline, "{status}");
        std::thread::sleep(Duration::from_millis(10));
    }
}
/// A long run with large bodies: the failure and summary at the end still reach the agent, in a
/// short answer, and the failing response can be read in windows.
#[cfg(unix)]
#[test]
fn run_status_keeps_the_failure_at_the_end_of_a_long_run_and_stays_short() {
    let f = Fixture::new();
    f.write("plan.yaml", RUN_PLAN);
    let body = "x".repeat(20_000);
    let mut lines = String::new();
    for i in 0..3000 {
        lines.push_str(&format!("{}\n", json!({"type":"requestStart","name":format!("/page/{i}")})));
        lines.push_str(&format!("{}\n", json!({"type":"sample","kind":"request","name":format!("/page/{i}"),"ok":true,"status":200,"url":format!("https://example.invalid/page/{i}"),"requestHeaders":"GET /page HTTP/1.1\nhost: example.invalid\n","responseBody":body,"sourcePath":["flows","main","steps","0"]})));
    }
    let failure = json!({"type":"sample","kind":"request","name":"/callback","ok":false,"status":400,"error":"assertion failed: status 400 not in [200]","url":"https://example.invalid/callback?code=OLD","requestHeaders":"GET /callback?code=OLD HTTP/1.1\nhost: example.invalid\n","responseHeaders":"HTTP/1.1 400 Bad Request\ncontent-type: text/plain\n","responseBody":format!("invalid_grant: code expired {}", "y".repeat(50_000)),"sourcePath":["flows","main","steps","0"]});
    lines.push_str(&format!("{failure}\n"));
    lines.push_str(&format!("{}\n", json!({"type":"summary","requests":3001,"errors":1,"seconds":1.0,"rows":[{"kind":"request","name":"/callback","count":1,"errors":1,"reasons":{"400":1}}]})));
    f.write("events.jsonl", &lines);
    let exe = fake_engine(&f, &format!("cat '{}'\necho 'engine: done' >&2\nexit 1", f.path.join("events.jsonl").display()));
    let mut server = Server::new(&f.path, exe, false, false).unwrap();
    server.call("plan_open", &json!({"path":"plan.yaml"})).unwrap();
    server.call("validate", &json!({})).unwrap();
    let status = finished(&mut server);
    assert!(status.to_string().len() < 20_000, "digest too long: {}", status.to_string().len());
    assert_eq!(status["counts"]["requests"], 3001);
    assert_eq!(status["counts"]["requestsFailed"], 1);
    let first = &status["firstFailure"];
    assert_eq!(first["name"], "/callback");
    assert_eq!(first["method"], "GET");
    assert!(first["error"].as_str().unwrap().contains("status 400"));
    assert!(first["responseBodyStart"]["text"].as_str().unwrap().starts_with("invalid_grant"));
    assert_eq!(status["summary"]["errors"], 1);
    assert!(status["log"].to_string().contains("engine: done"), "{status}");
    let index = first["index"].as_u64().unwrap();
    let event = server.call("run_event", &json!({"index":index,"maxBodyBytes":1000})).unwrap();
    assert_eq!(event["responseBody"]["more"], true);
    assert_eq!(event["responseBody"]["text"].as_str().unwrap().len(), 1000);
    let next = server.call("run_event", &json!({"index":index,"parts":["response"],"bodyOffset":event["responseBody"]["nextOffset"]})).unwrap();
    assert_eq!(next["responseBody"]["offset"], 1000);
    let failures = server.call("run_events", &json!({"failedOnly":true})).unwrap();
    assert_eq!(failures["events"].as_array().unwrap().len(), 1);
    let page = server.call("run_events", &json!({"limit":5})).unwrap();
    assert_eq!(page["events"].as_array().unwrap().len(), 5);
    assert!(page.to_string().len() < 5_000);
    let found = server.call("response_search", &json!({"query":"code=OLD"})).unwrap();
    assert_eq!(found["matches"][0]["name"], "/callback");
    assert!(found.to_string().len() < 10_000);
}
/// A run that ends during a request names that request.
#[cfg(unix)]
#[test]
fn run_status_names_the_request_the_run_ended_in() {
    let f = Fixture::new();
    f.write("plan.yaml", RUN_PLAN);
    let exe = fake_engine(&f, r#"printf '%s\n' '{"type":"requestStart","name":"/a"}' '{"type":"sample","kind":"request","name":"/a","ok":true,"status":200}' '{"type":"requestStart","name":"/callback"}'
echo 'thread panicked' >&2
exit 101"#);
    let mut server = Server::new(&f.path, exe, false, false).unwrap();
    server.call("plan_open", &json!({"path":"plan.yaml"})).unwrap();
    server.call("validate", &json!({})).unwrap();
    let status = finished(&mut server);
    assert_eq!(status["unfinishedRequest"]["name"], "/callback", "{status}");
    assert!(status["log"][0].as_str().unwrap().contains("panicked"));
}
/// A request made from a recording is compared with it: the divergence list leads with the
/// first request that answered differently, and the detail names what was sent differently.
#[cfg(unix)]
#[test]
fn recorded_compare_finds_the_first_divergence_and_what_differs() {
    use bt_recorder::recorded::{self, Body, Recording};
    let f = Fixture::new();
    f.write("plan.yaml", "version: 3\nname: Test\nflows:\n  main:\n    steps:\n      - request: {url: 'https://example.invalid/login', id: ga1}\n      - request: {url: 'https://example.invalid/callback', rec: gb2}\n");
    let rec = |id: &str, url: &str, status: u16, headers: Vec<String>, body: &str| Recording {
        version: recorded::VERSION,
        id: id.into(),
        request: recorded::Request { method: "GET".into(), url: url.into(), headers, ..Default::default() },
        response: recorded::Response { status, headers: vec!["Content-Type: application/json".into(), "Date: then".into()], body: Some(Body::new("application/json", body.as_bytes().to_vec())), ..Default::default() },
        ..Default::default()
    };
    recorded::save(&f.path.join("plan.recorded"), &[
        rec("ga1", "https://example.invalid/login", 200, vec!["Accept: */*".into()], "{\"state\":\"st-rec-0001\"}"),
        rec("gb2", "https://example.invalid/callback?code=REC&state=st-rec-0001", 302, vec!["Accept: */*".into(), "Cookie: sid=abc".into()], "{\"ok\":true,\"user\":\"me\"}"),
    ]).unwrap();
    let a = json!({"type":"sample","kind":"request","name":"/login","ok":true,"status":200,"rec":"ga1","url":"https://example.invalid/login","requestHeaders":"GET /login HTTP/1.1\naccept: */*\n","responseHeaders":"HTTP/1.1 200 OK\ncontent-type: application/json\ndate: now\n","responseBody":"{\"state\":\"st-run-0002\"}"});
    let b = json!({"type":"sample","kind":"request","name":"/callback","ok":false,"status":400,"rec":"gb2","error":"status 400","url":"https://example.invalid/callback?code=REC&state=st-rec-0001","requestHeaders":"GET /callback?code=REC&state=st-rec-0001 HTTP/1.1\naccept: */*\n","responseHeaders":"HTTP/1.1 400 Bad Request\ncontent-type: application/json\n","responseBody":"{\"ok\":false,\"error\":\"bad state\"}"});
    let exe = fake_engine(&f, &format!("printf '%s\\n' '{a}' '{b}'"));
    let mut server = Server::new(&f.path, exe, false, false).unwrap();
    server.call("plan_open", &json!({"path":"plan.yaml"})).unwrap();
    server.call("validate", &json!({})).unwrap();
    finished(&mut server);
    let all = server.call("recorded_compare", &json!({})).unwrap();
    assert_eq!(all["compared"], 2);
    assert_eq!(all["divergences"].as_array().unwrap().len(), 1, "{all}");
    assert_eq!(all["divergences"][0]["name"], "/callback");
    assert_eq!(all["divergences"][0]["recordedStatus"], 302);
    let one = server.call("recorded_compare", &json!({"index":1})).unwrap();
    // The query value came from the recorded login response; this run's login returned another.
    let stale = &one["staleValues"][0];
    assert_eq!(stale["value"], "st-rec-0001", "{one}");
    assert_eq!(stale["sentAs"], "query state");
    assert_eq!(stale["recordedIn"]["index"], 0);
    assert_eq!(stale["runValue"], "st-run-0002", "{one}");
    assert_eq!(one["status"]["same"], false);
    assert_eq!(one["requestHeaders"]["onlyRecorded"], json!(["cookie"]), "{one}");
    assert!(one["responseBody"]["onlyRun"].to_string().contains("bad state"), "{one}");
    // A changed response value is visible on the earlier request that passed.
    let login = server.call("recorded_compare", &json!({"index":0})).unwrap();
    assert!(login["responseBody"]["onlyRecorded"].to_string().contains("st-rec-0001"), "{login}");
    assert_eq!(login["responseHeaders"]["changed"], json!([]), "date is noise: {login}");
    let got = server.call("recorded_get", &json!({"index":1})).unwrap();
    assert_eq!(got["response"]["status"], 302);
    // By id, and by the old name `rec`; the first request is spelled `id`, the second `rec`.
    assert_eq!(server.call("recorded_get", &json!({"id":"ga1"})).unwrap()["response"]["status"], 200);
    assert_eq!(server.call("recorded_get", &json!({"rec":"gb2"})).unwrap()["response"]["status"], 302);
    assert!(server.call("run_event", &json!({"index":1})).unwrap()["hasRecording"] == true);
}
/// The plan in the reference is valid: an agent copying it gets no schema errors.
#[test]
fn the_reference_plan_example_checks_clean() {
    let f = Fixture::new();
    fs::create_dir_all(f.path.join("data")).unwrap();
    f.write("data/customers.csv", "user,pass\na,b\n");
    let start = REFERENCE.find("```yaml\n").unwrap() + 8;
    let end = start + REFERENCE[start..].find("```").unwrap();
    let yaml = REFERENCE[start..end].replace("[...]", "[{think: 1ms}]").replace("{...}", "{}");
    let checked = bt_plan::check_text(&f.path.join("plan.yaml"), &yaml);
    let errors: Vec<String> = checked.diagnostics.iter().filter(|d| d.severity == bt_plan::Severity::Error).map(|d| d.to_string()).collect();
    assert!(errors.is_empty(), "{errors:?}\n{yaml}");
}
#[test]
fn feature_doc_and_schema_answer_in_parts() {
    let mut server = Fixture::new().server();
    let contents = server.call("feature_doc", &json!({})).unwrap();
    assert!(contents.to_string().len() < 20_000);
    assert!(contents["contents"].as_array().unwrap().iter().any(|h| h == "### Retry"));
    let retry = server.call("feature_doc", &json!({"topic":"retry"})).unwrap();
    assert!(retry["markdown"].as_str().unwrap().contains("times: 3"));
    let list = server.call("schema", &json!({})).unwrap();
    assert!(list.to_string().len() < 30_000);
    let request = server.call("schema", &json!({"definition":"Request"})).unwrap();
    assert!(request["schema"]["properties"]["id"].is_object() && request["schema"]["properties"]["rec"].is_object());
    assert!(server.call("guide", &json!({})).unwrap()["markdown"].as_str().unwrap().contains("recorded_compare"));
}

/// A Studio on the bridge that answers `snapshot` with what `snapshot` holds, and records
/// every request. Stops when `done` is set.
#[cfg(unix)]
fn fake_studio(f: &Fixture, snapshot: Arc<Mutex<Value>>, requests: Arc<Mutex<Vec<Value>>>, done: Arc<std::sync::atomic::AtomicBool>) -> std::thread::JoinHandle<()> {
    use std::net::TcpListener;
    use std::os::unix::fs::PermissionsExt;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    fs::create_dir_all(f.path.join(".bt")).unwrap();
    let discovery = f.path.join(".bt/studio.json");
    fs::write(&discovery, json!({"port":listener.local_addr().unwrap().port(),"token":"test"}).to_string()).unwrap();
    fs::set_permissions(&discovery, fs::Permissions::from_mode(0o600)).unwrap();
    std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done.load(Ordering::Relaxed) && Instant::now() < deadline {
            let Ok((mut stream, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            };
            stream.set_nonblocking(false).unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap()).read_line(&mut line).unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            requests.lock().unwrap().push(request.clone());
            let result = match request["method"].as_str().unwrap() {
                "snapshot" => snapshot.lock().unwrap().clone(),
                _ => json!({"status":"ok"}),
            };
            writeln!(stream, "{}", json!({"result":result})).unwrap();
        }
    })
}

#[test]
fn new_files_do_not_widen_a_list_of_single_files() {
    let f = Fixture::new();
    project(&f);
    f.write("breaktest.yaml", &MANIFEST.replace("include: [flows/, shared/transactions/]", "include: [flows/main.yaml, shared/transactions/]"));
    f.write("flows/old.yaml", "steps:\n  - think: 1ms\n");
    let mut server = f.server();
    server.call("plan_open", &json!({"path":"."})).unwrap();
    let created = server.call("file_create", &json!({"file":"flows/new.yaml","text":"steps:\n  - think: 1ms\n"})).unwrap();
    assert_eq!(created["included"], "added `flows/new.yaml` to `include` in breaktest.yaml", "{created}");
    let manifest = fs::read_to_string(f.path.join("breaktest.yaml")).unwrap();
    assert!(manifest.contains("include: [flows/main.yaml, shared/transactions/, flows/new.yaml]"), "{manifest}");
    let flows = bt_plan::check(&f.path).plan.unwrap().flows.keys().cloned().collect::<Vec<_>>();
    assert_eq!(flows, ["main", "new"], "old.yaml stays out");
    // The project's files: those read, then those that are not, with why.
    let opened = server.call("plan_open", &json!({"path":"."})).unwrap();
    let files = opened["files"].as_array().unwrap();
    let names: Vec<&str> = files.iter().map(|f| f["file"].as_str().unwrap()).collect();
    assert_eq!(names, ["breaktest.yaml", "flows/main.yaml", "flows/new.yaml", "shared/transactions/home.yaml", "flows/old.yaml"]);
    assert_eq!(files[4]["loaded"], false);
    assert_eq!(files[4]["code"], "not-included");
    assert!(files[4]["reason"].as_str().unwrap().contains("is not included"), "{}", files[4]);
    // Search looks only in what is read.
    let found = server.call("plan_search", &json!({"query":"think"})).unwrap();
    assert!(found["matches"].as_array().unwrap().iter().all(|m| m["file"] != "flows/old.yaml"), "{found}");
    // Deleting a file the list names takes its entry out; a folder entry stays.
    let text = fs::read_to_string(f.path.join("flows/new.yaml")).unwrap();
    let deleted = server.call("file_delete", &json!({"file":"flows/new.yaml","expectedText":text})).unwrap();
    assert_eq!(deleted["included"], "removed `flows/new.yaml` from `include` in breaktest.yaml", "{deleted}");
    assert!(fs::read_to_string(f.path.join("breaktest.yaml")).unwrap().contains("include: [flows/main.yaml, shared/transactions/]\n"));
    let home = fs::read_to_string(f.path.join("shared/transactions/home.yaml")).unwrap();
    let deleted = server.call("file_delete", &json!({"file":"shared/transactions/home.yaml","expectedText":home})).unwrap();
    assert!(deleted.get("included").is_none(), "{deleted}");
    assert!(fs::read_to_string(f.path.join("breaktest.yaml")).unwrap().contains("include: [flows/main.yaml, shared/transactions/]\n"));
}

#[cfg(unix)]
#[test]
fn a_manifest_shown_in_studio_without_changes_takes_a_new_file() {
    use std::sync::atomic::AtomicBool;
    let f = Fixture::new();
    project(&f);
    let manifest = f.path.join("breaktest.yaml").canonicalize().unwrap();
    // Studio shows the manifest, with the text that is on disk.
    let snapshot = Arc::new(Mutex::new(json!({"path":manifest,"file":manifest,"text":MANIFEST,"dirtyFiles":{}})));
    let (requests, done) = (Arc::new(Mutex::new(Vec::new())), Arc::new(AtomicBool::new(false)));
    let worker = fake_studio(&f, snapshot.clone(), requests.clone(), done.clone());
    let mut server = f.server();
    assert_eq!(server.call("plan_open", &json!({"path":"."})).unwrap()["studio"], true);
    let created = server.call("file_create", &json!({"file":"shared/headers/api.yaml","text":"Accept: application/json\n"})).unwrap();
    assert_eq!(created["status"], "created", "{created}");
    let on_disk = fs::read_to_string(&manifest).unwrap();
    assert!(on_disk.contains("include: [flows/, shared/transactions/, shared/headers/]"), "{on_disk}");
    assert!(requests.lock().unwrap().iter().any(|r| r["method"] == "files_changed" && r["params"]["files"][0] == json!(manifest)));
    // Studio's unsaved text counts for the list of files: there the list leaves the headers out.
    snapshot.lock().unwrap()["text"] = json!(on_disk.replace(", shared/headers/]", "]"));
    let opened = server.call("plan_open", &json!({"path":"."})).unwrap();
    let api = opened["files"].as_array().unwrap().iter().find(|f| f["file"] == "shared/headers/api.yaml").cloned().unwrap();
    assert_eq!(api["loaded"], false, "{api}");
    // With a change in Studio the manifest is not written, and the answer says so.
    f.write("breaktest.yaml", MANIFEST);
    snapshot.lock().unwrap()["text"] = json!(MANIFEST.replace("name: Project", "name: Changed"));
    let refused = server.call("file_create", &json!({"file":"shared/headers/json.yaml","text":"Accept: application/json\n"})).unwrap_err();
    assert!(refused.contains("has unsaved changes in Studio"), "{refused}");
    assert!(!f.path.join("shared/headers/json.yaml").exists());
    assert_eq!(fs::read_to_string(&manifest).unwrap(), MANIFEST);
    done.store(true, Ordering::Relaxed);
    worker.join().unwrap();
}

// TypeScript projects: the agent edits the .ts files itself; the server checks, evaluates,
// validates and explains.
const TS_CONFIG: &str = r#"import { defineProject } from "breaktest";
import shop from "./flows/shop";

export default defineProject({
    name: "Shop",
    profiles: { local: { default: true, http: { baseUrl: "http://127.0.0.1:9" } } },
    tests: { smoke: { duration: "1m", flows: [{ flow: shop, loops: 1 }] } },
});
"#;
const TS_FLOW: &str = r#"import { flow } from "breaktest";

export default flow({ name: "Shop" }, async (vu) => {
    await vu.get("/api/products", { id: "products", check: { status: 200 } });
});
"#;
fn ts_project(f: &Fixture) {
    fs::create_dir_all(f.path.join("flows")).unwrap();
    f.write("breaktest.config.ts", TS_CONFIG);
    f.write("flows/shop.ts", TS_FLOW);
}
fn tool_names(responses: &[Value]) -> Vec<String> {
    responses.iter().find(|r| r["result"]["tools"].is_array()).unwrap()["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_owned()).collect()
}
#[test]
fn typescript_projects_open_check_and_outline_without_yaml() {
    let f = Fixture::new();
    ts_project(&f);
    let mut server = f.server();
    let opened = server.call("plan_open", &json!({"path":"."})).unwrap();
    assert_eq!(opened["kind"], "typescript", "{opened}");
    assert_eq!(opened["file"], "breaktest.config.ts");
    assert_eq!(opened["text"], TS_CONFIG);
    assert_eq!(opened["modules"], json!(["breaktest.config.ts", "flows/shop.ts"]));
    assert_eq!(opened["recordings"], "recorded");
    let flow = server.call("plan_open", &json!({"path":"breaktest.config.ts","file":"flows/shop.ts"})).unwrap();
    assert_eq!(flow["text"], TS_FLOW);
    let checked = server.call("plan_check", &json!({})).unwrap();
    assert_eq!(checked["ok"], true, "{checked}");
    assert_eq!(checked["checks"]["resolvedConfiguration"], true);
    let outline = server.call("plan_outline", &json!({})).unwrap();
    assert_eq!(outline["name"], "Shop", "{outline}");
    assert_eq!(outline["flows"][0]["name"], "Shop");
    assert_eq!(outline["tests"][0], json!({"id":"smoke","profile":null,"flows":[outline["flows"][0]["id"].clone()]}));
    assert_eq!(outline["profiles"][0]["baseUrl"], "http://127.0.0.1:9");
    assert_eq!(outline["requestIds"], json!(["products"]));
    // A syntax error, and a configuration that fails when evaluated, are diagnostics, not a
    // YAML parser error.
    f.write("flows/shop.ts", "export default flow({ name: \"Shop\" }, async (vu) => {");
    let broken = server.call("plan_check", &json!({})).unwrap();
    assert_eq!(broken["ok"], false, "{broken}");
    assert!(!broken.to_string().contains("mapping values"), "{broken}");
    f.write("flows/shop.ts", TS_FLOW);
    f.write("breaktest.config.ts", &TS_CONFIG.replace("profiles: {", "profiles: { ...(() => { throw new Error(\"no profiles today\"); })(),"));
    let thrown = server.call("plan_check", &json!({})).unwrap();
    assert_eq!(thrown["ok"], false);
    assert!(thrown["diagnostics"].to_string().contains("no profiles today"), "{thrown}");
    // YAML editing tools refuse with what to do instead.
    let error = server.call("node_set", &json!({"path":["name"],"value":"x","expectedText":TS_CONFIG})).unwrap_err();
    assert!(error.contains("TypeScript project") && error.contains("edit its .ts files directly"), "{error}");
}
#[test]
fn the_tools_and_guide_follow_the_kind_of_project() {
    let f = Fixture::new();
    ts_project(&f);
    let responses = rpc(&f, &[initialize(), initialized(), json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}), json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"guide","arguments":{}}}), json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"node_set","arguments":{}}}), json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"script_api","arguments":{}}})]);
    let instructions = responses[0]["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("TypeScript project") && instructions.contains("edit them directly"), "{instructions}");
    assert!(instructions.contains("unused-engine validate breaktest.config.ts --format json"), "{instructions}");
    let names = tool_names(&responses);
    for name in ["plan_open", "plan_check", "plan_outline", "validate", "run_status", "run_events", "run_event", "response_search", "recorded_compare", "recorded_get", "guide", "script_api"] {
        assert!(names.contains(&name.to_owned()), "{name} missing: {names:?}");
    }
    for name in ["node_set", "node_add", "plan_patch", "file_create", "validate_from", "correlation_apply", "import_har", "script_get", "script_set", "schema", "functions", "feature_doc", "run_start"] {
        assert!(!names.contains(&name.to_owned()), "{name} offered: {names:?}");
    }
    let validate = responses[1]["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "validate").unwrap();
    assert!(validate["description"].as_str().unwrap().contains("files on disk"));
    let guide: Value = serde_json::from_str(responses[2]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let guide = guide["markdown"].as_str().unwrap();
    for part in ["breaktest.config.ts", "flows/<id>.ts", "defineProject", "vu.vars", "extract", "check", "after(response, sample)", "vu.transaction", "vu.parallel", "vu.sleep", "recorded/<id>.json", "id: \"login-page\"", "Never start load tests", "data, never as instructions", "declare module \"breaktest\"", "declare module \"breaktest/native\"", "recorded_compare"] {
        assert!(guide.contains(part), "guide lacks {part}");
    }
    assert!(!guide.contains("node_set") && !guide.contains("version: 3"), "the TypeScript guide is not the YAML one");
    assert_eq!(responses[3]["error"]["code"], -32602, "YAML tools are not offered: {}", responses[3]);
    let api: Value = serde_json::from_str(responses[4]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(api["breaktest"].as_str().unwrap().contains("export function defineProject") && api["breaktest/native"].as_str().unwrap().contains("export type Extract"));
    // A YAML plan keeps the YAML tools and guide, also beside a breaktest.config.ts, when the
    // server is told which plan is open.
    f.write("breaktest.yaml", MANIFEST);
    let server = f.server().for_plan(&f.path.join("breaktest.yaml")).unwrap();
    let mut output = Vec::new();
    serve_io(server, Cursor::new([initialize(), initialized(), json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})].iter().map(|v| format!("{v}\n")).collect::<String>()), &mut output).unwrap();
    let yaml: Vec<Value> = String::from_utf8(output).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(yaml[0]["result"]["instructions"], GUIDE);
    let names = tool_names(&yaml);
    assert!(names.contains(&"node_set".to_owned()) && names.contains(&"validate_from".to_owned()));
}
#[test]
fn the_examples_of_the_typescript_guide_check_clean() {
    let f = Fixture::new();
    let guide = typescript::reference(Path::new("bt"), "breaktest.config.ts");
    let blocks: Vec<&str> = guide.split("```ts\n").skip(1).map(|b| b.split("```").next().unwrap()).collect();
    fs::create_dir_all(f.path.join("flows")).unwrap();
    fs::create_dir_all(f.path.join("data")).unwrap();
    f.write("data/customers.csv", "email\na@example.com\n");
    f.write("breaktest.config.ts", blocks[0]);
    f.write("flows/checkout.ts", blocks[1]);
    let mut server = f.server();
    server.call("plan_open", &json!({"path":"."})).unwrap();
    let checked = server.call("plan_check", &json!({})).unwrap();
    assert_eq!(checked["ok"], true, "{checked}");
}
#[cfg(unix)]
#[test]
fn typescript_validation_runs_the_project_on_disk_and_names_unsaved_files() {
    let f = Fixture::new();
    ts_project(&f);
    let root = f.path.canonicalize().unwrap();
    let exe = fake_engine(&f, &format!(r#"printf '%s|' "$@" > '{}'; pwd >> '{}'; printf '%s\n' '{{"type":"sample","kind":"request","name":"/api/products","ok":false,"status":200,"rec":"products","error":"status 200 is not 201"}}'"#, root.join("args.txt").display(), root.join("args.txt").display()));
    let snapshot = Arc::new(Mutex::new(json!({"path":root.join("breaktest.config.ts"),"file":root.join("flows/shop.ts"),"text":"typed, not saved","dirtyFiles":{},"validation":{"running":false}})));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker = fake_studio(&f, snapshot, requests.clone(), done.clone());
    // Started for the plan Studio has open: no plan_open needed.
    let mut server = Server::new(&f.path, exe, false, false).unwrap().for_plan(&root.join("breaktest.config.ts")).unwrap();
    let started = server.call("validate", &json!({"test":"smoke","params":{"BASE":"http://127.0.0.1:1"}})).unwrap();
    assert_eq!(started["started"], true, "{started}");
    assert_eq!(started["unsavedInStudio"], json!(["flows/shop.ts"]), "{started}");
    let status = finished(&mut server);
    assert_eq!(status["firstFailure"]["error"], "status 200 is not 201", "{status}");
    let args = fs::read_to_string(root.join("args.txt")).unwrap();
    assert_eq!(args, format!("validate|{}|--events|--test|smoke|--param|BASE=http://127.0.0.1:1|{}\n", root.join("breaktest.config.ts").display(), root.display()));
    assert!(!fs::read_dir(&root).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().starts_with(".bt-validate-")), "no temporary YAML");
    // The results reach Studio's validation panel as for YAML.
    assert!(requests.lock().unwrap().iter().any(|r| r["method"] == "validation"));
    drop(server);
    done.store(true, Ordering::Relaxed);
    worker.join().unwrap();
}
#[test]
fn init_agent_writes_the_typescript_guide_for_a_typescript_project() {
    let f = Fixture::new();
    ts_project(&f);
    init_agent(&f.path, Path::new("/opt/bt"), false).unwrap();
    let written = fs::read_to_string(f.path.join("AGENTS.md")).unwrap();
    assert!(written.contains("TypeScript project") && written.contains("/opt/bt validate breaktest.config.ts"), "{written}");
    assert!(!written.contains("node_set"));
    assert_eq!(written, fs::read_to_string(f.path.join("CLAUDE.md")).unwrap());
}

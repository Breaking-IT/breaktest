use super::*;
use std::io::Cursor;
use std::sync::atomic::Ordering;
struct Fixture {
    path: bt_test_support::TestDir,
}
impl Fixture {
    fn new() -> Self {
        Self {
            path: bt_test_support::TestDir::new("agent-tests"),
        }
    }
    fn server(&self) -> Server {
        Server::new(&self.path, PathBuf::from("unused-engine"), false).unwrap()
    }
    fn write(&self, name: &str, text: &str) {
        fs::write(self.path.join(name), text).unwrap();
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
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"plan_open","arguments":[]}}),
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
fn tool_failures_are_mcp_results_and_a_folder_without_a_project_is_not_opened() {
    let f = Fixture::new();
    ts_project(&f);
    f.write("plan.yaml", "version: 3\nname: Test\nflows: {}\n");
    let responses = rpc(
        &f,
        &[
            initialize(),
            initialized(),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"plan_open","arguments":{"path":"."}}}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"plan_open","arguments":{"path":"plan.yaml"}}}),
        ],
    );
    assert_eq!(responses[1]["result"]["isError"], false);
    assert_eq!(responses[2]["result"]["isError"], true);
    let error = responses[2]["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(error.contains("is not a TypeScript project"), "{error}");
    assert_eq!(
        fs::read_to_string(f.path.join("plan.yaml")).unwrap(),
        "version: 3\nname: Test\nflows: {}\n"
    );
    // A folder without a breaktest.config.ts, and the server started for one, are refused the same way.
    let old = Fixture::new();
    old.write("breaktest.yaml", "version: 3\nname: Old\n");
    assert!(
        old.server()
            .call("plan_open", &json!({"path":"."}))
            .unwrap_err()
            .contains("is not a TypeScript project")
    );
    assert!(
        old.server()
            .for_plan(&old.path.join("breaktest.yaml"))
            .is_err()
    );
}
#[test]
fn plan_open_rejects_traversal_and_absolute_outside_paths() {
    let f = Fixture::new();
    ts_project(&f);
    let outside = Fixture::new();
    ts_project(&outside);
    let mut server = f.server();
    assert!(
        server
            .call("plan_open", &json!({"path":"../breaktest.config.ts"}))
            .is_err()
    );
    assert!(
        server
            .call(
                "plan_open",
                &json!({"path":outside.path.join("breaktest.config.ts")})
            )
            .is_err()
    );
    assert!(
        server
            .call("plan_open", &json!({"path":".","file":"../secret.ts"}))
            .is_err()
    );
}
#[cfg(unix)]
#[test]
fn plan_open_rejects_symlink_escape() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    ts_project(&f);
    let outside = Fixture::new();
    outside.write("secret.ts", "secret");
    symlink(&outside.path, f.path.join("outside")).unwrap();
    let mut server = f.server();
    assert!(
        server
            .call("plan_open", &json!({"path":".","file":"outside/secret.ts"}))
            .is_err()
    );
}
fn fake_engine(f: &Fixture, body: &str) -> PathBuf {
    let path = f.path.join("fake-engine");
    bt_test_support::write_script(&path, &format!("#!/bin/sh\n{body}\n"));
    path
}
#[cfg(unix)]
#[test]
fn validation_watchdog_reaps_child_without_status_polling() {
    let f = Fixture::new();
    ts_project(&f);
    let exe = fake_engine(&f, "exec sleep 30");
    let mut server = Server::new(&f.path, exe, false).unwrap();
    server.call("plan_open", &json!({"path":"."})).unwrap();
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
fn load_start_is_denied_by_default_and_stop_reaps_child() {
    let f = Fixture::new();
    ts_project(&f);
    let exe = fake_engine(&f, "exec sleep 30");
    let mut server = Server::new(&f.path, exe, false).unwrap();
    server.call("plan_open", &json!({"path":"."})).unwrap();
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
fn correlation_suggest_lists_rule_matches_with_their_extractor() {
    let f = Fixture::new();
    ts_project(&f);
    let first = json!({"type":"sample","kind":"request","name":"token","ok":true,"url":"https://example.invalid/oauth/token","responseBody":"{\"access_token\":\"tok-abcdef123\"}"});
    let second = json!({"type":"sample","kind":"request","name":"orders","ok":true,"url":"https://example.invalid/orders","requestHeaders":"GET /orders HTTP/1.1\nauthorization: Bearer tok-abcdef123\n"});
    let exe = fake_engine(&f, &format!("printf '%s\\n' '{first}' '{second}'"));
    let mut server = Server::new(&f.path, exe, false).unwrap();
    server.call("plan_open", &json!({"path":"."})).unwrap();
    assert_eq!(
        server.call("validate", &json!({})).unwrap()["started"],
        true
    );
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
fn boolean_jsonrpc_request_id_is_rejected() {
    let f = Fixture::new();
    let responses = rpc(&f, &[json!({"jsonrpc":"2.0","id":true,"method":"ping"})]);
    assert_eq!(responses.len(), 1);
    assert_eq!(responses[0]["error"]["code"], -32600);
}

fn finished(server: &mut Server) -> Value {
    let deadline = Instant::now() + Duration::from_secs(20);
    // Building each status report holds the capture lock. Let both pipe readers
    // drain first so repeated reports cannot starve them on a busy runner.
    while server.run.as_ref().unwrap().refresh().unwrap().readers > 0 {
        assert!(
            Instant::now() < deadline,
            "timed out draining engine output"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    loop {
        let status = server.call("run_status", &json!({})).unwrap();
        if status["state"] == "finished" {
            return status;
        }
        assert!(Instant::now() < deadline, "{status}");
        std::thread::sleep(Duration::from_millis(10));
    }
}
#[cfg(unix)]
#[test]
fn an_agent_screenshot_reference_expires_on_the_next_validation() {
    let f = Fixture::new();
    ts_project(&f);
    let sample = json!({"type":"sample","kind":"transaction","name":"Checkout","ok":true,"screenshot":{"mimeType":"image/jpeg","base64":"/9j/"}});
    let exe = fake_engine(&f, &format!("echo '{sample}'"));
    let mut server = Server::new(&f.path, exe, false).unwrap();
    server.call("plan_open", &json!({"path":"."})).unwrap();
    server.call("validate", &json!({})).unwrap();
    let reference = finished(&mut server)["transactions"][0]["run_screenshot"].clone();
    assert_eq!(
        server.call("run_screenshot", &reference).unwrap()["data"],
        "/9j/"
    );
    server.call("validate", &json!({})).unwrap();
    let next = finished(&mut server)["transactions"][0]["run_screenshot"].clone();
    assert_eq!(next["index"], reference["index"]);
    assert_ne!(next["run"], reference["run"]);
    assert!(
        server
            .call("run_screenshot", &reference)
            .unwrap_err()
            .contains("changed")
    );
}
/// A long run with large bodies: the failure and summary at the end still reach the agent, in a
/// short answer, and the failing response can be read in windows.
#[cfg(unix)]
#[test]
fn run_status_keeps_the_failure_at_the_end_of_a_long_run_and_stays_short() {
    let f = Fixture::new();
    ts_project(&f);
    let body = "x".repeat(20_000);
    let mut lines = String::new();
    for i in 0..3000 {
        lines.push_str(&format!(
            "{}\n",
            json!({"type":"requestStart","name":format!("/page/{i}")})
        ));
        lines.push_str(&format!("{}\n", json!({"type":"sample","kind":"request","name":format!("/page/{i}"),"ok":true,"status":200,"url":format!("https://example.invalid/page/{i}"),"requestHeaders":"GET /page HTTP/1.1\nhost: example.invalid\n","responseBody":body})));
    }
    let failure = json!({"type":"sample","kind":"request","name":"/callback","ok":false,"status":400,"error":"assertion failed: status 400 not in [200]","url":"https://example.invalid/callback?code=OLD","requestHeaders":"GET /callback?code=OLD HTTP/1.1\nhost: example.invalid\n","responseHeaders":"HTTP/1.1 400 Bad Request\ncontent-type: text/plain\n","responseBody":format!("invalid_grant: code expired {}", "y".repeat(50_000))});
    lines.push_str(&format!("{failure}\n"));
    lines.push_str(&format!("{}\n", json!({"type":"summary","requests":3001,"errors":1,"seconds":1.0,"rows":[{"kind":"request","name":"/callback","count":1,"errors":1,"reasons":{"400":1}}]})));
    f.write("events.jsonl", &lines);
    let exe = fake_engine(
        &f,
        &format!(
            "cat '{}'\necho 'engine: done' >&2\nexit 1",
            f.path.join("events.jsonl").display()
        ),
    );
    let mut server = Server::new(&f.path, exe, false).unwrap();
    server.call("plan_open", &json!({"path":"."})).unwrap();
    server.call("validate", &json!({})).unwrap();
    let status = finished(&mut server);
    assert!(
        status.to_string().len() < 20_000,
        "digest too long: {}",
        status.to_string().len()
    );
    assert_eq!(status["counts"]["requests"], 3001);
    assert_eq!(status["counts"]["requestsFailed"], 1);
    let first = &status["errors"][0];
    assert_eq!(first["kind"], "request");
    assert_eq!(first["name"], "/callback");
    assert_eq!(first["method"], "GET");
    assert!(first["error"].as_str().unwrap().contains("status 400"));
    assert!(
        first["responseBody"]["text"]
            .as_str()
            .unwrap()
            .starts_with("invalid_grant")
    );
    assert_eq!(status["outcome"], "failed");
    assert_eq!(status["summary"]["errors"], 1);
    assert!(
        status["log"].to_string().contains("engine: done"),
        "{status}"
    );
    let index = first["index"].as_u64().unwrap();
    let event = server
        .call("run_event", &json!({"index":index,"maxBodyBytes":1000}))
        .unwrap();
    assert_eq!(event["responseBody"]["more"], true);
    assert_eq!(event["responseBody"]["text"].as_str().unwrap().len(), 1000);
    let next = server.call("run_event", &json!({"index":index,"parts":["response"],"bodyOffset":event["responseBody"]["nextOffset"]})).unwrap();
    assert_eq!(next["responseBody"]["offset"], 1000);
    let failures = server
        .call("run_events", &json!({"failedOnly":true}))
        .unwrap();
    assert_eq!(failures["events"].as_array().unwrap().len(), 1);
    let page = server.call("run_events", &json!({"limit":5})).unwrap();
    assert_eq!(page["events"].as_array().unwrap().len(), 5);
    assert!(page.to_string().len() < 5_000);
    let found = server
        .call("response_search", &json!({"query":"code=OLD"}))
        .unwrap();
    assert_eq!(found["matches"][0]["name"], "/callback");
    assert!(found.to_string().len() < 10_000);
}
/// A run that ends during a request names that request.
#[cfg(unix)]
#[test]
fn run_status_names_the_request_the_run_ended_in() {
    let f = Fixture::new();
    ts_project(&f);
    let exe = fake_engine(
        &f,
        r#"printf '%s\n' '{"type":"requestStart","name":"/a"}' '{"type":"sample","kind":"request","name":"/a","ok":true,"status":200}' '{"type":"requestStart","name":"/callback"}'
echo 'thread panicked' >&2
exit 101"#,
    );
    let mut server = Server::new(&f.path, exe, false).unwrap();
    server.call("plan_open", &json!({"path":"."})).unwrap();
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
    use bt_import::recorded::{self, Body, Recording};
    let f = Fixture::new();
    ts_project(&f);
    f.write("flows/shop.ts", "import { flow } from \"breaktest\";\n\nexport default flow({ name: \"Shop\" }, async (vu) => {\n    await vu.get(\"https://example.invalid/login\", { id: \"ga1\" });\n    await vu.get(\"https://example.invalid/callback\", { id: \"gb2\" });\n});\n");
    let rec = |id: &str, url: &str, status: u16, headers: Vec<String>, body: &str| Recording {
        version: recorded::VERSION,
        id: id.into(),
        request: recorded::Request {
            method: "GET".into(),
            url: url.into(),
            headers,
            ..Default::default()
        },
        response: recorded::Response {
            status,
            headers: vec!["Content-Type: application/json".into(), "Date: then".into()],
            body: Some(Body::new("application/json", body.as_bytes().to_vec())),
            ..Default::default()
        },
        ..Default::default()
    };
    recorded::save(
        &f.path.join("recorded"),
        &[
            rec(
                "ga1",
                "https://example.invalid/login",
                200,
                vec!["Accept: */*".into()],
                "{\"state\":\"st-rec-0001\"}",
            ),
            rec(
                "gb2",
                "https://example.invalid/callback?code=REC&state=st-rec-0001",
                302,
                vec!["Accept: */*".into(), "Cookie: sid=abc".into()],
                "{\"ok\":true,\"user\":\"me\"}",
            ),
        ],
    )
    .unwrap();
    let a = json!({"type":"sample","kind":"request","name":"/login","ok":true,"status":200,"rec":"ga1","url":"https://example.invalid/login","requestHeaders":"GET /login HTTP/1.1\naccept: */*\n","responseHeaders":"HTTP/1.1 200 OK\ncontent-type: application/json\ndate: now\n","responseBody":"{\"state\":\"st-run-0002\"}"});
    let b = json!({"type":"sample","kind":"request","name":"/callback","ok":false,"status":400,"rec":"gb2","error":"status 400","url":"https://example.invalid/callback?code=REC&state=st-rec-0001","requestHeaders":"GET /callback?code=REC&state=st-rec-0001 HTTP/1.1\naccept: */*\n","responseHeaders":"HTTP/1.1 400 Bad Request\ncontent-type: application/json\n","responseBody":"{\"ok\":false,\"error\":\"bad state\"}"});
    let exe = fake_engine(&f, &format!("printf '%s\\n' '{a}' '{b}'"));
    let mut server = Server::new(&f.path, exe, false).unwrap();
    server.call("plan_open", &json!({"path":"."})).unwrap();
    server.call("validate", &json!({})).unwrap();
    finished(&mut server);
    let all = server.call("recorded_compare", &json!({})).unwrap();
    assert_eq!(all["compared"], 2);
    assert_eq!(all["divergences"].as_array().unwrap().len(), 1, "{all}");
    assert_eq!(all["divergences"][0]["name"], "/callback");
    assert_eq!(all["divergences"][0]["recordedStatus"], 302);
    let one = server
        .call("recorded_compare", &json!({"index":1}))
        .unwrap();
    // The query value came from the recorded login response; this run's login returned another.
    let stale = &one["staleValues"][0];
    assert_eq!(stale["value"], "st-rec-0001", "{one}");
    assert_eq!(stale["sentAs"], "query state");
    assert_eq!(stale["recordedIn"]["index"], 0);
    assert_eq!(stale["runValue"], "st-run-0002", "{one}");
    assert_eq!(one["status"]["same"], false);
    assert_eq!(
        one["requestHeaders"]["onlyRecorded"],
        json!(["cookie"]),
        "{one}"
    );
    assert!(
        one["responseBody"]["onlyRun"]
            .to_string()
            .contains("bad state"),
        "{one}"
    );
    // A changed response value is visible on the earlier request that passed.
    let login = server
        .call("recorded_compare", &json!({"index":0}))
        .unwrap();
    assert!(
        login["responseBody"]["onlyRecorded"]
            .to_string()
            .contains("st-rec-0001"),
        "{login}"
    );
    assert_eq!(
        login["responseHeaders"]["changed"],
        json!([]),
        "date is noise: {login}"
    );
    let got = server.call("recorded_get", &json!({"index":1})).unwrap();
    assert_eq!(got["response"]["status"], 302);
    // By id.
    assert_eq!(
        server.call("recorded_get", &json!({"id":"ga1"})).unwrap()["response"]["status"],
        200
    );
    assert_eq!(
        server.call("recorded_get", &json!({"id":"gb2"})).unwrap()["response"]["status"],
        302
    );
    assert!(server.call("run_event", &json!({"index":1})).unwrap()["hasRecording"] == true);
}
/// A Studio on the bridge that answers `snapshot` with what `snapshot` holds, and records
/// every request. Stops when `done` is set.
#[cfg(unix)]
fn fake_studio(
    f: &Fixture,
    snapshot: Arc<Mutex<Value>>,
    requests: Arc<Mutex<Vec<Value>>>,
    done: Arc<std::sync::atomic::AtomicBool>,
) -> std::thread::JoinHandle<()> {
    use std::net::TcpListener;
    use std::os::unix::fs::PermissionsExt;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    fs::create_dir_all(f.path.join(".bt")).unwrap();
    let discovery = f.path.join(".bt/studio.json");
    fs::write(
        &discovery,
        json!({"port":listener.local_addr().unwrap().port(),"token":"test"}).to_string(),
    )
    .unwrap();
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
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            requests.lock().unwrap().push(request.clone());
            let reply = match request["method"].as_str().unwrap() {
                "snapshot" => json!({"result":snapshot.lock().unwrap().clone()}),
                // `actions.<kind>` is the whole reply (and `sleepMs` a delay before it); without
                // one an action is echoed.
                "action" => {
                    let kind = request["params"]["kind"].as_str().unwrap_or("").to_owned();
                    let answer = snapshot.lock().unwrap()["actions"][&kind].clone();
                    if let Some(ms) = answer["sleepMs"].as_u64() {
                        std::thread::sleep(Duration::from_millis(ms));
                    }
                    if answer.is_null() {
                        json!({"result":{"kind":kind,"params":request["params"]}})
                    } else {
                        answer
                    }
                }
                _ => json!({"result":{"status":"ok"}}),
            };
            let _ = writeln!(stream, "{reply}");
        }
    })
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
    responses
        .iter()
        .find(|r| r["result"]["tools"].is_array())
        .unwrap()["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect()
}
#[test]
fn typescript_projects_open_check_and_outline() {
    let f = Fixture::new();
    ts_project(&f);
    let mut server = f.server();
    let opened = server.call("plan_open", &json!({"path":"."})).unwrap();
    assert_eq!(opened["kind"], "typescript", "{opened}");
    assert_eq!(opened["file"], "breaktest.config.ts");
    assert_eq!(opened["text"], TS_CONFIG);
    assert_eq!(
        opened["modules"],
        json!(["breaktest.config.ts", "flows/shop.ts"])
    );
    assert_eq!(opened["recordings"], "recorded");
    let flow = server
        .call(
            "plan_open",
            &json!({"path":"breaktest.config.ts","file":"flows/shop.ts"}),
        )
        .unwrap();
    assert_eq!(flow["text"], TS_FLOW);
    let checked = server.call("plan_check", &json!({})).unwrap();
    assert_eq!(checked["ok"], true, "{checked}");
    assert_eq!(checked["checks"]["resolvedConfiguration"], true);
    let outline = server.call("plan_outline", &json!({})).unwrap();
    assert_eq!(outline["name"], "Shop", "{outline}");
    assert_eq!(outline["flows"][0]["name"], "Shop");
    assert_eq!(
        outline["tests"][0],
        json!({"id":"smoke","profile":null,"flows":[outline["flows"][0]["id"].clone()]})
    );
    assert_eq!(outline["profiles"][0]["baseUrl"], "http://127.0.0.1:9");
    assert_eq!(outline["requestIds"], json!(["products"]));
    // A syntax error, and a configuration that fails when evaluated, are diagnostics.
    f.write(
        "flows/shop.ts",
        "export default flow({ name: \"Shop\" }, async (vu) => {",
    );
    let broken = server.call("plan_check", &json!({})).unwrap();
    assert_eq!(broken["ok"], false, "{broken}");
    assert!(!broken.to_string().contains("mapping values"), "{broken}");
    f.write("flows/shop.ts", TS_FLOW);
    f.write(
        "breaktest.config.ts",
        &TS_CONFIG.replace(
            "profiles: {",
            "profiles: { ...(() => { throw new Error(\"no profiles today\"); })(),",
        ),
    );
    let thrown = server.call("plan_check", &json!({})).unwrap();
    assert_eq!(thrown["ok"], false);
    assert!(
        thrown["diagnostics"]
            .to_string()
            .contains("no profiles today"),
        "{thrown}"
    );
    // There are no edit tools: the agent edits the .ts files itself.
    assert!(
        server
            .call("node_set", &json!({}))
            .unwrap_err()
            .contains("Unknown tool")
    );
}
#[test]
fn the_tools_and_guide_are_those_of_a_typescript_project() {
    let f = Fixture::new();
    ts_project(&f);
    let responses = rpc(
        &f,
        &[
            initialize(),
            initialized(),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"guide","arguments":{}}}),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"node_set","arguments":{}}}),
            json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"script_api","arguments":{}}}),
            json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"guide","arguments":{"topic":"all"}}}),
            json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"script_api","arguments":{"name":"defineProject, Extract"}}}),
            json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"script_api","arguments":{"module":"breaktest"}}}),
        ],
    );
    let instructions = responses[0]["result"]["instructions"].as_str().unwrap();
    assert!(
        instructions.contains("TypeScript project") && instructions.contains("edit them directly"),
        "{instructions}"
    );
    assert!(
        instructions.contains("unused-engine validate breaktest.config.ts --format json"),
        "{instructions}"
    );
    let names = tool_names(&responses);
    for name in [
        "plan_open",
        "plan_check",
        "plan_outline",
        "validate",
        "run_status",
        "run_events",
        "run_event",
        "response_search",
        "recorded_compare",
        "recorded_get",
        "guide",
        "script_api",
        "studio_open",
        "studio_validate",
        "studio_save_http",
        "studio_view",
        "studio_run",
        "studio_stop",
        "results_list",
        "result_show",
        "result_chart",
        "result_errors",
        "result_log",
        "result_notes",
        "result_summary",
        "result_summary_append",
    ] {
        assert!(
            names.contains(&name.to_owned()),
            "{name} missing: {names:?}"
        );
    }
    for name in [
        "node_set",
        "node_add",
        "plan_patch",
        "file_create",
        "validate_from",
        "correlation_apply",
        "import_har",
        "script_get",
        "script_set",
        "schema",
        "functions",
        "feature_doc",
        "run_start",
    ] {
        assert!(
            !names.contains(&name.to_owned()),
            "{name} offered: {names:?}"
        );
    }
    let validate = responses[1]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "validate")
        .unwrap();
    assert!(
        validate["description"]
            .as_str()
            .unwrap()
            .contains("files on disk")
    );
    let guide: Value = serde_json::from_str(
        responses[2]["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let guide = guide["markdown"].as_str().unwrap();
    // Without a topic: the short guide and its sections, small enough for a small context.
    assert!(guide.len() < 8 * 1024, "{} bytes", guide.len());
    for part in [
        "Prefer native `check` and `extract`",
        "`{hash}`, `{id}` or `{ts}`",
        "Start a load test",
        "studio_run {test}",
        "run_status",
        "`browser`: Browser flows",
        "`repair`: Repair recipe",
        "script_api",
    ] {
        assert!(guide.contains(part), "guide lacks {part}");
    }
    assert!(!guide.contains("declare module"), "{guide}");
    let text = |i: usize| {
        responses[i]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
    };
    // Every tool answer fits an agent that cuts tool output at 50 KB.
    for i in [2, 4, 5, 6, 7] {
        assert!(
            text(i).len() < 45 * 1024,
            "answer {i}: {} bytes",
            text(i).len()
        );
    }
    let all: Value = serde_json::from_str(text(5)).unwrap();
    let guide = all["markdown"].as_str().unwrap();
    for part in [
        "breaktest.config.ts",
        "flows/<id>.ts",
        "defineProject",
        "vu.vars",
        "extract",
        "check",
        "after(response, sample)",
        "vu.transaction",
        "vu.parallel",
        "vu.sleep",
        "recorded/<id>.json",
        "id: \"login-page\"",
        "## Browser flows",
        "## Repair recipe",
        "recorded_compare",
    ] {
        assert!(guide.contains(part), "guide lacks {part}");
    }
    assert!(!guide.contains("declare module"), "{guide}");
    assert!(
        !guide.contains("node_set") && !guide.contains("version: 3"),
        "{guide}"
    );
    assert_eq!(
        responses[3]["error"]["code"], -32602,
        "edit tools are not offered: {}",
        responses[3]
    );
    let names: Value = serde_json::from_str(text(4)).unwrap();
    for (module, name) in [
        ("breaktest", "defineProject"),
        ("breaktest", "VU"),
        ("breaktest/native", "Extract"),
        ("globals", "hash"),
    ] {
        assert!(
            names["names"][module]
                .as_array()
                .unwrap()
                .contains(&json!(name)),
            "{module} lacks {name}: {names}"
        );
    }
    let found: Value = serde_json::from_str(text(6)).unwrap();
    let found = found["declarations"].as_array().unwrap();
    assert!(
        found.iter().any(|d| d["module"] == "breaktest"
            && d["text"]
                .as_str()
                .unwrap()
                .contains("export function defineProject"))
            && found.iter().any(|d| d["module"] == "breaktest/native"
                && d["text"].as_str().unwrap().contains("export type Extract")),
        "{found:?}"
    );
    // A whole file comes as plain text, not JSON-escaped.
    assert_eq!(text(7).replace('\t', "    "), typescript::API);
}
#[test]
fn guide_lists_the_registered_tools_and_browser_defaults() {
    let topic =
        |name| typescript::guide_topic(Path::new("bt"), "breaktest.config.ts", Some(name)).unwrap();
    let tools = topic("tools");
    let words: Vec<_> = tools
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .collect();
    for tool in tools_list(false) {
        let name = tool["name"].as_str().unwrap();
        assert!(words.contains(&name), "missing tool in guide: {name}");
    }

    let browser = topic("browser");
    let metrics = bt_plan::model::BrowserMetrics::Default(true).selected();
    assert!(browser.contains(&format!("Default page metrics: {}.", metrics.join(" and "))));
    let context = if bt_plan::model::BrowserSettings::default().reuses_context() {
        "reset"
    } else {
        "new"
    };
    assert!(browser.contains(&format!("newUserContext: \"{context}\" (default)")));
}

#[test]
fn the_guide_and_declarations_come_in_parts() {
    let guide = |topic| typescript::guide_topic(Path::new("bt"), "breaktest.config.ts", topic);
    let browser = guide(Some("browser")).unwrap();
    assert!(browser.starts_with("## Browser flows") && !browser.contains("## Requests"));
    let two = guide(Some("requests, repair")).unwrap();
    assert!(two.contains("## Requests") && two.contains("## Repair recipe"));
    // A key is one section; other words match headings.
    assert!(
        !guide(Some("variables"))
            .unwrap()
            .contains("## Profile variables")
    );
    assert!(guide(Some("vu.vars")).unwrap().contains("## Variables"));
    assert!(
        guide(Some("nothing"))
            .unwrap_err()
            .contains("layout, requests")
    );
    // Every section of the reference is reachable, and "all" is the reference without the
    // declarations.
    let all = guide(Some("all")).unwrap();
    let reference = typescript::reference(Path::new("bt"), "breaktest.config.ts");
    for heading in reference.lines().filter(|l| l.starts_with("## ")) {
        assert!(
            all.contains(heading)
                || heading.starts_with("## API declarations")
                || guide(None).unwrap().contains(heading),
            "{heading} unreachable"
        );
    }
    // Overloads come together; the name is matched exactly, then in any case.
    let hash = typescript::script_api(&json!({"name":"HASH"})).unwrap();
    assert_eq!(hash["declarations"].as_array().unwrap().len(), 2, "{hash}");
    assert!(
        hash["declarations"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("/** Hex, base64")
    );
    let partly = typescript::script_api(&json!({"name":"VU, Nope"})).unwrap();
    assert_eq!(partly["missing"], json!(["Nope"]));
    assert!(typescript::script_api(&json!({"name":"Nope"})).is_err());
    let native =
        typescript::script_api(&json!({"name":"Extract","module":"breaktest"})).unwrap_err();
    assert!(native.contains("No declaration"), "{native}");
    // Every declaration is a whole one: each starts with its comment or its keyword.
    let names: Value = typescript::script_api(&json!({})).unwrap();
    for (module, list) in names["names"].as_object().unwrap() {
        for name in list.as_array().unwrap() {
            let one = typescript::script_api(&json!({"name": name})).unwrap();
            for d in one["declarations"].as_array().unwrap() {
                let text = d["text"].as_str().unwrap().trim_start();
                assert!(
                    text.starts_with("/**")
                        || text.starts_with("//")
                        || text.contains(name.as_str().unwrap()),
                    "{module} {name}: {text}"
                );
            }
        }
    }
}
#[test]
fn the_examples_of_the_typescript_guide_check_clean() {
    let f = Fixture::new();
    let guide = typescript::reference(Path::new("bt"), "breaktest.config.ts");
    let blocks: Vec<&str> = guide
        .split("```ts\n")
        .skip(1)
        .map(|b| b.split("```").next().unwrap())
        .collect();
    fs::create_dir_all(f.path.join("flows")).unwrap();
    fs::create_dir_all(f.path.join("data")).unwrap();
    f.write("data/customers.csv", "user,password\ndemo,demo\n");
    f.write("breaktest.config.ts", blocks[0]);
    f.write("flows/checkout.ts", blocks[1]);
    let mut server = f.server();
    server.call("plan_open", &json!({"path":"."})).unwrap();
    let checked = server.call("plan_check", &json!({})).unwrap();
    assert_eq!(checked["ok"], true, "{checked}");
    // The browser flow's example, in a project of its own.
    let account = blocks
        .iter()
        .find(|b| b.starts_with("// flows/account.ts"))
        .unwrap();
    f.write("flows/account.ts", account);
    f.write(
        "breaktest.config.ts",
        "import { defineProject } from \"breaktest\";\nimport account from \"./flows/account\";\nexport default defineProject({ name: \"A\", profiles: { p: { default: true, http: { baseUrl: \"https://shop.example\" }, variables: { user: \"u\", password: \"p\" } } }, tests: { t: { duration: \"1m\", flows: [{ flow: account, loops: 1 }] } } });\n",
    );
    let checked = server.call("plan_check", &json!({})).unwrap();
    assert_eq!(checked["ok"], true, "{checked}");
}
#[cfg(unix)]
#[test]
fn typescript_validation_runs_the_project_on_disk_and_names_unsaved_files() {
    let f = Fixture::new();
    ts_project(&f);
    let root = f.path.canonicalize().unwrap();
    let exe = fake_engine(
        &f,
        &format!(
            r#"printf '%s|' "$@" > '{}'; pwd >> '{}'; printf '%s\n' '{{"type":"sample","kind":"request","name":"/api/products","ok":false,"status":200,"rec":"products","error":"status 200 is not 201"}}'"#,
            root.join("args.txt").display(),
            root.join("args.txt").display()
        ),
    );
    let snapshot = Arc::new(Mutex::new(
        json!({"path":root.join("breaktest.config.ts"),"file":root.join("flows/shop.ts"),"text":"typed, not saved","dirtyFiles":{},"validation":{"running":false}}),
    ));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker = fake_studio(&f, snapshot, requests.clone(), done.clone());
    // Started for the plan Studio has open: no plan_open needed.
    let mut server = Server::new(&f.path, exe, false)
        .unwrap()
        .for_plan(&root.join("breaktest.config.ts"))
        .unwrap();
    let started = server
        .call(
            "validate",
            &json!({"test":"smoke","params":{"BASE":"http://127.0.0.1:1"}}),
        )
        .unwrap();
    assert_eq!(started["started"], true, "{started}");
    assert_eq!(
        started["unsavedInStudio"],
        json!(["flows/shop.ts"]),
        "{started}"
    );
    let status = finished(&mut server);
    assert_eq!(
        status["errors"][0]["error"], "status 200 is not 201",
        "{status}"
    );
    let args = fs::read_to_string(root.join("args.txt")).unwrap();
    // The chat's validation never asks for the values of secrets in its events.
    assert!(!args.contains("--secret-inputs"), "{args}");
    assert_eq!(
        args,
        format!(
            "validate|{}|--events|--test|smoke|--param|BASE=http://127.0.0.1:1|{}\n",
            root.join("breaktest.config.ts").display(),
            root.display()
        )
    );
    assert!(
        !fs::read_dir(&root).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".bt-validate-")),
        "no temporary plan"
    );
    // The results reach Studio's validation panel.
    assert!(
        requests
            .lock()
            .unwrap()
            .iter()
            .any(|r| r["method"] == "validation")
    );
    drop(server);
    done.store(true, Ordering::Relaxed);
    worker.join().unwrap();
}
#[test]
fn init_agent_writes_the_typescript_guide_for_a_typescript_project() {
    let f = Fixture::new();
    ts_project(&f);
    let v = init_agent(&f.path, Path::new("/opt/bt")).unwrap();
    assert_eq!(
        v["mcp"]["mcpServers"]["breaktest"]["args"],
        json!(["mcp", "--root", f.path.canonicalize().unwrap()])
    );
    assert!(
        init_agent(&f.path, Path::new("/opt/bt")).is_err(),
        "nothing is overwritten"
    );
    let written = fs::read_to_string(f.path.join("AGENTS.md")).unwrap();
    assert!(
        written.contains("TypeScript project")
            && written.contains("/opt/bt validate breaktest.config.ts"),
        "{written}"
    );
    assert!(!written.contains("node_set"));
    assert_eq!(
        written,
        fs::read_to_string(f.path.join("CLAUDE.md")).unwrap()
    );
}
#[cfg(unix)]
#[test]
fn init_agent_rolls_back_if_a_later_path_is_occupied() {
    let f = Fixture::new();
    f.write("AGENTS.md", "team conventions");
    std::os::unix::fs::symlink("missing", f.path.join(".mcp.json")).unwrap();
    assert!(init_agent(&f.path, Path::new("/opt/bt")).is_err());
    assert!(!f.path.join("CLAUDE.md").exists());
    assert!(f.path.join(".mcp.json").is_symlink());
    assert_eq!(
        fs::read_to_string(f.path.join("AGENTS.md")).unwrap(),
        "team conventions"
    );
}

#[test]
fn init_agent_keeps_project_conventions_and_reports_only_new_files() {
    let f = Fixture::new();
    f.write(
        "AGENTS.md",
        "End each browser transaction with an observable completion check.",
    );
    let result = init_agent(&f.path, Path::new("/opt/bt")).unwrap();
    assert_eq!(result["created"], json!(["CLAUDE.md", ".mcp.json"]));
    assert_eq!(
        fs::read_to_string(f.path.join("AGENTS.md")).unwrap(),
        "End each browser transaction with an observable completion check."
    );
    assert!(
        fs::read_to_string(f.path.join("CLAUDE.md"))
            .unwrap()
            .contains("AGENTS.md")
    );
}
/// A validation started from chat reaches Studio's Results panel: through run_status, and also
/// when the agent reads the results only through response_search.
#[cfg(unix)]
#[test]
fn studio_receives_validation_output_also_through_response_search() {
    let f = Fixture::new();
    ts_project(&f);
    let root = f.path.canonicalize().unwrap();
    let config = root.join("breaktest.config.ts");
    let snapshot = Arc::new(Mutex::new(
        json!({"path":config,"file":config,"text":TS_CONFIG,"dirtyFiles":{},"validation":{"running":false}}),
    ));
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker = fake_studio(&f, snapshot, requests.clone(), done.clone());
    let exe = fake_engine(
        &f,
        r#"printf '%s\n' '{"type":"sample","name":"live validation","ok":true}'"#,
    );
    let mut server = Server::new(&f.path, exe, false).unwrap();
    let opened = server.call("plan_open", &json!({"path":"."})).unwrap();
    assert_eq!(opened["studio"], true, "{opened}");
    assert_eq!(
        server.call("validate", &json!({})).unwrap()["started"],
        true
    );
    finished(&mut server);
    let events = server.call("run_events", &json!({})).unwrap();
    assert_eq!(events["events"][0]["name"], "live validation", "{events}");
    let relayed = |requests: &Mutex<Vec<Value>>, check: &dyn Fn(&Value) -> bool| {
        requests
            .lock()
            .unwrap()
            .iter()
            .any(|r| r["method"] == "validation" && check(&r["params"]))
    };
    assert!(relayed(&requests, &|p| p["result"]["events"][0]["name"]
        == "live validation"));
    // Reading results through response_search alone also relays the finished run to Studio.
    requests.lock().unwrap().clear();
    let found = server
        .call("response_search", &json!({"query":"live validation"}))
        .unwrap();
    assert_eq!(found["matches"].as_array().unwrap().len(), 1, "{found}");
    assert!(relayed(&requests, &|p| p["result"]["state"] == "finished"));
    assert_eq!(
        fs::read_to_string(f.path.join("breaktest.config.ts")).unwrap(),
        TS_CONFIG
    );
    drop(server);
    done.store(true, Ordering::Relaxed);
    worker.join().unwrap();
}
/// A validation the user ran in Studio: the chat reads it with run_status and the drill-down
/// tools, fetching screenshot bytes only when it asks for the image.
#[cfg(unix)]
#[test]
fn the_validation_studio_shows_is_read_through_its_bridge() {
    let f = Fixture::new();
    ts_project(&f);
    let root = f.path.canonicalize().unwrap();
    let config = root.join("breaktest.config.ts");
    let snapshot = Arc::new(Mutex::new(
        json!({"path":config,"file":config,"text":TS_CONFIG,"dirtyFiles":{},
        "actions":{"screenshot":{"result":{"mimeType":"image/jpeg","base64":"/9j/"}}},
        "validation":{"running":false,"exitCode":1,"samples":[
            {"flow":"Shop"},
            {"type":"sample","kind":"request","name":"/api/products","ok":false,"status":500,"error":"status 500","url":"http://127.0.0.1:9/api/products","transaction":"Browse","transactionId":"t1","requestHeaders":"GET /api/products HTTP/1.1\nhost: x\n","responseHeaders":"HTTP/1.1 500\n","responseBody":"upstream timeout","flowName":"Shop"},
            {"type":"sample","kind":"transaction","name":"Browse","ok":false,"error":"Timeout 1000ms exceeded.","url":"http://127.0.0.1:9/","protocol":"browser","transactionId":"t1","flowName":"Shop",
             "page":{"title":"Sign in","text":"Sign in\nUser"},"screenshot":{"mimeType":"image/jpeg","width":1280,"height":720,"size":3,"sampleIndex":108,"run":3}}
        ],"diagnostics":[{"type":"diagnostic","severity":"error","name":"TypeScript flow","message":"TimeoutError: Timeout 1000ms exceeded.\n    at flows/shop.ts:4","flowName":"Shop","transactionId":"t1","transaction":"Browse"}],
        "logs":["10:00:00.000 [info] Starting the browser…","10:00:01.000 [error] TypeScript flow: TimeoutError: Timeout 1000ms exceeded.\n    at flows/shop.ts:4"]}}),
    ));
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker = fake_studio(&f, snapshot, requests, done.clone());
    let responses = rpc(
        &f,
        &[
            initialize(),
            initialized(),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"plan_open","arguments":{"path":"."}}}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"run_status","arguments":{}}}),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"run_log","arguments":{"level":"error","source":"studio"}}}),
            json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"run_events","arguments":{"transaction":"Browse"}}}),
            json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"run_event","arguments":{"index":1,"parts":["response"]}}}),
            json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"run_screenshot","arguments":{"source":"studio","run":3,"index":108}}}),
        ],
    );
    let result = |id: u64| -> Value {
        let reply = responses.iter().find(|r| r["id"] == id).unwrap();
        assert_eq!(reply["result"]["isError"], false, "{reply}");
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    let report = result(3);
    assert_eq!(report["source"], "studio", "{report}");
    assert_eq!(report["outcome"], "failed");
    let errors = report["errors"].as_array().unwrap();
    assert_eq!(errors[0]["kind"], "request");
    assert_eq!(errors[0]["status"], 500);
    assert_eq!(errors[0]["responseBody"]["text"], "upstream timeout");
    assert_eq!(errors[1]["kind"], "transaction");
    assert_eq!(errors[1]["page"]["title"], "Sign in");
    assert_eq!(errors[1]["location"]["file"], "flows/shop.ts");
    assert_eq!(
        errors[1]["location"]["code"],
        "await vu.get(\"/api/products\", { id: \"products\", check: { status: 200 } });"
    );
    assert_eq!(
        errors[1]["run_screenshot"],
        json!({"source":"studio","run":3,"index":108})
    );
    assert!(!report.to_string().contains("/9j/"));
    let image = &responses.iter().find(|r| r["id"] == 7).unwrap()["result"];
    assert_eq!(
        image,
        &json!({"isError":false,"content":[{"type":"image","mimeType":"image/jpeg","data":"/9j/"}]})
    );
    let log = result(4);
    assert_eq!(log["lines"].as_array().unwrap().len(), 1, "{log}");
    assert!(
        log["lines"][0]["line"]
            .as_str()
            .unwrap()
            .contains("flows/shop.ts:4")
    );
    let waterfall = result(5);
    assert!(
        waterfall["transactions"][0]["lines"][0]
            .as_str()
            .unwrap()
            .contains("500 GET"),
        "{waterfall}"
    );
    assert_eq!(result(6)["responseBody"]["text"], "upstream timeout");
    done.store(true, Ordering::Relaxed);
    worker.join().unwrap();
}
#[cfg(unix)]
#[test]
fn the_studio_tools_ask_studio_over_its_bridge_for_this_project() {
    let f = Fixture::new();
    ts_project(&f);
    let mut server = f.server();
    server.call("plan_open", &json!({"path":"."})).unwrap();
    // No Studio has published the project.
    assert_eq!(
        server.call("studio_open", &json!({"flow":"shop"})),
        Err("Studio is not open on this project".into())
    );
    let config = f.path.canonicalize().unwrap().join("breaktest.config.ts");
    let snapshot = Arc::new(Mutex::new(
        json!({"path":config,"file":config,"text":TS_CONFIG,"dirtyFiles":{},
        "validation":{"running":false,"samples":[],"logs":[]},
        "actions":{"save_http":{"error":"A validation is running in Studio: save it once it has finished"}}}),
    ));
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker = fake_studio(&f, snapshot.clone(), requests.clone(), done.clone());
    // Each tool is one action of its kind, for the project this server has open.
    let opened = server
        .call("studio_open", &json!({"file":"flows/shop.ts","line":3}))
        .unwrap();
    assert_eq!(opened["kind"], "open", "{opened}");
    assert_eq!(
        opened["params"],
        json!({"path":config,"kind":"open","file":"flows/shop.ts","line":3})
    );
    let started = server
        .call("studio_validate", &json!({"flow":"shop","headed":true}))
        .unwrap();
    assert_eq!(started["kind"], "validate");
    assert_eq!(started["params"]["headed"], true);
    // Studio's error is the tool's error, as Studio says it.
    assert_eq!(
        server.call("studio_save_http", &json!({"preview":true})),
        Err("A validation is running in Studio: save it once it has finished".into())
    );
    let last = requests.lock().unwrap().last().unwrap().clone();
    assert_eq!(last["method"], "action");
    assert_eq!(last["token"], "test");
    assert_eq!(last["params"]["kind"], "save_http");
    // What Studio shows is an action without parameters, its answer passed on as it is.
    let viewed = server.call("studio_view", &json!({})).unwrap();
    assert_eq!(viewed["kind"], "view", "{viewed}");
    assert_eq!(viewed["params"], json!({"path":config,"kind":"view"}));
    // Saved runs are opened by id, two side by side by their ids.
    let opened = server
        .call("studio_open", &json!({"compare":["bt-a","bt-b"]}))
        .unwrap();
    assert_eq!(opened["params"]["compare"], json!(["bt-a", "bt-b"]));
    // A Studio that does not answer in time is said to.
    snapshot.lock().unwrap()["actions"]["open"] = json!({"sleepMs":600,"result":{}});
    server.studio_timeout = Some(Duration::from_millis(100));
    let late = server
        .call("studio_open", &json!({"test":"smoke"}))
        .unwrap_err();
    assert!(late.contains("Studio did not answer"), "{late}");
    done.store(true, Ordering::Relaxed);
    worker.join().unwrap();
}
#[cfg(unix)]
#[test]
fn studio_validate_waits_for_its_run_and_the_reading_tools_read_it() {
    let f = Fixture::new();
    ts_project(&f);
    let config = f.path.canonicalize().unwrap().join("breaktest.config.ts");
    let snapshot = Arc::new(Mutex::new(
        json!({"path":config,"file":config,"text":TS_CONFIG,"dirtyFiles":{},
        "validation":{"running":true,"run":3,"samples":[{"flow":"Shop"}],"logs":["10:00:00.000 [info] Starting validation"]},
        "actions":{"validate":{"result":{"started":true,"run":3}}}}),
    ));
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker = fake_studio(&f, snapshot.clone(), requests.clone(), done.clone());
    let mut server = f.server();
    server.call("plan_open", &json!({"path":"."})).unwrap();
    // Studio finishes the run a moment later.
    let finishing = snapshot.clone();
    let finisher = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        let mut s = finishing.lock().unwrap();
        s["validation"]["running"] = json!(false);
        s["validation"]["exitCode"] = json!(0);
        s["validation"]["samples"] = json!([{"flow":"Shop"},{"type":"sample","kind":"request","name":"/api/products","ok":true,"status":200,"url":"http://127.0.0.1:9/api/products","flowName":"Shop"}]);
    });
    let report = server
        .call("studio_validate", &json!({"flow":"shop","wait":true}))
        .unwrap();
    finisher.join().unwrap();
    assert_eq!(report["run"], 3, "{report}");
    assert_eq!(report["source"], "studio");
    assert_eq!(report["state"], "finished", "{report}");
    assert_eq!(report["outcome"], "passed", "{report}");
    // `wait` is the tool's own: Studio is not asked for it.
    let asked = requests
        .lock()
        .unwrap()
        .iter()
        .find(|r| r["method"] == "action")
        .unwrap()
        .clone();
    assert_eq!(asked["params"]["flow"], "shop");
    assert!(asked["params"].get("wait").is_none(), "{asked}");
    // The reading tools read Studio's validation now.
    assert_eq!(
        server.call("run_status", &json!({})).unwrap()["source"],
        "studio"
    );
    done.store(true, Ordering::Relaxed);
    worker.join().unwrap();
}

#[test]
fn studio_run_stop_and_view_wait_have_their_schemas() {
    let tools = tools_list(false);
    let schema =
        |name: &str| tools.iter().find(|t| t["name"] == name).unwrap()["inputSchema"].clone();
    let run = schema("studio_run");
    assert!(
        validate_arguments(&run, &json!({"test":"smoke","name":"n","description":"d"})).is_ok()
    );
    assert_eq!(
        validate_arguments(&run, &json!({"name":"n"})),
        Err("Missing argument: test".into())
    );
    assert!(validate_arguments(&run, &json!({"test":1})).is_err());
    assert!(validate_arguments(&schema("studio_stop"), &json!({"force":true})).is_ok());
    assert!(validate_arguments(&schema("studio_stop"), &json!({"force":"yes"})).is_err());
    let view = schema("studio_view");
    assert!(validate_arguments(&view, &json!({"wait":1})).is_ok());
    assert!(validate_arguments(&view, &json!({"wait":50})).is_ok());
    assert!(validate_arguments(&view, &json!({"wait":0})).is_err());
    assert!(validate_arguments(&view, &json!({"wait":51})).is_err());
}
#[cfg(unix)]
#[test]
fn studio_run_and_stop_pass_their_arguments_and_view_waits_for_a_load_run() {
    let f = Fixture::new();
    ts_project(&f);
    let mut server = f.server();
    server.call("plan_open", &json!({"path":"."})).unwrap();
    let config = f.path.canonicalize().unwrap().join("breaktest.config.ts");
    let snapshot = Arc::new(Mutex::new(
        json!({"path":config,"file":config,"text":TS_CONFIG,"dirtyFiles":{},
        "validation":{"running":false,"samples":[],"logs":[]},
        "view":{"tab":"design"},"actions":{}}),
    ));
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker = fake_studio(&f, snapshot.clone(), requests.clone(), done.clone());
    let started = server
        .call(
            "studio_run",
            &json!({"test":"smoke","name":"Baseline","description":"before the fix"}),
        )
        .unwrap();
    assert_eq!(started["kind"], "run", "{started}");
    assert_eq!(
        started["params"],
        json!({"path":config,"kind":"run","test":"smoke","name":"Baseline","description":"before the fix"})
    );
    let stopped = server.call("studio_stop", &json!({"force":true})).unwrap();
    assert_eq!(stopped["kind"], "stop");
    assert_eq!(stopped["params"]["force"], true);
    let stopped = server.call("studio_stop", &json!({})).unwrap();
    assert!(stopped["params"].get("force").is_none(), "{stopped}");
    // No load run: view answers at once and does not forward `wait`.
    let before = Instant::now();
    let viewed = server.call("studio_view", &json!({"wait":30})).unwrap();
    assert!(before.elapsed() < Duration::from_secs(2));
    assert_eq!(viewed["params"], json!({"path":config,"kind":"view"}));
    snapshot.lock().unwrap()["view"] = json!({"tab":"run","run":{"state":"setup"}});
    let before = Instant::now();
    server.call("studio_view", &json!({"wait":30})).unwrap();
    assert!(before.elapsed() < Duration::from_secs(2));
    // A run that is going is waited for until it has ended.
    snapshot.lock().unwrap()["view"] = json!({"tab":"run","run":{"state":"running"}});
    let finishing = snapshot.clone();
    let finisher = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1300));
        finishing.lock().unwrap()["view"]["run"]["state"] = json!("finished");
    });
    let before = Instant::now();
    let viewed = server.call("studio_view", &json!({"wait":30})).unwrap();
    finisher.join().unwrap();
    assert!(before.elapsed() >= Duration::from_secs(1), "did not wait");
    assert!(before.elapsed() < Duration::from_secs(10));
    assert!(viewed["params"].get("wait").is_none(), "{viewed}");
    // And for at most `wait` seconds when it does not end.
    snapshot.lock().unwrap()["view"]["run"]["state"] = json!("stopping");
    let before = Instant::now();
    server.call("studio_view", &json!({"wait":1})).unwrap();
    assert!(before.elapsed() >= Duration::from_millis(900));
    assert!(before.elapsed() < Duration::from_secs(4));
    done.store(true, Ordering::Relaxed);
    worker.join().unwrap();
}

#[test]
fn studio_open_takes_a_saved_run_two_to_compare_or_a_tab() {
    let tools = tools_list(false);
    let schema = &tools.iter().find(|t| t["name"] == "studio_open").unwrap()["inputSchema"];
    assert!(validate_arguments(schema, &json!({"run":"bt-1"})).is_ok());
    assert!(validate_arguments(schema, &json!({"compare":["bt-1","bt-2"]})).is_ok());
    assert!(validate_arguments(schema, &json!({"section":"results"})).is_ok());
    assert_eq!(
        validate_arguments(schema, &json!({"compare":["bt-1"]})),
        Err("compare: Expected exactly 2 items".into())
    );
    assert_eq!(
        validate_arguments(schema, &json!({"compare":["bt-1","bt-2","bt-3"]})),
        Err("compare: Expected exactly 2 items".into())
    );
    assert!(validate_arguments(schema, &json!({"compare":["bt-1",2]})).is_err());
    assert!(validate_arguments(schema, &json!({"run":7})).is_err());
    // Seconds may be fractional; a negative one is refused.
    let show = &tools.iter().find(|t| t["name"] == "result_show").unwrap()["inputSchema"];
    assert!(validate_arguments(show, &json!({"id":"bt-1","from":12.5,"to":30})).is_ok());
    assert!(validate_arguments(show, &json!({"id":"bt-1","from":-1})).is_err());
    assert_eq!(
        validate_arguments(show, &json!({})),
        Err("Missing argument: id".into())
    );
    // The saved-run tools say they read saved load runs, not validations.
    for name in [
        "results_list",
        "result_show",
        "result_chart",
        "result_errors",
        "result_log",
        "result_notes",
        "result_summary",
        "result_summary_append",
    ] {
        let tool = tools.iter().find(|t| t["name"] == name).unwrap();
        assert!(
            tool["description"]
                .as_str()
                .unwrap()
                .contains("saved load run"),
            "{name}"
        );
    }
}

/// A sealed saved run in `results/` of the fixture's project: one transaction with two requests
/// over two seconds, one of them failing, and a log; its id.
fn saved_run(f: &Fixture) -> String {
    use std::time::{Duration, SystemTime};
    let root = bt_results::directory(&f.path.join("breaktest.config.ts"));
    let mut config = bt_writer_db::Config {
        url: String::new(),
        local: None,
        run_id: String::new(),
        token: String::new(),
        location: "test".into(),
        node_name: "test".into(),
        error_details: true,
        response_bodies: false,
        queue_bytes: bt_writer_db::DEFAULT_QUEUE_BYTES,
    };
    let run =
        bt_results::Run::start(root.clone(), "load", "Baseline", "First try", &mut config).unwrap();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let writer = bt_writer_db::Writer::start(config.clone(), 1, stop).unwrap();
    let mut rows = bt_writer_db::Rows::new(&config);
    let now = SystemTime::now();
    for (i, (name, ok, code)) in [
        ("Home", true, "200"),
        ("Cart", false, "500"),
        ("Home", true, "200"),
    ]
    .into_iter()
    .enumerate()
    {
        rows.request(
            &bt_writer_db::RequestRow {
                end: now + Duration::from_millis(400 * i as u64),
                transaction: Some("Shop"),
                name,
                ok,
                sent: 10,
                received: 20,
                code,
                connect: None,
                latency: Duration::from_millis(5),
                elapsed: Duration::from_millis(12 + 10 * i as u64),
            },
            (!ok).then_some(&bt_writer_db::ErrorDetail {
                url: "http://shop.test/cart",
                assertions: "",
                message: "Internal Server Error",
                request_headers: "GET /cart HTTP/1.1",
                response_headers: "HTTP/1.1 500",
                response_body: Some("upstream down"),
                request_body: None,
                protocol: "http/1.1",
                screenshot: None,
            }),
        );
    }
    writer
        .sender()
        .send(bt_writer_db::Message::Rows {
            worker: 0,
            chunk: rows.take(),
            last: true,
        })
        .unwrap();
    writer.finish().unwrap();
    let id = run.id().to_owned();
    // The run's log, as the engine writes it: compressed lines of `time message`.
    let log = fs::File::create(run.directory().join("run-log.zst")).unwrap();
    let mut log = bt_results_log(log);
    log.write_all(b"10:00:00.000 started 1 user\n10:00:01.000 error: Cart failed\n")
        .unwrap();
    drop(log);
    let outcome = bt_results::Outcome {
        fields: vec![
            ("seconds", json!(2.0)),
            ("maxVus", json!(1)),
            (
                "thresholds",
                json!([{"scope":"request","metric":"errorRate","condition":"lessThan","limit":0.01,"observed":0.3333,"passed":false}]),
            ),
        ],
        delivered: Ok(()),
        failed: false,
        thresholds_failed: true,
    };
    run.finish(&Ok(outcome), false).unwrap();
    id
}
/// A zstd stream, as the run log is written (bt-results reads it back).
fn bt_results_log(file: fs::File) -> impl Write {
    zstd::Encoder::new(file, 1).unwrap().auto_finish()
}
#[test]
fn saved_summary_preserves_manual_text_and_rejects_stale_edits() {
    let f = Fixture::new();
    ts_project(&f);
    let mut server = f.server();
    server.call("plan_open", &json!({"path":"."})).unwrap();
    let id = saved_run(&f);
    let root = bt_results::directory(&f.path.join("breaktest.config.ts"));
    let manual = |previous: &str, markdown: &str| {
        bt_results::edit(
            &root,
            bt_results::Edit::Summary {
                id: id.clone(),
                previous: previous.into(),
                markdown: markdown.into(),
            },
        )
    };
    let args = json!({"id": id});
    assert_eq!(
        server.call("result_summary", &args).unwrap()["markdown"],
        ""
    );
    manual("", "# Baseline").unwrap();
    server
        .call(
            "result_summary_append",
            &json!({"id":id,"markdown":"**One** error"}),
        )
        .unwrap();
    assert!(manual("# Baseline", "stale").is_err());
    let combined = "# Baseline\n\n**One** error";
    assert_eq!(
        server.call("result_summary", &args).unwrap()["markdown"],
        combined
    );
    assert!(
        server
            .call("result_summary_append", &json!({"id":id,"markdown":"  "}))
            .is_err()
    );
    let long = format!("{}…end", "x".repeat(19_999));
    manual(combined, &long).unwrap();
    let first = server.call("result_summary", &args).unwrap();
    let last = server
        .call("result_summary", &json!({"id":id,"from":first["next"]}))
        .unwrap();
    assert_eq!(last["markdown"], "…end");
    assert!(last["next"].is_null());
    manual(&long, "").unwrap();
    assert_eq!(bt_results::summary_markdown(&root, &id).unwrap(), "");
}

#[test]
fn saved_load_runs_are_read_from_the_projects_results() {
    let f = Fixture::new();
    ts_project(&f);
    let mut server = f.server();
    // Without a project there is no results folder to read.
    assert_eq!(
        server.call("results_list", &json!({})),
        Err("Call plan_open first".into())
    );
    server.call("plan_open", &json!({"path":"."})).unwrap();
    let empty = server.call("results_list", &json!({})).unwrap();
    assert_eq!(empty["total"], 0, "{empty}");
    let id = saved_run(&f);
    let list = server.call("results_list", &json!({})).unwrap();
    let run = &list["runs"][0];
    assert_eq!(run["id"], id.as_str(), "{list}");
    assert_eq!(run["name"], "Baseline");
    assert_eq!(run["test"], "load");
    assert_eq!(run["requests"]["count"], 3, "{list}");
    assert_eq!(run["requests"]["errors"], 1);
    assert_eq!(run["failedThresholds"][0]["observed"], 0.33);
    assert!(run["started"].as_str().unwrap().ends_with('Z'));
    assert_eq!(
        server
            .call("results_list", &json!({"test":"other"}))
            .unwrap()["total"],
        0
    );
    // An unknown id names the runs there are.
    let unknown = server
        .call("result_show", &json!({"id":"bt-nope"}))
        .unwrap_err();
    assert!(
        unknown.contains(&id) && unknown.contains("results_list"),
        "{unknown}"
    );
    let show = server.call("result_show", &json!({"id":id})).unwrap();
    assert_eq!(show["columns"][0], "name", "{show}");
    let requests = show["requests"].as_array().unwrap();
    let cart = requests.iter().find(|r| r[0] == "Cart").unwrap();
    assert_eq!(
        (cart[1].clone(), cart[2].clone(), cart[3].clone()),
        (json!("Shop"), json!(1), json!(1)),
        "{show}"
    );
    assert_eq!(show["run"]["thresholds"][0]["passed"], false);
    let window = server
        .call("result_show", &json!({"id":id,"from":0,"to":60}))
        .unwrap();
    assert_eq!(window["window"]["from"], 0.0, "{window}");
    assert!(
        !window["requests"].as_array().unwrap().is_empty(),
        "{window}"
    );
    let chart = server.call("result_chart", &json!({"id":id})).unwrap();
    assert_eq!(chart["intervalSeconds"], 1.0, "{chart}");
    let intervals = chart["intervals"].as_array().unwrap();
    assert!(!intervals.is_empty() && intervals.len() <= 61, "{chart}");
    let total: f64 = intervals.iter().map(|r| r[2].as_f64().unwrap()).sum();
    assert!(total > 0., "{chart}");
    let cart = server
        .call("result_chart", &json!({"id":id,"series":"Shop / Cart"}))
        .unwrap();
    let errors: f64 = cart["intervals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r[9].as_f64().unwrap())
        .sum();
    assert_eq!(errors, 1.0, "{cart}");
    let missing = server
        .call("result_chart", &json!({"id":id,"series":"Checkout"}))
        .unwrap_err();
    assert!(missing.contains("Shop / Cart"), "{missing}");
    let failures = server.call("result_errors", &json!({"id":id})).unwrap();
    assert_eq!(failures["byType"][0]["count"], 1, "{failures}");
    assert_eq!(failures["byType"][0]["type"], "HTTP 500", "{failures}");
    assert_eq!(failures["latest"][0]["name"], "Cart", "{failures}");
    assert_eq!(failures["latest"][0]["url"], "http://shop.test/cart");
    assert_eq!(failures["latest"][0]["status"], 500);
    assert_eq!(failures["latestGrouped"][0]["count"], 1);
    let log = server
        .call("result_log", &json!({"id":id,"level":"error"}))
        .unwrap();
    assert_eq!(
        log["lines"],
        json!(["10:00:01.000 error: Cart failed"]),
        "{log}"
    );
    assert_eq!(log["next"], Value::Null);
    let notes = server.call("result_notes", &json!({"id":id})).unwrap();
    assert_eq!(notes["count"], 0, "{notes}");
    // A note pinned to a graph, as Studio stores it.
    let started = bt_results::record(&f.path.join("results"), &id)
        .unwrap()
        .started_ms()
        .unwrap();
    let pin: bt_results::Edit = serde_json::from_value(json!({"action":"addAnnotation","id":id,"graph":"responseTimes",
        "annotation":{"id":"n1","text":"Cart starts failing","timestamp":saved::iso(started + 1000).replace('Z', ".500Z"),"value":42.0,"yAxisIndex":0}}))
    .unwrap();
    bt_results::edit(&f.path.join("results"), pin).unwrap();
    let notes = server.call("result_notes", &json!({"id":id})).unwrap();
    let note = &notes["graphs"][0];
    assert_eq!(note["graph"], "responseTimes", "{notes}");
    assert_eq!(note["notes"][0]["text"], "Cart starts failing");
    assert_eq!(note["notes"][0]["value"], 42.0);
    let at = note["notes"][0]["seconds"].as_f64().unwrap();
    assert!((0.4..1.6).contains(&at), "{notes}");
}

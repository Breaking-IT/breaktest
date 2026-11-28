//! Browser flows against an in-process stand-in for a Playwright browser server: no browser
//! runs. The stand-in answers `initialize`, `newContext` and `newPage` with what a real
//! Playwright 1.58.2 server sent (`browser/playwright-1.58.2.json`), acknowledges
//! `waitForEventInfo`, answers `screenshot` with a small image after [`SHOT_DELAY`] and a
//! `click` on `#fail` with a timeout error, and never answers anything else, so a call such
//! as `goto` stays pending.

use bt_engine::{EngineError, Options, Summary};
use futures_util::SinkExt;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const RECORDED: &str = include_str!("browser/playwright-1.58.2.json");

/// What the stand-in saw: each connection's `User-Agent`, and every message, in order.
#[derive(Default)]
struct Seen {
    agents: Vec<String>,
    messages: Vec<Value>,
}

struct Server {
    url: String,
    seen: Arc<Mutex<Seen>>,
}

impl Server {
    fn methods(&self, method: &str) -> Vec<Value> {
        let seen = self.seen.lock().unwrap();
        seen.messages
            .iter()
            .filter(|m| m["method"] == method)
            .cloned()
            .collect()
    }
}

/// A flow body that makes one navigation and one action the stand-in never answers, then
/// stops the iteration: the stand-in sees the timeouts the calls carry.
const CALLS: &str = r#"
    const page = await vu.page();
    await vu.parallel([
        () => page.goto("http://127.0.0.1:9/never"),
        () => page.click("a"),
        async () => { await vu.sleep("100ms"); vu.stop("iteration"); },
    ]);
"#;

/// The `timeout` parameter of each `method` message the stand-in saw.
fn timeouts(server: &Server, method: &str) -> Vec<Value> {
    server
        .methods(method)
        .iter()
        .map(|m| m["params"]["timeout"].clone())
        .collect()
}

/// Reads an HTTP upgrade request; its `Sec-WebSocket-Key` and `User-Agent`.
async fn handshake(stream: &mut tokio::net::TcpStream) -> Option<(String, String)> {
    let mut request = Vec::new();
    let mut buffer = [0u8; 1024];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        let read = stream.read(&mut buffer).await.ok()?;
        if read == 0 {
            return None;
        }
        request.extend_from_slice(&buffer[..read]);
    }
    let text = String::from_utf8_lossy(&request);
    let header = |name: &str| {
        text.lines()
            .find_map(|line| {
                let (key, value) = line.split_once(':')?;
                key.eq_ignore_ascii_case(name)
                    .then(|| value.trim().to_owned())
            })
            .unwrap_or_default()
    };
    Some((header("sec-websocket-key"), header("user-agent")))
}

fn accept(key: &str) -> String {
    use base64::Engine;
    use sha1::Digest;
    let digest = sha1::Sha1::digest(format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11"));
    base64::engine::general_purpose::STANDARD.encode(digest)
}

/// The stand-in's CDP: `newCDPSession` makes a session, its `send` answers `getFrameTree`
/// (main frame `MAIN`), `getResponseBody` (the text `body of <requestId>`) and anything else
/// with `{}`, and `page.evaluate("emit:[[method, params], …]")` sends those events on the
/// session, in order, before it answers. Other messages: `None`.
fn cdp(message: &Value, session: &mut Option<String>) -> Option<Vec<Value>> {
    let id = message["id"].clone();
    match message["method"].as_str()? {
        "newCDPSession" => {
            let guid = format!("cdp-session@{}", rand_guid());
            *session = Some(guid.clone());
            Some(vec![
                json!({"guid": message["guid"], "method": "__create__",
                    "params": {"type": "CDPSession", "initializer": {}, "guid": guid}}),
                json!({"id": id, "result": {"session": {"guid": guid}}}),
            ])
        }
        "send" => {
            let params = &message["params"];
            let result = match params["method"].as_str()? {
                "Page.getFrameTree" => json!({"frameTree": {"frame": {"id": "MAIN"}}}),
                "Network.getResponseBody" => json!({
                    "body": format!("body of {}", params["params"]["requestId"].as_str().unwrap_or("")),
                    "base64Encoded": false,
                }),
                _ => json!({}),
            };
            Some(vec![json!({"id": id, "result": {"result": result}})])
        }
        "evaluateExpression" => {
            let expression = message["params"]["expression"].as_str()?;
            let events: Vec<Value> = expression
                .strip_prefix("emit:")
                .and_then(|events| serde_json::from_str(events).ok())
                .unwrap_or_default();
            let mut replies: Vec<Value> = events
                .iter()
                .filter(|_| session.is_some())
                .map(|e| {
                    json!({"guid": session.as_deref().unwrap_or(""), "method": "event",
                    "params": {"method": e[0], "params": e[1]}})
                })
                .collect();
            replies.push(json!({"id": id, "result": {"value": {"v": "undefined"}}}));
            Some(replies)
        }
        _ => None,
    }
}

/// How long the stand-in takes to answer `screenshot`.
const SHOT_DELAY: std::time::Duration = std::time::Duration::from_millis(300);

/// The start of an 800×600 image of `kind` (`png` or `jpeg`), as far as its size is read.
fn image(kind: &str) -> Vec<u8> {
    if kind == "jpeg" {
        // SOI, an APP0 segment, then SOF0 with height 600 and width 800, and EOI.
        return vec![
            0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0, 0xff, 0xc0, 0, 11, 8, 0x02, 0x58, 0x03, 0x20, 1, 1,
            0x11, 0, 0xff, 0xd9,
        ];
    }
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend_from_slice(&800u32.to_be_bytes());
    png.extend_from_slice(&600u32.to_be_bytes());
    png
}

/// The stand-in's answers that are not recorded ones: a screenshot, and a failing click whose
/// message and call log carry ANSI colour codes, as Playwright's do.
async fn answer(message: &Value) -> Option<Vec<Value>> {
    use base64::Engine;
    let id = message["id"].clone();
    match message["method"].as_str()? {
        "screenshot" => {
            tokio::time::sleep(SHOT_DELAY).await;
            let kind = message["params"]["type"].as_str().unwrap_or("png");
            let binary = base64::engine::general_purpose::STANDARD.encode(image(kind));
            Some(vec![json!({"id": id, "result": {"binary": binary}})])
        }
        "click" if message["params"]["selector"] == "#fail" => Some(vec![json!({
            "id": id,
            "error": {"error": {
                "name": "TimeoutError",
                "message": "Timeout 1000ms exceeded.\u{1b}[31m!\u{1b}[39m",
                "stack": "TimeoutError: Timeout 1000ms exceeded.\n    at click",
            }},
            "log": ["waiting for locator('#fail')"],
        })]),
        _ => None,
    }
}

fn rand_guid() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The stand-in. With `refusal`, it answers every upgrade with that response instead.
fn server(refusal: Option<&'static str>) -> Server {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let log = seen.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                tx.send(listener.local_addr().unwrap()).unwrap();
                let recorded: Vec<Value> = serde_json::from_str(RECORDED).unwrap();
                loop {
                    let (mut stream, _) = listener.accept().await.unwrap();
                    let log = log.clone();
                    let recorded = recorded.clone();
                    tokio::spawn(async move {
                        let Some((key, agent)) = handshake(&mut stream).await else {
                            return;
                        };
                        log.lock().unwrap().agents.push(agent);
                        if let Some(refusal) = refusal {
                            let _ = stream.write_all(refusal.as_bytes()).await;
                            return;
                        }
                        let response = format!(
                            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
                            accept(&key)
                        );
                        if stream.write_all(response.as_bytes()).await.is_err() {
                            return;
                        }
                        let mut ws = yawc::WebSocket::from_stream(
                            stream,
                            yawc::Role::Server,
                            yawc::Options::default(),
                        )
                        .unwrap();
                        // The CDP session of the page, once the glue asked for one.
                        let mut session = None::<String>;
                        while let Ok(frame) = ws.next_frame().await {
                            match frame.opcode() {
                                yawc::OpCode::Text => {}
                                yawc::OpCode::Close => return,
                                _ => continue,
                            }
                            let message: Value = serde_json::from_slice(frame.payload()).unwrap();
                            log.lock().unwrap().messages.push(message.clone());
                            let id = message["id"].clone();
                            let method = message["method"].as_str().unwrap_or_default();
                            let answered = match cdp(&message, &mut session) {
                                Some(replies) => Some(replies),
                                None => answer(&message).await,
                            };
                            let replies: Vec<Value> = match answered {
                                Some(replies) => replies,
                                None => match recorded
                                .iter()
                                .find(|step| step["method"] == method)
                            {
                                Some(step) => {
                                    let mut replies = step["replies"].as_array().unwrap().clone();
                                    replies.last_mut().unwrap()["id"] = id;
                                    replies
                                }
                                None if method == "waitForEventInfo" => vec![json!({"id": id})],
                                None => continue,
                            },
                            };
                            for reply in replies {
                                if ws.send(yawc::Frame::text(reply.to_string())).await.is_err() {
                                    return;
                                }
                            }
                        }
                    });
                }
            });
    });
    Server {
        url: format!("ws://{}/playwright", rx.recv().unwrap()),
        seen,
    }
}

/// The plan of one browser flow `main` running `body` as its iteration; `workload` is its
/// entry in test `test`.
fn plan(
    dir: &bt_test_support::TestDir,
    body: &str,
    flow: Value,
    workload: Value,
) -> bt_plan::load::Loaded {
    plan_with(dir, body, flow, workload, Value::Null)
}

/// As [`plan`], under `profiles` (an object, or null for none).
fn plan_with(
    dir: &bt_test_support::TestDir,
    body: &str,
    flow: Value,
    workload: Value,
    profiles: Value,
) -> bt_plan::load::Loaded {
    let mut main = bt_plan::json::script_flow(&bt_plan::json::flow_script(body));
    for (key, value) in flow.as_object().unwrap() {
        main[key] = value.clone();
    }
    let mut plan = json!({
        "version": 3,
        "name": "Browser flows",
        "flows": {"main": main},
        "tests": {"test": {"duration": "1m", "flows": [workload]}},
    });
    if !profiles.is_null() {
        plan["profiles"] = profiles;
    }
    bt_plan::from_json(&dir.join("plan.json"), &plan)
}

fn run(loaded: &bt_plan::load::Loaded, options: Options) -> Result<Summary, EngineError> {
    bt_engine::run(
        Arc::new(bt_engine::compile(loaded).unwrap()),
        &options.test("test").workers(1).quiet(true),
    )
}

fn reasons(s: &Summary) -> Vec<String> {
    s.entries
        .iter()
        .flat_map(|((_, name), stats)| stats.reasons.keys().map(move |r| format!("{name}: {r}")))
        .collect()
}

fn assert_clean(s: &Summary) {
    assert_eq!(s.errors(), 0, "{:#?}", reasons(s));
    assert_eq!(s.script_errors, 0, "script failures");
}

fn count(s: &Summary, name: &str) -> u64 {
    s.entries
        .iter()
        .filter(|((_, n), _)| n == name)
        .map(|(_, stats)| stats.count)
        .sum()
}

#[test]
fn each_user_gets_one_context_and_page_over_its_own_connection() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-page");
    let loaded = plan(
        &dir,
        r#"
        // The client's timers and clock are its own, not globals of the flow.
        for (const name of ["setTimeout", "clearTimeout", "performance", "__btPlaywrightClient"])
            if (typeof globalThis[name] !== "undefined") throw new Error(name + " is visible to the flow");
        await vu.transaction("open", async () => {
            const [page, again] = await vu.parallel([() => vu.page(), () => vu.page()]);
            if (page !== again) throw new Error("parallel branches got other pages");
            if (await vu.page() !== page) throw new Error("vu.page() gave another page");
            const context = await vu.browserContext();
            if (page.context() !== context) throw new Error("vu.browserContext() is not the page's context");
            const browser = await vu.browser();
            if (context.browser() !== browser) throw new Error("vu.browser() is not the context's browser");
        });
        "#,
        json!({"browser": true}),
        json!({"flow": "main", "stages": [{"users": 2}], "loops": 1}),
    );
    let summary = run(
        &loaded,
        Options::new().browser_endpoint(&server.url).insecure(true),
    )
    .unwrap();
    assert_clean(&summary);
    assert_eq!(count(&summary, "open"), 2);
    // The probe and two users, each with the version bt speaks.
    let agents = server.seen.lock().unwrap().agents.clone();
    assert_eq!(agents.len(), 3, "{agents:?}");
    assert!(
        agents.iter().all(|a| a.starts_with("Playwright/1.58.2")),
        "{agents:?}"
    );
    let contexts = server.methods("newContext");
    assert_eq!(contexts.len(), 2);
    // `--insecure` reaches the context.
    assert!(
        contexts
            .iter()
            .all(|c| c["params"]["ignoreHTTPSErrors"] == true)
    );
    assert_eq!(server.methods("newPage").len(), 2);
}

#[test]
fn background_branches_cannot_use_the_browser() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-background");
    let loaded = plan(
        &dir,
        r#"
        let seen = [];
        const handle = await vu.background({key: "pages"}, async child => {
            for (const call of [() => child.page(), () => vu.page(), () => child.browser()]) {
                try { await call(); seen.push("no error"); } catch (e) { seen.push(e.name + ": " + e.message); }
            }
        });
        await handle.join();
        for (const error of seen)
            if (!/^TypeError: vu\.(page|browser)\(\) is not available in vu\.background/.test(error))
                throw new Error(seen.join(" | "));
        "#,
        json!({"browser": true}),
        json!({"flow": "main", "loops": 1}),
    );
    let summary = run(&loaded, Options::new().browser_endpoint(&server.url)).unwrap();
    assert_clean(&summary);
    assert!(server.methods("newContext").is_empty());
}

/// A Playwright timer of one iteration does not fire in the next: a `waitForEvent` timeout
/// that is due after its scope closed never settles it.
#[test]
fn timers_end_with_their_scope() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-timers");
    let loaded = plan(
        &dir,
        r#"
        const page = await vu.page();
        if (vu.iteration === 0) {
            // Within the scope the timer fires: one "after" report.
            await page.waitForEvent("popup", {timeout: 50}).catch(() => {});
            // Left running when the iteration ends.
            vu.state.left = page.waitForEvent("popup", {timeout: 300}).then(() => "popup", () => "timed out");
        } else {
            await vu.sleep("800ms");
            const outcome = await Promise.race([vu.state.left, Promise.resolve("pending")]);
            if (outcome !== "pending") throw new Error("the earlier iteration's timer fired: " + outcome);
        }
        "#,
        json!({"browser": true, "newUserEachIteration": false}),
        json!({"flow": "main", "loops": 2}),
    );
    let summary = run(&loaded, Options::new().browser_endpoint(&server.url)).unwrap();
    assert_clean(&summary);
    let phases: Vec<String> = server
        .methods("waitForEventInfo")
        .iter()
        .map(|m| m["params"]["info"]["phase"].as_str().unwrap().to_owned())
        .collect();
    let after = phases.iter().filter(|p| *p == "after").count();
    assert_eq!(after, 1, "{phases:?}");
    // One user kept its connection, context and page across both iterations.
    assert_eq!(server.methods("newContext").len(), 1);
}

/// `vu.stop()` while a Playwright call waits (the stand-in never answers `goto`): each
/// iteration ends with the stop, and the flow is not reported as stuck.
#[test]
fn a_stop_while_a_browser_call_waits_ends_the_iteration() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-stop");
    let loaded = plan(
        &dir,
        r#"
        const page = await vu.page();
        await vu.transaction("started", async () => {});
        await vu.parallel([
            () => page.goto("http://127.0.0.1:9/never"),
            async () => { await vu.sleep("50ms"); vu.stop("iteration"); },
        ]);
        "#,
        json!({"browser": true, "newUserEachIteration": false}),
        json!({"flow": "main", "loops": 2}),
    );
    let started = std::time::Instant::now();
    let summary = run(&loaded, Options::new().browser_endpoint(&server.url)).unwrap();
    assert_eq!(summary.script_errors, 0, "{:#?}", reasons(&summary));
    assert_eq!(count(&summary, "started"), 2);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert_eq!(server.methods("goto").len(), 2);
}

#[test]
fn a_run_without_browser_flows_loads_no_browser() {
    let dir = bt_test_support::TestDir::new("browser-none");
    let loaded = plan(
        &dir,
        r#"
        for (const name of ["__browserSend", "__browserWait", "__btPlaywrightClient", "setTimeout", "__btCapture", "__browserSamples", "__browserCapture", "__browserTxMark"])
            if (typeof globalThis[name] !== "undefined") throw new Error(name + " is defined");
        let error;
        try { await vu.page(); } catch (e) { error = e; }
        if (!(error instanceof TypeError) || !error.message.includes("needs a browser flow"))
            throw new Error("vu.page(): " + error);
        await vu.transaction("checked", async () => {});
        "#,
        json!({}),
        json!({"flow": "main", "loops": 1}),
    );
    // No endpoint is needed, and none is checked.
    let summary = run(
        &loaded,
        Options::new().browser_endpoint("ws://127.0.0.1:9/"),
    )
    .unwrap();
    assert_clean(&summary);
    assert_eq!(count(&summary, "checked"), 1);
}

#[test]
fn a_browser_flow_needs_a_reachable_server_of_its_version() {
    let dir = bt_test_support::TestDir::new("browser-endpoint");
    let loaded = plan(
        &dir,
        "await vu.page();",
        json!({"browser": true}),
        json!({"flow": "main", "loops": 1}),
    );
    let message = |options| match run(&loaded, options) {
        Err(EngineError::Setup(message)) => message,
        other => panic!("{:?}", other.map(|s| s.errors())),
    };
    assert!(message(Options::new()).contains("pass --browser-endpoint"));
    assert!(message(Options::new().browser_endpoint("http://127.0.0.1:9/")).contains("ws://"));
    let closed = bt_test_support::free_port();
    assert!(
        message(Options::new().browser_endpoint(format!("ws://127.0.0.1:{closed}/")))
            .contains("cannot connect")
    );
    let refusing = server(Some(
        "HTTP/1.1 428 Precondition Required\r\n\r\nPlaywright version mismatch:\n  - server version: v1.57\n",
    ));
    let refused = message(Options::new().browser_endpoint(&refusing.url));
    assert!(refused.contains("428"), "{refused}");
    assert!(refused.contains("server version: v1.57"), "{refused}");
}

/// A returning user whose stop is latched before its first browser call of the iteration
/// arms the pump: the pump's wait is kept, unanswered, so the iteration ends with the stop
/// and the flow is not reported as stuck.
#[test]
fn a_stop_latched_before_the_first_browser_call_ends_the_iteration() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-latched");
    let closed = bt_test_support::free_port();
    let loaded = plan(
        &dir,
        &format!(
            r#"
        await vu.transaction("started", async () => {{}});
        if (vu.iteration === 0) {{
            await vu.page();
        }} else {{
            await vu.parallel([
                () => vu.get("http://127.0.0.1:{closed}/", {{name: "refused"}}),
                async () => {{
                    await vu.sleep("300ms");
                    const page = await vu.page();
                    await page.goto("http://127.0.0.1:9/never");
                }},
            ]);
        }}
        "#
        ),
        json!({"browser": true, "newUserEachIteration": false, "onError": "stop"}),
        json!({"flow": "main", "loops": 3}),
    );
    let started = std::time::Instant::now();
    let summary = run(&loaded, Options::new().browser_endpoint(&server.url)).unwrap();
    assert_eq!(summary.script_errors, 0, "{:#?}", reasons(&summary));
    // The user went on to the third iteration: it was not stopped as stuck.
    assert_eq!(count(&summary, "started"), 3);
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
}

/// The browser settings of the profile, and of a flow's overrides on top, reach the user's
/// context: its `newContext` options and default timeouts.
#[test]
fn browser_settings_reach_the_context_of_each_flow() {
    let profile = json!({"p": {
        "http": {"baseUrl": "http://shop.test/app/"},
        "browser": {
            "viewport": {"width": 800, "height": 600},
            "timeout": "5s",
            "navigationTimeout": "1m",
            "context": {
                "locale": "nl-NL",
                "extraHTTPHeaders": {"x-load": "1"},
                "isMobile": true,
                "colorScheme": "no-preference",
                "geolocation": {"latitude": 52.1, "longitude": 4.3},
                "permissions": ["geolocation"],
            },
        },
    }});
    let body = CALLS;
    let flow = |overrides: Value| json!({"browser": true, "overrides": overrides});
    let workload = json!({"flow": "main", "loops": 1});

    // The profile's settings, and `--insecure` and the profile's base URL by default.
    let first = server(None);
    let dir = bt_test_support::TestDir::new("browser-settings-profile");
    let loaded = plan_with(
        &dir,
        body,
        flow(json!({})),
        workload.clone(),
        profile.clone(),
    );
    let summary = run(
        &loaded,
        Options::new().browser_endpoint(&first.url).insecure(true),
    )
    .unwrap();
    assert_clean(&summary);
    let contexts = first.methods("newContext");
    assert_eq!(contexts.len(), 1);
    let params = &contexts[0]["params"];
    assert_eq!(params["viewport"], json!({"width": 800, "height": 600}));
    assert_eq!(params["locale"], "nl-NL");
    assert_eq!(
        params["extraHTTPHeaders"],
        json!([{"name": "x-load", "value": "1"}])
    );
    assert_eq!(params["isMobile"], true);
    assert_eq!(params["colorScheme"], "no-preference");
    assert_eq!(
        params["geolocation"],
        json!({"latitude": 52.1, "longitude": 4.3})
    );
    assert_eq!(params["permissions"], json!(["geolocation"]));
    assert_eq!(params["baseURL"], "http://shop.test/app/");
    assert_eq!(params["ignoreHTTPSErrors"], true);
    assert_eq!(timeouts(&first, "click"), [json!(5000)]);
    assert_eq!(timeouts(&first, "goto"), [json!(60000)]);

    // A flow's overrides replace field by field; the rest stays the profile's. Without
    // `--insecure` the context accepts invalid certificates only when it says so.
    let stand_in = server(None);
    let dir = bt_test_support::TestDir::new("browser-settings-flow");
    let loaded = plan_with(
        &dir,
        body,
        flow(json!({"browser": {
            "timeout": "2s",
            "context": {"locale": "de-DE", "baseURL": "http://other.test/", "ignoreHTTPSErrors": true},
        }})),
        workload,
        profile,
    );
    let summary = run(&loaded, Options::new().browser_endpoint(&stand_in.url)).unwrap();
    assert_clean(&summary);
    let contexts = stand_in.methods("newContext");
    assert_eq!(contexts.len(), 1);
    let params = &contexts[0]["params"];
    assert_eq!(params["viewport"], json!({"width": 800, "height": 600}));
    assert_eq!(params["locale"], "de-DE");
    assert_eq!(params["isMobile"], true);
    assert_eq!(params["baseURL"], "http://other.test/");
    assert_eq!(params["ignoreHTTPSErrors"], true);
    assert_eq!(timeouts(&stand_in, "click"), [json!(2000)]);
    assert_eq!(timeouts(&stand_in, "goto"), [json!(60000)]);
}

/// Without settings the context keeps Playwright's defaults.
#[test]
fn a_flow_without_browser_settings_keeps_playwrights_defaults() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-settings-none");
    let loaded = plan(
        &dir,
        CALLS,
        json!({"browser": true}),
        json!({"flow": "main", "loops": 1}),
    );
    let summary = run(&loaded, Options::new().browser_endpoint(&server.url)).unwrap();
    assert_clean(&summary);
    let contexts = server.methods("newContext");
    assert_eq!(contexts.len(), 1);
    let params = &contexts[0]["params"];
    assert!(params.get("viewport").is_none() && params.get("baseURL").is_none());
    assert_eq!(params["ignoreHTTPSErrors"], false);
    assert_eq!(timeouts(&server, "click"), [json!(30000)]);
    assert_eq!(timeouts(&server, "goto"), [json!(30000)]);
}

/// A stand-in for Node running bt's launcher: a shell script that ignores its arguments and
/// runs `script`. `$MARKER` is a file beside it the script may write.
#[cfg(unix)]
fn fake_node(
    dir: &bt_test_support::TestDir,
    script: &str,
) -> (bt_engine::BrowserLaunch, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let node = dir.join("node");
    let marker = dir.join("marker");
    std::fs::write(
        &node,
        format!("#!/bin/sh\nMARKER='{}'\n{script}\n", marker.display()),
    )
    .unwrap();
    std::fs::set_permissions(&node, std::fs::Permissions::from_mode(0o755)).unwrap();
    (
        bt_engine::BrowserLaunch::new(node, dir.join("package")),
        marker,
    )
}

/// Without an endpoint the run starts its browser from the launch, uses the endpoint it
/// prints, and stops it at the end by closing its stdin.
#[cfg(unix)]
#[test]
fn a_run_starts_its_browser_and_stops_it_at_the_end() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-launch");
    let (launch, marker) = fake_node(
        &dir,
        &format!(
            "echo starting >&2\necho '{{\"endpoint\":\"{}\"}}'\ncat >/dev/null\necho stopped > \"$MARKER\"",
            server.url
        ),
    );
    let loaded = plan(
        &dir,
        r#"await vu.page(); await vu.transaction("opened", async () => {});"#,
        json!({"browser": true}),
        json!({"flow": "main", "stages": [{"users": 2}], "loops": 1}),
    );
    let summary = run(&loaded, Options::new().browser_launch(launch)).unwrap();
    assert_clean(&summary);
    assert_eq!(count(&summary, "opened"), 2);
    assert_eq!(server.methods("newContext").len(), 2);
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), "stopped\n");
}

/// A protocol-only run starts nothing, also with a launch given.
#[cfg(unix)]
#[test]
fn a_run_without_browser_flows_starts_no_browser() {
    let dir = bt_test_support::TestDir::new("browser-no-launch");
    let (launch, marker) = fake_node(&dir, "echo started > \"$MARKER\"");
    let loaded = plan(
        &dir,
        r#"await vu.transaction("checked", async () => {});"#,
        json!({}),
        json!({"flow": "main", "loops": 1}),
    );
    let summary = run(&loaded, Options::new().browser_launch(launch)).unwrap();
    assert_clean(&summary);
    assert!(!marker.exists());
}

/// A browser that cannot start fails the run before any user, with what Playwright said.
#[cfg(unix)]
#[test]
fn a_browser_that_cannot_start_fails_the_run_with_playwrights_message() {
    let dir = bt_test_support::TestDir::new("browser-launch-fails");
    let (launch, _) = fake_node(
        &dir,
        r#"echo '{"error":"browserType.launchServer: Executable doesn'"'"'t exist at /nowhere"}'; exit 1"#,
    );
    let loaded = plan(
        &dir,
        r#"await vu.transaction("never", async () => {});"#,
        json!({"browser": true}),
        json!({"flow": "main", "loops": 1}),
    );
    match run(&loaded, Options::new().browser_launch(launch)) {
        Err(EngineError::Setup(message)) => {
            assert!(message.contains("could not start"), "{message}");
            assert!(
                message.contains("Executable doesn't exist at /nowhere"),
                "{message}"
            );
        }
        other => panic!("{:?}", other.map(|s| count(&s, "never"))),
    }
    // A launcher that exits without a word: its standard error is the message.
    let (launch, _) = fake_node(
        &dir,
        "echo 'Cannot find module playwright-core' >&2; exit 1",
    );
    match run(&loaded, Options::new().browser_launch(launch)) {
        Err(EngineError::Setup(message)) => {
            assert!(
                message.contains("Cannot find module playwright-core"),
                "{message}"
            )
        }
        other => panic!("{:?}", other.map(|s| count(&s, "never"))),
    }
}

/// A browser server that exits during the run is a run error, and the test stops in order.
#[cfg(unix)]
#[test]
fn a_browser_that_dies_during_the_run_stops_it_with_a_run_error() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-dies");
    let (launch, _) = fake_node(
        &dir,
        &format!(
            "echo '{{\"endpoint\":\"{}\"}}'\nsleep 1\necho 'the browser crashed' >&2\nexit 3",
            server.url
        ),
    );
    let loaded = plan(
        &dir,
        r#"await vu.page(); await vu.transaction("step", async () => { await vu.sleep("50ms"); });"#,
        json!({"browser": true}),
        json!({"flow": "main", "stages": [{"users": 2}], "pacing": "100ms"}),
    );
    let started = std::time::Instant::now();
    let summary = run(&loaded, Options::new().browser_launch(launch)).unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(15));
    let failure = summary.failure.clone().unwrap_or_default();
    assert!(failure.contains("stopped during the run"), "{failure}");
    assert!(failure.contains("the browser crashed"), "{failure}");
    assert!(count(&summary, "step") > 0);
}

/// Flow code that makes the stand-in's page report requests: `request(id, path, options)`
/// gives the events of one request, `begin` and `end` its first and its last events apart,
/// and `emit(...events)` has the page send them.
const REQUESTS: &str = r#"
    const page = await vu.page();
    const wall = Date.now() / 1000;
    const timing = {requestTime: 10, proxyStart: -1, proxyEnd: -1, dnsStart: -1, dnsEnd: -1,
        connectStart: -1, connectEnd: -1, sslStart: -1, sslEnd: -1, sendStart: 0.1, sendEnd: 0.2,
        receiveHeadersStart: 1, receiveHeadersEnd: 1.1};
    const begin = (id, path, {type = "Image"} = {}) => [["Network.requestWillBeSent", {requestId: id,
        frameId: "MAIN", type, timestamp: 10, wallTime: wall,
        request: {url: "http://127.0.0.1:9" + path, method: "GET", headers: {}}}]];
    const end = (id, {status = 200, type = "Image"} = {}) => [
        ["Network.responseReceived", {requestId: id, type, timestamp: 10.001, response: {status,
            protocol: "http/1.1", encodedDataLength: 50, headers: {}, mimeType: "text/plain",
            connectionReused: true, timing}}],
        ["Network.loadingFinished", {requestId: id, timestamp: 10.002, encodedDataLength: 80}]];
    const request = (id, path, options) => [...begin(id, path, options), ...end(id, options)];
    const emit = (...events) => page.evaluate("emit:" + JSON.stringify(events.flat()));
    // The page's own document first: its origin names the other requests by path.
    await emit(request("doc", "/", {type: "Document"}));
"#;

/// The rows of a run's CSV file: (kind, name, transaction, success, attempt).
fn csv_rows(path: &std::path::Path) -> Vec<(String, String, String, bool, String)> {
    let text = std::fs::read_to_string(path).unwrap();
    text.lines()
        .skip(1)
        .map(|line| {
            let f: Vec<&str> = line.split(',').collect();
            (
                f[1].to_owned(),
                f[2].to_owned(),
                f[3].to_owned(),
                f[4] == "true",
                f.get(12).unwrap_or(&"").to_string(),
            )
        })
        .collect()
}

fn run_csv(
    dir: &bt_test_support::TestDir,
    loaded: &bt_plan::load::Loaded,
    server: &Server,
) -> (Summary, Vec<(String, String, String, bool, String)>) {
    let csv = (0..)
        .map(|n| dir.join(format!("results-{n}.csv")))
        .find(|path| !path.exists())
        .unwrap();
    let summary = run(
        loaded,
        Options::new()
            .browser_endpoint(&server.url)
            .sink(Arc::new(bt_writer_csv::Sink::new(csv.clone()))),
    )
    .unwrap();
    (summary, csv_rows(&csv))
}

/// The transaction each request row was recorded in, by name.
fn owners(rows: &[(String, String, String, bool, String)]) -> Vec<(String, String)> {
    rows.iter()
        .filter(|r| r.0 == "request")
        .map(|r| (r.1.clone(), r.2.clone()))
        .collect()
}

#[test]
fn a_browser_request_belongs_to_the_transaction_open_when_it_started() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-attribution");
    let body = format!(
        r#"{REQUESTS}
        await vu.transaction("single", () => emit(request("1", "/single")));
        await vu.transaction("outer", async () => {{
            await vu.transaction("inner", () => emit(request("2", "/inner")));
            await emit(request("3", "/outer"));
        }});
        // Parallel branches with transactions open: their deepest common ancestor.
        await vu.transaction("block", () => vu.parallel([
            () => vu.transaction("left", () => vu.sleep("300ms")),
            () => vu.transaction("right", () => vu.sleep("300ms")),
            async () => {{ await vu.sleep("50ms"); await emit(request("4", "/common")); }},
        ]));
        // One branch with a transaction open: that one, as the only open leaf.
        await vu.parallel([
            () => vu.transaction("only", () => vu.sleep("300ms")),
            async () => {{ await vu.sleep("50ms"); await emit(request("5", "/leaf")); }},
        ]);
        await emit(request("6", "/outside"));
        // Started in a transaction, finished after it: still that transaction's.
        await vu.transaction("late", () => emit(begin("7", "/late")));
        await emit(end("7"));
        "#
    );
    let loaded = plan(
        &dir,
        &body,
        json!({"browser": true}),
        json!({"flow": "main", "loops": 1}),
    );
    let (summary, rows) = run_csv(&dir, &loaded, &server);
    assert_clean(&summary);
    let owners = owners(&rows);
    let expected: Vec<(String, String)> = [
        ("GET /", ""),
        ("GET /single", "single"),
        ("GET /inner", "inner"),
        ("GET /outer", "outer"),
        ("GET /common", "block"),
        ("GET /leaf", "only"),
        ("GET /outside", ""),
        ("GET /late", "late"),
    ]
    .iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect();
    assert_eq!(owners, expected, "{rows:#?}");
    // Request samples count in the summary as protocol requests do.
    assert_eq!(count(&summary, "GET /single"), 1);
    assert_eq!(server.methods("newCDPSession").len(), 1);
    // The engine's DevTools calls: one per page; what the default page metrics need, and no
    // more (no Runtime domain, no script).
    let sent: Vec<String> = server
        .methods("send")
        .iter()
        .map(|m| m["params"]["method"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        sent,
        [
            "Page.getFrameTree",
            "Network.enable",
            "Page.enable",
            "Page.setLifecycleEventsEnabled",
            "PerformanceTimeline.enable"
        ],
        "{sent:?}"
    );
}

#[test]
fn a_failed_subresource_fails_only_its_sample_and_a_failed_document_its_transaction() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-failures");
    let body = format!(
        r#"{REQUESTS}
        await vu.transaction("images", () => emit(request("1", "/missing.png", {{status: 404}})));
        await vu.transaction("page", () => emit(request("2", "/broken", {{status: 500, type: "Document"}})));
        // The flow goes on: the failure threw nothing.
        await vu.transaction("after", () => emit(request("3", "/after")));
        "#
    );
    // `continue`: the flow goes on after the failed document.
    let loaded = plan(
        &dir,
        &body,
        json!({"browser": true, "onError": "continue"}),
        json!({"flow": "main", "loops": 1}),
    );
    let (summary, rows) = run_csv(&dir, &loaded, &server);
    assert_eq!(summary.script_errors, 0);
    let ok = |kind: &str, name: &str| {
        rows.iter()
            .find(|r| r.0 == kind && r.1 == name)
            .unwrap_or_else(|| panic!("no {kind} {name}: {rows:#?}"))
            .3
    };
    assert!(!ok("request", "GET /missing.png"));
    assert!(ok("transaction", "images"));
    assert!(!ok("request", "GET /broken"));
    assert!(!ok("transaction", "page"));
    assert!(ok("transaction", "after"));

    // Under the default policy the failed document ends the iteration, as a failed request
    // does: "after" never runs.
    let loaded = plan(
        &dir,
        &body,
        json!({"browser": true}),
        json!({"flow": "main", "loops": 1}),
    );
    let (_, rows) = run_csv(&dir, &loaded, &server);
    assert!(rows.iter().any(|r| r.1 == "page" && !r.3), "{rows:#?}");
    assert!(!rows.iter().any(|r| r.1 == "after"), "{rows:#?}");
}

#[test]
fn a_retry_reporting_its_last_attempt_drops_the_browser_requests_of_earlier_ones() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-retry");
    let body = format!(
        r#"{REQUESTS}
        let attempt = 0;
        const result = await vu.retry({{times: 2, report: "last"}}, async () => {{
            attempt++;
            await vu.transaction("try", () => emit(request("r" + attempt, "/attempt" + attempt)));
            if (attempt < 3) throw new Error("again");
        }});
        if (!result.ok) throw new Error("retry failed");
        // A failed document fails its attempt, as a failed request does, and is retried.
        let tries = 0;
        await vu.retry({{times: 1, report: "last"}}, async () => {{
            tries++;
            await emit(request("d" + tries, "/doc" + tries, {{status: tries === 1 ? 500 : 200, type: "Document"}}));
        }});
        if (tries !== 2) throw new Error("the failed document did not fail its attempt: " + tries);
        "#
    );
    let loaded = plan(
        &dir,
        &body,
        json!({"browser": true}),
        json!({"flow": "main", "loops": 1}),
    );
    let (summary, rows) = run_csv(&dir, &loaded, &server);
    assert_eq!(summary.script_errors, 0, "{rows:#?}");
    let names: Vec<&str> = rows.iter().map(|r| r.1.as_str()).collect();
    assert!(
        !names.contains(&"GET /attempt1") && !names.contains(&"GET /attempt2"),
        "{names:?}"
    );
    let last = rows
        .iter()
        .find(|r| r.1 == "GET /attempt3")
        .expect("last attempt");
    assert_eq!((last.2.as_str(), last.4.as_str()), ("try", "3"));
    assert!(!names.contains(&"GET /doc1"), "{names:?}");
    assert!(names.contains(&"GET /doc2"), "{names:?}");
}

#[test]
fn capture_false_attaches_no_devtools_session() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-no-capture");
    let body = format!(
        r#"{REQUESTS}
        await vu.transaction("quiet", () => emit(request("1", "/quiet")));
        "#
    );
    let loaded = plan_with(
        &dir,
        &body,
        json!({"browser": true, "overrides": {"browser": {"capture": false}}}),
        json!({"flow": "main", "loops": 1}),
        Value::Null,
    );
    let (summary, rows) = run_csv(&dir, &loaded, &server);
    assert_clean(&summary);
    assert!(server.methods("newCDPSession").is_empty());
    assert_eq!(owners(&rows), Vec::<(String, String)>::new());
    assert_eq!(count(&summary, "quiet"), 1);
}

#[test]
fn pages_of_contexts_the_flow_makes_are_recorded_too() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-own-context");
    let loaded = plan(
        &dir,
        r#"
        const context = await (await vu.browser()).newContext();
        const page = await context.newPage();
        const event = (method, params) => [method, {requestId: "1", timestamp: 10, ...params}];
        await vu.transaction("own", () => page.evaluate("emit:" + JSON.stringify([
            event("Network.requestWillBeSent", {frameId: "MAIN", type: "Document", wallTime: Date.now() / 1000,
                request: {url: "http://127.0.0.1:9/mine", method: "GET", headers: {}}}),
            event("Network.responseReceived", {type: "Document", response: {status: 200, protocol: "http/1.1",
                encodedDataLength: 10, headers: {}, mimeType: "text/html", connectionReused: false}}),
            event("Network.loadingFinished", {timestamp: 10.003, encodedDataLength: 20}),
        ])));
        "#,
        json!({"browser": true}),
        json!({"flow": "main", "loops": 1}),
    );
    let (summary, rows) = run_csv(&dir, &loaded, &server);
    assert_clean(&summary);
    assert_eq!(
        owners(&rows),
        [("GET /mine".to_owned(), "own".to_owned())],
        "{rows:#?}"
    );
}

/// What a sink that stores error details got of one result.
#[derive(Debug, Clone)]
struct Stored {
    kind: bt_sink::Kind,
    name: String,
    ok: bool,
    attempt: Option<u32>,
    elapsed: std::time::Duration,
    /// Message, URL and protocol of its detail.
    detail: Option<(String, String, String)>,
    /// MIME type and decoded bytes of its screenshot.
    screenshot: Option<(String, Vec<u8>)>,
}

/// A sink that stores error details, as BreakTest DB does, and keeps every row.
#[derive(Clone, Default)]
struct Keeper(Arc<Mutex<Vec<Stored>>>);

impl bt_sink::Sink for Keeper {
    fn role(&self) -> bt_sink::Role {
        bt_sink::Role::Database { local: true }
    }
    fn wants(&self) -> bt_sink::Wants {
        bt_sink::Wants {
            error_details: true,
            response_bodies: false,
        }
    }
    fn start(&self, _: &bt_sink::RunInfo) -> Result<Box<dyn bt_sink::RunSink>, String> {
        Ok(Box::new(self.clone()))
    }
}

impl bt_sink::RunSink for Keeper {
    fn worker(&self, _: usize) -> Box<dyn bt_sink::WorkerSink> {
        Box::new(self.clone())
    }
    fn finish(self: Box<Self>) -> Result<bt_sink::Written, String> {
        Ok(Default::default())
    }
}

impl bt_sink::WorkerSink for Keeper {
    fn hand_over(&mut self, batch: &bt_sink::Batch, _: bt_sink::Handover) {
        use base64::Engine;
        let mut rows = self.0.lock().unwrap();
        batch.for_each(|row| {
            rows.push(Stored {
                kind: row.kind,
                name: row.name.to_owned(),
                ok: row.ok,
                attempt: row.attempt,
                elapsed: row.elapsed,
                detail: row.detail.map(|d| {
                    (
                        d.message.to_owned(),
                        d.url.to_owned(),
                        d.protocol.to_owned(),
                    )
                }),
                screenshot: row.detail.and_then(|d| d.screenshot).map(|s| {
                    let bytes = base64::engine::general_purpose::STANDARD
                        .decode(s.data)
                        .unwrap();
                    (s.mime_type.to_owned(), bytes)
                }),
            })
        });
    }
}

/// Runs `loaded` once into a [`Keeper`]; its transaction rows.
fn kept_transactions(loaded: &bt_plan::load::Loaded, server: &Server) -> Vec<Stored> {
    let keeper = Keeper::default();
    let summary = run(
        loaded,
        Options::new()
            .browser_endpoint(&server.url)
            .sink(Arc::new(keeper.clone())),
    )
    .unwrap();
    assert_eq!(summary.script_errors, 0, "{:#?}", reasons(&summary));
    let rows = keeper.0.lock().unwrap().clone();
    rows.into_iter()
        .filter(|r| r.kind == bt_sink::Kind::Transaction)
        .collect()
}

fn transaction<'a>(rows: &'a [Stored], name: &str) -> &'a Stored {
    let found: Vec<_> = rows.iter().filter(|r| r.name == name).collect();
    assert_eq!(found.len(), 1, "{name}: {rows:#?}");
    found[0]
}

/// A failing Playwright call fails the transaction it ran in with one error, its message
/// without colour codes, the page's URL and a screenshot; the transactions around it fail
/// without one. A transaction that catches a nested failure and fails of its own reports
/// its own. A transaction that never used the browser fails as before, with no detail.
#[test]
fn a_failed_browser_transaction_reports_one_error_with_a_screenshot() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-errors");
    let loaded = plan(
        &dir,
        r##"
        const page = await vu.page();
        await vu.transaction("outer", async () => {
            await vu.transaction("inner", async () => { await page.click("#fail"); });
        }).catch(e => {
            if (/\u001b/.test(e.message + e.stack)) throw new Error("colour codes reach the flow: " + JSON.stringify(e.message));
            if (!e.message.includes("Call log:")) throw new Error("no call log: " + e.message);
        });
        await vu.transaction("parent", async () => {
            try { await vu.transaction("child", () => page.click("#fail")); } catch (_) {}
            throw new Error("the parent's own");
        }).catch(() => {});
        await vu.transaction("plain", async () => { throw new Error("no browser"); }).catch(() => {});
        await vu.transaction("fine", () => page.evaluate("1"));
        "##,
        json!({"browser": true}),
        json!({"flow": "main", "loops": 1}),
    );
    let rows = kept_transactions(&loaded, &server);
    let inner = transaction(&rows, "inner");
    assert!(!inner.ok);
    let (message, url, protocol) = inner.detail.clone().expect("inner's error");
    assert!(message.contains("Timeout 1000ms exceeded.!"), "{message:?}");
    assert!(
        message.contains("Call log:") && !message.contains('\u{1b}'),
        "{message:?}"
    );
    assert_eq!(
        (url.as_str(), protocol.as_str()),
        ("about:blank", "browser")
    );
    let (mime, bytes) = inner.screenshot.clone().expect("inner's screenshot");
    assert_eq!((mime.as_str(), bytes), ("image/png", image("png")));
    // Its parent fails with it, and reports nothing again.
    let outer = transaction(&rows, "outer");
    assert!(!outer.ok && outer.detail.is_none());
    let child = transaction(&rows, "child");
    assert!(child.detail.as_ref().unwrap().0.contains("Timeout 1000ms"));
    let parent = transaction(&rows, "parent");
    assert_eq!(parent.detail.as_ref().unwrap().0, "the parent's own");
    assert!(parent.screenshot.is_some());
    let plain = transaction(&rows, "plain");
    assert!(!plain.ok && plain.detail.is_none());
    let fine = transaction(&rows, "fine");
    assert!(fine.ok && fine.detail.is_none());
    // One screenshot per error, in the default format and time limit.
    let shots = server.methods("screenshot");
    assert_eq!(shots.len(), 3, "{shots:#?}");
    assert!(
        shots
            .iter()
            .all(|m| m["params"]["type"] == "png" && m["params"]["timeout"] == 5000)
    );
    // The screenshot is no part of the transaction's duration.
    assert!(inner.elapsed < SHOT_DELAY, "{:?}", inner.elapsed);
    assert!(outer.elapsed < SHOT_DELAY, "{:?}", outer.elapsed);
}

/// `screenshots.onError: false` keeps the error and takes none; `type` and `quality` reach
/// Playwright; a run whose sinks store no error details takes none.
#[test]
fn screenshot_settings_and_sinks_decide_what_is_taken() {
    let body = r##"
        const page = await vu.page();
        await vu.transaction("pay", () => page.click("#fail")).catch(() => {});
    "##;
    let flow = |screenshots: Value| json!({"browser": true, "overrides": {"browser": {"screenshots": screenshots}}});
    let workload = json!({"flow": "main", "loops": 1});

    let off = server(None);
    let dir = bt_test_support::TestDir::new("browser-shots-off");
    let loaded = plan(
        &dir,
        body,
        flow(json!({"onError": false})),
        workload.clone(),
    );
    let rows = kept_transactions(&loaded, &off);
    let pay = transaction(&rows, "pay");
    assert!(pay.detail.as_ref().unwrap().0.contains("Timeout 1000ms"));
    assert!(pay.screenshot.is_none());
    assert!(off.methods("screenshot").is_empty());

    let jpeg = server(None);
    let dir = bt_test_support::TestDir::new("browser-shots-jpeg");
    let loaded = plan(
        &dir,
        body,
        flow(json!({"type": "jpeg", "quality": 50})),
        workload.clone(),
    );
    let rows = kept_transactions(&loaded, &jpeg);
    let (mime, bytes) = transaction(&rows, "pay").screenshot.clone().unwrap();
    assert_eq!((mime.as_str(), bytes), ("image/jpeg", image("jpeg")));
    let params = &jpeg.methods("screenshot")[0]["params"];
    assert_eq!(
        (params["type"].as_str(), params["quality"].as_u64()),
        (Some("jpeg"), Some(50))
    );

    // Only a CSV file: the error has nowhere to keep a screenshot.
    let csv = server(None);
    let dir = bt_test_support::TestDir::new("browser-shots-csv");
    let loaded = plan(&dir, body, json!({"browser": true}), workload);
    let (_, rows) = run_csv(&dir, &loaded, &csv);
    assert!(rows.iter().any(|r| r.1 == "pay" && !r.3), "{rows:#?}");
    assert!(csv.methods("screenshot").is_empty());
}

/// A main document that fails under the default error policy ends the iteration at once;
/// its transaction still reports the failure with the page's screenshot, taken as the flow
/// stopped and outside its duration.
#[test]
fn a_failed_document_that_ends_the_iteration_reports_with_a_screenshot() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-document-error");
    let body = format!(
        r##"{REQUESTS}
        await vu.transaction("page", async () => {{
            await emit(request("2", "/broken", {{status: 500, type: "Document"}}));
            await page.click("a");
        }});
        "##
    );
    let loaded = plan(
        &dir,
        &body,
        json!({"browser": true}),
        json!({"flow": "main", "loops": 1}),
    );
    let started = std::time::Instant::now();
    let rows = kept_transactions(&loaded, &server);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    let page = transaction(&rows, "page");
    assert!(!page.ok);
    assert_eq!(
        page.detail.clone().unwrap(),
        (
            "GET /broken: status 500".to_owned(),
            "http://127.0.0.1:9/broken".to_owned(),
            "browser".to_owned()
        )
    );
    assert_eq!(page.screenshot.as_ref().unwrap().0, "image/png");
    assert!(page.elapsed < SHOT_DELAY, "{:?}", page.elapsed);
}

/// A retry that reports its last attempt keeps the error and screenshot of that attempt;
/// those of the attempts before it go with them.
#[test]
fn a_retry_reporting_its_last_attempt_keeps_only_that_attempts_screenshot() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-retry-shots");
    let loaded = plan(
        &dir,
        r##"
        const page = await vu.page();
        let attempt = 0;
        await vu.retry({times: 2, report: "last"}, async () => {
            attempt++;
            await vu.transaction("try", async () => {
                if (attempt < 3) await page.click("#fail");
                await page.evaluate("1");
                throw new Error("attempt " + attempt);
            });
        });
        "##,
        json!({"browser": true, "onError": "continue"}),
        json!({"flow": "main", "loops": 1}),
    );
    let rows = kept_transactions(&loaded, &server);
    let tried = transaction(&rows, "try");
    assert_eq!(tried.attempt, Some(3));
    assert_eq!(tried.detail.as_ref().unwrap().0, "attempt 3");
    assert!(tried.screenshot.is_some());
    // Each attempt took its screenshot; only the reported one was stored.
    assert_eq!(server.methods("screenshot").len(), 3);
}

/// The `sample` events of the validation run `run_child` makes, printed by a child process
/// of this test binary.
fn child_events(test: &str) -> Vec<Value> {
    child_output(test)
        .into_iter()
        .filter(|event| event["type"] == "sample")
        .collect()
}

/// Every JSON line a child process of this test binary printed running `test`.
fn child_output(test: &str) -> Vec<Value> {
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env("BT_BROWSER_EVENTS_CHILD", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect()
}

/// In a validation run each transaction that used the browser carries a JPEG screenshot of
/// the page in its event, nested ones each their own, taken after its end; one without
/// browser use carries none.
#[test]
fn validation_events_show_a_screenshot_of_each_browser_transaction() {
    if std::env::var("BT_BROWSER_EVENTS_CHILD").is_ok() {
        let server = server(None);
        let dir = bt_test_support::TestDir::new("browser-validation-shots");
        let loaded = plan(
            &dir,
            r##"
            const page = await vu.page();
            await vu.transaction("outer", async () => {
                await vu.transaction("inner", () => page.evaluate("1"));
            });
            await vu.transaction("idle", () => vu.sleep("10ms"));
            await vu.transaction("broken", () => page.click("#fail")).catch(() => {});
            "##,
            json!({"browser": true}),
            json!({"flow": "main", "loops": 1}),
        );
        let summary = bt_engine::run(
            Arc::new(bt_engine::compile(&loaded).unwrap()),
            &Options::new()
                .test("test")
                .workers(1)
                .validate(true)
                .events(true)
                .browser_endpoint(&server.url),
        )
        .unwrap();
        assert_eq!(summary.script_errors, 0);
        // The validation screenshot, as the event shows it.
        for shot in server.methods("screenshot") {
            assert_eq!(shot["params"]["type"], "jpeg");
            assert_eq!(shot["params"]["quality"], 70);
        }
        return;
    }
    let events = child_events("validation_events_show_a_screenshot_of_each_browser_transaction");
    let event = |name: &str| {
        events
            .iter()
            .find(|e| e["kind"] == "transaction" && e["name"] == name)
            .unwrap_or_else(|| panic!("no {name}: {events:#?}"))
    };
    use base64::Engine;
    for name in ["outer", "inner", "broken"] {
        let shot = &event(name)["screenshot"];
        assert_eq!(shot["mimeType"], "image/jpeg", "{name}: {shot}");
        assert_eq!(
            (shot["width"].as_u64(), shot["height"].as_u64()),
            (Some(800), Some(600))
        );
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(shot["base64"].as_str().unwrap())
            .unwrap();
        assert_eq!(bytes, image("jpeg"));
        assert_eq!(shot["size"].as_u64(), Some(bytes.len() as u64));
        // Taken after the end: the stand-in's delay is in no transaction's time.
        assert!(
            event(name)["ms"].as_f64().unwrap() < SHOT_DELAY.as_millis() as f64,
            "{name}"
        );
    }
    assert!(
        event("idle").get("screenshot").is_none(),
        "{:#}",
        event("idle")
    );
    // The failed one shows its error and the page's URL.
    let broken = event("broken");
    assert_eq!(broken["ok"], false);
    assert!(
        broken["error"].as_str().unwrap().contains("Timeout 1000ms"),
        "{broken:#}"
    );
    assert_eq!(broken["url"], "about:blank");
}

/// In a validation run the page's DOMContentLoaded and load are marks on the clock of the
/// samples, of the transaction its main document started in; a load run asks for none.
#[test]
fn validation_events_mark_the_page_loads_of_their_transaction() {
    let body = format!(
        r#"{REQUESTS}
        await vu.transaction("navigate", () => emit(request("next", "/next", {{type: "Document"}}),
            [["Page.domContentEventFired", {{timestamp: 10.001}}], ["Page.loadEventFired", {{timestamp: 10.002}}]]));
        "#
    );
    if std::env::var("BT_BROWSER_EVENTS_CHILD").is_ok() {
        let server = server(None);
        let dir = bt_test_support::TestDir::new("browser-validation-marks");
        let loaded = plan(
            &dir,
            &body,
            json!({"browser": true}),
            json!({"flow": "main", "loops": 1}),
        );
        bt_engine::run(
            Arc::new(bt_engine::compile(&loaded).unwrap()),
            &Options::new()
                .test("test")
                .workers(1)
                .validate(true)
                .events(true)
                .browser_endpoint(&server.url),
        )
        .unwrap();
        // Once for the marks, once for the page metrics.
        let enabled = server
            .methods("send")
            .iter()
            .filter(|m| m["params"]["method"] == "Page.enable")
            .count();
        assert_eq!(enabled, 2);
        return;
    }
    let events = child_output("validation_events_mark_the_page_loads_of_their_transaction");
    let tx = events
        .iter()
        .find(|e| e["kind"] == "transaction" && e["name"] == "navigate")
        .unwrap_or_else(|| panic!("{events:#?}"));
    let marks: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] == "browserMark")
        .collect();
    let names: Vec<&str> = marks.iter().map(|m| m["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["domContentLoaded", "load"], "{marks:#?}");
    let (start, ms) = (tx["startMs"].as_f64().unwrap(), tx["ms"].as_f64().unwrap());
    let at: Vec<f64> = marks
        .iter()
        .map(|m| m["startMs"].as_f64().unwrap())
        .collect();
    for mark in &marks {
        assert_eq!(mark["transactionId"], tx["transactionId"]);
    }
    assert!(at[0] <= at[1], "{at:?}");
    // Placed by Chromium's wall clock, which is the test's own here: within the transaction,
    // give or take the milliseconds the stand-in's clock is set apart.
    assert!(
        at[0] >= start - 50.0 && at[1] <= start + ms + 50.0,
        "{at:?} {start} {ms}"
    );

    // A load run takes no page events for marks: without page metrics, none at all.
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-run-marks");
    let loaded = plan(
        &dir,
        &body,
        json!({"browser": true, "overrides": {"browser": {"metrics": false}}}),
        json!({"flow": "main", "loops": 1}),
    );
    let summary = run(&loaded, Options::new().browser_endpoint(&server.url)).unwrap();
    assert_clean(&summary);
    assert!(
        server
            .methods("send")
            .iter()
            .all(|m| m["params"]["method"] != "Page.enable")
    );
}

/// Runs a validation of `loaded` on another thread with `pause`, `stop` and `think_time`.
fn validate_paused(
    loaded: &bt_plan::load::Loaded,
    server: Option<&Server>,
    pause: &Arc<bt_engine::Pause>,
    stop: &Arc<std::sync::atomic::AtomicBool>,
    think_time: bool,
) -> std::thread::JoinHandle<Summary> {
    let mut program = bt_engine::compile(loaded).unwrap();
    program.think_time = think_time;
    let mut options = Options::new()
        .test("test")
        .workers(1)
        .validate(true)
        .quiet(true)
        .pause(pause.clone())
        .stop(stop.clone());
    if let Some(server) = server {
        options = options.browser_endpoint(&server.url);
    }
    let program = Arc::new(program);
    std::thread::spawn(move || bt_engine::run(program, &options).unwrap())
}

fn max_ms(summary: &Summary, name: &str) -> f64 {
    summary
        .entries
        .iter()
        .find(|((_, n), _)| n == name)
        .map(|(_, stats)| stats.max_ms())
        .unwrap_or_else(|| panic!("no {name}"))
}

/// A paused protocol validation holds at its next transaction or sleep: what runs completes,
/// the flow goes on at the resume, and the time held is in no transaction.
#[test]
fn a_paused_validation_holds_at_the_next_transaction_or_sleep() {
    let dir = bt_test_support::TestDir::new("pause-protocol");
    let loaded = plan(
        &dir,
        r#"
        await vu.transaction("first", () => vu.sleep("300ms"));
        await vu.sleep("1ms");
        await vu.transaction("second", async () => {});
        "#,
        json!({}),
        json!({"flow": "main", "loops": 1}),
    );
    let pause = Arc::new(bt_engine::Pause::new());
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let started = std::time::Instant::now();
    let run = validate_paused(&loaded, None, &pause, &stop, true);
    // Paused while "first" sleeps: it completes, and the sleep after it holds.
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(pause.set(true));
    std::thread::sleep(std::time::Duration::from_millis(700));
    assert!(!run.is_finished(), "the flow went on while paused");
    assert!(pause.set(false));
    let summary = run.join().unwrap();
    assert_clean(&summary);
    assert!(started.elapsed() >= std::time::Duration::from_millis(800));
    assert_eq!(count(&summary, "second"), 1);
    let first = max_ms(&summary, "first");
    assert!((290.0..600.0).contains(&first), "{first}");
    assert!(max_ms(&summary, "second") < 100.0);

    // Paused before it starts, it holds at its first transaction until the resume.
    let started = std::time::Instant::now();
    pause.set(true);
    let run = validate_paused(&loaded, None, &pause, &stop, false);
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!run.is_finished());
    pause.set(false);
    let summary = run.join().unwrap();
    assert_clean(&summary);
    assert!(started.elapsed() >= std::time::Duration::from_millis(300));
    assert!(
        max_ms(&summary, "first") < 200.0,
        "the held time is no part of it"
    );
}

/// Stop while paused stops the validation: the held transaction never runs.
#[test]
fn a_stop_while_paused_stops_the_validation() {
    let dir = bt_test_support::TestDir::new("pause-stop");
    let loaded = plan(
        &dir,
        r#"await vu.transaction("never", async () => {});"#,
        json!({}),
        json!({"flow": "main", "loops": 1}),
    );
    let pause = Arc::new(bt_engine::Pause::new());
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    pause.set(true);
    let started = std::time::Instant::now();
    let run = validate_paused(&loaded, None, &pause, &stop, false);
    std::thread::sleep(std::time::Duration::from_millis(200));
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let summary = run.join().unwrap();
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
    assert!(summary.entries.iter().all(|((_, n), _)| n != "never"));
}

/// A paused browser flow holds the next message its client would send; the call in flight
/// (a screenshot the stand-in answers after 300 ms) completes, and the time held is not in
/// the transaction.
#[test]
fn a_paused_browser_flow_holds_its_next_call_to_the_browser() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("pause-browser");
    let loaded = plan(
        &dir,
        r#"
        const page = await vu.page();
        await vu.transaction("shot", async () => {
            await page.screenshot();
            await page.evaluate("1");
        });
        "#,
        json!({"browser": true}),
        json!({"flow": "main", "loops": 1}),
    );
    let pause = Arc::new(bt_engine::Pause::new());
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let run = validate_paused(&loaded, Some(&server), &pause, &stop, false);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while server.methods("screenshot").is_empty() {
        assert!(std::time::Instant::now() < deadline, "no screenshot call");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    pause.set(true);
    std::thread::sleep(std::time::Duration::from_millis(900));
    // The screenshot was answered meanwhile; the next call is still held.
    assert!(server.methods("evaluateExpression").is_empty());
    assert!(!run.is_finished());
    pause.set(false);
    let summary = run.join().unwrap();
    assert_clean(&summary);
    assert_eq!(server.methods("evaluateExpression").len(), 1);
    let shot = max_ms(&summary, "shot");
    assert!((250.0..800.0).contains(&shot), "{shot}");
}

/// Page-load and interaction events as Chromium sends them on the page's CDP session, for
/// [`REQUESTS`]' `emit`: a navigation (its document request, committed by `init`) and what
/// follows it, at `ms` after its start on Chromium's clocks.
const PAGE_EVENTS: &str = r#"
    const nav = (id, path) => [...request(id, path, {type: "Document"}).map(([m, p]) => [m, m === "Network.requestWillBeSent" ? {...p, loaderId: id} : p]),
        ["Page.frameNavigated", {frame: {id: "MAIN", loaderId: id, url: "http://127.0.0.1:9" + path}}]];
    const life = (id, name, ms) => ["Page.lifecycleEvent", {frameId: "MAIN", loaderId: id, name, timestamp: 10 + ms / 1000}];
    const lcp = ms => ["PerformanceTimeline.timelineEventAdded", {event: {frameId: "MAIN", type: "largest-contentful-paint", time: wall + ms / 1000, lcpDetails: {renderTime: wall + ms / 1000, loadTime: 0, size: 100, nodeId: 3}}}];
    const shift = (ms, value) => ["PerformanceTimeline.timelineEventAdded", {event: {frameId: "MAIN", type: "layout-shift", time: wall + ms / 1000, layoutShiftDetails: {value, hadRecentInput: false, lastInputTime: 0, sources: []}}}];
    const bound = (...m) => ["Runtime.bindingCalled", {name: "__btPageMetric", payload: JSON.stringify(m), executionContextId: 2}];
    const load = (id, path) => [...nav(id, path), life(id, "DOMContentLoaded", 120), life(id, "load", 150), life(id, "firstContentfulPaint", 100), lcp(200), shift(300, 0.05)];
"#;

/// The custom rows of a run's CSV file (millisecond precision): (name, transaction, elapsed in ms).
fn custom_rows(
    dir: &bt_test_support::TestDir,
    loaded: &bt_plan::load::Loaded,
    server: &Server,
) -> (Summary, Vec<(String, String, f64)>) {
    let csv = (0..)
        .map(|n| dir.join(format!("metrics-{n}.csv")))
        .find(|path| !path.exists())
        .unwrap();
    let summary = run(
        loaded,
        Options::new()
            .browser_endpoint(&server.url)
            .sink(Arc::new(bt_writer_csv::Sink::new(csv.clone()))),
    )
    .unwrap();
    let text = std::fs::read_to_string(&csv).unwrap();
    let rows = text
        .lines()
        .skip(1)
        .filter_map(|line| {
            let f: Vec<&str> = line.split(',').collect();
            (f[1] == "custom").then(|| {
                (
                    f[2].to_owned(),
                    f[3].to_owned(),
                    f[6].parse::<f64>().unwrap(),
                )
            })
        })
        .collect();
    (summary, rows)
}

fn sent_methods(server: &Server) -> Vec<String> {
    server
        .methods("send")
        .iter()
        .map(|m| m["params"]["method"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn page_metrics_are_custom_samples_of_the_transaction_their_page_load_or_interaction_started_in() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-page-metrics");
    let body = format!(
        r#"{REQUESTS}{PAGE_EVENTS}
        await vu.transaction("Home", () => emit(load("h", "/home")));
        // An interaction without a navigation: its INP, here, where it started.
        await vu.transaction("Click", () => emit([bound("i", 500), bound("e", 7, 136, 500), bound("e", 7, 120, 500.1)]));
        // The next page load commits: Home's LCP and CLS are final now, under Home.
        await vu.transaction("Next", () => emit(nav("n", "/next"), [life("n", "firstContentfulPaint", 80)]));
        // The iteration ends: Next's page load is final with it (no LCP came; CLS 0).
        "#
    );
    let all = json!(["FCP", "LCP", "CLS", "INP", "DOMContentLoaded", "Load"]);
    let loaded = plan(
        &dir,
        &body,
        json!({"browser": true, "overrides": {"browser": {"metrics": all}}}),
        json!({"flow": "main", "loops": 1}),
    );
    let (summary, rows) = custom_rows(&dir, &loaded, &server);
    assert_clean(&summary);
    let got: Vec<(&str, &str, f64)> = rows
        .iter()
        .map(|(n, t, ms)| (n.as_str(), t.as_str(), *ms))
        .collect();
    assert_eq!(
        got,
        [
            ("DOMContentLoaded", "Home", 120.0),
            ("Load", "Home", 150.0),
            ("FCP", "Home", 100.0),
            ("LCP", "Home", 200.0),
            // A score, times 1000.
            ("CLS", "Home", 50.0),
            ("INP", "Click", 136.0),
            ("FCP", "Next", 80.0),
            ("CLS", "Next", 0.0),
        ],
        "{rows:#?}"
    );
    // No request among them: the requests are the three documents.
    assert_eq!(summary.requests(), 3);
    assert_eq!(count(&summary, "FCP"), 2);
    // What all of them switch on, once per page.
    let sent = sent_methods(&server);
    for method in [
        "Page.enable",
        "Page.setLifecycleEventsEnabled",
        "PerformanceTimeline.enable",
        "Runtime.enable",
        "Runtime.addBinding",
        "Page.addScriptToEvaluateOnNewDocument",
    ] {
        assert_eq!(
            sent.iter().filter(|m| *m == method).count(),
            1,
            "{method}: {sent:?}"
        );
    }

    // The default set: all but INP, without the script and the Runtime domain.
    let server = crate::server(None);
    let loaded = plan(
        &dir,
        &body,
        json!({"browser": true}),
        json!({"flow": "main", "loops": 1}),
    );
    let (_, rows) = custom_rows(&dir, &loaded, &server);
    let names: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(
        names,
        [
            "DOMContentLoaded",
            "Load",
            "FCP",
            "LCP",
            "CLS",
            "FCP",
            "CLS"
        ],
        "{rows:#?}"
    );
    let sent = sent_methods(&server);
    assert!(
        !sent
            .iter()
            .any(|m| m.starts_with("Runtime.") || m == "Page.addScriptToEvaluateOnNewDocument"),
        "{sent:?}"
    );
}

#[test]
fn a_selection_records_only_its_metrics_and_switches_on_only_what_they_need() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-page-metrics-selected");
    let body = format!(
        r#"{REQUESTS}{PAGE_EVENTS}
        await vu.transaction("Home", () => emit(load("h", "/home"), [bound("i", 500), bound("e", 7, 136, 500)]));
        "#
    );
    let loaded = plan(
        &dir,
        &body,
        json!({"browser": true, "overrides": {"browser": {"metrics": ["LCP"]}}}),
        json!({"flow": "main", "loops": 1}),
    );
    let (summary, rows) = custom_rows(&dir, &loaded, &server);
    assert_clean(&summary);
    assert_eq!(
        rows,
        [("LCP".to_owned(), "Home".to_owned(), 200.0)],
        "{rows:#?}"
    );
    let sent = sent_methods(&server);
    assert!(
        sent.contains(&"PerformanceTimeline.enable".to_owned()),
        "{sent:?}"
    );
    for off in [
        "Page.setLifecycleEventsEnabled",
        "Runtime.enable",
        "Page.addScriptToEvaluateOnNewDocument",
    ] {
        assert!(!sent.contains(&off.to_owned()), "{off}: {sent:?}");
    }
    let timeline = server
        .methods("send")
        .into_iter()
        .find(|m| m["params"]["method"] == "PerformanceTimeline.enable")
        .unwrap();
    assert_eq!(
        timeline["params"]["params"]["eventTypes"],
        json!(["largest-contentful-paint"])
    );

    // Off: no page events at all, and no custom sample.
    let server = crate::server(None);
    for off in [json!(false), json!([])] {
        let loaded = plan(
            &dir,
            &body,
            json!({"browser": true, "overrides": {"browser": {"metrics": off}}}),
            json!({"flow": "main", "loops": 1}),
        );
        let (summary, rows) = custom_rows(&dir, &loaded, &server);
        assert_clean(&summary);
        assert_eq!(rows, []);
    }
    assert!(
        sent_methods(&server)
            .iter()
            .all(|m| m == "Page.getFrameTree" || m == "Network.enable")
    );
}

#[test]
fn a_retry_reporting_its_last_attempt_keeps_only_that_attempts_page_metrics() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-page-metrics-retry");
    let body = format!(
        r#"{REQUESTS}{PAGE_EVENTS}
        let attempt = 0;
        await vu.retry({{times: 1, report: "last"}}, async () => {{
            attempt++;
            await vu.transaction("Open", () => emit(load("a" + attempt, "/a" + attempt)));
            if (attempt === 1) throw new Error("again");
        }});
        "#
    );
    let loaded = plan(
        &dir,
        &body,
        json!({"browser": true}),
        json!({"flow": "main", "loops": 1}),
    );
    let (summary, rows) = custom_rows(&dir, &loaded, &server);
    assert_eq!(summary.script_errors, 0, "{rows:#?}");
    // The first attempt's page load, finalised as the second's commits, went with its attempt.
    let names: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(
        names,
        ["DOMContentLoaded", "Load", "FCP", "LCP", "CLS"],
        "{rows:#?}"
    );
}

#[test]
fn a_user_stopped_mid_iteration_keeps_the_page_metrics_measured_so_far() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-page-metrics-stop");
    let body = format!(
        r#"{REQUESTS}{PAGE_EVENTS}
        await vu.transaction("Open", () => emit(load("s", "/s")));
        vu.stop("test");
        "#
    );
    let loaded = plan(
        &dir,
        &body,
        json!({"browser": true}),
        json!({"flow": "main", "loops": 1}),
    );
    let (_, rows) = custom_rows(&dir, &loaded, &server);
    let names: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(
        names,
        ["DOMContentLoaded", "Load", "FCP", "LCP", "CLS"],
        "{rows:#?}"
    );
}

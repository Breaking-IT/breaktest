//! Browser flows against an in-process stand-in for a Playwright browser server: no browser
//! runs. The stand-in answers `initialize`, `newContext` and `newPage` with what a real
//! Playwright 1.65.1 server sent (`browser/playwright-1.65.1.json`), answers `screenshot`
//! with a small image after [`SHOT_DELAY`] and a `click` on `#fail` with a timeout error, a
//! `goto` to `about:blank` or to a page of `https://shop.test` (which it reports as the
//! frame's navigation), and the calls in [`DONE`] with nothing; it never answers anything
//! else, so a call such as another `goto` stays pending (`__waitInfo__` has no answer from a
//! real server either).

use bt_engine::{EngineError, Options, Summary};
use futures_util::SinkExt;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const RECORDED: &str = include_str!("browser/playwright-1.65.1.json");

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

/// The timeout each `method` message the stand-in saw carries (in its metadata since
/// Playwright 1.59).
fn timeouts(server: &Server, method: &str) -> Vec<Value> {
    server
        .methods(method)
        .iter()
        .map(|m| m["metadata"]["timeout"].clone())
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
/// session, in order, before it answers. `page.evaluate("stats:{metrics, elements}")` sets what
/// `Performance.getMetrics` answers from then on (`metrics`: `{ name: value }`) and the
/// element count a `Runtime.evaluate` of `getElementsByTagName` gives (`page`). Other
/// messages: `None`.
fn cdp(
    message: &Value,
    session: &mut Option<String>,
    headless: bool,
    page: &mut Value,
) -> Option<Vec<Value>> {
    let id = message["id"].clone();
    match message["method"].as_str()? {
        "screenshot" if page["failShot"] == true => Some(vec![json!({
            "id": id, "error": {"error": {"name": "Error", "message": "page navigating", "stack": ""}}
        })]),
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
            let expression = params["params"]["expression"].as_str().unwrap_or("");
            let result = match params["method"].as_str()? {
                "Page.getFrameTree" => json!({"frameTree": {"frame": {"id": "MAIN"}}}),
                "Page.captureScreenshot" if page["cdpShot"] == true => {
                    use base64::Engine;
                    assert_eq!(params["params"]["format"], "jpeg");
                    json!({"data": base64::engine::general_purpose::STANDARD.encode(image("jpeg"))})
                }
                "Performance.getMetrics" => {
                    let metrics: Vec<Value> = page["metrics"]
                        .as_object()
                        .map(|m| {
                            m.iter()
                                .map(|(name, value)| json!({"name": name, "value": value}))
                                .collect()
                        })
                        .unwrap_or_default();
                    json!({"metrics": metrics})
                }
                "Runtime.evaluate" if expression.contains("getElementsByTagName") => {
                    match page["elements"].as_u64() {
                        Some(n) => json!({"result": {"type": "number", "value": n}}),
                        None => json!({}),
                    }
                }
                "Browser.getVersion" if headless => json!({"userAgent": HEADLESS_UA}),
                "Runtime.evaluate" if headless => {
                    json!({"result": {"type": "string", "value": HEADLESS_PROBE}})
                }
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
            if let Some(state) = expression
                .strip_prefix("stats:")
                .and_then(|state| serde_json::from_str::<Value>(state).ok())
            {
                *page = state;
            }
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

/// The start of an 800×600 image of `kind` (`png`, `jpeg` or `webp`), as far as its size is read.
fn image(kind: &str) -> Vec<u8> {
    if kind == "jpeg" {
        // SOI, an APP0 segment, then SOF0 with height 600 and width 800, and EOI.
        return vec![
            0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0, 0xff, 0xc0, 0, 11, 8, 0x02, 0x58, 0x03, 0x20, 1, 1,
            0x11, 0, 0xff, 0xd9,
        ];
    }
    if kind == "webp" {
        // RIFF header, then a lossy `VP8 ` frame with width 800 and height 600.
        let mut webp = b"RIFF\0\0\0\0WEBPVP8 \0\0\0\0".to_vec();
        webp.extend_from_slice(&[0x50, 0x02, 0, 0x9d, 0x01, 0x2a, 0x20, 0x03, 0x58, 0x02]);
        return webp;
    }
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend_from_slice(&800u32.to_be_bytes());
    png.extend_from_slice(&600u32.to_be_bytes());
    png
}

/// Calls the stand-in answers with an empty result: those a new user's reset makes, and the
/// context settings the flows of these tests change.
const DONE: &[&str] = &[
    "fill",
    "waitForSelector",
    "waitForTimeout",
    "clearCookies",
    "updateSubscription",
    "setExtraHTTPHeaders",
    "emulateMedia",
    "grantPermissions",
    "setOffline",
];

/// The stand-in's answers that are not recorded ones: a screenshot, and a failing click whose
/// message and call log carry ANSI colour codes, as Playwright's do.
async fn answer(message: &Value) -> Option<Vec<Value>> {
    use base64::Engine;
    let id = message["id"].clone();
    let method = message["method"].as_str()?;
    if DONE.contains(&method) {
        return Some(vec![json!({"id": id, "result": {}})]);
    }
    match method {
        "goto" => {
            let url = message["params"]["url"].as_str()?;
            if url != "about:blank" && !url.starts_with("https://shop.test") {
                return None;
            }
            Some(vec![
                json!({"guid": message["guid"], "method": "navigated",
                    "params": {"url": url, "name": "", "newDocument": {}}}),
                json!({"id": id, "result": {}}),
            ])
        }
        // A page closes: it says so, then answers.
        "close" if message["guid"].as_str()?.starts_with("page@") => Some(vec![
            json!({"guid": message["guid"], "method": "close", "params": {}}),
            json!({"id": id, "result": {}}),
        ]),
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

/// What a real Chromium 145 headless shell on an arm Mac reports: its user agent, and what the
/// identity probe's page reads of it (`navigator.userAgent` and `getHighEntropyValues`).
const HEADLESS_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) HeadlessChrome/145.0.7632.6 Safari/537.36";
const HEADLESS_PROBE: &str = r#"{"ua":"Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) HeadlessChrome/145.0.7632.6 Safari/537.36","high":{"architecture":"arm","bitness":"64","brands":[{"brand":"Not:A-Brand","version":"99"},{"brand":"HeadlessChrome","version":"145"},{"brand":"Chromium","version":"145"}],"formFactors":["Desktop"],"fullVersionList":[{"brand":"Not:A-Brand","version":"99.0.0.0"},{"brand":"HeadlessChrome","version":"145.0.7632.6"},{"brand":"Chromium","version":"145.0.7632.6"}],"mobile":false,"model":"","platform":"macOS","platformVersion":"27.0.1","uaFullVersion":"145.0.7632.6","wow64":false}}"#;

/// The stand-in. With `refusal`, it answers every upgrade with that response instead. Its
/// browser reports no headless identity (`Browser.getVersion` answers `{}`), as a headed one.
fn server(refusal: Option<&'static str>) -> Server {
    serve(refusal, false)
}

/// The stand-in as a headless shell: `Browser.getVersion` and the identity probe's evaluation
/// answer what a real one reports.
fn headless_server() -> Server {
    serve(None, true)
}

fn serve(refusal: Option<&'static str>, headless: bool) -> Server {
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
                        // What its page's `Performance.getMetrics` answers (`stats:`).
                        let mut page = Value::Null;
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
                            let answered = match cdp(&message, &mut session, headless, &mut page)
                            {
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
    let summary = run(&loaded, Options::new().browser_endpoint(&server.url)).unwrap();
    assert_clean(&summary);
    assert_eq!(count(&summary, "open"), 2);
    // The probe and two users, each with the version bt speaks.
    let agents = server.seen.lock().unwrap().agents.clone();
    assert_eq!(agents.len(), 3, "{agents:?}");
    assert!(
        agents.iter().all(|a| a.starts_with("Playwright/1.65.1")),
        "{agents:?}"
    );
    let contexts = server.methods("newContext");
    assert_eq!(contexts.len(), 2);
    // Certificates are not checked by default, in the browser too.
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
        .methods("__waitInfo__")
        .iter()
        .map(|m| m["params"]["phase"].as_str().unwrap().to_owned())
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
    assert!(
        message(Options::new().browser_endpoint("ws://127.0.0.1:0/")).contains("cannot connect")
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
    let loaded = plan(
        &dir,
        r#"
        await vu.transaction("started", async () => {});
        if (vu.iteration === 0) {
            await vu.page();
        } else {
            await vu.parallel([
                () => vu.get("http://127.0.0.1:0/", {name: "refused"}),
                async () => {
                    await vu.sleep("300ms");
                    const page = await vu.page();
                    await page.goto("http://127.0.0.1:9/never");
                },
            ]);
        }
        "#,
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

    // The profile's settings, and unchecked certificates and the profile's base URL by default.
    let first = server(None);
    let dir = bt_test_support::TestDir::new("browser-settings-profile");
    let loaded = plan_with(
        &dir,
        body,
        flow(json!({})),
        workload.clone(),
        profile.clone(),
    );
    let summary = run(&loaded, Options::new().browser_endpoint(&first.url)).unwrap();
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

    // A flow's overrides replace field by field; the rest stays the profile's. With
    // `--verify-tls` the context accepts invalid certificates only when it says so.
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
    let summary = run(
        &loaded,
        Options::new()
            .browser_endpoint(&stand_in.url)
            .verify_tls(true),
    )
    .unwrap();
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

/// `--viewport` (the run's `viewport` option) sizes the page of every browser flow, over the
/// profile's and the flow's `viewport`; the other settings stay as they are.
#[test]
fn a_run_viewport_replaces_the_viewport_of_every_flow() {
    let size = bt_plan::model::BrowserViewport {
        width: 390,
        height: 844,
    };
    let profile = json!({"p": {"browser": {
        "viewport": {"width": 800, "height": 600},
        "context": {"locale": "nl-NL"},
    }}});
    let workload = json!({"flow": "main", "loops": 1});
    let flow = json!({"browser": true, "overrides": {"browser": {"viewport": {"width": 1920, "height": 1080}}}});
    for (name, flow) in [("profile", json!({"browser": true})), ("flow", flow)] {
        let server = server(None);
        let dir = bt_test_support::TestDir::new(&format!("browser-run-viewport-{name}"));
        let loaded = plan_with(&dir, CALLS, flow, workload.clone(), profile.clone());
        let summary = run(
            &loaded,
            Options::new().browser_endpoint(&server.url).viewport(size),
        )
        .unwrap();
        assert_clean(&summary);
        let contexts = server.methods("newContext");
        assert_eq!(contexts.len(), 1, "{name}");
        let params = &contexts[0]["params"];
        assert_eq!(
            params["viewport"],
            json!({"width": 390, "height": 844}),
            "{name}"
        );
        assert_eq!(params["locale"], "nl-NL", "{name}");
    }

    // Without settings too.
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-run-viewport-none");
    let loaded = plan(&dir, CALLS, json!({"browser": true}), workload);
    let summary = run(
        &loaded,
        Options::new().browser_endpoint(&server.url).viewport(size),
    )
    .unwrap();
    assert_clean(&summary);
    let params = &server.methods("newContext")[0]["params"];
    assert_eq!(params["viewport"], json!({"width": 390, "height": 844}));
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
    // bt's default: certificates are not checked.
    assert_eq!(params["ignoreHTTPSErrors"], true);
    assert_eq!(timeouts(&server, "click"), [json!(30000)]);
    assert_eq!(timeouts(&server, "goto"), [json!(30000)]);
}

/// `--verify-tls`, or the profile's `http.verifyCertificates`, makes the browser check
/// certificates; a context's own `ignoreHTTPSErrors` still wins either way.
#[test]
fn verifying_certificates_reaches_the_browser_context() {
    let workload = json!({"flow": "main", "loops": 1});
    let ignore =
        |server: &Server| server.methods("newContext")[0]["params"]["ignoreHTTPSErrors"].clone();

    let stand_in = server(None);
    let dir = bt_test_support::TestDir::new("browser-verify-tls-flag");
    let loaded = plan(&dir, CALLS, json!({"browser": true}), workload.clone());
    let summary = run(
        &loaded,
        Options::new()
            .browser_endpoint(&stand_in.url)
            .verify_tls(true),
    )
    .unwrap();
    assert_clean(&summary);
    assert_eq!(ignore(&stand_in), false);

    let stand_in = server(None);
    let dir = bt_test_support::TestDir::new("browser-verify-tls-profile");
    let profile = json!({"p": {"http": {"verifyCertificates": true}}});
    let loaded = plan_with(
        &dir,
        CALLS,
        json!({"browser": true}),
        workload.clone(),
        profile,
    );
    let summary = run(&loaded, Options::new().browser_endpoint(&stand_in.url)).unwrap();
    assert_clean(&summary);
    assert_eq!(ignore(&stand_in), false);

    // Not verifying, a context that asks for checks gets them.
    let stand_in = server(None);
    let dir = bt_test_support::TestDir::new("browser-verify-tls-context");
    let loaded = plan(
        &dir,
        CALLS,
        json!({"browser": true, "overrides": {"browser": {"context": {"ignoreHTTPSErrors": false}}}}),
        workload,
    );
    let summary = run(&loaded, Options::new().browser_endpoint(&stand_in.url)).unwrap();
    assert_clean(&summary);
    assert_eq!(ignore(&stand_in), false);
}

/// A stand-in for Node running bt's launcher: a shell script that ignores its arguments and
/// runs `script`. `$MARKER` is a file beside it the script may write.
#[cfg(unix)]
fn fake_node(
    dir: &bt_test_support::TestDir,
    script: &str,
) -> (bt_engine::BrowserLaunch, std::path::PathBuf) {
    let node = dir.join("node");
    let marker = dir.join("marker");
    bt_test_support::write_script(
        &node,
        &format!("#!/bin/sh\nMARKER='{}'\n{script}\n", marker.display()),
    );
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

/// How stopping a browser server ends, for a fake launcher that runs `then` once its stdin
/// closes.
#[cfg(unix)]
fn stopping(dir: &bt_test_support::TestDir, then: &str) -> Result<(), String> {
    let (launch, _) = fake_node(
        dir,
        &format!("echo '{{\"endpoint\":\"ws://127.0.0.1:9/\"}}'\ncat >/dev/null\n{then}"),
    );
    let mut servers = bt_engine::BrowserServers::start(&launch, 1, Arc::new(|_| {})).unwrap();
    servers.stop()
}

/// A launcher that has closed its browser ends itself with SIGKILL on Unix, after printing the
/// exit code that kill stands for: a stop that ends so is a success. A SIGKILL without that
/// line, a crash or another exit code is a failure.
#[cfg(unix)]
#[test]
fn a_launcher_that_kills_itself_after_saying_its_exit_code_stopped_with_that_code() {
    let dir = bt_test_support::TestDir::new("browser-launcher-exiting");
    assert_eq!(stopping(&dir, "exit 0"), Ok(()));
    assert_eq!(stopping(&dir, "echo '{\"exiting\":0}'\nkill -9 $$"), Ok(()));
    for (then, expected) in [
        ("kill -9 $$", "SIGKILL"),
        ("echo '{\"exiting\":3}'\nkill -9 $$", "exit status: 3"),
        // Only a SIGKILL stands for the exit code.
        ("echo '{\"exiting\":0}'\nkill -SEGV $$", "SIGSEGV"),
        ("echo 'out of memory' >&2\nexit 1", "out of memory"),
    ] {
        let message = stopping(&dir, then).unwrap_err();
        assert!(
            message.starts_with("the browser server did not stop cleanly: the launcher exited")
                && message.contains(expected),
            "{then}: {message}"
        );
    }
}

/// A launcher killed by someone else during the run is reported as a kill.
#[cfg(unix)]
#[test]
fn a_launcher_killed_during_the_run_is_reported_as_killed() {
    let dir = bt_test_support::TestDir::new("browser-launcher-killed");
    // `exec`: the launcher's pid is the one process that holds its standard output.
    let (launch, _) = fake_node(
        &dir,
        "echo '{\"endpoint\":\"ws://127.0.0.1:9/\"}'\nexec sleep 60",
    );
    let (told, heard) = std::sync::mpsc::channel();
    let told = Mutex::new(told);
    let on_exit = Arc::new(move |message: String| {
        let _ = told.lock().unwrap().send(message);
    });
    let mut servers = bt_engine::BrowserServers::start(&launch, 1, on_exit).unwrap();
    let pid = servers.pids()[0].to_string();
    let killed = std::process::Command::new("kill")
        .args(["-9", &pid])
        .status()
        .unwrap();
    assert!(killed.success());
    let message = heard
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    assert!(message.contains("SIGKILL"), "{message}");
    let stopped = servers.stop().unwrap_err();
    assert!(stopped.contains("SIGKILL"), "{stopped}");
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
    const begin = (id, path, {type = "Image", wallTime = wall} = {}) => [["Network.requestWillBeSent", {requestId: id,
        frameId: "MAIN", type, timestamp: 10, wallTime,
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

/// The DevTools methods the engine sent, in order.
fn cdp_methods(server: &Server) -> Vec<String> {
    server
        .methods("send")
        .iter()
        .map(|m| m["params"]["method"].as_str().unwrap().to_owned())
        .collect()
}

/// The `goto` calls to `url`.
fn gotos(server: &Server, url: &str) -> usize {
    server
        .methods("goto")
        .iter()
        .filter(|m| m["params"]["url"] == url)
        .count()
}

/// Each new user after the first takes over the session of the one before: the same socket,
/// context, page and DevTools session, reset before its first browser call. The previous
/// user's listeners and timeouts are gone, what its page had under way is no sample, and the
/// storage of the origins its page visited is cleared.
#[test]
fn a_new_user_takes_over_the_reset_session_of_the_user_before() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-handover");
    let body = format!(
        r#"{REQUESTS}
        if (vu.id > 1) {{
            if (page.url() !== "about:blank") throw new Error("the page is at " + page.url());
            if (page.listenerCount("dialog")) throw new Error("the previous user's listener is left");
            if (page.mainFrame().listenerCount("custom")) throw new Error("the previous user's frame listener is left");
            if (page._timeoutSettings._defaultTimeout !== undefined) throw new Error("the previous user's timeout is left");
            // What the page of the user before had under way finishes now.
            await emit(end("left" + (vu.id - 1)));
        }}
        page.on("dialog", dialog => dialog.dismiss());
        // The frame may have no listener table at all when the session is created.
        page.mainFrame().on("custom", () => {{}});
        page.setDefaultTimeout(1234);
        await page.goto("https://shop.test/cart");
        await vu.transaction("visit", () => emit(request("1", "/visit")));
        await emit(begin("left" + vu.id, "/left"));
        "#
    );
    let loaded = plan(
        &dir,
        &body,
        json!({"browser": true, "overrides": {"browser": {"newUserContext": "reset"}}}),
        json!({"flow": "main", "loops": 3}),
    );
    let (summary, rows) = run_csv(&dir, &loaded, &server);
    assert_clean(&summary);
    assert_eq!(count(&summary, "visit"), 3);
    assert_eq!(count(&summary, "GET /visit"), 3);
    assert_eq!(count(&summary, "GET /left"), 0, "{rows:#?}");
    // The probe and one socket for the three users.
    assert_eq!(server.seen.lock().unwrap().agents.len(), 2);
    assert_eq!(server.methods("newContext").len(), 1);
    assert_eq!(server.methods("newPage").len(), 1);
    assert_eq!(server.methods("newCDPSession").len(), 1);
    // The reset of the second and third user.
    assert_eq!(gotos(&server, "about:blank"), 2);
    assert_eq!(server.methods("clearCookies").len(), 2);
    let sent = cdp_methods(&server);
    for method in ["Network.clearBrowserCache", "Page.resetNavigationHistory"] {
        assert_eq!(sent.iter().filter(|m| *m == method).count(), 2, "{sent:?}");
    }
    let cleared: Vec<Value> = server
        .methods("send")
        .iter()
        .filter(|m| m["params"]["method"] == "Storage.clearDataForOrigin")
        .map(|m| m["params"]["params"].clone())
        .collect();
    assert_eq!(
        cleared,
        vec![json!({"origin": "https://shop.test", "storageTypes": "all"}); 2]
    );
    // The page was set up once: its DevTools domains are not enabled again.
    assert_eq!(sent.iter().filter(|m| *m == "Network.enable").count(), 1);
}

/// A user that does something to its context or page that the reset cannot undo hands nothing
/// on: the next user gets a new socket and context, as without the hand-over. The user after
/// that takes over the clean one again.
#[test]
fn a_session_the_reset_cannot_restore_is_not_handed_on() {
    for (taint, what) in [
        (
            "await (await vu.browserContext()).setExtraHTTPHeaders({'x-user': '1'});",
            "context",
        ),
        ("await page.emulateMedia({colorScheme: 'dark'});", "page"),
    ] {
        let server = server(None);
        let dir = bt_test_support::TestDir::new("browser-taint");
        let body = format!(
            "const page = await vu.page();\nif (vu.id === 1) {{ {taint} }}\nawait vu.transaction('done', async () => {{}});"
        );
        let loaded = plan(
            &dir,
            &body,
            json!({"browser": true, "overrides": {"browser": {"newUserContext": "reset"}}}),
            json!({"flow": "main", "loops": 3}),
        );
        let summary = run(&loaded, Options::new().browser_endpoint(&server.url)).unwrap();
        assert_clean(&summary);
        assert_eq!(count(&summary, "done"), 3);
        assert_eq!(server.methods("newContext").len(), 2, "{what}");
        assert_eq!(server.seen.lock().unwrap().agents.len(), 3, "{what}");
        assert_eq!(gotos(&server, "about:blank"), 1, "{what}");
    }
}

/// With `newUserContext: "reset"`, only a context made with the same settings is taken over:
/// setup flows one after the other share it while their settings agree. With the default,
/// `new`, every new user gets its own socket and context.
#[test]
fn settings_decide_whether_a_new_user_takes_over_a_context() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-handover-settings");
    let flow = |viewport: u32| {
        let mut flow = bt_plan::json::script_flow(&bt_plan::json::flow_script(
            "const page = await vu.page();\nawait vu.transaction('open', async () => {});",
        ));
        flow["browser"] = json!(true);
        flow["overrides"] = json!({"browser": {"viewport": {"width": viewport, "height": 600}, "newUserContext": "reset"}});
        flow
    };
    let plan = json!({
        "version": 3,
        "name": "Browser flows",
        "flows": {"a": flow(800), "b": flow(800), "c": flow(900), "main": flow(800)},
        "tests": {"test": {"duration": "1m", "setup": ["a", "b", "c"],
            "flows": [{"flow": "main", "loops": 1}]}},
    });
    let loaded = bt_plan::from_json(&dir.join("plan.json"), &plan);
    let summary = run(&loaded, Options::new().browser_endpoint(&server.url)).unwrap();
    assert_clean(&summary);
    assert_eq!(count(&summary, "open"), 4);
    // `a` and `b` share one; `c` and the workload's user (on another worker) each have their own.
    let widths: Vec<Value> = server
        .methods("newContext")
        .iter()
        .map(|c| c["params"]["viewport"]["width"].clone())
        .collect();
    assert_eq!(widths.len(), 3, "{widths:?}");
    assert_eq!(widths.iter().filter(|w| **w == 900).count(), 1);
    assert_eq!(gotos(&server, "about:blank"), 1);

    // The default, `new`: a socket and context per user.
    let server = self::server(None);
    let dir = bt_test_support::TestDir::new("browser-handover-off");
    let loaded = self::plan(
        &dir,
        "const page = await vu.page();\nawait vu.transaction('open', async () => {});",
        json!({"browser": true}),
        json!({"flow": "main", "loops": 3}),
    );
    let summary = run(&loaded, Options::new().browser_endpoint(&server.url)).unwrap();
    assert_clean(&summary);
    assert_eq!(count(&summary, "open"), 3);
    assert_eq!(server.methods("newContext").len(), 3);
    assert_eq!(server.seen.lock().unwrap().agents.len(), 4);
    assert_eq!(gotos(&server, "about:blank"), 0);
    assert!(server.methods("clearCookies").is_empty());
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
        // Started in a transaction, its start read only after it ended: by its start time,
        // still that transaction's, whether another one is open by then or none is.
        let started;
        await vu.transaction("early", async () => {{ started = begin("8", "/early", {{wallTime: Date.now() / 1000}}); await vu.sleep("20ms"); }});
        await vu.transaction("next", () => emit(started, end("8")));
        await vu.transaction("last", async () => {{ started = begin("9", "/last", {{wallTime: Date.now() / 1000}}); await vu.sleep("20ms"); }});
        await emit(started, end("9"));
        // One that started after its transaction ended is not its.
        await vu.transaction("before", () => vu.sleep("20ms"));
        await emit(request("10", "/after", {{wallTime: Date.now() / 1000}}));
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
        ("GET /early", "early"),
        ("GET /last", "last"),
        ("GET /after", ""),
    ]
    .iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect();
    assert_eq!(owners, expected, "{rows:#?}");
    // A transaction's bytes: its own requests' and its nested transactions', each once.
    let bytes: Vec<(String, String, u64, u64)> = std::fs::read_to_string(dir.join("results-0.csv"))
        .unwrap()
        .lines()
        .skip(1)
        .map(|line| {
            let f: Vec<&str> = line.split(',').collect();
            (
                f[1].into(),
                f[2].into(),
                f[9].parse().unwrap(),
                f[10].parse().unwrap(),
            )
        })
        .collect();
    let of = |kind: &str, name: &str| {
        let row = bytes.iter().find(|r| r.0 == kind && r.1 == name).unwrap();
        (row.2, row.3)
    };
    let request = of("request", "GET /inner");
    assert!(request.0 > 0 && request.1 == 80, "{bytes:#?}");
    let sum = |a: (u64, u64), b: (u64, u64)| (a.0 + b.0, a.1 + b.1);
    assert_eq!(of("transaction", "inner"), request);
    assert_eq!(
        of("transaction", "outer"),
        sum(request, of("request", "GET /outer"))
    );
    for (tx, path) in [("single", "/single"), ("block", "/common")] {
        assert_eq!(of("transaction", tx), of("request", &format!("GET {path}")));
    }
    assert_eq!(of("transaction", "left"), (0, 0));
    // A request that finished after its transaction ended keeps its name and adds to it
    // neither time nor bytes: the transaction's row was written when it ended.
    assert!(of("request", "GET /late").1 > 0);
    assert_eq!(of("transaction", "late"), (0, 0));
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
    // The browser's user agent once, for its identity: the stand-in names no headless one.
    assert_eq!(
        sent,
        [
            "Browser.getVersion",
            "Page.getFrameTree",
            "Network.enable",
            "Page.enable",
            "Page.setLifecycleEventsEnabled",
            "PerformanceTimeline.enable"
        ],
        "{sent:?}"
    );
}

/// A request of the browser fails only its own sample, with its true status: a subresource or a
/// main document answered 4xx or 5xx, or one that failed on the network. A cancelled one (the
/// page navigated away) is no sample. None fails its transaction or applies the error policy;
/// only what the flow throws does.
#[test]
fn a_failed_request_of_the_browser_fails_only_its_sample() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-failures");
    let body = format!(
        r##"{REQUESTS}
        const failed = (id, path, errorText) => [...begin(id, path),
            ["Network.loadingFailed", {{requestId: id, timestamp: 10.002, type: "Image", errorText}}]];
        await vu.transaction("images", () => emit(request("1", "/missing.png", {{status: 404}})));
        await vu.transaction("page", () => emit(request("2", "/broken", {{status: 500, type: "Document"}})));
        await vu.transaction("network", () => emit(failed("3", "/gone.png", "net::ERR_FAILED"),
            failed("4", "/left.png", "net::ERR_ABORTED")));
        // The flow goes on: nothing was thrown, and the error policy did not end it.
        await vu.transaction("after", () => emit(request("5", "/after")));
        // What the flow throws still fails its transaction, and ends the iteration.
        await vu.transaction("click", () => page.click("#fail"));
        await vu.transaction("never", () => emit(request("6", "/never")));
        "##
    );
    let loaded = plan(
        &dir,
        &body,
        json!({"browser": true}),
        json!({"flow": "main", "loops": 1}),
    );
    let (summary, rows) = run_csv(&dir, &loaded, &server);
    let ok = |kind: &str, name: &str| {
        rows.iter()
            .find(|r| r.0 == kind && r.1 == name)
            .unwrap_or_else(|| panic!("no {kind} {name}: {rows:#?}"))
            .3
    };
    assert!(!ok("request", "GET /missing.png"));
    assert!(!ok("request", "GET /broken"));
    assert!(!ok("request", "GET /gone.png"));
    assert!(!rows.iter().any(|r| r.1 == "GET /left.png"), "{rows:#?}");
    for passed in ["images", "page", "network", "after"] {
        assert!(ok("transaction", passed), "{passed}: {rows:#?}");
    }
    assert!(!ok("transaction", "click"));
    assert!(!rows.iter().any(|r| r.1 == "never"), "{rows:#?}");
    // Request-level errors, all of them of the browser: a validation passes on them.
    assert_eq!((summary.errors(), summary.browser_errors), (3, 3));
    assert_eq!(summary.script_errors, 1, "{:#?}", reasons(&summary));
}

/// The metrics the next tests record: all but INP.
const FIVE: [&str; 5] = ["FCP", "LCP", "CLS", "DOMContentLoaded", "Load"];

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
        // A failed document fails no attempt: only what the flow throws does.
        let tries = 0;
        await vu.retry({{times: 1, report: "last"}}, async () => {{
            tries++;
            await emit(request("d" + tries, "/doc" + tries, {{status: 500, type: "Document"}}));
        }});
        if (tries !== 1) throw new Error("the failed document failed its attempt: " + tries);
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
    assert!(names.contains(&"GET /doc1"), "{names:?}");
    assert!(!names.contains(&"GET /doc2"), "{names:?}");
}

#[test]
fn capture_false_attaches_no_devtools_session() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-no-capture");
    let body = format!(
        r#"{REQUESTS}
        await vu.transaction("quiet", () => emit(request("1", "/quiet")));
        await (await vu.browserContext()).newPage();
        "#
    );
    let loaded = plan_with(
        &dir,
        &body,
        json!({"browser": true, "overrides": {"browser": {"capture": false, "headlessIdentity": "headless"}}}),
        json!({"flow": "main", "loops": 1}),
        Value::Null,
    );
    let (summary, rows) = run_csv(&dir, &loaded, &server);
    assert_clean(&summary);
    assert!(server.methods("newCDPSession").is_empty());
    assert_eq!(owners(&rows), Vec::<(String, String)>::new());
    assert_eq!(count(&summary, "quiet"), 1);

    // With the default identity, the first page's session asks the browser's user agent; a
    // browser without a headless identity needs nothing more, then or for the next page.
    let server = crate::server(None);
    let loaded = plan_with(
        &dir,
        &body,
        json!({"browser": true, "overrides": {"browser": {"capture": false}}}),
        json!({"flow": "main", "loops": 1}),
        Value::Null,
    );
    let (summary, rows) = run_csv(&dir, &loaded, &server);
    assert_clean(&summary);
    assert_eq!(server.methods("newCDPSession").len(), 1);
    assert_eq!(sent_methods(&server), ["Browser.getVersion"]);
    assert_eq!(owners(&rows), Vec::<(String, String)>::new());
}

/// The `Emulation.setUserAgentOverride` a real Chromium 145 headless shell on an arm Mac gets:
/// what the same build reports headed.
fn regular_chrome() -> Value {
    json!({
        "userAgent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/145.0.0.0 Safari/537.36",
        "userAgentMetadata": {
            "brands": [{"brand": "Chromium", "version": "145"}, {"brand": "Not:A-Brand", "version": "99"}],
            "fullVersionList": [{"brand": "Chromium", "version": "145.0.7632.6"}, {"brand": "Not:A-Brand", "version": "99.0.0.0"}],
            "fullVersion": "145.0.7632.6", "platform": "macOS", "platformVersion": "27.0.1",
            "architecture": "arm", "model": "", "mobile": false, "bitness": "64", "wow64": false,
            "formFactors": ["Desktop"],
        },
    })
}

#[test]
fn a_headless_browser_identifies_as_regular_chrome_on_every_page_unless_told_otherwise() {
    let dir = bt_test_support::TestDir::new("browser-identity");
    // The user's page, a second page of its context, and a page of a context the flow makes.
    let body = r#"
        const page = await vu.page();
        await (await vu.browserContext()).newPage();
        const own = await (await vu.browser()).newContext({locale: "nl-NL"});
        await own.newPage();
        const agent = await (await vu.browser()).newContext({userAgent: "Mine/1.0"});
        await agent.newPage();
    "#;
    let identity =
        |server: &Server| -> Vec<Value> { sent_params(server, "Emulation.setUserAgentOverride") };
    for capture in [true, false] {
        let server = headless_server();
        let loaded = plan(
            &dir,
            body,
            json!({"browser": true, "overrides": {"browser": {"capture": capture}}}),
            json!({"flow": "main", "loops": 1}),
        );
        let (summary, _) = run_csv(&dir, &loaded, &server);
        assert_clean(&summary);
        // Once: the browser's user agent, then the probe's page at an https URL that the
        // probe answers itself.
        assert_eq!(sent_params(&server, "Browser.getVersion").len(), 1);
        assert_eq!(
            sent_params(&server, "Fetch.enable")[0],
            json!({"patterns": [{"urlPattern": "https://identity.bt.invalid/"}]})
        );
        assert_eq!(
            sent_params(&server, "Page.navigate"),
            [json!({"url": "https://identity.bt.invalid/"})]
        );
        // Every page but the one of the context with its own user agent: three.
        assert_eq!(
            identity(&server),
            vec![regular_chrome(); 3],
            "capture {capture}"
        );
        let attach = sent_params(&server, "Target.setAutoAttach");
        assert_eq!(attach.len(), 3);
        assert_eq!(attach[0]["flatten"], json!(false));
        assert_eq!(attach[0]["waitForDebuggerOnStart"], json!(true));
        assert_eq!(
            attach[0]["filter"][0],
            json!({"type": "worker", "exclude": true})
        );
        // Off, sessions for the identity alone: three pages and the probe's; on, capture's
        // session of the fourth page too.
        let sessions = server.methods("newCDPSession").len();
        assert_eq!(sessions, if capture { 5 } else { 4 }, "capture {capture}");
        assert_eq!(sent_params(&server, "Network.enable").is_empty(), !capture);
    }

    // `headless`: no session, no override.
    let server = headless_server();
    let loaded = plan(
        &dir,
        body,
        json!({"browser": true, "overrides": {"browser": {"capture": false, "headlessIdentity": "headless"}}}),
        json!({"flow": "main", "loops": 1}),
    );
    let (summary, _) = run_csv(&dir, &loaded, &server);
    assert_clean(&summary);
    assert!(server.methods("newCDPSession").is_empty());

    // The profile's own user agent: its context's pages keep it, as Playwright sends it; a
    // context the flow makes without one still identifies as regular Chrome.
    let server = headless_server();
    let loaded = plan_with(
        &dir,
        body,
        json!({"browser": true}),
        json!({"flow": "main", "loops": 1}),
        json!({"p": {"default": true, "browser": {"context": {"userAgent": "Profile/2.0"}}}}),
    );
    let (summary, _) = run_csv(&dir, &loaded, &server);
    assert_clean(&summary);
    assert_eq!(
        server.methods("newContext")[0]["params"]["userAgent"],
        "Profile/2.0"
    );
    assert_eq!(identity(&server), vec![regular_chrome()]);
}

#[test]
fn context_request_sends_the_user_agent_of_its_pages() {
    let dir = bt_test_support::TestDir::new("browser-identity-request");
    let body = r#"
        const context = await vu.browserContext();
        context.request.get("http://127.0.0.1:9/a");
        context.request.get("http://127.0.0.1:9/b", {headers: {"User-Agent": "Own/1"}});
        await vu.sleep("200ms");
    "#;
    let server = headless_server();
    let loaded = plan(
        &dir,
        body,
        json!({"browser": true}),
        json!({"flow": "main", "loops": 1}),
    );
    let (summary, _) = run_csv(&dir, &loaded, &server);
    assert_clean(&summary);
    let fetches = server.methods("fetch");
    let agent = |i: usize| -> Vec<Value> {
        fetches[i]["params"]["headers"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|h| {
                h["name"]
                    .as_str()
                    .unwrap()
                    .eq_ignore_ascii_case("user-agent")
            })
            .map(|h| h["value"].clone())
            .collect()
    };
    assert_eq!(fetches.len(), 2, "{fetches:?}");
    assert_eq!(agent(0), [regular_chrome()["userAgent"].clone()]);
    assert_eq!(agent(1), [json!("Own/1")]);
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
    assert_eq!((mime.as_str(), bytes), ("image/webp", image("webp")));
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
    // One screenshot per error, in the default format (lossy WebP) and time limit.
    let shots = server.methods("screenshot");
    assert_eq!(shots.len(), 3, "{shots:#?}");
    assert!(shots.iter().all(|m| m["params"]["type"] == "webp"
        && m["params"]["quality"] == 80
        && m["metadata"]["timeout"] == 5000));
    // The screenshot is no part of the transaction's duration.
    assert!(inner.elapsed < SHOT_DELAY, "{:?}", inner.elapsed);
    assert!(outer.elapsed < SHOT_DELAY, "{:?}", outer.elapsed);
}

/// A run's errors are grouped by their message: one whose screenshot could not be taken, or
/// that has no page left to take one of, keeps the message it has with a screenshot.
#[test]
fn a_run_keeps_the_error_message_when_its_screenshot_fails() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-shot-fails");
    let loaded = plan(
        &dir,
        r##"
        const page = await vu.page();
        await vu.transaction("shot", () => page.click("#fail")).catch(() => {});
        await page.evaluate('stats:{"failShot":true}');
        await vu.transaction("no shot", () => page.click("#fail")).catch(() => {});
        await vu.transaction("no page", async () => {
            const failure = await page.click("#fail").catch(e => e);
            await page.close();
            throw failure;
        }).catch(() => {});
        "##,
        json!({"browser": true}),
        json!({"flow": "main", "loops": 1}),
    );
    let rows = kept_transactions(&loaded, &server);
    let shot = transaction(&rows, "shot");
    assert!(shot.screenshot.is_some());
    for name in ["no shot", "no page"] {
        let failed = transaction(&rows, name);
        assert!(failed.screenshot.is_none(), "{failed:?}");
        assert_eq!(
            failed.detail.as_ref().unwrap().0,
            shot.detail.as_ref().unwrap().0,
            "{name}"
        );
    }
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

    // The format of each kind: PNG has no quality, WebP takes one (80 unless set).
    for (name, setting, kind, quality) in [
        ("png", json!({"type": "png"}), "png", None),
        ("webp", json!({"type": "webp"}), "webp", Some(80)),
        (
            "webp-set",
            json!({"type": "webp", "quality": 100}),
            "webp",
            Some(100),
        ),
        ("quality-only", json!({"quality": 60}), "webp", Some(60)),
    ] {
        let stand_in = server(None);
        let dir = bt_test_support::TestDir::new(&format!("browser-shots-{name}"));
        let loaded = plan(&dir, body, flow(setting), workload.clone());
        let rows = kept_transactions(&loaded, &stand_in);
        let (mime, bytes) = transaction(&rows, "pay").screenshot.clone().unwrap();
        assert_eq!(
            (mime, bytes),
            (format!("image/{kind}"), image(kind)),
            "{name}"
        );
        let params = &stand_in.methods("screenshot")[0]["params"];
        assert_eq!(
            (params["type"].as_str(), params["quality"].as_u64()),
            (Some(kind), quality),
            "{name}"
        );
    }

    // Only a CSV file: the error has nowhere to keep a screenshot.
    let csv = server(None);
    let dir = bt_test_support::TestDir::new("browser-shots-csv");
    let loaded = plan(&dir, body, json!({"browser": true}), workload);
    let (_, rows) = run_csv(&dir, &loaded, &csv);
    assert!(rows.iter().any(|r| r.1 == "pay" && !r.3), "{rows:#?}");
    assert!(csv.methods("screenshot").is_empty());
}

/// A main document that fails is no failure of its transaction: a check the flow makes on the
/// page it left is, and reports its own error with the page's screenshot.
#[test]
fn a_failed_document_fails_its_transaction_only_through_the_flow() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-document-error");
    let body = format!(
        r##"{REQUESTS}
        await vu.transaction("shown", () => emit(request("1", "/error-page", {{status: 500, type: "Document"}})));
        await vu.transaction("page", async () => {{
            await emit(request("2", "/broken", {{status: 500, type: "Document"}}));
            await page.click("#fail");
        }});
        "##
    );
    let loaded = plan(
        &dir,
        &body,
        json!({"browser": true}),
        json!({"flow": "main", "loops": 1}),
    );
    let rows = {
        let keeper = Keeper::default();
        run(
            &loaded,
            Options::new()
                .browser_endpoint(&server.url)
                .sink(Arc::new(keeper.clone())),
        )
        .unwrap();
        let rows = keeper.0.lock().unwrap().clone();
        rows.into_iter()
            .filter(|r| r.kind == bt_sink::Kind::Transaction)
            .collect::<Vec<_>>()
    };
    let shown = transaction(&rows, "shown");
    assert!(shown.ok && shown.detail.is_none(), "{shown:#?}");
    let page = transaction(&rows, "page");
    assert!(!page.ok);
    let (message, _, protocol) = page.detail.clone().unwrap();
    assert!(message.contains("Timeout 1000ms exceeded."), "{message:?}");
    assert_eq!(protocol, "browser");
    assert_eq!(page.screenshot.as_ref().unwrap().0, "image/webp");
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
            await page.evaluate('stats:{"failShot":true}');
            await vu.transaction("no-image", () => page.click("#fail")).catch(() => {});
            await page.evaluate('stats:{}');
            await vu.transaction("outer", async () => {
                await vu.transaction("inner", () => page.evaluate("1"));
            });
            await vu.transaction("idle", () => vu.sleep("10ms"));
            await vu.transaction("broken", () => page.click("#fail")).catch(() => {});
            await page.evaluate('stats:{"failShot":true,"cdpShot":true}');
            await vu.transaction("retry", () => page.click("#fail")).catch(() => {});
            await page.evaluate('stats:{"failShot":true}');
            await vu.transaction("fallback", () => page.click("#fail")).catch(() => {});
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
    assert!(event("no-image")["screenshot"].is_null());
    assert!(
        event("no-image")["error"]
            .as_str()
            .unwrap()
            .contains("Screenshot unavailable")
    );
    assert_eq!(event("broken")["screenshot"]["source"], "playwright");
    let retry = &event("retry")["screenshot"];
    assert_eq!(retry["source"], "cdp");
    assert!(retry["capturedAt"].as_u64().unwrap() > 0);
    let previous = &event("fallback")["screenshot"];
    assert_eq!(previous["source"], "previous");
    assert_eq!(previous["capturedAt"], retry["capturedAt"]);
    assert!(
        event("fallback")["error"]
            .as_str()
            .unwrap()
            .contains("previous transaction")
    );
    for name in ["outer", "inner", "broken", "retry", "fallback"] {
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
        // The marks and page metrics share one Page subscription.
        let enabled = server
            .methods("send")
            .iter()
            .filter(|m| m["params"]["method"] == "Page.enable")
            .count();
        assert_eq!(enabled, 1);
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

/// What the page-stats tests' flows start with: the stand-in's page, `counters(…)` as its
/// `Performance.getMetrics` gives them (seconds and counts, with fixed gauges), `stats(…)`
/// setting what it answers, `emit(…)` sending DevTools events, and `frame(…)` a long frame as
/// the page's stats script reports it. A validation does not wait for `vu.sleep`: each step
/// ends with a round trip (`settle`), after which every reading bt started before it (as an
/// event arrived or a transaction opened) has reached the stand-in, which answers in order.
const STATS: &str = r#"
    const page = await vu.page();
    const counters = (task, script, layout, style, layouts, styles) => ({TaskDuration: task, ScriptDuration: script,
        LayoutDuration: layout, RecalcStyleDuration: style, LayoutCount: layouts, RecalcStyleCount: styles,
        Nodes: 100, Documents: 2, Frames: 1, JSEventListeners: 7, JSHeapUsedSize: 1000, JSHeapTotalSize: 2000});
    const task = seconds => counters(seconds, 0.05, 0.01, 0.01, 1, 3);
    const settle = () => page.evaluate("1");
    const stats = async (metrics, elements) => { await page.evaluate("stats:" + JSON.stringify({metrics, elements})); await settle(); };
    const emit = async (...events) => { await page.evaluate("emit:" + JSON.stringify(events)); await settle(); };
    const frame = (epochMs, duration, blocking, scripts = [], href = "https://shop.test/checkout") =>
        ["Runtime.bindingCalled", {name: "__btPageStat", payload: JSON.stringify(["f", epochMs, duration, blocking, scripts, href]), executionContextId: 3}];
    // Past the millisecond the transaction opened in, as a real body would be.
    const busy = at => { while (Date.now() < at + 3) {} };
"#;

/// The flow of [`validation_events_show_page_stats_and_long_frames_of_their_transaction`].
fn stats_flow() -> String {
    format!(
        r#"{STATS}
        await stats(counters(1, 0.5, 0.1, 0.05, 10, 20), 50);
        await vu.transaction("plain", async () => {{
            await settle();
            await stats(counters(1.2, 0.6, 0.11, 0.06, 12, 25), 60);
        }});
        // A cross-site navigation: the new renderer process counts from zero.
        await vu.transaction("navigate", async () => {{
            await settle();
            await stats(counters(1.5, 0.8, 0.12, 0.07, 13, 26), 60);
            await emit(["Network.requestWillBeSent", {{requestId: "d", loaderId: "d", frameId: "MAIN", type: "Document",
                timestamp: 10, wallTime: Date.now() / 1000, request: {{url: "https://shop.test/checkout", method: "GET", headers: {{}}}}}}]);
            await stats(counters(0.002, 0.001, 0, 0, 0, 0), 0);
            await emit(["Page.frameNavigated", {{frame: {{id: "MAIN", loaderId: "d", url: "https://shop.test/checkout"}}}}]);
            await page.goto("https://shop.test/checkout");
            await stats(counters(0.1, 0.05, 0.01, 0.01, 1, 3), 80);
        }});
        await vu.transaction("outer", async () => {{
            await settle();
            await stats(task(0.3), 80);
            await vu.transaction("inner", async () => {{
                await settle();
                await stats(task(0.35), 80);
            }});
            await stats(task(0.5), 80);
        }});
        await vu.transaction("idle", async () => {{}});
        // A long frame that started in the transaction, and one that did not block.
        await vu.transaction("click", async () => {{
            const at = Date.now();
            await settle();
            await emit(frame(at, 319, 263.8, [["", "user-callback", "", "", 20],
                ["BUTTON#b.onclick", "event-listener", "https://shop.test/app.js", "onClick", 280]]), frame(at, 40, 0));
            busy(at);
        }});
        // One that arrives after the transaction it started in ended.
        let started;
        await vu.transaction("late", async () => {{ started = Date.now(); await settle(); busy(started); }});
        await emit(frame(started, 120, 70));
        // One that started outside any transaction.
        await emit(frame(Date.now(), 90, 40));
        "#
    )
}

/// In a validation run each transaction that used the browser shows the work of its page's
/// main thread and the page's state at its end (`browserStats`), across a renderer process that
/// counted again from zero, nested ones each their own; one that did not use it shows none.
/// Each long animation frame that blocked shows on the transaction open when it started
/// (`browserLongFrame`). A load run reads and installs nothing for them.
#[test]
fn validation_events_show_page_stats_and_long_frames_of_their_transaction() {
    let flow = json!({"browser": true, "overrides": {"browser": {"metrics": false}}});
    if std::env::var("BT_BROWSER_EVENTS_CHILD").is_ok() {
        let server = server(None);
        let dir = bt_test_support::TestDir::new("browser-validation-stats");
        let loaded = plan(
            &dir,
            &stats_flow(),
            flow,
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
        // Once per page: the counters on, the stats script in its own world.
        let sent = sent_methods(&server);
        assert_eq!(
            sent.iter().filter(|m| *m == "Performance.enable").count(),
            1,
            "{sent:?}"
        );
        assert_eq!(
            sent_params(&server, "Runtime.addBinding"),
            [json!({"name": "__btPageStat", "executionContextName": "__bt_stats"})]
        );
        let scripts = sent_params(&server, "Page.addScriptToEvaluateOnNewDocument");
        assert_eq!(scripts.len(), 1);
        assert_eq!(scripts[0]["worldName"], "__bt_stats");
        assert_eq!(scripts[0]["runImmediately"], true);
        return;
    }
    let events =
        child_output("validation_events_show_page_stats_and_long_frames_of_their_transaction");
    let tx = |name: &str| {
        events
            .iter()
            .find(|e| e["type"] == "sample" && e["kind"] == "transaction" && e["name"] == name)
            .unwrap_or_else(|| panic!("no {name}: {events:#?}"))
    };
    let stats_of = |name: &str| -> Vec<&Value> {
        let id = &tx(name)["transactionId"];
        events
            .iter()
            .filter(|e| e["type"] == "browserStats" && e["transactionId"] == *id)
            .collect()
    };
    let one = |name: &str| {
        let found = stats_of(name);
        assert_eq!(found.len(), 1, "{name}: {events:#?}");
        found[0]
    };
    let cpu = |e: &Value| {
        ["taskMs", "scriptMs", "layoutMs", "styleMs"].map(|k| e["cpu"][k].as_f64().unwrap())
    };
    let plain = one("plain");
    assert_eq!(cpu(plain), [200.0, 100.0, 10.0, 10.0], "{plain:#}");
    assert_eq!(
        (plain["layouts"].as_u64(), plain["styleRecalcs"].as_u64()),
        (Some(2), Some(5))
    );
    // Identified as a console entry is.
    assert_eq!(plain["transaction"], "plain");
    assert_eq!(plain["flowName"], "main");
    assert!(plain["flowId"].is_string());
    assert_eq!(plain["pages"][0]["page"], "about:blank");
    assert_eq!(plain["pages"][0]["elements"], 60);
    // The reset is seen: 0.3 s before the navigation, 0.002 s of the new process at its commit,
    // 0.098 s after it.
    let navigate = one("navigate");
    assert_eq!(cpu(navigate), [400.0, 250.0, 20.0, 20.0], "{navigate:#}");
    assert_eq!(
        (
            navigate["layouts"].as_u64(),
            navigate["styleRecalcs"].as_u64()
        ),
        (Some(2), Some(4))
    );
    assert_eq!(
        navigate["pages"],
        json!([{"page": "/checkout", "elements": 80, "nodes": 100, "listeners": 7, "documents": 2,
            "frames": 1, "heapUsed": 1000, "heapTotal": 2000}])
    );
    // Nested transactions: each its own span.
    assert_eq!(cpu(one("outer"))[0], 400.0);
    assert_eq!(cpu(one("inner"))[0], 50.0);
    assert!(stats_of("idle").is_empty(), "{events:#?}");
    assert_eq!(
        events
            .iter()
            .filter(|e| e["type"] == "browserStats")
            .count(),
        6,
        "{events:#?}"
    );

    // Long frames: the one that did not block is not shown.
    let frames: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] == "browserLongFrame")
        .collect();
    assert_eq!(frames.len(), 3, "{frames:#?}");
    let click = tx("click");
    assert_eq!(frames[0]["transactionId"], click["transactionId"]);
    assert_eq!(frames[0]["transaction"], "click");
    assert_eq!(frames[0]["flowName"], "main");
    assert_eq!(frames[0]["page"], "/checkout");
    assert_eq!(frames[0]["durationMs"].as_f64(), Some(319.0));
    assert_eq!(frames[0]["blockingMs"].as_f64(), Some(263.8));
    // Longest first, empty fields left out.
    assert_eq!(
        frames[0]["scripts"],
        json!([
            {"invoker": "BUTTON#b.onclick", "invokerType": "event-listener", "url": "https://shop.test/app.js",
                "function": "onClick", "durationMs": 280},
            {"invokerType": "user-callback", "durationMs": 20},
        ])
    );
    // On the clock of the samples: within the transaction, give or take the stand-in's clock.
    let (start, ms) = (
        click["startMs"].as_f64().unwrap(),
        click["ms"].as_f64().unwrap(),
    );
    let at = frames[0]["startMs"].as_f64().unwrap();
    assert!(
        at >= start - 50.0 && at <= start + ms + 50.0,
        "{at} {start} {ms}"
    );
    assert_eq!(frames[1]["transactionId"], tx("late")["transactionId"]);
    assert!(frames[1].get("scripts").is_none(), "{:#}", frames[1]);
    assert!(frames[2].get("transactionId").is_none(), "{:#}", frames[2]);
    assert_eq!(frames[2]["flowName"], "main");

    // A load run: no counters, no script, no reading.
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-run-stats");
    let loaded = plan(
        &dir,
        &stats_flow(),
        flow,
        json!({"flow": "main", "loops": 1}),
    );
    let summary = run(&loaded, Options::new().browser_endpoint(&server.url)).unwrap();
    assert_clean(&summary);
    let sent = sent_methods(&server);
    for none in [
        "Performance.enable",
        "Performance.getMetrics",
        "Runtime.addBinding",
        "Page.addScriptToEvaluateOnNewDocument",
        "Runtime.evaluate",
    ] {
        assert!(!sent.contains(&none.to_owned()), "{none}: {sent:?}");
    }
}

/// With INP selected too, the stats script and the INP script each have their own binding and
/// world, and neither takes the other's calls.
#[test]
fn page_stats_and_the_inp_script_keep_to_their_own_binding() {
    let body = format!(
        r#"{STATS}
        await stats(task(0.1), 10);
        await vu.transaction("click", async () => {{
            const at = Date.now();
            await settle();
            await stats(task(0.2), 12);
            await emit(["Runtime.bindingCalled", {{name: "__btPageMetric", payload: JSON.stringify(["i", 500]), executionContextId: 2}}],
                frame(at, 120, 70));
            busy(at);
        }});
        "#
    );
    if std::env::var("BT_BROWSER_EVENTS_CHILD").is_ok() {
        let server = server(None);
        let dir = bt_test_support::TestDir::new("browser-validation-stats-inp");
        let loaded = plan(
            &dir,
            &body,
            json!({"browser": true, "overrides": {"browser": {"metrics": ["INP"]}}}),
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
        // The console and INP share Runtime on the same session.
        let sent = sent_methods(&server);
        for domain in ["Network.enable", "Page.enable", "Runtime.enable"] {
            assert_eq!(sent.iter().filter(|m| *m == domain).count(), 1, "{sent:?}");
        }
        let mut bindings: Vec<String> = sent_params(&server, "Runtime.addBinding")
            .iter()
            .map(|p| {
                format!(
                    "{} {}",
                    p["name"].as_str().unwrap(),
                    p["executionContextName"].as_str().unwrap()
                )
            })
            .collect();
        bindings.sort();
        assert_eq!(
            bindings,
            ["__btPageMetric __bt_metrics", "__btPageStat __bt_stats"]
        );
        let mut worlds: Vec<String> = sent_params(&server, "Page.addScriptToEvaluateOnNewDocument")
            .iter()
            .map(|p| p["worldName"].as_str().unwrap().to_owned())
            .collect();
        worlds.sort();
        assert_eq!(worlds, ["__bt_metrics", "__bt_stats"]);
        return;
    }
    let events = child_output("page_stats_and_the_inp_script_keep_to_their_own_binding");
    let click = events
        .iter()
        .find(|e| e["type"] == "sample" && e["kind"] == "transaction" && e["name"] == "click")
        .unwrap_or_else(|| panic!("{events:#?}"));
    let frames: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] == "browserLongFrame")
        .collect();
    assert_eq!(frames.len(), 1, "{frames:#?}");
    assert_eq!(frames[0]["transactionId"], click["transactionId"]);
    assert_eq!(frames[0]["blockingMs"].as_f64(), Some(70.0));
    let stats: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] == "browserStats")
        .collect();
    assert_eq!(stats.len(), 1, "{stats:#?}");
    assert_eq!(stats[0]["transactionId"], click["transactionId"]);
    assert_eq!(stats[0]["cpu"]["taskMs"].as_f64(), Some(100.0));
}

/// In a validation run each browser request says which request it is, the hop it was
/// redirected from and what sent it; `inputs` events show the variables the flow started
/// with, each data row it read and each secret, once.
#[test]
fn validation_events_identify_requests_and_show_the_flows_inputs() {
    let body = format!(
        r#"{REQUESTS}
        const sent = (id, path, type, more) => [["Network.requestWillBeSent", {{requestId: id, frameId: "MAIN",
            type, timestamp: 10, wallTime: wall, request: {{url: "http://127.0.0.1:9" + path, method: "GET", headers: {{}}}}, ...more}}]];
        const row = vu.csv("data.csv", {{sharing: "user"}});
        await vu.transaction("login", async () => {{
            vu.secret("pw");
            vu.secret("pw");
            await emit(
                sent("js", "/app.js", "Script", {{initiator: {{type: "parser", url: "http://127.0.0.1:9/"}}}}), end("js", {{type: "Script"}}),
                sent("r", "/old", "Fetch", {{initiator: {{type: "script", stack: {{callFrames: [{{url: "http://127.0.0.1:9/app.js"}}]}}}}}}),
                sent("r", "/new?u=" + row.user, "Fetch", {{redirectResponse: {{status: 302, headers: {{}}, protocol: "http/1.1"}}}}),
                end("r", {{type: "Fetch"}}));
        }});
        "#
    );
    if std::env::var("BT_BROWSER_EVENTS_CHILD").is_ok() {
        let server = server(None);
        let dir = bt_test_support::TestDir::new("browser-validation-inputs");
        std::fs::write(dir.join("data.csv"), "user,city\nanna,Utrecht\nbob,Delft\n").unwrap();
        std::fs::write(dir.join("users.csv"), "account\nacc-1\nacc-2\n").unwrap();
        let loaded = plan_with(
            &dir,
            &body,
            json!({"browser": true}),
            json!({"flow": "main", "loops": 1}),
            json!({"p": {"variables": {"greeting": "hello", "long": "x".repeat(5000)}, "files": ["users.csv"]}}),
        );
        let mut program = bt_engine::compile(&loaded).unwrap();
        program
            .params
            .insert("__bt_secret_pw".into(), "s3cret".into());
        // As Studio's validation asks: with the secrets' values.
        program.secret_inputs = true;
        let summary = bt_engine::run(
            Arc::new(program),
            &Options::new()
                .test("test")
                .workers(1)
                .validate(true)
                .events(true)
                .browser_endpoint(&server.url),
        )
        .unwrap();
        assert_eq!(summary.script_errors, 0);
        return;
    }
    let events = child_output("validation_events_identify_requests_and_show_the_flows_inputs");
    let sample = |name: &str| {
        events
            .iter()
            .find(|e| e["type"] == "sample" && e["name"] == name)
            .unwrap_or_else(|| panic!("no {name}: {events:#?}"))
    };
    let login = sample("login");
    // The stand-in's first page in this run.
    let script = sample("GET /app.js");
    assert_eq!(script["requestId"], "p1:js");
    assert_eq!(
        script["initiator"],
        json!({"type": "parser", "url": "http://127.0.0.1:9/"})
    );
    assert!(script.get("redirectedFrom").is_none());
    let old = sample("GET /old");
    assert_eq!(old["requestId"], "p1:r");
    assert_eq!(
        old["initiator"],
        json!({"type": "script", "url": "http://127.0.0.1:9/app.js"})
    );
    let new = sample("GET /new");
    assert_eq!(new["requestId"], "p1:r:1");
    assert_eq!(new["redirectedFrom"], "p1:r");
    // The flow's own navigation: nothing sent it.
    assert!(sample("GET /").get("initiator").is_none());

    let inputs: Vec<&Value> = events.iter().filter(|e| e["type"] == "inputs").collect();
    let sources: Vec<&str> = inputs
        .iter()
        .map(|e| e["source"].as_str().unwrap())
        .collect();
    // Setup's and the iteration's variables; teardown shows none.
    assert_eq!(
        sources,
        ["variables", "variables", "data", "secret"],
        "{inputs:#?}"
    );
    for event in &inputs {
        assert_eq!(event["flowName"], "main");
        assert!(event["flowId"].is_string());
        assert!(event["startMs"].as_f64().is_some());
    }
    assert_eq!(inputs[0]["phase"], "setup");
    let variables = inputs[1];
    assert_eq!(variables["phase"], "iteration");
    assert_eq!(variables["values"]["greeting"], "hello");
    assert_eq!(variables["values"]["account"], "acc-1");
    assert_eq!(variables["values"]["long"].as_str().unwrap().len(), 4096);
    assert_eq!(variables["truncated"], json!(["long"]));
    assert!(variables.get("transactionId").is_none());
    let data = inputs[2];
    assert_eq!(data["file"], "data.csv");
    assert_eq!(data["options"], json!({"sharing": "user"}));
    assert_eq!(data["values"], json!({"user": "anna", "city": "Utrecht"}));
    assert!(data.get("transactionId").is_none());
    // Before the samples of the requests that use it.
    let at = |e: &Value| events.iter().position(|x| x == e).unwrap();
    assert!(at(data) < at(sample("GET /new")));
    let secret = inputs[3];
    assert_eq!(secret["name"], "pw");
    assert_eq!(secret["value"], "s3cret");
    assert_eq!(secret["transactionId"], login["transactionId"]);
    assert!(secret["startMs"].as_f64().unwrap() >= login["startMs"].as_f64().unwrap());
}

/// A validation shows each `vu.sleep` of the flow as a `pause` event: what it asked for, in
/// which transaction, and whether it waited (only with think time on).
#[test]
fn validation_events_show_the_pauses_the_flow_asked_for() {
    let body = r#"
        await vu.sleep("1500ms");
        await vu.transaction("browse", async () => {
            await vu.sleep({ random: { min: "2s", max: "3s" } });
        });
    "#;
    if std::env::var("BT_BROWSER_EVENTS_CHILD").is_ok() {
        let dir = bt_test_support::TestDir::new("validation-pauses");
        let loaded = plan(&dir, body, json!({}), json!({"flow": "main", "loops": 1}));
        let mut program = bt_engine::compile(&loaded).unwrap();
        program.think_time = std::env::var("BT_THINK").is_ok();
        let started = std::time::Instant::now();
        let summary = bt_engine::run(
            Arc::new(program),
            &Options::new()
                .test("test")
                .workers(1)
                .validate(true)
                .events(true),
        )
        .unwrap();
        assert_eq!(summary.script_errors, 0);
        if !std::env::var("BT_THINK").is_ok() {
            assert!(started.elapsed() < std::time::Duration::from_millis(1500));
        }
        return;
    }
    let events = child_output("validation_events_show_the_pauses_the_flow_asked_for");
    let pauses: Vec<&Value> = events.iter().filter(|e| e["type"] == "pause").collect();
    assert_eq!(pauses.len(), 2, "{events:#?}");
    assert_eq!(pauses[0]["ms"], 1500.0);
    assert_eq!(pauses[0]["waited"], false);
    assert!(pauses[0].get("transactionId").is_none());
    assert_eq!(pauses[0]["flowName"], "main");
    let browse = events
        .iter()
        .find(|e| e["type"] == "sample" && e["name"] == "browse")
        .unwrap();
    let ms = pauses[1]["ms"].as_f64().unwrap();
    assert!((2000.0..=3000.0).contains(&ms), "{ms}");
    assert_eq!(pauses[1]["transactionId"], browse["transactionId"]);
    assert!(pauses[1]["startMs"].as_f64().unwrap() >= pauses[0]["startMs"].as_f64().unwrap());
}

/// A validation's `inputs` event names a secret the flow read; its value is printed only when
/// the run asks for it (`secret_inputs`, Studio's export), nowhere else in the output.
#[test]
fn a_validation_prints_a_secrets_value_only_when_asked() {
    if let Ok(asked) = std::env::var("BT_BROWSER_EVENTS_CHILD") {
        let dir = bt_test_support::TestDir::new("validation-secret-inputs");
        let loaded = plan(
            &dir,
            r#"const pw = vu.secret("pw");
            await vu.transaction("login", () => vu.sleep("1ms"));
            if (pw.length !== 14) throw new Error("wrong secret");"#,
            json!({}),
            json!({"flow": "main", "loops": 1}),
        );
        let mut program = bt_engine::compile(&loaded).unwrap();
        program
            .params
            .insert("__bt_secret_pw".into(), "Hunter2-secret".into());
        program.secret_inputs = asked == "with-values";
        let summary = bt_engine::run(
            Arc::new(program),
            &Options::new()
                .test("test")
                .workers(1)
                .validate(true)
                .events(true),
        )
        .unwrap();
        // The flow read the secret and sent it nowhere.
        assert_eq!(summary.script_errors, 0);
        return;
    }
    let output = |asked: &str| {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "a_validation_prints_a_secrets_value_only_when_asked",
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("BT_BROWSER_EVENTS_CHILD", asked)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(
            output.status.success(),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        stdout
    };
    let secret_events = |stdout: &str| -> Vec<Value> {
        stdout
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|e| e["type"] == "inputs" && e["source"] == "secret")
            .collect()
    };
    let plain = output("name-only");
    assert!(!plain.contains("Hunter2-secret"), "{plain}");
    let events = secret_events(&plain);
    assert_eq!(events.len(), 1, "{plain}");
    assert_eq!(events[0]["name"], "pw");
    assert!(events[0].get("value").is_none(), "{:#}", events[0]);
    let asked = output("with-values");
    let events = secret_events(&asked);
    assert_eq!(events.len(), 1, "{asked}");
    assert_eq!(events[0]["value"], "Hunter2-secret");
}

/// Flow code (after [`REQUESTS`]) whose page opens WebSockets: `ws1` in `connect`, which
/// sends a text frame there and gets a text, a binary, a cut and a ping frame in `chat`, then
/// closes outside any transaction; `ws2` gets 2005 frames in `flood`; `ws3`'s handshake fails.
/// A request in `cart` sends two cookies, a third Chromium did not send.
const SOCKETS: &str = r#"
    const ws = (method, id, more) => [["Network." + method, {requestId: id, ...more}]];
    const open = (id, path) => [...ws("webSocketCreated", id, {url: "ws://127.0.0.1:9" + path,
            initiator: {type: "script", url: "http://127.0.0.1:9/app.js"}}),
        ...ws("webSocketWillSendHandshakeRequest", id, {timestamp: 10, wallTime: wall,
            request: {headers: {Upgrade: "websocket", Cookie: "sid=1"}}}),
        ...ws("webSocketHandshakeResponseReceived", id, {timestamp: 10.004, response: {status: 101,
            statusText: "Switching Protocols", headers: {Upgrade: "websocket", Connection: "Upgrade"}}})];
    const frame = (id, way, opcode, payloadData) => ws("webSocketFrame" + way, id, {timestamp: 10.005,
        response: {opcode, mask: way === "Sent", payloadData}});
    await vu.transaction("connect", () => emit(open("ws1", "/socket"), frame("ws1", "Sent", 1, "hello")));
    await vu.transaction("chat", () => emit(frame("ws1", "Received", 1, "héllo back"),
        frame("ws1", "Received", 2, "AAEC/w=="), frame("ws1", "Received", 1, "a".repeat(70000)),
        frame("ws1", "Received", 9, "")));
    await emit(ws("webSocketClosed", "ws1", {timestamp: 10.01}));
    await vu.transaction("flood", () => emit(open("ws2", "/flood"),
        ...Array.from({length: 2005}, (_, i) => frame("ws2", "Received", 1, "n" + i))));
    await vu.transaction("refused", () => emit(ws("webSocketCreated", "ws3", {url: "ws://127.0.0.1:9/gone"}),
        ws("webSocketWillSendHandshakeRequest", "ws3", {timestamp: 10, wallTime: wall, request: {headers: {}}}),
        ws("webSocketFrameError", "ws3", {timestamp: 10.002, errorMessage: "Error during WebSocket handshake: Unexpected response code: 404"}),
        ws("webSocketClosed", "ws3", {timestamp: 10.003})));
    const cookie = (name, more) => ({cookie: {name, value: "v", domain: "127.0.0.1", path: "/", expires: -1,
        size: 2, httpOnly: false, secure: false, session: true, ...more}, blockedReasons: []});
    await vu.transaction("cart", () => emit(
        [["Network.requestWillBeSentExtraInfo", {requestId: "cart", headers: {Cookie: "sid=1; theme=dark"},
            associatedCookies: [cookie("sid", {httpOnly: true, sameSite: "Lax"}), cookie("theme"),
                {...cookie("other"), blockedReasons: ["SameSiteStrict"]}]}]],
        request("cart", "/cart", {type: "Fetch"})));
"#;

/// In a validation run a page's WebSocket is a request sample for its handshake, and its
/// messages and close are `webSocketFrame` and `webSocketClosed` events of the transactions
/// open when they came; a request says which cookies it sent.
#[test]
fn validation_events_show_websocket_frames_and_the_cookies_of_a_request() {
    let body = format!("{REQUESTS}{SOCKETS}");
    if std::env::var("BT_BROWSER_EVENTS_CHILD").is_ok() {
        let server = server(None);
        let dir = bt_test_support::TestDir::new("browser-validation-sockets");
        let loaded = plan(
            &dir,
            &body,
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
        return;
    }
    let events =
        child_output("validation_events_show_websocket_frames_and_the_cookies_of_a_request");
    let sample = |name: &str| {
        events
            .iter()
            .find(|e| e["type"] == "sample" && e["name"] == name)
            .unwrap_or_else(|| panic!("no {name}: {events:#?}"))
    };
    let tx = |name: &str| sample(name)["transactionId"].clone();
    let handshake = sample("GET /socket");
    assert_eq!(handshake["kind"], "request");
    assert_eq!(handshake["resourceType"], "websocket");
    assert_eq!(handshake["url"], "ws://127.0.0.1:9/socket");
    assert_eq!(handshake["status"], 101);
    assert_eq!(handshake["ok"], true);
    assert_eq!(handshake["transactionId"], tx("connect"));
    assert_eq!(handshake["requestId"], "p1:ws1");
    assert_eq!(
        handshake["initiator"],
        json!({"type": "script", "url": "http://127.0.0.1:9/app.js"})
    );
    assert!(
        (handshake["ms"].as_f64().unwrap() - 4.0).abs() < 0.01,
        "{handshake:#}"
    );
    assert_eq!(
        handshake["requestHeaders"],
        "GET ws://127.0.0.1:9/socket\nUpgrade: websocket\nCookie: sid=1\n"
    );
    assert_eq!(
        handshake["responseHeaders"],
        "HTTP/1.1 101 Switching Protocols\nUpgrade: websocket\nConnection: Upgrade\n"
    );
    let refused = sample("GET /gone");
    assert_eq!(refused["ok"], false);
    assert_eq!(
        refused["error"],
        "Error during WebSocket handshake: Unexpected response code: 404"
    );
    assert_eq!(refused["transactionId"], tx("refused"));

    let frames: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] == "webSocketFrame" && e["requestId"] == "p1:ws1")
        .collect();
    // The ping is no message.
    assert_eq!(frames.len(), 4, "{frames:#?}");
    let strip = |e: &Value| {
        let mut e = e.clone();
        let o = e.as_object_mut().unwrap();
        assert!(o.remove("startMs").unwrap().as_f64().is_some());
        assert_eq!(o.remove("flowName").unwrap(), "main");
        o.remove("flowId");
        e
    };
    assert_eq!(
        strip(frames[0]),
        json!({"type": "webSocketFrame", "requestId": "p1:ws1", "direction": "sent", "opcode": 1,
            "data": "hello", "size": 5, "transactionId": tx("connect")})
    );
    assert_eq!(
        strip(frames[1]),
        json!({"type": "webSocketFrame", "requestId": "p1:ws1", "direction": "received", "opcode": 1,
            "data": "héllo back", "size": 11, "transactionId": tx("chat")})
    );
    assert_eq!(
        strip(frames[2]),
        json!({"type": "webSocketFrame", "requestId": "p1:ws1", "direction": "received", "opcode": 2,
            "data": "AAEC/w==", "size": 4, "transactionId": tx("chat")})
    );
    assert_eq!(frames[3]["size"], 70000);
    assert_eq!(frames[3]["truncated"], true);
    assert_eq!(frames[3]["data"].as_str().unwrap().len(), 65536);
    // `ws1` closed outside any transaction, the refused one in its own.
    let closed: Vec<Value> = events
        .iter()
        .filter(|e| e["type"] == "webSocketClosed")
        .map(strip)
        .collect();
    assert_eq!(
        closed,
        [
            json!({"type": "webSocketClosed", "requestId": "p1:ws1"}),
            json!({"type": "webSocketClosed", "requestId": "p1:ws3", "transactionId": tx("refused")}),
        ]
    );
    // The frames are on the samples' clock, after their socket's handshake.
    let at = |e: &Value| events.iter().position(|x| x == e).unwrap();
    assert!(at(handshake) < at(frames[0]));
    let start = handshake["startMs"].as_f64().unwrap();
    let first = frames[0]["startMs"].as_f64().unwrap();
    assert!(first >= start && first < start + 50.0, "{start} {first}");
    // A flood: the first 2000 messages, then one marker.
    let flood: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] == "webSocketFrame" && e["requestId"] == "p1:ws2")
        .collect();
    assert_eq!(flood.len(), 2001);
    assert_eq!(flood[1999]["data"], "n1999");
    assert_eq!(
        strip(flood[2000]),
        json!({"type": "webSocketFrame", "requestId": "p1:ws2", "direction": "received",
            "dropped": true, "transactionId": tx("flood")})
    );
    // The cookies Chromium sent, without values; one it did not send is left out.
    assert_eq!(
        sample("GET /cart")["cookies"],
        json!([
            {"name": "sid", "domain": "127.0.0.1", "path": "/", "httpOnly": true, "secure": false, "sameSite": "Lax", "session": true},
            {"name": "theme", "domain": "127.0.0.1", "path": "/", "httpOnly": false, "secure": false, "session": true},
        ])
    );
    assert_eq!(
        sample("GET /cart")["cookiesBlocked"],
        json!([{"name": "other", "domain": "127.0.0.1", "path": "/", "reasons": ["SameSiteStrict"]}])
    );
    assert!(sample("GET /").get("cookies").is_none());
}

/// A load run records a WebSocket's handshake as a request sample, a failed one as a failed
/// sample, and follows none of its frames.
#[test]
fn a_load_run_records_websocket_handshakes_and_no_frames() {
    let body = format!("{REQUESTS}{SOCKETS}");
    if std::env::var("BT_BROWSER_EVENTS_CHILD").is_ok() {
        let server = server(None);
        let dir = bt_test_support::TestDir::new("browser-run-sockets");
        let loaded = plan(
            &dir,
            &body,
            json!({"browser": true}),
            json!({"flow": "main", "loops": 1}),
        );
        let (summary, rows) = run_csv(&dir, &loaded, &server);
        assert_eq!(summary.script_errors, 0);
        let socket = rows
            .iter()
            .find(|r| r.0 == "request" && r.1 == "GET /socket")
            .unwrap_or_else(|| panic!("{rows:#?}"));
        assert_eq!((socket.2.as_str(), socket.3), ("connect", true));
        let refused = rows.iter().find(|r| r.1 == "GET /gone").unwrap();
        assert_eq!((refused.2.as_str(), refused.3), ("refused", false));
        // No frame listener: the page's session has none for frames.
        let summary = bt_engine::run(
            Arc::new(bt_engine::compile(&loaded).unwrap()),
            &Options::new()
                .test("test")
                .workers(1)
                .events(true)
                .browser_endpoint(&server.url),
        )
        .unwrap();
        assert_eq!(summary.script_errors, 0);
        return;
    }
    let events = child_output("a_load_run_records_websocket_handshakes_and_no_frames");
    assert!(
        events
            .iter()
            .all(|e| e["type"] != "webSocketFrame" && e["type"] != "webSocketClosed"),
        "{events:#?}"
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
fn page_metrics_are_named_after_the_transaction_their_page_load_or_interaction_started_in() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-page-metrics");
    let body = format!(
        r#"{REQUESTS}{PAGE_EVENTS}
        await vu.transaction("Home", () => emit(load("h", "/home")));
        // An interaction without a navigation: its INP, here, where it started.
        await vu.transaction("Click", () => emit([bound("i", 500), bound("e", 7, 136, 500), bound("e", 7, 120, 500.1)]));
        // The next page load commits: Home's LCP and CLS are final now, under Home.
        await vu.transaction("Next", () => emit(nav("n", "/next"), [life("n", "firstContentfulPaint", 80)]));
        // Outside any transaction: named after the page's path. Next's page load is final now
        // (no LCP came; CLS 0), still under Next, which ended before.
        await emit(nav("o", "/outside?q=1"), [life("o", "firstContentfulPaint", 70)]);
        // The iteration ends: the last page load is final with it.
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
            ("Home › DOMContentLoaded", "Home", 120.0),
            ("Home › Load", "Home", 150.0),
            ("Home › FCP", "Home", 100.0),
            ("Home › LCP", "Home", 200.0),
            // A score, times 1000.
            ("Home › CLS", "Home", 50.0),
            ("Click › INP", "Click", 136.0),
            ("Next › FCP", "Next", 80.0),
            ("Next › CLS", "Next", 0.0),
            ("/outside › FCP", "", 70.0),
            ("/outside › CLS", "", 0.0),
        ],
        "{rows:#?}"
    );
    // No request among them: the requests are the four documents.
    assert_eq!(summary.requests(), 4);
    assert_eq!(count(&summary, "Home › FCP"), 1);
    // CLS stays a score whatever its context.
    assert!(bt_sink::is_score("Next › CLS"));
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

    // The default set: LCP and Load, without the script and the Runtime domain.
    let server = crate::server(None);
    let loaded = plan(
        &dir,
        &body,
        json!({"browser": true}),
        json!({"flow": "main", "loops": 1}),
    );
    let (_, rows) = custom_rows(&dir, &loaded, &server);
    let names: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(names, ["Home › Load", "Home › LCP"], "{rows:#?}");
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
        [("Home › LCP".to_owned(), "Home".to_owned(), 200.0)],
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
            .all(|m| m == "Browser.getVersion"
                || m == "Page.getFrameTree"
                || m == "Network.enable")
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
        json!({"browser": true, "overrides": {"browser": {"metrics": FIVE}}}),
        json!({"flow": "main", "loops": 1}),
    );
    let (summary, rows) = custom_rows(&dir, &loaded, &server);
    assert_eq!(summary.script_errors, 0, "{rows:#?}");
    // The first attempt's page load, finalised as the second's commits, went with its attempt.
    let names: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(
        names,
        [
            "Open › DOMContentLoaded",
            "Open › Load",
            "Open › FCP",
            "Open › LCP",
            "Open › CLS"
        ],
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
        json!({"browser": true, "overrides": {"browser": {"metrics": FIVE}}}),
        json!({"flow": "main", "loops": 1}),
    );
    let (_, rows) = custom_rows(&dir, &loaded, &server);
    let names: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(
        names,
        [
            "Open › DOMContentLoaded",
            "Open › Load",
            "Open › FCP",
            "Open › LCP",
            "Open › CLS"
        ],
        "{rows:#?}"
    );
}

/// The `params` of each DevTools call `method` the engine sent.
fn sent_params(server: &Server, method: &str) -> Vec<Value> {
    server
        .methods("send")
        .into_iter()
        .filter(|m| m["params"]["method"] == method)
        .map(|m| m["params"]["params"].clone())
        .collect()
}

/// The `Network.emulateNetworkConditionsByRule` calls the engine sent, each as its one rule's
/// offline state, latency, download and upload (bytes per second), or `None` for no rule.
fn throttles(server: &Server) -> Vec<Option<(bool, f64, f64, f64)>> {
    sent_params(server, "Network.emulateNetworkConditionsByRule")
        .iter()
        .map(|p| {
            let rule = p["matchedNetworkConditions"].get(0)?;
            assert_eq!(rule["urlPattern"], "", "{p}");
            assert_eq!(rule["offline"], p["offline"], "{p}");
            Some((
                rule["offline"].as_bool().unwrap(),
                rule["latency"].as_f64().unwrap(),
                rule["downloadThroughput"].as_f64().unwrap(),
                rule["uploadThroughput"].as_f64().unwrap(),
            ))
        })
        .collect()
}

/// The `browser.network` setting throttles each page through its own DevTools session;
/// `vu.browserNetwork()` replaces it for every open page and the pages opened after, and rejects
/// what the setting would. Playwright's offline state goes with bt's conditions, and a new user
/// that takes over a context gets the setting's again.
#[test]
fn the_network_setting_and_vu_browser_network_throttle_every_page() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-network");
    let body = r#"
        const rejects = async (value, says) => {
            const error = await vu.browserNetwork(value).then(() => undefined, e => e);
            if (!error || !String(error.message).includes(says)) throw new Error(`${JSON.stringify(value)}: ${error && error.message}`);
        };
        await rejects("4g", "unknown network preset `4g`; write a preset (none, 3g, slow4g, fast4g)");
        await rejects({downloadKbps: 0}, "downloadKbps must be above 0 kbit/s");
        await rejects({latency: "fast"}, "is not a duration");
        await rejects(undefined, "takes a preset");
        const page = await vu.page();
        await vu.browserNetwork({latency: "150ms", uploadKbps: 800});
        const context = await vu.browserContext();
        await context.newPage();
        await context.setOffline(true);
        await vu.browserNetwork("none");
        await vu.transaction("done", async () => {});
    "#;
    // Only throttling needs a DevTools session here.
    let loaded = plan(
        &dir,
        body,
        json!({"browser": true, "overrides": {"browser": {"network": "3g", "capture": false, "headlessIdentity": "headless"}}}),
        json!({"flow": "main", "loops": 1}),
    );
    let summary = run(&loaded, Options::new().browser_endpoint(&server.url)).unwrap();
    assert_clean(&summary);
    assert_eq!(count(&summary, "done"), 1);
    assert_eq!(server.methods("newCDPSession").len(), 2);
    assert_eq!(
        throttles(&server),
        [
            // The setting on the user's page: DevTools' 3G.
            Some((false, 2000.0, 50_000.0, 50_000.0)),
            // The user's own, on its page and the page it opened after.
            Some((false, 150.0, -1.0, 100_000.0)),
            Some((false, 150.0, -1.0, 100_000.0)),
            // Offline as Playwright was told, on both.
            Some((true, 150.0, -1.0, 100_000.0)),
            Some((true, 150.0, -1.0, 100_000.0)),
            // No throttling, still offline.
            Some((true, 0.0, -1.0, -1.0)),
            Some((true, 0.0, -1.0, -1.0)),
        ]
    );
    // What the page reads of its connection agrees.
    let states = sent_params(&server, "Network.overrideNetworkState");
    assert_eq!(states.len(), 7);
    assert_eq!(
        states[0],
        json!({"offline": false, "latency": 2000, "downloadThroughput": 50_000, "uploadThroughput": 50_000})
    );
    // Each page's service workers and frames are reached through it.
    assert_eq!(sent_params(&server, "Target.setAutoAttach").len(), 2);

    // A new user that takes over the context starts from the setting again.
    let server = self::server(None);
    let loaded = plan(
        &dir,
        r#"const page = await vu.page();
        await vu.browserNetwork("none");
        await vu.transaction("done", async () => {});"#,
        json!({"browser": true, "overrides": {"browser": {"network": "fast4g", "newUserContext": "reset", "capture": false, "headlessIdentity": "headless"}}}),
        json!({"flow": "main", "loops": 2}),
    );
    let summary = run(&loaded, Options::new().browser_endpoint(&server.url)).unwrap();
    assert_clean(&summary);
    assert_eq!(count(&summary, "done"), 2);
    assert_eq!(server.methods("newContext").len(), 1);
    let fast4g = Some((false, 165.0, 1_012_500.0, 168_750.0));
    assert_eq!(throttles(&server), [fast4g, None, fast4g, None]);
}

/// A request the browser blocked (`Network.setBlockedURLs` or `Fetch.failRequest`), as the
/// page's session reports it, and a pause of `Fetch.enable`.
const FILTER_EVENTS: &str = r#"
    const blocked = (id, path, type = "Image") => [...begin(id, path, {type}), ["Network.loadingFailed",
        {requestId: id, timestamp: 10.001, type, errorText: "net::ERR_BLOCKED_BY_CLIENT", blockedReason: "inspector"}]];
    const paused = (id, url, resourceType = "Image") => [["Fetch.requestPaused", {requestId: id,
        request: {url, method: "GET", headers: {}}, frameId: "MAIN", resourceType}]];
"#;

#[test]
fn block_patterns_reach_the_page_session_before_it_is_used_and_none_without() {
    let profile = |browser: Value| json!({"p": {"default": true, "browser": browser}});
    let body = format!(
        r#"{REQUESTS}{FILTER_EVENTS}
        await vu.transaction("t", () => emit(paused("f1", "http://ads.example.com/x.js", "Script"),
            paused("f2", "http://127.0.0.1:9/ad/1.png"), paused("f3", "http://127.0.0.1:9/a/ad/1.png")));
        await vu.sleep("50ms");
        "#
    );
    let flow = |overrides: Value| json!({"browser": true, "overrides": overrides});
    let workload = json!({"flow": "main", "loops": 1});

    // Without patterns: no extra call.
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-block-none");
    let loaded = plan_with(
        &dir,
        &body,
        flow(json!({})),
        workload.clone(),
        profile(json!({})),
    );
    assert_clean(&run_csv(&dir, &loaded, &server).0);
    let sent = sent_methods(&server);
    for none in [
        "Fetch.enable",
        "Network.setBlockedURLs",
        "Fetch.failRequest",
        "Fetch.continueRequest",
    ] {
        assert!(!sent.contains(&none.to_owned()), "{none}: {sent:?}");
    }

    // The profile's: a host pattern Chromium blocks by itself (its documents paused), a glob
    // paused for every type, after Network.enable and before the page is used.
    let server = crate::server(None);
    let dir = bt_test_support::TestDir::new("browser-block-profile");
    let block = json!({"block": ["Ads.example.com", "*://*/ad/*.png"]});
    let loaded = plan_with(
        &dir,
        &body,
        flow(json!({})),
        workload.clone(),
        profile(block.clone()),
    );
    assert_clean(&run_csv(&dir, &loaded, &server).0);
    let sent = sent_methods(&server);
    let at = |m: &str| {
        sent.iter()
            .position(|s| s == m)
            .unwrap_or_else(|| panic!("{m}: {sent:?}"))
    };
    assert!(
        at("Network.enable") < at("Network.setBlockedURLs"),
        "{sent:?}"
    );
    assert_eq!(
        sent_params(&server, "Network.setBlockedURLs"),
        [json!({"urlPatterns": [{"urlPattern": "*://{*.}?ads.example.com:*/*", "block": true}]})]
    );
    assert_eq!(
        sent_params(&server, "Fetch.enable"),
        [json!({"patterns": [
            {"urlPattern": "*://ads.example.com*", "resourceType": "Document", "requestStage": "Request"},
            {"urlPattern": "*://*.ads.example.com*", "resourceType": "Document", "requestStage": "Request"},
            {"urlPattern": "*://*/ad/*.png", "requestStage": "Request"},
        ]})]
    );
    // Each pause checked exactly: the first two blocked, the third let through.
    let failed: Vec<Value> = sent_params(&server, "Fetch.failRequest");
    assert_eq!(
        failed,
        [
            json!({"requestId": "f1", "errorReason": "BlockedByClient"}),
            json!({"requestId": "f2", "errorReason": "BlockedByClient"}),
        ]
    );
    assert_eq!(
        sent_params(&server, "Fetch.continueRequest"),
        [json!({"requestId": "f3"})]
    );

    // A flow's override replaces the profile's list whole; `[]` blocks nothing.
    let server = crate::server(None);
    let dir = bt_test_support::TestDir::new("browser-block-override");
    let loaded = plan_with(
        &dir,
        &body,
        flow(json!({"browser": {"block": ["**/ad/*"]}})),
        workload.clone(),
        profile(block.clone()),
    );
    assert_clean(&run_csv(&dir, &loaded, &server).0);
    assert!(sent_params(&server, "Network.setBlockedURLs").is_empty());
    assert_eq!(
        sent_params(&server, "Fetch.enable"),
        [json!({"patterns": [{"urlPattern": "*/ad/*", "requestStage": "Request"}]})]
    );
    let server = crate::server(None);
    let loaded = plan_with(
        &dir,
        &body,
        flow(json!({"browser": {"block": []}})),
        workload.clone(),
        profile(block.clone()),
    );
    assert_clean(&run_csv(&dir, &loaded, &server).0);
    assert!(!sent_methods(&server).contains(&"Fetch.enable".to_owned()));

    // capture: false: a session only to block, without the Network domain, every pattern
    // paused and checked.
    let server = crate::server(None);
    let loaded = plan_with(
        &dir,
        &body,
        flow(json!({"browser": {"capture": false}})),
        workload,
        profile(block),
    );
    let (summary, rows) = run_csv(&dir, &loaded, &server);
    assert_clean(&summary);
    assert_eq!(owners(&rows), Vec::<(String, String)>::new());
    assert_eq!(server.methods("newCDPSession").len(), 1);
    // The browser's user agent first, for its identity: the stand-in names no headless one.
    assert_eq!(
        sent_methods(&server)[..2],
        ["Browser.getVersion", "Fetch.enable"],
        "{:?}",
        sent_methods(&server)
    );
    assert!(
        !sent_methods(&server)
            .iter()
            .any(|m| m.starts_with("Network.") || m.starts_with("Page."))
    );
    let patterns = &sent_params(&server, "Fetch.enable")[0]["patterns"];
    assert_eq!(patterns.as_array().unwrap().len(), 3);
    assert!(
        patterns
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p.get("resourceType").is_none())
    );
    assert_eq!(sent_params(&server, "Fetch.failRequest").len(), 2);
}

#[test]
fn ignored_and_blocked_requests_are_no_samples_and_fail_nothing() {
    let server = server(None);
    let dir = bt_test_support::TestDir::new("browser-filtered-samples");
    let body = format!(
        r#"{REQUESTS}{FILTER_EVENTS}
        await vu.transaction("page", () => emit(request("1", "/kept.png"), request("2", "/beacon/collect?e=1"),
            request("3", "/beacon/collect?e=2", {{status: 500}}), blocked("4", "/ads/1.png")));
        await vu.transaction("blocked page", () => emit(blocked("5", "/ads/page", "Document")));
        "#
    );
    let loaded = plan_with(
        &dir,
        &body,
        json!({"browser": true, "onError": "continue"}),
        json!({"flow": "main", "loops": 1}),
        json!({"p": {"default": true, "browser": {"block": ["**/ads/**"], "ignore": ["**/collect?*"]}}}),
    );
    let (summary, rows) = run_csv(&dir, &loaded, &server);
    assert_eq!(summary.script_errors, 0);
    assert_eq!(
        owners(&rows),
        [
            ("GET /".to_owned(), String::new()),
            ("GET /kept.png".to_owned(), "page".to_owned())
        ],
        "{rows:#?}"
    );
    let ok = |name: &str| {
        rows.iter()
            .find(|r| r.0 == "transaction" && r.1 == name)
            .unwrap()
            .3
    };
    // A failed ignored request fails nothing, and neither does a blocked main document.
    assert!(ok("page"), "{rows:#?}");
    assert!(ok("blocked page"), "{rows:#?}");
}

/// A validation counts what was blocked and ignored per pattern on the transaction the
/// requests started in, block patterns first, and shows no row for any of them; outside any
/// transaction the counts go to the log. A run counts nothing.
#[test]
fn validation_events_count_blocked_and_ignored_requests_per_transaction() {
    if std::env::var("BT_BROWSER_EVENTS_CHILD").is_ok() {
        let server = server(None);
        let dir = bt_test_support::TestDir::new("browser-validation-filtered");
        let body = format!(
            r#"{REQUESTS}{FILTER_EVENTS}
            await vu.transaction("page", async () => {{
                await emit(request("1", "/b/collect?e=1"), blocked("2", "/ads/1.png"), request("3", "/kept.png"));
                await vu.transaction("inner", () => emit(blocked("4", "/ads/2.png"), blocked("5", "/ads/3.png")));
                await emit(request("6", "/b/collect?e=2"), blocked("7", "/ads/x/collect?e=3"));
            }});
            // No browser call in it, but requests: its counts still show.
            await vu.transaction("quiet", () => emit(request("8", "/b/collect?e=4")));
            await emit(blocked("9", "/ads/out.png"), request("10", "/b/collect?e=5"));
            "#
        );
        let loaded = plan_with(
            &dir,
            &body,
            json!({"browser": true}),
            json!({"flow": "main", "loops": 1}),
            json!({"p": {"default": true, "browser": {"ignore": ["**/collect?*"], "block": ["**/ads/**"]}}}),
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
        return;
    }
    let output =
        child_output("validation_events_count_blocked_and_ignored_requests_per_transaction");
    let event = |name: &str| {
        output
            .iter()
            .find(|e| e["type"] == "sample" && e["kind"] == "transaction" && e["name"] == name)
            .unwrap_or_else(|| panic!("no {name}: {output:#?}"))
    };
    assert_eq!(
        event("page")["filtered"],
        json!([
            {"pattern": "**/ads/**", "blocked": 2, "ignored": 0},
            {"pattern": "**/collect?*", "blocked": 0, "ignored": 2},
        ])
    );
    assert_eq!(
        event("inner")["filtered"],
        json!([{"pattern": "**/ads/**", "blocked": 2, "ignored": 0}])
    );
    assert_eq!(
        event("quiet")["filtered"],
        json!([{"pattern": "**/collect?*", "blocked": 0, "ignored": 1}])
    );
    let requests: Vec<&str> = output
        .iter()
        .filter(|e| e["type"] == "sample" && e["kind"] == "request")
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    // Block wins over ignore (`/ads/x/collect?e=3` counts as blocked); none of them is a row.
    assert_eq!(requests, ["GET /", "GET /kept.png"], "{output:#?}");
    // The log line, as the engine prints it.
    let text = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "validation_events_count_blocked_and_ignored_requests_per_transaction",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("BT_BROWSER_EVENTS_CHILD", "1")
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&text.stdout),
        String::from_utf8_lossy(&text.stderr)
    );
    let logged: Vec<&str> = text
        .lines()
        .filter(|l| l.contains("outside any transaction"))
        .collect();
    assert_eq!(
        logged,
        [
            "[info] browser: outside any transaction: blocked 1 (**/ads/**); ignored 1 (**/collect?*)"
        ],
        "{text}"
    );
}

#[test]
fn action_timings_are_opt_in_and_keep_the_callers_transaction() {
    let dir = bt_test_support::TestDir::new("browser-actions");
    for enabled in [false, true] {
        let server = server(None);
        let mut settings = json!({"capture":false});
        if enabled {
            settings["actionTimings"] = true.into();
        }
        let loaded = plan(
            &dir,
            r##"
            const page = await vu.page();
            await page.goto("https://shop.test/login?q=private");
            const input = page.getByLabel("hidden");
            await vu.transaction("login", async () => {
                await input.fill("secret");
                await page.waitForTimeout(1);
                await input.waitFor();
                await page.locator("#fail").click().catch(() => {});
            });
        "##,
            json!({"browser":true,"overrides":{"browser":settings}}),
            json!({"flow":"main", "loops":1}),
        );
        let (summary, rows) = run_csv(&dir, &loaded, &server);
        assert_eq!(summary.script_errors, 0, "{rows:?}");
        let actions: Vec<_> = rows.iter().filter(|r| r.0 == "custom").collect();
        assert_eq!(actions.len(), if enabled { 4 } else { 0 }, "{rows:?}");
        if enabled {
            for (row, method) in actions.iter().zip(["goto", "fill", "waitFor", "click"]) {
                assert!(
                    row.1.starts_with(&format!("Action › {method} · ")),
                    "{rows:?}"
                );
                assert!(
                    !["private", "secret", "hidden", "#fail"]
                        .iter()
                        .any(|s| row.1.contains(s))
                );
                assert_eq!(row.2, if method == "goto" { "" } else { "login" });
                assert_eq!(row.3, method != "click");
            }
        }
        assert!(rows.iter().any(|r| r.0 == "transaction" && r.3));
    }
}

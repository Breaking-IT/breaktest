//! The script API of flows, end to end against an in-process HTTP server.
//!
//! Most checks run inside the flows: `check(condition, what)` fails the flow with `what`,
//! which shows up in the summary's error reasons.
use bt_engine::Kind;
use bt_engine::Summary;
use bytes::Bytes;
use http_body_util::Full;
use hyper::{Response, service::service_fn};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

mod common;

/// `check` for flows.
const CHECK: &str = "const check = (ok, what) => { if (!ok) throw new Error(what); };";

struct Fixture {
    dir: bt_test_support::TestDir,
    loaded: bt_plan::Loaded,
    /// Path and Cookie header of every request the server saw.
    seen: Arc<Mutex<Vec<(String, String)>>>,
}

fn respond(path: &str) -> hyper::Response<Full<Bytes>> {
    let mut response = Response::builder();
    let body: &'static [u8] = match path {
        "/xml" => b"<shop><item id=\"1\" kind=\"book\"><name>Dune</name><price>9.50</price></item><item id=\"2\"><name>Emma</name><price>4</price></item></shop>",
        "/json" => {
            response = response.header("content-type", "application/json").header("x-trace", "abc").header("x-multi", "a").header("x-multi", "b");
            br##"{"order": {"id": 42, "lines": [1, 2]}}"##
        }
        "/login" => {
            response = response.header("set-cookie", "session=s3cr3t; Path=/");
            b"welcome"
        }
        "/missing" => {
            response = response.status(404);
            b"no"
        }
        _ => b"ok",
    };
    response.body(Full::new(Bytes::from_static(body))).unwrap()
}

/// A plan of `flows` and test `test` over a new server; `profile` holds more of the profile
/// than the base URL, for example `{"cookies": false}`.
fn fixture(flows: &[(&str, Value)], test: Value, profile: Value) -> Fixture {
    let seen = Arc::new(Mutex::new(Vec::new()));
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
                loop {
                    let (stream, _) = listener.accept().await.unwrap();
                    let log = log.clone();
                    tokio::spawn(async move {
                        let _ = hyper_util::server::conn::auto::Builder::new(
                            hyper_util::rt::TokioExecutor::new(),
                        )
                        .serve_connection(
                            TokioIo::new(stream),
                            service_fn(move |r: hyper::Request<hyper::body::Incoming>| {
                                let cookie = r
                                    .headers()
                                    .get("cookie")
                                    .and_then(|v| v.to_str().ok())
                                    .unwrap_or("")
                                    .to_owned();
                                log.lock().unwrap().push((r.uri().to_string(), cookie));
                                let response = respond(r.uri().path());
                                async move { Ok::<_, std::convert::Infallible>(response) }
                            }),
                        )
                        .await;
                    });
                }
            })
    });
    let mut plan = common::plan(&format!("http://{}", rx.recv().unwrap()), flows, test);
    for (key, value) in profile.as_object().unwrap() {
        plan["profiles"]["local"][key] = value.clone();
    }
    let dir = common::temp_dir("script-api");
    let loaded = common::load(&dir, &plan);
    Fixture { dir, loaded, seen }
}

/// One flow `main` that runs `body` (after `CHECK`), once, in test `test`. A failed check ends
/// the flow, and the next iteration goes on.
fn script(body: &str) -> Fixture {
    fixture(
        &[("main", common::flow(&format!("{CHECK}\n{body}")))],
        json!({"duration": "1m", "flows": [{"flow": "main", "loops": 1}]}),
        json!({}),
    )
}

fn run(f: &Fixture) -> Summary {
    common::run(&f.loaded, "test")
}

/// No failed request, and no flow that threw (a failed `check` throws).
fn assert_clean(s: &Summary) {
    assert_eq!(s.errors(), 0, "{:#?}", common::reasons(s));
    assert_eq!(
        s.script_errors, 0,
        "a flow failed; its message went to stderr"
    );
}

fn paths(f: &Fixture) -> Vec<String> {
    f.seen
        .lock()
        .unwrap()
        .iter()
        .map(|(path, _)| path.clone())
        .collect()
}

#[test]
fn after_hooks_read_the_response_and_fail_its_sample() {
    let f = script(
        r##"
await vu.get('/json', {name: 'order', extract: {order: {jsonpath: '$.order.id'}}, after(response, sample) {
    check(response.status === 200, "status");
    check(response.header("x-trace") === "abc" && response.header("X-Trace") === "abc", "headers");
    check(response.header("x-multi") === "a", "first of the repeated headers " + response.header("x-multi"));
    check(response.json().order.id === 42 && response.text().includes("lines"), "body");
    check(response.duration >= 0 && response.latency >= 0 && response.latency <= response.duration + 1, "times");
    check(response.size > response.text().length, "size counts the head too: " + response.size);
    check(response.ok === true, "verdict so far");
    check(response.extracted.order === "42", "extracted " + response.extracted.order);
}});
await vu.get('/json', {name: 'rejected-by-hook', after(response, sample) {
    if (response.json().order.id === 42) sample.fail("order 42 is on hold");
}});
await vu.get('/missing', {name: 'expected-404', check: {status: 404}});
await vu.get('/order/' + vu.vars.order);
"##,
    );
    // A hook's failure fails the sample; with the default onError the iteration ends there.
    let s = run(&f);
    assert_eq!(
        s.entries[&(Kind::Request, "order".into())].errors,
        0,
        "{:#?}",
        common::reasons(&s)
    );
    let rejected = &s.entries[&(Kind::Request, "rejected-by-hook".into())];
    assert_eq!(rejected.errors, 1);
    assert!(
        rejected
            .reasons
            .keys()
            .any(|r| r.contains("order 42 is on hold")),
        "{:?}",
        rejected.reasons
    );
    assert_eq!(paths(&f), vec!["/json", "/json"]);
}

#[test]
fn after_hooks_on_a_continuing_flow_let_the_flow_go_on() {
    let main = common::flow_on_error(
        "continue",
        r##"
await vu.get('/json', {name: 'rejected-by-hook', after(response, sample) { sample.fail("order on hold"); }});
await vu.get('/missing', {name: 'expected-404', check: {status: 404}, after(response, sample) { if (response.status !== 404) sample.fail("status"); }});
await vu.get('/order/' + 42);
"##,
    );
    let f = fixture(
        &[("main", main)],
        json!({"duration": "1m", "flows": [{"flow": "main", "loops": 1}]}),
        json!({}),
    );
    let s = run(&f);
    assert_eq!(s.errors(), 1, "{:#?}", common::reasons(&s));
    assert_eq!(s.entries[&(Kind::Request, "expected-404".into())].errors, 0);
    assert_eq!(paths(&f), vec!["/json", "/missing", "/order/42"]);
}

#[test]
fn crypto_base64_and_hmac() {
    let f = script(
        r##"const id = crypto.randomUUID();
check(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(id), "uuid " + id);
check(id !== crypto.randomUUID(), "uuids differ");
const bytes = crypto.getRandomValues(new Uint32Array(8));
check(bytes.some((b) => b !== 0), "random values");
let threw = false; try { crypto.getRandomValues(new Float64Array(2)); } catch (e) { threw = e instanceof TypeError; }
check(threw, "floats are refused");
check(btoa("Hello, World!") === "SGVsbG8sIFdvcmxkIQ==", "btoa");
check(atob("SGVsbG8sIFdvcmxkIQ==") === "Hello, World!" && atob("SGk") === "Hi", "atob");
threw = false; try { btoa("€"); } catch (e) { threw = true; }
check(threw, "btoa refuses non-Latin-1");
check(hash("SHA-256", "abc") === "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", "sha-256");
check(hash("MD5", "abc", "base64") === "kAFQmDzST7DWlj99KOF/cg==", "md5 base64");
check(hmac("HmacSHA256", "key", "The quick brown fox jumps over the lazy dog") === "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8", "hmac");
check(hmac("SHA-1", new TextEncoder().encode("key"), "The quick brown fox jumps over the lazy dog", "base64") === "3nybhbi3iqa8ino29wqQcBydtNk=", "hmac base64 from bytes");
const buffer = await crypto.subtle.digest("SHA-1", new TextEncoder().encode("abc"));
const digest = Array.from(new Uint8Array(buffer)).map((b) => b.toString(16).padStart(2, "0")).join("");
await vu.get("/done/" + digest);"##,
    );
    let s = run(&f);
    assert_clean(&s);
    assert_eq!(
        paths(&f),
        vec!["/done/a9993e364706816aba3e25717850c26c9cd0d89d"]
    );
}

#[test]
fn browser_globals() {
    let f = script(
        r##"const url = new URL("../b/c?x=1&y=two+words#top", "https://user@example.com:8443/a/z");
check(url.href === "https://user@example.com:8443/b/c?x=1&y=two+words#top", "href " + url.href);
check(url.host === "example.com:8443" && url.hostname === "example.com" && url.port === "8443", "host");
check(url.pathname === "/b/c" && url.search === "?x=1&y=two+words" && url.hash === "#top", "parts");
check(url.origin === "https://example.com:8443" && url.username === "user", "origin");
check(url.searchParams.get("y") === "two words", "query value");
url.searchParams.append("z", "a&b");
check(url.search === "?x=1&y=two+words&z=a%26b", "params write back: " + url.search);
url.pathname = "/new path";
check(url.toString() === "https://user@example.com:8443/new%20path?x=1&y=two+words&z=a%26b#top", "setter " + url);
check(URL.canParse("nope") === false && URL.parse("nope") === null, "canParse");
let threw = false; try { new URL("not a url"); } catch (e) { threw = e instanceof TypeError; }
check(threw, "a bad URL throws a TypeError");
const params = new URLSearchParams({ q: "x y", n: 1 });
params.set("q", "é!");
check(params.toString() === "q=%C3%A9%21&n=1", "form encoding " + params);
check([...new URLSearchParams("?a=1&a=2&b")].length === 3 && new URLSearchParams("a=1&a=2").getAll("a").join() === "1,2", "parsing");
const encoded = new TextEncoder().encode("héllo");
check(encoded instanceof Uint8Array && encoded.length === 6, "TextEncoder");
check(new TextDecoder().decode(encoded) === "héllo", "TextDecoder");
check(new TextDecoder("latin1").decode(new Uint8Array([0xe9])) === "é", "TextDecoder latin1");
const original = { when: new Date(5), list: [1, { deep: true }], map: new Map([["k", new Set([1])]]) };
original.self = original;
const copy = structuredClone(original);
check(copy !== original && copy.self === copy && copy.when.getTime() === 5 && copy.when !== original.when, "clone");
check(copy.list[1].deep && copy.map.get("k").has(1) && copy.list !== original.list, "deep clone");
threw = false; try { structuredClone({ f() {} }); } catch (e) { threw = e.name === "DataCloneError"; }
check(threw, "functions cannot be cloned");
console.log("console works", { a: 1 });
console.warn("console.warn goes to the log");
check(logs === log, "global logger aliases");
log.info("log works", { a: 1 });
vu.log.error("vu.log works too");"##,
    );
    assert_clean(&run(&f));
}

#[test]
fn dates_in_java_patterns() {
    let f = script(
        r##"const date = parseDate("2024-02-29 13:45:06.789", "yyyy-MM-dd HH:mm:ss.SSS");
check(date instanceof Date && date.getFullYear() === 2024 && date.getMonth() === 1 && date.getDate() === 29, "parsed " + date);
check(date.getHours() === 13 && date.getMinutes() === 45 && date.getMilliseconds() === 789, "time of day");
check(format(date, "dd/MM/yy HH:mm") === "29/02/24 13:45", "format " + format(date, "dd/MM/yy HH:mm"));
check(format(date.getTime(), "yyyyMMdd'T'HHmmss") === "20240229T134506", "quoted literal");
check(format(parseDate("2024-03-01", "yyyy-MM-dd"), "EEE d MMM yyyy") === "Fri 1 Mar 2024", "date only");
check(parseDate("2024-01-01T10:00:00+0200", "yyyy-MM-dd'T'HH:mm:ssZ").getTime() === Date.UTC(2024, 0, 1, 8), "with offset");
check(/^\d{4}$/.test(format(undefined, "yyyy")), "now");
let threw = ""; try { parseDate("31-12", "yyyy-MM-dd"); } catch (e) { threw = String(e); }
check(threw.includes("does not match"), "mismatch: " + threw);
threw = ""; try { format(date, "yyyy-GG"); } catch (e) { threw = String(e); }
check(threw.includes("unsupported"), "bad pattern: " + threw);"##,
    );
    assert_clean(&run(&f));
}

#[test]
fn files_read_lines_and_append_relative_to_the_plan() {
    let main = common::flow(&format!(
        r##"{CHECK}
check(files.read("data/users.txt") === "alice\nbob\n", "read");
const lines = files.lines("data/users.txt");
check(lines.length === 2 && lines[1] === "bob", "lines " + JSON.stringify(lines));
files.append("out/log.txt", `user ${{vu.id}} iteration ${{vu.iteration}}\n`);
let threw = ""; try {{ files.read("data/none.txt"); }} catch (e) {{ threw = String(e); }}
check(threw.includes("cannot read"), "missing file: " + threw);"##
    ));
    let last = common::flow(&format!(
        r##"{CHECK}
check(files.lines("out/log.txt").length === 6, "appends are read back in order: " + files.read("out/log.txt"));"##
    ));
    let f = fixture(
        &[("main", main), ("last", last)],
        json!({"teardown": ["last"], "duration": "1m", "flows": [{"flow": "main", "stages": [{"users": 3}], "loops": 2, "newUserEachIteration": false}]}),
        json!({}),
    );
    std::fs::create_dir_all(f.dir.join("data")).unwrap();
    std::fs::create_dir_all(f.dir.join("out")).unwrap();
    std::fs::write(f.dir.join("data/users.txt"), "alice\nbob\n").unwrap();
    let s = run(&f);
    assert_clean(&s);
    let log = std::fs::read_to_string(f.dir.join("out/log.txt")).unwrap();
    assert_eq!(log.lines().count(), 6, "{log}");
    for user in 1..=3 {
        for iteration in 0..2 {
            assert!(
                log.contains(&format!("user {user} iteration {iteration}\n")),
                "{log}"
            );
        }
    }
}

#[test]
fn vu_tells_the_user_its_id_and_iteration() {
    let main = common::flow(&format!(
        r##"{CHECK}
check(typeof vu.id === "number" && vu.id >= 1, "id");
await vu.get(`/${{vu.id}}/${{vu.iteration}}`);"##
    ));
    let f = fixture(
        &[("main", main)],
        json!({"duration": "1m", "flows": [{"name": "shoppers", "flow": "main", "stages": [{"users": 2}], "loops": 2, "newUserEachIteration": false}]}),
        json!({}),
    );
    assert_clean(&run(&f));
    let mut seen = paths(&f);
    seen.sort();
    assert_eq!(seen, vec!["/1/0", "/1/1", "/2/0", "/2/1"]);
}

#[test]
fn cookies_from_flows_and_servers_share_one_jar() {
    let f = script(
        r##"await vu.get('/login');
check(vu.cookies.get("session") === "s3cr3t", "server cookie");
check(vu.cookies.get("session", "http://127.0.0.1/any") === "s3cr3t", "cookie for a URL");
check(vu.cookies.get("session", "http://elsewhere.example/") === undefined, "not for another host");
vu.cookies.set({ name: "token", value: "t1", domain: "127.0.0.1" });
vu.cookies.set({ name: "admin", value: "x", domain: "127.0.0.1", path: "/admin" });
vu.cookies.set({ name: "gone", value: "g", domain: "127.0.0.1" });
cookies.delete({ name: "gone", domain: "127.0.0.1" });
cookies.delete({ name: "admin", domain: "127.0.0.1" });
check(cookies.get("admin") === "x", "another path is another cookie");
await vu.get('/with');
vu.cookies.clear();
await vu.get('/without');
check(cookies.get("session") === undefined, "the global cookies are the same jar");"##,
    );
    assert_clean(&run(&f));
    let seen = f.seen.lock().unwrap().clone();
    assert_eq!(seen[1].0, "/with");
    assert!(
        seen[1].1.contains("session=s3cr3t")
            && seen[1].1.contains("token=t1")
            && !seen[1].1.contains("admin")
            && !seen[1].1.contains("gone"),
        "{:?}",
        seen[1]
    );
    assert_eq!(seen[2], ("/without".to_owned(), String::new()));
}

#[test]
fn xml_parse_and_find() {
    let f = script(
        r##"const response = await vu.get('/xml');
const doc = xml.parse(response.text());
const items = doc.find("//item");
check(items.length === 2, "items");
check(items[0].attr("id") === "1" && items[0].attr("kind") === "book" && items[1].attr("kind") === undefined, "attributes");
check(items[0].first("//name").text === "Dune", "relative find");
check(doc.find("//item[price > 5]/name").map((n) => n.text).join() === "Dune", "predicates");
check(doc.first("count(//item)").text === "2", "functions");
check(items[1].xml.startsWith("<item") && doc.text.includes("Emma"), "xml and text");
let threw = ""; try { xml.parse("<a><b></a>"); } catch (e) { threw = String(e); }
check(threw.includes("not well-formed"), "malformed: " + threw);
await vu.get('/item/' + doc.find("/shop/item")[1].attr("id"));"##,
    );
    assert_clean(&run(&f));
    assert_eq!(paths(&f).last().unwrap(), "/item/2");
}

#[test]
fn shared_values_cross_users_and_threads() {
    let f = fixture(
        &[
            (
                "prepare",
                common::flow(
                    r#"shared.set("token", "abc"); shared.set("gone", "x"); shared.remove("gone");"#,
                ),
            ),
            (
                "main",
                common::flow(
                    r#"await vu.get('/use/' + shared.get("token") + '/' + (shared.get("gone") === undefined));"#,
                ),
            ),
        ],
        json!({"setup": ["prepare"], "duration": "1m", "flows": [{"flow": "main", "stages": [{"users": 4}], "loops": 1}]}),
        json!({}),
    );
    let options = common::options("test").workers(2);
    let s = bt_engine::run(Arc::new(bt_engine::compile(&f.loaded).unwrap()), &options).unwrap();
    assert_clean(&s);
    assert_eq!(paths(&f), vec!["/use/abc/true"; 4]);
}

#[test]
fn stop_ends_the_iteration_the_user_or_the_test() {
    // `vu.stop`: the request after it is not sent, and the flow's teardown runs.
    // A stopped user ends its slot only as a returning user; with a new user each iteration
    // the slot goes on with the next one.
    for (action, new_users, expected) in [
        ("iteration", true, 3),
        ("user", true, 3),
        ("user", false, 1),
        ("test", true, 1),
    ] {
        let main = common::module(&format!(
            r#"async function main(vu) {{
    await vu.get('/body');
    try {{ vu.stop('{action}'); }} catch (e) {{}}
    await vu.get('/never');
}}
main.__options = {{ teardown: async (vu) => {{ await vu.get('/teardown'); }} }};"#
        ));
        let f = fixture(
            &[("main", main)],
            json!({"duration": "1m", "flows": [{"flow": "main", "loops": 3, "newUserEachIteration": new_users}]}),
            json!({}),
        );
        let s = run(&f);
        assert_clean(&s);
        let seen = paths(&f);
        assert_eq!(
            seen.iter().filter(|p| *p == "/body").count(),
            expected,
            "{action}: {seen:?}"
        );
        assert!(!seen.contains(&"/never".to_owned()), "{action}: {seen:?}");
        assert_eq!(seen.last().unwrap(), "/teardown");
    }
    // Stopping before a request: the request is not sent.
    let f = fixture(
        &[(
            "main",
            common::flow(
                "if (vu.iteration === 1) vu.stop('iteration');\nawait vu.get('/skipped');",
            ),
        )],
        json!({"duration": "1m", "flows": [{"flow": "main", "loops": 3, "newUserEachIteration": false}]}),
        json!({}),
    );
    assert_clean(&run(&f));
    assert_eq!(paths(&f).len(), 2);
}

#[test]
fn stopping_a_run_interrupts_synchronous_flow_code() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    let f = script("await vu.get('/started'); while (true) {}");
    let stop = Arc::new(AtomicBool::new(false));
    let observed = f.seen.clone();
    let cancel = stop.clone();
    let timer = std::thread::spawn(move || {
        let start = Instant::now();
        while observed.lock().unwrap().is_empty() && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(100));
        cancel.store(true, Ordering::Relaxed);
    });
    let mut options = common::options("test");
    options.stop = Some(stop);
    let start = Instant::now();
    bt_engine::run(Arc::new(bt_engine::compile(&f.loaded).unwrap()), &options).unwrap();
    timer.join().unwrap();
    assert_eq!(paths(&f), ["/started"]);
    assert!(start.elapsed() < Duration::from_secs(5));
}

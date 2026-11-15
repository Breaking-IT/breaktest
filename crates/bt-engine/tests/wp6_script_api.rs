//! WP6: the script API, end to end against an in-process HTTP server.
//!
//! Most checks run inside the scripts: `check(condition, what)` fails the step with `what`,
//! which shows up in the summary's error reasons.
use bt_engine::metrics::Kind;
use bt_engine::{Options, Summary};
use bytes::Bytes;
use http_body_util::Full;
use hyper::{Response, service::service_fn};
use hyper_util::rt::TokioIo;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// `check` for inline scripts.
const CHECK: &str = "const check = (ok, what) => { if (!ok) fail(what); };";

struct Fixture {
    dir: PathBuf,
    loaded: bt_plan::load::Loaded,
    /// Path and Cookie header of every request the server saw.
    seen: Arc<Mutex<Vec<(String, String)>>>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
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

fn fixture(body: &str) -> Fixture {
    fixture_with("", body)
}

/// `defaults` holds more of the profile than the base URL, for example `scripts: {timeout: 1s}, `.
fn fixture_with(defaults: &str, body: &str) -> Fixture {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(listener.local_addr().unwrap()).unwrap();
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let log = log.clone();
                tokio::spawn(async move {
                    let _ = hyper_util::server::conn::auto::Builder::new(hyper_util::rt::TokioExecutor::new())
                        .serve_connection(
                            TokioIo::new(stream),
                            service_fn(move |r: hyper::Request<hyper::body::Incoming>| {
                                let cookie = r.headers().get("cookie").and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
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
    let dir = std::env::temp_dir().join(format!("bt-wp6-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    // These plans go on after a failed step, as the checks in their scripts expect.
    let body = body.replace("  main:\n", "  main:\n    onError: continue\n");
    let yaml = format!("version: 3\nname: Script API\nprofiles: {{local: {{{defaults}http: {{baseUrl: 'http://{}'}}}}}}\n{body}", rx.recv().unwrap());
    let path = dir.join("plan.yaml");
    std::fs::write(&path, &yaml).unwrap();
    let loaded = bt_plan::check(&path);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    Fixture { dir, loaded, seen }
}

fn run(f: &Fixture) -> Summary {
    let options = Options { test: Some("test".into()), workers: Some(1), insecure: false, validate: false, quiet: true, writer: None, events: false, csv: None, stop: None };
    bt_engine::run(Arc::new(bt_engine::compile(&f.loaded).unwrap()), &options).unwrap()
}

/// Every error reason of the run, for assertion messages.
fn reasons(s: &Summary) -> Vec<String> {
    s.entries.iter().flat_map(|((_, name), stats)| stats.reasons.keys().map(move |r| format!("{name}: {r}"))).collect()
}

fn assert_clean(s: &Summary) {
    assert_eq!(s.errors(), 0, "{:#?}", reasons(s));
}

fn paths(f: &Fixture) -> Vec<String> {
    f.seen.lock().unwrap().iter().map(|(path, _)| path.clone()).collect()
}

/// A plan with one inline script step that runs `code` (after `CHECK`), then a request to `/done`.
fn script_step(code: &str) -> String {
    script_then(code, "/done")
}

fn script_then(code: &str, path: &str) -> String {
    let code = format!("{CHECK}\n{code}").replace('\n', "\n            ");
    format!(
        "flows:\n  main:\n    steps:\n      - script:\n          inline: |\n            {code}\n      - request: {{path: '{path}'}}\ntests: {{test: {{duration: 1m, flows: [{{flow: main, loops: 1}}]}}}}\n"
    )
}

#[test]
fn sample_steps_set_their_result() {
    let f = fixture(&format!(
        r##"
flows:
  main:
    steps:
      - sample:
          name: lookup
          script:
            inline: |
              {CHECK}
              check(result.name === "lookup" && result.ok === true && result.status === 200, "defaults");
              result.name = "renamed";
              result.status = 201;
              result.body = "twelve bytes";
              result.message = "fine";
      - sample:
          name: refused
          script: {{inline: 'result.ok = false; result.status = 503; result.message = "backend said no";'}}
      - sample:
          name: timed
          script: {{inline: 'const t = Date.now(); while (Date.now() - t < 30) {{}} result.start(); result.end();'}}
      - sample:
          name: hidden
          script: {{inline: 'result.ignore(); fail("not recorded");'}}
      - sample:
          name: wrong-place
          script: {{inline: 'response.status'}}
tests: {{test: {{duration: 1m, flows: [{{flow: main, loops: 2}}]}}}}
"##
    ));
    let s = run(&f);
    let renamed = &s.entries[&(Kind::Request, "renamed".into())];
    assert_eq!((renamed.count, renamed.errors, renamed.received), (2, 0, 24), "{:#?}", reasons(&s));
    let refused = &s.entries[&(Kind::Request, "refused".into())];
    assert_eq!(refused.errors, 2);
    assert!(refused.reasons.keys().any(|r| r.contains("backend said no")), "{:?}", refused.reasons);
    // `start()` and `end()` measured nothing of the busy wait before them.
    assert!(s.entries[&(Kind::Request, "timed".into())].times.max() < 20_000);
    assert!(!s.entries.contains_key(&(Kind::Request, "hidden".into())));
    let wrong = &s.entries[&(Kind::Request, "wrong-place".into())];
    assert!(wrong.reasons.keys().any(|r| r.contains("only available in an `after` script (line 1)")), "{:?}", wrong.reasons);
}

#[test]
fn after_scripts_read_the_response_and_change_its_verdict() {
    let f = fixture(&format!(
        r##"
flows:
  main:
    steps:
      - request:
          name: order
          path: /json
          after:
            - script:
                inline: |
                  {CHECK}
                  check(response.status === 200, "status");
                  check(response.headers["x-trace"] === "abc" && response.header("X-Trace") === "abc", "headers");
                  check(response.headers["x-multi"] === "a, b", "repeated header " + response.headers["x-multi"]);
                  check(response.json().order.id === 42 && response.body.includes("lines"), "body");
                  check(response.time >= 0 && response.latency >= 0 && response.latency <= response.time + 1, "times");
                  check(response.size > response.body.length, "size counts the head too: " + response.size);
                  check(response.ok === true && response.message === "", "verdict so far");
                  vars.set("order", response.json().order.id);
      - request:
          name: rejected-by-script
          path: /json
          after: [{{script: {{inline: 'if (response.json().order.id === 42) {{ response.ok = false; response.message = "order 42 is on hold"; }}'}}}}]
      - request:
          name: accepted-by-script
          path: /missing
          assert: [{{status: 200}}]
          after: [{{script: {{inline: 'if (!response.ok && response.status === 404) response.ok = true;'}}}}]
      - request: {{path: '/order/${{order}}'}}
tests: {{test: {{duration: 1m, flows: [{{flow: main, loops: 1}}]}}}}
"##
    ));
    let s = run(&f);
    assert_eq!(s.entries[&(Kind::Request, "order".into())].errors, 0, "{:#?}", reasons(&s));
    let rejected = &s.entries[&(Kind::Request, "rejected-by-script".into())];
    assert_eq!(rejected.errors, 1);
    assert!(rejected.reasons.keys().any(|r| r.contains("order 42 is on hold")), "{:?}", rejected.reasons);
    assert_eq!(s.entries[&(Kind::Request, "accepted-by-script".into())].errors, 0, "{:#?}", reasons(&s));
    assert_eq!(paths(&f).last().unwrap(), "/order/42");
}

#[test]
fn crypto_base64_and_hmac() {
    let f = fixture(&script_then(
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
crypto.subtle.digest("SHA-1", new TextEncoder().encode("abc")).then((buffer) => {
    vars.set("digest", Array.from(new Uint8Array(buffer)).map((b) => b.toString(16).padStart(2, "0")).join(""));
});"##,
        "/done/${digest}",
    ));
    let s = run(&f);
    assert_clean(&s);
    // The digest's promise settled before the next step.
    assert_eq!(paths(&f), vec!["/done/a9993e364706816aba3e25717850c26c9cd0d89d"]);
}

#[test]
fn browser_globals() {
    let f = fixture(&script_step(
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
console.warn("console.warn goes to the log");"##,
    ));
    assert_clean(&run(&f));
}

#[test]
fn dates_in_java_patterns() {
    let f = fixture(&script_step(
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
    ));
    assert_clean(&run(&f));
}

#[test]
fn files_read_lines_and_append_relative_to_the_plan() {
    let f = fixture(&format!(
        r##"
flows:
  main:
    steps:
      - script:
          inline: |
            {CHECK}
            check(files.read("data/users.txt") === "alice\nbob\n", "read");
            const lines = files.lines("data/users.txt");
            check(lines.length === 2 && lines[1] === "bob", "lines " + JSON.stringify(lines));
            files.append("out/log.txt", `user ${{vu.number}} iteration ${{vu.iteration}}\n`);
            let threw = ""; try {{ files.read("data/none.txt"); }} catch (e) {{ threw = String(e); }}
            check(threw.includes("cannot read"), "missing file: " + threw);
  last:
    steps:
      - script:
          inline: |
            {CHECK}
            check(files.lines("out/log.txt").length === 6, "appends are read back in order: " + files.read("out/log.txt"));
tests:
  test:
    teardown: [last]
    duration: 1m
    flows: [{{flow: main, stages: [{{users: 3}}], loops: 2}}]
"##
    ));
    std::fs::create_dir_all(f.dir.join("data")).unwrap();
    std::fs::create_dir_all(f.dir.join("out")).unwrap();
    std::fs::write(f.dir.join("data/users.txt"), "alice\nbob\n").unwrap();
    let s = run(&f);
    assert_clean(&s);
    let log = std::fs::read_to_string(f.dir.join("out/log.txt")).unwrap();
    assert_eq!(log.lines().count(), 6, "{log}");
    for user in 1..=3 {
        for iteration in 0..2 {
            assert!(log.contains(&format!("user {user} iteration {iteration}\n")), "{log}");
        }
    }
}

#[test]
fn vu_tells_the_user_its_number_iteration_workload_and_start() {
    let f = fixture(&format!(
        r##"
flows:
  main:
    steps:
      - script:
          inline: |
            {CHECK}
            check(vu.startedAt instanceof Date && Date.now() - vu.startedAt.getTime() < 60000, "startedAt");
            check(vu.id === vu.number, "id is number");
      - request: {{path: '/${{= vu.workload}}/${{= vu.number}}/${{= vu.iteration}}'}}
tests: {{test: {{duration: 1m, flows: [{{name: shoppers, flow: main, stages: [{{users: 2}}], loops: 2}}]}}}}
"##
    ));
    assert_clean(&run(&f));
    let mut seen = paths(&f);
    seen.sort();
    assert_eq!(seen, vec!["/shoppers/1/0", "/shoppers/1/1", "/shoppers/2/0", "/shoppers/2/1"]);
}

#[test]
fn cookies_from_scripts_and_servers_share_one_jar() {
    let f = fixture(&format!(
        r##"
flows:
  main:
    steps:
      - request: {{path: /login}}
      - script:
          inline: |
            {CHECK}
            check(cookies.get("session") === "s3cr3t", "server cookie");
            check(cookies.get("session", "http://127.0.0.1/any") === "s3cr3t", "cookie for a URL");
            check(cookies.get("session", "http://elsewhere.example/") === undefined, "not for another host");
            cookies.set({{ name: "token", value: "t1", domain: "127.0.0.1" }});
            cookies.set({{ name: "admin", value: "x", domain: "127.0.0.1", path: "/admin" }});
      - request: {{path: /with}}
      - script: {{inline: 'cookies.clear();'}}
      - request: {{path: /without}}
tests: {{test: {{duration: 1m, flows: [{{flow: main, loops: 1}}]}}}}
"##
    ));
    assert_clean(&run(&f));
    let seen = f.seen.lock().unwrap().clone();
    assert_eq!(seen[1].0, "/with");
    assert!(seen[1].1.contains("session=s3cr3t") && seen[1].1.contains("token=t1") && !seen[1].1.contains("admin"), "{:?}", seen[1]);
    assert_eq!(seen[2], ("/without".to_owned(), String::new()));
}

#[test]
fn xml_parse_and_find() {
    let f = fixture(&format!(
        r##"
flows:
  main:
    steps:
      - request:
          path: /xml
          after:
            - script:
                inline: |
                  {CHECK}
                  const doc = xml.parse(response.body);
                  const items = doc.find("//item");
                  check(items.length === 2, "items");
                  check(items[0].attr("id") === "1" && items[0].attr("kind") === "book" && items[1].attr("kind") === undefined, "attributes");
                  check(items[0].first("//name").text === "Dune", "relative find");
                  check(doc.find("//item[price > 5]/name").map((n) => n.text).join() === "Dune", "predicates");
                  check(doc.first("count(//item)").text === "2", "functions");
                  check(items[1].xml.startsWith("<item") && doc.text.includes("Emma"), "xml and text");
                  let threw = ""; try {{ xml.parse("<a><b></a>"); }} catch (e) {{ threw = String(e); }}
                  check(threw.includes("not well-formed"), "malformed: " + threw);
                  vars.set("second", doc.find("/shop/item")[1].attr("id"));
      - request: {{path: '/item/${{second}}'}}
tests: {{test: {{duration: 1m, flows: [{{flow: main, loops: 1}}]}}}}
"##
    ));
    assert_clean(&run(&f));
    assert_eq!(paths(&f).last().unwrap(), "/item/2");
}

#[test]
fn shared_values_cross_users_and_threads() {
    let f = fixture(
        r##"
flows:
  prepare:
    steps:
      - script: {inline: 'shared.set("token", "abc"); shared.set("gone", "x"); shared.remove("gone");'}
  main:
    steps:
      - request: {path: '/use/${= shared.get("token")}/${= shared.get("gone") === undefined}'}
tests:
  test:
    setup: [prepare]
    duration: 1m
    flows: [{flow: main, stages: [{users: 4}], loops: 1}]
"##,
    );
    let options = Options { test: Some("test".into()), workers: Some(2), insecure: false, validate: false, quiet: true, writer: None, events: false, csv: None, stop: None };
    let s = bt_engine::run(Arc::new(bt_engine::compile(&f.loaded).unwrap()), &options).unwrap();
    assert_clean(&s);
    assert_eq!(paths(&f), vec!["/use/abc/true"; 4]);
}

#[test]
fn stop_ends_the_iteration_the_user_or_the_test() {
    for (action, expected) in [("iteration", 3), ("user", 1), ("test", 1)] {
        let f = fixture(&format!(
            r##"
flows:
  main:
    teardown: [{{request: {{path: /teardown}}}}]
    steps:
      - request: {{path: /body}}
      - script: {{inline: 'try {{ stop.{action}(); }} catch (e) {{}} vars.set("after", "ran");'}}
      - request: {{path: /never}}
tests: {{test: {{duration: 1m, flows: [{{flow: main, loops: 3}}]}}}}
"##
        ));
        let s = run(&f);
        assert_clean(&s);
        let seen = paths(&f);
        assert_eq!(seen.iter().filter(|p| *p == "/body").count(), expected, "{action}: {seen:?}");
        assert!(!seen.contains(&"/never".to_owned()), "{action}: {seen:?}");
        assert_eq!(seen.last().unwrap(), "/teardown");
    }
    // In a `before` script the request is not sent.
    let f = fixture(
        r##"
flows:
  main:
    steps:
      - request: {path: /skipped, before: [{script: {inline: 'if (vu.iteration === 1) stop.iteration();'}}]}
tests: {test: {duration: 1m, flows: [{flow: main, loops: 3}]}}
"##,
    );
    assert_clean(&run(&f));
    assert_eq!(paths(&f).len(), 2);
}

/// JMeter's PreProcessors run before their sampler is filled in: a variable a `before` hook
/// sets reaches the same request. Hooks from the first that uses `request` on see the
/// request filled in, and can change it.
#[test]
fn before_hooks_set_variables_for_their_own_request() {
    let f = fixture(
        r##"
flows:
  main:
    steps:
      - request:
          path: '/card/${card}'
          before:
            - script: {inline: 'vars.put("card", "4111-" + vu.iteration);'}
            - script: {inline: 'vars.put("late", "x"); request.url = request.url + "?seen=" + (request.url.includes("4111") ? "yes" : "no");'}
            - script: {inline: 'vars.put("card", "changed-too-late");'}
      - request: {path: '/next/${late}/${card}'}
tests: {test: {duration: 1m, flows: [{flow: main, loops: 2}]}}
"##,
    );
    assert_clean(&run(&f));
    assert_eq!(paths(&f), ["/card/4111-0?seen=yes", "/next/x/changed-too-late", "/card/4111-1?seen=yes", "/next/x/changed-too-late"]);
}

#[test]
fn a_script_over_its_time_limit_fails_the_step_not_the_user() {
    let f = fixture_with(
        "scripts: {timeout: 100ms}, ",
        r##"
flows:
  main:
    steps:
      - script: {inline: 'try { while (true) {} } catch (e) {} '}
      - script: {inline: 'vars.set("next", "fine");'}
      - request: {path: '/after/${next}'}
tests: {test: {duration: 1m, flows: [{flow: main, loops: 2}]}}
"##,
    );
    let started = std::time::Instant::now();
    let s = run(&f);
    assert!(started.elapsed() < std::time::Duration::from_secs(3), "{:?}", started.elapsed());
    assert_eq!(s.errors(), 2, "{:#?}", reasons(&s));
    assert!(reasons(&s).iter().all(|r| r.contains("time limit of 100ms")), "{:#?}", reasons(&s));
    assert_eq!(paths(&f), vec!["/after/fine"; 2]);
}

#[test]
fn bt_check_refuses_a_zero_time_limit() {
    let dir = std::env::temp_dir().join(format!("bt-wp6-check-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("plan.yaml");
    std::fs::write(&path, "version: 3\nname: x\nprofiles: {local: {scripts: {timeout: 0s}}}\nflows: {main: {steps: [{script: {inline: '1'}}]}}\ntests: {test: {duration: 1m, flows: [{flow: main, loops: 1}]}}\n").unwrap();
    let loaded = bt_plan::check(&path);
    assert!(loaded.diagnostics.iter().any(|d| format!("{d:?}").contains("script-timeout")), "{:?}", loaded.diagnostics);
    std::fs::remove_dir_all(dir).unwrap();
}

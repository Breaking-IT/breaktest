//! How a page's Chrome DevTools `Network.*` events become request records
//! (`script/browser-capture.js`), fed through V8 without a browser.
//!
//! `browser/cdp-network.json` holds what Chromium 145 (Playwright 1.58.2's headless shell)
//! sent on a page's CDP session with `Network.enable`, against a small local site: a page
//! with a stylesheet, a script, an image, a missing image, a `data:` image and two fetches
//! (`journey`), the same page again from the memory cache (`returning`) and, in a new page,
//! from the disk cache (`disk`), a redirect (`redirect`), a 500 document (`broken`), a fetch
//! the page aborts and an image on a refused port (`cancel`), and the page and a redirect
//! over HTTP/2 with TLS (`h2`, `h2-redirect`).
//!
//! Against a second site, whose page, stylesheet (`ETag`, `no-cache`) and script
//! (`Last-Modified`, `max-age=0, must-revalidate`) must be revalidated: the page loaded and
//! then navigated to again, the server answering 304 (`revalidate`), and loaded in a new page
//! and reloaded (`reload`); a script with `max-age=1, stale-while-revalidate=60` loaded again
//! after 1.5 s (`swr`); two range fetches of one cacheable file, the second partly from the
//! disk cache (`range`); fetches a service worker answers, from the network and of its own
//! (`service-worker`); and a `rel=prefetch`, a `rel=preload` and a speculation-rules prefetch,
//! then the navigation to the prefetched page (`prefetch`).

use serde_json::Value;

const EVENTS: &str = include_str!("browser/cdp-network.json");

/// Each sequence's finished records, in the order they finished, and how many requests are
/// left open.
fn translate() -> Value {
    let driver = format!(
        r#"(() => {{
            const fixtures = {EVENTS};
            const out = {{}};
            for (const [name, f] of Object.entries(fixtures)) {{
                const page = __btCapture.page(f.mainFrame), done = [];
                for (const e of f.events) __btCapture.feed(page, e.method, e.params, done);
                out[name] = {{
                    open: page.requests.size,
                    records: done.map(r => ({{...r.sample, details: __btCapture.details(r)}})),
                }};
            }}
            return JSON.stringify(out);
        }})()"#
    );
    let source = format!("{}\n{driver}", bt_engine::testing::BROWSER_CAPTURE);
    serde_json::from_str(&bt_engine::evaluate_project(&source).unwrap()).unwrap()
}

fn records<'a>(all: &'a Value, sequence: &str) -> &'a Vec<Value> {
    all[sequence]["records"].as_array().unwrap()
}

fn named<'a>(records: &'a [Value], name: &str) -> &'a Value {
    records
        .iter()
        .find(|r| r["name"] == name)
        .unwrap_or_else(|| panic!("no {name} in {:#?}", names(records)))
}

fn names(records: &[Value]) -> Vec<&str> {
    records
        .iter()
        .map(|r| r["name"].as_str().unwrap())
        .collect()
}

fn ms(record: &Value, key: &str) -> f64 {
    record[key].as_f64().unwrap_or(0.0)
}

/// The phases add up to the elapsed time, and none is negative.
fn assert_phases(record: &Value) {
    let parts = [
        "dnsMs",
        "connectMs",
        "sslMs",
        "gapMs",
        "waitMs",
        "receiveMs",
    ]
    .map(|key| ms(record, key));
    assert!(parts.iter().all(|&p| p >= 0.0), "{record:#}");
    let sum: f64 = parts.iter().sum();
    assert!(
        (sum - ms(record, "elapsedMs")).abs() < 0.01,
        "phases {sum} of {}: {record:#}",
        ms(record, "elapsedMs")
    );
    assert!(ms(record, "ttfbMs") <= ms(record, "elapsedMs"));
}

#[test]
fn a_page_load_gives_one_record_per_request_with_its_phases() {
    let all = translate();
    let journey = records(&all, "journey");
    let mut got = names(journey);
    got.sort();
    // The `data:` image is no request.
    assert_eq!(
        got,
        [
            "GET /",
            "GET /api",
            "GET /app.js",
            "GET /logo.png",
            "GET /missing.png",
            "GET /style.css",
            "POST /api"
        ]
    );
    assert_eq!(all["journey"]["open"], 0);
    for record in journey {
        assert_phases(record);
        assert_eq!(record["protocol"], "HTTP/1.1");
        assert!(record["received"].as_f64().unwrap() > 0.0);
        assert!(record["sent"].as_f64().unwrap() > 100.0, "{record:#}");
    }
    let document = named(journey, "GET /");
    assert_eq!(document["document"], true);
    assert_eq!(document["resourceType"], "document");
    assert_eq!(document["status"], 200);
    assert!(document["error"].is_null());
    // A new connection: DNS and connect, no TLS.
    assert_eq!(document["reused"], false);
    assert!(document["dnsMs"].is_number() && document["connectMs"].is_number());
    assert!(document["sslMs"].is_null());
    assert_eq!(document["remoteIp"], "127.0.0.1");
    // Received from the wire, the body without the headers, decoded as it arrived.
    assert_eq!(document["received"], 479);
    assert_eq!(document["encodedBytes"], 479 - 171);
    assert_eq!(document["decodedBytes"], 296);
    // Its start on the wall clock: the request's wall time moved to the network start.
    let sent = &EVENTS_JSON.with(|v| v.clone())["journey"]["events"][0]["params"];
    let start = sent["wallTime"].as_f64().unwrap() * 1000.0;
    assert!((ms(document, "startEpochMs") - start).abs() < 5.0);
    assert!(ms(document, "startEpochMs") >= start);
    // A connection the page already had.
    let style = named(journey, "GET /style.css");
    assert_eq!(style["reused"], true);
    assert_eq!(style["resourceType"], "stylesheet");
    assert_eq!(style["document"], false);
    assert!(style["dnsMs"].is_null() && style["connectMs"].is_null());
    assert_eq!(named(journey, "GET /app.js")["resourceType"], "script");
    assert_eq!(named(journey, "GET /logo.png")["resourceType"], "image");
    // A missing subresource is a failed record; it is no document.
    let missing = named(journey, "GET /missing.png");
    assert_eq!(missing["status"], 404);
    assert_eq!(missing["error"], "status 404");
    assert_eq!(missing["document"], false);
    // The fetches: a query is not part of the name, a post body is kept.
    let get = named(journey, "GET /api");
    assert_eq!(get["resourceType"], "fetch");
    assert!(get["url"].as_str().unwrap().ends_with("/api?x=1"));
    let post = named(journey, "POST /api");
    assert_eq!(post["details"]["body"], "a=1&b=2");
    assert_eq!(post["details"]["bodySize"], 7);
    assert!(
        post["details"]["request"]
            .as_str()
            .unwrap()
            .starts_with("POST http://127.0.0.1:")
    );
    assert!(
        post["details"]["response"]
            .as_str()
            .unwrap()
            .starts_with("HTTP/1.1 200 OK\n")
    );
}

thread_local! {
    static EVENTS_JSON: Value = serde_json::from_str(EVENTS).unwrap();
}

/// The names of a sequence's records, sorted.
fn sorted(all: &Value, sequence: &str) -> Vec<String> {
    let mut got: Vec<String> = names(records(all, sequence))
        .into_iter()
        .map(str::to_owned)
        .collect();
    got.sort();
    got
}

#[test]
fn cache_hits_are_no_records() {
    let all = translate();
    // From the memory cache (`requestServedFromCache`) and the disk cache (`fromDiskCache`):
    // nothing went over the wire, so there is nothing to record.
    assert_eq!(
        sorted(&all, "returning"),
        ["GET /", "GET /api", "GET /missing.png", "POST /api"]
    );
    assert_eq!(
        sorted(&all, "disk"),
        ["GET /", "GET /api", "GET /missing.png", "POST /api"]
    );
    for sequence in ["returning", "disk"] {
        assert_eq!(all[sequence]["open"], 0, "{sequence}");
        for record in records(&all, sequence) {
            assert!(record["received"].as_f64().unwrap() > 0.0, "{record:#}");
        }
    }
}

#[test]
fn a_revalidation_answered_304_is_a_record_with_what_went_over_the_wire() {
    let all = translate();
    let revalidate = records(&all, "revalidate");
    assert_eq!(revalidate.len(), 6, "{:#?}", names(revalidate));
    assert_eq!(all["revalidate"]["open"], 0);
    let (first, second) = revalidate.split_at(3);
    for record in first {
        assert_eq!(record["status"], 200, "{record:#}");
    }
    // Chromium presents the revalidated document as the cached 200 (`responseReceived`); its
    // `responseReceivedExtraInfo` says 304, and so does the record. The subresources it
    // presents as 304.
    let presented: Vec<i64> = EVENTS_JSON.with(|v| {
        v["revalidate"]["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["method"] == "Network.responseReceived")
            .skip(3)
            .map(|e| e["params"]["response"]["status"].as_i64().unwrap())
            .collect()
    });
    assert_eq!(presented, [200, 304, 304]);
    for record in second {
        assert_eq!(record["status"], 304, "{record:#}");
        assert!(record["error"].is_null(), "a 304 is a success: {record:#}");
        assert_phases(record);
        // Headers only came over the wire; the body the page used is the cached one.
        let received = record["received"].as_f64().unwrap();
        assert!(received > 100.0 && received < 250.0, "{record:#}");
        assert_eq!(record["encodedBytes"], 0);
        assert_eq!(record["decodedBytes"], 0);
        assert!(record["compression"].is_null());
        // The exchange's own headers: the conditional request and the 304 as sent.
        let details = &record["details"];
        let response = details["response"].as_str().unwrap();
        assert!(
            response.starts_with("HTTP/1.1 304 Not Modified\n"),
            "{response}"
        );
        assert!(response.contains("X-Wire: 304"), "{response}");
        assert!(!response.contains("Content-Type"), "{response}");
        assert_eq!(details["contentType"], "");
        let request = details["request"].as_str().unwrap();
        assert!(
            request.contains("If-None-Match") || request.contains("If-Modified-Since"),
            "{request}"
        );
    }
    assert_eq!(named(second, "GET /")["document"], true);
    assert_eq!(named(second, "GET /")["received"], 166);
    assert!(
        named(second, "GET /app.js")["details"]["request"]
            .as_str()
            .unwrap()
            .contains("If-Modified-Since: Wed, 01 Jan 2025 00:00:00 GMT")
    );
    // A reload revalidates too, and Chromium presents more of them as 200.
    let reload = records(&all, "reload");
    assert_eq!(reload.len(), 6, "{:#?}", names(reload));
    assert!(reload.iter().all(|r| r["status"] == 304), "{reload:#?}");
}

#[test]
fn neighbouring_cache_cases() {
    let all = translate();
    // stale-while-revalidate: the page used the stale copy from the memory cache (no record),
    // and Chromium revalidated it in the background, a request of its own: a 304 record.
    let swr = records(&all, "swr");
    assert_eq!(
        sorted(&all, "swr"),
        [
            "GET /swr.html",
            "GET /swr.html",
            "GET /swr.js",
            "GET /swr.js"
        ]
    );
    let scripts: Vec<&Value> = swr.iter().filter(|r| r["name"] == "GET /swr.js").collect();
    assert_eq!(scripts[0]["status"], 200);
    assert_eq!(scripts[1]["status"], 304);
    assert_eq!(scripts[1]["resourceType"], "other");
    // A range Chromium completes from a partly cached file: flagged `fromDiskCache`, but it
    // sent the missing range (`requestWillBeSentExtraInfo`), so it is a record.
    let range = records(&all, "range");
    assert_eq!(
        sorted(&all, "range"),
        ["GET /range.bin", "GET /range.bin", "GET /range.html"]
    );
    let partial = range
        .iter()
        .filter(|r| r["name"] == "GET /range.bin")
        .nth(1)
        .unwrap();
    assert_eq!(partial["status"], 206);
    assert_eq!(partial["received"], 378);
    assert!(
        partial["details"]["request"]
            .as_str()
            .unwrap()
            .contains("Range: bytes=100-199")
    );
    // What a service worker answers, from the network or by itself, is not seen as a request
    // of the page: the worker's own fetch runs in the worker.
    assert_eq!(
        sorted(&all, "service-worker"),
        ["GET /sw.html", "GET /sw.html"]
    );
    // A speculation-rules prefetch goes over the wire (resource type `prefetch`); the
    // navigation it serves later, and the script prefetched into the cache, do not.
    let prefetch = records(&all, "prefetch");
    assert_eq!(
        sorted(&all, "prefetch"),
        [
            "GET /next.html",
            "GET /prefetch.html",
            "GET /prefetched.js",
            "GET /preloaded.js"
        ]
    );
    let next = named(prefetch, "GET /next.html");
    assert_eq!(next["resourceType"], "prefetch");
    assert_eq!(next["document"], false);
    assert_eq!(
        named(prefetch, "GET /prefetched.js")["resourceType"],
        "other"
    );
    for sequence in ["swr", "range", "service-worker", "prefetch"] {
        assert_eq!(all[sequence]["open"], 0, "{sequence}");
    }
}

#[test]
fn a_redirect_gives_one_record_per_hop() {
    let all = translate();
    let redirect = records(&all, "redirect");
    let hops: Vec<&Value> = redirect.iter().filter(|r| r["document"] == true).collect();
    assert_eq!(hops.len(), 2, "{:#?}", names(redirect));
    assert_eq!(hops[0]["name"], "GET /redirect");
    assert_eq!(hops[0]["status"], 302);
    assert!(hops[0]["error"].is_null());
    assert_eq!(hops[1]["name"], "GET /");
    assert_eq!(hops[1]["status"], 200);
    // The first hop's raw headers arrive after the second hop is sent: each hop gets its own.
    for (hop, line) in [
        (hops[0], "HTTP/1.1 302 Found\n"),
        (hops[1], "HTTP/1.1 200 OK\n"),
    ] {
        let response = hop["details"]["response"].as_str().unwrap();
        assert!(response.starts_with(line), "{response}");
    }
    // The first hop ends when the second is sent.
    assert!(
        ms(hops[0], "startEpochMs") + ms(hops[0], "elapsedMs") <= ms(hops[1], "startEpochMs") + 0.5
    );
    for hop in hops {
        assert_phases(hop);
    }
    let h2 = records(&all, "h2-redirect");
    assert_eq!(named(h2, "GET /redirect")["status"], 302);
    assert_eq!(named(h2, "GET /redirect")["protocol"], "HTTP/2");
}

#[test]
fn a_failed_document_and_failed_and_cancelled_requests() {
    let all = translate();
    let broken = records(&all, "broken");
    assert_eq!(broken.len(), 1);
    assert_eq!(broken[0]["name"], "GET /broken");
    assert_eq!(broken[0]["document"], true);
    assert_eq!(broken[0]["error"], "status 500");
    let cancel = records(&all, "cancel");
    // The aborted fetch is not a record; the refused image is a failed one, named with its
    // host because it is another origin (another port).
    assert_eq!(cancel.len(), 2, "{:#?}", names(cancel));
    assert!(cancel.iter().all(|r| r["name"] != "GET /slow"));
    let refused = cancel
        .iter()
        .find(|r| r["name"].as_str().unwrap().ends_with("/refused.png"))
        .unwrap();
    assert!(
        refused["name"]
            .as_str()
            .unwrap()
            .starts_with("GET 127.0.0.1:")
    );
    assert_eq!(refused["status"], 0);
    assert_eq!(refused["error"], "net::ERR_CONNECTION_REFUSED");
    assert_eq!(refused["resourceType"], "image");
    assert_eq!(all["cancel"]["open"], 0);
}

#[test]
fn http2_over_tls_on_one_connection() {
    let all = translate();
    let h2 = records(&all, "h2");
    assert_eq!(h2.len(), 7, "{:#?}", names(h2));
    for record in h2 {
        assert_eq!(record["protocol"], "HTTP/2", "{record:#}");
        assert_eq!(record["tlsVersion"], "TLSv1_3");
        assert_phases(record);
    }
    let document = named(h2, "GET /");
    assert_eq!(document["reused"], false);
    // TLS apart from the connection, as protocol requests have it.
    let ssl = ms(document, "sslMs");
    assert!(ssl > 0.0);
    let event = EVENTS_JSON.with(|v| {
        v["h2"]["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["method"] == "Network.responseReceived")
            .unwrap()["params"]["response"]["timing"]
            .clone()
    });
    let whole = event["connectEnd"].as_f64().unwrap() - event["connectStart"].as_f64().unwrap();
    assert!((ms(document, "connectMs") + ssl - whole).abs() < 0.001);
    // Every request after the first shares its connection.
    for record in h2.iter().filter(|r| r["name"] != "GET /") {
        assert_eq!(record["reused"], true, "{record:#}");
    }
}

/// The filter of a page as the glue makes it: `block` and `ignore` patterns compiled by
/// bt-plan, their expressions as `RegExp`s.
fn filter_source(block: &[&str], ignore: &[&str]) -> String {
    let list = |patterns: &[&str]| -> String {
        let items: Vec<String> = patterns
            .iter()
            .map(|p| {
                let pattern = bt_plan::url_pattern::UrlPattern::parse(p).unwrap();
                format!(
                    "{{pattern: {}, regex: new RegExp({})}}",
                    serde_json::to_string(p).unwrap(),
                    serde_json::to_string(pattern.regex()).unwrap()
                )
            })
            .collect();
        format!("[{}]", items.join(", "))
    };
    format!("{{block: {}, ignore: {}}}", list(block), list(ignore))
}

/// Sequence `name` (recorded, or `events` given here) fed through a page with this filter:
/// its records, and what the page still holds afterwards.
fn filtered(name: &str, events: Option<&str>, block: &[&str], ignore: &[&str]) -> Value {
    let filter = filter_source(block, ignore);
    let fixture = match events {
        Some(events) => format!("{{mainFrame: \"MAIN\", events: {events}}}"),
        None => format!("({EVENTS})[{}]", serde_json::to_string(name).unwrap()),
    };
    let driver = format!(
        r#"(() => {{
            const f = {fixture};
            const page = __btCapture.page(f.mainFrame, {filter}), done = [];
            for (const e of f.events) __btCapture.feed(page, e.method, e.params, done);
            return JSON.stringify({{
                held: [page.requests.size, page.early.size, page.extras.size, page.waiting.size],
                records: done.map(r => ({{...r.sample, blocked: r.blocked,
                    details: r.sample && !r.sample.unrecorded ? __btCapture.details(r) : undefined}})),
            }});
        }})()"#
    );
    let source = format!("{}\n{driver}", bt_engine::testing::BROWSER_CAPTURE);
    serde_json::from_str(&bt_engine::evaluate_project(&source).unwrap()).unwrap()
}

#[test]
fn ignored_subresources_give_no_record_and_leave_nothing_behind() {
    let all = translate();
    let every = names(records(&all, "journey"));
    let out = filtered("journey", None, &[], &["**/*.png", "**/api"]);
    let kept = out["records"].as_array().unwrap();
    // The images (one of them a 404, which fails nothing now) and the fetch of `/api`
    // without a query (`POST /api`); `GET /api?x=1` stays.
    let expected: Vec<&str> = every
        .iter()
        .copied()
        .filter(|n| !n.ends_with(".png") && *n != "POST /api")
        .collect();
    assert!(expected.contains(&"GET /api"));
    assert_eq!(names(kept), expected);
    assert_eq!(out["held"], serde_json::json!([0, 0, 0, 0]));
    // What is kept is what it was without the filter.
    for record in kept {
        let before = named(records(&all, "journey"), record["name"].as_str().unwrap());
        assert_eq!(record["details"], before["details"]);
        assert_eq!(record["received"], before["received"]);
    }
}

#[test]
fn an_ignored_redirect_hop_leaves_the_next_hop_its_own_headers() {
    let out = filtered("redirect", None, &[], &["http://127.0.0.1:64798/redirect"]);
    let kept = out["records"].as_array().unwrap();
    assert!(
        !names(kept).contains(&"GET /redirect"),
        "{:#?}",
        names(kept)
    );
    let document = named(kept, "GET /");
    assert_eq!(document["status"], 200);
    // The ignored hop's raw headers arrive after the next hop is sent: they stay its own.
    let response = document["details"]["response"].as_str().unwrap();
    assert!(response.starts_with("HTTP/1.1 200 OK\n"), "{response}");
    assert_eq!(out["held"], serde_json::json!([0, 0, 0, 0]));
}

#[test]
fn an_ignored_main_document_that_fails_is_a_failed_page_load_without_a_sample() {
    let out = filtered("broken", None, &[], &["127.0.0.1"]);
    assert_eq!(
        out["records"],
        serde_json::json!([{
            "name": "GET /broken", "url": "http://127.0.0.1:64798/broken", "method": "GET",
            "resourceType": "document", "document": true, "status": 500, "error": "status 500",
            "unrecorded": true,
        }])
    );
    // One that loads is nothing at all.
    let out = filtered("journey", None, &[], &["127.0.0.1"]);
    assert_eq!(out["records"], serde_json::json!([]));
    assert_eq!(out["held"], serde_json::json!([0, 0, 0, 0]));
}

#[test]
fn blocked_requests_give_no_sample_and_a_blocked_main_document_a_failed_page_load() {
    let events = r#"[
        {"method": "Network.requestWillBeSent", "params": {"requestId": "d", "frameId": "MAIN", "type": "Document",
            "timestamp": 1, "wallTime": 1000, "request": {"url": "https://shop.test/", "method": "GET", "headers": {}}}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "a", "frameId": "MAIN", "type": "Script",
            "timestamp": 1, "wallTime": 1000, "request": {"url": "https://www.google-analytics.com/g.js", "method": "GET", "headers": {}}}},
        {"method": "Network.loadingFailed", "params": {"requestId": "a", "timestamp": 1.1, "type": "Script",
            "errorText": "net::ERR_BLOCKED_BY_CLIENT", "blockedReason": "inspector"}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "c", "frameId": "MAIN", "type": "Fetch",
            "timestamp": 1, "wallTime": 1000, "request": {"url": "https://shop.test/csp", "method": "GET", "headers": {}}}},
        {"method": "Network.loadingFailed", "params": {"requestId": "c", "timestamp": 1.1, "type": "Fetch",
            "errorText": "net::ERR_BLOCKED_BY_CLIENT", "blockedReason": "csp"}},
        {"method": "Network.loadingFailed", "params": {"requestId": "d", "timestamp": 1.2, "type": "Document",
            "errorText": "net::ERR_BLOCKED_BY_CLIENT", "blockedReason": "inspector"}}
    ]"#;
    let out = filtered(
        "",
        Some(events),
        &["google-analytics.com", "shop.test"],
        &["**/**"],
    );
    let records = out["records"].as_array().unwrap();
    // The script: blocked, no sample. Another block (CSP) is none of bt's: dropped as before.
    assert_eq!(records.len(), 2, "{records:#?}");
    assert_eq!(records[0]["blocked"], "google-analytics.com");
    assert!(records[0].get("name").is_none(), "{:#}", records[0]);
    assert_eq!(records[1]["blocked"], "shop.test");
    assert_eq!(
        records[1]["error"],
        "blocked by the browser.block pattern `shop.test`"
    );
    assert_eq!(records[1]["unrecorded"], true);
    assert_eq!(records[1]["document"], true);
    assert_eq!(out["held"], serde_json::json!([0, 0, 0, 0]));
}

/// bt-plan's table of pattern cases, run with V8's `RegExp` on the expressions bt-plan
/// compiles: the browser glue matches what `bt check` and the docs say.
#[test]
fn the_shared_pattern_cases_hold_in_v8() {
    let cases: Value =
        serde_json::from_str(include_str!("../../bt-plan/tests/url-patterns.json")).unwrap();
    let mut checks = Vec::new();
    for case in cases["matches"].as_array().unwrap() {
        let source = case["pattern"].as_str().unwrap();
        let regex = bt_plan::url_pattern::UrlPattern::parse(source).unwrap();
        for (key, expected) in [("match", true), ("miss", false)] {
            for url in case[key].as_array().unwrap() {
                // The glue matches request URLs, which come without a fragment.
                let url = url.as_str().unwrap().split('#').next().unwrap();
                checks.push(serde_json::json!([source, regex.regex(), url, expected]));
            }
        }
    }
    let driver = format!(
        r#"JSON.stringify({}.filter(([s, re, url, want]) => new RegExp(re).test(url) !== want))"#,
        serde_json::to_string(&checks).unwrap()
    );
    let wrong: Value =
        serde_json::from_str(&bt_engine::evaluate_project(&driver).unwrap()).unwrap();
    assert_eq!(wrong, serde_json::json!([]));
    assert!(checks.len() > 50, "{}", checks.len());
}

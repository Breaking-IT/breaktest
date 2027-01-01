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
                    records: done.map(r => ({{...r.sample, details: __btCapture.details(r),
                        links: __btCapture.links(page, r)}})),
                }};
            }}
            return JSON.stringify(out);
        }})()"#
    );
    let source = format!("{}\n{driver}", bt_engine::testing::BROWSER_CAPTURE);
    serde_json::from_str(&bt_engine::evaluate_project(&source).unwrap()).unwrap()
}

#[test]
fn load_capture_keeps_every_sample_and_error_detail_without_validation_metadata() {
    let driver = format!(
        r#"(() => {{
            const read = (f, inspect) => {{
                const p = __btCapture.page(f.mainFrame, undefined, "", inspect);
                const done = [];
                for (const e of f.events)
                    __btCapture.feed(p, e.method, e.params, e.method === "Network.dataReceived" ? undefined : done);
                if (!inspect && done.some(r => r.cookies || (r.initiator && r.initiator.type !== "preflight")))
                    throw new Error("validation metadata retained");
                return done.map(r => [r.sample, __btCapture.details(r)]);
            }};
            const out = {{}};
            for (const [name, f] of Object.entries({EVENTS}))
                out[name] = [read(f, true), read(f, false)];
            return JSON.stringify(out);
        }})()"#
    );
    let source = format!("{}\n{driver}", bt_engine::testing::BROWSER_CAPTURE);
    let out: Value = serde_json::from_str(&bt_engine::evaluate_project(&source).unwrap()).unwrap();
    for (name, pair) in out.as_object().unwrap() {
        assert_eq!(pair[0], pair[1], "{name}");
    }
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
    for hop in &hops {
        assert_phases(hop);
    }
    // Both hops under Chromium's one id, each a request id of its own; the second names the first.
    assert_eq!(
        hops[1]["links"]["requestId"],
        format!("{}:1", hops[0]["links"]["requestId"].as_str().unwrap())
    );
    assert_eq!(
        hops[1]["links"]["redirectedFrom"],
        hops[0]["links"]["requestId"]
    );
    assert!(hops[0]["links"].get("redirectedFrom").is_none());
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
    // Chromium's code, and where no connection was made to.
    let port = refused["url"]
        .as_str()
        .unwrap()
        .split([':', '/'])
        .nth(4)
        .unwrap();
    assert_eq!(
        refused["error"],
        format!("net::ERR_CONNECTION_REFUSED · no connection to 127.0.0.1:{port} (IPv4)")
    );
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
                    details: r.sample ? __btCapture.details(r) : undefined}})),
            }});
        }})()"#
    );
    let source = format!("{}\n{driver}", bt_engine::testing::BROWSER_CAPTURE);
    serde_json::from_str(&bt_engine::evaluate_project(&source).unwrap()).unwrap()
}

#[test]
fn post_size_includes_bytes_omitted_from_cdp_even_with_late_headers() {
    let events = r#"[
        {"method":"Network.requestWillBeSent","params":{"requestId":"p","timestamp":1,"wallTime":1000,
            "request":{"url":"https://shop.test/big","method":"POST","hasPostData":true,"headers":{}}}},
        {"method":"Network.responseReceived","params":{"requestId":"p","hasExtraInfo":true,
            "response":{"status":200,"headers":{}}}},
        {"method":"Network.loadingFinished","params":{"requestId":"p","timestamp":2,"encodedDataLength":10}},
        {"method":"Network.requestWillBeSentExtraInfo","params":{"requestId":"p","headers":{"content-length":"80000"}}},
        {"method":"Network.responseReceivedExtraInfo","params":{"requestId":"p","statusCode":200,"headers":{}}}
    ]"#;
    let result = filtered("", Some(events), &[], &[]);
    assert_eq!(result["held"], serde_json::json!([0, 0, 0, 0]));
    let sample = &result["records"][0];
    let headers = "POST /big HTTP/1.1\r\ncontent-length: 80000\r\n\r\n";
    assert_eq!(sample["sent"], headers.len() + 80_000);
    assert_eq!(sample["details"]["bodySize"], 80_000);
    assert!(sample["details"].get("body").is_none());

    let partial = events.replace(
        r#""hasPostData":true"#,
        r#""hasPostData":true,"postData":"é""#,
    );
    let result = filtered("", Some(&partial), &[], &[]);
    assert_eq!(result["records"][0]["sent"], headers.len() + 80_000);
    assert_eq!(result["records"][0]["details"]["body"], "é");
}

#[test]
fn raw_request_headers_can_arrive_after_a_redirect_or_loading_finished() {
    // Both hops use the same id. Delay the raw headers until after the next hop
    // starts and the final response finishes, preserving their own event order.
    let fixtures: Value = serde_json::from_str(EVENTS).unwrap();
    let events = fixtures["redirect"]["events"].as_array().unwrap();
    let id = &events[0]["params"]["requestId"];
    let hops: Vec<_> = events
        .iter()
        .filter(|e| &e["params"]["requestId"] == id)
        .collect();
    let replay = |events: &[&Value]| {
        let json = serde_json::to_string(events).unwrap();
        filtered("", Some(&json), &[], &[])
    };
    let expected = replay(&hops);
    assert_eq!(expected["records"].as_array().unwrap().len(), 2);
    assert_eq!(expected["held"], serde_json::json!([0, 0, 0, 0]));
    let mut during_redirect = hops.clone();
    assert_eq!(hops[1]["method"], "Network.requestWillBeSentExtraInfo");
    assert_eq!(hops[2]["method"], "Network.requestWillBeSent");
    during_redirect.swap(1, 2);
    assert_eq!(replay(&during_redirect), expected);

    let (mut delayed, extra): (Vec<_>, Vec<_>) = hops
        .into_iter()
        .partition(|e| !e["method"].as_str().unwrap().ends_with("ExtraInfo"));
    assert_eq!(extra.len(), 4);
    delayed.extend(extra);
    assert_eq!(replay(&delayed), expected);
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
fn an_ignored_main_document_is_nothing_whether_it_fails_or_loads() {
    let out = filtered("broken", None, &[], &["127.0.0.1"]);
    assert_eq!(out["records"], serde_json::json!([]));
    let out = filtered("journey", None, &[], &["127.0.0.1"]);
    assert_eq!(out["records"], serde_json::json!([]));
    assert_eq!(out["held"], serde_json::json!([0, 0, 0, 0]));
}

#[test]
fn blocked_requests_give_no_sample_and_fail_nothing() {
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
    // The script: blocked, no sample. Another block (the page's CSP) is none of bt's: a
    // failure of the page, which says what blocked it.
    assert_eq!(records.len(), 3, "{records:#?}");
    assert_eq!(records[0]["blocked"], "google-analytics.com");
    assert!(records[0].get("name").is_none(), "{:#}", records[0]);
    assert_eq!(records[1]["name"], "GET /csp");
    assert_eq!(
        records[1]["error"],
        "net::ERR_BLOCKED_BY_CLIENT · blocked: csp, by the page's Content-Security-Policy"
    );
    assert_eq!(records[2]["blocked"], "shop.test");
    assert!(records[2].get("name").is_none(), "{:#}", records[2]);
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

#[test]
fn a_cors_refusal_names_its_cause_its_preflight_and_keeps_the_refused_response() {
    // As Chromium 145 sends them: the preflight first, under an id of its own and naming the
    // request it is for; the raw response of the refused request before the request itself.
    let events = r#"[
        {"method": "Network.requestWillBeSent", "params": {"requestId": "P1", "type": "Preflight", "initiator": {"type": "preflight", "requestId": "r.3"},
            "timestamp": 1.01, "wallTime": 1000.01, "request": {"url": "https://api.test/items", "method": "OPTIONS", "headers": {}}}},
        {"method": "Network.responseReceivedExtraInfo", "params": {"requestId": "P1", "statusCode": 204, "headers": {"access-control-allow-origin": "*"}}},
        {"method": "Network.responseReceived", "params": {"requestId": "P1", "type": "Preflight", "hasExtraInfo": true,
            "response": {"status": 204, "statusText": "No Content", "headers": {}, "protocol": "h2", "remoteIPAddress": "2001:db8::1", "remotePort": 443}}},
        {"method": "Network.loadingFinished", "params": {"requestId": "P1", "timestamp": 1.02, "encodedDataLength": 100}},
        {"method": "Network.responseReceivedExtraInfo", "params": {"requestId": "r.2", "statusCode": 403, "headers": {"content-type": "text/html"},
            "headersText": "HTTP/1.1 403 Forbidden\r\ncontent-type: text/html\r\n\r\n"}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "r.2", "frameId": "MAIN", "type": "Fetch",
            "timestamp": 1.03, "wallTime": 1000.03, "request": {"url": "https://api.test/denied", "method": "GET", "headers": {}}}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "r.3", "frameId": "MAIN", "type": "Fetch",
            "timestamp": 1.03, "wallTime": 1000.03, "request": {"url": "https://api.test/items", "method": "GET", "headers": {"X-Custom": "1"}}}},
        {"method": "Network.loadingFailed", "params": {"requestId": "r.2", "timestamp": 1.05, "type": "Fetch", "errorText": "net::ERR_FAILED",
            "canceled": false, "corsErrorStatus": {"corsError": "MissingAllowOriginHeader", "failedParameter": ""}}},
        {"method": "Network.loadingFailed", "params": {"requestId": "r.3", "timestamp": 1.05, "type": "Fetch", "errorText": "net::ERR_FAILED",
            "canceled": false, "corsErrorStatus": {"corsError": "HeaderDisallowedByPreflightResponse", "failedParameter": "x-custom"}}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "r.4", "frameId": "MAIN", "type": "Fetch",
            "timestamp": 1.03, "wallTime": 1000.03, "request": {"url": "https://[2001:db8::2]/x", "method": "GET", "headers": {}}}},
        {"method": "Network.loadingFailed", "params": {"requestId": "r.4", "timestamp": 1.5, "type": "Fetch", "errorText": "net::ERR_ADDRESS_UNREACHABLE", "canceled": false}}
    ]"#;
    let out = filtered("", Some(events), &[], &[]);
    let records = out["records"].as_array().unwrap();
    let find = |name: &str| {
        records
            .iter()
            .find(|r| r["name"] == name)
            .unwrap_or_else(|| panic!("no {name}: {records:#?}"))
    };
    let denied = find("GET api.test/denied");
    assert_eq!(
        denied["error"],
        "net::ERR_FAILED · CORS: MissingAllowOriginHeader: the response has no Access-Control-Allow-Origin header"
    );
    // The response that arrived and was refused: its status and headers.
    assert_eq!(denied["status"], 403);
    assert!(
        denied["details"]["response"]
            .as_str()
            .unwrap()
            .starts_with("HTTP/1.1 403 Forbidden\ncontent-type: text/html"),
        "{denied:#}"
    );
    assert_eq!(
        find("GET api.test/items")["error"],
        "net::ERR_FAILED · CORS: HeaderDisallowedByPreflightResponse (x-custom): the preflight does not allow this request header (Access-Control-Allow-Headers) · preflight OPTIONS 204"
    );
    assert_eq!(find("OPTIONS api.test/items")["remoteIp"], "2001:db8::1");
    assert_eq!(
        find("GET [2001:db8::2]/x")["error"],
        "net::ERR_ADDRESS_UNREACHABLE · no connection to [2001:db8::2]:443 (IPv6)"
    );
    assert_eq!(out["held"], serde_json::json!([0, 0, 0, 0]));
}

#[test]
fn links_name_each_hop_its_redirect_and_what_sent_it() {
    // A CORS preflight sent before the request it is for, and one sent for a redirect's next
    // hop after that hop started.
    let started = r#"
        {"method": "Network.requestWillBeSent", "params": {"requestId": "D", "frameId": "MAIN", "type": "Document", "initiator": {"type": "other"},
            "timestamp": 1, "wallTime": 1000, "request": {"url": "https://shop.test/", "method": "GET", "headers": {}}}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "c.1", "frameId": "MAIN", "type": "Stylesheet",
            "initiator": {"type": "parser", "url": "https://shop.test/", "lineNumber": 3},
            "timestamp": 1.1, "wallTime": 1000.1, "request": {"url": "https://shop.test/style.css", "method": "GET", "headers": {}}}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "c.2", "frameId": "MAIN", "type": "Font",
            "initiator": {"type": "parser", "url": "https://shop.test/style.css"},
            "timestamp": 1.2, "wallTime": 1000.2, "request": {"url": "https://shop.test/font.woff2", "method": "GET", "headers": {}}}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "c.3", "frameId": "MAIN", "type": "Fetch",
            "initiator": {"type": "script", "stack": {"callFrames": [{"functionName": "", "url": "", "lineNumber": 0}],
                "parent": {"description": "await", "callFrames": [{"functionName": "load", "url": "https://shop.test/app.js", "lineNumber": 9}]}}},
            "timestamp": 1.3, "wallTime": 1000.3, "request": {"url": "https://shop.test/old", "method": "GET", "headers": {}}}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "c.3", "frameId": "MAIN", "type": "Fetch",
            "initiator": {"type": "script", "stack": {"callFrames": []}},
            "redirectResponse": {"status": 302, "statusText": "Found", "headers": {"location": "/new"}, "protocol": "h2", "encodedDataLength": 40},
            "timestamp": 1.4, "wallTime": 1000.4, "request": {"url": "https://shop.test/new", "method": "GET", "headers": {}}}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "c.3", "frameId": "MAIN", "type": "Fetch",
            "initiator": {"type": "script", "url": "https://shop.test/app.js"},
            "redirectResponse": {"status": 307, "statusText": "Temporary Redirect", "headers": {"location": "https://api.test/items"}, "protocol": "h2", "encodedDataLength": 40},
            "timestamp": 1.5, "wallTime": 1000.5, "request": {"url": "https://api.test/items", "method": "GET", "headers": {}}}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "P2", "type": "Preflight", "initiator": {"type": "preflight", "requestId": "c.3", "url": "https://api.test/items"},
            "timestamp": 1.51, "wallTime": 1000.51, "request": {"url": "https://api.test/items", "method": "OPTIONS", "headers": {}}}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "P1", "type": "Preflight", "initiator": {"type": "preflight", "requestId": "c.4"},
            "timestamp": 1.6, "wallTime": 1000.6, "request": {"url": "https://api.test/cart", "method": "OPTIONS", "headers": {}}}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "c.4", "frameId": "MAIN", "type": "Fetch", "initiator": {"type": "script"},
            "timestamp": 1.61, "wallTime": 1000.61, "request": {"url": "https://api.test/cart", "method": "PUT", "headers": {}}}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "c.5", "frameId": "MAIN", "type": "Script",
            "initiator": {"type": "preload", "url": "https://shop.test/"},
            "timestamp": 1.7, "wallTime": 1000.7, "request": {"url": "https://shop.test/late.js", "method": "GET", "headers": {}}}}"#;
    // Every request answered and finished.
    let finished: Vec<String> = ["D", "c.1", "c.2", "c.3", "P2", "P1", "c.4", "c.5"]
        .iter()
        .map(|id| {
            format!(
                r#"{{"method": "Network.responseReceived", "params": {{"requestId": "{id}", "response": {{"status": 200, "headers": {{}}, "protocol": "h2"}}}}}},
                {{"method": "Network.loadingFinished", "params": {{"requestId": "{id}", "timestamp": 2, "encodedDataLength": 100}}}}"#
            )
        })
        .collect();
    let driver = format!(
        r#"(() => {{
            const page = __btCapture.page("MAIN", undefined, "p7:"), done = [];
            for (const e of [{started}, {}]) __btCapture.feed(page, e.method, e.params, done);
            return JSON.stringify(done.map(r => ({{name: r.sample.name, ...__btCapture.links(page, r)}})));
        }})()"#,
        finished.join(",")
    );
    let source = format!("{}\n{driver}", bt_engine::testing::BROWSER_CAPTURE);
    let records: Vec<Value> =
        serde_json::from_str(&bt_engine::evaluate_project(&source).unwrap()).unwrap();
    let find = |name: &str| {
        records
            .iter()
            .find(|r| r["name"] == name)
            .unwrap_or_else(|| panic!("no {name}: {records:#?}"))
            .clone()
    };
    use serde_json::json;
    // The flow's navigation: nothing on the page sent it.
    assert_eq!(find("GET /"), json!({"name": "GET /", "requestId": "p7:D"}));
    assert_eq!(
        find("GET /style.css")["initiator"],
        json!({"type": "parser", "url": "https://shop.test/"})
    );
    assert_eq!(
        find("GET /font.woff2")["initiator"],
        json!({"type": "parser", "url": "https://shop.test/style.css"})
    );
    // Three hops of one request: the script in the stack's async parent, then a hop with no
    // url in its stack, then the initiator's own url.
    let old = find("GET /old");
    assert_eq!(old["requestId"], "p7:c.3");
    assert!(old.get("redirectedFrom").is_none());
    assert_eq!(
        old["initiator"],
        json!({"type": "script", "url": "https://shop.test/app.js"})
    );
    let new = find("GET /new");
    assert_eq!(new["requestId"], "p7:c.3:1");
    assert_eq!(new["redirectedFrom"], "p7:c.3");
    assert_eq!(new["initiator"], json!({"type": "script"}));
    let items = find("GET api.test/items");
    assert_eq!(items["requestId"], "p7:c.3:2");
    assert_eq!(items["redirectedFrom"], "p7:c.3:1");
    assert_eq!(
        items["initiator"],
        json!({"type": "script", "url": "https://shop.test/app.js"})
    );
    // A preflight names the hop it is for.
    assert_eq!(
        find("OPTIONS api.test/items")["initiator"],
        json!({"type": "preflight", "requestId": "p7:c.3:2"})
    );
    assert_eq!(
        find("OPTIONS api.test/cart")["initiator"],
        json!({"type": "preflight", "requestId": "p7:c.4"})
    );
    assert_eq!(
        find("PUT api.test/cart")["initiator"],
        json!({"type": "script"})
    );
    assert_eq!(
        find("GET /late.js")["initiator"],
        json!({"type": "preload", "url": "https://shop.test/"})
    );
    let mut ids: Vec<&str> = records
        .iter()
        .map(|r| r["requestId"].as_str().unwrap())
        .collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), records.len(), "{records:#?}");
}

#[test]
fn a_websocket_handshake_is_a_record_and_cookies_are_those_chromium_sent() {
    // A socket answered 101; one that closed unanswered, before its request was even sent; one
    // on another host answered 403; one an ignore pattern matches. Then a fetch whose raw
    // headers name three cookies, one of which Chromium did not send.
    let events = r#"[
        {"method": "Network.requestWillBeSent", "params": {"requestId": "D", "frameId": "MAIN", "type": "Document",
            "timestamp": 1, "wallTime": 1000, "request": {"url": "https://shop.test/", "method": "GET", "headers": {}}}},
        {"method": "Network.webSocketCreated", "params": {"requestId": "w.1", "url": "wss://shop.test/live?room=1",
            "initiator": {"type": "script", "url": "https://shop.test/app.js"}}},
        {"method": "Network.webSocketWillSendHandshakeRequest", "params": {"requestId": "w.1", "timestamp": 2, "wallTime": 1001,
            "request": {"headers": {"Upgrade": "websocket"}}}},
        {"method": "Network.webSocketHandshakeResponseReceived", "params": {"requestId": "w.1", "timestamp": 2.25,
            "response": {"status": 101, "statusText": "Switching Protocols", "headers": {"Upgrade": "websocket"},
                "headersText": "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\r\n"}}},
        {"method": "Network.webSocketCreated", "params": {"requestId": "w.2", "url": "wss://shop.test/gone"}},
        {"method": "Network.webSocketClosed", "params": {"requestId": "w.2", "timestamp": 3}},
        {"method": "Network.webSocketCreated", "params": {"requestId": "w.3", "url": "ws://feed.test/x"}},
        {"method": "Network.webSocketWillSendHandshakeRequest", "params": {"requestId": "w.3", "timestamp": 4, "wallTime": 1003,
            "request": {"headers": {}}}},
        {"method": "Network.webSocketHandshakeResponseReceived", "params": {"requestId": "w.3", "timestamp": 4.1,
            "response": {"status": 403, "statusText": "Forbidden", "headers": {}}}},
        {"method": "Network.webSocketFrameError", "params": {"requestId": "w.3", "timestamp": 4.2, "errorMessage": "Unexpected response code: 403"}},
        {"method": "Network.webSocketCreated", "params": {"requestId": "w.4", "url": "wss://shop.test/metrics"}},
        {"method": "Network.webSocketWillSendHandshakeRequest", "params": {"requestId": "w.4", "timestamp": 5, "wallTime": 1004, "request": {"headers": {}}}},
        {"method": "Network.webSocketHandshakeResponseReceived", "params": {"requestId": "w.4", "timestamp": 5.1, "response": {"status": 101, "headers": {}}}},
        {"method": "Network.requestWillBeSentExtraInfo", "params": {"requestId": "f", "headers": {"Cookie": "a=1; b=2"}, "associatedCookies": [
            {"blockedReasons": [], "cookie": {"name": "a", "value": "1", "domain": ".shop.test", "path": "/", "httpOnly": true, "secure": true, "session": false, "sameSite": "Strict"}},
            {"blockedReasons": [], "cookie": {"name": "b", "value": "2", "domain": "shop.test", "path": "/cart", "httpOnly": false, "secure": false, "session": true}},
            {"blockedReasons": ["SecureOnly"], "cookie": {"name": "c", "value": "3", "domain": "shop.test", "path": "/", "httpOnly": false, "secure": true, "session": true}}]}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "f", "frameId": "MAIN", "type": "Fetch",
            "timestamp": 6, "wallTime": 1005, "request": {"url": "https://shop.test/cart", "method": "GET", "headers": {}}}},
        {"method": "Network.responseReceived", "params": {"requestId": "f", "response": {"status": 200, "headers": {}, "protocol": "h2"}}},
        {"method": "Network.loadingFinished", "params": {"requestId": "f", "timestamp": 6.1, "encodedDataLength": 10}},
        {"method": "Network.requestWillBeSentExtraInfo", "params": {"requestId": "g", "headers": {}, "associatedCookies": []}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "g", "frameId": "MAIN", "type": "Fetch",
            "timestamp": 7, "wallTime": 1006, "request": {"url": "https://shop.test/none", "method": "GET", "headers": {}}}},
        {"method": "Network.responseReceived", "params": {"requestId": "g", "response": {"status": 200, "headers": {}, "protocol": "h2"}}},
        {"method": "Network.loadingFinished", "params": {"requestId": "g", "timestamp": 7.1, "encodedDataLength": 10}}
    ]"#;
    let driver = format!(
        r#"(() => {{
            const page = __btCapture.page("MAIN", {{block: [], ignore: [{{pattern: "**/metrics", regex: /\/metrics$/}}]}}, ""), done = [];
            for (const e of {events}) __btCapture.feed(page, e.method, e.params, done);
            return JSON.stringify({{open: page.requests.size, early: page.early.size,
                records: done.filter(r => r.sample).map(r => ({{...r.sample, details: __btCapture.details(r), ...__btCapture.links(page, r)}}))}});
        }})()"#
    );
    let source = format!("{}\n{driver}", bt_engine::testing::BROWSER_CAPTURE);
    let out: Value = serde_json::from_str(&bt_engine::evaluate_project(&source).unwrap()).unwrap();
    let records = out["records"].as_array().unwrap();
    assert_eq!(
        names(records),
        [
            "GET /live",
            "GET /gone",
            "GET feed.test/x",
            "GET /cart",
            "GET /none"
        ]
    );
    let live = &records[0];
    assert_eq!(live["resourceType"], "websocket");
    assert_eq!(live["url"], "wss://shop.test/live?room=1");
    assert_eq!(live["status"], 101);
    assert!(live["error"].is_null());
    assert_eq!(ms(live, "elapsedMs"), 250.0);
    assert_eq!(ms(live, "startEpochMs"), 1_001_000.0);
    assert_eq!(live["requestId"], "w.1");
    assert_eq!(
        live["initiator"],
        serde_json::json!({"type": "script", "url": "https://shop.test/app.js"})
    );
    assert_eq!(
        live["details"]["request"],
        "GET wss://shop.test/live?room=1\nUpgrade: websocket\n"
    );
    assert_eq!(
        live["details"]["response"],
        "HTTP/1.1 101 Switching Protocols\nUpgrade: websocket\n"
    );
    assert_phases(live);
    let gone = &records[1];
    assert_eq!(gone["status"], 0);
    assert_eq!(
        gone["error"],
        "the WebSocket closed before its handshake was answered"
    );
    // On the wall clock of the page's other events.
    assert_eq!(ms(gone, "startEpochMs"), 1_002_000.0);
    assert_eq!(records[2]["status"], 403);
    assert_eq!(records[2]["error"], "status 403");
    assert_eq!(
        records[3]["cookies"],
        serde_json::json!([
            {"name": "a", "domain": ".shop.test", "path": "/", "httpOnly": true, "secure": true, "sameSite": "Strict", "session": false},
            {"name": "b", "domain": "shop.test", "path": "/cart", "httpOnly": false, "secure": false, "session": true},
        ])
    );
    // Withheld ones by name and reason, no value.
    assert_eq!(
        records[3]["cookiesBlocked"],
        serde_json::json!([{"name": "c", "domain": "shop.test", "path": "/", "reasons": ["SecureOnly"]}])
    );
    // Chromium said it sent none: an empty list. Without its report: nothing.
    assert_eq!(records[4]["cookies"], serde_json::json!([]));
    assert_eq!(records[4]["cookiesBlocked"], serde_json::json!([]));
    assert!(live.get("cookies").is_none() && live.get("cookiesBlocked").is_none());
    // Only the document, which never finished, is still open.
    assert_eq!(
        (out["open"].as_u64(), out["early"].as_u64()),
        (Some(1), Some(0))
    );
}

/// `browser/cdp-event-stream.json`: what Chromium 145 sent for a page that opens an EventSource
/// and a fetch that reads an event stream (two events, then a piece with two more, then
/// nothing), the page closed mid-stream (`close`: Chromium sends no end of either request), and
/// the page navigated away mid-stream (`leave`: both end in a cancelled `loadingFailed`), with
/// the fetch's body streamed to DevTools (`Network.streamResourceContent`, whose reply is
/// `streamResourceContent`).
const EVENT_STREAMS: &str = include_str!("browser/cdp-event-stream.json");

#[test]
fn an_event_stream_is_a_record_at_its_response_and_its_end_is_none() {
    let driver = format!(
        r#"(() => {{
            const fixtures = {EVENT_STREAMS};
            const out = {{}};
            for (const [name, f] of Object.entries(fixtures)) {{
                const page = __btCapture.page(f.mainFrame), done = [];
                // When each record was pushed, and whether it was a running stream then.
                const followed = {{}};
                for (const e of f.events) {{
                    const before = done.length;
                    __btCapture.feed(page, e.method, e.params, done);
                    for (const r of done.slice(before)) {{
                        followed[r.id] = {{pushedAt: e.method, stream: __btCapture.stream(page, r.id) === r}};
                        if (r.stream) {{
                            __btCapture.releaseStream(page, r);
                            if (__btCapture.stream(page, r.id) === r) throw new Error("handshake retained");
                        }}
                    }}
                }}
                out[name] = {{
                    open: page.requests.size, streams: page.streams.size, waiting: page.waiting.size,
                    followed,
                    records: done.map(r => ({{...r.sample, id: r.id, stream: r.stream, details: __btCapture.details(r)}})),
                }};
            }}
            // A stream whose raw response headers have not come when its request ends: pushed then.
            const page = __btCapture.page("MAIN"), done = [];
            const feed = (method, params) => __btCapture.feed(page, method, params, done);
            feed("Network.requestWillBeSent", {{requestId: "s", frameId: "MAIN", type: "Fetch", timestamp: 1, wallTime: 1000,
                request: {{url: "https://shop.test/feed", method: "POST", headers: {{}}}}}});
            feed("Network.responseReceived", {{requestId: "s", timestamp: 1.5, hasExtraInfo: true, type: "Fetch",
                response: {{status: 200, mimeType: "text/event-stream", headers: {{"Content-Type": "text/event-stream"}}, encodedDataLength: 80}}}});
            const pushedBefore = done.length;
            feed("Network.loadingFailed", {{requestId: "s", timestamp: 9, errorText: "net::ERR_ABORTED", canceled: true}});
            out.waited = {{pushedBefore, records: done.map(r => r.sample), streams: page.streams.size, waiting: page.waiting.size}};

            // The fetch's body as an EventSource reads it, in the pieces DevTools gave, and again
            // one character at a time.
            const B64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            const bytes = b64 => {{
                let bits = 0, n = 0, s = "";
                for (const c of b64.replace(/=+$/, "")) {{
                    bits = ((bits << 6) | B64.indexOf(c)) & 0xffffff; n += 6;
                    if (n >= 8) {{ n -= 8; s += String.fromCharCode((bits >> n) & 255); }}
                }}
                return s;
            }};
            const leave = fixtures.leave, fetchId = leave.streamResourceContent[0].requestId;
            const pieces = [bytes(leave.streamResourceContent[0].bufferedData)];
            for (const e of leave.events) if (e.method === "Network.dataReceived" && e.params.requestId === fetchId && e.params.data) pieces.push(bytes(e.params.data));
            const utf8 = s => decodeURIComponent(escape(s));
            const read = parts => {{ const s = __btCapture.eventStream(); return parts.flatMap(p => __btCapture.streamEvents(s, p)); }};
            out.parsed = read(pieces.map(utf8));
            out.byCharacter = read([...utf8(pieces.join(""))]);
            out.received = leave.events.filter(e => e.method === "Network.eventSourceMessageReceived")
                .map(e => ({{eventName: e.params.eventName, eventId: e.params.eventId, data: e.params.data}}));
            // Line ends of all three kinds, cut between a CR and its LF; a comment, a field
            // without a colon, an id with NUL, a retry; an event without data is none, and so
            // is one the stream never ended.
            out.edges = read(["\uFEFFdata: a\r", "\n\r\nid: 7\rdata\r\r", "event: only\n\n: note\nretry: 5\nid: x\0y\nevent: e\ndata:b\ndata:  c\n\n", "data: tail"]);
            // An event keeps at most `limit` characters of its data while its lines arrive.
            const capped = __btCapture.eventStream(10);
            out.capped = __btCapture.streamEvents(capped, "data: 12345\ndata: 67890\ndata: abc\n\ndata: next\n\n");
            for (let i = 0; i < 10000; i++) __btCapture.streamEvents(capped, "data: a long line of one endless event\n");
            out.held = capped.data.length;
            out.cappedEnd = __btCapture.streamEvents(capped, "\n");
            return JSON.stringify(out);
        }})()"#
    );
    let source = format!("{}\n{driver}", bt_engine::testing::BROWSER_CAPTURE);
    let out: Value = serde_json::from_str(&bt_engine::evaluate_project(&source).unwrap()).unwrap();
    assert_eq!(
        out["capped"],
        serde_json::json!([
            {"eventName": "message", "eventId": "", "data": "12345\n6789", "truncated": true},
            {"eventName": "message", "eventId": "", "data": "next"},
        ])
    );
    // 10 000 lines of an event that never ends hold no more than the limit.
    assert_eq!(out["held"], 10);
    assert_eq!(
        out["cappedEnd"],
        serde_json::json!([{"eventName": "message", "eventId": "", "data": "a long lin", "truncated": true}])
    );
    for sequence in ["close", "leave"] {
        let all = &out[sequence];
        let records = all["records"].as_array().unwrap();
        // One record each: the page, the fetch and the EventSource, none twice.
        assert_eq!(
            names(records),
            ["GET /", "GET /events", "GET /events"],
            "{sequence}"
        );
        let mut types = Vec::new();
        for record in &records[1..] {
            let id = record["id"].as_str().unwrap();
            types.push(record["resourceType"].as_str().unwrap());
            assert_eq!(record["stream"], true, "{sequence}: {record:#}");
            assert_eq!(record["status"], 200);
            // Not a failure, though it never finished or was cancelled.
            assert!(record["error"].is_null(), "{sequence}: {record:#}");
            // It ends at its response: the stream stayed open for 1.5 s after.
            assert!(ms(record, "elapsedMs") < 100.0, "{sequence}: {record:#}");
            assert_phases(record);
            assert_eq!(record["encodedBytes"], 0);
            assert_eq!(record["decodedBytes"], 0);
            assert!(
                record["details"]["response"]
                    .as_str()
                    .unwrap()
                    .contains("text/event-stream"),
                "{record:#}"
            );
            assert_eq!(
                all["followed"][id],
                serde_json::json!({"pushedAt": "Network.responseReceived", "stream": true}),
                "{sequence}"
            );
        }
        types.sort();
        assert_eq!(types, ["eventsource", "fetch"], "{sequence}");
        assert_eq!(
            (all["open"].as_u64(), all["waiting"].as_u64()),
            (Some(0), Some(0))
        );
    }
    // A closed page sends no end: both streams still ran when it closed.
    assert_eq!(out["close"]["streams"], 2);
    // A page that navigated away ended both: nothing is left of them.
    assert_eq!(out["leave"]["streams"], 0);

    let waited = &out["waited"];
    assert_eq!(waited["pushedBefore"], 0);
    let records = waited["records"].as_array().unwrap();
    assert_eq!(names(records), ["POST shop.test/feed"]);
    assert_eq!(records[0]["status"], 200);
    assert!(records[0]["error"].is_null());
    assert_eq!(ms(&records[0], "elapsedMs"), 500.0);
    assert_eq!(
        (waited["streams"].as_u64(), waited["waiting"].as_u64()),
        (Some(0), Some(0))
    );

    // A fetch's stream reads as the EventSource's events of the same body.
    let received = out["received"].as_array().unwrap();
    assert_eq!(received.len(), 3);
    assert_eq!(received[1]["data"], "11 €\nsecond line");
    assert_eq!(out["parsed"], out["received"]);
    assert_eq!(out["byCharacter"], out["received"]);
    assert_eq!(
        out["edges"],
        serde_json::json!([
            {"eventName": "message", "eventId": "", "data": "a"},
            {"eventName": "message", "eventId": "7", "data": ""},
            {"eventName": "e", "eventId": "7", "data": "b\n c"},
        ])
    );
}

/// With the page's requests open to interception (a `block` pattern turns `Fetch.enable` on),
/// Chromium 145 counts an HTTP/2 response's body into the bytes it had at the response (as
/// measured: 3330 of 3339 for a 3306-byte body), so the rest is no measure of the body. Its
/// size on the wire is then its Content-Length, or the decoded size of one that was not
/// compressed; else it is unknown. HTTP/1.1, and any request without interception, are counted
/// from Chromium's numbers as before.
#[test]
fn the_body_size_on_the_wire_is_never_a_guess_under_interception() {
    let response = |id: &str,
                    protocol: &str,
                    at: u64,
                    headers: &str,
                    body: u64,
                    decoded: u64,
                    total: u64| {
        format!(
            r#"{{"method": "Network.requestWillBeSent", "params": {{"requestId": "{id}", "frameId": "MAIN", "type": "Fetch",
                "timestamp": 1.0, "wallTime": 1000.0, "request": {{"url": "https://api.test/{id}", "method": "GET", "headers": {{}}}}}}}},
            {{"method": "Network.responseReceived", "params": {{"requestId": "{id}", "type": "Fetch",
                "response": {{"status": 200, "statusText": "", "headers": {headers}, "protocol": "{protocol}", "encodedDataLength": {at}}}}}}},
            {{"method": "Network.dataReceived", "params": {{"requestId": "{id}", "dataLength": {decoded}, "encodedDataLength": {body}}}}},
            {{"method": "Network.loadingFinished", "params": {{"requestId": "{id}", "timestamp": 1.1, "encodedDataLength": {total}}}}}"#
        )
    };
    let br = r#"{"content-type": "application/json", "content-encoding": "br"}"#;
    let br_sized = r#"{"content-type": "application/json", "content-encoding": "br", "content-length": "3306"}"#;
    let plain = r#"{"content-type": "application/json"}"#;
    let events = format!(
        "[{}]",
        [
            // HTTP/2 as Chromium reports it under interception: the body inside `at`.
            response("sized", "h2", 3330, br_sized, 0, 74591, 3339),
            response("unsized", "h2", 3330, br, 0, 74591, 3339),
            response("plain", "h2", 1615, plain, 0, 1600, 1624),
            // HTTP/1.1: the headers at the response, the body after.
            response("one", "http/1.1", 623, br, 3318, 74591, 3941),
        ]
        .join(",")
    );
    let size = |out: &Value, name: &str| -> Value {
        out["records"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["name"] == format!("GET api.test/{name}"))
            .unwrap_or_else(|| panic!("no {name}: {out:#}"))["encodedBytes"]
            .clone()
    };
    let intercepted = filtered("", Some(&events), &["**/ads/**"], &[]);
    assert_eq!(size(&intercepted, "sized"), 3306);
    assert!(size(&intercepted, "unsized").is_null(), "{intercepted:#}");
    assert_eq!(size(&intercepted, "plain"), 1600);
    assert_eq!(size(&intercepted, "one"), 3941 - 623);
    // The decoded size and what was received stay as Chromium gives them.
    let unsized_record = intercepted["records"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "GET api.test/unsized")
        .unwrap();
    assert_eq!(unsized_record["decodedBytes"], 74591);
    assert_eq!(unsized_record["received"], 3339);
    // Without interception Chromium's split holds (here the same numbers, as an HTTP/2
    // response without interception never has them): bytes after the response.
    let open = filtered("", Some(&events), &[], &[]);
    assert_eq!(size(&open, "unsized"), 9);
    assert_eq!(size(&open, "one"), 3941 - 623);
}

/// A fetch the page aborts after its response arrived, as Chromium 145 reports it over HTTP/2:
/// 24 bytes counted at the response (its headers), 3009 with the body chunk that came, then
/// `loadingFailed` with `net::ERR_ABORTED`. It is recorded with all it received, marked
/// `aborted` and not failed. A connection that breaks off after the response is a failure, and
/// counts what came too.
#[test]
fn a_request_aborted_after_its_response_is_marked_and_counts_its_body() {
    let events = r#"[
        {"method": "Network.requestWillBeSent", "params": {"requestId": "a", "frameId": "MAIN", "type": "Fetch",
            "timestamp": 1.0, "wallTime": 1000.0, "request": {"url": "https://api.test/slow", "method": "POST", "headers": {}}}},
        {"method": "Network.responseReceived", "params": {"requestId": "a", "type": "Fetch",
            "response": {"status": 200, "statusText": "", "headers": {"content-type": "application/json"}, "protocol": "h2", "encodedDataLength": 24}}},
        {"method": "Network.dataReceived", "params": {"requestId": "a", "dataLength": 3000, "encodedDataLength": 3009}},
        {"method": "Network.loadingFailed", "params": {"requestId": "a", "timestamp": 1.1, "type": "Fetch", "errorText": "net::ERR_ABORTED", "canceled": true}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "b", "frameId": "MAIN", "type": "Fetch",
            "timestamp": 1.0, "wallTime": 1000.0, "request": {"url": "https://api.test/reset", "method": "GET", "headers": {}}}},
        {"method": "Network.responseReceived", "params": {"requestId": "b", "type": "Fetch",
            "response": {"status": 200, "statusText": "", "headers": {"content-type": "application/json"}, "protocol": "h2", "encodedDataLength": 24}}},
        {"method": "Network.dataReceived", "params": {"requestId": "b", "dataLength": 1000, "encodedDataLength": 1009}},
        {"method": "Network.loadingFailed", "params": {"requestId": "b", "timestamp": 1.1, "type": "Fetch", "errorText": "net::ERR_CONNECTION_RESET", "canceled": false}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "c", "frameId": "MAIN", "type": "Fetch",
            "timestamp": 1.0, "wallTime": 1000.0, "request": {"url": "https://api.test/done", "method": "GET", "headers": {}}}},
        {"method": "Network.responseReceived", "params": {"requestId": "c", "type": "Fetch",
            "response": {"status": 200, "statusText": "", "headers": {"content-type": "application/json"}, "protocol": "h2", "encodedDataLength": 24}}},
        {"method": "Network.dataReceived", "params": {"requestId": "c", "dataLength": 1000, "encodedDataLength": 1009}},
        {"method": "Network.loadingFinished", "params": {"requestId": "c", "timestamp": 1.1, "encodedDataLength": 1033}}
    ]"#;
    // Windows Chromium delivered the identity body before it reported its wire size.
    let unflushed = events
        .replace(r#""protocol": "h2""#, r#""protocol": "http/1.1""#)
        .replace(r#""encodedDataLength": 3009"#, r#""encodedDataLength": 0"#);
    let partial = filtered("", Some(&unflushed), &[], &[]);
    assert_eq!(partial["records"][0]["received"], 3024);
    let compressed = unflushed.replace(
        r#""content-type": "application/json""#,
        r#""content-encoding": "gzip""#,
    );
    let partial = filtered("", Some(&compressed), &[], &[]);
    assert_eq!(partial["records"][0]["received"], 24);
    let out = filtered("", Some(events), &[], &[]);
    let records = out["records"].as_array().unwrap();
    let find = |name: &str| {
        records
            .iter()
            .find(|r| r["name"] == name)
            .unwrap_or_else(|| panic!("no {name}: {out:#}"))
    };
    let aborted = find("POST api.test/slow");
    assert_eq!(aborted["aborted"], true, "{aborted:#}");
    assert!(
        aborted["error"].is_null(),
        "an abort is no failure: {aborted:#}"
    );
    assert_eq!(aborted["status"], 200);
    assert_eq!(aborted["received"], 24 + 3009);
    assert_eq!(aborted["encodedBytes"], 3009);
    assert_eq!(aborted["decodedBytes"], 3000);
    let reset = find("GET api.test/reset");
    assert!(reset["aborted"].is_null(), "{reset:#}");
    assert!(
        reset["error"]
            .as_str()
            .unwrap()
            .contains("ERR_CONNECTION_RESET"),
        "{reset:#}"
    );
    assert_eq!(reset["received"], 24 + 1009);
    let done = find("GET api.test/done");
    assert!(
        done["aborted"].is_null() && done["error"].is_null(),
        "{done:#}"
    );
    assert_eq!(done["received"], 1033);
    assert_eq!(out["held"], serde_json::json!([0, 0, 0, 0]));
}

/// A response whose body the page never read, as Chromium 159 reports it: no `loadingFinished`
/// and, when the page navigates away, no `loadingFailed` either. The next main document's
/// response ends it as cut off by the page, as Chromium 145's `net::ERR_ABORTED` did. A
/// request still without its response is left to Chromium, and a main response that replaces
/// no document (204) ends nothing.
#[test]
fn a_response_left_behind_by_the_next_document_ends_with_it() {
    let events = r#"[
        {"method": "Network.requestWillBeSent", "params": {"requestId": "D1", "loaderId": "L1", "frameId": "MAIN", "type": "Document",
            "timestamp": 1.0, "wallTime": 1000.0, "request": {"url": "https://shop.test/", "method": "GET", "headers": {}}}},
        {"method": "Network.responseReceived", "params": {"requestId": "D1", "loaderId": "L1", "frameId": "MAIN", "type": "Document", "timestamp": 1.05,
            "response": {"status": 200, "statusText": "", "headers": {"content-type": "text/html"}, "protocol": "http/1.1", "encodedDataLength": 100}}},
        {"method": "Network.loadingFinished", "params": {"requestId": "D1", "timestamp": 1.1, "encodedDataLength": 300}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "f", "loaderId": "L1", "frameId": "MAIN", "type": "Fetch",
            "timestamp": 1.2, "wallTime": 1000.2, "request": {"url": "https://shop.test/schema", "method": "GET", "headers": {}}}},
        {"method": "Network.responseReceived", "params": {"requestId": "f", "loaderId": "L1", "frameId": "MAIN", "type": "Fetch", "timestamp": 1.25,
            "response": {"status": 200, "statusText": "", "headers": {"content-type": "application/json"}, "protocol": "http/1.1", "encodedDataLength": 120}}},
        {"method": "Network.dataReceived", "params": {"requestId": "f", "dataLength": 12, "encodedDataLength": 12}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "w", "loaderId": "L1", "frameId": "MAIN", "type": "Fetch",
            "timestamp": 1.3, "wallTime": 1000.3, "request": {"url": "https://shop.test/wait", "method": "GET", "headers": {}}}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "N", "loaderId": "L2", "frameId": "MAIN", "type": "Document",
            "timestamp": 2.0, "wallTime": 1001.0, "request": {"url": "https://shop.test/empty", "method": "GET", "headers": {}}}},
        {"method": "Network.responseReceived", "params": {"requestId": "N", "loaderId": "L2", "frameId": "MAIN", "type": "Document", "timestamp": 2.05,
            "response": {"status": 204, "statusText": "", "headers": {}, "protocol": "http/1.1", "encodedDataLength": 80}}},
        {"method": "Network.loadingFinished", "params": {"requestId": "N", "timestamp": 2.06, "encodedDataLength": 80}},
        {"method": "Network.requestWillBeSent", "params": {"requestId": "D2", "loaderId": "L3", "frameId": "MAIN", "type": "Document",
            "timestamp": 3.0, "wallTime": 1002.0, "request": {"url": "https://shop.test/next", "method": "GET", "headers": {}}}},
        {"method": "Network.responseReceived", "params": {"requestId": "D2", "loaderId": "L3", "frameId": "MAIN", "type": "Document", "timestamp": 3.05,
            "response": {"status": 200, "statusText": "", "headers": {"content-type": "text/html"}, "protocol": "http/1.1", "encodedDataLength": 100}}}
    ]"#;
    let out = filtered("", Some(events), &[], &[]);
    let records = out["records"].as_array().unwrap();
    let names: Vec<&str> = records
        .iter()
        .map(|r| r["name"].as_str().unwrap())
        .collect();
    // The 204 ended nothing: the fetch ended with the document after it.
    assert_eq!(names, ["GET /", "GET /empty", "GET /schema"], "{out:#}");
    let left = &records[2];
    assert_eq!(left["aborted"], true, "{left:#}");
    assert!(left["error"].is_null(), "{left:#}");
    assert_eq!(left["status"], 200);
    assert_eq!(left["received"], 120 + 12);
    // The new document and the request without a response are still open.
    assert_eq!(out["held"], serde_json::json!([2, 0, 0, 0]));
}

#[test]
fn navigation_timeout_preserves_partial_headers_and_finishes_only_once() {
    let source = [bt_engine::testing::BROWSER_CAPTURE, r#"
    (() => {
        const cap = __btCapture, p = cap.page("MAIN"), done = [];
        const send = (method, params) => cap.feed(p, "Network." + method,
            {requestId: "nav", timestamp: 10, ...params}, done);
        const start = () => send("requestWillBeSent", {frameId: "MAIN", type: "Document", wallTime: 100,
            request: {method: "GET", url: "https://shop.test/slow", headers: {Accept: "text/html"}}});
        const partial = start();
        send("responseReceived", {response: {status: 200, headers: {"X-Test": "partial"},
            protocol: "http/1.1", encodedDataLength: 50}});
        send("dataReceived", {dataLength: 8, encodedDataLength: 8});
        cap.timeout(p, partial, 130000, "Navigation timeout", done);
        send("loadingFinished", {timestamp: 41, encodedDataLength: 99});
        cap.timeout(p, partial, 131000, "Navigation timeout", done);
        const cancelled = start();
        send("loadingFailed", {timestamp: 12, canceled: true, errorText: "net::ERR_ABORTED"});
        const before = done.length;
        cap.timeout(p, cancelled, 103000, "Navigation timeout", done);
        return JSON.stringify([before, ...done.map(r => ({...r.sample, ...cap.details(r)}))]);
    })()"#].join("\n");
    let rows: Value = serde_json::from_str(&bt_engine::evaluate_project(&source).unwrap()).unwrap();
    assert_eq!(rows[0], 1);
    assert_eq!(rows.as_array().unwrap().len(), 3);
    assert_eq!(rows[1]["status"], 200);
    assert_eq!(rows[1]["error"], "Navigation timeout");
    assert_eq!(rows[1]["elapsedMs"], 30000);
    assert_eq!(rows[1]["received"], 58);
    assert!(
        rows[1]["response"]
            .as_str()
            .unwrap()
            .contains("X-Test: partial")
    );
    assert_eq!(rows[2]["elapsedMs"], 2000);
    assert_eq!(rows[2]["response"], "");
    assert!(
        rows[2]["request"]
            .as_str()
            .unwrap()
            .contains("Accept: text/html")
    );
}

/// Chromium goes on with a navigation after Playwright timed out: a late redirect takes its
/// own raw headers, and the hop after it keeps its status, headers and place in the chain.
#[test]
fn a_redirect_after_a_navigation_timeout_leaves_the_next_hop_its_own_response() {
    let source = [bt_engine::testing::BROWSER_CAPTURE, r#"
    (() => {
        const cap = __btCapture, p = cap.page("MAIN"), done = [];
        const send = (method, params) => cap.feed(p, "Network." + method,
            {requestId: "nav", timestamp: 10, ...params}, done);
        const start = (path, params) => send("requestWillBeSent", {frameId: "MAIN", type: "Document", loaderId: "L",
            wallTime: 100, request: {method: "GET", url: "https://shop.test" + path, headers: {}}, ...params});
        cap.timeout(p, start("/slow"), 101000, "Navigation timeout", done);
        send("responseReceivedExtraInfo", {statusCode: 302, headers: {location: "/b"}});
        start("/b", {timestamp: 12, wallTime: 102, redirectHasExtraInfo: true,
            redirectResponse: {status: 302, headers: {}, encodedDataLength: 10}});
        send("responseReceivedExtraInfo", {statusCode: 200, headers: {"x-page": "b"}});
        send("responseReceived", {timestamp: 13, hasExtraInfo: true, loaderId: "L",
            response: {status: 200, headers: {}, protocol: "h2", encodedDataLength: 10}});
        send("loadingFinished", {timestamp: 14, encodedDataLength: 20});
        return JSON.stringify({rows: done.map(r => ({...r.sample, ...cap.details(r), ...cap.links(p, r)})),
            held: [p.requests.size, p.extras.size, p.waiting.size]});
    })()"#].join("\n");
    let out: Value = serde_json::from_str(&bt_engine::evaluate_project(&source).unwrap()).unwrap();
    let rows = out["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{rows:#?}");
    assert_eq!(rows[0]["error"], "Navigation timeout");
    assert_eq!(rows[0]["requestId"], "nav");
    assert_eq!(rows[1]["url"], "https://shop.test/b");
    assert_eq!(rows[1]["status"], 200);
    assert!(rows[1]["response"].as_str().unwrap().contains("x-page: b"));
    assert_eq!(rows[1]["requestId"], "nav:1");
    assert_eq!(rows[1]["redirectedFrom"], "nav");
    assert_eq!(out["held"], serde_json::json!([0, 0, 0]));
}

/// A timed-out document that loads after all still ends what the page before it left open.
#[test]
fn a_document_that_answers_after_its_timeout_ends_the_requests_it_left_behind() {
    let source = [bt_engine::testing::BROWSER_CAPTURE, r#"
    (() => {
        const cap = __btCapture, p = cap.page("MAIN"), done = [];
        const send = (method, params) => cap.feed(p, "Network." + method, params, done);
        const response = {status: 200, headers: {}, protocol: "h2", encodedDataLength: 10};
        send("requestWillBeSent", {requestId: "xhr", timestamp: 9, wallTime: 99, type: "Fetch", loaderId: "A",
            request: {method: "GET", url: "https://shop.test/api", headers: {}}});
        send("responseReceived", {requestId: "xhr", timestamp: 9.5, loaderId: "A", response});
        const nav = send("requestWillBeSent", {requestId: "nav", timestamp: 10, wallTime: 100, type: "Document",
            frameId: "MAIN", loaderId: "B", request: {method: "GET", url: "https://shop.test/b", headers: {}}});
        cap.timeout(p, nav, 101000, "Navigation timeout", done);
        send("responseReceived", {requestId: "nav", timestamp: 12, loaderId: "B", response});
        send("loadingFinished", {requestId: "nav", timestamp: 13, encodedDataLength: 20});
        return JSON.stringify({rows: done.map(r => r.sample), held: p.requests.size});
    })()"#].join("\n");
    let out: Value = serde_json::from_str(&bt_engine::evaluate_project(&source).unwrap()).unwrap();
    let rows = out["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{rows:#?}");
    assert_eq!(rows[0]["url"], "https://shop.test/b");
    assert_eq!(rows[1]["url"], "https://shop.test/api");
    assert_eq!(rows[1]["aborted"], true);
    assert_eq!(out["held"], 0);
}

/// Which main document a timed-out call waited for: one that began during the call, or for a
/// call that waits, one still without a response then. Never one the page is already on
/// (unless it waits for that to load), nor one cancelled before.
#[test]
fn a_timed_out_call_answers_only_for_the_navigation_it_waited_for() {
    let source = [bt_engine::testing::BROWSER_CAPTURE, r#"
    (() => {
        const cap = __btCapture, out = {};
        // Sent at 100 s; `event` comes at 102 s.
        const at = (event, params) => {
            const p = cap.page("MAIN"), done = [];
            cap.feed(p, "Network.requestWillBeSent", {requestId: "n", timestamp: 10, wallTime: 100, type: "Document",
                frameId: "MAIN", loaderId: "L", request: {method: "GET", url: "https://shop.test/", headers: {}}}, done);
            if (event) cap.feed(p, "Network." + event, {requestId: "n", timestamp: 12, ...params}, done);
            // Calls made before it began, before the event and after it; a plain call, one
            // that waits for a navigation, one that waits for the page to load.
            return [99000, 101000, 103000].map(since =>
                [[false, false], [true, false], [true, true]].map(([waits, loads]) => cap.awaited(p, since, waits, loads) ? 1 : 0).join(""));
        };
        out.stalled = at();
        out.streaming = at("responseReceived", {loaderId: "L", response: {status: 200, headers: {}, protocol: "h2"}});
        out.cancelled = at("loadingFailed", {canceled: true, errorText: "net::ERR_ABORTED"});
        out.finished = at("loadingFailed", {errorText: "net::ERR_FAILED"});
        return JSON.stringify(out);
    })()"#].join("\n");
    let out: Value = serde_json::from_str(&bt_engine::evaluate_project(&source).unwrap()).unwrap();
    assert_eq!(
        out,
        serde_json::json!({
            "stalled": ["111", "011", "011"],
            "streaming": ["111", "011", "001"],
            "cancelled": ["111", "011", "000"],
            "finished": ["000", "000", "000"],
        })
    );
}

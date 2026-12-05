//! How a page's DevTools readings become a validation's page stats, and the page's long-frame
//! reports become long frames (`script/browser-stats.js`), fed through V8 without a browser.
//!
//! The readings are `Performance.getMetrics` replies as Chromium 159 gives them: cumulative
//! counters (seconds and counts) since `Performance.enable`, which start again near zero in a
//! new renderer process (a cross-site navigation).

use serde_json::{Value, json};

/// Runs `driver` (an expression returning a JSON string) after the stats code.
fn eval(driver: &str) -> Value {
    let source = format!(
        "{}\nJSON.stringify((() => {{ const s = __btPageStats; {driver} }})())",
        bt_engine::testing::BROWSER_STATS
    );
    serde_json::from_str(&bt_engine::evaluate_project(&source).unwrap()).unwrap()
}

/// A `Performance.getMetrics` reply with these counters and the gauges a page has.
fn reply(task: f64, script: f64, layouts: f64) -> Value {
    json!({"metrics": [
        {"name": "Timestamp", "value": 1234.5},
        {"name": "TaskDuration", "value": task},
        {"name": "ScriptDuration", "value": script},
        {"name": "LayoutDuration", "value": 0.01},
        {"name": "RecalcStyleDuration", "value": 0.002},
        {"name": "LayoutCount", "value": layouts},
        {"name": "RecalcStyleCount", "value": 3},
        {"name": "Nodes", "value": 10017},
        {"name": "Documents", "value": 2},
        {"name": "Frames", "value": 1},
        {"name": "JSEventListeners", "value": 14},
        {"name": "JSHeapUsedSize", "value": 25737720},
        {"name": "JSHeapTotalSize", "value": 28819456},
    ]})
}

#[test]
fn the_totals_go_on_across_a_new_renderer_process() {
    // Open at 1.0 s; 0.3 s more before the navigation; the new process's first reading at its
    // commit; 0.098 s more in it by the end.
    let readings = json!([
        reply(1.0, 0.5, 10.0),
        reply(1.3, 0.7, 11.0),
        reply(0.002, 0.001, 0.0),
        reply(0.1, 0.05, 2.0)
    ]);
    let out = eval(&format!(
        r#"const p = s.page(), r = {readings};
        const start = s.feed(p, r[0]);
        s.feed(p, r[1]); s.feed(p, r[2]);
        const end = s.feed(p, r[3]);
        const d = s.delta(start.total, end.total);
        return {{d, summary: s.summary([d], [s.pageEntry("/checkout", end.gauges, 5006)])}};"#
    ));
    let summary = &out["summary"];
    // 0.3 + 0.002 + 0.098: an end minus a start would be below zero.
    assert_eq!(summary["cpu"]["taskMs"].as_f64(), Some(400.0), "{out:#}");
    assert_eq!(summary["cpu"]["scriptMs"].as_f64(), Some(250.0));
    // Counters that did not move add nothing, also when the new process happens to read the same.
    assert_eq!(summary["cpu"]["layoutMs"].as_f64(), Some(0.0));
    assert_eq!(summary["cpu"]["styleMs"].as_f64(), Some(0.0));
    // 10 → 11 (+1), then 0 and 2 in the new process (+2).
    assert_eq!(summary["layouts"], 3);
    assert_eq!(summary["styleRecalcs"], 0);
    assert_eq!(
        summary["pages"],
        json!([{"page": "/checkout", "elements": 5006, "nodes": 10017, "listeners": 14, "documents": 2,
            "frames": 1, "heapUsed": 25737720, "heapTotal": 28819456}])
    );
}

#[test]
fn a_page_opened_during_a_transaction_counts_from_zero() {
    // Its first reading is all it did since its counters were turned on.
    let out = eval(&format!(
        r#"const p = s.page(), end = s.feed(p, {});
        return s.summary([s.delta(undefined, end.total)], [s.pageEntry("/new", end.gauges)]);"#,
        reply(0.25, 0.1, 4.0)
    ));
    assert_eq!(out["cpu"]["taskMs"].as_f64(), Some(250.0), "{out:#}");
    assert_eq!(out["layouts"], 4);
    // No element count: left out.
    assert!(out["pages"][0].get("elements").is_none(), "{out:#}");
}

#[test]
fn a_rebased_page_counts_from_its_next_reading_and_an_empty_reply_adds_nothing() {
    let out = eval(&format!(
        r#"const p = s.page(true);
        // Before Performance.enable: an empty list, no state.
        const empty = s.feed(p, {{metrics: []}});
        const base = s.feed(p, {}), end = s.feed(p, {});
        return {{empty: empty.gauges === undefined, base: base.total.TaskDuration, d: s.delta(base.total, end.total)}};"#,
        reply(5.0, 2.0, 50.0),
        reply(5.5, 2.25, 52.0)
    ));
    assert_eq!(out["empty"], true);
    assert_eq!(out["base"].as_f64(), Some(0.0), "{out:#}");
    assert!((out["d"]["TaskDuration"].as_f64().unwrap() - 0.5).abs() < 1e-9);
    assert!((out["d"]["LayoutCount"].as_f64().unwrap() - 2.0).abs() < 1e-9);
}

#[test]
fn a_long_frame_message_shows_its_longest_scripts_without_empty_fields() {
    let scripts: Vec<Value> = (1..=7)
        .map(|n| json!([format!("S{n}"), "user-callback", "", "", n as f64 * 10.0]))
        .chain([json!([
            "BUTTON#b.onclick",
            "event-listener",
            "https://shop.test/app.js",
            "onClick",
            280.04
        ])])
        .collect();
    let payload = json!([
        "f",
        1_733_000_000_123.4,
        319,
        263.84,
        scripts,
        "https://shop.test/checkout?x=1"
    ]);
    let out = eval(&format!(
        "return s.longFrame({});",
        serde_json::to_string(&payload.to_string()).unwrap()
    ));
    assert_eq!(out["epochMs"].as_f64(), Some(1_733_000_000_123.4));
    assert_eq!(out["durationMs"].as_f64(), Some(319.0));
    assert_eq!(out["blockingMs"].as_f64(), Some(263.8));
    assert_eq!(out["url"], "https://shop.test/checkout?x=1");
    let scripts = out["scripts"].as_array().unwrap();
    assert_eq!(scripts.len(), 5, "{out:#}");
    assert_eq!(
        scripts[0],
        json!({"invoker": "BUTTON#b.onclick", "invokerType": "event-listener",
            "url": "https://shop.test/app.js", "function": "onClick", "durationMs": 280})
    );
    assert_eq!(
        scripts[1],
        json!({"invoker": "S7", "invokerType": "user-callback", "durationMs": 70})
    );
    assert_eq!(scripts[4]["invoker"], "S4");
}

#[test]
fn malformed_or_foreign_binding_payloads_are_ignored() {
    let payloads = [
        "not json",
        "{}",
        "[]",
        // The INP script's messages.
        r#"["i", 500]"#,
        r#"["e", 7, 136, 500]"#,
        // A frame that did not block, or without numbers.
        r#"["f", 1733000000000, 40, 0, []]"#,
        r#"["f", 1733000000000, 40, -5, []]"#,
        r#"["f", "1733000000000", 120, 70, []]"#,
        r#"["f", 1733000000000, null, 70, []]"#,
        r#"["f", 0, 120, 70, []]"#,
    ];
    let out = eval(&format!(
        "return {}.map(p => s.longFrame(p) === undefined);",
        serde_json::to_string(&payloads).unwrap()
    ));
    assert_eq!(out, json!(vec![true; payloads.len()]), "{payloads:?}");
    // Bad script entries are left out; the frame stays.
    let out = eval(
        r#"return s.longFrame(JSON.stringify(["f", 1733000000000, 120, 70, [null, "x", [1, 2], ["a", "b", "c", "d", "9"], ["ok", "", "", "", 5]]]));"#,
    );
    assert_eq!(
        out["scripts"],
        json!([{"invoker": "ok", "durationMs": 5}]),
        "{out:#}"
    );
    assert!(out.get("url").is_none());
}

/// What the page's stats script sends for `entries`, in a page whose observer supports
/// `types`, as parsed long frames; `top`: whether it runs in the main frame.
fn reported(types: &[&str], entries: Value, top: bool) -> Value {
    let script: String = serde_json::from_str(
        &bt_engine::evaluate_project(&format!(
            "{}\nJSON.stringify(__btPageStats.SCRIPT)",
            bt_engine::testing::BROWSER_STATS
        ))
        .unwrap(),
    )
    .unwrap();
    let source = format!(
        r#"{stats}
        const sent = [];
        let observed, callback;
        globalThis.top = {top} ? globalThis : {{}};
        globalThis.PerformanceObserver = class {{
            constructor(cb) {{ callback = cb; }}
            observe(options) {{ observed = options; }}
            takeRecords() {{ return []; }}
        }};
        PerformanceObserver.supportedEntryTypes = {types};
        globalThis.performance = {{timeOrigin: 1733000000000}};
        globalThis.location = {{href: "https://shop.test/checkout"}};
        globalThis.addEventListener = () => {{}};
        globalThis.{binding} = message => sent.push(message);
        {script}
        if (callback) callback({{getEntries: () => {entries}}});
        JSON.stringify({{observed, raw: sent.map(m => JSON.parse(m)), frames: sent.map(m => __btPageStats.longFrame(m))}})"#,
        stats = bt_engine::testing::BROWSER_STATS,
        top = top,
        types = json!(types),
        binding = "__btPageStat",
    );
    serde_json::from_str(&bt_engine::evaluate_project(&source).unwrap()).unwrap()
}

#[test]
fn the_page_script_reports_long_animation_frames_that_blocked() {
    let script = |invoker: &str, duration: f64| {
        json!({"invoker": invoker, "invokerType": "event-listener", "sourceURL": "https://shop.test/app.js",
            "sourceFunctionName": "", "duration": duration})
    };
    let entries = json!([
        {"startTime": 1234.5, "duration": 319, "blockingDuration": 263.8,
            "scripts": [script("A", 10.0), script("B", 280.0)]},
        {"startTime": 2000, "duration": 60, "blockingDuration": 0, "scripts": []},
    ]);
    let out = reported(&["long-animation-frame", "longtask"], entries, true);
    assert_eq!(out["observed"]["type"], "long-animation-frame", "{out:#}");
    assert_eq!(out["observed"]["buffered"], true);
    let frames = out["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 1, "{out:#}");
    assert_eq!(frames[0]["epochMs"].as_f64(), Some(1_733_000_001_234.5));
    assert_eq!(frames[0]["blockingMs"].as_f64(), Some(263.8));
    assert_eq!(frames[0]["url"], "https://shop.test/checkout");
    assert_eq!(frames[0]["scripts"][0]["invoker"], "B");
    assert!(frames[0]["scripts"][0].get("function").is_none());
    // A frame of the page's frames: nothing, the main frame reports what they did.
    let out = reported(&["long-animation-frame"], json!([]), false);
    assert!(out["observed"].is_null(), "{out:#}");
}

#[test]
fn without_long_animation_frames_long_tasks_are_reported_without_scripts() {
    let entries = json!([
        {"startTime": 100, "duration": 130},
        {"startTime": 400, "duration": 50},
    ]);
    let out = reported(&["longtask"], entries, true);
    assert_eq!(out["observed"]["type"], "longtask", "{out:#}");
    // Blocking: past 50 ms.
    assert_eq!(
        out["raw"],
        json!([[
            "f",
            1_733_000_000_100u64,
            130,
            80,
            [],
            "https://shop.test/checkout"
        ]])
    );
    let frame = &out["frames"][0];
    assert_eq!(frame["durationMs"].as_f64(), Some(130.0));
    assert_eq!(frame["blockingMs"].as_f64(), Some(80.0));
    assert!(frame.get("scripts").is_none(), "{frame:#}");
    // Neither supported: no observer at all.
    let out = reported(&["event"], json!([]), true);
    assert!(out["observed"].is_null(), "{out:#}");
}

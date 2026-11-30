//! How a page's DevTools events become page metrics (`script/browser-metrics.js`), fed
//! through V8 without a browser.
//!
//! `browser/cdp-page-metrics.json` holds what Chromium 145 (Playwright 1.58.2's headless
//! shell) sent on a page's CDP session with the events page metrics use: a navigation to `/r`
//! that redirects to `/a`, whose text paints first, whose larger paragraph becomes the largest
//! contentful paint half a second later, and whose content shifts twice, 1.4 s apart; a click
//! whose handler takes 120 ms (reported by the isolated-world script through the binding); and
//! a navigation to `/b`. `Page.frameNavigated` carries only its frame's ids and URL. `owner` entries are no CDP events: they mark where the flow opened
//! the transaction named, which the driver gives as the owner of what starts after them.

use serde_json::Value;

const EVENTS: &str = include_str!("browser/cdp-page-metrics.json");

/// The metrics of the first `upto` events (all of them for `None`), then of finalising the
/// page when `finalise`, as `[url, name, value, unit, owner]`.
fn metrics(upto: Option<usize>, finalise: bool) -> Vec<(String, String, f64, String, String)> {
    metrics_of(upto, finalise, "")
}

/// As `metrics`, without the events of `method` (a mechanism that is off).
fn metrics_of(
    upto: Option<usize>,
    finalise: bool,
    without: &str,
) -> Vec<(String, String, f64, String, String)> {
    let driver = format!(
        r#"(() => {{
            const f = {EVENTS};
            const p = __btPageMetrics.page(f.mainFrame), out = [];
            let owner = "none";
            p.owner = () => owner;
            const events = f.events.slice(0, {upto}).filter(e => e.method !== "{without}");
            for (const e of events) {{
                if (e.method === "owner") owner = e.params.name;
                else __btPageMetrics.feed(p, e.method, e.params, out);
            }}
            if ({finalise}) __btPageMetrics.finalise(p, out);
            return JSON.stringify(out.map(m => [m.load.url, m.name, m.value, m.unit, m.tag !== undefined ? m.tag : m.load.owner]));
        }})()"#,
        upto = upto.map_or("undefined".into(), |n| n.to_string()),
    );
    let source = format!("{}\n{driver}", bt_engine::testing::BROWSER_METRICS);
    let all: Vec<Value> =
        serde_json::from_str(&bt_engine::evaluate_project(&source).unwrap()).unwrap();
    all.iter()
        .map(|m| {
            (
                m[0].as_str().unwrap().to_owned(),
                m[1].as_str().unwrap().to_owned(),
                m[2].as_f64().unwrap(),
                m[3].as_str().unwrap().to_owned(),
                m[4].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// The index of the `owner` entry naming `name`.
fn owner_at(name: &str) -> usize {
    let f: Value = serde_json::from_str(EVENTS).unwrap();
    f["events"]
        .as_array()
        .unwrap()
        .iter()
        .position(|e| e["method"] == "owner" && e["params"]["name"] == name)
        .unwrap()
}

fn value(all: &[(String, String, f64, String, String)], url: &str, name: &str) -> f64 {
    let found: Vec<_> = all
        .iter()
        .filter(|m| m.0.ends_with(url) && m.1 == name)
        .collect();
    assert_eq!(found.len(), 1, "{name} of {url} once: {all:#?}");
    found[0].2
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.01
}

#[test]
fn a_page_load_gives_its_paints_load_events_and_layout_shifts() {
    // Up to the navigation to /b, then finalised (as at the end of an iteration).
    let all = metrics(Some(owner_at("Next")), true);
    // Times from the first hop's start (the redirect), on Chromium's clocks.
    assert!(
        close(value(&all, "/a", "DOMContentLoaded"), 22.338),
        "{all:#?}"
    );
    assert!(close(value(&all, "/a", "Load"), 23.903), "{all:#?}");
    assert!(close(value(&all, "/a", "FCP"), 37.989), "{all:#?}");
    // The larger paragraph's paint, not the first text's.
    assert!(close(value(&all, "/a", "LCP"), 526.673), "{all:#?}");
    // Two session windows (1.4 s apart): the larger one.
    assert!(close(value(&all, "/a", "CLS"), 0.074_662_543), "{all:#?}");
    assert!(close(value(&all, "/a", "INP"), 144.0), "{all:#?}");
    for m in &all {
        let unit = if m.1 == "CLS" { "score" } else { "ms" };
        assert_eq!(m.3, unit, "{m:?}");
        // The page load belongs to the transaction its navigation started in; the INP to the
        // one its interaction started in.
        assert_eq!(m.4, if m.1 == "INP" { "Click" } else { "Open" }, "{m:?}");
    }
    assert_eq!(all.len(), 6, "{all:#?}");
}

#[test]
fn metrics_that_are_final_come_as_they_arrive_and_the_rest_when_finalised() {
    let all = metrics(Some(owner_at("Click")), false);
    let names: Vec<_> = all.iter().map(|m| m.1.as_str()).collect();
    assert_eq!(names, ["DOMContentLoaded", "Load", "FCP"], "{all:#?}");
}

#[test]
fn the_next_navigation_finalises_the_page_before_it_once() {
    // The whole sequence: /b's commit finalises /a; no finalisation after it.
    let all = metrics(None, false);
    let of_a: Vec<_> = all
        .iter()
        .filter(|m| m.0.ends_with("/a"))
        .map(|m| m.1.as_str())
        .collect();
    assert_eq!(
        of_a,
        ["DOMContentLoaded", "Load", "FCP", "LCP", "CLS", "INP"],
        "{all:#?}"
    );
    assert!(close(value(&all, "/a", "LCP"), 526.673));
    // /b has what was final when it arrived.
    let of_b: Vec<_> = all
        .iter()
        .filter(|m| m.0.ends_with("/b"))
        .map(|m| (m.1.as_str(), m.4.as_str()))
        .collect();
    assert_eq!(
        of_b,
        [
            ("DOMContentLoaded", "Next"),
            ("Load", "Next"),
            ("FCP", "Next")
        ],
        "{all:#?}"
    );
    // Finalised later (the iteration's end): its LCP and a CLS of 0, and /a nothing again.
    let all = metrics(None, true);
    assert!(close(value(&all, "/b", "LCP"), 23.826), "{all:#?}");
    assert_eq!(value(&all, "/b", "CLS"), 0.0);
    assert!(
        all.iter().all(|m| !(m.0.ends_with("/b") && m.1 == "INP")),
        "no interaction on /b"
    );
    let fcp = value(&all, "/b", "FCP");
    assert!(fcp <= value(&all, "/b", "LCP"));
    assert!(value(&all, "/b", "DOMContentLoaded") <= value(&all, "/b", "Load"));
}

#[test]
fn a_finalised_page_load_reports_nothing_twice() {
    // Finalising twice (the iteration's end, then the page closing) adds nothing.
    let driver = format!(
        r#"(() => {{
            const f = {EVENTS};
            const p = __btPageMetrics.page(f.mainFrame), out = [];
            for (const e of f.events) if (e.method !== "owner") __btPageMetrics.feed(p, e.method, e.params, out);
            __btPageMetrics.finalise(p, out);
            const n = out.length;
            __btPageMetrics.finalise(p, out);
            return JSON.stringify([n, out.length]);
        }})()"#
    );
    let source = format!("{}\n{driver}", bt_engine::testing::BROWSER_METRICS);
    let counts: Vec<u64> =
        serde_json::from_str(&bt_engine::evaluate_project(&source).unwrap()).unwrap();
    assert_eq!(counts[0], counts[1]);
    assert_eq!(counts[0], 11);
}

#[test]
fn without_lifecycle_events_a_commit_still_finalises_lcp_and_cls() {
    // Only LCP and CLS selected: no lifecycle events, `frameNavigated` says when /b commits.
    let all = metrics_of(None, false, "Page.lifecycleEvent");
    let names: Vec<_> = all
        .iter()
        .map(|m| (m.0.rsplit('/').next().unwrap(), m.1.as_str()))
        .collect();
    assert_eq!(
        names,
        [("a", "LCP"), ("a", "CLS"), ("a", "INP")],
        "{all:#?}"
    );
    assert!(close(value(&all, "/a", "LCP"), 526.673), "{all:#?}");
}

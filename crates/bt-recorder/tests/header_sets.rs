//! Header sets of an imported recording: layered sets send exactly what each request recorded,
//! and what the importer wrote before this design sent (`fixtures/header-sets/old.json`, the
//! plan the importer of before made from `recording.har` with `--delay random --min-ms 1
//! --max-ms 2 --think-variables`, as data).
use bt_plan::model::{Plan, Request, Step};
use bt_recorder::har::{self, Delay, Options};
use std::collections::BTreeMap;

const TOKEN: &str = "fixture-csrf-token-0001";

fn fixture(name: &str) -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/header-sets")
            .join(name),
    )
    .unwrap()
}
fn options() -> Options {
    Options {
        delay: Delay::Random {
            min_ms: 1,
            max_ms: 2,
        },
        think_variables: Some(Default::default()),
        name: "recording".into(),
        ..Options::default()
    }
}
fn plan(data: &serde_json::Value) -> Plan {
    let loaded = bt_plan::from_json(std::path::Path::new("/tmp/header-sets.json"), data);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    loaded.plan.unwrap()
}
fn requests<'a>(steps: &'a [Step], out: &mut Vec<&'a Request>) {
    for step in steps {
        match step {
            Step::Request(r) => out.push(r),
            Step::Transaction(t) => requests(&t.steps, out),
            Step::Parallel(p) => requests(&p.steps, out),
            _ => {}
        }
    }
}
/// What each request sends, as the engine merges it: the sets in order, then the request's own
/// headers, later names (in any case) winning.
fn sent(plan: &Plan) -> Vec<BTreeMap<String, String>> {
    let mut all = Vec::new();
    requests(&plan.flows["recorded"].steps, &mut all);
    all.iter()
        .map(|r| {
            let sets = r
                .use_headers
                .iter()
                .flat_map(|set| plan.shared.headers[set].iter());
            sets.chain(r.headers.iter())
                .map(|(name, value)| (name.to_ascii_lowercase(), value.clone()))
                .collect()
        })
        .collect()
}

#[test]
fn layered_sets_send_what_each_request_recorded_and_what_the_old_output_sent() {
    let recording = har::parse(&fixture("recording.har")).unwrap();
    let converted = har::convert(&recording, &options());
    let new = plan(&converted.plan);
    let old = plan(&serde_json::from_str(&fixture("old.json")).unwrap());
    let (new_sent, old_sent) = (sent(&new), sent(&old));
    assert_eq!(new_sent.len(), 20);
    for (i, (new, old)) in new_sent.iter().zip(&old_sent).enumerate() {
        // The old output froze the recorded token in a shared set (see below); with the value
        // the server hands out again, both send the same.
        let new: BTreeMap<_, _> = new
            .iter()
            .map(|(n, v)| (n.clone(), v.replace("${sap_csrf_token}", TOKEN)))
            .collect();
        assert_eq!(&new, old, "request {i}");
        // And exactly what the browser sent, apart from what an import always leaves out.
        let entry = &recording.entries[i];
        let recorded: BTreeMap<String, String> = entry
            .headers
            .iter()
            .map(|(n, v)| (n.to_ascii_lowercase(), v.clone()))
            .filter(|(n, _)| !["host", "cookie", "content-length"].contains(&n.as_str()))
            .collect();
        assert_eq!(new, recorded, "request {i} against the recording");
    }
    // Fewer sets, most requests only reference them, and every set name says what it is.
    let names: Vec<&str> = new.shared.headers.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "browser-headers",
            "page-headers",
            "api-headers",
            "api-post-headers",
            "image-headers",
            "from-home",
            "from-product-1"
        ]
    );
    let mut all = Vec::new();
    requests(&new.flows["recorded"].steps, &mut all);
    let own: Vec<usize> = all
        .iter()
        .enumerate()
        .filter(|(_, r)| r.headers.keys().any(|n| n != "x-csrf-token"))
        .map(|(i, _)| i)
        .collect();
    // The cross-site home page, the one style and script request, a revalidated script with its
    // `origin`, an `if-none-match`, and the request that lacks `accept-language`.
    assert_eq!(own, [0, 1, 2, 11, 12, 14], "{:#}", converted.plan);
    assert_eq!(
        all[3].use_headers,
        ["from-home", "browser-headers", "api-headers"]
    );
    assert_eq!(
        all[18].use_headers,
        [
            "from-product-1",
            "browser-headers",
            "api-headers",
            "api-post-headers"
        ]
    );
    assert_eq!(
        all[10].use_headers,
        ["from-product-1"],
        "a revalidation sends only its referer"
    );
    // Header names are lowercase everywhere, also from a recording with capitalised names.
    assert!(
        all.iter()
            .all(|r| r.headers.keys().all(|n| *n == n.to_ascii_lowercase()))
    );
    assert!(
        new.shared
            .headers
            .values()
            .flat_map(|set| set.keys())
            .all(|n| *n == n.to_ascii_lowercase())
    );
}

/// A correlated header value is a variable in the request, never recorded text in a set: the old
/// output put the token in a set the two requests shared, so it was sent as recorded.
#[test]
fn a_correlated_value_is_never_frozen_into_a_shared_set() {
    let old: serde_json::Value = serde_json::from_str(&fixture("old.json")).unwrap();
    assert!(
        old["shared"].to_string().contains(TOKEN),
        "the old output froze it"
    );
    let converted = har::convert(&har::parse(&fixture("recording.har")).unwrap(), &options());
    let new = plan(&converted.plan);
    assert!(
        new.shared
            .headers
            .values()
            .flat_map(|set| set.values())
            .all(|v| !v.contains(TOKEN) && !v.contains("${")),
        "{:#}",
        converted.plan
    );
    assert!(
        !converted.plan.to_string().contains(TOKEN),
        "{:#}",
        converted.plan
    );
    let mut all = Vec::new();
    requests(&new.flows["recorded"].steps, &mut all);
    let sending: Vec<&str> = all
        .iter()
        .filter_map(|r| r.headers.get("x-csrf-token").map(String::as_str))
        .collect();
    assert_eq!(sending, ["fetch", "${sap_csrf_token}", "${sap_csrf_token}"]);
    // In TypeScript the request reads it from `vu.vars`, beside the set it spreads.
    let ts = bt_recorder::typescript::emit(&converted.plan).unwrap();
    assert!(ts.contains(r#"headers: { ...fromProduct1, ...apiPostHeaders, "x-csrf-token": vu.vars.sap_csrf_token },"#), "{ts}");
}

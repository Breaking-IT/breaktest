//! What the requests of an imported recording send on the wire is the same for the importer's
//! output of before (`bt-import/tests/fixtures/header-sets/old.ts`, with flat
//! `recordedHeadersN` sets, the `vu.state` shim and `vu.vars.x ?? ""`) and of now (layered sets,
//! `vu.vars.x`), and for the TypeScript written today from the old output's plan data
//! (`old.json`). All three run on the engine against a local server that records every
//! request's headers; an old project keeps running unchanged.
use bt_test_support::{HttpServer, Response, TestDir};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

const TOKEN: &str = "fixture-csrf-token-0001";

/// An HTTP/1.1 server on a local port: answers every request with `ok`, `/api/csrf` with the
/// token in `x-csrf-token`.
fn server() -> (String, HttpServer) {
    let server = HttpServer::start(|request| {
        let response = Response::ok("ok");
        if request.target.contains("/api/csrf") {
            response.header("x-csrf-token", TOKEN)
        } else {
            response
        }
    });
    (server.base_url(), server)
}

/// The method, target and (lower-cased) headers of each request the server kept, taken from it.
fn take_seen(server: &HttpServer) -> Vec<(String, BTreeMap<String, String>)> {
    server
        .take_requests()
        .into_iter()
        .map(|r| {
            let headers = r
                .headers
                .iter()
                .map(|(n, v)| (n.to_ascii_lowercase(), v.clone()))
                .collect();
            (format!("{} {}", r.method, r.target), headers)
        })
        .collect()
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../bt-import/tests/fixtures/header-sets")
            .join(name),
    )
    .unwrap()
}

/// Runs a project, written to `dir/file` with its base URL on the server, once.
fn run(dir: &Path, file: &str, text: &str, address: &str, expected_requests: u64) {
    let path = dir.join(file);
    std::fs::write(&path, text.replace("http://shop.test", address)).unwrap();
    let project = bt_plan::typescript::prepare(&path).unwrap_or_else(|e| panic!("{e:?}"));
    let json = bt_engine::evaluate_project(&project.evaluation_script()).unwrap();
    let loaded = project.resolve(&json).unwrap_or_else(|e| panic!("{e:?}"));
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    let options = bt_engine::Options::new()
        .test("recorded")
        .workers(1)
        .quiet(true);
    let summary = bt_engine::run(Arc::new(bt_engine::compile(&loaded).unwrap()), &options).unwrap();
    assert_eq!((summary.errors(), summary.script_errors), (0, 0), "{file}");
    assert_eq!(summary.requests(), expected_requests, "{file}");
}

#[test]
fn old_and_new_import_output_send_the_same_headers() {
    let (address, server) = server();
    let dir = TestDir::new("header-sets");
    let options = bt_import::har::Options {
        delay: bt_import::har::Delay::Random {
            min_ms: 1,
            max_ms: 2,
        },
        think_variables: Some(Default::default()),
        name: "recording".into(),
        ..Default::default()
    };
    let new_plan = bt_import::har::convert(
        &bt_import::har::parse(&fixture("recording.har")).unwrap(),
        &options,
    )
    .plan;
    let new_ts = bt_codegen::emit(&bt_codegen::ir::decode(&new_plan).unwrap()).unwrap();
    assert!(
        new_ts.contains("...apiHeaders") && !new_ts.contains("vu.state") && !old_shim(&new_ts),
        "{new_ts}"
    );
    assert!(
        old_shim(&fixture("old.ts")),
        "the old project has the state shim"
    );
    // The old output's plan data, written as TypeScript today.
    let old_json: serde_json::Value = serde_json::from_str(&fixture("old.json")).unwrap();
    let old_emitted = bt_codegen::emit(&bt_codegen::ir::decode(&old_json).unwrap()).unwrap();
    // The old project runs last: what the others send is compared first.
    let mut reference = None;
    for (file, text) in [
        ("new.ts", new_ts),
        ("old-json.ts", old_emitted),
        ("old.ts", fixture("old.ts")),
    ] {
        server.clear_requests();
        run(&dir, file, &text, &address, 20);
        // Requests that ran in parallel can arrive in any order.
        let mut requests = take_seen(&server);
        requests.sort();
        let Some(reference) = &reference else {
            assert_eq!(requests.len(), 20);
            // The extracted token was sent, and the recorded headers came through.
            assert_eq!(
                requests
                    .iter()
                    .filter(|(_, h)| h.get("x-csrf-token").map(String::as_str) == Some(TOKEN))
                    .count(),
                2
            );
            assert!(
                requests
                    .iter()
                    .all(|(target, h)| h.get("referer").is_some() || target == "GET /"),
                "{requests:#?}"
            );
            let home = &requests
                .iter()
                .find(|(target, _)| target == "GET /")
                .unwrap()
                .1;
            assert_eq!(
                (
                    home["sec-fetch-site"].as_str(),
                    home["sec-fetch-dest"].as_str()
                ),
                ("cross-site", "document"),
                "{home:?}"
            );
            assert!(home["user-agent"].contains("Chrome/153"), "{home:?}");
            reference = Some(requests);
            continue;
        };
        for (new, other) in reference.iter().zip(&requests) {
            assert_eq!(new, other, "{file} differs from new.ts");
        }
        assert_eq!(requests.len(), reference.len(), "{file}");
    }
}

fn old_shim(text: &str) -> bool {
    text.contains(
        "for (const key of [\"thinkMax\",\"thinkMin\"]) { if (!Object.hasOwn(vu.state, key))",
    )
}

#[test]
fn folded_preflights_replay_recorded_cors_fields_on_the_wire() {
    use serde_json::json;
    let (address, server) = server();
    let mut entries = Vec::new();
    for (i, requested) in [Some("content-type"), None].into_iter().enumerate() {
        let url = format!("http://shop.test/resource-{i}");
        let mut headers = vec![
            json!({"name":"Origin","value":"https://page.example"}),
            json!({"name":"Access-Control-Request-Method","value":"PUT"}),
        ];
        if let Some(value) = requested {
            headers.push(json!({"name":"Access-Control-Request-Headers","value":value}));
        }
        for (offset, method, headers) in [
            (0, "OPTIONS", headers),
            (
                1,
                "PUT",
                vec![
                    json!({"name":"Cache-Control","value":"no-cache"}),
                    json!({"name":"Pragma","value":"no-cache"}),
                    json!({"name":"Priority","value":"u=1"}),
                    json!({"name":"Content-Type","value":if requested.is_some() {"application/json"} else {"text/plain"}}),
                ],
            ),
        ] {
            entries.push(json!({
                "startedDateTime": format!("2026-11-24T12:00:0{}Z", 2*i + offset),
                "time": 10, "serverIPAddress": "127.0.0.1",
                "request": {"method":method,"url":url,"headers":headers},
                "response": {"status":200,"headers":[]},
            }));
        }
    }
    let har = bt_import::har::from_root(&json!({"log":{"entries":entries}})).unwrap();
    let converted = bt_import::har::convert(&har, &Default::default());
    assert_eq!(converted.requests, 2);
    let script = bt_codegen::emit(&bt_codegen::ir::decode(&converted.plan).unwrap()).unwrap();
    run(
        &TestDir::new("recorded-preflights"),
        "replay.ts",
        &script,
        &address,
        4,
    );
    let requests = server.take_requests();
    assert_eq!(requests.len(), 4);
    for (i, [probe, main]) in requests.as_chunks::<2>().0.iter().enumerate() {
        assert_eq!(probe.method, "OPTIONS");
        assert_eq!(probe.header("origin"), Some("https://page.example"));
        assert_eq!(probe.header("access-control-request-method"), Some("PUT"));
        assert_eq!(
            probe.header("access-control-request-headers"),
            (i == 0).then_some("content-type")
        );
        assert_eq!(main.method, "PUT");
        assert_eq!(main.header("cache-control"), Some("no-cache"));
    }
}

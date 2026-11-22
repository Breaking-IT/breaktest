//! A recorded JSON body that the importer now writes as `json:` sends the same request as the
//! text body it wrote before: the same method, target, headers (the recorded `content-type`
//! included, parameters and vendor types too) and the same body bytes, in the TypeScript the
//! importer writes from its plan data, with a correlated value in the body. The old output is made by importing the same
//! recording with a content type that is not JSON, then naming the real one again.
use bt_test_support::{HttpServer, Response, TestDir};
use std::collections::BTreeMap;
use std::sync::Arc;

const TOKEN: &str = "eyJhbGciOi.payload.sig";

fn server() -> (String, HttpServer) {
    let server = HttpServer::start(|request| {
        if request.target.contains("/oauth/token") {
            Response::json(&format!(
                r#"{{"access_token":"{TOKEN}","token_type":"Bearer"}}"#
            ))
        } else {
            Response::json("ok")
        }
    });
    (server.base_url(), server)
}

type Seen = Vec<(String, BTreeMap<String, String>, Vec<u8>)>;

/// The method, target, (lower-cased) headers and body of each request the server kept, taken
/// from it.
fn take_seen(server: &HttpServer) -> Seen {
    server
        .take_requests()
        .into_iter()
        .map(|r| {
            let headers = r
                .headers
                .iter()
                .map(|(n, v)| (n.to_ascii_lowercase(), v.clone()))
                .collect();
            (format!("{} {}", r.method, r.target), headers, r.body)
        })
        .collect()
}

/// Put before a JSON type, it is no JSON type any more.
const OLD: &str = "x-old/";

fn entry(
    second: u32,
    url: &str,
    content_type: &str,
    body: &str,
    response: serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "startedDateTime": format!("2026-11-10T10:00:{second:02}.000Z"), "time": 50.0, "serverIPAddress": "10.0.0.1",
        "request": {"method": "POST", "url": url, "headers": [{"name": "Content-Type", "value": content_type}], "postData": {"mimeType": content_type, "text": body}},
        "response": {"status": 200, "headers": [], "content": response},
    })
}

/// The recording with every JSON body typed as `content_type`.
fn recording(json_type: &dyn Fn(&str) -> String) -> String {
    let quote = r#"{"shippingMethod":"standard","items":[{"productId":1,"quantity":1}],"gift":false,"note":null,"price":12.5,"nested":{"é":"ü \"q\" \\ / \n"}}"#;
    let cart = format!(r#"{{"token":"{TOKEN}","note":"Bearer {TOKEN}!","items":[]}}"#);
    let types = [
        "application/json",
        "application/json; charset=utf-8",
        "application/vnd.api+json",
    ];
    let mut entries = vec![entry(
        0,
        "http://shop.test/oauth/token",
        "application/x-www-form-urlencoded",
        "grant_type=x",
        serde_json::json!({"mimeType": "application/json", "text": format!(r#"{{"access_token":"{TOKEN}","token_type":"Bearer"}}"#)}),
    )];
    for (i, t) in types.iter().enumerate() {
        entries.push(entry(
            1 + i as u32,
            &format!("http://shop.test/api/cart/quote{i}"),
            &json_type(t),
            quote,
            serde_json::json!({}),
        ));
    }
    entries.push(entry(
        5,
        "http://shop.test/api/cart",
        &json_type("application/json"),
        &cart,
        serde_json::json!({}),
    ));
    serde_json::json!({"log": {"entries": entries}}).to_string()
}

fn run(dir: &std::path::Path, file: &str, text: &str, address: &str) {
    let path = dir.join(file);
    std::fs::write(&path, text.replace("http://shop.test", address)).unwrap();
    let project = bt_plan::typescript::prepare(&path).unwrap_or_else(|e| panic!("{e:?}"));
    let json = bt_engine::evaluate_project(&project.evaluation_script()).unwrap();
    let loaded = project.resolve(&json).unwrap_or_else(|e| panic!("{e:?}"));
    assert!(!loaded.has_errors(), "{file}: {:?}", loaded.diagnostics);
    let options = bt_engine::Options::new()
        .test("recorded")
        .workers(1)
        .quiet(true);
    let summary = bt_engine::run(Arc::new(bt_engine::compile(&loaded).unwrap()), &options).unwrap();
    assert_eq!((summary.errors(), summary.script_errors), (0, 0), "{file}");
    assert_eq!(summary.requests(), 5, "{file}");
}

#[test]
fn a_json_body_sends_the_bytes_and_headers_of_the_text_body_it_replaces() {
    let options = bt_import::har::Options {
        delay: bt_import::har::Delay::None,
        name: "recording".into(),
        ..Default::default()
    };
    let convert =
        |har: &str| bt_import::har::convert(&bt_import::har::parse(har).unwrap(), &options).plan;
    let new_plan = convert(&recording(&|t| t.to_owned()));
    // Importing with a type that is not JSON gives the text bodies of before; the real type is named again.
    let old_plan: serde_json::Value = serde_json::from_str(
        &convert(&recording(&|t| format!("{OLD}{t}")))
            .to_string()
            .replace(OLD, ""),
    )
    .unwrap();
    let bodies = |plan: &serde_json::Value| -> Vec<serde_json::Value> {
        plan["flows"]["recorded"]["steps"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|t| t["transaction"]["steps"].as_array().unwrap().clone())
            .filter_map(|s| s["request"].get("body").cloned())
            .collect()
    };
    let (old_bodies, new_bodies) = (bodies(&old_plan), bodies(&new_plan));
    assert!(
        old_bodies
            .iter()
            .filter(|b| b.as_str().is_some_and(|t| t.starts_with('{')))
            .count()
            == 4
            && old_bodies.iter().all(|b| b.get("json").is_none()),
        "{old_plan:#}"
    );
    assert!(
        new_bodies
            .iter()
            .filter(|b| b.get("json").is_some())
            .count()
            == 4
            && new_bodies.iter().all(|b| !b.is_string()),
        "{new_plan:#}"
    );
    let (new_ts, old_ts) = (
        bt_codegen::emit(&bt_codegen::ir::decode(&new_plan).unwrap()).unwrap(),
        bt_codegen::emit(&bt_codegen::ir::decode(&old_plan).unwrap()).unwrap(),
    );
    assert!(
        new_ts.matches("json: ").count() == 4 && !old_ts.contains("json: "),
        "{new_ts}\n{old_ts}"
    );

    let (address, server) = server();
    let dir = TestDir::new("json-body-wire");
    let mut sent = Vec::new();
    for (file, text) in [("old.ts", old_ts), ("new.ts", new_ts)] {
        server.clear_requests();
        run(&dir, file, &text, &address);
        let mut requests = take_seen(&server);
        requests.sort();
        sent.push((file, requests));
    }
    let (_, reference) = &sent[0];
    assert_eq!(reference.len(), 5);
    // The recorded content types and the correlated token went out as before.
    let by_target = |target: &str| reference.iter().find(|(t, ..)| t == target).unwrap();
    assert_eq!(
        by_target("POST /api/cart/quote1").1["content-type"],
        "application/json; charset=utf-8"
    );
    assert_eq!(
        by_target("POST /api/cart/quote2").1["content-type"],
        "application/vnd.api+json"
    );
    let cart = String::from_utf8(by_target("POST /api/cart").2.clone()).unwrap();
    assert_eq!(
        cart,
        format!(r#"{{"token":"{TOKEN}","note":"Bearer {TOKEN}!","items":[]}}"#)
    );
    for (file, requests) in &sent[1..] {
        assert_eq!(requests.len(), reference.len(), "{file}");
        for (old, new) in reference.iter().zip(requests) {
            assert_eq!(
                old,
                new,
                "{file} differs from old.ts: {}",
                String::from_utf8_lossy(&new.2)
            );
        }
    }
}

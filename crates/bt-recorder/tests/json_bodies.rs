//! A recorded JSON request body is written as `json:` when sending it gives the recorded bytes.
use bt_recorder::{har, typescript};
use serde_json::{Value, json};

fn entry(
    second: u32,
    url: &str,
    content_type: &str,
    body: &str,
    response: serde_json::Value,
) -> serde_json::Value {
    json!({
        "startedDateTime": format!("2026-11-10T10:00:{second:02}.000Z"),
        "time": 50.0,
        "serverIPAddress": "10.0.0.1",
        "request": {"method": "POST", "url": url, "headers": [{"name": "Content-Type", "value": content_type}],
            "postData": {"mimeType": content_type, "text": body}},
        "response": {"status": 200, "headers": [], "content": response},
    })
}

/// The converted plan, checked clean.
fn convert(entries: Vec<serde_json::Value>) -> Value {
    let parsed = har::parse(&json!({"log": {"entries": entries}}).to_string()).unwrap();
    let converted = har::convert(
        &parsed,
        &har::Options {
            delay: har::Delay::None,
            ..Default::default()
        },
    );
    let dir = std::env::temp_dir().join(format!(
        "bt-json-body-{}-{}",
        std::process::id(),
        converted.plan.to_string().len()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let loaded = bt_plan::from_json(&dir.join("plan.json"), &converted.plan);
    let errors: Vec<String> = loaded
        .diagnostics
        .iter()
        .filter(|d| d.severity == bt_plan::Severity::Error)
        .map(|d| d.to_string())
        .collect();
    assert!(errors.is_empty(), "{errors:?}\n{:#}", converted.plan);
    converted.plan
}

fn single(content_type: &str, body: &str) -> Value {
    convert(vec![entry(
        0,
        "https://shop.example.com/api/cart/quote",
        content_type,
        body,
        json!({}),
    )])
}

/// The last request of the converted plan.
fn last(plan: &Value) -> &Value {
    let steps = plan["flows"]["recorded"]["steps"].as_array().unwrap();
    &steps.last().unwrap()["transaction"]["steps"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()["request"]
}

const QUOTE: &str = r#"{"shippingMethod":"standard","items":[{"productId":1,"quantity":1}],"gift":false,"note":null,"price":12.5}"#;

#[test]
fn a_plain_json_body_is_a_json_object_in_both_formats() {
    let plan = single("application/json", QUOTE);
    let request = last(&plan);
    assert_eq!(
        request["body"],
        json!({"json": serde_json::from_str::<Value>(QUOTE).unwrap()}),
        "{plan:#}"
    );
    assert_eq!(
        request["body"]["json"]
            .as_object()
            .unwrap()
            .keys()
            .next()
            .unwrap(),
        "shippingMethod"
    );
    assert!(
        request["headers"]["content-type"] == "application/json"
            || request.get("useHeaders").is_some(),
        "the recorded header stays: {plan:#}"
    );
    let ts = typescript::emit(&plan).unwrap();
    assert!(ts.contains(r#"json: { shippingMethod: "standard", items: [{ productId: 1, quantity: 1 }], gift: false, note: null, price: 12.5 },"#), "{ts}");
    assert!(!ts.contains("body:"), "{ts}");
}

#[test]
fn key_order_is_kept() {
    let ts = typescript::emit(&single(
        "application/json",
        r#"{"b":1,"a":2,"c":{"z":1,"y":2}}"#,
    ))
    .unwrap();
    let at = |s: &str| ts.find(s).unwrap_or_else(|| panic!("{s} in {ts}"));
    assert!(at("b: 1") < at("a: 2") && at("z: 1") < at("y: 2"), "{ts}");
}

#[test]
fn a_correlated_value_becomes_a_variable_or_a_template_inside_the_object() {
    let token = "eyJhbGciOi.payload.sig";
    let body = format!(r#"{{"token":"{token}","note":"Bearer {token}!","n":1}}"#);
    let plan = convert(vec![
        entry(
            0,
            "https://shop.example.com/oauth/token",
            "application/x-www-form-urlencoded",
            "grant_type=x",
            json!({"mimeType": "application/json", "text": format!(r#"{{"access_token":"{token}","token_type":"Bearer"}}"#)}),
        ),
        entry(
            1,
            "https://shop.example.com/api/cart/quote",
            "application/json",
            &body,
            json!({}),
        ),
    ]);
    assert_eq!(
        last(&plan)["body"]["json"]["token"],
        "${oauth_access_token}",
        "{plan:#}"
    );
    let ts = typescript::emit(&plan).unwrap();
    assert!(ts.contains("token: vu.vars.oauth_access_token,"), "{ts}");
    assert!(
        ts.contains("note: `Bearer ${vu.vars.oauth_access_token}!`"),
        "{ts}"
    );
    assert!(!ts.contains(token), "{ts}");
}

#[test]
fn a_content_type_with_parameters_stays_as_recorded() {
    for content_type in [
        "application/json; charset=utf-8",
        "application/vnd.api+json",
    ] {
        let plan = single(content_type, r#"{"a":1}"#);
        assert_eq!(last(&plan)["body"], json!({"json": {"a": 1}}), "{plan:#}");
        assert_eq!(
            last(&plan)["headers"]["content-type"],
            content_type,
            "{content_type} stays explicit: {plan:#}"
        );
    }
}

#[test]
fn bodies_that_would_not_send_the_same_bytes_stay_text() {
    for body in [
        r#"{"id":12345678901234567890}"#, // beyond 2^53
        r#"{"id":9007199254740993}"#,
        r#"{"price":1.0}"#, // prints as 1
        r#"{"price":1e3}"#,
        r#"{"price":1.10}"#,
        r#"{"a":1,"a":2}"#,         // duplicate keys
        r#"{ "a": 1 }"#,            // spacing
        r#"{"a":"caf\u00e9"}"#,     // escapes
        r#"{"a": }"#,               // not JSON
        r#"{"note":"costs ${x}"}"#, // a recorded `${`
        "\"just text\"",            // not an object or array
        "{\"a\":1}\n",
    ] {
        let plan = single("application/json", body);
        assert!(last(&plan)["body"].is_string(), "{body}: {plan:#}");
    }
}

#[test]
fn only_a_json_content_type_makes_a_json_body() {
    for content_type in [
        "text/plain",
        "application/x-ndjson",
        "application/javascript",
        "text/html",
    ] {
        assert!(
            last(&single(content_type, r#"{"a":1}"#))["body"].is_string(),
            "{content_type}"
        );
    }
    // No Content-Type header was recorded: the engine would add one, so the text stays.
    let mut e = entry(
        0,
        "https://shop.example.com/x",
        "application/json",
        r#"{"a":1}"#,
        json!({}),
    );
    e["request"]["headers"] = json!([]);
    assert!(last(&convert(vec![e]))["body"].is_string());
}

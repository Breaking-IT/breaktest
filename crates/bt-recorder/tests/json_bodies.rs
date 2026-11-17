//! A recorded JSON request body is written as `json:` when sending it gives the recorded bytes.
use bt_recorder::{har, typescript};
use serde_json::json;

fn entry(second: u32, url: &str, content_type: &str, body: &str, response: serde_json::Value) -> serde_json::Value {
    json!({
        "startedDateTime": format!("2026-11-10T10:00:{second:02}.000Z"),
        "time": 50.0,
        "serverIPAddress": "10.0.0.1",
        "request": {"method": "POST", "url": url, "headers": [{"name": "Content-Type", "value": content_type}],
            "postData": {"mimeType": content_type, "text": body}},
        "response": {"status": 200, "headers": [], "content": response},
    })
}

fn convert(entries: Vec<serde_json::Value>) -> String {
    let parsed = har::parse(&json!({"log": {"entries": entries}}).to_string()).unwrap();
    let converted = har::convert(&parsed, &har::Options { delay: har::Delay::None, ..Default::default() });
    let dir = std::env::temp_dir().join(format!("bt-json-body-{}-{}", std::process::id(), converted.yaml.len()));
    std::fs::create_dir_all(&dir).unwrap();
    let loaded = bt_plan::check_text(&dir.join("plan.yaml"), &converted.yaml);
    let errors: Vec<String> = loaded.diagnostics.iter().filter(|d| d.severity == bt_plan::Severity::Error).map(|d| d.to_string()).collect();
    assert!(errors.is_empty(), "{errors:?}\n{}", converted.yaml);
    converted.yaml
}

fn single(content_type: &str, body: &str) -> String {
    convert(vec![entry(0, "https://shop.example.com/api/cart/quote", content_type, body, json!({}))])
}

const QUOTE: &str = r#"{"shippingMethod":"standard","items":[{"productId":1,"quantity":1}],"gift":false,"note":null,"price":12.5}"#;

#[test]
fn a_plain_json_body_is_a_json_object_in_both_formats() {
    let yaml = single("application/json", QUOTE);
    assert!(yaml.contains("body:\n                  json:\n                    shippingMethod: standard\n"), "{yaml}");
    assert!(yaml.contains("shippingMethod: standard") && yaml.contains("productId: 1") && !yaml.contains("body: \""), "{yaml}");
    assert!(yaml.contains("content-type: application/json") || yaml.contains("useHeaders"), "the recorded header stays: {yaml}");
    let ts = typescript::from_yaml(&yaml).unwrap();
    assert!(ts.contains(r#"json: { shippingMethod: "standard", items: [{ productId: 1, quantity: 1 }], gift: false, note: null, price: 12.5 },"#), "{ts}");
    assert!(!ts.contains("body:"), "{ts}");
}

#[test]
fn key_order_is_kept() {
    let ts = typescript::from_yaml(&single("application/json", r#"{"b":1,"a":2,"c":{"z":1,"y":2}}"#)).unwrap();
    let at = |s: &str| ts.find(s).unwrap_or_else(|| panic!("{s} in {ts}"));
    assert!(at("b: 1") < at("a: 2") && at("z: 1") < at("y: 2"), "{ts}");
}

#[test]
fn a_correlated_value_becomes_a_variable_or_a_template_inside_the_object() {
    let token = "eyJhbGciOi.payload.sig";
    let body = format!(r#"{{"token":"{token}","note":"Bearer {token}!","n":1}}"#);
    let yaml = convert(vec![
        entry(0, "https://shop.example.com/oauth/token", "application/x-www-form-urlencoded", "grant_type=x", json!({"mimeType": "application/json", "text": format!(r#"{{"access_token":"{token}","token_type":"Bearer"}}"#)})),
        entry(1, "https://shop.example.com/api/cart/quote", "application/json", &body, json!({})),
    ]);
    assert!(yaml.contains("json:") && yaml.contains("token: ${oauth_access_token}") || yaml.contains("token: \"${oauth_access_token}\""), "{yaml}");
    let ts = typescript::from_yaml(&yaml).unwrap();
    assert!(ts.contains("token: vu.vars.oauth_access_token,"), "{ts}");
    assert!(ts.contains("note: `Bearer ${vu.vars.oauth_access_token}!`"), "{ts}");
    assert!(!ts.contains(token), "{ts}");
}

#[test]
fn a_content_type_with_parameters_stays_as_recorded() {
    for content_type in ["application/json; charset=utf-8", "application/vnd.api+json"] {
        let yaml = single(content_type, r#"{"a":1}"#);
        assert!(yaml.contains("json:"), "{yaml}");
        assert!(yaml.contains(content_type), "{content_type} stays explicit: {yaml}");
    }
}

#[test]
fn bodies_that_would_not_send_the_same_bytes_stay_text() {
    for body in [
        r#"{"id":12345678901234567890}"#,   // beyond 2^53
        r#"{"id":9007199254740993}"#,
        r#"{"price":1.0}"#,                 // prints as 1
        r#"{"price":1e3}"#,
        r#"{"price":1.10}"#,
        r#"{"a":1,"a":2}"#,                 // duplicate keys
        r#"{ "a": 1 }"#,                    // spacing
        r#"{"a":"caf\u00e9"}"#,             // escapes
        r#"{"a": }"#,                       // not JSON
        r#"{"note":"costs ${x}"}"#,         // a recorded `${`
        "\"just text\"",                    // not an object or array
        "{\"a\":1}\n",
    ] {
        let yaml = single("application/json", body);
        assert!(yaml.contains("body: \"") && !yaml.contains("json:"), "{body}: {yaml}");
    }
}

#[test]
fn only_a_json_content_type_makes_a_json_body() {
    for content_type in ["text/plain", "application/x-ndjson", "application/javascript", "text/html"] {
        assert!(!single(content_type, r#"{"a":1}"#).contains("json:"), "{content_type}");
    }
    // No Content-Type header was recorded: the engine would add one, so the text stays.
    let mut e = entry(0, "https://shop.example.com/x", "application/json", r#"{"a":1}"#, json!({}));
    e["request"]["headers"] = json!([]);
    assert!(!convert(vec![e]).contains("json:"));
}

use bt_recorder::{correlate, har};
use serde_json::{Map, Value, json};

fn entry(
    second: u32,
    method: &str,
    url: &str,
    status: u16,
    request: serde_json::Value,
    response: serde_json::Value,
) -> serde_json::Value {
    let mut node = json!({
        "startedDateTime": format!("2026-11-10T10:00:{second:02}.000Z"),
        "time": 50.0,
        "serverIPAddress": "10.0.0.1",
        "request": {"method": method, "url": url, "headers": [{"name": "Accept", "value": "*/*"}]},
        "response": {"status": status, "headers": [], "content": {"mimeType": "text/html"}},
    });
    for (key, value) in request.as_object().unwrap() {
        node["request"][key] = value.clone();
    }
    for (key, value) in response.as_object().unwrap() {
        node["response"][key] = value.clone();
    }
    node
}

const VIEWSTATE: &str = "fixture/viewstate+0001=";
const CODE: &str = "fixture-oauth-code-0001";

fn recording() -> String {
    json!({"log": {"entries": [
        entry(0, "GET", "https://shop.example.com/login.aspx", 200, json!({}), json!({"content": {"mimeType": "text/html",
            "text": format!(r#"<form><input type="hidden" name="__VIEWSTATE" id="__VIEWSTATE" value="{VIEWSTATE}" /><input type="hidden" name="__EVENTVALIDATION" value="EV-123456789" /></form>"#)}})),
        entry(1, "POST", "https://shop.example.com/login.aspx", 302, json!({"postData": {"mimeType": "application/x-www-form-urlencoded",
            "text": format!("__VIEWSTATE={}&__EVENTVALIDATION=EV-123456789&user=alice", correlate_encode(VIEWSTATE))}}),
            json!({"headers": [{"name": "Location", "value": format!("https://shop.example.com/callback?code={CODE}&state=xyz")}]})),
        entry(2, "GET", &format!("https://shop.example.com/callback?code={CODE}&state=xyz"), 200, json!({}), json!({})),
        entry(3, "POST", "https://shop.example.com/oauth/token", 200, json!({"postData": {"mimeType": "application/x-www-form-urlencoded", "text": format!("grant_type=authorization_code&code={CODE}")}}),
            json!({"content": {"mimeType": "application/json", "text": r#"{"access_token":"eyJhbGciOi.payload.sig","token_type":"Bearer","order":{"orderId":"ORD-778899"}}"#}})),
        entry(4, "GET", "https://shop.example.com/api/orders/ORD-778899", 200, json!({"headers": [{"name": "Authorization", "value": "Bearer eyJhbGciOi.payload.sig"}]}), json!({})),
    ]}})
    .to_string()
}

fn correlate_encode(text: &str) -> String {
    bt_recorder::curl::form_encode(text)
}

fn check(plan: &Value) -> Vec<String> {
    let dir = std::env::temp_dir().join(format!(
        "bt-corr-{}-{}",
        std::process::id(),
        plan.to_string().len()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let loaded = bt_plan::from_json(&dir.join("plan.json"), plan);
    loaded
        .diagnostics
        .iter()
        .filter(|d| d.severity == bt_plan::Severity::Error)
        .map(|d| format!("{d}"))
        .collect()
}

/// The requests of the converted plan, in order.
fn requests(plan: &Value) -> Vec<&Map<String, Value>> {
    plan["flows"]["recorded"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|t| t["transaction"]["steps"].as_array().unwrap())
        .map(|step| step["request"].as_object().unwrap())
        .collect()
}

#[test]
fn the_rule_file_loads_every_family() {
    let rules = correlate::builtin_rules();
    assert_eq!(rules.len(), 81);
    assert_eq!(
        correlate::fast_rules(&rules),
        34,
        "every input and meta tag rule has the fast path"
    );
    for family in [
        "OAuth",
        "ASP.NET",
        "JavaServer Faces",
        "SAML",
        "Keycloak",
        "Microsoft Entra ID",
        "Okta",
        "Salesforce",
        "SAP",
        "CSRF Meta Tags",
    ] {
        assert!(rules.iter().any(|r| r.group == family), "{family}");
    }
}

#[test]
fn rules_find_values_and_later_requests_use_the_variable() {
    let parsed = har::parse(&recording()).unwrap();
    let options = har::Options {
        delay: har::Delay::None,
        ..Default::default()
    };
    let proposals = har::proposals(&parsed, &options).unwrap();
    let rules: Vec<&str> = proposals
        .iter()
        .filter(|p| !p.generic)
        .map(|p| p.rule.as_str())
        .collect();
    assert_eq!(
        rules,
        vec![
            "aspnet-viewstate",
            "aspnet-event-validation",
            "oauth-code-header",
            "oauth-access-token"
        ],
        "{proposals:#?}"
    );
    let generic: Vec<&str> = proposals
        .iter()
        .filter(|p| p.generic)
        .map(|p| p.value.as_str())
        .collect();
    assert_eq!(generic, vec!["ORD-778899"], "{proposals:#?}");
    assert!(proposals.iter().all(|p| p.enabled != p.generic));

    let converted = har::convert(&parsed, &options);
    let plan = &converted.plan;
    assert_eq!(check(plan), Vec::<String>::new(), "{plan:#}");
    assert_eq!(converted.correlations.len(), 4, "{plan:#}");
    let all = requests(plan);
    // The source gets the rule's extractor; the form field sends the variable.
    assert_eq!(
        all[0]["extract"]
            .as_object()
            .unwrap()
            .keys()
            .next()
            .unwrap(),
        "aspnet_viewstate"
    );
    assert!(
        all[0]["extract"]["aspnet_viewstate"]["regex"].is_string(),
        "{plan:#}"
    );
    assert_eq!(
        all[1]["body"]["form"]["__VIEWSTATE"], "${aspnet_viewstate}",
        "{plan:#}"
    );
    assert!(
        !plan.to_string().contains("fixture/viewstate+0001"),
        "the recorded ViewState is gone: {plan:#}"
    );
    // A header extractor for the redirect, used decoded in the query table and in the form.
    assert_eq!(
        all[1]["extract"]["oauth_code"]["from"], "headers",
        "{plan:#}"
    );
    assert!(
        all[2]["query"]["code"] == "${oauth_code}"
            && all[3]["body"]["form"]["code"] == "${oauth_code}",
        "{plan:#}"
    );
    assert_eq!(
        all[4]["headers"]["authorization"], "Bearer ${oauth_access_token}",
        "{plan:#}"
    );
    // Generic candidates are off unless asked for.
    assert_eq!(all[4]["path"], "/api/orders/ORD-778899", "{plan:#}");
    assert!(
        converted.notes.iter().any(|n| n.contains("not applied")),
        "{:?}",
        converted.notes
    );

    let generic = har::Options {
        correlation: correlate::Choice {
            generic: true,
            ..Default::default()
        },
        ..options.clone()
    };
    let converted = har::convert(&parsed, &generic);
    let all = requests(&converted.plan);
    assert!(
        all[4]["path"] == "/api/orders/${orderId}"
            && all[3]["extract"]["orderId"]["jsonpath"] == "$.order.orderId",
        "{:#}",
        converted.plan
    );
    // A variable in the address: the request is named after the recorded path, so the results
    // keep one row whatever the value. Without one, the path is the name and none is written.
    assert_eq!(
        all[4]["name"], "/api/orders/ORD-778899",
        "{:#}",
        converted.plan
    );
    assert!(
        !all[3].contains_key("name") && !all[0].contains_key("name"),
        "{:#}",
        converted.plan
    );
    assert_eq!(check(&converted.plan), Vec::<String>::new());

    // Switching one off by id, and all rules off.
    let skip = har::Options {
        correlation: correlate::Choice {
            skip: vec!["oauth-access-token@3:1".into()],
            ..Default::default()
        },
        ..options.clone()
    };
    assert_eq!(
        requests(&har::convert(&parsed, &skip).plan)[4]["headers"]["authorization"],
        "Bearer eyJhbGciOi.payload.sig"
    );
    let none = har::Options {
        correlation: correlate::Choice {
            no_rules: true,
            ..Default::default()
        },
        ..options.clone()
    };
    let plain = har::convert(&parsed, &none);
    assert!(
        plain.correlations.is_empty() && !plain.plan.to_string().contains("\"extract\""),
        "{:#}",
        plain.plan
    );
}

#[test]
fn a_reused_name_gets_a_suffix_only_while_the_first_value_is_still_needed() {
    let page = |v: &str| json!({"content": {"mimeType": "text/html", "text": format!(r#"<input type="hidden" name="_csrf" value="{v}">"#)}});
    let post = |v: &str| json!({"postData": {"mimeType": "application/x-www-form-urlencoded", "text": format!("_csrf={v}&x=1")}});
    let har = json!({"log": {"entries": [
        entry(0, "GET", "https://a.example.com/one", 200, json!({}), page("token-aaaaaa")),
        entry(1, "POST", "https://a.example.com/one", 200, post("token-aaaaaa"), page("token-bbbbbb")),
        entry(2, "POST", "https://a.example.com/two", 200, post("token-bbbbbb"), json!({})),
    ]}});
    let converted = har::convert(
        &har::parse(&har.to_string()).unwrap(),
        &har::Options::default(),
    );
    let names: Vec<&str> = converted
        .correlations
        .iter()
        .map(|c| c.variable.as_str())
        .collect();
    assert_eq!(
        names,
        vec!["spring_csrf_token", "spring_csrf_token"],
        "{:#}",
        converted.plan
    );
    assert_eq!(check(&converted.plan), Vec::<String>::new());
}

#[test]
fn custom_rules_load_from_a_file_and_replace_built_in_ones() {
    let dir = std::env::temp_dir().join(format!("bt-rules-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("rules.json");
    std::fs::write(&file, r#"{"rules": [{"id": "shop-cart", "name": "Cart id", "variableName": "cart_id", "extractorType": "REGEX", "responseField": "HEADERS", "expression": "(?i)x-cart: (\\w+)"}]}"#).unwrap();
    let rules = correlate::load_rules(std::slice::from_ref(&file)).unwrap();
    assert_eq!(rules.len(), 82);
    assert!(
        rules
            .iter()
            .any(|r| r.id == "shop-cart" && r.group == "Custom")
    );
    std::fs::write(
        &file,
        r#"{"rules": [{"id": "bad", "variableName": "x y", "expression": "("}]}"#,
    )
    .unwrap();
    assert!(correlate::load_rules(&[file]).is_err());
}

#[test]
fn values_are_found_encoded_and_decoded() {
    let applied = correlate::apply(
        &[correlate::Proposal {
            id: "x".into(),
            rule: "r".into(),
            group: "g".into(),
            name: "n".into(),
            variable: "v".into(),
            value: "a+b/c==".into(),
            source: 0,
            source_label: String::new(),
            targets: vec![1],
            target_labels: vec![],
            generic: false,
            enabled: true,
            extract: json!({"regex": "(.*)"}),
        }],
        &correlate::Choice::default(),
    );
    use correlate::Context::{Decoded, Raw};
    assert_eq!(applied.substitute(1, "x=a+b/c==", Raw), "x=${v}");
    assert_eq!(
        applied.substitute(1, "x=a%2Bb%2Fc%3D%3D", Raw),
        "x=${urlEncode(${v})}"
    );
    assert_eq!(
        applied.substitute(1, "a b/c==", Decoded),
        "${urlDecode(${v})}"
    );
    assert_eq!(
        applied.substitute(2, "a+b/c==", Raw),
        "a+b/c==",
        "only targets change"
    );
}

#[test]
fn rule_files_switch_rules_off_and_rules_can_be_tried_on_sample_text() {
    let dir = std::env::temp_dir().join(format!("bt-rules-off-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let user = dir.join("user.json");
    let project = dir.join("project.json");
    // The user switches a built-in rule off and keeps one of their own rules switched off.
    std::fs::write(&user, r#"{"format": "breaktest-predefined-correlations-v1", "disabledRules": ["aspnet-viewstate"], "groups": [{"name": "Shop", "rules": [
        {"id": "shop-cart", "name": "Cart id", "variableName": "cart_id", "responseField": "HEADERS", "expression": "(?i)x-cart: (\\w+)"},
        {"id": "shop-off", "name": "Off", "variableName": "off", "expression": "off=(\\w+)", "enabled": false}]}]}"#).unwrap();
    let rules = correlate::load_rules(std::slice::from_ref(&user)).unwrap();
    assert!(
        !rules
            .iter()
            .any(|r| r.id == "aspnet-viewstate" || r.id == "shop-off")
    );
    assert!(
        rules
            .iter()
            .any(|r| r.id == "shop-cart" && r.group == "Shop")
    );
    assert_eq!(rules.len(), 81);
    // A later (project) file can switch the user's rule off too.
    std::fs::write(
        &project,
        r#"{"disabledRules": ["shop-cart"], "groups": []}"#,
    )
    .unwrap();
    let rules = correlate::load_rules(&[user.clone(), project]).unwrap();
    assert!(!rules.iter().any(|r| r.id == "shop-cart"));

    // The proposals of an import follow the files.
    let parsed = har::parse(&recording()).unwrap();
    let options = har::Options {
        correlation: correlate::Choice {
            rule_files: vec![user],
            ..Default::default()
        },
        ..Default::default()
    };
    let found: Vec<String> = har::proposals(&parsed, &options)
        .unwrap()
        .into_iter()
        .filter(|p| !p.generic)
        .map(|p| p.rule)
        .collect();
    assert!(
        !found.contains(&"aspnet-viewstate".to_owned())
            && found.contains(&"aspnet-event-validation".to_owned()),
        "{found:?}"
    );

    // Trying rules on sample text: a header rule reads `Name: value` lines, a JSON path a body.
    let custom = correlate::parse_rules(r#"{"rules": [{"id": "t", "variableName": "cart", "responseField": "HEADERS", "expression": "(?i)x-cart: (\\w+)", "maxMatches": 2}]}"#).unwrap();
    assert_eq!(
        correlate::sample_values(
            &custom[0],
            "Content-Type: text/html\nX-Cart: C123456\nx-cart: C999999\nx-cart: C777777\n"
        ),
        vec!["C123456", "C999999"]
    );
    let token = correlate::builtin_rules()
        .into_iter()
        .find(|r| r.id == "oauth-access-token")
        .unwrap();
    assert_eq!(
        correlate::sample_values(&token, r#"{"access_token": "abc.def.ghi"}"#),
        vec!["abc.def.ghi"]
    );
    assert!(correlate::sample_values(&token, "not json").is_empty());
}

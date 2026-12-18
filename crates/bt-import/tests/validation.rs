//! A browser validation saved as an HTTP flow: events → HAR → plan → TypeScript project.
use bt_import::{har, validation};
use serde_json::{Value, json};

const SECRET: &str = "s3cr3t-P@ss";
const EPOCH: f64 = 1_795_881_668_000.0;

/// A browser request sample.
fn request(method: &str, url: &str, start: f64, end: f64, more: Value) -> Value {
    let mut sample = json!({
        "type": "sample", "kind": "request", "name": format!("{method} {url}"), "url": url,
        "method": method, "resourceType": "fetch", "ok": true, "status": 200, "error": null,
        "ms": (end - start).round(), "startMs": start, "startEpochMs": EPOCH + start,
        "flowId": "shop", "flowName": "Shop", "protocol": "http/1.1",
        "requestHeaders": format!("{method} {url}\nAccept: */*"),
        "responseHeaders": "HTTP/1.1 200 OK\nContent-Type: application/json",
        "responseBody": "{}",
        "responseStats": {"totalMs": end - start, "waitMs": (end - start) * 0.8, "receiveMs": (end - start) * 0.2, "destination": "127.0.0.1:8080", "reused": true},
        "requestId": format!("p1:{start}"),
    });
    for (key, value) in more.as_object().unwrap() {
        sample[key] = value.clone();
    }
    sample
}

fn inside(id: &str, name: &str, start: f64) -> Value {
    json!({"transaction": name, "transactionId": id, "transactionStartMs": start})
}

fn merged(a: Value, b: Value) -> Value {
    let mut a = a;
    for (k, v) in b.as_object().unwrap() {
        a[k] = v.clone();
    }
    a
}

fn transaction(id: &str, name: &str, start: f64, ms: f64, parent: Option<&str>) -> Value {
    json!({"type": "sample", "kind": "transaction", "transactionId": id, "name": name, "transaction": parent, "startMs": start, "ms": ms, "flowId": "shop", "flowName": "Shop"})
}

fn events() -> Vec<Value> {
    let base = "http://shop.test";
    let open = |start| inside("t1", "Open shop", start);
    let login = inside("t2", "Log in", 2400.0);
    let basic = {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(format!("alice01:{SECRET}"))
    };
    vec![
        json!({"type": "flow", "name": "Shop"}),
        json!({"type": "inputs", "source": "variables", "phase": "setup", "flowId": "shop", "flowName": "Shop", "startMs": 1.0, "values": {"username": "jdoe", "baseSku": "A-100", "flag": "true", "unused": "nowhere-to-be-seen"}, "truncated": ["bigvar"]}),
        json!({"type": "inputs", "source": "variables", "phase": "iteration", "flowId": "shop", "flowName": "Shop", "startMs": 2.0, "values": {"username": "jdoe", "baseSku": "A-100", "flag": "true", "unused": "nowhere-to-be-seen"}, "truncated": ["bigvar"]}),
        json!({"type": "inputs", "source": "secret", "name": "password", "value": SECRET, "startMs": 2410.0, "transactionId": "t2", "flowId": "shop", "flowName": "Shop"}),
        // Before the first transaction.
        request(
            "GET",
            &format!("{base}/sw-config.json"),
            5.0,
            15.0,
            json!({}),
        ),
        // A redirect hop, then the document; its resources start while it still arrives.
        request(
            "GET",
            &format!("{base}/start"),
            20.0,
            30.0,
            merged(
                open(10.0),
                json!({"status": 302, "resourceType": "document", "requestId": "p1:7", "responseHeaders": "HTTP/1.1 302 Found\nLocation: /shop"}),
            ),
        ),
        request(
            "GET",
            &format!("{base}/shop"),
            31.0,
            120.0,
            merged(
                open(10.0),
                json!({"resourceType": "document", "requestId": "p1:7:1", "redirectedFrom": "p1:7", "responseHeaders": "HTTP/1.1 200 OK\nContent-Type: text/html", "responseBody": "<html></html>"}),
            ),
        ),
        request(
            "GET",
            &format!("{base}/shop.css"),
            60.0,
            80.0,
            merged(
                open(10.0),
                json!({"resourceType": "stylesheet", "initiator": {"type": "parser", "url": format!("{base}/shop")}, "responseHeaders": "HTTP/1.1 200 OK\nContent-Type: text/css", "responseBody": "body{}"}),
            ),
        ),
        request(
            "GET",
            &format!("{base}/app.js"),
            61.0,
            90.0,
            merged(
                open(10.0),
                json!({"resourceType": "script", "initiator": {"type": "parser", "url": format!("{base}/shop")}}),
            ),
        ),
        request(
            "GET",
            &format!("{base}/font.woff2"),
            75.0,
            100.0,
            merged(
                open(10.0),
                json!({"resourceType": "font", "initiator": {"type": "parser", "url": format!("{base}/shop.css")}, "responseHeaders": "HTTP/1.1 200 OK\nContent-Type: font/woff2", "responseBody": "binary, 1234 bytes"}),
            ),
        ),
        // HTTP/2 headers with pseudo headers.
        request(
            "GET",
            &format!("{base}/api/products?sku=A-100"),
            88.0,
            130.0,
            merged(
                open(10.0),
                json!({"protocol": "h2", "initiator": {"type": "script", "url": format!("{base}/app.js")}, "requestHeaders": ":authority: shop.test\n:method: GET\n:path: /api/products?sku=A-100\n:scheme: http\naccept: */*\nx-user: jdoe"}),
            ),
        ),
        request(
            "GET",
            &format!("{base}/ads.js"),
            90.0,
            91.0,
            merged(
                open(10.0),
                json!({"ok": false, "status": 0, "error": "net::ERR_BLOCKED_BY_CLIENT"}),
            ),
        ),
        transaction("t1", "Open shop", 10.0, 140.0, None),
        // Sent in the transaction, ended after it: its sample comes after the transaction's.
        request(
            "GET",
            &format!("{base}/api/track"),
            135.0,
            300.0,
            open(10.0),
        ),
        // Between transactions: a background poll.
        request("GET", &format!("{base}/api/poll"), 400.0, 420.0, json!({})),
        json!({"type": "inputs", "source": "data", "file": "data/users.csv", "options": {"header": true, "sharing": "user"}, "values": {"user": "alice01", "pin": "1234"}, "startMs": 2405.0, "transactionId": "t2", "flowId": "shop", "flowName": "Shop"}),
        request(
            "OPTIONS",
            "http://api.shop.test/login",
            2410.0,
            2420.0,
            merged(
                login.clone(),
                json!({"resourceType": "preflight", "initiator": {"type": "preflight", "requestId": "p1:9"}, "requestHeaders": "OPTIONS http://api.shop.test/login\nOrigin: http://shop.test\nAccess-Control-Request-Method: POST\nAccess-Control-Request-Headers: content-type,authorization", "responseHeaders": "HTTP/1.1 204 No Content\nAccess-Control-Allow-Origin: http://shop.test", "status": 204}),
            ),
        ),
        request(
            "POST",
            "http://api.shop.test/login",
            2421.0,
            2460.0,
            merged(
                login.clone(),
                json!({"requestId": "p1:9",
            "requestHeaders": format!("POST http://api.shop.test/login\nContent-Type: application/json\nOrigin: http://shop.test\nAuthorization: Basic {basic}"),
            "requestBody": format!("{{\"user\":\"alice01\",\"password\":\"{SECRET}\",\"pin\":\"1234\"}}"),
            "responseHeaders": "HTTP/1.1 200 OK\nContent-Type: application/json\nSet-Cookie: a=1; Path=/\nb=2; Path=/",
            "responseBody": "{\"token\":\"abcdef123456\"}"}),
            ),
        ),
        request(
            "GET",
            &format!("{base}/account?user=alice01"),
            2470.0,
            2500.0,
            login.clone(),
        ),
        request(
            "POST",
            &format!("{base}/api/profile"),
            2510.0,
            2530.0,
            merged(
                login.clone(),
                json!({
            "requestHeaders": format!("POST {base}/api/profile\nContent-Type: application/x-www-form-urlencoded"),
            "requestBody": "name=jdoe&password=s3cr3t-P%40ss"}),
            ),
        ),
        transaction("t2", "Log in", 2400.0, 140.0, None),
        // A transaction that runs another one in the middle.
        request(
            "GET",
            &format!("{base}/cart"),
            3010.0,
            3050.0,
            inside("t3", "Checkout", 3000.0),
        ),
        request(
            "POST",
            &format!("{base}/pay"),
            3110.0,
            3150.0,
            inside("t4", "Pay", 3100.0),
        ),
        transaction("t4", "Pay", 3100.0, 100.0, Some("Checkout")),
        request(
            "GET",
            &format!("{base}/receipt"),
            3250.0,
            3280.0,
            inside("t3", "Checkout", 3000.0),
        ),
        transaction("t3", "Checkout", 3000.0, 400.0, None),
        json!({"type": "summary"}),
    ]
}

/// Every step of the plan's flow, depth first.
fn walk<'a>(value: &'a Value, out: &mut Vec<&'a Value>) {
    match value {
        Value::Array(items) => items.iter().for_each(|i| walk(i, out)),
        Value::Object(map) => {
            out.push(value);
            map.values().for_each(|v| walk(v, out));
        }
        _ => {}
    }
}

fn transactions(plan: &Value) -> Vec<&Value> {
    plan["flows"]["recorded"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| &s["transaction"])
        .collect()
}

/// The paths of a list of steps: a request's path, a parallel's as a list, a group's as
/// `{comment: [...]}`, a csv step's file.
fn shape(steps: &Value) -> Value {
    steps
        .as_array()
        .unwrap()
        .iter()
        .map(|step| {
            if let Some(r) = step.get("request") {
                json!(r["path"].as_str().or(r["url"].as_str()).unwrap())
            } else if let Some(p) = step.get("parallel") {
                shape(&p["steps"])
            } else if let Some(g) = step.get("group") {
                json!({ g["name"].as_str().unwrap(): shape(&g["steps"]) })
            } else if let Some(c) = step.get("csv") {
                json!(format!("csv {}", c["file"].as_str().unwrap()))
            } else {
                step.clone()
            }
        })
        .collect()
}

fn options() -> har::Options {
    har::Options {
        name: "Shop".into(),
        ..Default::default()
    }
}

#[test]
fn the_flows_of_a_validation_are_those_with_browser_requests() {
    let mut events = events();
    events.push(json!({"type": "flow", "name": "api"}));
    events.push(json!({"type": "sample", "kind": "request", "name": "GET /x", "url": "http://x/", "flowId": "api", "status": 200}));
    assert_eq!(
        validation::flows(&events),
        [validation::Flow {
            id: "shop".into(),
            name: "Shop".into(),
            requests: 17
        }]
    );
    assert!(validation::har(&events, Some("nope")).is_err());
    assert!(validation::har(&events, Some("Shop")).is_ok());
}

#[test]
fn a_validation_becomes_a_har_without_its_secret() {
    let root = validation::har(&events(), None).unwrap();
    let text = root.to_string();
    for leak in [
        SECRET,
        "s3cr3t-P%40ss",
        "s3cr3t-P%40ss".to_ascii_lowercase().as_str(),
    ] {
        assert!(!text.contains(leak), "{leak} in {text}");
    }
    use base64::Engine;
    let basic = base64::engine::general_purpose::STANDARD.encode(format!("alice01:{SECRET}"));
    assert!(!text.contains(&basic));
    let log = &root["log"];
    assert_eq!(log["creator"]["name"], "BreakTest validation");
    assert_eq!(log["_breaktest"]["source"], "validation");
    assert_eq!(log["_breaktest"]["flowName"], "Shop");
    assert_eq!(
        log["_breaktest"]["inputs"][0],
        json!({"source": "secret", "name": "password", "token": token(&root)})
    );
    let notes = log["_breaktest"]["notes"].to_string();
    assert!(notes.contains("1 request(s) failed in the browser and were left out: GET http://shop.test/ads.js (net::ERR_BLOCKED_BY_CLIENT)"), "{notes}");
    assert!(
        notes.contains("\\\"Checkout\\\" as \\\"Checkout (continued)\\\""),
        "{notes}"
    );
    assert!(notes.contains("`bigvar`"), "{notes}");
    let entries = log["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 16);
    // Pseudo headers are dropped, joined Set-Cookie values split.
    let products = entries
        .iter()
        .find(|e| e["request"]["url"].as_str().unwrap().contains("products"))
        .unwrap();
    assert!(
        !products["request"]["headers"]
            .to_string()
            .contains(":authority")
    );
    let login = entries
        .iter()
        .find(|e| {
            e["request"]["method"] == "POST"
                && e["request"]["url"].as_str().unwrap().ends_with("/login")
        })
        .unwrap();
    let cookies: Vec<&Value> = login["response"]["headers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|h| h["name"] == "Set-Cookie")
        .collect();
    assert_eq!(cookies.len(), 2);
    let font = entries
        .iter()
        .find(|e| e["request"]["url"].as_str().unwrap().contains("font"))
        .unwrap();
    assert_eq!(
        font["response"]["content"],
        json!({"size": 1234, "mimeType": "font/woff2"})
    );
    // Markers: before, outside, continued.
    let marker = |path: &str| {
        entries
            .iter()
            .find(|e| e["request"]["url"].as_str().unwrap().ends_with(path))
            .unwrap()["_breaktest"]
            .clone()
    };
    assert_eq!(
        marker("/sw-config.json"),
        json!({"transactionId": "t1", "transactionName": "Open shop", "outside": true, "before": true})
    );
    assert_eq!(
        marker("/api/poll"),
        json!({"transactionId": "t1", "transactionName": "Open shop", "outside": true})
    );
    assert_eq!(
        marker("/api/track"),
        json!({"transactionId": "t1", "transactionName": "Open shop"})
    );
    assert_eq!(
        marker("/receipt"),
        json!({"transactionId": "t3#2", "transactionName": "Checkout (continued)"})
    );
}

#[test]
fn the_har_converts_into_transactions_waves_comments_and_inputs() {
    let root = validation::har(&events(), None).unwrap();
    let parsed = har::from_root(&root).unwrap();
    let analysis = serde_json::to_value(har::analyze(&parsed)).unwrap();
    assert_eq!(analysis["source"], "validation");
    assert_eq!(analysis["flowId"], "shop");
    assert_eq!(analysis["recordedThinkTime"], false);
    assert_eq!(
        analysis["inputs"],
        json!([
            {"name": "password", "source": "secret"},
            {"name": "username", "source": "variables"},
            {"name": "baseSku", "source": "variables"},
            {"name": "flag", "source": "variables"},
            {"name": "unused", "source": "variables"},
            {"name": "user", "source": "data", "file": "data/users.csv"},
            {"name": "pin", "source": "data", "file": "data/users.csv"},
        ])
    );

    let converted = har::convert(&parsed, &options());
    let plan = &converted.plan;
    let names: Vec<&str> = transactions(plan)
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "Open shop",
            "Log in",
            "Checkout",
            "Pay",
            "Checkout (continued)"
        ]
    );
    let list = transactions(plan);
    assert_eq!(
        shape(&list[0]["steps"]),
        json!([
            {"Captured outside a transaction: the browser sent the following requests before \"Open shop\" started.": ["/sw-config.json"]},
            "/start",
            "/shop",
            ["/shop.css", "/app.js"],
            ["/font.woff2", "/api/products"],
            "/api/track",
            {"Captured outside a transaction: the browser sent the following requests after \"Open shop\" ended.": ["/api/poll"]},
        ]),
        "{:#}",
        list[0]
    );
    // The pause counts from the transaction's own last request (300ms), not from the poll.
    let delay = &list[1]["delay"]["random"];
    assert_eq!(
        delay,
        &json!({"min": "1055ms", "max": "3165ms"}),
        "{:#}",
        list[1]
    );
    assert_eq!(
        shape(&list[1]["steps"]),
        json!([
            "csv data/users.csv",
            "http://api.shop.test/login",
            "/account",
            "/api/profile"
        ])
    );
    assert_eq!(
        list[1]["steps"][0]["csv"],
        json!({"file": "data/users.csv", "header": true, "sharing": "user"})
    );
    let login = &list[1]["steps"][1]["request"];
    assert_eq!(login["preflight"], true);
    assert_eq!(
        login["body"]["json"],
        json!({"user": "${user}", "password": "${__bt_secret.password}", "pin": "1234"})
    );
    assert_eq!(
        login["headers"]["authorization"],
        "Basic ${base64('${user}:${__bt_secret.password}')}"
    );
    assert_eq!(
        list[1]["steps"][2]["request"]["query"],
        json!({"user": "${user}"})
    );
    assert_eq!(
        list[1]["steps"][3]["request"]["body"]["form"],
        json!({"name": "${username}", "password": "${__bt_secret.password}"})
    );
    let products = &list[0]["steps"][4]["parallel"]["steps"][1]["request"];
    assert_eq!(products["query"], json!({"sku": "${baseSku}"}));
    assert_eq!(products["headers"]["x-user"], "${username}");

    let notes = converted.notes.join("\n");
    assert!(notes.contains("failed in the browser"), "{notes}");
    assert!(notes.contains("column `pin` of data/users.csv"), "{notes}");
    assert!(
        notes.contains("no request sends as it is") && notes.contains("profile variable `unused`"),
        "{notes}"
    );
    assert!(notes.contains("skips `vu.sleep`"), "{notes}");
    assert!(!plan.to_string().contains(SECRET));

    // The wizard's list: input data first, labelled, short ones off, secrets on.
    let proposals = har::proposals(&parsed, &options()).unwrap();
    let inputs: Vec<(String, bool)> = proposals
        .iter()
        .filter(|p| p.input.is_some())
        .map(|p| (p.id.clone(), p.enabled))
        .collect();
    assert_eq!(
        inputs,
        [
            ("input-secret:password".to_owned(), true),
            ("input-data:1:user".to_owned(), true),
            ("input-data:1:pin".to_owned(), false),
            ("input-variables:username".to_owned(), true),
            ("input-variables:baseSku".to_owned(), true),
        ]
    );
    assert!(
        proposals
            .iter()
            .filter(|p| p.input.is_some())
            .all(|p| p.group == "Input data")
    );

    // A short value switched on, and a long one off.
    let mut chosen = options();
    chosen.correlation.include = vec!["input-data:1:pin".into()];
    chosen.correlation.skip = vec![
        "input-variables:username".into(),
        "input-secret:password".into(),
    ];
    let plan = har::convert(&parsed, &chosen).plan;
    let list = transactions(&plan);
    let login = &list[1]["steps"][1]["request"];
    assert_eq!(login["body"]["json"]["pin"], "${pin}");
    assert_eq!(
        login["body"]["json"]["password"], "${__bt_secret.password}",
        "a secret is always replaced"
    );
    assert_eq!(
        list[0]["steps"][4]["parallel"]["steps"][1]["request"]["headers"]["x-user"],
        "jdoe"
    );
}

#[test]
fn a_new_recording_uses_profile_data_and_keeps_dynamic_addresses() {
    let dir = bt_test_support::TestDir::new("recording-profile-data");
    let path = dir.join("shop.har");
    let samples = vec![
        json!({"type": "flow", "name": "Shop"}),
        json!({"type": "inputs", "source": "data", "file": "data/users.csv", "options": {"header": true, "sharing": "user"}, "values": {"user": "alice01"}, "startMs": 11.0, "transactionId": "t1", "flowId": "shop", "flowName": "Shop"}),
        request(
            "GET",
            "http://shop.test/1700000000123/app.deadbeef.js?user=alice01",
            20.0,
            30.0,
            inside("t1", "Open", 10.0),
        ),
        transaction("t1", "Open", 10.0, 30.0, None),
    ];
    std::fs::write(&path, validation::har(&samples, None).unwrap().to_string()).unwrap();
    let source = bt_import::har_project::Source::Har {
        path: &path,
        options: options(),
    };
    let folder = dir.join("project");
    let imported = bt_import::har_project::create(source, &folder, "shop").unwrap();
    let module = std::fs::read_to_string(imported.path).unwrap();
    let config = std::fs::read_to_string(folder.join("breaktest.config.ts")).unwrap();
    assert!(
        config.contains("data/users.csv") && config.contains(r#"sharing: "perUser""#),
        "{config}"
    );
    assert!(
        module.contains("vu.vars.user") && !module.contains("csv("),
        "{module}"
    );
    assert!(
        module.contains("/1700000000123/app.deadbeef.js"),
        "{module}"
    );
    assert!(
        module.contains(r#"name: "/{ts}/app.{hash}.js""#),
        "{module}"
    );
}

#[test]
fn a_validation_imports_into_its_project_as_a_typescript_flow() {
    let dir = bt_test_support::TestDir::new("import-validation");
    let config = dir.join("breaktest.config.ts");
    std::fs::write(
        &config,
        r#"import { defineProject, flow } from "breaktest";

export const shop = flow({ name: "Shop" }, async (vu) => {
    await vu.get("/");
});

export default defineProject({
    name: "Shop",
    secrets: ["password"],
    profiles: { local: { default: true, http: { baseUrl: "http://shop.test" }, variables: { username: "jdoe", baseSku: "A-100" } } },
    tests: { load: { duration: "1m", flows: [{ flow: shop, loops: 1 }] } },
});
"#,
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("data/users.csv"), "user,pin\nalice01,1234\n").unwrap();
    let har_file = dir.join("shop-validation.har");
    std::fs::write(
        &har_file,
        validation::har(&events(), None).unwrap().to_string(),
    )
    .unwrap();
    let imported =
        bt_import::har_project::import(&har_file, &config, "shop-http", options()).unwrap();
    let module = std::fs::read_to_string(&imported.path).unwrap();
    println!("{module}");
    assert!(
        module.starts_with("// Imported from a browser validation of flow Shop.\n"),
        "{module}"
    );
    for comment in [
        "// Captured outside a transaction: the browser sent the following requests before \"Open shop\" started.",
        "// Captured outside a transaction: the browser sent the following requests after \"Open shop\" ended.",
    ] {
        assert_eq!(module.matches(comment).count(), 1, "{module}");
    }
    for code in [
        "vu.secret(\"password\")",
        "vu.vars.username",
        "vu.vars.baseSku",
        "csv(\"data/users.csv\"",
        "Object.assign(vu.vars,",
        "btoa(",
        "await vu.parallel([",
        "preflight: true",
    ] {
        assert!(module.contains(code), "{code} in {module}");
    }
    assert!(!module.contains("TODO(bt import)"), "{module}");
    // No secret anywhere in the project.
    fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            if entry.path().is_dir() {
                files(&entry.path(), out)
            } else {
                out.push(entry.path())
            }
        }
    }
    let mut all = Vec::new();
    files(&dir, &mut all);
    assert!(all.iter().any(|f| f.starts_with(dir.join("recorded"))));
    for file in all {
        let bytes = std::fs::read(&file).unwrap();
        assert!(
            !String::from_utf8_lossy(&bytes).contains(SECRET),
            "{}",
            file.display()
        );
    }
    bt_plan::typescript::prepare(&config).unwrap_or_else(|e| panic!("{e:?}"));
}

#[test]
fn a_flow_without_transactions_has_no_markers() {
    let events = vec![
        request("GET", "http://shop.test/a", 0.0, 10.0, json!({})),
        request("GET", "http://shop.test/b", 20.0, 30.0, json!({})),
    ];
    let root = validation::har(&events, None).unwrap();
    assert!(
        root["log"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e.get("_breaktest").is_none())
    );
    let converted = har::convert(&har::from_root(&root).unwrap(), &options());
    assert_eq!(converted.transactions, 1);
}

#[test]
fn a_chrome_har_initiator_keeps_a_resource_out_of_its_documents_wave() {
    let entry = |start: &str, url: &str, initiator: Value| {
        json!({"startedDateTime": start, "time": 100.0, "serverIPAddress": "10.0.0.1", "_initiator": initiator,
            "request": {"method": "GET", "url": url, "headers": []},
            "response": {"status": 200, "headers": [], "content": {"mimeType": "text/plain"}}})
    };
    let root = json!({"log": {"entries": [
        entry("2026-11-10T10:00:00.000Z", "https://shop.test/", json!({"type": "other"})),
        entry("2026-11-10T10:00:00.050Z", "https://shop.test/app.js", json!({"type": "parser", "url": "https://shop.test/"})),
        entry("2026-11-10T10:00:00.060Z", "https://shop.test/logo.png", json!({"type": "parser", "url": "https://shop.test/"})),
        entry("2026-11-10T10:00:00.120Z", "https://shop.test/api", json!({"type": "script", "stack": {"callFrames": [], "parent": {"callFrames": [{"url": "https://shop.test/app.js"}]}}})),
    ]}});
    let plan = har::convert(&har::from_root(&root).unwrap(), &options()).plan;
    assert_eq!(
        shape(&transactions(&plan)[0]["steps"]),
        json!(["/", ["/app.js", "/logo.png"], "/api"])
    );
}

#[test]
fn near_zero_gaps_make_no_pause() {
    let mark = |id: &str| json!({"transactionId": id, "transactionName": id});
    let entry = |start: &str, url: &str, marker: Value| {
        json!({"startedDateTime": start, "time": 10.0, "serverIPAddress": "10.0.0.1", "_breaktest": marker,
            "request": {"method": "GET", "url": url, "headers": []},
            "response": {"status": 200, "headers": [], "content": {"mimeType": "text/plain"}}})
    };
    let root = json!({"log": {"entries": [
        entry("2026-11-10T10:00:00.000Z", "https://shop.test/a", mark("a")),
        entry("2026-11-10T10:00:00.016Z", "https://shop.test/b", mark("b")),
    ]}});
    let plan = har::convert(&har::from_root(&root).unwrap(), &options()).plan;
    assert!(transactions(&plan)[1].get("delay").is_none(), "{plan:#}");
    let mut all = Vec::new();
    walk(&plan, &mut all);
}

fn pause(start: f64, ms: f64, transaction: Option<&str>, waited: bool) -> Value {
    let mut event = json!({"type": "pause", "ms": ms, "waited": waited, "startMs": start, "flowId": "shop", "flowName": "Shop"});
    if let Some(id) = transaction {
        event["transactionId"] = json!(id);
    }
    event
}

#[test]
fn the_flows_pauses_between_transactions_become_the_pauses_of_the_http_flow() {
    let events = vec![
        request(
            "GET",
            "http://shop.test/a",
            0.0,
            10.0,
            inside("t1", "Home", 0.0),
        ),
        transaction("t1", "Home", 0.0, 20.0, None),
        pause(20.0, 5000.0, None, false),
        request(
            "GET",
            "http://shop.test/b",
            30.0,
            40.0,
            inside("t2", "Search", 25.0),
        ),
        pause(40.0, 2000.0, Some("t2"), false),
        request(
            "GET",
            "http://shop.test/c",
            45.0,
            50.0,
            inside("t2", "Search", 25.0),
        ),
        transaction("t2", "Search", 25.0, 30.0, None),
    ];
    let root = validation::har(&events, None).unwrap();
    assert_eq!(root["log"]["_breaktest"]["thinkTime"], true);
    let notes = root["log"]["_breaktest"]["notes"].to_string();
    assert!(
        notes.contains("1 pause(s) inside transactions were not taken over"),
        "{notes}"
    );
    let parsed = har::from_root(&root).unwrap();
    assert!(har::analyze(&parsed).recorded_think_time);
    let converted = har::convert(&parsed, &options());
    // From the end of /a (10ms) to /b, 5s later than it was sent: 5020ms, spread by 50%.
    assert_eq!(
        transactions(&converted.plan)[1]["delay"],
        json!({"random": {"min": "2510ms", "max": "7530ms"}})
    );
    assert!(
        !converted
            .notes
            .iter()
            .any(|n| n.contains("skips `vu.sleep`")),
        "{:?}",
        converted.notes
    );

    // A validation with think time on waited: its gaps are the pauses already.
    let waited = vec![
        request(
            "GET",
            "http://shop.test/a",
            0.0,
            10.0,
            inside("t1", "Home", 0.0),
        ),
        pause(20.0, 5000.0, None, true),
        request(
            "GET",
            "http://shop.test/b",
            5030.0,
            5040.0,
            inside("t2", "Search", 5025.0),
        ),
    ];
    let root = validation::har(&waited, None).unwrap();
    assert_eq!(root["log"]["_breaktest"]["thinkTime"], true);
    let entries = root["log"]["entries"].as_array().unwrap();
    assert_eq!(entries[1]["startedDateTime"], "2026-11-28T16:01:13.030Z");
}

#[test]
fn a_pause_holds_when_the_browsers_clock_puts_the_next_request_before_it() {
    // The request's start is on the browser's clock, half a millisecond before the pause on
    // the engine's; its transaction started after the pause, so it is after it too.
    let events = vec![
        request(
            "GET",
            "http://shop.test/a",
            0.0,
            10.0,
            inside("t1", "Home", 0.0),
        ),
        transaction("t1", "Home", 0.0, 20.0, None),
        pause(20.0, 5000.0, None, false),
        request(
            "GET",
            "http://shop.test/b",
            19.5,
            40.0,
            inside("t2", "Search", 21.0),
        ),
        transaction("t2", "Search", 21.0, 30.0, None),
    ];
    let root = validation::har(&events, None).unwrap();
    let converted = har::convert(&har::from_root(&root).unwrap(), &options());
    // From the end of /a (10ms) to /b at 19.5ms, 5s later: 5010ms (rounded), spread by 50%.
    assert_eq!(
        transactions(&converted.plan)[1]["delay"],
        json!({"random": {"min": "2505ms", "max": "7515ms"}})
    );
}

#[test]
fn a_validation_without_pauses_carries_no_think_time() {
    let root = validation::har(&events(), None).unwrap();
    assert_eq!(root["log"]["_breaktest"]["thinkTime"], false);
    let parsed = har::from_root(&root).unwrap();
    assert!(!har::analyze(&parsed).recorded_think_time);
}

fn frame(start: f64, direction: &str, data: &str, more: Value) -> Value {
    merged(
        json!({"type": "webSocketFrame", "requestId": "p1:ws", "direction": direction, "opcode": 1, "data": data, "size": data.len(), "startMs": start, "flowId": "shop", "flowName": "Shop"}),
        more,
    )
}

/// A chat page: a socket across two transactions with a message sent between them, and
/// cookies its script sets, changes and leaves to the server.
fn chat_events() -> Vec<Value> {
    let t1 = |start| inside("t1", "Chat", start);
    let t2 = inside("t2", "Send", 2000.0);
    let cookie = |name: &str, http_only: bool| json!({"name": name, "domain": "shop.test", "path": "/", "httpOnly": http_only, "secure": false, "session": true});
    use base64::Engine;
    let binary = base64::engine::general_purpose::STANDARD.encode([0u8, 1, 2, 255]);
    vec![
        json!({"type": "inputs", "source": "secret", "name": "password", "value": SECRET, "startMs": 1.0, "flowId": "shop", "flowName": "Shop"}),
        request(
            "GET",
            "http://shop.test/chat",
            0.0,
            50.0,
            merged(
                t1(0.0),
                json!({
            "resourceType": "document",
            "requestHeaders": "GET http://shop.test/chat\nAccept: text/html\nCookie: consent=yes",
            "cookies": [cookie("consent", false)],
            "responseHeaders": "HTTP/1.1 200 OK\nContent-Type: text/html\nSet-Cookie: sid=abc123; HttpOnly\ntheme=dark; Path=/",
            "responseBody": "<html></html>"}),
            ),
        ),
        request(
            "GET",
            "ws://shop.test/socket",
            60.0,
            70.0,
            merged(
                t1(0.0),
                json!({
            "resourceType": "websocket", "status": 101, "requestId": "p1:ws",
            "requestHeaders": "GET ws://shop.test/socket\nUpgrade: websocket\nConnection: Upgrade\nSec-WebSocket-Key: abc\nSec-WebSocket-Version: 13\nCookie: consent=yes; sid=abc123",
            "responseHeaders": "HTTP/1.1 101 Switching Protocols\nUpgrade: websocket"}),
            ),
        ),
        frame(80.0, "sent", "hello", json!({"transactionId": "t1"})),
        frame(85.0, "received", "welcome", json!({"transactionId": "t1"})),
        frame(
            90.0,
            "sent",
            &binary,
            json!({"opcode": 2, "transactionId": "t1"}),
        ),
        request(
            "GET",
            "http://shop.test/api/a",
            100.0,
            120.0,
            merged(
                t1(0.0),
                json!({
            "requestHeaders": "GET http://shop.test/api/a\nCookie: consent=yes; pref=a; sid=abc123; theme=dark",
            "cookies": [cookie("consent", false), cookie("pref", false), cookie("sid", true), cookie("theme", false)]}),
            ),
        ),
        transaction("t1", "Chat", 0.0, 200.0, None),
        frame(1500.0, "sent", "ping", json!({})),
        request(
            "POST",
            "http://shop.test/api/msg",
            2010.0,
            2050.0,
            merged(
                t2.clone(),
                json!({
            "requestHeaders": format!("POST http://shop.test/api/msg\nContent-Type: text/plain\nCookie: consent=yes; pref=b; token={SECRET}; sid=abc123; theme=dark"),
            "cookies": [cookie("consent", false), cookie("pref", false), cookie("token", false), cookie("sid", true), cookie("theme", false)],
            "requestBody": "hi"}),
            ),
        ),
        frame(
            2100.0,
            "sent",
            &format!("auth {SECRET}"),
            json!({"transactionId": "t2"}),
        ),
        frame(
            2150.0,
            "received",
            "a long reply, cut",
            json!({"transactionId": "t2", "truncated": true}),
        ),
        json!({"type": "webSocketFrame", "requestId": "p1:ws", "dropped": true, "startMs": 2200.0, "flowId": "shop", "flowName": "Shop"}),
        json!({"type": "webSocketClosed", "requestId": "p1:ws", "startMs": 2300.0, "transactionId": "t2", "flowId": "shop", "flowName": "Shop"}),
        transaction("t2", "Send", 2000.0, 400.0, None),
    ]
}

#[test]
fn a_socket_and_the_cookies_of_the_pages_script_are_taken_over() {
    let root = validation::har(&chat_events(), None).unwrap();
    assert!(!root.to_string().contains(SECRET), "{root:#}");
    let entries = root["log"]["entries"].as_array().unwrap();
    let socket = entries
        .iter()
        .find(|e| e["response"]["status"] == 101)
        .unwrap();
    let messages = socket["_webSocketMessages"].as_array().unwrap();
    assert_eq!(messages.len(), 7, "{messages:#?}");
    assert_eq!(socket["_webSocketMessagesTruncated"], true);
    assert_eq!(messages[0]["type"], "send");
    assert_eq!(
        messages[0]["_breaktest"],
        json!({"transactionId": "t1", "transactionName": "Chat"})
    );
    assert_eq!(messages[1]["type"], "receive");
    assert_eq!(
        messages[3]["_breaktest"],
        json!({"transactionId": "t1", "transactionName": "Chat", "outside": true})
    );
    assert_eq!(messages[4]["data"], format!("auth {}raw__", token(&root)));
    assert_eq!(messages[6]["opcode"], 8);
    let set = |path: &str| {
        entries
            .iter()
            .find(|e| e["request"]["url"].as_str().unwrap().ends_with(path))
            .unwrap()["_breaktest"]["setCookies"]
            .clone()
    };
    assert_eq!(
        set("/chat"),
        json!([{"name": "consent", "value": "yes", "domain": "shop.test", "path": "/"}])
    );
    assert_eq!(
        set("/api/a"),
        json!([{"name": "pref", "value": "a", "domain": "shop.test", "path": "/"}])
    );
    assert_eq!(
        set("/api/msg"),
        json!([
            {"name": "pref", "value": "b", "domain": "shop.test", "path": "/"},
            {"name": "token", "value": format!("{}raw__", token(&root)), "domain": "shop.test", "path": "/"},
        ])
    );
    assert_eq!(set("/socket"), Value::Null, "nothing new on the handshake");

    let dir = bt_test_support::TestDir::new("import-validation-chat");
    let config = dir.join("breaktest.config.ts");
    std::fs::write(
        &config,
        r#"import { defineProject } from "breaktest";

export default defineProject({
    name: "Chat",
    secrets: ["password"],
    profiles: { local: { default: true, http: { baseUrl: "http://shop.test" } } },
    tests: {},
});
"#,
    )
    .unwrap();
    let har_file = dir.join("chat.har");
    std::fs::write(&har_file, root.to_string()).unwrap();
    let imported = bt_import::har_project::import(&har_file, &config, "chat", options()).unwrap();
    let module = std::fs::read_to_string(&imported.path).unwrap();
    println!("{module}");
    let comment = "// Set by the page's script in the browser, not by a response.";
    assert_eq!(module.matches(comment).count(), 3, "{module}");
    let (chat, send) = module.split_once("vu.transaction(\"Send\"").unwrap();
    for code in [
        "cookies.set({ name: \"consent\", value: \"yes\", domain: \"shop.test\", path: \"/\" });",
        "cookies.set({ name: \"pref\", value: \"a\", domain: \"shop.test\", path: \"/\" });",
        "await vu.wsConnect({",
        "payload: \"hello\"",
        "payload: new Uint8Array([0,1,2,255])",
        "// Captured outside a transaction: the browser sent the following requests after \"Chat\" ended.",
        "payload: \"ping\"",
    ] {
        assert!(chat.contains(code), "{code} in {chat}");
    }
    for code in [
        "cookies.set({ name: \"pref\", value: \"b\", domain: \"shop.test\", path: \"/\" });",
        "cookies.set({ name: \"token\", value: vu.secret(\"password\"), domain: \"shop.test\", path: \"/\" });",
        "payload: \"auth \" + vu.secret(\"password\")",
        "await vu.wsClose({",
    ] {
        assert!(send.contains(code), "{code} in {send}");
    }
    assert!(
        !module.contains("name: \"sid\"") && !module.contains("name: \"theme\""),
        "{module}"
    );
    // The comment comes before the cookies, the cookies before the request that needs them.
    let at = |code: &str| module.find(code).unwrap_or_else(|| panic!("{code}"));
    assert!(
        at(comment) < at("name: \"consent\"") && at("name: \"consent\"") < at("vu.get(\"/chat\"")
    );
    let notes = imported.notes.join("\n");
    assert!(
        notes.contains(
            "2 cookie(s) the page's script set are set with their recorded values: consent, pref"
        ),
        "{notes}"
    );
    assert!(
        notes.contains("incomplete recorded message trail"),
        "{notes}"
    );

    // Every message is in the recorded store, sent and received; no secret anywhere.
    let store: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("recorded/socket.json")).unwrap())
            .unwrap();
    assert_eq!(
        store["webSocketMessages"].as_array().unwrap().len(),
        7,
        "{store:#}"
    );
    fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            if entry.path().is_dir() {
                files(&entry.path(), out)
            } else {
                out.push(entry.path())
            }
        }
    }
    let mut all = Vec::new();
    files(&dir, &mut all);
    for file in all {
        let text = String::from_utf8_lossy(&std::fs::read(&file).unwrap()).into_owned();
        assert!(!text.contains(SECRET), "{}", file.display());
    }
    bt_plan::typescript::prepare(&config).unwrap_or_else(|e| panic!("{e:?}"));
}

fn received(id: &str, start: f64, name: &str, event_id: &str, data: &str, more: Value) -> Value {
    merged(
        json!({"type": "serverSentEvent", "requestId": id, "eventName": name, "eventId": event_id, "data": data, "size": data.len(), "startMs": start, "flowId": "shop", "flowName": "Shop"}),
        more,
    )
}

/// A page with two event streams, an EventSource's and a fetch's, whose records ended at their
/// response, and the events they received after, across two transactions.
fn stream_events() -> Vec<Value> {
    let t1 = inside("t1", "Open", 0.0);
    let t2 = inside("t2", "Watch", 1000.0);
    let stream = |kind: &str, id: &str| {
        json!({
            "resourceType": kind, "requestId": id,
            "requestHeaders": "GET http://shop.test/events\nAccept: text/event-stream",
            "responseHeaders": "HTTP/1.1 200 OK\nContent-Type: text/event-stream; charset=utf-8\nCache-Control: no-cache",
            "responseBody": null,
            "responseBodyUnavailable": "an event stream: its body is its server-sent events, shown as they arrived"})
    };
    vec![
        json!({"type": "inputs", "source": "secret", "name": "password", "value": SECRET, "startMs": 1.0, "flowId": "shop", "flowName": "Shop"}),
        request(
            "GET",
            "http://shop.test/",
            0.0,
            40.0,
            merged(
                t1.clone(),
                json!({"resourceType": "document", "responseHeaders": "HTTP/1.1 200 OK\nContent-Type: text/html", "responseBody": "<html></html>"}),
            ),
        ),
        request(
            "GET",
            "http://shop.test/events",
            50.0,
            55.0,
            merged(t1.clone(), stream("eventsource", "p1:es")),
        ),
        request(
            "POST",
            "http://shop.test/feed",
            60.0,
            64.0,
            merged(t1.clone(), stream("fetch", "p1:feed")),
        ),
        received(
            "p1:es",
            70.0,
            "price",
            "1",
            "10",
            json!({"transactionId": "t1"}),
        ),
        received(
            "p1:feed",
            80.0,
            "message",
            "",
            &format!("token {SECRET}"),
            json!({"transactionId": "t1"}),
        ),
        transaction("t1", "Open", 0.0, 200.0, None),
        request(
            "GET",
            "http://shop.test/api/watch",
            1000.0,
            1020.0,
            t2.clone(),
        ),
        received(
            "p1:es",
            1100.0,
            "price",
            "2",
            "11 €\nsecond line",
            json!({"transactionId": "t2", "truncated": true}),
        ),
        json!({"type": "serverSentEvent", "requestId": "p1:es", "dropped": true, "startMs": 1150.0, "transactionId": "t2", "flowId": "shop", "flowName": "Shop"}),
        transaction("t2", "Watch", 1000.0, 300.0, None),
    ]
}

#[test]
fn event_streams_and_their_events_become_sse_steps() {
    let root = validation::har(&stream_events(), None).unwrap();
    assert!(!root.to_string().contains(SECRET), "{root:#}");
    let entries = root["log"]["entries"].as_array().unwrap();
    let entry = |path: &str| {
        entries
            .iter()
            .find(|e| e["request"]["url"].as_str().unwrap().ends_with(path))
            .unwrap()
    };
    let source = entry("/events");
    assert_eq!(source["_resourceType"], "eventsource");
    assert_eq!(
        source["response"]["content"]["mimeType"],
        "text/event-stream; charset=utf-8"
    );
    let events = source["_serverSentEvents"].as_array().unwrap();
    assert_eq!(
        events
            .iter()
            .map(|e| (
                e["event"].as_str().unwrap(),
                e["id"].as_str().unwrap(),
                e["data"].as_str().unwrap()
            ))
            .collect::<Vec<_>>(),
        [("price", "1", "10"), ("price", "2", "11 €\nsecond line")]
    );
    // In epoch seconds, on the clock of the entries.
    let started = |e: &Value| e["startedDateTime"].as_str().unwrap().to_owned();
    assert!(started(source).ends_with(".050Z"), "{}", started(source));
    let first = events[0]["time"].as_f64().unwrap();
    assert!(
        ((first - events[1]["time"].as_f64().unwrap()).abs() - 1.03).abs() < 1e-6,
        "{events:#?}"
    );
    assert_eq!(source["_serverSentEventsTruncated"], true);
    let feed = entry("/feed");
    assert_eq!(feed["_resourceType"], "fetch");
    assert_eq!(
        feed["_serverSentEvents"][0]["data"],
        format!("token {}raw__", token(&root))
    );
    assert!(feed.get("_serverSentEventsTruncated").is_none());
    assert!(entry("/api/watch").get("_serverSentEvents").is_none());

    // The import connects to each stream and waits for its events by name, each in the
    // transaction it arrived in.
    let converted = har::convert(&har::from_root(&root).unwrap(), &options());
    let plan = converted.plan.to_string();
    assert_eq!(plan.matches("vu.sseConnect(").count(), 2, "{plan}");
    assert_eq!(plan.matches("vu.sseReceive(").count(), 3, "{plan}");
    let steps = transactions(&converted.plan);
    // The streams close after the last transaction.
    let names: Vec<&str> = steps.iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(names, ["Open", "Watch"]);
    let (open, watch) = (steps[0].to_string(), steps[1].to_string());
    assert_eq!(open.matches("vu.sseReceive(").count(), 2, "{open}");
    assert!(
        watch.contains("vu.sseReceive(") && !watch.contains("vu.sseConnect("),
        "{watch}"
    );
    assert_eq!(plan.matches("vu.sseClose(").count(), 2, "{plan}");
    assert!(
        converted
            .notes
            .iter()
            .any(|n| n.contains("incomplete recorded event trail")),
        "{:?}",
        converted.notes
    );
}

/// A stream "Open" connects to, and the events it receives during "Wait", a transaction that
/// sends no request of its own: one named after the secret, one the browser reported after
/// "Wait" ended (no transaction), one past the transactions.
fn waiting_stream_events() -> Vec<Value> {
    let open = inside("t1", "Open", 0.0);
    vec![
        json!({"type": "inputs", "source": "secret", "name": "password", "value": SECRET, "startMs": 1.0, "flowId": "shop", "flowName": "Shop"}),
        request(
            "GET",
            "http://shop.test/",
            0.0,
            40.0,
            merged(open.clone(), json!({"resourceType": "document"})),
        ),
        request(
            "GET",
            "http://shop.test/events",
            50.0,
            55.0,
            merged(
                open,
                json!({"resourceType": "eventsource", "requestId": "p1:es",
                    "responseHeaders": "HTTP/1.1 200 OK\nContent-Type: text/event-stream", "responseBody": null}),
            ),
        ),
        transaction("t1", "Open", 0.0, 100.0, None),
        received(
            "p1:es",
            1100.0,
            "ready",
            "1",
            "go",
            json!({"transactionId": "t2"}),
        ),
        received(
            "p1:es",
            1200.0,
            &format!("user-{SECRET}"),
            "2",
            "hello",
            json!({"transactionId": "t2"}),
        ),
        received("p1:es", 1250.0, "tick", "2", "x", json!({})),
        transaction("t2", "Wait", 1000.0, 300.0, None),
        received("p1:es", 2000.0, "late", "3", "bye", json!({})),
    ]
}

#[test]
fn an_sse_event_is_waited_for_in_the_transaction_it_arrived_in() {
    let root = validation::har(&waiting_stream_events(), None).unwrap();
    let source = root["log"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["_resourceType"] == "eventsource")
        .unwrap();
    let markers: Vec<&Value> = source["_serverSentEvents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| &e["_breaktest"])
        .collect();
    assert_eq!(
        markers,
        [
            &json!({"transactionId": "t2", "transactionName": "Wait"}),
            &json!({"transactionId": "t2", "transactionName": "Wait"}),
            // Reported late, but it arrived while "Wait" ran.
            &json!({"transactionId": "t2", "transactionName": "Wait"}),
            &json!({"transactionId": "t2", "transactionName": "Wait", "outside": true}),
        ]
    );
    // "Wait" sent no request: without the markers its events went to "Open", the transaction
    // of the last request before them.
    let converted = har::convert(&har::from_root(&root).unwrap(), &options());
    let steps = transactions(&converted.plan);
    let names: Vec<&str> = steps.iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(names, ["Open", "Wait"], "{}", converted.plan);
    let (open, wait) = (steps[0].to_string(), steps[1].to_string());
    assert!(
        open.contains("vu.sseConnect(") && !open.contains("vu.sseReceive("),
        "{open}"
    );
    assert_eq!(wait.matches("vu.sseReceive(").count(), 4, "{wait}");
}

#[test]
fn a_secret_in_an_sse_event_name_is_neither_in_the_har_nor_in_the_flow() {
    let events = waiting_stream_events();
    let root = validation::har(&events, None).unwrap();
    assert!(!root.to_string().contains(SECRET), "{root:#}");
    let names: Vec<String> = root["log"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|e| {
            e["_serverSentEvents"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .map(|e| e["event"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names[1], format!("user-{}raw__", token(&root)));
    // The flow waits for it by the name the secret makes.
    let (module, _) = import_module("sse-secret", &events);
    assert!(
        module.contains(r#"match: { "eventName": "user-" + vu.secret("password") }"#),
        "{module}"
    );
}

#[test]
fn without_the_cookie_list_the_cookie_header_says_what_was_sent() {
    let events = vec![
        request(
            "GET",
            "http://shop.test/a",
            0.0,
            10.0,
            json!({"requestHeaders": "GET http://shop.test/a\nCookie: seen=1", "responseHeaders": "HTTP/1.1 200 OK\nSet-Cookie: sid=x1"}),
        ),
        request(
            "GET",
            "http://shop.test/b",
            20.0,
            30.0,
            json!({"requestHeaders": "GET http://shop.test/b\nCookie: seen=1; sid=x1"}),
        ),
    ];
    let root = validation::har(&events, None).unwrap();
    let entries = root["log"]["entries"].as_array().unwrap();
    assert_eq!(
        entries[0]["_breaktest"]["setCookies"],
        json!([{"name": "seen", "value": "1", "domain": "shop.test", "path": "/"}])
    );
    assert!(entries[1].get("_breaktest").is_none(), "{:#}", entries[1]);
}

/// The token base of the first secret of a validation HAR: its tokens are this, the kind and `__`.
fn token(root: &Value) -> String {
    let base = root["log"]["_breaktest"]["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["source"] == "secret")
        .unwrap()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(base.starts_with("__bt_") && base.ends_with('_'), "{base}");
    base
}

fn secret_input(name: &str, value: &str) -> Value {
    json!({"type": "inputs", "source": "secret", "name": name, "value": value, "startMs": 0.0, "flowId": "shop", "flowName": "Shop"})
}

/// The flow module of `events` imported into a project that declares the secret `password`,
/// the project loading afterwards, and the import's notes.
fn import_module(name: &str, events: &[Value]) -> (String, Vec<String>) {
    let dir = bt_test_support::TestDir::new(&format!("import-validation-{name}"));
    let config = dir.join("breaktest.config.ts");
    std::fs::write(
        &config,
        r#"import { defineProject } from "breaktest";

export default defineProject({
    name: "Shop",
    secrets: ["password"],
    profiles: { local: { default: true, http: { baseUrl: "http://shop.test" }, variables: { username: "jdoe" } } },
    tests: {},
});
"#,
    )
    .unwrap();
    let har_file = dir.join("validation.har");
    let root = validation::har(events, None).unwrap();
    std::fs::write(&har_file, root.to_string()).unwrap();
    let imported = bt_import::har_project::import(&har_file, &config, "http", options()).unwrap();
    let module = std::fs::read_to_string(&imported.path).unwrap();
    let has_secret = root["log"]["_breaktest"]["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["source"] == "secret");
    if has_secret {
        let base = token(&root);
        assert!(!module.contains(&base), "a token in {module}");
        for file in all_files(&dir) {
            let text = String::from_utf8_lossy(&std::fs::read(&file).unwrap()).into_owned();
            for event in events.iter().filter(|e| e["source"] == "secret") {
                let value = event["value"].as_str().unwrap();
                assert!(!text.contains(value), "{value} in {}", file.display());
            }
        }
    }
    let project =
        bt_plan::typescript::prepare(&config).unwrap_or_else(|e| panic!("{e:?}\n{module}"));
    // An imported request is named where its address changes: `bt check` has nothing to say.
    let unnamed = project.unnamed_requests();
    assert!(unnamed.is_empty(), "{unnamed:?}\n{module}");
    (module, imported.notes)
}

/// Every text of a JSON value.
fn texts(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(s) => out.push(s.clone()),
        Value::Array(items) => items.iter().for_each(|i| texts(i, out)),
        Value::Object(map) => map.values().for_each(|v| texts(v, out)),
        _ => {}
    }
}

fn percent_decode(text: &str, plus: bool) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(byte) = text
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(if plus && bytes[i] == b'+' {
                b' '
            } else {
                bytes[i]
            });
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `text` percent-encoded, keeping ASCII letters, digits and `keep`, with `space` for a space.
fn encode(text: &str, keep: &str, space: &str, lower: bool) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || keep.as_bytes().contains(&b) {
                (b as char).to_string()
            } else if b == b' ' {
                space.to_owned()
            } else if lower {
                format!("%{b:02x}")
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

#[test]
fn provenance_and_comments_never_break_out_of_their_line() {
    let flow = json!({"flowId": "shop", "flowName": "Shop\nexport const x = 1;\u{2028}y\u{7}"});
    let named = |more: Value| merged(merged(more, flow.clone()), json!({}));
    let events = vec![
        request("GET", "http://shop.test/early", 0.0, 5.0, named(json!({}))),
        request(
            "GET",
            "http://shop.test/a",
            20.0,
            30.0,
            named(inside("t1", "T\nalert(1)\u{2029}z", 10.0)),
        ),
        merged(
            transaction("t1", "T\nalert(1)\u{2029}z", 10.0, 30.0, None),
            flow.clone(),
        ),
    ];
    let (module, _) = import_module("comments", &events);
    assert!(
        module.starts_with(
            "// Imported from a browser validation of flow Shop export const x = 1; y.\n"
        ),
        "{module}"
    );
    for line in module.lines() {
        let line = line.trim_start();
        assert!(
            !line.starts_with("export const x") && !line.starts_with("alert(1)"),
            "{module}"
        );
        if line.starts_with("//") {
            assert!(
                !line.contains(['\u{2028}', '\u{2029}', '\u{7}']),
                "{line:?}"
            );
        }
    }
    assert!(module.contains("// Captured outside a transaction: the browser sent the following requests before \"T alert(1) z\" started."), "{module}");
}

#[test]
fn a_short_secret_is_replaced_also_inside_other_text() {
    let events = vec![
        secret_input("password", "1234"),
        request(
            "GET",
            "http://shop.test/acct1234",
            0.0,
            10.0,
            json!({"requestHeaders": "GET http://shop.test/acct1234\nX-Acct: acct1234x"}),
        ),
    ];
    let root = validation::har(&events, None).unwrap();
    let mut all = Vec::new();
    texts(&root, &mut all);
    assert!(all.iter().all(|t| !t.contains("1234")), "{root:#}");
    assert!(
        root["log"]["_breaktest"]["notes"]
            .to_string()
            .contains("are very short"),
        "{root:#}"
    );
    let (module, _) = import_module("short-secret", &events);
    assert!(module.contains("vu.secret(\"password\")"), "{module}");
}

#[test]
fn a_secret_is_found_in_urls_and_forms_however_the_browser_encoded_it() {
    let secret = "a~b!c'd(e)f*g h+i&j=k%l\u{e9}";
    let query = encode(secret, "*-._", "+", false); // URLSearchParams
    let form = encode(secret, "-_.!~*'()", "%20", true); // encodeURIComponent, lower-case hex
    let path = encode(secret, "-._~!'()*", "%20", false); // a path segment
    let events = vec![
        secret_input("password", secret),
        request(
            "GET",
            &format!("http://shop.test/q?p={query}&x=1"),
            0.0,
            10.0,
            json!({}),
        ),
        request(
            "POST",
            "http://shop.test/form",
            20.0,
            30.0,
            json!({
            "requestHeaders": "POST http://shop.test/form\nContent-Type: application/x-www-form-urlencoded",
            "requestBody": format!("user=jdoe&password={form}")}),
        ),
        request(
            "GET",
            &format!("http://shop.test/p/{path}/end"),
            40.0,
            50.0,
            json!({}),
        ),
    ];
    let root = validation::har(&events, None).unwrap();
    let mut all = Vec::new();
    texts(&root, &mut all);
    for text in &all {
        for plus in [false, true] {
            assert!(!percent_decode(text, plus).contains(secret), "{text}");
        }
    }
    assert!(
        root.to_string()
            .contains(&format!("p/{}url__/end", token(&root))),
        "{root:#}"
    );
    assert!(
        root.to_string()
            .contains(&format!("password={}url-", token(&root))),
        "{root:#}"
    );
}

#[test]
fn basic_credentials_are_scrubbed_in_any_case_and_read_in_the_flow() {
    use base64::Engine;
    let engine = base64::engine::general_purpose::STANDARD;
    let basic = engine.encode(format!("alice:{SECRET}"));
    let token = engine.encode(format!("{{\"pw\":\"{SECRET}\"}}"));
    let events = vec![
        secret_input("password", SECRET),
        request(
            "GET",
            "http://shop.test/a",
            0.0,
            10.0,
            json!({"requestHeaders": format!(
            "GET http://shop.test/a\nauthorization: basic {basic}\nProxy-Authorization: BASIC\t{basic}\nX-Blob: {token}")}),
        ),
    ];
    let root = validation::har(&events, None).unwrap();
    let text = root.to_string();
    assert!(
        !text.contains(&basic) && !text.contains(&token) && !text.contains(SECRET),
        "{text}"
    );
    let plan = har::convert(&har::from_root(&root).unwrap(), &options()).plan;
    let request = &transactions(&plan)[0]["steps"][0]["request"];
    assert_eq!(
        request["headers"]["authorization"], "basic ${base64('alice:${__bt_secret.password}')}",
        "{request:#}"
    );
    let (module, _) = import_module("basic", &events);
    assert!(
        module.contains("`basic ${btoa(`alice:${vu.secret(\"password\")}`)}`"),
        "{module}"
    );
}

#[test]
fn a_secret_only_a_socket_sends_is_read_with_vu_secret() {
    let events = vec![
        secret_input("password", SECRET),
        request(
            "GET",
            "ws://shop.test/socket",
            0.0,
            10.0,
            json!({"resourceType": "websocket", "status": 101, "requestId": "p1:ws",
            "responseHeaders": "HTTP/1.1 101 Switching Protocols"}),
        ),
        frame(20.0, "sent", &format!("login {SECRET}"), json!({})),
    ];
    let (module, notes) = import_module("socket-secret", &events);
    assert!(
        module.contains("payload: \"login \" + vu.secret(\"password\")"),
        "{module}"
    );
    assert!(!notes.iter().any(|n| n.contains("TODO")), "{notes:?}");
}

#[test]
fn socket_connections_read_secrets_and_variables_in_their_url_and_headers() {
    let events = vec![
        secret_input("password", SECRET),
        json!({"type": "inputs", "source": "variables", "values": {"username": "jdoe"}, "startMs": 0.0, "flowId": "shop", "flowName": "Shop"}),
        request(
            "GET",
            &format!(
                "ws://shop.test/socket?key={}&u=jdoe",
                encode(SECRET, "-._~", "%20", false)
            ),
            0.0,
            10.0,
            json!({
            "resourceType": "websocket", "status": 101, "requestId": "p1:ws",
            "requestHeaders": format!("GET ws://shop.test/socket\nX-Key: {SECRET}\nX-User: jdoe"),
            "responseHeaders": "HTTP/1.1 101 Switching Protocols"}),
        ),
        frame(20.0, "sent", "hello jdoe", json!({})),
    ];
    let (module, _) = import_module("socket-connect", &events);
    let connect = module
        .lines()
        .find(|l| l.contains("vu.wsConnect("))
        .unwrap();
    assert!(
        connect.contains(
            "\"ws://shop.test/socket?key=\" + encodeURIComponent(vu.secret(\"password\")) + \"&u=\" + vu.vars.username"
        ),
        "{connect}"
    );
    assert!(
        connect.contains("\"X-Key\": vu.secret(\"password\")")
            && connect.contains("\"X-User\": vu.vars.username"),
        "{connect}"
    );
    assert!(
        module.contains("payload: \"hello \" + vu.vars.username"),
        "{module}"
    );
}

#[test]
fn a_second_row_of_the_same_file_read_in_one_transaction_is_read_where_it_was() {
    let read = |start: f64, user: &str| json!({"type": "inputs", "source": "data", "file": "data/users.csv", "options": {}, "values": {"user": user}, "startMs": start, "transactionId": "t1", "flowId": "shop", "flowName": "Shop"});
    let events = vec![
        read(10.0, "alice01"),
        request(
            "GET",
            "http://shop.test/a?u=alice01",
            20.0,
            25.0,
            inside("t1", "Both", 5.0),
        ),
        read(30.0, "bob0002"),
        request(
            "GET",
            "http://shop.test/b?u=bob0002",
            40.0,
            45.0,
            inside("t1", "Both", 5.0),
        ),
        transaction("t1", "Both", 5.0, 50.0, None),
    ];
    let plan = har::convert(
        &har::from_root(&validation::har(&events, None).unwrap()).unwrap(),
        &options(),
    )
    .plan;
    let steps = &transactions(&plan)[0]["steps"];
    assert_eq!(
        shape(steps),
        json!(["csv data/users.csv", "/a", "csv data/users.csv", "/b"]),
        "{steps:#}"
    );
    assert_eq!(steps[1]["request"]["query"], json!({"u": "${user}"}));
    assert_eq!(steps[3]["request"]["query"], json!({"u": "${user}"}));
}

#[test]
fn a_secret_inside_other_text_is_read_in_the_request() {
    let events = vec![
        secret_input("password", SECRET),
        request(
            "GET",
            "http://shop.test/a",
            0.0,
            10.0,
            json!({"requestHeaders": format!("GET http://shop.test/a\nX-Sig: v1{SECRET}z")}),
        ),
    ];
    let plan = har::convert(
        &har::from_root(&validation::har(&events, None).unwrap()).unwrap(),
        &options(),
    )
    .plan;
    assert_eq!(
        transactions(&plan)[0]["steps"][0]["request"]["headers"]["x-sig"],
        "v1${__bt_secret.password}z"
    );
    let (module, _) = import_module("inside-text", &events);
    assert!(
        module.contains("`v1${vu.secret(\"password\")}z`"),
        "{module}"
    );
}

fn all_files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        if entry.path().is_dir() {
            out.extend(all_files(&entry.path()));
        } else {
            out.push(entry.path());
        }
    }
    out
}

#[test]
fn captured_placeholders_neither_hide_a_secret_nor_become_one() {
    let events = vec![
        secret_input("password", SECRET),
        request(
            "POST",
            "http://shop.test/a",
            0.0,
            10.0,
            json!({
            "requestHeaders": format!("POST http://shop.test/a\nContent-Type: text/plain\nX-A: __bt_secret_password {SECRET}"),
            "requestBody": format!("__bt_secret_password__ then {SECRET}")}),
        ),
    ];
    let root = validation::har(&events, None).unwrap();
    assert!(!root.to_string().contains(SECRET), "{root:#}");
    let plan = har::convert(&har::from_root(&root).unwrap(), &options()).plan;
    let request = &transactions(&plan)[0]["steps"][0]["request"];
    assert_eq!(
        request["headers"]["x-a"],
        "__bt_secret_password ${__bt_secret.password}"
    );
    assert_eq!(
        request["body"],
        "__bt_secret_password__ then ${__bt_secret.password}"
    );
}

#[test]
fn binding_names_markers_and_structure_are_never_scrubbed() {
    let flow = json!({"flowId": "shop", "flowName": "Shopping"});
    let events = vec![
        merged(secret_input("a", "secret"), flow.clone()),
        merged(secret_input("b", "data"), flow.clone()),
        merged(secret_input("password", "password"), flow.clone()),
        merged(secret_input("verb", "GET"), flow.clone()),
        merged(secret_input("kind", "text"), flow.clone()),
        merged(secret_input("part", "Shop"), flow.clone()),
        merged(
            json!({"type": "inputs", "source": "data", "file": "data/x.csv", "options": {}, "values": {"col": "password"}, "startMs": 1.0, "transactionId": "t1"}),
            flow.clone(),
        ),
        merged(
            request(
                "GET",
                "http://shop.test/api?q=data",
                5.0,
                10.0,
                merged(
                    inside("t1", "Shop text", 0.0),
                    json!({
            "requestHeaders": "GET http://shop.test/api?q=data\nX-Note: secret password GET",
            "responseHeaders": "HTTP/1.1 200 OK\nContent-Type: text/plain",
            "responseBody": "Shop data"}),
                ),
            ),
            flow.clone(),
        ),
        merged(
            transaction("t1", "Shop text", 0.0, 20.0, None),
            flow.clone(),
        ),
    ];
    let root = validation::har(&events, None).unwrap();
    let log = &root["log"];
    // Names are captured text: the secret `Shop` is named in them, never written.
    assert_eq!(log["_breaktest"]["flowName"], "{secret part}ping");
    assert_eq!(log["_breaktest"]["source"], "validation");
    let inputs = log["_breaktest"]["inputs"].as_array().unwrap();
    let names: Vec<&str> = inputs
        .iter()
        .filter(|i| i["source"] == "secret")
        .map(|i| i["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["a", "b", "password", "verb", "kind", "part"]);
    let data = inputs.iter().find(|i| i["source"] == "data").unwrap();
    assert_eq!(data["file"], "{secret b}/x.csv");
    assert!(
        data["values"]["col"].as_str().unwrap().starts_with("__bt_"),
        "{data}"
    );
    let entry = &log["entries"][0];
    assert_eq!(entry["request"]["method"], "GET");
    assert_eq!(entry["_resourceType"], "fetch");
    assert_eq!(
        entry["_breaktest"]["transactionName"],
        "{secret part} {secret kind}"
    );
    assert_eq!(entry["request"]["headers"][0]["name"], "X-Note");
    let note = entry["request"]["headers"][0]["value"].as_str().unwrap();
    for word in ["secret", "password", "GET"] {
        assert!(!note.contains(word), "{note}");
    }
    let parsed = har::from_root(&root).unwrap();
    let secrets = har::analyze(&parsed)
        .inputs
        .iter()
        .filter(|i| i.source == "secret")
        .count();
    assert_eq!(secrets, 6);
}

#[test]
fn an_encoded_secret_is_encoded_again_where_it_was() {
    let secret = "a/b&c=d e";
    let events = vec![
        secret_input("password", secret),
        request(
            "GET",
            "http://shop.test/files/a%2Fb%26c%3Dd%20e/x",
            0.0,
            10.0,
            json!({}),
        ),
        request(
            "POST",
            "http://shop.test/q?k=a%2Fb%26c%3Dd+e",
            20.0,
            30.0,
            json!({
            "requestHeaders": "POST http://shop.test/q?k=a%2Fb%26c%3Dd+e\nContent-Type: application/x-www-form-urlencoded",
            "requestBody": "k=a%2Fb%26c%3Dd%20e&k=2"}),
        ),
        request(
            "GET",
            "http://shop.test/t?k=a%2Fb%26c%3Dd+e",
            40.0,
            50.0,
            json!({}),
        ),
    ];
    let plan = har::convert(
        &har::from_root(&validation::har(&events, None).unwrap()).unwrap(),
        &options(),
    )
    .plan;
    let steps = &transactions(&plan)[0]["steps"];
    assert_eq!(
        steps[0]["request"]["path"],
        "/files/${__bt_secret_url.password}/x"
    );
    // Space as `+`: the secret's kind says how it was spelled.
    assert!(
        steps[1]["request"]["path"]
            .as_str()
            .unwrap()
            .starts_with("/q?k=${__bt_secret_url-"),
        "{steps:#}"
    );
    assert_eq!(
        steps[1]["request"]["body"],
        "k=${__bt_secret_url.password}&k=2"
    );
    // A query table is encoded when it is sent: the secret as it is.
    assert_eq!(
        steps[2]["request"]["query"],
        json!({"k": "${__bt_secret.password}"})
    );
    let (module, _) = import_module("encoded-again", &events);
    assert!(
        module.contains("`/files/${encodeURIComponent(vu.secret(\"password\"))}/x`"),
        "{module}"
    );
    assert!(
        module.contains(
            "`/q?k=${encodeURIComponent(vu.secret(\"password\")).replace(/%20/g, \"+\")}`"
        ),
        "{module}"
    );
    assert!(
        module.contains("query: { k: vu.secret(\"password\") }"),
        "{module}"
    );
}

#[test]
fn a_secret_only_in_the_binary_bytes_of_a_frame_is_read() {
    use base64::Engine;
    let mut bytes = vec![0xffu8, 0xfe];
    bytes.extend_from_slice(SECRET.as_bytes());
    bytes.push(0);
    let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let events = vec![
        secret_input("password", SECRET),
        request(
            "GET",
            "ws://shop.test/socket",
            0.0,
            10.0,
            json!({"resourceType": "websocket", "status": 101, "requestId": "p1:ws",
            "responseHeaders": "HTTP/1.1 101 Switching Protocols"}),
        ),
        frame(20.0, "sent", &data, json!({"opcode": 2})),
    ];
    let (module, _) = import_module("binary-frame", &events);
    assert!(
        module.contains("payload: Uint8Array.from([...[255,254], ...new TextEncoder().encode(vu.secret(\"password\")), ...[0]])"),
        "{module}"
    );
}

#[test]
fn basic_credentials_with_template_punctuation_are_rebuilt() {
    use base64::Engine;
    let secret = "pa:ss'$1";
    let basic =
        base64::engine::general_purpose::STANDARD.encode(format!("o'brien,(x)${{y}}\\:{secret}"));
    let events = vec![
        secret_input("password", secret),
        request(
            "GET",
            "http://shop.test/a",
            0.0,
            10.0,
            json!({"requestHeaders": format!("GET http://shop.test/a\nAuthorization: Basic {basic}")}),
        ),
    ];
    let plan = har::convert(
        &har::from_root(&validation::har(&events, None).unwrap()).unwrap(),
        &options(),
    )
    .plan;
    let header = transactions(&plan)[0]["steps"][0]["request"]["headers"]["authorization"].clone();
    assert_eq!(
        header,
        "Basic ${base64('o\\'brien,(x)$${y}\\\\:${__bt_secret.password}')}"
    );
    let (module, _) = import_module("basic-punctuation", &events);
    let line = module
        .lines()
        .find(|l| l.contains("authorization"))
        .unwrap();
    assert!(
        line.contains("btoa(`o'brien,(x)\\${y}\\\\:${vu.secret(\"password\")}`)"),
        "{line}"
    );
}

#[test]
fn every_encoding_the_scrubber_replaces_comes_back_encoded_or_marked() {
    use base64::Engine;
    let engine = base64::engine::general_purpose::STANDARD;
    let secret = "p@ss \"w&rd\"";
    let json_escaped = "p@ss \\\"w&rd\\\"";
    let html = "p@ss &quot;w&amp;rd&quot;";
    let mut binary = vec![0xffu8];
    binary.extend_from_slice(secret.as_bytes());
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "raw in a header",
            json!({"requestHeaders": format!("GET http://shop.test/1\nX-Raw: {secret}")}),
            "\"x-raw\": vu.secret(\"password\")",
        ),
        (
            "percent-encoded in a path",
            json!({"url": "http://shop.test/2/p%40ss%20%22w%26rd%22"}),
            "encodeURIComponent(vu.secret(\"password\"))",
        ),
        (
            "form-encoded in a kept query",
            json!({"method": "POST", "url": "http://shop.test/3?k=p%40ss+%22w%26rd%22", "requestBody": "x"}),
            "encodeURIComponent(vu.secret(\"password\")).replace(/%20/g, \"+\")",
        ),
        (
            "JSON-escaped in a text body",
            json!({"method": "POST", "requestHeaders": "POST http://shop.test/4\nContent-Type: text/plain", "requestBody": format!("{{\"pw\":\"{json_escaped}\",\"n\":1.0}}")}),
            "JSON.stringify(vu.secret(\"password\")).slice(1, -1)",
        ),
        (
            "JSON-escaped in a JSON body",
            json!({"method": "POST", "requestHeaders": "POST http://shop.test/5\nContent-Type: application/json", "requestBody": format!("{{\"pw\":\"{json_escaped}\"}}")}),
            "json: { pw: vu.secret(\"password\") }",
        ),
        (
            "HTML-escaped in a body",
            json!({"method": "POST", "requestHeaders": "POST http://shop.test/6\nContent-Type: text/html", "requestBody": format!("<p>{html}</p>")}),
            ".replace(/&/g, \"&amp;\")",
        ),
        (
            "Basic credentials",
            json!({"requestHeaders": format!("GET http://shop.test/7\nAuthorization: Basic {}", engine.encode(format!("u:{secret}")))}),
            "`Basic ${btoa(`u:${vu.secret(\"password\")}`)}`",
        ),
        (
            "a base64 header",
            json!({"requestHeaders": format!("GET http://shop.test/8\nX-Blob: {}", engine.encode(format!("pw={secret}")))}),
            "\"x-blob\": btoa(`pw=${vu.secret(\"password\")}`)",
        ),
        (
            "a binary body",
            json!({"method": "POST", "requestHeaders": "POST http://shop.test/9\nContent-Type: application/octet-stream", "requestBodyBase64": engine.encode(&binary)}),
            "// TODO(bt import): this request's body holds the secret `password`",
        ),
    ];
    let mut events = vec![secret_input("password", secret)];
    for (number, (_, more, _)) in cases.iter().enumerate() {
        let method = more["method"].as_str().unwrap_or("GET");
        let url = more["url"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or(format!("http://shop.test/{}", number + 1));
        let start = number as f64 * 20.0;
        events.push(request(method, &url, start, start + 10.0, more.clone()));
    }
    // Messages a socket sent, as text (percent-encoded) and as bytes.
    events.push(request("GET", "ws://shop.test/socket", 300.0, 310.0, json!({"resourceType": "websocket", "status": 101, "requestId": "p1:ws", "responseHeaders": "HTTP/1.1 101 Switching Protocols"})));
    events.push(frame(320.0, "sent", "k=p%40ss%20%22w%26rd%22", json!({})));
    events.push(frame(
        330.0,
        "sent",
        &engine.encode(&binary),
        json!({"opcode": 2}),
    ));
    let (module, notes) = import_module("every-encoding", &events);
    for (what, _, expected) in &cases {
        assert!(module.contains(expected), "{what}: {expected} in {module}");
    }
    assert!(
        module.contains("payload: \"k=\" + encodeURIComponent(vu.secret(\"password\"))"),
        "{module}"
    );
    assert!(
        module.contains("...new TextEncoder().encode(vu.secret(\"password\"))"),
        "{module}"
    );
    assert!(
        notes.iter().any(|n| n.contains("inside a binary body")),
        "{notes:?}"
    );
}

#[test]
fn a_secret_without_its_value_is_not_converted() {
    let events = vec![
        json!({"type": "inputs", "source": "secret", "name": "password", "startMs": 0.0, "flowId": "shop", "flowName": "Shop"}),
        request("GET", "http://shop.test/a", 0.0, 10.0, json!({})),
    ];
    let error = validation::har(&events, None).unwrap_err().to_string();
    assert!(
        error.contains("`password`") && error.contains("Studio"),
        "{error}"
    );
}

const SEGMENT: &str = "https://cdn03.tv.example/bpk-token/1ah@1t4ouzzl01rgh1av2hvs333it14uxdno1blzvaba/dash/combined/2/161228022047873/audio-stream-1-161627778288129.m4s";

#[test]
fn media_segments_share_one_readable_name() {
    let second = SEGMENT.replace("161627778288129", "161627778290000");
    let events = vec![
        request("GET", "http://shop.test/home", 0.0, 10.0, json!({})),
        request("GET", SEGMENT, 20.0, 30.0, json!({})),
        request("GET", &second, 40.0, 50.0, json!({})),
        // The base: its host has the most requests.
        request("GET", "http://shop.test/about", 60.0, 70.0, json!({})),
        request("GET", "http://shop.test/contact", 80.0, 90.0, json!({})),
    ];
    // Through the HAR conversion.
    let plan = har::convert(
        &har::from_root(&validation::har(&events, None).unwrap()).unwrap(),
        &options(),
    )
    .plan;
    let steps = &transactions(&plan)[0]["steps"];
    let expected = "/bpk-token/{token}/dash/combined/2/{id}/audio-stream-1-{id}.m4s";
    assert!(
        steps[0]["request"].get("name").is_none(),
        "a static path keeps no name: {steps:#}"
    );
    assert_eq!(steps[1]["request"]["name"], expected);
    assert_eq!(steps[2]["request"]["name"], expected);
    // And as the TypeScript of a project, which `bt check` does not warn about.
    let (module, _) = import_module("media-names", &events);
    assert_eq!(
        module.matches(&format!("name: \"{expected}\"")).count(),
        2,
        "{module}"
    );
}

#[test]
fn a_path_two_hosts_share_names_the_other_host() {
    let events = vec![
        request(
            "GET",
            "http://shop.test/assets/logo.png",
            0.0,
            10.0,
            json!({}),
        ),
        request("GET", "http://shop.test/home", 12.0, 14.0, json!({})),
        request(
            "GET",
            "https://cdn.example/assets/logo.png",
            20.0,
            30.0,
            json!({}),
        ),
        request("GET", "https://cdn.example/", 40.0, 50.0, json!({})),
        request(
            "GET",
            "https://img.example/only/here.png",
            60.0,
            70.0,
            json!({}),
        ),
    ];
    let plan = har::convert(
        &har::from_root(&validation::har(&events, None).unwrap()).unwrap(),
        &options(),
    )
    .plan;
    let mut names = Vec::new();
    for step in transactions(&plan)[0]["steps"].as_array().unwrap() {
        let request = step
            .get("request")
            .or_else(|| step["parallel"]["steps"][0].get("request"))
            .unwrap();
        names.push(request.get("name").cloned().unwrap_or(Value::Null));
    }
    assert_eq!(
        names,
        [
            Value::Null,
            Value::Null,
            json!("cdn.example /assets/logo.png"),
            json!("cdn.example"),
            json!("/only/here.png")
        ],
        "{plan:#}"
    );
}

fn listed(name: &str, path: &str) -> Value {
    json!({"name": name, "domain": "shop.test", "path": path, "httpOnly": false, "secure": false, "session": true})
}

/// A request that sends the cookies `pairs` (name, value, path) with Chromium's list of them.
fn sending(url: &str, start: f64, pairs: &[(&str, &str, &str)], more: Value) -> Value {
    let header = pairs
        .iter()
        .map(|(n, v, _)| format!("{n}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    request(
        "GET",
        url,
        start,
        start + 5.0,
        merged(
            json!({
                "requestHeaders": format!("GET {url}\nCookie: {header}"),
                "cookies": pairs.iter().map(|(n, _, p)| listed(n, p)).collect::<Vec<_>>(),
            }),
            more,
        ),
    )
}

#[test]
fn a_cookie_the_pages_script_removes_is_removed_before_the_request_that_no_longer_sends_it() {
    let events = vec![
        sending(
            "http://shop.test/a",
            0.0,
            &[("consent", "yes", "/"), ("panel", "1", "/admin")],
            json!({}),
        ),
        sending(
            "http://shop.test/b",
            10.0,
            &[("consent", "yes", "/")],
            json!({
            "responseHeaders": "HTTP/1.1 200 OK\nSet-Cookie: srv=1; Path=/"}),
        ),
        sending(
            "http://shop.test/c",
            20.0,
            &[("consent", "yes", "/"), ("srv", "1", "/")],
            json!({
            "responseHeaders": "HTTP/1.1 200 OK\nSet-Cookie: srv=; Max-Age=0; Path=/"}),
        ),
        // No `consent` any more: the page's script removed it. `srv` the server removed, and
        // `panel` (path /admin) does not go to /d.
        sending("http://shop.test/d", 30.0, &[], json!({})),
        sending("http://shop.test/e", 40.0, &[], json!({})),
        // Set again later: set again.
        sending(
            "http://shop.test/f",
            50.0,
            &[("consent", "no", "/")],
            json!({}),
        ),
    ];
    let root = validation::har(&events, None).unwrap();
    let entries = root["log"]["entries"].as_array().unwrap();
    let set = |i: usize| entries[i]["_breaktest"]["setCookies"].clone();
    assert_eq!(
        set(0),
        json!([{"name": "consent", "value": "yes", "domain": "shop.test", "path": "/"}, {"name": "panel", "value": "1", "domain": "shop.test", "path": "/admin"}])
    );
    assert_eq!(set(1), Value::Null);
    assert_eq!(set(2), Value::Null, "srv came from the server");
    assert_eq!(
        set(3),
        json!([{"name": "consent", "domain": "shop.test", "path": "/", "removed": true}])
    );
    assert_eq!(set(4), Value::Null);
    assert_eq!(
        set(5),
        json!([{"name": "consent", "value": "no", "domain": "shop.test", "path": "/"}])
    );
    let (module, _) = import_module("cookie-removal", &events);
    let removal = "// Removed by the page's script in the browser.\n        cookies.delete({ name: \"consent\", domain: \"shop.test\", path: \"/\" });\n        await vu.get(\"/d\"";
    assert!(module.contains(removal), "{module}");
    assert_eq!(module.matches("cookies.delete(").count(), 1, "{module}");
}

#[test]
fn names_that_hold_a_secret_are_written_naming_it() {
    let flow = json!({"flowId": "shop", "flowName": format!("Shop as {SECRET}")});
    let events = vec![
        merged(secret_input("password", SECRET), flow.clone()),
        merged(
            request("GET", "http://shop.test/early", 0.0, 5.0, json!({})),
            flow.clone(),
        ),
        merged(
            request(
                "GET",
                "http://shop.test/a",
                20.0,
                30.0,
                merged(
                    inside("t1", &format!("Login {SECRET}"), 10.0),
                    json!({"name": format!("GET a {SECRET}"), "requestBodyTruncated": true}),
                ),
            ),
            flow.clone(),
        ),
        merged(
            transaction("t1", &format!("Login {SECRET}"), 10.0, 30.0, None),
            flow.clone(),
        ),
        merged(
            request("GET", "http://shop.test/b", 40.0, 50.0, json!({})),
            flow.clone(),
        ),
        merged(
            request(
                "GET",
                "http://shop.test/x",
                60.0,
                61.0,
                json!({"ok": false, "status": 0, "error": format!("net::ERR {SECRET}"), "name": format!("GET x {SECRET}")}),
            ),
            flow.clone(),
        ),
    ];
    let root = validation::har(&events, None).unwrap();
    assert!(!root.to_string().contains(SECRET), "{root:#}");
    assert_eq!(
        root["log"]["_breaktest"]["flowName"],
        "Shop as {secret password}"
    );
    let notes = root["log"]["_breaktest"]["notes"].to_string();
    assert!(notes.contains("held a secret"), "{notes}");
    let (module, _) = import_module("secret-names", &events);
    assert!(
        module.starts_with(
            "// Imported from a browser validation of flow Shop as {secret password}."
        ),
        "{module}"
    );
    assert!(
        module.contains("vu.transaction(\"Login {secret password}\""),
        "{module}"
    );
    assert!(
        module.contains("before \"Login {secret password}\" started"),
        "{module}"
    );
    assert!(
        module.contains("after \"Login {secret password}\" ended"),
        "{module}"
    );
}

/// The secret `secret` sent in each spelling, as the HTTP flow writes it: each expression,
/// whether it is one of the fixed ones, and the import's notes.
fn replay_spellings(secret: &str, spellings: &[&str]) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut events = vec![secret_input("password", secret)];
    for (number, spelling) in spellings.iter().enumerate() {
        let start = number as f64 * 20.0;
        events.push(request(
            "POST",
            &format!("http://shop.test/{number}"),
            start,
            start + 10.0,
            json!({
            "requestHeaders": format!("POST http://shop.test/{number}\nContent-Type: text/plain"),
            "requestBody": format!("<{spelling}>")}),
        ));
    }
    let root = validation::har(&events, None).unwrap();
    assert!(!root.to_string().contains(secret), "{root:#}");
    let notes: Vec<String> = root["log"]["_breaktest"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_str().unwrap().to_owned())
        .collect();
    let plan = har::convert(&har::from_root(&root).unwrap(), &options()).plan;
    let fixed: Vec<String> = std::iter::once("raw")
        .chain(bt_codegen::SECRET_KINDS.iter().map(|(k, _)| *k))
        .map(|kind| {
            bt_codegen::secret_expression(&bt_codegen::secret_variable(kind, "password")).unwrap()
        })
        .collect();
    let mut expressions = Vec::new();
    for (number, step) in transactions(&plan)[0]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let body = step["request"]["body"]
            .as_str()
            .unwrap_or_else(|| panic!("{step:#}"));
        let variable = body
            .strip_prefix("<${")
            .and_then(|b| b.strip_suffix("}>"))
            .unwrap_or_else(|| panic!("{}: {body}", spellings[number]));
        let expression = bt_codegen::secret_expression(variable).unwrap();
        // A fixed function of the secret: nothing of the recording in it.
        assert!(fixed.contains(&expression), "{expression}");
        expressions.push(expression);
    }
    let script = format!(
        "const vu = {{ secret: () => {} }}; process.stdout.write(JSON.stringify([{}]));",
        serde_json::to_string(secret).unwrap(),
        expressions.join(", ")
    );
    let output = std::process::Command::new("node")
        .arg("-e")
        .arg(&script)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    (
        serde_json::from_slice(&output.stdout).unwrap(),
        expressions,
        notes,
    )
}

#[test]
fn every_spelling_of_an_encoded_secret_comes_back_as_it_was_recorded() {
    let secret = "a'b\"c&d<e f/g";
    let spellings = [
        "a'b%22c%26d%3Ce%20f%2Fg",   // encodeURIComponent
        "a'b%22c%26d%3ce%20f%2fg",   // the same, lower-case hex
        "a'b%22c%26d%3Ce+f%2Fg",     // `+` for a space
        "a%27b%22c%26d%3Ce+f%2Fg",   // URLSearchParams
        "a%27b%22c%26d%3ce+f%2fg",   // URLSearchParams, lower-case hex
        "a%27b%22c%26d%3Ce%20f%2Fg", // RFC 3986
        "a'b%22c&d%3Ce%20f/g",       // encodeURI
        "a'b\\\"c&d<e f/g",          // JSON.stringify
        "a'b\\\"c&d<e f\\/g",        // JSON with `\/`
        "\\u0061\\u0027\\u0062\\u0022\\u0063\\u0026\\u0064\\u003c\\u0065\\u0020\\u0066\\u002f\\u0067", // every character
        "a'b&quot;c&amp;d&lt;e f/g",      // HTML
        "a&#39;b&quot;c&amp;d&lt;e f/g",  // `'` as `&#39;`
        "a&#x27;b&quot;c&amp;d&lt;e f/g", // as `&#x27;`
        "a&apos;b&quot;c&amp;d&lt;e f/g", // as `&apos;`
        "a'b&#34;c&amp;d&lt;e f/g",       // `"` as `&#34;`
        "a&#39;b&#34;c&amp;d&lt;e f/g",   // both
    ];
    let (replayed, _, notes) = replay_spellings(secret, &spellings);
    assert_eq!(replayed, spellings);
    assert!(
        !notes.iter().any(|n| n.contains("not reproduced")),
        "{notes:?}"
    );
    // Non-ASCII as `\u` escapes, lower- and upper-case.
    let (replayed, _, _) = replay_spellings("é/€", &["\\u00e9/\\u20ac", "\\u00E9\\/\\u20AC"]);
    assert_eq!(replayed, ["\\u00e9/\\u20ac", "\\u00E9\\/\\u20AC"]);
}

#[test]
fn a_spelling_no_kind_reproduces_is_sent_in_the_standard_encoding_and_reported() {
    let secret = "a'b\"c&d<e f/g aa";
    let spellings = [
        "a\\u0027b\\\"c\\u0026d\\u003ce f/g aa", // HTML-safe JSON: not in the set
        "a'b%22c%26d%3Ce%20f%2Fg%20%61a",        // one character escaped otherwise
    ];
    let (replayed, _, notes) = replay_spellings(secret, &spellings);
    assert_eq!(
        replayed,
        ["a'b\\\"c&d<e f/g aa", "a'b%22c%26d%3Ce%20f%2Fg%20aa"]
    );
    assert!(
        notes.iter().any(|n| n == "2 occurrence(s) of secret `password` were sent in a spelling that is not reproduced: sent in the standard encoding"),
        "{notes:?}"
    );
}

#[test]
fn text_inside_binary_data_is_scrubbed_however_it_is_encoded() {
    use base64::Engine;
    let engine = base64::engine::general_purpose::STANDARD;
    let secret = "p@ss w/rd";
    let mut bytes = vec![0xffu8, 0x00];
    bytes.extend_from_slice(b"pw=p%40ss%20w%2Frd&j={\"pw\":\"p@ss w\\/rd\"}");
    bytes.extend_from_slice(&[0xfe, 0x01]);
    let data = engine.encode(&bytes);
    let events = vec![
        secret_input("password", secret),
        request(
            "POST",
            "http://shop.test/upload",
            0.0,
            10.0,
            json!({
            "requestHeaders": "POST http://shop.test/upload\nContent-Type: application/octet-stream",
            "requestBodyBase64": data}),
        ),
        request(
            "GET",
            "ws://shop.test/socket",
            20.0,
            30.0,
            json!({"resourceType": "websocket", "status": 101, "requestId": "p1:ws",
            "responseHeaders": "HTTP/1.1 101 Switching Protocols"}),
        ),
        frame(40.0, "sent", &data, json!({"opcode": 2})),
    ];
    let root = validation::har(&events, None).unwrap();
    let mut decoded = Vec::new();
    let entries = root["log"]["entries"].as_array().unwrap();
    decoded.push(
        engine
            .decode(entries[0]["request"]["postData"]["text"].as_str().unwrap())
            .unwrap(),
    );
    decoded.push(
        engine
            .decode(
                entries[1]["_webSocketMessages"][0]["data"]
                    .as_str()
                    .unwrap(),
            )
            .unwrap(),
    );
    for bytes in decoded {
        let text = String::from_utf8_lossy(&bytes).into_owned();
        assert!(!text.contains("p%40ss") && !text.contains("p@ss"), "{text}");
        // The other bytes stay as they were.
        assert_eq!((bytes[0], bytes[1]), (0xff, 0x00));
        assert_eq!(&bytes[bytes.len() - 2..], &[0xfe, 0x01]);
    }
    let (module, notes) = import_module("binary-text", &events);
    assert!(
        module.contains("...new TextEncoder().encode(encodeURIComponent(vu.secret(\"password\")))"),
        "{module}"
    );
    assert!(module.contains("...new TextEncoder().encode(JSON.stringify(vu.secret(\"password\")).slice(1, -1).replace(/\\//g, \"\\\\/\"))"), "{module}");
    assert!(
        notes.iter().any(|n| n.contains("inside a binary body")),
        "{notes:?}"
    );
}

#[test]
fn a_har_of_an_earlier_import_still_reads_its_secret_kinds() {
    // As 7ad11ebb wrote it: a `form` token in a query kept in the path, and one in a query
    // table.
    let base = "__bt_0123456789_1_";
    let entry = |method: &str, url: &str, second: u32| {
        json!({
            "startedDateTime": format!("2026-11-10T10:00:{second:02}.000Z"), "time": 10.0, "serverIPAddress": "10.0.0.1",
            "request": {"method": method, "url": url, "headers": [{"name": "Content-Type", "value": "text/plain"}],
                "postData": if method == "POST" { json!({"mimeType": "text/plain", "text": "x"}) } else { Value::Null }},
            "response": {"status": 200, "headers": [], "content": {"mimeType": "text/plain"}},
        })
    };
    let root = json!({"log": {
        "entries": [
            entry("POST", &format!("http://shop.test/a?k={base}form__"), 0),
            entry("GET", &format!("http://shop.test/b?k={base}form__"), 1),
            entry("GET", &format!("http://shop.test/c/{base}url__/{base}json__/{base}html__"), 2),
        ],
        "_breaktest": {"source": "validation", "flowId": "shop", "flowName": "Shop",
            "inputs": [{"source": "secret", "name": "password", "token": base}], "notes": []},
    }});
    let plan = har::convert(&har::from_root(&root).unwrap(), &options()).plan;
    let steps = &transactions(&plan)[0]["steps"];
    let module = bt_codegen::flow_module(&bt_codegen::ir::decode(&plan).unwrap(), "shop").unwrap();
    assert!(
        module.contains(
            "`/a?k=${encodeURIComponent(vu.secret(\"password\")).replace(/%20/g, \"+\")}`"
        ),
        "{module}"
    );
    assert_eq!(
        steps[1]["request"]["query"],
        json!({"k": "${__bt_secret.password}"})
    );
    assert!(module.contains("encodeURIComponent(vu.secret(\"password\"))}/${JSON.stringify(vu.secret(\"password\")).slice(1, -1)}/${vu.secret(\"password\").replace(/&/g"), "{module}");
    // A plan of then: `${__bt_secret_form.NAME}` reads as it did.
    assert_eq!(
        bt_codegen::secret_expression("__bt_secret_form.password").as_deref(),
        Some("encodeURIComponent(vu.secret(\"password\")).replace(/%20/g, \"+\")")
    );
}

#[test]
fn removing_the_last_cookie_is_seen_from_an_empty_cookie_list() {
    let events = vec![
        sending(
            "http://shop.test/a",
            0.0,
            &[("consent", "yes", "/")],
            json!({}),
        ),
        sending(
            "http://shop.test/b",
            10.0,
            &[],
            json!({"cookiesBlocked": []}),
        ),
    ];
    let root = validation::har(&events, None).unwrap();
    assert_eq!(
        root["log"]["entries"][1]["_breaktest"]["setCookies"],
        json!([{"name": "consent", "domain": "shop.test", "path": "/", "removed": true}])
    );
}

#[test]
fn a_request_with_cookie_steps_starts_its_own_wave() {
    // `/b` starts while `/a` is in flight, after the page set a cookie: `/a` went without it.
    let events = vec![
        sending(
            "http://shop.test/a",
            0.0,
            &[],
            json!({"responseStats": {"totalMs": 50.0, "destination": "127.0.0.1:80"}}),
        ),
        sending(
            "http://shop.test/b",
            10.0,
            &[("consent", "yes", "/")],
            json!({}),
        ),
        sending(
            "http://shop.test/c",
            12.0,
            &[("consent", "yes", "/")],
            json!({}),
        ),
    ];
    let plan = har::convert(
        &har::from_root(&validation::har(&events, None).unwrap()).unwrap(),
        &options(),
    )
    .plan;
    assert_eq!(
        shape(&transactions(&plan)[0]["steps"]),
        json!(["/a", {"Set by the page's script in the browser, not by a response.": [
            {"script": {"inline": "cookies.set({ name: \"consent\", value: \"yes\", domain: \"shop.test\", path: \"/\" });"}}
        ]}, ["/b", "/c"]]),
        "{plan:#}"
    );
}

#[test]
fn a_cookie_withheld_from_a_request_is_not_read_as_removed() {
    let events = vec![
        request(
            "GET",
            "http://shop.test/",
            0.0,
            5.0,
            json!({"resourceType": "document",
            "requestHeaders": "GET http://shop.test/\nCookie: s=1", "cookies": [listed("s", "/")], "cookiesBlocked": []}),
        ),
        // Withheld (SameSite) from this one: Chromium says so.
        sending(
            "http://shop.test/x",
            10.0,
            &[],
            json!({"cookiesBlocked": [{"name": "s", "domain": "shop.test", "path": "/", "reasons": ["SameSiteStrict"]}]}),
        ),
        sending(
            "http://shop.test/y",
            20.0,
            &[("s", "1", "/")],
            json!({"cookiesBlocked": []}),
        ),
        // An older event without the withheld list, to another host than the document's: no
        // removal is inferred.
        sending("http://api.test/1", 30.0, &[("t", "2", "/")], json!({})),
        sending("http://api.test/2", 40.0, &[], json!({})),
    ];
    let root = validation::har(&events, None).unwrap();
    let entries = root["log"]["entries"].as_array().unwrap();
    for (i, entry) in entries.iter().enumerate().skip(1) {
        let steps = entry["_breaktest"]["setCookies"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert!(steps.iter().all(|c| c["removed"] != true), "{i}: {steps:?}");
    }
}

#[test]
fn a_response_expiring_one_path_of_a_cookie_leaves_the_other_tracked() {
    let events = vec![
        sending(
            "http://shop.test/admin/x",
            0.0,
            &[("sid", "a", "/"), ("sid", "b", "/admin")],
            json!({
            "responseHeaders": "HTTP/1.1 200 OK\nSet-Cookie: sid=; Max-Age=0; Path=/admin"}),
        ),
        sending(
            "http://shop.test/admin/y",
            10.0,
            &[],
            json!({"cookiesBlocked": []}),
        ),
    ];
    let root = validation::har(&events, None).unwrap();
    assert_eq!(
        root["log"]["entries"][1]["_breaktest"]["setCookies"],
        json!([{"name": "sid", "domain": "shop.test", "path": "/", "removed": true}])
    );
}

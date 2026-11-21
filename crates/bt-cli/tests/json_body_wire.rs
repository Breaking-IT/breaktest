//! A recorded JSON body that the importer now writes as `json:` sends the same request as the
//! text body it wrote before: the same method, target, headers (the recorded `content-type`
//! included, parameters and vendor types too) and the same body bytes, in the TypeScript the
//! importer writes from its plan data, with a correlated value in the body. The old output is made by importing the same
//! recording with a content type that is not JSON, then naming the real one again.
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};

const TOKEN: &str = "eyJhbGciOi.payload.sig";
type Seen = Arc<Mutex<Vec<(String, BTreeMap<String, String>, Vec<u8>)>>>;

fn server() -> (String, Seen) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let seen: Seen = Arc::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let log = log.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut stream = stream;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let target = line.split(' ').take(2).collect::<Vec<_>>().join(" ");
                    let mut headers = BTreeMap::new();
                    loop {
                        let mut header = String::new();
                        reader.read_line(&mut header).unwrap();
                        let header = header.trim_end();
                        if header.is_empty() {
                            break;
                        }
                        let (name, value) = header.split_once(':').unwrap();
                        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
                    }
                    let length: usize = headers
                        .get("content-length")
                        .map_or(0, |n| n.parse().unwrap());
                    let mut body = vec![0; length];
                    reader.read_exact(&mut body).unwrap();
                    let answer = if target.contains("/oauth/token") {
                        format!(r#"{{"access_token":"{TOKEN}","token_type":"Bearer"}}"#)
                    } else {
                        "ok".into()
                    };
                    log.lock().unwrap().push((target, headers, body));
                    stream.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{answer}", answer.len()).as_bytes()).unwrap();
                }
            });
        }
    });
    (address, seen)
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
    let json = bt_engine::script::evaluate_project(&project.evaluation_script()).unwrap();
    let loaded = project.resolve(&json).unwrap_or_else(|e| panic!("{e:?}"));
    assert!(!loaded.has_errors(), "{file}: {:?}", loaded.diagnostics);
    let options = bt_engine::Options {
        run_details: false,
        test: Some("recorded".into()),
        workers: Some(1),
        insecure: false,
        validate: false,
        quiet: true,
        writer: None,
        events: false,
        csv: None,
        stop: None,
    };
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

    let (address, seen) = server();
    let dir = std::env::temp_dir().join(format!("bt-json-body-wire-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut sent = Vec::new();
    for (file, text) in [("old.ts", old_ts), ("new.ts", new_ts)] {
        seen.lock().unwrap().clear();
        run(&dir, file, &text, &address);
        let mut requests = std::mem::take(&mut *seen.lock().unwrap());
        requests.sort();
        sent.push((file, requests));
    }
    let _ = std::fs::remove_dir_all(&dir);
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

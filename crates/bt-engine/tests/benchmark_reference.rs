//! Offline regression coverage using an invented checkout flow and loopback traffic.
mod common;

use bt_plan::model::HttpVersion;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

const CHECKOUT: &str = r#"
import { defineProject, env, flow } from "breaktest";

export const checkout = flow({ name: "Fixture checkout", state: () => ({ fixtureToken: "", fixtureOrder: "" }) }, async (vu) => {
    await vu.transaction("Browse fixtures", async () => {
        const [session] = await vu.parallel([
            () => vu.request("GET", "/fixture/session", {
                extract: { fixtureToken: { header: "x-fixture-token" } },
                check: { status: 200 },
            }),
            () => vu.request("GET", "/fixture/items"),
        ], { concurrency: 2 });
        vu.state.fixtureToken = session.extracted.fixtureToken;
    });
    await vu.transaction("Submit fixture", async () => {
        const [order] = await vu.parallel([
            () => vu.request("POST", "/fixture/orders", {
                headers: { "x-fixture-token": vu.state.fixtureToken },
                extract: { fixtureOrder: { jsonpath: "$.id" } },
                check: { status: 201 },
            }),
        ], { concurrency: 1 });
        vu.state.fixtureOrder = order.extracted.fixtureOrder;
        await vu.request("GET", `/fixture/orders/${vu.state.fixtureOrder}`);
    });
});
export default defineProject({
    profiles: { local: { default: true, http: {
        baseUrl: "https://checkout.example.test",
        version: env("HTTP_VERSION", "auto") as "auto" | "1.1" | "2" | "3",
    } } },
    tests: { checkout: { duration: "1m", flows: [{ flow: checkout, loops: 1 }] } },
});
"#;

fn load(path: &Path, inputs: &[(&str, &str)]) -> bt_plan::Loaded {
    let project = bt_plan::typescript::prepare(path).unwrap_or_else(|e| panic!("{e:?}"));
    let inputs: BTreeMap<String, String> = inputs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let json = bt_engine::script::evaluate_project(&project.evaluation_script_with_inputs(&inputs))
        .unwrap();
    let loaded = project.resolve(&json).unwrap_or_else(|e| panic!("{e:?}"));
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    loaded
}

#[test]
fn fixture_flow_compiles_with_requests_groups_assertions_and_correlations() {
    let dir = common::temp_dir("synthetic-checkout");
    let path = dir.join("breaktest.config.ts");
    std::fs::write(&path, CHECKOUT).unwrap();
    let program = bt_engine::compile(&load(&path, &[])).unwrap();
    let flow = program.flows.values().next().unwrap();
    let code = &program.scripts[flow.steps.script].code;
    let count = |what: &str| code.matches(what).count();
    assert_eq!(
        [
            count("vu.request("),
            count("vu.transaction("),
            count("vu.parallel("),
            count("check:")
        ],
        [4, 2, 2, 2],
        "requests, transactions, parallel groups, assertions"
    );
    let limits: Vec<_> = code
        .split("concurrency:")
        .skip(1)
        .map(|rest| {
            rest.trim_start()
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .unwrap()
        })
        .collect();
    assert_eq!(limits, ["2", "1"]);
    let extracted = bt_plan::typescript::extractor_names("breaktest.config.ts", code);
    for name in ["fixtureToken", "fixtureOrder"] {
        assert!(
            extracted.iter().any(|(n, _)| n == name),
            "missing extractor {name}: {extracted:?}"
        );
        assert!(
            code.contains(&format!("vu.state.{name} =")),
            "{name} is not kept"
        );
    }
    assert_eq!(extracted.len(), 2, "{extracted:?}");

    assert_eq!(program.http_version, HttpVersion::Auto);
    for (version, expected) in [
        ("1.1", HttpVersion::Http11),
        ("2", HttpVersion::Http2),
        ("3", HttpVersion::Http3),
    ] {
        let program = bt_engine::compile(&load(&path, &[("HTTP_VERSION", version)])).unwrap();
        assert_eq!(program.http_version, expected, "{version}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// A local server that answers every request `200 ok` and keeps the bodies it received.
fn server() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let kept = bodies.clone();
    std::thread::spawn(move || {
        for socket in listener.incoming().flatten() {
            let kept = kept.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(socket.try_clone().unwrap());
                let mut socket = socket;
                loop {
                    let mut length = 0;
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 {
                            return;
                        }
                        if line == "\r\n" {
                            break;
                        }
                        if let Some((name, value)) = line.split_once(':') {
                            if name.eq_ignore_ascii_case("content-length") {
                                length = value.trim().parse().unwrap();
                            }
                        }
                    }
                    let mut body = vec![0; length];
                    reader.read_exact(&mut body).unwrap();
                    kept.lock().unwrap().push(String::from_utf8(body).unwrap());
                    if socket
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                        .is_err()
                    {
                        return;
                    }
                }
            });
        }
    });
    (format!("http://{address}"), bodies)
}

#[test]
fn generated_fixture_numbers_reach_the_wire_body() {
    let (base, bodies) = server();
    let dir = common::temp_dir("fixture-numbers");
    let source = format!(
        r#"import {{ flow, defineProject }} from 'breaktest';
function generateFixtureNumber() {{
  // These synthetic identifiers start with zero and include a Luhn check digit.
  const digits = [0, ...Array.from({{ length: 14 }}, () => Math.floor(Math.random() * 10))];
  const sum = digits.reduce((total, digit, index) => {{
    const value = index % 2 === 0 ? digit * 2 : digit;
    return total + (value > 9 ? value - 9 : value);
  }}, 0);
  return digits.join('') + ((10 - sum % 10) % 10);
}}
export const purchase = flow({{ name: 'fixture order', state: () => ({{ fixtureNumber: '' }}) }}, async (vu) => {{
  const before = vu.state.fixtureNumber;
  vu.state.fixtureNumber = generateFixtureNumber();
  if (vu.state.fixtureNumber === before) throw new Error('fixture number did not change');
  await vu.request('POST', '/fixture/orders', {{
    headers: {{ 'content-type': 'application/json' }},
    body: '{{"fixtureNumber":"' + vu.state.fixtureNumber + '","label":"Synthetic order"}}',
  }});
}});
export default defineProject({{ profiles: {{ local: {{ default: true, http: {{ baseUrl: {base} }} }} }}, tests: {{ test: {{ duration: '1m', flows: [{{ flow: purchase, stages: [{{ users: 4 }}], loops: 25 }}] }} }} }});
"#,
        base = serde_json::to_string(&base).unwrap()
    );
    let path = dir.join("breaktest.config.ts");
    std::fs::write(&path, source).unwrap();
    let summary = common::run(&load(&path, &[]), "test");
    assert_eq!(
        (summary.requests(), summary.errors()),
        (100, 0),
        "{summary}\n{:?}",
        common::reasons(&summary)
    );

    let bodies = bodies.lock().unwrap();
    assert_eq!(bodies.len(), 100);
    let mut numbers = std::collections::HashSet::new();
    for body in bodies.iter() {
        let body: serde_json::Value = serde_json::from_str(body).unwrap();
        let number = body["fixtureNumber"].as_str().unwrap();
        assert_eq!(number.len(), 16);
        assert!(number.starts_with('0'));
        let checksum: u32 = number
            .bytes()
            .rev()
            .enumerate()
            .map(|(i, b)| {
                assert!(b.is_ascii_digit());
                let n = u32::from(b - b'0') * if i % 2 == 1 { 2 } else { 1 };
                if n > 9 { n - 9 } else { n }
            })
            .sum();
        assert_eq!(checksum % 10, 0);
        assert_eq!(body["label"], "Synthetic order");
        numbers.insert(number.to_owned());
    }
    assert!(
        numbers.len() > 90,
        "the generator must generate new test data"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

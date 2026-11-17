//! Offline regression coverage for the TypeScript counterpart of the hand-translated
//! BenchMark_Rust.jmx flow (`examples/benchmark-rust/breaktest.config.ts`).
mod common;

use bt_engine::Program;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

/// The example project, loaded and compiled as `bt` does, with the configuration inputs given.
fn load(inputs: &[(&str, &str)]) -> Program {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/benchmark-rust/breaktest.config.ts");
    let project = bt_plan::typescript::prepare(&path).unwrap_or_else(|e| panic!("{e:?}"));
    let inputs: BTreeMap<String, String> = inputs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let json = bt_engine::script::evaluate_project(&project.evaluation_script_with_inputs(&inputs)).unwrap();
    let loaded = project.resolve(&json).unwrap_or_else(|e| panic!("{e:?}"));
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    bt_engine::compile(&loaded).unwrap_or_else(|e| panic!("{e:?}"))
}

#[test]
fn reference_flow_retains_requests_groups_assertions_and_correlations() {
    let program = load(&[]);
    let flow = &program.flows.get("purchase.ts#default").unwrap_or_else(|| panic!("flows: {:?}", program.flows.keys().collect::<Vec<_>>())).steps;
    // The flow is one script; its calls are counted in the code the engine runs.
    // Independently inventoried from the supplied JMX, including static assets.
    let code = &program.scripts[flow.script].code;
    let count = |what: &str| code.matches(what).count();
    assert_eq!(
        [count("vu.request("), count("vu.transaction("), count("vu.parallel("), count("check:")],
        [97, 11, 20, 11],
        "requests, transactions, parallel groups, assertions"
    );
    // Every parallel group keeps its original limit: 6 for the page's assets, 100 for the rest.
    let limits: Vec<&str> = code.split("concurrency:").skip(1).map(|rest| rest.trim_start().split(|c: char| !c.is_ascii_digit()).next().unwrap()).collect();
    assert_eq!(limits.len(), 20, "{limits:?}");
    assert!(limits.iter().all(|l| ["6", "100"].contains(l)), "{limits:?}");
    // The correlations: what is extracted, and kept for later requests.
    let extracted = bt_plan::typescript::extractor_names("purchase.ts", code);
    for name in ["sap_csrf_token", "sap_csrf_token_2", "sap_csrf_token_3", "sap_csrf_token_4", "json_token", "orderNumber"] {
        assert!(extracted.iter().any(|(n, _)| n == name), "missing extractor {name}: {extracted:?}");
        assert!(code.contains(&format!("vu.state[\"{name}\"] =")), "{name} is not kept");
    }
    assert_eq!(extracted.len(), 6, "{extracted:?}");
    // The protocol variants are the `HTTP_VERSION` input.
    for (version, expected) in [("auto", bt_plan::model::HttpVersion::Auto), ("1.1", bt_plan::model::HttpVersion::Http11), ("2", bt_plan::model::HttpVersion::Http2), ("3", bt_plan::model::HttpVersion::Http3)] {
        assert_eq!(load(&[("HTTP_VERSION", version)]).http_version, expected, "{version}");
    }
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
                    if socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").is_err() {
                        return;
                    }
                }
            });
        }
    });
    (format!("http://{address}"), bodies)
}

#[test]
fn card_generator_puts_valid_luhn_numbers_in_the_wire_body() {
    // The example's generator, called as the purchase flow calls it: before the payment
    // request, whose body is built from the user's state.
    let (base, bodies) = server();
    let dir = common::temp_dir("benchmark-card");
    std::fs::create_dir_all(dir.join("typescript")).unwrap();
    std::fs::write(dir.join("typescript/card.ts"), include_str!("../../../examples/benchmark-rust/typescript/card.ts")).unwrap();
    let source = format!(
        r#"import {{ flow, defineProject }} from 'breaktest';
import {{ generateCard }} from './typescript/card';
export const purchase = flow<Record<string, string | undefined>>({{ name: 'purchase', state: () => ({{ creditCardNumber: '' }}) }}, async (vu) => {{
  const before = vu.state['creditCardNumber'];
  Object.assign(vu.state, generateCard());
  if (vu.state['creditCardNumber'] === before) throw new Error('the card number did not change');
  await vu.request('POST', '/api/payments', {{
    headers: {{ 'content-type': 'application/json' }},
    body: '{{"cardName":"Perf Tester","cardNumber":"' + String(vu.state['creditCardNumber'] ?? '') + '","expiry":"12/30","cvc":"123"}}',
  }});
}});
export default defineProject({{ profiles: {{ local: {{ default: true, http: {{ baseUrl: {base} }} }} }}, tests: {{ test: {{ duration: '1m', flows: [{{ flow: purchase, stages: [{{ users: 4 }}], loops: 25 }}] }} }} }});
"#,
        base = serde_json::to_string(&base).unwrap()
    );
    let path = dir.join("breaktest.config.ts");
    std::fs::write(&path, source).unwrap();
    let project = bt_plan::typescript::prepare(&path).unwrap_or_else(|e| panic!("{e:?}"));
    let json = bt_engine::script::evaluate_project(&project.evaluation_script()).unwrap();
    let loaded = project.resolve(&json).unwrap_or_else(|e| panic!("{e:?}"));
    let summary = common::run(&loaded, "test");
    assert_eq!((summary.requests(), summary.errors()), (100, 0), "{summary}\n{:?}", common::reasons(&summary));

    let bodies = bodies.lock().unwrap();
    assert_eq!(bodies.len(), 100);
    let mut numbers = std::collections::HashSet::new();
    for body in bodies.iter() {
        let body: serde_json::Value = serde_json::from_str(body).unwrap();
        let number = body["cardNumber"].as_str().unwrap();
        assert_eq!(number.len(), 16);
        assert!(number.starts_with('4'));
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
        // The generated expiry and CVV are not sent: the reference sends the recorded ones.
        assert_eq!(body["expiry"], "12/30");
        assert_eq!(body["cvc"], "123");
        numbers.insert(number.to_owned());
    }
    assert!(numbers.len() > 90, "the generator must generate new test data");
    std::fs::remove_dir_all(dir).unwrap();
}

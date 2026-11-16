//! Offline regression coverage for the hand-translated BenchMark_Rust.jmx flow.
use bt_engine::program::{Node, Program};
use std::path::Path;

fn load(name: &str) -> Program {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/benchmark-rust")
        .join(name);
    let loaded = bt_plan::check(&path);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    bt_engine::compile(&loaded).unwrap_or_else(|e| panic!("{e:?}"))
}

#[test]
fn reference_flow_retains_requests_groups_assertions_and_correlations() {
    let program = load("benchmark.yaml");
    // Independently inventoried from the supplied JMX, including static assets.
    fn count(nodes: &[Node], totals: &mut [usize; 5]) {
        for node in nodes {
            match node {
                Node::Request(r) => {
                    totals[0] += 1;
                    totals[3] += r.checks.len();
                    totals[4] += r.extract.len();
                }
                Node::Transaction { steps, .. } => {
                    totals[1] += 1;
                    count(steps, totals);
                }
                Node::Parallel { steps, max } => {
                    assert!([6, 100].contains(max));
                    totals[2] += 1;
                    count(steps, totals);
                }
                Node::Think(_) => {}
                _ => panic!("unexpected step in reference flow"),
            }
        }
    }
    let mut totals = [0; 5];
    count(&program.flows["purchase"].steps, &mut totals);
    assert_eq!(totals, [97, 11, 20, 11, 6]);
    for name in [
        "sap_csrf_token",
        "sap_csrf_token_2",
        "sap_csrf_token_3",
        "sap_csrf_token_4",
        "json_token",
        "orderNumber",
    ] {
        assert!(program.slots.contains_key(name), "missing {name}");
    }
    for (file, expected) in [
        ("http1.yaml", bt_plan::model::HttpVersion::Http11),
        ("http2.yaml", bt_plan::model::HttpVersion::Http2),
        ("http3.yaml", bt_plan::model::HttpVersion::Http3),
    ] {
        assert_eq!(load(file).http_version, expected);
    }
}

#[test]
fn card_preprocessor_updates_the_wire_body_with_valid_luhn_numbers() {
    use bt_engine::{
        http::Prepared,
        script::{Call, Engine, Kind, Source},
    };
    use std::{cell::RefCell, collections::HashMap};
    let sources = [Source {
        name: "card.js".into(),
        code: include_str!("../../../examples/benchmark-rust/scripts/card.js").into(),
        kind: Kind::Body,
    }];
    let mut engine = Engine::new(&sources, &bt_engine::script::Runtime::new(".", std::time::Duration::from_secs(5))).unwrap();
    let slots = HashMap::new();
    let vars = RefCell::new(Vec::new());
    let extra = RefCell::new(HashMap::new());
    let mut numbers = std::collections::HashSet::new();
    for user in 1..=100 {
        let request = RefCell::new(Prepared {
            header_names: Default::default(), route: None, response_timeout: std::time::Duration::from_secs(60), queued: std::cell::Cell::new(std::time::Duration::ZERO),
            method: http::Method::POST,
            url: "https://example.test/api/payments".parse().unwrap(),
            headers: Vec::new(),
            body: bytes::Bytes::from_static(
                br#"{"cardNumber":"${creditCardNumber}","expiry":"12/30","cvc":"123"}"#,
            ),
            keep_alive: true,
            connect_timeout: None,
            version: None,
            credentials: None,
        });
        engine
            .run(
                0,
                &Call {
                    params: None,
                    vars: &vars,
                    extra: &extra,
                    slots: &slots,
                    request: Some(&request),
                    response: None,
                    user,
                    iteration: 0,
                    verbose: false,
                    client: None,
                    result: None,
                    state: None,
                },
            )
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&request.borrow().body).unwrap();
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
        assert_eq!(extra.borrow()["creditCardNumber"], number);
        assert_eq!(body["expiry"], "12/30");
        assert_eq!(body["cvc"], "123");
        numbers.insert(number.to_owned());
    }
    assert!(
        numbers.len() > 90,
        "the preprocessor must generate new test data"
    );
}

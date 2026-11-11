//! Runs real plans against the example shop server.

#[path = "../examples/shop_server.rs"]
mod shop_server;

use bt_engine::metrics::Kind;
use bt_engine::{Options, Summary};
use std::path::PathBuf;
use std::sync::Arc;

/// Starts the shop server on a free port and returns its base URL.
fn server() -> String {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(listener.local_addr().unwrap()).unwrap();
            shop_server::serve(listener).await;
        });
    });
    format!("http://{}", rx.recv().unwrap())
}

fn run(name: &str, yaml: &str, options: Options) -> Summary {
    let dir = std::env::temp_dir().join(format!("bt-e2e-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("users.csv"), "email\nanna@example.com\nbram@example.com\n").unwrap();
    let path: PathBuf = dir.join("plan.yaml");
    std::fs::write(&path, yaml).unwrap();
    let loaded = bt_plan::check(&path);
    let problems: Vec<String> = loaded.diagnostics.iter().filter(|d| d.severity == bt_plan::Severity::Error).map(|d| d.to_string()).collect();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    let program = bt_engine::compile(&loaded).unwrap_or_else(|errors| panic!("{}", errors.join("\n")));
    bt_engine::run(Arc::new(program), &options).unwrap()
}

fn options() -> Options {
    Options { scenario: None, profile: None, workers: Some(2), insecure: false, validate: false, quiet: true, writer: None, events: false }
}

fn count(summary: &Summary, kind: Kind, name: &str) -> (u64, u64) {
    summary.entries.get(&(kind, name.to_owned())).map(|s| (s.count, s.errors)).unwrap_or_else(|| panic!("no results for `{name}`; have {:?}", summary.entries.keys().collect::<Vec<_>>()))
}

const SHOP: &str = r#"
version: 2
name: Shop
defaults:
  http:
    baseUrl: BASE
headerProfiles:
  api: {Accept: application/json}
flows:
  buy:
    steps:
      - csv: {file: users.csv}
      - transaction:
          name: Open homepage
          steps:
            - parallel:
                steps:
                  - request: {name: Home, path: /api/home, assert: [{status: 200}, {jsonpath: $.ok, equals: true}]}
                  - request:
                      name: Categories
                      path: /api/categories
                      useHeaders: [api]
                      extract:
                        category: {regex: '"slug"\s*:\s*"([^"]+)"', match: random}
      - request:
          name: Products
          path: /api/products
          query: {category: '${category}'}
          assert: [{contains: 'category='}]
      - transaction:
          name: Checkout
          steps:
            - request:
                name: Pay
                method: POST
                path: /api/checkout
                body: {json: {email: '${email}'}}
                extract: {orderId: {jsonpath: $.id}}
                assert: [{status: 201}]
            - request:
                name: Order status
                path: /api/orders/${orderId}
                assert: [{jsonpath: $.status, equals: paid}]
      - request: {name: Redirected, path: /redirect, assert: [{contains: Shop}]}
      - request: {name: Compressed, path: /gzip, extract: {token: {jsonpath: $.token}}, assert: [{contains: abc123}]}
scenarios:
  load:
    workloads:
      - {flow: buy, users: 4, iterations: 5}
"#;

#[test]
fn whole_flow_runs_without_errors() {
    let summary = run("shop", &SHOP.replace("BASE", &server()), options());
    assert_eq!(summary.errors(), 0, "{summary}");
    // 4 users x 5 iterations.
    for name in ["Home", "Categories", "Products", "Pay", "Order status", "Redirected", "Compressed"] {
        assert_eq!(count(&summary, Kind::Request, name), (20, 0), "{name}\n{summary}");
    }
    assert_eq!(count(&summary, Kind::Transaction, "Open homepage"), (20, 0));
    assert_eq!(count(&summary, Kind::Transaction, "Checkout"), (20, 0));
}

#[test]
fn new_user_each_iteration_loses_the_session() {
    // The order belongs to the session cookie set by Pay. A new user per iteration must not
    // carry it over, so asking for the previous order in the next iteration is refused.
    let yaml = r#"
version: 2
name: Sessions
defaults: {http: {baseUrl: BASE}}
flows:
  main:
    steps:
      - request: {name: Previous order, path: '/api/orders/${orderId}', assert: [{status: [200, 401]}], extract: {seen: {jsonpath: $.status, default: refused}}}
      - request: {name: 'Seen ${seen}', path: /api/home}
      - request: {name: Pay, method: POST, path: /api/checkout, body: {json: {email: a@b.c}}, extract: {orderId: {jsonpath: $.id}}}
scenarios:
  keep: {workloads: [{flow: main, users: 1, iterations: 3}]}
  fresh: {enabled: false, workloads: [{flow: main, users: 1, iterations: 3, newUserEachIteration: true}]}
"#
    .replace("BASE", &server());
    let keep = run("keep", &yaml, options());
    // First iteration has no order yet; the next two see their own order.
    assert_eq!(count(&keep, Kind::Request, "Seen paid").0, 2, "{keep}");
    let fresh = run("fresh", &yaml, Options { scenario: Some("fresh".into()), ..options() });
    assert_eq!(count(&fresh, Kind::Request, "Seen refused").0, 3, "{fresh}");
}

#[test]
fn failures_are_counted_with_their_reason() {
    let yaml = r#"
version: 2
name: Failing
defaults: {http: {baseUrl: BASE, responseTimeout: 100ms}}
flows:
  main:
    steps:
      - transaction:
          name: Broken
          steps:
            - request: {name: Missing, path: /nope}
            - request: {name: Wrong value, path: /api/home, assert: [{jsonpath: $.title, equals: Bank}]}
            - request: {name: No match, path: /api/home, extract: {x: {regex: 'zzz(.)'}}}
            - request: {name: Too slow, path: /slow}
      - request: {name: Refused, url: 'http://127.0.0.1:1/'}
scenarios:
  one: {workloads: [{flow: main, users: 1, iterations: 1}]}
"#
    .replace("BASE", &server());
    let summary = run("failing", &yaml, options());
    for name in ["Missing", "Wrong value", "No match", "Too slow", "Refused"] {
        assert_eq!(count(&summary, Kind::Request, name), (1, 1), "{name}\n{summary}");
    }
    assert_eq!(count(&summary, Kind::Transaction, "Broken"), (1, 1));
    let text = summary.to_string();
    for reason in ["status 404", "expected `Bank`", "extractor `x` found nothing", "no complete response within", "cannot connect"] {
        assert!(text.contains(reason), "missing `{reason}` in\n{text}");
    }
}

#[test]
fn duration_pacing_and_open_model_hold_their_rate() {
    let yaml = r#"
version: 2
name: Rates
defaults: {http: {baseUrl: BASE}}
flows:
  ping: {steps: [{request: {name: Ping, path: /api/home}}]}
  arrive: {steps: [{request: {name: Arrive, path: /api/home}}]}
scenarios:
  timed:
    workloads:
      - {flow: ping, users: 5, duration: 2s, pacing: {fixed: 100ms}}
      - {flow: arrive, rate: 20/s, duration: 2s}
"#
    .replace("BASE", &server());
    let summary = run("rates", &yaml, options());
    assert_eq!(summary.errors(), 0, "{summary}");
    // 5 users, one request per 100 ms for 2 s: about 100. 20 arrivals a second for 2 s: about 40.
    let (pings, _) = count(&summary, Kind::Request, "Ping");
    let (arrivals, _) = count(&summary, Kind::Request, "Arrive");
    assert!((90..=105).contains(&pings), "pings {pings}\n{summary}");
    assert!((35..=41).contains(&arrivals), "arrivals {arrivals}\n{summary}");
    assert!(summary.elapsed.as_secs_f64() < 3.0);
}

#[test]
fn scripts_hooks_and_conditions_run_per_user() {
    let yaml = r#"
version: 2
name: Scripted
defaults: {http: {baseUrl: BASE}}
flows:
  main:
    steps:
      - script:
          inline: |
            vars.put("email", "user" + vu.id + "@example.com");
            vars.put("page", 0);
      - request:
          name: Pay
          method: POST
          path: /api/checkout
          before:
            - script: {file: iban.js}
            - script:
                inline: |
                  request.setHeader("X-Iban", vars.get("iban"));
                  request.body = JSON.stringify({ email: vars.get("email"), iban: vars.get("iban") });
          after:
            - script:
                inline: |
                  if (response.status !== 201) fail("checkout answered " + response.status);
                  vars.put("orderId", response.json().id);
                  vars.put("kind", response.header("content-type"));
      - if:
          condition: vars.get("kind") === "application/json"
          then:
            - request: {name: Order status, path: '/api/orders/${orderId}', assert: [{jsonpath: $.status, equals: paid}]}
          else:
            - request: {name: Never, path: /nope}
      - while:
          condition: Number(vars.get("page")) < 3
          steps:
            - request: {name: Page, path: /api/products, query: {page: '${page}'}}
            - script: {inline: 'vars.put("page", Number(vars.get("page")) + 1)'}
      - request:
          name: Refused by script
          path: /api/home
          after:
            - script: {inline: 'fail("title was " + response.json().title)'}
      - script: {inline: 'undefinedFunction()'}
scenarios:
  one: {workloads: [{flow: main, users: 3, iterations: 2}]}
"#
    .replace("BASE", &server());
    let dir = std::env::temp_dir().join(format!("bt-e2e-{}-scripted", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/shop/scripts/iban.js"), dir.join("iban.js")).unwrap();
    let summary = run("scripted", &yaml, options());
    // 3 users x 2 iterations.
    assert_eq!(count(&summary, Kind::Request, "Pay"), (6, 0), "{summary}");
    assert_eq!(count(&summary, Kind::Request, "Order status"), (6, 0), "{summary}");
    assert_eq!(count(&summary, Kind::Request, "Page"), (18, 0), "{summary}");
    assert_eq!(count(&summary, Kind::Request, "Refused by script"), (6, 6), "{summary}");
    assert!(!summary.entries.contains_key(&(Kind::Request, "Never".to_owned())));
    let text = summary.to_string();
    assert!(text.contains("title was Shop"), "{text}");
    assert!(text.contains("undefinedFunction is not defined"), "{text}");
}

#[test]
fn uploads_and_character_sets_go_out_as_a_browser_sends_them() {
    let dir = std::env::temp_dir().join(format!("bt-e2e-{}-uploads", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Bytes that look like multipart framing must pass through untouched.
    std::fs::write(dir.join("photo.bin"), b"ab\r\n--cd\0").unwrap();
    let yaml = r#"
version: 2
name: Uploads
defaults: {http: {baseUrl: BASE}}
flows:
  main:
    steps:
      - set: {who: Anna}
      - request:
          name: Upload
          method: POST
          path: /echo
          body:
            multipart:
              fields: {title: 'Photo of ${who}', count: 2}
              files:
                - {name: photo, file: photo.bin, contentType: image/png, filename: '${who}.png'}
          assert:
            - {contains: 'multipart/form-data; boundary=----BreakTestBoundary'}
            - {jsonpath: '$.parts[0].name', equals: title}
            - {jsonpath: '$.parts[0].size', equals: 13}
            - {jsonpath: '$.parts[0].headers', equals: 1}
            - {jsonpath: '$.parts[2].name', equals: photo}
            - {jsonpath: '$.parts[2].filename', equals: Anna.png}
            - {jsonpath: '$.parts[2].contentType', equals: image/png}
            - {jsonpath: '$.parts[2].size', equals: 9}
      - request:
          name: Upload with every header
          method: POST
          path: /echo
          body:
            multipart:
              browserCompatible: false
              fields: {title: plain}
          assert: [{jsonpath: '$.parts[0].headers', equals: 3}]
      - request:
          name: Latin form
          method: POST
          path: /echo
          encoding: ISO-8859-1
          body: {form: {name: 'café au lait'}}
          assert:
            - {contains: 'application/x-www-form-urlencoded; charset=ISO-8859-1'}
            # name=caf%E9+au+lait : the e-acute is one byte in ISO-8859-1.
            - {jsonpath: $.hex, equals: '6e616d653d6361662545392b61752b6c616974'}
      - request:
          name: Latin text
          method: POST
          path: /echo
          encoding: windows-1252
          headers: {Content-Type: text/plain}
          body: 'café'
          assert:
            - {jsonpath: $.hex, equals: '636166e9'}
            - {contains: 'text/plain; charset=windows-1252'}
      - request:
          name: Default is UTF-8
          method: POST
          path: /echo
          body: 'café'
          assert: [{jsonpath: $.hex, equals: '636166c3a9'}]
scenarios:
  one: {workloads: [{flow: main, users: 1, iterations: 1}]}
"#
    .replace("BASE", &server());
    let summary = run("uploads", &yaml, options());
    assert_eq!(summary.errors(), 0, "{summary}");
    assert_eq!(summary.requests(), 5);
}

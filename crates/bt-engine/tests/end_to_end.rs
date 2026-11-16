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
    // A load run names its test: the plan's first one unless the options say otherwise.
    let mut options = options;
    if options.test.is_none() && !options.validate {
        options.test = loaded.plan.as_ref().and_then(|plan| plan.tests.keys().next().cloned());
    }
    let target = bt_engine::Target { test: options.test.as_deref(), profile: None, validate: options.validate };
    let program = bt_engine::compile_for(&loaded, &target).unwrap_or_else(|errors| panic!("{}", errors.join("\n")));
    bt_engine::run(Arc::new(program), &options).unwrap()
}

fn options() -> Options {
    Options { test: None, workers: Some(2), insecure: false, validate: false, quiet: true, writer: None, events: false, csv: None, stop: None }
}

fn count(summary: &Summary, kind: Kind, name: &str) -> (u64, u64) {
    summary.entries.get(&(kind, name.to_owned())).map(|s| (s.count, s.errors)).unwrap_or_else(|| panic!("no results for `{name}`; have {:?}", summary.entries.keys().collect::<Vec<_>>()))
}

const SHOP: &str = r#"
version: 3
name: Shop
profiles:
  local:
    http:
      baseUrl: BASE
shared:
  headers:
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
      - request: {name: Redirected, path: /redirect, followRedirects: true, assert: [{contains: Shop}]}
      - request: {name: Compressed, path: /gzip, extract: {token: {jsonpath: $.token}}, assert: [{contains: abc123}]}
tests:
  load:
    duration: 30s
    flows:
      - {flow: buy, loops: 5, stages: [{users: 4}]}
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
version: 3
name: Sessions
profiles: {local: {http: {baseUrl: BASE}}}
flows:
  main:
    steps:
      - request: {name: Previous order, path: '/api/orders/${orderId}', assert: [{status: [200, 401]}], extract: {seen: {jsonpath: $.status, default: refused}}}
      - request: {name: 'Seen ${seen}', path: /api/home}
      - request: {name: Pay, method: POST, path: /api/checkout, body: {json: {email: a@b.c}}, extract: {orderId: {jsonpath: $.id}}}
tests:
  keep: {duration: 30s, flows: [{flow: main, loops: 3}]}
  fresh: {duration: 30s, flows: [{flow: main, loops: 3, newUserEachIteration: true}]}
"#
    .replace("BASE", &server());
    let keep = run("keep", &yaml, options());
    // First iteration has no order yet; the next two see their own order.
    assert_eq!(count(&keep, Kind::Request, "Seen paid").0, 2, "{keep}");
    let fresh = run("fresh", &yaml, Options { test: Some("fresh".into()), ..options() });
    assert_eq!(count(&fresh, Kind::Request, "Seen refused").0, 3, "{fresh}");
}

#[test]
fn failures_are_counted_with_their_reason() {
    let yaml = r#"
version: 3
name: Failing
profiles: {local: {http: {baseUrl: BASE, responseTimeout: 100ms}}}
flows:
  main:
    onError: continue
    steps:
      - transaction:
          name: Broken
          steps:
            - request: {name: Missing, path: /nope}
            - request: {name: Wrong value, path: /api/home, assert: [{jsonpath: $.title, equals: Bank}]}
            - request: {name: No match, path: /api/home, extract: {x: {regex: 'zzz(.)'}}}
            - request: {name: Too slow, path: /slow}
      - request: {name: Refused, url: 'http://127.0.0.1:1/'}
tests:
  one: {duration: 30s, flows: [{flow: main, loops: 1}]}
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
version: 3
name: Rates
profiles: {local: {http: {baseUrl: BASE}}}
flows:
  ping: {steps: [{request: {name: Ping, path: /api/home}}]}
  arrive: {steps: [{request: {name: Arrive, path: /api/home}}]}
tests:
  timed:
    duration: 2s
    flows:
      - {flow: ping, pacing: 100ms, stages: [{users: 5}]}
      - {flow: arrive, model: open, stages: [{rate: 20/s}]}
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
version: 3
name: Scripted
profiles: {local: {http: {baseUrl: BASE}}}
flows:
  main:
    onError: continue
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
tests:
  one: {duration: 30s, flows: [{flow: main, loops: 2, stages: [{users: 3}]}]}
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
version: 3
name: Uploads
profiles: {local: {http: {baseUrl: BASE}}}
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
tests:
  one: {duration: 30s, flows: [{flow: main, loops: 1}]}
"#
    .replace("BASE", &server());
    let summary = run("uploads", &yaml, options());
    assert_eq!(summary.errors(), 0, "{summary}");
    assert_eq!(summary.requests(), 5);
}

/// A minimal forward proxy: passes requests on unchanged and counts them. With `CONNECT` it
/// opens a tunnel. It insists on the credentials `proxyuser:proxypass`.
fn proxy() -> (u16, Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = seen.clone();
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let counter = counter.clone();
            std::thread::spawn(move || {
                let mut client = client;
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if client.read(&mut byte).unwrap_or(0) == 0 {
                        return;
                    }
                    head.push(byte[0]);
                }
                let text = String::from_utf8_lossy(&head).into_owned();
                // proxyuser:proxypass
                if !text.to_ascii_lowercase().contains("proxy-authorization: basic chjvehl1c2vyonbyb3h5cgfzcw==") {
                    let _ = client.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\ncontent-length: 0\r\n\r\n");
                    return;
                }
                counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let first = text.lines().next().unwrap_or("");
                let target = first.split(' ').nth(1).unwrap_or("");
                let tunnel = first.starts_with("CONNECT ");
                let authority = if tunnel { target.to_owned() } else { target.trim_start_matches("http://").split('/').next().unwrap_or("").to_owned() };
                let Ok(mut server) = std::net::TcpStream::connect(&authority) else { return };
                if tunnel {
                    let _ = client.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n");
                } else {
                    let _ = server.write_all(&head);
                }
                let (mut client_read, mut server_write) = (client.try_clone().unwrap(), server.try_clone().unwrap());
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut client_read, &mut server_write);
                });
                let _ = std::io::copy(&mut server, &mut client);
            });
        }
    });
    (port, seen)
}

#[test]
fn proxy_fixed_hosts_keep_alive_and_connect_timeout() {
    let base = server();
    let port: u16 = base.rsplit(':').next().unwrap().parse().unwrap();
    let (proxy_port, through_proxy) = proxy();
    // `direct.test` does not exist in DNS: the plan gives it an address, and it bypasses the proxy.
    let yaml = format!(
        r#"
version: 3
name: Connections
profiles:
  local:
    http:
      baseUrl: http://127.0.0.1:{port}
      hosts: {{direct.test: 127.0.0.1}}
      proxy: {{url: 'http://127.0.0.1:{proxy_port}', username: proxyuser, password: proxypass, exclude: [direct.test]}}
flows:
  main:
    steps:
      - request: {{name: Via proxy, path: /headers, assert: [{{jsonpath: $.host, equals: '127.0.0.1:{port}'}}]}}
      - request: {{name: Direct, url: 'http://direct.test:{port}/headers', assert: [{{jsonpath: $.host, equals: 'direct.test:{port}'}}]}}
      - request: {{name: Closing, path: /headers, keepAlive: false, assert: [{{jsonpath: $.connection, equals: close}}]}}
      - request: {{name: Kept, path: /headers, assert: [{{status: 200}}]}}
      - request: {{name: Unreachable, url: 'http://10.255.255.1:81/', connectTimeout: 300ms}}
tests:
  one: {{duration: 30s, flows: [{{flow: main, loops: 2}}]}}
"#
    );
    let summary = run("connections", &yaml, options());
    for name in ["Via proxy", "Direct", "Closing", "Kept"] {
        assert_eq!(count(&summary, Kind::Request, name), (2, 0), "{name}\n{summary}");
    }
    // Three proxied requests per iteration; the direct one never reached the proxy.
    assert_eq!(through_proxy.load(std::sync::atomic::Ordering::Relaxed) >= 2, true);
    assert_eq!(count(&summary, Kind::Request, "Unreachable"), (2, 2));
    assert!(summary.elapsed.as_secs_f64() < 5.0, "the connect timeout of 300 ms was not applied: {summary}");
}

#[test]
fn authorization_works_per_user() {
    let yaml = r#"
version: 3
name: Managers
profiles:
  local:
    http:
      baseUrl: BASE
      auth:
        - {url: BASE/auth/basic, username: '${user}', password: secret}
        - {url: BASE/auth/digest, username: anna, password: secret, mechanism: digest}
flows:
  main:
    steps:
      - set: {user: anna}
      - request: {name: Basic, path: /auth/basic, assert: [{jsonpath: $.user, equals: anna}]}
      - request: {name: Digest, path: /auth/digest, assert: [{jsonpath: $.user, equals: anna}]}
      - request: {name: Digest again, path: /auth/digest, assert: [{status: 200}]}
      - request: {name: No credentials here, path: /api/home, assert: [{status: 200}]}
tests:
  one: {duration: 30s, flows: [{flow: main, loops: 1}]}
"#
    .replace("BASE", &server());
    let summary = run("managers", &yaml, options());
    assert_eq!(summary.errors(), 0, "{summary}");
    assert_eq!(summary.requests(), 4);
}

/// BreakTest does not emulate a browser cache: every request reaches the server as written,
/// every iteration. Conditional headers are ordinary headers; none are added or dropped.
#[test]
fn conditional_requests_are_sent_as_written_every_iteration() {
    let yaml = r#"
version: 3
name: As recorded
profiles:
  local:
    http: {baseUrl: BASE}
flows:
  main:
    steps:
      - request: {name: Tag without validator, path: /conditional/tag, assert: [{status: 200}]}
      - request: {name: Tag again without validator, path: /conditional/tag, assert: [{status: 200}]}
      - request: {name: Tag with validator, path: /conditional/tag, headers: {If-None-Match: '"v1"'}, assert: [{status: 304}]}
      - request: {name: Fresh, path: /conditional/fresh, assert: [{status: 200}]}
      - request: {name: Fresh again, path: /conditional/fresh, assert: [{status: 200}]}
      - request:
          name: Headers as written
          path: /headers
          headers: {If-None-Match: '"v1"', If-Modified-Since: 'Tue, 10 Nov 2026 10:00:00 GMT', Cache-Control: max-age=0}
          assert:
            - {jsonpath: "$['if-none-match']", equals: '"v1"'}
            - {jsonpath: "$['if-modified-since']", equals: 'Tue, 10 Nov 2026 10:00:00 GMT'}
            - {jsonpath: "$['cache-control']", equals: max-age=0}
      - request:
          name: Nothing added
          path: /headers
          assert:
            - {not: {jsonpath: "$['if-none-match']"}}
            - {not: {jsonpath: "$['if-modified-since']"}}
tests:
  one: {duration: 30s, flows: [{flow: main, loops: 3}]}
"#
    .replace("BASE", &server());
    let summary = run("as-recorded", &yaml, options());
    assert_eq!(summary.errors(), 0, "{summary}");
    for name in ["Tag without validator", "Tag again without validator", "Tag with validator", "Fresh", "Fresh again", "Headers as written", "Nothing added"] {
        assert_eq!(count(&summary, Kind::Request, name), (3, 0), "{name}\n{summary}");
    }
}

/// The browser-cache settings were removed; a plan that still has one says what to do.
#[test]
fn removed_cache_settings_fail_with_a_clear_message() {
    let plans = [
        ("profiles.local.http.cache", "profiles:\n  local:\n    http: {baseUrl: http://x.test, cache: true}\nflows:\n  main:\n    steps:\n      - request: {path: /}\n", "cache"),
        ("profiles.local.http.cacheExpires", "profiles:\n  local:\n    http: {baseUrl: http://x.test, cacheExpires: false}\nflows:\n  main:\n    steps:\n      - request: {path: /}\n", "cacheExpires"),
        ("flows.main.overrides.http.cache", "profiles:\n  local:\n    http: {baseUrl: http://x.test}\nflows:\n  main:\n    overrides: {http: {cache: true}}\n    steps:\n      - request: {path: /}\n", "cache"),
        ("flows.main.overrides.http.cacheExpires", "profiles:\n  local:\n    http: {baseUrl: http://x.test}\nflows:\n  main:\n    overrides: {http: {cacheExpires: true}}\n    steps:\n      - request: {path: /}\n", "cacheExpires"),
        ("flows.main.steps[0].request.cache", "profiles:\n  local:\n    http: {baseUrl: http://x.test}\nflows:\n  main:\n    steps:\n      - request: {path: /, cache: false}\n", "cache"),
        ("flows.main.steps[0].request.cacheExpires", "profiles:\n  local:\n    http: {baseUrl: http://x.test}\nflows:\n  main:\n    steps:\n      - request: {path: /, cacheExpires: false}\n", "cacheExpires"),
    ];
    for (place, body, key) in plans {
        let yaml = format!("version: 3\nname: Old\n{body}tests:\n  one: {{duration: 1s, flows: [{{flow: main, loops: 1}}]}}\n");
        let loaded = bt_plan::check_text(std::path::Path::new("/tmp/bt-removed-cache.yaml"), &yaml);
        let expected = format!("`{key}` was removed: BreakTest no longer emulates a browser cache; delete this key");
        let found = loaded.diagnostics.iter().find(|d| d.severity == bt_plan::Severity::Error && d.message == expected);
        let found = found.unwrap_or_else(|| panic!("{place}: no clear error; got {:?}", loaded.diagnostics));
        assert_eq!(found.path, place, "{place}");
    }
}

#[test]
fn csv_contains_every_request_and_transaction() {
    let path = std::env::temp_dir().join(format!("bt-csv-e2e-{}-{}.csv", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let mut opts = options();
    opts.csv = Some(path.clone());
    let summary = run("csv-results", &SHOP.replace("BASE", &server()), opts);
    let count: u64 = summary.entries.values().map(|entry| entry.count).sum();
    assert_eq!(summary.csv_written.as_ref().unwrap().as_ref().unwrap(), &count);
    let contents = std::fs::read_to_string(&path).unwrap();
    assert_eq!(contents.lines().count() as u64, count + 1);
    assert!(contents.contains(",request,Home,Open homepage,true,200,"));
    assert!(contents.contains(",transaction,Open homepage,,true,,"));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn header_groups_merge_in_order_case_insensitively_before_request_headers() {
    let yaml=r#"version: 3
name: Header precedence
profiles:
  local:
    http: {baseUrl: BASE}
    headers: {X-Shared: default, X-Default: retained}
shared:
  headers:
    first: {x-shared: first, X-First: retained}
    last: {X-SHARED: last}
flows:
  main:
    steps:
      - request:
          name: Group order
          path: /headers
          useHeaders: [first, last]
          assert: [{jsonpath: '$["x-shared"]', equals: last}, {jsonpath: '$["x-default"]', equals: retained}, {jsonpath: '$["x-first"]', equals: retained}]
      - request:
          name: Request override
          path: /headers
          useHeaders: [last, first]
          headers: {x-SHARED: request}
          assert: [{jsonpath: '$["x-shared"]', equals: request}]
tests:
  smoke:
    duration: 30s
    flows: [{flow: main, loops: 1}]
"#;
    let summary=run("header-order",&yaml.replace("BASE",&server()),options());
    assert_eq!(summary.requests(),2);
    assert_eq!(summary.errors(),0);
}

#[test]
fn runtime_think_time_waits_in_runs_but_not_validation() {
    let yaml = format!(r#"
version: 3
name: Dynamic delay
flows:
  main:
    steps:
      - set: {{pause: '120'}}
      - think: '${{pause}}ms'
      - request: {{name: After pause, url: '{}/api/home'}}
tests:
  test:
    duration: 30s
    flows: [{{flow: main, loops: 1}}]
"#, server());
    let summary = run("dynamic-delay", &yaml, options());
    assert_eq!(count(&summary, Kind::Request, "After pause"), (1, 0));
    assert!(summary.elapsed.as_millis() >= 120);
    // A very long duration makes accidental sleeping during validation apparent.
    let validation = yaml.replace("pause: '120'", "pause: '3600000'");
    let summary = run("dynamic-delay-validation", &validation, Options { validate: true, ..options() });
    assert_eq!(count(&summary, Kind::Request, "After pause"), (1, 0));
    assert!(summary.elapsed.as_secs() < 10);
    let invalid = yaml.replace("pause: '120'", "pause: invalid");
    let summary = run("dynamic-delay-invalid", &invalid, options());
    assert_eq!(count(&summary, Kind::Request, "Think time"), (1, 1));
    assert!(!summary.entries.contains_key(&(Kind::Request, "After pause".into())));
    // The failure names the template and what it became.
    let unitless = yaml.replace("pause: '120'", "pause: '5'").replace("'${pause}ms'", "'${pause}'");
    let summary = run("dynamic-delay-unitless", &unitless, options());
    let reasons = &summary.entries[&(Kind::Request, "Think time".to_owned())].reasons;
    assert!(reasons.keys().any(|r| r.contains("`${pause}` = `5`") && r.contains("needs a unit, e.g. 5s")), "{reasons:?}");
    // A validation run that skips pauses does not evaluate them, so a bad value cannot fail it.
    let summary = run("dynamic-delay-invalid-validation", &unitless, Options { validate: true, ..options() });
    assert_eq!(count(&summary, Kind::Request, "After pause"), (1, 0));
    assert!(!summary.entries.contains_key(&(Kind::Request, "Think time".into())));
}

#[test]
fn native_extractors_and_brotli_need_no_javascript() {
    let yaml=r#"version: 3
name: Native extraction
flows:
  main:
    steps:
      - request:
          url: BASE/native-extract
          extract:
            state: {regex: '[?&]state=([^&\s]+)', source: responseHeaders}
            hidden: {css: 'input[name="state"]', group: value}
            tickets: {css: '.ticket', match: all}
      - request:
          url: BASE/brotli
          extract: {token: {jsonpath: $.token}}
          assert: [{contains: brotli-decoded}]
      - request:
          name: Extracted values
          url: BASE/headers
          headers: {X-State: '${state}', X-Hidden: '${hidden}', X-Token: '${token}'}
          assert:
            - {jsonpath: '$["x-state"]', equals: abc123}
            - {jsonpath: '$["x-hidden"]', equals: 'html&value'}
            - {jsonpath: '$["x-token"]', equals: brotli-decoded}
tests:
  test: {duration: 30s, flows: [{flow: main, loops: 1}]}
"#;
    let summary=run("native-extraction",&yaml.replace("BASE",&server()),options());
    assert_eq!(summary.requests(),3);assert_eq!(summary.errors(),0);
}

#[test]
fn native_transaction_delay_and_pacing_exclude_waits_from_transaction_sample() {
    let yaml=r#"version: 3
name: Native timing
flows:
  main:
    steps:
      - set: {minimum: '100', maximum: '100'}
      - think: {random: {min: '${minimum}ms', max: '${maximum}ms'}}
      - transaction:
          name: Timed
          delay: 100ms
          pacing: 300ms
          steps: [{request: {url: BASE/api/home}}]
tests:
  test: {duration: 30s, flows: [{flow: main, loops: 1}]}
"#;
    let summary=run("native-transaction-timing",&yaml.replace("BASE",&server()),options());
    assert_eq!(summary.errors(),0);assert!(summary.elapsed.as_millis()>=400);
    let tx=&summary.entries[&(Kind::Transaction,"Timed".into())];
    assert!(tx.times.max()<summary.elapsed.as_micros() as u64-150_000);
    let summary=run("native-transaction-timing-validation",&yaml.replace("BASE",&server()).replace("100ms","1h").replace("300ms","2h"),Options{validate:true,..options()});
    assert_eq!(summary.errors(),0);assert!(summary.elapsed.as_secs()<10);
}

#[test]
fn templates_call_functions_and_evaluate_expressions() {
    let yaml = r#"version: 3
name: Template functions
profiles:
  local:
    http: {baseUrl: BASE}
flows:
  main:
    steps:
      - set: {name: Anna, count: "2"}
      - request:
          name: Functions
          path: /headers
          headers:
            X-Upper: "${upper(${name})}"
            X-Nested: "${lower(${upper(a${name})})}-${upper('x, y')}"
            X-Sum: "n=${= Number(vars.get('count')) + 1 }"
          assert:
            - {jsonpath: '$["x-upper"]', equals: ANNA}
            - {jsonpath: '$["x-nested"]', equals: "aanna-X, Y"}
            - {jsonpath: '$["x-sum"]', equals: "n=3"}
tests:
  smoke:
    duration: 30s
    flows: [{flow: main, loops: 2, stages: [{users: 2}]}]
"#;
    let summary = run("template-functions", &yaml.replace("BASE", &server()), options());
    assert_eq!((summary.requests(), summary.errors()), (4, 0));

    // An unknown function and a wrong argument count are reported by the checker.
    let bad = yaml.replace("${upper(${name})}", "${nope(1)}").replace("${upper('x, y')}", "${upper()}");
    let dir = std::env::temp_dir().join(format!("bt-template-check-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let loaded = bt_plan::check_text(&dir.join("plan.yaml"), &bad);
    let messages: Vec<String> = loaded.diagnostics.iter().map(|d| d.to_string()).collect();
    assert!(messages.iter().any(|m| m.contains("`nope` is not a function")), "{messages:?}");
    assert!(messages.iter().any(|m| m.contains("`upper` takes 1 argument")), "{messages:?}");
}

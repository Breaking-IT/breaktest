//! Extract and assert (WP4), end to end against a local server.

use bt_engine::metrics::Kind;
use bt_engine::{Options, Summary};
use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use std::convert::Infallible;
use std::sync::Arc;

const MPD: &str = r#"<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" xmlns:cenc="urn:mpeg:cenc:2013">
  <Period id="p0">
    <AdaptationSet contentType="audio" id="1"><SegmentTemplate><SegmentTimeline><S t="0" d="96256"/><S d="95232"/></SegmentTimeline></SegmentTemplate></AdaptationSet>
    <AdaptationSet contentType="video" id="2"><cenc:pssh>AAAA</cenc:pssh><SegmentTemplate><SegmentTimeline><S t="0" d="90000"/></SegmentTimeline></SegmentTemplate></AdaptationSet>
  </Period>
</MPD>"#;

const PAGE: &str = r#"<html><input name="t" value="abc"/> id=11& id=22& id=33& order-77 Welcome {"data":{"id":42}}</html>"#;

async fn handle(request: Request<Incoming>) -> Result<Response<Full<Bytes>>, Infallible> {
    let path = request.uri().path().to_owned();
    let reply = |status: u16, content_type: &str, body: String| Response::builder().status(status).header("content-type", content_type).body(Full::new(Bytes::from(body))).unwrap();
    Ok(match path.as_str() {
        "/page" => {
            let mut response = reply(200, "text/html", PAGE.into());
            response.headers_mut().insert("x-token", "tok-1".parse().unwrap());
            response.headers_mut().insert("set-cookie", "sid=s123; Path=/".parse().unwrap());
            response
        }
        "/one" => reply(200, "text/plain", "id=99&".into()),
        "/lines" => reply(200, "text/html", "<b>first\nline</b><b>second</b>".into()),
        "/json" => reply(200, "application/json", r#"{"items":[{"id":"a"},{"id":"b"},{"id":"c"}],"inner":"{\"k\":\"v\"}"}"#.into()),
        "/xml" => reply(200, "application/xml", MPD.into()),
        "/redirect" => Response::builder().status(302).header("location", "/page").body(Full::new(Bytes::new())).unwrap(),
        "/big" => reply(200, "text/plain", "x".repeat(3000)),
        "/slow" => {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            reply(200, "text/plain", "slow".into())
        }
        "/echo" => {
            let headers: serde_json::Map<String, serde_json::Value> = request.headers().iter().map(|(k, v)| (k.to_string(), serde_json::Value::String(v.to_str().unwrap_or("").to_owned()))).collect();
            reply(200, "application/json", serde_json::Value::Object(headers).to_string())
        }
        other => match other.strip_prefix("/status/").and_then(|s| s.parse::<u16>().ok()) {
            Some(code) => reply(code, "text/plain", format!("status {code}")),
            None => reply(404, "text/plain", "not found".into()),
        },
    })
}

fn server() -> String {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(listener.local_addr().unwrap()).unwrap();
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                tokio::spawn(async move {
                    let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), service_fn(handle)).await;
                });
            }
        });
    });
    format!("http://{}", rx.recv().unwrap())
}

fn plan(steps: &str) -> String {
    format!("version: 3\nname: WP4\nprofiles:\n  local:\n    http: {{baseUrl: {}}}\nflows:\n  main:\n    onError: continue\n    steps:\n{steps}\ntests:\n  test:\n    duration: 30s\n    flows: [{{flow: main, loops: 1}}]\n", server())
}

fn run(name: &str, yaml: &str) -> Summary {
    let dir = std::env::temp_dir().join(format!("bt-wp4-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("plan.yaml");
    std::fs::write(&path, yaml).unwrap();
    let loaded = bt_plan::check(&path);
    let problems: Vec<String> = loaded.diagnostics.iter().filter(|d| d.severity == bt_plan::Severity::Error).map(|d| d.to_string()).collect();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    let program = bt_engine::compile(&loaded).unwrap_or_else(|errors| panic!("{}", errors.join("\n")));
    let options = Options { test: Some("test".into()), workers: Some(1), insecure: false, validate: false, quiet: true, writer: None, events: false, csv: None, stop: None };
    bt_engine::run(Arc::new(program), &options).unwrap()
}

/// Count, errors and the failure reasons of one request name.
fn outcome(summary: &Summary, name: &str) -> (u64, u64, Vec<String>) {
    let stats = summary.entries.get(&(Kind::Request, name.to_owned())).unwrap_or_else(|| panic!("no results for `{name}`; have {:?}", summary.entries.keys().collect::<Vec<_>>()));
    (stats.count, stats.errors, stats.reasons.keys().cloned().collect())
}

fn passed(summary: &Summary, name: &str) {
    let (count, errors, reasons) = outcome(summary, name);
    assert_eq!((count, errors), (1, 0), "`{name}` failed: {reasons:?}");
}

fn failed_with(summary: &Summary, name: &str, needle: &str) {
    let (_, errors, reasons) = outcome(summary, name);
    assert_eq!(errors, 1, "`{name}` should fail");
    assert!(reasons.iter().any(|r| r.contains(needle)), "`{name}`: no reason contains `{needle}`: {reasons:?}");
}

/// Messages `bt check` gives for a plan.
fn check(yaml: &str) -> Vec<String> {
    let dir = std::env::temp_dir().join(format!("bt-wp4-check-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    bt_plan::check_text(&dir.join("plan.yaml"), yaml).diagnostics.iter().map(|d| d.to_string()).collect()
}

fn reports(yaml: &str, needle: &str) {
    let messages = check(yaml);
    assert!(messages.iter().any(|m| m.contains(needle)), "expected `{needle}` in {messages:?}");
}

#[test]
fn extract_sources() {
    let summary = run("sources", &plan(r#"
      - request:
          name: Sources
          path: /redirect
          followRedirects: true
          extract:
            token: {header: X-Token}
            fromHeaders: {regex: 'x-token: (\S+)', from: headers}
            code: {from: status}
            landed: {regex: '/(\w+)$', from: url}
            sent: {header: X-Sent, from: requestHeaders}
          headers: {X-Sent: hello}
      - request:
          name: Cookie sent
          path: /page
          extract:
            cookie: {regex: 'cookie: sid=(\w+)', from: requestHeaders}
            hidden: {css: 'input[name="t"]', group: value}
      - request:
          name: Check sources
          path: /echo
          headers: {A: '${token}', B: '${fromHeaders}', C: '${code}', D: '${landed}', E: '${sent}', F: '${cookie}', G: '${hidden}'}
          assert:
            - {jsonpath: $.a, equals: tok-1}
            - {jsonpath: $.b, equals: tok-1}
            - {jsonpath: $.c, equals: '200'}
            - {jsonpath: $.d, equals: page}
            - {jsonpath: $.e, equals: hello}
            - {jsonpath: $.f, equals: s123}
            - {jsonpath: $.g, equals: abc}
"#));
    for name in ["Sources", "Cookie sent", "Check sources"] {
        passed(&summary, name);
    }
}

#[test]
fn extractors_run_in_order_and_read_variables() {
    let summary = run("order", &plan(r#"
      - request:
          name: Ordered
          path: /json
          extract:
            inner: {jsonpath: $.inner}
            key: {jsonpath: $.k, from: {variable: inner}}
            upper: {regex: '(\w)', from: {variable: key}}
            copy: {from: {variable: upper}}
      - request:
          name: Check order
          path: /echo
          headers: {K: '${key}', U: '${copy}'}
          assert:
            - {jsonpath: $.k, equals: v}
            - {jsonpath: $.u, equals: v}
"#));
    passed(&summary, "Ordered");
    passed(&summary, "Check order");
}

/// JMeter's regular expression extractor template joins groups of one match.
#[test]
fn regex_templates_join_groups() {
    let summary = run("template", &plan(r#"
      - request:
          name: Template
          path: /page
          extract:
            pair: {regex: 'id=(\d)(\d)&', template: '$2$-$1$'}
            each: {regex: 'id=(\d)(\d)&', template: '$1$$2$', which: 2}
      - request:
          name: Use template
          path: /echo
          headers: {P: '${pair}', E: '${each}'}
          assert:
            - {jsonpath: $.p, equals: 1-1}
            - {jsonpath: $.e, equals: '22'}
"#));
    passed(&summary, "Template");
    passed(&summary, "Use template");
}

#[test]
fn limited_regex_selection_preserves_fallbacks_and_fancy_templates() {
    let summary = run("limited-regex", &plan(r#"
      - request:
          name: Select
          path: /page
          extract:
            first: {regex: 'id=(\d+)&'}
            third: {regex: '(?<=id=)(\d+)(?=&)', which: 3}
            missing: {regex: 'id=(\d+)&', which: 4, default: absent}
            optional: {regex: 'id=(?:(22)|\d+)&'}
            absentOptional: {regex: 'id=(?:(22)|\d+)&', which: 2, default: absent}
            template: {regex: '(?<=id=)(\d)(\d)(?=&)', template: '$2$-$1$', which: 2}
            templates: {regex: '(?<=id=)(\d+)(?=&)', template: '[$1$]', which: all, compat: jmeterNames}
            randomTemplate: {regex: '(?<=id=)(\d+)(?=&)', template: '[$1$]', which: random}
          assert:
            - {equals: '11', in: {variable: first}}
            - {equals: '33', in: {variable: third}}
            - {equals: absent, in: {variable: missing}}
            - {equals: '22', in: {variable: optional}}
            - {equals: absent, in: {variable: absentOptional}}
            - {equals: '2-2', in: {variable: template}}
            - {equals: '3', in: {variable: templates_matchNr}}
            - {equals: '[33]', in: {variable: templates_3}}
            - {regex: '^\[(11|22|33)\]$', in: {variable: randomTemplate}}
      - request:
          name: Fewer templates
          path: /one
          extract:
            templates: {regex: '(?<=id=)(\d+)(?=&)', template: '[$1$]', which: all, compat: jmeterNames}
          assert:
            - {equals: '1', in: {variable: templates_matchNr}}
            - {equals: '[99]', in: {variable: templates_1}}
      - request:
          name: Removed numbered templates
          path: /echo
          headers: {Old: '${templates_3}'}
          assert: [{jsonpath: $.old, equals: '${templates_3}'}]
"#));
    for name in ["Select", "Fewer templates", "Removed numbered templates"] {
        passed(&summary, name);
    }
}

#[test]
fn which_match_and_jmeter_names() {
    let summary = run("which", &plan(r#"
      - request:
          name: Matches
          path: /page
          extract:
            first: {regex: 'id=(\d+)&'}
            second: {regex: 'id=(\d+)&', which: 2}
            any: {regex: 'id=(\d+)&', which: random}
            ids: {regex: 'id=(\d+)&', which: all, compat: jmeterNames}
            older: {regex: 'id=(\d+)&', match: 3}
      - request:
          name: Check matches
          path: /echo
          headers: {A: '${first}', B: '${second}', C: '${ids_1},${ids_2},${ids_3}', D: '${ids_matchNr}', E: '${older}', R: '${any}'}
          assert:
            - {jsonpath: $.a, equals: '11'}
            - {jsonpath: $.b, equals: '22'}
            - {jsonpath: $.c, equals: '11,22,33'}
            - {jsonpath: $.d, equals: '3'}
            - {jsonpath: $.e, equals: '33'}
            - regex: '"r":"(11|22|33)"'
      - forEach:
          in: '${ids}'
          as: id
          steps:
            - request: {name: Each id, path: '/status/200', headers: {X-Id: '${id}'}}
      - request:
          name: Fewer matches
          path: /one
          extract:
            ids: {regex: 'id=(\d+)&', which: all, compat: jmeterNames}
      - request:
          name: Stale names removed
          path: /echo
          headers: {C: '${ids_1}|${ids_2}', D: '${ids_matchNr}'}
          assert:
            - {jsonpath: $.c, equals: '99|${ids_2}'}
            - {jsonpath: $.d, equals: '1'}
"#));
    for name in ["Matches", "Check matches", "Fewer matches", "Stale names removed"] {
        passed(&summary, name);
    }
    assert_eq!(outcome(&summary, "Each id").0, 3);
}

#[test]
fn required_and_default() {
    let summary = run("required", &plan(r#"
      - set: {kept: before}
      - request:
          name: Optional
          path: /page
          extract:
            kept: {regex: 'nothing-(\d+)', required: false}
            empty: {regex: 'nothing-(\d+)', default: ''}
            fallback: {regex: 'nothing-(\d+)', default: 'none-${kept}'}
      - request:
          name: Check optional
          path: /echo
          headers: {K: '${kept}', E: 'x${empty}x', F: '${fallback}'}
          assert:
            - {jsonpath: $.k, equals: before}
            - {jsonpath: $.e, equals: xx}
            - {jsonpath: $.f, equals: none-before}
      - request:
          name: Required
          path: /page
          extract:
            token: {regex: 'name="missing" value="(.+?)"', required: true}
      - request:
          name: Required by default
          path: /page
          extract:
            other: {jsonpath: $.id}
"#));
    passed(&summary, "Optional");
    passed(&summary, "Check optional");
    failed_with(&summary, "Required", "extractor `token` found nothing: regex `name=\"missing\" value=\"(.+?)\"` in the body");
    failed_with(&summary, "Required by default", "extractor `other` found nothing: JSONPath `$.id` in the body");
}

#[test]
fn java_regular_expressions() {
    let summary = run("java-regex", &plan(r#"
      - set: {prefix: order}
      - request:
          name: Java syntax
          path: /page
          extract:
            braces: {regex: '"data":{"id":(\d+)}'}
            dashes: {regex: 'order-([\w-_]+)'}
            behind: {regex: '(?<=id=)\d+(?=&)', group: 0, which: 3}
            filled: {regex: '${prefix}-(\d+)'}
          assert:
            - regex: '{"data":{"id":\d+}}'
            - regex: 'id=(\d)\1&'
            - not: {regex: 'id=(\d)\1\1&'}
      - request:
          name: Check java
          path: /echo
          headers: {A: '${braces}', B: '${dashes}', C: '${behind}', D: '${filled}'}
          assert:
            - {jsonpath: $.a, equals: '42'}
            - {jsonpath: $.b, equals: '77'}
            - {jsonpath: $.c, equals: '33'}
            - {jsonpath: $.d, equals: '77'}
"#));
    passed(&summary, "Java syntax");
    passed(&summary, "Check java");
}

#[test]
fn xpath_namespaces_wildcards_and_functions() {
    let summary = run("xpath", &plan(r#"
      - request:
          name: XPath
          path: /xml
          extract:
            durations: {xpath: "//*:MPD/*:Period[1]/*:AdaptationSet[@contentType='audio']/*:SegmentTemplate[1]/*:SegmentTimeline/*:S/@d", which: all, compat: jmeterNames}
            plain: {xpath: "//AdaptationSet[@contentType='video']/@id"}
            prefixed: {xpath: '//cenc:pssh'}
            declared: {xpath: '//d:AdaptationSet[2]/@contentType', namespaces: {d: 'urn:mpeg:dash:schema:mpd:2011'}}
            joined: {xpath: "string-join(//*:AdaptationSet/@contentType, '+')"}
            shout: {xpath: 'upper-case(//*:AdaptationSet[1]/@contentType)'}
            timeline: {xpath: "//*:AdaptationSet[@id='2']//*:SegmentTimeline", fragment: true}
      - request:
          name: Check xpath
          path: /echo
          headers: {A: '${durations_1},${durations_2}', B: '${plain}', C: '${prefixed}', D: '${declared}', E: '${joined}', F: '${shout}', G: '${timeline}'}
          assert:
            - {jsonpath: $.a, equals: '96256,95232'}
            - {jsonpath: $.b, equals: '2'}
            - {jsonpath: $.c, equals: AAAA}
            - {jsonpath: $.d, equals: video}
            - {jsonpath: $.e, equals: audio+video}
            - {jsonpath: $.f, equals: AUDIO}
            - {jsonpath: $.g, equals: '<SegmentTimeline><S d="90000" t="0"/></SegmentTimeline>'}
"#));
    passed(&summary, "XPath");
    passed(&summary, "Check xpath");
}

#[test]
fn assertions_pass() {
    let summary = run("asserts", &plan(r#"
      - set: {expected: Welcome}
      - request:
          name: Page
          path: /redirect
          followRedirects: true
          headers: {X-Sent: hello}
          assert:
            - status: [200, 201]
            - status: 2xx
            - not: {status: 500}
            - header: {name: Content-Type, contains: html}
            - header: {name: x-token, equals: tok-1}
            - header: {name: X-Token, regex: '^tok-\d$'}
            - header: {name: X-Token}
            - not: {header: {name: X-Missing}}
            - contains: '${expected}'
            - contains: tok-1
              in: headers
            - {contains: '200', in: status}
            - {contains: /page, in: url}
            - {contains: 'X-Sent: hello', in: requestHeaders}
            - not: {contains: Error}
            - notContains: Error
            - regex: 'order-\d+'
            - {equals: '200', in: status}
            - size: {min: 100, max: 2KB}
            - duration: {max: 2s}
            - maxDuration: 2s
      - set: {page: 'id=11'}
      - request:
          name: Variable and statuses
          path: /status/404
          assert:
            - status: [200, 404]
            - {contains: 'id=', in: {variable: page}}
            - {regex: '^id=\d+$', in: {variable: page}}
      - request:
          name: Not 500 accepts 200
          path: /status/200
          assert: [{not: {status: 500}}]
      - request:
          name: Size in MB
          path: /big
          assert: [{size: {min: 2KB, max: 2MB}}]
"#));
    for name in ["Page", "Variable and statuses", "Not 500 accepts 200", "Size in MB"] {
        passed(&summary, name);
    }
}

#[test]
fn assertions_fail_with_clear_messages() {
    let summary = run("asserts-fail", &plan(r#"
      - request: {name: Wrong status, path: /status/503, assert: [{status: 2xx}]}
      - request: {name: Excluded status, path: /status/500, assert: [{not: {status: [500, 502]}}]}
      - request: {name: Default 4xx, path: /status/404}
      - request: {name: Not 500 still fails 404, path: /status/404, assert: [{not: {status: 500}}]}
      - request: {name: Header missing, path: /page, assert: [{header: {name: X-Missing}}]}
      - request: {name: Header value, path: /page, assert: [{header: {name: X-Token, contains: nope}}]}
      - request: {name: Header present, path: /page, assert: [{not: {header: {name: X-Token}}}]}
      - request: {name: Contains, path: /page, assert: [{contains: Goodbye}]}
      - request: {name: Not contains, path: /page, assert: [{not: {contains: Welcome}}]}
      - request: {name: In headers, path: /page, assert: [{contains: tok-9, in: headers}]}
      - request: {name: Regex, path: /page, assert: [{regex: 'order-[a-z]+'}]}
      - request: {name: Equals, path: /page, assert: [{equals: '201', in: status}]}
      - request: {name: Too small, path: /page, assert: [{size: {min: 1MB}}]}
      - request: {name: Too slow, path: /slow, assert: [{duration: {max: 100ms}}]}
      - request: {name: Json, path: /json, assert: [{not: {jsonpath: '$.items[0].id', equals: a}}]}
"#));
    failed_with(&summary, "Wrong status", "status 503, expected 2xx");
    failed_with(&summary, "Excluded status", "status 500, which `not` excludes");
    failed_with(&summary, "Default 4xx", "status 404");
    failed_with(&summary, "Not 500 still fails 404", "status 404");
    failed_with(&summary, "Header missing", "header `x-missing` is missing");
    failed_with(&summary, "Header value", "header `x-token` is `tok-1`, expected it to contain `nope`");
    failed_with(&summary, "Header present", "header `x-token` is present");
    failed_with(&summary, "Contains", "the body does not contain `Goodbye`");
    failed_with(&summary, "Not contains", "the body contains `Welcome`");
    failed_with(&summary, "In headers", "the response headers do not contain `tok-9`");
    failed_with(&summary, "Regex", "the body does not match `order-[a-z]+`");
    failed_with(&summary, "Equals", "the status is `200`, expected `201`");
    failed_with(&summary, "Too small", "at least 1048576 bytes");
    failed_with(&summary, "Too slow", "limit 100");
    failed_with(&summary, "Json", "`$.items[0].id` is `a`, which `not` excludes");
}

#[test]
fn check_reports_wrong_use() {
    let base = |extra: &str| format!("version: 3\nname: Bad\nflows:\n  main:\n    steps:\n      - request:\n          url: http://localhost/x\n{extra}\n");
    reports(&base("          extract: {a: {regex: 'x', from: body, source: body}}"), "give `from` or the older `source`");
    reports(&base("          extract: {a: {jsonpath: $.x, from: status}}"), "`jsonpath` reads a document");
    reports(&base("          extract: {a: {header: X, from: headers}}"), "`header` reads a response header by name");
    reports(&base("          extract: {a: {regex: 'x', required: true, default: ''}}"), "never fails");
    reports(&base("          extract: {a: {regex: 'x', compat: jmeterNames}}"), "add `which: all`");
    reports(&base("          extract: {a: {regex: 'x', fragment: true}}"), "`fragment` applies to `xpath` only");
    reports(&base("          extract: {a: {xpath: '//a', namespaces: {'a:b': 'urn:x'}}}"), "is not a namespace prefix");
    reports(&base("          extract: {a: {jsonpath: $.a, template: '$1$'}}"), "add `regex` or drop `template`");
    reports(&base("          extract: {a: {regex: '(x)', template: 'x'}}"), "names no group");
    reports(&base("          extract: {a: {regex: 'x', which: last}}"), "`which` is `first`, `random`, `all`");
    reports(&base("          extract: {a: {from: {variable: '1bad'}}}"), "is not a variable name");
    reports(&base("          extract: {a: {}}"), "or `from` alone");
    reports(&base("          extract: {a: {regex: '(unclosed'}}"), "not a valid regular expression");
    reports(&base("          assert: [{status: 6xx}]"), "is not a status code or a class");
    reports(&base("          assert: [{status: 999}]"), "999 is not an HTTP status code");
    reports(&base("          assert: [{in: headers, status: 200}]"), "`in` chooses the text");
    reports(&base("          assert: [{jsonpath: $.a, in: status}]"), "`jsonpath` reads JSON");
    reports(&base("          assert: [{header: {name: 'Bad Name'}}]"), "is not a header name");
    reports(&base("          assert: [{header: {name: X, contains: a, equals: b}}]"), "takes one of `contains`, `equals` or `regex`");
    reports(&base("          assert: [{size: {min: 2MB, max: 1KB}}]"), "is larger than `max`");
    reports(&base("          assert: [{size: {max: 2 parsecs}}]"), "is not a size");
    reports(&base("          assert: [{size: {}}]"), "`size` needs `min`, `max`");
    reports(&base("          assert: [{duration: {}}]"), "`duration` needs `max`");
    reports(&base("          assert: [{not: {not: {status: 200}}}]"), "`not` inside `not`");
    reports(&base("          assert: [{not: {}}]"), "`not` needs a check");
    // Names written at run time by `compat: jmeterNames` are not reported as unknown.
    let ok = base("          extract: {ids: {regex: 'id=(\\d)', which: all, compat: jmeterNames}}\n      - request: {url: 'http://localhost/${ids_7}'}");
    assert!(!check(&ok).iter().any(|m| m.contains("ids_7")), "{:?}", check(&ok));
}

/// Review fixes: extractors run before assertions; `\<` is a literal `<` as in Java;
/// `which: all` keeps a match that holds a newline as one `forEach` item.
#[test]
fn review_fixes() {
    let summary = run("review", &plan(r#"
      - request:
          name: Assert on what this response set
          path: /page
          extract:
            tok: {header: x-token}
          assert:
            - {contains: tok-1, in: {variable: tok}}
      - request:
          name: Java angle brackets
          path: /page
          extract:
            value: {regex: '\<input name="t" value="(\w+)"/\>', required: true}
          assert:
            - {equals: abc, in: {variable: value}}
      - request:
          name: Multi-line matches
          path: /lines
          extract:
            parts: {regex: '(?s)<b>(.*?)</b>', which: all}
      - forEach:
          in: '${parts}'
          as: part
          steps:
            - request: {name: Each part, path: '/status/200'}
"#));
    for name in ["Assert on what this response set", "Java angle brackets", "Multi-line matches"] {
        passed(&summary, name);
    }
    assert_eq!(outcome(&summary, "Each part").0, 2);
}

/// Review fixes: a timeBox pass that never waits does not spin; native `==` against a number
/// compares numbers; condition `matches` takes Java syntax and `${...}`.
#[test]
fn review_fixes_conditions_and_time_box() {
    let summary = run("review-conditions", &plan(r#"
      - timeBox:
          for: 300ms
          steps:
            - counter: {variable: passes, start: 1}
            - if: {condition: 'false', then: [{request: {name: Never, path: /status/200}}]}
      - if: {condition: '${passes} < 1000', then: [{request: {name: Few passes, path: /status/200}}]}
      - set: {zero: '0.0', page: '<input value="x">', pat: 'val.e'}
      - if:
          condition: '${zero} == 0'
          then: [{request: {name: Numbers equal, path: /status/200}}]
      - if:
          condition: "${zero} == '0'"
          then: [{request: {name: Quoted compared as number, path: /status/200}}]
          else: [{request: {name: Quoted is text, path: /status/200}}]
      - if:
          condition: "${page} matches '\\<input'"
          then: [{request: {name: Java matches, path: /status/200}}]
      - if:
          condition: "${page} matches '${pat}'"
          then: [{request: {name: Dynamic matches, path: /status/200}}]
"#));
    for name in ["Few passes", "Numbers equal", "Quoted is text", "Java matches", "Dynamic matches"] {
        passed(&summary, name);
    }
    assert!(!summary.entries.keys().any(|(_, n)| n == "Never" || n == "Quoted compared as number"));
}

#[test]
fn redirects_are_followed_only_when_asked() {
    let summary = run("redirects", &plan(r#"
      - request:
          name: Not followed
          path: /redirect
          extract: {next: {header: Location}}
          assert: [{status: 302}, {header: {name: Location, equals: /page}}, {equals: /page, in: {variable: next}}]
      - request:
          name: Followed
          path: /redirect
          followRedirects: true
          assert: [{status: 200}]
    "#));
    passed(&summary, "Not followed");
    passed(&summary, "Followed");

    let by_default = plan("      - request: {name: Followed, path: /redirect, assert: [{status: 200}]}\n      - request: {name: Not followed, path: /redirect, followRedirects: false, assert: [{status: 302}]}\n").replace("http: {", "http: {followRedirects: true, ");
    let summary = run("redirects-default", &by_default);
    passed(&summary, "Followed");
    passed(&summary, "Not followed");
}

//! Extract and assert, end to end against a local server.

use bt_engine::Kind;
use bt_engine::Summary;
use serde_json::json;

mod common;
use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use std::convert::Infallible;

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
    let reply = |status: u16, content_type: &str, body: String| {
        Response::builder()
            .status(status)
            .header("content-type", content_type)
            .body(Full::new(Bytes::from(body)))
            .unwrap()
    };
    Ok(match path.as_str() {
        "/page" => {
            let mut response = reply(200, "text/html", PAGE.into());
            response
                .headers_mut()
                .insert("x-token", "tok-1".parse().unwrap());
            response
                .headers_mut()
                .insert("set-cookie", "sid=s123; Path=/".parse().unwrap());
            response
        }
        "/catalog" => reply(
            200,
            "text/html",
            r#"<i></i><i data-id="a">Alpha</i><i data-id="b">Beta</i>"#.into(),
        ),
        "/one" => reply(200, "text/plain", "id=99&".into()),
        "/lines" => reply(200, "text/html", "<b>first\nline</b><b>second</b>".into()),
        "/json" => reply(
            200,
            "application/json",
            r#"{"items":[{"id":"a"},{"id":"b"},{"id":"c"}],"inner":"{\"k\":\"v\"}"}"#.into(),
        ),
        "/xml" => reply(200, "application/xml", MPD.into()),
        "/redirect" => Response::builder()
            .status(302)
            .header("location", "/page")
            .body(Full::new(Bytes::new()))
            .unwrap(),
        "/big" => reply(200, "text/plain", "x".repeat(3000)),
        "/slow" => {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            reply(200, "text/plain", "slow".into())
        }
        "/echo" => {
            let headers: serde_json::Map<String, serde_json::Value> = request
                .headers()
                .iter()
                .map(|(k, v)| {
                    (
                        k.to_string(),
                        serde_json::Value::String(v.to_str().unwrap_or("").to_owned()),
                    )
                })
                .collect();
            reply(
                200,
                "application/json",
                serde_json::Value::Object(headers).to_string(),
            )
        }
        other => match other
            .strip_prefix("/status/")
            .and_then(|s| s.parse::<u16>().ok())
        {
            Some(code) => reply(code, "text/plain", format!("status {code}")),
            None => reply(404, "text/plain", "not found".into()),
        },
    })
}

fn server() -> String {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(listener.local_addr().unwrap()).unwrap();
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                tokio::spawn(async move {
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), service_fn(handle))
                        .await;
                });
            }
        });
    });
    format!("http://{}", rx.recv().unwrap())
}

/// Runs `body` as the one flow (`onError: continue`) against the local server.
fn run(body: &str) -> Summary {
    run_with(body, |_| {})
}

/// As [`run`], after `tweak` changed the plan.
fn run_with(body: &str, tweak: impl FnOnce(&mut serde_json::Value)) -> Summary {
    let dir = common::temp_dir("extract-assert");
    let mut plan = common::plan(
        &server(),
        &[("main", common::flow_on_error("continue", body))],
        json!({"duration": "30s", "flows": [{"flow": "main", "loops": 1}]}),
    );
    tweak(&mut plan);
    common::run(&common::load(&dir, &plan), "test")
}

/// Count, errors and the failure reasons of one request name.
fn outcome(summary: &Summary, name: &str) -> (u64, u64, Vec<String>) {
    let stats = summary
        .entries
        .get(&(Kind::Request, name.to_owned()))
        .unwrap_or_else(|| {
            panic!(
                "no results for `{name}`; have {:?}",
                summary.entries.keys().collect::<Vec<_>>()
            )
        });
    (
        stats.count,
        stats.errors,
        stats.reasons.keys().cloned().collect(),
    )
}

fn passed(summary: &Summary, name: &str) {
    let (count, errors, reasons) = outcome(summary, name);
    assert_eq!((count, errors), (1, 0), "`{name}` failed: {reasons:?}");
}

fn failed_with(summary: &Summary, name: &str, needle: &str) {
    let (_, errors, reasons) = outcome(summary, name);
    assert_eq!(errors, 1, "`{name}` should fail");
    assert!(
        reasons.iter().any(|r| r.contains(needle)),
        "`{name}`: no reason contains `{needle}`: {reasons:?}"
    );
}

#[test]
fn extract_sources() {
    let summary = run(r#"
        await vu.get('/redirect', {
          name: 'Sources',
          followRedirects: true,
          extract: {
            token: {header: 'X-Token'},
            fromHeaders: {regex: 'x-token: (\\S+)', from: 'headers'},
            code: {from: 'status'},
            landed: {regex: '/(\\w+)$', from: 'url'},
            sent: {header: 'X-Sent', from: 'requestHeaders'},
          },
          headers: {'X-Sent': 'hello'},
        });
        await vu.get('/page', {
          name: 'Cookie sent',
          extract: {
            cookie: {regex: 'cookie: sid=(\\w+)', from: 'requestHeaders'},
            hidden: {css: 'input[name="t"]', group: 'value'},
          },
        });
        await vu.get('/echo', {
          name: 'Check sources',
          headers: {A: vu.vars.token, B: vu.vars.fromHeaders, C: vu.vars.code, D: vu.vars.landed, E: vu.vars.sent, F: vu.vars.cookie, G: vu.vars.hidden},
          check: [
            {jsonpath: '$.a', equals: 'tok-1'},
            {jsonpath: '$.b', equals: 'tok-1'},
            {jsonpath: '$.c', equals: '200'},
            {jsonpath: '$.d', equals: 'page'},
            {jsonpath: '$.e', equals: 'hello'},
            {jsonpath: '$.f', equals: 's123'},
            {jsonpath: '$.g', equals: 'abc'},
          ],
        });
    "#);
    for name in ["Sources", "Cookie sent", "Check sources"] {
        passed(&summary, name);
    }
}

#[test]
fn extractors_run_in_order_and_read_variables() {
    let summary = run(r#"
        await vu.get('/json', {
          name: 'Ordered',
          extract: {
            inner: {jsonpath: '$.inner'},
            key: {jsonpath: '$.k', from: {variable: 'inner'}},
            upper: {regex: '(\\w)', from: {variable: 'key'}},
            copy: {from: {variable: 'upper'}},
          },
        });
        await vu.get('/echo', {
          name: 'Check order',
          headers: {K: vu.vars.key, U: vu.vars.copy},
          check: [{jsonpath: '$.k', equals: 'v'}, {jsonpath: '$.u', equals: 'v'}],
        });
    "#);
    passed(&summary, "Ordered");
    passed(&summary, "Check order");
}

/// JMeter's regular expression extractor template joins groups of one match.
#[test]
fn regex_templates_join_groups() {
    let summary = run(r#"
        await vu.get('/page', {
          name: 'Template',
          extract: {
            pair: {regex: 'id=(\\d)(\\d)&', template: '$2$-$1$'},
            each: {regex: 'id=(\\d)(\\d)&', template: '$1$$2$', which: 2},
          },
        });
        await vu.get('/echo', {
          name: 'Use template',
          headers: {P: vu.vars.pair, E: vu.vars.each},
          check: [{jsonpath: '$.p', equals: '1-1'}, {jsonpath: '$.e', equals: '22'}],
        });
    "#);
    passed(&summary, "Template");
    passed(&summary, "Use template");
}

/// `which: all` with a template gives an array of the templates (see `typescript_flow.rs` for
/// `compat: jmeterNames`, which adds JMeter's numbered names beside it).
#[test]
fn limited_regex_selection_preserves_fallbacks_and_fancy_templates() {
    let summary = run(r#"
        await vu.get('/page', {
          name: 'Select',
          extract: {
            first: {regex: 'id=(\\d+)&'},
            third: {regex: '(?<=id=)(\\d+)(?=&)', which: 3},
            missing: {regex: 'id=(\\d+)&', which: 4, default: 'absent'},
            optional: {regex: 'id=(?:(22)|\\d+)&'},
            absentOptional: {regex: 'id=(?:(22)|\\d+)&', which: 2, default: 'absent'},
            template: {regex: '(?<=id=)(\\d)(\\d)(?=&)', template: '$2$-$1$', which: 2},
            templates: {regex: '(?<=id=)(\\d+)(?=&)', template: '[$1$]', which: 'all'},
            randomTemplate: {regex: '(?<=id=)(\\d+)(?=&)', template: '[$1$]', which: 'random'},
          },
          check: [
            {equals: '11', in: {variable: 'first'}},
            {equals: '33', in: {variable: 'third'}},
            {equals: 'absent', in: {variable: 'missing'}},
            {equals: '22', in: {variable: 'optional'}},
            {equals: 'absent', in: {variable: 'absentOptional'}},
            {equals: '2-2', in: {variable: 'template'}},
            {regex: '^\\[(11|22|33)\\]$', in: {variable: 'randomTemplate'}},
          ],
        });
        await vu.get('/echo', {
          name: 'Template list',
          headers: {T: vu.vars.templates.length + ':' + vu.vars.templates.join(',')},
          check: [{jsonpath: '$.t', equals: '3:[11],[22],[33]'}],
        });
        await vu.get('/one', {
          name: 'Fewer templates',
          extract: {templates: {regex: '(?<=id=)(\\d+)(?=&)', template: '[$1$]', which: 'all'}},
        });
        await vu.get('/echo', {
          name: 'Replaced list',
          headers: {T: vu.vars.templates.length + ':' + vu.vars.templates.join(',')},
          check: [{jsonpath: '$.t', equals: '1:[99]'}],
        });
    "#);
    for name in [
        "Select",
        "Template list",
        "Fewer templates",
        "Replaced list",
    ] {
        passed(&summary, name);
    }
}

#[test]
fn css_extraction_counts_usable_matches_and_keeps_inputs_separate() {
    let summary = run(r#"
        await vu.get('/catalog', {
          name: 'Catalog',
          extract: {
            first: {css: 'i', group: 'data-id'},
            second: {css: 'i', group: 'data-id', which: 2},
            missing: {css: 'i', group: 'data-id', which: 3, default: 'absent'},
            ids: {css: 'i', group: 'data-id', which: 'all'},
            fromVar: {css: 'body', from: {variable: 'second'}},
          },
          check: [
            {equals: 'a', in: {variable: 'first'}},
            {equals: 'b', in: {variable: 'second'}},
            {equals: 'absent', in: {variable: 'missing'}},
            {equals: 'b', in: {variable: 'fromVar'}},
          ],
        });
        await vu.get('/page', {
          name: 'Next document',
          headers: {Ids: vu.vars.ids.join(',')},
          extract: {token: {css: 'input', group: 'value'}},
          check: [{equals: 'abc', in: {variable: 'token'}}, {contains: 'a,b', in: 'requestHeaders'}],
        });
    "#);
    passed(&summary, "Catalog");
    passed(&summary, "Next document");
}

#[test]
fn which_match_and_all_matches() {
    let summary = run(r#"
        await vu.get('/page', {
          name: 'Matches',
          extract: {
            first: {regex: 'id=(\\d+)&'},
            second: {regex: 'id=(\\d+)&', which: 2},
            any: {regex: 'id=(\\d+)&', which: 'random'},
            ids: {regex: 'id=(\\d+)&', which: 'all'},
            older: {regex: 'id=(\\d+)&', match: 3},
          },
        });
        await vu.get('/echo', {
          name: 'Check matches',
          headers: {A: vu.vars.first, B: vu.vars.second, C: vu.vars.ids.join(','), D: String(vu.vars.ids.length), E: vu.vars.older, R: vu.vars.any},
          check: [
            {jsonpath: '$.a', equals: '11'},
            {jsonpath: '$.b', equals: '22'},
            {jsonpath: '$.c', equals: '11,22,33'},
            {jsonpath: '$.d', equals: '3'},
            {jsonpath: '$.e', equals: '33'},
            {regex: '"r":"(11|22|33)"'},
          ],
        });
        for (const id of vu.vars.ids) await vu.get('/status/200', {name: 'Each id', headers: {'X-Id': id}});
        await vu.get('/one', {name: 'Fewer matches', extract: {ids: {regex: 'id=(\\d+)&', which: 'all'}}});
        await vu.get('/echo', {
          name: 'Replaced matches',
          headers: {C: vu.vars.ids.join('|'), D: String(vu.vars.ids.length)},
          check: [{jsonpath: '$.c', equals: '99'}, {jsonpath: '$.d', equals: '1'}],
        });
    "#);
    for name in [
        "Matches",
        "Check matches",
        "Fewer matches",
        "Replaced matches",
    ] {
        passed(&summary, name);
    }
    assert_eq!(outcome(&summary, "Each id").0, 3);
}

#[test]
fn required_and_default() {
    let summary = run(r#"
        vu.vars.kept = 'before';
        await vu.get('/page', {
          name: 'Optional',
          extract: {
            kept: {regex: 'nothing-(\\d+)', required: false},
            empty: {regex: 'nothing-(\\d+)', default: ''},
            fallback: {regex: 'nothing-(\\d+)', default: `none-${vu.vars.kept}`},
          },
        });
        await vu.get('/echo', {
          name: 'Check optional',
          headers: {K: vu.vars.kept, E: 'x' + vu.vars.empty + 'x', F: vu.vars.fallback},
          check: [{jsonpath: '$.k', equals: 'before'}, {jsonpath: '$.e', equals: 'xx'}, {jsonpath: '$.f', equals: 'none-before'}],
        });
        await vu.get('/page', {name: 'Required', extract: {token: {regex: 'name="missing" value="(.+?)"', required: true}}});
        await vu.get('/page', {name: 'Required by default', extract: {other: {jsonpath: '$.id'}}});
    "#);
    passed(&summary, "Optional");
    passed(&summary, "Check optional");
    // A flow's extractors report the failing extractor by name, not the pattern.
    failed_with(&summary, "Required", "found nothing: extractor token");
    failed_with(
        &summary,
        "Required by default",
        "found nothing: extractor other",
    );
}

#[test]
fn java_regular_expressions() {
    let summary = run(r#"
        const prefix = 'order';
        await vu.get('/page', {
          name: 'Java syntax',
          extract: {
            braces: {regex: '"data":{"id":(\\d+)}'},
            dashes: {regex: 'order-([\\w-_]+)'},
            behind: {regex: '(?<=id=)\\d+(?=&)', group: 0, which: 3},
            filled: {regex: `${prefix}-(\\d+)`},
          },
          check: [
            {regex: '{"data":{"id":\\d+}}'},
            {regex: 'id=(\\d)\\1&'},
            {not: {regex: 'id=(\\d)\\1\\1&'}},
          ],
        });
        await vu.get('/echo', {
          name: 'Check java',
          headers: {A: vu.vars.braces, B: vu.vars.dashes, C: vu.vars.behind, D: vu.vars.filled},
          check: [{jsonpath: '$.a', equals: '42'}, {jsonpath: '$.b', equals: '77'}, {jsonpath: '$.c', equals: '33'}, {jsonpath: '$.d', equals: '77'}],
        });
    "#);
    passed(&summary, "Java syntax");
    passed(&summary, "Check java");
}

#[test]
fn xpath_namespaces_wildcards_and_functions() {
    let summary = run(r#"
        await vu.get('/xml', {
          name: 'XPath',
          extract: {
            durations: {xpath: "//*:MPD/*:Period[1]/*:AdaptationSet[@contentType='audio']/*:SegmentTemplate[1]/*:SegmentTimeline/*:S/@d", which: 'all'},
            plain: {xpath: "//AdaptationSet[@contentType='video']/@id"},
            prefixed: {xpath: '//cenc:pssh'},
            declared: {xpath: '//d:AdaptationSet[2]/@contentType', namespaces: {d: 'urn:mpeg:dash:schema:mpd:2011'}},
            joined: {xpath: "string-join(//*:AdaptationSet/@contentType, '+')"},
            shout: {xpath: 'upper-case(//*:AdaptationSet[1]/@contentType)'},
            timeline: {xpath: "//*:AdaptationSet[@id='2']//*:SegmentTimeline", fragment: true},
          },
        });
        await vu.get('/echo', {
          name: 'Check xpath',
          headers: {A: vu.vars.durations.join(','), B: vu.vars.plain, C: vu.vars.prefixed, D: vu.vars.declared, E: vu.vars.joined, F: vu.vars.shout, G: vu.vars.timeline},
          check: [
            {jsonpath: '$.a', equals: '96256,95232'},
            {jsonpath: '$.b', equals: '2'},
            {jsonpath: '$.c', equals: 'AAAA'},
            {jsonpath: '$.d', equals: 'video'},
            {jsonpath: '$.e', equals: 'audio+video'},
            {jsonpath: '$.f', equals: 'AUDIO'},
            {jsonpath: '$.g', equals: '<SegmentTimeline><S d="90000" t="0"/></SegmentTimeline>'},
          ],
        });
    "#);
    passed(&summary, "XPath");
    passed(&summary, "Check xpath");
}

#[test]
fn assertions_pass() {
    let summary = run(r#"
        const expected = 'Welcome';
        await vu.get('/redirect', {
          name: 'Page',
          followRedirects: true,
          headers: {'X-Sent': 'hello'},
          check: [
            {status: [200, 201]},
            {status: '2xx'},
            {not: {status: 500}},
            {header: {name: 'Content-Type', contains: 'html'}},
            {header: {name: 'x-token', equals: 'tok-1'}},
            {header: {name: 'X-Token', regex: '^tok-\\d$'}},
            {header: {name: 'X-Token'}},
            {not: {header: {name: 'X-Missing'}}},
            {contains: expected},
            {contains: 'tok-1', in: 'headers'},
            {contains: '200', in: 'status'},
            {contains: '/page', in: 'url'},
            {contains: 'x-sent: hello', in: 'requestHeaders'},
            {not: {contains: 'Error'}},
            {notContains: 'Error'},
            {regex: 'order-\\d+'},
            {equals: '200', in: 'status'},
            {size: {min: 100, max: '2KB'}},
            {duration: {max: '2s'}},
            {maxDuration: '2s'},
          ],
        });
        // Checks read the variables requests extracted, not ones the flow wrote.
        await vu.get('/one', {name: 'Seed', extract: {page: {regex: '(id=\\d+)'}}});
        await vu.get('/status/404', {
          name: 'Variable and statuses',
          check: [
            {status: [200, 404]},
            {contains: 'id=', in: {variable: 'page'}},
            {regex: '^id=\\d+$', in: {variable: 'page'}},
          ],
        });
        await vu.get('/status/200', {name: 'Not 500 accepts 200', check: [{not: {status: 500}}]});
        await vu.get('/big', {name: 'Size in MB', check: [{size: {min: '2KB', max: '2MB'}}]});
    "#);
    for name in [
        "Page",
        "Variable and statuses",
        "Not 500 accepts 200",
        "Size in MB",
    ] {
        passed(&summary, name);
    }
}

#[test]
fn assertions_fail_with_clear_messages() {
    let summary = run(r#"
        await vu.get('/status/503', {name: 'Wrong status', check: [{status: '2xx'}]});
        await vu.get('/status/500', {name: 'Excluded status', check: [{not: {status: [500, 502]}}]});
        await vu.get('/status/404', {name: 'Default 4xx'});
        await vu.get('/status/404', {name: 'Not 500 still fails 404', check: [{not: {status: 500}}]});
        await vu.get('/page', {name: 'Header missing', check: [{header: {name: 'X-Missing'}}]});
        await vu.get('/page', {name: 'Header value', check: [{header: {name: 'X-Token', contains: 'nope'}}]});
        await vu.get('/page', {name: 'Header present', check: [{not: {header: {name: 'X-Token'}}}]});
        await vu.get('/page', {name: 'Contains', check: [{contains: 'Goodbye'}]});
        await vu.get('/page', {name: 'Not contains', check: [{not: {contains: 'Welcome'}}]});
        await vu.get('/page', {name: 'In headers', check: [{contains: 'tok-9', in: 'headers'}]});
        await vu.get('/page', {name: 'Regex', check: [{regex: 'order-[a-z]+'}]});
        await vu.get('/page', {name: 'Equals', check: [{equals: '201', in: 'status'}]});
        await vu.get('/page', {name: 'Too small', check: [{size: {min: '1MB'}}]});
        await vu.get('/slow', {name: 'Too slow', check: [{duration: {max: '100ms'}}]});
        await vu.get('/json', {name: 'Json', check: [{not: {jsonpath: '$.items[0].id', equals: 'a'}}]});
    "#);
    failed_with(&summary, "Wrong status", "status 503, expected 2xx");
    failed_with(
        &summary,
        "Excluded status",
        "status 500, which `not` excludes",
    );
    failed_with(&summary, "Default 4xx", "status 404");
    failed_with(&summary, "Not 500 still fails 404", "status 404");
    failed_with(&summary, "Header missing", "header `x-missing` is missing");
    failed_with(
        &summary,
        "Header value",
        "header `x-token` is `tok-1`, expected it to contain `nope`",
    );
    failed_with(&summary, "Header present", "header `x-token` is present");
    failed_with(&summary, "Contains", "the body does not contain `Goodbye`");
    failed_with(&summary, "Not contains", "the body contains `Welcome`");
    failed_with(
        &summary,
        "In headers",
        "the response headers do not contain `tok-9`",
    );
    failed_with(&summary, "Regex", "the body does not match `order-[a-z]+`");
    failed_with(&summary, "Equals", "the status is `200`, expected `201`");
    failed_with(&summary, "Too small", "at least 1048576 bytes");
    failed_with(&summary, "Too slow", "limit 100");
    failed_with(
        &summary,
        "Json",
        "`$.items[0].id` is `a`, which `not` excludes",
    );
}

/// Extractors run before assertions; `\<` is a literal `<` as in Java; `which: all` keeps a
/// match that holds a newline as one item.
#[test]
fn review_fixes() {
    let summary = run(r#"
        await vu.get('/page', {
          name: 'Assert on what this response set',
          extract: {tok: {header: 'x-token'}},
          check: [{contains: 'tok-1', in: {variable: 'tok'}}],
        });
        await vu.get('/page', {
          name: 'Java angle brackets',
          extract: {value: {regex: '\\<input name="t" value="(\\w+)"/\\>', required: true}},
          check: [{equals: 'abc', in: {variable: 'value'}}],
        });
        await vu.get('/lines', {name: 'Multi-line matches', extract: {parts: {regex: '(?s)<b>(.*?)</b>', which: 'all'}}});
        for (const part of vu.vars.parts) await vu.get('/status/200', {name: 'Each part'});
    "#);
    for name in [
        "Assert on what this response set",
        "Java angle brackets",
        "Multi-line matches",
    ] {
        passed(&summary, name);
    }
    assert_eq!(outcome(&summary, "Each part").0, 2);
}

#[test]
fn redirects_are_followed_only_when_asked() {
    let summary = run(r#"
        await vu.get('/redirect', {
          name: 'Not followed',
          extract: {next: {header: 'Location'}},
          check: [{status: 302}, {header: {name: 'Location', equals: '/page'}}, {equals: '/page', in: {variable: 'next'}}],
        });
        await vu.get('/redirect', {name: 'Followed', followRedirects: true, check: [{status: 200}]});
    "#);
    passed(&summary, "Not followed");
    passed(&summary, "Followed");

    let summary = run_with(
        r#"
        await vu.get('/redirect', {name: 'Followed', check: [{status: 200}]});
        await vu.get('/redirect', {name: 'Not followed', followRedirects: false, check: [{status: 302}]});
    "#,
        |plan| plan["profiles"]["local"]["http"]["followRedirects"] = json!(true),
    );
    passed(&summary, "Followed");
    passed(&summary, "Not followed");
}

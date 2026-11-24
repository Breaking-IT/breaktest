//! Runs real flows against the example shop server.

mod common;

use bt_engine::Kind;
use bt_engine::{Options, Summary};
use bt_test_support::ForwardProxy;
use serde_json::{Value, json};
use std::sync::Arc;

/// Starts the shop server on a free port and returns its base URL.
fn server() -> String {
    common::shop_server()
}

/// Loads and runs test `test` of the plan, in a folder that has `users.csv`.
fn run(name: &str, plan: &Value, options: Options) -> Summary {
    let dir = common::temp_dir(name);
    std::fs::write(
        dir.join("users.csv"),
        "email\nanna@example.com\nbram@example.com\n",
    )
    .unwrap();
    let loaded = common::load(&dir, plan);
    let mut options = options;
    if options.test.is_none() && !options.validate {
        options.test = Some("test".into());
    }
    let target = bt_engine::Target {
        proxy: None,
        test: options.test.as_deref(),
        profile: None,
        validate: options.validate,
    };
    let program =
        bt_engine::compile_for(&loaded, &target).unwrap_or_else(|error| panic!("{error}"));
    bt_engine::run(Arc::new(program), &options).unwrap()
}

fn options() -> Options {
    Options::new().workers(2).quiet(true)
}

fn count(summary: &Summary, kind: Kind, name: &str) -> (u64, u64) {
    summary
        .entries
        .get(&(kind, name.to_owned()))
        .map(|s| (s.count, s.errors))
        .unwrap_or_else(|| {
            panic!(
                "no results for `{name}`; have {:?}",
                summary.entries.keys().collect::<Vec<_>>()
            )
        })
}

/// A plan with one flow `main` and one test `test` (a workload given as JSON).
fn single(base: &str, flow: Value, test: Value) -> Value {
    common::plan(base, &[("main", flow)], test)
}

fn once(loops: u32) -> Value {
    json!({"duration": "30s", "flows": [{"flow": "main", "loops": loops}]})
}

/// The shop flow: open the homepage, buy, follow a redirect, read a compressed answer.
fn shop(base: &str) -> Value {
    let buy = common::flow(
        r#"
        const row = vu.csv('users.csv');
        await vu.transaction('Open homepage', async () => {
            await vu.parallel([
                () => vu.get('/api/home', {name: 'Home', check: [{status: 200}, {jsonpath: '$.ok', equals: true}]}),
                () => vu.get('/api/categories', {name: 'Categories', headers: {Accept: 'application/json'},
                    extract: {category: {regex: '"slug"\\s*:\\s*"([^"]+)"', match: 'random'}}}),
            ]);
        });
        await vu.get('/api/products', {name: 'Products', query: {category: vu.vars.category}, check: {contains: 'category='}});
        await vu.transaction('Checkout', async () => {
            await vu.post('/api/checkout', {name: 'Pay', json: {email: row.email}, extract: {orderId: {jsonpath: '$.id'}}, check: {status: 201}});
            await vu.get(`/api/orders/${vu.vars.orderId}`, {name: 'Order status', check: {jsonpath: '$.status', equals: 'paid'}});
        });
        await vu.get('/redirect', {name: 'Redirected', followRedirects: true, check: {contains: 'Shop'}});
        await vu.get('/gzip', {name: 'Compressed', extract: {token: {jsonpath: '$.token'}}, check: {contains: 'abc123'}});
        "#,
    );
    common::plan(
        base,
        &[("buy", buy)],
        json!({"duration": "30s", "flows": [{"flow": "buy", "loops": 5, "stages": [{"users": 4}]}]}),
    )
}

#[test]
fn whole_flow_runs_without_errors() {
    let summary = run("shop", &shop(&server()), options());
    assert_eq!(summary.errors(), 0, "{summary}");
    // 4 users x 5 iterations.
    for name in [
        "Home",
        "Categories",
        "Products",
        "Pay",
        "Order status",
        "Redirected",
        "Compressed",
    ] {
        assert_eq!(
            count(&summary, Kind::Request, name),
            (20, 0),
            "{name}\n{summary}"
        );
    }
    assert_eq!(count(&summary, Kind::Transaction, "Open homepage"), (20, 0));
    assert_eq!(count(&summary, Kind::Transaction, "Checkout"), (20, 0));
}

#[test]
fn new_user_each_iteration_loses_the_session() {
    // The order belongs to the session cookie set by Pay. A new user per iteration must not
    // carry it over, so asking for the previous order in the next iteration is refused.
    let main = common::flow(
        r#"
        await vu.get('/api/home', {name: vu.vars.orderId ? 'Returning user' : 'New user'});
        await vu.get(`/api/orders/${vu.vars.orderId ?? 'none'}`, {name: 'Previous order', check: {status: [200, 401]}, extract: {seen: {jsonpath: '$.status', default: 'refused'}}});
        await vu.get('/api/home', {name: `Seen ${vu.vars.seen}`});
        await vu.post('/api/checkout', {name: 'Pay', json: {email: 'a@b.c'}, extract: {orderId: {jsonpath: '$.id'}}});
        "#,
    );
    let base = server();
    let plan = |fresh: bool| {
        single(
            &base,
            main.clone(),
            json!({"duration": "30s", "flows": [{"flow": "main", "loops": 3, "newUserEachIteration": fresh}]}),
        )
    };
    let keep = run("keep", &plan(false), options());
    // First iteration has no order yet; the next two see their own order.
    assert_eq!(count(&keep, Kind::Request, "Seen paid").0, 2, "{keep}");
    let mut reuse_flow = main.clone();
    reuse_flow["newUserEachIteration"] = json!(false);
    let reuse = run("reuse-flow", &single(&base, reuse_flow, once(3)), options());
    assert_eq!(count(&reuse, Kind::Request, "Seen paid").0, 2, "{reuse}");
    let fresh_plan = single(&base, main, once(3));
    let fresh = run("fresh", &fresh_plan, options());
    assert_eq!(count(&fresh, Kind::Request, "New user").0, 3, "{fresh}");
    assert_eq!(count(&fresh, Kind::Request, "Seen refused").0, 3, "{fresh}");
}

#[test]
fn failures_are_counted_with_their_reason() {
    // Transport failures reject, so the flow catches them and goes on.
    let main = common::flow_on_error(
        "continue",
        r#"
        const attempt = async (call) => { try { await call(); } catch (e) {} };
        await vu.transaction('Broken', async () => {
            await attempt(() => vu.get('/nope', {name: 'Missing'}));
            await attempt(() => vu.get('/api/home', {name: 'Wrong value', check: {jsonpath: '$.title', equals: 'Bank'}}));
            await attempt(() => vu.get('/api/home', {name: 'No match', extract: {x: {regex: 'zzz(.)', required: true}}}));
            await attempt(() => vu.get('/slow', {name: 'Too slow'}));
        });
        await attempt(() => vu.get('http://127.0.0.1:1/', {name: 'Refused'}));
        "#,
    );
    let mut plan = single(&server(), main, once(1));
    plan["profiles"]["local"]["http"]["responseTimeout"] = json!("100ms");
    let summary = run("failing", &plan, options());
    for name in ["Missing", "Wrong value", "No match", "Too slow", "Refused"] {
        assert_eq!(
            count(&summary, Kind::Request, name),
            (1, 1),
            "{name}\n{summary}"
        );
    }
    assert_eq!(count(&summary, Kind::Transaction, "Broken"), (1, 1));
    let text = summary.to_string();
    for reason in [
        "status 404",
        "expected `Bank`",
        "found nothing: extractor x",
        "no complete response within",
        "cannot connect",
    ] {
        assert!(text.contains(reason), "missing `{reason}` in\n{text}");
    }
}

#[test]
fn duration_pacing_and_open_model_hold_their_rate() {
    let ping = common::flow("await vu.get('/api/home', {name: 'Ping'});");
    let arrive = common::flow("await vu.get('/api/home', {name: 'Arrive'});");
    let test = json!({"duration": "2s", "flows": [{"flow": "ping", "pacing": "100ms", "stages": [{"users": 5}]}, {"flow": "arrive", "model": "open", "stages": [{"rate": "20/s"}]}]});
    let summary = run(
        "rates",
        &common::plan(&server(), &[("ping", ping), ("arrive", arrive)], test),
        options(),
    );
    // A request still in flight when the duration ends is interrupted, not failed.
    assert_eq!(summary.errors(), 0, "{summary}");
    // 5 users, one request per 100 ms for 2 s: about 100. 20 arrivals a second for 2 s: about 40.
    let (pings, _) = count(&summary, Kind::Request, "Ping");
    let (arrivals, _) = count(&summary, Kind::Request, "Arrive");
    assert!((90..=105).contains(&pings), "pings {pings}\n{summary}");
    assert!(
        (35..=41).contains(&arrivals),
        "arrivals {arrivals}\n{summary}"
    );
    assert!(summary.elapsed.as_secs_f64() < 3.0);
}

#[test]
fn scripts_hooks_and_conditions_run_per_user() {
    let main = common::flow_on_error(
        "continue",
        r#"
        const email = 'user' + vu.id + '@example.com';
        const iban = 'NL91 ABNA 0417 1643 00';
        await vu.post('/api/checkout', {
            name: 'Pay',
            headers: {'X-Iban': iban},
            json: {email, iban},
            extract: {orderId: {jsonpath: '$.id'}},
            after(response, sample) {
                if (response.status !== 201) sample.fail('checkout answered ' + response.status);
                vu.vars.kind = response.header('content-type');
            },
        });
        if (vu.vars.kind === 'application/json') {
            await vu.get(`/api/orders/${vu.vars.orderId}`, {name: 'Order status', check: {jsonpath: '$.status', equals: 'paid'}});
        } else {
            await vu.get('/nope', {name: 'Never'});
        }
        for (let page = 0; page < 3; page++) {
            await vu.get('/api/products', {name: 'Page', query: {page}});
        }
        await vu.get('/api/home', {name: 'Refused by script', after(response, sample) { sample.fail('title was ' + response.json().title); }});
        undefinedFunction();
        "#,
    );
    let plan = single(
        &server(),
        main,
        json!({"duration": "30s", "flows": [{"flow": "main", "loops": 2, "stages": [{"users": 3}]}]}),
    );
    let summary = run("scripted", &plan, options());
    // 3 users x 2 iterations.
    assert_eq!(count(&summary, Kind::Request, "Pay"), (6, 0), "{summary}");
    assert_eq!(
        count(&summary, Kind::Request, "Order status"),
        (6, 0),
        "{summary}"
    );
    assert_eq!(count(&summary, Kind::Request, "Page"), (18, 0), "{summary}");
    assert_eq!(
        count(&summary, Kind::Request, "Refused by script"),
        (6, 6),
        "{summary}"
    );
    assert!(
        !summary
            .entries
            .contains_key(&(Kind::Request, "Never".to_owned()))
    );
    let text = summary.to_string();
    assert!(text.contains("title was Shop"), "{text}");
    // The uncaught ReferenceError ends each iteration; it is a flow error, not an HTTP sample.
    assert_eq!(summary.script_errors, 6, "{text}");
}

#[test]
fn uploads_and_character_sets_go_out_as_a_browser_sends_them() {
    let dir = common::temp_dir("uploads");
    // Bytes that look like multipart framing must pass through untouched.
    std::fs::write(dir.join("photo.bin"), b"ab\r\n--cd\0").unwrap();
    let main = common::flow(
        r#"
        const who = 'Anna';
        await vu.post('/echo', {
            name: 'Upload',
            body: {multipart: {
                fields: {title: `Photo of ${who}`, count: '2'},
                files: [{name: 'photo', file: 'photo.bin', contentType: 'image/png', filename: `${who}.png`}],
            }},
            check: [
                {contains: 'multipart/form-data; boundary=----BreakTestBoundary'},
                {jsonpath: '$.parts[0].name', equals: 'title'},
                {jsonpath: '$.parts[0].size', equals: 13},
                {jsonpath: '$.parts[0].headers', equals: 1},
                {jsonpath: '$.parts[2].name', equals: 'photo'},
                {jsonpath: '$.parts[2].filename', equals: 'Anna.png'},
                {jsonpath: '$.parts[2].contentType', equals: 'image/png'},
                {jsonpath: '$.parts[2].size', equals: 9},
            ],
        });
        await vu.post('/echo', {
            name: 'Upload with every header',
            body: {multipart: {browserCompatible: false, fields: {title: 'plain'}}},
            check: {jsonpath: '$.parts[0].headers', equals: 3},
        });
        await vu.post('/echo', {
            name: 'Latin form',
            encoding: 'ISO-8859-1',
            body: {form: {name: 'café au lait'}},
            check: [
                {contains: 'application/x-www-form-urlencoded; charset=ISO-8859-1'},
                // name=caf%E9+au+lait : the e-acute is one byte in ISO-8859-1.
                {jsonpath: '$.hex', equals: '6e616d653d6361662545392b61752b6c616974'},
            ],
        });
        await vu.post('/echo', {
            name: 'Latin text',
            encoding: 'windows-1252',
            headers: {'Content-Type': 'text/plain'},
            body: 'café',
            check: [{jsonpath: '$.hex', equals: '636166e9'}, {contains: 'text/plain; charset=windows-1252'}],
        });
        await vu.post('/echo', {name: 'Default is UTF-8', body: 'café', check: {jsonpath: '$.hex', equals: '636166c3a9'}});
        "#,
    );
    let loaded = common::load(&dir, &single(&server(), main, once(1)));
    let summary = common::run(&loaded, "test");
    assert_eq!(summary.errors(), 0, "{summary}");
    assert_eq!(summary.requests(), 5);
}

/// A forward proxy that insists on the credentials `proxyuser:proxypass` and holds the CONNECT
/// handshake to `stall.invalid:443` until the client times it out.
fn proxy() -> ForwardProxy {
    // Base64 of proxyuser:proxypass.
    ForwardProxy::start_with(
        Some("cHJveHl1c2VyOnByb3h5cGFzcw=="),
        Some("stall.invalid:443"),
    )
}

#[test]
fn proxy_fixed_hosts_keep_alive_and_connect_timeout() {
    let base = server();
    let port: u16 = base.rsplit(':').next().unwrap().parse().unwrap();
    let proxy = proxy();
    let proxy_port = proxy.port();
    // `direct.test` does not exist in DNS: the plan gives it an address, and it bypasses the proxy.
    let main = common::flow_on_error(
        "continue",
        r#"
        await vu.get('/headers', {name: 'Via proxy', check: {jsonpath: '$.host', equals: '127.0.0.1:PORT'}});
        await vu.get('http://direct.test:PORT/headers', {name: 'Direct', check: {jsonpath: '$.host', equals: 'direct.test:PORT'}});
        await vu.get('/headers', {name: 'Closing', keepAlive: false, check: {jsonpath: '$.connection', equals: 'close'}});
        await vu.get('/headers', {name: 'Kept', check: {status: 200}});
        try { await vu.get('https://stall.invalid/', {name: 'Unreachable', connectTimeout: '300ms'}); } catch (e) {}
        "#
        .replace("PORT", &port.to_string())
        .as_str(),
    );
    let mut plan = single(&format!("http://127.0.0.1:{port}"), main, once(2));
    plan["profiles"]["local"]["http"]["hosts"] = json!({"direct.test": "127.0.0.1"});
    plan["profiles"]["local"]["http"]["proxy"] = json!({"url": format!("http://127.0.0.1:{proxy_port}"), "username": "proxyuser", "password": "proxypass", "exclude": ["direct.test"]});
    let summary = run("connections", &plan, options());
    for name in ["Via proxy", "Direct", "Closing", "Kept"] {
        assert_eq!(
            count(&summary, Kind::Request, name),
            (2, 0),
            "{name}\n{summary}"
        );
    }
    // Three proxied requests per iteration; the direct one never reached the proxy.
    assert!(proxy.served() >= 2);
    assert_eq!(count(&summary, Kind::Request, "Unreachable"), (2, 2));
    assert!(summary.to_string().contains("timed out"), "{summary}");
    assert!(
        summary.elapsed.as_secs_f64() < 5.0,
        "the connect timeout of 300 ms was not applied: {summary}"
    );
}

#[test]
fn authorization_works_per_user() {
    let base = server();
    let main = common::flow(
        r#"
        await vu.get('/auth/basic', {name: 'Basic', check: {jsonpath: '$.user', equals: 'anna'}});
        await vu.get('/auth/digest', {name: 'Digest', check: {jsonpath: '$.user', equals: 'anna'}});
        await vu.get('/auth/digest', {name: 'Digest again', check: {status: 200}});
        await vu.get('/api/home', {name: 'No credentials here', check: {status: 200}});
        "#,
    );
    let mut plan = single(&base, main, once(1));
    plan["profiles"]["local"]["variables"] = json!({"user": "anna"});
    plan["profiles"]["local"]["http"]["auth"] = json!([
        {"url": format!("{base}/auth/basic"), "username": "${user}", "password": "secret"},
        {"url": format!("{base}/auth/digest"), "username": "anna", "password": "secret", "mechanism": "digest"},
    ]);
    let summary = run("managers", &plan, options());
    assert_eq!(summary.errors(), 0, "{summary}");
    assert_eq!(summary.requests(), 4);
}

/// BreakTest does not emulate a browser cache: every request reaches the server as written,
/// every iteration. Conditional headers are ordinary headers; none are added or dropped.
#[test]
fn conditional_requests_are_sent_as_written_every_iteration() {
    let main = common::flow(
        r#"
        await vu.get('/conditional/tag', {name: 'Tag without validator', check: {status: 200}});
        await vu.get('/conditional/tag', {name: 'Tag again without validator', check: {status: 200}});
        await vu.get('/conditional/tag', {name: 'Tag with validator', headers: {'If-None-Match': '"v1"'}, check: {status: 304}});
        await vu.get('/conditional/fresh', {name: 'Fresh', check: {status: 200}});
        await vu.get('/conditional/fresh', {name: 'Fresh again', check: {status: 200}});
        await vu.get('/headers', {
            name: 'Headers as written',
            headers: {'If-None-Match': '"v1"', 'If-Modified-Since': 'Tue, 10 Nov 2026 10:00:00 GMT', 'Cache-Control': 'max-age=0'},
            check: [
                {jsonpath: "$['if-none-match']", equals: '"v1"'},
                {jsonpath: "$['if-modified-since']", equals: 'Tue, 10 Nov 2026 10:00:00 GMT'},
                {jsonpath: "$['cache-control']", equals: 'max-age=0'},
            ],
        });
        await vu.get('/headers', {name: 'Nothing added', check: [{not: {jsonpath: "$['if-none-match']"}}, {not: {jsonpath: "$['if-modified-since']"}}]});
        "#,
    );
    let summary = run("as-recorded", &single(&server(), main, once(3)), options());
    assert_eq!(summary.errors(), 0, "{summary}");
    for name in [
        "Tag without validator",
        "Tag again without validator",
        "Tag with validator",
        "Fresh",
        "Fresh again",
        "Headers as written",
        "Nothing added",
    ] {
        assert_eq!(
            count(&summary, Kind::Request, name),
            (3, 0),
            "{name}\n{summary}"
        );
    }
}

/// The browser-cache settings were removed; a plan that still has one says what to do.
#[test]
fn removed_cache_settings_fail_with_a_clear_message() {
    let flow = || common::flow("await vu.get('/');");
    let overridden = |http: Value| {
        let mut flow = flow();
        flow["overrides"] = json!({ "http": http });
        flow
    };
    let plans = [
        (
            "profiles.local.http.cache",
            json!({"local": {"http": {"baseUrl": "http://x.test", "cache": true}}}),
            flow(),
            "cache",
        ),
        (
            "profiles.local.http.cacheExpires",
            json!({"local": {"http": {"baseUrl": "http://x.test", "cacheExpires": false}}}),
            flow(),
            "cacheExpires",
        ),
        (
            "flows.main.overrides.http.cache",
            json!({"local": {"http": {"baseUrl": "http://x.test"}}}),
            overridden(json!({"cache": true})),
            "cache",
        ),
        (
            "flows.main.overrides.http.cacheExpires",
            json!({"local": {"http": {"baseUrl": "http://x.test"}}}),
            overridden(json!({"cacheExpires": true})),
            "cacheExpires",
        ),
    ];
    let dir = common::temp_dir("removed-cache");
    for (place, profiles, flow, key) in plans {
        let plan = json!({"version": 3, "name": "Old", "profiles": profiles, "flows": {"main": flow}, "tests": {"one": {"duration": "1s", "flows": [{"flow": "main", "loops": 1}]}}});
        let loaded = bt_plan::from_json(&dir.join("plan.json"), &plan);
        let expected = format!(
            "`{key}` was removed: BreakTest no longer emulates a browser cache; delete this key"
        );
        let found = loaded
            .diagnostics
            .iter()
            .find(|d| d.severity == bt_plan::Severity::Error && d.message == expected);
        let found = found
            .unwrap_or_else(|| panic!("{place}: no clear error; got {:?}", loaded.diagnostics));
        assert_eq!(found.path, place, "{place}");
    }
}

#[test]
fn csv_contains_every_request_and_transaction() {
    let dir = common::temp_dir("csv-e2e");
    let path = dir.join("results.csv");
    let opts = options().sink(std::sync::Arc::new(bt_writer_csv::Sink::new(path.clone())));
    let summary = run("csv-results", &shop(&server()), opts);
    let count: u64 = summary.entries.values().map(|entry| entry.count).sum();
    assert_eq!(
        summary.csv_written.as_ref().unwrap().as_ref().unwrap(),
        &count
    );
    let contents = std::fs::read_to_string(&path).unwrap();
    assert_eq!(contents.lines().count() as u64, count + 1);
    assert!(contents.contains(",request,Home,Open homepage,true,200,"));
    assert!(contents.contains(",transaction,Open homepage,,true,,"));
}

#[test]
fn profile_headers_merge_case_insensitively_before_request_headers() {
    let main = common::flow(
        r#"
        await vu.get('/headers', {name: 'Profile headers', check: [{jsonpath: '$["x-shared"]', equals: 'default'}, {jsonpath: '$["x-default"]', equals: 'retained'}]});
        await vu.get('/headers', {name: 'Request override', headers: {'x-SHARED': 'request'}, check: [{jsonpath: '$["x-shared"]', equals: 'request'}, {jsonpath: '$["x-default"]', equals: 'retained'}]});
        "#,
    );
    let mut plan = single(&server(), main, once(1));
    plan["profiles"]["local"]["headers"] = json!({"X-Shared": "default", "X-Default": "retained"});
    let summary = run("header-order", &plan, options());
    assert_eq!(summary.requests(), 2);
    assert_eq!(summary.errors(), 0);
}

#[test]
fn runtime_sleep_waits_in_runs_but_not_validation() {
    let base = server();
    let main = common::flow(
        "await vu.sleep(vu.vars.pause + 'ms');\nawait vu.get('/api/home', {name: 'After pause'});",
    );
    let plan = |pause: &str, unit: bool| {
        let main = if unit {
            main.clone()
        } else {
            common::flow(
                "await vu.sleep(vu.vars.pause);\nawait vu.get('/api/home', {name: 'After pause'});",
            )
        };
        let mut plan = single(&base, main, once(1));
        plan["profiles"]["local"]["variables"] = json!({"pause": pause});
        plan
    };
    let summary = run("dynamic-delay", &plan("120", true), options());
    assert_eq!(count(&summary, Kind::Request, "After pause"), (1, 0));
    assert!(summary.elapsed.as_millis() >= 120);
    // A very long duration makes accidental sleeping during validation apparent.
    let summary = run(
        "dynamic-delay-validation",
        &plan("3600000", true),
        options().validate(true),
    );
    assert_eq!(count(&summary, Kind::Request, "After pause"), (1, 0));
    assert!(summary.elapsed.as_secs() < 10);
    // An invalid duration fails the iteration before the request.
    let summary = run("dynamic-delay-invalid", &plan("invalid", true), options());
    assert_eq!(summary.script_errors, 1, "{summary}");
    assert!(
        !summary
            .entries
            .contains_key(&(Kind::Request, "After pause".into()))
    );
    // The failure says what is wrong with the value.
    let summary = run("dynamic-delay-unitless", &plan("5", false), options());
    assert_eq!(summary.script_errors, 1, "{summary}");
    assert!(
        !summary
            .entries
            .contains_key(&(Kind::Request, "After pause".into()))
    );
    // A validation run skips pauses but still checks their durations (unlike the old think
    // step, which did not evaluate them), so a bad value fails it too.
    let summary = run(
        "dynamic-delay-invalid-validation",
        &plan("5", false),
        options().validate(true),
    );
    assert_eq!(summary.script_errors, 1, "{summary}");
    assert!(
        !summary
            .entries
            .contains_key(&(Kind::Request, "After pause".into()))
    );
}

#[test]
fn native_extractors_and_brotli_need_no_javascript() {
    let main = common::flow(
        r#"
        await vu.get('/native-extract', {extract: {
            state: {regex: '[?&]state=([^&\\s]+)', from: 'headers'},
            hidden: {css: 'input[name="state"]', group: 'value'},
            tickets: {css: '.ticket', which: 'all'},
        }});
        await vu.get('/brotli', {extract: {token: {jsonpath: '$.token'}}, check: {contains: 'brotli-decoded'}});
        await vu.get('/headers', {
            name: 'Extracted values',
            headers: {'X-State': vu.vars.state, 'X-Hidden': vu.vars.hidden, 'X-Token': vu.vars.token},
            check: [
                {jsonpath: '$["x-state"]', equals: 'abc123'},
                {jsonpath: '$["x-hidden"]', equals: 'html&value'},
                {jsonpath: '$["x-token"]', equals: 'brotli-decoded'},
            ],
        });
        "#,
    );
    let summary = run(
        "native-extraction",
        &single(&server(), main, once(1)),
        options(),
    );
    assert_eq!(summary.requests(), 3);
    assert_eq!(summary.errors(), 0, "{summary}");
}

#[test]
fn sleeps_around_a_transaction_are_not_part_of_its_sample() {
    let base = server();
    let plan = |wait: &str| {
        let main = common::flow(&format!(
            "await vu.sleep('{wait}');\nawait vu.transaction('Timed', async () => {{ await vu.get('/api/home'); }});\nawait vu.sleep({{random: {{min: '{wait}', max: '{wait}'}}}});"
        ));
        single(&base, main, once(1))
    };
    let summary = run("transaction-timing", &plan("200ms"), options());
    assert_eq!(summary.errors(), 0, "{summary}");
    assert!(summary.elapsed.as_millis() >= 400);
    let tx = &summary.entries[&(Kind::Transaction, "Timed".into())];
    assert!(tx.max_ms() < summary.elapsed.as_secs_f64() * 1000.0 - 150.0);
    let summary = run(
        "transaction-timing-validation",
        &plan("1h"),
        options().validate(true),
    );
    assert_eq!(summary.errors(), 0);
    assert!(summary.elapsed.as_secs() < 10);
}

#[test]
fn profile_templates_call_functions() {
    let main = common::flow(
        r#"
        await vu.get('/headers', {name: 'Functions', check: [
            {jsonpath: '$["x-upper"]', equals: 'ANNA'},
            {jsonpath: '$["x-nested"]', equals: 'aanna-X, Y'},
        ]});
        "#,
    );
    let plan = |upper: &str, upper_args: &str| {
        let mut plan = single(
            &server(),
            main.clone(),
            json!({"duration": "30s", "flows": [{"flow": "main", "loops": 2, "stages": [{"users": 2}]}]}),
        );
        plan["profiles"]["local"]["variables"] = json!({"name": "Anna", "count": "2"});
        plan["profiles"]["local"]["headers"] = json!({
            "X-Upper": format!("${{{upper}(${{name}})}}"),
            "X-Nested": format!("${{lower(${{upper(a${{name}})}})}}-${{upper({upper_args})}}"),
        });
        plan
    };
    let summary = run("template-functions", &plan("upper", "'x, y'"), options());
    assert_eq!((summary.requests(), summary.errors()), (4, 0), "{summary}");

    // An unknown function and a wrong argument count are reported by the checker.
    let loaded = bt_plan::from_json(
        &common::temp_dir("template-check").join("plan.json"),
        &plan("nope", ""),
    );
    let messages: Vec<String> = loaded.diagnostics.iter().map(|d| d.to_string()).collect();
    assert!(
        messages
            .iter()
            .any(|m| m.contains("`nope` is not a function")),
        "{messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|m| m.contains("`upper` takes 1 argument")),
        "{messages:?}"
    );
}

#[test]
fn preflight_sends_cors_headers_and_times_both_modes() {
    use bt_test_support::{HttpServer, Response};
    let server = HttpServer::start(|r| match r.method.as_str() {
        "GET" => Response::ok("seed").header("Set-Cookie", "session=yes; Path=/"),
        "OPTIONS" => {
            std::thread::sleep(std::time::Duration::from_millis(80));
            Response::ok("")
                .status(204)
                .header("Set-Cookie", "session=no; Path=/")
        }
        _ => Response::ok("saved").status(201),
    });
    let flow = common::flow(
        r#"
        await vu.get('/seed');
        for (const mode of ['combined', 'separate']) {
            const opts = {name: mode, preflight: true, body: 'payload', query: {q: 'a b'},
                headers: {'X-App': 'yes'}, check: {status: 201}};
            if (mode === 'combined') opts.preflightSuffix = '';
            const response = await vu.post('/save', opts);
            if (response.request.method !== 'POST' || response.text() !== 'saved') throw Error('wrong response');
        }
    "#,
    );
    let mut plan = single(&server.base_url(), flow, once(1));
    plan["profiles"]["local"]["http"]["auth"] =
        json!([{"url":server.base_url(),"username":"user","password":"pass"}]);
    let summary = run("preflight", &plan, options());
    assert_eq!(summary.errors(), 0, "{summary}");
    assert_eq!(summary.script_errors, 0, "{summary}");
    let requests = server.requests();
    assert_eq!(requests.len(), 5);
    for [probe, main] in requests[1..].as_chunks::<2>().0 {
        assert_eq!(probe.method, "OPTIONS");
        assert_eq!(probe.target, "/save?q=a+b");
        assert_eq!(probe.target, main.target);
        assert!(probe.body.is_empty());
        assert_eq!(probe.header("origin"), Some(server.base_url().as_str()));
        assert_eq!(probe.header("access-control-request-method"), Some("POST"));
        assert_eq!(
            probe.header("access-control-request-headers"),
            Some("x-app")
        );
        for header in ["cookie", "authorization", "x-app", "content-length"] {
            assert_eq!(probe.header(header), None);
        }
        assert_eq!(main.method, "POST");
        assert_eq!(main.body_text(), "payload");
        assert_eq!(main.header("x-app"), Some("yes"));
        assert_eq!(main.header("cookie"), Some("session=yes"));
        assert!(main.header("authorization").is_some());
    }
    for name in ["combined", "separate", "separate_preflight"] {
        assert_eq!(count(&summary, Kind::Request, name), (1, 0));
    }
    assert!(
        !summary
            .entries
            .contains_key(&(Kind::Request, "combined_preflight".into()))
    );
    let stats = |name: &str| &summary.entries[&(Kind::Request, name.to_owned())];
    assert!(stats("combined").mean_ms() >= 79.0);
    assert!(stats("separate_preflight").mean_ms() >= 79.0);
    assert_eq!(
        stats("combined").received,
        stats("separate").received + stats("separate_preflight").received
    );
}

#[test]
fn preflight_errors_show_the_exchange_that_failed() {
    use bt_test_support::{HttpServer, Response};
    let server = HttpServer::start(|r| match (r.target.as_str(), r.method.as_str()) {
        ("/blocked", _) => Response::ok("denied")
            .status(302)
            .header("Location", "/elsewhere"),
        (_, "OPTIONS") => Response::ok("").status(204),
        _ => Response::ok("main failed").status(500),
    });
    let flow = common::flow_on_error(
        "continue",
        r#"
        for (const mode of ['combined', 'separate']) {
            for (const path of ['/blocked', '/failed']) {
                const response = await vu.post(path, {name: mode + path, preflight: true,
                    preflightSuffix: mode === 'combined' ? '' : '_options', followRedirects: true, body: 'sent'});
                const blocked = path === '/blocked';
                if (response.ok || response.status !== (blocked ? 302 : 500) ||
                    response.text() !== (blocked ? 'denied' : 'main failed') ||
                    response.request.method !== (blocked ? 'OPTIONS' : 'POST') ||
                    response.request.text() !== (blocked ? '' : 'sent')) throw Error('wrong failed exchange');
            }
        }
    "#,
    );
    let summary = run(
        "preflight-errors",
        &single(&server.base_url(), flow, once(1)),
        options().events(true).validate(true),
    );
    assert_eq!(summary.script_errors, 0, "{summary}");
    assert_eq!(server.requests().len(), 6);
    for name in [
        "combined/blocked",
        "separate/blocked_options",
        "combined/failed",
        "separate/failed",
    ] {
        assert_eq!(count(&summary, Kind::Request, name), (1, 1));
    }
    assert_eq!(
        count(&summary, Kind::Request, "separate/failed_options"),
        (1, 0)
    );
    assert!(
        !summary
            .entries
            .contains_key(&(Kind::Request, "separate/blocked".into()))
    );
}

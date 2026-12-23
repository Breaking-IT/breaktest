//! TypeScript async flow runtime parity against an in-process HTTP server.
//!
//! Most checks run inside the scripts: `check(condition, what)` fails the step with `what`,
//! which shows up in the summary's error reasons.

use bt_engine::{Options, Summary};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Response, service::service_fn};
use hyper_util::rt::TokioIo;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// `check` for inline scripts.
struct Fixture {
    dir: bt_test_support::TestDir,
    /// The server's base URL, as `http://127.0.0.1:port`.
    base: String,
    loaded: bt_plan::load::Loaded,
    /// Path and Cookie header of every request the server saw.
    seen: Arc<Mutex<Vec<(String, String)>>>,
    /// Path, traceparent and `x-*` headers of every request the server saw.
    custom: Arc<Mutex<Vec<(String, Vec<(String, String)>)>>>,
    /// Requests to `/wait` (answered after 200 ms) in flight now, and the most at once.
    waiting: Arc<[AtomicUsize; 2]>,
}

fn respond(path: &str) -> hyper::Response<Full<Bytes>> {
    if let Some(owner) = path.strip_prefix("/events/") {
        let events = (0..3)
            .map(|i| format!("id: {i}\ndata: {owner}\n\n"))
            .collect::<String>();
        return Response::builder()
            .header("content-type", "text/event-stream")
            .body(Full::new(Bytes::from(events)))
            .unwrap();
    }
    if path == "/large" {
        // One byte over the 16 MiB body limit.
        return Response::new(Full::new(Bytes::from(vec![b'x'; 16 * 1024 * 1024 + 1])));
    }
    let mut response = Response::builder();
    let body: &'static [u8] = match path {
        "/xml" => b"<shop><item id=\"1\" kind=\"book\"><name>Dune</name><price>9.50</price></item><item id=\"2\"><name>Emma</name><price>4</price></item></shop>",
        "/json" => {
            response = response.header("content-type", "application/json").header("x-trace", "abc").header("x-multi", "a").header("x-multi", "b");
            br##"{"order": {"id": 42, "lines": [1, 2]}}"##
        }
        "/login" => {
            response = response.header("set-cookie", "session=s3cr3t; Path=/");
            b"welcome"
        }
        "/missing" => {
            response = response.status(404);
            b"no"
        }
        _ => b"ok",
    };
    response.body(Full::new(Bytes::from_static(body))).unwrap()
}

/// The plan of the one flow `main` running `source` (a `"use flow"` module), given as data
/// and loaded as data: the plan a TypeScript flow becomes. Test `test` runs `workload` (its
/// entry of `flows`). The flow goes on after a failed step, as the checks in its scripts expect.
fn flow_fixture(source: &str, workload: serde_json::Value) -> Fixture {
    fixture_of(|dir, address| {
        let mut main = bt_plan::json::script_flow(source);
        main["onError"] = serde_json::json!("continue");
        let plan = serde_json::json!({
            "version": 3,
            "name": "Script API",
            "profiles": {"local": {"http": {"baseUrl": format!("http://{address}")}}},
            "flows": {"main": main},
            "tests": {"test": {"duration": "1m", "flows": [workload]}},
        });
        bt_plan::from_json(&dir.join("plan.json"), &plan)
    })
}

/// The server and a folder for the plan `load` makes, given the server's address.
fn fixture_of(
    load: impl FnOnce(&std::path::Path, std::net::SocketAddr) -> bt_plan::load::Loaded,
) -> Fixture {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let custom = Arc::new(Mutex::new(Vec::new()));
    let custom_log = custom.clone();
    let waiting = Arc::new([AtomicUsize::new(0), AtomicUsize::new(0)]);
    let waiting_log = waiting.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                tx.send(listener.local_addr().unwrap()).unwrap();
                loop {
                    let (stream, _) = listener.accept().await.unwrap();
                    let log = log.clone();
                    let custom_log = custom_log.clone();
                    let waiting_log = waiting_log.clone();
                    tokio::spawn(async move {
                        let _ = hyper_util::server::conn::auto::Builder::new(
                            hyper_util::rt::TokioExecutor::new(),
                        )
                        .serve_connection(
                            TokioIo::new(stream),
                            service_fn(move |r: hyper::Request<hyper::body::Incoming>| {
                                let cookie = r
                                    .headers()
                                    .get("cookie")
                                    .and_then(|v| v.to_str().ok())
                                    .unwrap_or("")
                                    .to_owned();
                                log.lock().unwrap().push((r.uri().to_string(), cookie));
                                let own = r
                                    .headers()
                                    .iter()
                                    .filter(|(n, _)| {
                                        n.as_str().starts_with("x-") || n.as_str() == "traceparent"
                                    })
                                    .map(|(n, v)| {
                                        (n.to_string(), v.to_str().unwrap_or("").to_owned())
                                    })
                                    .collect();
                                custom_log.lock().unwrap().push((r.uri().to_string(), own));
                                let slow = r.uri().path() == "/slow";
                                let wait = r.uri().path() == "/wait";
                                let waiting = waiting_log.clone();
                                let response = respond(r.uri().path());
                                let echo = r.uri().path() == "/echo";
                                async move {
                                    // Consume the full upload before replying on this persistent connection.
                                    let body = r.into_body().collect().await?.to_bytes();
                                    if slow {
                                        tokio::time::sleep(std::time::Duration::from_secs(10))
                                            .await;
                                    }
                                    if wait {
                                        let now = waiting[0].fetch_add(1, Ordering::SeqCst) + 1;
                                        waiting[1].fetch_max(now, Ordering::SeqCst);
                                        tokio::time::sleep(std::time::Duration::from_millis(200))
                                            .await;
                                        waiting[0].fetch_sub(1, Ordering::SeqCst);
                                    }
                                    let response = if echo {
                                        Response::builder()
                                            .header("content-type", "application/json")
                                            .body(Full::new(body))
                                            .unwrap()
                                    } else {
                                        response
                                    };
                                    Ok::<_, hyper::Error>(response)
                                }
                            }),
                        )
                        .await;
                    });
                }
            })
    });
    let dir = bt_test_support::TestDir::new("engine-typescript-flow");
    let address = rx.recv().unwrap();
    let loaded = load(&dir, address);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    Fixture {
        dir,
        base: format!("http://{address}"),
        loaded,
        seen,
        custom,
        waiting,
    }
}

fn run(f: &Fixture) -> Summary {
    run_with_csv(f, None)
}

fn run_with_csv(f: &Fixture, csv: Option<PathBuf>) -> Summary {
    let options = {
        let mut options = Options::new().test("test").workers(1).quiet(true);
        if let Some(path) = csv {
            options = options.sink(std::sync::Arc::new(bt_writer_csv::Sink::new(path)));
        }
        options
    };
    bt_engine::run(Arc::new(bt_engine::compile(&f.loaded).unwrap()), &options).unwrap()
}

/// Every error reason of the run, for assertion messages.
fn reasons(s: &Summary) -> Vec<String> {
    s.entries
        .iter()
        .flat_map(|((_, name), stats)| stats.reasons.keys().map(move |r| format!("{name}: {r}")))
        .collect()
}

fn assert_clean(s: &Summary) {
    assert_eq!(s.errors(), 0, "{:#?}", reasons(s));
    assert_eq!(s.script_errors, 0, "script failures");
}

fn paths(f: &Fixture) -> Vec<String> {
    f.seen
        .lock()
        .unwrap()
        .iter()
        .map(|(path, _)| path.clone())
        .collect()
}

/// A plan whose flow `main` runs `code` once.
fn js(code: &str) -> Fixture {
    flow_fixture(
        &bt_plan::json::flow_script(code),
        serde_json::json!({"flow": "main", "loops": 1}),
    )
}
#[test]
fn jmx_date_and_transaction_timing_modes_run_in_typescript() {
    let f = js(r#"
        if (timeShift('yyyy-MM-dd','-P30D','2024-03-30') !== '2024-02-29') throw Error('date shift');
        await vu.transaction('sum', async () => {
            await vu.transaction('nested', async () => vu.sample('one', 17));
            await vu.sleep('40ms');
            vu.sample('two', 25);
        }, { timing: 'sumSamples' });
        await vu.transaction('wall', async () => {
            await vu.transaction('without pauses', async () => {
                await vu.parallel([() => vu.sleep('50ms'), () => vu.sleep('50ms')]);
            }, { timing: 'excludeTimers' });
        });
    "#);
    let s = run(&f);
    assert_clean(&s);
    let report = s.to_json();
    let elapsed = |name| {
        report["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == name)
            .unwrap()["avgMs"]
            .as_f64()
            .unwrap()
    };
    assert_eq!(elapsed("sum"), 42.0);
    assert!(elapsed("wall") - elapsed("without pauses") >= 40.0);
}

#[test]
fn custom_metrics_keep_the_supplied_time_and_obey_retry_reporting() {
    let f = js(r#"
        let tries = 0;
        await vu.transaction("decode", async () => {
            await vu.retry({times: 2, report: "last"}, async () => {
                vu.sample("decode", 12 + tries, new Date(123456789));
                if (++tries === 1) throw new Error("again");
            });
        });
        vu.sample("zero", 0);
        for (const args of [["", 0], ["bad", -1], ["bad", NaN], ["bad", 1, null], ["bad", 1, new Date(NaN)]]) {
            let threw = false;
            try { vu.sample(...args); } catch { threw = true; }
            if (!threw) throw new Error("invalid metric accepted");
        }
    "#);
    let csv = f.dir.join("metrics.csv");
    let now_ms = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    };
    let before = now_ms();
    let summary = run_with_csv(&f, Some(csv.clone()));
    assert_clean(&summary);
    assert_eq!(summary.requests(), 0);
    let rows = std::fs::read_to_string(csv).unwrap();
    let mut lines = rows.lines();
    let scale = if lines.next().unwrap().starts_with("end_time_unix_us") {
        1000
    } else {
        1
    };
    let metrics: Vec<_> = lines
        .map(|line| line.split(',').collect::<Vec<_>>())
        .filter(|row| row[1] == "custom")
        .collect();
    assert_eq!(metrics.len(), 2, "{rows}");
    assert_eq!(metrics[0][0], (123456789 * scale).to_string());
    assert_eq!(&metrics[0][2..4], &["decode", "decode"]);
    assert_eq!(metrics[0][6], (13 * scale).to_string());
    assert_eq!(metrics[1][6], "0");
    let recorded = metrics[1][0].parse::<u128>().unwrap() / scale;
    assert!((before..=now_ms()).contains(&recorded));
    assert!(
        summary.to_json()["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["kind"] == "custom" && row["name"] == "decode" && row["avgMs"] == 13.0)
    );
}

/// A transaction's sent and received bytes are the sums over every request and custom sample
/// in it, nested transactions' included once: a nested transaction's bytes reach its parent
/// through its own samplers, not a second time through its row. A `retry` attempt that is not
/// reported adds nothing.
#[test]
fn transaction_bytes_sum_their_samplers_once() {
    let f = js(r#"
        await vu.transaction('outer', async () => {
            await vu.get('/json', {name: 'outer-request'});
            vu.sample('outer-sample', 1, {sentBytes: 100, receivedBytes: 1000});
            await vu.transaction('inner', async () => {
                vu.sample('inner-sample', 1, {sentBytes: 20, receivedBytes: 300});
                await vu.transaction('innermost', async () => {
                    await vu.get('/xml', {name: 'innermost-request'});
                    vu.sample('innermost-sample', 1, {sentBytes: 3, receivedBytes: 40});
                });
            });
            await vu.parallel([
                () => vu.transaction('left', async () => { vu.sample('left-sample', 1, {sentBytes: 5, receivedBytes: 6}); }),
                () => vu.transaction('right', async () => { await vu.get('/login', {name: 'right-request'}); }),
            ]);
            let tries = 0;
            await vu.retry({times: 1, report: 'last'}, async () => {
                const n = ++tries;
                vu.sample('retried', 1, {sentBytes: 1000 * n, receivedBytes: 10000 * n});
                if (n === 1) throw new Error('again');
            });
        });
        vu.sample('outside', 1, {sentBytes: 9, receivedBytes: 9});
    "#);
    let csv = f.dir.join("bytes.csv");
    let summary = run_with_csv(&f, Some(csv.clone()));
    assert_clean(&summary);
    let rows = std::fs::read_to_string(csv).unwrap();
    // kind, name, transaction, sent, received
    let rows: Vec<(String, String, String, u64, u64)> = rows
        .lines()
        .skip(1)
        .map(|line| {
            let row: Vec<_> = line.split(',').collect();
            let bytes = |i: usize| row[i].parse::<u64>().unwrap();
            (
                row[1].to_owned(),
                row[2].to_owned(),
                row[3].to_owned(),
                bytes(9),
                bytes(10),
            )
        })
        .collect();
    let parent_of = |name: &str| {
        rows.iter()
            .find(|(kind, n, ..)| kind == "transaction" && n == name)
            .map(|(.., parent, _, _)| parent.clone())
    };
    // Whether transaction `tx` is `within` or nested in it, at any depth.
    let inside = |mut tx: String, within: &str| loop {
        if tx == within {
            return true;
        }
        match parent_of(&tx) {
            Some(parent) if !parent.is_empty() => tx = parent,
            _ => return false,
        }
    };
    let transactions: Vec<_> = rows.iter().filter(|r| r.0 == "transaction").collect();
    assert_eq!(transactions.len(), 5, "{rows:#?}");
    for (_, name, _, sent, received) in &transactions {
        let samplers = rows
            .iter()
            .filter(|(kind, _, tx, ..)| kind != "transaction" && inside(tx.clone(), name));
        let expected = samplers.fold((0, 0), |(s, r), row| (s + row.3, r + row.4));
        assert_eq!((*sent, *received), expected, "{name}: {rows:#?}");
        let stats = &summary.entries[&(bt_engine::Kind::Transaction, name.clone())];
        assert_eq!(
            (stats.sent, stats.received),
            expected,
            "{name} in the summary"
        );
    }
    let total = |name: &str| {
        let row = transactions.iter().find(|r| r.1 == name).unwrap();
        (row.3, row.4)
    };
    assert_eq!(total("left"), (5, 6));
    // HTTP requests sent and received something; the samples add exactly their own bytes.
    let (sent, received) = total("outer");
    let http: Vec<_> = rows.iter().filter(|r| r.0 == "request").collect();
    assert_eq!(http.len(), 3);
    assert!(http.iter().all(|r| r.3 > 0 && r.4 > 0), "{http:#?}");
    let http = http
        .iter()
        .fold((0, 0), |(s, r), row| (s + row.3, r + row.4));
    assert_eq!(sent, http.0 + 100 + 20 + 3 + 5 + 2000);
    assert_eq!(received, http.1 + 1000 + 300 + 40 + 6 + 20000);
}

#[test]
fn custom_fractional_milliseconds_follow_run_precision() {
    use bt_plan::model::MetricsPrecision::{Microseconds, Milliseconds};
    let mut f = js(r#"vu.sample("decode", 12.5);"#);
    for (precision, expected_ms, csv_value) in
        [(Milliseconds, 13.0, "13"), (Microseconds, 12.5, "12500")]
    {
        f.loaded
            .plan
            .as_mut()
            .unwrap()
            .tests
            .get_mut("test")
            .unwrap()
            .metrics_precision = precision;
        let csv = f.dir.join(format!("{precision:?}.csv"));
        let summary = run_with_csv(&f, Some(csv.clone()));
        assert_clean(&summary);
        assert_eq!(summary.to_json()["rows"][0]["avgMs"], expected_ms);
        let contents = std::fs::read_to_string(csv).unwrap();
        let row: Vec<_> = contents.lines().nth(1).unwrap().split(',').collect();
        assert_eq!(row[3], "");
        assert_eq!(row[6], csv_value);
    }
}

#[test]
fn custom_metric_outcomes_and_optional_fields() {
    use bt_engine::Kind;
    let f = js(r#"
        vu.sample("reported failure", 12, false, {error: "bad input", timestamp: new Date(1234)});
        vu.sample("override", 12, true, {status: 404});
        vu.sample("status only", 12, {status: 504});
        vu.sample("status and time", 12, false, {timestamp:2345, status:599});
        vu.sample("with fields", 12, {status:100, latencyMs:3, sentBytes:17});
        vu.sample("explicit failure", 12, false);
        vu.sample("omitted flag", 12, undefined, {error:"metadata only"});
        for (const options of [{successful:false}, {error:null}, {status:99}, {status:600},
                               {status:200.1}, {status:"200"}, {status:65736}, {status:200,unknown:true}, {latencyMs:NaN},
                               {connectMs:-1}, {sentBytes:0.5}, {receivedBytes:-1}, {unknown:true}]) {
            let threw = false;
            try { vu.sample("invalid", 0, options); } catch { threw = true; }
            if (!threw) throw new Error("accepted " + JSON.stringify(options));
        }
    "#);
    let csv = f.dir.join("fields.csv");
    let summary = run_with_csv(&f, Some(csv.clone()));
    assert_eq!(summary.script_errors, 0);
    assert_eq!(summary.requests(), 0);
    assert_eq!(summary.errors(), 3);
    assert_eq!(
        summary.entries[&(Kind::Custom, "status only".into())].errors,
        0
    );
    assert_eq!(
        summary.entries[&(Kind::Custom, "override".into())].errors,
        0
    );
    let rows = std::fs::read_to_string(csv).unwrap();
    assert!(rows.contains("1234,custom,reported failure,,false,,12,0,,0,0,bad input"));
    assert!(rows.contains("custom,override,,true,404,12"));
    assert!(rows.contains("2345,custom,status and time,,false,599,12"));
    assert!(rows.contains("custom,with fields,,true,100,12,3,,17,0"));
}

#[test]
fn native_requests_parallel_extraction_and_after() {
    let f = js(r#"
        await vu.transaction("checkout", async () => {
            const [a,b] = await vu.parallel([
                () => vu.get('/json', {extract:{id:{jsonpath:'$.order.id'}}, check:{status:200}, after(r,s){ if(r.extracted.id!=='42') s.fail('bad id'); }}),
                () => vu.get('/login', {check:{status:200}}),
            ], {concurrency:2});
            if(a.extracted.id !== '42' || b.status !== 200) throw new Error('bad results');
            await vu.post('/done', {json:{id:a.extracted.id},check:{status:200}});
        });
    "#);
    let s = run(&f);
    assert_clean(&s);
    assert_eq!(paths(&f).len(), 3);
}
/// TypeScript projects written by earlier importers read variables through `vars`
/// (`(globalThis as any).vars`): it is the flow's `vu.vars`.
#[test]
fn the_vars_global_of_earlier_imported_projects_is_vu_vars() {
    let f = js(r#"
        await vu.get('/json', {extract: {id: {jsonpath: '$.order.id'}}});
        if (vars.get('id') !== '42') throw new Error('get ' + vars.get('id'));
        vars.put('seen', 7);
        if (vu.vars.seen !== '7' || !vars.has('seen')) throw new Error('put');
        vars.remove('seen');
        if ('seen' in vu.vars || vars.get('seen') !== undefined) throw new Error('remove');
        await vu.get('/done');
    "#);
    assert_clean(&run(&f));
    assert_eq!(paths(&f), ["/json", "/done"]);
}
/// The same flow, given as plan data and as a real `breaktest.config.ts` project, runs the same:
/// the same requests in the same order, reported under the same names with the same results.
#[test]
fn a_flow_given_as_plan_data_runs_as_the_typescript_project_does() {
    let code = r#"
        await vu.transaction("checkout", async () => {
            const a = await vu.get('/json', {extract:{id:{jsonpath:'$.order.id'}}, check:{status:200}});
            if(a.extracted.id !== '42') throw new Error('bad id');
            await vu.post('/done', {json:{id:a.extracted.id},check:{status:200}});
        });
        await vu.get('/missing', {check:{status:404}});
    "#;
    let data = js(code);
    let project = ts_flow("continue", code);
    let (from_data, from_project) = (run(&data), run(&project));
    assert_clean(&from_data);
    assert_clean(&from_project);
    assert_eq!(paths(&data), ["/json", "/done", "/missing"]);
    assert_eq!(paths(&data), paths(&project));
    assert_eq!(from_data.requests(), from_project.requests());
    assert_eq!(entries(&from_data), entries(&from_project));
}
#[test]
fn consumed_results_and_after_hooks_retain_bodies_even_with_legacy_policies() {
    let f = js(r#"
        await vu.get('/json',{name:'manual',after(r,s){
            if(r.json().order.id!==42) throw new Error('bad body');
            if(r.json()!==r.json()) throw new Error('body not cached');
            s.fail('manual failure');
        }});
        await vu.get('/json',{name:'unretained',response:'discard',after(r,s){r.text();}});
        const response=await vu.get('/json',{response:'keepOnError'});
        if(response.json().order.id!==42) throw new Error('missing assigned body');
        await vu.get('/done');
    "#);
    let s = run(&f);
    assert_eq!(s.errors(), 1, "{:?}", reasons(&s));
    assert_eq!(paths(&f).len(), 4);
    assert!(reasons(&s).iter().any(|r| r.contains("manual failure")));
}
#[test]
fn parallel_transactions_have_independent_parentage() {
    let f = js(r#"
        await vu.parallel([
            () => vu.transaction('left',async()=>{await vu.get('/json',{name:'left-request'});await vu.get('/done');}),
            () => vu.transaction('right',async()=>{await vu.get('/login',{name:'right-request'});}),
        ]);
    "#);
    assert_clean(&run(&f));
    assert_eq!(paths(&f).len(), 3);
}
#[test]
fn rejects_async_after_before_sending_request() {
    let f = js(r#"
        let caught=false;
        try { await vu.get('/json',{after:async()=>{}}); } catch(e) { caught=true; }
        if(!caught) throw new Error('async hook accepted');
        await vu.get('/done');
    "#);
    assert_clean(&run(&f));
    assert_eq!(paths(&f), vec!["/done"]);
}
#[test]
fn explicit_sleep_and_standard_promises() {
    let f = js(r#"
        await Promise.resolve();
        await vu.sleep('1ms');
        await Promise.all([vu.get('/json'),vu.get('/done')]);
    "#);
    assert_clean(&run(&f));
    assert_eq!(paths(&f).len(), 2);
}

#[test]
fn validation_events_include_dynamic_extractions_without_panicking() {
    let f = js(
        r#"await vu.get('/json',{extract:{id:{jsonpath:'$.order.id'}},check:{equals:'42',in:{variable:'id'}}});"#,
    );
    let options = Options::new()
        .test("test")
        .workers(1)
        .validate(true)
        .quiet(true)
        .events(true);
    let summary =
        bt_engine::run(Arc::new(bt_engine::compile(&f.loaded).unwrap()), &options).unwrap();
    assert_clean(&summary);
    assert_eq!(paths(&f).len(), 1);
}

/// A plan whose flow `main` is the module `source`, run twice.
fn js_module(source: &str) -> Fixture {
    flow_fixture(
        &format!("\"use flow\";\n{source}\n"),
        serde_json::json!({"flow": "main", "loops": 2, "newUserEachIteration": false}),
    )
}
#[test]
fn state_setup_teardown_and_expired_response_handles() {
    let f = js_module(
        r#"
        async function main(vu) {
            if(vu.state.count>0) {
                let expired=false;try{vu.state.previous.text();}catch(e){expired=String(e).includes('ResponseExpired');}
                if(!expired) throw new Error('previous response survived its iteration');
                expired=false;
                try { void vu.state.previous.status; } catch(e) { expired=String(e).includes('ResponseExpired'); }
                if(!expired) throw new Error('previous scalar survived its iteration');
            }
            vu.state.previous=await vu.get('/json');
            vu.state.previous.json();
            vu.state.count++;
        }
        main.__options={onError:'continue',state:()=>({count:0}),
            setup:async vu=>{await vu.get('/setup');},
            teardown:async vu=>{if(vu.state.count!==2)throw new Error('lost state');await vu.get('/teardown');}};
    "#,
    );
    assert_clean(&run(&f));
    assert_eq!(paths(&f), vec!["/setup", "/json", "/json", "/teardown"]);
}
#[test]
fn retry_last_buffers_failed_attempt_and_restores_transaction() {
    let f = js(r#"
        let count=0;
        await vu.transaction('retried',async()=>{
            const result=await vu.retry({times:1,report:'last'},async()=>{
                count++;await vu.get(count===1?'/missing':'/json',{name:'attempt'});return 42;
            });
            if(!result.ok || result.value!==42) throw new Error('retry result');
        });
    "#);
    let s = run(&f);
    assert_clean(&s);
    assert_eq!(paths(&f), vec!["/missing", "/json"]);
}
#[test]
fn unknown_native_checks_are_rejected_instead_of_ignored() {
    let f = js(r#"
        let rejected=false;try{await vu.get('/json',{check:{invented:true}});}catch(e){rejected=true;}
        if(!rejected)throw new Error('unknown check accepted');
        await vu.get('/done');
    "#);
    assert_clean(&run(&f));
    assert_eq!(paths(&f), vec!["/done"]);
}
#[test]
fn background_join_and_shared_user_state() {
    let f = js(r#"
        vu.state.ready=false;
        const branch=await vu.background({key:'fetch',onIterationEnd:'wait'},async bg=>{
            await bg.get('/json');bg.state.ready=true;
        });
        await vu.get('/login');await branch.join();
        if(!vu.state.ready)throw new Error('background state not shared');
        await vu.get('/done');
    "#);
    assert_clean(&run(&f));
    assert_eq!(paths(&f).len(), 3);
}
#[test]
fn csv_columns_are_own_properties_even_when_they_shadow_the_prototype() {
    let f = js(r#"
        const row = vu.csv('customers.csv');
        if (!Object.hasOwn(row, '__proto__') || row.__proto__ !== 'Alice' ||
            row.constructor !== 'Bob' || row.toString !== 'Carol') throw Error('missing CSV field');
    "#);
    std::fs::write(
        f.dir.join("customers.csv"),
        "__proto__,constructor,toString\nAlice,Bob,Carol\n",
    )
    .unwrap();
    assert_clean(&run(&f));
}

#[test]
fn csv_rows_have_explicit_user_scope() {
    let f = js(r#"
        const a=vu.csv('customers.csv',{sharing:'user'});
        const b=vu.csv('customers.csv',{sharing:'user'});
        if(a.name!=='Alice'||b.name!=='Bob')throw new Error('CSV order');
        await vu.get('/done');
    "#);
    std::fs::write(
        f.dir.join("customers.csv"),
        "name,email\nAlice,a@example.test\nBob,b@example.test\n",
    )
    .unwrap();
    assert_clean(&run(&f));
    assert_eq!(paths(&f), vec!["/done"]);
}
#[test]
fn after_cannot_schedule_deferred_javascript() {
    let f = js(r#"
        await vu.get('/json',{after(r,s){Promise.resolve().then(()=>{throw new Error('escaped');});}});
        await vu.get('/should-not-run');
    "#);
    let s = run(&f);
    assert!(s.errors() > 0);
    assert!(!paths(&f).contains(&"/should-not-run".to_owned()));
}

#[test]
fn response_ok_reflects_final_after_verdict() {
    let f = js(
        r#"const r=await vu.get('/json',{after(r,s){s.fail('manual');}});if(r.ok)await vu.get('/stale');"#,
    );
    let s = run(&f);
    assert_eq!(s.errors(), 1);
    assert_eq!(paths(&f), vec!["/json"]);
}
#[test]
fn transaction_drains_unawaited_children_and_fails() {
    let f = js(
        r#"try{await vu.transaction('parent',async()=>{vu.get('/json');});}catch(e){} await vu.get('/done');"#,
    );
    let s = run(&f);
    assert!(
        s.entries
            .iter()
            .any(|((_, name), stats)| name == "parent" && stats.errors > 0)
    );
    assert_eq!(paths(&f), vec!["/json", "/done"]);
}
#[test]
fn retry_drains_siblings_before_next_attempt() {
    let f = js(r#"
        let attempt=0, siblingDone=false;
        const result=await vu.retry({times:1,report:'last'},async()=>{
            if(attempt++===0)await Promise.all([vu.get('/missing'),vu.get('/json').then(()=>{siblingDone=true;})]);
            else {if(!siblingDone)throw new Error('attempt overlapped');await vu.get('/done');}
        });
        if(!result.ok)throw new Error('retry failed');
    "#);
    assert_clean(&run(&f));
    assert_eq!(paths(&f).len(), 3);
}
#[test]
fn failing_state_factory_stops_before_requests() {
    let f = js_module(
        r#"async function main(vu){await vu.get('/should-not-run');}main.__options={state(){throw new Error('state failed');}};"#,
    );
    let s = run(&f);
    assert!(s.script_errors > 0);
    assert!(paths(&f).is_empty());
}

#[test]
fn detached_rejection_fails_its_invocation() {
    let f = js(r#"
        Promise.reject(new Error('detached review regression'));
        await vu.get('/done');
    "#);
    let summary = run(&f);
    assert_eq!(summary.script_errors, 1);
    assert_eq!(summary.errors(), 0);
    assert_eq!(summary.requests(), 1);
}

#[test]
fn rejection_handled_in_same_checkpoint_and_caught_root_are_not_detached() {
    let f = js(r#"
        const p=Promise.reject(new Error('handled'));
        await Promise.resolve();
        await p.catch(()=>undefined);
        try { await Promise.reject(new Error('caught')); } catch (_) {}
        await vu.get('/done');
    "#);
    assert_clean(&run(&f));
    assert_eq!(paths(&f), vec!["/done"]);
}

#[test]
fn detached_rejection_after_native_await_is_attributed_to_invocation() {
    let f = js(r#"
        await vu.get('/json');
        Promise.resolve().then(()=>{throw new Error('deferred detached');});
        await vu.get('/done');
    "#);
    let summary = run(&f);
    assert_eq!(summary.script_errors, 1);
    assert_eq!(summary.errors(), 0);
    assert_eq!(summary.requests(), 2);
}

#[test]
fn background_cancellation_publishes_dispatched_request_once() {
    let f = js(r#"
        const bg=await vu.background({key:'canceled',onIterationEnd:'cancel'},async child=>{await child.get('/slow',{name:'canceled-child'});});
        await vu.sleep('25ms');await bg.stop('cancel');
        await vu.get('/done');
    "#);
    let s = run(&f);
    let stats = s
        .entries
        .iter()
        .find(|((_, name), _)| name == "canceled-child")
        .map(|(_, s)| s)
        .expect("canceled child sample");
    assert_eq!(stats.count, 1);
    assert_eq!(stats.errors, 1);
    assert_eq!(paths(&f), vec!["/slow", "/done"]);
}

#[test]
fn rejected_root_has_one_bounded_cleanup_deadline() {
    let f = js(
        r#"await Promise.all([vu.get('/slow',{name:'draining-child'}),(async()=>{await vu.sleep('10ms');throw new Error('root failed');})()]);"#,
    );
    let started = std::time::Instant::now();
    let s = run(&f);
    assert!(started.elapsed() < std::time::Duration::from_secs(7));
    assert!(s.script_errors > 0);
    assert_eq!(s.requests(), 1);
    assert_eq!(s.errors(), 1);
    assert_eq!(paths(&f), vec!["/slow"]);
}
#[test]
fn state_factory_cannot_return_a_promise() {
    let f = js_module(
        r#"async function main(vu){await vu.get('/should-not-run');}main.__options={state:async()=>({})};"#,
    );
    let s = run(&f);
    assert_eq!(s.script_errors, 1);
    assert!(paths(&f).is_empty());
}

#[test]
fn transaction_preserves_falsy_thrown_values() {
    let f = js(
        r#"let caught=false;try{await vu.transaction('falsy',async()=>{throw undefined;});}catch(e){caught=e===undefined;}if(!caught)throw new Error('falsy failure swallowed');await vu.get('/done');"#,
    );
    let s = run(&f);
    assert_eq!(s.script_errors, 0);
    assert!(
        s.entries
            .iter()
            .any(|((_, n), s)| n == "falsy" && s.errors == 1)
    );
}
#[test]
fn transaction_owns_unawaited_sleep_descendants() {
    let f = js(
        r#"try{await vu.transaction('sleeping',async()=>{vu.sleep('1ms').then(()=>vu.get('/late'));});}catch(e){}await vu.get('/done');"#,
    );
    let s = run(&f);
    assert!(s.script_errors > 0);
    assert!(
        s.entries
            .iter()
            .any(|((_, n), s)| n == "sleeping" && s.errors == 1)
    );
    assert_eq!(paths(&f), vec!["/done"]);
}

#[test]
fn unreachable_handles_are_reclaimed_during_one_long_invocation() {
    let f = js(r#"
        const live=await vu.get('/json',{name:'live-response'});
        const cached=live.json(), extracted=live.extracted;
        for(let i=0;i<66000;i++) await vu.get('/done',{name:'ignored-response'});
        if(live.status!==200||live.json()!==cached||cached.order.id!==42)throw new Error('live response was collected');
        if(live.header('x-trace')!=='abc')throw new Error('live headers lost');
        if(extracted.absent!==undefined)throw new Error('extraction changed');
        live.releaseBody();
        let unavailable=false;try{live.text();}catch(e){unavailable=e instanceof __btErrors.BodyUnavailableError;}
        if(!unavailable)throw new Error('release did not discard cached body');
    "#);
    let summary = run(&f);
    assert_clean(&summary);
    assert_eq!(summary.requests(), 66001);
}

#[test]
fn unreachable_cached_bodies_are_reclaimed_within_one_invocation() {
    let f = js(r#"
        const live=await vu.get('/json',{name:'retained'}), cached=live.json();
        for(let i=0;i<66000;i++) {
            const r=await vu.get('/json',{name:'cached-then-discarded'});
            if(r.json().order.id!==42||!r.text().includes('order'))throw new Error('body changed');
        }
        if(live.json()!==cached)throw new Error('live cache was reclaimed');
    "#);
    let summary = run(&f);
    assert_clean(&summary);
    assert_eq!(summary.requests(), 66001);
}

#[test]
fn live_response_caches_are_owned_by_their_user_during_interleaved_traffic() {
    let code = r#""use flow";
        const handles=new Map();
        async function main(vu){
            const own=await vu.get('/json'), cached=own.json();
            handles.set(vu.id,own);
            await vu.sleep('10ms');
            for(const [id,other] of handles){if(id!==vu.id){
                let expired=false;try{other.json();}catch(e){expired=e instanceof __btErrors.ResponseExpiredError;}
                if(!expired)throw new Error('another user read a cached response');
            }}
            for(let i=0;i<100;i++)await vu.get('/done');
            if(own.json()!==cached||own.header('x-trace')!=='abc')throw new Error('live user handle lost');
        }
    "#;
    let f = flow_fixture(
        code,
        serde_json::json!({"flow": "main", "stages": [{"users": 3}], "loops": 1}),
    );
    let summary = run(&f);
    assert_clean(&summary);
    assert_eq!(summary.requests(), 303);
}

#[test]
fn unsupported_gc_callbacks_cannot_escape_the_flow_scheduler() {
    let f = js_module(
        r#"
        const missing=typeof FinalizationRegistry==='undefined';
        async function main(vu){
            if(!missing)throw new Error('GC callbacks available during module evaluation');
            let rejected=false;try{new FinalizationRegistry(()=>{});}catch(e){rejected=true;}
            if(!rejected)throw new Error('GC callbacks constructed');
            await vu.get('/done',{after(){if(typeof FinalizationRegistry!=='undefined')throw new Error('GC callbacks available in after');}});
        }
    "#,
    );
    assert_clean(&run(&f));
    assert_eq!(paths(&f).len(), 2);
}

/// An invalid sleep range is not left to the flow (a `catch` around it would hide it): it fails
/// the flow and stops the test. Valid pauses, and a retry's wait, are skipped in validation.
#[test]
fn shaped_sleeps_validate_ranges_and_skip_validation_pauses() {
    let options = Options::new()
        .test("test")
        .workers(1)
        .validate(true)
        .quiet(true);
    for shape in [
        "{random:{min:'2s',max:'1s'}}",
        "{gaussian:{min:'2s',max:'1s'}}",
    ] {
        let f = js(&format!(
            "try{{await vu.sleep({shape});}}catch(e){{}}\nawait vu.get('/done');"
        ));
        let summary =
            bt_engine::run(Arc::new(bt_engine::compile(&f.loaded).unwrap()), &options).unwrap();
        assert_eq!(
            summary.script_errors, 1,
            "{shape}: invalid sleep range accepted"
        );
        assert_eq!(summary.requests(), 0, "{shape}: the flow went on");
    }
    let f = js(r#"
        await vu.sleep('1m30s');
        let attempt=0;
        const retried=await vu.retry({times:1,wait:'1m30s',report:'last'},async()=>{if(attempt++===0)throw new Error('retry');});
        if(!retried.ok)throw new Error('compound retry wait failed');
        await vu.sleep({random:{min:'10s',max:'20s'}});
        await vu.sleep({gaussian:{min:'10s',max:'20s'}});
        await vu.get('/done');
    "#);
    let started = std::time::Instant::now();
    let summary =
        bt_engine::run(Arc::new(bt_engine::compile(&f.loaded).unwrap()), &options).unwrap();
    assert_clean(&summary);
    assert_eq!(summary.requests(), 1);
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
}

#[test]
fn json_option_passes_its_key_to_the_serializer_once() {
    let f = ts_flow(
        "stop",
        r#"
        let calls = 0;
        for (let n = 0; n < 3; n++) {
            const value = {toJSON(key) { calls++; return {key, n}; }};
            const r = await vu.post('/echo', {json: value});
            if (r.json().key !== 'json' || r.json().n !== n || calls !== n + 1)
                throw Error('incorrect toJSON invocation');
        }
    "#,
    );
    assert_clean(&run(&f));
}

#[test]
fn fixed_json_survives_repreparing_changed_headers() {
    let f = ts_flow(
        "stop",
        r#"
        for (const header of ['first', Symbol(), 'last']) {
            const r = await vu.post('/echo', {json: {id: 42}, headers: {'X-Optional': header}});
            if (r.json().id !== 42) throw Error('lost fixed JSON');
        }
    "#,
    );
    assert_clean(&run(&f));
}

#[test]
fn direct_request_options_preserve_json_conversion_and_exceptions() {
    let f = js(r#"
        let reads=0, conversions=0;
        const query={integer:200,nan:NaN,array:[undefined,,3],date:new Date('2020-01-01T00:00:00Z'),
          large:1000000000000000100, boxed:new Boolean(false),
          get getter(){reads++;return 'once';},custom:{toJSON(key){conversions++;return key;}}};
        if(JSON.rawJSON)query.raw=JSON.rawJSON('123');
        await vu.get('/done',{query,check:{status:200}});
        if(reads!==1||conversions!==1)throw new Error('conversion repeated');
        for(const value of [1n, '\uD800', (()=>{const x={};x.self=x;return x;})()]) {
            let rejected=false;try{await vu.post('/never',{json:value});}catch(e){rejected=typeof value==='string'||e instanceof TypeError;}
            if(!rejected)throw new Error('invalid JSON accepted or wrong error type');
        }
        let caught=false;
        try{await vu.get('/never',{query:{get bad(){throw new Error('getter sentinel');}}});}
        catch(e){caught=e.message==='getter sentinel';}
        if(!caught)throw new Error('getter exception changed');
        let undefinedValue='';
        try{await vu.get('/never',{query:{omit:undefined}});}catch(e){undefinedValue=e.message;}
        if(!undefinedValue.includes('query parameter "omit" is undefined'))throw new Error('undefined query value: '+undefinedValue);
    "#);
    let s = run(&f);
    assert_clean(&s);
    assert_eq!(s.requests(), 1);
    let url = url::Url::parse(&format!("http://local{}", paths(&f)[0])).unwrap();
    let values: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(values["integer"], "200");
    assert_eq!(values["nan"], "null");
    assert_eq!(values["array"], "[null,null,3]");
    assert_eq!(values["date"], "2020-01-01T00:00:00.000Z");
    assert_eq!(values["large"], "1000000000000000100");
    assert_eq!(values["boxed"], "false");
    assert_eq!(values["custom"], "custom");
    if let Some(raw) = values.get("raw") {
        assert_eq!(raw, "123");
    }
}

#[test]
fn compiled_unused_requests_skip_handles_but_used_results_and_after_remain_live() {
    let mut f = js("");
    let base = f.base.clone();
    let source = format!(
        r#"import {{flow,defineProject}} from 'breaktest';
        export const main=flow({{onError:'continue'}},async vu=>{{
            const factory=globalThis.__flowResponse;let wrappers=0;
            globalThis.__flowResponse=(...args)=>{{wrappers++;return factory(...args);}};
            try{{
                vu.get('/done');
                await (vu.get('/done'));
                const used=await vu.get('/json');
                if(used.header('x-trace')!=='abc')throw new Error('used metadata missing');
                await vu.get('/json',{{after(r,s){{if(r.status!==200)s.fail('status');}}}});
                await Promise.all([vu.get('/done')]).then(([r])=>{{if(r.status!==200)throw new Error('composed handle missing');}});
                await vu.get('/json').then(r=>{{if(r.status!==200)throw new Error('chained handle missing');}});
                if(wrappers!==4)throw new Error('unexpected wrappers '+wrappers);
                await vu.get('/missing',{{check:{{status:200}}}});
            }}finally{{globalThis.__flowResponse=factory;}}
        }});
        export default defineProject({{profiles:{{local:{{http:{{baseUrl:{base}}}}}}},tests:{{test:{{duration:'10s',profile:'local',flows:[{{flow:main,loops:1}}]}}}}}});
    "#,
        base = serde_json::to_string(&base).unwrap()
    );
    let path = f.dir.join("breaktest.config.ts");
    std::fs::write(&path, source).unwrap();
    let project = bt_plan::typescript::prepare(&path).unwrap();
    let json = bt_engine::evaluate_project(&project.evaluation_script()).unwrap();
    f.loaded = project.resolve(&json).unwrap();
    let s = run(&f);
    assert_eq!(s.requests(), 7);
    assert_eq!(s.errors(), 1, "{:?}", reasons(&s));
    assert_eq!(s.script_errors, 0);
}

#[test]
// A promise shared between users through module state is outside the contract. Its unhandled
// rejection is still reported exactly once: for the user whose code rejected it. Promises are
// not tagged with the user that made them; that needed a hook on every promise of every user.
fn rejection_of_a_shared_promise_is_reported_once_for_the_rejecting_user() {
    let code = r#""use flow";
        let creator=null, reject;
        async function main(vu){
            if(creator===null){
                creator=vu.id;
                new Promise((resolve,fail)=>{reject=fail;});
                await vu.sleep('50ms');
            }else{
                reject(new Error('belongs to creator'));
                await vu.sleep('5ms');
                await vu.get('/rejector-done');
            }
        }
    "#;
    let f = flow_fixture(
        code,
        serde_json::json!({"flow":"main","stages":[{"users":2}],"loops":1}),
    );
    let summary = run(&f);
    assert_eq!(summary.script_errors, 1);
    assert_eq!(summary.errors(), 0);
    assert!(paths(&f).is_empty(), "{:?}", paths(&f));
}

#[test]
fn cached_request_templates_preserve_changing_bodies_and_header_values() {
    let f = js(r#"
        for(let n=0;n<3;n++) {
            const text=String(n).repeat(16384);
            const r=await vu.post('/echo',{json:{n,text},headers:{Cookie:'n='+n},check:{status:200}});
            if(r.json().n!==n||r.json().text!==text)throw new Error('cached request body is stale');
        }
    "#);
    let summary = run(&f);
    assert_clean(&summary);
    assert_eq!(summary.requests(), 3);
    let seen = f.seen.lock().unwrap();
    assert_eq!(
        seen.iter()
            .map(|(_, cookie)| cookie.as_str())
            .collect::<Vec<_>>(),
        vec!["n=0", "n=1", "n=2"]
    );
}

/// The parsed address a call site keeps must follow the site's address: a fixed one, a few
/// addresses that come back, ones that are new every call, and a query that changes.
#[test]
fn a_kept_address_follows_the_call_sites_address() {
    let f = js(r#"
        for (let n = 0; n < 12; n++) {
            await vu.get('/fixed');
            await vu.get(`/cycle/${n % 3}`);
            await vu.get(`/unique/${n}?x=ü`);
            await vu.get('/q', {query: {n: String(n % 2), s: 'a b'}});
        }
    "#);
    let summary = run(&f);
    assert_clean(&summary);
    let mut expected = Vec::new();
    for n in 0..12 {
        expected.push("/fixed".to_owned());
        expected.push(format!("/cycle/{}", n % 3));
        expected.push(format!("/unique/{n}?x=%C3%BC"));
        expected.push(format!("/q?n={}&s=a+b", n % 2));
    }
    assert_eq!(paths(&f), expected);
}

/// A compiled call site is prepared once. What can differ between its calls (the name, the
/// address, header and query values, a JSON body) must be what each call sends, and options
/// that stop fitting the prepared request are prepared again in full.
#[test]
fn call_sites_send_each_calls_own_values() {
    let mut f = js("");
    let base = f.base.clone();
    let source = format!(
        r#"import {{flow,defineProject}} from 'breaktest';
        const common={{Accept:'text/plain'}};
        export const main=flow({{onError:'continue'}},async vu=>{{
            for(let n=0;n<4;n++){{
                const r=await vu.post('/echo',{{name:`echo-${{n}}`,json:{{n}},headers:{{...common,Cookie:'n='+n}},query:{{q:String(n)}},check:{{status:200}}}});
                if(r.json().n!==n)throw new Error('stale body '+n);
            }}
            for(let n=0;n<3;n++)await vu.get('/done?fixed='+n,{{headers:{{Cookie:'fixed'}}}});
            for(let n=0;n<3;n++)await vu.get('/done',{{name:'optional',headers:{{Cookie:n===1?'':'opt='+n}}}});
            for(let n=0;n<2;n++)await vu.get('/done?bare='+n);
        }});
        export default defineProject({{profiles:{{local:{{http:{{baseUrl:{base}}}}}}},tests:{{test:{{duration:'10s',profile:'local',flows:[{{flow:main,stages:[{{users:2}}],loops:2}}]}}}}}});
    "#,
        base = serde_json::to_string(&base).unwrap()
    );
    let path = f.dir.join("breaktest.config.ts");
    std::fs::write(&path, source).unwrap();
    let project = bt_plan::typescript::prepare(&path).unwrap();
    let code: String = project.files[0].code.split_whitespace().collect();
    assert!(
        code.contains(r#"2,["name","json","headers","query"],1)"#),
        "{code}"
    );
    assert!(code.contains(r#"2,["headers"])"#), "{code}");
    assert_eq!(code.matches("1,null)").count(), 2, "{code}");
    let json = bt_engine::evaluate_project(&project.evaluation_script()).unwrap();
    f.loaded = project.resolve(&json).unwrap();
    let s = run(&f);
    assert_clean(&s);
    assert_eq!(s.requests(), 48);
    let mut seen = f.seen.lock().unwrap().clone();
    seen.sort();
    let mut expected = Vec::new();
    for _ in 0..4 {
        for n in 0..4 {
            expected.push((format!("/echo?q={n}"), format!("n={n}")));
        }
        for n in 0..3 {
            expected.push((format!("/done?fixed={n}"), "fixed".to_owned()));
        }
        for n in 0..3 {
            expected.push((
                "/done".to_owned(),
                if n == 1 {
                    String::new()
                } else {
                    format!("opt={n}")
                },
            ));
        }
        for n in 0..2 {
            expected.push((format!("/done?bare={n}"), String::new()));
        }
    }
    expected.sort();
    assert_eq!(seen, expected);
    let mut names: Vec<String> = s
        .entries
        .keys()
        .map(|(_, name)| name.clone())
        .filter(|name| name.starts_with("echo-"))
        .collect();
    names.sort();
    names.dedup();
    assert_eq!(names, ["echo-0", "echo-1", "echo-2", "echo-3"]);
}

/// What a transaction outside a retry attempt has pending is counted by the engine, not kept
/// in a list: a nested transaction still drains its own unawaited work before it ends, and the
/// transaction around it sees nothing left over.
#[test]
fn nested_transactions_drain_their_own_unawaited_work() {
    let f = js(r#"
        let innerFailed=false, settled=false;
        await vu.transaction('outer',async()=>{
            try{await vu.transaction('inner',async()=>{vu.sleep('20ms').then(()=>{settled=true;});vu.get('/json');});}
            catch(e){innerFailed=String(e).includes('unawaited');}
            if(!settled)throw new Error('inner ended before its unawaited sleep settled');
            await vu.get('/done');
        });
        if(!innerFailed)throw new Error('inner did not report unawaited operations');
        await vu.get('/after');
    "#);
    let s = run(&f);
    assert_eq!(s.script_errors, 0, "{:?}", reasons(&s));
    assert!(
        s.entries
            .iter()
            .any(|((_, name), stats)| name == "inner" && stats.errors > 0)
    );
    assert_eq!(paths(&f), vec!["/json", "/done", "/after"]);
}

/// Inside a retry attempt a transaction's operations are still tracked through the attempt's
/// lists; both kinds of tracking drain before the transaction ends.
#[test]
fn transactions_inside_retry_attempts_drain_unawaited_work() {
    let f = js(r#"
        const result=await vu.retry({times:0},async()=>{
            try{await vu.transaction('in-retry',async()=>{vu.get('/json');});}
            catch(e){if(!String(e).includes('unawaited'))throw e;return 'drained';}
            return 'not drained';
        });
        if(!result.ok||result.value!=='drained')throw new Error('retry result '+JSON.stringify(result));
        await vu.transaction('around',async()=>{
            await vu.retry({times:0},async()=>{await vu.get('/done');});
        });
        await vu.get('/after');
    "#);
    let s = run(&f);
    assert_eq!(s.script_errors, 0, "{:?}", reasons(&s));
    assert!(
        s.entries
            .iter()
            .any(|((_, name), stats)| name == "in-retry" && stats.errors > 0)
    );
    assert!(
        s.entries
            .iter()
            .any(|((_, name), stats)| name == "around" && stats.errors == 0)
    );
    assert_eq!(paths(&f), vec!["/json", "/done", "/after"]);
}

/// Handles without a body are kept until their scope ends; past a bound per scope they are
/// tracked weakly again. Both stay readable while reachable, header names compare without case
/// and give the first value, and a handle read in a later iteration has expired.
#[test]
fn bodiless_handles_stay_live_in_their_scope_and_expire_after_it() {
    let f = js_module(
        r#"
        async function main(vu) {
            if(vu.state.previous) {
                let expired=false;try{vu.state.previous.status;}catch(e){expired=e instanceof __btErrors.ResponseExpiredError;}
                if(!expired) throw new Error('bodiless response survived its iteration');
            }
            const kept=[];
            for(let i=0;i<1500;i++) kept.push(await vu.get('/json'));
            for(const r of kept) {
                if(r.status!==200||!r.ok||r.header('X-Trace')!=='abc'||r.header('x-multi')!=='a'||r.header('absent')!==undefined) throw new Error('handle lost');
            }
            let invalid=false;try{Reflect.get(Object.getPrototypeOf(kept[0]),'status',{});}catch(e){invalid=e instanceof TypeError;}
            if(!invalid) throw new Error('a foreign receiver was accepted');
            if(!Object.isFrozen(kept[0])) throw new Error('handle is not frozen');
            vu.state.previous=kept[0];
        }
        main.__options={onError:'continue',state:()=>({})};
    "#,
    );
    let s = run(&f);
    assert_clean(&s);
    assert_eq!(s.requests(), 3000);
}

/// A call site whose values are new on almost every call binds requests of a pool in place.
/// The address and the name a call gave one must not leak into the next call that uses it.
#[test]
fn pooled_call_site_requests_carry_only_their_own_values() {
    let mut f = js("");
    let base = f.base.clone();
    let source = format!(
        r#"import {{flow,defineProject}} from 'breaktest';
        export const main=flow({{onError:'continue'}},async vu=>{{
            for(let n=0;n<150;n++){{
                const path=n%5===1?'/done?x='+n:'/done';
                await vu.get(path,{{headers:{{Cookie:'c='+n+'-'+vu.iteration}}}});
            }}
            for(let n=0;n<150;n++){{
                const path=n%5===1?'/json?y='+n:'/json';
                await vu.get(path,{{name:'pool-'+(n%3),headers:{{Cookie:'d='+n+'-'+vu.iteration}}}});
            }}
        }});
        export default defineProject({{profiles:{{local:{{http:{{baseUrl:{base}}}}}}},tests:{{test:{{duration:'10s',profile:'local',flows:[{{flow:main,loops:2,newUserEachIteration:false}}]}}}}}});
    "#,
        base = serde_json::to_string(&base).unwrap()
    );
    let path = f.dir.join("breaktest.config.ts");
    std::fs::write(&path, source).unwrap();
    let project = bt_plan::typescript::prepare(&path).unwrap();
    let json = bt_engine::evaluate_project(&project.evaluation_script()).unwrap();
    f.loaded = project.resolve(&json).unwrap();
    let s = run(&f);
    assert_clean(&s);
    assert_eq!(s.requests(), 600);
    let mut seen = f.seen.lock().unwrap().clone();
    seen.sort();
    let mut expected = Vec::new();
    for i in 0..2 {
        for n in 0..150 {
            expected.push((
                if n % 5 == 1 {
                    format!("/done?x={n}")
                } else {
                    "/done".to_owned()
                },
                format!("c={n}-{i}"),
            ));
        }
        for n in 0..150 {
            expected.push((
                if n % 5 == 1 {
                    format!("/json?y={n}")
                } else {
                    "/json".to_owned()
                },
                format!("d={n}-{i}"),
            ));
        }
    }
    expected.sort();
    assert_eq!(seen, expected);
    // Without a name a request is named after its address; with one, by the name.
    let mut names: Vec<String> = s
        .entries
        .keys()
        .map(|(_, name)| name.clone())
        .filter(|name| !name.starts_with("pool-"))
        .collect();
    names.sort();
    names.dedup();
    let mut unnamed: Vec<String> = std::iter::once("/done".to_owned())
        .chain(
            (0..150)
                .filter(|n| n % 5 == 1)
                .map(|n| format!("/done?x={n}")),
        )
        .collect();
    unnamed.sort();
    assert_eq!(names, unnamed);
    let pooled: Vec<(String, u64)> = {
        let mut v: Vec<_> = s
            .entries
            .iter()
            .filter(|((_, name), _)| name.starts_with("pool-"))
            .map(|((_, name), stats)| (name.clone(), stats.count))
            .collect();
        v.sort();
        v
    };
    assert_eq!(
        pooled,
        vec![
            ("pool-0".to_owned(), 100),
            ("pool-1".to_owned(), 100),
            ("pool-2".to_owned(), 100)
        ]
    );
}

/// Extracted values land in `vu.vars` of their own user: from discarded requests, parallel
/// branches, transactions, retry attempts and background flows, before `after` runs, and a
/// name without a match keeps its value. Each user sends its own values.
#[test]
fn extracted_values_are_kept_in_vu_vars_per_user() {
    let mut f = js("");
    let base = f.base.clone();
    let source = format!(
        r#"import {{flow,defineProject}} from 'breaktest';
        export const main=flow({{onError:'continue'}},async vu=>{{
            const me=String(vu.id);
            if(vu.iteration===0&&vu.vars.who!==undefined)throw new Error('vars not empty at start');
            if(vu.iteration>0&&vu.vars.who!==me)throw new Error('vars lost between iterations');
            await vu.post('/echo',{{json:{{u:me}},extract:{{who:{{jsonpath:'$.u'}}}}}});
            if(vu.vars.who!==me)throw new Error('discarded request stored '+vu.vars.who);
            await vu.get(`/done?who=${{vu.vars.who}}`);
            await vu.transaction('t',async()=>{{
                await vu.parallel([
                    ()=>vu.post('/echo',{{json:{{p:'p'+me}},extract:{{par:{{jsonpath:'$.p'}}}}}}),
                    ()=>vu.get('/login'),
                ]);
            }});
            if(vu.vars.par!=='p'+me)throw new Error('parallel branch stored '+vu.vars.par);
            await vu.post('/echo',{{json:{{x:'1'}},extract:{{who:{{regex:'nothing-(\\d+)',required:false}}}},check:{{status:200}}}});
            if(vu.vars.who!==me)throw new Error('no match replaced '+vu.vars.who);
            const tried=await vu.retry({{times:0}},async()=>{{await vu.post('/echo',{{json:{{r:'r'+me}},extract:{{r:{{jsonpath:'$.r'}}}}}});}});
            if(!tried.ok||vu.vars.r!=='r'+me)throw new Error('retry stored '+vu.vars.r);
            const bg=await vu.background({{key:'bg',onIterationEnd:'wait'}},async b=>{{await b.post('/echo',{{json:{{b:'b'+me}},extract:{{bg:{{jsonpath:'$.b'}}}}}});}});
            await bg.join();
            if(vu.vars.bg!=='b'+me)throw new Error('background stored '+vu.vars.bg);
            await vu.post('/echo',{{json:{{a:'a'+me}},extract:{{a:{{jsonpath:'$.a'}}}},after(r,s){{if(vu.vars.a!=='a'+me)s.fail('after saw '+vu.vars.a);}}}});
            if(vu.vars.unknown!==undefined)throw new Error('unknown name has a value');
            await vu.get(`/done?sent=${{vu.vars.who}}-${{vu.vars.par}}`);
        }});
        export default defineProject({{profiles:{{local:{{http:{{baseUrl:{base}}}}}}},tests:{{test:{{duration:'10s',profile:'local',flows:[{{flow:main,stages:[{{users:2}}],loops:2,newUserEachIteration:false}}]}}}}}});
    "#,
        base = serde_json::to_string(&base).unwrap()
    );
    let path = f.dir.join("breaktest.config.ts");
    std::fs::write(&path, source).unwrap();
    let project = bt_plan::typescript::prepare(&path).unwrap();
    // The first extracting request is a statement: compiled as discarded, without a handle.
    assert!(
        project.files[0].code.contains("__btSite(") && project.files[0].code.contains(", true, "),
        "{}",
        project.files[0].code
    );
    let json = bt_engine::evaluate_project(&project.evaluation_script()).unwrap();
    f.loaded = project.resolve(&json).unwrap();
    let s = run(&f);
    assert_clean(&s);
    let mut sent: Vec<String> = paths(&f)
        .into_iter()
        .filter(|p| p.starts_with("/done"))
        .collect();
    sent.sort();
    let mut users: Vec<String> = sent
        .iter()
        .filter_map(|p| p.strip_prefix("/done?who="))
        .map(str::to_owned)
        .collect();
    users.dedup();
    assert_eq!(users.len(), 2, "{sent:?}");
    for user in &users {
        assert_eq!(
            sent.iter()
                .filter(|p| **p == format!("/done?who={user}"))
                .count(),
            2,
            "{sent:?}"
        );
        assert_eq!(
            sent.iter()
                .filter(|p| **p == format!("/done?sent={user}-p{user}"))
                .count(),
            2,
            "{sent:?}"
        );
    }
}

/// `vu.vars` holds the user's variables from its start: the profile's variables (with their
/// templates resolved for the user, here a `--param`), the flow's overrides and the current
/// row of the profile's CSV file, which moves on each iteration. They are sent as they are,
/// as header values, a query value and pause bounds; an assignment is kept; a header, query
/// value or path that is undefined fails the request before it is sent, naming it.
#[test]
fn profile_variables_are_in_vu_vars_and_undefined_values_fail_the_request() {
    let mut f = js("");
    let base = f.base.clone();
    std::fs::write(f.dir.join("users.csv"), "user,pass\nanna,a1\nbert,b2\n").unwrap();
    let source = format!(
        r#"import {{flow,defineProject}} from 'breaktest';
        export const main=flow({{name:'main',onError:'continue',overrides:{{variables:{{flowVar:'from-flow'}}}}}},async vu=>{{
            await vu.get('/vars',{{query:{{q:vu.vars.region}},headers:{{"x-region":vu.vars.region,"x-user":vu.vars.user,"x-flow":vu.vars.flowVar,"x-param":vu.vars.fromParam}}}});
            await vu.sleep({{random:{{min:vu.vars.thinkMin,max:vu.vars.thinkMax}}}});
            vu.vars.region='us';
            await vu.get('/assigned',{{headers:{{"x-region":vu.vars.region}}}});
            const failures=[];
            for(const call of [
                ()=>vu.get('/never',{{headers:{{"x-csrf-token":vu.vars.missing}}}}),
                ()=>vu.get('/never',{{query:{{token:vu.vars.missing}}}}),
                ()=>vu.get(vu.vars.missing),
            ]) {{ try {{ await call(); failures.push('sent'); }} catch(e) {{ failures.push(String(e)); }} }}
            if(!failures[0].includes('header "x-csrf-token" is undefined'))throw new Error(failures[0]);
            if(!failures[1].includes('query parameter "token" is undefined'))throw new Error(failures[1]);
            if(!failures[2].includes('request path is undefined'))throw new Error(failures[2]);
        }});
        export default defineProject({{profiles:{{local:{{http:{{baseUrl:{base}}},files:['users.csv'],variables:{{region:'eu',thinkMin:'1ms',thinkMax:'2ms',fromParam:'${{param(origin, none)}}'}}}}}},tests:{{test:{{duration:'10s',profile:'local',flows:[{{flow:main,loops:2,newUserEachIteration:false}}]}}}}}});
    "#,
        base = serde_json::to_string(&base).unwrap()
    );
    let path = f.dir.join("breaktest.config.ts");
    std::fs::write(&path, source).unwrap();
    let project = bt_plan::typescript::prepare(&path).unwrap();
    let json = bt_engine::evaluate_project(&project.evaluation_script()).unwrap();
    f.loaded = project.resolve(&json).unwrap();
    let mut program = bt_engine::compile(&f.loaded).unwrap();
    program.params.insert("origin".into(), "cli".into());
    let options = Options::new().test("test").workers(1).quiet(true);
    let s = bt_engine::run(Arc::new(program), &options).unwrap();
    assert_clean(&s);
    let custom = f.custom.lock().unwrap().clone();
    let header = |at: usize, name: &str| {
        custom[at]
            .1
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    assert_eq!(
        custom.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(),
        ["/vars?q=eu", "/assigned", "/vars?q=us", "/assigned"],
        "nothing undefined was sent"
    );
    // The first iteration: the profile's values, the flow's, the param and the first CSV row.
    assert_eq!(
        [
            header(0, "x-region"),
            header(0, "x-user"),
            header(0, "x-flow"),
            header(0, "x-param")
        ],
        ["eu", "anna", "from-flow", "cli"]
    );
    assert_eq!(header(1, "x-region"), "us");
    // The next iteration: the assignment is kept, the CSV row moved on.
    assert_eq!([header(2, "x-region"), header(2, "x-user")], ["us", "bert"]);
}

/// A TypeScript project of one flow with `body`, against the fixture's server, compiled by the
/// loader as `bt` compiles it: a request written directly in a `vu.parallel([...])` array is a
/// branch there.
fn ts_flow(on_error: &str, body: &str) -> Fixture {
    ts_flow_code(on_error, body).0
}
/// As `ts_flow`, with the flow's module as the loader compiled it.
fn ts_flow_code(on_error: &str, body: &str) -> (Fixture, String) {
    let mut f = js("");
    let base = f.base.clone();
    let source = format!(
        "import {{flow,defineProject}} from 'breaktest';\nexport const main=flow({{name:'main',onError:'{on_error}'}},async vu=>{{\n{body}\n}});\nexport default defineProject({{profiles:{{local:{{http:{{baseUrl:{base}}}}}}},tests:{{test:{{duration:'10s',profile:'local',flows:[{{flow:main,loops:1}}]}}}}}});\n",
        base = serde_json::to_string(&base).unwrap()
    );
    let path = f.dir.join("breaktest.config.ts");
    std::fs::write(&path, source).unwrap();
    let project = bt_plan::typescript::prepare(&path).unwrap();
    let json = bt_engine::evaluate_project(&project.evaluation_script()).unwrap();
    f.loaded = project.resolve(&json).unwrap();
    (f, project.files[0].code.clone())
}
/// What a run reported, by entry: kind, name, count, errors and the reasons.
fn entries(s: &Summary) -> Vec<(String, String, u64, u64, Vec<String>)> {
    let mut out: Vec<_> = s
        .entries
        .iter()
        .map(|((kind, name), stats)| {
            let mut reasons: Vec<String> = stats.reasons.keys().cloned().collect();
            reasons.sort();
            (
                format!("{kind:?}"),
                name.clone(),
                stats.count,
                stats.errors,
                reasons,
            )
        })
        .collect();
    out.sort();
    out
}

#[test]
fn observed_http_result_exposes_both_bodies_by_default() {
    let f = ts_flow(
        "stop",
        r#"
        const r = await vu.post('/echo', {json:{id:42}, headers:{'x-client':'probe'}});
        if (r.json().id !== 42 || !r.bytes().length) throw Error('response body');
        const q = r.request;
        if (q.method !== 'POST' || !q.url.endsWith('/echo') || q.header('X-Client') !== 'probe') throw Error('request metadata');
        if (JSON.parse(q.text()).id !== 42 || q.bytes().length !== r.bytes().length) throw Error('request body');
        const [a] = await vu.parallel([vu.get('/json')]);
        if (a.json().order.id !== 42) throw Error('parallel response body');
    "#,
    );
    assert_clean(&run(&f));
}

#[test]
fn default_retention_leaves_an_oversized_body_unavailable_without_failing() {
    let f = ts_flow(
        "stop",
        r#"
        const r = await vu.get('/large', {name: 'large'});
        if (r.status !== 200 || r.size <= 16 * 1024 * 1024) throw Error('metadata');
        let message = '';
        try { r.text(); } catch (e) { message = String(e); }
        if (!message.includes('retention limit')) throw Error('expected unavailable body: ' + message);
        let hooked = '';
        await vu.get('/large', {name: 'hooked', after(response) {
            try { response.bytes(); } catch (e) { hooked = String(e); }
        }});
        if (!hooked.includes('retention limit')) throw Error('after hook: ' + hooked);
    "#,
    );
    assert_clean(&run(&f));
    let program = Arc::new(bt_engine::compile(&f.loaded).unwrap());
    let studio = Options::new()
        .test("test")
        .workers(1)
        .events(true)
        .run_details(true);
    assert_clean(&bt_engine::run(program.clone(), &studio).unwrap());
    assert_clean(&bt_engine::run(program, &studio.validate(true)).unwrap());
}

#[test]
fn extraction_only_handles_keep_per_response_values_and_full_after_hooks() {
    let (f, code) = ts_flow_code(
        "stop",
        r#"
        const options = {extract:{token:{jsonpath:"$.token"}}};
        const first = await vu.post('/echo', {...options, json:{token:"first"}});
        await vu.post('/echo', {...options, json:{token:"second"}});
        if (first.extracted.token !== "first" || vu.vars.token !== "second") throw Error("snapshot");
        if ((await vu.post('/echo', {...options, json:{token:"third"}})).extracted.token !== "third") throw Error("temporary");

        let saved;
        const hooked = await vu.post('/echo', {...options, json:{token:"hook"}, after(r){saved = r;}});
        if (hooked.extracted.token !== "hook" || saved.json().token !== "hook" || !saved.request.text().includes("hook")) throw Error("after");

        const mixed = await vu.get('/json', {extract:{id:{jsonpath:"$.order.id"}}});
        if (mixed.extracted.id !== "42" || mixed.json().order.id !== 42) throw Error("mixed");
        const escaped = await vu.get('/json');
        const read = r => r.json().order.id;
        if (read(escaped) !== 42) throw Error("escape");
    "#,
    );
    assert!(code.contains(", 8)"), "{code}");
    assert!(code.contains(", 9)"), "{code}");
    assert_clean(&run(&f));
}

#[test]
fn compiled_response_reads_match_escaped_handles_and_dynamic_bodies() {
    let f = ts_flow(
        "stop",
        r#"
        const full = await vu.get('/json');
        const alias = full;
        const {status} = alias;
        const header = 'header';
        const metadata = await vu.get('/json');
        const headers = await vu.get('/json');
        const request = await vu.get('/json');
        if (metadata.status !== status || headers.header('x-trace') !== alias[header]('x-trace') ||
            request.request.url !== alias.request.url || alias.json().order.id !== 42)
            throw Error('inconsistent response');
        for (const body of ['first', '', 'last']) {
            const r = await vu.post('/echo', {body});
            if (r.text() !== body) throw Error('stale text body');
        }
    "#,
    );
    assert_clean(&run(&f));
}

#[test]
fn metadata_only_and_body_only_handles_skip_unused_capabilities() {
    let (f, code) = ts_flow_code(
        "stop",
        r#"
        const meta = await vu.get('/json');
        if (!meta.ok || meta.status !== 200 || meta.size <= 0 || meta.duration < 0 || meta.latency < 0) {
            throw new Error('metadata mismatch');
        }
        const directStatus = (await vu.get('/json')).status;
        if (directStatus !== 200) throw new Error('direct status');
        const bodyOnly = await vu.get('/json');
        if (bodyOnly.json().order.id !== 42) throw new Error('body-only json');
        const directJson = (await vu.get('/json')).json();
        if (directJson.order.id !== 42) throw new Error('direct json');
    "#,
    );
    assert_eq!(code.matches(", 0)").count(), 2, "{code}");
    assert_eq!(code.matches(", 1)").count(), 2, "{code}");
    assert_clean(&run(&f));
}

#[test]
fn discarded_parallel_results_preserve_extraction_and_after_hooks() {
    let f = ts_flow(
        "stop",
        r#"
        let status;
        await vu.parallel([
            vu.post('/echo', {json: {id: 'saved'}, extract: {id: {jsonpath: '$.id'}}}),
            vu.get('/json', {after(response) { status = response.status; }}),
        ]);
        if (vu.vars.id !== 'saved' || status !== 200) throw new Error('lost branch side effects');
    "#,
    );
    assert_clean(&run(&f));
    assert_eq!(paths(&f).len(), 2);
}

#[test]
fn generated_parallel_requests_discard_only_the_unobserved_invocation() {
    let (f, code) = ts_flow_code(
        "stop",
        r#"
        const options = {name: "asset", extract: {id: {jsonpath: "$.order.id"}}};
        await vu.parallel(Array.from({length: 2}, () => () => vu.get('/json', options)), {concurrency: 1});
        if (vu.vars.id !== "42") throw Error("discarded extraction");

        // A custom producer can keep the same callback for a later ordinary invocation.
        let saved;
        const producer = {map(make) { saved = make(); return [saved]; }};
        await vu.parallel(producer.map(() => () => vu.get('/json')));
        if ((await saved()).json().order.id !== 42) throw Error("escaped callback lost body");
        const values = await vu.parallel([1, 2].map(() => () => vu.get('/json')));
        if (values.some(r => r.json().order.id !== 42)) throw Error("observed batch lost body");
        let body;
        await vu.parallel([1].map(() => () => vu.get('/json', {after(r) {body = r.text();}})));
        if (!body.includes("order")) throw Error("after hook lost body");
    "#,
    );
    assert!(
        code.contains("__btParallelBranch") && code.contains("__btDiscardBranches"),
        "{code}"
    );
    assert_clean(&run(&f));
    assert_eq!(paths(&f).len(), 7);
}

/// Requests written directly in the array run under the block's concurrency: two at a time,
/// in two rounds, results in the order written. The loader wrote them as callbacks.
#[test]
fn direct_requests_in_parallel_run_under_the_block_concurrency() {
    let (f, code) = ts_flow_code(
        "stop",
        r#"
        const started = Date.now();
        const results = await vu.parallel([vu.get('/wait'), vu.get('/wait'), vu.get('/wait'), vu.get('/wait'), vu.get('/json')], {concurrency: 2});
        if (results.length !== 5 || results[4].header('x-trace') !== 'abc' || results[0].status !== 200) throw new Error('results out of order');
        if (Date.now() - started < 400) throw new Error('not two rounds: ' + (Date.now() - started));
    "#,
    );
    assert!(code.matches("() => vu.get(").count() >= 5, "{code}");
    let s = run(&f);
    assert_clean(&s);
    assert_eq!(paths(&f).len(), 5);
    assert_eq!(
        f.waiting[1].load(Ordering::SeqCst),
        2,
        "at most two at once"
    );
    // Without a limit every branch starts at once.
    let all = ts_flow(
        "stop",
        "await vu.parallel([vu.get('/wait'), vu.get('/wait'), vu.get('/wait'), vu.get('/wait')]);",
    );
    assert_clean(&run(&all));
    assert_eq!(all.waiting[1].load(Ordering::SeqCst), 4);
}

/// A request made before the block and passed in has already started: the block awaits it
/// with its branches, outside the concurrency limit, and keeps its result in place.
#[test]
fn a_request_started_before_parallel_is_awaited_outside_its_limit() {
    let f = ts_flow(
        "stop",
        r#"
        const early = vu.get('/wait');
        const [a, b] = await vu.parallel([early, () => vu.get('/json'), vu.get('/wait')], {concurrency: 1});
        if (a.status !== 200 || b.header('x-trace') !== 'abc') throw new Error('results out of place');
        const later = ['/wait', '/wait'].map((p) => vu.get(p));
        const rest = await vu.parallel(later, {concurrency: 1});
        if (rest.length !== 2 || rest[1].status !== 200) throw new Error('bad started results');
        let refused = '';
        try { await vu.parallel([1]); } catch (e) { refused = String(e); }
        if (!refused.includes('a parallel branch is a callback')) throw new Error(refused);
    "#,
    );
    let s = run(&f);
    assert_clean(&s);
    assert_eq!(paths(&f).len(), 5);
    // `early` runs next to the block's one branch at a time: two at once under a limit of one.
    assert_eq!(f.waiting[1].load(Ordering::SeqCst), 2, "{:?}", paths(&f));
}

/// Both spellings of a branch give the same run: `after` hooks run, samples join the enclosing
/// transaction, and a failure follows the flow's `onError` as a callback's does.
#[test]
fn direct_and_callback_branches_behave_alike() {
    for on_error in ["continue", "stop"] {
        let mut runs = Vec::new();
        for branch in ["", "() => "] {
            let f = ts_flow(
                on_error,
                &format!(
                    r#"
                await vu.transaction('T', async () => {{
                    const [a] = await vu.parallel([
                        {branch}vu.get('/json', {{name: 'J', extract: {{id: {{jsonpath: '$.order.id'}}}}, after(r, s) {{ if (r.extracted.id === '42') s.fail('after ran'); }}}}),
                        {branch}vu.get('/missing', {{name: 'M', check: {{status: 200}}}}),
                        {branch}vu.get('/login', {{name: 'L'}}),
                    ], {{concurrency: 1}});
                    if (a.extracted.id !== '42') throw new Error('no extraction');
                }});
                await vu.get('/done');
            "#
                ),
            );
            let s = run(&f);
            runs.push((entries(&s), paths(&f), s.script_errors));
        }
        assert_eq!(
            runs[0], runs[1],
            "{on_error}: direct and callback branches differ"
        );
        let (entries, paths, _) = &runs[0];
        let entry = |name: &str| {
            entries
                .iter()
                .find(|e| e.1 == name)
                .unwrap_or_else(|| panic!("{name}: {entries:?}"))
        };
        assert!(
            entry("J").4.iter().any(|r| r.contains("after ran")),
            "{entries:?}"
        );
        assert_eq!(
            entry("T").3,
            1,
            "the transaction holds its branches' failures: {entries:?}"
        );
        match on_error {
            // Failed samples do not reject: every branch runs and the flow goes on.
            "continue" => {
                assert_eq!(entry("M").3, 1);
                assert_eq!(paths, &["/json", "/missing", "/login", "/done"]);
            }
            // The first failure rejects the block: no further branch starts, the iteration ends.
            _ => assert_eq!(paths, &["/json"], "{entries:?}"),
        }
    }
}

/// An extractor with `which: "all"` gives an array of strings in `vu.vars` and in
/// `response.extracted`: every match in order, a match holding a newline as one element,
/// `[default]` or `[]` when nothing matched, and no numbered JMeter names unless asked for with
/// `compat: "jmeterNames"` (an imported script reads them). Other extractors still give a
/// string, and an extractor reading the variable natively still reads the matches one per line.
#[test]
fn all_matches_are_an_array() {
    let f = ts_flow(
        "continue",
        r#"
        const fail = (what, value) => { throw new Error(what + ': ' + JSON.stringify(value)); };
        const r = await vu.post('/echo', {
            json: {items: [{id: 'a'}, {id: 'b\nc'}, {id: 'd'}]},
            extract: {
                items: {jsonpath: '$.items[*].id', which: 'all'},
                first: {jsonpath: '$.items[*].id'},
                joined: {from: {variable: 'items'}},
            },
            after(r, s) {
                const x = r.extracted.items;
                if (!Array.isArray(x) || x.length !== 3 || x[1] !== 'b\nc') s.fail('after saw ' + JSON.stringify(x));
                if (!Array.isArray(vu.vars.items)) s.fail('vu.vars in after: ' + JSON.stringify(vu.vars.items));
            },
        });
        if (JSON.stringify(vu.vars.items) !== '["a","b\\nc","d"]') fail('vu.vars.items', vu.vars.items);
        if (JSON.stringify(r.extracted.items) !== '["a","b\\nc","d"]') fail('extracted.items', r.extracted.items);
        if (vu.vars.first !== 'a' || r.extracted.first !== 'a') fail('first', vu.vars.first);
        if (vu.vars.joined !== 'a\nb\nc\nd') fail('joined', vu.vars.joined);
        let count = 0;
        for (const id of vu.vars.items) count += id.length;
        if (count !== 5) fail('for of', count);
        await vu.get(`/done?second=${vu.vars.items[1].replace('\n', '-')}&n=${vu.vars.items.length}`);

        await vu.post('/echo', {json: {}, extract: {items: {jsonpath: '$.items[*].id', which: 'all', required: false}}});
        if (!Array.isArray(vu.vars.items) || vu.vars.items.length !== 0) fail('no match', vu.vars.items);
        await vu.post('/echo', {json: {}, extract: {items: {jsonpath: '$.items[*].id', match: 'all', default: 'none'}}});
        if (JSON.stringify(vu.vars.items) !== '["none"]') fail('default', vu.vars.items);

        for (const name of ['items_1', 'items_matchNr']) if (name in vu.vars) fail('numbered name without compat', name);
        const j = await vu.post('/echo', {json: {items: [{id: 'x'}, {id: 'y'}]}, extract: {items: {jsonpath: '$.items[*].id', which: 'all', compat: 'jmeterNames'}}});
        if (JSON.stringify(j.extracted.items) !== '["x","y"]') fail('compat', j.extracted.items);
        if (JSON.stringify(vu.vars.items) !== '["x","y"]') fail('compat vars', vu.vars.items);
        if (vu.vars.items_1 !== 'x' || vu.vars.items_2 !== 'y' || vu.vars.items_matchNr !== '2') fail('numbered names', [vu.vars.items_1, vu.vars.items_2, vu.vars.items_matchNr]);
        if ('items_1' in j.extracted || 'items_rand' in vu.vars) fail('numbered names outside vu.vars', Object.keys(j.extracted));
        // A regex's groups: of every match (`_N_gK`), and of the match taken (`_gK`, `_g`).
        await vu.post('/echo', {json: {p: 'k1=a&k2=b'}, extract: {
            pairs: {regex: 'k(\\d)=(\\w)', template: '$1$,$2$', which: 'all', compat: 'jmeterNames'},
            pair: {regex: 'k(\\d)=(\\w)', which: 2, compat: 'jmeterNames'},
        }});
        const got = ['pairs_1', 'pairs_2_g1', 'pairs_2_g2', 'pairs_matchNr', 'pair', 'pair_g', 'pair_g0', 'pair_g2'].map((name) => vu.vars[name]);
        if (JSON.stringify(got) !== '["1,a","2","b","2","2","2","k2=b","b"]') fail('groups', got);

        const one = await vu.post('/echo', {json: {items: [{id: 'z'}]}, extract: {items: {jsonpath: '$.items[*].id', which: 'all'}}});
        if (JSON.stringify(vu.vars.items) !== '["z"]' || JSON.stringify(one.extracted.items) !== '["z"]') fail('one match', vu.vars.items);
        // The response keeps its own list: a later request does not change it.
        if (r.extracted.items.length !== 3) fail('first response changed', r.extracted.items);
    "#,
    );
    let s = run(&f);
    assert_clean(&s);
    assert!(
        paths(&f).contains(&"/done?second=b-c&n=3".to_owned()),
        "{:?}",
        paths(&f)
    );
}

/// An all-match extractor that is required and matches nothing fails its request and leaves
/// `[]` in `vu.vars`.
#[test]
fn required_all_match_without_match_fails_and_gives_an_empty_array() {
    let f = ts_flow(
        "continue",
        r#"
        vu.vars.items = ['old'];
        await vu.post('/echo', {name: 'E', json: {}, extract: {items: {jsonpath: '$.items[*].id', which: 'all'}}});
        await vu.get(`/done?n=${vu.vars.items.length}&array=${Array.isArray(vu.vars.items)}`);
    "#,
    );
    let s = run(&f);
    assert_eq!(s.errors(), 1, "{:#?}", reasons(&s));
    assert!(
        reasons(&s).iter().any(|r| r.contains("found nothing")),
        "{:#?}",
        reasons(&s)
    );
    assert!(
        paths(&f).contains(&"/done?n=0&array=true".to_owned()),
        "{:?}",
        paths(&f)
    );
}

#[test]
fn udp_named_sockets_are_per_vu_and_keep_datagrams_across_steps() {
    use bt_engine::Kind;
    use std::net::UdpSocket;
    use std::time::Duration;

    let server = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    server
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    #[cfg(target_vendor = "apple")]
    socket2::SockRef::from(&server)
        .set_send_buffer_size(65535)
        .unwrap();
    let echo = std::thread::spawn(move || {
        let mut peers = std::collections::HashSet::new();
        let mut packet = vec![0; 65535];
        for _ in 0..6 {
            let (count, peer) = server.recv_from(&mut packet).unwrap();
            peers.insert(peer);
            server.send_to(b"ping", peer).unwrap();
            server.send_to(&packet[..count], peer).unwrap();
        }
        peers
    });
    let mut f = js("");
    let source = r#"
        import { flow, defineProject } from "breaktest";
        export const main = flow({
            name: "UDP",
            setup: async vu => {
                const payload = "héllo " + vu.id;
                const sent = await vu.udpSend({host:"datagram.test", port:PORT, bindAddress:"127.0.0.1",
                    socketId:"same", payload, waitForResponse:false, receiveBufferSize:64});
                if (!sent.ok || sent.status !== 204) throw Error("send");
                const ping = await vu.udpReceive({socketId:"same", timeout:"1s"});
                if (ping.text() !== "ping") throw Error("missing first datagram");
                const reply = await vu.udpReceive({socketId:"same", match:"éll", timeout:"1s"});
                if (reply.text() !== payload) throw Error("text reply belongs to another VU");
            }
        }, async vu => {
            const data = new Uint8Array(32770).fill(vu.id);
            data.set([0, 255, 254], 1);
            const view = new DataView(data.buffer, 1, 32768);
            await vu.transaction("Datagram", async () => {
                const reply = await vu.udpSend({socketId:"same", payload:view, name:"Echo", timeout:"1s",
                    match:new Uint8Array([99, 255, 254]).subarray(1)});
                if (!reply.ok || reply.size !== 32768 || reply.bytes()[32767] !== (vu.id & 255)
                    || reply.bytes()[0] !== 0 || reply.bytes()[1] !== 255) throw Error("damaged datagram");
            });
        });
        export default defineProject({profiles:{local:{default:true,http:{hosts:{"datagram.test":"localhost"}}}},tests:{test:{duration:"8s",flows:[{flow:main,stages:[{users:2}],loops:2,newUserEachIteration:false}]}}});
    "#.replace("PORT", &port.to_string());
    let path = f.dir.join("breaktest.config.ts");
    std::fs::write(&path, source).unwrap();
    let project = bt_plan::typescript::prepare(&path).unwrap();
    let json = bt_engine::evaluate_project(&project.evaluation_script()).unwrap();
    f.loaded = project.resolve(&json).unwrap();
    let s = run(&f);
    assert_clean(&s);
    assert_eq!(echo.join().unwrap().len(), 2);
    for (kind, name) in [(Kind::Request, "Echo"), (Kind::Transaction, "Datagram")] {
        let stats = &s.entries[&(kind, name.into())];
        assert_eq!(
            (stats.count, stats.sent, stats.received),
            (4, 4 * 32768, 4 * 32768)
        );
    }
}

#[test]
fn udp_bind_reserves_the_advertised_port_until_close() {
    let server = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    server
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    let echo = std::thread::spawn(move || {
        let mut packet = [0; 32];
        let (count, peer) = server.recv_from(&mut packet).unwrap();
        assert_eq!(&packet[..count], peer.port().to_string().as_bytes());
        server.send_to(b"reply", peer).unwrap();
        let (count, from) = server.recv_from(&mut packet).unwrap();
        assert_eq!(from, peer);
        assert_eq!(&packet[..count], b"again");
    });
    let code = r#"
        const socketId = "sip-media";
        const bindAddress = "127.0.0.1";
        const {localAddress, localPort} = await vu.udpBind({socketId, bindAddress, bindPort:0});
        if (localAddress !== bindAddress || !(localPort > 0)) throw Error("missing address");
        const range = {socketId:"other", bindAddress, portRange:[localPort, localPort]};
        for (const options of [{socketId}, range, {socketId:"bad", portRange:[2,1]}]) {
            let failed = false;
            try { await vu.udpBind(options); } catch { failed = true; }
            if (!failed) throw Error("unexpected bind");
        }
        const reply = await vu.udpSend({socketId, host:bindAddress, port:PORT,
            payload:String(localPort), timeout:"2s"});
        if (reply.text() !== "reply") throw Error("reply lost");
        await vu.udpSend({socketId, payload:"again", waitForResponse:false});
        await vu.udpClose({socketId});
        const reused = await vu.udpBind(range);
        if (reused.localPort !== localPort) throw Error("port not released");
        await vu.udpClose(range);
        await vu.udpBind({socketId, bindPort:localPort});
        await vu.udpClose({socketId});
    "#
    .replace("PORT", &port.to_string());
    let s = run(&js(&code));
    assert_eq!(s.script_errors, 0, "{:?}", reasons(&s));
    assert_eq!(s.errors(), 0, "{:?}", reasons(&s));
    echo.join().unwrap();
}

#[test]
fn udp_timeout_close_reuse_and_empty_datagrams() {
    use bt_engine::Kind;
    use std::net::UdpSocket;
    use std::time::Duration;

    let server = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    server
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let echo = std::thread::spawn(move || {
        let mut packet = [0; 32];
        let (count, _) = server.recv_from(&mut packet).unwrap();
        assert_eq!(&packet[..count], b"silent");
        let (count, peer) = server.recv_from(&mut packet).unwrap();
        assert_eq!(count, 0);
        server.send_to(&[], peer).unwrap();
    });
    let code = r#"
        const endpoint = {host:"127.0.0.1", port:PORT, socketId:"one"};
        await vu.udpSend({...endpoint, name:"Silent send", report:"never", payload:"silent", waitForResponse:false});
        const idle = await vu.udpReceive({name:"Idle", report:"onError", socketId:"one", timeout:"5ms"});
        if (!idle.ok || idle.status !== 204) throw Error("optional timeout");
        const conflict = await vu.udpSend({...endpoint, port:PORT === 1 ? 2 : 1, payload:"bad", name:"Conflict", closeSocket:true});
        if (conflict.ok) throw Error("changed destination");
        const oversized = await vu.udpSend({socketId:"one", payload:new Uint8Array(65508), name:"Oversized", report:"never"});
        if (oversized.ok) throw Error("oversized payload");
        const required = await vu.udpReceive({socketId:"one", name:"Required", report:"onError", failOnTimeout:true, timeout:"5ms", closeSocket:true});
        if (required.ok || required.status !== 408) throw Error("required timeout");
        const closed = await vu.udpReceive({socketId:"one", name:"Closed"});
        if (closed.ok) throw Error("closed socket survived");
        const empty = await vu.udpSend({...endpoint, payload:new ArrayBuffer(0), closeSocket:true, timeout:"1s"});
        if (!empty.ok || empty.status !== 200 || empty.bytes().length !== 0) throw Error("empty packet lost");
    "#.replace("PORT", &port.to_string());
    let s = run(&js(&code));
    assert_eq!(s.script_errors, 0, "{:?}", reasons(&s));
    assert_eq!(s.errors(), 3, "{:?}", reasons(&s));
    for name in ["Silent send", "Idle", "Oversized"] {
        assert!(!s.entries.contains_key(&(Kind::Request, name.into())));
    }
    for name in ["Conflict", "Required", "Closed"] {
        assert_eq!(s.entries[&(Kind::Request, name.into())].errors, 1);
    }
    echo.join().unwrap();
}

#[test]
fn udp_receive_can_start_before_send_and_noise_does_not_extend_its_deadline() {
    use std::net::UdpSocket;
    use std::time::Duration;
    let server = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    server
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let echo = std::thread::spawn(move || {
        let mut packet = [0; 16];
        for expected in [b"open".as_slice(), b"trigger"] {
            let (count, peer) = server.recv_from(&mut packet).unwrap();
            assert_eq!(&packet[..count], expected);
            if expected == b"trigger" {
                server.send_to(b"ready!", peer).unwrap();
                // Keep sending noise until the client's short receive actually times out.
                // A bounded wait detects a deadline that keeps restarting on every ping.
                server
                    .set_read_timeout(Some(Duration::from_millis(3)))
                    .unwrap();
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                loop {
                    server.send_to(b"ping", peer).unwrap();
                    match server.recv_from(&mut packet) {
                        Ok((n, sender)) => {
                            assert_eq!(sender, peer);
                            assert_eq!(&packet[..n], b"after-timeout");
                            server.send_to(b"late", peer).unwrap();
                            break;
                        }
                        Err(e)
                            if matches!(
                                e.kind(),
                                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                            ) => {}
                        Err(e) => panic!("waiting for timeout acknowledgement: {e}"),
                    }
                    assert!(
                        std::time::Instant::now() < deadline,
                        "noise extended the receive deadline"
                    );
                }
            }
        }
    });
    let code = r#"
        const options = {socketId:"one", waitForResponse:false};
        await vu.udpSend({...options, host:"127.0.0.1", port:PORT, payload:"open"});
        const reading = vu.udpReceive({socketId:"one", match:"ready", timeout:"1s"});
        await vu.udpSend({...options, payload:"trigger"});
        if ((await reading).text() !== "ready!") throw Error("receiver blocked send");
        const early = await vu.udpReceive({socketId:"one", match:"late", timeout:"30ms"});
        if (early.status !== 204) throw Error("noise extended timeout");
        await vu.udpSend({...options, payload:"after-timeout"});
        const late = await vu.udpReceive({socketId:"one", match:"late", timeout:"5s", closeSocket:true});
        if (late.text() !== "late") throw Error("later datagram lost");
    "#.replace("PORT", &port.to_string());
    let s = run(&js(&code));
    assert_clean(&s);
    assert_eq!(s.requests(), 6);
    echo.join().unwrap();
}

#[test]
fn http_binary_upload_snapshots_views_and_preserves_other_body_encodings() {
    let f = js(r#"
        const upload = body => vu.post('/echo',{body});
        const data = new Uint8Array([12,0,255,4,13]);
        const view = data.subarray(1,4);
        const first = upload(view);
        view.set([9,8,7]);
        const second = upload(view);
        const a = await first, b = await second;
        if (a.bytes().join()!=="0,255,4" || b.bytes().join()!=="9,8,7") throw Error("aliased upload");
        const snapshot = a.bytes(); snapshot.fill(11);
        if (a.takeBytes().join()!=="0,255,4" || a.status!==200) throw Error("snapshot mutated body");
        let failed=false;
        try { a.bytes(); } catch(e) { failed=e instanceof __btErrors.BodyUnavailableError; }
        if(!failed) throw Error("consumed body available");
        if ((await upload(new Uint8Array(0))).bytes().length !== 0) throw Error("empty upload");
        if ((await upload("plain")).text()!=="plain") throw Error("mixed body site");
        const json = await vu.post('/echo',{json:{v:new Uint8Array([3])},body:data});
        if(json.json().v[0]!==3 || Array.isArray(json.json().v)) throw Error("nested JSON or precedence");
    "#);
    let s = run(&f);
    assert_clean(&s);
    assert_eq!(s.requests(), 5);
}

#[test]
fn udp_keepalive_uses_metadata_for_send_and_receive() {
    let peer = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = peer.local_addr().unwrap().port();
    peer.set_read_timeout(Some(std::time::Duration::from_secs(3)))
        .unwrap();
    let server = std::thread::spawn(move || {
        let mut buffer = [0; 16];
        let (_, addr) = peer.recv_from(&mut buffer).unwrap();
        peer.send_to(b"pong", addr).unwrap();
    });
    let body = r#"
        const sent = await vu.udpSend({socketId:"ping",host:"127.0.0.1",port:PORT,
            payload:"ping",waitForResponse:false});
        if (!sent.ok || sent.status !== 204 || sent.size !== 0) throw Error("send metadata");
        const reply = await vu.udpReceive({socketId:"ping",timeout:"2s",closeSocket:true});
        if (!reply.ok || reply.status !== 200 || reply.size !== 4 ||
            reply.latency < 0 || reply.duration !== reply.latency) throw Error("receive metadata");
    "#
    .replace("PORT", &port.to_string());
    let (f, code) = ts_flow_code("stop", &body);
    assert_eq!(code.matches(r#", "metadata")"#).count(), 2, "{code}");
    assert_clean(&run(&f));
    server.join().unwrap();
}

#[test]
fn udp_body_retention_preserves_match_metrics_and_transfers_once() {
    let peer = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = peer.local_addr().unwrap().port();
    peer.set_read_timeout(Some(std::time::Duration::from_secs(3)))
        .unwrap();
    let server = std::thread::spawn(move || {
        let mut buffer = [0; 64];
        for _ in 0..4 {
            let (n, addr) = peer.recv_from(&mut buffer).unwrap();
            peer.send_to(b"ping", addr).unwrap();
            peer.send_to(&buffer[..n], addr).unwrap();
        }
    });
    let code = r#"
        const endpoint = {socketId:"s",host:"127.0.0.1",port:PORT,timeout:"1s"};
        const body='{"n":7}', options={...endpoint,payload:body,match:'"n"'};
        function unavailable(fn) {
            try { fn(); } catch(e) { if(e instanceof __btErrors.BodyUnavailableError) return; throw e; }
            throw Error("body still available");
        }
        const first=await vu.udpSend({...options,name:"Discard send",response:"discard"});
        if(first.status!==200 || first.size!==body.length)throw Error("discard lost metadata");
        unavailable(()=>first.bytes());
        await vu.udpSend({...options,waitForResponse:false});
        const second=await vu.udpReceive({socketId:"s",name:"Discard receive",match:'"n"',response:"discard",timeout:"1s"});
        if(second.status!==200 || second.size!==body.length)throw Error("discard lost receive");
        unavailable(()=>second.takeBytes());
        const kept=await vu.udpSend(options);
        if(kept.text()!==body || kept.json().n!==7) throw Error("cache seed");
        const detached=kept.takeBytes();
        kept.releaseBody();
        for(const fn of [()=>kept.text(),()=>kept.json(),()=>kept.takeBytes()]) unavailable(fn);
        const later=await vu.udpSend({...options,closeSocket:true});
        detached[0]=0;
        if(later.bytes()[0]!==123 || detached[1]!==34 || kept.size!==body.length)throw Error("wrong ownership");
    "#.replace("PORT",&port.to_string());
    let s = run(&js(&code));
    server.join().unwrap();
    assert_clean(&s);
    for name in ["Discard send", "Discard receive"] {
        assert_eq!(
            s.entries[&(bt_engine::Kind::Request, name.into())].received,
            7
        );
    }
}

#[test]
fn udp_option_values_from_test_data_fail_the_sample_not_the_script() {
    use bt_engine::Kind;
    let code = r#"
        const endpoint = {host:"127.0.0.1", payload:"x", waitForResponse:false};
        const nan = await vu.udpSend({...endpoint, port:Number(vu.vars.missing), name:"No port"});
        const bind = await vu.udpSend({...endpoint, port:9, bindAddress:"localhost", name:"Bad bind"});
        const wait = await vu.udpSend({...endpoint, port:9, timeout:"later", name:"Bad timeout"});
        const buffer = await vu.udpSend({...endpoint, port:9, socketId:"s", receiveBufferSize:NaN, name:"Bad buffer"});
        if (nan.ok || bind.ok || wait.ok || buffer.ok) throw Error("unusable option accepted");
    "#;
    let s = run(&js(code));
    assert_eq!(s.script_errors, 0, "{:?}", reasons(&s));
    assert_eq!(s.errors(), 4, "{:?}", reasons(&s));
    for name in ["No port", "Bad bind", "Bad timeout", "Bad buffer"] {
        assert_eq!(s.entries[&(Kind::Request, name.into())].errors, 1);
    }
    assert!(
        reasons(&s)
            .iter()
            .any(|r| r.contains("port must be an integer") && r.contains("NaN")),
        "{:?}",
        reasons(&s)
    );
}

#[test]
fn websocket_routes_pushes_replies_and_control_frames_independently() {
    use futures_util::SinkExt;
    use yawc::{Frame, OpCode, WebSocket};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let peer = std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                let (done, mut completed) = tokio::sync::mpsc::unbounded_channel();
                let service = hyper::service::service_fn(
                    move |mut req: hyper::Request<hyper::body::Incoming>| {
                        let done = done.clone();
                        async move {
                            let (mut response, upgrade) = WebSocket::upgrade_with_options(
                                &mut req,
                                yawc::Options::default().with_low_latency_compression(),
                            )
                            .unwrap();
                            response.headers_mut().insert(
                                "sec-websocket-protocol",
                                http::HeaderValue::from_static("market"),
                            );
                            response.headers_mut().insert(
                                "set-cookie",
                                http::HeaderValue::from_static("feed=active; Path=/"),
                            );
                            tokio::spawn(async move {
                                let mut ws = upgrade.await.unwrap();
                                let mut request = Bytes::new();
                                let mut pair = Vec::new();
                                let mut pong_seen = false;
                                while let Ok(f) = ws.next_frame().await {
                                    match f.opcode() {
                                        OpCode::Text if f.payload().starts_with(b"order/") => {
                                            request = f.into_payload();
                                            ws.send(Frame::ping("wire-ping")).await.unwrap();
                                            ws.send(Frame::text("market noise")).await.unwrap();
                                            ws.send(Frame::text("challenge:123")).await.unwrap();
                                        }
                                        OpCode::Text if f.payload().as_ref() == b"answer:123" => {
                                            assert!(
                                                pong_seen,
                                                "incoming ping must get an automatic pong"
                                            );
                                            ws.send(Frame::text(format!(
                                                "receipt:{}",
                                                std::str::from_utf8(&request).unwrap()
                                            )))
                                            .await
                                            .unwrap();
                                        }
                                        OpCode::Text if f.payload().starts_with(b"pair/") => {
                                            pair.push(f.into_payload());
                                            if pair.len() == 2 {
                                                ws.send(Frame::pong("unrelated pong"))
                                                    .await
                                                    .unwrap();
                                                for payload in pair.drain(..).rev() {
                                                    ws.send(Frame::text(payload)).await.unwrap();
                                                }
                                            }
                                        }
                                        OpCode::Pong if f.payload().as_ref() == b"wire-ping" => {
                                            pong_seen = true;
                                        }
                                        OpCode::Text if f.payload().as_ref() == b"finish" => {
                                            ws.send(Frame::text("final notification"))
                                                .await
                                                .unwrap();
                                            ws.send(Frame::close(
                                                yawc::close::CloseCode::Normal,
                                                b"done",
                                            ))
                                            .await
                                            .unwrap();
                                        }
                                        OpCode::Binary => {
                                            ws.send(Frame::binary(f.into_payload())).await.unwrap()
                                        }
                                        OpCode::Close => {
                                            let _ = ws.next_frame().await;
                                            break;
                                        }
                                        _ => {}
                                    }
                                }
                                done.send(()).unwrap();
                            });
                            Ok::<_, std::convert::Infallible>(response)
                        }
                    },
                );
                let mut jobs = tokio::task::JoinSet::new();
                for _ in 0..16 {
                    let (tcp, _) =
                        tokio::time::timeout(std::time::Duration::from_secs(6), listener.accept())
                            .await
                            .unwrap()
                            .unwrap();
                    jobs.spawn(
                        hyper::server::conn::http1::Builder::new()
                            .serve_connection(TokioIo::new(tcp), service.clone())
                            .with_upgrades(),
                    );
                }
                while jobs.join_next().await.is_some() {}
                // Upgraded connections outlive Hyper's HTTP connection drivers.
                for _ in 0..16 {
                    tokio::time::timeout(std::time::Duration::from_secs(6), completed.recv())
                        .await
                        .unwrap()
                        .unwrap();
                }
            });
    });
    let mut f = js("");
    let src=r#"
        import {flow,defineProject} from "breaktest";
        export const main=flow({name:"market",onError:"continue"},async vu=>{
            const options={url:"ws://ADDRESS",compression:true,headers:{"Sec-WebSocket-Protocol":"market"}};
            const connections = await vu.parallel([
                vu.wsConnect({...options,socketId:"prices"}),
                vu.wsConnect({...options,socketId:"orders"}),
            ]);
            for (const connection of connections) {
                if (connection.header("Sec-WebSocket-Protocol") !== "market" ||
                    !connection.header("Sec-WebSocket-Extensions")?.includes("permessage-deflate")) {
                    throw Error("missing upgrade response headers");
                }
            }
            await vu.get("COOKIE_CHECK_URL/handshake-cookie");
            async function exercise(socketId) {
                // Replay can encounter the same ID when recording stopped before a close.
                await vu.wsConnect({...options,socketId,countIncoming:socketId==="prices",incomingSampleName:"Prices push",on:[
                    {name:"Answer challenge",match:{regex:"^challenge:"},handle:async (vu, message)=>{
                        const reply=message.text().replace("challenge:","answer:");
                        await vu.wsSend({socketId,payload:reply});
                        vu.sample("Handler answered",0);
                    }},
                    {match:{exact:"challenge:123"},handle:async (vu,message)=>{
                        if(message.text()!=="challenge:123") throw Error("wrong exact match");
                        vu.sample("Exact match",0);
                    }},
                    {match:"receipt:order/",handle:async (vu,message)=>{
                        if(!message.text().endsWith("/"+socketId)) throw Error("wrong receipt in handler");
                        vu.sample("Audited reply",0);
                    }},
                    {match:new Uint8Array([0,128]),handle:async (vu,message)=>{
                        if(message.bytes()[1]!==128) throw Error("wrong binary match");
                        vu.sample("Binary match",0);
                    }},
                ]});
                const reused=await vu.wsConnect({...options,socketId,existingSessionAction:"reuse",on:[
                    {match:{exact:"challenge:123"},handle:async()=>{throw Error("reuse replaced the handlers");}}
                ]});
                if(!reused.ok || reused.status!==200)throw Error("a reused socket reports no handshake");
                const duplicate=await vu.wsConnect({...options,socketId,existingSessionAction:"fail"});
                if(duplicate.ok)throw Error("duplicate connection accepted");
                const id=vu.id+"/"+vu.iteration+"/"+socketId;
                const want="receipt:order/"+id;
                const reply=await vu.wsSend({socketId,payload:"order/"+id,match:{exact:want},timeout:"1s"});
                if(reply.text()!==want)throw Error("wrong receipt");
                if((await vu.wsReceive({socketId,match:"challenge:"})).text()!=="challenge:123")throw Error("handler consumed the receive copy");
                if((await vu.wsReceive({socketId,match:"market"})).text()!=="market noise")throw Error("lost queued push");
                const b=new Uint8Array(16384).fill(255);b.set([0,128],2);
                const r=await vu.wsSend({socketId,payload:b.subarray(2),match:new Uint8Array([0,128])});
                if(r.size!==16382 || r.bytes()[1]!==128)throw Error("corrupted binary");
                async function roundTrip(key) {
                    const payload="pair/"+id+"/"+key;
                    const reply=await vu.wsSend({socketId,payload,match:{exact:payload},timeout:"2s"});
                    if(reply.text()!==payload)throw Error("misrouted out-of-order reply");
                }
                await vu.parallel([()=>roundTrip("first"),()=>roundTrip("second")]);
                const miss=await vu.wsReceive({socketId,match:"missing",timeout:"5ms"});
                if(miss.ok || miss.status!==408)throw Error("timeout");
                const closed=await vu.wsSend({socketId,payload:"finish",match:{exact:"no more receipts"}});
                if(closed.ok || closed.status===408)throw Error("expected disconnect");
                if((await vu.wsReceive({socketId,match:"final"})).text()!=="final notification")throw Error("lost final message");
                await vu.wsClose({socketId});
            }
            await vu.parallel([()=>exercise("orders"),()=>exercise("prices")]);
        });
        export default defineProject({name:"ws",profiles:{local:{cookies:true}},tests:{test:{profile:"local",duration:"10s",flows:[{flow:main,loops:2,newUserEachIteration:false,stages:[{users:2}]}]}}});
    "#.replace("ADDRESS",&address.to_string()).replace("COOKIE_CHECK_URL", &f.base);
    let path = f.dir.join("breaktest.config.ts");
    std::fs::write(&path, src).unwrap();
    let project = bt_plan::typescript::prepare(&path).unwrap();
    f.loaded = project
        .resolve(&bt_engine::evaluate_project(&project.evaluation_script()).unwrap())
        .unwrap();
    let result = run(&f);
    assert_eq!(result.errors(), 24, "{:?}", reasons(&result));
    assert_eq!(result.script_errors, 0);
    assert_eq!(
        *f.seen.lock().unwrap(),
        vec![("/handshake-cookie".into(), "feed=active".into()); 4]
    );
    assert_eq!(
        result.entries[&(bt_engine::Kind::Request, "WS Close".into())].count,
        8
    );
    use bt_engine::Kind;
    assert_eq!(
        result.entries[&(Kind::Message, "Prices push".into())].count,
        28
    );
    let summary = result.to_json();
    let rows = summary["rows"].as_array().unwrap();
    let messages = rows.iter().find(|r| r["name"] == "Prices push").unwrap();
    assert_eq!(messages["kind"], "message");
    assert_eq!(messages["count"], 28);
    assert!(messages["perSecond"].as_f64().unwrap() > 0.);
    assert!(messages.get("avgMs").is_none() && messages.get("p95Ms").is_none());
    assert_eq!(
        result.requests(),
        rows.iter()
            .filter(|r| r["kind"] == "request")
            .map(|r| r["count"].as_u64().unwrap())
            .sum::<u64>()
    );
    assert!(!rows.iter().any(|r| r["name"] == "WS Connect / message"));
    for name in [
        "Handler answered",
        "Exact match",
        "Audited reply",
        "Binary match",
    ] {
        assert_eq!(
            result.entries[&(Kind::Custom, name.into())].count,
            8,
            "{name}"
        );
    }
    peer.join().unwrap();
}

#[test]
fn sse_streams_match_independently_and_cancel_pending_reads_on_close() {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let peer = std::thread::spawn(move || {
        for n in 0..2 {
            let (mut tcp, _) = listener.accept().unwrap();
            tcp.set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut r = BufReader::new(tcp.try_clone().unwrap());
            let mut line = String::new();
            while r.read_line(&mut line).unwrap() > 0 && !line.ends_with("\r\n\r\n") {}
            if n == 1 {
                tcp.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
                    .unwrap();
                break;
            }
            tcp.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=UTF-8\r\nConnection: close\r\n\r\n: heartbeat\r\nevent: noise\ndata: first\n\nevent: receipt\nid: 42\ndata: hello\ndata: world\n\n").unwrap();
            line.clear();
            assert_eq!(
                r.read_line(&mut line).unwrap(),
                0,
                "closing a session must close its HTTP connection"
            );
        }
    });
    let src=r#"
        const socketId="feed", url="http://127.0.0.1:PORT/feed";
        const open=await vu.sseConnect({socketId,url,listeners:{audit:{eventName:"receipt"}},incomingSampleName:"Push"});
        if(open.status!==200 || !open.header("content-type").startsWith("text/event-stream"))throw Error("handshake");
        if(!(await vu.sseConnect({socketId,url,existingSessionAction:"reuse"})).ok)throw Error("reuse");
        if((await vu.sseConnect({socketId,url,existingSessionAction:"fail"})).ok)throw Error("duplicate");
        const receipt=await vu.sseReceive({socketId,match:{eventId:"42",regex:"^hello"}});
        if(receipt.extracted.eventName!=="receipt" || receipt.text()!=="hello\nworld")throw Error("wrong reply");
        if((await vu.sseReceive({socketId,listener:"audit"})).extracted.eventId!=="42")throw Error("fanout");
        if((await vu.sseReceive({socketId})).text()!=="first")throw Error("lost unrelated event");
        const timeout=await vu.sseReceive({socketId,match:"missing",timeout:"5ms",failOnTimeout:false});
        if(timeout.status!==204 || !timeout.ok)throw Error("optional timeout");
        const required=await vu.sseReceive({socketId,timeout:"5ms"});
        if(required.status!==408)throw Error("required timeout");
        await vu.parallel([
            async()=>{const r=await vu.sseReceive({socketId,timeout:"2s"});if(r.status!==0 || r.ok)throw Error("close did not wake receive");},
            async()=>{await vu.sleep("10ms");await vu.sseClose({socketId});}
        ]);
        if((await vu.sseConnect({socketId,url})).status!==403)throw Error("lost handshake status");
    "#.replace("PORT",&port.to_string());
    let summary = run(&js(&src));
    peer.join().unwrap();
    assert_eq!(summary.script_errors, 0, "{:?}", reasons(&summary));
    assert_eq!(summary.errors(), 4, "{:?}", reasons(&summary));
    assert_eq!(
        summary.entries[&(bt_engine::Kind::Message, "Push".into())].count,
        2
    );
}

#[test]
fn sse_over_negotiated_http2_drains_complete_events_after_eof() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let peer = std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
                let certified =
                    rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
                let key = rustls::pki_types::PrivateKeyDer::try_from(
                    certified.signing_key.serialize_der(),
                )
                .unwrap();
                let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(
                    rustls::crypto::ring::default_provider(),
                ))
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(vec![certified.cert.der().clone()], key)
                .unwrap();
                config.alpn_protocols = vec![b"h2".to_vec()];
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                let (tcp, _) = listener.accept().await.unwrap();
                let tls = tokio_rustls::TlsAcceptor::from(Arc::new(config))
                    .accept(tcp)
                    .await
                    .unwrap();
                assert_eq!(tls.get_ref().1.alpn_protocol(), Some(b"h2".as_slice()));
                let service = service_fn(|req: hyper::Request<hyper::body::Incoming>| async move {
                    assert_eq!(req.version(), http::Version::HTTP_2);
                    assert_eq!(
                        req.into_body().collect().await.unwrap().to_bytes().as_ref(),
                        &[0, 255]
                    );
                    let mut burst = String::new();
                    for id in 0..1500 {
                        burst.push_str(&format!("id: {id}\ndata: complete\n\n"));
                    }
                    burst.push_str("event: done\ndata: end\n\ndata: partial");
                    Ok::<_, std::convert::Infallible>(
                        Response::builder()
                            .header("content-type", "text/event-stream")
                            .body(Full::new(Bytes::from(burst)))
                            .unwrap(),
                    )
                });
                let _ =
                    hyper::server::conn::http2::Builder::new(hyper_util::rt::TokioExecutor::new())
                        .serve_connection(TokioIo::new(tls), service)
                        .await;
            });
    });
    let f = js(&format!(
        r#"
        const socketId="h2";
        await vu.sseConnect({{socketId,url:"https://127.0.0.1:{port}/feed",method:"POST",body:new Uint8Array([0,255]),countIncoming:false,listeners:{{done:{{eventName:"done"}}}}}});
        // Wait for the whole burst to be queued before draining the default inbox.
        const done = await vu.sseReceive({{socketId,listener:"done"}});
        if (!done.ok) throw Error("burst did not finish");
        for(let i = 0; i < 1500; i++) {{
            const next=await vu.sseReceive({{socketId}});
            if(next.text()!=="complete" || next.extracted.eventId!==String(i))throw Error("corrupt burst at " + i);
        }}
        const queuedDone=await vu.sseReceive({{socketId}});
        if (queuedDone.extracted.eventName!=="done") throw Error("missing final event");
        const eof=await vu.sseReceive({{socketId,timeout:"2s"}});
        if(eof.ok || eof.status===408)throw Error("expected EOF");
        await vu.sseClose({{socketId}});
    "#
    ));
    let options = Options::new().test("test").workers(1).quiet(true);
    let result =
        bt_engine::run(Arc::new(bt_engine::compile(&f.loaded).unwrap()), &options).unwrap();
    peer.join().unwrap();
    assert_eq!(result.script_errors, 0, "{:?}", reasons(&result));
    assert_eq!(result.errors(), 1, "{:?}", reasons(&result));
}

#[test]
fn sse_each_vu_consumes_its_setup_streams_across_iterations() {
    let mut fixture = js("");
    let source = r#"
        import { flow, defineProject } from "breaktest";
        const ids = ["alerts", "catalog"];
        export const main = flow({
            name: "Streams",
            setup: async vu => {
                for (const socketId of ids)
                    await vu.sseConnect({ socketId, url: BASE + "/events/" + vu.id + "-" + socketId });
            },
            teardown: async vu => {
                for (const socketId of ids) await vu.sseClose({socketId});
            }
        }, async vu => {
            for (const socketId of ids) {
                const event = await vu.sseReceive({socketId});
                if (event.text() !== vu.id + "-" + socketId || event.extracted.eventId !== String(vu.iteration))
                    throw Error("event crossed a VU, stream, or iteration");
            }
        });
        export default defineProject({tests:{test:{duration:"5s",flows:[{flow:main,stages:[{users:4}],loops:3,newUserEachIteration:false}]}}});
    "#.replace("BASE",&serde_json::to_string(&fixture.base).unwrap());
    let path = fixture.dir.join("breaktest.config.ts");
    std::fs::write(&path, source).unwrap();
    let project = bt_plan::typescript::prepare(&path).unwrap();
    let json = bt_engine::evaluate_project(&project.evaluation_script()).unwrap();
    fixture.loaded = project.resolve(&json).unwrap();
    let summary = run(&fixture);
    assert_clean(&summary);
    assert_eq!(paths(&fixture).len(), 8);
    assert_eq!(
        summary.entries[&(bt_engine::Kind::Request, "SSE Receive".into())].count,
        24
    );
}

#[test]
fn websocket_connects_through_the_plans_host_addresses_and_to_ipv6_literals() {
    // A name only the plan's `hosts` can resolve: the fixture's HTTP server answers the upgrade.
    let f = fixture_of(|dir, address| {
        let code = format!(
            r#"
            const named = await vu.wsConnect({{socketId:"named", url:"ws://ws.test:{port}/named", timeout:"2s"}});
            if (named.ok || named.status === 0) throw Error("host address ignored: " + named.status);
        "#,
            port = address.port()
        );
        let mut main = bt_plan::json::script_flow(&bt_plan::json::flow_script(&code));
        main["onError"] = serde_json::json!("continue");
        let plan = serde_json::json!({
            "version": 3,
            "name": "WebSocket addresses",
            "profiles": {"local": {"http": {"baseUrl": format!("http://{address}"), "hosts": {"ws.test": "127.0.0.1"}}}},
            "flows": {"main": main},
            "tests": {"test": {"duration": "1m", "flows": [{"flow": "main", "loops": 1}]}},
        });
        bt_plan::from_json(&dir.join("plan.json"), &plan)
    });
    let s = run(&f);
    assert_eq!(s.script_errors, 0, "{:?}", reasons(&s));
    assert!(paths(&f).contains(&"/named".to_owned()), "{:?}", paths(&f));

    let Ok(listener) = std::net::TcpListener::bind("[::1]:0") else {
        return;
    };
    let port = listener.local_addr().unwrap().port();
    let peer = std::thread::spawn(move || {
        use std::io::{Read, Write};
        let (mut tcp, _) = listener.accept().unwrap();
        let mut head = [0; 1024];
        let _ = tcp.read(&mut head).unwrap();
        tcp.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
    });
    let code = r#"
        const literal = await vu.wsConnect({socketId:"v6", url:"ws://[::1]:PORT/", timeout:"2s"});
        if (literal.status !== 403) throw Error("IPv6 literal not reached: " + literal.status);
    "#
    .replace("PORT", &port.to_string());
    let s = run(&js(&code));
    peer.join().unwrap();
    assert_eq!(s.script_errors, 0, "{:?}", reasons(&s));
}

#[test]
fn websocket_proxy_connect_brackets_ipv6_literals() {
    use std::io::{BufRead, BufReader, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy = listener.local_addr().unwrap();
    let peer = std::thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        tcp.set_read_timeout(Some(std::time::Duration::from_secs(3)))
            .unwrap();
        let mut tcp = BufReader::new(tcp);
        let mut line = String::new();
        tcp.read_line(&mut line).unwrap();
        assert_eq!(line, "CONNECT [::1]:80 HTTP/1.1\r\n");
        line.clear();
        tcp.read_line(&mut line).unwrap();
        assert_eq!(line, "Host: [::1]:80\r\n");
        line.clear();
        tcp.read_line(&mut line).unwrap();
        assert_eq!(line, "\r\n");
        tcp.get_mut()
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .unwrap();
        line.clear();
        tcp.read_line(&mut line).unwrap();
        assert_eq!(line, "GET /stream HTTP/1.1\r\n");
        tcp.get_mut()
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
    });
    let fixture = fixture_of(|dir, address| {
        let code = r#"
            const reply = await vu.wsConnect({socketId:"proxied",url:"ws://[::1]/stream",timeout:"2s"});
            if (reply.status !== 403) throw Error("upgrade did not reach the tunnel");
        "#;
        let mut flow = bt_plan::json::script_flow(&bt_plan::json::flow_script(code));
        flow["onError"] = serde_json::json!("continue");
        let plan = serde_json::json!({
            "version": 3,
            "name": "Proxied IPv6 WebSocket",
            "profiles": {"local": {"http": {
                "baseUrl": format!("http://{address}"),
                "proxy": {"url": format!("http://{proxy}")},
            }}},
            "flows": {"main": flow},
            "tests": {"test": {"duration": "5s", "flows": [{"flow": "main", "loops": 1}]}},
        });
        bt_plan::from_json(&dir.join("plan.json"), &plan)
    });
    let summary = run(&fixture);
    peer.join().unwrap();
    assert_eq!(summary.script_errors, 0, "{:?}", reasons(&summary));
}

#[test]
fn sse_arrivals_are_messages_with_a_run_wide_event_type_limit() {
    use bt_engine::Kind;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let peer = std::thread::spawn(move || {
        use std::io::{BufRead, BufReader, Write};
        for connection in 0..6 {
            let (mut tcp, _) = listener.accept().unwrap();
            let mut request = BufReader::new(&mut tcp);
            loop {
                let mut line = String::new();
                assert!(request.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = String::from(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            );
            for n in 0..40 {
                body.push_str(&format!("event: order-{connection}-{n}\ndata: {n}\n\n"));
            }
            body.push_str("event: done\ndata: end\n\n");
            tcp.write_all(body.as_bytes()).unwrap();
        }
    });
    let code = r#"
        const socketId = "feed";
        await vu.sseConnect({socketId, url:"http://127.0.0.1:PORT/feed", name:"Feed"});
        const done = await vu.sseReceive({socketId, match:{eventName:"done"}, timeout:"2s"});
        if (!done.ok) throw Error("stream not read");
        await vu.sseClose({socketId});
    "#
    .replace("PORT", &port.to_string());
    let fixture = flow_fixture(
        &bt_plan::json::flow_script(&code),
        serde_json::json!({"flow": "main", "loops": 2, "stages": [{"users": 3}]}),
    );
    let options = Options::new().test("test").workers(2).quiet(true);
    let summary = bt_engine::run(
        Arc::new(bt_engine::compile(&fixture.loaded).unwrap()),
        &options,
    )
    .unwrap();
    assert_clean(&summary);
    peer.join().unwrap();
    assert_eq!(summary.requests(), 18);
    let arrivals: Vec<_> = summary
        .entries
        .iter()
        .filter(|((kind, name), _)| *kind == Kind::Message && name.starts_with("Feed / "))
        .collect();
    assert_eq!(arrivals.len(), 33);
    assert_eq!(
        arrivals.iter().map(|(_, stats)| stats.count).sum::<u64>(),
        6 * 41
    );
    assert_eq!(
        summary.entries[&(Kind::Message, "Feed / other".into())].count,
        6 * 41 - 32
    );
}

#[test]
fn udp_handlers_receive_unsolicited_datagrams_in_order_without_samples() {
    use std::{net::UdpSocket, time::Duration};

    let server = UdpSocket::bind("127.0.0.1:0").unwrap();
    server
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let port = server.local_addr().unwrap().port();
    let peer = std::thread::spawn(move || {
        let mut buf = [0; 64];
        let (n, client) = server.recv_from(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"open");
        for packet in [b"noise".as_slice(), b"push:1", b"push:2", &[0xff, 0x11]] {
            server.send_to(packet, client).unwrap();
        }
        let mut acknowledgements = Vec::new();
        for _ in 0..3 {
            let n = server.recv(&mut buf).unwrap();
            acknowledgements.push(buf[..n].to_vec());
        }
        assert!(acknowledgements.contains(&vec![0xff, 0x11]));
        let ordered: Vec<_> = acknowledgements
            .iter()
            .filter(|v| v.starts_with(b"ack"))
            .collect();
        assert_eq!(ordered, [b"ack:push:1", b"ack:push:2"]);
        server.send_to(b"done", client).unwrap();
    });
    let code = r#"
        const options = { socketId:"bus", report:"never", waitForResponse:false };
        const opened = await vu.udpSend({...options, host:"127.0.0.1", port:PORT, payload:"open", on:[
            { match:{regex:"^push:"}, handle:async (child, msg) => {
                await child.udpSend({...options, payload:"ack:"+msg.text()});
            }},
            { match:new Uint8Array([0xff]), handle:async (child, msg) => {
                await child.udpSend({...options, payload:msg.bytes()});
            }}
        ]});
        if (!opened.ok) throw Error("opening UDP socket failed");
        const explicit = await vu.udpReceive({socketId:"bus", report:"never", match:"push:1", timeout:"2s"});
        if (explicit.text() !== "push:1") throw Error("handler consumed the explicit receive");
        const done = await vu.udpReceive({socketId:"bus", report:"never", match:"done", timeout:"2s", closeSocket:true});
        if (done.text() !== "done") throw Error("missing callback acknowledgements");
    "#.replace("PORT", &port.to_string());
    let summary = run(&js(&code));
    peer.join().unwrap();
    assert_clean(&summary);
    assert_eq!(summary.requests(), 0);
    assert!(
        summary.entries.is_empty(),
        "unexpected handler samples: {:?}",
        reasons(&summary)
    );
}

/// A profile's `baseUrl` with variables in it (`http://${host}${prefix}`, as an imported
/// JMeter plan's HTTP Request Defaults have) is filled in with each user's values when a
/// request is sent, also from a call site whose request is kept.
#[test]
fn a_templated_base_url_is_filled_in_for_each_user() {
    let mut f = js("");
    let host = f.base.trim_start_matches("http://").to_owned();
    std::fs::write(f.dir.join("prefixes.csv"), "prefix\n/a\n/b\n").unwrap();
    let source = format!(
        r#"import {{flow,defineProject}} from 'breaktest';
        export const main=flow({{name:'main',onError:'continue'}},async vu=>{{
            for (const q of ['1', '2']) await vu.get('/templated', {{query: {{q}}}});
            await vu.get('/templated?q=3');
        }});
        export default defineProject({{profiles:{{local:{{http:{{baseUrl:'http://${{host}}${{prefix}}'}},files:['prefixes.csv'],variables:{{host:{host}}}}}}},tests:{{test:{{duration:'10s',profile:'local',flows:[{{flow:main,loops:2}}]}}}}}});
    "#,
        host = serde_json::to_string(&host).unwrap()
    );
    let path = f.dir.join("breaktest.config.ts");
    std::fs::write(&path, source).unwrap();
    let project = bt_plan::typescript::prepare(&path).unwrap();
    let json = bt_engine::evaluate_project(&project.evaluation_script()).unwrap();
    f.loaded = project.resolve(&json).unwrap();
    let s = run(&f);
    assert_clean(&s);
    assert_eq!(
        paths(&f),
        [
            "/a/templated?q=1",
            "/a/templated?q=2",
            "/a/templated?q=3",
            "/b/templated?q=1",
            "/b/templated?q=2",
            "/b/templated?q=3"
        ]
    );
}

#[test]
fn trace_headers_share_only_the_trace_within_a_user_iteration() {
    let f = js_module(
        r#"
        async function main(vu) {
            const a = vu.traceHeaders("group", true);
            const b = vu.traceHeaders("group");
            const c = vu.traceHeaders("other");
            const [,trace,span] = a.traceparent.split("-");
            if (!/^00-[0-9a-f]{32}-[0-9a-f]{16}-01$/.test(a.traceparent) ||
                /^0+$/.test(trace) || /^0+$/.test(span) ||
                a["request-id"] !== "|" + trace + "." + span || b["request-id"] ||
                b.traceparent === a.traceparent || !b.traceparent.includes(trace) ||
                c.traceparent.includes(trace) || vu.state.previous === trace)
                throw new Error("invalid trace context");
            vu.state.previous = trace;
            for (let i=0; i<2; i++) await vu.get('/json', {headers: {...vu.traceHeaders("group")}});
        }
    "#,
    );
    assert_clean(&run(&f));
    let seen = f.custom.lock().unwrap();
    let ids: Vec<_> = seen
        .iter()
        .map(|(_, headers)| {
            let header = &headers.iter().find(|(k, _)| k == "traceparent").unwrap().1;
            (&header[3..35], &header[36..52])
        })
        .collect();
    assert_eq!(ids.len(), 4);
    assert_eq!(ids[0].0, ids[1].0);
    assert_ne!(ids[0].1, ids[1].1);
    assert_ne!(ids[1].0, ids[2].0);
}

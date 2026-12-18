use bt_import::k6;
#[test]
fn converts_async_calls_and_deferred_groups_without_executing_source() {
    let source = "import http from 'k6/http'; import {group, sleep} from 'k6'; export const options={vus:1,duration:'1s'}; export default function(){group('Page',()=>{http.get('http://localhost/',{tags:{name:'Home'}});});sleep(1);}";
    let converted = k6::convert(source).unwrap();
    assert!(converted.source.contains("await vu.transaction"));
    assert!(converted.source.contains("await vu.get("));
    let dir = bt_test_support::TestDir::new("k6-convert");
    let path = dir.join("flow.ts");
    std::fs::write(&path, &converted.source).unwrap();
    let project = bt_plan::typescript::prepare(&path).unwrap();
    let script = format!(
        "process.stdout.write(eval({}));",
        serde_json::to_string(&project.evaluation_script()).unwrap()
    );
    let output = std::process::Command::new("node")
        .arg("-e")
        .arg(script)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !project
            .resolve(&String::from_utf8(output.stdout).unwrap())
            .unwrap()
            .has_errors()
    );
}
#[test]
fn rejects_post_request_checks_and_shared_mutation() {
    assert!(
        k6::convert("import {check} from 'k6'; export default function(){check({},{});}").is_err()
    );
    assert!(
        k6::convert("const state={count:0}; export default function(){state.count++;}")
            .unwrap_err()
            .iter()
            .any(|s| s.contains("Mutable module state"))
    );
}

#[test]
fn native_requests_discard_unused_assignments_and_fold_response_consumers() {
    let plan = k6::convert(
        r#"import http from 'k6/http'; import {check} from 'k6';
export default function() {
  let response;
  response = http.get('/first');
  response = http.post('/login','payload',{headers:{Accept:'text/plain'}});
  check(response, {'success': r => r.status === 200, 'welcome': r => r.body.includes('Welcome')});
  const token = response.headers['X-Token'];
  const name = String(response.json('user.name'));
  http.get('/next', {headers:{token,name}});
}"#,
    )
    .unwrap()
    .source;
    let flow = plan.split("function __tests").next().unwrap();
    assert!(
        !flow.contains("response =") && !flow.contains("__response("),
        "{flow}"
    );
    for expected in [
        "await vu.get('/first')",
        "await vu.post('/login'",
        "body: 'payload'",
        "status: 200",
        "contains:",
        "jsonpath:",
        "header:",
        "vu.vars[",
    ] {
        assert!(flow.contains(expected), "{expected} missing from {flow}");
    }
}
#[test]
fn retains_values_used_by_custom_code_and_obeys_shadowing() {
    let plan=k6::convert("import http from 'k6/http'; export default function(){ const r=http.get('/used'); {const r=http.get('/unused');} return r.body; }").unwrap().source;
    let flow = plan.split("function __tests").next().unwrap();
    assert!(flow.contains("const r=await vu.get('/used')"));
    assert!(flow.contains("return r.text()"));
    assert!(flow.contains("{await vu.get('/unused');}"));
}

#[test]
fn checks_inline_requests_and_keeps_only_the_live_assignment() {
    let result = k6::convert("import http from 'k6/http'; import {check} from 'k6'; export default function(){ check(http.get('/inline'),{ok:r=>r.status===204}); let r; r=http.get('/unused'); r=http.get('/live'); http.post('/echo',r.body); }").unwrap().source;
    assert!(result.contains("await vu.get('/inline', { check: [{ status: 204 }] })"));
    assert!(!result.contains("r=await vu.get('/unused')"));
    assert!(result.contains("r=await vu.get('/live')"));
    assert!(result.contains("body: r.text()"));
}

#[test]
fn keeps_json_types_for_arithmetic_and_extracts_interpolated_tokens() {
    let source = r#"import http from 'k6/http'; export default function(){
        const r=http.get('/session');
        const token=r.json('session.token');
        const count=r.json('count');
        http.get(`/items/${token}/${count+1}`);
    }"#;
    let result = k6::convert(source).unwrap().source;
    assert!(
        result.contains(r#"jsonpath: "$.session.token""#)
            || result.contains("jsonpath: '$.session.token'")
    );
    assert!(result.contains("const r=await vu.get("));
    assert!(result.contains("const count=r.json()?.["));
}

#[test]
fn quotes_header_keys_and_preserves_shorthand_and_computed_values() {
    let result = k6::convert(
        r#"import http from 'k6/http';
const sharedHeaders = { Accept: '*/*', 'X-Test': 'yes' };
export default function() {
    const origin = 'example', custom = 'X-Custom', other = {};
    http.get('/a', {headers: {origin, [custom]: origin, ...other}});
    http.batch([{url: '/b', params: {headers: sharedHeaders}}]);
}"#,
    )
    .unwrap()
    .source;
    assert!(result.contains(r#""Accept": '*/*'"#));
    assert!(result.contains(r#""X-Test": 'yes'"#));
    assert!(result.contains(r#""origin": origin, [custom]: origin"#));
    assert!(result.contains("await vu.parallel("));
    assert!(result.contains("    await vu.parallel([\n      vu.get('/b', { headers: sharedHeaders })\n    ], { concurrency:"));
}

#[test]
fn reports_the_header_binding_if_it_can_escape_or_be_mutated() {
    for mutation in [
        "const alias = h; alias.Accept = 'other';",
        "h.Accept = 'other';",
    ] {
        let source = format!(
            "import http from 'k6/http'; const h={{Accept:'*/*'}}; export default function(){{{mutation} http.get('/',{{headers:h}});}}"
        );
        assert!(
            k6::convert(&source)
                .unwrap_err()
                .iter()
                .any(|error| error.contains("Mutable module state `h`"))
        );
    }
}

#[test]
fn a_request_whose_url_changes_gets_a_readable_name() {
    let source = "import http from 'k6/http'; const BASE = 'https://shop.test'; export default function(){ const id = 7; http.get(`${BASE}/items/${id}/reviews`); http.get(`${BASE}/items?page=${id}`); http.get('https://cdn.test/v/161228022047873/seg.m4s'); http.get(`${BASE}/x/${id}`, {tags:{name:'Mine'}}); }";
    let converted = k6::convert(source).unwrap();
    let code = &converted.source;
    assert!(code.contains("name: \"/items/{id}/reviews\""), "{code}");
    assert!(code.contains("name: \"/v/{id}/seg.m4s\""), "{code}");
    // A value in the query only, and a name of the script's own, leave the request as it is.
    assert_eq!(code.matches("name: ").count(), 4, "{code}"); // with the flow's own
    assert!(
        code.contains("name: 'Mine'") || code.contains("name: \"Mine\""),
        "{code}"
    );
}

#[test]
fn custom_metrics_record_samples_of_the_user() {
    let source = "import http from 'k6/http';\nimport { Trend, Counter } from 'k6/metrics';\nconst listTime = new Trend('list_time', true);\nconst calls = new Counter('calls');\nfunction record(started) { listTime.add(Date.now() - started, { name: 'list' }); }\nexport const options = { vus: 1, iterations: 2 };\nexport default function () {\n  const started = Date.now();\n  http.get('https://api.example.test/items');\n  record(started);\n  calls.add(1);\n}\n";
    let converted = k6::convert(source).unwrap();
    let out = &converted.source;
    assert!(
        out.contains("class Trend {") && out.contains("class Counter {"),
        "{out}"
    );
    assert!(
        out.contains("import type { VU } from 'breaktest';"),
        "{out}"
    );
    assert!(out.contains("async function record(vu, started) { listTime.add(vu, Date.now() - started, { name: 'list' }); }"), "{out}");
    assert!(out.contains("await record(vu, started);"), "{out}");
    assert!(out.contains("calls.add(vu, 1);"), "{out}");
    assert!(converted.notes.iter().any(|n| n.contains("k6/metrics")));
    // The classes come before the script's code, which makes the metrics as the module loads.
    let dir = bt_test_support::TestDir::new("k6-metrics");
    let path = dir.join("flow.ts");
    std::fs::write(&path, out).unwrap();
    let project = bt_plan::typescript::prepare(&path).unwrap();
    let script = format!(
        "process.stdout.write(eval({}));",
        serde_json::to_string(&project.evaluation_script()).unwrap()
    );
    let output = std::process::Command::new("node")
        .arg("-e")
        .arg(script)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !project
            .resolve(&String::from_utf8(output.stdout).unwrap())
            .unwrap()
            .has_errors()
    );
    assert!(
        k6::convert("import { Summary } from 'k6/metrics'; export default function(){}")
            .unwrap_err()
            .iter()
            .any(|e| e.contains("Summary from k6/metrics"))
    );
}
#[test]
fn vu_and_iteration_numbers_are_the_slot_s() {
    let source = "import http from 'k6/http'; export default function(){http.get(`http://localhost/user/${__VU}/${__ITER}`);}";
    let converted = k6::convert(source).unwrap();
    assert!(
        converted.source.contains("${vu.slot}/${vu.slotIteration}"),
        "{}",
        converted.source
    );
}

#[test]
fn traceparent_in_a_k6_header_constant_generates_a_span_at_each_call() {
    let source = r#"import http from 'k6/http';
const h = { TraceParent: '00-12345678901234567890123456789012-1111111111111111-01', Accept: '*/*' };
export default function() {
    http.get('/a', {headers: h});
    http.batch([{url:'/b', params:{headers:h}}]);
}"#;
    let code = k6::convert_module_with_traces(source, "shop", || bt_import::Traceparent::Generate)
        .unwrap()
        .source;
    assert_eq!(code.matches("...vu.traceHeaders(").count(), 2, "{code}");
}

#[test]
fn rewritten_trace_headers_keep_runtime_mutations_without_changing_the_shared_object() {
    use bt_import::Traceparent;
    let source = r#"import http from 'k6/http';
export default function() {
    const headers = { TraceParent: '00-12345678901234567890123456789012-1111111111111111-01', 'X-Version': 'old' };
    headers['X-Version'] = 'new';
    http.get('/a', {headers});
    headers['X-Version'] = 'latest';
    http.get('/b', {headers});
}"#;
    let choices: [(bt_import::TracePrompt, usize); 2] =
        [(|| Traceparent::Generate, 2), (|| Traceparent::Remove, 0)];
    for (ask, expected) in choices {
        let code = k6::convert_module_with_traces(source, "shop", ask)
            .unwrap()
            .source;
        assert_eq!(code.matches("'old'").count(), 1, "{code}");
        assert_eq!(code.matches("Object.entries(headers)").count(), 2, "{code}");
        assert_eq!(code.matches("...vu.traceHeaders(").count(), expected);
    }
}

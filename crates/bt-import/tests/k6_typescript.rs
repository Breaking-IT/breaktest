use bt_import::k6;
#[test]
fn converts_async_calls_and_deferred_groups_without_executing_source() {
    let source = "import http from 'k6/http'; import {group, sleep} from 'k6'; export const options={vus:1,duration:'1s'}; export default function(){group('Page',()=>{http.get('http://localhost/',{tags:{name:'Home'}});});sleep(1);}";
    let converted = k6::convert(source).unwrap();
    assert!(converted.source.contains("await vu.transaction"));
    assert!(converted.source.contains(r#"await vu.sleep("1000ms")"#));
    assert!(!converted.source.contains("__sleep"));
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
    assert!(!plan.contains("function __tests"), "{plan}");
    assert!(plan.contains(r#"duration: "30s""#), "{plan}");
    let flow = &plan;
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
    assert!(code.contains(r#"name: "/items""#), "{code}");
    assert_eq!(code.matches("name: ").count(), 6, "{code}"); // including the flow and project names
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

#[test]
fn split_project_uses_native_workloads_and_inline_steps() {
    let source = r#"import http from 'k6/http';
import {sleep} from 'k6';
export const options = {vus: 3, duration: '45s', batch: 7};
function home() { http.get('/home'); }
function shared() { http.get('/shared'); }
export default function () {
    home();
    shared();
    const pause = 0.125;
    sleep(pause);
    const requests = ['/first', ['POST', '/second', 'payload'], {url: '/last'}];
    http.batch(requests);
    shared();
}"#;
    let project = k6::convert_project(source, "shop").unwrap();
    let config = project.config.unwrap();
    let flow = project.source;
    for expected in [
        "import { shop } from './flows/shop'",
        "export default defineProject",
        "users: 3",
        "duration: \"45s\"",
    ] {
        assert!(config.contains(expected), "{expected} in {config}");
    }
    for absent in [
        "__env",
        "defineProject",
        "__sleep",
        "__tests",
        "__batch",
        "__params",
        "__response",
        "function home",
        "const options",
        "const requests",
    ] {
        assert!(!flow.contains(absent), "{absent} in {flow}");
    }
    for expected in [
        "await vu.get('/home')",
        "await vu.sleep(`${Number(pause) * 1000}ms`)",
        "await vu.parallel([",
        "vu.post('/second', { body: 'payload' })",
        "concurrency: 7",
        "function shared(vu)",
    ] {
        assert!(flow.contains(expected), "{expected} in {flow}");
    }
}

#[test]
fn computed_options_and_consumed_batches_preserve_runtime_behavior() {
    let source = r#"import http from 'k6/http';
export const options = {vus: Number(__ENV.USERS || 1), duration: '30s'};
export default function () {
    const urls = ['/first', '/second'];
    const responses = http.batch(urls);
    console.log(responses[0].body);
}"#;
    let project = k6::convert_project(source, "shop").unwrap();
    let config = project.config.unwrap();
    assert!(
        config.contains("__tests(") && config.contains("shop, options"),
        "{config}"
    );
    assert!(
        project.source.contains("env(\"USERS\", '')")
            && !project.source.contains("new Proxy({},")
            && project.source.contains("__response(await vu.request("),
        "{}",
        project.source
    );
    let unused = k6::convert("import http from 'k6/http'; export default function () {const urls=['/a']; urls.push('/b'); http.batch(urls);}").unwrap().source;
    assert!(
        unused.contains("function __batch")
            && !unused.contains("__response(")
            && !unused.contains("function __request"),
        "{unused}"
    );
}

#[test]
fn project_import_does_not_replace_an_existing_flow_or_configuration() {
    let dir = bt_test_support::TestDir::new("k6-collisions");
    let script = dir.join("Shop.js");
    std::fs::write(&script, "export default function () {}").unwrap();
    let folder = dir.join("project");
    let config = folder.join("breaktest.config.ts");
    let flow = folder.join("flows/shop.ts");
    std::fs::create_dir_all(flow.parent().unwrap()).unwrap();
    std::fs::write(&flow, "original").unwrap();
    assert!(k6::convert_file(&script, &folder).is_err());
    assert_eq!(std::fs::read_to_string(&flow).unwrap(), "original");
    assert!(!config.exists());
    std::fs::remove_file(&flow).unwrap();
    std::fs::write(&config, "original").unwrap();
    assert!(k6::convert_file(&script, &folder).is_err());
    assert!(!flow.exists());
    assert_eq!(std::fs::read_to_string(&config).unwrap(), "original");
}

#[test]
fn trace_choices_apply_to_split_k6_projects_in_studio_and_on_disk() {
    let source = r#"import http from 'k6/http';
export default function() {
    http.get('/a', {headers: {traceparent: 'recorded'}});
}"#;
    let project =
        k6::convert_project_with_traces(source, "shop", || bt_import::Traceparent::Generate)
            .unwrap();
    assert!(project.source.contains("...vu.traceHeaders("));
    assert!(project.config.unwrap().contains("./flows/shop"));
    let dir = bt_test_support::TestDir::new("k6-traces");
    let script = dir.join("Shop.js");
    std::fs::write(&script, source).unwrap();
    let folder = dir.join("project");
    let (entry, _) =
        k6::convert_file_with_traces(&script, &folder, || bt_import::Traceparent::Remove).unwrap();
    assert_eq!(entry, folder.join("breaktest.config.ts"));
    let flow = std::fs::read_to_string(folder.join("flows/shop.ts")).unwrap();
    assert!(
        flow.contains("vu.get(") && !flow.contains("traceparent"),
        "{flow}"
    );
}

#[test]
fn shared_iterations_keep_the_exact_total_in_literal_and_computed_options() {
    for options in [
        "{vus:10,iterations:101}",
        "{scenarios:{default:{executor:'shared-iterations',vus:10,iterations:101,maxDuration:'10m'}}}",
        "{vus:5+5,iterations:100+1}",
        "{scenarios:{default:{executor:'shared-iterations',vus:5+5,iterations:101}}}",
    ] {
        let source = format!(
            "import http from 'k6/http'; export const options={options}; export default function(){{http.get('http://localhost/');}}"
        );
        let out = k6::convert(&source).unwrap().source;
        let dir = bt_test_support::TestDir::new("k6-shared");
        let path = dir.join("flow.ts");
        std::fs::write(&path, &out).unwrap();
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
            "{}\n{out}",
            String::from_utf8_lossy(&output.stderr)
        );
        let loaded = project
            .resolve(&String::from_utf8(output.stdout).unwrap())
            .unwrap();
        assert!(!loaded.has_errors(), "{out}");
        let entry = &loaded.plan.as_ref().unwrap().tests["default"].flows[0];
        assert_eq!(entry.max_iterations, Some(101));
        assert_eq!(entry.loops, None);
        assert_eq!(entry.stages[0].users, Some(10));
    }
}

#[test]
fn protocol_shared_iteration_bounds() {
    for vus in ["3", "1+2"] {
        for (fields, n) in [
            ("", 1),
            (",iterations:2", 2),
            (",iterations:3", 3),
            (",iterations:4", 4),
        ] {
            let mut cases = vec![format!(
                "{{scenarios:{{s:{{executor:'shared-iterations',vus:{vus}{fields}}}}}}}"
            )];
            if n != 1 {
                cases.push(format!("{{vus:{vus}{fields}}}"));
            }
            for options in cases {
                let source =
                    format!("export const options={options}; export default function(){{}}");
                let result = k6::convert(&source)
                    .map_err(|e| e.join(" "))
                    .and_then(|converted| {
                        let dir = bt_test_support::TestDir::new("k6-bounds");
                        let path = dir.join("flow.ts");
                        std::fs::write(&path, converted.source).unwrap();
                        let project = bt_plan::typescript::prepare(&path).unwrap();
                        let output = std::process::Command::new("node")
                            .arg("-e")
                            .arg(project.evaluation_script())
                            .output()
                            .unwrap();
                        output
                            .status
                            .success()
                            .then_some(())
                            .ok_or_else(|| String::from_utf8_lossy(&output.stderr).into_owned())
                    });
                if n < 3 {
                    let error = result.expect_err(&options);
                    assert!(
                        error.contains("iterations")
                            && error.contains(&n.to_string())
                            && error.contains('3'),
                        "{error}"
                    );
                } else {
                    result.unwrap();
                }
            }
        }
    }
}

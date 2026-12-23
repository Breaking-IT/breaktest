//! End-to-end checks use the real CLI, V8, HTTP executor and JSON writer boundary.
use bt_test_support::{HttpServer, Response, TestDir};
use std::process::{Command, Output};
struct Fixture {
    dir: TestDir,
    base: String,
}
impl Fixture {
    fn new() -> Self {
        let server = HttpServer::start(|request| {
            let body = if request.method == "GET" && request.target.starts_with("/secret") {
                if request
                    .header("authorization")
                    .is_some_and(|v| v.eq_ignore_ascii_case("bearer fixture-runtime-only-token"))
                {
                    r#"{"authenticated":true}"#
                } else {
                    r#"{"authenticated":false}"#
                }
            } else if request.method == "GET" && request.target.starts_with("/list") {
                r#"{"products":[{"id":"p1"},{"id":"p2"},{"id":"p3"}]}"#
            } else if request.method == "POST" {
                r#"{"id":"order1"}"#
            } else {
                r#"{"products":[{"id":"p1"}],"ok":true}"#
            };
            Response::json(body).close()
        });
        Self {
            dir: TestDir::new("cli-ts"),
            base: server.base_url(),
        }
    }
    fn write(&self, name: &str, source: &str) {
        let path = self.dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, source).unwrap();
    }
    // Use the real compiler installed by Studio without requiring permission to create
    // directory symlinks on Windows.
    fn local_tsc(&self, project: &str, package: &std::path::Path) {
        let entry = package.join("bin/tsc");
        self.write(
            &format!("{project}/node_modules/typescript/bin/tsc"),
            &format!("require({});", serde_json::to_string(&entry).unwrap()),
        );
    }
    fn bt(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_bt"))
            .args(args)
            .current_dir(&self.dir)
            .output()
            .unwrap()
    }
}
fn summary(output: &Output) -> serde_json::Value {
    assert!(
        !String::from_utf8_lossy(&output.stderr).contains("panicked"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|v| v["type"] == "summary")
        .unwrap_or_else(|| {
            panic!(
                "no summary: {} {}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            )
        })
}
#[test]
fn real_ts_modules_events_after_parallel_and_packed_execution() {
    let f = Fixture::new();
    f.write("flows/purchase.ts",r#"import {flow} from 'breaktest'; export default flow({name:'Purchase',onError:'continue'},async vu=>{await vu.transaction('Browse',async()=>{const [r]=await vu.parallel([()=>vu.get('/products',{name:'Products',extract:{id:{jsonpath:'$.products[0].id'}},check:{status:200},after(r,s){if(r.extracted.id!=='p1')s.fail('bad id');}}),()=>vu.get('/categories',{name:'Categories',check:{status:200}})],{concurrency:2});await vu.post('/checkout',{name:'Checkout',json:{id:r.extracted.id},check:{status:200}});});});"#);
    f.write("breaktest.config.ts",&format!("import {{defineProject}} from 'breaktest';import purchase from './flows/purchase';export default defineProject({{profiles:{{local:{{http:{{baseUrl:{:?},responseTimeout:'2s'}}}}}},tests:{{smoke:{{duration:'3s',profile:'local',flows:[{{flow:purchase,loops:1}}]}}}}}});",f.base));
    let output = f.bt(&["--format", "json", "validate", ".", "--test", "smoke"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let s = summary(&output);
    assert_eq!(s["requests"], 3);
    assert_eq!(s["errors"], 0);
    let packed = f.bt(&["pack", ".", "--output", "project.btz"]);
    assert!(
        packed.status.success(),
        "{}",
        String::from_utf8_lossy(&packed.stderr)
    );
    let output = f.bt(&[
        "--format",
        "json",
        "validate",
        "project.btz",
        "--test",
        "smoke",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(summary(&output)["requests"], 3);
}
#[test]
fn hook_failure_is_original_request_failure_before_json_publication() {
    let f = Fixture::new();
    f.write("flow.ts",&format!("import {{flow}} from 'breaktest';export default flow({{name:'Manual',onError:'continue'}},async vu=>{{await vu.get({:?},{{name:'Cart',check:{{status:200}},after(r,s){{s.fail('manual validation failure');}}}});}});",format!("{}/cart",f.base)));
    let output = f.bt(&["--format", "json", "validate", "flow.ts"]);
    assert!(!output.status.success());
    let s = summary(&output);
    assert_eq!(s["requests"], 1);
    assert_eq!(s["errors"], 1);
    let events: Vec<serde_json::Value> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .filter(|v: &serde_json::Value| v["type"] == "sample" && v["kind"] == "request")
        .collect();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["status"], 200);
    assert_eq!(events[0]["ok"], false);
    assert!(
        events[0]["error"]
            .as_str()
            .unwrap()
            .contains("manual validation failure")
    );
}
#[test]
fn check_reports_configuration_exceptions() {
    let f = Fixture::new();
    f.write(
        "flow.ts",
        "throw new Error('must not run');export default {}; ",
    );
    let output = f.bt(&["check", "flow.ts", "--strict"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("must not run"));
}

#[test]
fn emitted_legacy_after_fails_same_native_request() {
    let f = Fixture::new();
    let plan = serde_json::json!({
        "version": 3,
        "name": "Imported",
        "profiles": {"local": {"http": {"baseUrl": f.base}}},
        "flows": {"main": {"onError": "continue", "steps": [{"request": {
            "name": "Imported cart",
            "path": "/cart",
            "id": "recording-cart",
            "after": [{"script": {"inline": "response.ok = false; response.message = \"cart invalid\";"}}],
        }}]}},
        "tests": {"smoke": {"duration": "3s", "profile": "local", "flows": [{"flow": "main", "loops": 1}]}},
    });
    let source = bt_codegen::emit(&bt_codegen::ir::decode(&plan).unwrap()).unwrap();
    f.write("breaktest.config.ts", &source);
    let output = f.bt(&["--format", "json", "validate", ".", "--test", "smoke"]);
    assert!(!output.status.success());
    let s = summary(&output);
    assert_eq!(s["requests"], 1);
    assert_eq!(s["errors"], 1);
    let events: Vec<serde_json::Value> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .filter(|v: &serde_json::Value| v["type"] == "sample" && v["kind"] == "request")
        .collect();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["status"], 200);
    assert_eq!(events[0]["ok"], false);
    assert!(
        events[0]["error"]
            .as_str()
            .unwrap()
            .contains("cart invalid"),
        "{}",
        events[0]
    );
}

#[test]
fn curl_and_supported_k6_output_execute() {
    let f = Fixture::new();
    let curl = f.bt(&[
        "import-curl",
        &format!("curl {}/cart", f.base),
        "--out",
        "curl",
    ]);
    assert!(
        curl.status.success(),
        "{}",
        String::from_utf8_lossy(&curl.stderr)
    );
    let result = f.bt(&["--format", "json", "validate", "curl"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(summary(&result)["requests"], 1);
    f.write("source.js", &format!("import http from 'k6/http'; export const options={{vus:1,duration:'1s'}};export default function(){{http.get({:?});}}", format!("{}/cart", f.base)));
    let converted = f.bt(&["import-k6", "source.js", "--out", "k6.ts"]);
    assert!(
        converted.status.success(),
        "{}",
        String::from_utf8_lossy(&converted.stderr)
    );
    let result = f.bt(&["--format", "json", "validate", "k6.ts"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(summary(&result)["requests"], 1);
}

#[test]
fn emitted_variables_and_inline_scripts_preserve_native_values() {
    let f = Fixture::new();
    let plan = serde_json::json!({
        "version": 3,
        "name": "Variables",
        "profiles": {"local": {"http": {"baseUrl": f.base}, "variables": {"prefix": "/cart"}}},
        "flows": {"main": {"onError": "continue", "steps": [
            {"request": {
                "name": "Variables",
                "path": "${prefix}/${suffix}",
                "before": [{"script": {"inline": r#"vars.put("suffix", "ready");"#}}],
                "after": [{"script": {"inline": r#"if (vars.get("prefix") !== "/cart" || vars.get("suffix") !== "ready") throw new Error("lost vars"); vars.put("result", "done");"#}}],
            }},
            {"request": {"path": "/${result}"}},
        ]}},
        "tests": {"smoke": {"duration": "3s", "profile": "local", "flows": [{"flow": "main", "loops": 1}]}},
    });
    f.write(
        "breaktest.config.ts",
        &bt_codegen::emit(&bt_codegen::ir::decode(&plan).unwrap()).unwrap(),
    );
    let output = f.bt(&["--format", "json", "validate", ".", "--test", "smoke"]);
    assert!(
        output.status.success(),
        "{} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let s = summary(&output);
    assert_eq!(s["requests"], 2);
    assert_eq!(s["errors"], 0);
    assert_eq!(s["scriptErrors"], 0);
    let events: Vec<serde_json::Value> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .filter(|v: &serde_json::Value| v["type"] == "sample" && v["kind"] == "request")
        .collect();
    assert!(events[0]["url"].as_str().unwrap().ends_with("/cart/ready"));
    assert!(events[1]["url"].as_str().unwrap().ends_with("/done"));
}

#[test]
fn secret_bindings_stay_out_of_pack_and_bind_at_execution() {
    let f = Fixture::new();
    f.write("breaktest.config.ts", &format!(r#"import {{flow,defineProject,secret}} from 'breaktest';
export const main=flow({{name:'Secrets'}},async vu=>{{
 await vu.get('/secret',{{check:{{jsonpath:'$.authenticated',equals:'true'}}}});
 await vu.get('/secret',{{headers:{{Authorization:'Bearer '+vu.secret('TOKEN')}},check:{{jsonpath:'$.authenticated',equals:'true'}},after(r,s){{if(!vu.secret('TOKEN'))s.fail('missing hook binding');}}}});
}});
export default defineProject({{secrets:['TOKEN'],profiles:{{local:{{http:{{baseUrl:{:?}}},headers:{{Authorization:'Bearer '+secret('TOKEN')}}}}}},tests:{{smoke:{{duration:'3s',profile:'local',flows:[{{flow:main,loops:1}}]}}}}}});
"#,f.base));
    let missing = f.bt(&["validate", ".", "--test", "smoke"]);
    assert!(!missing.status.success());
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("missing runtime secret binding: TOKEN")
    );
    f.write(
        "runtime-secrets.json",
        r#"{"TOKEN":"fixture-runtime-only-token"}"#,
    );
    let result = f.bt(&[
        "--format",
        "json",
        "validate",
        ".",
        "--test",
        "smoke",
        "--secret-file",
        "runtime-secrets.json",
    ]);
    assert!(
        result.status.success(),
        "{} {}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(summary(&result)["requests"], 2);
    let packed = f.bt(&["pack", ".", "--output", "secret-project.btz"]);
    assert!(
        packed.status.success(),
        "{}",
        String::from_utf8_lossy(&packed.stderr)
    );
    let archive = bt_plan::archive::Archive::open(&f.dir.join("secret-project.btz")).unwrap();
    for file in archive.manifest.files.keys() {
        assert!(
            !String::from_utf8_lossy(
                archive
                    .get(if file == "plan.json" {
                        &archive.manifest.entry
                    } else {
                        file.strip_prefix("files/").unwrap()
                    })
                    .unwrap()
            )
            .contains("fixture-runtime-only-token"),
            "secret embedded in {file}"
        );
    }
    let missing = f.bt(&["validate", "secret-project.btz", "--test", "smoke"]);
    assert!(!missing.status.success());
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("missing runtime secret binding: TOKEN")
    );
    let result = f.bt(&[
        "--format",
        "json",
        "validate",
        "secret-project.btz",
        "--test",
        "smoke",
        "--secret-file",
        "runtime-secrets.json",
    ]);
    assert!(
        result.status.success(),
        "{} {}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(summary(&result)["requests"], 2);
}

#[test]
fn uncaught_script_error_fails_cli_without_fabricating_http_request() {
    let f = Fixture::new();
    f.write("flow.ts","import {flow} from 'breaktest';export default flow({name:'Broken'},async vu=>{throw new Error('script-only failure');});");
    let output = f.bt(&["--format", "json", "validate", "flow.ts"]);
    assert!(!output.status.success());
    let s = summary(&output);
    assert_eq!(s["requests"], 0);
    assert_eq!(s["errors"], 0);
    assert_eq!(s["scriptErrors"], 1);
    let events: Vec<serde_json::Value> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    assert!(events.iter().any(|event| {
        event["type"] == "diagnostic"
            && event["message"]
                .as_str()
                .unwrap_or("")
                .contains("script-only failure")
    }));
    assert!(
        !events
            .iter()
            .any(|event| event["type"] == "sample" && event["kind"] == "request")
    );
}

/// A pause that is not a duration (`5` has no unit) fails `bt validate` and names the value
/// and the flow, also when the flow catches the error (here inside a `vu.retry`): it does not
/// silently end the iteration. The rest of the flow does not run.
#[test]
fn an_invalid_pause_fails_validation_and_says_where() {
    let f = Fixture::new();
    let base = &f.base;
    for (name, pause) in [
        ("plain", "await vu.sleep({ fixed: \"5\" });"),
        (
            "caught",
            "await vu.retry({ times: 1 }, async () => { try { await vu.sleep({ fixed: \"5\" }); } catch (e) {} });",
        ),
    ] {
        f.write(
            &format!("{name}/breaktest.config.ts"),
            &format!("import {{flow}} from 'breaktest';\nexport default flow({{ name: 'Checkout' }}, async (vu) => {{\n    await vu.transaction('one', async () => {{ await vu.get('{base}/one'); }});\n    {pause}\n    await vu.get('{base}/two', {{ name: 'two' }});\n}});\n"),
        );
        let output = f.bt(&["--format", "json", "validate", name]);
        assert!(
            !output.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        let s = summary(&output);
        assert_eq!(s["scriptErrors"], 1, "{name}: {s}");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let messages: Vec<String> = stdout
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter(|e| e["type"] == "diagnostic")
            .map(|e| e["message"].as_str().unwrap_or("").to_owned())
            .collect();
        assert!(
            messages.iter().any(|m| m.contains("flow `Checkout`")
                && m.contains(r#"vu.sleep({"fixed":"5"})"#)
                && m.contains("`5` has no unit")),
            "{name}: {messages:?}"
        );
        assert!(
            !stdout.contains(r#""name":"two""#),
            "{name}: the flow went on after the pause: {stdout}"
        );
    }
}

/// A request option `id` names the request in validation samples. Options that change per
/// call (a template) work too.
#[test]
fn request_id_names_the_request_in_validation_samples() {
    let f = Fixture::new();
    let base = &f.base;
    f.write(
        "breaktest.config.ts",
        &format!("import {{flow}} from 'breaktest';\nexport default flow({{}}, async (vu) => {{\n    await vu.get('{base}/a', {{ id: 'new-one' }});\n    for (let i = 0; i < 2; i++) await vu.get('{base}/d', {{ id: `loop-${{i}}` }});\n    await vu.get('{base}/e');\n}});\n"),
    );
    let output = f.bt(&["validate", ".", "--events"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let samples: Vec<serde_json::Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .filter(|e: &serde_json::Value| e["type"] == "sample" && e["kind"] == "request")
        .collect();
    let ids: Vec<Option<&str>> = samples.iter().map(|e| e["rec"].as_str()).collect();
    assert_eq!(
        ids,
        [Some("new-one"), Some("loop-0"), Some("loop-1"), None],
        "{samples:?}"
    );
}

#[test]
fn validation_shows_sse_arrival_data_without_consuming_the_event() {
    let f = Fixture::new();
    let server = HttpServer::start(|_| {
        Response::ok("event: KeepAlive\ndata: ping\n\n")
            .header("Content-Type", "text/event-stream")
            .close()
    });
    let url = format!("{}/feed", server.base_url());
    f.write(
        "breaktest.config.ts",
        &format!(
            r#"import {{flow}} from 'breaktest';
export default flow({{}}, async (vu) => {{
    const socketId = "feed";
    await vu.sseConnect({{socketId, url: "{url}", name: "Shipments",
        method: "POST", headers: {{"x-topic": "shipping"}}, body: "subscribe"}});
    await vu.sseReceive({{socketId, name: "Read", timeout: "2s"}});
    await vu.sseClose({{socketId}});
}});"#
        ),
    );
    let output = f.bt(&["validate", ".", "--events"]);
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{stdout}");
    let samples: Vec<serde_json::Value> = stdout
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .filter(|e: &serde_json::Value| e["type"] == "sample")
        .collect();
    let opening = samples
        .iter()
        .find(|e| e["name"] == "Shipments")
        .expect(&stdout);
    assert_eq!(opening["url"], url);
    let headers = opening["requestHeaders"].as_str().unwrap();
    assert!(headers.starts_with("POST /feed HTTP/1.1"));
    assert!(headers.contains("x-topic: shipping"));
    assert!(headers.contains("accept: text/event-stream"));
    assert_eq!(opening["requestBody"], "subscribe");
    assert!(opening["sseOpening"].is_number());
    for (name, kind) in [("Shipments / KeepAlive", "custom"), ("Read", "request")] {
        let sample = samples.iter().find(|e| e["name"] == name).expect(&stdout);
        assert_eq!(sample["kind"], kind);
        assert_eq!(sample["sseSource"], opening["sseOpening"]);
        assert!(sample["requestBody"].is_null());
        assert_eq!(sample["protocol"], "SSE");
        assert_eq!(sample["received"], 4);
        assert_eq!(sample["responseBody"], "ping");
    }
}

#[test]
fn validation_shows_response_bodies_even_with_a_legacy_discard() {
    let f = Fixture::new();
    let base = &f.base;
    f.write(
        "breaktest.config.ts",
        &format!("import {{flow}} from 'breaktest';\nexport default flow({{}}, async (vu) => {{\n    await vu.get('{base}/plain', {{ id: 'plain' }});\n    await vu.get('{base}/extracts', {{ id: 'extracts', extract: {{ p: {{ jsonpath: '$.products[0].id' }} }} }});\n    await vu.get('{base}/keep', {{ id: 'keep' }});\n    await vu.get('{base}/discard', {{ id: 'discard', response: 'discard' }});\n}});\n"),
    );
    let output = f.bt(&["validate", ".", "--events"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let samples: Vec<serde_json::Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .filter(|e: &serde_json::Value| e["type"] == "sample" && e["kind"] == "request")
        .collect();
    let body = |id: &str| samples.iter().find(|e| e["rec"] == id).unwrap()["responseBody"].clone();
    let shown = r#"{"products":[{"id":"p1"}],"ok":true}"#;
    assert_eq!(body("plain"), shown, "{samples:?}");
    assert_eq!(body("extracts"), shown);
    assert_eq!(body("keep"), shown);
    assert_eq!(body("discard"), shown);
}

#[test]
fn all_matches_are_an_array_in_a_later_request() {
    let f = Fixture::new();
    let base = &f.base;
    f.write(
        "breaktest.config.ts",
        &format!("import {{flow}} from 'breaktest';\nexport default flow({{}}, async (vu) => {{\n    const r = await vu.get('{base}/list', {{ id: 'list', extract: {{ items: {{ jsonpath: '$.products[*].id', which: 'all' }} }} }});\n    await vu.get(`{base}/next/${{vu.vars.items[1]}}/${{vu.vars.items.length}}/${{r.extracted.items[2]}}`, {{ id: 'next' }});\n}});\n"),
    );
    let output = f.bt(&["validate", ".", "--events"]);
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let samples: Vec<serde_json::Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .filter(|e: &serde_json::Value| e["type"] == "sample" && e["kind"] == "request")
        .collect();
    let next = samples
        .iter()
        .find(|e| e["rec"] == "next")
        .unwrap_or_else(|| panic!("{samples:?}"));
    assert!(next.to_string().contains("/next/p2/3/p3"), "{next}");
    assert_eq!(next["ok"], true, "{next}");
}

/// `bt init-types` declares the all-match variables of the project's extractors as `string[]`,
/// `bt check --typecheck` refreshes that declaration, and the real compiler accepts array use
/// of such a variable and text use of the others, and rejects an array as a header value.
#[test]
fn init_types_declares_all_match_variables_for_the_compiler() {
    let f = Fixture::new();
    let flow = |extract: &str| {
        format!(
            r#"import {{ flow }} from "breaktest";
export default flow({{ name: "f" }}, async (vu) => {{
    const r = await vu.get("/list", {{ extract: {{ items: {{ jsonpath: "$.items[*].id", which: "all" }}, token: {{ jsonpath: "$.t" }}{extract} }} }});
    const all: string[] = r.extracted.items;
    const one: string | undefined = r.extracted.token;
    await vu.get("/x", {{ headers: {{ x: vu.vars.token }} }});
    const tenth: string = vu.vars.items[9];
    const count: number = vu.vars.items.length;
    for (const id of vu.vars.items) {{ const text: string = id; }}
    // @ts-expect-error an array is not a header value
    await vu.get("/z", {{ headers: {{ x: vu.vars.items }} }});
    // @ts-expect-error the matches are no longer one text
    vu.vars.items.split("\n");
    // @ts-expect-error the response's list is not one text
    const text: string = r.extracted.items;
}});
"#
        )
    };
    f.write("flow.ts", &flow(""));
    let output = f.bt(&["init-types", "."]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let vars = std::fs::read_to_string(f.dir.join("vars.d.ts")).unwrap();
    assert!(
        vars.contains("\"items\": string[];")
            && vars.contains("\"token\": string;")
            && vars.contains("extracted by GET /list, flow.ts line 3"),
        "{vars}"
    );
    f.write(
        "flow.ts",
        &flow(r#", ids: { regex: "id=(\\d+)", match: "all" }"#),
    );
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/studio/node_modules/typescript");
    if tsc.is_dir() {
        f.local_tsc(".", &tsc);
    }
    let output = f.bt(&["check", "--typecheck", "flow.ts"]);
    let vars = std::fs::read_to_string(f.dir.join("vars.d.ts")).unwrap();
    assert!(
        vars.contains("\"ids\": string[];") && vars.contains("\"items\": string[];"),
        "{vars}"
    );
    if tsc.is_dir() {
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    } else {
        eprintln!("apps/studio/node_modules/typescript is missing: the compiler check is skipped");
    }
}

/// `bt init-types` writes the Playwright types next to the API, and the real compiler checks a
/// browser flow with them (the DOM library loaded, as the generated tsconfig.json leaves `lib`
/// unset) and rejects a misspelt page method.
#[test]
fn init_types_lets_the_compiler_check_a_browser_flow() {
    let f = Fixture::new();
    let flow = |call: &str| {
        format!(
            r#"import {{ flow }} from "breaktest";
import type {{ Playwright }} from "breaktest";

async function search(page: Playwright.Page, term: string): Promise<number> {{
    await page.getByRole("searchbox").fill(term);
    await page.getByRole("button", {{ name: "Search" }}).click();
    await page.waitForURL(url => url.pathname === "/results");
    return page.locator(".result").count();
}}

export default flow({{ name: "f" }}, async (vu) => {{
    const page = await vu.page();
    page.on("response", response => {{ if (response.status() >= 500) log.warn(response.url()); }});
    await page.{call}("/");
    const found: number = await search(page, "shoes");
    await page.locator("input[type=file]").setInputFiles({{ name: "a.txt", mimeType: "text/plain", buffer: new Uint8Array([1]) }});
    const cookies = await (await vu.browserContext()).cookies();
    const title = await page.evaluate(() => document.title);
    if (found === 0 || !cookies.length || !title) throw new Error("nothing found");
}});
"#
        )
    };
    f.write("flow.ts", &flow("goto"));
    let output = f.bt(&["init-types", "."]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let types = std::fs::read_to_string(f.dir.join("playwright.d.ts")).unwrap();
    assert!(types.contains("export namespace Playwright {"));
    let output = f.bt(&["check", "flow.ts"]);
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/studio/node_modules/typescript");
    if !tsc.is_dir() {
        eprintln!("apps/studio/node_modules/typescript is missing: the compiler check is skipped");
        return;
    }
    f.local_tsc(".", &tsc);
    let output = f.bt(&["check", "--typecheck", "flow.ts"]);
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    f.write("flow.ts", &flow("gotoo"));
    let output = f.bt(&["check", "--typecheck", "flow.ts"]);
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !output.status.success() && text.contains("Property 'gotoo' does not exist on type 'Page'"),
        "{text}"
    );
}

/// A JMX with a JSR223 sampler and pre- and post-processor scripts imports into a project that
/// runs: the untranslated sampler fails as a transaction named after it, with an error that says
/// what to translate, and the rest of the flow runs, the requests around the scripts included.
#[test]
fn an_imported_untranslated_script_sampler_fails_as_its_transaction_and_the_rest_runs() {
    let f = Fixture::new();
    let fixtures =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../bt-import/tests/fixtures");
    let (host, port) = f
        .base
        .trim_start_matches("http://")
        .split_once(':')
        .unwrap();
    let jmx = std::fs::read_to_string(fixtures.join("untranslated.jmx"))
        .unwrap()
        .replace(">untranslated.test<", &format!(">{host}<"))
        .replace(">8080<", &format!(">{port}<"));
    f.write("untranslated.jmx", &jmx);
    std::fs::copy(fixtures.join("customers.csv"), f.dir.join("customers.csv")).unwrap();
    let imported = f.bt(&["import-jmx", "untranslated.jmx", "--out", "project"]);
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    let source = std::fs::read_to_string(f.dir.join("project/flows/users.ts")).unwrap();
    assert!(
        source.contains("TODO(bt import): translate the JSR223 sampler \"Compute totals\""),
        "{source}"
    );
    let output = f.bt(&["--format", "json", "validate", "project"]);
    let (stdout, stderr) = (
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    // The requests pass; the sampler's transaction fails, and the log says what to translate.
    assert!(output.status.success(), "{stderr}\n{stdout}");
    let s = summary(&output);
    assert_eq!(
        (s["requests"].as_u64(), s["errors"].as_u64()),
        (Some(4), Some(0)),
        "{s}"
    );
    assert!(stderr.contains("not translated: the JSR223 sampler \"Compute totals\" (groovy, 4 lines) from scripts/compute_totals-"), "{stderr}");
    let samples: Vec<serde_json::Value> = stdout
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .filter(|e: &serde_json::Value| e["type"] == "sample")
        .collect();
    let sample = |name: &str| {
        samples
            .iter()
            .find(|e| e["name"] == name)
            .unwrap_or_else(|| panic!("{name} in {samples:?}"))
    };
    assert_eq!(
        (
            sample("Compute totals")["kind"].as_str(),
            sample("Compute totals")["ok"].as_bool()
        ),
        (Some("transaction"), Some(false))
    );
    for name in ["Login", "Item", "State", "Page"] {
        assert_eq!(sample(name)["ok"], true, "{}", sample(name));
    }
    assert_eq!(
        sample("Sign in")["ok"],
        true,
        "the transaction around the request with scripts"
    );
    // The ForEach over every match, the CSV row and the counter, in the requests after the sampler.
    assert!(
        sample("Item")["url"]
            .as_str()
            .unwrap()
            .ends_with("/items/order1"),
        "{}",
        sample("Item")
    );
    assert!(
        sample("Page")["url"]
            .as_str()
            .unwrap()
            .ends_with("/list?page=001&m=anna@example.com"),
        "{}",
        sample("Page")
    );
}

/// A project whose flow (`body`, run once per iteration) reads `data/users.csv` with `csv()`
/// as `users`; `bt validate` runs one iteration, so bodies loop for several rows.
fn csv_project(f: &Fixture, data: &str, options: &str, body: &str) {
    f.write("data/users.csv", data);
    f.write("breaktest.config.ts", &format!("import {{csv,flow,defineProject}} from 'breaktest';\nconst users = csv('data/users.csv', {options});\nexport const main = flow({{name:'Users'}}, async vu => {{\n    {body}\n}});\nexport default defineProject({{profiles:{{local:{{http:{{baseUrl:{:?}}}}}}},tests:{{smoke:{{duration:'5s',profile:'local',flows:[{{flow:main,loops:1}}]}}}}}});\n", f.base));
}
fn request_urls(output: &Output) -> Vec<String> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["type"] == "sample" && v["kind"] == "request")
        .map(|v| {
            v["url"].as_str().unwrap().rsplit_once("/u/").map_or_else(
                || v["url"].as_str().unwrap().to_owned(),
                |(_, tail)| tail.to_owned(),
            )
        })
        .collect()
}
fn stderr_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// A profile's CSV file gives the user its next row at the start of every iteration, not
/// once when the user starts.
#[test]
fn a_profile_file_gives_every_iteration_the_next_row() {
    let f = Fixture::new();
    f.write("data/users.csv", "id\n1\n2\n3\n");
    f.write("breaktest.config.ts", &format!("import {{flow,defineProject}} from 'breaktest';\nexport const main = flow({{name:'Users'}}, async vu => {{\n    await vu.get(`/u/${{vu.vars.id}}`);\n}});\nexport default defineProject({{profiles:{{local:{{http:{{baseUrl:{:?}}},files:['data/users.csv']}}}},tests:{{smoke:{{duration:'30s',profile:'local',flows:[{{flow:main,loops:3}}]}}}}}});\n", f.base));
    let output = f.bt(&["run", ".", "--test", "smoke", "--quiet", "--csv", "-"]);
    assert!(output.status.success(), "{}", stderr_of(&output));
    let csv = String::from_utf8_lossy(&output.stdout);
    let rows: Vec<&str> = ["/u/1", "/u/2", "/u/3"]
        .into_iter()
        .filter(|path| csv.contains(path))
        .collect();
    assert_eq!(rows, ["/u/1", "/u/2", "/u/3"], "{csv}");
}
const FOUR_ROWS: &str = "for (let i = 0; i < 4; i++) { const row: any = users.next(vu); await vu.get(`/u/${row.id}/${row.email}/${row.name}`); }";

#[test]
fn ragged_csv_rows_are_padded_or_trimmed_and_reported_once() {
    let f = Fixture::new();
    csv_project(
        &f,
        "id,email,name\n1,a@x,Ann\n\n2,b@x\n3,c@x,Cy,extra\n4,d@x,Di,more,more\n",
        "{onEnd:'stopUser'}",
        FOUR_ROWS,
    );
    let output = f.bt(&[
        "--format", "json", "validate", ".", "--test", "smoke", "--events",
    ]);
    assert!(output.status.success(), "{}", stderr_of(&output));
    // The blank line is skipped, the short row's name is "", extra fields are ignored.
    assert_eq!(
        request_urls(&output),
        ["1/a@x/Ann", "2/b@x/", "3/c@x/Cy", "4/d@x/Di"]
    );
    let err = stderr_of(&output);
    assert_eq!(err.matches("data/users.csv").count(), 2, "{err}");
    assert_eq!(
        err.matches("line 4 has 2 of 3 fields; the missing columns are empty")
            .count(),
        1,
        "{err}"
    );
    assert_eq!(
        err.matches(
            "line 5 has 4 fields, more than the 3 columns; the extra fields are ignored in 2 row(s)"
        )
        .count(),
        1,
        "{err}"
    );
}

#[test]
fn a_csv_column_the_file_lacks_fails_validation_and_names_the_columns_but_a_load_run_reads_undefined()
 {
    let f = Fixture::new();
    csv_project(
        &f,
        "id,email,name\n1,a@x,Ann\n",
        "{}",
        "const row: any = users.next(vu); await vu.get(`/u/${row.id}/${row.emial}`);",
    );
    let output = f.bt(&["--format", "json", "validate", ".", "--test", "smoke"]);
    assert!(!output.status.success());
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        stderr_of(&output)
    );
    assert!(
        text.contains(r#"CSV data/users.csv has no column \"emial\" (columns: id, email, name)"#)
            || text
                .contains(r#"CSV data/users.csv has no column "emial" (columns: id, email, name)"#),
        "{text}"
    );
    // Load runs keep the plain row: the guard exists in validation only, so no per-row cost.
    let run = f.bt(&["--format", "json", "run", ".", "--test", "smoke"]);
    assert!(
        run.status.success(),
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        stderr_of(&run)
    );
    let s = summary(&run);
    assert_eq!(s["requests"], 1);
    assert_eq!(s["scriptErrors"], 0);
}

#[test]
fn profile_csv_files_give_empty_text_for_missing_fields_and_warn_once() {
    let f = Fixture::new();
    f.write(
        "data/users.csv",
        "id,email,name\n1,a@x,Ann\n2,b@x\n3,c@x,Cy,extra\n",
    );
    // A load run does not show requests, so the flow fails when a row is not what it expects.
    f.write("breaktest.config.ts", &format!("import {{flow,defineProject}} from 'breaktest';\nconst expected = ['1/a@x/Ann', '2/b@x/', '3/c@x/Cy'];\nexport const main = flow({{name:'Users'}}, async vu => {{ const got = `${{vu.vars.id}}/${{vu.vars.email}}/${{vu.vars.name}}`; if (got !== expected[vu.iteration]) throw new Error('row ' + vu.iteration + ' was ' + got); await vu.get('/ok'); }});\nexport default defineProject({{profiles:{{local:{{http:{{baseUrl:{:?}}},files:['data/users.csv']}}}},tests:{{smoke:{{duration:'5s',profile:'local',flows:[{{flow:main,loops:3,newUserEachIteration:false}}]}}}}}});\n", f.base));
    let output = f.bt(&[
        "--format",
        "json",
        "run",
        ".",
        "--test",
        "smoke",
        "--workers",
        "1",
        "--quiet",
    ]);
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        stderr_of(&output)
    );
    let s = summary(&output);
    assert_eq!(
        (s["requests"].as_u64(), s["scriptErrors"].as_u64()),
        (Some(3), Some(0)),
        "{s}"
    );
    let err = stderr_of(&output);
    assert_eq!(err.matches("line 3 has 2 of 3 fields").count(), 1, "{err}");
    assert_eq!(
        err.matches("line 4 has 4 fields, more than the 3 columns")
            .count(),
        1,
        "{err}"
    );
}

#[test]
fn csv_delimiter_and_quoting_still_apply_to_ragged_files() {
    let f = Fixture::new();
    csv_project(
        &f,
        "id;email;name\n1;\"a;b@x\";Ann\n2;\"c@x\"\n",
        "{delimiter:';',onEnd:'stopUser'}",
        &FOUR_ROWS.replace("i < 4", "i < 2"),
    );
    let output = f.bt(&[
        "--format", "json", "validate", ".", "--test", "smoke", "--events",
    ]);
    assert!(output.status.success(), "{}", stderr_of(&output));
    assert_eq!(request_urls(&output), ["1/a;b@x/Ann", "2/c@x/"]);
}

/// `bt check` names the recordings no request uses, once that is known for sure; an id
/// without a recording is fine.
#[test]
fn check_warns_about_orphaned_recordings_only_when_the_ids_are_known() {
    let f = Fixture::new();
    let flow = |options: &str| {
        format!(
            "import {{flow}} from 'breaktest';\nconst shared = {{accept: 'application/json'}};\nexport default flow({{name: 'F'}}, async vu => {{\n  await vu.get('/a', {{id: 'used', headers: {{...shared}}}});\n  await vu.get('/b', {options});\n}});\n"
        )
    };
    f.write("breaktest.config.ts", &flow("{id: 'no-recording'}"));
    f.write("recorded/used.json", r#"{"version": 1, "id": "used", "request": {"method": "GET", "url": "http://x/a"}, "response": {"status": 200}}"#);
    f.write("recorded/gone.json", r#"{"version": 1, "id": "gone", "request": {"method": "GET", "url": "http://x/c"}, "response": {"status": 200}}"#);
    let checked = f.bt(&["--format", "json", "check", "."]);
    let report: serde_json::Value = serde_json::from_slice(&checked.stdout).unwrap();
    let orphans: Vec<&serde_json::Value> = report["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == "orphaned-recording")
        .collect();
    assert_eq!(orphans.len(), 1, "{report}");
    assert!(
        std::path::Path::new(orphans[0]["file"].as_str().unwrap()).ends_with("recorded/gone.json")
            && orphans[0]["severity"] == "warning",
        "{report}"
    );
    assert_eq!(report["errors"], 0, "{report}");
    // Text output names the file too.
    let text = f.bt(&["check", "."]);
    assert!(
        String::from_utf8_lossy(&text.stderr).contains(
            f.dir
                .join("recorded")
                .join("gone.json")
                .to_string_lossy()
                .as_ref()
        ),
        "{}",
        String::from_utf8_lossy(&text.stderr)
    );
    // An id only a run can know: no recording is called unused.
    f.write("breaktest.config.ts", &flow("{id: vu.vars.which}"));
    let checked = f.bt(&["--format", "json", "check", "."]);
    let report: serde_json::Value = serde_json::from_slice(&checked.stdout).unwrap();
    assert!(
        !report["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "orphaned-recording"),
        "{report}"
    );
}

#[test]
fn check_evaluates_inputs_and_locates_model_and_source_diagnostics() {
    let f = Fixture::new();
    let flow = "import {flow} from 'breaktest';\nexport default flow({},async vu=>{\n  vu.log.info(vu.vars.missing);\n  throw Error('flow body ran');\n});";
    f.write("flows/used.ts", flow);
    f.write("flows/other.ts", flow);
    f.write("flows/loose.ts", flow);
    let config = "import {defineProject,env} from 'breaktest';\nimport used from './flows/used';\nimport './flows/other';\nexport default defineProject({\n profiles:{local:{default:true}},\n tests:{smoke:{duration:env('DURATION'),flows:[{flow:used,loops:1}]}},\n});";
    f.write("breaktest.config.ts", config);
    let run = |args: &[&str]| {
        let out = f.bt(args);
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let missing = run(&["check", ".", "--format", "json"]);
    assert!(
        missing["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["line"] == 6 && d["message"].as_str().unwrap().contains("DURATION")),
        "{missing}"
    );
    f.write("params.json", r#"{"DURATION":"bad"}"#);
    let bad = run(&[
        "check",
        ".",
        "--param-file",
        "params.json",
        "--format",
        "json",
    ]);
    assert!(
        bad["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["line"] == 6 && d["column"].as_u64().unwrap() > 1),
        "{bad}"
    );
    let good = run(&[
        "check",
        ".",
        "--param-file",
        "params.json",
        "--param",
        "DURATION=1m",
        "--format",
        "json",
    ]);
    assert_eq!(good["errors"], 0, "{good}");
    for (code, file, line) in [
        ("unimported-flow", "flows/loose.ts", 2),
        // A flow the configuration imports is a flow of the project, no test needed: it is
        // checked like the others, and nothing says it is unused.
        ("unset-variable", "flows/other.ts", 3),
        ("unset-variable", "flows/used.ts", 3),
    ] {
        assert!(
            good["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["code"] == code
                    && std::path::Path::new(d["file"].as_str().unwrap()).ends_with(file)
                    && d["line"] == line
                    && d["column"].as_u64().unwrap() > 0),
            "{good}"
        );
    }
    f.write(
        "breaktest.config.ts",
        &config.replace(
            "duration:env('DURATION'),flows:[{flow:used,loops:1}]",
            "profile:'missing',duration:'1m',flows:[]",
        ),
    );
    let invalid = run(&["check", ".", "--format", "json"]);
    for code in ["unknown-profile", "empty-test"] {
        assert!(
            invalid["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["code"] == code && d["line"] == 6),
            "{invalid}"
        );
    }
}

#[test]
fn examples_and_guide_projects_pass_check() {
    let f = Fixture::new();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for folder in ["shop", "benchmark-rust", "uploads", "typescript", "browser"] {
        let out = f.bt(&["check", root.join(folder).to_str().unwrap()]);
        assert!(out.status.success(), "{folder}: {}", stderr_of(&out));
    }
    let guide = include_str!("../../../docs/TYPESCRIPT.md");
    let mut configs = vec![];
    // Only complete example files have a filename comment on their first line.
    for block in guide.split("\n```ts\n").skip(1) {
        let code = block
            .split_once("\n```")
            .expect("unclosed TypeScript fence")
            .0;
        let Some(file) = code
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("// "))
            .filter(|file| file.ends_with(".ts"))
        else {
            continue;
        };
        if file == "breaktest.config.ts" {
            configs.push(code);
        } else {
            f.write(file, code);
        }
    }
    f.write(
        "data/customers.csv",
        "email,firstName\na@example.test,Ann\n",
    );
    f.write("data/sip-accounts.csv", "user,password\n1001,secret\n");
    for config in configs {
        f.write("breaktest.config.ts", config);
        let out = f.bt(&["check", "."]);
        assert!(out.status.success(), "{}", stderr_of(&out));
    }
    for file in std::fs::read_dir(f.dir.join("flows")).unwrap().flatten() {
        let out = f.bt(&["check", file.path().to_str().unwrap()]);
        assert!(out.status.success(), "{}", stderr_of(&out));
    }
}

#[test]
fn check_finds_csv_and_pause_errors_in_their_sources() {
    let f = Fixture::new();
    f.write("flows/used.ts","import {csv,flow} from 'breaktest';\nconst rows=csv('absent.csv',{delimiter:'::'});\nexport default flow({},async vu=>{await vu.sleep({random:{min:vu.vars.low,max:vu.vars.high}});await vu.sleep(vu.vars.unit);});");
    f.write("breaktest.config.ts","import {defineProject} from 'breaktest';import used from './flows/used';\nexport default defineProject({\nprofiles:{local:{default:true,variables:{low:'5s',high:'2s',unit:'25'}}},\ntests:{smoke:{duration:'1m',flows:[{flow:used,loops:1}]}}});");
    let result = f.bt(&["check", ".", "--format", "json"]);
    assert!(!result.status.success());
    let r: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    for (code, file, line) in [
        ("missing-file", "flows/used.ts", 2),
        ("csv-options", "flows/used.ts", 2),
        ("think-range", "breaktest.config.ts", 3),
        ("think-duration", "breaktest.config.ts", 3),
    ] {
        assert!(
            r["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["code"] == code
                    && d["line"] == line
                    && d["column"].as_u64().unwrap() > 1
                    && std::path::Path::new(d["file"].as_str().unwrap()).ends_with(file)),
            "{r}"
        );
    }
}

#[test]
fn har_header_and_rule_flags_and_recorder_delay_flags() {
    let f = Fixture::new();
    f.write(
        "sample.har",
        include_str!("../../bt-import/tests/fixtures/header-sets/recording.har"),
    );
    f.write("correlation-rules.json", "invalid json");
    let bad = f.bt(&["import-har", "sample.har", "--correlations"]);
    assert!(!bad.status.success(), "project rules should be loaded");
    let out = f.bt(&[
        "import-har",
        "sample.har",
        "--out",
        "ok",
        "--no-user-rules",
        "--no-sec-fetch",
    ]);
    assert!(out.status.success(), "{}", stderr_of(&out));
    assert!(
        !std::fs::read_to_string(f.dir.join("ok/flows/sample.ts"))
            .unwrap()
            .to_lowercase()
            .contains("sec-fetch-")
    );
    let out = f.bt(&[
        "record",
        "--delay",
        "none",
        "--think-min-var",
        "minimum",
        "--no-user-rules",
    ]);
    assert!(!out.status.success());
    assert!(
        stderr_of(&out).contains("think time variables only apply"),
        "{}",
        stderr_of(&out)
    );
}

#[test]
fn script_samples_record_duration_and_status_without_a_server() {
    let f = Fixture::new();
    f.write(
        "flow.ts",
        r#"import { flow } from "breaktest";
export default flow({ name: "Offline" }, async vu => {
    await vu.transaction("Checkout", async () => {
        vu.sample("Read cart", 60000);
        vu.sample("Declined", 0, false, { status: 409 });
    });
});"#,
    );
    let output = f.bt(&["validate", "flow.ts", "--events"]);
    let s = summary(&output);
    assert_eq!(s["requests"], 0);
    assert_eq!(s["errors"], 1);
    let rows: Vec<serde_json::Value> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let cart = rows
        .iter()
        .find(|r| r["name"] == "Read cart" && r["type"] == "sample")
        .unwrap();
    assert_eq!(cart["kind"], "custom");
    assert_eq!(cart["sent"], 0);
    assert_eq!(cart["received"], 0);
    assert_eq!(cart["ms"], 60000.0);
    assert_eq!(cart["transaction"], "Checkout");
}

#[test]
fn imported_k6_iterations_reset_cookies_and_keep_optional_extractions_current() {
    let server = HttpServer::start(|request| match request.target.as_str() {
        "/rows/0" => Response::json(r#"{"items":[{"id":"first"}]}"#)
            .header("X-Token", "abc")
            .header("Set-Cookie", "sid=one; Path=/"),
        "/rows/1" => Response::json(r#"{"items":[]}"#),
        _ => Response::ok("ok"),
    });
    let f = Fixture {
        dir: TestDir::new("k6-optional"),
        base: server.base_url(),
    };
    f.write("input.js", &r#"import http from 'k6/http';
export const options = {vus:1, iterations:2};
export default function() {
    const r = http.get(BASE + '/rows/' + __ITER);
    const token = r.headers['X-Token'];
    const id = String(r.json('items.0.id'));
    http.del(BASE + '/' + token + '/' + id, 'direct');
    const batch = [{method:'OPTIONS',url:BASE+'/batch',body:'batch',params:{headers:{'X-Batch':'yes'}}}];
    http.batch(batch);
}"#.replace("BASE", &format!("{:?}",f.base)));
    let imported = f.bt(&["import-k6", "input.js", "--out", "plan.ts"]);
    assert!(imported.status.success(), "{}", stderr_of(&imported));
    let result = f.bt(&[
        "--format",
        "json",
        "run",
        "plan.ts",
        "--test",
        "default",
        "--workers",
        "1",
        "--quiet",
    ]);
    assert!(
        result.status.success(),
        "{} {}",
        String::from_utf8_lossy(&result.stdout),
        stderr_of(&result)
    );
    assert_eq!(summary(&result)["errors"], 0);
    let requests = server.requests();
    assert_eq!(
        requests
            .iter()
            .map(|r| r.target.as_str())
            .collect::<Vec<_>>(),
        [
            "/rows/0",
            "/abc/first",
            "/batch",
            "/rows/1",
            "/undefined/undefined",
            "/batch"
        ]
    );
    assert_eq!(requests[1].method, "DELETE");
    assert_eq!(requests[1].body, b"direct");
    assert_eq!(requests[1].header("cookie"), Some("sid=one"));
    assert_eq!(requests[2].body, b"batch");
    assert_eq!(requests[2].header("X-Batch"), Some("yes"));
    assert_eq!(requests[3].header("cookie"), None);
}

/// A flow that calls `vu.page()` is a browser flow: without a browser server it fails before
/// anything runs or is stored, and `bt check` needs none.
#[test]
fn browser_flows_need_a_browser_before_anything_runs() {
    let f = Fixture::new();
    f.write("flows/shop.ts", "import {flow} from 'breaktest'; export default flow({name:'Shop'}, async vu => { const page = await vu.page(); await page.goto('/'); });");
    f.write("breaktest.config.ts", "import {defineProject} from 'breaktest'; import shop from './flows/shop'; export default defineProject({tests:{smoke:{duration:'3s',flows:[{flow:shop,loops:1}]}}});");
    assert!(f.bt(&["check", "."]).status.success());
    for args in [
        &["run", ".", "--test", "smoke"][..],
        &["validate", ".", "--test", "smoke"],
        &["validate", "."],
    ] {
        // A blank BT_BROWSER_ENDPOINT names no server: the installed browser is looked for.
        for endpoint in [None, Some(""), Some(" , ")] {
            let mut command = Command::new(env!("CARGO_BIN_EXE_bt"));
            command
                .args(args)
                .current_dir(&f.dir)
                // No browser installed there.
                .env("BT_BROWSER_DIR", f.dir.join("no-browser"));
            match endpoint {
                Some(value) => command.env("BT_BROWSER_ENDPOINT", value),
                None => command.env_remove("BT_BROWSER_ENDPOINT"),
            };
            let output = command.output().unwrap();
            assert!(!output.status.success(), "{args:?} {endpoint:?}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.contains("drives a browser, and the browser is not installed")
                    && stderr.contains("run `bt browser install`")
                    && stderr.contains("Or pass --browser-endpoint"),
                "{args:?} {endpoint:?}: {stderr}"
            );
        }
    }
    // A browser flow file the configuration does not import, validated as Studio does: by
    // the file, with the flow named by its source. The browser is looked for all the same.
    f.write("flows/copied.ts", "import {flow} from 'breaktest'; export default flow({name:'Copied'}, async vu => { const page = await vu.page(); await page.goto('/'); });");
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .args([
            "validate",
            "flows/copied.ts",
            "--flow",
            "flows/copied.ts#default",
        ])
        .current_dir(&f.dir)
        .env_remove("BT_BROWSER_ENDPOINT")
        .env("BT_BROWSER_DIR", f.dir.join("no-browser"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success()
            && stderr.contains("drives a browser, and the browser is not installed"),
        "{stderr}"
    );
    assert!(!f.dir.join("results").exists(), "a run was stored");
    let refused = f.bt(&["validate", ".", "--browser-endpoint", "ws://127.0.0.1:9/"]);
    assert!(String::from_utf8_lossy(&refused.stderr).contains("browser server ws://127.0.0.1:9/"));
}

#[test]
fn check_accepts_browser_settings_and_reports_their_mistakes() {
    let f = Fixture::new();
    let project = |profile_browser: &str, override_browser: &str| {
        format!(
            "import {{flow,defineProject}} from 'breaktest';\nexport const main = flow({{name:'Browse',browser:true,overrides:{{browser:{override_browser}}}}}, async vu => {{ await vu.sleep('1ms'); }});\nexport default defineProject({{profiles:{{x:{{http:{{baseUrl:'http://localhost'}},browser:{profile_browser}}}}},tests:{{smoke:{{duration:'5s',profile:'x',flows:[{{flow:main,loops:1}}]}}}}}});\n"
        )
    };
    let report = |f: &Fixture| -> (bool, serde_json::Value) {
        let checked = f.bt(&["--format", "json", "check", "."]);
        (
            checked.status.success(),
            serde_json::from_slice(&checked.stdout).unwrap(),
        )
    };
    f.write(
        "breaktest.config.ts",
        &project(
            "{viewport:{width:1024,height:768},timeout:'10s',navigationTimeout:'45s',context:{locale:'nl-NL',colorScheme:'dark',geolocation:{latitude:52,longitude:4},extraHTTPHeaders:{'x-a':'1'},httpCredentials:{username:'u',password:'p'},serviceWorkers:'block'}}",
            "{timeout:'2s',context:{locale:'de-DE',baseURL:'http://localhost/app/'}}",
        ),
    );
    let (ok, checked) = report(&f);
    assert!(ok && checked["errors"] == 0, "{checked}");

    // A mistyped key is reported where it is, as in every other setting; the configuration
    // resolves to the first one.
    for (profile, overrides, key, path) in [
        (
            "{viewprt:{width:1,height:1}}",
            "{}",
            "viewprt",
            "profiles.x.browser.viewprt",
        ),
        (
            "{}",
            "{context:{localee:'nl'}}",
            "localee",
            "flows.main.overrides.browser.context.localee",
        ),
    ] {
        f.write("breaktest.config.ts", &project(profile, overrides));
        let (ok, checked) = report(&f);
        assert!(!ok, "{checked}");
        let found = &checked["diagnostics"][0];
        assert_eq!(found["code"], "ts-config", "{checked}");
        assert!(
            found["message"]
                .as_str()
                .unwrap()
                .contains(&format!("unknown field `{key}`")),
            "{checked}"
        );
        assert!(
            found["path"]
                .as_str()
                .unwrap()
                .ends_with(&format!(".{key}")),
            "{checked} {path}"
        );
    }

    // A value out of range is a model diagnostic.
    f.write(
        "breaktest.config.ts",
        &project("{viewport:{width:0,height:720}}", "{timeout:'0s'}"),
    );
    let (ok, checked) = report(&f);
    assert!(!ok, "{checked}");
    let text = checked.to_string();
    assert!(text.contains("viewport width must be at least 1"), "{text}");
    assert!(text.contains("timeout must be longer than zero"), "{text}");
}

/// An error a flow throws names the line of the project's source it was thrown at, also in a
/// module the flow imports and below an `import` block whose lines the bundle rewrites.
#[test]
fn a_script_error_names_its_source_line() {
    let f = Fixture::new();
    f.write(
        "shared/helpers.ts",
        "import { flow } from 'breaktest';\n\nexport function check(value: number): number {\n  if (value > 1) {\n    throw new Error(`too big: ${value}`);\n  }\n  return value;\n}\n",
    );
    f.write(
        "flows/main.ts",
        "import { flow } from 'breaktest';\nimport { check } from '../shared/helpers';\n\ntype Row = { id: number };\n\nexport default flow({ name: 'Main' }, async (vu) => {\n  await vu.transaction('Step', async () => {\n    check(1);\n    const rows: Row[] | undefined = undefined;\n    if (vu.vars.mode === 'helper') check(2);\n    rows!.map((row) => row.id);\n  });\n});\n",
    );
    f.write(
        "breaktest.config.ts",
        "import { defineProject } from 'breaktest';\nimport main from './flows/main';\nexport default defineProject({ name: 'Lines', profiles: { p: { default: true, http: { baseUrl: 'http://127.0.0.1:9' }, variables: { mode: env('MODE', 'flow') } } }, tests: { t: { duration: '1m', flows: [{ flow: main, loops: 1 }] } } });\n".replace("import { defineProject }", "import { defineProject, env }").as_str(),
    );
    for (mode, place, message) in [
        ("flow", "flows/main.ts:11", "TypeError"),
        ("helper", "shared/helpers.ts:5", "too big: 2"),
    ] {
        let out = f.bt(&[
            "validate",
            ".",
            "--events",
            "--param",
            &format!("MODE={mode}"),
        ]);
        let text = String::from_utf8_lossy(&out.stdout);
        let diagnostic: serde_json::Value = text
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .find(|e| e["type"] == "diagnostic")
            .unwrap_or_else(|| panic!("{mode}: {text}"));
        let message_text = diagnostic["message"].as_str().unwrap();
        assert!(message_text.contains(message), "{mode}: {message_text}");
        assert!(
            message_text.ends_with(&format!("\n    at {place}")),
            "{mode}: {message_text}"
        );
    }
}

/// `bt import-k6` turns each k6 browser fixture into a project folder that `bt check` accepts,
/// and that the real compiler accepts with the Playwright types (`bt check --typecheck`) when
/// the repository has TypeScript installed (Studio's `node_modules`).
#[test]
fn converted_k6_browser_scripts_check_and_type_check() {
    let f = Fixture::new();
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../bt-import/tests/fixtures/k6-browser");
    let tsc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/studio/node_modules/typescript");
    for name in ["journey", "scenarios", "login", "unsupported"] {
        let script = fixtures.join(format!("{name}.js"));
        let output = f.bt(&[
            "--format",
            "json",
            "import-k6",
            script.to_str().unwrap(),
            "--out",
            name,
        ]);
        assert!(
            output.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(
            result["path"]
                .as_str()
                .unwrap()
                .ends_with("breaktest.config.ts"),
            "{result}"
        );
        assert!(result["report"].as_array().is_some_and(|r| !r.is_empty()));
        let checked = f.bt(&["check", &format!("{name}/breaktest.config.ts")]);
        assert!(
            checked.status.success(),
            "{name}: {}{}",
            String::from_utf8_lossy(&checked.stdout),
            String::from_utf8_lossy(&checked.stderr)
        );
        if !tsc.is_dir() {
            continue;
        }
        let types = f.bt(&["init-types", name]);
        assert!(types.status.success());
        f.local_tsc(name, &tsc);
        let typed = f.bt(&[
            "check",
            "--typecheck",
            &format!("{name}/breaktest.config.ts"),
        ]);
        assert!(
            typed.status.success(),
            "{name}: {}{}",
            String::from_utf8_lossy(&typed.stdout),
            String::from_utf8_lossy(&typed.stderr)
        );
    }
}

#[test]
fn openapi_request_functions_run_from_a_flow() {
    let f = Fixture::new();
    let document = serde_json::json!({
        "openapi": "3.0.3",
        "info": {"title": "Shop"},
        "servers": [{"url": f.base}],
        "paths": {
            "/list": {"get": {
                "operationId": "listProducts",
                "tags": ["products"],
                "parameters": [{"name": "limit", "in": "query", "schema": {"type": "integer", "default": 3}}],
                "responses": {"200": {"content": {"application/json": {}}}}
            }},
            "/orders/{customer}": {"post": {
                "operationId": "placeOrder",
                "tags": ["orders"],
                "parameters": [{"name": "customer", "in": "path", "required": true, "schema": {"type": "string"}}],
                "requestBody": {"content": {"application/json": {"schema": {"type": "object", "properties": {"product": {"type": "string", "example": "p1"}}}}}},
                "responses": {"200": {"content": {"application/json": {}}}}
            }}
        }
    });
    f.write("shop.json", &document.to_string());
    let imported = f.bt(&[
        "--format",
        "json",
        "import-openapi",
        "shop.json",
        "--out",
        "shop",
    ]);
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&imported.stdout).unwrap();
    assert_eq!(report["functions"], 2);
    assert_eq!(
        report["modules"],
        serde_json::json!(["api/shop/products.ts", "api/shop/orders.ts"])
    );
    // The new project sends to the document's server; a flow calls the functions.
    f.write("shop/flows/main.ts", "import { flow } from \"breaktest\";\nimport { listProducts } from \"../api/shop/products\";\nimport { placeOrder } from \"../api/shop/orders\";\n\nexport default flow({ name: \"Main\" }, async (vu) => {\n    await listProducts(vu);\n    await placeOrder(vu);\n});\n");
    let result = f.bt(&["--format", "json", "validate", "shop"]);
    assert!(
        result.status.success(),
        "{} {}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    let summary = summary(&result);
    assert_eq!(summary["requests"], 2);
    assert_eq!(summary["errors"], 0);
    let out = String::from_utf8_lossy(&result.stdout);
    assert!(
        out.contains("GET /list") && out.contains("POST /orders/{customer}"),
        "{out}"
    );

    // Into the project again: a second set beside the first, and the project still checks.
    let again = f.bt(&["import-openapi", "shop.json", "--into", "shop"]);
    assert!(
        again.status.success(),
        "{}",
        String::from_utf8_lossy(&again.stderr)
    );
    assert!(f.dir.join("shop/api/shop-2/orders.ts").exists());
    assert!(f.bt(&["check", "shop"]).status.success());
    // A folder that exists is not written into.
    let refused = f.bt(&["import-openapi", "shop.json", "--out", "shop"]);
    assert_eq!(refused.status.code(), Some(2));
}

/// A flow's script error says which flow and transaction it came out of (`flowName`,
/// `transactionId`, `transaction`): the id of that transaction's own sample, also when an
/// earlier transaction has the same name, in a `vu.parallel` branch, from the inner one of
/// nested transactions, and per flow when a validation runs two. An error raised after the
/// last transaction names none.
#[test]
fn a_script_error_names_the_flow_and_transaction_it_came_from() {
    let f = Fixture::new();
    let base = &f.base;
    f.write(
        "flows/a.ts",
        &format!("import {{ flow }} from 'breaktest';\nexport default flow({{ name: 'A' }}, async (vu) => {{\n  const mode = vu.vars.mode;\n  await vu.transaction('Step', async () => {{ await vu.get('{base}/one'); }});\n  if (mode === 'same') await vu.transaction('Step', async () => {{ throw new Error('second step'); }});\n  if (mode === 'parallel') await vu.transaction('Par', async () => {{ await vu.parallel([() => vu.get('{base}/p'), async () => {{ throw new Error('in a branch'); }}]); }});\n  if (mode === 'nested') await vu.transaction('Outer', async () => {{ await vu.transaction('Inner', async () => {{ throw new Error('inner'); }}); }});\n  if (mode === 'after') throw new Error('after the last');\n}});\n"),
    );
    f.write(
        "flows/b.ts",
        "import { flow } from 'breaktest';\nexport default flow({ name: 'B' }, async (vu) => {\n  await vu.transaction('Step', async () => { if (vu.vars.mode === 'two') throw new Error('b fails'); });\n});\n",
    );
    f.write(
        "breaktest.config.ts",
        "import { defineProject, env } from 'breaktest';\nimport a from './flows/a';\nimport b from './flows/b';\nexport default defineProject({ name: 'Where', profiles: { p: { default: true, variables: { mode: env('MODE', 'same') } } }, tests: { t: { duration: '1m', flows: [{ flow: a, loops: 1 }, { flow: b, loops: 1 }] } } });\n",
    );
    // mode → (flow, transaction name, which of the same-named failed ones, message part)
    for (mode, flow, transaction, message) in [
        ("same", "A", Some("Step"), "second step"),
        ("parallel", "A", Some("Par"), "in a branch"),
        ("nested", "A", Some("Inner"), "inner"),
        ("after", "A", None, "after the last"),
        ("two", "B", Some("Step"), "b fails"),
    ] {
        let out = f.bt(&[
            "validate",
            ".",
            "--events",
            "--param",
            &format!("MODE={mode}"),
        ]);
        let text = String::from_utf8_lossy(&out.stdout);
        let events: Vec<serde_json::Value> = text
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .collect();
        let diagnostics: Vec<&serde_json::Value> = events
            .iter()
            .filter(|e| e["type"] == "diagnostic")
            .collect();
        assert_eq!(diagnostics.len(), 1, "{mode}: {text}");
        let d = diagnostics[0];
        assert!(
            d["message"].as_str().unwrap().contains(message),
            "{mode}: {d}"
        );
        assert_eq!(d["flowName"], flow, "{mode}: {d}");
        let failed: Vec<&serde_json::Value> = events
            .iter()
            .filter(|e| e["type"] == "sample" && e["kind"] == "transaction" && e["ok"] == false)
            .collect();
        match transaction {
            Some(name) => {
                assert_eq!(d["transaction"], name, "{mode}: {d}");
                let tx = events
                    .iter()
                    .find(|e| {
                        e["type"] == "sample"
                            && e["transactionId"] == d["transactionId"]
                            && e["kind"] == "transaction"
                    })
                    .unwrap_or_else(|| panic!("{mode}: no sample of {d}: {text}"));
                assert_eq!(tx["name"], name, "{mode}: {tx}");
                assert_eq!(tx["ok"], false, "{mode}: {tx}");
                assert_eq!(tx["flowName"], flow, "{mode}: {tx}");
            }
            None => {
                assert!(d.get("transactionId").is_none(), "{mode}: {d}");
                assert!(failed.is_empty(), "{mode}: {failed:?}");
            }
        }
        if mode == "same" {
            // The first `Step` passed; the error is of the second.
            let steps: Vec<&serde_json::Value> = events
                .iter()
                .filter(|e| {
                    e["kind"] == "transaction" && e["name"] == "Step" && e["flowName"] == "A"
                })
                .collect();
            assert_eq!(steps.len(), 2, "{text}");
            assert_eq!(steps[0]["ok"], true);
            assert_eq!(steps[1]["transactionId"], d["transactionId"]);
        }
    }
}

/// A flow that fails at once on every iteration of a load run fails thousands of times a
/// second. Every failure counts, but the same error is printed only a few times and then
/// summed up, so the output stays readable and Studio keeps up.
#[test]
fn a_load_run_prints_an_error_that_repeats_a_few_times_and_counts_every_one() {
    let f = Fixture::new();
    f.write(
        "flows/broken.ts",
        "import {flow} from 'breaktest';export default flow({name:'Broken', newUserEachIteration:false},async vu=>{throw new Error('Set minStreamTime first');});",
    );
    f.write(
        "breaktest.config.ts",
        "import {defineProject} from 'breaktest';import broken from './flows/broken';export default defineProject({name:'flood',tests:{flood:{duration:'2s',flows:[{flow:broken,stages:[{users:4,ramp:'0s'}]}]}}});",
    );
    let run = f.bt(&["--format", "json", "run", ".", "--test", "flood"]);
    let s = summary(&run);
    let errors = s["scriptErrors"].as_u64().unwrap();
    assert!(errors > 1_000, "{s}");
    let shown: Vec<serde_json::Value> = String::from_utf8_lossy(&run.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|e| e["type"] == "diagnostic")
        .collect();
    let repeated: u64 = shown.iter().filter_map(|e| e["repeated"].as_u64()).sum();
    let plain = shown.iter().filter(|e| e.get("repeated").is_none()).count() as u64;
    // A few per worker, and the rest in their counts.
    assert!(plain <= 5 * 64, "{plain} printed of {errors}");
    assert!(shown.len() < 1_000, "{} printed of {errors}", shown.len());
    assert_eq!(
        plain + repeated,
        errors,
        "printed {plain}, summed {repeated}, counted {errors}"
    );
    assert!(
        shown.iter().any(|e| e["repeated"].as_u64().is_some()
            && e["message"]
                .as_str()
                .unwrap()
                .contains("Set minStreamTime first")
            && e["message"].as_str().unwrap().contains("more times")),
        "{shown:?}"
    );
}

/// Errors whose text is different every time (a request id, a counter) each make a new entry:
/// a load run keeps a bounded number apart and only counts the rest, so a long failing run
/// keeps its memory and its output small. Every one still counts.
#[test]
fn a_load_run_counts_unique_errors_past_a_bound_without_printing_each() {
    let f = Fixture::new();
    f.write(
        "flows/unique.ts",
        "import {flow} from 'breaktest';let n=0;export default flow({name:'Unique', newUserEachIteration:false},async vu=>{throw new Error('request '+(n++)+' failed');});",
    );
    f.write(
        "breaktest.config.ts",
        "import {defineProject} from 'breaktest';import unique from './flows/unique';export default defineProject({name:'unique',tests:{flood:{duration:'2s',flows:[{flow:unique,stages:[{users:4,ramp:'0s'}]}]}}});",
    );
    let run = f.bt(&["--format", "json", "run", ".", "--test", "flood"]);
    let s = summary(&run);
    let errors = s["scriptErrors"].as_u64().unwrap();
    assert!(errors > 5_000, "{s}");
    let shown: Vec<serde_json::Value> = String::from_utf8_lossy(&run.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|e| e["type"] == "diagnostic")
        .collect();
    let plain = shown
        .iter()
        .filter(|e| e.get("repeated").is_none() && e.get("others").is_none())
        .count() as u64;
    let repeated: u64 = shown.iter().filter_map(|e| e["repeated"].as_u64()).sum();
    let others: u64 = shown.iter().filter_map(|e| e["others"].as_u64()).sum();
    // At most 200 different ones per worker thread are told apart.
    assert!(plain <= 200 * 64, "{plain} printed of {errors}");
    assert!(shown.len() < 5_000, "{} printed of {errors}", shown.len());
    assert!(others > 0, "no count of the others: {shown:?}");
    assert_eq!(
        plain + repeated + others,
        errors,
        "printed {plain}, repeated {repeated}, others {others}, counted {errors}"
    );
}

#[test]
fn default_k6_project_separates_config_and_executes_with_computed_options() {
    let f = Fixture::new();
    f.write(
        "shop.js",
        &format!(
            r#"import http from 'k6/http';
import {{ sleep }} from 'k6';
export const options = {{ vus: Number(__ENV.USERS || 1), duration: '1s' }};
export default function () {{
    sleep(Number(__ENV.PAUSE || 0.001));
    http.batch(['{0}/products', ['GET', '{0}/cart']]);
}}"#,
            f.base
        ),
    );
    let imported = f.bt(&["import-k6", "shop.js"]);
    assert!(imported.status.success(), "{}", stderr_of(&imported));
    let entry = "shop-plan/breaktest.config.ts";
    let config = std::fs::read_to_string(f.dir.join(entry)).unwrap();
    let flow = std::fs::read_to_string(f.dir.join("shop-plan/flows/shop.ts")).unwrap();
    assert!(
        config.contains("./flows/shop") && !config.contains("vu.parallel"),
        "{config}"
    );
    assert!(
        flow.contains("vu.parallel") && !flow.contains("defineProject"),
        "{flow}"
    );
    let result = f.bt(&["--format", "json", "validate", entry]);
    assert!(
        result.status.success(),
        "{}\n{}\n{}",
        stderr_of(&result),
        config,
        flow
    );
    assert_eq!(summary(&result)["requests"], 2);
}

#[test]
fn sse_messages_survive_reopening_without_entering_pooled_request_timings() {
    let f = Fixture::new();
    let server = HttpServer::start(|_| {
        Response::ok("event: KeepAlive\ndata: ping\n\nevent: KeepAlive\ndata: pong\n\n")
            .header("Content-Type", "text/event-stream")
            .close()
    });
    f.write("breaktest.config.ts", &format!(r#"
        import {{defineProject, flow}} from 'breaktest';
        export const main = flow({{}}, async vu => {{
            for (const name of ["Shipments", "Reconnect"]) {{
                if (name === "Reconnect") await vu.sleep("2s");
                const socketId = name;
                await vu.sseConnect({{socketId, url: "{}/feed", name, incomingSampleName:"Shipments"}});
                await vu.sseReceive({{socketId, name:"Read", timeout:"2s"}});
                await vu.sseReceive({{socketId, name:"Read", timeout:"2s"}});
                await vu.sseClose({{socketId}});
            }}
        }});
        export default defineProject({{tests:{{smoke:{{duration:"5s",flows:[{{flow:main,loops:1}}]}}}}}});
    "#, server.base_url()));
    let output = f.bt(&["run", ".", "--test", "smoke", "--events", "--workers", "1"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let events: Vec<serde_json::Value> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|s| serde_json::from_str(s).ok())
        .collect();
    let id = events.iter().find(|e| e["type"] == "savedRun").unwrap()["id"]
        .as_str()
        .unwrap();
    let root = f.dir.join("results");
    let dashboard: serde_json::Value =
        serde_json::from_str(bt_results::dashboard(&root, id).unwrap().json()).unwrap();
    let live = summary(&output);
    for result in [&live, &dashboard["summary"]] {
        assert_eq!(result["requests"], 8, "{result}");
        let rows = result["rows"].as_array().unwrap();
        let pushes = rows.iter().find(|r| r["kind"] == "message").unwrap();
        assert_eq!(pushes["name"], "Shipments");
        assert_eq!(pushes["count"], 4);
        assert!(pushes["p95Ms"].is_null());
        assert!(
            rows.iter()
                .any(|r| r["kind"] == "request" && r["name"] == "Shipments" && r["count"] == 1)
        );
    }
    let totals = bt_results::record(&root, id).unwrap().totals().unwrap();
    assert_eq!(totals.requests.count, 8);
    // The chat's chart of "Shipments" is of the connect, not of the messages named like it.
    let mut agent = bt_agent::Server::new(&f.dir, env!("CARGO_BIN_EXE_bt").into(), false).unwrap();
    agent
        .call("plan_open", &serde_json::json!({"path": "."}))
        .unwrap();
    let chart = agent
        .call(
            "result_chart",
            &serde_json::json!({"id": id, "series": "Shipments"}),
        )
        .unwrap();
    let column = chart["columns"]
        .as_array()
        .unwrap()
        .iter()
        .position(|c| c == "seriesCount")
        .unwrap();
    let count: f64 = chart["intervals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r[column].as_f64().unwrap())
        .sum();
    assert_eq!(count, 1., "{chart}");
    // Only the reconnect and its messages land in this window. "Shipments" still
    // names the original connect, even though its only rows here are messages.
    let later = agent
        .call(
            "result_chart",
            &serde_json::json!({"id":id, "series":"Shipments", "from":1.8}),
        )
        .unwrap();
    let intervals = later["intervals"].as_array().unwrap();
    assert!(!intervals.is_empty());
    assert!(
        intervals.iter().all(|r| r[column].as_f64() == Some(0.)),
        "{later}"
    );
}

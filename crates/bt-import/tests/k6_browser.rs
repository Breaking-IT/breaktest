//! k6 browser scripts converted into bt browser flows: whole scripts against their expected
//! output and report (`tests/fixtures/k6-browser`; `BT_UPDATE_GOLDEN=1` rewrites them), each
//! output checked as a project, and one mapping per test.
use bt_import::k6;
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/k6-browser")
}

/// The project evaluated as `bt check` does: its configuration, offline.
fn check(source: &str) {
    let dir = bt_test_support::TestDir::new("k6-browser");
    let path = dir.join("breaktest.config.ts");
    std::fs::write(&path, source).unwrap();
    let project = bt_plan::typescript::prepare(&path).unwrap_or_else(|e| panic!("{e:?}\n{source}"));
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
        "{}\n{source}",
        String::from_utf8_lossy(&output.stderr)
    );
    let resolved = project
        .resolve(&String::from_utf8(output.stdout).unwrap())
        .unwrap();
    assert!(
        !resolved.has_errors(),
        "{:?}\n{source}",
        resolved.diagnostics
    );
}

fn report(converted: &k6::Converted) -> String {
    let mut out = String::new();
    for note in &converted.notes {
        out.push_str(note);
        out.push('\n');
    }
    out
}

fn golden(name: &str) -> k6::Converted {
    let dir = fixtures();
    let source = std::fs::read_to_string(dir.join(format!("{name}.js"))).unwrap();
    let converted = k6::convert(&source).unwrap_or_else(|e| panic!("{name}: {e:?}"));
    let expected_ts = dir.join(format!("{name}.expected.ts"));
    let expected_report = dir.join(format!("{name}.expected.txt"));
    if std::env::var("BT_UPDATE_GOLDEN").as_deref() == Ok("1") {
        std::fs::write(&expected_ts, &converted.source).unwrap();
        std::fs::write(&expected_report, report(&converted)).unwrap();
    }
    assert_eq!(
        converted.source,
        std::fs::read_to_string(&expected_ts).unwrap(),
        "{name}: the output differs from {}",
        expected_ts.display()
    );
    assert_eq!(
        report(&converted),
        std::fs::read_to_string(&expected_report).unwrap(),
        "{name}: the report differs from {}",
        expected_report.display()
    );
    check(&converted.source);
    converted
}

#[test]
fn a_journey_with_groups_and_sleeps() {
    let converted = golden("journey");
    assert!(
        converted
            .report
            .iter()
            .all(|f| f.level == k6::browser::Level::Info)
    );
}

#[test]
fn ramping_scenarios_blocked_hosts_and_thresholds() {
    golden("scenarios");
}

#[test]
fn an_http_login_whose_cookies_go_to_the_browser() {
    let converted = golden("login");
    assert!(converted.source.contains("await vu.cookiesToBrowser();"));
    assert!(!converted.source.contains("addCookies"));
}

#[test]
fn a_cookie_collection_filled_by_helpers_is_the_hand_over() {
    let converted = golden("login-helpers");
    let out = &converted.source;
    has(
        out,
        "const copied = await vu.cookiesToBrowser();\n  if (copied === 0) {",
    );
    assert!(
        !out.contains("collectCookies")
            && !out.contains("response.cookies")
            && !out.contains("new Map()")
            && !out.contains("separate cookies"),
        "{out}"
    );
    has(
        out,
        "async function postStep(vu: VU, url: any, headers: any, data?: any)",
    );
    has(
        out,
        "body: (data ? JSON.stringify(data) : null) ?? undefined, headers",
    );
    has(out, "async function signIn(vu: VU, headers: any)");
    has(out, "await signIn(vu, headers);");
    // The second addCookies, of a cookie the script writes itself, stays.
    has(out, "await context.addCookies([\n    { name: 'shop_locale'");
    assert!(
        converted
            .report
            .iter()
            .all(|f| f.level == k6::browser::Level::Info),
        "{:?}",
        converted.notes
    );
}

#[test]
fn unsupported_constructs_are_todos_and_warnings() {
    let converted = golden("unsupported");
    let todos = converted.source.matches("TODO(bt import)").count();
    assert!(todos >= 5, "{}", converted.source);
}

const HEAD: &str = "import { browser } from 'k6/browser';\nimport { group, sleep, check, fail } from 'k6';\nimport http from 'k6/http';\n";

/// The converted flow of a k6 default function body, and the report as text.
fn body(code: &str) -> (String, String) {
    let source = format!("{HEAD}export default async function () {{\n{code}\n}}\n");
    let converted = k6::convert(&source).unwrap_or_else(|e| panic!("{e:?}\n{source}"));
    check(&converted.source);
    (converted.source.clone(), report(&converted))
}

#[track_caller]
fn has(text: &str, expected: &str) {
    assert!(
        text.contains(expected),
        "{expected:?} missing from:\n{text}"
    );
}

#[test]
fn groups_nest_and_get_async_callbacks() {
    let (out, _) = body(
        "  const page = await browser.newPage();\n  group('Outer', () => {\n    group('Inner', async () => { await page.goto('/'); });\n  });",
    );
    has(&out, "await vu.transaction('Outer', async () => {");
    has(&out, "await vu.transaction('Inner', async () => {");
}

#[test]
fn sleeps_with_a_number_or_a_computed_duration() {
    let (out, _) =
        body("  sleep(0.5);\n  sleep(Math.random() * 2 + 1);\n  const pause = 3;\n  sleep(pause);");
    has(&out, "await vu.sleep(\"0.5s\");");
    has(&out, "await vu.sleep(`${Math.random() * 2 + 1}s`);");
    has(&out, "await vu.sleep(`${pause}s`);");
}

#[test]
fn checks_on_the_page_and_on_responses() {
    let (out, report) = body(
        "  const page = await browser.newPage();\n  const res = http.get('https://shop.example.test/api', { tags: { name: 'API' }, timeout: 5000, redirects: 0 });\n  check(res, { 'is 200': (r) => r.status === 200, 'has items': (r) => r.body.includes('items') });\n  if (!check(page, { 'title': async (p) => (await p.title()) === 'Shop' })) fail('no shop');\n  fail('stop');",
    );
    has(
        &out,
        "const res = await vu.get('https://shop.example.test/api', { name: 'API', timeout: \"5000ms\", followRedirects: false });",
    );
    has(
        &out,
        "await check(vu, res, { 'is 200': (r) => r.status === 200, 'has items': (r) => r.text().includes('items') });",
    );
    has(&out, "if (!await check(vu, page, {");
    has(&out, "throw new Error('stop');");
    has(&out, "async function check<T>(vu: VU, value: T");
    has(&report, "does not wait for an async condition");
}

#[test]
fn requests_their_bodies_and_responses() {
    let (out, _) = body(
        "  const login = http.post('https://shop.example.test/login', { user: 'ann', password: 'pw' });\n  const token = login.json('session.token');\n  const kind = login.headers['Content-Type'];\n  http.put('https://shop.example.test/cart', JSON.stringify({ id: 1 }), { headers: { Authorization: `Bearer ${token}` } });\n  http.del(`https://shop.example.test/cart/${login.json().id}`);\n  console.log(kind, login.url, login.timings.duration, http.get('https://shop.example.test/').status);",
    );
    has(
        &out,
        "const login = await vu.post('https://shop.example.test/login', { body: { form: { user: 'ann', password: 'pw' } } });",
    );
    has(&out, "const token = login.json<any>()?.session?.token;");
    has(&out, "const kind = login.header(\"Content-Type\");");
    has(
        &out,
        "await vu.put('https://shop.example.test/cart', { body: JSON.stringify({ id: 1 }), headers: { Authorization: `Bearer ${token}` } });",
    );
    has(
        &out,
        "await vu.delete(`https://shop.example.test/cart/${login.json<any>().id}`);",
    );
    has(
        &out,
        "login.request.url, login.duration, (await vu.get('https://shop.example.test/')).status",
    );
}

#[test]
fn computed_request_parameters_go_through_a_helper() {
    let (out, report) = body(
        "  const params = { headers: { Accept: 'application/json' } };\n  http.get('https://shop.example.test/', params);",
    );
    has(
        &out,
        "await vu.get('https://shop.example.test/', { ...k6Params(params) });",
    );
    has(&out, "function k6Params(params: any)");
    has(&report, "k6Params()");
}

#[test]
fn environment_and_user_numbers() {
    let (out, report) = body(
        "  const base = __ENV.BASE_URL || 'https://shop.example.test';\n  const user = __ENV.USER_NAME;\n  console.log(base, user, __VU, __ITER);",
    );
    has(
        &out,
        "const base = env(\"BASE_URL\", 'https://shop.example.test');",
    );
    has(&out, "const user = env(\"USER_NAME\", \"\");");
    has(&out, "console.log(base, user, vu.slot, vu.slotIteration);");
    has(
        &out,
        "import { flow, defineProject, env } from \"breaktest\";",
    );
    has(&report, "__VU is vu.slot");
}

#[test]
fn page_calls_that_differ_from_playwright() {
    let (out, report) = body(
        "  const context = await browser.newContext();\n  const page = await context.newPage();\n  await page.waitForFunction((n) => document.querySelectorAll('li').length > n, { polling: 'raf', timeout: 1000 }, 3);\n  const cookies = await context.cookies('https://a.example.test', 'https://b.example.test');\n  await page.screenshot({ path: 'shot.png' });\n  await page.locator('#x').screenshot({ fullPage: false, path: 'x.png' });\n  console.log(cookies.length);",
    );
    has(
        &out,
        "await page.waitForFunction((n) => document.querySelectorAll('li').length > n, 3, { polling: 'raf', timeout: 1000 });",
    );
    has(
        &out,
        "await context.cookies(['https://a.example.test', 'https://b.example.test']);",
    );
    has(&out, "await page.screenshot();");
    has(
        &out,
        "await page.locator('#x').screenshot({ fullPage: false });",
    );
    has(&report, "no longer written to 'shot.png'");
}

#[test]
fn a_context_with_options_bt_cannot_hold_stays_the_flows_own() {
    let (out, report) = body(
        "  const lang = Math.random() < 0.5 ? 'en-US' : 'nl-NL';\n  const context = await browser.newContext({ locale: lang, timezoneID: 'Europe/Amsterdam' });\n  const page = await context.newPage();\n  try {\n    await page.goto('https://shop.example.test/');\n  } finally {\n    await page.close();\n    await context.close();\n  }",
    );
    has(
        &out,
        "const context = await (await vu.browser()).newContext({ locale: lang, timezoneId: 'Europe/Amsterdam' });",
    );
    has(&out, "await context.close();");
    has(&out, "} finally {");
    has(&report, "a context of the flow's own");
}

#[test]
fn a_second_context_is_the_flows_own_and_the_first_is_bts() {
    let (out, _) = body(
        "  const context = await browser.newContext({ viewport: { width: 800, height: 600 } });\n  const page = await context.newPage();\n  const other = await browser.newContext();\n  const second = await other.newPage();\n  await page.goto('https://shop.example.test/');\n  await second.goto('https://shop.example.test/');\n  await other.close();\n  await page.close();",
    );
    has(&out, "viewport: { width: 800, height: 600 }");
    has(&out, "const context = await vu.browserContext();");
    has(&out, "const page = await vu.page();");
    has(
        &out,
        "const other = await (await vu.browser()).newContext();",
    );
    has(&out, "await other.close();");
    assert!(!out.contains("await page.close()"), "{out}");
}

#[test]
fn a_default_timeout_set_after_the_page_was_used_stays_a_call() {
    let (out, _) = body(
        "  const page = await browser.newPage();\n  page.setDefaultTimeout(10000);\n  await page.goto('https://shop.example.test/');\n  page.setDefaultTimeout(20000);",
    );
    has(&out, "timeout: \"10s\"");
    has(&out, "page.setDefaultTimeout(20000);");
    assert!(!out.contains("page.setDefaultTimeout(10000)"), "{out}");
}

#[test]
fn finally_without_the_closes_is_gone_and_catch_stays() {
    let (out, _) = body(
        "  const page = await browser.newPage();\n  try {\n    await page.goto('https://shop.example.test/');\n  } catch (e) {\n    console.log(e.message);\n  } finally {\n    await page.close();\n  }\n  try {\n    const title = await page.title();\n    console.log(title);\n  } finally {\n    page.close();\n  }",
    );
    has(
        &out,
        "  } catch (e: any) {\n    console.log(e.message);\n  }\n",
    );
    assert!(!out.contains("finally"), "{out}");
    // A block with its own declarations stays a block.
    has(&out, "  {\n    const title = await page.title();");
}

#[test]
fn helpers_that_send_requests_or_sleep_take_the_user() {
    let source = format!(
        "{HEAD}function think(seconds) {{ sleep(seconds); }}\nconst ping = (url) => http.get(url);\nexport default async function () {{\n  think(2);\n  const r = ping('https://shop.example.test/');\n  console.log(r.status);\n}}\n"
    );
    let out = k6::convert(&source).unwrap().source;
    check(&out);
    has(
        &out,
        "async function think(vu: VU, seconds: any) { await vu.sleep(`${seconds}s`); }",
    );
    has(
        &out,
        "const ping = async (vu: VU, url: any) => await vu.get(url);",
    );
    has(&out, "await think(vu, 2);");
    has(
        &out,
        "const r = await ping(vu, 'https://shop.example.test/');",
    );
}

#[test]
fn an_unrecognised_cookie_hand_over_is_a_todo() {
    let (out, report) = body(
        "  const context = await browser.newContext();\n  const res = http.post('https://shop.example.test/login', 'u=1');\n  const sid = res.cookies.sid[0];\n  console.log('session', sid.value);\n  await context.addCookies([{ name: 'sid', value: sid.value, domain: '.example.test', path: '/' }]);",
    );
    has(&out, "// TODO(bt import): bt responses have no `cookies`");
    has(&out, "await context.addCookies([");
    has(&report, "does not recognise as a hand-over");
}

#[test]
fn literal_cookies_pass_through() {
    let (out, report) = body(
        "  const context = await browser.newContext();\n  await context.addCookies([{ name: 'consent', value: 'yes', domain: 'shop.example.test', path: '/' }]);",
    );
    has(
        &out,
        "await context.addCookies([{ name: 'consent', value: 'yes'",
    );
    assert!(!report.contains("warning"), "{report}");
}

#[test]
fn several_scenarios_run_together_as_one_test() {
    let source = "import { browser } from 'k6/browser';\nexport const options = { scenarios: {\n  browse: { executor: 'constant-vus', vus: 2, duration: '5m', options: { browser: { type: 'chromium' } } },\n  buy: { executor: 'constant-arrival-rate', exec: 'buy', rate: 6, timeUnit: '1m', duration: '5m', preAllocatedVUs: 2, maxVUs: 4, startTime: '30s', options: { browser: { type: 'chromium' } } },\n} };\nexport default async function () { const page = await browser.newPage(); await page.goto('https://shop.example.test/'); }\nexport async function buy() { const page = await browser.newPage(); await page.goto('https://shop.example.test/cart'); }\n";
    let out = k6::convert(source).unwrap().source;
    check(&out);
    has(&out, "export const buy = flow({\n  name: \"buy\",");
    has(&out, "scenarios: {\n      duration: \"5m30s\",");
    has(
        &out,
        "{ flow: convertedFlow, name: \"browse\", stages: [{ users: 2 }] },",
    );
    has(
        &out,
        "{ flow: buy, name: \"buy\", model: \"open\", stages: [{ rate: 0, hold: \"30s\" }, { rate: \"6/min\" }], maxUsers: 4 },",
    );
}

#[test]
fn studio_gets_a_module_with_its_workloads() {
    let source = "import { browser } from 'k6/browser';\nexport const options = { scenarios: { ui: { executor: 'per-vu-iterations', vus: 2, iterations: 3, options: { browser: { type: 'chromium' } } } } };\nexport default async function () { const page = await browser.newPage(); await page.goto('https://shop.example.test/'); }\n";
    let out = k6::convert_module(source, "k6Shop").unwrap().source;
    has(&out, "export const k6Shop = flow({\n  name: \"ui\",");
    has(
        &out,
        "export const k6Workloads: Parameters<typeof defineProject>[0][\"tests\"] = {\n  ui: {\n    duration: \"10m\",\n    flows: [\n      { flow: k6Shop, loops: 3, stages: [{ users: 2 }] },\n    ],\n  },\n};",
    );
}

#[test]
fn protocol_scripts_keep_their_converter() {
    let converted = k6::convert("import http from 'k6/http'; export default function(){ http.get('https://shop.example.test/'); }").unwrap();
    assert!(converted.report.is_empty());
    assert!(converted.source.contains("@ts-nocheck"));
}

#[test]
fn responses_are_followed_into_helper_parameters() {
    let source = format!(
        "{HEAD}function show(r) {{ console.log(r.status, r.body, r.json('id')); }}\nexport default async function () {{\n  const res = http.get('https://shop.example.test/');\n  show(res);\n  show(http.get('https://shop.example.test/other'));\n}}\n"
    );
    let converted = k6::convert(&source).unwrap();
    let out = &converted.source;
    check(out);
    has(out, "import type { HttpResponse } from \"breaktest\";");
    has(
        out,
        "function show(r: HttpResponse) { console.log(r.status, r.text(), r.json<any>()?.id); }",
    );
    has(
        out,
        "show(await vu.get('https://shop.example.test/other'));",
    );
}

/// A k6-only response field never reaches the output unannounced: wherever the response is
/// read, directly, through helpers, or maybe (a parameter only some calls give a response).
#[test]
fn k6_only_response_fields_are_never_silent() {
    for field in [
        "cookies",
        "error_code",
        "error",
        "status_text",
        "remote_ip",
        "proto",
        "html()",
        "frobnicate",
    ] {
        let name = field.trim_end_matches("()");
        for (helper, calls) in [
            ("function read(r) { return r.FIELD; }", "read(res);"),
            (
                "function read(r) { return r.FIELD; }",
                "read(res); read({});",
            ),
            (
                "function pass(r) { return read(r); }\nfunction read(r) { return r.FIELD; }",
                "pass(res);",
            ),
            ("", "console.log(res.FIELD);"),
        ] {
            let source = format!(
                "{HEAD}{}\nexport default async function () {{\n  const res = http.get('https://shop.example.test/');\n  {}\n}}\n",
                helper.replace("FIELD", field),
                calls.replace("FIELD", field)
            );
            let converted = k6::convert(&source).unwrap_or_else(|e| panic!("{e:?}\n{source}"));
            let warned = converted
                .report
                .iter()
                .any(|f| f.level == k6::browser::Level::Warning && f.message.contains(name));
            assert!(
                warned,
                "{field} via {helper:?} {calls:?}: {:#?}\n{}",
                converted.notes, converted.source
            );
            assert!(
                converted.source.contains("TODO(bt import)"),
                "{}",
                converted.source
            );
        }
    }
}

#[test]
fn a_collection_used_outside_the_hand_over_is_left_with_todos() {
    let source = format!(
        "{HEAD}function collect(response, jar) {{ Object.values(response.cookies).flat().forEach((c) => jar.set(c.name, c)); }}\nexport default async function () {{\n  const context = await browser.newContext();\n  const jar = new Map();\n  collect(http.post('https://shop.example.test/login', 'u=1'), jar);\n  console.log(`got ${{jar.size}} cookies`, [...jar.keys()]);\n  await context.addCookies([...jar.values()]);\n}}\n"
    );
    let converted = k6::convert(&source).unwrap();
    let out = &converted.source;
    has(out, "// TODO(bt import): bt responses have no `cookies`");
    has(out, "await context.addCookies([...jar.values()]);");
    assert!(
        converted
            .report
            .iter()
            .any(|f| f.level == k6::browser::Level::Warning
                && f.message.contains("response.cookies is read")),
        "{:#?}",
        converted.notes
    );
}

#[test]
fn custom_metrics_timed_by_helpers_are_samples_of_the_user() {
    let converted = golden("timers");
    let out = &converted.source;
    has(out, "class Trend {");
    has(out, "export const pages = new Trend('pages', true);");
    has(
        out,
        "export function endTransaction(vu: VU<K6State>, name: any) {",
    );
    has(out, "pages.add(vu, elapsed, { page: name });");
    has(out, "await endTransaction(vu, '01_Home');");
    // The start times are the user's own, as each k6 VU has its own copy of the module.
    has(out, "type K6State = { startTimes: any };");
    has(out, "state: (): K6State => ({ startTimes: {} }),");
    has(out, "vu.state.startTimes[name] = Date.now();");
    assert!(!out.contains("const startTimes"), "{out}");
    assert!(!out.contains("from 'k6/metrics'"), "{out}");
}

#[test]
fn http_and_browser_flows_with_every_metric_kind_and_init_data() {
    let converted = golden("mixed");
    let out = &converted.source;
    for class in ["Trend", "Counter", "Rate", "Gauge"] {
        has(out, &format!("class {class} {{"));
    }
    has(out, "apiTime.add(vu, response.duration);");
    has(out, "errors.add(vu, response.status !== 200);");
    has(out, "orders.add(vu, 1, { channel: 'api' });");
    has(out, "steps.search.add(vu, Date.now() - started);");
    has(out, "steps['basket'].add(vu, items * 10);");
    has(
        out,
        "// REVIEW(bt import): approximated: bt has no k6 Counter;",
    );
    // Used at load, SharedArray gets a stand-in so that the configuration evaluates.
    has(
        out,
        "const SharedArray: any = k6Missing(\"SharedArray\", \"k6/data\");",
    );
    // Every scenario runs a function of its own: there is no default function to convert.
    has(out, "export const api = flow({");
    has(out, "export const ui = flow({");
    has(out, "const page = await vu.page();");
    has(out, "page.waitForNavigation(),");
}

#[test]
fn metric_classes_keep_their_local_name_and_reach_nested_helpers() {
    let source = "import { browser } from 'k6/browser';\nimport { Trend as Timing } from 'k6/metrics';\nconst timing = new Timing('step');\nfunction measure(name, started) { const record = () => timing.add(Date.now() - started, { step: name }); record(); }\nexport default async function () {\n  const page = await browser.newPage();\n  const started = Date.now();\n  await page.goto('https://shop.example.test/');\n  measure('home', started);\n}\n";
    let converted = k6::convert(source).unwrap();
    check(&converted.source);
    let out = &converted.source;
    has(out, "class Timing {");
    has(out, "function measure(vu: VU, name: any, started: any)");
    has(out, "timing.add(vu, Date.now() - started, { step: name })");
    has(out, "measure(vu, 'home', started);");
}

#[test]
fn a_metric_passed_on_as_a_value_is_a_todo() {
    let source = "import { browser } from 'k6/browser';\nimport { Trend } from 'k6/metrics';\nconst t = new Trend('t');\nfunction record(metric, value) { metric.add(value); }\nexport default async function () {\n  const page = await browser.newPage();\n  record(t, 1);\n}\n";
    let converted = k6::convert(source).unwrap();
    check(&converted.source);
    let notes = report(&converted);
    has(&notes, "a custom metric is used other than by add()");
    has(
        &converted.source,
        "// TODO(bt import): a custom metric's add() takes the user first in bt",
    );
}

#[test]
fn imports_bt_lacks_get_a_stand_in_only_when_used_at_load() {
    let source = "import { browser } from 'k6/browser';\nimport exec from 'k6/execution';\nimport { SharedArray } from 'k6/data';\nconst rows = new SharedArray('rows', () => []);\nexport default async function () {\n  const page = await browser.newPage();\n  console.log(exec.vu.idInTest, rows.length);\n}\n";
    let converted = k6::convert(source).unwrap();
    // The configuration evaluates although `new SharedArray(...)` runs as the module loads.
    check(&converted.source);
    let out = &converted.source;
    has(
        out,
        "const SharedArray: any = k6Missing(\"SharedArray\", \"k6/data\");",
    );
    // `exec` is only used in the flow: it stays a TODO import, as before.
    assert!(!out.contains("k6Missing(\"exec\""), "{out}");
    has(
        out,
        "// TODO(bt import): exec from k6/execution has no bt equivalent",
    );
}

#[test]
fn module_state_stays_shared_when_it_is_not_only_the_users() {
    // Exported, or not declared empty: the warning stays, with a TODO at the declaration.
    let source = "import { browser } from 'k6/browser';\nexport const seen = {};\nconst counts = { home: 0 };\nexport default async function () {\n  const page = await browser.newPage();\n  seen[__VU] = true;\n  counts.home = counts.home + 1;\n}\n";
    let converted = k6::convert(source).unwrap();
    check(&converted.source);
    let out = &converted.source;
    assert!(
        !out.contains("vu.state.") && !out.contains("K6State"),
        "{out}"
    );
    has(
        out,
        "// TODO(bt import): bt's users of one worker share `seen`",
    );
    has(
        out,
        "// TODO(bt import): bt's users of one worker share `counts`",
    );
}

#[test]
fn module_state_a_helper_uses_at_load_stays_shared() {
    let source = "import { browser } from 'k6/browser';\nconst marks = {};\nfunction mark(name) { marks[name] = Date.now(); }\nmark('loaded');\nexport default async function () {\n  const page = await browser.newPage();\n  mark('started');\n}\n";
    let converted = k6::convert(source).unwrap();
    check(&converted.source);
    assert!(
        !converted.source.contains("vu.state."),
        "{}",
        converted.source
    );
    has(
        &converted.source,
        "// TODO(bt import): bt's users of one worker share `marks`",
    );
}

#[test]
fn network_throttling_is_the_users() {
    let converted = golden("network");
    let out = &converted.source;
    has(out, "await vu.browserNetwork(\"3g\");");
    has(out, "await vu.browserNetwork(\"slow4g\");");
    has(
        out,
        "await vu.browserNetwork({ latency: \"750ms\", downloadKbps: 2000, uploadKbps: 1000 });",
    );
    // No throttling written as numbers is the same as none.
    assert_eq!(
        out.matches("vu.browserNetwork(\"none\")").count(),
        2,
        "{out}"
    );
    // A value the converter cannot read stays a TODO with its code.
    has(out, "// await page.throttleNetwork(custom);");
    has(out, "// await page.throttleNetwork({ latency: 50 * 2");
    assert_eq!(
        out.matches("TODO(bt import): k6's page.throttleNetwork()")
            .count(),
        2
    );
    // The profiles import is gone, not a warning.
    assert!(!out.contains("networkProfiles"), "{out}");
    assert!(
        !converted
            .notes
            .iter()
            .any(|n| n.contains("networkProfiles")),
        "{:?}",
        converted.notes
    );
}

#[test]
fn network_profiles_used_other_than_as_the_argument_stay_unsupported() {
    let source = "import { browser, networkProfiles } from 'k6/browser';\nexport default async function () {\n  const page = await browser.newPage();\n  const profile = networkProfiles['Slow 3G'];\n  await page.throttleNetwork(profile);\n  await page.throttleNetwork(networkProfiles['Unknown']);\n}\n";
    let converted = k6::convert(source).unwrap();
    let notes = report(&converted);
    has(
        &notes,
        "networkProfiles from k6/browser has no bt equivalent",
    );
    assert!(
        !converted.source.contains("vu.browserNetwork"),
        "{}",
        converted.source
    );
}

#[test]
fn shared_iterations_are_not_rounded_up_per_browser() {
    let source = "import { browser } from 'k6/browser'; export const options={scenarios:{ui:{executor:'shared-iterations',vus:10,iterations:101,options:{browser:{type:'chromium'}}}}}; export default async function(){const page=await browser.newPage(); await page.goto('https://shop.example.test/');}";
    let out = k6::convert(source).unwrap().source;
    has(&out, "maxIterations: 101, stages: [{ users: 10 }]");
    assert!(!out.contains("loops: 11"));
}

#[test]
fn browser_shared_iteration_bounds() {
    let convert = |options: &str| {
        k6::convert(&format!(
            "import {{ browser }} from 'k6/browser'; export const options={options}; export default async function(){{const page=await browser.newPage();}}"
        ))
    };
    for fields in [
        "vus:3, iterations:2",
        "executor:'shared-iterations', vus:3, iterations:2",
        "executor:'shared-iterations', vus:3",
    ] {
        let count = if fields.contains("iterations:2") {
            "2"
        } else {
            "1"
        };
        let options = if fields.contains("executor") {
            format!("{{scenarios:{{ui:{{{fields}}}}}}}")
        } else {
            format!("{{{fields}}}")
        };
        let error = convert(&options)
            .err()
            .expect("invalid shared iterations")
            .join(" ");
        assert!(
            error.contains("iterations") && error.contains(count) && error.contains('3'),
            "{error}"
        );
    }
    for n in [3, 4] {
        for options in [
            format!("{{vus:3, iterations:{n}}}"),
            format!("{{scenarios:{{ui:{{executor:'shared-iterations',vus:3,iterations:{n}}}}}}}"),
        ] {
            has(
                &convert(&options).unwrap().source,
                &format!("maxIterations: {n}"),
            );
        }
    }
    has(&convert("{vus:3}").unwrap().source, "maxIterations: 3");
    has(
        &convert("{scenarios:{ui:{executor:'per-vu-iterations',vus:3,iterations:2}}}")
            .unwrap()
            .source,
        "loops: 2",
    );
}

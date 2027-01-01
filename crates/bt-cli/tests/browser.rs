//! `bt browser` and browser flows run with the browser bt starts itself.
//!
//! The preflight tests run everywhere, against an empty install folder (`BT_BROWSER_DIR`).
//! The others drive a real browser against an in-process site: they run only with
//! `BT_TEST_BROWSER=1` and an install (`bt browser install`, or `BT_BROWSER_DIR` pointing at
//! one); otherwise they pass without doing anything, and say so.

use bt_test_support::{HttpServer, Request, Response, TestDir};
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

fn bt() -> Command {
    Command::new(env!("CARGO_BIN_EXE_bt"))
}

/// Whether the real-browser tests run here; says why not when they do not.
fn browser_installed(test: &str) -> bool {
    if std::env::var("BT_TEST_BROWSER").as_deref() != Ok("1") {
        eprintln!("{test}: skipped, set BT_TEST_BROWSER=1 to run it with a real browser");
        return false;
    }
    let status = bt()
        .args(["browser", "status", "--format", "json"])
        .output()
        .unwrap();
    if !status.status.success() {
        eprintln!(
            "{test}: skipped, no working browser install (run `bt browser install`): {}",
            String::from_utf8_lossy(&status.stdout)
        );
        return false;
    }
    true
}

/// The `user` cookie a request carries, or `none`.
fn user_cookie(request: &Request) -> String {
    request
        .header("cookie")
        .unwrap_or_default()
        .split(';')
        .find_map(|pair| pair.trim().strip_prefix("user=").map(str::to_owned))
        .unwrap_or_else(|| "none".into())
}

fn html(body: &str) -> Response {
    Response::ok(format!("<!doctype html><html><body>{body}</body></html>"))
        .header("Content-Type", "text/html; charset=utf-8")
}

/// The site the flows use: a home page, sign-in by cookie and local storage, a page that
/// says whose cookie it got, and an upload form.
fn site() -> HttpServer {
    HttpServer::start(|request| {
        let (path, query) = request
            .target
            .split_once('?')
            .unwrap_or((&request.target, ""));
        match (request.method.as_str(), path) {
            ("GET", "/") => html("<h1>Home</h1>"),
            ("GET", "/login") => {
                let user = query.strip_prefix("u=").unwrap_or("nobody").to_owned();
                html(&format!(
                    "<h1>Signed in</h1><script>localStorage.setItem('u', '{user}')</script>"
                ))
                .header("Set-Cookie", &format!("user={user}; Path=/"))
            }
            ("GET", "/whoami") => html(&format!("<p id=who>{}</p>", user_cookie(request))),
            // A sign-in over HTTP: its session cookie, and a page that shows every cookie it got.
            ("POST", "/api/login") => {
                let user = request.body_text().trim_start_matches("user=").to_owned();
                Response::ok("{\"ok\":true}")
                    .header("Content-Type", "application/json")
                    .header("Set-Cookie", &format!("sid=s-{user}; Path=/; HttpOnly"))
            }
            ("GET", "/whois") => html(&format!(
                "<p id=c>{}</p>",
                request.header("cookie").unwrap_or("none")
            )),
            // What a firewall in front of the site answers.
            ("GET", "/denied") => html(
                "<title>Access denied</title><h1>Access denied</h1><p>Request blocked by the firewall. Reference #4711</p>",
            )
            .status(403),
            // A to-do list for `expect`: two items, a draft, a checked box, and an item that
            // shows after 300 ms.
            ("GET", "/todos") => html(
                "<title>Todos</title><ul><li data-testid=todo-title>Buy milk</li>\
                 <li data-testid=todo-title>  Write\n tests </li></ul>\
                 <input id=new value=draft><input id=done type=checkbox checked>\
                 <p id=later hidden>Saved</p>\
                 <script>setTimeout(() => document.getElementById('later').hidden = false, 300)</script>",
            ),
            ("GET", "/upload") => html(
                "<form method=post enctype=multipart/form-data action=/upload>\
                 <label>Avatar <input type=file name=avatar></label><button>Send</button></form>",
            ),
            ("POST", "/upload") => {
                let body = request.body_text();
                let name = body
                    .split("filename=\"")
                    .nth(1)
                    .and_then(|rest| rest.split('"').next())
                    .unwrap_or("nothing");
                let content = body.contains("\r\n\r\nhello\r\n");
                html(&format!(
                    "<p id=got>{name} {}</p>",
                    if content { "hello" } else { "?" }
                ))
            }
            // A shop page: a stylesheet, a script that fetches, an image, a missing image and a
            // `data:` image (no request). What a cache may keep says so.
            ("GET", "/shop") => html(&format!(
                "<link rel=stylesheet href=/shop.css><script src=/shop.js></script>\
                 <h1>Shop</h1><img src=/pixel.png><img src=/nope.png><img src=\"data:image/png;base64,{}\">",
                {
                    use base64::Engine;
                    base64::engine::general_purpose::STANDARD.encode(PIXEL)
                }
            )),
            ("GET", "/shop.css") => Response::ok("h1 { color: teal }")
                .header("Content-Type", "text/css")
                .header("Cache-Control", "max-age=3600"),
            ("GET", "/shop.js") => Response::ok(
                "fetch('/api/items').then(r => r.json()).then(j => { document.title = j.title; });",
            )
            .header("Content-Type", "text/javascript")
            .header("Cache-Control", "max-age=3600"),
            ("GET", "/pixel.png") => Response::ok(PIXEL)
                .header("Content-Type", "image/png")
                .header("Cache-Control", "max-age=3600"),
            ("GET", "/api/items") => {
                Response::ok("{\"title\":\"items\"}").header("Content-Type", "application/json")
            }
            // A page whose stylesheet the browser must revalidate on every use: the server
            // answers 304 to a matching `If-None-Match`, and says on the wire which it sent.
            ("GET", "/fresh") => html("<link rel=stylesheet href=/fresh.css><h1>Fresh</h1>")
                .header("Cache-Control", "no-store"),
            ("GET", "/fresh.css") => {
                if request.header("if-none-match") == Some("\"fresh-1\"") {
                    Response::ok("")
                        .status(304)
                        .header("ETag", "\"fresh-1\"")
                        .header("Cache-Control", "no-cache")
                        .header("X-Wire", "304")
                } else {
                    Response::ok("h1 { color: navy }")
                        .header("Content-Type", "text/css")
                        .header("ETag", "\"fresh-1\"")
                        .header("Cache-Control", "no-cache")
                        .header("X-Wire", "200")
                }
            }
            // A page whose content shifts after 200 ms and whose button blocks for at least 150 ms.
            ("GET", "/metrics") => html(
                "<h1>Metrics</h1><p id=t>Some text.</p>\
                 <button id=slow onclick=\"const end=performance.now()+150;while(performance.now()<end){};t.textContent='done'\">Slow</button>\
                 <script>new PerformanceObserver(list=>{if(list.getEntries().some(e=>e.name==='click' && e.interactionId)) document.title='click measured'}).observe({type:'event',durationThreshold:16});\
                 setTimeout(()=>{const d=document.createElement('div');d.style.height='200px';\
                 document.body.insertBefore(d,document.body.firstChild)},200)</script>",
            ),
            // A page whose button keeps the main thread busy for 200 ms and adds 500 elements.
            ("GET", "/busy") => html(
                "<h1>Busy</h1><button id=b onclick=\"let s=Date.now();while(Date.now()-s<200){};\
                 for(let i=0;i<500;i++)document.body.appendChild(document.createElement('div'))\">Busy</button>",
            ),
            // A page with a third-party script (another host: `localhost`), an ad image, its
            // own image and a beacon whose answer names the title.
            ("GET", "/filtered") => {
                let port = request
                    .header("host")
                    .and_then(|h| h.rsplit(':').next())
                    .unwrap_or("80")
                    .to_owned();
                html(&format!(
                    "<script src=\"http://localhost:{port}/third/tracker.js\"></script>\
                     <img src=/ads/banner.png><img src=/pixel.png>\
                     <script>fetch('/beacon/collect?e=view').then(r => r.text()).then(t => {{ document.title = 'sent ' + t }})</script>\
                     <h1>Filtered</h1>"
                ))
            }
            ("GET", "/third/tracker.js") => Response::ok("document.title = 'tracked';")
                .header("Content-Type", "text/javascript"),
            ("GET", "/ads/banner.png") => Response::ok(PIXEL).header("Content-Type", "image/png"),
            ("GET", "/beacon/collect") => Response::ok("ok").header("Content-Type", "text/plain"),
            ("GET", "/blocked-page") => html("<h1>Never</h1>"),
            ("GET", "/hop-to-ad") => Response::ok("")
                .status(302)
                .header("Location", "/ads/banner.png"),
            ("GET", "/hop") => Response::ok("").status(302).header("Location", "/shop"),
            ("GET", "/broken") => html("<h1>Broken</h1>").status(500),
            // A page that loads, with a subresource the server fails, one on a port nobody
            // listens on (a network failure) and a fetch the page aborts at once.
            ("GET", "/flaky") => html(
                "<h1>Flaky</h1><img src=/server-error.png><img src=http://127.0.0.1:9/refused.png>\
                 <script>const c = new AbortController(); fetch('/api/items', {signal: c.signal}).catch(() => {}); c.abort();</script>",
            ),
            ("GET", "/server-error.png") => Response::ok("no").status(500),
            // What the browser identifies as: a page with an image, a frame from another site
            // (`localhost`) and a fetch that reports what the page reads of itself.
            ("GET", "/id/page") => {
                let port = request
                    .header("host")
                    .and_then(|h| h.rsplit(':').next())
                    .unwrap_or("80")
                    .to_owned();
                html(&format!(
                    "<img src=/id/pixel.png><iframe src=\"http://localhost:{port}/id/frame\"></iframe>\
                     <script>const d = navigator.userAgentData;\
                     fetch('/id/fetch?ua=' + encodeURIComponent(navigator.userAgent) + '&app=' + encodeURIComponent(navigator.appVersion)\
                     + '&brands=' + encodeURIComponent(JSON.stringify(d ? d.brands : null)))\
                     .then(() => {{ document.title = 'reported' }})</script>"
                ))
            }
            ("GET", "/id/pixel.png") => Response::ok(PIXEL).header("Content-Type", "image/png"),
            ("GET", "/id/frame") => html("<p>frame</p>"),
            ("GET", "/id/popup") => html("<p>popup</p>"),
            ("GET", "/id/fetch" | "/id/popup-fetch" | "/id/api") => Response::ok("ok"),
            // Cross-origin fetches (`localhost`) that CORS refuses: an answer without
            // Access-Control-Allow-Origin, a 403 without it, and a request whose preflight
            // does not allow its header; one to a port nobody listens on; one to a made-up
            // name the profile's `hosts` maps to this site, which allows it.
            ("GET", "/cors") => {
                let port = request
                    .header("host")
                    .and_then(|h| h.rsplit(':').next())
                    .unwrap_or("80")
                    .to_owned();
                let closed = query.strip_prefix("closed=").unwrap_or("1");
                html(&format!(
                    "<h1>CORS</h1><script>\
                     const t = (n, p) => p.then(r => r.text()).then(() => n + ':ok', () => n + ':failed');\
                     console.error('page says', 42, {{a: 1}});\
                     Promise.all([t('plain', fetch('http://localhost:{port}/cors/plain')),\
                     t('denied', fetch('http://localhost:{port}/cors/denied')),\
                     t('custom', fetch('http://localhost:{port}/cors/custom', {{headers: {{'X-Custom': '1'}}}})),\
                     t('closed', fetch('http://127.0.0.1:{closed}/closed')),\
                     t('mapped', fetch('http://shop.bt-test.invalid:{port}/cors/mapped'))])\
                     .then(r => {{ console.warn('done', r.join(' ')); document.title = r.join(' '); }});</script>"
                ))
            }
            ("OPTIONS", "/cors/custom") => Response::ok("")
                .status(204)
                .header("Access-Control-Allow-Origin", "*")
                .header("Access-Control-Allow-Headers", "x-other"),
            ("GET", "/cors/plain" | "/cors/custom") => Response::ok("no CORS headers"),
            ("GET", "/cors/denied") => Response::ok("denied").status(403),
            ("GET", "/cors/mapped") => {
                Response::ok("mapped").header("Access-Control-Allow-Origin", "*")
            }
            // A page that changes colour every 150 ms, six times, then shows the same.
            ("GET", "/film") => html(
                "<h1 id=step>0</h1><script>let n = 0; const colours = ['#e11d48', '#f59e0b', '#10b981', '#0ea5e9', '#6366f1', '#111827'];\
                 const t = setInterval(() => { document.body.style.background = colours[n]; document.getElementById('step').textContent = ++n;\
                 if (n === colours.length) clearInterval(t); }, 150);</script>",
            ),
            ("GET", "/still") => html("<h1>Still</h1>"),
            // A service worker that answers `/via-sw` with a fetch of its own.
            ("GET", "/sw.js") => Response::ok(
                "self.addEventListener('install', e => self.skipWaiting());\
                 self.addEventListener('activate', e => e.waitUntil(clients.claim()));\
                 self.addEventListener('fetch', e => { if (new URL(e.request.url).pathname === '/via-sw')\
                 e.respondWith(fetch('/id/api?from=sw', {cache: 'no-store'})); });",
            )
            .header("Content-Type", "text/javascript"),
            _ => Response::ok("not here").status(404),
        }
    })
}

/// A 1×1 PNG.
const PIXEL: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60, 0x00, 0x00, 0x00,
    0x02, 0x00, 0x01, 0x54, 0xa2, 0x4f, 0x5d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
    0x42, 0x60, 0x82,
];

/// A project in `dir` on `site`: `flows/main.ts` runs `body`, test `load` runs `workload`.
/// Sets the project's profile to hand reset contexts on to new users (`newUserContext: "reset"`).
fn reset_contexts(plan: &Path) {
    let config = std::fs::read_to_string(plan).unwrap();
    let reset = config.replace(
        "default: true, http:",
        "default: true, browser: { newUserContext: 'reset' }, http:",
    );
    assert_ne!(reset, config);
    std::fs::write(plan, reset).unwrap();
}

fn project(dir: &Path, site: &HttpServer, body: &str, workload: &str) -> PathBuf {
    std::fs::create_dir_all(dir.join("flows")).unwrap();
    let plan = dir.join("breaktest.config.ts");
    std::fs::write(
        &plan,
        format!(
            r#"import {{ defineProject }} from 'breaktest';
import main from './flows/main';
export default defineProject({{
  name: 'Browser test',
  profiles: {{ local: {{ default: true, http: {{ baseUrl: '{}' }} }} }},
  tests: {{ load: {{ duration: '1m', profile: 'local', flows: [{workload}] }} }},
}});
"#,
            site.base_url()
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("flows/main.ts"),
        format!(
            "import {{ flow }} from 'breaktest';\nexport default flow({{ name: 'main' }}, async (vu) => {{\n{body}\n}});\n"
        ),
    )
    .unwrap();
    plan
}

fn lines(output: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

fn summary(output: &Output) -> Value {
    lines(output)
        .into_iter()
        .find(|event| event["type"] == "summary")
        .unwrap_or_else(|| panic!("no summary:\n{}", describe(output)))
}

/// The summary row named `name`: its count and errors.
fn row(summary: &Value, name: &str) -> (u64, u64) {
    summary["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["name"] == name)
        .fold((0, 0), |(count, errors), row| {
            (
                count + row["count"].as_u64().unwrap(),
                errors + row["errors"].as_u64().unwrap(),
            )
        })
}

fn describe(output: &Output) -> String {
    format!(
        "{}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn run(plan: &Path, extra: &[&str]) -> Output {
    bt().arg("run")
        .arg(plan)
        .args(["--test", "load", "--no-db", "--format", "json"])
        .args(extra)
        .output()
        .unwrap()
}

fn validate(plan: &Path, extra: &[&str]) -> Output {
    bt().arg("validate")
        .arg(plan)
        .args(["--format", "json"])
        .args(extra)
        .output()
        .unwrap()
}

#[test]
fn a_browser_flow_without_an_install_names_the_fix_before_it_starts() {
    let site = HttpServer::ok();
    let dir = TestDir::new("browser-preflight");
    let plan = project(
        &dir,
        &site,
        "const page = await vu.page();",
        "{ flow: main, loops: 1 }",
    );
    let empty = dir.join("empty-install");
    let output = bt()
        .args(["validate"])
        .arg(&plan)
        .env("BT_BROWSER_DIR", &empty)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("bt browser install"), "{stderr}");
    assert!(stderr.contains("--browser-endpoint"), "{stderr}");
    assert!(stderr.contains(&empty.display().to_string()), "{stderr}");
    // Nothing was stored for a run that did not start.
    let output = bt()
        .args(["run"])
        .arg(&plan)
        .args(["--test", "load"])
        .env("BT_BROWSER_DIR", &empty)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!dir.join("results").exists());
    // `bt check` needs no install.
    let output = bt()
        .arg("check")
        .arg(&plan)
        .env("BT_BROWSER_DIR", &empty)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", describe(&output));
    // A protocol flow needs none either.
    std::fs::write(
        dir.join("flows/main.ts"),
        "import { flow } from 'breaktest';\nexport default flow({ name: 'main' }, async (vu) => { await vu.get('/'); });\n",
    )
    .unwrap();
    let output = bt()
        .arg("validate")
        .arg(&plan)
        .env("BT_BROWSER_DIR", &empty)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", describe(&output));
}

/// `--viewport` is checked before anything runs, and says when no flow drives a browser.
#[test]
fn a_viewport_option_is_checked_and_says_when_it_has_no_effect() {
    let site = HttpServer::ok();
    let dir = TestDir::new("browser-viewport-option");
    let plan = project(
        &dir,
        &site,
        "await vu.get('/');",
        "{ flow: main, loops: 1 }",
    );
    for (size, says) in [("0x720", "at least 1"), ("1280", "WIDTHxHEIGHT")] {
        for (command, extra) in [("validate", &[][..]), ("run", &["--no-db"][..])] {
            let output = bt()
                .arg(command)
                .arg(&plan)
                .args(["--test", "load", "--viewport", size])
                .args(extra)
                .output()
                .unwrap();
            assert!(!output.status.success(), "{}", describe(&output));
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains(says), "{command} {size}: {stderr}");
        }
    }
    let output = validate(&plan, &["--viewport", "390x844"]);
    assert!(output.status.success(), "{}", describe(&output));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("--viewport 390x844 has no effect"),
        "{stderr}"
    );
}

#[cfg(unix)]
fn mock_headless_install(dir: &TestDir) -> PathBuf {
    let root = dir.join("install");
    let package = root.join(format!("playwright-{}/package", bt_engine::PLAYWRIGHT));
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(
        package.join("package.json"),
        format!(
            r#"{{"version":"{}","engines":{{"node":">=18"}}}}"#,
            bt_engine::PLAYWRIGHT
        ),
    )
    .unwrap();
    std::fs::write(
        package.join("browsers.json"),
        r#"{"browsers":[{"name":"chromium","revision":"1"},{"name":"chromium-headless-shell","revision":"1"}]}"#,
    )
    .unwrap();
    let shell = root.join("ms-playwright/chromium_headless_shell-1");
    std::fs::create_dir_all(&shell).unwrap();
    std::fs::write(shell.join("INSTALLATION_COMPLETE"), "").unwrap();
    root
}

#[cfg(unix)]
#[test]
fn low_memory_defaults_to_managed_headless_runs_only() {
    let dir = TestDir::new("browser-low-memory");
    let root = mock_headless_install(&dir);
    let node = dir.join("node");
    // Record the launcher's config, then stop before a browser is needed.
    bt_test_support::write_script(
        &node,
        r#"#!/bin/sh
if [ "$1" = --version ]; then echo v22.0.0; exit 0; fi
printf '%s' "$3" > "$CONFIG"
echo '{"error":"recorded config"}'
exit 1
"#,
    );
    let site = HttpServer::ok();
    let plan = project(
        &dir,
        &site,
        "const page = await vu.page();",
        "{ flow: main, loops: 1 }",
    );
    let args = |mode: &str, options: &[&str], env: Option<&str>| {
        let config = dir.join("config.json");
        let mut command = bt();
        command.env_remove("BT_BROWSER_LOW_MEMORY");
        if let Some(value) = env {
            command.env("BT_BROWSER_LOW_MEMORY", value);
        }
        command.env_remove("BT_BROWSER_ENDPOINT");
        match mode {
            "serve" => command.args(["browser", "serve"]),
            "run" => command
                .arg("run")
                .arg(&plan)
                .args(["--test", "load", "--no-db"]),
            "validate" => command.arg("validate").arg(&plan),
            _ => unreachable!(),
        };
        let output = command
            .args(options)
            .env("BT_BROWSER_DIR", &root)
            .env("BT_NODE", &node)
            .env("BT_CHROMIUM_EXECUTABLE", &node)
            .env("CONFIG", &config)
            .output()
            .unwrap();
        assert!(
            describe(&output).contains("recorded config"),
            "{}",
            describe(&output)
        );
        let config: Value = serde_json::from_slice(&std::fs::read(config).unwrap()).unwrap();
        config["args"].clone()
    };
    let optimized = serde_json::json!([
        "--js-flags=--max-semi-space-size=4,--single-threaded-gc,--no-memory-pool"
    ]);
    let fresh = serde_json::json!([
        "--js-flags=--max-semi-space-size=4,--single-threaded-gc,--no-memory-pool,--gc-memory-reducer-start-delay-ms=1500,--memory-reducer-gc-count=1"
    ]);
    let normal = serde_json::json!([]);
    assert_eq!(args("run", &[], None), fresh);
    assert_eq!(
        args("run", &["--browser-low-memory=false"], Some("1")),
        normal
    );
    assert_eq!(args("run", &[], Some("0")), normal);
    assert_eq!(args("run", &["--browser-low-memory"], Some("0")), fresh);
    assert_eq!(args("run", &["--headed"], None), normal);
    assert_eq!(args("validate", &[], None), normal);
    assert_eq!(args("serve", &[], None), normal);
    assert_eq!(args("serve", &["--browser-low-memory"], None), optimized);
    assert_eq!(args("serve", &[], Some("1")), optimized);
    assert_eq!(args("serve", &["--headed"], Some("1")), normal);
    // Browser launch settings apply to the entire server, including mixed tests.
    for workloads in [
        "{ flow: main, newUserEachIteration: false }",
        "{ flow: main }, { flow: main, name: 'returning', newUserEachIteration: false }",
    ] {
        project(&dir, &site, "const page = await vu.page();", workloads);
        assert_eq!(args("run", &[], None), optimized);
    }
}

#[cfg(unix)]
#[test]
fn a_browser_flow_names_a_missing_node_and_full_chromium_for_headed() {
    let site = HttpServer::ok();
    let dir = TestDir::new("browser-preflight-node");
    let plan = project(
        &dir,
        &site,
        "const page = await vu.page();",
        "{ flow: main, loops: 1 }",
    );
    let root = mock_headless_install(&dir);
    let validate = |envs: &[(&str, &Path)], extra: &[&str]| {
        let output = bt()
            .arg("validate")
            .arg(&plan)
            .args(extra)
            .env("BT_BROWSER_DIR", &root)
            .envs(envs.iter().map(|(k, v)| (*k, *v)))
            .output()
            .unwrap();
        assert!(!output.status.success());
        String::from_utf8_lossy(&output.stderr).into_owned()
    };
    let stderr = validate(
        &[("PATH", &dir.join("no-bin")), ("BT_NODE", Path::new(""))],
        &[],
    );
    assert!(
        stderr.contains("Node.js was not found") && stderr.contains("BT_NODE"),
        "{stderr}"
    );
    let old = dir.join("old-node");
    bt_test_support::write_script(&old, "#!/bin/sh\necho v16.0.0\n");
    let stderr = validate(&[("BT_NODE", &old)], &[]);
    assert!(
        stderr.contains("too old") && stderr.contains(">=18"),
        "{stderr}"
    );
    let stderr = validate(&[("BT_NODE", &old)], &["--headed"]);
    assert!(stderr.contains("--headed needs full Chromium"), "{stderr}");
    // Status says the same, and fails.
    let output = bt()
        .args(["browser", "status", "--format", "json"])
        .env("BT_BROWSER_DIR", &root)
        .env("BT_NODE", &old)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let status: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(status["playwright"], bt_engine::PLAYWRIGHT);
    assert_eq!(status["ready"], false);
    assert!(
        status["node"]["error"]
            .as_str()
            .unwrap()
            .contains("too old"),
        "{status}"
    );
    assert_eq!(
        status["browsers"]["chromium-headless-shell"]["installed"],
        true
    );
    assert_eq!(status["browsers"]["chromium"]["installed"], false);
}

#[test]
fn without_bt_browser_dir_both_folders_and_both_ways_to_install_are_named() {
    let site = HttpServer::ok();
    let dir = TestDir::new("browser-preflight-folders");
    let plan = project(
        &dir,
        &site,
        "const page = await vu.page();",
        "{ flow: main, loops: 1 }",
    );
    let output = bt()
        .arg("validate")
        .arg(&plan)
        .env_remove("BT_BROWSER_DIR")
        .env("HOME", dir.join("home"))
        .env("USERPROFILE", dir.join("home"))
        .env("BT_SYSTEM_BROWSER_DIR", dir.join("system"))
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    for part in [
        dir.join("home")
            .join(".bt")
            .join("browser")
            .display()
            .to_string(),
        dir.join("system").display().to_string(),
        "`bt browser install`".into(),
        "--system".into(),
    ] {
        assert!(stderr.contains(&part), "{part}: {stderr}");
    }
}

#[cfg(unix)]
#[test]
fn installing_for_all_users_without_the_rights_says_what_to_do() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: root may write anywhere");
        return;
    }
    let dir = TestDir::new("browser-system-refused");
    let locked = dir.join("locked");
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
    let system = locked.join("BreakTest/browser");
    let output = bt()
        .args(["browser", "install", "--system", "--headless-only"])
        .env("BT_SYSTEM_BROWSER_DIR", &system)
        .output()
        .unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(&system.display().to_string())
            && stderr.contains("machine-wide")
            && stderr.contains("sudo bt browser install --system")
            && stderr.contains("without --system"),
        "{stderr}"
    );
    assert!(!system.exists());
}

/// Copies the folder `from` to `to`, files and folders, keeping execute bits.
#[cfg(unix)]
fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// A packaged bt: a copy of the built one with Node and playwright-core in `runtime/`
/// beside it, no Node on its PATH and an empty user folder, installs the headless shell for
/// all users (once: the machine-wide folder is kept in Cargo's test folder) and validates a
/// browser flow with what it has.
#[cfg(unix)]
#[test]
fn a_bundled_runtime_needs_no_node_on_path_and_installs_only_the_browser() {
    use std::os::unix::fs::PermissionsExt;
    if std::env::var("BT_TEST_BROWSER").as_deref() != Ok("1") {
        eprintln!("skipped, set BT_TEST_BROWSER=1 to run it with a real browser");
        return;
    }
    // What to bundle: the Node and the downloaded package of this machine.
    let status = bt()
        .args(["browser", "status", "--no-probe", "--format", "json"])
        .output()
        .unwrap();
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    let (Some(node), true) = (
        status["node"]["path"].as_str(),
        status["package"]["installed"] == true,
    ) else {
        eprintln!("skipped, needs Node and a downloaded playwright-core (`bt browser install`)");
        return;
    };
    let package = PathBuf::from(status["package"]["path"].as_str().unwrap());
    let dir = TestDir::new("browser-bundled");
    let app = dir.join("app");
    std::fs::create_dir_all(app.join("runtime/node/bin")).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_bt"), app.join("bt")).unwrap();
    let bundled_node = app.join("runtime/node/bin/node");
    std::fs::copy(std::fs::canonicalize(node).unwrap(), &bundled_node).unwrap();
    std::fs::set_permissions(&bundled_node, std::fs::Permissions::from_mode(0o755)).unwrap();
    copy_tree(&package, &app.join("runtime/playwright-core"));
    // Only the system's own tools on PATH, none of which is Node.
    let path = "/usr/bin:/bin:/usr/sbin:/sbin";
    assert!(
        path.split(':')
            .all(|dir| !Path::new(dir).join("node").exists()),
        "a Node in {path}"
    );
    let system = Path::new(env!("CARGO_TARGET_TMPDIR")).join("bundled-system-browser");
    let packaged = || {
        let mut command = Command::new(app.join("bt"));
        command
            .env("PATH", path)
            .env_remove("BT_NODE")
            .env_remove("BT_BROWSER_DIR")
            .env("HOME", dir.join("home"))
            .env("BT_SYSTEM_BROWSER_DIR", &system);
        command
    };
    let output = packaged()
        .args(["browser", "install", "--system", "--headless-only"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", describe(&output));
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(said.contains("bundled with bt"), "{said}");
    assert!(said.contains("  Headless shell"), "{said}");
    assert!(!said.contains("\n  Chromium"), "{said}");
    // No package was downloaded: the bundled one serves.
    assert!(
        !system
            .join(format!("playwright-{}/package", bt_engine::PLAYWRIGHT))
            .exists()
    );
    // Again: nothing left to download.
    let output = packaged()
        .args(["browser", "install", "--system", "--headless-only"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", describe(&output));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("already there"),
        "{}",
        describe(&output)
    );
    // What --system wrote can be read and run by other users.
    let record = system.join(format!(
        "playwright-{}/installed.json",
        bt_engine::PLAYWRIGHT
    ));
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode();
    assert_eq!(mode(&record) & 0o004, 0o004, "{:o}", mode(&record));
    assert_eq!(mode(&system) & 0o005, 0o005, "{:o}", mode(&system));
    let output = packaged()
        .args(["browser", "status", "--format", "json"])
        .output()
        .unwrap();
    let status: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(output.status.success(), "{status:#}");
    assert_eq!(status["node"]["source"], "bundled", "{status:#}");
    assert_eq!(status["package"]["source"], "bundled", "{status:#}");
    assert_eq!(
        status["browsers"]["chromium-headless-shell"]["folder"], "system",
        "{status:#}"
    );
    assert_eq!(status["probe"]["ok"], true, "{status:#}");
    // A validation drives the browser with all of it.
    let site = site();
    let plan = project(
        &dir,
        &site,
        r#"  const page = await vu.page();
  await vu.transaction('Open', async () => {
    await page.goto('/');
    await page.getByRole('heading', { name: 'Home' }).waitFor();
  });"#,
        "{ flow: main, loops: 1 }",
    );
    let output = packaged()
        .arg("validate")
        .arg(&plan)
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", describe(&output));
    assert_eq!(
        row(&summary(&output), "Open"),
        (1, 0),
        "{}",
        describe(&output)
    );
}

/// The probe of `bt browser status` stops its browser server, and the launcher must end with
/// success: on Unix it ends itself with SIGKILL once its browser is closed, after telling bt
/// the exit code that kill stands for.
#[test]
fn the_probe_stops_its_browser_server_with_success() {
    if std::env::var("BT_TEST_BROWSER").as_deref() != Ok("1") {
        eprintln!("skipped, set BT_TEST_BROWSER=1 to run it with a real browser");
        return;
    }
    // Not `browser_installed`: it takes a failed probe for a missing install and skips.
    let installed = bt()
        .args(["browser", "status", "--no-probe", "--format", "json"])
        .output()
        .unwrap();
    let installed: Value = serde_json::from_slice(&installed.stdout).unwrap();
    if installed["ready"] != true {
        eprintln!("skipped, no browser install (run `bt browser install`): {installed:#}");
        return;
    }
    for _ in 0..3 {
        let output = bt()
            .args(["browser", "status", "--format", "json"])
            .output()
            .unwrap();
        let status: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(status["probe"]["ok"], true, "{status:#}");
        assert!(output.status.success(), "{status:#}");
    }
}

#[test]
fn a_validation_and_a_run_drive_the_browser_bt_starts() {
    if !browser_installed("a_validation_and_a_run_drive_the_browser_bt_starts") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-journey");
    let plan = project(
        &dir,
        &site,
        r#"  const page = await vu.page();
  await vu.transaction('Open', async () => {
    await page.goto('/');
    await page.getByRole('heading', { name: 'Home' }).waitFor();
  });"#,
        "{ flow: main, stages: [{ users: 2 }], loops: 1 }",
    );
    let config = std::fs::read_to_string(&plan).unwrap();
    std::fs::write(&plan, config.replace("profiles:", "samplerNameRewrites: [{ pattern: '^GET /$', replacement: 'Home document' }], profiles:")).unwrap();
    let output = validate(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let events = lines(&output);
    assert!(
        events
            .iter()
            .any(|e| e["type"] == "phase" && e["message"] == "Starting the browser…"),
        "{}",
        describe(&output)
    );
    assert_eq!(
        row(&summary(&output), "Open"),
        (1, 0),
        "{}",
        describe(&output)
    );
    assert_eq!(row(&summary(&output), "GET /"), (1, 0));
    let output = run(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    assert_eq!(
        row(&summary(&output), "Open"),
        (2, 0),
        "{}",
        describe(&output)
    );
    assert_eq!(row(&summary(&output), "Home document"), (2, 0));
    assert_eq!(row(&summary(&output), "GET /"), (0, 0));
    // One user per browser, both launched with the headless memory option.
    let output = run(&plan, &["--users-per-browser", "1", "--browser-low-memory"]);
    assert!(output.status.success(), "{}", describe(&output));
    assert!(
        lines(&output)
            .iter()
            .any(|e| e["type"] == "phase" && e["message"] == "Starting 2 browsers…"),
        "{}",
        describe(&output)
    );
    assert_eq!(
        row(&summary(&output), "Open"),
        (2, 0),
        "{}",
        describe(&output)
    );
}

#[test]
fn expect_asserts_on_the_page_as_playwright_does() {
    if !browser_installed("expect_asserts_on_the_page_as_playwright_does") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-expect");
    let plan = project(
        &dir,
        &site,
        r#"  const page = await vu.page();
  await vu.transaction('Todos', async () => {
    await page.goto('/todos');
    await expect(page).toHaveTitle('Todos');
    await expect(page).toHaveURL('/todos');
    await expect(page.getByTestId('todo-title')).toHaveText(['Buy milk', 'Write tests']);
    await expect(page.getByTestId('todo-title')).toHaveCount(2);
    await expect(page.getByTestId('todo-title').first()).toContainText('milk');
    await expect(page.locator('#new')).toHaveValue('draft');
    await expect(page.locator('#done')).toBeChecked();
    // Retried until it holds: the paragraph shows after 300 ms.
    await expect(page.locator('#later')).toBeVisible();
    await expect(page.locator('#gone')).not.toBeAttached();
    expect(await page.title()).toBe('Todos');
  });
  await vu.transaction('Wrong', async () => {
    await expect(page.getByTestId('todo-title'), 'the list').toHaveText(['Buy milk'], { timeout: 500 });
  });"#,
        "{ flow: main, stages: [{ users: 1 }], loops: 1 }",
    );
    // `expect` comes from the flow's module.
    let flow = dir.join("flows/main.ts");
    let source = std::fs::read_to_string(&flow).unwrap();
    std::fs::write(
        &flow,
        source.replace("import { flow }", "import { flow, expect }"),
    )
    .unwrap();
    let output = validate(&plan, &[]);
    let summary = summary(&output);
    assert_eq!(row(&summary, "Todos"), (1, 0), "{}", describe(&output));
    assert_eq!(row(&summary, "Wrong"), (1, 1), "{}", describe(&output));
    let text = String::from_utf8_lossy(&output.stdout);
    for part in [
        "the list",
        "expect(locator).toHaveText() failed",
        "Expected: [\\\"Buy milk\\\"]",
        // Two elements, the second with its text as the page has it.
        "Received: [\\\"Buy milk\\\",",
    ] {
        assert!(text.contains(part), "{part}\n{}", describe(&output));
    }
}

#[test]
fn users_have_their_own_cookies_and_storage() {
    if !browser_installed("users_have_their_own_cookies_and_storage") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-users");
    let plan = project(
        &dir,
        &site,
        r#"  const page = await vu.page();
  await vu.transaction('Sign in', () => page.goto(`/login?u=${vu.id}`));
  // The other user signs in meanwhile.
  await page.waitForTimeout(500);
  await vu.transaction('Who', async () => {
    await page.goto('/whoami');
    const who = await page.locator('#who').textContent();
    if (who !== String(vu.id)) throw new Error(`cookie of user ${who}, I am ${vu.id}`);
    const stored = await page.evaluate(() => localStorage.getItem('u'));
    if (stored !== String(vu.id)) throw new Error(`storage of user ${stored}, I am ${vu.id}`);
  });"#,
        "{ flow: main, stages: [{ users: 2 }], loops: 1 }",
    );
    let output = run(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let summary = summary(&output);
    assert_eq!(row(&summary, "Who"), (2, 0), "{}", describe(&output));
    let cookies: Vec<String> = site
        .requests()
        .iter()
        .filter(|r| r.target == "/whoami")
        .map(user_cookie)
        .collect();
    assert_eq!(cookies.len(), 2);
    assert_ne!(cookies[0], cookies[1]);
}

#[test]
fn response_handles_keep_headers_timing_redirects_and_completion_across_iterations() {
    if !browser_installed(
        "response_handles_keep_headers_timing_redirects_and_completion_across_iterations",
    ) {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-retained-response");
    let plan = project(
        &dir,
        &site,
        r#"  const page = await vu.page();
  if (!vu.state.saved) {
    await page.setExtraHTTPHeaders({ 'X-Test-Header': 'original' });
    const waiting = [];
    page.once('response', response => {
      waiting.push(response.finished(), response.finished());
    });
    const first = await page.goto('/whoami');
    if (waiting.length !== 2 || (await Promise.all(waiting)).some(v => v !== null))
      throw new Error('an early completion waiter failed');
    if (await first.finished() !== null) throw new Error('repeat completion failed');
    vu.state.saved = await page.goto('/hop');
    await page.setExtraHTTPHeaders({ 'X-Test-Header': 'changed' });
    for (let i = 0; i < 10; i++) await page.goto('/whoami');
  } else {
    await vu.transaction('Read retained response', async () => {
      const response = vu.state.saved, request = response.request();
      const from = request.redirectedFrom();
      if (!from || !from.url().endsWith('/hop') || from.redirectedTo() !== request)
        throw new Error('redirect chain lost');
      if (await request.response() !== response || await response.finished() !== null)
        throw new Error('response identity or completion lost');
      if (request.headers()['x-test-header'] !== 'original' ||
          (await request.allHeaders())['x-test-header'] !== 'original' ||
          !response.headers()['content-type'].includes('text/html') ||
          !(await response.headerValue('content-type')).includes('text/html'))
        throw new Error('retained headers changed');
      if (request.timing().responseEnd < 0) throw new Error('missing timing');
    });
  }"#,
        "{ flow: main, loops: 2, newUserEachIteration: false }",
    );
    let output = run(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let result = summary(&output);
    assert_eq!(
        row(&result, "Read retained response"),
        (1, 0),
        "{}",
        describe(&output)
    );
    assert_eq!(row(&result, "GET /whoami"), (11, 0));
    assert_eq!(row(&result, "GET /hop"), (1, 0));
    assert_eq!(row(&result, "GET /shop"), (1, 0));
}

#[test]
fn low_memory_collects_between_iterations_and_keeps_the_session() {
    if !browser_installed("low_memory_collects_between_iterations_and_keeps_the_session") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-collect");
    let plan = project(
        &dir,
        &site,
        r#"  const page = await vu.page();
  if (!vu.state.visits) {
    vu.state.visits = 0;
    vu.state.collections = 0;
    const collect = page.requestGC.bind(page);
    page.requestGC = async () => {
      await collect();
      vu.state.collections++;
      throw new Error('an optional collection failed');
    };
    await page.goto('/login?u=returning');
    // Same-document navigations should not cause an early collection.
    await page.evaluate(() => {
      for (let i = 0; i < 10; i++) history.pushState({}, '', '#' + i);
    });
  }
  await vu.transaction('Visit', async () => {
    // The login and two visits reach three loads. Six more in one iteration
    // should still cause just one collection, after the transaction closes.
    const loads = [1, 1, 6, 1, 6][vu.state.visits];
    for (let i = 0; i < loads; i++) await page.goto('/whoami');
    if (await page.locator('#who').textContent() !== 'returning') throw new Error('lost cookie');
    if (await page.evaluate(() => localStorage.getItem('u')) !== 'returning') throw new Error('lost storage');
    const expected = [0, 0, 1, 2, 2][vu.state.visits++];
    if (vu.state.collections !== expected) throw new Error('unexpected collection count ' + vu.state.collections);
  });"#,
        "{ flow: main, loops: 5, newUserEachIteration: false }",
    );
    let output = run(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let result = summary(&output);
    assert_eq!(row(&result, "Visit"), (5, 0), "{}", describe(&output));
    assert_eq!(row(&result, "GET /whoami"), (15, 0));
}

#[test]
fn a_returning_user_keeps_its_cookies_and_a_new_one_does_not() {
    if !browser_installed("a_returning_user_keeps_its_cookies_and_a_new_one_does_not") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-returning");
    let body = r#"  const page = await vu.page();
  await page.goto('/whoami');
  const who = await page.locator('#who').textContent();
  if (who === 'none') {
    await vu.transaction('First visit', () => page.goto(`/login?u=${vu.id}`));
  } else {
    await vu.transaction('Returning', async () => {
      if (who !== String(vu.id)) throw new Error(`cookie of user ${who}, I am ${vu.id}`);
    });
  }"#;
    let plan = project(
        &dir,
        &site,
        body,
        "{ flow: main, loops: 3, newUserEachIteration: false }",
    );
    let output = run(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let returning = summary(&output);
    assert_eq!(
        row(&returning, "First visit"),
        (1, 0),
        "{}",
        describe(&output)
    );
    assert_eq!(
        row(&returning, "Returning"),
        (2, 0),
        "{}",
        describe(&output)
    );
    let plan = project(&dir, &site, body, "{ flow: main, loops: 3 }");
    let output = run(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let fresh = summary(&output);
    assert_eq!(row(&fresh, "First visit"), (3, 0), "{}", describe(&output));
    assert_eq!(row(&fresh, "Returning"), (0, 0), "{}", describe(&output));
}

/// A new user takes over the context and page of the user before it, reset: it finds none of
/// that user's cookies, local or session storage or Cache Storage, and fetches the cacheable
/// files of the shop again.
#[test]
fn a_new_user_takes_over_a_context_with_nothing_of_the_user_before() {
    if !browser_installed("a_new_user_takes_over_a_context_with_nothing_of_the_user_before") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-handover");
    let plan = project(
        &dir,
        &site,
        r#"  const page = await vu.page();
  // Users of a worker share its isolate: the contexts seen so far.
  const seen = globalThis.btSeenContexts || (globalThis.btSeenContexts = new WeakSet());
  if (seen.has(page.context())) await vu.transaction('Taken over', async () => {});
  seen.add(page.context());
  await vu.transaction('Check', async () => {
    await page.goto('/whoami');
    const who = await page.locator('#who').textContent();
    const left = await page.evaluate(async () => [localStorage.getItem('u'), sessionStorage.getItem('s'),
      (await caches.keys()).join(','), (await navigator.serviceWorker.getRegistrations()).length]);
    if (who !== 'none' || left[0] !== null || left[1] !== null || left[2] !== '' || left[3] !== 0)
      throw new Error(`user ${vu.id} finds ${who} ${JSON.stringify(left)}`);
  });
  await vu.transaction('Sign in', async () => {
    await page.goto(`/login?u=${vu.id}`);
    await page.evaluate(async id => {
      sessionStorage.setItem('s', id);
      await (await caches.open('bt')).put('/kept', new Response(id));
    }, String(vu.id));
  });
  await vu.transaction('Shop', async () => {
    await page.goto('/shop');
    await page.waitForFunction(() => document.title === 'items');
  });"#,
        "{ flow: main, loops: 3 }",
    );
    reset_contexts(&plan);
    let output = run(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let summary = summary(&output);
    assert_eq!(row(&summary, "Check"), (3, 0), "{}", describe(&output));
    assert_eq!(row(&summary, "Taken over"), (2, 0), "{}", describe(&output));
    let requests = site.requests();
    let fetched = |path: &str| requests.iter().filter(|r| r.target == path).count();
    for path in ["/shop.css", "/shop.js", "/pixel.png"] {
        assert_eq!(fetched(path), 3, "{path}");
    }
    // Every request the site saw is a sample, and none of the reset is.
    let rows = request_rows(&summary);
    let samples: u64 = rows.iter().map(|r| r.1).sum();
    assert_eq!(samples as usize, requests.len(), "{rows:?}");
}

/// A route the first user sets up is gone for the next: that user's context is not handed on.
#[test]
fn a_routed_context_is_not_handed_to_the_next_user() {
    if !browser_installed("a_routed_context_is_not_handed_to_the_next_user") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-handover-route");
    let plan = project(
        &dir,
        &site,
        r#"  const page = await vu.page();
  if (vu.id === 1) await page.route('**/whoami', route => route.fulfill({ contentType: 'text/html', body: '<p id=who>routed</p>' }));
  await vu.transaction('Who', async () => {
    await page.goto('/whoami');
    const who = await page.locator('#who').textContent();
    if (who !== (vu.id === 1 ? 'routed' : 'none')) throw new Error(`user ${vu.id} finds ${who}`);
  });"#,
        "{ flow: main, loops: 3 }",
    );
    reset_contexts(&plan);
    let output = run(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    assert_eq!(
        row(&summary(&output), "Who"),
        (3, 0),
        "{}",
        describe(&output)
    );
    let whoami = site
        .requests()
        .iter()
        .filter(|r| r.target == "/whoami")
        .count();
    assert_eq!(whoami, 2);
}

/// A TCP relay to `target` that counts the connections it relays: how many it took, and how
/// many are open, sampled every 50 ms.
struct Relay {
    port: u16,
    accepted: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    open: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl Relay {
    fn start(target: std::net::SocketAddr) -> Relay {
        use std::sync::atomic::Ordering;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepted = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let open = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (counted, live) = (accepted.clone(), open.clone());
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                let Ok(server) = std::net::TcpStream::connect(target) else {
                    continue;
                };
                counted.fetch_add(1, Ordering::SeqCst);
                live.fetch_add(1, Ordering::SeqCst);
                let live = live.clone();
                std::thread::spawn(move || {
                    let pipe = |mut from: std::net::TcpStream, mut to: std::net::TcpStream| {
                        std::thread::spawn(move || {
                            let _ = std::io::copy(&mut from, &mut to);
                            let _ = to.shutdown(std::net::Shutdown::Both);
                            let _ = from.shutdown(std::net::Shutdown::Both);
                        })
                    };
                    let up = pipe(client.try_clone().unwrap(), server.try_clone().unwrap());
                    let down = pipe(server, client);
                    let _ = up.join();
                    let _ = down.join();
                    live.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        Relay {
            port,
            accepted,
            open,
        }
    }

    fn open(&self) -> usize {
        self.open.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// Sessions of users that ended go when nobody takes them over: a user slot that ends closes
/// its socket while the run goes on, and none is left after the run. Two slots of new users
/// open two sockets for all their users.
#[test]
fn sessions_nobody_takes_over_are_closed() {
    if !browser_installed("sessions_nobody_takes_over_are_closed") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-handover-leak");
    let plan = project(
        &dir,
        &site,
        r#"  const page = await vu.page();
  await vu.transaction('Open', () => page.goto('/'));"#,
        "{ flow: main, stages: [{ users: 2, ramp: '0s', hold: '3s' }, { users: 1, ramp: '0s', hold: '4s' }], pacing: '200ms' }",
    );
    reset_contexts(&plan);
    // The run as long as its stages.
    let config = std::fs::read_to_string(&plan)
        .unwrap()
        .replace("duration: '1m'", "duration: '7s'");
    std::fs::write(&plan, config).unwrap();
    let mut serve = bt()
        .args(["browser", "serve", "--format", "json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(serve.stdout.take().unwrap()),
        &mut line,
    )
    .unwrap();
    let served: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}"));
    // `ws://host:port/path`, relayed.
    let endpoint = served["endpoints"][0].as_str().unwrap();
    let rest = endpoint.strip_prefix("ws://").unwrap();
    let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let target = std::net::ToSocketAddrs::to_socket_addrs(authority)
        .unwrap()
        .next()
        .unwrap();
    let relay = Relay::start(target);
    let relayed = format!("ws://127.0.0.1:{}{path}", relay.port);
    let mut child = bt()
        .arg("run")
        .arg(&plan)
        .args(["--test", "load", "--no-db", "--format", "json"])
        .args(["--browser-endpoint", &relayed])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Open sockets, every 50 ms while the run goes on; its output is read meanwhile.
    let (mut stdout, mut stderr) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let read_out = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut stdout, &mut bytes).unwrap();
        bytes
    });
    let read_err = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut stderr, &mut bytes).unwrap();
        bytes
    });
    let mut samples = Vec::new();
    while child.try_wait().unwrap().is_none() {
        samples.push(relay.open());
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = Output {
        status: child.wait().unwrap(),
        stdout: read_out.join().unwrap(),
        stderr: read_err.join().unwrap(),
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while relay.open() > 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    let left = relay.open();
    drop(serve.stdin.take());
    let _ = serve.wait();
    assert!(output.status.success(), "{}", describe(&output));
    let opens = row(&summary(&output), "Open");
    assert!(opens.0 >= 10 && opens.1 == 0, "{opens:?}");
    // The probe and one socket per user slot.
    assert_eq!(
        relay.accepted.load(std::sync::atomic::Ordering::SeqCst),
        3,
        "{samples:?}"
    );
    // The slot that ended closed its socket during the run: one open for at least a second.
    let first_two = samples.iter().position(|&n| n == 2).expect("two open");
    let one = samples[first_two..].iter().filter(|&&n| n == 1).count();
    assert!(one >= 20, "{samples:?}");
    assert_eq!(left, 0, "sockets left open after the run");
}

#[test]
fn a_flow_uploads_a_file() {
    if !browser_installed("a_flow_uploads_a_file") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-upload");
    std::fs::write(dir.join("avatar.txt"), "hello").unwrap();
    let plan = project(
        &dir,
        &site,
        r#"  const page = await vu.page();
  await vu.transaction('Upload bytes', async () => {
    await page.goto('/upload');
    await page.getByLabel('Avatar').setInputFiles({ name: 'avatar.png', mimeType: 'image/png', buffer: new TextEncoder().encode('hello') });
    await page.getByRole('button', { name: 'Send' }).click();
    await page.getByText('avatar.png hello').waitFor();
  });
  await vu.transaction('Upload file', async () => {
    await page.goto('/upload');
    await page.getByLabel('Avatar').setInputFiles('avatar.txt');
    await page.getByRole('button', { name: 'Send' }).click();
    await page.getByText('avatar.txt hello').waitFor();
  });"#,
        "{ flow: main, loops: 1 }",
    );
    let output = validate(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let summary = summary(&output);
    assert_eq!(
        row(&summary, "Upload bytes"),
        (1, 0),
        "{}",
        describe(&output)
    );
    assert_eq!(
        row(&summary, "Upload file"),
        (1, 0),
        "{}",
        describe(&output)
    );
}

/// Every process below `pid`, by `ps`.
#[cfg(unix)]
fn descendants(pid: u32) -> Vec<(u32, String)> {
    let listing = Command::new("ps")
        .args(["-axo", "pid=,ppid=,command="])
        .output()
        .unwrap();
    let rows: Vec<(u32, u32, String)> = String::from_utf8_lossy(&listing.stdout)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let pid = parts.next()?.parse().ok()?;
            let ppid = parts.next()?.parse().ok()?;
            Some((pid, ppid, parts.collect::<Vec<_>>().join(" ")))
        })
        .collect();
    let mut found = vec![pid];
    let mut out = Vec::new();
    while let Some(parent) = found.pop() {
        for (pid, ppid, command) in &rows {
            if *ppid == parent {
                found.push(*pid);
                out.push((*pid, command.clone()));
            }
        }
    }
    out
}

#[cfg(unix)]
fn alive(pid: u32) -> bool {
    Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .is_ok_and(|o| {
            let stat = String::from_utf8_lossy(&o.stdout);
            !stat.trim().is_empty() && !stat.trim().starts_with('Z')
        })
}

/// Starts `bt validate --control` of a flow that keeps its page busy, and waits until the
/// browser runs: bt, and the processes of its browser.
#[cfg(unix)]
#[allow(clippy::zombie_processes)] // The caller kills it and waits.
fn validating(dir: &TestDir, site: &HttpServer) -> (std::process::Child, Vec<(u32, String)>) {
    let plan = project(
        dir,
        site,
        r#"  const page = await vu.page();
  await vu.transaction('Busy', async () => {
    await page.goto('/');
    await page.waitForTimeout(60000);
  });"#,
        "{ flow: main, loops: 1 }",
    );
    let mut child = bt()
        .arg("validate")
        .arg(&plan)
        .args(["--control", "--format", "json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let below = descendants(child.id());
        let renderer = below.iter().any(|(_, c)| c.contains("--type=renderer"));
        if renderer && site.requests().iter().any(|r| r.target == "/") {
            // The renderers of the page are there; take the list once more.
            std::thread::sleep(Duration::from_millis(300));
            let processes = descendants(child.id());
            return (child, processes);
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the browser did not start: {below:?}");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Waits until every process is gone, at most 10 s after bt. A launcher notices at once that
/// bt is gone (its stdin closes; at worst its parent check a second later) and gives its browser
/// 5 s to close before it kills it and exits: about 6 s in the worst case, with room for a busy
/// machine. A process left behind outlives this by far: the flow's page waits 60 s.
#[cfg(unix)]
fn assert_all_gone(processes: &[(u32, String)]) {
    assert!(
        processes.iter().any(|(_, c)| c.contains("ms-playwright")),
        "no browser among {processes:?}"
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let left: Vec<_> = processes.iter().filter(|(pid, _)| alive(*pid)).collect();
        if left.is_empty() {
            return;
        }
        if Instant::now() > deadline {
            panic!("still running 10 s after bt: {left:#?}");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(unix)]
#[test]
fn killing_bt_leaves_no_browser_behind() {
    if !browser_installed("killing_bt_leaves_no_browser_behind") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-orphans");
    let (mut child, processes) = validating(&dir, &site);
    unsafe { libc::kill(child.id() as i32, libc::SIGKILL) };
    let _ = child.wait();
    assert_all_gone(&processes);
}

/// Studio stops a validation by writing `stop`, and kills bt 200 ms later.
#[cfg(unix)]
#[test]
fn studios_stop_leaves_no_browser_behind() {
    if !browser_installed("studios_stop_leaves_no_browser_behind") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-studio-stop");
    let (mut child, processes) = validating(&dir, &site);
    child.stdin.as_mut().unwrap().write_all(b"stop\n").unwrap();
    std::thread::sleep(Duration::from_millis(200));
    unsafe { libc::kill(child.id() as i32, libc::SIGKILL) };
    let _ = child.wait();
    assert_all_gone(&processes);
}

/// A browser that dies during a run stops it with a run error.
#[cfg(unix)]
#[test]
fn a_browser_that_dies_stops_the_run() {
    if !browser_installed("a_browser_that_dies_stops_the_run") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-dies");
    let plan = project(
        &dir,
        &site,
        r#"  const page = await vu.page();
  await vu.transaction('Open', () => page.goto('/'));"#,
        "{ flow: main, stages: [{ users: 2 }], pacing: '200ms' }",
    );
    let mut child = bt()
        .arg("run")
        .arg(&plan)
        .args(["--test", "load", "--no-db", "--format", "json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let browser = loop {
        let main = descendants(child.id()).into_iter().find(|(_, c)| {
            c.contains("ms-playwright")
                && !c.contains("--type=")
                && c.contains("--remote-debugging-pipe")
        });
        if let Some((pid, _)) = main
            && site.requests().len() > 2
        {
            break pid;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the browser did not start");
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let killed = Instant::now();
    unsafe { libc::kill(browser as i32, libc::SIGKILL) };
    let output = child.wait_with_output().unwrap();
    assert!(killed.elapsed() < Duration::from_secs(20));
    assert!(!output.status.success(), "{}", describe(&output));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("stopped during the run"),
        "{}",
        describe(&output)
    );
    assert!(
        summary(&output)["failure"]
            .as_str()
            .unwrap()
            .contains("the browser exited"),
        "{}",
        describe(&output)
    );
}

/// The shop journey: a page with its subresources, the same page again through a redirect
/// (its cacheable files now from the memory cache: no requests), and a page that answers 500.
const SHOP: &str = r#"  const page = await vu.page();
  await vu.transaction('Shop', async () => {
    await page.goto('/shop');
    await page.waitForFunction(() => document.title === 'items');
  });
  await vu.transaction('Again', async () => {
    await page.goto('/hop');
    await page.waitForFunction(() => document.title === 'items');
  });
  await vu.transaction('Broken', () => page.goto('/broken'));"#;

/// Request samples of a run's summary: (name, count, errors).
fn request_rows(summary: &Value) -> Vec<(String, u64, u64)> {
    let mut rows: Vec<(String, u64, u64)> = summary["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["kind"] == "request")
        .map(|row| {
            (
                row["name"].as_str().unwrap().to_owned(),
                row["count"].as_u64().unwrap(),
                row["errors"].as_u64().unwrap(),
            )
        })
        .collect();
    rows.sort();
    rows
}

#[test]
fn studio_browser_404_is_live_before_completion_and_can_be_saved_with_body() {
    if !browser_installed("studio_browser_404") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-404");
    let plan = project(
        &dir,
        &site,
        r#"const page = await vu.page();
           await page.goto('/shop');
           await page.waitForTimeout(3000);"#,
        "{ flow: main, loops: 1 }",
    );
    let output = bt()
        .arg("run")
        .arg(&plan)
        .args(["--test", "load", "--events", "--db-response-bodies"])
        .env("BT_STUDIO_RUN_DETAILS", "1")
        .env_remove("BT_DB_URL")
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", describe(&output));
    let events: Vec<Value> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let live = events
        .iter()
        .filter(|e| e["type"] == "tick" && e["finished"] != true)
        .flat_map(|tick| tick["recentErrors"].as_array().into_iter().flatten())
        .find(|row| row["name"] == "GET /nope.png")
        .expect("missing live browser error");
    let root = bt_results::directory(&plan);
    let id = bt_results::list(&root).unwrap()[0].id().to_owned();
    let saved = bt_results::window_errors(&root, &id, [0.0, 3600.0], &[]).unwrap();
    let stored = saved
        .iter()
        .find(|row| row["name"] == "GET /nope.png")
        .expect("missing saved browser error");
    for row in [live, stored] {
        assert_eq!(row["status"], 404);
        assert!(
            row["requestHeaders"]
                .as_str()
                .unwrap()
                .contains("/nope.png")
        );
        assert!(row["responseHeaders"].as_str().unwrap().contains("404"));
        assert_eq!(row["responseBody"], "not here");
    }
}

#[test]
fn every_request_the_browser_sends_is_a_request_sample() {
    if !browser_installed("every_request_the_browser_sends_is_a_request_sample") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-requests");
    let plan = project(&dir, &site, SHOP, "{ flow: main, loops: 1 }");
    let output = run(&plan, &[]);
    let summary = summary(&output);
    let rows = request_rows(&summary);
    // As many samples as the site saw requests: the data: image and the cache hits of the
    // second visit are none.
    let seen = site.requests();
    let samples: u64 = rows.iter().map(|r| r.1).sum();
    assert_eq!(
        samples as usize,
        seen.len(),
        "{rows:?}\n{}",
        describe(&output)
    );
    // Summed over the transactions the name was recorded in.
    let count = |name: &str| {
        rows.iter()
            .filter(|r| r.0 == name)
            .fold(None, |sum: Option<(u64, u64)>, r| {
                let (c, e) = sum.unwrap_or_default();
                Some((c + r.1, e + r.2))
            })
    };
    assert_eq!(count("GET /shop"), Some((2, 0)), "{rows:?}");
    assert_eq!(count("GET /shop.css"), Some((1, 0)), "{rows:?}");
    assert_eq!(count("GET /shop.js"), Some((1, 0)), "{rows:?}");
    assert_eq!(count("GET /pixel.png"), Some((1, 0)), "{rows:?}");
    assert_eq!(count("GET /api/items"), Some((2, 0)), "{rows:?}");
    assert_eq!(count("GET /hop"), Some((1, 0)), "{rows:?}");
    // A missing image and a 500 document fail their samples, not their transactions.
    assert_eq!(count("GET /nope.png"), Some((2, 2)), "{rows:?}");
    assert_eq!(count("GET /broken"), Some((1, 1)), "{rows:?}");
    assert_eq!(row(&summary, "Shop"), (1, 0), "{}", describe(&output));
    assert_eq!(row(&summary, "Again"), (1, 0), "{}", describe(&output));
    assert_eq!(row(&summary, "Broken"), (1, 0), "{}", describe(&output));

    // capture: false records the transactions only.
    let quiet = project(&dir, &site, SHOP, "{ flow: main, loops: 1 }");
    let config = std::fs::read_to_string(&quiet).unwrap().replace(
        "default: true,",
        "default: true, browser: { capture: false },",
    );
    std::fs::write(&quiet, config).unwrap();
    let output = run(&quiet, &[]);
    let quiet = self::summary(&output);
    assert!(request_rows(&quiet).is_empty(), "{}", describe(&output));
    assert_eq!(row(&quiet, "Shop"), (1, 0), "{}", describe(&output));
}

#[test]
fn a_returning_user_gets_cacheable_files_once() {
    if !browser_installed("a_returning_user_gets_cacheable_files_once") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-cache");
    let plan = project(
        &dir,
        &site,
        r#"  const page = await vu.page();
  await vu.transaction('Visit', async () => {
    await page.goto('/shop');
    await page.waitForFunction(() => document.title === 'items');
  });"#,
        "{ flow: main, loops: 2, newUserEachIteration: false }",
    );
    let output = run(&plan, &[]);
    let summary = summary(&output);
    let rows = request_rows(&summary);
    let samples: u64 = rows.iter().map(|r| r.1).sum();
    assert_eq!(samples as usize, site.requests().len(), "{rows:?}");
    let count = |name: &str| rows.iter().find(|r| r.0 == name).map(|r| r.1);
    assert_eq!(count("GET /shop"), Some(2), "{rows:?}");
    assert_eq!(count("GET /shop.css"), Some(1), "{rows:?}");
    assert_eq!(count("GET /pixel.png"), Some(1), "{rows:?}");
    assert_eq!(row(&summary, "Visit"), (2, 0), "{}", describe(&output));
}

#[test]
fn validation_shows_each_browser_request_with_its_exchange_and_phases() {
    if !browser_installed("validation_shows_each_browser_request_with_its_exchange_and_phases") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-validate-requests");
    let plan = project(&dir, &site, SHOP, "{ flow: main, loops: 1 }");
    let output = validate(&plan, &[]);
    let events = lines(&output);
    let samples: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] == "sample" && e["kind"] == "request")
        .collect();
    let transactions: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] == "sample" && e["kind"] == "transaction")
        .collect();
    let tx = |name: &str| {
        *transactions
            .iter()
            .find(|t| t["name"] == name)
            .unwrap_or_else(|| panic!("no transaction {name}: {}", describe(&output)))
    };
    let find = |name: &str, transaction: &str| {
        samples
            .iter()
            .find(|s| s["name"] == name && s["transaction"] == transaction)
            .copied()
            .unwrap_or_else(|| panic!("no {name} in {transaction}: {}", describe(&output)))
    };
    let mut skew = Vec::new();
    for sample in &samples {
        let transaction = sample["transaction"].as_str().expect("in a transaction");
        assert!(
            ["Shop", "Again", "Broken"].contains(&transaction),
            "{sample:#}"
        );
        assert!(sample["resourceType"].is_string(), "{sample:#}");
        assert!(sample["method"] == "GET", "{sample:#}");
        assert!(sample["startMs"].is_number() && sample["responseStats"].is_object());
        assert!(
            sample["url"]
                .as_str()
                .unwrap()
                .starts_with("http://127.0.0.1:")
        );
        assert!(
            sample["requestHeaders"]
                .as_str()
                .unwrap()
                .contains("User-Agent: ")
        );
        assert!(
            sample["responseHeaders"]
                .as_str()
                .unwrap()
                .starts_with("HTTP/1.1 ")
        );
        assert_eq!(sample["protocol"], "HTTP/1.1");
        // The phases add up to no more than the sample's time.
        let stats = &sample["responseStats"];
        let phases: f64 = [
            "dnsMs",
            "connectionMs",
            "sslMs",
            "gapMs",
            "waitMs",
            "receiveMs",
        ]
        .iter()
        .map(|k| stats[k].as_f64().unwrap_or(0.0))
        .sum();
        let ms = sample["ms"].as_f64().unwrap();
        assert!(phases <= ms + 0.01, "phases {phases} > {ms}: {sample:#}");
        // Within its transaction on bt's clock, give or take the clocks' skew.
        let start = sample["startMs"].as_f64().unwrap();
        let tx_start = tx(transaction)["startMs"].as_f64().unwrap();
        assert_eq!(sample["transactionStartMs"].as_f64().unwrap(), tx_start);
        skew.push(start - tx_start);
        assert!(
            start >= tx_start - 5.0,
            "starts {} ms before its transaction: {sample:#}",
            tx_start - start
        );
    }
    eprintln!(
        "request start minus transaction start, ms: min {:.3}, max {:.3}",
        skew.iter().cloned().fold(f64::INFINITY, f64::min),
        skew.iter().cloned().fold(f64::NEG_INFINITY, f64::max)
    );
    // A text body, an image, a redirect hop, a failed subresource and document.
    let css = find("GET /shop.css", "Shop");
    assert_eq!(css["responseBody"], "h1 { color: teal }");
    assert_eq!(css["resourceType"], "stylesheet");
    let image = find("GET /pixel.png", "Shop");
    assert_eq!(image["responseImage"]["mimeType"], "image/png");
    assert_eq!(image["responseImage"]["size"], PIXEL.len());
    assert!(image["responseImage"]["base64"].is_string());
    assert!(image["responseBody"].is_null());
    assert_eq!(find("GET /shop", "Shop")["resourceType"], "document");
    assert_eq!(find("GET /api/items", "Shop")["resourceType"], "fetch");
    assert_eq!(
        find("GET /api/items", "Shop")["responseBody"],
        "{\"title\":\"items\"}"
    );
    assert_eq!(find("GET /hop", "Again")["status"], 302);
    assert_eq!(find("GET /shop", "Again")["status"], 200);
    // Which request each is and what sent it: the redirect's hops apart, the stylesheet by
    // its document, the fetch by its script; the flow's navigation by nothing on the page.
    let document = find("GET /shop", "Shop");
    let url = document["url"].as_str().unwrap();
    assert!(document.get("initiator").is_none(), "{document:#}");
    assert_eq!(
        css["initiator"],
        serde_json::json!({"type": "parser", "url": url})
    );
    let fetch = find("GET /api/items", "Shop");
    assert_eq!(fetch["initiator"]["type"], "script", "{fetch:#}");
    assert!(
        fetch["initiator"]["url"]
            .as_str()
            .unwrap()
            .ends_with("/shop.js"),
        "{fetch:#}"
    );
    let (hop, landed) = (find("GET /hop", "Again"), find("GET /shop", "Again"));
    assert_eq!(landed["redirectedFrom"], hop["requestId"]);
    assert_eq!(
        landed["requestId"],
        format!("{}:1", hop["requestId"].as_str().unwrap())
    );
    let mut ids: Vec<&str> = samples
        .iter()
        .map(|s| s["requestId"].as_str().expect("a request id"))
        .collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), samples.len(), "{}", describe(&output));
    let missing = find("GET /nope.png", "Shop");
    assert_eq!(
        (missing["ok"].as_bool(), missing["status"].as_u64()),
        (Some(false), Some(404))
    );
    assert_eq!(find("GET /broken", "Broken")["ok"], false);
    assert_eq!(tx("Shop")["ok"], true);
    // Failed requests of the browser fail neither their transactions nor the validation.
    assert_eq!(tx("Broken")["ok"], true);
    assert!(output.status.success(), "{}", describe(&output));
    // The second visit's cacheable files came from the memory cache: no requests, so no
    // samples, in a validation as in a run.
    for name in ["GET /shop.css", "GET /shop.js", "GET /pixel.png"] {
        assert!(
            !samples
                .iter()
                .any(|s| s["name"] == name && s["transaction"] == "Again"),
            "{name}: {}",
            describe(&output)
        );
    }
    assert!(samples.iter().all(|s| s.get("cache").is_none()));
    let summary = summary(&output);
    let counted: u64 = request_rows(&summary).iter().map(|r| r.1).sum();
    assert_eq!(
        counted as usize,
        site.requests().len(),
        "{}",
        describe(&output)
    );
    assert_eq!(counted as usize, samples.len());
}

#[test]
fn a_revalidated_resource_is_a_304_sample_with_the_wire_headers() {
    if !browser_installed("a_revalidated_resource_is_a_304_sample_with_the_wire_headers") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-revalidate");
    let plan = project(
        &dir,
        &site,
        r#"  const page = await vu.page();
  await vu.transaction('First', () => page.goto('/fresh'));
  await vu.transaction('Second', () => page.goto('/fresh'));"#,
        "{ flow: main, loops: 1 }",
    );
    let output = validate(&plan, &[]);
    let events = lines(&output);
    let css: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] == "sample" && e["name"] == "GET /fresh.css")
        .collect();
    assert_eq!(css.len(), 2, "{}", describe(&output));
    let (first, second) = (css[0], css[1]);
    assert_eq!(first["transaction"], "First");
    assert_eq!(first["status"], 200);
    assert_eq!(first["responseBody"], "h1 { color: navy }");
    assert_eq!(second["transaction"], "Second");
    eprintln!("the 304 sample: {second:#}");
    // The exchange that went over the wire: the conditional request and the 304, with its
    // own headers, not the cached response Chromium completed it with.
    assert_eq!(second["status"], 304, "{second:#}");
    assert_eq!(second["ok"], true);
    assert!(second["error"].is_null());
    let response = second["responseHeaders"].as_str().unwrap();
    // The reason phrase as the server sent it (this one says `Status`).
    assert!(response.starts_with("HTTP/1.1 304 "), "{response}");
    assert!(
        response.contains("X-Wire: 304") && !response.contains("X-Wire: 200"),
        "{response}"
    );
    assert!(
        second["requestHeaders"]
            .as_str()
            .unwrap()
            .contains("If-None-Match: \"fresh-1\""),
        "{second:#}"
    );
    // No body went over the wire, and the cached one is not shown.
    assert!(second["responseBody"].is_null(), "{second:#}");
    assert!(
        second["responseBodyUnavailable"]
            .as_str()
            .unwrap()
            .contains("304 Not Modified"),
        "{second:#}"
    );
    let stats = &second["responseStats"];
    assert_eq!(stats["encodedBytes"], 0);
    assert_eq!(stats["decodedBytes"], 0);
    assert!(second["received"].as_u64().unwrap() > 0);
    assert!(second["ms"].as_f64().unwrap() > 0.0);

    // A run counts it as a successful sample, like the site saw it.
    let output = run(&plan, &[]);
    let rows = request_rows(&summary(&output));
    let css: Vec<_> = rows.iter().filter(|r| r.0 == "GET /fresh.css").collect();
    assert_eq!(
        css.iter()
            .map(|r| (r.1, r.2))
            .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1)),
        (2, 0),
        "{rows:?}"
    );
    let samples: u64 = rows.iter().map(|r| r.1).sum();
    // Both runs' requests: the validation's and the run's.
    assert_eq!(samples as usize * 2, site.requests().len(), "{rows:?}");
}

/// The rows of `table` of the latest run saved beside `plan`, read from the local results
/// store as Studio reads it; with the columns the store names.
fn stored(plan: &Path, table: &str) -> (Vec<String>, Vec<Vec<Value>>) {
    const PG_EPOCH_US: i64 = 946_684_800_000_000;
    let root = bt_results::directory(plan);
    let runs = bt_results::list(&root).unwrap();
    let run = runs.first().expect("a saved run");
    let start = run.started_ms().unwrap() * 1000 - PG_EPOCH_US - 60_000_000;
    let end = run.ended_ms().unwrap() * 1000 - PG_EPOCH_US + 60_000_000;
    let db = bt_local_db::Embedded::open(&root, "test-reader".into(), true).unwrap();
    let answer = db
        .admin(
            &format!("/runs/{}/query", run.id()),
            &serde_json::json!({"table": table, "start_us": start, "end_us": end}),
        )
        .unwrap();
    let columns = answer["columns"]
        .as_array()
        .map(|c| {
            c.iter()
                .map(|c| c.as_str().unwrap_or("").to_owned())
                .collect()
        })
        .unwrap_or_default();
    let rows = answer["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("{table}: {answer}"))
        .iter()
        .map(|row| row.as_array().unwrap().clone())
        .collect();
    (columns, rows)
}

/// A step that times out, in a run: one failed transaction, an error row with the message
/// and the page's URL, and the page's screenshot, which the error row names by the SHA-256
/// of its base64 text. The screenshot is no part of the transaction's duration.
#[test]
fn a_failed_step_stores_its_error_and_a_screenshot_of_the_page() {
    if !browser_installed("a_failed_step_stores_its_error_and_a_screenshot_of_the_page") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-error-screenshot");
    let body = r#"  const page = await vu.page();
  await vu.transaction('Home', async () => {
    await page.goto('/');
    await page.click('#missing', { timeout: 1000 });
  });"#;
    let plan = project(&dir, &site, body, "{ flow: main, loops: 1 }");
    let output = bt()
        .arg("run")
        .arg(&plan)
        .args(["--test", "load", "--format", "json"])
        .output()
        .unwrap();
    assert_eq!(
        row(&summary(&output), "Home"),
        (1, 1),
        "{}",
        describe(&output)
    );
    let (columns, errors) = stored(&plan, "requests_error");
    assert_eq!(errors.len(), 1, "{columns:?} {errors:#?}");
    let error = &errors[0];
    eprintln!("requests_error {columns:?}");
    eprintln!("requests_error {}", Value::Array(error.clone()));
    assert_eq!(error[4], "Home");
    let reason = error[5].as_str().unwrap();
    assert!(reason.contains("Timeout 1000ms exceeded"), "{reason}");
    assert_eq!(
        error[9].as_str(),
        Some(format!("{}/", site.base_url()).as_str())
    );
    let message = error[11].as_str().unwrap();
    assert!(
        message.starts_with(reason) && message.contains("#missing"),
        "{message}"
    );
    assert!(!message.contains('\u{1b}'), "{message:?}");
    let hash = error[14].as_str().unwrap();
    let (columns, shots) = stored(&plan, "browser_screenshots");
    assert_eq!(shots.len(), 1, "{columns:?}");
    let shot = &shots[0];
    let at = |name: &str| columns.iter().position(|c| c == name).unwrap();
    let data = shot[at("data")].as_str().unwrap();
    assert_eq!(shot[at("screenshot_hash")], hash);
    assert_eq!(shot[at("mime_type")], "image/webp");
    use sha2::Digest;
    let digest: String = sha2::Sha256::digest(data.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(digest, hash);
    eprintln!(
        "browser_screenshots {columns:?}: hash {hash}, {} base64 bytes",
        data.len()
    );
    // What Studio's error list reads of it: the transaction, its message and its screenshot.
    let root = bt_results::directory(&plan);
    let id = bt_results::list(&root).unwrap()[0].id().to_owned();
    let listed = bt_results::window_errors(&root, &id, [0.0, 3600.0], &[]).unwrap();
    assert_eq!(listed.len(), 1, "{listed:#?}");
    let listed = &listed[0];
    assert_eq!(
        (&listed["kind"], &listed["name"], &listed["ms"]),
        (
            &Value::from("transaction"),
            &Value::from("Home"),
            &Value::Null
        ),
        "{listed:#}"
    );
    assert_eq!(listed["error"], message);
    assert_eq!(listed["errorType"], "Timeout", "{listed:#}");
    assert_eq!(listed["screenshotHash"], hash);
    let shown = bt_results::screenshot(&root, &id, hash, listed["atUs"].as_i64().unwrap())
        .unwrap()
        .expect("the screenshot");
    assert_eq!(
        (shown["mimeType"].as_str(), shown["base64"].as_str()),
        (Some("image/webp"), Some(data))
    );
    let mut agent =
        bt_agent::Server::new(&dir, PathBuf::from(env!("CARGO_BIN_EXE_bt")), false).unwrap();
    agent
        .call("plan_open", &serde_json::json!({"path":"."}))
        .unwrap();
    let errors = agent
        .call("result_errors", &serde_json::json!({"id":id}))
        .unwrap();
    let reference = &errors["latest"][0]["result_screenshot"];
    assert_eq!(reference["hash"], hash);
    assert!(!errors.to_string().contains(data));
    let image = agent.call("result_screenshot", reference).unwrap();
    assert_eq!(image["type"], "image");
    assert_eq!(image["mimeType"], "image/webp");
    assert_eq!(image["data"].as_str(), Some(data));
    use base64::Engine;
    let image = base64::engine::general_purpose::STANDARD
        .decode(data)
        .unwrap();
    assert_eq!(webp_size(&image), (1280, 720));
    // The transaction's own row: failed, about the one-second step, the screenshot after it.
    let (columns, transactions) = stored(&plan, "transactions");
    let home: Vec<_> = transactions
        .iter()
        .filter(|r| r.contains(&Value::from("Home")))
        .collect();
    assert_eq!(home.len(), 1, "{columns:?} {transactions:#?}");
    let ms = home[0][columns.iter().position(|c| c == "response_time").unwrap()]
        .as_i64()
        .unwrap();
    assert!((1000..3000).contains(&ms), "{ms} ms");
}

/// With `screenshots.onError: false` the error row stays, naming no screenshot.
#[test]
fn screenshots_on_error_false_stores_the_error_without_one() {
    if !browser_installed("screenshots_on_error_false_stores_the_error_without_one") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-error-no-screenshot");
    let body = r#"  const page = await vu.page();
  await vu.transaction('Home', async () => {
    await page.goto('/');
    await page.click('#missing', { timeout: 500 });
  });"#;
    let plan = project(&dir, &site, body, "{ flow: main, loops: 1 }");
    let config = std::fs::read_to_string(&plan).unwrap().replace(
        "default: true,",
        "default: true, browser: { screenshots: { onError: false } },",
    );
    std::fs::write(&plan, config).unwrap();
    let output = bt()
        .arg("run")
        .arg(&plan)
        .args(["--test", "load", "--format", "json"])
        .output()
        .unwrap();
    assert_eq!(
        row(&summary(&output), "Home"),
        (1, 1),
        "{}",
        describe(&output)
    );
    let (_, errors) = stored(&plan, "requests_error");
    assert_eq!(errors.len(), 1, "{errors:#?}");
    assert_eq!(errors[0][14], "null");
    assert!(stored(&plan, "browser_screenshots").1.is_empty());
}

/// Width and height of a WebP from its extended header (`VP8X`, which Chromium writes),
/// after checking that the RIFF container is whole.
fn webp_size(bytes: &[u8]) -> (u32, u32) {
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(&bytes[8..16], b"WEBPVP8X", "the extended header");
    let riff = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    assert_eq!(riff + 8, bytes.len(), "the container's length");
    let le = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], 0]) + 1;
    (le(24), le(27))
}

/// Width and height of a JPEG from its start of frame, after checking it starts and ends as
/// one does.
fn jpeg_size(bytes: &[u8]) -> (u32, u32) {
    assert!(bytes.starts_with(&[0xff, 0xd8]) && bytes.ends_with(&[0xff, 0xd9]));
    let mut at = 2;
    loop {
        assert_eq!(bytes[at], 0xff);
        let marker = bytes[at + 1];
        let length = usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]));
        if (0xc0..=0xcf).contains(&marker) && ![0xc4, 0xc8, 0xcc].contains(&marker) {
            let be = |i: usize| u32::from(u16::from_be_bytes([bytes[i], bytes[i + 1]]));
            return (be(at + 7), be(at + 5));
        }
        at += 2 + length;
    }
}

/// In a validation run each transaction that used the browser carries a JPEG of the page,
/// of the viewport's size, taken after its end; one that did not carries none.
#[test]
fn validation_events_carry_a_screenshot_of_each_browser_transaction() {
    if !browser_installed("validation_events_carry_a_screenshot_of_each_browser_transaction") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-validate-screenshots");
    // `Busy` keeps the page's main thread busy for 1.5 s as it ends, so its screenshot waits
    // for it; the custom sample measures the transaction with its screenshot.
    let body = r#"  const page = await vu.page();
  await vu.transaction('Home', async () => {
    await vu.transaction('Open', () => page.goto('/'));
    await page.getByRole('heading', { name: 'Home' }).waitFor();
  });
  const started = Date.now();
  await vu.transaction('Busy', async () => {
    await page.evaluate(() => { setTimeout(() => { const end = Date.now() + 1500; while (Date.now() < end) {} }, 50); });
    await page.waitForTimeout(200);
  });
  vu.sample('Busy with its screenshot', Date.now() - started);
  await vu.transaction('Idle', () => vu.sleep('10ms'));"#;
    let plan = project(&dir, &site, body, "{ flow: main, loops: 1 }");
    let output = validate(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let events = lines(&output);
    let sample = |name: &str| {
        events
            .iter()
            .find(|e| e["type"] == "sample" && e["name"] == name)
            .unwrap_or_else(|| panic!("no {name}: {}", describe(&output)))
    };
    use base64::Engine;
    for name in ["Home", "Open", "Busy"] {
        let event = sample(name);
        let shot = &event["screenshot"];
        assert_eq!(shot["mimeType"], "image/jpeg", "{name}: {event:#}");
        assert_eq!(
            (shot["width"].as_u64(), shot["height"].as_u64()),
            (Some(1280), Some(720))
        );
        let image = base64::engine::general_purpose::STANDARD
            .decode(shot["base64"].as_str().unwrap())
            .unwrap();
        assert_eq!(shot["size"].as_u64(), Some(image.len() as u64));
        assert_eq!(jpeg_size(&image), (1280, 720));
        let mut printed = event.clone();
        printed["screenshot"]["base64"] =
            format!("<{} base64 bytes>", shot["base64"].as_str().unwrap().len()).into();
        eprintln!("{name}: {printed}");
    }
    assert!(
        sample("Idle").get("screenshot").is_none(),
        "{:#}",
        sample("Idle")
    );
    let busy = sample("Busy")["ms"].as_f64().unwrap();
    let with_screenshot = sample("Busy with its screenshot")["ms"].as_f64().unwrap();
    eprintln!("Busy {busy} ms, with its screenshot {with_screenshot} ms");
    assert!((200.0..1000.0).contains(&busy), "Busy took {busy} ms");
    assert!(
        with_screenshot >= 1200.0,
        "the screenshot did not wait: {with_screenshot} ms"
    );
}

/// A browser flow fails only by what it throws: a page whose subresources fail passes its
/// transaction and the validation, its failed requests shown with their true status; a locator
/// that finds nothing fails its transaction, with a screenshot.
#[test]
fn a_browser_flow_fails_on_its_checks_not_on_failed_requests() {
    if !browser_installed("a_browser_flow_fails_on_its_checks_not_on_failed_requests") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-validate-failed-requests");
    let open = r#"  const page = await vu.page();
  await vu.transaction('Open', async () => {
    await page.goto('/flaky', { waitUntil: 'load' });
    await page.getByRole('heading', { name: 'Flaky' }).waitFor();
  });"#;
    let plan = project(&dir, &site, open, "{ flow: main, loops: 1 }");
    let output = validate(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let events = lines(&output);
    let sample = |events: &[Value], name: &str| {
        events
            .iter()
            .find(|e| e["type"] == "sample" && e["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("no {name}: {}", describe(&output)))
    };
    let failed = sample(&events, "GET /server-error.png");
    assert_eq!(
        (failed["ok"].as_bool(), failed["status"].as_u64()),
        (Some(false), Some(500))
    );
    assert_eq!(failed["transaction"], "Open");
    let refused = sample(&events, "GET 127.0.0.1:9/refused.png");
    assert_eq!(refused["ok"], false, "{refused:#}");
    assert!(
        refused["error"]
            .as_str()
            .unwrap_or("")
            .starts_with("net::ERR_"),
        "{refused:#}"
    );
    // The aborted fetch is no failure: no sample, or (when its answer beat the abort) a
    // successful one.
    assert!(
        events
            .iter()
            .filter(|e| e["name"] == "GET /api/items")
            .all(|e| e["ok"] == true),
        "{}",
        describe(&output)
    );
    assert_eq!(sample(&events, "Open")["ok"], true);
    let summary = summary(&output);
    assert_eq!(summary["errors"], summary["browserErrors"], "{summary:#}");
    assert_eq!(summary["scriptErrors"], 0);

    // A check the page does not pass fails its transaction and the validation.
    let missing = format!(
        "{open}\n  await vu.transaction('Missing', () => page.locator('#nowhere').click({{ timeout: 500 }}));"
    );
    let plan = project(&dir, &site, &missing, "{ flow: main, loops: 1 }");
    let output = validate(&plan, &[]);
    assert!(!output.status.success(), "{}", describe(&output));
    let events = lines(&output);
    assert_eq!(sample(&events, "Open")["ok"], true);
    let event = sample(&events, "Missing");
    assert_eq!(event["ok"], false);
    assert!(
        event["error"].as_str().unwrap_or("").contains("#nowhere"),
        "{event:#}"
    );
    assert_eq!(event["screenshot"]["mimeType"], "image/jpeg", "{event:#}");
}

#[test]
fn browser_error_rules_can_be_registered_and_removed_individually() {
    if !browser_installed("allowed_browser_errors") {
        return;
    }
    let site = HttpServer::start(|request| {
        if request.target == "/" {
            html("<h1>Home</h1>")
        } else {
            if request.header("x-slow").is_some() {
                std::thread::sleep(Duration::from_millis(800));
            }
            Response::ok("refresh").status(if request.header("x-fail").is_some() {
                500
            } else {
                401
            })
        }
    });
    let dir = TestDir::new("browser-allowed-errors");
    let body = r#"  const page = await vu.page();
  await page.goto('/');
  const url = page.url() + 'auth/refresh?v=4.7';
  const refresh = (url, method, headers = {}) => page.evaluate(async opts => {
    await (await fetch(opts.url, {method: opts.method, headers: opts.headers})).text();
  }, {url, method, headers});
  const rule = {method: 'POST', url, status: 401};
  const other = {method: 'POST', url, status: 500};
  if (!vu.allowedBrowserErrors.add(rule) || vu.allowedBrowserErrors.add({...rule})) throw Error('duplicate');
  await vu.transaction('Homepage', async () => {
    await refresh(url, 'POST');
    await refresh(url, 'GET');
    await refresh(url + '0', 'POST');
    await refresh(url, 'POST', {'x-fail': 'yes'});
  });
  const any401 = {url, status: 401};
  vu.allowedBrowserErrors.add(any401);
  await vu.transaction('Any method', async () => {
    await refresh(url, 'POST');
    await refresh(url, 'GET');
    await refresh(url, 'GET', {'x-fail': 'yes'});
  });
  vu.allowedBrowserErrors.remove(any401);
  vu.allowedBrowserErrors.add(other);
  await vu.transaction('Pending', async () => {
    const started = page.waitForRequest(url);
    const pending = refresh(url, 'POST', {'x-slow': 'yes'});
    await started;
    await page.waitForTimeout(100);
    if (!vu.allowedBrowserErrors.remove({...rule}) || vu.allowedBrowserErrors.remove(rule)) throw Error('remove');
    await pending;
  });
  await vu.transaction('Login', async () => {
    await refresh(url, 'POST');
    await refresh(url, 'POST', {'x-fail': 'yes'});
  });"#;
    let plan = project(&dir, &site, body, "{ flow: main, loops: 1 }");
    let output = validate(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let samples: Vec<_> = lines(&output)
        .into_iter()
        .filter(|e| {
            e["type"] == "sample"
                && e["name"]
                    .as_str()
                    .is_some_and(|n| n.ends_with("/auth/refresh"))
        })
        .collect();
    assert_eq!(samples.len(), 10, "{}", describe(&output));
    for sample in &samples {
        let source = &sample["ruleSource"];
        assert_eq!(source[0], "@ts", "{sample}");
        assert_eq!(source[1], "flows/main.ts");
        let text = std::fs::read_to_string(dir.join("flows/main.ts")).unwrap();
        let byte = |i: usize| source[i].as_str().unwrap().parse::<usize>().unwrap();
        let call = &text[byte(2)..byte(3)];
        assert!(
            call.starts_with(&format!(
                "vu.transaction('{}'",
                sample["transaction"].as_str().unwrap()
            )),
            "{call}"
        );
    }
    let successes: Vec<_> = samples.iter().filter(|e| e["ok"] == true).collect();
    assert_eq!(successes.len(), 5, "{samples:#?}");
    for (transaction, status, method) in [
        ("Homepage", 401, "POST"),
        ("Any method", 401, "GET"),
        ("Any method", 401, "POST"),
        ("Pending", 401, "POST"),
        ("Login", 500, "POST"),
    ] {
        assert!(
            successes.iter().any(|e| e["transaction"] == transaction
                && e["status"] == status
                && e["method"] == method
                && e["url"].as_str().unwrap().ends_with("?v=4.7")
                && e["error"].is_null()),
            "{samples:#?}"
        );
    }
}

#[test]
fn allowed_browser_network_errors_match_the_url_and_chromium_code() {
    if !browser_installed("allowed_browser_network_errors") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-allowed-network-errors");
    let body = r#"  const page = await vu.page();
  await page.goto('/');
  const url = page.url() + 'licensing';
  const rule = {url, networkError: 'net::ERR_CONNECTION_RESET'};
  await page.route('**/licensing*', route => route.abort(
    route.request().method() === 'GET' ? 'connectionrefused' : 'connectionreset'));
  const fetchFailed = (target, method) => page.evaluate(async opts => {
    try { await fetch(opts.target, {method: opts.method}); } catch { return; }
    throw Error('expected a rejected fetch');
  }, {target, method});
  vu.allowedBrowserErrors.add(rule);
  await vu.transaction('Allowed', () => fetchFailed(url, 'POST'));
  await vu.transaction('Wrong code', () => fetchFailed(url, 'GET'));
  await vu.transaction('Wrong URL', () => fetchFailed(url + '?other', 'POST'));
  vu.allowedBrowserErrors.add({url});
  await vu.transaction('Any network error', () => fetchFailed(url, 'GET'));
  await vu.transaction('Other URL', () => fetchFailed(url + '?other', 'GET'));
  vu.allowedBrowserErrors.remove({url});
  await vu.transaction('Specific rule survives', () => fetchFailed(url, 'POST'));
  vu.allowedBrowserErrors.remove(rule);
  await vu.transaction('Removed', () => fetchFailed(url, 'POST'));
  await page.unroute('**/licensing*');
  await page.route('**/licensing', route => route.fulfill({status: 503, body: 'unavailable'}));
  vu.allowedBrowserErrors.add({url});
  await vu.transaction('Any HTTP error', () => page.goto(url));
  vu.allowedBrowserErrors.remove({url});
  await vu.transaction('HTTP error again', () => page.goto(url));"#;
    let plan = project(&dir, &site, body, "{ flow: main, loops: 1 }");
    let output = validate(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let events = lines(&output);
    for (name, ok) in [
        ("Allowed", true),
        ("Wrong code", false),
        ("Wrong URL", false),
        ("Any network error", true),
        ("Other URL", false),
        ("Specific rule survives", true),
        ("Any HTTP error", true),
        ("HTTP error again", false),
        ("Removed", false),
    ] {
        let sample = events
            .iter()
            .find(|e| {
                e["transaction"] == name
                    && e["name"]
                        .as_str()
                        .is_some_and(|s| s.ends_with("/licensing"))
            })
            .unwrap_or_else(|| panic!("{}", describe(&output)));
        assert_eq!(sample["ok"], ok, "{sample}");
    }
}

#[test]
fn allowed_browser_errors_take_host_patterns_and_url_globs() {
    if !browser_installed("allowed_browser_errors_take_host_patterns_and_url_globs") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-allowed-error-patterns");
    let body = r#"  const page = await vu.page();
  await page.goto('/');
  const origin = new URL(page.url());
  await page.route('**/api/**', route => route.fulfill({status: 503, body: 'unavailable'}));
  const get = path => page.evaluate(async p => { await (await fetch(p)).text(); }, path);
  for (const bad of ['ws://x.example/', 'a b', 'https://x.example/#f', 'x.example/a{b}', '']) {
    let error;
    try { vu.allowedBrowserErrors.add({url: bad}); } catch (e) { error = e; }
    if (!(error instanceof TypeError)) throw Error('accepted ' + JSON.stringify(bad));
  }
  const path = {url: origin.host + '/api/v1/**', status: 503};
  if (!vu.allowedBrowserErrors.add(path) || vu.allowedBrowserErrors.add({...path})) throw Error('duplicate');
  await vu.transaction('Path glob', () => get('/api/v1/items?id=7'));
  await vu.transaction('Outside the glob', () => get('/api/v2/items'));
  if (!vu.allowedBrowserErrors.remove({...path})) throw Error('remove');
  await vu.transaction('Glob removed', () => get('/api/v1/items?id=8'));
  const domain = {url: origin.hostname};
  vu.allowedBrowserErrors.add(domain);
  await vu.transaction('Domain', () => get('/api/v2/items'));
  vu.allowedBrowserErrors.remove(domain);
  const query = {url: '**/items?**', method: 'GET', status: 503};
  vu.allowedBrowserErrors.add(query);
  await vu.transaction('Any host with a query', () => get('/api/v3/items?x=1'));
  await vu.transaction('Without the query', () => get('/api/v3/items'));
  vu.allowedBrowserErrors.remove(query);
  vu.allowedBrowserErrors.add({url: origin.origin + '/api/v4/items'});
  await vu.transaction('Exact URL', () => get('/api/v4/items'));
  await vu.transaction('Exact URL with a query', () => get('/api/v4/items?y=2'));"#;
    let plan = project(&dir, &site, body, "{ flow: main, loops: 1 }");
    let output = validate(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let events = lines(&output);
    for (name, ok) in [
        ("Path glob", true),
        ("Outside the glob", false),
        ("Glob removed", false),
        ("Domain", true),
        ("Any host with a query", true),
        ("Without the query", false),
        ("Exact URL", true),
        ("Exact URL with a query", false),
    ] {
        let sample = events
            .iter()
            .find(|e| {
                e["type"] == "sample"
                    && e["transaction"] == name
                    && e["url"].as_str().is_some_and(|u| u.contains("/api/"))
            })
            .unwrap_or_else(|| panic!("no {name}: {}", describe(&output)));
        assert_eq!(sample["ok"], ok, "{name}: {sample}");
        assert_eq!(sample["status"], 503, "{sample}");
    }
}

#[test]
fn a_validation_with_a_viewport_sizes_the_page_and_its_screenshots() {
    if !browser_installed("a_validation_with_a_viewport_sizes_the_page_and_its_screenshots") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-validate-viewport");
    let body = r#"  const page = await vu.page();
  await vu.transaction('Home', () => page.goto('/'));
  const [width, height] = await page.evaluate(() => [innerWidth, innerHeight]);
  vu.sample('width', width);
  vu.sample('height', height);"#;
    let plan = project(&dir, &site, body, "{ flow: main, loops: 1 }");
    let output = validate(&plan, &["--viewport", "390x844"]);
    assert!(output.status.success(), "{}", describe(&output));
    let events = lines(&output);
    let sample = |name: &str| {
        events
            .iter()
            .find(|e| e["type"] == "sample" && e["name"] == name)
            .unwrap_or_else(|| panic!("no {name}: {}", describe(&output)))
    };
    assert_eq!(sample("width")["ms"].as_f64(), Some(390.0));
    assert_eq!(sample("height")["ms"].as_f64(), Some(844.0));
    let shot = &sample("Home")["screenshot"];
    assert_eq!(
        (shot["width"].as_u64(), shot["height"].as_u64()),
        (Some(390), Some(844)),
        "{shot:#}"
    );
}

/// Runs the command with control stdin and streams its JSON events.
fn controlled(
    command: &str,
    plan: &Path,
) -> (std::process::Child, std::sync::mpsc::Receiver<Value>) {
    let mut process = bt();
    process
        .arg(command)
        .arg(plan)
        .args(["--control", "--format", "json"]);
    if command == "run" {
        process.args(["--test", "load", "--no-db"]);
    }
    let mut child = process
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(std::fs::File::create(plan.with_file_name("stderr.txt")).unwrap())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(stdout)
            .lines()
            .map_while(Result::ok)
        {
            if let Ok(event) = serde_json::from_str::<Value>(&line)
                && tx.send(event).is_err()
            {
                return;
            }
        }
    });
    (child, rx)
}

/// The events up to the first one that `until` takes, which is the last; panics after `wait`.
fn events_until(
    events: &std::sync::mpsc::Receiver<Value>,
    wait: Duration,
    until: impl Fn(&Value) -> bool,
) -> Vec<Value> {
    let deadline = Instant::now() + wait;
    let mut seen = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match events.recv_timeout(left) {
            Ok(event) => {
                let last = until(&event);
                seen.push(event);
                if last {
                    return seen;
                }
            }
            Err(_) => panic!("not within {wait:?}: {seen:#?}"),
        }
    }
}

fn control(child: &mut std::process::Child, line: &str) {
    let stdin = child.stdin.as_mut().unwrap();
    stdin.write_all(format!("{line}\n").as_bytes()).unwrap();
    stdin.flush().unwrap();
}

/// A protocol validation with `--control` takes `pause` and `resume`: it says so, says where
/// the flow holds (before its next transaction), and completes after the resume.
#[test]
fn a_validation_pauses_and_resumes_on_its_control_lines() {
    let site = site();
    let dir = TestDir::new("validate-pause");
    let plan = project(
        &dir,
        &site,
        r#"  await vu.transaction('A', async () => { await vu.get('/'); });
  await vu.transaction('B', async () => { await vu.get('/'); });"#,
        "{ flow: main, loops: 1 }",
    );
    let (mut child, events) = controlled("validate", &plan);
    control(&mut child, "pause");
    let seen = events_until(&events, Duration::from_secs(30), |e| e["type"] == "held");
    assert!(seen.iter().any(|e| e["type"] == "paused"), "{seen:#?}");
    let held = seen.last().unwrap();
    assert_eq!(held["at"], "transaction", "{held}");
    assert_eq!(held["name"], "A", "{held}");
    assert_eq!(held["flowName"], "main", "{held}");
    // Held: nothing more comes while paused.
    std::thread::sleep(Duration::from_millis(500));
    assert!(events.try_recv().is_err(), "the flow went on while paused");
    control(&mut child, "resume");
    let rest = events_until(&events, Duration::from_secs(30), |e| e["type"] == "summary");
    assert_eq!(rest[0]["type"], "resumed", "{rest:#?}");
    let names: Vec<_> = rest
        .iter()
        .filter(|e| e["type"] == "sample" && e["kind"] == "transaction")
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["A", "B"]);
    assert!(child.wait().unwrap().success());
}

#[test]
fn a_load_run_resumes_and_stops_while_paused_on_its_control_lines() {
    let dir = TestDir::new("run-pause");
    let plan = project(
        &dir,
        &site(),
        "  await vu.sleep('1s');",
        "{ flow: main, stages: [{ users: 0, hold: '30s' }, { users: 1 }] }",
    );
    let (mut child, events) = controlled("run", &plan);
    for (command, acknowledgement) in [
        ("pause", "paused"),
        ("resume", "resumed"),
        ("pause", "paused"),
    ] {
        control(&mut child, command);
        events_until(&events, Duration::from_secs(10), |e| {
            e["type"] == acknowledgement
        });
    }
    control(&mut child, "stop");
    events_until(&events, Duration::from_secs(10), |e| e["type"] == "summary");
    assert!(child.wait().unwrap().success());
}

#[test]
fn independent_processes_control_only_the_selected_run_and_discard_stale_registrations() {
    let dir = TestDir::new("run-control");
    let registry = dir.join("discovery");
    let plan = project(&dir, &site(), "  await vu.sleep('1s');", "{ flow: main }");
    let start = |stdout: Stdio| {
        bt().arg("run")
            .arg(&plan)
            .args(["--test", "load", "--no-db", "--events"])
            .env("BT_RUN_CONTROL_DIR", &registry)
            .stdin(Stdio::null())
            .stdout(stdout)
            .spawn()
            .unwrap()
    };
    let first = start(Stdio::piped());
    let mut other = start(Stdio::null());
    let command = |args: &[&str]| {
        let output = bt()
            .args(["control", "--format", "json"])
            .args(args)
            .env("BT_RUN_CONTROL_DIR", &registry)
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", describe(&output));
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    let runs = loop {
        let runs = command(&["list"]);
        if runs.as_array().unwrap().len() == 2 {
            break runs;
        }
        assert!(Instant::now() < deadline, "{runs}");
        std::thread::sleep(Duration::from_millis(50));
    };
    let id_for = |pid| {
        runs.as_array()
            .unwrap()
            .iter()
            .find(|r| r["pid"].as_u64() == Some(pid))
            .unwrap()["id"]
            .as_str()
            .unwrap()
    };
    let id = id_for(first.id() as u64);
    let other_id = id_for(other.id() as u64);
    // A client that connects and sends nothing does not hold up the run's controller.
    let record: Value =
        serde_json::from_slice(&std::fs::read(registry.join(format!("bt-run-{id}.json"))).unwrap())
            .unwrap();
    let port = record["port"].as_u64().unwrap() as u16;
    let _silent = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let asked = Instant::now();
    assert_eq!(command(&["pause", id])["state"], "paused");
    assert!(
        asked.elapsed() < Duration::from_secs(1),
        "{:?}",
        asked.elapsed()
    );
    assert_eq!(command(&["pause", id])["state"], "paused");
    assert_eq!(command(&["status", other_id])["state"], "running");
    assert_eq!(command(&["resume", id])["state"], "running");
    assert_eq!(command(&["pause", id])["state"], "paused");
    assert_eq!(command(&["stop", id])["state"], "stopping");
    let output = first.wait_with_output().unwrap();
    assert!(output.status.success());
    let states: Vec<_> = lines(&output)
        .iter()
        .filter_map(|event| match event["type"].as_str()? {
            state @ ("paused" | "resumed" | "stopping") => Some(state.to_owned()),
            _ => None,
        })
        .collect();
    assert_eq!(states, ["paused", "resumed", "paused", "stopping"]);
    other.kill().unwrap();
    other.wait().unwrap();
    assert_eq!(command(&["list"]), serde_json::json!([]));
    assert_eq!(registry.read_dir().unwrap().count(), 0);
}

/// A headed or headless validation paused between two browser transactions resumes and
/// completes; the time paused is no part of a transaction. The page-load marks of a
/// navigation come in order, inside its transaction.
#[test]
fn a_browser_validation_pauses_between_transactions_and_marks_its_page_loads() {
    if !browser_installed(
        "a_browser_validation_pauses_between_transactions_and_marks_its_page_loads",
    ) {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-validate-pause");
    let plan = project(
        &dir,
        &site,
        r#"  const page = await vu.page();
  await vu.transaction('Shop', () => page.goto('/shop'));
  await vu.transaction('Home', () => page.goto('/'));"#,
        "{ flow: main, loops: 1 }",
    );
    let (mut child, events) = controlled("validate", &plan);
    let before = events_until(&events, Duration::from_secs(60), |e| {
        e["type"] == "sample" && e["name"] == "Shop"
    });
    control(&mut child, "pause");
    let held = events_until(&events, Duration::from_secs(10), |e| e["type"] == "held");
    eprintln!("held: {}", held.last().unwrap());
    let paused = Instant::now();
    std::thread::sleep(Duration::from_millis(1500));
    let during: Vec<Value> = events.try_iter().collect();
    assert!(
        !during.iter().any(|e| e["name"] == "Home"),
        "Home ran while paused: {during:#?}"
    );
    control(&mut child, "resume");
    let mut rest = during;
    rest.extend(events_until(&events, Duration::from_secs(60), |e| {
        e["type"] == "summary"
    }));
    assert!(paused.elapsed() >= Duration::from_millis(1500));
    // The shop's missing image fails its request only: the validation passes.
    let status = child.wait().unwrap();
    let log = std::fs::read_to_string(plan.with_file_name("stderr.txt")).unwrap_or_default();
    assert_eq!(status.code(), Some(0), "{log}");
    let all: Vec<&Value> = before.iter().chain(&held).chain(&rest).collect();
    let tx = |name: &str| {
        *all.iter()
            .find(|e| e["type"] == "sample" && e["kind"] == "transaction" && e["name"] == name)
            .unwrap_or_else(|| panic!("no {name}: {all:#?}"))
    };
    let home = tx("Home")["ms"].as_f64().unwrap();
    assert!(home < 1500.0, "the pause counted in Home: {home} ms");
    let shop = tx("Shop");
    let marks: Vec<&&Value> = all
        .iter()
        .filter(|e| e["type"] == "browserMark" && e["transactionId"] == shop["transactionId"])
        .collect();
    eprintln!("Shop {shop:#}\nmarks {marks:#?}");
    let at = |name: &str| {
        marks
            .iter()
            .find(|m| m["name"] == name)
            .unwrap_or_else(|| panic!("no {name} mark: {marks:#?}"))["startMs"]
            .as_f64()
            .unwrap()
    };
    let (start, ms) = (
        shop["startMs"].as_f64().unwrap(),
        shop["ms"].as_f64().unwrap(),
    );
    let (ready, load) = (at("domContentLoaded"), at("load"));
    assert!(ready <= load, "{ready} > {load}");
    assert!(
        ready >= start - 5.0 && load <= start + ms + 5.0,
        "{ready} {load} outside {start} + {ms}"
    );
}

/// `--filmstrip` shows each frame a page presented that differs from the one before, once per
/// 100 ms at most, on the clock of the samples, in the transaction open then: across a
/// navigation to another site and in a popup too. A page's frames start at its first
/// navigation, or when something is drawn into it before one: none while it is still the empty
/// page it was opened with. Without it there are none.
#[test]
fn a_validation_with_a_filmstrip_shows_the_frames_its_pages_presented() {
    if !browser_installed("a_validation_with_a_filmstrip_shows_the_frames_its_pages_presented") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-validate-filmstrip");
    // Another site than the page's (`127.0.0.1`): Chromium renders it in another process.
    let other = site.base_url().replace("127.0.0.1", "localhost");
    let body = format!(
        r#"  let page;
  await vu.transaction('Before', async () => {{
    page = await vu.page();
    await page.waitForTimeout(300);
  }});
  // Drawn into the empty page without a navigation: shown.
  await vu.transaction('Drawn', async () => {{
    await page.evaluate(() => {{ document.body.innerHTML = '<h1 style="font-size:80px;color:#c00">Drawn</h1>'; }});
    await page.waitForTimeout(300);
  }});
  await vu.transaction('Animate', async () => {{
    await page.goto('/film');
    await page.getByRole('heading', {{ name: '6' }}).waitFor();
    await page.waitForTimeout(300);
  }});
  await vu.transaction('Other site', async () => {{
    await page.goto('{other}/still');
    await page.waitForTimeout(200);
  }});
  await vu.transaction('Popup', async () => {{
    const [popup] = await Promise.all([page.waitForEvent('popup'), page.evaluate(() => window.open('/film'))]);
    await popup.getByRole('heading', {{ name: '6' }}).waitFor();
    await popup.waitForTimeout(200);
    await popup.close();
  }});
  // Two changes a few frames apart, and the flow ends: the second, held back as it came
  // within 100 ms of the first, still shows.
  await vu.transaction('Last', async () => {{
    await page.goto('/');
    await page.waitForTimeout(200);
    await page.evaluate(() => new Promise(done => {{
      const paint = (colour, then) => requestAnimationFrame(() => {{
        document.body.style.background = colour;
        requestAnimationFrame(() => requestAnimationFrame(then));
      }});
      paint('red', () => paint('black', done));
    }}));
  }});"#
    );
    let plan = project(&dir, &site, &body, "{ flow: main, loops: 1 }");
    let output = validate(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    assert!(
        !lines(&output).iter().any(|e| e["type"] == "filmstripFrame"),
        "frames without --filmstrip"
    );

    let output = validate(&plan, &["--filmstrip"]);
    assert!(output.status.success(), "{}", describe(&output));
    let events = lines(&output);
    let frames: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] == "filmstripFrame")
        .collect();
    let tx = |name: &str| {
        events
            .iter()
            .find(|e| e["type"] == "sample" && e["kind"] == "transaction" && e["name"] == name)
            .unwrap_or_else(|| panic!("no {name}: {}", describe(&output)))
    };
    use base64::Engine;
    let mut images = std::collections::HashSet::new();
    for frame in &frames {
        let image = base64::engine::general_purpose::STANDARD
            .decode(frame["image"].as_str().expect("an image"))
            .unwrap();
        let (width, height) = jpeg_size(&image);
        assert!(
            width <= 480 && height <= 480 && width > 0,
            "{width}x{height}"
        );
        assert_eq!(frame["flowName"], "main");
        assert!(frame["startMs"].as_f64().is_some(), "{frame}");
        images.insert(image);
    }
    let summary: Vec<String> = frames
        .iter()
        .map(|f| {
            format!(
                "{} {:.0} {}",
                f["page"],
                f["startMs"].as_f64().unwrap(),
                f["image"].as_str().unwrap().len()
            )
        })
        .collect();
    eprintln!("{} frames: {summary:#?}", frames.len());
    // Consecutive frames of a page differ.
    for page in ["p1", "p2"] {
        let of: Vec<&&Value> = frames.iter().filter(|f| f["page"] == page).collect();
        assert!(
            of.windows(2).all(|w| w[0]["image"] != w[1]["image"]),
            "{page} repeats a frame"
        );
    }
    let during = |name: &str| {
        let t = tx(name);
        let (start, ms) = (t["startMs"].as_f64().unwrap(), t["ms"].as_f64().unwrap());
        frames
            .iter()
            .filter(|f| f["transactionId"] == t["transactionId"])
            .map(|f| {
                let at = f["startMs"].as_f64().unwrap();
                // On the samples' clock: inside the transaction, give or take the clocks' grain.
                assert!(
                    at >= start - 20.0 && at <= start + ms + 20.0,
                    "{name}: a frame at {at} outside {start} + {ms}"
                );
                (f["page"].as_str().unwrap().to_owned(), at)
            })
            .collect::<Vec<_>>()
    };
    // Six colours 150 ms apart, then the same: each change is a frame, and no more than 10 a
    // second come.
    assert!(
        during("Before").is_empty(),
        "frames before the page navigated: {:?}",
        during("Before")
    );
    assert!(
        !during("Drawn").is_empty(),
        "no frame of what was drawn before any navigation"
    );
    let animate = during("Animate");
    assert!(
        (6..=16).contains(&animate.len()),
        "Animate: {} frames {animate:?}",
        animate.len()
    );
    let other_site = during("Other site");
    assert!(!other_site.is_empty(), "no frame after the navigation");
    let popup = during("Popup");
    assert!(
        popup.iter().filter(|(page, _)| page == "p2").count() >= 3,
        "the popup's frames: {popup:?}"
    );
    let last = tx("Last");
    let (start, end) = (
        last["startMs"].as_f64().unwrap(),
        last["startMs"].as_f64().unwrap() + last["ms"].as_f64().unwrap(),
    );
    // Home, red and black; black may be presented just after the transaction's end.
    let at_last = frames
        .iter()
        .filter(|f| f["startMs"].as_f64().unwrap() >= start - 20.0)
        .count();
    assert!(at_last >= 3, "Last ({start} to {end}): {at_last} frames");
    // The popup shows the same page as the first: its frames may be the same images.
    assert!(images.len() >= 8, "{} different frames", images.len());
}

/// The ticks of a run's events.
fn resource_ticks(output: &Output) -> Vec<Value> {
    lines(output)
        .into_iter()
        .filter(|event| event["type"] == "tick" && event.get("resources").is_some())
        .collect()
}

/// The platform's name for the browsers' memory figure.
const BROWSER_MEMORY: &str = if cfg!(target_os = "linux") {
    "browser_pss_bytes"
} else if cfg!(target_os = "macos") {
    "browser_footprint_bytes"
} else {
    "browser_rss_bytes"
};

#[test]
fn a_run_measures_the_browsers_bt_starts_and_not_one_elsewhere() {
    if !browser_installed("a_run_measures_the_browsers_bt_starts_and_not_one_elsewhere") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-resources");
    let plan = project(
        &dir,
        &site,
        r#"  const page = await vu.page();
  await vu.transaction('Open', () => page.goto('/'));
  await vu.sleep('400ms');"#,
        "{ flow: main, stages: [{ users: 2 }], loops: 8 }",
    );
    // Stored too: the run is saved in the project's results.
    let output = bt()
        .arg("run")
        .arg(&plan)
        .args(["--test", "load", "--format", "json"])
        .env_remove("BT_DB_URL")
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", describe(&output));
    let ticks = resource_ticks(&output);
    assert!(ticks.len() >= 2, "{}", describe(&output));
    assert!(ticks.iter().all(|t| t["browserResources"] == "measured"));
    let last = &ticks.last().unwrap()["resources"];
    // One Chromium with its helpers and the Node launcher.
    let memory = last[BROWSER_MEMORY]
        .as_f64()
        .unwrap_or_else(|| panic!("{last}"));
    assert!(memory > 50e6, "{last}");
    assert!(last["browser_processes"].as_f64().unwrap() >= 3.0, "{last}");
    let cpu: Vec<f64> = ticks
        .iter()
        .filter_map(|t| t["resources"]["browser_cpu_percent"].as_f64())
        .collect();
    assert!(!cpu.is_empty() && cpu.iter().all(|c| *c >= 0.0), "{cpu:?}");
    assert!(cpu.iter().any(|c| *c > 0.0), "{cpu:?}");
    assert_eq!(summary(&output)["browserResources"], "measured");
    let id = lines(&output)
        .into_iter()
        .find(|e| e["type"] == "savedRun")
        .and_then(|e| e["id"].as_str().map(str::to_owned))
        .unwrap_or_else(|| panic!("no saved run:\n{}", describe(&output)));
    let saved: Value = serde_json::from_str(
        bt_results::dashboard(&dir.join("results"), &id)
            .unwrap()
            .json(),
    )
    .unwrap();
    assert_eq!(saved["summary"]["browserResources"], "measured");
    for key in ["browser_cpu_percent", BROWSER_MEMORY, "browser_processes"] {
        assert!(
            saved["ticks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["resources"][key].is_number()),
            "saved run misses {key}"
        );
    }

    // The same flow on a browser server bt did not start for this run.
    let mut serve = bt()
        .args(["browser", "serve", "--format", "json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(serve.stdout.take().unwrap()),
        &mut line,
    )
    .unwrap();
    let served: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}"));
    let endpoint = served["endpoints"][0].as_str().unwrap().to_owned();
    let output = run(
        &plan,
        &["--browser-endpoint", &endpoint, "--browser-low-memory"],
    );
    drop(serve.stdin.take());
    let _ = serve.wait();
    assert!(output.status.success(), "{}", describe(&output));
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("--browser-low-memory has no effect with --browser-endpoint")
    );
    let ticks = resource_ticks(&output);
    assert!(!ticks.is_empty(), "{}", describe(&output));
    for tick in &ticks {
        assert_eq!(tick["browserResources"], "external", "{tick}");
        let resources = tick["resources"].as_object().unwrap();
        assert!(
            resources.contains_key("generator_cpu_percent")
                || resources.contains_key("generator_rss_bytes"),
            "{tick}"
        );
        assert!(
            !resources.keys().any(|k| k.starts_with("browser_")),
            "{tick}"
        );
    }
    assert_eq!(summary(&output)["browserResources"], "external");
}

/// The summary rows of `kind` named `name`: (transaction, count, average ms).
fn rows_of(summary: &Value, kind: &str, name: &str) -> Vec<(String, u64, f64)> {
    summary["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["kind"] == kind && r["name"] == name)
        .map(|r| {
            (
                r["parent"].as_str().unwrap_or("").to_owned(),
                r["count"].as_u64().unwrap(),
                r["avgMs"].as_f64().unwrap(),
            )
        })
        .collect()
}

#[test]
fn page_loads_give_their_metrics_as_custom_samples_of_their_transaction() {
    if !browser_installed("page_loads_give_their_metrics_as_custom_samples_of_their_transaction") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-page-metrics");
    let plan = project(
        &dir,
        &site,
        r#"  const page = await vu.page();
  await vu.transaction('Open', async () => { await page.goto('/metrics'); await page.waitForTimeout(600); });
  await vu.transaction('Click', async () => {
    await page.click('#slow');
    await page.waitForFunction(() => document.title === 'click measured');
  });
  await vu.transaction('Next', () => page.goto('/'));"#,
        "{ flow: main, stages: [{ users: 1 }], loops: 1 }",
    );
    // Every metric, INP included.
    let text = std::fs::read_to_string(&plan).unwrap().replace(
        "http: {",
        "browser: { metrics: ['FCP', 'LCP', 'CLS', 'INP', 'DOMContentLoaded', 'Load'] }, http: {",
    );
    std::fs::write(&plan, text).unwrap();
    let output = run(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let summary = summary(&output);
    // Named after their transaction: `Open › FCP`.
    let one = |name: &str, tx: &str| {
        let found = rows_of(&summary, "custom", &format!("{tx} › {name}"));
        let row = found
            .iter()
            .find(|r| r.0 == tx)
            .unwrap_or_else(|| panic!("no {name} of {tx}: {}", describe(&output)));
        assert_eq!(row.1, 1, "{name} of {tx} once");
        row.2
    };
    let open = rows_of(&summary, "transaction", "Open")[0].2;
    let fcp = one("FCP", "Open");
    assert!(fcp > 0.0 && fcp < open, "FCP {fcp} of {open}");
    assert!(fcp <= one("LCP", "Open"));
    assert!(one("DOMContentLoaded", "Open") <= one("Load", "Open"));
    // A score times 1000: the page shifted.
    assert!(one("CLS", "Open") > 0.0);
    // The slow click must register a substantial interaction latency.
    assert!(one("INP", "Click") >= 56.0);
    // The next page load: its own metrics, under its own transaction; no interaction on it.
    one("FCP", "Next");
    one("CLS", "Next");
    assert!(rows_of(&summary, "custom", "Next › INP").is_empty());
    // None of them is a request: the requests are the two documents.
    let requests: u64 = summary["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["kind"] == "request")
        .map(|r| r["count"].as_u64().unwrap())
        .sum();
    assert_eq!(summary["requests"].as_u64().unwrap(), requests);
    assert_eq!(requests, 2, "{}", describe(&output));

    // A validation shows them with their values in their events.
    let output = validate(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let events = lines(&output);
    let open = events
        .iter()
        .find(|e| e["kind"] == "transaction" && e["name"] == "Open")
        .unwrap();
    let cls = events
        .iter()
        .find(|e| {
            e["kind"] == "custom"
                && e["name"] == "Open › CLS"
                && e["transactionId"] == open["transactionId"]
        })
        .unwrap_or_else(|| panic!("{}", describe(&output)));
    assert_eq!(cls["pageMetric"]["unit"], "score");
    assert_eq!(cls["pageMetric"]["metric"], "CLS");
    assert_eq!(cls["pageMetric"]["page"], "/metrics");
    let score = cls["pageMetric"]["value"].as_f64().unwrap();
    assert!(score > 0.0 && score < 1.0, "{score}");
    let lcp = events
        .iter()
        .find(|e| e["kind"] == "custom" && e["name"] == "Open › LCP")
        .unwrap();
    assert!(lcp["pageMetric"]["element"].is_string(), "{lcp}");
}

/// A validation shows each browser transaction's main-thread work and page state, and the long
/// animation frame a slow click handler caused, on the transaction that clicked.
#[test]
fn a_validation_shows_page_stats_and_the_long_frame_of_a_slow_click() {
    if !browser_installed("a_validation_shows_page_stats_and_the_long_frame_of_a_slow_click") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-page-stats");
    let plan = project(
        &dir,
        &site,
        r#"  const page = await vu.page();
  await vu.transaction('Open', () => page.goto('/busy'));
  await vu.transaction('Busy', () => page.click('#b'));
  // The long frame's entry comes after the frame was presented.
  await vu.transaction('After', () => page.waitForTimeout(1000));"#,
        "{ flow: main, stages: [{ users: 1 }], loops: 1 }",
    );
    let output = validate(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let events = lines(&output);
    let tx = |name: &str| {
        events
            .iter()
            .find(|e| e["type"] == "sample" && e["kind"] == "transaction" && e["name"] == name)
            .unwrap_or_else(|| panic!("no {name}: {}", describe(&output)))
    };
    let stats = |name: &str| {
        let id = &tx(name)["transactionId"];
        events
            .iter()
            .find(|e| e["type"] == "browserStats" && e["transactionId"] == *id)
            .unwrap_or_else(|| panic!("no page stats of {name}: {}", describe(&output)))
    };
    let (open, busy) = (stats("Open"), stats("Busy"));
    eprintln!("Open {open:#}\nBusy {busy:#}");
    let cpu = |e: &Value, key: &str| e["cpu"][key].as_f64().unwrap();
    assert!(cpu(busy, "taskMs") > 150.0, "{busy:#}");
    assert!(cpu(busy, "scriptMs") > 150.0, "{busy:#}");
    assert!(cpu(busy, "scriptMs") <= cpu(busy, "taskMs"), "{busy:#}");
    let page = |e: &Value| e["pages"][0].clone();
    assert_eq!(page(busy)["page"], "/busy");
    let elements = |e: &Value| page(e)["elements"].as_u64().unwrap();
    assert!(elements(busy) >= elements(open) + 500, "{open:#} {busy:#}");
    for key in [
        "nodes",
        "listeners",
        "documents",
        "frames",
        "heapUsed",
        "heapTotal",
    ] {
        assert!(page(busy)[key].as_f64().is_some(), "{key}: {busy:#}");
    }
    let frames: Vec<&Value> = events
        .iter()
        .filter(|e| {
            e["type"] == "browserLongFrame" && e["transactionId"] == tx("Busy")["transactionId"]
        })
        .collect();
    assert!(
        frames
            .iter()
            .any(|f| f["blockingMs"].as_f64().unwrap() > 100.0 && f["page"] == "/busy"),
        "{frames:#?}\n{}",
        describe(&output)
    );
}

/// Page metrics recorded late (LCP and CLS when the next page commits or the iteration ends),
/// by many users at once, are accepted by the results store: none is older than a row the
/// worker already handed over.
#[test]
fn many_users_page_metrics_are_accepted_by_the_results_store() {
    if !browser_installed("many_users_page_metrics_are_accepted_by_the_results_store") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-page-metrics-store");
    let plan = project(
        &dir,
        &site,
        r#"  const page = await vu.page();
  const navigate = async (url) => {
    await page.goto(url);
    await page.evaluate(() => new Promise(resolve => {
      const observer = new PerformanceObserver(() => { observer.disconnect(); resolve(true); });
      observer.observe({type: 'largest-contentful-paint', buffered: true});
    }));
  };
  await vu.transaction('Open', () => navigate('/metrics'));
  await vu.transaction('Next', () => navigate('/shop'));"#,
        "{ flow: main, stages: [{ users: 20 }], loops: 4 }",
    );
    let output = bt()
        .arg("run")
        .arg(&plan)
        .args(["--test", "load", "--format", "json"])
        .env_remove("BT_DB_URL")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{}", describe(&output));
    assert!(!stderr.contains("rejected"), "{}", describe(&output));
    let summary = summary(&output);
    assert_eq!(row(&summary, "Open"), (80, 0), "{}", describe(&output));
    assert_eq!(
        ["Open › LCP", "Next › LCP"]
            .iter()
            .flat_map(|name| rows_of(&summary, "custom", name))
            .map(|r| r.1)
            .sum::<u64>(),
        160
    );
}

const FILTERED: &str = r#"  const page = await vu.page();
  await vu.transaction('Filtered', async () => {
    await page.goto('/filtered');
    await page.waitForFunction(() => document.title === 'sent ok');
  });
  await vu.transaction('Blocked page', async () => {
    await page.goto(page.url().replace('127.0.0.1', 'localhost').replace('/filtered', '/blocked-page'));
  });"#;

/// `project` with these browser settings in its profile.
fn filtered_project(dir: &Path, site: &HttpServer, browser: &str) -> PathBuf {
    let plan = project(dir, site, FILTERED, "{ flow: main, loops: 1 }");
    let config = std::fs::read_to_string(&plan).unwrap().replace(
        "default: true,",
        &format!("default: true, browser: {browser},"),
    );
    std::fs::write(&plan, config).unwrap();
    plan
}

/// The paths the site was asked for.
fn asked(site: &HttpServer) -> Vec<String> {
    site.take_requests().into_iter().map(|r| r.target).collect()
}

#[test]
fn blocked_requests_are_never_sent_and_ignored_ones_are_sent_but_not_recorded() {
    if !browser_installed(
        "blocked_requests_are_never_sent_and_ignored_ones_are_sent_but_not_recorded",
    ) {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-filters");
    let plan = filtered_project(
        &dir,
        &site,
        "{ block: ['localhost', '**/ads/*.png'], ignore: ['**/collect?*'] }",
    );
    let output = validate(&plan, &[]);
    let seen = asked(&site);
    // The site's own request log: the blocked script, image and page never reached it, the
    // ignored beacon did (its answer is in the page's title, which the flow waited for).
    for sent in ["/filtered", "/pixel.png", "/beacon/collect?e=view"] {
        assert!(seen.iter().any(|t| t == sent), "{sent}: {seen:?}");
    }
    for blocked in ["/third/tracker.js", "/ads/banner.png", "/blocked-page"] {
        assert!(!seen.iter().any(|t| t == blocked), "{blocked}: {seen:?}");
    }
    let events = lines(&output);
    let samples: Vec<&Value> = events.iter().filter(|e| e["type"] == "sample").collect();
    let mut requests: Vec<&str> = samples
        .iter()
        .filter(|e| e["kind"] == "request")
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    requests.sort();
    assert_eq!(
        requests,
        ["GET /filtered", "GET /pixel.png"],
        "{}",
        describe(&output)
    );
    let transaction = |name: &str| {
        samples
            .iter()
            .find(|e| e["kind"] == "transaction" && e["name"] == name)
            .unwrap_or_else(|| panic!("no {name}: {}", describe(&output)))
    };
    let page = transaction("Filtered");
    assert_eq!(page["ok"], true, "{page:#}");
    assert_eq!(
        page["filtered"],
        serde_json::json!([
            {"pattern": "localhost", "blocked": 1, "ignored": 0},
            {"pattern": "**/ads/*.png", "blocked": 1, "ignored": 0},
            {"pattern": "**/collect?*", "blocked": 0, "ignored": 1},
        ]),
        "{page:#}"
    );
    // A blocked main document fails its navigation, the message naming the pattern.
    let blocked = transaction("Blocked page");
    assert_eq!(blocked["ok"], false);
    assert!(
        blocked["error"]
            .as_str()
            .unwrap()
            .contains("blocked by the browser.block pattern `localhost`"),
        "{blocked:#}"
    );

    // A run records the same, and counts nothing.
    let output = run(&plan, &[]);
    let summary = summary(&output);
    assert_eq!(
        request_rows(&summary),
        [
            ("GET /filtered".to_owned(), 1, 0),
            ("GET /pixel.png".to_owned(), 1, 0)
        ],
        "{}",
        describe(&output)
    );
    assert_eq!(row(&summary, "Filtered"), (1, 0));
    assert_eq!(row(&summary, "Blocked page"), (1, 1));
    assert!(
        !asked(&site)
            .iter()
            .any(|t| t.contains("ads") || t.contains("tracker"))
    );

    // capture: false blocks just the same.
    let quiet = filtered_project(
        &dir,
        &site,
        "{ capture: false, block: ['localhost', '**/ads/*.png'] }",
    );
    let output = run(&quiet, &[]);
    let summary = self::summary(&output);
    assert!(request_rows(&summary).is_empty(), "{}", describe(&output));
    assert_eq!(row(&summary, "Filtered"), (1, 0), "{}", describe(&output));
    assert_eq!(
        row(&summary, "Blocked page"),
        (1, 1),
        "{}",
        describe(&output)
    );
    let seen = asked(&site);
    assert!(
        seen.iter().any(|t| t == "/beacon/collect?e=view"),
        "{seen:?}"
    );
    for blocked in ["/third/tracker.js", "/ads/banner.png", "/blocked-page"] {
        assert!(!seen.iter().any(|t| t == blocked), "{blocked}: {seen:?}");
    }

    // A navigation redirected to a blocked URL fails with the pattern in Playwright's error.
    let hop = project(
        &dir,
        &site,
        "  const page = await vu.page();\n  await vu.transaction('Blocked hop', () => page.goto('/hop-to-ad'));",
        "{ flow: main, loops: 1 }",
    );
    let config = std::fs::read_to_string(&hop).unwrap().replace(
        "default: true,",
        "default: true, browser: { capture: false, block: ['**/ads/*.png'] },",
    );
    std::fs::write(&hop, config).unwrap();
    let output = validate(&hop, &[]);
    let events = lines(&output);
    let hop = events
        .iter()
        .find(|e| e["type"] == "sample" && e["name"] == "Blocked hop")
        .unwrap_or_else(|| panic!("{}", describe(&output)));
    let error = hop["error"].as_str().unwrap_or_default();
    assert!(
        error.contains("net::ERR_BLOCKED_BY_CLIENT at ")
            && error.contains("/hop-to-ad (blocked by the browser.block pattern `**/ads/*.png`)"),
        "{hop:#}"
    );
    assert_eq!(asked(&site), ["/hop-to-ad"]);
}

/// The site's requests under `/id/`: path, `User-Agent` and `Sec-CH-UA`.
fn identities(site: &HttpServer) -> Vec<(String, String, String)> {
    site.take_requests()
        .into_iter()
        .filter(|r| r.target.starts_with("/id/"))
        .map(|r| {
            (
                r.target.split('?').next().unwrap().to_owned(),
                r.header("user-agent").unwrap_or_default().to_owned(),
                r.header("sec-ch-ua").unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

/// A query parameter of the first request to `path`, decoded.
fn reported(requests: &[Request], path: &str, key: &str) -> String {
    let target = &requests
        .iter()
        .find(|r| r.target.starts_with(&format!("{path}?")))
        .unwrap_or_else(|| panic!("no {path}"))
        .target;
    let query = target.split_once('?').unwrap().1;
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix(&format!("{key}=")))
        .map(percent_decoded)
        .unwrap_or_default()
}

/// `encodeURIComponent`'s text back.
fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 3 <= bytes.len()
            && let Ok(byte) = u8::from_str_radix(&text[i + 1..i + 3], 16)
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap()
}

/// The major version of the headless shell `bt browser status` names.
fn headless_major() -> String {
    let status: Value = serde_json::from_slice(
        &bt()
            .args(["browser", "status", "--format", "json"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    status["browsers"]["chromium-headless-shell"]["browserVersion"]
        .as_str()
        .unwrap()
        .split('.')
        .next()
        .unwrap()
        .to_owned()
}

const IDENTITY: &str = r#"  const page = await vu.page();
  await page.goto('/id/page');
  await page.waitForFunction(() => document.title === 'reported');
  const context = await vu.browserContext();
  const second = await context.newPage();
  await second.goto('/id/page?second');
  await second.waitForFunction(() => document.title === 'reported');
  const [popup] = await Promise.all([page.waitForEvent('popup'), page.evaluate(() => { window.open('/id/popup'); })]);
  await popup.waitForLoadState();
  await popup.evaluate(() => fetch('/id/popup-fetch').then(r => r.text()));
  await (await context.request.get('/id/api')).text();"#;

#[test]
fn a_headless_browser_identifies_as_the_regular_chrome_it_is() {
    if !browser_installed("a_headless_browser_identifies_as_the_regular_chrome_it_is") {
        return;
    }
    let major = headless_major();
    let site = site();
    let dir = TestDir::new("browser-identity");
    for browser in ["{}", "{ capture: false }"] {
        let plan = project(&dir, &site, IDENTITY, "{ flow: main, loops: 1 }");
        let config = std::fs::read_to_string(&plan).unwrap().replace(
            "default: true,",
            &format!("default: true, browser: {browser},"),
        );
        std::fs::write(&plan, config).unwrap();
        site.take_requests();
        let output = validate(&plan, &[]);
        assert!(output.status.success(), "{}", describe(&output));
        let requests: Vec<Request> = site.requests();
        let seen = identities(&site);
        // The document, its image, its frame from another site, its fetch, the second page,
        // the popup's fetch after Playwright reported the popup, and `context.request`.
        for path in [
            "/id/page",
            "/id/pixel.png",
            "/id/frame",
            "/id/fetch",
            "/id/popup-fetch",
            "/id/api",
        ] {
            assert!(
                seen.iter().any(|(p, _, _)| p == path),
                "{browser} {path}: {seen:#?}"
            );
        }
        assert_eq!(seen.iter().filter(|(p, _, _)| p == "/id/page").count(), 2);
        for (path, agent, hints) in &seen {
            // The popup's own document and what it loads before bt attaches to it are the
            // known exception.
            if path == "/id/popup" {
                continue;
            }
            assert!(!agent.contains("Headless"), "{browser} {path}: {agent}");
            assert!(
                agent.contains(&format!(" Chrome/{major}.0.0.0 ")),
                "{browser} {path}: {agent}"
            );
            assert!(!hints.contains("Headless"), "{browser} {path}: {hints}");
            // Playwright's API client sends no client hints, as before.
            if path != "/id/api" {
                assert!(
                    hints.contains(&format!("\"Chromium\";v=\"{major}\"")),
                    "{browser} {path}: {hints}"
                );
            }
        }
        // What the page reads of itself agrees with what it sends.
        let document = seen.iter().find(|(p, _, _)| p == "/id/page").unwrap();
        assert_eq!(reported(&requests, "/id/fetch", "ua"), document.1);
        assert_eq!(
            format!(
                "5.0 {}",
                reported(&requests, "/id/fetch", "ua").trim_start_matches("Mozilla/5.0 ")
            ),
            reported(&requests, "/id/fetch", "app")
        );
        let brands: Vec<Value> =
            serde_json::from_str(&reported(&requests, "/id/fetch", "brands")).unwrap();
        let header: Vec<String> = brands
            .iter()
            .map(|b| {
                format!(
                    "\"{}\";v=\"{}\"",
                    b["brand"].as_str().unwrap(),
                    b["version"].as_str().unwrap()
                )
            })
            .collect();
        assert_eq!(header.join(", "), document.2, "{brands:?}");
    }

    // `headless`: the browser's own identity.
    let plan = project(&dir, &site, IDENTITY, "{ flow: main, loops: 1 }");
    let config = std::fs::read_to_string(&plan).unwrap().replace(
        "default: true,",
        "default: true, browser: { headlessIdentity: 'headless' },",
    );
    std::fs::write(&plan, config).unwrap();
    site.take_requests();
    let output = validate(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let seen = identities(&site);
    for (path, agent, hints) in &seen {
        assert!(
            agent.contains(&format!("HeadlessChrome/{major}.")),
            "{path}: {agent}"
        );
        if path != "/id/api" {
            assert!(hints.contains("\"HeadlessChrome\""), "{path}: {hints}");
        }
    }

    // The context's own user agent is what the site sees.
    let plan = project(&dir, &site, IDENTITY, "{ flow: main, loops: 1 }");
    let config = std::fs::read_to_string(&plan).unwrap().replace(
        "default: true,",
        "default: true, browser: { context: { userAgent: 'Mine/1.0 (test)' } },",
    );
    std::fs::write(&plan, config).unwrap();
    site.take_requests();
    let output = validate(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    for (path, agent, _) in identities(&site) {
        assert_eq!(agent, "Mine/1.0 (test)", "{path}");
    }
}

#[test]
fn an_http_login_signs_the_page_in_with_its_cookies() {
    if !browser_installed("an_http_login_signs_the_page_in_with_its_cookies") {
        return;
    }
    let site = site();
    let body = r#"  await vu.transaction('Login', async () => {
    await vu.post('/api/login', { body: 'user=ann', check: { status: 200 } });
    COPY
  });
  const page = await vu.page();
  await vu.transaction('Who', async () => {
    await page.goto('/whois');
    logs.info('page cookies: ' + await page.locator('#c').textContent());
  });
  await vu.transaction('Back', async () => {
    await page.goto('/login?u=bob');
    const taken = await vu.cookiesFromBrowser();
    if (taken !== 2) throw new Error(`took ${taken}`);
    await vu.get('/whoami', { check: { contains: '>bob<' } });
  });"#;
    let dir = TestDir::new("browser-http-login");
    let copy = "const copied = await vu.cookiesToBrowser();\n    if (copied !== 1) throw new Error(`copied ${copied}`);";
    let plan = project(
        &dir,
        &site,
        &body.replace("COPY", copy),
        "{ flow: main, loops: 1 }",
    );
    let output = validate(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let events = lines(&output);
    // The login is an ordinary request sample, with its exchange.
    let login = events
        .iter()
        .find(|e| e["type"] == "sample" && e["name"] == "/api/login")
        .unwrap_or_else(|| panic!("no login sample:\n{}", describe(&output)));
    assert_eq!(login["ok"], true);
    assert_eq!(login["transaction"], "Login");
    assert!(
        login["responseHeaders"]
            .as_str()
            .unwrap()
            .to_ascii_lowercase()
            .contains("set-cookie: sid=s-ann")
    );
    for name in ["Login", "Who", "Back"] {
        assert!(
            events
                .iter()
                .any(|e| e["kind"] == "transaction" && e["name"] == name && e["ok"] == true),
            "{name}: {}",
            describe(&output)
        );
    }
    let asked = |path: &str| {
        site.requests()
            .iter()
            .filter(|r| r.target == path)
            .map(|r| r.header("cookie").unwrap_or("none").to_owned())
            .collect::<Vec<_>>()
    };
    // The page went with the session cookie, and the HTTP client back with the page's.
    assert_eq!(asked("/whois"), vec!["sid=s-ann".to_owned()]);
    let back = asked("/whoami");
    assert!(
        back[0].contains("user=bob") && back[0].contains("sid=s-ann"),
        "{back:?}"
    );

    // Without the call the page has none of the client's cookies.
    drop(site);
    let site = self::site();
    let dir = TestDir::new("browser-http-login-none");
    let plan = project(
        &dir,
        &site,
        &body
            .replace("COPY", "")
            .replace("taken !== 2", "taken !== 1"),
        "{ flow: main, loops: 1 }",
    );
    let output = validate(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    assert_eq!(
        site.requests()
            .iter()
            .filter(|r| r.target == "/whois")
            .map(|r| r.header("cookie").unwrap_or("none").to_owned())
            .collect::<Vec<_>>(),
        vec!["none".to_owned()]
    );
}

/// The agent's MCP server, as Studio's chat starts it, on a project whose browser flow lands
/// on an error page: its report names the status, the URL and what the page says.
#[test]
fn the_agent_report_shows_the_error_page_a_browser_step_landed_on() {
    if !browser_installed("the_agent_report_shows_the_error_page_a_browser_step_landed_on") {
        return;
    }
    use std::io::{BufRead, BufReader};
    let site = site();
    let dir = TestDir::new("browser-agent-report");
    let plan = project(
        &dir,
        &site,
        r#"  const page = await vu.page();
  await vu.transaction('Home', () => page.goto('/'));
  await vu.transaction('Account', async () => {
    await page.goto('/denied');
    await page.getByLabel('Password').fill('secret', { timeout: 1000 });
  });"#,
        "{ flow: main, loops: 1 }",
    );
    let mut child = bt()
        .args(["mcp", "--root"])
        .arg(&*dir)
        .arg("--project")
        .arg(&plan)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut id = 0;
    let mut send = |method: &str, params: Value| -> Value {
        id += 1;
        writeln!(
            input,
            "{}",
            serde_json::json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
        )
        .unwrap();
        if method == "initialize" {
            writeln!(
                input,
                "{}",
                serde_json::json!({"jsonrpc":"2.0","method":"notifications/initialized"})
            )
            .unwrap();
        }
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        match reply["result"]["content"][0]["text"].as_str() {
            Some(text) => serde_json::from_str(text).unwrap(),
            None => reply,
        }
    };
    send(
        "initialize",
        serde_json::json!({"protocolVersion":"2025-06-18","clientInfo":{"name":"test","version":"1"},"capabilities":{}}),
    );
    let call = |send: &mut dyn FnMut(&str, Value) -> Value, name: &str, arguments: Value| {
        send(
            "tools/call",
            serde_json::json!({"name":name,"arguments":arguments}),
        )
    };
    assert_eq!(
        call(
            &mut send,
            "validate",
            serde_json::json!({"timeoutSeconds":60})
        )["started"],
        true
    );
    let deadline = Instant::now() + Duration::from_secs(90);
    let report = loop {
        let status = call(&mut send, "run_status", serde_json::json!({}));
        if status["state"] == "finished" {
            break status;
        }
        assert!(Instant::now() < deadline, "{status}");
        std::thread::sleep(Duration::from_millis(100));
    };
    if std::env::var("BT_SHOW_REPORT").is_ok() {
        eprintln!("{}", serde_json::to_string_pretty(&report).unwrap());
    }
    assert_eq!(report["outcome"], "failed", "{report}");
    let errors = report["errors"].as_array().unwrap();
    let document = errors
        .iter()
        .find(|e| e["kind"] == "request")
        .unwrap_or_else(|| panic!("{report}"));
    assert_eq!(document["status"], 403, "{report}");
    assert!(document["url"].as_str().unwrap().ends_with("/denied"));
    assert!(
        document["responseBody"]["text"]
            .as_str()
            .unwrap()
            .contains("Access denied")
    );
    let step = errors
        .iter()
        .find(|e| e["kind"] == "transaction")
        .unwrap_or_else(|| panic!("{report}"));
    assert_eq!(step["name"], "Account");
    // The step fails by its check, not by the 403 of its page, which is listed apart.
    assert!(
        step["error"].as_str().unwrap().contains("Password"),
        "{step}"
    );
    assert_eq!(document["browser"], true, "{report}");
    assert!(
        step["page"]["url"].as_str().unwrap().ends_with("/denied"),
        "{step}"
    );
    assert_eq!(step["page"]["title"], "Access denied", "{step}");
    assert!(
        step["page"]["text"]
            .as_str()
            .unwrap()
            .contains("blocked by the firewall"),
        "{step}"
    );
    let shot = std::path::PathBuf::from(step["screenshot"]["path"].as_str().unwrap());
    assert!(
        shot.starts_with(dir.canonicalize().unwrap().join(".bt/validation")),
        "{step}"
    );
    assert!(std::fs::read(&shot).unwrap().starts_with(&[0xff, 0xd8]));
    assert!(!report.to_string().contains("/9j/"), "no image bytes");
    let home = report["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "Home")
        .unwrap();
    assert_eq!(home["requests"], 1, "{report}");
    // The transaction's requests, as a waterfall.
    let waterfall = call(
        &mut send,
        "run_events",
        serde_json::json!({"transaction":"Account"}),
    );
    assert!(waterfall.to_string().contains("403 GET"), "{waterfall}");
    drop(input);
    let _ = child.kill();
    let _ = child.wait();
}

/// What a copy takes depends on the user: a new user (each iteration) starts with no cookies in
/// its HTTP client, a returning user keeps them and its context.
#[test]
fn a_cookie_copy_takes_what_the_user_has() {
    if !browser_installed("a_cookie_copy_takes_what_the_user_has") {
        return;
    }
    let site = site();
    for (returning, expected) in [(false, ["0", "0"]), (true, ["0", "1"])] {
        let dir = TestDir::new("browser-cookie-users");
        let plan = project(
            &dir,
            &site,
            r#"  const before = await vu.cookiesToBrowser();
  await vu.get(`/whoami?before=${before}`);
  await vu.post('/api/login', { body: 'user=ann' });
  const page = await vu.page();
  await page.goto('/whois');"#,
            "{ flow: main, stages: [{ users: 1 }], loops: 2 }",
        );
        if returning {
            let flow = dir.join("flows/main.ts");
            let text = std::fs::read_to_string(&flow).unwrap();
            std::fs::write(
                &flow,
                text.replace(
                    "{ name: 'main' }",
                    "{ name: 'main', newUserEachIteration: false }",
                ),
            )
            .unwrap();
        }
        let output = run(&plan, &[]);
        assert!(output.status.success(), "{}", describe(&output));
        let copied: Vec<String> = site
            .requests()
            .iter()
            .filter_map(|r| r.target.strip_prefix("/whoami?before=").map(str::to_owned))
            .collect();
        assert_eq!(
            copied,
            expected,
            "returning {returning}: {}",
            describe(&output)
        );
        site.clear_requests();
    }
}

/// A k6 browser script converted by `bt import-k6` runs as it is: its HTTP login is a
/// recorded request, the response cookies it hands to the browser context are
/// `vu.cookiesToBrowser()`, and the page in its group gets the session cookie.
#[test]
fn a_converted_k6_browser_script_signs_in_over_http_and_uses_the_page() {
    if !browser_installed("a_converted_k6_browser_script_signs_in_over_http_and_uses_the_page") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-k6-import");
    let script = dir.join("login.js");
    std::fs::write(
        &script,
        format!(
            r#"import {{ browser }} from 'k6/browser';
import {{ group }} from 'k6';
import http from 'k6/http';

const BASE = '{}';

async function login(context, user) {{
  const jar = {{}};
  const res = http.post(`${{BASE}}/api/login`, `user=${{user}}`, {{ headers: {{ 'Content-Type': 'text/plain' }} }});
  for (const name in res.cookies) {{
    jar[name] = res.cookies[name][0];
  }}
  await context.addCookies(Object.values(jar).map((c) => ({{ name: c.name, value: c.value, domain: c.domain, path: c.path }})));
}}

export const options = {{
  scenarios: {{ ui: {{ executor: 'shared-iterations', options: {{ browser: {{ type: 'chromium' }} }} }} }},
}};

export default async function () {{
  const context = await browser.newContext();
  const page = await context.newPage();
  try {{
    await login(context, 'ada');
    await group('Who', async () => {{
      await page.goto(`${{BASE}}/whois`);
      const cookies = await page.locator('#c').textContent();
      if (!cookies.includes('sid=s-ada')) throw new Error(`the page got ${{cookies}}`);
    }});
  }} finally {{
    await page.close();
    await context.close();
  }}
}}
"#,
            site.base_url()
        ),
    )
    .unwrap();
    let out = dir.join("project");
    let converted = bt()
        .args(["--format", "json", "import-k6"])
        .arg(&script)
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();
    assert!(converted.status.success(), "{}", describe(&converted));
    let report: Value = serde_json::from_slice(&converted.stdout).unwrap();
    let flow = std::fs::read_to_string(out.join("flows/login.ts")).unwrap();
    assert!(
        flow.contains("await vu.cookiesToBrowser();") && !flow.contains("addCookies"),
        "{flow}"
    );
    assert!(
        report["report"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["level"] == "info"),
        "{report}"
    );
    let output = validate(&out.join("breaktest.config.ts"), &[]);
    assert!(output.status.success(), "{}\n{flow}", describe(&output));
    let events = lines(&output);
    let login = events
        .iter()
        .find(|e| {
            e["type"] == "sample"
                && e["kind"] == "request"
                && e["name"]
                    .as_str()
                    .is_some_and(|n| n.ends_with("/api/login"))
        })
        .unwrap_or_else(|| panic!("no login sample:\n{}", describe(&output)));
    assert_eq!(login["ok"], true);
    assert_eq!(login["method"], "POST");
    assert!(
        events
            .iter()
            .any(|e| e["kind"] == "transaction" && e["name"] == "Who" && e["ok"] == true),
        "{}",
        describe(&output)
    );
    let asked: Vec<String> = site
        .requests()
        .iter()
        .filter(|r| r.target == "/whois")
        .map(|r| r.header("cookie").unwrap_or("none").to_owned())
        .collect();
    assert_eq!(asked, vec!["sid=s-ada".to_owned()]);
}

/// The shape of a real k6 login: a Map made in one function, passed through helpers to one
/// that fills it from the responses' cookies, checked for emptiness, given to `addCookies`,
/// and then a cookie of the script's own added. Converted, it validates as it is.
#[test]
fn a_converted_k6_login_through_helpers_hands_its_cookies_to_the_page() {
    if !browser_installed("a_converted_k6_login_through_helpers_hands_its_cookies_to_the_page") {
        return;
    }
    let site = site();
    let host = site
        .base_url()
        .trim_start_matches("http://")
        .split(':')
        .next()
        .unwrap()
        .to_owned();
    let dir = TestDir::new("browser-k6-helpers");
    let script = dir.join("login.js");
    std::fs::write(
        &script,
        format!(
            r#"import {{ browser }} from 'k6/browser';
import {{ group }} from 'k6';
import http from 'k6/http';

const BASE = '{base}';

function collectCookies(response, url, cookies) {{
  const host = url.replace(/^https?:\/\//, '').split('/')[0];
  Object.values(response.cookies).flat().forEach((cookie) => {{
    const browserCookie = {{ name: cookie.name, value: cookie.value, domain: cookie.domain ? cookie.domain.replace(/^\.?/, '.') : host, path: cookie.path || '/' }};
    if (cookie.max_age > 0) browserCookie.expires = Math.floor(Date.now() / 1000) + cookie.max_age;
    cookies.set(`${{browserCookie.name}};${{browserCookie.domain}};${{browserCookie.path}}`, browserCookie);
  }});
}}

function postStep(url, cookies, data) {{
  const response = http.post(url, data ? `user=${{data}}` : null, {{ headers: {{ 'Content-Type': 'text/plain' }} }});
  if (response.status !== 200) throw new Error(`login answered ${{response.status}}`);
  collectCookies(response, url, cookies);
  return response.json();
}}

function signIn(cookies, user) {{
  const result = postStep(`${{BASE}}/api/login`, cookies, user);
  if (!result.ok) throw new Error('not signed in');
}}

async function authenticate(context, user) {{
  const cookies = new Map();
  signIn(cookies, user);
  if (cookies.size === 0) {{
    throw new Error('Authentication did not set any cookies');
  }}
  await context.addCookies([...cookies.values()]);
  await context.addCookies([{{ name: 'lang', value: 'en', domain: '{host}', path: '/' }}]);
}}

export const options = {{
  scenarios: {{ ui: {{ executor: 'per-vu-iterations', vus: 1, iterations: 1, options: {{ browser: {{ type: 'chromium' }} }} }} }},
}};

export default async function () {{
  const context = await browser.newContext({{ viewport: {{ width: 1200, height: 800 }} }});
  const page = await context.newPage();
  try {{
    await authenticate(context, 'ada');
    await group('Who', async () => {{
      await page.goto(`${{BASE}}/whois`);
      const cookies = await page.locator('#c').textContent();
      if (!cookies.includes('sid=s-ada') || !cookies.includes('lang=en')) throw new Error(`the page got ${{cookies}}`);
    }});
  }} finally {{
    await page.close();
    await context.close();
  }}
}}
"#,
            base = site.base_url()
        ),
    )
    .unwrap();
    let out = dir.join("project");
    let converted = bt()
        .args(["--format", "json", "import-k6"])
        .arg(&script)
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();
    assert!(converted.status.success(), "{}", describe(&converted));
    let report: Value = serde_json::from_slice(&converted.stdout).unwrap();
    let flow = std::fs::read_to_string(out.join("flows/login.ts")).unwrap();
    assert!(
        flow.contains("const copied = await vu.cookiesToBrowser();")
            && flow.contains("if (copied === 0)")
            && !flow.contains("collectCookies")
            && flow.contains("name: 'lang'"),
        "{flow}"
    );
    assert!(
        report["report"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["level"] == "info"),
        "{report}"
    );
    let output = validate(&out.join("breaktest.config.ts"), &[]);
    assert!(output.status.success(), "{}\n{flow}", describe(&output));
    let events = lines(&output);
    let login = events
        .iter()
        .find(|e| {
            e["type"] == "sample"
                && e["kind"] == "request"
                && e["name"]
                    .as_str()
                    .is_some_and(|n| n.ends_with("/api/login"))
        })
        .unwrap_or_else(|| panic!("no login sample:\n{}", describe(&output)));
    assert_eq!(login["ok"], true);
    assert_eq!(login["requestBody"], "user=ada");
    assert!(
        events
            .iter()
            .any(|e| e["kind"] == "transaction" && e["name"] == "Who" && e["ok"] == true),
        "{}\n{flow}",
        describe(&output)
    );
    let asked: Vec<String> = site
        .requests()
        .iter()
        .filter(|r| r.target == "/whois")
        .map(|r| r.header("cookie").unwrap_or("none").to_owned())
        .collect();
    assert_eq!(asked.len(), 1);
    assert!(
        asked[0].contains("sid=s-ada") && asked[0].contains("lang=en"),
        "{asked:?}"
    );
}

/// With `BT_BROWSER_ENDPOINT` naming browser servers, `bt browser status` is ready with nothing
/// installed here and says why (`endpoint`), as runs then use those servers; a value that is
/// no endpoint is reported and changes nothing. Runs without a browser.
#[test]
fn browser_status_is_ready_with_an_external_endpoint_and_nothing_installed() {
    let dir = TestDir::new("browser-status-endpoint");
    let status = |endpoint: Option<&str>| {
        let mut command = bt();
        command
            .args(["browser", "status", "--format", "json"])
            .env("HOME", dir.join("home"))
            .env("BT_BROWSER_DIR", dir.join("none"))
            .env("BT_SYSTEM_BROWSER_DIR", dir.join("none-system"))
            .env_remove("BT_BROWSER_ENDPOINT");
        if let Some(endpoint) = endpoint {
            command.env("BT_BROWSER_ENDPOINT", endpoint);
        }
        let out = command.output().unwrap();
        let value: Value = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
        (out.status.success(), value)
    };
    let (ok, value) = status(Some("ws://127.0.0.1:9/a, ws://127.0.0.1:9/b"));
    assert!(ok, "{value:#}");
    assert_eq!(value["ready"], true);
    assert_eq!(value["endpoint"]["count"], 2, "{value:#}");
    assert_eq!(value["endpoint"]["source"], "BT_BROWSER_ENDPOINT");
    assert!(value["probe"].is_null(), "nothing is started: {value:#}");
    // What is installed is still reported as it is.
    assert!(value["missing"].is_string(), "{value:#}");
    let (ok, value) = status(Some("http://not-a-browser-server"));
    assert!(!ok, "{value:#}");
    assert_eq!(value["ready"], false);
    assert!(
        value["endpoint"]["error"]
            .as_str()
            .unwrap()
            .contains("ws://"),
        "{value:#}"
    );
    let (ok, value) = status(None);
    assert!(!ok, "{value:#}");
    assert!(value["endpoint"].is_null(), "{value:#}");
}

/// Runs use `BT_BROWSER_ENDPOINT` when it is set, so a value the engine refuses is not ready
/// with everything installed here either: a run would not start.
#[test]
fn browser_status_is_not_ready_with_an_unusable_endpoint_and_a_browser_installed() {
    if !browser_installed(
        "browser_status_is_not_ready_with_an_unusable_endpoint_and_a_browser_installed",
    ) {
        return;
    }
    let status = |endpoint: Option<&str>| {
        let mut command = bt();
        command
            .args(["browser", "status", "--no-probe", "--format", "json"])
            .env_remove("BT_BROWSER_ENDPOINT");
        if let Some(endpoint) = endpoint {
            command.env("BT_BROWSER_ENDPOINT", endpoint);
        }
        let out = command.output().unwrap();
        let value: Value = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
        (out.status.success(), value)
    };
    let (ok, value) = status(None);
    assert!(ok, "{value:#}");
    assert_eq!(value["ready"], true, "{value:#}");
    let (ok, value) = status(Some("http://invalid.example"));
    assert!(!ok, "{value:#}");
    assert_eq!(value["ready"], false, "{value:#}");
    assert!(value["endpoint"]["error"].is_string(), "{value:#}");
    // What is installed is still reported as it is.
    assert!(value["missing"].is_null(), "{value:#}");
}

#[test]
fn a_refused_request_names_its_cause_and_the_console_explains_it() {
    if !browser_installed("a_refused_request_names_its_cause_and_the_console_explains_it") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-cors");
    // A port nobody listens on.
    let closed = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let plan = project(
        &dir,
        &site,
        &format!(
            "const page = await vu.page();\nawait vu.transaction('CORS', async () => {{\n  await page.goto('/cors?closed={closed}');\n  await page.waitForFunction(() => document.title.includes('mapped'));\n}});\nconst title = await page.title();\nif (!title.includes('mapped:ok')) throw new Error(title);"
        ),
        "{ flow: main, loops: 1 }",
    );
    let config = std::fs::read_to_string(&plan).unwrap().replace(
        "http: {",
        "http: { hosts: { 'shop.bt-test.invalid': '127.0.0.1' }, dnsFamily: 'ipv4',",
    );
    std::fs::write(&plan, config).unwrap();
    let output = validate(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    // dnsFamily is not followed by the browser, and says so.
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("`dnsFamily` applies to protocol requests only")
            || String::from_utf8_lossy(&output.stdout)
                .contains("`dnsFamily` applies to protocol requests only"),
        "{}",
        describe(&output)
    );
    let events = lines(&output);
    let request = |path: &str| {
        events
            .iter()
            .find(|e| {
                e["type"] == "sample"
                    && e["kind"] == "request"
                    && e["url"].as_str().is_some_and(|u| u.ends_with(path))
                    && e["name"].as_str().is_some_and(|n| n.starts_with("GET"))
            })
            .unwrap_or_else(|| panic!("no request {path}: {}", describe(&output)))
    };
    let error = |path: &str| {
        request(path)["error"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    assert_eq!(
        error("/cors/plain"),
        "net::ERR_FAILED · CORS: MissingAllowOriginHeader: the response has no Access-Control-Allow-Origin header"
    );
    // The refused response's status and headers are kept.
    let denied = request("/cors/denied");
    assert_eq!(denied["status"], 403, "{denied:#}");
    assert!(error("/cors/denied").contains("CORS: MissingAllowOriginHeader"));
    // Chromium can report the refusal before the OPTIONS response has finished.
    // In that order the status is available on the preflight sample only.
    let custom = error("/cors/custom");
    assert_eq!(
        custom
            .strip_suffix(" · preflight OPTIONS 204")
            .unwrap_or(&custom),
        "net::ERR_FAILED · CORS: HeaderDisallowedByPreflightResponse (x-custom): the preflight does not allow this request header (Access-Control-Allow-Headers)"
    );
    // The preflight names the request it was sent for.
    let preflight = events
        .iter()
        .find(|e| {
            e["type"] == "sample"
                && e["name"].as_str().is_some_and(|n| n.starts_with("OPTIONS"))
                && e["url"]
                    .as_str()
                    .is_some_and(|u| u.ends_with("/cors/custom"))
        })
        .unwrap_or_else(|| panic!("no preflight: {}", describe(&output)));
    assert_eq!(preflight["status"], 204, "{preflight:#}");
    assert_eq!(
        preflight["initiator"],
        serde_json::json!({"type": "preflight", "requestId": request("/cors/custom")["requestId"]}),
        "{preflight:#}"
    );
    // Chromium keeps no body of a preflight: said plainly, not as a failed DevTools call.
    assert_eq!(
        preflight["responseBodyUnavailable"],
        "a CORS preflight: the browser reads only its headers and keeps no body",
        "{preflight:#}"
    );
    assert_eq!(
        error("/closed"),
        format!("net::ERR_CONNECTION_REFUSED · no connection to 127.0.0.1:{closed} (IPv4)")
    );
    // `hosts` maps the made-up name for the browser too.
    let mapped = request("/cors/mapped");
    assert_eq!(mapped["ok"], true, "{mapped:#}");
    // The console: the page's own message, and Chromium's explanation of each refusal, in the
    // transaction they came in.
    let console: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] == "browserConsole")
        .collect();
    let tx = events
        .iter()
        .find(|e| e["type"] == "sample" && e["kind"] == "transaction" && e["name"] == "CORS")
        .unwrap();
    let said = |level: &str, text: &str| {
        console.iter().any(|e| {
            e["level"] == level
                && e["transactionId"] == tx["transactionId"]
                && e["text"].as_str().unwrap().contains(text)
                && e["startMs"].is_number()
        })
    };
    assert!(said("error", "page says 42 {a: 1}"), "{console:#?}");
    assert!(said("warning", "done plain:failed"), "{console:#?}");
    assert!(
        said(
            "error",
            "has been blocked by CORS policy: No 'Access-Control-Allow-Origin' header is present"
        ),
        "{console:#?}"
    );
    assert!(
        said(
            "error",
            "Request header field x-custom is not allowed by Access-Control-Allow-Headers in preflight response"
        ),
        "{console:#?}"
    );
    assert!(
        said(
            "error",
            "Failed to load resource: net::ERR_CONNECTION_REFUSED"
        ),
        "{console:#?}"
    );
    for line in &console {
        eprintln!(
            "console: {} {} {}",
            line["level"], line["source"], line["text"]
        );
    }
    for path in ["/cors/plain", "/cors/denied", "/cors/custom", "/closed"] {
        eprintln!("error {path}: {}", error(path));
    }

    // A run records the same errors, grouped by their cause, not their URL.
    let output = run(&plan, &[]);
    let summary = summary(&output);
    let plain = summary["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| {
            r["name"]
                .as_str()
                .is_some_and(|n| n.ends_with("/cors/plain"))
        })
        .unwrap_or_else(|| panic!("{}", describe(&output)));
    assert_eq!(plain["errors"], 1, "{plain:#}");
}

/// A browser flow with a profile variable, a secret, a pause and a request the page sends
/// between its transactions.
const SAVED: &str = r#"  const page = await vu.page();
  await vu.transaction('Shop', async () => {
    await page.goto('/shop');
    await page.waitForFunction(() => document.title === 'items');
  });
  await page.evaluate(() => fetch('/api/items').then(r => r.text()));
  await vu.sleep('3s');
  await vu.transaction('Sign in', async () => {
    await page.goto(`/login?u=${vu.vars.account}`);
    await page.evaluate((user) => fetch('/api/login', {
      method: 'POST',
      headers: { 'content-type': 'application/x-www-form-urlencoded' },
      body: 'user=' + user,
    }).then(r => r.text()), vu.secret('LOGIN'));
  });"#;

#[test]
fn a_browser_validation_saved_as_an_http_flow_sends_what_the_browser_sent() {
    if !browser_installed("a_browser_validation_saved_as_an_http_flow_sends_what_the_browser_sent")
    {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-saved-http");
    let plan = project(&dir, &site, SAVED, "{ flow: main, loops: 1 }");
    let config = std::fs::read_to_string(&plan)
        .unwrap()
        .replace(
            "name: 'Browser test',",
            "name: 'Browser test', secrets: ['LOGIN'],",
        )
        .replace(
            "default: true,",
            "default: true, variables: { account: 'anna-account-1' },",
        );
    std::fs::write(&plan, config).unwrap();
    let secret = "s3cret-user-77";
    let binding = format!("LOGIN={secret}");

    // By default a validation names the secret the flow read, without its value.
    let output = validate(&plan, &["--secret", &binding]);
    assert!(output.status.success(), "{}", describe(&output));
    let secrets: Vec<Value> = lines(&output)
        .into_iter()
        .filter(|e| e["type"] == "inputs" && e["source"] == "secret")
        .collect();
    assert!(!secrets.is_empty(), "{}", describe(&output));
    for event in &secrets {
        assert_eq!(event["name"], "LOGIN", "{event:#}");
        assert!(event.get("value").is_none(), "{event:#}");
        assert!(!event.to_string().contains(secret), "{event:#}");
    }
    site.clear_requests();

    // Studio's validation asks for the values, to replace them.
    let output = validate(&plan, &["--secret", &binding, "--secret-inputs"]);
    assert!(output.status.success(), "{}", describe(&output));
    let sent = |requests: Vec<Request>| {
        let mut sent: Vec<String> = requests
            .iter()
            .map(|r| format!("{} {}", r.method, r.target))
            .filter(|r| !r.ends_with("/favicon.ico"))
            .collect();
        sent.sort();
        sent
    };
    let by_browser = sent(site.take_requests());
    assert!(
        by_browser.contains(&"POST /api/login".to_owned()),
        "{by_browser:?}"
    );

    // The validation as a HAR: the secret is not in it.
    let har = bt_import::validation::har(&lines(&output), None).unwrap();
    let text = serde_json::to_string_pretty(&har).unwrap();
    assert!(!text.contains(secret), "the secret is in the HAR");
    let file = dir.join("validation.har");
    std::fs::write(&file, text).unwrap();
    let imported = bt()
        .arg("import-har")
        .arg(&file)
        .arg("--into")
        .arg(&plan)
        .args(["--flow", "main-http"])
        .output()
        .unwrap();
    assert!(imported.status.success(), "{}", describe(&imported));

    let flow = std::fs::read_to_string(dir.join("flows/main-http.ts")).unwrap();
    assert!(
        flow.starts_with("// Imported from a browser validation of flow main."),
        "{flow}"
    );
    assert!(!flow.contains(secret), "{flow}");
    assert!(flow.contains(r#"vu.secret("LOGIN")"#), "{flow}");
    assert!(flow.contains("vu.vars.account"), "{flow}");
    assert!(!flow.contains("anna-account-1"), "{flow}");
    for transaction in ["Shop", "Sign in"] {
        assert!(
            flow.contains(&format!("vu.transaction(\"{transaction}\"")),
            "{flow}"
        );
    }
    // The page's fetch between the transactions is in the one before it, under a comment.
    let outside = flow
        .find("// Captured outside a transaction: the browser sent the following requests after \"Shop\" ended.")
        .unwrap_or_else(|| panic!("{flow}"));
    assert!(
        outside < flow.find("vu.transaction(\"Sign in\"").unwrap(),
        "{flow}"
    );
    // The document goes alone; what it names comes after it, the requests that were under way
    // together in parallel (which of them were depends on how fast each one was).
    let document = flow.find(r#"vu.get("/shop""#).unwrap();
    let parallel = flow
        .find("vu.parallel([")
        .unwrap_or_else(|| panic!("{flow}"));
    assert!(document < parallel, "{flow}");
    assert!(document < flow.find("/shop.css").unwrap(), "{flow}");
    assert!(flow[parallel..].contains("/pixel.png"), "{flow}");
    // The pause the flow asked for, which the validation skipped.
    assert!(flow.contains("vu.sleep("), "{flow}");
    for recorded in std::fs::read_dir(dir.join("recorded")).unwrap() {
        let recorded = std::fs::read(recorded.unwrap().path()).unwrap();
        assert!(
            !String::from_utf8_lossy(&recorded).contains(secret),
            "the secret is in the recorded store"
        );
    }

    // The HTTP flow, which needs no test of its own, sends what the browser sent, the
    // secret included.
    let output = validate(
        &plan,
        &[
            "--flow",
            "flows/main-http.ts#mainHttp",
            "--secret",
            &binding,
        ],
    );
    assert!(output.status.success(), "{}", describe(&output));
    let requests = site.take_requests();
    let login = requests
        .iter()
        .find(|r| r.target == "/api/login")
        .unwrap_or_else(|| panic!("{}", describe(&output)));
    assert_eq!(login.body_text(), format!("user={secret}"));
    assert_eq!(sent(requests), by_browser, "{flow}");
}

/// SHA-1 of `data`, for a WebSocket handshake's `Sec-WebSocket-Accept`.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in message.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(block[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 20];
    for (i, x) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&x.to_be_bytes());
    }
    out
}

/// A WebSocket server on its own port that answers each text message with `echo: <it>`.
fn echo_server() -> u16 {
    use std::io::Read;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            std::thread::spawn(move || {
                let mut request = Vec::new();
                let mut byte = [0u8; 1];
                while !request.ends_with(b"\r\n\r\n") {
                    if stream.read(&mut byte).unwrap_or(0) == 0 {
                        return;
                    }
                    request.push(byte[0]);
                }
                let text = String::from_utf8_lossy(&request).to_string();
                let key = text
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case("sec-websocket-key")
                            .then(|| v.trim().to_owned())
                    })
                    .unwrap_or_default();
                let accept = {
                    use base64::Engine;
                    base64::engine::general_purpose::STANDARD.encode(sha1(
                        format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
                    ))
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
                );
                loop {
                    let mut head = [0u8; 2];
                    if stream.read_exact(&mut head).is_err() {
                        return;
                    }
                    let opcode = head[0] & 0x0f;
                    let mut len = u64::from(head[1] & 0x7f);
                    if len == 126 {
                        let mut b = [0u8; 2];
                        stream.read_exact(&mut b).unwrap();
                        len = u64::from(u16::from_be_bytes(b));
                    } else if len == 127 {
                        let mut b = [0u8; 8];
                        stream.read_exact(&mut b).unwrap();
                        len = u64::from_be_bytes(b);
                    }
                    let mut mask = [0u8; 4];
                    if head[1] & 0x80 != 0 {
                        stream.read_exact(&mut mask).unwrap();
                    }
                    let mut payload = vec![0u8; len as usize];
                    stream.read_exact(&mut payload).unwrap();
                    for (i, b) in payload.iter_mut().enumerate() {
                        *b ^= mask[i % 4];
                    }
                    match opcode {
                        1 => {
                            let reply = [b"echo: ".as_slice(), &payload].concat();
                            let mut frame = vec![0x81, reply.len() as u8];
                            frame.extend_from_slice(&reply);
                            let _ = stream.write_all(&frame);
                        }
                        8 => {
                            let _ = stream.write_all(&[0x88, 0]);
                            return;
                        }
                        _ => {}
                    }
                }
            });
        }
    });
    port
}

/// An event stream server on its own port, for any origin: 300 ms after the request, a `big`
/// event of two 40 000-byte data lines and a `price` event `10` with the response's headers,
/// `11` 100 ms later, then only comments, until the client goes. The wait leaves bt the time
/// to stream a fetch's body from its request on: on Chromium 159 what came before that is lost.
fn event_stream_server() -> u16 {
    use std::io::Read;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            std::thread::spawn(move || {
                let mut request = Vec::new();
                let mut byte = [0u8; 1];
                while !request.ends_with(b"\r\n\r\n") {
                    if stream.read(&mut byte).unwrap_or(0) == 0 {
                        return;
                    }
                    request.push(byte[0]);
                }
                std::thread::sleep(std::time::Duration::from_millis(300));
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nAccess-Control-Allow-Origin: *\r\n\r\n: hello\n\nevent: big\ndata: {}\ndata: {}\n\nid: 1\nevent: price\ndata: 10\n\n",
                    "x".repeat(40_000),
                    "y".repeat(40_000)
                );
                std::thread::sleep(std::time::Duration::from_millis(100));
                let _ = write!(stream, "event: price\ndata: 11\n\n");
                for _ in 0..300 {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    if writeln!(stream, ": still here").is_err() {
                        return;
                    }
                }
            });
        }
    });
    port
}

#[test]
fn a_validation_shows_a_pages_event_streams_and_saves_them_as_sse_steps() {
    if !browser_installed("a_validation_shows_a_pages_event_streams_and_saves_them_as_sse_steps") {
        return;
    }
    let port = event_stream_server();
    let site = HttpServer::start(|request| match request.target.as_str() {
        "/" => html("<h1>Prices</h1>"),
        _ => Response::ok("pong"),
    });
    let dir = TestDir::new("browser-event-stream");
    // An EventSource and a fetch that reads the stream, both left open when the flow ends.
    let plan = project(
        &dir,
        &site,
        &format!(
            "const page = await vu.page();\n\
             await vu.transaction('Open', () => page.goto('/'));\n\
             await vu.transaction('Watch', async () => {{\n\
               const got = await page.evaluate(() => {{\n\
                 const base = 'http://127.0.0.1:{port}';\n\
                 const es = new Promise((resolve, reject) => {{\n\
                   const source = new EventSource(base + '/es'), got = [];\n\
                   source.addEventListener('price', e => {{ got.push(e.data); if (got.length === 2) resolve(got.join()); }});\n\
                   source.onerror = () => reject(new Error('EventSource failed'));\n\
                 }});\n\
                 const feed = fetch(base + '/feed', {{headers: {{Accept: 'text/event-stream'}}}}).then(async r => {{\n\
                   const reader = r.body.getReader(), decoder = new TextDecoder();\n\
                   let text = '';\n\
                   while (!text.includes('data: 11')) {{ const {{value, done}} = await reader.read(); if (done) break; text += decoder.decode(value); }}\n\
                   return text.includes('data: 11') ? 'read' : 'cut';\n\
                 }});\n\
                 return Promise.all([es, feed]).then(all => all.join(' '));\n\
               }});\n\
               if (got !== '10,11 read') throw new Error(got);\n\
             }});"
        ),
        "{ flow: main, loops: 1 }",
    );
    let output = validate(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let events = lines(&output);
    let find = |name: &str| {
        events
            .iter()
            .find(|e| e["type"] == "sample" && e["name"] == name)
            .unwrap_or_else(|| panic!("no {name}: {}", describe(&output)))
    };
    let watch = find("Watch")["transactionId"].clone();
    for (path, kind) in [("/es", "eventsource"), ("/feed", "fetch")] {
        let stream = find(&format!("GET 127.0.0.1:{port}{path}"));
        assert_eq!(stream["resourceType"], kind, "{stream:#}");
        assert_eq!(stream["status"], 200);
        assert_eq!(stream["ok"], true, "{stream:#}");
        assert_eq!(stream["transactionId"], watch);
        // Its record ends at its response: the stream stayed open until the page closed.
        assert!(stream["ms"].as_f64().unwrap() < 1000.0, "{stream:#}");
        assert!(
            stream["responseHeaders"]
                .as_str()
                .unwrap()
                .contains("text/event-stream"),
            "{stream:#}"
        );
        let received: Vec<&Value> = events
            .iter()
            .filter(|e| e["type"] == "serverSentEvent" && e["requestId"] == stream["requestId"])
            .collect();
        let shown: Vec<(&str, &str, &str)> = received
            .iter()
            .map(|e| {
                (
                    e["eventName"].as_str().unwrap(),
                    e["eventId"].as_str().unwrap(),
                    e["data"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            shown[1..],
            [("price", "1", "10"), ("price", "1", "11")],
            "{kind}: {}",
            describe(&output)
        );
        // The big event is cut at 64 KiB: by the engine (EventSource) or while its lines
        // arrived (fetch), and marked so.
        let big = received[0];
        assert_eq!(big["eventName"], "big");
        assert_eq!(big["truncated"], true, "{kind}");
        assert_eq!(big["data"].as_str().unwrap().len(), 64 * 1024, "{kind}");
        for event in received {
            assert!(event["startMs"].as_f64().unwrap() >= stream["startMs"].as_f64().unwrap());
        }
    }
    // Nothing of the streams failed when the page closed on them.
    assert!(
        !events
            .iter()
            .any(|e| e["type"] == "sample" && e["ok"] == false),
        "{}",
        describe(&output)
    );

    // Saved as an HTTP flow: each stream is opened and its events are waited for.
    let har = bt_import::validation::har(&events, None).unwrap();
    let file = dir.join("validation.har");
    std::fs::write(&file, serde_json::to_string(&har).unwrap()).unwrap();
    let imported = bt()
        .arg("import-har")
        .arg(&file)
        .arg("--into")
        .arg(&plan)
        .args(["--flow", "main-http"])
        .output()
        .unwrap();
    assert!(imported.status.success(), "{}", describe(&imported));
    let flow = std::fs::read_to_string(dir.join("flows/main-http.ts")).unwrap();
    assert_eq!(flow.matches("await vu.sseConnect(").count(), 2, "{flow}");
    assert_eq!(flow.matches("await vu.sseReceive(").count(), 6, "{flow}");
    assert!(
        flow.find("vu.transaction(\"Watch\"").unwrap()
            < flow
                .find(&format!("url: \"http://127.0.0.1:{port}/es\""))
                .unwrap(),
        "{flow}"
    );

    // And it runs: the HTTP flow connects to both streams and gets their events.
    let output = validate(&plan, &["--flow", "flows/main-http.ts#mainHttp"]);
    assert!(output.status.success(), "{}\n{flow}", describe(&output));
}

#[test]
fn a_validation_shows_a_pages_websocket_and_the_cookies_each_request_sent() {
    if !browser_installed("a_validation_shows_a_pages_websocket_and_the_cookies_each_request_sent")
    {
        return;
    }
    let port = echo_server();
    // A page that sets a cookie by script beside the one of its response.
    let site = HttpServer::start(|request| match request.target.as_str() {
        "/chat" => html("<script>document.cookie = 'theme=dark; path=/';</script><h1>Chat</h1>")
            .header("Set-Cookie", "sid=abc; Path=/; HttpOnly"),
        _ => Response::ok("pong"),
    });
    let dir = TestDir::new("browser-websocket");
    let plan = project(
        &dir,
        &site,
        &format!(
            "const page = await vu.page();\n\
             await vu.transaction('Open', () => page.goto('/chat'));\n\
             await vu.transaction('Talk', async () => {{\n\
               const got = await page.evaluate(() => new Promise((resolve, reject) => {{\n\
                 const ws = new WebSocket('ws://127.0.0.1:{port}/echo');\n\
                 ws.onopen = () => ws.send('hello');\n\
                 ws.onmessage = m => {{ ws.close(); resolve(m.data); }};\n\
                 ws.onerror = () => reject(new Error('socket failed'));\n\
               }}));\n\
               if (got !== 'echo: hello') throw new Error(got);\n\
               await page.evaluate(() => fetch('/ping').then(r => r.text()));\n\
             }});"
        ),
        "{ flow: main, loops: 1 }",
    );
    let output = validate(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let events = lines(&output);
    let find = |name: &str| {
        events
            .iter()
            .find(|e| e["type"] == "sample" && e["name"] == name)
            .unwrap_or_else(|| panic!("no {name}: {}", describe(&output)))
    };
    let talk = find("Talk")["transactionId"].clone();
    let name = format!("GET 127.0.0.1:{port}/echo");
    let handshake = find(&name);
    assert_eq!(handshake["resourceType"], "websocket", "{handshake:#}");
    assert_eq!(handshake["status"], 101);
    assert_eq!(handshake["ok"], true);
    assert_eq!(handshake["url"], format!("ws://127.0.0.1:{port}/echo"));
    assert_eq!(handshake["transactionId"], talk);
    assert_eq!(handshake["initiator"]["type"], "script", "{handshake:#}");
    assert!(
        handshake["requestHeaders"]
            .as_str()
            .unwrap()
            .contains("Sec-WebSocket-Key: "),
        "{handshake:#}"
    );
    assert!(
        handshake["responseHeaders"]
            .as_str()
            .unwrap()
            .starts_with("HTTP/1.1 101 Switching Protocols\n"),
        "{handshake:#}"
    );
    let frames: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] == "webSocketFrame")
        .collect();
    let shown: Vec<(&str, &str)> = frames
        .iter()
        .map(|f| {
            (
                f["direction"].as_str().unwrap(),
                f["data"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        shown,
        [("sent", "hello"), ("received", "echo: hello")],
        "{}",
        describe(&output)
    );
    for frame in &frames {
        assert_eq!(frame["requestId"], handshake["requestId"]);
        assert_eq!(frame["opcode"], 1);
        assert_eq!(frame["transactionId"], talk);
        assert!(frame["startMs"].as_f64().unwrap() >= handshake["startMs"].as_f64().unwrap());
    }
    assert!(
        events
            .iter()
            .any(|e| e["type"] == "webSocketClosed" && e["requestId"] == handshake["requestId"]),
        "{}",
        describe(&output)
    );
    // The cookie of the response and the one the page set.
    let mut cookies: Vec<(String, bool)> = find("GET /ping")["cookies"]
        .as_array()
        .unwrap_or_else(|| panic!("{}", describe(&output)))
        .iter()
        .map(|c| {
            (
                c["name"].as_str().unwrap().to_owned(),
                c["httpOnly"].as_bool().unwrap(),
            )
        })
        .collect();
    cookies.sort();
    assert_eq!(
        cookies,
        [("sid".to_owned(), true), ("theme".to_owned(), false)]
    );
    // The first document sent none: Chromium says so (`[]`), or did not report.
    assert!(
        find("GET /chat")["cookies"]
            .as_array()
            .is_none_or(|c| c.is_empty()),
        "{}",
        describe(&output)
    );

    // Saved as an HTTP flow: the socket is opened and written to, and the cookie the page's
    // script set is set on the user, so the request after it sends both cookies.
    let har = bt_import::validation::har(&events, None).unwrap();
    let file = dir.join("validation.har");
    std::fs::write(&file, serde_json::to_string(&har).unwrap()).unwrap();
    let imported = bt()
        .arg("import-har")
        .arg(&file)
        .arg("--into")
        .arg(&plan)
        .args(["--flow", "main-http"])
        .output()
        .unwrap();
    assert!(imported.status.success(), "{}", describe(&imported));
    let flow = std::fs::read_to_string(dir.join("flows/main-http.ts")).unwrap();
    let at = |text: &str| {
        flow.find(text)
            .unwrap_or_else(|| panic!("no {text}:\n{flow}"))
    };
    let talk = at("vu.transaction(\"Talk\"");
    assert!(
        talk < at(&format!("url: \"ws://127.0.0.1:{port}/echo\"")),
        "{flow}"
    );
    assert!(
        at("await vu.wsConnect(") < at("payload: \"hello\""),
        "{flow}"
    );
    assert!(at("payload: \"hello\"") < at("await vu.wsClose("), "{flow}");
    assert!(
        at("// Set by the page's script in the browser, not by a response.")
            < at("cookies.set({ name: \"theme\", value: \"dark\""),
        "{flow}"
    );
    assert!(!flow.contains("name: \"sid\""), "{flow}");
    let recorded: String = std::fs::read_dir(dir.join("recorded"))
        .unwrap()
        .map(|file| {
            String::from_utf8_lossy(&std::fs::read(file.unwrap().path()).unwrap()).into_owned()
        })
        .collect();
    assert!(
        recorded.contains("hello") && recorded.contains("echo: hello"),
        "the recorded store has the messages of both directions"
    );

    site.take_requests();
    let output = validate(&plan, &["--flow", "flows/main-http.ts#mainHttp"]);
    assert!(output.status.success(), "{}", describe(&output));
    let replayed = lines(&output);
    assert!(
        replayed
            .iter()
            .any(|e| e["type"] == "sample" && e["status"] == 101 && e["ok"] == true),
        "{}",
        describe(&output)
    );
    let requests = site.take_requests();
    let ping = requests
        .iter()
        .find(|r| r.target == "/ping")
        .unwrap_or_else(|| panic!("{}", describe(&output)));
    let mut sent: Vec<&str> = ping.header("cookie").unwrap_or("").split("; ").collect();
    sent.sort();
    assert_eq!(sent, ["sid=abc", "theme=dark"], "{flow}");
}

#[test]
fn a_response_the_page_never_read_or_left_behind_keeps_its_body() {
    if !browser_installed("a_response_the_page_never_read_or_left_behind_keeps_its_body") {
        return;
    }
    let no_store = "no-cache, no-store, max-age=0, must-revalidate";
    let site = HttpServer::start(move |request| {
        let json = |s: &str| {
            Response::ok(s.to_owned())
                .header("Content-Type", "application/json")
                .header("Cache-Control", no_store)
        };
        match request.target.as_str() {
            // Neither response is read: the browser has no copy in its cache either.
            "/unread" => html("<script>fetch('/schema');fetch('/plain')</script>"),
            "/schema" => Response::ok(SCHEMA_BR)
                .header("Content-Type", "application/json")
                .header("Content-Encoding", "br")
                .header("Cache-Control", no_store),
            "/plain" => json("{\"plain\":1}"),
            // A response the page navigates away right after.
            "/leave" => {
                html("<script>fetch('/last').then(() => location.href = '/landed')</script>")
            }
            "/last" => json("{\"last\":1}"),
            _ => html("<p>landed</p>"),
        }
    });
    let dir = TestDir::new("browser-unread-bodies");
    let plan = project(
        &dir,
        &site,
        r#"  const page = await vu.page();
  await vu.transaction('Unread', async () => { await page.goto('/unread'); await page.waitForTimeout(1000); });
  await vu.transaction('Leave', async () => { await page.goto('/leave'); await page.waitForURL('**/landed'); await page.waitForTimeout(500); });"#,
        "{ flow: main, loops: 1 }",
    );
    let output = validate(&plan, &[]);
    let events = lines(&output);
    let body = |name: &str| {
        let sample = events
            .iter()
            .find(|e| e["type"] == "sample" && e["name"] == name)
            .unwrap_or_else(|| panic!("no {name}: {}", describe(&output)));
        assert!(
            sample["responseBodyUnavailable"].is_null(),
            "{name}: {sample:#}"
        );
        sample["responseBody"].clone()
    };
    // Brotli, decoded as the page would have.
    assert_eq!(
        body("GET /schema"),
        "{\"schema\":\"default\",\"fields\":[\"a\",\"b\"]}"
    );
    assert_eq!(body("GET /plain"), "{\"plain\":1}");
    assert_eq!(body("GET /last"), "{\"last\":1}");
    assert!(
        body("GET /leave")
            .as_str()
            .unwrap()
            .contains("location.href")
    );
}

/// `{"schema":"default","fields":["a","b"]}`, brotli-compressed.
const SCHEMA_BR: &[u8] = &[
    27, 38, 0, 248, 29, 9, 118, 236, 132, 27, 199, 224, 78, 45, 178, 181, 215, 183, 194, 196, 82,
    135, 165, 11, 54, 224, 68, 36, 44, 217, 238, 7, 58, 216, 68, 24, 204, 19, 84, 234, 4, 235, 3,
];

/// A fetch the page aborts after its response arrived: the validation shows it as aborted
/// (not failed), with the body bytes that came counted in what it received.
#[test]
fn a_fetch_the_page_aborts_after_its_response_is_shown_as_aborted() {
    if !browser_installed("a_fetch_the_page_aborts_after_its_response_is_shown_as_aborted") {
        return;
    }
    let site = HttpServer::start(|request| match request.target.as_str() {
        "/aborts" => html(
            "<script>const c = new AbortController();\
             fetch('/partial', {signal: c.signal}).then(async r => { await r.body.getReader().read(); c.abort(); document.title = 'aborted'; }).catch(() => {});</script>",
        ),
        // A chunked body whose last chunk never comes: the page has to abort it.
        "/partial" => Response::ok(format!("bb8\r\n{}\r\n", "x".repeat(3000)))
            .header("Content-Type", "application/json")
            .header("Transfer-Encoding", "chunked"),
        _ => html("x"),
    });
    let dir = TestDir::new("browser-aborted");
    let plan = project(
        &dir,
        &site,
        r#"  const page = await vu.page();
  await vu.transaction('Open', async () => { await page.goto('/aborts'); await page.waitForFunction(() => document.title === 'aborted'); });"#,
        "{ flow: main, loops: 1 }",
    );
    let output = validate(&plan, &[]);
    let events = lines(&output);
    let partial = events
        .iter()
        .find(|e| e["type"] == "sample" && e["name"] == "GET /partial")
        .unwrap_or_else(|| panic!("no GET /partial: {}", describe(&output)));
    assert_eq!(partial["aborted"], true, "{partial:#}");
    assert_eq!(partial["ok"], true, "{partial:#}");
    assert!(partial["error"].is_null(), "{partial:#}");
    // Headers and the 3000-byte chunk that came, not the headers alone.
    let received = partial["received"].as_u64().unwrap();
    assert!(received > 3000, "{partial:#}");
    assert!(
        events
            .iter()
            .filter(|e| e["type"] == "sample" && e["name"] == "GET /aborts")
            .all(|e| e["aborted"].is_null())
    );
}

/// The profile's `browser` settings of a project made by [`project`].
fn browser_settings(plan: &Path, settings: &str) {
    let config = std::fs::read_to_string(plan).unwrap();
    let set = config.replace(
        "default: true, http:",
        &format!("default: true, browser: {settings}, http:"),
    );
    assert_ne!(set, config);
    std::fs::write(plan, set).unwrap();
}

#[test]
fn action_timings_follow_validation_and_load_defaults_and_overrides() {
    if !browser_installed("action_timings_follow_validation_and_load_defaults_and_overrides") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-action-timings");
    let plan = project(
        &dir,
        &site,
        r#"
    const page = await vu.page();
    await page.setContent('<button>Login</button><input>');
    await page.locator('input').fill('secret');
    await page.getByText('Login').click();
    await expect(page.getByText('Login')).toBeVisible();
    await page.waitForTimeout(1);
    "#,
        "{ flow: main, stages: [{ users: 1 }], loops: 1 }",
    );
    let flow = dir.join("flows/main.ts");
    let source = std::fs::read_to_string(&flow)
        .unwrap()
        .replace("import { flow }", "import { flow, expect }");
    std::fs::write(&flow, &source).unwrap();
    let check = |output: Output, enabled: bool| {
        assert!(output.status.success(), "{}", describe(&output));
        let report = summary(&output);
        let actions: Vec<_> = report["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["kind"] == "custom")
            .map(|r| r["name"].as_str().unwrap())
            .collect();
        assert_eq!(actions.len(), if enabled { 4 } else { 0 }, "{report}");
        if enabled {
            for (method, line) in [
                ("setContent", 5),
                ("fill · input", 6),
                ("click · Text \"Login\"", 7),
                ("expect · Text \"Login\"", 8),
            ] {
                assert!(
                    actions.contains(&format!("Action › {method} · flows/main.ts:{line}").as_str()),
                    "{report}"
                );
            }
        }
        assert_eq!(report["requests"], 0);
    };
    let validation = validate(&plan, &[]);
    assert!(
        lines(&validation).iter().any(|event| event["sourcePath"]
            == serde_json::json!(["@action", "flows/main.ts", "7", "click"])),
        "{}",
        describe(&validation)
    );
    check(validation, true);
    check(run(&plan, &[]), false);
    for enabled in [false, true] {
        std::fs::write(
            &flow,
            source.replace(
                "name: 'main'",
                &format!("name: 'main', overrides: {{browser: {{actionTimings: {enabled}}}}}"),
            ),
        )
        .unwrap();
        check(
            if enabled {
                run(&plan, &[])
            } else {
                validate(&plan, &[])
            },
            enabled,
        );
    }
}

/// `timed(page, path)`: how many milliseconds a fetch of `path` takes the page, body included.
const TIMED: &str = r#"  const timed = (page, path) => page.evaluate(async path => {
    const start = performance.now();
    await (await fetch(path, {cache: 'no-store'})).text();
    return performance.now() - start;
  }, path);
  const slow = async (page, path, what) => {
    const ms = await timed(page, path);
    if (ms < 390) throw new Error(`${what}: the fetch took ${ms.toFixed(0)} ms, under the 400 ms latency`);
  };
  const fast = async (page, path, what) => {
    const ms = await timed(page, path);
    if (ms > 300) throw new Error(`${what}: the fetch took ${ms.toFixed(0)} ms unthrottled`);
  };"#;

/// The `browser.network` setting throttles the user's page and a popup it opens; Playwright's
/// `setOffline` still takes the page offline and back; `vu.browserNetwork('none')` turns the
/// throttling off. A request sample shows the latency.
#[test]
fn the_network_setting_throttles_the_users_pages() {
    if !browser_installed("the_network_setting_throttles_the_users_pages") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-network");
    let plan = project(
        &dir,
        &site,
        &format!(
            r#"{TIMED}
  const page = await vu.page();
  await page.goto('/');
  await vu.transaction('Throttled', () => slow(page, '/id/api?n=1', 'the page'));
  await vu.transaction('Popup', async () => {{
    const [popup] = await Promise.all([page.waitForEvent('popup'), page.evaluate(() => window.open('/still'))]);
    await popup.waitForLoadState();
    await slow(popup, '/id/api?n=2', 'the popup');
    await popup.close();
  }});
  await vu.transaction('Offline', async () => {{
    const context = page.context();
    await context.setOffline(true);
    const state = await page.evaluate(() => fetch('/id/api?n=3', {{cache: 'no-store'}}).then(() => 'online', () => 'offline'));
    if (state !== 'offline') throw new Error(`setOffline(true) left the page ${{state}}`);
    await context.setOffline(false);
    await slow(page, '/id/api?n=4', 'back online');
  }});
  await vu.transaction('Off', async () => {{
    await vu.browserNetwork('none');
    await fast(page, '/id/api?n=5', 'none');
  }});"#
        ),
        "{ flow: main, loops: 1 }",
    );
    browser_settings(&plan, "{ network: { latency: '400ms' } }");
    let output = run(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let summary = summary(&output);
    for name in ["Throttled", "Popup", "Offline", "Off"] {
        assert_eq!(row(&summary, name), (1, 0), "{name}: {}", describe(&output));
    }
    // The offline fetch never reached the site.
    let asked = asked(&site);
    assert!(!asked.iter().any(|t| t == "/id/api?n=3"), "{asked:?}");
    // The samples show what the throttled page waited: the latency, then nothing of it.
    let samples = rows_of(&summary, "request", "GET /id/api");
    let average = |tx: &str| samples.iter().find(|r| r.0 == tx).map(|r| r.2);
    assert!(
        average("Throttled").is_some_and(|ms| ms >= 390.0),
        "{samples:?}"
    );
    assert!(average("Off").is_some_and(|ms| ms < 300.0), "{samples:?}");
}

/// `vu.browserNetwork()` throttles one user and not the other in the same browser, from before
/// its page opens and across its iterations.
#[test]
fn vu_browser_network_throttles_one_user_and_not_another() {
    if !browser_installed("vu_browser_network_throttles_one_user_and_not_another") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-network-users");
    let plan = project(
        &dir,
        &site,
        &format!(
            r#"{TIMED}
  const throttled = vu.id % 2 === 0;
  if (!vu.state.started && throttled) await vu.browserNetwork({{ latency: '400ms', downloadKbps: 5000 }});
  vu.state.started = true;
  const page = await vu.page();
  await page.goto('/');
  // The other user measures meanwhile.
  await page.waitForTimeout(200);
  if (throttled) await vu.transaction('Throttled user', () => slow(page, `/id/api?u=${{vu.id}}`, `user ${{vu.id}}`));
  else await vu.transaction('Other user', () => fast(page, `/id/api?u=${{vu.id}}`, `user ${{vu.id}}`));"#
        ),
        "{ flow: main, stages: [{ users: 2 }], loops: 2, newUserEachIteration: false }",
    );
    let output = run(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let summary = summary(&output);
    assert_eq!(
        row(&summary, "Throttled user"),
        (2, 0),
        "{}",
        describe(&output)
    );
    assert_eq!(row(&summary, "Other user"), (2, 0), "{}", describe(&output));
}

/// A new user that takes over the context of a user that turned the throttling off gets the
/// setting's again.
#[test]
fn a_new_user_taking_over_a_context_gets_the_network_setting_again() {
    if !browser_installed("a_new_user_taking_over_a_context_gets_the_network_setting_again") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-network-reset");
    let plan = project(
        &dir,
        &site,
        &format!(
            r#"{TIMED}
  const page = await vu.page();
  const seen = globalThis.btSeenContexts || (globalThis.btSeenContexts = new WeakSet());
  if (seen.has(page.context())) await vu.transaction('Taken over', async () => {{}});
  seen.add(page.context());
  await page.goto('/');
  await vu.transaction('Setting', () => slow(page, `/id/api?u=${{vu.id}}`, `user ${{vu.id}}`));
  await vu.browserNetwork('none');
  await vu.transaction('Off', () => fast(page, `/id/api?u=${{vu.id}}&off`, `user ${{vu.id}}`));"#
        ),
        "{ flow: main, loops: 3 }",
    );
    browser_settings(
        &plan,
        "{ newUserContext: 'reset', network: { latency: '400ms' } }",
    );
    let output = run(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let summary = summary(&output);
    assert_eq!(row(&summary, "Taken over"), (2, 0), "{}", describe(&output));
    assert_eq!(row(&summary, "Setting"), (3, 0), "{}", describe(&output));
    assert_eq!(row(&summary, "Off"), (3, 0), "{}", describe(&output));
}

/// A service worker's own fetches are throttled with its page, and follow a later
/// `vu.browserNetwork()`.
#[test]
fn a_service_workers_fetches_are_throttled_with_its_page() {
    if !browser_installed("a_service_workers_fetches_are_throttled_with_its_page") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-network-worker");
    let plan = project(
        &dir,
        &site,
        &format!(
            r#"{TIMED}
  const page = await vu.page();
  await page.goto('/still');
  await page.evaluate(async () => {{ await navigator.serviceWorker.register('/sw.js'); await navigator.serviceWorker.ready; }});
  await page.reload();
  await page.waitForFunction(() => navigator.serviceWorker.controller);
  await vu.transaction('Worker', () => slow(page, '/via-sw', 'through the worker'));
  await vu.browserNetwork('none');
  await vu.transaction('Worker off', () => fast(page, '/via-sw', 'through the worker, unthrottled'));"#
        ),
        "{ flow: main, loops: 1 }",
    );
    browser_settings(&plan, "{ network: { latency: '400ms' } }");
    let output = run(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let summary = summary(&output);
    assert_eq!(row(&summary, "Worker"), (1, 0), "{}", describe(&output));
    assert_eq!(row(&summary, "Worker off"), (1, 0), "{}", describe(&output));
    assert_eq!(
        asked(&site)
            .iter()
            .filter(|t| *t == "/id/api?from=sw")
            .count(),
        2
    );
}

/// `--network` throttles every browser flow of the run instead of its setting: `none` turns a
/// profile's throttling off, and conditions of its own throttle a flow the profile leaves
/// alone. A flow's `vu.browserNetwork()` still wins over it.
#[test]
fn the_network_option_replaces_the_setting_for_one_run() {
    if !browser_installed("the_network_option_replaces_the_setting_for_one_run") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-network-option");
    let flow = |check: &str| {
        format!(
            r#"{TIMED}
  const page = await vu.page();
  await page.goto('/');
  await vu.transaction('Option', () => {check}(page, '/id/api?n=1', 'with --network'));
  await vu.transaction('Script', async () => {{
    await vu.browserNetwork('none');
    await fast(page, '/id/api?n=2', 'the flow\'s own');
  }});"#
        )
    };
    // The profile throttles; `--network none` turns it off for this run.
    let plan = project(&dir, &site, &flow("fast"), "{ flow: main, loops: 1 }");
    browser_settings(&plan, "{ network: { latency: '400ms' } }");
    let output = validate(&plan, &["--network", "none"]);
    assert!(output.status.success(), "{}", describe(&output));
    // The profile does not throttle; `--network` with conditions does, and the flow's own call
    // still turns it off.
    let dir = TestDir::new("browser-network-option-on");
    let plan = project(&dir, &site, &flow("slow"), "{ flow: main, loops: 1 }");
    let output = validate(&plan, &["--network", r#"{"latency":"400ms"}"#]);
    assert!(output.status.success(), "{}", describe(&output));
}

/// Keep the same document, EventSource, cookie and storage through repeated fetches.
#[test]
fn spa_iterations_preserve_sse_cookies_and_request_counts() {
    if !browser_installed("spa_iterations_preserve_sse_cookies_and_request_counts") {
        return;
    }
    let port = event_stream_server();
    let site = site();
    let dir = TestDir::new("browser-spa-iterations");
    let plan = project(
        &dir,
        &site,
        &format!(
            r#"const page = await vu.page();
if (!vu.state.ready) {{
  vu.state.ready = true;
  await page.goto('/login?u=alice');
  await page.evaluate(async () => {{
    await new Promise((resolve, reject) => {{
      const es = new EventSource('http://127.0.0.1:{port}/es');
      globalThis.__btEs = es;
      globalThis.__btEvents = 0;
      es.addEventListener('price', () => {{
        globalThis.__btEvents++;
        if (globalThis.__btEvents === 1) resolve();
      }});
      es.onerror = () => reject(new Error('EventSource failed'));
    }});
  }});
}}
await vu.transaction('SPA Batch', async () => {{
  const ok = await page.evaluate(async (iter) => {{
    if (!document.cookie.includes('user=alice')) throw new Error('missing cookie: ' + document.cookie);
    if (localStorage.getItem('u') !== 'alice') throw new Error('missing localStorage');
    if (globalThis.__btEs.readyState !== EventSource.OPEN) throw new Error('EventSource interrupted');
    for (let i = 0; i < 65; i++) {{
      const r = await fetch(`/id/api?iter=${{iter}}&i=${{i}}`, {{ cache: 'no-store' }});
      if (!r.ok) throw new Error('status ' + r.status);
      await r.text();
    }}
    return globalThis.__btEvents;
  }}, vu.iteration);
  if (ok < 1) throw new Error('no SSE events received');
}});"#
        ),
        "{ flow: main, stages: [{ users: 1 }], loops: 4, newUserEachIteration: false }",
    );
    let output = run(&plan, &[]);
    assert!(output.status.success(), "{}", describe(&output));
    let summary = summary(&output);
    assert_eq!(row(&summary, "SPA Batch"), (4, 0), "{}", describe(&output));
    assert_eq!(
        row(&summary, "GET /id/api"),
        (260, 0),
        "{}",
        describe(&output)
    );
    let server_apis = asked(&site)
        .into_iter()
        .filter(|t| t.starts_with("/id/api?"))
        .count();
    assert_eq!(server_apis, 260, "expected 260 /id/api hits on server");
}

/// BreakTest's CDP limits must not truncate Playwright's own requests or responses.
#[test]
fn capture_preserves_large_playwright_bodies_redirects_and_failures() {
    if !browser_installed("capture_preserves_large_playwright_bodies_redirects_and_failures") {
        return;
    }
    let site = HttpServer::start(|request| {
        let (path, _) = request
            .target
            .split_once('?')
            .unwrap_or((&request.target, ""));
        match (request.method.as_str(), path) {
            ("GET", "/") => html("<h1>Ready</h1>"),
            ("POST", "/big") => Response::ok(format!("bytes={}", request.body.len())),
            ("GET", "/large-response") => {
                Response::ok("y".repeat(1_200_000)).header("Cache-Control", "no-store")
            }
            ("GET", "/redir") => Response::ok("").status(302).header("Location", "/final"),
            ("GET", "/final") => Response::ok("arrived"),
            ("GET", "/fail") => Response::ok("boom").status(500),
            _ => Response::ok("ok"),
        }
    });
    let dir = TestDir::new("browser-large-bodies");
    let csv_path = dir.join("samples.csv");
    let plan = project(
        &dir,
        &site,
        r#"const page = await vu.page();
await vu.transaction('Ops', async () => {
  await page.goto('/');
  const [post, reply, res] = await Promise.all([
    page.waitForRequest(/\/big$/),
    page.waitForResponse(/\/large-response$/),
    page.evaluate(async () => {
      const big = 'x'.repeat(80000);
      const p = await fetch('/big', { method: 'POST', body: big }).then(r => r.text());
      const r = await fetch('/redir').then(r => r.text());
      const f = await fetch('/fail').then(async r => { await r.text(); return r.status; });
      await fetch('/large-response').then(r => r.arrayBuffer());
      return { p, r, f };
    }),
  ]);
  if (post.postData() !== 'x'.repeat(80000)) throw new Error('truncated Playwright POST');
  if (await reply.text() !== 'y'.repeat(1200000)) throw new Error('truncated Playwright response');
  if (res.p !== 'bytes=80000' || res.r !== 'arrived' || res.f !== 500) {
    throw new Error('unexpected result: ' + JSON.stringify(res));
  }
});"#,
        "{ flow: main, loops: 1 }",
    );
    let output = run(&plan, &["--csv", csv_path.to_str().unwrap()]);
    assert!(output.status.success(), "{}", describe(&output));
    assert_eq!(
        row(&summary(&output), "Ops"),
        (1, 0),
        "{}",
        describe(&output)
    );
    let csv = std::fs::read_to_string(&csv_path).unwrap();
    let mut rows = csv.lines();
    let header: Vec<&str> = rows.next().unwrap().split(',').collect();
    let col = |name: &str| header.iter().position(|&h| h == name).unwrap();
    let (kind_i, name_i, code_i, sent_i) = (
        col("kind"),
        col("name"),
        col("response_code"),
        col("sent_bytes"),
    );
    let reqs: Vec<Vec<&str>> = rows
        .map(|l| l.split(',').collect::<Vec<&str>>())
        .filter(|r| r[kind_i] == "request")
        .collect();
    let big = reqs
        .iter()
        .find(|r| r[name_i] == "POST /big")
        .expect("POST /big sample");
    assert!(big[sent_i].parse::<u64>().unwrap() >= 80_000, "{big:?}");
    assert_eq!(big[code_i], "200");
    assert!(
        reqs.iter()
            .any(|r| r[name_i] == "GET /redir" && r[code_i] == "302"),
        "{reqs:?}"
    );
    assert!(
        reqs.iter()
            .any(|r| r[name_i] == "GET /final" && r[code_i] == "200"),
        "{reqs:?}"
    );
    assert!(
        reqs.iter()
            .any(|r| r[name_i] == "GET /fail" && r[code_i] == "500"),
        "{reqs:?}"
    );

    // Validation must distinguish the known upload size from a missing CDP body.
    let output = validate(&plan, &[]);
    let events = lines(&output);
    let post = events
        .iter()
        .find(|e| e["type"] == "sample" && e["name"] == "POST /big")
        .expect("POST /big validation sample");
    assert_eq!(post["requestBodySize"], 80_000);
    assert_eq!(
        post["requestBodyTruncated"],
        post["requestBody"]
            .as_str()
            .is_none_or(|body| body.len() < 80_000)
    );
}

#[test]
fn locators_and_evaluation_preserve_closed_page_diagnostics() {
    if !browser_installed("locators_and_evaluation_preserve_closed_page_diagnostics") {
        return;
    }
    let site = site();
    let dir = TestDir::new("browser-injected-diag");
    let plan = project(
        &dir,
        &site,
        r#"const page = await vu.page();
await vu.transaction('Locators', async () => {
  await page.goto('/todos');
  await expect(page.getByTestId('todo-title')).toHaveCount(2);
  await expect(page.locator('#later')).toHaveText('Saved');
  const sum = await page.evaluate(([a, b]) => a + b, [20, 22]);
  if (sum !== 42) throw new Error('bad eval: ' + sum);
  // Interleave small replies with a result spanning several Chromium pipe reads.
  const values = ['before', 'é漢🚀'.repeat(32000), 'after'];
  const replies = await Promise.all(values.map(value => page.evaluate(x => x, value)));
  if (replies.some((v, i) => v !== values[i])) throw new Error('damaged evaluation result');
});
await vu.transaction('Interrupted action', async () => {
  await page.close();
  try {
    await page.locator('h1').textContent();
  } catch (error) {
    if (!/closed/i.test(error.message) || !error.stack?.includes('\n    at ')) {
      throw new Error('incomplete diagnostic: ' + error.stack);
    }
    return;
  }
  throw new Error('locator succeeded on a closed page');
});"#,
        "{ flow: main, loops: 1 }",
    );
    let flow = dir.join("flows/main.ts");
    let source = std::fs::read_to_string(&flow).unwrap();
    std::fs::write(
        &flow,
        source.replace("import { flow }", "import { flow, expect }"),
    )
    .unwrap();
    let output = run(&plan, &[]);
    let summary = summary(&output);
    assert_eq!(row(&summary, "Locators"), (1, 0), "{}", describe(&output));
    assert_eq!(
        row(&summary, "Interrupted action"),
        (1, 0),
        "{}",
        describe(&output)
    );
}

#[test]
fn navigation_timeout_retains_the_redirect_target_and_its_request_headers() {
    if !browser_installed("navigation_timeout_retains_the_redirect_target_and_its_request_headers")
    {
        return;
    }
    let site = HttpServer::start(|request| match request.target.as_str() {
        "/start" => Response::ok("").status(301).header("Location", "/stall"),
        "/stall" => {
            std::thread::sleep(Duration::from_secs(2));
            html("too late")
        }
        _ => html("home"),
    });
    let dir = TestDir::new("browser-redirect-timeout");
    let plan = project(
        &dir,
        &site,
        &format!(
            r#"
        const page = await vu.page();
        await page.setExtraHTTPHeaders({{ 'X-Test-Nav': 'kept' }});
        await vu.transaction("Home", () => page.goto("{}/start", {{ timeout: 600 }}));
    "#,
            site.base_url()
        ),
        "{ flow: main, loops: 1 }",
    );
    let output = validate(&plan, &[]);
    let events = lines(&output);
    let requests: Vec<_> = events.iter().filter(|e| e["kind"] == "request").collect();
    assert_eq!(
        requests.len(),
        2,
        "{:?}",
        requests
            .iter()
            .map(|e| (&e["name"], &e["error"]))
            .collect::<Vec<_>>()
    );
    assert_eq!(requests[0]["ok"], true);
    let stalled = requests[1];
    assert_eq!(stalled["transaction"], "Home");
    assert_eq!(stalled["url"], format!("{}/stall", site.base_url()));
    assert_eq!(stalled["ok"], false);
    assert!(stalled["error"].as_str().unwrap().contains("timeout"));
    assert!(
        stalled["requestHeaders"]
            .as_str()
            .unwrap()
            .to_lowercase()
            .contains("x-test-nav: kept")
    );
    assert!(stalled["responseHeaders"].as_str().unwrap_or("").is_empty());
    assert!(stalled["responseBody"].is_null());
    assert!((200.0..1500.0).contains(&stalled["ms"].as_f64().unwrap()));
}

#[test]
fn navigation_timeout_click_and_partial_document_with_action_timings_off() {
    if !browser_installed("navigation_timeout_click_and_partial_document_with_action_timings_off") {
        return;
    }
    let site = HttpServer::start(|request| match request.target.as_str() {
        "/home" => html("<a href='/stall'>Results</a>"),
        "/stall" => {
            std::thread::sleep(Duration::from_secs(2));
            html("too late")
        }
        // Keep the connection open with only the first bytes of the body.
        "/partial" => html("<h1>Loading</h1>")
            .header("Content-Length", "4096")
            .header("X-Partial", "yes"),
        _ => Response::ok(""),
    });
    let dir = TestDir::new("browser-click-timeout");
    let plan = project(
        &dir,
        &site,
        &format!(
            r#"
        const page = await vu.page();
        await vu.transaction("Home", () => page.goto("{0}/home"));
        await vu.transaction("Results", () => page.locator("a").click({{timeout: 700}})).catch(() => {{}});
        await vu.transaction("Partial", () => page.goto("{0}/partial", {{timeout: 700}}));
    "#,
            site.base_url()
        ),
        "{ flow: main, loops: 1 }",
    );
    let flow = dir.join("flows/main.ts");
    let script = std::fs::read_to_string(&flow).unwrap();
    std::fs::write(
        &flow,
        script.replace(
            "name: 'main'",
            "name: 'main', overrides: { browser: { actionTimings: false } }",
        ),
    )
    .unwrap();
    let output = validate(&plan, &[]);
    let events = lines(&output);
    let requests: Vec<_> = events.iter().filter(|e| e["kind"] == "request").collect();
    for (name, path) in [("Results", "/stall"), ("Partial", "/partial")] {
        let matching: Vec<_> = requests
            .iter()
            .filter(|e| e["url"] == format!("{}{path}", site.base_url()))
            .collect();
        assert_eq!(
            matching.len(),
            1,
            "{:?}",
            requests
                .iter()
                .map(|e| (&e["name"], &e["error"]))
                .collect::<Vec<_>>()
        );
        let sample = matching[0];
        assert_eq!(sample["transaction"], name);
        assert_eq!(sample["ok"], false, "{sample}");
        assert!(sample["error"].as_str().unwrap().contains("timeout"));
        if path == "/partial" {
            assert!(
                sample["responseHeaders"]
                    .as_str()
                    .unwrap()
                    .to_lowercase()
                    .contains("x-partial: yes")
            );
        }
    }
    let click = events
        .iter()
        .find(|e| e["kind"] == "transaction" && e["name"] == "Results")
        .unwrap();
    assert!(
        click["screenshot"]["base64"].is_string(),
        "{}",
        click["error"]
    );
}

/// Each call that waits for a navigation reports the document that stalled, with action
/// timings on and off, and in transactions of parallel branches; a document the call did not
/// wait for is left alone. The button navigates well after its click returned: a click waits
/// for a navigation it sees.
#[test]
fn navigation_timeouts_report_the_document_the_call_waited_for() {
    if !browser_installed("navigation_timeouts_report_the_document_the_call_waited_for") {
        return;
    }
    let site = HttpServer::start(|request| match request.target.as_str() {
        "/home" => {
            html("<button onclick=\"setTimeout(() => location = '/stall?url', 300)\">Go</button>")
        }
        "/frame" => html("<iframe name='inner'></iframe>"),
        target if target.starts_with("/stall") => {
            std::thread::sleep(Duration::from_secs(3));
            html("too late")
        }
        // Its body never ends: the page is there, and keeps loading.
        target if target.starts_with("/partial") => {
            html("<iframe name='inner'></iframe>").header("Content-Length", "4096")
        }
        _ => Response::ok(""),
    });
    for timings in [true, false] {
        let dir = TestDir::new("browser-waited-timeout");
        let plan = project(
            &dir,
            &site,
            &format!(
                r#"
        const site = "{}";
        const page = await vu.page();
        await page.goto(site + "/home");
        await vu.transaction("waitForURL", async () => {{
            await page.locator("button").click();
            await page.waitForURL("**/stall?url", {{ timeout: 1200 }});
        }}).catch(() => {{}});
        await vu.transaction("load state", async () => {{
            await page.goto(site + "/partial?load", {{ waitUntil: "commit" }});
            await page.waitForLoadState("load", {{ timeout: 700 }});
        }}).catch(() => {{}});
        await vu.transaction("not waited for", async () => {{
            await page.goto(site + "/partial?other", {{ waitUntil: "commit" }});
            await page.waitForNavigation({{ timeout: 500 }}).catch(() => {{}});
            await page.locator("iframe").waitFor({{ state: "attached" }});
            await page.frame("inner").goto(site + "/stall?frame", {{ timeout: 500 }}).catch(() => {{}});
        }});
        const other = await page.context().newPage();
        await vu.parallel([
            () => vu.transaction("A", () => page.goto(site + "/stall?a", {{ timeout: 700 }})).catch(() => {{}}),
            () => vu.transaction("B", () => other.goto(site + "/stall?b", {{ timeout: 700 }})).catch(() => {{}}),
        ]);
    "#,
                site.base_url()
            ),
            "{ flow: main, loops: 1 }",
        );
        let flow = dir.join("flows/main.ts");
        let script = std::fs::read_to_string(&flow).unwrap();
        std::fs::write(
            &flow,
            script.replace(
                "name: 'main'",
                &format!("name: 'main', overrides: {{ browser: {{ actionTimings: {timings} }} }}"),
            ),
        )
        .unwrap();
        let output = validate(&plan, &[]);
        let events = lines(&output);
        let mut timed_out: Vec<_> = events
            .iter()
            .filter(|e| e["kind"] == "request")
            .filter(|e| {
                e["error"]
                    .as_str()
                    .is_some_and(|e| e.contains("Navigation timeout"))
            })
            .map(|e| {
                e["url"]
                    .as_str()
                    .unwrap()
                    .trim_start_matches(&site.base_url())
                    .to_owned()
            })
            .collect();
        timed_out.sort();
        assert_eq!(
            timed_out,
            ["/partial?load", "/stall?a", "/stall?b", "/stall?url"],
            "action timings {timings}: {}",
            describe(&output)
        );
    }
}

/// A URL wait expiring must leave another navigation free to finish normally,
/// both before its headers arrive and while its body is still streaming.
#[test]
fn navigation_timeout_ignores_unrelated_url_before_and_after_headers() {
    if !browser_installed("navigation_timeout_ignores_unrelated_url_before_and_after_headers") {
        return;
    }
    let site = site();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        use std::io::BufRead;
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut stream = stream;
                let mut reader = std::io::BufReader::new(&stream);
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() || line.is_empty() {
                    return;
                }
                let early = line.starts_with("GET /early ");
                if !early && !line.starts_with("GET /late ") {
                    return;
                }
                let headers = b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 4\r\nConnection: close\r\n\r\n";
                if early {
                    let _ = stream.write_all(headers);
                }
                std::thread::sleep(Duration::from_millis(1200));
                if !early {
                    let _ = stream.write_all(headers);
                }
                let _ = stream.write_all(b"done");
            });
        }
    });
    for timings in [true, false] {
        let dir = TestDir::new("browser-unrelated-url");
        let plan = project(
            &dir,
            &site,
            &format!(
                r#"
        const page = await vu.page();
        for (const path of ['late', 'early']) {{
            await page.goto('{}/');
            await vu.transaction(path, async () => {{
                await page.evaluate(url => {{ setTimeout(() => location.href = url, 100); }}, 'http://{addr}/' + path);
                let calls = 0;
                const predicate = url => {{ calls++; return url.pathname === '/expected'; }};
                const target = {timings} ? '**/expected' : path === 'early' ? /expected$/ : predicate;
                const expired = await page.waitForURL(target, {{ timeout: 600 }})
                    .then(() => false, e => e.name === 'TimeoutError');
                if (!expired) throw new Error('expected a URL timeout');
                if (target === predicate && calls !== 1) throw new Error('predicate replayed');
                await page.waitForURL('**/' + path, {{timeout: 5000}});
            }});
        }}
    "#,
                site.base_url()
            ),
            "{ flow: main, loops: 1 }",
        );
        let flow = dir.join("flows/main.ts");
        let script = std::fs::read_to_string(&flow).unwrap();
        std::fs::write(
            &flow,
            script.replace(
                "name: 'main'",
                &format!("name: 'main', overrides: {{ browser: {{ actionTimings: {timings} }} }}"),
            ),
        )
        .unwrap();
        let output = validate(&plan, &[]);
        let events = lines(&output);
        for path in ["late", "early"] {
            let url = format!("http://{addr}/{path}");
            let mut requests = events
                .iter()
                .filter(|e| e["kind"] == "request" && e["url"] == url);
            let sample = requests
                .next()
                .unwrap_or_else(|| panic!("missing {path}: {}", describe(&output)));
            assert!(requests.next().is_none(), "duplicate {path}");
            assert_eq!(sample["transaction"], path);
            assert_eq!(
                sample["ok"], true,
                "{path}, timings {timings}: {}",
                sample["error"]
            );
            assert_eq!(sample["status"], 200);
            assert!(
                events
                    .iter()
                    .any(|e| e["kind"] == "transaction" && e["name"] == path && e["ok"] == true),
                "{}",
                describe(&output)
            );
        }
    }
}

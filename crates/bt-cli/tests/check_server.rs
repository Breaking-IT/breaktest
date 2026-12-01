//! `bt check-server`: Studio's project check, asked of the engine process it keeps running.
//! Its replies hold the diagnostics byte for byte as the check gives them in-process (what
//! Studio's interface received when Studio still evaluated configurations itself).
use bt_plan::check_server::{Reply, Request};
use bt_test_support::TestDir;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

struct Server {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Server {
    fn start() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_bt"))
            .arg("check-server")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            input: child.stdin.take().unwrap(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
        }
    }

    fn ask(&mut self, plan: &Path, buffers: &[(&Path, &str)], tests: bool) -> String {
        let request = Request {
            plan: plan.to_owned(),
            buffers: buffers
                .iter()
                .map(|(file, text)| (file.to_path_buf(), text.to_string()))
                .collect(),
            tests,
        };
        writeln!(self.input, "{}", serde_json::to_string(&request).unwrap()).unwrap();
        let mut reply = String::new();
        self.output.read_line(&mut reply).unwrap();
        assert!(reply.ends_with('\n'), "{reply}");
        reply.trim_end().to_owned()
    }
}

/// What Studio's interface got from the check inside Studio: these diagnostics as JSON.
fn in_process(plan: &Path, buffers: &[(&Path, &str)]) -> (usize, String) {
    let found = bt_check::diagnostics(
        plan,
        buffers
            .iter()
            .map(|(file, text)| (file.to_path_buf(), text.to_string()))
            .collect(),
    );
    (found.len(), serde_json::to_string(&found).unwrap())
}

const FLOW: &str = "import { flow } from 'breaktest';
export default flow({ name: 'Browse' }, async (vu) => {
  await vu.get('/', { name: 'Home', id: 'home' });
  await vu.get('/cart', { name: 'Cart', id: 'cart' });
});
";

fn config(profile: &str) -> String {
    format!(
        "import {{ defineProject }} from 'breaktest';
import browse from './flows/browse';
export default defineProject({{
  name: 'Shop',
  profiles: {{ local: {{ default: true, http: {{ baseUrl: 'http://localhost:1' }} }} }},
  tests: {{
    smoke: {{ duration: '1s', profile: '{profile}', flows: [{{ flow: browse, loops: 1 }}] }},
    load: {{ duration: '1m', profile: 'local', flows: [{{ flow: browse, stages: [{{ users: 2, ramp: '1s' }}] }}] }},
  }},
}});
"
    )
}

fn project(dir: &Path) -> (PathBuf, PathBuf) {
    std::fs::create_dir_all(dir.join("flows")).unwrap();
    let plan = dir.join("breaktest.config.ts");
    let flow = dir.join("flows/browse.ts");
    std::fs::write(&plan, config("local")).unwrap();
    std::fs::write(&flow, FLOW).unwrap();
    // A recording no request names: a warning that names a file of the project's store.
    std::fs::create_dir_all(dir.join("recorded")).unwrap();
    std::fs::write(
        dir.join("recorded/left-over.json"),
        r#"{"version": 1, "id": "left-over", "request": {"method": "GET", "url": "http://localhost:1/old"}, "response": {"status": 200}}"#,
    )
    .unwrap();
    (plan, flow)
}

#[test]
fn the_server_gives_the_diagnostics_of_the_check_itself_edit_after_edit() {
    let dir = TestDir::new("cli-check-server");
    let (plan, flow) = project(&dir);
    let unknown_profile = config("elsewhere");
    let throws = format!("{}throw new Error('not today');\n", config("local"));
    let syntax = FLOW.replace("async (vu) => {", "async (vu) => {{");
    let duplicate = FLOW.replace("id: 'cart'", "id: 'home'");
    let missing = config("local").replace("./flows/browse", "./flows/absent");
    // The edits of a session, in order: the server keeps its parsed modules between them,
    // and a module is checked again after it changed and after it changed back.
    let edits: Vec<(&str, Vec<(&Path, &str)>)> = vec![
        ("saved", vec![]),
        ("unknown profile", vec![(&plan, &unknown_profile)]),
        ("saved again", vec![]),
        ("configuration throws", vec![(&plan, &throws)]),
        ("syntax error in a flow", vec![(&flow, &syntax)]),
        ("duplicate id", vec![(&flow, &duplicate)]),
        ("unresolved import", vec![(&plan, &missing)]),
        (
            "two unsaved files",
            vec![(&plan, &unknown_profile), (&flow, &duplicate)],
        ),
        ("saved at the end", vec![]),
    ];
    let mut server = Server::start();
    let saved = in_process(&plan, &[]).1;
    let mut with_problems = 0;
    for (edit, buffers) in &edits {
        let (count, expected) = in_process(&plan, buffers);
        let reply = server.ask(&plan, buffers, false);
        // The diagnostics as the check wrote them; and, where the configuration resolved, that
        // none of its flows drives a browser.
        let browser = r#","browser":{"flows":[],"tests":[]}"#;
        let bare = reply
            .strip_suffix(&format!("{browser}}}"))
            .map(|r| format!("{r}}}"));
        assert_eq!(
            bare.as_deref().unwrap_or(&reply),
            format!(r#"{{"diagnostics":{expected}}}"#),
            "{edit}"
        );
        if *edit != "saved" && !edit.starts_with("saved ") {
            // Each edit shows a problem of its own; the saved project only its orphaned
            // recording.
            assert_ne!(expected, saved, "{edit}");
            with_problems += 1;
        } else {
            assert_eq!(count, 1, "{edit}: {expected}");
            assert!(saved.contains("orphaned-recording"), "{saved}");
            assert_eq!(expected, saved, "{edit}");
        }
    }
    assert_eq!(with_problems, 6);

    // The tests of a configuration, for the k6 import; else why it does not resolve.
    assert_eq!(
        server.ask(&plan, &[], true),
        r#"{"tests":["smoke","load"]}"#
    );
    let failed: Reply<serde_json::Value> =
        serde_json::from_str(&server.ask(&plan, &[(&plan, &throws)], true)).unwrap();
    assert_eq!(
        failed.error,
        Some(bt_check::test_names(&plan, [(plan.clone(), throws.clone())].into()).unwrap_err())
    );
    assert!(failed.error.unwrap().contains("not today"));

    // A line that is no request is answered, and the server goes on.
    writeln!(server.input, "what").unwrap();
    let mut refused = String::new();
    server.output.read_line(&mut refused).unwrap();
    assert!(
        refused.starts_with(r#"{"error":"not a check request"#),
        "{refused}"
    );
    assert_eq!(
        server.ask(&plan, &[], false),
        format!(
            r#"{{"diagnostics":{},"browser":{{"flows":[],"tests":[]}}}}"#,
            in_process(&plan, &[]).1
        )
    );

    // Studio ending closes the server's input, which ends it.
    drop(server.input);
    assert!(server.child.wait().unwrap().success());
}

/// Which flows drive a browser, as Studio reads it from the check: a flow that calls `vu.page()`
/// itself, one that does through a helper module, and one that runs a step of another flow
/// (imported from that flow's module, as an imported script's call of another flow is). An
/// HTTP flow is none of them, also when the profile has browser settings.
#[test]
fn a_check_says_which_flows_and_tests_drive_a_browser() {
    let dir = TestDir::new("cli-check-server-browser");
    let (plan, _) = project(&dir);
    std::fs::create_dir_all(dir.join("steps")).unwrap();
    for (file, text) in [
        (
            "flows/shop.ts",
            "import { flow, type VU } from 'breaktest';\nexport async function openShop(vu: VU) {\n  const page = await vu.page();\n  await page.goto('/');\n}\nexport default flow({ name: 'Shop' }, async (vu) => {\n  await openShop(vu);\n});\n",
        ),
        (
            "steps/browser.ts",
            "import type { VU } from 'breaktest';\nexport async function signIn(vu: VU) {\n  const page = await vu.page();\n  await page.goto('/login');\n}\n",
        ),
        (
            "flows/helped.ts",
            "import { flow } from 'breaktest';\nimport { signIn } from '../steps/browser';\nexport default flow({ name: 'Helped' }, async (vu) => {\n  await signIn(vu);\n});\n",
        ),
        (
            "flows/chained.ts",
            "import { flow } from 'breaktest';\nimport { openShop } from './shop';\nexport default flow({ name: 'Chained' }, async (vu) => {\n  await vu.get('/api');\n  await openShop(vu);\n});\n",
        ),
    ] {
        std::fs::write(dir.join(file), text).unwrap();
    }
    let config = config("local")
        .replace(
            "import browse from './flows/browse';",
            "import browse from './flows/browse';\nimport shop from './flows/shop';\nimport helped from './flows/helped';\nimport chained from './flows/chained';",
        )
        .replace(
            "http: { baseUrl: 'http://localhost:1' }",
            "http: { baseUrl: 'http://localhost:1' }, browser: { viewport: { width: 1280, height: 720 } }",
        )
        .replace(
            "flows: [{ flow: browse, loops: 1 }]",
            "flows: [{ flow: browse, loops: 1 }, { flow: shop, loops: 1 }, { flow: helped, loops: 1 }, { flow: chained, loops: 1 }]",
        );
    let mut server = Server::start();
    let reply: Reply<serde_json::Value> =
        serde_json::from_str(&server.ask(&plan, &[(&plan, &config)], false)).unwrap();
    let mut browser = reply.browser.expect("browser use");
    browser.flows.sort();
    assert_eq!(
        browser.flows,
        [
            "flows/chained.ts#default",
            "flows/helped.ts#default",
            "flows/shop.ts#default"
        ]
    );
    assert_eq!(browser.tests, ["smoke"]);
    // Without a browser flow the lists are empty: Studio knows no flow needs a browser.
    let reply: Reply<serde_json::Value> =
        serde_json::from_str(&server.ask(&plan, &[], false)).unwrap();
    let browser = reply
        .browser
        .expect("browser use of a configuration that resolved");
    assert!(browser.flows.is_empty() && browser.tests.is_empty());
    // A configuration that does not resolve says nothing: which flows drive one is not known.
    let broken = config.replace("{ flow: chained, loops: 1 }", "{ flow: nowhere, loops: 1 }");
    let reply: Reply<serde_json::Value> =
        serde_json::from_str(&server.ask(&plan, &[(&plan, &broken)], false)).unwrap();
    assert!(reply.browser.is_none());
}

/// Studio quits or closes its window while a check runs: every pipe it held closes before the
/// reply is written. The server ends quietly instead of panicking on its standard error.
#[test]
fn the_server_ends_quietly_when_studio_goes_away_mid_check() {
    let dir = TestDir::new("cli-check-server-gone");
    let (plan, _) = project(&dir);
    let mut child = Command::new(env!("CARGO_BIN_EXE_bt"))
        .arg("check-server")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let request = Request {
        plan: plan.clone(),
        buffers: Default::default(),
        tests: false,
    };
    let mut input = child.stdin.take().unwrap();
    writeln!(input, "{}", serde_json::to_string(&request).unwrap()).unwrap();
    drop(child.stdout.take());
    drop(child.stderr.take());
    drop(input);
    let status = child.wait().unwrap();
    assert!(status.success(), "{status:?}");
}

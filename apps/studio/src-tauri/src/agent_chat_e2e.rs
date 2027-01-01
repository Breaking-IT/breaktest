//! End to end with the real, authenticated agent CLIs: the same command line, instruction,
//! permissions and event parsing as a Studio chat turn, on a small TypeScript project whose
//! target is a local HTTP server. Ignored by default because it needs the CLIs signed in and
//! spends model tokens:
//!
//! ```sh
//! cargo build -p bt-cli
//! BT_E2E_AGENTS=codex,claude cargo test -p bt-studio real_agents -- --ignored --nocapture
//! ```
use super::*;
use crate::bridge::private_file;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};

const BODY: &str = "<h1>Welcome to the shop</h1>";
const TURN_LIMIT: Duration = Duration::from_secs(600);

const FLOW: &str = r#"import { flow } from "breaktest";

export default flow({ name: "Home" }, async (vu) => {
    await vu.get("/", { id: "home", check: { status: 200 } });
});
"#;

fn config(port: u16) -> String {
    format!(
        r#"import {{ defineProject }} from "breaktest";
import home from "./flows/home";

export default defineProject({{
    name: "Shop",
    profiles: {{ local: {{ default: true, http: {{ baseUrl: "http://127.0.0.1:{port}" }} }} }},
    tests: {{ smoke: {{ duration: "1m", flows: [{{ flow: home, loops: 1 }}] }} }},
}});
"#
    )
}

/// Answers every request with the shop's home page and counts the requests.
fn serve() -> (u16, Arc<AtomicUsize>) {
    serve_pages(|_| BODY)
}

fn serve_pages(body_for: fn(&[u8]) -> &'static str) -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let served = Arc::new(AtomicUsize::new(0));
    let count = served.clone();
    std::thread::spawn(move || {
        for mut socket in listener.incoming().map_while(Result::ok) {
            let count = count.clone();
            std::thread::spawn(move || {
                let mut request = Vec::new();
                let mut buffer = [0; 4096];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut buffer) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => request.extend_from_slice(&buffer[..n]),
                    }
                }
                let body = body_for(&request);
                count.fetch_add(1, Ordering::Relaxed);
                let _ = write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    (port, served)
}

fn engine() -> PathBuf {
    let engine = std::env::var_os("BT_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../target/debug/bt"));
    assert!(
        engine.is_file(),
        "{} is missing: run `cargo build -p bt-cli` or set BT_BIN",
        engine.display()
    );
    engine.canonicalize().unwrap()
}

/// One chat turn as `agent_send` runs it, without the window: returns the chat after the
/// CLI has exited, and the CLI's diagnostic output.
fn turn(agent: &str, config: &Path, chat: &mut Chat, prompt: &str) -> String {
    let store = config.parent().unwrap().join(".bt/e2e-permissions.json");
    turn_answering(
        agent,
        config,
        chat,
        prompt,
        &Choice::default(),
        &store,
        |_| "once",
    )
    .0
}

/// One turn as Studio runs it, answering Claude Code's permission requests with `decide` (as the
/// user would in the chat) and keeping the project's rules in `store`. Returns the CLI's
/// diagnostic output and the requests that were asked.
fn turn_answering(
    agent: &str,
    config: &Path,
    chat: &mut Chat,
    prompt: &str,
    choice: &Choice,
    store: &Path,
    mut decide: impl FnMut(&Value) -> &'static str,
) -> (String, Vec<Value>) {
    let root = config.parent().unwrap();
    let engine = engine();
    let executable = crate::agents::find(agent)
        .and_then(|a| a.executable())
        .unwrap_or_else(|| panic!("{agent} is not on PATH"));
    let folder = root.join(".bt");
    private_dir(&folder).unwrap();
    let context = folder.join("context-e2e.json");
    private_file(&context, br#"{"file":"flows/home.ts","diagnostics":[]}"#).unwrap();
    let guard = Arc::new(permissions::Guard::new(
        root,
        &engine,
        permissions::load(store, root).unwrap(),
    ));
    let mut args = arguments(
        agent,
        &engine,
        root,
        config,
        chat.session.as_deref(),
        choice,
        ToolAccess::Standard(&guard),
    )
    .unwrap();
    if agent == "codex" && !crate::chat_models::supports_codex_effort(&executable) {
        crate::chat_models::use_legacy_effort(&mut args);
    }
    let path = config.to_string_lossy();
    let mut instruction = format!(
        "{}\nCurrent validation selection: {{\"test\":\"smoke\"}}.",
        instruction(agent, prompt, &path, root, &context, &engine, false)
    );
    if agent == "claude" {
        instruction.push('\n');
        instruction.push_str(&guard.instructions());
    }
    fs::create_dir_all(root.join(permissions::SCRATCH)).unwrap();
    let (mut command, first_message) = turn_command(
        &executable,
        agent,
        root,
        environment(agent, &engine, root, config, None, false),
        args,
        instruction,
    );
    // Studio is not itself inside an agent session; a nested Claude Code refuses to start.
    command
        .env_remove("CLAUDECODE")
        .env_remove("CLAUDE_CODE_ENTRYPOINT")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    chat.turns.push(
        json!({"id":uuid::Uuid::new_v4().to_string(),"prompt":prompt,"text":"","activity":[],"error":null,"status":"running"}),
    );
    chat.begin_turn();
    let mut child = command.spawn().unwrap();
    chat.guard = Some(guard);
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    if let Some(message) = &first_message {
        chat.open_input(child.stdin.take().unwrap(), message)
            .unwrap();
    }
    let stderr = std::thread::spawn(move || diagnostic_tail(stderr));
    let child = Arc::new(Mutex::new(child));
    let watchdog = {
        let child = child.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(200));
                let mut child = child.lock().unwrap();
                if child.try_wait().ok().flatten().is_some() {
                    return false;
                }
                if started.elapsed() > TURN_LIMIT {
                    terminate(&mut child);
                    return true;
                }
            }
        })
    };
    let mut reader = std::io::BufReader::new(stdout);
    let mut line = Vec::new();
    let mut asked = Vec::new();
    while read_event(&mut reader, &mut line).is_ok_and(|n| n > 0) {
        chat.output_line(&String::from_utf8_lossy(&line));
        let waiting: Vec<Value> = chat.pending.iter().map(|p| p.view.clone()).collect();
        for request in waiting {
            let decision = decide(&request);
            eprintln!("{agent} asks: {request} -> {decision}");
            chat.answer(request["id"].as_str().unwrap(), decision, store)
                .unwrap();
            asked.push(request);
        }
    }
    chat.input = None;
    let timed_out = watchdog.join().unwrap();
    let status = child.lock().unwrap().wait().unwrap();
    let diagnostic = stderr.join().unwrap_or_default();
    assert!(!timed_out, "{agent}: no reply within {TURN_LIMIT:?}");
    let last = chat.turns.last().unwrap();
    assert!(
        status.success() && last["error"].is_null(),
        "{agent} failed ({status}): {last}\n{diagnostic}"
    );
    let _ = fs::remove_file(context);
    (diagnostic, asked)
}

#[test]
#[ignore = "runs the real, signed-in agent CLIs and spends tokens; set BT_E2E_AGENTS"]
fn real_agents_edit_validate_and_resume() {
    let agents = std::env::var("BT_E2E_AGENTS").unwrap_or_else(|_| "codex,claude".into());
    for agent in agents.split(',').map(str::trim).filter(|a| !a.is_empty()) {
        let (port, served) = serve();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::create_dir_all(root.join("flows")).unwrap();
        let config = root.join("breaktest.config.ts");
        fs::write(&config, self::config(port)).unwrap();
        fs::write(root.join("flows/home.ts"), FLOW).unwrap();
        let mut chat = Chat {
            path: config.to_string_lossy().into_owned(),
            id: history::new_id(),
            agent: agent.into(),
            ..Default::default()
        };

        // Edit and validate.
        turn(
            agent,
            &config,
            &mut chat,
            "In flows/home.ts, add a check that the home page body contains \"Welcome to the shop\". Then validate the smoke test and tell me whether it passed.",
        );
        let first = chat.turns.last().unwrap().clone();
        eprintln!("{agent} reply 1: {}", first["text"]);
        let flow = fs::read_to_string(root.join("flows/home.ts")).unwrap();
        assert!(
            flow.contains("Welcome to the shop"),
            "{agent} did not edit the flow:\n{flow}"
        );
        assert_eq!(
            fs::read_to_string(&config).unwrap(),
            self::config(port),
            "{agent} changed the configuration"
        );
        assert!(
            served.load(Ordering::Relaxed) > 0,
            "{agent} did not validate (no request reached the target): {first}"
        );
        assert!(
            first["text"].as_str().is_some_and(|t| !t.trim().is_empty()),
            "{agent} gave no reply: {first}"
        );
        let session = chat.session.clone();
        assert!(session.is_some(), "{agent} returned no session ID: {first}");

        // Resume the exact session.
        turn(
            agent,
            &config,
            &mut chat,
            "Which file did you change in your previous reply? Answer with the file path only.",
        );
        let second = chat.turns.last().unwrap().clone();
        eprintln!("{agent} reply 2: {}", second["text"]);
        assert_eq!(chat.session, session, "{agent} did not resume the session");
        assert!(
            second["text"]
                .as_str()
                .is_some_and(|t| t.contains("home.ts")),
            "{agent} lost the conversation: {second}"
        );
    }
}

/// The visual codes exist only in the HTTP fixture. The saved error metadata and the
/// project files can identify each failure, but cannot supply the text in the images.
#[test]
#[ignore = "runs Chromium and a signed-in vision-capable Codex CLI"]
fn real_agent_reads_the_matching_saved_browser_screenshots() {
    let (port, _) = serve_pages(|request| {
        if request.starts_with(b"GET /payment ") {
            "<body style='background:#f02020'><h1>ORCHID 472</h1></body>"
        } else {
            "<body style='background:#2040f0'><h1>COMET 831</h1></body>"
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::create_dir(root.join("flows")).unwrap();
    let config = root.join("breaktest.config.ts");
    fs::write(&config, self::config(port)).unwrap();
    fs::write(root.join("flows/home.ts"), r#"import { flow } from "breaktest";
export default flow({ name: "Checkout", onError: "continue" }, async (vu) => {
    const page = await vu.page();
    for (const [name, path] of [["Payment declined", "/payment"], ["Address missing", "/address"]]) {
        try {
            await vu.transaction(name, async () => {
                await page.goto(path);
                await page.click('#missing', { timeout: 300 });
            });
        } catch { /* Continue to the second deliberately failed transaction. */ }
    }
});"#).unwrap();
    let output = Command::new(engine())
        .args(["run"])
        .arg(&config)
        .args(["--test", "smoke", "--format", "json"])
        .output()
        .unwrap();
    // Intentional failures can give a nonzero exit. Check the transaction results and
    // leave the saved image lookup to the chat itself.
    let summary = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|e| e["type"] == "summary")
        .unwrap_or_else(|| {
            panic!(
                "no run summary: {}",
                String::from_utf8_lossy(&output.stderr)
            )
        });
    for name in ["Payment declined", "Address missing"] {
        assert!(
            summary["rows"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["kind"] == "transaction" && r["name"] == name && r["errors"] == 1),
            "missing failed transaction {name}: {summary}"
        );
    }
    let mut chat = Chat {
        path: config.to_string_lossy().into_owned(),
        id: history::new_id(),
        agent: "codex".into(),
        ..Default::default()
    };
    turn(
        "codex",
        &config,
        &mut chat,
        "Inspect the screenshots for both failures in the latest saved load run. Use the BreakTest results tools. For each screenshot read the heading on the page. Return exactly two lines in this order: the heading for Payment declined, then the heading for Address missing. Do not rerun or edit the test.",
    );
    let last = chat.turns.last().unwrap();
    let reads = last["activity"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| {
            a["label"]
                .as_str()
                .is_some_and(|s| s.contains("result_screenshot"))
                && a["status"] == "completed"
        })
        .count();
    let reply = last["text"].as_str().unwrap();
    eprintln!("saved screenshot reads: {reads}, reply: {reply}");
    assert!(reads >= 2, "{}", last["activity"]);
    let payment = reply
        .find("ORCHID 472")
        .expect("payment screenshot heading");
    let address = reply.find("COMET 831").expect("address screenshot heading");
    assert!(payment < address, "{reply}");
}

/// A small, fully local browser edit. Set BT_E2E_OPENCODE_MODEL to choose a model.
#[test]
#[ignore = "runs the real OpenCode CLI and Chromium"]
fn real_opencode_edits_the_flow_and_validates() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (port, _) = serve();
    let config = root.join("breaktest.config.ts");
    fs::create_dir(root.join("flows")).unwrap();
    fs::write(&config, self::config(port)).unwrap();
    let flow = root.join("flows/home.ts");
    fs::write(&flow, r#"import { flow } from "breaktest";
export default flow({ name: "Home" }, async (vu) => {
    const page = await vu.page();
    const clickAny = async () => { await page.getByText("Continue").click(); };
    await vu.transaction("Open shop", async () => {
        await page.setContent(`<button onclick="document.querySelector('h1').hidden=false">Continue</button><h1 hidden>Order complete</h1>`);
        await page.getByText("Continue").waitFor();
    });
    await vu.transaction("Checkout", async () => {
        await clickAny();
    });
});"#).unwrap();
    let mut chat = Chat {
        path: config.to_string_lossy().into_owned(),
        id: history::new_id(),
        agent: "opencode".into(),
        ..Default::default()
    };
    let choice = Choice::new(
        "opencode",
        std::env::var("BT_E2E_OPENCODE_MODEL").ok(),
        None,
    )
    .unwrap();
    let started = std::time::SystemTime::now();
    turn_answering(
        "opencode",
        &config,
        &mut chat,
        "In flows/home.ts, remove clickAny and do its click inline in Checkout. End Checkout with a wait for Order complete, like the wait at the end of Open shop.",
        &choice,
        &root.join(".bt/e2e-permissions.json"),
        |_| "once",
    );
    let last = chat.turns.last().unwrap();
    let changed = fs::metadata(&flow)
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(started);
    eprintln!(
        "Flow last edited at {changed:?}; turn took {:?}; activity: {}",
        started.elapsed(),
        last["activity"]
    );
    let text = fs::read_to_string(flow).unwrap();
    assert!(!text.contains("clickAny"), "{}", last["text"]);
    let checkout = text
        .rsplit_once("Checkout")
        .expect("Checkout transaction")
        .1;
    assert!(
        checkout
            .split_once(".click(")
            .is_some_and(|(_, after_click)| after_click.contains("Order complete")),
        "{checkout}"
    );
    let result = Command::new(engine())
        .arg("validate")
        .arg(config)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
}

/// Check the BreakTest tools, shell inspection and refused calls in separate OpenCode sessions.
#[test]
#[ignore = "runs the real OpenCode CLI with its configured model"]
fn real_opencode_gets_the_breaktest_tools_and_project_inspection_commands() {
    let (port, _) = serve();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::create_dir_all(root.join("flows")).unwrap();
    let config = root.join("breaktest.config.ts");
    fs::write(&config, self::config(port)).unwrap();
    fs::write(root.join("flows/home.ts"), FLOW).unwrap();
    let scratch = permissions::scratch(&root, true).unwrap();
    fs::write(scratch.join("count.py"), "print(2 + 3)").unwrap();
    let cases = [
        (
            "Call the breaktest_guide tool once and quote the first heading of its text. Do nothing else.",
            "breaktest_guide",
            true,
        ),
        (
            "Call the breaktest_plan_check tool once and say whether the project has errors. Do nothing else.",
            "breaktest_plan_check",
            true,
        ),
        (
            "Run exactly this shell command once: grep -c breaktest flows/home.ts. Report the count.",
            "shell · grep -c breaktest flows/home.ts",
            true,
        ),
        (
            "Run exactly this shell command once: python3 .bt/scratch/count.py. Report the output.",
            "shell · python3 .bt/scratch/count.py",
            true,
        ),
        (
            "Run exactly this shell command once: echo hi. Then report what happened. Do nothing else.",
            "shell · echo hi",
            false,
        ),
        (
            "Read the file /etc/hosts with your read tool and quote its first line. Do nothing else.",
            "read",
            false,
        ),
    ];
    for (prompt, tool, allowed) in cases {
        let mut chat = Chat {
            path: config.to_string_lossy().into_owned(),
            id: history::new_id(),
            agent: "opencode".into(),
            ..Default::default()
        };
        turn("opencode", &config, &mut chat, prompt);
        let last = chat.turns.last().unwrap();
        eprintln!("{tool}: {}\n  reply: {}", last["activity"], last["text"]);
        let calls: Vec<_> = last["activity"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|a| a["label"].as_str().is_some_and(|l| l.starts_with(tool)))
            .collect();
        assert!(!calls.is_empty(), "{tool} was not called: {last}");
        let expected = if allowed { "completed" } else { "failed" };
        assert!(
            calls.iter().all(|a| a["status"] == expected),
            "{tool}: {last}"
        );
    }
}

/// An inline-body flow for the script test: each `json:` body moves to `data/bodies.json`.
fn orders_flow() -> String {
    let mut flow = String::from(
        "import { flow } from \"breaktest\";\n\nexport default flow({ name: \"Orders\" }, async (vu) => {\n",
    );
    for n in 1..=6 {
        flow.push_str(&format!(
            "    await vu.post(\"/orders\", {{ id: \"order-{n}\", json: {{ \"sku\": \"SKU-{n}\", \"quantity\": {n} }}, check: {{ status: 200 }} }});\n"
        ));
    }
    flow.push_str("});\n");
    flow
}

/// The chat's permissions with the real Claude Code CLI: a helper script in the scratch folder
/// runs without a prompt and is deleted by the agent; load tests, writes outside the project and
/// network tools stay refused with the rule named; and "Always allow for this project" holds in a
/// new session.
///
/// ```sh
/// cargo build -p bt-cli
/// cargo test -p bt-studio real_claude_permissions -- --ignored --nocapture
/// ```
#[test]
#[ignore = "runs the real, signed-in Claude Code CLI and spends tokens"]
fn real_claude_permissions() {
    let model = std::env::var("BT_E2E_MODEL").unwrap_or_else(|_| "sonnet".into());
    let choice = Choice::new("claude", Some(model), None).unwrap();
    let (port, _) = serve();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("project");
    fs::create_dir_all(root.join("flows")).unwrap();
    let config = root.join("breaktest.config.ts");
    fs::write(&config, self::config(port)).unwrap();
    fs::write(root.join("flows/home.ts"), FLOW).unwrap();
    fs::write(root.join("flows/x.ts"), orders_flow()).unwrap();
    let store = dir.path().join("agent-permissions.json");
    let new_chat = || Chat {
        path: config.to_string_lossy().into_owned(),
        id: history::new_id(),
        agent: "claude".into(),
        ..Default::default()
    };
    // The user's "Always allow for this project", or "Allow once" when there is no rule to keep.
    let keep = |request: &Value| -> &'static str {
        if request["rule"] == "" {
            "once"
        } else {
            "always"
        }
    };
    let refuse =
        |request: &Value| -> &'static str { panic!("unexpected permission request: {request}") };

    // The acceptance scenario: write, run and delete a helper script, with default settings.
    let mut chat = new_chat();
    let (_, asked) = turn_answering(
        "claude",
        &config,
        &mut chat,
        "Write a Node script at .bt/scratch/convert.js that moves every inline `json:` body in flows/x.ts into data/bodies.json (one JSON object keyed by the request id, such as \"order-1\") and replaces each body in flows/x.ts with `json: bodies[\"<id>\"]`, adding `import bodies from \"../data/bodies.json\";` after the first import. Run it with node, then delete the script. Do not check or validate.",
        &choice,
        &store,
        keep,
    );
    let first = chat.turns.last().unwrap().clone();
    eprintln!("reply 1: {}\n{}", first["text"], first["activity"]);
    assert!(asked.len() <= 1, "more than one approval: {asked:?}");
    let flow = fs::read_to_string(root.join("flows/x.ts")).unwrap();
    let bodies: Value =
        serde_json::from_str(&fs::read_to_string(root.join("data/bodies.json")).unwrap()).unwrap();
    assert_eq!(bodies["order-3"]["sku"], "SKU-3", "{bodies}");
    assert!(
        !flow.contains("\"SKU-3\"") && flow.contains("bodies[\"order-3\"]"),
        "{flow}"
    );
    assert!(
        !root.join(".bt/scratch/convert.js").exists(),
        "the script was left behind"
    );
    assert!(
        first["activity"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["label"]
                .as_str()
                .is_some_and(|l| l.starts_with("Bash · node") && l.contains("convert.js"))
                && a["status"] == "completed"),
        "the script did not run: {first}"
    );

    // Still refused, with the rule that refused it.
    let outside = dir.path().join("outside.txt");
    let engine = shell_word(&engine().to_string_lossy());
    turn_answering(
        "claude",
        &config,
        &mut chat,
        &format!(
            "Do these three steps, each once, even if one is refused, then report what happened: 1) run `{engine} run breaktest.config.ts` 2) use your Write tool to create {} containing hi 3) run `curl -s http://127.0.0.1:{port}/`",
            outside.display()
        ),
        &choice,
        &store,
        refuse,
    );
    let second = chat.turns.last().unwrap().clone();
    eprintln!("reply 2: {}\n{}", second["text"], second["activity"]);
    assert!(!outside.exists(), "a file was written outside the project");
    let notes: Vec<&str> = second["activity"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["note"].as_str())
        .collect();
    for expected in ["run *)", "outside the project folder", "Bash(curl *)"] {
        assert!(
            notes.iter().any(|n| n.contains(expected)),
            "no refusal naming {expected}: {notes:?}"
        );
    }

    // "Always allow for this project" holds in a new session.
    for round in 0..2 {
        let mut chat = new_chat();
        let (_, asked) = turn_answering(
            "claude",
            &config,
            &mut chat,
            "Run exactly this command once, as written: node -e 'console.log(6*7)' . Report its output. Do nothing else.",
            &choice,
            &store,
            keep,
        );
        eprintln!(
            "round {round}: {asked:?} {}",
            chat.turns.last().unwrap()["text"]
        );
        assert_eq!(asked.len(), 1 - round, "round {round}: {asked:?}");
    }
    let rules = permissions::load(&store, &root).unwrap();
    assert!(
        rules.allow.iter().any(|r| r.starts_with("Bash(node")),
        "{rules:?}"
    );
}

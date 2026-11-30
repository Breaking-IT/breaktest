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
                count.fetch_add(1, Ordering::Relaxed);
                let _ = write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{BODY}",
                    BODY.len()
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
    let root = config.parent().unwrap();
    let engine = engine();
    let executable = crate::agents::find(agent)
        .and_then(|a| a.executable())
        .unwrap_or_else(|| panic!("{agent} is not on PATH"));
    let folder = root.join(".bt");
    private_dir(&folder).unwrap();
    let context = folder.join("context-e2e.json");
    private_file(&context, br#"{"file":"flows/home.ts","diagnostics":[]}"#).unwrap();
    let args = arguments(
        agent,
        &engine,
        root,
        config,
        chat.session.as_deref(),
        &Default::default(),
    )
    .unwrap();
    let path = config.to_string_lossy();
    let instruction = format!(
        "{}\nCurrent validation selection: {{\"test\":\"smoke\"}}.",
        instruction(agent, prompt, &path, root, &context, &engine)
    );
    let (mut command, first_message) =
        turn_command(&executable, agent, &engine, root, config, args, instruction);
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
    while read_event(&mut reader, &mut line).is_ok_and(|n| n > 0) {
        chat.output_line(&String::from_utf8_lossy(&line));
    }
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
    diagnostic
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

/// OpenCode reaches the BreakTest server's tools, while the shell beyond a single engine
/// command and files outside the project stay refused. Each prompt is a new session.
#[test]
#[ignore = "runs the real OpenCode CLI with its configured model"]
fn real_opencode_gets_the_breaktest_tools_and_nothing_else() {
    let (port, _) = serve();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::create_dir_all(root.join("flows")).unwrap();
    let config = root.join("breaktest.config.ts");
    fs::write(&config, self::config(port)).unwrap();
    fs::write(root.join("flows/home.ts"), FLOW).unwrap();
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

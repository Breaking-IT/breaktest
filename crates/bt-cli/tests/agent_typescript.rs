//! The agent server of a TypeScript project, run as Studio's chat starts it (`bt mcp --root
//! <folder> --project <config>`), validating against a local test server: the failing check is
//! found, the file is fixed on disk (as the agent does with its own file tools), and the next
//! validation passes.
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn serve_json() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut socket in listener.incoming().flatten() {
            std::thread::spawn(move || {
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut bytes = Vec::new();
                let mut byte = [0];
                while socket.read(&mut byte).unwrap_or(0) > 0 {
                    bytes.push(byte[0]);
                    if bytes.ends_with(b"\r\n\r\n") {
                        break;
                    }
                }
                let body = r#"{"products":[{"id":"p1"}]}"#;
                let _ = write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    base
}

struct Mcp {
    child: std::process::Child,
    input: std::process::ChildStdin,
    output: BufReader<std::process::ChildStdout>,
    id: u64,
}
impl Mcp {
    fn send(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        writeln!(
            self.input,
            "{}",
            json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params})
        )
        .unwrap();
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }
    fn call(&mut self, name: &str, arguments: Value) -> Value {
        let reply = self.send("tools/call", json!({"name":name,"arguments":arguments}));
        let result = &reply["result"];
        assert_eq!(result["isError"], false, "{name}: {reply}");
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    }
    fn validated(&mut self) -> Value {
        assert_eq!(self.call("validate", json!({}))["started"], true);
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let status = self.call("run_status", json!({}));
            if status["state"] == "finished" {
                return status;
            }
            assert!(Instant::now() < deadline, "{status}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn the_chat_agent_server_validates_a_typescript_project_and_sees_the_fix() {
    let base = serve_json();
    let dir = std::env::temp_dir().join(format!("bt-agent-ts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("flows")).unwrap();
    std::fs::write(
        dir.join("breaktest.config.ts"),
        format!(
            r#"import {{ defineProject }} from "breaktest";
import products from "./flows/products";
export default defineProject({{
    name: "Local",
    profiles: {{ local: {{ default: true, http: {{ baseUrl: "{base}" }} }} }},
    tests: {{ smoke: {{ duration: "1m", flows: [{{ flow: products, loops: 1 }}] }} }},
}});
"#
        ),
    )
    .unwrap();
    let flow = r#"import { flow } from "breaktest";
export default flow({ name: "Products" }, async (vu) => {
    await vu.get("/api/products", { name: "Products", id: "products", extract: { product: { jsonpath: "$.products[0].id" } }, check: { status: 201 } });
});
"#;
    std::fs::write(dir.join("flows/products.ts"), flow).unwrap();
    let config = dir.join("breaktest.config.ts");
    let mut child = Command::new(env!("CARGO_BIN_EXE_bt"))
        .args(["mcp", "--root"])
        .arg(&dir)
        .arg("--project")
        .arg(&config)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut mcp = Mcp {
        input: child.stdin.take().unwrap(),
        output: BufReader::new(child.stdout.take().unwrap()),
        child,
        id: 0,
    };
    let init = mcp.send("initialize", json!({"protocolVersion":"2025-06-18","clientInfo":{"name":"test","version":"1"},"capabilities":{}}));
    assert!(
        init["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("TypeScript project"),
        "{init}"
    );
    writeln!(
        mcp.input,
        "{}",
        json!({"jsonrpc":"2.0","method":"notifications/initialized"})
    )
    .unwrap();

    // What failed in the user's chat: plan_open, plan_check and validate on breaktest.config.ts.
    let opened = mcp.call("plan_open", json!({"path":"."}));
    assert_eq!(opened["kind"], "typescript", "{opened}");
    let checked = mcp.call("plan_check", json!({}));
    assert_eq!(checked["ok"], true, "{checked}");

    let failed = mcp.validated();
    assert_eq!(failed["counts"]["requestsFailed"], 1, "{failed}");
    assert_eq!(failed["firstFailure"]["status"], 200, "{failed}");
    assert_eq!(failed["firstFailure"]["rec"], "products", "{failed}");
    let index = failed["firstFailure"]["index"].as_u64().unwrap();
    let event = mcp.call(
        "run_event",
        json!({"index":index,"parts":["response","variables"]}),
    );
    assert!(
        event.to_string().contains("p1"),
        "the response body and the extracted value: {event}"
    );

    // The agent edits the file itself; the next validation runs it from disk.
    std::fs::write(
        dir.join("flows/products.ts"),
        flow.replace("status: 201", "status: 200"),
    )
    .unwrap();
    let passed = mcp.validated();
    assert_eq!(passed["counts"]["requestsFailed"], 0, "{passed}");
    assert!(passed["firstFailure"].is_null(), "{passed}");
    drop(mcp);
    let _ = std::fs::remove_dir_all(&dir);
}

//! A recorded-style project whose parallel branches are requests written in the array, checked
//! and validated by the real CLI against a local server.
use std::{
    io::{Read, Write},
    net::TcpListener,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// Answers every request with 200 and a small JSON body, until the test process ends.
fn server() -> String {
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
                // The request's body is read, so closing does not reset the connection.
                let request = String::from_utf8_lossy(&bytes).to_ascii_lowercase();
                let length = request
                    .lines()
                    .find_map(|l| {
                        l.strip_prefix("content-length:")
                            .and_then(|n| n.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                let _ = socket.read_exact(&mut vec![0; length]);
                let body = r#"{"id":"42"}"#;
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

#[test]
fn a_project_with_requests_written_in_parallel_arrays_checks_and_validates() {
    let base = server();
    let dir = std::env::temp_dir().join(format!(
        "bt-cli-ts-parallel-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(dir.join("flows")).unwrap();
    std::fs::write(
        dir.join("breaktest.config.ts"),
        format!("import {{ defineProject }} from \"breaktest\";\nimport {{ shop }} from \"./flows/shop\";\n\nexport default defineProject({{\n    name: \"Shop\",\n    profiles: {{ local: {{ http: {{ baseUrl: \"{base}\" }} }} }},\n    tests: {{ smoke: {{ duration: \"1m\", profile: \"local\", flows: [{{ flow: shop, loops: 1 }}] }} }},\n}});\n"),
    )
    .unwrap();
    std::fs::write(
        dir.join("flows/shop.ts"),
        r#"import { flow } from "breaktest";

const api = { "accept": "application/json" };

export const shop = flow({ name: "shop" }, async (vu) => {
    await vu.transaction("01_Open", async () => {
        const [config] = await vu.parallel([
            vu.get("/api/config", { id: "api-config", headers: { ...api }, extract: { configId: { jsonpath: "$.id" } } }),
            vu.get("/api/navigation", { id: "api-navigation", headers: { ...api } }),
            vu.post("/api/session", { id: "api-session", json: { user: "a" }, check: { status: 200 } }),
            async () => {
                await vu.get("/api/home", { id: "api-home" });
                await vu.get("/api/home/config", { id: "api-home-config" });
            },
        ], { concurrency: 2 });
        if (config.extracted.configId !== "42") throw new Error("no config id");
    });
});
"#,
    )
    .unwrap();
    let bt = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_bt"))
            .args(args)
            .current_dir(&dir)
            .output()
            .unwrap()
    };
    let checked = bt(&["check", "."]);
    assert!(
        checked.status.success(),
        "{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let output = bt(&["validate", ".", "--events"]);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let samples: Vec<serde_json::Value> = stdout
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .filter(|e: &serde_json::Value| e["type"] == "sample")
        .collect();
    let requests: Vec<&str> = samples
        .iter()
        .filter(|e| e["kind"] == "request")
        .filter_map(|e| e["rec"].as_str())
        .collect();
    let mut sorted = requests.clone();
    sorted.sort();
    assert_eq!(
        sorted,
        [
            "api-config",
            "api-home",
            "api-home-config",
            "api-navigation",
            "api-session"
        ],
        "{stdout}"
    );
    assert!(
        samples
            .iter()
            .filter(|e| e["kind"] == "request")
            .all(|e| e["ok"] == true),
        "{stdout}"
    );
    let transaction = samples
        .iter()
        .find(|e| e["kind"] == "transaction")
        .unwrap_or_else(|| panic!("{stdout}"));
    assert_eq!(transaction["ok"], true, "{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

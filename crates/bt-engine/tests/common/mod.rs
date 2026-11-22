//! Plans for engine tests, made the way a TypeScript project's configuration becomes one: plan
//! data whose every flow is one `"use flow"` script, loaded through `bt_plan::from_json`.
//!
//! ```ignore
//! let plan = common::plan(&format!("http://{address}"), &[("main", common::flow("await vu.get('/');"))], json!({"duration": "30s", "flows": [{"flow": "main", "loops": 1}]}));
//! let summary = common::run(&common::load(&dir, &plan), "test");
//! ```
#![allow(dead_code)]

pub mod shop;

use bt_engine::{Options, Summary};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A flow whose `main(vu)` runs `body` (JavaScript, as a TypeScript flow's code runs).
pub fn flow(body: &str) -> Value {
    bt_plan::json::script_flow(&bt_plan::json::flow_script(body))
}

/// A flow made of a whole flow module: `source` defines `async function main(vu)` and may set
/// `main.__options` (`{state, setup, teardown, onError}`), as the compiler does.
pub fn module(source: &str) -> Value {
    bt_plan::json::script_flow(&format!("\"use flow\";\n{source}\n"))
}

/// As [`flow`], with the flow's `onError` (`continue`, `stop`, `stopUser`, `stopTest`): set in
/// the plan as the loader does and on the script as the compiler does.
pub fn flow_on_error(on_error: &str, body: &str) -> Value {
    let mut flow = module(&format!(
        "async function main(vu) {{\n{body}\n}}\nmain.__options = {{ onError: {} }};",
        serde_json::to_string(on_error).unwrap()
    ));
    flow["onError"] = json!(if on_error == "continue" {
        "continue"
    } else {
        "stop"
    });
    flow
}

/// A plan with one profile `local` (the default) at `base_url`, the flows given, and one test
/// `test`.
pub fn plan(base_url: &str, flows: &[(&str, Value)], test: Value) -> Value {
    json!({
        "version": 3,
        "name": "Test",
        "profiles": {"local": {"default": true, "http": {"baseUrl": base_url}}},
        "flows": flows.iter().map(|(id, flow)| (id.to_string(), flow.clone())).collect::<serde_json::Map<_, _>>(),
        "tests": {"test": test},
    })
}

/// A new empty folder for a test's files (CSV data, uploads, archives).
pub fn temp_dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bt-engine-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The plan, loaded as `<dir>/plan.json`: files it names are read from `dir`. Its static
/// checks must pass.
pub fn load(dir: &Path, plan: &Value) -> bt_plan::Loaded {
    let loaded = bt_plan::from_json(&dir.join("plan.json"), plan);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    loaded
}

/// Options for a quiet run of test `test` on one worker.
pub fn options(test: &str) -> Options {
    Options::new()
        .test(test)
        .workers(1)
        .insecure(true)
        .quiet(true)
}

/// Runs test `test` of the plan.
pub fn run(loaded: &bt_plan::Loaded, test: &str) -> Summary {
    bt_engine::run(
        Arc::new(bt_engine::compile(loaded).unwrap_or_else(|e| panic!("{e:?}"))),
        &options(test),
    )
    .unwrap()
}

/// Every error reason of the run, for assertion messages.
pub fn reasons(s: &Summary) -> Vec<String> {
    s.entries
        .iter()
        .flat_map(|((_, name), stats)| stats.reasons.keys().map(move |r| format!("{name}: {r}")))
        .collect()
}

/// Starts the shop server ([`shop`]) on a free port and returns its base URL.
pub fn shop_server() -> String {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(listener.local_addr().unwrap()).unwrap();
            shop::serve(listener).await;
        });
    });
    format!("http://{}", rx.recv().unwrap())
}

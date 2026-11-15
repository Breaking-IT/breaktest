//! The variables a validation run shows per request are collected in validation runs only.
//! One test, so nothing else in this process takes a snapshot.
use bt_engine::Options;
use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::Ordering;

#[test]
fn only_a_validation_run_that_prints_events_takes_variable_snapshots() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut socket in listener.incoming().flatten() {
            let mut buf = [0; 4096];
            let _ = socket.read(&mut buf);
            let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 15\r\nConnection: close\r\n\r\n{\"token\":\"abc\"}");
        }
    });
    let dir = std::env::temp_dir().join(format!("bt-inspect-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("plan.yaml");
    std::fs::write(&path, format!("version: 3\nname: Inspect\nprofiles: {{local: {{http: {{baseUrl: 'http://{address}'}}}}}}\nflows:\n  main:\n    steps:\n      - request: {{path: /login, rec: ka1, extract: {{token: {{jsonpath: $.token}}}}}}\n      - request: {{path: /fail, assert: [{{status: 201}}]}}\ntests:\n  test: {{duration: 30s, flows: [{{flow: main, loops: 3}}]}}\n")).unwrap();
    let loaded = bt_plan::check(&path);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    let options = |validate: bool, events: bool| Options { test: Some("test".into()), workers: Some(1), insecure: false, validate, quiet: true, writer: None, events, csv: None, stop: None };
    let snapshots = || bt_engine::exec::SNAPSHOTS.load(Ordering::Relaxed);

    // A load run, with and without events for the Studio, and with failing requests: none.
    for events in [false, true] {
        let summary = bt_engine::run(Arc::new(bt_engine::compile(&loaded).unwrap()), &options(false, events)).unwrap();
        assert_eq!(summary.requests(), 6);
        assert_eq!(summary.errors(), 3);
        assert_eq!(snapshots(), 0, "a load run took a snapshot of a user's variables");
    }
    // A validation run that prints text has nobody to show them to.
    let target = bt_engine::Target { validate: true, ..Default::default() };
    let validation = || Arc::new(bt_engine::compile_for(&loaded, &target).unwrap());
    bt_engine::run(validation(), &options(true, false)).unwrap();
    assert_eq!(snapshots(), 0);
    // For the Studio: one before and one after each of the two requests.
    bt_engine::run(validation(), &options(true, true)).unwrap();
    assert_eq!(snapshots(), 4);
    std::fs::remove_dir_all(dir).unwrap();
}

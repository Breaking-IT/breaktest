//! What the requests of an imported recording send on the wire is the same for the importer's
//! output of before (`bt-recorder/tests/fixtures/header-sets/old.ts` and `old.yaml`, with flat
//! `recordedHeadersN` sets, the `vu.state` shim and `vu.vars.x ?? ""`) and of now (layered sets,
//! `vu.vars.x`), in TypeScript and in YAML. All four run on the engine against a local server
//! that records every request's headers; an old project keeps running unchanged.
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const TOKEN: &str = "m38ECtZ0vHFibtDq-GD3bFg-9Srm84XG3zAvrqQl";
type Seen = Arc<Mutex<Vec<(String, BTreeMap<String, String>)>>>;

/// An HTTP/1.1 server on a local port: answers every request with `ok`, `/api/csrf` with the
/// token in `x-csrf-token`, and keeps the method, target and headers of each.
fn server() -> (String, Seen) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let seen: Seen = Arc::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let log = log.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut stream = stream;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let target = line.split(' ').take(2).collect::<Vec<_>>().join(" ");
                    let mut headers = BTreeMap::new();
                    loop {
                        let mut header = String::new();
                        reader.read_line(&mut header).unwrap();
                        let header = header.trim_end();
                        if header.is_empty() {
                            break;
                        }
                        let (name, value) = header.split_once(':').unwrap();
                        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
                    }
                    let length: usize = headers.get("content-length").map_or(0, |n| n.parse().unwrap());
                    reader.read_exact(&mut vec![0; length]).unwrap();
                    let extra = if target.contains("/api/csrf") { format!("x-csrf-token: {TOKEN}\r\n") } else { String::new() };
                    log.lock().unwrap().push((target, headers));
                    stream.write_all(format!("HTTP/1.1 200 OK\r\n{extra}content-length: 2\r\n\r\nok").as_bytes()).unwrap();
                }
            });
        }
    });
    (address, seen)
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../bt-recorder/tests/fixtures/header-sets").join(name)).unwrap()
}

/// Runs a plan or project, written to `dir/file` with its base URL on the server, once.
fn run(dir: &Path, file: &str, text: &str, address: &str) {
    let path = dir.join(file);
    std::fs::write(&path, text.replace("http://shop.test", address)).unwrap();
    let loaded = if file.ends_with(".ts") {
        let project = bt_plan::typescript::prepare(&path).unwrap_or_else(|e| panic!("{e:?}"));
        let json = bt_engine::script::evaluate_project(&project.evaluation_script()).unwrap();
        project.resolve(&json).unwrap_or_else(|e| panic!("{e:?}"))
    } else {
        bt_plan::check(&path)
    };
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    let options = bt_engine::Options { test: Some("recorded".into()), workers: Some(1), insecure: false, validate: false, quiet: true, writer: None, events: false, csv: None, stop: None };
    let summary = bt_engine::run(Arc::new(bt_engine::compile(&loaded).unwrap()), &options).unwrap();
    assert_eq!((summary.errors(), summary.script_errors), (0, 0), "{file}");
    assert_eq!(summary.requests(), 20, "{file}");
}

#[test]
fn old_and_new_import_output_send_the_same_headers() {
    let (address, seen) = server();
    let dir: PathBuf = std::env::temp_dir().join(format!("bt-header-sets-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let options = bt_recorder::har::Options {
        delay: bt_recorder::har::Delay::Random { min_ms: 1, max_ms: 2 },
        think_variables: Some(Default::default()),
        name: "recording".into(),
        ..Default::default()
    };
    let new_yaml = bt_recorder::har::convert(&bt_recorder::har::parse(&fixture("recording.har")).unwrap(), &options).yaml;
    let new_ts = bt_recorder::typescript::from_yaml(&new_yaml).unwrap();
    assert!(new_ts.contains("...apiHeaders") && !new_ts.contains("vu.state") && !old_shim(&new_ts), "{new_ts}");
    assert!(old_shim(&fixture("old.ts")), "the old project has the state shim");
    let mut sent = Vec::new();
    for (file, text) in [("old.ts", fixture("old.ts")), ("new.ts", new_ts), ("old.yaml", fixture("old.yaml")), ("new.yaml", new_yaml)] {
        seen.lock().unwrap().clear();
        run(&dir, file, &text, &address);
        // Requests that ran in parallel can arrive in any order.
        let mut requests = std::mem::take(&mut *seen.lock().unwrap());
        requests.sort();
        sent.push((file, requests));
    }
    let _ = std::fs::remove_dir_all(&dir);
    let (_, reference) = &sent[0];
    assert_eq!(reference.len(), 20);
    // The extracted token was sent, and the recorded headers came through.
    assert_eq!(reference.iter().filter(|(_, h)| h.get("x-csrf-token").map(String::as_str) == Some(TOKEN)).count(), 2);
    assert!(reference.iter().all(|(target, h)| h.get("referer").is_some() || target == "GET /"), "{reference:#?}");
    let home = &reference.iter().find(|(target, _)| target == "GET /").unwrap().1;
    assert_eq!((home["sec-fetch-site"].as_str(), home["sec-fetch-dest"].as_str()), ("cross-site", "document"), "{home:?}");
    assert!(home["user-agent"].contains("Chrome/153"), "{home:?}");
    for (file, requests) in &sent[1..] {
        for (old, new) in reference.iter().zip(requests) {
            assert_eq!(old, new, "{file} differs from old.ts");
        }
        assert_eq!(requests.len(), reference.len(), "{file}");
    }
}

fn old_shim(text: &str) -> bool {
    text.contains("for (const key of [\"thinkMax\",\"thinkMin\"]) { if (!Object.hasOwn(vu.state, key))")
}

//! Profiles with files: value files (JSON, XML) set variables when a user starts, CSV
//! files give every iteration its next row. The plans are TypeScript projects.
use bt_engine::Options;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// An HTTP/1.1 server that records the request line and the `X-Key` header of every request
/// and answers `ok`.
fn server() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for mut socket in listener.incoming().flatten() {
            let mut data = Vec::new();
            let mut buf = [0; 8192];
            while !data.windows(4).any(|w| w == b"\r\n\r\n") {
                match socket.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => data.extend_from_slice(&buf[..n]),
                }
            }
            let text = String::from_utf8_lossy(&data).into_owned();
            let path = text.split(' ').nth(1).unwrap_or("").to_owned();
            let key = text
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("x-key:")
                        .map(|v| v.trim().to_owned())
                })
                .unwrap_or_default();
            log.lock().unwrap().push(format!("{path} {key}"));
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
        }
    });
    (format!("http://{address}"), seen)
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "bt-profile-files-{}-{}-{name}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(dir: &Path, name: &str, contents: impl AsRef<[u8]>) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

// The profile's `baseUrl` is literal: a `${baseUrl}` template there is no longer filled from the
// profile's files.
const MANIFEST: &str = r#"
import {defineProject, flow} from 'breaktest';

export const prepare = flow({name: 'prepare'}, async vu => {
    await vu.get(`/prepare/${vu.vars.name}/${vu.vars.order}`, {name: 'Prepare'});
});

export const main = flow({
    name: 'main',
    setup: async vu => {
        await vu.get(`/login/${vu.vars.name}/${vu.vars.order}`, {name: 'Login'});
    },
}, async vu => {
    await vu.get(`/${vu.vars.env}/${vu.vars['db.host']}/${vu.vars.name}/${vu.vars.order}/${vu.vars.raw}`, {name: 'Order', headers: {'X-Key': vu.vars.key}});
});

export default defineProject({
    name: 'Profile files',
    profiles: {
        acceptance: {
            default: true,
            http: {baseUrl: 'BASE'},
            variables: {env: 'acc', key: '${region}-${db.port}-${limits.orders}-${cdn.host}'},
            files: [
                'env/acceptance.json',
                'env/more.json',
                'env/region.xml',
                'data/users.csv',
                {file: 'data/orders.csv', sharing: 'user', onEnd: 'stopUser'},
            ],
        },
        plain: {
            http: {baseUrl: 'BASE'},
            variables: {baseUrl: 'BASE', env: 'plain', 'db.host': 'none', name: 'nobody', order: 'none', key: 'none', raw: 'none'},
        },
    },
    tests: {
        run: {setup: [prepare], duration: '30s', flows: [{flow: main, loops: 5}]},
    },
});
"#;

/// A TypeScript project whose default profile takes its names from value files and
/// its users and orders from CSV files; the profile `plain` has no files. Returns its folder.
fn plan(base: &str) -> PathBuf {
    let dir = folder("plan");
    write(&dir, "env/acceptance.json", serde_json::json!({"baseUrl": base, "env": "from-file", "db": {"host": "db1", "port": 5432}, "raw": "${env}"}).to_string());
    write(&dir, "env/more.json", r#"{"limits": {"orders": 3}}"#);
    write(
        &dir,
        "env/region.xml",
        "<settings>\n  <region>eu</region>\n  <cdn><host>cdn1</host></cdn>\n</settings>\n",
    );
    write(&dir, "data/users.csv", "name,password\nann,a1\nbob,b1\n");
    write(&dir, "data/orders.csv", "order\no1\no2\no3\n");
    write(&dir, "breaktest.config.ts", MANIFEST.replace("BASE", base));
    dir
}

/// The project as a loaded plan: TypeScript evaluated as `bt` does.
fn resolve(dir: &Path) -> bt_plan::Loaded {
    let project = bt_plan::typescript::prepare(dir).unwrap_or_else(|e| panic!("{e:?}"));
    let json = bt_engine::script::evaluate_project(&project.evaluation_script()).unwrap();
    let loaded = project.resolve(&json).unwrap_or_else(|e| panic!("{e:?}"));
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    loaded
}

fn run_loaded(loaded: &bt_plan::Loaded, profile: Option<&str>) -> bt_engine::Summary {
    let program = bt_engine::compile_for(
        loaded,
        &bt_engine::Target {
            proxy: None,
            test: Some("run"),
            profile,
            validate: false,
        },
    )
    .unwrap_or_else(|e| panic!("{e:?}"));
    let options = Options {
        run_details: false,
        test: Some("run".into()),
        workers: Some(1),
        insecure: false,
        validate: false,
        quiet: true,
        writer: None,
        events: false,
        csv: None,
        stop: None,
    };
    let summary = bt_engine::run(Arc::new(program), &options).unwrap();
    assert_eq!(summary.errors(), 0, "{summary}");
    summary
}

fn run(dir: &Path, profile: Option<&str>) -> bt_engine::Summary {
    run_loaded(&resolve(dir), profile)
}

const WITH_FILES: [&str; 5] = [
    // The test's setup flow runs under the default profile: its user reads a row of each file.
    "/prepare/ann/o1 ",
    // The workload's user: the shared users file goes on, its own orders file starts.
    "/login/bob/o1 ",
    // The first iteration keeps the row the user started with; file values are plain text,
    // the profile's own variables win and may use them.
    "/acc/db1/bob/o1/$%7Benv%7D eu-5432-3-cdn1",
    "/acc/db1/ann/o2/$%7Benv%7D eu-5432-3-cdn1",
    "/acc/db1/bob/o3/$%7Benv%7D eu-5432-3-cdn1",
    // The orders file has ended: `onEnd: stopUser` ends the user before a fourth iteration.
];

#[test]
fn value_files_set_variables_and_csv_files_give_rows() {
    let (base, seen) = server();
    run(&plan(&base), None);
    let seen = seen.lock().unwrap().clone();
    let expected: Vec<String> = WITH_FILES
        .iter()
        .map(|line| line.replace("$%7Benv%7D", "${env}"))
        .collect();
    // The engine may or may not escape the braces of the unfilled text; compare unescaped.
    let seen: Vec<String> = seen
        .iter()
        .map(|line| line.replace("%7B", "{").replace("%7D", "}"))
        .collect();
    assert_eq!(seen, expected);
}

#[test]
fn a_profile_without_files_reads_none() {
    let (base, seen) = server();
    run(&plan(&base), Some("plain"));
    let seen = seen.lock().unwrap().clone();
    let mut expected = vec![
        "/prepare/nobody/none ".to_owned(),
        "/login/nobody/none ".to_owned(),
    ];
    expected.extend(std::iter::repeat_n(
        "/plain/none/nobody/none/none none".to_owned(),
        5,
    ));
    assert_eq!(seen, expected);
}

#[test]
fn profile_files_are_packed_and_run_from_the_archive() {
    let (base, seen) = server();
    let plan = plan(&base);
    let archive = folder("out").join("plan.btz");
    let project = bt_plan::typescript::prepare(&plan).unwrap_or_else(|e| panic!("{e:?}"));
    let json = bt_engine::script::evaluate_project(&project.evaluation_script()).unwrap();
    let packed = project
        .pack(&json, &archive)
        .unwrap_or_else(|r| panic!("{r:?}"));
    for file in [
        "data/orders.csv",
        "data/users.csv",
        "env/acceptance.json",
        "env/more.json",
        "env/region.xml",
    ] {
        assert!(
            packed.files.iter().any(|f| f == file),
            "{file} not packed: {:?}",
            packed.files
        );
    }
    // Nothing of the project folder is left: everything must come from the archive.
    std::fs::remove_dir_all(&plan).unwrap();
    let loaded = bt_plan::check(&archive);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    run_loaded(&loaded, None);
    assert_eq!(seen.lock().unwrap().len(), WITH_FILES.len());
}

#[test]
fn structured_records_share_iteration_cursors_and_pack_custom_files() {
    for (ext, records) in [
        ("yaml", "name: ann\n---\n- name: bob\n"),
        ("json", r#"[{"name":"ann"},{"name":"bob"}]"#),
        (
            "xml",
            "<users><row><name>ann</name></row><row><name>bob</name></row></users>",
        ),
    ] {
        let (base, seen) = server();
        let dir = plan(&base);
        let path = format!("data/users.{ext}");
        write(&dir, &path, records);
        write(&dir, "payload.bin", [0xff, 0, 0x80]);
        let manifest = MANIFEST
            .replace("BASE", &base)
            .replace(
                "'data/users.csv'",
                &format!("{{ records: '{path}', sharing: 'all' }}"),
            )
            .replace("default: true,", "default: true, assets: ['payload.bin'],");
        write(&dir, "breaktest.config.ts", manifest);
        let project = bt_plan::typescript::prepare(&dir).unwrap();
        let json = bt_engine::script::evaluate_project(&project.evaluation_script()).unwrap();
        let archive = folder("packed-rows").join("test.btz");
        let packed = project.pack(&json, &archive).unwrap();
        assert!(packed.files.contains(&path) && packed.files.iter().any(|p| p == "payload.bin"));
        std::fs::remove_dir_all(dir).unwrap();
        run_loaded(&bt_plan::check(&archive), None);
        let paths = seen.lock().unwrap();
        assert_eq!(paths[0], "/prepare/ann/o1 ");
        assert_eq!(paths[1], "/login/bob/o1 ");
        assert!(paths[3].contains("/ann/o2/"), "{paths:?}");
    }
}

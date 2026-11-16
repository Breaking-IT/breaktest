//! WP16: pack a plan into an archive (`.btz`), then check and run it from the archive alone.
use bt_engine::Options;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// An HTTP/1.1 server that records every request (head and body) and answers `ok`.
fn server() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for mut socket in listener.incoming().flatten() {
            let mut data = Vec::new();
            let mut buf = [0; 8192];
            let complete = |data: &[u8]| {
                let text = String::from_utf8_lossy(data);
                let Some(end) = text.find("\r\n\r\n") else { return false };
                let length = text[..end].lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                data.len() >= end + 4 + length
            };
            while !complete(&data) {
                match socket.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => data.extend_from_slice(&buf[..n]),
                }
            }
            log.lock().unwrap().push(String::from_utf8_lossy(&data).into_owned());
            let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
        }
    });
    (format!("http://{address}"), seen)
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bt-pack-{}-{}-{name}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(dir: &Path, name: &str, contents: impl AsRef<[u8]>) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

fn options() -> Options {
    Options { test: None, workers: Some(1), insecure: false, validate: true, quiet: true, writer: None, events: false, csv: None, stop: None }
}

fn pack(plan: &Path, output: &Path, configure: impl FnOnce(&mut bt_plan::pack::Options)) -> Result<bt_plan::pack::Packed, bt_plan::pack::Refused> {
    let mut options = bt_plan::pack::Options { output: Some(output.to_path_buf()), engine: "test".into(), ..Default::default() };
    configure(&mut options);
    bt_plan::pack::pack(plan, &options)
}

/// A plan that reads every kind of file: an include, CSV data, a script file that reads a
/// file, a request body file, an upload and a client certificate.
fn every_kind(base: &str) -> PathBuf {
    let dir = folder("kinds");
    let made = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    write(&dir, "certs/client.pem", made.cert.pem());
    write(&dir, "certs/client.key", made.signing_key.serialize_pem());
    write(&dir, "data/users.csv", "name\nann\nbob\n");
    write(&dir, "data/extra.txt", "from-a-file");
    write(&dir, "bodies/order.json", r#"{"order":42}"#);
    write(&dir, "uploads/avatar.png", "PNGDATA");
    write(&dir, "scripts/prepare.js", "vars.set('extra', files.read('data/extra.txt'));\nfiles.append('log.txt', vars.get('name') + '\\n');\n");
    write(&dir, "fragments/login.yaml", "steps:\n  - csv: {file: ../data/users.csv}\n  - script: {file: ../scripts/prepare.js}\n");
    write(
        &dir,
        "plan.yaml",
        format!(
            r#"version: 3
name: Every kind
profiles:
  local:
    http:
      baseUrl: '{base}'
      clientCertificate: {{cert: certs/client.pem, key: certs/client.key}}
flows:
  main:
    steps:
      - include: fragments/login.yaml
      - request: {{name: Login, path: '/login/${{name}}', headers: {{X-Extra: '${{extra}}'}}}}
      - request: {{name: Order, method: POST, path: /order, body: {{file: bodies/order.json}}}}
      - request:
          name: Upload
          method: POST
          path: /upload
          body: {{multipart: {{files: [{{name: avatar, file: uploads/avatar.png}}]}}}}
tests:
  smoke: {{duration: 30s, flows: [{{flow: main, loops: 1}}]}}
"#
        ),
    );
    dir.join("plan.yaml")
}

#[test]
fn every_file_kind_runs_from_the_archive_alone() {
    let (base, seen) = server();
    let plan = every_kind(&base);
    let out = folder("out");
    let archive = out.join("shop.btz");
    let packed = pack(&plan, &archive, |o| o.include_secrets = true).unwrap_or_else(|r| panic!("{r:?}"));
    assert_eq!(
        packed.files,
        ["plan.yaml", "bodies/order.json", "certs/client.key", "certs/client.pem", "data/extra.txt", "data/users.csv", "fragments/login.yaml", "scripts/prepare.js", "uploads/avatar.png"]
    );
    assert!(packed.warnings.is_empty(), "{:?}", packed.warnings);
    // Nothing of the plan folder is left: everything must come from the archive.
    std::fs::remove_dir_all(plan.parent().unwrap()).unwrap();

    let loaded = bt_plan::check(&archive);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    assert_eq!(loaded.files[0].path, archive.join("plan.yaml"));
    assert_eq!(loaded.fragments.len(), 1);
    let program = bt_engine::compile(&loaded).unwrap_or_else(|e| panic!("{e:?}"));
    let summary = bt_engine::run(Arc::new(program), &options()).unwrap();
    assert_eq!(summary.errors(), 0, "{summary}");

    let seen = seen.lock().unwrap().join("\n=====\n");
    assert!(seen.contains("GET /login/ann"), "{seen}");
    assert!(seen.to_ascii_lowercase().contains("x-extra: from-a-file"), "{seen}");
    assert!(seen.contains(r#"{"order":42}"#), "{seen}");
    assert!(seen.contains("filename=\"avatar.png\"") && seen.contains("PNGDATA"), "{seen}");
    // files.append writes next to the archive, never into it.
    assert_eq!(std::fs::read_to_string(out.join("log.txt")).unwrap(), "ann\n");
    let _ = std::fs::remove_dir_all(out);
}

#[test]
fn the_same_plan_gives_the_same_bytes() {
    let plan = every_kind("http://127.0.0.1:9");
    let out = folder("same");
    pack(&plan, &out.join("a.btz"), |o| o.include_secrets = true).unwrap();
    // A newer modification time must not change the archive.
    std::thread::sleep(std::time::Duration::from_millis(20));
    write(plan.parent().unwrap(), "data/users.csv", "name\nann\nbob\n");
    let second = pack(&plan, &out.join("b.btz"), |o| o.include_secrets = true).unwrap();
    let (a, b) = (std::fs::read(out.join("a.btz")).unwrap(), std::fs::read(out.join("b.btz")).unwrap());
    assert_eq!(a, b);
    assert_eq!(second.sha256, bt_plan::archive::sha256(&b));
    let _ = std::fs::remove_dir_all(plan.parent().unwrap());
    let _ = std::fs::remove_dir_all(out);
}

#[test]
fn keys_and_certificates_need_include_secrets() {
    let plan = every_kind("http://127.0.0.1:9");
    let out = folder("secrets");
    let refused = pack(&plan, &out.join("a.btz"), |_| {}).unwrap_err();
    assert_eq!(refused.errors.len(), 2, "{:?}", refused.errors);
    assert!(refused.errors.iter().all(|e| e.contains("--include-secrets")), "{:?}", refused.errors);
    assert!(refused.errors[0].contains("certs/client.key") && refused.errors[1].contains("certs/client.pem"), "{:?}", refused.errors);
    assert!(!out.join("a.btz").exists());
    // By content too, whatever the file is called.
    let dir = plan.parent().unwrap();
    write(dir, "data/extra.txt", "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n");
    let refused = pack(&plan, &out.join("a.btz"), |o| o.include = vec!["certs/*".into()]).unwrap_err();
    assert!(refused.errors.iter().any(|e| e.contains("data/extra.txt")), "{:?}", refused.errors);
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(out);
}

#[test]
fn files_outside_the_plan_folder_are_refused() {
    let dir = folder("outside");
    write(&dir, "shared/users.csv", "name\nann\n");
    write(&dir, "plan/plan.yaml", "version: 3\nname: Outside\nflows:\n  main:\n    steps:\n      - csv: {file: ../shared/users.csv}\n      - dummy: {name: d}\n");
    let refused = pack(&dir.join("plan/plan.yaml"), &dir.join("a.btz"), |_| {}).unwrap_err();
    assert!(refused.errors[0].contains("outside the plan folder") && refused.errors[0].contains("plan.yaml:6"), "{:?}", refused.errors);
    // A link inside the folder that leads out of it is refused the same way.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.join("shared/users.csv"), dir.join("plan/users.csv")).unwrap();
        write(&dir, "plan/plan.yaml", "version: 3\nname: Outside\nflows:\n  main:\n    steps:\n      - csv: {file: users.csv}\n      - dummy: {name: d}\n");
        let refused = pack(&dir.join("plan/plan.yaml"), &dir.join("a.btz"), |_| {}).unwrap_err();
        assert!(refused.errors[0].contains("leads outside the plan folder"), "{:?}", refused.errors);
    }
    let refused = pack(&dir.join("plan/plan.yaml"), &dir.join("a.btz"), |o| o.include = vec!["../shared/*".into()]).unwrap_err();
    assert!(refused.errors.iter().any(|e| e.contains("--include")), "{:?}", refused.errors);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn paths_built_at_run_time_are_reported_and_added_with_include() {
    let (base, seen) = server();
    let dir = folder("dynamic");
    write(&dir, "data/en.txt", "hello");
    write(&dir, "data/users-en.csv", "name\nann\n");
    write(&dir, "scripts/pick.js", "vars.set('greeting', files.read(`data/${vars.get('lang')}.txt`));\n");
    write(
        &dir,
        "plan.yaml",
        format!(
            "version: 3\nname: Dynamic\nprofiles: {{local: {{http: {{baseUrl: '{base}'}}}}}}\nflows:\n  main:\n    steps:\n      - set: {{lang: en}}\n      - csv: {{file: data/users-en.csv}}\n      - script: {{file: scripts/pick.js}}\n      - request: {{name: Hi, path: '/hi/${{greeting}}/${{name}}'}}\ntests:\n  smoke: {{duration: 30s, flows: [{{flow: main, loops: 1}}]}}\n"
        ),
    );
    let out = folder("dynamic-out");
    let archive = out.join("dynamic.btz");
    let packed = pack(&dir.join("plan.yaml"), &archive, |_| {}).unwrap();
    assert_eq!(packed.warnings.len(), 1, "{:?}", packed.warnings);
    assert!(packed.warnings[0].contains("scripts/pick.js: files.read(`data/${vars.get('lang')}.txt`)") && packed.warnings[0].contains("--include"), "{:?}", packed.warnings);
    assert_eq!(packed.files, ["plan.yaml", "data/users-en.csv", "scripts/pick.js"]);

    let packed = pack(&dir.join("plan.yaml"), &archive, |o| o.include = vec!["data/*.txt".into(), "nothing/*".into()]).unwrap();
    assert_eq!(packed.files, ["plan.yaml", "data/en.txt", "data/users-en.csv", "scripts/pick.js"]);
    assert!(packed.warnings.iter().any(|w| w.contains("`nothing/*` matches no file")), "{:?}", packed.warnings);
    // A file name built from variables in the plan itself is reported the same way.
    write(&dir, "computed.yaml", "version: 3\nname: C\nflows:\n  main:\n    steps:\n      - set: {lang: en}\n      - request: {name: R, url: 'http://127.0.0.1:9/', method: POST, body: {file: 'data/${lang}.txt'}}\n");
    let computed = pack(&dir.join("computed.yaml"), &out.join("c.btz"), |_| {}).unwrap();
    assert!(computed.warnings.iter().any(|w| w.contains("computed.yaml:7: body file `data/${lang}.txt` is built at run time")), "{:?}", computed.warnings);
    std::fs::remove_dir_all(&dir).unwrap();
    let loaded = bt_plan::check(&archive);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    let summary = bt_engine::run(Arc::new(bt_engine::compile(&loaded).unwrap()), &options()).unwrap();
    assert_eq!(summary.errors(), 0, "{summary}");
    assert!(seen.lock().unwrap().iter().any(|r| r.starts_with("GET /hi/hello/ann ")), "{:?}", seen.lock().unwrap());
    let _ = std::fs::remove_dir_all(out);
}

#[test]
fn check_reports_a_damaged_archive_and_a_plan_with_errors_is_not_packed() {
    let dir = folder("damaged");
    write(&dir, "plan.yaml", "version: 3\nname: D\nflows:\n  main:\n    steps:\n      - dummy: {name: d}\n");
    let archive = dir.join("d.btz");
    pack(&dir.join("plan.yaml"), &archive, |_| {}).unwrap();
    let mut bytes = std::fs::read(&archive).unwrap();
    // Flip a byte of a stored file name: the manifest no longer matches.
    let at = bytes.windows(9).rposition(|w| w == b"plan.yaml").unwrap();
    bytes[at] = b'q';
    std::fs::write(&archive, bytes).unwrap();
    let loaded = bt_plan::check(&archive);
    assert!(loaded.has_errors());
    assert_eq!(loaded.diagnostics[0].code, "archive", "{:?}", loaded.diagnostics);

    write(&dir, "broken.yaml", "version: 3\nname: B\nflows:\n  main:\n    steps:\n      - csv: {file: missing.csv}\n");
    let refused = pack(&dir.join("broken.yaml"), &dir.join("b.btz"), |_| {}).unwrap_err();
    assert!(refused.errors[0].contains("missing-file"), "{:?}", refused.errors);
    assert!(!dir.join("b.btz").exists());
    let _ = std::fs::remove_dir_all(dir);
}

/// A project folder packs from its manifest with its flow and shared files, and runs from
/// the archive alone.
#[test]
fn project_folder_packs_and_runs_from_the_archive() {
    let (base, seen) = server();
    let dir = folder("project");
    write(&dir, "breaktest.yaml", format!("version: 3\nname: Project\ninclude: [flows/, shared/headers/, shared/transactions/]\nprofiles: {{local: {{http: {{baseUrl: '{base}'}}}}}}\ntests:\n  smoke: {{duration: 30s, flows: [{{flow: main, loops: 1}}]}}\n"));
    write(&dir, "flows/main.yaml", "steps:\n  - csv: {file: data/users.csv}\n  - call: home\n");
    write(&dir, "shared/headers/id.yaml", "X-Shared: yes\n");
    write(&dir, "shared/transactions/home.yaml", "steps:\n  - request: {name: Home, path: '/home/${name}', useHeaders: [id]}\n");
    write(&dir, "data/users.csv", "name\nann\n");
    let archive = folder("out").join("project.btz");
    let packed = pack(&dir, &archive, |_| {}).unwrap_or_else(|r| panic!("{r:?}"));
    assert_eq!(packed.files, ["breaktest.yaml", "data/users.csv", "flows/main.yaml", "shared/headers/id.yaml", "shared/transactions/home.yaml"]);
    std::fs::remove_dir_all(&dir).unwrap();

    let loaded = bt_plan::check(&archive);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    assert_eq!(loaded.root.as_deref(), Some(archive.as_path()));
    let program = bt_engine::compile(&loaded).unwrap_or_else(|e| panic!("{e:?}"));
    let summary = bt_engine::run(Arc::new(program), &options()).unwrap();
    assert_eq!(summary.errors(), 0, "{summary}");
    assert!(seen.lock().unwrap().iter().any(|r| r.contains("GET /home/ann")));
}

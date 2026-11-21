//! WP16: pack a TypeScript project into an archive (`.btz`), then check and run it from the
//! archive alone. An archive of a plan in the old text format no longer loads.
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
                let Some(end) = text.find("\r\n\r\n") else {
                    return false;
                };
                let length = text[..end]
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                    })
                    .unwrap_or(0);
                data.len() >= end + 4 + length
            };
            while !complete(&data) {
                match socket.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => data.extend_from_slice(&buf[..n]),
                }
            }
            log.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&data).into_owned());
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
        }
    });
    (format!("http://{address}"), seen)
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "bt-pack-{}-{}-{name}",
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

fn options() -> Options {
    Options {
        run_details: false,
        test: None,
        workers: Some(1),
        insecure: false,
        validate: true,
        quiet: true,
        writer: None,
        events: false,
        csv: None,
        stop: None,
    }
}

/// Packs the TypeScript project at `project` (a folder or its manifest) as `bt pack` does.
fn pack(project: &Path, output: &Path) -> Result<bt_plan::pack::Packed, String> {
    let project = bt_plan::typescript::prepare(project).map_err(|errors| {
        errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    let json = bt_engine::script::evaluate_project(&project.evaluation_script())?;
    project.pack(&json, output)
}

/// Checks the archive and runs it.
fn run_archive(archive: &Path) -> bt_engine::Summary {
    let loaded = bt_plan::check(archive);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    let program = bt_engine::compile(&loaded).unwrap_or_else(|e| panic!("{e:?}"));
    bt_engine::run(Arc::new(program), &options()).unwrap()
}

/// The manifest of a project at `base` whose test `smoke` runs `main` (from `flows/main.ts`)
/// once, with `profile` more of the local profile and `project` more of the project.
fn manifest(base: &str, profile: &str, project: &str) -> String {
    format!(
        "import {{defineProject}} from 'breaktest';\nimport main from './flows/main';\nexport default defineProject({{{project}profiles:{{local:{{http:{{baseUrl:{base}}}{profile}}}}},tests:{{smoke:{{duration:'30s',profile:'local',flows:[{{flow:main,loops:1}}]}}}}}});\n",
        base = serde_json::to_string(base).unwrap()
    )
}

/// A project that reads every kind of file it can pack: profile CSV data, a file read by the
/// flow, a request body file and an upload.
fn every_kind(base: &str) -> PathBuf {
    let dir = folder("kinds");
    write(&dir, "data/users.csv", "name\nann\nbob\n");
    write(&dir, "data/extra.txt", "from-a-file");
    write(&dir, "bodies/order.json", r#"{"order":42}"#);
    write(&dir, "uploads/avatar.png", "PNGDATA");
    write(
        &dir,
        "breaktest.config.ts",
        manifest(
            base,
            ",files:['data/users.csv']",
            "assets:['data/extra.txt','bodies/order.json','uploads/avatar.png'],",
        ),
    );
    write(
        &dir,
        "flows/main.ts",
        r#"import {flow} from 'breaktest';
export default flow({name:'main'},async vu=>{
    const extra=(globalThis as any).files.read('data/extra.txt');
    (globalThis as any).files.append('log.txt',vu.vars.name+'\n');
    await vu.get(`/login/${vu.vars.name}`,{name:'Login',headers:{'X-Extra':extra}});
    await vu.post('/order',{name:'Order',body:{file:'bodies/order.json'}});
    await vu.post('/upload',{name:'Upload',body:{multipart:{files:[{name:'avatar',file:'uploads/avatar.png'}]}}});
});
"#,
    );
    dir
}

#[test]
fn every_file_kind_runs_from_the_archive_alone() {
    let (base, seen) = server();
    let dir = every_kind(&base);
    let out = folder("out");
    let archive = out.join("shop.btz");
    let packed = pack(&dir, &archive).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        packed.files,
        [
            "breaktest.resolved.json",
            "bodies/order.json",
            "breaktest.config.ts",
            "breaktest.config.ts.map",
            "breaktest.project.json",
            "data/extra.txt",
            "data/users.csv",
            "flows/main.ts",
            "flows/main.ts.map",
            "uploads/avatar.png",
        ]
    );
    assert!(packed.warnings.is_empty(), "{:?}", packed.warnings);
    // Nothing of the project folder is left: everything must come from the archive.
    std::fs::remove_dir_all(&dir).unwrap();

    let loaded = bt_plan::check(&archive);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    assert_eq!(
        loaded.files[0].path,
        archive.join("breaktest.resolved.json")
    );
    let summary = run_archive(&archive);
    assert_eq!(summary.errors(), 0, "{summary}");
    assert_eq!(summary.script_errors, 0, "{summary}");

    let seen = seen.lock().unwrap().join("\n=====\n");
    assert!(seen.contains("GET /login/ann"), "{seen}");
    assert!(
        seen.to_ascii_lowercase().contains("x-extra: from-a-file"),
        "{seen}"
    );
    assert!(seen.contains(r#"{"order":42}"#), "{seen}");
    assert!(
        seen.contains("filename=\"avatar.png\"") && seen.contains("PNGDATA"),
        "{seen}"
    );
    // files.append writes next to the archive, never into it.
    assert_eq!(
        std::fs::read_to_string(out.join("log.txt")).unwrap(),
        "ann\n"
    );
    let _ = std::fs::remove_dir_all(out);
}

#[test]
fn the_same_plan_gives_the_same_bytes() {
    let dir = every_kind("http://127.0.0.1:9");
    let out = folder("same");
    pack(&dir, &out.join("a.btz")).unwrap();
    // A newer modification time must not change the archive.
    std::thread::sleep(std::time::Duration::from_millis(20));
    write(&dir, "data/users.csv", "name\nann\nbob\n");
    let second = pack(&dir, &out.join("b.btz")).unwrap();
    let (a, b) = (
        std::fs::read(out.join("a.btz")).unwrap(),
        std::fs::read(out.join("b.btz")).unwrap(),
    );
    assert_eq!(a, b);
    assert_eq!(second.sha256, bt_plan::archive::sha256(&b));
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(out);
}

/// Keys and certificates are never packed into a TypeScript archive: not as the profile's
/// client certificate, not as an asset, and not by content whatever the file is called.
#[test]
fn keys_and_certificates_are_not_packed() {
    let made = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let out = folder("secrets");

    let dir = every_kind("http://127.0.0.1:9");
    write(&dir, "certs/client.pem", made.cert.pem());
    write(&dir, "certs/client.key", made.signing_key.serialize_pem());
    let with_certificate = manifest("http://127.0.0.1:9", "", "").replace(
        "baseUrl:",
        "clientCertificate:{cert:'certs/client.pem',key:'certs/client.key'},baseUrl:",
    );
    write(&dir, "breaktest.config.ts", with_certificate);
    let refused = pack(&dir, &out.join("a.btz")).unwrap_err();
    assert!(
        refused.contains("private-key/certificate") && refused.contains("certs/client."),
        "{refused}"
    );
    assert!(!out.join("a.btz").exists());

    write(
        &dir,
        "breaktest.config.ts",
        manifest("http://127.0.0.1:9", "", "assets:['certs/client.pem'],"),
    );
    let refused = pack(&dir, &out.join("a.btz")).unwrap_err();
    assert!(
        refused.contains("private-key/certificate") && refused.contains("certs/client.pem"),
        "{refused}"
    );

    // By content too, whatever the file is called.
    write(
        &dir,
        "data/extra.txt",
        "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n",
    );
    write(
        &dir,
        "breaktest.config.ts",
        manifest("http://127.0.0.1:9", "", "assets:['data/extra.txt'],"),
    );
    let refused = pack(&dir, &out.join("a.btz")).unwrap_err();
    assert!(refused.contains("data/extra.txt"), "{refused}");
    assert!(!out.join("a.btz").exists());
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(out);
}

#[test]
fn files_outside_the_plan_folder_are_refused() {
    let dir = folder("outside");
    let project = dir.join("project");
    write(&dir, "shared/users.csv", "name\nann\n");
    write(
        &project,
        "flows/main.ts",
        "import {flow} from 'breaktest';\nexport default flow({name:'main'},async vu=>{await vu.get('/');});\n",
    );
    write(
        &project,
        "breaktest.config.ts",
        manifest("http://127.0.0.1:9", "", "assets:['../shared/users.csv'],"),
    );
    let refused = pack(&project, &dir.join("a.btz")).unwrap_err();
    assert!(
        refused.contains("../shared/users.csv") && refused.contains("within the project folder"),
        "{refused}"
    );
    // A CSV file read by a flow is packed with it, and refused the same way.
    write(
        &project,
        "breaktest.config.ts",
        manifest("http://127.0.0.1:9", "", ""),
    );
    write(
        &project,
        "flows/main.ts",
        "import {flow} from 'breaktest';\nexport default flow({name:'main'},async vu=>{const row=vu.csv('../shared/users.csv');await vu.get('/'+row.name);});\n",
    );
    let refused = pack(&project, &dir.join("a.btz")).unwrap_err();
    assert!(
        refused.contains("../shared/users.csv") && refused.contains("escapes project folder"),
        "{refused}"
    );
    // A link inside the folder that leads out of it is refused the same way.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.join("shared/users.csv"), project.join("users.csv"))
            .unwrap();
        write(
            &project,
            "flows/main.ts",
            "import {flow} from 'breaktest';\nexport default flow({name:'main'},async vu=>{await vu.get('/');});\n",
        );
        write(
            &project,
            "breaktest.config.ts",
            manifest("http://127.0.0.1:9", "", "assets:['users.csv'],"),
        );
        let refused = pack(&project, &dir.join("a.btz")).unwrap_err();
        assert!(
            refused.contains("users.csv") && refused.contains("is not a project file"),
            "{refused}"
        );
    }
    assert!(!dir.join("a.btz").exists());
    let _ = std::fs::remove_dir_all(dir);
}

/// A CSV path built at run time cannot be packed: the project does not compile. A file a
/// request reads by a path built at run time runs from the archive when the project declares it
/// in `assets`.
#[test]
fn paths_built_at_run_time_are_refused_or_declared_as_assets() {
    let (base, seen) = server();
    let dir = folder("dynamic");
    write(&dir, "data/en.txt", "hello");
    write(&dir, "data/users-en.csv", "name\nann\n");
    write(&dir, "breaktest.config.ts", manifest(&base, "", ""));
    write(
        &dir,
        "flows/main.ts",
        "import {flow} from 'breaktest';\nexport default flow({name:'main'},async vu=>{const lang='en';const row=vu.csv(`data/users-${lang}.csv`);await vu.get('/hi/'+row.name);});\n",
    );
    let out = folder("dynamic-out");
    let archive = out.join("dynamic.btz");
    let refused = pack(&dir, &archive).unwrap_err();
    assert!(
        refused.contains("csv paths must be literal strings"),
        "{refused}"
    );
    assert!(!archive.exists());

    write(
        &dir,
        "breaktest.config.ts",
        manifest(&base, "", "assets:['data/en.txt'],"),
    );
    write(
        &dir,
        "flows/main.ts",
        "import {flow} from 'breaktest';\nexport default flow({name:'main'},async vu=>{const lang='en';const row=vu.csv('data/users-en.csv');await vu.post('/hi/'+row.name,{name:'Hi',body:{file:`data/${lang}.txt`}});});\n",
    );
    let packed = pack(&dir, &archive).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        packed.files.contains(&"data/en.txt".to_owned())
            && packed.files.contains(&"data/users-en.csv".to_owned()),
        "{:?}",
        packed.files
    );
    std::fs::remove_dir_all(&dir).unwrap();
    let summary = run_archive(&archive);
    assert_eq!(summary.errors(), 0, "{summary}");
    assert_eq!(summary.script_errors, 0, "{summary}");
    let seen = seen.lock().unwrap();
    assert!(
        seen.iter()
            .any(|r| r.starts_with("POST /hi/ann ") && r.ends_with("hello")),
        "{seen:?}"
    );
    let _ = std::fs::remove_dir_all(out);
}

#[test]
fn check_reports_a_damaged_archive_and_a_plan_with_errors_is_not_packed() {
    let dir = folder("damaged");
    write(
        &dir,
        "breaktest.config.ts",
        manifest("http://127.0.0.1:9", "", ""),
    );
    write(
        &dir,
        "flows/main.ts",
        "import {flow} from 'breaktest';\nexport default flow({name:'main'},async vu=>{await vu.get('/');});\n",
    );
    let archive = dir.join("d.btz");
    pack(&dir, &archive).unwrap_or_else(|e| panic!("{e}"));
    let mut bytes = std::fs::read(&archive).unwrap();
    // Flip a byte of a stored file name: the manifest no longer matches.
    let at = bytes
        .windows(13)
        .rposition(|w| w == b"flows/main.ts")
        .unwrap();
    bytes[at] = b'q';
    std::fs::write(&archive, bytes).unwrap();
    let loaded = bt_plan::check(&archive);
    assert!(loaded.has_errors());
    assert_eq!(
        loaded.diagnostics[0].code, "archive",
        "{:?}",
        loaded.diagnostics
    );

    // A profile file that does not exist: nothing is packed.
    write(
        &dir,
        "breaktest.config.ts",
        manifest("http://127.0.0.1:9", ",files:['missing.csv']", ""),
    );
    let refused = pack(&dir, &dir.join("b.btz")).unwrap_err();
    assert!(refused.contains("missing.csv"), "{refused}");
    assert!(!dir.join("b.btz").exists());
    let _ = std::fs::remove_dir_all(dir);
}

/// A project folder packs from its manifest with its flow and shared modules and the CSV file
/// a flow reads, and runs from the archive alone.
#[test]
fn project_folder_packs_and_runs_from_the_archive() {
    let (base, seen) = server();
    let dir = folder("project");
    write(&dir, "breaktest.config.ts", manifest(&base, "", ""));
    write(
        &dir,
        "flows/main.ts",
        "import {flow} from 'breaktest';\nimport {home} from '../shared/home';\nexport default flow({name:'main'},async vu=>{const row=vu.csv('data/users.csv');await home(vu,row.name);});\n",
    );
    write(
        &dir,
        "shared/headers.ts",
        "export const id = {'X-Shared': 'yes'};\n",
    );
    write(
        &dir,
        "shared/home.ts",
        "import {id} from './headers';\nexport async function home(vu: any, name: string) { await vu.get('/home/' + name, {name: 'Home', headers: id}); }\n",
    );
    write(&dir, "data/users.csv", "name\nann\n");
    let archive = folder("out").join("project.btz");
    let packed = pack(&dir, &archive).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        packed.files,
        [
            "breaktest.resolved.json",
            "breaktest.config.ts",
            "breaktest.config.ts.map",
            "breaktest.project.json",
            "data/users.csv",
            "flows/main.ts",
            "flows/main.ts.map",
            "shared/headers.ts",
            "shared/headers.ts.map",
            "shared/home.ts",
            "shared/home.ts.map",
        ]
    );
    std::fs::remove_dir_all(&dir).unwrap();

    let loaded = bt_plan::check(&archive);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    let summary = run_archive(&archive);
    assert_eq!(summary.errors(), 0, "{summary}");
    assert_eq!(summary.script_errors, 0, "{summary}");
    let seen = seen.lock().unwrap();
    assert!(
        seen.iter().any(
            |r| r.contains("GET /home/ann") && r.to_ascii_lowercase().contains("x-shared: yes")
        ),
        "{seen:?}"
    );
}

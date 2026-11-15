//! `bt pack`, then `bt check`, `bt validate` and `bt run` on the archive.
use std::io::{Read, Write};
use std::process::Command;
use std::sync::{Arc, Mutex};

fn server() -> (std::net::SocketAddr, Arc<Mutex<Vec<String>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for mut socket in listener.incoming().flatten() {
            let mut buf = [0; 4096];
            let n = socket.read(&mut buf).unwrap_or(0);
            log.lock().unwrap().push(String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or("").to_owned());
            let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
        }
    });
    (address, seen)
}

fn bt(args: &[&std::ffi::OsStr]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_bt")).args(args).output().unwrap()
}

#[test]
fn pack_then_check_validate_and_run_the_archive_with_packed_parameters() {
    let (address, seen) = server();
    let dir = std::env::temp_dir().join(format!("bt-cli-pack-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("data/users.csv"), "name\nann\n").unwrap();
    std::fs::write(dir.join("staging.yaml"), "env: staging\n").unwrap();
    std::fs::write(
        dir.join("shop.yaml"),
        format!("version: 3\nname: Shop\nprofiles: {{local: {{http: {{baseUrl: 'http://{address}'}}}}}}\nflows:\n  main:\n    steps:\n      - csv: {{file: data/users.csv}}\n      - request: {{name: Home, path: '/${{param(env)}}/${{name}}'}}\ntests:\n  smoke: {{duration: 1m, flows: [{{flow: main, loops: 1}}]}}\n"),
    )
    .unwrap();
    let plan = dir.join("shop.yaml");
    let packed = bt(&[ "pack".as_ref(), plan.as_os_str(), "--params".as_ref(), dir.join("staging.yaml").as_os_str()]);
    assert!(packed.status.success(), "{}", String::from_utf8_lossy(&packed.stderr));
    let archive = dir.join("shop.btz");
    assert_eq!(String::from_utf8_lossy(&packed.stdout).trim(), archive.display().to_string());
    std::fs::remove_file(&plan).unwrap();
    std::fs::remove_dir_all(dir.join("data")).unwrap();
    std::fs::remove_file(dir.join("staging.yaml")).unwrap();

    let checked = bt(&["--format".as_ref(), "json".as_ref(), "check".as_ref(), archive.as_os_str()]);
    assert!(checked.status.success(), "{}", String::from_utf8_lossy(&checked.stdout));
    let report: serde_json::Value = serde_json::from_slice(&checked.stdout).unwrap();
    assert_eq!(report["errors"], 0, "{report}");
    assert_eq!(report["parameters"], serde_json::json!(["env"]));

    let validated = bt(&["validate".as_ref(), archive.as_os_str()]);
    assert!(validated.status.success(), "{}{}", String::from_utf8_lossy(&validated.stdout), String::from_utf8_lossy(&validated.stderr));
    // A run always says which test; without it the error lists the tests.
    let unnamed = bt(&["run".as_ref(), archive.as_os_str(), "--quiet".as_ref()]);
    assert!(!unnamed.status.success());
    assert!(String::from_utf8_lossy(&unnamed.stderr).contains("pass --test") && String::from_utf8_lossy(&unnamed.stderr).contains("`smoke`"), "{}", String::from_utf8_lossy(&unnamed.stderr));
    let run = bt(&["run".as_ref(), archive.as_os_str(), "--test".as_ref(), "smoke".as_ref(), "--quiet".as_ref(), "--param".as_ref(), "env=prod".as_ref()]);
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(*seen.lock().unwrap(), ["GET /staging/ann HTTP/1.1", "GET /prod/ann HTTP/1.1"]);

    // Packing an archive, or a plan with an outside file, writes nothing and fails.
    let again = bt(&["pack".as_ref(), archive.as_os_str()]);
    assert!(!again.status.success());
    assert!(String::from_utf8_lossy(&again.stderr).contains("already an archive"));
    // The JMX importer points at the right command.
    let imported = bt(&["import-jmx".as_ref(), archive.as_os_str(), "--dry-run".as_ref()]);
    assert!(!imported.status.success());
    assert!(String::from_utf8_lossy(&imported.stderr).contains("bt run"), "{}", String::from_utf8_lossy(&imported.stderr));
    let _ = std::fs::remove_dir_all(dir);
}

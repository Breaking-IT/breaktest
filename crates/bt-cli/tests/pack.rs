//! `bt pack`, then `bt check`, `bt validate` and `bt run` on the archive.
use bt_test_support::{HttpServer, TestDir};
use std::process::Command;

fn bt(args: &[&std::ffi::OsStr]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_bt"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn pack_then_check_validate_and_run_the_archive_of_a_typescript_project() {
    let server = HttpServer::ok();
    let address = server.address();
    let dir = TestDir::new("cli-pack");
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::create_dir_all(dir.join("flows")).unwrap();
    std::fs::write(dir.join("data/users.csv"), "name\nann\n").unwrap();
    std::fs::write(dir.join("staging.json"), r#"{"env": "staging"}"#).unwrap();
    std::fs::write(
        dir.join("flows/main.ts"),
        "import { flow } from 'breaktest';\nexport default flow({ name: 'main' }, async (vu) => {\n  const row = vu.csv('data/users.csv');\n  await vu.get(`/${vu.vars.env}/${row.name}`, { name: 'Home' });\n});\n",
    )
    .unwrap();
    // The configuration is evaluated when it is packed: `env` gives the --param-file value then.
    std::fs::write(
        dir.join("breaktest.config.ts"),
        format!("import {{ defineProject, env }} from 'breaktest';\nimport main from './flows/main';\nexport default defineProject({{\n  name: 'Shop',\n  profiles: {{ local: {{ http: {{ baseUrl: 'http://{address}' }}, variables: {{ env: env('env', 'staging') }} }} }},\n  tests: {{ smoke: {{ duration: '1m', profile: 'local', flows: [{{ flow: main, loops: 1 }}] }} }},\n}});\n"),
    )
    .unwrap();
    std::fs::write(dir.join("staging.json"), r#"{"env": "acc"}"#).unwrap();
    std::fs::create_dir_all(dir.join("recorded")).unwrap();
    std::fs::write(
        dir.join("recorded/home.json"),
        r#"{"version": 1, "id": "home"}"#,
    )
    .unwrap();
    std::fs::write(dir.join("recorded/home.response.body"), "ok").unwrap();
    std::fs::create_dir_all(dir.join("keys")).unwrap();
    std::fs::write(dir.join("keys/client.pem"), "-----BEGIN PRIVATE KEY-----\n").unwrap();
    let archive = dir.join("breaktest.config.btz");
    let stderr =
        |output: &std::process::Output| String::from_utf8_lossy(&output.stderr).into_owned();
    // An --include pattern stays inside the project folder; a key is packed only on request.
    let outside = bt(&[
        "pack".as_ref(),
        dir.as_os_str(),
        "--include".as_ref(),
        "../*".as_ref(),
    ]);
    assert!(
        !outside.status.success() && stderr(&outside).contains("inside the project folder"),
        "{}",
        stderr(&outside)
    );
    let key = bt(&[
        "pack".as_ref(),
        dir.as_os_str(),
        "--include".as_ref(),
        "keys/*".as_ref(),
    ]);
    assert!(
        !key.status.success() && stderr(&key).contains("--include-secrets"),
        "{}",
        stderr(&key)
    );
    assert!(!archive.exists());
    let with_key = dir.join("with-key.btz");
    let packed = bt(&[
        "pack".as_ref(),
        dir.as_os_str(),
        "--include".as_ref(),
        "keys/*".as_ref(),
        "--include-secrets".as_ref(),
        "-o".as_ref(),
        with_key.as_os_str(),
    ]);
    assert!(
        packed.status.success()
            && stderr(&packed).contains("warning: keys/client.pem looks like a private key"),
        "{}",
        stderr(&packed)
    );
    assert!(
        bt_plan::archive::Archive::open(&with_key)
            .unwrap()
            .get("keys/client.pem")
            .is_some()
    );
    std::fs::remove_file(&with_key).unwrap();
    #[cfg(unix)]
    {
        let outside = TestDir::new("cli-pack-outside");
        let elsewhere = outside.join("outside.json");
        std::fs::write(&elsewhere, "{}").unwrap();
        std::os::unix::fs::symlink(&elsewhere, dir.join("recorded/link.json")).unwrap();
        let link = bt(&[
            "pack".as_ref(),
            dir.as_os_str(),
            "--include".as_ref(),
            "recorded/*".as_ref(),
        ]);
        assert!(
            !link.status.success() && stderr(&link).contains("leads outside the project folder"),
            "{}",
            stderr(&link)
        );
        std::fs::remove_file(dir.join("recorded/link.json")).unwrap();
        std::fs::remove_file(elsewhere).unwrap();
    }
    assert!(!archive.exists());
    // --param-file: the configuration is evaluated with the file's values; --include adds the
    // recordings.
    let packed = bt(&[
        "pack".as_ref(),
        dir.as_os_str(),
        "--param-file".as_ref(),
        dir.join("staging.json").as_os_str(),
        "--include".as_ref(),
        "recorded/*".as_ref(),
    ]);
    assert!(
        packed.status.success(),
        "{}",
        String::from_utf8_lossy(&packed.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&packed.stdout).trim(),
        archive.display().to_string()
    );
    let opened = bt_plan::archive::Archive::open(&archive).unwrap();
    assert_eq!(
        opened.get("recorded/home.json").map(|b| b.to_vec()),
        Some(br#"{"version": 1, "id": "home"}"#.to_vec())
    );
    assert!(
        opened.get("recorded/home.response.body").is_some()
            && opened.get("keys/client.pem").is_none()
    );
    std::fs::remove_dir_all(dir.join("recorded")).unwrap();
    std::fs::remove_dir_all(dir.join("keys")).unwrap();
    // The archive holds all it needs: the sources and the data file are gone.
    std::fs::remove_file(dir.join("breaktest.config.ts")).unwrap();
    std::fs::remove_dir_all(dir.join("flows")).unwrap();
    std::fs::remove_dir_all(dir.join("data")).unwrap();
    std::fs::remove_file(dir.join("staging.json")).unwrap();

    let checked = bt(&[
        "--format".as_ref(),
        "json".as_ref(),
        "check".as_ref(),
        archive.as_os_str(),
    ]);
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stdout)
    );
    let report: serde_json::Value = serde_json::from_slice(&checked.stdout).unwrap();
    assert_eq!(report["errors"], 0, "{report}");

    let validated = bt(&["validate".as_ref(), archive.as_os_str()]);
    assert!(
        validated.status.success(),
        "{}{}",
        String::from_utf8_lossy(&validated.stdout),
        String::from_utf8_lossy(&validated.stderr)
    );
    // A run always says which test; without it the error lists the tests.
    let unnamed = bt(&["run".as_ref(), archive.as_os_str(), "--quiet".as_ref()]);
    assert!(!unnamed.status.success());
    assert!(
        String::from_utf8_lossy(&unnamed.stderr).contains("pass --test")
            && String::from_utf8_lossy(&unnamed.stderr).contains("`smoke`"),
        "{}",
        String::from_utf8_lossy(&unnamed.stderr)
    );
    let run = bt(&[
        "run".as_ref(),
        archive.as_os_str(),
        "--test".as_ref(),
        "smoke".as_ref(),
        "--quiet".as_ref(),
    ]);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        server.request_lines(),
        ["GET /acc/ann HTTP/1.1", "GET /acc/ann HTTP/1.1"]
    );

    // Packing an archive writes nothing and fails.
    let before = std::fs::read(&archive).unwrap();
    let again = bt(&["pack".as_ref(), archive.as_os_str()]);
    assert!(!again.status.success());
    assert_eq!(std::fs::read(&archive).unwrap(), before);
    // The JMX importer points at the right command.
    let imported = bt(&[
        "import-jmx".as_ref(),
        archive.as_os_str(),
        "--dry-run".as_ref(),
    ]);
    assert!(!imported.status.success());
    assert!(
        String::from_utf8_lossy(&imported.stderr).contains("bt run"),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    // Packing an archive says so.
    assert!(
        String::from_utf8_lossy(&again.stderr).contains("already an archive"),
        "{}",
        String::from_utf8_lossy(&again.stderr)
    );
}

#[test]
fn pack_without_data_reads_the_csv_from_beside_the_archive() {
    let server = HttpServer::ok();
    let address = server.address();
    let dir = TestDir::new("cli-pack-no-data");
    std::fs::create_dir_all(dir.join("project/data")).unwrap();
    let project = dir.join("project");
    std::fs::write(project.join("data/users.csv"), "name\nann\n").unwrap();
    std::fs::create_dir_all(project.join("flows")).unwrap();
    std::fs::write(
        project.join("flows/main.ts"),
        "import { flow } from 'breaktest';\nexport default flow({ name: 'main' }, async (vu) => {\n  const row = vu.csv('data/users.csv');\n  await vu.get(`/${row.name}`, { name: 'Home' });\n});\n",
    )
    .unwrap();
    std::fs::write(
        project.join("breaktest.config.ts"),
        format!("import {{ defineProject }} from 'breaktest';\nimport main from './flows/main';\nexport default defineProject({{\n  name: 'Shop',\n  profiles: {{ local: {{ http: {{ baseUrl: 'http://{address}' }} }} }},\n  tests: {{ smoke: {{ duration: '1m', profile: 'local', flows: [{{ flow: main, loops: 1 }}] }} }},\n}});\n"),
    )
    .unwrap();
    let stderr =
        |output: &std::process::Output| String::from_utf8_lossy(&output.stderr).into_owned();
    // Elsewhere, as on a load generator: the archive with the data beside it, or without.
    std::fs::create_dir_all(dir.join("run/data")).unwrap();
    let archive = dir.join("run/shop.btz");
    let packed = bt(&[
        "pack".as_ref(),
        project.as_os_str(),
        "--no-data".as_ref(),
        "-o".as_ref(),
        archive.as_os_str(),
        "--format".as_ref(),
        "json".as_ref(),
    ]);
    assert!(packed.status.success(), "{}", stderr(&packed));
    let report: serde_json::Value = serde_json::from_slice(&packed.stdout).unwrap();
    assert_eq!(report["external"], serde_json::json!(["data/users.csv"]));
    let opened = bt_plan::archive::Archive::open(&archive).unwrap();
    assert!(opened.get("data/users.csv").is_none());
    assert_eq!(opened.manifest.external, vec!["data/users.csv".to_owned()]);
    let missing = bt(&["validate".as_ref(), archive.as_os_str()]);
    assert!(!missing.status.success(), "{}", stderr(&missing));
    std::fs::write(dir.join("run/data/users.csv"), "name\nbob\n").unwrap();
    let validated = bt(&["validate".as_ref(), archive.as_os_str()]);
    assert!(validated.status.success(), "{}", stderr(&validated));
    assert!(
        server
            .request_lines()
            .iter()
            .any(|line| line.starts_with("GET /bob ")),
        "{:?}",
        server.request_lines()
    );
    // Packed with the data, the archive holds it and ignores the file beside it.
    let packed = bt(&[
        "pack".as_ref(),
        project.as_os_str(),
        "-o".as_ref(),
        archive.as_os_str(),
    ]);
    assert!(packed.status.success(), "{}", stderr(&packed));
    assert!(
        bt_plan::archive::Archive::open(&archive)
            .unwrap()
            .get("data/users.csv")
            .is_some()
    );
}

#[test]
fn unpack_gives_back_the_project_that_was_packed() {
    let dir = TestDir::new("cli-unpack");
    let project = dir.join("project");
    std::fs::create_dir_all(project.join("data")).unwrap();
    std::fs::create_dir_all(project.join("flows")).unwrap();
    std::fs::write(project.join("data/users.csv"), "name\nann\n").unwrap();
    let flow = "import { flow } from 'breaktest';\nexport default flow({ name: 'main' }, async (vu) => {\n  const row = vu.csv('data/users.csv');\n  await vu.get(`/${row.name}`, { name: 'Home' });\n});\n";
    std::fs::write(project.join("flows/main.ts"), flow).unwrap();
    let config = "import { defineProject } from 'breaktest';\nimport main from './flows/main';\nexport default defineProject({\n  name: 'Shop',\n  profiles: { local: { http: { baseUrl: 'http://127.0.0.1:9' } } },\n  tests: { smoke: { duration: '1m', profile: 'local', flows: [{ flow: main, loops: 1 }] } },\n});\n";
    std::fs::write(project.join("breaktest.config.ts"), config).unwrap();
    let stderr =
        |output: &std::process::Output| String::from_utf8_lossy(&output.stderr).into_owned();
    let archive = dir.join("shop.btz");
    let packed = bt(&[
        "pack".as_ref(),
        project.as_os_str(),
        "--no-data".as_ref(),
        "-o".as_ref(),
        archive.as_os_str(),
    ]);
    assert!(packed.status.success(), "{}", stderr(&packed));
    let unpacked = bt(&[
        "--format".as_ref(),
        "json".as_ref(),
        "unpack".as_ref(),
        archive.as_os_str(),
    ]);
    assert!(unpacked.status.success(), "{}", stderr(&unpacked));
    let report: serde_json::Value = serde_json::from_slice(&unpacked.stdout).unwrap();
    let folder = dir.join("shop");
    assert_eq!(
        report["files"],
        serde_json::json!(["breaktest.config.ts", "flows/main.ts"])
    );
    assert_eq!(report["missing"], serde_json::json!(["data/users.csv"]));
    assert_eq!(
        std::fs::read_to_string(folder.join("breaktest.config.ts")).unwrap(),
        config
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("flows/main.ts")).unwrap(),
        flow
    );
    assert!(!folder.join("flows/main.ts.map").exists());
    assert!(!folder.join("breaktest.project.json").exists());
    assert!(folder.join("tsconfig.json").is_file());
    // Unpacking again needs --replace; the left-out data is copied from beside the archive.
    let again = bt(&["unpack".as_ref(), archive.as_os_str()]);
    assert!(
        !again.status.success() && stderr(&again).contains("not empty"),
        "{}",
        stderr(&again)
    );
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("data/users.csv"), "name\nbob\n").unwrap();
    let replaced = bt(&["unpack".as_ref(), archive.as_os_str(), "--replace".as_ref()]);
    assert!(replaced.status.success(), "{}", stderr(&replaced));
    assert!(stderr(&replaced).contains("copied from beside it: data/users.csv"));
    assert_eq!(
        std::fs::read_to_string(folder.join("data/users.csv")).unwrap(),
        "name\nbob\n"
    );
    let checked = bt(&["check".as_ref(), folder.as_os_str()]);
    assert!(checked.status.success(), "{}", stderr(&checked));
}

use bt_test_support::{HttpServer, Response};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};

fn run(cwd: &std::path::Path, cloud: &HttpServer, args: &[&str]) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_bt"))
        .current_dir(cwd)
        .env("BT_CLOUD_URL", cloud.base_url())
        .env("BT_CLOUD_TOKEN", "private-credential")
        .env("BT_CLOUD_CACHE_DIR", cwd.join("cache"))
        .env("BT_CLOUD_ENABLED", "false")
        .env("BT_CLOUD_REQUIRED", "false")
        .env("BT_CLOUD_UPLOAD_SCENARIO", "false")
        .env("BT_CLOUD_NO_CACHE", "false")
        .args(args)
        .output()
        .unwrap();
    assert!(!format!("{output:?}").contains("private-credential"));
    output
}

#[test]
fn cloud_packages_round_trip_through_run_validate_and_pull() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let target = HttpServer::ok();
    std::fs::write(root.join("users.csv"), "user\noriginal\n").unwrap();
    std::fs::write(root.join("other.csv"), "user\ncustom\n").unwrap();
    std::fs::write(
        root.join("breaktest.config.ts"),
        format!(
            r#"
import {{ defineProject }} from 'breaktest';
import main from './main';
export default defineProject({{
  name:'Cloud test',
  profiles:{{ local:{{files:['users.csv'],http:{{baseUrl:'{}'}}}} }},
  tests:{{ load:{{duration:'10s',profile:'local',flows:[{{flow:main,loops:1}}]}} }},
}});
"#,
            target.base_url()
        ),
    )
    .unwrap();
    std::fs::write(
        root.join("main.ts"),
        r#"
import { flow } from 'breaktest';
export default flow({name:'main'}, async (vu) => {await vu.get('/' + vu.vars.user);});
"#,
    )
    .unwrap();
    let cache = Arc::new(Mutex::new(Vec::new()));
    let upload = cache.clone();
    let allowed = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let granted = allowed.clone();
    let cloud = HttpServer::start(move |request| {
        if !granted.load(std::sync::atomic::Ordering::Relaxed) {
            return Response::ok("").status(403);
        }
        if request.header("authorization") != Some("Bearer private-credential") {
            return Response::ok("").status(401);
        }
        let mut bytes = upload.lock().unwrap();
        let route = request.target.split('?').next().unwrap();
        if route.ends_with("/push") {
            *bytes = request.body.clone();
        }
        let hash = hex::encode(Sha256::digest(bytes.as_slice()));
        if route.ends_with("/check") && !bytes.is_empty() && !request.target.contains(&hash) {
            return Response::ok("unexpected package digest").status(400);
        }
        if route.ends_with("/download") {
            if !request.target.contains(&hash) || !request.target.contains("version=12") {
                return Response::ok("").status(400);
            }
            return Response::ok(bytes.clone());
        }
        if route.ends_with("/show") && !request.target.contains("forRun=true") {
            return Response::ok("").status(403);
        }
        Response::json(&json!({"scenario":"shop & cart","scenarioId":"id","version":12,"test":"load","project":"p","sha256":hash,"exists":!bytes.is_empty()}).to_string())
    });
    let success = |args: &[&str]| {
        let out = run(root, &cloud, args);
        assert!(out.status.success(), "{out:?}");
        out
    };
    let pushed = success(&[
        "cloud",
        "push",
        ".",
        "--project",
        "p",
        "--scenario",
        "shop & cart",
        "--test",
        "load",
    ]);
    assert_eq!(
        serde_json::from_slice::<Value>(&pushed.stdout).unwrap()["version"],
        12
    );
    success(&[
        "run",
        ".",
        "--cloud-upload-scenario",
        "--cloud-scenario",
        "shop & cart",
        "--cloud-project",
        "p",
        "--test",
        "load",
        "--no-db",
    ]);
    success(&[
        "run",
        "cloud://p/shop & cart@12",
        "--report",
        "result.html",
        "--users",
        "1",
        "--duration",
        "1s",
    ]);
    assert!(root.join("result.html").is_file());
    assert!(root.join("results").is_dir());
    let other_target = HttpServer::ok();
    success(&[
        "validate",
        "cloud://p/shop & cart",
        "--data-file",
        "users.csv=other.csv",
        "--base-url",
        &other_target.base_url(),
    ]);
    assert_eq!(other_target.requests()[0].target, "/custom");
    assert_eq!(target.requests()[0].target, "/original");
    success(&[
        "cloud",
        "pull",
        "cloud://p/shop & cart",
        "-o",
        "shop.btz",
        "--no-cache",
    ]);
    assert_eq!(
        std::fs::read(root.join("shop.btz")).unwrap(),
        *cache.lock().unwrap()
    );
    assert!(target.requests().len() >= 2);
    let requests = cloud.requests();
    let count = |suffix: &str| {
        requests
            .iter()
            .filter(|r| {
                r.target.starts_with(&format!(
                    "/api/cli/scenarios/{suffix}?project=p&scenario=shop+%26+cart"
                ))
            })
            .count()
    };
    assert_eq!(count("push"), 1);
    assert_eq!(count("check"), 2);
    assert_eq!(count("show"), 3);
    assert_eq!(count("download"), 2);
    allowed.store(false, std::sync::atomic::Ordering::Relaxed);
    let refused = run(root, &cloud, &["validate", "cloud://p/shop & cart@12"]);
    assert!(!refused.status.success());
    assert_eq!(cloud.requests().len(), requests.len() + 1);
}

#[test]
fn download_requires_verified_bytes_and_authorization() {
    let dir = tempfile::tempdir().unwrap();
    let cloud = HttpServer::start(|r| {
        if r.target.contains("/show") {
            Response::json(&json!({"sha256":"0".repeat(64),"version":1}).to_string())
        } else {
            Response::ok("wrong bytes")
        }
    });
    let args = ["cloud", "pull", "cloud://test", "-o", "out.btz"];
    let result = run(dir.path(), &cloud, &args);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("fingerprint mismatch"));
    assert!(!dir.path().join("out.btz").exists());
    let refused = HttpServer::start(|_| Response::ok("private-credential").status(403));
    assert!(!run(dir.path(), &refused, &args).status.success());
    assert_eq!(refused.requests().len(), 1);
}

#[test]
fn cloud_never_follows_credential_redirects() {
    let dir = tempfile::tempdir().unwrap();
    let destination = HttpServer::ok();
    let url = destination.base_url();
    let redirect =
        HttpServer::start(move |_| Response::ok("").status(307).header("Location", &url));
    assert!(
        !run(dir.path(), &redirect, &["cloud", "projects"])
            .status
            .success()
    );
    assert!(destination.requests().is_empty());
    assert!(
        !run(
            dir.path(),
            &redirect,
            &["cloud", "projects", "--url", "http://cloud.example"]
        )
        .status
        .success()
    );
    assert!(
        !run(
            dir.path(),
            &redirect,
            &["cloud", "show", "cloud://project/scenario@abc"]
        )
        .status
        .success()
    );
    assert_eq!(redirect.requests().len(), 1);
}

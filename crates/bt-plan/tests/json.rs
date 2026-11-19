//! Plans given as JSON data: `bt_plan::from_json`, and the resolved plan of a packed TypeScript
//! project, which is read as JSON.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bt-plan-json-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("data/users.csv"), "name\nann\n").unwrap();
    dir
}

/// A plan as a TypeScript project's configuration becomes: one flow of one script step.
fn plan() -> Value {
    let mut main = bt_plan::json::script_flow(&bt_plan::json::flow_script("await vu.get('/');"));
    main["name"] = json!("Main");
    json!({
        "version": 3,
        "name": "Shop",
        "profiles": {"local": {"default": true, "http": {"baseUrl": "http://localhost"}, "files": ["data/users.csv"]}},
        "tests": {"smoke": {"duration": "1m", "flows": [{"flow": "main", "loops": 1}]}},
        "flows": {"main": main},
    })
}

fn errors(loaded: &bt_plan::Loaded) -> Vec<String> {
    loaded.diagnostics.iter().filter(|d| d.severity == bt_plan::Severity::Error).map(ToString::to_string).collect()
}

#[test]
fn a_plan_given_as_data_is_decoded_and_checked() {
    let dir = folder("data");
    let loaded = bt_plan::from_json(&dir.join("plan.json"), &plan());
    assert_eq!(errors(&loaded), Vec::<String>::new());
    let model = loaded.plan.as_ref().unwrap();
    assert_eq!(model.flows["main"].name.as_deref(), Some("Main"));
    assert!(matches!(&model.flows["main"].steps[0], bt_plan::model::Step::Script(_)));
    // Files it names are found from its folder, as for any plan.
    assert!(loaded.references.iter().any(|r| r.relative == "data/users.csv"), "{:?}", loaded.references);
    assert_eq!(bt_plan::json::flow_script("x();"), "\"use flow\";\nasync function main(vu) {\nx();\n}\n");

    // The same checks as a TypeScript project's plan: a workload naming no flow, a missing file.
    let mut wrong = plan();
    wrong["tests"]["smoke"]["flows"][0]["flow"] = json!("nothing");
    wrong["profiles"]["local"]["files"] = json!(["data/missing.csv"]);
    let found = errors(&bt_plan::from_json(&dir.join("plan.json"), &wrong));
    assert!(found.iter().any(|e| e.contains("nothing")), "{found:?}");
    assert!(found.iter().any(|e| e.contains("missing.csv")), "{found:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn data_that_is_not_a_plan_says_where() {
    let mut wrong = plan();
    wrong["flows"]["main"]["steps"][0]["script"]["inlined"] = json!("x");
    let loaded = bt_plan::from_json(Path::new("/tmp/wrong.json"), &wrong);
    assert!(loaded.plan.is_none());
    let schema: Vec<_> = loaded.diagnostics.iter().filter(|d| d.code == "schema").collect();
    assert_eq!(schema.len(), 1, "{:?}", loaded.diagnostics);
    assert_eq!(schema[0].path, "flows.main.steps[0].script.inlined");
    let error = bt_plan::json::decode(&wrong).unwrap_err();
    assert!(error.starts_with("flows.main.steps[0].script.inlined: unknown key `inlined`"), "{error}");

    let text = bt_plan::from_json_text(Path::new("/tmp/broken.json"), "{\"version\": ");
    assert_eq!(text.diagnostics[0].code, "json-syntax", "{:?}", text.diagnostics);
    assert!(text.plan.is_none());
    let good = bt_plan::from_json_text(Path::new("/tmp/good.json"), &plan().to_string());
    assert!(good.plan.is_some() && !good.diagnostics.iter().any(|d| d.code == "schema" || d.code == "json-syntax"));
}

fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        out.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(bytes).unwrap();
    }
    out.finish().unwrap().into_inner()
}

#[test]
fn a_packed_typescript_project_is_read_as_json() {
    let dir = folder("pack");
    let resolved = serde_json::to_vec_pretty(&plan()).unwrap();
    let metadata = json!({"schemaVersion": 1, "requiredSecretBindings": ["TOKEN"]}).to_string().into_bytes();
    let files = BTreeMap::from([("data/users.csv".to_owned(), b"name\nann\n".to_vec()), ("breaktest.project.json".to_owned(), metadata.clone())]);
    let archive = dir.join("shop.btz");
    std::fs::write(&archive, bt_plan::archive::write(bt_plan::json::RESOLVED, &resolved, &files, None, "test").unwrap()).unwrap();
    let opened = bt_plan::archive::Archive::open(&archive).unwrap();
    assert_eq!(opened.manifest.format, bt_plan::archive::FORMAT);
    assert!(opened.manifest.files.contains_key("plan.json"));
    let loaded = bt_plan::check(&archive);
    assert_eq!(errors(&loaded), Vec::<String>::new());
    assert_eq!(loaded.plan.as_ref().unwrap().flows.len(), 1);
    assert_eq!(loaded.required_secrets, ["TOKEN"]);
    assert_eq!(loaded.files[0].path, bt_plan::load::normalise(&archive).join(bt_plan::json::RESOLVED));

    // Packed before format 2: the same JSON, kept under `plan.yaml`.
    let legacy = dir.join("legacy.btz");
    let stored: [(&str, &[u8]); 3] = [("plan.yaml", &resolved), ("files/data/users.csv", b"name\nann\n"), ("files/breaktest.project.json", &metadata)];
    let manifest = bt_plan::archive::Manifest {
        format: bt_plan::archive::LEGACY_FORMAT,
        entry: bt_plan::json::RESOLVED.into(),
        engine: "old".into(),
        params: None,
        files: stored.iter().map(|(name, bytes)| (name.to_string(), bt_plan::archive::FileEntry { size: bytes.len() as u64, sha256: bt_plan::archive::sha256(bytes) })).collect(),
        total_size: stored.iter().map(|(_, b)| b.len() as u64).sum(),
        external: vec![],
    };
    let manifest = serde_json::to_vec(&manifest).unwrap();
    let mut entries: Vec<(&str, &[u8])> = vec![("manifest.json", &manifest)];
    entries.extend(stored);
    std::fs::write(&legacy, zip(&entries)).unwrap();
    let loaded = bt_plan::check(&legacy);
    assert_eq!(errors(&loaded), Vec::<String>::new());
    assert_eq!(loaded.required_secrets, ["TOKEN"]);
    assert_eq!(loaded.plan.unwrap().tests["smoke"].flows[0].loops, Some(1));

    // A resolved plan that is not JSON is an error of the archive's plan, not a YAML one.
    let broken = dir.join("broken.btz");
    std::fs::write(&broken, bt_plan::archive::write(bt_plan::json::RESOLVED, b"version: 3\n", &BTreeMap::new(), None, "test").unwrap()).unwrap();
    let loaded = bt_plan::check(&broken);
    assert_eq!(loaded.diagnostics[0].code, "json-syntax", "{:?}", loaded.diagnostics);
    std::fs::remove_dir_all(dir).unwrap();
}

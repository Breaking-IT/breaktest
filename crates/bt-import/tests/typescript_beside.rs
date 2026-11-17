//! A JMX opened by Studio becomes a TypeScript project in a new folder beside it.

use std::path::Path;

fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

#[test]
fn a_jmx_becomes_a_typescript_project_beside_itself_and_a_second_import_takes_a_new_folder() {
    let dir = std::env::temp_dir().join(format!("bt-import-beside-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("shop.jmx");
    std::fs::copy(fixture("extractors.jmx"), &source).unwrap();
    let (config, imported) = bt_import::import_typescript_beside(&source).unwrap();
    assert_eq!(config, dir.join("shop-plan/breaktest.config.ts"));
    assert!(imported.report.summary().contains("requests"));
    assert!(std::fs::read_to_string(&config).unwrap().contains("defineProject"));
    assert!(dir.join("shop-plan/import-report.json").is_file());
    bt_plan::typescript::prepare(&config).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(bt_import::import_typescript_beside(&source).unwrap().0, dir.join("shop-plan-2/breaktest.config.ts"));
    // What TypeScript cannot hold yet is refused before anything is written.
    let classic = dir.join("classic.jmx");
    std::fs::copy(fixture("classic.jmx"), &classic).unwrap();
    std::fs::copy(fixture("customers.csv"), dir.join("customers.csv")).unwrap();
    assert!(bt_import::import_typescript_beside(&classic).err().unwrap().contains("manual TypeScript conversion"));
    assert!(!dir.join("classic-plan").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

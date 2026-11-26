//! A JMX opened by Studio becomes a TypeScript project in a new folder beside it.

use std::path::Path;

fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

#[test]
fn a_jmx_becomes_a_typescript_project_beside_itself_and_a_second_import_takes_a_new_folder() {
    let dir = bt_test_support::TestDir::new("import-beside");
    let source = dir.join("shop.jmx");
    std::fs::copy(fixture("extractors.jmx"), &source).unwrap();
    let (config, imported) = bt_import::import_typescript_beside(&source).unwrap();
    assert_eq!(config, dir.join("shop-plan/breaktest.config.ts"));
    assert!(imported.report.summary().contains("requests"));
    assert!(
        std::fs::read_to_string(&config)
            .unwrap()
            .contains("defineProject")
    );
    assert!(dir.join("shop-plan/import-report.json").is_file());
    bt_plan::typescript::prepare(&config).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(
        bt_import::import_typescript_beside(&source).unwrap().0,
        dir.join("shop-plan-2/breaktest.config.ts")
    );
    // What TypeScript cannot say as the JMX did is marked where it stood; the import goes on.
    let classic = dir.join("classic.jmx");
    std::fs::copy(fixture("classic.jmx"), &classic).unwrap();
    std::fs::copy(fixture("customers.csv"), dir.join("customers.csv")).unwrap();
    let (config, imported) = bt_import::import_typescript_beside(&classic).unwrap();
    assert_eq!(config, dir.join("classic-plan/breaktest.config.ts"));
    // Each flow a module of its own, the markers in them.
    let flows: String = std::fs::read_dir(dir.join("classic-plan/flows"))
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect();
    assert!(flows.contains("TODO(bt import)"), "{flows}");
    assert!(!imported.report.manual.is_empty());
}

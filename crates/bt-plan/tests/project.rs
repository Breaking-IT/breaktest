//! A project folder: a manifest with flows and shared blocks in their own files.

use bt_plan::{Buffers, check, check_buffers};
use std::path::{Path, PathBuf};

fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/projects/basic")
}

#[test]
fn folder_loads_flows_and_shared_blocks_from_their_files() {
    for path in [project(), project().join("breaktest.yaml")] {
        let loaded = check(&path);
        let text: Vec<String> = loaded.diagnostics.iter().map(|d| d.to_string()).collect();
        assert!(text.is_empty(), "{}", text.join("\n"));
        let plan = loaded.plan.as_ref().unwrap();
        assert_eq!(plan.flows.keys().collect::<Vec<_>>(), ["browse", "buy"]);
        assert_eq!(plan.shared.transactions.keys().collect::<Vec<_>>(), ["home"]);
        assert_eq!(plan.shared.headers["api"]["Accept"], "application/json");
        assert_eq!(loaded.root.as_deref(), Some(project().as_path()));
        // `include: shared/transactions/home.yaml` finds the shared block read with the project.
        assert_eq!(loaded.fragments.len(), 1);
    }
}

#[test]
fn problems_are_reported_in_the_file_they_are_in() {
    let mut buffers = Buffers::new();
    buffers.insert(project().join("flows/browse.yaml"), "name: Browse\nsteps:\n  - request:\n      name: Products\n      method: post\n      path: /products\n".into());
    let loaded = check_buffers(&project(), buffers);
    let method = loaded.diagnostics.iter().find(|d| d.code == "method").expect("method diagnostic");
    assert!(method.file.ends_with("flows/browse.yaml"), "{}", method.file.display());
    assert_eq!(method.line, 5);
    assert_eq!(method.path, "steps[0].request.method");
}

#[test]
fn a_flow_id_is_used_once() {
    let mut buffers = Buffers::new();
    let manifest = project().join("breaktest.yaml");
    let text = std::fs::read_to_string(&manifest).unwrap() + "flows:\n  browse:\n    steps:\n      - request: {name: Home, path: /}\n";
    buffers.insert(manifest, text);
    let loaded = check_buffers(&project(), buffers);
    let duplicate = loaded.diagnostics.iter().find(|d| d.code == "duplicate-flow").expect("duplicate-flow");
    assert!(duplicate.file.ends_with("flows/browse.yaml"));
}

#[test]
fn outline_groups_nodes_by_section_with_their_file() {
    let loaded = check(&project());
    let outline = bt_plan::outline::outline(&loaded);
    let top: Vec<(&str, &str, &str)> = outline.iter().map(|n| (n.section.as_str(), n.kind.as_str(), n.file.as_str())).collect();
    assert_eq!(top, [
        ("tests", "test", ""),
        ("flows", "flow", "flows/browse.yaml"),
        ("flows", "flow", "flows/buy.yaml"),
        ("shared", "fragment", "shared/transactions/home.yaml"),
        ("shared", "headerProfile", "shared/headers/api.yaml"),
        ("profiles", "profile", ""),
        ("files", "file", "data/customers.csv"),
    ]);
    let browse = &outline[1];
    assert!(browse.path.is_empty());
    let products = &browse.children[1];
    assert_eq!(products.path, ["steps", "1", "request"]);
    assert_eq!(products.file, "flows/browse.yaml");
    assert_eq!(products.line, 4);
}

#[test]
fn a_single_file_plan_is_unchanged() {
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/plans/broken.yaml");
    let loaded = check(&example);
    assert!(loaded.root.is_none());
    let outline = bt_plan::outline::outline(&loaded);
    assert!(outline.iter().all(|n| n.file.is_empty()));
    assert!(outline.iter().any(|n| n.path == ["flows", "checkout"] || n.kind == "flow" && n.path[0] == "flows"));
}

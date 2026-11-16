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

/// A project in a scratch folder: the manifest text and its other files.
fn scratch(name: &str, manifest: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bt-include-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (file, text) in [("breaktest.yaml", manifest)].iter().chain(files) {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

const HEAD: &str = "version: 3\nname: P\nprofiles: {local: {http: {baseUrl: 'http://localhost'}}}\n";
const FLOW: &str = "steps:\n  - request: {name: Home, path: /}\n";

/// Checked, without the note that the plan has no tests.
fn checked(path: &Path) -> bt_plan::Loaded {
    quiet(check(path))
}

fn quiet(mut loaded: bt_plan::Loaded) -> bt_plan::Loaded {
    loaded.diagnostics.retain(|d| d.code != "no-tests");
    loaded
}

fn codes(loaded: &bt_plan::Loaded) -> Vec<(&'static str, String)> {
    loaded.diagnostics.iter().map(|d| (d.code, d.message.clone())).collect()
}

#[test]
fn a_folder_include_reads_every_yaml_file_directly_in_it() {
    let dir = scratch("folder", &format!("{HEAD}include: [flows/, shared/headers, shared/transactions/]\n"), &[
        ("flows/browse.yaml", FLOW), ("flows/buy.yml", FLOW), ("flows/notes.txt", "not a flow"), ("flows/old/gone.yaml", FLOW),
        ("shared/headers/api.yaml", "Accept: application/json\n"), ("shared/transactions/home.yaml", FLOW),
    ]);
    let loaded = checked(&dir);
    assert!(loaded.diagnostics.is_empty(), "{:?}", codes(&loaded));
    let plan = loaded.plan.as_ref().unwrap();
    assert_eq!(plan.flows.keys().collect::<Vec<_>>(), ["browse", "buy"]);
    assert_eq!(plan.shared.headers.keys().collect::<Vec<_>>(), ["api"]);
    assert_eq!(plan.shared.transactions.keys().collect::<Vec<_>>(), ["home"]);
    // A new file in an included folder is read without a change to the manifest.
    std::fs::write(dir.join("flows/later.yaml"), FLOW).unwrap();
    assert_eq!(checked(&dir).plan.unwrap().flows.keys().collect::<Vec<_>>(), ["browse", "buy", "later"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_pattern_and_a_single_file_include_only_what_they_name() {
    let dir = scratch("glob", &format!("{HEAD}include:\n  - flows/checkout-*.yaml\n  - shared/transactions/home.yaml\n  - flows/checkout-a.yaml\n"), &[
        ("flows/checkout-a.yaml", FLOW), ("flows/checkout-b.yaml", FLOW), ("flows/browse.yaml", FLOW),
        ("shared/transactions/home.yaml", FLOW), ("shared/transactions/login.yaml", FLOW),
    ]);
    let loaded = checked(&dir);
    let plan = loaded.plan.as_ref().unwrap();
    // A file two entries name is read once.
    assert_eq!(plan.flows.keys().collect::<Vec<_>>(), ["checkout-a", "checkout-b"]);
    assert_eq!(plan.shared.transactions.keys().collect::<Vec<_>>(), ["home"]);
    let found = codes(&loaded);
    assert_eq!(found.iter().map(|(code, _)| *code).collect::<Vec<_>>(), ["not-included", "not-included"], "{found:?}");
    assert!(found[0].1.contains("`flows/browse.yaml` is not included by breaktest.yaml"), "{found:?}");
    assert!(found[1].1.contains("`shared/transactions/login.yaml` is not included by breaktest.yaml"), "{found:?}");
    assert!(!loaded.has_errors());
    assert!(loaded.diagnostics.iter().all(|d| d.file.ends_with("breaktest.yaml") && d.severity == bt_plan::Severity::Warning));
    // `**` goes through folders.
    std::fs::write(dir.join("breaktest.yaml"), format!("{HEAD}include: ['**/*.yaml']\n")).unwrap();
    let plan = checked(&dir).plan.unwrap();
    assert_eq!(plan.flows.len(), 3);
    assert_eq!(plan.shared.transactions.len(), 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_manifest_without_include_has_only_what_is_written_in_it() {
    let inline = "flows:\n  main:\n    steps:\n      - request: {name: Home, path: /}\n";
    let dir = scratch("none", &format!("{HEAD}{inline}"), &[("flows/browse.yaml", FLOW), ("shared/headers/api.yaml", "A: b\n")]);
    let loaded = checked(&dir);
    let plan = loaded.plan.as_ref().unwrap();
    assert_eq!(plan.flows.keys().collect::<Vec<_>>(), ["main"]);
    assert!(plan.shared.headers.is_empty());
    assert_eq!(loaded.files.len(), 1, "files that are not included are not opened");
    let found = codes(&loaded);
    assert_eq!(found.iter().map(|(code, _)| *code).collect::<Vec<_>>(), ["not-included", "not-included"], "{found:?}");
    // Without files beside it there is nothing to say.
    std::fs::remove_dir_all(dir.join("flows")).unwrap();
    std::fs::remove_dir_all(dir.join("shared")).unwrap();
    assert!(checked(&dir).diagnostics.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_include_that_matches_nothing_is_a_warning() {
    let dir = scratch("empty", &format!("{HEAD}include: [flows/, shared/headers/, flows/checkout-*.yaml, flows/gone.yaml]\n"), &[("flows/main.yaml", FLOW)]);
    let loaded = checked(&dir);
    let found: Vec<(&str, usize, &str)> = loaded.diagnostics.iter().map(|d| (d.code, d.line, d.path.as_str())).collect();
    assert_eq!(found, [("include-empty", 4, "include[1]"), ("include-empty", 4, "include[2]"), ("include-empty", 4, "include[3]")]);
    assert!(loaded.diagnostics[0].message.contains("`shared/headers/` matches no file"));
    assert!(!loaded.has_errors());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_include_stays_inside_the_project() {
    let dir = scratch("escape", &format!("{HEAD}include: [flows/, ../other/, /etc/flows/, flows/../../x.yaml, 'C:\\flows\\']\n"), &[("flows/main.yaml", FLOW)]);
    std::fs::create_dir_all(dir.parent().unwrap().join("other")).unwrap();
    let loaded = checked(&dir);
    let found: Vec<(&str, &str)> = loaded.diagnostics.iter().map(|d| (d.code, d.path.as_str())).collect();
    assert_eq!(found, [("include-path", "include[1]"), ("include-path", "include[2]"), ("include-path", "include[3]"), ("include-path", "include[4]")]);
    assert!(loaded.has_errors());
    assert!(loaded.diagnostics[0].message.contains("must stay inside the project folder"));
    assert_eq!(loaded.plan.as_ref().unwrap().flows.keys().collect::<Vec<_>>(), ["main"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn what_an_included_file_is_comes_from_its_folder_or_its_schema_line() {
    let dir = scratch("kind", &format!("{HEAD}include: [flows/, parts/]\n"), &[
        ("flows/main.yaml", "steps:\n  - call: login\n  - request: {name: Home, path: /, useHeaders: [api]}\n"),
        ("parts/login.yaml", "# yaml-language-server: $schema=../schemas/fragment.schema.json\nsteps:\n  - request: {name: Login, path: /login}\n"),
        ("parts/api.yaml", "# yaml-language-server: $schema=https://example.test/headers.schema.json\nAccept: application/json\n"),
        ("parts/extra.yaml", "# yaml-language-server: $schema=../schemas/flow.schema.json\nsteps:\n  - request: {name: Extra, path: /extra}\n"),
    ]);
    let loaded = checked(&dir);
    assert!(loaded.diagnostics.is_empty(), "{:?}", codes(&loaded));
    let plan = loaded.plan.as_ref().unwrap();
    assert_eq!(plan.flows.keys().collect::<Vec<_>>(), ["main", "extra"]);
    assert_eq!(plan.shared.transactions.keys().collect::<Vec<_>>(), ["login"]);
    assert_eq!(plan.shared.headers.keys().collect::<Vec<_>>(), ["api"]);
    // Without the line, and outside the three folders, nothing says what the file is.
    std::fs::write(dir.join("parts/unknown.yaml"), FLOW).unwrap();
    let loaded = checked(&dir);
    let found = codes(&loaded);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "include-kind");
    assert!(found[0].1.contains("`parts/unknown.yaml`"), "{found:?}");
    assert!(loaded.has_errors());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_included_file_and_the_manifest_cannot_both_define_an_id() {
    let dir = scratch("duplicate", &format!("{HEAD}include: [flows/, more/flows/]\n"), &[("flows/main.yaml", FLOW), ("more/flows/main.yaml", FLOW)]);
    let loaded = checked(&dir);
    let duplicate = loaded.diagnostics.iter().find(|d| d.code == "duplicate-flow").expect("duplicate-flow");
    assert!(duplicate.file.ends_with("more/flows/main.yaml"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn include_is_for_a_project_manifest() {
    let dir = scratch("single", HEAD, &[("plan.yaml", &format!("{HEAD}include: [flows/]\nflows:\n  main:\n    {}", FLOW.replace("\n  ", "\n      ")))]);
    let loaded = checked(&dir.join("plan.yaml"));
    assert_eq!(loaded.diagnostics.iter().map(|d| d.code).collect::<Vec<_>>(), ["include-not-project"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unsaved_files_count_for_an_include() {
    let dir = scratch("buffers", &format!("{HEAD}include: [flows/]\n"), &[]);
    let mut buffers = Buffers::new();
    buffers.insert(dir.join("flows/new.yaml"), FLOW.into());
    let loaded = quiet(check_buffers(&dir, buffers));
    assert!(loaded.diagnostics.is_empty(), "{:?}", codes(&loaded));
    assert_eq!(loaded.plan.unwrap().flows.keys().collect::<Vec<_>>(), ["new"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_manifest_is_never_one_of_its_own_files() {
    let dir = scratch("self", &format!("{HEAD}include: ['**/*.yaml', '*.yaml']\n"), &[("flows/main.yaml", FLOW), ("parts/x.yaml", "# yaml-language-server: $schema=../schemas/flow.schema.json#/definitions/Flow\nsteps:\n  - request: {name: X, path: /x}\n")]);
    let loaded = checked(&dir);
    // A `$schema` line with a fragment after the file name says what the file is too.
    assert!(loaded.diagnostics.iter().all(|d| d.code == "include-empty"), "{:?}", codes(&loaded));
    assert_eq!(loaded.plan.as_ref().unwrap().flows.keys().collect::<Vec<_>>(), ["main", "x"]);
    std::fs::write(dir.join("breaktest.yaml"), format!("{HEAD}include: [flows/, breaktest.yaml]\n")).unwrap();
    let loaded = checked(&dir);
    let found = codes(&loaded);
    assert_eq!(found.iter().map(|(code, _)| *code).collect::<Vec<_>>(), ["include-path"], "{found:?}");
    assert!(found[0].1.contains("is breaktest.yaml itself"), "{found:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn hidden_files_are_read_only_when_named() {
    let dir = scratch("hidden", &format!("{HEAD}include: [flows/, 'shared/**/*.yaml']\n"), &[
        ("flows/main.yaml", FLOW), ("flows/.hidden.yaml", FLOW), ("shared/transactions/.draft.yaml", FLOW), ("flows/.git/x.yaml", FLOW),
    ]);
    let loaded = checked(&dir);
    assert_eq!(loaded.plan.as_ref().unwrap().flows.keys().collect::<Vec<_>>(), ["main"]);
    let found = codes(&loaded);
    assert_eq!(found.iter().map(|(code, _)| *code).collect::<Vec<_>>(), ["not-included", "include-empty", "not-included"], "{found:?}");
    assert!(found[0].1.contains("`flows/.hidden.yaml` is not included") && found[0].1.contains("starts with `.`"), "{found:?}");
    assert!(found[2].1.contains("`shared/transactions/.draft.yaml`"), "{found:?}");
    assert_eq!(loaded.skipped.iter().map(|s| (s.code, s.path.ends_with("flows/.hidden.yaml"))).collect::<Vec<_>>(), [("not-included", true), ("not-included", false)]);
    // Named, it is read.
    std::fs::write(dir.join("breaktest.yaml"), format!("{HEAD}include: [flows/, flows/.hidden.yaml]\n")).unwrap();
    let loaded = checked(&dir);
    assert!(loaded.diagnostics.is_empty(), "{:?}", codes(&loaded));
    assert_eq!(loaded.plan.as_ref().unwrap().flows.keys().collect::<Vec<_>>(), ["main", ".hidden"]);
    // An unsaved hidden file is left out the same way.
    std::fs::write(dir.join("breaktest.yaml"), format!("{HEAD}include: [flows/]\n")).unwrap();
    let mut buffers = Buffers::new();
    buffers.insert(dir.join("flows/.new.yaml"), FLOW.into());
    buffers.insert(dir.join("flows/.cache/deep.yaml"), FLOW.into());
    let loaded = quiet(check_buffers(&dir, buffers));
    assert_eq!(loaded.plan.as_ref().unwrap().flows.keys().collect::<Vec<_>>(), ["main"]);
    assert_eq!(codes(&loaded).iter().filter(|(code, message)| *code == "not-included" && message.contains("`flows/.new.yaml`")).count(), 1, "{:?}", codes(&loaded));
    // And so is one in a packed project.
    let archive = dir.with_extension("btz");
    let files: std::collections::BTreeMap<String, Vec<u8>> = ["flows/main.yaml", "flows/.hidden.yaml"].map(|f| (f.to_owned(), FLOW.as_bytes().to_vec())).into();
    std::fs::write(&archive, bt_plan::archive::write("breaktest.yaml", format!("{HEAD}include: [flows/]\n").as_bytes(), &files, None, "test").unwrap()).unwrap();
    let loaded = checked(&archive);
    assert_eq!(loaded.plan.as_ref().unwrap().flows.keys().collect::<Vec<_>>(), ["main"]);
    assert!(codes(&loaded).iter().any(|(code, message)| *code == "not-included" && message.contains("`flows/.hidden.yaml`")), "{:?}", codes(&loaded));
    std::fs::remove_file(archive).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn yaml_extensions_and_names_ignore_case_like_the_file_system() {
    let dir = scratch("case", &format!("{HEAD}include: [flows/]\n"), &[("flows/UP.YAML", FLOW), ("flows/main.Yml", FLOW)]);
    let loaded = checked(&dir);
    assert!(loaded.diagnostics.is_empty(), "{:?}", codes(&loaded));
    assert_eq!(loaded.plan.as_ref().unwrap().flows.keys().collect::<Vec<_>>(), ["UP", "main"]);
    // Only a file system that ignores case finds `main.Yml` for `Main.yml`.
    if dir.join("flows/MAIN.YML").exists() {
        std::fs::write(dir.join("breaktest.yaml"), format!("{HEAD}include: [flows/Main.yml, Flows/UP.yaml]\n")).unwrap();
        let loaded = checked(&dir);
        assert!(loaded.diagnostics.is_empty(), "{:?}", codes(&loaded));
        assert_eq!(loaded.plan.as_ref().unwrap().flows.keys().collect::<Vec<_>>(), ["main", "UP"]);
        std::fs::write(dir.join("breaktest.yaml"), format!("{HEAD}include: [Flows/]\n")).unwrap();
        let loaded = checked(&dir);
        assert!(loaded.diagnostics.is_empty(), "{:?}", codes(&loaded));
        assert_eq!(loaded.plan.as_ref().unwrap().flows.len(), 2);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn links_stay_inside_the_project() {
    let dir = scratch("links", &format!("{HEAD}include: [flows/]\n"), &[("flows/main.yaml", FLOW), ("parts/flows/inside.yaml", FLOW)]);
    let outside = dir.with_extension("outside");
    let _ = std::fs::remove_dir_all(&outside);
    std::fs::create_dir_all(outside.join("flows")).unwrap();
    std::fs::write(outside.join("flows/x.yaml"), FLOW).unwrap();
    std::os::unix::fs::symlink(outside.join("flows/x.yaml"), dir.join("flows/evil.yaml")).unwrap();
    std::os::unix::fs::symlink("../parts/flows/inside.yaml", dir.join("flows/linked.yaml")).unwrap();
    std::os::unix::fs::symlink(outside.join("flows"), dir.join("away")).unwrap();
    let loaded = checked(&dir);
    assert_eq!(loaded.plan.as_ref().unwrap().flows.keys().collect::<Vec<_>>(), ["linked", "main"]);
    let found = codes(&loaded);
    assert_eq!(found.iter().map(|(code, _)| *code).collect::<Vec<_>>(), ["include-path"], "{found:?}");
    assert!(found[0].1.contains("`flows/evil.yaml` leads outside the project folder"), "{found:?}");
    std::fs::write(dir.join("breaktest.yaml"), format!("{HEAD}include: [away/, 'away/*.yaml', flows/main.yaml]\n")).unwrap();
    let loaded = checked(&dir);
    assert_eq!(loaded.plan.as_ref().unwrap().flows.keys().collect::<Vec<_>>(), ["main"]);
    let found = codes(&loaded);
    assert_eq!(found.iter().filter(|(code, message)| *code == "include-path" && message.contains("leads outside")).count(), 2, "{found:?}");
    std::fs::remove_dir_all(outside).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

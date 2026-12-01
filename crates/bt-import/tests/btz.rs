//! Adding a packed project (.btz) to an open project: `bt_import::btz::import_into`.
use bt_codegen::config::Config;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// A pack as `bt pack` writes it: the project's files, a source map per module and the pack
/// metadata. `external` data files are listed without their contents.
fn pack(dir: &Path, name: &str, files: &[(&str, &str)], external: &[&str]) -> PathBuf {
    let mut packed: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for (path, text) in files {
        packed.insert((*path).to_owned(), text.as_bytes().to_vec());
        if path.ends_with(".ts") {
            packed.insert(format!("{path}.map"), b"{\"version\":3}".to_vec());
        }
    }
    packed.insert(
        "breaktest.project.json".into(),
        br#"{"entryModule":"breaktest.config.ts"}"#.to_vec(),
    );
    let bytes = bt_plan::archive::write_with_external(
        "breaktest.resolved.json",
        b"{}",
        &packed,
        "0.0.3",
        external.iter().map(|s| (*s).to_owned()).collect(),
    )
    .unwrap();
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

const SHOP_CONFIG: &str = r#"import { defineProject, env } from "breaktest";
import browse from "./typescript/browse";
import { checkout } from "./typescript/checkout";

export default defineProject({
  name: "Shop",
  secrets: ["shopToken"],
  profiles: {
    local: {
      default: true,
      http: { baseUrl: env("base", "http://127.0.0.1:8080") },
    },
    acceptance: {
      http: { baseUrl: "https://shop.acceptance.example" },
    },
  },
  tests: {
    load: {
      duration: "10m",
      profile: "acceptance",
      flows: [{ flow: browse, stages: [{ users: 10 }] }, { flow: checkout, stages: [{ users: 2 }] }],
    },
    smoke: {
      duration: "1m",
      flows: [{ flow: browse, loops: 1 }],
    },
  },
});
"#;

fn shop_files() -> Vec<(&'static str, &'static str)> {
    vec![
        ("breaktest.config.ts", SHOP_CONFIG),
        (
            "typescript/browse.ts",
            "import { flow } from \"breaktest\";\nimport { home } from \"./pages\";\nexport default flow({ name: \"Browse\" }, async (vu) => { await home(vu); });\n",
        ),
        (
            "typescript/pages.ts",
            "export async function home(vu: any) { await vu.get(\"/\"); }\n",
        ),
        (
            "typescript/checkout.ts",
            "import { csv, flow } from \"breaktest\";\nconst customers = csv(\"data/customers.csv\");\nexport const checkout = flow({ name: \"Checkout\" }, async (vu) => { const row = customers.next(vu); await vu.post(\"/buy\", { body: row.email }); });\n",
        ),
        ("data/customers.csv", "email\nann@example.test\n"),
    ]
}

fn starter(dir: &Path) -> PathBuf {
    bt_codegen::starter::create(dir, "open").unwrap()
}

#[test]
fn a_pack_adds_its_modules_data_tests_and_profiles_to_the_open_project() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = starter(dir.path());
    let root = manifest.parent().unwrap();
    let source = pack(dir.path(), "Shop Pack.btz", &shop_files(), &[]);
    let imported = bt_import::btz::import_into(&source, &manifest).unwrap();

    assert_eq!(imported.folder, "flows/shop-pack");
    assert_eq!(
        imported.files,
        [
            "data/customers.csv",
            "flows/shop-pack/browse.ts",
            "flows/shop-pack/checkout.ts",
            "flows/shop-pack/pages.ts",
        ]
    );
    assert_eq!(imported.module, root.join("flows/shop-pack/browse.ts"));
    for (written, original) in [
        ("flows/shop-pack/browse.ts", "typescript/browse.ts"),
        ("flows/shop-pack/pages.ts", "typescript/pages.ts"),
        ("data/customers.csv", "data/customers.csv"),
    ] {
        let expected = shop_files()
            .into_iter()
            .find(|(p, _)| *p == original)
            .unwrap()
            .1;
        assert_eq!(fs::read_to_string(root.join(written)).unwrap(), expected);
    }
    assert!(!root.join("flows/shop-pack/browse.ts.map").exists());
    assert!(!root.join("breaktest.project.json").exists());
    assert!(!root.join("flows/shop-pack/breaktest.config.ts").exists());

    let config = fs::read_to_string(&manifest).unwrap();
    assert!(
        config.contains("import browse from \"./flows/shop-pack/browse\";")
            && config.contains("import { checkout } from \"./flows/shop-pack/checkout\";"),
        "{config}"
    );
    // `defineProject` and `env` from "breaktest": the project imports the one, not the other.
    assert!(
        config.contains("import { env } from \"breaktest\";"),
        "{config}"
    );
    assert_eq!(config.matches("defineProject }").count(), 1, "{config}");
    let read = Config::read(&config).unwrap();
    let tests = read.tests.unwrap();
    let names: Vec<&str> = tests.members.iter().map(|m| m.key.as_str()).collect();
    assert_eq!(names, ["smoke", "load", "shop-pack-smoke"], "{config}");
    assert_eq!(imported.tests, ["load", "shop-pack-smoke"]);
    assert_eq!(imported.profiles, ["shop-pack-local", "acceptance"]);
    // The pack's `smoke` ran with its default profile, `local`: it keeps it, renamed.
    let smoke = tests.value("shop-pack-smoke").unwrap();
    assert!(smoke.contains("profile: \"shop-pack-local\""), "{smoke}");
    assert!(
        tests
            .value("load")
            .unwrap()
            .contains("profile: \"acceptance\"")
    );
    let profiles = read.profiles.unwrap().unwrap();
    let names: Vec<&str> = profiles.members.iter().map(|m| m.key.as_str()).collect();
    assert_eq!(names, ["local", "shop-pack-local", "acceptance"]);
    // The project's default stays the only default.
    assert!(
        !profiles
            .value("shop-pack-local")
            .unwrap()
            .contains("default")
    );
    assert_eq!(read.profile.unwrap().name, "local");
    assert!(config.contains("secrets: [\"shopToken\"]"), "{config}");
    assert!(
        imported.notes.iter().any(|n| n.contains("profile `local`"))
            && imported.notes.iter().any(|n| n.contains("test `smoke`")),
        "{:?}",
        imported.notes
    );
    // The project still loads.
    bt_plan::typescript::prepare(&manifest).unwrap();

    // Again: a folder of its own, other names, and the data file that is there already used.
    let again = bt_import::btz::import_into(&source, &manifest).unwrap();
    assert_eq!(again.folder, "flows/shop-pack-2");
    assert!(!again.files.contains(&"data/customers.csv".to_owned()));
    assert!(
        again.notes.iter().any(|n| n.contains("data/customers.csv")),
        "{:?}",
        again.notes
    );
    let config = fs::read_to_string(&manifest).unwrap();
    let read = Config::read(&config).unwrap();
    let tests = read.tests.unwrap();
    // `browse` is taken now: the second import binds the flow under another name and its
    // tests use that name.
    let renamed = config
        .lines()
        .find(|l| l.contains("./flows/shop-pack-2/browse"))
        .unwrap();
    let local = renamed
        .trim_start_matches("import ")
        .split(' ')
        .next()
        .unwrap();
    assert_ne!(local, "browse");
    assert!(
        tests
            .value("shop-pack-2-load")
            .unwrap()
            .contains(&format!("flow: {local}")),
        "{config}"
    );
    bt_plan::typescript::prepare(&manifest).unwrap();
}

#[test]
fn a_data_file_with_other_contents_stops_the_import_and_nothing_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = starter(dir.path());
    let root = manifest.parent().unwrap();
    fs::create_dir_all(root.join("data")).unwrap();
    fs::write(root.join("data/customers.csv"), "email\nbob@example.test\n").unwrap();
    let before = fs::read_to_string(&manifest).unwrap();
    let source = pack(dir.path(), "shop.btz", &shop_files(), &[]);
    let error = bt_import::btz::import_into(&source, &manifest)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("data/customers.csv") && error.contains("nothing was added"),
        "{error}"
    );
    assert_eq!(fs::read_to_string(&manifest).unwrap(), before);
    assert!(!root.join("flows/shop").exists());
    assert_eq!(
        fs::read_to_string(root.join("data/customers.csv")).unwrap(),
        "email\nbob@example.test\n"
    );
}

#[test]
fn data_left_out_of_the_pack_is_copied_from_beside_it_or_reported() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = starter(dir.path());
    let root = manifest.parent().unwrap();
    let files: Vec<_> = shop_files()
        .into_iter()
        .filter(|(p, _)| !p.ends_with(".csv"))
        .collect();
    let source = pack(dir.path(), "shop.btz", &files, &["data/customers.csv"]);
    let imported = bt_import::btz::import_into(&source, &manifest).unwrap();
    assert!(!root.join("data/customers.csv").exists());
    assert!(
        imported
            .notes
            .iter()
            .any(|n| n.contains("without its data files") && n.contains("data/customers.csv")),
        "{:?}",
        imported.notes
    );
    // Beside the pack, where a run of it reads the file: copied in.
    fs::create_dir_all(dir.path().join("data")).unwrap();
    fs::write(dir.path().join("data/customers.csv"), "email\n").unwrap();
    let again = bt_import::btz::import_into(&source, &manifest).unwrap();
    assert!(again.files.contains(&"data/customers.csv".to_owned()));
    assert_eq!(
        fs::read_to_string(root.join("data/customers.csv")).unwrap(),
        "email\n"
    );
}

#[test]
fn a_pack_of_the_starter_goes_into_a_starter_project_beside_its_own_flow() {
    // Both have `flows/main.ts`, the binding `main`, the profile `local` and the test `smoke`.
    let dir = tempfile::tempdir().unwrap();
    let manifest = starter(dir.path());
    let config = bt_codegen::starter::config("Other").unwrap();
    let flow = bt_codegen::starter::flow().unwrap();
    let source = pack(
        dir.path(),
        "other.btz",
        &[("breaktest.config.ts", &config), ("flows/main.ts", flow)],
        &[],
    );
    let imported = bt_import::btz::import_into(&source, &manifest).unwrap();
    assert_eq!(imported.files, ["flows/other/main.ts"]);
    let text = fs::read_to_string(&manifest).unwrap();
    let read = Config::read(&text).unwrap();
    let tests = read.tests.unwrap();
    let smoke = tests.value("other-smoke").unwrap();
    assert!(
        smoke.contains("profile: \"other-local\"") && !smoke.contains("flow: main,"),
        "{text}"
    );
    assert!(tests.value("smoke").unwrap().contains("flow: main,"));
    bt_plan::typescript::prepare(&manifest).unwrap();
}

#[test]
fn a_pack_whose_tests_use_its_own_declarations_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = starter(dir.path());
    let before = fs::read_to_string(&manifest).unwrap();
    let config = "import { defineProject } from \"breaktest\";\nimport main from \"./flows/main\";\nconst users = 5;\nexport default defineProject({ tests: { load: { duration: \"1m\", flows: [{ flow: main, users }] } } });\n";
    let source = pack(
        dir.path(),
        "own.btz",
        &[
            ("breaktest.config.ts", config),
            ("flows/main.ts", bt_codegen::starter::flow().unwrap()),
        ],
        &[],
    );
    let error = bt_import::btz::import_into(&source, &manifest)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("`users`") && error.contains("Open the pack as a project"),
        "{error}"
    );
    assert_eq!(fs::read_to_string(&manifest).unwrap(), before);
    assert!(!manifest.parent().unwrap().join("flows/own").exists());
}

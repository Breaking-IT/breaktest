//! Profiles with files: value files (JSON, XML) set variables when a user starts, CSV
//! files give every iteration its next row. The plans are TypeScript projects.
use bt_engine::Options;
use bt_test_support::{HttpServer, TestDir};
use std::path::Path;
use std::sync::Arc;

/// An HTTP/1.1 server that answers `ok`. [`seen`] lists what it saw.
fn server() -> (String, HttpServer) {
    let server = HttpServer::ok();
    (server.base_url(), server)
}

/// The target and the `X-Key` header of every request the server received.
fn seen(server: &HttpServer) -> Vec<String> {
    server
        .requests()
        .iter()
        .map(|r| format!("{} {}", r.target, r.header("x-key").unwrap_or("")))
        .collect()
}

fn folder(name: &str) -> TestDir {
    TestDir::new(&format!("profile-files-{name}"))
}

fn write(dir: &Path, name: &str, contents: impl AsRef<[u8]>) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

// The profile's `baseUrl` is literal: a `${baseUrl}` template there is no longer filled from the
// profile's files.
const MANIFEST: &str = r#"
import {defineProject, flow} from 'breaktest';

export const prepare = flow({name: 'prepare'}, async vu => {
    await vu.get(`/prepare/${vu.vars.name}/${vu.vars.order}`, {name: 'Prepare'});
});

export const main = flow({
    name: 'main',
    setup: async vu => {
        await vu.get(`/login/${vu.vars.name}/${vu.vars.order}`, {name: 'Login'});
    },
}, async vu => {
    await vu.get(`/${vu.vars.env}/${vu.vars['db.host']}/${vu.vars.name}/${vu.vars.order}/${vu.vars.raw}`, {name: 'Order', headers: {'X-Key': vu.vars.key}});
});

export default defineProject({
    name: 'Profile files',
    profiles: {
        acceptance: {
            default: true,
            http: {baseUrl: 'BASE'},
            variables: {env: 'acc', key: '${region}-${db.port}-${limits.orders}-${cdn.host}'},
            files: [
                'env/acceptance.json',
                'env/more.json',
                'env/region.xml',
                'data/users.csv',
                {file: 'data/orders.csv', sharing: 'user', onEnd: 'stopUser'},
            ],
        },
        plain: {
            http: {baseUrl: 'BASE'},
            variables: {baseUrl: 'BASE', env: 'plain', 'db.host': 'none', name: 'nobody', order: 'none', key: 'none', raw: 'none'},
        },
    },
    tests: {
        run: {setup: [prepare], duration: '30s', flows: [{flow: main, loops: 5, newUserEachIteration: false}]},
    },
});
"#;

/// A TypeScript project whose default profile takes its names from value files and
/// its users and orders from CSV files; the profile `plain` has no files. Returns its folder.
fn plan(base: &str) -> TestDir {
    let dir = folder("plan");
    write(&dir, "env/acceptance.json", serde_json::json!({"baseUrl": base, "env": "from-file", "db": {"host": "db1", "port": 5432}, "raw": "${env}"}).to_string());
    write(&dir, "env/more.json", r#"{"limits": {"orders": 3}}"#);
    write(
        &dir,
        "env/region.xml",
        "<settings>\n  <region>eu</region>\n  <cdn><host>cdn1</host></cdn>\n</settings>\n",
    );
    write(&dir, "data/users.csv", "name,password\nann,a1\nbob,b1\n");
    write(&dir, "data/orders.csv", "order\no1\no2\no3\n");
    write(&dir, "breaktest.config.ts", MANIFEST.replace("BASE", base));
    dir
}

/// The project as a loaded plan: TypeScript evaluated as `bt` does.
fn resolve(dir: &Path) -> bt_plan::Loaded {
    let project = bt_plan::typescript::prepare(dir).unwrap_or_else(|e| panic!("{e:?}"));
    let json = bt_engine::evaluate_project(&project.evaluation_script()).unwrap();
    let loaded = project.resolve(&json).unwrap_or_else(|e| panic!("{e:?}"));
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    loaded
}

fn run_loaded(loaded: &bt_plan::Loaded, profile: Option<&str>) -> bt_engine::Summary {
    let program = bt_engine::compile_for(
        loaded,
        &bt_engine::Target {
            proxy: None,
            test: Some("run"),
            profile,
            validate: false,
        },
    )
    .unwrap_or_else(|e| panic!("{e:?}"));
    let options = Options::new().test("run").workers(1).quiet(true);
    let summary = bt_engine::run(Arc::new(program), &options).unwrap();
    assert_eq!(summary.errors(), 0, "{summary}");
    summary
}

fn run(dir: &Path, profile: Option<&str>) -> bt_engine::Summary {
    run_loaded(&resolve(dir), profile)
}

const WITH_FILES: [&str; 5] = [
    // The test's setup flow runs under the default profile: its user reads a row of each file.
    "/prepare/ann/o1 ",
    // The workload's user: the shared users file goes on, its own orders file starts.
    "/login/bob/o1 ",
    // The first iteration keeps the row the user started with; file values are plain text,
    // the profile's own variables win and may use them.
    "/acc/db1/bob/o1/$%7Benv%7D eu-5432-3-cdn1",
    "/acc/db1/ann/o2/$%7Benv%7D eu-5432-3-cdn1",
    "/acc/db1/bob/o3/$%7Benv%7D eu-5432-3-cdn1",
    // The orders file has ended: `onEnd: stopUser` ends the user before a fourth iteration.
];

#[test]
fn value_files_set_variables_and_csv_files_give_rows() {
    let (base, srv) = server();
    run(&plan(&base), None);
    let seen = seen(&srv);
    let expected: Vec<String> = WITH_FILES
        .iter()
        .map(|line| line.replace("$%7Benv%7D", "${env}"))
        .collect();
    // The engine may or may not escape the braces of the unfilled text; compare unescaped.
    let seen: Vec<String> = seen
        .iter()
        .map(|line| line.replace("%7B", "{").replace("%7D", "}"))
        .collect();
    assert_eq!(seen, expected);
}

#[test]
fn a_profile_without_files_reads_none() {
    let (base, srv) = server();
    run(&plan(&base), Some("plain"));
    let seen = seen(&srv);
    let mut expected = vec![
        "/prepare/nobody/none ".to_owned(),
        "/login/nobody/none ".to_owned(),
    ];
    expected.extend(std::iter::repeat_n(
        "/plain/none/nobody/none/none none".to_owned(),
        5,
    ));
    assert_eq!(seen, expected);
}

#[test]
fn profile_files_are_packed_and_run_from_the_archive() {
    let (base, srv) = server();
    let plan = plan(&base);
    let out = folder("out");
    let archive = out.join("plan.btz");
    let project = bt_plan::typescript::prepare(&plan).unwrap_or_else(|e| panic!("{e:?}"));
    let json = bt_engine::evaluate_project(&project.evaluation_script()).unwrap();
    let packed = project
        .pack(&json, &archive)
        .unwrap_or_else(|r| panic!("{r:?}"));
    for file in [
        "data/orders.csv",
        "data/users.csv",
        "env/acceptance.json",
        "env/more.json",
        "env/region.xml",
    ] {
        assert!(
            packed.files.iter().any(|f| f == file),
            "{file} not packed: {:?}",
            packed.files
        );
    }
    // Nothing of the project folder is left: everything must come from the archive.
    std::fs::remove_dir_all(&plan).unwrap();
    let loaded = bt_plan::check(&archive);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    run_loaded(&loaded, None);
    assert_eq!(seen(&srv).len(), WITH_FILES.len());
}

#[test]
fn structured_records_share_iteration_cursors_and_pack_custom_files() {
    for (ext, records) in [
        ("yaml", "name: ann\n---\n- name: bob\n"),
        ("json", r#"[{"name":"ann"},{"name":"bob"}]"#),
        (
            "xml",
            "<users><row><name>ann</name></row><row><name>bob</name></row></users>",
        ),
    ] {
        let (base, srv) = server();
        let dir = plan(&base);
        let path = format!("data/users.{ext}");
        write(&dir, &path, records);
        write(&dir, "payload.bin", [0xff, 0, 0x80]);
        let manifest = MANIFEST
            .replace("BASE", &base)
            .replace(
                "'data/users.csv'",
                &format!("{{ records: '{path}', sharing: 'all' }}"),
            )
            .replace("default: true,", "default: true, assets: ['payload.bin'],");
        write(&dir, "breaktest.config.ts", manifest);
        let project = bt_plan::typescript::prepare(&dir).unwrap();
        let json = bt_engine::evaluate_project(&project.evaluation_script()).unwrap();
        let out = folder("packed-rows");
        let archive = out.join("test.btz");
        let packed = project.pack(&json, &archive).unwrap();
        assert!(packed.files.contains(&path) && packed.files.iter().any(|p| p == "payload.bin"));
        std::fs::remove_dir_all(dir).unwrap();
        run_loaded(&bt_plan::check(&archive), None);
        let paths = seen(&srv);
        assert_eq!(paths[0], "/prepare/ann/o1 ");
        assert_eq!(paths[1], "/login/bob/o1 ");
        assert!(paths[3].contains("/ann/o2/"), "{paths:?}");
    }
}

/// Data that belongs to a user for its whole life (a SIP account, a login): the profile's
/// `advance: "user"` files and the flow's `csv(...).user(vu)` give a user one row and keep it,
/// while the other files go on each iteration.
const PER_USER: &str = r#"
import {defineProject, flow, csv} from 'breaktest';

const accounts = csv('data/accounts.csv');
const optioned = csv('data/accounts.csv', {advance: 'user'});
const numbers = csv('data/numbers.csv');

export const main = flow({name: 'main'}, async vu => {
    const held = accounts.user(vu);
    // A second call in the same iteration is the same row.
    if (accounts.user(vu).account !== held.account) throw new Error('row changed');
    await vu.get(`/${vu.vars.account}/${vu.vars.person}/${vu.vars.n}/${held.account}/${optioned.next(vu).account}/${numbers.next(vu).n}`, {name: 'Get'});
});

export default defineProject({
    name: 'Per-user rows',
    profiles: {
        local: {
            default: true,
            http: {baseUrl: 'BASE'},
            files: [
                {file: 'data/accounts.csv', advance: 'user'},
                {records: 'data/people.json', advance: 'user'},
                'data/numbers.csv',
            ],
        },
    },
    tests: {
        run: {duration: '30s', flows: [{flow: main, loops: 3, newUserEachIteration: NEW_USER}]},
    },
});
"#;

fn per_user_rows(new_user_each_iteration: bool) -> Vec<String> {
    let (base, srv) = server();
    let dir = folder(&format!("per-user-{new_user_each_iteration}"));
    write(&dir, "data/accounts.csv", "account\na1\na2\na3\n");
    write(&dir, "data/numbers.csv", "n\n1\n2\n3\n");
    write(
        &dir,
        "data/people.json",
        r#"[{"person":"ann"},{"person":"bob"},{"person":"cy"}]"#,
    );
    write(
        &dir,
        "breaktest.config.ts",
        PER_USER
            .replace("BASE", &base)
            .replace("NEW_USER", &new_user_each_iteration.to_string()),
    );
    run(&dir, None);
    seen(&srv)
}

#[test]
fn a_returning_user_keeps_its_per_user_rows() {
    assert_eq!(
        per_user_rows(false),
        [
            "/a1/ann/1/a1/a1/1 ",
            "/a1/ann/2/a1/a1/2 ",
            "/a1/ann/3/a1/a1/3 ",
        ]
    );
}

#[test]
fn a_new_user_each_iteration_takes_the_next_per_user_row() {
    assert_eq!(
        per_user_rows(true),
        [
            "/a1/ann/1/a1/a1/1 ",
            "/a2/bob/2/a2/a2/2 ",
            "/a3/cy/3/a3/a3/3 ",
        ]
    );
}

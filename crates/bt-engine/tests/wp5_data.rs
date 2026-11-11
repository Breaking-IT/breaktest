//! WP5 acceptance: real HTTP, native compilation, data scopes and deterministic streams.
#[path = "../examples/shop_server.rs"]
mod shop_server;
use bt_engine::metrics::Kind;
use bt_engine::{Options, Summary};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
static NEXT: AtomicUsize = AtomicUsize::new(0);
fn server() -> String {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                tx.send(l.local_addr().unwrap()).unwrap();
                shop_server::serve(l).await;
            })
    });
    format!("http://{}", rx.recv().unwrap())
}
fn fixture(steps: &str, workloads: &str, csv: &str) -> (PathBuf, bt_plan::load::Loaded) {
    let dir = std::env::temp_dir().join(format!(
        "bt-wp5-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("data.csv"), csv).unwrap();
    let yaml = format!(
        "version: 2\nname: Native data\ndefaults: {{http: {{baseUrl: '{}'}}}}\nprofiles:\n  local:\n    variables: {{greeting: '${{upper(hello)}}'}}\nflows:\n  main:\n    steps:\n{steps}\nscenarios:\n  run:\n    workloads:\n{workloads}\n",
        server()
    );
    let path = dir.join("plan.yaml");
    std::fs::write(&path, yaml).unwrap();
    let loaded = bt_plan::check(&path);
    assert!(!loaded.has_errors(), "{:?}", loaded.diagnostics);
    (dir, loaded)
}
fn options() -> Options {
    Options {
        scenario: None,
        profile: None,
        workers: Some(2),
        insecure: false,
        validate: false,
        quiet: true,
        writer: None,
        events: false,
        csv: None,
        stop: None,
    }
}
fn run(loaded: &bt_plan::load::Loaded) -> Summary {
    let p = bt_engine::compile(loaded).unwrap_or_else(|e| panic!("{e:?}"));
    assert!(p.scripts.is_empty(), "native data must not load V8");
    let s = bt_engine::run(Arc::new(p), &options()).unwrap();
    assert_eq!(s.errors(), 0, "{s}");
    s
}
fn names(s: &Summary) -> std::collections::BTreeMap<String, u64> {
    s.entries
        .iter()
        .filter(|((k, _), _)| *k == Kind::Request)
        .map(|((_, n), v)| (n.clone(), v.count))
        .collect()
}
#[test]
fn functions_profiles_parameters_conditions_and_store_execute_without_v8() {
    let (dir, loaded) = fixture(
        r#"      - set:
          token: '${store(saved, ${base64(hello)})}'
          column: saved
          number: '0'
      - if:
          condition: '${greeting} == "HELLO" && defined(saved) && ${var(${column})} == "aGVsbG8="'
          then:
            - request:
                name: '${param(label,missing)}-${user()}-${iteration()}'
                path: /headers
                headers: {X-Encoded: '${urlEncode(a b+é)}', X-Decoded: '${base64Decode(${saved})}'}
                assert:
                  - jsonpath: "$['x-encoded']"
                    equals: a+b%2B%C3%A9
                  - jsonpath: "$['x-decoded']"
                    equals: hello
      - while:
          condition: '${number} < 3 && ${greeting} matches "^HEL+O$"'
          steps:
            - set: {number: '${sum(${number},1)}'}
            - request: {name: 'loop-${number}', path: /headers}
"#,
        "      - {flow: main, users: 1, iterations: 1}",
        "",
    );
    let mut p = bt_engine::compile(&loaded).unwrap();
    assert!(p.scripts.is_empty());
    assert_eq!(p.csv_sources, 0, "unused data features allocate no user cursor");
    p.params.insert("label".into(), "configured".into());
    let s = bt_engine::run(Arc::new(p), &options()).unwrap();
    assert_eq!(s.errors(), 0, "{s}");
    assert_eq!(s.requests(), 4);
    assert!(names(&s).keys().any(|n| n.starts_with("configured-")));
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn counters_have_user_and_global_scope_and_wrap() {
    let (dir, loaded) = fixture(
        "      - counter: {variable: local, start: 1, step: 1, max: 2, format: '000'}\n      - counter: {variable: shared, perUser: false, start: 10, step: 2}\n      - request: {name: '${local}/${shared}', path: /headers}",
        "      - {flow: main, users: 2, iterations: 3}",
        "",
    );
    let s = run(&loaded);
    assert_eq!(s.requests(), 6);
    let mut shared = names(&s)
        .keys()
        .map(|s| s.split('/').nth(1).unwrap().parse::<u32>().unwrap())
        .collect::<Vec<_>>();
    shared.sort();
    assert_eq!(shared, vec![10, 12, 14, 16, 18, 20]);
    assert_eq!(
        names(&s)
            .iter()
            .filter(|(n, _)| n.starts_with("001/"))
            .map(|(_, n)| n)
            .sum::<u64>(),
        4
    );
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn seeded_random_variables_repeat_and_stay_in_range() {
    let (dir, loaded) = fixture(
        "      - random: {variable: n, min: 1, max: 10, perUser: true, seed: 42, format: '00'}\n      - request: {name: '${iteration()}/${n}', path: /headers}",
        "      - {flow: main, users: 1, iterations: 10}",
        "",
    );
    let a = run(&loaded);
    let b = run(&loaded);
    assert_eq!(names(&a), names(&b));
    for name in names(&a).keys() {
        let n = name.split('/').nth(1).unwrap();
        assert_eq!(n.len(), 2);
        assert!((1..=10).contains(&n.parse::<u8>().unwrap()));
    }
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn csv_header_quoting_multiline_and_eof_are_native() {
    let (dir, loaded) = fixture(
        "      - csv: {file: data.csv, header: true, quoted: true, sharing: user, onEnd: stopUser}\n      - request: {name: '${name}/${length(${value})}', path: /headers}",
        "      - {flow: main, users: 2, iterations: 4}",
        "name,value\nfirst,\"a\nb\"\nsecond,\"x, y\"\n",
    );
    assert_eq!(
        names(&run(&loaded)),
        [("first/3".into(), 2), ("second/4".into(), 2)].into()
    );
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn csv_cursor_scopes_and_random_permutation() {
    for (sharing, workloads, expected) in [
        ("all", "      - {flow: main, users: 2, iterations: 4}", 3),
        ("user", "      - {flow: main, users: 2, iterations: 4}", 6),
        (
            "workload",
            "      - {flow: main, name: a, users: 2, iterations: 4}\n      - {flow: main, name: b, users: 2, iterations: 4}",
            6,
        ),
    ] {
        let (dir, loaded) = fixture(
            &format!(
                "      - csv: {{file: data.csv, header: true, sharing: {sharing}, order: random, seed: 3, onEnd: stopUser}}\n      - request: {{name: '${{name}}', path: /headers}}"
            ),
            workloads,
            "name\na\nb\nc\n",
        );
        let s = run(&loaded);
        assert_eq!(s.requests(), expected);
        for count in names(&s).values() {
            assert_eq!(*count, expected / 3);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
#[test]
fn csv_explicit_names_header_skip_unquoted_and_stop_test() {
    let (dir, loaded) = fixture(
        "      - csv: {file: data.csv, variables: [value], header: true, quoted: false, onEnd: stopTest}\n      - request: {name: '${value}', path: /headers}",
        "      - {flow: main, users: 1, iterations: 9}",
        "skip\n\"literal\"\n",
    );
    assert_eq!(names(&run(&loaded)), [("\"literal\"".into(), 1)].into());
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn invalid_native_configuration_has_clear_checks() {
    let yaml = "version: 2\nname: invalid\nflows:\n  main:\n    steps:\n      - counter: {variable: n, step: 0, start: 10, max: 1, format: abc}\n      - random: {variable: r, min: 10, max: 1}\n      - if: {condition: '${n} matches \"[\"', then: []}\nscenarios: {}\n";
    let loaded = bt_plan::check_text(std::path::Path::new("/tmp/wp5-invalid.yaml"), yaml);
    for code in [
        "counter-step",
        "counter-range",
        "data-format",
        "random-range",
        "condition-regex",
    ] {
        assert!(
            loaded.diagnostics.iter().any(|d| d.code == code),
            "missing {code}: {:?}",
            loaded.diagnostics
        );
    }
}
#[test]
fn counters_reset_each_iteration_per_user() {
    // JMeter: a per-user counter in a loop with "Reset counter on each Thread Group Iteration".
    let (dir, loaded) = fixture(
        "      - repeat:\n          count: 2\n          steps:\n            - counter: {variable: n, start: 5, resetEachIteration: true}\n            - request: {name: 'n${n}', path: /headers}",
        "      - {flow: main, users: 1, iterations: 3}",
        "",
    );
    assert_eq!(names(&run(&loaded)), [("n5".into(), 3), ("n6".into(), 3)].into());
    std::fs::remove_dir_all(dir).unwrap();
    let yaml = "version: 2\nname: invalid\nflows:\n  main:\n    steps:\n      - counter: {variable: n, perUser: false, resetEachIteration: true}\nscenarios: {}\n";
    let loaded = bt_plan::check_text(std::path::Path::new("/tmp/wp7-counter.yaml"), yaml);
    assert!(loaded.diagnostics.iter().any(|d| d.code == "counter-reset"), "{:?}", loaded.diagnostics);
}

#[test]
fn csv_explicit_names_ignore_surplus_columns_but_reject_missing_fields() {
    for (header,csv) in [(false,"alice,one,ignored\nbob,two,extra,ignored\n"),(true,"a,b,c\nalice,one,ignored\nbob,two,extra,ignored\n")] {
        let (dir,loaded)=fixture(
            &format!("      - csv: {{file: data.csv, variables: [name, value], header: {header}, onEnd: stopUser}}\n      - request: {{name: '${{name}}/${{value}}', path: /headers}}"),
            "      - {flow: main, users: 1, iterations: 3}",csv);
        assert_eq!(names(&run(&loaded)),[("alice/one".into(),1),("bob/two".into(),1)].into());
        std::fs::remove_dir_all(dir).unwrap();
    }
    let (dir,loaded)=fixture("      - csv: {file: data.csv, variables: [a,b], header: false}","      - {flow: main, users: 1, iterations: 1}","only-one\n");
    let error=bt_engine::compile(&loaded).err().expect("missing selected field must fail");
    assert!(error.iter().any(|e|e.contains("at least 2 fields")),"{error:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn imported_str_replace_evaluates_nested_uuid_and_optional_store() {
    let (dir,loaded)=fixture(
        r#"      - set:
          trace: "${__strReplace('${uuid()}', '-', '', '')}"
          replaced: "${__strReplace('a.b.a', '.', '-', 'stored')}"
      - request: {name: '${length(${trace})}/${replaced}/${stored}', path: /headers}"#,
        "      - {flow: main, users: 1, iterations: 1}","");
    assert_eq!(names(&run(&loaded)),[("32/a-b-a/a-b-a".into(),1)].into());
    std::fs::remove_dir_all(dir).unwrap();
}

//! WP5 acceptance: real HTTP, data scopes and deterministic streams, as TypeScript flows see them.
#[path = "../examples/shop_server.rs"]
mod shop_server;
use bt_engine::Summary;
use bt_engine::metrics::Kind;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};

mod common;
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
/// A plan whose flow `main` runs `body`; `data.csv` holds `csv`; the profile has one variable
/// that uses a template function. `workloads` are the test's flows.
fn fixture(body: &str, workloads: Value, csv: &str) -> (PathBuf, bt_plan::load::Loaded) {
    let dir = common::temp_dir("wp5");
    std::fs::write(dir.join("data.csv"), csv).unwrap();
    let mut plan = common::plan(
        &server(),
        &[("main", common::flow(body))],
        json!({"duration": "30s", "flows": workloads}),
    );
    plan["profiles"]["local"]["variables"] = json!({"greeting": "${upper(hello)}"});
    let loaded = common::load(&dir, &plan);
    (dir, loaded)
}
fn options() -> bt_engine::Options {
    bt_engine::Options {
        workers: Some(2),
        ..common::options("test")
    }
}
fn run_unchecked(loaded: &bt_plan::load::Loaded) -> Summary {
    let p = bt_engine::compile(loaded).unwrap_or_else(|e| panic!("{e:?}"));
    bt_engine::run(Arc::new(p), &options()).unwrap()
}
fn run(loaded: &bt_plan::load::Loaded) -> Summary {
    let s = run_unchecked(loaded);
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
fn profile_template_functions_and_loops_reach_the_flow() {
    let (dir, loaded) = fixture(
        r#"
        vu.vars.token = 'aGVsbG8=';
        if (vu.vars.greeting === 'HELLO') {
            await vu.get('/headers', {
                name: `configured-${vu.id > 0}-${vu.iteration}`,
                headers: {'X-Encoded': encodeURIComponent('a b+é').replace(/%20/g, '+'), 'X-Decoded': atob(vu.vars.token)},
                check: [
                    {jsonpath: "$['x-encoded']", equals: 'a+b%2B%C3%A9'},
                    {jsonpath: "$['x-decoded']", equals: 'hello'},
                ],
            });
        }
        let number = 0;
        while (number < 3 && /^HEL+O$/.test(vu.vars.greeting)) {
            number += 1;
            await vu.get('/headers', {name: `loop-${number}`});
        }
        "#,
        json!([{"flow": "main", "loops": 1}]),
        "",
    );
    let s = run(&loaded);
    assert_eq!(s.requests(), 4);
    assert!(names(&s).keys().any(|n| n.starts_with("configured-")));
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn csv_header_quoting_multiline_and_eof_are_native() {
    let (dir, loaded) = fixture(
        "const row = vu.csv('data.csv', {header: true, quoted: true, sharing: 'user', onEnd: 'stopUser'});\nawait vu.get('/headers', {name: `${row.name}/${row.value.length}`});",
        json!([{"flow": "main", "loops": 4, "stages": [{"users": 2}]}]),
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
    let two_users = json!({"flow": "main", "loops": 4, "stages": [{"users": 2}]});
    for (sharing, workloads, expected) in [
        ("all", json!([two_users]), 3),
        ("user", json!([two_users]), 6),
        (
            "workload",
            json!([{"flow": "main", "name": "a", "loops": 4, "stages": [{"users": 2}]}, {"flow": "main", "name": "b", "loops": 4, "stages": [{"users": 2}]}]),
            6,
        ),
    ] {
        let (dir, loaded) = fixture(
            &format!(
                "const row = vu.csv('data.csv', {{header: true, sharing: '{sharing}', order: 'random', seed: 3, onEnd: 'stopUser'}});\nawait vu.get('/headers', {{name: row.name}});"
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
        "const row = vu.csv('data.csv', {variables: ['value'], header: true, quoted: false, onEnd: 'stopTest'});\nawait vu.get('/headers', {name: row.value});",
        json!([{"flow": "main", "loops": 9}]),
        "skip\n\"literal\"\n",
    );
    assert_eq!(names(&run(&loaded)), [("\"literal\"".into(), 1)].into());
    std::fs::remove_dir_all(dir).unwrap();
}
/// A ragged file loads: surplus fields are ignored and a missing field is the empty text.
#[test]
fn csv_explicit_names_ignore_surplus_columns_and_pad_missing_fields() {
    for (header, csv) in [
        (false, "alice,one,ignored\nbob,two,ignored\n"),
        (true, "a,b,c\nalice,one,ignored\nbob,two,ignored\n"),
    ] {
        let (dir, loaded) = fixture(
            &format!(
                "const row = vu.csv('data.csv', {{variables: ['name', 'value'], header: {header}, onEnd: 'stopUser'}});\nawait vu.get('/headers', {{name: `${{row.name}}/${{row.value}}`}});"
            ),
            json!([{"flow": "main", "loops": 3}]),
            csv,
        );
        assert_eq!(
            names(&run(&loaded)),
            [("alice/one".into(), 1), ("bob/two".into(), 1)].into()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
    let (dir, loaded) = fixture(
        "const row = vu.csv('data.csv', {variables: ['a', 'b'], header: false});\nawait vu.get('/headers', {name: `${row.a}/${typeof row.b}`});",
        json!([{"flow": "main", "loops": 1}]),
        "only-one\n",
    );
    assert_eq!(names(&run(&loaded)), [("only-one/string".into(), 1)].into());
    std::fs::remove_dir_all(dir).unwrap();
}

/// Short rows of a file with a header are padded with empty text, blank lines are skipped.
#[test]
fn csv_header_short_rows_are_empty_text_and_blank_lines_are_skipped() {
    let (dir, loaded) = fixture(
        "const row = vu.csv('data.csv', {onEnd: 'stopUser'});\nawait vu.get('/headers', {name: `${row.id}/${row.name}/${row.note.length}`});",
        json!([{"flow": "main", "loops": 5}]),
        "id,name,note\n1,a,x\n\n2,b\n3\n4,d,e,f\n",
    );
    assert_eq!(
        names(&run(&loaded)),
        [
            ("1/a/1".into(), 1),
            ("2/b/0".into(), 1),
            ("3//0".into(), 1),
            ("4/d/1".into(), 1)
        ]
        .into()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn imported_str_replace_evaluates_nested_uuid() {
    // Profile variables are templates: functions nest and run once when the user starts.
    let dir = common::temp_dir("wp5-str-replace");
    let mut plan = common::plan(
        &server(),
        &[(
            "main",
            common::flow(
                "await vu.get('/headers', {name: `${vu.vars.trace.length}/${vu.vars.replaced}`});",
            ),
        )],
        json!({"duration": "30s", "flows": [{"flow": "main", "loops": 1}]}),
    );
    plan["profiles"]["local"]["variables"] = json!({"trace": "${__strReplace('${uuid()}', '-', '', '')}", "replaced": "${__strReplace('a.b.a', '.', '-', '')}"});
    let loaded = common::load(&dir, &plan);
    assert_eq!(names(&run(&loaded)), [("32/a-b-a".into(), 1)].into());
    std::fs::remove_dir_all(dir).unwrap();
}

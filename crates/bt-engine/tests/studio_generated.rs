//! Expressions BreakTest Studio writes from a selected piece of a response
//! (`apps/studio/src/lib/response-actions.ts`), read the way the engine reads them: the
//! JSONPaths `formatJsonPath` makes, the header regexes `regexExtractor` makes, and `contains`
//! text escaped by `templateLiteral`. The strings below are what Studio produces for these keys
//! and selections (its tests check the same strings).

use bt_plan::pattern::Pattern;
use bt_plan::template::{self, Segment};
use serde_json::{Value, json};
use serde_json_path::JsonPath;

fn query(path: &str, value: &Value) -> Vec<Value> {
    let parsed = JsonPath::parse(path).unwrap_or_else(|e| panic!("`{path}` does not parse: {e}"));
    parsed.query(value).all().into_iter().cloned().collect()
}

#[test]
fn jsonpaths_for_keys_that_are_not_plain_names() {
    let body = json!({
        "$ref": "#/x", "a$b": 1, "it's": 2, "back\\slash": 3, "a\"b": 4,
        "line\nbreak\t": 5, "\u{1}": 6, "café": {"2": {"a-b": {"": 7}}},
        "user": {"id_2": [8]}, "10": {"id": "7"}, "2": {"id": "9"}
    });
    let cases: &[(&str, Value)] = &[
        ("$['$ref']", json!("#/x")),
        ("$['a$b']", json!(1)),
        ("$['it\\'s']", json!(2)),
        ("$['back\\\\slash']", json!(3)),
        ("$['a\"b']", json!(4)),
        ("$['line\\nbreak\\t']", json!(5)),
        ("$['\\u0001']", json!(6)),
        ("$['café']['2']['a-b']['']", json!(7)),
        ("$.user.id_2[0]", json!(8)),
        ("$['2'].id", json!("9")),
    ];
    for (path, want) in cases {
        assert_eq!(query(path, &body), vec![want.clone()], "{path}");
    }
    // What Studio wrote before: dot shorthand with `$` in the name.
    assert!(JsonPath::parse("$.$ref").is_err());
    assert!(JsonPath::parse("$.a$b").is_err());
}

#[test]
fn header_regexes_start_at_a_line() {
    // The engine's `from: headers` text: `name: value\r\n` lines, names in lower case.
    let headers = "x-location: /a/41\r\nlocation: /a/42\r\n";
    let pattern = Pattern::new("(?m)^location: /a/([^\\r\\n]+)").unwrap();
    let mut found = Vec::new();
    pattern.group_of_up_to(headers, 1, 1, &mut found);
    assert_eq!(found, ["42"]);
    // Without the anchor the first match is inside `x-location`.
    let mut loose = Vec::new();
    Pattern::new("location: /a/([^\\r\\n]+)")
        .unwrap()
        .group_of_up_to(headers, 1, 1, &mut loose);
    assert_eq!(loose, ["41"]);
}

#[test]
fn a_class_of_a_whole_character_compiles() {
    let pattern = Pattern::new("\"t\":\"([^😀\\r\\n]+)😀").unwrap();
    let mut found = Vec::new();
    pattern.group_of_up_to("{\"t\":\"abc😀def\"}", 1, 1, &mut found);
    assert_eq!(found, ["abc"]);
}

#[test]
fn contains_text_escaped_for_templates_is_literal() {
    for (written, meant) in [
        ("price $${amount}", "price ${amount}"),
        ("$$$$5", "$$5"),
        ("or $$", "or $"),
        ("$${", "${"),
    ] {
        assert_eq!(
            template::parse(written).unwrap(),
            vec![Segment::Text(meant.into())],
            "{written}"
        );
    }
    // Unescaped, the same text is a reference or an error.
    assert!(matches!(
        template::parse("price ${amount}").unwrap()[1],
        Segment::Variable(_)
    ));
    assert!(template::parse("${").is_err());
}

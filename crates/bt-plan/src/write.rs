//! Writes a plan as YAML, for importers and other tools that build a plan as data.
//!
//! The style matches hand-written plans: block mappings and lists, plain scalars where YAML
//! reads them back as the same text, `|` blocks for multi-line text such as scripts and
//! request bodies, double quotes otherwise.

use serde_json::Value;
use std::fmt::Write as _;

/// The YAML text of a value. Mappings keep their key order.
pub fn yaml(value: &Value) -> String {
    let mut out = String::new();
    match value {
        Value::Object(map) if !map.is_empty() => mapping(&mut out, map, 0, false),
        Value::Array(items) if !items.is_empty() => sequence(&mut out, items, 0),
        other => {
            scalar(&mut out, other, 0);
            out.push('\n');
        }
    }
    out
}

fn pad(out: &mut String, indent: usize) {
    for _ in 0..indent {
        out.push(' ');
    }
}

/// Writes `key: value` lines. `first_inline` is set when the first key continues a `- `.
fn mapping(out: &mut String, map: &serde_json::Map<String, Value>, indent: usize, first_inline: bool) {
    for (index, (key, value)) in map.iter().enumerate() {
        if !(index == 0 && first_inline) {
            pad(out, indent);
        }
        out.push_str(&key_text(key));
        out.push(':');
        // Header set names and a project's includes stay on one line (includes when short):
        // `useHeaders: [api, json]`, `include: [flows/, shared/headers/]`.
        if (key == "useHeaders" || key == "include" && indent == 0 && flow(value).len() <= 100) && value.as_array().is_some_and(|items| !items.is_empty() && items.iter().all(Value::is_string)) {
            out.push(' ');
            out.push_str(&flow(value));
            out.push('\n');
            continue;
        }
        nested(out, value, indent + 2);
    }
}

fn sequence(out: &mut String, items: &[Value], indent: usize) {
    for item in items {
        pad(out, indent);
        out.push_str("- ");
        match item {
            Value::Object(map) if !map.is_empty() => mapping(out, map, indent + 2, true),
            Value::Array(inner) if !inner.is_empty() => {
                // A list in a list: rare in plans; written in flow style.
                out.push_str(&flow(item));
                out.push('\n');
                let _ = inner;
            }
            other => {
                scalar(out, other, indent + 2);
                out.push('\n');
            }
        }
    }
}

/// The part after `key:`.
fn nested(out: &mut String, value: &Value, indent: usize) {
    match value {
        Value::Object(map) if !map.is_empty() => {
            out.push('\n');
            mapping(out, map, indent, false);
        }
        Value::Array(items) if !items.is_empty() => {
            out.push('\n');
            sequence(out, items, indent);
        }
        other => {
            out.push(' ');
            scalar(out, other, indent);
            out.push('\n');
        }
    }
}

/// Text as one item of a flow list (`[a, "b,c"]`).
pub fn flow_scalar(text: &str) -> String {
    flow(&Value::String(text.to_owned()))
}

fn flow(value: &Value) -> String {
    match value {
        Value::Array(items) => format!("[{}]", items.iter().map(flow).collect::<Vec<_>>().join(", ")),
        Value::Object(map) => format!("{{{}}}", map.iter().map(|(k, v)| format!("{}: {}", key_text(k), flow(v))).collect::<Vec<_>>().join(", ")),
        Value::String(text) if is_plain(text) && !text.contains([',', '[', ']', '{', '}']) => text.clone(),
        Value::String(text) => quoted(text),
        other => other.to_string(),
    }
}

/// The top-level keys of a plan in the order they are written: a project's includes, then
/// tests and profiles, flows last. Keys not listed come after `flows`.
pub const PLAN_KEY_ORDER: [&str; 9] = ["version", "name", "description", "include", "seed", "tests", "profiles", "shared", "flows"];

/// A plan value with its top-level keys in the written order.
pub fn ordered(plan: Value) -> Value {
    let Value::Object(mut map) = plan else { return plan };
    let mut out = serde_json::Map::new();
    for key in PLAN_KEY_ORDER {
        if let Some(value) = map.shift_remove(key) {
            out.insert(key.to_owned(), value);
        }
    }
    out.extend(map);
    Value::Object(out)
}

fn scalar(out: &mut String, value: &Value, indent: usize) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(text) => string(out, text, indent),
        Value::Array(_) => out.push_str("[]"),
        Value::Object(_) => out.push_str("{}"),
    }
}

fn key_text(key: &str) -> String {
    if is_plain(key) { key.to_owned() } else { quoted(key) }
}

/// Whether YAML reads this text back as the same string when written without quotes.
fn is_plain(text: &str) -> bool {
    let Some(first) = text.chars().next() else { return false };
    if text != text.trim() || text.contains(['\n', '\r', '\t']) {
        return false;
    }
    if "-?:,[]{}#&*!|>'\"%@`".contains(first) {
        return false;
    }
    if text.contains(": ") || text.contains(" #") || text.ends_with(':') {
        return false;
    }
    let lower = text.to_ascii_lowercase();
    if matches!(lower.as_str(), "null" | "~" | "true" | "false" | "yes" | "no" | "on" | "off" | "y" | "n") {
        return false;
    }
    // Anything that looks like a number, a date or a special float would change type.
    let numeric = text.chars().all(|c| c.is_ascii_digit() || "+-._eExXoO:abcdefABCDEF".contains(c)) && text.chars().any(|c| c.is_ascii_digit());
    let special = matches!(lower.trim_start_matches(['+', '-']), ".inf" | ".nan");
    !(numeric || special) && text.chars().all(|c| !c.is_control())
}

fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() || c == '\u{feff}' || c == '\u{2028}' || c == '\u{2029}' || c == '\u{85}' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn string(out: &mut String, text: &str, indent: usize) {
    // A `|` block keeps multi-line text readable. It cannot express a first line that starts
    // with a space, lines with trailing spaces or other control characters, or text without
    // a final content line; those are written in quotes.
    let block = text.contains('\n')
        && !text.starts_with([' ', '\n'])
        && !text.contains(['\r', '\t'])
        && text.chars().all(|c| c == '\n' || !c.is_control())
        && !text.split('\n').any(|line| line.ends_with(' '))
        && !text.trim_end_matches('\n').is_empty()
        && text.len() - text.trim_end_matches('\n').len() <= 1;
    if block {
        out.push_str(if text.ends_with('\n') { "|" } else { "|-" });
        for line in text.trim_end_matches('\n').split('\n') {
            out.push('\n');
            if !line.is_empty() {
                pad(out, indent);
                out.push_str(line);
            }
        }
    } else if is_plain(text) {
        out.push_str(text);
    } else {
        out.push_str(&quoted(text));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Reads YAML back through the plan loader's parser and compares.
    fn round_trip(value: Value) {
        let text = yaml(&value);
        let back = crate::source::Source::parse(&text).unwrap_or_else(|e| panic!("{}:{} {}\n{text}", e.line, e.column, e.message)).value;
        assert_eq!(back, value, "{text}");
    }

    #[test]
    fn text_comes_back_as_the_same_text() {
        for text in [
            "plain", "", " lead", "trail ", "a: b", "a #b", "- x", "true", "No", "null", "~", "12", "1.5", "1e3", "0x1F", "2026-11-11", "12:30", "+.inf", "{a}", "[a]", "*a", "&a", "!a", "%a", "@a", "`a",
            "say \"hi\"", "back\\slash", "tab\there", "line1\nline2", "line1\nline2\n", "ends with space \nnext", "\nstarts with newline", "  indented first\nline", "only newline\n\n", "a\r\nb", "${var}", "$${x}", "x: ${= a ? 'b' : 'c' }",
            "let a = 1;\n\nif (a) {\n  log.info('x');\n}\n", "é ü 漢字", "question?", "a,b",
        ] {
            round_trip(json!({ "key": text }));
            round_trip(json!([text]));
        }
    }

    #[test]
    fn structure_and_types_come_back() {
        round_trip(json!({
            "version": 2, "name": "Shop", "on": true, "ratio": 1.5, "nothing": null, "empty": {}, "none": [],
            "flows": { "main": { "steps": [
                { "request": { "name": "Home", "path": "/", "headers": { "X-A": "1", "Accept": "*/*" } }, "enabled": false },
                { "think": "2s" },
                { "set": { "weird key: x": "v" } },
                [1, "two", [3]]
            ] } }
        }));
    }

    #[test]
    fn header_sets_are_written_on_one_line_and_plans_in_order() {
        let text = yaml(&json!({ "request": { "path": "/a", "useHeaders": ["api", "json", "a b", "x,y"] } }));
        assert_eq!(text, "request:\n  path: /a\n  useHeaders: [api, json, a b, \"x,y\"]\n");
        round_trip(json!({ "useHeaders": ["api", "true", "1", "a: b", "x,y"] }));
        let plan = ordered(json!({ "flows": {}, "name": "N", "shared": {}, "include": ["flows/", "shared/headers/"], "version": 3, "profiles": {}, "tests": {} }));
        assert_eq!(plan.as_object().unwrap().keys().collect::<Vec<_>>(), ["version", "name", "include", "tests", "profiles", "shared", "flows"]);
        assert!(yaml(&plan).contains("\ninclude: [flows/, shared/headers/]\n"), "{}", yaml(&plan));
        round_trip(json!({ "include": ["flows/", "flows/*.yaml", "shared/transactions/home.yaml"] }));
    }

    #[test]
    fn the_style_is_block_yaml() {
        let text = yaml(&json!({ "flows": { "main": { "steps": [{ "request": { "name": "Home", "body": "a\nb" } }] } } }));
        assert_eq!(text, "flows:\n  main:\n    steps:\n      - request:\n          name: Home\n          body: |-\n            a\n            b\n");
    }
}

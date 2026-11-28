//! Names in a module: constants, functions and variables.
use bt_plan::ts_syntax::{is_identifier, quote};
use std::collections::BTreeSet;

const RESERVED: &[&str] = &[
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "new",
    "null",
    "return",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "let",
    "static",
    "yield",
    "await",
    "async",
    // Reserved in strict mode, which modules are.
    "implements",
    "interface",
    "package",
    "private",
    "protected",
    "public",
    "eval",
    "arguments",
    "flow",
    "defineProject",
    "vu",
    "state",
    "variable",
    "State",
    "csv",
    "timeShift",
    "format",
];
/// `recorded-common` → `recordedCommon`: a name for a constant or function, unique in the file.
pub(super) fn symbol(name: &str, fallback: &str, taken: &mut BTreeSet<String>) -> String {
    let mut out = String::new();
    let mut upper = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '$' {
            if out.is_empty() && c.is_ascii_digit() {
                out.push('_');
            }
            out.push(if upper && !out.is_empty() {
                c.to_ascii_uppercase()
            } else if out.is_empty() {
                c.to_ascii_lowercase()
            } else {
                c
            });
            upper = false;
        } else {
            upper = true;
        }
    }
    if out.is_empty() {
        out = fallback.to_owned();
    }
    let base = out.clone();
    let mut n = 2;
    while RESERVED.contains(&out.as_str()) || taken.contains(&out) {
        out = format!("{base}{n}");
        n += 1;
    }
    taken.insert(out.clone());
    out
}

fn variable_name(key: &str) -> bool {
    !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_alphanumeric() || "_.-".contains(c))
}
/// The variables in `${name}` of a text.
pub(super) fn templates(text: &str, names: &mut BTreeSet<String>) {
    for tail in text.split("${").skip(1) {
        if let Some((name, _)) = tail.split_once('}')
            && variable_name(name)
        {
            names.insert(name.to_owned());
        }
    }
}

/// `vu.vars.name`, or `vu.vars["name"]` for a name that is no identifier.
pub(super) fn vars_member(key: &str) -> String {
    if is_identifier(key) {
        format!("vu.vars.{key}")
    } else {
        format!("vu.vars[{}]", quote(key))
    }
}

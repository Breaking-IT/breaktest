//! Where a line of a flow's script came from: the module and the line of its source. A flow's
//! script is the project's bundle; an error thrown in the flow names a line of that script
//! (`bt-flow.js:<line>:<column>`, after its `sourceURL`), and this table turns it back into
//! `flows/checkout.ts:12`.

use serde_json::Value;

/// The script name the stack frames of a flow's script carry.
pub const SCRIPT_URL: &str = "bt-flow.js";
/// The comment that ends a flow's script with its table of lines.
pub const MARKER: &str = "//# btLines=";

/// The source line (1-based, 0 when unknown) of each line of a module's wrapped code: `code` is
/// the transpiled module with `map` its source map (JSON), `edits` the replacements, in order,
/// that turned it into the wrapped code.
pub(super) fn wrapped_lines(code: &str, edits: &[(usize, usize, String)], map: &str) -> Vec<u32> {
    let origin = source_lines(map);
    let of = |line: u32| origin.get(line as usize).copied().unwrap_or(0);
    let mut out = Vec::new();
    // The line of `code` at the cursor, and the one the wrapped line being built comes from.
    let (mut line, mut current) = (0u32, 0u32);
    let mut cursor = 0;
    let copy = |text: &str, line: &mut u32, current: &mut u32, out: &mut Vec<u32>| {
        for _ in text.matches('\n') {
            out.push(of(*current));
            *line += 1;
            *current = *line;
        }
    };
    for (start, end, replacement) in edits {
        let (start, end) = ((*start).min(code.len()), (*end).min(code.len()));
        if start < cursor {
            continue;
        }
        copy(&code[cursor..start], &mut line, &mut current, &mut out);
        let replaced = code[start..end].matches('\n').count();
        if replacement.matches('\n').count() == replaced {
            // The replaced text kept in the replacement (`exports.default = <expression>`):
            // line for line.
            copy(&code[start..end], &mut line, &mut current, &mut out);
        } else {
            // Lines made up in its place come from the line the replaced text started on.
            for _ in replacement.matches('\n') {
                out.push(of(current));
            }
            line += replaced as u32;
        }
        cursor = end;
    }
    copy(&code[cursor..], &mut line, &mut current, &mut out);
    out.push(of(current));
    out
}

/// The source line (1-based, 0 when unmapped) of each generated line, from a source map's
/// `mappings`: its first segment that names a source position. A line without one takes the
/// line before it.
fn source_lines(map: &str) -> Vec<u32> {
    let Some(mappings) = serde_json::from_str::<Value>(map)
        .ok()
        .and_then(|v| v["mappings"].as_str().map(str::to_owned))
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // The source line is relative to the previous segment's, across generated lines.
    let mut source_line: i64 = 0;
    let mut last = 0;
    for generated in mappings.split(';') {
        let mut first = None;
        for segment in generated.split(',').filter(|s| !s.is_empty()) {
            let fields = vlq(segment);
            if fields.len() >= 4 {
                source_line += fields[2];
                first.get_or_insert(source_line);
            }
        }
        if let Some(line) = first {
            last = (line + 1).max(0) as u32;
        }
        out.push(last);
    }
    out
}

/// The numbers of a source map segment (base64 VLQ).
fn vlq(segment: &str) -> Vec<i64> {
    let mut out = Vec::new();
    let (mut value, mut shift) = (0i64, 0);
    for byte in segment.bytes() {
        let digit = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return out,
        } as i64;
        value += (digit & 31) << shift;
        if digit & 32 != 0 {
            shift += 5;
            continue;
        }
        out.push(if value & 1 == 1 {
            -(value >> 1)
        } else {
            value >> 1
        });
        (value, shift) = (0, 0);
    }
    out
}

/// The table's text: per module its path, the line of the script its code starts on
/// (1-based) and the source line of each line of its code.
pub(super) fn table(modules: &[(String, usize, Vec<u32>)]) -> String {
    serde_json::to_string(
        &modules
            .iter()
            .map(|(path, start, lines)| serde_json::json!([path, start, lines]))
            .collect::<Vec<_>>(),
    )
    .unwrap_or_default()
}

/// The module and source line of `line` (1-based) of a flow's script whose table is `table`.
pub fn locate(table: &str, line: usize) -> Option<(String, u32)> {
    let modules: Vec<(String, usize, Vec<u32>)> = serde_json::from_str(table).ok()?;
    modules.into_iter().find_map(|(path, start, lines)| {
        let at = line.checked_sub(start)?;
        let source = *lines.get(at)?;
        (source > 0).then_some((path, source))
    })
}

/// The first place in an error's stack (`error.stack`) that is in the project's modules, as
/// `path:line`, given the flow script's table and how many lines the engine put before the
/// script.
pub fn stack_location(stack: &str, table: &str, offset: usize) -> Option<String> {
    let needle = format!("{SCRIPT_URL}:");
    stack.lines().find_map(|frame| {
        let at = frame.find(&needle)? + needle.len();
        let line: usize = frame[at..]
            .split(|c: char| !c.is_ascii_digit())
            .next()?
            .parse()
            .ok()?;
        let (path, source) = locate(table, line.checked_sub(offset)?)?;
        Some(format!("{path}:{source}"))
    })
}

/// The comment that ends a flow's script whose bundle starts after `before` lines.
pub fn comment(before: usize, table: &str) -> String {
    format!("//# sourceURL={SCRIPT_URL}\n{MARKER}{before}:{table}\n")
}

/// Static selector descriptions embedded by the module compiler. No runtime values.
pub fn action_labels(script: &str) -> std::collections::HashMap<String, String> {
    script
        .lines()
        .filter_map(|line| {
            let json = line.strip_prefix("//# btActionLabels=")?;
            serde_json::from_str::<std::collections::HashMap<String, String>>(json).ok()
        })
        .flatten()
        .collect()
}

/// The table at the end of a flow's script, if it has one, and how many lines of the script
/// come before its bundle.
pub fn table_of(script: &str) -> Option<(usize, &str)> {
    let at = script.rfind(MARKER)?;
    let (before, table) = script[at + MARKER.len()..]
        .lines()
        .next()?
        .split_once(':')?;
    Some((before.parse().ok()?, table.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vlq_segments_decode() {
        assert_eq!(vlq("AAAA"), vec![0, 0, 0, 0]);
        assert_eq!(vlq("AACA"), vec![0, 0, 1, 0]);
        assert_eq!(vlq("AAED"), vec![0, 0, 2, -1]);
        assert_eq!(vlq("gBAAgB"), vec![16, 0, 0, 16]);
    }

    #[test]
    fn replacements_keep_the_line_they_replace() {
        // Generated line 1 is source line 3, line 2 is 5, line 3 is 6.
        let map = r#"{"mappings":"AAEA;AAEA;AACA"}"#;
        let code = "import a from 'x';\nfoo();\nbar();";
        let edits = vec![(0, 18, "const a = r.default;\nconst b = 1;\n".to_owned())];
        assert_eq!(wrapped_lines(code, &edits, map), vec![3, 3, 3, 5, 6]);
        let table = table(&[("flows/a.ts".into(), 10, vec![3, 3, 3, 5, 6])]);
        assert_eq!(locate(&table, 13), Some(("flows/a.ts".into(), 5)));
        assert_eq!(locate(&table, 9), None);
        assert_eq!(
            stack_location(
                "TypeError: x\n    at <anonymous>:4:1\n    at main (bt-flow.js:14:6)",
                &table,
                1
            ),
            Some("flows/a.ts:5".into())
        );
        let script = format!("x\ny\n{}", comment(2, &table));
        assert_eq!(table_of(&script), Some((2, table.as_str())));
    }
}

//! A project manifest's `include` list as text: whether it covers a file, and adding or
//! removing an entry while leaving the rest of the manifest (comments, layout, line ends) as
//! it is. For tools that add files to a project or delete them.
//!
//! Studio's apps/studio/src/lib/project-include.ts does the same, line for line; both are
//! tested with the cases in include-cases.json, which must give the same text on both sides.

use crate::source::Source;
use serde_json::Value;

/// The `include` entries written in a manifest; none when it has no list or is not valid YAML.
pub fn entries(manifest: &str) -> Vec<String> {
    let Ok(source) = Source::parse(manifest) else { return Vec::new() };
    source.value["include"].as_array().into_iter().flatten().filter_map(|entry| entry.as_str().map(str::to_owned)).collect()
}

fn is_pattern(entry: &str) -> bool {
    entry.contains(['*', '?'])
}

fn is_yaml(file: &str) -> bool {
    let lower = file.to_ascii_lowercase();
    lower.ends_with(".yaml") || lower.ends_with(".yml")
}

/// Whether one of the entries includes `file` (a path relative to the manifest), going by the
/// names alone: a folder entry covers the YAML files directly in it, a pattern the YAML files
/// it matches; neither covers a hidden file (`.name.yaml`), which is included only by name.
pub fn covers(include: &[String], file: &str) -> bool {
    let file = clean(file);
    let (folder, name) = file.rsplit_once('/').unwrap_or(("", &file));
    let yaml = is_yaml(&file);
    include.iter().any(|entry| {
        let entry = clean(entry);
        if is_pattern(&entry) {
            // Hidden files and folders below the fixed part of the pattern are left out.
            let fixed = entry.split('/').take_while(|part| !is_pattern(part)).count();
            yaml && !file.split('/').skip(fixed).any(|part| part.starts_with('.')) && crate::pack::matches(&entry, &file)
        } else {
            entry == file || (yaml && entry == folder && !name.starts_with('.'))
        }
    })
}

fn clean(path: &str) -> String {
    path.replace('\\', "/").split('/').filter(|part| !part.is_empty() && *part != ".").collect::<Vec<_>>().join("/")
}

/// Whether an entry names files in `folder` without naming the folder: a single file in it, or
/// a pattern that can match files in it.
fn touches(entry: &str, folder: &str) -> bool {
    let raw = entry.replace('\\', "/");
    let entry = clean(&raw);
    if is_pattern(&entry) {
        let parts: Vec<&str> = entry.split('/').collect();
        let folders = if parts.last() == Some(&"**") { entry.clone() } else { parts[..parts.len() - 1].join("/") };
        crate::pack::matches(&folders, folder)
    } else {
        !raw.ends_with('/') && is_yaml(&entry) && entry.rsplit_once('/').map_or("", |(parent, _)| parent) == folder
    }
}

/// The entry that includes the new file `file`, or `None` when an entry covers it already. That
/// is its folder (`flows/`) when no entry names files in that folder yet; when entries do (a
/// pattern such as `flows/checkout-*.yaml`, or single files), the folder would read files they
/// leave out on purpose, so it is the file itself. So is a hidden file or one at the top.
pub fn entry_for(include: &[String], file: &str) -> Option<String> {
    if covers(include, file) {
        return None;
    }
    let file = clean(file);
    let Some((folder, name)) = file.rsplit_once('/') else { return Some(file) };
    if name.starts_with('.') || include.iter().any(|entry| touches(entry, folder)) {
        return Some(file.clone());
    }
    Some(format!("{folder}/"))
}

/// The manifest text with an entry that includes the new file `file` (see [`entry_for`]), or
/// `None` when an entry covers it already.
pub fn ensure(manifest: &str, file: &str) -> Result<Option<String>, String> {
    match entry_for(&entries(manifest), file) {
        Some(entry) => add(manifest, &entry).map(Some),
        None => Ok(None),
    }
}

fn manual_add(entry: &str) -> String {
    format!("add `{entry}` to `include` in {}", crate::load::MANIFEST)
}

/// The byte offset of 1-based `column` (in characters) in `line`.
fn byte_at(line: &str, column: usize) -> usize {
    line.char_indices().nth(column.saturating_sub(1)).map_or(line.len(), |(at, _)| at)
}

/// The key line `text` with the value after the key at `column` replaced by `value`, its
/// comment kept: for `include:`, `include: null` and `include: ~`.
fn set_value(text: &str, column: usize, value: &str) -> Option<String> {
    let start = byte_at(text, column);
    let colon = start + text[start..].find(':')?;
    let raw = &text[colon + 1..];
    let after = ["null", "Null", "NULL", "~", "[]"].iter().find_map(|word| raw.trim_start().strip_prefix(word)).unwrap_or(raw);
    if !(after.trim().is_empty() || after.trim_start().starts_with('#')) {
        return None;
    }
    let comment = if after.trim().is_empty() { "" } else { after };
    Some(format!("{} {value}{comment}", &text[..=colon]))
}

/// The manifest text with `entry` added at the end of `include`. A list on one line
/// (`include: [flows/]`) and a block list keep their style; `include:` without a value gets
/// `[entry]`; a manifest without the key gets `include: [entry]` after its name and description.
pub fn add(manifest: &str, entry: &str) -> Result<String, String> {
    let manual = || manual_add(entry);
    let source = Source::parse(manifest).map_err(|e| format!("{} line {}: {}; {}", crate::load::MANIFEST, e.line, e.message, manual()))?;
    let Value::Object(top) = &source.value else { return Err(format!("{} is not a plan; {}", crate::load::MANIFEST, manual())) };
    let eol = if manifest.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = manifest.split('\n').map(|line| line.strip_suffix('\r').unwrap_or(line).to_owned()).collect();
    let written = crate::write::flow_scalar(entry);
    let line_of = |path: &[&str]| source.position(&path.iter().map(|part| (*part).to_owned()).collect::<Vec<_>>());
    let mut expected: Vec<Value> = Vec::new();
    match top.get("include") {
        Some(Value::Array(items)) => {
            expected = items.clone();
            let (key_line, _) = line_of(&["include"]);
            let places: Vec<(usize, usize)> = (0..items.len()).map(|index| line_of(&["include", &index.to_string()])).collect();
            let text = lines.get(key_line - 1).ok_or_else(manual)?.clone();
            if places.iter().all(|(line, _)| *line == key_line) {
                // `include: [a, b]` on one line: before its `]`.
                let from = match places.last() {
                    Some((_, column)) => after_scalar(&text, byte_at(&text, *column)),
                    None => text.find('[').map(|at| at + 1),
                }.ok_or_else(manual)?;
                let close = from + text[from..].find(']').ok_or_else(manual)?;
                let before = text[..close].trim_end();
                lines[key_line - 1] = format!("{before}{}{written}{}", if items.is_empty() { "" } else { ", " }, &text[close..]);
            } else if let Some((last, _)) = places.last().filter(|_| block_list(&lines, key_line, &places)) {
                // A block list: one more `- entry` under the last.
                let text = &lines[last - 1];
                let indent = &text[..text.len() - text.trim_start().len()];
                lines.insert(*last, format!("{indent}- {written}"));
            } else {
                return Err(format!("`include` is written in a way that cannot be extended here; {}", manual()));
            }
        }
        Some(Value::Null) => {
            // `include:` with nothing after it: the list it stands for.
            let (key_line, column) = line_of(&["include"]);
            let text = lines.get(key_line - 1).ok_or_else(manual)?;
            lines[key_line - 1] = set_value(text, column, &format!("[{written}]")).ok_or_else(manual)?;
        }
        None => {
            // After version, name and description: before the comments of the next key.
            let head = ["version", "name", "description"];
            let last_head = top.keys().filter(|key| head.contains(&key.as_str())).map(|key| line_of(&[key]).0).max();
            let next = top.keys().map(|key| line_of(&[key]).0).filter(|line| last_head.is_none_or(|head| *line > head)).min();
            let mut at = match next {
                Some(line) => line - 1,
                None => { while lines.last().is_some_and(|line| line.trim().is_empty()) { lines.pop(); } lines.len() }
            };
            if last_head.is_some() {
                while at > 0 && lines.get(at - 1).is_some_and(|line| line.trim().is_empty() || line.trim_start().starts_with('#')) { at -= 1; }
            }
            lines.insert(at, format!("include: [{written}]"));
            if next.is_none() { lines.push(String::new()); }
        }
        _ => return Err(format!("`include` is not a list; {}", manual())),
    }
    let text = lines.join(eol);
    expected.push(Value::String(entry.to_owned()));
    // Whatever the layout was, the result must read as the old list plus the entry.
    match Source::parse(&text) {
        Ok(result) if result.value["include"] == Value::Array(expected) => Ok(text),
        _ => Err(format!("`include` could not be extended; {}", manual())),
    }
}

/// Whether the items at `places` are a block list under the key at `key_line`: each `- item`
/// on a line of its own.
fn block_list(lines: &[String], key_line: usize, places: &[(usize, usize)]) -> bool {
    places.iter().all(|(line, _)| *line > key_line && lines.get(line - 1).is_some_and(|text| text.trim_start().starts_with("- ")))
        && places.windows(2).all(|pair| pair[0].0 < pair[1].0)
}

/// The manifest text without the `include` entry that names exactly the file `file`, or `None`
/// when no entry does (folders and patterns are left alone), or the manifest cannot be read.
pub fn remove(manifest: &str, file: &str) -> Result<Option<String>, String> {
    let manual = || format!("remove `{file}` from `include` in {}", crate::load::MANIFEST);
    let Ok(source) = Source::parse(manifest) else { return Ok(None) };
    let Some(Value::Array(items)) = source.value.get("include") else { return Ok(None) };
    let target = clean(file);
    let names = |item: &Value| item.as_str().is_some_and(|entry| !is_pattern(entry) && !entry.replace('\\', "/").ends_with('/') && clean(entry) == target);
    let Some(index) = items.iter().position(names) else { return Ok(None) };
    let eol = if manifest.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = manifest.split('\n').map(|line| line.strip_suffix('\r').unwrap_or(line).to_owned()).collect();
    let line_of = |path: &[&str]| source.position(&path.iter().map(|part| (*part).to_owned()).collect::<Vec<_>>());
    let (key_line, key_column) = line_of(&["include"]);
    let places: Vec<(usize, usize)> = (0..items.len()).map(|index| line_of(&["include", &index.to_string()])).collect();
    if places.iter().all(|(line, _)| *line == key_line) {
        // `include: [a, b]` on one line: the item and the comma before it (after it, when first).
        let text = lines.get(key_line - 1).ok_or_else(manual)?.clone();
        let end_of = |index: usize| item_end(&text, byte_at(&text, places[index].1));
        let start = byte_at(&text, places[index].1);
        let end = end_of(index).ok_or_else(manual)?;
        let (from, to) = if index > 0 {
            (end_of(index - 1).ok_or_else(manual)?, end)
        } else if items.len() > 1 {
            (start, byte_at(&text, places[1].1))
        } else {
            (start, end)
        };
        lines[key_line - 1] = format!("{}{}", &text[..from], &text[to..]);
    } else if block_list(&lines, key_line, &places) {
        // A block list: the item's line; the last item leaves `include: []`.
        lines.remove(places[index].0 - 1);
        if items.len() == 1 {
            lines[key_line - 1] = set_value(&lines[key_line - 1], key_column, "[]").ok_or_else(manual)?;
        }
    } else {
        return Err(format!("`include` is written in a way that cannot be changed here; {}", manual()));
    }
    let text = lines.join(eol);
    let mut expected = items.clone();
    expected.remove(index);
    match Source::parse(&text) {
        Ok(result) if result.value["include"] == Value::Array(expected) => Ok(Some(text)),
        _ => Err(format!("`include` could not be changed; {}", manual())),
    }
}

/// The offset just after the scalar that starts at byte offset `from` in a flow list.
fn after_scalar(line: &str, from: usize) -> Option<usize> {
    let rest = line.get(from..)?;
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'');
    match quote {
        Some(quote) => {
            let mut escaped = false;
            for (index, c) in rest.char_indices().skip(1) {
                if escaped { escaped = false; }
                else if c == '\\' && quote == '"' { escaped = true; }
                else if c == quote { return Some(from + index + 1); }
            }
            None
        }
        None => Some(from),
    }
}

/// The offset just after the scalar that starts at byte offset `from` in a flow list, a plain
/// one included: up to the next `,` or `]`, without the spaces before it.
fn item_end(line: &str, from: usize) -> Option<usize> {
    let rest = line.get(from..)?;
    if rest.starts_with(['"', '\'']) {
        return after_scalar(line, from);
    }
    let end = rest.find([',', ']'])?;
    Some(from + rest[..end].trim_end().len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cases Studio's tests run too (apps/studio/tests/project-include.test.ts).
    const CASES: &str = include_str!("include-cases.json");

    #[test]
    fn shared_cases_give_the_same_text_as_studio() {
        let cases: Value = serde_json::from_str(CASES).unwrap();
        let strings = |value: &Value| value.as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_owned()).collect::<Vec<_>>();
        for case in cases["covers"].as_array().unwrap() {
            let include = strings(&case["entries"]);
            for file in strings(&case["yes"]) { assert!(covers(&include, &file), "{include:?} covers {file}"); }
            for file in strings(&case["no"]) { assert!(!covers(&include, &file), "{include:?} does not cover {file}"); }
        }
        let outcome = |result: Result<Option<String>, String>| match result { Ok(Some(text)) => json(text), Ok(None) => Value::Null, Err(_) => json("error") };
        fn json(text: impl Into<String>) -> Value { Value::String(text.into()) }
        for case in cases["add"].as_array().unwrap() {
            let (manifest, entry) = (case["manifest"].as_str().unwrap(), case["entry"].as_str().unwrap());
            assert_eq!(outcome(add(manifest, entry).map(Some)), case["result"], "add {entry} to {manifest:?}");
        }
        for case in cases["ensure"].as_array().unwrap() {
            let (manifest, file) = (case["manifest"].as_str().unwrap(), case["file"].as_str().unwrap());
            assert_eq!(outcome(ensure(manifest, file)), case["result"], "ensure {file} in {manifest:?}");
        }
        for case in cases["remove"].as_array().unwrap() {
            let (manifest, file) = (case["manifest"].as_str().unwrap(), case["file"].as_str().unwrap());
            assert_eq!(outcome(remove(manifest, file)), case["result"], "remove {file} from {manifest:?}");
        }
        for case in cases["modeline"].as_array().unwrap() {
            let text = case["text"].as_str().unwrap();
            assert_eq!(crate::load::modeline(text).map_or(Value::Null, json), case["kind"], "{text:?}");
        }
    }
}

//! Variables added to a project manifest's default profile as text: the manifest's comments,
//! layout and line ends stay as they are, the way `include` does it. For tools that add a
//! flow which refers to variables the project does not define yet (HAR import with think
//! time variables).
//!
//! Only layouts that can be extended safely are edited: a block `variables:` mapping, one in
//! flow style on a single line (`variables: {a: 1}`), an empty `variables:`, or none at all in
//! a block-style profile. The result is parsed again and must equal the old manifest plus the
//! new variables, else nothing is edited and the error says what to add by hand.

use crate::source::Source;
use serde_json::{Map, Value};

/// What [`add`] did.
#[derive(Debug, PartialEq, Eq)]
pub struct Added {
    /// The manifest text with the new variables.
    pub text: String,
    /// The profile that got them.
    pub profile: String,
    /// The variables written.
    pub added: Vec<String>,
    /// The variables the profile defined already, with their values; these are left as they are.
    pub kept: Vec<(String, String)>,
    /// How many profiles the manifest has: the others do not get the variables.
    pub profiles: usize,
}

/// The name of the default profile: the one with `default: true`, or the only one.
pub fn default_profile(manifest: &Value) -> Option<String> {
    let profiles = manifest["profiles"].as_object()?;
    profiles.iter().find(|(_, p)| p["default"] == Value::Bool(true)).or_else(|| (profiles.len() == 1).then(|| profiles.iter().next()).flatten()).map(|(name, _)| name.clone())
}

fn manual(variables: &[(String, String)]) -> String {
    let list: Vec<String> = variables.iter().map(|(name, value)| format!("{name}: {value}")).collect();
    format!("add these to the `variables` of the profile you run with in {}: {}", crate::load::MANIFEST, list.join(", "))
}

fn indent_of(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

fn byte_at(line: &str, column: usize) -> usize {
    line.char_indices().nth(column.saturating_sub(1)).map_or(line.len(), |(at, _)| at)
}

/// Whether the key line `text` (key at `column`) has no value after the colon, only a comment.
fn empty_after_key(text: &str, column: usize) -> bool {
    let start = byte_at(text, column);
    let Some(colon) = text[start..].find(':') else { return false };
    let rest = text[start + colon + 1..].trim();
    rest.is_empty() || rest.starts_with('#')
}

fn entry(name: &str, value: &str) -> String {
    format!("{}: {}", crate::write::flow_scalar(name), crate::write::flow_scalar(value))
}

/// The manifest text with the `variables` (name and value) added to the default profile's
/// `variables`; the ones it has already are kept as they are.
pub fn add(manifest: &str, variables: &[(String, String)]) -> Result<Added, String> {
    let help = || manual(variables);
    let source = Source::parse(manifest).map_err(|e| format!("{} line {}: {}; {}", crate::load::MANIFEST, e.line, e.message, help()))?;
    let top = source.value.as_object().ok_or_else(|| format!("{} is not a plan; {}", crate::load::MANIFEST, help()))?;
    let name = default_profile(&source.value).ok_or_else(|| format!("the project has no default profile; {}", help()))?;
    let profiles = top["profiles"].as_object().map_or(0, Map::len);
    let existing = match &top["profiles"][&name]["variables"] {
        Value::Object(map) => map.clone(),
        Value::Null => Map::new(),
        _ => return Err(format!("the `variables` of profile `{name}` are not a mapping; {}", help())),
    };
    let mut kept = Vec::new();
    let mut fresh: Vec<(String, String)> = Vec::new();
    for (key, value) in variables {
        match existing.get(key) {
            Some(Value::String(text)) => kept.push((key.clone(), text.clone())),
            Some(other) => kept.push((key.clone(), other.to_string())),
            None => fresh.push((key.clone(), value.clone())),
        }
    }
    if fresh.is_empty() {
        return Ok(Added { text: manifest.to_owned(), profile: name, added: Vec::new(), kept, profiles });
    }

    // Each line keeps its own ending; an inserted line gets the ending most lines have.
    let crlf = manifest.matches("\r\n").count();
    let eol = if crlf * 2 > manifest.matches('\n').count() { "\r\n" } else { "\n" };
    let segments: Vec<&str> = manifest.split('\n').collect();
    let mut ends: Vec<&str> = Vec::with_capacity(segments.len());
    let mut lines: Vec<String> = Vec::with_capacity(segments.len());
    for (i, segment) in segments.iter().enumerate() {
        match segment.strip_suffix('\r') {
            Some(content) if i + 1 < segments.len() => { lines.push(content.to_owned()); ends.push("\r\n"); }
            _ => { lines.push((*segment).to_owned()); ends.push(if i + 1 < segments.len() { "\n" } else { "" }); }
        }
    }
    // Inserts a line before line `at` (0-based); after a last line without an ending, that
    // line gets one and the new line becomes the last.
    let insert = |lines: &mut Vec<String>, ends: &mut Vec<&str>, at: usize, text: String| {
        if at == lines.len() && at > 0 && ends[at - 1].is_empty() {
            ends[at - 1] = eol;
            lines.push(text);
            ends.push("");
        } else {
            lines.insert(at, text);
            ends.insert(at, eol);
        }
    };
    let line_of = |path: &[&str]| source.position(&path.iter().map(|part| (*part).to_owned()).collect::<Vec<_>>());
    let (profile_line, _) = line_of(&["profiles", name.as_str()]);
    let section = &top["profiles"][&name];
    let unsafe_layout = |what: &str| format!("{what} of profile `{name}` are written in a way that cannot be extended here; {}", help());

    if section.get("variables").is_some() {
        let (key_line, key_column) = line_of(&["profiles", &name, "variables"]);
        let text = lines.get(key_line - 1).ok_or_else(help)?.clone();
        let places: Vec<usize> = existing.keys().map(|key| line_of(&["profiles", &name, "variables", key]).0).collect();
        let after_colon = text[byte_at(&text, key_column)..].split_once(':').map_or("", |(_, rest)| rest.trim());
        if after_colon.starts_with('{') && places.iter().all(|line| *line == key_line) {
            // `variables: {a: 1}` (or `{}`) on one line: before its `}`.
            if text.contains('#') {
                return Err(unsafe_layout("the `variables`"));
            }
            let close = text.rfind('}').ok_or_else(help)?;
            let before = text[..close].trim_end();
            let written: Vec<String> = fresh.iter().map(|(key, value)| entry(key, value)).collect();
            lines[key_line - 1] = format!("{before}{}{}{}", if existing.is_empty() { "" } else { ", " }, written.join(", "), &text[close..]);
        } else if empty_after_key(&text, key_column) {
            let key_indent = indent_of(&text).to_owned();
            let (last, child_indent) = match places.iter().max() {
                Some(last) => {
                    let first = places.iter().min().copied().unwrap_or(*last);
                    (*last, indent_of(lines.get(first - 1).ok_or_else(help)?).to_owned())
                }
                None => (key_line, format!("{key_indent}  ")),
            };
            if child_indent.len() <= key_indent.len() {
                return Err(unsafe_layout("the `variables`"));
            }
            // After the whole value of the last variable: a nested mapping, a list or a block
            // scalar continues on the lines indented deeper than the variable's key.
            let mut end = last;
            if !places.is_empty() {
                for (index, line) in lines.iter().enumerate().skip(last) {
                    if line.trim().is_empty() {
                        continue;
                    }
                    if indent_of(line).len() > child_indent.len() {
                        end = index + 1;
                    } else {
                        break;
                    }
                }
            }
            for (at, (key, value)) in fresh.iter().enumerate() {
                insert(&mut lines, &mut ends, end + at, format!("{child_indent}{}", entry(key, value)));
            }
        } else {
            return Err(unsafe_layout("the `variables`"));
        }
    } else {
        // A new key at the end of the profile, before the comments of whatever comes next.
        let children: Vec<usize> = section.as_object().into_iter().flatten().map(|(key, _)| line_of(&["profiles", &name, key]).0).collect();
        let first = children.iter().min().copied().filter(|line| *line > profile_line).ok_or_else(|| unsafe_layout("the settings"))?;
        let child_indent = indent_of(lines.get(first - 1).ok_or_else(help)?).to_owned();
        let mut next: Vec<usize> = top.keys().map(|key| line_of(&[key]).0).collect();
        next.extend(top["profiles"].as_object().into_iter().flatten().map(|(key, _)| line_of(&["profiles", key]).0));
        let next = next.into_iter().filter(|line| *line > profile_line).min();
        let mut trailing = Vec::new();
        let mut at = match next {
            Some(line) => line - 1,
            None => {
                while lines.last().is_some_and(|line| line.trim().is_empty()) {
                    trailing.push((lines.pop().unwrap_or_default(), ends.pop().unwrap_or_default()));
                }
                lines.len()
            }
        };
        while at > 0 && lines.get(at - 1).is_some_and(|line| line.trim().is_empty() || line.trim_start().starts_with('#')) { at -= 1; }
        if at <= profile_line {
            return Err(unsafe_layout("the settings"));
        }
        let mut block = vec![format!("{child_indent}variables:")];
        block.extend(fresh.iter().map(|(key, value)| format!("{child_indent}  {}", entry(key, value))));
        for (offset, line) in block.into_iter().enumerate() { insert(&mut lines, &mut ends, at + offset, line); }
        for (line, end) in trailing.into_iter().rev() { lines.push(line); ends.push(end); }
    }

    let text: String = lines.iter().zip(&ends).map(|(line, end)| format!("{line}{end}")).collect();
    let mut expected = source.value.clone();
    if let Some(Value::Object(profile)) = expected.get_mut("profiles").and_then(|p| p.get_mut(&name)) {
        let slot = profile.entry("variables").or_insert_with(|| Value::Object(Map::new()));
        if !slot.is_object() { *slot = Value::Object(Map::new()); }
        if let Value::Object(map) = slot {
            for (key, value) in &fresh { map.insert(key.clone(), Value::String(value.clone())); }
        }
    }
    // Whatever the layout was, the result must read as the old manifest plus the variables.
    match Source::parse(&text) {
        Ok(result) if result.value == expected => Ok(Added { text, profile: name, added: fresh.into_iter().map(|(key, _)| key).collect(), kept, profiles }),
        _ => Err(format!("the variables could not be added to profile `{name}`; {}", help())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars() -> Vec<(String, String)> {
        vec![("thinkMin".into(), "5s".into()), ("thinkMax".into(), "25s".into())]
    }

    #[test]
    fn a_profile_without_variables_gets_a_block_after_its_last_line() {
        let manifest = "# top\nversion: 3\nname: P\n\nprofiles:\n  local:\n    default: true\n    http:\n      baseUrl: http://x # here\n  # the other\n  other:\n    http: {baseUrl: http://y}\n\ntests: {}\n";
        let done = add(manifest, &vars()).unwrap();
        assert_eq!(done.profile, "local");
        assert_eq!(done.text, "# top\nversion: 3\nname: P\n\nprofiles:\n  local:\n    default: true\n    http:\n      baseUrl: http://x # here\n    variables:\n      thinkMin: 5s\n      thinkMax: 25s\n  # the other\n  other:\n    http: {baseUrl: http://y}\n\ntests: {}\n");
        assert_eq!(done.profiles, 2);
    }

    #[test]
    fn a_block_of_variables_grows_and_existing_values_stay() {
        let manifest = "profiles:\r\n  local:\r\n    variables:\r\n      # think\r\n      thinkMin: 2s\r\n      user: me\r\n    http:\r\n      baseUrl: http://x\r\n";
        let done = add(manifest, &vars()).unwrap();
        assert_eq!(done.kept, vec![("thinkMin".to_owned(), "2s".to_owned())]);
        assert_eq!(done.added, vec!["thinkMax".to_owned()]);
        assert_eq!(done.text, "profiles:\r\n  local:\r\n    variables:\r\n      # think\r\n      thinkMin: 2s\r\n      user: me\r\n      thinkMax: 25s\r\n    http:\r\n      baseUrl: http://x\r\n");
    }

    #[test]
    fn each_line_keeps_its_own_ending_and_new_lines_take_the_usual_one() {
        // Mostly LF with one CRLF line: the CRLF line stays CRLF, the rest and the new lines LF.
        let mixed = "profiles:\n  local:\r\n    variables:\n      user: me\n    http: {baseUrl: x}\n";
        let done = add(mixed, &vars()).unwrap();
        assert_eq!(done.text, "profiles:\n  local:\r\n    variables:\n      user: me\n      thinkMin: 5s\n      thinkMax: 25s\n    http: {baseUrl: x}\n");
        // Mostly CRLF: new lines are CRLF, an LF line stays LF.
        let mostly = "profiles:\r\n  local:\r\n    variables:\n      user: me\r\n    http: {baseUrl: x}\r\n";
        let done = add(mostly, &vars()).unwrap();
        assert_eq!(done.text, "profiles:\r\n  local:\r\n    variables:\n      user: me\r\n      thinkMin: 5s\r\n      thinkMax: 25s\r\n    http: {baseUrl: x}\r\n");
        // No line end at the end of the file: the old last line gets one, the new last has none.
        let done = add("profiles:\n  local:\n    http: {baseUrl: x}", &vars()).unwrap();
        assert_eq!(done.text, "profiles:\n  local:\n    http: {baseUrl: x}\n    variables:\n      thinkMin: 5s\n      thinkMax: 25s");
        let done = add("profiles:\n  local:\n    variables:\n      user: me", &vars()).unwrap();
        assert_eq!(done.text, "profiles:\n  local:\n    variables:\n      user: me\n      thinkMin: 5s\n      thinkMax: 25s");
    }

    #[test]
    fn new_variables_go_after_the_whole_value_of_the_last_one() {
        let nested = "profiles:\n  local:\n    variables:\n      user: me\n      db:\n        host: h\n        port: 1\n\n    # next\n    http: {baseUrl: x}\n";
        let done = add(nested, &vars()).unwrap();
        assert_eq!(done.text, "profiles:\n  local:\n    variables:\n      user: me\n      db:\n        host: h\n        port: 1\n      thinkMin: 5s\n      thinkMax: 25s\n\n    # next\n    http: {baseUrl: x}\n");
        let block = "profiles:\n  local:\n    variables:\n      note: |\n        line one\n\n        line two\n      list:\n        - a\n        - b\n";
        let done = add(block, &vars()).unwrap();
        assert_eq!(done.text, "profiles:\n  local:\n    variables:\n      note: |\n        line one\n\n        line two\n      list:\n        - a\n        - b\n      thinkMin: 5s\n      thinkMax: 25s\n");
    }

    #[test]
    fn variables_in_flow_style_empty_and_null_are_extended() {
        let one = add("profiles:\n  a:\n    variables: {user: me}  \n", &vars()).unwrap();
        assert_eq!(one.text, "profiles:\n  a:\n    variables: {user: me, thinkMin: 5s, thinkMax: 25s}  \n");
        let empty = add("profiles:\n  a:\n    variables: {}\n", &vars()).unwrap();
        assert_eq!(empty.text, "profiles:\n  a:\n    variables: {thinkMin: 5s, thinkMax: 25s}\n");
        let null = add("profiles:\n  a:\n    variables: # none yet\n    http: {baseUrl: http://x}\n", &vars()).unwrap();
        assert_eq!(null.text, "profiles:\n  a:\n    variables: # none yet\n      thinkMin: 5s\n      thinkMax: 25s\n    http: {baseUrl: http://x}\n");
    }

    #[test]
    fn nothing_changes_when_all_variables_exist() {
        let manifest = "profiles:\n  a:\n    variables: {thinkMin: 1s, thinkMax: 2}\n";
        let done = add(manifest, &vars()).unwrap();
        assert_eq!(done.text, manifest);
        assert_eq!(done.kept, vec![("thinkMin".to_owned(), "1s".to_owned()), ("thinkMax".to_owned(), "2".to_owned())]);
        assert!(done.added.is_empty());
    }

    #[test]
    fn the_default_profile_is_the_one_marked_or_the_only_one() {
        let done = add("profiles:\n  a:\n    http: {baseUrl: x}\n  b:\n    default: true\n    http: {baseUrl: y}\n", &vars()).unwrap();
        assert_eq!(done.profile, "b");
        assert!(done.text.ends_with("      thinkMax: 25s\n"), "{}", done.text);
        let error = add("profiles:\n  a:\n    http: {baseUrl: x}\n  b:\n    http: {baseUrl: y}\n", &vars()).unwrap_err();
        assert!(error.contains("no default profile") && error.contains("thinkMin: 5s, thinkMax: 25s"), "{error}");
    }

    #[test]
    fn layouts_that_cannot_be_edited_safely_are_refused_with_what_to_add() {
        for manifest in ["profiles:\n  a: {http: {baseUrl: x}}\n", "profiles:\n  a:\n    variables: {user: me} # c\n", "profiles:\n  a:\n    variables: ~\n", "name: [\n"] {
            let error = add(manifest, &vars()).unwrap_err();
            assert!(error.contains("thinkMin: 5s"), "{manifest:?}: {error}");
        }
    }
}

//! A project manifest's `include` list as text: whether it covers a file, and adding an entry
//! while leaving the rest of the manifest (comments, layout) as it is. For tools that add
//! files to a project.

use crate::source::Source;
use serde_json::Value;

/// The `include` entries written in a manifest; none when it has no list or is not valid YAML.
pub fn entries(manifest: &str) -> Vec<String> {
    let Ok(source) = Source::parse(manifest) else { return Vec::new() };
    source.value["include"].as_array().into_iter().flatten().filter_map(|entry| entry.as_str().map(str::to_owned)).collect()
}

/// Whether one of the entries includes `file` (a path relative to the manifest), going by the
/// names alone: a folder entry covers the YAML files directly in it.
pub fn covers(include: &[String], file: &str) -> bool {
    let file = clean(file);
    let folder = file.rsplit_once('/').map_or("", |(folder, _)| folder);
    let yaml = file.ends_with(".yaml") || file.ends_with(".yml");
    include.iter().any(|entry| {
        let text = entry.replace('\\', "/");
        let entry = clean(&text);
        if entry.contains(['*', '?']) {
            yaml && crate::pack::matches(&entry, &file)
        } else {
            entry == file || (yaml && entry == folder)
        }
    })
}

fn clean(path: &str) -> String {
    path.replace('\\', "/").split('/').filter(|part| !part.is_empty() && *part != ".").collect::<Vec<_>>().join("/")
}

/// The manifest text with the folder of `file` (as `flows/`) added to `include`, or `None`
/// when an entry covers the file already.
pub fn ensure(manifest: &str, file: &str) -> Result<Option<String>, String> {
    if covers(&entries(manifest), file) {
        return Ok(None);
    }
    let file = clean(file);
    let entry = match file.rsplit_once('/') {
        Some((folder, _)) => format!("{folder}/"),
        None => file,
    };
    add(manifest, &entry).map(Some)
}

/// The manifest text with `entry` added at the end of `include`. A list on one line
/// (`include: [flows/]`) and a block list keep their style; a manifest without the key gets
/// `include: [entry]` after its name and description.
pub fn add(manifest: &str, entry: &str) -> Result<String, String> {
    let manual = || format!("add `{entry}` to `include` in {}", crate::load::MANIFEST);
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
                    Some((_, column)) => after_scalar(&text, column - 1),
                    None => text.find('[').map(|at| at + 1),
                }.ok_or_else(manual)?;
                let close = from + text[from..].find(']').ok_or_else(manual)?;
                let before = text[..close].trim_end();
                lines[key_line - 1] = format!("{before}{}{written}{}", if items.is_empty() { "" } else { ", " }, &text[close..]);
            } else if let Some((last, _)) = places.last().filter(|_| places.iter().all(|(line, _)| *line > key_line && lines.get(line - 1).is_some_and(|text| text.trim_start().starts_with("- ")))) {
                // A block list: one more `- entry` under the last.
                let text = &lines[last - 1];
                let indent = &text[..text.len() - text.trim_start().len()];
                lines.insert(*last, format!("{indent}- {written}"));
            } else {
                return Err(format!("`include` is written in a way that cannot be extended here; {}", manual()));
            }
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

/// The offset just after the scalar that starts at `from` (a byte offset) in a flow list.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_patterns_and_files_cover_by_name() {
        let include: Vec<String> = ["flows/", "shared/headers", "shared/transactions/log*.yaml", "extra/one.yaml", "./deep/**/*.yaml"].map(str::to_owned).to_vec();
        for file in ["flows/browse.yaml", "flows/a.yml", "shared/headers/api.yaml", "shared/transactions/login.yaml", "extra/one.yaml", "deep/a/b/c.yaml", "./flows/browse.yaml"] {
            assert!(covers(&include, file), "{file}");
        }
        for file in ["flows/sub/x.yaml", "flows/readme.md", "shared/transactions/home.yaml", "extra/two.yaml", "flows.yaml"] {
            assert!(!covers(&include, file), "{file}");
        }
    }

    #[test]
    fn an_entry_is_added_in_the_style_of_the_list() {
        let flow = "# Project\nversion: 3\nname: Shop # the shop\ninclude: [flows/, \"a]b/\"]  # what is read\n\n# Tests\ntests: {}\n";
        assert_eq!(add(flow, "shared/headers/").unwrap(), "# Project\nversion: 3\nname: Shop # the shop\ninclude: [flows/, \"a]b/\", shared/headers/]  # what is read\n\n# Tests\ntests: {}\n");
        assert_eq!(add("version: 3\ninclude: []\n", "flows/").unwrap(), "version: 3\ninclude: [flows/]\n");
        let block = "version: 3\ninclude:\n  - flows/\n  # the rest\n  - shared/headers/\ntests: {}\n";
        assert_eq!(add(block, "flows/*.yml").unwrap(), "version: 3\ninclude:\n  - flows/\n  # the rest\n  - shared/headers/\n  - flows/*.yml\ntests: {}\n");
    }

    #[test]
    fn a_manifest_without_the_list_gets_one_after_its_head() {
        let text = "# Project\nversion: 3\nname: Shop\ndescription: |\n  Two\n  lines\n\n# Tests: who runs what\ntests: {}\n";
        assert_eq!(add(text, "flows/").unwrap(), "# Project\nversion: 3\nname: Shop\ndescription: |\n  Two\n  lines\ninclude: [flows/]\n\n# Tests: who runs what\ntests: {}\n");
        assert_eq!(add("version: 3\r\nname: P\r\n", "flows/").unwrap(), "version: 3\r\nname: P\r\ninclude: [flows/]\r\n");
        assert_eq!(add("version: 3\nname: P", "flows/").unwrap(), "version: 3\nname: P\ninclude: [flows/]\n");
    }

    #[test]
    fn ensure_adds_the_folder_once() {
        let text = "version: 3\nname: P\n";
        let first = ensure(text, "flows/new.yaml").unwrap().unwrap();
        assert_eq!(first, "version: 3\nname: P\ninclude: [flows/]\n");
        assert_eq!(ensure(&first, "flows/other.yaml").unwrap(), None);
        assert_eq!(ensure(&first, "shared/headers/api.yaml").unwrap().unwrap(), "version: 3\nname: P\ninclude: [flows/, shared/headers/]\n");
        assert!(add("version: 3\ninclude: flows/\n", "x/").is_err());
        assert!(add("version: 3\ninclude: [flows/,\n  other/]\n", "x/").is_err());
    }
}

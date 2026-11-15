//! Value files of a profile: a YAML, JSON or XML file whose values become variables.

use serde_json::Value;
use std::path::Path;

/// What a file named in a profile's `files` is, by its extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `.yaml`, `.yml`, `.json`: a mapping of values.
    Yaml,
    /// `.xml`: the elements under the root.
    Xml,
    /// `.csv`: a data source.
    Csv,
}

pub fn kind(path: &str) -> Option<Kind> {
    let extension = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "yaml" | "yml" | "json" => Some(Kind::Yaml),
        "xml" => Some(Kind::Xml),
        "csv" => Some(Kind::Csv),
        _ => None,
    }
}

/// Reads a value file (from the archive the plan is in, or from disk) into variables, in the
/// order of the file. Nested values get their path as name, joined with `.`.
pub fn read(path: &Path) -> Result<Vec<(String, String)>, String> {
    let text = crate::archive::read_to_string(path).map_err(|e| format!("cannot be read: {e}"))?;
    let xml = kind(&path.to_string_lossy()) == Some(Kind::Xml);
    let mut out = Vec::new();
    if xml {
        let document = roxmltree::Document::parse(&text).map_err(|e| format!("is not valid XML: {e}"))?;
        elements(document.root_element(), "", &mut out)?;
    } else {
        let source = crate::source::Source::parse(&text).map_err(|e| format!("is not valid YAML: line {}, column {}: {}", e.line, e.column, e.message))?;
        match &source.value {
            Value::Object(map) => mapping(map, "", &mut out)?,
            // An empty file sets nothing.
            Value::Null => {}
            _ => return Err("must hold a mapping of names to values".into()),
        }
    }
    for (i, (name, _)) in out.iter().enumerate() {
        if out[..i].iter().any(|(earlier, _)| earlier == name) {
            return Err(format!("sets `{name}` more than once"));
        }
    }
    Ok(out)
}

fn mapping(map: &serde_json::Map<String, Value>, prefix: &str, out: &mut Vec<(String, String)>) -> Result<(), String> {
    for (key, value) in map {
        let name = format!("{prefix}{key}");
        match value {
            Value::Object(inner) => mapping(inner, &format!("{name}."), out)?,
            Value::Array(_) => return Err(format!("holds a list at `{name}`; a value file holds single values and nested mappings")),
            Value::Null => out.push((name, String::new())),
            Value::String(text) => out.push((name, text.clone())),
            other => out.push((name, other.to_string())),
        }
    }
    Ok(())
}

fn elements(parent: roxmltree::Node, prefix: &str, out: &mut Vec<(String, String)>) -> Result<(), String> {
    for child in parent.children().filter(roxmltree::Node::is_element) {
        let name = format!("{prefix}{}", child.tag_name().name());
        if child.children().any(|c| c.is_element()) {
            elements(child, &format!("{name}."), out)?;
        } else {
            let text: String = child.children().filter_map(|c| c.text()).collect();
            out.push((name, text.trim().to_owned()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_text(name: &str, text: &str) -> Result<Vec<(String, String)>, String> {
        let dir = std::env::temp_dir().join(format!("bt-values-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        read(&path)
    }

    fn pairs(values: &[(&str, &str)]) -> Vec<(String, String)> {
        values.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }

    #[test]
    fn yaml_and_json_flatten_nested_mappings() {
        let expected = pairs(&[("baseUrl", "https://acc.example.com"), ("db.host", "db1"), ("db.port", "5432"), ("debug", "true"), ("empty", "")]);
        assert_eq!(read_text("a.yaml", "baseUrl: https://acc.example.com\ndb:\n  host: db1\n  port: 5432\ndebug: true\nempty:\n").unwrap(), expected);
        assert_eq!(read_text("a.json", r#"{"baseUrl": "https://acc.example.com", "db": {"host": "db1", "port": 5432}, "debug": true, "empty": null}"#).unwrap(), expected);
        assert_eq!(read_text("empty.yml", "").unwrap(), Vec::new());
    }

    #[test]
    fn xml_takes_the_elements_under_the_root() {
        let found = read_text("a.xml", "<?xml version=\"1.0\"?>\n<env>\n  <baseUrl>https://acc.example.com</baseUrl>\n  <db><host>db1</host><port> 5432 </port></db>\n  <note><![CDATA[a < b]]></note>\n  <empty/>\n</env>\n").unwrap();
        assert_eq!(found, pairs(&[("baseUrl", "https://acc.example.com"), ("db.host", "db1"), ("db.port", "5432"), ("note", "a < b"), ("empty", "")]));
    }

    #[test]
    fn lists_repeats_and_broken_files_are_refused() {
        assert!(read_text("list.yaml", "hosts: [a, b]\n").unwrap_err().contains("holds a list at `hosts`"));
        assert!(read_text("top.yaml", "- a\n").unwrap_err().contains("mapping"));
        assert!(read_text("bad.yaml", "a: [\n").unwrap_err().contains("not valid YAML"));
        assert!(read_text("bad.xml", "<env><a></env>").unwrap_err().contains("not valid XML"));
        assert!(read_text("twice.xml", "<env><a>1</a><a>2</a></env>").unwrap_err().contains("more than once"));
        assert!(read(Path::new("/nonexistent/bt/values.yaml")).unwrap_err().contains("cannot be read"));
        assert_eq!(kind("data/users.CSV"), Some(Kind::Csv));
        assert_eq!(kind("data/users.txt"), None);
    }
}

//! Checks on extractors.

use super::*;

impl Checker<'_> {
    pub(super) fn extract(&mut self, file: usize, here: &[String], name: &str, e: &Extract) {
        self.define(file, here, name);
        let sources = [("regex", e.regex.is_some()), ("jsonpath", e.jsonpath.is_some()), ("header", e.header.is_some()), ("css", e.css.is_some()), ("xpath", e.xpath.is_some()), ("boundary", e.boundary.is_some())];
        let given: Vec<&str> = sources.iter().filter(|(_, set)| *set).map(|(key, _)| *key).collect();
        match given.len() {
            0 => self.error(file, here, "extract-source", "an extractor needs one of `regex`, `jsonpath`, `header`, `css`, `xpath`, `boundary`"),
            1 => {}
            _ => self.error(file, here, "extract-source", format!("an extractor takes one source; found {}", given.join(", "))),
        }
        if let Some(pattern) = &e.regex {
            self.regex(file, &at(here, &["regex"]), pattern);
            match &e.group {
                None | Some(Scalar::Number(_)) => {}
                Some(_) => self.error(file, &at(here, &["group"]), "out-of-range", "with `regex`, `group` is the number of a capture group"),
            }
        }
        for (key, value) in [("jsonpath", &e.jsonpath), ("header", &e.header), ("css", &e.css), ("xpath", &e.xpath), ("default", &e.default)] {
            if let Some(text) = value {
                self.text(file, &at(here, &[key]), text);
            }
        }
        if let Some(path) = &e.jsonpath
            && !path.starts_with('$') {
                self.error(file, &at(here, &["jsonpath"]), "jsonpath", format!("a JSONPath starts with `$`, for example `$.id`; found `{path}`"));
            }
        match &e.which {
            None => {}
            Some(Scalar::Text(text)) if matches!(text.as_str(), "first" | "random" | "all") => {}
            Some(Scalar::Number(n)) if n.as_u64().is_some_and(|n| n >= 1) => {}
            Some(other) => self.error(file, &at(here, &["match"]), "out-of-range", format!("`match` is `first`, `random`, `all` or a number from 1; found `{}`", other.as_text())),
        }
    }
}

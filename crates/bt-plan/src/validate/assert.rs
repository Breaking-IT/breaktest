//! Checks on assertions.

use super::*;

impl Checker<'_> {
    pub(super) fn assert(&mut self, file: usize, here: &[String], a: &Assert) {
        let any = a.status.is_some() || a.contains.is_some() || a.not_contains.is_some() || a.regex.is_some() || a.jsonpath.is_some() || a.max_duration.is_some() || a.max_size.is_some();
        if !any {
            self.error(file, here, "empty-assert", "this check tests nothing; give for example `status: 200`");
        }
        let codes: Vec<u16> = match &a.status {
            Some(StatusCheck::One(code)) => vec![*code],
            Some(StatusCheck::Any(codes)) => codes.clone(),
            None => Vec::new(),
        };
        for code in codes {
            if !(100..=599).contains(&code) {
                self.error(file, &at(here, &["status"]), "out-of-range", format!("{code} is not an HTTP status code"));
            }
        }
        for (key, value) in [("contains", &a.contains), ("notContains", &a.not_contains), ("jsonpath", &a.jsonpath)] {
            if let Some(text) = value {
                self.text(file, &at(here, &[key]), text);
            }
        }
        if let Some(pattern) = &a.regex {
            self.regex(file, &at(here, &["regex"]), pattern);
        }
        if let Some(path) = &a.jsonpath
            && !path.starts_with('$') {
                self.error(file, &at(here, &["jsonpath"]), "jsonpath", format!("a JSONPath starts with `$`, for example `$.id`; found `{path}`"));
            }
        if let Some(expected) = &a.equals {
            self.scalar(file, &at(here, &["equals"]), expected);
            if a.jsonpath.is_none() {
                self.error(file, &at(here, &["equals"]), "empty-assert", "`equals` compares the value selected by `jsonpath`; add `jsonpath`");
            }
        }
    }
}

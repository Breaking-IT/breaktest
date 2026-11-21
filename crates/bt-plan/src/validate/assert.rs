//! Checks on assertions.

use super::*;

impl Checker<'_> {
    pub(super) fn assert(&mut self, file: usize, here: &[String], a: &Assert) {
        self.assert_inner(file, here, a, false);
    }

    fn assert_inner(&mut self, file: usize, here: &[String], a: &Assert, negated: bool) {
        let any = a.status.is_some()
            || a.header.is_some()
            || a.contains.is_some()
            || a.not_contains.is_some()
            || a.regex.is_some()
            || a.jsonpath.is_some()
            || a.equals.is_some()
            || a.size.is_some()
            || a.duration.is_some()
            || a.max_duration.is_some()
            || a.max_size.is_some()
            || a.not.is_some();
        if !any {
            let message = if negated {
                "`not` needs a check to negate, for example `not: { contains: \"Error\" }`"
            } else {
                "this check tests nothing; give for example `status: 200`"
            };
            self.error(file, here, "empty-assert", message);
        }
        if let Some(status) = &a.status {
            let codes = status.codes();
            if codes.is_empty() {
                self.error(
                    file,
                    &at(here, &["status"]),
                    "out-of-range",
                    "the list of accepted statuses is empty",
                );
            }
            for code in codes {
                if let Err(message) = code.range() {
                    self.error(file, &at(here, &["status"]), "out-of-range", message);
                }
            }
        }
        if let Some(header) = &a.header {
            let path = at(here, &["header"]);
            if header.name.trim().is_empty()
                || !header
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_graphic() && b != b':')
            {
                self.error(
                    file,
                    &at(&path, &["name"]),
                    "header-name",
                    format!("`{}` is not a header name", header.name),
                );
            }
            let given = [
                header.contains.is_some(),
                header.equals.is_some(),
                header.regex.is_some(),
            ]
            .iter()
            .filter(|g| **g)
            .count();
            if given > 1 {
                self.error(file, &path, "assert-header", "a header check takes one of `contains`, `equals` or `regex`; use one check per condition");
            }
            for (key, value) in [("contains", &header.contains), ("equals", &header.equals)] {
                if let Some(text) = value {
                    self.text(file, &at(&path, &[key]), text);
                }
            }
            if let Some(pattern) = &header.regex {
                self.regex(file, &at(&path, &["regex"]), pattern);
            }
        }
        for (key, value) in [
            ("contains", &a.contains),
            ("notContains", &a.not_contains),
            ("jsonpath", &a.jsonpath),
        ] {
            if let Some(text) = value {
                self.text(file, &at(here, &[key]), text);
            }
        }
        if let Some(pattern) = &a.regex {
            self.regex(file, &at(here, &["regex"]), pattern);
        }
        if let Some(path) = &a.jsonpath
            && !path.starts_with('$')
        {
            self.error(
                file,
                &at(here, &["jsonpath"]),
                "jsonpath",
                format!("a JSONPath starts with `$`, for example `$.id`; found `{path}`"),
            );
        }
        if let Some(expected) = &a.equals {
            self.scalar(file, &at(here, &["equals"]), expected);
        }
        if let Some(input) = &a.input {
            let path = at(here, &["in"]);
            self.input(file, &path, Some(input));
            if a.contains.is_none()
                && a.not_contains.is_none()
                && a.regex.is_none()
                && a.equals.is_none()
                && a.jsonpath.is_none()
            {
                self.error(file, &path, "assert-in", "`in` chooses the text for `contains`, `notContains`, `regex`, `equals` or `jsonpath`; this check has none of them");
            }
            if a.jsonpath.is_some()
                && matches!(
                    input,
                    Input::Named(
                        InputName::Headers
                            | InputName::Status
                            | InputName::Url
                            | InputName::RequestHeaders
                    )
                )
            {
                self.error(
                    file,
                    &path,
                    "assert-in",
                    format!("`jsonpath` reads JSON; {} is not JSON", input.describe()),
                );
            }
        }
        if let Some(size) = &a.size {
            let path = at(here, &["size"]);
            if size.min.is_none() && size.max.is_none() {
                self.error(
                    file,
                    &path,
                    "empty-assert",
                    "`size` needs `min`, `max` or both",
                );
            }
            let mut bounds = [None, None];
            for (i, (key, value)) in [("min", &size.min), ("max", &size.max)]
                .into_iter()
                .enumerate()
            {
                if let Some(value) = value {
                    match value.bytes() {
                        Ok(bytes) => bounds[i] = Some(bytes),
                        Err(message) => self.error(file, &at(&path, &[key]), "size", message),
                    }
                }
            }
            if let [Some(min), Some(max)] = bounds
                && min > max
            {
                self.error(
                    file,
                    &path,
                    "out-of-range",
                    format!("`min` ({min} bytes) is larger than `max` ({max} bytes)"),
                );
            }
            if a.max_size.is_some() {
                self.error(
                    file,
                    &at(here, &["maxSize"]),
                    "assert-size",
                    "give `size` or the older `maxSize`, not both",
                );
            }
        }
        if let Some(duration) = &a.duration {
            if duration.max.is_none() {
                self.error(
                    file,
                    &at(here, &["duration"]),
                    "empty-assert",
                    "`duration` needs `max`, for example `duration: { max: \"2s\" }`",
                );
            }
            if a.max_duration.is_some() {
                self.error(
                    file,
                    &at(here, &["maxDuration"]),
                    "assert-duration",
                    "give `duration` or the older `maxDuration`, not both",
                );
            }
        }
        if let Some(inner) = &a.not {
            let path = at(here, &["not"]);
            if negated {
                self.error(
                    file,
                    &path,
                    "assert-not",
                    "`not` inside `not` cancels out; write the check itself",
                );
            }
            if inner.not_contains.is_some() {
                self.error(
                    file,
                    &at(&path, &["notContains"]),
                    "assert-not",
                    "`notContains` inside `not` cancels out; write `contains`",
                );
            }
            self.assert_inner(file, &path, inner, true);
        }
    }
}

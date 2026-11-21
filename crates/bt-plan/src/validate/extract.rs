//! Checks on extractors.

use super::*;

impl Checker<'_> {
    pub(super) fn extract(&mut self, file: usize, here: &[String], name: &str, e: &Extract) {
        self.define(file, here, name);
        let sources = [
            ("regex", e.regex.is_some()),
            ("jsonpath", e.jsonpath.is_some()),
            ("header", e.header.is_some()),
            ("css", e.css.is_some()),
            ("xpath", e.xpath.is_some()),
            ("boundary", e.boundary.is_some()),
        ];
        let given: Vec<&str> = sources
            .iter()
            .filter(|(_, set)| *set)
            .map(|(key, _)| *key)
            .collect();
        match given.len() {
            0 if e.from.is_some() => {}
            0 => self.error(file, here, "extract-source", "an extractor needs one of `regex`, `jsonpath`, `header`, `css`, `xpath`, `boundary`, or `from` alone to take a whole text"),
            1 => {}
            _ => self.error(file, here, "extract-source", format!("an extractor takes one source; found {}", given.join(", "))),
        }
        if e.from.is_some() && e.source.is_some() {
            self.error(
                file,
                &at(here, &["source"]),
                "extract-from",
                "give `from` or the older `source`, not both",
            );
        }
        self.input(file, &at(here, &["from"]), e.from.as_ref());
        let input = e.input();
        let structured = [
            ("jsonpath", e.jsonpath.is_some()),
            ("css", e.css.is_some()),
            ("xpath", e.xpath.is_some()),
        ];
        if let Input::Named(
            named @ (InputName::Headers
            | InputName::Status
            | InputName::Url
            | InputName::RequestHeaders),
        ) = &input
        {
            for (key, _) in structured.iter().filter(|(_, set)| *set) {
                self.error(file, &at(here, &["from"]), "extract-from", format!("`{key}` reads a document; {} is not one. Use `regex` or `boundary`, or `from: body` or a variable", input.describe()));
            }
            if e.header.is_some() && *named != InputName::RequestHeaders {
                self.error(file, &at(here, &["from"]), "extract-from", "`header` reads a response header by name; `from` applies only as `from: requestHeaders`, to read a sent header");
            }
        }
        if e.header.is_some() && matches!(input, Input::Variable(_)) {
            self.error(
                file,
                &at(here, &["from"]),
                "extract-from",
                "`header` reads a header by name, not a variable; use `regex` on the variable",
            );
        }
        if let Some(pattern) = &e.regex {
            self.regex(file, &at(here, &["regex"]), pattern);
            match &e.group {
                None | Some(Scalar::Number(_)) => {}
                Some(_) => self.error(
                    file,
                    &at(here, &["group"]),
                    "out-of-range",
                    "with `regex`, `group` is the number of a capture group",
                ),
            }
        }
        if let Some(template) = &e.template {
            if e.regex.is_none() {
                self.error(file, &at(here, &["template"]), "extract-template", "`template` builds a value from the groups of `regex`; add `regex` or drop `template`");
            }
            if e.group.is_some() {
                self.error(
                    file,
                    &at(here, &["template"]),
                    "extract-template",
                    "give `template` or `group`, not both",
                );
            }
            if !crate::pattern::parse_template(template)
                .iter()
                .any(|p| matches!(p, crate::pattern::TemplatePart::Group(_)))
            {
                self.error(
                    file,
                    &at(here, &["template"]),
                    "extract-template",
                    format!("the template `{template}` names no group; write groups as `$1$`"),
                );
            }
            self.text(file, &at(here, &["template"]), template);
        }
        for (key, value) in [
            ("jsonpath", &e.jsonpath),
            ("header", &e.header),
            ("css", &e.css),
            ("xpath", &e.xpath),
            ("default", &e.default),
        ] {
            if let Some(text) = value {
                self.text(file, &at(here, &[key]), text);
            }
        }
        if let Some(path) = &e.jsonpath
            && !path.starts_with('$')
        {
            self.error(
                file,
                &at(here, &["jsonpath"]),
                "jsonpath",
                format!("a JSONPath starts with `$`, for example `$.id`; found `{path}`"),
            );
        }
        if e.xpath.is_none() {
            if !e.namespaces.is_empty() {
                self.error(
                    file,
                    &at(here, &["namespaces"]),
                    "xpath-option",
                    "`namespaces` applies to `xpath` only",
                );
            }
            if e.fragment {
                self.error(
                    file,
                    &at(here, &["fragment"]),
                    "xpath-option",
                    "`fragment` applies to `xpath` only",
                );
            }
        }
        for prefix in e.namespaces.keys() {
            let ok = prefix.starts_with(|c: char| c.is_alphabetic() || c == '_')
                && prefix
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'));
            if !ok {
                self.error(file, &at(here, &["namespaces", prefix]), "xpath-option", format!("`{prefix}` is not a namespace prefix; a prefix is a name such as `soap`, without `:`"));
            }
        }
        let all = matches!(&e.which, Some(Scalar::Text(text)) if text == "all");
        match &e.which {
            None => {}
            Some(Scalar::Text(text)) if matches!(text.as_str(), "first" | "random" | "all") => {}
            Some(Scalar::Number(n)) if n.as_u64().is_some_and(|n| n >= 1) => {}
            Some(other) => self.error(
                file,
                &at(here, &["which"]),
                "out-of-range",
                format!(
                    "`which` is `first`, `random`, `all` or a number from 1; found `{}`",
                    other.as_text()
                ),
            ),
        }
        if e.required == Some(true) && e.default.is_some() {
            self.error(
                file,
                &at(here, &["required"]),
                "extract-required",
                "an extractor with a `default` never fails; drop `required: true` or the `default`",
            );
        }
        if e.compat.is_some() && !all {
            self.error(file, &at(here, &["compat"]), "extract-compat", "`compat: jmeterNames` writes `name_1`, `name_2`, … for `which: all`; add `which: all` or drop `compat`");
        }
        if e.compat.is_some() {
            for suffix in ["matchNr", "1"] {
                self.defined.insert(format!("{name}_{suffix}"));
            }
            // `name_2`, `name_3`, … are only known at run time; references to them are fine.
            self.dynamic_prefixes.push(format!("{name}_"));
        }
    }

    /// Checks an input of `from` or `in`.
    pub(super) fn input(&mut self, file: usize, path: &[String], input: Option<&Input>) {
        if let Some(Input::Variable(v)) = input {
            if template::is_name(&v.variable) {
                self.text(file, path, &format!("${{{}}}", v.variable));
            } else {
                self.error(
                    file,
                    path,
                    "variable-name",
                    format!("`{}` is not a variable name", v.variable),
                );
            }
        }
    }
}

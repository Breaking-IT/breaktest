//! The checks the emitter runs on an import before it prints it: what the TypeScript of a
//! request would carry into the project wrong. A converter that writes an extractor, a check or
//! a request option the engine rejects is found here, at the place in the plan, instead of when
//! the flow first runs. What the emitter leaves out of the TypeScript (hosts, proxies, auth,
//! encodings, disabled steps) is not checked.

use super::{Plan, Step};
use bt_plan::model::{
    Assert, Body, Extract, Input, InputName, Request, Scalar, ScriptRef, StructuredBody,
};
use bt_plan::template;

/// A problem at a place in the plan, for example `flows.main.steps[0].request.extract.token`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub path: String,
    pub message: String,
}

/// Every problem of the requests of `plan`, in the plan's order.
pub fn check(plan: &Plan) -> Vec<Problem> {
    let mut checker = Checker {
        plan,
        problems: Vec::new(),
    };
    for (id, flow) in &plan.flows {
        for (key, steps) in [
            ("setup", &flow.setup),
            ("steps", &flow.steps),
            ("teardown", &flow.teardown),
        ] {
            checker.steps(&at(&[], &["flows", id, key]), steps);
        }
    }
    for (id, fragment) in &plan.shared.transactions {
        checker.steps(
            &at(&[], &["shared", "transactions", id, "steps"]),
            &fragment.steps,
        );
    }
    checker.problems
}

fn at(base: &[String], more: &[&str]) -> Vec<String> {
    base.iter()
        .cloned()
        .chain(more.iter().map(|s| (*s).to_owned()))
        .collect()
}

struct Checker<'a> {
    plan: &'a Plan,
    problems: Vec<Problem>,
}

impl Checker<'_> {
    fn error(&mut self, path: &[String], message: impl Into<String>) {
        self.problems.push(Problem {
            path: bt_plan::diag::display_path(path),
            message: message.into(),
        });
    }

    fn steps(&mut self, base: &[String], steps: &[Step]) {
        for (i, step) in steps.iter().enumerate() {
            let here = at(base, &[&i.to_string(), step.kind()]);
            match step {
                // Written as a comment, never run.
                Step::Disabled(_) => {}
                Step::Request(request) => self.request(&here, request),
                Step::Once(steps) => self.steps(&here, steps),
                Step::If(branch) => {
                    self.steps(&at(&here, &["then"]), &branch.then);
                    self.steps(&at(&here, &["else"]), &branch.otherwise);
                }
                Step::Choose(choose) => {
                    for (i, option) in choose.options.iter().enumerate() {
                        self.steps(
                            &at(&here, &["options", &i.to_string(), "steps"]),
                            &option.steps,
                        );
                    }
                }
                other => {
                    for (key, steps) in other.blocks() {
                        self.steps(&at(&here, &[key]), steps);
                    }
                }
            }
        }
    }

    /// `${...}` syntax and the functions a text calls.
    fn text(&mut self, path: &[String], text: &str) {
        if let Err(message) = template::variables(text) {
            self.error(path, message);
        }
        for message in template::call_problems(text) {
            self.error(path, message);
        }
    }

    fn scalar(&mut self, path: &[String], value: &Scalar) {
        if let Scalar::Text(text) = value {
            self.text(path, text);
        }
    }

    fn json(&mut self, path: &[String], value: &serde_json::Value) {
        match value {
            serde_json::Value::String(text) => self.text(path, text),
            serde_json::Value::Array(items) => {
                for (i, item) in items.iter().enumerate() {
                    self.json(&at(path, &[&i.to_string()]), item);
                }
            }
            serde_json::Value::Object(map) => {
                for (key, item) in map {
                    self.json(&at(path, &[key]), item);
                }
            }
            _ => {}
        }
    }

    fn regex(&mut self, path: &[String], pattern: &str) {
        self.text(path, pattern);
        if !pattern.contains("${")
            && let Err(reason) = bt_plan::pattern::Pattern::new(pattern)
        {
            self.error(path, format!("not a valid regular expression: {reason}"));
        }
    }

    fn variable(&mut self, path: &[String], name: &str) {
        if !template::is_name(name) {
            self.error(path, format!("`{name}` is not a variable name; names use letters, digits and `_`, inside the name also `-` and `.`, and start with a letter or `_`"));
        }
    }

    fn script(&mut self, path: &[String], script: &ScriptRef) {
        match (&script.file, &script.inline) {
            (Some(_), Some(_)) => self.error(path, "give `file` or `inline`, not both"),
            (None, None) => self.error(path, "a script needs `file` or `inline`"),
            _ => {}
        }
    }

    fn request(&mut self, here: &[String], r: &Request) {
        match (&r.url, &r.path) {
            (None, None) => self.error(here, "a request needs `url` or `path`"),
            (Some(_), Some(_)) => {
                self.error(&at(here, &["path"]), "give `url` or `path`, not both")
            }
            (Some(url), None) => {
                self.text(&at(here, &["url"]), url);
                if !url.contains("${")
                    && !url.starts_with("http://")
                    && !url.starts_with("https://")
                {
                    self.error(&at(here, &["url"]), format!("`{url}` is not a full URL; it must start with http:// or https://, or use `path`"));
                }
            }
            (None, Some(path)) => self.text(&at(here, &["path"]), path),
        }
        if let Some(name) = &r.name {
            self.text(&at(here, &["name"]), name);
        }
        if let Some(id) = &r.id
            && (id.is_empty()
                || id.len() > 32
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
        {
            self.error(
                &at(here, &["id"]),
                format!(
                    "`{id}` is not a request id; it has letters, digits, `-` and `_`, at most 32"
                ),
            );
        }
        if let Some(method) = &r.method
            && (method.is_empty() || !method.bytes().all(|b| b.is_ascii_uppercase()))
        {
            self.error(
                &at(here, &["method"]),
                format!(
                    "`{method}` is not an HTTP method; write it in capitals, for example {}",
                    method.to_ascii_uppercase()
                ),
            );
        }
        for (name, value) in &r.query {
            self.scalar(&at(here, &["query", name]), value);
        }
        for (name, value) in &r.headers {
            self.text(&at(here, &["headers", name]), value);
        }
        for (i, name) in r.use_headers.iter().enumerate() {
            if !self.plan.shared.headers.contains_key(name) {
                self.error(
                    &at(here, &["useHeaders", &i.to_string()]),
                    format!("header set `{name}` does not exist"),
                );
            }
        }
        match &r.body {
            Some(Body::Text(text)) => self.text(&at(here, &["body"]), text),
            Some(Body::Structured(StructuredBody::Json(value))) => {
                self.json(&at(here, &["body", "json"]), value)
            }
            Some(Body::Structured(StructuredBody::Form(fields))) => {
                for (name, value) in fields {
                    self.scalar(&at(here, &["body", "form", name]), value);
                }
            }
            Some(Body::Structured(StructuredBody::File(_))) | None => {}
            Some(Body::Structured(StructuredBody::Multipart(multipart))) => {
                let base = at(here, &["body", "multipart"]);
                if multipart.fields.is_empty() && multipart.files.is_empty() {
                    self.error(&base, "a multipart body needs `fields`, `files` or both");
                }
                for (name, value) in &multipart.fields {
                    self.scalar(&at(&base, &["fields", name]), value);
                }
                for (index, upload) in multipart.files.iter().enumerate() {
                    let part = at(&base, &["files", &index.to_string()]);
                    if upload.name.trim().is_empty() {
                        self.error(
                            &at(&part, &["name"]),
                            "an upload needs the name of its form field",
                        );
                    }
                    if let Some(filename) = &upload.filename {
                        self.text(&at(&part, &["filename"]), filename);
                    }
                }
            }
        }
        for (key, hooks) in [("before", &r.before), ("after", &r.after)] {
            for (i, hook) in hooks.iter().enumerate() {
                self.script(&at(here, &[key, &i.to_string(), "script"]), &hook.script);
            }
        }
        for (name, extract) in &r.extract {
            self.extract(&at(here, &["extract", name]), name, extract);
        }
        for (i, assert) in r.assert.iter().enumerate() {
            self.assert(&at(here, &["assert", &i.to_string()]), assert, false);
        }
    }

    /// An input of `from` or `in`.
    fn input(&mut self, path: &[String], input: Option<&Input>) {
        if let Some(Input::Variable(v)) = input {
            self.variable(path, &v.variable);
        }
    }

    fn extract(&mut self, here: &[String], name: &str, e: &Extract) {
        self.variable(here, name);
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
            0 => self.error(here, "an extractor needs one of `regex`, `jsonpath`, `header`, `css`, `xpath`, `boundary`, or `from` alone to take a whole text"),
            1 => {}
            _ => self.error(here, format!("an extractor takes one source; found {}", given.join(", "))),
        }
        let from = at(here, &["from"]);
        self.input(&from, e.from.as_ref());
        let input = e.input();
        if let Input::Named(
            named @ (InputName::Headers
            | InputName::Status
            | InputName::Url
            | InputName::RequestHeaders),
        ) = &input
        {
            for (key, set) in [
                ("jsonpath", e.jsonpath.is_some()),
                ("css", e.css.is_some()),
                ("xpath", e.xpath.is_some()),
            ] {
                if set {
                    self.error(&from, format!("`{key}` reads a document; {} is not one. Use `regex` or `boundary`, or `from: body` or a variable", input.describe()));
                }
            }
            if e.header.is_some() && *named != InputName::RequestHeaders {
                self.error(&from, "`header` reads a response header by name; `from` applies only as `from: requestHeaders`, to read a sent header");
            }
        }
        if e.header.is_some() && matches!(input, Input::Variable(_)) {
            self.error(
                &from,
                "`header` reads a header by name, not a variable; use `regex` on the variable",
            );
        }
        if let Some(pattern) = &e.regex {
            self.regex(&at(here, &["regex"]), pattern);
            if !matches!(e.group, None | Some(Scalar::Number(_))) {
                self.error(
                    &at(here, &["group"]),
                    "with `regex`, `group` is the number of a capture group",
                );
            }
        }
        if let Some(text) = &e.template {
            let path = at(here, &["template"]);
            if e.regex.is_none() {
                self.error(&path, "`template` builds a value from the groups of `regex`; add `regex` or drop `template`");
            }
            if e.group.is_some() {
                self.error(&path, "give `template` or `group`, not both");
            }
            if !bt_plan::pattern::parse_template(text)
                .iter()
                .any(|p| matches!(p, bt_plan::pattern::TemplatePart::Group(_)))
            {
                self.error(
                    &path,
                    format!("the template `{text}` names no group; write groups as `$1$`"),
                );
            }
            self.text(&path, text);
        }
        for (key, value) in [
            ("jsonpath", &e.jsonpath),
            ("header", &e.header),
            ("css", &e.css),
            ("xpath", &e.xpath),
            ("default", &e.default),
        ] {
            if let Some(text) = value {
                self.text(&at(here, &[key]), text);
            }
        }
        if let Some(path) = &e.jsonpath
            && !path.starts_with('$')
        {
            self.error(
                &at(here, &["jsonpath"]),
                format!("a JSONPath starts with `$`, for example `$.id`; found `{path}`"),
            );
        }
        if e.xpath.is_none() {
            if !e.namespaces.is_empty() {
                self.error(
                    &at(here, &["namespaces"]),
                    "`namespaces` applies to `xpath` only",
                );
            }
            if e.fragment {
                self.error(
                    &at(here, &["fragment"]),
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
                self.error(&at(here, &["namespaces", prefix]), format!("`{prefix}` is not a namespace prefix; a prefix is a name such as `soap`, without `:`"));
            }
        }
        let all = matches!(&e.which, Some(Scalar::Text(text)) if text == "all");
        match &e.which {
            None => {}
            Some(Scalar::Text(text)) if matches!(text.as_str(), "first" | "random" | "all") => {}
            Some(Scalar::Number(n)) if n.as_u64().is_some_and(|n| n >= 1) => {}
            Some(other) => self.error(
                &at(here, &["which"]),
                format!(
                    "`which` is `first`, `random`, `all` or a number from 1; found `{}`",
                    other.as_text()
                ),
            ),
        }
        if e.required == Some(true) && e.default.is_some() {
            self.error(
                &at(here, &["required"]),
                "an extractor with a `default` never fails; drop `required: true` or the `default`",
            );
        }
        if e.compat.is_some() && !all && e.regex.is_none() {
            self.error(&at(here, &["compat"]), "`compat: jmeterNames` writes `name_1`, `name_2`, … for `which: all`, or a regex's groups as `name_g1`, …; add `which: all` or drop `compat`");
        }
    }

    fn assert(&mut self, here: &[String], a: &Assert, negated: bool) {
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
            self.error(
                here,
                if negated {
                    "`not` needs a check to negate, for example `not: { contains: \"Error\" }`"
                } else {
                    "this check tests nothing; give for example `status: 200`"
                },
            );
        }
        if let Some(status) = &a.status {
            let path = at(here, &["status"]);
            let codes = status.codes();
            if codes.is_empty() {
                self.error(&path, "the list of accepted statuses is empty");
            }
            for code in codes {
                if let Err(message) = code.range() {
                    self.error(&path, message);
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
                    &at(&path, &["name"]),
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
                self.error(&path, "a header check takes one of `contains`, `equals` or `regex`; use one check per condition");
            }
            for (key, value) in [("contains", &header.contains), ("equals", &header.equals)] {
                if let Some(text) = value {
                    self.text(&at(&path, &[key]), text);
                }
            }
            if let Some(pattern) = &header.regex {
                self.regex(&at(&path, &["regex"]), pattern);
            }
        }
        for (key, value) in [
            ("contains", &a.contains),
            ("notContains", &a.not_contains),
            ("jsonpath", &a.jsonpath),
        ] {
            if let Some(text) = value {
                self.text(&at(here, &[key]), text);
            }
        }
        if let Some(pattern) = &a.regex {
            self.regex(&at(here, &["regex"]), pattern);
        }
        if let Some(path) = &a.jsonpath
            && !path.starts_with('$')
        {
            self.error(
                &at(here, &["jsonpath"]),
                format!("a JSONPath starts with `$`, for example `$.id`; found `{path}`"),
            );
        }
        if let Some(expected) = &a.equals {
            self.scalar(&at(here, &["equals"]), expected);
        }
        if let Some(input) = &a.input {
            let path = at(here, &["in"]);
            self.input(&path, Some(input));
            if a.contains.is_none()
                && a.not_contains.is_none()
                && a.regex.is_none()
                && a.equals.is_none()
                && a.jsonpath.is_none()
            {
                self.error(&path, "`in` chooses the text for `contains`, `notContains`, `regex`, `equals` or `jsonpath`; this check has none of them");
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
                    &path,
                    format!("`jsonpath` reads JSON; {} is not JSON", input.describe()),
                );
            }
        }
        if let Some(size) = &a.size {
            let path = at(here, &["size"]);
            if size.min.is_none() && size.max.is_none() {
                self.error(&path, "`size` needs `min`, `max` or both");
            }
            let mut bounds = [None, None];
            for (i, (key, value)) in [("min", &size.min), ("max", &size.max)]
                .into_iter()
                .enumerate()
            {
                if let Some(value) = value {
                    match value.bytes() {
                        Ok(bytes) => bounds[i] = Some(bytes),
                        Err(message) => self.error(&at(&path, &[key]), message),
                    }
                }
            }
            if let [Some(min), Some(max)] = bounds
                && min > max
            {
                self.error(
                    &path,
                    format!("`min` ({min} bytes) is larger than `max` ({max} bytes)"),
                );
            }
            if a.max_size.is_some() {
                self.error(
                    &at(here, &["maxSize"]),
                    "give `size` or the older `maxSize`, not both",
                );
            }
        }
        if let Some(duration) = &a.duration {
            if duration.max.is_none() {
                self.error(
                    &at(here, &["duration"]),
                    "`duration` needs `max`, for example `duration: { max: \"2s\" }`",
                );
            }
            if a.max_duration.is_some() {
                self.error(
                    &at(here, &["maxDuration"]),
                    "give `duration` or the older `maxDuration`, not both",
                );
            }
        }
        if let Some(inner) = &a.not {
            let path = at(here, &["not"]);
            if negated {
                self.error(
                    &path,
                    "`not` inside `not` cancels out; write the check itself",
                );
            }
            if inner.not_contains.is_some() {
                self.error(
                    &at(&path, &["notContains"]),
                    "`notContains` inside `not` cancels out; write `contains`",
                );
            }
            self.assert(&path, inner, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// What the check (or reading the data) says about a flow with one request.
    fn messages(request: serde_json::Value) -> Vec<String> {
        let plan = json!({"version": 3, "name": "Bad", "flows": {"main": {"steps": [{"request": request}]}}});
        match super::super::decode(&plan) {
            Ok(plan) => check(&plan)
                .into_iter()
                .map(|p| format!("{}: {}", p.path, p.message))
                .collect(),
            Err(error) => vec![error.to_string()],
        }
    }

    fn reports(extra: serde_json::Value, needle: &str) {
        let mut request = json!({"url": "http://localhost/x"});
        for (key, value) in extra.as_object().unwrap() {
            request[key] = value.clone();
        }
        let messages = messages(request);
        assert!(
            messages.iter().any(|m| m.contains(needle)),
            "expected `{needle}` in {messages:?}"
        );
    }

    /// What a converter can write wrong in an extractor or a check.
    #[test]
    fn check_reports_wrong_use() {
        reports(
            json!({"extract": {"a": {"regex": "x", "source": "body"}}}),
            "unknown key `source`",
        );
        reports(
            json!({"extract": {"a": {"jsonpath": "$.x", "from": "status"}}}),
            "`jsonpath` reads a document",
        );
        reports(
            json!({"extract": {"a": {"header": "X", "from": "headers"}}}),
            "`header` reads a response header by name",
        );
        reports(
            json!({"extract": {"a": {"regex": "x", "required": true, "default": ""}}}),
            "never fails",
        );
        reports(
            json!({"extract": {"a": {"jsonpath": "$.x", "compat": "jmeterNames"}}}),
            "add `which: all`",
        );
        reports(
            json!({"extract": {"a": {"regex": "x", "fragment": true}}}),
            "`fragment` applies to `xpath` only",
        );
        reports(
            json!({"extract": {"a": {"xpath": "//a", "namespaces": {"a:b": "urn:x"}}}}),
            "is not a namespace prefix",
        );
        reports(
            json!({"extract": {"a": {"jsonpath": "$.a", "template": "$1$"}}}),
            "add `regex` or drop `template`",
        );
        reports(
            json!({"extract": {"a": {"regex": "(x)", "template": "x"}}}),
            "names no group",
        );
        reports(
            json!({"extract": {"a": {"regex": "x", "which": "last"}}}),
            "`which` is `first`, `random`, `all`",
        );
        reports(
            json!({"extract": {"a": {"from": {"variable": "1bad"}}}}),
            "is not a variable name",
        );
        reports(json!({"extract": {"a": {}}}), "or `from` alone");
        reports(
            json!({"extract": {"a": {"regex": "(unclosed"}}}),
            "not a valid regular expression",
        );
        reports(
            json!({"assert": [{"status": "6xx"}]}),
            "is not a status code or a class",
        );
        reports(
            json!({"assert": [{"status": 999}]}),
            "999 is not an HTTP status code",
        );
        reports(
            json!({"assert": [{"in": "headers", "status": 200}]}),
            "`in` chooses the text",
        );
        reports(
            json!({"assert": [{"jsonpath": "$.a", "in": "status"}]}),
            "`jsonpath` reads JSON",
        );
        reports(
            json!({"assert": [{"header": {"name": "Bad Name"}}]}),
            "is not a header name",
        );
        reports(
            json!({"assert": [{"header": {"name": "X", "contains": "a", "equals": "b"}}]}),
            "takes one of `contains`, `equals` or `regex`",
        );
        reports(
            json!({"assert": [{"size": {"min": "2MB", "max": "1KB"}}]}),
            "is larger than `max`",
        );
        reports(
            json!({"assert": [{"size": {"max": "2 parsecs"}}]}),
            "is not a size",
        );
        reports(
            json!({"assert": [{"size": {}}]}),
            "`size` needs `min`, `max`",
        );
        reports(
            json!({"assert": [{"duration": {}}]}),
            "`duration` needs `max`",
        );
        reports(
            json!({"assert": [{"not": {"not": {"status": 200}}}]}),
            "`not` inside `not`",
        );
        reports(json!({"assert": [{"not": {}}]}), "`not` needs a check");
    }

    #[test]
    fn problems_name_their_place_and_a_sound_request_has_none() {
        let found =
            messages(json!({"path": "/x", "method": "post", "extract": {"2bad": {"header": "X"}}}));
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(
            found[0]
                .starts_with("flows.main.steps[0].request.method: `post` is not an HTTP method"),
            "{found:?}"
        );
        assert!(
            found[1].starts_with(
                "flows.main.steps[0].request.extract.2bad: `2bad` is not a variable name"
            ),
            "{found:?}"
        );
        let sound = json!({"path": "/x", "extract": {"id": {"regex": "id=(\\d+)"}}, "assert": [{"status": 200}]});
        assert_eq!(messages(sound), Vec::<String>::new());
    }
}

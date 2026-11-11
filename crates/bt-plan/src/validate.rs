//! Static checks: everything that can be found wrong with a plan without running it.

use crate::diag::Severity;
use crate::duration::parse_rate;
use crate::load::Loaded;
use crate::model::*;
use crate::template;
use std::collections::BTreeSet;

struct Checker<'a> {
    loaded: &'a mut Loaded,
    plan: &'a Plan,
    /// Variables some step, profile or data file sets.
    defined: BTreeSet<String>,
    /// Variables referred to, with where.
    used: Vec<(usize, Vec<String>, String)>,
    /// Scripts can set any variable, so unknown names are not reported once one exists.
    has_script: bool,
}

fn at(base: &[String], more: &[&str]) -> Vec<String> {
    base.iter().cloned().chain(more.iter().map(|s| (*s).to_owned())).collect()
}

pub fn validate(loaded: &mut Loaded) {
    let Some(plan) = loaded.plan.clone() else { return };
    let fragments: Vec<(usize, Fragment)> = loaded.fragments.values().cloned().collect();
    let mut c = Checker { loaded, plan: &plan, defined: BTreeSet::new(), used: Vec::new(), has_script: false };

    if plan.version != 2 {
        c.error(0, &at(&[], &["version"]), "unsupported-version", format!("this is plan format version 2; found version {}", plan.version));
    }
    if plan.flows.is_empty() {
        c.error(0, &at(&[], &["flows"]), "no-flows", "a plan needs at least one flow");
    }
    c.defaults();
    c.profiles();
    for (id, flow) in &plan.flows {
        let base = at(&[], &["flows", id, "steps"]);
        if flow.steps.is_empty() {
            c.warning(0, &base, "empty-steps", format!("flow `{id}` has no steps"));
        }
        c.steps(0, &base, &flow.steps);
    }
    for (file, fragment) in &fragments {
        c.steps(*file, &at(&[], &["steps"]), &fragment.steps);
    }
    c.scenarios();
    c.unknown_variables();
}

impl Checker<'_> {
    fn error(&mut self, file: usize, path: &[String], code: &'static str, message: impl Into<String>) {
        self.loaded.report(Severity::Error, code, file, path, message);
    }

    fn warning(&mut self, file: usize, path: &[String], code: &'static str, message: impl Into<String>) {
        self.loaded.report(Severity::Warning, code, file, path, message);
    }

    /// Checks `${...}` syntax and remembers which variables the text uses.
    fn text(&mut self, file: usize, path: &[String], text: &str) {
        match template::variables(text) {
            Ok(names) => self.used.extend(names.into_iter().map(|name| (file, path.to_vec(), name))),
            Err(message) => self.error(file, path, "template", message),
        }
    }

    fn scalar(&mut self, file: usize, path: &[String], value: &Scalar) {
        if let Scalar::Text(text) = value {
            self.text(file, path, text);
        }
    }

    fn define(&mut self, file: usize, path: &[String], name: &str) {
        if template::is_name(name) {
            self.defined.insert(name.to_owned());
        } else {
            self.error(file, path, "variable-name", format!("`{name}` is not a variable name; names use letters, digits and `_` and do not start with a digit"));
        }
    }

    fn file_exists(&mut self, file: usize, path: &[String], relative: &str, what: &str) -> Option<std::path::PathBuf> {
        if relative.contains("${") {
            self.text(file, path, relative);
            return None;
        }
        let target = self.loaded.dir_of(file).join(relative);
        if target.is_file() {
            Some(target)
        } else {
            self.error(file, path, "missing-file", format!("{what} `{relative}` does not exist (looked for {})", target.display()));
            None
        }
    }

    fn defaults(&mut self) {
        let plan = self.plan;
        if let Some(url) = &plan.defaults.http.base_url {
            self.text(0, &at(&[], &["defaults", "http", "baseUrl"]), url);
        }
        let http = &plan.defaults.http;
        let base = at(&[], &["defaults", "http"]);
        if let Some(address) = &http.source_address
            && address.parse::<std::net::IpAddr>().is_err()
        {
            self.error(0, &at(&base, &["sourceAddress"]), "address", format!("`{address}` is not an IP address"));
        }
        for (host, address) in &http.hosts {
            if address.parse::<std::net::IpAddr>().is_err() {
                self.error(0, &at(&base, &["hosts", host]), "address", format!("`{address}` is not an IP address; `hosts` maps a name to an address"));
            }
        }
        if let Some(proxy) = &http.proxy {
            self.text(0, &at(&base, &["proxy", "url"]), &proxy.url);
            if !proxy.url.contains("${") && !proxy.url.starts_with("http://") {
                self.error(0, &at(&base, &["proxy", "url"]), "proxy", format!("`{}` is not a proxy address; write for example http://proxy.example.com:3128", proxy.url));
            }
        }
        for (index, auth) in http.auth.iter().enumerate() {
            let entry = at(&base, &["auth", &index.to_string()]);
            for (key, value) in [("url", &auth.url), ("username", &auth.username), ("password", &auth.password)] {
                self.text(0, &at(&entry, &[key]), value);
            }
            if !auth.url.contains("${") && !auth.url.starts_with("http://") && !auth.url.starts_with("https://") {
                self.error(0, &at(&entry, &["url"]), "auth", "`url` is the start of the URLs these credentials are for; it must begin with http:// or https://");
            }
        }
        if let Some(certificate) = &http.client_certificate {
            self.file_exists(0, &at(&base, &["clientCertificate", "cert"]), &certificate.cert, "certificate file");
            self.file_exists(0, &at(&base, &["clientCertificate", "key"]), &certificate.key, "key file");
        }
        for (name, value) in &plan.defaults.headers {
            self.text(0, &at(&[], &["defaults", "headers", name]), value);
        }
        for (profile, headers) in &plan.header_profiles {
            for (name, value) in headers {
                self.text(0, &at(&[], &["headerProfiles", profile, name]), value);
            }
        }
    }

    fn profiles(&mut self) {
        let plan = self.plan;
        let defaults: Vec<&String> = plan.profiles.iter().filter(|(_, p)| p.default).map(|(name, _)| name).collect();
        if defaults.len() > 1 {
            let names = defaults.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
            self.error(0, &at(&[], &["profiles", defaults[1], "default"]), "several-default-profiles", format!("only one profile can be the default; {names} all are"));
        }
        let mut all = BTreeSet::new();
        for (name, profile) in &plan.profiles {
            for variable in profile.variables.keys() {
                self.define(0, &at(&[], &["profiles", name, "variables", variable]), variable);
                all.insert(variable.clone());
            }
        }
        for (name, profile) in &plan.profiles {
            let missing: Vec<String> = all.iter().filter(|v| !profile.variables.contains_key(*v)).map(|v| format!("`{v}`")).collect();
            if !missing.is_empty() {
                self.warning(0, &at(&[], &["profiles", name]), "profile-missing-variable", format!("profile `{name}` does not set {}, which other profiles do", missing.join(", ")));
            }
        }
    }

    fn steps(&mut self, file: usize, base: &[String], steps: &[Step]) {
        for (index, step) in steps.iter().enumerate() {
            let here = at(base, &[&index.to_string(), step.kind()]);
            match step {
                Step::Disabled(_) => {},
                Step::Request(request) => self.request(file, &here, request),
                Step::Transaction(t) => {
                    if t.name.trim().is_empty() {
                        self.error(file, &at(&here, &["name"]), "empty-name", "a transaction needs a name; it is what the results show");
                    }
                    self.text(file, &at(&here, &["name"]), &t.name);
                    for (key, value) in [("delay", &t.delay), ("pacing", &t.pacing)] {
                        if let Some(value) = value { self.think(file, &at(&here, &[key]), value); }
                    }
                    if t.steps.is_empty() {
                        self.warning(file, &here, "empty-steps", format!("transaction `{}` has no steps", t.name));
                    }
                    self.steps(file, &at(&here, &["steps"]), &t.steps);
                }
                Step::Parallel(p) => {
                    if p.max_concurrency == Some(0) {
                        self.error(file, &at(&here, &["maxConcurrency"]), "out-of-range", "`maxConcurrency` must be at least 1");
                    }
                    self.steps(file, &at(&here, &["steps"]), &p.steps);
                }
                Step::Repeat(r) => {
                    let path = at(&here, &["count"]);
                    match &r.count {
                        Scalar::Number(n) if n.as_u64().is_none() => self.error(file, &path, "out-of-range", format!("`count` must be a whole number of 0 or more; found {n}")),
                        Scalar::Number(_) => {}
                        Scalar::Text(text) => {
                            self.text(file, &path, text);
                            if !text.contains("${") && text.trim().parse::<u64>().is_err() {
                                self.error(file, &path, "out-of-range", format!("`count` must be a number or a `${{variable}}`; found `{text}`"));
                            }
                        }
                        Scalar::Bool(_) => self.error(file, &path, "out-of-range", "`count` must be a number or a `${variable}`"),
                    }
                    self.steps(file, &at(&here, &["steps"]), &r.steps);
                }
                Step::While(w) => {
                    if w.condition.trim().is_empty() {
                        self.error(file, &at(&here, &["condition"]), "empty-condition", "`condition` is empty");
                    }
                    self.steps(file, &at(&here, &["steps"]), &w.steps);
                }
                Step::If(branch) => {
                    if branch.condition.trim().is_empty() {
                        self.error(file, &at(&here, &["condition"]), "empty-condition", "`condition` is empty");
                    }
                    self.steps(file, &at(&here, &["then"]), &branch.then);
                    self.steps(file, &at(&here, &["else"]), &branch.otherwise);
                }
                Step::ForEach(each) => {
                    self.define(file, &at(&here, &["as"]), &each.variable);
                    match &each.items {
                        ForEachItems::Variable(text) => {
                            let path = at(&here, &["in"]);
                            self.text(file, &path, text);
                            let single = matches!(template::parse(text).as_deref(), Ok([template::Segment::Variable(_)]));
                            if !single {
                                self.error(file, &path, "for-each-source", "`in` must be a list or exactly one `${variable}`");
                            }
                        }
                        ForEachItems::List(values) => {
                            for (i, value) in values.iter().enumerate() {
                                self.scalar(file, &at(&here, &["in", &i.to_string()]), value);
                            }
                        }
                    }
                    self.steps(file, &at(&here, &["steps"]), &each.steps);
                }
                Step::Include(_) => {}
                Step::Think(think) => self.think(file, &here, think),
                Step::Csv(csv) => self.csv(file, &here, csv),
                Step::Set(values) => {
                    for (name, value) in values {
                        let path = at(&here, &[name]);
                        self.define(file, &path, name);
                        self.text(file, &path, value);
                    }
                }
                Step::Script(script) => self.script(file, &here, script),
            }
        }
    }

    fn think(&mut self, file: usize, here: &[String], think: &Think) {
        match think {
            Think::Fixed(_) => {},
            Think::Template(value) => {
                if !value.contains("${") { self.error(file, here, "think-duration", "think time must be a duration or a variable template"); }
                self.text(file, here, value);
            },
            Think::Shaped(delay) => self.delay(file, here, delay),
            Think::Dynamic(delay) => {
                let range = match delay { DynamicDelay::Random(r) | DynamicDelay::Gaussian(r) => r };
                for (key, value) in [("min", &range.min), ("max", &range.max)] {
                    if !value.contains("${") && crate::duration::parse(value).is_err() { self.error(file, here, "think-duration", format!("invalid {key} duration: {value}")); }
                    self.text(file, here, value);
                }
            }
        }
    }

    fn delay(&mut self, file: usize, base: &[String], delay: &ShapedDelay) {
        let (key, range) = match delay {
            ShapedDelay::Random(range) => ("random", range),
            ShapedDelay::Gaussian(range) => ("gaussian", range),
            ShapedDelay::Fixed(_) => return,
        };
        if range.min > range.max {
            self.error(file, &at(base, &[key]), "out-of-range", "`min` is larger than `max`");
        }
    }

    fn csv(&mut self, file: usize, here: &[String], csv: &Csv) {
        let delimiter = csv.delimiter.clone().unwrap_or_else(|| ",".to_owned());
        if delimiter.chars().count() != 1 {
            self.error(file, &at(here, &["delimiter"]), "out-of-range", "`delimiter` must be a single character");
        }
        let found = self.file_exists(file, &at(here, &["file"]), &csv.file, "CSV file");
        if csv.variables.is_empty() {
            // The first row names the columns.
            if let Some(path) = found {
                let first = std::fs::read_to_string(&path).ok().and_then(|text| text.lines().next().map(str::to_owned)).unwrap_or_default();
                for column in first.split(delimiter.as_str()) {
                    let column = column.trim().trim_matches('"');
                    self.define(file, &at(here, &["file"]), column);
                }
            }
        } else {
            for (i, name) in csv.variables.iter().enumerate() {
                self.define(file, &at(here, &["variables", &i.to_string()]), name);
            }
        }
    }

    fn script(&mut self, file: usize, here: &[String], script: &ScriptRef) {
        self.has_script = true;
        match (&script.file, &script.inline) {
            (Some(_), Some(_)) => self.error(file, here, "script-source", "give `file` or `inline`, not both"),
            (None, None) => self.error(file, here, "script-source", "a script needs `file` or `inline`"),
            (Some(path), None) => {
                self.file_exists(file, &at(here, &["file"]), path, "script file");
            }
            (None, Some(code)) => {
                if code.trim().is_empty() {
                    self.warning(file, &at(here, &["inline"]), "empty-script", "the script is empty");
                }
            }
        }
    }

    fn request(&mut self, file: usize, here: &[String], r: &Request) {
        let plan = self.plan;
        match (&r.url, &r.path) {
            (None, None) => self.error(file, here, "request-target", "a request needs `url` or `path`"),
            (Some(_), Some(_)) => self.error(file, &at(here, &["path"]), "request-target", "give `url` or `path`, not both"),
            (Some(url), None) => {
                self.text(file, &at(here, &["url"]), url);
                if !url.contains("${") && !url.starts_with("http://") && !url.starts_with("https://") {
                    self.error(file, &at(here, &["url"]), "request-target", format!("`{url}` is not a full URL; it must start with http:// or https://, or use `path`"));
                }
            }
            (None, Some(path)) => {
                self.text(file, &at(here, &["path"]), path);
                if plan.defaults.http.base_url.is_none() {
                    self.error(file, &at(here, &["path"]), "no-base-url", "`path` needs `defaults.http.baseUrl`; set it, or give a full `url`");
                } else if !path.starts_with('/') && !path.starts_with("${") {
                    self.warning(file, &at(here, &["path"]), "request-target", format!("`{path}` does not start with `/`"));
                }
            }
        }
        if let Some(name) = &r.name {
            self.text(file, &at(here, &["name"]), name);
        }
        if let Some(label) = &r.encoding {
            if encoding_rs::Encoding::for_label(label.as_bytes()).is_none() {
                self.error(file, &at(here, &["encoding"]), "encoding", format!("`{label}` is not a known character set; write for example UTF-8, ISO-8859-1 or windows-1252"));
            }
        }
        if let Some(method) = &r.method
            && (method.is_empty() || !method.bytes().all(|b| b.is_ascii_uppercase())) {
                self.error(file, &at(here, &["method"]), "method", format!("`{method}` is not an HTTP method; write it in capitals, for example {}", method.to_ascii_uppercase()));
            }
        for (name, value) in &r.query {
            self.scalar(file, &at(here, &["query", name]), value);
        }
        for (name, value) in &r.headers {
            self.text(file, &at(here, &["headers", name]), value);
        }
        for (i, name) in r.use_headers.iter().enumerate() {
            if !plan.header_profiles.contains_key(name) {
                let known = plan.header_profiles.keys().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ");
                let hint = if known.is_empty() { "no `headerProfiles` are defined".to_owned() } else { format!("defined: {known}") };
                self.error(file, &at(here, &["useHeaders", &i.to_string()]), "unknown-header-profile", format!("header profile `{name}` does not exist; {hint}"));
            }
        }
        match &r.body {
            Some(Body::Text(text)) => self.text(file, &at(here, &["body"]), text),
            Some(Body::Structured(StructuredBody::Json(value))) => self.json(file, &at(here, &["body", "json"]), value),
            Some(Body::Structured(StructuredBody::Form(fields))) => {
                for (name, value) in fields {
                    self.scalar(file, &at(here, &["body", "form", name]), value);
                }
            }
            Some(Body::Structured(StructuredBody::File(path))) => {
                self.file_exists(file, &at(here, &["body", "file"]), path, "body file");
            }
            Some(Body::Structured(StructuredBody::Multipart(multipart))) => {
                let base = at(here, &["body", "multipart"]);
                if multipart.fields.is_empty() && multipart.files.is_empty() {
                    self.error(file, &base, "empty-body", "a multipart body needs `fields`, `files` or both");
                }
                for (name, value) in &multipart.fields {
                    self.scalar(file, &at(&base, &["fields", name]), value);
                }
                for (index, upload) in multipart.files.iter().enumerate() {
                    let part = at(&base, &["files", &index.to_string()]);
                    if upload.name.trim().is_empty() {
                        self.error(file, &at(&part, &["name"]), "empty-name", "an upload needs the name of its form field");
                    }
                    self.file_exists(file, &at(&part, &["file"]), &upload.file, "upload file");
                    if let Some(filename) = &upload.filename {
                        self.text(file, &at(&part, &["filename"]), filename);
                    }
                }
            }
            None => {}
        }
        for (key, hooks) in [("before", &r.before), ("after", &r.after)] {
            for (i, hook) in hooks.iter().enumerate() {
                self.script(file, &at(here, &[key, &i.to_string(), "script"]), &hook.script);
            }
        }
        for (name, extract) in &r.extract {
            self.extract(file, &at(here, &["extract", name]), name, extract);
        }
        for (i, assert) in r.assert.iter().enumerate() {
            self.assert(file, &at(here, &["assert", &i.to_string()]), assert);
        }
    }

    fn json(&mut self, file: usize, path: &[String], value: &serde_json::Value) {
        match value {
            serde_json::Value::String(text) => self.text(file, path, text),
            serde_json::Value::Array(items) => {
                for (i, item) in items.iter().enumerate() {
                    self.json(file, &at(path, &[&i.to_string()]), item);
                }
            }
            serde_json::Value::Object(map) => {
                for (key, item) in map {
                    self.json(file, &at(path, &[key]), item);
                }
            }
            _ => {}
        }
    }

    fn regex(&mut self, file: usize, path: &[String], pattern: &str) {
        self.text(file, path, pattern);
        if !pattern.contains("${")
            && let Err(e) = regex::Regex::new(pattern) {
                let reason = e.to_string();
                let reason = reason.lines().last().unwrap_or("invalid").trim().trim_start_matches("error: ").to_owned();
                self.error(file, path, "regex", format!("not a valid regular expression: {reason}"));
            }
    }

    fn extract(&mut self, file: usize, here: &[String], name: &str, e: &Extract) {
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

    fn assert(&mut self, file: usize, here: &[String], a: &Assert) {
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

    fn scenarios(&mut self) {
        let plan = self.plan;
        if plan.scenarios.is_empty() {
            self.warning(0, &[], "no-scenarios", "the plan has no scenarios, so there is no load to run; flows can still be validated");
            return;
        }
        let enabled: Vec<&String> = plan.scenarios.iter().filter(|(_, s)| s.enabled).map(|(id, _)| id).collect();
        if enabled.len() > 1 {
            let names = enabled.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
            self.warning(0, &at(&[], &["scenarios", enabled[1]]), "several-enabled-scenarios", format!("{names} are all enabled; a run then needs `--scenario`. Set `enabled: false` on the others"));
        }
        let has_default_profile = plan.profiles.values().any(|p| p.default) || plan.profiles.len() == 1;
        for (id, scenario) in &plan.scenarios {
            let base = at(&[], &["scenarios", id, "workloads"]);
            if scenario.workloads.is_empty() {
                self.error(0, &base, "empty-scenario", format!("scenario `{id}` has no workloads"));
            }
            let mut names = BTreeSet::new();
            for (i, w) in scenario.workloads.iter().enumerate() {
                let here = at(&base, &[&i.to_string()]);
                match plan.flows.get(&w.flow) {
                    Some(_) => {}
                    None => {
                        let known = plan.flows.keys().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ");
                        self.error(0, &at(&here, &["flow"]), "unknown-flow", format!("flow `{}` does not exist; defined: {known}", w.flow));
                    }
                }
                let name = w.name.clone().unwrap_or_else(|| plan.flows.get(&w.flow).and_then(|f| f.name.clone()).unwrap_or_else(|| w.flow.clone()));
                if !names.insert(name.clone()) {
                    self.error(0, &here, "duplicate-workload-name", format!("two workloads in scenario `{id}` are called `{name}`; give one a `name` so their results stay apart"));
                }
                match &w.profile {
                    Some(profile) if profile.contains("${") => self.text(0, &at(&here, &["profile"]), profile),
                    Some(profile) if !plan.profiles.contains_key(profile) => {
                        let known = plan.profiles.keys().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ");
                        self.error(0, &at(&here, &["profile"]), "unknown-profile", format!("profile `{profile}` does not exist; defined: {known}"));
                    }
                    Some(_) => {}
                    None if !plan.profiles.is_empty() && !has_default_profile => {
                        self.error(0, &here, "no-default-profile", "this workload names no profile and no profile is marked `default: true`");
                    }
                    None => {}
                }
                self.workload(&here, w);
            }
        }
    }

    fn workload(&mut self, here: &[String], w: &Workload) {
        let model = w.model.unwrap_or(if w.rate.is_some() { WorkloadModel::Open } else { WorkloadModel::Closed });
        if let Some(pacing) = &w.pacing {
            self.delay(0, &at(here, &["pacing"]), pacing);
        }
        match model {
            WorkloadModel::Closed => {
                match w.users {
                    None => self.error(0, here, "workload", "a closed workload needs `users`; for arrivals at a rate, give `rate`"),
                    Some(0) => self.error(0, &at(here, &["users"]), "out-of-range", "`users` must be at least 1"),
                    Some(_) => {}
                }
                if w.duration.is_none() && w.iterations.is_none() {
                    self.error(0, here, "workload", "give `duration`, `iterations` or both, otherwise the workload never ends");
                }
                for (key, set) in [("rate", w.rate.is_some()), ("arrivals", w.arrivals.is_some()), ("maxUsers", w.max_users.is_some())] {
                    if set {
                        self.error(0, &at(here, &[key]), "workload", format!("`{key}` belongs to the open model; remove it or set `model: open`"));
                    }
                }
                if let (Some(ramp), Some(duration)) = (w.ramp_up, w.duration)
                    && ramp > duration {
                        self.error(0, &at(here, &["rampUp"]), "out-of-range", "`rampUp` is longer than `duration`, so not all users would start");
                    }
            }
            WorkloadModel::Open => {
                match &w.rate {
                    None => self.error(0, here, "workload", "an open workload needs `rate`, for example `rate: 6/min`"),
                    Some(rate) => {
                        if let Err(message) = parse_rate(rate) {
                            self.error(0, &at(here, &["rate"]), "rate", message);
                        }
                    }
                }
                if w.duration.is_none() {
                    self.error(0, here, "workload", "an open workload needs `duration`");
                }
                for (key, set) in [("users", w.users.is_some()), ("iterations", w.iterations.is_some()), ("pacing", w.pacing.is_some()), ("rampUp", w.ramp_up.is_some())] {
                    if set {
                        self.error(0, &at(here, &[key]), "workload", format!("`{key}` belongs to the closed model; remove it, or remove `rate` and `model: open`"));
                    }
                }
            }
        }
    }

    fn unknown_variables(&mut self) {
        if self.has_script {
            return;
        }
        let used = std::mem::take(&mut self.used);
        for (file, path, name) in used {
            if !self.defined.contains(&name) {
                self.warning(file, &path, "unknown-variable", format!("variable `{name}` is never set: no profile, extractor, CSV file or `set` step defines it"));
            }
        }
    }
}

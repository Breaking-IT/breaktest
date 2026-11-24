//! Requests: the call, its options, and the scripts and comments that stand around it.
use super::code::{Code, INDENT, line};
use super::steps::describe;
use super::text::{data_of, optional};
use super::{Emitter, Status, VARS, runs_with_vars, vars_block};
use crate::ir::Step;
use bt_plan::model::{Body, Request, ScriptRef, StructuredBody};
use bt_plan::ts_syntax::quote;
use serde_json::{Map, Value};

const RESPONSE_SHIM: &str = "const response: any = new Proxy({}, {get(_, key) { const target = received; if (key === 'body') return target.text(); if (key === 'time') return target.duration; if (key === 'ok') return !failed && target.ok; if (key === 'message') return failed ? message : ''; if (key === 'headers') return new Proxy({}, {get(_, name) { return target.header(String(name)); }}); const value = Reflect.get(target, key); return typeof value === 'function' ? value.bind(target) : value; }, set(_, key, value) { if (key === 'ok') { if (value !== false) throw new Error('Success overrides require manual conversion'); failed = true; return true; } if (key === 'message') { message = String(value); return true; } throw new Error('Unsupported response mutation'); }});";

/// `JSR223PostProcessor` as people say it: `JSR223 post-processor`.
fn element_label(class: &str) -> String {
    for prefix in ["JSR223", "BeanShell"] {
        if let Some(rest) = class.strip_prefix(prefix) {
            let rest = match rest {
                "Sampler" => "sampler",
                "PreProcessor" => "pre-processor",
                "PostProcessor" => "post-processor",
                "Assertion" => "assertion",
                "Timer" => "timer",
                "Listener" => "listener",
                other => other,
            };
            return format!("{prefix} {rest}");
        }
    }
    class.to_owned()
}

impl Emitter<'_> {
    /// The element a script reference came from, and how to name it in a comment.
    pub(super) fn script(&self, script: &ScriptRef) -> (String, String) {
        let file = script.file.as_deref().unwrap_or_default();
        match self.hints.scripts.get(file) {
            Some(hint) => (
                hint.element.clone(),
                format!(
                    "the {} \"{}\" ({}, {} line{}) from {}",
                    element_label(&hint.element),
                    hint.name,
                    hint.language,
                    hint.lines,
                    if hint.lines == 1 { "" } else { "s" },
                    hint.original
                ),
            ),
            None => ("script".into(), format!("the script {file}")),
        }
    }
}

impl Emitter<'_> {
    /// A request as the call and what has to stand around it.
    pub(super) fn request(&self, r: &Request) -> Result<RequestCall, String> {
        let (_, label) = describe(&Step::Request(r.clone()));
        let mut prelude = Vec::new();
        let mut after_code = String::new();
        self.path.borrow_mut().push(label);
        let hooks = (|| -> Result<(), String> {
            for hook in &r.before {
                let script = &hook.script;
                prelude.push(match script.inline.as_deref() {
                    Some(code) if code.contains("request") => Pre::Note(self.flag(Status::Todo, "before script", "translate this script, which ran before the request and changed it; a TypeScript request is written with what it sends", Some(code))),
                    Some(code) if runs_with_vars(code) => Pre::Script(code.to_owned()),
                    Some(code) => Pre::Note(self.flag(Status::Todo, "before script", "translate this script, which ran before the request; it is not valid TypeScript", Some(code))),
                    None => {
                        let (element, what) = self.script(script);
                        Pre::Note(self.flag(Status::Todo, &element, &format!("translate {what}; it ran before this request in JMeter"), None))
                    }
                });
            }
            for hook in &r.after {
                let script = &hook.script;
                match script.inline.as_deref() {
                    Some(code) if regex::Regex::new(r"response\s*\.\s*ok\s*=\s*true").unwrap().is_match(code) => prelude.push(Pre::Note(self.flag(Status::Todo, "after script", "translate this script, which ran after the request and could make a failed request pass; `sample.fail` in `after` only adds failures", Some(code)))),
                    Some(code) if bt_plan::typescript::parses(code, false) => {
                        after_code.push_str(code);
                        after_code.push('\n');
                    }
                    Some(code) => prelude.push(Pre::Note(self.flag(Status::Todo, "after script", "translate this script, which ran after the request; it is not valid TypeScript", Some(code)))),
                    None => {
                        let (element, what) = self.script(script);
                        let when = if element.ends_with("Assertion") { "it checked this request's response in JMeter: fail it with `sample.fail` in `after`" } else { "it ran after this request in JMeter: write it in `after(response, sample) { … }`" };
                        prelude.push(Pre::Note(self.flag(Status::Todo, &element, &format!("translate {what}; {when}"), None)));
                    }
                }
            }
            let left_out = [
                ("auth", optional(&r.auth)?),
                (
                    "hosts",
                    (!r.hosts.is_empty())
                        .then(|| data_of(&r.hosts))
                        .transpose()?,
                ),
                ("proxy", optional(&r.proxy)?),
                ("sourceAddress", optional(&r.source_address)?),
                ("encoding", optional(&r.encoding)?),
            ];
            for (key, value) in left_out {
                if let Some(value) = value {
                    let shown = if key == "auth" {
                        String::new()
                    } else {
                        format!(" `{value}`")
                    };
                    prelude.push(Pre::Note(self.flag(Status::LeftOut, &format!("request option {key}"), &format!("the request option `{key}`{shown}: a TypeScript request does not take it; set it on the profile"), None)));
                }
            }
            Ok(())
        })();
        self.path.borrow_mut().pop();
        hooks?;
        let method = r.method.clone().unwrap_or_else(|| "GET".into());
        let url = r
            .url
            .as_deref()
            .or(r.path.as_deref())
            .ok_or("Request has no URL/path")?;
        // Options in the order they are read: what it is, what it sends, what it expects.
        let mut options: Vec<(Option<String>, Code)> = Vec::new();
        if let Some(name) = &r.name {
            options.push((Some("name".into()), Code::Text(self.text(name)?)));
        }
        if let Some(id) = &r.id {
            options.push((Some("id".into()), Code::Text(self.text(id)?)));
        }
        if !r.query.is_empty() {
            options.push((Some("query".into()), self.value(&r.query)?));
        }
        if let Some(headers) = self.headers(&r.use_headers, &r.headers)? {
            options.push((Some("headers".into()), headers));
        }
        match &r.body {
            Some(Body::Structured(StructuredBody::Json(json))) => {
                options.push((Some("json".into()), self.data(json)?))
            }
            Some(body) => options.push((Some("body".into()), self.value(body)?)),
            None => {}
        }
        if !r.extract.is_empty() {
            options.push((Some("extract".into()), self.value(&r.extract)?));
        }
        if !r.assert.is_empty() {
            options.push((Some("check".into()), self.value(&r.assert)?));
        }
        for (key, value) in &passed_through(r, !after_code.is_empty())? {
            options.push((Some(key.clone()), self.data(value)?));
        }
        // The engine keeps what is extracted in `vu.vars`, before `after` runs.
        if !after_code.is_empty() {
            let mut code = format!(
                "after(received, sample) {{\n{INDENT}{VARS}\n{INDENT}let failed = false, message = \"After script marked request failed\";\n{INDENT}{RESPONSE_SHIM}\n{INDENT}try {{\n"
            );
            for part in after_code.lines() {
                code.push_str(&format!("{INDENT}{INDENT}{part}\n"));
            }
            code.push_str(&format!(
                "{INDENT}}} finally {{ if (failed) sample.fail(message); }}\n}}"
            ));
            options.push((None, Code::Text(code)));
        }
        let verb = method.to_ascii_lowercase();
        let target = self.text(url)?;
        let head = if ["get", "post", "put", "patch", "delete"].contains(&verb.as_str())
            && method.chars().all(|c| c.is_ascii_uppercase())
        {
            format!("vu.{verb}({target}")
        } else {
            format!("vu.request({}, {target}", quote(&method))
        };
        let options = (!options.is_empty()).then_some(Code::Object(options));
        Ok(RequestCall {
            head,
            options,
            prelude,
        })
    }
}

/// What a request passes on as written: its options that have no form of their own in the
/// call, in the order imports have always printed them, omitting retention overrides when an imported hook needs the body.
fn passed_through(r: &Request, has_after: bool) -> Result<Map<String, Value>, String> {
    let Value::Object(mut map) = data_of(r)? else {
        return Err("Invalid request".into());
    };
    for key in [
        "before",
        "after",
        "auth",
        "hosts",
        "proxy",
        "sourceAddress",
        "encoding",
    ] {
        map.remove(key);
    }
    // TypeScript supports only an explicit discard. Used responses and hooks retain bodies automatically.
    if has_after || map.get("response").and_then(Value::as_str) != Some("discard") {
        map.remove("response");
    }
    map.remove("method");
    if map.remove("url").is_none() {
        map.remove("path");
    }
    for key in [
        "name",
        "id",
        "query",
        "useHeaders",
        "headers",
        "body",
        "extract",
        "assert",
    ] {
        map.remove(key);
    }
    Ok(map)
}

enum Pre {
    /// A plan script that runs before the request.
    Script(String),
    /// A comment about what is not in the TypeScript.
    Note(String),
}

pub(super) struct RequestCall {
    /// `vu.get("/path"` up to the options.
    head: String,
    options: Option<Code>,
    /// What stands before it: scripts, and comments.
    prelude: Vec<Pre>,
}
impl RequestCall {
    /// Whether nothing has to stand before the call.
    pub(super) fn alone(&self) -> bool {
        self.prelude.is_empty()
    }
    fn call(&self, depth: usize, used: usize) -> String {
        match &self.options {
            Some(options) => format!(
                "{}, {})",
                self.head,
                options.print(0, depth * 4 + used + self.head.len() + 4)
            ),
            None => format!("{})", self.head),
        }
    }
    /// A direct parallel branch is easiest to scan as one request per line. Multiline
    /// code (such as an after hook) still needs the ordinary structured layout.
    pub(super) fn parallel_call(&self, depth: usize) -> String {
        if let Some(options) = self.options.as_ref().and_then(Code::flat) {
            return format!("{}, {options})", self.head);
        }
        self.call(depth, 0)
    }
    pub(super) fn statement(&self, out: &mut String, depth: usize) {
        for pre in &self.prelude {
            match pre {
                Pre::Script(code) => vars_block(out, depth, code),
                Pre::Note(text) => line(out, depth, text),
            }
        }
        line(out, depth, &format!("await {};", self.call(depth, 7)));
    }
}

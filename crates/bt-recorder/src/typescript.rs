//! TypeScript output shared by the recorder, HAR, curl and JMX producers.
//!
//! The output is written the way a person would write it: one option per line when a request
//! does not fit on one, shared header sets once as constants, shared transactions as
//! functions, and an extracted value read from `vu.vars`, where the engine keeps it for the
//! user; a value never extracted sends an empty string. Plans with scripts keep the `vars`
//! of those scripts working through a shim.
//! Unsupported semantics are errors, never silently dropped requests.
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Longest line the printer aims for; a value that does not fit goes one item per line.
const WIDTH: usize = 100;
const INDENT: &str = "    ";

pub fn from_yaml(yaml: &str) -> Result<String, String> {
    let loaded = bt_plan::load_text(std::path::Path::new("recorded.yaml"), Some(yaml));
    let plan = loaded.plan.ok_or_else(|| {
        loaded
            .diagnostics
            .iter()
            .map(|d| d.message.as_str())
            .collect::<Vec<_>>()
            .join("; ")
    })?;
    emit(&plan)
}

/// A piece of TypeScript that is printed on one line when it fits.
enum Code {
    /// An expression as it is written; code of more than one line keeps its own layout.
    Text(String),
    List(Vec<Code>),
    /// Members: `key: value`, or a member written whole (`...spread`, a method).
    Object(Vec<(Option<String>, Code)>),
}

impl Code {
    fn flat(&self) -> Option<String> {
        match self {
            Code::Text(text) => (!text.contains('\n')).then(|| text.clone()),
            Code::List(items) => {
                let items = items.iter().map(Code::flat).collect::<Option<Vec<_>>>()?;
                Some(format!("[{}]", items.join(", ")))
            }
            Code::Object(members) if members.is_empty() => Some("{}".into()),
            Code::Object(members) => {
                let members = members
                    .iter()
                    .map(|(key, value)| {
                        let value = value.flat()?;
                        Some(match key {
                            Some(key) => format!("{}: {value}", property(key)),
                            None => value,
                        })
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(format!("{{ {} }}", members.join(", ")))
            }
        }
    }
    /// Printed at `depth` levels of indentation, after `used` characters on its first line.
    fn print(&self, depth: usize, used: usize) -> String {
        if let Some(flat) = self.flat() {
            if used + flat.len() <= WIDTH || matches!(self, Code::Text(_)) {
                return flat;
            }
        }
        let inner = INDENT.repeat(depth + 1);
        let close = INDENT.repeat(depth);
        match self {
            Code::Text(text) => text
                .lines()
                .enumerate()
                .map(|(i, line)| if i == 0 || line.is_empty() { line.to_owned() } else { format!("{close}{line}") })
                .collect::<Vec<_>>()
                .join("\n"),
            Code::List(items) => {
                let items: String = items
                    .iter()
                    .map(|item| format!("{inner}{},\n", item.print(depth + 1, inner.len() + 1)))
                    .collect();
                format!("[\n{items}{close}]")
            }
            Code::Object(members) => {
                let members: String = members
                    .iter()
                    .map(|(key, value)| match key {
                        Some(key) => {
                            let key = property(key);
                            format!("{inner}{key}: {},\n", value.print(depth + 1, inner.len() + key.len() + 3))
                        }
                        None => format!("{inner}{},\n", value.print(depth + 1, inner.len() + 1)),
                    })
                    .collect();
                format!("{{\n{members}{close}}}")
            }
        }
    }
}

fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}
fn property(key: &str) -> String {
    if is_identifier(key) { key.to_owned() } else { quote(key) }
}
fn quote(s: &str) -> String {
    serde_json::to_string(s).unwrap()
}
const RESERVED: &[&str] = &[
    "break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete", "do", "else", "enum", "export",
    "extends", "false", "finally", "for", "function", "if", "import", "in", "instanceof", "new", "null", "return", "super",
    "switch", "this", "throw", "true", "try", "typeof", "var", "void", "while", "with", "let", "static", "yield", "await",
    "async", "flow", "defineProject", "vu", "state", "variable", "State",
];
/// `recorded-common` → `recordedCommon`: a name for a constant or function, unique in the file.
fn symbol(name: &str, fallback: &str, taken: &mut BTreeSet<String>) -> String {
    let mut out = String::new();
    let mut upper = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '$' {
            if out.is_empty() && c.is_ascii_digit() {
                out.push('_');
            }
            out.push(if upper && !out.is_empty() { c.to_ascii_uppercase() } else if out.is_empty() { c.to_ascii_lowercase() } else { c });
            upper = false;
        } else {
            upper = true;
        }
    }
    if out.is_empty() {
        out = fallback.to_owned();
    }
    let base = out.clone();
    let mut n = 2;
    while RESERVED.contains(&out.as_str()) || taken.contains(&out) {
        out = format!("{base}{n}");
        n += 1;
    }
    taken.insert(out.clone());
    out
}

fn variable_name(key: &str) -> bool {
    !key.is_empty() && key.chars().all(|c| c.is_alphanumeric() || "_.-".contains(c))
}
/// The variables in `${name}` of a text.
fn templates(text: &str, names: &mut BTreeSet<String>) {
    for tail in text.split("${").skip(1) {
        if let Some((name, _)) = tail.split_once('}') {
            if variable_name(name) {
                names.insert(name.to_owned());
            }
        }
    }
}
/// What a plan says about its variables, gathered once.
#[derive(Default)]
struct Variables {
    /// Named in a template or an extractor.
    used: BTreeSet<String>,
    /// Given a value by the plan (`variables:` of a profile, flow or test) or by `set`.
    defined: BTreeSet<String>,
    /// The plan has scripts or conditions, which read and write variables on their own.
    scripted: bool,
}
impl Variables {
    /// Steps, by what each kind of step holds: a request's own data is never taken for a step.
    fn steps(&mut self, steps: &Value) {
        for step in steps.as_array().into_iter().flatten() {
            for (kind, value) in step.as_object().into_iter().flatten() {
                match kind.as_str() {
                    "request" => {
                        if ["before", "after"].iter().any(|hook| value.get(hook).and_then(Value::as_array).is_some_and(|hooks| !hooks.is_empty())) {
                            self.scripted = true;
                        }
                        self.used.extend(value.get("extract").and_then(Value::as_object).into_iter().flatten().map(|(name, _)| name.clone()));
                    }
                    "set" => {
                        let names = value.as_object().into_iter().flatten().map(|(name, _)| name.clone());
                        self.defined.extend(names.clone());
                        self.used.extend(names);
                    }
                    "repeat" => {
                        if let Some(index) = value.get("index").and_then(Value::as_str) {
                            self.defined.insert(index.to_owned());
                            self.used.insert(index.to_owned());
                        }
                    }
                    "think" | "transaction" | "parallel" | "group" | "call" | "enabled" => {}
                    // Scripts, conditions and anything else that reads variables by itself.
                    _ => self.scripted = true,
                }
                for inner in ["steps", "then", "else"] {
                    if let Some(inner) = value.get(inner) {
                        self.steps(inner);
                    }
                }
            }
        }
    }
    /// Configuration: `variables:` of the plan, a profile, a flow or a test.
    fn config(&mut self, value: &Value) {
        match value {
            Value::Object(fields) => {
                for (key, value) in fields {
                    if key == "variables" {
                        self.defined.extend(value.as_object().into_iter().flatten().map(|(name, _)| name.clone()));
                    } else if (key == "csv" || key == "data") && !value.is_null() {
                        // Data files put their columns in variables.
                        self.scripted = true;
                    }
                    self.config(value);
                }
            }
            Value::Array(values) => values.iter().for_each(|value| self.config(value)),
            _ => {}
        }
    }
    fn names(value: &Value, names: &mut BTreeSet<String>) {
        match value {
            Value::Object(fields) => fields.values().for_each(|value| Self::names(value, names)),
            Value::Array(values) => values.iter().for_each(|value| Self::names(value, names)),
            Value::String(text) => templates(text, names),
            _ => {}
        }
    }
    fn of(root: &Value) -> Self {
        let mut found = Self::default();
        for (key, value) in root.as_object().into_iter().flatten() {
            if key != "flows" && key != "shared" {
                found.config(value);
            }
        }
        let flows = root["flows"].as_object().into_iter().flatten().map(|(_, flow)| flow);
        let shared = root["shared"]["transactions"].as_object().into_iter().flatten().map(|(_, fragment)| fragment);
        for flow in flows.chain(shared) {
            for (key, value) in flow.as_object().into_iter().flatten() {
                match key.as_str() {
                    "steps" | "setup" | "teardown" => {
                        found.steps(value);
                        Self::names(value, &mut found.used);
                    }
                    _ => found.config(&Value::Object(Map::from_iter([(key.clone(), value.clone())]))),
                }
            }
        }
        found
    }
}

struct Emitter<'a> {
    /// Only extracted and read by the flow: `vu.vars.name`, kept by the engine.
    vars: BTreeSet<String>,
    /// Shared with scripts and the profile: read through the native variables.
    native: BTreeSet<String>,
    /// Shared header sets: their constant, or none when a set has variables in it.
    header_sets: BTreeMap<String, Option<String>>,
    headers: Option<&'a Map<String, Value>>,
    /// Shared transactions and their functions.
    fragments: BTreeMap<String, String>,
    shared: &'a Value,
}

// Local state serves TS templates; native variables remain visible to native checks/scripts.
const VARS: &str = "const nativeVars = (globalThis as any).vars; const put = (key: string, value: any) => { vu.state[key] = value; nativeVars.put(key, value); }; const vars = { get: (key: string): any => Object.hasOwn(vu.state, key) ? vu.state[key] : nativeVars.get(key), set: put, put, remove: (key: string) => { delete vu.state[key]; nativeVars.remove(key); }, contains: (key: string) => Object.hasOwn(vu.state, key) || nativeVars.has(key), has: (key: string) => Object.hasOwn(vu.state, key) || nativeVars.has(key) }; const log = vu.log;";
const RESPONSE_SHIM: &str = "const response: any = new Proxy({}, {get(_, key) { const target = received; if (key === 'body') return target.text(); if (key === 'time') return target.duration; if (key === 'ok') return !failed && target.ok; if (key === 'message') return failed ? message : ''; if (key === 'headers') return new Proxy({}, {get(_, name) { return target.header(String(name)); }}); const value = Reflect.get(target, key); return typeof value === 'function' ? value.bind(target) : value; }, set(_, key, value) { if (key === 'ok') { if (value !== false) throw new Error('Success overrides require manual conversion'); failed = true; return true; } if (key === 'message') { message = String(value); return true; } throw new Error('Unsupported response mutation'); }});";

fn inline_script(script: &Value) -> Result<&str, String> {
    script.get("inline").and_then(Value::as_str).ok_or_else(|| {
        "External script file needs manual conversion to a TypeScript import".to_string()
    })
}
fn line(out: &mut String, depth: usize, text: &str) {
    for (i, part) in text.lines().enumerate() {
        if !part.is_empty() || i == 0 {
            out.push_str(&INDENT.repeat(depth));
        }
        out.push_str(part);
        out.push('\n');
    }
}

impl Emitter<'_> {
    /// A variable as an expression that is a string; a value never extracted is empty.
    fn read(&self, key: &str) -> String {
        if !self.vars.contains(key) {
            format!("String(vu.state[{}] ?? \"\")", quote(key))
        } else if is_identifier(key) {
            format!("vu.vars.{key} ?? \"\"")
        } else {
            format!("vu.vars[{}] ?? \"\"", quote(key))
        }
    }
    /// A text with `${name}` as a string, a variable or a template literal.
    fn text(&self, s: &str) -> Result<String, String> {
        if !s.contains("${") {
            return Ok(quote(s));
        }
        let mut parts: Vec<(String, Option<String>)> = Vec::new();
        let mut rest = s;
        while let Some((before, tail)) = rest.split_once("${") {
            let (key, after) = tail.split_once('}').ok_or("Unclosed variable template")?;
            if !variable_name(key) {
                return Err(format!("Template ${{{key}}} needs manual conversion"));
            }
            parts.push((before.to_owned(), Some(self.read(key))));
            rest = after;
        }
        if parts.len() == 1 && parts[0].0.is_empty() && rest.is_empty() {
            return Ok(parts.remove(0).1.unwrap());
        }
        parts.push((rest.to_owned(), None));
        let escape = |text: &str| {
            let mut out = String::new();
            for c in text.chars() {
                match c {
                    '`' | '\\' => { out.push('\\'); out.push(c); }
                    '$' => out.push_str("\\$"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    c => out.push(c),
                }
            }
            out
        };
        let body: String = parts
            .iter()
            .map(|(literal, code)| format!("{}{}", escape(literal), code.as_ref().map(|c| format!("${{{c}}}")).unwrap_or_default()))
            .collect();
        Ok(format!("`{body}`"))
    }
    fn data(&self, v: &Value) -> Result<Code, String> {
        Ok(match v {
            Value::String(s) => Code::Text(self.text(s)?),
            Value::Array(items) => Code::List(items.iter().map(|item| self.data(item)).collect::<Result<_, _>>()?),
            Value::Object(fields) => Code::Object(
                fields
                    .iter()
                    .map(|(key, value)| Ok((Some(key.clone()), self.data(value)?)))
                    .collect::<Result<_, String>>()?,
            ),
            other => Code::Text(other.to_string()),
        })
    }
    fn flat(&self, v: &Value) -> Result<String, String> {
        Ok(self.data(v)?.print(0, 0))
    }

    /// `headers` of a request: its shared sets spread first, then its own.
    fn headers(&self, req: &mut Map<String, Value>) -> Result<Option<Code>, String> {
        let mut members: Vec<(Option<String>, Code)> = Vec::new();
        let mut inlined = Map::new();
        if let Some(sets) = req.remove("useHeaders") {
            for set in sets.as_array().ok_or("Invalid useHeaders")? {
                let key = set.as_str().ok_or("Invalid header set")?;
                match self.header_sets.get(key).ok_or_else(|| format!("Unknown header set {key}"))? {
                    // A set after an inlined one would change which header wins: inline it too.
                    Some(constant) if inlined.is_empty() => members.push((None, Code::Text(format!("...{constant}")))),
                    _ => inlined.extend(self.headers.and_then(|m| m.get(key)).and_then(Value::as_object).cloned().unwrap_or_default()),
                }
            }
        }
        if let Some(Value::Object(own)) = req.remove("headers") {
            inlined.extend(own);
        }
        for (name, value) in &inlined {
            members.push((Some(name.clone()), self.data(value)?));
        }
        Ok((!members.is_empty()).then_some(Code::Object(members)))
    }

    /// A request as the call and what has to stand around it.
    fn request(&self, value: &Value) -> Result<Request, String> {
        let mut req = value.as_object().cloned().ok_or("Invalid request")?;
        let before = req.remove("before").unwrap_or(Value::Array(vec![]));
        let after = req.remove("after").unwrap_or(Value::Array(vec![]));
        let mut prelude = Vec::new();
        for hook in before.as_array().ok_or("Invalid before hooks")? {
            let code = inline_script(&hook["script"])?;
            if code.contains("request") {
                return Err("A before hook using the mutable request needs manual conversion".into());
            }
            prelude.push(code.to_owned());
        }
        let mut after_code = String::new();
        for hook in after.as_array().ok_or("Invalid after hooks")? {
            let code = inline_script(&hook["script"])?;
            if regex::Regex::new(r"response\s*\.\s*ok\s*=\s*true").unwrap().is_match(code) {
                return Err("After script forces success; sample.fail cannot clear native failures".into());
            }
            after_code.push_str(code);
            after_code.push('\n');
        }
        if !after_code.is_empty() {
            req.insert("response".into(), Value::String("keep".into()));
        }
        for key in ["auth", "hosts", "proxy", "sourceAddress", "encoding"] {
            if req.contains_key(key) {
                return Err(format!("Request option {key} requires manual TypeScript conversion"));
            }
        }
        let method = req.remove("method").and_then(|m| m.as_str().map(str::to_owned)).unwrap_or_else(|| "GET".into());
        let url = req.remove("url").or_else(|| req.remove("path")).ok_or("Request has no URL/path")?;
        let extracts: Vec<String> = req.get("extract").and_then(Value::as_object).map(|m| m.keys().cloned().collect()).unwrap_or_default();
        // Options in the order they are read: what it is, what it sends, what it expects.
        let mut options: Vec<(Option<String>, Code)> = Vec::new();
        for key in ["name", "rec", "query"] {
            if let Some(value) = req.remove(key) {
                options.push((Some(key.into()), self.data(&value)?));
            }
        }
        if let Some(headers) = self.headers(&mut req)? {
            options.push((Some("headers".into()), headers));
        }
        match req.remove("body") {
            Some(Value::Object(body)) if body.len() == 1 && body.contains_key("json") => options.push((Some("json".into()), self.data(&body["json"])?)),
            Some(body) => options.push((Some("body".into()), self.data(&body)?)),
            None => {}
        }
        if let Some(extract) = req.remove("extract") {
            options.push((Some("extract".into()), self.data(&extract)?));
        }
        if let Some(assertions) = req.remove("assert") {
            options.push((Some("check".into()), self.data(&assertions)?));
        }
        for (key, value) in &req {
            options.push((Some(key.clone()), self.data(value)?));
        }
        // The engine keeps what is extracted in `vu.vars`. Names that scripts or the profile
        // also use go to the state after the request; with scripts the old order is kept:
        // the script first, the state after the request.
        let late = extracts.iter().filter(|name| !(self.vars.contains(*name) && after_code.is_empty()));
        if !after_code.is_empty() {
            let mut code = format!("after(received, sample) {{\n{INDENT}{VARS}\n{INDENT}let failed = false, message = \"After script marked request failed\";\n{INDENT}{RESPONSE_SHIM}\n{INDENT}try {{\n");
            for part in after_code.lines() {
                code.push_str(&format!("{INDENT}{INDENT}{part}\n"));
            }
            code.push_str(&format!("{INDENT}}} finally {{ if (failed) sample.fail(message); }}\n}}"));
            options.push((None, Code::Text(code)));
        }
        let verb = method.to_ascii_lowercase();
        let target = self.flat(&url)?;
        let head = if ["get", "post", "put", "patch", "delete"].contains(&verb.as_str()) && method.chars().all(|c| c.is_ascii_uppercase()) {
            format!("vu.{verb}({target}")
        } else {
            format!("vu.request({}, {target}", quote(&method))
        };
        let options = (!options.is_empty()).then_some(Code::Object(options));
        Ok(Request { head, options, prelude, late: late.cloned().collect() })
    }

    fn steps(&self, steps: &Value, out: &mut String, depth: usize) -> Result<(), String> {
        for step in steps.as_array().ok_or("Expected steps array")? {
            let map = step.as_object().ok_or("Invalid step")?;
            if map.get("enabled") == Some(&Value::Bool(false)) {
                return Err("Disabled steps need manual TypeScript conversion".into());
            }
            let (kind, value) = map.iter().find(|(k, _)| k.as_str() != "enabled").ok_or("Empty step")?;
            match kind.as_str() {
                "request" => self.request(value)?.statement(out, depth),
                "think" => line(out, depth, &format!("await vu.sleep({});", self.data(value)?.print(0, depth * 4 + 15))),
                "transaction" => {
                    if value.get("pacing").is_some() {
                        return Err("Transaction pacing needs manual conversion".into());
                    }
                    // A delay is a pause before the transaction, outside its time.
                    if let Some(delay) = value.get("delay") {
                        line(out, depth, &format!("await vu.sleep({});", self.data(delay)?.print(0, depth * 4 + 15)));
                    }
                    line(out, depth, &format!("await vu.transaction({}, async () => {{", self.flat(&value["name"])?));
                    self.steps(&value["steps"], out, depth + 1)?;
                    line(out, depth, "});");
                }
                "parallel" => {
                    let children = value["steps"].as_array().ok_or("Invalid parallel steps")?;
                    line(out, depth, "await vu.parallel([");
                    for child in children {
                        let single = child.as_object().and_then(|m| m.get("request")).filter(|_| child.get("enabled").is_none());
                        match single.map(|request| self.request(request)).transpose()? {
                            Some(request) if request.prelude.is_empty() && request.late.is_empty() => line(out, depth + 1, &format!("() => {},", request.call(depth + 1, 6))),
                            _ => {
                                line(out, depth + 1, "async () => {");
                                self.steps(&Value::Array(vec![child.clone()]), out, depth + 2)?;
                                line(out, depth + 1, "},");
                            }
                        }
                    }
                    // A plan runs at most 100 branches at once; TypeScript has no limit unless given.
                    match value.get("maxConcurrency") {
                        Some(limit) => line(out, depth, &format!("], {{ concurrency: {} }});", self.flat(limit)?)),
                        None if children.len() > 100 => line(out, depth, "], { concurrency: 100 });"),
                        None => line(out, depth, "]);"),
                    }
                }
                "set" => {
                    for (key, v) in value.as_object().ok_or("Invalid set")? {
                        line(out, depth, &format!("vu.state[{}] = {};", quote(key), self.flat(v)?));
                    }
                }
                "script" => {
                    line(out, depth, "{");
                    line(out, depth + 1, VARS);
                    line(out, depth + 1, inline_script(value)?);
                    line(out, depth, "}");
                }
                "repeat" => {
                    line(out, depth, &format!("for (let repeatIndex = 0; repeatIndex < Number({}); repeatIndex++) {{", self.flat(&value["count"])?));
                    if let Some(index) = value.get("index") {
                        line(out, depth + 1, &format!("vu.state[{}] = repeatIndex;", self.flat(index)?));
                    }
                    self.steps(&value["steps"], out, depth + 1)?;
                    line(out, depth, "}");
                }
                "if" => {
                    let condition = value["condition"].as_str().ok_or("Invalid if condition")?;
                    line(out, depth, "{");
                    line(out, depth + 1, VARS);
                    line(out, depth + 1, &format!("if ({condition}) {{"));
                    self.steps(&value["then"], out, depth + 2)?;
                    if let Some(otherwise) = value.get("else") {
                        line(out, depth + 1, "} else {");
                        self.steps(otherwise, out, depth + 2)?;
                    }
                    line(out, depth + 1, "}");
                    line(out, depth, "}");
                }
                "group" => {
                    line(out, depth, &format!("// {}", value["name"].as_str().unwrap_or("Group").replace(['\n', '\r'], " ")));
                    self.steps(&value["steps"], out, depth)?;
                }
                "call" => {
                    let key = value.as_str().ok_or("Invalid shared call")?;
                    let function = self.fragments.get(key).ok_or_else(|| format!("Unknown shared transaction {key}"))?;
                    line(out, depth, &format!("await {function}(vu);"));
                }
                _ => return Err(format!("Step `{kind}` needs manual TypeScript conversion; nothing was written")),
            }
        }
        Ok(())
    }

    /// Variables of scripts and profiles start from their native value.
    fn seed(&self, out: &mut String, depth: usize) {
        if !self.native.is_empty() {
            line(out, depth, &format!(
                "for (const key of {}) {{ if (!Object.hasOwn(vu.state, key)) vu.state[key] = (globalThis as any).vars.get(key); }}",
                serde_json::to_string(&self.native).unwrap()
            ));
        }
    }
}

struct Request {
    /// `vu.get("/path"` up to the options.
    head: String,
    options: Option<Code>,
    /// Scripts that run before it.
    prelude: Vec<String>,
    /// Extracted names kept after the request instead of in its `after`.
    late: Vec<String>,
}
impl Request {
    fn call(&self, depth: usize, used: usize) -> String {
        match &self.options {
            Some(options) => format!("{}, {})", self.head, options.print(0, depth * 4 + used + self.head.len() + 4)),
            None => format!("{})", self.head),
        }
    }
    fn statement(&self, out: &mut String, depth: usize) {
        for code in &self.prelude {
            line(out, depth, "{");
            line(out, depth + 1, VARS);
            line(out, depth + 1, code);
            line(out, depth, "}");
        }
        if self.late.is_empty() {
            line(out, depth, &format!("await {};", self.call(depth, 7)));
        } else {
            line(out, depth, "{");
            line(out, depth + 1, &format!("const response = await {};", self.call(depth + 1, 24)));
            for key in &self.late {
                line(out, depth + 1, &format!("vu.state[{}] = response.extracted[{}];", quote(key), quote(key)));
            }
            line(out, depth, "}");
        }
    }
}

pub fn emit(plan: &bt_plan::model::Plan) -> Result<String, String> {
    let root = serde_json::to_value(plan).map_err(|e| e.to_string())?;
    let flows = root["flows"].as_object().ok_or("Plan has no flows")?;
    let headers = root["shared"]["headers"].as_object();
    let transactions = root["shared"]["transactions"].as_object();
    let variables = Variables::of(&root);
    // A variable that only the flow extracts and reads is in `vu.vars`; anything a script, a
    // data file or the profile can also touch keeps going through the native variables.
    let (vars, native): (BTreeSet<String>, BTreeSet<String>) = if variables.scripted {
        (BTreeSet::new(), variables.used.clone())
    } else {
        variables.used.iter().cloned().partition(|name| !variables.defined.contains(name))
    };

    let mut taken = BTreeSet::new();
    let names: BTreeMap<String, String> = flows.keys().enumerate().map(|(i, key)| (key.clone(), symbol(key, &format!("flow{i}"), &mut taken))).collect();
    let mut emitter = Emitter {
        vars, native, header_sets: BTreeMap::new(), headers, fragments: BTreeMap::new(), shared: &root["shared"]["transactions"],
    };
    // A header set with a variable in it is written into its requests instead.
    let mut constants = String::new();
    for (key, set) in headers.into_iter().flatten() {
        let mut inside = BTreeSet::new();
        templates(&set.to_string(), &mut inside);
        let constant = inside.is_empty().then(|| symbol(key, "headers", &mut taken));
        if let Some(constant) = &constant {
            constants.push_str(&format!("const {constant} = {};\n", emitter.data(set)?.print(0, constant.len() + 9)));
        }
        emitter.header_sets.insert(key.clone(), constant);
    }
    for key in transactions.into_iter().flatten().map(|(key, _)| key) {
        let function = symbol(key, "shared", &mut taken);
        emitter.fragments.insert(key.clone(), function);
    }

    let mut out = String::from(if emitter.fragments.is_empty() { "import { defineProject, flow } from \"breaktest\";\n" } else { "import { defineProject, flow, type VU } from \"breaktest\";\n" });
    if !constants.is_empty() {
        out.push_str("\n// Headers the recorded requests share.\n");
        out.push_str(&constants);
    }
    for (key, function) in &emitter.fragments {
        let fragment = &emitter.shared[key];
        out.push_str(&format!("\nasync function {function}(vu: VU) {{\n"));
        emitter.steps(&fragment["steps"], &mut out, 1)?;
        out.push_str("}\n");
    }
    cycles(&root["shared"]["transactions"])?;
    for (id, flow) in flows {
        let mut options = flow.as_object().cloned().ok_or("Invalid flow")?;
        let steps = options.remove("steps").unwrap_or(Value::Array(vec![]));
        let setup = options.remove("setup");
        let teardown = options.remove("teardown");
        let name = options.remove("name").unwrap_or(Value::String(id.clone()));
        let mut members = vec![(Some("name".to_owned()), emitter.data(&name)?)];
        for (key, value) in &options {
            // Configuration is read before a flow runs: its templates stay as they are.
            members.push((Some(key.clone()), config(value, &names)));
        }
        for (key, lifecycle) in [("setup", setup), ("teardown", teardown)] {
            if let Some(steps) = lifecycle.filter(|v| v.as_array().is_some_and(|a| !a.is_empty())) {
                let mut body = format!("{key}: async (vu) => {{\n");
                emitter.seed(&mut body, 1);
                emitter.steps(&steps, &mut body, 1)?;
                body.push('}');
                members.push((None, Code::Text(body)));
            }
        }
        let head = format!("export const {} = flow(", names[id]);
        out.push_str(&format!("\n{head}{}, async (vu) => {{\n", Code::Object(members).print(0, head.len() + 16)));
        emitter.seed(&mut out, 1);
        emitter.steps(&steps, &mut out, 1)?;
        out.push_str("});\n");
    }
    let mut project = root.as_object().cloned().unwrap();
    for key in ["version", "flows", "shared", "include"] {
        project.remove(key);
    }
    // The name first, then the rest as the plan has it.
    let mut ordered = Map::new();
    if let Some(name) = project.remove("name") {
        ordered.insert("name".into(), name);
    }
    ordered.extend(project);
    out.push_str(&format!("\nexport default defineProject({});\n", config(&Value::Object(ordered), &names).print(0, 29)));
    Ok(out)
}

/// Configuration as data; a `flow:` field names the flow's constant.
fn config(value: &Value, flows: &BTreeMap<String, String>) -> Code {
    match value {
        Value::Array(items) => Code::List(items.iter().map(|item| config(item, flows)).collect()),
        Value::Object(fields) => Code::Object(
            fields
                .iter()
                .map(|(key, value)| {
                    let flow = (key == "flow").then(|| value.as_str().and_then(|id| flows.get(id))).flatten();
                    (Some(key.clone()), flow.map(|symbol| Code::Text(symbol.clone())).unwrap_or_else(|| config(value, flows)))
                })
                .collect(),
        ),
        other => Code::Text(other.to_string()),
    }
}

/// A shared transaction that calls itself would never end as a function either.
fn cycles(shared: &Value) -> Result<(), String> {
    fn calls(value: &Value, found: &mut Vec<String>) {
        match value {
            Value::Object(fields) => {
                if let Some(key) = fields.get("call").and_then(Value::as_str) {
                    found.push(key.to_owned());
                }
                fields.values().for_each(|value| calls(value, found));
            }
            Value::Array(values) => values.iter().for_each(|value| calls(value, found)),
            _ => {}
        }
    }
    fn visit(key: &str, shared: &Value, path: &mut Vec<String>) -> Result<(), String> {
        if path.iter().any(|seen| seen == key) {
            return Err(format!("Shared transaction {key} calls itself"));
        }
        path.push(key.to_owned());
        let mut found = Vec::new();
        calls(&shared[key], &mut found);
        for next in found {
            visit(&next, shared, path)?;
        }
        path.pop();
        Ok(())
    }
    for key in shared.as_object().into_iter().flatten().map(|(key, _)| key) {
        visit(key, shared, &mut Vec::new())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn emits_recording_ids_parallel_and_native_checks() {
        let source = "version: 3\nname: Recorded\nflows:\n  browse:\n    name: Browse\n    steps:\n      - parallel:\n          maxConcurrency: 2\n          steps:\n            - request: {path: /one, rec: a123, assert: [{status: 200}]}\n            - request: {path: /two}\n";
        let output = from_yaml(source).unwrap();
        assert!(output.contains("() => vu.get(\"/one\", { rec: \"a123\", check: [{ status: 200 }] }),"), "{output}");
        assert!(output.contains("() => vu.get(\"/two\"),"));
        assert!(output.contains("], { concurrency: 2 });"));
    }
    #[test]
    fn rejects_after_scripts_instead_of_silently_changing_verdict() {
        let source = "version: 3\nname: X\nflows:\n  x:\n    steps:\n      - request:\n          path: /\n          after: [{code: 'response.ok = true;'}]\n";
        assert!(from_yaml(source).is_err());
    }
    #[test]
    fn a_recording_reads_as_written_by_hand() {
        let source = r#"version: 3
name: Shop
shared:
  headers:
    recorded-common: {user-agent: Mozilla/5.0, accept-language: nl}
  transactions:
    login:
      steps:
        - request: {path: /login, useHeaders: [recorded-common]}
flows:
  buy:
    steps:
      - call: login
      - transaction:
          name: Open
          delay: 2s
          steps:
            - request:
                url: https://shop.example/authorize
                rec: a1
                useHeaders: [recorded-common]
                headers: {accept: text/html}
                extract: {oauth_state: {from: headers, regex: 'state=([^&]+)'}}
            - request:
                method: POST
                path: /login?state=${oauth_state}
                body: {json: {state: '${oauth_state}', remember: true}}
"#;
        let output = from_yaml(source).unwrap();
        let expected = r#"import { defineProject, flow, type VU } from "breaktest";

// Headers the recorded requests share.
const recordedCommon = { "user-agent": "Mozilla/5.0", "accept-language": "nl" };

async function login(vu: VU) {
    await vu.get("/login", { headers: { ...recordedCommon } });
}

export const buy = flow({ name: "buy" }, async (vu) => {
    await login(vu);
    await vu.sleep("2s");
    await vu.transaction("Open", async () => {
        await vu.get("https://shop.example/authorize", {
            rec: "a1",
            headers: { ...recordedCommon, accept: "text/html" },
            extract: { oauth_state: { from: "headers", regex: "state=([^&]+)" } },
        });
        await vu.post(`/login?state=${vu.vars.oauth_state ?? ""}`, {
            json: { state: vu.vars.oauth_state ?? "", remember: true },
        });
    });
});
"#;
        assert!(output.starts_with(expected), "{output}");
    }
}

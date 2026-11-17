//! TypeScript output shared by the recorder, HAR, curl and JMX producers.
//!
//! The output is written the way a person would write it: one option per line when a request
//! does not fit on one, shared header sets once as constants, shared transactions as
//! functions, and every variable (extracted, or from the profile) read from `vu.vars`, where
//! the engine keeps the user's variables. Header sets that build on each other are written as
//! such, and header names are always quoted. Scripts and conditions of a plan keep the `vars`
//! object they were written for, through a shim over `vu.vars` (the engine has no other
//! variables).
//! Unsupported semantics are errors, never silently dropped requests.
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Longest line the printer aims for; a value that does not fit goes one item per line.
const WIDTH: usize = 120;
const INDENT: &str = "    ";

/// The flow of a one-flow plan as a module of a project: its header sets and shared
/// transactions, and the flow exported as `export`; no `defineProject`, which the project's
/// configuration has. Names in the module cannot clash with the project's: they are its own.
pub fn flow_module(plan: &Value, export: &str) -> Result<String, String> {
    emit_with(plan, Some(export))
}

/// `name` as an identifier that is not reserved and not in `taken`: `recorded-shop` is
/// `recordedShop`, then `recordedShop2`, …
pub fn identifier(name: &str, taken: &BTreeSet<String>) -> String {
    symbol(name, "recorded", &mut taken.clone())
}

/// A piece of TypeScript that is printed on one line when it fits.
enum Code {
    /// An expression as it is written; code of more than one line keeps its own layout.
    Text(String),
    List(Vec<Code>),
    /// Members: `key: value`, or a member written whole (`...spread`, a method).
    Object(Vec<(Option<String>, Code)>),
    /// Headers: an object whose names are always quoted.
    Headers(Vec<(Option<String>, Code)>),
}

impl Code {
    fn flat(&self) -> Option<String> {
        match self {
            Code::Text(text) => (!text.contains('\n')).then(|| text.clone()),
            Code::List(items) => {
                let items = items.iter().map(Code::flat).collect::<Option<Vec<_>>>()?;
                Some(format!("[{}]", items.join(", ")))
            }
            Code::Object(members) | Code::Headers(members) if members.is_empty() => Some("{}".into()),
            Code::Object(members) | Code::Headers(members) => {
                let members = members
                    .iter()
                    .map(|(key, value)| {
                        let value = value.flat()?;
                        Some(match key {
                            Some(key) => format!("{}: {value}", self.key(key)),
                            None => value,
                        })
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(format!("{{ {} }}", members.join(", ")))
            }
        }
    }
    fn key(&self, key: &str) -> String {
        if matches!(self, Code::Headers(_)) { quote(key) } else { property(key) }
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
            Code::Object(members) | Code::Headers(members) => {
                let members: String = members
                    .iter()
                    .map(|(key, value)| match key {
                        Some(key) => {
                            let key = self.key(key);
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

struct Emitter<'a> {
    /// Shared header sets: their constant, or none when a set has variables in it.
    header_sets: BTreeMap<String, Option<String>>,
    /// A set that builds on others: the sets it is made of, itself last.
    layers: BTreeMap<String, Vec<String>>,
    headers: Option<&'a Map<String, Value>>,
    /// Shared transactions and their functions.
    fragments: BTreeMap<String, String>,
    shared: &'a Value,
}

// The `vars` of a plan's scripts over `vu.vars`, which holds every variable of the user.
const VARS: &str = "const put = (key: string, value: any) => { if (value == null) delete vu.vars[key]; else vu.vars[key] = String(value); }; const has = (key: string) => Object.hasOwn(vu.vars, key); const vars = { get: (key: string): any => vu.vars[key], set: put, put, remove: (key: string) => { delete vu.vars[key]; }, contains: has, has }; const log = vu.log;";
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
    /// A variable of the user: extracted, or from the profile.
    fn read(&self, key: &str) -> String {
        vars_member(key)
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

    /// `headers` of a request: its shared sets spread first, then its own. Sets named one after
    /// the other as a set that builds on them is written as that set.
    fn headers(&self, req: &mut Map<String, Value>) -> Result<Option<Code>, String> {
        let mut members: Vec<(Option<String>, Code)> = Vec::new();
        let mut inlined = Map::new();
        if let Some(sets) = req.remove("useHeaders") {
            let names = sets.as_array().ok_or("Invalid useHeaders")?.iter().map(|set| set.as_str().map(str::to_owned).ok_or("Invalid header set")).collect::<Result<Vec<_>, _>>()?;
            for key in collapse(&names, &self.layers) {
                match self.header_sets.get(&key).ok_or_else(|| format!("Unknown header set {key}"))? {
                    // A set after an inlined one would change which header wins: inline it too.
                    Some(constant) if inlined.is_empty() => members.push((None, Code::Text(format!("...{constant}")))),
                    _ => {
                        for part in self.layers.get(&key).cloned().unwrap_or_else(|| vec![key.clone()]) {
                            inlined.extend(lowercase(self.headers.and_then(|m| m.get(&part)).and_then(Value::as_object).cloned().unwrap_or_default()));
                        }
                    }
                }
            }
        }
        if let Some(Value::Object(own)) = req.remove("headers") {
            inlined.extend(lowercase(own));
        }
        for (name, value) in &inlined {
            members.push((Some(name.clone()), self.data(value)?));
        }
        Ok((!members.is_empty()).then_some(Code::Headers(members)))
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
        // The deprecated `rec` is written as `id`.
        if let Some(rec) = req.remove("rec") {
            req.entry("id").or_insert(rec);
        }
        // Options in the order they are read: what it is, what it sends, what it expects.
        let mut options: Vec<(Option<String>, Code)> = Vec::new();
        for key in ["name", "id", "query"] {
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
        // The engine keeps what is extracted in `vu.vars`, before `after` runs.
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
        Ok(Request { head, options, prelude })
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
                    // A branch of one request is the request, written in the array: the block
                    // starts it. A branch of more is a callback.
                    for child in children {
                        let single = child.as_object().and_then(|m| m.get("request")).filter(|_| child.get("enabled").is_none());
                        match single.map(|request| self.request(request)).transpose()? {
                            Some(request) if request.prelude.is_empty() => line(out, depth + 1, &format!("{},", request.call(depth + 1, 0))),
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
                        line(out, depth, &format!("{} = {};", vars_member(key), self.flat(v)?));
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
                    if let Some(index) = value.get("index").and_then(Value::as_str) {
                        line(out, depth + 1, &format!("{} = String(repeatIndex);", vars_member(index)));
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

}

struct Request {
    /// `vu.get("/path"` up to the options.
    head: String,
    options: Option<Code>,
    /// Scripts that run before it.
    prelude: Vec<String>,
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
        line(out, depth, &format!("await {};", self.call(depth, 7)));
    }
}

/// A plan, given as data, as a TypeScript project file (`breaktest.config.ts`).
pub fn emit(plan: &Value) -> Result<String, String> {
    emit_with(plan, None)
}

/// The project file, or with `module` the flow module whose one flow is exported by that name.
fn emit_with(plan: &Value, module: Option<&str>) -> Result<String, String> {
    // The plan as the model has it: defaults filled in, and every value of the type it has.
    let root = serde_json::to_value(bt_plan::json::decode(plan)?).map_err(|e| e.to_string())?;
    let flows = root["flows"].as_object().ok_or("Plan has no flows")?;
    let headers = root["shared"]["headers"].as_object();
    let transactions = root["shared"]["transactions"].as_object();

    let mut taken = BTreeSet::new();
    if let Some(export) = module {
        if flows.len() != 1 {
            return Err("A flow module has exactly one flow".into());
        }
        taken.insert(export.to_owned());
    }
    let names: BTreeMap<String, String> = flows.keys().enumerate().map(|(i, key)| (key.clone(), module.map(str::to_owned).unwrap_or_else(|| symbol(key, &format!("flow{i}"), &mut taken)))).collect();
    let mut emitter = Emitter {
        header_sets: BTreeMap::new(), layers: BTreeMap::new(), headers, fragments: BTreeMap::new(), shared: &root["shared"]["transactions"],
    };
    // A header set with a variable in it is written into its requests instead.
    for (key, set) in headers.into_iter().flatten() {
        let mut inside = BTreeSet::new();
        templates(&set.to_string(), &mut inside);
        let constant = inside.is_empty().then(|| symbol(key, "headers", &mut taken));
        emitter.header_sets.insert(key.clone(), constant);
    }
    emitter.layers = layers(&root, &emitter.header_sets);
    // In the plan's order, a set that builds on another after it.
    let mut constants = String::new();
    let mut order: Vec<&String> = Vec::new();
    for (key, _) in headers.into_iter().flatten().filter(|(key, _)| emitter.header_sets[*key].is_some()) {
        for part in emitter.layers.get(key).map_or(std::slice::from_ref(key), Vec::as_slice) {
            if !order.contains(&part) {
                order.push(part);
            }
        }
    }
    for key in order {
        let constant = emitter.header_sets[key].clone().unwrap();
        let mut members = Vec::new();
        if let Some(parent) = emitter.layers.get(key).and_then(|chain| chain.iter().rev().nth(1)) {
            members.push((None, Code::Text(format!("...{}", emitter.header_sets[parent].as_ref().unwrap()))));
        }
        for (name, value) in lowercase(headers.and_then(|m| m[key].as_object()).cloned().unwrap_or_default()) {
            members.push((Some(name), emitter.data(&value)?));
        }
        constants.push_str(&format!("const {constant} = {};\n", Code::Headers(members).print(0, constant.len() + 9)));
    }
    for key in transactions.into_iter().flatten().map(|(key, _)| key) {
        let function = symbol(key, "shared", &mut taken);
        emitter.fragments.insert(key.clone(), function);
    }

    let imports = match (module, emitter.fragments.is_empty()) {
        (None, true) => "defineProject, flow",
        (None, false) => "defineProject, flow, type VU",
        (Some(_), true) => "flow",
        (Some(_), false) => "flow, type VU",
    };
    let mut out = format!("import {{ {imports} }} from \"breaktest\";\n");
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
                emitter.steps(&steps, &mut body, 1)?;
                body.push('}');
                members.push((None, Code::Text(body)));
            }
        }
        let head = format!("export const {} = flow(", names[id]);
        out.push_str(&format!("\n{head}{}, async (vu) => {{\n", Code::Object(members).print(0, head.len() + 16)));
        emitter.steps(&steps, &mut out, 1)?;
        out.push_str("});\n");
    }
    if module.is_some() {
        return Ok(out);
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

/// `vu.vars.name`, or `vu.vars["name"]` for a name that is no identifier.
fn vars_member(key: &str) -> String {
    if is_identifier(key) { format!("vu.vars.{key}") } else { format!("vu.vars[{}]", quote(key)) }
}

/// Header names as they are written: lowercase. Later names win, as they do when sent.
fn lowercase(headers: Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for (name, value) in headers {
        let name = name.to_ascii_lowercase();
        out.insert(name, value);
    }
    out
}

/// Every `useHeaders` list of the plan's requests.
fn header_lists(value: &Value, out: &mut Vec<Vec<String>>) {
    match value {
        Value::Object(fields) => {
            if let Some(sets) = fields.get("useHeaders").and_then(Value::as_array) {
                out.push(sets.iter().filter_map(Value::as_str).map(str::to_owned).collect());
            }
            fields.values().for_each(|value| header_lists(value, out));
        }
        Value::Array(values) => values.iter().for_each(|value| header_lists(value, out)),
        _ => {}
    }
}

/// Header sets that build on others: X is written as `{ ...Y, own }` when every request that
/// names X names Y right before it, after everything Y builds on. The result holds such a set
/// with the sets it is made of, itself last; a set on its own is not in it.
fn layers(root: &Value, constants: &BTreeMap<String, Option<String>>) -> BTreeMap<String, Vec<String>> {
    let mut lists = Vec::new();
    header_lists(&root["flows"], &mut lists);
    header_lists(&root["shared"]["transactions"], &mut lists);
    let uses = |set: &str| lists.iter().flat_map(|list| list.iter().enumerate().filter(|(_, s)| s.as_str() == set).map(|(at, _)| (list.clone(), at)).collect::<Vec<_>>()).collect::<Vec<_>>();
    fn resolve(set: &str, constants: &BTreeMap<String, Option<String>>, uses: &dyn Fn(&str) -> Vec<(Vec<String>, usize)>, done: &mut BTreeMap<String, Vec<String>>, busy: &mut BTreeSet<String>) -> Vec<String> {
        if let Some(chain) = done.get(set) {
            return chain.clone();
        }
        let found = uses(set);
        let before: BTreeSet<Option<&String>> = found.iter().map(|(list, at)| at.checked_sub(1).map(|i| &list[i])).collect();
        let mut chain = vec![set.to_owned()];
        if let (true, Some(Some(parent))) = (before.len() == 1, before.first()) {
            if parent.as_str() != set && constants.get(*parent).is_some_and(Option::is_some) && constants.get(set).is_some_and(Option::is_some) && busy.insert(set.to_owned()) {
                let mut longer = resolve(parent, constants, uses, done, busy);
                longer.push(set.to_owned());
                // Every use names the whole chain, so the set can stand for it.
                if found.iter().all(|(list, at)| *at + 1 >= longer.len() && list[at + 1 - longer.len()..=*at] == longer[..]) {
                    chain = longer;
                }
                busy.remove(set);
            }
        }
        done.insert(set.to_owned(), chain.clone());
        chain
    }
    let mut done = BTreeMap::new();
    for set in constants.keys() {
        resolve(set, constants, &uses, &mut done, &mut BTreeSet::new());
    }
    done.into_iter().filter(|(_, chain)| chain.len() > 1).collect()
}

/// A request's sets with every run that a set builds on written as that set.
fn collapse(names: &[String], layers: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    let mut out = Vec::new();
    let mut end = names.len();
    while end > 0 {
        let set = &names[end - 1];
        let length = layers.get(set).filter(|chain| chain.len() <= end && names[end - chain.len()..end] == chain[..]).map_or(1, Vec::len);
        out.push(set.clone());
        end -= length;
    }
    out.reverse();
    out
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
    use serde_json::json;
    #[test]
    fn emits_recording_ids_parallel_and_native_checks() {
        let source = json!({"version": 3, "name": "Recorded", "flows": {"browse": {"name": "Browse", "steps": [
            {"parallel": {"maxConcurrency": 2, "steps": [
                {"request": {"path": "/one", "id": "a123", "assert": [{"status": 200}]}},
                {"request": {"path": "/two"}},
            ]}},
        ]}}});
        let output = emit(&source).unwrap();
        assert!(output.contains("\n        vu.get(\"/one\", { id: \"a123\", check: [{ status: 200 }] }),\n"), "{output}");
        assert!(output.contains("\n        vu.get(\"/two\"),\n"));
        assert!(!output.contains("() =>"), "{output}");
        assert!(output.contains("], { concurrency: 2 });"));
    }
    /// A branch of one request is that request in the array, on one line when it fits; a long
    /// one breaks as a statement does. A branch of more than a request, or of a request with
    /// a script before it, is a callback.
    #[test]
    fn parallel_branches_are_requests_or_callbacks() {
        let source = json!({"version": 3, "name": "Branches", "flows": {"browse": {"steps": [
            {"transaction": {"name": "Open", "steps": [
                {"parallel": {"steps": [
                    {"request": {"path": "/api/config", "id": "api-config", "headers": {"accept": "*/*"}}},
                    {"request": {
                        "path": "/assets/photos/a-rather-long-name-of-a-photo.jpg",
                        "id": "photos-a-rather-long-name",
                        "headers": {"accept": "image/avif,image/webp,*/*", "referer": "https://shop.example/category/electronics"},
                    }},
                    {"transaction": {"name": "Inner", "steps": [{"request": {"path": "/inner"}}]}},
                    {"request": {"path": "/scripted", "before": [{"script": {"inline": "vars.put('a', '1');"}}]}},
                ]}},
            ]}},
        ]}}});
        let output = emit(&source).unwrap();
        let expected = r#"        await vu.parallel([
            vu.get("/api/config", { id: "api-config", headers: { "accept": "*/*" } }),
            vu.get("/assets/photos/a-rather-long-name-of-a-photo.jpg", {
                id: "photos-a-rather-long-name",
                headers: { "accept": "image/avif,image/webp,*/*", "referer": "https://shop.example/category/electronics" },
            }),
            async () => {
                await vu.transaction("Inner", async () => {
                    await vu.get("/inner");
                });
            },
            async () => {
                {
"#;
        assert!(output.contains(expected), "{output}");
        assert!(output.contains("                await vu.get(\"/scripted\");\n            },\n        ]);\n"), "{output}");
    }
    #[test]
    fn rejects_after_scripts_instead_of_silently_changing_verdict() {
        let source = json!({"version": 3, "name": "X", "flows": {"x": {"steps": [{"request": {"path": "/", "after": [{"code": "response.ok = true;"}]}}]}}});
        assert!(emit(&source).is_err());
    }
    #[test]
    fn a_recording_reads_as_written_by_hand() {
        let source = json!({"version": 3, "name": "Shop",
            "shared": {
                "headers": {"recorded-common": {"user-agent": "Mozilla/5.0", "accept-language": "nl"}},
                "transactions": {"login": {"steps": [{"request": {"path": "/login", "useHeaders": ["recorded-common"]}}]}},
            },
            "flows": {"buy": {"steps": [
                {"call": "login"},
                {"transaction": {"name": "Open", "delay": "2s", "steps": [
                    {"request": {
                        "url": "https://shop.example/authorize",
                        "id": "a1",
                        "useHeaders": ["recorded-common"],
                        "headers": {"accept": "text/html"},
                        "extract": {"oauth_state": {"from": "headers", "regex": "state=([^&]+)"}},
                    }},
                    {"request": {"method": "POST", "path": "/login?state=${oauth_state}", "body": {"json": {"state": "${oauth_state}", "remember": true}}}},
                ]}},
            ]}},
        });
        let output = emit(&source).unwrap();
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
            id: "a1",
            headers: { ...recordedCommon, "accept": "text/html" },
            extract: { oauth_state: { from: "headers", regex: "state=([^&]+)" } },
        });
        await vu.post(`/login?state=${vu.vars.oauth_state}`, { json: { state: vu.vars.oauth_state, remember: true } });
    });
});
"#;
        assert!(output.starts_with(expected), "{output}");
    }
    /// Sets named one after the other in every request that names the later one are written as
    /// that set built on the earlier: `{ ...browser, own }`, and a request spreads only the last.
    /// A set that is not always preceded by the same set stands on its own.
    #[test]
    fn header_sets_that_build_on_each_other_are_written_so() {
        let source = json!({"version": 3, "name": "Layers",
            "shared": {"headers": {
                "browser-headers": {"User-Agent": "bt"},
                "api-headers": {"Accept": "*/*"},
                "api-post-headers": {"Origin": "https://shop.test"},
                "from-home": {"Referer": "https://shop.test/"},
            }},
            "flows": {"shop": {"steps": [
                {"request": {"path": "/a", "useHeaders": ["from-home", "browser-headers", "api-headers"]}},
                {"request": {"path": "/b", "useHeaders": ["browser-headers", "api-headers", "api-post-headers"], "headers": {"X-Token": "${token}"}}},
                {"request": {"path": "/c", "useHeaders": ["browser-headers"]}},
                {"request": {"path": "/d", "useHeaders": ["from-home"]}},
                {"set": {"count": "3"}},
            ]}},
        });
        let output = emit(&source).unwrap();
        assert!(output.contains(r#"const browserHeaders = { "user-agent": "bt" };
const apiHeaders = { ...browserHeaders, "accept": "*/*" };
const apiPostHeaders = { ...apiHeaders, "origin": "https://shop.test" };
const fromHome = { "referer": "https://shop.test/" };
"#), "{output}");
        assert!(output.contains(r#"await vu.get("/a", { headers: { ...fromHome, ...apiHeaders } });"#), "{output}");
        assert!(output.contains(r#"await vu.get("/b", { headers: { ...apiPostHeaders, "x-token": vu.vars.token } });"#), "{output}");
        assert!(output.contains(r#"await vu.get("/c", { headers: { ...browserHeaders } });"#), "{output}");
        assert!(output.contains(r#"vu.vars.count = "3";"#), "{output}");
        assert!(!output.contains("vu.state") && !output.contains("?? \"\""), "{output}");
        // Not always after the same set: on its own.
        let mut source = source;
        source["flows"]["shop"]["steps"][3]["request"]["useHeaders"] = json!(["from-home", "api-headers"]);
        let mixed = emit(&source).unwrap();
        assert!(mixed.contains(r#"const apiHeaders = { "accept": "*/*" };"#), "{mixed}");
        assert!(mixed.contains(r#"await vu.get("/a", { headers: { ...fromHome, ...browserHeaders, ...apiHeaders } });"#), "{mixed}");
    }
}

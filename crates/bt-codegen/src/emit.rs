//! TypeScript output shared by the HAR, curl and JMX importers.
//!
//! The output is written the way a person would write it: one option per line when a request
//! does not fit on one, shared header sets once as constants, shared transactions as
//! functions, and every variable (extracted, or from the profile) read from `vu.vars`, where
//! the engine keeps the user's variables. Header sets that build on each other are written as
//! such, and header names are always quoted. Scripts and conditions of a plan keep the `vars`
//! object they were written for, through a shim over `vu.vars` (the engine has no other
//! variables).
//! What has no TypeScript form is never dropped silently: it is written as code that runs (a
//! script sampler fails as a transaction named after it), or left out, with a `TODO(bt import)`
//! or `REVIEW(bt import)` comment at its place and a [`Manual`] entry for the import report.
use crate::ir::{self, Step};
use bt_plan::model::{Body, Request, ScriptRef, StructuredBody, Think};
use bt_plan::template::Segment;
use bt_plan::ts_syntax::{is_identifier, property, quote};
use serde::Serialize;
use serde_json::{Map, Value};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

/// Longest line the printer aims for; a value that does not fit goes one item per line.
const WIDTH: usize = 120;
const INDENT: &str = "    ";

/// The flow of a one-flow plan as a module of a project: its header sets and shared
/// transactions, and the flow exported as `export`; no `defineProject`, which the project's
/// configuration has. Names in the module cannot clash with the project's: they are its own.
pub fn flow_module(plan: &ir::Plan, export: &str) -> Result<String, String> {
    emit_with(plan, Some(export), &Hints::default()).map(|emitted| emitted.source)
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
            Code::Object(members) | Code::Headers(members) if members.is_empty() => {
                Some("{}".into())
            }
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
        if matches!(self, Code::Headers(_)) {
            quote(key)
        } else {
            property(key)
        }
    }
    /// Printed at `depth` levels of indentation, after `used` characters on its first line.
    fn print(&self, depth: usize, used: usize) -> String {
        if let Some(flat) = self.flat()
            && (used + flat.len() <= WIDTH || matches!(self, Code::Text(_)))
        {
            return flat;
        }
        self.broken(depth)
    }
    /// Printed at `depth` levels of indentation with one item or member per line.
    fn broken(&self, depth: usize) -> String {
        let inner = INDENT.repeat(depth + 1);
        let close = INDENT.repeat(depth);
        match self {
            Code::Text(text) => text
                .lines()
                .enumerate()
                .map(|(i, line)| {
                    if i == 0 || line.is_empty() {
                        line.to_owned()
                    } else {
                        format!("{close}{line}")
                    }
                })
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
                            format!(
                                "{inner}{key}: {},\n",
                                value.print(depth + 1, inner.len() + key.len() + 3)
                            )
                        }
                        None => format!("{inner}{},\n", value.print(depth + 1, inner.len() + 1)),
                    })
                    .collect();
                format!("{{\n{members}{close}}}")
            }
        }
    }
}

const RESERVED: &[&str] = &[
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "new",
    "null",
    "return",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "let",
    "static",
    "yield",
    "await",
    "async",
    "flow",
    "defineProject",
    "vu",
    "state",
    "variable",
    "State",
    "csv",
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
            out.push(if upper && !out.is_empty() {
                c.to_ascii_uppercase()
            } else if out.is_empty() {
                c.to_ascii_lowercase()
            } else {
                c
            });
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
    !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_alphanumeric() || "_.-".contains(c))
}
/// The variables in `${name}` of a text.
fn templates(text: &str, names: &mut BTreeSet<String>) {
    for tail in text.split("${").skip(1) {
        if let Some((name, _)) = tail.split_once('}')
            && variable_name(name)
        {
            names.insert(name.to_owned());
        }
    }
}

/// What a producer knows about a script file a plan names, for the comment that stands in for it.
#[derive(Debug, Clone, Default)]
pub struct ScriptHint {
    /// The file that holds the original source, in the project: `scripts/x.groovy`.
    pub original: String,
    pub language: String,
    pub lines: usize,
    /// The JMeter element it came from: `JSR223Sampler`, `JSR223PostProcessor`, …
    pub element: String,
    pub name: String,
}

/// What a producer knows beyond the plan.
#[derive(Debug, Clone, Default)]
pub struct Hints {
    /// Script files the plan names (`scripts/x.js`), with where they came from.
    pub scripts: BTreeMap<String, ScriptHint>,
    /// What was left out outside the flows, for comments at the top of the project file.
    pub comments: Vec<Manual>,
}

/// How far the TypeScript is from the plan at a place marked with a comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    /// Left for a person to write: a `TODO(bt import)` comment and code that runs meanwhile.
    Todo,
    /// The closest TypeScript; the comment says how it differs.
    Approximated,
    /// Not in the TypeScript; the comment says what it was.
    LeftOut,
}

impl Status {
    /// The comment's start: one tag, `(bt import)`, finds every place.
    pub fn marker(self) -> &'static str {
        match self {
            Status::Todo => "TODO(bt import): ",
            Status::Approximated => "REVIEW(bt import): approximated: ",
            Status::LeftOut => "REVIEW(bt import): left out: ",
        }
    }
}

/// A place where the TypeScript does not say what the plan said, marked there with a comment.
#[derive(Debug, Clone, Serialize)]
pub struct Manual {
    /// The flow and the transactions, groups and request down to the place.
    pub path: String,
    pub element: String,
    pub status: Status,
    pub reason: String,
}

/// A project file and the places it marks.
#[derive(Debug, Clone)]
pub struct Emitted {
    pub source: String,
    pub manual: Vec<Manual>,
    pub flow_names: BTreeMap<String, String>,
}

struct Emitter<'a> {
    /// Shared header sets: their constant, or none when a set has variables in it.
    header_sets: BTreeMap<String, Option<String>>,
    /// A set that builds on others: the sets it is made of, itself last.
    layers: BTreeMap<String, Vec<String>>,
    headers: &'a bt_plan::model::Map<bt_plan::model::Map<String>>,
    /// Shared transactions and their functions.
    fragments: BTreeMap<String, String>,
    shared: &'a bt_plan::model::Map<ir::Fragment>,
    hints: &'a Hints,
    /// Names in the module.
    taken: RefCell<BTreeSet<String>>,
    notes: RefCell<Vec<Manual>>,
    /// Where the step being written is: the flow, transactions, groups.
    path: RefCell<Vec<String>>,
    /// Module-level declarations the steps need: CSV sources, shared counters, helpers.
    declarations: RefCell<Vec<String>>,
    /// CSV sources by file and options, and their constants.
    csv: RefCell<BTreeMap<String, String>>,
    /// The helper that fails for what could not be translated, once declared.
    untranslated: RefCell<Option<String>>,
    /// Comments about an expression of the step being written; they go above it.
    pending: RefCell<Vec<String>>,
    /// Numbers places that keep something of their own in `vu.state`.
    sites: Cell<usize>,
    /// Loops around the step, and whether the innermost one is reached without a function in
    /// between (so `break` and `continue` reach it).
    loops: Cell<usize>,
    direct: Cell<bool>,
    /// The shared transaction being written, and the calls that would never end.
    fragment: RefCell<Option<String>>,
    cyclic: BTreeSet<(String, String)>,
}

// The `vars` of a plan's scripts over `vu.vars`, which holds every variable of the user.
const VARS: &str = "const put = (key: string, value: any) => { if (value == null) delete vu.vars[key]; else vu.vars[key] = String(value); }; const has = (key: string) => Object.hasOwn(vu.vars, key); const vars = { get: (key: string): any => vu.vars[key], set: put, put, remove: (key: string) => { delete vu.vars[key]; }, contains: has, has }; const log = vu.log;";
const RESPONSE_SHIM: &str = "const response: any = new Proxy({}, {get(_, key) { const target = received; if (key === 'body') return target.text(); if (key === 'time') return target.duration; if (key === 'ok') return !failed && target.ok; if (key === 'message') return failed ? message : ''; if (key === 'headers') return new Proxy({}, {get(_, name) { return target.header(String(name)); }}); const value = Reflect.get(target, key); return typeof value === 'function' ? value.bind(target) : value; }, set(_, key, value) { if (key === 'ok') { if (value !== false) throw new Error('Success overrides require manual conversion'); failed = true; return true; } if (key === 'message') { message = String(value); return true; } throw new Error('Unsupported response mutation'); }});";

fn line(out: &mut String, depth: usize, text: &str) {
    for (i, part) in text.lines().enumerate() {
        if !part.is_empty() || i == 0 {
            out.push_str(&INDENT.repeat(depth));
        }
        out.push_str(part);
        out.push('\n');
    }
}
/// Text for a one-line comment.
fn one_line(text: &str) -> String {
    text.split(['\n', '\r'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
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
/// A template as it was written, for a message.
fn render(segments: &[Segment]) -> String {
    segments
        .iter()
        .map(|segment| match segment {
            Segment::Text(text) => text.clone(),
            Segment::Variable(name) => format!("${{{name}}}"),
            Segment::Call { name, arguments } => format!(
                "${{{name}({})}}",
                arguments
                    .iter()
                    .map(|a| render(a))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Segment::Expression(code) => format!("${{= {code}}}"),
        })
        .collect()
}
/// A plan duration (`5s`, `250ms`) in milliseconds.
fn millis(text: &str) -> Option<u128> {
    bt_plan::duration::parse(text).ok().map(|d| d.as_millis())
}
/// A value as plan data.
fn data_of<T: Serialize>(value: &T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|e| e.to_string())
}
/// The fields of a value as data, in the data's order, with `written` taken out one after the
/// other, each place taken by the last field as a data map's `remove` does. Imports have always
/// printed the fields they pass through in this order.
fn remaining(fields: Vec<(&str, Value)>, written: &[&str]) -> Map<String, Value> {
    let mut map: Map<String, Value> = fields
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect();
    for key in written {
        map.remove(*key);
    }
    map
}
/// A rate such as `120/min` as milliseconds between passes.
fn gap(rate: &str) -> Option<f64> {
    let (count, unit) = rate.trim().split_once('/')?;
    let count: f64 = count.trim().parse().ok().filter(|n: &f64| *n > 0.0)?;
    let unit = match unit.trim() {
        "s" => 1_000.0,
        "min" | "m" => 60_000.0,
        "h" => 3_600_000.0,
        _ => return None,
    };
    Some(unit / count)
}
/// What a step is, for a comment about it.
fn describe(step: &Step) -> (String, String) {
    let kind = step.kind();
    let name = match step {
        Step::Disabled(inner) => return describe(inner),
        Step::Request(r) => r.name.as_deref(),
        Step::Transaction(t) => Some(t.name.as_str()),
        Step::Background(b) => Some(b.name.as_str()),
        Step::Group(g) => Some(g.name.as_str()),
        Step::Sample(s) => Some(s.name.as_str()),
        Step::RecordSample(s) => Some(s.name.as_str()),
        _ => None,
    };
    match step {
        // An import writes an element that is not in the plan (disabled, or not converted) as an
        // empty disabled group that says what it was and why.
        Step::Group(group) if group.steps.is_empty() => (
            group
                .name
                .split_whitespace()
                .next()
                .unwrap_or("group")
                .to_owned(),
            group.name.clone(),
        ),
        Step::Request(r) => {
            let target = r.url.as_deref().or(r.path.as_deref()).unwrap_or("");
            let method = r.method.as_deref().unwrap_or("GET");
            (
                "request".into(),
                format!(
                    "request {}",
                    name.map(|n| format!("\"{n}\""))
                        .unwrap_or_else(|| format!("{method} {target}"))
                ),
            )
        }
        _ => (
            kind.to_owned(),
            name.map(|n| format!("{kind} \"{n}\""))
                .unwrap_or_else(|| kind.to_owned()),
        ),
    }
}

impl Emitter<'_> {
    fn symbol(&self, name: &str, fallback: &str) -> String {
        symbol(name, fallback, &mut self.taken.borrow_mut())
    }
    fn site(&self) -> usize {
        self.sites.set(self.sites.get() + 1);
        self.sites.get()
    }
    fn note(&self, status: Status, element: &str, reason: &str) {
        let path = self.path.borrow().join(" / ");
        self.notes.borrow_mut().push(Manual {
            path,
            element: element.to_owned(),
            status,
            reason: one_line(reason),
        });
    }
    /// The comment for a place, with the code it stands for commented out below it; the place
    /// is noted for the report.
    fn flag(&self, status: Status, element: &str, reason: &str, code: Option<&str>) -> String {
        self.note(status, element, reason);
        let mut text = format!("// {}{}", status.marker(), one_line(reason));
        for part in code.into_iter().flat_map(str::lines) {
            text.push_str(&format!("\n//     {part}"));
        }
        text
    }
    fn mark(&self, out: &mut String, depth: usize, status: Status, element: &str, reason: &str) {
        line(out, depth, &self.flag(status, element, reason, None));
    }
    /// Runs `body` a level deeper: under `name` in the path, and inside a loop (`Some(true)`)
    /// or a function (`Some(false)`).
    fn nested<R>(&self, name: Option<&str>, looping: Option<bool>, body: impl FnOnce() -> R) -> R {
        let (direct, loops) = (self.direct.get(), self.loops.get());
        if let Some(name) = name {
            self.path.borrow_mut().push(name.to_owned());
        }
        match looping {
            Some(true) => {
                self.direct.set(true);
                self.loops.set(loops + 1);
            }
            Some(false) => self.direct.set(false),
            None => {}
        }
        let result = body();
        if name.is_some() {
            self.path.borrow_mut().pop();
        }
        self.direct.set(direct);
        self.loops.set(loops);
        result
    }

    /// A text with `${...}` as a string, a variable, an expression or a template literal.
    /// Plan text: `$$` is a `$`.
    fn text(&self, s: &str) -> Result<String, String> {
        if !s.contains("${") && !s.contains("$$") {
            return Ok(quote(s));
        }
        match bt_plan::template::parse(s) {
            Ok(segments) => Ok(self.segments(&segments)),
            Err(problem) => {
                self.note(
                    Status::Approximated,
                    "text",
                    &format!("{problem}; it is sent as written"),
                );
                Ok(quote(s))
            }
        }
    }
    fn segments(&self, segments: &[Segment]) -> String {
        match segments {
            [] => "\"\"".into(),
            [Segment::Text(text)] => quote(text),
            [one] => self.segment(one),
            _ => {
                let mut body = String::new();
                for segment in segments {
                    match segment {
                        Segment::Text(text) => {
                            for c in text.chars() {
                                match c {
                                    '`' | '\\' => {
                                        body.push('\\');
                                        body.push(c);
                                    }
                                    '$' => body.push_str("\\$"),
                                    '\n' => body.push_str("\\n"),
                                    '\r' => body.push_str("\\r"),
                                    c => body.push(c),
                                }
                            }
                        }
                        other => body.push_str(&format!("${{{}}}", self.segment(other))),
                    }
                }
                format!("`{body}`")
            }
        }
    }
    fn segment(&self, segment: &Segment) -> String {
        match segment {
            Segment::Text(text) => quote(text),
            Segment::Variable(name) => self.read(name),
            Segment::Call { name, arguments } => self
                .call(name, arguments)
                .unwrap_or_else(|| self.untranslated(&render(std::slice::from_ref(segment)))),
            Segment::Expression(_) => self.untranslated(&render(std::slice::from_ref(segment))),
        }
    }
    /// A variable of the user: extracted, or from the profile.
    fn read(&self, key: &str) -> String {
        vars_member(key)
    }
    /// A plan function as the TypeScript that gives the same text, when there is one.
    fn call(&self, name: &str, arguments: &[Vec<Segment>]) -> Option<String> {
        let argument = |i: usize| arguments.get(i).map(|a| self.segments(a));
        let literal = |i: usize| match arguments.get(i).map(Vec::as_slice) {
            Some([Segment::Text(text)]) => Some(text.trim().to_owned()),
            Some([]) => Some(String::new()),
            _ => None,
        };
        let number = |i: usize| literal(i).and_then(|t| t.parse::<i64>().ok());
        Some(match (name, arguments.len()) {
            ("uuid", 0) => "crypto.randomUUID()".into(),
            ("random", 2) => match (number(0), number(1)) {
                (Some(min), Some(max)) if min <= max => format!(
                    "String({min} + Math.floor(Math.random() * {}))",
                    max - min + 1
                ),
                _ => {
                    let (min, max) = (argument(0)?, argument(1)?);
                    format!(
                        "String(Math.floor(Number({min}) + Math.random() * (Number({max}) - Number({min}) + 1)))"
                    )
                }
            },
            ("epochMs", 0) => "String(Date.now())".into(),
            ("time", 0) => "String(Date.now())".into(),
            ("time", 1) if literal(0).as_deref() == Some("") => "String(Date.now())".into(),
            ("time", 1) if literal(0).as_deref() == Some("/1000") => {
                "String(Math.floor(Date.now() / 1000))".into()
            }
            ("lower", 1) => format!("String({}).toLowerCase()", argument(0)?),
            ("upper", 1) => format!("String({}).toUpperCase()", argument(0)?),
            ("base64", 1) => format!("btoa({})", argument(0)?),
            ("defined", 1) => format!("String({} !== undefined)", self.read(&literal(0)?)),
            ("sum", count) if count > 0 => format!(
                "String({})",
                (0..count)
                    .map(|i| argument(i).map(|a| format!("Number({a})")))
                    .collect::<Option<Vec<_>>>()?
                    .join(" + ")
            ),
            _ => return None,
        })
    }
    /// A call to the helper that fails with `what`: the run says what is left to translate.
    fn untranslated(&self, what: &str) -> String {
        let declared = self.untranslated.borrow().clone();
        let function = match declared {
            Some(function) => function,
            None => {
                let function = self.symbol("untranslated", "untranslated");
                self.declarations.borrow_mut().push(format!(
                    "// JMeter functions and expressions the import could not write in TypeScript call this:\n// what uses one fails, with this error, until it is translated.\nfunction {function}(what: string): string {{\n{INDENT}throw new Error(`not translated: ${{what}}`);\n}}\n"
                ));
                *self.untranslated.borrow_mut() = Some(function.clone());
                function
            }
        };
        let reason = format!("translate `{what}`; until then what uses it fails when it runs");
        self.note(Status::Todo, "function", &reason);
        self.pending.borrow_mut().push(reason);
        format!("{function}({})", quote(what))
    }
    fn data(&self, v: &Value) -> Result<Code, String> {
        Ok(match v {
            Value::String(s) => Code::Text(self.text(s)?),
            Value::Array(items) => Code::List(
                items
                    .iter()
                    .map(|item| self.data(item))
                    .collect::<Result<_, _>>()?,
            ),
            Value::Object(fields) => Code::Object(
                fields
                    .iter()
                    .map(|(key, value)| Ok((Some(key.clone()), self.data(value)?)))
                    .collect::<Result<_, String>>()?,
            ),
            other => Code::Text(other.to_string()),
        })
    }
    /// A value of the plan model as data.
    fn value<T: Serialize>(&self, value: &T) -> Result<Code, String> {
        self.data(&data_of(value)?)
    }

    /// A plan condition as a TypeScript expression, and whether it needs the `vars` of a plan
    /// script around it. A condition that is neither is written as `false`, with a comment.
    fn condition(
        &self,
        raw: &str,
        out: &mut String,
        depth: usize,
        element: &str,
    ) -> (String, bool) {
        if let Some(expression) = ir::condition::parse(raw) {
            // A function in it that TypeScript does not have makes it a condition to translate.
            let (notes, pending) = (self.notes.borrow().len(), self.pending.borrow().len());
            let native = self.native(&expression);
            if self.pending.borrow().len() == pending {
                return (native, false);
            }
            self.notes.borrow_mut().truncate(notes);
            self.pending.borrow_mut().truncate(pending);
        }
        if !raw.contains("${") && bt_plan::typescript::parses(raw, true) {
            return (raw.trim().to_owned(), true);
        }
        let consequence = if element == "while" {
            "the loop never runs"
        } else {
            "the steps below never run"
        };
        self.mark(
            out,
            depth,
            Status::Todo,
            element,
            &format!(
                "translate the condition `{}`; it is written as false, so {consequence}",
                one_line(raw)
            ),
        );
        ("false".into(), false)
    }
    /// The native condition grammar as TypeScript: `==` compares text, or numbers when one side
    /// is a number; `<` and the like compare numbers.
    fn native(&self, expression: &ir::condition::Expr) -> String {
        use ir::condition::Expr;
        let operand = |text: &str| self.text(text).unwrap_or_else(|_| quote(text));
        // A literal is text already.
        let string = |code: String| {
            if code.starts_with('"') {
                code
            } else {
                format!("String({code})")
            }
        };
        match expression {
            Expr::Or(a, b) => format!("({} || {})", self.native(a), self.native(b)),
            Expr::And(a, b) => format!("({} && {})", self.native(a), self.native(b)),
            Expr::Compare(a, op, b, numeric) => {
                let (a, b) = (operand(a), operand(b));
                match op.as_str() {
                    "==" | "!=" if *numeric => format!("Number({a}) {op}= Number({b})"),
                    "==" | "!=" => format!("{} {op}= {}", string(a), string(b)),
                    "<" | ">" | "<=" | ">=" => format!("Number({a}) {op} Number({b})"),
                    "contains" => format!("{}.includes({})", string(a), string(b)),
                    "matches" => format!("new RegExp({}).test({})", string(b), string(a)),
                    _ => "false".into(),
                }
            }
            Expr::Bool(text) => {
                if let Some(name) = text
                    .strip_prefix("${defined(")
                    .and_then(|rest| rest.strip_suffix(")}"))
                {
                    return format!("({} !== undefined)", self.read(name.trim()));
                }
                match text.as_str() {
                    "true" | "false" => text.clone(),
                    _ => format!("{} === \"true\"", string(operand(text))),
                }
            }
        }
    }

    /// The element a script reference came from, and how to name it in a comment.
    fn script(&self, script: &ScriptRef) -> (String, String) {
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

    /// `headers` of a request: its shared sets spread first, then its own. Sets named one after
    /// the other as a set that builds on them is written as that set.
    fn headers(
        &self,
        sets: &[String],
        own: &bt_plan::model::Map<String>,
    ) -> Result<Option<Code>, String> {
        let mut members: Vec<(Option<String>, Code)> = Vec::new();
        let mut inlined = bt_plan::model::Map::new();
        for key in collapse(sets, &self.layers) {
            match self
                .header_sets
                .get(&key)
                .ok_or_else(|| format!("Unknown header set {key}"))?
            {
                // A set after an inlined one would change which header wins: inline it too.
                Some(constant) if inlined.is_empty() => {
                    members.push((None, Code::Text(format!("...{constant}"))))
                }
                _ => {
                    for part in self
                        .layers
                        .get(&key)
                        .cloned()
                        .unwrap_or_else(|| vec![key.clone()])
                    {
                        if let Some(set) = self.headers.get(&part) {
                            inlined.extend(lowercase(set));
                        }
                    }
                }
            }
        }
        inlined.extend(lowercase(own));
        for (name, value) in &inlined {
            members.push((Some(name.clone()), Code::Text(self.text(value)?)));
        }
        Ok((!members.is_empty()).then_some(Code::Headers(members)))
    }

    /// A request as the call and what has to stand around it.
    fn request(&self, r: &Request) -> Result<RequestCall, String> {
        let (_, label) = describe(&Step::Request(r.clone()));
        let mut prelude = Vec::new();
        let mut after_code = String::new();
        self.path.borrow_mut().push(label);
        let hooks = (|| -> Result<(), String> {
            for hook in &r.before {
                let script = &hook.script;
                prelude.push(match script.inline.as_deref() {
                    Some(code) if code.contains("request") => Pre::Note(self.flag(Status::Todo, "before script", "translate this script, which ran before the request and changed it; a TypeScript request is written with what it sends", Some(code))),
                    Some(code) if bt_plan::typescript::parses(&format!("{VARS}\n{code}"), false) => Pre::Script(code.to_owned()),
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
                ("auth", r.auth.as_ref().map(data_of).transpose()?),
                (
                    "hosts",
                    (!r.hosts.is_empty())
                        .then(|| data_of(&r.hosts))
                        .transpose()?,
                ),
                ("proxy", r.proxy.as_ref().map(data_of).transpose()?),
                (
                    "sourceAddress",
                    r.source_address.as_ref().map(data_of).transpose()?,
                ),
                ("encoding", r.encoding.as_ref().map(data_of).transpose()?),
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

    fn steps(&self, steps: &[Step], out: &mut String, depth: usize) -> Result<(), String> {
        for step in steps {
            let mut code = String::new();
            self.step(step, &mut code, depth)?;
            for comment in self.pending.take() {
                line(
                    out,
                    depth,
                    &format!("// {}{}", Status::Todo.marker(), one_line(&comment)),
                );
            }
            out.push_str(&code);
        }
        Ok(())
    }

    fn step(&self, step: &Step, out: &mut String, depth: usize) -> Result<(), String> {
        if let Step::Disabled(inner) = step {
            let (mut element, mut what) = describe(inner);
            let group = match inner.as_ref() {
                Step::Group(group) => Some(group),
                _ => None,
            };
            let imported = group.is_some_and(|g| g.name.ends_with(", disabled"));
            let empty = group.is_some_and(|g| g.steps.is_empty());
            if let (true, Some(group)) = (imported, group) {
                what = group.name.clone();
                element = what
                    .split_whitespace()
                    .next()
                    .unwrap_or("group")
                    .to_string();
            }
            self.mark(
                out,
                depth,
                Status::LeftOut,
                &element,
                &if empty || imported {
                    what
                } else {
                    format!("{what}, disabled")
                },
            );
            if empty {
                return Ok(());
            }
            let mut code = String::new();
            match group.filter(|_| imported) {
                Some(group) => {
                    let steps = &group.steps;
                    if steps.len() > 1 {
                        line(&mut code, 0, "{");
                    }
                    for child in steps {
                        self.step(child, &mut code, usize::from(steps.len() > 1))?;
                    }
                    if steps.len() > 1 {
                        line(&mut code, 0, "}");
                    }
                }
                None => self.step(inner, &mut code, 0)?,
            }
            if !code.trim().is_empty() {
                line(out, depth, "{ // bt:off");
                for part in code.lines() {
                    line(out, depth, &format!("// {part}"));
                }
                line(out, depth, "}");
            }
            return Ok(());
        }
        match step {
            Step::Disabled(_) => unreachable!("handled above"),
            Step::Request(request) => self.request(request)?.statement(out, depth),
            Step::Think(think) => line(
                out,
                depth,
                &format!(
                    "await vu.sleep({});",
                    self.value(think)?.print(0, depth * 4 + 15)
                ),
            ),
            Step::Transaction(transaction) => self.transaction(transaction, out, depth)?,
            Step::Parallel(parallel) => {
                let children = &parallel.steps;
                line(out, depth, "await vu.parallel([");
                // A branch of one request is the request, written in the array: the block
                // starts it. A branch of more is a callback.
                for child in children {
                    let single = match child {
                        Step::Request(request) => Some(request),
                        _ => None,
                    };
                    let (notes, pending) = (self.notes.borrow().len(), self.pending.borrow().len());
                    match single.map(|request| self.request(request)).transpose()? {
                        Some(request) if request.prelude.is_empty() => line(
                            out,
                            depth + 1,
                            &format!("{},", request.parallel_call(depth + 1)),
                        ),
                        _ => {
                            // Written again below, as a callback: noted once.
                            self.notes.borrow_mut().truncate(notes);
                            self.pending.borrow_mut().truncate(pending);
                            line(out, depth + 1, "async () => {");
                            self.nested(None, Some(false), || {
                                self.steps(std::slice::from_ref(child), out, depth + 2)
                            })?;
                            line(out, depth + 1, "},");
                        }
                    }
                }
                // A plan runs at most 100 branches at once; TypeScript has no limit unless given.
                match parallel.max_concurrency {
                    Some(limit) => line(out, depth, &format!("], {{ concurrency: {limit} }});")),
                    None if children.len() > 100 => line(out, depth, "], { concurrency: 100 });"),
                    None => line(out, depth, "]);"),
                }
            }
            Step::Set(values) => {
                for (key, v) in values {
                    line(
                        out,
                        depth,
                        &format!("{} = {};", vars_member(key), self.text(v)?),
                    );
                }
            }
            Step::Script(script) => match script.inline.as_deref() {
                Some(code)
                    if code.starts_with("await vu.")
                        && bt_plan::typescript::standalone_expression(
                            code,
                            &["vu", "Uint8Array"],
                        ) =>
                {
                    line(out, depth, code);
                }
                Some(code) if bt_plan::typescript::parses(&format!("{VARS}\n{code}"), false) => {
                    line(out, depth, "{");
                    line(out, depth + 1, VARS);
                    line(out, depth + 1, code);
                    line(out, depth, "}");
                }
                Some(code) => line(
                    out,
                    depth,
                    &self.flag(
                        Status::Todo,
                        "script",
                        "translate this script; it is not valid TypeScript",
                        Some(code),
                    ),
                ),
                None => {
                    let (element, what) = self.script(script);
                    self.mark(
                        out,
                        depth,
                        Status::Todo,
                        &element,
                        &format!("translate {what}; it ran here"),
                    );
                }
            },
            Step::Sample(sample) => {
                let name = self.text(&sample.name)?;
                let what = match sample.script.inline.as_deref() {
                    Some(code) => {
                        line(out, depth, &self.flag(Status::Todo, "sample", "translate this script sampler; until then it fails here as a transaction named after it, and the flow goes on", Some(code)));
                        format!("the script sampler {}", sample.name)
                    }
                    None => {
                        let (element, what) = self.script(&sample.script);
                        self.mark(out, depth, Status::Todo, &element, &format!("translate {what}; until then it fails here as a transaction named after it, and the flow goes on"));
                        what
                    }
                };
                line(
                    out,
                    depth,
                    &format!("await vu.transaction({name}, async () => {{"),
                );
                line(
                    out,
                    depth + 1,
                    &format!(
                        "throw new Error({});",
                        quote(&format!("not translated: {what}"))
                    ),
                );
                line(
                    out,
                    depth,
                    "}).catch((error: unknown) => vu.log.warn(String(error)));",
                );
            }
            Step::RecordSample(sample) => {
                let name = self.text(&sample.name)?;
                line(
                    out,
                    depth,
                    &format!(
                        "vu.sample({name}, {}, {}, {{ status: {} }});",
                        sample.response_time_ms, sample.successful, sample.status
                    ),
                );
            }
            Step::Repeat(repeat) => {
                line(
                    out,
                    depth,
                    &format!(
                        "for (let repeatIndex = 0; repeatIndex < Number({}); repeatIndex++) {{",
                        self.value(&repeat.count)?.print(0, 0)
                    ),
                );
                if let Some(index) = &repeat.index {
                    line(
                        out,
                        depth + 1,
                        &format!("{} = String(repeatIndex);", vars_member(index)),
                    );
                }
                self.nested(None, Some(true), || {
                    self.steps(&repeat.steps, out, depth + 1)
                })?;
                line(out, depth, "}");
            }
            Step::If(branch) => {
                let (condition, script) = self.condition(&branch.condition, out, depth, "if");
                let inner = depth + usize::from(script);
                if script {
                    line(out, depth, "{");
                    line(out, inner, VARS);
                }
                line(out, inner, &format!("if ({condition}) {{"));
                self.steps(&branch.then, out, inner + 1)?;
                if !branch.otherwise.is_empty() {
                    line(out, inner, "} else {");
                    self.steps(&branch.otherwise, out, inner + 1)?;
                }
                line(out, inner, "}");
                if script {
                    line(out, depth, "}");
                }
            }
            Step::While(looping) => {
                let (condition, script) = self.condition(&looping.condition, out, depth, "while");
                let inner = depth + usize::from(script);
                if script {
                    line(out, depth, "{");
                    line(out, inner, VARS);
                }
                match looping.max_iterations {
                    Some(most) => line(
                        out,
                        inner,
                        &format!(
                            "for (let whileIndex = 0; whileIndex < {most} && ({condition}); whileIndex++) {{"
                        ),
                    ),
                    None => line(out, inner, &format!("while ({condition}) {{")),
                }
                self.nested(None, Some(true), || {
                    self.steps(&looping.steps, out, inner + 1)
                })?;
                line(out, inner, "}");
                if script {
                    line(out, depth, "}");
                }
            }
            Step::ForEach(each) => {
                let target = vars_member(&each.variable);
                let list = match &each.items {
                    ir::ForEachItems::List(items) => Some(format!(
                        "[{}]",
                        items
                            .iter()
                            .map(|item| Ok(self.value(item)?.print(0, 0)))
                            .collect::<Result<Vec<_>, String>>()?
                            .join(", ")
                    )),
                    ir::ForEachItems::Variable(text) => {
                        match bt_plan::template::parse(text).as_deref() {
                            // The values an extractor with `which: "all"` gave, as a list.
                            Ok([Segment::Variable(name)]) => {
                                Some(format!("[{} ?? []].flat()", self.read(name)))
                            }
                            _ => None,
                        }
                    }
                };
                let list = match list {
                    Some(list) => list,
                    None => {
                        let items = data_of(&each.items)?;
                        self.mark(out, depth, Status::Todo, "forEach", &format!("loop over the values of `{}`, which is no list of values; the loop runs over none", one_line(&items.to_string())));
                        "[] as string[]".into()
                    }
                };
                line(out, depth, &format!("for (const item of {list}) {{"));
                line(out, depth + 1, &format!("{target} = item;"));
                self.nested(None, Some(true), || self.steps(&each.steps, out, depth + 1))?;
                line(out, depth, "}");
            }
            Step::Group(group) => {
                line(out, depth, &format!("// {}", one_line(&group.name)));
                self.nested(Some(&group.name), None, || {
                    self.steps(&group.steps, out, depth)
                })?;
            }
            Step::Call(key) => {
                let current = self.fragment.borrow().clone();
                match self.fragments.get(key) {
                    None => self.mark(out, depth, Status::Todo, "call", &format!("call the shared steps `{key}`, which the plan does not have (a Module Controller whose target was not found); left out")),
                    Some(_) if current.is_some_and(|from| self.cyclic.contains(&(from, key.to_owned()))) => {
                        self.mark(out, depth, Status::LeftOut, "call", &format!("the call of `{key}`: it calls back to here, so it would never end"))
                    }
                    Some(function) => line(out, depth, &format!("await {function}(vu);")),
                }
            }
            Step::Csv(csv) => self.csv(csv, out, depth)?,
            Step::Counter(counter) => self.counter(counter, out, depth)?,
            Step::Random(random) => {
                let variable = &random.variable;
                let (min, max) = (random.min, random.max);
                if let Some(seed) = random.seed {
                    self.mark(out, depth, Status::Approximated, "random", &format!("the random variable \"{variable}\" is drawn with Math.random(); the seed {seed} is not used"));
                }
                let draw = format!(
                    "String({min} + Math.floor(Math.random() * {}))",
                    (max - min).max(0) + 1
                );
                line(
                    out,
                    depth,
                    &format!(
                        "{} = {};",
                        vars_member(variable),
                        padded(draw, random.format.as_deref())
                    ),
                );
            }
            Step::Background(background) => {
                let name = &background.name;
                let mut options = vec![(Some("key".to_owned()), Code::Text(quote(name)))];
                let settings = [
                    (
                        "onIterationEnd",
                        background
                            .on_iteration_end
                            .as_ref()
                            .map(data_of)
                            .transpose()?,
                    ),
                    (
                        "ifRunning",
                        background.if_running.as_ref().map(data_of).transpose()?,
                    ),
                    (
                        "onError",
                        background.on_error.as_ref().map(data_of).transpose()?,
                    ),
                    (
                        "onTestEnd",
                        background.on_test_end.as_ref().map(data_of).transpose()?,
                    ),
                ];
                for (key, option) in settings {
                    if let Some(option) = option {
                        options.push((Some(key.to_owned()), Code::Text(option.to_string())));
                    }
                }
                line(
                    out,
                    depth,
                    &format!(
                        "await vu.background({}, async (vu) => {{",
                        Code::Object(options).print(0, depth * 4 + 22)
                    ),
                );
                self.nested(Some(name), Some(false), || {
                    self.steps(&background.steps, out, depth + 1)
                })?;
                line(out, depth, "});");
            }
            Step::Retry(retry) => {
                let mut options = vec![(
                    Some("times".to_owned()),
                    Code::Text(retry.times.to_string()),
                )];
                match &retry.wait {
                    Some(ir::RetryWait::Fixed(wait)) => options.push((
                        Some("wait".into()),
                        Code::Text(quote(data_of(wait)?.as_str().unwrap_or_default())),
                    )),
                    Some(other) => self.mark(
                        out,
                        depth,
                        Status::LeftOut,
                        "retry",
                        &format!(
                            "the random wait {} between attempts: `vu.retry` waits a fixed time",
                            data_of(other)?
                        ),
                    ),
                    None => {}
                }
                let settings = [
                    ("backoff", retry.backoff.as_ref().map(data_of).transpose()?),
                    ("report", retry.report.as_ref().map(data_of).transpose()?),
                ];
                for (key, option) in settings {
                    if let Some(option) = option {
                        options.push((Some(key.to_owned()), Code::Text(option.to_string())));
                    }
                }
                line(
                    out,
                    depth,
                    &format!(
                        "await vu.retry({}, async () => {{",
                        Code::Object(options).print(0, depth * 4 + 17)
                    ),
                );
                self.nested(None, Some(false), || {
                    self.steps(&retry.steps, out, depth + 1)
                })?;
                line(out, depth, "});");
            }
            Step::Stop(stop) => match stop {
                ir::Stop::Iteration => {
                    line(out, depth, &format!("vu.stop({});", quote("iteration")))
                }
                ir::Stop::User => line(out, depth, &format!("vu.stop({});", quote("user"))),
                ir::Stop::Test => line(out, depth, &format!("vu.stop({});", quote("test"))),
                ir::Stop::Next if self.direct.get() => line(out, depth, "continue;"),
                ir::Stop::Loop if self.direct.get() => line(out, depth, "break;"),
                // With no loop around it, the next pass is the user's next iteration.
                ir::Stop::Next if self.loops.get() == 0 => {
                    line(out, depth, "vu.stop(\"iteration\");")
                }
                ir::Stop::Next | ir::Stop::Loop => {
                    let next = matches!(stop, ir::Stop::Next);
                    self.mark(out, depth, Status::Todo, "stop", &format!(
                        "JMeter {} the loop around here (Flow Control Action `{}`); a `{}` cannot reach that loop from inside this callback: left out",
                        if next { "goes on with the next pass of" } else { "ends" },
                        if next { "next" } else { "loop" },
                        if next { "continue" } else { "break" }
                    ))
                }
            },
            Step::TimeBox(timebox) => {
                let duration = data_of(&timebox.duration)?
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let ms = millis(&duration).ok_or("Invalid timeBox duration")?;
                self.mark(out, depth, Status::Approximated, "timeBox", &format!("JMeter's Runtime Controller ran these steps again and again for {duration} and stopped a running one at the end; here they repeat until {duration} has passed, and a running step finishes"));
                line(
                    out,
                    depth,
                    &format!("for (const until = Date.now() + {ms}; Date.now() < until; ) {{"),
                );
                self.nested(None, Some(true), || {
                    self.steps(&timebox.steps, out, depth + 1)
                })?;
                line(out, depth, "}");
            }
            Step::Choose(choose) => self.choose(choose, out, depth)?,
            Step::Percent(percent) => {
                let of = percent.of;
                line(
                    out,
                    depth,
                    &format!(
                        "if (Math.random() * 100 < {}) {{",
                        if of.fract() == 0.0 {
                            format!("{}", of as i64)
                        } else {
                            of.to_string()
                        }
                    ),
                );
                self.steps(&percent.steps, out, depth + 1)?;
                line(out, depth, "}");
            }
            Step::Once(steps) => {
                let key = quote(&format!("once {}", self.site()));
                line(out, depth, "// Once per user: vu.state remembers it ran.");
                line(
                    out,
                    depth,
                    &format!("if (vu.state[{key}] === undefined) {{"),
                );
                line(out, depth + 1, &format!("vu.state[{key}] = true;"));
                self.steps(steps, out, depth + 1)?;
                line(out, depth, "}");
            }
            Step::Throttle(throttle) => {
                let (rate, per_user) = match throttle {
                    ir::Throttle::Rate(rate) => (rate.as_str(), false),
                    ir::Throttle::Full(spec) => (
                        spec.rate.as_str(),
                        spec.scope == Some(bt_plan::model::RateScope::User),
                    ),
                };
                match (per_user, gap(rate)) {
                    (true, Some(gap)) => {
                        let key = quote(&format!("throttle {}", self.site()));
                        line(out, depth, &format!("// At most {rate} per user (JMeter's Constant Throughput Timer): wait until this user passed here {}ms ago.", gap.round()));
                        line(out, depth, "{");
                        line(out, depth + 1, &format!("const wait = ((vu.state[{key}] as number | undefined) ?? 0) + {} - Date.now();", gap.round()));
                        line(out, depth + 1, "if (wait > 0) await vu.sleep(`${Math.ceil(wait)}ms`);");
                        line(out, depth + 1, &format!("vu.state[{key}] = Date.now();"));
                        line(out, depth, "}");
                    }
                    _ => self.mark(out, depth, Status::LeftOut, "throttle", &format!("JMeter let all users together pass here at most {rate} (Constant Throughput Timer); a TypeScript flow has no shared limit. A workload's `maxRate` limits a whole flow")),
                }
            }
            Step::EndIfFailed(level) => {
                let (level, policy) = match level {
                    ir::EndIfFailed::Iteration => ("iteration", "stop"),
                    ir::EndIfFailed::User => ("user", "stopUser"),
                    ir::EndIfFailed::Test => ("test", "stopTest"),
                };
                self.mark(out, depth, Status::Todo, "endIfFailed", &format!("end the {level} here when something in this iteration failed: left out, since a TypeScript flow keeps no record of earlier failures. Set the flow's `onError: \"{policy}\"` to end the {level} at the first failure, or keep the responses (`const r = await vu.get(...)`) and call `vu.stop(\"{level}\")` here when one is not `ok`"))
            }
        }
        Ok(())
    }

    fn transaction(
        &self,
        transaction: &ir::Transaction,
        out: &mut String,
        depth: usize,
    ) -> Result<(), String> {
        let name = transaction.name.as_str();
        // A delay is a pause before the transaction, outside its time.
        if let Some(delay) = &transaction.delay {
            line(
                out,
                depth,
                &format!(
                    "await vu.sleep({});",
                    self.value(delay)?.print(0, depth * 4 + 15)
                ),
            );
        }
        // Pacing: the transaction takes at least this long, from its start to the next step.
        let pacing = transaction.pacing.as_ref().map(|pacing| {
            let range = |min: &str, max: &str| match (millis(min), millis(max)) {
                (Some(min), Some(max)) if min <= max => Some((
                    format!("{min} + Math.random() * {}", max - min),
                    format!("{min}ms to {max}ms"),
                )),
                _ => None,
            };
            let fixed = |ms: u128| Some((ms.to_string(), format!("{ms}ms")));
            use bt_plan::model::{DynamicDelay, ShapedDelay};
            match pacing {
                Think::Fixed(d) | Think::Shaped(ShapedDelay::Fixed(d)) => {
                    data_of(d).ok()?.as_str().and_then(millis).and_then(fixed)
                }
                Think::Template(text) => millis(text).and_then(fixed),
                Think::Shaped(ShapedDelay::Random(r)) => {
                    let (min, max) = (data_of(&r.min).ok()?, data_of(&r.max).ok()?);
                    range(min.as_str()?, max.as_str()?)
                }
                Think::Dynamic(DynamicDelay::Random(r)) => range(&r.min, &r.max),
                Think::Shaped(ShapedDelay::Gaussian(_))
                | Think::Dynamic(DynamicDelay::Gaussian(_)) => None,
            }
        });
        let inner = match &pacing {
            Some(Some(_)) => {
                line(out, depth, "{");
                line(out, depth + 1, "const started = Date.now();");
                depth + 1
            }
            Some(None) => {
                let shown = data_of(&transaction.pacing)?.to_string();
                self.mark(out, depth, Status::LeftOut, "transaction pacing", &format!("the pacing {} of transaction \"{name}\": only a fixed or evenly random time can be written", one_line(&shown)));
                depth
            }
            None => depth,
        };
        line(
            out,
            inner,
            &format!("await vu.transaction({}, async () => {{", self.text(name)?),
        );
        self.nested(Some(name), Some(false), || {
            self.steps(&transaction.steps, out, inner + 1)
        })?;
        line(out, inner, "});");
        if let Some(Some((target, shown))) = pacing {
            line(
                out,
                inner,
                &format!(
                    "// Pacing: \"{}\" takes at least {shown}, from its start to the next step.",
                    one_line(name)
                ),
            );
            line(
                out,
                inner,
                &format!("const rest = {target} - (Date.now() - started);"),
            );
            line(
                out,
                inner,
                "if (rest > 0) await vu.sleep(`${Math.round(rest)}ms`);",
            );
            line(out, depth, "}");
        }
        Ok(())
    }

    /// A CSV Data Set: the next row into `vu.vars`, from a source the module declares once.
    fn csv(&self, csv: &bt_plan::model::Csv, out: &mut String, depth: usize) -> Result<(), String> {
        let file = csv.file.as_str();
        if file.is_empty() || file.contains("${") {
            self.mark(out, depth, Status::Todo, "csv", &format!("read the next row of the CSV file `{file}` here, whose name is computed: `Object.assign(vu.vars, csv(\"data/name.csv\").next(vu));` with a literal path"));
            return Ok(());
        }
        // The reading options as `csv()` takes them, the file aside.
        let mut options = match data_of(csv)? {
            Value::Object(options) => options,
            _ => Map::new(),
        };
        options.remove("file");
        let key = format!("{file}\n{}", Value::Object(options.clone()));
        let known = self.csv.borrow().get(&key).cloned();
        let constant = match known {
            Some(constant) => constant,
            None => {
                let stem = file
                    .rsplit('/')
                    .next()
                    .unwrap_or(file)
                    .split('.')
                    .next()
                    .unwrap_or("data");
                let constant = self.symbol(&format!("{stem} rows"), "rows");
                let head = format!("const {constant} = csv({}", quote(file));
                let options = if options.is_empty() {
                    String::new()
                } else {
                    format!(
                        ", {}",
                        config(&Value::Object(options), &BTreeMap::new()).print(0, head.len() + 2)
                    )
                };
                self.declarations
                    .borrow_mut()
                    .push(format!("{head}{options});\n"));
                self.csv.borrow_mut().insert(key, constant.clone());
                constant
            }
        };
        line(
            out,
            depth,
            &format!("Object.assign(vu.vars, {constant}.next(vu));"),
        );
        Ok(())
    }

    /// A counter: per user in `vu.state`, which a user keeps between iterations; shared, in the
    /// module.
    fn counter(&self, counter: &ir::Counter, out: &mut String, depth: usize) -> Result<(), String> {
        let variable = counter.variable.as_str();
        let start = counter.start.unwrap_or(1);
        let step = counter.step.unwrap_or(1);
        let max = counter.max;
        let per_user = counter.per_user.unwrap_or(true);
        let reset = counter.reset_each_iteration.unwrap_or(false);
        let next = match max {
            Some(max) => {
                format!("last === undefined || last + {step} > {max} ? {start} : last + {step}")
            }
            None => format!("last === undefined ? {start} : last + {step}"),
        };
        let target = vars_member(variable);
        let shown = padded("String(value)".into(), counter.format.as_deref());
        let range = max
            .map(|max| format!(" up to {max}, then from {start} again"))
            .unwrap_or_default();
        if per_user {
            let key = quote(&format!("counter {variable} {}", self.site()));
            line(
                out,
                depth,
                &format!(
                    "// Counter \"{variable}\": from {start} by {step}{range}; each user counts on its own{}.",
                    if reset {
                        ", from the start in each iteration"
                    } else {
                        ""
                    }
                ),
            );
            line(out, depth, "{");
            if reset {
                line(
                    out,
                    depth + 1,
                    &format!("const kept = vu.state[{key}] as [number, number] | undefined;"),
                );
                line(
                    out,
                    depth + 1,
                    "const last = kept && kept[0] === vu.iteration ? kept[1] : undefined;",
                );
                line(out, depth + 1, &format!("const value = {next};"));
                line(
                    out,
                    depth + 1,
                    &format!("vu.state[{key}] = [vu.iteration, value];"),
                );
            } else {
                line(
                    out,
                    depth + 1,
                    &format!("const last = vu.state[{key}] as number | undefined;"),
                );
                line(out, depth + 1, &format!("const value = {next};"));
                line(out, depth + 1, &format!("vu.state[{key}] = value;"));
            }
            line(out, depth + 1, &format!("{target} = {shown};"));
            line(out, depth, "}");
        } else {
            let shared = self.symbol(&format!("{variable} counter"), "counter");
            self.declarations.borrow_mut().push(format!("// The count of counter \"{variable}\", shared by the users that run in one JavaScript runtime.\nlet {shared}: number | undefined;\n"));
            self.mark(out, depth, Status::Approximated, "counter", &format!("JMeter shares counter \"{variable}\" between all users; here only the users of one engine worker share it, so with more workers values repeat"));
            line(out, depth, "{");
            line(out, depth + 1, &format!("const last = {shared};"));
            line(out, depth + 1, &format!("const value = {next};"));
            line(out, depth + 1, &format!("{shared} = value;"));
            line(out, depth + 1, &format!("{target} = {shown};"));
            line(out, depth, "}");
        }
        Ok(())
    }

    /// Random, weighted, round-robin and switch controllers: one option each time.
    fn choose(&self, choose: &ir::Choose, out: &mut String, depth: usize) -> Result<(), String> {
        let options = &choose.options;
        if options.is_empty() {
            return Ok(());
        }
        let count = options.len();
        let by = choose.by;
        line(out, depth, "{");
        let inner = depth + 1;
        let mut tests: Vec<String> = (0..count).map(|i| format!("choice === {i}")).collect();
        match by {
            ir::ChoiceMode::Weight => {
                let weights: Vec<f64> = options.iter().map(|o| o.weight.unwrap_or(1.0)).collect();
                let total: f64 = weights.iter().sum();
                line(
                    out,
                    inner,
                    &format!("const draw = Math.random() * {total};"),
                );
                let mut sum = 0.0;
                tests = weights
                    .iter()
                    .map(|w| {
                        sum += w;
                        format!("draw < {sum}")
                    })
                    .collect();
            }
            ir::ChoiceMode::RoundRobin => {
                let key = quote(&format!("interleave {}", self.site()));
                line(
                    out,
                    inner,
                    "// In turn, per user: vu.state keeps the last one.",
                );
                line(
                    out,
                    inner,
                    &format!(
                        "const choice = (((vu.state[{key}] as number | undefined) ?? -1) + 1) % {count};"
                    ),
                );
                line(out, inner, &format!("vu.state[{key}] = choice;"));
            }
            ir::ChoiceMode::Switch | ir::ChoiceMode::Value => {
                let names = options
                    .iter()
                    .map(|o| self.text(o.when.as_deref().unwrap_or_default()))
                    .collect::<Result<Vec<_>, _>>()?;
                line(
                    out,
                    inner,
                    &format!(
                        "const value = String({});",
                        self.text(choose.value.as_deref().unwrap_or_default())?
                    ),
                );
                let found = format!("[{}].indexOf(value)", names.join(", "));
                // JMeter's Switch Controller: a number is the child's index, the first when out of range.
                let index = if by == ir::ChoiceMode::Switch {
                    format!(
                        "/^\\d+$/.test(value) ? (Number(value) < {count} ? Number(value) : 0) : {found}"
                    )
                } else {
                    found
                };
                match options.iter().position(|o| o.default) {
                    Some(default) => {
                        line(out, inner, &format!("const found = {index};"));
                        line(
                            out,
                            inner,
                            &format!("const choice = found < 0 ? {default} : found;"),
                        );
                    }
                    None => line(out, inner, &format!("const choice = {index};")),
                }
            }
            ir::ChoiceMode::Random => line(
                out,
                inner,
                &format!("const choice = Math.floor(Math.random() * {count});"),
            ),
        }
        for (i, (option, test)) in options.iter().zip(&tests).enumerate() {
            line(
                out,
                inner,
                &format!("{}if ({test}) {{", if i == 0 { "" } else { "} else " }),
            );
            self.steps(&option.steps, out, inner + 1)?;
        }
        line(out, inner, "}");
        line(out, depth, "}");
        Ok(())
    }
}

/// `value` padded with zeros to the length of a `000` format.
fn padded(value: String, format: Option<&str>) -> String {
    match format.filter(|f| !f.is_empty() && f.chars().all(|c| c == '0')) {
        Some(format) => format!("{value}.padStart({}, \"0\")", format.len()),
        None => value,
    }
}

/// What a request passes on as written: its options that have no form of their own in the
/// call, in the order imports have always printed them, and `response: "keep"` with `keep`
/// (an `after` hook reads the body).
fn passed_through(r: &Request, keep: bool) -> Result<Map<String, Value>, String> {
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
    if keep {
        map.insert("response".into(), Value::String("keep".into()));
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

struct RequestCall {
    /// `vu.get("/path"` up to the options.
    head: String,
    options: Option<Code>,
    /// What stands before it: scripts, and comments.
    prelude: Vec<Pre>,
}
impl RequestCall {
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
    fn parallel_call(&self, depth: usize) -> String {
        if let Some(options) = self.options.as_ref().and_then(Code::flat) {
            return format!("{}, {options})", self.head);
        }
        self.call(depth, 0)
    }
    fn statement(&self, out: &mut String, depth: usize) {
        for pre in &self.prelude {
            match pre {
                Pre::Script(code) => {
                    line(out, depth, "{");
                    line(out, depth + 1, VARS);
                    line(out, depth + 1, code);
                    line(out, depth, "}");
                }
                Pre::Note(text) => line(out, depth, text),
            }
        }
        line(out, depth, &format!("await {};", self.call(depth, 7)));
    }
}

/// A plan as a TypeScript project file (`breaktest.config.ts`). What has no TypeScript form is
/// written as a marked comment (see [`emit_project`]).
pub fn emit(plan: &ir::Plan) -> Result<String, String> {
    emit_with(plan, None, &Hints::default()).map(|emitted| emitted.source)
}

/// A plan as a TypeScript project file, with every place the TypeScript does not say what the
/// plan said: a `TODO(bt import)` or `REVIEW(bt import)` comment there, and a [`Manual`] entry.
pub fn emit_project(plan: &ir::Plan, hints: &Hints) -> Result<Emitted, String> {
    emit_with(plan, None, hints)
}

/// The project's settings as data: its name first, then the rest as the plan has it, without
/// `skip` and the flows.
fn settings(plan: &ir::Plan, skip: &[&str]) -> Result<Map<String, Value>, String> {
    let present = |present: bool, value: Result<Value, String>| -> Result<Option<Value>, String> {
        present.then_some(value).transpose()
    };
    let fields = [
        ("version", Some(Value::from(plan.version))),
        ("name", Some(Value::String(plan.name.clone()))),
        ("description", plan.description.clone().map(Value::String)),
        ("seed", plan.seed.map(Value::from)),
        (
            "tests",
            present(!plan.tests.is_empty(), data_of(&plan.tests))?,
        ),
        (
            "profiles",
            present(!plan.profiles.is_empty(), data_of(&plan.profiles))?,
        ),
        (
            "shared",
            (!plan.shared.headers.is_empty() || !plan.shared.transactions.is_empty())
                .then_some(Value::Null),
        ),
        ("flows", (!plan.flows.is_empty()).then_some(Value::Null)),
    ];
    let fields = fields
        .into_iter()
        .filter_map(|(key, value)| Some((key, value?)))
        .collect();
    let mut skipped = vec!["version", "flows", "shared"];
    skipped.extend(skip);
    let mut project = remaining(fields, &skipped);
    let mut ordered = Map::new();
    if let Some(name) = project.remove("name") {
        ordered.insert("name".into(), name);
    }
    ordered.extend(project);
    Ok(ordered)
}

/// The project file, or with `module` the flow module whose one flow is exported by that name.
fn emit_with(plan: &ir::Plan, module: Option<&str>, hints: &Hints) -> Result<Emitted, String> {
    let flows = &plan.flows;
    let headers = &plan.shared.headers;
    let transactions = &plan.shared.transactions;

    let mut taken = BTreeSet::new();
    if let Some(export) = module {
        if flows.len() != 1 {
            return Err("A flow module has exactly one flow".into());
        }
        taken.insert(export.to_owned());
    }
    let names: BTreeMap<String, String> = flows
        .keys()
        .enumerate()
        .map(|(i, key)| {
            (
                key.clone(),
                module
                    .map(str::to_owned)
                    .unwrap_or_else(|| symbol(key, &format!("flow{i}"), &mut taken)),
            )
        })
        .collect();
    let mut emitter = Emitter {
        header_sets: BTreeMap::new(),
        layers: BTreeMap::new(),
        headers,
        fragments: BTreeMap::new(),
        shared: transactions,
        hints,
        taken: RefCell::new(taken),
        notes: RefCell::default(),
        path: RefCell::default(),
        declarations: RefCell::default(),
        csv: RefCell::default(),
        untranslated: RefCell::default(),
        pending: RefCell::default(),
        sites: Cell::new(0),
        loops: Cell::new(0),
        direct: Cell::new(false),
        fragment: RefCell::default(),
        cyclic: cyclic_calls(transactions),
    };
    // A header set with a variable in it is written into its requests instead.
    for (key, set) in headers {
        let mut inside = BTreeSet::new();
        templates(&data_of(set)?.to_string(), &mut inside);
        let constant = inside.is_empty().then(|| emitter.symbol(key, "headers"));
        emitter.header_sets.insert(key.clone(), constant);
    }
    emitter.layers = layers(plan, &emitter.header_sets);
    // In the plan's order, a set that builds on another after it.
    let mut constants = String::new();
    let mut order: Vec<&String> = Vec::new();
    for key in headers
        .keys()
        .filter(|key| emitter.header_sets[*key].is_some())
    {
        for part in emitter
            .layers
            .get(key)
            .map_or(std::slice::from_ref(key), Vec::as_slice)
        {
            if !order.contains(&part) {
                order.push(part);
            }
        }
    }
    for key in order {
        let constant = emitter.header_sets[key].clone().unwrap();
        let mut members = Vec::new();
        if let Some(parent) = emitter
            .layers
            .get(key)
            .and_then(|chain| chain.iter().rev().nth(1))
        {
            members.push((
                None,
                Code::Text(format!(
                    "...{}",
                    emitter.header_sets[parent].as_ref().unwrap()
                )),
            ));
        }
        for (name, value) in lowercase(headers.get(key).unwrap_or(&Default::default())) {
            members.push((Some(name), Code::Text(emitter.text(&value)?)));
        }
        constants.push_str(&format!(
            "const {constant} = {};\n",
            Code::Headers(members).print(0, constant.len() + 9)
        ));
    }
    for key in transactions.keys() {
        let function = emitter.symbol(key, "shared");
        emitter.fragments.insert(key.clone(), function);
    }

    // The functions and flows first: what they need at the top of the module shows meanwhile.
    let mut body = String::new();
    for (key, function) in &emitter.fragments {
        let fragment = &emitter.shared[key];
        body.push_str(&format!("\nasync function {function}(vu: VU) {{\n"));
        *emitter.fragment.borrow_mut() = Some(key.clone());
        emitter.nested(Some(key.as_str()), Some(false), || {
            emitter.steps(&fragment.steps, &mut body, 1)
        })?;
        *emitter.fragment.borrow_mut() = None;
        body.push_str("}\n");
    }
    for (id, flow) in flows {
        let label = flow.name.clone().unwrap_or_else(|| id.clone());
        let mut members = vec![(Some("name".to_owned()), Code::Text(emitter.text(&label)?))];
        let fields = [
            ("name", flow.name.as_ref().map(data_of).transpose()?),
            ("profile", flow.profile.as_ref().map(data_of).transpose()?),
            ("onError", flow.on_error.as_ref().map(data_of).transpose()?),
            (
                "overrides",
                flow.overrides.as_ref().map(data_of).transpose()?,
            ),
            ("setup", (!flow.setup.is_empty()).then_some(Value::Null)),
            (
                "teardown",
                (!flow.teardown.is_empty()).then_some(Value::Null),
            ),
            ("steps", Some(Value::Null)),
        ];
        let fields = fields
            .into_iter()
            .filter_map(|(key, value)| Some((key, value?)))
            .collect();
        for (key, value) in &remaining(fields, &["steps", "setup", "teardown", "name"]) {
            // Configuration is read before a flow runs: its templates stay as they are.
            members.push((Some(key.clone()), config(value, &names)));
        }
        for (key, steps) in [("setup", &flow.setup), ("teardown", &flow.teardown)] {
            if !steps.is_empty() {
                let mut code = format!("{key}: async (vu) => {{\n");
                emitter.nested(Some(format!("{label} {key}").as_str()), Some(false), || {
                    emitter.steps(steps, &mut code, 1)
                })?;
                code.push('}');
                members.push((None, Code::Text(code)));
            }
        }
        let head = format!("export const {} = flow(", names[id]);
        body.push_str(&format!(
            "\n{head}{}, async (vu) => {{\n",
            Code::Object(members).print(0, head.len() + 16)
        ));
        emitter.nested(Some(&label), Some(false), || {
            emitter.steps(&flow.steps, &mut body, 1)
        })?;
        body.push_str("});\n");
    }

    let mut imports = vec![if module.is_none() {
        "defineProject, flow"
    } else {
        "flow"
    }];
    if !emitter.csv.borrow().is_empty() {
        imports.push("csv");
    }
    if !emitter.fragments.is_empty() {
        imports.push("type VU");
    }
    let mut out = format!("import {{ {} }} from \"breaktest\";\n", imports.join(", "));
    // What the import got wrong in a request: said at the top, and in the report.
    let comments: Vec<Manual> = hints
        .comments
        .iter()
        .cloned()
        .chain(ir::check(plan).into_iter().map(|problem| Manual {
            reason: format!("fix `{}`: {}", problem.path, problem.message),
            path: problem.path,
            element: "request".into(),
            status: Status::Todo,
        }))
        .collect();
    if !comments.is_empty() {
        out.push('\n');
        for comment in &comments {
            line(
                &mut out,
                0,
                &format!(
                    "// {}{}",
                    comment.status.marker(),
                    one_line(&comment.reason)
                ),
            );
        }
    }
    if !constants.is_empty() {
        out.push_str("\n// Headers the recorded requests share.\n");
        out.push_str(&constants);
    }
    for declaration in emitter.declarations.borrow().iter() {
        out.push('\n');
        out.push_str(declaration);
    }
    out.push_str(&body);
    let manual = comments.into_iter().chain(emitter.notes.take()).collect();
    if module.is_some() {
        return Ok(Emitted {
            source: out,
            manual,
            flow_names: names,
        });
    }
    out.push_str(&format!(
        "\nexport default defineProject({});\n",
        config(&Value::Object(settings(plan, &[])?), &names).print(0, 29)
    ));
    Ok(Emitted {
        source: out,
        manual,
        flow_names: names,
    })
}

/// The configuration of a new project for `plan`: `defineProject` with the plan's name,
/// profiles and other settings, one per line, and no tests (`tests: {}`), for an import to add
/// its flows and tests to. The plan's flows and shared parts are not written.
pub fn project_config(plan: &ir::Plan) -> Result<String, String> {
    let mut ordered = settings(plan, &["tests"])?;
    ordered.insert("tests".into(), Value::Object(Map::new()));
    Ok(format!(
        "import {{ defineProject }} from \"breaktest\";\n\nexport default defineProject({});\n",
        config(&Value::Object(ordered), &BTreeMap::new()).broken(0)
    ))
}

/// Configuration as data; a `flow:` field names the flow's constant.
fn config(value: &Value, flows: &BTreeMap<String, String>) -> Code {
    match value {
        Value::Array(items) => Code::List(items.iter().map(|item| config(item, flows)).collect()),
        Value::Object(fields) => Code::Object(
            fields
                .iter()
                .map(|(key, value)| {
                    let flow = (key == "flow")
                        .then(|| value.as_str().and_then(|id| flows.get(id)))
                        .flatten();
                    if matches!(key.as_str(), "setup" | "teardown")
                        && let Some(ids) = value.as_array()
                    {
                        let refs = ids
                            .iter()
                            .map(|id| {
                                id.as_str()
                                    .and_then(|id| flows.get(id))
                                    .map(|name| Code::Text(name.clone()))
                                    .unwrap_or_else(|| config(id, flows))
                            })
                            .collect();
                        return (Some(key.clone()), Code::List(refs));
                    }
                    (
                        Some(key.clone()),
                        flow.map(|symbol| Code::Text(symbol.clone()))
                            .unwrap_or_else(|| config(value, flows)),
                    )
                })
                .collect(),
        ),
        other => Code::Text(other.to_string()),
    }
}

/// `vu.vars.name`, or `vu.vars["name"]` for a name that is no identifier.
fn vars_member(key: &str) -> String {
    if is_identifier(key) {
        format!("vu.vars.{key}")
    } else {
        format!("vu.vars[{}]", quote(key))
    }
}

/// Header names as they are written: lowercase. Later names win, as they do when sent.
fn lowercase(headers: &bt_plan::model::Map<String>) -> bt_plan::model::Map<String> {
    let mut out = bt_plan::model::Map::new();
    for (name, value) in headers {
        out.insert(name.to_ascii_lowercase(), value.clone());
    }
    out
}

/// Every step of the plan's flows and shared transactions, disabled ones too.
fn every_step<'a>(plan: &'a ir::Plan, visit: &mut dyn FnMut(&'a Step)) {
    let flows = plan
        .flows
        .values()
        .flat_map(|flow| [&flow.setup, &flow.teardown, &flow.steps]);
    let shared = plan.shared.transactions.values().map(|f| &f.steps);
    for steps in flows.chain(shared) {
        for step in steps {
            step.walk(visit);
        }
    }
}

/// Header sets that build on others: X is written as `{ ...Y, own }` when every request that
/// names X names Y right before it, after everything Y builds on. The result holds such a set
/// with the sets it is made of, itself last; a set on its own is not in it.
fn layers(
    plan: &ir::Plan,
    constants: &BTreeMap<String, Option<String>>,
) -> BTreeMap<String, Vec<String>> {
    let mut lists: Vec<Vec<String>> = Vec::new();
    every_step(plan, &mut |step| {
        if let Step::Request(request) = step
            && !request.use_headers.is_empty()
        {
            lists.push(request.use_headers.clone());
        }
    });
    let uses = |set: &str| {
        lists
            .iter()
            .flat_map(|list| {
                list.iter()
                    .enumerate()
                    .filter(|(_, s)| s.as_str() == set)
                    .map(|(at, _)| (list.clone(), at))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    fn resolve(
        set: &str,
        constants: &BTreeMap<String, Option<String>>,
        uses: &dyn Fn(&str) -> Vec<(Vec<String>, usize)>,
        done: &mut BTreeMap<String, Vec<String>>,
        busy: &mut BTreeSet<String>,
    ) -> Vec<String> {
        if let Some(chain) = done.get(set) {
            return chain.clone();
        }
        let found = uses(set);
        let before: BTreeSet<Option<&String>> = found
            .iter()
            .map(|(list, at)| at.checked_sub(1).map(|i| &list[i]))
            .collect();
        let mut chain = vec![set.to_owned()];
        if let (true, Some(Some(parent))) = (before.len() == 1, before.first())
            && parent.as_str() != set
            && constants.get(*parent).is_some_and(Option::is_some)
            && constants.get(set).is_some_and(Option::is_some)
            && busy.insert(set.to_owned())
        {
            let mut longer = resolve(parent, constants, uses, done, busy);
            longer.push(set.to_owned());
            // Every use names the whole chain, so the set can stand for it.
            if found.iter().all(|(list, at)| {
                *at + 1 >= longer.len() && list[at + 1 - longer.len()..=*at] == longer[..]
            }) {
                chain = longer;
            }
            busy.remove(set);
        }
        done.insert(set.to_owned(), chain.clone());
        chain
    }
    let mut done = BTreeMap::new();
    for set in constants.keys() {
        resolve(set, constants, &uses, &mut done, &mut BTreeSet::new());
    }
    done.into_iter()
        .filter(|(_, chain)| chain.len() > 1)
        .collect()
}

/// A request's sets with every run that a set builds on written as that set.
fn collapse(names: &[String], layers: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    let mut out = Vec::new();
    let mut end = names.len();
    while end > 0 {
        let set = &names[end - 1];
        let length = layers
            .get(set)
            .filter(|chain| chain.len() <= end && names[end - chain.len()..end] == chain[..])
            .map_or(1, Vec::len);
        out.push(set.clone());
        end -= length;
    }
    out.reverse();
    out
}

/// The calls between shared transactions to leave out so that none of them calls itself, by
/// way of others or directly: in the plan's order, each call back to a transaction that is
/// still calling.
fn cyclic_calls(shared: &bt_plan::model::Map<ir::Fragment>) -> BTreeSet<(String, String)> {
    /// `calling` holds the transactions being visited (true) and those done (false).
    fn visit(
        key: &str,
        shared: &bt_plan::model::Map<ir::Fragment>,
        calling: &mut BTreeMap<String, bool>,
        cyclic: &mut BTreeSet<(String, String)>,
    ) {
        calling.insert(key.to_owned(), true);
        let mut found = Vec::new();
        for step in shared.get(key).into_iter().flat_map(|f| &f.steps) {
            step.walk(&mut |step| {
                if let Step::Call(target) = step {
                    found.push(target.clone());
                }
            });
        }
        for target in found {
            match calling.get(&target) {
                Some(true) => {
                    cyclic.insert((key.to_owned(), target));
                }
                Some(false) => {}
                None if shared.contains_key(&target) => visit(&target, shared, calling, cyclic),
                None => {}
            }
        }
        calling.insert(key.to_owned(), false);
    }
    let (mut calling, mut cyclic) = (BTreeMap::new(), BTreeSet::new());
    for key in shared.keys() {
        if !calling.contains_key(key) {
            visit(key, shared, &mut calling, &mut cyclic);
        }
    }
    cyclic
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A plan given as data, as the importers give it, emitted.
    fn emit(plan: &Value) -> Result<String, String> {
        super::emit(&ir::decode(plan)?)
    }
    #[test]
    fn emits_recording_ids_parallel_and_native_checks() {
        let source = json!({"version": 3, "name": "Recorded", "flows": {"browse": {"name": "Browse", "steps": [
            {"parallel": {"maxConcurrency": 2, "steps": [
                {"request": {"path": "/one", "id": "a123", "assert": [{"status": 200}]}},
                {"request": {"path": "/two"}},
            ]}},
        ]}}});
        let output = emit(&source).unwrap();
        assert!(
            output.contains(
                "\n        vu.get(\"/one\", { id: \"a123\", check: [{ status: 200 }] }),\n"
            ),
            "{output}"
        );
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
            vu.get("/assets/photos/a-rather-long-name-of-a-photo.jpg", { id: "photos-a-rather-long-name", headers: { "accept": "image/avif,image/webp,*/*", "referer": "https://shop.example/category/electronics" } }),
            async () => {
                await vu.transaction("Inner", async () => {
                    await vu.get("/inner");
                });
            },
            async () => {
                {
"#;
        assert!(output.contains(expected), "{output}");
        assert!(
            output.contains(
                "                await vu.get(\"/scripted\");\n            },\n        ]);\n"
            ),
            "{output}"
        );
    }
    /// What the check finds in a request is a TODO at the top of the file and in the report.
    #[test]
    fn a_request_the_import_got_wrong_is_marked_at_the_top() {
        let source = json!({"version": 3, "name": "X", "flows": {"x": {"steps": [{"request": {"path": "/", "extract": {"t": {"regex": "("}}}}]}}});
        let emitted = emit_project(&ir::decode(&source).unwrap(), &Hints::default()).unwrap();
        assert!(
            emitted.source.contains("\n// TODO(bt import): fix `flows.x.steps[0].request.extract.t.regex`: not a valid regular expression"),
            "{}",
            emitted.source
        );
        assert_eq!(emitted.manual[0].status, Status::Todo);
        assert_eq!(
            emitted.manual[0].path,
            "flows.x.steps[0].request.extract.t.regex"
        );
    }
    #[test]
    fn rejects_after_scripts_instead_of_silently_changing_verdict() {
        let source = json!({"version": 3, "name": "X", "flows": {"x": {"steps": [{"request": {"path": "/", "after": [{"code": "response.ok = true;"}]}}]}}});
        assert!(emit(&source).is_err());
    }
    /// A recording writes a literal `${` as `$${`: it is sent as recorded, not read as a variable.
    #[test]
    fn recorded_template_text_stays_literal() {
        let source = json!({"version": 3, "name": "X", "flows": {"x": {"steps": [{"request": {"method": "POST", "path": "/a", "body": "price $${total} for ${user}"}}]}}});
        let output = emit(&source).unwrap();
        assert!(
            output.contains(r#"body: `price \${total} for ${vu.vars.user}`"#),
            "{output}"
        );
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
        assert!(
            output.contains(
                r#"const browserHeaders = { "user-agent": "bt" };
const apiHeaders = { ...browserHeaders, "accept": "*/*" };
const apiPostHeaders = { ...apiHeaders, "origin": "https://shop.test" };
const fromHome = { "referer": "https://shop.test/" };
"#
            ),
            "{output}"
        );
        assert!(
            output.contains(r#"await vu.get("/a", { headers: { ...fromHome, ...apiHeaders } });"#),
            "{output}"
        );
        assert!(output.contains(r#"await vu.get("/b", { headers: { ...apiPostHeaders, "x-token": vu.vars.token } });"#), "{output}");
        assert!(
            output.contains(r#"await vu.get("/c", { headers: { ...browserHeaders } });"#),
            "{output}"
        );
        assert!(output.contains(r#"vu.vars.count = "3";"#), "{output}");
        assert!(
            !output.contains("vu.state") && !output.contains("?? \"\""),
            "{output}"
        );
        // Not always after the same set: on its own.
        let mut source = source;
        source["flows"]["shop"]["steps"][3]["request"]["useHeaders"] =
            json!(["from-home", "api-headers"]);
        let mixed = emit(&source).unwrap();
        assert!(
            mixed.contains(r#"const apiHeaders = { "accept": "*/*" };"#),
            "{mixed}"
        );
        assert!(mixed.contains(r#"await vu.get("/a", { headers: { ...fromHome, ...browserHeaders, ...apiHeaders } });"#), "{mixed}");
    }
}

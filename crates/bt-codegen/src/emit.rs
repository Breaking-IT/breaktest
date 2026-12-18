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
mod code;
pub use code::one_line as comment_text;
mod controllers;
mod headers;
pub use headers::{TraceGroups, Traceparent};
mod names;
mod request;
mod steps;
mod text;

use crate::Error;
use crate::ir::{self, Step};
use code::{Code, line, one_line};
use names::symbol;
use serde::Serialize;
use serde_json::{Map, Value};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use text::{data_of, optional};

/// The flow of a one-flow plan as a module of a project: its header sets and shared
/// transactions, and the flow exported as `export`; no `defineProject`, which the project's
/// configuration has. Names in the module cannot clash with the project's: they are its own.
pub fn flow_module(plan: &ir::Plan, export: &str) -> Result<String, Error> {
    flow_module_with_hints(plan, export, &Hints::default())
}

pub fn flow_module_with_hints(
    plan: &ir::Plan,
    export: &str,
    hints: &Hints,
) -> Result<String, Error> {
    Ok(emit_with(plan, Some(export), hints)?.source)
}

/// `name` as an identifier that is not reserved and not in `taken`: `recorded-shop` is
/// `recordedShop`, then `recordedShop2`, …
pub fn identifier(name: &str, taken: &BTreeSet<String>) -> String {
    symbol(name, "recorded", &mut taken.clone())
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
    pub traceparent: Traceparent,
    pub trace_groups: TraceGroups,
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
    /// The file with the comment, in a project of files ([`emit_files`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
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
    /// The helper functions declared so far, by what they do: their names in the module.
    helpers: RefCell<BTreeMap<&'static str, String>>,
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

/// Whether a plan script is TypeScript with the `vars` it was written for.
fn runs_with_vars(code: &str) -> bool {
    bt_plan::typescript::parses(&format!("{VARS}\n{code}"), false)
}
/// A plan script in a block of its own, with the `vars` it was written for.
fn vars_block(out: &mut String, depth: usize, code: &str) {
    line(out, depth, "{");
    line(out, depth + 1, VARS);
    line(out, depth + 1, code);
    line(out, depth, "}");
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
            file: None,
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
    /// How many notes and pending comments there are, to [`Self::rewind`] to.
    fn checkpoint(&self) -> (usize, usize) {
        (self.notes.borrow().len(), self.pending.borrow().len())
    }
    /// Forgets the notes and pending comments since `checkpoint`.
    fn rewind(&self, (notes, pending): (usize, usize)) {
        self.notes.borrow_mut().truncate(notes);
        self.pending.borrow_mut().truncate(pending);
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
}

/// A plan as a TypeScript project file (`breaktest.config.ts`). What has no TypeScript form is
/// written as a marked comment (see [`emit_project`]).
pub fn emit(plan: &ir::Plan) -> Result<String, Error> {
    Ok(emit_with(plan, None, &Hints::default())?.source)
}

/// A plan as a TypeScript project file, with every place the TypeScript does not say what the
/// plan said: a `TODO(bt import)` or `REVIEW(bt import)` comment there, and a [`Manual`] entry.
pub fn emit_project(plan: &ir::Plan, hints: &Hints) -> Result<Emitted, Error> {
    Ok(emit_with(plan, None, hints)?)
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
        // An imported flow library may have no workload yet. Keep the
        // tests object editable so Studio can add the first test later.
        ("tests", Some(data_of(&plan.tests)?)),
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

/// A project as files: the project file, one module per flow, and the module the flows share.
#[derive(Debug, Clone)]
pub struct EmittedFiles {
    /// `breaktest.config.ts`: the project's settings and tests, which import the flows.
    pub config: String,
    /// The flow modules and the shared module, by their path in the project.
    pub modules: Vec<(String, String)>,
    pub manual: Vec<Manual>,
    /// Each flow's export, by the flow's key in the plan.
    pub flow_names: BTreeMap<String, String>,
    /// Each flow's module, by its export: `flows/checkout.ts`.
    pub flow_files: BTreeMap<String, String>,
}

/// A plan as a project of files (see [`emit_project`] for the comments): each flow in a module
/// of its own in `dir` (`flows`, or `flows/<import>` beside a project's own), named after the
/// flow, and what the flows share (header sets, shared transactions, data sources, helpers) in
/// `<dir>/shared.ts`. The project file imports the flows.
pub fn emit_files(plan: &ir::Plan, hints: &Hints, dir: &str) -> Result<EmittedFiles, Error> {
    Ok(files(parts(plan, None, hints)?, dir)?)
}

/// The pieces of a project or flow module, in the order the one-file form writes them.
struct Parts {
    /// What the module needs from `breaktest` besides `defineProject` and `flow`.
    imports: Vec<&'static str>,
    /// Comments for the top: what the import left out outside the flows.
    comments: Vec<Manual>,
    constants: String,
    declarations: Vec<String>,
    /// The shared transactions' functions.
    functions: Vec<String>,
    /// Each flow's key, name and `export const … = flow(…)`.
    flows: Vec<(String, String, String)>,
    manual: Vec<Manual>,
    /// Where each of `manual` is, in its order: the top of the project file, the shared
    /// module, or the flow of that index.
    origins: Vec<Origin>,
    names: BTreeMap<String, String>,
    /// The project's settings, for a project.
    settings: Option<Code>,
}

#[derive(Clone, Copy, PartialEq)]
enum Origin {
    Top,
    Shared,
    Flow(usize),
}

/// The project file, or with `module` the flow module whose one flow is exported by that name.
fn emit_with(plan: &ir::Plan, module: Option<&str>, hints: &Hints) -> Result<Emitted, String> {
    let parts = parts(plan, module, hints)?;
    let mut imports = vec![if module.is_none() {
        "defineProject, flow"
    } else {
        "flow"
    }];
    imports.extend(&parts.imports);
    let mut out = format!("import {{ {} }} from \"breaktest\";\n", imports.join(", "));
    comments(&mut out, &parts.comments);
    if !parts.constants.is_empty() {
        out.push_str("\n// Headers the recorded requests share.\n");
        out.push_str(&parts.constants);
    }
    for declaration in &parts.declarations {
        out.push('\n');
        out.push_str(declaration);
    }
    for code in parts
        .functions
        .iter()
        .chain(parts.flows.iter().map(|(.., code)| code))
    {
        out.push_str(code);
    }
    if let Some(settings) = &parts.settings {
        out.push_str(&format!(
            "\nexport default defineProject({});\n",
            settings.print(0, 29)
        ));
    }
    Ok(Emitted {
        source: out,
        manual: parts.manual,
        flow_names: parts.names,
    })
}

/// What the import left out outside the flows, as comments.
fn comments(out: &mut String, comments: &[Manual]) {
    if !comments.is_empty() {
        out.push('\n');
        for comment in comments {
            line(
                out,
                0,
                &format!(
                    "// {}{}",
                    comment.status.marker(),
                    one_line(&comment.reason)
                ),
            );
        }
    }
}

/// Top-level declarations exported: `const`, `let` and functions.
fn exported(code: &str) -> String {
    let mut out = String::with_capacity(code.len() + 64);
    for part in code.split_inclusive('\n') {
        if ["const ", "let ", "function ", "async function "]
            .iter()
            .any(|start| part.starts_with(start))
        {
            out.push_str("export ");
        }
        out.push_str(part);
    }
    out
}

/// The names a module exports.
fn exports(code: &str) -> Vec<String> {
    code.lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("export ")?;
            let rest = ["async function ", "function ", "const ", "let "]
                .iter()
                .find_map(|start| rest.strip_prefix(start))?;
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$'))
                .collect();
            (!name.is_empty()).then_some(name)
        })
        .collect()
}

/// The identifiers in code (and in its strings: an import too many does no harm).
fn identifiers(code: &str) -> BTreeSet<&str> {
    code.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'))
        .filter(|word| !word.is_empty())
        .collect()
}

/// A file name for a flow: its name in lowercase words joined by `-`.
fn file_name(label: &str, taken: &mut BTreeSet<String>) -> String {
    let mut base = String::new();
    for c in label.chars() {
        if c.is_ascii_alphanumeric() {
            base.push(c.to_ascii_lowercase());
        } else if !base.ends_with('-') && !base.is_empty() {
            base.push('-');
        }
    }
    let base: String = base.trim_end_matches('-').chars().take(60).collect();
    let base = base.trim_end_matches('-');
    let base = if base.is_empty() { "flow" } else { base };
    let name = (1..)
        .map(|n| {
            if n == 1 {
                base.to_owned()
            } else {
                format!("{base}-{n}")
            }
        })
        .find(|name| name != "shared" && !taken.contains(name))
        .expect("a free file name");
    taken.insert(name.clone());
    name
}

fn files(parts: Parts, dir: &str) -> Result<EmittedFiles, String> {
    let dir = dir.trim_end_matches('/');
    let mut modules = Vec::new();
    let mut shared = String::new();
    let imports: Vec<&str> = parts
        .imports
        .iter()
        .copied()
        .filter(|import| *import != "type VU" || !parts.functions.is_empty())
        .collect();
    if !imports.is_empty() {
        shared.push_str(&format!(
            "import {{ {} }} from \"breaktest\";\n",
            imports.join(", ")
        ));
    }
    if !parts.constants.is_empty() {
        shared.push_str("\n// Headers the recorded requests share.\n");
        shared.push_str(&exported(&parts.constants));
    }
    for declaration in &parts.declarations {
        shared.push('\n');
        shared.push_str(&exported(declaration));
    }
    for function in &parts.functions {
        shared.push_str(&exported(function));
    }
    let names = exports(&shared);
    let mut taken = BTreeSet::new();
    let mut flow_files = BTreeMap::new();
    let mut paths = Vec::new();
    let mut config = "import { defineProject } from \"breaktest\";\n".to_owned();
    for (key, label, code) in &parts.flows {
        let export = &parts.names[key];
        let file = file_name(label, &mut taken);
        let used = identifiers(code);
        let needed: Vec<&str> = names
            .iter()
            .map(String::as_str)
            .filter(|name| used.contains(name))
            .collect();
        let mut module = "import { flow } from \"breaktest\";\n".to_owned();
        if !needed.is_empty() {
            module.push_str(&format!(
                "import {{ {} }} from \"./shared\";\n",
                needed.join(", ")
            ));
        }
        module.push_str(code);
        let path = format!("{dir}/{file}.ts");
        paths.push(path.clone());
        config.push_str(&format!("import {{ {export} }} from \"./{dir}/{file}\";\n"));
        flow_files.insert(export.clone(), path.clone());
        modules.push((path, module));
    }
    if !names.is_empty() {
        modules.push((format!("{dir}/shared.ts"), shared));
    }
    comments(&mut config, &parts.comments);
    if let Some(settings) = &parts.settings {
        config.push_str(&format!(
            "\nexport default defineProject({});\n",
            settings.print(0, 29)
        ));
    }
    let manual = parts
        .manual
        .into_iter()
        .zip(&parts.origins)
        .map(|(mut note, origin)| {
            note.file = Some(match origin {
                Origin::Top => "breaktest.config.ts".into(),
                Origin::Shared => format!("{dir}/shared.ts"),
                Origin::Flow(i) => paths[*i].clone(),
            });
            note
        })
        .collect();
    Ok(EmittedFiles {
        config,
        modules,
        manual,
        flow_names: parts.names,
        flow_files,
    })
}

/// The pieces of the project file, or with `module` of the flow module whose one flow is
/// exported by that name.
fn parts(plan: &ir::Plan, module: Option<&str>, hints: &Hints) -> Result<Parts, String> {
    hints.traceparent.check()?;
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
        helpers: RefCell::default(),
        pending: RefCell::default(),
        sites: Cell::new(0),
        loops: Cell::new(0),
        direct: Cell::new(false),
        fragment: RefCell::default(),
        cyclic: cyclic_calls(transactions),
    };
    let constants = emitter.header_constants(plan)?;
    for key in transactions.keys() {
        let function = emitter.symbol(key, "shared");
        emitter.fragments.insert(key.clone(), function);
    }

    // The functions and flows first: what they need at the top of the module shows meanwhile.
    let mut functions = Vec::new();
    let mut flow_codes = Vec::new();
    // Where the notes so far are: (how many there are by then, where they are).
    let mut ends = Vec::new();
    for (key, function) in &emitter.fragments {
        let fragment = &emitter.shared[key];
        let mut body = String::new();
        body.push_str(&format!("\nasync function {function}(vu: VU) {{\n"));
        *emitter.fragment.borrow_mut() = Some(key.clone());
        emitter.nested(Some(key.as_str()), Some(false), || {
            emitter.steps(&fragment.steps, &mut body, 1)
        })?;
        *emitter.fragment.borrow_mut() = None;
        body.push_str("}\n");
        functions.push(body);
    }
    ends.insert(0, (emitter.notes.borrow().len(), Origin::Shared));
    for (id, flow) in flows {
        let mut body = String::new();
        let label = flow.name.clone().unwrap_or_else(|| id.clone());
        let mut members = vec![(Some("name".to_owned()), Code::Text(emitter.text(&label)?))];
        let fields = [
            ("name", optional(&flow.name)?),
            ("profile", optional(&flow.profile)?),
            ("onError", optional(&flow.on_error)?),
            ("overrides", optional(&flow.overrides)?),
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
        if flow.clear_cookies {
            line(&mut body, 1, "vu.cookies.clear();");
        }
        emitter.nested(Some(&label), Some(false), || {
            emitter.steps(&flow.steps, &mut body, 1)
        })?;
        body.push_str("});\n");
        ends.push((emitter.notes.borrow().len(), Origin::Flow(flow_codes.len())));
        flow_codes.push((id.clone(), label, body));
    }

    let mut imports = Vec::new();
    if !emitter.csv.borrow().is_empty() {
        imports.push("csv");
    }
    if !emitter.fragments.is_empty() {
        imports.push("type VU");
    }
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
            file: None,
        }))
        .collect();
    let notes = emitter.notes.take();
    let mut origins = vec![Origin::Top; comments.len()];
    origins.extend((0..notes.len()).map(|i| {
        ends.iter()
            .find(|(end, _)| i < *end)
            .map_or(Origin::Shared, |(_, origin)| *origin)
    }));
    let manual = comments.iter().cloned().chain(notes).collect();
    let settings = match module {
        None => Some(config(&Value::Object(settings(plan, &[])?), &names)),
        Some(_) => None,
    };
    Ok(Parts {
        imports,
        comments,
        constants,
        declarations: emitter.declarations.take(),
        functions,
        flows: flow_codes,
        manual,
        origins,
        names,
        settings,
    })
}

/// The configuration of a new project for `plan`: `defineProject` with the plan's name,
/// profiles and other settings, one per line, and no tests (`tests: {}`), for an import to add
/// its flows and tests to. The plan's flows and shared parts are not written.
pub fn project_config(plan: &ir::Plan) -> Result<String, Error> {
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
                    // Keep even short profile variable maps editable one setting per line.
                    // CSV column names are an array and retain the compact layout.
                    if key == "variables" && value.as_object().is_some_and(|v| !v.is_empty()) {
                        return (
                            Some(key.clone()),
                            Code::Text(config(value, flows).broken(0)),
                        );
                    }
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
        Ok(super::emit(&ir::decode(plan)?)?)
    }
    /// A request's own credentials (a scoped JMeter Authorization Manager) stay on the
    /// request, with each user's values: a TypeScript request takes `auth`.
    #[test]
    fn request_credentials_stay_on_the_request() {
        let source = json!({"version": 3, "name": "Auth", "flows": {"login": {"steps": [
            {"request": {"url": "https://${fedHost}/adfs/ls/wia", "auth": [{
                "url": "https://${fedHost}/adfs/ls/", "username": "${user}", "password": "${password}",
                "domain": "CORP", "mechanism": "ntlm",
            }]}},
        ]}}});
        let output = emit(&source).unwrap();
        assert!(!output.contains("bt import"), "{output}");
        for expected in [
            "url: `https://${vu.vars.fedHost}/adfs/ls/`",
            "username: vu.vars.user",
            "password: vu.vars.password",
            "domain: \"CORP\"",
            "mechanism: \"ntlm\"",
        ] {
            assert!(output.contains(expected), "{expected} in {output}");
        }
    }
    /// Credentials registered for the user (JMeter's Authorization Manager) are one
    /// `vu.auth.add` each, with each user's values, where the step stands.
    #[test]
    fn registered_credentials_are_one_call_each() {
        let source = json!({"version": 3, "name": "Auth", "flows": {"login": {"steps": [
            {"auth": [{
                "url": "https://${fedHost}/adfs/ls/", "username": "${user}", "password": "${password}",
                "domain": "CORP", "mechanism": "ntlm",
            }]},
            {"request": {"url": "https://${fedHost}/adfs/ls/wia"}},
        ]}}});
        let output = emit(&source).unwrap();
        let expected = r#"
    vu.auth.add({
        url: `https://${vu.vars.fedHost}/adfs/ls/`,
        username: vu.vars.user,
        password: vu.vars.password,
        domain: "CORP",
        mechanism: "ntlm",
    });
    await vu.get(`https://${vu.vars.fedHost}/adfs/ls/wia`);
"#;
        assert!(output.contains(expected), "{output}");
    }
    /// A request's own connection settings (a scoped DNS Cache Manager, a sampler's proxy,
    /// source address and content encoding) are options of the TypeScript request.
    #[test]
    fn request_connection_settings_are_request_options() {
        let source = json!({"version": 3, "name": "Route", "flows": {"route": {"steps": [
            {"request": {"method": "POST", "path": "/form", "body": {"form": {"q": "é"}},
                "hosts": {"app.test": "${ip}"},
                "proxy": {"url": "http://${proxyHost}:8080", "username": "${proxyUser}", "password": "${proxyPassword}"},
                "sourceAddress": "10.0.0.2",
                "encoding": "ISO-8859-1"}},
        ]}}});
        let output = emit(&source).unwrap();
        assert!(!output.contains("bt import"), "{output}");
        for expected in [
            "hosts: { \"app.test\": vu.vars.ip }",
            "url: `http://${vu.vars.proxyHost}:8080`",
            "username: vu.vars.proxyUser",
            "password: vu.vars.proxyPassword",
            "sourceAddress: \"10.0.0.2\"",
            "encoding: \"ISO-8859-1\"",
        ] {
            assert!(output.contains(expected), "{expected} in {output}");
        }
    }
    /// JMeter's encoding functions are TypeScript: form encoding and HTML unescaping through
    /// helpers declared once, `__V` as a variable read by name.
    #[test]
    fn encoding_functions_and_variable_reads_by_name_are_typescript() {
        let source = json!({"version": 3, "name": "Encode", "flows": {"post": {"steps": [
            {"request": {"method": "POST", "path": "/trust", "body": "wresult=${urlEncode(${unescapeHtml(${wresult})})}&a=${urlEncode(${a})}&b=${urlDecode(${b})}"}},
            {"request": {"path": "/file/${var(fileIds_${n}, fileIds_${n})}"}},
        ]}}});
        let output = emit(&source).unwrap();
        assert!(!output.contains("untranslated"), "{output}");
        assert!(
            output.contains("wresult=${formEncode(unescapeHtml(vu.vars.wresult))}&a=${formEncode(vu.vars.a)}&b=${decodeURIComponent(String(vu.vars.b).replace(/\\+/g, \" \"))}"),
            "{output}"
        );
        assert!(
            output.contains("String(vu.vars[`fileIds_${vu.vars.n}`] ?? `fileIds_${vu.vars.n}`)"),
            "{output}"
        );
        assert_eq!(
            output.matches("function formEncode(").count(),
            1,
            "{output}"
        );
        assert_eq!(
            output.matches("function unescapeHtml(").count(),
            1,
            "{output}"
        );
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

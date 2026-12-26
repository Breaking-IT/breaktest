//! k6 browser scripts (`import { browser } from 'k6/browser'`) to bt browser flows.
//!
//! Source to source, as the protocol conversion is: the script's own code, values, helpers and
//! comments stay where they are, and only what differs is rewritten. k6's browser API is
//! modelled on Playwright's, so page, locator, frame and keyboard calls mostly pass through to
//! the user's Playwright `Page` (`vu.page()`); the browser and context bt owns per user replace
//! `browser.newContext()` / `newPage()`, literal context options and default timeouts become the
//! flow's `overrides.browser`, `group` is `vu.transaction`, `sleep` is `vu.sleep`, `k6/http`
//! requests are bt's own (recorded) requests, and the usual login-then-`addCookies` hand-over is
//! `vu.cookiesToBrowser()`. What cannot be said faithfully is left in the output as a
//! `TODO(bt import)` comment with the original code, and reported.
use super::options::{self, Lit, Options, Workload};
use bt_plan::ts_syntax::{property, quote};
use oxc_allocator::Allocator;
use oxc_ast::{AstKind, ast::*};
use oxc_parser::Parser;
use oxc_semantic::{NodeId, Semantic, SemanticBuilder, SymbolId};
use oxc_span::{GetSpan, SourceType, Span};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap, HashSet};

/// How a construct of the script fared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Converted; the note says how.
    Info,
    /// Not converted (a `TODO(bt import)` in the output), or converted with a change in
    /// behaviour.
    Warning,
}

/// One entry of the import report.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Finding {
    pub level: Level,
    /// The line of the k6 script it is about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    pub message: String,
}

impl Finding {
    /// The finding as one line for a person, as Studio and `bt import-k6` show it.
    pub fn note(&self) -> String {
        let level = match self.level {
            Level::Info => "info",
            Level::Warning => "warning",
        };
        match self.line {
            Some(line) => format!("{level} (line {line}): {}", self.message),
            None => format!("{level}: {}", self.message),
        }
    }
}

/// Whether the script drives a browser: it imports `k6/browser`.
pub(super) fn is_browser_script(program: &Program) -> bool {
    program.body.iter().any(|s| {
        matches!(s, Statement::ImportDeclaration(i)
            if matches!(i.source.value.as_str(), Some("k6/browser" | "k6/experimental/browser")))
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Name {
    Browser,
    Http,
    Group,
    Sleep,
    Check,
    /// jslib's `check`, whose conditions may be asynchronous.
    CheckAsync,
    Fail,
    Expect,
    /// `networkProfiles` of `k6/browser`, used only as `page.throttleNetwork(networkProfiles['Slow 3G'])`.
    NetworkProfiles,
    RandomInt,
    RandomItem,
    /// A custom metric class of `k6/metrics`.
    Metric(Metric),
}

/// The custom metrics of `k6/metrics`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub(super) enum Metric {
    Trend,
    Counter,
    Rate,
    Gauge,
}

impl Metric {
    pub(super) fn of(name: &str) -> Option<Self> {
        match name {
            "Trend" => Some(Self::Trend),
            "Counter" => Some(Self::Counter),
            "Rate" => Some(Self::Rate),
            "Gauge" => Some(Self::Gauge),
            _ => None,
        }
    }
}

#[derive(Default)]
struct Overrides {
    viewport: Option<String>,
    timeout: Option<String>,
    navigation: Option<String>,
    context: Vec<(String, String)>,
}

struct FlowFn {
    /// The exported function's name (`default` for the default export).
    exec: String,
    /// The function (or arrow) node.
    node: NodeId,
    span: Span,
    /// The TypeScript name the flow is exported as.
    export: String,
    overrides: Overrides,
    context: Option<SymbolId>,
    page: Option<SymbolId>,
}

/// A cookie hand-over through helpers.
struct Across {
    add_stmt: NodeId,
    /// The function that makes the collection and hands it over.
    home: NodeId,
    declaration: NodeId,
    /// Functions that only fill the collection, and the statements that call them.
    collectors: Vec<NodeId>,
    collector_calls: Vec<NodeId>,
    /// Parameters that only pass the collection on (function, index), and the arguments.
    params: Vec<(NodeId, usize)>,
    args: Vec<(NodeId, usize)>,
    /// The emptiness check: its `if`, and the `.size` read.
    check: Option<(NodeId, Span)>,
}

const COPY_NOTE: &str = "it copies every cookie the user's HTTP client holds at that moment into the browser, with the scope the server gave it (a cookie set without a Domain stays for its host only, where the script may have added a leading dot to every domain)";

/// A rewrite that takes the text of the code inside it as converted so far.
enum Task {
    Http(NodeId),
    Sleep(NodeId),
    SwapWaitArgs(NodeId),
    BtContext {
        flow: usize,
        call: NodeId,
        setters: Vec<(&'static str, Span)>,
        viewport: Option<Span>,
    },
    BtPageFromBrowser {
        call: NodeId,
        setters: Vec<(&'static str, Span)>,
        viewport: Option<Span>,
    },
    /// Group callback that is not written inline.
    WrapCallback(Span),
}

struct Edit {
    start: usize,
    end: usize,
    text: String,
    /// Among insertions at one place, lower first.
    order: u8,
    /// A type the TypeScript needs, counted in the report.
    annotation: bool,
}

/// What a conversion of the k6 browser API leaves to bt and Playwright.
const IDENTICAL_NOTE: &str = "Page, locator, frame, keyboard, mouse and context calls are Playwright's (k6's browser API is modelled on it) and pass through unchanged";

struct Cx<'s, 'a> {
    src: &'s str,
    sem: &'a Semantic<'a>,
    edits: Vec<Edit>,
    tasks: Vec<(Span, Task)>,
    /// Statements to replace by a TODO comment with their code, and why.
    todos: Vec<(NodeId, String)>,
    /// Statements to remove.
    removals: Vec<NodeId>,
    /// TODO comments to put on their own line above a statement.
    notes_above: Vec<(NodeId, String)>,
    findings: Vec<Finding>,
    names: HashMap<SymbolId, Name>,
    flows: Vec<FlowFn>,
    responses: HashSet<SymbolId>,
    /// Places that use the user (`vu`): converted calls and `__VU`.
    vu_sites: Vec<NodeId>,
    /// Calls that are awaited now and were not.
    await_sites: Vec<NodeId>,
    /// Functions that must be asynchronous, besides those that await a site.
    async_functions: HashSet<NodeId>,
    helpers: BTreeSet<&'static str>,
    check_names: BTreeSet<String>,
    annotations: usize,
    env: bool,
    contexts_created: usize,
    own_context: bool,
    vu_needed: bool,
    removed: HashSet<NodeId>,
    /// Parameters that receive a k6 response at some call but not at every one.
    maybe_responses: HashSet<SymbolId>,
    /// Parameters and arguments to cut (whole lines kept): `start..end`.
    cuts: Vec<(usize, usize)>,
    /// A parameter typed as bt's response.
    typed_response: bool,
    /// The `k6/metrics` classes the script imports, by their local name: each becomes a class
    /// of the same name that records bt custom samples.
    metric_classes: Vec<(String, Metric)>,
    /// The bindings that hold custom metrics (`const t = new Trend(...)`, or an object of them):
    /// their `add()` takes the user.
    metric_holders: HashSet<SymbolId>,
    /// Imports bt does not have, used where the module loads: a stand-in each (local name,
    /// module), so that the project's configuration evaluates.
    stand_ins: Vec<(String, String)>,
    /// Module-level collections that are per user (`vu.state`): their binding, and the name and
    /// type of their field in the flows' state, with its first value.
    per_user: Vec<(SymbolId, String, &'static str, String)>,
    /// How a helper that takes the user types it: `VU`, or `VU<K6State>` with per-user state.
    vu_type: &'static str,
    /// Imports bt does not have: their local binding, its place, name and module.
    unknown_imports: Vec<(SymbolId, Span, String, String)>,
}

const STATEMENT_ORDER: u8 = 0;
/// What bt's (HTTP) response has.
const BT_RESPONSE: &[&str] = &[
    "status",
    "ok",
    "latency",
    "size",
    "duration",
    "extracted",
    "header",
    "text",
    "bytes",
    "takeBytes",
    "json",
    "releaseBody",
    "request",
];
const NORMAL: u8 = 1;

pub(super) fn convert(
    source: &str,
    export: &str,
    module_name: Option<&str>,
    separate: Option<&str>,
) -> Result<super::Converted, Vec<String>> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::mjs()).parse();
    if !parsed.diagnostics.is_empty() {
        return Err(parsed.diagnostics.iter().map(ToString::to_string).collect());
    }
    let program = allocator.alloc(parsed.program);
    let semantic = SemanticBuilder::new()
        .with_build_nodes(true)
        .build(program)
        .semantic;
    if semantic.scoping().symbol_names().any(|n| n == "vu") {
        return Err(vec![
            "The script declares `vu`, the name the converted flows give their virtual user: rename it before converting".into(),
        ]);
    }
    let mut cx = Cx {
        src: source,
        sem: &semantic,
        edits: vec![],
        tasks: vec![],
        todos: vec![],
        removals: vec![],
        notes_above: vec![],
        findings: vec![],
        names: HashMap::new(),
        flows: vec![],
        responses: HashSet::new(),
        vu_sites: vec![],
        await_sites: vec![],
        async_functions: HashSet::new(),
        helpers: BTreeSet::new(),
        check_names: BTreeSet::new(),
        annotations: 0,
        env: false,
        contexts_created: 0,
        own_context: false,
        vu_needed: false,
        removed: HashSet::new(),
        maybe_responses: HashSet::new(),
        cuts: vec![],
        typed_response: false,
        metric_classes: vec![],
        metric_holders: HashSet::new(),
        stand_ins: vec![],
        unknown_imports: vec![],
        per_user: vec![],
        vu_type: "VU",
    };
    let options = cx.top_level(program, export, module_name)?;
    cx.browser_objects();
    cx.metrics();
    cx.stand_ins();
    cx.responses();
    cx.calls();
    cx.environment();
    cx.handover();
    cx.per_user_state(program);
    cx.propagate();
    cx.annotate();
    cx.module_state(program);
    cx.run_tasks()?;
    cx.statements();
    cx.simplify_try();
    cx.findings.push(Finding {
        level: Level::Info,
        line: None,
        message: IDENTICAL_NOTE.into(),
    });
    cx.assemble(&options, module_name, separate)
}

impl<'s, 'a> Cx<'s, 'a> {
    // ---- places and reports ----

    fn line(&self, pos: usize) -> usize {
        self.src[..pos].matches('\n').count() + 1
    }

    fn report(&mut self, level: Level, span: Span, message: impl Into<String>) {
        let line = Some(self.line(span.start as usize));
        self.findings.push(Finding {
            level,
            line,
            message: message.into(),
        });
    }

    fn text(&self, span: Span) -> &'s str {
        &self.src[span.start as usize..span.end as usize]
    }

    fn edit(&mut self, start: usize, end: usize, text: impl Into<String>) {
        self.edits.push(Edit {
            start,
            end,
            text: text.into(),
            order: NORMAL,
            annotation: false,
        });
    }

    fn annotation(&mut self, start: usize, end: usize, text: impl Into<String>) {
        self.edits.push(Edit {
            start,
            end,
            text: text.into(),
            order: NORMAL,
            annotation: true,
        });
    }

    fn insert(&mut self, at: usize, text: impl Into<String>) {
        self.edit(at, at, text);
    }

    /// The source of `start..end` with the edits recorded inside it applied, which are taken.
    fn take(&mut self, start: usize, end: usize) -> Result<String, String> {
        let mut inner: Vec<Edit> = Vec::new();
        let mut kept = Vec::new();
        for e in std::mem::take(&mut self.edits) {
            if e.start >= start && e.end <= end {
                inner.push(e);
            } else if e.start < end && e.end > start {
                return Err(format!(
                    "Overlapping conversion around line {}; simplify the script there first",
                    self.line(start)
                ));
            } else {
                kept.push(e);
            }
        }
        self.edits = kept;
        self.annotations += inner.iter().filter(|e| e.annotation).count();
        apply(&self.src[..end], start, inner)
    }

    fn drop_inside(&mut self, start: usize, end: usize) {
        self.edits.retain(|e| !(e.start >= start && e.end <= end));
    }

    /// Drop the edits inside `start..end`, except an insertion at `start`, which stays in front.
    fn drop_within(&mut self, start: usize, end: usize) {
        self.edits.retain(|e| {
            !(e.start >= start && e.end <= end) || (e.start == start && e.end == start)
        });
    }

    /// The named functions outside the flows: their binding and node.
    fn named_functions(&self) -> HashMap<SymbolId, NodeId> {
        let sem = self.sem;
        let flows: HashSet<NodeId> = self.flows.iter().map(|f| f.node).collect();
        let mut named: HashMap<SymbolId, NodeId> = HashMap::new();
        for n in sem.nodes().iter() {
            let function = matches!(
                n.kind(),
                AstKind::Function(_) | AstKind::ArrowFunctionExpression(_)
            );
            if !function || flows.contains(&n.id()) {
                continue;
            }
            if let AstKind::Function(f) = n.kind()
                && let Some(s) = f.id.as_ref().and_then(|i| i.symbol_id.get())
            {
                named.insert(s, n.id());
            } else if let AstKind::VariableDeclarator(d) = sem.nodes().parent_kind(n.id())
                && let Some(s) =
                    d.id.get_binding_identifier()
                        .and_then(|i| i.symbol_id.get())
            {
                named.insert(s, n.id());
            }
        }
        named
    }

    fn params_of(&self, function: NodeId) -> Option<&'a FormalParameters<'a>> {
        match self.kind(function) {
            AstKind::Function(f) => Some(&f.params),
            AstKind::ArrowFunctionExpression(f) => Some(&f.params),
            _ => None,
        }
    }

    /// The calls of a named function, when it is only ever called directly.
    fn direct_calls(&self, symbol: SymbolId) -> Option<Vec<NodeId>> {
        let sem = self.sem;
        let mut calls = Vec::new();
        for r in sem.scoping().get_resolved_references(symbol) {
            let parent = sem.nodes().parent_node(r.node_id());
            match parent.kind() {
                AstKind::CallExpression(c)
                    if c.callee.span() == sem.nodes().kind(r.node_id()).span() =>
                {
                    calls.push(parent.id())
                }
                _ => return None,
            }
        }
        Some(calls)
    }

    /// The range that removes item `i` of a comma-separated list, with its comma.
    fn list_cut(spans: &[Span], i: usize, end: Option<u32>) -> (usize, usize) {
        let span = spans[i];
        if i + 1 < spans.len() {
            (span.start as usize, spans[i + 1].start as usize)
        } else if let Some(next) = end {
            (span.start as usize, next as usize)
        } else if i > 0 {
            (spans[i - 1].end as usize, span.end as usize)
        } else {
            (span.start as usize, span.end as usize)
        }
    }

    fn symbol(&self, expr: &Expression) -> Option<SymbolId> {
        match expr.get_inner_expression() {
            Expression::Identifier(id) => self.reference(id),
            _ => None,
        }
    }

    fn reference(&self, id: &IdentifierReference) -> Option<SymbolId> {
        self.sem
            .scoping()
            .get_reference(id.reference_id.get()?)
            .symbol_id()
    }

    fn name(&self, expr: &Expression) -> Option<Name> {
        self.symbol(expr).and_then(|s| self.names.get(&s).copied())
    }

    fn kind(&self, id: NodeId) -> AstKind<'a> {
        self.sem.nodes().kind(id)
    }

    fn parent(&self, id: NodeId) -> NodeId {
        self.sem.nodes().parent_id(id)
    }

    /// The nearest function or arrow around a node (not the node itself).
    fn function_of(&self, id: NodeId) -> Option<NodeId> {
        self.sem.nodes().ancestors(id).find_map(|n| {
            matches!(
                n.kind(),
                AstKind::Function(_) | AstKind::ArrowFunctionExpression(_)
            )
            .then(|| n.id())
        })
    }

    /// The flow a place is in.
    fn flow_at(&self, pos: u32) -> Option<usize> {
        self.flows
            .iter()
            .position(|f| f.span.start <= pos && pos < f.span.end)
    }

    /// The statement a node is part of, for a TODO or a removal.
    fn statement_of(&self, id: NodeId) -> Option<NodeId> {
        let mut at = id;
        loop {
            match self.kind(at) {
                AstKind::ExpressionStatement(_)
                | AstKind::ReturnStatement(_)
                | AstKind::ThrowStatement(_) => return Some(at),
                AstKind::VariableDeclaration(_)
                    if !matches!(
                        self.kind(self.parent(at)),
                        AstKind::ForStatement(_)
                            | AstKind::ForInStatement(_)
                            | AstKind::ForOfStatement(_)
                    ) =>
                {
                    return Some(at);
                }
                AstKind::Program(_)
                | AstKind::Function(_)
                | AstKind::ArrowFunctionExpression(_) => return None,
                _ => at = self.parent(at),
            }
        }
    }

    /// The whitespace a statement's line starts with, when the statement starts the line.
    fn indent(&self, pos: usize) -> &'s str {
        let line_start = self.src[..pos].rfind('\n').map_or(0, |i| i + 1);
        let before = &self.src[line_start..pos];
        if before.trim().is_empty() { before } else { "" }
    }

    // ---- imports, options and the flows ----

    fn top_level(
        &mut self,
        program: &Program<'a>,
        export: &str,
        module_name: Option<&str>,
    ) -> Result<Options, Vec<String>> {
        let sem = self.sem;
        let mut options: Option<(Lit, Span)> = None;
        let mut functions: HashMap<String, (NodeId, Span, Span, Span)> = HashMap::new();
        let mut main = None;
        for statement in &program.body {
            match statement {
                Statement::ImportDeclaration(import) => self.import(import),
                Statement::ExportDefaultDeclaration(d) => match &d.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(f) => {
                        let Some(body) = &f.body else { continue };
                        main = Some((f.node_id.get(), d.span, f.span, body.span, f.params.span));
                    }
                    _ => {
                        return Err(vec![
                            "The default export must be a function declaration".into(),
                        ]);
                    }
                },
                Statement::ExportDeclaration(e) => match &e.declaration {
                    Declaration::FunctionDeclaration(f) => {
                        let name =
                            f.id.as_ref()
                                .map(|i| i.name.to_string())
                                .unwrap_or_default();
                        let Some(body) = &f.body else { continue };
                        match name.as_str() {
                            "handleSummary" => {
                                self.edit(e.span.start as usize, e.span.end as usize, "");
                                self.report(Level::Info, e.span, "handleSummary is left out: bt writes its own summary and reports");
                            }
                            "setup" | "teardown" => {
                                self.edit(e.span.start as usize, f.span.start as usize, "");
                                self.report(
                                        Level::Warning,
                                        e.span,
                                        format!("k6 {name}() runs once per test and passes its data to the iterations; it is kept as a plain function that nothing calls: run it from a setup flow of the test (TODO)"),
                                    );
                                self.notes_above.push((
                                        f.node_id.get(),
                                        format!("k6 {name}() is not called by the converted test; make it a test {name} flow (`{name}: [flow(...)]`) if it is needed"),
                                    ));
                            }
                            _ => {
                                functions
                                    .insert(name, (f.node_id.get(), e.span, f.span, body.span));
                            }
                        }
                    }
                    Declaration::VariableDeclaration(v) => {
                        for d in &v.declarations {
                            let Some(id) = d.id.get_binding_identifier() else {
                                continue;
                            };
                            if id.name == "options" {
                                if let Some(init) = &d.init {
                                    options = Some((Lit::read(init), init.span()));
                                }
                                if v.declarations.len() == 1 {
                                    self.edit(e.span.start as usize, e.span.end as usize, "");
                                }
                                continue;
                            }
                            if let Some(init) = &d.init {
                                let (node, body) = match init.get_inner_expression() {
                                    Expression::ArrowFunctionExpression(a) => {
                                        (a.node_id.get(), a.body.span())
                                    }
                                    Expression::FunctionExpression(f) => match &f.body {
                                        Some(b) => (f.node_id.get(), b.span),
                                        None => continue,
                                    },
                                    _ => continue,
                                };
                                functions
                                    .insert(id.name.to_string(), (node, e.span, init.span(), body));
                            }
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        if let Some((main_node, _, _, _, main_params)) = main
            && main_params.end > main_params.start + 2
            && !self
                .text(main_params)
                .trim_start_matches('(')
                .trim_end_matches(')')
                .trim()
                .is_empty()
        {
            self.report(
                Level::Warning,
                main_params,
                "the default function takes setup() data: bt has no per-test setup data; the parameter is gone (TODO)",
            );
            self.notes_above.push((
                main_node,
                "the k6 default function's parameter (setup data) has no bt equivalent".into(),
            ));
        }
        if let Some((options, _)) = &options {
            options.validate_shared()?;
        }
        let mut reader = options::Reader {
            source: self.src,
            findings: vec![],
        };
        let mut read = reader.read(options.as_ref().map(|(l, s)| (l, *s)));
        self.findings.append(&mut reader.findings);
        // The flows: the default function, unless every scenario runs a function of its own,
        // and each scenario's exec.
        let mut execs: Vec<String> = Vec::new();
        if main.is_some()
            || read.workloads.is_empty()
            || read.workloads.iter().any(|w| w.exec == "default")
        {
            execs.push("default".into());
        }
        for w in &read.workloads {
            if !execs.contains(&w.exec) {
                execs.push(w.exec.clone());
            }
        }
        let mut missing = Vec::new();
        for exec in &execs {
            let display = |cx: &Self| {
                let scenarios: Vec<&Workload> =
                    read.workloads.iter().filter(|w| &w.exec == exec).collect();
                let _ = cx;
                match (scenarios.as_slice(), exec.as_str()) {
                    ([one], _) if one.scenario != "default" => one.scenario.clone(),
                    (_, "default") => module_name.unwrap_or("Imported k6").to_owned(),
                    (_, name) => name.to_owned(),
                }
            };
            if exec == "default" {
                let Some((main_node, main_stmt, main_span, main_body, _)) = main else {
                    return Err(vec!["Missing default flow function".into()]);
                };
                let name = display(self);
                let i = self.flows.len();
                self.edit(
                    main_stmt.start as usize,
                    main_body.start as usize,
                    format!(
                        "export const {export} = flow({}, async (vu) => ",
                        placeholder(i)
                    ),
                );
                self.insert(main_span.end as usize, ");");
                self.flows.push(FlowFn {
                    exec: "default".into(),
                    node: main_node,
                    span: main_span,
                    export: export.to_owned(),
                    overrides: Overrides {
                        context: vec![("name".into(), quote(&name))],
                        ..Default::default()
                    },
                    context: None,
                    page: None,
                });
                continue;
            }
            let Some(&(node, stmt, span, body)) = functions.get(exec) else {
                missing.push(exec.clone());
                continue;
            };
            let name = display(self);
            let i = self.flows.len();
            self.edit(
                stmt.start as usize,
                body.start as usize,
                format!(
                    "export const {exec} = flow({}, async (vu) => ",
                    placeholder(i)
                ),
            );
            let close = if matches!(sem.nodes().kind(node), AstKind::Function(_))
                && matches!(sem.nodes().parent_kind(node), AstKind::ExportDeclaration(_))
            {
                ");"
            } else {
                ")"
            };
            self.insert(span.end as usize, close);
            self.flows.push(FlowFn {
                exec: exec.clone(),
                node,
                span,
                export: exec.clone(),
                overrides: Overrides {
                    context: vec![("name".into(), quote(&name))],
                    ..Default::default()
                },
                context: None,
                page: None,
            });
        }
        for exec in missing {
            self.report(
                Level::Warning,
                Span::new(0, 0),
                format!("a scenario runs exec {exec:?}, which the script does not export as a function: that scenario is left out"),
            );
            read.workloads.retain(|w| w.exec != exec);
        }
        Ok(read)
    }

    fn import(&mut self, import: &ImportDeclaration<'a>) {
        let module = import.source.value.as_str().unwrap_or_default().to_owned();
        let mut unknown = Vec::new();
        let specifiers: &[ImportDeclarationSpecifier] =
            import.specifiers.as_ref().map_or(&[], |v| v.as_slice());
        for s in specifiers {
            let (imported, local) = match s {
                ImportDeclarationSpecifier::ImportSpecifier(s) => {
                    (s.imported.name().to_string(), &s.local)
                }
                ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
                    (s.local.name.to_string(), &s.local)
                }
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                    (format!("* as {}", s.local.name), &s.local)
                }
            };
            let name = match (module.as_str(), imported.as_str()) {
                ("k6/browser" | "k6/experimental/browser", "browser") => Some(Name::Browser),
                ("k6/http", _)
                    if matches!(s, ImportDeclarationSpecifier::ImportDefaultSpecifier(_)) =>
                {
                    Some(Name::Http)
                }
                ("k6/browser" | "k6/experimental/browser", "networkProfiles")
                    if local
                        .symbol_id
                        .get()
                        .is_some_and(|s| self.profiles_all_converted(s)) =>
                {
                    Some(Name::NetworkProfiles)
                }
                ("k6", "group") => Some(Name::Group),
                ("k6", "sleep") => Some(Name::Sleep),
                ("k6", "check") => Some(Name::Check),
                ("k6", "fail") => Some(Name::Fail),
                (m, "check") if m.contains("jslib.k6.io/k6-utils") => Some(Name::CheckAsync),
                (m, "randomIntBetween") if m.contains("jslib.k6.io/k6-utils") => {
                    Some(Name::RandomInt)
                }
                (m, "randomItem") if m.contains("jslib.k6.io/k6-utils") => Some(Name::RandomItem),
                (m, "expect") if m.contains("k6-testing") => Some(Name::Expect),
                ("k6/metrics", class)
                    if matches!(s, ImportDeclarationSpecifier::ImportSpecifier(_)) =>
                {
                    Metric::of(class).map(Name::Metric)
                }
                _ => None,
            };
            match name {
                Some(name) => {
                    if let Some(symbol) = local.symbol_id.get() {
                        self.names.insert(symbol, name);
                    }
                    match name {
                        Name::RandomInt => {
                            if local.name != "randomIntBetween" {
                                unknown.push(format!("{imported} as {}", local.name));
                            } else {
                                self.helpers.insert("randomIntBetween");
                            }
                        }
                        Name::RandomItem => {
                            if local.name != "randomItem" {
                                unknown.push(format!("{imported} as {}", local.name));
                            } else {
                                self.helpers.insert("randomItem");
                            }
                        }
                        Name::Check | Name::CheckAsync => {
                            self.check_names.insert(local.name.to_string());
                        }
                        Name::Metric(metric) => {
                            self.metric_classes.push((local.name.to_string(), metric));
                        }
                        _ => {}
                    }
                }
                None => {
                    if let Some(symbol) = local.symbol_id.get() {
                        self.unknown_imports.push((
                            symbol,
                            local.span,
                            local.name.to_string(),
                            module.clone(),
                        ));
                    }
                    unknown.push(if imported == local.name.as_str() {
                        imported
                    } else {
                        format!("{imported} as {}", local.name)
                    })
                }
            }
        }
        if module == "k6/experimental/browser" {
            self.report(
                Level::Info,
                import.span,
                "k6/experimental/browser is converted as k6/browser: its asynchronous API",
            );
        }
        let statement = import.span;
        if unknown.is_empty() {
            self.remove_span(statement);
        } else {
            let known = specifiers.len() > unknown.len();
            self.report(
                Level::Warning,
                statement,
                format!(
                    "{} from {module} {} no bt equivalent: the import is a TODO, and code that uses {} fails when it runs",
                    unknown.join(", "),
                    if unknown.len() == 1 { "has" } else { "have" },
                    if unknown.len() == 1 { "it" } else { "them" },
                ),
            );
            let original = self.text(statement).to_owned();
            self.edit(
                statement.start as usize,
                statement.end as usize,
                format!(
                    "// TODO(bt import): {} from {module} {} no bt equivalent{}\n// {original}",
                    unknown.join(", "),
                    if unknown.len() == 1 { "has" } else { "have" },
                    if known {
                        "; the rest of this import is converted"
                    } else {
                        ""
                    },
                ),
            );
        }
    }

    /// Remove a statement given by its span, with its line when it is alone on it.
    fn remove_span(&mut self, span: Span) {
        let (start, end) = self.line_range(span.start as usize, span.end as usize);
        self.drop_inside(start, end);
        self.edit(start, end, "");
    }

    /// `start..end` widened to its whole lines when nothing else is on them.
    fn line_range(&self, start: usize, end: usize) -> (usize, usize) {
        let line_start = self.src[..start].rfind('\n').map_or(0, |i| i + 1);
        let rest = &self.src[end..];
        let line_end = rest.find('\n').map_or(self.src.len(), |i| end + i + 1);
        if self.src[line_start..start].trim().is_empty()
            && self.src[end..line_end].trim().is_empty()
        {
            (line_start, line_end)
        } else {
            (start, end)
        }
    }

    // ---- browser, contexts and pages ----

    /// Find each flow's own context and page, and convert the other uses of `browser`.
    fn browser_objects(&mut self) {
        let sem = self.sem;
        for node in sem.nodes().iter() {
            let AstKind::CallExpression(call) = node.kind() else {
                continue;
            };
            let Expression::StaticMemberExpression(m) = &call.callee else {
                continue;
            };
            let method = m.property.name.as_str();
            if self.name(&m.object) == Some(Name::Browser) {
                self.browser_call(node.id(), call, method);
            } else if method == "newPage"
                && let Some(context) = self.symbol(&m.object)
                && let Some(flow) = self.flows.iter().position(|f| f.context == Some(context))
                && self.flows[flow].page.is_none()
                && let Some(binding) = self.declared_await(node.id(), flow)
            {
                let await_span = self.kind(self.parent(node.id())).span();
                self.edit(
                    await_span.start as usize,
                    await_span.end as usize,
                    "await vu.page()",
                );
                self.flows[flow].page = Some(binding);
            }
        }
        // The use of `browser` other than its methods.
        for node in sem.nodes().iter() {
            let AstKind::IdentifierReference(id) = node.kind() else {
                continue;
            };
            if self.reference(id).and_then(|s| self.names.get(&s)) != Some(&Name::Browser) {
                continue;
            }
            let parent = self.kind(self.parent(node.id()));
            if !matches!(parent, AstKind::StaticMemberExpression(_)) {
                self.report(
                    Level::Warning,
                    id.span,
                    "`browser` is used as a value: bt has `await vu.browser()` (Playwright's Browser) instead; convert this by hand (TODO)",
                );
                if let Some(stmt) = self.statement_of(node.id()) {
                    self.notes_above.push((stmt, "k6's `browser` object is `await vu.browser()` in bt (Playwright's Browser)".into()));
                }
            }
        }
    }

    /// The binding of `const x = await <call>` when the statement is directly in the flow's
    /// body (or in a `try` block there), so that it runs once per iteration.
    fn declared_await(&self, call: NodeId, flow: usize) -> Option<SymbolId> {
        let awaited = self.parent(call);
        if !matches!(self.kind(awaited), AstKind::AwaitExpression(_)) {
            return None;
        }
        let declarator = self.parent(awaited);
        let AstKind::VariableDeclarator(d) = self.kind(declarator) else {
            return None;
        };
        let binding = d.id.get_binding_identifier()?.symbol_id.get()?;
        let mut at = self.parent(declarator);
        loop {
            match self.kind(at) {
                AstKind::VariableDeclaration(_) | AstKind::TryStatement(_) => {}
                AstKind::BlockStatement(_) if matches!(self.kind(self.parent(at)), AstKind::TryStatement(t) if t.block.span == self.kind(at).span()) =>
                    {}
                AstKind::FunctionBody(_) => {
                    return (self.parent(at) == self.flows[flow].node).then_some(binding);
                }
                _ => return None,
            }
            at = self.parent(at);
        }
    }

    fn browser_call(&mut self, id: NodeId, call: &CallExpression<'a>, method: &str) {
        let callee = call.callee.span();
        let flow = self.flow_at(call.span.start);
        match method {
            "newContext" | "newPage" => {
                self.contexts_created += 1;
                let first = flow.is_some_and(|f| {
                    self.flows[f].context.is_none() && self.flows[f].page.is_none()
                });
                let binding = flow
                    .filter(|_| first)
                    .and_then(|f| self.declared_await(id, f));
                if let (Some(flow), Some(binding)) = (flow, binding)
                    && let Some((setters, viewport)) = self.context_options(flow, call, method)
                {
                    let task = if method == "newContext" {
                        self.flows[flow].context = Some(binding);
                        Task::BtContext {
                            flow,
                            call: id,
                            setters,
                            viewport,
                        }
                    } else {
                        self.flows[flow].page = Some(binding);
                        Task::BtPageFromBrowser {
                            call: id,
                            setters,
                            viewport,
                        }
                    };
                    let span = self.kind(self.parent(id)).span();
                    self.tasks.push((span, task));
                    return;
                }
                // A context of the flow's own, as k6 made it.
                self.own_context = true;
                self.edit(
                    callee.start as usize,
                    callee.end as usize,
                    format!("(await vu.browser()).{method}"),
                );
                self.rename_timezone(call);
                self.vu_sites.push(id);
                self.report(
                    Level::Info,
                    call.span,
                    format!("browser.{method}() here is a context of the flow's own (`(await vu.browser()).{method}(...)`), kept as written with its close(): it is not the first of the flow, not run once per iteration, or has options bt's settings cannot hold. The flow's browser block/ignore patterns apply to it; viewport, timeouts and context settings do not"),
                );
            }
            "context" => {
                self.edit(
                    call.span.start as usize,
                    call.span.end as usize,
                    "(await vu.browserContext())",
                );
                self.vu_sites.push(id);
                if let Some(owner) = self.function_of(id) {
                    self.async_functions.insert(owner);
                }
            }
            "closeContext" => {
                if flow.is_some_and(|f| {
                    self.flows[f].context.is_some() || self.flows[f].page.is_some()
                }) && let Some(stmt) = self.statement_of(id)
                {
                    self.removals.push(stmt);
                } else {
                    self.edit(
                        callee.start as usize,
                        callee.end as usize,
                        "(await vu.browserContext()).close",
                    );
                    self.vu_sites.push(id);
                    if let Some(owner) = self.function_of(id) {
                        self.async_functions.insert(owner);
                    }
                }
            }
            "isConnected" | "version" => {
                self.edit(
                    callee.start as usize,
                    callee.end as usize,
                    format!("(await vu.browser()).{method}"),
                );
                self.vu_sites.push(id);
                if let Some(owner) = self.function_of(id) {
                    self.async_functions.insert(owner);
                }
            }
            _ => {
                self.report(
                    Level::Warning,
                    call.span,
                    format!(
                        "browser.{method}() is k6-only and has no Playwright equivalent (TODO)"
                    ),
                );
                if let Some(stmt) = self.statement_of(id) {
                    self.todos.push((
                        stmt,
                        format!("k6's browser.{method}() has no Playwright equivalent"),
                    ));
                }
            }
        }
    }

    /// Literal context options go to the flow's overrides; computed ones become a setter on
    /// the context where Playwright has one. None: they cannot, and the context stays the
    /// flow's own.
    fn context_options(
        &mut self,
        flow: usize,
        call: &CallExpression<'a>,
        method: &str,
    ) -> Option<(Vec<(&'static str, Span)>, Option<Span>)> {
        let mut setters = Vec::new();
        let mut viewport = None;
        let mut settings = Overrides::default();
        match call.arguments.as_slice() {
            [] => {}
            [Argument::ObjectExpression(o)] => {
                for p in &o.properties {
                    let ObjectPropertyKind::ObjectProperty(p) = p else {
                        return None;
                    };
                    let key = (!p.computed)
                        .then(|| p.key.static_name())
                        .flatten()
                        .and_then(|k| k.as_str().map(str::to_owned))?;
                    if p.method || p.kind != PropertyKind::Init {
                        return None;
                    }
                    let literal = Lit::read(&p.value).is_literal() && !p.shorthand;
                    let value = p.value.span();
                    let written = self.text(value).to_owned();
                    let setting = match key.as_str() {
                        "timezoneID" => "timezoneId",
                        "viewport" | "bypassCSP" | "colorScheme" | "deviceScaleFactor"
                        | "extraHTTPHeaders" | "geolocation" | "hasTouch" | "httpCredentials"
                        | "ignoreHTTPSErrors" | "isMobile" | "javaScriptEnabled" | "locale"
                        | "offline" | "permissions" | "reducedMotion" | "userAgent" => {
                            match key.as_str() {
                                "viewport" => "viewport",
                                "bypassCSP" => "bypassCSP",
                                "colorScheme" => "colorScheme",
                                "deviceScaleFactor" => "deviceScaleFactor",
                                "extraHTTPHeaders" => "extraHTTPHeaders",
                                "geolocation" => "geolocation",
                                "hasTouch" => "hasTouch",
                                "httpCredentials" => "httpCredentials",
                                "ignoreHTTPSErrors" => "ignoreHTTPSErrors",
                                "isMobile" => "isMobile",
                                "javaScriptEnabled" => "javaScriptEnabled",
                                "locale" => "locale",
                                "offline" => "offline",
                                "permissions" => "permissions",
                                "reducedMotion" => "reducedMotion",
                                _ => "userAgent",
                            }
                        }
                        _ => return None,
                    };
                    if literal {
                        if setting == "viewport" {
                            settings.viewport = Some(written);
                        } else {
                            settings.context.push((setting.into(), written));
                        }
                        continue;
                    }
                    match setting {
                        "viewport" => viewport = Some(value),
                        "extraHTTPHeaders" => setters.push(("setExtraHTTPHeaders", value)),
                        "geolocation" => setters.push(("setGeolocation", value)),
                        "permissions" => setters.push(("grantPermissions", value)),
                        "offline" => setters.push(("setOffline", value)),
                        "httpCredentials" => setters.push(("setHTTPCredentials", value)),
                        _ => return None,
                    }
                }
            }
            _ => return None,
        }
        let target = &mut self.flows[flow].overrides;
        if let Some(v) = settings.viewport {
            target.viewport = Some(v);
        }
        let moved: Vec<String> = settings.context.iter().map(|(k, _)| k.clone()).collect();
        target.context.extend(
            settings
                .context
                .into_iter()
                .map(|(k, v)| (format!("context.{k}"), v)),
        );
        let mut parts = Vec::new();
        if target.viewport.is_some() {
            parts.push("viewport".to_owned());
        }
        parts.extend(moved);
        let place = if method == "newContext" {
            "`await vu.browserContext()`, the user's context bt makes from the flow's browser settings"
        } else {
            "`await vu.page()`, the user's page in the context bt makes from the flow's browser settings"
        };
        let mut message = format!("browser.{method}() is {place}");
        if !parts.is_empty() {
            message.push_str(&format!(
                "; {} {} in the flow's overrides.browser",
                parts.join(", "),
                if parts.len() == 1 { "is" } else { "are" }
            ));
        }
        if !setters.is_empty() || viewport.is_some() {
            let mut calls: Vec<&str> = setters.iter().map(|(m, _)| *m).collect();
            if viewport.is_some() {
                calls.push("page.setViewportSize");
            }
            message.push_str(&format!(
                "; computed options are set by {} when the script runs",
                calls.join(", ")
            ));
        }
        message.push_str("; its close() is bt's");
        self.report(Level::Info, call.span, message);
        Some((setters, viewport))
    }

    fn rename_timezone(&mut self, call: &CallExpression<'a>) {
        if let Some(Argument::ObjectExpression(o)) = call.arguments.first() {
            for p in &o.properties {
                if let ObjectPropertyKind::ObjectProperty(p) = p
                    && !p.computed
                    && p.key
                        .static_name()
                        .and_then(|k| k.as_str().map(str::to_owned))
                        .as_deref()
                        == Some("timezoneID")
                {
                    let key = p.key.span();
                    if p.shorthand {
                        self.insert(key.start as usize, "timezoneId: ");
                    } else {
                        self.edit(key.start as usize, key.end as usize, "timezoneId");
                    }
                }
            }
        }
    }

    fn is_bt_object(&self, expr: &Expression) -> bool {
        self.symbol(expr).is_some_and(|s| {
            self.flows
                .iter()
                .any(|f| f.context == Some(s) || f.page == Some(s))
        })
    }

    // ---- responses of k6/http ----

    fn is_http_call(&self, expr: &Expression) -> bool {
        let Expression::CallExpression(c) = expr.get_inner_expression() else {
            return false;
        };
        let Expression::StaticMemberExpression(m) = &c.callee else {
            return false;
        };
        self.name(&m.object) == Some(Name::Http)
            && matches!(
                m.property.name.as_str(),
                "get"
                    | "head"
                    | "post"
                    | "put"
                    | "patch"
                    | "del"
                    | "options"
                    | "request"
                    | "asyncRequest"
            )
    }

    /// The bindings every value of which is an http response.
    fn responses(&mut self) {
        let sem = self.sem;
        let scoping = sem.scoping();
        let mut candidates = HashSet::new();
        for node in sem.nodes().iter() {
            if let AstKind::VariableDeclarator(d) = node.kind()
                && let Some(init) = &d.init
                && let Some(id) = d.id.get_binding_identifier()
            {
                let init = match init.get_inner_expression() {
                    Expression::AwaitExpression(a) => &a.argument,
                    other => other,
                };
                if self.is_http_call(init)
                    && let Some(s) = id.symbol_id.get()
                {
                    candidates.insert(s);
                }
            }
        }
        for symbol in candidates {
            let all = scoping.get_resolved_references(symbol).all(|r| {
                if !r.is_write() {
                    return true;
                }
                let AstKind::AssignmentExpression(a) = sem.nodes().parent_kind(r.node_id()) else {
                    return false;
                };
                let right = match a.right.get_inner_expression() {
                    Expression::AwaitExpression(w) => &w.argument,
                    other => other,
                };
                self.is_http_call(right)
            });
            if all {
                self.responses.insert(symbol);
            }
        }
        // Through the helpers: a parameter every call passes a response to is a response; one
        // some call does is maybe one, which a conversion never reads silently.
        let named = self.named_functions();
        loop {
            let mut changed = false;
            for (symbol, function) in &named {
                let Some(params) = self.params_of(*function) else {
                    continue;
                };
                let calls = self.direct_calls(*symbol);
                let all_calls: Vec<NodeId> = scoping
                    .get_resolved_references(*symbol)
                    .filter_map(|r| {
                        let parent = sem.nodes().parent_node(r.node_id());
                        matches!(parent.kind(), AstKind::CallExpression(c) if c.callee.span() == sem.nodes().kind(r.node_id()).span())
                            .then(|| parent.id())
                    })
                    .collect();
                for (i, p) in params.items.iter().enumerate() {
                    let Some(param) = p
                        .pattern
                        .get_binding_identifier()
                        .and_then(|b| b.symbol_id.get())
                    else {
                        continue;
                    };
                    if self.responses.contains(&param)
                        || scoping.get_resolved_references(param).any(|r| r.is_write())
                    {
                        continue;
                    }
                    let passed: Vec<bool> = all_calls
                        .iter()
                        .map(|c| match self.kind(*c) {
                            AstKind::CallExpression(c) => c
                                .arguments
                                .get(i)
                                .and_then(Argument::as_expression)
                                .is_some_and(|a| self.is_response(a)),
                            _ => false,
                        })
                        .collect();
                    let sure = calls.is_some()
                        && !passed.is_empty()
                        && passed.iter().all(|p| *p)
                        && p.initializer.is_none();
                    if sure {
                        self.maybe_responses.remove(&param);
                        self.responses.insert(param);
                        changed = true;
                    } else if passed.iter().any(|p| *p) && self.maybe_responses.insert(param) {
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }

    fn maybe_response(&self, expr: &Expression) -> bool {
        self.is_response(expr)
            || self
                .symbol(expr)
                .is_some_and(|s| self.maybe_responses.contains(&s))
    }

    fn is_response(&self, expr: &Expression) -> bool {
        self.symbol(expr)
            .is_some_and(|s| self.responses.contains(&s))
            || self.is_http_call(expr)
    }

    // ---- calls: k6 functions, http, page API ----

    fn calls(&mut self) {
        let sem = self.sem;
        // Check conditions on responses read the response.
        for node in sem.nodes().iter() {
            let AstKind::CallExpression(call) = node.kind() else {
                continue;
            };
            if !matches!(
                self.name(&call.callee),
                Some(Name::Check | Name::CheckAsync)
            ) {
                continue;
            }
            let (Some(value), Some(Argument::ObjectExpression(o))) = (
                call.arguments.first().and_then(Argument::as_expression),
                call.arguments.get(1),
            ) else {
                continue;
            };
            if !self.is_response(value) {
                continue;
            }
            for p in &o.properties {
                if let ObjectPropertyKind::ObjectProperty(p) = p {
                    let params = match &p.value {
                        Expression::ArrowFunctionExpression(f) => &f.params,
                        Expression::FunctionExpression(f) => &f.params,
                        _ => continue,
                    };
                    if let Some(id) = params
                        .items
                        .first()
                        .and_then(|i| i.pattern.get_binding_identifier())
                        .and_then(|i| i.symbol_id.get())
                    {
                        self.responses.insert(id);
                    }
                }
            }
        }
        for node in sem.nodes().iter() {
            match node.kind() {
                AstKind::CallExpression(call) => self.call(node.id(), call),
                AstKind::StaticMemberExpression(m)
                    if !self.is_response(&m.object)
                        && self.maybe_response(&m.object)
                        && !BT_RESPONSE.contains(&m.property.name.as_str())
                        && m.property.name != "cookies" =>
                {
                    let name = m.property.name.to_string();
                    self.report(
                        Level::Warning,
                        m.span,
                        format!("`.{name}` is read from a value that is a k6 response at some calls of this function and not at others: it is not converted (TODO)"),
                    );
                    if let Some(stmt) = self.statement_of(node.id()) {
                        self.notes_above.push((stmt, format!("this value may be a k6 response, whose `.{name}` bt's response does not have: convert it by hand")));
                    }
                }
                AstKind::StaticMemberExpression(m) if self.is_response(&m.object) => self
                    .response_member(
                        node.id(),
                        m.object.span(),
                        m.property.name.as_str(),
                        m.property.span,
                    ),
                AstKind::ComputedMemberExpression(m) if self.is_response(&m.object) => {
                    if let Expression::StringLiteral(s) = &m.expression {
                        let name = s.value.as_str().unwrap_or_default().to_owned();
                        if ["body", "status", "headers", "json", "cookies", "url"]
                            .contains(&name.as_str())
                        {
                            self.report(Level::Warning, m.span, format!("response[{name:?}] is read by name: write response.{name} so the conversion can map it (TODO)"));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn response_member(&mut self, id: NodeId, object: Span, name: &str, property: Span) {
        let parent = self.parent(id);
        match name {
            "status" | "cookies" => {}
            "body" => {
                self.edit(property.start as usize, property.end as usize, "text()");
            }
            "url" => {
                self.edit(property.start as usize, property.end as usize, "request.url");
            }
            "json" => {
                let AstKind::CallExpression(call) = self.kind(parent) else {
                    return;
                };
                if call.callee.span().end != property.end {
                    return;
                }
                let mut read = "json<any>()".to_owned();
                match call.arguments.as_slice() {
                    [] => {}
                    [Argument::StringLiteral(s)] => {
                        let path = s.value.as_str().unwrap_or_default();
                        if path.is_empty()
                            || path.split('.').any(|k| {
                                k.is_empty() || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                            })
                        {
                            self.report(Level::Warning, call.span, format!("response.json({path:?}) uses a k6 selector bt cannot read: read the parsed JSON instead (TODO)"));
                            return;
                        }
                        for key in path.split('.') {
                            if key.bytes().all(|b| b.is_ascii_digit()) {
                                read.push_str(&format!("?.[{key}]"));
                            } else if key.as_bytes()[0].is_ascii_digit() {
                                read.push_str(&format!("?.[{}]", quote(key)));
                            } else {
                                read.push_str(&format!("?.{key}"));
                            }
                        }
                    }
                    _ => {
                        self.report(Level::Warning, call.span, "response.json() with a computed selector: read the parsed JSON instead (TODO)");
                        return;
                    }
                }
                self.annotation(property.start as usize, call.span.end as usize, read);
            }
            "headers" => {
                let header = match self.kind(parent) {
                    AstKind::StaticMemberExpression(h) if h.object.span().end == property.end => {
                        Some((h.span, h.property.name.to_string()))
                    }
                    AstKind::ComputedMemberExpression(h) if h.object.span().end == property.end => {
                        match &h.expression {
                            Expression::StringLiteral(s) => {
                                Some((h.span, s.value.as_str().unwrap_or_default().to_owned()))
                            }
                            _ => None,
                        }
                    }
                    _ => None,
                };
                match header {
                    Some((span, header)) => self.edit(
                        object.end as usize,
                        span.end as usize,
                        format!(".header({})", quote(&header)),
                    ),
                    None => self.report(
                        Level::Warning,
                        property,
                        "response.headers is read as a whole: bt's response reads one header with response.header(name) (TODO)",
                    ),
                }
            }
            "timings" => match self.kind(parent) {
                AstKind::StaticMemberExpression(t) if t.property.name == "duration" => {
                    self.edit(object.end as usize, t.span.end as usize, ".duration");
                }
                _ => self.report(
                    Level::Warning,
                    property,
                    "response.timings other than duration has no bt equivalent (bt's response has duration and latency) (TODO)",
                ),
            },
            "error" | "error_code" | "status_text" | "proto" | "remote_ip" | "remote_port"
            | "tls_version" | "html" | "submitForm" | "clickLink" => {
                self.report(
                    Level::Warning,
                    property,
                    format!("response.{name} has no bt equivalent (TODO)"),
                );
                if let Some(stmt) = self.statement_of(id) {
                    self.notes_above.push((stmt, format!("k6's response.{name} has no bt equivalent")));
                }
            }
            other if !BT_RESPONSE.contains(&other) => {
                self.report(
                    Level::Warning,
                    property,
                    format!("response.{other} is no field of bt's response (TODO)"),
                );
                if let Some(stmt) = self.statement_of(id) {
                    self.notes_above.push((stmt, format!("bt's response has no `{other}`")));
                }
            }
            _ => {}
        }
    }

    fn call(&mut self, id: NodeId, call: &CallExpression<'a>) {
        // k6 functions.
        if let Some(name) = self.name(&call.callee) {
            let callee = call.callee.span();
            match name {
                Name::Group => {
                    self.edit(callee.start as usize, callee.end as usize, "vu.transaction");
                    self.vu_sites.push(id);
                    self.await_site(id);
                    match call.arguments.get(1) {
                        Some(Argument::ArrowFunctionExpression(f)) => {
                            self.async_functions.insert(f.node_id.get());
                        }
                        Some(Argument::FunctionExpression(f)) => {
                            self.async_functions.insert(f.node_id.get());
                        }
                        Some(other) => {
                            let span = other.span();
                            self.tasks.push((span, Task::WrapCallback(span)));
                        }
                        None => {}
                    }
                    if call.arguments.len() > 2 {
                        self.report(
                            Level::Warning,
                            call.span,
                            "group() takes no third argument in k6; it is left as written",
                        );
                    }
                }
                Name::Sleep => {
                    self.edit(callee.start as usize, callee.end as usize, "vu.sleep");
                    self.vu_sites.push(id);
                    self.await_site(id);
                    if let Some(arg) = call.arguments.first() {
                        self.tasks.push((arg.span(), Task::Sleep(id)));
                    }
                }
                Name::Check | Name::CheckAsync => {
                    self.helpers.insert("check");
                    self.vu_sites.push(id);
                    self.insert_vu_argument(call);
                    self.await_site(id);
                    if name == Name::Check
                        && let Some(Argument::ObjectExpression(o)) = call.arguments.get(1)
                        && o.properties.iter().any(|p| matches!(p, ObjectPropertyKind::ObjectProperty(p)
                            if matches!(&p.value, Expression::ArrowFunctionExpression(f) if f.r#async)
                                || matches!(&p.value, Expression::FunctionExpression(f) if f.r#async)))
                    {
                        self.report(
                            Level::Warning,
                            call.span,
                            "k6's check() does not wait for an async condition and counts its promise as passed; the converted check waits for it, so a false condition now fails (changed)",
                        );
                    }
                    if call.arguments.len() > 2 {
                        self.report(Level::Warning, call.span, "check() tags are left out (bt's check samples are named after the condition)");
                    }
                    self.note_once(
                        "check",
                        call.span,
                        Level::Info,
                        "check() records each condition as a sample named after it (in the summary's custom samples); a false one fails the transaction it is in and the flow goes on, as k6 counts a failed check without stopping",
                    );
                }
                Name::Fail => match self.kind(self.parent(id)) {
                    AstKind::ExpressionStatement(_) => {
                        self.edit(
                            callee.start as usize,
                            callee.end as usize,
                            "throw new Error",
                        );
                    }
                    _ => {
                        self.report(
                            Level::Warning,
                            call.span,
                            "fail() inside an expression: write `throw new Error(...)` (TODO)",
                        );
                    }
                },
                Name::Expect => {
                    self.report(
                        Level::Warning,
                        call.span,
                        "expect() from k6-testing has no exact equivalent in bt (Playwright's expect is not part of it): the assertion is a TODO with its code; a Playwright wait (locator.waitFor, page.waitForURL) or `if (...) throw new Error(...)` can replace it",
                    );
                    if let Some(stmt) = self.statement_of(id) {
                        self.todos.push((stmt, "k6-testing's expect() has no bt equivalent: write it as a Playwright wait or a check that throws".into()));
                    }
                }
                Name::Browser
                | Name::Http
                | Name::NetworkProfiles
                | Name::RandomInt
                | Name::RandomItem
                | Name::Metric(_) => {}
            }
            return;
        }
        // Rooted at `expect(...)`: `expect(x).toBeVisible()` is handled at the inner call.
        let Expression::StaticMemberExpression(m) = &call.callee else {
            return;
        };
        let method = m.property.name.as_str();
        if self.name(&m.object) == Some(Name::Http) {
            self.http_call(id, call, method);
            return;
        }
        if self.name(&m.object) == Some(Name::Browser) {
            return;
        }
        match method {
            "waitForFunction" if (2..=3).contains(&call.arguments.len()) => {
                self.tasks.push((call.span, Task::SwapWaitArgs(id)));
                self.note_once(
                    "waitForFunction",
                    call.span,
                    Level::Info,
                    "waitForFunction(fn, options, arg) is Playwright's waitForFunction(fn, arg, options): the arguments are swapped",
                );
            }
            "screenshot" => self.screenshot(id, call),
            "throttleNetwork" if self.throttle_network(id, call, m.property.span) => {}
            "throttleCPU" | "throttleNetwork" | "emulateVisionDeficiency" => {
                self.report(
                    Level::Warning,
                    call.span,
                    format!("page.{method}() is k6-only: Playwright has no such call (TODO with its code)"),
                );
                if let Some(stmt) = self.statement_of(id) {
                    self.todos.push((
                        stmt,
                        format!("k6's page.{method}() has no Playwright equivalent"),
                    ));
                }
            }
            "on" if matches!(call.arguments.first(), Some(Argument::StringLiteral(s)) if s.value.as_str() == Some("metric")) =>
            {
                self.report(
                    Level::Warning,
                    call.span,
                    "page.on('metric') is k6-only (it groups URLs for k6's metrics); bt names browser requests itself (TODO with its code)",
                );
                if let Some(stmt) = self.statement_of(id) {
                    self.todos.push((stmt, "k6's page.on('metric') has no Playwright equivalent; bt names the browser's request samples by method and path".into()));
                }
            }
            "cookies" if call.arguments.len() > 1 => {
                let first = call.arguments[0].span().start as usize;
                let last = call.arguments[call.arguments.len() - 1].span().end as usize;
                self.insert(first, "[");
                self.insert(last, "]");
                self.report(
                    Level::Info,
                    call.span,
                    "context.cookies(a, b) is Playwright's context.cookies([a, b])",
                );
            }
            "evaluate" | "evaluateHandle" if call.arguments.len() > 2 => {
                self.report(
                    Level::Warning,
                    call.span,
                    format!("{method}() with more than one argument: Playwright passes one; put them in an array or object (TODO)"),
                );
                if let Some(stmt) = self.statement_of(id) {
                    self.notes_above.push((stmt, format!("Playwright's {method}(fn, arg) takes one argument: pass the values in an array or object")));
                }
            }
            "size" if call.arguments.is_empty() => {
                self.report(
                    Level::Warning,
                    call.span,
                    "request.size() / response.size() are k6-only: Playwright has request.sizes(), with other fields (TODO)",
                );
            }
            "add"
                if self
                    .root_symbol(&m.object)
                    .is_some_and(|s| self.metric_holders.contains(&s)) =>
            {
                // `trend.add(value, tags)` → `trend.add(vu, value, tags)`: the sample is the user's.
                self.insert_vu_argument(call);
                self.vu_sites.push(id);
            }
            "newContext" => self.rename_timezone(call),
            "setDefaultTimeout" | "setDefaultNavigationTimeout" => {
                self.default_timeout(id, call, method)
            }
            "close" if self.is_bt_object(&m.object) => {
                if let Some(stmt) = self.statement_of(id)
                    && matches!(self.kind(stmt), AstKind::ExpressionStatement(_))
                {
                    self.removals.push(stmt);
                    self.note_once(
                        "close",
                        call.span,
                        Level::Info,
                        "page.close() / context.close() of the user's own page and context are left out: bt closes them when the user ends",
                    );
                }
            }
            _ => {}
        }
    }

    fn note_once(&mut self, _key: &str, span: Span, level: Level, message: &str) {
        if !self.findings.iter().any(|f| f.message == message) {
            self.report(level, span, message);
        }
    }

    fn await_site(&mut self, id: NodeId) {
        self.await_sites.push(id);
    }

    /// `f(a)` → `f(vu, a)`.
    fn insert_vu_argument(&mut self, call: &CallExpression<'a>) {
        let after = call.callee.span().end as usize;
        let Some(open) = self.src[after..call.span.end as usize].find('(') else {
            return;
        };
        let at = after + open + 1;
        self.insert(
            at,
            if call.arguments.is_empty() {
                "vu"
            } else {
                "vu, "
            },
        );
    }

    /// The profile bt names for one of k6's `networkProfiles` keys.
    fn network_profile(key: &str) -> Option<&'static str> {
        match key {
            "No Throttling" => Some("none"),
            // k6's "Fast 3G" is what DevTools calls Slow 4G (562.5 ms, 1.44 Mbit/s, 675 kbit/s).
            "Fast 3G" => Some("slow4g"),
            "Slow 3G" => Some("3g"),
            _ => None,
        }
    }

    /// The key of `networkProfiles['Slow 3G']`.
    fn profile_key(m: &ComputedMemberExpression) -> Option<String> {
        match m.expression.get_inner_expression() {
            Expression::StringLiteral(s) => s.value.as_str().map(str::to_owned),
            _ => None,
        }
    }

    /// Whether every use of the `networkProfiles` import is `page.throttleNetwork(networkProfiles['Known'])`,
    /// which this converts, so the import has nothing left to stand for.
    fn profiles_all_converted(&self, symbol: SymbolId) -> bool {
        self.sem.scoping().get_resolved_references(symbol).all(|r| {
            let member = self.parent(r.node_id());
            let AstKind::ComputedMemberExpression(m) = self.kind(member) else {
                return false;
            };
            if !Self::profile_key(m).is_some_and(|k| Self::network_profile(&k).is_some()) {
                return false;
            }
            let AstKind::CallExpression(c) = self.kind(self.parent(member)) else {
                return false;
            };
            matches!(&c.callee, Expression::StaticMemberExpression(cm) if cm.property.name == "throttleNetwork")
                && c.arguments.len() == 1
                && c.arguments[0].span() == m.span
        })
    }

    /// A number as bt writes it: whole numbers without a decimal point.
    fn number(n: f64) -> String {
        if n.fract() == 0.0 {
            format!("{}", n as i64)
        } else {
            let s = format!("{:.3}", n);
            s.trim_end_matches('0').trim_end_matches('.').to_owned()
        }
    }

    /// A literal number, with a minus sign allowed.
    fn literal_number(expr: &Expression) -> Option<f64> {
        match expr.get_inner_expression() {
            Expression::NumericLiteral(n) => Some(n.value),
            Expression::UnaryExpression(u) if u.operator == UnaryOperator::UnaryNegation => {
                match u.argument.get_inner_expression() {
                    Expression::NumericLiteral(n) => Some(-n.value),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// `page.throttleNetwork(profile | { latency, download, upload })` as `vu.browserNetwork(...)`;
    /// false when the argument is not a literal bt can read (the caller makes a TODO of it).
    fn throttle_network(&mut self, id: NodeId, call: &CallExpression<'a>, _property: Span) -> bool {
        let [arg] = call.arguments.as_slice() else {
            return false;
        };
        let value = match arg {
            Argument::ComputedMemberExpression(m) => {
                let is_profiles = self.name(&m.object) == Some(Name::NetworkProfiles);
                match Self::profile_key(m)
                    .as_deref()
                    .and_then(Self::network_profile)
                {
                    Some(profile) if is_profiles => quote(profile),
                    _ => return false,
                }
            }
            Argument::ObjectExpression(o) => {
                let (mut latency, mut download, mut upload) = (None, None, None);
                for p in &o.properties {
                    let ObjectPropertyKind::ObjectProperty(p) = p else {
                        return false;
                    };
                    let Some(key) = (!p.computed)
                        .then(|| p.key.static_name())
                        .flatten()
                        .and_then(|k| k.as_str().map(str::to_owned))
                    else {
                        return false;
                    };
                    let Some(n) = Self::literal_number(&p.value) else {
                        return false;
                    };
                    match key.as_str() {
                        "latency" => latency = Some(n),
                        "download" => download = Some(n),
                        "upload" => upload = Some(n),
                        _ => return false,
                    }
                }
                let mut fields = Vec::new();
                if let Some(n) = latency.filter(|n| *n > 0.0) {
                    fields.push(format!(
                        "latency: {}",
                        quote(&format!("{}ms", Self::number(n)))
                    ));
                }
                // k6 counts bytes per second, bt kilobits per second.
                if let Some(n) = download.filter(|n| *n > 0.0) {
                    fields.push(format!("downloadKbps: {}", Self::number(n * 8.0 / 1000.0)));
                }
                if let Some(n) = upload.filter(|n| *n > 0.0) {
                    fields.push(format!("uploadKbps: {}", Self::number(n * 8.0 / 1000.0)));
                }
                if fields.is_empty() {
                    quote("none")
                } else {
                    format!("{{ {} }}", fields.join(", "))
                }
            }
            _ => return false,
        };
        let Expression::StaticMemberExpression(m) = &call.callee else {
            return false;
        };
        self.edit(
            m.span.start as usize,
            m.span.end as usize,
            "vu.browserNetwork",
        );
        self.edit(
            arg.span().start as usize,
            arg.span().end as usize,
            value.clone(),
        );
        self.vu_sites.push(id);
        self.await_site(id);
        self.report(
            Level::Info,
            call.span,
            format!("page.throttleNetwork() is `await vu.browserNetwork({value})`: it throttles all the user's pages, now and later, until changed (k6's bytes per second are bt's kilobits per second)"),
        );
        true
    }

    fn screenshot(&mut self, id: NodeId, call: &CallExpression<'a>) {
        let Some(arg) = call.arguments.first() else {
            return;
        };
        let Argument::ObjectExpression(o) = arg else {
            self.report(
                Level::Warning,
                call.span,
                "screenshot() options are computed: bt cannot write a screenshot to a path; take the returned bytes (TODO)",
            );
            if let Some(stmt) = self.statement_of(id) {
                self.notes_above.push((stmt, "bt cannot write files: a `path` in these options fails; use the bytes screenshot() returns".into()));
            }
            return;
        };
        let path = o.properties.iter().enumerate().find_map(|(i, p)| match p {
            ObjectPropertyKind::ObjectProperty(p)
                if !p.computed
                    && p.key
                        .static_name()
                        .and_then(|k| k.as_str().map(str::to_owned))
                        .as_deref()
                        == Some("path") =>
            {
                Some((i, p.span, p.value.span()))
            }
            _ => None,
        });
        let Some((index, span, value)) = path else {
            return;
        };
        let written = self.text(value).to_owned();
        if o.properties.len() == 1 {
            self.edit(o.span.start as usize, o.span.end as usize, "");
        } else {
            // The property and the comma after it (or before it, when last).
            let (start, end) = if index + 1 < o.properties.len() {
                (
                    span.start as usize,
                    o.properties[index + 1].span().start as usize,
                )
            } else {
                (
                    o.properties[index - 1].span().end as usize,
                    span.end as usize,
                )
            };
            self.edit(start, end, "");
        }
        self.report(
            Level::Warning,
            call.span,
            format!("screenshot() is no longer written to {written}: bt cannot write files, so the call returns the image's bytes and they are not kept (changed)"),
        );
    }

    fn default_timeout(&mut self, id: NodeId, call: &CallExpression<'a>, method: &str) {
        let Expression::StaticMemberExpression(m) = &call.callee else {
            return;
        };
        if !self.is_bt_object(&m.object) {
            return;
        }
        let Some(flow) = self.flow_at(call.span.start) else {
            return;
        };
        let [Argument::NumericLiteral(n)] = call.arguments.as_slice() else {
            return;
        };
        let Some(stmt) = self.statement_of(id) else {
            return;
        };
        if !matches!(self.kind(stmt), AstKind::ExpressionStatement(_)) {
            return;
        }
        // Only before the page did anything that the timeout would have applied to.
        let sem = self.sem;
        let before = sem.nodes().iter().any(|n| {
            let AstKind::CallExpression(c) = n.kind() else {
                return false;
            };
            let Expression::StaticMemberExpression(cm) = &c.callee else {
                return false;
            };
            c.span.start < call.span.start
                && c.span.start >= self.flows[flow].span.start
                && self.is_bt_object(&cm.object)
                && !matches!(
                    cm.property.name.as_str(),
                    "setDefaultTimeout"
                        | "setDefaultNavigationTimeout"
                        | "addInitScript"
                        | "setExtraHTTPHeaders"
                        | "setViewportSize"
                        | "newPage"
                        | "context"
                )
        });
        if before || n.value < 0.0 {
            return;
        }
        let value = options::format_duration(std::time::Duration::from_secs_f64(n.value / 1000.0));
        let setting = if method == "setDefaultTimeout" {
            self.flows[flow].overrides.timeout = Some(value.clone());
            "timeout"
        } else {
            self.flows[flow].overrides.navigation = Some(value.clone());
            "navigationTimeout"
        };
        self.removals.push(stmt);
        self.report(
            Level::Info,
            call.span,
            format!(
                "{method}({}) is the flow's overrides.browser.{setting}: {value}",
                n.value
            ),
        );
    }

    fn http_call(&mut self, id: NodeId, call: &CallExpression<'a>, method: &str) {
        match method {
            "get" | "head" | "post" | "put" | "patch" | "del" | "options" | "request"
            | "asyncRequest" => {
                self.tasks.push((call.span, Task::Http(id)));
                self.vu_sites.push(id);
                if !matches!(self.kind(self.parent(id)), AstKind::AwaitExpression(_)) {
                    self.await_site(id);
                } else if let Some(owner) = self.function_of(id) {
                    self.async_functions.insert(owner);
                }
                self.note_once(
                    "http",
                    call.span,
                    Level::Info,
                    "k6/http requests are bt's own requests (vu.get, vu.post, ...): recorded as request samples, with their headers and bodies in a validation",
                );
            }
            _ => {
                self.report(
                    Level::Warning,
                    call.span,
                    format!(
                        "http.{method}() is not converted (TODO with its code){}",
                        if method == "batch" {
                            ": write the requests as vu.parallel([...])"
                        } else {
                            ""
                        }
                    ),
                );
                if let Some(stmt) = self.statement_of(id) {
                    self.todos
                        .push((stmt, format!("k6's http.{method}() is not converted")));
                }
            }
        }
    }

    // ---- __ENV, __VU, __ITER ----

    fn environment(&mut self) {
        let sem = self.sem;
        for node in sem.nodes().iter() {
            let AstKind::IdentifierReference(id) = node.kind() else {
                continue;
            };
            if self.reference(id).is_some() {
                continue;
            }
            match id.name.as_str() {
                "__ENV" => {
                    let parent = self.parent(node.id());
                    let key = match self.kind(parent) {
                        AstKind::StaticMemberExpression(m) => Some(m.property.name.to_string()),
                        AstKind::ComputedMemberExpression(m) => match &m.expression {
                            Expression::StringLiteral(s) => s.value.as_str().map(str::to_owned),
                            _ => None,
                        },
                        _ => None,
                    };
                    let Some(key) = key else {
                        self.report(Level::Warning, id.span, "__ENV is used as a whole: bt reads one value with env(name, fallback) (TODO)");
                        continue;
                    };
                    let member = self.kind(parent).span();
                    self.env = true;
                    let grand = self.parent(parent);
                    if let AstKind::LogicalExpression(l) = self.kind(grand)
                        && matches!(l.operator.as_str(), "||" | "??")
                        && l.left.span() == member
                        && let Expression::StringLiteral(_) = &l.right
                    {
                        let fallback = self.text(l.right.span()).to_owned();
                        self.edit(
                            l.span.start as usize,
                            l.span.end as usize,
                            format!("env({}, {fallback})", quote(&key)),
                        );
                    } else {
                        self.edit(
                            member.start as usize,
                            member.end as usize,
                            format!("env({}, \"\")", quote(&key)),
                        );
                    }
                    self.note_once("env", id.span, Level::Info, "__ENV.NAME is env(\"NAME\", fallback): a value given with --param NAME=value (bt does not read the process environment); unset, it is the fallback, \"\" when the script has none");
                }
                "__VU" | "__ITER" => {
                    if self.function_of(node.id()).is_none() {
                        self.report(
                            Level::Warning,
                            id.span,
                            format!("{} outside a function has no bt equivalent (TODO)", id.name),
                        );
                        continue;
                    }
                    // A slot keeps its number and counts its iterations across the new user
                    // bt makes each iteration, as a k6 VU does across its fresh contexts.
                    let (to, how) = if id.name == "__VU" {
                        (
                            "vu.slot",
                            "the user's slot in its workload, from 1, the same in every iteration",
                        )
                    } else {
                        (
                            "vu.slotIteration",
                            "the slot's iteration, from 0, counted across the new user of each iteration",
                        )
                    };
                    self.edit(id.span.start as usize, id.span.end as usize, to);
                    self.vu_sites.push(node.id());
                    self.note_once(
                        id.name.as_str(),
                        id.span,
                        Level::Info,
                        &format!(
                            "{} is {to}: {how}; slots are numbered per workload (k6 numbers VUs across the test)",
                            id.name
                        ),
                    );
                }
                _ => {}
            }
        }
    }

    // ---- custom metrics and what bt does not have ----

    /// The binding a member chain (`a.b[c]`) starts from.
    fn root_symbol(&self, expr: &Expression) -> Option<SymbolId> {
        let mut e = expr.get_inner_expression();
        loop {
            match e {
                Expression::StaticMemberExpression(m) => e = m.object.get_inner_expression(),
                Expression::ComputedMemberExpression(m) => e = m.object.get_inner_expression(),
                _ => return self.symbol(e),
            }
        }
    }

    /// The statement that declares what a node is part of, with its `export`.
    fn declaring_statement(&self, id: NodeId) -> Option<NodeId> {
        let stmt = self.statement_of(id)?;
        let parent = self.parent(stmt);
        Some(
            if matches!(self.kind(parent), AstKind::ExportNamedDeclaration(_)) {
                parent
            } else {
                stmt
            },
        )
    }

    /// `k6/metrics`: each `new Trend(...)` (Counter, Rate, Gauge) stays as written and makes an
    /// object of the class of that name the output defines, which records bt custom samples
    /// (`vu.sample`). The binding that holds it, alone or in an object or array, is a metric
    /// holder: its `add()` calls take the user, which reaches helpers as other converted
    /// calls do.
    fn metrics(&mut self) {
        let sem = self.sem;
        let mut holders = Vec::new();
        for node in sem.nodes().iter() {
            let AstKind::NewExpression(new) = node.kind() else {
                continue;
            };
            let Some(Name::Metric(metric)) = self.name(&new.callee) else {
                continue;
            };
            let class = self.text(new.callee.span()).to_owned();
            let name = match new.arguments.first() {
                Some(Argument::StringLiteral(s)) => s.value.as_str().map(quote),
                _ => None,
            }
            .unwrap_or_else(|| "(computed name)".into());
            let mut at = self.parent(node.id());
            let holder = loop {
                match self.kind(at) {
                    AstKind::ObjectProperty(_)
                    | AstKind::ObjectExpression(_)
                    | AstKind::ArrayExpression(_)
                    | AstKind::ParenthesizedExpression(_) => at = self.parent(at),
                    AstKind::VariableDeclarator(d) => {
                        break d
                            .id
                            .get_binding_identifier()
                            .and_then(|i| i.symbol_id.get());
                    }
                    _ => break None,
                }
            };
            match holder {
                Some(holder) => holders.push(holder),
                None => {
                    self.report(
                        Level::Warning,
                        new.span,
                        format!("this {class} is not kept in a variable (or an object of them): its add() calls are not converted and need the user first, `add(vu, value, tags)` (TODO)"),
                    );
                    if let Some(stmt) = self.statement_of(node.id()) {
                        self.notes_above.push((stmt, "a custom metric's add() takes the user first in bt: `add(vu, value, tags)`".into()));
                    }
                    continue;
                }
            }
            match metric {
                Metric::Trend => self.report(
                    Level::Info,
                    new.span,
                    format!("Trend {name} is bt custom samples: each add(value, tags) is vu.sample() with the value as its time in milliseconds, named after the trend with k6's tags as its sub-metrics are (`name{{tag:value}}`); they are with the summary's custom samples"),
                ),
                _ => {
                    let how = match metric {
                        Metric::Counter => "each add(value) is a custom sample with the value as its time: their count is the count of add() calls and count × average is the counter's total",
                        Metric::Rate => "each add(value) is a 0 ms custom sample named after the rate with `: true` or `: false` after it (k6 counts a non-zero value as true): the rate is the share of `true` samples, and a false value fails nothing, as in k6",
                        _ => "each add(value) is a custom sample with the value as its time: k6 keeps the last value, bt's summary has the samples' minimum, maximum and average",
                    };
                    self.report(
                        Level::Warning,
                        new.span,
                        format!("{class} {name} has no bt equivalent and is approximated with custom samples: {how} (changed)"),
                    );
                    if let Some(stmt) = self.declaring_statement(node.id()) {
                        self.notes_above.push((
                            stmt,
                            format!("REVIEW(bt import): approximated: bt has no k6 {class}; {how} (see the class {class} above)"),
                        ));
                    }
                }
            }
        }
        // What else uses a holder: only `holder.add(...)` (also `holder.x.add(...)`) and reading
        // its `name` are converted.
        for holder in holders {
            self.metric_holders.insert(holder);
            for r in sem.scoping().get_resolved_references(holder) {
                let mut at = r.node_id();
                let mut last = None;
                loop {
                    let parent = self.parent(at);
                    match self.kind(parent) {
                        AstKind::StaticMemberExpression(m)
                            if m.object.span() == self.kind(at).span() =>
                        {
                            last = Some(m.property.name.as_str());
                        }
                        AstKind::ComputedMemberExpression(m)
                            if m.object.span() == self.kind(at).span() =>
                        {
                            last = None;
                        }
                        _ => break,
                    }
                    at = parent;
                }
                let called = matches!(self.kind(self.parent(at)), AstKind::CallExpression(c) if c.callee.span() == self.kind(at).span());
                if (called && last == Some("add")) || (!called && last == Some("name")) {
                    continue;
                }
                let span = self.kind(at).span();
                self.report(
                    Level::Warning,
                    span,
                    "a custom metric is used other than by add(): an add() reached this way is not converted and needs the user first, `add(vu, value, tags)` (TODO)",
                );
                if let Some(stmt) = self.statement_of(at) {
                    self.notes_above.push((stmt, "a custom metric's add() takes the user first in bt: `add(vu, value, tags)`".into()));
                }
            }
        }
    }

    /// The imports bt does not have that the script uses where it loads (k6's init code, at
    /// module level): bt evaluates the module to read the project's configuration, so each
    /// gets a stand-in that does nothing while the module loads and throws, naming the import,
    /// once a flow uses it.
    fn stand_ins(&mut self) {
        let unknown = std::mem::take(&mut self.unknown_imports);
        for (symbol, span, name, module) in &unknown {
            let at_load = self
                .sem
                .scoping()
                .get_resolved_references(*symbol)
                .any(|r| self.function_of(r.node_id()).is_none());
            if !at_load {
                continue;
            }
            self.stand_ins.push((name.clone(), module.clone()));
            self.report(
                Level::Warning,
                *span,
                format!("{name} from {module} is used where the script loads: a stand-in keeps the project's configuration loading (it does nothing there) and throws once a flow uses it (TODO)"),
            );
        }
        self.unknown_imports = unknown;
    }

    // ---- the cookie hand-over ----

    fn handover(&mut self) {
        let sem = self.sem;
        let mut sources = Vec::new();
        let mut adds = Vec::new();
        for node in sem.nodes().iter() {
            match node.kind() {
                AstKind::StaticMemberExpression(m)
                    if m.property.name == "cookies" && self.maybe_response(&m.object) =>
                {
                    sources.push(node.id());
                }
                AstKind::CallExpression(c) => {
                    if let Expression::StaticMemberExpression(m) = &c.callee
                        && m.property.name == "addCookies"
                    {
                        adds.push(node.id());
                    }
                }
                _ => {}
            }
        }
        if sources.is_empty() {
            return;
        }
        // One context in the script: every addCookies is on the user's context.
        if self.contexts_created <= 1 && !self.own_context {
            let named = self.named_functions();
            for add in &adds {
                if let Some(across) = self.recognize_across(*add, &named) {
                    let removed = self.apply_across(across);
                    self.leftover(&sources, &removed);
                    return;
                }
            }
            for add in &adds {
                if let Some((statements, declarations, add_stmt)) = self.recognize(&sources, *add) {
                    self.apply_local(statements, declarations, add_stmt);
                    return;
                }
            }
        }
        self.leftover(&sources, &[]);
    }

    fn lines_of(&self, ids: &[NodeId]) -> String {
        let mut lines: Vec<usize> = ids
            .iter()
            .map(|i| self.line(self.kind(*i).span().start as usize))
            .collect();
        lines.sort_unstable();
        lines.dedup();
        lines
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn apply_local(
        &mut self,
        statements: Vec<NodeId>,
        declarations: Vec<NodeId>,
        add_stmt: NodeId,
    ) {
        let all: Vec<NodeId> = statements.iter().chain(&declarations).copied().collect();
        let removed = self.lines_of(&all);
        let add_span = self.kind(add_stmt).span();
        let (start, end) = (add_span.start as usize, add_span.end as usize);
        self.drop_inside(start, end);
        self.edit(start, end, "await vu.cookiesToBrowser();");
        if let Some(owner) = self.function_of(add_stmt) {
            self.async_functions.insert(owner);
        }
        self.vu_sites.push(add_stmt);
        self.removals.extend(statements);
        self.removals.extend(declarations);
        self.report(
            Level::Info,
            add_span,
            format!("collecting the responses' cookies (lines {removed}) and context.addCookies() is `await vu.cookiesToBrowser()`: {COPY_NOTE}"),
        );
    }

    /// Every `.cookies` read of a k6 response not removed with a hand-over: a TODO above it
    /// and a warning, never silent.
    fn leftover(&mut self, sources: &[NodeId], removed: &[Span]) {
        let mut statements = Vec::new();
        for s in sources {
            let pos = self.kind(*s).span().start;
            if removed.iter().any(|r| r.start <= pos && pos < r.end) {
                continue;
            }
            if let Some(stmt) = self.statement_of(*s)
                && !statements.contains(&stmt)
            {
                statements.push(stmt);
            }
        }
        if statements.is_empty() {
            return;
        }
        let lines = self.lines_of(&statements);
        for stmt in &statements {
            self.notes_above.push((*stmt, "bt responses have no `cookies`: copy the HTTP client's cookies into the browser with `await vu.cookiesToBrowser()` instead".into()));
        }
        let span = self.kind(statements[0]).span();
        self.report(
            Level::Warning,
            span,
            format!("response.cookies is read (lines {lines}) in a way the converter does not recognise as a hand-over to the browser: bt's responses have no cookies, so this code fails or finds none; `await vu.cookiesToBrowser()` copies the HTTP client's cookies into the browser (TODO)"),
        );
    }

    /// A collection made in one function, passed through helpers to one that fills it from
    /// response cookies, maybe checked for emptiness, and given to `addCookies`.
    fn recognize_across(&self, add: NodeId, named: &HashMap<SymbolId, NodeId>) -> Option<Across> {
        let sem = self.sem;
        let scoping = sem.scoping();
        let add_stmt = self.statement_of(add)?;
        if !matches!(self.kind(add_stmt), AstKind::ExpressionStatement(_)) {
            return None;
        }
        let AstKind::CallExpression(add_call) = self.kind(add) else {
            return None;
        };
        let [arg] = add_call.arguments.as_slice() else {
            return None;
        };
        let arg = arg.span();
        if !self.pure(arg, false) {
            return None;
        }
        let home = self.function_of(add)?;
        let inside = |span: Span, pos: u32| span.start <= pos && pos < span.end;
        // The one collection the argument reads; nothing else from outside it.
        let mut collection = None;
        for n in sem.nodes().iter() {
            let AstKind::IdentifierReference(id) = n.kind() else {
                continue;
            };
            if !inside(arg, id.span.start) {
                continue;
            }
            let Some(s) = self.reference(id) else {
                continue;
            };
            if inside(arg, scoping.symbol_span(s).start) {
                continue;
            }
            let declaration = self.declaration_statement(s)?;
            if self.function_of(declaration) != Some(home) || !self.empty_collection(declaration) {
                return None;
            }
            if collection.is_some_and(|c| c != s) {
                return None;
            }
            collection = Some(s);
        }
        let collection = collection?;
        let declaration = self.declaration_statement(collection)?;
        let declared = self.kind(declaration).span();
        let mut across = Across {
            add_stmt,
            home,
            declaration,
            collectors: vec![],
            collector_calls: vec![],
            params: vec![],
            args: vec![],
            check: None,
        };
        let mut work = vec![collection];
        let mut seen = HashSet::new();
        while let Some(alias) = work.pop() {
            if !seen.insert(alias) {
                continue;
            }
            for r in scoping.get_resolved_references(alias) {
                if r.is_write() {
                    return None;
                }
                let at = sem.nodes().kind(r.node_id()).span();
                if alias == collection && (inside(arg, at.start) || inside(declared, at.start)) {
                    continue;
                }
                let parent = sem.nodes().parent_node(r.node_id());
                match parent.kind() {
                    AstKind::CallExpression(c) => {
                        let index = c.arguments.iter().position(|a| a.span() == at)?;
                        let helper = self.symbol(&c.callee)?;
                        let function = *named.get(&helper)?;
                        let params = self.params_of(function)?;
                        let param = params.items.get(index)?;
                        if param.initializer.is_some() {
                            return None;
                        }
                        let param_symbol =
                            param.pattern.get_binding_identifier()?.symbol_id.get()?;
                        let calls = self.direct_calls(helper)?;
                        if self.collector(function, param_symbol) {
                            // Called on its own, for this collection only.
                            for call in &calls {
                                let stmt = self.statement_of(*call)?;
                                let AstKind::ExpressionStatement(e) = self.kind(stmt) else {
                                    return None;
                                };
                                if e.expression.get_inner_expression().span()
                                    != self.kind(*call).span()
                                {
                                    return None;
                                }
                                let AstKind::CallExpression(cc) = self.kind(*call) else {
                                    return None;
                                };
                                let passed = cc
                                    .arguments
                                    .get(index)
                                    .and_then(Argument::as_expression)
                                    .and_then(|a| self.symbol(a));
                                if !passed.is_some_and(|p| {
                                    p == collection || seen.contains(&p) || work.contains(&p)
                                }) && *call != parent.id()
                                {
                                    return None;
                                }
                                if !across.collector_calls.contains(&stmt) {
                                    across.collector_calls.push(stmt);
                                }
                            }
                            if !across.collectors.contains(&function) {
                                across.collectors.push(function);
                            }
                        } else {
                            // Passed on: the parameter goes, and the argument at each call.
                            if self.uses_arguments(function) {
                                return None;
                            }
                            for call in &calls {
                                let AstKind::CallExpression(cc) = self.kind(*call) else {
                                    return None;
                                };
                                if !matches!(cc.arguments.get(index), Some(Argument::Identifier(_)))
                                {
                                    return None;
                                }
                                if !across.args.contains(&(*call, index)) {
                                    across.args.push((*call, index));
                                }
                            }
                            if !across.params.contains(&(function, index)) {
                                across.params.push((function, index));
                            }
                            work.push(param_symbol);
                        }
                    }
                    AstKind::StaticMemberExpression(m)
                        if alias == collection
                            && matches!(m.property.name.as_str(), "size" | "length")
                            && across.check.is_none() =>
                    {
                        let stmt = self.emptiness(parent.id(), add_stmt)?;
                        across.check = Some((stmt, m.span));
                    }
                    _ => return None,
                }
            }
        }
        if across.collectors.is_empty() {
            return None;
        }
        Some(across)
    }

    /// Whether `function` does nothing but fill `param` from what it computes.
    fn collector(&self, function: NodeId, param: SymbolId) -> bool {
        let AstKind::Function(f) = self.kind(function) else {
            return false;
        };
        if !matches!(self.kind(self.parent(function)), AstKind::Program(_)) {
            return false;
        }
        let Some(body) = &f.body else { return false };
        if body.statements.is_empty() || !body.statements.iter().all(|s| self.pure(s.span(), false))
        {
            return false;
        }
        let Some(writes) = self.writes(body.span) else {
            return false;
        };
        let reads_cookies = self.sem.nodes().iter().any(|n| {
            matches!(n.kind(), AstKind::StaticMemberExpression(m)
                if m.property.name == "cookies" && body.span.start <= m.span.start && m.span.end <= body.span.end
                    && self.maybe_response(&m.object))
        });
        reads_cookies && writes.iter().all(|w| *w == param)
    }

    fn uses_arguments(&self, function: NodeId) -> bool {
        let span = self.kind(function).span();
        self.sem.nodes().iter().any(|n| {
            matches!(n.kind(), AstKind::IdentifierReference(i)
                if i.name == "arguments" && span.start <= i.span.start && i.span.end <= span.end)
        })
    }

    fn empty_collection(&self, declaration: NodeId) -> bool {
        let AstKind::VariableDeclaration(v) = self.kind(declaration) else {
            return false;
        };
        let [decl] = v.declarations.as_slice() else {
            return false;
        };
        match &decl.init {
            Some(Expression::ArrayExpression(a)) => a.elements.is_empty(),
            Some(Expression::ObjectExpression(o)) => o.properties.is_empty(),
            Some(Expression::NewExpression(n)) => {
                matches!(&n.callee, Expression::Identifier(i) if matches!(i.name.as_str(), "Map" | "Set") && self.reference(i).is_none())
                    && n.arguments.is_empty()
            }
            _ => false,
        }
    }

    /// `if (c.size === 0)` (or `== 0`, `< 1`, `!c.size`) in the block of the hand-over, before
    /// it, with only pure statements between: the `if`.
    fn emptiness(&self, member: NodeId, add_stmt: NodeId) -> Option<NodeId> {
        let sem = self.sem;
        let parent = self.parent(member);
        let member_span = self.kind(member).span();
        let test = match self.kind(parent) {
            AstKind::BinaryExpression(b)
                if b.left.span() == member_span
                    && matches!(
                        (b.operator.as_str(), &b.right),
                        ("===" | "==" | "<=", Expression::NumericLiteral(n)) if n.value == 0.0
                    )
                    || matches!((b.operator.as_str(), &b.right), ("<", Expression::NumericLiteral(n)) if n.value == 1.0) =>
            {
                parent
            }
            AstKind::UnaryExpression(u) if u.operator.as_str() == "!" => parent,
            _ => return None,
        };
        let AstKind::IfStatement(i) = self.kind(self.parent(test)) else {
            return None;
        };
        if i.test.span() != self.kind(test).span() {
            return None;
        }
        let stmt = self.parent(test);
        let block = self.parent(stmt);
        if block != self.parent(add_stmt) {
            return None;
        }
        let statements: &[Statement] = match self.kind(block) {
            AstKind::FunctionBody(b) => &b.statements,
            AstKind::BlockStatement(b) => &b.body,
            _ => return None,
        };
        let at = statements
            .iter()
            .position(|s| s.span() == self.kind(stmt).span())?;
        let add = statements
            .iter()
            .position(|s| s.span() == self.kind(add_stmt).span())?;
        if at >= add
            || !statements[at + 1..add]
                .iter()
                .all(|s| self.pure(s.span(), false))
        {
            return None;
        }
        let _ = sem;
        Some(stmt)
    }

    /// Remove the collecting, and hand the cookies over where the script checked or added
    /// them. Returns what was removed.
    fn apply_across(&mut self, across: Across) -> Vec<Span> {
        let sem = self.sem;
        let mut removed = Vec::new();
        let mut involved = vec![across.declaration, across.add_stmt];
        for f in &across.collectors {
            let span = self.kind(*f).span();
            removed.push(span);
            self.removals.push(*f);
            involved.push(*f);
            // The comment lines right above the function describe it.
            let line_start = self.src[..span.start as usize]
                .rfind('\n')
                .map_or(0, |i| i + 1);
            let mut start = line_start;
            while start > 0 {
                let previous = self.src[..start - 1].rfind('\n').map_or(0, |i| i + 1);
                if self.src[previous..start].trim_start().starts_with("//") {
                    start = previous;
                } else {
                    break;
                }
            }
            if start < line_start {
                self.cuts.push((start, line_start));
            }
        }
        for s in &across.collector_calls {
            removed.push(self.kind(*s).span());
            self.removals.push(*s);
            involved.push(*s);
        }
        self.removals.push(across.declaration);
        let mut helpers = Vec::new();
        for (function, index) in &across.params {
            let Some(params) = self.params_of(*function) else {
                continue;
            };
            let spans: Vec<Span> = params.items.iter().map(|p| p.span).collect();
            let end = params.rest.as_ref().map(|r| r.span.start);
            self.cuts.push(Self::list_cut(&spans, *index, end));
            helpers.push(*function);
        }
        for (call, index) in &across.args {
            let AstKind::CallExpression(c) = self.kind(*call) else {
                continue;
            };
            let spans: Vec<Span> = c.arguments.iter().map(GetSpan::span).collect();
            self.cuts.push(Self::list_cut(&spans, *index, None));
            involved.push(*call);
        }
        let add_span = self.kind(across.add_stmt).span();
        let names: Vec<String> = helpers
            .iter()
            .filter_map(|f| match self.kind(*f) {
                AstKind::Function(f) => f.id.as_ref().map(|i| i.name.to_string()),
                _ => None,
            })
            .collect();
        let collectors: Vec<String> = across
            .collectors
            .iter()
            .filter_map(|f| match self.kind(*f) {
                AstKind::Function(f) => f.id.as_ref().map(|i| i.name.to_string()),
                _ => None,
            })
            .collect();
        let check_note = match across.check {
            Some((stmt, member)) => {
                let name = ["copied", "copiedCookies", "cookiesCopied"]
                    .into_iter()
                    .find(|n| !sem.scoping().symbol_names().any(|s| s == *n))
                    .unwrap_or("copiedCookies");
                let start = self.kind(stmt).span().start as usize;
                let indent = self.indent(start).to_owned();
                self.edits.push(Edit {
                    start,
                    end: start,
                    text: format!("const {name} = await vu.cookiesToBrowser();\n{indent}"),
                    order: STATEMENT_ORDER,
                    annotation: false,
                });
                self.edit(member.start as usize, member.end as usize, name);
                self.removals.push(across.add_stmt);
                involved.push(stmt);
                format!("; its emptiness check tests the number of cookies copied (`{name}`)")
            }
            None => {
                let (start, end) = (add_span.start as usize, add_span.end as usize);
                self.drop_inside(start, end);
                self.edit(start, end, "await vu.cookiesToBrowser();");
                String::new()
            }
        };
        self.async_functions.insert(across.home);
        self.vu_sites.push(across.add_stmt);
        let lines = self.lines_of(&involved);
        let passing = if names.is_empty() {
            String::new()
        } else {
            format!(
                "; the collection is no longer passed through {} (it was only passed on: the parameter and its arguments are removed)",
                names.join(", ")
            )
        };
        self.report(
            Level::Info,
            add_span,
            format!(
                "the cookies collected from the responses by {} (lines {lines}) and context.addCookies() of them are `await vu.cookiesToBrowser()`{check_note}{passing}: {COPY_NOTE}",
                collectors.join(", ")
            ),
        );
        removed
    }

    /// The statements that collect response cookies for one `addCookies`, the declarations of
    /// what they collect into, and the `addCookies` statement, when that is all they do.
    fn recognize(
        &self,
        sources: &[NodeId],
        add: NodeId,
    ) -> Option<(Vec<NodeId>, Vec<NodeId>, NodeId)> {
        let sem = self.sem;
        let add_stmt = self.statement_of(add)?;
        let AstKind::ExpressionStatement(_) = self.kind(add_stmt) else {
            return None;
        };
        let AstKind::CallExpression(add_call) = self.kind(add) else {
            return None;
        };
        let [arg] = add_call.arguments.as_slice() else {
            return None;
        };
        let arg = arg.span();
        if !self.pure(arg, false) {
            return None;
        }
        let inside = |span: Span, pos: u32| span.start <= pos && pos < span.end;
        let mut statements: Vec<NodeId> = Vec::new();
        for s in sources {
            if inside(arg, self.kind(*s).span().start) {
                continue;
            }
            let stmt = self.cookie_statement(*s)?;
            if !statements.contains(&stmt) {
                statements.push(stmt);
            }
        }
        let scoping = sem.scoping();
        let mut declarations: Vec<NodeId> = Vec::new();
        loop {
            let spans: Vec<Span> = statements.iter().map(|s| self.kind(*s).span()).collect();
            let mut collections = HashSet::new();
            for span in &spans {
                collections.extend(self.writes(*span)?);
            }
            // Read in the addCookies argument too.
            for n in sem.nodes().iter() {
                if let AstKind::IdentifierReference(id) = n.kind()
                    && inside(arg, id.span.start)
                    && let Some(s) = self.reference(id)
                    && !inside(arg, scoping.symbol_span(s).start)
                    && !self.names.contains_key(&s)
                {
                    collections.insert(s);
                }
            }
            let mut grown = false;
            for symbol in &collections {
                let declaration = self.declaration_statement(*symbol)?;
                if !declarations.contains(&declaration) {
                    declarations.push(declaration);
                }
                let declared = self.kind(declaration).span();
                for r in scoping.get_resolved_references(*symbol) {
                    let pos = sem.nodes().kind(r.node_id()).span().start;
                    if inside(arg, pos)
                        || inside(declared, pos)
                        || spans.iter().any(|s| inside(*s, pos))
                    {
                        continue;
                    }
                    let stmt = self.cookie_statement(r.node_id())?;
                    if stmt == add_stmt {
                        return None;
                    }
                    if !statements.contains(&stmt) {
                        statements.push(stmt);
                        grown = true;
                    }
                }
            }
            if !grown {
                break;
            }
        }
        // What is collected starts empty.
        for d in &declarations {
            let AstKind::VariableDeclaration(v) = self.kind(*d) else {
                return None;
            };
            let [decl] = v.declarations.as_slice() else {
                return None;
            };
            let empty = match &decl.init {
                None => true,
                Some(Expression::ArrayExpression(a)) => a.elements.is_empty(),
                Some(Expression::ObjectExpression(o)) => o.properties.is_empty(),
                Some(Expression::NewExpression(n)) => {
                    matches!(&n.callee, Expression::Identifier(i) if matches!(i.name.as_str(), "Map" | "Set") && self.reference(i).is_none())
                        && n.arguments.is_empty()
                }
                _ => false,
            };
            if !empty {
                return None;
            }
        }
        if statements.contains(&add_stmt) || declarations.contains(&add_stmt) {
            return None;
        }
        Some((statements, declarations, add_stmt))
    }

    /// The declaring statement of a binding.
    fn declaration_statement(&self, symbol: SymbolId) -> Option<NodeId> {
        let declaration = self.sem.scoping().symbol_declaration(symbol);
        let mut at = declaration;
        loop {
            match self.kind(at) {
                AstKind::VariableDeclaration(_) => {
                    return (!matches!(
                        self.kind(self.parent(at)),
                        AstKind::ForStatement(_)
                            | AstKind::ForInStatement(_)
                            | AstKind::ForOfStatement(_)
                    ))
                    .then_some(at);
                }
                AstKind::VariableDeclarator(_) | AstKind::BindingIdentifier(_) => {
                    at = self.parent(at)
                }
                _ => return None,
            }
        }
    }

    /// The outermost statement around `id` that does nothing but compute and collect values.
    fn cookie_statement(&self, id: NodeId) -> Option<NodeId> {
        let mut found = None;
        for n in self.sem.nodes().ancestors(id) {
            let statement = matches!(
                n.kind(),
                AstKind::ExpressionStatement(_)
                    | AstKind::VariableDeclaration(_)
                    | AstKind::ForStatement(_)
                    | AstKind::ForInStatement(_)
                    | AstKind::ForOfStatement(_)
                    | AstKind::IfStatement(_)
                    | AstKind::BlockStatement(_)
                    | AstKind::WhileStatement(_)
            );
            if matches!(
                n.kind(),
                AstKind::Function(_)
                    | AstKind::ArrowFunctionExpression(_)
                    | AstKind::FunctionBody(_)
                    | AstKind::Program(_)
            ) {
                break;
            }
            if !statement {
                continue;
            }
            if matches!(n.kind(), AstKind::VariableDeclaration(_))
                && matches!(
                    self.kind(self.parent(n.id())),
                    AstKind::ForStatement(_)
                        | AstKind::ForInStatement(_)
                        | AstKind::ForOfStatement(_)
                )
            {
                continue;
            }
            let looping = matches!(
                n.kind(),
                AstKind::ForStatement(_)
                    | AstKind::ForInStatement(_)
                    | AstKind::ForOfStatement(_)
                    | AstKind::WhileStatement(_)
            );
            if !self.pure(n.kind().span(), looping) {
                break;
            }
            if !matches!(n.kind(), AstKind::BlockStatement(_)) {
                found = Some(n.id());
            }
        }
        found
    }

    /// Whether code only computes values and changes collections: no awaits, no calls but
    /// those of collections, strings and the global helpers, no leaving the function.
    fn pure(&self, span: Span, looping: bool) -> bool {
        const METHODS: &[&str] = &[
            "now",
            "floor",
            "ceil",
            "round",
            "trunc",
            "abs",
            "max",
            "min",
            "parse",
            "isFinite",
            "isNaN",
            "set",
            "get",
            "has",
            "add",
            "push",
            "map",
            "filter",
            "forEach",
            "entries",
            "values",
            "keys",
            "from",
            "assign",
            "startsWith",
            "endsWith",
            "replace",
            "replaceAll",
            "slice",
            "substring",
            "trim",
            "toLowerCase",
            "toUpperCase",
            "includes",
            "concat",
            "split",
            "join",
            "indexOf",
            "find",
            "some",
            "every",
            "reduce",
            "flat",
            "flatMap",
            "isArray",
            "fromEntries",
            "toString",
            "unshift",
        ];
        const GLOBALS: &[&str] = &[
            "String",
            "Number",
            "Boolean",
            "parseInt",
            "parseFloat",
            "decodeURIComponent",
            "encodeURIComponent",
        ];
        let inside = |s: Span| span.start <= s.start && s.end <= span.end;
        let in_function = |id: NodeId| {
            self.sem.nodes().ancestors(id).any(|a| {
                matches!(
                    a.kind(),
                    AstKind::Function(_) | AstKind::ArrowFunctionExpression(_)
                ) && inside(a.kind().span())
            })
        };
        for n in self.sem.nodes().iter() {
            let kind = n.kind();
            if !inside(kind.span()) {
                continue;
            }
            match kind {
                AstKind::AwaitExpression(_)
                | AstKind::YieldExpression(_)
                | AstKind::TaggedTemplateExpression(_)
                | AstKind::ImportExpression(_)
                | AstKind::ThrowStatement(_) => return false,
                AstKind::ReturnStatement(_) if !in_function(n.id()) => return false,
                AstKind::BreakStatement(b) if b.label.is_some() || !looping => return false,
                AstKind::ContinueStatement(c) if c.label.is_some() || !looping => return false,
                AstKind::CallExpression(c) => {
                    let allowed = match &c.callee {
                        Expression::StaticMemberExpression(m) => {
                            METHODS.contains(&m.property.name.as_str())
                                && self.root_name(&m.object).is_none()
                        }
                        Expression::Identifier(i) => {
                            GLOBALS.contains(&i.name.as_str()) && self.reference(i).is_none()
                        }
                        _ => false,
                    };
                    if !allowed {
                        return false;
                    }
                }
                AstKind::NewExpression(c)
                    if !matches!(&c.callee, Expression::Identifier(i)
                        if matches!(i.name.as_str(), "Map" | "Set" | "Array" | "Object" | "Date") && self.reference(i).is_none()) =>
                {
                    return false;
                }
                _ => {}
            }
        }
        true
    }

    /// A k6 module object an expression starts with (`http`, `browser`).
    fn root_name(&self, expr: &Expression) -> Option<Name> {
        let mut e = expr.get_inner_expression();
        loop {
            match e {
                Expression::StaticMemberExpression(m) => e = m.object.get_inner_expression(),
                Expression::ComputedMemberExpression(m) => e = m.object.get_inner_expression(),
                Expression::CallExpression(c) => e = c.callee.get_inner_expression(),
                _ => return self.name(e),
            }
        }
    }

    /// The bindings declared outside `span` that code inside it changes. None when it changes
    /// one in a way that is not a collection's.
    fn writes(&self, span: Span) -> Option<HashSet<SymbolId>> {
        const MUTATING: &[&str] = &[
            "set", "push", "add", "delete", "clear", "splice", "unshift", "pop", "shift", "sort",
            "reverse",
        ];
        let sem = self.sem;
        let scoping = sem.scoping();
        let inside = |s: Span| span.start <= s.start && s.end <= span.end;
        let mut out = HashSet::new();
        let mut outer = |symbol: SymbolId| {
            if !inside(scoping.symbol_span(symbol)) {
                out.insert(symbol);
            }
        };
        for n in sem.nodes().iter() {
            if !inside(n.kind().span()) {
                continue;
            }
            if let AstKind::IdentifierReference(id) = n.kind() {
                let Some(s) = self.reference(id) else {
                    continue;
                };
                let reference = scoping.get_reference(id.reference_id.get()?);
                if reference.is_write() {
                    outer(s);
                }
                // `x.push(...)`, `x.a = ...`, `x[k] = ...`.
                let parent = sem.nodes().parent_node(n.id());
                match parent.kind() {
                    AstKind::StaticMemberExpression(m) => {
                        let grand = sem.nodes().parent_kind(parent.id());
                        if matches!(grand, AstKind::CallExpression(c) if c.callee.span() == m.span)
                            && MUTATING.contains(&m.property.name.as_str())
                        {
                            outer(s);
                        }
                        if matches!(grand, AstKind::AssignmentExpression(a) if a.left.span() == m.span)
                        {
                            outer(s);
                        }
                    }
                    AstKind::ComputedMemberExpression(m) => {
                        let grand = sem.nodes().parent_kind(parent.id());
                        if matches!(grand, AstKind::AssignmentExpression(a) if a.left.span() == m.span)
                        {
                            outer(s);
                        }
                    }
                    _ => {}
                }
            }
        }
        Some(out)
    }

    // ---- vu and async through the helpers ----

    fn propagate(&mut self) {
        let sem = self.sem;
        let scoping = sem.scoping();
        let flows: HashSet<NodeId> = self.flows.iter().map(|f| f.node).collect();
        // The named functions: their binding and node.
        let mut named: HashMap<SymbolId, NodeId> = HashMap::new();
        for n in sem.nodes().iter() {
            match n.kind() {
                AstKind::Function(f) if !flows.contains(&n.id()) => {
                    if let Some(s) = f.id.as_ref().and_then(|i| i.symbol_id.get()) {
                        named.insert(s, n.id());
                    } else if let AstKind::VariableDeclarator(d) = sem.nodes().parent_kind(n.id())
                        && let Some(s) =
                            d.id.get_binding_identifier()
                                .and_then(|i| i.symbol_id.get())
                    {
                        named.insert(s, n.id());
                    }
                }
                AstKind::ArrowFunctionExpression(_) if !flows.contains(&n.id()) => {
                    if let AstKind::VariableDeclarator(d) = sem.nodes().parent_kind(n.id())
                        && let Some(s) =
                            d.id.get_binding_identifier()
                                .and_then(|i| i.symbol_id.get())
                    {
                        named.insert(s, n.id());
                    }
                }
                _ => {}
            }
        }
        let originally_async = |id: NodeId| match sem.nodes().kind(id) {
            AstKind::Function(f) => f.r#async,
            AstKind::ArrowFunctionExpression(f) => f.r#async,
            _ => false,
        };
        // The outermost function outside the flows around a place.
        let outside_flows = |id: NodeId| -> Option<NodeId> {
            let mut found = None;
            for a in sem.nodes().ancestors(id) {
                if flows.contains(&a.id()) {
                    return None;
                }
                if matches!(
                    a.kind(),
                    AstKind::Function(_) | AstKind::ArrowFunctionExpression(_)
                ) {
                    found = Some(a.id());
                }
            }
            found
        };
        let mut needs_vu: HashSet<NodeId> = HashSet::new();
        let mut needs_async: HashSet<NodeId> = self.async_functions.clone();
        let mut vu_sites = std::mem::take(&mut self.vu_sites);
        let mut await_sites = std::mem::take(&mut self.await_sites);
        let mut handled_calls: HashSet<NodeId> = HashSet::new();
        let mut module_level = false;
        loop {
            let mut changed = false;
            for site in &vu_sites {
                match outside_flows(*site) {
                    Some(f) => changed |= needs_vu.insert(f),
                    None if self.function_of(*site).is_none() => module_level = true,
                    None => {}
                }
            }
            for site in &await_sites {
                if let Some(f) = self.function_of(*site) {
                    changed |= needs_async.insert(f);
                }
            }
            // Calls of helpers that now take `vu`, or became asynchronous.
            let mut new_vu = Vec::new();
            let mut new_await = Vec::new();
            for (symbol, function) in &named {
                let takes_vu = needs_vu.contains(function);
                let became_async = needs_async.contains(function) && !originally_async(*function);
                if !takes_vu && !became_async {
                    continue;
                }
                for r in scoping.get_resolved_references(*symbol) {
                    let parent = sem.nodes().parent_node(r.node_id());
                    let AstKind::CallExpression(c) = parent.kind() else {
                        continue;
                    };
                    if c.callee.span() != sem.nodes().kind(r.node_id()).span() {
                        continue;
                    }
                    if takes_vu && !vu_sites.contains(&parent.id()) {
                        new_vu.push(parent.id());
                    }
                    if became_async
                        && !await_sites.contains(&parent.id())
                        && !matches!(
                            sem.nodes().parent_kind(parent.id()),
                            AstKind::AwaitExpression(_)
                        )
                    {
                        new_await.push(parent.id());
                    }
                }
            }
            for id in new_vu {
                if !vu_sites.contains(&id) {
                    vu_sites.push(id);
                    changed = true;
                    if handled_calls.insert(id)
                        && let AstKind::CallExpression(c) = sem.nodes().kind(id)
                    {
                        self.insert_vu_argument(c);
                    }
                }
            }
            for id in new_await {
                if !await_sites.contains(&id) {
                    await_sites.push(id);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        if module_level {
            self.report(
                Level::Warning,
                Span::new(0, 0),
                "k6 HTTP requests, sleep, group or check outside a function run when the script loads: bt needs them in a flow (TODO)",
            );
        }
        // Awaits.
        for site in &await_sites {
            let span = sem.nodes().kind(*site).span();
            let parent = sem.nodes().parent_kind(*site);
            if matches!(parent, AstKind::AwaitExpression(_)) {
                continue;
            }
            let wrap = match parent {
                AstKind::StaticMemberExpression(m) => m.object.span() == span,
                AstKind::ComputedMemberExpression(m) => m.object.span() == span,
                AstKind::CallExpression(c) => c.callee.span() == span,
                _ => false,
            };
            if self
                .tasks
                .iter()
                .any(|(_, t)| matches!(t, Task::Http(id) if id == site))
            {
                // The request's rewrite writes its own await.
                continue;
            }
            if wrap {
                self.insert(span.start as usize, "(await ");
                self.insert(span.end as usize, ")");
            } else {
                self.insert(span.start as usize, "await ");
            }
        }
        // async and the vu parameter.
        for function in &needs_async {
            if flows.contains(function) || originally_async(*function) {
                continue;
            }
            let kind = sem.nodes().kind(*function);
            let span = kind.span();
            if let AstKind::Function(_) = kind
                && matches!(
                    sem.nodes().parent_kind(*function),
                    AstKind::MethodDefinition(_) | AstKind::ObjectProperty(_)
                )
                && !self.text(span).starts_with("function")
            {
                self.report(
                    Level::Warning,
                    span,
                    "a method that now waits for a converted call must become async by hand (TODO)",
                );
                continue;
            }
            self.insert(span.start as usize, "async ");
            let parent = sem.nodes().parent_kind(*function);
            if let AstKind::CallExpression(c) = parent
                && self.name(&c.callee) != Some(Name::Group)
            {
                self.report(
                    Level::Warning,
                    span,
                    "this callback now waits for a converted request, sleep or check and is async; the call it is passed to does not wait for it, so what it does may now run later (changed)",
                );
            }
        }
        for function in &needs_vu {
            let params = match sem.nodes().kind(*function) {
                AstKind::Function(f) => &f.params,
                AstKind::ArrowFunctionExpression(f) => &f.params,
                _ => continue,
            };
            let has = !params.items.is_empty() || params.rest.is_some();
            let start = params.span.start as usize;
            if self.src[start..].starts_with('(') {
                let vu = format!("vu: {}", self.vu_type);
                self.insert(start + 1, if has { format!("{vu}, ") } else { vu });
            } else {
                // `x => ...`: the parameter gets parentheses, and its type here.
                self.annotation(
                    start,
                    params.span.end as usize,
                    format!("(vu: {}, {}: any)", self.vu_type, self.text(params.span)),
                );
            }
            if !named.values().any(|f| f == function) {
                self.report(
                    Level::Warning,
                    sem.nodes().kind(*function).span(),
                    "an unnamed function outside the flow uses the user: it now takes `vu` first, and its callers must pass it (TODO)",
                );
            }
        }
        self.vu_needed = !needs_vu.is_empty();
    }

    // ---- TypeScript ----

    /// Give a type where TypeScript cannot infer one: parameters, `catch` bindings,
    /// `let x;` and objects that get properties later.
    fn annotate(&mut self) {
        let sem = self.sem;
        let flows: HashSet<NodeId> = self.flows.iter().map(|f| f.node).collect();
        let mut done_params: HashSet<u32> = HashSet::new();
        for e in &self.edits {
            if e.text.starts_with("(vu: VU") && e.text.ends_with(": any)") {
                done_params.insert(e.start as u32);
            }
        }
        let mut inserts = Vec::new();
        let mut typed_response = false;
        // Parameters some call leaves out are optional.
        let mut fewest: HashMap<NodeId, usize> = HashMap::new();
        for (symbol, function) in self.named_functions() {
            if let Some(calls) = self.direct_calls(symbol)
                && let Some(least) = calls
                    .iter()
                    .filter_map(|c| match self.kind(*c) {
                        AstKind::CallExpression(c) => Some(c.arguments.len()),
                        _ => None,
                    })
                    .min()
            {
                fewest.insert(function, least);
            }
        }
        let page_functions = self.page_functions();
        for n in sem.nodes().iter() {
            match n.kind() {
                AstKind::Function(_) | AstKind::ArrowFunctionExpression(_) => {
                    if flows.contains(&n.id()) || self.contextual(n.id()) {
                        continue;
                    }
                    let params = match n.kind() {
                        AstKind::Function(f) => &f.params,
                        AstKind::ArrowFunctionExpression(f) => &f.params,
                        _ => continue,
                    };
                    if done_params.contains(&params.span.start) {
                        continue;
                    }
                    let parenthesized = self.src[params.span.start as usize..].starts_with('(');
                    let required = fewest.get(&n.id()).copied().unwrap_or(usize::MAX);
                    for (index, p) in params.items.iter().enumerate() {
                        if p.type_annotation.is_some() || p.initializer.is_some() {
                            continue;
                        }
                        let optional = if index >= required && parenthesized {
                            "?"
                        } else {
                            ""
                        };
                        // A parameter every call gives a k6 response is bt's response, so
                        // a k6-only field left on it fails type checking.
                        let ty = if p
                            .pattern
                            .get_binding_identifier()
                            .and_then(|b| b.symbol_id.get())
                            .is_some_and(|s| self.responses.contains(&s))
                        {
                            typed_response = true;
                            "HttpResponse"
                        } else {
                            "any"
                        };
                        if !parenthesized {
                            inserts.push((
                                p.span.start as usize,
                                p.span.end as usize,
                                format!("({}: {ty})", self.text(p.span)),
                            ));
                        } else {
                            let end = p.pattern.span().end as usize;
                            inserts.push((end, end, format!("{optional}: {ty}")));
                        }
                    }
                    if let Some(rest) = &params.rest
                        && rest.type_annotation.is_none()
                    {
                        let end = rest.span.end as usize;
                        inserts.push((end, end, ": any[]".to_owned()));
                    }
                }
                AstKind::CatchParameter(p) if p.type_annotation.is_none() => {
                    let used = p
                        .pattern
                        .get_binding_identifier()
                        .and_then(|i| i.symbol_id.get())
                        .is_some_and(|s| sem.scoping().get_resolved_references(s).next().is_some());
                    if used {
                        let end = p.pattern.span().end as usize;
                        inserts.push((end, end, ": any".to_owned()));
                    }
                }
                AstKind::VariableDeclarator(d) if d.type_annotation.is_none() => {
                    let Some(id) = d.id.get_binding_identifier() else {
                        continue;
                    };
                    if matches!(
                        sem.nodes().parent_kind(sem.nodes().parent_id(n.id())),
                        AstKind::ForInStatement(_) | AstKind::ForOfStatement(_)
                    ) {
                        continue;
                    }
                    let needs = match &d.init {
                        None => !matches!(sem.nodes().parent_kind(n.id()), AstKind::VariableDeclaration(v) if v.kind == VariableDeclarationKind::Const),
                        Some(Expression::ObjectExpression(o)) if o.properties.is_empty() => {
                            id.symbol_id.get().is_some_and(|s| {
                                sem.scoping().get_resolved_references(s).any(|r| {
                                    let parent = sem.nodes().parent_node(r.node_id());
                                    matches!(parent.kind(), AstKind::StaticMemberExpression(_) | AstKind::ComputedMemberExpression(_))
                                        && matches!(sem.nodes().parent_kind(parent.id()), AstKind::AssignmentExpression(a) if a.left.span() == parent.kind().span())
                                })
                            })
                        }
                        Some(Expression::ArrayExpression(a)) if a.elements.is_empty() => true,
                        // In the page, what DOM calls return is typed more narrowly than the
                        // JavaScript uses it (`querySelector` gives an Element, not a button).
                        Some(init)
                            if matches!(
                                init.get_inner_expression(),
                                Expression::CallExpression(_)
                                    | Expression::StaticMemberExpression(_)
                                    | Expression::ComputedMemberExpression(_)
                            ) && page_functions
                                .iter()
                                .any(|f| f.start <= d.span.start && d.span.end <= f.end) =>
                        {
                            true
                        }
                        _ => false,
                    };
                    if needs {
                        let end = id.span.end as usize;
                        let ty = if matches!(&d.init, Some(Expression::ArrayExpression(_))) {
                            ": any[]"
                        } else {
                            ": any"
                        };
                        inserts.push((end, end, ty.to_owned()));
                    }
                }
                _ => {}
            }
        }
        for (start, end, text) in inserts {
            self.annotation(start, end, text);
        }
        self.typed_response = typed_response;
    }

    /// Whether a function gets its parameters' types from where it is passed.
    fn contextual(&self, function: NodeId) -> bool {
        let span = self.kind(function).span();
        let parent = self.parent(function);
        let argument_of = |id: NodeId, span: Span| match self.kind(id) {
            AstKind::CallExpression(c) => c.callee.span() != span && self.typed_callee(&c.callee),
            AstKind::NewExpression(n) => {
                matches!(&n.callee, Expression::Identifier(i) if self.reference(i).is_none())
            }
            _ => false,
        };
        match self.kind(parent) {
            AstKind::CallExpression(_) | AstKind::NewExpression(_) => argument_of(parent, span),
            AstKind::ObjectProperty(_) => {
                let object = self.parent(parent);
                let object_span = self.kind(object).span();
                argument_of(self.parent(object), object_span)
            }
            _ => false,
        }
    }

    /// Whether TypeScript knows the type of what a call is made on, so a callback passed to it
    /// gets its parameters' types from there: the user's page and context, bt and k6 calls,
    /// globals, and literal values. Anything else may be `any`, which gives a callback none.
    fn typed_callee(&self, callee: &Expression) -> bool {
        const GLOBALS: &[&str] = &[
            "Promise",
            "Array",
            "Object",
            "Math",
            "JSON",
            "window",
            "document",
            "navigator",
            "setTimeout",
            "setInterval",
            "console",
            "Date",
            "Number",
            "String",
            "Reflect",
        ];
        let mut e = callee.get_inner_expression();
        loop {
            match e {
                Expression::StaticMemberExpression(m) => e = m.object.get_inner_expression(),
                Expression::ComputedMemberExpression(m) => e = m.object.get_inner_expression(),
                Expression::CallExpression(c) => e = c.callee.get_inner_expression(),
                Expression::ArrayExpression(_)
                | Expression::StringLiteral(_)
                | Expression::TemplateLiteral(_) => return true,
                Expression::Identifier(id) => {
                    let Some(symbol) = self.reference(id) else {
                        return GLOBALS.contains(&id.name.as_str());
                    };
                    if self.names.contains_key(&symbol)
                        || self
                            .flows
                            .iter()
                            .any(|f| f.page == Some(symbol) || f.context == Some(symbol))
                    {
                        return true;
                    }
                    let declaration = self.sem.scoping().symbol_declaration(symbol);
                    return matches!(self.kind(declaration), AstKind::VariableDeclarator(d)
                        if matches!(d.init.as_ref().map(|i| i.get_inner_expression()),
                            Some(Expression::ArrayExpression(_) | Expression::StringLiteral(_) | Expression::TemplateLiteral(_))));
                }
                _ => return false,
            }
        }
    }

    /// Functions that run in the page: named ones turned into source (`fn.toString()`) or
    /// passed to `evaluate`, `addInitScript` and the like, and those written in such calls.
    fn page_functions(&self) -> Vec<Span> {
        const PAGE_CALLS: &[&str] = &[
            "evaluate",
            "evaluateHandle",
            "addInitScript",
            "waitForFunction",
            "$eval",
            "$$eval",
            "evaluateAll",
            "exposeFunction",
        ];
        let sem = self.sem;
        let named = self.named_functions();
        let mut out = Vec::new();
        for n in sem.nodes().iter() {
            match n.kind() {
                AstKind::IdentifierReference(id) => {
                    let Some(symbol) = self.reference(id) else {
                        continue;
                    };
                    let Some(function) = named.get(&symbol) else {
                        continue;
                    };
                    let parent = sem.nodes().parent_kind(n.id());
                    let to_string = matches!(parent, AstKind::StaticMemberExpression(m) if m.property.name == "toString");
                    let passed = matches!(parent, AstKind::CallExpression(c)
                        if matches!(&c.callee, Expression::StaticMemberExpression(m) if PAGE_CALLS.contains(&m.property.name.as_str()))
                            && c.callee.span() != id.span);
                    if to_string || passed {
                        out.push(self.kind(*function).span());
                    }
                }
                AstKind::CallExpression(c) => {
                    if let Expression::StaticMemberExpression(m) = &c.callee
                        && PAGE_CALLS.contains(&m.property.name.as_str())
                    {
                        for a in &c.arguments {
                            if matches!(
                                a,
                                Argument::ArrowFunctionExpression(_)
                                    | Argument::FunctionExpression(_)
                            ) {
                                out.push(a.span());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Whether the script changes a binding: assigns it, assigns a member of it, or calls a
    /// collection method that changes it.
    fn changed(&self, symbol: SymbolId) -> bool {
        const MUTATING: &[&str] = &[
            "set", "push", "add", "delete", "clear", "splice", "unshift", "pop", "shift", "sort",
            "reverse",
        ];
        let sem = self.sem;
        sem.scoping().get_resolved_references(symbol).any(|r| {
            if r.is_write() {
                return true;
            }
            let parent = sem.nodes().parent_node(r.node_id());
            let grand = sem.nodes().parent_kind(parent.id());
            match parent.kind() {
                AstKind::StaticMemberExpression(m) => {
                    (MUTATING.contains(&m.property.name.as_str())
                        && matches!(grand, AstKind::CallExpression(c) if c.callee.span() == m.span))
                        || matches!(grand, AstKind::AssignmentExpression(a) if a.left.span() == m.span)
                }
                AstKind::ComputedMemberExpression(m) => {
                    matches!(grand, AstKind::AssignmentExpression(a) if a.left.span() == m.span)
                }
                _ => false,
            }
        })
    }

    /// A module-level collection the script changes, declared empty (`const x = {}`, `[]`, `new
    /// Map()`, `new Set()`) and used only in the flows and the named functions they call, is the
    /// user's own: `vu.state.x`, which the flows' `state` makes. k6 gives every VU its own copy
    /// of the module, where bt's users of one worker share it.
    fn per_user_state(&mut self, program: &Program<'a>) {
        let sem = self.sem;
        let flows: HashSet<NodeId> = self.flows.iter().map(|f| f.node).collect();
        // The named functions that only run in a flow: none is called where the module loads,
        // where there is no user.
        let named: HashSet<NodeId> = self
            .named_functions()
            .into_iter()
            .filter(|(symbol, _)| {
                sem.scoping()
                    .get_resolved_references(*symbol)
                    .all(|r| self.function_of(r.node_id()).is_some())
            })
            .map(|(_, node)| node)
            .collect();
        let page_functions = self.page_functions();
        for statement in &program.body {
            let Statement::VariableDeclaration(v) = statement else {
                continue;
            };
            let [d] = v.declarations.as_slice() else {
                continue;
            };
            if v.kind != VariableDeclarationKind::Const {
                continue;
            }
            let (Some(id), Some(init)) = (d.id.get_binding_identifier(), &d.init) else {
                continue;
            };
            let Some(symbol) = id.symbol_id.get() else {
                continue;
            };
            let kind = match init.get_inner_expression() {
                Expression::ObjectExpression(o) if o.properties.is_empty() => "any",
                Expression::ArrayExpression(a) if a.elements.is_empty() => "any[]",
                Expression::NewExpression(n) if n.arguments.is_empty() => match &n.callee {
                    Expression::Identifier(c) if self.reference(c).is_none() => {
                        match c.name.as_str() {
                            "Map" => "Map<any, any>",
                            "Set" => "Set<any>",
                            _ => continue,
                        }
                    }
                    _ => continue,
                },
                _ => continue,
            };
            if self.metric_holders.contains(&symbol) || !self.changed(symbol) {
                continue;
            }
            let references: Vec<NodeId> = sem
                .scoping()
                .get_resolved_references(symbol)
                .map(|r| r.node_id())
                .collect();
            let own = !references.is_empty()
                && references.iter().all(|&r| {
                    let span = self.kind(r).span();
                    let outermost = sem
                        .nodes()
                        .ancestors(r)
                        .filter(|a| {
                            matches!(
                                a.kind(),
                                AstKind::Function(_) | AstKind::ArrowFunctionExpression(_)
                            )
                        })
                        .last()
                        .map(|a| a.id());
                    !matches!(sem.nodes().parent_kind(r), AstKind::ObjectProperty(_))
                        && !page_functions
                            .iter()
                            .any(|p| p.start <= span.start && span.end <= p.end)
                        && outermost.is_some_and(|f| flows.contains(&f) || named.contains(&f))
                });
            if !own {
                continue;
            }
            let name = id.name.to_string();
            for r in references {
                let span = self.kind(r).span();
                self.edit(
                    span.start as usize,
                    span.end as usize,
                    format!("vu.state.{name}"),
                );
                self.vu_sites.push(r);
            }
            self.removals.push(v.node_id.get());
            self.per_user.push((
                symbol,
                name.clone(),
                kind,
                self.text(init.span()).to_owned(),
            ));
            self.report(
                Level::Info,
                id.span,
                format!("module-level `{name}`, which the script changes, is the user's own: vu.state.{name}, which the flow's state makes, as k6 gives every VU its own copy (with a new user each iteration, bt's default, it starts anew each iteration)"),
            );
        }
        if !self.per_user.is_empty() {
            self.vu_type = "VU<K6State>";
        }
    }

    fn module_state(&mut self, program: &Program<'a>) {
        for statement in &program.body {
            let declaration = match statement {
                Statement::VariableDeclaration(v) => v,
                Statement::ExportDeclaration(e) => match &e.declaration {
                    Declaration::VariableDeclaration(v) => v,
                    _ => continue,
                },
                _ => continue,
            };
            for d in &declaration.declarations {
                let Some(id) = d.id.get_binding_identifier() else {
                    continue;
                };
                let Some(symbol) = id.symbol_id.get() else {
                    continue;
                };
                if id.name == "options"
                    || self.metric_holders.contains(&symbol)
                    || self.per_user.iter().any(|p| p.0 == symbol)
                {
                    continue;
                }
                let changed = self.changed(symbol);
                if changed {
                    self.report(
                        Level::Warning,
                        id.span,
                        format!("module-level `{}` is changed by the script: k6 gives every VU its own copy, bt's users of one worker share the module, so keep per-user values in vu.state (TODO)", id.name),
                    );
                    let node = match statement {
                        Statement::ExportDeclaration(e) => e.node_id.get(),
                        _ => declaration.node_id.get(),
                    };
                    self.notes_above.push((node, format!("bt's users of one worker share `{}`, where k6 gives every VU its own copy: keep per-user values in vu.state", id.name)));
                }
            }
        }
    }

    // ---- rewrites that take converted code ----

    fn run_tasks(&mut self) -> Result<(), Vec<String>> {
        let mut tasks = std::mem::take(&mut self.tasks);
        // Inner first, so an outer rewrite takes the inner one's result.
        tasks.sort_by_key(|(span, _)| (span.end - span.start, span.start));
        for (_, task) in tasks {
            self.task(task).map_err(|e| vec![e])?;
        }
        Ok(())
    }

    fn task(&mut self, task: Task) -> Result<(), String> {
        let sem = self.sem;
        match task {
            Task::Sleep(id) => {
                let AstKind::CallExpression(call) = sem.nodes().kind(id) else {
                    return Ok(());
                };
                let arg = call.arguments[0].span();
                let text = match &call.arguments[0] {
                    Argument::NumericLiteral(n)
                        if self
                            .text(n.span)
                            .bytes()
                            .all(|b| b.is_ascii_digit() || b == b'.') =>
                    {
                        quote(&format!("{}s", self.text(n.span)))
                    }
                    _ => {
                        let inner = self.take(arg.start as usize, arg.end as usize)?;
                        format!("`${{{inner}}}s`")
                    }
                };
                self.drop_inside(arg.start as usize, arg.end as usize);
                self.edit(arg.start as usize, arg.end as usize, text);
                self.note_once("sleep", call.span, Level::Info, "sleep(seconds) is vu.sleep(\"<seconds>s\") (a computed value stays computed); bt skips it in a validation unless think time is on, as it does every vu.sleep");
            }
            Task::WrapCallback(span) => {
                let inner = self.take(span.start as usize, span.end as usize)?;
                self.edit(
                    span.start as usize,
                    span.end as usize,
                    format!("async () => {inner}()"),
                );
            }
            Task::SwapWaitArgs(id) => {
                let AstKind::CallExpression(call) = sem.nodes().kind(id) else {
                    return Ok(());
                };
                let a = call.arguments[1].span();
                let options = self.take(a.start as usize, a.end as usize)?;
                if call.arguments.len() == 2 {
                    self.edit(
                        a.start as usize,
                        a.end as usize,
                        format!("undefined, {options}"),
                    );
                } else {
                    let b = call.arguments[2].span();
                    let arg = self.take(b.start as usize, b.end as usize)?;
                    self.edit(a.start as usize, a.end as usize, arg);
                    self.edit(b.start as usize, b.end as usize, options);
                }
            }
            Task::Http(id) => self.http(id)?,
            Task::BtContext {
                flow,
                call,
                setters,
                viewport,
            } => {
                let awaited = sem.nodes().parent_id(call);
                let span = sem.nodes().kind(awaited).span();
                let context = self.binding_name(call);
                let mut lines = Vec::new();
                for (method, value) in setters {
                    let text = self.take(value.start as usize, value.end as usize)?;
                    lines.push(format!("await {context}.{method}({text});"));
                }
                if let Some(value) = viewport {
                    let text = self.take(value.start as usize, value.end as usize)?;
                    match self.flows[flow].page.map(|p| self.sem.scoping().symbol_name(p).to_owned()) {
                        Some(page) => self.after_page(flow, format!("await {page}.setViewportSize({text});")),
                        None => lines.push(format!("// TODO(bt import): set this viewport on the flow's pages: await page.setViewportSize({text});")),
                    }
                }
                self.drop_inside(span.start as usize, span.end as usize);
                self.edit(
                    span.start as usize,
                    span.end as usize,
                    "await vu.browserContext()",
                );
                self.after_statement(call, lines);
            }
            Task::BtPageFromBrowser {
                call,
                setters,
                viewport,
            } => {
                let awaited = sem.nodes().parent_id(call);
                let span = sem.nodes().kind(awaited).span();
                let page = self.binding_name(call);
                let mut lines = Vec::new();
                for (method, value) in setters {
                    let text = self.take(value.start as usize, value.end as usize)?;
                    lines.push(format!("await {page}.context().{method}({text});"));
                }
                if let Some(value) = viewport {
                    let text = self.take(value.start as usize, value.end as usize)?;
                    lines.push(format!("await {page}.setViewportSize({text});"));
                }
                self.drop_inside(span.start as usize, span.end as usize);
                self.edit(span.start as usize, span.end as usize, "await vu.page()");
                self.after_statement(call, lines);
            }
        }
        Ok(())
    }

    fn binding_name(&self, call: NodeId) -> String {
        let declarator = self.parent(self.parent(call));
        match self.kind(declarator) {
            AstKind::VariableDeclarator(d) => {
                d.id.get_binding_identifier()
                    .map(|i| i.name.to_string())
                    .unwrap_or_default()
            }
            _ => String::new(),
        }
    }

    /// Lines after the statement a call is in, at its indentation.
    fn after_statement(&mut self, call: NodeId, lines: Vec<String>) {
        if lines.is_empty() {
            return;
        }
        let Some(stmt) = self.statement_of(call) else {
            return;
        };
        let span = self.kind(stmt).span();
        let indent = self.indent(span.start as usize).to_owned();
        let text: String = lines.iter().map(|l| format!("\n{indent}{l}")).collect();
        self.insert(span.end as usize, text);
    }

    /// A line after the statement that makes the flow's page.
    fn after_page(&mut self, flow: usize, line: String) {
        let sem = self.sem;
        let Some(page) = self.flows[flow].page else {
            return;
        };
        let declaration = sem.scoping().symbol_declaration(page);
        if let Some(stmt) = self.statement_of(declaration) {
            let span = self.kind(stmt).span();
            let indent = self.indent(span.start as usize).to_owned();
            self.insert(span.end as usize, format!("\n{indent}{line}"));
        }
    }

    /// `http.post(url, body, params)` → `await vu.post(url, { body, headers, ... })`.
    fn http(&mut self, id: NodeId) -> Result<(), String> {
        let sem = self.sem;
        let AstKind::CallExpression(call) = sem.nodes().kind(id) else {
            return Ok(());
        };
        let Expression::StaticMemberExpression(m) = &call.callee else {
            return Ok(());
        };
        let k6 = m.property.name.as_str();
        let args: Vec<Span> = call.arguments.iter().map(GetSpan::span).collect();
        let text = |cx: &mut Self, i: usize| -> Result<Option<String>, String> {
            match args.get(i) {
                Some(s) => cx.take(s.start as usize, s.end as usize).map(Some),
                None => Ok(None),
            }
        };
        let (method, url, body, params, body_arg, params_arg) = match k6 {
            "request" | "asyncRequest" => {
                let method = text(self, 0)?.unwrap_or_default();
                (
                    Some(method),
                    text(self, 1)?,
                    text(self, 2)?,
                    text(self, 3)?,
                    call.arguments.get(2),
                    call.arguments.get(3),
                )
            }
            "get" | "head" => (
                None,
                text(self, 0)?,
                None,
                text(self, 1)?,
                None,
                call.arguments.get(1),
            ),
            _ => (
                None,
                text(self, 0)?,
                text(self, 1)?,
                text(self, 2)?,
                call.arguments.get(1),
                call.arguments.get(2),
            ),
        };
        let Some(url) = url else {
            return Ok(());
        };
        let mut fields = Vec::new();
        if let (Some(body), Some(arg)) = (body, body_arg) {
            match arg {
                Argument::NullLiteral(_) => {}
                Argument::Identifier(i) if i.name == "undefined" => {}
                Argument::ObjectExpression(_) => fields.push(format!("body: {{ form: {body} }}")),
                _ if body == "body" => fields.push("body".into()),
                Argument::ConditionalExpression(c)
                    if [&c.consequent, &c.alternate].iter().any(|e| {
                        matches!(e.get_inner_expression(), Expression::NullLiteral(_))
                            || matches!(e.get_inner_expression(), Expression::Identifier(i) if i.name == "undefined")
                    }) =>
                {
                    // k6 sends no body for null; bt's option is left out with undefined.
                    fields.push(format!("body: ({body}) ?? undefined"))
                }
                _ => fields.push(format!("body: {body}")),
            }
        }
        if let Some(params) = params {
            match params_arg {
                Some(Argument::ObjectExpression(_)) => {
                    fields.extend(self.request_params(&params, call.span));
                }
                _ => {
                    self.helpers.insert("k6Params");
                    fields.push(format!("...k6Params({params})"));
                    self.report(
                        Level::Info,
                        call.span,
                        "request parameters computed when the script runs go through k6Params(), which takes headers, tags.name, timeout and redirects: 0 and throws for any other parameter",
                    );
                }
            }
        }
        let options = if fields.is_empty() {
            String::new()
        } else {
            format!(", {{ {} }}", fields.join(", "))
        };
        let request = match (k6, method) {
            (_, Some(method)) => format!("vu.request({method}, {url}{options})"),
            ("del", _) => format!("vu.delete({url}{options})"),
            ("options", _) => format!("vu.request(\"OPTIONS\", {url}{options})"),
            (m, _) => format!("vu.{m}({url}{options})"),
        };
        let awaited = matches!(sem.nodes().parent_kind(id), AstKind::AwaitExpression(_));
        let wrap = match sem.nodes().parent_kind(id) {
            AstKind::StaticMemberExpression(p) => p.object.span() == call.span,
            AstKind::ComputedMemberExpression(p) => p.object.span() == call.span,
            AstKind::CallExpression(p) => p.callee.span() == call.span,
            _ => false,
        };
        let replacement = if awaited {
            request
        } else if wrap {
            format!("(await {request})")
        } else {
            format!("await {request}")
        };
        self.drop_inside(call.span.start as usize, call.span.end as usize);
        self.edit(
            call.span.start as usize,
            call.span.end as usize,
            replacement,
        );
        Ok(())
    }

    /// k6 request parameters written as an object.
    fn request_params(&mut self, written: &str, at: Span) -> Vec<String> {
        let mut out = Vec::new();
        // The converted text of the object, read again for its properties.
        let allocator = Allocator::default();
        let wrapped = format!("({written})");
        let parsed = Parser::new(&allocator, &wrapped, SourceType::mjs()).parse_expression();
        let Ok(Expression::ParenthesizedExpression(p)) = parsed else {
            self.helpers.insert("k6Params");
            return vec![format!("...k6Params({written})")];
        };
        let Expression::ObjectExpression(object) = &p.expression else {
            return vec![format!("...k6Params({written})")];
        };
        let value_text = |e: &Expression| e.span().source_text(&wrapped).to_owned();
        for prop in &object.properties {
            let ObjectPropertyKind::ObjectProperty(p) = prop else {
                self.report(
                    Level::Warning,
                    at,
                    "request parameters spread from another object are not converted (TODO)",
                );
                self.helpers.insert("k6Params");
                return vec![format!("...k6Params({written})")];
            };
            let key = (!p.computed)
                .then(|| p.key.static_name())
                .flatten()
                .and_then(|k| k.as_str().map(str::to_owned))
                .unwrap_or_default();
            let value = value_text(&p.value);
            match key.as_str() {
                "headers" => out.push(if p.shorthand { "headers".into() } else { format!("headers: {value}") }),
                "tags" => match &p.value {
                    Expression::ObjectExpression(tags) => {
                        for t in &tags.properties {
                            if let ObjectPropertyKind::ObjectProperty(t) = t
                                && t.key.static_name().and_then(|k| k.as_str().map(str::to_owned)).as_deref() == Some("name")
                            {
                                out.push(format!("name: {}", value_text(&t.value)));
                            } else {
                                self.report(Level::Warning, at, "request tags other than name are left out: bt names a request sample, it has no tags");
                            }
                        }
                    }
                    _ => self.report(Level::Warning, at, "computed request tags are left out: bt names a request sample, it has no tags"),
                },
                "timeout" => match &p.value {
                    Expression::NumericLiteral(n) => out.push(format!("timeout: {}", quote(&format!("{}ms", n.value)))),
                    Expression::StringLiteral(_) => out.push(format!("timeout: {value}")),
                    _ => out.push(format!("timeout: typeof ({value}) === \"number\" ? `${{{value}}}ms` : {value}")),
                },
                "redirects" => match &p.value {
                    Expression::NumericLiteral(n) if n.value == 0.0 => out.push("followRedirects: false".into()),
                    _ => self.report(Level::Warning, at, format!("redirects: {value} is left out: bt follows redirects or not (followRedirects), without a count (changed)")),
                },
                "responseType" => self.note_once("responseType", at, Level::Info, "responseType is left out: a bt response keeps its body, as text(), json() or bytes()"),
                _ => {
                    self.report(
                        Level::Warning,
                        at,
                        format!("request parameter {key} has no bt equivalent and is left out (TODO)"),
                    );
                }
            }
        }
        out
    }

    // ---- statements: removals and TODOs ----

    fn statements(&mut self) {
        let sem = self.sem;
        let todos = std::mem::take(&mut self.todos);
        let mut seen = HashSet::new();
        for (stmt, reason) in todos {
            if !seen.insert(stmt) {
                continue;
            }
            let span = sem.nodes().kind(stmt).span();
            let (start, end) = (span.start as usize, span.end as usize);
            let indent = self.indent(start).to_owned();
            let mut text = format!("// TODO(bt import): {reason}");
            for (i, line) in self.src[start..end].lines().enumerate() {
                let line = if i == 0 {
                    line
                } else {
                    line.strip_prefix(indent.as_str()).unwrap_or(line)
                };
                text.push_str(&format!("\n{indent}// {line}"));
            }
            if !self.block_child(stmt) {
                text = format!("{{\n{indent}{text}\n{indent}}}");
            }
            self.drop_inside(start, end);
            self.edits.push(Edit {
                start,
                end,
                text,
                order: NORMAL,
                annotation: false,
            });
        }
        let mut cuts = std::mem::take(&mut self.cuts);
        cuts.sort_unstable();
        cuts.dedup();
        for (start, end) in cuts {
            self.drop_within(start, end);
            self.edit(start, end, "");
        }
        let removals = std::mem::take(&mut self.removals);
        let mut removed = HashSet::new();
        for stmt in removals {
            if !removed.insert(stmt) || seen.contains(&stmt) {
                continue;
            }
            let span = sem.nodes().kind(stmt).span();
            if self.block_child(stmt) {
                self.remove_span(span);
            } else {
                self.drop_inside(span.start as usize, span.end as usize);
                self.edit(span.start as usize, span.end as usize, "{}");
            }
        }
        self.removed = removed;
        let notes = std::mem::take(&mut self.notes_above);
        let mut noted = HashSet::new();
        for (stmt, note) in notes {
            if !noted.insert((stmt, note.clone())) || seen.contains(&stmt) {
                continue;
            }
            let span = sem.nodes().kind(stmt).span();
            let start = span.start as usize;
            let indent = self.indent(start).to_owned();
            self.edits.push(Edit {
                start,
                end: start,
                text: if note.starts_with("REVIEW(bt import)") {
                    format!("// {note}\n{indent}")
                } else {
                    format!("// TODO(bt import): {note}\n{indent}")
                },
                order: STATEMENT_ORDER,
                annotation: false,
            });
        }
    }

    fn block_child(&self, stmt: NodeId) -> bool {
        matches!(
            self.kind(self.parent(stmt)),
            AstKind::BlockStatement(_)
                | AstKind::FunctionBody(_)
                | AstKind::Program(_)
                | AstKind::SwitchCase(_)
        )
    }

    /// `try { … } finally { }` once bt's closes are gone from the `finally`.
    fn simplify_try(&mut self) {
        let sem = self.sem;
        let removed: Vec<Span> = self
            .removed
            .iter()
            .map(|s| sem.nodes().kind(*s).span())
            .collect();
        for n in sem.nodes().iter() {
            let AstKind::TryStatement(t) = n.kind() else {
                continue;
            };
            let Some(finalizer) = &t.finalizer else {
                continue;
            };
            if finalizer.body.is_empty()
                || !finalizer.body.iter().all(|s| removed.contains(&s.span()))
            {
                continue;
            }
            let finally_start = match &t.handler {
                Some(h) => h.span.end,
                None => t.block.span.end,
            };
            let (start, end) = (finally_start as usize, finalizer.span.end as usize);
            self.drop_inside(start, end);
            if t.handler.is_some() {
                self.edit(start, end, "");
                continue;
            }
            // try without catch: the block alone does the same.
            let lexical = t.block.body.iter().any(|s| {
                matches!(
                    s,
                    Statement::VariableDeclaration(v) if v.kind != VariableDeclarationKind::Var
                ) || matches!(
                    s,
                    Statement::FunctionDeclaration(_) | Statement::ClassDeclaration(_)
                )
            });
            let multiline_template = sem.nodes().iter().any(|m| {
                matches!(m.kind(), AstKind::TemplateLiteral(l)
                    if t.block.span.start <= l.span.start && l.span.end <= t.block.span.end
                        && l.span.source_text(self.src).contains('\n'))
            });
            if lexical || multiline_template || !self.block_child(n.id()) {
                // `{ … }`: the same scope as the try block.
                self.edit(t.span.start as usize, t.block.span.start as usize, "");
                self.edit(start, end, "");
                continue;
            }
            // Unwrap: the block's statements one level out.
            let outer = self.indent(t.span.start as usize).to_owned();
            let inner = t
                .block
                .body
                .first()
                .map(|s| self.indent(s.span().start as usize).to_owned())
                .unwrap_or_default();
            let unit = inner.strip_prefix(outer.as_str()).unwrap_or("").len();
            let (open_start, _) =
                self.line_range(t.span.start as usize, t.block.span.start as usize + 1);
            let open_end = {
                let after = t.block.span.start as usize + 1;
                self.src[after..]
                    .find('\n')
                    .map_or(after, |i| after + i + 1)
            };
            let close_start = {
                let close = t.block.span.end as usize - 1;
                self.src[..close].rfind('\n').map_or(close, |i| i + 1)
            };
            let line_end = self.src[end..]
                .find('\n')
                .map_or(self.src.len(), |i| end + i + 1);
            self.edit(
                open_start,
                open_end,
                format!("{DEDENT_START}{unit}{DEDENT_MARK}"),
            );
            self.edit(close_start, line_end, DEDENT_END);
            self.report(
                Level::Info,
                t.span,
                "the try/finally that closed the page and context is gone with the closes; its block runs as it did",
            );
        }
    }

    // ---- the output ----

    fn assemble(
        mut self,
        options: &Options,
        module_name: Option<&str>,
        separate: Option<&str>,
    ) -> Result<super::Converted, Vec<String>> {
        // Shared settings of every flow.
        let block = options.block.clone();
        let headers = options.headers.clone();
        let mut placeholders = Vec::new();
        for flow in &self.flows {
            placeholders.push(flow_options(flow, &block, &headers, &self.per_user));
        }
        let edits = std::mem::take(&mut self.edits);
        self.annotations += edits.iter().filter(|e| e.annotation).count();
        let body = apply(self.src, 0, edits).map_err(|e| vec![e])?;
        let mut body = dedent(&body);
        for (i, text) in placeholders.iter().enumerate() {
            body = body.replacen(&placeholder(i), text, 1);
        }
        let body = tidy(&body);
        let mut imports = vec!["flow"];
        if separate.is_none() {
            imports.push("defineProject");
        }
        if self.env || body.contains("env(") && self.env {
            imports.push("env");
        }
        let mut out = String::from(
            "// Converted from a k6 browser script by `bt import-k6`. Places to review are marked \"(bt import)\".\n",
        );
        out.push_str(&format!(
            "import {{ {} }} from \"breaktest\";\n",
            imports.join(", ")
        ));
        let mut types = Vec::new();
        if self.vu_needed || self.helpers.contains("check") || !self.metric_classes.is_empty() {
            types.push("VU");
        }
        if self.typed_response && body.contains(": HttpResponse") {
            types.push("HttpResponse");
        }
        if !types.is_empty() {
            out.push_str(&format!(
                "import type {{ {} }} from \"breaktest\";\n",
                types.join(", ")
            ));
        }
        if !self.per_user.is_empty() {
            out.push_str(&format!(
                "\n/** What each user keeps of its own (the module-level collections k6 gives every VU a copy of). */\ntype K6State = {{ {} }};\n",
                self.per_user
                    .iter()
                    .map(|(_, name, kind, _)| format!("{name}: {kind}"))
                    .collect::<Vec<_>>()
                    .join("; ")
            ));
        }
        // Classes and the stand-ins come first: the module's code may use them as it loads.
        out.push_str(&metric_classes(&self.metric_classes));
        if !self.stand_ins.is_empty() {
            out.push_str(MISSING);
            for (name, module) in &self.stand_ins {
                out.push_str(&format!(
                    "// TODO(bt import): {name} from {module} has no bt equivalent: a stand-in until the code that uses it is converted\nconst {name}: any = k6Missing({}, {});\n",
                    quote(name),
                    quote(module)
                ));
            }
        }
        out.push('\n');
        out.push_str(body.trim_start_matches('\n').trim_end());
        out.push('\n');
        for helper in &self.helpers {
            match *helper {
                "check" => {
                    for name in &self.check_names {
                        out.push_str(
                            &CHECK.replace("function check<", &format!("function {name}<")),
                        );
                    }
                }
                "randomIntBetween" => out.push_str(RANDOM_INT),
                "randomItem" => out.push_str(RANDOM_ITEM),
                "k6Params" => out.push_str(K6_PARAMS),
                _ => {}
            }
        }
        let config = if let Some(stem) = separate {
            let exports = self
                .flows
                .iter()
                .map(|f| f.export.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            Some(format!(
                "import {{ defineProject }} from \"breaktest\";\nimport {{ {exports} }} from \"./flows/{stem}\";\n{}",
                self.tests(options, None)
            ))
        } else {
            out.push_str(&self.tests(options, module_name));
            None
        };
        let mut findings = self.findings;
        if self.annotations > 0 {
            findings.push(Finding {
                level: Level::Info,
                line: None,
                message: format!(
                    "{} type annotation{} (`: any`, `json<any>()`) where TypeScript needs a type the JavaScript does not give",
                    self.annotations,
                    if self.annotations == 1 { "" } else { "s" }
                ),
            });
        }
        findings.sort_by(|a, b| {
            (a.line.unwrap_or(0), a.level)
                .cmp(&(b.line.unwrap_or(0), b.level))
                .then_with(|| a.message.cmp(&b.message))
        });
        findings.dedup();
        let notes = findings.iter().map(Finding::note).collect();
        Ok(super::Converted {
            source: out,
            config,
            notes,
            report: findings,
            annotations: self.annotations,
        })
    }

    fn tests(&self, options: &Options, module_name: Option<&str>) -> String {
        let flow_of = |exec: &str| {
            self.flows
                .iter()
                .find(|f| f.exec == exec)
                .map(|f| f.export.clone())
        };
        let mut workloads = Vec::new();
        let mut ends = std::time::Duration::ZERO;
        for w in &options.workloads {
            let Some(flow) = flow_of(&w.exec) else {
                continue;
            };
            let name = if options.workloads.len() > 1 {
                format!(", name: {}", quote(&w.scenario))
            } else {
                String::new()
            };
            let mut fields = vec![format!("flow: {flow}{name}")];
            fields.extend(w.fields.iter().cloned());
            workloads.push(format!("{{ {} }}", fields.join(", ")));
            ends = ends.max(w.ends);
        }
        let key = match options.workloads.as_slice() {
            [one] => one.scenario.clone(),
            _ => "scenarios".into(),
        };
        let mut test = vec![
            format!("      duration: {},", options::format_duration(ends)),
            format!(
                "      flows: [\n{}\n      ],",
                workloads
                    .iter()
                    .map(|w| format!("        {w},"))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
        ];
        if !options.thresholds.is_empty() {
            test.push(format!(
                "      thresholds: [\n{}\n      ],",
                options
                    .thresholds
                    .iter()
                    .map(|t| format!("        {t},"))
                    .collect::<Vec<_>>()
                    .join("\n")
            ));
        }
        for left in &options.thresholds_left {
            test.push(format!(
                "      // TODO(bt import): k6 threshold not converted: {left}"
            ));
        }
        let mut tests = format!(
            "{{\n    {}: {{\n{}\n    }},\n  }}",
            property(&key),
            test.join("\n")
        );
        if module_name.is_some() {
            tests = tests.replace("\n  ", "\n");
        }
        let mut out = String::from("\n");
        if options.workloads.len() > 1 {
            out.push_str("// The k6 scenarios run together, as one test.\n");
        }
        for left in &options.left {
            let mut lines = left.lines();
            if let Some(first) = lines.next() {
                out.push_str(&format!(
                    "// TODO(bt import): k6 option not converted: {first}\n"
                ));
            }
            for line in lines {
                out.push_str(&format!("//   {}\n", line.trim()));
            }
        }
        if module_name.is_some() {
            out.push_str(&format!(
                "export const k6Workloads: Parameters<typeof defineProject>[0][\"tests\"] = {tests};\n"
            ));
        } else {
            out.push_str(&format!(
                "export default defineProject({{\n  name: \"Imported k6\",\n  tests: {tests},\n}});\n"
            ));
        }
        out
    }
}

/// A placeholder for a flow's options, written once the conversion knows them.
fn placeholder(i: usize) -> String {
    format!("\u{E000}{i}\u{E001}")
}

const DEDENT_START: &str = "\u{E002}";
const DEDENT_MARK: &str = "\u{E003}";
const DEDENT_END: &str = "\u{E004}";

/// Take `unit` characters of indentation from each line between the markers.
fn dedent(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find(DEDENT_START) {
        out.push_str(&rest[..start]);
        let after = &rest[start + DEDENT_START.len()..];
        let mark = after.find(DEDENT_MARK).unwrap_or(0);
        let unit: usize = after[..mark].parse().unwrap_or(0);
        let block = &after[mark + DEDENT_MARK.len()..];
        let end = block.find(DEDENT_END).unwrap_or(block.len());
        for line in block[..end].split_inclusive('\n') {
            let strip = line.len() - line.trim_start_matches([' ', '\t']).len();
            out.push_str(&line[strip.min(unit)..]);
        }
        rest = &block[(end + DEDENT_END.len()).min(block.len())..];
    }
    out.push_str(rest);
    out
}

/// At most one empty line in a row, and none before a closing brace.
fn tidy(text: &str) -> String {
    let mut out = String::new();
    let mut empty = 0;
    for line in text.split('\n') {
        if line.trim_start().starts_with('}') && empty > 0 && out.ends_with("\n\n") {
            out.pop();
        }
        if line.trim().is_empty() {
            empty += 1;
            if empty > 1 {
                continue;
            }
            out.push('\n');
        } else {
            empty = 0;
            out.push_str(line.trim_end());
            out.push('\n');
        }
    }
    out
}

fn flow_options(
    flow: &FlowFn,
    block: &[String],
    headers: &[(String, String)],
    per_user: &[(SymbolId, String, &'static str, String)],
) -> String {
    let name = flow
        .overrides
        .context
        .iter()
        .find(|(k, _)| k == "name")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    let o = &flow.overrides;
    let mut browser = Vec::new();
    if let Some(v) = &o.viewport {
        browser.push(format!("viewport: {v}"));
    }
    if let Some(t) = &o.timeout {
        browser.push(format!("timeout: {t}"));
    }
    if let Some(t) = &o.navigation {
        browser.push(format!("navigationTimeout: {t}"));
    }
    if !block.is_empty() {
        browser.push(format!(
            "block: [{}]",
            block
                .iter()
                .map(|b| quote(b))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let context: Vec<String> = o
        .context
        .iter()
        .filter_map(|(k, v)| {
            k.strip_prefix("context.")
                .map(|k| format!("{}: {v}", property(k)))
        })
        .collect();
    if !context.is_empty() {
        browser.push(format!("context: {{ {} }}", context.join(", ")));
    }
    let mut overrides = Vec::new();
    if !headers.is_empty() {
        overrides.push(format!(
            "headers: {{ {} }}",
            headers
                .iter()
                .map(|(k, v)| format!("{}: {v}", quote(k)))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !browser.is_empty() {
        overrides.push(format!(
            "browser: {{\n      {},\n    }}",
            browser.join(",\n      ")
        ));
    }
    let mut fields = vec![format!("name: {name}"), "onError: \"continue\"".to_owned()];
    if !per_user.is_empty() {
        fields.push(format!(
            "state: (): K6State => ({{ {} }})",
            per_user
                .iter()
                .map(|(_, name, _, init)| format!("{name}: {init}"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !overrides.is_empty() {
        fields.push(format!(
            "overrides: {{\n    {},\n  }}",
            overrides.join(",\n    ")
        ));
    }
    format!("{{\n  {},\n}}", fields.join(",\n  "))
}

/// `text` with `edits` (positions in the whole source) applied from `start`.
fn apply(text: &str, start: usize, mut edits: Vec<Edit>) -> Result<String, String> {
    edits.sort_by_key(|e| (e.start, e.end, e.order));
    let mut out = String::new();
    let mut cursor = start;
    for e in edits {
        if e.start < cursor {
            return Err(format!(
                "Overlapping conversion around line {}; simplify the script there first",
                text[..e.start.min(text.len())].matches('\n').count() + 1
            ));
        }
        out.push_str(&text[cursor..e.start]);
        out.push_str(&e.text);
        cursor = e.end;
    }
    out.push_str(&text[cursor..]);
    Ok(out)
}

const CHECK: &str = r#"
/** k6's check(): each condition is a sample named after it; a false one fails the transaction
 *  it is in and the flow goes on. Resolves to whether every condition held. */
async function check<T>(vu: VU, value: T, conditions: Record<string, (value: T) => unknown>): Promise<boolean> {
  let passed = true;
  for (const [name, condition] of Object.entries(conditions)) {
    const ok = Boolean(await condition(value));
    vu.sample(name, 0, ok, ok ? {} : { error: `check failed: ${name}` });
    passed &&= ok;
  }
  return passed;
}
"#;

const RANDOM_INT: &str = r#"
/** k6-utils randomIntBetween: a whole number from min to max, both included. */
function randomIntBetween(min: number, max: number): number {
  return Math.floor(Math.random() * (max - min + 1) + min);
}
"#;

const RANDOM_ITEM: &str = r#"
/** k6-utils randomItem: one element of the list, chosen at random. */
function randomItem<T>(items: readonly T[]): T {
  return items[Math.floor(Math.random() * items.length)];
}
"#;

const K6_PARAMS: &str = r#"
/** k6 request parameters as bt request options: headers, tags.name, timeout (milliseconds or a
 *  duration) and redirects: 0. Any other parameter has no bt equivalent and throws. */
function k6Params(params: any): { headers?: Record<string, string>; name?: string; timeout?: string; followRedirects?: boolean } {
  const options: { headers?: Record<string, string>; name?: string; timeout?: string; followRedirects?: boolean } = {};
  for (const [key, value] of Object.entries(params ?? {}) as [string, any][]) {
    if (key === "headers") options.headers = value;
    else if (key === "tags" && Object.keys(value ?? {}).every(tag => tag === "name")) options.name = value?.name;
    else if (key === "timeout") options.timeout = typeof value === "number" ? `${value}ms` : value;
    else if (key === "redirects" && value === 0) options.followRedirects = false;
    else if (key !== "responseType") throw new Error(`k6 request parameter ${key} has no bt equivalent; convert it by hand`);
  }
  return options;
}
"#;

/// The classes that stand for the `k6/metrics` classes a script imports (by local name), and
/// what they share: the code to put before the script's own.
pub(super) fn metric_classes(classes: &[(String, Metric)]) -> String {
    let mut classes = classes.to_vec();
    classes.sort_by(|a, b| a.0.cmp(&b.0));
    classes.dedup();
    let mut out = String::new();
    for (local, metric) in &classes {
        let (template, class) = match metric {
            Metric::Trend => (TREND, "Trend"),
            Metric::Counter => (COUNTER, "Counter"),
            Metric::Rate => (RATE, "Rate"),
            Metric::Gauge => (GAUGE, "Gauge"),
        };
        out.push_str(&template.replace(&format!("class {class} "), &format!("class {local} ")));
    }
    if !classes.is_empty() {
        out.push_str(METRIC_NAME);
    }
    out
}

const TREND: &str = r#"
/** k6/metrics' Trend: each add() is a bt custom sample (vu.sample) with the value as its time in
 *  milliseconds, named after the trend with k6's tags as its sub-metrics are (`name{tag:value}`).
 *  The samples are with the summary's custom samples. */
class Trend {
  readonly name: string;
  constructor(name: string, _isTime?: boolean) {
    this.name = name;
  }
  add(vu: VU, value: number, tags?: Record<string, unknown>): void {
    vu.sample(k6MetricName(this.name, tags), k6MetricValue(value));
  }
}
"#;

const COUNTER: &str = r#"
/** REVIEW(bt import): approximated: k6/metrics' Counter, which bt does not have. Each add() is a
 *  custom sample (vu.sample) with the value as its time: their count is the count of add() calls,
 *  and count × average is the counter's total. */
class Counter {
  readonly name: string;
  constructor(name: string) {
    this.name = name;
  }
  add(vu: VU, value: number, tags?: Record<string, unknown>): void {
    vu.sample(k6MetricName(this.name, tags), k6MetricValue(value));
  }
}
"#;

const RATE: &str = r#"
/** REVIEW(bt import): approximated: k6/metrics' Rate, which bt does not have. Each add() is a 0 ms
 *  custom sample (vu.sample) named after the rate with `: true` or `: false` after it, as k6 counts
 *  a non-zero value as true: the rate is the share of `true` samples. A false value fails
 *  nothing, as in k6. */
class Rate {
  readonly name: string;
  constructor(name: string) {
    this.name = name;
  }
  add(vu: VU, value: unknown, tags?: Record<string, unknown>): void {
    vu.sample(`${k6MetricName(this.name, tags)}: ${value ? "true" : "false"}`, 0);
  }
}
"#;

const GAUGE: &str = r#"
/** REVIEW(bt import): approximated: k6/metrics' Gauge, which bt does not have. Each add() is a
 *  custom sample (vu.sample) with the value as its time: k6 keeps the last value, bt's summary has
 *  the samples' minimum, maximum and average. */
class Gauge {
  readonly name: string;
  constructor(name: string, _isTime?: boolean) {
    this.name = name;
  }
  add(vu: VU, value: number, tags?: Record<string, unknown>): void {
    vu.sample(k6MetricName(this.name, tags), k6MetricValue(value));
  }
}
"#;

const METRIC_NAME: &str = r#"
/** A k6 metric's name with its tags, as k6 writes a sub-metric: `name{tag:value,other:value}`. */
function k6MetricName(name: string, tags?: Record<string, unknown>): string {
  const pairs = Object.entries(tags ?? {}).map(([key, value]) => `${key}:${value}`);
  return pairs.length > 0 ? `${name}{${pairs.join(",")}}` : name;
}

/** A sample's time in milliseconds: a number from 0 to the most bt records. */
function k6MetricValue(value: number): number {
  return Math.min(Math.max(Number(value) || 0, 0), 2147483647);
}
"#;

const MISSING: &str = r#"
/** A stand-in for an import bt does not have, used where the module loads (k6's init code). bt
 *  evaluates the module to read the project's configuration: there, and while a worker loads the
 *  module, every use of the stand-in does nothing. Once a flow uses it, it throws an error that
 *  names the import. */
function k6Missing(name: string, module: string): any {
  const running = (): boolean => {
    try {
      // `vars` answers only while a flow runs.
      (globalThis as any).vars.has("");
      return true;
    } catch {
      return false;
    }
  };
  const use = (): any => {
    if (running()) throw new Error(`${name} from ${module} has no bt equivalent: convert the code that uses it`);
    return standIn;
  };
  const standIn: any = new Proxy(function () {}, {
    get: (_, key) => (key === Symbol.toPrimitive ? () => "" : key === "then" ? undefined : use()),
    apply: () => use(),
    construct: () => use(),
  });
  return standIn;
}
"#;

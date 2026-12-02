//! One Playwright file to a bt module: a spec's tests become flows, and any file (a spec or a
//! module it imports, such as a page object) gets its Playwright calls converted.
//!
//! Source to source: the file's own code, values and comments stay where they are; `test(...)`
//! becomes `export const <name> = flow(...)` with its fixtures from the user (`await vu.page()`),
//! `test.describe` blocks are flattened into the flows' names, hooks are written into the flows
//! they run for, `test.step` is `vu.transaction`, `expect` stays (bt has Playwright's),
//! and requests of Playwright's API client are bt's own (recorded) requests. What cannot be
//! said for certain is left as a `TODO(bt import)` comment and reported.
use super::config::{self, Settings};
use super::expect;
use super::text::{self, Edit, VERBATIM};
use super::{Finding, Level};
use bt_plan::ts_syntax::quote;
use oxc_allocator::Allocator;
use oxc_ast::{AstKind, ast::*};
use oxc_parser::Parser;
use oxc_semantic::{NodeId, Semantic, SemanticBuilder, SymbolId};
use oxc_span::{GetSpan, SourceType, Span};
use std::collections::{BTreeSet, HashMap, HashSet};

/// What a file is converted with.
pub(super) struct Input<'i> {
    pub source: &'i str,
    /// The file's name in the report (none for a pasted script).
    pub file: Option<&'i str>,
    pub source_type: SourceType,
    /// Whether a relative import names a module that is converted too; others are left as a
    /// TODO.
    pub resolves: &'i dyn Fn(&str) -> bool,
    /// Export names taken in the project, so each flow can be imported by its own name.
    pub taken: &'i mut BTreeSet<String>,
    /// Flow names taken in the project.
    pub names: &'i mut BTreeSet<String>,
    /// The `baseURL` of the Playwright configuration, as TypeScript, for the `baseURL` fixture.
    pub base_url: Option<String>,
}

/// A flow the conversion made of a test.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Flow {
    /// The name the module exports it as.
    pub export: String,
    /// The flow's name: the test's title, after those of its `describe` blocks.
    pub name: String,
    /// False for a test Playwright skips (`test.skip`, `test.fixme`): converted, in no test.
    pub run: bool,
    /// Focused with `test.only` or inside `test.describe.only`: when any test is, Playwright
    /// runs only those, and so do the converted tests.
    #[serde(skip)]
    pub focused: bool,
}

pub(super) struct Output {
    pub source: String,
    pub flows: Vec<Flow>,
    pub findings: Vec<Finding>,
    /// The relative modules it imports, as written.
    pub imports: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Fixture {
    Page,
    Context,
    Browser,
    Request,
    BaseUrl,
    BrowserName,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HookKind {
    BeforeEach,
    AfterEach,
    BeforeAll,
    AfterAll,
}

/// A test or hook function.
#[derive(Clone, Copy)]
struct Func<'a> {
    span: Span,
    params: &'a FormalParameters<'a>,
    block: Option<&'a FunctionBody<'a>>,
    expression: Option<&'a Expression<'a>>,
}

struct Title {
    text: String,
    literal: Option<String>,
}

enum Item<'a> {
    Test {
        title: Title,
        func: Func<'a>,
        run: bool,
        only: bool,
    },
    Describe {
        title: Option<Title>,
        items: Vec<Item<'a>>,
        run: bool,
        only: bool,
    },
    Hook {
        kind: HookKind,
        func: Func<'a>,
    },
    Use(Settings),
}

pub(super) struct Cx<'s, 'a> {
    pub src: &'s str,
    pub sem: &'a Semantic<'a>,
    file: Option<String>,
    pub edits: Vec<Edit>,
    pub findings: Vec<Finding>,
    /// Bindings of Playwright's `test` (and of tests extended from it).
    test: HashSet<SymbolId>,
    /// Bindings of Playwright's `expect`.
    pub expect: HashSet<SymbolId>,
    /// Fixture parameters of tests and hooks.
    pub fixtures: HashMap<SymbolId, Fixture>,
    /// Variables that hold the response of a request that is now bt's own.
    pub responses: HashSet<SymbolId>,
    /// The test and hook functions: where the user (`vu`) is in scope.
    vu_spans: Vec<Span>,
    /// Statements the structure pass took (tests, hooks, describes, imports).
    taken: Vec<Span>,
    /// Statements outside the tests, in source order: (span, inside a describe).
    others: Vec<(Span, bool)>,
    /// How the module imports `expect` from "breaktest" (`expect`, `expect as e`).
    expect_names: Vec<String>,
    /// Type names imported from Playwright, for `Playwright.<name>`.
    types: BTreeSet<String>,
    imports: Vec<String>,
    step_helper: bool,
}

pub(super) fn convert(input: Input) -> Result<Output, Vec<String>> {
    let Input {
        source,
        file,
        source_type,
        resolves,
        taken,
        names,
        base_url,
    } = input;
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, source_type).parse();
    if !parsed.diagnostics.is_empty() {
        return Err(parsed.diagnostics.iter().map(ToString::to_string).collect());
    }
    let program = allocator.alloc(parsed.program);
    let semantic = SemanticBuilder::new()
        .with_build_nodes(true)
        .build(program)
        .semantic;
    for reserved in ["vu", "flow", "env", "Playwright"] {
        if semantic.scoping().symbol_names().any(|n| n == reserved) {
            return Err(vec![format!(
                "The script declares `{reserved}`, a name the converted flows use: rename it before converting"
            )]);
        }
    }
    let mut cx = Cx {
        src: source,
        sem: &semantic,
        file: file.map(str::to_owned),
        edits: vec![],
        findings: vec![],
        test: HashSet::new(),
        expect: HashSet::new(),
        fixtures: HashMap::new(),
        responses: HashSet::new(),
        vu_spans: vec![],
        taken: vec![],
        others: vec![],
        expect_names: Vec::new(),
        types: BTreeSet::new(),
        imports: vec![],
        step_helper: false,
    };
    cx.imports(program, resolves);
    let items = cx.items(&program.body, false);
    cx.verbatim_lines();
    cx.requests();
    cx.environment();
    cx.response_calls();
    cx.statements();
    cx.left_over();
    let flows = cx.flows(&items, taken, names, base_url.as_deref())?;
    cx.assemble(flows)
}

impl<'s, 'a> Cx<'s, 'a> {
    // ---- places, reports, edits ----

    pub fn text(&self, span: Span) -> &'s str {
        &self.src[span.start as usize..span.end as usize]
    }

    pub fn report(&mut self, level: Level, span: Span, message: impl Into<String>) {
        self.findings.push(Finding {
            level,
            file: self.file.clone(),
            line: Some(text::line_of(self.src, span.start as usize)),
            message: message.into(),
        });
    }

    fn edit(&mut self, start: usize, end: usize, text: impl Into<String>) {
        // Code that is removed or replaced already keeps no conversion of its own.
        if self.edits.iter().any(|e| {
            e.start < e.end && e.start <= start && end <= e.end && (e.start, e.end) != (start, end)
        }) {
            return;
        }
        self.edits.push(Edit {
            start,
            end,
            text: text.into(),
            order: 1,
        });
    }

    /// The code of `span` with the conversions inside it.
    pub fn render(&self, span: Span) -> Result<String, String> {
        text::render(
            self.src,
            span.start as usize,
            span.end as usize,
            &self.edits,
        )
    }

    /// Replace a whole statement: the conversions inside it are taken into `text` already, or
    /// dropped. An insertion right behind it stays.
    pub fn replace_statement(&mut self, span: Span, text: String) {
        let (start, end) = (span.start as usize, span.end as usize);
        self.edits
            .retain(|e| !(e.start >= start && e.end <= end && !(e.start == end && e.end == end)));
        self.edit(start, end, text);
    }

    /// Leave a statement as a TODO comment with its code.
    pub fn todo_statement(&mut self, span: Span, reason: &str) {
        let text = text::todo(self.src, span.start as usize, span.end as usize, reason);
        self.replace_statement(span, text);
    }

    fn remove_statement(&mut self, span: Span) {
        let (start, end) = text::statement_cut(self.src, span.start as usize, span.end as usize);
        self.edits
            .retain(|e| !(e.start >= start && e.end <= end && !(e.start == end && e.end == end)));
        self.edit(start, end, "");
    }

    pub fn symbol(&self, expr: &Expression) -> Option<SymbolId> {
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

    pub fn fixture(&self, expr: &Expression) -> Option<Fixture> {
        self.symbol(expr)
            .and_then(|s| self.fixtures.get(&s).copied())
    }

    fn in_vu(&self, pos: u32) -> bool {
        self.vu_spans.iter().any(|s| s.start <= pos && pos < s.end)
    }

    /// The names of a callee written as `root.a.b`, with the root's binding.
    fn chain<'e>(&self, expr: &'e Expression<'a>) -> Option<(SymbolId, Vec<&'e str>)> {
        let mut names = Vec::new();
        let mut e = expr.get_inner_expression();
        loop {
            match e {
                Expression::StaticMemberExpression(m) => {
                    names.push(m.property.name.as_str());
                    e = m.object.get_inner_expression();
                }
                Expression::Identifier(id) => {
                    names.reverse();
                    return Some((self.reference(id)?, names));
                }
                _ => return None,
            }
        }
    }

    /// The test call a callee names: `test.describe.only` gives `["describe", "only"]`.
    fn test_path<'e>(&self, callee: &'e Expression<'a>) -> Option<Vec<&'e str>> {
        let (root, names) = self.chain(callee)?;
        self.test.contains(&root).then_some(names)
    }

    /// `expect` (or `expect as <local>`) for the import from "breaktest".
    fn expect_import(&mut self, local: &str) {
        let name = if local == "expect" {
            "expect".to_owned()
        } else {
            format!("expect as {local}")
        };
        if !self.expect_names.contains(&name) {
            self.expect_names.push(name);
        }
    }

    pub fn is_expect(&self, expr: &Expression) -> bool {
        self.symbol(expr).is_some_and(|s| self.expect.contains(&s))
    }

    /// The statement a node is in, inside a function body or block; none past a function.
    fn statement_of(&self, mut id: NodeId) -> Option<Span> {
        loop {
            let parent = self.sem.nodes().parent_id(id);
            if parent == id {
                return None;
            }
            match self.sem.nodes().kind(parent) {
                AstKind::FunctionBody(_) | AstKind::BlockStatement(_) | AstKind::Program(_) => {
                    return Some(self.sem.nodes().kind(id).span());
                }
                AstKind::Function(_) | AstKind::ArrowFunctionExpression(_) => return None,
                _ => id = parent,
            }
        }
    }

    // ---- imports ----

    fn imports(&mut self, program: &'a Program<'a>, resolves: &dyn Fn(&str) -> bool) {
        for statement in &program.body {
            match statement {
                Statement::ImportDeclaration(import) => self.import(import, resolves),
                Statement::VariableDeclaration(declaration) => self.declaration(declaration),
                Statement::ExportDeclaration(export) => {
                    if let Declaration::VariableDeclaration(declaration) = &export.declaration {
                        self.declaration_at(declaration, export.span);
                    }
                }
                _ => {}
            }
        }
    }

    fn import(&mut self, import: &'a ImportDeclaration<'a>, resolves: &dyn Fn(&str) -> bool) {
        let module = import.source.value.as_str().unwrap_or_default().to_owned();
        let playwright = matches!(module.as_str(), "@playwright/test" | "playwright/test");
        let relative = module.starts_with('.');
        let mut kept = Vec::new();
        let mut dropped_test = false;
        for specifier in import.specifiers.iter().flatten() {
            match specifier {
                ImportDeclarationSpecifier::ImportSpecifier(s) => {
                    let imported = s.imported.name().to_string();
                    let local = s.local.name.to_string();
                    let symbol = s.local.symbol_id.get();
                    let type_only = import.import_kind.is_type() || s.import_kind.is_type();
                    if playwright || (imported == "test" || imported == "expect") && !type_only {
                        match imported.as_str() {
                            "test" if !type_only => {
                                self.test.extend(symbol);
                                dropped_test = true;
                            }
                            "expect" if !type_only => {
                                self.expect.extend(symbol);
                                self.expect_import(&local);
                                dropped_test = true;
                            }
                            _ if playwright && is_type_name(&imported) => {
                                self.types.insert(if imported == local {
                                    imported
                                } else {
                                    format!("{local} = Playwright.{imported}")
                                });
                            }
                            "devices" | "defineConfig" => {}
                            _ if playwright => self.report(
                                Level::Warning,
                                import.span,
                                format!("`{imported}` of @playwright/test has no counterpart in bt and is left out: the code that uses it needs a rewrite"),
                            ),
                            _ => kept.push(self.text(s.span).to_owned()),
                        }
                    } else {
                        kept.push(self.text(s.span).to_owned());
                    }
                }
                _ => kept.push(self.text(specifier.span()).to_owned()),
            }
        }
        let span = import.span;
        if playwright {
            self.taken.push(span);
            self.remove_statement(span);
            return;
        }
        if relative && dropped_test {
            self.report(
                Level::Warning,
                span,
                format!("`test`/`expect` from {module} are taken as Playwright's: the fixtures that module adds with test.extend are not converted (each one is a TODO where a test uses it)"),
            );
        }
        if relative {
            if !resolves(&module) {
                if dropped_test && kept.is_empty() {
                    self.taken.push(span);
                    self.remove_statement(span);
                    return;
                }
                self.taken.push(span);
                self.todo_statement(
                    span,
                    &format!("{module} is not part of the converted project: copy it in (converted) or replace what it gives"),
                );
                self.report(
                    Level::Warning,
                    span,
                    format!("the import of {module} is a TODO: the module is not part of the converted project"),
                );
                return;
            }
            if !self.imports.contains(&module) {
                self.imports.push(module.clone());
            }
            if dropped_test {
                self.taken.push(span);
                if kept.is_empty() {
                    self.remove_statement(span);
                } else {
                    let text = format!("import {{ {} }} from {};", kept.join(", "), quote(&module));
                    self.replace_statement(span, text);
                }
            }
            return;
        }
        if module == "breaktest" {
            return;
        }
        self.taken.push(span);
        let reason = if module.starts_with("dotenv") {
            "bt reads no .env file: give values with --param NAME=VALUE (env(\"NAME\")) or as profile variables".to_owned()
        } else {
            format!(
                "{module} is an npm or Node module, which bt does not load: replace what it gives"
            )
        };
        self.todo_statement(span, &reason);
        self.report(
            Level::Warning,
            span,
            format!("the import of {module} is a TODO: {reason}"),
        );
    }

    fn declaration(&mut self, declaration: &'a VariableDeclaration<'a>) {
        self.declaration_at(declaration, declaration.span);
    }

    /// `const { test, expect } = require('@playwright/test')` and
    /// `const test = base.extend({...})`.
    fn declaration_at(&mut self, declaration: &'a VariableDeclaration<'a>, span: Span) {
        for d in &declaration.declarations {
            let Some(init) = &d.init else { continue };
            if let Expression::CallExpression(call) = init.get_inner_expression()
                && call
                    .callee
                    .get_identifier_reference()
                    .is_some_and(|i| i.name == "require")
                && matches!(call.arguments.first(), Some(Argument::StringLiteral(s))
                    if matches!(s.value.as_str(), Some("@playwright/test" | "playwright/test")))
            {
                if let BindingPattern::ObjectPattern(o) = &d.id {
                    for p in &o.properties {
                        let key = p
                            .key
                            .static_name()
                            .and_then(|k| k.as_str().map(str::to_owned));
                        let symbol = p
                            .value
                            .get_binding_identifier()
                            .and_then(|b| b.symbol_id.get());
                        match key.as_deref() {
                            Some("test") => self.test.extend(symbol),
                            Some("expect") => {
                                self.expect.extend(symbol);
                                if let Some(b) = p.value.get_binding_identifier() {
                                    self.expect_import(b.name.as_str());
                                }
                            }
                            _ => {}
                        }
                    }
                }
                self.taken.push(span);
                self.remove_statement(span);
                return;
            }
            if let Expression::CallExpression(call) = init.get_inner_expression()
                && let Some((root, names)) = self.chain(&call.callee)
                && self.test.contains(&root)
                && names == ["extend"]
            {
                self.test.extend(
                    d.id.get_binding_identifier()
                        .and_then(|b| b.symbol_id.get()),
                );
                self.taken.push(span);
                self.todo_statement(span, "custom fixtures (test.extend) have no counterpart in bt: set up what they give in the flow (or in its setup) and pass it on");
                self.report(
                    Level::Warning,
                    span,
                    "test.extend is a TODO: bt has no fixtures; each test that uses one of its fixtures gets a TODO for it",
                );
                return;
            }
        }
    }

    // ---- structure: tests, describes, hooks ----

    fn items(&mut self, statements: &'a [Statement<'a>], nested: bool) -> Vec<Item<'a>> {
        let mut items = Vec::new();
        // `test.skip('why')` or `test.fixme('why')` in a file or describe block (Playwright
        // 1.65's description-only form): every test of the scope is skipped.
        let mut skip_scope = false;
        for statement in statements {
            let span = statement.span();
            let call = match statement {
                Statement::ExpressionStatement(s) => match s.expression.get_inner_expression() {
                    Expression::CallExpression(c) => Some(&**c),
                    _ => None,
                },
                _ => None,
            };
            let path = call.and_then(|c| self.test_path(&c.callee));
            let (Some(call), Some(path)) = (call, path) else {
                if nested
                    && let Statement::VariableDeclaration(d) = statement
                    && !matches!(d.kind, VariableDeclarationKind::Const)
                {
                    self.report(Level::Warning, span, "a let/var of a describe block is module state now, shared by every user of the flows: keep per-user values in the flow (or vu.state)");
                }
                self.others.push((span, nested));
                continue;
            };
            self.taken.push(span);
            let function = call.arguments.last().and_then(|a| self.func(a));
            let title = (call.arguments.len() >= 2)
                .then(|| call.arguments[0].as_expression())
                .flatten()
                .map(|e| self.title(e));
            let path: Vec<&str> = path.into_iter().collect();
            match path.as_slice() {
                [] | ["only"] | ["fail"] | ["skip" | "fixme"]
                    if function.is_some() && title.is_some() =>
                {
                    let run = !matches!(path.as_slice(), ["skip" | "fixme"]);
                    if !run {
                        self.report(Level::Info, span, "a skipped test (test.skip/test.fixme) is converted into a flow that no test runs");
                    }
                    if path == ["fail"] {
                        self.report(Level::Warning, span, "test.fail expects the test to fail; the flow fails as the test does: review whether it belongs in a load test");
                    }
                    if call.arguments.len() > 2 {
                        self.report(
                            Level::Info,
                            span,
                            "the test's details (tags, annotations) are left out",
                        );
                    }
                    self.vu_spans.push(function.unwrap().span);
                    self.register(function.unwrap());
                    items.push(Item::Test {
                        title: title.unwrap(),
                        func: function.unwrap(),
                        run,
                        only: path == ["only"],
                    });
                }
                ["skip" | "fixme"]
                    if function.is_none()
                        && call.arguments.len() == 1
                        && call.arguments[0]
                            .as_expression()
                            .is_some_and(is_description) =>
                {
                    self.report(
                        Level::Info,
                        span,
                        format!(
                            "test.{}('…') skips every test of its scope: they are converted into flows that no test runs",
                            path[0]
                        ),
                    );
                    self.remove_statement(span);
                    skip_scope = true;
                }
                ["describe", "configure"] | ["setTimeout"] | ["slow"] => {
                    self.report(
                        Level::Info,
                        span,
                        format!(
                            "test.{} is left out: bt runs every flow on its own, each to its end",
                            path.join(".")
                        ),
                    );
                    self.remove_statement(span);
                }
                ["describe", modifiers @ ..]
                    if modifiers.iter().all(|m| {
                        matches!(*m, "only" | "skip" | "fixme" | "serial" | "parallel")
                    }) && function.is_some() =>
                {
                    let run = !modifiers.iter().any(|m| matches!(*m, "skip" | "fixme"));
                    if modifiers.contains(&"serial") {
                        self.report(Level::Info, span, "test.describe.serial: each test is a flow of its own; to run them as one journey, call them in sequence in one flow");
                    }
                    let body = function.unwrap();
                    let inner = match body.block {
                        Some(b) => self.items(&b.statements, true),
                        None => Vec::new(),
                    };
                    items.push(Item::Describe {
                        title,
                        items: inner,
                        run,
                        only: modifiers.contains(&"only"),
                    });
                }
                [hook @ ("beforeEach" | "afterEach" | "beforeAll" | "afterAll")]
                    if function.is_some() =>
                {
                    let kind = match *hook {
                        "beforeEach" => HookKind::BeforeEach,
                        "afterEach" => HookKind::AfterEach,
                        "beforeAll" => HookKind::BeforeAll,
                        _ => HookKind::AfterAll,
                    };
                    match kind {
                        HookKind::BeforeEach => self.report(Level::Info, span, "test.beforeEach runs at the start of each flow in its scope"),
                        HookKind::AfterEach => self.report(Level::Info, span, "test.afterEach runs at the end of each flow in its scope, only when the flow got there (it is not in a finally)"),
                        HookKind::BeforeAll => self.report(Level::Info, span, "test.beforeAll is the setup of each flow in its scope: it runs once per virtual user, before its first iteration, not once per worker"),
                        HookKind::AfterAll => self.report(Level::Info, span, "test.afterAll is the teardown of each flow in its scope: it runs once per virtual user, when it ends"),
                    }
                    self.vu_spans.push(function.unwrap().span);
                    self.register(function.unwrap());
                    items.push(Item::Hook {
                        kind,
                        func: function.unwrap(),
                    });
                }
                ["use"] => match call.arguments.first() {
                    Some(Argument::ObjectExpression(o)) => {
                        let mut findings = Vec::new();
                        let settings = config::settings(o, self.src, &mut |level, at, message| {
                            findings.push((level, at, message))
                        });
                        for (level, at, message) in findings {
                            self.report(level, at, message);
                        }
                        self.report(
                            Level::Info,
                            span,
                            "test.use is the browser overrides of the flows in its scope",
                        );
                        self.remove_statement(span);
                        items.push(Item::Use(settings));
                    }
                    _ => {
                        self.todo_statement(span, "test.use with computed options: set them in the flows' overrides.browser");
                        self.report(
                            Level::Warning,
                            span,
                            "test.use with computed options is a TODO",
                        );
                    }
                },
                _ => {
                    let what = format!("test.{}", path.join("."));
                    self.todo_statement(span, &format!("{what} has no counterpart in bt"));
                    self.report(
                        Level::Warning,
                        span,
                        format!("{what} is a TODO: it has no counterpart in bt"),
                    );
                }
            }
        }
        if skip_scope {
            for item in &mut items {
                if let Item::Test { run, .. } | Item::Describe { run, .. } = item {
                    *run = false;
                }
            }
        }
        items
    }

    /// The fixture parameters of a test or hook, known before its calls are converted.
    fn register(&mut self, func: Func<'a>) {
        let Some(BindingPattern::ObjectPattern(pattern)) =
            func.params.items.first().map(|p| &p.pattern)
        else {
            return;
        };
        for property in &pattern.properties {
            let key = property
                .key
                .static_name()
                .and_then(|k| k.as_str().map(str::to_owned));
            if let Some(fixture) = key.as_deref().and_then(fixture_of)
                && let Some(symbol) = property
                    .value
                    .get_binding_identifier()
                    .and_then(|b| b.symbol_id.get())
            {
                self.fixtures.insert(symbol, fixture);
            }
        }
    }

    fn func(&self, argument: &'a Argument<'a>) -> Option<Func<'a>> {
        match argument {
            Argument::ArrowFunctionExpression(f) => Some(Func {
                span: f.span,
                params: &f.params,
                block: f.body.as_function_body(),
                expression: f.body.as_expression(),
            }),
            Argument::FunctionExpression(f) => Some(Func {
                span: f.span,
                params: &f.params,
                block: f.body.as_deref(),
                expression: None,
            }),
            _ => None,
        }
    }

    fn title(&self, expr: &Expression) -> Title {
        let literal = match expr.get_inner_expression() {
            Expression::StringLiteral(s) => s.value.as_str().map(str::to_owned),
            Expression::TemplateLiteral(t) if t.expressions.is_empty() => t
                .quasis
                .first()
                .and_then(|q| q.value.cooked.as_ref())
                .and_then(|c| c.as_str().map(str::to_owned)),
            _ => None,
        };
        Title {
            text: self.text(expr.span()).to_owned(),
            literal,
        }
    }

    /// Lines inside a multi-line template literal keep their indentation.
    fn verbatim_lines(&mut self) {
        let mut positions = Vec::new();
        for node in self.sem.nodes().iter() {
            if let AstKind::TemplateLiteral(t) = node.kind() {
                let (start, end) = (t.span.start as usize, t.span.end as usize);
                for (i, _) in self.src[start..end].match_indices('\n') {
                    positions.push(start + i + 1);
                }
            }
        }
        for at in positions {
            self.edits.push(Edit {
                start: at,
                end: at,
                text: VERBATIM.to_string(),
                order: 0,
            });
        }
    }

    // ---- Playwright's API client to bt's requests ----

    fn requests(&mut self) {
        let sem = self.sem;
        for node in sem.nodes().iter() {
            let AstKind::CallExpression(call) = node.kind() else {
                continue;
            };
            let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression()
            else {
                continue;
            };
            let method = member.property.name.as_str();
            if !matches!(
                method,
                "get" | "post" | "put" | "patch" | "delete" | "head" | "fetch"
            ) {
                continue;
            }
            // `request.post`, `page.request.post`, `context.request.post`.
            let owner = match member.object.get_inner_expression() {
                Expression::StaticMemberExpression(m) if m.property.name == "request" => {
                    match self.fixture(&m.object) {
                        Some(Fixture::Page | Fixture::Context) => Some(true),
                        _ => None,
                    }
                }
                e => (self.fixture(e) == Some(Fixture::Request)).then_some(false),
            };
            let Some(shares_cookies) = owner else {
                if let Expression::StaticMemberExpression(m) = member.object.get_inner_expression()
                    && m.property.name == "request"
                    && self.text(m.span).contains("page")
                {
                    self.report(Level::Info, call.span, "a request of Playwright's API client outside a test is left as it is: it works, but is not recorded (bt records vu.get, vu.post, ...)");
                }
                continue;
            };
            if !self.in_vu(call.span.start) {
                continue;
            }
            if method == "fetch" {
                self.report(Level::Warning, call.span, "request.fetch is left as it is (not recorded): write it as vu.request(method, url, options)");
                continue;
            }
            self.edit(
                member.span.start as usize,
                member.span.end as usize,
                format!("vu.{method}"),
            );
            if let Some(Argument::ObjectExpression(options)) = call.arguments.get(1) {
                self.request_options(options);
            } else if call.arguments.len() > 1 {
                self.report(Level::Warning, call.span, "the request's options are not an object literal: rename data to json (or body), form to body: { form }, params to query");
            }
            let mut message = format!(
                "{} is `vu.{method}`: a bt request, recorded as a request sample; a status of 400 or more fails it unless a check says otherwise, and bt does not follow redirects unless http.followRedirects is set",
                self.text(member.span)
            );
            if shares_cookies {
                message.push_str("; its cookies are copied into the browser after it (`await vu.cookiesToBrowser()`), as the context's own client shares them");
                match self.statement_of(node.id()) {
                    Some(statement) => {
                        let at = statement.end as usize;
                        let indent = text::indent_at(self.src, statement.start as usize).to_owned();
                        self.edits.push(Edit {
                            start: at,
                            end: at,
                            text: format!("\n{indent}await vu.cookiesToBrowser();"),
                            order: 2,
                        });
                    }
                    None => message.push_str(" (TODO: add `await vu.cookiesToBrowser()` after it)"),
                }
            }
            self.report(Level::Info, call.span, message);
            // `const response = await request.post(...)`
            let mut up = sem.nodes().parent_id(node.id());
            if matches!(sem.nodes().kind(up), AstKind::AwaitExpression(_)) {
                up = sem.nodes().parent_id(up);
            }
            if let AstKind::VariableDeclarator(d) = sem.nodes().kind(up)
                && let Some(symbol) =
                    d.id.get_binding_identifier()
                        .and_then(|b| b.symbol_id.get())
            {
                self.responses.insert(symbol);
            }
        }
    }

    fn request_options(&mut self, options: &ObjectExpression) {
        for property in &options.properties {
            let ObjectPropertyKind::ObjectProperty(p) = property else {
                continue;
            };
            let Some(key) = (!p.computed)
                .then(|| p.key.static_name())
                .flatten()
                .and_then(|k| k.as_str().map(str::to_owned))
            else {
                continue;
            };
            let value = self.text(p.value.span()).to_owned();
            let (start, end) = (p.span.start as usize, p.span.end as usize);
            match key.as_str() {
                "data" => {
                    let text = matches!(
                        p.value.get_inner_expression(),
                        Expression::StringLiteral(_) | Expression::TemplateLiteral(_)
                    );
                    if p.shorthand {
                        self.edit(start, end, format!("{}: data", if text { "body" } else { "json" }));
                    } else {
                        self.edit(
                            p.key.span().start as usize,
                            p.key.span().end as usize,
                            if text { "body" } else { "json" },
                        );
                    }
                }
                "form" => self.edit(start, end, format!("body: {{ form: {value} }}")),
                "params" => {
                    if p.shorthand {
                        self.edit(start, end, "query: params");
                    } else {
                        self.edit(p.key.span().start as usize, p.key.span().end as usize, "query");
                    }
                    self.report(Level::Info, p.span, "params is the request's query; its values must be strings");
                }
                "headers" => {}
                "failOnStatusCode" | "ignoreHTTPSErrors" | "maxRedirects" | "maxRetries" | "timeout" => {
                    let (s, e) = list_cut(self.src, start, end);
                    self.edit(s, e, "");
                    self.report(
                        Level::Info,
                        p.span,
                        format!("the request option {key} is left out: bt fails a request on a status of 400 or more, and takes timeouts, TLS and redirects from the profile's http settings"),
                    );
                }
                _ => self.report(
                    Level::Warning,
                    p.span,
                    format!("the request option {key} has no counterpart in bt's request options: rewrite it"),
                ),
            }
        }
    }

    /// The response methods of Playwright's API client on bt's response.
    fn response_calls(&mut self) {
        let sem = self.sem;
        let responses: Vec<SymbolId> = self.responses.iter().copied().collect();
        for symbol in responses {
            for r in sem.scoping().get_resolved_references(symbol) {
                let member_id = sem.nodes().parent_id(r.node_id());
                let AstKind::StaticMemberExpression(member) = sem.nodes().kind(member_id) else {
                    continue;
                };
                let AstKind::CallExpression(call) =
                    sem.nodes().kind(sem.nodes().parent_id(member_id))
                else {
                    continue;
                };
                if call.callee.span() != member.span {
                    continue;
                }
                let object = self.text(member.object.span()).to_owned();
                let (start, end) = (call.span.start as usize, call.span.end as usize);
                match member.property.name.as_str() {
                    "ok" | "status" if call.arguments.is_empty() => {
                        self.edit(start, end, format!("{object}.{}", member.property.name));
                    }
                    "body" if call.arguments.is_empty() => {
                        self.edit(start, end, format!("{object}.bytes()"));
                    }
                    "json" | "text" => {}
                    "headers" | "headersArray" | "allHeaders" => self.report(
                        Level::Warning,
                        call.span,
                        format!("{}() is not on bt's response: read one header with {object}.header(name)", member.property.name),
                    ),
                    other => self.report(
                        Level::Warning,
                        call.span,
                        format!("{other}() is not on bt's response (status, ok, header(), text(), json(), bytes())"),
                    ),
                }
            }
        }
    }

    // ---- process.env ----

    fn environment(&mut self) {
        let sem = self.sem;
        let mut uses = false;
        for node in sem.nodes().iter() {
            let (span, name) = match node.kind() {
                AstKind::StaticMemberExpression(m) => (m.span, m.property.name.to_string()),
                AstKind::ComputedMemberExpression(m) => match &m.expression {
                    Expression::StringLiteral(s) => match s.value.as_str() {
                        Some(name) => (m.span, name.to_owned()),
                        None => continue,
                    },
                    _ => continue,
                },
                _ => continue,
            };
            let object = match node.kind() {
                AstKind::StaticMemberExpression(m) => &m.object,
                AstKind::ComputedMemberExpression(m) => &m.object,
                _ => continue,
            };
            let Expression::StaticMemberExpression(env) = object.get_inner_expression() else {
                continue;
            };
            if env.property.name != "env"
                || !env.object.get_inner_expression().is_specific_id("process")
            {
                continue;
            }
            uses = true;
            let parent = sem.nodes().parent_id(node.id());
            if let AstKind::LogicalExpression(l) = sem.nodes().kind(parent)
                && l.left.span() == span
                && matches!(l.operator, LogicalOperator::Coalesce | LogicalOperator::Or)
                && matches!(l.right.get_inner_expression(), Expression::StringLiteral(_))
            {
                let fallback = self.text(l.right.span()).to_owned();
                self.edit(
                    l.span.start as usize,
                    l.span.end as usize,
                    format!("env({}, {fallback})", quote(&name)),
                );
            } else {
                self.edit(
                    span.start as usize,
                    span.end as usize,
                    format!("env({}, \"\")", quote(&name)),
                );
            }
        }
        if uses {
            self.findings.push(Finding {
                level: Level::Info,
                file: self.file.clone(),
                line: None,
                message: "process.env.NAME is env(\"NAME\", fallback): a parameter given with --param NAME=VALUE".into(),
            });
        }
    }

    // ---- statements: expect, test.*, closes ----

    fn statements(&mut self) {
        let sem = self.sem;
        for node in sem.nodes().iter() {
            let AstKind::ExpressionStatement(statement) = node.kind() else {
                continue;
            };
            if self.taken.contains(&statement.span) {
                continue;
            }
            let expression = match statement.expression.get_inner_expression() {
                Expression::AwaitExpression(a) => a.argument.get_inner_expression(),
                e => e,
            };
            let Expression::CallExpression(call) = expression else {
                continue;
            };
            let mut soft = false;
            if let Some(reason) = expect::unsupported(self, call, &mut soft) {
                self.report(
                    Level::Warning,
                    statement.span,
                    format!("{reason}: left as a TODO"),
                );
                self.todo_statement(statement.span, &reason);
                continue;
            }
            if soft {
                self.report(Level::Warning, statement.span, "expect.soft fails like any assertion in bt: a failure ends the flow's iteration (onError decides) where Playwright went on");
            }
            if let Some(path) = self.test_path(&call.callee) {
                self.test_call(statement.span, call, &path);
                continue;
            }
            let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression()
            else {
                continue;
            };
            let fixture = self.fixture(&member.object);
            match (fixture, member.property.name.as_str()) {
                (Some(Fixture::Page | Fixture::Context | Fixture::Browser), "close") => {
                    self.report(Level::Info, statement.span, "close() of the user's own page, context or browser is left out: bt closes them when the user ends");
                    self.remove_statement(statement.span);
                }
                (Some(Fixture::Page), "pause") => {
                    self.report(Level::Info, statement.span, "page.pause() is left out");
                    self.remove_statement(statement.span);
                }
                (_, "screenshot" | "storageState")
                    if call
                        .arguments
                        .iter()
                        .any(|a| self.text(a.span()).contains("path")) =>
                {
                    let reason = if member.property.name == "screenshot" {
                        "screenshot() with a path writes no file in bt: use the bytes it returns (a validation has a screenshot of each failure)".to_owned()
                    } else {
                        "storageState() with a path writes no file in bt: each user signs in in its own flow (or over HTTP with vu.post and vu.cookiesToBrowser())".to_owned()
                    };
                    self.report(
                        Level::Warning,
                        statement.span,
                        format!("{reason}: left as a TODO"),
                    );
                    self.todo_statement(statement.span, &reason);
                }
                _ => {
                    if let Expression::StaticMemberExpression(m) =
                        member.object.get_inner_expression()
                        && m.property.name == "tracing"
                    {
                        self.report(Level::Info, statement.span, "tracing is left out: a validation records every request, with screenshots of failures");
                        self.remove_statement(statement.span);
                    }
                }
            }
        }
        // `test.step` anywhere it is called.
        for node in sem.nodes().iter() {
            let AstKind::CallExpression(call) = node.kind() else {
                continue;
            };
            if self.test_path(&call.callee).as_deref() != Some(&["step"][..]) {
                continue;
            }
            let callee = call.callee.span();
            if self.in_vu(call.span.start) {
                self.edit(callee.start as usize, callee.end as usize, "vu.transaction");
                if let Some(options) = call.arguments.get(2) {
                    let (s, e) = list_cut(
                        self.src,
                        options.span().start as usize,
                        options.span().end as usize,
                    );
                    self.edit(s, e, "");
                }
            } else {
                self.edit(callee.start as usize, callee.end as usize, "__step");
                self.step_helper = true;
                self.report(Level::Warning, call.span, "test.step outside a test (here without the user, vu) just runs its callback: pass vu in and call vu.transaction for a transaction");
            }
        }
    }

    /// `test.skip()`, `test.info()` and the like inside a test.
    fn test_call(&mut self, span: Span, call: &CallExpression<'a>, path: &[&str]) {
        match path {
            ["skip" | "fixme"] if self.in_vu(span.start) => {
                // `test.skip('why')` (a description, no condition) skips the test as it stands.
                let condition = match call.arguments.first().and_then(Argument::as_expression) {
                    Some(c) if !is_description(c) => Some(
                        self.render(c.span())
                            .unwrap_or_else(|_| self.text(c.span()).to_owned()),
                    ),
                    _ => None,
                };
                let text = match condition {
                    Some(c) => format!("if ({c}) vu.stop(\"iteration\");"),
                    None => "vu.stop(\"iteration\");".into(),
                };
                self.report(
                    Level::Info,
                    span,
                    format!(
                        "test.{} in a test ends the iteration: vu.stop(\"iteration\")",
                        path[0]
                    ),
                );
                self.replace_statement(span, text);
            }
            ["slow"] | ["setTimeout"] => {
                self.report(Level::Info, span, format!("test.{}() is left out", path[0]));
                self.remove_statement(span);
            }
            // `test.fail()`, `test.fail(condition, 'why')` or `test.fail('why')`: the test is
            // expected to fail. No test is made here.
            ["fail"] if self.in_vu(span.start) => {
                self.report(Level::Warning, span, "test.fail() in a test expects it to fail; the flow fails as the test does: review whether it belongs in a load test");
                self.remove_statement(span);
            }
            ["step"] => {}
            [] | ["only" | "skip" | "fixme" | "fail" | "describe", ..] => {
                let reason = "a test made in a loop or by other code is not converted: write a flow for it (one flow can take each value from a data file)";
                self.report(Level::Warning, span, format!("{reason}: left as a TODO"));
                self.todo_statement(span, reason);
            }
            _ => {
                let what = format!("test.{}", path.join("."));
                self.report(
                    Level::Warning,
                    span,
                    format!("{what}() is a TODO: it has no counterpart in bt"),
                );
                self.todo_statement(span, &format!("{what}() has no counterpart in bt"));
            }
        }
    }

    /// Playwright's `test` where no conversion took it (`expect` is bt's own, and stays).
    fn left_over(&mut self) {
        let sem = self.sem;
        let mut statements = Vec::new();
        for node in sem.nodes().iter() {
            let AstKind::IdentifierReference(id) = node.kind() else {
                continue;
            };
            let Some(symbol) = self.reference(id) else {
                continue;
            };
            if !self.test.contains(&symbol) {
                continue;
            }
            let pos = id.span.start as usize;
            let covered = |e: &Edit| e.start <= pos && pos < e.end;
            if self.edits.iter().any(covered)
                || self
                    .taken
                    .iter()
                    .any(|s| s.start as usize <= pos && pos < s.end as usize)
            {
                continue;
            }
            if let Some(statement) = self.statement_of(node.id()) {
                statements.push(statement);
            }
        }
        statements.sort_by_key(|s| (s.start, std::cmp::Reverse(s.end)));
        let mut last_end = 0;
        for statement in statements {
            if statement.start < last_end {
                continue;
            }
            last_end = statement.end;
            let reason = "Playwright's test is used here in a way the conversion does not know (tests made in a loop, test.info(), ...): rewrite it as flows";
            self.report(
                Level::Warning,
                statement,
                format!("{reason}: left as a TODO"),
            );
            self.todo_statement(statement, reason);
        }
    }

    // ---- flows ----

    fn flows(
        &mut self,
        items: &[Item<'a>],
        taken: &mut BTreeSet<String>,
        names: &mut BTreeSet<String>,
        base_url: Option<&str>,
    ) -> Result<Vec<(Flow, String)>, Vec<String>> {
        let mut out = Vec::new();
        let scope = Scope::new();
        self.walk(items, &scope, &mut out, taken, names, base_url)
            .map_err(|e| vec![e])?;
        Ok(out)
    }

    fn walk(
        &mut self,
        items: &[Item<'a>],
        outer: &Scope<'a>,
        out: &mut Vec<(Flow, String)>,
        taken: &mut BTreeSet<String>,
        names: &mut BTreeSet<String>,
        base_url: Option<&str>,
    ) -> Result<(), String> {
        let mut scope = outer.clone();
        for item in items {
            match item {
                Item::Hook { kind, func } => match kind {
                    HookKind::BeforeEach => scope.before_each.push(*func),
                    HookKind::AfterEach => scope.after_each.insert(0, *func),
                    HookKind::BeforeAll => scope.before_all.push(*func),
                    HookKind::AfterAll => scope.after_all.insert(0, *func),
                },
                Item::Use(settings) => scope.settings.merge(settings),
                _ => {}
            }
        }
        // Focus as Playwright has it: where items of a block are `.only`, only those are focused;
        // otherwise each item is as focused as the block.
        let focusing = items.iter().any(|i| {
            matches!(
                i,
                Item::Test { only: true, .. } | Item::Describe { only: true, .. }
            )
        });
        for item in items {
            match item {
                Item::Describe {
                    title,
                    items,
                    run,
                    only,
                } => {
                    let mut inner = scope.clone();
                    inner.focused = if focusing { *only } else { scope.focused };
                    if let Some(title) = title {
                        inner.titles.push(title.text.clone());
                        inner.literal_titles.push(title.literal.clone());
                    }
                    inner.run &= *run;
                    // Hooks of the inner scope come after the outer ones (and afterEach before).
                    inner.before_each = scope.before_each.clone();
                    inner.after_each = scope.after_each.clone();
                    self.walk(items, &inner, out, taken, names, base_url)?;
                }
                Item::Test {
                    title,
                    func,
                    run,
                    only,
                } => {
                    let mut flow = self.flow(
                        &scope,
                        title,
                        *func,
                        scope.run && *run,
                        taken,
                        names,
                        base_url,
                    )?;
                    flow.0.focused = if focusing { *only } else { scope.focused };
                    out.push(flow);
                }
                _ => {}
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn flow(
        &mut self,
        scope: &Scope<'a>,
        title: &Title,
        func: Func<'a>,
        run: bool,
        taken: &mut BTreeSet<String>,
        names: &mut BTreeSet<String>,
        base_url: Option<&str>,
    ) -> Result<(Flow, String), String> {
        // The name, as Playwright's reporters write a title path.
        let mut literal: Option<Vec<String>> = Some(Vec::new());
        for t in scope.literal_titles.iter().chain([&title.literal]) {
            match (t, literal.as_mut()) {
                (Some(t), Some(parts)) => parts.push(t.clone()),
                _ => literal = None,
            }
        }
        let (name, name_text) = match literal {
            Some(parts) => {
                let mut name = parts.join(" › ");
                if names.contains(&name) {
                    let base = name.clone();
                    name = (2..)
                        .map(|n| format!("{base} ({n})"))
                        .find(|n| !names.contains(n))
                        .unwrap();
                }
                names.insert(name.clone());
                (name.clone(), quote(&name))
            }
            None => {
                let parts: Vec<&str> = scope
                    .titles
                    .iter()
                    .map(String::as_str)
                    .chain([title.text.as_str()])
                    .collect();
                let text = if parts.len() == 1 {
                    parts[0].to_owned()
                } else {
                    format!("[{}].join(\" › \")", parts.join(", "))
                };
                (parts.join(" › "), text)
            }
        };
        let base = title.literal.clone().unwrap_or_else(|| "test".into());
        let export = bt_codegen::identifier(&base, taken);
        taken.insert(export.clone());
        // The body: fixtures, beforeEach hooks, the test, afterEach hooks.
        let mut fixtures: Vec<(String, String)> = Vec::new();
        let mut parts = Vec::new();
        for hook in &scope.before_each {
            self.fixtures_of(*hook, &mut fixtures, base_url);
            parts.push(self.hook_body(*hook)?);
        }
        self.fixtures_of(func, &mut fixtures, base_url);
        parts.push(self.body(func, 2)?);
        for hook in &scope.after_each {
            self.fixtures_of(*hook, &mut fixtures, base_url);
            parts.push(self.hook_body(*hook)?);
        }
        let mut body = String::new();
        for (_, line) in &fixtures {
            body.push_str("  ");
            body.push_str(line);
            body.push('\n');
        }
        for part in parts.iter().filter(|p| !p.trim().is_empty()) {
            body.push_str(part);
            body.push('\n');
        }
        // The options: name, overrides, setup and teardown.
        let mut options = vec![format!("  name: {name_text},")];
        if let Some(browser) = scope.settings.browser_text(2, true) {
            options.push(format!("  overrides: {{\n    browser: {browser},\n  }},"));
        }
        for (key, hooks) in [("setup", &scope.before_all), ("teardown", &scope.after_all)] {
            if hooks.is_empty() {
                continue;
            }
            let mut fixtures = Vec::new();
            let mut parts = Vec::new();
            for hook in hooks.iter() {
                self.fixtures_of(*hook, &mut fixtures, base_url);
                parts.push(self.hook_body(*hook)?);
            }
            let mut text = format!("  {key}: async (vu) => {{\n");
            for (_, line) in &fixtures {
                text.push_str(&format!("    {line}\n"));
            }
            for part in parts {
                text.push_str(&text::reindent(&part, 4));
                text.push('\n');
            }
            text.push_str("  },");
            options.push(text);
        }
        let source = format!(
            "export const {export} = flow({{\n{}\n}}, async (vu) => {{\n{}}});\n",
            options.join("\n"),
            body
        );
        Ok((
            Flow {
                export,
                name,
                run,
                focused: false,
            },
            source,
        ))
    }

    /// The fixtures a test or hook takes, declared from the user once each.
    fn fixtures_of(
        &mut self,
        func: Func<'a>,
        out: &mut Vec<(String, String)>,
        base_url: Option<&str>,
    ) {
        let Some(first) = func.params.items.first() else {
            return;
        };
        if let Some(second) = func.params.items.get(1)
            && let Some(binding) = second.pattern.get_binding_identifier()
            && let Some(symbol) = binding.symbol_id.get()
            && self
                .sem
                .scoping()
                .get_resolved_references(symbol)
                .next()
                .is_some()
        {
            let name = binding.name.to_string();
            self.report(
                Level::Warning,
                second.span,
                format!("{name} (TestInfo) has no counterpart in bt: what uses it needs a rewrite"),
            );
            if !out.iter().any(|(n, _)| *n == name) {
                out.push((
                    name.clone(),
                    format!("const {name}: any = {{}}; // TODO(bt import): TestInfo has no counterpart in bt"),
                ));
            }
        }
        let BindingPattern::ObjectPattern(pattern) = &first.pattern else {
            if !matches!(first.pattern, BindingPattern::BindingIdentifier(_))
                || func.params.items.len() > 1
            {
                self.report(Level::Warning, first.span, "the test's fixtures are not destructured: declare the ones it uses from vu (vu.page(), vu.browserContext())");
            }
            return;
        };
        for property in &pattern.properties {
            let key = property
                .key
                .static_name()
                .and_then(|k| k.as_str().map(str::to_owned))
                .unwrap_or_default();
            let Some(binding) = property.value.get_binding_identifier() else {
                self.report(
                    Level::Warning,
                    property.span,
                    format!(
                        "the fixture {key} is destructured further: declare it from vu yourself"
                    ),
                );
                continue;
            };
            let local = binding.name.to_string();
            if out.iter().any(|(n, _)| *n == local) {
                if let Some(symbol) = binding.symbol_id.get()
                    && let Some(fixture) = fixture_of(&key)
                {
                    self.fixtures.insert(symbol, fixture);
                }
                continue;
            }
            // A client or context whose every use is converted needs no declaration.
            if matches!(key.as_str(), "request" | "context")
                && let Some(symbol) = binding.symbol_id.get()
                && self.sem.scoping().get_resolved_references(symbol).all(|r| {
                    let pos = self.sem.nodes().kind(r.node_id()).span().start as usize;
                    self.edits.iter().any(|e| e.start <= pos && pos < e.end)
                })
            {
                if let Some(fixture) = fixture_of(&key) {
                    self.fixtures.insert(symbol, fixture);
                }
                continue;
            }
            let line = match key.as_str() {
                "page" => format!("const {local} = await vu.page();"),
                "context" => format!("const {local} = await vu.browserContext();"),
                "browser" => format!("const {local} = await vu.browser();"),
                "request" => format!("const {local} = (await vu.browserContext()).request;"),
                "baseURL" => match base_url {
                    Some(url) => format!("const {local} = {url};"),
                    None => format!(
                        "const {local}: string = \"\"; // TODO(bt import): the baseURL of the Playwright configuration"
                    ),
                },
                "browserName" => format!("const {local} = \"chromium\";"),
                other => {
                    self.report(
                        Level::Warning,
                        property.span,
                        format!("the fixture {other} has no counterpart in bt: set up what it gives at the TODO"),
                    );
                    format!(
                        "const {local}: any = undefined; // TODO(bt import): the fixture {other} (test.extend) has no counterpart in bt"
                    )
                }
            };
            if let Some(symbol) = binding.symbol_id.get()
                && let Some(fixture) = fixture_of(&key)
            {
                self.fixtures.insert(symbol, fixture);
            }
            out.push((local, line));
        }
    }

    /// The code of a test, re-indented to `indent`.
    fn body(&self, func: Func<'a>, indent: usize) -> Result<String, String> {
        if let Some(block) = func.block {
            let inner = Span::new(block.span.start + 1, block.span.end - 1);
            let code = self.render(inner)?;
            return Ok(text::reindent(text::trim_lines(&code), indent));
        }
        let expression = func.expression.expect("an arrow has a body");
        let code = self.render(expression.span())?;
        Ok(format!("{}await {};", " ".repeat(indent), code.trim()))
    }

    /// A hook's code inside a flow: in a block of its own when it declares names, which would
    /// otherwise meet the test's.
    fn hook_body(&self, func: Func<'a>) -> Result<String, String> {
        let declares = func.block.is_some_and(|b| {
            b.statements.iter().any(|s| {
                matches!(
                    s,
                    Statement::VariableDeclaration(_)
                        | Statement::FunctionDeclaration(_)
                        | Statement::ClassDeclaration(_)
                )
            })
        });
        if declares {
            Ok(format!("  {{\n{}\n  }}", self.body(func, 4)?))
        } else {
            self.body(func, 2)
        }
    }

    // ---- the module ----

    fn assemble(mut self, flows: Vec<(Flow, String)>) -> Result<Output, Vec<String>> {
        let mut out = String::new();
        let header = if flows.is_empty() {
            "// Converted from a Playwright module by `bt import-playwright`. Places to review are marked \"(bt import)\".\n"
        } else {
            "// Converted from a Playwright test by `bt import-playwright`. Places to review are marked \"(bt import)\".\n"
        };
        out.push_str(header);
        // Everything outside the tests, in its place; the code of describes at the top.
        let mut kept = String::new();
        let mut cursor = 0usize;
        let mut hoisted = Vec::new();
        let others = std::mem::take(&mut self.others);
        for (span, nested) in &others {
            if *nested {
                let text = self.render(*span).map_err(|e| vec![e])?;
                hoisted.push(text::reindent(&text, 0));
                continue;
            }
            // Top-level code keeps the comments and blank lines in front of it, and its line.
            let start = self.leading(span.start as usize, cursor);
            let end = line_end(self.src, span.end as usize);
            let text = text::render(self.src, start, end, &self.edits).map_err(|e| vec![e])?;
            kept.push_str(&text);
            if !kept.ends_with('\n') {
                kept.push('\n');
            }
            cursor = end;
        }
        let mut imports: Vec<&str> = Vec::new();
        if !flows.is_empty() {
            imports.push("flow");
        }
        imports.extend(self.expect_names.iter().map(String::as_str));
        let all = format!(
            "{kept}{}{}",
            hoisted.join("\n"),
            flows.iter().map(|(_, s)| s.as_str()).collect::<String>()
        );
        if all.contains("env(\"") {
            imports.push("env");
        }
        if !imports.is_empty() {
            out.push_str(&format!(
                "import {{ {} }} from \"breaktest\";\n",
                imports.join(", ")
            ));
        }
        if !self.types.is_empty() || all.contains("Playwright.") {
            out.push_str("import type { Playwright } from \"breaktest\";\n");
        }
        for t in &self.types {
            match t.split_once(" = ") {
                Some((local, target)) => out.push_str(&format!("type {local} = {target};\n")),
                None => out.push_str(&format!("type {t} = Playwright.{t};\n")),
            }
        }
        if !self.expect_names.is_empty() {
            self.findings.push(Finding {
                level: Level::Info,
                file: self.file.clone(),
                line: None,
                message: "expect is bt's (import { expect } from \"breaktest\"): Playwright's assertions, which the browser retries until they hold, as in Playwright".into(),
            });
        }
        if !self.types.is_empty() {
            self.findings.push(Finding {
                level: Level::Info,
                file: self.file.clone(),
                line: None,
                message: "Playwright's types (Page, Locator, ...) are bt's: `Playwright.<Type>` from \"breaktest\"".into(),
            });
        }
        out.push('\n');
        out.push_str(&kept);
        if !hoisted.is_empty() {
            out.push('\n');
            out.push_str(&hoisted.join("\n"));
            out.push('\n');
        }
        if self.step_helper {
            out.push_str("\n/** `test.step` outside a test: runs the step, without a transaction (no user here). */\nasync function __step<T>(_name: string, body: () => T | Promise<T>): Promise<T> {\n  return body();\n}\n");
        }
        for (_, source) in &flows {
            out.push('\n');
            out.push_str(source);
        }
        let source = text::tidy(&out.replace(VERBATIM, ""));
        if !flows.is_empty() {
            self.findings.push(Finding {
                level: Level::Info,
                file: self.file.clone(),
                line: None,
                message: "Page, locator, frame, keyboard and mouse calls are Playwright's and pass through unchanged".into(),
            });
        }
        let mut findings = self.findings;
        findings.sort();
        findings.dedup();
        Ok(Output {
            source,
            flows: flows.into_iter().map(|(f, _)| f).collect(),
            findings,
            imports: self.imports,
        })
    }

    /// Where the comments and blank lines in front of a statement start, after `floor`.
    fn leading(&self, start: usize, floor: usize) -> usize {
        let mut at = self.src[..start].rfind('\n').map_or(0, |i| i + 1);
        if at < floor {
            return start;
        }
        while at > floor {
            let previous = self.src[..at - 1].rfind('\n').map_or(0, |i| i + 1);
            if previous < floor {
                break;
            }
            let line = self.src[previous..at - 1].trim();
            if line.is_empty()
                || line.starts_with("//")
                || line.starts_with("/*")
                || line.starts_with('*')
            {
                at = previous;
            } else {
                break;
            }
        }
        at
    }
}

/// The end of a statement's line, after its newline, when nothing but a `;` follows it there.
fn line_end(src: &str, end: usize) -> usize {
    let rest = &src[end..];
    let line = rest.find('\n').unwrap_or(rest.len());
    if rest[..line]
        .trim()
        .trim_start_matches(';')
        .trim()
        .is_empty()
    {
        (end + line + 1).min(src.len())
    } else {
        end
    }
}

#[derive(Clone, Default)]
struct Scope<'a> {
    titles: Vec<String>,
    literal_titles: Vec<Option<String>>,
    before_each: Vec<Func<'a>>,
    after_each: Vec<Func<'a>>,
    before_all: Vec<Func<'a>>,
    after_all: Vec<Func<'a>>,
    settings: Settings,
    run: bool,
    /// Inside a focused (`.only`) block.
    focused: bool,
}

impl Scope<'_> {
    fn new() -> Self {
        Scope {
            run: true,
            ..Default::default()
        }
    }
}

fn fixture_of(key: &str) -> Option<Fixture> {
    Some(match key {
        "page" => Fixture::Page,
        "context" => Fixture::Context,
        "browser" => Fixture::Browser,
        "request" => Fixture::Request,
        "baseURL" => Fixture::BaseUrl,
        "browserName" => Fixture::BrowserName,
        _ => return None,
    })
}

/// Names Playwright exports as types.
fn is_type_name(name: &str) -> bool {
    matches!(
        name,
        "Page"
            | "Locator"
            | "BrowserContext"
            | "Browser"
            | "Frame"
            | "FrameLocator"
            | "ElementHandle"
            | "JSHandle"
            | "APIRequestContext"
            | "APIResponse"
            | "Response"
            | "Request"
            | "Route"
            | "Download"
            | "Dialog"
            | "Keyboard"
            | "Mouse"
            | "Cookie"
            | "BrowserContextOptions"
            | "ConsoleMessage"
            | "FileChooser"
            | "Worker"
            | "WebSocket"
    )
}

/// The range that removes `start..end` from a comma-separated list, with its comma.
fn list_cut(src: &str, start: usize, end: usize) -> (usize, usize) {
    let after = &src[end..];
    let trimmed = after.trim_start();
    if let Some(rest) = trimmed.strip_prefix(',') {
        let skip = after.len() - rest.len();
        let rest_ws = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        return (start, end + skip + rest_ws);
    }
    let before = &src[..start];
    let trimmed = before.trim_end();
    if trimmed.ends_with(',') {
        return (trimmed.len() - 1, end);
    }
    (start, end)
}

/// A text with no expression in it: the description of `test.skip('why')` and its relatives,
/// as opposed to a condition.
fn is_description(e: &Expression) -> bool {
    match e {
        Expression::StringLiteral(_) => true,
        Expression::TemplateLiteral(t) => t.expressions.is_empty(),
        _ => false,
    }
}

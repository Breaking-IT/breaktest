//! Conservative k6 source converter. It does not execute k6 and diagnoses unsupported APIs.
//! Scripts that import `k6/browser` are converted by [`browser`] into bt browser flows.
pub mod browser;
mod headers;
mod options;
mod requests;
mod workloads;
use oxc_allocator::Allocator;
use oxc_ast::{
    AstKind,
    ast::{ExportDefaultDeclarationKind, Statement},
};
use oxc_ast_visit::Visit;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use std::collections::{HashMap, HashSet};

#[derive(Debug)]
pub struct Converted {
    pub source: String,
    /// Separate entry point for a project import. `source` is then the flow module.
    pub config: Option<String>,
    /// What to review, one line each: the report's findings as text.
    pub notes: Vec<String>,
    /// The import report of a browser script: per construct, converted with a note, not
    /// converted (a `TODO(bt import)` in the output) or changed in behaviour. Empty for a
    /// protocol script, whose notes say what to review.
    pub report: Vec<browser::Finding>,
    /// Type annotations the conversion added for TypeScript (browser scripts).
    pub annotations: usize,
}
/// Write a configuration and its sibling flows/<script>.ts without replacing either.
pub fn convert_file(
    script: &std::path::Path,
    out: &std::path::Path,
) -> Result<(std::path::PathBuf, Converted), String> {
    convert_file_with_traces(script, out, crate::Traceparent::default)
}

pub fn convert_file_with_traces(
    script: &std::path::Path,
    out: &std::path::Path,
    ask: crate::TracePrompt,
) -> Result<(std::path::PathBuf, Converted), String> {
    let source =
        std::fs::read_to_string(script).map_err(|e| format!("{}: {e}", script.display()))?;
    let entry = if out.extension().is_some_and(|e| e == "ts") {
        out.to_owned()
    } else {
        out.join(bt_plan::typescript::MANIFEST)
    };
    let folder = entry
        .parent()
        .unwrap_or(std::path::Path::new("."))
        .join("flows");
    if folder.is_symlink() {
        return Err(format!("{} is a symbolic link", folder.display()));
    }
    let stem = crate::har_project::flow_id_from(
        script
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("script"),
    );
    let taken = source
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$')
        .map(str::to_owned)
        .collect();
    let export = bt_codegen::identifier("convertedFlow", &taken);
    let mut converted =
        convert_script(&source, &export, None, Some(&stem)).map_err(|e| e.join("\n"))?;
    crate::traces::apply(&mut converted.source, &Default::default(), ask)?;
    let config = converted.config.as_ref().expect("project entry");
    crate::har_project::write_all(&[
        (
            folder.join(format!("{stem}.ts")),
            converted.source.as_bytes().to_vec(),
        ),
        (entry.clone(), config.as_bytes().to_vec()),
    ])
    .map_err(|e| e.to_string())?;
    Ok((entry, converted))
}

#[derive(Clone)]
struct Function {
    start: usize,
    params: usize,
    end: usize,
    name: Option<String>,
    asynchronous: bool,
    main: bool,
}
struct Scan<'s> {
    source: &'s str,
    functions: Vec<Function>,
    stack: Vec<usize>,
    calls: Vec<(usize, usize, String, Vec<(usize, usize)>, Option<usize>)>,
    env: Vec<(usize, usize, &'static str)>,
    main: Option<(usize, usize)>,
    edits: Vec<(usize, usize, String)>,
    errors: Vec<String>,
    imports: Vec<(usize, usize)>,
    module_bindings: HashSet<String>,
    /// The `k6/metrics` classes the script imports.
    metric_classes: Vec<(String, browser::Metric)>,
    /// Module-level bindings of a custom metric (`const t = new Trend(...)`).
    metric_holders: HashSet<String>,
}
impl<'a> Visit<'a> for Scan<'_> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        match kind {
            AstKind::Function(f) => {
                let id = self.functions.len();
                self.functions.push(Function {
                    start: f.span.start as usize,
                    params: f.params.span.start as usize,
                    end: f.span.end as usize,
                    name: f.id.as_ref().map(|id| id.name.to_string()),
                    asynchronous: f.r#async,
                    main: self.main.is_some_and(|(s, e)| {
                        s == f.span.start as usize && e == f.span.end as usize
                    }),
                });
                self.stack.push(id);
            }
            AstKind::ArrowFunctionExpression(f) => {
                let id = self.functions.len();
                self.functions.push(Function {
                    start: f.span.start as usize,
                    params: f.params.span.start as usize,
                    end: f.span.end as usize,
                    name: None,
                    asynchronous: f.r#async,
                    main: false,
                });
                self.stack.push(id);
            }
            AstKind::CallExpression(c) => {
                let span = c.callee.span();
                let args = c
                    .arguments
                    .iter()
                    .map(|a| {
                        let s = a.span();
                        (s.start as usize, s.end as usize)
                    })
                    .collect();
                self.calls.push((
                    c.span.start as usize,
                    c.span.end as usize,
                    self.source[span.start as usize..span.end as usize].to_string(),
                    args,
                    self.stack.last().copied(),
                ));
            }
            AstKind::BindingIdentifier(id) => {
                if ["http", "group", "sleep", "check"].contains(&id.name.as_str())
                    && !self
                        .imports
                        .iter()
                        .any(|(s, e)| *s <= id.span.start as usize && *e >= id.span.end as usize)
                {
                    self.errors.push(format!(
                        "Shadowed k6 binding {} requires manual conversion",
                        id.name
                    ));
                }
            }
            AstKind::AssignmentExpression(a) => {
                let span = a.left.span();
                let target = &self.source[span.start as usize..span.end as usize];
                let root = target.split(['.', '[']).next().unwrap_or(target);
                if self.module_bindings.contains(root) {
                    self.errors.push(format!(
                        "Mutable module state {root} must move to vu.state before conversion"
                    ));
                }
            }
            AstKind::UpdateExpression(a) => {
                let span = a.argument.span();
                let target = &self.source[span.start as usize..span.end as usize];
                let root = target.split(['.', '[']).next().unwrap_or(target);
                if self.module_bindings.contains(root) {
                    self.errors.push(format!(
                        "Mutable module state {root} must move to vu.state before conversion"
                    ));
                }
            }
            AstKind::IdentifierReference(id) => match id.name.as_str() {
                "__ENV" => self
                    .env
                    .push((id.span.start as usize, id.span.end as usize, "__env")),
                // k6's VU number and its iteration count stay across iterations, as a bt
                // slot's do across the new user of each iteration.
                "__VU" => self
                    .env
                    .push((id.span.start as usize, id.span.end as usize, "vu.slot")),
                "__ITER" => self.env.push((
                    id.span.start as usize,
                    id.span.end as usize,
                    "vu.slotIteration",
                )),
                _ => {}
            },
            _ => {}
        }
    }
    fn leave_node(&mut self, kind: AstKind<'a>) {
        if matches!(
            kind,
            AstKind::Function(_) | AstKind::ArrowFunctionExpression(_)
        ) {
            self.stack.pop();
        }
    }
}
pub fn convert(source: &str) -> Result<Converted, Vec<String>> {
    convert_script(source, "convertedFlow", None, None)
}

/// Emit a flow module and its scenario workloads for an existing Studio project.
pub fn convert_module(source: &str, export: &str) -> Result<Converted, Vec<String>> {
    convert_module_with_traces(source, export, crate::Traceparent::default)
}

pub fn convert_module_with_traces(
    source: &str,
    export: &str,
    ask: crate::TracePrompt,
) -> Result<Converted, Vec<String>> {
    let mut converted = convert_script(source, export, Some(export), None)?;
    crate::traces::apply(&mut converted.source, &Default::default(), ask).map_err(|e| vec![e])?;
    Ok(converted)
}

/// A flow and a standalone configuration to merge into an open Studio project.
pub fn convert_project(source: &str, export: &str) -> Result<Converted, Vec<String>> {
    convert_project_with_traces(source, export, crate::Traceparent::default)
}

pub fn convert_project_with_traces(
    source: &str,
    export: &str,
    ask: crate::TracePrompt,
) -> Result<Converted, Vec<String>> {
    let mut converted = convert_script(source, export, Some(export), Some(export))?;
    crate::traces::apply(&mut converted.source, &Default::default(), ask).map_err(|e| vec![e])?;
    Ok(converted)
}

fn convert_script(
    source: &str,
    export: &str,
    module_name: Option<&str>,
    separate: Option<&str>,
) -> Result<Converted, Vec<String>> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::mjs()).parse();
    if !parsed.diagnostics.is_empty() {
        return Err(parsed.diagnostics.iter().map(ToString::to_string).collect());
    }
    if browser::is_browser_script(&parsed.program) {
        return browser::convert(source, export, module_name, separate);
    }
    let program = allocator.alloc(parsed.program);
    let semantics = oxc_semantic::SemanticBuilder::new()
        .with_build_nodes(true)
        .build(program)
        .semantic;
    let headers = headers::Headers::collect(&semantics);
    let mut scan = Scan {
        source,
        functions: vec![],
        stack: vec![],
        calls: vec![],
        env: vec![],
        main: None,
        edits: vec![],
        errors: vec![],
        imports: vec![],
        module_bindings: HashSet::new(),
        metric_classes: vec![],
        metric_holders: HashSet::new(),
    };
    let scopes = semantics.scoping();
    let mut native = if scopes.get_root_binding("options".into()).is_none() {
        workloads::native(&options::Lit::Obj(vec![]), export)
    } else {
        None
    };
    for statement in &program.body {
        match statement {
            Statement::ImportDeclaration(import) => {
                scan.imports
                    .push((import.span.start as usize, import.span.end as usize));
                let written = &source[import.span.start as usize..import.span.end as usize];
                if written.contains(" as ") || written.contains("* as") {
                    scan.errors
                        .push("Aliased k6 imports require manual conversion".into());
                }
                let module = import.source.value.as_str().unwrap_or_default();
                if module == "k6/http" && !written.contains("import http ") {
                    scan.errors
                        .push("HTTP import must use the name http".into());
                }
                if module == "k6" {
                    let names = written.split('{').nth(1).and_then(|s| s.split('}').next());
                    if names.is_none()
                        || names.is_some_and(|names| {
                            names
                                .split(',')
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .any(|name| !["group", "sleep", "check"].contains(&name))
                        })
                    {
                        scan.errors.push("Only group, sleep and check imports are recognized from k6; other APIs require manual conversion".into());
                    }
                }
                if module == "k6/metrics" {
                    let names = written.split('{').nth(1).and_then(|s| s.split('}').next());
                    for name in names
                        .unwrap_or_default()
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        match browser::Metric::of(name) {
                            Some(metric) => scan.metric_classes.push((name.into(), metric)),
                            None => scan.errors.push(format!("{name} from k6/metrics is not recognized; only Trend, Counter, Rate and Gauge are")),
                        }
                    }
                    if names.is_none() {
                        scan.errors.push(
                            "Import k6/metrics classes by name: import { Trend } from 'k6/metrics'"
                                .into(),
                        );
                    }
                }
                if !["k6", "k6/http", "k6/metrics"].contains(&module) {
                    scan.errors.push(format!(
                        "Unsupported k6 import {module}; convert it manually"
                    ));
                }
                scan.edits.push((
                    import.span.start as usize,
                    import.span.end as usize,
                    String::new(),
                ));
            }
            Statement::ExportDefaultDeclaration(default) => {
                if !matches!(
                    default.declaration,
                    ExportDefaultDeclarationKind::FunctionDeclaration(_)
                ) {
                    scan.errors
                        .push("Default export must be a function declaration".into());
                }
                if let ExportDefaultDeclarationKind::FunctionDeclaration(function) =
                    &default.declaration
                    && let Some(body) = &function.body
                {
                    // k6 keeps each VU's identity and iteration counter but resets its cookie jar.
                    let start = body.span.start as usize + 1;
                    let indent = source[start..]
                        .lines()
                        .skip(1)
                        .find(|line| !line.trim().is_empty())
                        .map(|line| &line[..line.len() - line.trim_start().len()])
                        .filter(|s| !s.is_empty())
                        .unwrap_or("  ");
                    scan.edits
                        .push((start, start, format!("\n{indent}vu.cookies.clear();\n")));
                }
                let span = default.declaration.span();
                scan.main = Some((span.start as usize, span.end as usize));
                scan.edits.push((
                    default.span.start as usize,
                    span.start as usize,
                    format!(
                        "export const {export} = flow({{\n  name: {},\n  onError: 'continue',\n  newUserEachIteration: false,\n}}, ",
                        bt_plan::ts_syntax::quote(module_name.unwrap_or("Imported k6"))
                    ),
                ));
                scan.edits
                    .push((span.end as usize, span.end as usize, ");".into()));
            }
            Statement::ExportDeclaration(declaration) => {
                let span = declaration.declaration.span();
                let mut end = span.start;
                match &declaration.declaration {
                    oxc_ast::ast::Declaration::FunctionDeclaration(f)
                        if f.id.as_ref().is_some_and(|id| id.name == "handleSummary") =>
                    {
                        end = declaration.span.end;
                    }
                    oxc_ast::ast::Declaration::VariableDeclaration(v)
                        if v.declarations
                            .first()
                            .and_then(|d| d.id.get_binding_identifier())
                            .is_some_and(|id| id.name == "options") =>
                    {
                        // Only remove an options binding if the flow never reads or mutates it.
                        if let [decl] = v.declarations.as_slice()
                            && let Some(id) = decl.id.get_binding_identifier()
                            && let Some(init) = &decl.init
                            && scopes
                                .get_resolved_references(id.symbol_id.get().unwrap())
                                .next()
                                .is_none()
                        {
                            let literal = options::Lit::read(init);
                            if literal.is_literal() {
                                literal.validate_shared()?;
                            }
                            native = workloads::native(&literal, export);
                            if native.is_some() {
                                end = declaration.span.end;
                            }
                        }
                    }
                    _ => scan
                        .errors
                        .push("Exported helpers or module state require manual conversion".into()),
                }
                scan.edits
                    .push((declaration.span.start as usize, end as usize, String::new()));
            }
            Statement::VariableDeclaration(declaration) => {
                for d in &declaration.declarations {
                    if let Some(oxc_ast::ast::Expression::NewExpression(new)) = &d.init
                        && let oxc_ast::ast::Expression::Identifier(class) = &new.callee
                        && scan
                            .metric_classes
                            .iter()
                            .any(|(name, _)| class.name == name.as_str())
                        && let Some(id) = d.id.get_binding_identifier()
                    {
                        scan.metric_holders.insert(id.name.to_string());
                    }
                    if d.init.as_ref().is_some_and(|value| {
                        matches!(
                            value,
                            oxc_ast::ast::Expression::ObjectExpression(_)
                                | oxc_ast::ast::Expression::ArrayExpression(_)
                        )
                    }) && !d
                        .id
                        .get_binding_identifier()
                        .and_then(|id| id.symbol_id.get())
                        .is_some_and(|id| headers.constants.contains(&id))
                    {
                        let span = d.id.span();
                        let name = &source[span.start as usize..span.end as usize];
                        scan.errors.push(format!(
                            "Mutable module state `{name}` needs per-user storage in vu.state"
                        ));
                    }
                    let span = d.id.span();
                    let name = &source[span.start as usize..span.end as usize];
                    if name
                        .chars()
                        .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
                    {
                        scan.module_bindings.insert(name.into());
                    } else {
                        scan.errors
                            .push("Module destructuring requires manual state review".into());
                    }
                }
            }
            _ => {}
        }
    }
    if scan.main.is_none() {
        scan.errors.push("Missing default flow function".into());
    }
    scan.visit_program(program);
    // `trend.add(value, tags)` records a sample of the user: `trend.add(vu, value, tags)`.
    let holders = scan.metric_holders.clone();
    let metric_add = |name: &str| {
        name.strip_suffix(".add")
            .is_some_and(|holder| holders.contains(holder))
    };
    for (_, _, callee, _, _) in &scan.calls {
        let root = callee.split(['.', '[']).next().unwrap_or(callee);
        if scan.module_bindings.contains(root) && callee != root && !metric_add(callee) {
            scan.errors.push(format!(
                "Method access on module state {root} requires manual mutation review"
            ));
        }
    }
    let helpers: HashMap<_, _> = scan
        .functions
        .iter()
        .enumerate()
        .filter_map(|(i, f)| {
            f.name
                .clone()
                .filter(|n| n != "handleSummary")
                .map(|n| (n, i))
        })
        .collect();
    let mut asynchronous: HashSet<usize> = HashSet::new();
    let io = |name: &str| {
        name.starts_with("http.") || matches!(name, "sleep" | "group") || metric_add(name)
    };
    for (_, _, callee, _, owner) in &scan.calls {
        if io(callee) {
            if let Some(owner) = owner {
                asynchronous.insert(*owner);
            } else {
                scan.errors
                    .push("k6 HTTP/sleep/group at module scope is unsupported".into());
            }
        }
    }
    loop {
        let mut changed = false;
        for (_, _, callee, _, owner) in &scan.calls {
            if let Some(target) = helpers.get(callee)
                && asynchronous.contains(target)
                && let Some(owner) = owner
            {
                changed |= asynchronous.insert(*owner);
            }
        }
        if !changed {
            break;
        }
    }
    for (index, function) in scan.functions.iter().enumerate() {
        if function.main || asynchronous.contains(&index) {
            if !function.asynchronous {
                scan.edits
                    .push((function.start, function.start, "async ".into()));
            }
            if function.main || function.name.is_some() {
                let at = function.params + 1;
                let empty = source[at..].trim_start().starts_with(')');
                scan.edits
                    .push((at, at, if empty { "vu".into() } else { "vu, ".into() }));
            }
        }
    }
    for (start, end, callee, args, owner) in &scan.calls {
        if scan.edits.iter().any(|(s, e, _)| s < start && e >= end) {
            continue;
        }
        let async_call = io(callee)
            || helpers
                .get(callee)
                .is_some_and(|id| asynchronous.contains(id));
        if !async_call {
            continue;
        }
        if owner.is_none() {
            continue;
        }
        let callee_end = *start + callee.len();
        if metric_add(callee) {
            scan.edits.push((
                callee_end + 1,
                callee_end + 1,
                if args.is_empty() {
                    "vu".into()
                } else {
                    "vu, ".into()
                },
            ));
        } else if let Some(method) = callee.strip_prefix("http.") {
            let method = if method == "del" { "delete" } else { method };
            if method == "batch" {
                scan.edits
                    .push((*start, callee_end, "await __batch".into()));
                scan.edits
                    .push((callee_end + 1, callee_end + 1, "vu, ".into()));
            } else if ["get", "head", "delete", "options", "post", "put", "patch"].contains(&method)
            {
                scan.edits
                    .push((*start, callee_end, "await __request".into()));
                scan.edits.push((
                    callee_end + 1,
                    callee_end + 1,
                    format!(
                        "vu, {}, ",
                        serde_json::to_string(&method.to_uppercase()).unwrap()
                    ),
                ));
            } else {
                scan.errors.push(format!("Unsupported HTTP API {callee}"));
            }
        } else if callee == "sleep" {
            if let [(a, b)] = args.as_slice()
                && let Ok(seconds) = source[*a..*b].parse::<f64>()
                && (seconds * 1000.0).is_finite()
            {
                scan.edits.push((
                    *start,
                    *end,
                    format!(r#"await vu.sleep("{}ms")"#, seconds * 1000.0),
                ));
                continue;
            }
            if let [(a, b)] = args.as_slice()
                && !source[*a..*b].starts_with("...")
            {
                scan.edits
                    .push((*start, *a, "await vu.sleep(`${Number(".into()));
                scan.edits.push((*b, *end, ") * 1000}ms`)".into()));
                continue;
            }
            scan.edits
                .push((*start, callee_end, "await __sleep".into()));
            scan.edits
                .push((callee_end + 1, callee_end + 1, "vu, ".into()));
        } else if callee == "group" {
            scan.edits
                .push((*start, callee_end, "await vu.transaction".into()));
            if let Some((a, b)) = args.get(1) {
                if let Some((index, _)) = scan
                    .functions
                    .iter()
                    .enumerate()
                    .find(|(_, f)| f.start == *a && f.end == *b)
                {
                    if !asynchronous.contains(&index) && !scan.functions[index].asynchronous {
                        scan.edits.push((*a, *a, "async ".into()));
                    }
                } else {
                    scan.errors
                        .push("group callback must be an inline function".into());
                }
            }
        } else {
            scan.edits.push((*start, *start, "await ".into()));
            scan.edits.push((
                callee_end + 1,
                callee_end + 1,
                if args.is_empty() {
                    "vu".into()
                } else {
                    "vu, ".into()
                },
            ));
        }
    }
    // A named environment read can use the native env() directly. Keep the
    // object adapter only for dynamic lookups and passing __ENV around.
    let mut direct_env = false;
    for node in semantics.nodes().iter() {
        let AstKind::StaticMemberExpression(member) = node.kind() else {
            continue;
        };
        let oxc_ast::ast::Expression::Identifier(object) = &member.object else {
            continue;
        };
        if object.name != "__ENV"
            || !semantics.is_reference_to_global_variable(object)
            || scopes.find_binding(node.scope_id(), "env".into()).is_some()
            || matches!(
                semantics.nodes().parent_kind(node.id()),
                AstKind::AssignmentExpression(_) | AstKind::UpdateExpression(_)
            )
        {
            continue;
        }
        let start = member.span.start as usize;
        let end = member.span.end as usize;
        if !scan.edits.iter().any(|(s, e, _)| *s <= start && *e >= end) {
            direct_env = true;
            scan.edits.push((
                start,
                end,
                format!(
                    "env({}, '')",
                    bt_plan::ts_syntax::quote(member.property.name.as_str())
                ),
            ));
        }
    }
    let environment_edits: Vec<_> = scan
        .env
        .into_iter()
        .filter(|(start, end, _)| !scan.edits.iter().any(|(s, e, _)| s <= start && e >= end))
        .map(|(s, e, v)| (s, e, v.to_string()))
        .collect();
    let header_edits: Vec<_> = headers
        .edits
        .into_iter()
        .filter(|(start, end, _)| !scan.edits.iter().any(|(s, e, _)| s < start && e >= end))
        .collect();
    scan.edits.extend(header_edits);
    let needs_env = environment_edits
        .iter()
        .any(|(_, _, value)| value == "__env");
    scan.edits.extend(environment_edits);
    if !scan.errors.is_empty() {
        scan.errors.sort();
        scan.errors.dedup();
        return Err(scan.errors);
    }
    scan.edits.sort_by_key(|(s, e, _)| (*s, *e));
    let mut out = String::new();
    let mut cursor = 0;
    for (start, end, replacement) in scan.edits {
        if start < cursor {
            return Err(vec![
                "Overlapping source conversion; simplify script first".into(),
            ]);
        }
        out.push_str(&source[cursor..start]);
        out.push_str(&replacement);
        cursor = end;
    }
    out.push_str(&source[cursor..]);
    let concurrency = native
        .as_ref()
        .map(|t| t.batch.to_string())
        .unwrap_or_else(|| "(typeof options !== 'undefined' && options.batch) || 20".into());
    let (out, batch_results) = requests::lower(&out, &concurrency).map_err(|e| vec![e])?;
    let mut imports = vec!["flow"];
    if separate.is_none() {
        imports.push("defineProject");
    }
    if needs_env || direct_env {
        imports.push("env");
    }
    let mut prefix = format!(
        "// @ts-nocheck — migrated JavaScript compatibility output; add application types before enabling strict checking.\nimport {{ {} }} from 'breaktest';\n",
        imports.join(", ")
    );
    if !scan.metric_classes.is_empty() {
        prefix.push_str("import type { VU } from 'breaktest';\n");
    }
    if needs_env {
        prefix.push_str("const __env = new Proxy({}, {get: (_, key) => env(String(key), '')});\n");
    }
    if !scan.metric_classes.is_empty() {
        prefix.push_str(&browser::metric_classes(&scan.metric_classes));
    }
    let mut notes = vec![
        "Review the converted workload, TLS settings and thresholds. Unsupported options fail when the configuration loads.".into(),
        "Output retains JavaScript compatibility with explicit @ts-nocheck. Add application types before strict type checking.".into(),
    ];
    if source.contains("handleSummary") {
        notes.push("handleSummary is omitted. Use BreakTest native reports.".into());
    }
    if !scan.metric_classes.is_empty() {
        notes.push("k6/metrics custom metrics are classes of the same name that record bt custom samples (vu.sample): a Trend's add() is a sample with the value as its time in milliseconds, named after it with k6's tags as its sub-metrics are (`name{tag:value}`); Counter, Rate and Gauge are approximated the same way (see their REVIEW(bt import) comments)".into());
    }
    if scan.calls.iter().any(|(_, _, name, _, _)| name == "check") {
        notes.push("Converted k6 checks are native BreakTest request assertions. A failed assertion counts as a failed request in BreakTest reports.".into());
    }
    let dynamic = native.is_none();
    let tests = native.map(|t| t.code).unwrap_or_else(|| {
        format!("__tests(typeof options === 'undefined' ? {{}} : options, {export})")
    });
    let entry = format!(
        "export default defineProject({{\n  name: 'Imported k6',\n  tests: {tests},\n}});\n"
    );
    let mut config = None;
    let mut declaration = String::new();
    if let Some(stem) = separate {
        let options = if dynamic { ", options" } else { "" };
        let mut text = format!(
            "import {{ defineProject }} from 'breaktest';\nimport {{ {export}{options} }} from './flows/{stem}';\n\n{entry}"
        );
        if dynamic {
            declaration.push_str("export { options };\n");
            text.insert_str(0, "// @ts-nocheck — computed k6 options\n");
            text.push_str(WORKLOADS);
        }
        config = Some(text);
    } else {
        if dynamic {
            declaration.push_str(WORKLOADS);
        }
        if module_name.is_some() {
            declaration.push_str(&format!("export const k6Workloads: Parameters<typeof defineProject>[0]['tests'] = {tests};\n"));
        } else {
            declaration.push_str(&entry);
        }
    }
    let batch = out.contains("await __batch");
    let mut helpers = String::new();
    if batch || out.contains("...__params(") {
        helpers.push_str(PARAMS);
    }
    if batch_results || out.contains("__response(") {
        helpers.push_str(RESPONSE);
    }
    if batch {
        let request =
            "vu.request(method, url, {...__params(params), ...(body == null ? {} : {body})})";
        let result = if batch_results {
            format!("__response(await {request})")
        } else {
            request.to_owned()
        };
        helpers.push_str(
            &BATCH
                .replace("BATCH_RESULT", &result)
                .replace("CONCURRENCY", &concurrency),
        );
    }
    if out.contains("await __sleep(") {
        helpers.push_str(SLEEP);
    }
    Ok(Converted {
        source: format!("{prefix}\n{}\n{helpers}{declaration}", out.trim()),
        config,
        notes,
        report: vec![],
        annotations: 0,
    })
}
const PARAMS: &str = r#"
function __params(p = {}) {
  for (const key of Object.keys(p)) if (!['headers','tags','timeout','responseType'].includes(key)) throw new Error('Unsupported k6 request option: '+key);
  if (p.tags && Object.keys(p.tags).some(key=>key!=='name')) throw new Error('Custom k6 tags require manual conversion');
  return {headers:p.headers,name:p.tags?.name,timeout:p.timeout};
}
"#;
const RESPONSE: &str = r#"
function __response(response) {
  return new Proxy(response,{get(target,key){if(key==='body')return target.text();const value=Reflect.get(target,key);return typeof value==='function'?value.bind(target):value;}});
}
"#;
const SLEEP: &str = r#"
function __sleep(vu,seconds){return vu.sleep(`${Number(seconds)*1000}ms`);}
"#;
const BATCH: &str = r#"
function __batch(vu, requests) {
  if (!Array.isArray(requests)) throw new Error('Named k6 batches require manual conversion');
  const branches = requests.map(item => async () => {
    const [method, url, body, params] = typeof item === 'string' ? ['GET', item]
      : Array.isArray(item) ? item : [item.method || 'GET', item.url, item.body, item.params];
    return BATCH_RESULT;
  });
  return vu.parallel(branches, {concurrency: CONCURRENCY});
}
"#;
const WORKLOADS: &str = r#"
function __tests(options,flow) {
  for(const key of Object.keys(options))if(!['vus','duration','iterations','scenarios','discardResponseBodies','batch','thresholds','insecureSkipTLSVerify','batchPerHost'].includes(key))throw new Error('Unsupported k6 option: '+key);
  if(options.thresholds&&Object.keys(options.thresholds).length)throw new Error('k6 thresholds require explicit native threshold configuration before this project can run');
  if(options.batchPerHost && options.batchPerHost < (options.batch || 20))throw new Error('k6 batchPerHost requires explicit per-host policy review');
  const tests={};
  function shared(users=1,iterations=1,duration='10m') {
    if(!Number.isSafeInteger(users) || users<1 || !Number.isSafeInteger(iterations) || iterations<1)
      throw new Error('Shared iterations require positive integer user and iteration counts');
    if(iterations<users)throw new Error('k6 shared iterations ('+iterations+') cannot be less than the number of VUs ('+users+')');
    const limit=users===1?{loops:iterations}:{maxIterations:iterations};
    return {duration,flows:[{flow,...limit,stages:[{users}]}]};
  }
  if(options.iterations !== undefined) {
    if(options.scenarios || options.duration !== undefined)
      throw new Error('Cannot combine the k6 iterations shortcut with scenarios or duration');
    return {default:shared(options.vus,options.iterations)};
  }
  const scenarios=options.scenarios||{default:{executor:'constant-vus',vus:options.vus||1,duration:options.duration||'30s'}};
  for(const [name,s]of Object.entries(scenarios)){
    if(s.executor==='shared-iterations'){
      for(const key of Object.keys(s))if(!['executor','vus','iterations','maxDuration'].includes(key))throw new Error('Unsupported k6 scenario option: '+key);
      tests[name]=shared(s.vus,s.iterations,s.maxDuration);
      continue;
    }
    for(const key of Object.keys(s))if(!['executor','vus','duration'].includes(key))throw new Error('Unsupported k6 scenario option: '+key);
    if(s.executor!=='constant-vus')throw new Error('Unsupported k6 executor: '+s.executor);
    tests[name]={duration:s.duration,flows:[{flow,stages:[{users:s.vus}]}]};
  }
  return tests;
}
"#;

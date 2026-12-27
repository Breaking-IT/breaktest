//! TypeScript project preparation without executing project code.
//!
//! Parsing/type stripping/import resolution happen here. The caller evaluates the bounded
//! configuration script in its JS engine and passes the resulting JSON to `Project::resolve`.
use crate::{
    Diagnostic, Severity,
    load::{Buffers, FileInfo, Loaded},
    ts_syntax::quote as q,
};
use oxc_allocator::Allocator;
use oxc_ast::AstKind;
use oxc_ast_visit::Visit;
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::{GetSpan, SourceType};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};

mod actions;
mod bindings;
mod declarations;
mod diagnostics;
mod instrument;
pub mod lines;
mod modules;
mod pack;
mod recordings;
mod resolve;
pub use declarations::{
    VARS_MARKER, VarItem, extractor_names, native_declarations, scan_vars, vars_declaration,
    vars_declaration_of,
};
use instrument::REQUEST_METHODS;
use modules::Builder;
pub use recordings::RecordingUses;
use recordings::recording_uses;

pub const MANIFEST: &str = "breaktest.config.ts";
pub const CHECK_SCOPE: &str = "TypeScript syntax and runtime imports checked without executing configuration. Run the project to validate resolved configuration; use --typecheck for TypeScript type checking.";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceCall {
    pub id: String,
    pub start_byte: u32,
    pub end_byte: u32,
    pub line: usize,
    pub column: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleSource {
    pub path: String,
    pub source: String,
    pub source_sha256: String,
    pub code: String,
    pub source_map: String,
    pub calls: Vec<SourceCall>,
    pub assets: Vec<String>,
    /// The module calls `page`, `browserContext`, `browser` or a cookie copy on a virtual user.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub browser: bool,
    /// The local modules it imports.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imports: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Project {
    pub root: PathBuf,
    pub entry: String,
    pub files: Vec<ModuleSource>,
    pub bundle: String,
    /// Where each line of the bundle's modules is in their sources ([`lines`]): line numbers
    /// count from the bundle's first line.
    pub lines: String,
}

pub fn is_typescript(path: &Path) -> bool {
    if path.is_dir() {
        return path.join(MANIFEST).is_file();
    }
    matches!(
        path.extension().and_then(|s| s.to_str()),
        Some("ts" | "mts" | "js" | "mjs")
    )
}

fn line_starts(text: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect()
}
fn line_column(text: &str, starts: &[usize], at: usize) -> (usize, usize) {
    let line = starts.partition_point(|s| *s <= at);
    (line, text[starts[line - 1]..at].chars().count() + 1)
}

fn diagnostic(path: &Path, code: &'static str, message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        severity: Severity::Error,
        code,
        message: message.into(),
        file: path.into(),
        line: 0,
        column: 0,
        path: String::new(),
    }
}
/// The source type of a module by its extension; TypeScript when it has none known.
fn source_type(path: impl AsRef<Path>) -> SourceType {
    SourceType::from_path(path).unwrap_or(SourceType::ts())
}
fn hash(bytes: &[u8]) -> String {
    crate::archive::sha256(bytes)
}

pub fn prepare(path: &Path) -> Result<Project, Vec<Diagnostic>> {
    prepare_buffers(path, Buffers::new())
}

/// Import markers in real comments only. Recorded responses can contain
/// arbitrary JavaScript or even a complete test inside a template literal.
pub fn migration_markers(source: &str) -> Vec<(usize, &str)> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::ts()).parse();
    let starts = line_starts(source);
    parsed
        .program
        .comments
        .iter()
        .filter_map(|comment| {
            let span = comment.content_span();
            let content = &source[span.start as usize..span.end as usize];
            let marker = content.trim_start_matches(|c: char| c.is_whitespace() || c == '*');
            let text = marker.trim_end();
            (text.starts_with("TODO(bt import)") || text.starts_with("REVIEW(bt import)")).then(
                || {
                    (
                        line_column(source, &starts, span.end as usize - marker.len()).0,
                        text,
                    )
                },
            )
        })
        .collect()
}

/// Whether `code` is valid TypeScript syntax: an expression, or else statements as the body of
/// an async function. Code generators use it to keep what does not parse out of a module.
pub fn parses(code: &str, expression: bool) -> bool {
    let source = if expression {
        format!("(\n{code}\n);")
    } else {
        format!("async function __check() {{\n{code}\n}}")
    };
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &source, SourceType::ts()).parse();
    parsed.diagnostics.is_empty()
}

/// A standalone expression using only the specified globals can be emitted directly
/// into a flow without introducing a scope for legacy script bindings.
pub fn standalone_expression(code: &str, globals: &[&str]) -> bool {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, code, SourceType::ts()).parse();
    if !parsed.diagnostics.is_empty()
        || !matches!(
            &parsed.program.body[..],
            [oxc_ast::ast::Statement::ExpressionStatement(_)]
        )
    {
        return false;
    }
    let semantic = SemanticBuilder::new().build(&parsed.program);
    semantic
        .semantic
        .scoping()
        .root_unresolved_references()
        .keys()
        .all(|name| globals.contains(&name.as_str()))
}

#[derive(Default)]
pub struct ModuleCache {
    root: PathBuf,
    entries: BTreeMap<String, CachedModule>,
}
#[derive(Clone)]
struct CachedModule {
    module: ModuleSource,
    wrapper: String,
    lines: Vec<u32>,
    imports: Vec<(String, String)>,
}

pub fn prepare_buffers(path: &Path, buffers: Buffers) -> Result<Project, Vec<Diagnostic>> {
    prepare_cached(path, buffers, None)
}

/// Reuse transpiled modules while resolving the import graph afresh against this set of buffers.
pub fn prepare_cached(
    path: &Path,
    buffers: Buffers,
    mut cache: Option<&mut ModuleCache>,
) -> Result<Project, Vec<Diagnostic>> {
    let entry = if path.is_dir() {
        path.join(MANIFEST)
    } else {
        path.into()
    };
    let entry = if entry.is_absolute() {
        entry
    } else {
        std::env::current_dir().unwrap_or_default().join(entry)
    };
    let entry = crate::load::normalise(&entry);
    let root = entry
        .ancestors()
        .skip(1)
        .find(|p| p.join(MANIFEST).is_file())
        .unwrap_or_else(|| entry.parent().unwrap_or(Path::new(".")))
        .to_path_buf();
    let buffers = buffers
        .into_iter()
        .map(|(p, s)| {
            let p = if p.is_absolute() {
                p
            } else {
                std::env::current_dir().unwrap_or_default().join(p)
            };
            (crate::load::normalise(&p), s)
        })
        .collect();
    if let Some(c) = cache.as_deref_mut()
        && c.root != root
    {
        c.root = root.clone();
        c.entries.clear();
    }
    let mut builder = Builder {
        cache,
        root: root.clone(),
        entry: entry.clone(),
        buffers,
        files: BTreeMap::new(),
        visiting: HashSet::new(),
        wrappers: BTreeMap::new(),
        lines: BTreeMap::new(),
    };
    let id = builder.module(&entry).map_err(|e| vec![e])?;
    if let Some(cache) = builder.cache.as_deref_mut() {
        cache.entries.retain(|id, _| builder.files.contains_key(id));
    }
    let mut bundle = String::from(
        "const __btInputs = typeof __btProvidedInputs === 'undefined' ? Object.freeze({}) : __btProvidedInputs;\nconst __btModules = (() => {\nconst __cache=Object.create(null);\nconst __factories=Object.create(null);\n",
    );
    bundle.push_str(EXPECT);
    bundle.push_str(HOST);
    let mut lines = Vec::new();
    for (name, code) in &builder.wrappers {
        // The module's code starts after the factory's two lines.
        let start = bundle.matches('\n').count() + 3;
        lines.push((
            name.clone(),
            start,
            builder.lines.remove(name).unwrap_or_default(),
        ));
        bundle.push_str(&format!(
            "__factories[{}] = function(exports, require) {{\n'use strict';\n{}\n}};\n",
            q(name),
            code
        ));
    }
    bundle.push_str("function require(id) { if (id==='breaktest') return __host; if (__cache[id]) return __cache[id]; if (!__factories[id]) throw new Error('Unknown module '+id); const exports=__cache[id]=Object.create(null); __factories[id](exports,require); for (const name of Object.keys(exports)) { const value=exports[name]; if(typeof value==='function' && value.__options && !value.__btFlow) Object.defineProperty(value,'__btFlow',{value:{module:id,exportName:name}}); } return exports; }\nreturn {require, flowExports: () => Object.keys(__factories).flatMap(id => Object.values(require(id))).filter(v => typeof v === 'function' && v.__btFlow), secretReferences:__btSecretReferences};\n})();\n");
    Ok(Project {
        root,
        entry: id,
        files: builder.files.into_values().collect(),
        bundle,
        lines: lines::table(&lines),
    })
}

/// Playwright's `expect`, which the `breaktest` module exports.
const EXPECT: &str = include_str!("typescript/expect.js");

const HOST: &str = r#"
let __btSiteCount = 0;
const __btSite = (source, discard, mode, changing, responseMask = 15) => ({id: ++__btSiteCount, source, discard, mode, changing, responseMask});
// A generated HTTP callback keeps its response when invoked normally. Only a parallel
// batch whose result is unused receives the alternate callback and its discard site.
const __btDiscardBranches = new WeakMap();
const __btTailBody = globalThis.__btTailBody ?? (make => make());
const __btParallelBranch = make => {
 const branch = make(0);
 __btDiscardBranches.set(branch, make(1));
 return branch;
};
const __btSecretReferences = new Set();
const __host = Object.freeze({
 secret(name) { if(typeof name!=="string" || !/^[A-Za-z_][A-Za-z0-9_]*$/.test(name)) throw new Error("Invalid secret binding name"); __btSecretReferences.add(name); return "${param(__bt_secret_"+name+")}"; },
 TransportError: globalThis.__btErrors?.TransportError ?? class TransportError extends Error {},
 ScopeClosedError: globalThis.__btErrors?.ScopeClosedError ?? class ScopeClosedError extends Error {},
 BodyUnavailableError: globalThis.__btErrors?.BodyUnavailableError ?? class BodyUnavailableError extends Error {},
 ResponseExpiredError: globalThis.__btErrors?.ResponseExpiredError ?? class ResponseExpiredError extends Error {},
 flow(options, body) { if(typeof body!=='function') throw new Error('flow requires a function'); options ||= {}; for(const key of Object.keys(options)) if(!['tags','name','disabled','onError','newUserEachIteration','browser','state','setup','teardown','profile','overrides'].includes(key)) throw new Error('Unknown flow option: '+key); if(options.disabled!==undefined && typeof options.disabled!=='boolean') throw new Error('flow disabled must be true or false'); if(options.browser!==undefined && typeof options.browser!=='boolean') throw new Error('flow browser must be true or false'); for(const key of ['state','setup','teardown']) if(options[key]!==undefined && typeof options[key]!=='function') throw new Error('flow '+key+' must be a function'); Object.defineProperty(body,'__options',{value:options}); return body; },
 defineProject(project) { return project; },
 csv(path, options={}) { return Object.freeze({next(vu){ return vu.csv(path,options); }, user(vu){ return vu.csv(path,options,true); }}); },
 expect: __btExpect,
 env(name, fallback) { if(Object.prototype.hasOwnProperty.call(__btInputs,name)) return __btInputs[name]; if(fallback!==undefined) return fallback; throw new Error('Missing explicit configuration input: '+name); }
});
"#;

impl Project {
    /// Caller must execute this in a bounded isolated context. The final expression is JSON.
    pub fn evaluation_script(&self) -> String {
        format!(
            "{}\n(()=>{{ const entry=__btModules.require({}); let project=entry.default; if(typeof project==='function') {{ project={{name:project.__options?.name || {}, profiles:{{}},tests:{{}},flows:{{default:project}}}}; if(entry.options) {{ project.tests={{default:{{duration:'1s',...entry.options,flows:entry.options.flows || [{{flow:entry.default,loops:1}}]}}}}; }} }} if(!project || typeof project!=='object') throw new Error('Default export must be defineProject(...) or flow(...)'); if (typeof __btValidateFlows !== 'undefined' && __btValidateFlows) {{ const flows = {{...project.flows}}; const known = new Set(Object.values(flows)); for (const fn of __btModules.flowExports()) {{ const ref = fn.__btFlow; const id = ref.module+'#'+ref.exportName; if (!known.has(fn) && !Object.hasOwn(flows,id)) flows[id]=fn; }} project={{...project,flows}}; }} return JSON.stringify({{__btProject:project,__btInputs,__btSecretReferences:[...__btModules.secretReferences]}},(key,value)=>{{ if(typeof value==='function') {{ if(value.__btFlow) return {{__btFlow:value.__btFlow,options:{{tags:value.__options?.tags,name:value.__options?.name,disabled:value.__options?.disabled,onError:value.__options?.onError,newUserEachIteration:value.__options?.newUserEachIteration,browser:value.__options?.browser,profile:value.__options?.profile,overrides:value.__options?.overrides}}}}; throw new Error('Configuration contains an unregistered function at '+key); }} return value; }}); }})()",
            self.bundle,
            q(&self.entry),
            q(&self.entry)
        )
    }
    pub fn evaluation_script_with_inputs(&self, inputs: &BTreeMap<String, String>) -> String {
        format!(
            "const __btProvidedInputs = Object.freeze({});\n{}",
            serde_json::to_string(inputs).unwrap(),
            self.evaluation_script()
        )
    }
    /// [`Self::evaluation_script_with_inputs`] that also gives every flow the project's modules
    /// export, run by a test or not, as `<module>#<export>`: for checking and validating them.
    pub fn evaluation_script_with_flows(&self, inputs: &BTreeMap<String, String>) -> String {
        format!(
            "const __btValidateFlows = true;\n{}",
            self.evaluation_script_with_inputs(inputs)
        )
    }
    fn cached_bundle(&self, inputs: &Value) -> String {
        let key = hash(format!("{}:{}", self.bundle, inputs).as_bytes());
        self.bundle.replacen("const __btModules = (() => {",&format!("const __btModules = (globalThis.__btProjects ||= Object.create(null))[{}] ||= (() => {{",q(&key)),1)
    }
    /// The recordings the project's requests name, read from the source without running it,
    /// for removing orphaned recordings. See [`RecordingUses`].
    pub fn recording_uses(&self) -> RecordingUses {
        recording_uses(self)
    }
    /// The `id` options written in the request calls of each module (`vu.get(path,
    /// {id: "x"})`): key, literal value (None when it is not a string literal) and byte offset.
    /// The key is empty for options that are not an object written out at the call.
    fn request_ids(&self) -> Vec<(&ModuleSource, Vec<(&'static str, Option<String>, u32)>)> {
        struct Ids<'s> {
            receivers: bindings::Bindings<'s>,
            found: Vec<(&'static str, Option<String>, u32)>,
        }
        impl<'a> Visit<'a> for Ids<'_> {
            fn enter_node(&mut self, kind: AstKind<'a>) {
                let AstKind::CallExpression(call) = kind else {
                    return;
                };
                let oxc_ast::ast::Expression::StaticMemberExpression(member) = &call.callee else {
                    return;
                };
                let method = member.property.name.as_str();
                if !self.receivers.is_vu(&member.object) || !REQUEST_METHODS.contains(&method) {
                    return;
                }
                let Some(options) = call
                    .arguments
                    .get(if method == "request" { 2 } else { 1 })
                    .and_then(|a| a.as_expression())
                else {
                    return;
                };
                let oxc_ast::ast::Expression::ObjectExpression(options) = options else {
                    self.found.push(("id", None, options.span().start));
                    return;
                };
                for property in &options.properties {
                    if let oxc_ast::ast::ObjectPropertyKind::ObjectProperty(property) = property
                        && !property.computed
                    {
                        let key = if property.key.is_specific_static_name("id") {
                            "id"
                        } else {
                            continue;
                        };
                        let literal = match &property.value {
                            oxc_ast::ast::Expression::StringLiteral(value) => {
                                Some(value.value.as_str().unwrap_or_default().to_owned())
                            }
                            _ => None,
                        };
                        self.found.push((key, literal, property.value.span().start));
                    }
                }
            }
        }
        self.files
            .iter()
            .map(|module| {
                let allocator = Allocator::default();
                let parsed =
                    Parser::new(&allocator, &module.source, source_type(&module.path)).parse();
                let semantic = SemanticBuilder::new().build(&parsed.program);
                let mut ids = Ids {
                    receivers: bindings::Bindings::discover(
                        &parsed.program,
                        semantic.semantic.scoping(),
                    ),
                    found: vec![],
                };
                ids.visit_program(&parsed.program);
                (module, ids.found)
            })
            .collect()
    }
    /// A warning for every request whose literal `id` was already given
    /// to another request call site in the project; it names both places. One call site is one
    /// request, however often a loop or a shared function runs it.
    pub fn duplicate_ids(&self) -> Vec<Diagnostic> {
        let mut first: BTreeMap<String, String> = BTreeMap::new();
        let mut out = Vec::new();
        for (module, found) in self.request_ids() {
            let starts = line_starts(&module.source);
            for (_, id, start) in found {
                let Some(id) = id else { continue };
                let (line, column) = line_column(&module.source, &starts, start as usize);
                if let Some(earlier) = first.get(&id) {
                    out.push(Diagnostic {
                        severity: Severity::Warning,
                        code: "duplicate-id",
                        message: format!(
                            "request id `{id}` is also used at {earlier}; an id names one request"
                        ),
                        file: self.root.join(&module.path),
                        line,
                        column,
                        path: String::new(),
                    });
                } else {
                    first.insert(id, format!("{}:{line}:{column}", module.path));
                }
            }
        }
        out
    }
    /// A warning for every request call without a `name` whose address makes a result of its
    /// own each time: a template literal or concatenation with a value in its path or host (a
    /// value only in the query, or a leading base such as `${BASE}/...`, does not count), or a
    /// literal full URL with a recorded token or id in its path. A call whose options are not an
    /// object written out at the call, or spread one, is left alone: it may carry a name.
    pub fn unnamed_requests(&self) -> Vec<Diagnostic> {
        struct Calls<'s> {
            receivers: bindings::Bindings<'s>,
            source: &'s str,
            found: Vec<(u32, String)>,
        }
        /// The placeholder of a value in an address: the last name in its expression.
        fn label(source: &str, expression: &oxc_ast::ast::Expression) -> String {
            let span = expression.span();
            let text = &source[span.start as usize..span.end as usize];
            text.rsplit(|c: char| !(c.is_alphanumeric() || c == '_'))
                .find(|part| !part.is_empty())
                .unwrap_or("value")
                .to_owned()
        }
        /// An address as plan text, values as `${name}`; none when it is not written out.
        fn address(source: &str, expression: &oxc_ast::ast::Expression) -> Option<String> {
            use oxc_ast::ast::{BinaryOperator, Expression};
            match expression.get_inner_expression() {
                Expression::StringLiteral(value) => Some(
                    value
                        .value
                        .as_str()
                        .unwrap_or_default()
                        .replace("${", "$${"),
                ),
                Expression::TemplateLiteral(template) => {
                    let mut out = String::new();
                    for (i, quasi) in template.quasis.iter().enumerate() {
                        out.push_str(&quasi.value.raw.as_str().replace("${", "$${"));
                        if let Some(value) = template.expressions.get(i) {
                            out.push_str(&format!("${{{}}}", label(source, value)));
                        }
                    }
                    Some(out)
                }
                Expression::BinaryExpression(binary)
                    if binary.operator == BinaryOperator::Addition =>
                {
                    let part = |e: &Expression| {
                        address(source, e).or_else(|| Some(format!("${{{}}}", label(source, e))))
                    };
                    Some(part(&binary.left)? + &part(&binary.right)?)
                }
                _ => None,
            }
        }
        impl<'a> Visit<'a> for Calls<'_> {
            fn enter_node(&mut self, kind: AstKind<'a>) {
                use oxc_ast::ast::{Expression, ObjectPropertyKind};
                let AstKind::CallExpression(call) = kind else {
                    return;
                };
                let Expression::StaticMemberExpression(member) = &call.callee else {
                    return;
                };
                let method = member.property.name.as_str();
                if !self.receivers.is_vu(&member.object) || !REQUEST_METHODS.contains(&method) {
                    return;
                }
                let (at, options_at) = if method == "request" { (1, 2) } else { (0, 1) };
                if let Some(options) = call.arguments.get(options_at) {
                    let Some(Expression::ObjectExpression(options)) = options.as_expression()
                    else {
                        return;
                    };
                    let named = options.properties.iter().any(|property| match property {
                        ObjectPropertyKind::SpreadProperty(_) => true,
                        ObjectPropertyKind::ObjectProperty(property) => {
                            property.computed || property.key.is_specific_static_name("name")
                        }
                    });
                    if named {
                        return;
                    }
                }
                let Some(url) = call.arguments.get(at).and_then(|a| a.as_expression()) else {
                    return;
                };
                let literal = matches!(url.get_inner_expression(), Expression::StringLiteral(_));
                let Some(text) = address(self.source, url) else {
                    return;
                };
                if literal && !text.contains("://") {
                    return;
                }
                let path = text.split(['?', '#']).next().unwrap_or(&text);
                if crate::request_name::request_name(path).varies {
                    let suggested = crate::request_name::request_name(&text).name;
                    self.found.push((call.span.start, suggested));
                }
            }
        }
        let mut out = Vec::new();
        for module in &self.files {
            let allocator = Allocator::default();
            let parsed = Parser::new(&allocator, &module.source, source_type(&module.path)).parse();
            let semantic = SemanticBuilder::new().build(&parsed.program);
            let mut calls = Calls {
                receivers: bindings::Bindings::discover(
                    &parsed.program,
                    semantic.semantic.scoping(),
                ),
                source: &module.source,
                found: vec![],
            };
            calls.visit_program(&parsed.program);
            let starts = line_starts(&module.source);
            for (start, suggested) in calls.found {
                let (line, column) = line_column(&module.source, &starts, start as usize);
                out.push(Diagnostic {
                    severity: Severity::Warning,
                    code: "request-name",
                    message: format!(
                        "this request has no `name` and its address changes from call to call, so every address is a result row of its own; name it, for example `name: {}`",
                        crate::ts_syntax::quote(&suggested)
                    ),
                    file: self.root.join(&module.path),
                    line,
                    column,
                    path: String::new(),
                });
            }
        }
        out
    }
    /// Whether a flow of `module` drives a browser, as far as its code shows: the module, or
    /// one it imports, calls `page`, `browserContext`, `browser` or a cookie copy on a virtual user.
    pub fn uses_browser(&self, module: &str) -> bool {
        let mut seen = HashSet::new();
        let mut next = vec![module];
        while let Some(id) = next.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let Some(file) = self.files.iter().find(|f| f.path == id) {
                if file.browser {
                    return true;
                }
                next.extend(file.imports.iter().map(String::as_str));
            }
        }
        false
    }
    pub fn static_loaded(&self) -> Loaded {
        let mut loaded = Loaded::empty_for(&self.root.join(&self.entry));
        loaded.root = Some(self.root.clone());
        loaded.diagnostics.extend(self.duplicate_ids());
        loaded.diagnostics.extend(self.unnamed_requests());
        loaded.files.extend(self.imported_files());
        loaded
    }
    /// The project's modules other than the entry.
    fn imported_files(&self) -> impl Iterator<Item = FileInfo> + '_ {
        self.files
            .iter()
            .filter(|m| m.path != self.entry)
            .map(|m| FileInfo {
                path: self.root.join(&m.path),
            })
    }
}

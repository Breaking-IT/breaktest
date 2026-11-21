//! TypeScript project preparation without executing project code.
//!
//! Parsing/type stripping/import resolution happen here. The caller evaluates the bounded
//! configuration script in its JS engine and passes the resulting JSON to `Project::resolve`.
use crate::{
    Diagnostic, Severity,
    load::{Buffers, FileInfo, Loaded},
};
use oxc_allocator::Allocator;
use oxc_ast::AstKind;
use oxc_ast::ast::{Declaration, ImportDeclarationSpecifier, Statement};
use oxc_ast_visit::Visit;
use oxc_codegen::{Codegen, CodegenOptions};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::{GetSpan, SourceType};
use oxc_transformer::{TransformOptions, Transformer};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};

#[path = "typescript_bindings.rs"]
mod bindings;
#[path = "typescript_diagnostics.rs"]
mod diagnostics;
#[path = "typescript_recordings.rs"]
mod recordings;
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
}

#[derive(Debug, Clone)]
pub struct Project {
    pub root: PathBuf,
    pub entry: String,
    pub files: Vec<ModuleSource>,
    pub bundle: String,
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
fn q(value: &str) -> String {
    serde_json::to_string(value).unwrap()
}
fn hash(bytes: &[u8]) -> String {
    crate::archive::sha256(bytes)
}

pub fn prepare(path: &Path) -> Result<Project, Vec<Diagnostic>> {
    prepare_buffers(path, Buffers::new())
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
        buffers,
        files: BTreeMap::new(),
        visiting: HashSet::new(),
        wrappers: BTreeMap::new(),
    };
    let id = builder.module(&entry).map_err(|e| vec![e])?;
    if let Some(cache) = builder.cache.as_deref_mut() {
        cache.entries.retain(|id, _| builder.files.contains_key(id));
    }
    let mut bundle = String::from(
        "const __btInputs = typeof __btProvidedInputs === 'undefined' ? Object.freeze({}) : __btProvidedInputs;\nconst __btModules = (() => {\nconst __cache=Object.create(null);\nconst __factories=Object.create(null);\n",
    );
    bundle.push_str(HOST);
    for (name, code) in &builder.wrappers {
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
    })
}

struct Builder<'c> {
    cache: Option<&'c mut ModuleCache>,
    root: PathBuf,
    buffers: Buffers,
    files: BTreeMap<String, ModuleSource>,
    visiting: HashSet<PathBuf>,
    wrappers: BTreeMap<String, String>,
}
impl Builder<'_> {
    fn module(&mut self, path: &Path) -> Result<String, Diagnostic> {
        let path = crate::load::normalise(path);
        if !path.starts_with(&self.root) {
            return Err(diagnostic(
                &path,
                "ts-import-escape",
                "imports must stay within the project folder",
            ));
        }
        if let Ok(real) = path.canonicalize() {
            let root = self
                .root
                .canonicalize()
                .unwrap_or_else(|_| self.root.clone());
            if !real.starts_with(root) {
                return Err(diagnostic(
                    &path,
                    "ts-import-escape",
                    "import symlink leads outside the project folder",
                ));
            }
        }
        let id = path
            .strip_prefix(&self.root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if self.files.contains_key(&id) {
            return Ok(id);
        }
        if !self.visiting.insert(path.clone()) {
            return Err(diagnostic(
                &path,
                "ts-import-cycle",
                "cyclic module imports are not supported; extract shared constants into a separate module",
            ));
        }
        if self.files.len() + self.visiting.len() > 1024 {
            return Err(diagnostic(
                &path,
                "ts-project-size",
                "project exceeds 1024 local modules",
            ));
        }
        let source = self
            .buffers
            .get(&path)
            .cloned()
            .map(Ok)
            .unwrap_or_else(|| crate::archive::read_to_string(&path))
            .map_err(|e| diagnostic(&path, "ts-read", e.to_string()))?;
        if source.len() > 16 * 1024 * 1024 {
            return Err(diagnostic(
                &path,
                "ts-source-size",
                "module exceeds 16 MiB source limit",
            ));
        }
        if let Some(cached) = self
            .cache
            .as_deref()
            .and_then(|c| c.entries.get(&id))
            .filter(|c| c.module.source == source)
            .cloned()
        {
            let mut same = true;
            for (spec, was) in &cached.imports {
                if &self.dependency(&path, spec)? != was {
                    same = false;
                }
            }
            if same {
                self.files.insert(id.clone(), cached.module);
                self.wrappers.insert(id.clone(), cached.wrapper);
                self.visiting.remove(&path);
                return Ok(id);
            }
        }
        let mut imports = Vec::new();
        let (code, map, calls, assets) = transpile(&path, &source, &id)?;
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, &code, SourceType::mjs()).parse();
        let mut edits = Vec::new();
        let mut exports = String::new();
        for statement in &parsed.program.body {
            match statement {
                Statement::ImportDeclaration(d) => {
                    let dependency =
                        self.dependency(&path, d.source.value.as_str().unwrap_or_default())?;
                    imports.push((
                        d.source.value.as_str().unwrap_or_default().to_owned(),
                        dependency.clone(),
                    ));
                    let call = format!("require({})", q(&dependency));
                    let mut replacement = String::new();
                    if let Some(specifiers) = &d.specifiers {
                        for spec in specifiers {
                            let (name, value) = match spec {
                                ImportDeclarationSpecifier::ImportSpecifier(s) => (
                                    s.local.name.to_string(),
                                    format!("{}[{}]", call, q(s.imported.name().as_str())),
                                ),
                                ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
                                    (s.local.name.to_string(), format!("{}.default", call))
                                }
                                ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                                    (s.local.name.to_string(), call.clone())
                                }
                            };
                            replacement.push_str(&format!("const {name} = {value};\n"));
                        }
                    }
                    if replacement.is_empty() {
                        replacement = format!("{call};");
                    }
                    edits.push((d.span.start as usize, d.span.end as usize, replacement));
                }
                Statement::ExportDefaultDeclaration(d) => {
                    let span = d.declaration.span();
                    let expression = &code[span.start as usize..span.end as usize];
                    let named = match &d.declaration {
                        oxc_ast::ast::ExportDefaultDeclarationKind::FunctionDeclaration(f) => {
                            f.id.as_ref().map(|id| id.name.to_string())
                        }
                        oxc_ast::ast::ExportDefaultDeclarationKind::ClassDeclaration(c) => {
                            c.id.as_ref().map(|id| id.name.to_string())
                        }
                        _ => None,
                    };
                    if let Some(name) = named {
                        edits.push((
                            d.span.start as usize,
                            d.span.end as usize,
                            expression.to_owned(),
                        ));
                        exports.push_str(&format!("exports.default = {name};\n"));
                    } else {
                        edits.push((
                            d.span.start as usize,
                            d.span.end as usize,
                            format!("exports.default = {expression};"),
                        ));
                    }
                }
                Statement::ExportDeclaration(d) => {
                    let span = d.declaration.span();
                    edits.push((d.span.start as usize, span.start as usize, String::new()));
                    let names:Vec<String>=match &d.declaration {
                        Declaration::VariableDeclaration(v)=>v.declarations.iter().map(|d| d.id.get_identifier_name().map(|s|s.to_string()).ok_or_else(||diagnostic(&path,"ts-export-pattern","exported destructuring is not supported; export named bindings"))).collect::<Result<_,_>>()?,
                        Declaration::FunctionDeclaration(f)=>f.id.as_ref().map(|n|vec![n.name.to_string()]).unwrap_or_default(),
                        Declaration::ClassDeclaration(c)=>c.id.as_ref().map(|n|vec![n.name.to_string()]).unwrap_or_default(),
                        _=>return Err(diagnostic(&path,"ts-export","unsupported exported declaration")),
                    };
                    for name in names {
                        exports.push_str(&format!("exports[{}] = {name};\n", q(&name)));
                    }
                }
                Statement::ExportNamedDeclaration(d) => {
                    let replacement = d
                        .specifiers
                        .iter()
                        .map(|s| {
                            format!(
                                "exports[{}] = {};",
                                q(s.exported.name().as_str()),
                                s.local.name()
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    exports.push_str(&replacement);
                    edits.push((d.span.start as usize, d.span.end as usize, String::new()));
                }
                Statement::ExportFromDeclaration(d) => {
                    let dep =
                        self.dependency(&path, d.source.value.as_str().unwrap_or_default())?;
                    imports.push((
                        d.source.value.as_str().unwrap_or_default().to_owned(),
                        dep.clone(),
                    ));
                    let replacement = d
                        .specifiers
                        .iter()
                        .map(|s| {
                            format!(
                                "exports[{}] = require({})[{}];",
                                q(s.exported.name().as_str()),
                                q(&dep),
                                q(s.local.name().as_str())
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    edits.push((d.span.start as usize, d.span.end as usize, replacement));
                }
                Statement::ExportAllDeclaration(d) => {
                    let dep =
                        self.dependency(&path, d.source.value.as_str().unwrap_or_default())?;
                    imports.push((
                        d.source.value.as_str().unwrap_or_default().to_owned(),
                        dep.clone(),
                    ));
                    let replacement = if let Some(name) = &d.exported {
                        format!("exports[{}]=require({});", q(name.name().as_str()), q(&dep))
                    } else {
                        format!(
                            "for(const key of Object.keys(require({0}))) if(key!=='default') exports[key]=require({0})[key];",
                            q(&dep)
                        )
                    };
                    edits.push((d.span.start as usize, d.span.end as usize, replacement));
                }
                _ => {}
            }
        }
        let mut wrapped = code.clone();
        for (start, end, replacement) in edits.into_iter().rev() {
            wrapped.replace_range(start..end, &replacement);
        }
        wrapped.push('\n');
        wrapped.push_str(&exports);
        self.wrappers.insert(id.clone(), wrapped);
        self.files.insert(
            id.clone(),
            ModuleSource {
                path: id.clone(),
                source_sha256: hash(source.as_bytes()),
                source,
                code,
                source_map: map,
                calls,
                assets,
            },
        );
        if let Some(c) = self.cache.as_deref_mut() {
            c.entries.insert(
                id.clone(),
                CachedModule {
                    module: self.files[&id].clone(),
                    wrapper: self.wrappers[&id].clone(),
                    imports,
                },
            );
        }
        self.visiting.remove(&path);
        Ok(id)
    }
    fn dependency(&mut self, from: &Path, spec: &str) -> Result<String, Diagnostic> {
        if spec == "breaktest" {
            return Ok(spec.into());
        }
        if !spec.starts_with("./") && !spec.starts_with("../") {
            return Err(diagnostic(
                from,
                "ts-import",
                format!(
                    "unsupported import {spec:?}; use local modules or breaktest (Node/npm modules are not available)"
                ),
            ));
        }
        let base = crate::load::normalise(&from.parent().unwrap().join(spec));
        let mut candidates = vec![base.clone()];
        if !matches!(
            base.extension().and_then(|e| e.to_str()),
            Some("ts" | "mts" | "js" | "mjs")
        ) {
            for ext in ["ts", "mts", "js", "mjs"] {
                candidates.push(PathBuf::from(format!("{}.{ext}", base.display())));
            }
            for entry in ["index.ts", "index.js"] {
                candidates.push(base.join(entry));
            }
        }
        if base.extension().is_some_and(|s| s == "js") {
            candidates.push(base.with_extension("ts"));
        }
        let path = candidates
            .into_iter()
            .find(|p| self.buffers.contains_key(p) || crate::archive::is_file(p))
            .ok_or_else(|| {
                diagnostic(
                    from,
                    "ts-import",
                    format!("cannot resolve local import {spec:?}"),
                )
            })?;
        self.module(&path)
    }
}

fn transpile(
    path: &Path,
    source: &str,
    module: &str,
) -> Result<(String, String, Vec<SourceCall>, Vec<String>), Diagnostic> {
    let allocator = Allocator::default();
    let parsed = Parser::new(
        &allocator,
        source,
        SourceType::from_path(path).unwrap_or(SourceType::ts()),
    )
    .parse();
    if let Some(error) = parsed.diagnostics.first() {
        let mut result = diagnostic(
            path,
            "ts-syntax",
            error
                .clone()
                .render_with_source_code(source.to_owned())
                .to_string(),
        );
        let offset = error
            .labels
            .first()
            .map(|label| label.offset() as usize)
            .unwrap_or(0)
            .min(source.len());
        let prefix = &source[..source.floor_char_boundary(offset)];
        result.line = prefix.bytes().filter(|b| *b == b'\n').count() + 1;
        result.column = prefix.rsplit('\n').next().unwrap_or("").chars().count() + 1;
        return Err(result);
    }
    let has_socket_calls = ["udpSend", "udpReceive", "wsSend", "wsReceive"]
        .iter()
        .any(|name| source.contains(name));
    let original_semantic = SemanticBuilder::new()
        .with_build_nodes(has_socket_calls)
        .build(&parsed.program);
    let receivers =
        bindings::Bindings::discover(&parsed.program, original_semantic.semantic.scoping());
    let socket_bodies = if has_socket_calls {
        socket_body_uses(&original_semantic.semantic)
    } else {
        Default::default()
    };
    let mut scanner = Scan {
        constants: module_constants(&parsed.program),
        sites: vec![],
        receivers,
        discarded_calls: std::collections::HashSet::new(),
        socket_bodies,
        source,
        module,
        edits: vec![],
        line_starts: line_starts(source),
        source_hash: hash(source.as_bytes()),
        depth: 0,
        calls: vec![],
        assets: vec![],
        error: None,
    };
    scanner.visit_program(&parsed.program);
    if let Some(message) = scanner.error {
        return Err(diagnostic(path, "ts-unsupported", message));
    }
    let mut instrumented = source.to_owned();
    if !scanner.sites.is_empty() {
        // Functions run after the module is evaluated, so the table may stand at its end.
        let table = format!(
            "__btS{}",
            &scanner.source_hash[..scanner.source_hash.len().min(12)]
        );
        scanner.edits.push((
            source.len(),
            format!("\nconst {table} = [{}];\n", scanner.sites.join(", ")),
        ));
    }
    scanner.edits.sort_by_key(|(offset, _)| *offset);
    for (offset, text) in scanner.edits.iter().rev() {
        instrumented.insert_str(*offset, text);
    }
    let parsed = Parser::new(
        &allocator,
        &instrumented,
        SourceType::from_path(path).unwrap_or(SourceType::ts()),
    )
    .parse();
    if let Some(error) = parsed.diagnostics.first() {
        return Err(diagnostic(
            path,
            "ts-instrument",
            error
                .clone()
                .render_with_source_code(instrumented.clone())
                .to_string(),
        ));
    }
    let mut program = parsed.program;
    let semantic = SemanticBuilder::new()
        .with_excess_capacity(2.0)
        .build(&program);
    if let Some(error) = semantic.diagnostics.first() {
        return Err(diagnostic(
            path,
            "ts-binding",
            error
                .clone()
                .render_with_source_code(source.to_owned())
                .to_string(),
        ));
    }
    let options = TransformOptions::default();
    let transformed = Transformer::new(&allocator, path, &options)
        .build_with_scoping(semantic.semantic.into_scoping(), &mut program);
    if let Some(error) = transformed.diagnostics.first() {
        return Err(diagnostic(
            path,
            "ts-transform",
            error
                .clone()
                .render_with_source_code(source.to_owned())
                .to_string(),
        ));
    }
    let result = Codegen::new()
        .with_options(CodegenOptions {
            source_map_path: Some(PathBuf::from(module)),
            ..Default::default()
        })
        .build(&program);
    Ok((
        result.code,
        result.map.map(|m| m.to_json_string()).unwrap_or_default(),
        scanner.calls,
        scanner.assets,
    ))
}

/// An expression that has the same value on every evaluation: literals, and constants of
/// the module made of them. At the top of request options `after` is left out: the engine
/// takes that function from each call.
fn invariant(
    expression: &oxc_ast::ast::Expression,
    constants: &std::collections::HashSet<String>,
    options: bool,
) -> bool {
    use oxc_ast::ast::{ArrayExpressionElement, Expression, ObjectPropertyKind, PropertyKind};
    match expression {
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_) => true,
        Expression::TemplateLiteral(template) => template.expressions.is_empty(),
        Expression::UnaryExpression(unary) => {
            matches!(unary.operator, oxc_ast::ast::UnaryOperator::UnaryNegation)
                && matches!(unary.argument, Expression::NumericLiteral(_))
        }
        Expression::Identifier(name) => constants.contains(name.name.as_str()),
        Expression::ParenthesizedExpression(inner) => {
            invariant(&inner.expression, constants, options)
        }
        Expression::TSAsExpression(inner) => invariant(&inner.expression, constants, options),
        Expression::TSSatisfiesExpression(inner) => {
            invariant(&inner.expression, constants, options)
        }
        Expression::ArrayExpression(array) => array.elements.iter().all(|element| match element {
            ArrayExpressionElement::SpreadElement(spread) => {
                invariant(&spread.argument, constants, false)
            }
            ArrayExpressionElement::Elision(_) => false,
            other => other
                .as_expression()
                .is_some_and(|value| invariant(value, constants, false)),
        }),
        Expression::ObjectExpression(object) => {
            object.properties.iter().all(|property| match property {
                ObjectPropertyKind::SpreadProperty(spread) => {
                    invariant(&spread.argument, constants, false)
                }
                ObjectPropertyKind::ObjectProperty(property) => {
                    let Some(key) = (!property.computed)
                        .then(|| property.key.static_name())
                        .flatten()
                    else {
                        return false;
                    };
                    if options && key == "after" {
                        return true;
                    }
                    // A key that would change the object's prototype or serialisation is not data.
                    key != "__proto__"
                        && key != "toJSON"
                        && property.kind == PropertyKind::Init
                        && !property.method
                        && invariant(&property.value, constants, false)
                }
            })
        }
        _ => false,
    }
}
/// Request options written as an object whose keys are always the same and in which only
/// values that do not change what kind of request it is can differ from call to call: the
/// name, the recording, a JSON body, and the values of headers and query parameters. Returns
/// those options; None when anything else can change.
fn changing_options(
    expression: &oxc_ast::ast::Expression,
    constants: &std::collections::HashSet<String>,
) -> Option<Vec<&'static str>> {
    use oxc_ast::ast::{Expression, ObjectPropertyKind, PropertyKind};
    let Expression::ObjectExpression(object) = expression else {
        return None;
    };
    // An object of plain `key: value` members; a spread only of a constant.
    let plain = |value: &Expression| match value {
        Expression::ObjectExpression(inner) => inner.properties.iter().all(|member| match member {
            ObjectPropertyKind::SpreadProperty(spread) => {
                invariant(&spread.argument, constants, false)
            }
            ObjectPropertyKind::ObjectProperty(member) => {
                !member.computed
                    && member.kind == PropertyKind::Init
                    && !member.method
                    && member
                        .key
                        .static_name()
                        .is_some_and(|key| key != "__proto__")
            }
        }),
        _ => false,
    };
    let mut changing = Vec::new();
    for property in &object.properties {
        match property {
            ObjectPropertyKind::SpreadProperty(spread) => {
                if !invariant(&spread.argument, constants, false) {
                    return None;
                }
            }
            ObjectPropertyKind::ObjectProperty(property) => {
                let key = (!property.computed)
                    .then(|| property.key.static_name())
                    .flatten()?;
                if key == "after" {
                    continue;
                }
                if property.kind != PropertyKind::Init || property.method {
                    return None;
                }
                if invariant(&property.value, constants, false) {
                    continue;
                }
                let key = if key == "name" {
                    "name"
                } else if key == "id" {
                    "id"
                } else if key == "rec" {
                    "rec"
                } else if key == "json" {
                    "json"
                } else if key == "headers" && plain(&property.value) {
                    "headers"
                } else if key == "query" && plain(&property.value) {
                    "query"
                } else {
                    return None;
                };
                if !changing.contains(&key) {
                    changing.push(key);
                }
            }
        }
    }
    Some(changing)
}
/// `const name = <invariant>` at the top of a module, for names bound only once in it.
fn module_constants(program: &oxc_ast::ast::Program) -> std::collections::HashSet<String> {
    struct Names(std::collections::HashMap<String, usize>);
    impl<'a> Visit<'a> for Names {
        fn visit_binding_identifier(&mut self, name: &oxc_ast::ast::BindingIdentifier<'a>) {
            *self.0.entry(name.name.to_string()).or_default() += 1;
        }
    }
    let mut names = Names(Default::default());
    names.visit_program(program);
    let mut constants = std::collections::HashSet::new();
    for statement in &program.body {
        let declaration = match statement {
            Statement::VariableDeclaration(declaration) => declaration,
            Statement::ExportDeclaration(export) => match &export.declaration {
                Declaration::VariableDeclaration(declaration) => declaration,
                _ => continue,
            },
            _ => continue,
        };
        if !declaration.kind.is_const() {
            continue;
        }
        for declarator in &declaration.declarations {
            let (Some(name), Some(init)) =
                (declarator.id.get_binding_identifier(), &declarator.init)
            else {
                continue;
            };
            if names.0.get(name.name.as_str()) == Some(&1) && invariant(init, &constants, false) {
                constants.insert(name.name.to_string());
            }
        }
    }
    constants
}

/// The methods of a VU that send a request.
const REQUEST_METHODS: [&str; 8] = [
    "get", "post", "put", "patch", "delete", "head", "options", "request",
];

fn socket_metadata_field(name: &str) -> bool {
    matches!(name, "ok" | "status" | "size" | "duration" | "latency")
}

#[derive(Clone, Copy)]
enum SocketBodyUse {
    Metadata,
    ReadOnce,
}

/// Classify local socket results by following their references. Metadata needs no
/// body, and a single same-block byte read may consume it. Keep normal reads
/// when the response escapes or a use might execute more than once.
fn socket_body_uses(
    semantic: &oxc_semantic::Semantic<'_>,
) -> std::collections::HashMap<(u32, u32), SocketBodyUse> {
    let mut uses = std::collections::HashMap::new();
    use oxc_ast::ast::{BindingPattern, Expression};
    let nodes = semantic.nodes();
    let scope = semantic.scoping();
    for node in nodes.iter() {
        let AstKind::VariableDeclarator(decl) = node.kind() else {
            continue;
        };
        let Some(Expression::AwaitExpression(awaited)) =
            decl.init.as_ref().map(Expression::get_inner_expression)
        else {
            continue;
        };
        let Expression::CallExpression(call) = awaited.argument.get_inner_expression() else {
            continue;
        };
        let Expression::StaticMemberExpression(method) = &call.callee else {
            continue;
        };
        if !matches!(
            method.property.name.as_str(),
            "udpSend" | "udpReceive" | "wsSend" | "wsReceive"
        ) {
            continue;
        }
        let BindingPattern::BindingIdentifier(binding) = &decl.id else {
            continue;
        };
        let Some(symbol) = binding.symbol_id.get() else {
            continue;
        };
        if !matches!(nodes.parent_kind(node.id()), AstKind::VariableDeclaration(d) if d.kind.is_const())
            || scope
                .scope_flags(scope.symbol_scope_id(symbol))
                .contains_direct_eval()
        {
            continue;
        }
        let declaration_block = nodes.parent_id(nodes.parent_id(node.id()));
        let mut reads_bytes = false;
        let accounted_for = semantic.symbol_references(symbol).all(|reference| {
            let member = nodes.parent_node(reference.node_id());
            let AstKind::StaticMemberExpression(field) = member.kind() else {
                return false;
            };
            if socket_metadata_field(field.property.name.as_str()) {
                return true;
            }
            if field.property.name != "bytes" || reads_bytes {
                return false;
            }
            let invoke = nodes.parent_node(member.id());
            let AstKind::CallExpression(invocation) = invoke.kind() else {
                return false;
            };
            if invocation.callee.span() != field.span || !invocation.arguments.is_empty() {
                return false;
            }
            // Limit the transfer to a direct initializer in the very same block:
            // a loop, callback or later re-entry could evaluate a single AST read twice.
            let init = nodes.parent_node(invoke.id());
            let AstKind::VariableDeclarator(bytes) = init.kind() else {
                return false;
            };
            if bytes.init.as_ref().map(GetSpan::span) != Some(invocation.span)
                || !matches!(
                    nodes.parent_kind(init.id()),
                    AstKind::VariableDeclaration(_)
                )
                || nodes.parent_id(nodes.parent_id(init.id())) != declaration_block
                || !matches!(
                    nodes.kind(declaration_block),
                    AstKind::BlockStatement(_) | AstKind::FunctionBody(_)
                )
            {
                return false;
            }
            reads_bytes = true;
            true
        });
        if accounted_for {
            let usage = if reads_bytes {
                SocketBodyUse::ReadOnce
            } else {
                SocketBodyUse::Metadata
            };
            uses.insert((call.span.start, call.span.end), usage);
        }
    }
    uses
}

struct Scan<'s> {
    constants: std::collections::HashSet<String>,
    sites: Vec<String>,
    discarded_calls: std::collections::HashSet<(u32, u32)>,
    socket_bodies: std::collections::HashMap<(u32, u32), SocketBodyUse>,
    receivers: bindings::Bindings<'s>,
    source: &'s str,
    module: &'s str,
    edits: Vec<(usize, String)>,
    line_starts: Vec<usize>,
    source_hash: String,
    depth: usize,
    calls: Vec<SourceCall>,
    assets: Vec<String>,
    error: Option<String>,
}
impl Scan<'_> {
    fn insert(&mut self, offset: usize, text: String) {
        self.edits.push((offset, text));
    }
}
impl<'a> Visit<'a> for Scan<'_> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        match kind {
            AstKind::ExpressionStatement(statement) => {
                if let oxc_ast::ast::Expression::AwaitExpression(awaited) = &statement.expression {
                    if let oxc_ast::ast::Expression::CallExpression(call) = &awaited.argument {
                        self.discarded_calls
                            .insert((call.span.start, call.span.end));
                    }
                }
            }
            // A direct metadata read cannot expose the UDP body. Keep the regular
            // response object for its status/size, but skip retaining the datagram.
            AstKind::StaticMemberExpression(member)
                if socket_metadata_field(member.property.name.as_str()) =>
            {
                use oxc_ast::ast::Expression;
                if let Expression::AwaitExpression(awaited) = member.object.get_inner_expression()
                    && let Expression::CallExpression(call) =
                        awaited.argument.get_inner_expression()
                {
                    self.socket_bodies
                        .insert((call.span.start, call.span.end), SocketBodyUse::Metadata);
                }
            }
            AstKind::Function(_) | AstKind::ArrowFunctionExpression(_) => self.depth += 1,
            AstKind::BindingIdentifier(binding)
                if binding.name.starts_with("__bt")
                    || (self.depth == 0
                        && ["require", "exports"].contains(&binding.name.as_str())) =>
            {
                self.error = Some(format!(
                    "binding {} is reserved by the module loader",
                    binding.name
                ));
            }
            AstKind::ImportExpression(_) => {
                self.error =
                    Some("Dynamic imports are not supported; use static local imports".into())
            }
            AstKind::AwaitExpression(_) if self.depth == 0 => {
                self.error =
                    Some("Top-level await is not supported; keep async work inside a flow".into())
            }
            AstKind::VariableDeclarator(binding)
                if binding.id.get_binding_identifier().is_none()
                    && binding
                        .init
                        .as_ref()
                        .is_some_and(|init| self.receivers.known_vu(init)) =>
            {
                self.error = Some("Destructuring a VU receiver loses host method context; keep the receiver and call receiver.method(...)".into());
            }
            AstKind::CallExpression(call) => {
                if let oxc_ast::ast::Expression::ComputedMemberExpression(member) = &call.callee {
                    if self.receivers.known_vu(&member.object) {
                        self.error = Some("Computed VU method calls cannot be attributed to a stable request source; use receiver.get(...), receiver.request(...), or another named host method".into());
                    }
                }

                let span = call.span;
                let (line, column) =
                    line_column(self.source, &self.line_starts, span.start as usize);
                self.calls.push(SourceCall {
                    id: format!("{}:{}:{}", self.source_hash, span.start, span.end),
                    start_byte: span.start,
                    end_byte: span.end,
                    line,
                    column,
                });
                if let oxc_ast::ast::Expression::StaticMemberExpression(member) = &call.callee {
                    let method = member.property.name.as_str();
                    if self.receivers.known_vu(&member.object)
                        && !self.receivers.is_vu(&member.object)
                    {
                        self.error = Some("A reassigned VU receiver cannot be attributed safely; keep the flow parameter unchanged and use an immutable alias".into());
                    }
                    // A request written directly in the array of `vu.parallel([...])` is a branch
                    // of that block: it is written as the deferred callback `() => vu.get(…)`, so
                    // the block starts it under its own concurrency, order and error policy, as
                    // it does a callback written by hand. Only this syntactic form; a request made
                    // elsewhere and passed in has already started (see the contract).
                    if method == "parallel" && self.receivers.is_vu(&member.object) {
                        if let Some(oxc_ast::ast::Expression::ArrayExpression(array)) =
                            call.arguments.first().and_then(|a| a.as_expression())
                        {
                            for element in &array.elements {
                                let Some(oxc_ast::ast::Expression::CallExpression(request)) =
                                    element.as_expression()
                                else {
                                    continue;
                                };
                                let oxc_ast::ast::Expression::StaticMemberExpression(callee) =
                                    &request.callee
                                else {
                                    continue;
                                };
                                if self.receivers.is_vu(&callee.object)
                                    && (REQUEST_METHODS.contains(&callee.property.name.as_str())
                                        || matches!(
                                            callee.property.name.as_str(),
                                            "udpSend"
                                                | "udpReceive"
                                                | "wsConnect"
                                                | "wsSend"
                                                | "wsReceive"
                                                | "wsClose"
                                                | "sseConnect"
                                                | "sseReceive"
                                                | "sseClose"
                                        ))
                                {
                                    self.insert(request.span.start as usize, "() => ".into());
                                }
                            }
                        }
                    }
                    if matches!(method, "udpSend" | "udpReceive" | "wsSend" | "wsReceive")
                        && self.receivers.is_vu(&member.object)
                        && let [arg] = call.arguments.as_slice()
                        && arg.as_expression().is_some()
                    {
                        let key = (span.start, span.end);
                        let usage = if self.discarded_calls.contains(&key) {
                            Some(&SocketBodyUse::Metadata)
                        } else {
                            self.socket_bodies.get(&key)
                        };
                        if let Some(usage) = usage {
                            let hint = match usage {
                                SocketBodyUse::Metadata => "metadata",
                                SocketBodyUse::ReadOnce => "readOnce",
                            };
                            self.insert(arg.span().end as usize, format!(", \"{hint}\""));
                        }
                    }
                    if self.receivers.is_vu(&member.object) && REQUEST_METHODS.contains(&method) {
                        let index = if method == "request" { 2 } else { 1 };
                        let discard = self.discarded_calls.contains(&(span.start, span.end));
                        let origin = serde_json::to_string(&[
                            "@ts".to_owned(),
                            self.module.to_owned(),
                            span.start.to_string(),
                            span.end.to_string(),
                            self.source_hash.clone(),
                        ])
                        .unwrap();
                        // The call gets its site: where it is in the source, and whether its
                        // options are the same on every call, so the engine prepares them once.
                        // mode 1: the options never change. mode 2: only the listed options do.
                        let site = |changing: Option<Vec<&'static str>>| match changing {
                            Some(keys) if keys.is_empty() => {
                                format!("__btSite({origin}, {discard}, 1, null)")
                            }
                            Some(keys) => format!(
                                "__btSite({origin}, {discard}, 2, {})",
                                serde_json::to_string(&keys).unwrap()
                            ),
                            None => format!("__btSite({origin}, {discard}, 0, null)"),
                        };
                        let table = format!(
                            "__btS{}",
                            &self.source_hash[..self.source_hash.len().min(12)]
                        );
                        if let Some(argument) = call.arguments.get(index) {
                            if let Some(options) = argument.as_expression() {
                                let changing = if invariant(options, &self.constants, true) {
                                    Some(vec![])
                                } else {
                                    changing_options(options, &self.constants)
                                };
                                self.insert(
                                    argument.span().end as usize,
                                    format!(", {table}[{}]", self.sites.len()),
                                );
                                self.sites.push(site(changing));
                            }
                        } else if let Some(argument) = call.arguments.get(index - 1) {
                            if !matches!(argument, oxc_ast::ast::Argument::SpreadElement(_)) {
                                self.insert(
                                    argument.span().end as usize,
                                    format!(", undefined, {table}[{}]", self.sites.len()),
                                );
                                self.sites.push(site(Some(vec![])));
                            }
                        }
                    }
                }
                if self.receivers.host(&call.callee, "csv")
                    || matches!(&call.callee, oxc_ast::ast::Expression::StaticMemberExpression(m) if m.property.name == "csv" && self.receivers.is_vu(&m.object))
                {
                    if let Some(oxc_ast::ast::Argument::StringLiteral(path)) =
                        call.arguments.first()
                    {
                        self.assets
                            .push(path.value.as_str().unwrap_or_default().to_owned());
                    } else {
                        self.error = Some(
                            "csv paths must be literal strings so files can be checked and packed"
                                .into(),
                        );
                    }
                }
            }
            _ => {}
        }
    }
    fn leave_node(&mut self, kind: AstKind<'a>) {
        if matches!(
            kind,
            AstKind::Function(_) | AstKind::ArrowFunctionExpression(_)
        ) {
            self.depth -= 1;
        }
    }
}

const HOST: &str = r#"
let __btSiteCount = 0;
const __btSite = (source, discard, mode, changing) => ({id: ++__btSiteCount, source, discard, mode, changing});
const __btSecretReferences = new Set();
const __host = Object.freeze({
 secret(name) { if(typeof name!=="string" || !/^[A-Za-z_][A-Za-z0-9_]*$/.test(name)) throw new Error("Invalid secret binding name"); __btSecretReferences.add(name); return "${param(__bt_secret_"+name+")}"; },
 TransportError: globalThis.__btErrors?.TransportError ?? class TransportError extends Error {},
 ScopeClosedError: globalThis.__btErrors?.ScopeClosedError ?? class ScopeClosedError extends Error {},
 BodyUnavailableError: globalThis.__btErrors?.BodyUnavailableError ?? class BodyUnavailableError extends Error {},
 ResponseExpiredError: globalThis.__btErrors?.ResponseExpiredError ?? class ResponseExpiredError extends Error {},
 flow(options, body) { if(typeof body!=='function') throw new Error('flow requires a function'); options ||= {}; for(const key of Object.keys(options)) if(!['name','onError','state','setup','teardown','profile','overrides'].includes(key)) throw new Error('Unknown flow option: '+key); for(const key of ['state','setup','teardown']) if(options[key]!==undefined && typeof options[key]!=='function') throw new Error('flow '+key+' must be a function'); Object.defineProperty(body,'__options',{value:options}); return body; },
 defineProject(project) { return project; },
 csv(path, options={}) { return Object.freeze({next(vu){ return vu.csv(path,options); }}); },
 env(name, fallback) { if(Object.prototype.hasOwnProperty.call(__btInputs,name)) return __btInputs[name]; if(fallback!==undefined) return fallback; throw new Error('Missing explicit configuration input: '+name); }
});
"#;

impl Project {
    /// Caller must execute this in a bounded isolated context. The final expression is JSON.
    pub fn evaluation_script(&self) -> String {
        format!(
            "{}\n(()=>{{ const entry=__btModules.require({}); let project=entry.default; if(typeof project==='function') {{ project={{name:project.__options?.name || {}, profiles:{{}},tests:{{}},flows:{{default:project}}}}; if(entry.options) {{ project.tests={{default:{{duration:'1s',...entry.options,flows:entry.options.flows || [{{flow:entry.default,loops:1}}]}}}}; }} }} if(!project || typeof project!=='object') throw new Error('Default export must be defineProject(...) or flow(...)'); if (typeof __btValidateFlows !== 'undefined' && __btValidateFlows) {{ const flows = {{...project.flows}}; const known = new Set(Object.values(flows)); for (const fn of __btModules.flowExports()) {{ const ref = fn.__btFlow; const id = ref.module+'#'+ref.exportName; if (!known.has(fn) && !Object.hasOwn(flows,id)) flows[id]=fn; }} project={{...project,flows}}; }} return JSON.stringify({{__btProject:project,__btInputs,__btSecretReferences:[...__btModules.secretReferences]}},(key,value)=>{{ if(typeof value==='function') {{ if(value.__btFlow) return {{__btFlow:value.__btFlow,options:{{name:value.__options?.name,onError:value.__options?.onError,profile:value.__options?.profile,overrides:value.__options?.overrides}}}}; throw new Error('Configuration contains an unregistered function at '+key); }} return value; }}); }})()",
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
    fn cached_bundle(&self, inputs: &Value) -> String {
        let key = hash(format!("{}:{}", self.bundle, inputs).as_bytes());
        self.bundle.replacen("const __btModules = (() => {",&format!("const __btModules = (globalThis.__btProjects ||= Object.create(null))[{}] ||= (() => {{",q(&key)),1)
    }
    /// The recordings the project's requests name, read from the source without running it,
    /// for removing orphaned recordings. See [`RecordingUses`].
    pub fn recording_uses(&self) -> RecordingUses {
        recording_uses(self)
    }
    /// The `id` and `rec` options written in the request calls of each module (`vu.get(path,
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
                if !self.receivers.is_vu(&member.object)
                    || ![
                        "get", "post", "put", "patch", "delete", "head", "options", "request",
                    ]
                    .contains(&method)
                {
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
                        } else if property.key.is_specific_static_name("rec") {
                            "rec"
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
                let parsed = Parser::new(
                    &allocator,
                    &module.source,
                    SourceType::from_path(&module.path).unwrap_or(SourceType::ts()),
                )
                .parse();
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
    /// A warning for every request whose literal `id` (or deprecated `rec`) was already given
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
    pub fn static_loaded(&self) -> Loaded {
        let mut loaded = Loaded::empty_for(&self.root.join(&self.entry));
        loaded.root = Some(self.root.clone());
        loaded.diagnostics.extend(self.duplicate_ids());
        loaded.files.extend(
            self.files
                .iter()
                .filter(|m| m.path != self.entry)
                .map(|m| FileInfo {
                    path: self.root.join(&m.path),
                }),
        );
        loaded
    }
    /// Materialize a validated native plan from evaluated JSON; functions stay in bundled JS.
    pub fn resolve(&self, evaluated: &str) -> Result<Loaded, Vec<Diagnostic>> {
        let mut loaded = self.resolve_inner(evaluated).map_err(|message| {
            let (path, detail) = message.split_once(" :: ").unwrap_or(("", &message));
            let mut d = diagnostic(&self.root.join(&self.entry), "ts-config", detail);
            d.path = path.to_owned();
            self.locate(&mut d);
            vec![d]
        })?;
        for d in &mut loaded.diagnostics {
            self.locate(d);
        }
        if loaded.has_errors() {
            return Err(loaded.diagnostics);
        }
        Ok(loaded)
    }
    fn resolve_inner(&self, evaluated: &str) -> Result<Loaded, String> {
        let mut value: Value = serde_json::from_str(evaluated)
            .map_err(|e| format!("configuration must return JSON: {e}"))?;
        let secret_references: Vec<String> = serde_json::from_value(
            value
                .get("__btSecretReferences")
                .cloned()
                .unwrap_or(json!([])),
        )
        .map_err(|e| format!("invalid secret references: {e}"))?;
        let inputs = if value.get("__btProject").is_some() {
            let inputs = value.get("__btInputs").cloned().unwrap_or(json!({}));
            let _: BTreeMap<String, String> = serde_json::from_value(inputs.clone())
                .map_err(|e| format!("invalid explicit configuration inputs: {e}"))?;
            value = value.get("__btProject").cloned().unwrap();
            inputs
        } else {
            json!({})
        };
        let object = value
            .as_object_mut()
            .ok_or("configuration must be an object")?;
        let required_secrets: Vec<String> =
            serde_json::from_value(object.remove("secrets").unwrap_or(json!([])))
                .map_err(|e| format!("secrets must contain binding names: {e}"))?;
        for name in &required_secrets {
            if name.is_empty()
                || !name.bytes().enumerate().all(|(i, c)| {
                    c == b'_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit())
                })
            {
                return Err(format!("invalid secret binding name: {name}"));
            }
        }
        for name in secret_references {
            if !required_secrets.contains(&name) {
                return Err(format!(
                    "secret({name:?}) must be declared in project.secrets"
                ));
            }
        }
        let assets = object.remove("assets").unwrap_or(json!([]));
        let assets: Vec<String> = serde_json::from_value(assets)
            .map_err(|e| format!("assets must be a list of project-relative paths: {e}"))?;
        for asset in &assets {
            let path = crate::load::normalise(&self.root.join(asset));
            if !path.starts_with(&self.root) || Path::new(asset).is_absolute() {
                return Err(format!("asset {asset} must stay within the project folder"));
            }
            let real = path
                .canonicalize()
                .map_err(|e| format!("cannot read asset {asset}: {e}"))?;
            if !real.is_file()
                || !real.starts_with(self.root.canonicalize().map_err(|e| e.to_string())?)
            {
                return Err(format!("asset {asset} is not a project file"));
            }
        }
        object.entry("version").or_insert(json!(3));
        object.entry("name").or_insert(json!(self.entry));
        object.entry("profiles").or_insert(json!({}));
        object.entry("tests").or_insert(json!({}));
        let mut definitions: BTreeMap<String, Value> = BTreeMap::new();
        if let Some(flows) = object.remove("flows") {
            for (id, flow) in flows.as_object().ok_or("flows must be an object")? {
                definitions.insert(id.clone(), flow.clone());
            }
        }
        // Replace imported function descriptors with stable IDs in tests.
        if let Some(tests) = object.get_mut("tests").and_then(Value::as_object_mut) {
            for (id, test) in tests.iter_mut() {
                if let Some(rules) = test.get_mut("thresholds").and_then(Value::as_array_mut) {
                    for (index, rule) in rules.iter_mut().enumerate() {
                        if let Some(fields) = rule.as_object_mut() {
                            for (key, op) in [
                                ("lt", "<"),
                                ("lte", "<="),
                                ("gt", ">"),
                                ("gte", ">="),
                                ("eq", "=="),
                                ("neq", "!="),
                            ] {
                                if let Some(limit) = fields.remove(key) {
                                    if fields.contains_key("condition")
                                        || fields.contains_key("limit")
                                    {
                                        return Err(format!(
                                            "tests.{id}.thresholds[{index}]: specify exactly one comparison"
                                        ));
                                    }
                                    fields.insert("condition".into(), json!(op));
                                    fields.insert("limit".into(), limit);
                                }
                            }
                        }
                    }
                }
                for key in ["setup", "teardown"] {
                    if let Some(flows) = test.get_mut(key).and_then(Value::as_array_mut) {
                        for flow in flows {
                            lower_ref(flow, &mut definitions)?;
                        }
                    }
                }
                if let Some(flows) = test.get_mut("flows").and_then(Value::as_array_mut) {
                    for workload in flows {
                        if let Some(flow) = workload.get_mut("flow") {
                            lower_ref(flow, &mut definitions)?;
                        }
                    }
                }
            }
        }
        let mut flows = serde_json::Map::new();
        let mut flow_sources = BTreeMap::new();
        for (id, definition) in definitions {
            let reference = definition
                .get("__btFlow")
                .ok_or_else(|| format!("flow {id} must be imported from a flow module"))?;
            let module = reference
                .get("module")
                .and_then(Value::as_str)
                .ok_or("flow module missing")?;
            let export = reference
                .get("exportName")
                .and_then(Value::as_str)
                .ok_or("flow export missing")?;
            if !self.files.iter().any(|f| f.path == module) {
                return Err(format!("flow module {module} is not in the project"));
            }
            let script = format!(
                "\"use flow\";\nconst __btProvidedInputs = Object.freeze({});\n{}\nconst __btSelected = __btModules.require({})[{}];\nfunction main(vu) {{ return __btSelected(vu); }}\nmain.__options = __btSelected.__options;\n",
                inputs,
                self.cached_bundle(&inputs),
                q(module),
                q(export)
            );
            let options = definition.get("options").cloned().unwrap_or(json!({}));
            let mut flow = json!({"name":options.get("name").and_then(Value::as_str).unwrap_or(&id),"steps":[{"script":{"inline":script}}]});
            if let Some(policy) = options.get("onError").and_then(Value::as_str) {
                if !["continue", "stop", "stopUser", "stopTest"].contains(&policy) {
                    return Err(format!("unsupported onError {policy}"));
                }
                flow["onError"] = json!(policy);
            }
            for key in ["profile", "overrides"] {
                if let Some(value) = options.get(key) {
                    flow[key] = value.clone();
                }
            }
            flow_sources.insert(format!("{module}#{export}"), id.clone());
            flows.insert(id, flow);
        }
        object.insert("flows".into(), Value::Object(flows));
        let plan: crate::model::Plan = serde_path_to_error::deserialize(value).map_err(|e| {
            format!(
                "{} :: invalid resolved configuration: {}",
                e.path(),
                e.inner()
            )
        })?;
        let mut loaded = Loaded::empty_for(&self.root.join(&self.entry));
        loaded.plan = Some(plan);
        loaded.flow_sources = flow_sources;
        loaded.root = Some(self.root.clone());
        // Keep entry first: relative resources and diagnostics use files[0].
        loaded.files.extend(
            self.files
                .iter()
                .filter(|m| m.path != self.entry)
                .map(|m| FileInfo {
                    path: self.root.join(&m.path),
                }),
        );
        loaded.required_secrets = required_secrets;
        crate::validate::validate(&mut loaded);
        for asset in assets {
            loaded.references.push(crate::load::FileRef {
                file: 0,
                path: vec!["assets".into()],
                relative: asset,
                what: "TypeScript asset",
            });
        }
        Ok(loaded)
    }
    /// Packs resolved native data, source files and maps. Listing the archive executes no JS.
    pub fn pack(&self, evaluated: &str, output: &Path) -> Result<crate::pack::Packed, String> {
        self.pack_with(evaluated, output, &crate::pack::Options::default())
    }
    /// [`Project::pack`] with `--include` globs and `--include-secrets` from `options`
    /// (`evaluated` is already evaluated with the `--params` values; `options.output` is not read).
    pub fn pack_with(
        &self,
        evaluated: &str,
        output: &Path,
        options: &crate::pack::Options,
    ) -> Result<crate::pack::Packed, String> {
        let mut warnings = Vec::new();
        let mut external = std::collections::BTreeSet::new();
        let loaded = self.resolve(evaluated).map_err(|ds| {
            ds.iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        })?;
        let plan =
            serde_json::to_vec_pretty(loaded.plan.as_ref().unwrap()).map_err(|e| e.to_string())?;
        let mut files = BTreeMap::new();
        for module in &self.files {
            files.insert(module.path.clone(), module.source.as_bytes().to_vec());
            files.insert(
                format!("{}.map", module.path),
                module.source_map.as_bytes().to_vec(),
            );
            for asset in &module.assets {
                let path = crate::load::normalise(&self.root.join(asset));
                if !path.starts_with(&self.root) {
                    return Err(format!("asset {asset} escapes project folder"));
                }
                if let Ok(real) = path.canonicalize() {
                    if !real.starts_with(self.root.canonicalize().map_err(|e| e.to_string())?) {
                        return Err(format!("asset {asset} symlink escapes project folder"));
                    }
                }
                // `csv(...)` paths: data files, left out with `exclude_data`.
                if options.exclude_data {
                    external.insert(asset.clone());
                    continue;
                }
                let bytes = crate::archive::read(&path).map_err(|e| e.to_string())?;
                files.insert(asset.clone(), bytes.to_vec());
            }
        }
        for reference in &loaded.references {
            if reference.relative.contains("${") {
                return Err(format!(
                    "dynamic resource {} cannot be packed; use a literal project-relative path",
                    reference.relative
                ));
            }
            let path = crate::load::normalise(&self.root.join(&reference.relative));
            if !path.starts_with(&self.root) {
                return Err(format!(
                    "resource {} escapes project folder",
                    reference.relative
                ));
            }
            if !options.include_secrets
                && matches!(
                    path.extension().and_then(|e| e.to_str()),
                    Some("key" | "pem" | "p12" | "pfx" | "jks")
                )
            {
                return Err(format!(
                    "refusing to embed private-key/certificate resource {} in a TypeScript package",
                    reference.relative
                ));
            }
            let real = path.canonicalize().map_err(|e| e.to_string())?;
            if !real.starts_with(self.root.canonicalize().map_err(|e| e.to_string())?) {
                return Err(format!(
                    "resource {} symlink escapes project folder",
                    reference.relative
                ));
            }
            if options.exclude_data && reference.what == "CSV file" {
                external.insert(reference.relative.clone());
                continue;
            }
            files.insert(
                reference.relative.clone(),
                crate::archive::read(&path)
                    .map_err(|e| e.to_string())?
                    .to_vec(),
            );
        }
        for pattern in &options.include {
            crate::pack::include(&self.root, pattern, Some(output), &mut files, &mut warnings)?;
        }
        // A data file an `--include` glob names explicitly is packed after all.
        external.retain(|path| !files.contains_key(path));
        let external: Vec<String> = external.into_iter().collect();
        for (path, bytes) in &files {
            if crate::pack::looks_secret(path, bytes) {
                if !options.include_secrets {
                    return Err(format!(
                        "refusing to embed private-key/certificate material from {path}; pass --include-secrets to pack it"
                    ));
                }
                warnings.push(format!("{path} looks like a private key or certificate and is packed (--include-secrets): whoever has the archive has it"));
            }
            if ["breaktest.project.json", "breaktest.resolved.json"].contains(&path.as_str()) {
                return Err(format!(
                    "asset {path} collides with reserved package metadata"
                ));
            }
        }
        let original: Value = serde_json::from_str(evaluated).map_err(|e| e.to_string())?;
        let original_config = original.get("__btProject").unwrap_or(&original);
        let explicit_inputs = original.get("__btInputs").cloned().unwrap_or(json!({}));
        let mut flow_identities = Vec::new();
        fn flow_refs(value: &Value, out: &mut Vec<Value>) {
            match value {
                Value::Object(object) => {
                    if let Some(reference) = object.get("__btFlow") {
                        if !out.contains(reference) {
                            out.push(reference.clone());
                        }
                    }
                    for child in object.values() {
                        flow_refs(child, out);
                    }
                }
                Value::Array(values) => {
                    for child in values {
                        flow_refs(child, out);
                    }
                }
                _ => {}
            }
        }
        flow_refs(original_config, &mut flow_identities);
        for reference in &mut flow_identities {
            if let Some(module) = reference
                .get("module")
                .and_then(Value::as_str)
                .and_then(|id| self.files.iter().find(|m| m.path == id))
            {
                reference
                    .as_object_mut()
                    .unwrap()
                    .insert("sourceSha256".into(), json!(module.source_sha256));
            }
        }
        let entries: Vec<_> = files.iter().map(|(path, bytes)| {
            let role = if self.files.iter().any(|m| &m.path == path) { "module" } else if path.ends_with(".map") { "sourceMap" } else { "asset" };
            json!({"path":path,"sha256":hash(bytes),"size":bytes.len(),"role":role})
        }).chain(std::iter::once(json!({"path":"breaktest.resolved.json","sha256":hash(&plan),"size":plan.len(),"role":"resolvedConfiguration"}))).collect();
        let metadata = json!({"schemaVersion":1,"requiredSecretBindings":loaded.required_secrets,"apiVersion":"0.1","entryModule":self.entry,"resolvedConfig":serde_json::from_slice::<Value>(&plan).unwrap(),"resolvedConfigurationSha256":hash(&plan),"originalConfigurationSha256":hash(&serde_json::to_vec(original_config).unwrap()),"nonsecretInputsSha256":hash(&serde_json::to_vec(&explicit_inputs).unwrap()),"inputs":explicit_inputs,"flows":flow_identities,"files":entries,"externalData":external});
        files.insert(
            "breaktest.project.json".into(),
            serde_json::to_vec_pretty(&metadata).unwrap(),
        );
        let bytes = crate::archive::write_with_external(
            "breaktest.resolved.json",
            &plan,
            &files,
            env!("CARGO_PKG_VERSION"),
            external.clone(),
        )?;
        let temporary = output.with_extension("btz.part");
        std::fs::write(&temporary, &bytes).map_err(|e| e.to_string())?;
        std::fs::rename(&temporary, output).map_err(|e| e.to_string())?;
        Ok(crate::pack::Packed {
            output: output.into(),
            files: std::iter::once("breaktest.resolved.json".into())
                .chain(files.keys().cloned())
                .collect(),
            total_size: plan.len() as u64 + files.values().map(|v| v.len() as u64).sum::<u64>(),
            archive_size: bytes.len() as u64,
            sha256: hash(&bytes),
            warnings,
            external,
        })
    }
}
fn lower_ref(value: &mut Value, definitions: &mut BTreeMap<String, Value>) -> Result<(), String> {
    if value.is_string() {
        return Ok(());
    }
    let reference = value
        .get("__btFlow")
        .ok_or("test flow must be an imported flow")?;
    let module = reference
        .get("module")
        .and_then(Value::as_str)
        .ok_or("flow module missing")?;
    let export = reference
        .get("exportName")
        .and_then(Value::as_str)
        .ok_or("flow export missing")?;
    let id = format!("{module}#{export}");
    definitions
        .entry(id.clone())
        .or_insert_with(|| value.clone());
    *value = json!(id);
    Ok(())
}

/// Data declarations generated from the same Rust JSON Schema used for runtime validation.
/// The ergonomic flow API layers callbacks and typed extraction over these native types.
pub fn native_declarations() -> String {
    fn ty(value: &Value) -> String {
        if value == &Value::Bool(true) {
            return "unknown".into();
        }
        if value == &Value::Bool(false) {
            return "never".into();
        }
        if let Some(reference) = value.get("$ref").and_then(Value::as_str) {
            return reference.rsplit('/').next().unwrap_or("unknown").into();
        }
        if let Some(value) = value.get("const") {
            return value.to_string();
        }
        if let Some(values) = value.get("enum").and_then(Value::as_array) {
            return values
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join(" | ");
        }
        for key in ["anyOf", "oneOf", "allOf"] {
            if let Some(items) = value.get(key).and_then(Value::as_array) {
                return items
                    .iter()
                    .map(|v| format!("({})", ty(v)))
                    .collect::<Vec<_>>()
                    .join(if key == "allOf" { " & " } else { " | " });
            }
        }
        if let Some(types) = value.get("type").and_then(Value::as_array) {
            return types
                .iter()
                .map(|t| {
                    let mut v = value.clone();
                    v["type"] = t.clone();
                    ty(&v)
                })
                .collect::<Vec<_>>()
                .join(" | ");
        }
        match value.get("type").and_then(Value::as_str) {
            Some("string") => "string".into(),
            Some("number" | "integer") => "number".into(),
            Some("boolean") => "boolean".into(),
            Some("null") => "null".into(),
            Some("array") => format!(
                "ReadonlyArray<{}>",
                value.get("items").map(ty).unwrap_or("unknown".into())
            ),
            Some("object") => {
                let required = value.get("required").and_then(Value::as_array);
                let mut fields = Vec::new();
                if let Some(properties) = value.get("properties").and_then(Value::as_object) {
                    for (key, v) in properties {
                        let mandatory =
                            required.is_some_and(|r| r.iter().any(|v| v.as_str() == Some(key)));
                        let description = v
                            .get("description")
                            .and_then(Value::as_str)
                            .map(|doc| {
                                let line = doc.split_whitespace().collect::<Vec<_>>().join(" ");
                                format!("/** {} */\n        ", line.replace("*/", "* /"))
                            })
                            .unwrap_or_default();
                        fields.push(format!(
                            "{description}{}{}: {}",
                            q(key),
                            if mandatory { "" } else { "?" },
                            ty(v)
                        ));
                    }
                }
                if let Some(additional) = value
                    .get("additionalProperties")
                    .filter(|v| **v != Value::Bool(false))
                {
                    fields.push(format!("[key: string]: {}", ty(additional)));
                }
                if fields.is_empty() {
                    "Record<string, unknown>".into()
                } else {
                    format!("{{\n        {}\n    }}", fields.join(";\n        "))
                }
            }
            _ => "unknown".into(),
        }
    }
    let schema = crate::schema();
    let mut out = String::from(
        "// Generated by cargo run -p bt-plan --example typescript_types. Do not edit.\ndeclare module \"breaktest/native\" {\n",
    );
    out.push_str(&format!("    export type Plan = {};\n", ty(&schema)));
    if let Some(definitions) = schema.get("$defs").and_then(Value::as_object) {
        for (name, value) in definitions {
            out.push_str(&format!("    export type {name} = {};\n", ty(value)));
        }
    }
    out.push_str("}\n");
    out
}

/// The first line of the declaration `vars_declaration` writes; a file that starts with it is
/// generated and may be rewritten.
pub const VARS_MARKER: &str = "// Generated by bt from the project's variables.";
/// The first line of the declaration older versions wrote; such a file is generated too.
pub const VARS_MARKER_OLD: &str =
    "// Generated by bt from the project's extractors with which: \"all\".";

/// The names of the extractors written out in `extract: { name: { … } }` objects of `source`,
/// each with whether it keeps every match (`which: "all"` or `match: "all"`). Only object
/// literals count; extractors built at run time are not seen.
pub fn extractor_names(path: &str, source: &str) -> Vec<(String, bool)> {
    use oxc_ast::ast::{Expression, ObjectPropertyKind};
    struct Names(Vec<(String, bool)>);
    impl<'a> Visit<'a> for Names {
        fn enter_node(&mut self, kind: AstKind<'a>) {
            let AstKind::ObjectProperty(property) = kind else {
                return;
            };
            if property.computed || !property.key.is_specific_static_name("extract") {
                return;
            }
            let Expression::ObjectExpression(extract) = property.value.without_parentheses() else {
                return;
            };
            for field in &extract.properties {
                let ObjectPropertyKind::ObjectProperty(field) = field else {
                    continue;
                };
                let (Some(name), false) = (
                    field
                        .key
                        .static_name()
                        .and_then(|n| n.as_str().map(str::to_owned)),
                    field.computed,
                ) else {
                    continue;
                };
                let Expression::ObjectExpression(options) = field.value.without_parentheses()
                else {
                    continue;
                };
                let all = options.properties.iter().any(|option| {
                    matches!(option, ObjectPropertyKind::ObjectProperty(o)
                        if !o.computed
                            && (o.key.is_specific_static_name("which") || o.key.is_specific_static_name("match"))
                            && matches!(o.value.without_parentheses(), Expression::StringLiteral(v) if v.value.as_str() == Some("all")))
                });
                self.0.push((name, all));
            }
        }
    }
    // Most of a large recorded flow is not an extractor: skip files that name none.
    if !source.contains("extract") {
        return Vec::new();
    }
    let allocator = Allocator::default();
    let parsed = Parser::new(
        &allocator,
        source,
        SourceType::from_path(path).unwrap_or(SourceType::ts()),
    )
    .parse();
    let mut names = Names(Vec::new());
    names.visit_program(&parsed.program);
    names.0
}

/// A variable name the code of one file makes visible, where from, and whether the code keeps
/// every match of an extractor under it (an array at run time).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VarItem {
    pub name: String,
    pub all: bool,
    pub detail: String,
    pub pos: u32,
}

/// The variables named in `source`, found as Studio's language service finds them (list-vars.ts):
/// extractors (`extract: { name: { … } }`, with the request they belong to), the profile's
/// `variables` objects, columns a CSV source names (`variables: [...]` next to its `file`, or in
/// the options of `csv("file", { … })`), and assignments `vu.vars.name = …` and
/// `vu.vars["name"] = …`. `relative` is the file's path in the project, for the descriptions.
pub fn scan_vars(relative: &str, source: &str) -> Vec<VarItem> {
    use oxc_ast::ast::{
        Argument, AssignmentTarget, CallExpression, Expression, ObjectExpression,
        ObjectPropertyKind,
    };
    const METHODS: [&str; 6] = ["get", "post", "put", "patch", "delete", "request"];
    const SHOWN_VALUE: usize = 60;
    struct Scan<'a, 's> {
        source: &'s str,
        relative: &'s str,
        line_starts: Vec<usize>,
        calls: Vec<&'a CallExpression<'a>>,
        out: Vec<VarItem>,
    }
    fn key_name(property: &oxc_ast::ast::ObjectProperty) -> Option<String> {
        if property.computed {
            return None;
        }
        property
            .key
            .static_name()
            .and_then(|n| n.as_str().map(str::to_owned))
    }
    fn property_of<'x, 'a>(
        object: &'x ObjectExpression<'a>,
        wanted: &str,
    ) -> Option<&'x Expression<'a>> {
        object.properties.iter().find_map(|p| match p {
            ObjectPropertyKind::ObjectProperty(p)
                if !p.computed && p.key.is_specific_static_name(wanted) =>
            {
                Some(p.value.without_parentheses())
            }
            _ => None,
        })
    }
    impl<'a, 's> Scan<'a, 's> {
        fn line(&mut self, pos: u32) -> usize {
            if self.line_starts.is_empty() {
                // The same line breaks as the TypeScript compiler: \n, \r\n, \r, U+2028 and U+2029.
                self.line_starts.push(0);
                let mut chars = self.source.char_indices().peekable();
                while let Some((i, c)) = chars.next() {
                    match c {
                        '\n' | '\u{2028}' | '\u{2029}' => self.line_starts.push(i + c.len_utf8()),
                        '\r' => {
                            if chars.peek().is_some_and(|(_, n)| *n == '\n') {
                                chars.next();
                                self.line_starts.push(i + 2);
                            } else {
                                self.line_starts.push(i + 1);
                            }
                        }
                        _ => {}
                    }
                }
            }
            self.line_starts.partition_point(|s| *s <= pos as usize)
        }
        fn text(&self, expression: Option<&Expression>) -> Option<String> {
            match expression?.without_parentheses() {
                Expression::StringLiteral(v) => {
                    Some(v.value.as_str().unwrap_or_default().to_owned())
                }
                Expression::TemplateLiteral(t) => self
                    .source
                    .get(t.span.start as usize + 1..t.span.end as usize - 1)
                    .map(str::to_owned),
                _ => None,
            }
        }
        fn add(&mut self, name: String, all: bool, detail: String, pos: u32) {
            let detail = detail
                .replace(['\r', '\n', '\t'], " ")
                .replace("*/", "*\\/");
            self.out.push(VarItem {
                name,
                all,
                detail,
                pos,
            });
        }
        fn request(&self) -> String {
            if let Some(call) = self.calls.last() {
                if let Expression::StaticMemberExpression(member) = &call.callee {
                    let method = member.property.name.as_str();
                    if METHODS.contains(&method) {
                        let arg = |i: usize| {
                            self.text(call.arguments.get(i).and_then(|a| a.as_expression()))
                        };
                        let (verb, url) = if method == "request" {
                            (arg(0).map(|v| v.to_uppercase()), arg(1))
                        } else {
                            (Some(method.to_uppercase()), arg(0))
                        };
                        if let Some(verb) = verb {
                            return match url {
                                Some(url) => format!("{verb} {url}"),
                                None => verb,
                            };
                        }
                    }
                }
            }
            "a request".to_owned()
        }
    }
    impl<'a> Visit<'a> for Scan<'a, '_> {
        fn enter_node(&mut self, kind: AstKind<'a>) {
            match kind {
                AstKind::CallExpression(call) => self.calls.push(call),
                AstKind::ObjectProperty(property) => {
                    let Some(key) = key_name(property) else {
                        return;
                    };
                    match (key.as_str(), property.value.without_parentheses()) {
                        ("extract", Expression::ObjectExpression(extract)) => {
                            let request = self.request();
                            for field in &extract.properties {
                                let ObjectPropertyKind::ObjectProperty(field) = field else {
                                    continue;
                                };
                                let Some(name) = key_name(field) else {
                                    continue;
                                };
                                let Expression::ObjectExpression(options) =
                                    field.value.without_parentheses()
                                else {
                                    continue;
                                };
                                let all = options.properties.iter().any(|option| {
                                    matches!(option, ObjectPropertyKind::ObjectProperty(o)
                                        if !o.computed
                                            && (o.key.is_specific_static_name("which") || o.key.is_specific_static_name("match"))
                                            && matches!(o.value.without_parentheses(), Expression::StringLiteral(v) if v.value.as_str() == Some("all")))
                                });
                                let at = field.key.span().start;
                                let line = self.line(at);
                                let detail = format!(
                                    "extracted by {request}, {} line {line}{}",
                                    self.relative,
                                    if all { " (list: all matches)" } else { "" }
                                );
                                self.add(name, all, detail, at);
                            }
                        }
                        ("variables", Expression::ObjectExpression(variables)) => {
                            for field in &variables.properties {
                                let ObjectPropertyKind::ObjectProperty(field) = field else {
                                    continue;
                                };
                                let Some(name) = key_name(field) else {
                                    continue;
                                };
                                let value = field.value.without_parentheses();
                                let shown = match value {
                                    Expression::StringLiteral(v) => {
                                        Some(v.value.as_str().unwrap_or_default().to_owned())
                                    }
                                    Expression::NumericLiteral(_) => self
                                        .source
                                        .get(value.span().start as usize..value.span().end as usize)
                                        .map(str::to_owned),
                                    Expression::BooleanLiteral(v) => Some(v.value.to_string()),
                                    _ => None,
                                };
                                let tail = match shown {
                                    Some(v) if v.chars().count() <= SHOWN_VALUE => {
                                        format!(" = {v}")
                                    }
                                    _ => String::new(),
                                };
                                self.add(
                                    name.clone(),
                                    false,
                                    format!("profile variable {name}{tail}"),
                                    field.key.span().start,
                                );
                            }
                        }
                        _ => {}
                    }
                }
                AstKind::ObjectExpression(object) => {
                    // Columns a CSV source names: next to its `file`, or in the options of `csv("file", { … })`.
                    let Some(Expression::ArrayExpression(columns)) =
                        property_of(object, "variables")
                    else {
                        return;
                    };
                    let mut file = self.text(property_of(object, "file"));
                    if file.is_none() {
                        if let Some(call) = self.calls.last() {
                            let is_options = matches!(call.arguments.get(1), Some(Argument::ObjectExpression(o)) if o.span == object.span);
                            if is_options
                                && matches!(&call.callee, Expression::Identifier(i) if i.name == "csv")
                            {
                                file = self
                                    .text(call.arguments.first().and_then(|a| a.as_expression()));
                            }
                        }
                    }
                    let Some(file) = file else { return };
                    for element in &columns.elements {
                        let expression = element.as_expression();
                        if let Some(name) = self.text(expression) {
                            let at = expression.map_or(0, |e| e.span().start);
                            self.add(name, false, format!("CSV column of {file}"), at);
                        }
                    }
                }
                AstKind::AssignmentExpression(assignment) => {
                    let is_vars = |e: &Expression| matches!(e, Expression::StaticMemberExpression(m) if m.property.name == "vars");
                    let found = match &assignment.left {
                        AssignmentTarget::StaticMemberExpression(m) if is_vars(&m.object) => {
                            Some((m.property.name.to_string(), m.property.span.start))
                        }
                        AssignmentTarget::ComputedMemberExpression(m) if is_vars(&m.object) => {
                            match &m.expression {
                                Expression::StringLiteral(v) => Some((
                                    v.value.as_str().unwrap_or_default().to_owned(),
                                    m.expression.span().start,
                                )),
                                _ => None,
                            }
                        }
                        _ => None,
                    };
                    if let Some((name, at)) = found {
                        let line = self.line(at);
                        self.add(
                            name,
                            false,
                            format!("assigned in code, {} line {line}", self.relative),
                            at,
                        );
                    }
                }
                _ => {}
            }
        }
        fn leave_node(&mut self, kind: AstKind<'a>) {
            if matches!(kind, AstKind::CallExpression(_)) {
                self.calls.pop();
            }
        }
    }
    // Most of a large recorded flow names no variable: skip files without the words.
    if !source.contains("extract") && !source.contains("variables") && !source.contains("vars") {
        return Vec::new();
    }
    let allocator = Allocator::default();
    let parsed = Parser::new(
        &allocator,
        source,
        SourceType::from_path(relative).unwrap_or(SourceType::ts()),
    )
    .parse();
    let mut scan = Scan {
        source,
        relative,
        line_starts: Vec::new(),
        calls: Vec::new(),
        out: Vec::new(),
    };
    scan.visit_program(&parsed.program);
    scan.out.sort_by_key(|item| item.pos);
    scan.out
}

/// How many descriptions of a name are written out before "and N more".
const SHOWN_SOURCES: usize = 3;

/// A declaration of `KnownVars` and `ListVars` for the given sources (path in the project and
/// text): a name an extractor with `which: "all"` writes is `string[]` in `ListVars`, or
/// `string | string[]` when another source writes the same name as text; every other name is
/// `string` in `KnownVars`. Each has a comment that says where it comes from. Studio's language
/// service builds the same declaration.
pub fn vars_declaration<'s>(sources: impl IntoIterator<Item = (&'s str, &'s str)>) -> String {
    let mut sources: Vec<(&str, &str)> = sources.into_iter().collect();
    sources.sort_by(|a, b| a.0.cmp(b.0));
    // name -> (all matches, text, descriptions)
    let mut kinds: BTreeMap<String, (bool, bool, Vec<String>)> = BTreeMap::new();
    for (path, source) in sources {
        for item in scan_vars(path, source) {
            let kind = kinds.entry(item.name).or_default();
            if item.all {
                kind.0 = true
            } else {
                kind.1 = true
            }
            if !kind.2.contains(&item.detail) {
                kind.2.push(item.detail);
            }
        }
    }
    let member = |name: &str, ty: &str, details: &[String]| {
        let mut shown = details
            .iter()
            .take(SHOWN_SOURCES)
            .cloned()
            .collect::<Vec<_>>()
            .join("; ");
        if details.len() > SHOWN_SOURCES {
            shown.push_str(&format!("; and {} more", details.len() - SHOWN_SOURCES));
        }
        format!(
            "        /** {shown} */\n        {}: {ty};\n",
            serde_json::to_string(name).unwrap()
        )
    };
    let (mut known, mut lists) = (String::new(), String::new());
    for (name, (all, text, details)) in &kinds {
        if *all {
            lists.push_str(&member(
                name,
                if *text {
                    "string | string[]"
                } else {
                    "string[]"
                },
                details,
            ));
        } else {
            known.push_str(&member(name, "string", details));
        }
    }
    format!(
        "{VARS_MARKER}\n// `bt init-types` writes it and `bt check --typecheck` refreshes it; do not edit.\ndeclare module \"breaktest\" {{\n    interface KnownVars {{\n{known}    }}\n    interface ListVars {{\n{lists}    }}\n}}\n"
    )
}

/// `vars_declaration` of the TypeScript and JavaScript files under `root`, without
/// declarations and `node_modules`; paths are relative to `root`, with `/`.
pub fn vars_declaration_of(root: &Path) -> String {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries {
            if path.is_symlink() {
                continue;
            }
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if path.is_dir() {
                if name != "node_modules"
                    && !crate::stored_result_entry(root, &path)
                    && !name.starts_with('.')
                {
                    walk(root, &path, out);
                }
            } else if [".ts", ".mts", ".cts", ".js", ".mjs", ".cjs"]
                .iter()
                .any(|e| name.ends_with(e))
                && !name.contains(".d.")
            {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    let relative = path
                        .strip_prefix(root)
                        .unwrap_or(&path)
                        .components()
                        .map(|c| c.as_os_str().to_string_lossy())
                        .collect::<Vec<_>>()
                        .join("/");
                    out.push((relative, text));
                }
            }
        }
    }
    let mut files = Vec::new();
    walk(root, root, &mut files);
    vars_declaration(files.iter().map(|(p, t)| (p.as_str(), t.as_str())))
}

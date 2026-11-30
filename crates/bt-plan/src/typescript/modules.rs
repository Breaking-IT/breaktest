//! The import graph: each local module read, transpiled and wrapped as a factory of the bundle.

use super::instrument::transpile;
use super::{CachedModule, ModuleCache, ModuleSource, diagnostic, hash};
use crate::ts_syntax::quote as q;
use crate::{Diagnostic, load::Buffers};
use oxc_allocator::Allocator;
use oxc_ast::ast::{Declaration, ImportDeclarationSpecifier, Statement, StringLiteral};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

pub(super) struct Builder<'c> {
    pub(super) cache: Option<&'c mut ModuleCache>,
    pub(super) root: PathBuf,
    /// The configuration: the modules it imports are part of the project, read or not.
    pub(super) entry: PathBuf,
    pub(super) buffers: Buffers,
    pub(super) files: BTreeMap<String, ModuleSource>,
    pub(super) visiting: HashSet<PathBuf>,
    pub(super) wrappers: BTreeMap<String, String>,
    /// The source line of each line of a module's wrapped code (`lines.rs`).
    pub(super) lines: BTreeMap<String, Vec<u32>>,
}
impl Builder<'_> {
    pub(super) fn module(&mut self, path: &Path) -> Result<String, Diagnostic> {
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
        if source.len() > 32 * 1024 * 1024 {
            return Err(diagnostic(
                &path,
                "ts-source-size",
                "module exceeds 32 MiB source limit",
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
                self.lines.insert(id.clone(), cached.lines);
                self.visiting.remove(&path);
                return Ok(id);
            }
        }
        let mut imports = Vec::new();
        let (code, map, calls, assets, browser) = transpile(&path, &source, &id)?;
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, &code, SourceType::mjs()).parse();
        let mut edits = Vec::new();
        let mut exports = String::new();
        for statement in &parsed.program.body {
            match statement {
                Statement::ImportDeclaration(d) => {
                    let dependency = self.import(&path, &d.source, &mut imports)?;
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
                    let dep = self.import(&path, &d.source, &mut imports)?;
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
                    let dep = self.import(&path, &d.source, &mut imports)?;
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
        // TypeScript drops an import whose bindings are not read; the configuration's imports
        // stay, so a flow it imports belongs to the project without a test running it.
        if path == self.entry {
            let written: HashSet<String> = imports.iter().map(|(spec, _)| spec.clone()).collect();
            for spec in value_imports(&path, &source) {
                if written.contains(&spec) || self.find(&path, &spec).is_none() {
                    continue;
                }
                let dependency = self.dependency(&path, &spec)?;
                exports.push_str(&format!("require({});\n", q(&dependency)));
                imports.push((spec, dependency));
            }
        }
        let lines = super::lines::wrapped_lines(&code, &edits, &map);
        let mut wrapped = code.clone();
        for (start, end, replacement) in edits.into_iter().rev() {
            wrapped.replace_range(start..end, &replacement);
        }
        wrapped.push('\n');
        wrapped.push_str(&exports);
        self.wrappers.insert(id.clone(), wrapped);
        self.lines.insert(id.clone(), lines);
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
                browser,
                imports: imports
                    .iter()
                    .filter(|(_, dependency)| dependency != "breaktest")
                    .map(|(_, dependency)| dependency.clone())
                    .collect(),
            },
        );
        if let Some(c) = self.cache.as_deref_mut() {
            c.entries.insert(
                id.clone(),
                CachedModule {
                    module: self.files[&id].clone(),
                    wrapper: self.wrappers[&id].clone(),
                    lines: self.lines[&id].clone(),
                    imports,
                },
            );
        }
        self.visiting.remove(&path);
        Ok(id)
    }
    /// The module `source` names, noted in `imports` with the name it was imported by.
    fn import(
        &mut self,
        from: &Path,
        source: &StringLiteral,
        imports: &mut Vec<(String, String)>,
    ) -> Result<String, Diagnostic> {
        let spec = source.value.as_str().unwrap_or_default();
        let dependency = self.dependency(from, spec)?;
        imports.push((spec.to_owned(), dependency.clone()));
        Ok(dependency)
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
        let path = self.find(from, spec).ok_or_else(|| {
            diagnostic(
                from,
                "ts-import",
                format!("cannot resolve local import {spec:?}"),
            )
        })?;
        self.module(&path)
    }
    /// The file a relative import `spec` of `from` names, if there is one.
    fn find(&self, from: &Path, spec: &str) -> Option<PathBuf> {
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
        candidates
            .into_iter()
            .find(|p| self.buffers.contains_key(p) || crate::archive::is_file(p))
    }
}

/// The relative modules `source` imports values from, as written: not `import type`, and not an
/// import of only `type` names.
fn value_imports(path: &Path, source: &str) -> Vec<String> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, super::source_type(path)).parse();
    parsed
        .program
        .body
        .iter()
        .filter_map(|statement| match statement {
            Statement::ImportDeclaration(d) if d.import_kind.is_value() => Some(d),
            _ => None,
        })
        .filter(|d| {
            d.specifiers.as_ref().is_none_or(|specifiers| {
                specifiers.is_empty()
                    || specifiers.iter().any(|s| match s {
                        ImportDeclarationSpecifier::ImportSpecifier(s) => s.import_kind.is_value(),
                        _ => true,
                    })
            })
        })
        .filter_map(|d| d.source.value.as_str().map(str::to_owned))
        .filter(|spec| spec.starts_with("./") || spec.starts_with("../"))
        .collect()
}

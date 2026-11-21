//! Which recordings a project's requests name, read from the source without running it.
//!
//! A request names a recording with a literal `id` (or its old name `rec`) in its options. A
//! spread inside `headers`, `query` or `json` cannot add an `id`, so it does not matter here;
//! what can hide one is at the level of the options object itself: options passed as a value
//! that is not a constant object, a spread of such a value, a computed key, or an `id` that is
//! not a string literal. Constant objects (`const common = { id: "x", ... }`, in the module or
//! imported from another module of the project) are read through.
use super::Project;
use oxc_allocator::Allocator;
use oxc_ast::AstKind;
use oxc_ast::ast::{
    Argument, AssignmentTarget, Expression, ImportDeclarationSpecifier, ObjectPropertyKind,
    Program, PropertyKind, SimpleAssignmentTarget,
};
use oxc_ast_visit::Visit;
use oxc_parser::Parser;
use oxc_semantic::{Scoping, SemanticBuilder, SymbolId};
use oxc_span::{GetSpan, SourceType, Span};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The recordings a project names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecordingUses {
    /// The ids, once per request that names one, in source order.
    pub ids: Vec<String>,
    /// Requests whose id cannot be known without running the project, as
    /// `file:line:column: why`. While there are any, no recording is known to be unused.
    pub uncertain: Vec<String>,
}

impl RecordingUses {
    /// Whether `ids` is every id the project can name.
    pub fn certain(&self) -> bool {
        self.uncertain.is_empty()
    }
    /// Why the recordings in use are not known, naming the requests (at most five).
    pub fn reason(&self) -> String {
        let mut text = String::from("the recordings in use are not known for sure: ");
        let shown: Vec<&str> = self.uncertain.iter().take(5).map(String::as_str).collect();
        text.push_str(&shown.join("; "));
        if self.uncertain.len() > 5 {
            text.push_str(&format!("; and {} more", self.uncertain.len() - 5));
        }
        text.push_str(". Write the `id` as a string literal in the request's options");
        text
    }
}

/// The methods of a VU that send a request.
const REQUEST_METHODS: [&str; 8] = [
    "get", "post", "put", "patch", "delete", "head", "options", "request",
];

struct Module<'a> {
    path: &'a str,
    source: &'a str,
    /// `const` bindings with their value, unless properties of them are assigned.
    constants: HashMap<SymbolId, &'a Expression<'a>>,
    /// Constants at the top of the module, by name (what another module can import).
    top: HashMap<String, SymbolId>,
    /// Imported bindings: the module (index) and the name it exports.
    imports: HashMap<SymbolId, (usize, String)>,
    /// Request calls: where, and their options argument (None: none given; Some(None): the
    /// arguments are spread, so the options cannot be found).
    requests: Vec<(u32, Option<Option<&'a Expression<'a>>>)>,
}

struct Collect<'a, 's> {
    scoping: &'s Scoping,
    module: Module<'a>,
    mutated: HashSet<SymbolId>,
    specs: Vec<(SymbolId, String, String)>,
}

impl<'a> Collect<'a, '_> {
    fn symbol(&self, expression: &Expression<'a>) -> Option<SymbolId> {
        match expression.get_inner_expression() {
            Expression::Identifier(id) => id
                .reference_id
                .get()
                .and_then(|r| self.scoping.get_reference(r).symbol_id()),
            _ => None,
        }
    }
}

impl<'a> Visit<'a> for Collect<'a, '_> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        match kind {
            AstKind::VariableDeclaration(declaration) if declaration.kind.is_const() => {
                for declarator in &declaration.declarations {
                    let (Some(binding), Some(init)) =
                        (declarator.id.get_binding_identifier(), &declarator.init)
                    else {
                        continue;
                    };
                    let Some(symbol) = binding.symbol_id.get() else {
                        continue;
                    };
                    self.module.constants.insert(symbol, init);
                    if self.scoping.symbol_scope_id(symbol) == self.scoping.root_scope_id() {
                        self.module.top.insert(binding.name.to_string(), symbol);
                    }
                }
            }
            AstKind::ImportDeclaration(import) => {
                for specifier in import.specifiers.iter().flatten() {
                    if let ImportDeclarationSpecifier::ImportSpecifier(specifier) = specifier
                        && let Some(symbol) = specifier.local.symbol_id.get()
                    {
                        self.specs.push((
                            symbol,
                            import.source.value.as_str().unwrap_or_default().to_owned(),
                            specifier.imported.name().to_string(),
                        ));
                    }
                }
            }
            // `options.id = ...` changes a constant object: it is not read through.
            AstKind::AssignmentExpression(assignment) => {
                let object = match &assignment.left {
                    AssignmentTarget::StaticMemberExpression(member) => Some(&member.object),
                    AssignmentTarget::ComputedMemberExpression(member) => Some(&member.object),
                    _ => None,
                };
                if let Some(symbol) = object.and_then(|o| self.symbol(o)) {
                    self.mutated.insert(symbol);
                }
            }
            AstKind::UpdateExpression(update) => {
                if let SimpleAssignmentTarget::StaticMemberExpression(member) = &update.argument
                    && let Some(symbol) = self.symbol(&member.object)
                {
                    self.mutated.insert(symbol);
                }
            }
            AstKind::CallExpression(call) => {
                let Expression::StaticMemberExpression(member) = &call.callee else {
                    return;
                };
                let method = member.property.name.as_str();
                if !matches!(method, "wsConnect" | "sseConnect")
                    && !REQUEST_METHODS.contains(&method)
                {
                    return;
                }
                // Requests on a receiver the loader does not know as a VU (an untyped helper
                // parameter) count too: over-counting only keeps a recording.
                let index = if matches!(method, "wsConnect" | "sseConnect") {
                    0
                } else if method == "request" {
                    2
                } else {
                    1
                };
                let spread = call
                    .arguments
                    .iter()
                    .take(index + 1)
                    .any(|a| matches!(a, Argument::SpreadElement(_)));
                let options = if spread {
                    Some(None)
                } else {
                    call.arguments.get(index).map(|a| a.as_expression())
                };
                self.module.requests.push((call.span.start, options));
            }
            _ => {}
        }
    }
}

struct Reader<'a> {
    modules: Vec<Module<'a>>,
    scopings: Vec<&'a Scoping>,
}

impl<'a> Reader<'a> {
    fn text(&self, module: usize, span: Span) -> String {
        let text = self.modules[module]
            .source
            .get(span.start as usize..span.end as usize)
            .unwrap_or("");
        let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.chars().count() > 48 {
            format!("{}…", text.chars().take(47).collect::<String>())
        } else {
            text
        }
    }
    /// The constant object a binding stands for: its module and value.
    fn constant(
        &self,
        module: usize,
        expression: &Expression<'a>,
    ) -> Option<(usize, &'a Expression<'a>)> {
        let Expression::Identifier(id) = expression.get_inner_expression() else {
            return None;
        };
        let symbol = id
            .reference_id
            .get()
            .and_then(|r| self.scopings[module].get_reference(r).symbol_id())?;
        if let Some(value) = self.modules[module].constants.get(&symbol) {
            return Some((module, value));
        }
        let (other, name) = self.modules[module].imports.get(&symbol)?;
        let symbol = self.modules[*other].top.get(name)?;
        self.modules[*other]
            .constants
            .get(symbol)
            .map(|value| (*other, *value))
    }
    /// The ids an options object can carry, or why they cannot be known.
    fn ids(
        &self,
        module: usize,
        expression: &Expression<'a>,
        depth: usize,
        out: &mut Vec<String>,
    ) -> Result<(), String> {
        if depth > 32 {
            return Err("its options are nested too deeply to read".into());
        }
        let expression = expression.get_inner_expression();
        let object = match expression {
            Expression::ObjectExpression(object) => object,
            Expression::Identifier(_) => {
                let Some((other, value)) = self.constant(module, expression) else {
                    return Err(format!(
                        "its options `{}` are not a constant object",
                        self.text(module, expression.span())
                    ));
                };
                return self.ids(other, value, depth + 1, out).map_err(|why| {
                    if matches!(
                        value.get_inner_expression(),
                        Expression::ObjectExpression(_)
                    ) {
                        why
                    } else {
                        format!(
                            "its options `{}` are not a constant object",
                            self.text(module, expression.span())
                        )
                    }
                });
            }
            _ => {
                return Err(format!(
                    "its options `{}` are not written as an object",
                    self.text(module, expression.span())
                ));
            }
        };
        for property in &object.properties {
            match property {
                ObjectPropertyKind::SpreadProperty(spread) => {
                    let argument = spread.argument.get_inner_expression();
                    let readable = match argument {
                        Expression::ObjectExpression(_) => true,
                        _ => self.constant(module, argument).is_some_and(|(_, v)| {
                            matches!(v.get_inner_expression(), Expression::ObjectExpression(_))
                        }),
                    };
                    if !readable {
                        return Err(format!(
                            "its options spread `...{}`, which is not a constant object",
                            self.text(module, argument.span())
                        ));
                    }
                    self.ids(module, argument, depth + 1, out)?;
                }
                ObjectPropertyKind::ObjectProperty(property) => {
                    let Some(key) = property.key.static_name() else {
                        return Err(format!(
                            "its options have the computed key `[{}]`",
                            self.text(module, property.key.span())
                        ));
                    };
                    let key = key.as_str().unwrap_or_default().to_owned();
                    let key = key.as_str();
                    if key == "__proto__" && !property.computed {
                        return Err("its options set `__proto__`".into());
                    }
                    if key != "id" && key != "rec" {
                        continue;
                    }
                    if property.kind != PropertyKind::Init || property.method {
                        return Err(format!("its `{key}` is not a plain value"));
                    }
                    match property.value.get_inner_expression() {
                        Expression::StringLiteral(value) => {
                            out.push(value.value.as_str().unwrap_or_default().to_owned())
                        }
                        Expression::TemplateLiteral(template)
                            if template.expressions.is_empty() =>
                        {
                            out.push(
                                template
                                    .quasis
                                    .first()
                                    .and_then(|q| q.value.cooked.as_ref())
                                    .map(|c| c.as_str().unwrap_or_default().to_owned())
                                    .unwrap_or_default(),
                            )
                        }
                        other => {
                            return Err(format!(
                                "its `{key}: {}` is not a string literal",
                                self.text(module, other.span())
                            ));
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// The module a relative import names, among the project's modules (paths relative to `root`).
fn resolve_import(
    root: &Path,
    from: &str,
    spec: &str,
    paths: &HashMap<PathBuf, usize>,
) -> Option<usize> {
    if !spec.starts_with("./") && !spec.starts_with("../") {
        return None;
    }
    let base = crate::load::normalise(&root.join(from).parent()?.join(spec));
    let mut candidates = vec![base.clone()];
    for ext in ["ts", "mts", "js", "mjs"] {
        candidates.push(PathBuf::from(format!("{}.{ext}", base.display())));
    }
    candidates.push(base.join("index.ts"));
    candidates.push(base.join("index.js"));
    if base.extension().is_some_and(|e| e == "js") {
        candidates.push(base.with_extension("ts"));
    }
    candidates.iter().find_map(|c| paths.get(c).copied())
}

pub(super) fn recording_uses(project: &Project) -> RecordingUses {
    let allocators: Vec<Allocator> = project.files.iter().map(|_| Allocator::default()).collect();
    let programs: Vec<Program> = project
        .files
        .iter()
        .zip(&allocators)
        .map(|(module, allocator)| {
            Parser::new(
                allocator,
                &module.source,
                SourceType::from_path(&module.path).unwrap_or(SourceType::ts()),
            )
            .parse()
            .program
        })
        .collect();
    let scopings: Vec<Scoping> = programs
        .iter()
        .map(|program| {
            SemanticBuilder::new()
                .build(program)
                .semantic
                .into_scoping()
        })
        .collect();
    let paths: HashMap<PathBuf, usize> = project
        .files
        .iter()
        .enumerate()
        .map(|(i, m)| (crate::load::normalise(&project.root.join(&m.path)), i))
        .collect();
    let mut modules = Vec::new();
    for (index, program) in programs.iter().enumerate() {
        let file = &project.files[index];
        let mut collect = Collect {
            scoping: &scopings[index],
            module: Module {
                path: &file.path,
                source: &file.source,
                constants: HashMap::new(),
                top: HashMap::new(),
                imports: HashMap::new(),
                requests: vec![],
            },
            mutated: HashSet::new(),
            specs: vec![],
        };
        collect.visit_program(program);
        let mut module = collect.module;
        for symbol in &collect.mutated {
            module.constants.remove(symbol);
        }
        for (symbol, spec, name) in collect.specs {
            if let Some(other) = resolve_import(&project.root, &file.path, &spec, &paths) {
                module.imports.insert(symbol, (other, name));
            }
        }
        modules.push(module);
    }
    let reader = Reader {
        modules,
        scopings: scopings.iter().collect(),
    };
    let mut uses = RecordingUses::default();
    for (index, module) in reader.modules.iter().enumerate() {
        for (start, options) in &module.requests {
            let found = match options {
                None => Ok(()),
                Some(None) => Err("its arguments are spread".to_owned()),
                Some(Some(options)) => reader.ids(index, options, 0, &mut uses.ids),
            };
            if let Err(why) = found {
                let before = &module.source[..(*start as usize).min(module.source.len())];
                let line = before.bytes().filter(|b| *b == b'\n').count() + 1;
                let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
                uses.uncertain
                    .push(format!("{}:{line}:{column}: {why}", module.path));
            }
        }
    }
    uses
}

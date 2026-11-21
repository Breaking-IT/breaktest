//! Symbol-based host receiver recognition. Ordinary objects named `vu` are not hosts.
use oxc_ast::{AstKind, ast::*};
use oxc_ast_visit::Visit;
use oxc_semantic::{Scoping, SymbolId};
use std::collections::{HashMap, HashSet};

pub(super) struct Bindings<'s> {
    scope: &'s Scoping,
    hosts: HashMap<SymbolId, String>,
    namespaces: HashSet<SymbolId>,
    vu: HashSet<SymbolId>,
    functions: HashMap<SymbolId, Vec<SymbolId>>,
}
impl<'s> Bindings<'s> {
    pub fn discover<'a>(program: &Program<'a>, scope: &'s Scoping) -> Self {
        let mut this = Self {
            scope,
            hosts: HashMap::new(),
            namespaces: HashSet::new(),
            vu: HashSet::new(),
            functions: HashMap::new(),
        };
        // Imports, named callbacks, aliases and nested background callbacks may occur in
        // any declaration order. Fixed point is bounded by the module's symbol count.
        loop {
            let before = (
                this.hosts.len(),
                this.namespaces.len(),
                this.vu.len(),
                this.functions.len(),
            );
            this.visit_program(program);
            if before
                == (
                    this.hosts.len(),
                    this.namespaces.len(),
                    this.vu.len(),
                    this.functions.len(),
                )
            {
                break;
            }
        }
        this
    }
    fn symbol(&self, expr: &Expression<'_>) -> Option<SymbolId> {
        match expr.get_inner_expression() {
            Expression::Identifier(id) => id
                .reference_id
                .get()
                .and_then(|r| self.scope.get_reference(r).symbol_id()),
            _ => None,
        }
    }
    pub fn known_vu(&self, expr: &Expression<'_>) -> bool {
        self.symbol(expr).is_some_and(|id| self.vu.contains(&id))
    }
    pub fn is_vu(&self, expr: &Expression<'_>) -> bool {
        self.symbol(expr)
            .is_some_and(|id| self.vu.contains(&id) && !self.scope.symbol_is_mutated(id))
    }
    pub fn host(&self, expr: &Expression<'_>, name: &str) -> bool {
        if let Some(id) = self.symbol(expr) {
            return self.hosts.get(&id).is_some_and(|n| n == name);
        }
        if let Expression::StaticMemberExpression(member) = expr.get_inner_expression() {
            return member.property.name == name
                && self
                    .symbol(&member.object)
                    .is_some_and(|id| self.namespaces.contains(&id));
        }
        false
    }
    fn params(params: &FormalParameters<'_>) -> Vec<SymbolId> {
        params
            .items
            .iter()
            .filter_map(|p| {
                p.pattern
                    .get_binding_identifier()
                    .and_then(|id| id.symbol_id.get())
            })
            .collect()
    }
    fn callback(&mut self, expr: &Expression<'_>) {
        let params = match expr.get_inner_expression() {
            Expression::ArrowFunctionExpression(f) => Self::params(&f.params),
            Expression::FunctionExpression(f) => Self::params(&f.params),
            other => self
                .symbol(other)
                .and_then(|s| self.functions.get(&s).cloned())
                .unwrap_or_default(),
        };
        if let Some(first) = params.first() {
            self.vu.insert(*first);
        }
    }
}
impl<'a> Visit<'a> for Bindings<'_> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        match kind {
            AstKind::ImportDeclaration(import) if import.source.value == "breaktest" => {
                for item in import.specifiers.iter().flatten() {
                    match item {
                        ImportDeclarationSpecifier::ImportSpecifier(s) => {
                            if let Some(id) = s.local.symbol_id.get() {
                                self.hosts.insert(id, s.imported.name().to_string());
                            }
                        }
                        ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                            if let Some(id) = s.local.symbol_id.get() {
                                self.namespaces.insert(id);
                            }
                        }
                        _ => {}
                    }
                }
            }
            AstKind::Function(f) => {
                if let Some(id) = f.id.as_ref().and_then(|i| i.symbol_id.get()) {
                    self.functions.insert(id, Self::params(&f.params));
                }
            }
            AstKind::VariableDeclarator(v) => {
                if let (Some(id), Some(init)) = (
                    v.id.get_binding_identifier()
                        .and_then(|i| i.symbol_id.get()),
                    &v.init,
                ) {
                    if !self.scope.symbol_is_mutated(id) {
                        if self.is_vu(init) {
                            self.vu.insert(id);
                        }
                        match init.get_inner_expression() {
                            Expression::ArrowFunctionExpression(f) => {
                                self.functions.insert(id, Self::params(&f.params));
                            }
                            Expression::FunctionExpression(f) => {
                                self.functions.insert(id, Self::params(&f.params));
                            }
                            _ => {}
                        }
                    }
                }
            }
            AstKind::FormalParameter(p) => {
                if let Some(annotation) = &p.type_annotation {
                    if let TSType::TSTypeReference(reference) = &annotation.type_annotation {
                        let is_vu = match &reference.type_name {
                            TSTypeName::IdentifierReference(id) => id
                                .reference_id
                                .get()
                                .and_then(|r| self.scope.get_reference(r).symbol_id())
                                .is_some_and(|s| self.hosts.get(&s).is_some_and(|n| n == "VU")),
                            _ => false,
                        };
                        if is_vu {
                            if let Some(id) = p
                                .pattern
                                .get_binding_identifier()
                                .and_then(|i| i.symbol_id.get())
                            {
                                self.vu.insert(id);
                            }
                        }
                    }
                }
            }
            AstKind::CallExpression(call) => {
                if self.host(&call.callee, "flow") {
                    if let Some(arg) = call.arguments.get(1).and_then(Argument::as_expression) {
                        self.callback(arg);
                    }
                    if let Some(Argument::ObjectExpression(options)) = call.arguments.first() {
                        for property in &options.properties {
                            if let ObjectPropertyKind::ObjectProperty(p) = property {
                                if p.key.is_specific_static_name("setup")
                                    || p.key.is_specific_static_name("teardown")
                                {
                                    self.callback(&p.value);
                                }
                            }
                        }
                    }
                } else if let Expression::StaticMemberExpression(member) = &call.callee {
                    if self.is_vu(&member.object)
                        && member.property.name == "wsConnect"
                        && let Some(Argument::ObjectExpression(options)) = call.arguments.first()
                    {
                        for property in &options.properties {
                            if let ObjectPropertyKind::ObjectProperty(property) = property
                                && property.key.is_specific_static_name("on")
                                && let Expression::ArrayExpression(handlers) = &property.value
                            {
                                for handler in &handlers.elements {
                                    if let ArrayExpressionElement::ObjectExpression(handler) =
                                        handler
                                    {
                                        for field in &handler.properties {
                                            if let ObjectPropertyKind::ObjectProperty(field) = field
                                                && field.key.is_specific_static_name("handle")
                                            {
                                                self.callback(&field.value);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if self.is_vu(&member.object) && member.property.name == "background" {
                        if let Some(arg) = call.arguments.get(1).and_then(Argument::as_expression) {
                            self.callback(arg);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

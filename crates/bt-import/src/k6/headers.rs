//! Identify header dictionaries from their request parameter position, including batch entries.
use bt_plan::ts_syntax::quote;
use oxc_ast::{AstKind, ast::*};
use oxc_semantic::{Semantic, SymbolId};
use oxc_span::GetSpan;
use std::collections::{HashMap, HashSet};

fn field<'a>(object: &'a ObjectExpression<'a>, key: &str) -> Option<&'a Expression<'a>> {
    object.properties.iter().find_map(|prop| {
        let ObjectPropertyKind::ObjectProperty(p) = prop else {
            return None;
        };
        (!p.computed && p.key.static_name().is_some_and(|name| name == key)).then_some(&p.value)
    })
}

#[derive(Default)]
pub(super) struct Headers {
    pub constants: HashSet<SymbolId>,
    pub edits: Vec<(usize, usize, String)>,
}

impl Headers {
    pub fn collect(semantic: &Semantic) -> Self {
        let mut result = Self::default();
        let mut refs: HashMap<SymbolId, HashSet<u32>> = HashMap::new();
        let mut params = |expr: &Expression| {
            let Expression::ObjectExpression(options) = expr else {
                return;
            };
            match field(options, "headers") {
                Some(Expression::ObjectExpression(headers)) => result.quote_keys(headers),
                Some(Expression::Identifier(id)) => {
                    let reference = semantic
                        .scoping()
                        .get_reference(id.reference_id.get().unwrap());
                    if let Some(symbol) = reference.symbol_id() {
                        refs.entry(symbol).or_default().insert(id.span.start);
                    }
                }
                _ => {}
            }
        };
        for node in semantic.nodes().iter() {
            let AstKind::CallExpression(c) = node.kind() else {
                continue;
            };
            let Expression::StaticMemberExpression(m) = &c.callee else {
                continue;
            };
            if !matches!(&m.object,Expression::Identifier(id) if id.name == "http") {
                continue;
            }
            match m.property.name.as_str() {
                "batch" => {
                    if let Some(Argument::ArrayExpression(entries)) = c.arguments.first() {
                        for entry in &entries.elements {
                            let options = match entry {
                                ArrayExpressionElement::ObjectExpression(item) => {
                                    field(item, "params")
                                }
                                ArrayExpressionElement::ArrayExpression(tuple) => tuple
                                    .elements
                                    .get(3)
                                    .and_then(ArrayExpressionElement::as_expression),
                                _ => None,
                            };
                            if let Some(options) = options {
                                params(options);
                            }
                        }
                    }
                }
                method => {
                    let index = if matches!(method, "get" | "head") {
                        1
                    } else {
                        2
                    };
                    if let Some(options) = c.arguments.get(index).and_then(Argument::as_expression)
                    {
                        params(options);
                    }
                }
            }
        }
        for node in semantic.nodes().iter() {
            let AstKind::VariableDeclarator(d) = node.kind() else {
                continue;
            };
            let (Some(id), Some(Expression::ObjectExpression(headers))) =
                (d.id.get_binding_identifier(), &d.init)
            else {
                continue;
            };
            let symbol = id.symbol_id.get().unwrap();
            let Some(uses) = refs.get(&symbol) else {
                continue;
            };
            result.quote_keys(headers);
            if semantic.scoping().symbol_flags(symbol).is_const_variable()
                && semantic.scoping().get_resolved_references(symbol).all(|r| uses.contains(&semantic.nodes().get_node(r.node_id()).kind().span().start))
                && headers.properties.iter().all(|p| matches!(p,ObjectPropertyKind::ObjectProperty(p) if !p.computed && matches!(p.value,Expression::StringLiteral(_)))) {
                result.constants.insert(symbol);
            }
        }
        result
    }

    fn quote_keys(&mut self, object: &ObjectExpression) {
        for prop in &object.properties {
            let ObjectPropertyKind::ObjectProperty(p) = prop else {
                continue;
            };
            if p.computed {
                continue;
            }
            let Some(key) = p.key.static_name() else {
                continue;
            };
            let Some(name) = key.as_js_str().as_str() else {
                continue;
            };
            let span = p.key.span();
            let start = span.start as usize;
            if p.shorthand {
                self.edits
                    .push((start, start, format!("{}: ", quote(name))));
            } else {
                self.edits.push((start, span.end as usize, quote(name)));
            }
        }
    }
}

//! k6 and Playwright emit TypeScript directly. Inspect request arguments in the converted
//! code, never arbitrary objects (a payload or response can also contain "traceparent").
use crate::Traceparent;
use oxc_allocator::Allocator;
use oxc_ast::{AstKind, ast::*};
use oxc_parser::Parser;
use oxc_semantic::Semantic;
use oxc_span::{GetSpan, SourceType};

fn field<'a>(expr: &'a Expression<'a>, name: &str) -> Option<&'a ObjectProperty<'a>> {
    let Expression::ObjectExpression(obj) = expr.get_inner_expression() else {
        return None;
    };
    obj.properties.iter().find_map(|p| match p {
        ObjectPropertyKind::ObjectProperty(p)
            if !p.computed && p.key.static_name().is_some_and(|k| k == name) =>
        {
            Some(&**p)
        }
        _ => None,
    })
}

fn dictionary<'a>(
    expr: &'a Expression<'a>,
    sem: &Semantic<'a>,
) -> Option<&'a ObjectExpression<'a>> {
    match expr.get_inner_expression() {
        Expression::ObjectExpression(obj) => Some(obj),
        Expression::Identifier(id) => {
            let scope = sem.scoping();
            let symbol = scope.get_reference(id.reference_id.get()?).symbol_id()?;
            let AstKind::VariableDeclarator(decl) =
                sem.nodes().kind(scope.symbol_declaration(symbol))
            else {
                return None;
            };
            let Expression::ObjectExpression(obj) = decl.init.as_ref()?.get_inner_expression()
            else {
                return None;
            };
            // Use literal initializers for detection only. The object can still be mutated.
            let literal = obj.properties.iter().all(|p| {
                matches!(p, ObjectPropertyKind::ObjectProperty(p)
                    if !p.computed && matches!(p.value, Expression::StringLiteral(_)))
            });
            (scope.symbol_flags(symbol).is_const_variable() && literal).then_some(obj)
        }
        _ => None,
    }
}

pub(crate) fn apply(
    source: &mut String,
    groups: &bt_codegen::TraceGroups,
    mut ask: impl FnMut() -> Traceparent,
) -> Result<(), String> {
    if !source
        .as_bytes()
        .windows(11)
        .any(|s| s.eq_ignore_ascii_case(b"traceparent"))
    {
        return Ok(());
    }
    let allocator = Allocator::default();
    let program = allocator.alloc(
        Parser::new(&allocator, source, SourceType::ts())
            .parse()
            .program,
    );
    let sem = oxc_semantic::SemanticBuilder::new()
        .with_build_nodes(true)
        .build(program)
        .semantic;
    let mut edits = Vec::new();
    let mut choice = None;
    for node in sem.nodes().iter() {
        let AstKind::CallExpression(call) = node.kind() else {
            continue;
        };
        let arg = |i: usize| call.arguments.get(i).and_then(Argument::as_expression);
        let mut targets = Vec::new();
        match &call.callee {
            Expression::StaticMemberExpression(m) if matches!(&m.object, Expression::Identifier(id) if id.name == "vu") =>
            {
                let index = match m.property.name.as_str() {
                    "get" | "post" | "put" | "patch" | "delete" | "head" => 1,
                    "request" => 2,
                    "wsConnect" | "sseConnect" => 0,
                    _ => continue,
                };
                targets.extend(arg(index).and_then(|o| field(o, "headers")));
            }
            Expression::Identifier(id) if id.name == "__params" || id.name == "k6Params" => {
                targets.extend(arg(0).and_then(|o| field(o, "headers")));
            }
            Expression::Identifier(id) if id.name == "__batch" => {
                if let Some(Expression::ArrayExpression(entries)) = arg(1) {
                    for entry in &entries.elements {
                        let params = match entry {
                            ArrayExpressionElement::ArrayExpression(items) => items
                                .elements
                                .get(3)
                                .and_then(ArrayExpressionElement::as_expression),
                            _ => entry
                                .as_expression()
                                .and_then(|item| field(item, "params"))
                                .map(|p| &p.value),
                        };
                        targets.extend(params.and_then(|o| field(o, "headers")));
                    }
                }
            }
            _ => continue,
        }
        for property in targets {
            let target = &property.value;
            let Some(obj) = dictionary(target, &sem) else {
                continue;
            };
            let key = |p: &ObjectPropertyKind| match p {
                ObjectPropertyKind::ObjectProperty(p) if !p.computed => p
                    .key
                    .static_name()
                    .and_then(|name| name.as_str().map(str::to_ascii_lowercase)),
                _ => None,
            };
            let mut headers = bt_plan::model::Map::new();
            for prop in &obj.properties {
                if let Some(name) = key(prop)
                    && let ObjectPropertyKind::ObjectProperty(p) = prop
                {
                    let raw = p.value.span().source_text(source);
                    headers.insert(
                        name,
                        bt_codegen::config::literal(raw).unwrap_or_else(|| raw.to_owned()),
                    );
                }
            }
            if !headers.contains_key("traceparent") {
                continue;
            }
            let mode = *choice.get_or_insert_with(&mut ask);
            mode.check()?;
            if mode == Traceparent::Recorded {
                return Ok(());
            }
            let had_request_id = headers.contains_key("request-id");
            let spread = mode.rewrite(groups, &mut headers);
            // For an inline dictionary edit just the affected properties. Other values
            // may themselves contain nested request calls, with their own edits.
            if matches!(
                target.get_inner_expression(),
                Expression::ObjectExpression(_)
            ) {
                let mut spread = spread;
                for (index, prop) in obj.properties.iter().enumerate() {
                    if let Some(name) = key(prop)
                        && !headers.contains_key(&name)
                    {
                        let replacement = if name == "traceparent" {
                            spread.take()
                        } else {
                            None
                        };
                        let mut span = prop.span();
                        // Remove the following comma as well. A trailing comma is legal.
                        if replacement.is_none() {
                            span.end = obj
                                .properties
                                .get(index + 1)
                                .map_or(obj.span.end - 1, |next| next.span().start);
                        }
                        edits.push((span, replacement.unwrap_or_default()));
                    }
                }
                continue;
            }
            // A const binding does not freeze its headers. Copy the live entries
            // at each request, leaving aliases and non-request uses untouched.
            let reference = target.span().source_text(source);
            let filter = if had_request_id && !headers.contains_key("request-id") {
                r#"name.toLowerCase() !== "traceparent" && name.toLowerCase() !== "request-id""#
            } else {
                r#"name.toLowerCase() !== "traceparent""#
            };
            let mut replacement = format!(
                "Object.fromEntries(Object.entries({reference}).filter(([name]) => {filter}))"
            );
            if let Some(spread) = spread {
                replacement = format!("{{ ...{replacement}, {spread} }}");
            }
            if property.shorthand {
                replacement.insert_str(0, "headers: ");
            }
            edits.push((target.span(), replacement));
        }
    }
    drop(sem);
    edits.sort_by_key(|(span, _)| span.start);
    // Apply edits in original coordinates, including when a replaced value contains a call.
    let mut cursor = 0;
    let mut output = String::new();
    for (span, value) in edits {
        if (span.start as usize) < cursor {
            continue;
        }
        output.push_str(&source[cursor..span.start as usize]);
        output.push_str(&value);
        cursor = span.end as usize;
    }
    if cursor > 0 {
        output.push_str(&source[cursor..]);
        *source = output;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_choice_for_pasted_requests_and_streams_preserves_bodies() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let mut calls = [
            r#"vu.request("POST","/a",{"headers":{"TraceParent":"group","x":"1"},"body":"traceparent"})"#.to_owned(),
            r#"vu.sseConnect({headers:{traceparent:"another"}})"#.to_owned(),
            r#"vu.wsConnect({headers:{traceparent:"group"}})"#.to_owned(),
            r#"vu.post("/b", {json:{headers:{traceparent:"body"}}})"#.to_owned(),
        ];
        crate::apply_trace_choice(&mut calls, || {
            COUNT.fetch_add(1, Ordering::SeqCst);
            Traceparent::Generate
        })
        .unwrap();
        assert_eq!(COUNT.load(Ordering::SeqCst), 1);
        assert!(calls[0].contains(r#"...vu.traceHeaders("trace1")"#));
        assert!(calls[1].contains(r#"...vu.traceHeaders("trace2")"#));
        assert!(calls[2].contains(r#"...vu.traceHeaders("trace1")"#));
        assert!(calls[0].contains(r#""x":"1""#));
        assert!(calls[3].contains(r#"traceparent:"body""#));
    }
}

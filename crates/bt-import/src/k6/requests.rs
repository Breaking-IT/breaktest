//! Lower the asynchronous k6 calls after nested arguments and callbacks have been converted.
use bt_codegen::config::inner;
use bt_plan::ts_syntax::quote;
use oxc_allocator::Allocator;
use oxc_ast::{AstKind, ast::*};
use oxc_parser::Parser;
use oxc_semantic::{Semantic, SemanticBuilder, SymbolId};
use oxc_span::{GetSpan, SourceType, Span};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
struct Uses {
    checks: Vec<String>,
    extracts: Vec<String>,
    reads: HashSet<u32>,
}

fn ident<'a>(expr: &'a Expression) -> Option<&'a str> {
    match expr.get_inner_expression() {
        Expression::Identifier(id) => Some(id.name.as_str()),
        _ => None,
    }
}

fn string<'a>(expr: &'a Expression) -> Option<&'a str> {
    match expr.get_inner_expression() {
        Expression::StringLiteral(s) => s.value.as_str(),
        _ => None,
    }
}

fn member<'a>(expr: &'a Expression) -> Option<(&'a Expression<'a>, &'a str)> {
    match expr.get_inner_expression() {
        Expression::StaticMemberExpression(m) => Some((&m.object, m.property.name.as_str())),
        Expression::ComputedMemberExpression(m) => Some((&m.object, string(&m.expression)?)),
        _ => None,
    }
}

fn predicate(expr: &Expression, param: &str) -> Option<String> {
    match expr.get_inner_expression() {
        Expression::BinaryExpression(b) if matches!(b.operator.as_str(), "===" | "==") => {
            let (object, prop) = member(&b.left)?;
            if ident(object) != Some(param) || prop != "status" {
                return None;
            }
            let Expression::NumericLiteral(n) = &b.right else {
                return None;
            };
            Some(format!("{{ status: {} }}", n.value))
        }
        Expression::CallExpression(c) if c.arguments.len() == 1 => {
            let (object, method) = member(&c.callee)?;
            let (r, field) = member(object)?;
            if ident(r) != Some(param) || field != "body" || method != "includes" {
                return None;
            }
            Some(format!(
                "{{ contains: {} }}",
                quote(string(c.arguments[0].as_expression()?)?)
            ))
        }
        _ => None,
    }
}

fn checks<'a>(stmt: &'a Statement<'a>) -> Option<(&'a Expression<'a>, Vec<String>)> {
    let Statement::ExpressionStatement(s) = stmt else {
        return None;
    };
    let Expression::CallExpression(c) = &s.expression else {
        return None;
    };
    if ident(&c.callee) != Some("check") || c.arguments.len() != 2 {
        return None;
    }
    let r = c.arguments[0].as_expression()?;
    let Argument::ObjectExpression(obj) = &c.arguments[1] else {
        return None;
    };
    let mut checks = vec![];
    for prop in &obj.properties {
        let ObjectPropertyKind::ObjectProperty(p) = prop else {
            return None;
        };
        if p.computed {
            return None;
        }
        let Expression::ArrowFunctionExpression(f) = &p.value else {
            return None;
        };
        if f.r#async || f.params.items.len() != 1 || f.params.rest.is_some() {
            return None;
        }
        let arg = &f.params.items[0];
        if arg.initializer.is_some() {
            return None;
        }
        let param = arg.pattern.get_binding_identifier()?.name.as_str();
        checks.push(predicate(f.body.as_expression()?, param)?);
    }
    (!checks.is_empty()).then_some((r, checks))
}

// Native extractors produce text. Preserve typed JSON reads for custom code, and lower
// JSON selectors when the script explicitly requests text. Headers already return text.
struct Extraction {
    init: Span,
    read: u32,
    field: String,
    access: String,
    replacement: String,
}

fn extraction(stmt: &Statement, name: &str, sem: &Semantic) -> Option<Extraction> {
    let Statement::VariableDeclaration(d) = stmt else {
        return None;
    };
    let [decl] = d.declarations.as_slice() else {
        return None;
    };
    let binding = decl.id.get_binding_identifier()?;
    let key = binding.name.as_str();
    let init = decl.init.as_ref()?;
    let header = member(init).and_then(|(headers, key)| {
        let (r, field) = member(headers)?;
        (field == "headers").then_some((r, key))
    });
    let (read, field, selector, coerce) = if let Some((r, header)) = header {
        (r, "header", header.to_owned(), false)
    } else {
        let coercion = match init {
            Expression::CallExpression(c)
                if ident(&c.callee) == Some("String") && c.arguments.len() == 1 =>
            {
                c.arguments[0].as_expression()
            }
            _ => None,
        };
        // Only replace a typed JSON value by text if all its consumers interpolate it.
        if coercion.is_none()
            && !sem
                .scoping()
                .get_resolved_references(binding.symbol_id.get()?)
                .all(|r| {
                    matches!(
                        sem.nodes().parent_kind(r.node_id()),
                        AstKind::TemplateLiteral(_)
                    )
                })
        {
            return None;
        }
        let arg = coercion.unwrap_or(init);
        let mut path = vec![];
        let mut base = arg;
        while let Some((object, field)) = member(base) {
            path.push(field);
            base = object;
        }
        let Expression::CallExpression(json) = base else {
            return None;
        };
        let (r, method) = member(&json.callee)?;
        if method != "json" {
            return None;
        }
        path.reverse();
        if let [sel] = json.arguments.as_slice() {
            let selector = string(sel.as_expression()?)?;
            if !path.is_empty() {
                return None;
            }
            path.extend(selector.split('.'));
        } else if !json.arguments.is_empty() {
            return None;
        }
        if path.is_empty()
            || path
                .iter()
                .any(|f| f.is_empty() || !f.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        {
            return None;
        }
        let mut selector = String::from("$");
        for segment in path {
            if let Some(index) = segment
                .parse::<u32>()
                .ok()
                .filter(|i| i.to_string() == segment)
            {
                // Numeric properties work on both JS arrays and objects with numeric keys.
                selector.push_str(&format!("[{index},'{segment}']"));
            } else if segment.as_bytes()[0].is_ascii_digit() {
                selector.push_str(&format!("['{segment}']"));
            } else {
                selector.push('.');
                selector.push_str(segment);
            }
        }
        (r, "jsonpath", selector, coercion.is_some())
    };
    if ident(read) != Some(name) {
        return None;
    }
    let access = format!("vu.vars[{}]", quote(key));
    Some(Extraction {
        init: init.span(),
        read: read.span().start,
        field: format!(
            "{}: {{ {field}: {}, required: false }}",
            quote(key),
            quote(&selector)
        ),
        replacement: if coerce {
            format!("String({access})")
        } else {
            access.clone()
        },
        access,
    })
}

fn request<'a>(expr: &'a Expression<'a>) -> Option<&'a CallExpression<'a>> {
    let Expression::AwaitExpression(a) = expr else {
        return None;
    };
    let Expression::CallExpression(c) = &a.argument else {
        return None;
    };
    (ident(&c.callee) == Some("__request")).then_some(c)
}

fn assigned<'a>(
    stmt: &'a Statement<'a>,
    semantic: &Semantic,
) -> Option<(SymbolId, &'a str, &'a Expression<'a>, u32)> {
    match stmt {
        Statement::ExpressionStatement(s) => {
            let Expression::AssignmentExpression(a) = &s.expression else {
                return None;
            };
            let AssignmentTarget::AssignmentTargetIdentifier(id) = &a.left else {
                return None;
            };
            if a.operator.as_str() != "=" {
                return None;
            }
            let symbol = semantic
                .scoping()
                .get_reference(id.reference_id.get()?)
                .symbol_id()?;
            Some((symbol, id.name.as_str(), &a.right, id.span.start))
        }
        Statement::VariableDeclaration(d) if d.declarations.len() == 1 => {
            let decl = &d.declarations[0];
            let id = decl.id.get_binding_identifier()?;
            Some((
                id.symbol_id.get()?,
                id.name.as_str(),
                decl.init.as_ref()?,
                id.span.start,
            ))
        }
        _ => None,
    }
}

fn render(
    source: &str,
    c: &CallExpression,
    uses: Option<&Uses>,
    edits: &mut Vec<(Span, String)>,
) -> Result<String, String> {
    let args = &c.arguments;
    let method = args
        .get(1)
        .and_then(Argument::as_expression)
        .and_then(string)
        .ok_or("Invalid k6 method")?;
    // Apply already-lowered child expressions before rearranging the k6 arguments.
    let mut arg = |i: usize| {
        args.get(i).map(|a| {
            let span = a.span();
            let mut nested = Vec::new();
            edits.retain(|(s, v)| {
                if span.start <= s.start && s.end <= span.end {
                    nested.push((*s, v.clone()));
                    false
                } else {
                    true
                }
            });
            nested.sort_by_key(|(s, _)| std::cmp::Reverse(s.start));
            let mut text = span.source_text(source).to_owned();
            for (s, v) in nested {
                text.replace_range(
                    (s.start - span.start) as usize..(s.end - span.start) as usize,
                    &v,
                );
            }
            text
        })
    };
    let url = arg(2).ok_or("Missing k6 request URL")?;
    let body_method = matches!(method, "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS");
    let params_index = if body_method { 4 } else { 3 };
    if args.len() > params_index + 1 {
        return Err(format!("Unexpected arguments to k6 {method}"));
    }
    let body = if body_method { arg(3) } else { None };
    let call = native_call(
        method,
        &url,
        body.as_deref(),
        arg(params_index).as_deref(),
        uses,
    );
    Ok(format!("await {call}"))
}

/// The URL expression of a request as plan text, `${expr}` as `${name}` (the last name in the
/// expression); none for an expression that is not a string or template literal.
fn url_template(url: &str) -> Option<String> {
    let url = url.trim();
    let quote = url.chars().next()?;
    let inner = url.strip_prefix(quote)?.strip_suffix(quote)?;
    if quote != '`' {
        return matches!(quote, '"' | '\'').then(|| inner.replace("${", "$${"));
    }
    let mut out = String::new();
    let mut rest = inner;
    while let Some(at) = rest.find("${") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let mut depth = 0usize;
        let close = after.char_indices().find_map(|(i, c)| match c {
            '{' => {
                depth += 1;
                None
            }
            '}' if depth == 0 => Some(i),
            '}' => {
                depth -= 1;
                None
            }
            _ => None,
        })?;
        let label: String = after[..close]
            .rsplit(|c: char| !(c.is_alphanumeric() || c == '_'))
            .find(|part| !part.is_empty())
            .unwrap_or("value")
            .to_owned();
        out.push_str(&format!("${{{label}}}"));
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// A readable `name` for a request whose URL changes per request (a value in its path, or a
/// recorded token or id), as HAR import names it; k6 named it after the URL.
fn readable_name(url: &str) -> Option<String> {
    let readable = bt_plan::request_name::request_name(&url_template(url)?);
    readable.varies.then_some(readable.name)
}

fn native_call(
    method: &str,
    url: &str,
    body: Option<&str>,
    params: Option<&str>,
    uses: Option<&Uses>,
) -> String {
    let mut fields = vec![];
    if let Some(body) = body.filter(|b| *b != "null") {
        fields.push(format!("body: {body}"));
    }
    if let Some(params) = params {
        // Keep ordinary headers visible and editable. Dynamic options use the existing
        // parameter adapter, which checks unsupported keys at execution.
        let literal = inner(params, "k6 request options").ok().and_then(|obj| {
            obj.members
                .iter()
                .map(|m| match m.key.as_str() {
                    "headers" | "timeout" => Some(format!("{}: {}", m.key, m.value)),
                    "tags" => {
                        let tags = inner(&m.value, "k6 tags").ok()?;
                        (tags.members.len() == 1)
                            .then(|| tags.value("name"))
                            .flatten()
                            .map(|n| format!("name: {n}"))
                    }
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()
        });
        fields.extend(literal.unwrap_or_else(|| vec![format!("...__params({params})")]));
    }
    if !fields
        .iter()
        .any(|f| f.starts_with("name:") || f.starts_with("..."))
        && let Some(name) = readable_name(url)
    {
        fields.insert(0, format!("name: {}", bt_plan::ts_syntax::quote(&name)));
    }
    if let Some(u) = uses {
        if !u.checks.is_empty() {
            fields.push(format!("check: [{}]", u.checks.join(", ")));
        }
        if !u.extracts.is_empty() {
            fields.push(format!("extract: {{ {} }}", u.extracts.join(", ")));
        }
    }
    let options = if fields.is_empty() {
        String::new()
    } else {
        format!(", {{ {} }}", fields.join(", "))
    };
    if method == "OPTIONS" {
        format!("vu.request(\"OPTIONS\", {url}{options})")
    } else {
        format!("vu.{}({url}{options})", method.to_lowercase())
    }
}

// A recorded batch whose result is unused can expose each request as an editor step.
// Restrict this to data literals and constant bindings so deferring a branch cannot
// reorder calls or change the value of a request argument.
fn static_data(expr: &Expression, sem: &Semantic) -> bool {
    match expr {
        Expression::TemplateLiteral(t) => t.expressions.iter().all(|e| static_data(e, sem)),
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::BooleanLiteral(_) => true,
        Expression::Identifier(id) => sem
            .scoping()
            .get_reference(id.reference_id.get().unwrap())
            .symbol_id()
            .is_some_and(|sym| sem.scoping().symbol_flags(sym).is_const_variable()),
        Expression::ObjectExpression(obj) => obj.properties.iter().all(|p| {
            matches!(p, ObjectPropertyKind::ObjectProperty(prop)
            if !prop.computed && prop.kind == PropertyKind::Init && static_data(&prop.value,sem))
        }),
        _ => false,
    }
}

fn literal_batch(
    source: &str,
    c: &CallExpression,
    sem: &Semantic,
    concurrency: &str,
) -> Option<(String, Option<Span>)> {
    let [_, arg] = c.arguments.as_slice() else {
        return None;
    };
    // A one-use const array immediately above the call has no intervening
    // mutations. Reused, computed or reordered batches keep the runtime adapter.
    let (batch, declaration) = match arg {
        Argument::ArrayExpression(batch) => (batch.as_ref(), None),
        Argument::Identifier(id) => {
            let scopes = sem.scoping();
            let sym = scopes.get_reference(id.reference_id.get()?).symbol_id()?;
            if !scopes.symbol_flags(sym).is_const_variable()
                || scopes.get_resolved_references(sym).count() != 1
            {
                return None;
            }
            let node = scopes.symbol_declaration(sym);
            let AstKind::VariableDeclarator(d) = sem.nodes().kind(node) else {
                return None;
            };
            let AstKind::VariableDeclaration(v) = sem.nodes().parent_kind(node) else {
                return None;
            };
            let Some(Expression::ArrayExpression(batch)) = &d.init else {
                return None;
            };
            if d.id.get_binding_identifier().is_none()
                || v.declarations.len() != 1
                || source
                    .get(v.span.end as usize..c.span.start as usize)?
                    .trim()
                    != "await"
            {
                return None;
            }
            (batch.as_ref(), Some(v.span))
        }
        _ => return None,
    };
    let line = source[..c.span.start as usize]
        .rsplit('\n')
        .next()
        .unwrap_or("");
    let indent = &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
    let mut branches = Vec::new();
    for entry in &batch.elements {
        let expr = entry.as_expression()?;
        let mut method = "GET";
        let (mut url, mut params, mut body) = (None, None, None);
        let text = |e: &Expression| e.span().source_text(source);
        match expr {
            Expression::StringLiteral(_) | Expression::TemplateLiteral(_)
                if static_data(expr, sem) =>
            {
                url = Some(text(expr))
            }
            Expression::ArrayExpression(tuple) => {
                let args = tuple
                    .elements
                    .iter()
                    .map(|e| e.as_expression())
                    .collect::<Option<Vec<_>>>()?;
                if !(2..=4).contains(&args.len()) || !args.iter().all(|e| static_data(e, sem)) {
                    return None;
                }
                method = string(args[0])?;
                url = Some(text(args[1]));
                body = args.get(2).map(|e| text(e));
                params = args.get(3).map(|e| text(e));
            }
            Expression::ObjectExpression(obj) if static_data(expr, sem) => {
                for p in &obj.properties {
                    let ObjectPropertyKind::ObjectProperty(p) = p else {
                        return None;
                    };
                    let key = p.key.static_name()?;
                    let value = p.value.span().source_text(source);
                    match key.as_js_str().as_str()? {
                        "method" => method = string(&p.value)?,
                        "url" => url = Some(value),
                        "body" => body = Some(value),
                        "params" => params = Some(value),
                        _ => return None,
                    }
                }
            }
            _ => return None,
        }
        if !matches!(
            method,
            "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD" | "OPTIONS"
        ) {
            return None;
        }
        let call = native_call(method, url?, body, params, None);
        branches.push(format!("{indent}  {call}"));
    }
    Some((
        format!(
            "await vu.parallel([\n{}\n{indent}], {{ concurrency: {concurrency} }})",
            branches.join(",\n")
        ),
        declaration,
    ))
}

/// Return the rewritten source and whether a dynamic batch needs k6 response objects.
pub(super) fn lower(source: &str, concurrency: &str) -> Result<(String, bool), String> {
    let mut batch_results = false;
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::mjs()).parse();
    if let Some(err) = parsed.diagnostics.first() {
        return Err(err.to_string());
    }
    let sem = SemanticBuilder::new()
        .with_build_nodes(true)
        .build(allocator.alloc(parsed.program))
        .semantic;
    let nodes = sem.nodes();
    let scopes = sem.scoping();
    if nodes
        .iter()
        .any(|n| matches!(n.kind(),AstKind::CallExpression(c) if ident(&c.callee)==Some("eval")))
    {
        return Err("Response use inside eval cannot be determined during k6 import".into());
    }
    let mut edits: Vec<(Span, String)> = vec![];
    let mut uses = HashMap::new();
    let mut allowed_reads: HashMap<SymbolId, HashSet<u32>> = HashMap::new();
    let mut assignments = vec![];
    let mut overwritten = HashSet::new();
    let mut empty = vec![];
    let mut converted_checks = HashSet::new();
    let mut discarded = HashSet::new();
    for node in nodes.iter() {
        let statements = match node.kind() {
            AstKind::FunctionBody(b) => b.statements.as_slice(),
            AstKind::BlockStatement(b) => b.body.as_slice(),
            _ => continue,
        };
        for (i, stmt) in statements.iter().enumerate() {
            if let Statement::VariableDeclaration(d) = stmt
                && let [v] = d.declarations.as_slice()
                && v.init.is_none()
                && let Some(id) = v.id.get_binding_identifier()
            {
                empty.push((id.symbol_id.get().unwrap(), stmt.span()));
            }
            if let Some((expr, checks)) = checks(stmt)
                && let Some(c) = request(expr)
            {
                converted_checks.insert(stmt.span().start);
                edits.push((
                    Span::new(stmt.span().start, expr.span().start),
                    String::new(),
                ));
                edits.push((Span::new(expr.span().end, stmt.span().end), ";".into()));
                uses.insert(
                    c.span.start,
                    Uses {
                        checks,
                        ..Default::default()
                    },
                );
                discarded.insert(expr.span().start);
            }
            let Some((symbol, name, expr, pos)) = assigned(stmt, &sem) else {
                continue;
            };
            let Some(c) = request(expr) else { continue };
            if scopes.symbol_scope_id(symbol) == scopes.root_scope_id() {
                continue;
            }
            // An unconditional overwrite in this same block kills the previous value.
            // Reads from closures or exception handlers can observe it between statements.
            let next_write = statements[i + 1..].iter().find_map(|next| {
                let (id, _, rhs, _) = assigned(next, &sem)?;
                (id == symbol && request(rhs).is_some()).then(|| next.span().end)
            });
            if let Some(end) = next_write
                && scopes
                    .get_resolved_references(symbol)
                    .filter(|r| r.is_read())
                    .all(|r| {
                        let at = nodes.get_node(r.node_id()).kind().span().start;
                        !(stmt.span().end..end).contains(&at)
                            && nodes
                                .ancestors(r.node_id())
                                .find(|n| {
                                    matches!(
                                        n.kind(),
                                        AstKind::FunctionBody(_)
                                            | AstKind::BlockStatement(_)
                                            | AstKind::ArrowFunctionExpression(_)
                                    )
                                })
                                .is_some_and(|owner| owner.id() == node.id())
                    })
            {
                overwritten.insert(pos);
            }
            if scopes.symbol_flags(symbol).is_const_variable()
                && scopes.get_resolved_references(symbol).any(|r| r.is_write())
            {
                return Err(format!(
                    "Cannot assign a k6 response to the constant {name}"
                ));
            }
            let mut u = Uses::default();
            for next in &statements[i + 1..] {
                if let Some((read, checks)) = checks(next)
                    && ident(read) == Some(name)
                {
                    u.checks.extend(checks);
                    u.reads.insert(read.span().start);
                    converted_checks.insert(next.span().start);
                    edits.push((next.span(), String::new()));
                } else if let Some(extraction) = extraction(next, name, &sem) {
                    // An optional miss leaves vu.vars untouched. k6 returns undefined even
                    // when a previous request or iteration found a value under this name.
                    let start = stmt.span().start;
                    edits.push((
                        Span::new(start, start),
                        format!("delete {};\n", extraction.access),
                    ));
                    u.extracts.push(extraction.field);
                    u.reads.insert(extraction.read);
                    edits.push((extraction.init, extraction.replacement));
                } else {
                    break;
                }
            }
            allowed_reads.entry(symbol).or_default().extend(&u.reads);
            uses.insert(c.span.start, u);
            assignments.push((symbol, pos, stmt, expr));
        }
    }
    // A response read as text/status/JSON can use the native response API directly
    // when every value reaching the binding came from one of these requests.
    let mut native_values = HashSet::new();
    let mut native_members = HashSet::new();
    let writes: HashSet<_> = assignments.iter().map(|(_, pos, _, _)| *pos).collect();
    let bindings: HashSet<_> = assignments
        .iter()
        .filter_map(|(id, _, stmt, _)| {
            matches!(stmt, Statement::VariableDeclaration(_)).then_some(*id)
        })
        .chain(empty.iter().map(|(id, _)| *id))
        .collect();
    for (&id, consumed) in &allowed_reads {
        if !bindings.contains(&id) {
            continue;
        }
        let mut member_edits = Vec::new();
        let compatible = scopes.get_resolved_references(id).all(|reference| {
            let pos = nodes.get_node(reference.node_id()).kind().span().start;
            if reference.is_write() {
                return writes.contains(&pos);
            }
            if consumed.contains(&pos) {
                return true;
            }
            let parent = nodes.parent_node(reference.node_id());
            let AstKind::StaticMemberExpression(member) = parent.kind() else {
                return false;
            };
            match member.property.name.as_str() {
                "body" => {
                    member_edits.push((member.property.span, "text()".to_owned()));
                    true
                }
                "status" => true,
                "json" => {
                    let AstKind::CallExpression(call) = nodes.parent_kind(parent.id()) else {
                        return false;
                    };
                    if call.callee.span() != member.span {
                        return false;
                    }
                    if call.arguments.is_empty() {
                        return true;
                    }
                    let [selector] = call.arguments.as_slice() else {
                        return false;
                    };
                    let Some(path) = selector.as_expression().and_then(string) else {
                        return false;
                    };
                    let mut read = "json()".to_owned();
                    for key in path.split('.') {
                        if key.is_empty()
                            || !key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                        {
                            return false;
                        }
                        read.push_str(&format!("?.[{}]", quote(key)));
                    }
                    member_edits.push((Span::new(member.property.span.start, call.span.end), read));
                    true
                }
                _ => false,
            }
        });
        if compatible {
            native_values.insert(id);
            for (span, value) in member_edits {
                if native_members.insert(span.start) {
                    edits.push((span, value));
                }
            }
        }
    }
    let mut removed = HashSet::new();
    for (symbol, pos, stmt, expr) in assignments {
        if native_values.contains(&symbol) {
            discarded.insert(expr.span().start);
        }
        let refs = || scopes.get_resolved_references(symbol);
        if !overwritten.contains(&pos)
            && refs().any(|r| {
                r.is_read()
                    && !allowed_reads[&symbol]
                        .contains(&nodes.get_node(r.node_id()).kind().span().start)
            })
        {
            continue;
        }
        let mutable_binding =
            matches!(stmt, Statement::VariableDeclaration(_)) && refs().any(|r| r.is_write());
        let prefix = if mutable_binding {
            format!(
                "{} {}; ",
                if let Statement::VariableDeclaration(d) = stmt {
                    d.kind.as_str()
                } else {
                    "let"
                },
                scopes.symbol_name(symbol)
            )
        } else {
            String::new()
        };
        edits.push((Span::new(stmt.span().start, expr.span().start), prefix));
        removed.insert(pos);
        discarded.insert(expr.span().start);
    }
    for (symbol, span) in empty {
        if let Some(reads) = allowed_reads.get(&symbol)
            && scopes.get_resolved_references(symbol).all(|r| {
                let pos = nodes.get_node(r.node_id()).kind().span().start;
                removed.contains(&pos) || reads.contains(&pos)
            })
        {
            edits.push((span, String::new()));
        }
    }
    for node in nodes.iter().collect::<Vec<_>>().into_iter().rev() {
        let AstKind::CallExpression(c) = node.kind() else {
            continue;
        };
        if ident(&c.callee) == Some("check") && !converted_checks.contains(&c.span.start) {
            return Err("A k6 check uses a custom predicate, its return value, or is separated from the request. Convert it to a native check or after callback.".into());
        }
        if ident(&c.callee) == Some("__batch") {
            let awaited = nodes.parent_node(node.id());
            if matches!(awaited.kind(), AstKind::AwaitExpression(_))
                && matches!(
                    nodes.parent_kind(awaited.id()),
                    AstKind::ExpressionStatement(_)
                )
            {
                if let Some((parallel, declaration)) = literal_batch(source, c, &sem, concurrency) {
                    if let Some(span) = declaration {
                        edits.push((span, String::new()));
                    }
                    edits.push((awaited.kind().span(), parallel));
                }
            } else {
                batch_results = true;
            }
        }
        if ident(&c.callee) != Some("__request") {
            continue;
        }
        let await_node = nodes.parent_node(node.id());
        let span = await_node.kind().span();
        let native = render(source, c, uses.get(&c.span.start), &mut edits)?;
        let ignored = discarded.contains(&span.start)
            || matches!(
                nodes.parent_kind(await_node.id()),
                AstKind::ExpressionStatement(_)
            );
        edits.push((
            span,
            if ignored {
                native
            } else {
                format!("__response({native})")
            },
        ));
    }
    edits.sort_by_key(|(s, _)| (s.start, s.end));
    let mut result = String::new();
    let mut at = 0;
    for (span, value) in edits {
        if (span.start as usize) < at {
            return Err("Nested k6 request expressions require manual conversion".into());
        }
        let before = &source[at..span.start as usize];
        let end = span.end as usize;
        // Consume an empty line left by a removed check or declaration. Leave
        // whitespace inside literals and trailing comments exactly as written.
        if value.is_empty()
            && let Some((head, indent)) = before.rsplit_once('\n')
            && indent.trim().is_empty()
            && let Some((tail, _)) = source[end..].split_once('\n')
            && tail.trim().is_empty()
        {
            result.push_str(head);
            at = end + tail.len();
            continue;
        }
        result.push_str(before);
        result.push_str(&value);
        at = end;
    }
    result.push_str(&source[at..]);
    Ok((inline_wrappers(result)?, batch_results))
}

/// Only inline a single, standalone call with literal arguments. Parameters,
/// captured values, custom logic and multiple uses all keep the user's function.
fn inline_wrappers(mut source: String) -> Result<String, String> {
    if !source.contains("async function ") {
        return Ok(source);
    }
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &source, SourceType::mjs()).parse();
    if let Some(err) = parsed.diagnostics.first() {
        return Err(err.to_string());
    }
    let program = allocator.alloc(parsed.program);
    let sem = SemanticBuilder::new()
        .with_build_nodes(true)
        .build(program)
        .semantic;
    let nodes = sem.nodes();
    let mut edits = Vec::new();
    for stmt in &program.body {
        let Statement::FunctionDeclaration(f) = stmt else {
            continue;
        };
        let (Some(id), Some(body)) = (&f.id, &f.body) else {
            continue;
        };
        if !f.r#async
            || f.generator
            || f.params.span.source_text(&source) != "(vu)"
            || !body.directives.is_empty()
            || body.statements.len() != 1
        {
            continue;
        }
        let Statement::ExpressionStatement(expr) = &body.statements[0] else {
            continue;
        };
        let Expression::AwaitExpression(wait) = &expr.expression else {
            continue;
        };
        let Expression::CallExpression(request) = &wait.argument else {
            continue;
        };
        let Some((receiver, verb)) = member(&request.callee) else {
            continue;
        };
        if ident(receiver) != Some("vu")
            || !matches!(
                verb,
                "get" | "post" | "put" | "patch" | "delete" | "head" | "request" | "sleep"
            )
            || !request.arguments.iter().all(|arg| {
                arg.as_expression()
                    .is_some_and(|e| super::options::Lit::read(e).is_literal())
            })
        {
            continue;
        }
        let mut refs = sem
            .scoping()
            .get_resolved_references(id.symbol_id.get().unwrap());
        let Some(reference) = refs.next() else {
            continue;
        };
        if refs.next().is_some() {
            continue;
        }
        let call = nodes.parent_node(reference.node_id());
        let AstKind::CallExpression(c) = call.kind() else {
            continue;
        };
        let parent = nodes.parent_node(call.id());
        if c.optional
            || ident(&c.callee) != Some(id.name.as_str())
            || !matches!(c.arguments.as_slice(), [Argument::Identifier(v)] if v.name=="vu")
            || !matches!(parent.kind(), AstKind::AwaitExpression(_))
            || !matches!(
                nodes.parent_kind(parent.id()),
                AstKind::ExpressionStatement(_)
            )
        {
            continue;
        }
        let inner = body.span.source_text(&source);
        if inner[1..inner.len() - 1].trim() != expr.span.source_text(&source) {
            continue;
        }
        edits.push((f.span, String::new()));
        edits.push((
            parent.kind().span(),
            wait.span.source_text(&source).to_owned(),
        ));
    }
    edits.sort_by_key(|(span, _)| std::cmp::Reverse(span.start));
    for (span, replacement) in edits {
        source.replace_range(span.start as usize..span.end as usize, &replacement);
    }
    Ok(source)
}

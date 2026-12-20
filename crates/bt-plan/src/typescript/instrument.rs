//! Transpiling a module: TypeScript stripped, and request calls given their sites.
use super::{SourceCall, bindings, diagnostic, hash, line_column, line_starts, source_type};
use crate::Diagnostic;
use oxc_allocator::Allocator;
use oxc_ast::AstKind;
use oxc_ast::ast::{CallExpression, Declaration, Expression, Statement};
use oxc_ast_visit::Visit;
use oxc_codegen::{Codegen, CodegenOptions};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::GetSpan;
use oxc_transformer::{TransformOptions, Transformer};
use std::path::{Path, PathBuf};

pub(super) fn transpile(
    path: &Path,
    source: &str,
    module: &str,
) -> Result<(String, String, Vec<SourceCall>, Vec<String>, bool), Diagnostic> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, source_type(path)).parse();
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
    let analyze_results = has_socket_calls || source.contains("await");
    let original_semantic = SemanticBuilder::new()
        .with_build_nodes(analyze_results)
        .build(&parsed.program);
    let receivers =
        bindings::Bindings::discover(&parsed.program, original_semantic.semantic.scoping());
    let response_uses = if analyze_results {
        response_uses(&original_semantic.semantic)
    } else {
        Default::default()
    };
    let mut scanner = Scan {
        constants: module_constants(&parsed.program),
        sites: vec![],
        action_labels: Default::default(),
        receivers,
        discarded_calls: std::collections::HashSet::new(),
        parallel_requests: Default::default(),
        response_uses,
        source,
        module,
        edits: vec![],
        line_starts: line_starts(source),
        source_hash: hash(source.as_bytes()),
        depth: 0,
        calls: vec![],
        assets: vec![],
        browser: false,
        error: None,
    };
    scanner.visit_program(&parsed.program);
    if let Some(message) = scanner.error {
        return Err(diagnostic(path, "ts-unsupported", message));
    }
    let mut instrumented = source.to_owned();
    if !scanner.sites.is_empty() {
        // Functions run after the module is evaluated, so the table may stand at its end.
        let table = site_table(&scanner.source_hash);
        scanner.edits.push((
            source.len(),
            format!("\nconst {table} = [{}];\n", scanner.sites.join(", ")),
        ));
    }
    scanner.edits.sort_by_key(|(offset, _)| *offset);
    for (offset, text) in scanner.edits.iter().rev() {
        instrumented.insert_str(*offset, text);
    }
    let parsed = Parser::new(&allocator, &instrumented, source_type(path)).parse();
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
    let mut result = Codegen::new()
        .with_options(CodegenOptions {
            source_map_path: Some(PathBuf::from(module)),
            ..Default::default()
        })
        .build(&program);
    scanner.action_labels.append(&mut result.code);
    Ok((
        result.code,
        result.map.map(|m| m.to_json_string()).unwrap_or_default(),
        scanner.calls,
        scanner.assets,
        scanner.browser,
    ))
}

/// The table of a module's request sites, named after its source hash.
fn site_table(source_hash: &str) -> String {
    format!("__btS{}", &source_hash[..source_hash.len().min(12)])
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
                let key = ["name", "id", "json", "body", "headers", "query"]
                    .into_iter()
                    .find(|known| key == *known)?;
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
pub(super) const REQUEST_METHODS: [&str; 8] = [
    "get", "post", "put", "patch", "delete", "head", "options", "request",
];

const HTTP_NEEDS_BODY: u8 = 1 << 0;
const HTTP_NEEDS_HEADERS: u8 = 1 << 1;
const HTTP_NEEDS_REQUEST: u8 = 1 << 2;
const HTTP_NEEDS_EXTRACTED: u8 = 1 << 3;
const HTTP_NEEDS_ALL: u8 =
    HTTP_NEEDS_BODY | HTTP_NEEDS_HEADERS | HTTP_NEEDS_REQUEST | HTTP_NEEDS_EXTRACTED;

fn socket_metadata_field(name: &str) -> bool {
    matches!(name, "ok" | "status" | "size" | "duration" | "latency")
}

#[derive(Clone, Copy)]
enum ResponseUse {
    HttpMask(u8),
    Metadata,
    ReadOnce,
}

/// Classify local HTTP and socket results by following their references. Metadata needs no
/// body, HTTP responses track which capabilities (body, headers, request, extracted) are
/// accessed, and a single same-block byte read may consume a socket body. Keep full reads
/// when the response escapes or a use might execute more than once.
fn response_uses(
    semantic: &oxc_semantic::Semantic<'_>,
) -> std::collections::HashMap<(u32, u32), ResponseUse> {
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
        let http = REQUEST_METHODS.contains(&method.property.name.as_str());
        if !http
            && !matches!(
                method.property.name.as_str(),
                "udpSend" | "udpReceive" | "wsSend" | "wsReceive"
            )
        {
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
        let mut http_mask = 0u8;
        let accounted_for = semantic.symbol_references(symbol).all(|reference| {
            let member = nodes.parent_node(reference.node_id());
            let AstKind::StaticMemberExpression(field) = member.kind() else {
                return false;
            };
            if http {
                match field.property.name.as_str() {
                    "ok" | "status" | "size" | "duration" | "latency" => return true,
                    // Keep the full response when the extracted view itself escapes: it retains its owner.
                    "extracted" => {
                        let safe = matches!(nodes.parent_kind(member.id()), AstKind::StaticMemberExpression(value)
                            if value.object.span() == field.span);
                        if safe {
                            http_mask |= HTTP_NEEDS_EXTRACTED;
                        }
                        return safe;
                    }
                    "header" => {
                        http_mask |= HTTP_NEEDS_HEADERS;
                        return true;
                    }
                    "request" => {
                        http_mask |= HTTP_NEEDS_REQUEST;
                        return true;
                    }
                    "text" | "json" | "bytes" | "takeBytes" | "releaseBody" => {
                        http_mask |= HTTP_NEEDS_BODY;
                        return true;
                    }
                    _ => return false,
                }
            }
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
            let usage = if http {
                if http_mask == HTTP_NEEDS_ALL {
                    continue;
                }
                ResponseUse::HttpMask(http_mask)
            } else if reads_bytes {
                ResponseUse::ReadOnce
            } else {
                ResponseUse::Metadata
            };
            uses.insert((call.span.start, call.span.end), usage);
        }
    }
    uses
}

struct Scan<'s> {
    constants: std::collections::HashSet<String>,
    sites: Vec<String>,
    action_labels: super::actions::Labels,
    discarded_calls: std::collections::HashSet<(u32, u32)>,
    parallel_requests: std::collections::HashSet<(u32, u32)>,
    response_uses: std::collections::HashMap<(u32, u32), ResponseUse>,
    receivers: bindings::Bindings<'s>,
    source: &'s str,
    module: &'s str,
    edits: Vec<(usize, String)>,
    line_starts: Vec<usize>,
    source_hash: String,
    depth: usize,
    calls: Vec<SourceCall>,
    assets: Vec<String>,
    /// A virtual user's `page`, `browserContext` or `browser` is called: a browser flow.
    browser: bool,
    error: Option<String>,
}
/// An arrow whose entire value is its returned expression. A block with additional
/// statements can expose the result elsewhere and stays on the ordinary path.
fn arrow_result<'e, 'a>(expression: &'e Expression<'a>) -> Option<&'e Expression<'a>> {
    let Expression::ArrowFunctionExpression(arrow) = expression.get_inner_expression() else {
        return None;
    };
    if let Some(result) = arrow.get_expression() {
        return Some(result.get_inner_expression());
    }
    let [Statement::ReturnStatement(ret)] = arrow.get_function_body()?.statements.as_slice() else {
        return None;
    };
    ret.argument.as_ref().map(Expression::get_inner_expression)
}

impl Scan<'_> {
    // Only the last statement of the root callback can finish the script before
    // its timer expires. In particular, never infer this from a pending promise:
    // helpers, catch/finally blocks and transaction bodies can have continuations.
    fn terminal_sleep(&mut self, call: &CallExpression<'_>) {
        use oxc_ast::ast::VariableDeclarationKind::{AwaitUsing, Using};
        if !self.receivers.host(&call.callee, "flow") {
            return;
        }
        let Some(Expression::ArrowFunctionExpression(body)) =
            call.arguments.get(1).and_then(|arg| arg.as_expression())
        else {
            return;
        };
        let Some(block) = body.get_function_body() else {
            return;
        };
        if !body.r#async
            || self.source.contains("__btTail")
            || block.statements.iter().any(|statement| {
                matches!(statement,
                Statement::VariableDeclaration(decl) if matches!(decl.kind, Using | AwaitUsing))
            })
        {
            return;
        }
        let Some(Statement::ExpressionStatement(last)) = block.statements.last() else {
            return;
        };
        let Expression::AwaitExpression(wait) = last.expression.get_inner_expression() else {
            return;
        };
        let Expression::CallExpression(sleep) = wait.argument.get_inner_expression() else {
            return;
        };
        let Expression::StaticMemberExpression(method) = &sleep.callee else {
            return;
        };
        let [duration] = sleep.arguments.as_slice() else {
            return;
        };
        if method.property.name != "sleep"
            || !self.receivers.is_vu(&method.object)
            || duration.as_expression().is_none()
        {
            return;
        }
        self.insert(body.span.start as usize, "__btTailBody(__btTail => ".into());
        self.insert(duration.span().end as usize, ", __btTail".into());
        self.insert(body.span.end as usize, ")".into());
    }

    fn source_location(&self, span: oxc_span::Span) -> String {
        serde_json::to_string(&[
            "@ts",
            self.module,
            &span.start.to_string(),
            &span.end.to_string(),
            &self.source_hash,
        ])
        .unwrap()
    }

    fn insert(&mut self, offset: usize, text: String) {
        self.edits.push((offset, text));
    }
    /// Keep the ordinary callback available to custom array producers and callers
    /// that inspect the result. Only the parallel runner may select the discard site.
    fn parallel_branch(&mut self, branch: &Expression<'_>) -> bool {
        let Some(result) = arrow_result(branch) else {
            return false;
        };
        let request = match result {
            Expression::AwaitExpression(a) => a.argument.get_inner_expression(),
            other => other,
        };
        let Expression::CallExpression(request) = request else {
            return false;
        };
        let Expression::StaticMemberExpression(method) = request.callee.get_inner_expression()
        else {
            return false;
        };
        if !self.receivers.is_vu(&method.object)
            || !REQUEST_METHODS.contains(&method.property.name.as_str())
        {
            return false;
        }
        self.parallel_requests
            .insert((request.span.start, request.span.end));
        let span = branch.get_inner_expression().span();
        self.insert(
            span.start as usize,
            "__btParallelBranch(__btDrop => ".into(),
        );
        self.insert(span.end as usize, ")".into());
        true
    }

    fn discarded_parallel_branches(&mut self, call: &CallExpression<'_>) {
        let (branches, last, extra) = match call.arguments.as_slice() {
            [branches] => (branches, branches, ", undefined"),
            [branches, options] if options.as_expression().is_some() => (branches, options, ""),
            _ => return,
        };
        let mut specialized = false;
        match branches
            .as_expression()
            .map(Expression::get_inner_expression)
        {
            Some(Expression::ArrayExpression(array)) => {
                for branch in array.elements.iter().filter_map(|e| e.as_expression()) {
                    specialized |= self.parallel_branch(branch);
                }
            }
            Some(Expression::CallExpression(producer)) => {
                // For example, Array.from(..., i => () => vu.get(...)) or items.map(...).
                // Selection by callback identity also works for user-defined producers.
                for branch in producer
                    .arguments
                    .iter()
                    .filter_map(|a| a.as_expression())
                    .filter_map(arrow_result)
                {
                    specialized |= self.parallel_branch(branch);
                }
            }
            _ => {}
        }
        if specialized {
            self.insert(
                last.span().end as usize,
                format!("{extra}, __btDiscardBranches"),
            );
        }
    }
}
impl<'a> Visit<'a> for Scan<'_> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        match kind {
            AstKind::ExpressionStatement(statement) => {
                use oxc_ast::ast::Expression;
                let expression = statement.expression.get_inner_expression();
                let result = match expression {
                    Expression::AwaitExpression(awaited) => awaited.argument.get_inner_expression(),
                    expression => expression,
                };
                if let Expression::CallExpression(call) = result {
                    self.discarded_calls
                        .insert((call.span.start, call.span.end));
                }
            }
            // The temporary response in (await vu.get(...)).extracted.name cannot escape.
            AstKind::StaticMemberExpression(member)
                if let Expression::StaticMemberExpression(view) =
                    member.object.get_inner_expression()
                    && view.property.name == "extracted"
                    && let Expression::AwaitExpression(awaited) =
                        view.object.get_inner_expression()
                    && let Expression::CallExpression(call) =
                        awaited.argument.get_inner_expression()
                    && let Expression::StaticMemberExpression(method) = &call.callee
                    && REQUEST_METHODS.contains(&method.property.name.as_str()) =>
            {
                self.response_uses.insert(
                    (call.span.start, call.span.end),
                    ResponseUse::HttpMask(HTTP_NEEDS_EXTRACTED),
                );
            }
            // Direct single-capability reads on an unnamed temporary HTTP response:
            // e.g. `(await vu.get(...)).json()` or `(await vu.get(...)).header("x")`.
            AstKind::CallExpression(outer)
                if let Expression::StaticMemberExpression(member) =
                    outer.callee.get_inner_expression()
                    && let Expression::AwaitExpression(awaited) =
                        member.object.get_inner_expression()
                    && let Expression::CallExpression(call) =
                        awaited.argument.get_inner_expression()
                    && let Expression::StaticMemberExpression(method) = &call.callee
                    && REQUEST_METHODS.contains(&method.property.name.as_str()) =>
            {
                let mask = match member.property.name.as_str() {
                    "text" | "json" | "bytes" | "takeBytes" | "releaseBody" => {
                        Some(HTTP_NEEDS_BODY)
                    }
                    "header" => Some(HTTP_NEEDS_HEADERS),
                    _ => None,
                };
                if let Some(mask) = mask {
                    self.response_uses.insert(
                        (call.span.start, call.span.end),
                        ResponseUse::HttpMask(mask),
                    );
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
                    self.response_uses
                        .insert((call.span.start, call.span.end), ResponseUse::Metadata);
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
            AstKind::VariableDeclaration(decl) if decl.kind.is_const() => {
                for binding in &decl.declarations {
                    if let (Some(symbol), Some(init)) = (
                        binding
                            .id
                            .get_binding_identifier()
                            .and_then(|id| id.symbol_id.get()),
                        binding.init.as_ref(),
                    ) {
                        self.action_labels.bind(symbol, init, self.source);
                    }
                }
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
                self.terminal_sleep(call);
                if let oxc_ast::ast::Expression::ComputedMemberExpression(member) = &call.callee
                    && self.receivers.known_vu(&member.object)
                {
                    self.error = Some("Computed VU method calls cannot be attributed to a stable request source; use receiver.get(...), receiver.request(...), or another named host method".into());
                }

                let span = call.span;
                let (line, column) =
                    line_column(self.source, &self.line_starts, span.start as usize);
                self.action_labels
                    .record(call, self.source, &self.receivers, self.module, line);
                self.calls.push(SourceCall {
                    id: format!("{}:{}:{}", self.source_hash, span.start, span.end),
                    start_byte: span.start,
                    end_byte: span.end,
                    line,
                    column,
                });
                if let oxc_ast::ast::Expression::StaticMemberExpression(member) = &call.callee {
                    let method = member.property.name.as_str();
                    if matches!(
                        method,
                        "page"
                            | "browserContext"
                            | "browser"
                            | "cookiesToBrowser"
                            | "cookiesFromBrowser"
                            | "browserNetwork"
                    ) && self.receivers.known_vu(&member.object)
                    {
                        self.browser = true;
                    }
                    if self.receivers.known_vu(&member.object)
                        && !self.receivers.is_vu(&member.object)
                    {
                        self.error = Some("A reassigned VU receiver cannot be attributed safely; keep the flow parameter unchanged and use an immutable alias".into());
                    }
                    if method == "parallel"
                        && self.receivers.is_vu(&member.object)
                        && self.discarded_calls.contains(&(span.start, span.end))
                    {
                        self.discarded_parallel_branches(call);
                    }
                    // A request written directly in the array of `vu.parallel([...])` is a branch
                    // of that block: it is written as the deferred callback `() => vu.get(…)`, so
                    // the block starts it under its own concurrency, order and error policy, as
                    // it does a callback written by hand. Only this syntactic form; a request made
                    // elsewhere and passed in has already started (see the contract).
                    if method == "parallel"
                        && self.receivers.is_vu(&member.object)
                        && let Some(oxc_ast::ast::Expression::ArrayExpression(array)) =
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
                                // A direct HTTP branch only returns its response to the parallel
                                // result array. Reuse the standalone discarded-await path when
                                // the enclosing statement drops that array.
                                if self.discarded_calls.contains(&(span.start, span.end))
                                    && REQUEST_METHODS.contains(&callee.property.name.as_str())
                                {
                                    self.discarded_calls
                                        .insert((request.span.start, request.span.end));
                                }
                                self.insert(request.span.start as usize, "() => ".into());
                            }
                        }
                    }
                    // Browser requests have no script call of their own. Keep the enclosing
                    // transaction's exact source location for validation edits.
                    if method == "transaction"
                        && self.receivers.is_vu(&member.object)
                        && matches!(call.arguments.len(), 2 | 3)
                        && call
                            .arguments
                            .iter()
                            .all(|arg| arg.as_expression().is_some())
                    {
                        let table = site_table(&self.source_hash);
                        let index = self.sites.len();
                        self.sites.push(self.source_location(span));
                        let prefix = if call.arguments.len() == 2 {
                            "undefined, "
                        } else {
                            ""
                        };
                        self.insert(
                            call.arguments.last().unwrap().span().end as usize,
                            format!(", {prefix}{table}[{index}]"),
                        );
                    }
                    if matches!(method, "udpSend" | "udpReceive" | "wsSend" | "wsReceive")
                        && self.receivers.is_vu(&member.object)
                        && let [arg] = call.arguments.as_slice()
                        && arg.as_expression().is_some()
                    {
                        let key = (span.start, span.end);
                        let usage = if self.discarded_calls.contains(&key) {
                            Some(&ResponseUse::Metadata)
                        } else {
                            self.response_uses.get(&key)
                        };
                        if let Some(usage) = usage {
                            let hint = match usage {
                                ResponseUse::Metadata => "metadata",
                                ResponseUse::ReadOnce => "readOnce",
                                ResponseUse::HttpMask(_) => {
                                    unreachable!("HTTP result at a socket site")
                                }
                            };
                            self.insert(arg.span().end as usize, format!(", \"{hint}\""));
                        }
                    }
                    if self.receivers.is_vu(&member.object) && REQUEST_METHODS.contains(&method) {
                        let index = if method == "request" { 2 } else { 1 };
                        let discard = self.discarded_calls.contains(&(span.start, span.end));
                        let origin = self.source_location(span);
                        // The call gets its site: where it is in the source, and whether its
                        // options are the same on every call, so the engine prepares them once.
                        // mode 1: the options never change. mode 2: only the listed options do.
                        let mask_hint = match self.response_uses.get(&(span.start, span.end)) {
                            Some(&ResponseUse::HttpMask(mask)) if mask != HTTP_NEEDS_ALL => {
                                format!(", {mask}")
                            }
                            Some(ResponseUse::Metadata) => ", 0".into(),
                            _ => String::new(),
                        };
                        let site = |changing: &Option<Vec<&'static str>>, discard: bool| {
                            let (mode, keys) = match changing {
                                Some(keys) if keys.is_empty() => (1, "null".into()),
                                Some(keys) => (2, serde_json::to_string(keys).unwrap()),
                                None => (0, "null".into()),
                            };
                            format!("__btSite({origin}, {discard}, {mode}, {keys}{mask_hint})")
                        };
                        let table = site_table(&self.source_hash);
                        let mut cache_fixed_object = None;
                        let (argument, prefix, changing) = if let Some(options) =
                            call.arguments.get(index).and_then(|a| a.as_expression())
                        {
                            let changing = if invariant(options, &self.constants, true) {
                                if matches!(
                                    options.get_inner_expression(),
                                    Expression::ObjectExpression(_)
                                ) && invariant(options, &self.constants, false)
                                {
                                    cache_fixed_object = Some(options.span());
                                }
                                Some(vec![])
                            } else {
                                changing_options(options, &self.constants)
                            };
                            (options.span(), "", changing)
                        } else if call.arguments.len() == index
                            && let Some(argument) = call.arguments.last()
                            && argument.as_expression().is_some()
                        {
                            (argument.span(), "undefined, ", Some(vec![]))
                        } else {
                            return;
                        };
                        let first = self.sites.len();
                        self.sites.push(site(&changing, discard));
                        let offset = if self.parallel_requests.contains(&(span.start, span.end)) {
                            self.sites.push(site(&changing, true));
                            " + __btDrop"
                        } else {
                            ""
                        };
                        if let Some(opts_span) = cache_fixed_object {
                            self.insert(
                                opts_span.start as usize,
                                format!("({table}[{first}].o ??= "),
                            );
                            self.insert(
                                argument.end as usize,
                                format!("), {prefix}{table}[{first}{offset}]"),
                            );
                        } else {
                            self.insert(
                                argument.end as usize,
                                format!(", {prefix}{table}[{first}{offset}]"),
                            );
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

use super::{MANIFEST, Project, bindings, diagnostic, scan_vars};
use crate::{Diagnostic, Severity, load::Loaded};
use oxc_allocator::Allocator;
use oxc_ast::AstKind;
use oxc_ast::ast::{Declaration, Expression, ObjectPropertyKind, Statement};
use oxc_ast_visit::Visit;
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::{GetSpan, SourceType};
use serde_json::{Value, json};
use std::collections::HashSet;

fn position(text: &str, offset: u32) -> (usize, usize) {
    let before = &text[..offset as usize];
    (
        before.bytes().filter(|b| *b == b'\n').count() + 1,
        before.rsplit('\n').next().unwrap_or("").chars().count() + 1,
    )
}

impl Project {
    /// Use the longest literal property path that exists in the user's configuration.
    pub fn locate(&self, diagnostic: &mut Diagnostic) {
        if diagnostic.line != 0 {
            return;
        }
        let Some(module) = self.files.iter().find(|f| f.path == self.entry) else {
            return;
        };
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, &module.source, SourceType::ts()).parse();
        struct Location<'d> {
            path: Vec<&'d str>,
            message: &'d str,
            best: usize,
            offset: u32,
        }
        impl<'a> Visit<'a> for Location<'_> {
            fn enter_node(&mut self, kind: AstKind<'a>) {
                match kind {
                    AstKind::CallExpression(call) if matches!(&call.callee,Expression::Identifier(id) if id.name=="defineProject") =>
                    {
                        let Some(mut value) =
                            call.arguments.first().and_then(|a| a.as_expression())
                        else {
                            return;
                        };
                        if self.best == 0 {
                            self.offset = call.span.start;
                        }
                        for (i, segment) in self.path.iter().enumerate() {
                            match value.get_inner_expression() {
                                Expression::ObjectExpression(obj) => {
                                    let Some(p) = obj.properties.iter().find_map(|p| match p {
                                        ObjectPropertyKind::ObjectProperty(p)
                                            if p.key
                                                .static_name()
                                                .is_some_and(|k| k == *segment) =>
                                        {
                                            Some(p)
                                        }
                                        _ => None,
                                    }) else {
                                        break;
                                    };
                                    self.offset = p.key.span().start;
                                    self.best = i + 1;
                                    value = &p.value;
                                }
                                Expression::ArrayExpression(a) => {
                                    let Some(elem) = segment
                                        .parse::<usize>()
                                        .ok()
                                        .and_then(|i| a.elements.get(i))
                                        .and_then(|e| e.as_expression())
                                    else {
                                        break;
                                    };
                                    self.offset = elem.span().start;
                                    self.best = i + 1;
                                    value = elem;
                                }
                                _ => break,
                            }
                        }
                    }
                    AstKind::ObjectProperty(p)
                        if self.path.is_empty()
                            && p.key.static_name().is_some_and(|k| {
                                self.message
                                    .contains(&format!("unknown field `{}`", k.display()))
                            }) =>
                    {
                        self.best = 1;
                        self.offset = p.key.span().start;
                    }
                    AstKind::StringLiteral(s)
                        if self.path.is_empty()
                            && s.value.as_str().is_some_and(|v| {
                                self.message.contains(&format!("input: {v}"))
                                    || self.message.contains(&format!("secret({v:?})"))
                            }) =>
                    {
                        self.best = 1;
                        self.offset = s.span.start;
                    }
                    _ => {}
                }
            }
        }
        let mut scan = Location {
            path: diagnostic
                .path
                .split(['.', '[', ']'])
                .filter(|s| !s.is_empty())
                .collect(),
            message: &diagnostic.message,
            best: 0,
            offset: 0,
        };
        scan.visit_program(&parsed.program);
        if scan.best == 0 && scan.path.is_empty() {
            for other in self.files.iter().filter(|m| m.path != self.entry) {
                let arena = Allocator::default();
                let ast = Parser::new(&arena, &other.source, SourceType::ts()).parse();
                let mut local = Location {
                    path: vec![],
                    message: &diagnostic.message,
                    best: 0,
                    offset: 0,
                };
                local.visit_program(&ast.program);
                if local.best > 0 {
                    (diagnostic.line, diagnostic.column) = position(&other.source, local.offset);
                    diagnostic.file = self.root.join(&other.path);
                    return;
                }
            }
        }
        (diagnostic.line, diagnostic.column) = position(&module.source, scan.offset);
        diagnostic.file = self.root.join(&module.path);
    }

    pub fn source_diagnostics(&self, loaded: &Loaded) -> Vec<Diagnostic> {
        let mut out = Vec::new();
        let known: HashSet<_> = self
            .files
            .iter()
            .flat_map(|f| scan_vars(&f.path, &f.source))
            .map(|v| v.name)
            .collect();
        let mut uncertain = false;
        let mut known = known;
        if let Some(plan) = &loaded.plan {
            for profile in plan.profiles.values() {
                known.extend(profile.variables.keys().cloned());
                for file in &profile.files {
                    let Some(csv) = file.csv() else {
                        uncertain = true;
                        continue;
                    };
                    if !csv.variables.is_empty() {
                        known.extend(csv.variables);
                        continue;
                    }
                    let delimiter = csv.delimiter.as_deref().unwrap_or(",").as_bytes();
                    let path = self.root.join(&csv.file);
                    if delimiter.len() == 1
                        && let Ok(input) = crate::archive::reader(&path)
                        && let Some(Ok(header)) = csv::ReaderBuilder::new()
                            .delimiter(delimiter[0])
                            .quoting(csv.quoted != Some(false))
                            .has_headers(false)
                            .from_reader(input)
                            .records()
                            .next()
                    {
                        known.extend(header.iter().map(|s| s.trim().to_owned()));
                    } else {
                        uncertain = true;
                    }
                }
            }
        }
        let mut pauses = Vec::new();
        let mut reads = Vec::new();
        for module in &self.files {
            let allocator = Allocator::default();
            let parsed = Parser::new(&allocator, &module.source, SourceType::ts()).parse();
            let semantic = SemanticBuilder::new().build(&parsed.program);
            let bindings =
                bindings::Bindings::discover(&parsed.program, semantic.semantic.scoping());
            struct Reads<'s> {
                vu: bindings::Bindings<'s>,
                names: Vec<(String, u32)>,
                unknown: bool,
                pauses: Vec<(String, Option<String>)>,
                parents: Vec<Option<u32>>,
                csv: Vec<(u32, String, Option<Value>)>,
            }
            impl<'a> Visit<'a> for Reads<'_> {
                fn enter_node(&mut self, kind: AstKind<'a>) {
                    let vars = |e: &Expression| matches!(e.get_inner_expression(),Expression::StaticMemberExpression(m) if m.property.name=="vars" && self.vu.is_vu(&m.object));
                    let key = |e: &Expression| match e.get_inner_expression() {
                        Expression::StaticMemberExpression(m) if vars(&m.object) => {
                            Some(m.property.name.to_string())
                        }
                        _ => None,
                    };
                    if let AstKind::CallExpression(c) = kind
                        && matches!(&c.callee,Expression::StaticMemberExpression(m) if self.vu.is_vu(&m.object)&&m.property.name=="sleep")
                        && let Some(arg) = c.arguments.first().and_then(|a| a.as_expression())
                    {
                        if let Some(name) = key(arg) {
                            self.pauses.push((name, None));
                        }
                        if let Expression::ObjectExpression(o) = arg.get_inner_expression() {
                            for outer in &o.properties {
                                if let ObjectPropertyKind::ObjectProperty(p) = outer
                                    && (p.key.is_specific_static_name("random")
                                        || p.key.is_specific_static_name("gaussian"))
                                    && let Expression::ObjectExpression(bounds) =
                                        p.value.get_inner_expression()
                                {
                                    let find = |field: &str| {
                                        bounds.properties.iter().find_map(|p| match p {
                                            ObjectPropertyKind::ObjectProperty(p)
                                                if p.key.is_specific_static_name(field) =>
                                            {
                                                key(&p.value)
                                            }
                                            _ => None,
                                        })
                                    };
                                    if let Some(min) = find("min") {
                                        self.pauses.push((min, find("max")));
                                    } else if let Some(max) = find("max") {
                                        self.pauses.push((max, None));
                                    }
                                }
                            }
                        }
                    }
                    if let AstKind::StaticMemberExpression(m) = kind
                        && m.property.name == "vars"
                        && self.vu.is_vu(&m.object)
                        && self.parents.last() != Some(&Some(m.span.start))
                    {
                        self.unknown = true;
                    }
                    self.parents.push(match kind {
                        AstKind::StaticMemberExpression(m) => Some(m.object.span().start),
                        _ => None,
                    });
                    match kind {
                        AstKind::StaticMemberExpression(m) if vars(&m.object) => self
                            .names
                            .push((m.property.name.to_string(), m.property.span.start)),
                        AstKind::ComputedMemberExpression(m) if vars(&m.object) => {
                            self.unknown = true
                        }
                        AstKind::CallExpression(call)
                            if self.vu.host(&call.callee, "csv")
                                || matches!(&call.callee,Expression::StaticMemberExpression(m) if m.property.name=="csv" && self.vu.is_vu(&m.object)) =>
                        {
                            if let Some(Expression::StringLiteral(path)) =
                                call.arguments.first().and_then(|a| a.as_expression())
                            {
                                let options = call.arguments.get(1).map_or(Some(json!({})), |a| {
                                    a.as_expression().and_then(literal)
                                });
                                self.csv.push((
                                    path.span.start,
                                    path.value.as_str().unwrap_or_default().into(),
                                    options,
                                ));
                            }
                        }
                        AstKind::ObjectProperty(p)
                            if (p.key.is_specific_static_name("extract")
                                || p.key.is_specific_static_name("variables"))
                                && !matches!(p.value.get_inner_expression(),Expression::ObjectExpression(o) if o.properties.iter().all(|x|matches!(x,ObjectPropertyKind::ObjectProperty(p) if !p.computed))) =>
                        {
                            self.unknown = true;
                        }
                        _ => {}
                    }
                }
                fn leave_node(&mut self, _: AstKind<'a>) {
                    self.parents.pop();
                }
            }
            let mut scan = Reads {
                vu: bindings,
                names: vec![],
                unknown: false,
                pauses: vec![],
                parents: vec![],
                csv: vec![],
            };
            scan.visit_program(&parsed.program);
            for (at, path, options) in scan.csv {
                let report = |code, message| {
                    let (line, column) = position(&module.source, at);
                    Diagnostic {
                        severity: Severity::Error,
                        code,
                        message,
                        file: self.root.join(&module.path),
                        line,
                        column,
                        path: String::new(),
                    }
                };
                if self.root.join(&path).canonicalize().ok().is_none_or(|p| {
                    !p.is_file() || !p.starts_with(self.root.canonicalize().unwrap_or_default())
                }) {
                    out.push(report(
                        "missing-file",
                        format!("CSV file {path:?} must exist within the project"),
                    ));
                }
                if let Some(Value::Object(mut opts)) = options {
                    opts.insert("file".into(), json!(path));
                    match serde_json::from_value::<crate::model::Csv>(Value::Object(opts)) {
                        Err(err) => out.push(report("csv-options", err.to_string())),
                        Ok(csv) if csv.delimiter.as_ref().is_some_and(|s| s.len() != 1) => out
                            .push(report(
                                "csv-options",
                                "delimiter must be a single ASCII byte".into(),
                            )),
                        Ok(csv) if csv.header == Some(false) && csv.variables.is_empty() => out
                            .push(report(
                                "csv-header",
                                "header: false requires explicit variables".into(),
                            )),
                        _ => {}
                    }
                }
            }
            pauses.extend(scan.pauses);
            uncertain |= scan.unknown;
            for (name, offset) in scan.names {
                if known.contains(&name) {
                    continue;
                }
                let (line, column) = position(&module.source, offset);
                reads.push(Diagnostic {
                    severity: Severity::Warning,
                    code: "unset-variable",
                    message: format!("vu.vars.{name} is read but never set in this project"),
                    file: self.root.join(&module.path),
                    line,
                    column,
                    path: String::new(),
                });
            }
        }
        if !uncertain {
            out.extend(reads);
        }
        // A standalone flow does not own its containing directory.
        let mut dirs = if self.entry == MANIFEST {
            vec![self.root.clone()]
        } else {
            vec![]
        };
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    let name = entry.file_name();
                    if !name.to_string_lossy().starts_with('.')
                        && !matches!(
                            name.to_str(),
                            Some("node_modules" | "target" | "recorded" | "dist")
                        )
                        && !path.join(MANIFEST).exists()
                    {
                        dirs.push(path);
                    }

                    continue;
                }
                if !kind.is_file()
                    || path.extension().is_none_or(|e| e != "ts")
                    || path.to_string_lossy().ends_with(".d.ts")
                    || self.files.iter().any(|m| self.root.join(&m.path) == path)
                {
                    continue;
                }
                let Ok(source) = std::fs::read_to_string(&path) else {
                    continue;
                };
                if let Some(at) = flow_call(&source) {
                    let (line, column) = position(&source, at);
                    out.push(Diagnostic {
                        severity: Severity::Warning,
                        code: "unimported-flow",
                        message: "No module imports this flow module".into(),
                        file: path,
                        line,
                        column,
                        path: String::new(),
                    });
                }
            }
        }
        if let Some(plan) = &loaded.plan {
            for (profile_id, profile) in &plan.profiles {
                for (low, high) in &pauses {
                    let mut durations = Vec::new();
                    for name in [Some(low), high.as_ref()].into_iter().flatten() {
                        if let Some(value) = profile.variables.get(name) {
                            match crate::duration::parse(&value.as_text()) {
                                Ok(d) => durations.push(d),
                                Err(message) => {
                                    let mut d = diagnostic(
                                        &self.root.join(&self.entry),
                                        "think-duration",
                                        message,
                                    );
                                    d.path = format!("profiles.{profile_id}.variables.{name}");
                                    self.locate(&mut d);
                                    out.push(d);
                                }
                            }
                        }
                    }
                    if durations.len() == 2 && durations[0] > durations[1] {
                        let mut d = diagnostic(
                            &self.root.join(&self.entry),
                            "think-range",
                            "minimum think time exceeds maximum",
                        );
                        d.path = format!("profiles.{profile_id}.variables.{low}");
                        self.locate(&mut d);
                        out.push(d);
                    }
                }
            }
            for m in self.files.iter().filter(|m| m.path != self.entry) {
                for (name, at) in exported_flows(&m.source) {
                    let id = format!("{}#{name}", m.path);
                    if plan.tests.values().any(|t| {
                        t.flows.iter().any(|w| w.flow == id)
                            || t.setup.contains(&id)
                            || t.teardown.contains(&id)
                    }) {
                        continue;
                    }
                    let (line, column) = position(&m.source, at);
                    out.push(Diagnostic {
                        severity: Severity::Info,
                        code: "unused-flow",
                        message: format!("Imported flow {name} is used by no test"),
                        file: self.root.join(&m.path),
                        line,
                        column,
                        path: String::new(),
                    });
                }
            }
        }
        out.sort_by(|a, b| {
            (&a.file, a.line, a.column, a.code).cmp(&(&b.file, b.line, b.column, b.code))
        });
        out.dedup();
        out
    }
}
fn flow_call(source: &str) -> Option<u32> {
    struct Flow(Option<u32>);
    impl<'a> Visit<'a> for Flow {
        fn enter_node(&mut self, kind: AstKind<'a>) {
            if let AstKind::CallExpression(c) = kind
                && matches!(&c.callee,Expression::Identifier(id) if id.name=="flow")
            {
                self.0.get_or_insert(c.span.start);
            }
        }
    }
    let alloc = Allocator::default();
    let parsed = Parser::new(&alloc, source, SourceType::ts()).parse();
    let mut visitor = Flow(None);
    visitor.visit_program(&parsed.program);
    visitor.0
}

fn literal(expr: &Expression) -> Option<Value> {
    match expr.get_inner_expression() {
        Expression::StringLiteral(s) => Some(json!(s.value.as_str()?)),
        Expression::NumericLiteral(n) => Some(json!(n.value)),
        Expression::BooleanLiteral(b) => Some(json!(b.value)),
        Expression::ArrayExpression(a) => Some(Value::Array(
            a.elements
                .iter()
                .map(|e| literal(e.as_expression()?))
                .collect::<Option<_>>()?,
        )),
        Expression::ObjectExpression(o) => {
            let mut map = serde_json::Map::new();
            for p in &o.properties {
                let ObjectPropertyKind::ObjectProperty(p) = p else {
                    return None;
                };
                if p.computed {
                    return None;
                }
                map.insert(p.key.static_name()?.as_str()?.into(), literal(&p.value)?);
            }
            Some(Value::Object(map))
        }
        _ => None,
    }
}
fn exported_flows(source: &str) -> Vec<(String, u32)> {
    let alloc = Allocator::default();
    let parsed = Parser::new(&alloc, source, SourceType::ts()).parse();
    let semantic = SemanticBuilder::new().build(&parsed.program);
    let bindings = bindings::Bindings::discover(&parsed.program, semantic.semantic.scoping());
    let mut result = Vec::new();
    for statement in &parsed.program.body {
        match statement {
            Statement::ExportDefaultDeclaration(d) => {
                if let Some(Expression::CallExpression(c)) = d.declaration.as_expression()
                    && bindings.host(&c.callee, "flow")
                {
                    result.push(("default".into(), c.span.start));
                }
            }
            Statement::ExportDeclaration(d) => {
                if let Declaration::VariableDeclaration(v) = &d.declaration {
                    for binding in &v.declarations {
                        if let Some(Expression::CallExpression(c)) = &binding.init
                            && bindings.host(&c.callee, "flow")
                            && let Some(id) = binding.id.get_identifier_name()
                        {
                            result.push((id.to_string(), c.span.start));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    result
}

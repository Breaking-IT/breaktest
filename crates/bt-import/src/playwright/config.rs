//! Playwright's options (`use` of the configuration, a project or `test.use`) as bt's browser
//! settings, and the configuration file itself (`playwright.config.ts`): its `use`, projects
//! and where the tests are.
use super::text::duration;
use super::{Finding, Level};
use bt_plan::ts_syntax::{property, quote};
use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};

/// Browser settings and the base URL, as TypeScript values.
#[derive(Clone, Default, Debug)]
pub(super) struct Settings {
    pub base_url: Option<String>,
    /// `viewport`, `timeout`, `navigationTimeout`, `screenshots`.
    pub browser: Vec<(String, String)>,
    /// Options of the browser context.
    pub context: Vec<(String, String)>,
}

fn set(list: &mut Vec<(String, String)>, key: &str, value: String) {
    match list.iter_mut().find(|(k, _)| k == key) {
        Some(entry) => entry.1 = value,
        None => list.push((key.to_owned(), value)),
    }
}

impl Settings {
    /// `other` over these.
    pub fn merge(&mut self, other: &Settings) {
        if other.base_url.is_some() {
            self.base_url.clone_from(&other.base_url);
        }
        for (k, v) in &other.browser {
            set(&mut self.browser, k, v.clone());
        }
        for (k, v) in &other.context {
            set(&mut self.context, k, v.clone());
        }
    }

    pub fn is_empty(&self) -> bool {
        self.base_url.is_none() && self.browser.is_empty() && self.context.is_empty()
    }

    /// The browser settings as an object literal at `indent`; `base_url` puts the base URL in
    /// the context (a flow's override), where a profile has it as `http.baseUrl`.
    pub fn browser_text(&self, indent: usize, base_url: bool) -> Option<String> {
        let mut context = self.context.clone();
        if base_url && let Some(url) = &self.base_url {
            set(&mut context, "baseURL", url.clone());
        }
        if self.browser.is_empty() && context.is_empty() {
            return None;
        }
        let pad = " ".repeat(indent + 4);
        let mut out = String::from("{\n");
        for (k, v) in &self.browser {
            out.push_str(&format!("{pad}{}: {v},\n", property(k)));
        }
        if !context.is_empty() {
            out.push_str(&format!("{pad}context: {{\n"));
            for (k, v) in &context {
                out.push_str(&format!("{pad}  {}: {v},\n", property(k)));
            }
            out.push_str(&format!("{pad}}},\n"));
        }
        out.push_str(&" ".repeat(indent + 2));
        out.push('}');
        Some(out)
    }
}

/// Options of a browser context bt takes as they are.
const CONTEXT: &[&str] = &[
    "locale",
    "timezoneId",
    "userAgent",
    "extraHTTPHeaders",
    "ignoreHTTPSErrors",
    "javaScriptEnabled",
    "deviceScaleFactor",
    "isMobile",
    "hasTouch",
    "colorScheme",
    "reducedMotion",
    "geolocation",
    "permissions",
    "offline",
    "httpCredentials",
    "bypassCSP",
    "serviceWorkers",
];

/// The settings of a `use` object; what has no counterpart is reported.
pub(super) fn settings(
    object: &ObjectExpression,
    src: &str,
    report: &mut dyn FnMut(Level, Span, String),
) -> Settings {
    let mut out = Settings::default();
    for p in &object.properties {
        let p = match p {
            ObjectPropertyKind::ObjectProperty(p) => p,
            ObjectPropertyKind::SpreadProperty(s) => {
                let written = &src[s.span.start as usize..s.span.end as usize];
                let chromium = written.contains("Chrome") || written.contains("Edge");
                let desktop = written.contains("Desktop");
                if chromium && desktop {
                    report(
                        Level::Info,
                        s.span,
                        format!(
                            "{written} is left out: bt runs Chromium with Playwright's default viewport (1280×720)"
                        ),
                    );
                } else {
                    report(
                        Level::Warning,
                        s.span,
                        format!(
                            "{written} is not expanded: bt runs Chromium; set viewport, userAgent, isMobile, hasTouch and deviceScaleFactor for the device yourself"
                        ),
                    );
                }
                continue;
            }
        };
        let Some(key) = (!p.computed)
            .then(|| p.key.static_name())
            .flatten()
            .and_then(|k| k.as_str().map(str::to_owned))
        else {
            report(
                Level::Warning,
                p.span,
                "a computed option is left out".into(),
            );
            continue;
        };
        let value = value_text(&p.value, src);
        let Some(value) = value else {
            report(
                Level::Warning,
                p.span,
                format!(
                    "the option {key} is not a literal value and is left out: set it in the browser settings yourself"
                ),
            );
            continue;
        };
        match key.as_str() {
            "baseURL" => out.base_url = Some(value),
            "viewport" => set(&mut out.browser, "viewport", value),
            "actionTimeout" | "navigationTimeout" => {
                let name = if key == "actionTimeout" { "timeout" } else { "navigationTimeout" };
                match p.value.get_inner_expression() {
                    Expression::NumericLiteral(n) if n.value > 0.0 => {
                        set(&mut out.browser, name, quote(&duration(n.value)))
                    }
                    Expression::NumericLiteral(_) => report(Level::Info, p.span, format!("{key}: 0 (no limit) is left out: bt's limit applies")),
                    _ => report(Level::Warning, p.span, format!("{key} is not a number of milliseconds and is left out")),
                }
            }
            "screenshot" => match value.trim_matches(['"', '\'']) {
                "off" => set(&mut out.browser, "screenshots", "{ onError: false }".into()),
                _ => report(Level::Info, p.span, "screenshot: bt takes a screenshot of each failed transaction by default".into()),
            },
            k if CONTEXT.contains(&k) => set(&mut out.context, k, value),
            "headless" | "channel" | "launchOptions" | "trace" | "video" | "connectOptions"
            | "acceptDownloads" => report(
                Level::Info,
                p.span,
                format!("{key} is left out: bt starts and owns the browser"),
            ),
            "browserName" => {
                if !value.contains("chromium") {
                    report(Level::Warning, p.span, format!("browserName {value}: bt runs Chromium"));
                }
            }
            "storageState" => report(Level::Warning, p.span, "storageState (a signed-in state from a file) has no counterpart: sign in in the flow, or over HTTP with vu.post and vu.cookiesToBrowser()".into()),
            "testIdAttribute" => report(Level::Warning, p.span, format!("testIdAttribute {value}: bt's getByTestId uses data-testid; select with page.locator('[{}=...]') instead", value.trim_matches(['"', '\'']))),
            "proxy" => report(Level::Warning, p.span, "proxy is left out: set http.proxy in the profile, which the browser uses too".into()),
            other => report(Level::Warning, p.span, format!("the option {other} has no counterpart in bt's browser settings and is left out")),
        }
    }
    out
}

/// A literal value as TypeScript: strings, numbers, booleans, null, and objects and arrays of
/// them; `process.env.NAME` is `env("NAME", "")`, with a literal fallback after `??` or `||`.
pub(super) fn value_text(expr: &Expression, src: &str) -> Option<String> {
    let text = |span: Span| src[span.start as usize..span.end as usize].to_owned();
    match expr.get_inner_expression() {
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_) => Some(text(expr.span())),
        Expression::TemplateLiteral(t) if t.expressions.is_empty() => Some(text(t.span)),
        Expression::UnaryExpression(u)
            if u.operator == UnaryOperator::UnaryNegation
                && matches!(u.argument, Expression::NumericLiteral(_)) =>
        {
            Some(text(u.span))
        }
        Expression::ArrayExpression(a) => {
            let mut items = Vec::new();
            for e in &a.elements {
                items.push(value_text(e.as_expression()?, src)?);
            }
            Some(format!("[{}]", items.join(", ")))
        }
        Expression::ObjectExpression(o) => {
            let mut items = Vec::new();
            for p in &o.properties {
                let ObjectPropertyKind::ObjectProperty(p) = p else {
                    return None;
                };
                if p.computed || p.method {
                    return None;
                }
                let key = text(p.key.span());
                items.push(format!("{key}: {}", value_text(&p.value, src)?));
            }
            Some(format!("{{ {} }}", items.join(", ")))
        }
        Expression::LogicalExpression(l)
            if matches!(l.operator, LogicalOperator::Coalesce | LogicalOperator::Or) =>
        {
            let name = env_name(&l.left)?;
            let fallback = match l.right.get_inner_expression() {
                Expression::StringLiteral(_) => text(l.right.span()),
                _ => return None,
            };
            Some(format!("env({}, {fallback})", quote(&name)))
        }
        e => env_name(e).map(|name| format!("env({}, \"\")", quote(&name))),
    }
}

fn env_name(expr: &Expression) -> Option<String> {
    let (object, name) = match expr.get_inner_expression() {
        Expression::StaticMemberExpression(m) => (&m.object, m.property.name.to_string()),
        Expression::ComputedMemberExpression(m) => match &m.expression {
            Expression::StringLiteral(s) => (&m.object, s.value.as_str()?.to_owned()),
            _ => return None,
        },
        _ => return None,
    };
    let Expression::StaticMemberExpression(env) = object.get_inner_expression() else {
        return None;
    };
    (env.property.name == "env" && env.object.get_inner_expression().is_specific_id("process"))
        .then_some(name)
}

/// A Playwright project of the configuration.
#[derive(Debug, Clone)]
pub(super) struct Project {
    pub name: String,
    pub settings: Settings,
    pub test_match: Option<Vec<regex::Regex>>,
    pub test_dir: Option<String>,
    pub dependencies: Vec<String>,
}

/// What bt takes from a Playwright configuration.
#[derive(Debug, Default)]
pub(super) struct Config {
    pub test_dir: Option<String>,
    pub test_match: Option<Vec<regex::Regex>>,
    pub settings: Settings,
    pub projects: Vec<Project>,
    pub findings: Vec<Finding>,
}

/// The tests Playwright finds by default.
pub(super) fn default_match() -> Vec<regex::Regex> {
    vec![regex::Regex::new(r"(^|/)[^/]*\.(spec|test)\.(c|m)?[jt]sx?$").expect("a regex")]
}

pub(super) fn read(source: &str, file: &str, source_type: SourceType) -> Result<Config, String> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, source_type).parse();
    if !parsed.diagnostics.is_empty() {
        return Err(format!(
            "{file}: {}",
            parsed
                .diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }
    let program = &parsed.program;
    let mut config = Config::default();
    let line = |span: Span| Some(super::text::line_of(source, span.start as usize));
    let mut findings: Vec<Finding> = Vec::new();
    let mut report = |level: Level, span: Span, message: String| {
        findings.push(Finding {
            level,
            file: Some(file.to_owned()),
            line: line(span),
            message,
        })
    };
    // `export default defineConfig({...})`, `export default {...}`, an identifier for one, or
    // `module.exports = ...`.
    let mut root: Option<&Expression> = None;
    for statement in &program.body {
        match statement {
            Statement::ExportDefaultDeclaration(d) => {
                root = d.declaration.as_expression();
            }
            Statement::ExpressionStatement(s) => {
                if let Expression::AssignmentExpression(a) = &s.expression
                    && src_of(source, a.left.span()) == "module.exports"
                {
                    root = Some(&a.right);
                }
            }
            _ => {}
        }
    }
    let mut object = None;
    let mut expr = root;
    for _ in 0..3 {
        let Some(e) = expr else { break };
        match e.get_inner_expression() {
            Expression::ObjectExpression(o) => {
                object = Some(&**o);
                break;
            }
            Expression::CallExpression(c) => {
                expr = c.arguments.first().and_then(Argument::as_expression)
            }
            Expression::Identifier(id) => {
                expr = program.body.iter().find_map(|s| {
                    let declaration = match s {
                        Statement::VariableDeclaration(d) => d,
                        Statement::ExportDeclaration(e) => match &e.declaration {
                            Declaration::VariableDeclaration(d) => d,
                            _ => return None,
                        },
                        _ => return None,
                    };
                    declaration.declarations.iter().find_map(|d| {
                        (d.id
                            .get_binding_identifier()
                            .is_some_and(|b| b.name == id.name))
                        .then_some(d.init.as_ref())
                        .flatten()
                    })
                });
            }
            _ => break,
        }
    }
    let Some(object) = object else {
        report(Level::Warning, Span::default(), "the configuration object was not found (export default defineConfig({ ... })): its settings and projects are left out".into());
        config.findings = findings;
        return Ok(config);
    };
    for p in &object.properties {
        let ObjectPropertyKind::ObjectProperty(p) = p else {
            report(
                Level::Warning,
                p.span(),
                "a spread in the configuration is left out".into(),
            );
            continue;
        };
        let key = src_of(source, p.key.span())
            .trim_matches(['"', '\''])
            .to_owned();
        match key.as_str() {
            "testDir" => config.test_dir = string(&p.value),
            "testMatch" => config.test_match = matchers(&p.value, source),
            "use" => match p.value.get_inner_expression() {
                Expression::ObjectExpression(o) => {
                    config.settings = settings(o, source, &mut report)
                }
                _ => report(
                    Level::Warning,
                    p.span,
                    "use is not an object literal and is left out".into(),
                ),
            },
            "projects" => match p.value.get_inner_expression() {
                Expression::ArrayExpression(a) => {
                    for element in &a.elements {
                        match element
                            .as_expression()
                            .map(Expression::get_inner_expression)
                        {
                            Some(Expression::ObjectExpression(o)) => {
                                config.projects.push(project(o, source, &mut report));
                            }
                            _ => report(
                                Level::Warning,
                                element.span(),
                                "a project that is not an object literal is left out".into(),
                            ),
                        }
                    }
                }
                _ => report(
                    Level::Warning,
                    p.span,
                    "projects is not an array literal and is left out".into(),
                ),
            },
            "workers" | "fullyParallel" => report(
                Level::Info,
                p.span,
                format!(
                    "{key} is left out: each flow runs with 1 user once in the converted test; set users, loops and duration for a load test"
                ),
            ),
            "retries"
            | "forbidOnly"
            | "reporter"
            | "timeout"
            | "outputDir"
            | "snapshotDir"
            | "snapshotPathTemplate"
            | "expect"
            | "metadata"
            | "grep"
            | "grepInvert"
            | "preserveOutput"
            | "quiet"
            | "maxFailures"
            | "reportSlowTests"
            | "updateSnapshots"
            | "testIgnore"
            | "name"
            | "tsconfig"
            | "respectGitIgnore"
            | "shard" => report(
                Level::Info,
                p.span,
                format!("{key} is left out: it has no counterpart in a bt project"),
            ),
            "webServer" => report(
                Level::Warning,
                p.span,
                "webServer is left out: start the application before validating or running".into(),
            ),
            "globalSetup" | "globalTeardown" => report(
                Level::Warning,
                p.span,
                format!("{key} is left out: make it a flow of the test's setup or teardown"),
            ),
            other => report(
                Level::Warning,
                p.span,
                format!("{other} is left out: unknown to the conversion"),
            ),
        }
    }
    config.findings = findings;
    Ok(config)
}

fn project(
    object: &ObjectExpression,
    source: &str,
    report: &mut dyn FnMut(Level, Span, String),
) -> Project {
    let mut project = Project {
        name: String::new(),
        settings: Settings::default(),
        test_match: None,
        test_dir: None,
        dependencies: Vec::new(),
    };
    for p in &object.properties {
        let ObjectPropertyKind::ObjectProperty(p) = p else {
            continue;
        };
        let key = src_of(source, p.key.span())
            .trim_matches(['"', '\''])
            .to_owned();
        match key.as_str() {
            "name" => project.name = string(&p.value).unwrap_or_default(),
            "use" => match p.value.get_inner_expression() {
                Expression::ObjectExpression(o) => project.settings = settings(o, source, report),
                _ => report(
                    Level::Warning,
                    p.span,
                    "the project's use is not an object literal and is left out".into(),
                ),
            },
            "testMatch" => project.test_match = matchers(&p.value, source),
            "testDir" => project.test_dir = string(&p.value),
            "dependencies" => {
                if let Expression::ArrayExpression(a) = p.value.get_inner_expression() {
                    project.dependencies = a
                        .elements
                        .iter()
                        .filter_map(|e| e.as_expression().and_then(string))
                        .collect();
                }
            }
            "teardown" => report(
                Level::Warning,
                p.span,
                "the project's teardown is left out: add its flows to the test's teardown".into(),
            ),
            other => report(
                Level::Info,
                p.span,
                format!("the project's {other} is left out"),
            ),
        }
    }
    if project.name.is_empty() {
        project.name = "default".into();
    }
    project
}

fn src_of(source: &str, span: Span) -> &str {
    &source[span.start as usize..span.end as usize]
}

fn string(expr: &Expression) -> Option<String> {
    match expr.get_inner_expression() {
        Expression::StringLiteral(s) => s.value.as_str().map(str::to_owned),
        Expression::TemplateLiteral(t) if t.expressions.is_empty() => t
            .quasis
            .first()
            .and_then(|q| q.value.cooked.as_ref())
            .and_then(|c| c.as_str().map(str::to_owned)),
        _ => None,
    }
}

/// `testMatch`: a glob, a regular expression, or a list of them.
fn matchers(expr: &Expression, source: &str) -> Option<Vec<regex::Regex>> {
    match expr.get_inner_expression() {
        Expression::ArrayExpression(a) => {
            let mut all = Vec::new();
            for e in &a.elements {
                all.extend(matchers(e.as_expression()?, source)?);
            }
            Some(all)
        }
        Expression::RegExpLiteral(r) => {
            let pattern = r.regex.pattern.text.as_str();
            let flags = if r.regex.flags.to_string().contains('i') {
                "(?i)"
            } else {
                ""
            };
            regex::Regex::new(&format!("{flags}{pattern}"))
                .ok()
                .map(|r| vec![r])
        }
        e => string(e)
            .and_then(|glob| glob_regex(&glob))
            .map(|r| vec![r]),
    }
}

/// A glob as Playwright matches it against a test file's path.
pub(super) fn glob_regex(glob: &str) -> Option<regex::Regex> {
    let mut out = String::from("(^|/)");
    let mut chars = glob.trim_start_matches("./").chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '*' if chars.peek() == Some(&'*') => {
                chars.next();
                if chars.peek() == Some(&'/') {
                    chars.next();
                    out.push_str("(.*/)?");
                } else {
                    out.push_str(".*");
                }
            }
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            c => out.push_str(&regex::escape(&c.to_string())),
        }
    }
    out.push('$');
    regex::Regex::new(&out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_match_paths() {
        let r = glob_regex("**/*.e2e.ts").unwrap();
        assert!(r.is_match("tests/shop/cart.e2e.ts"));
        assert!(r.is_match("cart.e2e.ts"));
        assert!(!r.is_match("cart.spec.ts"));
        assert!(default_match()[0].is_match("tests/login.spec.ts"));
        assert!(!default_match()[0].is_match("tests/pages/login.ts"));
    }

    #[test]
    fn reads_use_projects_and_test_dir() {
        let source = "import { defineConfig, devices } from '@playwright/test';\nexport default defineConfig({\n  testDir: './tests',\n  workers: 4,\n  use: { baseURL: process.env.BASE_URL ?? 'https://shop.example.test', actionTimeout: 10000, locale: 'nl-NL', trace: 'on-first-retry' },\n  projects: [\n    { name: 'setup', testMatch: /.*\\.setup\\.ts/ },\n    { name: 'chromium', use: { ...devices['Desktop Chrome'], viewport: { width: 1600, height: 900 } }, dependencies: ['setup'] },\n  ],\n});\n";
        let config = read(source, "playwright.config.ts", SourceType::ts()).unwrap();
        assert_eq!(config.test_dir.as_deref(), Some("./tests"));
        assert_eq!(
            config.settings.base_url.as_deref(),
            Some("env(\"BASE_URL\", 'https://shop.example.test')")
        );
        assert_eq!(
            config.settings.browser,
            vec![("timeout".to_owned(), "\"10s\"".to_owned())]
        );
        assert_eq!(config.projects.len(), 2);
        assert!(config.projects[0].test_match.as_ref().unwrap()[0].is_match("tests/auth.setup.ts"));
        assert_eq!(config.projects[1].dependencies, ["setup"]);
        assert_eq!(config.projects[1].settings.browser[0].0, "viewport");
    }
}

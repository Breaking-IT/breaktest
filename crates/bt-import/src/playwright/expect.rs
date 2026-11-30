//! Playwright's `expect` statements in bt, which has no `expect`: a web-first assertion that a
//! Playwright wait can say is that wait (`locator.waitFor()`, `page.waitForURL()`,
//! `locator.filter({ hasText }).waitFor()`, `page.waitForFunction()`); any other assertion is
//! `if (<it fails>) throw new Error(...)`, checked once.
use super::Level;
use super::spec::Cx;
use super::text::{self, regex_literal};
use bt_plan::ts_syntax::quote;
use oxc_ast::ast::*;
use oxc_span::{GetSpan, Span};

/// The literal kind of a matcher's argument.
enum Lit {
    Str(String),
    Regex,
    Number(f64),
    Array,
    Other,
}

fn lit(expr: &Expression) -> Lit {
    match expr.get_inner_expression() {
        Expression::StringLiteral(s) => s
            .value
            .as_str()
            .map_or(Lit::Other, |s| Lit::Str(s.to_owned())),
        Expression::TemplateLiteral(t) if t.expressions.is_empty() => t
            .quasis
            .first()
            .and_then(|q| q.value.cooked.as_ref())
            .and_then(|c| c.as_str())
            .map_or(Lit::Other, |s| Lit::Str(s.to_owned())),
        Expression::RegExpLiteral(_) => Lit::Regex,
        Expression::NumericLiteral(n) => Lit::Number(n.value),
        Expression::ArrayExpression(_) => Lit::Array,
        _ => Lit::Other,
    }
}

/// What holds when the assertion passes, and its negation.
struct Cond {
    pass: String,
    fail: String,
}

impl Cond {
    fn truthy(value: String) -> Cond {
        let operator = [
            " === ",
            " !== ",
            " && ",
            " || ",
            " ? ",
            " instanceof ",
            " < ",
            " > ",
            " <= ",
            " >= ",
        ]
        .iter()
        .any(|op| value.contains(op));
        let simple = !value.contains(' ')
            || value.starts_with('(') && value.ends_with(')')
            || value.ends_with(')') && !operator;
        Cond {
            fail: if simple {
                format!("!{value}")
            } else {
                format!("!({value})")
            },
            pass: value,
        }
    }

    fn equal(left: String, right: String) -> Cond {
        Cond {
            pass: format!("{left} === {right}"),
            fail: format!("{left} !== {right}"),
        }
    }

    fn not(self) -> Cond {
        Cond {
            pass: self.fail,
            fail: self.pass,
        }
    }
}

/// An `expect(...)` statement as bt code (`Ok`), as a TODO (`Err` with the reason), or `None`
/// when the statement is no expect.
pub(super) fn statement(
    cx: &mut Cx,
    span: Span,
    call: &CallExpression,
) -> Option<Result<String, String>> {
    let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression() else {
        return None;
    };
    let matcher = member.property.name.as_str();
    let mut object = member.object.get_inner_expression();
    let mut negated = false;
    if let Expression::StaticMemberExpression(modifier) = object {
        match modifier.property.name.as_str() {
            "not" => {
                negated = true;
                object = modifier.object.get_inner_expression();
            }
            "resolves" | "rejects" => {
                return is_expect_call(cx, &modifier.object)
                    .then(|| Err("expect(...).resolves/rejects has no counterpart: await the value and check it with `if (...) throw new Error(...)`".into()));
            }
            _ => return None,
        }
    }
    let Expression::CallExpression(expect_call) = object else {
        return None;
    };
    let mut soft = false;
    match expect_call.callee.get_inner_expression() {
        c if cx.is_expect(c) => {}
        Expression::StaticMemberExpression(s) if cx.is_expect(&s.object) => {
            match s.property.name.as_str() {
                "soft" => soft = true,
                "poll" => {
                    cx.expect_calls.insert(expect_call.span);
                    return Some(Err("expect.poll has no counterpart: poll in a loop with page.waitForTimeout() between tries, then throw new Error(...)".into()));
                }
                other => {
                    cx.expect_calls.insert(expect_call.span);
                    return Some(Err(format!("expect.{other} has no counterpart in bt")));
                }
            }
        }
        _ => return None,
    }
    cx.expect_calls.insert(expect_call.span);
    let subject = expect_call.arguments.first()?.as_expression()?;
    let subject_text = match cx.render(subject.span()) {
        Ok(t) => t,
        Err(e) => return Some(Err(e)),
    };
    let message = match expect_call
        .arguments
        .get(1)
        .and_then(Argument::as_expression)
    {
        Some(m @ (Expression::StringLiteral(_) | Expression::TemplateLiteral(_))) => {
            cx.text(m.span()).to_owned()
        }
        _ => {
            let written = cx
                .text(call.span)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            quote(&format!("{written} failed"))
        }
    };
    if soft {
        cx.report(Level::Warning, span, "expect.soft is a hard check in bt: a failure ends the flow's iteration (onError decides) where Playwright went on");
    }
    if matcher == "toPass" {
        return Some(Err(
            "expect(...).toPass() has no counterpart: retry the block with vu.retry or a loop"
                .into(),
        ));
    }
    let args: Vec<&Expression> = call
        .arguments
        .iter()
        .filter_map(Argument::as_expression)
        .collect();
    if args.len() != call.arguments.len() {
        return Some(Err("an expect with spread arguments".into()));
    }
    let mut rendered = Vec::new();
    for a in &args {
        match cx.render(a.span()) {
            Ok(t) => rendered.push(t),
            Err(e) => return Some(Err(e)),
        }
    }
    let indent = text::indent_at(cx.src, span.start as usize).to_owned();
    let m = Matcher {
        cx,
        span,
        subject,
        subject_text,
        args,
        rendered,
        negated,
        message,
        indent,
    };
    Some(m.convert(matcher))
}

fn is_expect_call(cx: &Cx, expr: &Expression) -> bool {
    match expr.get_inner_expression() {
        Expression::CallExpression(c) => {
            cx.is_expect(&c.callee)
                || matches!(c.callee.get_inner_expression(), Expression::StaticMemberExpression(s) if cx.is_expect(&s.object))
        }
        _ => false,
    }
}

struct Matcher<'c, 's, 'a, 'e> {
    cx: &'c mut Cx<'s, 'a>,
    span: Span,
    subject: &'e Expression<'e>,
    subject_text: String,
    args: Vec<&'e Expression<'e>>,
    rendered: Vec<String>,
    negated: bool,
    message: String,
    indent: String,
}

impl Matcher<'_, '_, '_, '_> {
    /// An option of the options object at argument `index`, as written.
    fn option(&self, index: usize, key: &str) -> Option<String> {
        let Expression::ObjectExpression(o) = self.args.get(index)?.get_inner_expression() else {
            return None;
        };
        o.properties.iter().find_map(|p| match p {
            ObjectPropertyKind::ObjectProperty(p)
                if !p.computed
                    && p.key
                        .static_name()
                        .and_then(|k| k.as_str().map(str::to_owned))
                        .as_deref()
                        == Some(key) =>
            {
                self.cx.render(p.value.span()).ok()
            }
            _ => None,
        })
    }

    fn is_options(&self, index: usize) -> bool {
        matches!(
            self.args.get(index).map(|a| a.get_inner_expression()),
            Some(Expression::ObjectExpression(_))
        )
    }

    fn arg(&self, index: usize) -> Result<&str, String> {
        self.rendered
            .get(index)
            .map(String::as_str)
            .ok_or_else(|| "a matcher without its expected value".to_owned())
    }

    fn wait(&self, target: &str, mut fields: Vec<String>, timeout: Option<String>) -> String {
        if let Some(t) = timeout {
            fields.push(format!("timeout: {t}"));
        }
        if fields.is_empty() {
            format!("await {target}.waitFor();")
        } else {
            format!("await {target}.waitFor({{ {} }});", fields.join(", "))
        }
    }

    fn throw(&self, cond: Cond) -> String {
        let cond = if self.negated { cond.not() } else { cond };
        format!("if ({}) throw new Error({});", cond.fail, self.message)
    }

    /// A locator's state or value, checked once.
    fn once(&mut self, cond: Cond) -> String {
        self.cx.report(Level::Info, self.span, "this expect is checked once, where Playwright retries until its timeout: add a wait in front of it if the page changes the value after it shows");
        self.throw(cond)
    }

    /// `value` against the expected string, regular expression or value at `index`.
    fn matches(&self, value: String, index: usize) -> Result<Cond, String> {
        let expected = self.arg(index)?.to_owned();
        Ok(match lit(self.args[index]) {
            Lit::Regex => Cond::truthy(format!("{expected}.test({value})")),
            Lit::Array => return Err("an array of expected values (one per element) has no single check: check each element".into()),
            _ => Cond::equal(format!("({value})"), expected),
        })
    }

    fn convert(mut self, matcher: &str) -> Result<String, String> {
        let s = self.subject_text.clone();
        Ok(match matcher {
            "toBeVisible" | "toBeHidden" | "toBeAttached" => {
                let mut negated = self.negated;
                if matches!(self.option(0, "visible").as_deref(), Some("false"))
                    || matches!(self.option(0, "attached").as_deref(), Some("false"))
                {
                    negated = !negated;
                }
                let state = match (matcher, negated) {
                    ("toBeVisible", false) | ("toBeHidden", true) => "visible",
                    ("toBeVisible", true) | ("toBeHidden", false) => "hidden",
                    (_, false) => "attached",
                    (_, true) => "detached",
                };
                let fields = if state == "visible" {
                    vec![]
                } else {
                    vec![format!("state: \"{state}\"")]
                };
                self.wait(&s, fields, self.option(0, "timeout"))
            }
            "toHaveURL" => {
                if self.negated {
                    return Err("expect(page).not.toHaveURL has no Playwright wait: check page.url() and throw".into());
                }
                let url = self.arg(0)?;
                match self.option(1, "timeout") {
                    Some(t) => format!("await {s}.waitForURL({url}, {{ timeout: {t} }});"),
                    None => format!("await {s}.waitForURL({url});"),
                }
            }
            "toHaveTitle" => {
                let expected = self.arg(0)?.to_owned();
                let (op, not) = if self.negated {
                    ("!==", "!")
                } else {
                    ("===", "")
                };
                let (function, arg) = match lit(self.args[0]) {
                    Lit::Str(_) => (format!("() => document.title {op} {expected}"), None),
                    Lit::Regex => (format!("() => {not}{expected}.test(document.title)"), None),
                    _ => (
                        format!("(title) => document.title {op} title"),
                        Some(expected),
                    ),
                };
                match (arg, self.option(1, "timeout")) {
                    (None, None) => format!("await {s}.waitForFunction({function});"),
                    (Some(a), None) => format!("await {s}.waitForFunction({function}, {a});"),
                    (a, Some(t)) => format!(
                        "await {s}.waitForFunction({function}, {}, {{ timeout: {t} }});",
                        a.unwrap_or_else(|| "undefined".into())
                    ),
                }
            }
            "toHaveText" | "toContainText" => {
                let whole = matcher == "toHaveText";
                let ignore_case = matches!(self.option(1, "ignoreCase").as_deref(), Some("true"));
                let pattern = match lit(self.args.first().ok_or("toHaveText without a text")?) {
                    Lit::Str(text) => regex_literal(&text, whole, ignore_case),
                    Lit::Regex => self.arg(0)?.to_owned(),
                    Lit::Array => return Err("toHaveText/toContainText with an array (one text per element) has no single wait: wait for each element's text".into()),
                    _ => {
                        self.cx.report(Level::Info, self.span, "a text that is not written out is matched as filter({ hasText }) does: a string as a case-insensitive part of the text");
                        self.arg(0)?.to_owned()
                    }
                };
                let target = format!("{s}.filter({{ hasText: {pattern} }})");
                let fields = if self.negated {
                    vec!["state: \"detached\"".to_owned()]
                } else {
                    vec![]
                };
                self.wait(&target, fields, self.option(1, "timeout"))
            }
            "toHaveValue" => {
                let cond = self.matches(format!("await {s}.inputValue()"), 0)?;
                self.once(cond)
            }
            "toHaveAttribute" => {
                let name = self.arg(0)?.to_owned();
                let value = format!("await {s}.getAttribute({name})");
                let cond = if self.args.len() >= 2 && !self.is_options(1) {
                    self.matches(value, 1)?
                } else {
                    Cond {
                        pass: format!("({value}) !== null"),
                        fail: format!("({value}) === null"),
                    }
                };
                self.once(cond)
            }
            "toHaveClass" | "toHaveId" => {
                let attribute = if matcher == "toHaveClass" {
                    "class"
                } else {
                    "id"
                };
                let cond = self.matches(format!("await {s}.getAttribute(\"{attribute}\")"), 0)?;
                self.once(cond)
            }
            "toHaveCSS" => {
                let name = self.arg(0)?.to_owned();
                let value = format!(
                    "await {s}.evaluate((element, name) => getComputedStyle(element).getPropertyValue(name), {name})"
                );
                let cond = self.matches(value, 1)?;
                self.once(cond)
            }
            "toBeChecked" | "toBeEnabled" | "toBeDisabled" | "toBeEditable" => {
                let (method, option) = match matcher {
                    "toBeChecked" => ("isChecked", "checked"),
                    "toBeEnabled" => ("isEnabled", "enabled"),
                    "toBeDisabled" => ("isDisabled", "disabled"),
                    _ => ("isEditable", "editable"),
                };
                let mut cond = Cond::truthy(format!("(await {s}.{method}())"));
                if matches!(self.option(0, option).as_deref(), Some("false")) {
                    cond = cond.not();
                }
                self.once(cond)
            }
            "toBeFocused" => {
                let cond = Cond::truthy(format!(
                    "(await {s}.evaluate((element) => element === document.activeElement))"
                ));
                self.once(cond)
            }
            "toHaveCount" => {
                let expected = self.arg(0)?.to_owned();
                match (lit(self.args[0]), self.negated) {
                    (Lit::Number(n), false) if n == 0.0 => self.wait(
                        &format!("{s}.first()"),
                        vec!["state: \"detached\"".into()],
                        self.option(1, "timeout"),
                    ),
                    (Lit::Number(n), false) if n >= 1.0 && n.fract() == 0.0 => {
                        let first = self.wait(
                            &format!("{s}.nth({})", n - 1.0),
                            vec!["state: \"attached\"".into()],
                            self.option(1, "timeout"),
                        );
                        let check =
                            self.throw(Cond::equal(format!("(await {s}.count())"), expected));
                        format!("{first}\n{}{check}", self.indent)
                    }
                    _ => {
                        let cond = Cond::equal(format!("(await {s}.count())"), expected);
                        self.once(cond)
                    }
                }
            }
            "toBeOK" => {
                let converted = self
                    .cx
                    .symbol(self.subject)
                    .is_some_and(|sym| self.cx.responses.contains(&sym));
                let ok = if converted {
                    format!("{s}.ok")
                } else {
                    format!("{s}.ok()")
                };
                self.throw(Cond::truthy(ok))
            }
            "toBe" => self.throw(Cond::equal(s, self.arg(0)?.to_owned())),
            "toEqual" | "toStrictEqual" => {
                self.cx.report(Level::Info, self.span, format!("{matcher} compares the JSON text of both values: the order of object keys counts"));
                let expected = self.arg(0)?.to_owned();
                self.throw(Cond::equal(
                    format!("JSON.stringify({s})"),
                    format!("JSON.stringify({expected})"),
                ))
            }
            "toBeTruthy" => self.throw(Cond::truthy(s)),
            "toBeFalsy" => self.throw(Cond::truthy(s).not()),
            "toBeNull" => self.throw(Cond::equal(s, "null".into())),
            "toBeUndefined" => self.throw(Cond::equal(s, "undefined".into())),
            "toBeDefined" => self.throw(Cond::equal(s, "undefined".into()).not()),
            "toBeNaN" => self.throw(Cond::truthy(format!("Number.isNaN({s})"))),
            "toContain" => {
                let expected = self.arg(0)?.to_owned();
                self.throw(Cond::truthy(format!("{s}.includes({expected})")))
            }
            "toHaveLength" => {
                let expected = self.arg(0)?.to_owned();
                self.throw(Cond::equal(format!("{s}.length"), expected))
            }
            "toBeGreaterThan"
            | "toBeGreaterThanOrEqual"
            | "toBeLessThan"
            | "toBeLessThanOrEqual" => {
                let op = match matcher {
                    "toBeGreaterThan" => ">",
                    "toBeGreaterThanOrEqual" => ">=",
                    "toBeLessThan" => "<",
                    _ => "<=",
                };
                let expected = self.arg(0)?.to_owned();
                // A comparison with NaN is false both ways: the failure is `!(a > b)`.
                self.throw(Cond {
                    pass: format!("{s} {op} {expected}"),
                    fail: format!("!({s} {op} {expected})"),
                })
            }
            "toMatch" => {
                let expected = self.arg(0)?.to_owned();
                match lit(self.args[0]) {
                    Lit::Regex => self.throw(Cond::truthy(format!("{expected}.test({s})"))),
                    Lit::Str(_) => self.throw(Cond::truthy(format!("{s}.includes({expected})"))),
                    _ => return Err("toMatch with a computed pattern: write it as regex.test(value) or value.includes(text)".into()),
                }
            }
            "toBeInstanceOf" => {
                let expected = self.arg(0)?.to_owned();
                self.throw(Cond::truthy(format!("{s} instanceof {expected}")))
            }
            "toHaveScreenshot" | "toMatchSnapshot" | "toMatchAriaSnapshot" => {
                return Err(format!(
                    "{matcher} compares with a stored snapshot, which bt does not do"
                ));
            }
            other => return Err(format!("expect(...).{other} has no conversion")),
        })
    }
}

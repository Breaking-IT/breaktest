//! Playwright labels from syntax only. Never inspect a live selector or the value
//! passed to an input method. A dynamic locator has one label for the whole run.
use super::bindings::Bindings;
use oxc_ast::ast::{CallExpression, Expression, ObjectPropertyKind};
use oxc_semantic::SymbolId;
use oxc_span::GetSpan;
use std::collections::{BTreeMap, HashMap};

#[derive(Default)]
pub(super) struct Labels {
    pages: std::collections::HashSet<SymbolId>,
    locators: HashMap<SymbolId, String>,
    sites: BTreeMap<String, String>,
}

fn argument<'a>(call: &'a CallExpression<'a>, index: usize) -> Option<&'a Expression<'a>> {
    call.arguments
        .get(index)?
        .as_expression()
        .map(Expression::get_inner_expression)
}

fn value(expr: &Expression, source: &str) -> Option<String> {
    match expr {
        Expression::StringLiteral(s) => Some(s.value.as_str()?.to_owned()),
        Expression::Identifier(_)
        | Expression::RegExpLiteral(_)
        | Expression::BinaryExpression(_)
        | Expression::ComputedMemberExpression(_)
        | Expression::StaticMemberExpression(_)
        | Expression::TemplateLiteral(_) => Some(expr.span().source_text(source).to_owned()),
        _ => None,
    }
}

fn locator(expr: &Expression, source: &str) -> Option<String> {
    let Expression::CallExpression(call) = expr.get_inner_expression() else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return None;
    };
    let method = member.property.name.as_str();
    if matches!(method, "first" | "last" | "nth" | "filter") {
        return locator(&member.object, source);
    }
    let first = argument(call, 0)?;
    let label = value(first, source)?;
    match method {
        "describe" | "getByLabel" | "getByTestId" | "locator" => Some(label),
        "getByText" => Some(format!("Text \"{label}\"")),
        "getByPlaceholder" => Some(format!("Placeholder \"{label}\"")),
        "getByAltText" => Some(format!("Alt \"{label}\"")),
        "getByTitle" => Some(format!("Title \"{label}\"")),
        "getByRole" => {
            let mut chars = label.chars();
            let role = format!("{}{}", chars.next()?.to_uppercase(), chars.as_str());
            if let Some(Expression::ObjectExpression(options)) = argument(call, 1) {
                for option in &options.properties {
                    if let ObjectPropertyKind::ObjectProperty(p) = option
                        && p.key.static_name().is_some_and(|key| key == "name")
                        && let Some(name) = value(&p.value, source)
                    {
                        return Some(format!("{role} \"{name}\""));
                    }
                }
            }
            Some(role)
        }
        _ => None,
    }
}

impl Labels {
    pub fn bind(&mut self, symbol: SymbolId, init: &Expression, source: &str) {
        let target = match init.get_inner_expression() {
            Expression::AwaitExpression(a) => a.argument.get_inner_expression(),
            other => other,
        };
        if let Expression::CallExpression(call) = target
            && let Expression::StaticMemberExpression(member) = &call.callee
            && matches!(
                member.property.name.as_str(),
                "page" | "newPage" | "mainFrame" | "frame"
            )
        {
            self.pages.insert(symbol);
        }
        if let Some(label) = locator(init, source) {
            self.locators.insert(symbol, label);
        }
    }

    fn target(&self, receiver: &Expression, source: &str, receivers: &Bindings) -> Option<String> {
        locator(receiver, source)
            .or_else(|| {
                receivers
                    .symbol(receiver)
                    .and_then(|id| self.locators.get(&id).cloned())
            })
            .or_else(|| match receiver {
                Expression::Identifier(_) | Expression::StaticMemberExpression(_) => {
                    value(receiver, source)
                }
                _ => None,
            })
    }

    pub fn record(
        &mut self,
        call: &CallExpression,
        source: &str,
        receivers: &Bindings,
        module: &str,
        line: usize,
    ) {
        let Expression::StaticMemberExpression(member) = &call.callee else {
            return;
        };
        let mut method = member.property.name.as_str();
        let receiver = member.object.get_inner_expression();
        let label = match method {
            "goto" | "waitForURL" => {
                let Some(url) = argument(call, 0).and_then(|a| value(a, source)) else {
                    return;
                };
                if url.starts_with("data:") || url.starts_with("javascript:") {
                    return;
                }
                let path = url
                    .trim_matches('`')
                    .split(['?', '#'])
                    .next()
                    .unwrap_or_default();
                if let Some(rest) = path
                    .split_once("://")
                    .map(|(_, rest)| rest)
                    .or_else(|| path.strip_prefix("//"))
                {
                    Some(rest.find('/').map_or("/", |i| &rest[i..]).to_owned())
                } else {
                    Some(path.to_owned())
                }
            }
            "click"
            | "dblclick"
            | "tap"
            | "hover"
            | "fill"
            | "clear"
            | "press"
            | "pressSequentially"
            | "type"
            | "check"
            | "uncheck"
            | "setChecked"
            | "selectOption"
            | "setInputFiles"
            | "focus"
            | "blur"
            | "dragTo"
            | "dragAndDrop"
            | "selectText"
            | "scrollIntoViewIfNeeded"
            | "dispatchEvent"
            | "waitFor"
            | "waitForSelector" => {
                if receivers
                    .symbol(receiver)
                    .is_some_and(|id| self.pages.contains(&id))
                {
                    argument(call, 0).and_then(|a| value(a, source))
                } else {
                    self.target(receiver, source, receivers)
                }
            }
            _ if method.starts_with("to") => {
                let target = match receiver {
                    Expression::StaticMemberExpression(m) if m.property.name == "not" => &m.object,
                    other => other,
                };
                let Expression::CallExpression(expect) = target else {
                    return;
                };
                if !matches!(&expect.callee, Expression::Identifier(id) if id.name == "expect") {
                    return;
                }
                method = "expect";
                argument(expect, 0).and_then(|a| self.target(a, source, receivers))
            }
            _ => return,
        };
        if let Some(label) = label {
            let clean = label.split_whitespace().collect::<Vec<_>>().join(" ");
            if !clean.is_empty() {
                // Two calls sharing a line and method are one site. Avoid assigning the
                // second selector to both when their targets differ.
                let key = format!("{module}:{line}:{method}");
                let title: String = clean.chars().take(120).collect();
                self.sites
                    .entry(key)
                    .and_modify(|old| {
                        if *old != title {
                            old.clear();
                        }
                    })
                    .or_insert(title);
            }
        }
    }

    pub fn append(&mut self, code: &mut String) {
        self.sites.retain(|_, name| !name.is_empty());
        if self.sites.is_empty() {
            return;
        }
        code.push_str("\n//# btActionLabels=");
        code.push_str(
            &serde_json::to_string(&self.sites)
                .unwrap()
                .replace('\u{2028}', "\\u2028")
                .replace('\u{2029}', "\\u2029"),
        );
        code.push('\n');
    }
}

#[test]
fn action_names_use_source_selectors_and_never_fill_arguments() {
    let source = r##"async function flow(vu) {
    const page = await vu.page();
    await page.goto("https://user:password@shop.test/products?token=secret#checkout");
    await page.getByRole("link", { name: "AeroPods Pro ANC", exact: true }).waitFor();
    await page.getByLabel("Username").fill("secret");
    await page.getByTestId("checkout").click();
    const cart = page.locator("#btn_134").describe("Add product to cart");
    await cart.click();
    await expect(cart).not.toBeVisible();
    await page.locator(`#article-${id}`).click();
    await page.getByRole("button", { name: item.title }).click();
    await page.fill("#password", "secret");
    await page.locator("#submit").click();
    await page.getByText("Welcome").first().waitFor();
    await page.getByLabel("Password").fill("secret", {timeout: 3000});
    await page.locator("#row-" + index).click();
    await page.getByText(/Welcome/i).waitFor();
}"##;
    let (code, ..) =
        super::instrument::transpile(std::path::Path::new("flow.ts"), source, "flow.ts").unwrap();
    let labels = super::lines::action_labels(&code);
    for (line, method, label) in [
        (3, "goto", "/products"),
        (4, "waitFor", "Link \"AeroPods Pro ANC\""),
        (5, "fill", "Username"),
        (6, "click", "checkout"),
        (8, "click", "Add product to cart"),
        (9, "expect", "Add product to cart"),
        (10, "click", "`#article-${id}`"),
        (11, "click", "Button \"item.title\""),
        (12, "fill", "#password"),
        (13, "click", "#submit"),
        (14, "waitFor", "Text \"Welcome\""),
        (15, "fill", "Password"),
        (16, "click", "\"#row-\" + index"),
        (17, "waitFor", "Text \"/Welcome/i\""),
    ] {
        assert_eq!(
            labels
                .get(&format!("flow.ts:{line}:{method}"))
                .map(String::as_str),
            Some(label),
            "{labels:?}"
        );
    }
    assert!(labels.values().all(|label| !label.contains("secret")));
}

//! Playwright's `expect` in a converted script: bt has it (`import { expect } from "breaktest"`),
//! with the same web-first assertions, so an `expect(...)` statement stays as written. What bt's
//! `expect` does not have is said here: snapshot comparisons, `expect.poll` and `toPass`.
use super::spec::Cx;
use oxc_ast::ast::*;

/// Why an `expect(...)` call cannot stay, or `None` when bt's `expect` does what it does (or
/// the call is no expect). `soft` is set for `expect.soft`, which fails like any assertion in bt.
pub(super) fn unsupported(cx: &Cx, call: &CallExpression, soft: &mut bool) -> Option<String> {
    let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression() else {
        return None;
    };
    let matcher = member.property.name.as_str();
    let mut object = member.object.get_inner_expression();
    while let Expression::StaticMemberExpression(modifier) = object {
        if !matches!(
            modifier.property.name.as_str(),
            "not" | "resolves" | "rejects"
        ) {
            return None;
        }
        object = modifier.object.get_inner_expression();
    }
    let Expression::CallExpression(expect_call) = object else {
        return None;
    };
    match expect_call.callee.get_inner_expression() {
        c if cx.is_expect(c) => {}
        Expression::StaticMemberExpression(s) if cx.is_expect(&s.object) => {
            match s.property.name.as_str() {
                "soft" => *soft = true,
                "poll" => return Some("expect.poll is not in bt: poll in a loop with page.waitForTimeout() between tries, then expect the value".into()),
                other => return Some(format!("expect.{other} is not in bt")),
            }
        }
        // `expect.configure({ timeout })(...)` is bt's too.
        Expression::CallExpression(c)
            if matches!(c.callee.get_inner_expression(), Expression::StaticMemberExpression(s)
                if cx.is_expect(&s.object) && s.property.name == "configure") => {}
        _ => return None,
    }
    match matcher {
        "toHaveScreenshot" | "toMatchSnapshot" | "toMatchAriaSnapshot" => Some(format!(
            "{matcher} compares with a stored snapshot, which bt does not do"
        )),
        "toPass" => Some("expect(...).toPass() is not in bt: retry the block with vu.retry".into()),
        _ => None,
    }
}

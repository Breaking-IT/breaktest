use super::*;
use regex::Regex;
pub enum Condition {
    Native(NativeCondition),
    Script(usize),
}
pub enum NativeCondition {
    Or(Box<Self>, Box<Self>),
    And(Box<Self>, Box<Self>),
    Compare(Tpl, String, Tpl),
    Matches(Tpl, Regex),
    Bool(Tpl),
}
impl Compiler<'_> {
    pub(super) fn condition(&mut self, expression: &str) -> Condition {
        if let Some(expr) = bt_plan::condition::parse(expression) {
            return Condition::Native(self.native_condition(expr));
        }
        self.scripts.push(crate::script::Source {
            name: format!("condition `{}`", expression.trim()),
            code: expression.into(),
            kind: crate::script::Kind::Condition,
        });
        Condition::Script(self.scripts.len() - 1)
    }
    fn native_condition(&mut self, expr: bt_plan::condition::Expr) -> NativeCondition {
        use bt_plan::condition::Expr;
        match expr {
            Expr::Or(a, b) => NativeCondition::Or(
                Box::new(self.native_condition(*a)),
                Box::new(self.native_condition(*b)),
            ),
            Expr::And(a, b) => NativeCondition::And(
                Box::new(self.native_condition(*a)),
                Box::new(self.native_condition(*b)),
            ),
            Expr::Bool(a) => NativeCondition::Bool(self.tpl(&a)),
            Expr::Compare(a, op, b) if op == "matches" => {
                let re = if b.contains("${") {
                    Err("native matches requires a literal regular expression".into())
                } else {
                    Regex::new(&b).map_err(|e| format!("invalid condition regex: {e}"))
                };
                match re {
                    Ok(re) => NativeCondition::Matches(self.tpl(&a), re),
                    Err(e) => {
                        self.errors.push(e);
                        NativeCondition::Bool(Tpl::literal("false"))
                    }
                }
            }
            Expr::Compare(a, op, b) => NativeCondition::Compare(self.tpl(&a), op, self.tpl(&b)),
        }
    }
}

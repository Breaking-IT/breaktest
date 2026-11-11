use super::*;
pub enum Condition {
    Native(NativeCondition),
    Script(usize),
}
pub enum NativeCondition {
    Or(Box<Self>, Box<Self>),
    And(Box<Self>, Box<Self>),
    /// Left, operator, right, and whether `==`/`!=` compare as numbers.
    Compare(Tpl, String, Tpl, bool),
    /// The same regular expressions as extractors: Java syntax, `${...}` filled in per use.
    Matches(Tpl, Rx),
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
            Expr::Compare(a, op, b, _) if op == "matches" => match self.rx("condition", &b) {
                Some(rx) => NativeCondition::Matches(self.tpl(&a), rx),
                None => NativeCondition::Bool(Tpl::literal("false")),
            },
            Expr::Compare(a, op, b, numeric) => NativeCondition::Compare(self.tpl(&a), op, self.tpl(&b), numeric),
        }
    }
}

use super::*;
impl User<'_> {
    pub(super) fn condition(&self, c: &Condition) -> Result<bool, String> {
        match c {
            Condition::Script(id) => self.script(*id, None, None),
            Condition::Native(c) => self.native_condition(c),
        }
    }
    fn native_condition(&self, c: &NativeCondition) -> Result<bool, String> {
        Ok(match c {
            NativeCondition::Or(a, b) => self.native_condition(a)? || self.native_condition(b)?,
            NativeCondition::And(a, b) => self.native_condition(a)? && self.native_condition(b)?,
            NativeCondition::Bool(a) => self.render(a).trim().eq_ignore_ascii_case("true"),
            NativeCondition::Matches(a, rx) => self.pattern(rx)?.is_match(&self.render(a)),
            NativeCondition::Compare(a, op, b, numeric) => {
                let (a, b) = (self.render(a), self.render(b));
                let number = |s: &str, side: &str| -> Result<f64, String> {
                    match s.trim().parse::<f64>() {
                        Ok(n) if n.is_finite() => Ok(n),
                        Ok(_) => Err("comparison operands must be finite".into()),
                        Err(_) => Err(format!("{side} comparison operand is not numeric")),
                    }
                };
                match op.as_str() {
                    // Against a bare number literal, `==` and `!=` compare numbers when both
                    // sides are numbers (`0.0 == 0`), as JavaScript and JEXL do; text otherwise.
                    "==" | "!=" => {
                        let same = match (numeric, a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
                            (true, Ok(x), Ok(y)) => x == y,
                            _ => a == b,
                        };
                        same == (op == "==")
                    }
                    "contains" => a.contains(&b),
                    _ => {
                        let (a, b) = (number(&a, "left")?, number(&b, "right")?);
                        match op.as_str() {
                            "<" => a < b,
                            ">" => a > b,
                            "<=" => a <= b,
                            ">=" => a >= b,
                            _ => false,
                        }
                    }
                }
            }
        })
    }
    pub(super) fn condition_failed(
        &self,
        c: &Condition,
        error: &str,
        tx: Option<&Tx>,
    ) -> Result<(), Abort> {
        match c {
            Condition::Script(id) => self.script_failed(*id, error, tx),
            Condition::Native(_) => self.execution_failed("Condition", error, tx),
        }
    }
}

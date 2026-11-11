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
            NativeCondition::Matches(a, re) => re.is_match(&self.render(a)),
            NativeCondition::Compare(a, op, b) => {
                let (a, b) = (self.render(a), self.render(b));
                match op.as_str() {
                    "==" => a == b,
                    "!=" => a != b,
                    "contains" => a.contains(&b),
                    _ => {
                        let (a, b) = (
                            a.parse::<f64>()
                                .map_err(|_| "left comparison operand is not numeric")?,
                            b.parse::<f64>()
                                .map_err(|_| "right comparison operand is not numeric")?,
                        );
                        if !a.is_finite() || !b.is_finite() {
                            return Err("comparison operands must be finite".into());
                        }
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

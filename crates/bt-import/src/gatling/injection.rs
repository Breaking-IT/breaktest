//! Translate only complete schedules. A partially understood injection must
//! never run with just its first (possibly high-rate) step.
use super::{Builder, Expr, Value, args, json};
use bt_plan::duration::format;
use std::time::Duration;

impl Builder<'_> {
    fn number(&self, expr: Expr<'_>, depth: usize) -> Option<f64> {
        if depth >= 16 {
            return None;
        }
        let number = match expr {
            [n] if n.word.starts_with(|c: char| c.is_ascii_digit()) => n.word.clone(),
            [a, dot, b] if dot.word == "." && a.word.starts_with(|c: char| c.is_ascii_digit()) => {
                format!("{}.{}", a.word, b.word)
            }
            [symbol] => {
                return self.number(
                    Self::initializer(self.index.resolve(symbol, self.paths, None)?),
                    depth + 1,
                );
            }
            [owner, dot, symbol] if dot.word == "." => {
                return self.number(
                    Self::initializer(self.index.resolve(symbol, self.paths, Some(&owner.word))?),
                    depth + 1,
                );
            }
            _ => return None,
        };
        let n = number
            .trim_end_matches(['d', 'D', 'L'])
            .replace('_', "")
            .parse::<f64>()
            .ok()?;
        (n.is_finite() && n >= 0. && n <= u32::MAX as f64).then_some(n)
    }

    fn delay(&self, expr: Expr<'_>) -> Option<Duration> {
        let (n, unit) = match expr {
            [class, dot, method, time]
                if class.word == "Duration" && dot.word == "." && time.word == "(" =>
            {
                (self.number(&time.children, 0)?, method.word.as_str())
            }
            [.., dot, unit]
                if dot.word == "."
                    && matches!(
                        unit.word.as_str(),
                        "seconds"
                            | "second"
                            | "minutes"
                            | "minute"
                            | "millis"
                            | "milliseconds"
                            | "hours"
                            | "hour"
                    ) =>
            {
                (self.number(&expr[..expr.len() - 2], 0)?, unit.word.as_str())
            }
            _ => (self.number(expr, 0)?, "seconds"),
        };
        let seconds = match unit {
            "ofMillis" | "millis" | "milliseconds" => n / 1000.,
            "ofSeconds" | "seconds" | "second" => n,
            "ofMinutes" | "minutes" | "minute" => n * 60.,
            "ofHours" | "hours" | "hour" => n * 3600.,
            _ => return None,
        };
        let duration = Duration::try_from_secs_f64(seconds).ok()?;
        (duration.as_millis() > 0).then_some(duration)
    }

    pub(super) fn injection(
        &self,
        flow: &str,
        expr: Expr<'_>,
        depth: usize,
    ) -> Option<(Vec<Value>, Duration)> {
        if depth >= 24 {
            return None;
        }
        let body = match expr {
            [b] if b.word == "{" => &b.children[..],
            _ => expr,
        };
        let Some(i) = body.windows(3).position(|p| {
            p[0].word == "."
                && matches!(p[1].word.as_str(), "inject" | "injectOpen" | "injectClosed")
                && p[2].word == "("
        }) else {
            let [symbol] = body else { return None };
            return self.injection(
                flow,
                Self::initializer(self.index.resolve(symbol, self.paths, None)?),
                depth + 1,
            );
        };
        // A trailing throttle or chained population changes the load. Only
        // accept suffixes known to leave the injection schedule unchanged.
        let mut suffix = &body[i + 3..];
        while let [dot, method, params, rest @ ..] = suffix {
            if dot.word != "." || method.word != "protocols" || params.word != "(" {
                return None;
            }
            suffix = rest;
        }
        if !suffix.is_empty() {
            return None;
        }
        let mut elapsed = Duration::ZERO;
        let mut workloads = vec![];
        let mut stages = vec![];
        let mut closed = None;
        let mut active = false;
        for step in args(&body[i + 2].children) {
            let [name, params, rest @ ..] = step else {
                return None;
            };
            if params.word != "(" {
                return None;
            }
            let kind = name.word.as_str();
            if kind == "nothingFor" && rest.is_empty() {
                let wait = self.delay(&params.children)?;
                elapsed = elapsed.checked_add(wait)?;
                stages.push(json!({"hold":format(wait)}));
                continue;
            }
            let start = self.number(&params.children, 0)?;
            let (to, rest) = match rest {
                [dot, to, end, tail @ ..]
                    if dot.word == "." && to.word == "to" && end.word == "(" =>
                {
                    (Some(self.number(&end.children, 0)?), tail)
                }
                _ => (None, rest),
            };
            let span = match rest {
                [] if kind == "atOnceUsers" => Duration::ZERO,
                [dot, during, time]
                    if dot.word == "."
                        && during.word == "during"
                        && time.word == "("
                        && kind != "atOnceUsers" =>
                {
                    self.delay(&time.children)?
                }
                _ => return None,
            };
            let concurrent = matches!(kind, "constantConcurrentUsers" | "rampConcurrentUsers");
            if closed.replace(concurrent).is_some_and(|c| c != concurrent)
                || (to.is_some() != matches!(kind, "rampUsersPerSec" | "rampConcurrentUsers"))
            {
                return None;
            }
            let count = |v: f64| (v.fract() == 0.).then_some(v as u32);
            match kind {
                "atOnceUsers" | "rampUsers" => {
                    let users = count(start).filter(|n| *n > 0)?;
                    // Each burst has its own slots, offset from the same test start.
                    let mut burst = vec![];
                    if !elapsed.is_zero() {
                        burst.push(json!({"users":0,"hold":format(elapsed)}));
                    }
                    let mut target = json!({"users":users});
                    if !span.is_zero() {
                        target["ramp"] = json!(format(span));
                    }
                    burst.push(target);
                    workloads.push(json!({"flow":flow,"loops":1,"stages":burst}));
                    if !span.is_zero() {
                        stages.push(json!({"hold":format(span)}));
                    }
                }
                "constantUsersPerSec" | "rampUsersPerSec" => {
                    active |= start > 0. || to.is_some_and(|v| v > 0.);
                    stages.push(if let Some(end) = to {
                        json!({"rate":start,"rampTo":end,"ramp":format(span)})
                    } else {
                        json!({"rate":start,"hold":format(span)})
                    });
                }
                "constantConcurrentUsers" | "rampConcurrentUsers" => {
                    active |= start > 0. || to.is_some_and(|v| v > 0.);
                    let users = count(start)?;
                    if let Some(end) = to {
                        stages.push(json!({"users":users}));
                        stages.push(json!({"users":count(end)?,"ramp":format(span)}));
                    } else {
                        stages.push(json!({"users":users,"hold":format(span)}));
                    }
                }
                _ => return None,
            }
            elapsed = elapsed.checked_add(span)?;
        }
        if active {
            // The final BreakTest stage holds until test end, even if another
            // population lasts longer. End this one explicitly at zero.
            let closed = closed?;
            let key = if closed { "users" } else { "rate" };
            for stage in &mut stages {
                if stage.get("hold").is_some() && stage.get(key).is_none() {
                    stage[key] = json!(0);
                }
            }
            stages.push(json!({(key):0}));
            let mut work = json!({"flow":flow,"stages":stages});
            if !closed {
                work["model"] = json!("open");
            }
            workloads.push(work);
        }
        (!workloads.is_empty()).then_some((workloads, elapsed))
    }
}

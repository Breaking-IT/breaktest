//! Checks on steps: groups, loops, branches, pauses.

use super::*;

impl Checker<'_> {
    fn condition(&mut self, file: usize, here: &[String], text: &str) {
        if let Some(expr) = crate::condition::parse(text) {
            for value in crate::condition::texts(&expr) {
                self.text(file, here, value);
            }
            fn patterns(e: &crate::condition::Expr) -> Vec<&str> {
                use crate::condition::Expr;
                match e {
                    Expr::Or(a, b) | Expr::And(a, b) => {
                        patterns(a).into_iter().chain(patterns(b)).collect()
                    }
                    Expr::Compare(_, op, b, _) if op == "matches" => vec![b],
                    _ => vec![],
                }
            }
            for p in patterns(&expr) {
                // The same regular expressions as extractors and assertions: Java syntax works,
                // and a pattern holding `${...}` is checked when it is filled in.
                if !p.contains("${")
                    && let Err(e) = crate::pattern::Pattern::new(p)
                {
                    self.error(
                        file,
                        here,
                        "condition-regex",
                        format!("invalid condition pattern: {e}"),
                    );
                }
            }
        }
    }

    pub(super) fn steps(&mut self, file: usize, base: &[String], steps: &[Step]) {
        for (index, step) in steps.iter().enumerate() {
            let here = at(base, &[&index.to_string(), step.kind()]);
            match step {
                Step::Disabled(_) => {}
                Step::Call(id) => {
                    if !self.plan.shared.transactions.contains_key(id) {
                        self.error(
                            file,
                            &here,
                            "unknown-fragment",
                            format!("shared transaction `{id}` does not exist"),
                        );
                    }
                }
                Step::Group(g) => {
                    self.text(file, &at(&here, &["name"]), &g.name);
                    self.steps(file, &at(&here, &["steps"]), &g.steps);
                }
                Step::Background(b) => {
                    self.text(file, &at(&here, &["name"]), &b.name);
                    if b.steps.is_empty() {
                        self.warning(
                            file,
                            &here,
                            "empty-steps",
                            format!("background `{}` has no steps", b.name),
                        );
                    }
                    self.steps(file, &at(&here, &["steps"]), &b.steps);
                }
                Step::Retry(r) => self.retry(file, &here, r),
                Step::EndIfFailed(_) => {}
                Step::Once(steps) => self.steps(file, &here, steps),
                Step::Percent(p) => {
                    if !p.of.is_finite() || !(0.0..=100.0).contains(&p.of) {
                        self.error(
                            file,
                            &here,
                            "percentage",
                            "of must be a finite percentage in 0..100",
                        );
                    }
                    self.steps(file, &at(&here, &["steps"]), &p.steps);
                }
                Step::TimeBox(t) => {
                    if t.duration.0.is_zero() {
                        self.error(
                            file,
                            &here,
                            "time-box",
                            "timeBox for must be greater than zero",
                        );
                    }
                    self.steps(file, &at(&here, &["steps"]), &t.steps);
                }
                Step::Stop(_) => {}
                Step::Choose(c) => {
                    if c.options.is_empty() {
                        self.error(
                            file,
                            &here,
                            "choice-options",
                            "choose needs at least one option",
                        );
                    }
                    if matches!(c.by, ChoiceMode::Value | ChoiceMode::Switch) && c.value.is_none() {
                        self.error(file, &here, "choice-value", "value/switch mode needs value");
                    }
                    if !matches!(c.by, ChoiceMode::Value | ChoiceMode::Switch) && c.value.is_some()
                    {
                        self.error(
                            file,
                            &here,
                            "choice-value",
                            "value is only used in value/switch mode",
                        );
                    }
                    if let Some(value) = &c.value {
                        self.text(file, &at(&here, &["value"]), value);
                    }
                    let mut defaults = 0;
                    let mut total = 0.;
                    let mut seen = BTreeSet::new();
                    for (i, o) in c.options.iter().enumerate() {
                        let path = at(&here, &["options", &i.to_string()]);
                        let w = o.weight.unwrap_or(1.0);
                        total += w;
                        if !w.is_finite() || w < 0. {
                            self.error(
                                file,
                                &path,
                                "choice-weight",
                                "weight must be finite and nonnegative",
                            );
                        }
                        if c.by != ChoiceMode::Weight && o.weight.is_some() {
                            self.error(
                                file,
                                &path,
                                "choice-weight",
                                "weight is only used in weight mode",
                            );
                        }
                        if o.default {
                            defaults += 1;
                        }
                        if matches!(c.by, ChoiceMode::Value | ChoiceMode::Switch) {
                            if c.by == ChoiceMode::Value && o.when.is_some() == o.default {
                                self.error(
                                    file,
                                    &path,
                                    "choice-match",
                                    "each value option needs exactly one of when or default",
                                );
                            }
                            if let Some(v) = &o.when {
                                self.text(file, &path, v);
                                if !v.contains("${") && !seen.insert(v) {
                                    self.error(file, &path, "choice-match", "duplicate when value");
                                }
                            }
                        } else if o.when.is_some() || o.default {
                            self.error(
                                file,
                                &path,
                                "choice-match",
                                "when/default are only used in value/switch mode",
                            );
                        }
                        self.steps(file, &at(&path, &["steps"]), &o.steps);
                    }
                    if defaults > 1 {
                        self.error(
                            file,
                            &here,
                            "choice-default",
                            "choose permits only one default",
                        );
                    }
                    if c.by == ChoiceMode::Weight && (!total.is_finite() || total <= 0.) {
                        self.error(
                            file,
                            &here,
                            "choice-weight",
                            "sum of weights must be finite and positive",
                        );
                    }
                }
                Step::Sample(s) => {
                    if s.name.trim().is_empty() {
                        self.error(file, &here, "empty-name", "sample needs a name");
                    }
                    self.text(file, &at(&here, &["name"]), &s.name);
                    self.script(file, &at(&here, &["script"]), &s.script);
                }
                Step::RecordSample(sample) => {
                    if sample.name.trim().is_empty() {
                        self.error(file, &here, "empty-name", "sample needs a name");
                    }
                    self.text(file, &at(&here, &["name"]), &sample.name);
                    if !(100..=599).contains(&sample.status)
                        || sample.response_time_ms > i32::MAX as u32
                    {
                        self.error(
                            file,
                            &here,
                            "invalid-sample",
                            "invalid sample status or response time",
                        );
                    }
                }
                Step::Request(request) => self.request(file, &here, request),
                Step::Transaction(t) => {
                    if t.name.trim().is_empty() {
                        self.error(
                            file,
                            &at(&here, &["name"]),
                            "empty-name",
                            "a transaction needs a name; it is what the results show",
                        );
                    }
                    self.text(file, &at(&here, &["name"]), &t.name);
                    for (key, value) in [("delay", &t.delay), ("pacing", &t.pacing)] {
                        if let Some(value) = value {
                            self.think(file, &at(&here, &[key]), value);
                        }
                    }
                    if t.steps.is_empty() {
                        self.warning(
                            file,
                            &here,
                            "empty-steps",
                            format!("transaction `{}` has no steps", t.name),
                        );
                    }
                    self.steps(file, &at(&here, &["steps"]), &t.steps);
                }
                Step::Parallel(p) => {
                    if p.max_concurrency == Some(0) {
                        self.error(
                            file,
                            &at(&here, &["maxConcurrency"]),
                            "out-of-range",
                            "`maxConcurrency` must be at least 1",
                        );
                    }
                    self.steps(file, &at(&here, &["steps"]), &p.steps);
                }
                Step::Repeat(r) => {
                    if let Some(index) = &r.index {
                        self.define(file, &at(&here, &["index"]), index);
                    }
                    let path = at(&here, &["count"]);
                    match &r.count {
                        Scalar::Number(n) if n.as_u64().is_none() => self.error(
                            file,
                            &path,
                            "out-of-range",
                            format!("`count` must be a whole number of 0 or more; found {n}"),
                        ),
                        Scalar::Number(_) => {}
                        Scalar::Text(text) => {
                            self.text(file, &path, text);
                            if !text.contains("${") && text.trim().parse::<u64>().is_err() {
                                self.error(file, &path, "out-of-range", format!("`count` must be a number or a `${{variable}}`; found `{text}`"));
                            }
                        }
                        Scalar::Bool(_) => self.error(
                            file,
                            &path,
                            "out-of-range",
                            "`count` must be a number or a `${variable}`",
                        ),
                    }
                    self.steps(file, &at(&here, &["steps"]), &r.steps);
                }
                Step::While(w) => {
                    if w.condition.trim().is_empty() {
                        self.error(
                            file,
                            &at(&here, &["condition"]),
                            "empty-condition",
                            "`condition` is empty",
                        );
                    }
                    self.condition(file, &at(&here, &["condition"]), &w.condition);
                    self.steps(file, &at(&here, &["steps"]), &w.steps);
                }
                Step::If(branch) => {
                    if branch.condition.trim().is_empty() {
                        self.error(
                            file,
                            &at(&here, &["condition"]),
                            "empty-condition",
                            "`condition` is empty",
                        );
                    }
                    self.condition(file, &at(&here, &["condition"]), &branch.condition);
                    self.steps(file, &at(&here, &["then"]), &branch.then);
                    self.steps(file, &at(&here, &["else"]), &branch.otherwise);
                }
                Step::ForEach(each) => {
                    self.define(file, &at(&here, &["as"]), &each.variable);
                    match &each.items {
                        ForEachItems::Variable(text) => {
                            let path = at(&here, &["in"]);
                            self.text(file, &path, text);
                            let single = matches!(
                                template::parse(text).as_deref(),
                                Ok([template::Segment::Variable(_)])
                            );
                            if !single {
                                self.error(
                                    file,
                                    &path,
                                    "for-each-source",
                                    "`in` must be a list or exactly one `${variable}`",
                                );
                            }
                        }
                        ForEachItems::List(values) => {
                            for (i, value) in values.iter().enumerate() {
                                self.scalar(file, &at(&here, &["in", &i.to_string()]), value);
                            }
                        }
                    }
                    self.steps(file, &at(&here, &["steps"]), &each.steps);
                }
                Step::Think(think) => self.think(file, &here, think),
                Step::Counter(c) => self.counter(file, &here, c),
                Step::Random(r) => self.random(file, &here, r),
                Step::Csv(csv) => self.csv(file, &here, csv),
                Step::Set(values) => {
                    for (name, value) in values {
                        let path = at(&here, &[name]);
                        self.define(file, &path, name);
                        self.text(file, &path, value);
                    }
                }
                Step::Script(script) => self.script(file, &here, script),
                Step::Throttle(throttle) => self.throttle(file, &here, throttle),
            }
        }
    }

    pub(super) fn think(&mut self, file: usize, here: &[String], think: &Think) {
        match think {
            Think::Fixed(_) => {}
            Think::Template(value) => {
                if !value.contains("${") {
                    self.error(
                        file,
                        here,
                        "think-duration",
                        "think time must be a duration or a variable template",
                    );
                }
                self.text(file, here, value);
                self.pauses
                    .push((file, here.to_vec(), [value.clone(), value.clone()]));
            }
            Think::Shaped(delay) => self.delay(file, here, delay),
            Think::Dynamic(delay) => {
                let range = match delay {
                    DynamicDelay::Random(r) | DynamicDelay::Gaussian(r) => r,
                };
                for (key, value) in [("min", &range.min), ("max", &range.max)] {
                    if !value.contains("${") && crate::duration::parse(value).is_err() {
                        self.error(
                            file,
                            here,
                            "think-duration",
                            format!("invalid {key} duration: {value}"),
                        );
                    }
                    self.text(file, here, value);
                }
                self.pauses
                    .push((file, here.to_vec(), [range.min.clone(), range.max.clone()]));
            }
        }
    }

    pub(super) fn delay(&mut self, file: usize, base: &[String], delay: &ShapedDelay) {
        let (key, range) = match delay {
            ShapedDelay::Random(range) => ("random", range),
            ShapedDelay::Gaussian(range) => ("gaussian", range),
            ShapedDelay::Fixed(_) => return,
        };
        if range.min > range.max {
            self.error(
                file,
                &at(base, &[key]),
                "out-of-range",
                "`min` is larger than `max`",
            );
        }
    }
}

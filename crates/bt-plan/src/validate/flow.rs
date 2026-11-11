//! Checks on steps: groups, loops, branches, pauses.

use super::*;

impl Checker<'_> {
    fn condition(&mut self, file:usize, here:&[String], text:&str) {
        if let Some(expr)=crate::condition::parse(text) {
            for value in crate::condition::texts(&expr) { self.text(file,here,value); }
            fn patterns(e:&crate::condition::Expr)->Vec<&str> { use crate::condition::Expr; match e { Expr::Or(a,b)|Expr::And(a,b)=>patterns(a).into_iter().chain(patterns(b)).collect(),Expr::Compare(_,op,b) if op=="matches"=>vec![b],_=>vec![] } }
            for p in patterns(&expr) { if p.contains("${") { self.error(file,here,"condition-regex","native matches requires a literal pattern"); } else if let Err(e)=regex::Regex::new(p) { self.error(file,here,"condition-regex",format!("invalid condition pattern: {e}")); } }
        }
    }

    pub(super) fn steps(&mut self, file: usize, base: &[String], steps: &[Step]) {
        for (index, step) in steps.iter().enumerate() {
            let here = at(base, &[&index.to_string(), step.kind()]);
            match step {
                Step::Disabled(_) => {},
                Step::Request(request) => self.request(file, &here, request),
                Step::Transaction(t) => {
                    if t.name.trim().is_empty() {
                        self.error(file, &at(&here, &["name"]), "empty-name", "a transaction needs a name; it is what the results show");
                    }
                    self.text(file, &at(&here, &["name"]), &t.name);
                    for (key, value) in [("delay", &t.delay), ("pacing", &t.pacing)] {
                        if let Some(value) = value { self.think(file, &at(&here, &[key]), value); }
                    }
                    if t.steps.is_empty() {
                        self.warning(file, &here, "empty-steps", format!("transaction `{}` has no steps", t.name));
                    }
                    self.steps(file, &at(&here, &["steps"]), &t.steps);
                }
                Step::Parallel(p) => {
                    if p.max_concurrency == Some(0) {
                        self.error(file, &at(&here, &["maxConcurrency"]), "out-of-range", "`maxConcurrency` must be at least 1");
                    }
                    self.steps(file, &at(&here, &["steps"]), &p.steps);
                }
                Step::Repeat(r) => {
                    let path = at(&here, &["count"]);
                    match &r.count {
                        Scalar::Number(n) if n.as_u64().is_none() => self.error(file, &path, "out-of-range", format!("`count` must be a whole number of 0 or more; found {n}")),
                        Scalar::Number(_) => {}
                        Scalar::Text(text) => {
                            self.text(file, &path, text);
                            if !text.contains("${") && text.trim().parse::<u64>().is_err() {
                                self.error(file, &path, "out-of-range", format!("`count` must be a number or a `${{variable}}`; found `{text}`"));
                            }
                        }
                        Scalar::Bool(_) => self.error(file, &path, "out-of-range", "`count` must be a number or a `${variable}`"),
                    }
                    self.steps(file, &at(&here, &["steps"]), &r.steps);
                }
                Step::While(w) => {
                    if w.condition.trim().is_empty() {
                        self.error(file, &at(&here, &["condition"]), "empty-condition", "`condition` is empty");
                    }
                    self.condition(file, &at(&here, &["condition"]), &w.condition);
                    self.steps(file, &at(&here, &["steps"]), &w.steps);
                }
                Step::If(branch) => {
                    if branch.condition.trim().is_empty() {
                        self.error(file, &at(&here, &["condition"]), "empty-condition", "`condition` is empty");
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
                            let single = matches!(template::parse(text).as_deref(), Ok([template::Segment::Variable(_)]));
                            if !single {
                                self.error(file, &path, "for-each-source", "`in` must be a list or exactly one `${variable}`");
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
                Step::Include(_) => {}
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
            Think::Fixed(_) => {},
            Think::Template(value) => {
                if !value.contains("${") { self.error(file, here, "think-duration", "think time must be a duration or a variable template"); }
                self.text(file, here, value);
            },
            Think::Shaped(delay) => self.delay(file, here, delay),
            Think::Dynamic(delay) => {
                let range = match delay { DynamicDelay::Random(r) | DynamicDelay::Gaussian(r) => r };
                for (key, value) in [("min", &range.min), ("max", &range.max)] {
                    if !value.contains("${") && crate::duration::parse(value).is_err() { self.error(file, here, "think-duration", format!("invalid {key} duration: {value}")); }
                    self.text(file, here, value);
                }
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
            self.error(file, &at(base, &[key]), "out-of-range", "`min` is larger than `max`");
        }
    }
}

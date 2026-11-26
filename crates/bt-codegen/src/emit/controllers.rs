//! Transactions, CSV data, counters and choices between options.
use super::code::{line, one_line};
use super::names::vars_member;
use super::steps::millis;
use super::text::data_of;
use super::{Emitter, Status, config};
use crate::ir;
use bt_plan::model::Think;
use bt_plan::ts_syntax::quote;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

impl Emitter<'_> {
    pub(super) fn transaction(
        &self,
        transaction: &ir::Transaction,
        out: &mut String,
        depth: usize,
    ) -> Result<(), String> {
        let name = transaction.name.as_str();
        // A delay is a pause before the transaction, outside its time.
        if let Some(delay) = &transaction.delay {
            self.sleep(delay, out, depth)?;
        }
        // Pacing: the transaction takes at least this long, from its start to the next step.
        let pacing = transaction.pacing.as_ref().map(|pacing| {
            let range = |min: &str, max: &str| match (millis(min), millis(max)) {
                (Some(min), Some(max)) if min <= max => Some((
                    format!("{min} + Math.random() * {}", max - min),
                    format!("{min}ms to {max}ms"),
                )),
                _ => None,
            };
            let fixed = |ms: u128| Some((ms.to_string(), format!("{ms}ms")));
            use bt_plan::model::{DynamicDelay, ShapedDelay};
            match pacing {
                Think::Fixed(d) | Think::Shaped(ShapedDelay::Fixed(d)) => {
                    data_of(d).ok()?.as_str().and_then(millis).and_then(fixed)
                }
                Think::Template(text) => millis(text).and_then(fixed),
                Think::Shaped(ShapedDelay::Random(r)) => {
                    let (min, max) = (data_of(&r.min).ok()?, data_of(&r.max).ok()?);
                    range(min.as_str()?, max.as_str()?)
                }
                Think::Dynamic(DynamicDelay::Random(r)) => range(&r.min, &r.max),
                Think::Shaped(ShapedDelay::Gaussian(_))
                | Think::Dynamic(DynamicDelay::Gaussian(_)) => None,
            }
        });
        let inner = match &pacing {
            Some(Some(_)) => {
                line(out, depth, "{");
                line(out, depth + 1, "const started = Date.now();");
                depth + 1
            }
            Some(None) => {
                let shown = data_of(&transaction.pacing)?.to_string();
                self.mark(out, depth, Status::LeftOut, "transaction pacing", &format!("the pacing {} of transaction \"{name}\": only a fixed or evenly random time can be written", one_line(&shown)));
                depth
            }
            None => depth,
        };
        line(
            out,
            inner,
            &format!("await vu.transaction({}, async () => {{", self.text(name)?),
        );
        self.nested(Some(name), Some(false), || {
            self.steps(&transaction.steps, out, inner + 1)
        })?;
        if let Some(timing) = &transaction.timing {
            line(
                out,
                inner,
                &format!("}}, {{ timing: {} }});", quote(timing)),
            );
        } else {
            line(out, inner, "});");
        }
        if let Some(Some((target, shown))) = pacing {
            line(
                out,
                inner,
                &format!(
                    "// Pacing: \"{}\" takes at least {shown}, from its start to the next step.",
                    one_line(name)
                ),
            );
            line(
                out,
                inner,
                &format!("const rest = {target} - (Date.now() - started);"),
            );
            line(
                out,
                inner,
                "if (rest > 0) await vu.sleep(`${Math.round(rest)}ms`);",
            );
            line(out, depth, "}");
        }
        Ok(())
    }

    /// A CSV Data Set: the next row into `vu.vars`, from a source the module declares once.
    pub(super) fn csv(
        &self,
        csv: &bt_plan::model::Csv,
        out: &mut String,
        depth: usize,
    ) -> Result<(), String> {
        let file = csv.file.as_str();
        if file.is_empty() || file.contains("${") {
            self.mark(out, depth, Status::Todo, "csv", &format!("read the next row of the CSV file `{file}` here, whose name is computed: `Object.assign(vu.vars, csv(\"data/name.csv\").next(vu));` with a literal path"));
            return Ok(());
        }
        // The reading options as `csv()` takes them, the file aside.
        let mut options = match data_of(csv)? {
            Value::Object(options) => options,
            _ => Map::new(),
        };
        options.remove("file");
        let key = format!("{file}\n{}", Value::Object(options.clone()));
        let known = self.csv.borrow().get(&key).cloned();
        let constant = match known {
            Some(constant) => constant,
            None => {
                let stem = file
                    .rsplit('/')
                    .next()
                    .unwrap_or(file)
                    .split('.')
                    .next()
                    .unwrap_or("data");
                let constant = self.symbol(&format!("{stem} rows"), "rows");
                let head = format!("const {constant} = csv({}", quote(file));
                let options = if options.is_empty() {
                    String::new()
                } else {
                    format!(
                        ", {}",
                        config(&Value::Object(options), &BTreeMap::new()).print(0, head.len() + 2)
                    )
                };
                self.declarations
                    .borrow_mut()
                    .push(format!("{head}{options});\n"));
                self.csv.borrow_mut().insert(key, constant.clone());
                constant
            }
        };
        line(
            out,
            depth,
            &format!("Object.assign(vu.vars, {constant}.next(vu));"),
        );
        Ok(())
    }

    /// A counter: per user in `vu.state`, which a user keeps between iterations; shared, in the
    /// module.
    pub(super) fn counter(
        &self,
        counter: &ir::Counter,
        out: &mut String,
        depth: usize,
    ) -> Result<(), String> {
        let variable = counter.variable.as_str();
        let start = counter.start.unwrap_or(1);
        let step = counter.step.unwrap_or(1);
        let max = counter.max;
        let per_user = counter.per_user.unwrap_or(true);
        let reset = counter.reset_each_iteration.unwrap_or(false);
        let next = match max {
            Some(max) => {
                format!("last === undefined || last + {step} > {max} ? {start} : last + {step}")
            }
            None => format!("last === undefined ? {start} : last + {step}"),
        };
        let target = vars_member(variable);
        let shown = padded("String(value)".into(), counter.format.as_deref());
        let range = max
            .map(|max| format!(" up to {max}, then from {start} again"))
            .unwrap_or_default();
        if per_user {
            let key = quote(&format!("counter {variable} {}", self.site()));
            line(
                out,
                depth,
                &format!(
                    "// Counter \"{variable}\": from {start} by {step}{range}; each user counts on its own{}.",
                    if reset {
                        ", from the start in each iteration"
                    } else {
                        ""
                    }
                ),
            );
            line(out, depth, "{");
            if reset {
                line(
                    out,
                    depth + 1,
                    &format!("const kept = vu.state[{key}] as [number, number] | undefined;"),
                );
                line(
                    out,
                    depth + 1,
                    "const last = kept && kept[0] === vu.iteration ? kept[1] : undefined;",
                );
                line(out, depth + 1, &format!("const value = {next};"));
                line(
                    out,
                    depth + 1,
                    &format!("vu.state[{key}] = [vu.iteration, value];"),
                );
            } else {
                line(
                    out,
                    depth + 1,
                    &format!("const last = vu.state[{key}] as number | undefined;"),
                );
                line(out, depth + 1, &format!("const value = {next};"));
                line(out, depth + 1, &format!("vu.state[{key}] = value;"));
            }
            line(out, depth + 1, &format!("{target} = {shown};"));
            line(out, depth, "}");
        } else {
            let shared = self.symbol(&format!("{variable} counter"), "counter");
            self.declarations.borrow_mut().push(format!("// The count of counter \"{variable}\", shared by the users that run in one JavaScript runtime.\nconst {shared}: {{ value?: number }} = {{}};\n"));
            self.mark(out, depth, Status::Approximated, "counter", &format!("JMeter shares counter \"{variable}\" between all users; here only the users of one engine worker share it, so with more workers values repeat"));
            line(out, depth, "{");
            line(out, depth + 1, &format!("const last = {shared}.value;"));
            line(out, depth + 1, &format!("const value = {next};"));
            line(out, depth + 1, &format!("{shared}.value = value;"));
            line(out, depth + 1, &format!("{target} = {shown};"));
            line(out, depth, "}");
        }
        Ok(())
    }

    /// Random, weighted, round-robin and switch controllers: one option each time.
    pub(super) fn choose(
        &self,
        choose: &ir::Choose,
        out: &mut String,
        depth: usize,
    ) -> Result<(), String> {
        let options = &choose.options;
        if options.is_empty() {
            return Ok(());
        }
        let count = options.len();
        let by = choose.by;
        line(out, depth, "{");
        let inner = depth + 1;
        let mut tests: Vec<String> = (0..count).map(|i| format!("choice === {i}")).collect();
        match by {
            ir::ChoiceMode::Weight => {
                let weights: Vec<f64> = options.iter().map(|o| o.weight.unwrap_or(1.0)).collect();
                let total: f64 = weights.iter().sum();
                line(
                    out,
                    inner,
                    &format!("const draw = Math.random() * {total};"),
                );
                let mut sum = 0.0;
                tests = weights
                    .iter()
                    .map(|w| {
                        sum += w;
                        format!("draw < {sum}")
                    })
                    .collect();
            }
            ir::ChoiceMode::RoundRobin => {
                let key = quote(&format!("interleave {}", self.site()));
                line(
                    out,
                    inner,
                    "// In turn, per user: vu.state keeps the last one.",
                );
                line(
                    out,
                    inner,
                    &format!(
                        "const choice = (((vu.state[{key}] as number | undefined) ?? -1) + 1) % {count};"
                    ),
                );
                line(out, inner, &format!("vu.state[{key}] = choice;"));
            }
            ir::ChoiceMode::Switch | ir::ChoiceMode::Value => {
                let names = options
                    .iter()
                    .map(|o| self.text(o.when.as_deref().unwrap_or_default()))
                    .collect::<Result<Vec<_>, _>>()?;
                line(
                    out,
                    inner,
                    &format!(
                        "const value = String({});",
                        self.text(choose.value.as_deref().unwrap_or_default())?
                    ),
                );
                let found = format!("[{}].indexOf(value)", names.join(", "));
                // JMeter's Switch Controller: a number is the child's index, the first when out of range.
                let index = if by == ir::ChoiceMode::Switch {
                    format!(
                        "/^\\d+$/.test(value) ? (Number(value) < {count} ? Number(value) : 0) : {found}"
                    )
                } else {
                    found
                };
                match options.iter().position(|o| o.default) {
                    Some(default) => {
                        line(out, inner, &format!("const found = {index};"));
                        line(
                            out,
                            inner,
                            &format!("const choice = found < 0 ? {default} : found;"),
                        );
                    }
                    None => line(out, inner, &format!("const choice = {index};")),
                }
            }
            ir::ChoiceMode::Random => line(
                out,
                inner,
                &format!("const choice = Math.floor(Math.random() * {count});"),
            ),
        }
        for (i, (option, test)) in options.iter().zip(&tests).enumerate() {
            line(
                out,
                inner,
                &format!("{}if ({test}) {{", if i == 0 { "" } else { "} else " }),
            );
            self.steps(&option.steps, out, inner + 1)?;
        }
        line(out, inner, "}");
        line(out, depth, "}");
        Ok(())
    }
}

/// `value` padded with zeros to the length of a `000` format.
pub(super) fn padded(value: String, format: Option<&str>) -> String {
    match format.filter(|f| !f.is_empty() && f.chars().all(|c| c == '0')) {
        Some(format) => format!("{value}.padStart({}, \"0\")", format.len()),
        None => value,
    }
}

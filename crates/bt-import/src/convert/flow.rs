//! Controllers, timers and the Flow Control Action.

use super::*;

/// A JMeter condition as the JavaScript a plan condition is: `"${x}" == "y"` becomes
/// `vars.get("x") == "y"`. The second value says whether someone should check it.
pub(super) fn condition(raw: &str) -> (String, bool) {
    let native = text(raw.trim());
    if bt_plan::template::call_problems(&native).is_empty()
        && bt_codegen::ir::condition::parse(&native).is_some()
    {
        return (native, false);
    }
    if let Some(native) = groovy_condition(raw) {
        return (native, false);
    }
    let mut expression = raw.trim().to_owned();
    let mut review = false;
    // `${__jexl3(...)}` and `${__groovy(...)}` wrap an expression the engine can often run as it is.
    for wrapper in ["${__jexl3(", "${__jexl2(", "${__groovy(", "${__javaScript("] {
        if expression.starts_with(wrapper) && expression.ends_with(")}") {
            expression = expression[wrapper.len()..expression.len() - 2]
                .trim()
                .trim_end_matches(",")
                .to_owned();
            review = true;
        }
    }
    let reference =
        regex::Regex::new(r#"["']?\$\{([A-Za-z_][A-Za-z0-9_]*)\}["']?"#).expect("pattern");
    let expression = reference
        .replace_all(&expression, |found: &regex::Captures| {
            format!("vars.get(\"{}\")", &found[1])
        })
        .into_owned();
    review |= expression.contains("${") || expression.contains(".equals(") || expression.is_empty();
    (expression, review)
}

/// The BreakTest fork's structured If/While conditions (`<prefix>.conditions`: operand,
/// operator, operand; `<prefix>.conditionMatch` all or any). A native condition when every
/// part has one, otherwise JavaScript (the native grammar has no negation). `None` when the
/// element has none. The second value says whether someone should check it.
fn structured_condition(element: &Element, prefix: &str) -> Option<(String, bool)> {
    let Some(crate::jmx::Prop::List(list)) = element.prop(&format!("{prefix}.conditions")) else {
        return None;
    };
    let any = element.text(&format!("{prefix}.conditionMatch")).trim() == "any";
    let field = |c: &Element, name: &str| c.text(&format!("{prefix}.condition.{name}")).to_owned();
    let (mut native, mut script, mut review) = (Vec::new(), Vec::new(), false);
    for (_, prop) in list {
        let crate::jmx::Prop::Element(c) = prop else {
            continue;
        };
        let (a, b) = (field(c, "operand1"), field(c, "operand2"));
        if a.trim().is_empty() && b.trim().is_empty() {
            continue;
        }
        let operator = field(c, "operator");
        let operator = if operator.trim().is_empty() {
            "equals"
        } else {
            operator.trim()
        };
        let (na, mut nb) = (native_operand(&a), native_operand(&b));
        if (operator.starts_with("greater_than") || operator.starts_with("less_than"))
            && b.trim().parse::<f64>().is_ok_and(f64::is_finite)
        {
            nb = b.trim().to_owned();
        }
        let name = a
            .trim()
            .strip_prefix("${")
            .and_then(|n| n.strip_suffix('}'))
            .unwrap_or(a.trim())
            .to_owned();
        let literal = !b.contains("${");
        native.push(match operator {
            "equals" => Some(format!("{na} == {nb}")),
            "not_equals" => Some(format!("{na} != {nb}")),
            "contains" => Some(format!("{na} contains {nb}")),
            "matches_regex" => Some(format!(
                "{na} matches {}",
                native_operand(&format!("^(?:{b})$"))
            )),
            "starts_with" if literal => Some(format!(
                "{na} matches {}",
                native_operand(&format!("^{}", regex::escape(&b)))
            )),
            "ends_with" if literal => Some(format!(
                "{na} matches {}",
                native_operand(&format!("{}$", regex::escape(&b)))
            )),
            "greater_than" => Some(format!("{na} > {nb}")),
            "greater_than_or_equal" => Some(format!("{na} >= {nb}")),
            "less_than" => Some(format!("{na} < {nb}")),
            "less_than_or_equal" => Some(format!("{na} <= {nb}")),
            "exists" => Some(format!("defined({name})")),
            _ => None,
        });
        let (ja, jb) = (
            script_operand(&a, &mut review),
            script_operand(&b, &mut review),
        );
        script.push(match operator {
            "equals" => format!("{ja} === {jb}"),
            "not_equals" => format!("{ja} !== {jb}"),
            "contains" => format!("{ja}.includes({jb})"),
            "not_contains" => format!("!{ja}.includes({jb})"),
            "starts_with" => format!("{ja}.startsWith({jb})"),
            "not_starts_with" => format!("!{ja}.startsWith({jb})"),
            "ends_with" => format!("{ja}.endsWith({jb})"),
            "not_ends_with" => format!("!{ja}.endsWith({jb})"),
            "matches_regex" => format!("new RegExp(\"^(?:\" + {jb} + \")$\").test({ja})"),
            "not_matches_regex" => format!("!new RegExp(\"^(?:\" + {jb} + \")$\").test({ja})"),
            "greater_than" => format!("Number({ja}) > Number({jb})"),
            "greater_than_or_equal" => format!("Number({ja}) >= Number({jb})"),
            "less_than" => format!("Number({ja}) < Number({jb})"),
            "less_than_or_equal" => format!("Number({ja}) <= Number({jb})"),
            "exists" => format!("vars.has({})", serde_json::to_string(&name).unwrap()),
            "not_exists" => format!("!vars.has({})", serde_json::to_string(&name).unwrap()),
            other => {
                review = true;
                format!("false /* unknown operator {other} */")
            }
        });
    }
    if script.is_empty() {
        return None;
    }
    let join = if any { " || " } else { " && " };
    let wrap = |parts: Vec<String>| {
        if parts.len() == 1 {
            parts.into_iter().next().unwrap()
        } else {
            parts
                .iter()
                .map(|p| format!("({p})"))
                .collect::<Vec<_>>()
                .join(join)
        }
    };
    if native.iter().all(Option::is_some) {
        let expression = wrap(native.into_iter().flatten().collect());
        if bt_codegen::ir::condition::parse(&expression).is_some() {
            return Some((expression, false));
        }
    }
    Some((wrap(script), review))
}

/// An operand as the native grammar has it: a lone `${name}` as it is, anything else quoted
/// as text (JMeter compares strings).
fn native_operand(raw: &str) -> String {
    let converted = text(raw);
    let lone = converted
        .strip_prefix("${")
        .and_then(|n| n.strip_suffix('}'))
        .is_some_and(|n| {
            !n.is_empty()
                && n.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
        });
    if lone {
        return converted;
    }
    format!("'{}'", converted.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// An operand as JavaScript text: variables read with `vars.get`, the rest as string literals.
fn script_operand(raw: &str, review: &mut bool) -> String {
    use std::sync::LazyLock;
    static VARIABLE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\$\{([A-Za-z_][A-Za-z0-9_.]*)\}").expect("pattern"));
    let mut parts = Vec::new();
    let mut last = 0;
    for found in VARIABLE.captures_iter(raw) {
        let whole = found.get(0).unwrap();
        if whole.start() > last {
            parts.push(serde_json::to_string(&raw[last..whole.start()]).unwrap());
        }
        parts.push(format!(
            "String(vars.get({}) ?? \"\")",
            serde_json::to_string(&found[1]).unwrap()
        ));
        last = whole.end();
    }
    if last < raw.len() || parts.is_empty() {
        parts.push(serde_json::to_string(&raw[last..]).unwrap());
    }
    *review |= raw[last..].contains("${") || parts.iter().any(|p| p.contains("${"));
    if parts.len() == 1 {
        parts.remove(0)
    } else {
        format!("({})", parts.join(" + "))
    }
}

/// A simple Groovy or JEXL condition (`${__groovy("${x}" != "0")}`) as a native one, when
/// it only compares variables and literals: `vars.get("x")` and `"${x}"` are `${x}`,
/// `Integer.parseInt(...)` a number, `Math.random() < p` a draw from `random(...)`. `<` and `>`
/// between quoted text stay out: Groovy compares those as text, a plan as numbers.
fn groovy_condition(raw: &str) -> Option<String> {
    use regex::Regex;
    use std::sync::LazyLock;
    const NAME: &str = r"\$\{[A-Za-z_][A-Za-z0-9_.]*\}";
    static WRAPPER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?s)^\$\{__(?:groovy|jexl2|jexl3)\((.*?)\s*,?\s*\)\}$").expect("pattern")
    });
    static GET: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"vars\.get\(\s*["']([A-Za-z_][A-Za-z0-9_.]*)["']\s*\)"#).expect("pattern")
    });
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(r#"(?:Integer\.parseInt|Long\.parseLong|Double\.parseDouble)\(\s*"?({NAME})"?\s*\)|({NAME})\??\.(?:toInteger|toLong|toDouble)\(\)"#)).expect("pattern")
    });
    static LOWER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(r"({NAME})\??\.(toLowerCase|toUpperCase)\(\)")).expect("pattern")
    });
    static EQUALS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r#"({NAME}|"[^"]*"|'[^']*')\??\.equals\(\s*("[^"]*"|'[^']*'|{NAME})\s*\)"#
        ))
        .expect("pattern")
    });
    static TERNARY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)^\((.*)\)\s*\?\s*true\s*:\s*false$").expect("pattern"));
    static DRAW: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:Math\.random\(\)|(?:java\.util\.concurrent\.)?ThreadLocalRandom\.current\(\)\.nextDouble\(\)|new\s+(?:java\.util\.)?Random\(\)\.nextDouble\(\))\s*<\s*(\(?\s*[0-9.]+\s*(?:/\s*[0-9.]+\s*)?\)?)").expect("pattern")
    });
    static PERCENT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\(\s*Math\.abs\(\s*new\s+(?:java\.util\.)?Random\(\)\.nextInt\(\)\s*%\s*(\d+)\s*\)\s*\+\s*1\s*\)").expect("pattern")
    });
    static ORDERED_TEXT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"["']\s*[<>]|[<>]=?\s*["']"#).expect("pattern"));
    let inner = WRAPPER.captures(raw.trim())?[1].trim().to_owned();
    if inner.contains(';') || inner.contains("def ") {
        return None;
    }
    let mut expression = GET.replace_all(&inner, "$${$1}").into_owned();
    expression = NUMBER
        .replace_all(&expression, |c: &regex::Captures| {
            c.get(1)
                .or(c.get(2))
                .map_or(String::new(), |m| m.as_str().to_owned())
        })
        .into_owned();
    expression = LOWER
        .replace_all(&expression, |c: &regex::Captures| {
            format!(
                "${{{}({})}}",
                if &c[2] == "toLowerCase" {
                    "lower"
                } else {
                    "upper"
                },
                &c[1]
            )
        })
        .into_owned();
    expression = EQUALS.replace_all(&expression, "$1 == $2").into_owned();
    if let Some(found) = TERNARY.captures(expression.trim()) {
        expression = found[1].to_owned();
    }
    let mut problem = false;
    expression = DRAW
        .replace_all(&expression, |c: &regex::Captures| {
            let probability = c[1].trim().trim_start_matches('(').trim_end_matches(')');
            let value = match probability.split_once('/') {
                Some((a, b)) => a
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .zip(b.trim().parse::<f64>().ok().filter(|b| *b != 0.0))
                    .map(|(a, b)| a / b),
                None => probability.parse::<f64>().ok(),
            };
            match value {
                // One draw in a million keeps the probability to six decimals.
                Some(p) => format!(
                    "${{random(1,1000000)}} <= {}",
                    (p * 1_000_000.0).round() as u64
                ),
                None => {
                    problem = true;
                    String::new()
                }
            }
        })
        .into_owned();
    expression = PERCENT
        .replace_all(&expression, "$${random(1,$1)}")
        .into_owned();
    if problem || ORDERED_TEXT.is_match(&expression) {
        return None;
    }
    let native = text(&expression);
    (bt_plan::template::call_problems(&native).is_empty()
        && bt_codegen::ir::condition::parse(&native).is_some())
    .then_some(native)
}

/// A delay or pacing setting of the BreakTest transaction controller or thread group:
/// `mode` is Disabled, Fixed, Random or Gaussian Random; values are milliseconds.
pub(super) fn shaped(
    mode: &str,
    fixed: &str,
    min: &str,
    max: &str,
) -> Result<Option<Value>, String> {
    let needs =
        |raw: &str| millis(raw).ok_or_else(|| format!("`{raw}` is not a number of milliseconds"));
    Ok(match mode.trim() {
        "" | "Disabled" => None,
        "Fixed" => Some(json!(needs(fixed)?)),
        "Random" => Some(json!({ "random": { "min": needs(min)?, "max": needs(max)? } })),
        "Gaussian Random" | "Gaussian" => {
            Some(json!({ "gaussian": { "min": needs(min)?, "max": needs(max)? } }))
        }
        other => return Err(format!("unknown mode `{other}`")),
    })
}

/// Enabled samplers in these elements and below them.
fn samplers(children: &[Element]) -> usize {
    children
        .iter()
        .filter(|c| c.enabled)
        .map(|c| usize::from(kind(&c.class) == Kind::Sampler) + samplers(&c.children))
        .sum()
}

impl Converter<'_> {
    /// Constant or Precise Throughput Timer as a rate limit `{rate, scope}`. `siblings` are the
    /// elements the timer applies to; away from the top of a thread group the limit is shared
    /// out over the samplers there, since one `throttle` step stands for all of them.
    pub(super) fn throughput(&mut self, element: &Element, siblings: &[Element]) -> Option<Value> {
        let mut notes: Vec<String> = Vec::new();
        let raw = element.text("throughput").trim().to_owned();
        let value = match (raw.parse::<f64>(), property(&raw)) {
            (Ok(n), _) => Some(n),
            (Err(_), Some((name, default))) => {
                notes.push(format!(
                    "the rate came from the property `{name}`; its default {default} is written"
                ));
                default.parse::<f64>().ok()
            }
            _ => None,
        };
        let Some(value) = value.filter(|n| n.is_finite() && *n >= 0.0) else {
            self.record(
                element,
                Outcome::Review(format!(
                    "the throughput `{raw}` is not a number; no rate limit was written"
                )),
            );
            return None;
        };
        if value == 0.0 {
            // JMeter does not wait at all for a target of 0.
            self.record(element, Outcome::Converted);
            return None;
        }
        if self.at_group_top {
            self.record(element, Outcome::Review("Workload request rate limits are no longer supported. Configure iteration pacing or arrival stages in the test.".into()));
            return None;
        }
        let mut per_minute = value;
        let mut scope = "workload";
        if element.class == "PreciseThroughputTimer" {
            let period = element
                .text("throughputPeriod")
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|p| *p > 0.0)
                .unwrap_or(3600.0);
            per_minute = value * 60.0 / period;
            if element
                .text("batchSize")
                .trim()
                .parse::<u32>()
                .is_ok_and(|b| b > 1)
            {
                notes.push("requests are spaced evenly; batches are not reproduced".into());
            }
        } else {
            match element.text("calcMode").trim() {
                "0" => scope = "user",
                "1" | "3" => notes.push(
                    "JMeter shares this rate with every thread group; here each workload has it"
                        .into(),
                ),
                _ => {}
            }
        }
        let count = samplers(siblings);
        if count > 1 {
            notes.push(format!("the {count} samplers here share the rate: one throttle at the start lets each pass at 1/{count} of it"));
            per_minute /= count as f64;
        }
        self.record(
            element,
            if notes.is_empty() {
                Outcome::Converted
            } else {
                Outcome::Review(notes.join("; "))
            },
        );
        Some(json!({ "rate": format!("{}/min", number_text(per_minute)), "scope": scope }))
    }

    /// A timer as a `think` value.
    pub(super) fn timer(&mut self, element: &Element) -> Option<Value> {
        let number = |raw: &str| raw.trim().parse::<f64>().ok().filter(|n| *n >= 0.0);
        let delay = element.text("ConstantTimer.delay");
        let range = element.text("RandomTimer.range");
        // A value that holds `${...}`, as plan text that renders to milliseconds.
        let template = |raw: &str| -> Option<String> {
            let raw = raw.trim();
            (raw.contains("${") || number(raw).is_some()).then(|| text(raw))
        };
        let ms = |n: f64| format!("{}ms", n.round() as u64);
        let mut note = None;
        let converted = match element.class.as_str() {
            "ConstantTimer" => millis(delay).map(|d| json!(d)).or_else(|| {
                template(delay)
                    .filter(|_| delay.contains("${"))
                    .map(|d| json!(format!("{d}ms")))
            }),
            "UniformRandomTimer" => match (number(delay), number(range)) {
                (Some(base), Some(range)) => {
                    Some(json!({ "random": { "min": ms(base), "max": ms(base + range) } }))
                }
                // The same with variables: the engine adds them up when it pauses.
                _ => match (template(delay), template(range)) {
                    (Some(base), Some(range)) => Some(
                        json!({ "random": { "min": format!("{base}ms"), "max": format!("${{sum({base},{range})}}ms") } }),
                    ),
                    _ => None,
                },
            },
            // Offset plus or minus the deviation covers about two thirds of JMeter's pauses.
            "GaussianRandomTimer" => match (number(delay), number(range)) {
                (Some(base), Some(deviation)) => Some(
                    json!({ "gaussian": { "min": ms((base - deviation).max(0.0)), "max": ms(base + deviation) } }),
                ),
                _ => match (template(delay), template(range)) {
                    (Some(base), Some(deviation)) => {
                        note = Some("with variables the pause is centred on offset + deviation, not on the offset: a pause cannot be below zero".to_owned());
                        Some(
                            json!({ "gaussian": { "min": format!("{base}ms"), "max": format!("${{sum({base},{deviation},{deviation})}}ms") } }),
                        )
                    }
                    _ => None,
                },
            },
            // Offset plus a Poisson-distributed value with mean lambda: spread evenly over
            // twice lambda, the same mean.
            "PoissonRandomTimer" => match (number(delay), number(range)) {
                (Some(base), Some(lambda)) => {
                    note = Some(
                        "a Poisson pause is written as an even spread with the same mean"
                            .to_owned(),
                    );
                    Some(json!({ "random": { "min": ms(base), "max": ms(base + 2.0 * lambda) } }))
                }
                _ => None,
            },
            _ => None,
        };
        match (&converted, note) {
            (Some(_), None) => self.record(element, Outcome::Converted),
            (Some(_), Some(note)) => self.record(element, Outcome::Review(note)),
            (None, _) => self.record(element, Outcome::Review(format!("the pause `{delay}` + `{range}` is not a number of milliseconds or a variable; no pause was written"))),
        }
        converted
    }

    /// Flow Control Action: a pause, or the holder of a timer.
    pub(super) fn action(&mut self, element: &Element, outer: &Scope) -> Vec<Value> {
        let action = element.text("ActionProcessor.action").trim();
        if action != "1" {
            let stop = match action {
                "0" | "2" => {
                    if element.text("ActionProcessor.target").trim() == "2" {
                        "test"
                    } else {
                        "user"
                    }
                }
                "3" => "iteration",
                "4" => "next",
                "5" => "loop",
                _ => {
                    self.record(
                        element,
                        Outcome::Review("unknown Flow Control Action; no action converted".into()),
                    );
                    return vec![self.not_converted(element)];
                }
            };
            self.record(
                element,
                if action == "2" {
                    Outcome::Review(
                        "Stop Now maps to graceful stop; already running iterations drain".into(),
                    )
                } else {
                    Outcome::Converted
                },
            );
            return vec![json!({"stop":stop})];
        }
        let mut scope = outer.clone();
        self.path.push(element.name.clone());
        scope.throttles.clear();
        self.collect(&element.children, &mut scope);
        self.path.pop();
        let mut steps: Vec<Value> = std::mem::take(&mut scope.throttles)
            .into_iter()
            .map(throttle_step)
            .collect();
        steps.extend(scope.timers.iter().map(|pause| json!({ "think": pause })));
        let duration = element.text("ActionProcessor.duration");
        match millis(duration) {
            Some(pause) if pause != "0ms" => steps.push(json!({ "think": pause })),
            Some(_) => {}
            None if duration.trim().is_empty() => {}
            None => {
                self.record(
                    element,
                    Outcome::Review(format!(
                        "the pause `{duration}` is not a number of milliseconds"
                    )),
                );
                return steps;
            }
        }
        self.record(element, Outcome::Converted);
        steps
    }

    pub(super) fn controller(&mut self, element: &Element, scope: &Scope) -> Vec<Value> {
        if element.class == "ModuleController" {
            return self.module_call(element, scope);
        }
        if matches!(
            element.class.as_str(),
            "RandomController"
                | "InterleaveControl"
                | "SwitchController"
                | "WeightedSwitchController"
        ) {
            return self.choice_controller(element, scope);
        }
        if element.class == "IncludeController" {
            return self.include(element, scope);
        }
        let mut steps = self.walk(&element.children, scope);
        // `__jm__<name>__idx` of a while or forEach loop: counted here, from 0.
        let mut before: Vec<Value> = Vec::new();
        if matches!(
            element.class.as_str(),
            "WhileController" | "ForeachController"
        ) && self.indexed.contains(&element.name)
        {
            let index = loop_index(&element.name);
            before.push(json!({ "set": { &index: "-1" } }));
            steps.insert(
                0,
                json!({ "set": { &index: format!("${{sum(${{{index}}},1)}}") } }),
            );
        }
        // `walk` put this controller's name on the path; the report names it once.
        let name = self.path.pop();
        let mut notes: Vec<String> = Vec::new();
        // A Simple Controller only groups; its steps stand where it stood.
        if element.class == "GenericController" {
            self.record(element, Outcome::Converted);
            self.path.extend(name);
            return vec![json!({"group":{"name":text(&element.name),"steps":steps}})];
        }
        let step = match element.class.as_str() {
            "OnceOnlyController" => {
                notes.push(
                    "once is per user in the first iteration; review nested-loop reset semantics"
                        .into(),
                );
                Some(json!({"once":steps}))
            }
            "ThroughputController" => {
                if element.text("ThroughputController.style") != "1" {
                    notes.push("total-execution throughput mode is not converted".into());
                    None
                } else if let Ok(of) = element
                    .text("ThroughputController.percentThroughput")
                    .parse::<f64>()
                {
                    notes.push("percentage uses seeded random selection, not JMeter's exact count distribution".into());
                    Some(json!({"percent":{"of":of,"steps":steps}}))
                } else {
                    notes.push("computed throughput percentage is not converted".into());
                    None
                }
            }
            "RunTime" => match element.text("RunTime.seconds").parse::<f64>() {
                Ok(seconds) if seconds.is_finite() && seconds > 0. => {
                    notes.push("timeBox cancels an in-flight async step at the deadline".into());
                    Some(
                        json!({"timeBox":{"for":format!("{}ms",(seconds*1000.).round() as u64),"steps":steps}}),
                    )
                }
                _ => {
                    notes.push("computed runtime duration is not converted".into());
                    None
                }
            },
            "TransactionController" => {
                let mut transaction = Map::new();
                transaction.insert("name".into(), json!(text(&element.name)));
                let get = |name: &str| {
                    element
                        .text(&format!("TransactionController.{name}"))
                        .to_owned()
                };
                let timing = match element.text("TransactionController.timingMode") {
                    "total_exclude_timers" => Some("excludeTimers"),
                    "sum_child_samples" => Some("sumSamples"),
                    "total_include_timers" => None,
                    _ if !element.flag("TransactionController.includeTimers", true) => {
                        Some("sumSamples")
                    }
                    _ => None,
                };
                if let Some(timing) = timing {
                    transaction.insert("timing".into(), timing.into());
                }
                let fixed_delay = if get("delay").is_empty() {
                    get("fixedDelay")
                } else {
                    get("delay")
                };
                for (key, mode, fixed, min, max) in [
                    (
                        "delay",
                        get("delayMode"),
                        fixed_delay,
                        get("delayMin"),
                        get("delayMax"),
                    ),
                    (
                        "pacing",
                        get("pacingMode"),
                        get("fixedPacing"),
                        get("pacingMin"),
                        get("pacingMax"),
                    ),
                ] {
                    match shaped(&mode, &fixed, &min, &max) {
                        Ok(Some(value)) => {
                            transaction.insert(key.into(), value);
                        }
                        Ok(None) => {}
                        Err(problem) => notes.push(format!("{key}: {problem}")),
                    }
                }
                transaction.insert("steps".into(), Value::Array(steps));
                Some(json!({ "transaction": transaction }))
            }
            // The BreakTest fork's Fork Controller: its children run beside the rest of the flow.
            "ForkController" => {
                let mut background = Map::new();
                background.insert("name".into(), json!(text(&element.name)));
                // (JMX property, plan key, JMeter value → plan value); the first value of
                // each is the default, except GRACEFUL for the iteration end.
                type Choices = &'static [(&'static str, &'static str)];
                let options: [(&str, &str, Choices); 4] = [
                    (
                        "ForkController.iteration_end_action",
                        "onIterationEnd",
                        &[
                            ("IMMEDIATE", "cancel"),
                            ("GRACEFUL", "stop"),
                            ("WAIT", "wait"),
                            ("KEEP_RUNNING", "keep"),
                        ],
                    ),
                    (
                        "ForkController.running_action",
                        "ifRunning",
                        &[("SKIP", "skip"), ("RESTART", "restart"), ("WAIT", "wait")],
                    ),
                    (
                        "ForkController.error_action",
                        "onError",
                        &[
                            ("CONTINUE", "continue"),
                            ("STOP_FORK", "stop"),
                            ("END_ITERATION_GRACEFUL", "endIteration"),
                            ("END_ITERATION_IMMEDIATE", "endIterationNow"),
                        ],
                    ),
                    (
                        "ForkController.final_stop_action",
                        "onTestEnd",
                        &[("GRACEFUL", "stop"), ("IMMEDIATE", "cancel")],
                    ),
                ];
                for (property, key, values) in options {
                    let Some(given) = element.given(property) else {
                        continue;
                    };
                    match values.iter().find(|(jmeter, _)| *jmeter == given.trim()) {
                        // The fork's defaults are the plan's: written only when they differ.
                        Some((_, value))
                            if *value != values[if key == "onIterationEnd" { 1 } else { 0 }].1 =>
                        {
                            background.insert(key.into(), json!(value));
                        }
                        Some(_) => {}
                        None => notes.push(format!(
                            "{property} `{given}` is unknown; the default is used"
                        )),
                    }
                }
                background.insert("steps".into(), Value::Array(steps));
                Some(json!({ "background": background }))
            }
            // bzm - Parallel Controller: each child runs on its own, at most MAX_THREAD_NUMBER at
            // once; with PARENT_SAMPLE they report as one sample.
            "ParallelSampler" => {
                let mut parallel = Map::new();
                let limit = element
                    .text("MAX_THREAD_NUMBER")
                    .trim()
                    .parse::<u32>()
                    .ok()
                    .filter(|n| *n > 0);
                // Without a limit every child runs at once: the default of 100 covers that
                // unless there are more children. 100 itself is the default and is left out.
                let max = match limit {
                    Some(limit) if element.flag("LIMIT_MAX_THREAD_NUMBER", false) => limit,
                    _ => (steps.len() as u32).max(100),
                };
                if max != 100 {
                    parallel.insert("maxConcurrency".into(), json!(max));
                }
                parallel.insert("steps".into(), Value::Array(steps));
                let parallel = json!({ "parallel": parallel });
                Some(if element.flag("PARENT_SAMPLE", false) {
                    json!({ "transaction": { "name": text(&element.name), "steps": [parallel] } })
                } else {
                    parallel
                })
            }
            "ParallelController" => {
                let mut parallel = Map::new();
                if let Ok(limit) = element
                    .text("ParallelController.max_parallel")
                    .trim()
                    .parse::<u32>()
                    && limit > 0
                    && limit != 100
                {
                    parallel.insert("maxConcurrency".into(), json!(limit));
                }
                parallel.insert("steps".into(), Value::Array(steps));
                Some(json!({ "parallel": parallel }))
            }
            "LoopController" => {
                let loops = element.text("LoopController.loops").trim().to_owned();
                let count = match loops.parse::<i64>() {
                    Ok(n) if n >= 0 => json!(n),
                    Ok(_) => {
                        notes.push(
                            "the loop runs forever in JMeter; it is written as one pass".into(),
                        );
                        json!(1)
                    }
                    Err(_) => json!(text(&loops)),
                };
                Some(
                    json!({ "repeat": { "count": count, "index": loop_index(&element.name), "steps": steps } }),
                )
            }
            "IfController"
                if element.text("IfController.condition").trim().is_empty()
                    && structured_condition(element, "IfController").is_some() =>
            {
                let (expression, review) =
                    structured_condition(element, "IfController").unwrap_or_default();
                if review {
                    notes.push("check the structured condition's JavaScript".into());
                }
                Some(json!({ "if": { "condition": expression, "then": steps } }))
            }
            "IfController" => {
                // Without a condition JMeter never runs the children.
                let (expression, review) = condition(element.text("IfController.condition"));
                if review && !element.text("IfController.condition").trim().is_empty() {
                    notes.push(format!(
                        "check the condition; the JMeter one was `{}`",
                        element.text("IfController.condition").trim()
                    ));
                }
                Some(
                    json!({ "if": { "condition": if expression.is_empty() { "false".to_owned() } else { expression }, "then": steps } }),
                )
            }
            "ForeachController" => {
                let input = element.text("ForeachController.inputVal").trim();
                let output = element.text("ForeachController.returnVal").trim();
                if !element.flag("ForeachController.useSeparator", true) {
                    notes.push("the input variables are read as a list from an extractor with `which: all`; JMeter read `<input><n>` without `_`".into());
                }
                if !element
                    .text("ForeachController.startIndex")
                    .trim()
                    .is_empty()
                    || !element.text("ForeachController.endIndex").trim().is_empty()
                {
                    notes.push("start and end index are not converted; every value is used".into());
                }
                if input.is_empty() || output.is_empty() {
                    notes.push("the loop has no input or output variable".into());
                    None
                } else {
                    Some(
                        json!({ "forEach": { "in": format!("${{{}}}", text(input)), "as": text(output), "steps": steps } }),
                    )
                }
            }
            "CriticalSectionController" => {
                notes.push(
                    "users do not wait for each other here: the lock is not converted".into(),
                );
                Some(json!({ "group": { "name": text(&element.name), "steps": steps } }))
            }
            "RandomOrderController" => {
                notes.push("the children run in the written order, not shuffled".into());
                Some(json!({ "group": { "name": text(&element.name), "steps": steps } }))
            }
            "WhileController"
                if element.text("WhileController.condition").trim().is_empty()
                    && structured_condition(element, "WhileController").is_some() =>
            {
                let (expression, review) =
                    structured_condition(element, "WhileController").unwrap_or_default();
                if review {
                    notes.push("check the structured condition's JavaScript".into());
                }
                Some(json!({ "while": { "condition": expression, "steps": steps } }))
            }
            "WhileController" => {
                let raw = element.text("WhileController.condition").trim().to_owned();
                let (expression, review) = condition(&raw);
                let blank = raw.is_empty() || raw.eq_ignore_ascii_case("LAST");
                if blank {
                    notes.push("JMeter loops here until a sample fails; that is not converted, the loop is written to run once".into());
                } else if review {
                    notes.push(format!("check the condition; the JMeter one was `{raw}`"));
                }
                Some(
                    json!({ "while": { "condition": if blank { "false".to_owned() } else { expression }, "steps": steps } }),
                )
            }
            _ => None,
        };
        self.record(
            element,
            if notes.is_empty() {
                Outcome::Converted
            } else {
                Outcome::Review(notes.join("; "))
            },
        );
        if let Some(name) = name {
            self.path.push(name);
        }
        // A controller that is not converted takes its steps with it: the TypeScript says so.
        let step = step.or_else(|| Some(self.not_converted(element)));
        before.into_iter().chain(step).collect()
    }

    /// Include Controller: the plan in the file is converted where the controller stands.
    fn include(&mut self, element: &Element, scope: &Scope) -> Vec<Value> {
        let raw = element
            .text("IncludeController.includepath")
            .trim()
            .to_owned();
        let path = Path::new(&raw);
        let path = if path.is_absolute() {
            Some(path.to_path_buf())
        } else {
            self.source_dir.map(|dir| dir.join(path))
        };
        let read = match path {
            _ if raw.is_empty() || raw.contains("${") => {
                Err(format!("the file name `{raw}` is empty or computed"))
            }
            None => Err(format!(
                "`{raw}` cannot be found without the folder of the plan"
            )),
            Some(path) => crate::jmx::read(&path).map_err(|e| e.to_string()),
        };
        let source = match read {
            Ok(source) => source,
            Err(problem) => {
                self.record(
                    element,
                    Outcome::Review(format!("the included plan is not converted: {problem}")),
                );
                return vec![self.not_converted(element)];
            }
        };
        if self.path.len() > 64 {
            self.record(
                element,
                Outcome::Review("includes nest more than 64 levels".into()),
            );
            return vec![self.not_converted(element)];
        }
        // The included test plan's own elements; a test fragment there only holds them.
        let mut children = Vec::new();
        for child in source.root.children {
            if child.class == "TestFragmentController" {
                if child.enabled {
                    children.extend(child.children);
                }
            } else {
                children.push(child);
            }
        }
        let steps = self.walk(&children, scope);
        let name = self.path.pop();
        self.record(element, Outcome::Converted);
        self.path.extend(name);
        vec![json!({ "group": { "name": text(&element.name), "steps": steps } })]
    }
}

impl<'a> Converter<'a> {
    pub(super) fn module_candidates(&self, element: &Element) -> Vec<(Vec<String>, &'a Element)> {
        let path: Vec<String> = element
            .list("ModuleController.node_path")
            .iter()
            .filter_map(|(_, p)| {
                if let crate::jmx::Prop::Text(s) = p {
                    Some(s.clone())
                } else {
                    None
                }
            })
            .collect();
        self.module_targets
            .iter()
            .filter(|(p, _)| !path.is_empty() && (path.ends_with(p) || p.ends_with(&path)))
            .cloned()
            .collect()
    }

    fn module_call(&mut self, element: &Element, scope: &Scope) -> Vec<Value> {
        let candidates = self.module_candidates(element);
        let [(target_path, target)] = candidates.as_slice() else {
            self.record(
                element,
                Outcome::Review(
                    "module target missing or ambiguous; resolve the emitted call".into(),
                ),
            );
            return vec![json!({"call":format!("unresolved_{}",slug(&element.name))})];
        };
        if let Some((_, id)) = self.module_active.iter().find(|(p, _)| p == target_path) {
            let id = id.clone();
            self.record(
                element,
                Outcome::Review("recursive module target; bt check will reject the cycle".into()),
            );
            return vec![json!({"call":id})];
        }
        if self.module_active.len() >= 64 {
            self.record(
                element,
                Outcome::Review("module nesting exceeds 64 levels".into()),
            );
            return vec![json!({"call":"unresolved_module_depth"})];
        }
        // A module inherits its caller's config, not the original target's ancestors.
        // Specialize only when scope differs; repeated identical calls share compiled steps.
        let key = format!("{target_path:?}:{scope:?}");
        if let Some(id) = self.module_ids.get(&key).cloned() {
            self.record(element, Outcome::Converted);
            return vec![json!({"call":id})];
        }
        let mut n = self.module_ids.len();
        let id = loop {
            let id = format!("module_{}_{n}", slug(&target.name));
            if !self.module_fragments.contains_key(&id)
                && !self.fragment_ids.iter().any(|(_, known)| known == &id)
            {
                break id;
            }
            n += 1;
        };
        // Reserve first: recursive references become cycles for bt check rather than recursion here.
        self.module_ids.insert(key, id.clone());
        self.module_fragments.insert(id.clone(), Value::Null);
        self.module_active.push((target_path.clone(), id.clone()));
        let elements = self.report.elements.clone();
        let review = self.report.review.len();
        let unsupported = self.report.unsupported.len();
        let steps = if target.class == "TestFragmentController" {
            self.walk(&target.children, scope)
        } else {
            self.path.push(target.name.clone());
            let steps = self.controller(target, scope);
            self.path.pop();
            steps
        };
        self.module_active.pop();
        let needs_review =
            self.report.review.len() > review || self.report.unsupported.len() > unsupported;
        // Target nodes are counted at their original position; emitted requests/scripts still count.
        self.report.elements = elements;
        self.report.review.truncate(review);
        self.report.unsupported.truncate(unsupported);
        self.module_fragments
            .insert(id.clone(), json!({"steps":steps}));
        self.record(element,if needs_review {Outcome::Review("module target contains items requiring review; see its source element and script report".into())}else{Outcome::Converted});
        vec![json!({"call":id})]
    }
    fn choice_controller(&mut self, element: &Element, outer: &Scope) -> Vec<Value> {
        let mut scope = outer.clone();
        self.collect(&element.children, &mut scope);
        let mut options = Vec::new();
        let mut names = Vec::new();
        for child in element
            .children
            .iter()
            .filter(|e| matches!(kind(&e.class), Kind::Sampler | Kind::Controller))
        {
            if !child.enabled {
                self.report.disabled(&child.class);
                continue;
            }
            let steps = if kind(&child.class) == Kind::Sampler {
                self.sampler(child, &scope)
            } else {
                self.path.push(child.name.clone());
                let s = self.controller(child, &scope);
                self.path.pop();
                s
            };
            names.push(child.name.clone());
            options.push(json!({"steps":steps}));
        }
        if options.is_empty() {
            self.record(
                element,
                Outcome::Review("choice has no runnable children".into()),
            );
            return vec![];
        }
        let mut notes = Vec::new();
        let value = match element.class.as_str() {
            "RandomController" => json!({"by":"random","options":options}),
            "WeightedSwitchController" => {
                // Rows of [weight, name, enabled], one per child in order; a zero or disabled
                // row never runs.
                let mut rows: Vec<f64> = Vec::new();
                for (_, row) in element.list("Weights") {
                    let crate::jmx::Prop::List(cells) = row else {
                        continue;
                    };
                    let texts: Vec<&str> = cells
                        .iter()
                        .filter_map(|(_, c)| {
                            if let crate::jmx::Prop::Text(t) = c {
                                Some(t.as_str())
                            } else {
                                None
                            }
                        })
                        .collect();
                    let weight = texts
                        .iter()
                        .find_map(|t| t.trim().parse::<f64>().ok())
                        .unwrap_or(0.0);
                    rows.push(if texts.contains(&"false") {
                        0.0
                    } else {
                        weight
                    });
                }
                let runnable: Vec<&Element> = element
                    .children
                    .iter()
                    .filter(|e| matches!(kind(&e.class), Kind::Sampler | Kind::Controller))
                    .collect();
                if rows.len() != runnable.len() {
                    notes.push(
                        "the weights do not line up with the children; each child has weight 1",
                    );
                    rows = vec![1.0; runnable.len()];
                }
                let weights = runnable
                    .iter()
                    .zip(&rows)
                    .filter(|(e, _)| e.enabled)
                    .map(|(_, w)| *w);
                let mut weighted = Vec::new();
                for (mut option, weight) in options.into_iter().zip(weights) {
                    if weight > 0.0 {
                        option["weight"] = json!(weight);
                        weighted.push(option);
                    }
                }
                if element.flag("IsRandomChoice", false) {
                    json!({"by":"weight","options":weighted})
                } else {
                    notes.push("JMeter spreads the choices evenly by weight; here each is drawn at random by weight");
                    json!({"by":"weight","options":weighted})
                }
            }
            "InterleaveControl" => {
                if element.flag("InterleaveControl.ignoreSubControllers", false) {
                    notes.push("flattened subcontroller interleave mode is not reproduced");
                }
                json!({"by":"roundRobin","options":options})
            }
            _ => {
                let raw = element.text("SwitchController.value").trim();
                if !raw.contains("${") {
                    let selected = if raw.is_empty() {
                        Some(0)
                    } else if let Some(n) = raw
                        .bytes()
                        .all(|b| b.is_ascii_digit())
                        .then(|| raw.parse::<i32>().ok())
                        .flatten()
                    {
                        Some(if (n as usize) < options.len() {
                            n as usize
                        } else {
                            0
                        })
                    } else {
                        names.iter().position(|n| n == raw).or_else(|| {
                            names.iter().position(|n| n.eq_ignore_ascii_case("default"))
                        })
                    };
                    self.record(element, Outcome::Converted);
                    return selected.map(|i|vec![json!({"group":{"name":text(&element.name),"steps":options[i]["steps"]}})]).unwrap_or_default();
                }
                for (option, name) in options.iter_mut().zip(names) {
                    option["when"] = json!(text(&name));
                    if name.eq_ignore_ascii_case("default") {
                        option["default"] = json!(true);
                    }
                }
                json!({"by":"switch","value":text(raw),"options":options})
            }
        };
        self.record(
            element,
            if notes.is_empty() {
                Outcome::Converted
            } else {
                Outcome::Review(notes.join("; "))
            },
        );
        vec![json!({"choose":value})]
    }
    pub(super) fn dummy(&mut self, element: &Element) -> Vec<Value> {
        let status = element
            .given("RESPONSE_CODE")
            .unwrap_or("200")
            .parse::<u16>();
        let millis = element.given("RESPONSE_TIME").unwrap_or("0").parse::<u64>();
        let successful = element
            .given("SUCCESFULL")
            .or_else(|| element.given("SUCCESSFUL"))
            .map(str::parse::<bool>)
            .transpose();
        match (status, millis, successful) {
            (Ok(status), Ok(ms), Ok(flag))
                if (100..=599).contains(&status) && ms <= i32::MAX as u64 =>
            {
                self.record(element, Outcome::Review("Recorded the configured response time and status with vu.sample(). Add vu.sleep() explicitly if pacing is needed. Simulated response data is omitted.".into()));
                vec![
                    json!({"recordSample":{"name":text(&element.name),"status":status,"successful":flag.unwrap_or(status < 400),"responseTimeMs":ms}}),
                ]
            }
            _ => {
                self.record(element, Outcome::Review("computed or invalid sample status, success or response time needs manual translation".into()));
                vec![self.not_converted(element)]
            }
        }
    }
}

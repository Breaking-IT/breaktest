//! Controllers, timers and the Flow Control Action.

use super::*;

/// A JMeter condition as the JavaScript a plan condition is: `"${x}" == "y"` becomes
/// `vars.get("x") == "y"`. The second value says whether someone should check it.
pub(super) fn condition(raw: &str) -> (String, bool) {
    let native = text(raw.trim());
    if bt_plan::template::call_problems(&native).is_empty() && bt_plan::condition::parse(&native).is_some() { return (native, false); }
    let mut expression = raw.trim().to_owned();
    let mut review = false;
    // `${__jexl3(...)}` and `${__groovy(...)}` wrap an expression the engine can often run as it is.
    for wrapper in ["${__jexl3(", "${__jexl2(", "${__groovy(", "${__javaScript("] {
        if expression.starts_with(wrapper) && expression.ends_with(")}") {
            expression = expression[wrapper.len()..expression.len() - 2].trim().trim_end_matches(",").to_owned();
            review = true;
        }
    }
    let reference = regex::Regex::new(r#"["']?\$\{([A-Za-z_][A-Za-z0-9_]*)\}["']?"#).expect("pattern");
    let expression = reference.replace_all(&expression, |found: &regex::Captures| format!("vars.get(\"{}\")", &found[1])).into_owned();
    review |= expression.contains("${") || expression.contains(".equals(") || expression.is_empty();
    (expression, review)
}

/// A delay or pacing setting of the BreakTest transaction controller or thread group:
/// `mode` is Disabled, Fixed, Random or Gaussian Random; values are milliseconds.
pub(super) fn shaped(mode: &str, fixed: &str, min: &str, max: &str) -> Result<Option<Value>, String> {
    let needs = |raw: &str| millis(raw).ok_or_else(|| format!("`{raw}` is not a number of milliseconds"));
    Ok(match mode.trim() {
        "" | "Disabled" => None,
        "Fixed" => Some(json!(needs(fixed)?)),
        "Random" => Some(json!({ "random": { "min": needs(min)?, "max": needs(max)? } })),
        "Gaussian Random" | "Gaussian" => Some(json!({ "gaussian": { "min": needs(min)?, "max": needs(max)? } })),
        other => return Err(format!("unknown mode `{other}`")),
    })
}

impl Converter<'_> {
    /// A timer as a `think` value.
    pub(super) fn timer(&mut self, element: &Element) -> Option<Value> {
        let number = |raw: &str| raw.trim().parse::<f64>().ok().filter(|n| *n >= 0.0);
        let delay = element.text("ConstantTimer.delay");
        let range = element.text("RandomTimer.range");
        let converted = match element.class.as_str() {
            "ConstantTimer" => millis(delay).map(|d| json!(d)),
            "UniformRandomTimer" => match (number(delay), number(range)) {
                (Some(base), Some(range)) => Some(json!({ "random": { "min": format!("{}ms", base.round() as u64), "max": format!("{}ms", (base + range).round() as u64) } })),
                _ => None,
            },
            // Offset plus or minus the deviation covers about two thirds of JMeter's pauses.
            "GaussianRandomTimer" => match (number(delay), number(range)) {
                (Some(base), Some(deviation)) => Some(json!({ "gaussian": { "min": format!("{}ms", (base - deviation).max(0.0).round() as u64), "max": format!("{}ms", (base + deviation).round() as u64) } })),
                _ => None,
            },
            _ => None,
        };
        match &converted {
            Some(_) => self.record(element, Outcome::Converted),
            None => self.record(element, Outcome::Review(format!("the pause `{delay}` + `{range}` is not a plain number of milliseconds; no pause was written"))),
        }
        converted
    }

    /// Flow Control Action: a pause, or the holder of a timer.
    pub(super) fn action(&mut self, element: &Element, outer: &Scope) -> Vec<Value> {
        if element.text("ActionProcessor.action").trim() != "1" {
            self.other_pending(element, "WP2");
            return Vec::new();
        }
        let mut scope = outer.clone();
        self.path.push(element.name.clone());
        self.collect(&element.children, &mut scope);
        self.path.pop();
        let mut steps: Vec<Value> = scope.timers.iter().map(|pause| json!({ "think": pause })).collect();
        let duration = element.text("ActionProcessor.duration");
        match millis(duration) {
            Some(pause) if pause != "0ms" => steps.push(json!({ "think": pause })),
            Some(_) => {}
            None if duration.trim().is_empty() => {}
            None => {
                self.record(element, Outcome::Review(format!("the pause `{duration}` is not a number of milliseconds")));
                return steps;
            }
        }
        self.record(element, Outcome::Converted);
        steps
    }

    pub(super) fn other_pending(&mut self, element: &Element, package: &'static str) {
        self.record(element, Outcome::Pending(package));
    }

    pub(super) fn controller(&mut self, element: &Element, scope: &Scope) -> Vec<Value> {
        let steps = self.walk(&element.children, scope);
        // `walk` put this controller's name on the path; the report names it once.
        let name = self.path.pop();
        let mut notes: Vec<String> = Vec::new();
        // A Simple Controller only groups; its steps stand where it stood.
        if element.class == "GenericController" {
            self.record(element, Outcome::Converted);
            self.path.extend(name);
            return steps;
        }
        let step = match element.class.as_str() {
            "TransactionController" => {
                let mut transaction = Map::new();
                transaction.insert("name".into(), json!(text(&element.name)));
                let get = |name: &str| element.text(&format!("TransactionController.{name}")).to_owned();
                let fixed_delay = if get("delay").is_empty() { get("fixedDelay") } else { get("delay") };
                for (key, mode, fixed, min, max) in [("delay", get("delayMode"), fixed_delay, get("delayMin"), get("delayMax")), ("pacing", get("pacingMode"), get("fixedPacing"), get("pacingMin"), get("pacingMax"))] {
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
            "ParallelController" => {
                let mut parallel = Map::new();
                if let Ok(limit) = element.text("ParallelController.max_parallel").trim().parse::<u32>()
                    && limit > 0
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
                        notes.push("the loop runs forever in JMeter; it is written as one pass".into());
                        json!(1)
                    }
                    Err(_) => json!(text(&loops)),
                };
                Some(json!({ "repeat": { "count": count, "steps": steps } }))
            }
            "IfController" => {
                let (expression, review) = condition(element.text("IfController.condition"));
                if review {
                    notes.push(format!("check the condition; the JMeter one was `{}`", element.text("IfController.condition").trim()));
                }
                Some(json!({ "if": { "condition": if expression.is_empty() { "true".to_owned() } else { expression }, "then": steps } }))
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
                Some(json!({ "while": { "condition": if blank { "false".to_owned() } else { expression }, "steps": steps } }))
            }
            _ => None,
        };
        self.record(element, if notes.is_empty() { Outcome::Converted } else { Outcome::Review(notes.join("; ")) });
        if let Some(name) = name {
            self.path.push(name);
        }
        step.into_iter().collect()
    }
}

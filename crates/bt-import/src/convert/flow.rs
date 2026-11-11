//! Controllers, timers and the Flow Control Action.

use super::*;

/// A JMeter condition as the JavaScript a plan condition is: `"${x}" == "y"` becomes
/// `vars.get("x") == "y"`. The second value says whether someone should check it.
pub(super) fn condition(raw: &str) -> (String, bool) {
    let native = text(raw.trim());
    if bt_plan::template::call_problems(&native).is_empty()
        && bt_plan::condition::parse(&native).is_some()
    {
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

impl Converter<'_> {
    /// A timer as a `think` value.
    pub(super) fn timer(&mut self, element: &Element) -> Option<Value> {
        let number = |raw: &str| raw.trim().parse::<f64>().ok().filter(|n| *n >= 0.0);
        let delay = element.text("ConstantTimer.delay");
        let range = element.text("RandomTimer.range");
        let converted = match element.class.as_str() {
            "ConstantTimer" => millis(delay).map(|d| json!(d)),
            "UniformRandomTimer" => match (number(delay), number(range)) {
                (Some(base), Some(range)) => Some(
                    json!({ "random": { "min": format!("{}ms", base.round() as u64), "max": format!("{}ms", (base + range).round() as u64) } }),
                ),
                _ => None,
            },
            // Offset plus or minus the deviation covers about two thirds of JMeter's pauses.
            "GaussianRandomTimer" => match (number(delay), number(range)) {
                (Some(base), Some(deviation)) => Some(
                    json!({ "gaussian": { "min": format!("{}ms", (base - deviation).max(0.0).round() as u64), "max": format!("{}ms", (base + deviation).round() as u64) } }),
                ),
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
                    return vec![];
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
        self.collect(&element.children, &mut scope);
        self.path.pop();
        let mut steps: Vec<Value> = scope
            .timers
            .iter()
            .map(|pause| json!({ "think": pause }))
            .collect();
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
            "RandomController" | "InterleaveControl" | "SwitchController"
        ) {
            return self.choice_controller(element, scope);
        }
        let steps = self.walk(&element.children, scope);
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
            "ParallelController" => {
                let mut parallel = Map::new();
                if let Ok(limit) = element
                    .text("ParallelController.max_parallel")
                    .trim()
                    .parse::<u32>()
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
            "IfController" => {
                let (expression, review) = condition(element.text("IfController.condition"));
                if review {
                    notes.push(format!(
                        "check the condition; the JMeter one was `{}`",
                        element.text("IfController.condition").trim()
                    ));
                }
                Some(
                    json!({ "if": { "condition": if expression.is_empty() { "true".to_owned() } else { expression }, "then": steps } }),
                )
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
        step.into_iter().collect()
    }
}

impl Converter<'_> {
    fn module_call(&mut self, element: &Element, scope: &Scope) -> Vec<Value> {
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
        let candidates: Vec<_> = self
            .module_targets
            .iter()
            .filter(|(p, _)| !path.is_empty() && (path.ends_with(p) || p.ends_with(&path)))
            .cloned()
            .collect();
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
        match (status, millis) {
            (Ok(status), Ok(ms)) => {
                self.record(element,Outcome::Review("dummy body/status/elapsed time converted; verify plugin success flag and latency/request-data semantics".into()));
                vec![
                    json!({"dummy":{"name":text(&element.name),"status":status,"body":text(element.text("RESPONSE_DATA")),"latency":format!("{ms}ms")}}),
                ]
            }
            _ => {
                self.record(
                    element,
                    Outcome::Review("computed dummy status/time is not converted".into()),
                );
                vec![]
            }
        }
    }
}

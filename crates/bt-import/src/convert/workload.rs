//! Thread group settings and BreakTest scenarios as plan scenarios.

use super::*;

/// A whole number that may be written as `${__P(name,default)}`: the default is used, and
/// `bt run --users`, `--ramp-up` and `--duration` override it as `-J` did.
fn number(raw: &str, notes: &mut Vec<String>, what: &str) -> Option<u64> {
    let raw = raw.trim();
    if let Ok(n) = raw.parse::<u64>() {
        return Some(n);
    }
    if let Some((_, default)) = property(raw)
        && let Ok(n) = default.parse()
    {
        return Some(n);
    }
    if !raw.is_empty() {
        notes.push(format!("{what} `{raw}` is not a number"));
    }
    None
}

/// Seconds as a plan duration: `90s`, `5m`.
fn seconds(n: u64) -> String {
    if n > 0 && n.is_multiple_of(3600) {
        format!("{}h", n / 3600)
    } else if n > 0 && n.is_multiple_of(60) {
        format!("{}m", n / 60)
    } else {
        format!("{n}s")
    }
}

/// The BreakTest closed schedule `threadsPhase(users, seconds) …`: each phase changes the
/// number of users to `users` evenly over `seconds`.
fn closed_stages(schedule: &str, notes: &mut Vec<String>) -> Vec<Value> {
    let phase = regex::Regex::new(r"(?i)threadsPhase\s*\(\s*(\d+)\s*,\s*(\d+)\s*\)").expect("pattern");
    let mut stages = Vec::new();
    let mut users = 0u64;
    for found in phase.captures_iter(schedule) {
        let (target, over) = (found[1].parse::<u64>().unwrap_or(0), found[2].parse::<u64>().unwrap_or(0));
        if target == users {
            if over > 0 {
                stages.push(json!({ "hold": seconds(over) }));
            }
        } else if over > 0 {
            stages.push(json!({ "rampTo": target, "over": seconds(over) }));
        } else {
            stages.push(json!({ "rampTo": target }));
        }
        users = target;
    }
    if stages.is_empty() {
        notes.push(format!("the schedule `{schedule}` has no phase"));
    }
    stages
}

/// A JMeter open model schedule (`rate(10/min) random_arrivals(5 min) rate(20/min) pause(1 min)`)
/// as stages, and whether arrivals are random. `${__P(name,default)}` is read as its default.
fn open_stages(schedule: &str, notes: &mut Vec<String>) -> Option<(Vec<Value>, bool)> {
    let (schedule, _) = property_defaults(schedule);
    let comments = regex::Regex::new(r"(?s)/\*.*?\*/").expect("pattern");
    let schedule = comments.replace_all(&schedule, " ");
    // The BreakTest fork's shorthand: users per minute over seconds, optionally random.
    let constant = regex::Regex::new(r"(?i)constantThreadsPerMinDuring\s*\(\s*([0-9.]+)\s*,\s*([0-9.]+)\s*(?:,\s*(true|false)\s*)?\)").expect("pattern");
    let ramp = regex::Regex::new(r"(?i)rampThreadsPerMinDuring\s*\(\s*([0-9.]+)\s*,\s*([0-9.]+)\s*,\s*([0-9.]+)\s*(?:,\s*(true|false)\s*)?\)").expect("pattern");
    let kind = |flag: Option<regex::Match>| if flag.is_some_and(|f| f.as_str().eq_ignore_ascii_case("true")) { "random" } else { "even" };
    let schedule = constant.replace_all(&schedule, |c: &regex::Captures| format!("rate({}/min) {}_arrivals({} s) rate({}/min)", &c[1], kind(c.get(3)), &c[2], &c[1]));
    let schedule = ramp.replace_all(&schedule, |c: &regex::Captures| format!("rate({}/min) {}_arrivals({} s) rate({}/min)", &c[1], kind(c.get(4)), &c[3], &c[2]));
    let token = regex::Regex::new(r"(?i)\b(rate|random_arrivals|even_arrivals|pause)\s*\(\s*([^)]*?)\s*\)").expect("pattern");
    let tokens: Vec<(String, String)> = token.captures_iter(&schedule).map(|c| (c[1].to_lowercase(), c[2].to_owned())).collect();
    let rate = |raw: &str| -> Option<(f64, String)> {
        let (count, unit) = raw.split_once('/').unwrap_or((raw, "sec"));
        let count = count.trim().parse::<f64>().ok().filter(|n| *n >= 0.0)?;
        let (count, unit) = match unit.trim().to_lowercase().as_str() {
            "ms" => (count * 1000.0, "s"),
            "s" | "sec" | "second" => (count, "s"),
            "m" | "min" | "minute" => (count, "min"),
            "h" | "hour" => (count, "h"),
            "d" | "day" => (count / 24.0, "h"),
            _ => return None,
        };
        let per_second = count / match unit { "s" => 1.0, "min" => 60.0, _ => 3600.0 };
        Some((per_second, format!("{}/{unit}", number_text(count))))
    };
    let duration = |raw: &str| -> Option<String> {
        let raw = raw.trim().to_lowercase();
        let digits = raw.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(raw.len());
        let count = raw[..digits].parse::<f64>().ok()?;
        let unit = match raw[digits..].trim() {
            "ms" => return Some(format!("{}ms", count.round() as u64)),
            "" | "s" | "sec" | "second" | "seconds" => 1.0,
            "m" | "min" | "minute" | "minutes" => 60.0,
            "h" | "hour" | "hours" => 3600.0,
            "d" | "day" | "days" => 86400.0,
            _ => return None,
        };
        Some(seconds((count * unit).round() as u64))
    };
    let mut stages = Vec::new();
    let mut random = false;
    // The rate set last, and the rate the stages written so far end on.
    let (mut level, mut current): (Option<(f64, String)>, f64) = (None, 0.0);
    for (index, (name, argument)) in tokens.iter().enumerate() {
        match name.as_str() {
            "rate" => match rate(argument) {
                Some(r) => level = Some(r),
                None => {
                    notes.push(format!("the rate `{argument}` is not converted"));
                    return None;
                }
            },
            "pause" => {
                stages.push(json!({ "rate": "0/s", "for": duration(argument)? }));
                current = 0.0;
            }
            _ => {
                random |= name == "random_arrivals";
                let over = duration(argument)?;
                let Some((from, from_text)) = level.clone() else {
                    notes.push("arrivals come before any rate".into());
                    return None;
                };
                let to = match tokens.get(index + 1) {
                    Some((next, argument)) if next == "rate" => rate(argument),
                    _ => None,
                };
                match to {
                    Some((to, to_text)) if (to - from).abs() > f64::EPSILON => {
                        if (from - current).abs() > f64::EPSILON {
                            stages.push(json!({ "rampRate": from_text, "over": "0s" }));
                        }
                        stages.push(json!({ "rampRate": to_text, "over": over }));
                        current = to;
                    }
                    _ => {
                        stages.push(json!({ "rate": from_text, "for": over }));
                        current = from;
                    }
                }
            }
        }
    }
    if stages.is_empty() {
        notes.push(format!("the open model schedule `{schedule}` has no arrivals"));
        return None;
    }
    Some((stages, random))
}

impl Converter<'_> {
    /// One workload from the settings of a thread group or a BreakTest scenario workload.
    fn workload(&mut self, settings: &Element, flow: &str, notes: &mut Vec<String>) -> Value {
        let mut workload = Map::new();
        workload.insert("flow".into(), json!(flow));
        let open = settings.class == "OpenModelThreadGroup" || settings.text("ThreadGroup.model").trim().eq_ignore_ascii_case("open");
        let scheduler = settings.flag("ThreadGroup.scheduler", false) || settings.prop("ThreadGroup.scheduler").is_none();
        // The start delay counts only with the scheduler on, as in JMeter.
        if scheduler && let Some(delay) = number(settings.text("ThreadGroup.delay"), &mut Vec::new(), "").filter(|d| *d > 0) {
            workload.insert("startAfter".into(), json!(seconds(delay)));
        }
        if open {
            match open_stages(settings.text("OpenModelThreadGroup.schedule"), notes) {
                Some((stages, random)) => {
                    workload.insert("model".into(), json!("open"));
                    workload.insert("stages".into(), json!(stages));
                    if random {
                        workload.insert("arrivals".into(), json!("random"));
                    }
                    if let Some(max) = number(settings.text("OpenModelThreadGroup.max_threads"), notes, "the most users").filter(|m| *m > 0) {
                        workload.insert("maxUsers".into(), json!(max));
                    }
                    self.workload_common(settings, flow, &mut workload, notes);
                    return Value::Object(workload);
                }
                None => notes.push("the open model schedule is not converted; a closed workload is written".into()),
            }
        }
        if settings.text("ThreadGroup.closed_mode").trim().eq_ignore_ascii_case("custom") {
            let stages = closed_stages(settings.text("ThreadGroup.closed_schedule"), notes);
            if !stages.is_empty() {
                // Users keep iterating until the schedule ends.
                workload.insert("stages".into(), json!(stages));
                self.workload_common(settings, flow, &mut workload, notes);
                return Value::Object(workload);
            }
        }
        workload.insert("users".into(), json!(number(settings.text("ThreadGroup.num_threads"), notes, "the number of users").unwrap_or(1).max(1)));
        if let Some(ramp) = number(settings.text("ThreadGroup.ramp_time"), notes, "the ramp-up").filter(|r| *r > 0) {
            workload.insert("rampUp".into(), json!(format!("{ramp}s")));
        }
        let duration = if scheduler { number(settings.text("ThreadGroup.duration"), notes, "the duration").filter(|d| *d > 0) } else { None };
        if let Some(duration) = duration {
            workload.insert("duration".into(), json!(format!("{duration}s")));
        }
        let controller = settings.element("ThreadGroup.main_controller");
        let loops = controller.map(|c| c.text("LoopController.loops").trim().to_owned()).unwrap_or_default();
        let forever = controller.is_some_and(|c| c.flag("LoopController.continue_forever", false)) || loops == "-1";
        match (forever, duration) {
            (true, Some(_)) => {}
            (true, None) => {
                notes.push("the thread group runs forever; one iteration is written, set a duration".into());
                workload.insert("iterations".into(), json!(1));
            }
            (false, _) => {
                if let Some((name, _)) = property(&loops) {
                    notes.push(format!("the loop count came from the property `{name}`; its default is written"));
                }
                workload.insert("iterations".into(), json!(number(&loops, notes, "the loop count").unwrap_or(1).max(1)));
            }
        }
        if let (Some(ramp), Some(duration)) = (workload.get("rampUp").cloned(), duration)
            && ramp.as_str().and_then(|r| r.trim_end_matches('s').parse::<u64>().ok()).is_some_and(|r| r > duration)
        {
            workload.shift_remove("rampUp");
            notes.push("the ramp-up is longer than the duration and was left out".into());
        }
        match flow::shaped(settings.text("ThreadGroup.pacingMode"), settings.text("ThreadGroup.fixedPacing"), settings.text("ThreadGroup.pacingMin"), settings.text("ThreadGroup.pacingMax")) {
            Ok(Some(pacing)) => {
                // Workload pacing takes `{fixed: ...}` where a transaction takes the bare duration.
                workload.insert("pacing".into(), if pacing.is_string() { json!({ "fixed": pacing }) } else { pacing });
            }
            Ok(None) => {}
            Err(problem) => notes.push(format!("pacing: {problem}")),
        }
        self.workload_common(settings, flow, &mut workload, notes);
        Value::Object(workload)
    }

    /// Settings every kind of workload has: error handling, new users, the rate limit.
    fn workload_common(&mut self, settings: &Element, flow: &str, workload: &mut Map<String, Value>, notes: &mut Vec<String>) {
        match settings.text("ThreadGroup.on_sample_error").trim() {
            "" | "continue" => {}
            "startnextloop" => {
                workload.insert("onError".into(), json!("nextIteration"));
            }
            "stopthread" => {
                workload.insert("onError".into(), json!("stopUser"));
            }
            "stoptest" | "stoptestnow" => {
                workload.insert("onError".into(), json!("stopTest"));
            }
            other => notes.push(format!("unknown error action `{other}`")),
        }
        if !settings.flag("ThreadGroup.same_user_on_next_iteration", true) {
            workload.insert("newUserEachIteration".into(), json!(true));
        }
        if let Some(limit) = self.flow_rates.get(flow) {
            workload.insert("maxRate".into(), limit["rate"].clone());
            if limit["scope"] == "user" {
                workload.insert("rateScope".into(), json!("user"));
            }
        }
    }

    /// Scenarios: the BreakTest ones when the plan has them, otherwise one with every thread group.
    pub(super) fn scenarios(&mut self, scenarios: &[&Element], flows: &[(&Element, String)]) -> Value {
        let mut out = Map::new();
        if scenarios.is_empty() {
            let mut workloads = Vec::new();
            for (group, flow) in flows {
                let mut notes = Vec::new();
                let mut workload = self.workload(group, flow, &mut notes);
                // Results are kept per workload name; same-named thread groups need their own.
                if flows.iter().filter(|(other, _)| other.name == group.name).count() > 1
                    && let Some(map) = workload.as_object_mut()
                {
                    map.insert("name".into(), json!(flow));
                }
                workloads.push(workload);
                self.record(group, if notes.is_empty() { Outcome::Converted } else { Outcome::Review(notes.join("; ")) });
            }
            if !workloads.is_empty() {
                out.insert("load".into(), json!({ "workloads": workloads }));
            }
            return Value::Object(out);
        }
        let mut one_enabled = false;
        for scenario in scenarios {
            let mut notes = Vec::new();
            let mut workloads = Vec::new();
            for settings in scenario.elements("Scenario.workloads") {
                let id = settings.text("ScenarioWorkload.thread_group_id");
                let flow = flows.iter().find(|(group, _)| group.text("BreakTest.threadGroup.id") == id || group.name == settings.name);
                match flow {
                    Some((_, flow)) => {
                        let mut workload = self.workload(settings, flow, &mut notes);
                        // Results are kept per workload name: a flow used twice needs a name each time.
                        let uses = workloads.iter().filter(|w: &&Value| w["flow"] == json!(flow)).count();
                        if uses > 0 && let Some(map) = workload.as_object_mut() {
                            map.insert("name".into(), json!(format!("{flow}_{}", uses + 1)));
                        }
                        workloads.push(workload);
                    }
                    None => notes.push(format!("the workload `{}` refers to a thread group that is missing or disabled", settings.name)),
                }
            }
            let mut body = Map::new();
            if scenario.flag("Scenario.run_consecutively", false) {
                body.insert("order".into(), json!("sequence"));
            }
            // A plan runs one scenario by default: the first enabled one stays enabled.
            if !scenario.enabled || one_enabled {
                body.insert("enabled".into(), json!(false));
            } else if !workloads.is_empty() {
                one_enabled = true;
            }
            if workloads.is_empty() {
                notes.push("the scenario has no workload that could be converted and was left out".into());
            } else {
                body.insert("workloads".into(), Value::Array(workloads));
                out.insert(unique(slug(&scenario.name), &out), Value::Object(body));
            }
            self.record(scenario, if notes.is_empty() { Outcome::Converted } else { Outcome::Review(notes.join("; ")) });
        }
        // With BreakTest scenarios the thread groups carry no settings of their own.
        for (group, _) in flows {
            self.record(group, Outcome::Converted);
        }
        Value::Object(out)
    }
}

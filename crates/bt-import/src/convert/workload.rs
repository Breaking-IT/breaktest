//! Thread group settings and BreakTest JMX scenarios as plan tests.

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

/// A plan duration back to seconds, for the durations this file writes.
fn length(value: &Value) -> u64 {
    value
        .as_str()
        .and_then(|text| bt_plan::duration::parse(text).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Seconds from the start of the first stage to the start of the last one's hold.
fn stages_length(stages: &[Value]) -> u64 {
    stages
        .iter()
        .map(|stage| length(&stage["ramp"]) + length(&stage["hold"]))
        .sum()
}

/// The BreakTest closed schedule `threadsPhase(users, seconds) …`: each phase changes the
/// number of users to `users` evenly over `seconds`; a phase that keeps the number is a hold.
fn closed_stages(schedule: &str, notes: &mut Vec<String>) -> Vec<Value> {
    let phase =
        regex::Regex::new(r"(?i)threadsPhase\s*\(\s*(\d+)\s*,\s*(\d+)\s*\)").expect("pattern");
    let mut stages: Vec<Value> = Vec::new();
    let mut users = 0u64;
    for found in phase.captures_iter(schedule) {
        let (target, over) = (
            found[1].parse::<u64>().unwrap_or(0),
            found[2].parse::<u64>().unwrap_or(0),
        );
        match stages.last_mut() {
            Some(last) if target == users => {
                let held = length(&last["hold"]) + over;
                if held > 0 {
                    last["hold"] = json!(seconds(held));
                }
            }
            _ if target == users && over == 0 => {}
            _ if target == users => stages.push(json!({ "users": target, "hold": seconds(over) })),
            _ if over > 0 => stages.push(json!({ "users": target, "ramp": seconds(over) })),
            _ => stages.push(json!({ "users": target })),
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
    let kind = |flag: Option<regex::Match>| {
        if flag.is_some_and(|f| f.as_str().eq_ignore_ascii_case("true")) {
            "random"
        } else {
            "even"
        }
    };
    let schedule = constant.replace_all(&schedule, |c: &regex::Captures| {
        format!(
            "rate({}/min) {}_arrivals({} s) rate({}/min)",
            &c[1],
            kind(c.get(3)),
            &c[2],
            &c[1]
        )
    });
    let schedule = ramp.replace_all(&schedule, |c: &regex::Captures| {
        format!(
            "rate({}/min) {}_arrivals({} s) rate({}/min)",
            &c[1],
            kind(c.get(4)),
            &c[3],
            &c[2]
        )
    });
    let token =
        regex::Regex::new(r"(?i)\b(rate|random_arrivals|even_arrivals|pause)\s*\(\s*([^)]*?)\s*\)")
            .expect("pattern");
    let tokens: Vec<(String, String)> = token
        .captures_iter(&schedule)
        .map(|c| (c[1].to_lowercase(), c[2].to_owned()))
        .collect();
    // A rate as users per second, and as a plan writes it: a number per second, else text.
    let rate = |raw: &str| -> Option<(f64, Value)> {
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
        let per_second = count
            / match unit {
                "s" => 1.0,
                "min" => 60.0,
                _ => 3600.0,
            };
        let written = if unit == "s" || count == 0.0 {
            serde_json::Number::from_f64(count)
                .map(|n| {
                    if count.fract() == 0.0 {
                        json!(count as u64)
                    } else {
                        Value::Number(n)
                    }
                })
                .unwrap_or(json!(0))
        } else {
            json!(format!("{}/{unit}", number_text(count)))
        };
        Some((per_second, written))
    };
    let duration = |raw: &str| -> Option<String> {
        let raw = raw.trim().to_lowercase();
        let digits = raw
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(raw.len());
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
    // The rate set last.
    let mut level: Option<(f64, Value)> = None;
    for (index, (name, argument)) in tokens.iter().enumerate() {
        match name.as_str() {
            "rate" => match rate(argument) {
                Some(r) => level = Some(r),
                None => {
                    notes.push(format!("the rate `{argument}` is not converted"));
                    return None;
                }
            },
            "pause" => stages.push(json!({ "rate": 0, "ramp": duration(argument)? })),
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
                        stages.push(json!({ "rate": from_text, "rampTo": to_text, "ramp": over }))
                    }
                    _ => stages.push(json!({ "rate": from_text, "ramp": over })),
                }
            }
        }
    }
    if stages.is_empty() {
        notes.push(format!(
            "the open model schedule `{schedule}` has no arrivals"
        ));
        return None;
    }
    Some((stages, random))
}

/// A flow entry of a test, and how long its own schedule takes when it says so.
struct Entry {
    body: Map<String, Value>,
    delay: u64,
    /// Seconds from the entry's start to the end its thread group asked for.
    end: Option<u64>,
}

impl Entry {
    /// Seconds from the test's start until this entry is done, when known.
    fn ends_at(&self) -> Option<u64> {
        self.end.map(|end| end + self.delay)
    }

    /// The entry as written in a test that lasts `total` seconds: the last stage holds until
    /// the test ends, so an entry that ends earlier gets a last stage without users.
    fn finish(mut self, total: u64) -> Value {
        if let Some(end) = self
            .end
            .filter(|_| self.ends_at().is_some_and(|at| at < total))
        {
            let open = self.body.get("model").is_some_and(|m| m == "open");
            let mut stages = self
                .body
                .get("stages")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_else(|| vec![json!({ "users": 1 })]);
            let hold = end.saturating_sub(stages_length(&stages));
            if hold > 0
                && let Some(last) = stages.last_mut()
            {
                last["hold"] = json!(seconds(hold + length(&last["hold"])));
            }
            // A schedule that already ends without users or arrivals needs no closing stage.
            let ended = stages.last().is_some_and(|last| {
                if open {
                    last.get("rampTo").unwrap_or(&last["rate"]) == &json!(0)
                } else {
                    last["users"] == json!(0)
                }
            });
            if !ended {
                stages.push(if open {
                    json!({ "rate": 0 })
                } else {
                    json!({ "users": 0 })
                });
            }
            self.body.insert("stages".into(), Value::Array(stages));
        }
        if self.delay > 0 {
            let idle = if self.body.get("model") == Some(&json!("open")) {
                json!({"rate": 0, "hold": seconds(self.delay)})
            } else {
                json!({"users": 0, "hold": seconds(self.delay)})
            };
            let stages = self
                .body
                .entry("stages")
                .or_insert_with(|| json!([{"users": 1}]));
            stages
                .as_array_mut()
                .expect("converted stages")
                .insert(0, idle);
        }
        // `flow`, `name`, `model`, `stages` first, then the rest as it was gathered.
        let mut ordered = Map::new();
        for key in ["flow", "name", "model", "stages"] {
            if let Some(value) = self.body.shift_remove(key) {
                ordered.insert(key.into(), value);
            }
        }
        ordered.extend(self.body);
        Value::Object(ordered)
    }
}

/// The test's duration: until its last entry is done (one after the other in a sequence).
/// Entries that do not say when they end (loops only, or forever) get an hour.
fn test_duration(entries: &[Entry], sequence: bool) -> u64 {
    let known: Vec<u64> = entries.iter().filter_map(Entry::ends_at).collect();
    let open_ended = known.len() < entries.len();
    match (sequence, open_ended) {
        (true, false) => known.iter().sum(),
        (true, true) => known.iter().sum::<u64>() + 3600,
        (false, false) => known.into_iter().max().unwrap_or(3600),
        (false, true) => known.into_iter().max().unwrap_or(0).max(3600),
    }
}

impl Converter<'_> {
    /// One flow entry from the settings of a thread group or a BreakTest JMX scenario workload.
    fn workload(&mut self, settings: &Element, flow: &str, notes: &mut Vec<String>) -> Entry {
        let mut workload = Map::new();
        workload.insert("flow".into(), json!(flow));
        let open = settings.class == "OpenModelThreadGroup"
            || settings
                .text("ThreadGroup.model")
                .trim()
                .eq_ignore_ascii_case("open");
        let scheduler = settings.flag("ThreadGroup.scheduler", false)
            || settings.prop("ThreadGroup.scheduler").is_none();
        // The start delay counts only with the scheduler on, as in JMeter.
        let delay = if scheduler {
            number(settings.text("ThreadGroup.delay"), &mut Vec::new(), "").unwrap_or(0)
        } else {
            0
        };
        if open {
            match open_stages(settings.text("OpenModelThreadGroup.schedule"), notes) {
                Some((stages, random)) => {
                    let end = stages_length(&stages);
                    workload.insert("model".into(), json!("open"));
                    workload.insert("stages".into(), json!(stages));
                    if random {
                        workload.insert("arrivals".into(), json!("random"));
                    }
                    if let Some(max) = number(
                        settings.text("OpenModelThreadGroup.max_threads"),
                        notes,
                        "the most users",
                    )
                    .filter(|m| *m > 0)
                    {
                        workload.insert("maxUsers".into(), json!(max));
                    }
                    self.workload_common(settings, flow, &mut workload, notes);
                    return Entry {
                        body: workload,
                        delay,
                        end: Some(end),
                    };
                }
                None => notes.push(
                    "the open model schedule is not converted; a closed flow is written".into(),
                ),
            }
        }
        if settings
            .text("ThreadGroup.closed_mode")
            .trim()
            .eq_ignore_ascii_case("custom")
        {
            let stages = closed_stages(settings.text("ThreadGroup.closed_schedule"), notes);
            if !stages.is_empty() {
                // Users keep iterating until the schedule ends.
                let end = stages_length(&stages);
                workload.insert("stages".into(), json!(stages));
                self.workload_common(settings, flow, &mut workload, notes);
                return Entry {
                    body: workload,
                    delay,
                    end: Some(end),
                };
            }
        }
        let users = number(
            settings.text("ThreadGroup.num_threads"),
            notes,
            "the number of users",
        )
        .unwrap_or(1)
        .max(1);
        let mut ramp =
            number(settings.text("ThreadGroup.ramp_time"), notes, "the ramp-up").filter(|r| *r > 0);
        let duration = if scheduler {
            number(settings.text("ThreadGroup.duration"), notes, "the duration").filter(|d| *d > 0)
        } else {
            None
        };
        if let (Some(r), Some(d)) = (ramp, duration)
            && r > d
        {
            ramp = None;
            notes.push("the ramp-up is longer than the duration and was left out".into());
        }
        // One user at once is what a flow entry does without stages.
        if users > 1 || ramp.is_some() {
            let mut stage = Map::new();
            stage.insert("users".into(), json!(users));
            if let Some(ramp) = ramp {
                stage.insert("ramp".into(), json!(seconds(ramp)));
            }
            workload.insert("stages".into(), json!([stage]));
        }
        let controller = settings.element("ThreadGroup.main_controller");
        let loops = controller
            .map(|c| c.text("LoopController.loops").trim().to_owned())
            .unwrap_or_default();
        let forever = controller.is_some_and(|c| c.flag("LoopController.continue_forever", false))
            || loops == "-1";
        match (forever, duration) {
            (true, Some(_)) => {}
            (true, None) => notes.push("the thread group runs forever; it runs until the test's `duration`, written as 1h unless another thread group needs longer".into()),
            (false, _) => {
                if let Some((name, _)) = property(&loops) {
                    notes.push(format!("the loop count came from the property `{name}`; its default is written"));
                }
                workload.insert("loops".into(), json!(number(&loops, notes, "the loop count").unwrap_or(1).max(1)));
            }
        }
        match flow::shaped(
            settings.text("ThreadGroup.pacingMode"),
            settings.text("ThreadGroup.fixedPacing"),
            settings.text("ThreadGroup.pacingMin"),
            settings.text("ThreadGroup.pacingMax"),
        ) {
            // A fixed pacing is the bare duration; a range names its distribution unless it
            // is the default, random.
            Ok(Some(pacing)) => {
                let pacing = match (pacing.get("random"), pacing.get("gaussian")) {
                    (Some(range), _) => json!({ "min": range["min"], "max": range["max"] }),
                    (_, Some(range)) => {
                        json!({ "min": range["min"], "max": range["max"], "distribution": "gaussian" })
                    }
                    _ => pacing,
                };
                workload.insert("pacing".into(), pacing);
            }
            Ok(None) => {}
            Err(problem) => notes.push(format!("pacing: {problem}")),
        }
        self.workload_common(settings, flow, &mut workload, notes);
        Entry {
            body: workload,
            delay,
            end: duration,
        }
    }

    /// The thread group’s error policy and closed-model user lifecycle.
    fn workload_common(
        &mut self,
        settings: &Element,
        flow: &str,
        workload: &mut Map<String, Value>,
        notes: &mut Vec<String>,
    ) {
        // `onError` belongs to the flow: `continue` goes on, `stop` ends the iteration,
        // `stopUser` the user and `stopTest` the test.
        let on_error = match settings.text("ThreadGroup.on_sample_error").trim() {
            "" | "continue" => "continue",
            "startnextloop" => "stop",
            "stopthread" => "stopUser",
            "stoptest" => "stopTest",
            "stoptestnow" => {
                notes.push("stop the test now on a sampler error: `onError: \"stopTest\"` ends the test, and requests still in flight are cut as at the end of a test; JMeter's Stop Test Now interrupts them at once".into());
                "stopTest"
            }
            other => {
                notes.push(format!("unknown error action `{other}`"));
                "continue"
            }
        };
        if self
            .flow_on_error
            .insert(flow.to_owned(), on_error)
            .is_some_and(|before| before != on_error)
        {
            notes.push(format!("the flow `{flow}` is used with different error actions; `onError: {on_error}` is written on the flow"));
        }
        if workload.get("model") != Some(&json!("open"))
            && settings.flag("ThreadGroup.same_user_on_next_iteration", true)
        {
            workload.insert("newUserEachIteration".into(), json!(false));
        }
    }

    /// Tests: the BreakTest JMX scenarios when the plan has them, otherwise one with every
    /// thread group; `sequence` is "Run Thread Groups consecutively" of a classic plan.
    pub(super) fn tests(
        &mut self,
        tests: &[&Element],
        flows: &[(&Element, String)],
        disabled_groups: &[&Element],
        sequence: bool,
    ) -> Value {
        let mut out = Map::new();
        if tests.is_empty() {
            let mut entries = Vec::new();
            let mut all_notes = Vec::new();
            for (group, flow) in flows {
                let mut notes = Vec::new();
                let mut entry = self.workload(group, flow, &mut notes);
                // Results are kept per name; same-named thread groups need their own.
                if flows
                    .iter()
                    .filter(|(other, _)| other.name == group.name)
                    .count()
                    > 1
                {
                    entry.body.insert("name".into(), json!(flow));
                }
                entries.push(entry);
                all_notes.push(notes);
            }
            let total = test_duration(&entries, sequence);
            for ((group, _), notes) in flows.iter().zip(all_notes) {
                self.record(
                    group,
                    if notes.is_empty() {
                        Outcome::Converted
                    } else {
                        Outcome::Review(notes.join("; "))
                    },
                );
            }
            if !entries.is_empty() {
                let mut body = Map::new();
                body.insert(
                    "duration".into(),
                    json!(bt_plan::duration::format(std::time::Duration::from_secs(
                        total
                    ))),
                );
                if sequence {
                    body.insert("order".into(), json!("sequence"));
                }
                // In a sequence each entry ends when its own schedule does.
                body.insert(
                    "flows".into(),
                    Value::Array(
                        entries
                            .into_iter()
                            .map(|entry| entry.finish(if sequence { u64::MAX } else { total }))
                            .collect(),
                    ),
                );
                out.insert("load".into(), Value::Object(body));
            }
            return Value::Object(out);
        }
        for test in tests {
            let mut notes = Vec::new();
            let mut entries: Vec<Entry> = Vec::new();
            for settings in test.elements("Scenario.workloads") {
                let id = settings.text("ScenarioWorkload.thread_group_id");
                let matches_id = |group: &Element| {
                    !id.is_empty() && group.text("BreakTest.threadGroup.id") == id
                };
                let flow = flows
                    .iter()
                    .find(|(group, _)| matches_id(group))
                    .or_else(|| flows.iter().find(|(group, _)| group.name == settings.name));
                match flow {
                    Some((_, flow)) => {
                        let mut entry = self.workload(settings, flow, &mut notes);
                        // Results are kept per name: a flow used twice needs a name each time.
                        let uses = entries
                            .iter()
                            .filter(|w| w.body["flow"] == json!(flow))
                            .count();
                        if uses > 0 {
                            entry
                                .body
                                .insert("name".into(), json!(format!("{flow}_{}", uses + 1)));
                        }
                        entries.push(entry);
                    }
                    None => {
                        let state = if disabled_groups
                            .iter()
                            .any(|group| matches_id(group) || group.name == settings.name)
                        {
                            "disabled"
                        } else {
                            "missing"
                        };
                        notes.push(format!(
                            "skipped workload `{}` because its thread group is {state} in the current plan",
                            settings.name
                        ));
                    }
                }
            }
            let sequence = test.flag("Scenario.run_consecutively", false);
            if !test.enabled {
                notes.push("the scenario was disabled; a plan has no disabled tests, it runs when `--test` names it".into());
            }
            if entries.is_empty() {
                notes.push(
                    "the test has no workload that could be converted and was left out".into(),
                );
            } else {
                let total = test_duration(&entries, sequence);
                let mut body = Map::new();
                body.insert(
                    "duration".into(),
                    json!(bt_plan::duration::format(std::time::Duration::from_secs(
                        total
                    ))),
                );
                if sequence {
                    body.insert("order".into(), json!("sequence"));
                }
                body.insert(
                    "flows".into(),
                    Value::Array(
                        entries
                            .into_iter()
                            .map(|entry| entry.finish(if sequence { u64::MAX } else { total }))
                            .collect(),
                    ),
                );
                out.insert(unique(slug(&test.name), &out), Value::Object(body));
            }
            self.record(
                test,
                if notes.is_empty() {
                    Outcome::Converted
                } else {
                    Outcome::Review(notes.join("; "))
                },
            );
        }
        // With BreakTest tests the thread groups carry no settings of their own.
        for (group, _) in flows {
            self.record(group, Outcome::Converted);
        }
        Value::Object(out)
    }
}

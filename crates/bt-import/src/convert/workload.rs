//! Thread group settings and BreakTest scenarios as plan scenarios.

use super::*;

/// A whole number that may be written as `${__P(name,default)}`: the default is used.
fn number(raw: &str, notes: &mut Vec<String>, what: &str) -> Option<u64> {
    let raw = raw.trim();
    if let Ok(n) = raw.parse::<u64>() {
        return Some(n);
    }
    let property = regex::Regex::new(r"^\$\{__(?:P|property)\(\s*([^,)]+)\s*,\s*(\d+)\s*\)\}$").expect("pattern");
    if let Some(found) = property.captures(raw) {
        notes.push(format!("{what} came from the property `{}`; its default {} is written (run-time parameters: WP3)", &found[1], &found[2]));
        return found[2].parse().ok();
    }
    if !raw.is_empty() {
        notes.push(format!("{what} `{raw}` is not a number"));
    }
    None
}

impl Converter<'_> {
    /// One workload from the settings of a thread group or a BreakTest scenario workload.
    fn workload(&mut self, settings: &Element, flow: &str, notes: &mut Vec<String>) -> Value {
        let mut workload = Map::new();
        workload.insert("flow".into(), json!(flow));
        if settings.text("ThreadGroup.model").trim().eq_ignore_ascii_case("open") {
            notes.push("the open model is not converted yet (WP3); a closed workload is written".into());
        }
        workload.insert("users".into(), json!(number(settings.text("ThreadGroup.num_threads"), notes, "the number of users").unwrap_or(1).max(1)));
        if let Some(ramp) = number(settings.text("ThreadGroup.ramp_time"), notes, "the ramp-up").filter(|r| *r > 0) {
            workload.insert("rampUp".into(), json!(format!("{ramp}s")));
        }
        let duration = if settings.flag("ThreadGroup.scheduler", false) || settings.prop("ThreadGroup.scheduler").is_none() { number(settings.text("ThreadGroup.duration"), notes, "the duration").filter(|d| *d > 0) } else { None };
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
        if number(settings.text("ThreadGroup.delay"), &mut Vec::new(), "").is_some_and(|d| d > 0) {
            notes.push("the start delay is not converted yet (WP3)".into());
        }
        Value::Object(workload)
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
                    Some((_, flow)) => workloads.push(self.workload(settings, flow, &mut notes)),
                    None => notes.push(format!("the workload `{}` refers to a thread group that is missing or disabled", settings.name)),
                }
            }
            let mut body = Map::new();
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

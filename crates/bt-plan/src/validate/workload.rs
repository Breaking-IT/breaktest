//! Checks on scenarios and workloads.

use super::*;

impl Checker<'_> {
    pub(super) fn scenarios(&mut self) {
        let plan = self.plan;
        if plan.scenarios.is_empty() {
            self.warning(0, &[], "no-scenarios", "the plan has no scenarios, so there is no load to run; flows can still be validated");
            return;
        }
        let enabled: Vec<&String> = plan.scenarios.iter().filter(|(_, s)| s.enabled).map(|(id, _)| id).collect();
        if enabled.len() > 1 {
            let names = enabled.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
            self.warning(0, &at(&[], &["scenarios", enabled[1]]), "several-enabled-scenarios", format!("{names} are all enabled; a run then needs `--scenario`. Set `enabled: false` on the others"));
        }
        let has_default_profile = plan.profiles.values().any(|p| p.default) || plan.profiles.len() == 1;
        for (id, scenario) in &plan.scenarios {
            let base = at(&[], &["scenarios", id, "workloads"]);
            if scenario.workloads.is_empty() {
                self.error(0, &base, "empty-scenario", format!("scenario `{id}` has no workloads"));
            }
            if scenario.order == Some(Order::Sequence) && scenario.workloads.len() == 1 {
                self.warning(0, &at(&[], &["scenarios", id, "order"]), "sequence-single", format!("scenario `{id}` has one workload, so `order: sequence` changes nothing"));
            }
            let mut names = BTreeSet::new();
            for (i, w) in scenario.workloads.iter().enumerate() {
                let here = at(&base, &[&i.to_string()]);
                match plan.flows.get(&w.flow) {
                    Some(_) => {}
                    None => {
                        let known = plan.flows.keys().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ");
                        self.error(0, &at(&here, &["flow"]), "unknown-flow", format!("flow `{}` does not exist; defined: {known}", w.flow));
                    }
                }
                let name = w.name.clone().unwrap_or_else(|| plan.flows.get(&w.flow).and_then(|f| f.name.clone()).unwrap_or_else(|| w.flow.clone()));
                if !names.insert(name.clone()) {
                    self.error(0, &here, "duplicate-workload-name", format!("two workloads in scenario `{id}` are called `{name}`; give one a `name` so their results stay apart"));
                }
                match &w.profile {
                    Some(profile) if profile.contains("${") => self.text(0, &at(&here, &["profile"]), profile),
                    Some(profile) if !plan.profiles.contains_key(profile) => {
                        let known = plan.profiles.keys().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ");
                        self.error(0, &at(&here, &["profile"]), "unknown-profile", format!("profile `{profile}` does not exist; defined: {known}"));
                    }
                    Some(_) => {}
                    None if !plan.profiles.is_empty() && !has_default_profile => {
                        self.error(0, &here, "no-default-profile", "this workload names no profile and no profile is marked `default: true`");
                    }
                    None => {}
                }
                self.workload(&here, w);
            }
        }
    }

    pub(super) fn workload(&mut self, here: &[String], w: &Workload) {
        let open_stages = w.stages.as_ref().is_some_and(|stages| stages.iter().any(Stage::is_open));
        let model = w.model.unwrap_or(if w.rate.is_some() || open_stages { WorkloadModel::Open } else { WorkloadModel::Closed });
        if let Some(stages) = &w.stages {
            self.stages(here, model, stages);
        }
        let staged = w.stages.is_some();
        match (&w.max_rate, w.rate_scope) {
            (Some(rate), _) => {
                if let Err(message) = parse_rate(rate) {
                    self.error(0, &at(here, &["maxRate"]), "rate", message);
                }
            }
            (None, Some(_)) => self.error(0, &at(here, &["rateScope"]), "workload", "`rateScope` needs `maxRate`"),
            (None, None) => {}
        }
        if let Some(pacing) = &w.pacing {
            self.delay(0, &at(here, &["pacing"]), pacing);
        }
        match model {
            WorkloadModel::Closed => {
                match w.users {
                    None if staged => {}
                    None => self.error(0, here, "workload", "a closed workload needs `users`; for arrivals at a rate, give `rate`"),
                    Some(0) => self.error(0, &at(here, &["users"]), "out-of-range", "`users` must be at least 1"),
                    Some(_) => {}
                }
                if staged {
                    for (key, set) in [("users", w.users.is_some()), ("rampUp", w.ramp_up.is_some()), ("duration", w.duration.is_some())] {
                        if set {
                            self.error(0, &at(here, &[key]), "workload", format!("`stages` replace `{key}`; remove it and describe the load in `stages`"));
                        }
                    }
                }
                if w.duration.is_none() && w.iterations.is_none() && !staged {
                    self.error(0, here, "workload", "give `duration`, `iterations` or both, otherwise the workload never ends");
                }
                for (key, set) in [("rate", w.rate.is_some()), ("arrivals", w.arrivals.is_some()), ("maxUsers", w.max_users.is_some())] {
                    if set {
                        self.error(0, &at(here, &[key]), "workload", format!("`{key}` belongs to the open model; remove it or set `model: open`"));
                    }
                }
                if let (Some(ramp), Some(duration)) = (w.ramp_up, w.duration)
                    && ramp > duration {
                        self.error(0, &at(here, &["rampUp"]), "out-of-range", "`rampUp` is longer than `duration`, so not all users would start");
                    }
            }
            WorkloadModel::Open => {
                match &w.rate {
                    None if staged => {}
                    None => self.error(0, here, "workload", "an open workload needs `rate`, for example `rate: 6/min`"),
                    Some(rate) => {
                        if let Err(message) = parse_rate(rate) {
                            self.error(0, &at(here, &["rate"]), "rate", message);
                        }
                    }
                }
                if staged {
                    for (key, set) in [("rate", w.rate.is_some()), ("duration", w.duration.is_some())] {
                        if set {
                            self.error(0, &at(here, &[key]), "workload", format!("`stages` replace `{key}`; remove it and describe the load in `stages`"));
                        }
                    }
                } else if w.duration.is_none() {
                    self.error(0, here, "workload", "an open workload needs `duration`");
                }
                for (key, set) in [("users", w.users.is_some()), ("iterations", w.iterations.is_some()), ("pacing", w.pacing.is_some()), ("rampUp", w.ramp_up.is_some())] {
                    if set {
                        self.error(0, &at(here, &[key]), "workload", format!("`{key}` belongs to the closed model; remove it, or remove `rate` and `model: open`"));
                    }
                }
            }
        }
    }

    /// Each stage is one kind; closed and open kinds are not mixed; the schedule starts users.
    fn stages(&mut self, here: &[String], model: WorkloadModel, stages: &[Stage]) {
        let base = at(here, &["stages"]);
        if stages.is_empty() {
            self.error(0, &base, "stages", "`stages` is empty; give at least one, for example `{ rampTo: 10, over: 1m }`");
            return;
        }
        let (mut peak_users, mut rate, mut arrivals, mut broken) = (0u32, 0.0f64, 0.0f64, false);
        for (i, stage) in stages.iter().enumerate() {
            let here = at(&base, &[&i.to_string()]);
            let kinds: Vec<&str> = [("rampTo", stage.ramp_to.is_some()), ("hold", stage.hold.is_some()), ("rate", stage.rate.is_some()), ("rampRate", stage.ramp_rate.is_some())].into_iter().filter(|(_, set)| *set).map(|(k, _)| k).collect();
            match kinds.as_slice() {
                [_] => {}
                [] => {
                    broken = true;
                    self.error(0, &here, "stages", "a stage needs one of `rampTo`, `hold`, `rate` or `rampRate`");
                    continue;
                }
                many => {
                    broken = true;
                    let names = many.iter().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ");
                    self.error(0, &here, "stages", format!("a stage does one thing; this one has {names}. Split it into one stage each"));
                    continue;
                }
            }
            if stage.over.is_some() && stage.ramp_to.is_none() && stage.ramp_rate.is_none() {
                self.error(0, &at(&here, &["over"]), "stages", "`over` belongs to `rampTo` or `rampRate`");
            }
            if stage.for_.is_some() && stage.rate.is_none() {
                self.error(0, &at(&here, &["for"]), "stages", "`for` belongs to `rate`; to keep the current load use `hold`");
            }
            let over = stage.over.map(|d| d.0.as_secs_f64()).unwrap_or(0.0);
            if let Some(to) = stage.ramp_to {
                if model == WorkloadModel::Open {
                    self.error(0, &at(&here, &["rampTo"]), "stages", "`rampTo` sets a number of users, which belongs to the closed model; in the open model use `rate` or `rampRate`");
                }
                peak_users = peak_users.max(to);
            }
            for (key, text, ramp) in [("rate", &stage.rate, false), ("rampRate", &stage.ramp_rate, true)] {
                let Some(text) = text else { continue };
                if model == WorkloadModel::Closed {
                    self.error(0, &at(&here, &[key]), "stages", format!("`{key}` belongs to the open model; remove `model: closed`, or use `rampTo` and `hold`"));
                }
                match stage_rate(text) {
                    Ok(value) => {
                        if ramp {
                            arrivals += (rate + value) / 2.0 * over;
                        } else {
                            match stage.for_ {
                                Some(length) => arrivals += value * length.0.as_secs_f64(),
                                None => self.error(0, &here, "stages", "a `rate` stage needs `for`, for example `{ rate: 10/s, for: 5m }`"),
                            }
                        }
                        rate = value;
                    }
                    Err(message) => self.error(0, &at(&here, &[key]), "rate", message),
                }
            }
            if let Some(hold) = stage.hold {
                arrivals += rate * hold.0.as_secs_f64();
            }
        }
        match model {
            _ if broken => {}
            WorkloadModel::Closed if peak_users == 0 => self.error(0, &base, "stages", "these stages never start a user; add a `rampTo` above 0"),
            WorkloadModel::Open if arrivals <= 0.0 => self.error(0, &base, "stages", "these stages never bring an arrival; add a `rate` or `rampRate` above 0"),
            _ => {}
        }
    }

    pub(super) fn throttle(&mut self, file: usize, here: &[String], throttle: &Throttle) {
        let path = match throttle { Throttle::Rate(_) => here.to_vec(), Throttle::Full(_) => at(here, &["rate"]) };
        if let Err(message) = parse_rate(throttle.rate()) {
            self.error(file, &path, "rate", message);
        }
    }
}

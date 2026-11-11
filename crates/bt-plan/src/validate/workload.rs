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
        let model = w.model.unwrap_or(if w.rate.is_some() { WorkloadModel::Open } else { WorkloadModel::Closed });
        if let Some(pacing) = &w.pacing {
            self.delay(0, &at(here, &["pacing"]), pacing);
        }
        match model {
            WorkloadModel::Closed => {
                match w.users {
                    None => self.error(0, here, "workload", "a closed workload needs `users`; for arrivals at a rate, give `rate`"),
                    Some(0) => self.error(0, &at(here, &["users"]), "out-of-range", "`users` must be at least 1"),
                    Some(_) => {}
                }
                if w.duration.is_none() && w.iterations.is_none() {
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
                    None => self.error(0, here, "workload", "an open workload needs `rate`, for example `rate: 6/min`"),
                    Some(rate) => {
                        if let Err(message) = parse_rate(rate) {
                            self.error(0, &at(here, &["rate"]), "rate", message);
                        }
                    }
                }
                if w.duration.is_none() {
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
}

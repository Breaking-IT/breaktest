//! Checks on tests and their flow entries.

use super::*;

impl Checker<'_> {
    pub(super) fn tests(&mut self) {
        let plan = self.plan;
        for (id, test) in &plan.tests {
            let here = at(&[], &["tests", id]);
            let base = at(&here, &["flows"]);
            for (i, rule) in test.thresholds.iter().enumerate() {
                let path = at(&here, &["thresholds", &i.to_string()]);
                if (rule.scope == ThresholdScope::Test)
                    != (rule.metric == ThresholdMetric::DroppedArrivals)
                    || (rule.scope == ThresholdScope::Test
                        && (rule.name.is_some()
                            || rule.transaction.is_some()
                            || rule.aggregation.is_some()
                            || !rule.tags.is_empty()))
                {
                    self.error(0, &path, "invalid-threshold", "use test scope only for droppedArrivals, without name, transaction, aggregation or tags");
                }
                if !rule.tags.is_empty()
                    && (rule.aggregation == Some(ThresholdAggregation::Individual))
                {
                    self.error(
                        0,
                        &path,
                        "invalid-threshold",
                        "tags require combined aggregation",
                    );
                }
                let mut invalid_tag = |message: String| {
                    self.error(0, &at(&path, &["tags"]), "invalid-threshold", message);
                };
                if rule.tags.len() > bt_ingest::MAX_SET_WIDTH {
                    invalid_tag(format!("select at most {} tags", bt_ingest::MAX_SET_WIDTH));
                } else {
                    for (key, value) in &rule.tags {
                        if !bt_ingest::valid_tag_key(key) {
                            invalid_tag(format!("invalid or reserved tag key {key:?}"));
                        } else if value.len() > bt_ingest::MAX_VALUE_BYTES {
                            invalid_tag(format!(
                                "tag {key:?} exceeds {} UTF-8 bytes",
                                bt_ingest::MAX_VALUE_BYTES
                            ));
                        }
                    }
                }
                if !rule.limit.is_finite()
                    || rule.limit < 0.0
                    || (rule.metric == ThresholdMetric::ErrorPct && rule.limit > 100.0)
                {
                    self.error(0, &path, "invalid-threshold", "threshold limits must be finite and nonnegative; errorPct must be between 0 and 100");
                }
                if let Some(parent) = &rule.transaction
                    && (parent.trim().is_empty()
                        || rule.name.is_none()
                        || rule.scope != ThresholdScope::Request)
                {
                    self.error(
                        0,
                        &path,
                        "invalid-threshold",
                        "transaction requires an exact request name and enclosing transaction name",
                    );
                }
                if rule.aggregation == Some(ThresholdAggregation::Individual) && rule.name.is_some()
                {
                    self.error(
                        0,
                        &path,
                        "invalid-threshold",
                        "individual aggregation applies to every name; omit name",
                    );
                }
                if rule
                    .name
                    .as_ref()
                    .is_some_and(|name| name.trim().is_empty())
                {
                    self.error(
                        0,
                        &path,
                        "invalid-threshold",
                        "omit name to select all samples or enter an exact name",
                    );
                }
            }
            self.folder(&at(&here, &["folder"]), test.folder.as_deref());
            if test.max_users == Some(0) {
                self.error(
                    0,
                    &at(&here, &["maxUsers"]),
                    "out-of-range",
                    "`maxUsers` must be at least 1",
                );
            }
            if test.duration.0.is_zero() {
                self.error(
                    0,
                    &at(&here, &["duration"]),
                    "out-of-range",
                    "`duration` must be more than 0s: it is when the test stops",
                );
            }
            if test
                .threshold_warmup
                .is_some_and(|warmup| warmup >= test.duration && !test.duration.0.is_zero())
            {
                self.error(
                    0,
                    &at(&here, &["thresholdWarmup"]),
                    "out-of-range",
                    "`thresholdWarmup` must be shorter than `duration`: no sample would be left for the thresholds",
                );
            }
            match &test.profile {
                Some(profile) if !plan.profiles.contains_key(profile) => {
                    let known = plan
                        .profiles
                        .keys()
                        .map(|k| format!("`{k}`"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.error(
                        0,
                        &at(&here, &["profile"]),
                        "unknown-profile",
                        format!("profile `{profile}` does not exist; defined: {known}"),
                    );
                }
                Some(_) => {}
                None if !plan.profiles.is_empty() && plan.default_profile().is_none() => {
                    self.error(
                        0,
                        &here,
                        "no-default-profile",
                        "this test names no `profile` and no profile is marked `default: true`",
                    );
                }
                None => {}
            }
            if test.flows.is_empty() {
                self.error(0, &base, "empty-test", format!("test `{id}` has no flows"));
            }
            if test.order == Some(Order::Sequence) && test.flows.len() == 1 {
                self.warning(
                    0,
                    &at(&here, &["order"]),
                    "sequence-single",
                    format!("test `{id}` has one flow, so `order: sequence` changes nothing"),
                );
            }
            let mut names = BTreeSet::new();
            for (i, w) in test.flows.iter().enumerate() {
                let here = at(&base, &[&i.to_string()]);
                if !plan.flows.contains_key(&w.flow) {
                    let known = plan
                        .flows
                        .keys()
                        .map(|k| format!("`{k}`"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.error(
                        0,
                        &at(&here, &["flow"]),
                        "unknown-flow",
                        format!("flow `{}` does not exist; defined: {known}", w.flow),
                    );
                }
                if let Some(profile) = &w.profile
                    && !plan.profiles.contains_key(profile)
                {
                    let known = plan
                        .profiles
                        .keys()
                        .map(|k| format!("`{k}`"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.error(
                        0,
                        &at(&here, &["profile"]),
                        "unknown-profile",
                        format!("profile `{profile}` does not exist; defined: {known}"),
                    );
                }
                let name = w.name.clone().unwrap_or_else(|| {
                    plan.flows
                        .get(&w.flow)
                        .and_then(|f| f.name.clone())
                        .unwrap_or_else(|| w.flow.clone())
                });
                if !names.insert(name.clone()) {
                    self.error(0, &here, "duplicate-workload-name", format!("two flows in test `{id}` are called `{name}`; give one a `name` so their results stay apart"));
                }
                self.workload(&here, w, test.duration.0);
                // In a sequence the next entry waits for this one, so this one has to end.
                if test.order == Some(Order::Sequence)
                    && i + 1 < test.flows.len()
                    && !ends_on_its_own(w)
                {
                    let how = if w.is_open() {
                        "end its `stages` on a rate of 0, for example with a last stage `{ rate: 0 }`"
                    } else {
                        "give it `loops`, a `duration`, or a last stage with `users: 0`"
                    };
                    self.error(0, &here, "sequence-never-ends", format!("with `order: sequence` the next flow starts when this one has finished, and `{name}` only ends when the test stops; set `maxIterations` or {how}"));
                }
            }
        }
    }

    pub(super) fn workload(
        &mut self,
        here: &[String],
        w: &Workload,
        test_duration: std::time::Duration,
    ) {
        let stages = at(here, &["stages"]);
        // The last stage holds until the test ends, whatever its `hold` says.
        if let Some(last) = w.stages.last()
            && last.hold.is_some()
        {
            self.warning(0, &at(&stages, &[&(w.stages.len() - 1).to_string(), "hold"]), "last-stage-hold", "the last stage holds until the test's `duration` ends; this `hold` changes nothing");
        }
        let before_last: std::time::Duration =
            w.stages.iter().rev().skip(1).map(Stage::length).sum();
        if !test_duration.is_zero() && w.stages.len() > 1 && before_last >= test_duration {
            self.warning(0, &stages, "stages-beyond-duration", format!("the stages before the last take {}, and the test stops after {}; the last stage is never reached", crate::duration::format(before_last), crate::duration::format(test_duration)));
        }
        if w.max_iterations == Some(0) {
            self.error(
                0,
                &at(here, &["maxIterations"]),
                "out-of-range",
                "`maxIterations` must be at least 1",
            );
        }
        if w.max_users == Some(0) {
            self.error(
                0,
                &at(here, &["maxUsers"]),
                "out-of-range",
                "`maxUsers` must be at least 1",
            );
        }
        if w.is_open() {
            for (key, set) in [
                ("loops", w.loops.is_some()),
                ("duration", w.duration.is_some()),
                ("pacing", w.pacing.is_some()),
            ] {
                if set {
                    self.error(0, &at(here, &[key]), "workload", format!("`{key}` belongs to the closed model: an open flow's users each run the flow once; remove it, or remove `model: open`"));
                }
            }
            if w.stages.is_empty() {
                self.error(0, here, "stages", "an open flow needs `stages`, for example `stages: [{ rate: 2, ramp: \"5m\" }]` for two new users a second");
                return;
            }
            let (mut rate, mut arrivals, mut broken) = (0.0f64, 0.0f64, false);
            let mut elapsed = std::time::Duration::ZERO;
            for (i, stage) in w.stages.iter().enumerate() {
                let here = at(&stages, &[&i.to_string()]);
                if stage.users.is_some() {
                    broken = true;
                    self.error(0, &at(&here, &["users"]), "stages", "`users` belongs to the closed model; an open stage has `rate`, `rampTo` and `ramp`");
                }
                if stage.rate.is_none() && stage.ramp_to.is_none() {
                    if stage.users.is_none() {
                        broken = true;
                        self.error(
                            0,
                            &here,
                            "stages",
                            "an open stage needs `rate`, `rampTo` or both, in new users per second",
                        );
                    }
                    continue;
                }
                let mut value = |checker: &mut Self,
                                 key: &str,
                                 given: &Option<Rate>,
                                 otherwise: f64| match given {
                    None => otherwise,
                    Some(given) => match given.per_second() {
                        Ok(value) => value,
                        Err(message) => {
                            broken = true;
                            checker.error(0, &at(&here, &[key]), "rate", message);
                            otherwise
                        }
                    },
                };
                let from = value(self, "rate", &stage.rate, rate);
                let to = value(self, "rampTo", &stage.ramp_to, from);
                let ramp = stage.ramp.map(|d| d.0.as_secs_f64()).unwrap_or(0.0);
                let last = i + 1 == w.stages.len();
                let hold = if last {
                    test_duration
                        .saturating_sub(elapsed + stage.ramp.map(|d| d.0).unwrap_or_default())
                        .as_secs_f64()
                } else {
                    stage.hold.map(|d| d.0.as_secs_f64()).unwrap_or(0.0)
                };
                arrivals += (from + to) / 2.0 * ramp + to * hold;
                rate = to;
                elapsed += stage.length();
            }
            if !broken && arrivals <= 0.0 {
                self.error(
                    0,
                    &stages,
                    "stages",
                    "these stages never bring a user; give a `rate` or `rampTo` above 0",
                );
            }
        } else {
            if w.arrivals.is_some() {
                self.error(
                    0,
                    &at(here, &["arrivals"]),
                    "workload",
                    "`arrivals` belongs to the open model; remove it or set `model: open`",
                );
            }
            if w.loops == Some(0) {
                self.error(
                    0,
                    &at(here, &["loops"]),
                    "out-of-range",
                    "`loops` must be at least 1; leave it out for no limit",
                );
            }
            if w.duration.is_some_and(|d| d.0.is_zero()) {
                self.error(
                    0,
                    &at(here, &["duration"]),
                    "out-of-range",
                    "`duration` must be more than 0s; leave it out for no limit",
                );
            }
            if let Some(pacing) = &w.pacing {
                self.pacing(&at(here, &["pacing"]), pacing);
            }
            let mut broken = false;
            for (i, stage) in w.stages.iter().enumerate() {
                let here = at(&stages, &[&i.to_string()]);
                for (key, set) in [
                    ("rate", stage.rate.is_some()),
                    ("rampTo", stage.ramp_to.is_some()),
                ] {
                    if set {
                        broken = true;
                        self.error(0, &at(&here, &[key]), "stages", format!("`{key}` belongs to the open model; a closed stage has `users`, `ramp` and `hold`. For arrivals at a rate set `model: open`"));
                    }
                }
                if stage.users.is_none() && stage.rate.is_none() && stage.ramp_to.is_none() {
                    broken = true;
                    self.error(0, &here, "stages", "a stage needs `users`: the number of users to reach, for example `{ users: 10, ramp: \"1m\" }`");
                }
            }
            if !broken && !w.stages.is_empty() && w.stages.iter().all(|s| s.users == Some(0)) {
                self.error(
                    0,
                    &stages,
                    "stages",
                    "these stages never start a user; give `users` above 0",
                );
            }
        }
    }

    /// A flow of the plan that names no `profile` needs a default one for its validation runs.
    pub(super) fn flow_profiles(&mut self) {
        let plan = self.plan;
        if plan.profiles.is_empty() || plan.default_profile().is_some() {
            return;
        }
        for (id, flow) in &plan.flows {
            if flow.profile.is_none() {
                self.error(0, &at(&[], &["flows", id]), "no-default-profile", format!("flow `{id}` names no `profile` and no profile is marked `default: true`, so a validation run has no profile for it; mark one profile `default: true`, or give the flow a `profile`"));
            }
        }
    }

    fn pacing(&mut self, here: &[String], pacing: &Pacing) {
        let Pacing::Spec(spec) = pacing else { return };
        let distribution = spec.distribution.unwrap_or(if spec.max.is_some() {
            Distribution::Random
        } else {
            Distribution::Fixed
        });
        match (distribution, spec.max) {
            (Distribution::Fixed, Some(_)) => self.warning(
                0,
                &at(here, &["max"]),
                "pacing",
                "fixed pacing uses `min`; `max` changes nothing",
            ),
            (Distribution::Fixed, None) => {}
            (_, None) => self.error(0, here, "pacing", "random and gaussian pacing need `max`"),
            (_, Some(max)) if max < spec.min => self.error(
                0,
                &at(here, &["max"]),
                "out-of-range",
                "`max` is below `min`",
            ),
            _ => {}
        }
    }
}

/// Whether the users of a flow entry all finish without the test's hard stop: a closed entry
/// through a shared cap, `loops`, a per-user `duration` or a last stage of 0 users, an open one when its
/// stages end on a rate of 0. Stages that are wrong in themselves are reported elsewhere.
fn ends_on_its_own(w: &Workload) -> bool {
    if w.max_iterations.is_some() {
        return true;
    }
    if !w.is_open() {
        return w.loops.is_some()
            || w.duration.is_some()
            || w.stages.last().is_some_and(|stage| stage.users == Some(0));
    }
    let mut rate = 0.0;
    for stage in &w.stages {
        let value = |given: &Option<Rate>, otherwise: f64| {
            given.as_ref().map_or(Ok(otherwise), Rate::per_second)
        };
        let (Ok(from), true) = (value(&stage.rate, rate), stage.users.is_none()) else {
            return true;
        };
        let Ok(to) = value(&stage.ramp_to, from) else {
            return true;
        };
        rate = to;
    }
    rate == 0.0
}

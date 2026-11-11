//! Scenarios: how many users run which flow.

use super::*;

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Scenario {
    /// Flows run sequentially with one user before any workloads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub setup: Vec<String>,
    /// Flows run sequentially after workloads, also after a graceful stop.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub teardown: Vec<String>,
    /// The enabled scenario runs by default; `--scenario` picks another.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// `together` (default): every workload starts with the run. `sequence`: each workload
    /// starts when the one before it has finished (JMeter: "Run Thread Groups consecutively").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<Order>,
    pub workloads: Vec<Workload>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Order {
    Together,
    Sequence,
}

/// How many users run a flow. Closed model: a fixed number of users. Open model: users arrive
/// at a rate, however long each takes.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Workload {
    /// Id of the flow to run.
    pub flow: String,
    /// Name in the results. Defaults to the flow's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<WorkloadModel>,
    /// Closed model: number of users.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub users: Option<u32>,
    /// Closed model: time over which the users start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp_up: Option<Dur>,
    /// How long the workload runs, ramp-up included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<Dur>,
    /// Closed model: iterations per user, instead of or on top of `duration`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iterations: Option<u64>,
    /// Closed model: time from the start of one iteration to the start of the next.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pacing: Option<ShapedDelay>,
    /// Open model: arrivals, for example `6/min` or `20/s`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<String>,
    /// Open model: `even` spacing (default) or `random` arrivals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrivals: Option<Arrivals>,
    /// Open model: most users alive at once; arrivals beyond it are dropped and counted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_users: Option<u32>,
    /// Profile to run with. Defaults to the default profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// After a failed request: `continue` (default), `nextIteration`, `stopUser`, `stopTest`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_error: Option<OnError>,
    /// Start every iteration as a new user: no cookies, connections or TLS sessions kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_user_each_iteration: Option<bool>,
    /// Wait this long before the workload starts: after the run starts, or with
    /// `order: sequence` after the workload before it has finished. `duration` and `stages`
    /// count from here. JMeter: thread group "Startup delay".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_after: Option<Dur>,
    /// The load as a list of steps, instead of `users`/`rampUp`/`duration` (closed model) or
    /// `rate`/`duration` (open model). Closed: `{ rampTo: 50, over: 1m }`, `{ hold: 5m }`.
    /// Open: `{ rate: 10/s, for: 5m }`, `{ rampRate: 50/s, over: 2m }`, `{ hold: 1m }`.
    /// Users leaving on a ramp down finish their iteration first. JMeter: Ultimate / Concurrency
    /// Thread Group, Arrivals Thread Group schedules.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stages: Option<Vec<Stage>>,
    /// Most requests per time for this workload, for example `600/min`; requests wait for
    /// their turn. JMeter: Constant Throughput Timer, Precise Throughput Timer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_rate: Option<String>,
    /// Who shares `maxRate`: `workload` (default, all its users together) or `user` (each
    /// user on its own).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_scope: Option<RateScope>,
}

/// One step of a workload's schedule. Give exactly one of `rampTo`, `hold`, `rate` or
/// `rampRate`.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Stage {
    /// Closed model: change the number of users to this, spread over `over`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp_to: Option<u32>,
    /// Time a `rampTo` or `rampRate` takes; 0 (default) changes at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub over: Option<Dur>,
    /// Keep the current number of users, or the current rate, this long.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<Dur>,
    /// Open model: arrivals at this rate, for example `10/s`, for `for`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<String>,
    /// How long a `rate` stage lasts.
    #[serde(default, rename = "for", skip_serializing_if = "Option::is_none")]
    pub for_: Option<Dur>,
    /// Open model: change the arrival rate evenly to this over `over`; `0/s` ramps down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp_rate: Option<String>,
}

impl Stage {
    /// True for the open-model kinds (`rate`, `rampRate`).
    pub fn is_open(&self) -> bool {
        self.rate.is_some() || self.ramp_rate.is_some()
    }
}

/// A rate in a stage: like `rate`, but `0/s` (or `0`) is allowed.
pub fn stage_rate(text: &str) -> Result<f64, String> {
    let count = text.split_once('/').map_or(text, |(count, _)| count).trim();
    if count.parse::<f64>().is_ok_and(|n| n == 0.0) {
        return Ok(0.0);
    }
    crate::duration::parse_rate(text)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum RateScope {
    /// Shared by every user (of the workload, or that runs the step).
    Workload,
    /// Each user keeps to the rate on its own.
    User,
}

/// Wait so that the users reaching this step pass it at most at a rate. Write `120/min`, or
/// `{ rate: 120/min, scope: user }`. JMeter: a Constant Throughput Timer placed inside a
/// controller.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Throttle {
    Rate(String),
    Full(ThrottleSpec),
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThrottleSpec {
    /// Most passes per time, for example `120/min`.
    pub rate: String,
    /// `workload` (default): shared by every user that runs this step. `user`: per user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<RateScope>,
}

impl Throttle {
    pub fn rate(&self) -> &str {
        match self {
            Throttle::Rate(rate) => rate,
            Throttle::Full(spec) => &spec.rate,
        }
    }
    pub fn per_user(&self) -> bool {
        matches!(self, Throttle::Full(ThrottleSpec { scope: Some(RateScope::User), .. }))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum WorkloadModel {
    Closed,
    Open,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Arrivals {
    Even,
    Random,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum OnError {
    Continue,
    NextIteration,
    StopUser,
    StopTest,
}


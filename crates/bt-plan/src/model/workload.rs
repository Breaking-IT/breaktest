//! Tests: how many users run which flows.

use super::*;

/// A load test: flows run by users for `duration`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LoadTest {
    /// Organizes only; `/` nests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// Request tag defaults. Inner scopes override outer scopes by key.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub tags: Map<String>,
    /// End-of-run criteria for completed requests or transactions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thresholds: Vec<Threshold>,
    /// Leave samples out of the thresholds when they complete in setup or in this first part
    /// of the load, for example `1m`. Charts and statistics still show the whole run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold_warmup: Option<Dur>,
    /// The hard stop of the run: users still busy then stop where they are. The run ends
    /// earlier when every user has finished.
    pub duration: Dur,
    /// Maximum concurrent users across all flow entries during the load run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub max_users: Option<u32>,
    /// Profile the flows of this test run with, unless a flow entry names its own. Defaults
    /// to the default profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Precision of load-run timestamps and duration metrics. Defaults to whole milliseconds.
    #[serde(default, skip_serializing_if = "MetricsPrecision::is_default")]
    pub metrics_precision: MetricsPrecision,
    /// Save up to 64 KiB of response text with each failed request in the results. Defaults to
    /// true. Set it to false when responses may contain sensitive data.
    #[serde(default = "enabled", skip_serializing_if = "is_enabled")]
    pub save_failed_response_bodies: bool,
    /// `together` (default): every flow entry starts with the run. `sequence`: each starts
    /// when the one before it has finished (JMeter: "Run Thread Groups consecutively"), so
    /// every entry but the last must end on its own: `maxIterations`, `loops`, a per-user `duration`, or
    /// stages that end on 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<Order>,
    /// Flows run sequentially with one user before the load starts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub setup: Vec<String>,
    /// Flows run sequentially after the load, also after a graceful stop.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub teardown: Vec<String>,
    /// The flows to run, each with its own load model.
    pub flows: Vec<Workload>,
}

fn enabled() -> bool {
    true
}

fn is_enabled(value: &bool) -> bool {
    *value
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Threshold {
    /// Match all of these request tags.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub tags: Map<String>,
    pub scope: ThresholdScope,
    /// Pool all names (default), or evaluate each observed name separately.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aggregation: Option<ThresholdAggregation>,
    /// Optional exact sample name. Omit to pool all samples of this scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Enclosing transaction of the named request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transaction: Option<String>,
    pub metric: ThresholdMetric,
    #[serde(default)]
    pub condition: ThresholdCondition,
    pub limit: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ThresholdScope {
    Request,
    Transaction,
    Test,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ThresholdAggregation {
    Combined,
    Individual,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize, JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum ThresholdMetric {
    MinMs,
    AvgMs,
    P50Ms,
    P75Ms,
    P90Ms,
    P95Ms,
    P99Ms,
    MaxMs,
    FailedCount,
    ErrorPct,
    PeakRpm,
    DroppedArrivals,
}

#[derive(Debug, Default, Clone, Copy, Deserialize, Serialize, JsonSchema)]
pub enum ThresholdCondition {
    #[default]
    #[serde(rename = "<=")]
    AtMost,
    #[serde(rename = "<")]
    Less,
    #[serde(rename = ">=")]
    AtLeast,
    #[serde(rename = ">")]
    Greater,
    #[serde(rename = "==")]
    Equal,
    #[serde(rename = "!=")]
    Unequal,
}

impl std::fmt::Display for ThresholdCondition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use ThresholdCondition::*;
        f.write_str(match self {
            AtMost => "<=",
            Less => "<",
            AtLeast => ">=",
            Greater => ">",
            Equal => "==",
            Unequal => "!=",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Order {
    Together,
    Sequence,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum MetricsPrecision {
    #[default]
    Milliseconds,
    Microseconds,
}

impl MetricsPrecision {
    fn is_default(precision: &Self) -> bool {
        *precision == Self::default()
    }
}

/// One flow of a test and its load. Closed model (default): a number of users, set by
/// `stages`. Open model: users arrive at a rate, each runs the flow once.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Workload {
    /// Id of the flow to run.
    pub flow: String,
    /// Name in the results. Defaults to the flow's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Profile this flow entry runs with, instead of the test's. Defaults to the test's
    /// profile. `--profile` still wins: then every flow runs with that one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// `closed` (default) or `open`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<WorkloadModel>,
    /// The load over time. Closed: `{ users: 50, ramp: "1m", hold: "5m" }`. Open:
    /// `{ rate: 1, rampTo: 5, ramp: "2m" }`. A stage starts when the one before it finished its
    /// ramp and `hold`; the last stage holds until the test's `duration` ends, unless it ends
    /// on 0 users or a rate of 0: then the entry is done. Closed model default: one user.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<Stage>,
    /// Closed model: a user leaves after this many iterations. Default: no limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loops: Option<u64>,
    /// Maximum iterations shared by all users of this flow entry. Dropped arrivals do not count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub max_iterations: Option<u32>,
    /// Closed model: a user starts no new iteration once it has run this long, counted from
    /// its own start. Default: no limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<Dur>,
    /// Closed model: time from the start of one iteration to the start of the next:
    /// `"15s"`, or `{ min: "10s", max: "20s", distribution: "random" }`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pacing: Option<Pacing>,
    /// Open model: `even` spacing (default) or `random` arrivals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrivals: Option<Arrivals>,
    /// Maximum concurrent users for this flow entry. Closed users wait for capacity.
    /// Open arrivals without capacity are dropped and counted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub max_users: Option<u32>,
    /// Start every iteration as a new user: no cookies, connections or TLS sessions kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_user_each_iteration: Option<bool>,
}

impl Workload {
    pub fn is_open(&self) -> bool {
        self.model == Some(WorkloadModel::Open)
    }
}

/// One step of the load over time. Closed model: `users`, `ramp`, `hold`. Open model: `rate`,
/// `rampTo`, `ramp`, `hold`.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Stage {
    /// Closed model: the number of users to reach.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub users: Option<u32>,
    /// Open model: new users per second at the start of the stage. Default: where the stage
    /// before ended. A number is per second; text carries a unit, for example `6/min`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<Rate>,
    /// Open model: new users per second at the end of the stage. Default: `rate`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp_to: Option<Rate>,
    /// Time over which the users or the rate change evenly. Default 0: at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp: Option<Dur>,
    /// Time to stay at the stage's end before the next stage starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<Dur>,
}

impl Stage {
    /// Time from the start of this stage to the start of the next.
    pub fn length(&self) -> std::time::Duration {
        self.ramp.map(|d| d.0).unwrap_or_default() + self.hold.map(|d| d.0).unwrap_or_default()
    }
}

/// New users per time: a number per second, or text with a unit such as `6/min`.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Rate {
    PerSecond(f64),
    Text(String),
}

impl Rate {
    /// Users per second; 0 is allowed.
    pub fn per_second(&self) -> Result<f64, String> {
        match self {
            Rate::PerSecond(n) if *n >= 0.0 && n.is_finite() => Ok(*n),
            Rate::PerSecond(n) => Err(format!(
                "`{n}` is not a rate; write a number of users per second that is not negative"
            )),
            Rate::Text(text) => {
                let count = text
                    .split_once('/')
                    .map_or(text.as_str(), |(count, _)| count)
                    .trim();
                if count.parse::<f64>().is_ok_and(|n| n == 0.0) {
                    return Ok(0.0);
                }
                if let Ok(n) = text.trim().parse::<f64>() {
                    return if n >= 0.0 && n.is_finite() {
                        Ok(n)
                    } else {
                        Err(format!(
                            "`{text}` is not a rate; write a number of users per second that is not negative, or for example 6/min"
                        ))
                    };
                }
                crate::duration::parse_rate(text)
            }
        }
    }
}

/// Time from the start of one iteration to the start of the next.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Pacing {
    /// The same every iteration, for example `15s`.
    Fixed(Dur),
    Spec(PacingSpec),
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PacingSpec {
    /// The pacing, or its shortest value.
    pub min: Dur,
    /// The longest value, for `random` and `gaussian`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<Dur>,
    /// `fixed` (uses `min`), `random` (even between `min` and `max`; the default when `max`
    /// is given) or `gaussian` (mostly around the middle, never outside).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distribution: Option<Distribution>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Distribution {
    Fixed,
    Random,
    Gaussian,
}

impl Pacing {
    /// The pacing as a delay shape.
    pub fn shape(&self) -> ShapedDelay {
        match self {
            Pacing::Fixed(d) => ShapedDelay::Fixed(*d),
            Pacing::Spec(spec) => {
                let max = spec.max.unwrap_or(spec.min);
                match spec.distribution.unwrap_or(if spec.max.is_some() {
                    Distribution::Random
                } else {
                    Distribution::Fixed
                }) {
                    Distribution::Fixed => ShapedDelay::Fixed(spec.min),
                    Distribution::Random => ShapedDelay::Random(Range { min: spec.min, max }),
                    Distribution::Gaussian => ShapedDelay::Gaussian(Range { min: spec.min, max }),
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum RateScope {
    /// Shared by every user of the workload.
    Workload,
    /// Each user keeps to the rate on its own.
    User,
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

/// What a user does after a failed request or a script error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum OnError {
    /// End the iteration; the user starts its next one.
    #[default]
    Stop,
    /// Go on with the flow.
    Continue,
    /// End the user: it starts no further iteration.
    StopUser,
    /// End the test.
    StopTest,
}

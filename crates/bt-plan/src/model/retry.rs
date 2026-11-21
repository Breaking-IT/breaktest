//! Retrying steps and ending early after a failure (Gatling's `tryMax` and `exitHereIfFailed`).

use super::*;

/// Run the steps again when one of them fails, up to `times` more attempts. An attempt ends at
/// its first failure: a request, sample or script step that fails, whatever the
/// workload's `onError` says. After the last failed attempt the workload's `onError` applies.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Retry {
    /// Attempts after the first: `times: 3` runs the steps at most four times.
    pub times: u32,
    /// Pause between attempts: a duration such as `"500ms"`, or `{ min: "200ms", max: "2s" }` for a
    /// random pause in that range. Default: no pause.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<RetryWait>,
    /// Multiply the pause by this after each attempt: with `wait: 1s` and `backoff: 2` the
    /// pauses are 1s, 2s, 4s. At least 1. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backoff: Option<f64>,
    /// Which attempts are results: `all` (default) records each attempt, `last` only the last
    /// one, as if earlier attempts had `report: never`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<RetryReport>,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}

/// The pause between attempts.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum RetryWait {
    Fixed(Dur),
    /// Evenly spread between `min` and `max`.
    Random(Range),
}

/// Which attempts of a `retry` are recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum RetryReport {
    /// Every attempt's results, each carrying its attempt number.
    #[default]
    All,
    /// Only the last attempt: the one that succeeded, or the final one.
    Last,
}

/// End the iteration, the user or the test when a request, sample or script step of the
/// current iteration has failed so far (Gatling's `exitHereIfFailed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum EndIfFailed {
    /// Skip to the user's next iteration.
    Iteration,
    /// Stop the user after its teardown.
    User,
    /// Stop the test; running iterations drain and teardowns run.
    Test,
}

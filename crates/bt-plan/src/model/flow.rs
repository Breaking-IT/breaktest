//! What a flow's script uses that the plan model types: pauses, and the options of
//! `vu.background`.

use super::*;

/// A pause: a duration such as `"2s"`, or `{ random: { min: "1s", max: "3s" } }`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Think {
    Fixed(Dur),
    /// Runtime duration template, for example `${pause}ms`.
    Template(String),
    Shaped(ShapedDelay),
    Dynamic(DynamicDelay),
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum DynamicDelay {
    Random(TemplateRange),
    Gaussian(TemplateRange),
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TemplateRange {
    /// Shortest delay in the range.
    pub min: String,
    /// Longest delay in the range.
    pub max: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ShapedDelay {
    Fixed(Dur),
    /// Evenly spread between `min` and `max`.
    Random(Range),
    /// Mostly around the middle of `min` and `max`, rarely near the ends, never outside.
    Gaussian(Range),
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Range {
    /// Shortest delay in the range.
    pub min: Dur,
    /// Longest delay in the range.
    pub max: Dur,
}

/// How a background ends with its iteration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum BackgroundEnd {
    /// Finish the request in flight, then stop.
    #[default]
    Stop,
    /// Stop at once; the request in flight is dropped.
    Cancel,
    /// The iteration waits until the background is done.
    Wait,
    /// Keep running into the next iterations of the same user.
    Keep,
}

/// What starting a background does while its earlier start still runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum IfRunning {
    /// Leave the running one; start nothing.
    #[default]
    Skip,
    /// Stop the running one (finishing its request in flight) and start again.
    Restart,
    /// Wait for the running one to finish, then start again.
    Wait,
}

/// What a failed request or sample in a background does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum BackgroundError {
    /// Go on with the background's next step.
    #[default]
    Continue,
    /// End the background.
    Stop,
    /// End the background and the user's iteration, letting a request in flight finish.
    EndIteration,
    /// End the background and the user's iteration at once.
    EndIterationNow,
}

/// How a background ends with its user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum BackgroundFinal {
    /// Finish the request in flight, then stop.
    #[default]
    Stop,
    /// Stop at once.
    Cancel,
}

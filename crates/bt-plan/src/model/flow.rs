//! Steps that group, repeat, branch or pause.

use super::*;

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Transaction {
    /// Transaction name shown in the results.
    pub name: String,
    /// Pause before starting this transaction; excluded from its measured duration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay: Option<Think>,
    /// Minimum cycle duration, including delay and execution; wait after recording results.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pacing: Option<Think>,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Parallel {
    /// Most steps in flight at once. Default 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrency: Option<u32>,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Repeat {
    /// Variable holding the zero-based loop index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<String>,
    /// A number, or a `${variable}` holding one.
    pub count: Scalar,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct While {
    /// JavaScript expression, for example `vars.get("page") < 5`.
    pub condition: String,
    /// Safety stop. Default 1000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_iterations: Option<u32>,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct If {
    /// JavaScript expression.
    pub condition: String,
    /// Steps taken when the condition is true.
    pub then: Vec<Step>,
    /// Steps taken when the condition is false.
    #[serde(default, rename = "else", skip_serializing_if = "Vec::is_empty")]
    pub otherwise: Vec<Step>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ForEach {
    /// The values: a list, or a `${variable}` filled by an extractor with `match: all`.
    #[serde(rename = "in")]
    pub items: ForEachItems,
    /// Variable that holds the current value.
    #[serde(rename = "as")]
    pub variable: String,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ForEachItems {
    Variable(String),
    List(Vec<Scalar>),
}

/// A pause: a duration such as `2s`, or `{random: {min: 1s, max: 3s}}`.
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

/// An untimed named group of steps.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Group {
    /// Label for this group of steps.
    pub name: String,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}

/// Execute the children with this percentage probability on each visit.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Percent {
    /// Percentage in the inclusive range 0..100.
    pub of: f64,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}

/// Select exactly one option each time this controller is visited.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Choose {
    /// How to select a branch.
    pub by: ChoiceMode,
    /// Template compared literally with option `when` values in value mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Branches available for selection.
    pub options: Vec<ChoiceOption>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ChoiceMode {
    Weight,
    Random,
    RoundRobin,
    Value,
    /// JMeter switch: decimal child index (out of range selects first), otherwise name/default.
    Switch,
}
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChoiceOption {
    /// Nonnegative relative weight (default 1) in weight mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
    /// Value selecting this branch in value mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    /// Select this branch when no value matches.
    #[serde(default, skip_serializing_if = "is_false")]
    pub default: bool,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}
/// Repeat children until the time budget expires, cancelling the current iteration.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TimeBox {
    /// Time budget for repeating the child steps.
    #[serde(rename = "for")]
    pub duration: Dur,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}
/// Steps that run beside the rest of the flow for the same user and its variables, as a
/// browser keeps polling while the user goes on (JMeter's fork controller).
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Background {
    /// Name identifying the background work.
    pub name: String,
    /// What happens to it when the iteration that started it ends. Default `stop`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_iteration_end: Option<BackgroundEnd>,
    /// When the step is reached while its earlier start still runs. Default `skip`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub if_running: Option<IfRunning>,
    /// When one of its requests or samples fails. Default `continue`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_error: Option<BackgroundError>,
    /// When the user ends (end of the test, a stop, or its last iteration). Default `stop`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_test_end: Option<BackgroundFinal>,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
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
/// What reaching a background step does while its earlier start still runs.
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
/// Stop the nearest loop, current iteration, user or whole test.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Stop {
    Iteration,
    User,
    Test,
    Loop,
    Next,
}
/// A timed script that records one request-like sample, including script failures.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScriptSample {
    /// Name of the sample reported by this script.
    pub name: String,
    /// JavaScript executed by this operation.
    pub script: ScriptRef,
}
/// A synthetic sample; does not send an HTTP request.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Dummy {
    /// Name of the simulated sample.
    pub name: String,
    /// Response status (default 200); statuses 400 and above fail the sample.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    /// Body returned by the simulated response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// Simulated response delay, included in elapsed time (default zero).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency: Option<Dur>,
}

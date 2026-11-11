//! Steps that group, repeat, branch or pause.

use super::*;

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Transaction {
    pub name: String,
    /// Pause before starting this transaction; excluded from its measured duration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay: Option<Think>,
    /// Minimum cycle duration, including delay and execution; wait after recording results.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pacing: Option<Think>,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Parallel {
    /// Most steps in flight at once. Default 6, like a browser per host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrency: Option<u32>,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Repeat {
    /// A number, or a `${variable}` holding one.
    pub count: Scalar,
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
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct If {
    /// JavaScript expression.
    pub condition: String,
    pub then: Vec<Step>,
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
pub enum DynamicDelay { Random(TemplateRange), Gaussian(TemplateRange) }

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TemplateRange { pub min: String, pub max: String }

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
    pub min: Dur,
    pub max: Dur,
}

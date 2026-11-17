//! Data sources.

use super::*;

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Csv {
    /// Path relative to the plan file.
    pub file: String,
    /// Read or skip the first record as headers. Defaults true when variables are omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<bool>,
    /// Parse CSV quoting and multiline quoted fields (default true).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quoted: Option<bool>,
    /// Sequential (default) or one shuffled permutation, reused when recycling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<CsvOrder>,
    /// Optional reproducible seed; independent from Java/JMeter random sequences.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    /// Variable per column. Without it, the first row names the columns.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<String>,
    /// Character separating CSV columns. Defaults to a comma.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delimiter: Option<String>,
    /// `all`/`shared` (default), `workload`, or `user`/`perUser` cursors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharing: Option<CsvSharing>,
    /// At the end of the file: `recycle` (default), `stopUser`, or `stopTest`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_end: Option<CsvEnd>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CsvSharing {
    #[serde(alias = "all")]
    Shared,
    Workload,
    #[serde(alias = "user")]
    PerUser,
}

// Both spellings are accepted by the parser and must also be accepted by editor schemas.
impl schemars::JsonSchema for CsvSharing {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "CsvSharing".into()
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({"type": "string", "enum": ["all", "shared", "workload", "user", "perUser"]})
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum CsvEnd {
    Recycle,
    StopUser,
    StopTest,
}

/// Increment a named variable each time this step runs.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Counter {
    /// Variable to assign when this step executes.
    pub variable: String,
    /// Initial value (default 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<i64>,
    /// Positive increment (default 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<i64>,
    /// Wrap to start after this inclusive maximum.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<i64>,
    /// Independent sequence per virtual user (default true); false shares a sequence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub per_user: Option<bool>,
    /// Zero-padding pattern, for example `000`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// Per user only: begin again at `start` in every iteration. JMeter: Counter "Reset
    /// counter on each Thread Group Iteration".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_each_iteration: Option<bool>,
}

/// Uniform random integer in the inclusive range, written to a variable.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RandomVariable {
    /// Variable to assign when this step executes.
    pub variable: String,
    /// Inclusive lower bound.
    pub min: i64,
    /// Inclusive upper bound.
    pub max: i64,
    /// Independent stream per user (default true); false shares one stream.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub per_user: Option<bool>,
    /// Repeatable stream; shared stream assignment depends on scheduling.
    /// Optional reproducible seed; independent from Java/JMeter random sequences.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    /// Zero-padding pattern, for example `000`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum CsvOrder {
    Sequential,
    Random,
}

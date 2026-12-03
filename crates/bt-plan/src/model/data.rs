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
    /// When a user takes a row: every `iteration` (default), or once per `user`, which then
    /// keeps that row for all its iterations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advance: Option<CsvAdvance>,
}

/// When a user takes the next row of a data file: each `iteration`, or once as the `user`
/// starts, keeping it for the user's whole life. With `newUserEachIteration` every iteration
/// is a new user, so `user` then takes a row each iteration too.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum CsvAdvance {
    #[default]
    Iteration,
    User,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum CsvOrder {
    Sequential,
    Random,
}

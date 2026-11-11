//! Data sources.

use super::*;

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Csv {
    /// Path relative to the plan file.
    pub file: String,
    /// Variable per column. Without it, the first row names the columns.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delimiter: Option<String>,
    /// `shared`: all users draw from one cursor (default). `perUser`: each user reads from the top.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharing: Option<CsvSharing>,
    /// At the end of the file: `recycle` (default) or `stopUser`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_end: Option<CsvEnd>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum CsvSharing {
    Shared,
    PerUser,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum CsvEnd {
    Recycle,
    StopUser,
}

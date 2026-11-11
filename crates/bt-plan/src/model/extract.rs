//! Taking values out of a response.

use super::*;

#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ExtractInput { Body, ResponseHeaders }

/// Where a value comes from. Give exactly one of `regex`, `jsonpath`, `header`, `css`,
/// `xpath`, `boundary`.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Extract {
    /// Input for regex/boundary extraction: body (default) or responseHeaders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ExtractInput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jsonpath: Option<String>,
    /// Name of a response header.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub css: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xpath: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundary: Option<Boundary>,
    /// Capture group for `regex` (default 1), attribute name for `css`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<Scalar>,
    /// Which match to take: `first` (default), `random`, `all`, or a number starting at 1.
    #[serde(default, rename = "match", skip_serializing_if = "Option::is_none")]
    pub which: Option<Scalar>,
    /// Value when nothing matches. Without it, no match fails the request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Boundary {
    pub left: String,
    pub right: String,
}

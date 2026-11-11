//! A request: what is sent, hooks around it.

use super::*;

#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    /// Name in the results. Defaults to method and path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    /// Full URL. Give this or `path`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Path appended to `defaults.http.baseUrl`. Give this or `url`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub query: Map<Scalar>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub headers: Map<String>,
    /// Header profiles to add, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub use_headers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Body>,
    /// Scripts run before the request is sent; they can change it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub before: Vec<Hook>,
    /// Scripts run after the response arrived.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<Hook>,
    /// Values taken from the response into variables.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub extract: Map<Extract>,
    /// Checks on the response; a failed check fails the request.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assert: Vec<Assert>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<Dur>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_redirects: Option<bool>,
    /// Character set used to encode the body and form fields, for example `ISO-8859-1`.
    /// Default UTF-8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding: Option<String>,
    /// Close the connection after this request (`false`), overriding the plan default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_alive: Option<bool>,
    /// Time allowed to open a connection for this request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect_timeout: Option<Dur>,
    /// HTTP version for this request, overriding the plan default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<HttpVersion>,
}

/// A request body: text as it is, or one of `json`, `form`, `file`, `multipart`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Body {
    Text(String),
    Structured(StructuredBody),
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum StructuredBody {
    /// Sent as JSON; text values may contain `${variables}`.
    Json(serde_json::Value),
    /// Sent as `application/x-www-form-urlencoded`.
    Form(Map<Scalar>),
    /// Contents of a file, relative to the plan file.
    File(String),
    /// Sent as `multipart/form-data`: text fields and file uploads, as a browser form does.
    Multipart(Multipart),
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Multipart {
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub fields: Map<Scalar>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<Upload>,
    /// Browsers send only `Content-Disposition` with a text field. Set to false to add
    /// `Content-Type` and `Content-Transfer-Encoding` to every field as well.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_compatible: Option<bool>,
}

/// One uploaded file in a multipart body.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Upload {
    /// Name of the form field.
    pub name: String,
    /// Path relative to the plan file.
    pub file: String,
    /// MIME type sent with the file. Default `application/octet-stream`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    /// File name sent to the server. Default: the name of the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Hook {
    pub script: ScriptRef,
}

/// JavaScript, in a file next to the plan or written inline. Give exactly one.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScriptRef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline: Option<String>,
}

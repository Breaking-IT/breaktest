//! A request: what is sent, hooks around it.

use super::*;

#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    /// Scoped credentials, overriding plan credentials when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<Vec<Auth>>,
    /// Scoped fixed host addresses, merged over defaults.http.hosts.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub hosts: Map<String>,
    /// Override the plan's browser-cache setting for this request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<bool>,
    /// Honor cache freshness headers (default true); false always revalidates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_expires: Option<bool>,
    /// Response body retention: discard, keep, or keepOnError. Omitted: keep only for analysis/validation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<ResponsePolicy>,
    /// Record always (default), only failures, or never. Execution and error actions are unaffected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<ReportPolicy>,
    /// Proxy for this request, overriding defaults.http.proxy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<Proxy>,
    /// Local IP address for this request, overriding defaults.http.sourceAddress.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_address: Option<String>,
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
    /// Follow redirects for this request; without it `defaults.http.followRedirects`
    /// decides, which is off unless set.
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

/// Retain response bodies after assertions, extractors and hooks have read them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ResponsePolicy { Discard, Keep, KeepOnError }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ReportPolicy { Always, OnError, Never }

//! A request: what is sent, hooks around it.

use super::*;

#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    /// Send a bodyless OPTIONS request to the same URL first. A 2xx response permits the main request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preflight: Option<bool>,
    /// Suffix for the OPTIONS sample name (default `_preflight`). An empty string combines both exchanges in one sample.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preflight_suffix: Option<String>,
    /// Recorded CORS fields for the OPTIONS request. Omit to derive them from the main request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preflight_cors: Option<PreflightCors>,
    /// Scoped credentials, overriding the profile's credentials when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<Vec<Auth>>,
    /// Scoped fixed host addresses, merged over the profile's.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub hosts: Map<String>,
    /// Response body retention override: discard or keepOnError. By default, scripts that use the response can read its body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<ResponsePolicy>,
    /// Record always (default), only failures, or never. Execution and error actions are unaffected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<ReportPolicy>,
    /// Proxy for this request, overriding the profile's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<Proxy>,
    /// Local IP address for this request, overriding the profile's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_address: Option<String>,
    /// Name in the results. Defaults to the path as written: `${variables}` unresolved, no
    /// query string, no method.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// HTTP method sent to the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    /// Full URL. Give this or `path`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Path appended to the profile's `http.baseUrl`. Give this or `url`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Query parameters appended to the URL.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub query: Map<Scalar>,
    /// Headers sent with this request.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub headers: Map<String>,
    /// Header sets from `shared.headers` to add, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub use_headers: Vec<String>,
    /// Payload sent with this request.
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
    /// Response timeout for this request, overriding the profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<Dur>,
    /// Follow redirects for this request; without it the profile's `http.followRedirects`
    /// decides, which is off unless set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_redirects: Option<bool>,
    /// Character set used to encode the body and form fields, for example `ISO-8859-1`.
    /// Default UTF-8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding: Option<String>,
    /// Close the connection after this request (`false`), overriding the profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_alive: Option<bool>,
    /// Time allowed to open a connection for this request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect_timeout: Option<Dur>,
    /// HTTP version for this request, overriding the profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<HttpVersion>,
    /// Stable identity of this request, unique in the project, optional: it links the request
    /// to its recording (`recorded/<id>.json`) and lets tools find it, for example
    /// `api-csrf`. It never changes what is sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreflightCors {
    /// Recorded Origin, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// Header names advertised by OPTIONS. An empty list omits Access-Control-Request-Headers.
    pub request_headers: Vec<String>,
}

impl Request {
    /// The name in the results when `name` is absent: the path as written, without query.
    pub fn default_name(&self) -> String {
        default_request_name(self.path.as_deref(), self.url.as_deref())
    }
}

/// Where `stop` first occurs outside `${...}`.
fn outside_braces(text: &str, stop: &[char]) -> Option<usize> {
    let mut depth = 0usize;
    for (i, c) in text.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            c if depth == 0 && stop.contains(&c) => return Some(i),
            _ => {}
        }
    }
    None
}

/// A request's default name: its path as written, `${...}` unresolved, without query string.
/// A full URL gives the part after the host.
pub fn default_request_name(path: Option<&str>, url: Option<&str>) -> String {
    let written = match (path, url) {
        (Some(path), _) => path,
        (None, Some(url)) => match url.find("://") {
            Some(scheme) => {
                let rest = &url[scheme + 3..];
                match outside_braces(rest, &['/', '?']) {
                    Some(i) => &rest[i..],
                    None => "/",
                }
            }
            None => url,
        },
        (None, None) => "",
    };
    let name = &written[..outside_braces(written, &['?']).unwrap_or(written.len())];
    if name.is_empty() {
        "/".to_owned()
    } else {
        name.to_owned()
    }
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
    /// Text fields sent in the multipart form.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub fields: Map<Scalar>,
    /// File parts sent in the multipart form.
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
    /// JavaScript executed by this operation.
    pub script: ScriptRef,
}

/// JavaScript, in a file next to the plan or written inline. Give exactly one.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScriptRef {
    /// Project-relative JavaScript source file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// JavaScript source written directly in the plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline: Option<String>,
}

/// Retain response bodies after assertions, extractors and hooks have read them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ResponsePolicy {
    Discard,
    KeepOnError,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ReportPolicy {
    Always,
    OnError,
    Never,
}

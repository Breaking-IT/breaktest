//! The plan as it is written in YAML, version 2.
//!
//! These types mirror the file one to one: field names are the YAML keys (camelCase), unknown
//! keys are rejected, and the JSON Schema for editors is generated from them.

use crate::duration::Dur;
use indexmap::IndexMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub type Map<V> = IndexMap<String, V>;

/// A test plan: what users do (flows), how many do it (scenarios) and against what (profiles).
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Plan {
    /// Format version. This is version 2.
    pub version: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Settings every request starts from.
    #[serde(default)]
    pub defaults: Defaults,
    /// Named sets of headers a request can pull in with `useHeaders`.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub header_profiles: Map<Map<String>>,
    /// Environments. A workload picks one; validation uses the default one.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub profiles: Map<Profile>,
    /// What a user does, keyed by id.
    pub flows: Map<Flow>,
    /// Workloads: how many users run which flow, and how.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub scenarios: Map<Scenario>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Defaults {
    #[serde(default)]
    pub http: HttpDefaults,
    /// Headers sent with every request.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub headers: Map<String>,
    #[serde(default)]
    pub cookies: CookieDefaults,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HttpDefaults {
    /// Prefix for requests that give a `path`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect_timeout: Option<Dur>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_timeout: Option<Dur>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_redirects: Option<bool>,
    /// `auto` negotiates: HTTP/2 when the server offers it, HTTP/3 when it advertises it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<HttpVersion>,
    /// Keep connections open between requests. Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_alive: Option<bool>,
    /// Local IP address to send from, on a machine that has several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_address: Option<String>,
    /// Send requests through a proxy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<Proxy>,
    /// Host names resolved to a fixed address instead of through DNS.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub hosts: Map<String>,
    /// Credentials sent to servers that ask for them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub auth: Vec<Auth>,
    /// Give every user a browser-like cache: unchanged resources are not fetched again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<bool>,
    /// Certificate this client presents to servers that ask for one (mutual TLS).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_certificate: Option<ClientCertificate>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Proxy {
    /// For example `http://proxy.example.com:3128`.
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    /// Hosts reached directly: a name, or a suffix starting with a dot such as `.internal`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Auth {
    /// Requests whose URL starts with this get the credentials.
    pub url: String,
    pub username: String,
    pub password: String,
    /// `basic` (default) sends the credentials with every request; `digest` answers the server's challenge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mechanism: Option<AuthMechanism>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum AuthMechanism {
    Basic,
    Digest,
}

/// Certificate chain and private key in PEM form, relative to the plan file.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientCertificate {
    pub cert: String,
    pub key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub enum HttpVersion {
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "1.1")]
    Http11,
    #[serde(rename = "2")]
    Http2,
    #[serde(rename = "3")]
    Http3,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CookieDefaults {
    #[serde(default = "yes")]
    pub enabled: bool,
}

impl Default for CookieDefaults {
    fn default() -> Self {
        CookieDefaults { enabled: true }
    }
}

fn yes() -> bool {
    true
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Profile {
    /// The profile used when a workload names none, and for validation runs.
    #[serde(default, skip_serializing_if = "is_false")]
    pub default: bool,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub variables: Map<Scalar>,
}

/// A plain value: text, number or true/false.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Scalar {
    Bool(bool),
    Number(serde_json::Number),
    Text(String),
}

impl Scalar {
    pub fn as_text(&self) -> String {
        match self {
            Scalar::Bool(b) => b.to_string(),
            Scalar::Number(n) => n.to_string(),
            Scalar::Text(s) => s.clone(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Flow {
    /// Display name; the id is used when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub steps: Vec<Step>,
}

/// A file pulled in with `include`: a list of steps.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Fragment {
    pub steps: Vec<Step>,
}

/// One thing a user does. Written as a single-key mapping, for example `- request: {...}`.
#[derive(Debug, Clone)]
pub enum Step {
    /// Retained in the plan and editor, but omitted from execution.
    Disabled(Box<Step>),
    /// Send an HTTP request.
    Request(Request),
    /// Group steps and report their total time under one name.
    Transaction(Transaction),
    /// Run steps at the same time, as a browser fetches page resources.
    Parallel(Parallel),
    /// Run steps a number of times.
    Repeat(Repeat),
    /// Run steps while a condition holds.
    While(While),
    /// Run steps when a condition holds.
    If(If),
    /// Run steps once per value.
    ForEach(ForEach),
    /// Insert the steps of another file, relative to this one.
    Include(String),
    /// Wait.
    Think(Think),
    /// Read the next row of a CSV file into variables.
    Csv(Csv),
    /// Set variables.
    Set(Map<String>),
    /// Run a script.
    Script(ScriptRef),
}

/// One thing a user does. Written as a single-key mapping, for example `- request: {...}`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
enum StepBody {
    /// Send an HTTP request.
    Request(Request),
    /// Group steps and report their total time under one name.
    Transaction(Transaction),
    /// Run steps at the same time, as a browser fetches page resources.
    Parallel(Parallel),
    /// Run steps a number of times.
    Repeat(Repeat),
    /// Run steps while a condition holds.
    While(While),
    /// Run steps when a condition holds.
    If(If),
    /// Run steps once per value.
    ForEach(ForEach),
    /// Insert the steps of another file, relative to this one.
    Include(String),
    /// Wait.
    Think(Think),
    /// Read the next row of a CSV file into variables.
    Csv(Csv),
    /// Set variables.
    Set(Map<String>),
    /// Run a script.
    Script(ScriptRef),
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct EnabledStep {
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    enabled: bool,
    #[serde(flatten)]
    body: StepBody,
}
fn is_true(value: &bool) -> bool { *value }

impl<'de> Deserialize<'de> for Step {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Step;
            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result { formatter.write_str("one step with optional enabled flag") }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Step, A::Error> {
                let mut enabled = None;
                let mut step = None;
                while let Some(key) = map.next_key::<String>()? {
                    if key == "enabled" {
                        if enabled.is_some() { return Err(serde::de::Error::duplicate_field("enabled")); }
                        enabled = Some(map.next_value::<bool>()?);
                        continue;
                    }
                    if step.is_some() { return Err(serde::de::Error::custom("a step must contain exactly one element")); }
                    step = Some(match key.as_str() {
                        "request" => Step::Request(map.next_value()?),
                        "transaction" => Step::Transaction(map.next_value()?),
                        "parallel" => Step::Parallel(map.next_value()?),
                        "repeat" => Step::Repeat(map.next_value()?),
                        "while" => Step::While(map.next_value()?),
                        "if" => Step::If(map.next_value()?),
                        "forEach" => Step::ForEach(map.next_value()?),
                        "include" => Step::Include(map.next_value()?),
                        "think" => Step::Think(map.next_value()?),
                        "csv" => Step::Csv(map.next_value()?),
                        "set" => Step::Set(map.next_value()?),
                        "script" => Step::Script(map.next_value()?),
                        other => return Err(serde::de::Error::unknown_variant(other, &["request", "transaction", "parallel", "repeat", "while", "if", "forEach", "include", "think", "csv", "set", "script"])),
                    });
                }
                let step = step.ok_or_else(|| serde::de::Error::custom("a step must contain an element"))?;
                Ok(if enabled.unwrap_or(true) { step } else { Step::Disabled(Box::new(step)) })
            }
        }
        deserializer.deserialize_map(Visitor)
    }
}
impl Serialize for Step {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (enabled, step) = match self { Step::Disabled(inner) => (false, inner.as_ref()), other => (true, other) };
        let body = match step {
            Step::Request(value) => StepBody::Request(value.clone()),
            Step::Transaction(value) => StepBody::Transaction(value.clone()),
            Step::Parallel(value) => StepBody::Parallel(value.clone()),
            Step::Repeat(value) => StepBody::Repeat(value.clone()),
            Step::While(value) => StepBody::While(value.clone()),
            Step::If(value) => StepBody::If(value.clone()),
            Step::ForEach(value) => StepBody::ForEach(value.clone()),
            Step::Include(value) => StepBody::Include(value.clone()),
            Step::Think(value) => StepBody::Think(value.clone()),
            Step::Csv(value) => StepBody::Csv(value.clone()),
            Step::Set(value) => StepBody::Set(value.clone()),
            Step::Script(value) => StepBody::Script(value.clone()),
            Step::Disabled(_) => return Err(serde::ser::Error::custom("nested disabled wrappers")),
        };
        EnabledStep { enabled, body }.serialize(serializer)
    }
}
impl JsonSchema for Step {
    fn schema_name() -> std::borrow::Cow<'static, str> { "Step".into() }
    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        EnabledStep::json_schema(generator)
    }
}

impl Step {
    pub fn kind(&self) -> &'static str {
        match self {
            Step::Disabled(inner) => inner.kind(),
            Step::Request(_) => "request",
            Step::Transaction(_) => "transaction",
            Step::Parallel(_) => "parallel",
            Step::Repeat(_) => "repeat",
            Step::While(_) => "while",
            Step::If(_) => "if",
            Step::ForEach(_) => "forEach",
            Step::Include(_) => "include",
            Step::Think(_) => "think",
            Step::Csv(_) => "csv",
            Step::Set(_) => "set",
            Step::Script(_) => "script",
        }
    }
}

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

/// A check on the response. Every key given must hold.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Assert {
    /// Expected status code, or a list of accepted codes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<StatusCheck>,
    /// Text the body must contain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contains: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_contains: Option<String>,
    /// Regular expression the body must match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regex: Option<String>,
    /// JSONPath that must select something; with `equals`, the value it must have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jsonpath: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equals: Option<Scalar>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_duration: Option<Dur>,
    /// Largest accepted body, in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_size: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum StatusCheck {
    One(u16),
    Any(Vec<u16>),
}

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

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Scenario {
    /// The enabled scenario runs by default; `--scenario` picks another.
    #[serde(default = "yes")]
    pub enabled: bool,
    pub workloads: Vec<Workload>,
}

/// How many users run a flow. Closed model: a fixed number of users. Open model: users arrive
/// at a rate, however long each takes.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Workload {
    /// Id of the flow to run.
    pub flow: String,
    /// Name in the results. Defaults to the flow's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<WorkloadModel>,
    /// Closed model: number of users.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub users: Option<u32>,
    /// Closed model: time over which the users start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ramp_up: Option<Dur>,
    /// How long the workload runs, ramp-up included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<Dur>,
    /// Closed model: iterations per user, instead of or on top of `duration`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iterations: Option<u64>,
    /// Closed model: time from the start of one iteration to the start of the next.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pacing: Option<ShapedDelay>,
    /// Open model: arrivals, for example `6/min` or `20/s`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<String>,
    /// Open model: `even` spacing (default) or `random` arrivals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrivals: Option<Arrivals>,
    /// Open model: most users alive at once; arrivals beyond it are dropped and counted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_users: Option<u32>,
    /// Profile to run with. Defaults to the default profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// After a failed request: `continue` (default), `nextIteration`, `stopUser`, `stopTest`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_error: Option<OnError>,
    /// Start every iteration as a new user: no cookies, connections or TLS sessions kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_user_each_iteration: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum WorkloadModel {
    Closed,
    Open,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Arrivals {
    Even,
    Random,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum OnError {
    Continue,
    NextIteration,
    StopUser,
    StopTest,
}

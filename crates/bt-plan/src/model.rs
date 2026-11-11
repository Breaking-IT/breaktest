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
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Step {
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

impl Step {
    pub fn kind(&self) -> &'static str {
        match self {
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

/// Where a value comes from. Give exactly one of `regex`, `jsonpath`, `header`, `css`,
/// `xpath`, `boundary`.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Extract {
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
    Shaped(ShapedDelay),
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ShapedDelay {
    Fixed(Dur),
    /// Evenly spread between `min` and `max`.
    Random(Range),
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

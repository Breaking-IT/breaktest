//! The plan as it is written in YAML, version 2.
//!
//! These types mirror the file one to one: field names are the YAML keys (camelCase), unknown
//! keys are rejected, and the JSON Schema for editors is generated from them.

use crate::duration::Dur;
use indexmap::IndexMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

mod http;
mod request;
mod extract;
mod assert;
mod flow;
mod data;
mod workload;
mod retry;

pub use http::*;
pub use request::*;
pub use extract::*;
pub use assert::*;
pub use flow::*;
pub use data::*;
pub use workload::*;
pub use retry::*;

pub type Map<V> = IndexMap<String, V>;

/// A test plan: what users do (flows), how many do it (tests) and against what (profiles).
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
    /// What a user does, keyed by id. In a project, also one file per flow in `flows/`.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub flows: Map<Flow>,
    /// Reusable blocks invoked by `call`; recursion is rejected. In a project, also one file
    /// per block in `shared/`.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub fragments: Map<Fragment>,
    /// Optional reproducible per-user seed for native flow choices and random functions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    /// Workloads: how many users run which flow, and how.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub tests: Map<LoadTest>,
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
    #[serde(default, skip_serializing_if = "ScriptDefaults::is_empty")]
    pub scripts: ScriptDefaults,
}

/// Settings for every script of the plan.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScriptDefaults {
    /// Longest one script call may run (default 5s). A script that runs longer is stopped
    /// and counted as a failed step; the user carries on as `onError` says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<Dur>,
}

impl ScriptDefaults {
    fn is_empty(&self) -> bool {
        self.timeout.is_none()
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
    /// Variables of this environment. They are set after the values of `files` and win
    /// from them.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub variables: Map<Scalar>,
    /// Files of this environment, relative to the plan file. A `.yaml`, `.yml`, `.json` or
    /// `.xml` file holds values that become variables when a user starts; a `.csv` file is a
    /// data source that gives every iteration its next row.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<ProfileFile>,
}

/// A file of a profile: its path, or a CSV file with the options of the `csv` step.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ProfileFile {
    /// The extension says what it is: `.yaml`, `.yml`, `.json` and `.xml` hold values (nested
    /// ones are named by their path, as `db.host`); `.csv` holds rows, the first names the
    /// columns.
    Path(String),
    /// A CSV file (whatever its extension) with `sharing`, `onEnd`, `order` and the other
    /// options of the `csv` step.
    Csv(Csv),
}

impl ProfileFile {
    /// The path as written.
    pub fn path(&self) -> &str {
        match self {
            ProfileFile::Path(path) => path,
            ProfileFile::Csv(csv) => &csv.file,
        }
    }

    /// The CSV source this entry is, if it is one: the mapping form, or a `.csv` path.
    pub fn csv(&self) -> Option<Csv> {
        match self {
            ProfileFile::Csv(csv) => Some(csv.clone()),
            ProfileFile::Path(path) if crate::values::kind(path) == Some(crate::values::Kind::Csv) => Some(Csv {
                file: path.clone(),
                header: None,
                quoted: None,
                order: None,
                seed: None,
                variables: Vec::new(),
                delimiter: None,
                sharing: None,
                on_end: None,
            }),
            ProfileFile::Path(_) => None,
        }
    }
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
    /// Once per virtual user, before the first iteration.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub setup: Vec<Step>,
    /// Once per virtual user, including graceful stop or duration expiry.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub teardown: Vec<Step>,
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
    /// Run steps beside the rest of the flow (fork controller).
    Background(Background),
    /// Run steps again when one of them fails.
    Retry(Retry),
    /// End the iteration, user or test when something in this iteration failed.
    EndIfFailed(EndIfFailed),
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
    Counter(Counter),
    Random(RandomVariable),
    /// Set variables.
    Set(Map<String>),
    /// Run a script.
    Script(ScriptRef),
    Dummy(Dummy),
    Sample(ScriptSample),
    Stop(Stop),
    TimeBox(TimeBox),
    Choose(Choose),
    Percent(Percent),
    Once(Vec<Step>),
    Group(Group),
    Call(String),
    /// Pass at most at a rate.
    Throttle(Throttle),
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
    /// Run steps beside the rest of the flow (fork controller).
    Background(Background),
    /// Run steps again when one of them fails.
    Retry(Retry),
    /// End the iteration, user or test when something in this iteration failed.
    EndIfFailed(EndIfFailed),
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
    Counter(Counter),
    Random(RandomVariable),
    /// Set variables.
    Set(Map<String>),
    /// Run a script.
    Script(ScriptRef),
    Dummy(Dummy),
    Sample(ScriptSample),
    Stop(Stop),
    TimeBox(TimeBox),
    Choose(Choose),
    Percent(Percent),
    Once(Vec<Step>),
    Group(Group),
    Call(String),
    /// Pass at most at a rate.
    Throttle(Throttle),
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
                        "background" => Step::Background(map.next_value()?),
                        "retry" => Step::Retry(map.next_value()?),
                        "endIfFailed" => Step::EndIfFailed(map.next_value()?),
                        "repeat" => Step::Repeat(map.next_value()?),
                        "while" => Step::While(map.next_value()?),
                        "if" => Step::If(map.next_value()?),
                        "forEach" => Step::ForEach(map.next_value()?),
                        "include" => Step::Include(map.next_value()?),
                        "think" => Step::Think(map.next_value()?),
                        "counter" => Step::Counter(map.next_value()?),
                        "random" => Step::Random(map.next_value()?),
                        "csv" => Step::Csv(map.next_value()?),
                        "set" => Step::Set(map.next_value()?),
                        "call" => Step::Call(map.next_value()?),
                        "group" => Step::Group(map.next_value()?),
                        "once" => Step::Once(map.next_value()?),
                        "percent" => Step::Percent(map.next_value()?),
                        "choose" => Step::Choose(map.next_value()?),
                        "timeBox" => Step::TimeBox(map.next_value()?),
                        "stop" => Step::Stop(map.next_value()?),
                        "sample" => Step::Sample(map.next_value()?),
                        "dummy" => Step::Dummy(map.next_value()?),
                        "script" => Step::Script(map.next_value()?),
                        "throttle" => Step::Throttle(map.next_value()?),
                        other => return Err(serde::de::Error::unknown_variant(other, &["request", "transaction", "parallel", "background", "retry", "endIfFailed", "repeat", "while", "if", "forEach", "include", "think", "csv", "counter", "random", "set", "script", "throttle"])),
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
            Step::Background(value) => StepBody::Background(value.clone()),
            Step::Retry(value) => StepBody::Retry(value.clone()),
            Step::EndIfFailed(value) => StepBody::EndIfFailed(*value),
            Step::Repeat(value) => StepBody::Repeat(value.clone()),
            Step::While(value) => StepBody::While(value.clone()),
            Step::If(value) => StepBody::If(value.clone()),
            Step::ForEach(value) => StepBody::ForEach(value.clone()),
            Step::Include(value) => StepBody::Include(value.clone()),
            Step::Think(value) => StepBody::Think(value.clone()),
            Step::Counter(value) => StepBody::Counter(value.clone()),
            Step::Random(value) => StepBody::Random(value.clone()),
            Step::Csv(value) => StepBody::Csv(value.clone()),
            Step::Set(value) => StepBody::Set(value.clone()),
            Step::Call(value) => StepBody::Call(value.clone()),
            Step::Group(value) => StepBody::Group(value.clone()),
            Step::Once(value) => StepBody::Once(value.clone()),
            Step::Percent(value) => StepBody::Percent(value.clone()),
            Step::Choose(value) => StepBody::Choose(value.clone()),
            Step::TimeBox(value) => StepBody::TimeBox(value.clone()),
            Step::Stop(value) => StepBody::Stop(value.clone()),
            Step::Sample(value) => StepBody::Sample(value.clone()),
            Step::Dummy(value) => StepBody::Dummy(value.clone()),
            Step::Script(value) => StepBody::Script(value.clone()),
            Step::Throttle(value) => StepBody::Throttle(value.clone()),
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
            Step::Background(_) => "background",
            Step::Retry(_) => "retry",
            Step::EndIfFailed(_) => "endIfFailed",
            Step::Repeat(_) => "repeat",
            Step::While(_) => "while",
            Step::If(_) => "if",
            Step::ForEach(_) => "forEach",
            Step::Include(_) => "include",
            Step::Think(_) => "think",
            Step::Counter(_) => "counter",
            Step::Random(_) => "random",
            Step::Csv(_) => "csv",
            Step::Set(_) => "set",
            Step::Call(_) => "call",
            Step::Group(_) => "group",
            Step::Once(_) => "once",
            Step::Percent(_) => "percent",
            Step::Choose(_) => "choose",
            Step::TimeBox(_) => "timeBox",
            Step::Stop(_) => "stop",
            Step::Sample(_) => "sample",
            Step::Dummy(_) => "dummy",
            Step::Script(_) => "script",
            Step::Throttle(_) => "throttle",
        }
    }
}

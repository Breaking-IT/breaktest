//! The plan data, version 3: what a TypeScript project's configuration resolves to, what a
//! packed project holds and what the importers build.
//!
//! Field names are the keys of the data (camelCase), unknown keys are rejected, and the JSON
//! Schema (`schemas/plan.schema.json`) and the `native.d.ts` declarations are generated from
//! these types.

use crate::duration::Dur;
use indexmap::IndexMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

mod assert;
mod data;
mod extract;
mod flow;
mod http;
mod request;
mod retry;
mod workload;

pub use assert::*;
pub use data::*;
pub use extract::*;
pub use flow::*;
pub use http::*;
pub use request::*;
pub use retry::*;
pub use workload::*;

pub type Map<V> = IndexMap<String, V>;

/// A test plan: how many users do what (tests), against what (profiles), and what they do
/// (flows).
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Plan {
    /// Format version. This is version 3.
    pub version: u32,
    /// Project display name.
    pub name: String,
    /// Optional project description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Optional reproducible per-user seed for native flow choices and random functions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    /// Tests: how many users run which flows, and how. `bt run --test` picks one.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub tests: Map<LoadTest>,
    /// Environments: HTTP settings, headers and variables. A test picks one; validation uses
    /// the flow's, or the default one.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub profiles: Map<Profile>,
    /// What flows share: header sets and transactions.
    #[serde(default, skip_serializing_if = "Shared::is_empty")]
    pub shared: Shared,
    /// Compiled virtual-user flows, keyed by id.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub flows: Map<Flow>,
}

/// Header sets and transactions shared by compiled flows.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Shared {
    /// Named sets of headers a request pulls in with `useHeaders`.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub headers: Map<Map<String>>,
    /// Reusable steps run by `call`; recursion is rejected.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub transactions: Map<Fragment>,
}

impl Shared {
    pub fn is_empty(&self) -> bool {
        self.headers.is_empty() && self.transactions.is_empty()
    }
}

fn yes() -> bool {
    true
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// An environment: where requests go and with what. Profiles stand alone; one does not
/// inherit from another.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Profile {
    /// The profile used when a test names none, and for validation runs.
    #[serde(default, skip_serializing_if = "is_false")]
    pub default: bool,
    /// HTTP settings used when sending requests.
    #[serde(default, skip_serializing_if = "HttpSettings::is_empty")]
    pub http: HttpSettings,
    /// Headers sent with every request.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub headers: Map<String>,
    /// Give every user a cookie jar. Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cookies: Option<bool>,
    /// Variables of this environment. They are set after the values of `files` and win
    /// from them.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub variables: Map<Scalar>,
    /// Files of this environment, relative to the plan file. A `.json` or `.xml` file holds
    /// values that become variables when a user starts; a `.csv` file is a
    /// data source that gives every iteration its next row.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<ProfileFile>,
    /// Additional project files to include in packed projects without loading them as variables.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assets: Vec<String>,
}

/// A file of a profile: its path, or a CSV file with the options of the `csv` step.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ProfileFile {
    /// The extension says what it is: `.json` and `.xml` hold values (nested ones are named by
    /// their path, as `db.host`); `.csv` holds rows, the first names the columns.
    Path(String),
    /// A CSV file (whatever its extension) with `sharing`, `onEnd`, `order` and the other
    /// options of the `csv` step.
    Csv(Csv),
    /// JSON, YAML or XML records that advance once per iteration.
    Records(RecordFile),
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecordFile {
    pub records: String,
    pub sharing: Option<CsvSharing>,
    pub order: Option<CsvOrder>,
    pub seed: Option<u64>,
    pub on_end: Option<CsvEnd>,
}

impl ProfileFile {
    /// The path as written.
    pub fn path(&self) -> &str {
        match self {
            ProfileFile::Path(path) => path,
            ProfileFile::Csv(csv) => &csv.file,
            ProfileFile::Records(file) => &file.records,
        }
    }

    /// The CSV source this entry is, if it is one: the mapping form, or a `.csv` path.
    pub fn csv(&self) -> Option<Csv> {
        match self {
            ProfileFile::Csv(csv) => Some(csv.clone()),
            ProfileFile::Path(path)
                if crate::values::kind(path) == Some(crate::values::Kind::Csv) =>
            {
                Some(Csv {
                    file: path.clone(),
                    header: None,
                    quoted: None,
                    order: None,
                    seed: None,
                    variables: Vec::new(),
                    delimiter: None,
                    sharing: None,
                    on_end: None,
                })
            }
            ProfileFile::Path(_) | ProfileFile::Records(_) => None,
        }
    }
}

/// Profile settings a flow replaces, whichever profile runs.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Overrides {
    /// HTTP settings used when sending requests.
    #[serde(default, skip_serializing_if = "HttpSettings::is_empty")]
    pub http: HttpSettings,
    /// Headers added to, or replacing, the profile's.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub headers: Map<String>,
    /// Variables added to, or replacing, the profile's.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub variables: Map<Scalar>,
}

impl Overrides {
    pub fn is_empty(&self) -> bool {
        self.http.is_empty() && self.headers.is_empty() && self.variables.is_empty()
    }
}

/// The settings a flow runs with: the chosen profile with the flow's overrides on top.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Effective {
    pub http: HttpSettings,
    pub headers: Map<String>,
    pub variables: Map<Scalar>,
    pub cookies: bool,
}

impl Plan {
    /// The profile with `default: true`, or the only one.
    pub fn default_profile(&self) -> Option<&str> {
        self.profiles
            .iter()
            .find(|(_, p)| p.default)
            .map(|(name, _)| name.as_str())
            .or_else(|| {
                if self.profiles.len() == 1 {
                    self.profiles.keys().next().map(String::as_str)
                } else {
                    None
                }
            })
    }

    /// Settings for `flow` when `profile` runs; built-in settings when the profile is absent.
    pub fn effective(&self, profile: Option<&str>, flow: Option<&Flow>) -> Effective {
        let base = profile.and_then(|name| self.profiles.get(name));
        let mut out = match base {
            Some(p) => Effective {
                http: p.http.clone(),
                headers: p.headers.clone(),
                variables: p.variables.clone(),
                cookies: p.cookies.unwrap_or(true),
            },
            None => Effective {
                cookies: true,
                ..Default::default()
            },
        };
        if let Some(overrides) = flow.and_then(|f| f.overrides.as_ref()) {
            out.http = overrides.http.over(&out.http);
            for (name, value) in &overrides.headers {
                // Header names are case-insensitive: an override replaces the profile's spelling.
                out.headers
                    .retain(|known, _| !known.eq_ignore_ascii_case(name));
                out.headers.insert(name.clone(), value.clone());
            }
            out.variables.extend(
                overrides
                    .variables
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone())),
            );
        }
        out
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
    /// Display name; the id is used when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Profile for validation runs of this flow (default: the default profile). Load tests
    /// ignore it: there the test decides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// After a failed request, sample or script step: `stop` (default) ends the iteration,
    /// `continue` goes on with the next step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_error: Option<OnError>,
    /// Profile settings this flow replaces, whichever profile runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overrides: Option<Overrides>,
    /// Once per virtual user, before the first iteration.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub setup: Vec<Step>,
    /// Once per virtual user, including graceful stop or duration expiry.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub teardown: Vec<Step>,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}

impl Flow {
    pub fn empty() -> Flow {
        Flow {
            name: None,
            profile: None,
            on_error: None,
            overrides: None,
            setup: Vec::new(),
            teardown: Vec::new(),
            steps: Vec::new(),
        }
    }
}

/// A reusable list of native steps.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Fragment {
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}

/// One thing a user does. An object with a single key, for example `{ request: {...} }`.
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
    RecordSample(RecordedSample),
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

/// One thing a user does. An object with a single key, for example `{ request: {...} }`.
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
    RecordSample(RecordedSample),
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
    /// Run this step when true (the default).
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    enabled: bool,
    #[serde(flatten)]
    body: StepBody,
}
fn is_true(value: &bool) -> bool {
    *value
}

/// The step kinds a plan can write, by key. The deserializer and the "unknown step" error
/// both come from this one table, so the error always lists every kind that is accepted.
macro_rules! step_kinds {
    ($($key:literal => $variant:ident),* $(,)?) => {
        const STEP_KINDS: &[&str] = &[$($key),*];

        /// Reads the value of the step `key`; `None` when `key` is not a step kind.
        fn read_step<'de, A: serde::de::MapAccess<'de>>(
            key: &str,
            map: &mut A,
        ) -> Result<Option<Step>, A::Error> {
            Ok(Some(match key {
                $($key => Step::$variant(map.next_value()?),)*
                _ => return Ok(None),
            }))
        }
    };
}

step_kinds! {
    "request" => Request,
    "transaction" => Transaction,
    "parallel" => Parallel,
    "background" => Background,
    "retry" => Retry,
    "endIfFailed" => EndIfFailed,
    "repeat" => Repeat,
    "while" => While,
    "if" => If,
    "forEach" => ForEach,
    "think" => Think,
    "counter" => Counter,
    "random" => Random,
    "csv" => Csv,
    "set" => Set,
    "call" => Call,
    "group" => Group,
    "once" => Once,
    "percent" => Percent,
    "choose" => Choose,
    "timeBox" => TimeBox,
    "stop" => Stop,
    "sample" => Sample,
    "recordSample" => RecordSample,
    "script" => Script,
    "throttle" => Throttle,
}

impl<'de> Deserialize<'de> for Step {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Step;
            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("one step with optional enabled flag")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Step, A::Error> {
                let mut enabled = None;
                let mut step = None;
                while let Some(key) = map.next_key::<String>()? {
                    if key == "enabled" {
                        if enabled.is_some() {
                            return Err(serde::de::Error::duplicate_field("enabled"));
                        }
                        enabled = Some(map.next_value::<bool>()?);
                        continue;
                    }
                    if step.is_some() {
                        return Err(serde::de::Error::custom(
                            "a step must contain exactly one element",
                        ));
                    }
                    step = Some(match read_step(&key, &mut map)? {
                        Some(step) => step,
                        None => {
                            return Err(serde::de::Error::unknown_variant(&key, STEP_KINDS));
                        }
                    });
                }
                let step =
                    step.ok_or_else(|| serde::de::Error::custom("a step must contain an element"))?;
                Ok(if enabled.unwrap_or(true) {
                    step
                } else {
                    Step::Disabled(Box::new(step))
                })
            }
        }
        deserializer.deserialize_map(Visitor)
    }
}
impl Serialize for Step {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (enabled, step) = match self {
            Step::Disabled(inner) => (false, inner.as_ref()),
            other => (true, other),
        };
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
            Step::Stop(value) => StepBody::Stop(*value),
            Step::Sample(value) => StepBody::Sample(value.clone()),
            Step::RecordSample(value) => StepBody::RecordSample(value.clone()),
            Step::Script(value) => StepBody::Script(value.clone()),
            Step::Throttle(value) => StepBody::Throttle(value.clone()),
            Step::Disabled(_) => return Err(serde::ser::Error::custom("nested disabled wrappers")),
        };
        EnabledStep { enabled, body }.serialize(serializer)
    }
}
impl JsonSchema for Step {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Step".into()
    }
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
            Step::RecordSample(_) => "recordSample",
            Step::Script(_) => "script",
            Step::Throttle(_) => "throttle",
        }
    }
}

#[cfg(test)]
mod step_kind_tests {
    use super::*;

    #[test]
    fn the_unknown_step_error_lists_every_accepted_kind() {
        let message = serde_json::from_value::<Step>(serde_json::json!({"nonsense": {}}))
            .unwrap_err()
            .to_string();
        assert!(message.contains("unknown variant `nonsense`"), "{message}");
        for kind in [
            "call",
            "group",
            "once",
            "percent",
            "choose",
            "timeBox",
            "stop",
            "sample",
            "recordSample",
            "request",
            "transaction",
            "parallel",
            "script",
            "throttle",
        ] {
            assert!(
                STEP_KINDS.contains(&kind),
                "{kind} is missing from the table"
            );
            assert!(message.contains(&format!("`{kind}`")), "{message}");
        }
        assert_eq!(STEP_KINDS.len(), 26);
    }

    #[test]
    fn every_listed_kind_is_read_as_a_step() {
        for kind in STEP_KINDS {
            let message = serde_json::from_value::<Step>(serde_json::json!({ *kind: 0 }))
                .err()
                .map(|e| e.to_string())
                .unwrap_or_default();
            assert!(!message.contains("unknown variant"), "{kind}: {message}");
        }
    }
}

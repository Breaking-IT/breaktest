//! The import representation: the step tree the importers (HAR, curl, JMX) build and the
//! emitter prints as TypeScript. It is not what runs: a running flow is a `"use flow"` script
//! (`bt_plan::model::Flow`). The leaves (requests, extractors, checks, pauses, CSV sources,
//! workloads, profiles) are the plan model's own types, so what an importer writes into them
//! means what it means in TypeScript.
//!
//! Importers build a plan as JSON data, in this shape, and [`decode`] reads it: unknown keys
//! are rejected, with the place in the data that does not fit. The emitter [`check`]s the
//! requests before it prints them.

mod check;
pub mod condition;

pub use check::{Problem, check};

use bt_plan::duration::Dur;
use bt_plan::model::{
    Auth, BackgroundEnd, BackgroundError, BackgroundFinal, Csv, IfRunning, LoadTest, Map, OnError,
    Overrides, Profile, Range, RateScope, Request, Scalar, ScriptRef, Think,
};
use serde::{Deserialize, Serialize};

/// A plan as an importer builds it: the plan data with flows made of steps, and shared steps.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Plan {
    /// Format version, 3.
    pub version: u32,
    /// Project display name.
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub seed: Option<u64>,
    #[serde(default)]
    pub tests: Map<LoadTest>,
    #[serde(default)]
    pub profiles: Map<Profile>,
    #[serde(default)]
    pub shared: Shared,
    #[serde(default)]
    pub flows: Map<Flow>,
}

/// Reads plan data an importer built into the import representation.
pub fn decode(plan: &serde_json::Value) -> Result<Plan, crate::Error> {
    Ok(bt_plan::json::decode(plan)?)
}

/// What the flows of an import share: header sets, and steps run by `call`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Shared {
    /// Named sets of headers a request pulls in with `useHeaders`.
    #[serde(default)]
    pub headers: Map<Map<String>>,
    /// Reusable steps run by `call` (a JMeter Test Fragment or Module Controller target).
    #[serde(default)]
    pub transactions: Map<Fragment>,
}

/// A flow as steps.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Flow {
    /// Clear the cookie jar at the start of every iteration.
    #[serde(default)]
    pub clear_cookies: bool,
    /// Display name; the id is used when absent.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub on_error: Option<OnError>,
    #[serde(default)]
    pub overrides: Option<Overrides>,
    /// Once per virtual user, before the first iteration.
    #[serde(default)]
    pub setup: Vec<Step>,
    /// Once per virtual user, at its end.
    #[serde(default)]
    pub teardown: Vec<Step>,
    /// An iteration.
    pub steps: Vec<Step>,
}

/// A reusable list of steps.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Fragment {
    pub steps: Vec<Step>,
}

/// UDP or WebSocket sampler options, plus whether the outgoing payload is written as hex.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Udp {
    pub options: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    pub hex_payload: bool,
}

/// One thing a user does. In the data an object with a single key, for example
/// `{ "request": {...} }`, and optionally `"enabled": false`.
#[derive(Debug, Clone)]
pub enum Step {
    /// Kept for the reader, but not run: an element the import leaves out.
    Disabled(Box<Step>),
    /// Send an HTTP request.
    Request(Request),
    UdpSend(Udp),
    UdpReceive(Udp),
    /// WebSocket steps: their options as the `vu.ws*` calls take them.
    WsConnect(Udp),
    WsSend(Udp),
    WsReceive(Udp),
    WsClose(Udp),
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
    /// Register credentials for the user's later requests under their URLs (`vu.auth.add`).
    Auth(Vec<Auth>),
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
    /// Run shared steps.
    Call(String),
    /// Pass at most at a rate.
    Throttle(Throttle),
}

/// The step kinds by key. The deserializer and the "unknown step" error both come from this
/// one table, so the error always lists every kind that is accepted.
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

        impl Step {
            /// The step's key in the data.
            pub fn kind(&self) -> &'static str {
                match self {
                    Step::Disabled(inner) => inner.kind(),
                    $(Step::$variant(_) => $key,)*
                }
            }
        }
    };
}

step_kinds! {
    "request" => Request,
    "udpSend" => UdpSend,
    "udpReceive" => UdpReceive,
    "wsConnect" => WsConnect,
    "wsSend" => WsSend,
    "wsReceive" => WsReceive,
    "wsClose" => WsClose,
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
    "auth" => Auth,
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

impl Step {
    /// The steps inside this one, with their place under it in the data, in the data's order.
    pub fn blocks(&self) -> Vec<(&'static str, &[Step])> {
        match self {
            Step::Disabled(inner) => inner.blocks(),
            Step::Once(steps) => vec![("", steps)],
            Step::Choose(c) => c
                .options
                .iter()
                .map(|o| ("steps", o.steps.as_slice()))
                .collect(),
            Step::If(c) => vec![("then", &c.then), ("else", &c.otherwise)],
            Step::Group(s) => vec![("steps", &s.steps)],
            Step::Percent(s) => vec![("steps", &s.steps)],
            Step::TimeBox(s) => vec![("steps", &s.steps)],
            Step::Transaction(s) => vec![("steps", &s.steps)],
            Step::Parallel(s) => vec![("steps", &s.steps)],
            Step::Background(s) => vec![("steps", &s.steps)],
            Step::Retry(s) => vec![("steps", &s.steps)],
            Step::Repeat(s) => vec![("steps", &s.steps)],
            Step::While(s) => vec![("steps", &s.steps)],
            Step::ForEach(s) => vec![("steps", &s.steps)],
            _ => Vec::new(),
        }
    }

    /// This step and every step inside it, depth first in the data's order, disabled ones too.
    pub fn walk<'a>(&'a self, visit: &mut dyn FnMut(&'a Step)) {
        visit(self);
        if let Step::Disabled(inner) = self {
            return inner.walk(visit);
        }
        for (_, steps) in self.blocks() {
            for step in steps {
                step.walk(visit);
            }
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Transaction {
    #[serde(default)]
    pub timing: Option<String>,
    /// Transaction name shown in the results.
    pub name: String,
    /// Pause before starting this transaction; excluded from its measured duration.
    #[serde(default)]
    pub delay: Option<Think>,
    /// Minimum cycle duration, including delay and execution; wait after recording results.
    #[serde(default)]
    pub pacing: Option<Think>,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Parallel {
    /// Most steps in flight at once. Default 100.
    #[serde(default)]
    pub max_concurrency: Option<u32>,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Repeat {
    /// Variable holding the zero-based loop index.
    #[serde(default)]
    pub index: Option<String>,
    /// A number, or a `${variable}` holding one.
    pub count: Scalar,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct While {
    /// JavaScript expression, for example `vars.get("page") < 5`.
    pub condition: String,
    /// Safety stop. Default 1000.
    #[serde(default)]
    pub max_iterations: Option<u32>,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct If {
    /// JavaScript expression.
    pub condition: String,
    /// Steps taken when the condition is true.
    pub then: Vec<Step>,
    /// Steps taken when the condition is false.
    #[serde(default, rename = "else")]
    pub otherwise: Vec<Step>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ForEach {
    /// The values: a list, or a `${variable}` filled by an extractor with `match: all`.
    #[serde(rename = "in")]
    pub items: ForEachItems,
    /// Variable that holds the current value.
    #[serde(rename = "as")]
    pub variable: String,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum ForEachItems {
    Variable(String),
    List(Vec<Scalar>),
}

/// An untimed named group of steps.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Group {
    /// Label for this group of steps.
    pub name: String,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}

/// Execute the children with this percentage probability on each visit.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Percent {
    /// Percentage in the inclusive range 0..100.
    pub of: f64,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}

/// Select exactly one option each time this controller is visited.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Choose {
    /// How to select a branch.
    pub by: ChoiceMode,
    /// Template compared literally with option `when` values in value mode.
    #[serde(default)]
    pub value: Option<String>,
    /// Branches available for selection.
    pub options: Vec<ChoiceOption>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChoiceMode {
    Weight,
    Random,
    RoundRobin,
    Value,
    /// JMeter switch: decimal child index (out of range selects first), otherwise name/default.
    Switch,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChoiceOption {
    /// Nonnegative relative weight (default 1) in weight mode.
    #[serde(default)]
    pub weight: Option<f64>,
    /// Value selecting this branch in value mode.
    #[serde(default)]
    pub when: Option<String>,
    /// Select this branch when no value matches.
    #[serde(default)]
    pub default: bool,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}

/// Repeat children until the time budget expires, cancelling the current iteration.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TimeBox {
    /// Time budget for repeating the child steps.
    #[serde(rename = "for")]
    pub duration: Dur,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}

/// Steps that run beside the rest of the flow for the same user and its variables, as a
/// browser keeps polling while the user goes on (JMeter's fork controller).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Background {
    /// Name identifying the background work.
    pub name: String,
    /// What happens to it when the iteration that started it ends. Default `stop`.
    #[serde(default)]
    pub on_iteration_end: Option<BackgroundEnd>,
    /// When the step is reached while its earlier start still runs. Default `skip`.
    #[serde(default)]
    pub if_running: Option<IfRunning>,
    /// When one of its requests or samples fails. Default `continue`.
    #[serde(default)]
    pub on_error: Option<BackgroundError>,
    /// When the user ends (end of the test, a stop, or its last iteration). Default `stop`.
    #[serde(default)]
    pub on_test_end: Option<BackgroundFinal>,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}

/// Stop the nearest loop, current iteration, user or whole test.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Stop {
    Iteration,
    User,
    Test,
    Loop,
    Next,
}

/// A timed script that records one request-like sample, including script failures.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScriptSample {
    /// Name of the sample reported by this script.
    pub name: String,
    /// JavaScript executed by this operation.
    pub script: ScriptRef,
}

/// A measurement imported from a recording. Its duration is reported immediately.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecordedSample {
    /// Name shown in sampler results.
    pub name: String,
    /// Reported elapsed time in whole milliseconds.
    pub response_time_ms: u32,
    /// Outcome of the recorded sample.
    pub successful: bool,
    /// Recorded response status.
    pub status: u16,
}

/// Run the steps again when one of them fails, up to `times` more attempts. An attempt ends at
/// its first failure: a request, sample or script step that fails, whatever the
/// workload's `onError` says. After the last failed attempt the workload's `onError` applies.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Retry {
    /// Attempts after the first: `times: 3` runs the steps at most four times.
    pub times: u32,
    /// Pause between attempts: a duration such as `"500ms"`, or `{ min: "200ms", max: "2s" }` for a
    /// random pause in that range. Default: no pause.
    #[serde(default)]
    pub wait: Option<RetryWait>,
    /// Multiply the pause by this after each attempt: with `wait: 1s` and `backoff: 2` the
    /// pauses are 1s, 2s, 4s. At least 1. Default 1.
    #[serde(default)]
    pub backoff: Option<f64>,
    /// Which attempts are results: `all` (default) records each attempt, `last` only the last
    /// one, as if earlier attempts had `report: never`.
    #[serde(default)]
    pub report: Option<RetryReport>,
    /// Child steps executed by this block.
    pub steps: Vec<Step>,
}

/// The pause between attempts.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum RetryWait {
    Fixed(Dur),
    /// Evenly spread between `min` and `max`.
    Random(Range),
}

/// Which attempts of a `retry` are recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RetryReport {
    /// Every attempt's results, each carrying its attempt number.
    #[default]
    All,
    /// Only the last attempt: the one that succeeded, or the final one.
    Last,
}

/// End the iteration, the user or the test when a request, sample or script step of the
/// current iteration has failed so far (Gatling's `exitHereIfFailed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EndIfFailed {
    /// Skip to the user's next iteration.
    Iteration,
    /// Stop the user after its teardown.
    User,
    /// Stop the test; running iterations drain and teardowns run.
    Test,
}

/// Increment a named variable each time this step runs.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Counter {
    /// Variable to assign when this step executes.
    pub variable: String,
    /// Initial value (default 1).
    #[serde(default)]
    pub start: Option<i64>,
    /// Positive increment (default 1).
    #[serde(default)]
    pub step: Option<i64>,
    /// Wrap to start after this inclusive maximum.
    #[serde(default)]
    pub max: Option<i64>,
    /// Independent sequence per virtual user (default true); false shares a sequence.
    #[serde(default)]
    pub per_user: Option<bool>,
    /// Zero-padding pattern, for example `000`.
    #[serde(default)]
    pub format: Option<String>,
    /// Per user only: begin again at `start` in every iteration. JMeter: Counter "Reset
    /// counter on each Thread Group Iteration".
    #[serde(default)]
    pub reset_each_iteration: Option<bool>,
}

/// Uniform random integer in the inclusive range, written to a variable.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RandomVariable {
    /// Variable to assign when this step executes.
    pub variable: String,
    /// Inclusive lower bound.
    pub min: i64,
    /// Inclusive upper bound.
    pub max: i64,
    /// Independent stream per user (default true); false shares one stream.
    #[serde(default)]
    pub per_user: Option<bool>,
    /// Repeatable stream; shared stream assignment depends on scheduling.
    /// Optional reproducible seed; independent from Java/JMeter random sequences.
    #[serde(default)]
    pub seed: Option<u64>,
    /// Zero-padding pattern, for example `000`.
    #[serde(default)]
    pub format: Option<String>,
}

/// Wait so that the users reaching this step pass it at most at a rate. Write `120/min`, or
/// `{ rate: 120/min, scope: user }`. JMeter: a Constant Throughput Timer placed inside a
/// controller.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Throttle {
    Rate(String),
    Full(ThrottleSpec),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThrottleSpec {
    /// Most passes per time, for example `120/min`.
    pub rate: String,
    /// `workload` (default): shared by every user that runs this step. `user`: per user.
    #[serde(default)]
    pub scope: Option<RateScope>,
}

#[cfg(test)]
mod tests {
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
            "wsConnect",
            "wsSend",
            "wsReceive",
            "wsClose",
            "auth",
        ] {
            assert!(
                STEP_KINDS.contains(&kind),
                "{kind} is missing from the table"
            );
            assert!(message.contains(&format!("`{kind}`")), "{message}");
        }
        assert_eq!(STEP_KINDS.len(), 33);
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

    #[test]
    fn a_disabled_step_is_read_as_disabled() {
        let plan = decode(&serde_json::json!({
            "version": 3, "name": "Disabled",
            "flows": {"main": {"steps": [
                {"enabled": false, "transaction": {"name": "Paused", "steps": [{"think": "1s"}]}},
                {"think": "1s", "enabled": true},
            ]}},
        }))
        .unwrap();
        let steps = &plan.flows["main"].steps;
        assert!(matches!(&steps[0], Step::Disabled(inner) if inner.kind() == "transaction"));
        assert!(matches!(steps[1], Step::Think(_)));
    }

    #[test]
    fn step_metadata_rejects_multiple_elements_unknown_fields_and_invalid_flags() {
        for text in [
            r#"{"request":{},"think":"1s"}"#,
            r#"{"request":{},"enabld":false}"#,
            r#"{"think":"1s","enabled":"false"}"#,
            r#"{"enabled":false}"#,
        ] {
            assert!(
                serde_json::from_str::<Step>(text).is_err(),
                "accepted {text}"
            );
        }
    }

    #[test]
    fn decode_says_where_the_data_does_not_fit() {
        let error = decode(&serde_json::json!({
            "version": 3, "name": "Typo",
            "flows": {"main": {"steps": [{"request": {"url": "https://example.com/", "methd": "GET"}}]}},
        }))
        .unwrap_err()
        .to_string();
        assert!(
            error.starts_with("flows.main.steps[0].request.methd: unknown key `methd`"),
            "{error}"
        );
    }
}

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
mod browser;
mod data;
mod extract;
mod flow;
mod http;
mod request;
mod workload;

pub use assert::*;
pub use browser::*;
pub use data::*;
pub use extract::*;
pub use flow::*;
pub use http::*;
pub use request::*;
pub use workload::*;

pub type Map<V> = IndexMap<String, V>;

/// A test plan: how many users do what (tests), against what (profiles), and what they do
/// (flows).
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Plan {
    /// Request tag defaults. Inner scopes override outer scopes by key.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub tags: Map<String>,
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
    /// Ordered substitutions in request sample names during load runs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sampler_name_rewrites: Vec<SamplerNameRewrite>,
    /// Tests: how many users run which flows, and how. `bt run --test` picks one.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub tests: Map<LoadTest>,
    /// Environments: HTTP settings, headers and variables. A test picks one; validation uses
    /// the flow's, or the default one.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub profiles: Map<Profile>,
    /// What flows share: header sets.
    #[serde(default, skip_serializing_if = "Shared::is_empty")]
    pub shared: Shared,
    /// Compiled virtual-user flows, keyed by id.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub flows: Map<Flow>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SamplerNameRewrite {
    /// Regular expression matching part of the recorded name.
    pub pattern: String,
    /// Literal text to substitute for every match.
    pub replacement: String,
}

impl SamplerNameRewrite {
    pub fn compile(&self) -> Result<regex::Regex, String> {
        if self.pattern.is_empty() || self.replacement.trim().is_empty() {
            return Err("supply a pattern and a nonblank replacement".into());
        }
        regex::Regex::new(&self.pattern).map_err(|e| e.to_string())
    }
}

/// Header sets shared by compiled flows.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Shared {
    /// Named sets of headers a request pulls in with `useHeaders`.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub headers: Map<Map<String>>,
}

impl Shared {
    pub fn is_empty(&self) -> bool {
        self.headers.is_empty()
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// An environment: where requests go and with what. Profiles stand alone; one does not
/// inherit from another.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Profile {
    /// Organizes only; `/` nests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// The profile used when a test names none, and for validation runs.
    #[serde(default, skip_serializing_if = "is_false")]
    pub default: bool,
    /// HTTP settings used when sending requests.
    #[serde(default, skip_serializing_if = "HttpSettings::is_empty")]
    pub http: HttpSettings,
    /// Settings of the browser flows' pages.
    #[serde(default, skip_serializing_if = "BrowserSettings::is_empty")]
    pub browser: BrowserSettings,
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

/// A file of a profile: its path, or a CSV file with its reading options.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ProfileFile {
    /// The extension says what it is: `.json` and `.xml` hold values (nested ones are named by
    /// their path, as `db.host`); `.csv` holds rows, the first names the columns.
    Path(String),
    /// A CSV file (whatever its extension) with `sharing`, `onEnd`, `order` and the other
    /// reading options.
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
    /// A new record every `iteration` (default), or one kept for the user's whole life.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advance: Option<CsvAdvance>,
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
                    advance: None,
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
    /// Browser settings used by the flow's pages; what is set replaces the profile's.
    #[serde(default, skip_serializing_if = "BrowserSettings::is_empty")]
    pub browser: BrowserSettings,
    /// Headers added to, or replacing, the profile's.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub headers: Map<String>,
    /// Variables added to, or replacing, the profile's.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub variables: Map<Scalar>,
}

impl Overrides {
    pub fn is_empty(&self) -> bool {
        self.http.is_empty()
            && self.browser.is_empty()
            && self.headers.is_empty()
            && self.variables.is_empty()
    }
}

/// The settings a flow runs with: the chosen profile with the flow's overrides on top.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Effective {
    pub http: HttpSettings,
    pub browser: BrowserSettings,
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
                browser: p.browser.clone(),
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
            out.browser = overrides.browser.over(&out.browser);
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

/// A virtual-user flow as it runs: a TypeScript flow compiled to one `"use flow"` script. The
/// script's `main(vu)` is an iteration; the flow's `setup` and `teardown` options, when it has
/// them, are functions of the same script.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Flow {
    /// Request tag defaults. Inner scopes override outer scopes by key.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub tags: Map<String>,
    /// Display name; the id is used when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Profile for validation runs of this flow (default: the default profile). Load tests
    /// ignore it: there the test decides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// After a failed request or script: `stop` (default) ends the iteration, `continue` goes
    /// on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_error: Option<OnError>,
    /// Start each closed-model iteration with a fresh virtual user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_user_each_iteration: Option<bool>,
    /// The flow drives a real browser through `vu.page()`: a run of it needs a Playwright
    /// browser server. Set by the TypeScript compiler when the flow's code calls `page`,
    /// `browserContext` or `browser` on its virtual user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser: Option<bool>,
    /// Profile settings this flow replaces, whichever profile runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overrides: Option<Overrides>,
    /// The flow's script, starting with `"use flow"`: inline, or a project file.
    pub script: ScriptRef,
}

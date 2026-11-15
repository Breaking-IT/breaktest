//! The plan compiled once into what the engine runs: includes resolved, `${...}` parsed,
//! headers merged, regular expressions and JSONPaths built, variables given a slot number.
//! A program is immutable and shared by every virtual user on every worker thread.

use bt_plan::load::Loaded;
use bt_plan::model as m;
use bt_plan::template::{self, Segment};
use bytes::Bytes;
use http::{HeaderName, Method};
use indexmap::IndexMap;
use serde_json_path::JsonPath;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

mod request;
mod flow;
mod extract;
mod assert;
mod data;
mod condition;
pub use condition::*;
mod workload;
mod retry;
pub use retry::*;

pub use request::*;
pub use flow::*;
pub use extract::*;
pub use assert::*;
pub use data::*;
pub use workload::*;

pub struct Program {
    pub name: String,
    pub params: std::collections::HashMap<String, String>,
    /// Variable name per slot.
    pub vars: Vec<String>,
    pub flows: IndexMap<String, Flow>,
    pub fragments: IndexMap<String, Vec<Node>>,
    pub seed: Option<u64>,
    pub profiles: IndexMap<String, Profile>,
    pub default_profile: Option<String>,
    pub tests: IndexMap<String, LoadTest>,
    pub cookies: bool,
    pub connect_timeout: Duration,
    pub response_timeout: Duration,
    pub http_version: m::HttpVersion,
    /// Number of CSV sources, for per-user cursors.
    pub csv_sources: usize,
    /// Number of per-user rate limits, for each user's next turn.
    pub user_turns: usize,
    /// Whether any flow has a `background` step: users then drive background branches.
    pub background: bool,
    /// Whether any flow has a `retry` step: failures then end the attempt they happen in.
    pub retry: bool,
    /// Whether any flow has an `endIfFailed` step: users then note failures per iteration.
    pub end_if_failed: bool,
    /// Proxy, fixed host addresses, source address, keep-alive and cache.
    pub http: Arc<crate::settings::HttpSettings>,
    /// Credentials by URL prefix, first match wins.
    pub auth: Vec<AuthRule>,
    /// Certificate chain and key files for mutual TLS.
    pub client_certificate: Option<(std::path::PathBuf, std::path::PathBuf)>,
    /// Every script of the plan; steps refer to them by index.
    pub scripts: Vec<crate::script::Source>,
    /// Slot per variable name, for scripts.
    pub slots: std::collections::HashMap<String, usize>,
    /// Where scripts' `files.*` paths start: the plan's folder.
    pub script_dir: std::path::PathBuf,
    /// Longest one script call may run.
    pub script_timeout: Duration,
}

#[derive(Default)]
pub struct Profile {
    /// Variables the profile sets when a user starts, as (slot, value): the values of its
    /// files first, then its own variables.
    pub values: Vec<(usize, Tpl)>,
    /// Its CSV files: every iteration of a user under this profile reads the next row of each.
    pub data: Vec<CsvSource>,
}

pub struct AuthRule {
    pub prefix: Tpl,
    pub username: Tpl,
    pub password: Tpl,
    pub digest: bool,
}

pub struct Flow {
    pub setup: Vec<Node>,
    pub teardown: Vec<Node>,
    pub name: String,
    pub steps: Vec<Node>,
}

impl Delay {
    pub fn pick(&self, rng: &mut fastrand::Rng) -> Duration {
        match *self {
            Delay::Fixed(d) => d,
            Delay::Random(min, max) => min + (max - min).mul_f64(rng.f64()),
            Delay::Gaussian(min, max) => {
                // The middle of the range, three standard deviations to either end, cut off there.
                let normal = (-2.0 * (1.0 - rng.f64()).ln()).sqrt() * (std::f64::consts::TAU * rng.f64()).cos();
                min + (max - min).mul_f64((0.5 + normal / 6.0).clamp(0.0, 1.0))
            }
        }
    }
}

/// Text with variable references, ready to fill in.
#[derive(Clone, Default)]
pub struct Tpl(pub Vec<Seg>);

#[derive(Clone)]
pub enum Seg {
    Text(Box<str>),
    Var(usize),
    /// A built-in function; its arguments are filled in first.
    Call(crate::functions::Function, Vec<Tpl>),
    /// A JavaScript expression: the index of its compiled script.
    Expr(usize),
}

impl Tpl {
    pub fn literal(text: &str) -> Tpl {
        Tpl(vec![Seg::Text(text.into())])
    }

    /// Fills in the variables. A variable that is not set stays as `${name}`, so the gap shows
    /// up in the request instead of silently becoming empty. Function calls and expressions
    /// need the user they run for: use `User::render`, which handles every kind.
    pub fn render_into(&self, vars: &[Option<String>], names: &[String], out: &mut String) {
        for seg in &self.0 {
            Self::segment_into(seg, vars, names, out);
        }
    }

    /// One text or variable segment; function calls and expressions write nothing here.
    pub fn segment_into(seg: &Seg, vars: &[Option<String>], names: &[String], out: &mut String) {
        match seg {
            Seg::Text(text) => out.push_str(text),
            Seg::Var(slot) => match &vars[*slot] {
                Some(value) => out.push_str(value),
                None => {
                    out.push_str("${");
                    out.push_str(&names[*slot]);
                    out.push('}');
                }
            },
            Seg::Call(..) | Seg::Expr(_) => {}
        }
    }

    /// Whether filling this in needs more than the variables.
    pub fn is_dynamic(&self) -> bool {
        self.0.iter().any(|s| matches!(s, Seg::Call(..) | Seg::Expr(_)))
    }

    pub fn render(&self, vars: &[Option<String>], names: &[String]) -> String {
        let mut out = String::new();
        self.render_into(vars, names, &mut out);
        out
    }

    pub fn is_static(&self) -> bool {
        self.0.iter().all(|s| matches!(s, Seg::Text(_)))
    }
}

struct Compiler<'a> {
    routes: Vec<Arc<crate::settings::HttpSettings>>,
    loaded: &'a Loaded,
    plan: &'a m::Plan,
    slots: IndexMap<String, usize>,
    csv_sources: usize,
    scripts: Vec<crate::script::Source>,
    errors: Vec<String>,
    /// Per-user rate limits handed out so far.
    user_turns: usize,
    background: bool,
    retry: bool,
    end_if_failed: bool,
}

/// Compiles a plan that passed `bt check`. Errors here are features the engine does not
/// run yet, or values that only fail when built (a JSONPath, a header name).
pub fn compile(loaded: &Loaded) -> Result<Program, Vec<String>> {
    let Some(plan) = &loaded.plan else { return Err(vec!["the plan could not be read".into()]) };
    let mut c = Compiler { routes: Vec::new(), loaded, plan, slots: IndexMap::new(), csv_sources: 0, scripts: Vec::new(), errors: Vec::new(), user_turns: 0, background: false, retry: false, end_if_failed: false };

    let mut profiles = IndexMap::new();
    for (name, profile) in &plan.profiles {
        let mut compiled = Profile::default();
        for entry in &profile.files {
            if let Some(csv) = entry.csv() {
                compiled.data.extend(c.csv(0, &csv));
                continue;
            }
            let path = loaded.dir_of(0).join(entry.path());
            match bt_plan::values::read(&path) {
                // File values are plain text: `${...}` in them is not filled in.
                Ok(values) => compiled.values.extend(values.iter().map(|(key, value)| (c.slot(key), Tpl::literal(value)))),
                Err(reason) => c.errors.push(format!("profile file {} {reason}", path.display())),
            }
        }
        compiled.values.extend(profile.variables.iter().map(|(key, value)| (c.slot(key), c.tpl(&value.as_text()))));
        profiles.insert(name.clone(), compiled);
    }
    let default_profile = plan.profiles.iter().find(|(_, p)| p.default).map(|(n, _)| n.clone()).or_else(|| if plan.profiles.len() == 1 { plan.profiles.keys().next().cloned() } else { None });

    let mut flows = IndexMap::new();
    for (id, flow) in &plan.flows {
        let steps = c.steps(0, &flow.steps, &format!("flow `{id}`"), &["flows".into(), id.clone(), "steps".into()]);
        let setup = c.steps(0, &flow.setup, id, &["flows".into(), id.clone(), "setup".into()]);
        let teardown = c.steps(0, &flow.teardown, id, &["flows".into(), id.clone(), "teardown".into()]);
        flows.insert(id.clone(), Flow { name: flow.name.clone().unwrap_or_else(|| id.clone()), setup, teardown, steps });
    }

    let fragments = plan.fragments.iter().map(|(id, f)| (id.clone(), c.steps(0, &f.steps, id, &["fragments".into(),id.clone(),"steps".into()]))).collect();
    let mut tests = IndexMap::new();
    for (id, test) in &plan.tests {
        let workloads = test.workloads.iter().map(|w| c.workload(w)).collect();
        tests.insert(id.clone(), LoadTest { enabled: test.enabled, sequence: test.order == Some(m::Order::Sequence), workloads, setup: test.setup.clone(), teardown: test.teardown.clone() });
    }

    let http = &plan.defaults.http;
    let settings = c.http_settings();
    let auth: Vec<AuthRule> = http.auth.iter().map(|a| AuthRule { prefix: c.tpl(&a.url), username: c.tpl(&a.username), password: c.tpl(&a.password), digest: a.mechanism == Some(m::AuthMechanism::Digest) }).collect();
    let client_certificate = http.client_certificate.as_ref().map(|cert| (loaded.dir_of(0).join(&cert.cert), loaded.dir_of(0).join(&cert.key)));
    if !c.errors.is_empty() {
        return Err(c.errors);
    }
    Ok(Program {
        name: plan.name.clone(),
        http: Arc::new(settings),
        auth,
        client_certificate,
        vars: c.slots.keys().cloned().collect(),
        slots: c.slots.iter().map(|(name, slot)| (name.clone(), *slot)).collect(),
        scripts: c.scripts,
        script_dir: loaded.dir_of(0),
        script_timeout: plan.defaults.scripts.timeout.map(|d| d.0).unwrap_or(Duration::from_secs(5)),
        flows,
        fragments,
        seed: plan.seed,
        profiles,
        default_profile,
        tests,
        cookies: plan.defaults.cookies.enabled,
        connect_timeout: plan.defaults.http.connect_timeout.map(|d| d.0).unwrap_or(Duration::from_secs(10)),
        response_timeout: plan.defaults.http.response_timeout.map(|d| d.0).unwrap_or(Duration::from_secs(60)),
        http_version: plan.defaults.http.version.unwrap_or(m::HttpVersion::Auto),
        params: Default::default(),
        csv_sources: if c.csv_sources == 0 { 0 } else { c.csv_sources + 1 },
        user_turns: c.user_turns,
        background: c.background,
        retry: c.retry,
        end_if_failed: c.end_if_failed,
    })
}

impl Compiler<'_> {
    fn slot(&mut self, name: &str) -> usize {
        let next = self.slots.len();
        *self.slots.entry(name.to_owned()).or_insert(next)
    }

    fn tpl(&mut self, text: &str) -> Tpl {
        match template::parse(text) {
            Ok(segments) => self.segments(segments),
            Err(message) => {
                self.errors.push(message);
                Tpl::default()
            }
        }
    }

    fn segments(&mut self, segments: Vec<Segment>) -> Tpl {
        Tpl(segments
            .into_iter()
            .map(|s| match s {
                Segment::Text(text) => Seg::Text(text.into()),
                Segment::Variable(name) => Seg::Var(self.slot(&name)),
                Segment::Call { name, arguments } => match crate::functions::lookup(&name) {
                    Some(function) => Seg::Call(function, arguments.into_iter().map(|a| self.segments(a)).collect()),
                    None => {
                        self.errors.push(format!("`{name}` is not a function"));
                        Seg::Text("".into())
                    }
                },
                Segment::Expression(code) => {
                    self.scripts.push(crate::script::Source { name: format!("expression `{}`", code.trim()), code, kind: crate::script::Kind::Value });
                    Seg::Expr(self.scripts.len() - 1)
                }
            })
            .collect())
    }

    /// Registers a script and returns its index.
    fn script(&mut self, file: usize, script: &m::ScriptRef) -> Option<usize> {
        let (name, code) = match (&script.file, &script.inline) {
            (Some(relative), _) => {
                let path = self.loaded.dir_of(file).join(relative);
                match bt_plan::archive::read_to_string(&path) {
                    Ok(code) => (relative.clone(), code),
                    Err(e) => {
                        self.errors.push(format!("cannot read script {}: {e}", path.display()));
                        return None;
                    }
                }
            }
            (None, Some(code)) => (format!("inline script {}", self.scripts.len() + 1), code.clone()),
            (None, None) => return None,
        };
        // A file used in several places is compiled once.
        if let Some(existing) = self.scripts.iter().position(|s| s.name == name && s.code == code) {
            return Some(existing);
        }
        self.scripts.push(crate::script::Source { name, code, kind: crate::script::Kind::Body });
        Some(self.scripts.len() - 1)
    }

    fn jsonpath(&mut self, text: &str) -> Option<JsonPath> {
        match JsonPath::parse(text) {
            Ok(path) => Some(path),
            Err(e) => {
                self.errors.push(format!("`{text}` is not a valid JSONPath: {e}"));
                None
            }
        }
    }
}

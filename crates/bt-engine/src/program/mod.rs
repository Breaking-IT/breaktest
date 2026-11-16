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
    /// Validation runs skip think time, delays and pacing unless this is set.
    pub think_time: bool,
    /// Variable name per slot.
    pub vars: Vec<String>,
    pub flows: IndexMap<String, Flow>,
    pub fragments: IndexMap<String, Vec<Node>>,
    pub seed: Option<u64>,
    /// The profiles the flows of this program run under.
    pub profiles: IndexMap<String, Profile>,
    /// The profile of the run: the one asked for, the test's, or the default one.
    pub profile: Option<String>,
    /// The plan's default profile: what a test that names none runs with.
    pub default_profile: Option<String>,
    /// What the program was compiled for: a test's profile is only right for that test.
    pub compiled_for: Option<String>,
    pub tests: IndexMap<String, LoadTest>,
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
    /// Proxy, fixed host addresses, source address and keep-alive.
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

#[derive(Clone)]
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
    /// The profile its users run under.
    pub profile: Option<String>,
    /// Variables the flow's overrides set, after the profile's.
    pub variables: Vec<(usize, Tpl)>,
    pub cookies: bool,
    /// What a failed step does to the iteration.
    pub on_error: OnError,
}

/// What a plan is compiled for.
#[derive(Default, Clone, Copy)]
pub struct Target<'a> {
    /// The test that will run; its profile is used unless `profile` is given.
    pub test: Option<&'a str>,
    /// Profile for every flow, whatever the test or the flows say.
    pub profile: Option<&'a str>,
    /// A validation run: every flow runs under its own `profile`, or the default one.
    pub validate: bool,
}

/// What a profile that sets no timeout gets.
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
pub(crate) const RESPONSE_TIMEOUT: Duration = Duration::from_secs(60);

/// Settings of one flow, as requests are compiled with them.
pub(crate) struct Context {
    pub settings: m::Effective,
    pub route: Arc<crate::settings::HttpSettings>,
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
    /// Settings per flow; `contexts[0]` is the run's profile without overrides.
    contexts: Vec<Context>,
    /// The context of the flow being compiled.
    context: usize,
    /// Whether any step runs requests in parallel.
    concurrent: bool,
    /// Shared transactions to compile, with the context they are called in.
    calls: Vec<(String, usize)>,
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

/// Compiles a plan that passed `bt check`, to run under the default profile. Use
/// [`compile_for`] for a test that names a profile, a validation run or `--profile`.
pub fn compile(loaded: &Loaded) -> Result<Program, Vec<String>> {
    compile_for(loaded, &Target::default())
}

/// The key of a shared transaction compiled for a context.
fn call_key(id: &str, context: usize) -> String {
    if context == 0 { id.to_owned() } else { format!("{id}\u{0}{context}") }
}

/// Compiles a plan that passed `bt check`. Errors here are features the engine does not
/// run yet, or values that only fail when built (a JSONPath, a header name).
pub fn compile_for(loaded: &Loaded, target: &Target) -> Result<Program, Vec<String>> {
    let Some(plan) = &loaded.plan else { return Err(vec!["the plan could not be read".into()]) };
    let known = |name: &str| -> Result<(), Vec<String>> {
        if plan.profiles.contains_key(name) { return Ok(()); }
        Err(vec![format!("profile `{name}` does not exist; defined: {}", plan.profiles.keys().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", "))])
    };
    if let Some(profile) = target.profile { known(profile)?; }
    let of_test = if target.validate { None } else { target.test.and_then(|name| plan.tests.get(name)).and_then(|test| test.profile.as_deref()) };
    let run_profile = target.profile.or(of_test).or(plan.default_profile());
    if let Some(profile) = run_profile { known(profile)?; }
    // A plan with profiles never runs without one: the built-in settings have no base URL,
    // and nobody chose them.
    let none_chosen = |what: &str| vec![format!("{what} has no profile: the plan has several and none is marked `default: true`; mark one, name a `profile`, or pass --profile")];
    if !plan.profiles.is_empty() && run_profile.is_none() {
        if !target.validate {
            return Err(none_chosen(&target.test.map_or("the run".to_owned(), |test| format!("test `{test}`"))));
        }
        if let Some((id, _)) = plan.flows.iter().find(|(_, flow)| flow.profile.is_none()) {
            return Err(none_chosen(&format!("flow `{id}`")));
        }
    }
    fn parallel(steps: &[m::Step]) -> bool {
        steps.iter().any(|s| match s {
            m::Step::Parallel(_) => true,
            other => bt_plan::load::child_blocks(other).iter().any(|(_, steps)| parallel(steps)),
        })
    }
    let concurrent = plan.flows.values().any(|f| parallel(&f.setup) || parallel(&f.steps) || parallel(&f.teardown))
        || plan.shared.transactions.values().any(|f| parallel(&f.steps))
        || loaded.fragments.values().any(|(_, f)| parallel(&f.steps));
    let mut c = Compiler { contexts: Vec::new(), context: 0, concurrent, calls: Vec::new(), routes: Vec::new(), loaded, plan, slots: IndexMap::new(), csv_sources: 0, scripts: Vec::new(), errors: Vec::new(), user_turns: 0, background: false, retry: false, end_if_failed: false };
    c.context_for(plan.effective(run_profile, None));

    let mut profiles: IndexMap<String, Profile> = IndexMap::new();
    let mut flows = IndexMap::new();
    for (id, flow) in &plan.flows {
        // A validation run tries a flow out under its own profile; a load test decides itself.
        let profile = if target.validate && target.profile.is_none() { flow.profile.as_deref().filter(|name| plan.profiles.contains_key(*name)).or(plan.default_profile()) } else { run_profile };
        if let Some(name) = profile
            && !profiles.contains_key(name)
        {
            let compiled = c.profile(&plan.profiles[name]);
            profiles.insert(name.to_owned(), compiled);
        }
        let settings = plan.effective(profile, Some(flow));
        let cookies = settings.cookies;
        let variables = flow.overrides.iter().flat_map(|o| o.variables.iter()).map(|(key, value)| (c.slot(key), c.tpl(&value.as_text()))).collect();
        c.context = c.context_for(settings);
        let steps = c.steps(0, &flow.steps, &format!("flow `{id}`"), &["flows".into(), id.clone(), "steps".into()]);
        let mut setup = c.steps(0, &flow.setup, id, &["flows".into(), id.clone(), "setup".into()]);
        let mut teardown = c.steps(0, &flow.teardown, id, &["flows".into(), id.clone(), "teardown".into()]);
        if steps.iter().any(|n| matches!(n, Node::JsFlow(_))) {
            let mut js_setup = c.steps(0, &flow.steps, id, &["flows".into(), id.clone(), "setup".into()]);
            js_setup.retain(|n| matches!(n, Node::JsFlow(_)));
            for n in &mut js_setup { if let Node::JsFlow(f)=n { f.phase="setup"; } }
            setup.extend(js_setup);
            let mut js_teardown = c.steps(0, &flow.steps, id, &["flows".into(), id.clone(), "teardown".into()]);
            js_teardown.retain(|n| matches!(n, Node::JsFlow(_)));
            for n in &mut js_teardown { if let Node::JsFlow(f)=n { f.phase="teardown"; } }
            teardown.extend(js_teardown);
        }
        let on_error = match flow.on_error.unwrap_or_default() {
            m::OnError::Stop => OnError::NextIteration,
            m::OnError::Continue => OnError::Continue,
        };
        flows.insert(id.clone(), Flow { name: flow.name.clone().unwrap_or_else(|| id.clone()), setup, teardown, steps, profile: profile.map(str::to_owned), variables, cookies, on_error });
    }

    // Every shared transaction under the run's settings, and those called from a flow with
    // other settings once more under these.
    let mut fragments: IndexMap<String, Vec<Node>> = IndexMap::new();
    c.calls.extend(plan.shared.transactions.keys().map(|id| (id.clone(), 0)));
    while let Some((id, context)) = c.calls.pop() {
        let key = call_key(&id, context);
        let Some(fragment) = plan.shared.transactions.get(&id) else { continue };
        if fragments.contains_key(&key) { continue; }
        // Reserved first, so a call cycle (rejected by the checker) cannot loop here.
        fragments.insert(key.clone(), Vec::new());
        c.context = context;
        let steps = c.steps(0, &fragment.steps, &id, &["shared".into(), "transactions".into(), id.clone(), "steps".into()]);
        fragments.insert(key, steps);
    }
    c.context = 0;

    let mut tests = IndexMap::new();
    for (id, test) in &plan.tests {
        let workloads = test.flows.iter().map(|w| c.workload(w, test.duration.0)).collect();
        tests.insert(id.clone(), LoadTest { duration: test.duration.0, profile: test.profile.clone(), sequence: test.order == Some(m::Order::Sequence), workloads, setup: test.setup.clone(), teardown: test.teardown.clone() });
    }

    let base = plan.effective(run_profile, None);
    let http = &base.http;
    let settings = c.contexts[0].route.clone();
    let auth = c.auth(&http.auth);
    let client_certificate = http.client_certificate.as_ref().map(|cert| (loaded.dir_of(0).join(&cert.cert), loaded.dir_of(0).join(&cert.key)));
    let script_timeout = run_profile.and_then(|name| plan.profiles[name].scripts.timeout).map(|d| d.0).unwrap_or(Duration::from_secs(5));
    if !c.errors.is_empty() {
        return Err(c.errors);
    }
    Ok(Program {
        name: plan.name.clone(),
        http: settings,
        auth,
        client_certificate,
        vars: c.slots.keys().cloned().collect(),
        slots: c.slots.iter().map(|(name, slot)| (name.clone(), *slot)).collect(),
        scripts: c.scripts,
        script_dir: loaded.dir_of(0),
        script_timeout,
        flows,
        fragments,
        seed: plan.seed,
        profiles,
        profile: run_profile.map(str::to_owned),
        default_profile: plan.default_profile().map(str::to_owned),
        compiled_for: if target.profile.is_some() || target.validate { None } else { Some(target.test.unwrap_or_default().to_owned()) },
        tests,
        connect_timeout: http.connect_timeout.map(|d| d.0).unwrap_or(CONNECT_TIMEOUT),
        response_timeout: http.response_timeout.map(|d| d.0).unwrap_or(RESPONSE_TIMEOUT),
        http_version: http.version.unwrap_or(m::HttpVersion::Auto),
        params: Default::default(),
        think_time: false,
        csv_sources: if c.csv_sources == 0 { 0 } else { c.csv_sources + 1 },
        user_turns: c.user_turns,
        background: c.background,
        retry: c.retry,
        end_if_failed: c.end_if_failed,
    })
}

impl Compiler<'_> {
    /// The context with these settings, added when new.
    fn context_for(&mut self, settings: m::Effective) -> usize {
        if let Some(index) = self.contexts.iter().position(|known| known.settings == settings) {
            return index;
        }
        let route = self.http_settings(&settings.http);
        // The same connection settings share one route, so users keep one set of connections.
        let route = self.contexts.iter().map(|known| &known.route).find(|known| ***known == route).cloned().unwrap_or_else(|| Arc::new(route));
        self.contexts.push(Context { settings, route });
        self.contexts.len() - 1
    }

    fn auth(&mut self, rules: &[m::Auth]) -> Vec<AuthRule> {
        rules.iter().map(|a| AuthRule { prefix: self.tpl(&a.url), username: self.tpl(&a.username), password: self.tpl(&a.password), digest: a.mechanism == Some(m::AuthMechanism::Digest) }).collect()
    }

    /// A profile's own values: its files first, then its variables.
    fn profile(&mut self, profile: &m::Profile) -> Profile {
        let mut compiled = Profile::default();
        for entry in &profile.files {
            if let Some(csv) = entry.csv() {
                compiled.data.extend(self.csv(0, &csv));
                continue;
            }
            let path = self.loaded.dir_of(0).join(entry.path());
            match bt_plan::values::read(&path) {
                // File values are plain text: `${...}` in them is not filled in.
                Ok(values) => compiled.values.extend(values.iter().map(|(key, value)| (self.slot(key), Tpl::literal(value)))),
                Err(reason) => self.errors.push(format!("profile file {} {reason}", path.display())),
            }
        }
        compiled.values.extend(profile.variables.iter().map(|(key, value)| (self.slot(key), self.tpl(&value.as_text()))));
        compiled
    }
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

//! The plan compiled once into what the engine runs: every flow's `"use flow"` script, the
//! profiles' `${...}` parsed, headers merged, variables given a slot number. A program is
//! immutable and shared by every virtual user on every worker thread.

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

mod assert;
mod data;
mod extract;
mod flow;
mod request;
mod workload;

pub use assert::*;
pub use data::*;
pub use extract::*;
pub use flow::*;
pub use request::*;
pub use workload::*;

pub struct Program {
    pub name: String,
    pub(crate) sampler_name_rewrites: Arc<[(regex::Regex, String)]>,
    pub params: std::collections::HashMap<String, String>,
    /// Validation runs skip think time, delays and pacing unless this is set.
    pub think_time: bool,
    /// A validation's `inputs` event of a secret the flow read carries its value, for Studio's
    /// "Save as HTTP flow"; without it the event names the secret only.
    pub secret_inputs: bool,
    /// Print `log.info` of scripts on standard error in every run, not only in validation
    /// runs and with `--verbose`. The Studio sets it to show them.
    pub info_log: bool,
    /// Variable name per slot.
    pub vars: Vec<String>,
    pub flows: IndexMap<String, Flow>,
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
    /// Generator addresses to choose from once per virtual user.
    pub source_ips: Vec<std::net::IpAddr>,
    pub response_timeout: Duration,
    pub http_version: m::HttpVersion,
    /// Number of CSV sources, for per-user cursors.
    pub csv_sources: usize,
    /// Proxy, fixed host addresses, source address and keep-alive.
    pub http: Arc<crate::settings::HttpSettings>,
    /// Credentials by URL prefix, first match wins.
    pub auth: Vec<AuthRule>,
    /// Every flow script of the plan; flows refer to them by index.
    pub scripts: Vec<crate::script::Source>,
    /// Slot per variable name, for scripts.
    pub slots: std::collections::HashMap<String, usize>,
    /// Where scripts' `files.*` paths start: the plan's folder.
    pub script_dir: std::path::PathBuf,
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
    pub mechanism: m::AuthMechanism,
    pub domain: Option<Tpl>,
}

pub struct Flow {
    /// The flow's script in its three phases: `setup` once per user before the first
    /// iteration, `steps` every iteration, `teardown` once per user at its end.
    pub setup: JsFlow,
    pub teardown: JsFlow,
    pub name: String,
    pub steps: JsFlow,
    /// The profile its users run under.
    pub profile: Option<String>,
    /// Variables the flow's overrides set, after the profile's.
    pub variables: Vec<(usize, Tpl)>,
    pub cookies: bool,
    pub route: Arc<crate::settings::HttpSettings>,
    /// What a failed request does to the iteration.
    pub on_error: OnError,
    /// The flow drives a browser: its run needs a browser server.
    pub browser: bool,
    /// The TLS settings of the profile it runs with: its users' connections use them.
    pub tls: TlsSettings,
}

/// How a flow's connections do TLS, from the profile it runs with: flow entries of one test
/// may run with different profiles, so each flow has its own.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct TlsSettings {
    /// The profile's `http.verifyCertificates`: check server certificates. Off by default.
    pub verify_certificates: bool,
    /// Certificate chain and key files for mutual TLS.
    pub client_certificate: Option<(std::path::PathBuf, std::path::PathBuf)>,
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
    /// `http://host:port` of a proxy for plans that name none (the Studio's recorder).
    pub proxy: Option<&'a str>,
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
                let normal = (-2.0 * (1.0 - rng.f64()).ln()).sqrt()
                    * (std::f64::consts::TAU * rng.f64()).cos();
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
}

impl Tpl {
    pub fn literal(text: &str) -> Tpl {
        Tpl(vec![Seg::Text(text.into())])
    }

    /// Fills in the variables. A variable that is not set stays as `${name}`, so the gap shows
    /// up in the request instead of silently becoming empty. Function calls need the user
    /// they run for: use `User::render`, which handles every kind.
    pub fn render_into(&self, vars: &[Option<String>], names: &[String], out: &mut String) {
        for seg in &self.0 {
            Self::segment_into(seg, vars, names, out);
        }
    }

    /// One text or variable segment; function calls write nothing here.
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
            Seg::Call(..) => {}
        }
    }

    /// Whether filling this in needs more than the variables.
    pub fn is_dynamic(&self) -> bool {
        self.0.iter().any(|s| matches!(s, Seg::Call(..)))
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
    run_tags: m::Map<String>,
    /// Settings per flow; `contexts[0]` is the run's profile without overrides.
    contexts: Vec<Context>,
    /// The context of the flow being compiled.
    context: usize,
    loaded: &'a Loaded,
    plan: &'a m::Plan,
    slots: IndexMap<String, usize>,
    csv_sources: usize,
    scripts: Vec<crate::script::Source>,
    errors: Vec<String>,
    /// The proxy for plans that name none.
    default_proxy: Option<&'a str>,
}

/// Compiles a plan that passed `bt check`, to run under the default profile. Use
/// [`compile_for`] for a test that names a profile, a validation run or `--profile`.
pub fn compile(loaded: &Loaded) -> Result<Program, crate::EngineError> {
    compile_for(loaded, &Target::default())
}

/// Compiles a plan that passed `bt check`. Errors here are features the engine does not
/// run yet, or values that only fail when built (a JSONPath, a header name).
pub fn compile_for(loaded: &Loaded, target: &Target) -> Result<Program, crate::EngineError> {
    compile_plan(loaded, target).map_err(crate::EngineError::Compile)
}

fn compile_plan(loaded: &Loaded, target: &Target) -> Result<Program, Vec<String>> {
    let Some(plan) = &loaded.plan else {
        return Err(vec!["the plan could not be read".into()]);
    };
    let known = |name: &str| -> Result<(), Vec<String>> {
        if plan.profiles.contains_key(name) {
            return Ok(());
        }
        Err(vec![format!(
            "profile `{name}` does not exist; defined: {}",
            plan.profiles
                .keys()
                .map(|k| format!("`{k}`"))
                .collect::<Vec<_>>()
                .join(", ")
        )])
    };
    if let Some(profile) = target.profile {
        known(profile)?;
    }
    let of_test = if target.validate {
        None
    } else {
        target
            .test
            .and_then(|name| plan.tests.get(name))
            .and_then(|test| test.profile.as_deref())
    };
    let run_profile = target.profile.or(of_test).or(plan.default_profile());
    if let Some(profile) = run_profile {
        known(profile)?;
    }
    // A plan with profiles never runs without one: the built-in settings have no base URL,
    // and nobody chose them.
    let none_chosen = |what: &str| {
        vec![format!(
            "{what} has no profile: the plan has several and none is marked `default: true`; mark one, name a `profile`, or pass --profile"
        )]
    };
    if !plan.profiles.is_empty() && run_profile.is_none() {
        if !target.validate {
            return Err(none_chosen(
                &target
                    .test
                    .map_or("the run".to_owned(), |test| format!("test `{test}`")),
            ));
        }
        if let Some((id, _)) = plan.flows.iter().find(|(_, flow)| flow.profile.is_none()) {
            return Err(none_chosen(&format!("flow `{id}`")));
        }
    }
    if !target.validate
        && target.test.is_none()
        && plan.tests.len() > 1
        && plan.tests.values().any(|t| !t.tags.is_empty())
    {
        return Err(vec![
            "select a test when compiling multiple tests with per-test tags".into(),
        ]);
    }
    let mut run_tags = plan.tags.clone();
    if let Some(test) = target.test.and_then(|id| plan.tests.get(id)).or_else(|| {
        (target.test.is_none() && !target.validate && plan.tests.len() == 1).then(|| &plan.tests[0])
    }) {
        run_tags.extend(test.tags.clone());
    }
    let mut c = Compiler {
        run_tags,
        contexts: Vec::new(),
        context: 0,
        loaded,
        plan,
        slots: IndexMap::new(),
        csv_sources: 0,
        scripts: Vec::new(),
        errors: Vec::new(),
        default_proxy: target.proxy,
    };
    c.context_for(plan.effective(run_profile, None));

    let mut profiles: IndexMap<String, Profile> = IndexMap::new();
    let mut flows = IndexMap::new();
    for (id, flow) in &plan.flows {
        // A validation run tries a flow out under its own profile; a load test decides itself.
        let profile = if target.validate && target.profile.is_none() {
            flow.profile
                .as_deref()
                .filter(|name| plan.profiles.contains_key(*name))
                .or(plan.default_profile())
        } else {
            run_profile
        };
        if let Some(compiled) = c.compiled_flow(id, flow, profile, &mut profiles) {
            flows.insert(id.clone(), compiled);
        }
    }
    // A load test's flow entry may name its own profile: its flow is compiled once more under
    // that profile, kept as a flow of its own, unless `--profile` chose one for every flow.
    let entry_profiles = !target.validate && target.profile.is_none();
    let own_profile = |w: &m::Workload| -> Option<String> {
        w.profile
            .clone()
            .filter(|profile| entry_profiles && Some(profile.as_str()) != run_profile)
    };
    // Only the selected test's entries when a test is selected: another test's entry, even one
    // naming a profile that does not exist (`bt check` reports it), does not stop this one.
    let selected = |id: &str| target.test.is_none_or(|test| test == id);
    let entries = plan
        .tests
        .iter()
        .filter(|(id, _)| selected(id))
        .flat_map(|(_, test)| &test.flows);
    for w in entries {
        let Some(profile) = own_profile(w) else {
            continue;
        };
        known(&profile)?;
        let key = variant_key(&w.flow, &profile);
        if flows.contains_key(&key) {
            continue;
        }
        let Some(flow) = plan.flows.get(&w.flow) else {
            continue;
        };
        if let Some(compiled) = c.compiled_flow(&w.flow, flow, Some(&profile), &mut profiles) {
            flows.insert(key, compiled);
        }
    }
    c.context = 0;

    let mut tests = IndexMap::new();
    for (id, test) in &plan.tests {
        let workloads = test
            .flows
            .iter()
            .map(|w| {
                let mut workload = c.workload(w, test.duration.0);
                // Only compiled for the selected test: the runner refuses another test's.
                if let Some(profile) = own_profile(w) {
                    workload.flow = variant_key(&w.flow, &profile);
                }
                workload
            })
            .collect();
        tests.insert(
            id.clone(),
            LoadTest {
                max_users: test.max_users,
                thresholds: test.thresholds.clone(),
                threshold_warmup: test
                    .threshold_warmup
                    .map(|warmup| warmup.0)
                    .filter(|warmup| !warmup.is_zero()),
                duration: test.duration.0,
                profile: test.profile.clone(),
                metrics_precision: test.metrics_precision,
                save_failed_response_bodies: test.save_failed_response_bodies,
                sequence: test.order == Some(m::Order::Sequence),
                workloads,
                setup: test.setup.clone(),
                teardown: test.teardown.clone(),
            },
        );
    }

    let base = plan.effective(run_profile, None);
    let http = &base.http;
    let settings = c.contexts[0].route.clone();
    let auth = c.auth(&http.auth);
    if !c.errors.is_empty() {
        return Err(c.errors);
    }
    let sampler_name_rewrites = plan
        .sampler_name_rewrites
        .iter()
        .enumerate()
        .map(|(i, rule)| {
            rule.compile()
                .map(|pattern| (pattern, rule.replacement.clone()))
                .map_err(|e| vec![format!("samplerNameRewrites[{i}]: {e}")])
        })
        .collect::<Result<Vec<_>, _>>()?
        .into();
    Ok(Program {
        sampler_name_rewrites,
        name: plan.name.clone(),
        http: settings,
        auth,
        vars: c.slots.keys().cloned().collect(),
        slots: c
            .slots
            .iter()
            .map(|(name, slot)| (name.clone(), *slot))
            .collect(),
        scripts: c.scripts,
        script_dir: loaded.dir_of(0),
        flows,
        seed: plan.seed,
        profiles,
        profile: run_profile.map(str::to_owned),
        default_profile: plan.default_profile().map(str::to_owned),
        compiled_for: if target.profile.is_some() || target.validate {
            None
        } else {
            Some(target.test.unwrap_or_default().to_owned())
        },
        tests,
        source_ips: Vec::new(),
        connect_timeout: http.connect_timeout.map(|d| d.0).unwrap_or(CONNECT_TIMEOUT),
        response_timeout: http
            .response_timeout
            .map(|d| d.0)
            .unwrap_or(RESPONSE_TIMEOUT),
        http_version: http.version.unwrap_or(m::HttpVersion::Auto),
        params: Default::default(),
        think_time: false,
        secret_inputs: false,
        info_log: false,
        csv_sources: if c.csv_sources == 0 {
            0
        } else {
            c.csv_sources + 1
        },
    })
}

/// The id under which a flow compiled for a flow entry's own `profile` is kept; the line
/// break keeps it apart from the ids plans give their flows.
pub(crate) fn variant_key(flow: &str, profile: &str) -> String {
    format!("{flow}\nprofile {profile}")
}

impl Compiler<'_> {
    /// `flow` compiled to run with `profile`, which is compiled into `profiles` when new. None
    /// when it does not compile; the reason is in `errors`.
    fn compiled_flow(
        &mut self,
        id: &str,
        flow: &m::Flow,
        profile: Option<&str>,
        profiles: &mut IndexMap<String, Profile>,
    ) -> Option<Flow> {
        let plan = self.plan;
        if let Some(name) = profile
            && !profiles.contains_key(name)
        {
            let compiled = self.profile(&plan.profiles[name]);
            profiles.insert(name.to_owned(), compiled);
        }
        let settings = plan.effective(profile, Some(flow));
        let cookies = settings.cookies;
        let dir = self.loaded.dir_of(0);
        let tls = TlsSettings {
            verify_certificates: settings.http.verify_certificates == Some(true),
            client_certificate: settings
                .http
                .client_certificate
                .as_ref()
                .map(|cert| (dir.join(&cert.cert), dir.join(&cert.key))),
        };
        let variables = flow
            .overrides
            .iter()
            .flat_map(|o| o.variables.iter())
            .map(|(key, value)| (self.slot(key), self.tpl(&value.as_text())))
            .collect();
        self.context = self.context_for(settings);
        let [setup, steps, teardown] = self.flow(id, flow)?;
        let on_error = match flow.on_error.unwrap_or_default() {
            m::OnError::Stop => OnError::NextIteration,
            m::OnError::Continue => OnError::Continue,
            m::OnError::StopUser => OnError::StopUser,
            m::OnError::StopTest => OnError::StopTest,
        };
        Some(Flow {
            name: flow.name.clone().unwrap_or_else(|| id.to_owned()),
            setup,
            teardown,
            steps,
            profile: profile.map(str::to_owned),
            variables,
            cookies,
            route: self.contexts[self.context].route.clone(),
            on_error,
            browser: flow.browser.unwrap_or(false),
            tls,
        })
    }

    /// The context with these settings, added when new.
    fn context_for(&mut self, settings: m::Effective) -> usize {
        if let Some(index) = self
            .contexts
            .iter()
            .position(|known| known.settings == settings)
        {
            return index;
        }
        let route = self.http_settings(&settings.http);
        // The same connection settings share one route, so users keep one set of connections.
        let route = self
            .contexts
            .iter()
            .map(|known| &known.route)
            .find(|known| ***known == route)
            .cloned()
            .unwrap_or_else(|| Arc::new(route));
        self.contexts.push(Context { settings, route });
        self.contexts.len() - 1
    }

    fn auth(&mut self, rules: &[m::Auth]) -> Vec<AuthRule> {
        rules
            .iter()
            .map(|a| AuthRule {
                prefix: self.tpl(&a.url),
                username: self.tpl(&a.username),
                password: self.tpl(&a.password),
                mechanism: a.mechanism.unwrap_or(m::AuthMechanism::Basic),
                domain: a.domain.as_ref().map(|value| self.tpl(value)),
            })
            .collect()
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
            if let m::ProfileFile::Records(source) = entry {
                match bt_plan::values::records(&path) {
                    Ok((names, rows)) => compiled.data.push(self.row_source(
                        names,
                        rows,
                        data::RowOptions {
                            order: source.order,
                            seed: source.seed,
                            sharing: source.sharing,
                            end: source.on_end,
                            advance: source.advance,
                        },
                    )),
                    Err(error) => self.errors.push(format!("{}: {error}", path.display())),
                }
                continue;
            }
            match bt_plan::values::read(&path) {
                // File values are plain text: `${...}` in them is not filled in.
                Ok(values) => compiled.values.extend(
                    values
                        .iter()
                        .map(|(key, value)| (self.slot(key), Tpl::literal(value))),
                ),
                Err(reason) => self
                    .errors
                    .push(format!("profile file {} {reason}", path.display())),
            }
        }
        compiled.values.extend(
            profile
                .variables
                .iter()
                .map(|(key, value)| (self.slot(key), self.tpl(&value.as_text()))),
        );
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
                // `${= ...}` ran JavaScript in plan text; a TypeScript project computes
                // the value in its configuration or its flow instead.
                Segment::Expression(code) => {
                    self.errors.push(format!("`${{={}}}`: expressions in text are not supported; compute the value in TypeScript", code.trim()));
                    Seg::Text("".into())
                }
            })
            .collect())
    }

    /// Registers a flow script and returns its index.
    fn script(&mut self, file: usize, script: &m::ScriptRef) -> Option<usize> {
        let (name, code) = match (&script.file, &script.inline) {
            (Some(relative), _) => {
                let path = self.loaded.dir_of(file).join(relative);
                match bt_plan::archive::read_to_string(&path) {
                    Ok(code) => (relative.clone(), code),
                    Err(e) => {
                        self.errors
                            .push(format!("cannot read script {}: {e}", path.display()));
                        return None;
                    }
                }
            }
            (None, Some(code)) => (
                format!("inline script {}", self.scripts.len() + 1),
                code.clone(),
            ),
            (None, None) => return None,
        };
        // A file used in several places is compiled once.
        if let Some(existing) = self
            .scripts
            .iter()
            .position(|s| s.name == name && s.code == code)
        {
            return Some(existing);
        }
        self.scripts.push(crate::script::Source { name, code });
        Some(self.scripts.len() - 1)
    }
}

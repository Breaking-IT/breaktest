//! The plan compiled once into what the engine runs: includes resolved, `${...}` parsed,
//! headers merged, regular expressions and JSONPaths built, variables given a slot number.
//! A program is immutable and shared by every virtual user on every worker thread.

use bt_plan::load::Loaded;
use bt_plan::model as m;
use bt_plan::template::{self, Segment};
use bytes::Bytes;
use http::{HeaderName, Method};
use indexmap::IndexMap;
use regex::Regex;
use serde_json_path::JsonPath;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

pub struct Program {
    pub name: String,
    /// Variable name per slot.
    pub vars: Vec<String>,
    pub flows: IndexMap<String, Flow>,
    /// Variables each profile sets, as (slot, value).
    pub profiles: IndexMap<String, Vec<(usize, String)>>,
    pub default_profile: Option<String>,
    pub scenarios: IndexMap<String, Scenario>,
    pub cookies: bool,
    pub connect_timeout: Duration,
    pub response_timeout: Duration,
    pub http_version: m::HttpVersion,
    /// Number of CSV sources, for per-user cursors.
    pub csv_sources: usize,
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
}

pub struct AuthRule {
    pub prefix: String,
    pub username: Tpl,
    pub password: Tpl,
    pub digest: bool,
}

pub struct Flow {
    pub name: String,
    pub steps: Vec<Node>,
}

pub struct Scenario {
    pub enabled: bool,
    pub workloads: Vec<Workload>,
}

pub struct Workload {
    pub name: String,
    pub flow: String,
    pub shape: Shape,
    pub profile: Option<String>,
    pub on_error: m::OnError,
    pub new_user_each_iteration: bool,
}

pub enum Shape {
    Closed { users: u32, ramp_up: Duration, duration: Option<Duration>, iterations: Option<u64>, pacing: Option<Delay> },
    Open { per_second: f64, random: bool, duration: Duration, max_users: u32 },
}

#[derive(Clone, Copy)]
pub enum Delay {
    Fixed(Duration),
    Random(Duration, Duration),
    Gaussian(Duration, Duration),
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
}

impl Tpl {
    pub fn literal(text: &str) -> Tpl {
        Tpl(vec![Seg::Text(text.into())])
    }

    /// Fills in the variables. A variable that is not set stays as `${name}`, so the gap shows
    /// up in the request instead of silently becoming empty.
    pub fn render_into(&self, vars: &[Option<String>], names: &[String], out: &mut String) {
        for seg in &self.0 {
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
            }
        }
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

pub enum RuntimeDelay {
    Static(Delay),
    Template(Tpl),
    Range { min: Tpl, max: Tpl, gaussian: bool },
}

pub enum Node {
    Request(Box<Request>),
    Transaction { name: Tpl, steps: Vec<Node>, source_path: Vec<String>, delay: Option<RuntimeDelay>, pacing: Option<RuntimeDelay> },
    Parallel { max: usize, steps: Vec<Node> },
    Repeat { count: Count, steps: Vec<Node> },
    ForEach { items: Items, slot: usize, steps: Vec<Node> },
    Think(RuntimeDelay),
    Csv(Arc<CsvSource>),
    Set(Vec<(usize, Tpl)>),
    Script(usize),
    If { condition: usize, then: Vec<Node>, otherwise: Vec<Node> },
    While { condition: usize, max: u32, steps: Vec<Node> },
}

pub enum Count {
    Fixed(u64),
    Dynamic(Tpl),
}

pub enum Items {
    /// A variable holding one value per line (an extractor with `match: all`).
    Variable(usize),
    List(Vec<Tpl>),
}

pub struct CsvSource {
    pub id: usize,
    pub rows: Vec<Vec<String>>,
    pub slots: Vec<usize>,
    pub shared: bool,
    pub recycle: bool,
    pub cursor: AtomicUsize,
}

pub struct Request {
    pub source_path: Vec<String>,
    pub name: Tpl,
    pub method: Method,
    pub url: Tpl,
    pub query: Vec<(String, Tpl)>,
    pub headers: Vec<(HeaderName, Tpl)>,
    pub body: Body,
    pub extract: Vec<Extractor>,
    pub checks: Vec<Check>,
    pub timeout: Option<Duration>,
    pub follow_redirects: bool,
    /// Whether anything reads the response body. When nothing does, it is discarded as it
    /// arrives and never decompressed.
    pub needs_body: bool,
    /// Character set for the body and form fields; UTF-8 when absent.
    pub encoding: Option<&'static encoding_rs::Encoding>,
    /// The character set as the plan names it, for the Content-Type header.
    pub charset: Option<String>,
    pub keep_alive: bool,
    pub connect_timeout: Option<Duration>,
    pub version: Option<m::HttpVersion>,
    /// Scripts run before sending and after the response, by index.
    pub before: Vec<usize>,
    pub after: Vec<usize>,
}

pub enum Body {
    None,
    Text(Tpl),
    Json(Json),
    Form(Vec<(String, Tpl)>),
    File(Bytes),
    Multipart { fields: Vec<(String, Tpl)>, files: Vec<Upload>, browser_compatible: bool },
}

pub struct Upload {
    pub name: String,
    pub filename: Tpl,
    pub content_type: String,
    /// Read once when the plan is compiled and shared by every request.
    pub bytes: Bytes,
}

pub enum Json {
    Literal(serde_json::Value),
    Text(Tpl),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

pub struct Extractor {
    pub input: m::ExtractInput,
    pub slot: usize,
    pub source: Source,
    pub which: Which,
    pub default: Option<Tpl>,
}

pub enum Source {
    Regex(Regex, usize),
    JsonPath(JsonPath),
    Header(HeaderName),
    Css(scraper::Selector, Option<String>),
    Boundary(String, String),
}

#[derive(Clone, Copy)]
pub enum Which {
    First,
    Random,
    All,
    Nth(usize),
}

#[derive(Default)]
pub struct Check {
    pub status: Vec<u16>,
    pub contains: Option<Tpl>,
    pub not_contains: Option<Tpl>,
    pub regex: Option<Regex>,
    pub jsonpath: Option<JsonPath>,
    pub equals: Option<Tpl>,
    pub max_duration: Option<Duration>,
    pub max_size: Option<u64>,
}

struct Compiler<'a> {
    loaded: &'a Loaded,
    plan: &'a m::Plan,
    slots: IndexMap<String, usize>,
    csv_sources: usize,
    scripts: Vec<crate::script::Source>,
    errors: Vec<String>,
}

/// Compiles a plan that passed `bt check`. Errors here are features the engine does not
/// run yet, or values that only fail when built (a JSONPath, a header name).
pub fn compile(loaded: &Loaded) -> Result<Program, Vec<String>> {
    let Some(plan) = &loaded.plan else { return Err(vec!["the plan could not be read".into()]) };
    let mut c = Compiler { loaded, plan, slots: IndexMap::new(), csv_sources: 0, scripts: Vec::new(), errors: Vec::new() };

    let mut profiles = IndexMap::new();
    for (name, profile) in &plan.profiles {
        let values = profile.variables.iter().map(|(key, value)| (c.slot(key), value.as_text())).collect();
        profiles.insert(name.clone(), values);
    }
    let default_profile = plan.profiles.iter().find(|(_, p)| p.default).map(|(n, _)| n.clone()).or_else(|| if plan.profiles.len() == 1 { plan.profiles.keys().next().cloned() } else { None });

    let mut flows = IndexMap::new();
    for (id, flow) in &plan.flows {
        let steps = c.steps(0, &flow.steps, &format!("flow `{id}`"), &["flows".into(), id.clone(), "steps".into()]);
        flows.insert(id.clone(), Flow { name: flow.name.clone().unwrap_or_else(|| id.clone()), steps });
    }

    let mut scenarios = IndexMap::new();
    for (id, scenario) in &plan.scenarios {
        let workloads = scenario.workloads.iter().map(|w| c.workload(w)).collect();
        scenarios.insert(id.clone(), Scenario { enabled: scenario.enabled, workloads });
    }

    let http = &plan.defaults.http;
    let proxy = match &http.proxy {
        Some(proxy) => match crate::settings::ProxySetting::parse(&proxy.url, proxy.username.as_deref(), proxy.password.as_deref(), &proxy.exclude) {
            Ok(proxy) => Some(proxy),
            Err(message) => {
                c.errors.push(message);
                None
            }
        },
        None => None,
    };
    let settings = crate::settings::HttpSettings {
        keep_alive: http.keep_alive.unwrap_or(true),
        source: http.source_address.as_deref().and_then(|a| a.parse().ok()),
        proxy,
        hosts: http.hosts.iter().filter_map(|(name, address)| address.parse().ok().map(|ip| (name.clone(), ip))).collect(),
        cache: http.cache.unwrap_or(false),
    };
    let auth: Vec<AuthRule> = http.auth.iter().map(|a| AuthRule { prefix: a.url.clone(), username: c.tpl(&a.username), password: c.tpl(&a.password), digest: a.mechanism == Some(m::AuthMechanism::Digest) }).collect();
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
        flows,
        profiles,
        default_profile,
        scenarios,
        cookies: plan.defaults.cookies.enabled,
        connect_timeout: plan.defaults.http.connect_timeout.map(|d| d.0).unwrap_or(Duration::from_secs(10)),
        response_timeout: plan.defaults.http.response_timeout.map(|d| d.0).unwrap_or(Duration::from_secs(60)),
        http_version: plan.defaults.http.version.unwrap_or(m::HttpVersion::Auto),
        csv_sources: c.csv_sources,
    })
}

fn delay(delay: &m::ShapedDelay) -> Delay {
    match delay {
        m::ShapedDelay::Fixed(d) => Delay::Fixed(d.0),
        m::ShapedDelay::Random(range) => Delay::Random(range.min.0, range.max.0),
        m::ShapedDelay::Gaussian(range) => Delay::Gaussian(range.min.0, range.max.0),
    }
}

impl Compiler<'_> {
    fn slot(&mut self, name: &str) -> usize {
        let next = self.slots.len();
        *self.slots.entry(name.to_owned()).or_insert(next)
    }

    fn tpl(&mut self, text: &str) -> Tpl {
        match template::parse(text) {
            Ok(segments) => Tpl(segments
                .into_iter()
                .map(|s| match s {
                    Segment::Text(text) => Seg::Text(text.into()),
                    Segment::Variable(name) => Seg::Var(self.slot(&name)),
                })
                .collect()),
            Err(message) => {
                self.errors.push(message);
                Tpl::default()
            }
        }
    }

    fn workload(&mut self, w: &m::Workload) -> Workload {
        let open = w.model == Some(m::WorkloadModel::Open) || (w.model.is_none() && w.rate.is_some());
        let shape = if open {
            Shape::Open {
                per_second: w.rate.as_deref().and_then(|r| bt_plan::duration::parse_rate(r).ok()).unwrap_or(1.0),
                random: w.arrivals == Some(m::Arrivals::Random),
                duration: w.duration.map(|d| d.0).unwrap_or_default(),
                max_users: w.max_users.unwrap_or(u32::MAX),
            }
        } else {
            Shape::Closed {
                users: w.users.unwrap_or(1),
                ramp_up: w.ramp_up.map(|d| d.0).unwrap_or_default(),
                duration: w.duration.map(|d| d.0),
                iterations: w.iterations,
                pacing: w.pacing.as_ref().map(delay),
            }
        };
        let flow_name = self.plan.flows.get(&w.flow).and_then(|f| f.name.clone()).unwrap_or_else(|| w.flow.clone());
        Workload {
            name: w.name.clone().unwrap_or(flow_name),
            flow: w.flow.clone(),
            shape,
            profile: w.profile.clone(),
            on_error: w.on_error.unwrap_or(m::OnError::Continue),
            new_user_each_iteration: w.new_user_each_iteration.unwrap_or(false),
        }
    }

    fn steps(&mut self, file: usize, steps: &[m::Step], place: &str, path: &[String]) -> Vec<Node> {
        let mut out = Vec::with_capacity(steps.len());
        for (index, step) in steps.iter().enumerate() {
            let mut node_path = path.to_vec(); node_path.extend([index.to_string(), step.kind().to_owned()]);
            let mut children_path = node_path.clone(); children_path.push("steps".into());
            match step {
                m::Step::Disabled(_) => {},
                m::Step::Request(r) => {
                    if let Some(mut request) = self.request(file, r) {
                        request.source_path = node_path.clone();
                        out.push(Node::Request(Box::new(request)));
                    }
                }
                m::Step::Transaction(t) => {
                    let name = self.tpl(&t.name);
                    let steps = self.steps(file, &t.steps, place, &children_path);
                    out.push(Node::Transaction { name, steps, source_path: node_path.clone(), delay: t.delay.as_ref().map(|d| self.think(d)), pacing: t.pacing.as_ref().map(|d| self.think(d)) });
                }
                m::Step::Parallel(p) => {
                    let steps = self.steps(file, &p.steps, place, &children_path);
                    out.push(Node::Parallel { max: p.max_concurrency.unwrap_or(6).max(1) as usize, steps });
                }
                m::Step::Repeat(r) => {
                    let count = match &r.count {
                        m::Scalar::Number(n) => Count::Fixed(n.as_u64().unwrap_or(0)),
                        m::Scalar::Text(text) => match text.trim().parse() {
                            Ok(n) => Count::Fixed(n),
                            Err(_) => Count::Dynamic(self.tpl(text)),
                        },
                        m::Scalar::Bool(_) => Count::Fixed(0),
                    };
                    let steps = self.steps(file, &r.steps, place, &children_path);
                    out.push(Node::Repeat { count, steps });
                }
                m::Step::ForEach(each) => {
                    let items = match &each.items {
                        m::ForEachItems::Variable(text) => match template::parse(text).as_deref() {
                            Ok([Segment::Variable(name)]) => Items::Variable(self.slot(name)),
                            _ => Items::List(Vec::new()),
                        },
                        m::ForEachItems::List(values) => Items::List(values.iter().map(|v| self.tpl(&v.as_text())).collect()),
                    };
                    let slot = self.slot(&each.variable);
                    let steps = self.steps(file, &each.steps, place, &children_path);
                    out.push(Node::ForEach { items, slot, steps });
                }
                m::Step::Include(relative) => {
                    let target = bt_plan::load::normalise(&self.loaded.dir_of(file).join(relative));
                    match self.loaded.fragments.get(&target) {
                        Some((index, fragment)) => {
                            let steps = self.steps(*index, &fragment.steps.clone(), place, &children_path);
                            out.extend(steps);
                        }
                        None => self.errors.push(format!("{place}: included file `{relative}` was not loaded")),
                    }
                }
                m::Step::Think(think) => out.push(Node::Think(self.think(think))),
                m::Step::Csv(csv) => {
                    if let Some(source) = self.csv(file, csv) {
                        out.push(Node::Csv(Arc::new(source)));
                    }
                }
                m::Step::Set(values) => {
                    let pairs = values.iter().map(|(name, value)| (self.slot(name), self.tpl(value))).collect();
                    out.push(Node::Set(pairs));
                }
                m::Step::Script(script) => {
                    if let Some(id) = self.script(file, script) {
                        out.push(Node::Script(id));
                    }
                }
                m::Step::If(branch) => {
                    let condition = self.condition(&branch.condition);
                    children_path.pop(); children_path.push("then".into());
                    let then = self.steps(file, &branch.then, place, &children_path);
                    children_path.pop(); children_path.push("else".into());
                    let otherwise = self.steps(file, &branch.otherwise, place, &children_path);
                    out.push(Node::If { condition, then, otherwise });
                }
                m::Step::While(w) => {
                    let condition = self.condition(&w.condition);
                    let steps = self.steps(file, &w.steps, place, &children_path);
                    out.push(Node::While { condition, max: w.max_iterations.unwrap_or(1000), steps });
                }
            }
        }
        out
    }

    /// Registers a script and returns its index.
    fn script(&mut self, file: usize, script: &m::ScriptRef) -> Option<usize> {
        let (name, code) = match (&script.file, &script.inline) {
            (Some(relative), _) => {
                let path = self.loaded.dir_of(file).join(relative);
                match std::fs::read_to_string(&path) {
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

    fn condition(&mut self, expression: &str) -> usize {
        self.scripts.push(crate::script::Source { name: format!("condition `{}`", expression.trim()), code: expression.to_owned(), kind: crate::script::Kind::Condition });
        self.scripts.len() - 1
    }

    fn csv(&mut self, file: usize, csv: &m::Csv) -> Option<CsvSource> {
        let path = self.loaded.dir_of(file).join(&csv.file);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) => {
                self.errors.push(format!("cannot read CSV file {}: {e}", path.display()));
                return None;
            }
        };
        let delimiter = csv.delimiter.as_deref().and_then(|d| d.chars().next()).unwrap_or(',');
        let mut rows: Vec<Vec<String>> = text.lines().filter(|l| !l.trim().is_empty()).map(|l| split_csv(l, delimiter)).collect();
        let names: Vec<String> = if csv.variables.is_empty() {
            if rows.is_empty() {
                Vec::new()
            } else {
                rows.remove(0).into_iter().map(|n| n.trim().to_owned()).collect()
            }
        } else {
            csv.variables.clone()
        };
        if rows.is_empty() {
            self.errors.push(format!("CSV file {} has no data rows", path.display()));
            return None;
        }
        let id = self.csv_sources;
        self.csv_sources += 1;
        Some(CsvSource {
            id,
            rows,
            slots: names.iter().map(|n| self.slot(n)).collect(),
            shared: csv.sharing != Some(m::CsvSharing::PerUser),
            recycle: csv.on_end != Some(m::CsvEnd::StopUser),
            cursor: AtomicUsize::new(0),
        })
    }

    fn request(&mut self, file: usize, r: &m::Request) -> Option<Request> {
        let plan = self.plan;
        let target = match (&r.url, &r.path) {
            (Some(url), _) => url.clone(),
            (None, Some(path)) => format!("{}{path}", plan.defaults.http.base_url.as_deref().unwrap_or("").trim_end_matches('/')),
            (None, None) => return None,
        };
        let method_text = r.method.as_deref().unwrap_or("GET");
        let Ok(method) = Method::from_bytes(method_text.as_bytes()) else {
            self.errors.push(format!("`{method_text}` is not an HTTP method"));
            return None;
        };
        let name = match &r.name {
            Some(name) => self.tpl(name),
            None => self.tpl(&format!("{method_text} {}", r.path.as_deref().or(r.url.as_deref()).unwrap_or(""))),
        };

        // Later sources replace earlier ones: defaults, then header profiles in order, then the request.
        let mut merged: IndexMap<String, (HeaderName, String)> = IndexMap::new();
        let profile_headers = r.use_headers.iter().filter_map(|p| plan.header_profiles.get(p)).flat_map(|h| h.iter());
        for (key, value) in plan.defaults.headers.iter().chain(profile_headers).chain(r.headers.iter()) {
            match HeaderName::from_bytes(key.as_bytes()) {
                Ok(header) => {
                    merged.insert(key.to_ascii_lowercase(), (header, value.clone()));
                }
                Err(_) => self.errors.push(format!("`{key}` is not a valid header name")),
            }
        }
        let mut headers: Vec<(HeaderName, Tpl)> = merged.into_values().map(|(header, value)| (header, self.tpl(&value))).collect();
        let has = |headers: &[(HeaderName, Tpl)], name: &HeaderName| headers.iter().any(|(h, _)| h == name);

        let body = match &r.body {
            None => Body::None,
            Some(m::Body::Text(text)) => Body::Text(self.tpl(text)),
            Some(m::Body::Structured(m::StructuredBody::Json(value))) => {
                if !has(&headers, &http::header::CONTENT_TYPE) {
                    headers.push((http::header::CONTENT_TYPE, Tpl::literal("application/json")));
                }
                Body::Json(self.json(value))
            }
            Some(m::Body::Structured(m::StructuredBody::Form(fields))) => {
                if !has(&headers, &http::header::CONTENT_TYPE) {
                    headers.push((http::header::CONTENT_TYPE, Tpl::literal("application/x-www-form-urlencoded")));
                }
                Body::Form(fields.iter().map(|(k, v)| (k.clone(), self.tpl(&v.as_text()))).collect())
            }
            Some(m::Body::Structured(m::StructuredBody::File(path))) => {
                let full = self.loaded.dir_of(file).join(path);
                match std::fs::read(&full) {
                    Ok(bytes) => Body::File(Bytes::from(bytes)),
                    Err(e) => {
                        self.errors.push(format!("cannot read body file {}: {e}", full.display()));
                        Body::None
                    }
                }
            }
            Some(m::Body::Structured(m::StructuredBody::Multipart(multipart))) => {
                // The boundary is chosen per request, so the Content-Type is set when sending.
                headers.retain(|(name, _)| name != http::header::CONTENT_TYPE);
                let mut files = Vec::new();
                for upload in &multipart.files {
                    let full = self.loaded.dir_of(file).join(&upload.file);
                    match std::fs::read(&full) {
                        Ok(bytes) => {
                            let default_name = full.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                            files.push(Upload {
                                name: upload.name.clone(),
                                filename: self.tpl(upload.filename.as_deref().unwrap_or(&default_name)),
                                content_type: upload.content_type.clone().unwrap_or_else(|| "application/octet-stream".into()),
                                bytes: Bytes::from(bytes),
                            });
                        }
                        Err(e) => self.errors.push(format!("cannot read upload file {}: {e}", full.display())),
                    }
                }
                Body::Multipart { fields: multipart.fields.iter().map(|(k, v)| (k.clone(), self.tpl(&v.as_text()))).collect(), files, browser_compatible: multipart.browser_compatible.unwrap_or(true) }
            }
        };
        let before: Vec<usize> = r.before.iter().filter_map(|hook| self.script(file, &hook.script)).collect();
        let after: Vec<usize> = r.after.iter().filter_map(|hook| self.script(file, &hook.script)).collect();

        let extract: Vec<Extractor> = r.extract.iter().filter_map(|(name, e)| self.extractor(name, e)).collect();
        let checks: Vec<Check> = r.assert.iter().map(|a| self.check(a)).collect();
        let needs_body = extract.iter().any(|e| !matches!(e.source, Source::Header(_)))
            || checks.iter().any(|c| c.contains.is_some() || c.not_contains.is_some() || c.regex.is_some() || c.jsonpath.is_some());
        Some(Request {
            source_path: Vec::new(),
            name,
            method,
            url: self.tpl(&target),
            query: r.query.iter().map(|(k, v)| (k.clone(), self.tpl(&v.as_text()))).collect(),
            headers,
            body,
            extract,
            checks,
            timeout: r.timeout.map(|d| d.0),
            follow_redirects: r.follow_redirects.or(plan.defaults.http.follow_redirects).unwrap_or(true),
            needs_body: needs_body || !after.is_empty(),
            charset: r.encoding.clone(),
            keep_alive: r.keep_alive.or(plan.defaults.http.keep_alive).unwrap_or(true),
            connect_timeout: r.connect_timeout.map(|d| d.0),
            version: r.version,
            encoding: r.encoding.as_deref().and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes())).filter(|e| *e != encoding_rs::UTF_8),
            before,
            after,
        })
    }

    fn json(&mut self, value: &serde_json::Value) -> Json {
        match value {
            serde_json::Value::String(text) if text.contains("${") => Json::Text(self.tpl(text)),
            serde_json::Value::Array(items) => Json::Array(items.iter().map(|v| self.json(v)).collect()),
            serde_json::Value::Object(map) => Json::Object(map.iter().map(|(k, v)| (k.clone(), self.json(v))).collect()),
            other => Json::Literal(other.clone()),
        }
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

    fn think(&mut self, value: &m::Think) -> RuntimeDelay {
        match value {
            m::Think::Fixed(d) => RuntimeDelay::Static(Delay::Fixed(d.0)),
            m::Think::Shaped(d) => RuntimeDelay::Static(delay(d)),
            m::Think::Template(value) => RuntimeDelay::Template(self.tpl(value)),
            m::Think::Dynamic(d) => {
                let (range, gaussian) = match d { m::DynamicDelay::Random(r) => (r, false), m::DynamicDelay::Gaussian(r) => (r, true) };
                RuntimeDelay::Range { min: self.tpl(&range.min), max: self.tpl(&range.max), gaussian }
            }
        }
    }

    fn extractor(&mut self, name: &str, e: &m::Extract) -> Option<Extractor> {
        let source = if let Some(pattern) = &e.regex {
            let group = match &e.group {
                Some(m::Scalar::Number(n)) => n.as_u64().unwrap_or(1) as usize,
                _ => 1,
            };
            match Regex::new(pattern) {
                Ok(regex) => {
                    let group = if regex.captures_len() > group { group } else { 0 };
                    Source::Regex(regex, group)
                }
                Err(err) => {
                    self.errors.push(format!("extractor `{name}`: {err}"));
                    return None;
                }
            }
        } else if let Some(path) = &e.jsonpath {
            Source::JsonPath(self.jsonpath(path)?)
        } else if let Some(header) = &e.header {
            match HeaderName::from_bytes(header.as_bytes()) {
                Ok(header) => Source::Header(header),
                Err(_) => {
                    self.errors.push(format!("extractor `{name}`: `{header}` is not a valid header name"));
                    return None;
                }
            }
        } else if let Some(css) = &e.css {
            match scraper::Selector::parse(css) {
                Ok(selector) => Source::Css(selector, e.group.as_ref().map(|v| v.as_text())),
                Err(error) => { self.errors.push(format!("extractor `{name}`: invalid CSS selector: {error}")); return None; }
            }
        } else if let Some(boundary) = &e.boundary {
            Source::Boundary(boundary.left.clone(), boundary.right.clone())
        } else {
            self.errors.push(format!("extractor `{name}`: `xpath` is not available yet; use `css`, `regex`, `jsonpath`, `header` or `boundary`"));
            return None;
        };
        let which = match &e.which {
            Some(m::Scalar::Text(text)) if text == "random" => Which::Random,
            Some(m::Scalar::Text(text)) if text == "all" => Which::All,
            Some(m::Scalar::Number(n)) => Which::Nth(n.as_u64().unwrap_or(1).max(1) as usize),
            _ => Which::First,
        };
        Some(Extractor { input: e.source.unwrap_or(m::ExtractInput::Body), slot: self.slot(name), source, which, default: e.default.as_ref().map(|d| self.tpl(d)) })
    }

    fn check(&mut self, a: &m::Assert) -> Check {
        Check {
            status: match &a.status {
                Some(m::StatusCheck::One(code)) => vec![*code],
                Some(m::StatusCheck::Any(codes)) => codes.clone(),
                None => Vec::new(),
            },
            contains: a.contains.as_ref().map(|t| self.tpl(t)),
            not_contains: a.not_contains.as_ref().map(|t| self.tpl(t)),
            regex: a.regex.as_ref().and_then(|p| Regex::new(p).ok()),
            jsonpath: a.jsonpath.as_ref().and_then(|p| self.jsonpath(p)),
            equals: a.equals.as_ref().map(|v| self.tpl(&v.as_text())),
            max_duration: a.max_duration.map(|d| d.0),
            max_size: a.max_size,
        }
    }
}

/// Splits one CSV line; fields may be quoted, with `""` for a quote inside.
fn split_csv(line: &str, delimiter: char) -> Vec<String> {
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            c if c == delimiter && !quoted => fields.push(std::mem::take(&mut field)),
            c => field.push(c),
        }
    }
    fields.push(field);
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_fields_can_be_quoted() {
        assert_eq!(split_csv(r#"a,"b,c","say ""hi""""#, ','), vec!["a", "b,c", r#"say "hi""#]);
    }
}

//! Builds a plan from the element tree.
//!
//! JMeter applies configuration, timers, extractors and assertions to every sampler in the
//! scope where they stand (their parent's whole subtree). That is resolved here, at import:
//! `walk` carries a [`Scope`] down the tree and each request is written with everything that
//! applies to it. One file per area: `request`, `flow`, `extract`, `assert`, `data`,
//! `script`, `workload`.

use crate::jmx::{Element, Prop, Source};
use crate::registry::{Kind, kind};
use crate::report::{Outcome, Report};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::Path;

mod assert;
mod correlate;
mod data;
mod extract;
mod flow;
mod functions;
mod request;
pub(crate) use request::neoload_headers;
mod sample_script;
mod script;
mod udp;
mod websocket;
mod workload;

pub struct Imported {
    /// The converted plan, as data: what the TypeScript printer writes as a project.
    pub plan: Value,
    /// Files to write next to the plan: data files, scripts.
    pub files: Vec<(String, Vec<u8>)>,
    pub report: Report,
    /// What was left out outside the flows (disabled thread groups, disabled configuration of
    /// the whole plan): for the top of the project file and the report.
    pub comments: Vec<bt_codegen::Manual>,
    pub(crate) recording_links: Vec<(String, usize)>,
}

/// HTTP Request Defaults, as far as they are set.
#[derive(Debug, Clone, Default)]
pub(crate) struct HttpDefaults {
    pub follow_redirects: bool,
    pub auto_redirects: bool,
    pub protocol: String,
    pub domain: String,
    pub port: String,
    pub connect_timeout: String,
    pub response_timeout: String,
    pub encoding: String,
    pub version: String,
}

/// What applies to the samplers below a point in the tree.
#[derive(Debug, Clone, Default)]
pub(crate) struct Scope {
    /// Named sockets read by enabled UDP Receivers within this thread group.
    udp_receivers: std::collections::BTreeSet<String>,
    pub request_settings: Map<String, Value>,
    pub headers: Vec<(String, String)>,
    pub data_steps: Vec<Value>,
    pub http: HttpDefaults,
    /// Pauses before each sampler, as `think` values.
    pub timers: Vec<Value>,
    pub before: Vec<Value>,
    pub after: Vec<Value>,
    /// Script assertions as `after` hooks: they follow the post-processor hooks, as JMeter
    /// runs assertions after post-processors.
    pub assert_hooks: Vec<Value>,
    pub extract: Vec<(String, Value)>,
    pub asserts: Vec<Value>,
    /// Rate limits (Constant / Precise Throughput Timer) found at this level, as
    /// `{rate, scope}`; `walk` turns them into a `throttle` step.
    pub throttles: Vec<Value>,
    /// Variables to set back to their default after each request here (see `extractor`).
    pub restore: Vec<(String, Value)>,
}

#[derive(Clone)]
pub(crate) struct Converter<'a> {
    pub report: Report,
    pub files: Vec<(String, Vec<u8>)>,
    pub source_dir: Option<&'a Path>,
    pub archive: &'a [(String, Vec<u8>)],
    /// Names from the test plan to the element being converted, for the report.
    pub path: Vec<String>,
    pub variables: Map<String, Value>,
    pub fragment_ids: Vec<(Vec<String>, String)>,
    pub module_targets: Vec<(Vec<String>, &'a Element)>,
    pub module_ids: HashMap<String, String>,
    pub module_active: Vec<(Vec<String>, String)>,
    pub module_fragments: Map<String, Value>,
    pub cookies: bool,
    pub clear_iteration_cookies: bool,
    /// CSV sources shared by the imported profile's flows.
    pub profile_files: Vec<Value>,
    /// Script hash to its index in the report.
    pub scripts: HashMap<String, usize>,
    /// `scheme://host[:port]` that becomes the profile's `http.baseUrl`.
    pub base: Option<String>,
    /// Set while `walk` is at the top of a thread group: a rate limit there is the workload's.
    pub at_group_top: bool,
    /// Flow id to the `onError` its thread group settings ask for.
    pub flow_on_error: HashMap<String, &'static str>,
    /// Names of loops whose `__jm__<name>__idx` the plan reads.
    pub indexed: std::collections::HashSet<String>,
    /// Variables ForEach controllers read their values from.
    pub foreach_inputs: std::collections::HashSet<String>,
    /// Defaults the extractor just converted puts back after the request.
    pub restore: Vec<(String, Value)>,
    /// Names the plan reads JMeter's regex group variables of (`${name_g1}`, `${name_g}`).
    pub group_reads: std::collections::HashSet<String>,
    /// What was left out outside the flows; see [`Imported::comments`].
    pub comments: Vec<bt_codegen::Manual>,
}

pub(crate) fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    let out = out.trim_end_matches('_').to_owned();
    if out.is_empty() { "item".into() } else { out }
}

/// A disabled sampler, controller or scoped element where it stood: an empty disabled group
/// named after it, which the TypeScript shows as a comment.
pub(crate) fn disabled_step(element: &Element) -> Value {
    left_out(element, "disabled")
}

/// An element that is not in the plan where it stood, with why: an empty disabled group, which
/// the TypeScript shows as a comment.
pub(crate) fn left_out(element: &Element, why: &str) -> Value {
    json!({ "enabled": false, "group": { "name": format!("{} \"{}\", {why}", element.class, element.name), "steps": [] } })
}

/// The variable a plan uses for JMeter's `__jm__<name>__idx` of the loop `name`.
pub fn loop_index_name(name: &str) -> String {
    loop_index(name)
}

/// Encode names injectively so spaces, punctuation and case cannot alias loop variables.
pub(crate) fn loop_index(name: &str) -> String {
    format!(
        "__jm__{}__idx",
        name.as_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    )
}

/// A rate limit as a `throttle` step.
pub(crate) fn throttle_step(limit: Value) -> Value {
    if limit["scope"] == "user" {
        json!({ "throttle": limit })
    } else {
        json!({ "throttle": limit["rate"] })
    }
}

/// `${__P(name,default)}` (or `__property`) as the whole value: the name and the default.
pub(crate) fn property(raw: &str) -> Option<(String, String)> {
    static PROPERTY: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"^\$\{__(?:P|property)\(\s*([^,)]+?)\s*,\s*(?:[^,)]*,\s*)?([^,)]*?)\s*\)\}$",
        )
        .expect("pattern")
    });
    let found = PROPERTY.captures(raw.trim())?;
    Some((found[1].to_owned(), found[2].to_owned()))
}

/// Text with every `${__P(name,default)}` replaced by its default, and the names replaced.
pub(crate) fn property_defaults(raw: &str) -> (String, Vec<String>) {
    static PROPERTY: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\$\{__P\(\s*([^,)]+?)\s*,\s*([^,)]*?)\s*\)\}").expect("pattern")
    });
    let mut names = Vec::new();
    let text = PROPERTY.replace_all(raw, |found: &regex::Captures| {
        names.push(found[1].to_owned());
        found[2].to_owned()
    });
    (text.into_owned(), names)
}

/// A number as short text: `60`, `0.5`.
pub(crate) fn number_text(n: f64) -> String {
    let text = format!("{:.4}", n);
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

pub(crate) fn unique(wanted: String, taken: &Map<String, Value>) -> String {
    if !taken.contains_key(&wanted) {
        return wanted;
    }
    (2..)
        .map(|n| format!("{wanted}_{n}"))
        .find(|name| !taken.contains_key(name))
        .expect("a free name")
}

/// Text from the JMX as plan text: `$$` is literal in JMeter and an escape in a plan.
pub(crate) fn text(raw: &str) -> String {
    functions::translate(raw)
}

/// A JMeter millisecond value as a plan duration: `250` or `${pause}` become `250ms` and
/// `${pause}ms`. `None` when it is neither a number nor a single reference.
pub(crate) fn millis(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let reference = raw.starts_with("${") && raw.ends_with('}') && raw.matches("${").count() == 1;
    if let Some(number) = raw.parse::<f64>().ok().filter(|n| *n >= 0.0) {
        let ms = number.round() as u64;
        Some(if ms >= 1000 && ms.is_multiple_of(1000) {
            format!("{}s", ms / 1000)
        } else {
            format!("{ms}ms")
        })
    } else if reference {
        Some(format!("{}ms", text(raw)))
    } else {
        None
    }
}

impl<'a> Converter<'a> {
    pub fn here(&self) -> String {
        self.path.join(" / ")
    }

    /// A disabled element outside the flows, for the top of the project file.
    pub fn left_out(&mut self, element: &Element) {
        self.report.disabled(&element.class);
        let path = format!("{} / {}", self.here(), element.name);
        self.comments.push(bt_codegen::Manual {
            path,
            element: element.class.clone(),
            status: bt_codegen::Status::LeftOut,
            reason: format!("{} \"{}\", disabled", element.class, element.name),
            file: None,
        });
    }

    fn collect_profile(&mut self, children: &[Element], global: &mut Scope) {
        let start = global.data_steps.len();
        self.collect(children, global);
        // A profile file supplies one row per iteration, including when a flow calls
        // shared steps. Keep computed paths as steps so codegen reports their TODO.
        let steps = global.data_steps.split_off(start);
        for mut step in steps {
            if step["csv"]["file"]
                .as_str()
                .is_some_and(|f| !f.contains("${"))
            {
                self.profile_files.push(step["csv"].take());
            } else {
                global.data_steps.push(step);
            }
        }
        self.profile_rest(children);
    }

    /// The elements of a profile that `collect` does not take: data sets not converted yet,
    /// disabled ones.
    fn profile_rest(&mut self, children: &[Element]) {
        for child in children {
            let scoped = matches!(
                kind(&child.class),
                Kind::Config
                    | Kind::Timer
                    | Kind::PreProcessor
                    | Kind::PostProcessor
                    | Kind::Assertion
            );
            if !child.enabled {
                // `collect` counts the scoped ones.
                if scoped {
                    self.report
                        .elements
                        .entry(child.class.clone())
                        .or_default()
                        .disabled -= 1;
                }
                self.left_out(child);
            } else if !scoped {
                self.other(child);
            }
        }
    }

    /// An element the conversion just noted it could not convert, where it stood (see
    /// [`left_out`]), with the reason it noted.
    pub(crate) fn not_converted(&self, element: &Element) -> Value {
        let reason = self
            .report
            .review
            .iter()
            .chain(&self.report.unsupported)
            .rev()
            .find(|note| note.element == element.class)
            .map(|note| note.reason.clone());
        left_out(
            element,
            &format!(
                "not converted: {}",
                reason.unwrap_or_else(|| "see the report".into())
            ),
        )
    }

    pub fn record(&mut self, element: &Element, outcome: Outcome) {
        let path = format!("{} / {}", self.here(), element.name);
        self.report.record(&element.class, &path, outcome);
    }

    /// Records an element that has no converter: pending, ignored, out of scope or unknown.
    pub fn other(&mut self, element: &Element) {
        let outcome = match kind(&element.class) {
            Kind::Ignored => Outcome::Ignored,
            Kind::Pending(package) => Outcome::Pending(package),
            Kind::OutOfScope => {
                Outcome::Unsupported("outside what the engine does (HTTP only)".into())
            }
            _ => Outcome::Unsupported("unknown element".into()),
        };
        self.record(element, outcome);
    }

    /// Takes what the configuration, timers, extractors and assertions among `children` add
    /// to the scope. Samplers and controllers are left for `walk`.
    pub fn collect(&mut self, children: &[Element], scope: &mut Scope) {
        for child in children {
            let kind = kind(&child.class);
            if !child.enabled
                && matches!(
                    kind,
                    Kind::Config
                        | Kind::Timer
                        | Kind::PreProcessor
                        | Kind::PostProcessor
                        | Kind::Assertion
                )
            {
                self.report.disabled(&child.class);
                continue;
            }
            match kind {
                Kind::Config => self.config(child, scope),
                Kind::Timer
                    if matches!(
                        child.class.as_str(),
                        "ConstantThroughputTimer" | "PreciseThroughputTimer"
                    ) =>
                {
                    match self.throughput(child, children) {
                        Some(limit) => scope.throttles.push(limit),
                        // A target of 0 does nothing in JMeter either.
                        None if child.text("throughput").trim().parse::<f64>() == Ok(0.0) => {}
                        None if self.at_group_top => {}
                        None => scope.data_steps.push(self.not_converted(child)),
                    }
                }
                Kind::Timer => match self.timer(child) {
                    Some(pause) => scope.timers.push(pause),
                    None => scope.data_steps.push(self.not_converted(child)),
                },
                Kind::PreProcessor => match self.hook(child) {
                    Some(hook) => scope.before.push(hook),
                    None => scope.data_steps.push(self.not_converted(child)),
                },
                Kind::PostProcessor
                    if child.class.starts_with("JSR223")
                        || child.class.starts_with("BeanShell") =>
                {
                    match self.after_hook(child) {
                        Some(hook) => scope.after.push(hook),
                        None => scope.data_steps.push(self.not_converted(child)),
                    }
                }
                Kind::PostProcessor => {
                    let extract = self.extractor(child);
                    scope.extract.extend(extract);
                    scope.restore.append(&mut self.restore);
                }
                Kind::Assertion
                    if child.class.starts_with("JSR223")
                        || child.class.starts_with("BeanShell") =>
                {
                    match self.hook(child) {
                        Some(hook) => scope.assert_hooks.push(hook),
                        None => scope.data_steps.push(self.not_converted(child)),
                    }
                }
                Kind::Assertion => {
                    let (asserts, extract) = self.assertion(child);
                    scope.asserts.extend(asserts);
                    scope.extract.extend(extract);
                }
                _ => {}
            }
        }
    }

    fn inactive_step(&self, element: &Element, scope: &Scope) -> Value {
        let mut out = disabled_step(element);
        // Conversion of disabled settings must not change the live profile or workload.
        let mut inactive = self.clone();
        let mut scope = scope.clone();
        scope.timers.clear();
        let steps = match kind(&element.class) {
            Kind::Sampler => inactive.sampler(element, &scope),
            Kind::Controller => inactive.controller(element, &scope),
            Kind::Timer => inactive
                .timer(element)
                .into_iter()
                .map(|d| json!({"think":d}))
                .collect(),
            _ => vec![],
        };
        out["group"]["steps"] = json!(steps);
        out
    }

    /// Converts the samplers and controllers among `children` to steps.
    pub fn walk(&mut self, children: &[Element], outer: &Scope) -> Vec<Value> {
        let mut scope = outer.clone();
        scope.throttles.clear();
        self.collect(children, &mut scope);
        self.at_group_top = false;
        let throttles = std::mem::take(&mut scope.throttles);
        let mut steps = std::mem::take(&mut scope.data_steps);
        // Credentials are registered with the values they read, so after the rows are read.
        steps.sort_by_key(|step| step.get("auth").is_some());
        steps.extend(throttles.into_iter().map(throttle_step));
        for child in children {
            let kind = kind(&child.class);
            if matches!(
                kind,
                Kind::Config
                    | Kind::Timer
                    | Kind::PreProcessor
                    | Kind::PostProcessor
                    | Kind::Assertion
            ) {
                // `collect` counted it; the TypeScript says where it stood.
                if !child.enabled {
                    steps.push(self.inactive_step(child, &scope));
                }
                continue;
            }
            if !child.enabled {
                self.report.disabled(&child.class);
                steps.push(self.inactive_step(child, &scope));
                continue;
            }
            match kind {
                Kind::Sampler => steps.extend(self.sampler(child, &scope)),
                Kind::Controller => {
                    self.path.push(child.name.clone());
                    let converted = self.controller(child, &scope);
                    self.path.pop();
                    steps.extend(converted);
                }
                _ => {
                    self.other(child);
                    // Ignored elements (listeners and the like) say nothing about the flow.
                    if kind != Kind::Ignored {
                        steps.push(self.not_converted(child));
                    }
                }
            }
        }
        steps
    }

    fn sampler(&mut self, element: &Element, scope: &Scope) -> Vec<Value> {
        match element.class.as_str() {
            // JMeter pauses before a script sampler as before any other.
            "JSR223Sampler" => scope
                .timers
                .iter()
                .map(|pause| json!({ "think": pause }))
                .chain(self.script_step(element))
                .collect(),
            "UDPSampler" | "UDPReceiverSampler" => self.udp(element, scope),
            "WebSocketConnectSampler" | "WebSocketSendWaitSampler" | "WebSocketCloseSampler" => {
                self.websocket(element, scope)
            }
            "DummySampler" => self.dummy(element),
            "TestAction" => self.action(element, scope),
            _ => self.request(element, scope),
        }
    }

    fn config(&mut self, element: &Element, scope: &mut Scope) {
        match element.class.as_str() {
            "HeaderManager" => {
                scope.headers.extend(request::headers_of(element, "HeaderManager.headers"));
                self.record(element, Outcome::Converted);
            }
            "DNSCacheManager" | "AuthManager" => self.request_manager(element, scope),
            // BreakTest sends every request as written; it does not emulate a browser cache.
            "CacheManager" => self.record(element, Outcome::Unsupported("HTTP Cache Manager dropped: BreakTest does not emulate a browser cache, every request is sent as written".into())),
            "ConfigTestElement" => self.http_defaults(element, scope),
            "CookieManager" => {
                self.cookies = true;
                self.clear_iteration_cookies = element.flag("CookieManager.clearEachIteration", false)
                    && !element.flag("CookieManager.controlledByThreadGroup", false);
                let outcome = if element.elements("CookieManager.cookies").next().is_some() { Outcome::Review("user-defined cookies are not converted (WP1)".into()) } else { Outcome::Converted };
                self.record(element, outcome);
            }
            "Arguments" => {
                self.arguments(element);
                self.record(element, Outcome::Converted);
            }
            "CSVDataSet" | "RandomCSVDataSetConfig" => {
                scope.data_steps.push(json!({"csv": self.csv(element)}));
            },
            "CounterConfig" | "RandomVariableConfig" => {
                let step = self.generator(element).unwrap_or_else(|| self.not_converted(element));
                scope.data_steps.push(step);
            }
            "UserParameters" => {
                let step = self.user_parameters(element).unwrap_or_else(|| self.not_converted(element));
                scope.data_steps.push(step);
            }
            _ => self.other(element),
        }
    }

    /// The first enabled sampler's origin that occurs most often: the base URL when the plan
    /// has no HTTP Request Defaults with a server name.
    fn common_origin(root: &Element) -> Option<String> {
        fn visit(element: &Element, counts: &mut Vec<(String, usize)>) {
            if element.enabled
                && element.class.starts_with("HTTPSampler")
                && let Some(origin) = request::origin(
                    element.text("HTTPSampler.protocol"),
                    element.text("HTTPSampler.domain"),
                    element.text("HTTPSampler.port"),
                )
            {
                match counts.iter_mut().find(|(known, _)| *known == origin) {
                    Some((_, n)) => *n += 1,
                    None => counts.push((origin, 1)),
                }
            }
            for child in element.children.iter().filter(|c| c.enabled) {
                visit(child, counts);
            }
        }
        let mut counts = Vec::new();
        visit(root, &mut counts);
        counts
            .into_iter()
            .rev()
            .max_by_key(|(_, n)| *n)
            .map(|(origin, _)| origin)
    }

    fn plan(
        &mut self,
        root: &'a Element,
        name: &str,
        progress: crate::ImportProgress<'_>,
    ) -> Value {
        self.path.push(if root.name.is_empty() {
            "Test Plan".into()
        } else {
            root.name.clone()
        });
        if let Some(variables) = root.element("TestPlan.user_defined_variables") {
            self.arguments(variables);
        }

        fn targets<'a>(
            e: &'a Element,
            path: &mut Vec<String>,
            out: &mut Vec<(Vec<String>, &'a Element)>,
        ) {
            if !e.enabled {
                return;
            }
            path.push(e.name.clone());
            if kind(&e.class) == Kind::Controller || e.class == "TestFragmentController" {
                out.push((path.clone(), e));
            }
            for child in &e.children {
                targets(child, path, out);
            }
            path.pop();
        }
        targets(root, &mut Vec::new(), &mut self.module_targets);
        fn indexed(e: &Element, out: &mut std::collections::HashSet<String>) {
            static INDEX: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
                regex::Regex::new(r"__jm__(.*?)__idx").expect("pattern")
            });
            fn prop(p: &crate::jmx::Prop, out: &mut std::collections::HashSet<String>) {
                match p {
                    crate::jmx::Prop::Text(s) => {
                        out.extend(INDEX.captures_iter(s).map(|c| c[1].to_owned()))
                    }
                    crate::jmx::Prop::Element(e) => indexed(e, out),
                    crate::jmx::Prop::List(items) => items.iter().for_each(|(_, p)| prop(p, out)),
                }
            }
            e.props.iter().for_each(|(_, p)| prop(p, out));
            e.children.iter().for_each(|c| indexed(c, out));
        }
        indexed(root, &mut self.indexed);
        fn foreach_inputs(e: &Element, out: &mut std::collections::HashSet<String>) {
            if e.class == "ForeachController" {
                out.insert(e.text("ForeachController.inputVal").trim().to_owned());
            }
            e.children.iter().for_each(|c| foreach_inputs(c, out));
        }
        foreach_inputs(root, &mut self.foreach_inputs);
        // Index test fragments before converting module calls, including forward references.
        fn fragments<'a>(
            e: &'a Element,
            path: &mut Vec<String>,
            out: &mut Vec<(&'a Element, Vec<String>)>,
        ) {
            path.push(e.name.clone());
            if e.enabled && e.class == "TestFragmentController" {
                out.push((e, path.clone()));
            }
            if e.enabled {
                for child in &e.children {
                    fragments(child, path, out);
                }
            }
            path.pop();
        }
        let mut blocks = Vec::new();
        fragments(root, &mut Vec::new(), &mut blocks);
        let mut fragment_values = Map::new();
        for (e, path) in &blocks {
            let id = unique(slug(&e.name), &fragment_values);
            fragment_values.insert(id.clone(), Value::Null);
            self.fragment_ids.push((path.clone(), id));
        }
        // Everything outside the thread groups applies to all of them.
        let mut global = Scope::default();
        let (mut groups, mut tests) = (Vec::new(), Vec::new());
        // A rate limit outside the thread groups applies to each workload whole.
        self.at_group_top = true;
        self.gather(&root.children, &mut global, &mut groups, &mut tests);
        self.at_group_top = false;
        self.base = request::origin(
            &global.http.protocol,
            &global.http.domain,
            &global.http.port,
        )
        .or_else(|| Self::common_origin(root));

        let global_clear_cookies = self.clear_iteration_cookies;
        for ((element, path), (_, id)) in blocks.iter().zip(self.fragment_ids.clone()) {
            let old = std::mem::replace(&mut self.path, path.clone());
            global.udp_receivers = self.udp_receivers(element);
            let steps = self.walk(&element.children, &global);
            self.record(element, Outcome::Converted);
            self.path = old;
            fragment_values.insert(id, json!({"steps":steps}));
        }
        let mut flows = Map::new();
        let mut setup_flows = Vec::new();
        let mut teardown_flows = Vec::new();
        let mut flow_of: Vec<(&Element, String)> = Vec::new();
        let disabled_groups: Vec<_> = groups
            .iter()
            .copied()
            .filter(|group| !group.enabled)
            .collect();
        let total = groups.len() - disabled_groups.len();
        progress.count("Converting flows", 0, total);
        for group in groups {
            if !group.enabled {
                self.left_out(group);
                continue;
            }
            self.clear_iteration_cookies = global_clear_cookies;
            self.path.push(group.name.clone());
            self.at_group_top = true;
            global.udp_receivers = self.udp_receivers(group);
            let steps = self.walk(&group.children, &global);
            let mut all = Vec::new();
            fn mentions(e: &Element, needle: &str) -> bool {
                fn prop(p: &crate::jmx::Prop, needle: &str) -> bool {
                    match p {
                        crate::jmx::Prop::Text(s) => s.contains(needle),
                        crate::jmx::Prop::Element(e) => mentions(e, needle),
                        crate::jmx::Prop::List(v) => v.iter().any(|(_, p)| prop(p, needle)),
                    }
                }
                e.props.iter().any(|(_, p)| prop(p, needle))
                    || e.children.iter().any(|e| mentions(e, needle))
            }
            if mentions(root, &format!("__jm__{}__idx", group.name)) {
                all.push(json!({"set":{loop_index(&group.name): "${iteration()}"}}));
            }
            all.extend(steps);
            self.path.pop();
            let id = unique(slug(&group.name), &flows);
            flows.insert(
                id.clone(),
                json!({ "name": text(&group.name), "steps": all }),
            );
            if self.clear_iteration_cookies {
                flows[&id]["clearCookies"] = true.into();
            }
            match group.class.as_str() {
                "SetupThreadGroup" => {
                    setup_flows.push(id);
                    self.record(group,Outcome::Review("setup flow runs once with one user; verify original thread count, loop count and scheduling".into()));
                }
                "PostThreadGroup" => {
                    teardown_flows.push(id);
                    self.record(group,Outcome::Review("teardown flow runs once with one user after graceful stop; verify original scheduling".into()));
                }
                _ => flow_of.push((group, id)),
            }
            progress.count("Converting flows", flows.len(), total);
        }
        progress.stage("Building workloads");
        self.report.flows = flows.len();

        let mut plan = Map::new();
        plan.insert("version".into(), json!(3));
        plan.insert(
            "name".into(),
            json!(text(if root.name.is_empty() || root.name == "Test Plan" {
                name
            } else {
                &root.name
            })),
        );

        let mut http = Map::new();
        let follow_redirects = global.http.follow_redirects || global.http.auto_redirects;
        http.insert("followRedirects".into(), json!(follow_redirects));
        if let Some(base) = &self.base {
            http.insert("baseUrl".into(), json!(base));
        }
        if let Some(value) = millis(&global.http.connect_timeout) {
            http.insert("connectTimeout".into(), json!(value));
        }
        if let Some(value) = millis(&global.http.response_timeout) {
            http.insert("responseTimeout".into(), json!(value));
        }
        // `auto` is the default and is left out.
        if let Some(version) = request::version(&global.http.version).filter(|v| *v != "auto") {
            http.insert("version".into(), json!(version));
        }
        let mut flows = Value::Object(flows);
        let shared = request::factor_headers(&mut flows);
        // Everything the requests start from lives on the one profile an import writes.
        let mut profile = Map::new();
        profile.insert("default".into(), json!(true));
        if !self.profile_files.is_empty() {
            profile.insert(
                "files".into(),
                std::mem::take(&mut self.profile_files).into(),
            );
        }
        if !http.is_empty() {
            profile.insert("http".into(), Value::Object(http));
        }
        if !shared.is_empty() {
            profile.insert("headers".into(), Value::Object(shared));
        }
        if !self.cookies {
            profile.insert("cookies".into(), json!(false));
        }
        if !self.variables.is_empty() {
            profile.insert(
                "variables".into(),
                Value::Object(std::mem::take(&mut self.variables)),
            );
        }
        fragment_values.extend(std::mem::take(&mut self.module_fragments));
        let classic = tests.is_empty();
        let mut tests = self.tests(
            &tests,
            &flow_of,
            &disabled_groups,
            classic && root.flag("TestPlan.serialize_threadgroups", false),
        );
        if let Some(map) = tests.as_object_mut() {
            for test in map.values_mut().filter_map(Value::as_object_mut) {
                if !setup_flows.is_empty() {
                    test.insert("setup".into(), json!(setup_flows));
                }
                if !teardown_flows.is_empty() {
                    test.insert("teardown".into(), json!(teardown_flows));
                }
            }
        }
        // JMeter goes on after a failed sampler unless the thread group says otherwise; a
        // flow stops its iteration unless it says `continue`.
        if let Some(map) = flows.as_object_mut() {
            for (id, flow) in map.iter_mut() {
                let on_error = self.flow_on_error.get(id).copied().unwrap_or("continue");
                if on_error != "stop"
                    && let Some(flow) = flow.as_object_mut()
                {
                    let steps = flow.shift_remove("steps").unwrap_or(json!([]));
                    flow.insert("onError".into(), json!(on_error));
                    flow.insert("steps".into(), steps);
                }
            }
        }
        // The written order: tests and profiles first, flows last.
        if tests.as_object().is_some_and(|map| !map.is_empty()) {
            plan.insert("tests".into(), tests);
        }
        if profile.len() > 1 {
            plan.insert("profiles".into(), json!({ "default": profile }));
        }
        if !fragment_values.is_empty() {
            plan.insert("shared".into(), json!({ "transactions": fragment_values }));
        }
        plan.insert("flows".into(), flows);
        let mut plan = Value::Object(plan);
        // In a TypeScript project an unnamed request is named after its URL argument as
        // evaluated (query included when it is in the text): a name equal to that is left
        // out. One with a variable is always kept, or the results get a name per value.
        let mut all = Vec::new();
        request::requests(&mut plan, &mut all);
        for request in all {
            if request.get("followRedirects").and_then(Value::as_bool) == Some(follow_redirects) {
                request.shift_remove("followRedirects");
            }
            let written = request
                .get("path")
                .or_else(|| request.get("url"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            if let Some(written) = written
                && !written.contains("${")
                && request.get("name").and_then(Value::as_str) == Some(written.as_str())
            {
                request.shift_remove("name");
            }
        }
        plan
    }

    /// Sorts the elements outside thread groups: sections, profiles, tests, configuration.
    fn gather(
        &mut self,
        children: &'a [Element],
        global: &mut Scope,
        groups: &mut Vec<&'a Element>,
        tests: &mut Vec<&'a Element>,
    ) {
        for child in children {
            match child.class.as_str() {
                "ThreadGroupsSection" | "ProfilesSection" | "ScenariosSection" | "TestFragmentsSection" => self.gather(&child.children, global, groups, tests),
                // An empty section says nothing.
                _ if child.class.ends_with("Section") && child.children.is_empty() => {}
                "SharedProfile" => {
                    self.collect_profile(&child.children, global);
                }
                "Profile" if !child.enabled => self.left_out(child),
                "Profile" if child.flag("Profile.default", false) || child.children.is_empty() => {
                    self.collect_profile(&child.children, global);
                    self.record(child, Outcome::Converted);
                }
                "Profile" => self.record(child, Outcome::Review("only the default profile is converted; a plan profile holds variables, not settings (WP7)".into())),
                "Scenario" => tests.push(child),
                "ThreadGroup" | "SetupThreadGroup" | "PostThreadGroup" | "CustomThreadGroup" | "OpenModelThreadGroup" => groups.push(child),
                "TestFragmentController" if child.enabled => {},
                _ => match kind(&child.class) {
                    Kind::Config | Kind::Timer | Kind::PreProcessor | Kind::PostProcessor | Kind::Assertion if !child.enabled => self.left_out(child),
                    Kind::Config | Kind::Timer | Kind::PreProcessor | Kind::PostProcessor | Kind::Assertion => self.collect(std::slice::from_ref(child), global),
                    _ if !child.enabled => self.left_out(child),
                    // Outside a thread group a controller only runs where a Module Controller
                    // calls it; that call converts it.
                    Kind::Controller => self.record(child, Outcome::Converted),
                    _ => self.other(child),
                },
            }
        }
    }
}

/// Converts a test plan. `source_dir` is where data files the plan refers to are looked up;
/// `name` names the plan when the JMX does not.
pub fn convert(source: &Source, source_dir: Option<&Path>, name: &str) -> Imported {
    convert_for_project(
        source,
        source_dir,
        name,
        &recording_prefix(source, name),
        crate::ImportProgress::SILENT,
    )
}

pub(crate) fn recording_prefix(source: &Source, namespace: &str) -> String {
    use sha2::{Digest, Sha256};
    let prefix = format!("{:x}", Sha256::digest(namespace.as_bytes()));
    let kind = if source.from_neoload { "nl" } else { "jmx" };
    format!("{kind}-{}", &prefix[..12])
}

pub(crate) fn recording_id(prefix: &str, index: usize) -> String {
    format!("{prefix}-{index}")
}

/// The names whose regex group variables (`${name_g2}`, `${name_g}`) some text of the plan
/// reads, which JMeter sets for a regex extractor that takes one match.
fn group_reads(root: &Element) -> std::collections::HashSet<String> {
    fn texts<'a>(props: &'a [(String, Prop)], out: &mut Vec<&'a str>) {
        for (_, prop) in props {
            match prop {
                Prop::Text(text) => out.push(text),
                Prop::Element(element) => walk(element, out),
                Prop::List(items) => texts(items, out),
            }
        }
    }
    fn walk<'a>(element: &'a Element, out: &mut Vec<&'a str>) {
        if element.enabled {
            texts(&element.props, out);
            element.children.iter().for_each(|child| walk(child, out));
        }
    }
    let mut all = Vec::new();
    walk(root, &mut all);
    let read = regex::Regex::new(r"\$\{([^${}()]+?)_g\d*\}").expect("pattern");
    all.iter()
        .flat_map(|text| read.captures_iter(text))
        .map(|found| found[1].to_owned())
        .collect()
}

pub(crate) fn convert_for_project(
    source: &Source,
    source_dir: Option<&Path>,
    name: &str,
    namespace: &str,
    progress: crate::ImportProgress<'_>,
) -> Imported {
    let mut converter = Converter {
        report: Report::default(),
        files: Vec::new(),
        source_dir,
        archive: &source.archive,
        path: Vec::new(),
        variables: Map::new(),
        fragment_ids: Vec::new(),
        module_targets: Vec::new(),
        module_ids: HashMap::new(),
        module_active: Vec::new(),
        module_fragments: Map::new(),
        cookies: false,
        clear_iteration_cookies: false,
        profile_files: Vec::new(),
        scripts: HashMap::new(),
        base: None,
        at_group_top: false,
        flow_on_error: HashMap::new(),
        indexed: Default::default(),
        foreach_inputs: Default::default(),
        restore: Vec::new(),
        group_reads: group_reads(&source.root),
        comments: Vec::new(),
    };
    let mut plan = converter.plan(&source.root, name, progress);
    for warning in &source.recording_warnings {
        converter
            .report
            .record("Recording", name, Outcome::Review(warning.clone()));
    }
    let mut recording_links = Vec::new();
    correlate::recorded(
        &mut plan,
        &source.recorded,
        &mut converter.report,
        &mut recording_links,
        namespace,
        !source.from_neoload,
    );
    let text = serde_json::to_string(&plan).expect("json");
    let function = regex::Regex::new(r"\$\{__([A-Za-z0-9_]+)").expect("pattern");
    // `__jm__<loop>__idx` is a variable the plan sets, not a function left over.
    for found in function
        .captures_iter(&text)
        .filter(|found| !found[1].starts_with("jm__"))
    {
        *converter
            .report
            .functions
            .entry(format!("__{}", &found[1]))
            .or_default() += 1;
    }
    Imported {
        plan,
        files: converter.files,
        report: converter.report,
        comments: converter.comments,
        recording_links,
    }
}

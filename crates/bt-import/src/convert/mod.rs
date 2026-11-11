//! Builds a plan from the element tree.
//!
//! JMeter applies configuration, timers, extractors and assertions to every sampler in the
//! scope where they stand (their parent's whole subtree). That is resolved here, at import:
//! `walk` carries a [`Scope`] down the tree and each request is written with everything that
//! applies to it. One file per area: `request`, `flow`, `extract`, `assert`, `data`,
//! `script`, `workload`.

use crate::jmx::{Element, Source};
use crate::registry::{Kind, kind};
use crate::report::{Outcome, Report};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::Path;

mod assert;
mod data;
mod functions;
mod extract;
mod flow;
mod request;
mod script;
mod workload;

pub struct Imported {
    pub yaml: String,
    /// Files to write next to the plan: data files, scripts.
    pub files: Vec<(String, Vec<u8>)>,
    pub report: Report,
}

/// HTTP Request Defaults, as far as they are set.
#[derive(Debug, Clone, Default)]
pub(crate) struct HttpDefaults {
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
    pub request_settings: Map<String, Value>,
    pub headers: Vec<(String, String)>,
    pub data_steps: Vec<Value>,
    pub http: HttpDefaults,
    /// Pauses before each sampler, as `think` values.
    pub timers: Vec<Value>,
    pub before: Vec<Value>,
    pub after: Vec<Value>,
    pub extract: Vec<(String, Value)>,
    pub asserts: Vec<Value>,
}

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
    /// Data sources found in the flow being converted; they go to its start.
    pub data: Vec<Value>,
    /// Script hash to its index in the report.
    pub scripts: HashMap<String, usize>,
    /// `scheme://host[:port]` that becomes `defaults.http.baseUrl`.
    pub base: Option<String>,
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

/// Encode names injectively so spaces, punctuation and case cannot alias loop variables.
pub(crate) fn loop_index(name: &str) -> String {
    format!("__jm__{}__idx", name.as_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>())
}

pub(crate) fn unique(wanted: String, taken: &Map<String, Value>) -> String {
    if !taken.contains_key(&wanted) {
        return wanted;
    }
    (2..).map(|n| format!("{wanted}_{n}")).find(|name| !taken.contains_key(name)).expect("a free name")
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
        Some(if ms >= 1000 && ms % 1000 == 0 { format!("{}s", ms / 1000) } else { format!("{ms}ms") })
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

    pub fn record(&mut self, element: &Element, outcome: Outcome) {
        let path = format!("{} / {}", self.here(), element.name);
        self.report.record(&element.class, &path, outcome);
    }

    /// Records an element that has no converter: pending, ignored, out of scope or unknown.
    pub fn other(&mut self, element: &Element) {
        let outcome = match kind(&element.class) {
            Kind::Ignored => Outcome::Ignored,
            Kind::Pending(package) => Outcome::Pending(package),
            Kind::OutOfScope => Outcome::Unsupported("outside what the engine does (HTTP only)".into()),
            _ => Outcome::Unsupported("unknown element".into()),
        };
        self.record(element, outcome);
    }

    /// Takes what the configuration, timers, extractors and assertions among `children` add
    /// to the scope. Samplers and controllers are left for `walk`.
    pub fn collect(&mut self, children: &[Element], scope: &mut Scope) {
        for child in children {
            let kind = kind(&child.class);
            if !child.enabled && matches!(kind, Kind::Config | Kind::Timer | Kind::PreProcessor | Kind::PostProcessor | Kind::Assertion) {
                self.report.disabled(&child.class);
                continue;
            }
            match kind {
                Kind::Config => self.config(child, scope),
                Kind::Timer => scope.timers.extend(self.timer(child)),
                Kind::PreProcessor => scope.before.extend(self.hook(child)),
                Kind::PostProcessor if child.class.starts_with("JSR223") || child.class.starts_with("BeanShell") => scope.after.extend(self.hook(child)),
                Kind::PostProcessor => scope.extract.extend(self.extractor(child)),
                Kind::Assertion => scope.asserts.extend(self.assertion(child)),
                _ => {}
            }
        }
    }

    /// Converts the samplers and controllers among `children` to steps.
    pub fn walk(&mut self, children: &[Element], outer: &Scope) -> Vec<Value> {
        let mut scope = outer.clone();
        self.collect(children, &mut scope);
        let mut steps = std::mem::take(&mut scope.data_steps);
        for child in children {
            let kind = kind(&child.class);
            if matches!(kind, Kind::Config | Kind::Timer | Kind::PreProcessor | Kind::PostProcessor | Kind::Assertion) {
                continue;
            }
            if !child.enabled {
                self.report.disabled(&child.class);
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
                _ => self.other(child),
            }
        }
        steps
    }

    fn sampler(&mut self, element: &Element, scope: &Scope) -> Vec<Value> {
        match element.class.as_str() {
            "JSR223Sampler" => self.script_step(element),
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
            "DNSCacheManager" | "AuthManager" | "CacheManager" => self.request_manager(element, scope),
            "ConfigTestElement" => self.http_defaults(element, scope),
            "CookieManager" => {
                self.cookies = true;
                let outcome = if element.elements("CookieManager.cookies").next().is_some() { Outcome::Review("user-defined cookies are not converted (WP1)".into()) } else { Outcome::Converted };
                self.record(element, outcome);
            }
            "Arguments" => {
                self.arguments(element);
                self.record(element, Outcome::Converted);
            }
            "CSVDataSet" | "RandomCSVDataSetConfig" => {
                let previous = self.data.len(); self.csv(element);
                scope.data_steps.extend(self.data.drain(previous..));
            },
            "CounterConfig" | "RandomVariableConfig" => { if let Some(step)=self.generator(element) { scope.data_steps.push(step); } },
            _ => self.other(element),
        }
    }

    /// The first enabled sampler's origin that occurs most often: the base URL when the plan
    /// has no HTTP Request Defaults with a server name.
    fn common_origin(root: &Element) -> Option<String> {
        fn visit(element: &Element, counts: &mut Vec<(String, usize)>) {
            if element.enabled && element.class.starts_with("HTTPSampler") {
                if let Some(origin) = request::origin(element.text("HTTPSampler.protocol"), element.text("HTTPSampler.domain"), element.text("HTTPSampler.port")) {
                    match counts.iter_mut().find(|(known, _)| *known == origin) {
                        Some((_, n)) => *n += 1,
                        None => counts.push((origin, 1)),
                    }
                }
            }
            for child in element.children.iter().filter(|c| c.enabled) {
                visit(child, counts);
            }
        }
        let mut counts = Vec::new();
        visit(root, &mut counts);
        counts.into_iter().rev().max_by_key(|(_, n)| *n).map(|(origin, _)| origin)
    }

    fn plan(&mut self, root: &'a Element, name: &str) -> Value {
        self.path.push(if root.name.is_empty() { "Test Plan".into() } else { root.name.clone() });
        if let Some(variables) = root.element("TestPlan.user_defined_variables") {
            self.arguments(variables);
        }

        fn targets<'a>(e: &'a Element, path: &mut Vec<String>, out: &mut Vec<(Vec<String>, &'a Element)>) {
            if !e.enabled { return; }
            path.push(e.name.clone());
            if kind(&e.class) == Kind::Controller || e.class == "TestFragmentController" { out.push((path.clone(),e)); }
            for child in &e.children { targets(child,path,out); } path.pop();
        }
        targets(root,&mut Vec::new(),&mut self.module_targets);
        // Index test fragments before converting module calls, including forward references.
        fn fragments<'a>(e: &'a Element, path: &mut Vec<String>, out: &mut Vec<(&'a Element, Vec<String>)>) {
            path.push(e.name.clone());
            if e.enabled && e.class == "TestFragmentController" { out.push((e,path.clone())); }
            if e.enabled { for child in &e.children { fragments(child,path,out); } }
            path.pop();
        }
        let mut blocks = Vec::new(); fragments(root,&mut Vec::new(),&mut blocks);
        let mut fragment_values = Map::new();
        for (e,path) in &blocks { let id = unique(slug(&e.name), &fragment_values); fragment_values.insert(id.clone(),Value::Null); self.fragment_ids.push((path.clone(),id)); }
        // Everything outside the thread groups applies to all of them.
        let mut global = Scope::default();
        let (mut groups, mut scenarios) = (Vec::new(), Vec::new());
        self.gather(&root.children, &mut global, &mut groups, &mut scenarios);
        self.base = request::origin(&global.http.protocol, &global.http.domain, &global.http.port).or_else(|| Self::common_origin(root));

        for ((element, path), (_, id)) in blocks.iter().zip(self.fragment_ids.clone()) {
            let old = std::mem::replace(&mut self.path,path.clone());
            let steps = self.walk(&element.children,&global);
            self.record(element,Outcome::Converted);
            self.path = old;
            fragment_values.insert(id,json!({"steps":steps}));
        }
        let mut flows = Map::new();
        let mut setup_flows = Vec::new(); let mut teardown_flows = Vec::new();
        let mut flow_of: Vec<(&Element, String)> = Vec::new();
        for group in groups {
            if !group.enabled {
                self.report.disabled(&group.class);
                continue;
            }
            self.path.push(group.name.clone());
            self.data.clear();
            let steps = self.walk(&group.children, &global);
            let mut all = std::mem::take(&mut self.data);
            fn mentions(e: &Element, needle: &str) -> bool {
                fn prop(p: &crate::jmx::Prop, needle: &str) -> bool { match p { crate::jmx::Prop::Text(s) => s.contains(needle), crate::jmx::Prop::Element(e) => mentions(e,needle), crate::jmx::Prop::List(v) => v.iter().any(|(_,p)|prop(p,needle)) } }
                e.props.iter().any(|(_,p)|prop(p,needle)) || e.children.iter().any(|e|mentions(e,needle))
            }
            if mentions(root,&format!("__jm__{}__idx",group.name)) { all.push(json!({"set":{loop_index(&group.name): "${iteration()}"}})); }
            all.extend(steps);
            self.path.pop();
            let id = unique(slug(&group.name), &flows);
            flows.insert(id.clone(), json!({ "name": text(&group.name), "steps": all }));
            match group.class.as_str() {
                "SetupThreadGroup" => { setup_flows.push(id); self.record(group,Outcome::Review("setup flow runs once with one user; verify original thread count, loop count and scheduling".into())); }
                "PostThreadGroup" => { teardown_flows.push(id); self.record(group,Outcome::Review("teardown flow runs once with one user after graceful stop; verify original scheduling".into())); }
                _ => flow_of.push((group, id)),
            }
        }
        self.report.flows = flows.len();

        let mut plan = Map::new();
        plan.insert("version".into(), json!(2));
        plan.insert("name".into(), json!(text(if root.name.is_empty() || root.name == "Test Plan" { name } else { &root.name })));

        let mut http = Map::new();
        if let Some(base) = &self.base {
            http.insert("baseUrl".into(), json!(base));
        }
        if let Some(value) = millis(&global.http.connect_timeout) {
            http.insert("connectTimeout".into(), json!(value));
        }
        if let Some(value) = millis(&global.http.response_timeout) {
            http.insert("responseTimeout".into(), json!(value));
        }
        if let Some(version) = request::version(&global.http.version) {
            http.insert("version".into(), json!(version));
        }
        let mut flows = Value::Object(flows);
        let shared = request::factor_headers(&mut flows);
        let mut defaults = Map::new();
        if !http.is_empty() {
            defaults.insert("http".into(), Value::Object(http));
        }
        if !shared.is_empty() {
            defaults.insert("headers".into(), Value::Object(shared));
        }
        if !self.cookies {
            defaults.insert("cookies".into(), json!({ "enabled": false }));
        }
        if !defaults.is_empty() {
            plan.insert("defaults".into(), Value::Object(defaults));
        }
        if !self.variables.is_empty() {
            plan.insert("profiles".into(), json!({ "default": { "default": true, "variables": Value::Object(std::mem::take(&mut self.variables)) } }));
        }
        plan.insert("flows".into(), flows);
        fragment_values.extend(std::mem::take(&mut self.module_fragments));
        if !fragment_values.is_empty() { plan.insert("fragments".into(),Value::Object(fragment_values)); }
        let mut scenarios = self.scenarios(&scenarios, &flow_of);
        if let Some(map) = scenarios.as_object_mut() { for scenario in map.values_mut().filter_map(Value::as_object_mut) {
            if !setup_flows.is_empty() { scenario.insert("setup".into(),json!(setup_flows)); }
            if !teardown_flows.is_empty() { scenario.insert("teardown".into(),json!(teardown_flows)); }
        } }
        if scenarios.as_object().is_some_and(|map| !map.is_empty()) {
            plan.insert("scenarios".into(), scenarios);
        }
        Value::Object(plan)
    }

    /// Sorts the elements outside thread groups: sections, profiles, scenarios, configuration.
    fn gather(&mut self, children: &'a [Element], global: &mut Scope, groups: &mut Vec<&'a Element>, scenarios: &mut Vec<&'a Element>) {
        for child in children {
            match child.class.as_str() {
                "ThreadGroupsSection" | "ProfilesSection" | "ScenariosSection" | "TestFragmentsSection" => self.gather(&child.children, global, groups, scenarios),
                // An empty section says nothing.
                _ if child.class.ends_with("Section") && child.children.is_empty() => {}
                "SharedProfile" => self.collect(&child.children, global),
                "Profile" if !child.enabled => self.report.disabled(&child.class),
                "Profile" if child.flag("Profile.default", false) || child.children.is_empty() => {
                    self.collect(&child.children, global);
                    self.record(child, Outcome::Converted);
                }
                "Profile" => self.record(child, Outcome::Review("only the default profile is converted; a plan profile holds variables, not settings (WP7)".into())),
                "Scenario" => scenarios.push(child),
                "ThreadGroup" | "SetupThreadGroup" | "PostThreadGroup" => groups.push(child),
                "TestFragmentController" if child.enabled => {},
                _ => match kind(&child.class) {
                    Kind::Config | Kind::Timer | Kind::PreProcessor | Kind::PostProcessor | Kind::Assertion => self.collect(std::slice::from_ref(child), global),
                    _ if !child.enabled => self.report.disabled(&child.class),
                    _ => self.other(child),
                },
            }
        }
    }
}

/// Converts a test plan. `source_dir` is where data files the plan refers to are looked up;
/// `name` names the plan when the JMX does not.
pub fn convert(source: &Source, source_dir: Option<&Path>, name: &str) -> Imported {
    let mut converter = Converter {
        report: Report::default(),
        files: Vec::new(),
        source_dir,
        archive: &source.archive,
        path: Vec::new(),
        variables: Map::new(),
        fragment_ids: Vec::new(),
        module_targets: Vec::new(), module_ids: HashMap::new(), module_active: Vec::new(), module_fragments: Map::new(),
        cookies: false,
        data: Vec::new(),
        scripts: HashMap::new(),
        base: None,
    };
    let plan = converter.plan(&source.root, name);
    let yaml = format!("# Imported from a JMeter test plan. See import-report.json for what needs review.\n{}", bt_plan::write::yaml(&plan));
    let function = regex::Regex::new(r"\$\{__([A-Za-z0-9_]+)").expect("pattern");
    for found in function.captures_iter(&yaml) {
        *converter.report.functions.entry(format!("__{}", &found[1])).or_default() += 1;
    }
    Imported { yaml, files: converter.files, report: converter.report }
}

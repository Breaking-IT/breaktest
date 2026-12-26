//! A k6 script's `options` read without running it, and the bt tests, browser settings and
//! thresholds they become in a browser conversion.
use super::browser::{Finding, Level};
use bt_plan::ts_syntax::quote;
use oxc_ast::ast::*;
use oxc_span::Span;
use std::time::Duration;

/// A value written in the options: literals as k6 reads them, anything else by its place.
#[derive(Debug, Clone)]
pub(super) enum Lit {
    Str(String),
    Num(f64),
    Bool(bool),
    Null,
    Obj(Vec<(String, Lit, Span)>),
    Arr(Vec<Lit>),
    /// Computed when the script runs: a variable, a call, `__ENV`.
    Other,
}

impl Lit {
    pub fn read(expr: &Expression) -> Lit {
        match expr.get_inner_expression() {
            Expression::StringLiteral(s) => Lit::Str(s.value.as_str().unwrap_or_default().into()),
            Expression::TemplateLiteral(t) if t.expressions.is_empty() => Lit::Str(
                t.quasis
                    .first()
                    .and_then(|q| q.value.cooked.as_ref())
                    .and_then(|c| c.as_str().map(str::to_owned))
                    .unwrap_or_default(),
            ),
            Expression::NumericLiteral(n) => Lit::Num(n.value),
            Expression::UnaryExpression(u) if u.operator.as_str() == "-" => match &u.argument {
                Expression::NumericLiteral(n) => Lit::Num(-n.value),
                _ => Lit::Other,
            },
            Expression::BooleanLiteral(b) => Lit::Bool(b.value),
            Expression::NullLiteral(_) => Lit::Null,
            Expression::ObjectExpression(o) => {
                let mut fields = Vec::new();
                for p in &o.properties {
                    let ObjectPropertyKind::ObjectProperty(p) = p else {
                        return Lit::Other;
                    };
                    let Some(key) = (!p.computed)
                        .then(|| p.key.static_name())
                        .flatten()
                        .and_then(|k| k.as_str().map(str::to_owned))
                    else {
                        return Lit::Other;
                    };
                    if p.shorthand || p.method || p.kind != PropertyKind::Init {
                        fields.push((key, Lit::Other, p.span));
                        continue;
                    }
                    fields.push((key, Lit::read(&p.value), p.span));
                }
                Lit::Obj(fields)
            }
            Expression::ArrayExpression(a) => {
                let mut items = Vec::new();
                for e in &a.elements {
                    match e.as_expression() {
                        Some(e) => items.push(Lit::read(e)),
                        None => return Lit::Other,
                    }
                }
                Lit::Arr(items)
            }
            _ => Lit::Other,
        }
    }

    /// Whether the value is known before the script runs, all the way down.
    pub fn is_literal(&self) -> bool {
        match self {
            Lit::Other => false,
            Lit::Obj(fields) => fields.iter().all(|(_, v, _)| v.is_literal()),
            Lit::Arr(items) => items.iter().all(Lit::is_literal),
            _ => true,
        }
    }

    pub fn get(&self, key: &str) -> Option<&Lit> {
        match self {
            Lit::Obj(fields) => fields.iter().find(|(k, _, _)| k == key).map(|(_, v, _)| v),
            _ => None,
        }
    }

    pub fn str(&self) -> Option<&str> {
        match self {
            Lit::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn num(&self) -> Option<f64> {
        match self {
            Lit::Num(n) => Some(*n),
            _ => None,
        }
    }

    /// k6 defaults a shared executor to one iteration, but the VU-only
    /// shortcut schedules one iteration for each VU.
    pub(super) fn validate_shared(&self) -> Result<(), Vec<String>> {
        let check = |entry: &Lit, shortcut: bool| {
            let vus = entry.get("vus").and_then(|v| v.count(1.0)).unwrap_or(1);
            let iterations = entry
                .get("iterations")
                .and_then(|v| v.count(0.0))
                .unwrap_or(if shortcut { vus } else { 1 });
            if iterations < vus {
                return Err(vec![format!(
                    "k6 shared iterations ({iterations}) cannot be less than the number of VUs ({vus})"
                )]);
            }
            Ok(())
        };
        if let Some(Lit::Obj(scenarios)) = self.get("scenarios") {
            for (_, entry, _) in scenarios {
                if entry.get("executor").and_then(Lit::str) == Some("shared-iterations") {
                    check(entry, false)?;
                }
            }
        } else if self.get("iterations").is_some() && self.get("scenarios").is_none() {
            check(self, true)?;
        }
        Ok(())
    }

    /// A whole number of at least `min`.
    pub(super) fn count(&self, min: f64) -> Option<u64> {
        self.num()
            .filter(|n| n.fract() == 0.0 && *n >= min && *n < 1e12)
            .map(|n| n as u64)
    }
}

/// A k6 duration: `"30s"`, `"1m30s"`, `"500ms"`, or a number of milliseconds.
pub(super) fn duration(value: &Lit) -> Option<Duration> {
    match value {
        Lit::Str(s) => bt_plan::duration::parse(s).ok(),
        Lit::Num(n) if *n >= 0.0 => Some(Duration::from_secs_f64(n / 1000.0)),
        _ => None,
    }
}

pub(super) fn format_duration(d: Duration) -> String {
    quote(&bt_plan::duration::format(d))
}

/// k6's per-`timeUnit` rate as a bt rate: a number per second, or text per minute or hour.
fn rate(rate: f64, unit: Duration) -> String {
    let format = |n: f64| {
        if n.fract() == 0.0 {
            format!("{n:.0}")
        } else {
            format!("{n}")
        }
    };
    match unit.as_millis() {
        1000 => format(rate),
        60_000 => quote(&format!("{}/min", format(rate))),
        3_600_000 => quote(&format!("{}/h", format(rate))),
        _ => format(rate / unit.as_secs_f64()),
    }
}

/// One scenario as a bt workload.
pub(super) struct Workload {
    pub scenario: String,
    /// The exported function the scenario runs.
    pub exec: String,
    /// The workload's fields after `flow`, written as TypeScript.
    pub fields: Vec<String>,
    /// When the workload ends, counted from the start of the test.
    pub ends: Duration,
}

pub(super) struct Options {
    pub workloads: Vec<Workload>,
    /// Browser `block` patterns for every flow.
    pub block: Vec<String>,
    /// bt thresholds of the test, as TypeScript, and what was not converted.
    pub thresholds: Vec<String>,
    pub thresholds_left: Vec<String>,
    /// Request headers for every flow's HTTP requests (`userAgent`).
    pub headers: Vec<(String, String)>,
    /// Other options left for a person, as written, for the configuration.
    pub left: Vec<String>,
}

pub(super) struct Reader<'s> {
    pub source: &'s str,
    pub findings: Vec<Finding>,
}

fn one_iteration() -> Workload {
    Workload {
        scenario: "default".into(),
        exec: "default".into(),
        fields: vec!["loops: 1".into()],
        ends: Duration::from_secs(600),
    }
}

impl Reader<'_> {
    fn line(&self, span: Span) -> usize {
        self.source[..span.start as usize].matches('\n').count() + 1
    }

    fn report(&mut self, level: Level, span: Span, message: String) {
        let line = Some(self.line(span));
        self.findings.push(Finding {
            level,
            line,
            message,
        });
    }

    /// Read `options` (None: the script has none).
    pub fn read(&mut self, options: Option<(&Lit, Span)>) -> Options {
        let mut out = Options {
            workloads: vec![],
            block: vec![],
            thresholds: vec![],
            thresholds_left: vec![],
            headers: vec![],
            left: vec![],
        };
        let Some((options, span)) = options else {
            out.workloads.push(one_iteration());
            self.findings.push(Finding {
                level: Level::Info,
                line: None,
                message: "The script has no options: the test runs one user for one iteration, as k6 does".into(),
            });
            return out;
        };
        let Lit::Obj(fields) = options else {
            self.report(
                Level::Warning,
                span,
                "options is computed when the script runs: its scenarios, thresholds and browser settings are not converted and the test runs one user once (TODO in the configuration)".into(),
            );
            out.left
                .push(format!("options = {}", span.source_text(self.source)));
            out.workloads.push(one_iteration());
            return out;
        };
        let mut shortcut = false;
        for (key, value, at) in fields {
            match key.as_str() {
                "scenarios" => self.scenarios(value, *at, &mut out),
                "vus" | "iterations" | "duration" | "stages" => shortcut = true,
                "blockHostnames" => self.block(value, *at, &mut out),
                "thresholds" => self.thresholds(value, *at, &mut out),
                "userAgent" => match value.str() {
                    Some(agent) => {
                        out.headers.push(("User-Agent".into(), quote(agent)));
                        self.report(
                            Level::Info,
                            *at,
                            "userAgent is the User-Agent header of the flow's HTTP requests (overrides.headers); as in k6, the browser keeps its own".into(),
                        );
                    }
                    None => self.leave(*at, key, "it is computed when the script runs", &mut out),
                },
                "insecureSkipTLSVerify" => match value {
                    Lit::Bool(true) => self.report(
                        Level::Info,
                        *at,
                        "insecureSkipTLSVerify is left out: bt does not check certificates unless the profile's http.verifyCertificates (or `--verify-tls`) asks".into(),
                    ),
                    Lit::Bool(false) => self.report(
                        Level::Info,
                        *at,
                        "insecureSkipTLSVerify: false is left out: unlike k6, bt does not check certificates unless the profile sets http.verifyCertificates: true (or the run passes `--verify-tls`)".into(),
                    ),
                    _ => self.leave(
                        *at,
                        key,
                        "it is computed when the script runs; bt checks certificates only when the profile's http.verifyCertificates asks",
                        &mut out,
                    ),
                },
                "hosts" => self.leave(
                    *at,
                    key,
                    "a profile's http.hosts maps names for bt's HTTP requests only, not for the browser",
                    &mut out,
                ),
                "blacklistIPs" => self.leave(
                    *at,
                    key,
                    "bt blocks by host and URL, not by address: write browser.block patterns for the hosts",
                    &mut out,
                ),
                "summaryTrendStats" | "summaryTimeUnit" | "noUsageReport" | "discardResponseBodies" => {
                    self.report(
                        Level::Info,
                        *at,
                        format!("options.{key} is left out: it changes nothing a bt run measures"),
                    )
                }
                _ => self.leave(*at, key, "it has no bt equivalent", &mut out),
            }
        }
        if out.workloads.is_empty() && fields.iter().any(|(k, _, _)| k == "scenarios") {
            self.report(
                Level::Warning,
                span,
                "no scenario could be converted: the test runs the default function with one user once (TODO)".into(),
            );
            out.workloads.push(one_iteration());
        }
        if out.workloads.is_empty() && !fields.iter().any(|(k, _, _)| k == "scenarios") {
            let vus = options.get("vus").and_then(|v| v.count(1.0)).unwrap_or(1);
            let fields = if options.get("stages").is_some() {
                self.ramping(options, vus)
            } else if let Some(d) = options.get("duration").and_then(duration) {
                Some((vec![format!("stages: [{{ users: {vus} }}]")], d))
            } else {
                let iterations = options
                    .get("iterations")
                    .and_then(|v| v.count(1.0))
                    .unwrap_or(vus);
                if vus == 1 {
                    Some((
                        vec![format!("loops: {iterations}")],
                        Duration::from_secs(600),
                    ))
                } else {
                    Some((Self::shared(vus, iterations), Duration::from_secs(600)))
                }
            };
            match fields {
                Some((fields, ends)) => out.workloads.push(Workload {
                    scenario: "default".into(),
                    exec: "default".into(),
                    fields,
                    ends,
                }),
                None => {
                    self.report(
                        Level::Warning,
                        span,
                        "the shortcut options (vus, duration, stages) are computed or incomplete: the test runs one user once".into(),
                    );
                    out.workloads.push(one_iteration());
                }
            }
            if shortcut {
                self.report(
                    Level::Info,
                    span,
                    "k6 starts a browser only in a scenario with options.browser.type: the shortcut options (vus, iterations, duration, stages) are converted as one".into(),
                );
            }
        } else if shortcut {
            self.report(
                Level::Info,
                span,
                "vus, iterations, duration and stages are left out: k6 ignores them next to scenarios".into(),
            );
        }
        out
    }

    fn leave(&mut self, at: Span, key: &str, why: &str, out: &mut Options) {
        self.report(
            Level::Warning,
            at,
            format!("options.{key} is not converted: {why} (TODO in the configuration)"),
        );
        out.left.push(at.source_text(self.source).to_owned());
    }

    fn scenarios(&mut self, value: &Lit, at: Span, out: &mut Options) {
        let Lit::Obj(scenarios) = value else {
            self.leave(at, "scenarios", "it is computed when the script runs", out);
            return;
        };
        for (name, scenario, at) in scenarios {
            let Lit::Obj(fields) = scenario else {
                self.report(
                    Level::Warning,
                    *at,
                    format!("scenario {name} is computed when the script runs and is not converted (TODO in the configuration)"),
                );
                out.left.push(at.source_text(self.source).to_owned());
                continue;
            };
            match scenario
                .get("options")
                .and_then(|o| o.get("browser"))
                .and_then(|b| b.get("type"))
            {
                Some(Lit::Str(t)) if t == "chromium" => {}
                Some(Lit::Str(t)) => self.report(
                    Level::Warning,
                    *at,
                    format!("scenario {name} asks for the browser type {t}: bt drives Chromium, so it runs in Chromium"),
                ),
                _ => self.report(
                    Level::Info,
                    *at,
                    format!("scenario {name} has no options.browser.type: k6 runs it without a browser, bt gives its flow one when it uses it"),
                ),
            }
            let exec = scenario
                .get("exec")
                .and_then(Lit::str)
                .unwrap_or("default")
                .to_owned();
            for (key, _, field) in fields {
                match key.as_str() {
                    "executor" | "exec" | "options" | "vus" | "iterations" | "duration"
                    | "maxDuration" | "startVUs" | "stages" | "rate" | "timeUnit"
                    | "preAllocatedVUs" | "maxVUs" | "startRate" | "startTime" => {}
                    "gracefulStop" | "gracefulRampDown" => self.report(
                        Level::Info,
                        *field,
                        format!("scenario {name}: {key} is left out; bt lets an iteration under way finish when a stage or the test ends"),
                    ),
                    _ => {
                        self.report(
                            Level::Warning,
                            *field,
                            format!("scenario {name}: {key} is not converted (TODO in the configuration)"),
                        );
                        out.left.push(field.source_text(self.source).to_owned());
                    }
                }
            }
            let executor = scenario.get("executor").and_then(Lit::str).unwrap_or("");
            let vus = scenario.get("vus").and_then(|v| v.count(1.0)).unwrap_or(1);
            let iterations = scenario
                .get("iterations")
                .and_then(|v| v.count(1.0))
                .unwrap_or(1);
            let max = scenario
                .get("maxDuration")
                .and_then(duration)
                .unwrap_or(Duration::from_secs(600));
            let mapped = match executor {
                "per-vu-iterations" => Some((
                    vec![
                        format!("loops: {iterations}"),
                        format!("stages: [{{ users: {vus} }}]"),
                    ],
                    max,
                )),
                "shared-iterations" if vus == 1 => {
                    Some((vec![format!("loops: {iterations}")], max))
                }
                "shared-iterations" => Some((Self::shared(vus, iterations), max)),
                "constant-vus" => scenario
                    .get("duration")
                    .and_then(duration)
                    .map(|d| (vec![format!("stages: [{{ users: {vus} }}]")], d)),
                "ramping-vus" => {
                    let start = scenario
                        .get("startVUs")
                        .and_then(|v| v.count(0.0))
                        .unwrap_or(1);
                    self.ramping(scenario, start)
                }
                "constant-arrival-rate" => {
                    let unit = scenario
                        .get("timeUnit")
                        .and_then(duration)
                        .unwrap_or(Duration::from_secs(1));
                    match (
                        scenario.get("rate").and_then(Lit::num),
                        scenario.get("duration").and_then(duration),
                    ) {
                        (Some(r), Some(d)) => {
                            let mut fields = vec![
                                "model: \"open\"".into(),
                                format!("stages: [{{ rate: {} }}]", rate(r, unit)),
                            ];
                            fields.extend(max_users(scenario));
                            Some((fields, d))
                        }
                        _ => None,
                    }
                }
                "ramping-arrival-rate" => arrivals(scenario),
                _ => None,
            };
            let Some((mut fields, mut ends)) = mapped else {
                let why = match executor {
                    "" => "names no executor".to_owned(),
                    "per-vu-iterations"
                    | "shared-iterations"
                    | "constant-vus"
                    | "ramping-vus"
                    | "constant-arrival-rate"
                    | "ramping-arrival-rate" => {
                        format!("its {executor} settings are computed or incomplete")
                    }
                    other => format!("the {other} executor has no bt equivalent"),
                };
                self.report(
                    Level::Warning,
                    *at,
                    format!("scenario {name} is not converted: {why} (TODO in the configuration)"),
                );
                out.left.push(scenario_text(self.source, *at));
                continue;
            };
            if let Some(start) = scenario.get("startTime") {
                match duration(start) {
                    Some(d) if d.is_zero() => {}
                    Some(d) => {
                        // A delayed start is a first stage without users, held.
                        let first = if executor.ends_with("arrival-rate") {
                            format!("{{ rate: 0, hold: {} }}", format_duration(d))
                        } else {
                            format!("{{ users: 0, hold: {} }}", format_duration(d))
                        };
                        match fields.iter_mut().find(|f| f.starts_with("stages: [")) {
                            Some(stages) => {
                                *stages =
                                    stages.replacen("stages: [", &format!("stages: [{first}, "), 1)
                            }
                            None => fields.push(format!("stages: [{first}, {{ users: 1 }}]")),
                        }
                        ends += d;
                        self.report(
                            Level::Info,
                            *at,
                            format!("scenario {name}: startTime is a first stage without users, held that long"),
                        );
                    }
                    None => self.report(
                        Level::Warning,
                        *at,
                        format!("scenario {name}: startTime is computed and is left out"),
                    ),
                }
            }
            out.workloads.push(Workload {
                scenario: name.clone(),
                exec,
                fields,
                ends,
            });
        }
    }

    fn shared(vus: u64, iterations: u64) -> Vec<String> {
        vec![
            format!("maxIterations: {iterations}"),
            format!("stages: [{{ users: {vus} }}]"),
        ]
    }

    /// `ramping-vus` stages: each ramps to its target over its duration.
    fn ramping(&mut self, scenario: &Lit, start: u64) -> Option<(Vec<String>, Duration)> {
        let Some(Lit::Arr(stages)) = scenario.get("stages") else {
            return None;
        };
        if stages.is_empty() {
            return None;
        }
        let mut out = Vec::new();
        if start > 0 {
            out.push(format!("{{ users: {start} }}"));
        }
        let mut total = Duration::ZERO;
        for stage in stages {
            let (Some(target), Some(d)) = (
                stage.get("target").and_then(|t| t.count(0.0)),
                stage.get("duration").and_then(duration),
            ) else {
                return None;
            };
            total += d;
            out.push(format!(
                "{{ users: {target}, ramp: {} }}",
                format_duration(d)
            ));
        }
        Some((vec![format!("stages: [{}]", out.join(", "))], total))
    }

    /// `blockHostnames`: k6 matches a request's host name, without its port, against each
    /// pattern: a name is that host only; a leading `*` matches any characters before the
    /// rest, so `*.example.com` is every subdomain (not the domain itself). bt's host pattern
    /// `*.example.com` says the same; a bt host pattern `example.com` would also match the
    /// subdomains, so any other k6 pattern becomes two URL globs, without and with a port.
    fn block(&mut self, value: &Lit, at: Span, out: &mut Options) {
        let Lit::Arr(items) = value else {
            self.leave(
                at,
                "blockHostnames",
                "it is computed when the script runs",
                out,
            );
            return;
        };
        let mut written = Vec::new();
        for item in items {
            let Some(host) = item.str() else {
                self.leave(
                    at,
                    "blockHostnames",
                    "an entry is computed when the script runs",
                    out,
                );
                return;
            };
            let host = host.to_ascii_lowercase();
            let rest = host.strip_prefix('*').unwrap_or(&host);
            let valid = !rest.is_empty()
                && !rest.contains('*')
                && rest
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '.' || c == '-');
            if !valid {
                self.report(
                    Level::Warning,
                    at,
                    format!("blockHostnames entry {host:?} is no k6 host pattern and is left out"),
                );
                continue;
            }
            written.push(quote(&host));
            if host.starts_with("*.") {
                out.block.push(host.clone());
            } else {
                out.block.push(format!("*://{host}/**"));
                out.block.push(format!("*://{host}:*/**"));
            }
        }
        self.report(
            Level::Info,
            at,
            format!(
                "blockHostnames {} is browser.block of every flow: {}. A k6 name without `*` blocks that host only, so it is written as two URL globs (a bt host pattern `name` would block its subdomains too); `*.name` means the same in both. bt blocks the browser's requests only, not those of vu.get/vu.post",
                written.join(", "),
                out.block.iter().map(|h| quote(h)).collect::<Vec<_>>().join(", ")
            ),
        );
    }

    fn thresholds(&mut self, value: &Lit, at: Span, out: &mut Options) {
        let Lit::Obj(metrics) = value else {
            self.leave(
                at,
                "thresholds",
                "they are computed when the script runs",
                out,
            );
            return;
        };
        for (metric, rules, span) in metrics {
            let rules: Vec<&Lit> = match rules {
                Lit::Arr(items) => items.iter().collect(),
                other => vec![other],
            };
            for rule in rules {
                let (text, abort) = match rule {
                    Lit::Str(s) => (s.as_str(), false),
                    Lit::Obj(_) => (
                        rule.get("threshold").and_then(Lit::str).unwrap_or(""),
                        matches!(rule.get("abortOnFail"), Some(Lit::Bool(true))),
                    ),
                    _ => ("", false),
                };
                match threshold(metric, text) {
                    Some((converted, note)) => {
                        out.thresholds.push(converted);
                        if let Some(note) = note {
                            self.report(Level::Info, *span, note);
                        }
                        if abort {
                            self.report(
                                Level::Warning,
                                *span,
                                format!("threshold {metric}: {text}: abortOnFail is left out; bt evaluates thresholds when the run ends"),
                            );
                        }
                    }
                    None => {
                        self.report(
                            Level::Warning,
                            *span,
                            format!("threshold {metric}: {text:?} has no bt equivalent (TODO in the configuration)"),
                        );
                        out.thresholds_left
                            .push(format!("{}: {}", quote(metric), quote(text)));
                    }
                }
            }
        }
    }
}

/// A scenario as written, on one line for a comment.
fn scenario_text(source: &str, at: Span) -> String {
    at.source_text(source)
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ")
}

fn arrivals(scenario: &Lit) -> Option<(Vec<String>, Duration)> {
    let unit = scenario
        .get("timeUnit")
        .and_then(duration)
        .unwrap_or(Duration::from_secs(1));
    let start = scenario.get("startRate").and_then(Lit::num).unwrap_or(0.0);
    let Some(Lit::Arr(stages)) = scenario.get("stages") else {
        return None;
    };
    if stages.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    let mut total = Duration::ZERO;
    for (i, stage) in stages.iter().enumerate() {
        let (Some(target), Some(d)) = (
            stage.get("target").and_then(Lit::num),
            stage.get("duration").and_then(duration),
        ) else {
            return None;
        };
        total += d;
        out.push(if i == 0 {
            format!(
                "{{ rate: {}, rampTo: {}, ramp: {} }}",
                rate(start, unit),
                rate(target, unit),
                format_duration(d)
            )
        } else {
            format!(
                "{{ rampTo: {}, ramp: {} }}",
                rate(target, unit),
                format_duration(d)
            )
        });
    }
    let mut fields = vec![
        "model: \"open\"".into(),
        format!("stages: [{}]", out.join(", ")),
    ];
    fields.extend(max_users(scenario));
    Some((fields, total))
}

fn max_users(scenario: &Lit) -> Option<String> {
    scenario
        .get("maxVUs")
        .or_else(|| scenario.get("preAllocatedVUs"))
        .and_then(|v| v.count(1.0))
        .map(|n| format!("maxUsers: {n}"))
}

/// A k6 threshold on the request or group metrics as a bt threshold, with a note.
fn threshold(metric: &str, text: &str) -> Option<(String, Option<String>)> {
    let (base, filter) = match metric.split_once('{') {
        Some((base, rest)) => (base, Some(rest.strip_suffix('}')?)),
        None => (metric, None),
    };
    let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let at = text.find(['<', '>', '=', '!'])?;
    let (aggregate, rest) = text.split_at(at);
    let op_len = [">=", "<=", "===", "==", "!="]
        .iter()
        .find(|op| rest.starts_with(**op))
        .map_or(1, |op| op.len());
    let (op, number) = rest.split_at(op_len);
    let limit: f64 = number.parse().ok()?;
    let comparison = match op {
        "<" => "lt",
        "<=" => "lte",
        ">" => "gt",
        ">=" => "gte",
        "==" | "===" => "eq",
        "!=" => "neq",
        _ => return None,
    };
    let scope = match base {
        "http_req_duration"
        | "browser_http_req_duration"
        | "http_req_failed"
        | "browser_http_req_failed" => "request",
        "group_duration" => "transaction",
        _ => return None,
    };
    let mut name = None;
    if let Some(filter) = filter {
        let (tag, value) = filter.split_once(':')?;
        match tag {
            "name" if scope == "request" => name = Some(value.to_owned()),
            "group" if scope == "transaction" => {
                name = Some(value.rsplit("::").next().unwrap_or(value).to_owned())
            }
            _ => return None,
        }
    } else if scope == "transaction" {
        return None;
    }
    let (metric_name, limit) = if base.ends_with("_failed") {
        if aggregate != "rate" {
            return None;
        }
        ("errorPct", limit * 100.0)
    } else {
        let m = match aggregate {
            "avg" => "avgMs",
            "min" => "minMs",
            "max" => "maxMs",
            "med" | "p(50)" => "p50Ms",
            "p(75)" => "p75Ms",
            "p(90)" => "p90Ms",
            "p(95)" => "p95Ms",
            "p(99)" => "p99Ms",
            _ => return None,
        };
        (m, limit)
    };
    let limit = (limit * 1e6).round() / 1e6;
    let limit = if limit.fract() == 0.0 {
        format!("{limit:.0}")
    } else {
        format!("{limit}")
    };
    let name_field = name
        .as_deref()
        .map(|n| format!(", name: {}", quote(n)))
        .unwrap_or_default();
    let note = (scope == "request").then(|| {
        format!("threshold {metric}: {text} applies to every request sample in bt: those of vu.get/vu.post and those the browser sends")
    });
    Some((
        format!(
            "{{ scope: \"{scope}\"{name_field}, metric: \"{metric_name}\", {comparison}: {limit} }}"
        ),
        note,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thresholds_map_percentiles_rates_and_groups() {
        assert_eq!(
            threshold("http_req_duration", "p(95) < 500").unwrap().0,
            r#"{ scope: "request", metric: "p95Ms", lt: 500 }"#
        );
        assert_eq!(
            threshold("browser_http_req_failed", "rate<0.01").unwrap().0,
            r#"{ scope: "request", metric: "errorPct", lt: 1 }"#
        );
        assert_eq!(
            threshold("group_duration{group:::Checkout}", "avg<=2000")
                .unwrap()
                .0,
            r#"{ scope: "transaction", name: "Checkout", metric: "avgMs", lte: 2000 }"#
        );
        assert!(threshold("checks", "rate>0.9").is_none());
        assert!(threshold("browser_web_vital_lcp", "p(75)<2500").is_none());
        assert!(threshold("http_req_duration{status:200}", "p(95)<500").is_none());
    }

    #[test]
    fn rates_keep_their_unit() {
        assert_eq!(rate(2.0, Duration::from_secs(1)), "2");
        assert_eq!(rate(30.0, Duration::from_secs(60)), "\"30/min\"");
        assert_eq!(rate(1.0, Duration::from_secs(2)), "0.5");
    }

    #[test]
    fn k6_host_names_become_patterns_that_match_the_same_hosts() {
        let mut reader = Reader {
            source: "",
            findings: vec![],
        };
        let mut out = Options {
            workloads: vec![],
            block: vec![],
            thresholds: vec![],
            thresholds_left: vec![],
            headers: vec![],
            left: vec![],
        };
        let list = Lit::Arr(vec![
            Lit::Str("*.Tracker.example".into()),
            Lit::Str("cdn.example".into()),
            Lit::Str("*ads.example".into()),
        ]);
        reader.block(&list, Span::new(0, 0), &mut out);
        let patterns: Vec<_> = out
            .block
            .iter()
            .map(|p| bt_plan::url_pattern::UrlPattern::parse(p).unwrap())
            .collect();
        let blocked = |url: &str| patterns.iter().any(|p| p.is_match(url));
        for url in [
            "https://a.tracker.example/x",
            "https://a.b.tracker.example:8443/x",
            "https://cdn.example/app.js",
            "http://cdn.example:8080/",
            "https://ads.example/x",
            "https://badads.example/x",
            "https://x.ads.example/x",
        ] {
            assert!(blocked(url), "{url} should be blocked by {:?}", out.block);
        }
        for url in [
            "https://tracker.example/x",
            "https://www.cdn.example/app.js",
            "https://cdn.example.org/",
            "https://example.org/?h=cdn.example",
            "https://ads.example.org/",
        ] {
            assert!(
                !blocked(url),
                "{url} should not be blocked by {:?}",
                out.block
            );
        }
    }
}

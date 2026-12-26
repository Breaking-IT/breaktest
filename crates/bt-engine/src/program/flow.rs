//! A compiled flow: the `"use flow"` script a TypeScript flow becomes, and pauses.

use super::*;

#[derive(Clone, Copy)]
pub enum Delay {
    Fixed(Duration),
    Random(Duration, Duration),
    Gaussian(Duration, Duration),
}

pub(super) fn delay(delay: &m::ShapedDelay) -> Delay {
    match delay {
        m::ShapedDelay::Fixed(d) => Delay::Fixed(d.0),
        m::ShapedDelay::Random(range) => Delay::Random(range.min.0, range.max.0),
        m::ShapedDelay::Gaussian(range) => Delay::Gaussian(range.min.0, range.max.0),
    }
}

impl Compiler<'_> {
    /// The flow's script, compiled for its three phases: a `"use flow"` script, what a
    /// TypeScript flow becomes.
    pub(super) fn flow(&mut self, id: &str, flow: &m::Flow) -> Option<[JsFlow; 3]> {
        let id_script = self.script(0, &flow.script)?;
        if !self.scripts[id_script]
            .code
            .trim_start()
            .starts_with(bt_plan::json::FLOW_MARKER)
        {
            self.errors.push(format!(
                "flow `{id}`: its script does not start with `\"use flow\"`; only TypeScript flows run"
            ));
            return None;
        }
        // Requests start from a request compiled with the flow's settings and headers.
        let base = self.contexts[self.context]
            .settings
            .http
            .base_url
            .clone()
            .unwrap_or_default()
            .trim_end_matches('/')
            .to_owned();
        // A base with `${…}` in it is filled in for each user, as a plan request's is.
        let base_tpl = base.contains("${").then(|| self.tpl(&base));
        let mut template = self.template()?;
        if !self.run_tags.is_empty() || !flow.tags.is_empty() {
            let mut tags = self.run_tags.clone();
            tags.extend(flow.tags.clone());
            template.labels =
                match crate::labels::resolve(None, Some(&serde_json::json!(tags)), None) {
                    Ok(l) => l,
                    Err(e) => {
                        self.errors.push(format!("flow {id}: {e}"));
                        return None;
                    }
                };
        }
        // The browser settings of the flow; its context's base URL is the profile's unless
        // set, which a templated one cannot be.
        let mut browser = self.contexts[self.context].settings.browser.clone();
        if browser.context.base_url.is_none() {
            browser.context.base_url = self.contexts[self.context]
                .settings
                .http
                .base_url
                .clone()
                .filter(|url| !url.contains("${"));
        }
        // A profile that checks server certificates has its browser contexts check them too,
        // unless the browser settings say otherwise; else the run decides (`--verify-tls`).
        if self.contexts[self.context]
            .settings
            .http
            .verify_certificates
            == Some(true)
        {
            browser.context.ignore_https_errors.get_or_insert(false);
        }
        // The profile's proxy is the browser's too, per context (Playwright's `proxy`).
        browser.proxy = self.contexts[self.context]
            .settings
            .http
            .proxy
            .clone()
            .filter(|proxy| !proxy.url.contains("${"));
        for pattern in browser
            .block_patterns()
            .iter()
            .chain(browser.ignore_patterns())
        {
            if let Err(error) = bt_plan::url_pattern::UrlPattern::parse(pattern) {
                self.errors
                    .push(format!("flow `{id}`: browser pattern {error}"));
            }
        }
        let browser = std::sync::Arc::new(browser);
        let name: std::sync::Arc<str> = flow.name.as_deref().unwrap_or(id).into();
        let phase = |phase: Phase| JsFlow {
            id: NEXT_FLOW_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            name: name.clone(),
            script: id_script,
            phase,
            template: template.clone(),
            base: base.clone(),
            base_tpl: base_tpl.clone(),
            browser: browser.clone(),
            slots: Default::default(),
        };
        Some([
            phase(Phase::Setup),
            phase(Phase::Iteration),
            phase(Phase::Teardown),
        ])
    }
}

/// Which part of a flow's script runs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Setup,
    Iteration,
    Teardown,
    /// A `vu.background` branch.
    Background,
}

impl Phase {
    /// The name the script runtime knows the phase by.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Setup => "setup",
            Self::Iteration => "iteration",
            Self::Teardown => "teardown",
            Self::Background => "background",
        }
    }
}

/// An async JavaScript flow and what its requests are built from.
static NEXT_FLOW_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
pub struct JsFlow {
    pub id: u64,
    /// The flow's name, for messages.
    pub name: std::sync::Arc<str>,
    pub phase: Phase,
    pub script: usize,
    /// A request compiled with the flow's settings and headers; each request the flow
    /// sends copies it and changes the URL, name, headers, extractors and checks.
    pub template: Request,
    pub base: String,
    /// `base` as a template, when it has variables in it (`https://${host}`): each user's
    /// requests go to the base with that user's values.
    pub base_tpl: Option<Tpl>,
    /// What the flow's browser context starts with.
    pub browser: std::sync::Arc<m::BrowserSettings>,
    /// Variable slots for extracted values, after the plan's own.
    pub slots: std::sync::Mutex<std::collections::HashMap<String, usize>>,
}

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
    /// The flow's script, compiled for its three phases. A flow is one `script` step whose
    /// inline code (or file) starts with `"use flow"`: what a TypeScript flow becomes. The
    /// plan model's native steps are not run.
    pub(super) fn flow(&mut self, id: &str, flow: &m::Flow) -> Option<[JsFlow; 3]> {
        let not_a_flow = |what: String| {
            format!(
                "flow `{id}`: {what}; only TypeScript flows run (a flow is one `script` step starting with `\"use flow\"`)"
            )
        };
        if let Some(step) = flow.setup.first().or(flow.teardown.first()) {
            self.errors.push(not_a_flow(format!(
                "has a `{}` step in setup or teardown",
                step.kind()
            )));
            return None;
        }
        let script = match flow.steps.as_slice() {
            [m::Step::Script(script)] => script,
            [] => {
                self.errors.push(not_a_flow("has no steps".into()));
                return None;
            }
            [m::Step::Script(_), more, ..] => {
                self.errors.push(not_a_flow(format!(
                    "has a `{}` step after its script",
                    more.kind()
                )));
                return None;
            }
            [other, ..] => {
                self.errors
                    .push(not_a_flow(format!("has a `{}` step", other.kind())));
                return None;
            }
        };
        let id_script = self.script(0, script)?;
        if !self.scripts[id_script]
            .code
            .trim_start()
            .starts_with(bt_plan::json::FLOW_MARKER)
        {
            self.errors.push(not_a_flow(
                "its script does not start with `\"use flow\"`".into(),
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
        let template = self.template()?;
        let name: std::sync::Arc<str> = flow.name.as_deref().unwrap_or(id).into();
        let phase = |phase: &'static str| JsFlow {
            id: NEXT_FLOW_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            name: name.clone(),
            script: id_script,
            phase,
            template: template.clone(),
            base: base.clone(),
            slots: Default::default(),
        };
        Some([phase("setup"), phase("iteration"), phase("teardown")])
    }
}

/// An async JavaScript flow and what its requests are built from.
static NEXT_FLOW_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
pub struct JsFlow {
    pub id: u64,
    /// The flow's name, for messages.
    pub name: std::sync::Arc<str>,
    pub phase: &'static str,
    pub script: usize,
    /// A request compiled with the flow's settings and headers; each request the flow
    /// sends copies it and changes the URL, name, headers, extractors and checks.
    pub template: Request,
    pub base: String,
    /// Variable slots for extracted values, after the plan's own.
    pub slots: std::sync::Mutex<std::collections::HashMap<String, usize>>,
}

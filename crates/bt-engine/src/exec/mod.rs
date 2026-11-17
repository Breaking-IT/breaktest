//! Runs the steps of a flow for one virtual user.

use crate::http::{Client, Prepared, Response};
use crate::metrics::{Kind, Recorder, Sample};
use crate::program::*;
use crate::program::OnError;
use bytes::Bytes;
use futures_util::StreamExt;
use http::HeaderValue;
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

mod request;
mod data;
mod condition;
mod flow;
mod extract;
mod assert;
mod workload;
mod background;
mod retry;
mod inspect;
mod jsflow;
pub(crate) use jsflow::{reset_flow_caches, site_known};

pub use background::{Backgrounds, Held};
pub use retry::Attempt;
pub use inspect::{Inspect, SNAPSHOTS};


/// Why an iteration ends early.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Abort {
    BreakLoop,
    ContinueLoop,
    NextIteration,
    StopUser,
    StopTest,
    /// A step inside a `retry` failed: the attempt ends. Never leaves its `retry`.
    FailedAttempt,
}

/// A running transaction: what its steps add up to.
struct Tx {
    started: Instant,
    id: String,
    name: String,
    failed: Cell<bool>,
    sent: Cell<u64>,
    received: Cell<u64>,
}

/// What one virtual user owns.
pub struct User<'p> {
    pub program: &'p Program,
    pub vars: RefCell<Vec<Option<String>>>,
    pub client: Client,
    pub rng: RefCell<fastrand::Rng>,
    pub recorder: Rc<RefCell<Recorder>>,
    pub csv_cursors: RefCell<Vec<usize>>,
    /// The CSV files of the profile this user runs under; empty without any.
    pub profile_data: &'p [CsvSource],
    pub on_error: OnError,
    /// Variables scripts created under names the plan does not use.
    pub extra: RefCell<std::collections::HashMap<String, String>>,
    /// The matches of the last `which: all` extraction per variable, so `forEach` gets them
    /// whole even when one holds a newline. Empty (no allocation) unless the plan uses `all`.
    pub lists: RefCell<std::collections::HashMap<usize, Vec<String>>>,
    /// The worker thread's script engine, shared by its users.
    pub scripts: Option<Rc<RefCell<crate::script::Engine>>>,
    pub id: u64,
    pub iteration: Cell<u64>,
    pub verbose: bool,
    /// The workload's `maxRate`, waited for before every request.
    pub max_rate: Option<Throttle>,
    /// Next turn per per-user rate limit; empty when the plan has none.
    pub turns: Box<[Cell<u64>]>,
    /// What scripts keep per user (`vu.*`, `stop.*`); `None` when the plan has no script.
    pub script: Option<Box<crate::script::UserState>>,
    /// The user itself, for background branches to hold; set by [`Held`].
    pub me: std::rc::Weak<User<'p>>,
    /// Background branches; `None` when the plan has no `background` step.
    pub background: Option<Box<Backgrounds<'p>>>,
    /// Something failed in this iteration; noted only when the plan has `endIfFailed`.
    pub failed: Cell<bool>,
    /// PROTOTYPE: the user's object in an async JavaScript flow, kept across iterations.
    pub js_vu: RefCell<Option<v8::Global<v8::Object>>>,
    pub js_names: RefCell<std::collections::HashMap<usize,String>>,
    pub js_background_keys: RefCell<std::collections::HashMap<String,usize>>,
}

/// A response as assertions and extractors see it. The body is parsed as JSON at most once.
pub(super) struct Seen<'r> {
    pub(super) response: &'r Response,
    pub(super) text: std::borrow::Cow<'r, str>,
    json: std::cell::OnceCell<Option<serde_json::Value>>,
    pub(super) elapsed: Duration,
    /// The request as it was last sent (after redirects), when it could be prepared.
    pub(super) prepared: Option<&'r Prepared>,
}

impl Seen<'_> {
    pub(super) fn json(&self) -> Option<&serde_json::Value> {
        self.json.get_or_init(|| serde_json::from_str(&self.text).ok()).as_ref()
    }
}

type Step<'a> = Pin<Box<dyn Future<Output = Result<(), Abort>> + 'a>>;

impl<'p> User<'p> {
    /// A validation run does not wait for think time, delays or pacing, unless asked to.
    pub(super) fn skips_pauses(&self) -> bool { self.verbose && !self.program.think_time }

    pub fn new(program: &'p Program, client: Client, recorder: Rc<RefCell<Recorder>>, on_error: OnError, scripts: Option<Rc<RefCell<crate::script::Engine>>>, id: u64, verbose: bool) -> User<'p> {
        User {
            program,
            vars: RefCell::new(vec![None; program.vars.len()]),
            client,
            rng: RefCell::new(program.seed.map(|seed| fastrand::Rng::with_seed(seed ^ id.wrapping_mul(0x9e3779b97f4a7c15))).unwrap_or_default()),
            recorder,
            csv_cursors: RefCell::new(vec![0; program.csv_sources]),
            profile_data: &[],
            on_error,
            extra: RefCell::new(std::collections::HashMap::new()),
            lists: RefCell::new(std::collections::HashMap::new()),
            id,
            iteration: Cell::new(0),
            verbose,
            max_rate: None,
            turns: (0..program.user_turns).map(|_| Cell::new(0)).collect(),
            script: (!program.scripts.is_empty()).then(Box::default),
            scripts,
            me: std::rc::Weak::new(),
            background: program.background.then(|| Box::new(Backgrounds::new())),
            failed: Cell::new(false),
            js_vu: RefCell::new(None),
            js_names: RefCell::new(Default::default()),
            js_background_keys: RefCell::new(Default::default()),
        }
    }

    /// Runs a script for this user.
    fn script(&self, id: usize, request: Option<&RefCell<Prepared>>, response: Option<&Response>) -> Result<bool, String> {
        self.script_with(id, request, response, None)
    }

    /// Runs a script for this user, with a sample or response verdict it may change.
    fn script_with(&self, id: usize, request: Option<&RefCell<Prepared>>, response: Option<&Response>, result: Option<&RefCell<crate::script::Outcome>>) -> Result<bool, String> {
        let engine = self.scripts.as_ref().ok_or("the plan has scripts but no script engine was started")?;
        engine.borrow_mut().run(id, &self.script_call(request, response, result))
    }

    fn script_call<'a>(&'a self, request: Option<&'a RefCell<Prepared>>, response: Option<&'a Response>, result: Option<&'a RefCell<crate::script::Outcome>>) -> crate::script::Call<'a> {
        crate::script::Call { params: Some(&self.program.params), vars: &self.vars, extra: &self.extra, slots: &self.program.slots, request, response, user: self.id, iteration: self.iteration.get(), verbose: self.verbose, client: Some(&self.client), result, state: self.script.as_deref() }
    }

    /// A `stop.*()` a script asked for, once.
    fn script_stop(&self) -> Option<Abort> {
        self.script.as_ref()?.stop.take().map(|stop| match stop {
            crate::script::Stop::Iteration => Abort::NextIteration,
            crate::script::Stop::User => Abort::StopUser,
            crate::script::Stop::Test => Abort::StopTest,
        })
    }

    /// A script step or condition that failed is counted like a failed request, so it shows
    /// in the results.
    fn script_failed(&self, id: usize, error: &str, tx: Option<&Tx>) -> Result<(), Abort> {
        let name = format!("script: {}", self.program.scripts[id].name);
        self.execution_failed(&name, error, tx)
    }

    fn execution_failed(&self, name: &str, error: &str, tx: Option<&Tx>) -> Result<(), Abort> {
        self.recorder.borrow_mut().record(&Sample { transaction_id: tx.map(|t| t.id.as_str()), transaction_started: tx.map(|t| t.started), response_stats: None, source_path: None, kind: Kind::Request, name, ok: false, elapsed: Duration::ZERO, latency: Duration::ZERO, connect: None, sent: 0, received: 0, status: 0, error: Some(error), parent: tx.map(|t| t.name.as_str()), detail: None });
        if let Some(tx) = tx {
            tx.failed.set(true);
        }
        self.error_abort()
    }

    pub fn set(&self, slot: usize, value: String) {
        self.vars.borrow_mut()[slot] = Some(value);
    }

    /// Fills in a template for this user: variables, function calls and expressions.
    pub(crate) fn render(&self, tpl: &Tpl) -> String {
        let mut out = String::new();
        self.render_into(tpl, &mut out);
        out
    }

    fn render_into(&self, tpl: &Tpl, out: &mut String) {
        if !tpl.is_dynamic() {
            return tpl.render_into(&self.vars.borrow(), &self.program.vars, out);
        }
        // Piece by piece, holding the variables only briefly: an expression may set one.
        for seg in &tpl.0 {
            match seg {
                Seg::Call(function, arguments) => {
                    let arguments: Vec<String> = arguments.iter().map(|a| self.render(a)).collect();
                    let mut context = crate::functions::Context { rng: &mut self.rng.borrow_mut(), user: self.id, iteration: self.iteration.get(), slots: &self.program.slots, vars: &self.vars, extra: &self.extra, params: &self.program.params };
                    if let Err(error) = function(&mut context, &arguments, out) {
                        self.recorder.borrow_mut().record(&Sample { transaction_id: None, transaction_started: None, response_stats: None, source_path: None, kind: Kind::Request, name: "Template function", ok: false, elapsed: Duration::ZERO, latency: Duration::ZERO, connect: None, sent: 0, received: 0, status: 0, error: Some(&error), parent: None, detail: None });
                    }
                }
                Seg::Expr(id) => {
                    let value = self.scripts.as_ref().ok_or_else(|| "the plan has expressions but no script engine was started".to_owned()).and_then(|engine| {
                        engine.borrow_mut().value(*id, &self.script_call(None, None, None))
                    });
                    match value {
                        Ok(text) => out.push_str(&text),
                        // Counted as a failed step; the text gets nothing for it.
                        Err(error) => drop(self.script_failed(*id, &error, None)),
                    }
                }
                plain => Tpl::segment_into(plain, &self.vars.borrow(), &self.program.vars, out),
            }
        }
    }

    /// Runs checks and extractors. Returns what failed, in the author's terms.
    /// Runs the request's assertions and extractors; returns what is wrong, if anything.
    fn evaluate(&self, request: &Request, response: &Response, elapsed: Duration, prepared: Option<&Prepared>) -> Vec<String> {
        let seen = Seen { response, text: response_text(&response.body), json: std::cell::OnceCell::new(), elapsed, prepared };
        let mut problems = Vec::new();
        // As in JMeter: extractors first, so assertions see what this response set.
        self.extract(request, &seen, &mut problems);
        self.check(request, &seen, &mut problems);
        problems
    }
}

/// Most textual responses are valid UTF-8. Validate them using the faster checked path,
/// retaining the standard replacement behavior for malformed response bodies.
fn response_text(body: &[u8]) -> std::borrow::Cow<'_, str> {
    match std::str::from_utf8(body) {
        Ok(text) => std::borrow::Cow::Borrowed(text),
        Err(_) => String::from_utf8_lossy(body),
    }
}

#[cfg(test)]
mod response_text_tests {
    use super::response_text;
    use std::borrow::Cow;

    #[test]
    fn valid_utf8_stays_borrowed() {
        for text in ["", "ASCII response", "Café 日本語 🦀", "embedded\0nul"] {
            assert!(matches!(response_text(text.as_bytes()), Cow::Borrowed(value) if value == text));
        }
        let large = "response body ".repeat(8192);
        assert!(matches!(response_text(large.as_bytes()), Cow::Borrowed(value) if value.as_ptr() == large.as_ptr()));
    }

    #[test]
    fn malformed_utf8_preserves_lossy_replacement() {
        let cases: &[&[u8]] = &[
            b"before\xffafter", b"\x80\xbf", b"\xc0\xaf", b"\xed\xa0\x80",
            b"\xf4\x90\x80\x80", b"\xe2\x82", b"\xf0\x9f\xa6", b"\xe2(\xa1",
        ];
        for body in cases {
            assert_eq!(response_text(body), String::from_utf8_lossy(body));
            assert!(matches!(response_text(body), Cow::Owned(_)));
        }
        // Exercise malformed bytes at the end of a large otherwise-valid response.
        let mut body = vec![b'a'; 65536];
        body.extend_from_slice(b"\xf0\x9f");
        assert_eq!(response_text(&body), String::from_utf8_lossy(&body));
    }
}

fn json_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

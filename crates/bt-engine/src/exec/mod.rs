//! Runs a flow for one virtual user.

use crate::http::{Client, Prepared, Response};
use crate::metrics::{Kind, Recorder, Sample};
use crate::program::OnError;
use crate::program::*;
use bytes::Bytes;
use futures_util::StreamExt;
use http::HeaderValue;
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

mod assert;
mod background;
mod browser_sample;
mod data;
mod extract;
mod flow;
mod inspect;
mod jsflow;
mod request;
mod retry;
pub(crate) mod socket_sample;
pub(crate) use jsflow::{reset_flow_caches, site_known};

pub use background::{Backgrounds, Held};
pub use inspect::{Inspect, SNAPSHOTS};
pub use retry::Attempt;

/// Why an iteration ends early.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Abort {
    NextIteration,
    StopUser,
    StopTest,
    /// A request inside a `vu.retry` attempt failed: the attempt ends.
    FailedAttempt,
}

/// A running transaction: what its steps add up to.
struct Tx {
    labels: Option<std::sync::Arc<bt_sink::Labels>>,
    sum_samples: bool,
    sample_time: Cell<Duration>,
    exclude_timers: bool,
    // Timer pauses of concurrent branches overlap and can finish out of start order.
    intervals: Option<RefCell<Vec<(Instant, Instant)>>>,
    started: Instant,
    /// When it ended, when that was before it was recorded: it waited for the response bodies
    /// of its browser requests.
    ended: Cell<Option<Instant>>,
    id: String,
    name: String,
    failed: Cell<bool>,
    sent: Cell<u64>,
    received: Cell<u64>,
    /// What a browser transaction reports of the browser as it ends: its error, the page's
    /// screenshot.
    browser: RefCell<Option<browser_sample::BrowserTxEnd>>,
    /// What nested browser transactions did after their end (response bodies, screenshots):
    /// left out of this one's duration too.
    excluded: RefCell<Vec<(Instant, Instant)>>,
}

/// Adds `start..end` to `spans`, kept sorted and without overlaps.
fn merge_span(spans: &mut Vec<(Instant, Instant)>, start: Instant, end: Instant) {
    let first = spans.partition_point(|&(_, b)| b < start);
    let last = spans.partition_point(|&(a, _)| a <= end);
    let merged = if last > first {
        (start.min(spans[first].0), end.max(spans[last - 1].1))
    } else {
        (start, end)
    };
    spans.splice(first..last, [merged]);
}

impl Tx {
    fn add_interval(&self, start: Instant, end: Instant) {
        if let Some(intervals) = &self.intervals {
            merge_span(&mut intervals.borrow_mut(), start, end);
        }
    }

    fn add_sample(&self, elapsed: Duration) {
        self.sample_time
            .set(self.sample_time.get().saturating_add(elapsed));
    }
}

impl<'a> Sample<'a> {
    /// The result ran in `tx`, when there is one.
    fn in_transaction(self, tx: Option<&'a Tx>) -> Self {
        Sample {
            parent: tx.map(|t| t.name.as_str()),
            transaction_id: tx.map(|t| t.id.as_str()),
            transaction_started: tx.map(|t| t.started),
            ..self
        }
    }
}

/// Single-threaded broadcast signal for tasks on one worker thread.
///
/// Polling a pending wait performs a single non-atomic `bool` load, and registering/dropping a
/// waiter touches only a thread-local `RefCell` (no atomics, no cross-worker mutex).
#[derive(Clone, Default)]
pub(crate) struct LocalSignal(Rc<LocalSignalInner>);

#[derive(Default)]
struct LocalSignalInner {
    fired: Cell<bool>,
    waiters: RefCell<Vec<Option<std::task::Waker>>>,
    free: RefCell<Vec<usize>>,
}

impl LocalSignal {
    pub(crate) fn is_triggered(&self) -> bool {
        self.0.fired.get()
    }

    pub(crate) fn trigger(&self) {
        if self.0.fired.replace(true) {
            return;
        }
        let waiters = std::mem::take(&mut *self.0.waiters.borrow_mut());
        self.0.free.borrow_mut().clear();
        for waker in waiters.into_iter().flatten() {
            waker.wake();
        }
    }

    pub(crate) fn wait(&self) -> LocalWait {
        LocalWait {
            signal: self.clone(),
            slot: None,
        }
    }
}

pub(crate) struct LocalWait {
    signal: LocalSignal,
    slot: Option<usize>,
}

impl std::future::Future for LocalWait {
    type Output = ();

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<()> {
        let this = self.get_mut();
        if this.signal.0.fired.get() {
            return std::task::Poll::Ready(());
        }
        let mut waiters = this.signal.0.waiters.borrow_mut();
        if let Some(slot) = this.slot {
            // Only dropping this wait or firing the signal can remove its waker.
            waiters[slot].as_mut().unwrap().clone_from(cx.waker());
        } else {
            let waker = cx.waker().clone();
            let slot = match this.signal.0.free.borrow_mut().pop() {
                Some(index) => {
                    waiters[index] = Some(waker);
                    index
                }
                None => {
                    let index = waiters.len();
                    waiters.push(Some(waker));
                    index
                }
            };
            this.slot = Some(slot);
        }
        std::task::Poll::Pending
    }
}

impl Drop for LocalWait {
    fn drop(&mut self) {
        if let Some(slot) = self.slot.take()
            && !self.signal.0.fired.get()
        {
            let mut waiters = self.signal.0.waiters.borrow_mut();
            waiters[slot] = None;
            self.signal.0.free.borrow_mut().push(slot);
        }
    }
}

#[cfg(test)]
mod local_signal_tests {
    use super::LocalSignal;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Context, Wake, Waker};

    #[derive(Default)]
    struct WakeCount(AtomicUsize);

    impl Wake for WakeCount {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn cancellation_and_repolling_only_wake_current_waiters_once() {
        let signal = LocalSignal::default();
        let stale = Arc::new(WakeCount::default());
        let live = Arc::new(WakeCount::default());
        let stale_waker = Waker::from(stale.clone());
        let live_waker = Waker::from(live.clone());
        let mut old = Context::from_waker(&stale_waker);
        let mut current = Context::from_waker(&live_waker);
        let mut waits: Vec<_> = (0..3000).map(|_| Box::pin(signal.wait())).collect();
        for wait in &mut waits {
            assert!(wait.as_mut().poll(&mut old).is_pending());
        }
        waits.truncate(1500);
        waits.extend((0..1500).map(|_| Box::pin(signal.wait())));
        for wait in &mut waits {
            assert!(wait.as_mut().poll(&mut current).is_pending());
            assert!(wait.as_mut().poll(&mut current).is_pending());
        }
        assert_eq!(signal.0.waiters.borrow().len(), waits.len());
        signal.trigger();
        signal.trigger();
        assert_eq!(stale.0.load(Ordering::Relaxed), 0);
        assert_eq!(live.0.load(Ordering::Relaxed), waits.len());
        for wait in &mut waits {
            assert!(wait.as_mut().poll(&mut current).is_ready());
        }
        assert!(std::pin::pin!(signal.wait()).poll(&mut current).is_ready());
    }
}

/// A worker-wide stop signal for load-test users.
pub struct RunStop {
    flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
    script: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    signal: std::cell::OnceCell<LocalSignal>,
}

impl RunStop {
    pub fn new(flag: std::sync::Arc<std::sync::atomic::AtomicBool>) -> Self {
        Self {
            flag,
            script: None,
            signal: Default::default(),
        }
    }

    /// Scheduling observes script stops as well as external stops. Active requests
    /// retain their own cancellation and teardown semantics.
    pub(crate) fn for_schedule(
        flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
        script: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Self {
        Self {
            script: Some(script),
            ..Self::new(flag)
        }
    }

    pub(crate) async fn wait(&self) {
        use std::sync::atomic::Ordering;
        let signal = self.signal.get_or_init(|| {
            let signal = LocalSignal::default();
            if self.flag.load(Ordering::Relaxed)
                || self
                    .script
                    .as_ref()
                    .is_some_and(|s| s.load(Ordering::Relaxed))
            {
                signal.trigger();
                return signal;
            }
            let weak = Rc::downgrade(&signal.0);
            let flag = self.flag.clone();
            let script = self.script.clone();
            let interval = Duration::from_millis(if script.is_some() { 100 } else { 10 });
            tokio::task::spawn_local(async move {
                while weak.strong_count() > 0 {
                    if flag.load(Ordering::Relaxed)
                        || script.as_ref().is_some_and(|s| s.load(Ordering::Relaxed))
                    {
                        if let Some(inner) = weak.upgrade() {
                            LocalSignal(inner).trigger();
                        }
                        break;
                    }
                    tokio::time::sleep(interval).await;
                }
            });
            signal
        });
        signal.wait().await;
    }
}

/// What one virtual user owns.
pub struct User<'p> {
    pub run_stop: Option<&'p RunStop>,
    pub validation_flow: Option<(&'p str, &'p str)>,
    pub program: &'p Program,
    pub vars: RefCell<Vec<Option<String>>>,
    pub client: Client,
    udp: crate::udp::Sockets,
    sse: crate::sse::Sessions,
    websockets: crate::websocket::Sessions,
    pub rng: RefCell<fastrand::Rng>,
    pub recorder: Rc<RefCell<Recorder>>,
    pub csv_cursors: RefCell<Vec<usize>>,
    /// The CSV files of the profile this user runs under; empty without any.
    pub profile_data: &'p [CsvSource],
    pub on_error: OnError,
    /// Variables template functions created under names the plan does not use.
    pub extra: RefCell<std::collections::HashMap<String, String>>,
    /// The matches of the last `which: all` extraction per variable, so `vu.vars` gets them
    /// whole even when one holds a newline. Empty (no allocation) unless a flow uses `all`.
    pub lists: RefCell<std::collections::HashMap<usize, Vec<String>>>,
    /// JMeter's numbered names of a `compat: jmeterNames` extraction (`_1`, `_1_g1`,
    /// `_matchNr`, as suffixes of the extractor's name), by the extractor's slot, until the
    /// flow's request takes them into `vu.vars`.
    pub numbered: RefCell<std::collections::HashMap<usize, Vec<(String, String)>>>,
    /// The worker thread's script engine, shared by its users.
    pub scripts: Option<Rc<RefCell<crate::script::Engine>>>,
    pub id: u64,
    pub iteration: Cell<u64>,
    /// A closed slot creates a fresh user for every iteration.
    pub(crate) fresh_iteration: bool,
    /// The slot must finish this wait after dropping the completed script.
    pub(crate) terminal_wait: Cell<Option<tokio::time::Instant>>,
    /// A data file with `onEnd: "stopUser"` ran out for this user.
    pub data_ended: Cell<bool>,
    pub verbose: bool,
    /// What scripts keep per user (`vu.*`, `stop.*`); `None` when the plan has no script.
    pub script: Option<Box<crate::script::UserState>>,
    /// The user itself, for background branches to hold; set by [`Held`].
    pub me: std::rc::Weak<User<'p>>,
    /// Background branches; `None` when the plan has no flow.
    pub background: Option<Box<Backgrounds<'p>>>,
    /// The user's object in its flow (`vu`), kept across iterations.
    pub js_vu: RefCell<Option<v8::Global<v8::Object>>>,
    pub js_names: RefCell<std::collections::HashMap<usize, String>>,
    pub js_background_keys: RefCell<std::collections::HashMap<String, usize>>,
    /// The test is ending for this user (its hard stop, or Stop in a validation): a request
    /// cancelled now is interrupted, not failed. Set and cleared by the runner around the
    /// cancellation only; read only when a sent request is dropped.
    pub ending: Cell<bool>,
    /// The user's browser connection; only in a run with a browser flow.
    pub browser: Option<Box<crate::browser::Session>>,
    /// A validation's pause switch: the flow holds at its next step boundary while it is on.
    pub pause: Option<std::sync::Arc<crate::Pause>>,
}

/// A response as assertions and extractors see it. The body is UTF-8 validated and parsed as
/// JSON at most once, and only when an extractor or assertion actually reads it.
pub(super) struct Seen<'r> {
    pub(super) response: &'r Response,
    text: std::cell::OnceCell<std::borrow::Cow<'r, str>>,
    json: std::cell::OnceCell<Option<serde_json::Value>>,
    pub(super) elapsed: Duration,
    /// The request as it was last sent (after redirects), when it could be prepared.
    pub(super) prepared: Option<&'r Prepared>,
}

impl<'r> Seen<'r> {
    pub(super) fn text(&self) -> &str {
        self.text
            .get_or_init(|| response_text(&self.response.body))
            .as_ref()
    }

    pub(super) fn json(&self) -> Option<&serde_json::Value> {
        self.json
            .get_or_init(|| serde_json::from_str(self.text()).ok())
            .as_ref()
    }
}

impl<'p> User<'p> {
    pub(crate) fn run_stopped(&self) -> bool {
        self.run_stop
            .is_some_and(|stop| stop.flag.load(std::sync::atomic::Ordering::Relaxed))
    }

    async fn pause(&self, duration: Duration) {
        if let Some(stop) = self.run_stop {
            tokio::select! {
                _ = self.sleep(duration) => {},
                _ = stop.wait() => {},
            }
        } else {
            self.sleep(duration).await;
        }
    }

    /// A validation run does not wait for think time, delays or pacing, unless asked to.
    pub(super) fn skips_pauses(&self) -> bool {
        self.verbose && !self.program.think_time
    }

    pub fn new(
        program: &'p Program,
        client: Client,
        recorder: Rc<RefCell<Recorder>>,
        on_error: OnError,
        scripts: Option<Rc<RefCell<crate::script::Engine>>>,
        id: u64,
        verbose: bool,
    ) -> User<'p> {
        User {
            run_stop: None,
            validation_flow: None,
            program,
            vars: RefCell::new(vec![None; program.vars.len()]),
            client,
            udp: Default::default(),
            sse: Default::default(),
            websockets: Default::default(),
            rng: RefCell::new(
                program
                    .seed
                    .map(|seed| {
                        fastrand::Rng::with_seed(seed ^ id.wrapping_mul(0x9e3779b97f4a7c15))
                    })
                    .unwrap_or_default(),
            ),
            recorder,
            csv_cursors: RefCell::new(vec![0; program.csv_sources]),
            profile_data: &[],
            on_error,
            extra: RefCell::new(std::collections::HashMap::new()),
            lists: RefCell::new(std::collections::HashMap::new()),
            numbered: RefCell::new(std::collections::HashMap::new()),
            id,
            iteration: Cell::new(0),
            fresh_iteration: false,
            terminal_wait: Cell::new(None),
            data_ended: Cell::new(false),
            verbose,
            script: (!program.scripts.is_empty()).then(Box::default),
            scripts,
            me: std::rc::Weak::new(),
            background: program.has_flows().then(|| Box::new(Backgrounds::new())),
            js_vu: RefCell::new(None),
            js_names: RefCell::new(Default::default()),
            js_background_keys: RefCell::new(Default::default()),
            ending: Cell::new(false),
            browser: None,
            pause: None,
        }
    }

    fn script_call(&self) -> crate::script::Call<'_> {
        crate::script::Call {
            params: Some(&self.program.params),
            user: self.id,
            iteration: self.iteration.get(),
            verbose: self.verbose,
            secret_inputs: self.program.secret_inputs,
            info_log: self.program.info_log,
            client: Some(&self.client),
            state: self.script.as_deref(),
            browser: self.browser.as_deref(),
        }
    }

    /// The user ended normally: its browser session for the next new user, when the glue finds
    /// that its context and page can be reset to a new user's state (`script/browser.js`,
    /// `release`). None otherwise, and with `newUserContext: "new"`: the session then closes
    /// with the user, as does its context in the browser.
    pub(crate) fn browser_handover(&self) -> Option<crate::browser::Idle> {
        let session = self.browser.as_deref()?;
        session.reuse_key()?;
        if session.closed().is_some() {
            return None;
        }
        // A session the user took over and never used goes on as it came.
        if session.unused_glue() {
            return session.hand_over(None);
        }
        if !session.connected() {
            return None;
        }
        let engine = self.scripts.clone()?;
        let vu = self.js_vu.borrow().clone()?;
        let ops = crate::script::FlowOps::default();
        let state =
            engine
                .try_borrow_mut()
                .ok()?
                .flow_browser_release(&vu, &self.script_call(), &ops);
        session.hand_over(Some(state?))
    }

    /// A `stop.*()` a script asked for, once.
    fn script_stop(&self) -> Option<Abort> {
        self.script.as_ref()?.stop.take().map(|stop| match stop {
            crate::script::Stop::Iteration => Abort::NextIteration,
            crate::script::Stop::User => Abort::StopUser,
            crate::script::Stop::DataEnd => {
                self.data_ended.set(true);
                Abort::StopUser
            }
            crate::script::Stop::Test => Abort::StopTest,
        })
    }

    fn execution_failed(&self, name: &str, error: &str, tx: Option<&Tx>) -> Result<(), Abort> {
        self.recorder.borrow_mut().record(&Sample {
            flow: self.validation_flow,
            ..Sample::failed_request(name, error).in_transaction(tx)
        });
        if let Some(tx) = tx {
            tx.failed.set(true);
        }
        self.error_abort()
    }

    pub fn set(&self, slot: usize, value: String) {
        self.vars.borrow_mut()[slot] = Some(value);
    }

    /// Fills in a template for this user: variables and function calls.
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
                    let mut context = crate::functions::Context {
                        rng: &mut self.rng.borrow_mut(),
                        user: self.id,
                        iteration: self.iteration.get(),
                        slots: &self.program.slots,
                        vars: &self.vars,
                        extra: &self.extra,
                        params: &self.program.params,
                    };
                    if let Err(error) = function(&mut context, &arguments, out) {
                        self.recorder.borrow_mut().record(&Sample {
                            flow: self.validation_flow,
                            ..Sample::failed_request("Template function", &error)
                        });
                    }
                }
                plain => Tpl::segment_into(plain, &self.vars.borrow(), &self.program.vars, out),
            }
        }
    }

    /// Runs the request's extractors and checks; returns what is wrong, if anything.
    fn evaluate(
        &self,
        request: &Request,
        response: &Response,
        elapsed: Duration,
        prepared: Option<&Prepared>,
    ) -> Vec<String> {
        let seen = Seen {
            response,
            text: std::cell::OnceCell::new(),
            json: std::cell::OnceCell::new(),
            elapsed,
            prepared,
        };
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

fn json_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod response_text_tests {
    use super::response_text;
    use std::borrow::Cow;

    #[test]
    fn valid_utf8_stays_borrowed() {
        for text in ["", "ASCII response", "Café 日本語 🦀", "embedded\0nul"] {
            assert!(
                matches!(response_text(text.as_bytes()), Cow::Borrowed(value) if value == text)
            );
        }
        let large = "response body ".repeat(8192);
        assert!(
            matches!(response_text(large.as_bytes()), Cow::Borrowed(value) if value.as_ptr() == large.as_ptr())
        );
    }

    #[test]
    fn malformed_utf8_preserves_lossy_replacement() {
        let cases: &[&[u8]] = &[
            b"before\xffafter",
            b"\x80\xbf",
            b"\xc0\xaf",
            b"\xed\xa0\x80",
            b"\xf4\x90\x80\x80",
            b"\xe2\x82",
            b"\xf0\x9f\xa6",
            b"\xe2(\xa1",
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

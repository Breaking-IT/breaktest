//! Executes a flow's asynchronous JavaScript through the native HTTP, check and report path.
use super::*;
use crate::program::{OnError, Phase};
use crate::script::{Extracted, FlowOps, FlowState, NativeResponse, Op, Resolver, Settle};
use futures_util::stream::FuturesUnordered;
use serde_json::Value;

mod shape;
mod site;

use shape::Shape;
pub(crate) use site::site_known;

type Waiting<'a> = Pin<Box<dyn Future<Output = (Resolver, Settle, Option<Abort>)> + 'a>>;
// Construct the operation in its own frame. Rare, large operation futures otherwise
// increase the stack probed on every poll of the main JavaScript dispatcher.
#[inline(never)]
fn pending_operation<'a, F>(make: impl FnOnce() -> F) -> Waiting<'a>
where
    F: Future<Output = (Resolver, Settle, Option<Abort>)> + 'a,
{
    // Allocated first, so the operation is built in place. `Box::pin(make())` builds it on
    // the stack and then copies its full size, a request's included, to the heap.
    Box::into_pin(Box::write(Box::new_uninit(), make()))
}
fn flow_error_abort(flow: &JsFlow, ops: &FlowOps, fallback: Option<Abort>) -> Option<Abort> {
    if flow.phase == Phase::Setup {
        return Some(Abort::StopUser);
    }
    ops.policy.get().map_or(fallback, OnError::abort)
}

enum SingleOp {
    Sleep {
        terminal: bool,
        resolver: Resolver,
        duration: Duration,
        skipped: bool,
        transaction: Option<Rc<Tx>>,
    },
    Send {
        resolver: Resolver,
        shape: Result<Rc<Shape>, String>,
        discard: bool,
        response_mask: u8,
        after: Option<v8::Global<v8::Function>>,
        tx: Option<Rc<Tx>>,
        attempt: Option<Rc<Attempt>>,
    },
}

struct FlowCleanup<'a, 'p> {
    user: &'a User<'p>,
    engine: Rc<RefCell<crate::script::Engine>>,
    vu: v8::Global<v8::Object>,
    ops: &'a FlowOps,
}
impl Drop for FlowCleanup<'_, '_> {
    fn drop(&mut self) {
        if let Ok(mut engine) = self.engine.try_borrow_mut() {
            engine.flow_close(&self.vu, &self.user.script_call(), self.ops);
        }
    }
}
impl<'p> User<'p> {
    async fn exec_js_sleep(
        &self,
        duration: Duration,
        skipped: bool,
        transaction: Option<Rc<Tx>>,
        outer: Option<&Tx>,
        resolver: Resolver,
    ) -> (Resolver, Settle, Option<Abort>) {
        if !skipped {
            let started = Instant::now();
            self.pause(duration).await;
            if let Some(tx) = transaction.as_deref().or(outer) {
                tx.add_interval(started, Instant::now());
            }
        }
        (resolver, Settle::Undefined, None)
    }

    #[allow(clippy::too_many_arguments)]
    async fn exec_js_send(
        &self,
        flow: &'p JsFlow,
        shape: Result<Rc<Shape>, String>,
        discard: bool,
        response_mask: u8,
        after: Option<v8::Global<v8::Function>>,
        tx: Option<Rc<Tx>>,
        outer: Option<&Tx>,
        attempt: Option<Rc<Attempt>>,
        engine: &Rc<RefCell<crate::script::Engine>>,
        ops: &FlowOps,
        resolver: Resolver,
    ) -> (Resolver, Settle, Option<Abort>) {
        let shape = match shape {
            Ok(s) => s,
            Err(e) => return (resolver, Settle::Reject(e), None),
        };
        if self.run_stopped() {
            return (resolver, Settle::Undefined, None);
        }
        let mut handle = None;
        let mut responded = false;
        let mut sample_failed = false;
        let mask = if after.is_some() {
            15
        } else if discard {
            0
        } else {
            response_mask
        };
        let keep_body = mask & 1 != 0;
        let keep_headers = mask & 2 != 0;
        let keep_request = mask & 4 != 0;
        let keep_extracted = mask & 8 != 0;
        let mut hook = |response: &crate::http::Response,
                        prepared: &crate::http::Prepared,
                        problems: &mut Vec<String>| {
            // Timed only when an `after` runs: the value is reported as its duration.
            let hook_started = (after.is_some() && !prepared.is_preflight).then(Instant::now);
            responded = true;
            // The user's `vu.vars` keeps each extracted name that has a value. A
            // `which: "all"` extractor always gives a list: its matches (taken, not
            // copied, from what `extract` collected), `[default]`, or `[]`. Other
            // extractors pay nothing for it.
            let mut values: Vec<(String, Extracted)> =
                if prepared.is_preflight || shape.extracted.is_empty() {
                    Vec::new()
                } else {
                    let vars = self.vars.borrow();
                    shape
                        .extracted
                        .iter()
                        .filter_map(|(n, s, all)| {
                            let value = if *all {
                                Extracted::List(match self.lists.borrow_mut().remove(s) {
                                    Some(found) => found.into(),
                                    None => vars.get(*s).cloned().flatten().map_or_else(
                                        || Rc::from([]),
                                        |default| Rc::from([default]),
                                    ),
                                })
                            } else {
                                Extracted::Text(vars.get(*s)?.clone()?)
                            };
                            Some((n.clone(), value))
                        })
                        .collect()
                };
            // JMeter's numbered names of `compat: jmeterNames` extractors: `vu.vars` only.
            if !prepared.is_preflight && !shape.extracted.is_empty() {
                let mut numbered = self.numbered.borrow_mut();
                if !numbered.is_empty() {
                    let mut vars = ops.vars.borrow_mut();
                    for (n, s, _) in shape.extracted.iter() {
                        for (suffix, value) in numbered.remove(s).into_iter().flatten() {
                            vars.push((format!("{n}{suffix}"), Extracted::Text(value)));
                        }
                    }
                }
            }
            // Move values directly into vu.vars when the response needs no snapshot.
            if !keep_extracted {
                ops.vars.borrow_mut().extend(std::mem::take(&mut values));
            } else if !values.is_empty() {
                ops.vars.borrow_mut().extend(values.iter().cloned());
            }
            if discard {
                sample_failed = !problems.is_empty();
                return Default::default();
            }
            if mask == 0 {
                sample_failed = !problems.is_empty();
                handle = Some(Settle::Metadata {
                    ok: !sample_failed,
                    status: response.status,
                    latency: response.latency.as_secs_f64() * 1000.0,
                    duration: response.elapsed.as_secs_f64() * 1000.0,
                    size: response.received,
                });
                return Default::default();
            }
            let extracted = values.into_iter().collect();

            let native = NativeResponse {
                request: keep_request
                    .then(|| Box::new(crate::script::HttpRequestSnapshot::new(prepared))),
                read_once: false,
                ok: problems.is_empty(),
                latency: response.latency.as_secs_f64() * 1000.0,
                size: response.received,
                status: response.status,
                duration: response.elapsed.as_secs_f64() * 1000.0,
                headers: if keep_headers {
                    crate::script::FlatHeaders::new(&response.headers)
                } else {
                    Default::default()
                },
                body: (keep_body && response.body_unavailable.is_none())
                    .then(|| response.body.clone()),
                body_unavailable: response.body_unavailable.clone(),
                extracted,
            };
            let after = after.as_ref().filter(|_| !prepared.is_preflight);
            let mut set = crate::http::SampleOverride::default();
            match engine.borrow_mut().flow_response(
                native,
                after,
                &self.script_call(),
                ops,
                problems,
                &mut set,
            ) {
                Ok(h) => handle = Some(h),
                Err(e) => problems.push(e),
            }
            sample_failed = !problems.is_empty();
            crate::exec::request::Hooked {
                after: hook_started.map(|started| started.elapsed()),
                set,
            }
        };
        {
            let mut vars = self.vars.borrow_mut();
            if vars.len() <= shape.last_slot {
                vars.resize(shape.last_slot + 1, None);
            }
            for (name, slot, _) in shape.extracted.iter() {
                vars[*slot] = None;
                self.js_names.borrow_mut().insert(*slot, name.clone());
            }
        }
        let base = flow.base_tpl.as_ref().map(|base| self.render(base));
        // Pinned where it is built: awaiting it by value would copy it.
        let result = {
            let request = std::pin::pin!(self.request_with_hook(
                &shape.request,
                base.as_deref().unwrap_or(&flow.base),
                tx.as_deref().or(outer),
                after.is_some(),
                keep_body,
                Some(&mut hook),
            ));
            match attempt.as_ref() {
                Some(a) => a.clone().scope(request).await,
                None => request.await,
            }
        };
        let failed = sample_failed || !responded || result.is_err();
        let abort = if attempt.is_some() {
            None
        } else if failed {
            flow_error_abort(flow, ops, result.err())
        } else {
            None
        };
        let value = if attempt.is_some() && failed {
            Settle::Reject("AttemptFailed: request failed in retry".into())
        } else if discard && responded && abort.is_none() {
            Settle::Undefined
        } else {
            match (handle, abort) {
                (Some(h), None) => h,
                (_, Some(_)) => {
                    Settle::Reject("request failed; flow error policy closed the scope".into())
                }
                (None, None) => Settle::Reject(
                    "TransportError: HTTP request failed before a usable response".into(),
                ),
            }
        };
        (resolver, value, abort)
    }

    pub(super) async fn js_flow(&self, flow: &'p JsFlow, outer: Option<&Tx>) -> Result<(), Abort> {
        self.js_flow_inner(flow, outer, None, None).await
    }
    pub(super) async fn js_flow_inner(
        &self,
        flow: &'p JsFlow,
        outer: Option<&Tx>,
        callback: Option<v8::Global<v8::Function>>,
        child: Option<v8::Global<v8::Object>>,
    ) -> Result<(), Abort> {
        if self.run_stopped() {
            return Err(Abort::StopUser);
        }
        let child_instance = RefCell::new(child);
        let instance = if callback.is_some() {
            &child_instance
        } else {
            &self.js_vu
        };
        let Some(engine) = self.scripts.clone() else {
            return self.execution_failed("flow", "no script engine", outer);
        };
        let mut detachable = false;
        if callback.is_none() && self.browser.is_none() {
            let flags = engine.borrow().flow_flags(flow.script);
            // Only a fresh, single-iteration user without lifecycle work can
            // release its resources before the final timer expires.
            detachable = self.fresh_iteration
                && flow.phase == Phase::Iteration
                && !flags.has_setup
                && !flags.has_teardown
                && !self.verbose;
            match flow.phase {
                Phase::Teardown if !flags.has_teardown => return Ok(()),
                Phase::Setup if !flags.has_setup && !flags.has_state && !self.verbose => {
                    return Ok(());
                }
                _ => {}
            }
        }
        let ops = FlowOps::default();
        if let Some(session) = self.browser.as_deref() {
            session.use_settings(&flow.browser);
            let recorder = self.recorder.borrow();
            session.set_details(
                self.verbose && recorder.json,
                self.verbose,
                recorder.studio_details || recorder.wants.error_details,
                recorder.wants.error_details,
            );
            session.use_pause(self.pause.as_ref());
        }
        if callback.is_none() {
            self.seed_vars(instance.borrow().is_none(), flow.phase, &ops);
            // A validation shows what setup and the iteration start with.
            let phase = match flow.phase {
                Phase::Setup => Some("setup"),
                Phase::Iteration => Some("iteration"),
                _ => None,
            };
            if let Some(phase) = phase
                && self.verbose
                && self.recorder.borrow().json
            {
                let mut event = self.input_variables();
                event.insert("phase".into(), phase.into());
                self.show_flow_event("inputs", event, Instant::now(), outer);
            }
        }
        let started = engine.borrow_mut().flow_start(
            flow.script,
            if callback.is_some() {
                Phase::Background
            } else {
                flow.phase
            },
            &flow.name,
            callback.as_ref(),
            &self.script_call(),
            &mut instance.borrow_mut(),
            &ops,
        );
        let (promise, mut state) = match started {
            Ok(started) => started,
            Err(e) => {
                self.diagnose("TypeScript flow", &e, None);
                return if engine.borrow().flow_is_poisoned()
                    || e.contains("StateInitializationError")
                {
                    Err(Abort::StopTest)
                } else if flow.phase == Phase::Setup {
                    Err(Abort::StopUser)
                } else {
                    Ok(())
                };
            }
        };
        let _cleanup = FlowCleanup {
            user: self,
            engine: engine.clone(),
            vu: instance.borrow().as_ref().unwrap().clone(),
            ops: &ops,
        };
        let mut txs: Vec<Option<Rc<Tx>>> = Vec::new();
        let mut parents: Vec<i32> = Vec::new();
        let mut tx_attempts: Vec<Option<Rc<Attempt>>> = Vec::new();
        let mut attempts: std::collections::HashMap<
            i32,
            (Rc<Attempt>, Option<(Rc<Tx>, bool, u64, u64)>, bool),
        > = std::collections::HashMap::new();
        let mut waiting: FuturesUnordered<Waiting<'_>> = FuturesUnordered::new();
        let mut stop = None;
        let mut unawaited = false;
        let mut closing_deadline = None;
        let mut reported_failure = false;
        // The browser pump's pending wait (see `script/browser.js`). It is not an operation
        // the flow awaits: it neither counts as unawaited when the flow returns nor keeps a
        // stopping flow open, and it is dropped, never settled, when the scope ends.
        let mut browser_wait: Option<Resolver> = None;
        // Browser requests can finish after their transaction or attempt ended: the ended
        // transactions of this scope, and the attempts whose results were dropped.
        let mut ended_txs: std::collections::HashMap<i32, Rc<Tx>> = Default::default();
        // The transactions that ended failed, by index: the one a flow's error names (the
        // glue marks it) is the transaction its diagnostic is of.
        let mut failed_txs: std::collections::HashMap<i32, (String, String)> = Default::default();
        let mut dropped_attempts: std::collections::HashSet<i32> = Default::default();
        // The secrets a validation showed: each once per run of the flow.
        let mut shown_secrets: std::collections::HashSet<String> = Default::default();
        // A paused validation: the operations held from the first step boundary on, in order,
        // since when, and whether the validation was told where the flow holds.
        let pause = self.pause.as_deref();
        let mut held: Vec<Op> = Vec::new();
        let mut held_since: Option<Instant> = None;
        let mut announced = false;
        let outcome = loop {
            if self.run_stopped() {
                if let Some(session) = self.browser.as_deref() {
                    session.discard_held();
                }
                // Finish sends that started before Stop. Leave the JS continuation suspended.
                while waiting.next().await.is_some() {}
                // What the browser measured of the iteration's pages is kept.
                self.finish_browser(
                    &engine,
                    instance,
                    callback.is_some(),
                    &ops,
                    |user, records| {
                        user.record_page_metrics(
                            records,
                            &txs,
                            &ended_txs,
                            |retry| attempts.get(&retry).map(|a| a.0.clone()),
                            &dropped_attempts,
                        );
                    },
                );
                // Flush the last started retry attempt, including nested attempts, without
                // reporting partially executed transactions as failed transactions.
                let mut active: Vec<_> = attempts.drain().collect();
                active.sort_unstable_by_key(|(index, _)| std::cmp::Reverse(*index));
                for (_, (attempt, _, _)) in active {
                    attempt.release(&self.recorder);
                }
                return Err(Abort::StopUser);
            }
            if let Some(abort) = self.script_stop().or_else(|| self.interrupted()) {
                if let Some(message) = ops.invalid.take() {
                    self.diagnose(
                        "TypeScript flow",
                        &format!("flow `{}`: {message}", flow.name),
                        None,
                    );
                    reported_failure = true;
                }
                stop = Some(abort);
            }
            if engine.borrow().flow_is_poisoned() {
                break Err(Abort::StopTest);
            }
            let paused = stop.is_none() && pause.is_some_and(crate::Pause::is_paused);
            let mut queued = std::mem::take(&mut *ops.ops.borrow_mut());
            if !paused {
                let session = self.browser.as_deref();
                let since = held_since
                    .take()
                    .into_iter()
                    .chain(session.and_then(|s| s.holding()).map(|h| h.0))
                    .min();
                // The time the flow held is no part of the transactions open around it.
                if let Some(since) = since {
                    let now = Instant::now();
                    for tx in txs.iter().flatten().map(|t| &**t).chain(outer) {
                        super::merge_span(&mut tx.excluded.borrow_mut(), since, now);
                    }
                }
                if let Some(session) = session {
                    session.release();
                }
                if !held.is_empty() {
                    held.append(&mut queued);
                    queued = std::mem::take(&mut held);
                }
                announced = false;
            }
            let mut single_op: Option<SingleOp> = None;
            macro_rules! promote_single {
                ($slot:expr) => {
                    if let Some(op) = ($slot).take() {
                        match op {
                            SingleOp::Sleep {
                                terminal: _,
                                resolver,
                                duration,
                                skipped,
                                transaction,
                            } => {
                                waiting.push(pending_operation(move || {
                                    self.exec_js_sleep(
                                        duration,
                                        skipped,
                                        transaction,
                                        outer,
                                        resolver,
                                    )
                                }));
                            }
                            SingleOp::Send {
                                resolver,
                                shape,
                                discard,
                                response_mask,
                                after,
                                tx,
                                attempt,
                            } => {
                                let engine = engine.clone();
                                let ops = &ops;
                                waiting.push(pending_operation(move || async move {
                                    self.exec_js_send(
                                        flow,
                                        shape,
                                        discard,
                                        response_mask,
                                        after,
                                        tx,
                                        outer,
                                        attempt,
                                        &engine,
                                        ops,
                                        resolver,
                                    )
                                    .await
                                }));
                            }
                        }
                    }
                };
            }
            for op in queued {
                // A background task, socket, HTTP client or retry may own resources
                // beyond the immediate operation. Keep its original lifetime even
                // when nothing is currently awaiting I/O.
                if !matches!(
                    op,
                    Op::CustomMetric { .. }
                        | Op::TxBegin { .. }
                        | Op::TxEnd { .. }
                        | Op::Sleep { .. }
                ) {
                    detachable = false;
                }
                // Paused: the first transaction start or sleep holds, and all after it.
                if paused
                    && !matches!(op, Op::BrowserWait { .. })
                    && (!held.is_empty() || matches!(op, Op::TxBegin { .. } | Op::Sleep { .. }))
                {
                    if held.is_empty() {
                        held_since.get_or_insert_with(Instant::now);
                        if !announced {
                            announced = true;
                            let name = match &op {
                                Op::TxBegin { name, .. } => Some(name.as_str()),
                                _ => None,
                            };
                            self.announce_hold(
                                if name.is_some() {
                                    "transaction"
                                } else {
                                    "sleep"
                                },
                                name,
                            );
                        }
                    }
                    held.push(op);
                    continue;
                }
                match op {
                    Op::TxBegin {
                        tags,
                        timing,
                        index,
                        name,
                        parent,
                        retry,
                    } => {
                        let index = index as usize;
                        if txs.len() <= index {
                            txs.resize(index + 1, None);
                            parents.resize(index + 1, -1);
                            tx_attempts.resize(index + 1, None);
                        }
                        tx_attempts[index] = attempts.get(&retry).map(|a| a.0.clone());
                        parents[index] = parent;
                        let exclude_timers = timing == "excludeTimers";
                        let collect = exclude_timers
                            || txs
                                .get(parent as usize)
                                .and_then(Option::as_deref)
                                .or(outer)
                                .is_some_and(|tx| tx.intervals.is_some());
                        let labels = if let Some(json) = tags {
                            let resolved = serde_json::from_str(&json)
                                .map_err(|e| e.to_string())
                                .and_then(|v| {
                                    crate::labels::resolve(
                                        flow.template.labels.as_ref(),
                                        Some(&v),
                                        None,
                                    )
                                });
                            match resolved {
                                Ok(labels) => labels,
                                Err(e) => {
                                    self.diagnose("Transaction", &e, None);
                                    return Err(Abort::NextIteration);
                                }
                            }
                        } else {
                            flow.template.labels.clone()
                        };
                        txs[index] = Some(Rc::new(Tx {
                            labels,
                            exclude_timers,
                            sum_samples: timing == "sumSamples",
                            sample_time: Cell::default(),
                            intervals: collect.then(Default::default),
                            started: Instant::now(),
                            ended: Cell::new(None),
                            id: format!("{:016x}", fastrand::u64(..)),
                            name,
                            failed: Cell::new(false),
                            sent: Cell::new(0),
                            received: Cell::new(0),
                            browser: RefCell::new(None),
                            excluded: RefCell::default(),
                        }));
                    }
                    Op::BrowserConnect { resolver } => {
                        let refusal = if stop.is_some() {
                            Some("ScopeClosedError: flow stopped")
                        } else if self.browser.is_none() {
                            Some("this user has no browser session")
                        } else {
                            None
                        };
                        if let Some(refusal) = refusal {
                            state = engine.borrow_mut().flow_resume(
                                &promise,
                                resolver,
                                Settle::Reject(refusal.into()),
                                &self.script_call(),
                                &ops,
                            );
                            continue;
                        }
                        promote_single!(single_op);
                        let session = self.browser.as_deref().unwrap();
                        waiting.push(pending_operation(move || async move {
                            let value = match session.connect(self.id).await {
                                Ok(()) => Settle::Undefined,
                                Err(error) => Settle::Reject(error),
                            };
                            (resolver, value, None)
                        }));
                    }
                    Op::BrowserWait { resolver } => {
                        // A stopping flow no longer waits for the browser. The wait is kept,
                        // unanswered, so the flow ends with the stop and not as stuck.
                        if stop.is_some() {
                            browser_wait.get_or_insert(resolver);
                            continue;
                        }
                        let refusal = if callback.is_some() {
                            Some("TypeError: the browser is not available in vu.background")
                        } else if browser_wait.is_some() {
                            Some("a browser wait is already pending")
                        } else {
                            None
                        };
                        match refusal {
                            Some(message) => {
                                state = engine.borrow_mut().flow_resume(
                                    &promise,
                                    resolver,
                                    Settle::Reject(message.into()),
                                    &self.script_call(),
                                    &ops,
                                );
                            }
                            None => browser_wait = Some(resolver),
                        }
                    }
                    Op::TxEnd { index, failed } => {
                        if let Some(inner) = txs.get(index as usize).and_then(|t| t.as_ref()) {
                            inner.failed.set(inner.failed.get() || failed);
                            if inner.failed.get() {
                                failed_txs.insert(index, (inner.id.clone(), inner.name.clone()));
                            }
                        }
                        let finished = self.finish_js_tx(
                            index,
                            &mut txs,
                            &parents,
                            outer,
                            tx_attempts.get(index as usize).cloned().flatten(),
                        );
                        if let Some(finished) = finished.filter(|_| self.browser.is_some()) {
                            ended_txs.insert(index, finished);
                        }
                    }
                    Op::BrowserTxMark { index } => {
                        // The first mark is its end: a screenshot taken as the flow stopped
                        // marks it before the transaction itself closes.
                        if let Some(inner) = txs.get(index as usize).and_then(|t| t.as_ref())
                            && inner.ended.get().is_none()
                        {
                            inner.ended.set(Some(Instant::now()));
                        }
                    }
                    Op::BrowserMark {
                        index,
                        name,
                        epoch_ms,
                    } => {
                        let tx = txs
                            .get(index as usize)
                            .and_then(Clone::clone)
                            .or_else(|| ended_txs.get(&index).cloned());
                        if let Some(tx) = tx
                            && epoch_ms.is_finite()
                        {
                            // The browser's wall clock, as for its requests: bt's own clock
                            // when the browser runs on this machine.
                            let wall = std::time::UNIX_EPOCH
                                + Duration::from_secs_f64(epoch_ms.max(0.0) / 1000.0);
                            let ago = std::time::SystemTime::now()
                                .duration_since(wall)
                                .unwrap_or_default();
                            let at = Instant::now().checked_sub(ago).unwrap_or(tx.started);
                            let recorder = self.recorder.borrow();
                            recorder.show_event(serde_json::json!({
                                "type": "browserMark",
                                "transactionId": tx.id,
                                "name": name,
                                "startMs": recorder.origin_ms(at),
                            }));
                        }
                    }
                    Op::BrowserConsole { index, record } => {
                        let tx = (index >= 0)
                            .then(|| {
                                txs.get(index as usize)
                                    .and_then(Clone::clone)
                                    .or_else(|| ended_txs.get(&index).cloned())
                            })
                            .flatten();
                        self.show_browser_console(&record, tx.as_deref());
                    }
                    Op::BrowserPageEvent {
                        index,
                        kind,
                        record,
                    } => {
                        // A long frame comes after the frame was presented: its transaction
                        // may have ended meanwhile.
                        let tx = (index >= 0)
                            .then(|| {
                                txs.get(index as usize)
                                    .and_then(Clone::clone)
                                    .or_else(|| ended_txs.get(&index).cloned())
                            })
                            .flatten();
                        self.show_browser_page_event(kind, &record, tx.as_deref());
                    }
                    Op::BrowserSocket { index, record } => {
                        let tx = (index >= 0)
                            .then(|| {
                                txs.get(index as usize)
                                    .and_then(Clone::clone)
                                    .or_else(|| ended_txs.get(&index).cloned())
                            })
                            .flatten();
                        self.show_browser_socket(&record, tx.as_deref().or(outer));
                    }
                    Op::BrowserFrame { index, record } => {
                        let tx = (index >= 0)
                            .then(|| {
                                txs.get(index as usize)
                                    .and_then(Clone::clone)
                                    .or_else(|| ended_txs.get(&index).cloned())
                            })
                            .flatten();
                        self.show_browser_frame(&record, tx.as_deref().or(outer));
                    }
                    Op::Inputs { index, event } => {
                        if event.get("source").is_some_and(|s| s == "secret")
                            && let Some(name) = event.get("name").and_then(|n| n.as_str())
                            && !shown_secrets.insert(name.to_owned())
                        {
                            continue;
                        }
                        let tx = (index >= 0)
                            .then(|| {
                                txs.get(index as usize)
                                    .and_then(Clone::clone)
                                    .or_else(|| ended_txs.get(&index).cloned())
                            })
                            .flatten();
                        // Now, in the order the flow's operations come: after its transaction began.
                        self.show_flow_event(
                            "inputs",
                            event,
                            Instant::now(),
                            tx.as_deref().or(outer),
                        );
                    }
                    Op::BrowserTxEnd { index, record } => {
                        let Some(inner) = txs.get(index as usize).and_then(|t| t.as_ref()) else {
                            continue;
                        };
                        match serde_json::from_str::<super::browser_sample::BrowserTxEnd>(&record) {
                            Ok(end) => match &mut *inner.browser.borrow_mut() {
                                Some(earlier) => earlier.add(end),
                                empty => *empty = Some(end),
                            },
                            Err(error) => self.diagnose(
                                "Browser",
                                &format!("unreadable browser transaction end: {error}"),
                                None,
                            ),
                        }
                    }
                    Op::BrowserSamples { records } => {
                        let records: Vec<super::browser_sample::BrowserRequest> =
                            match serde_json::from_str(&records) {
                                Ok(records) => records,
                                Err(error) => {
                                    self.diagnose(
                                        "Browser",
                                        &format!("unreadable browser requests: {error}"),
                                        None,
                                    );
                                    continue;
                                }
                            };
                        for request in &records {
                            // An earlier attempt of a `report: last` retry: its results go.
                            if request.retry >= 0 && dropped_attempts.contains(&request.retry) {
                                continue;
                            }
                            let open = (request.tx >= 0)
                                .then(|| txs.get(request.tx as usize).and_then(Clone::clone))
                                .flatten();
                            let late = open
                                .is_none()
                                .then(|| ended_txs.get(&request.tx).cloned())
                                .flatten();
                            let attempt = attempts.get(&request.retry).map(|a| a.0.clone());
                            let record = || {
                                self.record_browser_request(
                                    request,
                                    open.as_deref(),
                                    late.as_deref(),
                                )
                            };
                            // A failed request of the browser fails only its own sample: the
                            // flow, its transaction and its attempt fail only by what the flow
                            // throws.
                            match &attempt {
                                Some(attempt) => attempt.clone().sync_scope(record),
                                None => record(),
                            }
                        }
                    }
                    Op::BrowserAction {
                        tx,
                        retry,
                        name,
                        site,
                        elapsed,
                        ok,
                    } => {
                        if dropped_attempts.contains(&retry) {
                            continue;
                        }
                        let parent = txs
                            .get(tx as usize)
                            .and_then(Option::as_deref)
                            .or_else(|| ended_txs.get(&tx).map(Rc::as_ref))
                            .or(outer);
                        let mut label = format!("Action › {name}");
                        let mut js = engine.borrow_mut();
                        let (at, target) = js.action_site(site, &name);
                        if let Some(target) = target {
                            label.push_str(" · ");
                            label.push_str(target);
                        }
                        if !at.is_empty() {
                            label.push_str(" · ");
                            label.push_str(at);
                        }
                        // Give Studio a structured location, without putting source text
                        // or runtime arguments in the event or the stored result.
                        let source = if self.verbose {
                            at.rsplit_once(':').and_then(|(file, line)| {
                                let line = line.parse::<u32>().ok()?;
                                Some([
                                    "@action".to_owned(),
                                    file.to_owned(),
                                    line.to_string(),
                                    name,
                                ])
                            })
                        } else {
                            None
                        };
                        drop(js);
                        // Observations only. Playwright's rejection still goes to the script,
                        // which may catch it. Never add nested network time to sumSamples twice.
                        let record = || {
                            self.recorder.borrow_mut().record(&Sample {
                                elapsed,
                                ok,
                                browser: true,
                                source_path: source.as_ref().map(|path| path.as_slice()),
                                flow: self.validation_flow,
                                error: (!ok).then_some("Playwright action failed"),
                                ..Sample::new(Kind::Custom, &label).in_transaction(parent)
                            })
                        };
                        if let Some((attempt, ..)) = attempts.get(&retry) {
                            attempt.clone().sync_scope(record);
                        } else {
                            record();
                        }
                    }
                    Op::BrowserMetrics { records } => self.record_page_metrics(
                        &records,
                        &txs,
                        &ended_txs,
                        |retry| attempts.get(&retry).map(|a| a.0.clone()),
                        &dropped_attempts,
                    ),
                    Op::Background {
                        resolver,
                        options,
                        callback,
                    } => {
                        if stop.is_some() {
                            state = engine.borrow_mut().flow_resume(
                                &promise,
                                resolver,
                                Settle::Reject("ScopeClosedError".into()),
                                &self.script_call(),
                                &ops,
                            );
                            continue;
                        }
                        promote_single!(single_op);
                        let parent = instance.borrow().as_ref().unwrap().clone();
                        let child =
                            engine
                                .borrow_mut()
                                .flow_child(&parent, &self.script_call(), &ops);
                        waiting.push(pending_operation(move || async move {
                            let child = match child {
                                Ok(v) => v,
                                Err(e) => return (resolver, Settle::Reject(e), None),
                            };
                            let result = self
                                .start_js_background(flow, options, callback, child)
                                .await;
                            (
                                resolver,
                                match result {
                                    Ok(key) => Settle::Text(key),
                                    Err(e) => Settle::Reject(e),
                                },
                                None,
                            )
                        }));
                    }
                    Op::BackgroundControl {
                        resolver,
                        key,
                        action,
                    } => {
                        promote_single!(single_op);
                        waiting.push(pending_operation(move || async move {
                            let result = self.control_js_background(&key, &action).await;
                            (
                                resolver,
                                match result {
                                    Ok(()) => Settle::Undefined,
                                    Err(e) => Settle::Reject(e),
                                },
                                None,
                            )
                        }));
                    }
                    Op::RetryBegin {
                        index,
                        number,
                        hold,
                        parent,
                        tx,
                    } => {
                        let parent = attempts.get(&parent).map(|a| a.0.clone());
                        let transaction = txs.get(tx as usize).and_then(Clone::clone);
                        let before = transaction.map(|t| {
                            let state = (t.failed.get(), t.sent.get(), t.received.get());
                            (t, state.0, state.1, state.2)
                        });
                        attempts.insert(index, (Attempt::flow(number, hold, parent), before, hold));
                    }
                    Op::RetryEnd {
                        index,
                        keep,
                        restore,
                    } => {
                        if let Some((attempt, before, held)) = attempts.remove(&index) {
                            if held && !keep && self.browser.is_some() {
                                dropped_attempts.insert(index);
                            }
                            if keep {
                                attempt.release(&self.recorder);
                            }
                            if restore && let Some((tx, failed, sent, received)) = before {
                                tx.failed.set(failed);
                                if held {
                                    tx.sent.set(sent);
                                    tx.received.set(received);
                                }
                            }
                        }
                    }
                    Op::CustomMetric {
                        successful: ok,
                        fields,
                        name,
                        elapsed,
                        end,
                        tx,
                        retry,
                    } => {
                        let parent = txs.get(tx as usize).and_then(Option::as_deref).or(outer);
                        let labels = match crate::labels::resolve(
                            flow.template.labels.as_ref(),
                            fields.tags.as_ref(),
                            fields.metadata.as_ref(),
                        ) {
                            Ok(labels) => labels,
                            Err(error) => {
                                self.diagnose("Custom sample", &error, None);
                                return Err(Abort::NextIteration);
                            }
                        };
                        let status = fields.status.unwrap_or(0);
                        let error = (!ok).then(|| {
                            fields.error.unwrap_or_else(|| match fields.status {
                                Some(code) => format!("Custom sample failed (status {code})"),
                                None => "Custom sample failed".into(),
                            })
                        });
                        let sent = u64::from(fields.sent_bytes);
                        let received = u64::from(fields.received_bytes);
                        if let Some(tx) = parent {
                            tx.add_sample(elapsed);
                            if !ok {
                                tx.failed.set(true);
                            }
                            tx.sent.set(tx.sent.get() + sent);
                            tx.received.set(tx.received.get() + received);
                        }
                        let detail = error.as_ref().map(|message| bt_sink::ErrorDetail {
                            message,
                            protocol: "custom",
                            screenshot: None,
                            url: "",
                            assertions: "",
                            request_headers: "",
                            response_headers: "",
                            response_body: None,
                            request_body: None,
                        });
                        let record = || {
                            self.recorder.borrow_mut().record_at(
                                &Sample {
                                    elapsed,
                                    ok,
                                    flow: self.validation_flow,
                                    labels: labels.as_ref(),
                                    latency: Duration::from_secs_f64(fields.latency_ms / 1000.0),
                                    connect: fields
                                        .connect_ms
                                        .map(|ms| Duration::from_secs_f64(ms / 1000.0)),
                                    sent,
                                    received,
                                    status,
                                    detail: detail.as_ref(),
                                    error: error.as_deref(),
                                    ..Sample::new(Kind::Custom, &name).in_transaction(parent)
                                },
                                end,
                            )
                        };
                        if let Some((attempt, ..)) = attempts.get(&retry) {
                            attempt.clone().sync_scope(record);
                        } else {
                            record();
                        }
                    }
                    Op::Sleep {
                        terminal,
                        resolver,
                        delay,
                        tx,
                    } => {
                        if stop.is_some() {
                            state = engine.borrow_mut().flow_resume(
                                &promise,
                                resolver,
                                Settle::Reject("ScopeClosedError: flow stopped".into()),
                                &self.script_call(),
                                &ops,
                            );
                            continue;
                        }
                        let transaction = txs.get(tx as usize).and_then(Clone::clone);
                        let duration = delay.pick(&mut self.rng.borrow_mut());
                        let skipped = self.skips_pauses();
                        // A validation says which pause the flow asked for, waited for or not.
                        if self.verbose && self.recorder.borrow().json {
                            let mut event = serde_json::Map::new();
                            event.insert("ms".into(), (duration.as_secs_f64() * 1000.0).into());
                            event.insert("waited".into(), (!skipped).into());
                            self.show_flow_event(
                                "pause",
                                event,
                                Instant::now(),
                                transaction.as_deref().or(outer),
                            );
                        }
                        let op = SingleOp::Sleep {
                            terminal,
                            resolver,
                            duration,
                            skipped,
                            transaction,
                        };
                        if waiting.is_empty() && single_op.is_none() {
                            single_op = Some(op);
                        } else {
                            promote_single!(single_op);
                            let mut tmp = Some(op);
                            promote_single!(tmp);
                        }
                    }
                    Op::UdpControl {
                        resolver,
                        mut action,
                    } => {
                        if let Some(ip) = self.client.generator_source
                            && let crate::udp::Control::Bind { bind_address, .. } = &mut action
                        {
                            *bind_address = Some(ip);
                        }
                        // A finally block may still need to release media after a failed sample.
                        let stopped = stop.is_some();
                        promote_single!(single_op);
                        waiting.push(pending_operation(move || async move {
                            let value =
                                if stopped && matches!(action, crate::udp::Control::Bind { .. }) {
                                    Settle::Reject("ScopeClosedError: flow stopped".into())
                                } else {
                                    match self.udp.control(action).await {
                                        Ok(Some(addr)) => Settle::Text(
                                            serde_json::json!({
                                                "localAddress": addr.ip(), "localPort": addr.port()
                                            })
                                            .to_string(),
                                        ),
                                        Ok(None) => Settle::Undefined,
                                        Err(e) => Settle::Reject(e.to_string()),
                                    }
                                };
                            (resolver, value, None)
                        }));
                    }
                    Op::SocketMatch {
                        protocol,
                        resolver,
                        socket_id,
                        generation,
                        handler,
                    } => {
                        promote_single!(single_op);
                        let engine = engine.clone();
                        let ops = &ops;
                        waiting.push(pending_operation(move || async move {
                            let value = match self
                                .next_socket_match(&socket_id, generation, handler, protocol)
                                .await
                            {
                                Ok(Some(response)) => engine
                                    .borrow_mut()
                                    .flow_response(
                                        response,
                                        None,
                                        &self.script_call(),
                                        ops,
                                        &mut Vec::new(),
                                        &mut Default::default(),
                                    )
                                    .unwrap_or_else(Settle::Reject),
                                Ok(None) => Settle::Undefined,
                                Err(error) => Settle::Reject(error.to_string()),
                            };
                            (resolver, value, None)
                        }));
                    }
                    Op::Socket {
                        resolver,
                        mut operation,
                        tx,
                        retry,
                    } => {
                        if let Some(ip) = self.client.generator_source
                            && let crate::script::SocketOperation::Udp(op) = &mut operation
                        {
                            op.bind_address = Some(ip);
                        }
                        if stop.is_some() {
                            state = engine.borrow_mut().flow_resume(
                                &promise,
                                resolver,
                                Settle::Reject("ScopeClosedError: flow stopped".into()),
                                &self.script_call(),
                                &ops,
                            );
                            continue;
                        }
                        promote_single!(single_op);
                        let tx = txs.get(tx as usize).and_then(Clone::clone);
                        let attempt = attempts.get(&retry).map(|a| a.0.clone());
                        let engine = engine.clone();
                        let ops = &ops;
                        waiting.push(pending_operation(move || async move {
                            let sample = self.socket_sample(&operation, tx.as_deref().or(outer));
                            let result = match &attempt {
                                Some(attempt) => attempt.clone().scope(sample).await,
                                None => sample.await,
                            };
                            let Some((response, error)) = result else {
                                return (resolver, Settle::Undefined, None);
                            };
                            if let Some(error) = error {
                                if attempt.is_some() {
                                    return (
                                        resolver,
                                        Settle::Reject(format!("AttemptFailed: {error}")),
                                        None,
                                    );
                                }
                                if let Some(abort) =
                                    flow_error_abort(flow, ops, self.error_abort().err())
                                {
                                    return (resolver, Settle::Reject(error), Some(abort));
                                }
                            }
                            // Long-running UDP flows can issue thousands of sends before
                            // scope cleanup. Scalar-only results need no native handle.
                            if matches!(&operation, crate::script::SocketOperation::Udp(u) if u.metadata_only) {
                                return (resolver, Settle::Metadata {
                                    ok: response.ok,
                                    status: response.status,
                                    latency: response.latency,
                                    duration: response.duration,
                                    size: response.size,
                                }, None);
                            }
                            let value = engine
                                .borrow_mut()
                                .flow_response(
                                    response,
                                    None,
                                    &self.script_call(),
                                    ops,
                                    &mut Vec::new(),
                                    &mut Default::default(),
                                )
                                .unwrap_or_else(Settle::Reject);
                            (resolver, value, None)
                        }));
                    }
                    Op::Send {
                        resolver,
                        method,
                        path,
                        options,
                        binary_body,
                        json_body,
                        response_mask,
                        after,
                        tx,
                        retry,
                        site,
                        mode,
                        changing,
                        keys,
                    } => {
                        if stop.is_some() {
                            state = engine.borrow_mut().flow_resume(
                                &promise,
                                resolver,
                                Settle::Reject("ScopeClosedError: flow stopped".into()),
                                &self.script_call(),
                                &ops,
                            );
                            continue;
                        }
                        let prepared = self.site_shape(
                            flow, site, mode, &method, &path, options, keys, changing, json_body,
                        );
                        let discard = prepared.as_ref().is_ok_and(|p| p.1) && after.is_none();
                        let shape = prepared.map(|(mut shape, _)| {
                            // Explicit JSON wins over body, as it does for text and files.
                            // The payload belongs to this call, never to a cached template.
                            if let Some(bytes) = binary_body
                                && matches!(shape.request.body, Body::None)
                            {
                                Rc::make_mut(&mut shape).request.body = Body::File(bytes);
                            }
                            shape
                        });
                        let attempt = attempts.get(&retry).map(|a| a.0.clone());
                        let tx = (tx >= 0)
                            .then(|| txs.get(tx as usize).and_then(Clone::clone))
                            .flatten();
                        let op = SingleOp::Send {
                            resolver,
                            shape,
                            discard,
                            response_mask,
                            after,
                            tx,
                            attempt,
                        };
                        if waiting.is_empty() && single_op.is_none() {
                            single_op = Some(op);
                        } else {
                            promote_single!(single_op);
                            let mut tmp = Some(op);
                            promote_single!(tmp);
                        }
                    }
                }
            }
            if engine.borrow().flow_is_poisoned() {
                state = FlowState::Failed(
                    "flow worker cannot safely resume after invalid asynchronous hook or execution timeout"
                        .into(),
                );
            }
            // Sequential 1-in-flight fast path: await directly on the stack without boxing,
            // `FuturesUnordered`, or `tokio::select!`.
            if let Some(op) = single_op.take() {
                if matches!(state, FlowState::Pending)
                    && waiting.is_empty()
                    && stop.is_none()
                    && self.browser.is_none()
                    && pause.is_none()
                    && ops.drain_deadline.get().is_none()
                    && ops.ops.borrow().is_empty()
                {
                    let (resolver, value, abort) = match op {
                        SingleOp::Sleep {
                            terminal,
                            resolver,
                            duration,
                            skipped,
                            transaction,
                        } => {
                            if terminal
                                && detachable
                                && !skipped
                                && outer.is_none()
                                && transaction.is_none()
                                && txs.iter().all(Option::is_none)
                            {
                                // The compiler proved this await ends the root body.
                                // Settle it now so cleanup can free the script. The slot
                                // still stays active for the original sleep duration.
                                let until = tokio::time::Instant::now() + duration;
                                state = engine.borrow_mut().flow_resume(
                                    &promise,
                                    resolver,
                                    Settle::Undefined,
                                    &self.script_call(),
                                    &ops,
                                );
                                if matches!(state, FlowState::Done) && ops.ops.borrow().is_empty() {
                                    self.terminal_wait.set(Some(until));
                                } else {
                                    self.pause(
                                        until
                                            .saturating_duration_since(tokio::time::Instant::now()),
                                    )
                                    .await;
                                }
                                continue;
                            }
                            self.exec_js_sleep(duration, skipped, transaction, outer, resolver)
                                .await
                        }
                        SingleOp::Send {
                            resolver,
                            shape,
                            discard,
                            response_mask,
                            after,
                            tx,
                            attempt,
                        } => {
                            let engine = engine.clone();
                            let ops = &ops;
                            pending_operation(move || async move {
                                self.exec_js_send(
                                    flow,
                                    shape,
                                    discard,
                                    response_mask,
                                    after,
                                    tx,
                                    outer,
                                    attempt,
                                    &engine,
                                    ops,
                                    resolver,
                                )
                                .await
                            })
                            .await
                        }
                    };
                    if self.run_stopped() {
                        continue;
                    }
                    if let Some(abort) = abort {
                        stop = Some(abort);
                    }
                    state = engine.borrow_mut().flow_resume(
                        &promise,
                        resolver,
                        value,
                        &self.script_call(),
                        &ops,
                    );
                    continue;
                }
                let mut tmp = Some(op);
                promote_single!(tmp);
            }
            if let FlowState::Failed(error) = &state {
                if !reported_failure && stop.is_none() {
                    self.diagnose("TypeScript flow", error, failed_of(&failed_txs, &ops));
                    reported_failure = true;
                }
                if stop.is_none() {
                    stop = Some(match ops.policy.get() {
                        Some(OnError::StopUser) => Abort::StopUser,
                        Some(OnError::StopTest) => Abort::StopTest,
                        _ => Abort::NextIteration,
                    });
                }
            }
            if matches!(state, FlowState::Done) && !waiting.is_empty() && !unawaited {
                unawaited = true;
                self.diagnose(
                    "Flow scope",
                    "flow returned with unawaited operations; draining before cleanup",
                    None,
                );
                stop = Some(Abort::NextIteration);
            }
            // While the flow waits on the browser, only the browser can wake it: a message, a
            // timer, or the connection closing (the heartbeat closes it when the server is
            // gone). A stopping flow does not wait for it.
            let browser = self
                .browser
                .as_deref()
                .filter(|b| browser_wait.is_some() && stop.is_none() && b.can_wake());
            // Held for a pause, at a step boundary or at a message to the browser: the flow
            // waits for the resume.
            let browser_held = self.browser.as_deref().and_then(|s| s.holding());
            if paused
                && !announced
                && let Some((_, call)) = &browser_held
            {
                announced = true;
                self.announce_hold("browser", call.as_deref());
            }
            let holding = !held.is_empty() || browser_held.is_some();
            if waiting.is_empty()
                && !(browser.is_some() && matches!(state, FlowState::Pending))
                && !(holding && matches!(state, FlowState::Pending))
            {
                match state {
                    FlowState::Done => break stop.map_or(Ok(()), Err),
                    FlowState::Failed(e) => {
                        break match stop {
                            Some(a) => Err(a),
                            None => {
                                self.diagnose("TypeScript flow", &e, failed_of(&failed_txs, &ops));
                                if flow.phase == Phase::Setup {
                                    Err(Abort::StopUser)
                                } else {
                                    match ops.policy.get() {
                                        Some(OnError::StopUser) => Err(Abort::StopUser),
                                        Some(OnError::StopTest) => Err(Abort::StopTest),
                                        _ => Ok(()),
                                    }
                                }
                            }
                        };
                    }
                    // Stopped while a browser call was pending: the stop is the outcome.
                    FlowState::Pending if browser_wait.is_some() && stop.is_some() => {
                        break Err(stop.unwrap());
                    }
                    // An operation settled at once (a stopping scope rejects new ones without
                    // waiting) and the flow went on to queue more: those are still to run. A
                    // stopping flow gets the same 5s to finish as one with operations in flight.
                    FlowState::Pending if !ops.ops.borrow().is_empty() => {
                        if let Some(abort) = stop {
                            let deadline = *closing_deadline.get_or_insert_with(|| {
                                tokio::time::Instant::now() + Duration::from_secs(5)
                            });
                            if tokio::time::Instant::now() >= deadline {
                                self.diagnose(
                                    "Flow scope",
                                    "scope cleanup exceeded the 5s absolute deadline",
                                    None,
                                );
                                break Err(abort);
                            }
                        }
                        tokio::task::yield_now().await;
                        continue;
                    }
                    FlowState::Pending => {
                        self.diagnose(
                            "TypeScript flow",
                            "flow awaits an operation that cannot complete",
                            None,
                        );
                        break Err(Abort::StopUser);
                    }
                }
            }
            if stop.is_some() && closing_deadline.is_none() {
                closing_deadline = Some(tokio::time::Instant::now() + Duration::from_secs(5));
            }
            let deadline = closing_deadline
                .into_iter()
                .chain(ops.drain_deadline.get().map(tokio::time::Instant::from_std))
                .min();
            let idle = waiting.is_empty();
            let operations = async {
                if idle {
                    // Only a browser that wakes or a resume ends this wait.
                    std::future::pending::<()>().await;
                }
                if let Some(deadline) = deadline {
                    tokio::time::timeout_at(deadline, waiting.next())
                        .await
                        .ok()
                        .flatten()
                } else {
                    waiting.next().await
                }
            };
            let next = async {
                match browser {
                    None => operations.await,
                    Some(browser) => {
                        tokio::select! {
                            biased;
                            next = operations => next,
                            why = browser.wake() => {
                                let resolver = browser_wait.take().expect("a pending browser wait");
                                Some((resolver, Settle::Text(why.as_str().into()), None))
                            }
                        }
                    }
                }
            };
            // A resume (or a stop of the flow meanwhile) releases what is held; while paused,
            // the browser's timers wait for it too.
            let resumed = async {
                match pause.filter(|_| holding || paused) {
                    Some(_) if stop.is_some() => {}
                    Some(pause) => pause.resumed().await,
                    None => std::future::pending().await,
                }
            };
            let next = tokio::select! {
                biased;
                next = next => next,
                () = resumed => continue,
            };
            let Some((resolver, value, abort)) = next else {
                self.diagnose(
                    "Flow scope",
                    "scope cleanup exceeded the 5s absolute deadline",
                    None,
                );
                break Err(stop.unwrap_or(Abort::StopUser));
            };
            if self.run_stopped() {
                continue;
            }
            if let Some(abort) = abort {
                stop = Some(abort);
            }
            state = engine.borrow_mut().flow_resume(
                &promise,
                resolver,
                value,
                &self.script_call(),
                &ops,
            );
        };
        drop(waiting);
        // The iteration ends: its pages' metrics are final, under the transactions they belong
        // to, before those still open are published.
        self.finish_browser(
            &engine,
            instance,
            callback.is_some(),
            &ops,
            |user, records| {
                user.record_page_metrics(
                    records,
                    &txs,
                    &ended_txs,
                    |retry| attempts.get(&retry).map(|a| a.0.clone()),
                    &dropped_attempts,
                );
            },
        );
        // Any still-open transactions failed or were interrupted; publish once in child-first order.
        for index in (0..txs.len()).rev() {
            if let Some(t) = &txs[index] {
                t.failed.set(true);
            }
            self.finish_js_tx(
                index as i32,
                &mut txs,
                &parents,
                outer,
                tx_attempts.get(index).cloned().flatten(),
            );
        }
        outcome
    }
    /// Finalises the page metrics of a browser flow's iteration (`__flowBrowserFinish`) and
    /// hands each batch the glue records then to `record`, and shows the filmstrip frames it
    /// held back; the other operations it may queue are of a scope that is over.
    fn finish_browser(
        &self,
        engine: &Rc<RefCell<crate::script::Engine>>,
        instance: &RefCell<Option<v8::Global<v8::Object>>>,
        background: bool,
        ops: &FlowOps,
        mut record: impl FnMut(&Self, &str),
    ) {
        if self.browser.is_none() || background {
            return;
        }
        let Some(vu) = instance.borrow().clone() else {
            return;
        };
        engine
            .borrow_mut()
            .flow_browser_finish(&vu, &self.script_call(), ops);
        for op in std::mem::take(&mut *ops.ops.borrow_mut()) {
            match op {
                Op::BrowserMetrics { records } => record(self, &records),
                // A filmstrip frame held back until the iteration's end: of no transaction, on
                // the time axis all the same.
                Op::BrowserFrame { record, .. } => self.show_browser_frame(&record, None),
                _ => {}
            }
        }
    }

    /// Shows a validation's browser console entry (`script/browser.js`) as a `browserConsole`
    /// event: `{ level, source, text, url?, line?, startMs, transactionId?, transaction?,
    /// flowId?, flowName? }`, `startMs` on the clock of the samples' (the browser's wall clock,
    /// as for its requests).
    fn show_browser_console(&self, record: &str, tx: Option<&Tx>) {
        let Ok(serde_json::Value::Object(mut event)) = serde_json::from_str(record) else {
            return;
        };
        let at = browser_instant(event.remove("epochMs").and_then(|v| v.as_f64()));
        let recorder = self.recorder.borrow();
        event.insert("type".into(), "browserConsole".into());
        event.insert("startMs".into(), recorder.origin_ms(at).into());
        if let Some(tx) = tx {
            event.insert("transactionId".into(), tx.id.as_str().into());
            event.insert("transaction".into(), tx.name.as_str().into());
        }
        if let Some((id, flow)) = self.validation_flow {
            event.insert("flowId".into(), id.into());
            event.insert("flowName".into(), flow.into());
        }
        recorder.show_event(serde_json::Value::Object(event));
    }

    /// Shows a validation's page stats (`browserStats`: `{ cpu, layouts, styleRecalcs, pages }`,
    /// of the transaction that ended) or long animation frame (`browserLongFrame`: `{ page,
    /// durationMs, blockingMs, scripts?, startMs }`, `startMs` the frame's start on the clock
    /// of the samples'), as `script/browser.js` records them, with the transaction and flow as
    /// a `browserConsole` event carries them: `transactionId?, transaction?, flowId?, flowName?`.
    fn show_browser_page_event(&self, kind: &str, record: &str, tx: Option<&Tx>) {
        let Ok(serde_json::Value::Object(mut event)) = serde_json::from_str(record) else {
            return;
        };
        let recorder = self.recorder.borrow();
        event.insert("type".into(), kind.into());
        if let Some(epoch_ms) = event.remove("epochMs") {
            let at = browser_instant(epoch_ms.as_f64());
            event.insert("startMs".into(), recorder.origin_ms(at).into());
        }
        if let Some(tx) = tx {
            event.insert("transactionId".into(), tx.id.as_str().into());
            event.insert("transaction".into(), tx.name.as_str().into());
        }
        if let Some((id, flow)) = self.validation_flow {
            event.insert("flowId".into(), id.into());
            event.insert("flowName".into(), flow.into());
        }
        recorder.show_event(serde_json::Value::Object(event));
    }

    /// Shows a validation's WebSocket or event stream event (`script/browser.js`):
    /// `webSocketFrame` `{ requestId, direction, opcode, data, size, truncated?, … }` or `{
    /// requestId, direction, dropped: true, … }` past a socket's limit, `webSocketClosed` `{
    /// requestId, … }`, and `serverSentEvent` `{ requestId, eventName, eventId, data, size,
    /// truncated?, … }` or `{ requestId, dropped: true, … }`, with `startMs` on the clock of the
    /// samples' (the browser's wall clock). `data` is the text of a text message or event, the
    /// base64 of a binary message, cut at [`FRAME_LIMIT`] bytes of it; `size` is its bytes.
    fn show_browser_socket(&self, record: &str, tx: Option<&Tx>) {
        let Ok(serde_json::Value::Object(mut event)) = serde_json::from_str(record) else {
            return;
        };
        let at = browser_instant(event.remove("epochMs").and_then(|v| v.as_f64()));
        let Some(serde_json::Value::String(kind)) = event.remove("type") else {
            return;
        };
        let binary = event.get("opcode").and_then(|o| o.as_u64()) == Some(2);
        let mut cut = None;
        if let Some(serde_json::Value::String(data)) = event.get_mut("data") {
            let size = if binary {
                let padding = data.bytes().rev().take_while(|b| *b == b'=').count().min(2);
                (data.len() / 4 * 3).saturating_sub(padding)
            } else {
                data.len()
            };
            let truncated = size > FRAME_LIMIT;
            if truncated {
                let mut end = if binary {
                    FRAME_LIMIT / 3 * 4
                } else {
                    FRAME_LIMIT
                };
                while !data.is_char_boundary(end) {
                    end -= 1;
                }
                data.truncate(end);
            }
            cut = Some((size, truncated));
        }
        if let Some((size, truncated)) = cut {
            event.insert("size".into(), size.into());
            if truncated {
                event.insert("truncated".into(), true.into());
            }
        }
        self.show_flow_event(&kind, event, at, tx);
    }

    /// Shows a validation's filmstrip frame (`script/browser.js`) as a `filmstripFrame` event:
    /// `{ page, image, width, height, … }` or `{ page, dropped: true, … }`, with `startMs` on the
    /// clock of the samples' (the browser's wall clock, when the frame was presented).
    fn show_browser_frame(&self, record: &str, tx: Option<&Tx>) {
        let Ok(serde_json::Value::Object(mut event)) = serde_json::from_str(record) else {
            return;
        };
        let at = browser_instant(event.remove("epochMs").and_then(|v| v.as_f64()));
        self.show_flow_event("filmstripFrame", event, at, tx);
    }

    /// Shows a validation event of the flow, `inputs` (its input data) or `pause` (a sleep):
    /// `{ type, …, startMs, transactionId?, flowId?, flowName? }`, at `at` in transaction `tx`.
    fn show_flow_event(
        &self,
        kind: &str,
        mut event: serde_json::Map<String, serde_json::Value>,
        at: Instant,
        tx: Option<&Tx>,
    ) {
        let recorder = self.recorder.borrow();
        event.insert("type".into(), kind.into());
        event.insert("startMs".into(), recorder.origin_ms(at).into());
        if let Some(tx) = tx {
            event.insert("transactionId".into(), tx.id.as_str().into());
        }
        if let Some((id, flow)) = self.validation_flow {
            event.insert("flowId".into(), id.into());
            event.insert("flowName".into(), flow.into());
        }
        recorder.show_event(serde_json::Value::Object(event));
    }

    /// Records the page metrics of `records` (a JSON array), in the transaction and retry
    /// attempt they belong to, as browser requests are; those of a dropped attempt go.
    fn record_page_metrics(
        &self,
        records: &str,
        txs: &[Option<Rc<Tx>>],
        ended_txs: &std::collections::HashMap<i32, Rc<Tx>>,
        attempt: impl Fn(i32) -> Option<Rc<Attempt>>,
        dropped_attempts: &std::collections::HashSet<i32>,
    ) {
        let metrics: Vec<super::browser_sample::PageMetric> = match serde_json::from_str(records) {
            Ok(metrics) => metrics,
            Err(error) => {
                self.diagnose(
                    "Browser",
                    &format!("unreadable page metrics: {error}"),
                    None,
                );
                return;
            }
        };
        for metric in &metrics {
            if metric.retry >= 0 && dropped_attempts.contains(&metric.retry) {
                continue;
            }
            let open = (metric.tx >= 0)
                .then(|| txs.get(metric.tx as usize).and_then(Clone::clone))
                .flatten();
            let late = open
                .is_none()
                .then(|| ended_txs.get(&metric.tx).cloned())
                .flatten();
            let record = || self.record_page_metric(metric, open.as_deref(), late.as_deref());
            match attempt(metric.retry) {
                Some(attempt) => attempt.sync_scope(record),
                None => record(),
            }
        }
    }

    /// Tells a paused validation where this flow holds: before a transaction (`name`), a
    /// sleep, or a call to the browser (`name`: its Playwright method).
    fn announce_hold(&self, at: &str, name: Option<&str>) {
        let mut event = serde_json::json!({"type": "held", "at": at, "name": name});
        if let Some((id, flow)) = self.validation_flow {
            event["flowId"] = id.into();
            event["flowName"] = flow.into();
        }
        self.recorder.borrow().show_event(event);
    }
    /// What `vu.vars` starts with, stored on it as the flow starts: for a new user every
    /// variable it has (its profile's files and variables, the flow's overrides, the first row
    /// of its profile's CSV files), and at each later iteration the next CSV row. Once per
    /// user and per iteration, never per request.
    fn seed_vars(&self, new_user: bool, phase: Phase, ops: &FlowOps) {
        let vars = self.vars.borrow();
        let mut seed = ops.vars.borrow_mut();
        let mut add = |slot: usize| {
            if let (Some(Some(value)), Some(name)) = (vars.get(slot), self.program.vars.get(slot)) {
                seed.push((name.clone(), Extracted::Text(value.clone())));
            }
        };
        if new_user {
            (0..self.program.vars.len()).for_each(&mut add);
        } else if phase == Phase::Iteration && self.iteration.get() > 0 {
            self.profile_data
                .iter()
                .filter(|source| !source.per_user)
                .flat_map(|source| source.slots.iter().copied())
                .for_each(add);
        }
    }
    /// A diagnostic of this user's flow: with the validation's flow, and the transaction
    /// (`(id, name)`) it is the failure of when that is known.
    fn diagnose(&self, name: &str, message: &str, transaction: Option<(String, String)>) {
        self.recorder.borrow_mut().diagnostic(
            name,
            message,
            None,
            self.validation_flow,
            transaction
                .as_ref()
                .map(|(id, tx)| (id.as_str(), tx.as_str())),
        );
    }
    fn finish_js_tx(
        &self,
        index: i32,
        txs: &mut [Option<Rc<Tx>>],
        parents: &[i32],
        outer: Option<&Tx>,
        attempt: Option<Rc<Attempt>>,
    ) -> Option<Rc<Tx>> {
        let inner = txs.get_mut(index as usize).and_then(Option::take)?;
        let parent = parents[index as usize];
        let up = (parent >= 0)
            .then(|| txs.get(parent as usize).and_then(Clone::clone))
            .flatten();
        let up = up.as_deref().or(outer);
        let now = Instant::now();
        let end = inner.ended.get().unwrap_or(now);
        // Time nested browser transactions spent after their end is no part of this one.
        let excluded: Duration = inner
            .excluded
            .borrow()
            .iter()
            .map(|&(a, b)| b.min(end).saturating_duration_since(a))
            .sum();
        let elapsed = end
            .saturating_duration_since(inner.started)
            .saturating_sub(excluded);
        let browser = inner.browser.borrow();
        let detail = browser
            .as_ref()
            .filter(|_| inner.failed.get())
            .and_then(|b| b.detail());
        let screenshot = browser.as_ref().and_then(|b| b.shown());
        let filtered = browser.as_ref().and_then(|b| b.filtered.as_ref());
        let page = browser
            .as_ref()
            .filter(|_| inner.failed.get())
            .and_then(|b| b.page());
        let record = || {
            self.recorder.borrow_mut().record(&Sample {
                flow: self.validation_flow,
                transaction_id: Some(&inner.id),
                transaction_started: Some(inner.started),
                parent: up.map(|p| p.name.as_str()),
                ok: !inner.failed.get(),
                detail: detail.as_ref(),
                screenshot: screenshot.as_ref(),
                filtered,
                page: page.as_ref(),
                elapsed: if inner.sum_samples {
                    inner.sample_time.get()
                } else if inner.exclude_timers {
                    let pauses = inner
                        .intervals
                        .as_ref()
                        .unwrap()
                        .borrow()
                        .iter()
                        .map(|&(a, b)| b - a)
                        .sum();
                    elapsed.saturating_sub(pauses)
                } else {
                    elapsed
                },
                sent: inner.sent.get(),
                received: inner.received.get(),
                labels: inner.labels.as_ref(),
                ..Sample::new(Kind::Transaction, &inner.name)
            })
        };
        if let Some(a) = attempt {
            a.sync_scope(record);
        } else {
            record();
        }
        drop(browser);
        if let Some(up) = up {
            let mut spans = up.excluded.borrow_mut();
            for &(a, b) in inner.excluded.borrow().iter() {
                super::merge_span(&mut spans, a, b);
            }
            if end < now {
                super::merge_span(&mut spans, end, now);
            }
            drop(spans);
            if up.intervals.is_some()
                && let Some(intervals) = &inner.intervals
            {
                for &(start, end) in intervals.borrow().iter() {
                    up.add_interval(start, end);
                }
            }
            up.add_sample(inner.sample_time.get());
            up.failed.set(up.failed.get() || inner.failed.get());
            up.sent.set(up.sent.get() + inner.sent.get());
            up.received.set(up.received.get() + inner.received.get());
        }
        Some(inner)
    }
}

/// A validation's WebSocket event shows at most this many bytes of a message.
const FRAME_LIMIT: usize = 64 * 1024;

/// The instant of `epoch_ms` on the browser's wall clock (bt's own when the browser runs on
/// this machine); now when it is not known.
fn browser_instant(epoch_ms: Option<f64>) -> Instant {
    epoch_ms
        .filter(|ms| ms.is_finite() && *ms > 0.0)
        .map(|ms| {
            let wall = std::time::UNIX_EPOCH + Duration::from_secs_f64(ms / 1000.0);
            let ago = std::time::SystemTime::now()
                .duration_since(wall)
                .unwrap_or_default();
            Instant::now().checked_sub(ago).unwrap_or_else(Instant::now)
        })
        .unwrap_or_else(Instant::now)
}

pub(crate) fn reset_flow_caches() {
    shape::reset();
    site::reset();
}

/// The transaction (`(id, name)`) the flow's error came out of, when the glue marked it and
/// that transaction ended failed in this run of the flow.
fn failed_of(
    failed: &std::collections::HashMap<i32, (String, String)>,
    ops: &FlowOps,
) -> Option<(String, String)> {
    ops.error_tx
        .get()
        .and_then(|index| failed.get(&index).cloned())
}

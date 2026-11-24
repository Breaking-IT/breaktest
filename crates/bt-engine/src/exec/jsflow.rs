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
fn flow_error_abort(flow: &JsFlow, ops: &FlowOps, fallback: Option<Abort>) -> Option<Abort> {
    if flow.phase == Phase::Setup {
        return Some(Abort::StopUser);
    }
    ops.policy.get().map_or(fallback, OnError::abort)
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
        let ops = FlowOps::default();
        if callback.is_none() {
            self.seed_vars(instance.borrow().is_none(), flow.phase, &ops);
        }
        let promise = engine.borrow_mut().flow_start(
            flow.script,
            if callback.is_some() {
                Phase::Background
            } else {
                flow.phase
            },
            callback.as_ref(),
            &self.script_call(),
            &mut instance.borrow_mut(),
            &ops,
        );
        let promise = match promise {
            Ok(p) => p,
            Err(e) => {
                self.recorder
                    .borrow_mut()
                    .diagnostic("TypeScript flow", &e, None);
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
        let outcome = loop {
            if self.run_stopped() {
                // Finish sends that started before Stop. Leave the JS continuation suspended.
                while waiting.next().await.is_some() {}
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
                    self.recorder.borrow_mut().diagnostic(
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
            let queued = std::mem::take(&mut *ops.ops.borrow_mut());
            for op in queued {
                match op {
                    Op::TxBegin {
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
                        txs[index] = Some(Rc::new(Tx {
                            exclude_timers,
                            sum_samples: timing == "sumSamples",
                            sample_time: Cell::default(),
                            intervals: collect.then(Default::default),
                            started: Instant::now(),
                            id: format!("{:016x}", fastrand::u64(..)),
                            name,
                            failed: Cell::new(false),
                            sent: Cell::new(0),
                            received: Cell::new(0),
                        }));
                    }
                    Op::TxEnd { index, failed } => {
                        if let Some(inner) = txs.get(index as usize).and_then(|t| t.as_ref()) {
                            inner.failed.set(inner.failed.get() || failed);
                        }
                        self.finish_js_tx(
                            index,
                            &mut txs,
                            &parents,
                            outer,
                            tx_attempts.get(index as usize).cloned().flatten(),
                        );
                    }
                    Op::Background {
                        resolver,
                        options,
                        callback,
                    } => {
                        if stop.is_some() {
                            engine.borrow_mut().flow_resume(
                                resolver,
                                Settle::Reject("ScopeClosedError".into()),
                                &self.script_call(),
                                &ops,
                            );
                            continue;
                        }
                        let parent = instance.borrow().as_ref().unwrap().clone();
                        let child =
                            engine
                                .borrow_mut()
                                .flow_child(&parent, &self.script_call(), &ops);
                        waiting.push(Box::pin(async move {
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
                        waiting.push(Box::pin(async move {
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
                        resolver,
                        delay,
                        tx,
                    } => {
                        if stop.is_some() {
                            engine.borrow_mut().flow_resume(
                                resolver,
                                Settle::Reject("ScopeClosedError: flow stopped".into()),
                                &self.script_call(),
                                &ops,
                            );
                            continue;
                        }
                        let transaction = txs.get(tx as usize).and_then(Clone::clone);
                        waiting.push(Box::pin(async move {
                            if !self.skips_pauses() {
                                let duration = delay.pick(&mut self.rng.borrow_mut());
                                let started = Instant::now();
                                self.pause(duration).await;
                                if let Some(tx) = transaction.as_deref().or(outer) {
                                    tx.add_interval(started, Instant::now());
                                }
                            }
                            (resolver, Settle::Undefined, None)
                        }));
                    }
                    Op::WebSocketMatch {
                        resolver,
                        socket_id,
                        generation,
                        handler,
                    } => {
                        let engine = engine.clone();
                        let ops = &ops;
                        waiting.push(Box::pin(async move {
                            let value = match self
                                .next_websocket_match(&socket_id, generation, handler)
                                .await
                            {
                                Ok(Some(body)) => {
                                    let response = NativeResponse {
                                        ok: true,
                                        status: 200,
                                        size: body.len() as u64,
                                        latency: 0.0,
                                        duration: 0.0,
                                        headers: Default::default(),
                                        body: Some(body),
                                        read_once: false,
                                        extracted: Default::default(),
                                    };
                                    engine
                                        .borrow_mut()
                                        .flow_response(
                                            response,
                                            None,
                                            &self.script_call(),
                                            ops,
                                            &mut Vec::new(),
                                        )
                                        .unwrap_or_else(Settle::Reject)
                                }
                                Ok(None) => Settle::Undefined,
                                Err(error) => Settle::Reject(error.to_string()),
                            };
                            (resolver, value, None)
                        }));
                    }
                    Op::Socket {
                        resolver,
                        operation,
                        tx,
                        retry,
                    } => {
                        if stop.is_some() {
                            engine.borrow_mut().flow_resume(
                                resolver,
                                Settle::Reject("ScopeClosedError: flow stopped".into()),
                                &self.script_call(),
                                &ops,
                            );
                            continue;
                        }
                        let tx = txs.get(tx as usize).and_then(Clone::clone);
                        let attempt = attempts.get(&retry).map(|a| a.0.clone());
                        let engine = engine.clone();
                        let ops = &ops;
                        waiting.push(Box::pin(async move {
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
                            let value = engine
                                .borrow_mut()
                                .flow_response(
                                    response,
                                    None,
                                    &self.script_call(),
                                    ops,
                                    &mut Vec::new(),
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
                        after,
                        tx,
                        retry,
                        site,
                        mode,
                        changing,
                        keys,
                    } => {
                        if stop.is_some() {
                            engine.borrow_mut().flow_resume(
                                resolver,
                                Settle::Reject("ScopeClosedError: flow stopped".into()),
                                &self.script_call(),
                                &ops,
                            );
                            continue;
                        }
                        let prepared = self
                            .site_shape(flow, site, mode, &method, &path, options, keys, changing);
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
                        let engine = engine.clone();
                        let ops = &ops;
                        waiting.push(Box::pin(async move{
                            let shape=match shape{Ok(s)=>s,Err(e)=>return(resolver,Settle::Reject(e),None)};
                            if self.run_stopped() { return (resolver,Settle::Undefined,None); }
                            let mut handle=None;
                            let mut responded=false;
                            let mut sample_failed=false;
                            let mut hook=|response:&crate::http::Response,problems:&mut Vec<String>|{
                                let hook_started=Instant::now();
                                responded=true;
                                // The user's `vu.vars` keeps each extracted name that has a value. A
                                // `which: "all"` extractor always gives a list: its matches (taken, not
                                // copied, from what `extract` collected), `[default]`, or `[]`. Other
                                // extractors pay nothing for it.
                                let mut values:Vec<(String,Extracted)>=if shape.extracted.is_empty(){Vec::new()}else{
                                    let vars=self.vars.borrow();
                                    shape.extracted.iter().filter_map(|(n,s,all)|{
                                        let value=if *all {
                                            Extracted::List(match self.lists.borrow_mut().remove(s){
                                                Some(found)=>found.into(),
                                                None=>vars.get(*s).cloned().flatten().map_or_else(||Rc::from([]),|default|Rc::from([default])),
                                            })
                                        }else{Extracted::Text(vars.get(*s)?.clone()?)};
                                        Some((n.clone(),value))
                                    }).collect()
                                };
                                // Without a handle the values go to `vu.vars` only: moved, not copied.
                                if discard {ops.vars.borrow_mut().extend(std::mem::take(&mut values));}
                                else if !values.is_empty(){ops.vars.borrow_mut().extend(values.iter().cloned());}
                                if discard {
                                    if shape.request.response==Some(bt_plan::model::ResponsePolicy::Keep) && response.body.len()>16*1024*1024 { problems.push("retained response exceeds 16 MiB limit".into()); }
                                    sample_failed = !problems.is_empty();
                                    return None;
                                }
                                let extracted=values.into_iter().collect();
                                let keep=shape.request.response==Some(bt_plan::model::ResponsePolicy::Keep);
                                if keep&&response.body.len()>16*1024*1024{problems.push("retained response exceeds 16 MiB limit".into());}
                                let native=NativeResponse{read_once:false,ok:problems.is_empty(),latency:response.latency.as_secs_f64()*1000.0,size:response.received,status:response.status,duration:response.elapsed.as_secs_f64()*1000.0,headers:crate::script::FlatHeaders::new(&response.headers),body:(keep&&response.body.len()<=16*1024*1024).then(||response.body.clone()),extracted};
                                match engine.borrow_mut().flow_response(native,after.as_ref(),&self.script_call(),ops,problems){Ok(h)=>handle=Some(h),Err(e)=>problems.push(e)}
                                sample_failed = !problems.is_empty();
                                after.as_ref().map(|_|hook_started.elapsed())
                            };
                            {
                                let mut vars=self.vars.borrow_mut();
                                if vars.len()<=shape.last_slot{vars.resize(shape.last_slot+1,None);}
                                for (name,slot,_) in shape.extracted.iter() { vars[*slot]=None; self.js_names.borrow_mut().insert(*slot,name.clone()); }
                            }
                            let request=self.request_with_hook(&shape.request,tx.as_deref().or(outer),after.is_some(),Some(&mut hook));
                            let result=match attempt.as_ref(){Some(a)=>a.clone().scope(request).await,None=>request.await};
                            let failed=sample_failed||!responded||result.is_err();
                            let abort=if attempt.is_some(){None}else if failed {
                                flow_error_abort(flow, ops, result.err())
                            }else{None};
                            let value=if attempt.is_some()&&failed{Settle::Reject("AttemptFailed: request failed in retry".into())}else if discard&&responded&&abort.is_none(){Settle::Undefined}else{match (handle,abort){(Some(h),None)=>h,(_,Some(_))=>Settle::Reject("request failed; flow error policy closed the scope".into()),(None,None)=>Settle::Reject("TransportError: HTTP request failed before a usable response".into())}};
                            (resolver,value,abort)
                        }));
                    }
                }
            }
            let state = engine.borrow_mut().flow_state(&promise, &ops);
            if let FlowState::Failed(error) = &state {
                if !reported_failure && stop.is_none() {
                    self.recorder
                        .borrow_mut()
                        .diagnostic("TypeScript flow", error, None);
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
                self.recorder.borrow_mut().diagnostic(
                    "Flow scope",
                    "flow returned with unawaited operations; draining before cleanup",
                    None,
                );
                stop = Some(Abort::NextIteration);
            }
            if waiting.is_empty() {
                match state {
                    FlowState::Done => break stop.map_or(Ok(()), Err),
                    FlowState::Failed(e) => {
                        break match stop {
                            Some(a) => Err(a),
                            None => {
                                self.recorder
                                    .borrow_mut()
                                    .diagnostic("TypeScript flow", &e, None);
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
                    FlowState::Pending => {
                        self.recorder.borrow_mut().diagnostic(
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
            let next = if let Some(deadline) = deadline {
                tokio::time::timeout_at(deadline, waiting.next())
                    .await
                    .ok()
                    .flatten()
            } else {
                waiting.next().await
            };
            let Some((resolver, value, abort)) = next else {
                self.recorder.borrow_mut().diagnostic(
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
            engine
                .borrow_mut()
                .flow_resume(resolver, value, &self.script_call(), &ops);
        };
        drop(waiting);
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
                .flat_map(|source| source.slots.iter().copied())
                .for_each(add);
        }
    }
    fn finish_js_tx(
        &self,
        index: i32,
        txs: &mut [Option<Rc<Tx>>],
        parents: &[i32],
        outer: Option<&Tx>,
        attempt: Option<Rc<Attempt>>,
    ) {
        let Some(inner) = txs.get_mut(index as usize).and_then(Option::take) else {
            return;
        };
        let parent = parents[index as usize];
        let up = (parent >= 0)
            .then(|| txs.get(parent as usize).and_then(Clone::clone))
            .flatten();
        let up = up.as_deref().or(outer);
        let record = || {
            self.recorder.borrow_mut().record(&Sample {
                flow: self.validation_flow,
                transaction_id: Some(&inner.id),
                transaction_started: Some(inner.started),
                parent: up.map(|p| p.name.as_str()),
                ok: !inner.failed.get(),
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
                    inner.started.elapsed().saturating_sub(pauses)
                } else {
                    inner.started.elapsed()
                },
                sent: inner.sent.get(),
                received: inner.received.get(),
                ..Sample::new(Kind::Transaction, &inner.name)
            })
        };
        if let Some(a) = attempt {
            a.sync_scope(record);
        } else {
            record();
        }
        if let Some(up) = up {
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
    }
}

pub(crate) fn reset_flow_caches() {
    shape::reset();
    site::reset();
}

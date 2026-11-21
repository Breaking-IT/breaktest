//! Executes a flow's asynchronous JavaScript through the native HTTP, check and report path.
use super::*;
use crate::script::{Extracted, FlowOps, FlowState, NativeResponse, Op, Resolver, Settle};
use futures_util::stream::FuturesUnordered;
use serde_json::Value;
type Waiting<'a> = Pin<Box<dyn Future<Output = (Resolver, Settle, Option<Abort>)> + 'a>>;
fn flow_error_abort(flow: &JsFlow, ops: &FlowOps, fallback: Option<Abort>) -> Option<Abort> {
    if flow.phase == "setup" {
        return Some(Abort::StopUser);
    }
    match ops.policy.get() {
        Some(0) => None,
        Some(1) => Some(Abort::NextIteration),
        Some(2) => Some(Abort::StopUser),
        Some(3) => Some(Abort::StopTest),
        _ => fallback,
    }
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
                "background"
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
                } else if flow.phase == "setup" {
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
                        txs[index] = Some(Rc::new(Tx {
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
                            if restore {
                                if let Some((tx, failed, sent, received)) = before {
                                    tx.failed.set(failed);
                                    if held {
                                        tx.sent.set(sent);
                                        tx.received.set(received);
                                    }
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
                            if !ok {
                                tx.failed.set(true);
                            }
                            tx.sent.set(tx.sent.get() + sent);
                            tx.received.set(tx.received.get() + received);
                        }
                        let detail = error.as_ref().map(|message| bt_writer_db::ErrorDetail {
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
                                    kind: Kind::Custom,
                                    name: &name,
                                    elapsed,
                                    ok,
                                    flow: self.validation_flow,
                                    transaction_id: parent.map(|t| t.id.as_str()),
                                    transaction_started: parent.map(|t| t.started),
                                    parent: parent.map(|t| t.name.as_str()),
                                    latency: Duration::from_secs_f64(fields.latency_ms / 1000.0),
                                    connect: fields
                                        .connect_ms
                                        .map(|ms| Duration::from_secs_f64(ms / 1000.0)),
                                    sent,
                                    received,
                                    status,
                                    recording_id: None,
                                    source_path: None,
                                    response_stats: None,
                                    detail: detail.as_ref(),
                                    error: error.as_deref(),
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
                    Op::Sleep { resolver, delay } => {
                        if stop.is_some() {
                            engine.borrow_mut().flow_resume(
                                resolver,
                                Settle::Reject("ScopeClosedError: flow stopped".into()),
                                &self.script_call(),
                                &ops,
                            );
                            continue;
                        }
                        waiting.push(Box::pin(async move {
                            if !self.skips_pauses() {
                                let duration = delay.pick(&mut self.rng.borrow_mut());
                                self.pause(duration).await;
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
                            if let Some(limit)=&self.max_rate{self.throttle(limit).await;}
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
                                    sample_failed=!problems.is_empty();
                                    return None;
                                }
                                let extracted=values.into_iter().collect();
                                let keep=shape.request.response==Some(bt_plan::model::ResponsePolicy::Keep);
                                if keep&&response.body.len()>16*1024*1024{problems.push("retained response exceeds 16 MiB limit".into());}
                                let native=NativeResponse{read_once:false,ok:problems.is_empty(),latency:response.latency.as_secs_f64()*1000.0,size:response.received,status:response.status,duration:response.elapsed.as_secs_f64()*1000.0,headers:crate::script::FlatHeaders::new(&response.headers),body:(keep&&response.body.len()<=16*1024*1024).then(||response.body.clone()),extracted};
                                match engine.borrow_mut().flow_response(native,after.as_ref(),&self.script_call(),ops,problems){Ok(h)=>handle=Some(h),Err(e)=>problems.push(e)}
                                sample_failed=!problems.is_empty();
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
                        Some(2) => Abort::StopUser,
                        Some(3) => Abort::StopTest,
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
                                if flow.phase == "setup" {
                                    Err(Abort::StopUser)
                                } else {
                                    match ops.policy.get() {
                                        Some(2) => Err(Abort::StopUser),
                                        Some(3) => Err(Abort::StopTest),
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
    fn seed_vars(&self, new_user: bool, phase: &str, ops: &FlowOps) {
        let vars = self.vars.borrow();
        let mut seed = ops.vars.borrow_mut();
        let mut add = |slot: usize| {
            if let (Some(Some(value)), Some(name)) = (vars.get(slot), self.program.vars.get(slot)) {
                seed.push((name.clone(), Extracted::Text(value.clone())));
            }
        };
        if new_user {
            (0..self.program.vars.len()).for_each(&mut add);
        } else if phase == "iteration" && self.iteration.get() > 0 {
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
                recording_id: None,
                flow: self.validation_flow,
                transaction_id: Some(&inner.id),
                transaction_started: Some(inner.started),
                response_stats: None,
                source_path: None,
                kind: Kind::Transaction,
                name: &inner.name,
                parent: up.map(|p| p.name.as_str()),
                detail: None,
                ok: !inner.failed.get(),
                elapsed: inner.started.elapsed(),
                latency: Duration::ZERO,
                connect: None,
                sent: inner.sent.get(),
                received: inner.received.get(),
                status: 0,
                error: None,
            })
        };
        if let Some(a) = attempt {
            a.sync_scope(record);
        } else {
            record();
        }
        if let Some(up) = up {
            up.failed.set(up.failed.get() || inner.failed.get());
            up.sent.set(up.sent.get() + inner.sent.get());
            up.received.set(up.received.get() + inner.received.get());
        }
    }
    /// The prepared request of a call. The worker keeps what it prepared for a call site:
    /// with options that never change, the same method and address give the same request;
    /// otherwise the kept request gets the address and the options that changed. JavaScript
    /// sends the full options only the first time.
    #[allow(clippy::too_many_arguments)]
    fn site_shape(
        &self,
        flow: &JsFlow,
        site: u32,
        mode: u8,
        method: &str,
        path: &str,
        options: Option<Value>,
        keys: Vec<String>,
        changing: Vec<Option<Value>>,
    ) -> Result<(Rc<Shape>, bool), String> {
        let discards = |o: &Value| o.get("__discard").and_then(Value::as_bool).unwrap_or(false);
        if mode == 0 {
            let o = options.ok_or("request options are missing")?;
            return Ok((
                Rc::new(self.flow_shape(flow, method, path, &o)?),
                discards(&o),
            ));
        }
        let key = (flow.id, site);
        let Some(o) = options else {
            let kept = SITE_OPTIONS
                .with(|c| c.borrow().get(&site).cloned())
                .ok_or("request call site is not prepared")?;
            let hit = SITE_SHAPES.with(|c| {
                c.borrow()
                    .get(&key)
                    .filter(|e| e.method == method)
                    .map(|e| (e.path == path, e.shape.clone(), e.discard))
            });
            let (same_path, shape, discard) = match hit {
                Some(hit) => hit,
                None => {
                    // Another flow uses the site, or the method changed: prepare from the kept options.
                    let shape = Rc::new(self.flow_shape(flow, method, path, &kept.options)?);
                    let discard = discards(&kept.options);
                    SITE_SHAPES.with(|c| {
                        c.borrow_mut().insert(
                            key,
                            SiteShape {
                                method: method.to_owned(),
                                path: path.to_owned(),
                                shape: shape.clone(),
                                discard,
                            },
                        )
                    });
                    (true, shape, discard)
                }
            };
            if kept.keys.is_empty() && same_path {
                return Ok((shape, discard));
            }
            // The same few values come back (a name per page, an address per asset): the
            // requests made for them are kept, the most recent first.
            // A site whose values are new on almost every call (a token, a timestamp) stops
            // being looked up.
            let (recent, keep) = SITE_RECENT.with(|c| {
                let mut c = c.borrow_mut();
                let site = c.entry(key).or_default();
                if site.misses > 64 && site.hits * 4 < site.misses {
                    return (None, false);
                }
                let Some(at) = site
                    .list
                    .iter()
                    .position(|(p, values, _)| p == path && *values == changing)
                else {
                    site.misses += 1;
                    return (None, true);
                };
                site.hits += 1;
                if at > 0 {
                    let hit = site.list.remove(at);
                    site.list.insert(0, hit);
                }
                (Some(site.list[0].2.clone()), true)
            });
            if let Some(shape) = recent {
                return Ok((shape, discard));
            }
            let remember = keep && changing.iter().flatten().all(small);
            if !remember {
                // Not kept for later calls: bind a request of the site's pool that no call
                // in flight holds, instead of copying the whole request every call.
                if let Some(next) =
                    self.pooled(flow, key, &shape, path, same_path, &kept, &changing)?
                {
                    return Ok((next, discard));
                }
            }
            let mut next = (*shape).clone();
            if !self.rebind(flow, &mut next, path, same_path, &kept, &changing)? {
                // The options do not have the form they had: prepare this call in full.
                let mut full = (*kept.options).clone();
                for (name, value) in kept.keys.iter().zip(&changing) {
                    match value {
                        Some(value) => full[name.as_str()] = value.clone(),
                        None => {
                            full.as_object_mut()
                                .map(|fields| fields.remove(name.as_str()));
                        }
                    }
                }
                return Ok((
                    Rc::new(self.flow_shape(flow, method, path, &full)?),
                    discard,
                ));
            }
            let next = Rc::new(next);
            // Values too large to be worth comparing on every call are not kept.
            if remember {
                SITE_RECENT.with(|c| {
                    let mut c = c.borrow_mut();
                    let site = c.entry(key).or_default();
                    site.list
                        .insert(0, (path.to_owned(), changing, next.clone()));
                    site.list.truncate(8);
                });
            }
            return Ok((next, discard));
        };
        let shape = Rc::new(self.flow_shape(flow, method, path, &o)?);
        let discard = discards(&o);
        // Only options that made a valid request are kept: an error is reported on every call.
        SITE_OPTIONS.with(|c| {
            c.borrow_mut().insert(
                site,
                Rc::new(SiteOptions {
                    options: Rc::new(o),
                    keys: keys.into(),
                }),
            )
        });
        SITE_SHAPES.with(|c| {
            c.borrow_mut().insert(
                key,
                SiteShape {
                    method: method.to_owned(),
                    path: path.to_owned(),
                    shape: shape.clone(),
                    discard,
                },
            )
        });
        Ok((shape, discard))
    }
    /// A request of the site's pool bound to this call; None when the pool is full and every
    /// request in it is in flight, or when the options do not fit the kept request.
    #[allow(clippy::too_many_arguments)]
    fn pooled(
        &self,
        flow: &JsFlow,
        key: (u64, u32),
        base: &Rc<Shape>,
        path: &str,
        same_path: bool,
        kept: &SiteOptions,
        changing: &[Option<Value>],
    ) -> Result<Option<Rc<Shape>>, String> {
        SITE_POOLS.with(|pools| {
            let mut pools = pools.borrow_mut();
            let pool = pools.entry(key).or_insert_with(|| Pool {
                base: base.clone(),
                list: Vec::new(),
                at: 0,
            });
            if !Rc::ptr_eq(&pool.base, base) {
                // The site's request was prepared again (another method): start over.
                *pool = Pool {
                    base: base.clone(),
                    list: Vec::new(),
                    at: 0,
                };
            }
            let n = pool.list.len();
            // Requests finish about in the order they start: look from after the last one taken.
            let free = (0..n)
                .map(|k| (pool.at + k) % n)
                .find(|&i| Rc::strong_count(&pool.list[i].0) == 1);
            let index = match free {
                Some(index) => index,
                None if n < 256 => {
                    pool.list.push((Rc::new((**base).clone()), false));
                    n
                }
                None => return Ok(None),
            };
            pool.at = index + 1;
            let (shape, readdressed) = &mut pool.list[index];
            let next = Rc::get_mut(shape).expect("a free pooled request has no other owner");
            if *readdressed {
                // A previous call gave it another address: rebind only sets the address and the
                // name when they differ from the site's.
                next.request.url = base.request.url.clone();
                next.request.name = base.request.name.clone();
            }
            // Assume the worst until rebind has finished.
            *readdressed = true;
            if !self.rebind(flow, next, path, same_path, kept, changing)? {
                return Ok(None);
            }
            *readdressed = !same_path;
            Ok(Some(shape.clone()))
        })
    }
    /// Gives a kept request the address and the changed options of this call. False when a
    /// changed option no longer fits the kept request (other header names, another type).
    fn rebind(
        &self,
        flow: &JsFlow,
        shape: &mut Shape,
        path: &str,
        same_path: bool,
        kept: &SiteOptions,
        changing: &[Option<Value>],
    ) -> Result<bool, String> {
        let get = |name: &str| match kept.keys.iter().position(|key| key == name) {
            Some(index) => changing.get(index).and_then(Option::as_ref),
            None => kept.options.get(name),
        };
        let name = match get("name") {
            Some(Value::String(name)) => name.as_str(),
            None => path,
            Some(_) => return Ok(false),
        };
        let query = match get("query") {
            Some(Value::Object(query)) => Some(query),
            None => None,
            Some(_) => return Ok(false),
        };
        // The address is the kept one unless the path or the query can differ.
        if !same_path || kept.keys.iter().any(|key| key == "query") {
            let target = if path.starts_with("http://") || path.starts_with("https://") {
                path.to_owned()
            } else {
                format!("{}{path}", flow.base)
            };
            let mut url = url::Url::parse(&target).map_err(|e| e.to_string())?;
            if let Some(query) = query {
                for (k, v) in query {
                    url.query_pairs_mut().append_pair(k, &scalar(v));
                }
            }
            set_literal(&mut shape.request.url, url.as_str());
        }
        if kept.keys.iter().any(|key| key == "name") || !same_path {
            set_literal(&mut shape.request.name, name);
        }
        if kept.keys.iter().any(|key| key == "id" || key == "rec") {
            // `id` wins over the deprecated `rec` when a call gives both.
            shape.request.id = match get("id").or_else(|| get("rec")) {
                Some(Value::String(id)) => Some(id.as_str().into()),
                None => None,
                Some(_) => return Ok(false),
            };
        }
        if kept.keys.iter().any(|key| key == "headers") {
            let (Some(Value::Object(now)), Some(Value::Object(first))) =
                (get("headers"), kept.options.get("headers"))
            else {
                return Ok(false);
            };
            if now.len() != first.len() || !now.keys().all(|name| first.contains_key(name)) {
                return Ok(false);
            }
            for (name, value) in now {
                match shape
                    .request
                    .headers
                    .iter_mut()
                    .find(|(header, _)| header.as_str().eq_ignore_ascii_case(name))
                {
                    Some((_, kept)) => match value {
                        Value::String(text) => set_literal(kept, text),
                        other => set_literal(kept, &scalar(other)),
                    },
                    None => return Ok(false),
                }
            }
        }
        if kept.keys.iter().any(|key| key == "json") {
            let Some(json) = get("json") else {
                return Ok(false);
            };
            if !matches!(shape.request.body, Body::Json(_)) {
                return Ok(false);
            }
            shape.request.body = Body::Json(Json::Literal(json.clone()));
        }
        Ok(true)
    }
    fn flow_shape(
        &self,
        flow: &JsFlow,
        method: &str,
        path: &str,
        o: &Value,
    ) -> Result<Shape, String> {
        for key in [
            "name",
            "response",
            "report",
            "encoding",
            "sourceAddress",
            "version",
        ] {
            if let Some(value) = o.get(key) {
                if !value.is_string() {
                    return Err(format!("request {key} must be a string"));
                }
            }
        }
        for key in ["headers", "hosts", "query", "proxy"] {
            if let Some(value) = o.get(key) {
                if !value.is_object() {
                    return Err(format!("request {key} must be an object"));
                }
            }
        }
        for key in ["followRedirects", "keepAlive"] {
            if let Some(value) = o.get(key) {
                if !value.is_boolean() {
                    return Err(format!("request {key} must be a boolean"));
                }
            }
        }
        if let Some(fields) = o.as_object() {
            for key in fields.keys() {
                if ![
                    "name",
                    "headers",
                    "json",
                    "body",
                    "extract",
                    "check",
                    "query",
                    "response",
                    "report",
                    "id",
                    "rec",
                    "__source",
                    "__discard",
                    "timeout",
                    "followRedirects",
                    "version",
                    "keepAlive",
                    "connectTimeout",
                    "auth",
                    "hosts",
                    "proxy",
                    "sourceAddress",
                    "encoding",
                ]
                .contains(&key.as_str())
                {
                    return Err(format!("unsupported TypeScript request option: {key}"));
                }
            }
        }
        let mut structural = serde_json::Map::new();
        if let Some(fields) = o.as_object() {
            for (key, value) in fields {
                if [
                    "name",
                    "body",
                    "json",
                    "query",
                    "__source",
                    "__discard",
                    "id",
                    "rec",
                ]
                .contains(&key.as_str())
                {
                    continue;
                }
                let value = if key == "headers" {
                    Value::Object(
                        value
                            .as_object()
                            .unwrap()
                            .keys()
                            .map(|k| (k.clone(), Value::Null))
                            .collect(),
                    )
                } else {
                    value.clone()
                };
                structural.insert(key.clone(), value);
            }
        }
        structural.insert(
            "__bodyKind".into(),
            Value::String(
                if o.get("json").is_some() || o.pointer("/body/json").is_some() {
                    "json"
                } else if o.pointer("/body/form").is_some() {
                    "form"
                } else {
                    "other"
                }
                .into(),
            ),
        );
        let structural = Value::Object(structural);
        let cache_key = (flow.id, method.to_owned(), structural);
        let cached = FLOW_SHAPES.with(|c| c.borrow().get(&cache_key).cloned());
        let mut shape = if let Some(shape) = cached {
            shape
        } else {
            let mut shape = self.compile_flow_shape(flow, method, path, o)?;
            // Cache a structural template, never the first request's dynamic payload.
            // Assertions/extractors are shared immutable slices when the template is cloned.
            shape.request.body = Body::None;
            shape.request.url = Tpl::literal("");
            shape.request.name = Tpl::literal("");
            shape.request.source_path.clear();
            shape.request.id = None;
            if let Some(headers) = o.get("headers").and_then(Value::as_object) {
                for (name, value) in &mut shape.request.headers {
                    if headers
                        .keys()
                        .any(|key| name.as_str().eq_ignore_ascii_case(key))
                    {
                        *value = Tpl::literal("");
                    }
                }
            }
            FLOW_SHAPES.with(|c| {
                let mut c = c.borrow_mut();
                if c.len() >= 4096 {
                    c.clear();
                }
                c.insert(cache_key, shape.clone());
            });
            shape
        };
        // Dynamic values never participate in cache identity and cannot grow it with URL IDs.
        let target = if path.starts_with("http://") || path.starts_with("https://") {
            path.to_owned()
        } else {
            format!("{}{path}", flow.base)
        };
        let mut url = url::Url::parse(&target).map_err(|e| e.to_string())?;
        if let Some(query) = o.get("query").and_then(Value::as_object) {
            for (k, v) in query {
                url.query_pairs_mut().append_pair(k, &scalar(v));
            }
        }
        shape.request.url = Tpl::literal(url.as_str());
        shape.request.name = Tpl::literal(o.get("name").and_then(Value::as_str).unwrap_or(path));
        shape.request.source_path = source_path(o.get("__source"));
        shape.request.id = request_id(&o);
        if let Some(h) = o.get("headers").and_then(Value::as_object) {
            for (k, v) in h {
                if let Some((_, value)) = shape
                    .request
                    .headers
                    .iter_mut()
                    .find(|(n, _)| n.as_str().eq_ignore_ascii_case(k))
                {
                    *value = Tpl::literal(&scalar(v));
                }
            }
        }
        shape.request.body = flow_body(o, &mut shape.request.headers, &self.program.script_dir)?;
        Ok(shape)
    }
    fn compile_flow_shape(
        &self,
        flow: &JsFlow,
        method: &str,
        path: &str,
        o: &Value,
    ) -> Result<Shape, String> {
        let t = &flow.template;
        let slot_of = |var: String| {
            let mut slots = flow.slots.lock().unwrap();
            let next = self.program.vars.len() + slots.len();
            *slots.entry(var).or_insert(next)
        };
        let method = http::Method::from_bytes(method.as_bytes()).map_err(|e| e.to_string())?;
        let target = if path.starts_with("http://") || path.starts_with("https://") {
            path.to_owned()
        } else {
            format!("{}{path}", flow.base)
        };
        let mut url = url::Url::parse(&target).map_err(|e| e.to_string())?;
        if let Some(query) = o.get("query").and_then(Value::as_object) {
            for (k, v) in query {
                url.query_pairs_mut().append_pair(k, &scalar(v));
            }
        }
        let mut headers = t.headers.clone();
        if let Some(h) = o.get("headers").and_then(Value::as_object) {
            for (k, v) in h {
                let name = http::HeaderName::from_bytes(k.as_bytes()).map_err(|e| e.to_string())?;
                headers.retain(|(n, _)| n != name);
                headers.push((name, Tpl::literal(&scalar(v))));
            }
        }
        let body = flow_body(o, &mut headers, &self.program.script_dir)?;
        let mut extracted = Vec::new();
        let mut extract = Vec::new();
        if let Some(fields) = o.get("extract").and_then(Value::as_object) {
            for (name, e) in fields {
                let mut e = e.clone();
                if let Some(m) = e.as_object_mut() {
                    if let Some(v) = m.remove("match") {
                        m.insert("which".into(), v);
                    }
                    if let Some(v) = m.remove("attribute") {
                        m.insert("group".into(), v);
                    }
                }
                let model: bt_plan::model::Extract = serde_json::from_value(e)
                    .map_err(|e| format!("invalid extractor {name}: {e}"))?;
                let extractor = crate::program::flow_extractor(name, &model, &slot_of)?;
                extracted.push((
                    name.clone(),
                    extractor.slot,
                    matches!(extractor.which, crate::program::Which::All),
                ));
                extract.push(extractor);
            }
        }
        let mut checks = Vec::new();
        if let Some(check) = o.get("check") {
            let list = match check {
                Value::Array(a) => a.clone(),
                v => vec![v.clone()],
            };
            for c in list {
                let model: bt_plan::model::Assert =
                    serde_json::from_value(c).map_err(|e| format!("invalid check: {e}"))?;
                checks.push(crate::program::flow_check(&model, &slot_of)?);
            }
        }
        let needs_body =
            extract.iter().any(Extractor::needs_body) || checks.iter().any(Check::needs_body);
        let last_slot = self.program.vars.len() + flow.slots.lock().unwrap().len();
        let response = match o.get("response").and_then(Value::as_str) {
            Some("keep") => Some(bt_plan::model::ResponsePolicy::Keep),
            Some("discard") => Some(bt_plan::model::ResponsePolicy::Discard),
            // No option: as in a plan, the body is never kept for the flow's code, but a
            // validation run still shows it.
            None => None,
            Some(_) => return Err("response must be keep or discard".into()),
        };
        let report = match o.get("report") {
            Some(v) => serde_json::from_value(v.clone())
                .map_err(|e| format!("invalid report policy: {e}"))?,
            None => t.report,
        };
        let name = o.get("name").and_then(Value::as_str).unwrap_or(path);
        let source_path = source_path(o.get("__source"));
        let auth = o
            .get("auth")
            .map(|v| {
                serde_json::from_value::<Vec<bt_plan::model::Auth>>(v.clone())
                    .map_err(|e| e.to_string())
                    .map(|rules| {
                        rules
                            .into_iter()
                            .map(|r| AuthRule {
                                prefix: Tpl::literal(&r.url),
                                username: Tpl::literal(&r.username),
                                password: Tpl::literal(&r.password),
                                mechanism: r
                                    .mechanism
                                    .unwrap_or(bt_plan::model::AuthMechanism::Basic),
                                domain: r.domain.as_deref().map(Tpl::literal),
                            })
                            .collect()
                    })
            })
            .transpose()?;
        let route = if ["hosts", "proxy", "sourceAddress"]
            .iter()
            .any(|k| o.get(k).is_some())
        {
            let mut route = t.route.as_deref().unwrap_or(&self.program.http).clone();
            if let Some(hosts) = o.get("hosts").and_then(Value::as_object) {
                for (k, v) in hosts {
                    route.hosts.insert(
                        k.clone(),
                        scalar(v)
                            .parse()
                            .map_err(|e| format!("invalid host address: {e}"))?,
                    );
                }
            }
            if let Some(proxy) = o.get("proxy") {
                let p: bt_plan::model::Proxy =
                    serde_json::from_value(proxy.clone()).map_err(|e| e.to_string())?;
                route.proxy = Some(crate::settings::ProxySetting::parse(
                    &p.url,
                    p.username.as_deref(),
                    p.password.as_deref(),
                    &p.exclude,
                )?);
            }
            if let Some(source) = o.get("sourceAddress") {
                route.source = Some(
                    scalar(source)
                        .parse()
                        .map_err(|e| format!("invalid source address: {e}"))?,
                );
            }
            Some(std::sync::Arc::new(route))
        } else {
            t.route.clone()
        };
        let charset = o
            .get("encoding")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| t.charset.clone());
        let encoding = charset
            .as_deref()
            .map(|e| {
                encoding_rs::Encoding::for_label(e.as_bytes())
                    .ok_or_else(|| format!("unknown encoding: {e}"))
            })
            .transpose()?
            .filter(|e| *e != encoding_rs::UTF_8)
            .or(t.encoding);
        let request = Request {
            auth,
            response,
            report,
            route,
            header_names: t.header_names.clone(),
            source_path,
            id: request_id(&o),
            name: Tpl::literal(name),
            method,
            url: Tpl::literal(url.as_str()),
            query: Vec::new(),
            headers,
            body,
            extract: extract.clone().into(),
            checks: checks.clone().into(),
            timeout: parse_duration(o.get("timeout"))?.or(t.timeout),
            follow_redirects: o
                .get("followRedirects")
                .and_then(Value::as_bool)
                .unwrap_or(t.follow_redirects),
            needs_body,
            needs_wire: checks.iter().any(Check::needs_wire)
                || extract.iter().any(Extractor::needs_wire),
            encoding,
            charset,
            keep_alive: o
                .get("keepAlive")
                .and_then(Value::as_bool)
                .unwrap_or(t.keep_alive),
            connect_timeout: parse_duration(o.get("connectTimeout"))?.or(t.connect_timeout),
            version: match o.get("version") {
                Some(v) => Some(serde_json::from_value(v.clone()).map_err(|e| e.to_string())?),
                None => t.version,
            },
        };
        Ok(Shape {
            request,
            extracted: extracted.into(),
            last_slot,
        })
    }
}
/// Makes a template the literal `text`, reusing its allocation when it already is a literal.
/// The `id` option of a request call, or the deprecated `rec`; `id` wins when both are given.
fn request_id(options: &Value) -> Option<Box<str>> {
    options
        .get("id")
        .or_else(|| options.get("rec"))
        .and_then(Value::as_str)
        .map(Into::into)
}
fn set_literal(tpl: &mut Tpl, text: &str) {
    if let [crate::program::Seg::Text(kept)] = tpl.0.as_mut_slice() {
        if **kept != *text {
            *kept = text.into();
        }
        return;
    }
    *tpl = Tpl::literal(text);
}
/// A changed option small enough to compare on every call: short texts, and objects of them.
fn small(value: &Value) -> bool {
    match value {
        Value::String(text) => text.len() <= 256,
        Value::Object(fields) => {
            fields.len() <= 16
                && fields
                    .values()
                    .all(|v| !v.is_object() && !v.is_array() && small(v))
        }
        Value::Array(_) => false,
        _ => true,
    }
}
fn scalar(v: &Value) -> String {
    v.as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string())
}
#[derive(Clone)]
struct Shape {
    request: Request,
    /// Name, slot, and whether the extractor keeps every match (`which: "all"`).
    extracted: Rc<[(String, usize, bool)]>,
    last_slot: usize,
}

thread_local! {static FLOW_SHAPES:RefCell<std::collections::HashMap<(u64,String,Value),Shape>>=RefCell::default();}
#[derive(Default)]
struct Recent {
    list: Vec<(String, Vec<Option<Value>>, Rc<Shape>)>,
    hits: u32,
    misses: u32,
}
struct SiteOptions {
    options: Rc<Value>,
    /// The options that can differ between calls of the site; none when they never change.
    keys: Rc<[String]>,
}
struct SiteShape {
    method: String,
    path: String,
    shape: Rc<Shape>,
    discard: bool,
}
/// Requests prepared for a site whose values change on almost every call, each reused once
/// no call in flight holds it. Whether a previous call gave it another address goes with it.
struct Pool {
    base: Rc<Shape>,
    list: Vec<(Rc<Shape>, bool)>,
    at: usize,
}
thread_local! {
    static SITE_POOLS: RefCell<std::collections::HashMap<(u64, u32), Pool>> = RefCell::default();
    /// The options a call site was first called with, by the compiler's site number.
    static SITE_OPTIONS: RefCell<std::collections::HashMap<u32, Rc<SiteOptions>>> = RefCell::default();
    /// Requests recently made at a site from values that changed, newest first.
    static SITE_RECENT: RefCell<std::collections::HashMap<(u64, u32), Recent>> = RefCell::default();
    /// The last request prepared for such a site in a flow.
    static SITE_SHAPES: RefCell<std::collections::HashMap<(u64, u32), SiteShape>> = RefCell::default();
}
/// The options JavaScript still has to send for a call site this worker has prepared:
/// those that can differ between calls. None for a site it has not seen.
pub(crate) fn site_known(site: u32) -> Option<Rc<[String]>> {
    SITE_OPTIONS.with(|c| c.borrow().get(&site).map(|kept| kept.keys.clone()))
}
fn flow_body(
    o: &Value,
    headers: &mut Vec<(http::HeaderName, Tpl)>,
    dir: &std::path::Path,
) -> Result<Body, String> {
    let native = o.get("body");
    if let Some(json) = o.get("json").or_else(|| native.and_then(|v| v.get("json"))) {
        if !headers.iter().any(|(h, _)| h == http::header::CONTENT_TYPE) {
            headers.push((http::header::CONTENT_TYPE, Tpl::literal("application/json")));
        }
        return Ok(Body::Json(Json::Literal(json.clone())));
    }
    if let Some(form) = native
        .and_then(|v| v.get("form"))
        .and_then(Value::as_object)
    {
        if !headers.iter().any(|(h, _)| h == http::header::CONTENT_TYPE) {
            headers.push((
                http::header::CONTENT_TYPE,
                Tpl::literal("application/x-www-form-urlencoded"),
            ));
        }
        return Ok(Body::Form(
            form.iter()
                .map(|(k, v)| (k.clone(), Tpl::literal(&scalar(v))))
                .collect(),
        ));
    }
    if let Some(body) = native {
        if let Some(file) = body.get("file").and_then(Value::as_str) {
            return Ok(Body::File(flow_asset(&dir.join(file))?));
        }
        if let Some(multipart) = body.get("multipart") {
            let m: bt_plan::model::Multipart =
                serde_json::from_value(multipart.clone()).map_err(|e| e.to_string())?;
            headers.retain(|(h, _)| h != http::header::CONTENT_TYPE);
            let mut files = Vec::new();
            for f in m.files {
                let path = dir.join(&f.file);
                files.push(Upload {
                    name: f.name,
                    filename: Tpl::literal(f.filename.as_deref().unwrap_or_else(|| {
                        std::path::Path::new(&f.file)
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("upload")
                    })),
                    content_type: f
                        .content_type
                        .unwrap_or_else(|| "application/octet-stream".into()),
                    bytes: flow_asset(&path)?,
                });
            }
            return Ok(Body::Multipart {
                fields: m
                    .fields
                    .iter()
                    .map(|(k, v)| (k.clone(), Tpl::literal(&v.as_text())))
                    .collect(),
                files,
                browser_compatible: m.browser_compatible.unwrap_or(true),
            });
        }
        if let Some(a) = body.as_array() {
            return Ok(Body::File(bytes::Bytes::from(
                a.iter()
                    .map(|v| v.as_u64().unwrap_or(0) as u8)
                    .collect::<Vec<_>>(),
            )));
        }
        return Ok(Body::Text(Tpl::literal(&scalar(
            body.get("text").unwrap_or(body),
        ))));
    }
    Ok(Body::None)
}

fn parse_duration(v: Option<&Value>) -> Result<Option<Duration>, String> {
    v.map(|v| {
        serde_json::from_value::<bt_plan::duration::Dur>(v.clone())
            .map(|d| d.0)
            .map_err(|e| e.to_string())
    })
    .transpose()
}

fn source_path(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(a)) => a.iter().map(scalar).collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    }
}

thread_local! {static FLOW_ASSETS:RefCell<std::collections::HashMap<std::path::PathBuf,bytes::Bytes>>=RefCell::default();}
fn flow_asset(path: &std::path::Path) -> Result<bytes::Bytes, String> {
    if let Some(bytes) = FLOW_ASSETS.with(|cache| cache.borrow().get(path).cloned()) {
        return Ok(bytes);
    }
    let bytes = bytes::Bytes::from(
        bt_plan::archive::read(path)
            .map_err(|e| format!("cannot read asset {}: {e}", path.display()))?,
    );
    FLOW_ASSETS.with(|cache| {
        let mut c = cache.borrow_mut();
        if c.len() >= 128 {
            c.clear();
        }
        c.insert(path.to_owned(), bytes.clone());
    });
    Ok(bytes)
}

pub(crate) fn reset_flow_caches() {
    FLOW_ASSETS.with(|c| c.borrow_mut().clear());
    FLOW_SHAPES.with(|c| c.borrow_mut().clear());
    SITE_OPTIONS.with(|c| c.borrow_mut().clear());
    SITE_SHAPES.with(|c| c.borrow_mut().clear());
    SITE_RECENT.with(|c| c.borrow_mut().clear());
    SITE_POOLS.with(|c| c.borrow_mut().clear());
}

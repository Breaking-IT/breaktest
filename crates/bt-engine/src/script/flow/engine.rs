//! Entering V8 for a flow: starting it, settling its operations, closing its scope.

use super::control::settle_tracking;
use super::response::{Handle, metadata_response_object, response_object};
use super::*;

/// A function the prelude defines for the engine. They are set once, so each is looked up
/// by name once per engine.
pub(in crate::script) fn global_function<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    name: &'static str,
) -> v8::Local<'s, v8::Function> {
    let host = host::host(scope);
    if let Some(function) = host.functions.borrow().get(name) {
        return v8::Local::new(scope, function);
    }
    let global = scope.get_current_context().global(scope);
    let key = v8::String::new(scope, name).unwrap();
    let function =
        v8::Local::<v8::Function>::try_from(global.get(scope, key.into()).unwrap()).unwrap();
    host.functions
        .borrow_mut()
        .insert(name, v8::Global::new(scope, function));
    function
}
/// The user of the flow that is in V8 now, or undefined.
pub(in crate::script) fn current_user<'s>(
    scope: &mut v8::PinScope<'s, '_>,
) -> v8::Local<'s, v8::Value> {
    let user =
        ops(scope).and_then(|ops| ops.vu.borrow().as_ref().map(|vu| v8::Local::new(scope, vu)));
    match user {
        Some(user) => user.into(),
        None => v8::undefined(scope).into(),
    }
}
/// Stores the waiting values (extracted, or the user's variables at its start) on `vu.vars`
/// of the scope's user.
fn store_vars(scope: &mut v8::PinScope, ops: &FlowOps) {
    if ops.vars.borrow().is_empty() {
        return;
    }
    let values = std::mem::take(&mut *ops.vars.borrow_mut());
    let Some(user) = ops.vu.borrow().as_ref().map(|vu| v8::Local::new(scope, vu)) else {
        return;
    };
    let key = v8::String::new(scope, "vars").unwrap();
    let Some(vars) = user
        .get(scope, key.into())
        .and_then(|v| v8::Local::<v8::Object>::try_from(v).ok())
    else {
        return;
    };
    for (name, value) in values {
        let name = v8::String::new(scope, &name).unwrap();
        let Some(value) = value.to_v8(scope) else {
            continue;
        };
        vars.set(scope, name.into(), value);
    }
}
/// What `__flowAfter` returned: the values `after` set on the sample (the prelude checked
/// them), or undefined.
fn sample_override(
    scope: &mut v8::PinScope,
    set: v8::Local<v8::Value>,
) -> crate::http::SampleOverride {
    let Ok(set) = v8::Local::<v8::Object>::try_from(set) else {
        return Default::default();
    };
    let number = |name: &str| {
        let key = v8::String::new(scope, name).unwrap();
        set.get(scope, key.into())
            .filter(|v| v.is_number())
            .and_then(|v| v.number_value(scope))
    };
    crate::http::SampleOverride {
        duration_ms: number("duration"),
        latency_ms: number("latency"),
        status: number("status").map(|s| s as u16),
    }
}
impl Engine {
    fn flow_enter<T>(
        &mut self,
        call: &Call<'_>,
        ops: &FlowOps,
        body: impl FnOnce(&mut v8::PinScope<'_, '_>, &Self) -> T,
    ) -> (T, bool) {
        self.host
            .call
            .set(call as *const Call<'_> as *const Call<'static>);
        self.host.flow.set(ops);
        let deadline = self
            .host
            .runtime
            .stop
            .is_none()
            .then(|| Instant::now() + self.host.runtime.timeout);
        self.watch.start(deadline);
        let result = {
            let this: *const Self = self;
            v8::scope!(let scope,&mut self.isolate);
            let context = v8::Local::new(scope, &self.context);
            let mut cs = v8::ContextScope::new(scope, context);
            v8::scope!(let scope,&mut cs);
            body(scope, unsafe { &*this })
        };
        let timeout = self.watch.end();
        self.host.call.set(std::ptr::null());
        self.host.flow.set(std::ptr::null());
        if timeout {
            self.isolate.cancel_terminate_execution();
            self.flow_poisoned = true;
        }
        if let (Some(stop), Some(state)) = (self.host.stop.take(), call.state) {
            state.stop.set(Some(stop));
        }
        (result, timeout)
    }
    /// Map only once per call site. The same step in a loop shares one series.
    pub(crate) fn action_site(&mut self, stack: String, method: &str) -> (&str, Option<&str>) {
        let at = self.action_sites.entry(stack).or_insert_with_key(|stack| {
            self.lines
                .as_ref()
                .and_then(|(offset, table)| {
                    bt_plan::typescript::lines::stack_location(stack, table, *offset)
                })
                .unwrap_or_else(|| stack.lines().next().unwrap_or("").trim().to_owned())
        });
        let label = self.action_labels.get(&format!("{at}:{method}"));
        (at, label.map(String::as_str))
    }

    pub fn flow_flags(&self, id: usize) -> crate::script::FlowFlags {
        self.flow_flags.get(id).copied().unwrap_or_default()
    }
    pub fn flow_start(
        &mut self,
        id: usize,
        phase: crate::program::Phase,
        flow: &str,
        callback: Option<&v8::Global<v8::Function>>,
        call: &Call<'_>,
        vu: &mut Option<v8::Global<v8::Object>>,
        ops: &FlowOps,
    ) -> Result<(v8::Global<v8::Promise>, FlowState), String> {
        if self.flow_poisoned {
            return Err("flow worker was terminated and cannot safely resume".into());
        }
        let function = callback
            .cloned()
            .unwrap_or_else(|| self.functions[id].clone());
        let (result, timeout) = self.flow_enter(call, ops, |scope, this| {
            v8::tc_scope!(let tc,scope);
            let user = match vu.as_ref() {
                Some(v) => v8::Local::new(tc, v),
                None => {
                    let factory = global_function(tc, "__flowVu");
                    let id = v8::Number::new(tc, call.user as f64);
                    let slot = v8::Number::new(tc, call.state.map_or(1, |s| s.slot) as f64);
                    let started = v8::Number::new(
                        tc,
                        call.state.map_or_else(
                            || crate::script::epoch_ms(std::time::SystemTime::now()),
                            |s| s.started_at,
                        ),
                    );
                    // Setup and teardown flows have no workload: theirs is the flow's name.
                    let workload = call
                        .state
                        .map(|s| s.workload.as_str())
                        .filter(|w| !w.is_empty())
                        .unwrap_or(flow);
                    // Internalized: the users of a flow share one copy of its names.
                    let internalized = || v8::NewStringType::Internalized;
                    let workload =
                        v8::String::new_from_utf8(tc, workload.as_bytes(), internalized()).unwrap();
                    let flow =
                        v8::String::new_from_utf8(tc, flow.as_bytes(), internalized()).unwrap();
                    let undef = v8::undefined(tc).into();
                    let user = factory
                        .call(
                            tc,
                            undef,
                            &[
                                id.into(),
                                slot.into(),
                                started.into(),
                                flow.into(),
                                workload.into(),
                            ],
                        )
                        .and_then(|v| v8::Local::<v8::Object>::try_from(v).ok())
                        .ok_or("cannot create user")?;
                    *vu = Some(v8::Global::new(tc, user));
                    user
                }
            };
            *ops.vu.borrow_mut() = Some(v8::Global::new(tc, user));
            // The user's variables the flow starts with (see `User::seed_vars`).
            store_vars(tc, ops);
            let start = global_function(tc, "__flowStart");
            let function = v8::Local::new(tc, &function);
            let iteration = v8::Number::new(tc, call.iteration as f64);
            let phase = v8::String::new(tc, phase.as_str()).unwrap();
            let slot_iteration =
                v8::Number::new(tc, call.state.map_or(0, |s| s.slot_iteration.get()) as f64);
            let undef = v8::undefined(tc).into();
            match start.call(
                tc,
                undef,
                &[
                    user.into(),
                    function.into(),
                    iteration.into(),
                    phase.into(),
                    slot_iteration.into(),
                ],
            ) {
                Some(v) => {
                    let promise = v8::Local::<v8::Promise>::try_from(v)
                        .map_err(|_| "flow must return a promise".to_owned())?;
                    promise.mark_as_handled();
                    tc.perform_microtask_checkpoint();
                    let state = promise_state(tc, &this.host, this.lines.as_ref(), promise, ops);
                    Ok((v8::Global::new(tc, promise), state))
                }
                None => Err(exception_text(tc, 1, Some(this.prelude))),
            }
        });
        if timeout {
            Err("flow execution timed out; worker cannot safely resume".into())
        } else {
            result
        }
    }
    pub fn flow_response(
        &mut self,
        native: NativeResponse,
        after: Option<&v8::Global<v8::Function>>,
        call: &Call<'_>,
        ops: &FlowOps,
        failures: &mut Vec<String>,
        overrides: &mut crate::http::SampleOverride,
    ) -> Result<Settle, String> {
        let bytes = native.retained_size();
        let created = ops.responses_created.get() + 1;
        ops.responses_created.set(created);
        if created.is_multiple_of(128) {
            ops.responses
                .borrow_mut()
                .retain(|_, entry| entry.payload.borrow().is_some());
        }
        if ops.responses.borrow().len() >= 65536
            || ops.retained_bytes.get().saturating_add(bytes) > 64 * 1024 * 1024
        {
            // Memory pressure from live native buffers must be visible to V8. At the
            // hard safety bound, collect unreachable wrappers before rejecting live data.
            self.isolate.low_memory_notification();
            ops.responses
                .borrow_mut()
                .retain(|_, entry| entry.payload.borrow().is_some());
            if ops.responses.borrow().len() >= 65536
                || ops.retained_bytes.get().saturating_add(bytes) > 64 * 1024 * 1024
            {
                self.flow_poisoned = true;
                return Err("flow response retention limit exceeded (65536 live handles or 64 MiB native response data)".into());
            }
        }
        ops.retained_bytes.set(ops.retained_bytes.get() + bytes);
        self.next_response_id += 1;
        let id = self.next_response_id;
        let payload = Rc::new(RefCell::new(Some(native)));
        ops.responses.borrow_mut().insert(
            id,
            ResponseEntry {
                payload: payload.clone(),
                handle: Handle::Pending,
                external: false,
            },
        );
        // Without `after`, nothing in JavaScript sees the response before its promise is
        // settled: its object is made then, in the same entry into V8.
        let Some(callback) = after else {
            return Ok(Settle::Native(id));
        };
        let ((result, scheduled), timeout) = self.flow_enter(call, ops, |scope, this| {
            store_vars(scope, ops);
            v8::tc_scope!(let tc,scope);
            let undef = v8::undefined(tc).into();
            let user = current_user(tc);
            let Some(response) = response_object(tc, ops, id, false) else {
                return (Err(exception_text(tc, 1, Some(this.prelude))), false);
            };
            let callback = v8::Local::new(tc, callback);
            let after = global_function(tc, "__flowAfter");
            let errors = v8::Array::new(tc, 0);
            this.host.after_scheduled.set(false);
            // Promises are watched only while `after` runs.
            let watch = global_function(tc, "__flowAfterPromise");
            tc.set_promise_hooks(Some(watch), None, None, None);
            let called = after.call(
                tc,
                undef,
                &[callback.into(), response.into(), errors.into(), user],
            );
            tc.set_promise_hooks(None, None, None, None);
            let scheduled = match called {
                Some(set) => {
                    *overrides = sample_override(tc, set);
                    this.host.after_scheduled.get()
                }
                None => {
                    failures.push(exception_text(tc, 1, Some(this.prelude)));
                    true
                }
            };
            for i in 0..errors.length() {
                if let Some(v) = errors.get_index(tc, i) {
                    failures.push(v.to_rust_string_lossy(tc));
                }
            }
            (
                Ok(Settle::Response(v8::Global::new(tc, response))),
                scheduled,
            )
        });
        if scheduled || timeout {
            self.flow_poisoned = true;
            failures
                .push("after hook scheduled asynchronous work or timed out; worker stopped".into());
        }
        if let Some(response) = payload.borrow_mut().as_mut() {
            response.ok = failures.is_empty();
            // From here on the response reads as it is recorded.
            if let Some(ms) = overrides.duration_ms {
                response.duration = ms;
            }
            if let Some(ms) = overrides.latency_ms {
                response.latency = ms;
            }
            if overrides.duration_ms.is_some() || overrides.latency_ms.is_some() {
                response.latency = response.latency.min(response.duration);
            }
            if let Some(status) = overrides.status {
                response.status = status;
            }
        }
        result
    }
    pub fn flow_resume(
        &mut self,
        promise: &v8::Global<v8::Promise>,
        resolver: Resolver,
        value: Settle,
        call: &Call<'_>,
        ops: &FlowOps,
    ) -> FlowState {
        if self.flow_poisoned {
            return FlowState::Failed(
                "flow worker cannot safely resume after invalid asynchronous hook or execution timeout"
                    .into(),
            );
        }
        let (state, timeout) = self.flow_enter(call, ops, |scope, this| {
            store_vars(scope, ops);
            let Resolver { resolver, tx } = resolver;
            let resolver = v8::Local::new(scope, &resolver);
            settle_tracking(scope, ops, resolver.get_promise(scope), &value);
            let value = match value {
                Settle::Response(v) => Ok(v8::Local::new(scope, &v).into()),
                Settle::Native(id) => response_object(scope, ops, id, true)
                    .map(Into::into)
                    .ok_or_else(|| "cannot create the response handle".to_owned()),
                Settle::Metadata {
                    ok,
                    status,
                    latency,
                    duration,
                    size,
                } => metadata_response_object(scope, ok, status, latency, duration, size)
                    .map(Into::into)
                    .ok_or_else(|| "cannot create the response handle".to_owned()),
                Settle::Text(s) => Ok(v8::String::new(scope, &s).unwrap().into()),
                Settle::Undefined => Ok(v8::undefined(scope).into()),
                Settle::Reject(message) => Err(message),
            };
            match value {
                Ok(value) => {
                    resolver.resolve(scope, value);
                }
                Err(message) => {
                    let msg = v8::String::new(scope, &message).unwrap();
                    let factory = global_function(scope, "__flowError");
                    let undef = v8::undefined(scope).into();
                    let err = factory
                        .call(scope, undef, &[msg.into()])
                        .unwrap_or_else(|| v8::Exception::error(scope, msg));
                    resolver.reject(scope, err);
                }
            }
            if tx >= 0 {
                // Settled: no longer pending in its transaction and those around it.
                let mut done = Vec::new();
                let waiting = !ops.tx_waiters.borrow().is_empty();
                {
                    let parents = ops.tx_parent.borrow();
                    let mut pending = ops.tx_pending.borrow_mut();
                    let mut t = tx;
                    while t >= 0 {
                        let n = &mut pending[t as usize];
                        *n = n.saturating_sub(1);
                        if *n == 0 && waiting {
                            done.push(t);
                        }
                        t = parents[t as usize];
                    }
                }
                if !done.is_empty() {
                    let woken: Vec<_> = {
                        let mut waiters = ops.tx_waiters.borrow_mut();
                        let (woken, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut *waiters)
                            .into_iter()
                            .partition(|(t, _)| done.contains(t));
                        *waiters = kept;
                        woken
                    };
                    let undef = v8::undefined(scope).into();
                    for (_, waiter) in woken {
                        v8::Local::new(scope, &waiter).resolve(scope, undef);
                    }
                }
            }
            scope.perform_microtask_checkpoint();
            let promise = v8::Local::new(scope, promise);
            promise_state(scope, &this.host, this.lines.as_ref(), promise, ops)
        });
        if timeout {
            FlowState::Failed(
                "flow worker cannot safely resume after invalid asynchronous hook or execution timeout"
                    .into(),
            )
        } else {
            state
        }
    }
    /// The iteration of a browser flow ends: the glue finalises its pages' metrics, which it
    /// queues on `ops`.
    pub fn flow_browser_finish(
        &mut self,
        vu: &v8::Global<v8::Object>,
        call: &Call<'_>,
        ops: &FlowOps,
    ) {
        if self.flow_poisoned {
            return;
        }
        self.flow_enter(call, ops, |scope, _| {
            let finish = global_function(scope, "__flowBrowserFinish");
            let vu = v8::Local::new(scope, vu);
            let undef = v8::undefined(scope).into();
            finish.call(scope, undef, &[vu.into()]);
        });
    }
    /// The user `vu` ended, its scopes closed: the glue's state of its browser session when the
    /// glue finds it can be reset to a new user's state (`script/browser.js`, `release`).
    pub fn flow_browser_release(
        &mut self,
        vu: &v8::Global<v8::Object>,
        call: &Call<'_>,
        ops: &FlowOps,
    ) -> Option<v8::Global<v8::Value>> {
        if self.flow_poisoned {
            return None;
        }
        self.flow_enter(call, ops, |scope, _| {
            let release = global_function(scope, "__flowBrowserRelease");
            let vu = v8::Local::new(scope, vu);
            let undef = v8::undefined(scope).into();
            let state = release.call(scope, undef, &[vu.into()])?;
            state.is_object().then(|| v8::Global::new(scope, state))
        })
        .0
    }
    pub fn flow_close(&mut self, vu: &v8::Global<v8::Object>, call: &Call<'_>, ops: &FlowOps) {
        if !self.flow_poisoned {
            self.flow_enter(call, ops, |scope, _| {
                // Values of requests whose promise was never settled still belong to the user.
                store_vars(scope, ops);
                let close = global_function(scope, "__flowClose");
                let vu = v8::Local::new(scope, vu);
                let undef = v8::undefined(scope).into();
                close.call(scope, undef, &[vu.into()]);
            });
        }
        let entries = std::mem::take(&mut *ops.responses.borrow_mut());
        for (_, entry) in entries {
            let native = entry.payload.borrow_mut().take();
            if let Some(native) = native {
                let bytes = native.retained_size();
                ops.retained_bytes
                    .set(ops.retained_bytes.get().saturating_sub(bytes));
                if entry.external {
                    self.isolate
                        .adjust_amount_of_external_allocated_memory(-(bytes as i64));
                }
            }
            // Dropping the weak handle cancels its finalizer. The payload was already
            // taken above, so a callback during cleanup also cannot release it twice.
        }
    }
    pub fn flow_child(
        &mut self,
        parent: &v8::Global<v8::Object>,
        call: &Call<'_>,
        ops: &FlowOps,
    ) -> Result<v8::Global<v8::Object>, String> {
        self.flow_enter(call, ops, |scope, _| {
            let factory = global_function(scope, "__flowChild");
            let parent = v8::Local::new(scope, parent);
            let undef = v8::undefined(scope).into();
            factory
                .call(scope, undef, &[parent.into()])
                .and_then(|v| v8::Local::<v8::Object>::try_from(v).ok())
                .map(|v| v8::Global::new(scope, v))
                .ok_or_else(|| "cannot create background scope".into())
        })
        .0
    }
    pub fn flow_is_poisoned(&self) -> bool {
        self.flow_poisoned
    }
}

fn promise_state(
    scope: &mut v8::PinScope<'_, '_>,
    host: &host::Host,
    lines: Option<&(usize, String)>,
    promise: v8::Local<'_, v8::Promise>,
    ops: &FlowOps,
) -> FlowState {
    // Nothing to look for until a promise has been rejected in this engine.
    if host.rejections.get() {
        let unhandled = global_function(scope, "__flowUnhandled");
        let receiver = v8::undefined(scope).into();
        let user: v8::Local<v8::Value> = match ops.vu.borrow().as_ref() {
            Some(vu) => v8::Local::new(scope, vu).into(),
            None => v8::undefined(scope).into(),
        };
        if let Some(error) = unhandled.call(scope, receiver, &[promise.into(), user]) {
            if error.is_null() {
                host.rejections.set(false);
            } else if !error.is_undefined() {
                return FlowState::Failed(error.to_rust_string_lossy(scope));
            }
        }
    }
    match promise.state() {
        v8::PromiseState::Pending => FlowState::Pending,
        v8::PromiseState::Fulfilled => FlowState::Done,
        v8::PromiseState::Rejected => {
            promise.mark_as_handled();
            let error = promise.result(scope);
            let mut text = error.to_rust_string_lossy(scope);
            // The transaction it failed (see `vu.transaction` in the prelude).
            ops.error_tx.set(
                v8::Local::<v8::Object>::try_from(error)
                    .ok()
                    .and_then(|object| {
                        let key = v8::String::new(scope, "__btTransaction")?;
                        let value = object.get(scope, key.into())?;
                        v8::Local::<v8::Int32>::try_from(value).ok()
                    })
                    .map(|index| index.value()),
            );
            // Where in the project's sources it was thrown, from its stack.
            if let (Some((before, table)), Ok(object)) =
                (lines, v8::Local::<v8::Object>::try_from(error))
                && let Some(key) = v8::String::new(scope, "stack")
                && let Some(stack) = object.get(scope, key.into()).filter(|s| s.is_string())
                && let Some(at) = bt_plan::typescript::lines::stack_location(
                    &stack.to_rust_string_lossy(scope),
                    table,
                    *before,
                )
            {
                text = format!("{}\n    at {at}", text.trim_end());
            }
            FlowState::Failed(text)
        }
    }
}

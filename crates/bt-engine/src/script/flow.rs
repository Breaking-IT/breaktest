//! Async flow host bridge. Payloads stay native until a response field is read.
use super::*;
use bytes::Bytes;
use std::time::Duration;

pub enum Op {
    Send {
        resolver: v8::Global<v8::PromiseResolver>,
        method: String,
        path: String,
        options: serde_json::Value,
        after: Option<v8::Global<v8::Function>>,
        tx: i32,
        retry: i32,
    },
    Background {
        resolver: v8::Global<v8::PromiseResolver>,
        options: serde_json::Value,
        callback: v8::Global<v8::Function>,
    },
    BackgroundControl {
        resolver: v8::Global<v8::PromiseResolver>,
        key: String,
        action: String,
    },
    Sleep {
        resolver: v8::Global<v8::PromiseResolver>,
        delay: crate::program::Delay,
    },
    TxBegin {
        index: i32,
        name: String,
        parent: i32,
        retry: i32,
    },
    RetryBegin {
        index: i32,
        number: u32,
        hold: bool,
        parent: i32,
        tx: i32,
    },
    RetryEnd {
        index: i32,
        keep: bool,
        restore: bool,
    },
    TxEnd {
        index: i32,
        failed: bool,
    },
}
#[derive(Default)]
pub struct FlowOps {
    pub ops: RefCell<Vec<Op>>,
    tracked: RefCell<HashMap<i32, Vec<TrackedOperation>>>,
    responses: RefCell<HashMap<u64, ResponseEntry>>,
    pub policy: Cell<Option<i32>>,
    pub drain_deadline: Cell<Option<Instant>>,
    retained_bytes: Rc<Cell<usize>>,
    responses_created: Cell<usize>,
    drain_depth: Cell<u32>,
    next_tx: Cell<i32>,
    next_retry: Cell<i32>,
    vu: RefCell<Option<v8::Global<v8::Object>>>,
}
struct TrackedOperation {
    promise: v8::Global<v8::Promise>,
    owners: Vec<v8::Global<v8::Set>>,
    attempt: Option<v8::Global<v8::Object>>,
}

pub struct NativeResponse {
    pub status: u16,
    pub duration: f64,
    pub ok: bool,
    pub latency: f64,
    pub size: u64,
    pub headers: http::HeaderMap,
    pub body: Option<Bytes>,
    pub extracted: HashMap<String, Option<String>>,
}
impl NativeResponse {
    fn retained_size(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.body.as_ref().map_or(0, |b| b.len())
            + self
                .headers
                .iter()
                .map(|(k, v)| k.as_str().len() + v.as_bytes().len() + 64)
                .sum::<usize>()
            + self
                .extracted
                .iter()
                .map(|(k, v)| k.len() + v.as_ref().map_or(0, |v| v.len()) + 64)
                .sum::<usize>()
    }
}
struct ResponseEntry {
    payload: Rc<RefCell<Option<NativeResponse>>>,
    handle: Option<v8::Weak<v8::Object>>,
}
pub enum FlowState {
    Pending,
    Done,
    Failed(String),
}
pub enum Settle {
    Response(v8::Global<v8::Object>),
    Undefined,
    Text(String),
    Reject(String),
}
fn ops(scope: &mut v8::PinScope) -> Option<&'static FlowOps> {
    let pointer = host::host(scope).flow.get();
    // Set only while entering V8 synchronously; the executor owns the queue for this entry.
    (!pointer.is_null()).then(|| unsafe { &*pointer })
}
fn promise(
    scope: &mut v8::PinScope,
    rv: &mut v8::ReturnValue,
) -> Option<v8::Global<v8::PromiseResolver>> {
    let resolver = v8::PromiseResolver::new(scope)?;
    // Native operations are observed by the executor even when user code forgets await.
    // A user await/then still produces its own rejection as usual.
    resolver.get_promise(scope).mark_as_handled();
    rv.set(resolver.get_promise(scope).into());
    Some(v8::Global::new(scope, resolver))
}
/// Scoped drains need the outstanding promises, but completion is already known natively.
/// Remove them before settling, without allocating a JS .then and two cleanup closures.
pub(super) fn track_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let Some(ops) = ops(scope) else { return };
    let Ok(promise) = v8::Local::<v8::Promise>::try_from(args.get(0)) else { return };
    let Ok(owners) = v8::Local::<v8::Array>::try_from(args.get(1)) else { return };
    let mut tracked = Vec::with_capacity(owners.length() as usize);
    for i in 0..owners.length() {
        let Some(owner) = owners.get_index(scope, i).and_then(|v| v8::Local::<v8::Set>::try_from(v).ok()) else { continue };
        owner.add(scope, promise.into());
        tracked.push(v8::Global::new(scope, owner));
    }
    let attempt = v8::Local::<v8::Object>::try_from(args.get(2)).ok().map(|v| v8::Global::new(scope, v));
    ops.tracked.borrow_mut().entry(promise.get_identity_hash().get()).or_default().push(TrackedOperation {
        promise: v8::Global::new(scope, promise), owners: tracked, attempt,
    });
    rv.set(promise.into());
}

fn settle_tracking(scope: &mut v8::PinScope, ops: &FlowOps, promise: v8::Local<v8::Promise>, value: &Settle) {
    let key = promise.get_identity_hash().get();
    let mut tracked = ops.tracked.borrow_mut();
    let Some(bucket) = tracked.get_mut(&key) else { return };
    // Identity hashes can collide. Compare the actual promise before removing an owner.
    let Some(index) = bucket.iter().position(|entry| v8::Local::new(scope, &entry.promise).strict_equals(promise.into())) else { return };
    let entry = bucket.swap_remove(index);
    if bucket.is_empty() { tracked.remove(&key); }
    drop(tracked);
    for owner in entry.owners { v8::Local::new(scope, &owner).delete(scope, promise.into()); }
    if matches!(value, Settle::Reject(message) if message.contains("AttemptFailed")) {
        if let Some(attempt) = entry.attempt {
            let attempt = v8::Local::new(scope, &attempt);
            let key = v8::String::new(scope, "failed").unwrap();
            let value = v8::Boolean::new(scope, true);
            attempt.set(scope, key.into(), value.into());
        }
    }
}

pub(super) fn drain_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else { return };
    if args.get(0).boolean_value(scope) {
        if ops.drain_depth.get() == 0 {
            ops.drain_deadline
                .set(Some(Instant::now() + Duration::from_secs(5)));
        }
        ops.drain_depth.set(ops.drain_depth.get() + 1);
    } else {
        ops.drain_depth.set(ops.drain_depth.get().saturating_sub(1));
        if ops.drain_depth.get() == 0 {
            ops.drain_deadline.set(None);
        }
    }
}
pub(super) fn send_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else {
        return host::throw(scope, "requests require an active flow");
    };
    let method = host::arg(scope, &args, 0);
    let path = host::arg(scope, &args, 1);
    v8::tc_scope!(let scope, scope);
    let input = v8::Local::new(scope, args.get(2));
    let options = match request_json(scope, input, "", &mut Vec::new()) {
        Ok(Some(value)) => value,
        Ok(None) => { host::throw(scope, "invalid request options"); scope.rethrow(); return; },
        Err(error) => {
            if !scope.has_caught() {
                if error.starts_with("BigInt") || error.starts_with("circular") { host::throw_type(scope, &error); }
                else { host::throw(scope, &error); }
            }
            scope.rethrow();
            return;
        }
    };
    let after = v8::Local::<v8::Function>::try_from(args.get(3))
        .ok()
        .map(|f| v8::Global::new(scope, f));
    let tx = args.get(4).int32_value(scope).unwrap_or(-1);
    let retry = args.get(5).int32_value(scope).unwrap_or(-1);
    let Some(resolver) = promise(scope, &mut rv) else {
        return;
    };
    ops.ops.borrow_mut().push(Op::Send {
        resolver,
        method,
        path,
        options,
        after,
        tx,
        retry,
    });
}
/// Transfer JSON-compatible options directly, preserving getters, toJSON, omissions and
/// array holes. No JSON text is allocated or parsed on the ordinary request path.
fn request_json<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    mut value: v8::Local<'s, v8::Value>,
    key: &str,
    stack: &mut Vec<v8::Local<'s, v8::Object>>,
) -> Result<Option<serde_json::Value>, String> {
    use serde_json::Value as J;
    if stack.len() >= 128 { return Err("request options exceed JSON nesting limit".into()); }
    if value.is_object() || value.is_big_int() {
        let object = value.to_object(scope).ok_or("cannot read request options")?;
        let name = v8::String::new(scope, "toJSON").unwrap();
        let method = object.get(scope, name.into()).ok_or("cannot read toJSON")?;
        if let Ok(function) = v8::Local::<v8::Function>::try_from(method) {
            let key = v8::String::new(scope, key).ok_or("request key is too large")?;
            value = function.call(scope, value, &[key.into()]).ok_or("request toJSON failed")?;
        }
    }
    if value.is_number_object() {
        let n = value.number_value(scope).ok_or("invalid boxed number")?;
        value = v8::Number::new(scope, n).into();
    } else if value.is_string_object() {
        value = value.to_string(scope).ok_or("invalid boxed string")?.into();
    } else if value.is_boolean_object() {
        let f = global_function(scope, "__flowBooleanValue");
        let undefined = v8::undefined(scope).into();
        value = f.call(scope, undefined, &[value]).ok_or("invalid boxed boolean")?;
    }
    if value.is_big_int() || value.is_big_int_object() { return Err("BigInt cannot be serialized as request JSON".into()); }
    if value.is_null() { return Ok(Some(J::Null)); }
    if value.is_undefined() || value.is_function() || value.is_symbol() { return Ok(None); }
    if value.is_boolean() { return Ok(Some(J::Bool(value.boolean_value(scope)))); }
    if value.is_string() { return Ok(Some(J::String(request_string(scope, value)?))); }
    if value.is_number() {
        let n = value.number_value(scope).ok_or("invalid number")?;
        if n.is_finite() && n.abs() > 9_007_199_254_740_991.0 {
            // Preserve JS's decimal spelling beyond the safe integer range.
            return serde_json::from_str(&value.to_rust_string_lossy(scope)).map(Some).map_err(|e| e.to_string());
        }
        // JSON.stringify emits integral numbers without a fractional part. Keep that
        // representation for native integer options and byte arrays as well.
        if n.fract() == 0.0 {
            if n >= i64::MIN as f64 && n < 9_223_372_036_854_775_808.0 { return Ok(Some(J::from(n as i64))); }
            if n >= 0.0 && n < 18_446_744_073_709_551_616.0 { return Ok(Some(J::from(n as u64))); }
        }
        return Ok(Some(serde_json::Number::from_f64(n).map(J::Number).unwrap_or(J::Null)));
    }
    let object = v8::Local::<v8::Object>::try_from(value).map_err(|_| "unsupported request value")?;
    // Raw JSON objects have a null prototype. Avoid the JS type probe for ordinary
    // option objects, and never introduce a getPrototypeOf trap for user proxies.
    if !value.is_proxy() && object.get_prototype(scope).is_some_and(|v| v.is_null()) {
        let is_raw = global_function(scope, "__flowRawJSON");
        let undefined = v8::undefined(scope).into();
        if is_raw.call(scope, undefined, &[value]).is_some_and(|v| v.is_true()) {
            let key = v8::String::new(scope, "rawJSON").unwrap();
            let raw = object.get(scope, key.into()).ok_or("invalid raw JSON")?;
            return serde_json::from_str(&raw.to_rust_string_lossy(scope)).map(Some).map_err(|e| e.to_string());
        }
    }
    if stack.iter().any(|ancestor| ancestor.strict_equals(value)) { return Err("circular request options".into()); }
    stack.push(object);
    let result = if let Ok(array) = v8::Local::<v8::Array>::try_from(value) {
        let mut items = Vec::with_capacity(array.length() as usize);
        for index in 0..array.length() {
            let value = array.get_index(scope, index).ok_or("cannot read request array")?;
            items.push(request_json(scope, value, &index.to_string(), stack)?.unwrap_or(J::Null));
        }
        J::Array(items)
    } else {
        let names = object.get_own_property_names(scope, v8::GetPropertyNamesArgs {
            mode: v8::KeyCollectionMode::OwnOnly,
            key_conversion: v8::KeyConversionMode::ConvertToString,
            ..Default::default()
        }).ok_or("cannot enumerate request options")?;
        let mut fields = serde_json::Map::new();
        for index in 0..names.length() {
            let key = names.get_index(scope, index).ok_or("cannot read request key")?;
            let child = object.get(scope, key).ok_or("cannot read request property")?;
            let key = request_string(scope, key)?;
            if let Some(value) = request_json(scope, child, &key, stack)? { fields.insert(key, value); }
        }
        J::Object(fields)
    };
    stack.pop();
    Ok(Some(result))
}

fn request_string(scope: &mut v8::PinScope, value: v8::Local<v8::Value>) -> Result<String, String> {
    let text = value.to_rust_string_lossy(scope);
    if text.contains('\u{fffd}') {
        let string = value.to_string(scope).ok_or("invalid request string")?;
        let mut units = vec![0u16; string.length()];
        string.write_v2(scope, 0, &mut units, v8::WriteFlags::empty());
        if char::decode_utf16(units).any(|c| c.is_err()) { return Err("invalid Unicode surrogate in request options".into()); }
    }
    Ok(text)
}

fn decode_sleep(source:&str)->Result<crate::program::Delay,String> {
    use bt_plan::model::ShapedDelay;
    use crate::program::Delay;
    let value:serde_json::Value=serde_json::from_str(source).map_err(|e|format!("invalid sleep delay: {e}"))?;
    let shape=match value.as_str(){
        Some(text)=>ShapedDelay::Fixed(bt_plan::duration::Dur(bt_plan::duration::parse(text)?)),
        None=>serde_json::from_value::<ShapedDelay>(value).map_err(|e|format!("invalid sleep delay: {e}"))?,
    };
    let delay=match shape {
        ShapedDelay::Fixed(duration)=>Delay::Fixed(duration.0),
        ShapedDelay::Random(range)|ShapedDelay::Gaussian(range) if range.min>range.max=>return Err("sleep minimum must not exceed maximum".into()),
        ShapedDelay::Random(range)=>Delay::Random(range.min.0,range.max.0),
        ShapedDelay::Gaussian(range)=>Delay::Gaussian(range.min.0,range.max.0),
    };
    let maximum=match delay{Delay::Fixed(duration)=>duration,Delay::Random(_,maximum)|Delay::Gaussian(_,maximum)=>maximum};
    if Instant::now().checked_add(maximum).is_none(){return Err("sleep duration exceeds the platform deadline range".into());}
    Ok(delay)
}
pub(super) fn sleep_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else {
        return host::throw(scope, "sleep requires an active flow");
    };
    let delay=match decode_sleep(&host::arg(scope,&args,0)){Ok(delay)=>delay,Err(error)=>return host::throw(scope,&error)};
    let Some(resolver) = promise(scope, &mut rv) else {
        return;
    };
    ops.ops.borrow_mut().push(Op::Sleep { resolver, delay });
}
pub(super) fn tx_begin_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else {
        return host::throw(scope, "transaction requires an active flow");
    };
    let name = host::arg(scope, &args, 0);
    let parent = args.get(1).int32_value(scope).unwrap_or(-1);
    let index = ops.next_tx.get();
    ops.next_tx.set(index + 1);
    ops.ops.borrow_mut().push(Op::TxBegin {
        index,
        name,
        parent,
        retry: args.get(2).int32_value(scope).unwrap_or(-1),
    });
    rv.set(v8::Integer::new(scope, index).into());
}
pub(super) fn tx_end_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    if let Some(ops) = ops(scope) {
        ops.ops.borrow_mut().push(Op::TxEnd {
            index: args.get(0).int32_value(scope).unwrap_or(-1),
            failed: args.get(1).boolean_value(scope),
        });
    }
}
pub(super) fn background_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else { return };
    let options = match serde_json::from_str(&host::arg(scope, &args, 0)) {
        Ok(v) => v,
        Err(e) => return host::throw(scope, &e.to_string()),
    };
    let callback = match v8::Local::<v8::Function>::try_from(args.get(1)) {
        Ok(f) => v8::Global::new(scope, f),
        Err(_) => return host::throw(scope, "background requires a callback"),
    };
    let Some(resolver) = promise(scope, &mut rv) else {
        return;
    };
    ops.ops.borrow_mut().push(Op::Background {
        resolver,
        options,
        callback,
    });
}
pub(super) fn background_control_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else { return };
    let key = host::arg(scope, &args, 0);
    let action = host::arg(scope, &args, 1);
    let Some(resolver) = promise(scope, &mut rv) else {
        return;
    };
    ops.ops.borrow_mut().push(Op::BackgroundControl {
        resolver,
        key,
        action,
    });
}
pub(super) fn retry_begin_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else { return };
    let index = ops.next_retry.get();
    ops.next_retry.set(index + 1);
    ops.ops.borrow_mut().push(Op::RetryBegin {
        index,
        number: args.get(0).uint32_value(scope).unwrap_or(1),
        hold: args.get(1).boolean_value(scope),
        parent: args.get(2).int32_value(scope).unwrap_or(-1),
        tx: args.get(3).int32_value(scope).unwrap_or(-1),
    });
    rv.set(v8::Integer::new(scope, index).into());
}
pub(super) fn retry_end_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    if let Some(ops) = ops(scope) {
        ops.ops.borrow_mut().push(Op::RetryEnd {
            index: args.get(0).int32_value(scope).unwrap_or(-1),
            keep: args.get(1).boolean_value(scope),
            restore: args.get(2).boolean_value(scope),
        });
    }
}
pub(super) fn stop_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let level = host::arg(scope, &args, 0);
    let stop = match level.as_str() {
        "iteration" => Stop::Iteration,
        "user" => Stop::User,
        "test" => Stop::Test,
        _ => return host::throw(scope, "invalid stop scope"),
    };
    host::host(scope).stop.set(Some(stop));
}
pub(super) fn policy_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else { return };
    let value = host::arg(scope, &args, 0);
    ops.policy.set(match value.as_str() {
        "continue" => Some(0),
        "stop" => Some(1),
        "stopUser" => Some(2),
        "stopTest" => Some(3),
        _ => None,
    });
}
fn response_error(scope: &mut v8::PinScope, message: &str) {
    let function = global_function(scope, "__flowError");
    let message = v8::String::new(scope, message).unwrap();
    let undef = v8::undefined(scope).into();
    if let Some(error) = function.call(scope, undef, &[message.into()]) {
        scope.throw_exception(error);
    }
}
pub(super) fn read_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else {
        return response_error(scope, "ResponseExpiredError: response scope ended");
    };
    let id = args.get(0).number_value(scope).unwrap_or(-1.0) as u64;
    let field = host::arg(scope, &args, 1);
    let key = host::arg(scope, &args, 2);
    let (payload, _root) = {
        let responses = ops.responses.borrow();
        let Some(entry) = responses.get(&id) else {
            return response_error(scope, "ResponseExpiredError: response scope ended");
        };
        // Root the receiver during allocations in this callback. A weak finalizer must
        // never race a borrow of the native payload it owns.
        let root = entry
            .handle
            .as_ref()
            .and_then(|handle| handle.to_global(scope));
        if root.is_none() {
            return response_error(scope, "ResponseExpiredError: response was collected");
        }
        (entry.payload.clone(), root)
    };
    let mut payload = payload.borrow_mut();
    let Some(response) = payload.as_mut() else {
        return response_error(scope, "ResponseExpiredError: response was collected");
    };
    match field.as_str() {
        "alive" => rv.set(v8::Boolean::new(scope, true).into()),
        "ok" => rv.set(v8::Boolean::new(scope, response.ok).into()),
        "latency" => rv.set(v8::Number::new(scope, response.latency).into()),
        "size" => rv.set(v8::Number::new(scope, response.size as f64).into()),
        "status" => rv.set(v8::Integer::new(scope, response.status.into()).into()),
        "duration" => rv.set(v8::Number::new(scope, response.duration).into()),
        "release" => {
            if let Some(body) = response.body.take() {
                ops.retained_bytes
                    .set(ops.retained_bytes.get().saturating_sub(body.len()));
                scope.adjust_amount_of_external_allocated_memory(-(body.len() as i64));
            }
        }
        "extract" => {
            if let Some(Some(value)) = response.extracted.get(&key) {
                if let Some(s) = v8::String::new(scope, value) {
                    rv.set(s.into())
                }
            }
        }
        "header" => {
            if let Some(value) = response.headers.get(&key).and_then(|v| v.to_str().ok()) {
                if let Some(s) = v8::String::new(scope, value) {
                    rv.set(s.into())
                }
            }
        }
        "text" => match &response.body {
            Some(body) => {
                if let Some(s) = v8::String::new(scope, &String::from_utf8_lossy(body)) {
                    rv.set(s.into())
                }
            }
            None => response_error(
                scope,
                "BodyUnavailableError: request response: keep before reading its body",
            ),
        },
        _ => host::throw(scope, "unknown response field"),
    }
}
pub(super) fn global_function<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    name: &str,
) -> v8::Local<'s, v8::Function> {
    let global = scope.get_current_context().global(scope);
    let key = v8::String::new(scope, name).unwrap();
    v8::Local::<v8::Function>::try_from(global.get(scope, key.into()).unwrap()).unwrap()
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
        let now=Instant::now();
        let deadline=now.checked_add(self.host.runtime.timeout);
        self.watch.start(deadline.unwrap_or(now));
        let result = {
            let this: *const Self = self;
            v8::scope!(let scope,&mut self.isolate);
            let context = v8::Local::new(scope, &self.context);
            let mut cs = v8::ContextScope::new(scope, context);
            v8::scope!(let scope,&mut cs);
            body(scope, unsafe { &*this })
        };
        let timeout = self.watch.end() || deadline.is_none();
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
    pub fn flow_start(
        &mut self,
        id: usize,
        phase: &str,
        callback: Option<&v8::Global<v8::Function>>,
        call: &Call<'_>,
        vu: &mut Option<v8::Global<v8::Object>>,
        ops: &FlowOps,
    ) -> Result<v8::Global<v8::Promise>, String> {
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
                    let undef = v8::undefined(tc).into();
                    let user = factory
                        .call(tc, undef, &[id.into()])
                        .and_then(|v| v8::Local::<v8::Object>::try_from(v).ok())
                        .ok_or("cannot create user")?;
                    *vu = Some(v8::Global::new(tc, user));
                    user
                }
            };
            *ops.vu.borrow_mut() = Some(v8::Global::new(tc, user));
            let start = global_function(tc, "__flowStart");
            let function = v8::Local::new(tc, &function);
            let iteration = v8::Number::new(tc, call.iteration as f64);
            let phase = v8::String::new(tc, phase).unwrap();
            let undef = v8::undefined(tc).into();
            match start.call(
                tc,
                undef,
                &[user.into(), function.into(), iteration.into(), phase.into()],
            ) {
                Some(v) => {
                    let promise = v8::Local::<v8::Promise>::try_from(v)
                        .map_err(|_| "flow must return a promise".to_owned())?;
                    promise.mark_as_handled();
                    tc.perform_microtask_checkpoint();
                    Ok(v8::Global::new(tc, promise))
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
    ) -> Result<v8::Global<v8::Object>, String> {
        static IDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let bytes = native.retained_size();
        let created = ops.responses_created.get() + 1;
        ops.responses_created.set(created);
        if created % 128 == 0 {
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
        let id = IDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let payload = Rc::new(RefCell::new(Some(native)));
        ops.responses.borrow_mut().insert(
            id,
            ResponseEntry {
                payload: payload.clone(),
                handle: None,
            },
        );
        self.isolate
            .adjust_amount_of_external_allocated_memory(bytes as i64);
        let ((result, scheduled), timeout) = self.flow_enter(call, ops, |scope, this| {
            v8::tc_scope!(let tc,scope);
            let factory = global_function(tc, "__flowResponse");
            let n = v8::Number::new(tc, id as f64);
            let undef = v8::undefined(tc).into();
            let user = ops.vu.borrow().as_ref().map(|v| v8::Local::new(tc, v));
            let user: v8::Local<v8::Value> = user.map(Into::into).unwrap_or(undef);
            let Some(response) = factory
                .call(tc, undef, &[n.into(), user])
                .and_then(|v| v8::Local::<v8::Object>::try_from(v).ok())
            else {
                return (Err(exception_text(tc, 1, Some(this.prelude))), false);
            };
            let retained = ops.retained_bytes.clone();
            let weak_payload = payload.clone();
            let weak = v8::Weak::with_finalizer(
                tc,
                response,
                Box::new(move |isolate| {
                    let native = weak_payload.borrow_mut().take();
                    if let Some(native) = native {
                        let bytes = native.retained_size();
                        retained.set(retained.get().saturating_sub(bytes));
                        isolate.adjust_amount_of_external_allocated_memory(-(bytes as i64));
                    }
                }),
            );
            ops.responses.borrow_mut().get_mut(&id).unwrap().handle = Some(weak);
            let mut scheduled = false;
            if let Some(callback) = after {
                let callback = v8::Local::new(tc, callback);
                let after = global_function(tc, "__flowAfter");
                let errors = v8::Array::new(tc, 0);
                this.host.after_scheduled.set(false);
                scheduled = match after.call(
                    tc,
                    undef,
                    &[callback.into(), response.into(), errors.into(), user],
                ) {
                    Some(_) => this.host.after_scheduled.get(),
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
            }
            (Ok(v8::Global::new(tc, response)), scheduled)
        });
        if scheduled || timeout {
            self.flow_poisoned = true;
            failures
                .push("after hook scheduled asynchronous work or timed out; worker stopped".into());
        }
        if let Some(response) = payload.borrow_mut().as_mut() {
            response.ok = failures.is_empty();
        }
        result
    }
    pub fn flow_resume(
        &mut self,
        resolver: v8::Global<v8::PromiseResolver>,
        value: Settle,
        call: &Call<'_>,
        ops: &FlowOps,
    ) {
        if self.flow_poisoned {
            return;
        }
        self.flow_enter(call, ops, |scope, _| {
            let resolver = v8::Local::new(scope, &resolver);
            settle_tracking(scope, ops, resolver.get_promise(scope), &value);
            match value {
                Settle::Reject(message) => {
                    let msg = v8::String::new(scope, &message).unwrap();
                    let factory = global_function(scope, "__flowError");
                    let undef = v8::undefined(scope).into();
                    let err = factory
                        .call(scope, undef, &[msg.into()])
                        .unwrap_or_else(|| v8::Exception::error(scope, msg));
                    resolver.reject(scope, err);
                }
                other => {
                    let value = match other {
                        Settle::Response(v) => v8::Local::new(scope, &v).into(),
                        Settle::Text(s) => v8::String::new(scope, &s).unwrap().into(),
                        _ => v8::undefined(scope).into(),
                    };
                    resolver.resolve(scope, value);
                }
            }
            scope.perform_microtask_checkpoint();
        });
    }
    pub fn flow_state(&mut self, promise: &v8::Global<v8::Promise>) -> FlowState {
        if self.flow_poisoned {
            return FlowState::Failed("flow worker cannot safely resume after invalid asynchronous hook or execution timeout".into());
        }
        v8::scope!(let scope,&mut self.isolate);
        let context = v8::Local::new(scope, &self.context);
        let mut cs = v8::ContextScope::new(scope, context);
        v8::scope!(let scope,&mut cs);
        let promise = v8::Local::new(scope, promise);
        let unhandled = global_function(scope, "__flowUnhandled");
        let receiver = v8::undefined(scope).into();
        let owner = host::promise_owner(scope, promise);
        if let Some(error) = unhandled.call(scope, receiver, &[promise.into(), owner]) {
            if !error.is_undefined() {
                return FlowState::Failed(error.to_rust_string_lossy(scope));
            }
        }
        match promise.state() {
            v8::PromiseState::Pending => FlowState::Pending,
            v8::PromiseState::Fulfilled => FlowState::Done,
            v8::PromiseState::Rejected => {
                promise.mark_as_handled();
                FlowState::Failed(promise.result(scope).to_rust_string_lossy(scope))
            }
        }
    }
    pub fn flow_close(&mut self, vu: &v8::Global<v8::Object>, call: &Call<'_>, ops: &FlowOps) {
        if !self.flow_poisoned {
            self.flow_enter(call, ops, |scope, _| {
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
                self.isolate
                    .adjust_amount_of_external_allocated_memory(-(bytes as i64));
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

pub(super) struct CsvData {
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    cursors: HashMap<String, usize>,
}
pub(super) fn csv_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let path = host::arg(scope, &args, 0);
    let options = host::arg(scope, &args, 1);
    let host = host::host(scope);
    let call = host.call.get();
    if call.is_null() {
        return host::throw(scope, "CSV requires an active flow");
    }
    let call = unsafe { &*call };
    let mut value: serde_json::Value = match serde_json::from_str(&options) {
        Ok(v) => v,
        Err(e) => return host::throw(scope, &e.to_string()),
    };
    value["file"] = serde_json::Value::String(path.clone());
    let spec: bt_plan::model::Csv = match serde_json::from_value(value) {
        Ok(v) => v,
        Err(e) => return host::throw(scope, &e.to_string()),
    };
    let key = format!("{path}:{options}");
    let runtime = host.runtime.clone();
    let mut sources = runtime.flow_csv.lock().unwrap();
    if !sources.contains_key(&key) {
        let loaded = (|| -> Result<CsvData, String> {
            let bytes = bt_plan::archive::read(&runtime.path(&path)).map_err(|e| e.to_string())?;
            let delimiter = spec.delimiter.as_deref().unwrap_or(",");
            if delimiter.len() != 1 {
                return Err("CSV delimiter must be one byte".into());
            }
            let has_headers = spec.header.unwrap_or(spec.variables.is_empty());
            let mut reader = csv::ReaderBuilder::new()
                .delimiter(delimiter.as_bytes()[0])
                .has_headers(has_headers)
                .quoting(spec.quoted.unwrap_or(true))
                .from_reader(bytes.as_slice());
            let headers = if spec.variables.is_empty() {
                reader
                    .headers()
                    .map_err(|e| e.to_string())?
                    .iter()
                    .map(str::to_owned)
                    .collect()
            } else {
                spec.variables.clone()
            };
            let mut rows = reader
                .records()
                .map(|r| r.map(|r| r.iter().map(str::to_owned).collect()))
                .collect::<Result<Vec<Vec<String>>, _>>()
                .map_err(|e| e.to_string())?;
            if spec.order == Some(bt_plan::model::CsvOrder::Random) {
                fastrand::Rng::with_seed(spec.seed.unwrap_or(0)).shuffle(&mut rows);
            }
            if rows.is_empty() {
                return Err("CSV has no data rows".into());
            }
            Ok(CsvData {
                headers,
                rows,
                cursors: HashMap::new(),
            })
        })();
        match loaded {
            Ok(data) => {
                sources.insert(key.clone(), data);
            }
            Err(e) => return host::throw(scope, &e),
        }
    }
    let data = sources.get_mut(&key).unwrap();
    let cursor_key = match spec.sharing.unwrap_or(bt_plan::model::CsvSharing::Shared) {
        bt_plan::model::CsvSharing::Shared => String::new(),
        bt_plan::model::CsvSharing::PerUser => format!("user:{}", call.user),
        bt_plan::model::CsvSharing::Workload => {
            call.state.map(|s| s.workload.clone()).unwrap_or_default()
        }
    };
    let cursor = data.cursors.entry(cursor_key).or_default();
    if *cursor >= data.rows.len() {
        match spec.on_end.unwrap_or(bt_plan::model::CsvEnd::Recycle) {
            bt_plan::model::CsvEnd::Recycle => *cursor = 0,
            other => {
                host.stop
                    .set(Some(if other == bt_plan::model::CsvEnd::StopTest {
                        Stop::Test
                    } else {
                        Stop::User
                    }));
                return host::throw(scope, "CSV exhausted");
            }
        }
    }
    let row = &data.rows[*cursor];
    *cursor += 1;
    let object: serde_json::Map<String, serde_json::Value> = data
        .headers
        .iter()
        .zip(row)
        .map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone())))
        .collect();
    if let Some(s) = v8::String::new(scope, &serde_json::Value::Object(object).to_string()) {
        rv.set(s.into())
    }
}


#[cfg(test)]
mod sleep_tests {
    use super::*;
    #[test]
    fn shaped_sleep_uses_the_native_seeded_distributions() {
        for (source,native) in [
            (r#"{"random":{"min":"1ms","max":"30ms"}}"#,crate::program::Delay::Random(Duration::from_millis(1),Duration::from_millis(30))),
            (r#"{"gaussian":{"min":"1ms","max":"30ms"}}"#,crate::program::Delay::Gaussian(Duration::from_millis(1),Duration::from_millis(30))),
        ] {
            let decoded=decode_sleep(source).unwrap();
            let mut actual=fastrand::Rng::with_seed(8675309);
            let mut expected=fastrand::Rng::with_seed(8675309);
            for _ in 0..256 {assert_eq!(decoded.pick(&mut actual),native.pick(&mut expected));}
        }
    }
    #[test]
    fn compound_sleep_strings_use_native_duration_parsing() {
        let delay=decode_sleep(r#""1m30s""#).unwrap();
        assert_eq!(delay.pick(&mut fastrand::Rng::with_seed(1)),Duration::from_secs(90));
    }
    #[test]
    fn malformed_sleep_ranges_fail_before_queueing() {
        for source in [r#"{"random":{"min":"2s","max":"1s"}}"#,r#"{"gaussian":{"min":"2s","max":"1s"}}"#,r#"{"random":{"min":"1s","max":"2s","extra":1}}"#,r#""10000000000000000000s""#,"123"] {
            assert!(decode_sleep(source).is_err(),"accepted {source}");
        }
    }
}

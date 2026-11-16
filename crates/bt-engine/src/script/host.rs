//! The native side of the objects in `prelude.js`: what touches the user, the request, the
//! response, the sample, cookies and the run.

use super::*;
use bytes::Bytes;
use http::{HeaderName, HeaderValue, Method};
use std::cell::Cell;

pub(super) struct Host {
    pub(super) call: Cell<*const Call<'static>>,
    /// PROTOTYPE: the ops queue of the flow whose JavaScript is running.
    pub(super) flow: Cell<*const super::flow::FlowOps>,
    /// Set by `fail(message)`.
    pub(super) failure: RefCell<Option<String>>,
    /// Set by `stop.*()`; the script is terminated right after.
    pub(super) stop: Cell<Option<Stop>>,
    pub(super) runtime: Arc<Runtime>,
    /// Whether this engine queued appends that may not be written yet.
    pub(super) appended: Cell<bool>,
    pub(super) after_scheduled: Cell<bool>,
}

pub(super) fn host(scope: &v8::PinScope) -> Rc<Host> {
    scope.get_slot::<Rc<Host>>().expect("host").clone()
}

fn promise_owner_key<'s>(scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Private> {
    let name = v8::String::new(scope, "breaktest.flow.promiseOwner").unwrap();
    v8::Private::for_api(scope, Some(name))
}

pub(super) fn promise_owner<'s>(scope: &mut v8::PinScope<'s, '_>, promise: v8::Local<v8::Promise>) -> v8::Local<'s, v8::Value> {
    let key = promise_owner_key(scope);
    promise.get_private(scope, key).unwrap_or_else(|| v8::undefined(scope).into())
}

/// CPED propagates context; this native init bookkeeping retains original rejection
/// ownership and strict after detection. No JS hook runs for promise events. A native
/// hook remains installed, so hook-free await optimizations are not claimed.
pub(super) extern "C" fn promise_initialized(kind: v8::PromiseHookType, promise: v8::Local<v8::Promise>, parent: v8::Local<v8::Value>) {
    if kind != v8::PromiseHookType::Init { return; }
    v8::callback_scope!(unsafe scope, promise);
    let mut owner = scope.get_continuation_preserved_embedder_data();
    if owner.is_null_or_undefined() {
        if let Ok(parent) = v8::Local::<v8::Promise>::try_from(parent) { owner = promise_owner(scope, parent); }
    }
    if let Ok(context) = v8::Local::<v8::Object>::try_from(owner) {
        let key = promise_owner_key(scope);
        promise.set_private(scope, key, owner);
        let hook = v8::String::new(scope, "hook").unwrap();
        if context.get(scope, hook.into()).is_some_and(|v| v.is_true()) { host(scope).after_scheduled.set(true); }
    }
}

/// V8 reports rejection changes synchronously; JS records the promise's captured
/// owner, not whichever user's native operation happened to enter the isolate.
pub(super) extern "C" fn promise_rejected(message: v8::PromiseRejectMessage) {
    let unhandled = match message.get_event() {
        v8::PromiseRejectEvent::PromiseRejectWithNoHandler => true,
        v8::PromiseRejectEvent::PromiseHandlerAddedAfterReject => false,
        _ => return,
    };
    v8::callback_scope!(unsafe scope, &message);
    v8::tc_scope!(let scope, scope);
    let global = scope.get_current_context().global(scope);
    let key = v8::String::new(scope, "__flowRejection").unwrap();
    let Some(callback) = global.get(scope, key.into())
        .and_then(|v| v8::Local::<v8::Function>::try_from(v).ok()) else { return };
    let reason = message.get_value().unwrap_or_else(|| v8::undefined(scope).into());
    let flag = v8::Boolean::new(scope, unhandled);
    let receiver = v8::undefined(scope).into();
    let owner = promise_owner(scope, message.get_promise());
    callback.call(scope, receiver, &[message.get_promise().into(), reason, flag.into(), owner]);
}

/// The call in progress. Only valid inside `Engine::evaluate`, which is the only place
/// scripts run.
pub(super) fn call<'a>(host: &'a Host) -> &'a Call<'a> {
    let pointer = host.call.get();
    assert!(!pointer.is_null(), "a script ran outside a call");
    // SAFETY: `Engine::evaluate` sets the pointer to a `Call` that outlives the script
    // execution and clears it before returning; everything runs on one thread.
    unsafe { &*(pointer as *const Call<'a>) }
}

pub(super) fn arg(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, index: i32) -> String {
    args.get(index).to_rust_string_lossy(scope)
}

pub(super) fn optional_arg(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, index: i32) -> Option<String> {
    let value = args.get(index);
    if value.is_null_or_undefined() { None } else { Some(value.to_rust_string_lossy(scope)) }
}

pub(super) fn op(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments) -> i32 {
    args.get(0).int32_value(scope).unwrap_or(-1)
}

pub(super) fn throw(scope: &mut v8::PinScope, message: &str) {
    let message = v8::String::new(scope, message).unwrap();
    let error = v8::Exception::error(scope, message);
    scope.throw_exception(error);
}

pub(super) fn throw_type(scope: &mut v8::PinScope, message: &str) {
    let message = v8::String::new(scope, message).unwrap();
    let error = v8::Exception::type_error(scope, message);
    scope.throw_exception(error);
}

pub(super) fn set_text(scope: &mut v8::PinScope, rv: &mut v8::ReturnValue, text: &str) {
    match v8::String::new(scope, text) {
        Some(value) => rv.set(value.into()),
        None => throw(scope, "the text is too large for a script"),
    }
}

pub(super) fn set_number(scope: &mut v8::PinScope, rv: &mut v8::ReturnValue, value: f64) {
    rv.set(v8::Number::new(scope, value).into());
}

pub(super) fn millis(duration: std::time::Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// Bytes from a string (UTF-8), an ArrayBuffer or a typed array / DataView.
pub(super) fn bytes_arg(scope: &mut v8::PinScope, value: v8::Local<v8::Value>) -> Vec<u8> {
    if let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(value) {
        let mut out = vec![0; view.byte_length()];
        view.copy_contents(&mut out);
        return out;
    }
    if let Ok(buffer) = v8::Local::<v8::ArrayBuffer>::try_from(value) {
        let length = buffer.byte_length();
        return match buffer.data() {
            // SAFETY: the buffer is alive for this call and holds `length` bytes.
            Some(data) if length > 0 => unsafe { std::slice::from_raw_parts(data.as_ptr() as *const u8, length) }.to_vec(),
            _ => Vec::new(),
        };
    }
    value.to_rust_string_lossy(scope).into_bytes()
}

/// A Uint8Array holding `bytes`.
pub(super) fn bytes_value<'s>(scope: &mut v8::PinScope<'s, '_>, bytes: Vec<u8>) -> v8::Local<'s, v8::Value> {
    let length = bytes.len();
    let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
    let buffer = v8::ArrayBuffer::with_backing_store(scope, &store);
    v8::Uint8Array::new(scope, buffer, 0, length).expect("typed array").into()
}

pub(super) fn text_array<'s>(scope: &mut v8::PinScope<'s, '_>, items: &[&str]) -> v8::Local<'s, v8::Value> {
    let elements: Vec<v8::Local<v8::Value>> = items.iter().map(|item| v8::String::new(scope, item).unwrap().into()).collect();
    v8::Array::new_with_elements(scope, &elements).into()
}

pub(super) fn secret_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let host = host(scope);
    if host.call.get().is_null() { throw(scope, "secret bindings are available only during execution"); return; }
    let name = arg(scope, &args, 0);
    if name.is_empty() || !name.bytes().enumerate().all(|(i,b)| b.is_ascii_alphabetic() || b == b'_' || (i > 0 && b.is_ascii_digit())) {
        throw_type(scope, "invalid secret binding name"); return;
    }
    let key = format!("__bt_secret_{name}");
    match call(&host).params.and_then(|params| params.get(&key)) {
        Some(value) => set_text(scope, &mut rv, value),
        None => throw(scope, &format!("missing runtime secret binding: {name}")),
    }
}

pub(super) fn get_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let host = host(scope);
    let call = call(&host);
    let name = arg(scope, &args, 0);
    let value = match call.slots.get(&name) {
        Some(slot) => call.vars.borrow()[*slot].clone(),
        None => call.extra.borrow().get(&name).cloned(),
    };
    if let Some(value) = value {
        set_text(scope, &mut rv, &value);
    }
}

pub(super) fn put_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue) {
    let host = host(scope);
    let call = call(&host);
    let name = arg(scope, &args, 0);
    let value = if args.get(1).is_undefined() { None } else { Some(arg(scope, &args, 1)) };
    match (call.slots.get(&name), value) {
        (Some(slot), value) => call.vars.borrow_mut()[*slot] = value,
        (None, Some(value)) => {
            call.extra.borrow_mut().insert(name, value);
        }
        (None, None) => {
            call.extra.borrow_mut().remove(&name);
        }
    }
}

pub(super) fn log_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue) {
    let host = host(scope);
    let level = args.get(0).int32_value(scope).unwrap_or(1);
    if level >= 2 || call(&host).verbose {
        let label = ["debug", "info", "warn", "error"][level.clamp(0, 3) as usize];
        eprintln!("       [{label}] {}", arg(scope, &args, 1));
    }
}

pub(super) fn fail_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue) {
    let host = host(scope);
    let message = arg(scope, &args, 0);
    *host.failure.borrow_mut() = Some(message.clone());
    throw(scope, &message);
}

pub(super) fn vu_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let host = host(scope);
    let call = call(&host);
    match op(scope, &args) {
        0 => set_number(scope, &mut rv, call.user as f64),
        1 => set_number(scope, &mut rv, call.iteration as f64),
        2 => set_text(scope, &mut rv, call.state.map_or("", |s| s.workload.as_str())),
        _ => {
            let started = call.state.map_or(std::time::SystemTime::now(), |s| s.started_at);
            let since = started.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
            set_number(scope, &mut rv, since.as_millis() as f64);
        }
    }
}

pub(super) fn res_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let host = host(scope);
    let call = call(&host);
    let Some(response) = call.response else {
        return throw(scope, "`response` is only available in an `after` script");
    };
    match op(scope, &args) {
        0 => rv.set(v8::Integer::new(scope, response.status as i32).into()),
        1 => set_text(scope, &mut rv, &String::from_utf8_lossy(&response.body)),
        2 => {
            let name = arg(scope, &args, 1);
            if let Some(value) = response.headers.get(name.as_str()).and_then(|v| v.to_str().ok()) {
                set_text(scope, &mut rv, value);
            }
        }
        3 => {
            let selector_text = arg(scope, &args, 1);
            let selector = match scraper::Selector::parse(&selector_text) {
                Ok(selector) => selector,
                Err(error) => return throw(scope, &format!("invalid CSS selector: {error}")),
            };
            let html = if args.get(2).is_undefined() { String::from_utf8_lossy(&response.body).into_owned() } else { arg(scope, &args, 2) };
            let document = scraper::Html::parse_fragment(&html);
            let matches: Vec<_> = document.select(&selector).map(|element| serde_json::json!({
                "text": element.text().collect::<String>(), "html": element.inner_html(),
            })).collect();
            set_text(scope, &mut rv, &serde_json::to_string(&matches).unwrap());
        }
        4 => {
            let pairs: Vec<v8::Local<v8::Value>> = response.headers.iter().map(|(name, value)| {
                let value = String::from_utf8_lossy(value.as_bytes());
                text_array(scope, &[name.as_str(), &value])
            }).collect();
            rv.set(v8::Array::new_with_elements(scope, &pairs).into());
        }
        5 => set_number(scope, &mut rv, millis(response.elapsed)),
        6 => set_number(scope, &mut rv, millis(response.latency)),
        7 => set_number(scope, &mut rv, response.received as f64),
        op @ 8..=11 => {
            let Some(result) = call.result else { return throw(scope, "`response.ok` and `response.message` are only available in an `after` script") };
            match op {
                8 => rv.set(v8::Boolean::new(scope, result.borrow().ok).into()),
                9 => {
                    let ok = args.get(1).boolean_value(scope);
                    let mut result = result.borrow_mut();
                    result.ok = ok;
                    result.ok_set = true;
                }
                10 => {
                    let message = result.borrow().message.clone().unwrap_or_default();
                    set_text(scope, &mut rv, &message);
                }
                _ => result.borrow_mut().message = Some(arg(scope, &args, 1)),
            }
        }
        _ => {}
    }
}

pub(super) fn result_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let host = host(scope);
    let Some(result) = call(&host).result.filter(|_| call(&host).response.is_none()) else {
        return throw(scope, "`result` is only available in a `sample` step");
    };
    match op(scope, &args) {
        0 => {
            let name = result.borrow().name.clone();
            set_text(scope, &mut rv, &name);
        }
        1 => result.borrow_mut().name = arg(scope, &args, 1),
        2 => rv.set(v8::Boolean::new(scope, result.borrow().ok).into()),
        3 => {
            let ok = args.get(1).boolean_value(scope);
            let mut result = result.borrow_mut();
            result.ok = ok;
            result.ok_set = true;
        }
        4 => {
            let status = result.borrow().status();
            rv.set(v8::Integer::new(scope, status as i32).into());
        }
        5 => match args.get(1).number_value(scope) {
            Some(status) if (100.0..=999.0).contains(&status) && status.fract() == 0.0 => result.borrow_mut().status = Some(status as u16),
            _ => throw(scope, "`result.status` is an HTTP-like status from 100 to 999"),
        },
        6 => {
            let message = result.borrow().message.clone().unwrap_or_default();
            set_text(scope, &mut rv, &message);
        }
        7 => result.borrow_mut().message = Some(arg(scope, &args, 1)),
        8 => {
            let body = result.borrow().body.clone().unwrap_or_default();
            set_text(scope, &mut rv, &body);
        }
        9 => result.borrow_mut().body = Some(arg(scope, &args, 1)),
        10 => result.borrow_mut().started = Some(std::time::Instant::now()),
        11 => result.borrow_mut().ended = Some(std::time::Instant::now()),
        _ => result.borrow_mut().ignored = true,
    }
}

pub(super) fn req_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let host = host(scope);
    let Some(request) = call(&host).request else {
        return throw(scope, "`request` is only available in a `before` script");
    };
    let op = op(scope, &args);
    let first = if args.length() > 1 { arg(scope, &args, 1) } else { String::new() };
    let mut request = request.borrow_mut();
    match op {
        0 => set_text(scope, &mut rv, request.method.as_str()),
        1 => match Method::from_bytes(first.as_bytes()) {
            Ok(method) => request.method = method,
            Err(_) => throw(scope, &format!("`{first}` is not an HTTP method")),
        },
        2 => set_text(scope, &mut rv, request.url.as_str()),
        3 => match url::Url::parse(&first) {
            Ok(url) => request.url = url,
            Err(e) => throw(scope, &format!("`{first}` is not a valid URL: {e}")),
        },
        4 => set_text(scope, &mut rv, &String::from_utf8_lossy(&request.body)),
        5 => request.body = Bytes::from(first),
        6 => {
            let found = request.headers.iter().find(|(name, _)| name.as_str().eq_ignore_ascii_case(&first)).and_then(|(_, v)| v.to_str().ok().map(str::to_owned));
            if let Some(value) = found {
                set_text(scope, &mut rv, &value);
            }
        }
        7 => {
            let value = arg(scope, &args, 2);
            match (HeaderName::from_bytes(first.as_bytes()), HeaderValue::from_str(&value)) {
                (Ok(name), Ok(value)) => {
                    request.headers.retain(|(existing, _)| existing != name);
                    std::sync::Arc::make_mut(request.header_names.get_or_insert_with(Default::default)).insert(name.clone(), first.clone());
                    request.headers.push((name, value));
                }
                _ => throw(scope, &format!("header `{first}` cannot be set to that value")),
            }
        }
        _ => request.headers.retain(|(name, _)| !name.as_str().eq_ignore_ascii_case(&first)),
    }
}

pub(super) fn stop_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue) {
    let host = host(scope);
    let stop = match op(scope, &args) {
        0 => Stop::Iteration,
        1 => Stop::User,
        _ => Stop::Test,
    };
    host.stop.set(Some(stop));
    // Not an exception: `try { stop.user() } catch {}` must not keep the user going.
    scope.terminate_execution();
}

pub(super) fn shared_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let host = host(scope);
    let name = arg(scope, &args, 1);
    if op(scope, &args) == 0 {
        let value = host.runtime.shared.lock().unwrap().get(&name).cloned();
        if let Some(value) = value {
            set_text(scope, &mut rv, &value);
        }
    } else {
        let value = optional_arg(scope, &args, 2);
        let mut shared = host.runtime.shared.lock().unwrap();
        match value {
            Some(value) => shared.insert(name, value),
            None => shared.remove(&name),
        };
    }
}

pub(super) fn cookie_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let host = host(scope);
    let Some(client) = call(&host).client else {
        return throw(scope, "`cookies` is not available here");
    };
    match op(scope, &args) {
        0 => {
            let name = arg(scope, &args, 1);
            let url = match optional_arg(scope, &args, 2).map(|u| url::Url::parse(&u).map_err(|e| (u, e))).transpose() {
                Ok(url) => url,
                Err((u, e)) => return throw(scope, &format!("`{u}` is not a valid URL: {e}")),
            };
            if let Some(value) = client.script_cookie(&name, url.as_ref()) {
                set_text(scope, &mut rv, &value);
            }
        }
        1 => {
            let name = arg(scope, &args, 1);
            let value = arg(scope, &args, 2);
            let Some(domain) = optional_arg(scope, &args, 3) else { return throw(scope, "cookies.set needs a `domain`, for example \"example.com\"") };
            let path = optional_arg(scope, &args, 4).unwrap_or_else(|| "/".into());
            let secure = args.get(5).boolean_value(scope);
            if name.is_empty() || name.contains(['=', ';', ' ']) {
                return throw(scope, &format!("`{name}` is not a cookie name"));
            }
            client.script_set_cookie(name, value, domain, path, secure);
        }
        _ => client.script_clear_cookies(),
    }
}

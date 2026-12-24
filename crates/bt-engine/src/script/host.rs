//! The native side of the objects in `prelude.js`: what touches the user, cookies and the
//! run.

use super::*;
use std::cell::Cell;

pub(super) struct Host {
    pub(super) call: Cell<*const Call<'static>>,
    /// PROTOTYPE: the ops queue of the flow whose JavaScript is running.
    pub(super) flow: Cell<*const super::flow::FlowOps>,
    /// Set by `vu.stop()` (and by a flow mistake that ends the test); taken after each entry
    /// into V8.
    pub(super) stop: Cell<Option<Stop>>,
    pub(super) runtime: Arc<Runtime>,
    /// Whether this engine queued appends that may not be written yet.
    pub(super) appended: Cell<bool>,
    pub(super) after_scheduled: Cell<bool>,
    /// A promise was rejected in this engine: only then are rejections looked for.
    pub(super) rejections: Cell<bool>,
    /// The prelude's functions the engine calls, found by name once.
    pub(super) functions:
        RefCell<std::collections::HashMap<&'static str, v8::Global<v8::Function>>>,
}

pub(super) fn host(scope: &v8::PinScope) -> Rc<Host> {
    scope.get_slot::<Rc<Host>>().expect("host").clone()
}

/// Set for the time an `after` function runs: a promise made there is asynchronous work,
/// which `after` may not start. No promise hook is installed at any other time, so awaits
/// keep V8's fast path.
pub(super) fn after_promise_callback(
    scope: &mut v8::PinScope,
    _: v8::FunctionCallbackArguments,
    _: v8::ReturnValue,
) {
    host(scope).after_scheduled.set(true);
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
    let Some(callback) = global
        .get(scope, key.into())
        .and_then(|v| v8::Local::<v8::Function>::try_from(v).ok())
    else {
        return;
    };
    let reason = message
        .get_value()
        .unwrap_or_else(|| v8::undefined(scope).into());
    let flag = v8::Boolean::new(scope, unhandled);
    let receiver = v8::undefined(scope).into();
    // The owner is the flow whose code is running: its context follows its continuations.
    // A rejection made by the engine itself has no context; it belongs to the user whose
    // operation is being settled.
    host(scope).rejections.set(true);
    let owner = scope.get_continuation_preserved_embedder_data();
    let user = super::flow::current_user(scope);
    callback.call(
        scope,
        receiver,
        &[
            message.get_promise().into(),
            reason,
            flag.into(),
            owner,
            user,
        ],
    );
}

/// The call in progress. Only valid while the engine runs a flow's JavaScript.
pub(super) fn call<'a>(host: &'a Host) -> &'a Call<'a> {
    let pointer = host.call.get();
    assert!(!pointer.is_null(), "a script ran outside a call");
    // SAFETY: the engine sets the pointer to a `Call` that outlives the script execution and
    // clears it before returning; everything runs on one thread.
    unsafe { &*(pointer as *const Call<'a>) }
}

pub(super) fn arg(
    scope: &mut v8::PinScope,
    args: &v8::FunctionCallbackArguments,
    index: i32,
) -> String {
    args.get(index).to_rust_string_lossy(scope)
}

pub(super) fn optional_arg(
    scope: &mut v8::PinScope,
    args: &v8::FunctionCallbackArguments,
    index: i32,
) -> Option<String> {
    let value = args.get(index);
    if value.is_null_or_undefined() {
        None
    } else {
        Some(value.to_rust_string_lossy(scope))
    }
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
            Some(data) if length > 0 => {
                unsafe { std::slice::from_raw_parts(data.as_ptr() as *const u8, length) }.to_vec()
            }
            _ => Vec::new(),
        };
    }
    value.to_rust_string_lossy(scope).into_bytes()
}

/// A Uint8Array holding `bytes`.
pub(super) fn bytes_value<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    bytes: Vec<u8>,
) -> v8::Local<'s, v8::Value> {
    let length = bytes.len();
    let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
    let buffer = v8::ArrayBuffer::with_backing_store(scope, &store);
    v8::Uint8Array::new(scope, buffer, 0, length)
        .expect("typed array")
        .into()
}

pub(super) fn text_array<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    items: &[&str],
) -> v8::Local<'s, v8::Value> {
    let elements: Vec<v8::Local<v8::Value>> = items
        .iter()
        .map(|item| v8::String::new(scope, item).unwrap().into())
        .collect();
    v8::Array::new_with_elements(scope, &elements).into()
}

pub(super) fn secret_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let host = host(scope);
    if host.call.get().is_null() {
        throw(scope, "secret bindings are available only during execution");
        return;
    }
    let name = arg(scope, &args, 0);
    if name.is_empty()
        || !name
            .bytes()
            .enumerate()
            .all(|(i, b)| b.is_ascii_alphabetic() || b == b'_' || (i > 0 && b.is_ascii_digit()))
    {
        throw_type(scope, "invalid secret binding name");
        return;
    }
    let key = format!("__bt_secret_{name}");
    let call = call(&host);
    match call.params.and_then(|params| params.get(&key)) {
        Some(value) => {
            if call.verbose {
                // A validation shows it as an `inputs` event of the transaction that read it:
                // by name, and with its value only when asked to (Studio's export).
                let index = args.get(1).int32_value(scope).unwrap_or(-1);
                let mut event = serde_json::Map::new();
                event.insert("source".into(), "secret".into());
                event.insert("name".into(), name.as_str().into());
                if call.secret_inputs {
                    event.insert("value".into(), value.as_str().into());
                }
                super::flow::show_inputs(scope, index, event);
            }
            set_text(scope, &mut rv, value)
        }
        None => throw(scope, &format!("missing runtime secret binding: {name}")),
    }
}

pub(super) fn log_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let host = host(scope);
    let level = args.get(0).int32_value(scope).unwrap_or(1);
    let call = call(&host);
    let print = level >= 2 || call.verbose || (level == 1 && call.info_log);
    if print || (level == 1 && crate::run_log::active()) {
        let label = ["debug", "info", "warn", "error"][level.clamp(0, 3) as usize];
        let message = arg(scope, &args, 1);
        crate::run_log::record(format_args!("[{label}] {message}"));
        if print {
            bt_live::log(format_args!("[{label}] {message}"));
        }
    }
}

pub(super) fn fail_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let message = arg(scope, &args, 0);
    throw(scope, &message);
}

pub(super) fn vu_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let host = host(scope);
    let op = op(scope, &args);
    // The run's start, the same for every user: read once per engine (`FlowVu.testStartedAt`).
    if op == 4 {
        let ms = host
            .runtime
            .test_started_ms
            .load(std::sync::atomic::Ordering::Relaxed);
        let ms = if ms == 0 {
            super::epoch_ms(std::time::SystemTime::now())
        } else {
            ms as f64
        };
        return set_number(scope, &mut rv, ms);
    }
    let call = call(&host);
    match op {
        0 => set_number(scope, &mut rv, call.user as f64),
        1 => set_number(scope, &mut rv, call.iteration as f64),
        2 => set_text(
            scope,
            &mut rv,
            call.state.map_or("", |s| s.workload.as_str()),
        ),
        _ => {
            let started = call.state.map_or_else(
                || super::epoch_ms(std::time::SystemTime::now()),
                |s| s.started_at,
            );
            set_number(scope, &mut rv, started);
        }
    }
}

pub(super) fn shared_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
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

/// `vu.auth`: 0 registers credentials (url, username, password, mechanism, domain?), 1
/// forgets those of a URL prefix and says whether there were any, 2 forgets them all.
pub(super) fn auth_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let host = host(scope);
    let Some(client) = call(&host).client else {
        return throw(scope, "`vu.auth` is not available here");
    };
    match op(scope, &args) {
        0 => {
            let mechanism = match arg(scope, &args, 4).as_str() {
                "" | "basic" => bt_plan::model::AuthMechanism::Basic,
                "digest" => bt_plan::model::AuthMechanism::Digest,
                "ntlm" => bt_plan::model::AuthMechanism::Ntlm,
                other => {
                    return throw(
                        scope,
                        &format!("`{other}` is not an auth mechanism: give basic, digest or ntlm"),
                    );
                }
            };
            client.register_auth(crate::settings::Credentials {
                prefix: arg(scope, &args, 1),
                username: arg(scope, &args, 2),
                password: arg(scope, &args, 3),
                mechanism,
                domain: optional_arg(scope, &args, 5),
            });
        }
        1 => {
            let prefix = arg(scope, &args, 1);
            rv.set_bool(client.remove_auth(&prefix));
        }
        _ => client.clear_auth(),
    }
}

pub(super) fn cookie_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let host = host(scope);
    let Some(client) = call(&host).client else {
        return throw(scope, "`cookies` is not available here");
    };
    match op(scope, &args) {
        0 => {
            let name = arg(scope, &args, 1);
            let url = match optional_arg(scope, &args, 2)
                .map(|u| url::Url::parse(&u).map_err(|e| (u, e)))
                .transpose()
            {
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
            let Some(domain) = optional_arg(scope, &args, 3) else {
                return throw(
                    scope,
                    "cookies.set needs a `domain`, for example \"example.com\"",
                );
            };
            let path = optional_arg(scope, &args, 4).unwrap_or_else(|| "/".into());
            let secure = args.get(5).boolean_value(scope);
            if name.is_empty() || name.contains(['=', ';', ' ']) {
                return throw(scope, &format!("`{name}` is not a cookie name"));
            }
            client.script_set_cookie(name, value, domain, path, secure);
        }
        // `vu.cookiesToBrowser()` and `vu.cookiesFromBrowser()` (`browser.js`): the jar as
        // Playwright's cookies, and Playwright's cookies into the jar.
        3 => {
            let cookies = serde_json::Value::from(client.browser_cookies()).to_string();
            set_text(scope, &mut rv, &cookies);
        }
        4 => {
            let text = arg(scope, &args, 1);
            let cookies: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap_or_default();
            rv.set_int32(client.take_browser_cookies(&cookies) as i32);
        }
        5 => {
            let name = arg(scope, &args, 1);
            let Some(domain) = optional_arg(scope, &args, 2) else {
                return throw(
                    scope,
                    "cookies.delete needs a `domain`, for example \"example.com\"",
                );
            };
            let path = optional_arg(scope, &args, 3).unwrap_or_else(|| "/".into());
            client.script_delete_cookie(&name, &domain, &path);
        }
        _ => client.script_clear_cookies(),
    }
}

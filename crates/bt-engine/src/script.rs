//! JavaScript in plans, run on V8.
//!
//! Each worker thread has one engine with every script of the plan compiled once. All users
//! on the thread run the same compiled script; what belongs to a user (its variables, the
//! request being sent, the response received) is handed to the script for the length of one
//! call. Scripts run in strict mode and the host objects are frozen, so one user's script
//! cannot leave state behind for the next.

use crate::http::{Prepared, Response};
use bytes::Bytes;
use http::{HeaderName, HeaderValue, Method};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Once;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Statements: a `script` step or a `before` / `after` hook.
    Body,
    /// One expression whose truth decides an `if` or `while`.
    Condition,
    /// One expression whose value, as text, is used in a template: `${= ...}`.
    Value,
}

pub struct Source {
    /// File name or a short description, for error messages.
    pub name: String,
    pub code: String,
    pub kind: Kind,
}

/// What a script may touch during one call.
pub struct Call<'a> {
    pub vars: &'a RefCell<Vec<Option<String>>>,
    /// Variables scripts created under names the plan does not use.
    pub extra: &'a RefCell<HashMap<String, String>>,
    pub slots: &'a HashMap<String, usize>,
    pub request: Option<&'a RefCell<Prepared>>,
    pub response: Option<&'a Response>,
    pub user: u64,
    pub iteration: u64,
    /// Print `log.info` and `log.debug` too (validation runs).
    pub verbose: bool,
}

struct Host {
    call: Cell<*const Call<'static>>,
    /// Set by `fail(message)`.
    failure: RefCell<Option<String>>,
}

const PRELUDE: &str = r#"
"use strict";
const text = (v) => (typeof v === "string" ? v : String(v));
globalThis.vars = Object.freeze({
    get: (name) => __get(text(name)),
    put: (name, value) => __put(text(name), value === null || value === undefined ? undefined : text(value)),
    set: (name, value) => __put(text(name), value === null || value === undefined ? undefined : text(value)),
    has: (name) => __get(text(name)) !== undefined,
    remove: (name) => __put(text(name), undefined),
});
globalThis.log = Object.freeze({
    debug: (m) => __log(0, text(m)),
    info: (m) => __log(1, text(m)),
    warn: (m) => __log(2, text(m)),
    error: (m) => __log(3, text(m)),
});
globalThis.console = Object.freeze({ log: log.info, info: log.info, debug: log.debug, warn: log.warn, error: log.error });
globalThis.fail = (message) => __fail(text(message));
globalThis.vu = Object.freeze({
    get id() { return __vu(0); },
    get iteration() { return __vu(1); },
});
globalThis.response = Object.freeze({
    get status() { return __res(0); },
    get body() { return __res(1); },
    header: (name) => __res(2, text(name)),
    json: () => JSON.parse(__res(1)),
    select: (selector, html) => JSON.parse(__res(3, text(selector), html === undefined ? undefined : text(html))),
});
globalThis.request = Object.freeze({
    get method() { return __req(0); },
    set method(v) { __req(1, text(v)); },
    get url() { return __req(2); },
    set url(v) { __req(3, text(v)); },
    get body() { return __req(4); },
    set body(v) { __req(5, text(v)); },
    header: (name) => __req(6, text(name)),
    setHeader: (name, value) => __req(7, text(name), text(value)),
    removeHeader: (name) => __req(8, text(name)),
});
"#;

fn host(scope: &v8::PinScope) -> Rc<Host> {
    scope.get_slot::<Rc<Host>>().expect("host").clone()
}

/// The call in progress. Only valid inside `Engine::run`, which is the only place scripts run.
fn call<'a>(host: &'a Host) -> &'a Call<'a> {
    let pointer = host.call.get();
    assert!(!pointer.is_null(), "a script ran outside a call");
    // SAFETY: `Engine::run` sets the pointer to a `Call` that outlives the script execution
    // and clears it before returning; everything runs on one thread.
    unsafe { &*(pointer as *const Call<'a>) }
}

fn arg(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, index: i32) -> String {
    args.get(index).to_rust_string_lossy(scope)
}

fn throw(scope: &mut v8::PinScope, message: &str) {
    let message = v8::String::new(scope, message).unwrap();
    let error = v8::Exception::error(scope, message);
    scope.throw_exception(error);
}

fn set_text(scope: &mut v8::PinScope, rv: &mut v8::ReturnValue, text: &str) {
    let value = v8::String::new(scope, text).unwrap();
    rv.set(value.into());
}

fn get_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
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

fn put_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue) {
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

fn log_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue) {
    let host = host(scope);
    let level = args.get(0).int32_value(scope).unwrap_or(1);
    if level >= 2 || call(&host).verbose {
        let label = ["debug", "info", "warn", "error"][level.clamp(0, 3) as usize];
        eprintln!("       [{label}] {}", arg(scope, &args, 1));
    }
}

fn fail_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _rv: v8::ReturnValue) {
    let host = host(scope);
    let message = arg(scope, &args, 0);
    *host.failure.borrow_mut() = Some(message.clone());
    throw(scope, &message);
}

fn vu_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let host = host(scope);
    let call = call(&host);
    let value = if args.get(0).int32_value(scope) == Some(0) { call.user } else { call.iteration };
    rv.set(v8::Number::new(scope, value as f64).into());
}

fn res_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let host = host(scope);
    let Some(response) = call(&host).response else {
        return throw(scope, "`response` is only available in an `after` script");
    };
    match args.get(0).int32_value(scope).unwrap_or(-1) {
        0 => rv.set(v8::Integer::new(scope, response.status as i32).into()),
        1 => set_text(scope, &mut rv, &String::from_utf8_lossy(&response.body)),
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
        _ => {
            let name = arg(scope, &args, 1);
            if let Some(value) = response.headers.get(name.as_str()).and_then(|v| v.to_str().ok()) {
                set_text(scope, &mut rv, value);
            }
        }
    }
}

fn req_callback(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let host = host(scope);
    let Some(request) = call(&host).request else {
        return throw(scope, "`request` is only available in a `before` script");
    };
    let op = args.get(0).int32_value(scope).unwrap_or(-1);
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

/// One worker thread's JavaScript engine.
pub struct Engine {
    functions: Vec<v8::Global<v8::Function>>,
    names: Vec<String>,
    context: v8::Global<v8::Context>,
    host: Rc<Host>,
    isolate: v8::OwnedIsolate,
}

fn exception_text(tc: &mut v8::PinnedRef<'_, v8::TryCatch<'_, '_, v8::HandleScope<'_>>>, wrapper_lines: usize) -> String {
    let message = tc.exception().map(|e| e.to_rust_string_lossy(tc)).unwrap_or_else(|| "unknown error".into());
    match tc.message().and_then(|m| m.get_line_number(tc)) {
        Some(line) if line > wrapper_lines => format!("{message} (line {})", line - wrapper_lines),
        _ => message,
    }
}

impl Engine {
    /// Starts an engine and compiles every script. Fails on the first script that does not
    /// compile, naming it.
    pub fn new(sources: &[Source]) -> Result<Engine, String> {
        static PLATFORM: Once = Once::new();
        PLATFORM.call_once(|| {
            let platform = v8::new_default_platform(0, false).make_shared();
            v8::V8::initialize_platform(platform);
            v8::V8::initialize();
        });
        let mut isolate = v8::Isolate::new(v8::CreateParams::default());
        let host = Rc::new(Host { call: Cell::new(std::ptr::null()), failure: RefCell::new(None) });
        isolate.set_slot(host.clone());
        let (context, functions) = {
            v8::scope!(let scope, &mut isolate);
            let global = v8::ObjectTemplate::new(scope);
            // Each callback must be passed by name: V8 bindings need its concrete type.
            macro_rules! native {
                ($name:literal, $callback:ident) => {
                    let key = v8::String::new(scope, $name).unwrap();
                    global.set(key.into(), v8::FunctionTemplate::new(scope, $callback).into());
                };
            }
            native!("__get", get_callback);
            native!("__put", put_callback);
            native!("__log", log_callback);
            native!("__fail", fail_callback);
            native!("__vu", vu_callback);
            native!("__res", res_callback);
            native!("__req", req_callback);
            let context = v8::Context::new(scope, v8::ContextOptions { global_template: Some(global), ..Default::default() });
            let mut context_scope = v8::ContextScope::new(scope, context);
            v8::scope!(let scope, &mut context_scope);
            v8::tc_scope!(let tc, scope);
            let mut functions = Vec::with_capacity(sources.len());
            let prelude = Source { name: "built-in objects".into(), code: PRELUDE.into(), kind: Kind::Body };
            for (index, source) in std::iter::once(&prelude).chain(sources).enumerate() {
                let wrapped = match (index, source.kind) {
                    (0, _) => source.code.clone(),
                    (_, Kind::Body) => format!("(function () {{ \"use strict\";\n{}\n}})", source.code),
                    (_, Kind::Condition | Kind::Value) => format!("(function () {{ \"use strict\"; return (\n{}\n); }})", source.code),
                };
                let code = v8::String::new(tc, &wrapped).ok_or_else(|| format!("{}: the script is too large", source.name))?;
                let value = v8::Script::compile(tc, code, None).and_then(|script| script.run(tc));
                match value {
                    Some(value) if index > 0 => {
                        let function = v8::Local::<v8::Function>::try_from(value).map_err(|_| format!("{}: not a script", source.name))?;
                        functions.push(v8::Global::new(tc, function));
                    }
                    Some(_) => {}
                    None => return Err(format!("{}: {}", source.name, exception_text(tc, 1))),
                }
            }
            (v8::Global::new(tc, context), functions)
        };
        Ok(Engine { functions, names: sources.iter().map(|s| s.name.clone()).collect(), context, host, isolate })
    }

    /// Runs script `id` for one user. Returns the truth of the result (for conditions), or
    /// why the script failed.
    pub fn run(&mut self, id: usize, call: &Call<'_>) -> Result<bool, String> {
        self.evaluate(id, call, |scope, value| value.boolean_value(scope))
    }

    /// Runs expression `id` for one user and returns its value as text; `null` and
    /// `undefined` give an empty text.
    pub fn value(&mut self, id: usize, call: &Call<'_>) -> Result<String, String> {
        self.evaluate(id, call, |scope, value| if value.is_null_or_undefined() { String::new() } else { value.to_rust_string_lossy(scope) })
    }

    fn evaluate<T>(&mut self, id: usize, call: &Call<'_>, read: impl FnOnce(&mut v8::PinScope<'_, '_>, v8::Local<'_, v8::Value>) -> T) -> Result<T, String> {
        self.host.call.set(call as *const Call<'_> as *const Call<'static>);
        *self.host.failure.borrow_mut() = None;
        let result = {
            v8::scope!(let scope, &mut self.isolate);
            let context = v8::Local::new(scope, &self.context);
            let mut context_scope = v8::ContextScope::new(scope, context);
            v8::scope!(let scope, &mut context_scope);
            v8::tc_scope!(let tc, scope);
            let function = v8::Local::new(tc, &self.functions[id]);
            let receiver = v8::undefined(tc).into();
            match function.call(tc, receiver, &[]) {
                Some(value) => Ok(read(tc, value)),
                None => Err(exception_text(tc, 1)),
            }
        };
        self.host.call.set(std::ptr::null());
        result.map_err(|error| match self.host.failure.borrow_mut().take() {
            Some(message) => message,
            None => format!("script `{}` failed: {error}", self.names[id]),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine(scripts: &[(&str, Kind)]) -> Engine {
        let sources: Vec<Source> = scripts.iter().enumerate().map(|(i, (code, kind))| Source { name: format!("s{i}"), code: (*code).into(), kind: *kind }).collect();
        Engine::new(&sources).unwrap()
    }

    #[test]
    fn scripts_read_and_write_the_users_variables() {
        let mut engine = engine(&[
            ("const n = Number(vars.get('count') || 0) + 1; vars.put('count', n); vars.put('made_up', 'x' + vu.id);", Kind::Body),
            ("Number(vars.get('count')) >= 2", Kind::Condition),
            ("leak = 1", Kind::Body),
            ("fail('order ' + vars.get('count') + ' was refused')", Kind::Body),
            ("const x = null;\nx.y", Kind::Body),
        ]);
        let slots: HashMap<String, usize> = [("count".to_owned(), 0)].into();
        let users: Vec<(RefCell<Vec<Option<String>>>, RefCell<HashMap<String, String>>)> = (0..2).map(|_| (RefCell::new(vec![None]), RefCell::new(HashMap::new()))).collect();
        let call = |user: usize| Call { vars: &users[user].0, extra: &users[user].1, slots: &slots, request: None, response: None, user: user as u64 + 1, iteration: 0, verbose: false };

        engine.run(0, &call(0)).unwrap();
        engine.run(0, &call(0)).unwrap();
        engine.run(0, &call(1)).unwrap();
        // Each user has its own variables although the script is shared.
        assert_eq!(users[0].0.borrow()[0].as_deref(), Some("2"));
        assert_eq!(users[1].0.borrow()[0].as_deref(), Some("1"));
        assert_eq!(users[1].1.borrow().get("made_up").map(String::as_str), Some("x2"));
        assert!(engine.run(1, &call(0)).unwrap());
        assert!(!engine.run(1, &call(1)).unwrap());
        // Strict mode: a script cannot create a global that other users would see.
        assert!(engine.run(2, &call(0)).unwrap_err().contains("leak is not defined"));
        assert_eq!(engine.run(3, &call(0)).unwrap_err(), "order 2 was refused");
        let error = engine.run(4, &call(0)).unwrap_err();
        assert!(error.contains("s4") && error.contains("line 2"), "{error}");
    }

    #[test]
    fn purchased_ticket_translation_uses_nested_html_and_preserves_leading_zeroes() {
        let code = format!("{}\nvars.set('tickets', JSON.stringify(ticketNumbers));", include_str!("../../../tools/jmx-translations/purchased-tickets.js"));
        let mut engine = engine(&[(&code, Kind::Body), ("response.select('[')", Kind::Body)]);
        let vars = RefCell::new(vec![]);
        let extra = RefCell::new(HashMap::new());
        let slots = HashMap::new();
        let mut response = Response { elapsed: std::time::Duration::ZERO, stats: None,
            status: 200, headers: http::HeaderMap::new(),
            body: Bytes::from_static(br#"<ul>
              <li class="purchased-ticket-number-list__item"><span>Lotnummer:</span><div class="ticket-letters"><span>A</span> <span>B</span></div><div class="ticket-numbers"><span>0</span><strong>1234</strong></div></li>
              <li class="purchased-ticket-number-list__item"><div class="ticket-letters"> C&amp;D </div><div class="ticket-numbers"> 00999 </div></li>
              <li class="purchased-ticket-number-list__item"><div class="ticket-letters">XX</div></li>
            </ul>"#),
            latency: std::time::Duration::ZERO, connect: None, sent: 0, received: 0, http2: false, wire: None,
        };
        {
            let call = Call { vars: &vars, extra: &extra, slots: &slots, request: None, response: Some(&response), user: 1, iteration: 0, verbose: true };
            engine.run(0, &call).unwrap();
            assert_eq!(extra.borrow().get("tickets").unwrap(), r#"["AB01234","C&D00999"]"#);
            assert!(engine.run(1, &call).unwrap_err().contains("invalid CSS selector"));
        }
        response.body = Bytes::from_static(b"<html>No tickets</html>");
        let call = Call { vars: &vars, extra: &extra, slots: &slots, request: None, response: Some(&response), user: 1, iteration: 0, verbose: true };
        engine.run(0, &call).unwrap();
        assert_eq!(extra.borrow().get("tickets").unwrap(), "[]");
    }

    #[test]
    fn a_script_that_does_not_compile_is_named() {
        let error = Engine::new(&[Source { name: "scripts/bad.js".into(), code: "const = 1;".into(), kind: Kind::Body }]).err().unwrap();
        assert!(error.starts_with("scripts/bad.js: SyntaxError"), "{error}");
    }
}

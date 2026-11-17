//! JavaScript in plans, run on V8.
//!
//! Each worker thread has one engine with every script of the plan compiled once. All users
//! on the thread run the same compiled script; what belongs to a user (its variables, the
//! request being sent, the response received) is handed to the script for the length of one
//! call. Scripts run in strict mode and the host objects are frozen, so one user's script
//! cannot leave state behind for the next.

use crate::http::{Client, Prepared, Response};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Once};
use std::time::Instant;

mod flow;
mod host;
mod runtime;
mod web;

pub use flow::{Extracted, FlatHeaders, FlowOps, FlowState, Op, Resolver, Settle, NativeResponse};

pub use runtime::Runtime;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Statements: a `script` step or a `before` / `after` hook.
    Body,
    /// One expression whose truth decides an `if` or `while`.
    Condition,
    /// One expression whose value, as text, is used in a template: `${= ...}`.
    Value,
    /// PROTOTYPE: an async flow, `async function main(vu)` (marked `"use flow"`).
    Flow,
}

pub struct Source {
    /// File name or a short description, for error messages.
    pub name: String,
    pub code: String,
    pub kind: Kind,
}

/// Whether a script mentions `request` as a name. A `before` script that does not runs
/// before its request is filled in, so variables it sets reach that request. A mention in a
/// comment or string only costs that: the request is filled in before the script.
pub fn uses_request(code: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$';
    code.match_indices("request").any(|(at, _)| !code[..at].ends_with(word) && !code[at + 7..].starts_with(word))
}

/// What a script may touch during one call.
pub struct Call<'a> {
    /// Runtime bindings, never part of configuration evaluation or packed source.
    pub params: Option<&'a HashMap<String, String>>,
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
    /// The user's HTTP client, for `cookies`.
    pub client: Option<&'a Client>,
    /// The sample of a `sample` step (`result`), or the verdict on a response in an `after`
    /// script (`response.ok`, `response.message`).
    pub result: Option<&'a RefCell<Outcome>>,
    pub state: Option<&'a UserState>,
}

/// What a user keeps for its scripts; allocated only when the plan has a script.
pub struct UserState {
    /// The name of the workload the user belongs to; empty in setup and teardown.
    pub workload: String,
    pub started_at: std::time::SystemTime,
    /// Set by `stop.*()`, taken by the flow after the step.
    pub stop: Cell<Option<Stop>>,
}

impl UserState {
    pub fn new() -> UserState {
        UserState { workload: String::new(), started_at: std::time::SystemTime::now(), stop: Cell::new(None) }
    }
}

impl Default for UserState {
    fn default() -> Self {
        UserState::new()
    }
}

/// What `stop.*()` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Iteration,
    User,
    Test,
}

/// A sample or response verdict that a script can read and change.
#[derive(Debug, Default)]
pub struct Outcome {
    pub name: String,
    pub ok: bool,
    /// Whether a script set `ok`.
    pub ok_set: bool,
    pub status: Option<u16>,
    pub message: Option<String>,
    pub body: Option<String>,
    pub started: Option<Instant>,
    pub ended: Option<Instant>,
    pub ignored: bool,
}

impl Outcome {
    pub fn new(name: String, ok: bool) -> Outcome {
        Outcome { name, ok, ..Outcome::default() }
    }

    /// The status: as set, or 200 / 500 by `ok`.
    pub fn status(&self) -> u16 {
        self.status.unwrap_or(if self.ok { 200 } else { 500 })
    }
}

const PRELUDE: &str = include_str!("script/prelude.js");

/// One worker thread's JavaScript engine.
pub struct Engine {
    functions: Vec<v8::Global<v8::Function>>,
    names: Vec<String>,
    context: v8::Global<v8::Context>,
    host: Rc<host::Host>,
    watch: Arc<runtime::Watch>,
    /// V8's id of the built-in objects' script, to tell its stack frames from the author's.
    prelude: usize,
    isolate: v8::OwnedIsolate,
    flow_poisoned: bool,
}

/// The exception as text, with the line in the author's script. An error thrown inside a
/// built-in object (`prelude`) is placed at the author's line that called it.
fn exception_text(tc: &mut v8::PinnedRef<'_, v8::TryCatch<'_, '_, v8::HandleScope<'_>>>, wrapper_lines: usize, prelude: Option<usize>) -> String {
    let message = tc.exception().map(|e| e.to_rust_string_lossy(tc)).unwrap_or_else(|| "unknown error".into());
    let from_stack = prelude.and_then(|prelude| {
        let trace = tc.message()?.get_stack_trace(tc)?;
        (0..trace.get_frame_count()).filter_map(|i| trace.get_frame(tc, i)).find(|frame| frame.get_script_id() != prelude).map(|frame| frame.get_line_number())
    });
    match from_stack.or_else(|| tc.message().and_then(|m| m.get_line_number(tc))) {
        Some(line) if line > wrapper_lines => format!("{message} (line {})", line - wrapper_lines),
        _ => message,
    }
}

fn initialize_v8() {
    static PLATFORM: Once = Once::new();
    PLATFORM.call_once(|| {
        let platform = v8::new_default_platform(0, false).make_shared();
        v8::V8::initialize_platform(platform);
        v8::V8::initialize();
    });
}

/// Evaluate a bundled project in a capability-free context, under a five-second watchdog.
/// No flow, filesystem, network or Node host objects are installed here.
pub fn evaluate_project(source: &str) -> Result<String, String> {
    initialize_v8();
    let mut isolate = v8::Isolate::new(v8::CreateParams::default());
    let runtime = Runtime::new(".", std::time::Duration::from_secs(5));
    let watch = runtime.watch(isolate.thread_safe_handle());
    watch.start(Instant::now() + std::time::Duration::from_secs(5));
    let result = {
        v8::scope!(let scope, &mut isolate);
        let context = v8::Context::new(scope, Default::default());
        let mut context_scope = v8::ContextScope::new(scope, context);
        v8::scope!(let scope, &mut context_scope);
        v8::tc_scope!(let tc, scope);
        match v8::String::new(tc, source).and_then(|s| v8::Script::compile(tc, s, None)).and_then(|s| s.run(tc)) {
            Some(value) if value.is_string() => Ok(value.to_rust_string_lossy(tc)),
            Some(_) => Err("project evaluation must return serialized configuration".into()),
            None => Err(exception_text(tc, 0, None)),
        }
    };
    if watch.end() {
        isolate.cancel_terminate_execution();
        Err("project evaluation exceeded its 5s time limit".into())
    } else { result }
}

impl Engine {
    /// Starts an engine and compiles every script. Fails on the first script that does not
    /// compile, naming it. The first engine of a run leaves V8's compiled code in `runtime`;
    /// the engines after it start from that instead of compiling again.
    pub fn new(sources: &[Source], runtime: &Arc<Runtime>) -> Result<Engine, String> {
        if Instant::now().checked_add(runtime.timeout).is_none(){return Err("script timeout exceeds the platform deadline range".into());}
        initialize_v8();
        crate::exec::reset_flow_caches();
        let mut isolate = v8::Isolate::new(v8::CreateParams::default());
        isolate.set_capture_stack_trace_for_uncaught_exceptions(true, 8);
        if sources.iter().any(|s| s.kind == Kind::Flow) {
            isolate.set_microtasks_policy(v8::MicrotasksPolicy::Explicit);
            isolate.set_promise_reject_callback(host::promise_rejected);
        }
        let host = Rc::new(host::Host { call: Cell::new(std::ptr::null()), flow: Cell::new(std::ptr::null()), failure: RefCell::new(None), stop: Cell::new(None), runtime: runtime.clone(), appended: Cell::new(false), after_scheduled: Cell::new(false), rejections: Cell::new(false), functions: Default::default() });
        isolate.set_slot(host.clone());
        let watch = runtime.watch(isolate.thread_safe_handle());
        let cached = runtime.code.get();
        let mut made = Vec::new();
        let mut prelude_id = 0;
        let (context, functions) = {
            v8::scope!(let scope, &mut isolate);
            let global = v8::ObjectTemplate::new(scope);
            // Each callback must be passed by name: V8 bindings need its concrete type.
            macro_rules! native {
                ($name:literal, $callback:path) => {
                    let key = v8::String::new(scope, $name).unwrap();
                    global.set(key.into(), v8::FunctionTemplate::new(scope, |scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, rv: v8::ReturnValue| {
                        if scope.get_slot::<Rc<host::Host>>().expect("host").call.get().is_null() {
                            return host::throw(scope, "ScopeClosedError: native capabilities require an active execution scope; module initialization is capability-free");
                        }
                        $callback(scope, args, rv);
                    }).into());
                };
            }
            native!("__get", host::get_callback);
            native!("__secret", host::secret_callback);
            native!("__put", host::put_callback);
            native!("__log", host::log_callback);
            native!("__fail", host::fail_callback);
            native!("__vu", host::vu_callback);
            native!("__res", host::res_callback);
            native!("__req", host::req_callback);
            native!("__result", host::result_callback);
            native!("__stop", host::stop_callback);
            native!("__shared", host::shared_callback);
            native!("__cookie", host::cookie_callback);
            native!("__random", web::random_callback);
            native!("__digest", web::digest_callback);
            native!("__hmac", web::hmac_callback);
            native!("__base64", web::base64_callback);
            native!("__date", web::date_callback);
            native!("__text", web::text_callback);
            native!("__url", web::url_callback);
            native!("__xml", web::xml_callback);
            native!("__file", web::file_callback);
            native!("__background", flow::background_callback);
            native!("__backgroundControl", flow::background_control_callback);
            native!("__retryBegin", flow::retry_begin_callback);
            native!("__retryEnd", flow::retry_end_callback);
            native!("__flowPolicy", flow::policy_callback);
            native!("__flowDrain", flow::drain_callback);
            native!("__flowTrack", flow::track_callback);
            native!("__flowCsv", flow::csv_callback);
            native!("__flowRead", flow::read_callback);
            native!("__flowStop", flow::stop_callback);
            native!("__send", flow::send_callback);
            native!("__flowAfterPromise", host::after_promise_callback);
            native!("__sleep", flow::sleep_callback);
            native!("__txBegin", flow::tx_begin_callback);
            native!("__txEnd", flow::tx_end_callback);
            native!("__txWait", flow::tx_wait_callback);
            let context = v8::Context::new(scope, v8::ContextOptions { global_template: Some(global), ..Default::default() });
            let mut context_scope = v8::ContextScope::new(scope, context);
            v8::scope!(let scope, &mut context_scope);
            v8::tc_scope!(let tc, scope);
            // V8 propagates these values through await/then without JS before/after hooks.
            let extras = context.get_extras_binding_object(tc);
            for (public, builtin) in [("__flowContextGet", "getContinuationPreservedEmbedderData"), ("__flowContextSet", "setContinuationPreservedEmbedderData")] {
                let key = v8::String::new(tc, builtin).unwrap();
                let function = extras.get(tc, key.into()).ok_or("V8 context propagation is unavailable")?;
                let name = v8::String::new(tc, public).unwrap();
                context.global(tc).set(tc, name.into(), function);
            }
            if sources.iter().any(|source| source.kind == Kind::Flow) {
                // User finalizers schedule callbacks outside the owned VU lifecycle.
                // Native weak handles use V8 finalizers directly, not this JS constructor.
                let key = v8::String::new(tc, "FinalizationRegistry").unwrap();
                let value = v8::undefined(tc);
                context.global(tc).define_own_property(tc, key.into(), value.into(), v8::PropertyAttribute::READ_ONLY | v8::PropertyAttribute::DONT_DELETE);
            }
            let mut functions = Vec::with_capacity(sources.len());
            let prelude = Source { name: "built-in objects".into(), code: PRELUDE.into(), kind: Kind::Body };
            for (index, source) in std::iter::once(&prelude).chain(sources).enumerate() {
                let wrapped = match (index, source.kind) {
                    (0, _) => source.code.clone(),
                    (_, Kind::Body) => format!("(function () {{ \"use strict\";\n{}\n}})", source.code),
                    (_, Kind::Flow) => format!("(function () {{ \"use strict\";\n{}\n;return main; }})()", source.code),
                    (_, Kind::Condition | Kind::Value) => format!("(function () {{ \"use strict\"; return (\n{}\n); }})", source.code),
                };
                let code = v8::String::new(tc, &wrapped).ok_or_else(|| format!("{}: the script is too large", source.name))?;
                let cache = cached.and_then(|code| code.get(index)).and_then(Option::as_deref);
                let initializing_flow = source.kind == Kind::Flow;
                let module_helpers=initializing_flow.then(||(flow::global_function(tc,"__flowModuleStart"),flow::global_function(tc,"__flowModuleEnd")));
                if initializing_flow {
                    let deadline=Instant::now().checked_add(runtime.timeout).ok_or("script timeout exceeds the platform deadline range")?;
                    watch.start(deadline);
                    let start=module_helpers.unwrap().0;let undefined=v8::undefined(tc).into();start.call(tc,undefined,&[]);
                }
                let script = match cache {
                    Some(bytes) => {
                        let mut source = v8::script_compiler::Source::new_with_cached_data(code, None, v8::script_compiler::CachedData::new(bytes));
                        v8::script_compiler::compile(tc, &mut source, v8::script_compiler::CompileOptions::ConsumeCodeCache, v8::script_compiler::NoCacheReason::NoReason)
                    }
                    None => v8::Script::compile(tc, code, None),
                };
                let value = script.and_then(|script| {
                    if index == 0 {
                        prelude_id = script.script_id() as usize;
                    }
                    let value = script.run(tc);
                    if initializing_flow && value.is_some() { tc.perform_microtask_checkpoint(); }
                    value
                });
                // Formatting a user-thrown value can itself execute JavaScript.
                let mut initialization_error=(value.is_none()&&!tc.is_execution_terminating()).then(||exception_text(tc,1,None));
                if initializing_flow && value.is_some() && !tc.is_execution_terminating() {
                    let end=module_helpers.unwrap().1;let undefined=v8::undefined(tc).into();
                    if let Some(error)=end.call(tc,undefined,&[]){if !error.is_undefined(){initialization_error=Some(error.to_rust_string_lossy(tc));}}
                }
                if initializing_flow && watch.end() {
                    tc.cancel_terminate_execution();
                    return Err(format!("{}: flow module initialization exceeded its script time limit", source.name));
                }
                if let Some(error)=initialization_error {return Err(format!("{}: {error}",source.name));}
                if cached.is_none() && value.is_some() {
                    made.push(script.unwrap().get_unbound_script(tc).create_code_cache().map(|data| Box::<[u8]>::from(&data[..])));
                }
                match value {
                    Some(value) if index > 0 => {
                        let function = v8::Local::<v8::Function>::try_from(value).map_err(|_| format!("{}: not a script", source.name))?;
                        functions.push(v8::Global::new(tc, function));
                    }
                    Some(_) => {}
                    None => return Err(format!("{}: unknown initialization failure", source.name)),
                }

            }
            (v8::Global::new(tc, context), functions)
        };
        if cached.is_none() {
            let _ = runtime.code.set(made);
        }
        Ok(Engine { functions, names: sources.iter().map(|s| s.name.clone()).collect(), context, host, watch, prelude: prelude_id, isolate, flow_poisoned: false })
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

    fn evaluate<T: Default>(&mut self, id: usize, call: &Call<'_>, read: impl FnOnce(&mut v8::PinScope<'_, '_>, v8::Local<'_, v8::Value>) -> T) -> Result<T, String> {
        let deadline=Instant::now().checked_add(self.host.runtime.timeout).ok_or("script timeout exceeds the platform deadline range")?;
        self.host.call.set(call as *const Call<'_> as *const Call<'static>);
        *self.host.failure.borrow_mut() = None;
        self.watch.start(deadline);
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
                None => Err(exception_text(tc, 1, Some(self.prelude))),
            }
        };
        let timed_out = self.watch.end();
        self.host.call.set(std::ptr::null());
        let stop = self.host.stop.take();
        if timed_out || stop.is_some() || result.is_err() {
            self.isolate.cancel_terminate_execution();
        }
        if let Some(stop) = stop {
            if let Some(state) = call.state {
                state.stop.set(Some(stop));
            }
            return Ok(T::default());
        }
        result.map_err(|error| match self.host.failure.borrow_mut().take() {
            Some(message) => message,
            None if timed_out => format!("script `{}` ran longer than its time limit of {:?} and was stopped", self.names[id], self.host.runtime.timeout),
            None => format!("script `{}` failed: {error}", self.names[id]),
        })
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // Appends queued by this thread are written before the run ends.
        if self.host.appended.get() {
            self.host.runtime.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;

    fn engine(scripts: &[(&str, Kind)]) -> Engine {
        let sources: Vec<Source> = scripts.iter().enumerate().map(|(i, (code, kind))| Source { name: format!("s{i}"), code: (*code).into(), kind: *kind }).collect();
        Engine::new(&sources, &Runtime::new(".", std::time::Duration::from_secs(5))).unwrap()
    }

    #[test]
    fn uses_request_finds_the_name_only() {
        assert!(uses_request("request.setHeader('a', 'b')"));
        assert!(uses_request("const u = request.url"));
        assert!(!uses_request("vars.put('card', '4111')"));
        assert!(!uses_request("const requests = 1; myrequest(); $request_id"));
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
        let call = |user: usize| Call { params: None, vars: &users[user].0, extra: &users[user].1, slots: &slots, request: None, response: None, user: user as u64 + 1, iteration: 0, verbose: false, client: None, result: None, state: None };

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
            let call = Call { params: None, vars: &vars, extra: &extra, slots: &slots, request: None, response: Some(&response), user: 1, iteration: 0, verbose: true, client: None, result: None, state: None };
            engine.run(0, &call).unwrap();
            assert_eq!(extra.borrow().get("tickets").unwrap(), r#"["AB01234","C&D00999"]"#);
            assert!(engine.run(1, &call).unwrap_err().contains("invalid CSS selector"));
        }
        response.body = Bytes::from_static(b"<html>No tickets</html>");
        let call = Call { params: None, vars: &vars, extra: &extra, slots: &slots, request: None, response: Some(&response), user: 1, iteration: 0, verbose: true, client: None, result: None, state: None };
        engine.run(0, &call).unwrap();
        assert_eq!(extra.borrow().get("tickets").unwrap(), "[]");
    }

    #[test]
    fn per_user_script_state_stays_small() {
        // Stated in docs/FEATURES.md (WP6): one 48-byte allocation per user, only with scripts.
        assert!(std::mem::size_of::<UserState>() <= 48);
        assert_eq!(std::mem::size_of::<Option<Box<UserState>>>(), std::mem::size_of::<usize>());
    }

    #[test]
    fn a_script_that_does_not_compile_is_named() {
        let error = Engine::new(&[Source { name: "scripts/bad.js".into(), code: "const = 1;".into(), kind: Kind::Body }], &Runtime::new(".", std::time::Duration::from_secs(5))).err().unwrap();
        assert!(error.starts_with("scripts/bad.js: SyntaxError"), "{error}");
    }
}


#[cfg(test)]
mod flow_initialization_tests {
    use super::*;

    #[test]
    fn worker_module_initialization_is_time_bounded() {
        let runtime=Runtime::new(".",std::time::Duration::from_millis(25));
        for code in ["if(typeof __send==='function'){while(true){}} async function main(){}", "Promise.resolve().then(()=>{while(true){}});async function main(){}", "throw {toString(){while(true){}}};async function main(){}"] {
            let source=Source{name:"runtime-only-loop".into(),code:code.into(),kind:Kind::Flow};
            let started=Instant::now();
            let result=Engine::new(&[source],&runtime);
            assert!(matches!(result,Err(ref error) if error.contains("initialization exceeded")));
            assert!(started.elapsed()<std::time::Duration::from_secs(2));
        }
    }

    #[test]
    fn module_rejections_fail_but_same_checkpoint_handlers_are_allowed() {
        for code in ["Promise.resolve().then(()=>{throw new Error('initializer failed');});", "Promise.resolve().then(()=>vars.get('x'));"] {
            let runtime=Runtime::new(".",std::time::Duration::from_millis(100));
            let source=Source{name:"rejected-initializer".into(),code:format!("{code} async function main(){{}}"),kind:Kind::Flow};
            assert!(matches!(Engine::new(&[source],&runtime),Err(ref error) if error.contains("Unhandled promise rejection")));
        }
        let runtime=Runtime::new(".",std::time::Duration::from_millis(100));
        let source=Source{name:"caught-initializer".into(),code:"Promise.reject(new Error('caught')).catch(()=>{});async function main(){}".into(),kind:Kind::Flow};
        assert!(Engine::new(&[source],&runtime).is_ok());
    }

    #[test]
    fn unrepresentable_script_deadlines_fail_without_panicking() {
        let runtime=Runtime::new(".",std::time::Duration::MAX);
        let source=Source{name:"invalid-timeout".into(),code:"async function main(){}".into(),kind:Kind::Flow};
        assert!(matches!(Engine::new(&[source],&runtime),Err(ref error) if error.contains("deadline range")));
    }

    #[test]
    fn native_module_access_fails_cleanly_before_a_user_exists() {
        for operation in ["vars.get('x')","vu.id","log.info('initializing')","__stop(0)"] {
            let runtime=Runtime::new(".",std::time::Duration::from_millis(100));
            let source=Source{name:"invalid-module-capability".into(),code:format!("{operation}; async function main(){{}}"),kind:Kind::Flow};
            let result=Engine::new(&[source],&runtime);
            assert!(matches!(result,Err(ref error) if error.contains("ScopeClosedError")),"{operation} did not return a scope error");
        }
    }
}

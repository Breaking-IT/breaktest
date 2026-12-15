//! The JavaScript of flows, run on V8.
//!
//! Each worker thread has one engine with every flow script of the plan compiled once. All
//! users on the thread run the same compiled script; what belongs to a user is handed to the
//! script for the length of one call. Scripts run in strict mode and the host objects are
//! frozen, so one user's flow cannot leave state behind for the next.

use crate::http::Client;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Once};
use std::time::Instant;

mod flow;
mod host;
mod runtime;
mod web;

pub use flow::{
    Extracted, FlatHeaders, FlowOps, FlowState, HttpRequestSnapshot, MatchProtocol, NativeResponse,
    Op, Resolver, Settle, SiteMode, SocketOperation,
};

pub use runtime::Runtime;

/// A flow script: `async function main(vu)`, marked `"use flow"`.
pub struct Source {
    /// File name or a short description, for error messages.
    pub name: String,
    pub code: String,
}

/// What a script may touch during one call.
pub struct Call<'a> {
    /// Runtime bindings, never part of configuration evaluation or packed source.
    pub params: Option<&'a HashMap<String, String>>,
    pub user: u64,
    pub iteration: u64,
    /// Print `log.info` and `log.debug` too (validation runs).
    pub verbose: bool,
    /// A validation's `inputs` event of a secret carries its value (`Program::secret_inputs`).
    pub secret_inputs: bool,
    /// Print `log.info` even when not `verbose`.
    pub info_log: bool,
    /// The user's HTTP client, for `cookies`.
    pub client: Option<&'a Client>,
    pub state: Option<&'a UserState>,
    /// The user's browser session, in a run with a browser flow.
    pub browser: Option<&'a crate::browser::Session>,
}

/// What a user keeps for its scripts; allocated only when the plan has a script.
pub struct UserState {
    /// The name of the workload the user belongs to; empty in setup and teardown.
    pub workload: String,
    /// When the user was made, in epoch milliseconds (`vu.userStartedAt`).
    pub started_at: f64,
    /// `vu.slotIteration`: the iterations run under the user's slot number before this one.
    pub slot_iteration: Cell<u64>,
    /// `vu.slot`: the 1-based number of the user's slot in its workload (see
    /// `runner::worker::SlotNumbers`); 1 for setup and teardown users.
    pub slot: u32,
    /// Set by `vu.stop()`, taken by the flow it ran in.
    pub stop: Cell<Option<Stop>>,
}

/// Milliseconds since the epoch, as JavaScript's `Date.now()` counts them.
pub fn epoch_ms(time: std::time::SystemTime) -> f64 {
    time.duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as f64
}

impl UserState {
    pub fn new() -> UserState {
        UserState {
            workload: String::new(),
            started_at: epoch_ms(std::time::SystemTime::now()),
            slot_iteration: Cell::new(0),
            slot: 1,
            stop: Cell::new(None),
        }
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
    /// A data file with `onEnd: "stopUser"` ran out: the user stops, and with it its slot.
    DataEnd,
    Test,
}

const PRELUDE: &str = include_str!("script/prelude.js");
/// What `vu.page()` and the other browser members do; with the client bundle, compiled only
/// when the run has a browser flow.
const BROWSER_GLUE: &str = include_str!("script/browser.js");
/// How a page's DevTools `Network.*` events become request records; loaded before the glue.
pub(crate) const BROWSER_CAPTURE: &str = include_str!("script/browser-capture.js");
/// How a page's DevTools events become page metrics (FCP, LCP, CLS, …); loaded before the glue.
pub(crate) const BROWSER_METRICS: &str = include_str!("script/browser-metrics.js");
/// How a page's DevTools readings become a validation's page stats and long animation frames;
/// loaded before the glue.
pub(crate) const BROWSER_STATS: &str = include_str!("script/browser-stats.js");

/// Static lifecycle hooks present on a compiled flow function (`main.__options`).
#[derive(Clone, Copy, Default)]
pub struct FlowFlags {
    pub has_setup: bool,
    pub has_teardown: bool,
    pub has_state: bool,
}

/// One worker thread's JavaScript engine.
pub struct Engine {
    functions: Vec<v8::Global<v8::Function>>,
    flow_flags: Vec<FlowFlags>,
    context: v8::Global<v8::Context>,
    host: Rc<host::Host>,
    watch: Arc<runtime::Watch>,
    /// V8's id of the built-in objects' script, to tell its stack frames from the author's.
    prelude: usize,
    isolate: v8::OwnedIsolate,
    next_response_id: u64,
    flow_poisoned: bool,
    /// Where the lines of the flows' scripts are in the project's sources: the lines before
    /// the bundle (with the engine's own wrapper line) and the table (`bt_plan`'s `lines`).
    lines: Option<(usize, String)>,
    action_labels: std::collections::HashMap<String, String>,
    action_sites: std::collections::HashMap<String, String>,
}

/// The exception as text, with the line in the author's script. An error thrown inside a
/// built-in object (`prelude`) is placed at the author's line that called it.
fn exception_text(
    tc: &mut v8::PinnedRef<'_, v8::TryCatch<'_, '_, v8::HandleScope<'_>>>,
    wrapper_lines: usize,
    prelude: Option<usize>,
) -> String {
    let message = tc
        .exception()
        .map(|e| e.to_rust_string_lossy(tc))
        .unwrap_or_else(|| "unknown error".into());
    let from_stack = prelude.and_then(|prelude| {
        let trace = tc.message()?.get_stack_trace(tc)?;
        (0..trace.get_frame_count())
            .filter_map(|i| trace.get_frame(tc, i))
            .find(|frame| frame.get_script_id() != prelude)
            .map(|frame| frame.get_line_number())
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
        match v8::String::new(tc, source)
            .and_then(|s| v8::Script::compile(tc, s, None))
            .and_then(|s| s.run(tc))
        {
            Some(value) if value.is_string() => Ok(value.to_rust_string_lossy(tc)),
            Some(_) => Err("project evaluation must return serialized configuration".into()),
            None => Err(exception_text(tc, 0, None)),
        }
    };
    if watch.end() {
        isolate.cancel_terminate_execution();
        Err("project evaluation exceeded its 5s time limit".into())
    } else {
        result
    }
}

impl Engine {
    /// Starts an engine and compiles every script. Fails on the first script that does not
    /// compile, naming it. The first engine of a run leaves V8's compiled code in `runtime`;
    /// the engines after it start from that instead of compiling again.
    pub fn new(sources: &[Source], runtime: &Arc<Runtime>) -> Result<Engine, String> {
        if Instant::now().checked_add(runtime.timeout).is_none() {
            return Err("script timeout exceeds the platform deadline range".into());
        }
        initialize_v8();
        crate::exec::reset_flow_caches();
        let mut isolate = v8::Isolate::new(v8::CreateParams::default());
        isolate.set_capture_stack_trace_for_uncaught_exceptions(true, 8);
        isolate.set_microtasks_policy(v8::MicrotasksPolicy::Explicit);
        isolate.set_promise_reject_callback(host::promise_rejected);
        let host = Rc::new(host::Host {
            call: Cell::new(std::ptr::null()),
            flow: Cell::new(std::ptr::null()),
            stop: Cell::new(None),
            runtime: runtime.clone(),
            appended: Cell::new(false),
            after_scheduled: Cell::new(false),
            rejections: Cell::new(false),
            functions: Default::default(),
        });
        isolate.set_slot(host.clone());
        let watch = runtime.watch(isolate.thread_safe_handle());
        let cached = runtime.code.get();
        let mut made = Vec::new();
        let mut prelude_id = 0;
        let (context, functions, flow_flags) = {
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
            native!("__secret", host::secret_callback);
            native!("__log", host::log_callback);
            native!("__fail", host::fail_callback);
            native!("__vu", host::vu_callback);
            native!("__shared", host::shared_callback);
            native!("__cookie", host::cookie_callback);
            native!("__auth", host::auth_callback);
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
            native!("__sse", flow::sse_callback);
            native!("__ws", flow::ws_callback);
            native!("__socketMatch", flow::socket_match_callback);
            native!("__udpControl", flow::udp_control_callback);
            native!("__udp", flow::udp_callback);
            native!("__send", flow::send_callback);
            native!("__flowAfterPromise", host::after_promise_callback);
            native!("__sample", flow::custom_metric_callback);
            native!("__sleep", flow::sleep_callback);
            native!("__txBegin", flow::tx_begin_callback);
            native!("__txEnd", flow::tx_end_callback);
            native!("__txWait", flow::tx_wait_callback);
            native!("__txFinish", flow::tx_finish_callback);
            native!("__browserUrlPattern", flow::browser_url_pattern_callback);
            if runtime.browser.is_some() {
                native!("__browserConnect", flow::browser_connect_callback);
                native!("__browserAdopt", flow::browser_adopt_callback);
                native!("__browserWait", flow::browser_wait_callback);
                native!("__browserDeadline", flow::browser_deadline_callback);
                native!("__browserSend", flow::browser_send_callback);
                native!("__browserDrain", flow::browser_drain_callback);
                native!("__browserClosed", flow::browser_closed_callback);
                native!("__browserOptions", flow::browser_options_callback);
                native!("__browserNetwork", flow::browser_network_callback);
                native!("__browserNow", flow::browser_now_callback);
                native!("__browserReadFile", flow::browser_read_file_callback);
                native!("__browserCapture", flow::browser_capture_callback);
                native!("__browserSamples", flow::browser_samples_callback);
                native!("__browserTxMark", flow::browser_tx_mark_callback);
                native!("__browserShots", flow::browser_shots_callback);
                native!("__browserTxEnd", flow::browser_tx_end_callback);
                native!("__browserMark", flow::browser_mark_callback);
                native!("__browserAction", flow::browser_action_callback);
                native!("__browserMetrics", flow::browser_metrics_callback);
                native!("__browserConsole", flow::browser_console_callback);
                native!("__browserSocket", flow::browser_socket_callback);
                native!("__browserFrame", flow::browser_frame_callback);
                native!("__browserStats", flow::browser_stats_callback);
                native!("__browserLongFrame", flow::browser_long_frame_callback);
            }
            let context = v8::Context::new(
                scope,
                v8::ContextOptions {
                    global_template: Some(global),
                    ..Default::default()
                },
            );
            let mut context_scope = v8::ContextScope::new(scope, context);
            v8::scope!(let scope, &mut context_scope);
            v8::tc_scope!(let tc, scope);
            // V8 propagates these values through await/then without JS before/after hooks.
            let extras = context.get_extras_binding_object(tc);
            for (public, builtin) in [
                ("__flowContextGet", "getContinuationPreservedEmbedderData"),
                ("__flowContextSet", "setContinuationPreservedEmbedderData"),
            ] {
                let key = v8::String::new(tc, builtin).unwrap();
                let function = extras
                    .get(tc, key.into())
                    .ok_or("V8 context propagation is unavailable")?;
                let name = v8::String::new(tc, public).unwrap();
                context.global(tc).set(tc, name.into(), function);
            }
            {
                // User finalizers schedule callbacks outside the owned VU lifecycle.
                // Native weak handles use V8 finalizers directly, not this JS constructor.
                let key = v8::String::new(tc, "FinalizationRegistry").unwrap();
                let value = v8::undefined(tc);
                context.global(tc).define_own_property(
                    tc,
                    key.into(),
                    value.into(),
                    v8::PropertyAttribute::READ_ONLY | v8::PropertyAttribute::DONT_DELETE,
                );
            }
            let mut functions = Vec::with_capacity(sources.len());
            let mut flow_flags = Vec::with_capacity(sources.len());
            let mut builtins = vec![Source {
                name: "built-in objects".into(),
                code: PRELUDE.into(),
            }];
            if runtime.browser.is_some() {
                builtins.push(Source {
                    name: format!("Playwright {} client", crate::browser::PLAYWRIGHT),
                    code: crate::browser::CLIENT.into(),
                });
                builtins.push(Source {
                    name: "browser requests".into(),
                    code: BROWSER_CAPTURE.into(),
                });
                builtins.push(Source {
                    name: "page metrics".into(),
                    code: BROWSER_METRICS.into(),
                });
                builtins.push(Source {
                    name: "page stats".into(),
                    code: BROWSER_STATS.into(),
                });
                builtins.push(Source {
                    name: "browser flows".into(),
                    code: BROWSER_GLUE.into(),
                });
            }
            let builtin_count = builtins.len();
            for (index, source) in builtins.iter().chain(sources).enumerate() {
                let wrapped = match index {
                    _ if index < builtin_count => source.code.clone(),
                    _ => format!(
                        "(function () {{ \"use strict\";\n{}\n;return main; }})()",
                        source.code
                    ),
                };
                let code = v8::String::new(tc, &wrapped)
                    .ok_or_else(|| format!("{}: the script is too large", source.name))?;
                let cache = cached
                    .and_then(|code| code.get(index))
                    .and_then(Option::as_deref);
                let initializing_flow = index >= builtin_count;
                let module_helpers = initializing_flow.then(|| {
                    (
                        flow::global_function(tc, "__flowModuleStart"),
                        flow::global_function(tc, "__flowModuleEnd"),
                    )
                });
                if initializing_flow {
                    let deadline = Instant::now()
                        .checked_add(runtime.timeout)
                        .ok_or("script timeout exceeds the platform deadline range")?;
                    watch.start(deadline);
                    let start = module_helpers.unwrap().0;
                    let undefined = v8::undefined(tc).into();
                    start.call(tc, undefined, &[]);
                }
                let script = match cache {
                    Some(bytes) => {
                        let mut source = v8::script_compiler::Source::new_with_cached_data(
                            code,
                            None,
                            v8::script_compiler::CachedData::new(bytes),
                        );
                        v8::script_compiler::compile(
                            tc,
                            &mut source,
                            v8::script_compiler::CompileOptions::ConsumeCodeCache,
                            v8::script_compiler::NoCacheReason::NoReason,
                        )
                    }
                    None => v8::Script::compile(tc, code, None),
                };
                let value = script.and_then(|script| {
                    if index == 0 {
                        prelude_id = script.script_id() as usize;
                    }
                    let value = script.run(tc);
                    if index > 0 && value.is_some() {
                        tc.perform_microtask_checkpoint();
                    }
                    value
                });
                // Formatting a user-thrown value can itself execute JavaScript.
                let mut initialization_error = (value.is_none() && !tc.is_execution_terminating())
                    .then(|| exception_text(tc, 1, None));
                if initializing_flow && value.is_some() && !tc.is_execution_terminating() {
                    let end = module_helpers.unwrap().1;
                    let undefined = v8::undefined(tc).into();
                    if let Some(error) = end.call(tc, undefined, &[])
                        && !error.is_undefined()
                    {
                        initialization_error = Some(error.to_rust_string_lossy(tc));
                    }
                }
                if initializing_flow && watch.end() {
                    tc.cancel_terminate_execution();
                    return Err(format!(
                        "{}: flow module initialization exceeded its script time limit",
                        source.name
                    ));
                }
                if let Some(error) = initialization_error {
                    return Err(format!("{}: {error}", source.name));
                }
                if cached.is_none() && value.is_some() {
                    made.push(
                        script
                            .unwrap()
                            .get_unbound_script(tc)
                            .create_code_cache()
                            .map(|data| Box::<[u8]>::from(&data[..])),
                    );
                }
                match value {
                    Some(value) if initializing_flow => {
                        let function = v8::Local::<v8::Function>::try_from(value)
                            .map_err(|_| format!("{}: not a script", source.name))?;
                        let mut flags = FlowFlags::default();
                        let opts_key = v8::String::new(tc, "__options").unwrap();
                        if let Some(opts) = function
                            .get(tc, opts_key.into())
                            .and_then(|v| v8::Local::<v8::Object>::try_from(v).ok())
                        {
                            let has_key = |tc: &mut v8::PinScope, name: &str| {
                                let k = v8::String::new(tc, name).unwrap();
                                opts.get(tc, k.into())
                                    .is_some_and(|v| !v.is_null_or_undefined())
                            };
                            flags.has_setup = has_key(tc, "setup");
                            flags.has_teardown = has_key(tc, "teardown");
                            flags.has_state = has_key(tc, "state");
                        }
                        flow_flags.push(flags);
                        functions.push(v8::Global::new(tc, function));
                    }
                    Some(_) => {}
                    None => return Err(format!("{}: unknown initialization failure", source.name)),
                }
            }
            (v8::Global::new(tc, context), functions, flow_flags)
        };
        if cached.is_none() {
            let _ = runtime.code.set(made);
        }
        Ok(Engine {
            functions,
            flow_flags,
            context,
            host,
            watch,
            prelude: prelude_id,
            isolate,
            next_response_id: 0,
            flow_poisoned: false,
            action_labels: sources
                .iter()
                .find(|s| s.code.contains("//# btActionLabels="))
                .map(|s| bt_plan::typescript::lines::action_labels(&s.code))
                .unwrap_or_default(),
            action_sites: Default::default(),
            lines: sources.iter().find_map(|s| {
                bt_plan::typescript::lines::table_of(&s.code)
                    .map(|(before, table)| (before + 1, table.to_owned()))
            }),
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

    #[test]
    fn per_user_script_state_stays_small() {
        // One 48-byte allocation per user, only with scripts.
        assert!(std::mem::size_of::<UserState>() <= 48);
        assert_eq!(
            std::mem::size_of::<Option<Box<UserState>>>(),
            std::mem::size_of::<usize>()
        );
    }

    #[test]
    fn a_script_that_does_not_compile_is_named() {
        let error = Engine::new(
            &[Source {
                name: "flows/bad.js".into(),
                code: "const = 1;".into(),
            }],
            &Runtime::new(".", std::time::Duration::from_secs(5)),
        )
        .err()
        .unwrap();
        assert!(error.starts_with("flows/bad.js: SyntaxError"), "{error}");
    }

    /// The objects of the removed plan scripts are gone: a flow has `vu`. (`vars` stays, as `vu.vars`.)
    #[test]
    fn plan_script_objects_are_not_defined() {
        for name in ["response", "request", "result", "stop"] {
            let source = Source {
                name: "probe".into(),
                code: format!(
                    "if (typeof {name} !== 'undefined') throw new Error('{name} is defined'); async function main() {{}}"
                ),
            };
            assert!(
                Engine::new(
                    &[source],
                    &Runtime::new(".", std::time::Duration::from_secs(5))
                )
                .is_ok(),
                "{name}"
            );
        }
    }
}

#[cfg(test)]
mod flow_initialization_tests {
    use super::*;

    #[test]
    fn worker_module_initialization_is_time_bounded() {
        let runtime = Runtime::new(".", std::time::Duration::from_millis(25));
        for code in [
            "if(typeof __send==='function'){while(true){}} async function main(){}",
            "Promise.resolve().then(()=>{while(true){}});async function main(){}",
            "throw {toString(){while(true){}}};async function main(){}",
        ] {
            let source = Source {
                name: "runtime-only-loop".into(),
                code: code.into(),
            };
            let started = Instant::now();
            let result = Engine::new(&[source], &runtime);
            assert!(matches!(result,Err(ref error) if error.contains("initialization exceeded")));
            assert!(started.elapsed() < std::time::Duration::from_secs(2));
        }
    }

    #[test]
    fn module_rejections_fail_but_same_checkpoint_handlers_are_allowed() {
        for code in [
            "Promise.resolve().then(()=>{throw new Error('initializer failed');});",
            "Promise.resolve().then(()=>log.info('x'));",
        ] {
            let runtime = Runtime::new(".", std::time::Duration::from_millis(100));
            let source = Source {
                name: "rejected-initializer".into(),
                code: format!("{code} async function main(){{}}"),
            };
            assert!(
                matches!(Engine::new(&[source],&runtime),Err(ref error) if error.contains("Unhandled promise rejection"))
            );
        }
        let runtime = Runtime::new(".", std::time::Duration::from_millis(100));
        let source = Source {
            name: "caught-initializer".into(),
            code: "Promise.reject(new Error('caught')).catch(()=>{});async function main(){}"
                .into(),
        };
        assert!(Engine::new(&[source], &runtime).is_ok());
    }

    #[test]
    fn unrepresentable_script_deadlines_fail_without_panicking() {
        let runtime = Runtime::new(".", std::time::Duration::MAX);
        let source = Source {
            name: "invalid-timeout".into(),
            code: "async function main(){}".into(),
        };
        assert!(
            matches!(Engine::new(&[source],&runtime),Err(ref error) if error.contains("deadline range"))
        );
    }

    #[test]
    fn native_module_access_fails_cleanly_before_a_user_exists() {
        for operation in [
            "vars.get('x')",
            "shared.get('x')",
            "vu.id",
            "log.info('initializing')",
            "__flowStop('iteration')",
        ] {
            let runtime = Runtime::new(".", std::time::Duration::from_millis(100));
            let source = Source {
                name: "invalid-module-capability".into(),
                code: format!("{operation}; async function main(){{}}"),
            };
            let result = Engine::new(&[source], &runtime);
            assert!(
                matches!(result,Err(ref error) if error.contains("ScopeClosedError")),
                "{operation} did not return a scope error"
            );
        }
    }
}

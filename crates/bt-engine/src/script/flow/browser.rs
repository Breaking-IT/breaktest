//! The natives of the browser glue (`script/browser.js`): the user's WebSocket to its browser
//! server, the pump's wait, the client's clock and upload files. Registered only when the run
//! has a browser flow.

use super::*;

/// The user's browser session. Present for every user of a run with a browser flow.
fn session<'a>(scope: &mut v8::PinScope) -> Option<&'a crate::browser::Session> {
    let host = host::host(scope);
    let session = host::call(&host).browser?;
    // SAFETY: as for `host::call`: the user outlives the entry into V8 that calls this.
    Some(unsafe { &*(session as *const crate::browser::Session) })
}

/// `__browserConnect()`: opens the user's WebSocket; resolves when it is open.
pub(in crate::script) fn browser_connect_callback(
    scope: &mut v8::PinScope,
    _: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else {
        return host::throw(scope, "the browser needs an active flow");
    };
    if let Some(resolver) = promise(scope, &mut rv, ops, -1, -1) {
        ops.ops.borrow_mut().push(Op::BrowserConnect { resolver });
    }
}

/// `__browserAdopt()`: the glue's state of the browser session the user took over from a user
/// before it, once; undefined for a user that did not take one over.
pub(in crate::script) fn browser_adopt_callback(
    scope: &mut v8::PinScope,
    _: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    if let Some(state) = session(scope).and_then(|s| s.take_glue()) {
        let state = v8::Local::new(scope, &state);
        rv.set(state);
    }
}

/// `__browserWait(delayMs)`: the pump's wait; resolves with "messages", "deadline" or
/// "closed". Not counted in any transaction: it belongs to the scope.
pub(in crate::script) fn browser_wait_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else {
        return host::throw(scope, "the browser needs an active flow");
    };
    let Some(session) = session(scope) else {
        return host::throw(scope, "this user has no browser session");
    };
    session.set_deadline(args.get(0).number_value(scope).unwrap_or(-1.0));
    if let Some(resolver) = promise(scope, &mut rv, ops, -1, -1) {
        ops.ops.borrow_mut().push(Op::BrowserWait { resolver });
    }
}

/// `__browserDeadline(delayMs)`: moves the deadline of the pending wait.
pub(in crate::script) fn browser_deadline_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _: v8::ReturnValue,
) {
    if let Some(session) = session(scope) {
        session.set_deadline(args.get(0).number_value(scope).unwrap_or(-1.0));
    }
}

/// `__browserSend(text)`: queues a message for the browser server.
pub(in crate::script) fn browser_send_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _: v8::ReturnValue,
) {
    let Some(session) = session(scope) else {
        return host::throw(scope, "this user has no browser session");
    };
    let text = host::arg(scope, &args, 0);
    if let Err(error) = session.send(text) {
        host::throw(scope, &error);
    }
}

/// `__browserDrain()`: the next batch of queued messages, in arrival order.
pub(in crate::script) fn browser_drain_callback(
    scope: &mut v8::PinScope,
    _: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let messages = session(scope).map(|s| s.drain()).unwrap_or_default();
    let mut elements = Vec::with_capacity(messages.len());
    for message in messages {
        match v8::String::new_from_utf8(scope, &message, v8::NewStringType::Normal) {
            Some(value) => elements.push(value.into()),
            None => return host::throw(scope, "a browser message is too large for a string"),
        }
    }
    rv.set(v8::Array::new_with_elements(scope, &elements).into());
}

/// `__browserClosed()`: why the connection ended, or undefined while it is open.
pub(in crate::script) fn browser_closed_callback(
    scope: &mut v8::PinScope,
    _: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    if let Some(reason) = session(scope).and_then(|s| s.closed()) {
        host::set_text(scope, &mut rv, &reason);
    }
}

/// `__browserOptions()`: what the user's context starts with, as JSON: the `newContext`
/// options as `context`, the default `timeout` and `navigationTimeout` in milliseconds when
/// the flow sets them, and the throttling of the `browser.network` setting as `network`.
pub(in crate::script) fn browser_options_callback(
    scope: &mut v8::PinScope,
    _: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(session) = session(scope) else {
        return host::throw(scope, "this user has no browser session");
    };
    let options = session.context_options();
    host::set_text(scope, &mut rv, &options);
}

/// `__browserUrlPattern(source)`: the regular expression of a URL pattern of the `browser.block`
/// language (bt-plan's url_pattern.rs), for `vu.allowedBrowserErrors`. Throws a TypeError with
/// the parser's message when the pattern is not valid. Every flow has it: a rule is checked
/// when it is added, whether or not the run drives a browser.
pub(in crate::script) fn browser_url_pattern_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let source = host::arg(scope, &args, 0);
    match bt_plan::url_pattern::UrlPattern::parse(&source) {
        Ok(pattern) => host::set_text(scope, &mut rv, pattern.regex()),
        Err(error) => host::throw_type(scope, &format!("allowedBrowserErrors url: {error}")),
    }
}

/// `__browserNetwork(json)`: what `vu.browserNetwork()` was given, read as the `browser.network`
/// setting is, as the conditions the browser is given (JSON, `null` for no throttling). Throws
/// the setting's message when it is not valid.
pub(in crate::script) fn browser_network_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let text = host::arg(scope, &args, 0);
    let value = serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
    match bt_plan::model::BrowserNetwork::try_from(value) {
        Ok(network) => {
            let conditions = serde_json::json!(network.conditions()).to_string();
            host::set_text(scope, &mut rv, &conditions);
        }
        Err(error) => host::throw_type(scope, &format!("vu.browserNetwork(): {error}")),
    }
}

/// `__browserNow()`: monotonic milliseconds, for the client's `performance.now()`; they stand
/// still while a validation is paused.
pub(in crate::script) fn browser_now_callback(
    scope: &mut v8::PinScope,
    _: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let now = session(scope).map_or_else(crate::browser::now_ms, |s| s.now_ms());
    host::set_number(scope, &mut rv, now);
}

/// A path relative to the project folder that stays inside it.
fn project_path(scope: &mut v8::PinScope, relative: &str) -> Result<std::path::PathBuf, String> {
    let path = std::path::Path::new(relative);
    if path.is_absolute()
        || path.components().any(|c| {
            !matches!(
                c,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
    {
        return Err(format!(
            "{relative}: upload files are given relative to the project folder, inside it"
        ));
    }
    Ok(host::host(scope).runtime.path(relative))
}

/// `__browserReadFile(path)`: a project file's bytes, for `setInputFiles`.
pub(in crate::script) fn browser_read_file_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    const LIMIT: u64 = 50 * 1024 * 1024;
    let too_large =
        |relative: &str| format!("{relative}: larger than the 50 MB a browser upload can carry");
    let relative = host::arg(scope, &args, 0);
    let path = match project_path(scope, &relative) {
        Ok(path) => path,
        Err(error) => return host::throw(scope, &error),
    };
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > LIMIT) {
        return host::throw(scope, &too_large(&relative));
    }
    match bt_plan::archive::read_for_script(&path) {
        Ok(bytes) if bytes.len() as u64 > LIMIT => host::throw(scope, &too_large(&relative)),
        Ok(bytes) => {
            let value = host::bytes_value(scope, bytes);
            rv.set(value);
        }
        Err(error) => host::throw(scope, &format!("cannot read {}: {error}", path.display())),
    }
}

/// Flags for browser capture, filtering and action timings (see `Session::capture_flags`).
pub(in crate::script) fn browser_capture_callback(
    scope: &mut v8::PinScope,
    _: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let flags = session(scope).map_or(0, |s| s.capture_flags());
    rv.set(v8::Integer::new(scope, i32::from(flags)).into());
}

/// `__browserSamples(json)`: requests the browser finished, as a JSON array of records.
pub(in crate::script) fn browser_samples_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else {
        return host::throw(scope, "browser requests need an active flow");
    };
    let records = host::arg(scope, &args, 0);
    ops.ops.borrow_mut().push(Op::BrowserSamples { records });
}

/// `__browserTxMark(index)`: transaction `index` ends now, though it still waits for the
/// response bodies of its browser requests.
pub(in crate::script) fn browser_tx_mark_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _: v8::ReturnValue,
) {
    if let Some(ops) = ops(scope) {
        ops.ops.borrow_mut().push(Op::BrowserTxMark {
            index: args.get(0).int32_value(scope).unwrap_or(-1),
        });
    }
}

/// `__browserShots(failed)`: the screenshot to take of the page as a transaction that used the
/// browser ends, as Playwright's `page.screenshot()` options in JSON (`show` when the
/// validation run's event shows it), or undefined for none. `failed`: the transaction's error
/// is recorded.
pub(in crate::script) fn browser_shots_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let failed = args.get(0).boolean_value(scope);
    if let Some(options) = session(scope).and_then(|s| s.screenshot(failed)) {
        host::set_text(scope, &mut rv, &options);
    }
}

/// `__browserTxEnd(index, json)`: what transaction `index` reports of the browser as it ends.
pub(in crate::script) fn browser_tx_end_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _: v8::ReturnValue,
) {
    if let Some(ops) = ops(scope) {
        let index = args.get(0).int32_value(scope).unwrap_or(-1);
        let record = host::arg(scope, &args, 1);
        ops.ops
            .borrow_mut()
            .push(Op::BrowserTxEnd { index, record });
    }
}

/// `__browserMark(index, name, epochMs)`: a validation's page-load mark of the main document
/// that started in transaction `index`, at `epochMs` on the browser's wall clock.
pub(in crate::script) fn browser_mark_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _: v8::ReturnValue,
) {
    if let Some(ops) = ops(scope) {
        let index = args.get(0).int32_value(scope).unwrap_or(-1);
        let name = host::arg(scope, &args, 1);
        let epoch_ms = args.get(2).number_value(scope).unwrap_or(f64::NAN);
        ops.ops.borrow_mut().push(Op::BrowserMark {
            index,
            name,
            epoch_ms,
        });
    }
}

pub(in crate::script) fn browser_action_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _: v8::ReturnValue,
) {
    if let Some(ops) = ops(scope) {
        let ms = args.get(4).number_value(scope).unwrap_or_default();
        ops.ops.borrow_mut().push(Op::BrowserAction {
            tx: args.get(0).int32_value(scope).unwrap_or(-1),
            retry: args.get(1).int32_value(scope).unwrap_or(-1),
            name: host::arg(scope, &args, 2),
            site: host::arg(scope, &args, 3),
            elapsed: Duration::try_from_secs_f64(ms / 1000.0).unwrap_or_default(),
            ok: args.get(5).boolean_value(scope),
        });
    }
}

/// `__browserMetrics(json)`: page metrics the glue finished, as a JSON array of records
/// (`exec/browser_sample.rs`'s `PageMetric`).
pub(in crate::script) fn browser_metrics_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else {
        return host::throw(scope, "page metrics need an active flow");
    };
    let records = host::arg(scope, &args, 0);
    ops.ops.borrow_mut().push(Op::BrowserMetrics { records });
}

/// `__browserSocket(index, json)`: a validation's WebSocket or event stream event of the page,
/// `{ type: "webSocketFrame" | "webSocketClosed" | "serverSentEvent", requestId, epochMs, … }`,
/// of transaction `index` (-1 for none).
pub(in crate::script) fn browser_socket_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _: v8::ReturnValue,
) {
    if let Some(ops) = ops(scope) {
        let index = args.get(0).int32_value(scope).unwrap_or(-1);
        let record = host::arg(scope, &args, 1);
        ops.ops
            .borrow_mut()
            .push(Op::BrowserSocket { index, record });
    }
}

/// `__browserFrame(index, json)`: a validation's filmstrip frame of a page, `{ page, image,
/// width, height, epochMs }` (`image`: a JPEG in base64) or `{ page, dropped: true, epochMs }`
/// past the flow's limit, of transaction `index` (-1 for none).
pub(in crate::script) fn browser_frame_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _: v8::ReturnValue,
) {
    if let Some(ops) = ops(scope) {
        let index = args.get(0).int32_value(scope).unwrap_or(-1);
        let record = host::arg(scope, &args, 1);
        ops.ops
            .borrow_mut()
            .push(Op::BrowserFrame { index, record });
    }
}

/// `__browserStats(index, json)`: a validation's page stats of transaction `index` as it ended,
/// `{ cpu: { taskMs, scriptMs, layoutMs, styleMs }, layouts, styleRecalcs, pages }`.
pub(in crate::script) fn browser_stats_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _: v8::ReturnValue,
) {
    page_event(scope, &args, "browserStats");
}

/// `__browserLongFrame(index, json)`: a validation's long animation frame of a page, `{ page,
/// epochMs, durationMs, blockingMs, scripts? }`, of transaction `index` (-1 for none).
pub(in crate::script) fn browser_long_frame_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _: v8::ReturnValue,
) {
    page_event(scope, &args, "browserLongFrame");
}

fn page_event(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, kind: &'static str) {
    if let Some(ops) = ops(scope) {
        let index = args.get(0).int32_value(scope).unwrap_or(-1);
        let record = host::arg(scope, args, 1);
        ops.ops.borrow_mut().push(Op::BrowserPageEvent {
            index,
            kind,
            record,
        });
    }
}

/// `__browserConsole(index, json)`: a validation's console entry of the page, `{ level,
/// source, text, url?, line?, epochMs }`, of transaction `index` (-1 for none).
pub(in crate::script) fn browser_console_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _: v8::ReturnValue,
) {
    if let Some(ops) = ops(scope) {
        let index = args.get(0).int32_value(scope).unwrap_or(-1);
        let record = host::arg(scope, &args, 1);
        ops.ops
            .borrow_mut()
            .push(Op::BrowserConsole { index, record });
    }
}

//! SSE, WebSocket and UDP operations queued from JavaScript.

use super::*;

pub(in crate::script) fn sse_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else {
        return host::throw(scope, "SSE requires an active flow");
    };
    let mut op: crate::sse::Operation = match serde_json::from_str(&host::arg(scope, &args, 0)) {
        Ok(op) => op,
        Err(e) => return host::throw_type(scope, &format!("invalid SSE options: {e}")),
    };
    let body = args.get(1);
    if !body.is_undefined() {
        if !body.is_string() && !body.is_array_buffer() && !body.is_array_buffer_view() {
            return host::throw_type(scope, "SSE request body must be text or bytes");
        }
        op.body = Some(host::bytes_arg(scope, body).into());
    }
    let tx = index_arg(&args, 2);
    let retry = index_arg(&args, 3);
    if let Some(resolver) = promise(scope, &mut rv, ops, tx, retry) {
        ops.ops.borrow_mut().push(Op::Socket {
            resolver,
            operation: SocketOperation::Sse(op),
            tx,
            retry,
        });
    }
}

pub(in crate::script) fn ws_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else {
        return host::throw(scope, "WebSocket requires an active flow");
    };
    let mut op: crate::websocket::Operation =
        match serde_json::from_str(&host::arg(scope, &args, 0)) {
            Ok(op) => op,
            Err(e) => return host::throw_type(scope, &format!("invalid WebSocket options: {e}")),
        };
    op.discard = args.get(4).is_true();
    op.read_once = args.get(5).is_true();
    let payload = args.get(1);
    if !payload.is_undefined() {
        op.binary = !payload.is_string();
        if op.binary && !payload.is_array_buffer() && !payload.is_array_buffer_view() {
            return host::throw_type(scope, "WebSocket payload must be text or bytes");
        }
        op.payload = host::bytes_arg(scope, payload).into();
    }
    let tx = index_arg(&args, 2);
    let retry = index_arg(&args, 3);
    if let Some(resolver) = promise(scope, &mut rv, ops, tx, retry) {
        ops.ops.borrow_mut().push(Op::Socket {
            resolver,
            operation: SocketOperation::Ws(op),
            tx,
            retry,
        });
    }
}

pub(in crate::script) fn socket_match_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else {
        return host::throw(scope, "Socket Match requires an active flow");
    };
    let protocol = match host::arg(scope, &args, 3).as_str() {
        "WebSocket" => MatchProtocol::WebSocket,
        "UDP" => MatchProtocol::Udp,
        "SSE" => MatchProtocol::Sse,
        _ => return host::throw_type(scope, "unknown socket match protocol"),
    };
    let socket_id = host::arg(scope, &args, 0);
    let generation = args.get(1).integer_value(scope).unwrap_or(0) as u64;
    let handler = args.get(2).uint32_value(scope).unwrap_or(u32::MAX) as usize;
    if let Some(resolver) = promise(scope, &mut rv, ops, -1, -1) {
        ops.ops.borrow_mut().push(Op::SocketMatch {
            protocol,
            resolver,
            socket_id,
            generation,
            handler,
        });
    }
}

pub(in crate::script) fn udp_control_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else {
        return host::throw(scope, "UDP requires an active flow");
    };
    let action = match serde_json::from_str(&host::arg(scope, &args, 0)) {
        Ok(action) => action,
        Err(error) => return host::throw_type(scope, &format!("invalid UDP options: {error}")),
    };
    if let Some(resolver) = promise(
        scope,
        &mut rv,
        ops,
        index_arg(&args, 1),
        index_arg(&args, 2),
    ) {
        ops.ops
            .borrow_mut()
            .push(Op::UdpControl { resolver, action });
    }
}

pub(in crate::script) fn udp_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else {
        return host::throw(scope, "UDP requires an active flow");
    };
    let mut operation: crate::udp::Operation =
        match serde_json::from_str(&host::arg(scope, &args, 0)) {
            Ok(options) => options,
            Err(error) => return host::throw_type(scope, &format!("invalid UDP options: {error}")),
        };
    operation.read_once = args.get(5).is_true();
    // An explicit response: "discard" alone still allows non-scalar reads.
    operation.metadata_only = args.get(6).is_true() && !operation.keep_body();
    for (index, field) in [(1, &mut operation.payload), (2, &mut operation.matcher)] {
        let value = args.get(index);
        if value.is_undefined() {
            continue;
        }
        if !value.is_string() && !value.is_array_buffer() && !value.is_array_buffer_view() {
            return host::throw_type(scope, "UDP payload and match must be text or binary");
        }
        *field = Some(host::bytes_arg(scope, value));
    }
    let tx = index_arg(&args, 3);
    let retry = index_arg(&args, 4);
    if let Some(resolver) = promise(scope, &mut rv, ops, tx, retry) {
        ops.ops.borrow_mut().push(Op::Socket {
            resolver,
            operation: SocketOperation::Udp(operation),
            tx,
            retry,
        });
    }
}

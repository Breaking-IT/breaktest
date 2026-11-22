//! Async flow host bridge. Payloads stay native until a response field is read.
use super::*;
use bytes::Bytes;
use std::time::Duration;

#[derive(Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct CustomMetricFields {
    pub status: Option<u16>,
    pub error: Option<String>,
    pub latency_ms: f64,
    pub connect_ms: Option<f64>,
    pub sent_bytes: u32,
    pub received_bytes: u32,
}

pub enum SocketOperation {
    Udp(crate::udp::Operation),
    Ws(crate::websocket::Operation),
    Sse(crate::sse::Operation),
}

/// How a request's call site passes its options.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SiteMode {
    /// No prepared call site: the options come with every call.
    Unprepared,
    /// The site's options never change.
    Fixed,
    /// Only the options named in `keys` change.
    Changing,
}

impl SiteMode {
    /// The mode number the compiled script passes.
    fn from_script(mode: i32) -> Self {
        match mode {
            ..=0 => Self::Unprepared,
            1 => Self::Fixed,
            _ => Self::Changing,
        }
    }
}

pub enum Op {
    Send {
        resolver: Resolver,
        method: String,
        path: String,
        /// None for a call site the worker has already prepared.
        options: Option<serde_json::Value>,
        binary_body: Option<Bytes>,
        after: Option<v8::Global<v8::Function>>,
        tx: i32,
        retry: i32,
        /// The compiler's call site, or 0.
        site: u32,
        mode: SiteMode,
        /// For [`SiteMode::Changing`]: the values of the changing options for this call.
        changing: Vec<Option<serde_json::Value>>,
        /// With the full options of a [`SiteMode::Changing`] site: the names of its changing
        /// options.
        keys: Vec<String>,
    },
    Socket {
        resolver: Resolver,
        operation: SocketOperation,
        tx: i32,
        retry: i32,
    },
    WebSocketMatch {
        resolver: Resolver,
        socket_id: String,
        generation: u64,
        handler: usize,
    },
    Background {
        resolver: Resolver,
        options: serde_json::Value,
        callback: v8::Global<v8::Function>,
    },
    BackgroundControl {
        resolver: Resolver,
        key: String,
        action: String,
    },
    CustomMetric {
        successful: bool,
        fields: CustomMetricFields,
        name: String,
        elapsed: Duration,
        end: std::time::SystemTime,
        tx: i32,
        retry: i32,
    },
    Sleep {
        resolver: Resolver,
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
    /// The error policy the flow set with `vu.onError`, for the rest of this run of it.
    pub policy: Cell<Option<crate::program::OnError>>,
    pub drain_deadline: Cell<Option<Instant>>,
    retained_bytes: Rc<Cell<usize>>,
    responses_created: Cell<usize>,
    /// Handles of this scope kept without a weak handle: small, bodiless, released when the
    /// scope closes. Past a bound, further handles are tracked weakly again.
    untracked: Cell<usize>,
    drain_depth: Cell<u32>,
    next_tx: Cell<i32>,
    /// Per transaction of this scope: its parent, and how many operations started in it or
    /// in a transaction inside it are not settled. Operations in a retry attempt are tracked
    /// by the attempt's lists instead.
    tx_parent: RefCell<Vec<i32>>,
    tx_pending: RefCell<Vec<u32>>,
    /// Promises of `__txWait`, resolved when their transaction has nothing pending.
    tx_waiters: RefCell<Vec<(i32, v8::Global<v8::PromiseResolver>)>>,
    next_retry: Cell<i32>,
    vu: RefCell<Option<v8::Global<v8::Object>>>,
    /// Values stored on the user's `vu.vars` at the next entry into V8: the user's variables
    /// when its flow starts, and extracted values of finished requests, before the request's
    /// promise settles and before its `after` runs.
    pub vars: RefCell<Vec<(String, Extracted)>>,
    /// A mistake in the flow's code that no data can make right, such as a pause that is not
    /// a duration: reported once whatever the flow does with the exception, and it ends the test.
    pub invalid: RefCell<Option<String>>,
}
/// A value for `vu.vars` or `response.extracted`: a text, or every match of an extractor with
/// `which: "all"`, which JavaScript sees as an array of strings.
#[derive(Clone, Debug, PartialEq)]
pub enum Extracted {
    Text(String),
    /// Shared by `vu.vars` and the response handle: the matches are not copied twice.
    List(Rc<[String]>),
}
impl Extracted {
    fn len(&self) -> usize {
        match self {
            Extracted::Text(text) => text.len(),
            Extracted::List(list) => list.iter().map(|s| s.len() + 24).sum(),
        }
    }
    fn to_v8<'s>(&self, scope: &mut v8::PinScope<'s, '_>) -> Option<v8::Local<'s, v8::Value>> {
        match self {
            Extracted::Text(text) => v8::String::new(scope, text).map(Into::into),
            Extracted::List(list) => {
                let mut elements = Vec::with_capacity(list.len());
                for item in list.iter() {
                    elements.push(v8::String::new(scope, item)?.into());
                }
                Some(v8::Array::new_with_elements(scope, &elements).into())
            }
        }
    }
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
    pub headers: FlatHeaders,
    pub body: Option<Bytes>,
    pub read_once: bool,
    /// Each extracted name that has a value.
    pub extracted: HashMap<String, Extracted>,
}
impl NativeResponse {
    fn retained_size(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.body.as_ref().map_or(0, |b| b.len())
            + self.headers.retained_size()
            + self
                .extracted
                .iter()
                .map(|(k, v)| k.len() + v.len() + 64)
                .sum::<usize>()
    }
}
/// Response headers copied for a handle into one buffer: one allocation, not one per value.
#[derive(Default)]
pub struct FlatHeaders {
    bytes: Vec<u8>,
    /// Per header, in the map's order: where its name ends and where its value ends.
    ends: Vec<(u32, u32)>,
}
impl FlatHeaders {
    pub fn new(map: &http::HeaderMap) -> Self {
        let mut bytes = Vec::with_capacity(256);
        let mut ends = Vec::with_capacity(map.len());
        for (name, value) in map {
            bytes.extend_from_slice(name.as_str().as_bytes());
            let name_end = bytes.len() as u32;
            bytes.extend_from_slice(value.as_bytes());
            ends.push((name_end, bytes.len() as u32));
        }
        Self { bytes, ends }
    }
    /// The first value of a header, as `HeaderMap::get(name)` and `HeaderValue::to_str` give it:
    /// names compare without case, and a value that is not visible ASCII is none.
    pub fn get(&self, name: &str) -> Option<&str> {
        let mut start = 0;
        for &(name_end, value_end) in &self.ends {
            let (name_end, value_end) = (name_end as usize, value_end as usize);
            if self.bytes[start..name_end].eq_ignore_ascii_case(name.as_bytes()) {
                let value = &self.bytes[name_end..value_end];
                if !value.iter().all(|&b| b == b'\t' || (32..127).contains(&b)) {
                    return None;
                }
                return std::str::from_utf8(value).ok();
            }
            start = value_end;
        }
        None
    }
    fn retained_size(&self) -> usize {
        self.bytes.len() + 64 * self.ends.len()
    }
}
/// The JavaScript object of a response: not made yet, held until the scope closes, or weak.
enum Handle {
    Pending,
    Scoped,
    Weak(v8::Weak<v8::Object>),
}
/// Handles a scope keeps without a weak handle before it tracks them weakly again.
const UNTRACKED_HANDLES: usize = 1024;
struct ResponseEntry {
    payload: Rc<RefCell<Option<NativeResponse>>>,
    handle: Handle,
    /// Whether its size was reported to V8 as external memory.
    external: bool,
}
pub enum FlowState {
    Pending,
    Done,
    Failed(String),
}
pub enum Settle {
    Response(v8::Global<v8::Object>),
    /// A registered response whose JavaScript object is made when the promise is settled.
    Native(u64),
    Undefined,
    Text(String),
    Reject(String),
}
fn ops(scope: &mut v8::PinScope) -> Option<&'static FlowOps> {
    let pointer = host::host(scope).flow.get();
    // Set only while entering V8 synchronously; the executor owns the queue for this entry.
    (!pointer.is_null()).then(|| unsafe { &*pointer })
}
/// The promise of a native operation, and the transaction that counts it as pending.
pub struct Resolver {
    resolver: v8::Global<v8::PromiseResolver>,
    tx: i32,
}
impl FlowOps {
    /// Counts an operation started in transaction `tx` outside a retry attempt as pending in
    /// it and in the transactions around it. Returns the transaction counted in, or -1.
    fn count(&self, tx: i32, retry: i32) -> i32 {
        if tx < 0 || retry >= 0 {
            return -1;
        }
        let parents = self.tx_parent.borrow();
        let mut pending = self.tx_pending.borrow_mut();
        if tx as usize >= pending.len() {
            return -1;
        }
        let mut t = tx;
        while t >= 0 {
            pending[t as usize] += 1;
            t = parents[t as usize];
        }
        tx
    }
}
fn promise(
    scope: &mut v8::PinScope,
    rv: &mut v8::ReturnValue,
    ops: &FlowOps,
    tx: i32,
    retry: i32,
) -> Option<Resolver> {
    let resolver = v8::PromiseResolver::new(scope)?;
    // Native operations are observed by the executor even when user code forgets await.
    // A user await/then still produces its own rejection as usual.
    resolver.get_promise(scope).mark_as_handled();
    rv.set(resolver.get_promise(scope).into());
    Some(Resolver {
        resolver: v8::Global::new(scope, resolver),
        tx: ops.count(tx, retry),
    })
}
/// A transaction or attempt index argument; -1 when absent.
fn index_arg(args: &v8::FunctionCallbackArguments, index: i32) -> i32 {
    v8::Local::<v8::Int32>::try_from(args.get(index)).map_or(-1, |v| v.value())
}
/// `__txWait(t)`: undefined when nothing started in transaction `t` (outside a retry attempt)
/// is pending; otherwise a promise resolved once nothing is.
pub(super) fn tx_wait_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else { return };
    let tx = args.get(0).int32_value(scope).unwrap_or(-1);
    if tx < 0
        || ops
            .tx_pending
            .borrow()
            .get(tx as usize)
            .is_none_or(|n| *n == 0)
    {
        return;
    }
    let Some(resolver) = v8::PromiseResolver::new(scope) else {
        return;
    };
    resolver.get_promise(scope).mark_as_handled();
    rv.set(resolver.get_promise(scope).into());
    ops.tx_waiters
        .borrow_mut()
        .push((tx, v8::Global::new(scope, resolver)));
}
/// Scoped drains need the outstanding promises, but completion is already known natively.
/// Remove them before settling, without allocating a JS .then and two cleanup closures.
pub(super) fn track_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else { return };
    let Ok(promise) = v8::Local::<v8::Promise>::try_from(args.get(0)) else {
        return;
    };
    let Ok(owners) = v8::Local::<v8::Array>::try_from(args.get(1)) else {
        return;
    };
    let mut tracked = Vec::with_capacity(owners.length() as usize);
    for i in 0..owners.length() {
        let Some(owner) = owners
            .get_index(scope, i)
            .and_then(|v| v8::Local::<v8::Set>::try_from(v).ok())
        else {
            continue;
        };
        owner.add(scope, promise.into());
        tracked.push(v8::Global::new(scope, owner));
    }
    let attempt = v8::Local::<v8::Object>::try_from(args.get(2))
        .ok()
        .map(|v| v8::Global::new(scope, v));
    ops.tracked
        .borrow_mut()
        .entry(promise.get_identity_hash().get())
        .or_default()
        .push(TrackedOperation {
            promise: v8::Global::new(scope, promise),
            owners: tracked,
            attempt,
        });
    rv.set(promise.into());
}

fn settle_tracking(
    scope: &mut v8::PinScope,
    ops: &FlowOps,
    promise: v8::Local<v8::Promise>,
    value: &Settle,
) {
    let mut tracked = ops.tracked.borrow_mut();
    // Only operations of retry attempts are tracked here.
    if tracked.is_empty() {
        return;
    }
    let key = promise.get_identity_hash().get();
    let Some(bucket) = tracked.get_mut(&key) else {
        return;
    };
    // Identity hashes can collide. Compare the actual promise before removing an owner.
    let Some(index) = bucket
        .iter()
        .position(|entry| v8::Local::new(scope, &entry.promise).strict_equals(promise.into()))
    else {
        return;
    };
    let entry = bucket.swap_remove(index);
    if bucket.is_empty() {
        tracked.remove(&key);
    }
    drop(tracked);
    for owner in entry.owners {
        v8::Local::new(scope, &owner).delete(scope, promise.into());
    }
    if matches!(value, Settle::Reject(message) if message.contains("AttemptFailed"))
        && let Some(attempt) = entry.attempt
    {
        let attempt = v8::Local::new(scope, &attempt);
        let key = v8::String::new(scope, "failed").unwrap();
        let value = v8::Boolean::new(scope, true);
        attempt.set(scope, key.into(), value.into());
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
pub(super) fn sse_callback(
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

pub(super) fn ws_callback(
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

pub(super) fn ws_match_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else {
        return host::throw(scope, "WebSocket Match requires an active flow");
    };
    let socket_id = host::arg(scope, &args, 0);
    let generation = args.get(1).integer_value(scope).unwrap_or(0) as u64;
    let handler = args.get(2).uint32_value(scope).unwrap_or(u32::MAX) as usize;
    if let Some(resolver) = promise(scope, &mut rv, ops, -1, -1) {
        ops.ops.borrow_mut().push(Op::WebSocketMatch {
            resolver,
            socket_id,
            generation,
            handler,
        });
    }
}

pub(super) fn udp_callback(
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
    // A call site whose options never change is read once per worker; after that only the
    // method, the address and `after` cross from JavaScript.
    let site = args.get(6).int32_value(scope).unwrap_or(0).max(0) as u32;
    let mode = if site == 0 {
        SiteMode::Unprepared
    } else {
        SiteMode::from_script(args.get(7).int32_value(scope).unwrap_or(0))
    };
    let known = if mode == SiteMode::Unprepared {
        None
    } else {
        crate::exec::site_known(site)
    };
    let mut binary_body = None;
    let mut changing = Vec::new();
    let mut keys = Vec::new();
    let options = if let Some(names) = known {
        // Only the options that can differ at this site are read again.
        if !names.is_empty() {
            let Ok(object) = v8::Local::<v8::Object>::try_from(args.get(2)) else {
                host::throw(scope, "request options must be an object");
                scope.rethrow();
                return;
            };
            for name in names.iter() {
                let key = v8::String::new(scope, name).unwrap();
                let read = object
                    .get(scope, key.into())
                    .ok_or_else(|| "cannot read request options".to_owned())
                    .and_then(|value| {
                        request_json(scope, value, name, &mut Vec::new(), 1, &mut binary_body)
                    });
                match read {
                    Ok(value) => changing.push(value),
                    Err(error) => {
                        if !scope.has_caught() {
                            if error.starts_with("BigInt") || error.starts_with("circular") {
                                host::throw_type(scope, &error);
                            } else {
                                host::throw(scope, &error);
                            }
                        }
                        scope.rethrow();
                        return;
                    }
                }
            }
        }
        None
    } else {
        let input = v8::Local::new(scope, args.get(2));
        let converted = if input.is_null_or_undefined() {
            Ok(Some(serde_json::Value::Object(Default::default())))
        } else {
            request_json(scope, input, "", &mut Vec::new(), 0, &mut binary_body)
        };
        let mut value = match converted {
            Ok(Some(serde_json::Value::Object(fields))) => fields,
            Ok(_) => {
                host::throw(scope, "request options must be an object");
                scope.rethrow();
                return;
            }
            Err(error) => {
                if !scope.has_caught() {
                    if error.starts_with("BigInt") || error.starts_with("circular") {
                        host::throw_type(scope, &error);
                    } else {
                        host::throw(scope, &error);
                    }
                }
                scope.rethrow();
                return;
            }
        };
        value.remove("after");
        if site != 0
            && let Ok(object) = v8::Local::<v8::Object>::try_from(args.get(8))
        {
            let key = v8::String::new(scope, "source").unwrap();
            if let Some(source) = object
                .get(scope, key.into())
                .and_then(|v| v8::Local::<v8::Array>::try_from(v).ok())
            {
                let parts = (0..source.length())
                    .filter_map(|i| source.get_index(scope, i))
                    .map(|part| serde_json::Value::String(part.to_rust_string_lossy(scope)))
                    .collect();
                value.insert("__source".into(), serde_json::Value::Array(parts));
            }
            let key = v8::String::new(scope, "discard").unwrap();
            let discard = object.get(scope, key.into()).is_some_and(|v| v.is_true());
            value.insert("__discard".into(), serde_json::Value::Bool(discard));
            if mode == SiteMode::Changing {
                let key = v8::String::new(scope, "changing").unwrap();
                if let Some(names) = object
                    .get(scope, key.into())
                    .and_then(|v| v8::Local::<v8::Array>::try_from(v).ok())
                {
                    keys = (0..names.length())
                        .filter_map(|i| names.get_index(scope, i))
                        .map(|name| name.to_rust_string_lossy(scope))
                        .collect();
                }
            }
        }
        Some(serde_json::Value::Object(value))
    };
    let after = v8::Local::<v8::Function>::try_from(args.get(3))
        .ok()
        .map(|f| v8::Global::new(scope, f));
    let tx = args.get(4).int32_value(scope).unwrap_or(-1);
    let retry = args.get(5).int32_value(scope).unwrap_or(-1);
    let Some(resolver) = promise(scope, &mut rv, ops, tx, retry) else {
        return;
    };
    ops.ops.borrow_mut().push(Op::Send {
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
    });
}
/// Transfer JSON-compatible options directly, preserving getters, toJSON, omissions and
/// array holes. No JSON text is allocated or parsed on the ordinary request path. `depth` is 0
/// for the options, 1 for the value of one option and 2 below that.
fn request_json<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    mut value: v8::Local<'s, v8::Value>,
    key: &str,
    stack: &mut Vec<v8::Local<'s, v8::Object>>,
    depth: u8,
    binary_body: &mut Option<Bytes>,
) -> Result<Option<serde_json::Value>, String> {
    use serde_json::Value as J;
    // Only the HTTP body has byte semantics. Nested typed arrays in JSON keep their
    // normal serialization. Snapshot the view before the async request can yield.
    if depth == 1 && key == "body" && value.is_uint8_array() {
        *binary_body = Some(Bytes::from(host::bytes_arg(scope, value)));
        return Ok(None);
    }
    if stack.len() >= 128 {
        return Err("request options exceed JSON nesting limit".into());
    }
    if value.is_object() || value.is_big_int() {
        let object = value
            .to_object(scope)
            .ok_or("cannot read request options")?;
        let name = v8::String::new(scope, "toJSON").unwrap();
        let method = object.get(scope, name.into()).ok_or("cannot read toJSON")?;
        if let Ok(function) = v8::Local::<v8::Function>::try_from(method) {
            let key = v8::String::new(scope, key).ok_or("request key is too large")?;
            value = function
                .call(scope, value, &[key.into()])
                .ok_or("request toJSON failed")?;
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
        value = f
            .call(scope, undefined, &[value])
            .ok_or("invalid boxed boolean")?;
    }
    if value.is_big_int() || value.is_big_int_object() {
        return Err("BigInt cannot be serialized as request JSON".into());
    }
    if value.is_null() {
        return Ok(Some(J::Null));
    }
    if value.is_undefined() || value.is_function() || value.is_symbol() {
        return Ok(None);
    }
    if value.is_boolean() {
        return Ok(Some(J::Bool(value.boolean_value(scope))));
    }
    if value.is_string() {
        return Ok(Some(J::String(request_string(scope, value)?)));
    }
    if value.is_number() {
        let n = value.number_value(scope).ok_or("invalid number")?;
        if n.is_finite() && n.abs() > 9_007_199_254_740_991.0 {
            // Preserve JS's decimal spelling beyond the safe integer range.
            return serde_json::from_str(&value.to_rust_string_lossy(scope))
                .map(Some)
                .map_err(|e| e.to_string());
        }
        // JSON.stringify emits integral numbers without a fractional part. Keep that
        // representation for native integer options and byte arrays as well.
        if n.fract() == 0.0 {
            if n >= i64::MIN as f64 && n < 9_223_372_036_854_775_808.0 {
                return Ok(Some(J::from(n as i64)));
            }
            if (0.0..18_446_744_073_709_551_616.0).contains(&n) {
                return Ok(Some(J::from(n as u64)));
            }
        }
        return Ok(Some(
            serde_json::Number::from_f64(n)
                .map(J::Number)
                .unwrap_or(J::Null),
        ));
    }
    let object =
        v8::Local::<v8::Object>::try_from(value).map_err(|_| "unsupported request value")?;
    // Raw JSON objects have a null prototype. Avoid the JS type probe for ordinary
    // option objects, and never introduce a getPrototypeOf trap for user proxies.
    if !value.is_proxy() && object.get_prototype(scope).is_some_and(|v| v.is_null()) {
        let is_raw = global_function(scope, "__flowRawJSON");
        let undefined = v8::undefined(scope).into();
        if is_raw
            .call(scope, undefined, &[value])
            .is_some_and(|v| v.is_true())
        {
            let key = v8::String::new(scope, "rawJSON").unwrap();
            let raw = object.get(scope, key.into()).ok_or("invalid raw JSON")?;
            return serde_json::from_str(&raw.to_rust_string_lossy(scope))
                .map(Some)
                .map_err(|e| e.to_string());
        }
    }
    if stack.iter().any(|ancestor| ancestor.strict_equals(value)) {
        return Err("circular request options".into());
    }
    stack.push(object);
    let result = if let Ok(array) = v8::Local::<v8::Array>::try_from(value) {
        let mut items = Vec::with_capacity(array.length() as usize);
        for index in 0..array.length() {
            let value = array
                .get_index(scope, index)
                .ok_or("cannot read request array")?;
            items.push(
                request_json(scope, value, &index.to_string(), stack, 2, binary_body)?
                    .unwrap_or(J::Null),
            );
        }
        J::Array(items)
    } else {
        let names = object
            .get_own_property_names(
                scope,
                v8::GetPropertyNamesArgs {
                    mode: v8::KeyCollectionMode::OwnOnly,
                    key_conversion: v8::KeyConversionMode::ConvertToString,
                    ..Default::default()
                },
            )
            .ok_or("cannot enumerate request options")?;
        let mut fields = serde_json::Map::new();
        let field = key;
        let strict = depth == 1 && (key == "headers" || key == "query");
        for index in 0..names.length() {
            let key = names
                .get_index(scope, index)
                .ok_or("cannot read request key")?;
            let child = object
                .get(scope, key)
                .ok_or("cannot read request property")?;
            let key = request_string(scope, key)?;
            // A header or query value that is undefined is a mistake (a variable never set),
            // not an omitted value: sending nothing, or the text "undefined", would hide it.
            if strict && child.is_undefined() {
                return Err(format!(
                    "{} \"{key}\" is undefined",
                    if field == "headers" {
                        "header"
                    } else {
                        "query parameter"
                    }
                ));
            }
            if let Some(value) =
                request_json(scope, child, &key, stack, (depth + 1).min(2), binary_body)?
            {
                fields.insert(key, value);
            }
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
        if char::decode_utf16(units).any(|c| c.is_err()) {
            return Err("invalid Unicode surrogate in request options".into());
        }
    }
    Ok(text)
}

fn decode_sleep(source: &str) -> Result<crate::program::Delay, String> {
    use crate::program::Delay;
    use bt_plan::model::ShapedDelay;
    let value: serde_json::Value =
        serde_json::from_str(source).map_err(|e| format!("invalid sleep delay: {e}"))?;
    let shape = match value.as_str() {
        Some(text) => ShapedDelay::Fixed(bt_plan::duration::Dur(bt_plan::duration::parse(text)?)),
        None => serde_json::from_value::<ShapedDelay>(value)
            .map_err(|e| format!("invalid sleep delay: {e}"))?,
    };
    let delay = match shape {
        ShapedDelay::Fixed(duration) => Delay::Fixed(duration.0),
        ShapedDelay::Random(range) | ShapedDelay::Gaussian(range) if range.min > range.max => {
            return Err("sleep minimum must not exceed maximum".into());
        }
        ShapedDelay::Random(range) => Delay::Random(range.min.0, range.max.0),
        ShapedDelay::Gaussian(range) => Delay::Gaussian(range.min.0, range.max.0),
    };
    let maximum = match delay {
        Delay::Fixed(duration) => duration,
        Delay::Random(_, maximum) | Delay::Gaussian(_, maximum) => maximum,
    };
    if Instant::now().checked_add(maximum).is_none() {
        return Err("sleep duration exceeds the platform deadline range".into());
    }
    Ok(delay)
}
pub(super) fn custom_metric_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else {
        return host::throw(scope, "sample requires an active flow");
    };
    let name = host::arg(scope, &args, 0);
    if name.trim().is_empty() {
        return host::throw(scope, "sample requires a nonempty name");
    }
    let number = |i| {
        v8::Local::<v8::Number>::try_from(args.get(i))
            .ok()
            .map(|n| n.value())
    };
    let Some(ms) = number(1).filter(|ms| (0.0..=i32::MAX as f64).contains(ms)) else {
        return host::throw(
            scope,
            "sample response time must be a nonnegative number within the database millisecond range",
        );
    };
    let end = if args.get(2).is_undefined() {
        std::time::SystemTime::now()
    } else {
        let Some(ms) = number(2)
            .filter(|ms| ms.fract() == 0.0 && (0.0..=8_640_000_000_000_000.0).contains(ms))
        else {
            return host::throw(
                scope,
                "sample timestamp must be a valid nonnegative Unix timestamp in milliseconds",
            );
        };
        let Some(time) = std::time::UNIX_EPOCH.checked_add(Duration::from_millis(ms as u64)) else {
            return host::throw(scope, "sample timestamp exceeds the platform range");
        };
        time
    };
    let fields = match host::optional_arg(scope, &args, 5) {
        Some(json) => match serde_json::from_str::<CustomMetricFields>(&json) {
            Ok(fields) => fields,
            Err(e) => return host::throw(scope, &format!("Invalid sample options: {e}")),
        },
        None => CustomMetricFields::default(),
    };
    if fields.status.is_some_and(|s| !(100..=599).contains(&s)) {
        return host::throw(scope, "sample status must be between 100 and 599");
    }
    if [Some(fields.latency_ms), fields.connect_ms]
        .into_iter()
        .flatten()
        .any(|ms| !(0.0..=i32::MAX as f64).contains(&ms))
    {
        return host::throw(
            scope,
            "sample timings must be nonnegative milliseconds within the database range",
        );
    }
    if fields.sent_bytes > i32::MAX as u32 || fields.received_bytes > i32::MAX as u32 {
        return host::throw(scope, "sample byte counts exceed the database range");
    }
    ops.ops.borrow_mut().push(Op::CustomMetric {
        successful: args.get(6).boolean_value(scope),
        fields,
        name,
        elapsed: Duration::from_secs_f64(ms / 1000.0),
        end,
        tx: index_arg(&args, 3),
        retry: index_arg(&args, 4),
    });
}

pub(super) fn sleep_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else {
        return host::throw(scope, "sleep requires an active flow");
    };
    // A flow pauses with the same few delays over and over: each is decoded once per worker.
    thread_local! { static DELAYS: RefCell<HashMap<String, crate::program::Delay>> = RefCell::default(); }
    let source = host::arg(scope, &args, 0);
    let delay = match DELAYS.with(|kept| kept.borrow().get(&source).cloned()) {
        Some(delay) => delay,
        None => match decode_sleep(&source) {
            Ok(delay) => {
                DELAYS.with(|kept| {
                    let mut kept = kept.borrow_mut();
                    if kept.len() < 1024 {
                        kept.insert(source, delay);
                    }
                });
                delay
            }
            Err(error) => {
                // Not left to the flow: a `catch` or a `vu.retry` around it would hide it.
                let message = format!("vu.sleep({source}): {error}");
                ops.invalid
                    .borrow_mut()
                    .get_or_insert_with(|| message.clone());
                host::host(scope).stop.set(Some(Stop::Test));
                return host::throw(scope, &message);
            }
        },
    };
    let tx = index_arg(&args, 1);
    let retry = index_arg(&args, 2);
    let Some(resolver) = promise(scope, &mut rv, ops, tx, retry) else {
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
    {
        // A parent is always an earlier transaction, so the chain of parents ends.
        let mut parents = ops.tx_parent.borrow_mut();
        parents.resize(index as usize, -1);
        parents.push(if parent < index { parent } else { -1 });
        ops.tx_pending.borrow_mut().resize(index as usize + 1, 0);
    }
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
    let tx = index_arg(&args, 2);
    let retry = index_arg(&args, 3);
    let Some(resolver) = promise(scope, &mut rv, ops, tx, retry) else {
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
    let tx = index_arg(&args, 2);
    let retry = index_arg(&args, 3);
    let Some(resolver) = promise(scope, &mut rv, ops, tx, retry) else {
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
    use crate::program::OnError;
    ops.policy.set(match value.as_str() {
        "continue" => Some(OnError::Continue),
        "stop" => Some(OnError::NextIteration),
        "stopUser" => Some(OnError::StopUser),
        "stopTest" => Some(OnError::StopTest),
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
    // The field is a number the prelude passes; only header and extract have a key.
    let field = index_arg(&args, 1);
    let key = if matches!(field, 7 | 8) {
        host::arg(scope, &args, 2)
    } else {
        String::new()
    };
    let (payload, _root) = {
        let responses = ops.responses.borrow();
        let Some(entry) = responses.get(&id) else {
            return response_error(scope, "ResponseExpiredError: response scope ended");
        };
        // Root the receiver during allocations in this callback. A weak finalizer must
        // never race a borrow of the native payload it owns.
        let root = match &entry.handle {
            Handle::Weak(handle) => match handle.to_global(scope) {
                Some(root) => Some(root),
                None => {
                    return response_error(scope, "ResponseExpiredError: response was collected");
                }
            },
            Handle::Scoped => None,
            Handle::Pending => {
                return response_error(scope, "ResponseExpiredError: response was collected");
            }
        };
        (entry.payload.clone(), root)
    };
    let mut payload = payload.borrow_mut();
    let Some(response) = payload.as_mut() else {
        return response_error(scope, "ResponseExpiredError: response was collected");
    };
    // A proven one-time bytes() read may take ownership just like takeBytes().
    let field = if field == 10 && response.read_once {
        11
    } else {
        field
    };
    match field {
        0 => rv.set(v8::Boolean::new(scope, true).into()),
        1 => rv.set(v8::Boolean::new(scope, response.ok).into()),
        2 => rv.set(v8::Number::new(scope, response.latency).into()),
        3 => rv.set(v8::Number::new(scope, response.size as f64).into()),
        4 => rv.set(v8::Integer::new(scope, response.status.into()).into()),
        5 => rv.set(v8::Number::new(scope, response.duration).into()),
        6 | 11 => {
            if let Some(body) = response.body.take() {
                ops.retained_bytes
                    .set(ops.retained_bytes.get().saturating_sub(body.len()));
                // A response with a body is always weak and reported.
                scope.adjust_amount_of_external_allocated_memory(-(body.len() as i64));
                if field == 11 {
                    // Bytes hands its allocation to Vec when uniquely owned (UDP).
                    // Shared HTTP bodies are copied before exposing mutable JS memory.
                    rv.set(host::bytes_value(scope, body.into()));
                }
            } else if field == 11 {
                response_error(scope, "BodyUnavailableError: response body is unavailable");
            }
        }
        7 => {
            if let Some(value) = response.extracted.get(&key)
                && let Some(value) = value.to_v8(scope)
            {
                rv.set(value)
            }
        }
        8 => {
            if let Some(value) = response.headers.get(&key)
                && let Some(s) = v8::String::new(scope, value)
            {
                rv.set(s.into())
            }
        }
        9 => match &response.body {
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
        10 => match &response.body {
            Some(body) => rv.set(host::bytes_value(scope, body.to_vec())),
            None => response_error(scope, "BodyUnavailableError: response body is unavailable"),
        },
        _ => host::throw(scope, "unknown response field"),
    }
}
/// A function the prelude defines for the engine. They are set once, so each is looked up
/// by name once per engine.
pub(super) fn global_function<'s>(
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
pub(super) fn current_user<'s>(scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Value> {
    let user =
        ops(scope).and_then(|ops| ops.vu.borrow().as_ref().map(|vu| v8::Local::new(scope, vu)));
    match user {
        Some(user) => user.into(),
        None => v8::undefined(scope).into(),
    }
}
/// The JavaScript object of a registered response. A response with a body, or past the
/// scope's bound of untracked handles, is held weakly: an unreachable one releases its native
/// data before the scope closes. Others are released when the scope closes.
fn response_object<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    ops: &FlowOps,
    id: u64,
) -> Option<v8::Local<'s, v8::Object>> {
    let factory = global_function(scope, "__flowResponse");
    let n = v8::Number::new(scope, id as f64);
    let undef = v8::undefined(scope).into();
    let user = current_user(scope);
    let response = factory
        .call(scope, undef, &[n.into(), user])
        .and_then(|v| v8::Local::<v8::Object>::try_from(v).ok())?;
    let payload = ops.responses.borrow().get(&id)?.payload.clone();
    let (weak, bytes) = match payload.borrow().as_ref() {
        Some(native) => (
            native.body.is_some() || ops.untracked.get() >= UNTRACKED_HANDLES,
            native.retained_size(),
        ),
        None => return Some(response),
    };
    let handle = if weak {
        scope.adjust_amount_of_external_allocated_memory(bytes as i64);
        let retained = ops.retained_bytes.clone();
        Handle::Weak(v8::Weak::with_finalizer(
            scope,
            response,
            Box::new(move |isolate| {
                let native = payload.borrow_mut().take();
                if let Some(native) = native {
                    let bytes = native.retained_size();
                    retained.set(retained.get().saturating_sub(bytes));
                    isolate.adjust_amount_of_external_allocated_memory(-(bytes as i64));
                }
            }),
        ))
    } else {
        ops.untracked.set(ops.untracked.get() + 1);
        Handle::Scoped
    };
    if let Some(entry) = ops.responses.borrow_mut().get_mut(&id) {
        entry.external = weak;
        entry.handle = handle;
    }
    Some(response)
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
    pub fn flow_start(
        &mut self,
        id: usize,
        phase: crate::program::Phase,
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
            // The user's variables the flow starts with (see `User::seed_vars`).
            store_vars(tc, ops);
            let start = global_function(tc, "__flowStart");
            let function = v8::Local::new(tc, &function);
            let iteration = v8::Number::new(tc, call.iteration as f64);
            let phase = v8::String::new(tc, phase.as_str()).unwrap();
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
    ) -> Result<Settle, String> {
        static IDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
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
        let id = IDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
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
            let Some(response) = response_object(tc, ops, id) else {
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
        }
        result
    }
    pub fn flow_resume(
        &mut self,
        resolver: Resolver,
        value: Settle,
        call: &Call<'_>,
        ops: &FlowOps,
    ) {
        if self.flow_poisoned {
            return;
        }
        self.flow_enter(call, ops, |scope, _| {
            store_vars(scope, ops);
            let Resolver { resolver, tx } = resolver;
            let resolver = v8::Local::new(scope, &resolver);
            settle_tracking(scope, ops, resolver.get_promise(scope), &value);
            let value = match value {
                Settle::Response(v) => Ok(v8::Local::new(scope, &v).into()),
                Settle::Native(id) => response_object(scope, ops, id)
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
        });
    }
    pub fn flow_state(&mut self, promise: &v8::Global<v8::Promise>, ops: &FlowOps) -> FlowState {
        if self.flow_poisoned {
            return FlowState::Failed("flow worker cannot safely resume after invalid asynchronous hook or execution timeout".into());
        }
        v8::scope!(let scope,&mut self.isolate);
        let context = v8::Local::new(scope, &self.context);
        let mut cs = v8::ContextScope::new(scope, context);
        v8::scope!(let scope,&mut cs);
        let promise = v8::Local::new(scope, promise);
        // Nothing to look for until a promise has been rejected in this engine.
        if self.host.rejections.get() {
            let unhandled = global_function(scope, "__flowUnhandled");
            let receiver = v8::undefined(scope).into();
            let user: v8::Local<v8::Value> = match ops.vu.borrow().as_ref() {
                Some(vu) => v8::Local::new(scope, vu).into(),
                None => v8::undefined(scope).into(),
            };
            if let Some(error) = unhandled.call(scope, receiver, &[promise.into(), user])
                && !error.is_undefined()
            {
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
                .flexible(true)
                .quoting(spec.quoted.unwrap_or(true))
                .from_reader(bytes.as_slice());
            let header_line: Option<Vec<String>> = if has_headers {
                Some(
                    reader
                        .headers()
                        .map_err(|e| e.to_string())?
                        .iter()
                        .map(str::to_owned)
                        .collect(),
                )
            } else {
                None
            };
            let headers = if spec.variables.is_empty() {
                header_line.clone().unwrap_or_default()
            } else {
                spec.variables.clone()
            };
            let mut lines = crate::csvrows::Lines::new(&bytes);
            let records = reader
                .records()
                .map(|r| {
                    r.map(|r| {
                        (
                            lines.of(r.position().map_or(0, |p| p.byte())),
                            r.iter().map(str::to_owned).collect::<Vec<_>>(),
                        )
                    })
                })
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            let expected = header_line.as_ref().map_or(headers.len(), Vec::len);
            let (mut rows, warnings) = crate::csvrows::fit(&path, expected, headers.len(), records);
            for warning in warnings {
                if runtime.csv_warned.lock().unwrap().insert(warning.clone()) {
                    crate::run_log::stderr(format_args!("warning: {warning}"));
                }
            }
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
    let mut text = serde_json::Value::Object(object).to_string();
    if call.verbose {
        // Validation runs only: the leading `!` tells `vu.csv` to guard unknown columns.
        text.insert(0, '!');
    }
    if let Some(s) = v8::String::new(scope, &text) {
        rv.set(s.into())
    }
}

#[cfg(test)]
mod sleep_tests {
    use super::*;
    #[test]
    fn shaped_sleep_uses_the_native_seeded_distributions() {
        for (source, native) in [
            (
                r#"{"random":{"min":"1ms","max":"30ms"}}"#,
                crate::program::Delay::Random(Duration::from_millis(1), Duration::from_millis(30)),
            ),
            (
                r#"{"gaussian":{"min":"1ms","max":"30ms"}}"#,
                crate::program::Delay::Gaussian(
                    Duration::from_millis(1),
                    Duration::from_millis(30),
                ),
            ),
        ] {
            let decoded = decode_sleep(source).unwrap();
            let mut actual = fastrand::Rng::with_seed(8675309);
            let mut expected = fastrand::Rng::with_seed(8675309);
            for _ in 0..256 {
                assert_eq!(decoded.pick(&mut actual), native.pick(&mut expected));
            }
        }
    }
    #[test]
    fn compound_sleep_strings_use_native_duration_parsing() {
        let delay = decode_sleep(r#""1m30s""#).unwrap();
        assert_eq!(
            delay.pick(&mut fastrand::Rng::with_seed(1)),
            Duration::from_secs(90)
        );
    }
    #[test]
    fn malformed_sleep_ranges_fail_before_queueing() {
        for source in [
            r#"{"random":{"min":"2s","max":"1s"}}"#,
            r#"{"gaussian":{"min":"2s","max":"1s"}}"#,
            r#"{"random":{"min":"1s","max":"2s","extra":1}}"#,
            r#""10000000000000000000s""#,
            "123",
        ] {
            assert!(decode_sleep(source).is_err(), "accepted {source}");
        }
    }
}

#[cfg(test)]
mod header_tests {
    use super::FlatHeaders;
    /// A handle's copied headers answer as `HeaderMap::get` and `HeaderValue::to_str` did.
    #[test]
    fn flat_headers_read_like_the_header_map() {
        let mut map = http::HeaderMap::new();
        map.append("x-multi", "a".parse().unwrap());
        map.insert("content-type", "application/json".parse().unwrap());
        map.append("x-multi", "b".parse().unwrap());
        map.insert(
            "x-binary",
            http::HeaderValue::from_bytes(b"caf\xe9").unwrap(),
        );
        map.insert("x-tab", "a\tb".parse().unwrap());
        map.insert("x-empty", "".parse().unwrap());
        let flat = FlatHeaders::new(&map);
        for name in [
            "x-multi",
            "X-Multi",
            "content-type",
            "Content-Type",
            "x-binary",
            "x-tab",
            "x-empty",
            "absent",
            "",
            "x multi",
            "x-multi ",
        ] {
            assert_eq!(
                flat.get(name),
                map.get(name).and_then(|v| v.to_str().ok()),
                "{name}"
            );
        }
        assert_eq!(flat.get("X-MULTI"), Some("a"));
    }
}

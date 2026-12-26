//! Async flow host bridge. Payloads stay native until a response field is read.
use super::*;
use bytes::Bytes;
use std::time::Duration;

mod browser;
mod control;
mod csv_data;
mod engine;
mod request;
mod response;
mod sockets;

pub(super) use browser::{
    browser_action_callback, browser_adopt_callback, browser_capture_callback,
    browser_closed_callback, browser_connect_callback, browser_console_callback,
    browser_deadline_callback, browser_drain_callback, browser_frame_callback,
    browser_long_frame_callback, browser_mark_callback, browser_metrics_callback,
    browser_network_callback, browser_now_callback, browser_options_callback,
    browser_read_file_callback, browser_samples_callback, browser_send_callback,
    browser_shots_callback, browser_socket_callback, browser_stats_callback,
    browser_tx_end_callback, browser_tx_mark_callback, browser_url_pattern_callback,
    browser_wait_callback,
};
pub(super) use control::{
    background_callback, background_control_callback, custom_metric_callback, drain_callback,
    policy_callback, retry_begin_callback, retry_end_callback, sleep_callback, stop_callback,
    track_callback, tx_begin_callback, tx_end_callback, tx_finish_callback, tx_wait_callback,
};
pub(super) use csv_data::{CsvData, csv_callback};
pub(super) use engine::{current_user, global_function};
pub(super) use request::send_callback;
use response::ResponseEntry;
pub(super) use response::read_callback;
pub use response::{FlatHeaders, HttpRequestSnapshot, NativeResponse};
pub(super) use sockets::{
    socket_match_callback, sse_callback, udp_callback, udp_control_callback, ws_callback,
};

#[derive(Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct CustomMetricFields {
    pub tags: Option<serde_json::Value>,
    pub metadata: Option<serde_json::Value>,
    pub status: Option<u16>,
    pub error: Option<String>,
    pub latency_ms: f64,
    pub connect_ms: Option<f64>,
    pub sent_bytes: u32,
    pub received_bytes: u32,
}

pub enum MatchProtocol {
    WebSocket,
    Udp,
    Sse,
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
        /// Pre-serialized UTF-8 JSON bytes from V8 `JSON.stringify` for top-level `json`.
        json_body: Option<Bytes>,
        /// Bitmask of response capabilities read by JS (1=body, 2=headers, 4=request, 8=extracted).
        response_mask: u8,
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
    UdpControl {
        resolver: Resolver,
        action: crate::udp::Control,
    },
    Socket {
        resolver: Resolver,
        operation: SocketOperation,
        tx: i32,
        retry: i32,
    },
    SocketMatch {
        protocol: MatchProtocol,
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
        terminal: bool,
        tx: i32,
        resolver: Resolver,
        delay: crate::program::Delay,
    },
    TxBegin {
        tags: Option<String>,
        timing: String,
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
    /// Open the user's WebSocket to its browser server.
    BrowserConnect {
        resolver: Resolver,
    },
    /// The browser pump's wait for messages, its next timer or a closed connection.
    BrowserWait {
        resolver: Resolver,
    },
    /// Requests the user's browser finished: a JSON array of records (`script/browser.js`).
    BrowserSamples {
        records: String,
    },
    /// Transaction `index` ended now, though it still waits for response bodies of its
    /// browser requests.
    BrowserTxMark {
        index: i32,
    },
    /// A validation's page-load mark (`domContentLoaded`, `load`) of the main document that
    /// started in transaction `index`, at `epoch_ms` on the browser's wall clock.
    BrowserMark {
        index: i32,
        name: String,
        epoch_ms: f64,
    },
    /// A validation's browser console entry (`script/browser.js`, as JSON) of what was open in
    /// transaction `index` when it came, or of none (-1).
    BrowserConsole {
        index: i32,
        record: String,
    },
    /// A validation's WebSocket frame or close, or server-sent event (`script/browser.js`, as
    /// JSON), of what was open in transaction `index` when it came, or of none (-1).
    BrowserSocket {
        index: i32,
        record: String,
    },
    /// A validation's filmstrip frame of a page (`script/browser.js`, as JSON), of what was
    /// open in transaction `index` when the page showed it, or of none (-1).
    BrowserFrame {
        index: i32,
        record: String,
    },
    /// A validation's page stats of transaction `index` as it ended (`kind` `browserStats`), or a
    /// long animation frame of a page (`browserLongFrame`) of the innermost transaction open
    /// when the frame started, or of none (-1): `script/browser.js`'s record, as JSON.
    BrowserPageEvent {
        index: i32,
        kind: &'static str,
        record: String,
    },
    /// A completed Playwright call. Only stack positions, never argument values.
    BrowserAction {
        tx: i32,
        retry: i32,
        name: String,
        site: String,
        elapsed: Duration,
        ok: bool,
    },
    /// Page metrics the user's browser finished: a JSON array of records (`script/browser.js`).
    BrowserMetrics {
        records: String,
    },
    /// What transaction `index` reports of the browser as it ends: a failure's error and the
    /// page's URL, a screenshot (`exec/browser_sample.rs`'s `BrowserTxEnd`, as JSON).
    BrowserTxEnd {
        index: i32,
        record: String,
    },
    /// A validation's input the flow read in transaction `index` (-1 for none): a data row
    /// (`source: "data"`) or a secret (`source: "secret"`), as the `inputs` event shows it.
    Inputs {
        index: i32,
        event: serde_json::Map<String, serde_json::Value>,
    },
}
/// Fast non-cryptographic hasher for internal per-flow integer maps.
#[derive(Default, Clone, Copy)]
struct FxBuildHasher;
struct FxHasher(u64);
impl std::hash::BuildHasher for FxBuildHasher {
    type Hasher = FxHasher;
    fn build_hasher(&self) -> Self::Hasher {
        FxHasher(0)
    }
}
impl std::hash::Hasher for FxHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(5) ^ u64::from(b)).wrapping_mul(0x517cc1b727220a95);
        }
    }
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x517cc1b727220a95);
    }
}

#[derive(Default)]
pub struct FlowOps {
    pub ops: RefCell<Vec<Op>>,
    tracked: RefCell<HashMap<i32, Vec<TrackedOperation>>>,
    responses: RefCell<HashMap<u64, ResponseEntry, FxBuildHasher>>,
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
    /// The transaction whose failure the flow's error came out of (its index, the innermost
    /// one), as the glue marks the error when a transaction ends with it: read when the flow
    /// fails, `None` for an error raised outside any transaction or one that is no object.
    pub error_tx: Cell<Option<i32>>,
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

pub enum FlowState {
    Pending,
    Done,
    Failed(String),
}
pub enum Settle {
    Response(v8::Global<v8::Object>),
    /// A registered response whose JavaScript object is made when the promise is settled.
    Native(u64),
    /// A metadata-only HTTP or UDP response whose scalars live directly on the JS handle without
    /// registering a `NativeResponse` entry in `FlowOps::responses`.
    Metadata {
        ok: bool,
        status: u16,
        latency: f64,
        duration: f64,
        size: u64,
    },
    Undefined,
    Text(String),
    Reject(String),
}
fn ops(scope: &mut v8::PinScope) -> Option<&'static FlowOps> {
    let pointer = host::host(scope).flow.get();
    // Set only while entering V8 synchronously; the executor owns the queue for this entry.
    (!pointer.is_null()).then(|| unsafe { &*pointer })
}
/// Queues a validation's `inputs` event of transaction `index` (-1 for none) when a flow is
/// running; the caller checks that the run is a validation.
pub(in crate::script) fn show_inputs(
    scope: &mut v8::PinScope,
    index: i32,
    event: serde_json::Map<String, serde_json::Value>,
) {
    if let Some(ops) = ops(scope) {
        ops.ops.borrow_mut().push(Op::Inputs { index, event });
    }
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

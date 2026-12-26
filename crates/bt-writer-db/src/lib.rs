//! Production writer. Negotiate typed embedded or native binary ingestion
//! before worker handoff. Older services use the binary COPY transport.
//!
//! A positive `BT_DB_CHECKPOINT_REPLAY_BYTES` enables a bounded per-lane
//! journal for a fresh source. This includes encoded embedded batches and
//! requires server support. The journal only survives **server** restarts.
//! An absent or zero setting keeps the default delivery policy.
mod feedback;
mod native;
mod reconcile;
mod replay;
pub use bt_ingest::Batch as TypedBatch;
use bt_live::eprintln;
use native::{Cell, Fields, Pending};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender as Queue, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// PostgreSQL counts time in microseconds from 2000-01-01.
const PG_EPOCH_US: i64 = 946_684_800_000_000;
/// Largest decoded batch the store accepts comfortably.
const MAX_BATCH_BYTES: usize = 4 * 1024 * 1024;
/// The largest base64 screenshot stored; with its row it stays within the store's batch bound
/// (8 MiB compressed, 32 MiB decoded). A larger one is left out and its error row kept.
const MAX_SCREENSHOT_BYTES: usize = 7 * 1024 * 1024;
/// The decoded size of a batch that carries a screenshot (the other tables stay at
/// [`MAX_BATCH_BYTES`]; only a lone oversize screenshot row gets past it).
const SCREENSHOT_BATCH_BYTES: usize = MAX_SCREENSHOT_BYTES + 1024 * 1024;
const COPY_HEADER: [u8; 19] = *b"PGCOPY\n\xff\r\n\0\0\0\0\0\0\0\0\0";

/// In-process access to the same producer routes used by HTTP writers.
pub trait LocalEndpoint: std::fmt::Debug + Send + Sync {
    /// Optional queue gauge for a forwarding endpoint. Charged bytes include
    /// buffered and in-flight data until the store acknowledges it.
    fn queued_bytes(&self) -> Option<Arc<AtomicUsize>> {
        None
    }
    fn retrying(&self) {}
    /// A forwarding endpoint can carry encoded native batches over post()
    /// when the far end advertises native_v1 in its hello reply.
    fn forwards_native(&self) -> bool {
        false
    }
    /// Opt in only if the embedded adapter forwards typed batches.
    fn supports_typed(&self) -> bool {
        false
    }
    fn ingest_typed(
        &self,
        _path: &str,
        _headers: &std::collections::HashMap<String, String>,
        _batch: &TypedBatch,
    ) -> Result<serde_json::Value, String> {
        Err("400 typed endpoint unavailable".into())
    }
    /// Every active worker has handed over its samples through this clock and the
    /// writer has delivered those batches. Later script reports may be backdated.
    fn committed(&self, _through_us: i64) {}
    fn post(
        &self,
        path: &str,
        headers: &std::collections::HashMap<String, String>,
        body: &[u8],
    ) -> Result<serde_json::Value, String>;
}

#[derive(Clone, Debug)]
pub struct Config {
    /// Base URL of the store, for example `http://localhost:8099`.
    pub url: String,
    pub local: Option<Arc<dyn LocalEndpoint>>,
    pub run_id: String,
    /// One to four comma-separated producer tokens assigned to this generator.
    pub token: String,
    pub location: String,
    pub node_name: String,
    /// Store diagnostic rows for failed requests. Counts always include failures.
    pub error_details: bool,
    /// Include failed response bodies in diagnostic rows.
    pub response_bodies: bool,
    /// Memory the writer may hold for rows not yet delivered. A store that stays slower than
    /// the load for longer than this fails the run (default 1 GiB, see [`DEFAULT_QUEUE_BYTES`]).
    pub queue_bytes: usize,
}

impl Config {
    fn uses_wire(&self) -> bool {
        self.local.as_ref().is_none_or(|x| x.forwards_native())
    }
}

/// Default for [`Config::queue_bytes`].
pub const DEFAULT_QUEUE_BYTES: usize = 1024 * 1024 * 1024;

/// Embedded runs reserve all eligible source identities up front. Cloud
/// producers instead use only the identities assigned by the controller.
pub fn standalone_lane_count() -> Result<usize, String> {
    Ok(native::fixed_width()?.unwrap_or_else(native::core_limit))
}

fn lane_tokens(value: &str) -> Result<Vec<&str>, String> {
    let mut tokens = Vec::new();
    for token in value.split(',').map(str::trim) {
        if token.is_empty() || tokens.contains(&token) || tokens.len() == 4 {
            return Err(
                "expected one to four distinct, nonempty BreakTest DB producer tokens".into(),
            );
        }
        tokens.push(token);
    }
    Ok(tokens)
}

pub fn pg_micros(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .map(|d| d.as_micros() as i64)
        .unwrap_or(0)
        - PG_EPOCH_US
}

/// Sample timestamp precision. COPY uses PostgreSQL microsecond units in both modes.
#[derive(Clone, Copy, Default)]
pub enum TimestampPrecision {
    #[default]
    Milliseconds,
    Microseconds,
}

impl TimestampPrecision {
    fn step_us(self) -> i64 {
        match self {
            Self::Milliseconds => 1000,
            Self::Microseconds => 1,
        }
    }

    fn elapsed_ms(self, elapsed: Duration) -> i32 {
        match self {
            Self::Milliseconds => bt_sink::rounded_millis(elapsed).min(i32::MAX as u128) as i32,
            Self::Microseconds => millis(elapsed),
        }
    }

    fn time(self, at: SystemTime) -> i64 {
        match self {
            Self::Milliseconds => {
                at.duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as i64
                    * 1000
                    - PG_EPOCH_US
            }
            Self::Microseconds => pg_micros(at),
        }
    }
}

fn int32(out: &mut impl Cell, value: i32) {
    out.cell(Some(&value.to_be_bytes()));
}
fn int64(out: &mut impl Cell, value: i64) {
    out.cell(Some(&value.to_be_bytes()));
}
fn boolean(out: &mut impl Cell, value: bool) {
    out.cell(Some(&[value as u8]));
}
fn text(out: &mut impl Cell, value: &[u8]) {
    out.cell(Some(value));
}
fn null(out: &mut impl Cell) {
    out.cell(None);
}

fn millis(duration: Duration) -> i32 {
    duration.as_millis().min(i32::MAX as u128) as i32
}

pub use bt_sink::ErrorDetail;
use bt_sink::{Batch, Handover, Kind, Role, RunInfo, RunSink, Users, Wants, WorkerSink, Written};

pub struct RequestRow<'a> {
    pub end: SystemTime,
    pub transaction: Option<&'a str>,
    pub name: &'a str,
    pub ok: bool,
    pub sent: u64,
    pub received: u64,
    /// The status code, or a short word when there was no response.
    pub code: &'a str,
    pub connect: Option<Duration>,
    pub latency: Duration,
    pub elapsed: Duration,
}

/// The rows one worker thread has produced since it last handed them over.
pub struct Rows {
    run_id: Vec<u8>,
    location: Vec<u8>,
    node: Vec<u8>,
    error_details: bool,
    omit_request_body: bool,
    omit_screenshot: bool,
    response_bodies: bool,
    native: Option<Box<Pending>>,
    missing_native: bool,
    requests: Vec<u8>,
    transactions: Vec<u8>,
    errors: Vec<u8>,
    screenshots: Vec<u8>,
    messages: std::collections::BTreeMap<String, Vec<(i64, u64)>>,
    precision: TimestampPrecision,
    /// Latest time handed out, so the promise "nothing older will follow" holds even if the
    /// wall clock steps back.
    clock: i64,
    /// Custom samples keep their own time, which may be older than what was handed over: a
    /// script reports with a timestamp, and the run withholds its watermark (`RunInfo::
    /// backdated_samples`). Otherwise a custom sample (a browser's page metric) is ordered
    /// like any other row.
    backdated: bool,
}

/// One hand-over from a worker.
pub struct Chunk {
    native: Option<Box<Pending>>,
    missing_native: bool,
    requests: Vec<u8>,
    transactions: Vec<u8>,
    errors: Vec<u8>,
    screenshots: Vec<u8>,
    messages: std::collections::BTreeMap<String, Vec<(i64, u64)>>,
    /// The worker will send no row with a time before this.
    before_us: i64,
}

impl Rows {
    pub fn new(config: &Config) -> Rows {
        Self::with_precision(config, TimestampPrecision::default())
    }

    pub fn with_precision(config: &Config, precision: TimestampPrecision) -> Rows {
        Rows {
            run_id: config.run_id.clone().into_bytes(),
            location: config.location.clone().into_bytes(),
            node: config.node_name.clone().into_bytes(),
            error_details: config.error_details,
            omit_request_body: false,
            omit_screenshot: false,
            response_bodies: config.error_details && config.response_bodies,
            native: None,
            missing_native: false,
            requests: Vec::new(),
            transactions: Vec::new(),
            errors: Vec::new(),
            screenshots: Vec::new(),
            messages: Default::default(),
            precision,
            clock: 0,
            backdated: true,
        }
    }

    /// Whether custom samples keep a time older than what was already handed over.
    pub fn with_backdated(mut self, backdated: bool) -> Rows {
        self.backdated = backdated;
        self
    }

    pub fn records_errors(&self) -> bool {
        self.error_details
    }

    pub fn records_response_bodies(&self) -> bool {
        self.response_bodies
    }

    fn time(&mut self, at: SystemTime) -> i64 {
        self.clock = self.clock.max(self.precision.time(at));
        self.clock
    }

    /// `requests_raw`: time, run_id, location, transaction_name, sampler_name, success,
    /// request_size, response_size, response_code, connect, latency, response_time.
    pub fn request(&mut self, row: &RequestRow, error: Option<&ErrorDetail>) {
        let time = self.time(row.end);
        self.request_at(time, row, error, None);
    }

    /// A script may report its sample after later HTTP requests have completed: with
    /// backdated samples it keeps its time; otherwise it is never older than a row already
    /// handed over (the store refuses a time before its watermark).
    pub fn custom_metric(&mut self, row: &RequestRow, error: Option<&ErrorDetail>) {
        let time = if self.backdated {
            self.precision.time(row.end)
        } else {
            self.time(row.end)
        };
        self.request_at(time, row, error, None);
    }

    fn request_at(
        &mut self,
        time: i64,
        row: &RequestRow,
        error: Option<&ErrorDetail>,
        labels: Option<&Arc<bt_sink::Labels>>,
    ) {
        if let Some(native) = &mut self.native {
            if let Some(labels) = labels {
                native.tagged_request(
                    &self.run_id,
                    &self.location,
                    time,
                    row,
                    self.precision,
                    labels,
                );
            } else {
                native.request(&self.run_id, &self.location, time, row, self.precision);
            }
        } else if labels.is_some() {
            self.missing_native = true;
            return;
        } else {
            let out = &mut self.requests;
            out.extend_from_slice(&12i16.to_be_bytes());
            int64(out, time);
            text(out, &self.run_id);
            text(out, &self.location);
            match row.transaction {
                Some(name) => text(out, name.as_bytes()),
                None => null(out),
            }
            text(out, row.name.as_bytes());
            boolean(out, row.ok);
            int32(out, row.sent.min(i32::MAX as u64) as i32);
            int32(out, row.received.min(i32::MAX as u64) as i32);
            text(out, row.code.as_bytes());
            match row.connect {
                Some(connect) => int32(out, millis(connect)),
                None => null(out),
            }
            int32(out, millis(row.latency));
            int32(out, self.precision.elapsed_ms(row.elapsed));
        }
        self.diagnostic_at(time, row, error);
    }

    /// Attach a stored failure without adding a request to the throughput series.
    pub fn diagnostic(&mut self, row: &RequestRow, detail: &ErrorDetail) {
        self.diagnostic_at(self.precision.time(row.end), row, Some(detail));
    }

    fn diagnostic_at(&mut self, time: i64, row: &RequestRow, error: Option<&ErrorDetail>) {
        let Some(error) = error.filter(|_| self.error_details) else {
            return;
        };
        // `requests_error`: time, run_id, location, node_name, transaction_name, sampler_name,
        // response_code, response_time, connection_time, url, assertions, response_message,
        // request_headers, response_headers, response_data, id.
        let out = &mut Fields::new(
            &mut self.errors,
            self.native.as_deref_mut(),
            "requests_error",
            16,
        );
        int64(out, time);
        text(out, &self.run_id);
        text(out, &self.location);
        text(out, &self.node);
        match row.transaction {
            Some(name) => text(out, name.as_bytes()),
            None => null(out),
        }
        text(out, row.name.as_bytes());
        text(out, row.code.as_bytes());
        int32(out, self.precision.elapsed_ms(row.elapsed));
        match row.connect {
            Some(connect) => int32(out, millis(connect)),
            None => null(out),
        }
        text(out, error.url.as_bytes());
        text(out, error.assertions.as_bytes());
        text(out, error.message.as_bytes());
        match error
            .request_body
            .filter(|body| !self.omit_request_body && !body.is_empty())
        {
            Some(body) => {
                let gap = if error.request_headers.ends_with('\n') {
                    "\n"
                } else {
                    "\n\n"
                };
                text(
                    out,
                    format!("{}{gap}{body}", error.request_headers).as_bytes(),
                );
            }
            None => text(out, error.request_headers.as_bytes()),
        }
        text(out, error.response_headers.as_bytes());
        match error.response_body {
            Some(body) if self.response_bodies => text(out, body.as_bytes()),
            _ => text(out, b"null"),
        }
        text(out, &uuid_v7(time));
    }

    /// `transactions`: time, run_id, location, transaction_name, success, request_size,
    /// response_size, response_time.
    pub fn transaction(
        &mut self,
        end: SystemTime,
        name: &str,
        ok: bool,
        sent: u64,
        received: u64,
        elapsed: Duration,
    ) {
        self.transaction_with_tags(end, name, ok, sent, received, elapsed, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn transaction_with_tags(
        &mut self,
        end: SystemTime,
        name: &str,
        ok: bool,
        sent: u64,
        received: u64,
        elapsed: Duration,
        labels: Option<&bt_sink::Labels>,
    ) {
        let time = self.time(end);
        if labels.is_some() && self.native.is_none() {
            self.missing_native = true;
            return;
        }
        let (table, n) = if labels.is_some() {
            ("tagged_transactions", 9)
        } else {
            ("transactions", 8)
        };
        let out = &mut Fields::new(&mut self.transactions, self.native.as_deref_mut(), table, n);
        int64(out, time);
        text(out, &self.run_id);
        text(out, &self.location);
        text(out, name.as_bytes());
        boolean(out, ok);
        int32(out, sent.min(i32::MAX as u64) as i32);
        int32(out, received.min(i32::MAX as u64) as i32);
        int32(out, self.precision.elapsed_ms(elapsed));
        if let Some(labels) = labels {
            text(
                out,
                &serde_json::to_vec(&labels.tags).expect("tag pairs serialize"),
            );
        }
    }

    /// The error of a failed browser transaction, beside its `transactions` row: one
    /// `requests_error` row named by the error's first line, under the transaction's name,
    /// whose `response_data` is the SHA-256 (lowercase hex) of the base64 screenshot. The
    /// screenshot goes into `browser_screenshots` (time, run_id, screenshot_hash, mime_type,
    /// data), ahead of the error row. Without a screenshot, or with one over 7 MiB of base64,
    /// `response_data` is the text `null`. Empty columns are NULL, `response_time` included.
    fn browser_error(&mut self, row: &bt_sink::Row<'_>, detail: &ErrorDetail) {
        if !self.error_details {
            return;
        }
        let time = self.time(row.end);
        let screenshot = detail.screenshot.filter(|s| {
            !self.omit_screenshot && !s.data.is_empty() && s.data.len() <= MAX_SCREENSHOT_BYTES
        });
        let hash = screenshot.map(|s| {
            use sha2::{Digest, Sha256};
            let mut hex = String::with_capacity(64);
            for byte in Sha256::digest(s.data.as_bytes()) {
                hex.push_str(&format!("{byte:02x}"));
            }
            hex
        });
        if let (Some(shot), Some(hash)) = (screenshot, &hash) {
            let out = &mut Fields::new(
                &mut self.screenshots,
                self.native.as_deref_mut(),
                "browser_screenshots",
                5,
            );
            int64(out, time);
            text(out, &self.run_id);
            text(out, hash.as_bytes());
            text(out, shot.mime_type.as_bytes());
            text(out, shot.data.as_bytes());
        }
        // The first line of the message, as the row's short name (at most 64 bytes).
        let line = detail.message.lines().next().unwrap_or("").trim();
        let mut cut = line.len().min(64);
        while !line.is_char_boundary(cut) {
            cut -= 1;
        }
        let label = if cut == 0 {
            "browser error"
        } else {
            &line[..cut]
        };
        let optional = |out: &mut Fields, value: &str| {
            if value.is_empty() {
                null(out)
            } else {
                text(out, value.as_bytes())
            }
        };
        let out = &mut Fields::new(
            &mut self.errors,
            self.native.as_deref_mut(),
            "requests_error",
            16,
        );
        int64(out, time);
        text(out, &self.run_id);
        text(out, &self.location);
        text(out, &self.node);
        text(out, row.name.as_bytes());
        text(out, label.as_bytes());
        null(out); // response_code
        null(out); // response_time
        null(out); // connection_time
        optional(out, detail.url);
        optional(out, detail.assertions);
        text(out, detail.message.as_bytes());
        optional(out, detail.request_headers);
        optional(out, detail.response_headers);
        text(out, hash.as_deref().unwrap_or("null").as_bytes());
        text(out, &uuid_v7(time));
    }

    /// Encodes one result of the engine.
    pub fn add(&mut self, row: &bt_sink::Row<'_>) {
        match row.kind {
            // Count by stream and second within each worker batch. Writing arrivals to requests_raw
            // would add zeroes to pooled response times and inflate request rates.
            Kind::Message => {
                let time = self.time(row.end);
                let counters = match self.messages.get_mut(row.name) {
                    Some(counters) => counters,
                    None => self.messages.entry(row.name.to_owned()).or_default(),
                };
                if let Some((at, count)) = counters.last_mut()
                    && *at / 1_000_000 == time / 1_000_000
                {
                    *count += 1;
                } else {
                    counters.push((time, 1));
                }
            }
            Kind::Transaction => {
                self.transaction_with_tags(
                    row.end,
                    row.name,
                    row.ok,
                    row.sent,
                    row.received,
                    row.elapsed,
                    row.labels.map(Arc::as_ref),
                );
                // Only a failed browser transaction has a detail.
                if let Some(detail) = row.detail.filter(|d| d.is_browser() && !row.ok) {
                    self.browser_error(row, detail);
                }
            }
            Kind::Request | Kind::Custom => {
                let mut digits = [0u8; 5];
                let code = if row.kind == Kind::Custom && row.status == 0 {
                    "CUSTOM"
                } else if row.status == 0 && !row.ok {
                    match bt_sink::transport_error_code(row.error.unwrap_or_default()) {
                        code @ ("Read timeout" | "Connection timeout") => code,
                        _ => "error",
                    }
                } else if row.status == 0 {
                    "error"
                } else {
                    status_text(row.status, &mut digits)
                };
                let request = RequestRow {
                    end: row.end,
                    transaction: row.transaction,
                    name: row.name,
                    ok: row.ok,
                    sent: row.sent,
                    received: row.received,
                    code,
                    connect: row.connect,
                    latency: row.latency,
                    elapsed: row.elapsed,
                };
                if row.labels.is_some() {
                    let time = if row.kind == Kind::Custom && self.backdated {
                        self.precision.time(row.end)
                    } else {
                        self.time(row.end)
                    };
                    self.request_at(time, &request, row.detail, row.labels);
                } else if row.kind == Kind::Custom {
                    self.custom_metric(&request, row.detail);
                } else {
                    self.request(&request, row.detail);
                }
            }
        }
    }

    /// Hands over everything recorded so far. Future rows have a time at or after
    /// the returned `before_us`.
    pub fn take(&mut self) -> Chunk {
        self.clock = self.time(SystemTime::now()) + self.precision.step_us();
        self.take_pending()
    }

    /// Hands over the current rows without advancing past the completion times already seen.
    /// A retry may release more completed samples immediately after the first one.
    pub fn take_pending(&mut self) -> Chunk {
        Chunk {
            native: self.native.as_mut().map(std::mem::take),
            missing_native: std::mem::take(&mut self.missing_native),
            requests: std::mem::take(&mut self.requests),
            transactions: std::mem::take(&mut self.transactions),
            errors: std::mem::take(&mut self.errors),
            screenshots: std::mem::take(&mut self.screenshots),
            messages: std::mem::take(&mut self.messages),
            before_us: self.clock,
        }
    }
}

/// A status code as text, without allocating.
fn status_text(status: u16, buffer: &mut [u8; 5]) -> &str {
    let mut at = buffer.len();
    let mut value = status;
    loop {
        at -= 1;
        buffer[at] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    std::str::from_utf8(&buffer[at..]).unwrap_or("0")
}

/// A UUID version 7: time-ordered by the row's time, random otherwise.
fn uuid_v7(pg_us: i64) -> [u8; 16] {
    let unix_ms = ((pg_us + PG_EPOCH_US) / 1000).max(0) as u64;
    let mut bytes = [0u8; 16];
    bytes[..6].copy_from_slice(&unix_ms.to_be_bytes()[2..]);
    bytes[6..].copy_from_slice(&fastrand::u128(..).to_be_bytes()[..10]);
    bytes[6] = (bytes[6] & 0x0f) | 0x70;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    bytes
}

pub enum Message {
    Resource {
        at: SystemTime,
        name: std::borrow::Cow<'static, str>,
        value: f64,
        unit: &'static str,
    },
    /// Rows of one worker. `last` marks the worker's final hand-over.
    Rows {
        worker: usize,
        chunk: Chunk,
        last: bool,
    },
    /// Virtual users at this moment: running now, started in total, finished in total.
    Users {
        at: SystemTime,
        active: i32,
        started: i32,
        finished: i32,
    },
}

#[derive(Default, Debug, Clone)]
pub struct Totals {
    pub batches: u64,
    pub request_rows: u64,
    pub wire_bytes: u64,
    pub retries: u64,
    /// Replayed transmissions count each resend after a server restart, including repeated restarts.
    pub replayed_batches: u64,
    pub replayed_bytes: u64,
    pub replayed_request_rows: u64,
    /// Producer rows verified against durable server receipts. Zero when replay is disabled.
    pub verified_request_rows: u64,
    /// Successful server incarnation changes verified by prefix receipts.
    pub reconciliations: u64,
    /// Checkpoint requests due to a full replay window.
    pub replay_checkpoints: u64,
    /// Sum of the peak retained frame charges on each lane.
    pub replay_peak_bytes: usize,
    /// Native flushes by number of lanes actually carrying data, excluding barriers.
    /// Index zero counts one payload lane, index three counts four.
    pub lane_flushes: [u64; 4],
}

/// Both standalone results and the managed writer use the same compiled-in
/// application definition. Only an old service's precise missing-route
/// response permits a downgrade to the exact original profile.
pub fn provision_run(
    run_id: &str,
    producer_token: &str,
    mut post: impl FnMut(&str, &serde_json::Value) -> Result<(), String>,
) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    const PROFILE: &str = include_str!("run-profile.json");
    let profile: serde_json::Value = serde_json::from_str(PROFILE).map_err(|e| e.to_string())?;
    let mut body = serde_json::json!({"run_id":run_id,"origin_us":pg_micros(SystemTime::now()),
        "source_tokens":lane_tokens(producer_token)?,"profile":profile});
    match post("/profiles/create", &body) {
        Err(e)
            if e == "404 route"
                && format!("{:x}", Sha256::digest(PROFILE.as_bytes()))
                    == "cf07d8506203311113c895a3e89d7a4d715c3211513f2013f0dcf0cdb536345a" =>
        {
            body.as_object_mut().unwrap().remove("profile");
            body["block_seconds"] = profile["settings"]["block_seconds"].clone();
            post("/runs/create", &body)
        }
        result => result,
    }
}

/// Creates a run in the store. Needs the store's admin token; the platform normally does
/// this, a stand-alone run does it itself.
pub fn create_run(
    url: &str,
    admin_token: &str,
    run_id: &str,
    producer_token: &str,
) -> Result<(), String> {
    let agent = agent();
    provision_run(run_id, producer_token, |path, body| {
        let response = agent
            .post(format!("{}{path}", url.trim_end_matches('/')))
            .header("Authorization", format!("Bearer {admin_token}"))
            .header("Content-Type", "application/json")
            .send(body.to_string())
            .map_err(|e| format!("cannot reach BreakTest DB at {url}: {e}"))?;
        let status = response.status().as_u16();
        if status == 200 {
            return Ok(());
        }
        let detail = response.into_body().read_to_string().unwrap_or_default();
        if status == 404
            && serde_json::from_str::<serde_json::Value>(&detail)
                .is_ok_and(|v| v["error"] == "404 route")
        {
            return Err("404 route".into());
        }
        Err(format!(
            "BreakTest DB refused to create run `{run_id}`: {status} {}",
            detail.trim()
        ))
    })
}

fn agent() -> ureq::Agent {
    ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(60)))
            .build(),
    )
}

/// The connection to the store for one source of one run.
struct Lane {
    replay: Option<reconcile::Replay>,
    native: bool,
    native_v2: bool,
    native_plain: bool,
    agent: ureq::Agent,
    config: Config,
    incarnation: String,
    sequence: u64,
    /// Latest watermark the store acknowledged.
    watermark: i64,
    precision: TimestampPrecision,
    totals: Totals,
    state: Arc<State>,
}

#[derive(Clone, Copy)]
struct Delivery<'a> {
    path: &'a str,
    body: &'a [u8],
    content_type: &'a str,
    sequence: u64,
    watermark: Option<i64>,
    typed: Option<&'a TypedBatch>,
}

const DEFERRED_FINISH: &[u8] = br#"{"defer_checkpoint":true}"#;

impl Delivery<'_> {
    fn deferred_finish(self) -> bool {
        self.path == "/finish" && self.body == DEFERRED_FINISH
    }
}

enum Reply {
    Ack(serde_json::Value),
    Conflict(String),
}

impl Lane {
    fn request(
        &self,
        path: &str,
        body: &[u8],
        mut headers: std::collections::HashMap<String, String>,
        typed: Option<&TypedBatch>,
    ) -> Result<(u16, String), String> {
        let route = format!("/runs/{}{path}", self.config.run_id);
        if self.replay.is_some() {
            headers.insert("x-checkpoint-replay".into(), "1".into());
        }
        headers.insert(
            "authorization".into(),
            format!("Bearer {}", self.config.token),
        );
        if let Some(local) = &self.config.local {
            let response = match typed {
                Some(batch) => local.ingest_typed(&route, &headers, batch),
                None => local.post(&route, &headers, body),
            };
            return Ok(match response {
                Ok(value) => (200, value.to_string()),
                Err(error) => (
                    error
                        .split_whitespace()
                        .next()
                        .and_then(|code| code.parse().ok())
                        .unwrap_or(500),
                    error,
                ),
            });
        }
        let mut request = self
            .agent
            .post(format!("{}{route}", self.config.url.trim_end_matches('/')));
        for (key, value) in headers {
            request = request.header(key, value);
        }
        let response = request.send(body).map_err(|e| e.to_string())?;
        Ok((
            response.status().as_u16(),
            response
                .into_body()
                .read_to_string()
                .map_err(|e| e.to_string())?,
        ))
    }

    fn hello_body(&self) -> String {
        let mut body = serde_json::json!({ "source_clock_us": self.precision.time(SystemTime::now()).max(self.watermark), "clock_contract": "sample-end-monotonic-v1" });
        if self.replay.is_some() {
            body["checkpoint_replay"] = true.into();
        }
        body.to_string()
    }

    /// Registers with the store. Returns the highest sequence its last checkpoint covers.
    fn hello(&mut self) -> Result<u64, String> {
        let (status, text) = self
            .request(
                "/hello",
                self.hello_body().as_bytes(),
                [("content-type".into(), "application/json".into())].into(),
                None,
            )
            .map_err(|e| format!("cannot reach BreakTest DB at {}: {e}", self.config.url))?;
        if status != 200 {
            return Err(format!(
                "BreakTest DB refused this run or token: {status} {}",
                text.trim()
            ));
        }
        let reply: serde_json::Value = serde_json::from_str(&text)
            .map_err(|_| "BreakTest DB sent an unreadable reply to hello".to_owned())?;
        self.register(&reply, false)
    }

    fn register(&mut self, reply: &serde_json::Value, finishing: bool) -> Result<u64, String> {
        if reply["sealed"]
            .as_bool()
            .ok_or("invalid sealed flag in BreakTest DB hello")?
            && !(finishing && reply["finished"] == true)
        {
            return Err(format!(
                "run `{}` is already finished in BreakTest DB",
                self.config.run_id
            ));
        }
        let incarnation = reply["incarnation"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("missing incarnation in BreakTest DB hello")?;
        let sequence = reply["accepted_sequence"]
            .as_u64()
            .ok_or("missing accepted sequence in BreakTest DB hello")?;
        let checkpoint = reply["checkpoint_sequence"]
            .as_u64()
            .ok_or("missing checkpoint sequence in BreakTest DB hello")?;
        if let Some(replay) = &mut self.replay {
            self.watermark = replay.hello(reply, sequence, finishing)?;
        }
        self.native_v2 = reply["native_v2"] == true;
        self.native = reply["native_v1"] == true
            && self
                .config
                .local
                .as_ref()
                .is_none_or(|x| x.supports_typed() || x.forwards_native());
        // Old native servers only accept Zstd. Never send plain data to one.
        self.native_plain &= self.native && reply["native_v1_plain"] == true;
        self.incarnation = incarnation.to_owned();
        self.sequence = sequence;
        Ok(checkpoint)
    }

    /// Retry an ambiguous exchange with identical bytes and sequence. A 409
    /// requires the caller to reconcile the lane before sending more data.
    fn exchange(&mut self, request: Delivery<'_>, deadline: Instant) -> Result<Reply, String> {
        let Delivery {
            path,
            body,
            content_type,
            sequence,
            watermark,
            typed,
        } = request;
        let mut attempt = 0u32;
        let mut last = String::new();
        while Instant::now() < deadline {
            let mut headers = std::collections::HashMap::with_capacity(7);
            headers.insert("content-type".into(), content_type.to_owned());
            if path != "/hello" {
                headers.insert("x-incarnation".into(), self.incarnation.clone());
                headers.insert("x-sequence".into(), sequence.to_string());
                headers.insert("x-run-id".into(), self.config.run_id.clone());
            }
            if path == "/ingest/batch" {
                // Both native encodings self-describe compression. Only COPY
                // relies on the transport's Content-Encoding.
                if !matches!(
                    content_type,
                    bt_ingest::CONTENT_TYPE | bt_ingest::CONTENT_TYPE_V2
                ) {
                    headers.insert("content-encoding".into(), "zstd".into());
                }
                if let Some(watermark) = watermark {
                    headers.insert("x-watermark-us".into(), watermark.to_string());
                }
            }
            if attempt > 0
                && let Some(local) = &self.config.local
            {
                local.retrying();
            }
            match self.request(path, body, headers, typed) {
                Err(e) => last = e,
                Ok((200, text)) => {
                    let reply = serde_json::from_str(&text)
                        .map_err(|_| format!("invalid BreakTest DB reply to {path}"))?;
                    return Ok(Reply::Ack(reply));
                }
                Ok((409, text)) => {
                    self.totals.retries += 1;
                    return Ok(Reply::Conflict(text.chars().take(256).collect()));
                }
                Ok((status @ (429 | 500..=599), text)) => {
                    if status == 429 && path == "/ingest/batch" {
                        self.state.feedback.busy();
                    }
                    last = format!("{status} {}", text.trim());
                }
                Ok((status, text)) => {
                    return Err(format!(
                        "BreakTest DB rejected sequence {sequence}: {status} {}",
                        text.chars().take(256).collect::<String>()
                    ));
                }
            }
            self.totals.retries += 1;
            std::thread::sleep(Duration::from_millis((100u64 << attempt.min(4)).min(1000)));
            attempt += 1;
        }
        Err(format!(
            "BreakTest DB did not accept sequence {sequence} within 60 s: {last}"
        ))
    }

    fn acknowledge(
        &mut self,
        request: Delivery<'_>,
        reply: &serde_json::Value,
    ) -> Result<(), String> {
        let Delivery {
            sequence,
            path,
            watermark,
            ..
        } = request;
        let accepted = reply["accepted"]
            .as_u64()
            .or_else(|| reply["accepted_sequence"].as_u64());
        if accepted != Some(sequence) {
            return Err(format!(
                "BreakTest DB acknowledged sequence {accepted:?}, expected {sequence}"
            ));
        }
        if let Some(wanted) = watermark
            && reply["watermark_us"].as_i64().unwrap_or(i64::MIN) < wanted
        {
            return Err("BreakTest DB did not acknowledge the watermark".into());
        }
        if path == "/finish" && reply["finished"] != true {
            return Err("BreakTest DB did not acknowledge the finish barrier".into());
        }
        if let Some(replay) = &mut self.replay {
            replay.ack(request, reply)?;
        }
        if let Some(wanted) = watermark {
            self.watermark = wanted;
        }
        if path == "/ingest/batch" {
            self.state.feedback.observe(reply);
        }
        self.sequence = sequence;
        if path != "/finish" {
            self.state.progress("batch_ack");
        }
        Ok(())
    }

    fn post(
        &mut self,
        path: &str,
        body: &[u8],
        content_type: &str,
        sequence: u64,
        watermark: Option<i64>,
    ) -> Result<(), String> {
        self.deliver(path, body, content_type, sequence, watermark, None, 0)
    }

    fn deliver(
        &mut self,
        path: &str,
        body: &[u8],
        content_type: &str,
        sequence: u64,
        watermark: Option<i64>,
        typed: Option<&TypedBatch>,
        request_rows: u64,
    ) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut request = Delivery {
            path,
            body,
            content_type,
            sequence,
            watermark,
            typed,
        };
        if self.replay.is_some() {
            return self.deliver_replay(request, request_rows, deadline);
        }
        // Compatibility mode only: no retained payloads, keep the legacy
        // rebasing policy after a restart.
        loop {
            let text = match self.exchange(request, deadline)? {
                Reply::Ack(reply) => return self.acknowledge(request, &reply),
                Reply::Conflict(text) => text,
            };
            let before = self.incarnation.clone();
            let checkpoint = self.hello()?;
            let changed = before != self.incarnation;
            let covered = if changed { checkpoint } else { self.sequence };
            if path == "/ingest/batch" && request.sequence <= covered {
                if let Some(wanted) = watermark {
                    self.advance(wanted)?;
                }
                return Ok(());
            }
            if !changed {
                return Err(format!(
                    "BreakTest DB rejected sequence {}: 409 {}",
                    request.sequence,
                    text.trim()
                ));
            }
            request.sequence = self.sequence + u64::from(path == "/ingest/batch");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn advance(&mut self, watermark: i64) -> Result<(), String> {
        let body = serde_json::json!({ "before_us": watermark }).to_string();
        self.post(
            "/watermark",
            body.as_bytes(),
            "application/json",
            self.sequence,
            Some(watermark),
        )
    }

    fn send(&mut self, groups: Vec<Vec<Part>>, watermark: Option<i64>) -> Result<(), String> {
        let watermark = watermark.filter(|w| *w > self.watermark);
        if groups.is_empty()
            && let Some(wanted) = watermark
        {
            self.advance(wanted)?;
        }
        let count = groups.len();
        for (index, group) in groups.into_iter().enumerate() {
            let boundary = format!(
                "pgcopybatch-{}-{:06}",
                pg_micros(SystemTime::now()),
                self.sequence + 1
            );
            let mut raw = Vec::with_capacity(group.iter().map(|(_, rows)| rows.len() + 200).sum());
            for (table, rows) in &group {
                raw.extend_from_slice(format!("--{boundary}\r\nContent-Type: application/octet-stream\r\nX-Table: public.{table}\r\nX-Format: binary\r\nContent-Transfer-Encoding: binary\r\n\r\n").as_bytes());
                raw.extend_from_slice(&COPY_HEADER);
                raw.extend_from_slice(rows);
                raw.extend_from_slice(&(-1i16).to_be_bytes());
                raw.extend_from_slice(b"\r\n");
            }
            raw.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
            let limit = if group
                .iter()
                .any(|(table, _)| *table == "browser_screenshots")
            {
                SCREENSHOT_BATCH_BYTES
            } else {
                MAX_BATCH_BYTES
            };
            if raw.len() > limit {
                return Err("a BreakTest DB row exceeds the decoded batch limit of 4 MiB".into());
            }
            let body = compress(&raw)?;
            let barrier = if index + 1 == count { watermark } else { None };
            let sequence = self.sequence + 1;
            let request_rows = if self.replay.is_some() {
                group
                    .iter()
                    .filter(|(table, _)| *table == "requests_raw")
                    .map(|(_, rows)| count_rows(rows))
                    .sum()
            } else {
                0
            };
            self.deliver(
                "/ingest/batch",
                &body,
                &format!("multipart/mixed; boundary={boundary}"),
                sequence,
                barrier,
                None,
                request_rows,
            )?;
            self.totals.batches += 1;
            self.totals.wire_bytes += body.len() as u64;
        }
        Ok(())
    }
}

/// The store only accepts zstd with a window of at most 256 KB, so a body is compressed as
/// independent frames of that size, one after the other, as the JMeter writer does.
const ZSTD_FRAME: usize = 256 * 1024;

fn compress(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(raw.len() / 4 + 64);
    let mut frames = raw.chunks(ZSTD_FRAME).peekable();
    if frames.peek().is_none() {
        // An empty body still needs one (empty) frame to be valid zstd.
        return zstd::bulk::compress(&[], 1).map_err(|e| format!("cannot compress a batch: {e}"));
    }
    for frame in frames {
        out.extend_from_slice(
            &zstd::bulk::compress(frame, 1).map_err(|e| format!("cannot compress a batch: {e}"))?,
        );
    }
    Ok(out)
}

type Part = (&'static str, Vec<u8>);

/// Leave room for each MIME header and COPY envelope and the closing boundary.
fn batches(parts: Vec<Part>) -> Vec<Vec<Part>> {
    let mut groups = Vec::new();
    let mut group = Vec::new();
    let mut size = 128;
    for piece in split(parts) {
        let charge = piece.1.len() + 256;
        if size + charge > MAX_BATCH_BYTES && !group.is_empty() {
            groups.push(std::mem::take(&mut group));
            size = 128;
        }
        size += charge;
        group.push(piece);
    }
    if !group.is_empty() {
        groups.push(group);
    }
    groups
}

/// Cuts tables that are too large for one batch into pieces at row boundaries.
fn split(parts: Vec<Part>) -> Vec<Part> {
    let cap = MAX_BATCH_BYTES - 1024;
    let mut pieces = Vec::new();
    for (table, rows) in parts {
        if rows.is_empty() {
            continue;
        }
        if rows.len() <= cap && table != "requests_raw" {
            pieces.push((table, rows));
            continue;
        }
        let mut start = 0;
        let mut part_rows = 0;
        let mut at = 0;
        while at < rows.len() {
            let row_start = at;
            let fields = i16::from_be_bytes([rows[at], rows[at + 1]]);
            at += 2;
            for _ in 0..fields {
                let length =
                    i32::from_be_bytes([rows[at], rows[at + 1], rows[at + 2], rows[at + 3]]);
                at += 4 + length.max(0) as usize;
            }
            if row_start > start
                && (at - start > cap || (table == "requests_raw" && part_rows == 20_000))
            {
                pieces.push((table, rows[start..row_start].to_vec()));
                start = row_start;
                part_rows = 0;
            }
            part_rows += 1;
        }
        if start == 0 {
            pieces.push((table, rows));
        } else {
            pieces.push((table, rows[start..].to_vec()));
        }
    }
    pieces
}

struct State {
    warned_tag_count: AtomicBool,
    feedback: feedback::Control,
    /// Byte budget of the queue; the only bound on it, so a send never blocks a worker.
    limit: usize,
    stop: Arc<AtomicBool>,
    queued: Arc<AtomicUsize>,
    failure: Mutex<Option<String>>,
    report_shutdown: bool,
    shutdown_progress: Mutex<Option<u64>>,
}

impl State {
    fn new(stop: Arc<AtomicBool>, limit: usize, report_shutdown: bool) -> Self {
        Self {
            warned_tag_count: AtomicBool::new(false),
            feedback: feedback::Control::default(),
            report_shutdown,
            limit,
            stop,
            queued: Arc::default(),
            failure: Mutex::new(None),
            shutdown_progress: Mutex::new(None),
        }
    }

    fn fail(&self, reason: &str) {
        let mut failure = self.failure.lock().unwrap();
        if failure.is_none() {
            eprintln!("BREAKTEST_DB_FAILED: {reason}");
            *failure = Some(reason.to_owned());
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    fn progress(&self, phase: &str) {
        let mut progress = self.shutdown_progress.lock().unwrap();
        if let Some(value) = progress.as_mut() {
            *value += 1;
            if self.report_shutdown {
                eprintln!("BREAKTEST_DB_SHUTDOWN phase={phase} progress={value}");
            }
        }
    }
}

#[derive(Clone)]
pub struct Sender {
    queue: Queue<Message>,
    state: Arc<State>,
}

impl Message {
    fn charge(&self) -> usize {
        std::mem::size_of::<Self>()
            + match self {
                Message::Rows { chunk, .. } => {
                    chunk.native.as_ref().map_or(0, |p| p.charge())
                        + chunk.requests.capacity()
                        + chunk.transactions.capacity()
                        + chunk.errors.capacity()
                        + chunk.screenshots.capacity()
                        + chunk
                            .messages
                            .iter()
                            .map(|(name, counters)| {
                                name.capacity()
                                    + size_of_val(counters.as_slice())
                                    + size_of::<(String, Vec<(i64, u64)>)>()
                            })
                            .sum::<usize>()
                }
                Message::Users { .. } => 0,
                Message::Resource { name, .. } => name.len(),
            }
    }
}

impl Sender {
    /// A stalled database must neither block a load worker nor silently lose samples.
    pub fn send(&self, message: Message) -> Result<(), String> {
        let charge = message.charge();
        let reserved = self
            .state
            .queued
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                n.checked_add(charge).filter(|&n| n <= self.state.limit)
            });
        if reserved.is_ok() {
            if self.queue.send(message).is_ok() {
                return Ok(());
            }
            self.state.queued.fetch_sub(charge, Ordering::Relaxed);
        }
        let reason = if reserved.is_err() {
            format!(
                "BreakTest DB writer queue is full ({} MiB limit). Results could not be delivered fast enough. Run incomplete.",
                self.state.limit.div_ceil(1024 * 1024)
            )
        } else {
            "BreakTest DB writer queue closed before all results were delivered. Run incomplete."
                .to_string()
        };
        self.state.fail(&reason);
        Err(reason)
    }
}

/// The writer thread and the way to feed it.
pub struct Writer {
    native: bool,
    sender: Sender,
    handle: std::thread::JoinHandle<Result<Totals, String>>,
}

impl Writer {
    /// Register every source before the engine starts its workers. A terminal
    /// delivery error sets `stop` and prevents a successful final barrier.
    pub fn start(config: Config, workers: usize, stop: Arc<AtomicBool>) -> Result<Writer, String> {
        Self::start_with_precision(config, workers, stop, TimestampPrecision::default())
    }

    pub fn start_with_precision(
        config: Config,
        workers: usize,
        stop: Arc<AtomicBool>,
        precision: TimestampPrecision,
    ) -> Result<Writer, String> {
        Self::start_for_run(config, workers, stop, precision, false)
    }

    /// Backdated samples can arrive until the last worker finishes. Send batches as usual,
    /// but only promise a complete time range once all workers have handed over their rows.
    pub fn start_for_run(
        config: Config,
        workers: usize,
        stop: Arc<AtomicBool>,
        precision: TimestampPrecision,
        backdated_samples: bool,
    ) -> Result<Writer, String> {
        Self::open(
            config,
            workers,
            stop,
            precision,
            backdated_samples,
            false,
            None,
        )
    }
    /// Use the transport advertised by all sources. Pair with Writer::worker_rows.
    pub fn negotiated(
        config: Config,
        workers: usize,
        stop: Arc<AtomicBool>,
        precision: TimestampPrecision,
        backdated_samples: bool,
    ) -> Result<Writer, String> {
        Self::open(
            config,
            workers,
            stop,
            precision,
            backdated_samples,
            true,
            None,
        )
    }
    /// Replay a completed run without recording this machine's live resource usage.
    pub fn historical(config: Config, end: SystemTime) -> Result<Self, String> {
        Self::open(
            config,
            1,
            Arc::default(),
            TimestampPrecision::default(),
            true,
            true,
            Some(end),
        )
    }
    pub fn uses_native(&self) -> bool {
        self.native
    }
    pub fn worker_rows(&self, config: &Config, precision: TimestampPrecision) -> Rows {
        let mut rows = Rows::with_precision(config, precision);
        if self.native {
            rows.native = Some(Box::default())
        }
        rows
    }
    fn open(
        config: Config,
        workers: usize,
        stop: Arc<AtomicBool>,
        precision: TimestampPrecision,
        backdated_samples: bool,
        negotiate: bool,
        historical_end: Option<SystemTime>,
    ) -> Result<Writer, String> {
        let mut state = State::new(
            stop,
            config.queue_bytes,
            config.local.is_none() || std::env::var_os("BT_DEBUG_DB_SHUTDOWN").is_some(),
        );
        if let Some(counter) = config
            .local
            .as_ref()
            .and_then(|endpoint| endpoint.queued_bytes())
        {
            state.queued = counter;
        }
        let state = Arc::new(state);
        let fixed = if negotiate {
            native::fixed_width()?
        } else {
            None
        };
        let replay_limit = replay::limit()?;
        let native_plain =
            negotiate && (config.uses_wire() || replay_limit > 0) && native::plain_requested()?;
        let mut lanes = Vec::new();
        for token in lane_tokens(&config.token)? {
            let config = Config {
                token: token.to_owned(),
                ..config.clone()
            };
            let mut lane = Lane {
                replay: (replay_limit > 0).then(|| reconcile::Replay::new(replay_limit)),
                native: false,
                native_v2: false,
                native_plain,
                agent: agent(),
                config,
                incarnation: String::new(),
                sequence: 0,
                watermark: i64::MIN,
                precision,
                totals: Totals::default(),
                state: state.clone(),
            };
            lane.hello()?;
            if let Some(replay) = &lane.replay {
                replay.check_lane(&lanes)?;
            }
            lanes.push(lane);
        }
        let native = negotiate && lanes.iter().all(|l| l.native);
        let lanes_count = lanes.len();
        let (queue, receiver) = channel();
        let sender = Sender {
            queue,
            state: state.clone(),
        };
        let handle = std::thread::Builder::new()
            .name("bt-db-writer".into())
            .spawn(move || {
                let result = pump(
                    &mut lanes,
                    receiver,
                    workers,
                    &state,
                    backdated_samples,
                    historical_end,
                    native.then(|| native::Parallelism::new(lanes_count, fixed)),
                );
                if let Err(message) = &result {
                    state.fail(message);
                }
                result
            })
            .map_err(|e| e.to_string())?;
        Ok(Writer {
            sender,
            handle,
            native,
        })
    }

    pub fn sender(&self) -> Sender {
        self.sender.clone()
    }

    pub fn failed(&self) -> Option<String> {
        self.sender.state.failure.lock().unwrap().clone()
    }

    /// Waits until everything is sent and every source acknowledges its final barrier.
    pub fn finish(self) -> Result<Totals, String> {
        *self.sender.state.shutdown_progress.lock().unwrap() = Some(0);
        self.sender.state.progress("teardown");
        drop(self.sender);
        self.handle
            .join()
            .map_err(|_| "the BreakTest DB writer thread failed".to_owned())?
    }
}

/// Results to BreakTest DB: a remote store, or this machine's own through
/// [`Config::local`].
pub struct Sink {
    config: Config,
    mirror: Option<MirrorCapture>,
}

#[derive(Clone, Copy)]
pub struct MirrorCapture {
    pub request_bodies: bool,
    pub screenshots: bool,
}

impl Sink {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            mirror: None,
        }
    }

    pub fn mirror(config: Config, capture: MirrorCapture) -> Self {
        Self {
            config,
            mirror: Some(capture),
        }
    }
}

impl bt_sink::Sink for Sink {
    fn role(&self) -> Role {
        if self.mirror.is_some() {
            return Role::Mirror;
        }
        Role::Database {
            local: self.config.local.is_some(),
        }
    }
    fn wants(&self) -> Wants {
        Wants {
            error_details: self.config.error_details,
            response_bodies: self.config.error_details && self.config.response_bodies,
        }
    }
    /// Registers every source, so a wrong URL or token stops the run before any load.
    fn start(&self, run: &RunInfo) -> Result<Box<dyn RunSink>, String> {
        let precision = match run.precision {
            bt_sink::Precision::Milliseconds => TimestampPrecision::Milliseconds,
            bt_sink::Precision::Microseconds => TimestampPrecision::Microseconds,
        };
        let writer = Writer::negotiated(
            self.config.clone(),
            run.workers,
            run.stop.clone(),
            precision,
            run.backdated_samples,
        )?;
        Ok(Box::new(Started {
            mirror: self.mirror,
            writer,
            config: self.config.clone(),
            precision,
            backdated: run.backdated_samples,
        }))
    }
}

struct Started {
    mirror: Option<MirrorCapture>,
    writer: Writer,
    config: Config,
    precision: TimestampPrecision,
    backdated: bool,
}

impl RunSink for Started {
    fn worker(&self, index: usize) -> Box<dyn WorkerSink> {
        let mut rows = self
            .writer
            .worker_rows(&self.config, self.precision)
            .with_backdated(self.backdated);
        if let Some(capture) = self.mirror {
            rows.omit_request_body = !capture.request_bodies;
            rows.omit_screenshot = !capture.screenshots;
        }
        Box::new(WorkerRows {
            index,
            rows,
            sender: self.writer.sender(),
        })
    }
    fn resource(&self, at: SystemTime, name: &'static str, value: f64, unit: &'static str) {
        let _ = self.writer.sender.send(Message::Resource {
            at,
            name: name.into(),
            value,
            unit,
        });
    }
    fn users(&self, users: Users) {
        let _ = self.writer.sender.send(Message::Users {
            at: users.at,
            active: users.active,
            started: users.started,
            finished: users.finished,
        });
    }
    fn finish(self: Box<Self>) -> Result<Written, String> {
        self.writer.finish().map(|totals| Written {
            rows: totals.request_rows,
            batches: totals.batches,
            wire_bytes: totals.wire_bytes,
            retries: totals.retries,
        })
    }
}

/// One worker's rows, encoded on its thread when it hands over a batch.
struct WorkerRows {
    index: usize,
    rows: Rows,
    sender: Sender,
}

impl WorkerSink for WorkerRows {
    fn hand_over(&mut self, batch: &Batch, handover: Handover) {
        batch.for_each(|row| self.rows.add(row));
        let chunk = match handover {
            Handover::FirstRequest | Handover::Capacity => self.rows.take_pending(),
            Handover::Periodic | Handover::Last => self.rows.take(),
        };
        let _ = self.sender.send(Message::Rows {
            worker: self.index,
            chunk,
            last: handover == Handover::Last,
        });
    }
}

fn flush(
    lanes: &mut [Lane],
    next: &mut usize,
    parts: Vec<Part>,
    watermark: Option<i64>,
) -> Result<(), String> {
    let groups = batches(parts);
    if lanes.len() == 1 {
        return lanes[0].send(groups, watermark);
    }
    let mut assigned = vec![Vec::new(); lanes.len()];
    for group in groups {
        assigned[*next].push(group);
        *next = (*next + 1) % lanes.len();
    }
    // One ordered stream per source. Idle lanes must also advance for the store
    // to certify a second across all sources.
    std::thread::scope(|scope| {
        let sends: Vec<_> = lanes
            .iter_mut()
            .zip(assigned)
            .map(|(lane, groups)| scope.spawn(move || lane.send(groups, watermark)))
            .collect();
        for send in sends {
            send.join()
                .map_err(|_| "BreakTest DB lane thread failed")??;
        }
        Ok(())
    })
}

// A small generator may take a full second to fill a batch. One such
// generator holds back the stable window for the whole run. Bound the
// wait from the first pending request, without adding idle heartbeats or
// accelerating a writer that already has a full batch in flight.
fn live_deadline(deadline: Instant, now: Instant, in_flight: usize) -> Instant {
    if in_flight >= MAX_BATCH_BYTES {
        deadline
    } else {
        deadline.min(now + Duration::from_millis(160))
    }
}

fn pump(
    lanes: &mut [Lane],
    receiver: Receiver<Message>,
    workers: usize,
    state: &State,
    backdated_samples: bool,
    historical_end: Option<SystemTime>,
    parallelism: Option<native::Parallelism>,
) -> Result<Totals, String> {
    if let Some(reason) = state.failure.lock().unwrap().clone() {
        return Err(reason);
    }
    let first = lanes.first().ok_or("missing storage source")?;
    let config = first.config.clone();
    let precision = first.precision;
    let mut promised_watermark = first.watermark;
    let native = parallelism.is_some();
    let mut stream = |copy_lanes: &mut [Lane],
                      pipeline: Option<native::Pipeline>|
     -> Result<Totals, String> {
        let mut pending = parallelism.as_ref().map(|_| Pending::default());
        let mut lane_flushes = [0; 4];
        let mut next_lane = 0;
        let mut buffered = 0;
        let mut request_rows = 0;
        // The engine sends its baseline before workers start. Subsequent user rows
        // are in event-time order, even when a delayed reporter sends several at once.
        let mut users_through = None;
        let mut published_users = false;
        let mut published_active_user = false;
        let mut requests = Vec::new();
        let mut transactions = Vec::new();
        let mut errors = Vec::new();
        let mut screenshots = Vec::new();
        let mut users = Vec::new();
        let mut runtime = Vec::new();
        let mut last_runtime_sample = None;
        // Per worker: the time before which it will send nothing more; `None` until it reported.
        let mut promised: Vec<Option<i64>> = vec![None; workers];
        let mut finished = vec![false; workers];
        let mut next_flush = Instant::now() + Duration::from_secs(1);
        let mut open = true;
        while open {
            // Beyond the regular threshold, only drain handoffs already in the
            // channel. Never wait for another worker just to fill a spare lane.
            let timeout = if buffered >= MAX_BATCH_BYTES {
                Duration::ZERO
            } else {
                next_flush.saturating_duration_since(Instant::now())
            };
            let received = receiver.recv_timeout(timeout);
            let got_message = received.is_ok();
            if let Some(reason) = state.failure.lock().unwrap().as_ref() {
                return Err(reason.clone());
            }
            if let Ok(message) = &received {
                buffered += message.charge();
            }
            let previous_rows = request_rows;
            let first_active = !published_active_user
                && matches!(&received, Ok(Message::Users { active, .. }) if *active > 0);
            let first_users = !published_users && matches!(&received, Ok(Message::Users { .. }));
            published_users |= first_users;
            published_active_user |= first_active;
            let startup_users = first_users || first_active;
            match received {
                Ok(Message::Rows {
                    worker,
                    chunk,
                    last,
                }) => {
                    if chunk.missing_native {
                        return Err(
                            "Request tags and metadata require a native_v2 BreakTest DB writer"
                                .into(),
                        );
                    }
                    match (pending.as_mut(), chunk.native) {
                        (Some(p), Some(data)) => request_rows += p.merge(*data),
                        (None, None) => request_rows += count_rows(&chunk.requests),
                        _ => return Err("BreakTest DB worker and writer transport mismatch".into()),
                    }
                    for (name, counters) in chunk.messages {
                        for (time, count) in counters {
                            runtime_row(
                                pending.as_mut(),
                                &mut runtime,
                                &config,
                                time,
                                "incoming_messages",
                                count as f64,
                                ("messages", &name),
                            );
                        }
                    }
                    requests.extend_from_slice(&chunk.requests);
                    transactions.extend_from_slice(&chunk.transactions);
                    errors.extend_from_slice(&chunk.errors);
                    screenshots.extend_from_slice(&chunk.screenshots);
                    promised[worker] = Some(chunk.before_us);
                    finished[worker] |= last;
                }
                Ok(Message::Resource {
                    at,
                    name,
                    value,
                    unit,
                }) => {
                    let time = precision.time(at).max(promised_watermark);
                    runtime_row(
                        pending.as_mut(),
                        &mut runtime,
                        &config,
                        time,
                        &name,
                        value,
                        (unit, "bt-writer-db"),
                    );
                }
                Ok(Message::Users {
                    at,
                    active,
                    started,
                    finished,
                }) => {
                    // `virtual_users`: time, run_id, location, node_name, active, started, finished.
                    let users = &mut Fields::new(&mut users, pending.as_mut(), "virtual_users", 7);
                    let time = precision.time(at);
                    users_through = Some(time);
                    int64(users, time);
                    text(users, config.run_id.as_bytes());
                    text(users, config.location.as_bytes());
                    text(users, config.node_name.as_bytes());
                    int32(users, active);
                    int32(users, started);
                    int32(users, finished);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => open = false,
            }
            let first_requests = previous_rows == 0 && request_rows != 0;
            // queued includes this flush until all its acknowledgements arrive.
            let queued = state.queued.load(Ordering::Relaxed);
            let width = parallelism
                .as_ref()
                .map_or(1, |p| p.width(queued, &state.feedback));
            let now = Instant::now();
            if native
                && !backdated_samples
                && !first_requests
                && buffered < MAX_BATCH_BYTES
                && request_rows > previous_rows
            {
                next_flush = live_deadline(next_flush, now, queued.saturating_sub(buffered));
            }
            if open
                && !startup_users
                && !first_requests
                && now < next_flush
                && (buffered < MAX_BATCH_BYTES
                    || (got_message
                        && buffered < MAX_BATCH_BYTES * width
                        && pending.as_ref().is_some_and(|p| p.group_count() < width)))
            {
                continue;
            }
            // Publish startup measurements immediately and preserve the regular flush deadline.
            if !(startup_users || first_requests) || now >= next_flush {
                next_flush = now + Duration::from_secs(1);
            }
            // Complete up to the earliest promise of the workers still running. At the very end
            // everything is complete up to now.
            let running: Vec<Option<i64>> = promised
                .iter()
                .zip(&finished)
                .filter(|(_, done)| !**done)
                .map(|(p, _)| *p)
                .collect();
            let drained = !open || running.is_empty();
            let handover = if drained {
                Some(precision.time(historical_end.unwrap_or_else(SystemTime::now)))
            } else {
                running.into_iter().min().flatten()
            };
            // Worker completion does not close the VU stream. Only disconnect means
            // the final reporter rows have also arrived.
            let handover = handover.map(|worker_time| match users_through {
                Some(vu_time) if open => worker_time.min(vu_time),
                _ => worker_time,
            });
            let watermark = handover.filter(|_| drained || !backdated_samples);
            if historical_end.is_none()
                && last_runtime_sample
                    .is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(1))
            {
                let time = precision.time(SystemTime::now()).max(promised_watermark);
                runtime_metrics(pending.as_mut(), &mut runtime, &config, time);
                last_runtime_sample = Some(Instant::now());
            }
            let parts = vec![
                ("runtime_metrics", std::mem::take(&mut runtime)),
                ("requests_raw", std::mem::take(&mut requests)),
                // A screenshot goes ahead of the error row that refers to it.
                ("browser_screenshots", std::mem::take(&mut screenshots)),
                ("requests_error", std::mem::take(&mut errors)),
                ("transactions", std::mem::take(&mut transactions)),
                ("virtual_users", std::mem::take(&mut users)),
            ];
            if !open {
                if finished.contains(&false) || state.shutdown_progress.lock().unwrap().is_none() {
                    return Err("BreakTest DB writer closed before all workers finished".into());
                }
                state.progress("final_flush");
            }
            if let Some(p) = pending.as_mut() {
                let used = p.group_count().min(width);
                pipeline.as_ref().unwrap().enqueue(
                    width,
                    p.take(),
                    watermark,
                    handover,
                    buffered,
                    !open,
                )?;
                if let Some(t) = watermark {
                    promised_watermark = promised_watermark.max(t);
                }
                if used > 0 {
                    lane_flushes[used - 1] += 1;
                }
            } else {
                flush(copy_lanes, &mut next_lane, parts, watermark)?;
                promised_watermark = copy_lanes[0].watermark;
                if let (Some(local), Some(through)) = (&config.local, handover) {
                    local.committed(through);
                }
                state.queued.fetch_sub(buffered, Ordering::Relaxed);
            }
            buffered = 0;
        }
        Ok(Totals {
            request_rows,
            lane_flushes,
            ..Default::default()
        })
    };
    let mut totals = if native {
        native::Pipeline::run(lanes, |pipeline| stream(&mut [], Some(pipeline)))?
    } else {
        stream(lanes, None)?
    };
    state.progress("finish");
    finish_lanes(lanes)?;
    let replay_enabled = lanes[0].replay.is_some();
    for lane in lanes.iter() {
        if let Some(replay) = &lane.replay {
            totals.verified_request_rows += replay.verified_request_rows;
        }
        totals.batches += lane.totals.batches;
        totals.wire_bytes += lane.totals.wire_bytes;
        totals.retries += lane.totals.retries;
        totals.replayed_batches += lane.totals.replayed_batches;
        totals.replayed_request_rows += lane.totals.replayed_request_rows;
        totals.replayed_bytes += lane.totals.replayed_bytes;
        totals.reconciliations += lane.totals.reconciliations;
        totals.replay_peak_bytes += lane.totals.replay_peak_bytes;
        totals.replay_checkpoints += lane.totals.replay_checkpoints;
    }
    if replay_enabled {
        if totals.verified_request_rows != totals.request_rows {
            return Err(format!(
                "checkpoint replay verified {} request rows, expected {}",
                totals.verified_request_rows, totals.request_rows
            ));
        }
        eprintln!(
            "BREAKTEST_DB_REPLAY sequences={:?} verified_request_rows={} reconciliations={} replayed_batches={} replayed_request_rows={} replayed_bytes={} replay_peak_bytes={} replay_checkpoints={}",
            lanes.iter().map(|lane| lane.sequence).collect::<Vec<_>>(),
            totals.verified_request_rows,
            totals.reconciliations,
            totals.replayed_batches,
            totals.replayed_request_rows,
            totals.replayed_bytes,
            totals.replay_peak_bytes,
            totals.replay_checkpoints
        );
    }
    state.progress("complete");
    Ok(totals)
}

/// A synchronous finish checkpoints the whole run. Stage earlier sources
/// first so that one publication can cover them all, then require a durable
/// confirmation from every source. A restart can undo an unconfirmed stage.
fn finish_lanes(lanes: &mut [Lane]) -> Result<(), String> {
    let defer = lanes.len() > 1
        && lanes
            .iter()
            .all(|lane| lane.replay.as_ref().is_some_and(|r| r.deferred_finish));
    let (staged, immediate) = lanes.split_at_mut(if defer { lanes.len() - 1 } else { 0 });
    for lane in staged.iter_mut() {
        lane.post(
            "/finish",
            DEFERRED_FINISH,
            "application/json",
            lane.sequence,
            None,
        )?;
    }
    for lane in immediate.iter_mut().chain(staged) {
        lane.post(
            "/finish",
            b"",
            "application/octet-stream",
            lane.sequence,
            None,
        )?;
        lane.state.progress("finish_ack");
    }
    Ok(())
}

/// Native process counters in the store's nine-column runtime_metrics schema.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn runtime_metrics(
    mut pending: Option<&mut Pending>,
    rows: &mut Vec<u8>,
    config: &Config,
    time: i64,
) {
    let mut usage = std::mem::MaybeUninit::uninit();
    // SAFETY: getrusage initializes the entire rusage on success.
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
        return;
    }
    let usage = unsafe { usage.assume_init() };
    let seconds = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    let cpu = seconds(usage.ru_utime) + seconds(usage.ru_stime);
    // macOS reports bytes and Linux reports KiB.
    let peak_bytes = usage.ru_maxrss as f64
        * if cfg!(target_os = "linux") {
            1024.0
        } else {
            1.0
        };
    for (name, value, unit) in [
        ("process_cpu_seconds", cpu, "s"),
        ("process_peak_rss_bytes", peak_bytes, "bytes"),
    ] {
        runtime_row(
            pending.as_deref_mut(),
            rows,
            config,
            time,
            name,
            value,
            (unit, "bt-writer-db"),
        );
    }
}

fn runtime_row(
    pending: Option<&mut Pending>,
    rows: &mut Vec<u8>,
    config: &Config,
    time: i64,
    name: &str,
    value: f64,
    (unit, source): (&str, &str),
) {
    let rows = &mut Fields::new(rows, pending, "runtime_metrics", 9);
    int64(rows, time);
    text(rows, config.run_id.as_bytes());
    text(rows, config.location.as_bytes());
    text(rows, config.node_name.as_bytes());
    text(rows, b"breaktest");
    text(rows, name.as_bytes());
    text(rows, &value.to_be_bytes());
    text(rows, unit.as_bytes());
    text(rows, source.as_bytes());
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn runtime_metrics(_: Option<&mut Pending>, _: &mut Vec<u8>, _: &Config, _: i64) {}

fn count_rows(rows: &[u8]) -> u64 {
    let mut at = 0;
    let mut count = 0;
    while at + 2 <= rows.len() {
        let fields = i16::from_be_bytes([rows[at], rows[at + 1]]);
        at += 2;
        for _ in 0..fields {
            let length = i32::from_be_bytes([rows[at], rows[at + 1], rows[at + 2], rows[at + 3]]);
            at += 4 + length.max(0) as usize;
        }
        count += 1;
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_flush_deadline_does_not_slide_or_accelerate_backlog() {
        let start = Instant::now();
        let regular = start + Duration::from_secs(1);
        let short = live_deadline(regular, start, 0);
        assert_eq!(short, start + Duration::from_millis(160));
        assert_eq!(
            live_deadline(short, start + Duration::from_millis(80), 0),
            short
        );
        assert_eq!(live_deadline(regular, start, MAX_BATCH_BYTES), regular);
    }

    fn config() -> Config {
        Config {
            local: None,
            url: "http://localhost:1".into(),
            run_id: "run-1".into(),
            token: "t".repeat(32),
            location: "Local".into(),
            node_name: "node".into(),
            error_details: true,
            response_bodies: false,
            queue_bytes: DEFAULT_QUEUE_BYTES,
        }
    }

    fn sample(rows: &mut Rows, name: &str) {
        let row = RequestRow {
            end: SystemTime::now(),
            transaction: Some("Checkout"),
            name,
            ok: true,
            sent: 120,
            received: 2048,
            code: "200",
            connect: None,
            latency: Duration::from_millis(12),
            elapsed: Duration::from_millis(15),
        };
        rows.request(&row, None);
    }

    #[test]
    fn engine_rows_encode_like_the_direct_calls() {
        let end = UNIX_EPOCH + Duration::from_millis(1_800_000_000_000);
        let engine = |kind, status| bt_sink::Row {
            labels: None,
            kind,
            end,
            name: "pay",
            transaction: Some("Buy"),
            ok: false,
            status,
            elapsed: Duration::from_millis(7),
            latency: Duration::from_millis(2),
            connect: Some(Duration::from_millis(1)),
            sent: 3,
            received: 4,
            error: Some("failed"),
            attempt: None,
            detail: None,
        };
        let direct = |code| RequestRow {
            end,
            transaction: Some("Buy"),
            name: "pay",
            ok: false,
            sent: 3,
            received: 4,
            code,
            connect: Some(Duration::from_millis(1)),
            latency: Duration::from_millis(2),
            elapsed: Duration::from_millis(7),
        };
        for (kind, status, code) in [
            (Kind::Request, 404, "404"),
            (Kind::Request, 0, "error"),
            (Kind::Custom, 0, "CUSTOM"),
            (Kind::Custom, 201, "201"),
        ] {
            let (mut via_engine, mut expected) = (Rows::new(&config()), Rows::new(&config()));
            via_engine.add(&engine(kind, status));
            if kind == Kind::Custom {
                expected.custom_metric(&direct(code), None);
            } else {
                expected.request(&direct(code), None);
            }
            assert_eq!(via_engine.requests, expected.requests, "{code}");
        }
        let (mut via_engine, mut expected) = (Rows::new(&config()), Rows::new(&config()));
        via_engine.add(&engine(Kind::Transaction, 0));
        expected.transaction(end, "pay", false, 3, 4, Duration::from_millis(7));
        assert_eq!(via_engine.transactions, expected.transactions);
        let mut arrival = engine(Kind::Message, 200);
        via_engine.add(&arrival);
        via_engine.add(&arrival);
        arrival.end += Duration::from_secs(1);
        via_engine.add(&arrival);
        let chunk = via_engine.take_pending();
        assert_eq!(
            chunk.messages["pay"]
                .iter()
                .map(|(_, count)| *count)
                .collect::<Vec<_>>(),
            [2, 1]
        );
        assert!(chunk.requests.is_empty());
        assert!(via_engine.messages.is_empty());
        assert!(via_engine.requests.is_empty());
    }

    #[test]
    fn request_row_has_the_layout_the_store_expects() {
        let mut rows = Rows::new(&config());
        sample(&mut rows, "Pay");
        let bytes = &rows.requests;
        assert_eq!(&bytes[..2], &12i16.to_be_bytes());
        // time: length 8; run_id: length 5 "run-1".
        assert_eq!(&bytes[2..6], &8i32.to_be_bytes());
        assert_eq!(&bytes[14..18], &5i32.to_be_bytes());
        assert_eq!(&bytes[18..23], b"run-1");
        assert_eq!(count_rows(bytes), 1);
        // The connect time was not measured: SQL NULL, length -1.
        assert!(bytes.windows(4).any(|w| w == (-1i32).to_be_bytes()));
    }

    #[test]
    fn request_response_time_is_only_the_engine_duration_in_milliseconds() {
        let mut rows = Rows::new(&config());
        rows.request(
            &RequestRow {
                end: SystemTime::now(),
                transaction: None,
                name: "network",
                ok: true,
                sent: 10,
                received: 20,
                code: "200",
                connect: Some(Duration::from_millis(31)),
                latency: Duration::from_millis(42),
                elapsed: Duration::from_micros(1_234_567),
            },
            None,
        );
        let mut at = 2;
        let mut fields = Vec::new();
        for _ in 0..12 {
            let size = i32::from_be_bytes(rows.requests[at..at + 4].try_into().unwrap());
            at += 4;
            let end = at + size.max(0) as usize;
            fields.push(&rows.requests[at..end]);
            at = end;
        }
        assert_eq!(i32::from_be_bytes(fields[9].try_into().unwrap()), 31);
        assert_eq!(i32::from_be_bytes(fields[10].try_into().unwrap()), 42);
        assert_eq!(i32::from_be_bytes(fields[11].try_into().unwrap()), 1235);
    }

    #[test]
    fn hand_over_promises_a_time_no_later_row_precedes() {
        let mut rows = Rows::new(&config());
        sample(&mut rows, "A");
        let first = rows.take();
        sample(&mut rows, "B");
        let later = i64::from_be_bytes(rows.requests[6..14].try_into().unwrap());
        assert!(
            later >= first.before_us,
            "a row after the hand-over must not be older than the promise"
        );
        assert_eq!(first.before_us % 1000, 0);
        assert_eq!(later % 1000, 0);
        assert!(rows.take().before_us > first.before_us);
    }

    #[test]
    fn a_custom_sample_is_backdated_only_when_the_run_allows_it() {
        let custom = |rows: &mut Rows, end: SystemTime| {
            rows.add(&bt_sink::Row {
                labels: None,
                kind: Kind::Custom,
                end,
                name: "LCP",
                transaction: Some("Home"),
                ok: true,
                status: 0,
                elapsed: Duration::from_millis(480),
                latency: Duration::ZERO,
                connect: None,
                sent: 0,
                received: 0,
                error: None,
                attempt: None,
                detail: None,
            });
            i64::from_be_bytes(rows.requests[6..14].try_into().unwrap())
        };
        // A browser's page metric, recorded just after a hand-over within the same
        // millisecond (or with a clock that stepped back): never before the promise.
        let mut rows = Rows::new(&config()).with_backdated(false);
        let handed = rows.take();
        let earlier = SystemTime::now() - Duration::from_millis(5);
        assert!(custom(&mut rows, earlier) >= handed.before_us);
        // A script's sample with its own timestamp keeps it: the run withholds its watermark.
        let mut rows = Rows::new(&config());
        let handed = rows.take();
        assert!(custom(&mut rows, earlier) < handed.before_us);
    }

    #[test]
    fn copy_timestamps_use_the_tests_precision_without_changing_postgres_units() {
        let end = UNIX_EPOCH + Duration::from_micros(PG_EPOCH_US as u64 + 123_456);
        for (precision, expected) in [
            (TimestampPrecision::Milliseconds, 123_000i64),
            (TimestampPrecision::Microseconds, 123_456),
        ] {
            let mut rows = Rows::with_precision(&config(), precision);
            rows.transaction(end, "Pay", true, 0, 0, Duration::ZERO);
            assert_eq!(&rows.transactions[6..14], &expected.to_be_bytes());
        }
    }

    #[test]
    fn early_handover_keeps_the_completion_time_of_the_next_buffered_sample() {
        let mut rows = Rows::with_precision(&config(), TimestampPrecision::Microseconds);
        let first_end = SystemTime::now() - Duration::from_secs(2);
        rows.transaction(first_end, "First", true, 0, 0, Duration::from_secs(1));
        let first = rows.take_pending();
        assert_eq!(first.before_us, pg_micros(first_end));
        let next_end = first_end + Duration::from_millis(100);
        rows.transaction(next_end, "Next", true, 0, 0, Duration::from_secs(1));
        let next = rows.take_pending();
        assert_eq!(
            i64::from_be_bytes(next.transactions[6..14].try_into().unwrap()),
            pg_micros(next_end)
        );
    }

    #[test]
    fn large_tables_are_cut_at_row_boundaries() {
        let mut rows = Rows::new(&config());
        let name = "x".repeat(1000);
        for _ in 0..6000 {
            sample(&mut rows, &name);
        }
        let total = rows.requests.len();
        let pieces = split(vec![("requests_raw", std::mem::take(&mut rows.requests))]);
        assert!(pieces.len() >= 2);
        assert!(
            pieces
                .iter()
                .all(|(_, piece)| piece.len() <= MAX_BATCH_BYTES)
        );
        assert_eq!(
            pieces.iter().map(|(_, piece)| piece.len()).sum::<usize>(),
            total
        );
        assert_eq!(
            pieces
                .iter()
                .map(|(_, piece)| count_rows(piece))
                .sum::<u64>(),
            6000
        );
    }

    #[test]
    fn large_bodies_are_compressed_as_small_frames() {
        let raw: Vec<u8> = (0..1_000_000u32)
            .flat_map(|n| (n % 251).to_be_bytes())
            .collect();
        let body = compress(&raw).unwrap();
        // Each frame must decode on its own within the store's window limit.
        let mut decoder = zstd::stream::read::Decoder::new(&body[..]).unwrap();
        decoder.window_log_max(18).unwrap();
        let mut back = Vec::new();
        std::io::Read::read_to_end(&mut decoder, &mut back).unwrap();
        assert_eq!(back, raw);
    }

    #[test]
    fn lane_lists_match_enterprise_storage_tokens() {
        assert_eq!(
            lane_tokens("one, two, three,four").unwrap(),
            ["one", "two", "three", "four"]
        );
        for value in ["", ",one", "one,", "one, one", "a,b,c,d,e"] {
            assert!(lane_tokens(value).is_err());
        }
    }

    #[test]
    fn a_full_queue_stops_the_run_before_finish() {
        let stop = Arc::new(AtomicBool::new(false));
        // Room for exactly one message.
        let users = || Message::Users {
            at: SystemTime::now(),
            active: 1,
            started: 1,
            finished: 0,
        };
        let state = Arc::new(State::new(stop.clone(), users().charge(), false));
        let (queue, receiver) = channel();
        let sender = Sender {
            queue,
            state: state.clone(),
        };
        sender.send(users()).unwrap();
        assert!(sender.send(users()).unwrap_err().contains("queue is full"));
        assert!(stop.load(Ordering::Relaxed));
        assert!(pump(&mut [], receiver, 0, &state, false, None, None).is_err());
    }

    #[test]
    fn request_parts_are_limited_to_twenty_thousand_rows() {
        let mut rows = Rows::new(&config());
        for _ in 0..20_001 {
            sample(&mut rows, "A");
        }
        let parts = split(vec![("requests_raw", rows.requests)]);
        assert_eq!(
            parts
                .iter()
                .map(|(_, bytes)| count_rows(bytes))
                .collect::<Vec<_>>(),
            [20_000, 1]
        );
    }

    #[test]
    fn failed_request_body_follows_the_headers_in_the_error_row() {
        let mut rows = Rows::new(&config());
        let row = RequestRow {
            end: SystemTime::now(),
            transaction: None,
            name: "Pay",
            ok: false,
            sent: 1,
            received: 0,
            code: "500",
            connect: None,
            latency: Duration::ZERO,
            elapsed: Duration::ZERO,
        };
        let detail = |headers, body| ErrorDetail {
            url: "u",
            assertions: "",
            message: "m",
            request_headers: headers,
            response_headers: "",
            response_body: None,
            request_body: body,
            protocol: "h1",
            screenshot: None,
        };
        rows.request(
            &row,
            Some(&detail("POST /pay HTTP/1.1\r\nA: b\r\n", Some("{\"x\":1}"))),
        );
        rows.request(&row, Some(&detail("GET / HTTP/1.1", Some("raw"))));
        rows.request(&row, Some(&detail("GET / HTTP/1.1", None)));
        let has = |needle: &[u8]| rows.errors.windows(needle.len()).any(|w| w == needle);
        assert!(has(b"POST /pay HTTP/1.1\r\nA: b\r\n\n{\"x\":1}"));
        assert!(has(b"GET / HTTP/1.1\n\nraw"));
        assert_eq!(count_rows(&rows.errors), 3);
        let mut private = Rows::new(&config());
        private.omit_request_body = true;
        private.request(&row, Some(&detail("POST /pay", Some("sensitive"))));
        let errors = fields(&private.errors);
        assert_eq!(errors[0][12].as_deref(), Some("POST /pay"));
    }

    /// Fields of the COPY rows in `bytes`; `None` is NULL.
    fn fields(bytes: &[u8]) -> Vec<Vec<Option<String>>> {
        let mut at = 0;
        let mut rows = Vec::new();
        while at < bytes.len() {
            let count = i16::from_be_bytes([bytes[at], bytes[at + 1]]);
            at += 2;
            let mut row = Vec::new();
            for _ in 0..count {
                let length = i32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
                at += 4;
                if length < 0 {
                    row.push(None);
                } else {
                    let end = at + length as usize;
                    row.push(Some(String::from_utf8_lossy(&bytes[at..end]).into_owned()));
                    at = end;
                }
            }
            rows.push(row);
        }
        rows
    }

    /// A failed transaction "Checkout", inside "Shop", with `detail`.
    fn failed_transaction(rows: &mut Rows, end: SystemTime, detail: Option<&ErrorDetail>) {
        rows.add(&bt_sink::Row {
            labels: None,
            kind: Kind::Transaction,
            end,
            name: "Checkout",
            transaction: Some("Shop"),
            ok: false,
            status: 0,
            elapsed: Duration::from_millis(1234),
            latency: Duration::ZERO,
            connect: None,
            sent: 300,
            received: 4000,
            error: None,
            attempt: None,
            detail,
        });
    }

    fn browser_error(rows: &mut Rows, screenshot: Option<&str>) {
        let detail = ErrorDetail {
            url: "http://shop/cart",
            message: "locator.click: Timeout 30000ms exceeded.\nCall log:\n  - waiting for locator('#pay')",
            protocol: bt_sink::BROWSER,
            screenshot: screenshot.map(|data| bt_sink::Screenshot {
                mime_type: "image/png",
                data,
            }),
            ..Default::default()
        };
        failed_transaction(rows, SystemTime::now(), Some(&detail));
    }

    #[test]
    fn a_failed_browser_transaction_has_an_error_row_that_refers_to_its_screenshot() {
        use sha2::{Digest, Sha256};
        let mut rows = Rows::new(&config());
        // Base64 of a few PNG signature bytes, padded.
        let data = "iVBORw0KGgo=";
        browser_error(&mut rows, Some(data));
        let hash: String = Sha256::digest(data.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        // The transaction's own row, as for any transaction; no request row.
        assert!(rows.requests.is_empty());
        let transactions = fields(&rows.transactions);
        assert_eq!(transactions.len(), 1);
        assert_eq!(transactions[0][3].as_deref(), Some("Checkout"));
        let shots = fields(&rows.screenshots);
        assert_eq!(shots.len(), 1);
        assert_eq!(shots[0].len(), 5);
        assert_eq!(shots[0][1].as_deref(), Some("run-1"));
        assert_eq!(shots[0][2].as_deref(), Some(hash.as_str()));
        assert_eq!(shots[0][3].as_deref(), Some("image/png"));
        assert_eq!(shots[0][4].as_deref(), Some(data));
        let errors = fields(&rows.errors);
        assert_eq!(errors.len(), 1);
        let e = &errors[0];
        assert_eq!(e.len(), 16);
        // The screenshot and its error row share their time.
        assert_eq!(e[0], shots[0][0]);
        assert_eq!(e[4].as_deref(), Some("Checkout"));
        assert_eq!(
            e[5].as_deref(),
            Some("locator.click: Timeout 30000ms exceeded.")
        );
        // response_code, response_time, connection_time, assertions, headers: NULL.
        for column in [6, 7, 8, 10, 12, 13] {
            assert_eq!(e[column], None, "column {column}");
        }
        assert_eq!(e[9].as_deref(), Some("http://shop/cart"));
        assert!(e[11].as_deref().unwrap().contains("Call log"));
        assert_eq!(e[14].as_deref(), Some(hash.as_str()));
        assert_eq!(hash.len(), 64);
    }

    #[test]
    fn a_failed_browser_transaction_without_a_usable_screenshot_has_no_screenshot_row() {
        let mut rows = Rows::new(&config());
        browser_error(&mut rows, None);
        let mut private = Rows::new(&config());
        private.omit_screenshot = true;
        browser_error(&mut private, Some("QQ=="));
        assert!(private.screenshots.is_empty());
        assert_eq!(fields(&private.errors)[0][14].as_deref(), Some("null"));
        let big = "A".repeat(MAX_SCREENSHOT_BYTES + 1);
        browser_error(&mut rows, Some(&big));
        assert!(rows.screenshots.is_empty());
        let errors = fields(&rows.errors);
        assert_eq!(errors.len(), 2);
        assert!(errors.iter().all(|e| e[14].as_deref() == Some("null")));
        // The largest allowed one is kept.
        let limit = "A".repeat(MAX_SCREENSHOT_BYTES);
        browser_error(&mut rows, Some(&limit));
        assert_eq!(fields(&rows.screenshots).len(), 1);
        assert_eq!(fields(&rows.transactions).len(), 3);
        // Without error details only the transaction rows are written.
        let mut off = Rows::new(&Config {
            error_details: false,
            ..config()
        });
        browser_error(&mut off, Some("QQ=="));
        assert!(off.errors.is_empty() && off.screenshots.is_empty());
        assert_eq!(fields(&off.transactions).len(), 1);
    }

    #[test]
    fn a_failed_transaction_without_a_browser_error_writes_what_it_wrote_before() {
        let end = SystemTime::now();
        // What a failed transaction was before browser errors existed.
        let mut before = Rows::new(&config());
        before.transaction(
            end,
            "Checkout",
            false,
            300,
            4000,
            Duration::from_millis(1234),
        );
        for detail in [
            None,
            // A detail of another protocol is no browser error.
            Some(ErrorDetail {
                url: "http://shop/pay",
                message: "boom",
                protocol: "HTTP/1.1",
                ..Default::default()
            }),
        ] {
            let mut now = Rows::new(&config());
            failed_transaction(&mut now, end, detail.as_ref());
            assert_eq!(now.transactions, before.transactions);
            assert!(now.requests.is_empty() && now.errors.is_empty() && now.screenshots.is_empty());
        }
    }

    #[test]
    fn a_screenshot_batch_may_exceed_the_usual_decoded_limit() {
        let mut rows = Rows::new(&config());
        let big = "A".repeat(MAX_SCREENSHOT_BYTES);
        browser_error(&mut rows, Some(&big));
        let chunk = rows.take_pending();
        let parts = vec![
            ("browser_screenshots", chunk.screenshots),
            ("requests_error", chunk.errors),
        ];
        let groups = batches(parts);
        assert_eq!(
            groups.len(),
            2,
            "the screenshot travels alone, before its error row"
        );
        assert_eq!(groups[0][0].0, "browser_screenshots");
        assert!(groups[0][0].1.len() > MAX_BATCH_BYTES);
    }

    #[test]
    fn error_ids_are_time_ordered_uuids() {
        let id = uuid_v7(pg_micros(SystemTime::now()));
        assert_eq!(id[6] >> 4, 7);
        assert_eq!(id[8] >> 6, 2);
    }
}

#[cfg(test)]
mod transport_tests;

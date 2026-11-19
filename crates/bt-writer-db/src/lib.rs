//! Writes results to BreakTest DB, speaking `breaktest-db-v1` as the JMeter writer does:
//! PostgreSQL COPY binary rows per table, in a zstd-compressed multipart body, sent in
//! numbered batches with a watermark that tells the store which seconds are complete.
//!
//! Rows are encoded on the worker thread that produced them ([`Rows`]). Once a second every
//! worker hands its rows over; one writer thread ([`Writer`]) joins them and sends them.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// PostgreSQL counts time in microseconds from 2000-01-01.
const PG_EPOCH_US: i64 = 946_684_800_000_000;
/// Largest decoded batch the store accepts comfortably.
const MAX_BATCH_BYTES: usize = 4 * 1024 * 1024;
const COPY_HEADER: [u8; 19] = *b"PGCOPY\n\xff\r\n\0\0\0\0\0\0\0\0\0";

#[derive(Clone, Debug)]
pub struct Config {
    /// Base URL of the store, for example `http://localhost:8099`.
    pub url: String,
    pub run_id: String,
    /// The producer token of this run.
    pub token: String,
    pub location: String,
    pub node_name: String,
    /// Store the response body of failed requests, not only their headers.
    pub response_bodies: bool,
}

pub fn pg_micros(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH).map(|d| d.as_micros() as i64).unwrap_or(0) - PG_EPOCH_US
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

    fn time(self, at: SystemTime) -> i64 {
        match self {
            Self::Milliseconds => at.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as i64 * 1000 - PG_EPOCH_US,
            Self::Microseconds => pg_micros(at),
        }
    }
}

fn int32(out: &mut Vec<u8>, value: i32) {
    out.extend_from_slice(&4i32.to_be_bytes());
    out.extend_from_slice(&value.to_be_bytes());
}

fn int64(out: &mut Vec<u8>, value: i64) {
    out.extend_from_slice(&8i32.to_be_bytes());
    out.extend_from_slice(&value.to_be_bytes());
}

fn boolean(out: &mut Vec<u8>, value: bool) {
    out.extend_from_slice(&1i32.to_be_bytes());
    out.push(value as u8);
}

fn text(out: &mut Vec<u8>, value: &[u8]) {
    out.extend_from_slice(&(value.len() as i32).to_be_bytes());
    out.extend_from_slice(value);
}

fn null(out: &mut Vec<u8>) {
    out.extend_from_slice(&(-1i32).to_be_bytes());
}

fn millis(duration: Duration) -> i32 {
    duration.as_millis().min(i32::MAX as u128) as i32
}

/// What is known about a failed request, for the error table.
pub struct ErrorDetail<'a> {
    pub url: &'a str,
    /// Failed checks, one per line.
    pub assertions: &'a str,
    pub message: &'a str,
    /// Request line and headers as sent.
    pub request_headers: &'a str,
    pub response_headers: &'a str,
    pub response_body: Option<&'a str>,
    /// Not stored; for showing the exchange in the Studio.
    pub request_body: Option<&'a str>,
    pub protocol: &'a str,
}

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
    response_bodies: bool,
    requests: Vec<u8>,
    transactions: Vec<u8>,
    errors: Vec<u8>,
    precision: TimestampPrecision,
    /// Latest time handed out, so the promise "nothing older will follow" holds even if the
    /// wall clock steps back.
    clock: i64,
}

/// One hand-over from a worker.
pub struct Chunk {
    requests: Vec<u8>,
    transactions: Vec<u8>,
    errors: Vec<u8>,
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
            response_bodies: config.response_bodies,
            requests: Vec::new(),
            transactions: Vec::new(),
            errors: Vec::new(),
            precision,
            clock: 0,
        }
    }

    fn time(&mut self, at: SystemTime) -> i64 {
        self.clock = self.clock.max(self.precision.time(at));
        self.clock
    }

    /// `requests_raw`: time, run_id, location, transaction_name, sampler_name, success,
    /// request_size, response_size, response_code, connect, latency, response_time.
    pub fn request(&mut self, row: &RequestRow, error: Option<&ErrorDetail>) {
        let time = self.time(row.end);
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
        int32(out, millis(row.elapsed));

        let Some(error) = error else { return };
        // `requests_error`: time, run_id, location, node_name, transaction_name, sampler_name,
        // response_code, response_time, connection_time, url, assertions, response_message,
        // request_headers, response_headers, response_data, id.
        let out = &mut self.errors;
        out.extend_from_slice(&16i16.to_be_bytes());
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
        int32(out, millis(row.elapsed));
        match row.connect {
            Some(connect) => int32(out, millis(connect)),
            None => null(out),
        }
        text(out, error.url.as_bytes());
        text(out, error.assertions.as_bytes());
        text(out, error.message.as_bytes());
        text(out, error.request_headers.as_bytes());
        text(out, error.response_headers.as_bytes());
        match error.response_body {
            Some(body) if self.response_bodies => text(out, body.as_bytes()),
            _ => text(out, b"null"),
        }
        out.extend_from_slice(&16i32.to_be_bytes());
        out.extend_from_slice(&uuid_v7(time));
    }

    /// `transactions`: time, run_id, location, transaction_name, success, request_size,
    /// response_size, response_time.
    pub fn transaction(&mut self, end: SystemTime, name: &str, ok: bool, sent: u64, received: u64, elapsed: Duration) {
        let time = self.time(end);
        let out = &mut self.transactions;
        out.extend_from_slice(&8i16.to_be_bytes());
        int64(out, time);
        text(out, &self.run_id);
        text(out, &self.location);
        text(out, name.as_bytes());
        boolean(out, ok);
        int32(out, sent.min(i32::MAX as u64) as i32);
        int32(out, received.min(i32::MAX as u64) as i32);
        int32(out, millis(elapsed));
    }

    /// Hands over everything recorded so far. Future rows have a time at or after
    /// the returned `before_us`.
    pub fn take(&mut self) -> Chunk {
        let before_us = self.time(SystemTime::now()) + self.precision.step_us();
        self.clock = before_us;
        Chunk { requests: std::mem::take(&mut self.requests), transactions: std::mem::take(&mut self.transactions), errors: std::mem::take(&mut self.errors), before_us }
    }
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
    /// Rows of one worker. `last` marks the worker's final hand-over.
    Rows { worker: usize, chunk: Chunk, last: bool },
    /// Virtual users at this moment: running now, started in total, finished in total.
    Users { at: SystemTime, active: i32, started: i32, finished: i32 },
}

#[derive(Default, Debug, Clone)]
pub struct Totals {
    pub batches: u64,
    pub request_rows: u64,
    pub wire_bytes: u64,
    pub retries: u64,
}

/// Creates a run in the store. Needs the store's admin token; the platform normally does
/// this, a stand-alone run does it itself.
pub fn create_run(url: &str, admin_token: &str, run_id: &str, producer_token: &str) -> Result<(), String> {
    let agent = agent();
    let body = serde_json::json!({ "run_id": run_id, "origin_us": pg_micros(SystemTime::now()), "source_tokens": [producer_token], "block_seconds": 10 });
    let response = agent
        .post(format!("{}/runs/create", url.trim_end_matches('/')))
        .header("Authorization", format!("Bearer {admin_token}"))
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .map_err(|e| format!("cannot reach BreakTest DB at {url}: {e}"))?;
    let status = response.status().as_u16();
    if status != 200 {
        let detail = response.into_body().read_to_string().unwrap_or_default();
        return Err(format!("BreakTest DB refused to create run `{run_id}`: {status} {}", detail.trim()));
    }
    Ok(())
}

fn agent() -> ureq::Agent {
    ureq::Agent::new_with_config(ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(60))).build())
}

/// The connection to the store for one source of one run.
struct Lane {
    agent: ureq::Agent,
    config: Config,
    incarnation: String,
    sequence: u64,
    /// Latest watermark the store acknowledged.
    watermark: i64,
    precision: TimestampPrecision,
    totals: Totals,
}

impl Lane {
    fn url(&self, path: &str) -> String {
        format!("{}/runs/{}{path}", self.config.url.trim_end_matches('/'), self.config.run_id)
    }

    /// Registers with the store. Returns the highest sequence its last checkpoint covers.
    fn hello(&mut self) -> Result<u64, String> {
        let body = serde_json::json!({ "source_clock_us": self.precision.time(SystemTime::now()).max(self.watermark), "clock_contract": "sample-end-monotonic-v1" });
        let response = self
            .agent
            .post(self.url("/hello"))
            .header("Authorization", format!("Bearer {}", self.config.token))
            .header("Content-Type", "application/json")
            .send(body.to_string())
            .map_err(|e| format!("cannot reach BreakTest DB at {}: {e}", self.config.url))?;
        let status = response.status().as_u16();
        let text = response.into_body().read_to_string().unwrap_or_default();
        if status != 200 {
            return Err(format!("BreakTest DB refused this run or token: {status} {}", text.trim()));
        }
        let reply: serde_json::Value = serde_json::from_str(&text).map_err(|_| "BreakTest DB sent an unreadable reply to hello".to_owned())?;
        if reply["sealed"].as_bool() == Some(true) {
            return Err(format!("run `{}` is already finished in BreakTest DB", self.config.run_id));
        }
        self.incarnation = reply["incarnation"].as_str().map(str::to_owned).unwrap_or_else(|| reply["incarnation"].to_string());
        self.sequence = reply["accepted_sequence"].as_u64().unwrap_or(0);
        Ok(reply["checkpoint_sequence"].as_u64().unwrap_or(0))
    }

    /// Sends one request until the store acknowledges `sequence`. The same bytes and the same
    /// sequence are sent on every attempt, so a retry can never be counted twice.
    fn post(&mut self, path: &str, body: &[u8], content_type: &str, mut sequence: u64, watermark: Option<i64>) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut attempt = 0u32;
        let mut last = String::new();
        while Instant::now() < deadline {
            let mut request = self
                .agent
                .post(self.url(path))
                .header("Authorization", format!("Bearer {}", self.config.token))
                .header("X-Incarnation", &self.incarnation)
                .header("X-Sequence", sequence.to_string())
                .header("X-Run-Id", &self.config.run_id)
                .header("Content-Type", content_type);
            if path == "/ingest/batch" {
                request = request.header("Content-Encoding", "zstd");
            }
            if let Some(watermark) = watermark {
                request = request.header("X-Watermark-Us", watermark.to_string());
            }
            match request.send(body) {
                Err(e) => last = e.to_string(),
                Ok(response) => {
                    let status = response.status().as_u16();
                    let text = response.into_body().read_to_string().unwrap_or_default();
                    match status {
                        200 => {
                            let reply: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
                            let accepted = reply["accepted"].as_u64().or_else(|| reply["accepted_sequence"].as_u64());
                            if accepted != Some(sequence) {
                                return Err(format!("BreakTest DB acknowledged sequence {accepted:?}, expected {sequence}"));
                            }
                            if let Some(wanted) = watermark {
                                if reply["watermark_us"].as_i64().unwrap_or(i64::MIN) < wanted {
                                    return Err("BreakTest DB did not acknowledge the watermark".into());
                                }
                                self.watermark = wanted;
                            }
                            return Ok(());
                        }
                        409 => {
                            // The store restarted or lost track of this source: register again
                            // and continue from what it has.
                            let before = self.incarnation.clone();
                            let covered = self.hello()?;
                            if before != self.incarnation {
                                if sequence <= covered {
                                    return Ok(());
                                }
                                sequence = if path == "/ingest/batch" { self.sequence + 1 } else { self.sequence };
                            } else {
                                last = format!("409 {}", text.trim());
                            }
                        }
                        429 | 500..=599 => last = format!("{status} {}", text.trim()),
                        _ => return Err(format!("BreakTest DB rejected sequence {sequence}: {status} {}", text.chars().take(256).collect::<String>())),
                    }
                }
            }
            self.totals.retries += 1;
            std::thread::sleep(Duration::from_millis((100u64 << attempt.min(4)).min(1000)));
            attempt += 1;
        }
        Err(format!("BreakTest DB did not accept sequence {sequence} within 60 s: {last}"))
    }

    /// Sends the rows of one flush as one or more batches; the last one carries the watermark.
    fn send(&mut self, parts: Vec<(&'static str, Vec<u8>)>, watermark: Option<i64>) -> Result<(), String> {
        let watermark = watermark.filter(|w| *w > self.watermark);
        let pieces = split(parts);
        if pieces.is_empty() {
            // Nothing to send, but the store still needs to know these seconds are complete.
            if let Some(watermark) = watermark {
                let body = serde_json::json!({ "before_us": watermark }).to_string();
                self.post("/watermark", body.as_bytes(), "application/json", self.sequence, None)?;
                self.watermark = watermark;
            }
            return Ok(());
        }
        let mut groups: Vec<Vec<(&'static str, Vec<u8>)>> = vec![Vec::new()];
        let mut size = 128;
        for piece in pieces {
            let charge = piece.1.len() + 160;
            if size + charge > MAX_BATCH_BYTES && !groups.last().unwrap().is_empty() {
                groups.push(Vec::new());
                size = 128;
            }
            size += charge;
            groups.last_mut().unwrap().push(piece);
        }
        let count = groups.len();
        for (index, group) in groups.into_iter().enumerate() {
            let boundary = format!("pgcopybatch-{}-{:06}", pg_micros(SystemTime::now()), self.sequence + 1);
            let mut raw = Vec::with_capacity(group.iter().map(|(_, rows)| rows.len() + 200).sum());
            for (table, rows) in &group {
                raw.extend_from_slice(format!("--{boundary}\r\nContent-Type: application/octet-stream\r\nX-Table: public.{table}\r\nX-Format: binary\r\nContent-Transfer-Encoding: binary\r\n\r\n").as_bytes());
                raw.extend_from_slice(&COPY_HEADER);
                raw.extend_from_slice(rows);
                raw.extend_from_slice(&(-1i16).to_be_bytes());
                raw.extend_from_slice(b"\r\n");
            }
            raw.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
            let body = compress(&raw)?;
            let barrier = if index + 1 == count { watermark } else { None };
            let sequence = self.sequence + 1;
            self.post("/ingest/batch", &body, &format!("multipart/mixed; boundary={boundary}"), sequence, barrier)?;
            self.sequence = self.sequence.max(sequence);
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
        out.extend_from_slice(&zstd::bulk::compress(frame, 1).map_err(|e| format!("cannot compress a batch: {e}"))?);
    }
    Ok(out)
}

/// Cuts tables that are too large for one batch into pieces at row boundaries.
fn split(parts: Vec<(&'static str, Vec<u8>)>) -> Vec<(&'static str, Vec<u8>)> {
    let cap = MAX_BATCH_BYTES - 1024;
    let mut pieces = Vec::new();
    for (table, rows) in parts {
        if rows.is_empty() {
            continue;
        }
        if rows.len() <= cap {
            pieces.push((table, rows));
            continue;
        }
        let mut start = 0;
        let mut at = 0;
        while at < rows.len() {
            let row_start = at;
            let fields = i16::from_be_bytes([rows[at], rows[at + 1]]);
            at += 2;
            for _ in 0..fields {
                let length = i32::from_be_bytes([rows[at], rows[at + 1], rows[at + 2], rows[at + 3]]);
                at += 4 + length.max(0) as usize;
            }
            if at - start > cap && row_start > start {
                pieces.push((table, rows[start..row_start].to_vec()));
                start = row_start;
            }
        }
        pieces.push((table, rows[start..].to_vec()));
    }
    pieces
}

/// The writer thread and the way to feed it.
pub struct Writer {
    sender: Sender<Message>,
    handle: std::thread::JoinHandle<Result<Totals, String>>,
    failure: Arc<Mutex<Option<String>>>,
}

impl Writer {
    /// Registers with the store and starts the writer thread. `workers` is the number of
    /// worker threads that will hand over rows. When the store stops accepting data, `stop`
    /// is set so the run ends instead of producing results that go nowhere.
    pub fn start(config: Config, workers: usize, stop: Arc<AtomicBool>) -> Result<Writer, String> {
        Self::start_with_precision(config, workers, stop, TimestampPrecision::default())
    }

    pub fn start_with_precision(config: Config, workers: usize, stop: Arc<AtomicBool>, precision: TimestampPrecision) -> Result<Writer, String> {
        let mut lane = Lane { agent: agent(), config, incarnation: String::new(), sequence: 0, watermark: i64::MIN, precision, totals: Totals::default() };
        lane.hello()?;
        let (sender, receiver) = channel();
        let failure = Arc::new(Mutex::new(None));
        let noted = failure.clone();
        let handle = std::thread::Builder::new()
            .name("bt-db-writer".into())
            .spawn(move || {
                let result = pump(&mut lane, receiver, workers);
                if let Err(message) = &result {
                    eprintln!("BREAKTEST_DB_FAILED: {message}");
                    *noted.lock().unwrap() = Some(message.clone());
                    stop.store(true, Ordering::Relaxed);
                }
                result
            })
            .map_err(|e| e.to_string())?;
        Ok(Writer { sender, handle, failure })
    }

    pub fn sender(&self) -> Sender<Message> {
        self.sender.clone()
    }

    pub fn failed(&self) -> Option<String> {
        self.failure.lock().unwrap().clone()
    }

    /// Waits until everything is sent and the final barrier is acknowledged.
    pub fn finish(self) -> Result<Totals, String> {
        drop(self.sender);
        self.handle.join().map_err(|_| "the BreakTest DB writer thread failed".to_owned())?
    }
}

fn pump(lane: &mut Lane, receiver: Receiver<Message>, workers: usize) -> Result<Totals, String> {
    let mut requests = Vec::new();
    let mut transactions = Vec::new();
    let mut errors = Vec::new();
    let mut users = Vec::new();
    // Per worker: the time before which it will send nothing more; `None` until it reported.
    let mut promised: Vec<Option<i64>> = vec![None; workers];
    let mut finished = vec![false; workers];
    let mut next_flush = Instant::now() + Duration::from_secs(1);
    let mut open = true;
    while open {
        match receiver.recv_timeout(next_flush.saturating_duration_since(Instant::now())) {
            Ok(Message::Rows { worker, chunk, last }) => {
                lane.totals.request_rows += count_rows(&chunk.requests);
                requests.extend_from_slice(&chunk.requests);
                transactions.extend_from_slice(&chunk.transactions);
                errors.extend_from_slice(&chunk.errors);
                promised[worker] = Some(chunk.before_us);
                finished[worker] |= last;
            }
            Ok(Message::Users { at, active, started, finished }) => {
                // `virtual_users`: time, run_id, location, node_name, active, started, finished.
                users.extend_from_slice(&7i16.to_be_bytes());
                // Never older than what the store was already told is complete.
                int64(&mut users, lane.precision.time(at).max(lane.watermark));
                text(&mut users, lane.config.run_id.as_bytes());
                text(&mut users, lane.config.location.as_bytes());
                text(&mut users, lane.config.node_name.as_bytes());
                int32(&mut users, active);
                int32(&mut users, started);
                int32(&mut users, finished);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => open = false,
        }
        if open && Instant::now() < next_flush {
            continue;
        }
        next_flush = Instant::now() + Duration::from_secs(1);
        // Complete up to the earliest promise of the workers still running. At the very end
        // everything is complete up to now.
        let running: Vec<Option<i64>> = promised.iter().zip(&finished).filter(|(_, done)| !**done).map(|(p, _)| *p).collect();
        let watermark = if !open || running.is_empty() { Some(lane.precision.time(SystemTime::now())) } else { running.into_iter().min().flatten() };
        let parts = vec![
            ("requests_raw", std::mem::take(&mut requests)),
            ("requests_error", std::mem::take(&mut errors)),
            ("transactions", std::mem::take(&mut transactions)),
            ("virtual_users", std::mem::take(&mut users)),
        ];
        lane.send(parts, watermark)?;
    }
    lane.post("/finish", b"", "application/octet-stream", lane.sequence, None)?;
    Ok(lane.totals.clone())
}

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

    fn config() -> Config {
        Config { url: "http://localhost:1".into(), run_id: "run-1".into(), token: "t".repeat(32), location: "Local".into(), node_name: "node".into(), response_bodies: false }
    }

    fn sample(rows: &mut Rows, name: &str) {
        let row = RequestRow { end: SystemTime::now(), transaction: Some("Checkout"), name, ok: true, sent: 120, received: 2048, code: "200", connect: None, latency: Duration::from_millis(12), elapsed: Duration::from_millis(15) };
        rows.request(&row, None);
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
        rows.request(&RequestRow {
            end: SystemTime::now(), transaction: None, name: "network", ok: true,
            sent: 10, received: 20, code: "200", connect: Some(Duration::from_millis(31)),
            latency: Duration::from_millis(42), elapsed: Duration::from_micros(1_234_567),
        }, None);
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
        assert_eq!(i32::from_be_bytes(fields[11].try_into().unwrap()), 1234);
    }

    #[test]
    fn hand_over_promises_a_time_no_later_row_precedes() {
        let mut rows = Rows::new(&config());
        sample(&mut rows, "A");
        let first = rows.take();
        sample(&mut rows, "B");
        let later = i64::from_be_bytes(rows.requests[6..14].try_into().unwrap());
        assert!(later >= first.before_us, "a row after the hand-over must not be older than the promise");
        assert_eq!(first.before_us % 1000, 0);
        assert_eq!(later % 1000, 0);
        assert!(rows.take().before_us > first.before_us);
    }

    #[test]
    fn copy_timestamps_use_the_tests_precision_without_changing_postgres_units() {
        let end = UNIX_EPOCH + Duration::from_micros(PG_EPOCH_US as u64 + 123_456);
        for (precision, expected) in [(TimestampPrecision::Milliseconds, 123_000i64), (TimestampPrecision::Microseconds, 123_456)] {
            let mut rows = Rows::with_precision(&config(), precision);
            rows.transaction(end, "Pay", true, 0, 0, Duration::ZERO);
            assert_eq!(&rows.transactions[6..14], &expected.to_be_bytes());
        }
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
        assert!(pieces.iter().all(|(_, piece)| piece.len() <= MAX_BATCH_BYTES));
        assert_eq!(pieces.iter().map(|(_, piece)| piece.len()).sum::<usize>(), total);
        assert_eq!(pieces.iter().map(|(_, piece)| count_rows(piece)).sum::<u64>(), 6000);
    }

    #[test]
    fn large_bodies_are_compressed_as_small_frames() {
        let raw: Vec<u8> = (0..1_000_000u32).flat_map(|n| (n % 251).to_be_bytes()).collect();
        let body = compress(&raw).unwrap();
        // Each frame must decode on its own within the store's window limit.
        let mut decoder = zstd::stream::read::Decoder::new(&body[..]).unwrap();
        decoder.window_log_max(18).unwrap();
        let mut back = Vec::new();
        std::io::Read::read_to_end(&mut decoder, &mut back).unwrap();
        assert_eq!(back, raw);
    }

    #[test]
    fn error_ids_are_time_ordered_uuids() {
        let id = uuid_v7(pg_micros(SystemTime::now()));
        assert_eq!(id[6] >> 4, 7);
        assert_eq!(id[8] >> 6, 2);
    }
}

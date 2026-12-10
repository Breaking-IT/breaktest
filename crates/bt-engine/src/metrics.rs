//! Results: every finished request and transaction is recorded on its worker thread and the
//! per-worker results are merged when the run ends.

use bt_plan::model::MetricsPrecision;
use hdrhistogram::Histogram;
use indexmap::IndexMap;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::Duration;

pub use bt_sink::Kind;
use bt_sink::{Batch, ErrorDetail, Handover, Wants, WorkerSink};

#[derive(Clone, Copy)]
pub struct Sample<'a> {
    pub recording_id: Option<&'a str>,
    pub flow: Option<(&'a str, &'a str)>,
    pub transaction_id: Option<&'a str>,
    pub transaction_started: Option<std::time::Instant>,
    pub attempted_ip: Option<std::net::IpAddr>,
    pub response_stats: Option<&'a crate::http::ResponseStats>,
    pub source_path: Option<&'a [String]>,
    pub kind: Kind,
    pub name: &'a str,
    pub ok: bool,
    /// Canonical duration consumed unchanged by every sink and aggregate. For HTTP
    /// requests this is network time only; client overhead lives in response_stats.
    pub elapsed: Duration,
    pub latency: Duration,
    pub connect: Option<Duration>,
    pub sent: u64,
    pub received: u64,
    pub status: u16,
    /// Why it failed, when it did.
    pub error: Option<&'a str>,
    /// The transaction this request ran in.
    pub parent: Option<&'a str>,
    /// Request and response of a failed request, for the results store; for a failed browser
    /// transaction its error, page URL and screenshot.
    pub detail: Option<&'a ErrorDetail<'a>>,
    /// What a validation run's event of a browser transaction shows of its page (`screenshot`).
    pub screenshot: Option<&'a serde_json::Value>,
    /// What a validation run's event of a browser transaction shows of the requests its
    /// `block` and `ignore` patterns kept out (`filtered`): counts per pattern.
    pub filtered: Option<&'a serde_json::Value>,
    /// What a validation run's event of a failed browser transaction shows of the page it
    /// left (`page`): its title and the start of its visible text.
    pub page: Option<&'a serde_json::Value>,
    /// What a validation run's event of a page metric shows (`pageMetric`): its value in its
    /// own unit, and for LCP the element and URL.
    pub page_metric: Option<&'a serde_json::Value>,
    /// A request the user's browser sent: when it failed, it failed only itself, so a
    /// validation's verdict leaves it out (`Summary::browser_errors`).
    pub browser: bool,
}

impl<'a> Sample<'a> {
    /// A result of `kind` that succeeded at once, with nothing else known. Call sites set
    /// what differs with struct update syntax.
    pub(crate) fn new(kind: Kind, name: &'a str) -> Self {
        Sample {
            recording_id: None,
            flow: None,
            transaction_id: None,
            transaction_started: None,
            attempted_ip: None,
            response_stats: None,
            source_path: None,
            kind,
            name,
            ok: true,
            elapsed: Duration::ZERO,
            latency: Duration::ZERO,
            connect: None,
            sent: 0,
            received: 0,
            status: 0,
            error: None,
            parent: None,
            detail: None,
            screenshot: None,
            filtered: None,
            page: None,
            page_metric: None,
            browser: false,
        }
    }

    /// A request that failed before it had a response.
    pub(crate) fn failed_request(name: &'a str, error: &'a str) -> Self {
        Sample {
            ok: false,
            error: Some(error),
            ..Self::new(Kind::Request, name)
        }
    }

    /// Data that arrived on a socket or an event stream. An arrival is no request: it stays
    /// out of request counts and response times.
    pub(crate) fn arrival(name: &'a str, received: u64) -> Self {
        Sample {
            status: 200,
            received,
            ..Self::new(Kind::Custom, name)
        }
    }
}

/// A result held until its attempt is known to count (`retry` with `report: last`).
pub struct Kept {
    recording_id: Option<String>,
    transaction_id: Option<String>,
    transaction_started: Option<std::time::Instant>,
    source_path: Option<Vec<String>>,
    kind: Kind,
    name: String,
    ok: bool,
    elapsed: Duration,
    latency: Duration,
    connect: Option<Duration>,
    sent: u64,
    received: u64,
    status: u16,
    error: Option<String>,
    parent: Option<String>,
    detail: Option<KeptDetail>,
    browser: bool,
    end: std::time::SystemTime,
    attempt: u32,
    /// The `--events` line, made when the result happened.
    event: Option<String>,
}

struct KeptDetail {
    url: String,
    assertions: String,
    message: String,
    request_headers: String,
    response_headers: String,
    response_body: Option<String>,
    request_body: Option<String>,
    protocol: String,
    /// MIME type and base64 data.
    screenshot: Option<(String, String)>,
}

/// Fast non-cryptographic hasher for worker-local series maps (keys are static plan names).
#[derive(Default, Clone, Copy)]
pub(crate) struct FxBuildHasher;

pub(crate) struct FxHasher(u64);

impl std::hash::BuildHasher for FxBuildHasher {
    type Hasher = FxHasher;
    #[inline]
    fn build_hasher(&self) -> FxHasher {
        FxHasher(0)
    }
}

impl std::hash::Hasher for FxHasher {
    #[inline]
    fn write(&mut self, mut bytes: &[u8]) {
        const K: u64 = 0x517cc1b727220a95;
        let mut h = self.0;
        while bytes.len() >= 8 {
            let chunk = u64::from_ne_bytes(bytes[..8].try_into().unwrap());
            h = (h.rotate_left(5) ^ chunk).wrapping_mul(K);
            bytes = &bytes[8..];
        }
        if bytes.len() >= 4 {
            let chunk = u32::from_ne_bytes(bytes[..4].try_into().unwrap()) as u64;
            h = (h.rotate_left(5) ^ chunk).wrapping_mul(K);
            bytes = &bytes[4..];
        }
        for &b in bytes {
            h = (h.rotate_left(5) ^ u64::from(b)).wrapping_mul(K);
        }
        self.0 = h;
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.0 = (self.0.rotate_left(5) ^ u64::from(i)).wrapping_mul(0x517cc1b727220a95);
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.0 = (self.0.rotate_left(5) ^ (i as u64)).wrapping_mul(0x517cc1b727220a95);
    }

    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

/// Borrowed lookup key matching `SeriesKey`'s `Hash` and `Eq` without allocating `String`s.
#[derive(Hash)]
struct SeriesKeyRef<'a>(Kind, &'a str, Option<&'a str>);

impl indexmap::Equivalent<SeriesKey> for SeriesKeyRef<'_> {
    #[inline]
    fn equivalent(&self, key: &SeriesKey) -> bool {
        self.0 == key.0 && self.1 == key.1 && self.2 == key.2.as_deref()
    }
}

/// Upper bound (exclusive) for direct-indexed millisecond latency counts in [`Stats`].
const FAST_MS_CAP: usize = 4096;

pub struct Stats {
    successful_by_second: BTreeMap<u64, u64>,
    last_rpm_second: u64,
    last_rpm_count: u64,
    /// Exact successful timings at the resolution stored in BreakTest DB: direct-indexed
    /// counts for `0..FAST_MS_CAP` ms (grown lazily) plus overflow map for larger values.
    fast_ms: Vec<u64>,
    overflow_ms: BTreeMap<i32, u64>,
    /// Optional high-dynamic-range histogram for percentile thresholds / baselines.
    pub times: Option<Histogram<u64>>,
    min_ticks: u64,
    max_ticks: u64,
    /// Sum of sample durations in the histogram's unit, independent of bucket rounding.
    total_ticks: u128,
    micros_per_tick: u64,
    pub count: u64,
    pub errors: u64,
    pub sent: u64,
    pub received: u64,
    pub reasons: BTreeMap<String, u64>,
}

impl Stats {
    fn ms(&self, ticks: f64) -> f64 {
        ticks * self.micros_per_tick as f64 / 1000.0
    }
    pub fn mean_us(&self) -> f64 {
        self.total_ticks as f64 / self.count.max(1) as f64 * self.micros_per_tick as f64
    }
    pub fn mean_ms(&self) -> f64 {
        self.mean_us() / 1000.0
    }
    pub fn min_ms(&self) -> f64 {
        if self.count == 0 {
            0.0
        } else {
            self.ms(self.min_ticks as f64)
        }
    }
    pub fn max_ms(&self) -> f64 {
        self.ms(self.max_ticks as f64)
    }
    pub(crate) fn percentile_ms(&self, q: f64) -> f64 {
        self.ms(
            self.times
                .as_ref()
                .expect("histogram required for percentile thresholds")
                .value_at_quantile(q) as f64,
        )
    }

    #[inline]
    fn record_ms(&mut self, ms: i32, delta: u64) {
        if let Ok(idx) = usize::try_from(ms)
            && idx < FAST_MS_CAP
        {
            if idx >= self.fast_ms.len() {
                let new_len = (idx + 1).next_power_of_two().clamp(64, FAST_MS_CAP);
                self.fast_ms.resize(new_len, 0);
            }
            self.fast_ms[idx] += delta;
        } else {
            *self.overflow_ms.entry(ms).or_default() += delta;
        }
    }

    #[inline]
    fn record_rpm_second(&mut self, second: u64) {
        if self.last_rpm_count > 0 {
            if self.last_rpm_second == second {
                self.last_rpm_count += 1;
                return;
            }
            *self
                .successful_by_second
                .entry(self.last_rpm_second)
                .or_default() += self.last_rpm_count;
        }
        self.last_rpm_second = second;
        self.last_rpm_count = 1;
    }

    pub(crate) fn reported_percentiles(&self) -> [Option<f64>; 3] {
        let n = self.count - self.errors;
        if n == 0 {
            return [None; 3];
        }
        // Single sorted pass over exact successful millisecond counts for p50, p95, p99.
        let targets = [0.50, 0.95, 0.99].map(|q| {
            let position = q * (n - 1) as f64;
            (
                position.floor() as u64,
                position.ceil() as u64,
                position.fract(),
            )
        });
        let mut lows = [0.0f64; 3];
        let mut highs = [0.0f64; 3];
        let mut have_low = [false; 3];
        let mut have_high = [false; 3];
        let mut remaining = 6usize;
        let mut end = 0u64;
        let mut visit = |ms: i32, count: u64| -> bool {
            if count == 0 || remaining == 0 {
                return remaining == 0;
            }
            end += count;
            let value = f64::from(ms);
            for i in 0..3 {
                if !have_low[i] && end > targets[i].0 {
                    lows[i] = value;
                    have_low[i] = true;
                    remaining -= 1;
                }
                if !have_high[i] && end > targets[i].1 {
                    highs[i] = value;
                    have_high[i] = true;
                    remaining -= 1;
                }
            }
            remaining == 0
        };
        let mut done = false;
        for (ms, &count) in self.fast_ms.iter().enumerate() {
            if count > 0 && visit(ms as i32, count) {
                done = true;
                break;
            }
        }
        if !done {
            for (&ms, &count) in &self.overflow_ms {
                if visit(ms, count) {
                    break;
                }
            }
        }
        drop(visit);
        debug_assert_eq!(remaining, 0, "rank exceeds successful sample count");
        [0, 1, 2].map(|i| Some((highs[i] - lows[i]).mul_add(targets[i].2, lows[i])))
    }

    pub(crate) fn latency_bins(&self) -> Vec<(f64, u64)> {
        let mut bins = Vec::with_capacity(self.overflow_ms.len());
        for (ms, &count) in self.fast_ms.iter().enumerate() {
            if count > 0 {
                bins.push((f64::from(ms as i32), count));
            }
        }
        for (&ms, &count) in &self.overflow_ms {
            bins.push((f64::from(ms), count));
        }
        bins
    }

    pub(crate) fn new(precision: MetricsPrecision) -> Stats {
        Self::new_with_histogram(precision, true)
    }

    pub(crate) fn new_with_histogram(precision: MetricsPrecision, histogram: bool) -> Stats {
        Stats {
            successful_by_second: BTreeMap::new(),
            last_rpm_second: 0,
            last_rpm_count: 0,
            fast_ms: Vec::new(),
            overflow_ms: BTreeMap::new(),
            times: histogram.then(|| Histogram::new(3).expect("histogram")),
            min_ticks: u64::MAX,
            max_ticks: 0,
            total_ticks: 0,
            micros_per_tick: micros_per_tick(precision),
            count: 0,
            errors: 0,
            sent: 0,
            received: 0,
            reasons: BTreeMap::new(),
        }
    }

    pub(crate) fn merge_timings(&mut self, other: &Stats) {
        if self.last_rpm_count > 0 {
            *self
                .successful_by_second
                .entry(self.last_rpm_second)
                .or_default() += self.last_rpm_count;
            self.last_rpm_count = 0;
        }
        for (&second, &count) in &other.successful_by_second {
            *self.successful_by_second.entry(second).or_default() += count;
        }
        if other.last_rpm_count > 0 {
            *self
                .successful_by_second
                .entry(other.last_rpm_second)
                .or_default() += other.last_rpm_count;
        }
        if !other.fast_ms.is_empty() {
            if self.fast_ms.len() < other.fast_ms.len() {
                self.fast_ms.resize(other.fast_ms.len(), 0);
            }
            for (dst, &src) in self.fast_ms.iter_mut().zip(&other.fast_ms) {
                *dst += src;
            }
        }
        for (&ms, &count) in &other.overflow_ms {
            *self.overflow_ms.entry(ms).or_default() += count;
        }
        self.total_ticks += other.total_ticks;
        self.count += other.count;
        self.errors += other.errors;
        if other.count > 0 {
            self.min_ticks = self.min_ticks.min(other.min_ticks);
            self.max_ticks = self.max_ticks.max(other.max_ticks);
        }
        match (&mut self.times, &other.times) {
            (Some(target), Some(source)) => {
                target.add(source).expect("compatible run histograms");
            }
            (None, Some(source)) => {
                self.times = Some(source.clone());
            }
            _ => {}
        }
    }

    pub(crate) fn peak_rpm(&self) -> u64 {
        let merged;
        let by_second = if self.last_rpm_count == 0 {
            &self.successful_by_second
        } else {
            let mut map = self.successful_by_second.clone();
            *map.entry(self.last_rpm_second).or_default() += self.last_rpm_count;
            merged = map;
            &merged
        };
        let mut oldest = by_second.iter().peekable();
        let (mut window, mut peak) = (0, 0);
        for (&second, count) in by_second {
            while oldest
                .peek()
                .is_some_and(|(start, _)| second - **start >= 60)
            {
                window -= oldest.next().unwrap().1;
            }
            window += count;
            peak = peak.max(window);
        }
        peak
    }

    fn merge(&mut self, other: Stats) {
        self.merge_timings(&other);
        self.sent += other.sent;
        self.received += other.received;
        for (reason, count) in other.reasons {
            *self.reasons.entry(reason).or_insert(0) += count;
        }
    }

    fn json(&self, kind: Kind, name: &str, seconds: f64) -> serde_json::Value {
        let [p50, p95, p99] = self.reported_percentiles();
        let mut row = serde_json::json!({
            "kind": kind.as_str(),
            "name": name,
            "count": self.count,
            "errors": self.errors,
            "avgMs": self.mean_ms(),
            "minMs": self.min_ms(),
            "p50Ms": p50,
            "p95Ms": p95,
            "p99Ms": p99,
            "maxMs": self.max_ms(),
            "perSecond": self.count as f64 / seconds,
            "reasons": self.reasons,
        });
        // Its `…Ms` fields hold a score times 1000 (CLS).
        if kind == Kind::Custom && bt_sink::is_score(name) {
            row["unit"] = "score×1000".into();
        }
        row
    }
}

pub(crate) type SeriesKey = (Kind, String, Option<String>);
pub(crate) type SeriesEntries = IndexMap<SeriesKey, Stats, FxBuildHasher>;
pub(crate) type WindowEntries = IndexMap<SeriesKey, Window, FxBuildHasher>;
type Entries = IndexMap<(Kind, String), Stats>;

pub(crate) fn merge_series(target: &mut SeriesEntries, source: SeriesEntries) {
    for (key, stats) in source {
        match target.entry(key) {
            indexmap::map::Entry::Occupied(mut entry) => entry.get_mut().merge(stats),
            indexmap::map::Entry::Vacant(entry) => {
                entry.insert(stats);
            }
        }
    }
}

/// Completed requests for the CLI progress table. Each recorder owns one cache-line-aligned
/// counter block so workers write with plain relaxed stores and never lock or contend.
#[derive(Default, Clone, Copy)]
pub(crate) struct RequestTotals {
    pub count: u64,
    pub errors: u64,
    pub elapsed: Duration,
}

#[repr(align(64))]
#[derive(Default)]
pub(crate) struct WorkerCounters {
    pub requests: AtomicU64,
    pub errors: AtomicU64,
    pub browser_errors: AtomicU64,
    pub text_count: AtomicU64,
    pub text_errors: AtomicU64,
    pub text_elapsed_ns: AtomicU64,
}

type WorkerTotals = std::sync::Arc<WorkerCounters>;

mod user_samples;
pub(crate) use user_samples::UserSamples;

/// Live counters, readable from any thread while the run is going.
#[derive(Default)]
pub struct Progress {
    pub(crate) text_workers: Option<std::sync::Mutex<Vec<WorkerTotals>>>,
    pub(crate) worker_counters: std::sync::Mutex<Vec<WorkerTotals>>,
    pub(crate) first_request_claimed: std::sync::atomic::AtomicBool,
    pub requests: AtomicU64,
    pub errors: AtomicU64,
    /// Of `errors`, the failed requests of browsers ([`Sample::browser`]).
    pub browser_errors: AtomicU64,
    pub users: AtomicI64,
    pub max_users: AtomicI64,
    pub(crate) user_samples: Option<std::sync::Mutex<UserSamples>>,
    pub(crate) first_user: std::sync::OnceLock<std::time::Instant>,
    pub(crate) first_user_signal: std::sync::Weak<std::sync::mpsc::Sender<crate::runner::Report>>,
    pub users_started: AtomicU64,
    pub users_finished: AtomicU64,
    pub dropped_arrivals: AtomicU64,
    pub(crate) sse_arrival_types: crate::sse::ArrivalTypes,
}

impl Progress {
    pub(crate) fn total_requests(&self) -> u64 {
        let workers: u64 = self
            .worker_counters
            .lock()
            .unwrap()
            .iter()
            .map(|w| w.requests.load(Ordering::Relaxed))
            .sum();
        self.requests.load(Ordering::Relaxed) + workers
    }

    pub(crate) fn total_errors(&self) -> u64 {
        let workers: u64 = self
            .worker_counters
            .lock()
            .unwrap()
            .iter()
            .map(|w| w.errors.load(Ordering::Relaxed))
            .sum();
        self.errors.load(Ordering::Relaxed) + workers
    }

    pub(crate) fn total_browser_errors(&self) -> u64 {
        let workers: u64 = self
            .worker_counters
            .lock()
            .unwrap()
            .iter()
            .map(|w| w.browser_errors.load(Ordering::Relaxed))
            .sum();
        self.browser_errors.load(Ordering::Relaxed) + workers
    }
    pub(crate) fn start_user(&self) {
        if self.first_user.get().is_none() {
            let mut first = false;
            self.first_user.get_or_init(|| {
                let instant = std::time::Instant::now();
                self.increment_users();
                if let Some(signal) = self.first_user_signal.upgrade() {
                    let _ = signal.send(crate::runner::Report::FirstUser { instant });
                }
                first = true;
                instant
            });
            if first {
                return;
            }
        }
        self.increment_users();
    }

    fn increment_users(&self) {
        self.change_users(1, 1, 0);
    }

    pub(crate) fn change_users(&self, active_delta: i64, starts: u64, finishes: u64) {
        let mut timeline = self
            .user_samples
            .as_ref()
            .map(|s| s.lock().unwrap_or_else(|e| e.into_inner()));
        let active = self.users.fetch_add(active_delta, Ordering::Relaxed) + active_delta;
        let started = self.users_started.fetch_add(starts, Ordering::Relaxed) + starts;
        let finished = self.users_finished.fetch_add(finishes, Ordering::Relaxed) + finishes;
        if active_delta > 0 {
            self.max_users.fetch_max(active, Ordering::Relaxed);
        }
        if let Some(timeline) = timeline.as_mut() {
            timeline.changed(
                std::time::Instant::now(),
                active as i32,
                started as i32,
                finished as i32,
            );
        }
    }
}

/// One worker thread's results.
pub struct Recorder {
    worker_counters: WorkerTotals,
    track_text_totals: bool,
    local_requests: u64,
    local_errors: u64,
    local_browser_errors: u64,
    local_text_count: u64,
    local_text_errors: u64,
    local_text_elapsed_ns: u64,
    saw_first_request: bool,
    origin: std::time::Instant,
    wall_origin: std::time::SystemTime,
    precision: MetricsPrecision,
    pub(crate) retain_summary: bool,
    pub(crate) track_rpm: bool,
    pub(crate) track_histogram: bool,
    pub(crate) entries: SeriesEntries,
    pub(crate) request_bytes: (u64, u64),
    /// Script/lifecycle failures, separate from actual HTTP samples.
    pub script_errors: u64,
    /// Requests sent but cut off because the test was ending; not samples, not failures.
    pub interrupted: u64,
    pub progress: std::sync::Arc<Progress>,
    /// Print every request as it finishes (validation runs).
    pub trace: bool,
    pub(crate) sampler_name_rewrites: std::sync::Arc<[(regex::Regex, String)]>,
    /// What this worker recorded for its result sinks since the last hand-over; `None`
    /// without sinks.
    pub(crate) batch: Option<Batch>,
    pub(crate) sinks: Vec<Box<dyn WorkerSink>>,
    /// What the sinks store beyond the rows.
    pub(crate) wants: Wants,
    /// Print events as JSON lines instead of text, for the Studio.
    pub json: bool,
    /// What happened since the last hand-over, per name, for the live view.
    pub studio_details: bool,
    pending_scatter_points: bool,
    pub(crate) all_scatter: bool,
    pub(crate) scatter: Option<crate::runner::ScatterSeries>,
    pub recent_errors: std::collections::VecDeque<serde_json::Value>,
    pub window: Option<WindowEntries>,
    pub(crate) on_first_request: Option<Box<dyn FnOnce(&mut Recorder) + Send>>,
    /// The plan has a `retry`: results carry their attempt, and `report: last` holds them.
    pub retry: bool,
    /// Variables per request, for a validation run that prints events; empty otherwise.
    pub(crate) inspect: crate::exec::Inspect,
    /// A load run's diagnostics by a hash of their name and message: how often each was printed
    /// and how many were held back since (see `diagnostic`). At most REPEAT_KEYS of them.
    repeats: std::collections::HashMap<u64, Repeat>,
    /// The diagnostics that came once `repeats` was full: their count only.
    others: Repeat,
}

/// A load run prints the same diagnostic (name and message) REPEAT_SHOWN times per worker,
/// then once per REPEAT_EVERY with how many times it came meanwhile. A flow that fails at once
/// on every iteration otherwise prints tens of thousands of lines a second, which no reader,
/// Studio included, can keep up with. `script_errors` still counts every one.
const REPEAT_SHOWN: u32 = 5;
const REPEAT_EVERY: Duration = Duration::from_secs(10);
/// Different diagnostics a worker tells apart. A message with something unique in it (a
/// request id, a time) is a new one each time: past this many, they are only counted, and said
/// together once per REPEAT_EVERY, so a long failing run keeps a bounded table.
const REPEAT_KEYS: usize = 200;

struct Repeat {
    name: String,
    message: String,
    shown: u32,
    held: u64,
    since: std::time::Instant,
}

impl Repeat {
    fn new(name: &str, message: &str, now: std::time::Instant) -> Self {
        Repeat {
            name: name.to_owned(),
            message: message.to_owned(),
            shown: 0,
            held: 0,
            since: now,
        }
    }
}

fn repeat_key(name: &str, message: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    (name, message).hash(&mut hasher);
    hasher.finish()
}

/// A short stretch of results for one name.
#[derive(Default, Clone)]
pub struct Window {
    pub sent: u64,
    pub received: u64,
    pub error_types: std::collections::BTreeMap<String, u64>,
    pub points: std::collections::VecDeque<(u64, u64, bool)>,
    pub count: u64,
    pub errors: u64,
    pub total_us: u64,
    pub min_us: u64,
    pub max_us: u64,
}

fn micros_per_tick(precision: MetricsPrecision) -> u64 {
    match precision {
        MetricsPrecision::Milliseconds => 1000,
        MetricsPrecision::Microseconds => 1,
    }
}

impl Recorder {
    pub fn new(
        progress: std::sync::Arc<Progress>,
        trace: bool,
        precision: MetricsPrecision,
    ) -> Recorder {
        let worker_counters = WorkerTotals::default();
        progress
            .worker_counters
            .lock()
            .unwrap()
            .push(worker_counters.clone());
        let track_text_totals = if let Some(workers) = &progress.text_workers {
            workers.lock().unwrap().push(worker_counters.clone());
            true
        } else {
            false
        };
        Recorder {
            sampler_name_rewrites: Default::default(),
            worker_counters,
            track_text_totals,
            local_requests: 0,
            local_errors: 0,
            local_browser_errors: 0,
            local_text_count: 0,
            local_text_errors: 0,
            local_text_elapsed_ns: 0,
            saw_first_request: false,
            origin: std::time::Instant::now(),
            wall_origin: std::time::SystemTime::now(),
            precision,
            retain_summary: true,
            track_rpm: false,
            track_histogram: true,
            entries: SeriesEntries::default(),
            request_bytes: (0, 0),
            script_errors: 0,
            interrupted: 0,
            progress,
            trace,
            batch: None,
            sinks: Vec::new(),
            wants: Wants::default(),
            json: false,
            studio_details: false,
            pending_scatter_points: false,
            all_scatter: true,
            scatter: None,
            recent_errors: Default::default(),
            on_first_request: None,
            window: None,
            retry: false,
            inspect: Default::default(),
            repeats: Default::default(),
            others: Repeat::new("", "", std::time::Instant::now()),
        }
    }

    /// Results go to these sinks, handed over in batches.
    pub(crate) fn set_sinks(&mut self, sinks: Vec<Box<dyn WorkerSink>>, wants: Wants) {
        self.batch = (!sinks.is_empty()).then(Batch::default);
        self.sinks = sinks;
        self.wants = wants;
    }

    /// Hands what was recorded since the last time to every sink.
    pub(crate) fn hand_over(&mut self, handover: Handover) {
        if let Some(batch) = &mut self.batch {
            for sink in &mut self.sinks {
                sink.hand_over(batch, handover);
            }
            batch.clear();
        }
    }

    pub(crate) fn flush_studio_points(&mut self) {
        if !std::mem::take(&mut self.pending_scatter_points) {
            return;
        }
        let Some(window) = self.window.as_mut() else {
            return;
        };
        let rows: Vec<_> = window
            .iter_mut()
            .filter(|(_, w)| !w.points.is_empty())
            .map(|((kind, name, parent), w)| {
                serde_json::json!({
                    "kind": kind.as_str(),
                    "name": name, "parent": parent, "points": std::mem::take(&mut w.points),
                })
            })
            .collect();
        if !rows.is_empty() {
            println!("{}", serde_json::json!({"type":"rawPoints","rows":rows}));
        }
    }

    /// A validation event that is no sample (`held`, `browserMark`), printed among the samples.
    pub(crate) fn show_event(&self, event: serde_json::Value) {
        if self.trace && self.json {
            println!("{event}");
        }
    }

    /// Milliseconds from the clock origin of the samples' `startMs` to `at`.
    pub(crate) fn origin_ms(&self, at: std::time::Instant) -> f64 {
        at.saturating_duration_since(self.origin).as_secs_f64() * 1000.0
    }

    /// A diagnostic, with where it came from: the validation's flow (`flowId`, `flowName`) and
    /// the transaction whose failure it is (`transactionId`, `transaction`: its name), each
    /// left out when not known. `transactionId` is the id of that transaction's sample.
    pub fn diagnostic(
        &mut self,
        name: &str,
        message: &str,
        source_path: Option<&[String]>,
        flow: Option<(&str, &str)>,
        transaction: Option<(&str, &str)>,
    ) {
        self.script_errors += 1;
        // A validation shows every one, each with its transaction.
        let mut repeated = None;
        if !self.trace {
            let now = std::time::Instant::now();
            let key = repeat_key(name, message);
            if !self.repeats.contains_key(&key) && self.repeats.len() >= REPEAT_KEYS {
                let others = &mut self.others;
                if others.held == 0 {
                    others.since = now;
                }
                others.held += 1;
                if now.duration_since(others.since) >= REPEAT_EVERY {
                    self.print_others(now);
                }
                return;
            }
            let repeat = self
                .repeats
                .entry(key)
                .or_insert_with(|| Repeat::new(name, message, now));
            if repeat.shown < REPEAT_SHOWN {
                repeat.shown += 1;
                repeat.since = now;
            } else {
                repeat.held += 1;
                if now.duration_since(repeat.since) < REPEAT_EVERY {
                    return;
                }
                repeated = Some((
                    std::mem::take(&mut repeat.held),
                    now.duration_since(repeat.since),
                ));
                repeat.since = now;
            }
        }
        self.print_diagnostic(name, message, source_path, flow, transaction, repeated);
    }

    /// Prints a diagnostic; `repeated`: how many times it came, this one included, over how
    /// long, while it was held back.
    fn print_diagnostic(
        &self,
        name: &str,
        message: &str,
        source_path: Option<&[String]>,
        flow: Option<(&str, &str)>,
        transaction: Option<(&str, &str)>,
        repeated: Option<(u64, Duration)>,
    ) {
        let message = match repeated {
            Some((count, over)) => std::borrow::Cow::Owned(format!(
                "{message}\n    ({count} more {} in the last {:.0} s; a load run shows the same error {REPEAT_SHOWN} times, then once every {} s)",
                if count == 1 { "time" } else { "times" },
                over.as_secs_f64().max(1.0),
                REPEAT_EVERY.as_secs(),
            )),
            None => std::borrow::Cow::Borrowed(message),
        };
        let message = message.as_ref();
        crate::run_log::record(format_args!("[error] {name}: {message}"));
        if self.json {
            let mut event = serde_json::json!({"type":"diagnostic", "severity":"error", "name":name, "message":message, "sourcePath":source_path});
            if let Some((count, _)) = repeated {
                event["repeated"] = count.into();
            }
            if let Some((id, flow)) = flow {
                event["flowId"] = id.into();
                event["flowName"] = flow.into();
            }
            if let Some((id, tx)) = transaction {
                event["transactionId"] = id.into();
                event["transaction"] = tx.into();
            }
            println!("{event}");
        } else {
            eprintln!("{name}: {message}");
        }
    }

    pub fn record(&mut self, sample: &Sample) {
        self.record_at(sample, std::time::SystemTime::now());
    }

    pub(crate) fn record_at(&mut self, sample: &Sample, end: std::time::SystemTime) {
        let mut name = std::borrow::Cow::Borrowed(sample.name);
        if sample.kind == Kind::Request {
            for (pattern, replacement) in self.sampler_name_rewrites.iter() {
                if let std::borrow::Cow::Owned(next) =
                    pattern.replace_all(&name, regex::NoExpand(replacement))
                {
                    name = std::borrow::Cow::Owned(next);
                }
            }
        }
        let renamed;
        let sample = if let std::borrow::Cow::Owned(ref name) = name {
            renamed = Sample { name, ..*sample };
            &renamed
        } else {
            sample
        };
        let mut attempt = None;
        // Only plans with a `retry` look for the attempt a result belongs to.
        if self.retry
            && let Some(current) = crate::exec::Attempt::current()
        {
            attempt = Some(current.number);
            if let Some(holder) = current.holder() {
                holder.hold(self.keep(sample, current.number, end));
                return;
            }
        }
        self.write(sample, end, attempt, None);
    }

    /// An owned copy of a result whose attempt may still be dropped (`report: last`).
    fn keep(&self, sample: &Sample, attempt: u32, end: std::time::SystemTime) -> Kept {
        Kept {
            recording_id: sample.recording_id.map(str::to_owned),
            transaction_id: sample.transaction_id.map(str::to_owned),
            transaction_started: sample.transaction_started,
            source_path: sample.source_path.map(<[String]>::to_vec),
            kind: sample.kind,
            name: sample.name.to_owned(),
            ok: sample.ok,
            elapsed: sample.elapsed,
            latency: sample.latency,
            connect: sample.connect,
            sent: sample.sent,
            received: sample.received,
            status: sample.status,
            error: sample.error.map(str::to_owned),
            parent: sample.parent.map(str::to_owned),
            detail: sample.detail.map(|d| KeptDetail {
                url: d.url.to_owned(),
                assertions: d.assertions.to_owned(),
                message: d.message.to_owned(),
                request_headers: d.request_headers.to_owned(),
                response_headers: d.response_headers.to_owned(),
                response_body: d.response_body.map(str::to_owned),
                request_body: d.request_body.map(str::to_owned),
                protocol: d.protocol.to_owned(),
                screenshot: d
                    .screenshot
                    .map(|s| (s.mime_type.to_owned(), s.data.to_owned())),
            }),
            browser: sample.browser,
            end,
            attempt,
            event: (self.trace && self.json)
                .then(|| self.event(sample, Some(attempt), end).to_string()),
        }
    }

    /// Records a result that was held until its attempt was known to count.
    pub(crate) fn write_kept(&mut self, kept: &Kept) {
        let detail = kept.detail.as_ref().map(|d| ErrorDetail {
            url: &d.url,
            assertions: &d.assertions,
            message: &d.message,
            request_headers: &d.request_headers,
            response_headers: &d.response_headers,
            response_body: d.response_body.as_deref(),
            request_body: d.request_body.as_deref(),
            protocol: &d.protocol,
            screenshot: d
                .screenshot
                .as_ref()
                .map(|(mime_type, data)| bt_sink::Screenshot { mime_type, data }),
        });
        // The retained event already carries the flow identity.
        let sample = Sample {
            recording_id: kept.recording_id.as_deref(),
            transaction_id: kept.transaction_id.as_deref(),
            transaction_started: kept.transaction_started,
            source_path: kept.source_path.as_deref(),
            ok: kept.ok,
            elapsed: kept.elapsed,
            latency: kept.latency,
            connect: kept.connect,
            sent: kept.sent,
            received: kept.received,
            status: kept.status,
            error: kept.error.as_deref(),
            parent: kept.parent.as_deref(),
            detail: detail.as_ref(),
            browser: kept.browser,
            ..Sample::new(kept.kind, &kept.name)
        };
        self.write(&sample, kept.end, Some(kept.attempt), kept.event.as_deref());
    }

    fn event(
        &self,
        sample: &Sample,
        attempt: Option<u32>,
        end: std::time::SystemTime,
    ) -> serde_json::Value {
        let ms = match self.precision {
            MetricsPrecision::Milliseconds => bt_sink::rounded_millis(sample.elapsed) as f64,
            MetricsPrecision::Microseconds => crate::http::millis(sample.elapsed),
        };
        let measured_start = sample
            .response_stats
            .and_then(|stats| stats.started)
            .or_else(|| {
                (sample.kind == Kind::Transaction)
                    .then_some(sample.transaction_started)
                    .flatten()
            });
        let wall_start = measured_start
            .map(|start| self.wall_origin + start.saturating_duration_since(self.origin))
            .unwrap_or_else(|| {
                end.checked_sub(sample.elapsed)
                    .unwrap_or(std::time::UNIX_EPOCH)
            });
        let since_origin = wall_start
            .duration_since(self.wall_origin)
            .unwrap_or_default();
        let mut event = serde_json::json!({
            "type": "sample",
            "kind": sample.kind.as_str(),
            "name": sample.name,
            "sourcePath": sample.source_path,
            "ok": sample.ok,
            "status": sample.status,
            "ms": ms,
            "sent": sample.sent,
            "received": sample.received,
            "transaction": sample.parent,
            "transactionId": sample.transaction_id,
            "transactionStartMs": sample.transaction_started.map(|start| start.saturating_duration_since(self.origin).as_secs_f64() * 1000.0),
            "startMs": since_origin.as_secs_f64() * 1000.0,
            "startEpochMs": wall_start.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64,
            "error": sample.error,
            "url": sample.detail.map(|d| d.url),
            "requestHeaders": sample.detail.map(|d| d.request_headers),
            "responseHeaders": sample.detail.map(|d| d.response_headers),
            "responseBody": sample.detail.and_then(|d| d.response_body),
            "requestBody": sample.detail.and_then(|d| d.request_body),
            "protocol": sample.detail.map(|d| d.protocol),
            "attemptedIp": sample.attempted_ip,
            "responseStats": sample.response_stats,
        });
        if sample.kind == Kind::Custom {
            event["latencyMs"] = (sample.latency.as_secs_f64() * 1000.0).into();
            event["connectMs"] = sample.connect.map(|d| d.as_secs_f64() * 1000.0).into();
            event["endMs"] = (end
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64)
                .into();
        }
        if sample.kind == Kind::Transaction {
            // A failed browser transaction: its error, whole, beside the page URL.
            if let Some(detail) = sample.detail {
                event["error"] = detail.message.into();
            }
            if let Some(screenshot) = sample.screenshot {
                event["screenshot"] = screenshot.clone();
            }
            if let Some(filtered) = sample.filtered {
                event["filtered"] = filtered.clone();
            }
            if let Some(page) = sample.page {
                event["page"] = page.clone();
            }
        }
        if let Some(metric) = sample.page_metric {
            event["pageMetric"] = metric.clone();
        }
        if let Some((id, name)) = sample.flow {
            event["flowId"] = id.into();
            event["flowName"] = name.into();
        }
        if let Some(attempt) = attempt {
            event["attempt"] = attempt.into();
        }
        // The variables and `id` of the request that just finished.
        if sample.kind == Kind::Request
            && let Some(shown) = self.inspect.take()
            && sample.detail.is_some()
            && let Some(fields) = event.as_object_mut()
        {
            fields.extend(shown);
        }
        event
    }

    fn write(
        &mut self,
        sample: &Sample,
        end: std::time::SystemTime,
        attempt: Option<u32>,
        event: Option<&str>,
    ) {
        let ticks = match self.precision {
            MetricsPrecision::Milliseconds => bt_sink::rounded_millis(sample.elapsed) as u64,
            MetricsPrecision::Microseconds => sample.elapsed.as_micros() as u64,
        };
        if let Some(batch) = &mut self.batch {
            let wants = self.wants;
            // Only failed requests have a detail; what no sink stores is left out.
            let filtered;
            let detail = match sample.detail {
                Some(detail) if wants.error_details => {
                    filtered = ErrorDetail {
                        response_body: detail.response_body.filter(|_| wants.response_bodies),
                        ..*detail
                    };
                    Some(&filtered)
                }
                _ => None,
            };
            batch.push(&bt_sink::Row {
                kind: sample.kind,
                end,
                name: sample.name,
                transaction: sample.parent,
                ok: sample.ok,
                status: sample.status,
                elapsed: sample.elapsed,
                latency: sample.latency,
                connect: sample.connect,
                sent: sample.sent,
                received: sample.received,
                error: sample.error,
                attempt,
                detail,
            });
        }
        if sample.kind != Kind::Transaction && !sample.ok {
            self.local_errors += 1;
            self.worker_counters
                .errors
                .store(self.local_errors, Ordering::Relaxed);
            if sample.browser {
                self.local_browser_errors += 1;
                self.worker_counters
                    .browser_errors
                    .store(self.local_browser_errors, Ordering::Relaxed);
            }
        }
        let first_request = if sample.kind == Kind::Request {
            if self.track_text_totals {
                self.local_text_count += 1;
                self.local_text_errors += u64::from(!sample.ok);
                self.local_text_elapsed_ns = self
                    .local_text_elapsed_ns
                    .saturating_add(sample.elapsed.as_nanos().min(u64::MAX as u128) as u64);
                self.worker_counters
                    .text_count
                    .store(self.local_text_count, Ordering::Relaxed);
                self.worker_counters
                    .text_errors
                    .store(self.local_text_errors, Ordering::Relaxed);
                self.worker_counters
                    .text_elapsed_ns
                    .store(self.local_text_elapsed_ns, Ordering::Relaxed);
            }
            self.local_requests += 1;
            self.worker_counters
                .requests
                .store(self.local_requests, Ordering::Relaxed);
            self.request_bytes.0 += sample.sent;
            self.request_bytes.1 += sample.received;
            if !self.saw_first_request {
                self.saw_first_request = true;
                !self
                    .progress
                    .first_request_claimed
                    .swap(true, Ordering::Relaxed)
            } else {
                false
            }
        } else {
            false
        };
        let mut cached_end_ms = None;
        let mut end_ms = || {
            *cached_end_ms.get_or_insert_with(|| {
                end.duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64
            })
        };
        if self.studio_details && sample.kind != Kind::Transaction && !sample.ok {
            let mut error = self.event(sample, attempt, end);
            error["errorType"] = bt_sink::error_type(
                sample.status,
                sample.kind == Kind::Custom,
                sample.error.unwrap_or(""),
            )
            .into();
            error["rec"] = sample.recording_id.into();
            error["connectMs"] = sample.connect.map(|d| d.as_secs_f64() * 1000.).into();
            error["endMs"] = end_ms().into();
            if self.recent_errors.len() == 20 {
                self.recent_errors.pop_front();
            }
            self.recent_errors.push_back(error);
        }
        if let Some(window) = &mut self.window {
            let lookup = SeriesKeyRef(sample.kind, sample.name, sample.parent);
            let entry = if let Some(existing) = window.get_mut(&lookup) {
                existing
            } else {
                let key = (
                    sample.kind,
                    sample.name.to_owned(),
                    sample.parent.map(str::to_owned),
                );
                window.entry(key).or_default()
            };
            // The live event format carries microseconds for both precisions.
            let us = ticks * micros_per_tick(self.precision);
            if self.studio_details
                && (self.all_scatter
                    || self.scatter.as_ref().is_some_and(|(kind, name, parent)| {
                        kind == sample.kind.as_str()
                            && name == sample.name
                            && parent.as_deref() == sample.parent
                    }))
            {
                if entry.points.len() == 128 {
                    entry.points.pop_front();
                }
                // Scatter points keep their completion time even when a retry delays publication.
                entry.points.push_back((end_ms(), us, sample.ok));
                self.pending_scatter_points = true;
            }
            entry.min_us = if entry.count == 0 {
                us
            } else {
                entry.min_us.min(us)
            };
            entry.count += 1;
            entry.errors += u64::from(!sample.ok);
            if sample.kind == Kind::Request {
                entry.sent += sample.sent;
                entry.received += sample.received;
            }
            if !sample.ok && sample.kind != Kind::Transaction {
                let label = bt_sink::error_type(
                    sample.status,
                    sample.kind == Kind::Custom,
                    sample.error.unwrap_or(""),
                );
                *entry.error_types.entry(label).or_default() += 1;
            }
            entry.total_us += us;
            entry.max_us = entry.max_us.max(us);
        }
        if self.trace && self.json {
            match event {
                Some(line) => println!("{line}"),
                None => println!("{}", self.event(sample, attempt, end)),
            }
        } else if self.trace {
            let label = if sample.kind != Kind::Request {
                sample.kind.as_str().to_owned()
            } else if sample.status == 0 {
                "---".to_owned()
            } else {
                sample.status.to_string()
            };
            let mark = if sample.ok { "ok  " } else { "FAIL" };
            let size = if sample.kind == Kind::Request {
                format!("{} B", sample.received)
            } else {
                "—".to_owned()
            };
            println!(
                "  {mark:<6} {label:>11} {:>9} {size:>12}  {}",
                human(sample.elapsed),
                sample.name
            );
            if let Some(error) = sample.error {
                println!("       {error}");
            }
        }
        if self.retain_summary {
            // Thresholds and Studio both identify requests by their enclosing transaction.
            let lookup = SeriesKeyRef(sample.kind, sample.name, sample.parent);
            let stats = if let Some(existing) = self.entries.get_mut(&lookup) {
                existing
            } else {
                let key = (
                    sample.kind,
                    sample.name.to_owned(),
                    sample.parent.map(str::to_owned),
                );
                let precision = self.precision;
                let track_histogram = self.track_histogram;
                self.entries
                    .entry(key)
                    .or_insert_with(|| Stats::new_with_histogram(precision, track_histogram))
            };
            if self.track_rpm && sample.ok && sample.kind != Kind::Custom {
                stats.record_rpm_second(end_ms() / 1000);
            }
            stats.count += 1;
            stats.sent += sample.sent;
            stats.received += sample.received;
            stats.total_ticks += u128::from(ticks);
            stats.min_ticks = stats.min_ticks.min(ticks);
            stats.max_ticks = stats.max_ticks.max(ticks);
            if let Some(times) = &mut stats.times {
                let _ = times.record(ticks);
            }
            if sample.ok {
                // Match the whole-millisecond response time written to BreakTest DB.
                let ms = match self.precision {
                    MetricsPrecision::Milliseconds => ticks,
                    MetricsPrecision::Microseconds => ticks / 1000,
                }
                .min(i32::MAX as u64) as i32;
                stats.record_ms(ms, 1);
            } else {
                stats.errors += 1;
                let reason = sample.error.unwrap_or("failed");
                let reason = reason.split('\n').next().unwrap_or(reason);
                if let Some(count) = stats.reasons.get_mut(reason) {
                    *count += 1;
                } else {
                    stats.reasons.insert(reason.to_owned(), 1);
                }
            }
        }
        if first_request && let Some(publish) = self.on_first_request.take() {
            publish(self);
        }
    }

    /// The diagnostics past REPEAT_KEYS held back since they were last said: their count.
    fn print_others(&mut self, now: std::time::Instant) {
        let count = std::mem::take(&mut self.others.held);
        let over = now.duration_since(self.others.since);
        self.others.since = now;
        let message = format!(
            "{count} more {} with other messages in the last {:.0} s, not shown: a load run tells {REPEAT_KEYS} different errors apart per worker thread and counts the rest",
            if count == 1 { "error" } else { "errors" },
            over.as_secs_f64().max(1.0),
        );
        crate::run_log::record(format_args!("[error] Errors: {message}"));
        if self.json {
            println!(
                "{}",
                serde_json::json!({"type":"diagnostic", "severity":"error", "name":"Errors", "message":message, "sourcePath":null, "others":count})
            );
        } else {
            eprintln!("Errors: {message}");
        }
    }

    /// The diagnostics held back since they were last printed, each once with its count.
    pub(crate) fn flush_repeats(&mut self) {
        let now = std::time::Instant::now();
        let mut held: Vec<_> = self
            .repeats
            .values_mut()
            .filter(|repeat| repeat.held > 0)
            .map(|repeat| {
                let over = now.duration_since(repeat.since);
                repeat.since = now;
                (
                    repeat.name.clone(),
                    repeat.message.clone(),
                    std::mem::take(&mut repeat.held),
                    over,
                )
            })
            .collect();
        held.sort();
        for (name, message, count, over) in held {
            self.print_diagnostic(&name, &message, None, None, None, Some((count, over)));
        }
        if self.others.held > 0 {
            self.print_others(now);
        }
    }

    pub fn merge(&mut self, mut other: Recorder) {
        other.flush_repeats();
        debug_assert_eq!(self.precision, other.precision);
        self.script_errors += other.script_errors;
        self.interrupted += other.interrupted;
        self.request_bytes.0 += other.request_bytes.0;
        self.request_bytes.1 += other.request_bytes.1;
        merge_series(&mut self.entries, other.entries);
    }

    pub(crate) fn finish_entries(
        &mut self,
        elapsed: Duration,
        events: bool,
    ) -> (Entries, Option<Vec<serde_json::Value>>) {
        self.flush_repeats();
        let seconds = elapsed.as_secs_f64().max(0.001);
        let mut event_rows = events.then(|| Vec::with_capacity(self.entries.len()));
        let mut entries = Entries::new();
        for ((kind, name, parent), stats) in std::mem::take(&mut self.entries) {
            if let Some(rows) = &mut event_rows {
                let mut row = stats.json(kind, &name, seconds);
                row["parent"] = parent.into();
                rows.push(row);
            }
            let key = (kind, name);
            if let Some(previous) = entries.get_mut(&key) {
                previous.merge(stats);
            } else {
                entries.insert(key, stats);
            }
        }
        (entries, event_rows)
    }
}

/// The merged results of a run.
pub struct Summary {
    pub(crate) validation: bool,
    pub thresholds: crate::thresholds::ThresholdReport,
    pub metrics_precision: MetricsPrecision,
    /// Per-series statistics. Database-only runs retain these when thresholds are configured.
    pub entries: IndexMap<(Kind, String), Stats>,
    pub(crate) event_rows: Option<Vec<serde_json::Value>>,
    pub(crate) requests: u64,
    pub(crate) errors: u64,
    /// Of `errors`, the failed requests of browsers: request-level errors that fail no
    /// transaction, flow or validation.
    pub browser_errors: u64,
    pub(crate) request_bytes: (u64, u64),
    /// Script/lifecycle failures, separate from actual HTTP samples.
    pub script_errors: u64,
    pub elapsed: Duration,
    pub max_users: i64,
    pub dropped_arrivals: u64,
    /// Requests sent but cut off because the test was ending (its duration, or Stop): not
    /// samples, not in the errors, the CSV or BreakTest DB.
    pub interrupted: u64,
    /// From the launch of the process to the first byte sent, with the start-up phases.
    pub time_to_first_byte: Option<Duration>,
    pub startup_phases: Vec<(&'static str, Duration)>,
    /// What was written to BreakTest DB, or why that failed.
    pub written: Option<Result<bt_sink::Written, String>>,
    pub csv_written: Option<Result<u64, String>>,
    /// Why the run ended before its time: a worker or virtual user failed. The results are
    /// what was measured until then.
    pub failure: Option<String>,
    /// For a run with a browser flow: `measured` when bt started the browsers and measured
    /// their processes, `external` when they ran behind `--browser-endpoint`, unmeasured.
    pub browser_resources: Option<&'static str>,
}

impl Summary {
    /// Studio records custom series identities because the Enterprise request
    /// stream also accepts custom samples with regular HTTP status codes.
    pub fn custom_series(&self) -> Option<Vec<(&str, Option<&str>)>> {
        Some(
            self.event_rows
                .as_ref()?
                .iter()
                .filter(|r| r["kind"] == "custom")
                .filter_map(|r| Some((r["name"].as_str()?, r["parent"].as_str())))
                .collect(),
        )
    }

    /// The results as JSON, for tools and the Studio.
    pub fn to_json(&self) -> serde_json::Value {
        let seconds = self.elapsed.as_secs_f64().max(0.001);
        let rows = self.event_rows.clone().unwrap_or_else(|| {
            self.entries
                .iter()
                .map(|((kind, name), stats)| stats.json(*kind, name, seconds))
                .collect()
        });
        let mut summary = serde_json::json!({
            "type": "summary",
            "metricsPrecision": self.metrics_precision,
            "seconds": seconds,
            "requests": self.requests(),
            "errors": self.errors(),
            "browserErrors": self.browser_errors,
            "scriptErrors": self.script_errors,
            "interrupted": self.interrupted,
            "droppedArrivals": self.dropped_arrivals,
            "rows": rows,
            "thresholds": self.thresholds.results,
            "thresholdBaseline": self.thresholds.baseline,
            "startupMs": self.time_to_first_byte.map(|d| d.as_secs_f64() * 1000.0),
            "csv": match &self.csv_written {
                Some(Ok(rows)) => serde_json::json!({ "rows": rows }),
                Some(Err(error)) => serde_json::json!({ "error": error }),
                None => serde_json::Value::Null,
            },
            "written": match &self.written {
                Some(Ok(totals)) => serde_json::json!({ "requestRows": totals.rows, "batches": totals.batches }),
                Some(Err(message)) => serde_json::json!({ "error": message }),
                None => serde_json::Value::Null,
            },
        });
        if let Some(failure) = &self.failure {
            summary["failure"] = failure.as_str().into();
        }
        if let Some(state) = self.browser_resources {
            summary["browserResources"] = state.into();
        }
        summary
    }

    pub fn requests(&self) -> u64 {
        self.requests
    }

    pub fn errors(&self) -> u64 {
        self.errors
    }
}

pub fn human(duration: Duration) -> String {
    let us = duration.as_micros() as f64;
    if us >= 1_000_000.0 {
        format!("{:.2} s", us / 1e6)
    } else if us >= 1000.0 {
        format!("{:.1} ms", us / 1e3)
    } else {
        format!("{us:.0} µs")
    }
}

/// A score recorded times 1000 as a duration (CLS): `0.075`.
fn score_text(duration: Duration) -> String {
    format!("{:.3}", duration.as_secs_f64())
}

impl Summary {
    fn fmt_series(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let seconds = self.elapsed.as_secs_f64().max(0.001);
        for (kind, title) in [
            (Kind::Transaction, "Transactions"),
            (Kind::Request, "Requests"),
            (Kind::Custom, "Custom samples"),
        ] {
            let rows: Vec<_> = self
                .entries
                .iter()
                .filter(|((k, _), _)| *k == kind)
                .collect();
            if rows.is_empty() {
                continue;
            }
            let width = rows
                .iter()
                .map(|((_, name), _)| name.chars().count())
                .max()
                .unwrap_or(4)
                .clamp(12, 48);
            writeln!(
                f,
                "\n{title:<width$} {:>9} {:>7} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9}",
                "count", "errors", "avg", "p50", "p95", "p99", "max", "per s"
            )?;
            for ((_, name), stats) in rows {
                // A page metric's score (CLS) is recorded times 1000 as milliseconds.
                let score = kind == Kind::Custom && bt_sink::is_score(name);
                let human = |d: Duration| if score { score_text(d) } else { human(d) };
                let [p50, p95, p99] = stats.reported_percentiles().map(|value| {
                    value
                        .map(|ms| {
                            if score {
                                format!("{:.3}", ms / 1000.0)
                            } else {
                                format!("{ms:.2} ms")
                            }
                        })
                        .unwrap_or_else(|| "—".into())
                });
                let shown: String = name.chars().take(width).collect();
                writeln!(
                    f,
                    "{shown:<width$} {:>9} {:>7} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9.1}",
                    stats.count,
                    stats.errors,
                    human(Duration::from_micros(stats.mean_us() as u64)),
                    p50,
                    p95,
                    p99,
                    human(Duration::from_micros(
                        stats.max_ticks * stats.micros_per_tick
                    )),
                    stats.count as f64 / seconds
                )?;
            }
        }
        Ok(())
    }
}

impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let seconds = self.elapsed.as_secs_f64().max(0.001);
        if !self.validation {
            self.fmt_series(f)?;
        }
        let mut reasons: BTreeMap<&str, u64> = BTreeMap::new();
        for ((kind, _), stats) in &self.entries {
            if *kind != Kind::Transaction {
                for (reason, count) in &stats.reasons {
                    *reasons.entry(reason).or_insert(0) += count;
                }
            }
        }
        if !reasons.is_empty() {
            writeln!(f, "\nErrors")?;
            let mut sorted: Vec<_> = reasons.into_iter().collect();
            sorted.sort_by_key(|entry| std::cmp::Reverse(entry.1));
            for (reason, count) in sorted.into_iter().take(10) {
                writeln!(f, "{count:>9}  {reason}")?;
            }
        }
        let (sent, received) = self.request_bytes;
        writeln!(
            f,
            "\n{} requests in {:.1} s ({:.1}/s), {} failed samples, {:.1} MB received, {:.1} MB sent",
            self.requests(),
            seconds,
            self.requests() as f64 / seconds,
            self.errors(),
            received as f64 / 1e6,
            sent as f64 / 1e6
        )?;
        if self.script_errors > 0 {
            writeln!(
                f,
                "{} script/lifecycle errors (not HTTP samples)",
                self.script_errors
            )?;
        }
        if self.interrupted > 0 {
            writeln!(
                f,
                "{} requests in flight when the test ended were interrupted (not samples, not failures)",
                self.interrupted
            )?;
        }
        if let Some(start) = self.time_to_first_byte {
            let phases: Vec<String> = self
                .startup_phases
                .iter()
                .map(|(name, at)| format!("{name} at {}", human(*at)))
                .collect();
            let detail = if phases.is_empty() {
                String::new()
            } else {
                format!(" ({})", phases.join(", "))
            };
            writeln!(
                f,
                "Start-up: first byte sent {} after launch{detail}",
                human(start)
            )?;
        }
        match &self.written {
            Some(Ok(totals)) => writeln!(
                f,
                "BreakTest DB: {} request rows in {} batches, {:.1} MB sent, {} retries",
                totals.rows,
                totals.batches,
                totals.wire_bytes as f64 / 1e6,
                totals.retries
            )?,
            Some(Err(message)) => writeln!(
                f,
                "BreakTest DB: FAILED, results are incomplete there: {message}"
            )?,
            None => {}
        }
        match &self.csv_written {
            Some(Ok(rows)) => writeln!(f, "CSV: {rows} sample rows written")?,
            Some(Err(error)) => writeln!(f, "CSV: FAILED, results are incomplete: {error}")?,
            None => {}
        }
        if self.dropped_arrivals > 0 {
            writeln!(
                f,
                "{} arrivals were dropped because `maxUsers` was reached",
                self.dropped_arrivals
            )?;
        }
        if let Some(failure) = &self.failure {
            writeln!(f, "Run FAILED, results are incomplete: {failure}")?;
        }
        for result in &self.thresholds.results {
            let rule = &result.rule;
            let measured = result
                .reason
                .map(str::to_owned)
                .or_else(|| result.observed.map(|v| v.to_string()))
                .unwrap_or_default();
            writeln!(
                f,
                "Threshold {}: {:?} {} {:?} (observed {}, required {} {})",
                if result.passed { "PASS" } else { "FAIL" },
                rule.scope,
                rule.transaction.as_ref().map_or_else(
                    || rule.name.as_deref().unwrap_or("(all)").to_owned(),
                    |tx| format!("{tx} › {}", rule.name.as_deref().unwrap_or("(all)"))
                ),
                rule.metric,
                measured,
                rule.condition,
                rule.limit
            )?;
        }
        if !self.validation {
            let rules = &self.thresholds.results;
            if rules.is_empty() {
                writeln!(f, "No thresholds were configured to validate this run.")?;
            } else if rules.len() > 1 {
                let passed = rules.iter().filter(|rule| rule.passed).count();
                let verdict = if passed == rules.len() {
                    "PASS"
                } else {
                    "FAIL"
                };
                writeln!(
                    f,
                    "Thresholds {verdict}: {passed} of {} passed",
                    rules.len()
                )?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod timing_tests {
    use super::*;

    #[test]
    fn peak_rpm_merges_seconds_before_selecting_a_rolling_window() {
        let mut a = Stats::new(MetricsPrecision::Milliseconds);
        a.successful_by_second.extend([(10, 5), (69, 3), (70, 4)]);
        assert_eq!(a.peak_rpm(), 8);
        let mut b = Stats::new(MetricsPrecision::Milliseconds);
        b.successful_by_second.extend([(70, 2), (150, 7)]);
        a.merge_timings(&b);
        assert_eq!(a.peak_rpm(), 9);
    }

    #[test]
    fn live_and_final_aggregates_use_network_samples_across_worker_merges() {
        for precision in [
            MetricsPrecision::Milliseconds,
            MetricsPrecision::Microseconds,
        ] {
            aggregated_network_samples(precision);
        }
    }

    fn aggregated_network_samples(precision: MetricsPrecision) {
        let mut first = Recorder::new(Default::default(), false, precision);
        let mut second = Recorder::new(Default::default(), false, precision);
        first.window = Some(Default::default());
        second.window = Some(Default::default());
        let durations = [0, 186_499, 186_500, 186_866];
        for (index, us) in durations.into_iter().enumerate() {
            let stats = crate::http::ResponseStats {
                total_ms: us as f64 / 1000.0,
                overhead_ms: 1000.0,
                ..Default::default()
            };
            let recorder = if index < 2 { &mut first } else { &mut second };
            recorder.record(&Sample {
                response_stats: Some(&stats),
                elapsed: Duration::from_micros(us),
                status: 200,
                ..Sample::new(Kind::Request, "network")
            });
        }
        let key = (Kind::Request, "network".to_owned());
        let live_key = (key.0, key.1.clone(), None);
        let live_sum = first.window.as_ref().unwrap()[&live_key].total_us
            + second.window.as_ref().unwrap()[&live_key].total_us;
        let scale = micros_per_tick(precision);
        assert_eq!(
            live_sum,
            match precision {
                MetricsPrecision::Milliseconds => 560_000,
                MetricsPrecision::Microseconds => durations.iter().sum(),
            }
        );
        first.merge(second);
        let elapsed = Duration::from_secs(5);
        let (entries, event_rows) = first.finish_entries(elapsed, true);
        let stats = &entries[&key];
        assert_eq!(stats.mean_ms(), live_sum as f64 / 4.0 / 1000.0);
        assert_eq!(stats.times.as_ref().unwrap().min(), 0); // no network operation must remain zero
        assert!(stats.times.as_ref().unwrap().value_at_quantile(0.99) * scale < 188_000); // never includes the 1s overhead
        let summary = Summary {
            validation: false,
            max_users: 0,
            thresholds: Default::default(),
            metrics_precision: precision,
            script_errors: 0,
            interrupted: 0,
            entries,
            event_rows,
            requests: 4,
            errors: 0,
            browser_errors: 0,
            request_bytes: first.request_bytes,
            elapsed,
            dropped_arrivals: 7,
            time_to_first_byte: None,
            startup_phases: vec![],
            written: None,
            csv_written: None,
            failure: None,
            browser_resources: None,
        };
        assert_eq!(summary.to_json()["droppedArrivals"], 7);
        assert!(summary.to_json().get("browserResources").is_none());
        let row = &summary.to_json()["rows"][0];
        assert_eq!(
            row["avgMs"].as_f64().unwrap(),
            live_sum as f64 / 4.0 / 1000.0
        );
        assert_eq!(row["minMs"].as_f64(), Some(0.0));
        assert_eq!(
            row["p95Ms"].as_f64(),
            Some(match precision {
                MetricsPrecision::Milliseconds => 187.0,
                MetricsPrecision::Microseconds => 186.0,
            })
        );
    }
}

#[cfg(test)]
mod attempt_tests {
    use super::*;

    #[test]
    fn scatter_points_keep_request_and_transaction_completion_times() {
        let mut recorder = Recorder::new(Default::default(), false, MetricsPrecision::Microseconds);
        recorder.studio_details = true;
        recorder.window = Some(Default::default());
        let completed = std::time::UNIX_EPOCH + Duration::from_millis(1234);
        for kind in [Kind::Request, Kind::Transaction] {
            let sample = Sample {
                elapsed: Duration::from_millis(40),
                status: 200,
                ..Sample::new(kind, "pay")
            };
            let held = recorder.keep(&sample, 2, completed);
            recorder.write_kept(&held);
            let window = &recorder.window.as_ref().unwrap()[&(kind, "pay".into(), None)];
            assert_eq!(window.points.front(), Some(&(1234, 40_000, true)));
        }
    }

    #[test]
    fn sample_events_carry_the_attempt_only_inside_a_retry() {
        let recorder = Recorder::new(Default::default(), true, MetricsPrecision::Microseconds);
        let sample = Sample {
            status: 500,
            ..Sample::failed_request("pay", "500")
        };
        assert_eq!(
            recorder.event(&sample, Some(2), std::time::SystemTime::now())["attempt"],
            2
        );
        assert!(
            recorder
                .event(&sample, None, std::time::SystemTime::now())
                .get("attempt")
                .is_none()
        );
    }

    #[test]
    fn series_key_ref_matches_owned_hash_and_percentiles_span_fast_and_overflow_buckets() {
        use std::hash::{BuildHasher, Hash, Hasher};
        for parent in [None, Some("tx")] {
            let owned: SeriesKey = (Kind::Request, "home".to_owned(), parent.map(str::to_owned));
            let borrowed = SeriesKeyRef(Kind::Request, "home", parent);
            let mut h1 = FxBuildHasher.build_hasher();
            let mut h2 = FxBuildHasher.build_hasher();
            owned.hash(&mut h1);
            borrowed.hash(&mut h2);
            assert_eq!(h1.finish(), h2.finish());
            assert!(indexmap::Equivalent::equivalent(&borrowed, &owned));
        }

        let mut stats = Stats::new_with_histogram(MetricsPrecision::Microseconds, false);
        for ms in [0, 5, 10, 50, 100, 500, 4095, 4096, 8000, 12000] {
            stats.count += 1;
            stats.min_ticks = stats.min_ticks.min(ms as u64 * 1000);
            stats.max_ticks = stats.max_ticks.max(ms as u64 * 1000);
            stats.record_ms(ms, 1);
            stats.record_rpm_second(100);
        }
        stats.record_rpm_second(101);
        assert_eq!(stats.min_ms(), 0.0);
        assert_eq!(stats.max_ms(), 12000.0);
        assert_eq!(stats.peak_rpm(), 11);
        let [p50, p95, p99] = stats.reported_percentiles();
        assert_eq!(p50, Some(300.0));
        assert!((p95.unwrap() - 10200.0).abs() < 1e-9, "p95={p95:?}");
        assert!((p99.unwrap() - 11640.0).abs() < 1e-9, "p99={p99:?}");
        assert_eq!(stats.latency_bins().len(), 10);
    }
}

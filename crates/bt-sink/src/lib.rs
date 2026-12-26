//! What a run hands to its result sinks (BreakTest DB, CSV), and the interface they implement.
//!
//! The engine records every result into a per-worker [`Batch`] and hands the batch to each
//! sink's [`WorkerSink`] once a second, on the worker thread: one dynamic call per batch,
//! never per result. The writers implement [`Sink`] for their format. This crate has no
//! dependencies, so the writers need not build the engine and the engine need not know the
//! writers.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime};

/// The run's compressed diagnostic log, in its results folder.
pub const RUN_LOG_FILE: &str = "run-log.zst";

/// A series of samples: its kind (`request`, `transaction` or `custom`), name and, for a
/// request or custom sample, the transaction it ran in.
pub type ScatterSeries = (String, String, Option<String>);

/// What a result measures.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    Request,
    Transaction,
    Custom,
    /// An unsolicited SSE event or WebSocket data frame, with no request duration.
    Message,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Request => "request",
            Self::Transaction => "transaction",
            Self::Custom => "custom",
            Self::Message => "message",
        }
    }
}

/// Custom samples a browser flow records for each page load whose value is a unitless score,
/// not milliseconds: CLS. Their duration holds the score times 1000 (0.075 is 75 ms), so it
/// keeps the results' millisecond resolution; whatever shows them divides by 1000.
pub const SCORE_SAMPLES: &[&str] = &["CLS"];

/// The page metrics a browser flow records, as custom samples named by [`page_metric_name`].
pub const PAGE_METRICS: &[&str] = &["FCP", "LCP", "CLS", "INP", "DOMContentLoaded", "Load"];

/// Between a page metric's context and the metric in its sample's name.
pub const PAGE_METRIC_SEPARATOR: &str = " › ";

/// The name of page metric `metric` measured in `context`: the transaction it belongs to, or
/// outside any transaction the path of its page (`Login › LCP`, `/checkout › CLS`). The name
/// tells it apart from the flow's own custom samples and keeps its context in every store.
pub fn page_metric_name(context: &str, metric: &str) -> String {
    format!("{context}{PAGE_METRIC_SEPARATOR}{metric}")
}

/// The context and metric of a custom sample named by [`page_metric_name`].
pub fn page_metric(name: &str) -> Option<(&str, &str)> {
    let (context, metric) = name.rsplit_once(PAGE_METRIC_SEPARATOR)?;
    PAGE_METRICS.contains(&metric).then_some((context, metric))
}

/// Whether custom sample `name` holds a score times 1000 ([`SCORE_SAMPLES`]): a page metric
/// named so, or (in runs recorded before page metrics had a context) the bare name.
pub fn is_score(name: &str) -> bool {
    let metric = page_metric(name).map_or(name, |(_, metric)| metric);
    SCORE_SAMPLES.contains(&metric)
}

/// Stable failure categories shared by live samples and stored response codes.
pub fn error_type(status: u16, custom: bool, message: &str) -> String {
    if custom {
        return "Custom sample".into();
    }
    if status >= 400 {
        return format!("HTTP {status}");
    }
    // A request of the browser whose response was refused (CORS) keeps its status.
    if let Some(code) = browser_error_code(message) {
        return code.into();
    }
    if status != 0 {
        return "Failed check".into();
    }
    transport_error_code(message).into()
}

/// The category of a failed request of the browser: its error is Chromium's `net::ERR_…`
/// code, then after ` · ` what bt adds of the cause (`CORS: …`, `blocked: …`, `no connection
/// to …`). None for another error.
pub fn browser_error_code(message: &str) -> Option<&'static str> {
    let rest = message.strip_prefix("net::")?;
    let (code, cause) = rest.split_once(" · ").unwrap_or((rest, ""));
    Some(if cause.starts_with("CORS") {
        "CORS"
    } else if cause.starts_with("blocked") {
        "Blocked"
    } else {
        match code {
            "ERR_NAME_NOT_RESOLVED" | "ERR_NAME_RESOLUTION_FAILED" => "DNS",
            "ERR_CONNECTION_TIMED_OUT" => "Connection timeout",
            "ERR_TIMED_OUT" => "Timeout",
            code if code.starts_with("ERR_CERT_") || code.starts_with("ERR_SSL_") => "TLS",
            _ => "Transport error",
        }
    })
}

/// Text code for a failed request that received no HTTP status.
pub fn transport_error_code(message: &str) -> &'static str {
    if let Some(code) = browser_error_code(message) {
        return code;
    }
    let message = message.to_ascii_lowercase();
    if message.starts_with("no complete response within ") {
        return "Read timeout";
    }
    let connecting = [
        "connection timed out",
        "connect to ",
        "cannot connect to ",
        "ntlm reconnect ",
        "http/3 connection to ",
        "tls handshake with ",
    ]
    .iter()
    .any(|prefix| message.starts_with(prefix));
    if connecting
        && (message.contains("timed out")
            || message.ends_with("timeout")
            || message.ends_with("got no answer"))
    {
        return "Connection timeout";
    }
    for (needle, label) in [
        ("timed out", "Timeout"),
        ("timeout", "Timeout"),
        ("dns", "DNS"),
        ("tls", "TLS"),
        ("certificate", "TLS"),
    ] {
        if message.contains(needle) {
            return label;
        }
    }
    "Transport error"
}

/// Elapsed response time in whole milliseconds, with half milliseconds rounded up.
pub fn rounded_millis(elapsed: Duration) -> u128 {
    u128::from(elapsed.as_secs()) * 1000
        + u128::from((elapsed.subsec_nanos() + 500_000) / 1_000_000)
}

/// The unit a run measures and stores times in.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Precision {
    #[default]
    Milliseconds,
    Microseconds,
}

/// An image of a browser page, as base64 text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screenshot<'a> {
    /// `image/png` or `image/jpeg`.
    pub mime_type: &'a str,
    /// The image, base64.
    pub data: &'a str,
}

/// What is known about a failed request, for the error table. On a failed browser
/// transaction (a [`Kind::Transaction`] row whose detail has [`BROWSER`] as its `protocol`):
/// the error's message, the page's URL and, when one was taken, the page's screenshot.
#[derive(Clone, Copy, Debug, Default)]
pub struct ErrorDetail<'a> {
    pub url: &'a str,
    /// Failed checks, one per line.
    pub assertions: &'a str,
    pub message: &'a str,
    /// Request line and headers as sent.
    pub request_headers: &'a str,
    pub response_headers: &'a str,
    /// Present only when a sink records response bodies ([`Wants::response_bodies`]).
    pub response_body: Option<&'a str>,
    pub request_body: Option<&'a str>,
    pub protocol: &'a str,
    /// The page of a failed browser transaction.
    pub screenshot: Option<Screenshot<'a>>,
}

/// The `protocol` of the detail of a failed browser transaction.
pub const BROWSER: &str = "browser";

impl ErrorDetail<'_> {
    /// The detail of a failed browser transaction.
    pub fn is_browser(&self) -> bool {
        self.protocol == BROWSER
    }
}

/// Immutable sorted request dimensions. A context can be shared across many samples.
#[derive(Debug, Default)]
pub struct Labels {
    pub tags: Vec<(String, String)>,
    pub metadata: Vec<(String, String)>,
}

/// One finished request, transaction or custom sample.
#[derive(Clone, Copy, Debug)]
pub struct Row<'a> {
    pub labels: Option<&'a Arc<Labels>>,
    pub kind: Kind,
    /// When it ended.
    pub end: SystemTime,
    pub name: &'a str,
    /// The transaction it ran in.
    pub transaction: Option<&'a str>,
    pub ok: bool,
    /// The response status; 0 without a response, and for transactions.
    pub status: u16,
    pub elapsed: Duration,
    pub latency: Duration,
    pub connect: Option<Duration>,
    pub sent: u64,
    pub received: u64,
    /// Why it failed, when it did.
    pub error: Option<&'a str>,
    /// The attempt of a `retry` it belongs to (1-based), inside one.
    pub attempt: Option<u32>,
    /// Request and response of a failed request, when a sink records them
    /// ([`Wants::error_details`]).
    pub detail: Option<&'a ErrorDetail<'a>>,
}

/// A span of [`Batch::text`]; `start == NONE` for an absent value.
#[derive(Clone, Copy)]
struct Span {
    start: u32,
    len: u32,
}

const NONE: u32 = u32::MAX;

impl Span {
    const ABSENT: Span = Span {
        start: NONE,
        len: 0,
    };
}

/// A row as the batch keeps it: fixed size, its text in [`Batch::text`].
struct Stored {
    end: SystemTime,
    elapsed: Duration,
    latency: Duration,
    connect: Option<Duration>,
    sent: u64,
    received: u64,
    name: Span,
    transaction: Span,
    error: Span,
    /// Index into [`Batch::details`], or `NONE`.
    detail: u32,
    /// 0 outside a `retry`.
    attempt: u32,
    status: u16,
    kind: Kind,
    ok: bool,
}

struct StoredDetail {
    url: Span,
    assertions: Span,
    message: Span,
    request_headers: Span,
    response_headers: Span,
    response_body: Span,
    request_body: Span,
    protocol: Span,
    /// The screenshot's MIME type; absent without a screenshot.
    screenshot_type: Span,
    screenshot: Span,
}

/// The results one worker recorded since its last hand-over. Rows are fixed-size records whose
/// text lives in one buffer, and [`clear`](Batch::clear) keeps the capacity, so a worker that
/// keeps its batch allocates only while its busiest second so far grows. A batch holds at
/// most 4 GiB of text; text beyond that is left out.
#[derive(Default)]
pub struct Batch {
    labels: Vec<(usize, Arc<Labels>)>,
    label_bytes: usize,
    rows: Vec<Stored>,
    details: Vec<StoredDetail>,
    text: String,
}

impl Batch {
    #[inline]
    fn span(&mut self, value: &str) -> Span {
        let start = self.text.len();
        if start + value.len() >= NONE as usize {
            return Span { start: 0, len: 0 };
        }
        self.text.push_str(value);
        Span {
            start: start as u32,
            len: value.len() as u32,
        }
    }

    #[inline]
    fn optional(&mut self, value: Option<&str>) -> Span {
        match value {
            Some(value) => self.span(value),
            None => Span::ABSENT,
        }
    }

    #[inline]
    fn text(&self, span: Span) -> &str {
        let start = span.start as usize;
        &self.text[start..start + span.len as usize]
    }

    #[inline]
    fn get(&self, span: Span) -> Option<&str> {
        (span.start != NONE).then(|| self.text(span))
    }

    /// Copies a result into the batch.
    #[inline]
    pub fn push(&mut self, row: &Row<'_>) {
        if let Some(labels) = row.labels {
            if self
                .labels
                .last()
                .is_none_or(|(_, last)| !Arc::ptr_eq(last, labels))
            {
                self.label_bytes += labels
                    .tags
                    .iter()
                    .chain(&labels.metadata)
                    .map(|(k, v)| std::mem::size_of::<(String, String)>() + k.len() + v.len())
                    .sum::<usize>();
            }
            self.labels.push((self.rows.len(), Arc::clone(labels)));
        }
        let name = self.span(row.name);
        let transaction = self.optional(row.transaction);
        let error = self.optional(row.error);
        let detail = match row.detail {
            None => NONE,
            Some(d) => {
                let detail = StoredDetail {
                    url: self.span(d.url),
                    assertions: self.span(d.assertions),
                    message: self.span(d.message),
                    request_headers: self.span(d.request_headers),
                    response_headers: self.span(d.response_headers),
                    response_body: self.optional(d.response_body),
                    request_body: self.optional(d.request_body),
                    protocol: self.span(d.protocol),
                    screenshot_type: self.optional(d.screenshot.map(|s| s.mime_type)),
                    screenshot: self.optional(d.screenshot.map(|s| s.data)),
                };
                self.details.push(detail);
                (self.details.len() - 1) as u32
            }
        };
        self.rows.push(Stored {
            end: row.end,
            elapsed: row.elapsed,
            latency: row.latency,
            connect: row.connect,
            sent: row.sent,
            received: row.received,
            name,
            transaction,
            error,
            detail,
            attempt: row.attempt.unwrap_or(0),
            status: row.status,
            kind: row.kind,
            ok: row.ok,
        });
    }

    pub fn label_bytes(&self) -> usize {
        self.label_bytes
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Empties the batch and keeps its buffers.
    pub fn clear(&mut self) {
        self.label_bytes = 0;
        self.labels.clear();
        self.rows.clear();
        self.details.clear();
        self.text.clear();
    }

    /// Visits the results in the order they were recorded; stops at the first error.
    #[inline]
    pub fn try_for_each<E>(
        &self,
        mut visit: impl FnMut(&Row<'_>) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut labels = self.labels.iter().peekable();
        for (index, row) in self.rows.iter().enumerate() {
            let detail;
            let detail = if row.detail == NONE {
                None
            } else {
                let d = &self.details[row.detail as usize];
                detail = ErrorDetail {
                    url: self.text(d.url),
                    assertions: self.text(d.assertions),
                    message: self.text(d.message),
                    request_headers: self.text(d.request_headers),
                    response_headers: self.text(d.response_headers),
                    response_body: self.get(d.response_body),
                    request_body: self.get(d.request_body),
                    protocol: self.text(d.protocol),
                    screenshot: self
                        .get(d.screenshot_type)
                        .zip(self.get(d.screenshot))
                        .map(|(mime_type, data)| Screenshot { mime_type, data }),
                };
                Some(&detail)
            };
            visit(&Row {
                labels: labels.next_if(|(i, _)| *i == index).map(|(_, l)| l),
                kind: row.kind,
                end: row.end,
                name: self.text(row.name),
                transaction: self.get(row.transaction),
                ok: row.ok,
                status: row.status,
                elapsed: row.elapsed,
                latency: row.latency,
                connect: row.connect,
                sent: row.sent,
                received: row.received,
                error: self.get(row.error),
                attempt: (row.attempt != 0).then_some(row.attempt),
                detail,
            })?;
        }
        Ok(())
    }

    /// Visits the results in the order they were recorded.
    #[inline]
    pub fn for_each(&self, mut visit: impl FnMut(&Row<'_>)) {
        let _ = self.try_for_each(|row| {
            visit(row);
            Ok::<(), std::convert::Infallible>(())
        });
    }
}

/// Why a worker hands its batch over.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Handover {
    /// Right after the worker's first request, so start-up shows at once. Promises nothing
    /// about the time of later results beyond the rows handed over.
    FirstRequest,
    /// The batch filled before the next timer. More rows can still share this timestamp.
    Capacity,
    /// The regular hand-over, once a second: no later result of this worker ends before now.
    Periodic,
    /// The worker's last hand-over.
    Last,
}

/// Virtual users at one moment: running now, started in total, finished in total.
#[derive(Clone, Copy, Debug)]
pub struct Users {
    pub at: SystemTime,
    pub active: i32,
    pub started: i32,
    pub finished: i32,
}

/// What a sink is, for the engine's choices around it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    /// Secondary database with independent backpressure and delivery status.
    Mirror,
    /// A BreakTest DB: it receives user counts, and is not started for validation runs.
    /// `local`: this machine's own results store, which the run also summarizes.
    Database { local: bool },
    /// A CSV file; `stdout` when it is written to standard output, which it then owns.
    Csv { stdout: bool },
}

/// What a sink stores beyond the rows themselves.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Wants {
    /// Request and response of failed requests.
    pub error_details: bool,
    /// With the error details, the response body.
    pub response_bodies: bool,
}

/// The run a sink is started for.
pub struct RunInfo {
    /// Threads that hand over batches; each calls [`RunSink::worker`] with its own index,
    /// `0..workers`.
    pub workers: usize,
    pub precision: Precision,
    /// The plan has a `retry`, so results may carry an attempt.
    pub attempts: bool,
    /// Scripts may report samples that ended before results already handed over.
    pub backdated_samples: bool,
    /// Set by a sink that can no longer keep up, to end the run.
    pub stop: Arc<AtomicBool>,
}

/// What a sink delivered.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Written {
    /// Rows written: request rows for a database, every row for a CSV file.
    pub rows: u64,
    pub batches: u64,
    pub wire_bytes: u64,
    pub retries: u64,
}

/// A place results go, configured before the run.
pub trait Sink: Send + Sync {
    fn role(&self) -> Role;
    fn wants(&self) -> Wants {
        Wants::default()
    }
    /// Opens the sink before any load starts; a failure stops the run.
    fn start(&self, run: &RunInfo) -> Result<Box<dyn RunSink>, String>;
}

/// A sink while one run goes on.
pub trait RunSink: Send + Sync {
    /// The part one worker thread hands its batches to.
    fn worker(&self, index: usize) -> Box<dyn WorkerSink>;
    /// The number of virtual users, about once a second.
    fn users(&self, _users: Users) {}
    /// One process gauge sampled by the reporter.
    fn resource(&self, _at: SystemTime, _name: &'static str, _value: f64, _unit: &'static str) {}
    /// Waits until everything handed over is written. Called after every worker's last
    /// hand-over.
    fn finish(self: Box<Self>) -> Result<Written, String>;
}

/// One worker's side of a [`RunSink`].
pub trait WorkerSink: Send {
    /// Must not block on slow storage: a sink that cannot keep up sets [`RunInfo::stop`]
    /// and reports the failure from [`RunSink::finish`].
    fn hand_over(&mut self, batch: &Batch, handover: Handover);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_metric_names_carry_their_context_and_cls_is_a_score() {
        assert_eq!(page_metric_name("Log in", "LCP"), "Log in › LCP");
        assert_eq!(page_metric("Log in › LCP"), Some(("Log in", "LCP")));
        assert_eq!(page_metric("/a › b › CLS"), Some(("/a › b", "CLS")));
        // A custom sample of the flow's own is none, whatever its name.
        assert_eq!(page_metric("Checkout › total"), None);
        assert_eq!(page_metric("LCP"), None);
        assert!(is_score("Log in › CLS"));
        assert!(is_score("CLS"));
        assert!(!is_score("Log in › LCP"));
    }

    #[test]
    fn a_batch_returns_what_was_pushed_and_keeps_its_buffers() {
        let mut batch = Batch::default();
        fn row<'a>(name: &'a str, detail: Option<&'a ErrorDetail<'a>>) -> Row<'a> {
            Row {
                labels: None,
                kind: Kind::Request,
                end: SystemTime::UNIX_EPOCH,
                name,
                transaction: Some("Buy"),
                ok: detail.is_none(),
                status: 500,
                elapsed: Duration::from_millis(3),
                latency: Duration::from_millis(1),
                connect: None,
                sent: 1,
                received: 2,
                error: detail.map(|_| "500"),
                attempt: Some(2),
                detail,
            }
        }
        let detail = ErrorDetail {
            url: "http://shop/pay",
            response_body: Some("{}"),
            ..Default::default()
        };
        batch.push(&row("home", None));
        batch.push(&row("pay", Some(&detail)));
        let mut rows = Vec::new();
        batch.for_each(|row| {
            rows.push((
                row.name.to_owned(),
                row.transaction.map(str::to_owned),
                row.error.map(str::to_owned),
                row.attempt,
                row.detail
                    .map(|d| (d.url.to_owned(), d.response_body.map(str::to_owned))),
            ))
        });
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0],
            ("home".into(), Some("Buy".into()), None, Some(2), None)
        );
        assert_eq!(
            rows[1],
            (
                "pay".into(),
                Some("Buy".into()),
                Some("500".into()),
                Some(2),
                Some(("http://shop/pay".into(), Some("{}".into())))
            )
        );
        // A failed browser transaction keeps its screenshot; a detail without one has none.
        let mut shots = Batch::default();
        let shot = ErrorDetail {
            url: "http://shop/cart",
            message: "locator.click: Timeout 1000ms exceeded.",
            protocol: BROWSER,
            screenshot: Some(Screenshot {
                mime_type: "image/png",
                data: "iVBORw0KGgo=",
            }),
            ..Default::default()
        };
        shots.push(&Row {
            labels: None,
            kind: Kind::Transaction,
            ..row("Checkout", Some(&shot))
        });
        shots.push(&row("pay", Some(&detail)));
        let mut seen = Vec::new();
        shots.for_each(|row| {
            let d = row.detail.unwrap();
            seen.push((
                row.kind,
                d.is_browser(),
                d.message.to_owned(),
                d.screenshot
                    .map(|s| (s.mime_type.to_owned(), s.data.to_owned())),
            ))
        });
        assert_eq!(
            seen,
            [
                (
                    Kind::Transaction,
                    true,
                    "locator.click: Timeout 1000ms exceeded.".to_owned(),
                    Some(("image/png".to_owned(), "iVBORw0KGgo=".to_owned()))
                ),
                (Kind::Request, false, String::new(), None),
            ]
        );
        let capacity = batch.text.capacity();
        batch.clear();
        assert!(batch.is_empty());
        assert_eq!(batch.text.capacity(), capacity);
    }
}

#[cfg(test)]
mod timeout_codes {
    use super::error_type;

    #[test]
    fn distinguishes_http_deadlines_from_other_failures() {
        for (reason, code) in [
            ("No complete response within 60.00 s", "Read timeout"),
            ("connect to shop:443 timed out", "Connection timeout"),
            (
                "cannot connect to shop:443 (127.0.0.1:443): Operation timed out (os error 60)",
                "Connection timeout",
            ),
            (
                "HTTP/3 connection to shop:443 (127.0.0.1:443) got no answer",
                "Connection timeout",
            ),
            ("NTLM reconnect timed out", "Connection timeout"),
            ("UDP send timed out", "Timeout"),
            (
                "cannot connect to shop:443: connection refused",
                "Transport error",
            ),
        ] {
            assert_eq!(error_type(0, false, reason), code, "{reason}");
        }
        assert_eq!(
            error_type(504, false, "no complete response within 60.00 s"),
            "HTTP 504"
        );
        // The browser's errors: Chromium's code, then the cause bt adds.
        for (status, reason, code) in [
            (
                0,
                "net::ERR_FAILED · CORS: MissingAllowOriginHeader: the response has no Access-Control-Allow-Origin header",
                "CORS",
            ),
            (
                200,
                "net::ERR_FAILED · CORS: HeaderDisallowedByPreflightResponse (x-custom)",
                "CORS",
            ),
            (
                403,
                "net::ERR_FAILED · CORS: MissingAllowOriginHeader",
                "HTTP 403",
            ),
            (
                0,
                "net::ERR_BLOCKED_BY_RESPONSE · blocked: corp-not-same-origin",
                "Blocked",
            ),
            (
                0,
                "net::ERR_CONNECTION_REFUSED · no connection to 127.0.0.1:9 (IPv4)",
                "Transport error",
            ),
            (
                0,
                "net::ERR_CONNECTION_TIMED_OUT · no connection to shop.test:443",
                "Connection timeout",
            ),
            (
                0,
                "net::ERR_NAME_NOT_RESOLVED · shop.test did not resolve",
                "DNS",
            ),
            (0, "net::ERR_CERT_AUTHORITY_INVALID", "TLS"),
            (0, "net::ERR_FAILED", "Transport error"),
        ] {
            assert_eq!(error_type(status, false, reason), code, "{reason}");
        }
        assert_eq!(
            crate::transport_error_code("net::ERR_CONNECTION_TIMED_OUT"),
            "Connection timeout"
        );
    }
}

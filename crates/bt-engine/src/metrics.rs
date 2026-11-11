//! Results: every finished request and transaction is recorded on its worker thread and the
//! per-worker results are merged when the run ends.

use hdrhistogram::Histogram;
use indexmap::IndexMap;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    Request,
    Transaction,
}

pub struct Sample<'a> {
    pub transaction_id: Option<&'a str>,
    pub transaction_started: Option<std::time::Instant>,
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
    /// Request and response of a failed request, for the results store.
    pub detail: Option<&'a bt_writer_db::ErrorDetail<'a>>,
}

pub struct Stats {
    pub times: Histogram<u64>,
    /// Exact sum of sample microseconds, independent of histogram bucket rounding.
    pub total_us: u128,
    pub count: u64,
    pub errors: u64,
    pub sent: u64,
    pub received: u64,
    pub reasons: BTreeMap<String, u64>,
}

impl Stats {
    pub fn mean_us(&self) -> f64 { self.total_us as f64 / self.count.max(1) as f64 }

    fn new() -> Stats {
        Stats { times: Histogram::new(3).expect("histogram"), total_us: 0, count: 0, errors: 0, sent: 0, received: 0, reasons: BTreeMap::new() }
    }
}

/// Live counters, readable from any thread while the run is going.
#[derive(Default)]
pub struct Progress {
    pub requests: AtomicU64,
    pub errors: AtomicU64,
    pub users: AtomicI64,
    pub users_started: AtomicU64,
    pub users_finished: AtomicU64,
    pub dropped_arrivals: AtomicU64,
}

/// One worker thread's results.
pub struct Recorder {
    origin: std::time::Instant,
    pub entries: IndexMap<(Kind, String), Stats>,
    pub progress: std::sync::Arc<Progress>,
    /// Print every request as it finishes (validation runs).
    pub trace: bool,
    /// Rows for BreakTest DB, when the run writes there.
    pub rows: Option<bt_writer_db::Rows>,
    pub csv: Option<bt_writer_csv::Sender>,
    /// Print events as JSON lines instead of text, for the Studio.
    pub json: bool,
    /// What happened since the last hand-over, per name, for the live view.
    pub window: Option<std::collections::HashMap<(Kind, String), Window>>,
}

/// A short stretch of results for one name.
#[derive(Default, Clone, Copy)]
pub struct Window {
    pub count: u64,
    pub errors: u64,
    pub total_us: u64,
    pub max_us: u64,
}

impl Recorder {
    pub fn new(progress: std::sync::Arc<Progress>, trace: bool) -> Recorder {
        Recorder { origin: std::time::Instant::now(), entries: IndexMap::new(), progress, trace, rows: None, csv: None, json: false, window: None }
    }

    pub fn record(&mut self, sample: &Sample) {
        if let Some(csv) = &self.csv {
            csv.record(&bt_writer_csv::Row {
                end: std::time::SystemTime::now(),
                kind: if sample.kind == Kind::Request { "request" } else { "transaction" },
                name: sample.name, transaction: sample.parent, success: sample.ok,
                response_code: (sample.kind == Kind::Request).then_some(sample.status),
                elapsed: sample.elapsed, latency: sample.latency, connect: sample.connect,
                sent: sample.sent, received: sample.received, error: sample.error,
            });
        }
        if sample.kind == Kind::Request {
            self.progress.requests.fetch_add(1, Ordering::Relaxed);
            if !sample.ok {
                self.progress.errors.fetch_add(1, Ordering::Relaxed);
            }
        }
        if let Some(window) = &mut self.window {
            let entry = window.entry((sample.kind, sample.name.to_owned())).or_default();
            let us = sample.elapsed.as_micros() as u64;
            entry.count += 1;
            entry.errors += u64::from(!sample.ok);
            entry.total_us += us;
            entry.max_us = entry.max_us.max(us);
        }
        if self.trace && self.json {
            println!(
                "{}",
                serde_json::json!({
                    "type": "sample",
                    "kind": if sample.kind == Kind::Transaction { "transaction" } else { "request" },
                    "name": sample.name,
                    "sourcePath": sample.source_path,
                    "ok": sample.ok,
                    "status": sample.status,
                    "ms": sample.elapsed.as_secs_f64() * 1000.0,
                    "sent": sample.sent,
                    "received": sample.received,
                    "transaction": sample.parent,
                    "transactionId": sample.transaction_id,
                    "transactionStartMs": sample.transaction_started.map(|start| start.saturating_duration_since(self.origin).as_secs_f64() * 1000.0),
                    "startMs": sample.response_stats.and_then(|stats| stats.started)
                        .or_else(|| (sample.kind == Kind::Transaction).then_some(sample.transaction_started).flatten())
                        .unwrap_or_else(|| std::time::Instant::now().checked_sub(sample.elapsed).unwrap_or(self.origin))
                        .saturating_duration_since(self.origin).as_secs_f64() * 1000.0,
                    "error": sample.error,
                    "url": sample.detail.map(|d| d.url),
                    "requestHeaders": sample.detail.map(|d| d.request_headers),
                    "responseHeaders": sample.detail.map(|d| d.response_headers),
                    "responseBody": sample.detail.and_then(|d| d.response_body),
                    "requestBody": sample.detail.and_then(|d| d.request_body),
                    "protocol": sample.detail.map(|d| d.protocol),
                    "responseStats": sample.response_stats,
                })
            );
        } else if self.trace {
            let label = if sample.kind == Kind::Transaction { "transaction".to_owned() } else if sample.status == 0 { "---".to_owned() } else { sample.status.to_string() };
            let mark = if sample.ok { "ok  " } else { "FAIL" };
            println!("  {mark} {label:>11} {:>9}  {}", human(sample.elapsed), sample.name);
            if let Some(error) = sample.error {
                println!("       {error}");
            }
        }
        if let Some(rows) = &mut self.rows {
            let end = std::time::SystemTime::now();
            match sample.kind {
                Kind::Transaction => rows.transaction(end, sample.name, sample.ok, sample.sent, sample.received, sample.elapsed),
                Kind::Request => {
                    let mut digits = [0u8; 5];
                    let code = if sample.status == 0 { "error" } else { status_text(sample.status, &mut digits) };
                    let row = bt_writer_db::RequestRow { end, transaction: sample.parent, name: sample.name, ok: sample.ok, sent: sample.sent, received: sample.received, code, connect: sample.connect, latency: sample.latency, elapsed: sample.elapsed };
                    rows.request(&row, sample.detail);
                }
            }
        }
        let key = (sample.kind, sample.name.to_owned());
        let stats = match self.entries.get_mut(&key) {
            Some(stats) => stats,
            None => self.entries.entry(key).or_insert_with(Stats::new),
        };
        stats.count += 1;
        stats.sent += sample.sent;
        stats.received += sample.received;
        stats.total_us += sample.elapsed.as_micros();
        let _ = stats.times.record(sample.elapsed.as_micros() as u64);
        if !sample.ok {
            stats.errors += 1;
            let reason = sample.error.unwrap_or("failed");
            let reason = reason.split('\n').next().unwrap_or(reason);
            *stats.reasons.entry(reason.to_owned()).or_insert(0) += 1;
        }
    }

    pub fn merge(&mut self, other: Recorder) {
        for (key, stats) in other.entries {
            match self.entries.get_mut(&key) {
                Some(mine) => {
                    mine.total_us += stats.total_us;
                    mine.count += stats.count;
                    mine.errors += stats.errors;
                    mine.sent += stats.sent;
                    mine.received += stats.received;
                    let _ = mine.times.add(&stats.times);
                    for (reason, count) in stats.reasons {
                        *mine.reasons.entry(reason).or_insert(0) += count;
                    }
                }
                None => {
                    self.entries.insert(key, stats);
                }
            }
        }
    }
}

/// The merged results of a run.
pub struct Summary {
    pub entries: IndexMap<(Kind, String), Stats>,
    pub elapsed: Duration,
    pub dropped_arrivals: u64,
    /// From the launch of the process to the first byte sent, with the start-up phases.
    pub time_to_first_byte: Option<Duration>,
    pub startup_phases: Vec<(&'static str, Duration)>,
    /// What was written to BreakTest DB, or why that failed.
    pub written: Option<Result<bt_writer_db::Totals, String>>,
    pub csv_written: Option<Result<u64, String>>,
}

impl Summary {
    /// The results as JSON, for tools and the Studio.
    pub fn to_json(&self) -> serde_json::Value {
        let seconds = self.elapsed.as_secs_f64().max(0.001);
        let rows: Vec<serde_json::Value> = self
            .entries
            .iter()
            .map(|((kind, name), stats)| {
                let ms = |q: f64| stats.times.value_at_quantile(q) as f64 / 1000.0;
                serde_json::json!({
                    "kind": if *kind == Kind::Transaction { "transaction" } else { "request" },
                    "name": name,
                    "count": stats.count,
                    "errors": stats.errors,
                    "avgMs": stats.mean_us() / 1000.0,
                    "p50Ms": ms(0.50),
                    "p95Ms": ms(0.95),
                    "p99Ms": ms(0.99),
                    "maxMs": stats.times.max() as f64 / 1000.0,
                    "perSecond": stats.count as f64 / seconds,
                    "reasons": stats.reasons,
                })
            })
            .collect();
        serde_json::json!({
            "type": "summary",
            "seconds": seconds,
            "requests": self.requests(),
            "errors": self.errors(),
            "rows": rows,
            "startupMs": self.time_to_first_byte.map(|d| d.as_secs_f64() * 1000.0),
            "csv": match &self.csv_written {
                Some(Ok(rows)) => serde_json::json!({ "rows": rows }),
                Some(Err(error)) => serde_json::json!({ "error": error }),
                None => serde_json::Value::Null,
            },
            "written": match &self.written {
                Some(Ok(totals)) => serde_json::json!({ "requestRows": totals.request_rows, "batches": totals.batches }),
                Some(Err(message)) => serde_json::json!({ "error": message }),
                None => serde_json::Value::Null,
            },
        })
    }

    pub fn requests(&self) -> u64 {
        self.entries.iter().filter(|((kind, _), _)| *kind == Kind::Request).map(|(_, s)| s.count).sum()
    }

    pub fn errors(&self) -> u64 {
        self.entries.iter().filter(|((kind, _), _)| *kind == Kind::Request).map(|(_, s)| s.errors).sum()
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

impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let seconds = self.elapsed.as_secs_f64().max(0.001);
        for (kind, title) in [(Kind::Transaction, "Transactions"), (Kind::Request, "Requests")] {
            let rows: Vec<_> = self.entries.iter().filter(|((k, _), _)| *k == kind).collect();
            if rows.is_empty() {
                continue;
            }
            let width = rows.iter().map(|((_, name), _)| name.chars().count()).max().unwrap_or(4).clamp(12, 48);
            writeln!(f, "\n{title:<width$} {:>9} {:>7} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9}", "count", "errors", "avg", "p50", "p95", "p99", "max", "per s")?;
            for ((_, name), stats) in rows {
                let at = |q: f64| human(Duration::from_micros(stats.times.value_at_quantile(q)));
                let shown: String = name.chars().take(width).collect();
                writeln!(
                    f,
                    "{shown:<width$} {:>9} {:>7} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9.1}",
                    stats.count,
                    stats.errors,
                    human(Duration::from_micros(stats.mean_us() as u64)),
                    at(0.50),
                    at(0.95),
                    at(0.99),
                    human(Duration::from_micros(stats.times.max())),
                    stats.count as f64 / seconds
                )?;
            }
        }
        let mut reasons: BTreeMap<&str, u64> = BTreeMap::new();
        for ((kind, _), stats) in &self.entries {
            if *kind == Kind::Request {
                for (reason, count) in &stats.reasons {
                    *reasons.entry(reason).or_insert(0) += count;
                }
            }
        }
        if !reasons.is_empty() {
            writeln!(f, "\nErrors")?;
            let mut sorted: Vec<_> = reasons.into_iter().collect();
            sorted.sort_by(|a, b| b.1.cmp(&a.1));
            for (reason, count) in sorted.into_iter().take(10) {
                writeln!(f, "{count:>9}  {reason}")?;
            }
        }
        let (sent, received): (u64, u64) = self.entries.iter().filter(|((k, _), _)| *k == Kind::Request).fold((0, 0), |acc, (_, s)| (acc.0 + s.sent, acc.1 + s.received));
        writeln!(
            f,
            "\n{} requests in {:.1} s ({:.1}/s), {} failed, {:.1} MB received, {:.1} MB sent",
            self.requests(),
            seconds,
            self.requests() as f64 / seconds,
            self.errors(),
            received as f64 / 1e6,
            sent as f64 / 1e6
        )?;
        if let Some(start) = self.time_to_first_byte {
            let phases: Vec<String> = self.startup_phases.iter().map(|(name, at)| format!("{name} at {}", human(*at))).collect();
            let detail = if phases.is_empty() { String::new() } else { format!(" ({})", phases.join(", ")) };
            writeln!(f, "Start-up: first byte sent {} after launch{detail}", human(start))?;
        }
        match &self.written {
            Some(Ok(totals)) => writeln!(f, "BreakTest DB: {} request rows in {} batches, {:.1} MB sent, {} retries", totals.request_rows, totals.batches, totals.wire_bytes as f64 / 1e6, totals.retries)?,
            Some(Err(message)) => writeln!(f, "BreakTest DB: FAILED, results are incomplete there: {message}")?,
            None => {}
        }
        match &self.csv_written {
            Some(Ok(rows)) => writeln!(f, "CSV: {rows} sample rows written")?,
            Some(Err(error)) => writeln!(f, "CSV: FAILED, results are incomplete: {error}")?,
            None => {}
        }
        if self.dropped_arrivals > 0 {
            writeln!(f, "{} arrivals were dropped because `maxUsers` was reached", self.dropped_arrivals)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod timing_tests {
    use super::*;

    #[test]
    fn live_and_final_aggregates_use_network_samples_across_worker_merges() {
        let mut first = Recorder::new(Default::default(), false);
        let mut second = Recorder::new(Default::default(), false);
        first.window = Some(Default::default());
        second.window = Some(Default::default());
        let durations = [0, 1001, 2007, 65537];
        for (index, us) in durations.into_iter().enumerate() {
            let stats = crate::http::ResponseStats {
                total_ms: us as f64 / 1000.0,
                overhead_ms: 1000.0,
                ..Default::default()
            };
            let recorder = if index < 2 { &mut first } else { &mut second };
            recorder.record(&Sample { transaction_id: None, transaction_started: None,
                response_stats: Some(&stats), source_path: None, kind: Kind::Request,
                name: "network", ok: true, elapsed: Duration::from_micros(us),
                latency: Duration::ZERO, connect: None, sent: 0, received: 0,
                status: 200, error: None, parent: None, detail: None,
            });
        }
        let key = (Kind::Request, "network".to_owned());
        let live_sum = first.window.as_ref().unwrap()[&key].total_us + second.window.as_ref().unwrap()[&key].total_us;
        assert_eq!(live_sum, durations.iter().sum::<u64>());
        first.merge(second);
        let stats = &first.entries[&key];
        assert_eq!(stats.mean_us(), live_sum as f64 / 4.0);
        assert_eq!(stats.times.min(), 0); // no network operation must remain zero
        assert!(stats.times.value_at_quantile(0.99) < 66_000); // never includes the 1s overhead
        let summary = Summary { entries: first.entries, elapsed: Duration::from_secs(5), dropped_arrivals: 0,
            time_to_first_byte: None, startup_phases: vec![], written: None, csv_written: None };
        let row = &summary.to_json()["rows"][0];
        assert_eq!(row["avgMs"].as_f64().unwrap(), live_sum as f64 / 4.0 / 1000.0);
        assert!(row["p95Ms"].as_f64().unwrap() < 66.0);
    }
}

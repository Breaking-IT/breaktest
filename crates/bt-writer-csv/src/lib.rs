//! Streaming CSV results for standalone runs. Disk IO stays on one writer thread.
use bt_sink::{Batch, Handover, Kind, Role, Row, RunInfo, RunSink, Wants, WorkerSink, Written};
use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{
    Arc, Mutex,
    mpsc::{self, Sender as Queue},
};
use std::time::{Duration, Instant, UNIX_EPOCH};

pub use bt_sink::Precision;

pub const HEADER: &str = "end_time_unix_us,kind,name,transaction,success,response_code,elapsed_us,latency_us,connect_us,sent_bytes,received_bytes,error\r\n";
pub const HEADER_WITH_ATTEMPT: &str = "end_time_unix_us,kind,name,transaction,success,response_code,elapsed_us,latency_us,connect_us,sent_bytes,received_bytes,error,attempt\r\n";
const HEADER_MS: &str = "end_time_unix_ms,kind,name,transaction,success,response_code,elapsed_ms,latency_ms,connect_ms,sent_bytes,received_bytes,error\r\n";
const HEADER_MS_WITH_ATTEMPT: &str = "end_time_unix_ms,kind,name,transaction,success,response_code,elapsed_ms,latency_ms,connect_ms,sent_bytes,received_bytes,error,attempt\r\n";
const MAX_ROW_BYTES: usize = 64 * 1024;
/// Encoded rows waiting for the disk. A disk that stays further behind stops the run.
const MAX_QUEUED_BYTES: usize = 64 * 1024 * 1024;

fn duration(precision: Precision, value: Duration) -> u128 {
    match precision {
        Precision::Milliseconds => value.as_millis(),
        Precision::Microseconds => value.as_micros(),
    }
}

/// Encoded rows of one hand-over, and how many there are.
type Chunk = (Vec<u8>, u64);

#[derive(Clone)]
pub struct Sender {
    queue: Queue<Chunk>,
    /// Bytes sent and not yet written.
    queued: Arc<AtomicUsize>,
    limit: usize,
    failure: Arc<Mutex<Option<String>>>,
    stop: Arc<AtomicBool>,
    /// Whether rows end with an `attempt` column (the plan has a `retry`).
    attempt: bool,
    precision: Precision,
}
impl Sender {
    fn fail(&self, error: String) {
        let mut failure = self.failure.lock().unwrap();
        if failure.is_none() {
            *failure = Some(error);
        }
        self.stop.store(true, Ordering::Relaxed);
    }
    /// Never block a load worker on slow disk. Saturation stops the run explicitly.
    pub fn record_batch(&self, batch: &Batch) {
        if batch.is_empty() || self.failure.lock().unwrap().is_some() {
            return;
        }
        let mut text = String::with_capacity(batch.len() * 128);
        let mut rows = 0;
        let error = batch
            .try_for_each(|row| {
                encode_into(&mut text, row, self.attempt, self.precision)?;
                rows += 1;
                Ok(())
            })
            .err();
        if rows > 0 {
            let bytes = text.into_bytes();
            let charge = bytes.len();
            let reserved = self
                .queued
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                    n.checked_add(charge).filter(|&n| n <= self.limit)
                });
            if reserved.is_err() {
                return self.fail(format!(
                    "CSV result queue is full ({} MiB limit); the disk cannot keep up",
                    self.limit / (1024 * 1024)
                ));
            }
            if self.queue.send((bytes, rows)).is_err() {
                self.queued.fetch_sub(charge, Ordering::Relaxed);
                return self.fail("CSV writer disconnected".into());
            }
        }
        if let Some(error) = error {
            self.fail(error);
        }
    }
}

pub struct Writer {
    sender: Sender,
    handle: std::thread::JoinHandle<Result<u64, String>>,
}
impl Writer {
    /// Refuse to overwrite an existing result file. Open before any load is started.
    pub fn start(path: &Path, stop: Arc<AtomicBool>) -> Result<Self, String> {
        Self::start_with(path, stop, false)
    }
    /// With `attempt`, rows end with an `attempt` column: the attempt of a `retry` a result
    /// belongs to, empty outside one. Plans without `retry` get no such column.
    pub fn start_with(path: &Path, stop: Arc<AtomicBool>, attempt: bool) -> Result<Self, String> {
        Self::start_with_precision(path, stop, attempt, Precision::Microseconds)
    }

    pub fn start_with_precision(
        path: &Path,
        stop: Arc<AtomicBool>,
        attempt: bool,
        precision: Precision,
    ) -> Result<Self, String> {
        let stdout = path == Path::new("-");
        let output: Box<dyn Write + Send> = if stdout {
            Box::new(std::io::stdout())
        } else {
            Box::new(
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(path)
                    .map_err(|e| format!("cannot create CSV {}: {e}", path.display()))?,
            )
        };
        let mut output = BufWriter::with_capacity(64 * 1024, output);
        let header = match (precision, attempt) {
            (Precision::Microseconds, false) => HEADER,
            (Precision::Microseconds, true) => HEADER_WITH_ATTEMPT,
            (Precision::Milliseconds, false) => HEADER_MS,
            (Precision::Milliseconds, true) => HEADER_MS_WITH_ATTEMPT,
        };
        output
            .write_all(header.as_bytes())
            .and_then(|_| output.flush())
            .map_err(|e| format!("cannot write CSV header: {e}"))?;
        let (queue, receiver) = mpsc::channel::<Chunk>();
        let failure = Arc::new(Mutex::new(None));
        let queued = Arc::new(AtomicUsize::new(0));
        let sender = Sender {
            queue,
            queued: queued.clone(),
            limit: MAX_QUEUED_BYTES,
            failure: failure.clone(),
            stop: stop.clone(),
            attempt,
            precision,
        };
        let handle = std::thread::Builder::new()
            .name("bt-csv-writer".into())
            .spawn(move || {
                let mut write = || -> std::io::Result<u64> {
                    let mut rows = 0;
                    let mut deadline = Instant::now() + Duration::from_secs(1);
                    loop {
                        match receiver
                            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                        {
                            Ok((bytes, count)) => {
                                output.write_all(&bytes)?;
                                queued.fetch_sub(bytes.len(), Ordering::Relaxed);
                                if stdout || rows == 0 {
                                    output.flush()?;
                                }
                                rows += count;
                            }
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                        }
                        if Instant::now() >= deadline {
                            output.flush()?;
                            deadline = Instant::now() + Duration::from_secs(1);
                        }
                    }
                    output.flush()?;
                    Ok(rows)
                };
                let result = write().map_err(|e| format!("CSV write failed: {e}"));
                if let Err(error) = &result {
                    *failure.lock().unwrap() = Some(error.clone());
                    stop.store(true, Ordering::Relaxed);
                }
                result
            })
            .map_err(|e| format!("cannot start CSV writer: {e}"))?;
        Ok(Self { sender, handle })
    }
    pub fn sender(&self) -> Sender {
        self.sender.clone()
    }
    pub fn finish(self) -> Result<u64, String> {
        let failure = self.sender.failure.clone();
        drop(self.sender);
        let result = self
            .handle
            .join()
            .map_err(|_| "CSV writer panicked".to_owned())?;
        let error = failure.lock().unwrap().clone();
        match error {
            Some(error) => Err(error),
            None => result,
        }
    }
}

/// A text field, quoted when it holds a separator, a quote or a line break.
fn field(out: &mut String, value: &str) {
    if value.contains([',', '"', '\r', '\n']) {
        out.push('"');
        for (i, part) in value.split('"').enumerate() {
            if i > 0 {
                out.push_str("\"\"");
            }
            out.push_str(part);
        }
        out.push('"');
    } else {
        out.push_str(value);
    }
}

/// Appends one row, or nothing when it would exceed 64 KiB.
fn encode_into(
    out: &mut String,
    row: &Row<'_>,
    attempt: bool,
    precision: Precision,
) -> Result<(), String> {
    let too_large = || "CSV row exceeds 64 KiB; results are incomplete".to_owned();
    let kind = row.kind.as_str();
    let text_size = kind.len()
        + row.name.len()
        + row.transaction.map_or(0, str::len)
        + row.error.map_or(0, str::len);
    if text_size > MAX_ROW_BYTES {
        return Err(too_large());
    }
    let start = out.len();
    let us = |value: Duration| duration(precision, value);
    // Writing to a String cannot fail.
    let _ = write!(
        out,
        "{},{kind},",
        us(row.end.duration_since(UNIX_EPOCH).unwrap_or_default())
    );
    field(out, row.name);
    out.push(',');
    field(out, row.transaction.unwrap_or(""));
    let _ = write!(out, ",{},", row.ok);
    if row.kind == Kind::Request || (row.kind == Kind::Custom && row.status != 0) {
        let _ = write!(out, "{}", row.status);
    }
    let elapsed = match precision {
        Precision::Milliseconds => bt_sink::rounded_millis(row.elapsed),
        Precision::Microseconds => row.elapsed.as_micros(),
    };
    let _ = write!(out, ",{elapsed},{},", us(row.latency));
    if let Some(connect) = row.connect {
        let _ = write!(out, "{}", us(connect));
    }
    let _ = write!(out, ",{},{},", row.sent, row.received);
    field(out, row.error.unwrap_or(""));
    if attempt {
        out.push(',');
        if let Some(n) = row.attempt {
            let _ = write!(out, "{n}");
        }
    }
    out.push_str("\r\n");
    if out.len() - start > MAX_ROW_BYTES {
        out.truncate(start);
        return Err(too_large());
    }
    Ok(())
}

/// Results to a new CSV file, or to standard output for `-`.
pub struct Sink {
    path: PathBuf,
}

impl Sink {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

impl bt_sink::Sink for Sink {
    fn role(&self) -> Role {
        Role::Csv {
            stdout: self.path == Path::new("-"),
        }
    }
    fn wants(&self) -> Wants {
        Wants::default()
    }
    fn start(&self, run: &RunInfo) -> Result<Box<dyn RunSink>, String> {
        let writer = Writer::start_with_precision(
            &self.path,
            run.stop.clone(),
            run.attempts,
            run.precision,
        )?;
        Ok(Box::new(writer))
    }
}

impl RunSink for Writer {
    fn worker(&self, _index: usize) -> Box<dyn WorkerSink> {
        Box::new(self.sender())
    }
    fn finish(self: Box<Self>) -> Result<Written, String> {
        Writer::finish(*self).map(|rows| Written {
            rows,
            ..Written::default()
        })
    }
}

impl WorkerSink for Sender {
    fn hand_over(&mut self, batch: &Batch, _handover: Handover) {
        self.record_batch(batch);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> Row<'static> {
        Row {
            labels: None,
            end: UNIX_EPOCH + Duration::from_micros(123),
            kind: Kind::Request,
            name: "A, \"quoted\"",
            transaction: Some("Buy"),
            ok: false,
            status: 500,
            elapsed: Duration::from_micros(42),
            latency: Duration::from_micros(12),
            connect: None,
            sent: 5,
            received: 6,
            error: Some("line 1\nline 2"),
            attempt: Some(2),
            detail: None,
        }
    }
    fn encode(row: &Row<'_>, attempt: bool, precision: Precision) -> Result<String, String> {
        let mut out = String::new();
        encode_into(&mut out, row, attempt, precision).map(|()| out)
    }
    fn batch(rows: &[Row<'_>]) -> Batch {
        let mut batch = Batch::default();
        for row in rows {
            batch.push(row);
        }
        batch
    }
    #[test]
    fn quotes_csv_fields_and_preserves_units_and_missing_values() {
        assert_eq!(
            encode(&row(), false, Precision::Microseconds).unwrap(),
            "123,request,\"A, \"\"quoted\"\"\",Buy,false,500,42,12,,5,6,\"line 1\nline 2\"\r\n"
        );
        assert_eq!(
            encode(
                &Row {
                    attempt: None,
                    ..row()
                },
                true,
                Precision::Microseconds
            )
            .unwrap(),
            "123,request,\"A, \"\"quoted\"\"\",Buy,false,500,42,12,,5,6,\"line 1\nline 2\",\r\n"
        );
        assert!(
            encode(&row(), true, Precision::Microseconds)
                .unwrap()
                .ends_with("\",2\r\n")
        );
        let transaction = Row {
            labels: None,
            kind: Kind::Transaction,
            name: "Buy",
            transaction: None,
            ok: true,
            status: 0,
            connect: Some(Duration::from_millis(3)),
            error: None,
            ..row()
        };
        assert_eq!(
            encode(&transaction, false, Precision::Milliseconds).unwrap(),
            "0,transaction,Buy,,true,,0,0,3,5,6,\r\n"
        );
        let custom = Row {
            labels: None,
            kind: Kind::Custom,
            status: 0,
            ..transaction
        };
        assert!(
            encode(&custom, false, Precision::Milliseconds)
                .unwrap()
                .starts_with("0,custom,Buy,,true,,")
        );
        let long = "x".repeat(MAX_ROW_BYTES);
        let mut out = String::from("kept");
        assert!(
            encode_into(
                &mut out,
                &Row {
                    labels: None,
                    name: &long,
                    ..row()
                },
                false,
                Precision::Milliseconds
            )
            .is_err()
        );
        assert_eq!(out, "kept");
    }
    #[test]
    fn drains_all_producers_and_refuses_overwrite() {
        let dir = bt_test_support::TestDir::new("csv-test");
        let path = dir.join("results.csv");
        let stop = Arc::new(AtomicBool::new(false));
        let writer = Writer::start(&path, stop.clone()).unwrap();
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let sender = writer.sender();
                std::thread::spawn(move || {
                    let batch = batch(&[row(); 10]);
                    for _ in 0..5 {
                        sender.record_batch(&batch);
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(writer.finish().unwrap(), 200);
        let contents = std::fs::read_to_string(&path).unwrap();
        assert!(contents.starts_with(HEADER));
        assert_eq!(contents.matches("A, \"\"quoted").count(), 200);
        assert!(Writer::start(&path, stop).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), contents);
    }
    #[test]
    fn full_queue_stops_run_instead_of_blocking_or_silently_dropping() {
        let (queue, _receiver) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let failure = Arc::new(Mutex::new(None));
        let sender = Sender {
            queue,
            // Room for one more row.
            queued: Arc::new(AtomicUsize::new(1024 * 1024 - 100)),
            limit: 1024 * 1024,
            stop: stop.clone(),
            failure: failure.clone(),
            attempt: false,
            precision: Precision::Microseconds,
        };
        let batch = batch(&[row()]);
        sender.record_batch(&batch);
        assert!(!stop.load(Ordering::Relaxed));
        sender.record_batch(&batch);
        assert!(stop.load(Ordering::Relaxed));
        assert!(
            failure
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .contains("queue is full (1 MiB limit)")
        );
    }
}

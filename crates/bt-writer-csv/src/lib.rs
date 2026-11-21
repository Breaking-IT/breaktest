//! Streaming CSV results for standalone runs. Disk IO stays on one writer thread.
use std::fs::OpenOptions;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{
    Arc, Mutex,
    mpsc::{self, SyncSender},
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const HEADER: &str = "end_time_unix_us,kind,name,transaction,success,response_code,elapsed_us,latency_us,connect_us,sent_bytes,received_bytes,error\r\n";
pub const HEADER_WITH_ATTEMPT: &str = "end_time_unix_us,kind,name,transaction,success,response_code,elapsed_us,latency_us,connect_us,sent_bytes,received_bytes,error,attempt\r\n";
const HEADER_MS: &str = "end_time_unix_ms,kind,name,transaction,success,response_code,elapsed_ms,latency_ms,connect_ms,sent_bytes,received_bytes,error\r\n";
const HEADER_MS_WITH_ATTEMPT: &str = "end_time_unix_ms,kind,name,transaction,success,response_code,elapsed_ms,latency_ms,connect_ms,sent_bytes,received_bytes,error,attempt\r\n";
const MAX_ROW_BYTES: usize = 64 * 1024;
const QUEUED_ROWS: usize = 1024;

#[derive(Clone, Copy)]
pub enum Precision {
    Milliseconds,
    Microseconds,
}

impl Precision {
    fn duration(self, value: Duration) -> u128 {
        match self {
            Self::Milliseconds => value.as_millis(),
            Self::Microseconds => value.as_micros(),
        }
    }
}

pub struct Row<'a> {
    pub end: SystemTime,
    pub kind: &'a str,
    pub name: &'a str,
    pub transaction: Option<&'a str>,
    pub success: bool,
    pub response_code: Option<u16>,
    pub elapsed: Duration,
    pub latency: Duration,
    pub connect: Option<Duration>,
    pub sent: u64,
    pub received: u64,
    pub error: Option<&'a str>,
    /// Which attempt of a `retry` this result belongs to (1-based); written only by writers
    /// started with an `attempt` column.
    pub attempt: Option<u32>,
}

#[derive(Clone)]
pub struct Sender {
    queue: SyncSender<Vec<u8>>,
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
    pub fn record(&self, row: &Row<'_>) {
        if self.failure.lock().unwrap().is_some() {
            return;
        }
        match encode(row, self.attempt, self.precision) {
            Ok(bytes) => {
                if let Err(error) = self.queue.try_send(bytes) {
                    self.fail(match error {
                        mpsc::TrySendError::Full(_) => {
                            "CSV result queue is full (1024-row limit); the disk cannot keep up"
                                .into()
                        }
                        mpsc::TrySendError::Disconnected(_) => "CSV writer disconnected".into(),
                    });
                }
            }
            Err(error) => self.fail(error),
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
        let (queue, receiver) = mpsc::sync_channel::<Vec<u8>>(QUEUED_ROWS);
        let failure = Arc::new(Mutex::new(None));
        let sender = Sender {
            queue,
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
                            Ok(bytes) => {
                                output.write_all(&bytes)?;
                                if stdout || rows == 0 {
                                    output.flush()?;
                                }
                                rows += 1;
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

fn encode(row: &Row<'_>, attempt: bool, precision: Precision) -> Result<Vec<u8>, String> {
    let text_size: usize = [
        row.kind,
        row.name,
        row.transaction.unwrap_or(""),
        row.error.unwrap_or(""),
    ]
    .iter()
    .map(|s| s.len())
    .sum();
    if text_size > MAX_ROW_BYTES {
        return Err("CSV row exceeds 64 KiB; results are incomplete".into());
    }
    let fields = [
        precision
            .duration(row.end.duration_since(UNIX_EPOCH).unwrap_or_default())
            .to_string(),
        row.kind.into(),
        row.name.into(),
        row.transaction.unwrap_or("").into(),
        row.success.to_string(),
        row.response_code.map(|s| s.to_string()).unwrap_or_default(),
        precision.duration(row.elapsed).to_string(),
        precision.duration(row.latency).to_string(),
        row.connect
            .map(|d| precision.duration(d).to_string())
            .unwrap_or_default(),
        row.sent.to_string(),
        row.received.to_string(),
        row.error.unwrap_or("").into(),
        row.attempt.map(|n| n.to_string()).unwrap_or_default(),
    ];
    let fields = if attempt {
        &fields[..]
    } else {
        &fields[..fields.len() - 1]
    };
    let mut result = String::with_capacity(text_size + 128);
    for (i, field) in fields.iter().enumerate() {
        if i > 0 {
            result.push(',');
        }
        if field.contains([',', '"', '\r', '\n']) {
            result.push('"');
            result.push_str(&field.replace('"', "\"\""));
            result.push('"');
        } else {
            result.push_str(field);
        }
    }
    result.push_str("\r\n");
    if result.len() > MAX_ROW_BYTES {
        return Err("CSV row exceeds 64 KiB; results are incomplete".into());
    }
    Ok(result.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row() -> Row<'static> {
        Row {
            end: UNIX_EPOCH + Duration::from_micros(123),
            kind: "request",
            name: "A, \"quoted\"",
            transaction: Some("Buy"),
            success: false,
            response_code: Some(500),
            elapsed: Duration::from_micros(42),
            latency: Duration::from_micros(12),
            connect: None,
            sent: 5,
            received: 6,
            error: Some("line 1\nline 2"),
            attempt: Some(2),
        }
    }
    #[test]
    fn quotes_csv_fields_and_preserves_units_and_missing_values() {
        assert_eq!(
            String::from_utf8(encode(&row(), false, Precision::Microseconds).unwrap()).unwrap(),
            "123,request,\"A, \"\"quoted\"\"\",Buy,false,500,42,12,,5,6,\"line 1\nline 2\"\r\n"
        );
        assert_eq!(
            String::from_utf8(
                encode(
                    &Row {
                        attempt: None,
                        ..row()
                    },
                    true,
                    Precision::Microseconds
                )
                .unwrap()
            )
            .unwrap(),
            "123,request,\"A, \"\"quoted\"\"\",Buy,false,500,42,12,,5,6,\"line 1\nline 2\",\r\n"
        );
        assert!(
            String::from_utf8(encode(&row(), true, Precision::Microseconds).unwrap())
                .unwrap()
                .ends_with("\",2\r\n")
        );
    }
    #[test]
    fn drains_all_producers_and_refuses_overwrite() {
        let path = std::env::temp_dir().join(format!(
            "bt-csv-test-{}-{}.csv",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let stop = Arc::new(AtomicBool::new(false));
        let writer = Writer::start(&path, stop.clone()).unwrap();
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let sender = writer.sender();
                std::thread::spawn(move || {
                    for _ in 0..50 {
                        sender.record(&row());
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
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn full_queue_stops_run_instead_of_blocking_or_silently_dropping() {
        let (queue, _receiver) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let failure = Arc::new(Mutex::new(None));
        let sender = Sender {
            queue,
            stop: stop.clone(),
            failure: failure.clone(),
            attempt: false,
            precision: Precision::Microseconds,
        };
        sender.record(&row());
        sender.record(&row());
        assert!(stop.load(Ordering::Relaxed));
        assert!(
            failure
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .contains("queue is full")
        );
    }
}

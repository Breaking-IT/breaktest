//! Exercise the production typed writer and embedded DB with concurrent chart reads.
//! Keep this example buildable against the pre-0.5 workspace for paired runs.
use bt_local_db::Embedded;
use bt_writer_db::{
    Config, LocalEndpoint, Message, RequestRow, TimestampPrecision, TypedBatch, Writer,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const WORKERS: usize = 4;

// As in Run, send typed batches directly. Keep the admin handle for live queries.
struct Store(Embedded);
impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("benchmark")
    }
}
impl LocalEndpoint for Store {
    fn supports_typed(&self) -> bool {
        true
    }
    fn ingest_typed(
        &self,
        path: &str,
        headers: &HashMap<String, String>,
        batch: &TypedBatch,
    ) -> Result<Value, String> {
        self.0.ingest_typed(path, headers, batch)
    }
    fn post(
        &self,
        path: &str,
        headers: &HashMap<String, String>,
        body: &[u8],
    ) -> Result<Value, String> {
        self.0.dispatch(path, headers, body)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Optional fresh destination for the two-hour historical query fixture.
    let mut args = std::env::args_os().skip(1);
    let destination = args.next().map(std::path::PathBuf::from);
    let series = args
        .next()
        .map_or(Ok(32usize), |s| s.to_string_lossy().parse())?;
    assert!(series > 0);
    let (seconds, rate) = if destination.is_some() {
        (
            args.next()
                .map_or(Ok(7200_u64), |s| s.to_string_lossy().parse())?,
            500_u64,
        )
    } else {
        (100, 10_000)
    };
    let dir = tempfile::tempdir()?;
    let store = Arc::new(Store(Embedded::open(dir.path(), "a".repeat(48), false)?));
    let lanes = bt_writer_db::standalone_lane_count()?;
    let config = Config {
        url: String::new(),
        local: Some(store.clone()),
        run_id: "bench".into(),
        token: (1..=lanes)
            .map(|i| format!("{i:048}"))
            .collect::<Vec<_>>()
            .join(","),
        location: "Local".into(),
        node_name: "bench".into(),
        error_details: false,
        response_bodies: false,
        queue_bytes: bt_writer_db::DEFAULT_QUEUE_BYTES,
    };
    let start = UNIX_EPOCH
        + Duration::from_secs(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() - seconds);
    let origin = bt_writer_db::pg_micros(start);
    bt_writer_db::provision_run("bench", &config.token, |path, body| {
        let mut body = body.clone();
        body["origin_us"] = json!(origin);
        if let Ok(value) = std::env::var("BT_DB_COMPACT_REQUEST_COLUMNS") {
            assert!(matches!(value.as_str(), "0" | "1"));
            body["compact_request_columns"] = json!(value == "1");
        }
        store.0.admin(path, &body).map(|_| ())
    })?;
    let precision = TimestampPrecision::Milliseconds;
    let writer = Writer::negotiated(
        config.clone(),
        WORKERS,
        Default::default(),
        precision,
        false,
    )?;
    assert!(writer.uses_native());
    let query = |seconds: u64| {
        store.0.admin(
            "/runs/bench/query",
            &json!({
                "table": "requests_aggregated_1s",
                "start_us": origin,
                "end_us": origin + (seconds * 1_000_000) as i64
            }),
        )
    };
    let done = AtomicBool::new(false);
    let (elapsed, totals, mut polls) = std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let mut polls = Vec::new();
            while !done.load(Ordering::Acquire) {
                let t = Instant::now();
                let result = query(2).unwrap();
                if !result["rows"].as_array().unwrap().is_empty() {
                    polls.push(t.elapsed().as_secs_f64() * 1000.);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            polls
        });
        let begin = Instant::now();
        let mut workers = Vec::new();
        for worker in 0..WORKERS {
            let sender = writer.sender();
            let mut rows = writer.worker_rows(&config, precision);
            workers.push(scope.spawn(move || {
                let names: Vec<_> = (0..series).map(|i| format!("GET /items/{i}")).collect();
                for i in 0..seconds * rate {
                    let n = i * WORKERS as u64 + worker as u64;
                    // Deterministic variation avoids trivially compressible counters.
                    let mixed = n.wrapping_mul(0x9e3779b97f4a7c15);
                    let value = mixed ^ (mixed >> 27);
                    let elapsed = Duration::from_millis(1 + value % 101);
                    let ok = n % 100 != (n / 100) % 100;
                    rows.request(
                        &RequestRow {
                            end: start + Duration::from_micros(i * 1_000_000 / rate),
                            transaction: Some("Catalog"),
                            name: &names[n as usize % series],
                            ok,
                            sent: 120 + (value >> 16) % 41,
                            received: 1024 + (value >> 32) % 4096,
                            code: if ok { "200" } else { "500" },
                            connect: Some(Duration::ZERO),
                            latency: elapsed / 2,
                            elapsed,
                        },
                        None,
                    );
                    let last = i + 1 == seconds * rate;
                    if last || (i + 1) % 8192 == 0 {
                        sender
                            .send(Message::Rows {
                                worker,
                                chunk: rows.take_pending(),
                                last,
                            })
                            .unwrap();
                    }
                }
            }));
        }
        let result = workers.into_iter().map(|w| w.join()).collect::<Vec<_>>();
        let totals = writer.finish();
        let elapsed = begin.elapsed();
        done.store(true, Ordering::Release);
        assert!(result.iter().all(Result::is_ok));
        (elapsed, totals.unwrap(), reader.join().unwrap())
    });
    let count = WORKERS as u64 * seconds * rate;
    assert_eq!(totals.request_rows, count);
    polls.sort_by(f64::total_cmp);
    assert!(!polls.is_empty());
    let seal = Instant::now();
    store
        .0
        .admin("/runs/bench/finalize", &json!({"coverage_only":true}))?;
    let seal_ms = seal.elapsed().as_secs_f64() * 1000.;
    if let Some(path) = destination {
        let bounds = store
            .0
            .admin("/runs/bench/query", &json!({"table":"summary_bounds"}))?;
        assert_eq!(bounds["total_requests"], count);
        assert_eq!(bounds["total_errors"], count / 100);
        std::fs::create_dir(&path)?;
        Embedded::snapshot_bundle(dir.path(), "bench", &path.join("bench"))?;
        println!(
            "{}",
            json!({"origin_us":origin,"rows":count,"seconds":seconds})
        );
        return Ok(());
    }
    let read = Instant::now();
    let result = query(seconds)?;
    let read_ms = read.elapsed().as_secs_f64() * 1000.;
    let mut buckets = vec![(0u64, 0u64); seconds as usize];
    for row in result["rows"].as_array().unwrap() {
        let bucket = ((row[0].as_i64().unwrap() - origin) / 1_000_000) as usize;
        buckets[bucket].0 += row[3].as_u64().unwrap();
        buckets[bucket].1 += row[4].as_u64().unwrap();
    }
    assert!(
        buckets
            .iter()
            .all(|&s| s == (count / seconds, count / seconds / 100)),
        "{buckets:?}"
    );
    let marker = std::fs::read(dir.path().join("bench/data/bundle.json"))?;
    let bundle: Value = serde_json::from_slice(&marker)?;
    let bytes = marker.len() as u64
        + bundle["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["bytes"].as_u64().unwrap())
            .sum::<u64>();
    println!(
        "{}",
        json!({"rows":count, "format":bundle["format"], "rows_s": count as f64/elapsed.as_secs_f64(),
        "live_p95_ms":polls[(polls.len()*95).div_ceil(100)-1], "polls":polls.len(), "seal_ms":seal_ms,
        "read_ms":read_ms,"bytes":bytes, "lane_flushes":totals.lane_flushes})
    );
    Ok(())
}

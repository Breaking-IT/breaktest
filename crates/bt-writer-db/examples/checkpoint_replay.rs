//! Real native HTTP producer for breaktest-db/tools/bench_checkpoint_replay.py.
//! Arguments: loopback port, row count, start (Unix seconds). The harness
//! provisions the run and passes disposable source tokens via the environment.

use bt_writer_db::{Config, DEFAULT_QUEUE_BYTES, Message, RequestRow, TimestampPrecision, Writer};
use std::time::{Duration, Instant, UNIX_EPOCH};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let port: u16 = args.next().ok_or("missing port")?.parse()?;
    let count: u64 = args.next().ok_or("missing rows")?.parse()?;
    let start = UNIX_EPOCH + Duration::from_secs(args.next().ok_or("missing origin")?.parse()?);
    let config = Config {
        url: format!("http://127.0.0.1:{port}"),
        local: None,
        run_id: "demo".into(),
        token: std::env::var("BT_BENCH_TOKENS")?,
        location: "Local".into(),
        node_name: "bench".into(),
        error_details: false,
        response_bodies: false,
        queue_bytes: DEFAULT_QUEUE_BYTES,
    };
    let precision = TimestampPrecision::Milliseconds;
    let writer = if args.next().as_deref() == Some("fixed-end") {
        Writer::historical(
            config.clone(),
            start + Duration::from_secs(count / 200_000 + 1),
        )?
    } else {
        Writer::negotiated(config.clone(), 1, Default::default(), precision, false)?
    };
    if !writer.uses_native() {
        return Err("server did not negotiate native ingestion".into());
    }
    let sender = writer.sender();
    let mut rows = writer.worker_rows(&config, precision);
    let names: Vec<_> = (0..32).map(|id| format!("GET /items/{id}")).collect();
    let begin = Instant::now();
    for i in 0..count {
        let elapsed = Duration::from_millis(1 + i % 101);
        rows.request(
            &RequestRow {
                end: start + Duration::from_millis(i / 200),
                transaction: Some("Catalog"),
                name: &names[i as usize % names.len()],
                ok: true,
                // Unique ordinal for exact recovery checks, even with tied timestamps.
                sent: i + 1,
                received: 1024 + i % 4096,
                code: "200",
                connect: Some(Duration::ZERO),
                latency: elapsed / 2,
                elapsed,
            },
            None,
        );
        let last = i + 1 == count;
        // Keep a small first handoff as the forced-crash checkpoint prefix.
        // Subsequent handoffs fill all four payload lanes before flushing.
        if last || i + 1 == 8192 || (i + 1) % 327_680 == 0 {
            sender.send(Message::Rows {
                worker: 0,
                chunk: rows.take_pending(),
                last,
            })?;
        }
    }
    drop(sender);
    let totals = writer.finish()?;
    assert_eq!(totals.request_rows, count);
    let mut result = serde_json::json!({
        "finish_s": begin.elapsed().as_secs_f64(),
        "batches": totals.batches,
        "lane_flushes": totals.lane_flushes,
        "retries": totals.retries,
        "wire_bytes": totals.wire_bytes,
        "replayed_batches": totals.replayed_batches,
        "replayed_request_rows": totals.replayed_request_rows,
        "verified_request_rows": totals.verified_request_rows,
        "replayed_bytes": totals.replayed_bytes,
        "reconciliations": totals.reconciliations,
        "replay_peak_bytes": totals.replay_peak_bytes,
        "replay_checkpoints": totals.replay_checkpoints,
    });
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let mut usage = std::mem::MaybeUninit::uninit();
        // SAFETY: a successful getrusage initializes the struct before we read it.
        if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let usage = unsafe { usage.assume_init() };
        let seconds = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
        result["cpu_s"] = (seconds(usage.ru_utime) + seconds(usage.ru_stime)).into();
        let scale = if cfg!(target_os = "linux") { 1024 } else { 1 };
        result["peak_bytes"] = (usage.ru_maxrss * scale).into();
    }
    println!("{result}");
    Ok(())
}

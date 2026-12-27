//! Compiled in isolated projects by bench_history.py. Times only the embedded calls.
use breaktest_db::Embedded;
use serde_json::{Value, json};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = PathBuf::from(std::env::args_os().nth(1).unwrap());
    let marker: Value = serde_json::from_slice(&std::fs::read(path.join("bench/bundle.json"))?)?;
    assert_eq!(marker["sealed"], true);
    let origin = marker["origin_us"].as_i64().unwrap();
    let db = Embedded::open(&path, "a".repeat(48), true)?;
    let trace = std::env::var_os("BT_TRACE_LOADERS").is_some();
    if std::env::args_os().nth(2).as_deref() == Some(std::ffi::OsStr::new("--pan")) {
        // Load the run before timing the first histogram. Compare every bin,
        // including after moving both window edges by thirty seconds.
        db.admin("/runs/bench/query", &json!({"table": "summary_bounds"}))?;
        for (kind, offset) in [("first", 0), ("repeat", 0), ("pan", 30)] {
            let start = origin + offset * 1_000_000;
            let t = Instant::now();
            let bins = db.window_histograms("bench", start, start + 3_600_000_000)?;
            let ms = t.elapsed().as_secs_f64() * 1000.;
            let mut hash = DefaultHasher::new();
            serde_json::to_vec(&bins)?.hash(&mut hash);
            let count: u64 = bins.iter().map(|r| r["count"].as_u64().unwrap()).sum();
            assert_eq!(count, 7_200_000);
            println!(
                "{}",
                json!({"query":kind,"seconds":3600,"ms":ms,"check":[count,hash.finish()]})
            );
        }
    }
    for seconds in [30i64, 60, 120, 240, 600, 7200] {
        let start = origin + (3600 - seconds / 2) * 1_000_000;
        let end = start + seconds * 1_000_000;
        let rows = seconds * 2000;
        for kind in ["statistics", "scatter", "chart", "raw"] {
            if trace {
                eprintln!("query {kind} {seconds}");
            }
            let mut first = None;
            for _ in 0..if trace { 1 } else { 2 } {
                let (mut count, mut errors, mut sum) = (0i64, 0i64, 0i64);
                let mut bins = Vec::new();
                let t = Instant::now();
                match kind {
                    "statistics" => bins = db.window_histograms("bench", start, end)?,
                    "scatter" => db.visit_series_timings(
                        "bench",
                        start,
                        end,
                        |name, parent, _| name == "GET /items/0" && parent == Some("Catalog"),
                        |_, ok, ms| {
                            count += 1;
                            errors += i64::from(!ok);
                            sum += ms.unwrap();
                        },
                    )?,
                    "chart" => {
                        assert!(db.visit_request_seconds("bench", start, end, |_, _, _, r| {
                            count += r.count;
                            errors += r.errors;
                            sum += r.sum;
                        })?)
                    }
                    "raw" => {
                        db.visit_raw_timings("bench", start, end, |_, _, _, failed, ms, _, _| {
                            count += 1;
                            errors += i64::from(failed);
                            sum += ms.unwrap();
                        })?
                    }
                    _ => unreachable!(),
                }
                let ms = t.elapsed().as_secs_f64() * 1000.;
                if kind == "statistics" {
                    assert_eq!(bins.len(), 32);
                    for row in bins {
                        count += row["count"].as_i64().unwrap();
                        errors += row["failed"].as_i64().unwrap();
                        for b in row["bins"].as_array().unwrap() {
                            sum += b[0].as_i64().unwrap() * b[1].as_i64().unwrap();
                        }
                    }
                }
                assert_eq!(count, if kind == "scatter" { rows / 32 } else { rows });
                if kind != "scatter" {
                    assert_eq!(errors, rows / 100);
                }
                let check = [count, errors, sum];
                if let Some(expected) = first {
                    assert_eq!(check, expected);
                    println!(
                        "{}",
                        json!({"query":kind, "seconds":seconds,"ms":ms,"check":check})
                    );
                }
                first = Some(check);
            }
        }
    }
    Ok(())
}

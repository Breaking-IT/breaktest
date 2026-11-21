//! Immutable TimescaleDB aggregates survive independently of expired raw streams.
//! Stream the snapshot; never reconstruct deleted samples or percentile distributions.
use super::*;
use std::io::BufRead;
pub(super) const NAME: &str = "retained-timescaledb-v1.jsonl.zstd";
const TABLES: [&str; 4] = [
    "requests_aggregated_1s",
    "requests_run_aggregated",
    "transactions_run_aggregated",
    "tests_aggregated",
];
fn reader(s: &State) -> Result<impl BufRead> {
    let path = s.root.join(NAME);
    if fs::symlink_metadata(&path)
        .map_err(|_| "503 retained snapshot missing")?
        .file_type()
        .is_symlink()
    {
        return Err("503 retained snapshot symlink".into());
    }
    Ok(std::io::BufReader::new(
        zstd::stream::read::Decoder::new(
            File::open(path).map_err(|_| "503 retained snapshot read")?,
        )
        .map_err(|_| "503 retained compression")?,
    ))
}
fn line(r: &mut impl BufRead) -> Result<Option<String>> {
    let mut line = String::new();
    r.take(1_048_577)
        .read_line(&mut line)
        .map_err(|_| "503 retained row read")?;
    if line.is_empty() {
        return Ok(None);
    }
    if line.len() > 1_048_576 || !line.ends_with('\n') {
        return Err("503 retained row exceeds limit or truncated".into());
    }
    Ok(Some(line))
}
fn parse(line: &str) -> Result<Value> {
    serde_json::from_str(line).map_err(|_| "503 invalid retained JSON".into())
}
pub(super) fn header(s: &State) -> Result<Option<Value>> {
    if !s.root.join(NAME).exists() {
        return Ok(None);
    }
    let mut r = reader(s)?;
    let h = parse(&line(&mut r)?.ok_or("503 retained header missing")?)?;
    if h["format"] != "breaktest-retained-timescaledb-v1"
        || h["run_id"] != s.config["run_id"]
        || !h["origin_us"].as_i64().is_some_and(|n| n >= 0)
        || !h["end_us"].as_i64().is_some_and(|n| {
            n > h["origin_us"].as_i64().unwrap_or(i64::MAX) && n <= MAX_SECONDS * 1_000_000
        })
    {
        return Err("503 retained identity or bounds".into());
    }
    Ok(Some(h))
}
fn scan(s: &State, mut f: impl FnMut(&str, &Value) -> Result<()>) -> Result<()> {
    let mut r = reader(s)?;
    line(&mut r)?.ok_or("503 retained header missing")?;
    while let Some(l) = line(&mut r)? {
        let v = parse(&l)?;
        let table = v["table"].as_str().ok_or("503 retained table")?;
        if !TABLES.contains(&table) || !v["row"].is_object() {
            return Err("503 unsupported retained row".into());
        }
        f(table, &v["row"])?;
    }
    Ok(())
}
pub(super) fn verify(s: &State) -> Result<Option<Value>> {
    let Some(h) = header(s)? else { return Ok(None) };
    let mut r = reader(s)?;
    line(&mut r)?;
    let mut hash = Sha256::new();
    let mut counts = BTreeMap::<String, u64>::new();
    while let Some(l) = line(&mut r)? {
        let v = parse(&l)?;
        let table = v["table"].as_str().ok_or("503 retained table")?;
        if !TABLES.contains(&table) || !v["row"].is_object() {
            return Err("503 retained table schema".into());
        }
        if table == "requests_aggregated_1s" {
            let row = &v["row"];
            if !row["time"].as_i64().is_some_and(|n| {
                n >= h["origin_us"].as_i64().unwrap() && n < h["end_us"].as_i64().unwrap()
            }) || !row["count"].as_i64().is_some_and(|n| n >= 0)
                || !row["error_count"]
                    .as_i64()
                    .is_some_and(|n| n >= 0 && n <= row["count"].as_i64().unwrap_or(-1))
            {
                return Err("503 invalid retained aggregate".into());
            }
        } else if v["row"]["run_id"] != s.config["run_id"] {
            return Err("503 retained row identity".into());
        }
        hash.update(l.as_bytes());
        *counts.entry(table.into()).or_default() += 1;
    }
    if hex::encode(hash.finalize()) != h["rows_sha256"].as_str().unwrap_or("")
        || TABLES
            .iter()
            .any(|t| h["tables"][t]["rows"].as_u64() != Some(counts.get(*t).copied().unwrap_or(0)))
    {
        return Err("503 retained snapshot checksum or count mismatch".into());
    }
    Ok(Some(h))
}
fn matches(q: &Value, r: &Value) -> bool {
    q["filters"].as_object().is_none_or(|filters| {
        filters.iter().all(|(k, v)| {
            if let Some(a) = v.as_array() {
                a.contains(&r[k])
            } else {
                *v == r[k]
            }
        })
    })
}
fn response(columns: Value, rows: Vec<Value>, h: &Value) -> Value {
    json!({"columns":columns,"rows":rows,"data_availability":h["raw"],"coverage":{"sealed":true,"frontier_us":h["end_us"],"retained_data":h["raw"]}})
}
pub(super) fn answer(s: &State, q: &Value) -> Result<Option<Value>> {
    let Some(h) = header(s)? else { return Ok(None) };
    let table = q["table"].as_str().unwrap_or("");
    if table == "retained_snapshot" {
        return verify(s);
    }
    if table == "summary_bounds" {
        return Ok(Some(
            json!({"min_us":h["origin_us"],"max_us":h["end_us"].as_i64().unwrap()-1,"total_requests":h["expected_requests"],"total_errors":h["expected_errors"],"data_availability":h["raw"]}),
        ));
    }
    if table == "retained_relation" {
        let name = q["relation"]
            .as_str()
            .filter(|t| TABLES.contains(t))
            .ok_or("400 retained relation")?;
        let mut rows = vec![];
        scan(s, |t, r| {
            if t == name {
                if rows.len() >= 100_000 {
                    return Err("413 retained relation limit".into());
                }
                rows.push(r.clone());
            }
            Ok(())
        })?;
        return Ok(Some(json!({"rows":rows,"data_availability":h["raw"]})));
    }
    if table == "run_peaks" {
        let mut items = vec![];
        let mut total = Value::Null;
        scan(s, |t, r| {
            if t == "requests_run_aggregated" {
                items.push(json!([
                    r["sampler_name"],
                    r["transaction_name"],
                    r["max_rpm"]
                ]));
            }
            if t == "tests_aggregated" {
                total = r.clone();
            }
            Ok(())
        })?;
        return Ok(Some(
            json!({"requests":{"columns":["sampler_name","transaction_name","max_rpm"],"rows":items},"requests_max_rpm":total["sampler_max_rpm"],"transactions_max_rpm":total["transaction_max_rpm"],"requests_bounds":[h["origin_us"],h["end_us"].as_i64().unwrap()-1],"transactions_bounds":[h["origin_us"],h["end_us"].as_i64().unwrap()-1]}),
        ));
    }
    if table == "transactions_run_aggregated"
        || (table == "requests_aggregated_1s" && q["final_statistics"] == true)
    {
        let sampler = table != "transactions_run_aggregated";
        let names = if sampler {
            vec![
                "sampler_name",
                "transaction_name",
                "total_count",
                "total_errors",
                "min",
                "max",
                "avg",
                "percentiles",
            ]
        } else {
            vec![
                "transaction_name",
                "min_response_time",
                "avg_response_time",
                "p50_response_time",
                "p75_response_time",
                "p90_response_time",
                "p95_response_time",
                "p99_response_time",
                "max_response_time",
                "max_rpm",
                "count",
                "failed_count",
            ]
        };
        let source = if sampler {
            "requests_run_aggregated"
        } else {
            table
        };
        let mut rows = vec![];
        scan(s, |t, r| {
            if t == source && matches(q, r) {
                if rows.len() >= 100_000 {
                    return Err("413 retained summary limit".into());
                }
                rows.push(if sampler {
                    json!([
                        r["sampler_name"],
                        r["transaction_name"],
                        r["count"],
                        r["failed_count"],
                        r["min_response_time"],
                        r["max_response_time"],
                        r["avg_response_time"],
                        [
                            r["p50_response_time"],
                            r["p75_response_time"],
                            r["p90_response_time"],
                            r["p95_response_time"],
                            r["p99_response_time"]
                        ]
                    ])
                } else {
                    Value::Array(names.iter().map(|n| r[n].clone()).collect())
                });
            }
            Ok(())
        })?;
        rows.sort_by_key(|r| {
            (
                r[0].is_null(),
                r[0].as_str().map(str::to_owned),
                r[1].is_null(),
                r[1].as_str().map(str::to_owned),
            )
        });
        return Ok(Some(response(json!(names), rows, &h)));
    }
    // Non-final cumulative statistics are raw-detail views (live dashboard SQL
    // reads requests_raw), so retain their original remaining-row semantics.
    if table != "requests_aggregated_1s" || q["collapse_time"] == true {
        return Ok(None);
    }
    let start = q["start_us"].as_i64().ok_or("400 start_us")?;
    let end = q["end_us"].as_i64().ok_or("400 end_us")?;
    if start < 0 || end <= start {
        return Err("400 retained query bounds".into());
    }
    let mut rows = vec![];
    let mut ratio_count = 0usize;
    let metrics = q["metrics_bucket_us"].as_i64();
    let sampler = q["sampler_bucket_us"].as_i64();
    if metrics.is_some_and(|n| n <= 0) || sampler.is_some_and(|n| n < 0) {
        return Err("400 retained bucket width".into());
    }
    let mut buckets = BTreeMap::<
        (i64, Option<String>, Option<String>),
        (
            i64,
            i64,
            indexed::DecimalMean,
            indexed::DecimalMean,
            Vec<Value>,
        ),
    >::new();
    scan(s, |t, r| {
        if t != "requests_aggregated_1s" || !matches(q, r) {
            return Ok(());
        }
        let time = r["time"].as_i64().ok_or("503 retained time")?;
        if time < start || time >= end {
            return Ok(());
        }
        let count = r["count"].as_i64().ok_or("503 retained count")?;
        let errors = r["error_count"].as_i64().ok_or("503 retained errors")?;
        if metrics.is_some() || sampler.is_some() {
            let width = metrics.or(sampler).unwrap_or(0);
            let time = if width > 0 {
                time.div_euclid(width) * width
            } else {
                time
            };
            let key = (
                time,
                if metrics.is_some() {
                    None
                } else {
                    r["sampler_name"].as_str().map(str::to_owned)
                },
                if metrics.is_some() {
                    None
                } else {
                    r["transaction_name"].as_str().map(str::to_owned)
                },
            );
            if !buckets.contains_key(&key) && buckets.len() >= 100_000 {
                return Err("413 retained query groups".into());
            }
            let e = buckets.entry(key).or_default();
            e.0 =
                e.0.checked_add(count)
                    .ok_or("503 retained count overflow")?;
            e.1 =
                e.1.checked_add(errors)
                    .ok_or("503 retained error count overflow")?;
            e.2.add_decimal(&r["mean_response_time"])?;
            e.3.add_decimal(&r["mean_connect_time"])?;
            if sampler.is_some() && !r["mean_response_time"].is_null() {
                ratio_count += 1;
                if ratio_count > 100_000 {
                    return Err("413 retained sampler ratios".into());
                }
                e.4.push(json!([r["mean_response_time"], 1]));
            }
        } else {
            if rows.len() >= 100_000 {
                return Err("413 retained query rows".into());
            }
            // These are exact retained decimal ratios, not invented raw samples.
            rows.push(json!([
                time,
                r["sampler_name"],
                r["transaction_name"],
                count,
                errors,
                count - errors,
                [
                    r["mean_response_time"],
                    r["mean_latency"],
                    r["mean_connect_time"],
                    r["bytes_in"],
                    r["bytes_out"]
                ],
                [
                    if r["mean_response_time"].is_null() {
                        0
                    } else {
                        1
                    },
                    if r["mean_latency"].is_null() { 0 } else { 1 },
                    if r["mean_connect_time"].is_null() {
                        0
                    } else {
                        1
                    },
                    1,
                    1
                ],
                null,
                null,
                null,
                null
            ]));
        }
        Ok(())
    })?;
    let columns = if metrics.is_some() {
        for ((time, _, _), e) in buckets {
            rows.push(json!([
                time,
                e.0,
                e.2.decimal(),
                e.3.decimal(),
                e.2.state(),
                e.3.state()
            ]));
        }
        json!([
            "time",
            "count",
            "response_mean",
            "connect_mean",
            "response_state",
            "connect_state"
        ])
    } else if sampler.is_some() {
        for ((time, sampler, transaction), e) in buckets {
            rows.push(json!([time, sampler, transaction, e.0, e.1, e.4]));
        }
        json!([
            "time",
            "sampler_name",
            "transaction_name",
            "count",
            "error_count",
            "response_ratios"
        ])
    } else {
        json!([
            "time",
            "sampler_name",
            "transaction_name",
            "count",
            "error_count",
            "successful",
            "sums",
            "counts",
            "min",
            "max",
            "all_histogram",
            "success_histogram"
        ])
    };
    Ok(Some(response(columns, rows, &h)))
}

//! Reconstruct Studio's reporting intervals from a sealed Enterprise bundle.
pub(super) mod tags;
use super::{Result, Scatter, ScatterPoint, Series as ScatterSeries, read, run as native};
use bt_local_db::Embedded;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

const SECOND: i64 = 1_000_000;
const PG_EPOCH_MS: i64 = 946_684_800_000;
type Series = (&'static str, String, Option<String>);

struct Window {
    imported_metrics: bool,
    include_failed: bool,
    origin: i64,
    end: i64,
    width: i64,
    generator_cpus: BTreeMap<String, f64>,
}
impl Window {
    fn open(db: &Embedded, id: &str, metadata: &Value, series: usize) -> Result<Self> {
        let bundle = db.admin(&format!("/runs/{id}/bundle"), &json!({}))?;
        let origin = metadata["trimOriginUs"]
            .as_i64()
            .or_else(|| bundle["origin_us"].as_i64())
            .ok_or("missing bundle start")?;
        let query = format!("/runs/{id}/query");
        let bounds = db.admin(&query, &json!({"table":"summary_bounds"}))?;
        let latest = db.admin(&query, &json!({"table":"live_window"}))?;
        let recorded_end = metadata["endedMs"]
            .as_i64()
            .map(|ms| (ms - PG_EPOCH_MS) * 1000)
            .or_else(|| bundle["frontier_us"].as_i64())
            .unwrap_or(origin);
        let end = recorded_end
            .max(latest["latest_us"].as_i64().unwrap_or(origin) + 1)
            .max(bounds["max_us"].as_i64().unwrap_or(origin) + 1)
            .max(origin + 1000);
        // Short runs keep one-second intervals. Long or many-series runs return
        // bounded chart data, independently of the number of physical samples.
        let target = (48_000 / series.max(1)).clamp(1, 3600) as i64;
        let width = (((end - origin - 1) / (target * SECOND)) + 1) * SECOND;
        let generator_cpus = metadata["generators"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|g| Some((g["id"].as_str()?.to_owned(), g["cpu"].as_f64()?)))
            .collect();
        Ok(Self {
            origin,
            end,
            width,
            include_failed: native::include_failed(metadata),
            imported_metrics: metadata["neoLoadMetrics"] == true,
            generator_cpus,
        })
    }
    fn range(&self, [from, to]: [f64; 2]) -> Result<(i64, i64)> {
        if !from.is_finite() || !to.is_finite() || to <= from {
            return Err("Invalid chart time range".into());
        }
        let at = |seconds: f64| {
            self.origin
                .saturating_add((seconds * SECOND as f64).round() as i64)
                .clamp(self.origin, self.end)
        };
        Ok((
            if from <= 0. {
                self.origin / 1000 * 1000
            } else {
                at(from)
            },
            at(to),
        ))
    }
    fn start(&self) -> i64 {
        self.origin / self.width * self.width
    }
    fn slot(&self, time: i64) -> usize {
        ((time - self.start()).max(0) / self.width) as usize
    }
}

/// Hold only the most recent bucket for each cached label. A label lives
/// either here or in the ordered bucket map for a given slot, never both.
struct RecentSeries {
    entries: Vec<Option<(Series, usize, Measures)>>,
    budget: usize,
}

impl RecentSeries {
    const SLOTS: usize = 256;

    fn new(enabled: bool) -> Self {
        Self {
            entries: (0..if enabled { Self::SLOTS } else { 0 })
                .map(|_| None)
                .collect(),
            budget: Self::SLOTS,
        }
    }

    fn flush(&mut self, buckets: &mut [BTreeMap<Series, Measures>]) {
        for (key, index, stats) in self.entries.drain(..).flatten() {
            let previous = buckets[index].insert(key, stats);
            debug_assert!(previous.is_none());
        }
    }

    fn lookup(
        &mut self,
        buckets: &mut [BTreeMap<Series, Measures>],
        index: usize,
        name: &str,
        parent: Option<&str>,
        custom: &BTreeSet<(&str, Option<&str>)>,
    ) -> Option<(&'static str, &mut Measures)> {
        use std::hash::{DefaultHasher, Hasher};
        if self.entries.is_empty() {
            return None;
        }
        // Stop probing on sustained misses. Flush before falling back so
        // subsequent samples continue the same sums in arrival order.
        if self.budget == 0 {
            self.flush(buckets);
            return None;
        }
        if name.len() + parent.map_or(0, str::len) > 256 {
            self.budget -= 1;
            return None;
        }
        let mut hash = DefaultHasher::new();
        hash.write(name.as_bytes());
        // The DB may deliver an entire series at once. A single collision
        // should not turn a long sequence of identical labels into misses.
        let first = hash.finish() as usize % Self::SLOTS;
        let mut slot = first;
        while let Some((key, _, _)) = &self.entries[slot] {
            if key.1 == name && key.2.as_deref() == parent {
                break;
            }
            slot = (slot + 1) % Self::SLOTS;
            if slot == (first + 4) % Self::SLOTS {
                self.budget -= 1;
                return None;
            }
        }
        let entry = &mut self.entries[slot];
        let (key, last, stats) = entry.get_or_insert_with(|| {
            let kind = if custom.contains(&(name, parent)) {
                "custom"
            } else {
                "request"
            };
            (
                (kind, name.to_owned(), parent.map(str::to_owned)),
                index,
                Measures::default(),
            )
        });
        if *last != index {
            // Blocks may arrive out of order. Resume any prior accumulator.
            let next = buckets[index].remove(key).unwrap_or_default();
            let previous = buckets[*last].insert(key.clone(), std::mem::replace(stats, next));
            debug_assert!(previous.is_none());
            *last = index;
            self.budget -= 1;
        } else if stats.count == 0 {
            self.budget -= 1;
        } else {
            self.budget = (self.budget + 1).min(Self::SLOTS);
        }
        Some((key.0, stats))
    }
}

#[derive(Default)]
struct Measures {
    count: i64,
    errors: i64,
    weighted_ms: f64,
    observed: i64,
    min: Option<f64>,
    max: Option<f64>,
}
impl Measures {
    fn add(
        &mut self,
        count: i64,
        errors: i64,
        mean: Option<f64>,
        min: Option<f64>,
        max: Option<f64>,
    ) {
        self.count += count;
        self.errors += errors;
        if let Some(mean) = mean {
            self.weighted_ms += mean * count as f64;
            self.observed += count;
        }
        if let Some(min) = min {
            self.min = Some(self.min.map_or(min, |v| v.min(min)));
        }
        if let Some(max) = max {
            self.max = Some(self.max.map_or(max, |v| v.max(max)));
        }
    }
    fn include_seconds(&mut self, stats: &bt_local_db::RequestTiming) {
        self.count += stats.count;
        self.errors += stats.errors;
        self.observed += stats.observed;
        self.weighted_ms += stats.sum as f64;
        if let Some(min) = stats.min {
            self.min = Some(self.min.unwrap_or(f64::INFINITY).min(min as f64));
        }
        if let Some(max) = stats.max {
            self.max = Some(self.max.unwrap_or(f64::NEG_INFINITY).max(max as f64));
        }
    }
    fn mean(&self) -> Option<f64> {
        (self.observed > 0).then_some(self.weighted_ms / self.observed as f64)
    }
    fn row(self, (kind, name, parent): Series) -> Value {
        json!({"kind":kind,"name":name,"parent":parent,"count":self.count,"errors":self.errors,
            "avgMs":self.mean(),"minMs":self.min,"maxMs":self.max})
    }
}
fn number(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_str()?.parse().ok())
}
fn rows(answer: &Value) -> Result<&Vec<Value>> {
    answer["rows"]
        .as_array()
        .ok_or_else(|| "missing database rows".into())
}

fn metadata(root: &Path, id: &str) -> Result<Value> {
    let path = root.join(id).join("run.json");
    if path.is_file() {
        read(&path)
    } else {
        Ok(Value::Null)
    }
}

pub(super) fn scatter(
    root: &Path,
    id: &str,
    series: &ScatterSeries,
    range: Option<[f64; 2]>,
) -> Result<Scatter> {
    let db = super::stores::sealed(root, id)?;
    let window = Window::open(&db, id, &metadata(root, id)?, 1)?;
    let (start, end) = match range {
        Some(r) => window.range(r)?,
        None => (window.origin / 1000 * 1000, window.end),
    };
    let (kind, name, parent) = series;
    let scan: Box<dyn Fn(&mut dyn FnMut(i64, bool, Option<i64>)) -> Result<()>> =
        match kind.as_str() {
            "transaction" => {
                Box::new(|visit| db.visit_transaction_timings(id, start, end, name, visit))
            }
            "request" | "custom" => Box::new(move |visit| {
                let wanted = |sampler: &str, transaction: Option<&str>, _: Option<&str>| {
                    sampler == name.as_str() && transaction == parent.as_deref()
                };
                db.visit_series_timings(id, start, end, wanted, visit)
            }),
            _ => return Err("Unknown scatter series kind".into()),
        };
    series_points(start, end, SCATTER_LIMIT, scan)
}

/// The most samples of one series the raw scatter of a saved run is sent: 27 MB on the wire
/// and 51 MB in Studio, read in a few hundred milliseconds and drawn in tens.
const SCATTER_LIMIT: usize = 3_000_000;
/// The parts of the period a reduced series keeps the slowest samples of.
const SLOW_PARTS: usize = 1000;

/// The samples from `start` to `end` that `scan` visits, by completion time: all of them up
/// to `limit`. Above it, a second scan keeps every n-th sample, spread as the samples are, in
/// three quarters of `limit`, every error (or every n-th of them) in an eighth, and the
/// slowest of each thousandth of the period in the last eighth, so the reduced chart has the
/// shape, errors and outliers of the whole one.
fn series_points(
    start: i64,
    end: i64,
    limit: usize,
    mut scan: impl FnMut(&mut dyn FnMut(i64, bool, Option<i64>)) -> Result<()>,
) -> Result<Scatter> {
    let (mut found, mut total, mut errors) = (Vec::<(i64, i64, bool)>::new(), 0usize, 0usize);
    scan(&mut |at, ok, ms| {
        // A sample without a response time has no place on the chart.
        if let Some(ms) = ms {
            total += 1;
            errors += usize::from(!ok);
            if found.len() < limit {
                // Cap the last growth step at the sampling budget.
                if found.len() == found.capacity() && found.len() > limit / 2 {
                    found.reserve_exact(limit - found.len());
                }
                found.push((at, ms, ok));
            }
        }
    })?;
    if total > limit {
        // Reuse the full first pass for downsampling without keeping both
        // point arrays alive during the second scan.
        found.clear();
        reduced(start, end, limit, total, errors, &mut found, scan)?;
    }
    found.sort_by_key(|p| p.0);
    Ok(Scatter {
        points: found
            .into_iter()
            .map(|(at, ms, ok)| ScatterPoint {
                at_ms: at / 1000 + PG_EPOCH_MS,
                duration_us: ms * 1000,
                ok,
            })
            .collect(),
        total: total as u64,
    })
}

fn reduced(
    start: i64,
    end: i64,
    limit: usize,
    total: usize,
    errors: usize,
    kept: &mut Vec<(i64, i64, bool)>,
    mut scan: impl FnMut(&mut dyn FnMut(i64, bool, Option<i64>)) -> Result<()>,
) -> Result<()> {
    use std::{cmp::Reverse, collections::BinaryHeap};
    let spread = total.div_ceil(limit / 4 * 3).max(1);
    let error_step = errors.div_ceil(limit / 8).max(1);
    let slow_kept = (limit / 8 / SLOW_PARTS).max(1);
    let part_us = ((end - start) / SLOW_PARTS as i64).max(1);
    let mut slowest: Vec<BinaryHeap<Reverse<(i64, usize, i64, bool)>>> =
        (0..SLOW_PARTS).map(|_| BinaryHeap::new()).collect();
    let (mut n, mut error) = (0usize, 0usize);
    scan(&mut |at, ok, ms| {
        let Some(ms) = ms else { return };
        if n.is_multiple_of(spread) || (!ok && error.is_multiple_of(error_step)) {
            kept.push((at, ms, ok));
        } else {
            let part = (((at - start) / part_us).max(0) as usize).min(SLOW_PARTS - 1);
            let heap = &mut slowest[part];
            if heap.len() < slow_kept {
                heap.push(Reverse((ms, n, at, ok)));
            } else if heap.peek().is_some_and(|Reverse(least)| ms > least.0) {
                heap.pop();
                heap.push(Reverse((ms, n, at, ok)));
            }
        }
        n += 1;
        error += usize::from(!ok);
    })?;
    kept.extend(
        slowest
            .into_iter()
            .flatten()
            .map(|Reverse((ms, _, at, ok))| (at, ms, ok)),
    );
    Ok(())
}

/// The dashboard (`range` none), or the statistics of a time window.
pub(super) fn load(root: &Path, id: &str, range: Option<[f64; 2]>, compact: bool) -> Result<Value> {
    let db = super::stores::sealed(root, id)?;
    let metadata = metadata(root, id)?;
    let custom = custom_keys(&db, id, &metadata)?;
    if let Some(range) = range {
        return window_stats(
            &db,
            id,
            &metadata,
            &custom,
            range,
            &super::archive::bundle_dir(root, id),
        );
    }
    let detail = native::statistics(&db, id, &metadata)?;
    let requests = detail["requests"].as_array().ok_or("missing requests")?;
    let transactions = detail["transactions"]
        .as_array()
        .ok_or("missing transactions")?;
    let w = Window::open(&db, id, &metadata, requests.len() + transactions.len())?;
    let kind = |key: &(String, Option<String>)| {
        if custom.contains(key) {
            "custom"
        } else {
            "request"
        }
    };
    let chart = chart_ticks(&db, id, &w, w.origin, &custom, requests.len(), compact)?;
    let Chart {
        ticks,
        labels,
        http,
        failures,
        messages,
        ..
    } = chart;
    let elapsed = metadata["seconds"]
        .as_f64()
        .unwrap_or((w.end - w.origin) as f64 / SECOND as f64);
    let rate_seconds = metadata["neoLoadRateSeconds"].as_f64().filter(|s| *s > 0.);
    let mut summary_rows = Vec::new();
    for (rows, is_tx) in [(requests, false), (transactions, true)] {
        for r in rows {
            let key = (
                r["name"].as_str().unwrap_or_default().into(),
                r["parent"].as_str().map(str::to_owned),
            );
            summary_rows.push(json!({"kind":if is_tx{"transaction"}else{kind(&key)},"name":key.0,"parent":key.1,"count":r["count"],"errors":r["errors"],
                "avgMs":r["avg"],"minMs":r["min"],"maxMs":r["max"],"p50Ms":r["p50"],"p95Ms":r["p95"],"p99Ms":r["p99"],"perSecond":r["count"].as_f64().unwrap_or(0.)/rate_seconds.unwrap_or(elapsed).max(0.001),"reasons":{}}));
        }
    }
    for (name, count) in messages {
        summary_rows.push(
            json!({"kind":"message","name":name,"parent":null,"count":count,"errors":0,
            "perSecond":count as f64 / elapsed.max(0.001), "reasons":{}}),
        );
    }
    let errors = latest_errors(&db, id, w.origin / 1000 * 1000, w.end, &[])?;
    let mut dashboard = json!({"startMs":w.origin/1000+PG_EPOCH_MS,"intervalSeconds":w.width/SECOND,"runErrors":errors,
        "summary":{"type":"summary","metricsPrecision":metadata["metricsPrecision"],"droppedArrivals":metadata["droppedArrivals"],"interrupted":metadata["interrupted"],"scriptErrors":metadata["scriptErrors"],"runMetadata":metadata["runMetadata"],"scenario":metadata["scenario"],"thresholds":metadata["thresholds"],"thresholdBaseline":metadata["thresholdBaseline"],"seconds":elapsed,"requests":http,"errors":failures,"rows":summary_rows,"startupMs":null}});
    if metadata["thresholdWarmupSeconds"].is_number() {
        dashboard["summary"]["thresholdWarmupSeconds"] = metadata["thresholdWarmupSeconds"].clone();
        if let Some(drops) = metadata.get("thresholdDroppedArrivals") {
            dashboard["summary"]["thresholdDroppedArrivals"] = drops.clone();
        }
    }
    if metadata["serverLimits"].is_array() {
        dashboard["summary"]["serverLimits"] = metadata["serverLimits"].clone();
    }
    if let Some(seconds) = rate_seconds {
        dashboard["summary"]["rateSeconds"] = json!(seconds);
    }
    if let Ok(hardware) = db.admin(
        &format!("/runs/{id}/query"),
        &json!({"table":"generator_hardware"}),
    ) {
        dashboard["summary"]["logicalCpus"] = hardware["statistics"]["totals"]["total_cpu"].clone();
    }
    if let Some(state) = metadata["browserResources"].as_str() {
        dashboard["summary"]["browserResources"] = state.into();
    }
    // Keep an old or very large bundle readable when the optional breakdown
    // exceeds its independent budget. Never expose a partial matrix.
    match tags::project(&db, id, &w) {
        Ok(Some(tags)) => dashboard["summary"]["tagBreakdown"] = json!(tags),
        Ok(None) => (),
        Err(_) => {
            dashboard["summary"]["tagBreakdown"] = json!(tags::TagBreakdown {
                warning: Some(
                    "Tag breakdown unavailable. Check retention and tag cardinality.".into()
                ),
                ..Default::default()
            })
        }
    }
    dashboard["ticks"] = Value::Array(ticks);
    dashboard["finalStatistics"] = detail;
    if compact {
        dashboard["series"] = json!(labels);
    }
    Ok(dashboard)
}
fn stored_error_type(code: &str, reason: &str) -> String {
    match code {
        "Read timeout" | "Connection timeout" | "NeoLoad transaction" | "NeoLoad metric" => {
            code.to_owned()
        }
        c if c.starts_with("NL-") => c.to_owned(),
        _ => bt_sink::error_type(code.parse().unwrap_or(0), code == "CUSTOM", reason),
    }
}

/// How many errors a run's error list holds.
const LATEST_ERRORS: usize = 20;

/// The latest errors from `start` to `end`; with `types`, only those of these types (the series
/// of the errors chart: [`stored_error_type`] of the row's code and message, as the chart
/// counts them), so that a rare type is listed though newer errors are of others.
pub(super) fn latest_errors(
    db: &Embedded,
    id: &str,
    start: i64,
    end: i64,
    types: &[String],
) -> Result<Vec<Value>> {
    if end <= start {
        return Ok(Vec::new());
    }
    let path = &format!("/runs/{id}/query");
    let latest = |filters: Option<Value>| -> Result<Vec<Value>> {
        let mut query = json!({"table":"requests_error",
            "start_us":start,"end_us":end,"latest":true,"limit":LATEST_ERRORS});
        if let Some(filters) = filters {
            query["filters"] = filters;
        }
        Ok(rows(&db.admin(path, &query)?)?.clone())
    };
    let found = if types.is_empty() {
        latest(None)?
    } else {
        // The codes and messages of the wanted types, which the chart groups them by.
        let pairs: Vec<(Value, Value)> = match db.error_pairs(id, start, end)? {
            Some(pairs) => pairs
                .into_iter()
                .map(|(code, message)| (json!(code), json!(message)))
                .collect(),
            None => {
                let groups = db.admin(
                    path,
                    &json!({"table":"error_groups","start_us":start,"end_us":end,
                        "group_by":"type","bucket_us":(end - start + SECOND - 1) / SECOND * SECOND}),
                )?;
                rows(&groups)?
                    .iter()
                    .map(|r| (r[1].clone(), r[2].clone()))
                    .collect()
            }
        };
        let mut found = Vec::new();
        for filters in type_filters(pairs, types) {
            found.extend(latest(Some(filters))?);
        }
        found.sort_by_key(|r| std::cmp::Reverse(r[0].as_i64()));
        found
    };
    Ok(found
        .iter()
        .map(error_row)
        .filter(|e| types.is_empty() || types.iter().any(|t| e["errorType"] == t.as_str()))
        .take(LATEST_ERRORS)
        .collect())
}

/// The `requests_error` filters that find the errors of `types` among the (code, message)
/// pairs of a range: one per code, by the code alone when every message of it is of a wanted
/// type (an HTTP status), else by the code and the wanted messages.
fn type_filters(pairs: impl IntoIterator<Item = (Value, Value)>, types: &[String]) -> Vec<Value> {
    let mut codes = BTreeMap::<String, (Value, Vec<Value>, bool)>::new();
    for (code, message) in pairs {
        let kind = stored_error_type(
            code.as_str().unwrap_or_default(),
            message.as_str().unwrap_or_default(),
        );
        let (_, messages, all) = codes
            .entry(code.to_string())
            .or_insert_with(|| (code.clone(), Vec::new(), true));
        if !types.contains(&kind) {
            *all = false;
        } else if !messages.contains(&message) {
            messages.push(message);
        }
    }
    codes
        .into_values()
        .filter(|(_, messages, _)| !messages.is_empty())
        .map(|(code, messages, all)| {
            if all {
                json!({"response_code":[code]})
            } else {
                json!({"response_code":[code],"response_message":messages})
            }
        })
        .collect()
}

/// An error row of `requests_error` as the error list shows it.
fn error_row(r: &Value) -> Value {
    // The error's type, as the chart counts it: of its code and its message.
    let message = r[11].as_str().unwrap_or_default();
    // A failed browser transaction: no code and no times, named by its error's first line
    // under the transaction's name (bt-writer-db's `browser_error`). Shown as the
    // transaction, with its message, page and the hash of its screenshot.
    if r[6].is_null() && r[7].is_null() {
        return json!({
            "type": "sample", "kind": "transaction", "ok": false,
            "endMs": r[0].as_i64().unwrap_or(0) / 1000 + PG_EPOCH_MS, "atUs": r[0],
            "transaction": null, "name": r[4], "ms": null, "connectMs": null, "url": r[9],
            "status": 0, "errorType": stored_error_type("", message), "error": message,
            "protocol": bt_sink::BROWSER,
            "screenshotHash": r[14].as_str().filter(|s| *s != "null"),
            "sent": null, "received": null,
        });
    }
    let code = r[6].as_str().unwrap_or_default();
    let transaction_error = code == "NeoLoad transaction";
    let status = code.parse::<u16>().unwrap_or(0);
    let reason = Some(message)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| r[10].as_str().unwrap_or(""));
    let request = r[12].as_str().unwrap_or_default();
    let (headers, body) = request
        .split_once("\r\n\r\n")
        .or_else(|| request.split_once("\n\n"))
        .unwrap_or((request, ""));
    json!({
        "type": "sample", "kind": if transaction_error {"transaction"} else if code=="NeoLoad metric" {"custom"} else {"request"}, "ok": false,
        "endMs": r[0].as_i64().unwrap_or(0) / 1000 + PG_EPOCH_MS,
        "transaction": if transaction_error {&Value::Null}else{&r[4]}, "name": if transaction_error {&r[4]}else{&r[5]}, "ms": r[7], "connectMs": r[8], "url": r[9],
        "status": status, "errorType": stored_error_type(code, message),
        "error": reason,
        "sent": null, "received": null, "requestHeaders": headers, "requestBody": body,
        "responseHeaders": r[13], "responseBody": r[14].as_str().filter(|s| *s != "null")
    })
}

/// The screenshot of a failed browser transaction: the `browser_screenshots` row its error
/// row (at `at_us`, the store's time) names by `hash`, as `{ mimeType, base64 }`.
pub(super) fn screenshot(root: &Path, id: &str, hash: &str, at_us: i64) -> Result<Option<Value>> {
    let db = super::stores::sealed(root, id)?;
    let answer = db.admin(
        &format!("/runs/{id}/query"),
        &json!({"table":"browser_screenshots","start_us":at_us,"end_us":at_us + 1,
            "filters":{"screenshot_hash":hash},"limit":1,"columns":["mime_type","data"]}),
    )?;
    Ok(rows(&answer)?
        .first()
        .map(|r| json!({"mimeType": r[0], "base64": r[1]})))
}

pub(super) fn window_errors(
    root: &Path,
    id: &str,
    range: [f64; 2],
    types: &[String],
) -> Result<Vec<Value>> {
    let db = super::stores::sealed(root, id)?;
    let w = Window::open(&db, id, &metadata(root, id)?, 1)?;
    let (start, end) = w.range(range)?;
    latest_errors(&db, id, start, end, types)
}

fn custom_keys(
    db: &Embedded,
    id: &str,
    metadata: &Value,
) -> Result<BTreeSet<(String, Option<String>)>> {
    let mut custom: BTreeSet<(String, Option<String>)> = BTreeSet::new();
    if let Some(keys) = metadata["customSeries"].as_array() {
        for key in keys {
            if let Some(name) = key[0].as_str() {
                custom.insert((name.to_owned(), key[1].as_str().map(str::to_owned)));
            }
        }
    } else {
        custom = db.custom_series(id)?;
    }
    Ok(custom)
}

fn visit_request_buckets(
    db: &Embedded,
    id: &str,
    start: i64,
    end: i64,
    series: usize,
    width: i64,
    mut visit: impl FnMut(i64, &str, Option<&str>, &bt_local_db::RequestTiming),
) -> Result<()> {
    // For narrow intervals the typed visitor avoids building JSON rows. At
    // five seconds and up, let the DB combine seconds before returning them.
    // Retained SQL snapshots still return individual seconds. The caller
    // also merges partial buckets that straddle two bounded reads.
    let batch = (16_384 / series.max(1)).clamp(1, 3600) as i64 * SECOND;
    if width.min(batch) < 5 * SECOND && db.visit_request_seconds(id, start, end, &mut visit)? {
        return Ok(());
    }
    let mut left = start;
    while left < end {
        let right = left.saturating_add(batch).min(end);
        let answer = db.admin(
            &format!("/runs/{id}/query"),
            &json!({"table":"requests_aggregated_1s","start_us":left,"end_us":right,"bucket_us":width}),
        )?;
        for row in rows(&answer)? {
            let stats = bt_local_db::RequestTiming {
                sent: number(&row[6][4]).unwrap_or_default() as i64,
                received: number(&row[6][3]).unwrap_or_default() as i64,
                count: row[3].as_i64().unwrap_or_default(),
                errors: row[4].as_i64().unwrap_or_default(),
                sum: number(&row[6][0]).unwrap_or_default() as i64,
                observed: number(&row[7][0]).unwrap_or_default() as i64,
                min: number(&row[8]).map(|n| n as i64),
                max: number(&row[9]).map(|n| n as i64),
            };
            visit(
                row[0].as_i64().ok_or("Invalid request timestamp")?,
                row[1].as_str().unwrap_or_default(),
                row[2].as_str(),
                &stats,
            );
        }
        left = right;
    }
    Ok(())
}

fn window_stats(
    db: &Embedded,
    id: &str,
    metadata: &Value,
    custom: &BTreeSet<(String, Option<String>)>,
    [from, to]: [f64; 2],
    bundle: &Path,
) -> Result<Value> {
    let w = Window::open(db, id, metadata, 1)?;
    let (start, end) = w.range([from, to])?;
    let mut result = Vec::new();
    if end <= start {
        return Ok(json!(result));
    }
    if metadata["rawCleared"] == true || !Embedded::has_request_blocks(bundle)? {
        let mut groups = BTreeMap::<Series, Measures>::new();
        let first = start.div_euclid(SECOND) * SECOND;
        visit_request_buckets(db, id, first, end, 1, SECOND, |_, name, parent, s| {
            let key = (name.to_owned(), parent.map(str::to_owned));
            let kind = if custom.contains(&key) {
                "custom"
            } else {
                "request"
            };
            let group = groups.entry((kind, key.0, key.1)).or_default();
            group.include_seconds(s);
        })?;
        let covered_start = first.max(w.origin);
        let covered_end = (((end - 1).div_euclid(SECOND) + 1) * SECOND).min(w.end);
        let covered_seconds = (covered_end - covered_start).max(1) as f64 / SECOND as f64;
        for (key, stats) in groups {
            let mut row = stats.row(key);
            row["perSecond"] = json!(row["count"].as_f64().unwrap_or(0.) / covered_seconds);
            row["reasons"] = json!({});
            result.push(row);
        }
    }
    let histograms = if native::include_failed(metadata) {
        native::inclusive_histograms(db, id, start, end)?
    } else {
        db.window_histograms(id, start, end)?
    };
    for row in histograms {
        let transaction = row["transaction"].as_str().map(str::to_owned);
        let sampler = row["sampler"].as_str().map(str::to_owned);
        // A sampler row is a request or custom sample under its transaction, if any.
        let (kind, name, parent) = match sampler {
            None => ("transaction", transaction.unwrap_or_default(), None),
            Some(name) if custom.contains(&(name.clone(), transaction.clone())) => {
                ("custom", name, transaction)
            }
            Some(name) => ("request", name, transaction),
        };
        let bins: Vec<(i64, u64)> =
            serde_json::from_value(row["bins"].clone()).map_err(|e| e.to_string())?;
        let n: u64 = bins.iter().map(|b| b.1).sum();
        let at = |rank: u64| {
            let mut seen = 0;
            bins.iter()
                .find(|b| {
                    seen += b.1;
                    seen > rank
                })
                .map(|b| b.0 as f64)
        };
        // Interpolated like the final statistics (percentile_cont).
        let quantile = |pct: f64| {
            let position = n.checked_sub(1)? as f64 * pct;
            let (low, high) = (at(position.floor() as u64)?, at(position.ceil() as u64)?);
            Some((high - low).mul_add(position.fract(), low))
        };
        let sum: f64 = bins.iter().map(|b| b.0 as f64 * b.1 as f64).sum();
        result.push(json!({"kind":kind,"name":name,"parent":parent,"count":row["count"],"errors":row["failed"],
            "avgMs":(n>0).then_some(sum/n as f64),"p50Ms":quantile(0.5),"p95Ms":quantile(0.95),"p99Ms":quantile(0.99),
            "minMs":bins.first().map(|b|b.0),"maxMs":bins.last().map(|b|b.0),"perSecond":row["count"].as_f64().unwrap_or(0.)/((end-start) as f64/SECOND as f64),"reasons":{}}));
    }
    Ok(json!(result))
}

type Observations = BTreeMap<(&'static str, String), BTreeMap<i64, (f64, i64)>>;
struct Chart {
    observed: Observations,
    ticks: Vec<Value>,
    labels: Vec<Series>,
    http: i64,
    failures: i64,
    messages: BTreeMap<String, i64>,
}

fn chart_ticks(
    db: &Embedded,
    id: &str,
    w: &Window,
    from: i64,
    custom: &BTreeSet<(String, Option<String>)>,
    request_series: usize,
    compact: bool,
) -> Result<Chart> {
    let kind = |key: &(String, Option<String>)| {
        if custom.contains(key) {
            "custom"
        } else {
            "request"
        }
    };
    let path = format!("/runs/{id}/query");
    let query = |table: &str, start: i64, end: i64, mut options: Value| {
        options["table"] = json!(table);
        options["start_us"] = json!(start);
        options["end_us"] = json!(end);
        db.admin(&path, &options)
    };
    let start = if from == w.origin {
        from / 1000 * 1000
    } else {
        from
    };
    let first_slot = w.slot(from);
    let slot = |time| w.slot(time).saturating_sub(first_slot);
    let n = slot(w.end - 1) + 1;
    let mut buckets: Vec<BTreeMap<Series, Measures>> = Vec::with_capacity(n);
    buckets.resize_with(n, BTreeMap::new);
    let mut bytes = vec![(0i64, 0i64); n];
    // Enterprise raw mode plots latency at observed timestamps and keeps a
    // separate regular time axis for rates. Never retain these outside deep zoom.
    let raw_latency = w.width < SECOND && w.end - from <= 5 * SECOND;
    let mut observed = Observations::new();
    let first_second = from.div_euclid(SECOND) * SECOND;
    if w.width < SECOND || w.include_failed {
        // The visitor lends labels for one sample. Reuse the lookup strings
        // and only copy a series when it first appears in a chart bucket.
        let custom_labels: BTreeSet<_> = custom
            .iter()
            .map(|(name, parent)| (name.as_str(), parent.as_deref()))
            .collect();
        let mut key: Series = ("request", String::new(), None);
        let mut recent = RecentSeries::new(!raw_latency);
        db.visit_raw_timings(
            id,
            start,
            w.end,
            |time, name, parent, failed, ms, sent, received| {
                let index = slot(time);
                let (kind, stats) = if let Some(hit) =
                    recent.lookup(&mut buckets, index, name, parent, &custom_labels)
                {
                    hit
                } else {
                    key.0 = if custom_labels.contains(&(name, parent)) {
                        "custom"
                    } else {
                        "request"
                    };
                    name.clone_into(&mut key.1);
                    match parent {
                        Some(p) => p.clone_into(key.2.get_or_insert_with(String::new)),
                        None => key.2 = None,
                    }
                    let bucket = &mut buckets[index];
                    let stats = match bucket.get_mut(&key) {
                        Some(stats) => stats,
                        None => bucket.entry(key.clone()).or_default(),
                    };
                    (key.0, stats)
                };
                if kind == "request" {
                    bytes[index].0 += sent;
                    bytes[index].1 += received;
                }
                if raw_latency && let Some(ms) = ms {
                    let point = observed
                        .entry((kind, name.to_owned()))
                        .or_default()
                        .entry(time)
                        .or_default();
                    point.0 += ms as f64;
                    point.1 += 1;
                }
                let value = ms.map(|n| n as f64);
                stats.add(1, i64::from(failed), value, value, value);
            },
        )?;
        recent.flush(&mut buckets);
    } else {
        visit_request_buckets(
            db,
            id,
            first_second,
            w.end,
            request_series,
            w.width,
            |time, name, parent, stats| {
                let key = (name.to_owned(), parent.map(str::to_owned));
                if !custom.contains(&key) {
                    bytes[slot(time)].0 += stats.sent;
                    bytes[slot(time)].1 += stats.received;
                }
                buckets[slot(time)]
                    .entry((kind(&key), key.0, key.1))
                    .or_default()
                    .include_seconds(stats);
            },
        )?;
    }
    let tx = query(
        "transaction_live",
        start,
        w.end,
        json!({"bucket_us":if raw_latency {1} else {w.width}}),
    )?;
    for r in rows(&tx)? {
        let stat = buckets[slot(r[0].as_i64().ok_or("invalid transaction time")?)]
            .entry((
                "transaction",
                r[1].as_str().unwrap_or_default().into(),
                None,
            ))
            .or_default();
        let mean = number(&r[3])
            .zip(number(&r[4]))
            .and_then(|(sum, n)| (n > 0.).then_some(sum / n));
        if raw_latency
            && let (Some(sum), Some(n)) = (number(&r[3]), r[4].as_i64())
            && n > 0
        {
            observed
                .entry(("transaction", r[1].as_str().unwrap_or_default().into()))
                .or_default()
                .insert(r[0].as_i64().unwrap(), (sum, n));
        }
        stat.add(
            r[2].as_i64().unwrap_or(0),
            r[8].as_i64().unwrap_or(0),
            mean,
            number(&r[5]),
            number(&r[6]),
        );
    }
    let vus = query(
        "virtual_users_totals",
        start,
        w.end,
        json!({"bucket_us":w.width}),
    )?;
    let mut users = vec![None; n];
    for r in rows(&vus)? {
        users[slot(r[0].as_i64().ok_or("invalid VU time")?)] = r[1].as_i64();
    }
    // A VU count stays in effect until the next report. Carry the latest
    // preceding report into a zoom window that starts between VU updates.
    let mut active = 0;
    let mut right = from;
    let mut lookback = SECOND;
    while right > w.origin {
        let left = (right - lookback).max(w.origin);
        let prior = query(
            "virtual_users_totals",
            left,
            right,
            json!({"bucket_us":1000}),
        )?;
        if let Some(value) = rows(&prior)?.last().and_then(|row| row[1].as_i64()) {
            active = value;
            break;
        }
        right = left;
        lookback = lookback.saturating_mul(2);
    }
    let mut error_types = vec![BTreeMap::<String, i64>::new(); n];
    // Keep the latest observation in each chart bucket. Bound query memory on long runs.
    let mut messages = BTreeMap::new();
    let mut resources = vec![BTreeMap::<String, f64>::new(); n];
    let mut left = start;
    while left < w.end {
        let right = (left + 3600 * SECOND).min(w.end);
        let groups = query(
            "error_groups",
            left,
            right,
            json!({"group_by":"type","bucket_us":w.width}),
        )?;
        for row in rows(&groups)? {
            let code = row[1].as_str().unwrap_or_default();
            let kind = stored_error_type(code, row[2].as_str().unwrap_or_default());
            *error_types[slot(row[0].as_i64().ok_or("invalid error time")?)]
                .entry(kind)
                .or_default() += row[3].as_i64().unwrap_or(0);
        }
        // Older runs stored the CLI runtime under its former name.
        let metrics = query(
            "runtime_metrics",
            left,
            right,
            if w.imported_metrics {
                json!({"columns":["time","metric_name","metric_value"],"filters":{"runtime":["breaktest"]}})
            } else {
                json!({
                    "columns":["time","metric_name","metric_value","location","source"], "filters":{"runtime":["breaktest","breaktest-rs"],
                    "metric_name":["incoming_messages","generator_sent_bytes_per_second","generator_received_bytes_per_second","generator_cpu_percent","generator_rss_bytes","controller_cpu_percent","controller_rss_bytes",
                        "host_cpu_percent","host_user_cpu_percent","host_system_cpu_percent",
                        "browser_cpu_percent","browser_pss_bytes","browser_footprint_bytes","browser_rss_bytes","browser_processes"]}
                })
            },
        )?;
        for row in rows(&metrics)? {
            if let (Some(time), Some(name), Some(value)) =
                (row[0].as_i64(), row[1].as_str(), number(&row[2]))
            {
                // Counters from every batch and generator add up, unlike resource gauges.
                if name == "incoming_messages"
                    && let Some(label) = row[4].as_str()
                {
                    let count = value as i64;
                    *messages.entry(label.to_owned()).or_default() += count;
                    buckets[slot(time)]
                        .entry(("message", label.to_owned(), None))
                        .or_default()
                        .count += count;
                    continue;
                }
                let bucket = &mut resources[slot(time)];
                // For a distributed run the DB location column is the unique
                // generator ID, even when several share one display location.
                if let Some(id) = row[3].as_str()
                    && let Some(cpu) = w.generator_cpus.get(id)
                {
                    bucket.insert(format!("{id}:cpu_capacity"), *cpu);
                    bucket.insert(format!("{id}:{name}"), value);
                } else {
                    bucket.insert(name.to_owned(), value);
                }
            }
        }
        left = right;
    }
    let (mut http, mut failures) = (0, 0);
    let mut ticks = Vec::with_capacity(n);
    let mut series_ids = BTreeMap::<Series, usize>::new();
    let mut labels = Vec::new();
    for (i, bucket) in buckets.into_iter().enumerate() {
        active = users[i].unwrap_or(active);
        let mut series = Vec::with_capacity(bucket.len());
        for (key, stat) in bucket {
            if key.0 == "request" {
                http += stat.count;
            }
            if key.0 != "transaction" {
                failures += stat.errors;
            }
            if compact {
                let id = *series_ids.entry(key.clone()).or_insert_with(|| {
                    labels.push(key);
                    labels.len() - 1
                });
                series.push(json!([
                    id,
                    stat.count,
                    stat.errors,
                    stat.mean(),
                    stat.min,
                    stat.max
                ]));
            } else {
                series.push(stat.row(key));
            }
        }
        let until = (w.origin.div_euclid(w.width) * w.width
            + (first_slot as i64 + i as i64 + 1) * w.width)
            .min(w.end);
        let mut tick = json!({"type":"tick","seconds":(until-w.origin) as f64/SECOND as f64,
            "users":active,"requests":http,"errors":failures,"finished":i+1==n});
        tick["sentBytes"] = bytes[i].0.into();
        tick["receivedBytes"] = bytes[i].1.into();
        tick["errorTypes"] = json!(error_types[i]);
        tick["resources"] = json!(resources[i]);
        tick["rows"] = Value::Array(series);
        ticks.push(tick);
    }
    Ok(Chart {
        observed,
        ticks,
        labels,
        http,
        failures,
        messages,
    })
}

pub(super) fn chart_window(root: &Path, id: &str, range: [f64; 2], width: f64) -> Result<Value> {
    let _view = super::edit::read_publication(root)?;
    super::check_bundle(root, id)?;
    let db = super::stores::sealed(root, id)?;
    let metadata = metadata(root, id)?;
    let mut w = Window::open(&db, id, &metadata, 1)?;
    let (start, end) = w.range(range)?;
    if end <= start || !width.is_finite() || width <= 0. {
        return Err("Invalid chart range or interval".into());
    }
    let mut step = (width * SECOND as f64).round() as i64;
    if step < SECOND
        && (metadata["rawCleared"] == true
            || !Embedded::has_request_blocks(&super::archive::bundle_dir(root, id))?)
    {
        step = SECOND;
    }
    if step > w.end.saturating_sub(w.origin).max(SECOND) {
        step = w.end.saturating_sub(w.origin).max(SECOND);
    }
    if step <= 0 || (end - start) / step > 4100 {
        return Err("Too many chart intervals".into());
    }
    w.width = step;
    // Keep the entire edge buckets for aggregates, whose samples cannot be split.
    let from = if step >= SECOND {
        (start.div_euclid(step) * step).max(w.origin)
    } else {
        start.max(w.origin)
    };
    w.end = if step >= SECOND {
        ((end - 1).div_euclid(step) * step)
            .saturating_add(step)
            .min(w.end)
    } else {
        end
    };
    let keys = custom_keys(&db, id, &metadata)?;
    let chart = chart_ticks(&db, id, &w, from, &keys, 1, false)?;
    let observed = chart
        .observed
        .into_iter()
        .map(|((kind, name), points)| {
            let points: Vec<_> = points
                .into_iter()
                .map(|(at, (sum, n))| {
                    [
                        (at - w.origin).max(0) as f64 / SECOND as f64,
                        sum / n as f64,
                    ]
                })
                .collect();
            (kind, name, points)
        })
        .collect::<Vec<_>>();
    Ok(
        json!({"observed":observed,"ticks":chart.ticks,"start":(from-w.origin) as f64/SECOND as f64,"width":step as f64/SECOND as f64}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recurring_series_resume_out_of_order_buckets_and_preserve_collisions() {
        let custom = BTreeSet::from([("same", Some("custom"))]);
        let mut recent = RecentSeries::new(true);
        let mut buckets = [BTreeMap::new(), BTreeMap::new()];
        for (index, ms) in [(0, Some(12.)), (1, None), (0, Some(4.))] {
            let (kind, stats) = recent
                .lookup(&mut buckets, index, "same", Some("custom"), &custom)
                .unwrap();
            assert_eq!(kind, "custom");
            stats.add(1, i64::from(ms.is_none()), ms, ms, ms);
        }
        // Different parents share the sampler hash but have independent slots.
        for parent in ["a", "b", "c"] {
            let (kind, stats) = recent
                .lookup(&mut buckets, 0, "same", Some(parent), &custom)
                .unwrap();
            assert_eq!(kind, "request");
            stats.add(1, 0, None, None, None);
        }
        assert!(
            recent
                .lookup(&mut buckets, 0, "same", None, &custom)
                .is_none()
        );
        let request = ("request", "same".to_owned(), None);
        buckets[0]
            .entry(request.clone())
            .or_default()
            .add(1, 0, Some(7.), Some(7.), Some(7.));
        recent.flush(&mut buckets);
        let key = ("custom", "same".to_owned(), Some("custom".to_owned()));
        let stats = &buckets[0][&key];
        assert_eq!(
            (stats.count, stats.mean(), stats.min, stats.max),
            (2, Some(8.), Some(4.), Some(12.))
        );
        assert_eq!(buckets[0][&request].mean(), Some(7.));
        assert_eq!(buckets[1][&key].errors, 1);
        assert_eq!(buckets[1][&key].mean(), None);
    }

    #[test]
    fn one_off_series_disable_the_cache_without_losing_samples() {
        let mut recent = RecentSeries::new(true);
        let mut buckets = vec![BTreeMap::new()];
        let custom = BTreeSet::new();
        let long = "x".repeat(257);
        assert!(
            recent
                .lookup(&mut buckets, 0, &long, None, &custom)
                .is_none()
        );
        for i in 0..4096 {
            let name = i.to_string();
            let stats = match recent.lookup(&mut buckets, 0, &name, None, &custom) {
                Some(("request", stats)) => stats,
                Some(_) => panic!("unexpected custom label"),
                None => buckets[0].entry(("request", name, None)).or_default(),
            };
            stats.add(1, 0, None, None, None);
        }
        assert!(recent.entries.is_empty());
        assert_eq!(buckets[0].len(), 4096);
        assert!(buckets[0].values().all(|s| s.count == 1));
    }

    #[test]
    fn resource_graphs_include_legacy_and_current_breaktest_samples_only() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Embedded::open(tmp.path(), "a".repeat(48), false).unwrap();
        let token = "b".repeat(48);
        let run = db
            .admin(
                "/runs/create",
                &json!({
                    "run_id":"test", "source_tokens":[token], "origin_us":0,
                }),
            )
            .unwrap();
        let sample = |runtime: &str, name: &str, value: f64| {
            vec![
                Some(1000_i64.to_be_bytes().to_vec()),
                Some(b"test".to_vec()),
                None,
                None,
                Some(runtime.as_bytes().to_vec()),
                Some(name.as_bytes().to_vec()),
                Some(value.to_be_bytes().to_vec()),
                None,
                Some(b"Push".to_vec()),
            ]
        };
        let metrics = vec![
            sample("breaktest-rs", "generator_cpu_percent", 32.5),
            sample("breaktest", "generator_rss_bytes", 4096.0),
            sample("other", "controller_cpu_percent", 99.0),
            sample("breaktest", "incoming_messages", 3.0),
            sample("breaktest", "incoming_messages", 7.0),
        ];
        db.ingest_typed(
            "/runs/test/ingest/batch",
            &std::collections::HashMap::from([
                ("authorization".into(), format!("Bearer {token}")),
                (
                    "x-incarnation".into(),
                    run["incarnation"].as_str().unwrap().into(),
                ),
                ("x-sequence".into(), "1".into()),
                ("x-watermark-us".into(), SECOND.to_string()),
            ]),
            &bt_writer_db::TypedBatch {
                tables: vec![("runtime_metrics".into(), metrics)],
                ..Default::default()
            },
        )
        .unwrap();
        let window = Window {
            imported_metrics: false,
            include_failed: false,
            origin: 0,
            end: SECOND,
            width: SECOND,
            generator_cpus: BTreeMap::new(),
        };
        let chart = chart_ticks(&db, "test", &window, 0, &BTreeSet::new(), 0, false).unwrap();
        assert_eq!(chart.messages["Push"], 10);
        assert_eq!(chart.http, 0);
        assert_eq!(chart.ticks[0]["rows"][0]["kind"], "message");
        assert_eq!(chart.ticks[0]["rows"][0]["count"], 10);
        assert_eq!(
            chart.ticks[0]["resources"],
            json!({
                "generator_cpu_percent":32.5, "generator_rss_bytes":4096.0
            })
        );
    }

    #[test]
    fn errors_of_a_type_are_found_by_the_codes_and_messages_the_chart_counts_them_by() {
        let pairs = [
            (json!("500"), json!("Internal Server Error")),
            (json!("500"), json!("upstream failed")),
            (json!("error"), json!("operation timed out")),
            (json!("error"), json!("connection refused")),
            (json!("error"), json!("net::ERR_TIMED_OUT")),
            (
                json!("Read timeout"),
                json!("no complete response within 60.00 s"),
            ),
            // A failed browser transaction: no code, its message whole.
            (
                Value::Null,
                json!("locator.click: Timeout 30000ms exceeded.\nCall log:\n  - waiting"),
            ),
        ];
        let types = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        // Every message of the code is an HTTP 500: the code alone.
        assert_eq!(
            type_filters(pairs.clone(), &types(&["HTTP 500"])),
            [json!({"response_code":["500"]})]
        );
        // A code with messages of other types too: the code and the wanted messages.
        assert_eq!(
            type_filters(pairs.clone(), &types(&["Timeout"])),
            [
                json!({"response_code":["error"],"response_message":["operation timed out","net::ERR_TIMED_OUT"]}),
                json!({"response_code":[null]}),
            ]
        );
        assert_eq!(
            type_filters(pairs.clone(), &types(&["Read timeout", "Transport error"])),
            [
                json!({"response_code":["Read timeout"]}),
                json!({"response_code":["error"],"response_message":["connection refused"]}),
            ]
        );
        assert!(type_filters(pairs, &types(&["DNS"])).is_empty());
    }

    /// A scan of the given samples, as (completion time, response time) with errors where
    /// `failed` says, visited out of order.
    fn visiting(
        samples: &[(i64, Option<i64>)],
        failed: impl Fn(i64) -> bool,
    ) -> impl Fn(&mut dyn FnMut(i64, bool, Option<i64>)) -> Result<()> {
        move |visit| {
            for &(at, ms) in samples.iter().rev() {
                visit(at, !failed(at), ms);
            }
            Ok(())
        }
    }

    #[test]
    fn a_series_has_all_its_samples_by_completion_time() {
        // One sample every 100 ms over a minute, every tenth without a response time.
        let samples: Vec<(i64, Option<i64>)> = (0..600)
            .map(|n| (n * SECOND / 10, (n % 10 != 9).then_some(n)))
            .collect();
        let scatter =
            series_points(0, 60 * SECOND, 1000, visiting(&samples, |at| at % 3 == 0)).unwrap();
        assert_eq!(scatter.total, 540);
        let expected: Vec<_> = (0..600).filter(|n| n % 10 != 9).collect();
        let durations: Vec<_> = scatter
            .points
            .iter()
            .map(|p| p.duration_us / 1000)
            .collect();
        assert_eq!(durations, expected);
        assert_eq!(scatter.points[3].at_ms, 300 + PG_EPOCH_MS);
        assert!(
            scatter
                .points
                .iter()
                .all(|p| p.ok == ((p.at_ms - PG_EPOCH_MS) * 1000 % 3 != 0))
        );
    }

    #[test]
    fn a_large_series_is_spread_over_the_whole_period_with_its_errors_and_slowest_samples() {
        // 100,000 samples over 100 seconds for a limit of 16,000: a slow one in every second,
        // and 51 errors in its first half.
        let samples: Vec<(i64, Option<i64>)> = (0..100_000)
            .map(|n| {
                (
                    n * 1000,
                    Some(if n % 1000 == 500 { 900 } else { 1 + n % 3 }),
                )
            })
            .collect();
        let failed = |at: i64| at / 1000 % 997 == 0 && at < 50_000 * 1000;
        let mut scans = 0;
        let scan = visiting(&samples, failed);
        let scatter = series_points(0, 100 * SECOND, 16_000, |visit| {
            scans += 1;
            scan(visit)
        })
        .unwrap();
        assert_eq!(scatter.total, 100_000);
        assert_eq!(
            scans, 2,
            "a series over the limit is read again for the subset"
        );
        let points = &scatter.points;
        assert!(
            points.len() <= 16_000 && points.len() > 12_000,
            "{}",
            points.len()
        );
        // Each input has a unique millisecond. No first-pass sample may be kept twice.
        assert!(points.windows(2).all(|w| w[0].at_ms < w[1].at_ms));
        // Spread over the whole period, not its start.
        let seconds = |p: &ScatterPoint| (p.at_ms - PG_EPOCH_MS) / 1000;
        assert_eq!(seconds(&points[0]), 0);
        assert_eq!(seconds(points.last().unwrap()), 99);
        let per_second = points.iter().filter(|p| seconds(p) == 70).count();
        assert!((120..=200).contains(&per_second), "{per_second}");
        // Every error and every slow sample is kept.
        assert_eq!(points.iter().filter(|p| !p.ok).count(), 51);
        assert_eq!(
            points.iter().filter(|p| p.duration_us == 900_000).count(),
            100
        );
        // A series at the limit is read once and sent whole.
        let few = series_points(0, 100 * SECOND, 100_000, visiting(&samples, failed)).unwrap();
        assert_eq!((few.points.len(), few.total), (100_000, 100_000));
    }

    fn ten_minute_run() -> (tempfile::TempDir, crate::Run, std::time::SystemTime) {
        use std::time::{Duration, SystemTime};
        let tmp = tempfile::tempdir().unwrap();
        let mut config = bt_writer_db::Config {
            url: String::new(),
            local: None,
            run_id: String::new(),
            token: String::new(),
            location: "test".into(),
            node_name: "test".into(),
            error_details: false,
            response_bodies: false,
            queue_bytes: bt_writer_db::DEFAULT_QUEUE_BYTES,
        };
        let run =
            super::super::Run::start(tmp.path().into(), "load", "Run", "", &mut config).unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let writer = bt_writer_db::Writer::start(config.clone(), 1, stop).unwrap();
        let mut rows = bt_writer_db::Rows::new(&config);
        let start = SystemTime::now();
        // A custom sample may carry an explicit status or the default CUSTOM code.
        for (code, ms) in [("200", 10), ("CUSTOM", 20)] {
            rows.custom_metric(
                &bt_writer_db::RequestRow {
                    end: start + Duration::from_millis(ms),
                    transaction: Some("Call"),
                    name: "Timing",
                    ok: true,
                    sent: 0,
                    received: 0,
                    code,
                    connect: None,
                    latency: Duration::ZERO,
                    elapsed: Duration::from_millis(ms),
                },
                None,
            );
        }
        // 1,000 requests and transactions over ten minutes, every hundredth failing.
        for n in 0..1000u64 {
            let end = start + Duration::from_millis(600 * n);
            let elapsed = Duration::from_millis(1 + n % 7);
            rows.request(
                &bt_writer_db::RequestRow {
                    end,
                    transaction: Some("Call"),
                    name: "Invite",
                    ok: n % 100 != 0,
                    sent: 1,
                    received: 2,
                    code: "200",
                    connect: None,
                    latency: elapsed,
                    elapsed,
                },
                None,
            );
            rows.transaction(end, "Call", n % 100 != 0, 1, 2, elapsed * 2);
        }
        let message = bt_writer_db::Message::Rows {
            worker: 0,
            chunk: rows.take(),
            last: true,
        };
        writer.sender().send(message).unwrap();
        writer.finish().unwrap();
        (tmp, run, start)
    }

    fn seal(run: crate::Run) {
        let outcome = crate::Outcome {
            fields: vec![],
            delivered: Ok(()),
            failed: false,
            thresholds_failed: false,
        };
        run.finish(&Ok(outcome), false).unwrap();
    }

    #[test]
    fn raw_chart_preserves_custom_series_bytes_and_failures() {
        let (tmp, run, start) = ten_minute_run();
        let id = run.id().to_owned();
        seal(run);
        let db = crate::stores::sealed(tmp.path(), &id).unwrap();
        let origin = bt_writer_db::pg_micros(start);
        let window = Window {
            imported_metrics: false,
            include_failed: true,
            generator_cpus: BTreeMap::new(),
            origin,
            end: origin + 600 * SECOND,
            width: 15 * SECOND,
        };
        let custom = BTreeSet::from([("Timing".to_string(), Some("Call".to_string()))]);
        let chart = chart_ticks(&db, &id, &window, origin, &custom, 2, false).unwrap();
        assert_eq!((chart.http, chart.failures), (1000, 10));
        for (field, expected) in [("sentBytes", 1000), ("receivedBytes", 2000)] {
            assert_eq!(
                chart
                    .ticks
                    .iter()
                    .map(|t| t[field].as_i64().unwrap())
                    .sum::<i64>(),
                expected
            );
        }
        let custom_rows: Vec<_> = chart
            .ticks
            .iter()
            .flat_map(|t| t["rows"].as_array().unwrap())
            .filter(|row| row["kind"] == "custom")
            .collect();
        assert!(
            custom_rows
                .iter()
                .all(|r| r["name"] == "Timing" && r["parent"] == "Call")
        );
        assert_eq!(
            custom_rows
                .iter()
                .map(|r| r["count"].as_i64().unwrap())
                .sum::<i64>(),
            2
        );
    }

    #[test]
    fn wide_chart_buckets_match_request_seconds_across_partial_reads() {
        let (tmp, run, start) = ten_minute_run();
        let id = run.id().to_owned();
        seal(run);
        let db = crate::stores::sealed(tmp.path(), &id).unwrap();
        let origin = bt_writer_db::pg_micros(start);
        let window = Window {
            imported_metrics: false,
            include_failed: false,
            generator_cpus: BTreeMap::new(),
            origin,
            end: origin + 600 * SECOND,
            width: 15 * SECOND,
        };
        let custom = BTreeSet::from([("Timing".to_string(), Some("Call".to_string()))]);
        let chart =
            |series| chart_ticks(&db, &id, &window, origin, &custom, series, false).unwrap();
        // Force 64-second reads that split 15-second buckets. Compare every
        // tick with the typed one-second visitor used for smaller batches.
        let wide = chart(256);
        let seconds = chart(4096);
        assert_eq!(wide.ticks, seconds.ticks);
        assert_eq!((wide.http, wide.failures), (1000, 10));
        let mut rows = 0;
        visit_request_buckets(
            &db,
            &id,
            origin / SECOND * SECOND,
            window.end,
            256,
            window.width,
            |time, _, _, _| {
                assert_eq!(time % window.width, 0);
                rows += 1;
            },
        )
        .unwrap();
        assert!(rows > 0 && rows < 60, "expected grouped rows, got {rows}");
    }

    #[test]
    fn a_saved_run_has_every_sample_of_a_request_and_a_transaction_over_the_whole_run() {
        use std::time::{Duration, SystemTime};
        let (tmp, run, start) = ten_minute_run();
        let id = run.id().to_owned();
        // Studio queries the live writer before sealing. Only the beginning of
        // this synthetic ten-minute series has reached wall-clock time.
        let live_points = |kind: &str, name: &str| {
            let (send, receive) = std::sync::mpsc::channel();
            let selection = run.scatter_history(move |_, points| {
                let _ = send.send(points);
            });
            selection
                .send(Some((kind.into(), name.into(), Some("Call".into()))))
                .unwrap();
            drop(selection);
            receive
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap()
        };
        let timing = live_points("custom", "Timing");
        assert_eq!(timing.len(), 2);
        assert_eq!(live_points("request", "Timing"), timing);
        let live = live_points("request", "Invite");
        assert!(!live.is_empty());
        seal(run);
        let read = |kind: &str, name: &str, parent: Option<&str>| {
            let series = (kind.into(), name.into(), parent.map(Into::into));
            super::super::scatter(tmp.path(), &id, &series, None).unwrap()
        };
        for kind in ["custom", "request"] {
            assert_eq!(read(kind, "Timing", Some("Call")).points, timing);
        }
        let started = start
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        for (scatter, factor) in [
            (read("request", "Invite", Some("Call")), 1),
            (read("transaction", "Call", None), 2),
        ] {
            assert_eq!((scatter.points.len(), scatter.total), (1000, 1000));
            if factor == 1 {
                assert!(scatter.points.starts_with(&live));
            }
            assert!(scatter.points.windows(2).all(|w| w[0].at_ms <= w[1].at_ms));
            assert!((scatter.points[999].at_ms - started - 599_400).abs() <= 1);
            assert_eq!(scatter.points.iter().filter(|p| !p.ok).count(), 10);
            assert_eq!(scatter.points[5].duration_us, 6000 * factor);
        }
        assert_eq!(read("transaction", "Other", None).total, 0);
        assert_eq!(read("request", "Invite", None).total, 0);
    }

    #[test]
    fn samples_travel_as_columns_of_offsets_milliseconds_and_outcomes() {
        let point = |at_ms, duration_us, ok| ScatterPoint {
            at_ms,
            duration_us,
            ok,
        };
        let scatter = Scatter {
            points: vec![
                point(1_700_000_000_000, 4000, true),
                point(1_700_000_000_250, 1_000, false),
            ],
            total: 7,
        };
        let bytes = scatter.to_bytes();
        assert_eq!(bytes.len(), 24 + 2 * 9);
        assert_eq!(&bytes[..8], &[2, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            f64::from_le_bytes(bytes[8..16].try_into().unwrap()),
            1_700_000_000_000.0
        );
        assert_eq!(f64::from_le_bytes(bytes[16..24].try_into().unwrap()), 7.0);
        assert_eq!(&bytes[24..32], &[0, 0, 0, 0, 250, 0, 0, 0]);
        assert_eq!(&bytes[32..40], &[4, 0, 0, 0, 1, 0, 0, 0]);
        assert_eq!(&bytes[40..], &[1, 0]);
    }

    #[test]
    fn an_error_row_has_the_type_the_chart_counts_it_as() {
        let row = |code: Value, ms: Value, message: &str, assertions: &str| {
            let mut r = vec![Value::Null; 16];
            r[0] = json!(1_000_000);
            r[6] = code;
            r[7] = ms;
            r[10] = json!(assertions);
            r[11] = json!(message);
            Value::Array(r)
        };
        // A failed browser transaction: of its whole message, as the chart's groups have it.
        let step = error_row(&row(
            Value::Null,
            Value::Null,
            "page.goto: net::ERR_NAME_NOT_RESOLVED\nCall log:\n  - navigating, waiting until load",
            "",
        ));
        assert_eq!(step["kind"], "transaction");
        assert_eq!(
            step["errorType"],
            stored_error_type(
                "",
                "page.goto: net::ERR_NAME_NOT_RESOLVED\nCall log:\n  - navigating, waiting until load"
            )
        );
        // A failed request of the browser: its Chromium code.
        let browser = error_row(&row(
            json!("error"),
            json!(3),
            "net::ERR_FAILED · CORS: no Access-Control-Allow-Origin",
            "",
        ));
        assert_eq!(browser["errorType"], "CORS");
        // A failed check shows its assertion as the reason, typed by its (empty) message.
        let check = error_row(&row(json!("200"), json!(3), "", "Text not found"));
        assert_eq!(check["error"], "Text not found");
        assert_eq!(check["errorType"], stored_error_type("200", ""));
    }
}

//! Saved load runs: the runs `bt run` (or Studio's Run tab) saved in the project's `results/`,
//! read from disk through `bt-results` for the chat. Every answer is bounded (about 24 KB) and
//! leads with what matters; times are seconds from the run start, response times milliseconds.
//! A run that is still going is not readable here (its data is not sealed): Studio shows it,
//! and `studio_view` reads it there.
use crate::report::{REPORT_BYTES, level};
use bt_results::{RunRecord, RunStatus};
use serde_json::{Map, Value, json};
use std::path::Path;

type Result<T> = std::result::Result<T, String>;

/// How many runs results_list gives by default, and at most.
const LIST: u64 = 30;
const LIST_MAX: u64 = 200;
/// Rows of final statistics kept per kind; the rest are counted.
const TRANSACTIONS: usize = 60;
const REQUESTS: usize = 100;
/// Intervals of result_chart, at most.
const INTERVALS: f64 = 60.;
/// The store's epoch for its microsecond times (2000-01-01).
const PG_EPOCH_MS: i64 = 946_684_800_000;

/// Answers one of the saved-run tools for the results directory `root`.
pub fn call(name: &str, root: &Path, args: &Value) -> Result<Value> {
    match name {
        "results_list" => list(root, args),
        "result_show" => show(root, args),
        "result_chart" => chart(root, args),
        "result_errors" => errors(root, args),
        "result_log" => log(root, args),
        "result_screenshot" => {
            let at = args["atUs"]
                .as_i64()
                .filter(|at| *at < i64::MAX)
                .ok_or("Invalid screenshot time")?;
            let hash = args["hash"].as_str().ok_or("Missing screenshot hash")?;
            let shot = bt_results::screenshot(root, id(args)?, hash, at)
                .map_err(err)?
                .ok_or("This saved screenshot is no longer available")?;
            crate::screenshot_image(shot)
        }
        "result_summary" => {
            let id = id(args)?;
            let text = bt_results::summary_markdown(root, id).map_err(err)?;
            let from = args["from"].as_u64().unwrap_or(0) as usize;
            if !text.is_char_boundary(from) {
                return Err("Invalid summary offset".into());
            }
            let end = text.floor_char_boundary((from + 20_000).min(text.len()));
            let next = (end < text.len()).then_some(end);
            Ok(json!({"id": id, "markdown": &text[from..end], "next": next}))
        }
        "result_summary_append" => {
            let id = id(args)?;
            let markdown = args["markdown"].as_str().ok_or("Missing markdown")?;
            bt_results::edit(
                root,
                bt_results::Edit::AppendSummary {
                    id: id.into(),
                    markdown: markdown.into(),
                },
            )
            .map_err(err)?;
            Ok(json!({"id":id, "appended":true}))
        }
        "result_notes" => notes(root, args),
        _ => Err(format!("Unknown tool: {name}")),
    }
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Cuts `text` to at most `max` bytes, saying how long it was.
fn cut(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… ({} bytes)", &text[..end], text.len())
}

/// A time or rate as it reads: two decimals below 10, one below 1000, whole numbers above.
fn round(value: f64) -> Value {
    if !value.is_finite() {
        return Value::Null;
    }
    let scale = match value.abs() {
        v if v < 10. => 100.,
        v if v < 1000. => 10.,
        _ => 1.,
    };
    json!((value * scale).round() / scale)
}

fn rounded(value: Option<f64>) -> Value {
    value.map_or(Value::Null, round)
}

/// UTC ISO 8601 of milliseconds since 1970, like `2026-12-04T10:11:12Z`.
pub fn iso(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    let rest = ms.rem_euclid(86_400_000);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3_600_000,
        rest / 60_000 % 60,
        rest / 1000 % 60,
    )
}

/// Milliseconds since 1970 of a UTC ISO 8601 time as notes store it
/// (`2026-12-04T10:11:12.345Z`); none for another form.
fn parse_iso(text: &str) -> Option<i64> {
    let text = text.strip_suffix('Z')?;
    let (date, time) = text.split_once('T')?;
    let mut date = date.split('-').map(|p| p.parse::<i64>().ok());
    let (year, month, day) = (date.next()??, date.next()??, date.next()??);
    let (clock, fraction) = time.split_once('.').unwrap_or((time, "0"));
    let mut clock = clock.split(':').map(|p| p.parse::<i64>().ok());
    let (hour, minute, second) = (clock.next()??, clock.next()??, clock.next()??);
    let millis = format!("{:0<3}", fraction.get(..3).unwrap_or(fraction))
        .parse::<i64>()
        .ok()?;
    // Days since 1970 of a civil date (the inverse of `iso`).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + hour) * 60 + minute) * 60_000 + second * 1000 + millis)
}

fn size(value: &Value) -> usize {
    value.to_string().len()
}

/// Keeps `out` within the answer's budget: drops the last items of its largest list among
/// `lists` (the least important come last) until it fits, counting them in `omitted`.
fn fit(out: &mut Value, lists: &[&str]) {
    while size(out) > REPORT_BYTES {
        let Some(key) = lists
            .iter()
            .filter(|k| out[**k].as_array().is_some_and(|a| !a.is_empty()))
            .max_by_key(|k| size(&out[**k]))
        else {
            return;
        };
        out[*key].as_array_mut().unwrap().pop();
        let count = out["omitted"][*key].as_u64().unwrap_or(0) + 1;
        out["omitted"][*key] = json!(count);
    }
}

/// Where a run's times count from, in milliseconds since 1970: the start of its kept samples
/// (a trimmed run starts later), else when it started.
fn origin_ms(run: &RunRecord) -> Option<i64> {
    run.get("trimOriginUs")
        .and_then(Value::as_i64)
        .map(|us| us / 1000 + PG_EPOCH_MS)
        .or_else(|| run.started_ms())
}

/// How long a run took, in seconds, as far as its record says.
fn length(run: &RunRecord) -> Option<f64> {
    run.seconds()
        .or_else(|| Some((run.ended_ms()? - run.started_ms()?) as f64 / 1000.).filter(|s| *s > 0.))
}

/// The saved timeline includes browser startup before the measured workload. The
/// catalog's wall-clock timestamps are in milliseconds, while error rows carry microseconds.
fn timeline_seconds(run: &RunRecord) -> Option<f64> {
    let measured = length(run);
    if run.get("trimOriginUs").is_some_and(Value::is_number) {
        return measured;
    }
    let last = run.get("lastSampleMs").and_then(Value::as_i64);
    let elapsed = run
        .ended_ms()
        .max(last)
        .zip(run.started_ms())
        .and_then(|(end, start)| end.checked_sub(start))
        .filter(|ms| *ms >= 0)
        .map(|ms| (ms as f64 + 1.) / 1000.);
    measured.into_iter().chain(elapsed).reduce(f64::max)
}

fn aggregate(a: &bt_results::Aggregate) -> Value {
    json!({"count":a.count,"errors":a.errors,"avgMs":rounded(a.avg),"p95Ms":rounded(a.p95)})
}

/// One run's record as the list gives it: what it is, how it went, the totals.
fn summary(run: &RunRecord) -> Value {
    let mut out = Map::new();
    out.insert("id".into(), json!(run.id()));
    out.insert("name".into(), json!(run.name()));
    if let Some(test) = run.test() {
        out.insert("test".into(), json!(test));
    }
    out.insert("status".into(), json!(run.status().as_str()));
    if let Some(ms) = run.started_ms() {
        out.insert("started".into(), json!(iso(ms)));
    }
    if let Some(seconds) = run.seconds() {
        out.insert("seconds".into(), round(seconds));
    }
    if let Some(users) = run.max_users() {
        out.insert("maxVus".into(), json!(users));
    }
    if !run.description().is_empty() {
        out.insert("description".into(), json!(cut(run.description(), 200)));
    }
    if let Some(totals) = run.totals() {
        out.insert("requests".into(), aggregate(&totals.requests));
        if totals.transactions.count > 0 {
            out.insert("transactions".into(), aggregate(&totals.transactions));
        }
    }
    let failed: Vec<Value> = thresholds(run)
        .into_iter()
        .filter(|t| t["passed"] == false)
        .collect();
    if !failed.is_empty() {
        out.insert("failedThresholds".into(), json!(failed));
    }
    if let Some(seconds) = run.get("thresholdWarmupSeconds") {
        // Thresholds leave out this first part of the load. The statistics include it.
        out.insert("thresholdWarmupSeconds".into(), seconds.clone());
    }
    for key in ["scriptErrors", "droppedArrivals"] {
        if let Some(n) = run.get(key).and_then(Value::as_u64).filter(|n| *n > 0) {
            out.insert(key.into(), json!(n));
        }
    }
    for key in ["interrupted", "recovered", "rawCleared"] {
        if run.get(key) == Some(&json!(true)) {
            out.insert(key.into(), json!(true));
        }
    }
    if let Some(error) = run.error() {
        out.insert("error".into(), json!(cut(error, 400)));
    }
    if run.status() == RunStatus::Unfinalized {
        out.insert(
            "note".into(),
            json!("Still running (studio_view reads the live run), or its engine ended before sealing it"),
        );
    }
    Value::Object(out)
}

/// The run's thresholds and server limits with what was observed and whether each held.
fn thresholds(run: &RunRecord) -> Vec<Value> {
    ["thresholds", "serverLimits"]
        .into_iter()
        .filter_map(|field| run.get(field)?.as_array())
        .flatten()
        .map(|rule| {
            let mut rule = rule.clone();
            if let Some(fields) = rule.as_object_mut() {
                fields.retain(|_, v| !v.is_null());
                if let Some(observed) = fields.get("observed").and_then(Value::as_f64) {
                    fields.insert("observed".into(), round(observed));
                }
            }
            rule
        })
        .collect()
}

/// The saved run `id`, with an answer that helps when it is not one: the runs there are.
/// `sealed`: the run's data must be readable (not a run still going).
fn find(root: &Path, id: &str, sealed: bool) -> Result<RunRecord> {
    let runs = bt_results::list(root).map_err(err)?;
    let Some(run) = runs.iter().find(|r| r.id() == id) else {
        if runs.is_empty() {
            return Err(format!(
                "No saved load run {id:?}: this project has no saved load runs yet (results/ is empty)"
            ));
        }
        let some: Vec<String> = runs
            .iter()
            .take(5)
            .map(|r| format!("{} ({})", r.id(), r.name()))
            .collect();
        return Err(format!(
            "No saved load run {id:?}. The latest are: {}{}; results_list lists them",
            some.join(", "),
            if runs.len() > 5 { ", …" } else { "" }
        ));
    };
    if sealed && run.status() == RunStatus::Unfinalized {
        return Err(format!(
            "Saved load run {id} is still running (or its engine ended before sealing it), so its data cannot be read from results/ yet: call studio_view for the live run Studio shows"
        ));
    }
    Ok(run.clone())
}

fn id(args: &Value) -> Result<&str> {
    args["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| "Missing string argument: id (a saved run's id, from results_list)".into())
}

/// The time range `from`/`to` asks for, in seconds from the run start, and whether one was
/// asked: by default the whole run.
fn range(args: &Value, run: &RunRecord) -> Result<([f64; 2], bool)> {
    let from = args["from"].as_f64();
    let to = args["to"].as_f64();
    let end = timeline_seconds(run).unwrap_or(f64::MAX / 4.);
    let range = [from.unwrap_or(0.).max(0.), to.unwrap_or(end)];
    if !range[1].is_finite() || range[1] <= range[0] {
        return Err(format!(
            "`to` ({}) must be after `from` ({})",
            range[1], range[0]
        ));
    }
    Ok((range, from.is_some() || to.is_some()))
}

// ---- results_list -------------------------------------------------------------------------

fn list(root: &Path, args: &Value) -> Result<Value> {
    let runs = bt_results::list(root).map_err(err)?;
    let test = args["test"].as_str();
    let limit = args["limit"].as_u64().unwrap_or(LIST).clamp(1, LIST_MAX) as usize;
    let matching: Vec<&RunRecord> = runs
        .iter()
        .filter(|r| test.is_none_or(|t| r.test() == Some(t)))
        .collect();
    let mut out = json!({
        "runs": matching.iter().take(limit).map(|r| summary(r)).collect::<Vec<_>>(),
        "total": matching.len(),
    });
    if matching.is_empty() {
        out["note"] = json!(match test {
            Some(test) if !runs.is_empty() => format!("No saved load run of test {test:?}"),
            _ => "No saved load runs in this project's results/ yet".to_owned(),
        });
        return Ok(out);
    }
    fit(&mut out, &["runs"]);
    let shown = out["runs"].as_array().map_or(0, Vec::len);
    if shown < matching.len() {
        out["more"] = json!(matching.len() - shown);
    }
    out["note"] = json!(
        "Latest first. result_show {id} for one run's statistics, result_chart for it over time, result_errors, result_log, result_notes; studio_open {run} shows it to the user, {compare: [a, b]} two side by side."
    );
    Ok(out)
}

// ---- result_show --------------------------------------------------------------------------

const COLUMNS: [&str; 10] = [
    "name",
    "parent",
    "count",
    "errors",
    "avgMs",
    "p50Ms",
    "p95Ms",
    "p99Ms",
    "maxMs",
    "perSecond",
];

/// A statistics row as the table's columns.
fn row(r: &Value) -> Value {
    json!([
        r["name"],
        r["parent"],
        r["count"],
        r["errors"],
        rounded(r["avgMs"].as_f64()),
        rounded(r["p50Ms"].as_f64()),
        rounded(r["p95Ms"].as_f64()),
        rounded(r["p99Ms"].as_f64()),
        rounded(r["maxMs"].as_f64()),
        rounded(r["perSecond"].as_f64()),
    ])
}

/// At most `max` of `rows`, in their order: those with errors and the busiest first, then the
/// slowest (by p95); how many were left out.
fn keep(rows: Vec<Value>, max: usize) -> (Vec<Value>, usize) {
    if rows.len() <= max {
        return (rows, 0);
    }
    let number = |r: &Value, k: &str| r[k].as_f64().unwrap_or(0.);
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by(|a, b| {
        let (a, b) = (&rows[*a], &rows[*b]);
        (number(b, "errors") > 0.)
            .cmp(&(number(a, "errors") > 0.))
            .then(number(b, "count").total_cmp(&number(a, "count")))
    });
    let mut chosen: Vec<usize> = order[..max / 2].to_vec();
    let mut slowest: Vec<usize> = order[max / 2..].to_vec();
    slowest.sort_by(|a, b| number(&rows[*b], "p95Ms").total_cmp(&number(&rows[*a], "p95Ms")));
    chosen.extend(&slowest[..max - max / 2]);
    chosen.sort_unstable();
    let omitted = rows.len() - chosen.len();
    let mut rows: Vec<Option<Value>> = rows.into_iter().map(Some).collect();
    (
        chosen.into_iter().filter_map(|i| rows[i].take()).collect(),
        omitted,
    )
}

fn show(root: &Path, args: &Value) -> Result<Value> {
    let id = id(args)?;
    let run = find(root, id, true)?;
    let (window, zoomed) = range(args, &run)?;
    let mut head = summary(&run);
    let rules = thresholds(&run);
    if let Some(fields) = head.as_object_mut() {
        fields.remove("failedThresholds");
        fields.remove("note");
        if !rules.is_empty() {
            fields.insert(
                "thresholds".into(),
                json!(rules.iter().take(30).collect::<Vec<_>>()),
            );
        }
    }
    let seconds = length(&run).unwrap_or(0.);
    let (transactions, requests): (Vec<Value>, Vec<Value>) = if zoomed {
        let rows = bt_results::window_statistics(root, id, window).map_err(err)?;
        rows.0.into_iter().partition(|r| r["kind"] == "transaction")
    } else {
        let statistics = bt_results::statistics(root, id).map_err(err)?;
        let rows = |list: Vec<bt_results::SeriesStatistics>| -> Vec<Value> {
            list.into_iter()
                .map(|s| {
                    json!({"name":s.name,"parent":s.parent,"count":s.count,"errors":s.errors,
                        "avgMs":s.avg,"p50Ms":s.p50,"p95Ms":s.p95,"p99Ms":s.p99,"maxMs":s.max,
                        "perSecond":(seconds > 0.).then_some(s.count as f64 / seconds)})
                })
                .collect()
        };
        (rows(statistics.transactions), rows(statistics.requests))
    };
    // A custom sample is listed with the requests, marked by its kind.
    let requests: Vec<Value> = requests
        .into_iter()
        .map(|mut r| {
            if r["kind"] == "custom" {
                r["name"] = json!(format!("{} (custom)", r["name"].as_str().unwrap_or("")));
            }
            r
        })
        .collect();
    let (transactions, tx_omitted) = keep(transactions, TRANSACTIONS);
    let (requests, rq_omitted) = keep(requests, REQUESTS);
    let mut out = json!({
        "run": head,
        "columns": COLUMNS,
        "transactions": transactions.iter().map(row).collect::<Vec<_>>(),
        "requests": requests.iter().map(row).collect::<Vec<_>>(),
    });
    if zoomed {
        let to = timeline_seconds(&run).map_or(window[1], |end| window[1].min(end));
        out["window"] = json!({"from":round(window[0]),"to":round(to)});
    }
    if tx_omitted > 0 {
        out["omitted"]["transactions"] = json!(tx_omitted);
    }
    if rq_omitted > 0 {
        out["omitted"]["requests"] = json!(rq_omitted);
    }
    fit(&mut out, &["requests", "transactions"]);
    out["note"] = json!(if zoomed {
        "Statistics of the samples in the window (seconds from the run start). Rows: transactions, then requests (parent: their transaction); kept rows are those with errors, the busiest and the slowest."
    } else {
        "Final statistics of the whole run; pass from/to (seconds from the run start) for a window, result_chart to find one. Kept rows are those with errors, the busiest and the slowest."
    });
    Ok(out)
}

// ---- result_chart -------------------------------------------------------------------------

/// An interval width that reads well, at least `seconds`.
fn nice(seconds: f64) -> f64 {
    const STEPS: [f64; 14] = [
        1., 2., 5., 10., 15., 30., 60., 120., 300., 600., 900., 1800., 3600., 7200.,
    ];
    STEPS
        .into_iter()
        .find(|s| *s >= seconds)
        .unwrap_or_else(|| (seconds / 3600.).ceil() * 3600.)
}

/// Sums the rows of one interval that `keep` selects: count, errors, mean and max time.
fn sum(rows: &[Value], keep: impl Fn(&Value) -> bool) -> (f64, f64, Option<f64>, Option<f64>) {
    let (mut count, mut errors, mut weighted, mut timed) = (0., 0., 0., 0.);
    let mut max: Option<f64> = None;
    for r in rows.iter().filter(|r| keep(r)) {
        let n = r["count"].as_f64().unwrap_or(0.);
        count += n;
        errors += r["errors"].as_f64().unwrap_or(0.);
        if let Some(avg) = r["avgMs"].as_f64() {
            weighted += avg * n;
            timed += n;
        }
        if let Some(m) = r["maxMs"].as_f64() {
            max = Some(max.map_or(m, |x| x.max(m)));
        }
    }
    (count, errors, (timed > 0.).then_some(weighted / timed), max)
}

/// Whether a chart row is of the series `name` (`name`, or `transaction / name`).
fn of_series(row: &Value, name: &str) -> bool {
    let own = row["name"].as_str().unwrap_or("");
    own == name
        || row["parent"]
            .as_str()
            .is_some_and(|p| format!("{p} / {own}") == name)
}

/// The chart of a range, in intervals of `width` seconds.
fn ticks(root: &Path, id: &str, window: [f64; 2], width: f64) -> Result<(f64, f64, Vec<Value>)> {
    let chart = bt_results::chart_window(root, id, window, width).map_err(err)?;
    let start = chart.0["start"].as_f64().unwrap_or(window[0]);
    let width = chart.0["width"].as_f64().unwrap_or(width);
    let ticks = chart.0["ticks"].as_array().cloned().unwrap_or_default();
    Ok((start, width, ticks))
}

fn chart(root: &Path, args: &Value) -> Result<Value> {
    let id = id(args)?;
    let run = find(root, id, true)?;
    let (window, zoomed) = range(args, &run)?;
    let span = window[1].min(timeline_seconds(&run).unwrap_or(window[1])) - window[0];
    let width = nice((span.max(1.) / INTERVALS).ceil());
    let (start, width, ticks) = ticks(root, id, window, width)?;
    let series = args["series"].as_str();
    let mut columns = vec![
        "fromSeconds",
        "users",
        "requestsPerSecond",
        "errorsPerSecond",
        "avgMs",
        "maxMs",
        "transactionsPerSecond",
        "transactionAvgMs",
    ];
    if series.is_some() {
        columns.extend(["seriesCount", "seriesErrors", "seriesAvgMs", "seriesMaxMs"]);
    }
    columns.push("errorTypes");
    let mut rows = Vec::new();
    let mut found = series.is_none();
    // A stream's incoming messages can have the name of its request: that name means the request.
    let mut timed = false;
    if let Some(name) = series {
        for row in ticks.iter().filter_map(|t| t["rows"].as_array()).flatten() {
            if of_series(row, name) {
                found = true;
                if row["kind"] != "message" {
                    timed = true;
                    break;
                }
            }
        }
        // Only a window containing messages alone is ambiguous. A connect
        // outside that window still takes precedence over same-named pushes.
        if zoomed && found && !timed {
            let stats = bt_results::statistics(root, id).map_err(err)?;
            timed = stats.requests.iter().chain(&stats.transactions).any(|s| {
                s.name == name
                    || s.parent
                        .as_ref()
                        .is_some_and(|p| format!("{p} / {}", s.name) == name)
            });
        }
    }
    let mut previous = start;
    for tick in &ticks {
        let end = tick["seconds"].as_f64().unwrap_or(previous + width);
        let seconds = (end - previous).max(0.001);
        let list = tick["rows"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let (requests, _, avg, max) = sum(list, |r| r["kind"] == "request");
        let (_, errors, ..) = sum(list, |r| r["kind"] != "transaction");
        let (transactions, _, tx_avg, _) = sum(list, |r| r["kind"] == "transaction");
        let mut cells = vec![
            round(previous),
            tick["users"].clone(),
            round(requests / seconds),
            round(errors / seconds),
            rounded(avg),
            rounded(max),
            round(transactions / seconds),
            rounded(tx_avg),
        ];
        if let Some(name) = series {
            let (count, errors, avg, max) = sum(list, |r| {
                of_series(r, name) && !(timed && r["kind"] == "message")
            });
            cells.extend([json!(count), json!(errors), rounded(avg), rounded(max)]);
        }
        let types: Vec<String> = tick["errorTypes"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, n)| n.as_i64().unwrap_or(0) > 0)
            .map(|(kind, n)| format!("{kind}: {n}"))
            .collect();
        cells.push(if types.is_empty() {
            Value::Null
        } else {
            json!(types.join(", "))
        });
        rows.push(Value::Array(cells));
        previous = end;
    }
    if !found {
        let mut names: Vec<String> = ticks
            .iter()
            .flat_map(|t| t["rows"].as_array().cloned().unwrap_or_default())
            .map(|r| match r["parent"].as_str() {
                Some(p) => format!("{p} / {}", r["name"].as_str().unwrap_or("")),
                None => r["name"].as_str().unwrap_or("").to_owned(),
            })
            .collect();
        names.sort();
        names.dedup();
        let more = names.len().saturating_sub(40);
        names.truncate(40);
        return Err(format!(
            "No series {:?} in this range of the run. Series: {}{}",
            series.unwrap_or(""),
            names.join(", "),
            if more > 0 {
                format!(" … and {more} more")
            } else {
                String::new()
            }
        ));
    }
    let mut out = json!({
        "run": {"id":run.id(),"name":run.name(),"test":run.test(),"seconds":rounded(length(&run))},
        "intervalSeconds": width,
        "columns": columns,
        "intervals": rows,
    });
    if let Some(name) = series {
        out["series"] = json!(name);
    }
    // The last intervals are the least useful to drop, but dropping any leaves a gap: the
    // budget is only reached by very long series names in errorTypes.
    fit(&mut out, &["intervals"]);
    out["note"] = json!(format!(
        "One row per {width} s interval from fromSeconds (seconds from the run start); times are averages and maxima in ms over the interval (percentiles per interval are not stored: result_show with from/to gives a window's p50/p95/p99). Zoom with from/to for finer intervals."
    ));
    Ok(out)
}

// ---- result_errors ------------------------------------------------------------------------

fn errors(root: &Path, args: &Value) -> Result<Value> {
    let id = id(args)?;
    let run = find(root, id, true)?;
    let (window, zoomed) = range(args, &run)?;
    let types: Vec<String> = args["types"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t.as_str().map(str::to_owned))
        .collect();
    let limit = args["limit"].as_u64().unwrap_or(10).clamp(1, 20) as usize;
    let origin = origin_ms(&run).unwrap_or(0);
    let at = |e: &Value| {
        e["endMs"]
            .as_i64()
            .map(|ms| round((ms - origin) as f64 / 1000.))
            .unwrap_or(Value::Null)
    };
    // Counts by type over the range, from the chart's own grouping, in fine intervals so the
    // range's edges count little outside it.
    let span = window[1].min(timeline_seconds(&run).unwrap_or(window[1])) - window[0];
    let (_, width, chart) = ticks(root, id, window, nice((span.max(1.) / 1000.).ceil()))?;
    let mut by_type = std::collections::BTreeMap::<String, i64>::new();
    for tick in &chart {
        for (kind, n) in tick["errorTypes"].as_object().into_iter().flatten() {
            *by_type.entry(kind.clone()).or_default() += n.as_i64().unwrap_or(0);
        }
    }
    let mut counts: Vec<(String, i64)> = by_type
        .into_iter()
        .filter(|(kind, n)| *n > 0 && (types.is_empty() || types.contains(kind)))
        .collect();
    counts.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let latest = bt_results::window_errors(root, id, window, &types).map_err(err)?;
    // The latest errors grouped by what failed and how: the same request failing the same way.
    let mut groups: Vec<(Value, i64, Value, Value)> = Vec::new();
    for e in &latest {
        let key = json!({
            "name": e["name"], "transaction": e["transaction"], "status": e["status"],
            "errorType": e["errorType"], "error": cut(e["error"].as_str().unwrap_or(""), 200),
        });
        match groups.iter_mut().find(|g| g.0 == key) {
            // Newest first: a later one of a group is older, so it moves the first seen.
            Some(group) => {
                group.1 += 1;
                group.3 = at(e);
            }
            None => groups.push((key, 1, at(e), at(e))),
        }
    }
    let detailed: Vec<Value> = latest
        .iter()
        .take(limit)
        .enumerate()
        .map(|(i, e)| {
            let mut one = json!({
                "seconds": at(e), "name": e["name"], "transaction": e["transaction"],
                "status": e["status"], "errorType": e["errorType"],
                "error": cut(e["error"].as_str().unwrap_or(""), 600),
                "url": cut(e["url"].as_str().unwrap_or(""), 300), "ms": e["ms"],
            });
            if e["screenshotHash"].is_string() {
                one["result_screenshot"] =
                    json!({"id":id,"hash":e["screenshotHash"],"atUs":e["atUs"]});
            }
            // The first few failed responses with an excerpt of their body.
            if i < 3
                && let Some(body) = e["responseBody"].as_str().filter(|b| !b.is_empty())
            {
                one["responseBody"] = json!(cut(body, 400));
            }
            if let Some(fields) = one.as_object_mut() {
                fields.retain(|_, v| !v.is_null() && *v != json!(""));
            }
            one
        })
        .collect();
    let mut out = json!({
        "run": {"id":run.id(),"name":run.name(),"test":run.test()},
        "byType": counts.iter().map(|(kind, n)| json!({"type":kind,"count":n})).collect::<Vec<_>>(),
        "latestGrouped": groups.into_iter().map(|(mut key, count, last, first)| {
            key["count"] = json!(count);
            key["lastSeconds"] = last;
            key["firstSeconds"] = first;
            if let Some(fields) = key.as_object_mut() {
                fields.retain(|_, v| !v.is_null() && *v != json!(""));
            }
            key
        }).collect::<Vec<_>>(),
        "latest": detailed,
    });
    if zoomed {
        out["window"] = json!({"from":round(window[0]),"to":round(window[1])});
    }
    fit(&mut out, &["latest", "latestGrouped", "byType"]);
    out["note"] = json!(format!(
        "byType counts every error in the range (in {width} s intervals); latestGrouped and latest hold only the store's latest 20 error details{}. Times are seconds from the run start. Narrow with from/to or types (byType's names).",
        if types.is_empty() {
            ""
        } else {
            " of these types"
        }
    ));
    Ok(out)
}

// ---- result_log ---------------------------------------------------------------------------

/// The level of a saved log line (`HH:MM:SS.mmm message`), as run_log decides it.
fn line_level(line: &str) -> &'static str {
    let message = match line.split_once(' ') {
        Some((time, rest)) if time.contains(':') && time.len() <= 12 => rest,
        _ => line,
    };
    level(&json!({"message": message}))
}

fn log(root: &Path, args: &Value) -> Result<Value> {
    let id = id(args)?;
    let run = find(root, id, false)?;
    let rank = |l: &str| match l {
        "error" => 0,
        "warn" => 1,
        _ => 2,
    };
    let at_most = rank(args["level"].as_str().unwrap_or("info"));
    let limit = args["limit"].as_u64().unwrap_or(100).clamp(1, 500) as usize;
    let mut offset = args["from"].as_u64().unwrap_or(0);
    let mut lines = Vec::new();
    let mut bytes = 0;
    let mut next = None;
    // A filtered read may skip many pages of other lines: at most 32 pages (8 MB) per answer.
    'pages: for _ in 0..32 {
        let page = bt_results::log_page(root, id, offset).map_err(err)?;
        let mut position = offset;
        for line in page["lines"].as_array().into_iter().flatten() {
            let text = line.as_str().unwrap_or("");
            let start = position;
            position += text.len() as u64 + 1;
            if rank(line_level(text)) > at_most {
                continue;
            }
            let text = cut(text, 2000);
            if lines.len() == limit || bytes + text.len() > REPORT_BYTES - 1024 {
                next = Some(start);
                break 'pages;
            }
            bytes += text.len();
            lines.push(text);
        }
        match page["next"].as_u64() {
            Some(more) => {
                offset = more;
                next = Some(more);
            }
            None => {
                next = None;
                break;
            }
        }
    }
    let mut out = json!({
        "run": {"id":run.id(),"name":run.name(),"status":run.status().as_str()},
        "lines": lines,
        "next": next,
    });
    out["note"] = json!(
        if out["lines"].as_array().is_some_and(Vec::is_empty) && next.is_none() {
            "No log lines (at this level); runs saved before run logs were kept have none."
        } else {
            "Lines are `HH:MM:SS.mmm message` in the local time of the machine that ran it; pass `next` as from to continue."
        }
    );
    Ok(out)
}

// ---- result_notes -------------------------------------------------------------------------

fn notes(root: &Path, args: &Value) -> Result<Value> {
    let id = id(args)?;
    let run = find(root, id, false)?;
    let graphs = bt_results::annotations(root, id).map_err(err)?;
    let origin = origin_ms(&run);
    let mut out = Vec::new();
    for (graph, entry) in graphs.as_object().into_iter().flatten() {
        let notes: Vec<Value> = entry["annotations"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|n| {
                let mut note = json!({"text": cut(n["text"].as_str().unwrap_or(""), 1000), "value": rounded(n["value"].as_f64())});
                if let Some(at) = n["timestamp"].as_str() {
                    note["timestamp"] = json!(at);
                    if let (Some(ms), Some(origin)) = (parse_iso(at), origin) {
                        note["seconds"] = round((ms - origin) as f64 / 1000.);
                    }
                }
                // On a comparison's graph the note is at seconds from the runs' start.
                if let Some(x) = n["xValue"].as_f64() {
                    note["seconds"] = round(x);
                }
                if n["yAxisIndex"].as_u64().is_some_and(|i| i > 0) {
                    note["axis"] = json!("right");
                }
                note
            })
            .collect();
        if notes.is_empty() {
            continue;
        }
        out.push(json!({"graph": graph, "notes": notes}));
    }
    let count: usize = out
        .iter()
        .map(|g| g["notes"].as_array().map_or(0, Vec::len))
        .sum();
    let mut answer = json!({
        "run": {"id":run.id(),"name":run.name(),"test":run.test()},
        "graphs": out,
        "count": count,
    });
    fit(&mut answer, &["graphs"]);
    answer["note"] = json!(if count == 0 {
        "No notes are pinned to this run's graphs."
    } else {
        "Notes the user pinned to the run's graphs (`comparison:<other run id>:<graph>` for a comparison's): seconds from the run start and the value they point at."
    });
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_back() {
        let ms = 1_796_379_072_345;
        assert_eq!(iso(ms), "2026-12-04T10:11:12Z");
        assert_eq!(parse_iso("2026-12-04T10:11:12.345Z"), Some(ms));
        assert_eq!(parse_iso("2026-12-04T10:11:12Z"), Some(ms - 345));
        assert_eq!(parse_iso("yesterday"), None);
        assert_eq!(round(1234.567), json!(1235.0));
        assert_eq!(round(12.345), json!(12.3));
        assert_eq!(round(1.2345), json!(1.23));
    }

    #[test]
    fn default_window_includes_failures_after_browser_startup() {
        let run =
            serde_json::from_value(json!({"startedMs":1000,"endedMs":2900,"seconds":1.1})).unwrap();
        assert_eq!(range(&json!({}), &run).unwrap(), ([0., 1.901], false));
        assert_eq!(
            range(&json!({"from":1.5}), &run).unwrap(),
            ([1.5, 1.901], true)
        );
        assert_eq!(range(&json!({"to":1.}), &run).unwrap(), ([0., 1.], true));
    }

    #[test]
    fn interval_widths_read_well() {
        assert_eq!(nice(1.), 1.);
        assert_eq!(nice(7.), 10.);
        assert_eq!(nice(41.), 60.);
        assert_eq!(nice(5000.), 7200.);
        assert_eq!(nice(9000.), 10800.);
    }

    #[test]
    fn long_statistics_keep_the_failing_the_busiest_and_the_slowest() {
        let rows: Vec<Value> = (0..300)
            .map(|i| json!({"name":format!("r{i}"),"count":i,"errors":u64::from(i == 3),"p95Ms":if i == 7 {9999.} else {1.}}))
            .collect();
        let (kept, omitted) = keep(rows, 10);
        assert_eq!((kept.len(), omitted), (10, 290));
        let names: Vec<&str> = kept.iter().map(|r| r["name"].as_str().unwrap()).collect();
        // The failing one, the busiest and the slowest, in their own order.
        assert!(names.contains(&"r3") && names.contains(&"r299") && names.contains(&"r7"));
        assert!(
            names
                .windows(2)
                .all(|w| w[0][1..].parse::<u32>().unwrap() < w[1][1..].parse::<u32>().unwrap())
        );
    }

    #[test]
    fn answers_are_cut_to_the_budget_and_say_what_was_left_out() {
        let mut out = json!({
            "runs": (0..2000).map(|i| json!({"id":format!("bt-{i}"),"name":"x".repeat(40)})).collect::<Vec<_>>(),
        });
        fit(&mut out, &["runs"]);
        assert!(size(&out) <= REPORT_BYTES);
        let kept = out["runs"].as_array().unwrap().len();
        assert_eq!(kept as u64 + out["omitted"]["runs"].as_u64().unwrap(), 2000);
        // The first (latest) stay.
        assert_eq!(out["runs"][0]["id"], "bt-0");
    }

    #[test]
    fn saved_log_lines_have_the_level_run_log_gives() {
        assert_eq!(line_level("10:11:12.345 error: boom"), "error");
        assert_eq!(line_level("10:11:12.345 warning: slow"), "warn");
        assert_eq!(line_level("10:11:12.345 [WARN] slow"), "warn");
        assert_eq!(line_level("10:11:12.345 started 10 users"), "info");
    }
}

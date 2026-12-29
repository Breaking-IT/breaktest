//! Project only aggregate fields from the dashboard. Recent error payloads and
//! new fields in the store stay private by default.
use bt_results::{RunRecord, Series, Statistics, Totals, monitoring::ServerSeries};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

/// The JSON report format. Identical for a just-finished run and a later export.
/// Millisecond timings and percentiles are the store's final statistics. The
/// interval data is for graphs only and must never be used to recompute them.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub schema_version: u32,
    pub run: Run,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub generators: Vec<Generator>,
    pub scenario: Option<Scenario>,
    pub totals: Totals,
    pub thresholds: Vec<Threshold>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag_breakdown: Option<bt_results::TagBreakdown>,
    pub final_statistics: Statistics,
    pub interval_seconds: f64,
    /// (kind, name, optional parent transaction), indexed by the interval rows.
    pub series: Vec<Series>,
    pub ticks: Vec<Tick>,
    /// The main metrics of the monitored servers, on their own polling times.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub servers: Vec<ServerSeries>,
}

/// Explicit allowlist for portable run metadata, including imported results.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RunMetadata {
    pub version: String,
    pub os: String,
    pub arch: String,
    pub cpus: Option<u64>,
    pub memory_bytes: Option<u64>,
    pub generators: Option<u64>,
    pub git_commit: Option<String>,
    pub http_version: Option<String>,
    pub verify_tls: Option<String>,
    pub connections_per_host: Option<u64>,
    pub keep_alive: Option<bool>,
}

/// Only the public counters from the run record belong in an export.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Generator {
    pub id: String,
    pub location: String,
    pub requests: u64,
    pub errors: u64,
    pub lost: bool,
    pub weight: f64,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<RunMetadata>,
    pub id: String,
    pub name: String,
    pub test: Option<String>,
    pub status: String,
    pub started_ms: Option<i64>,
    /// Written findings are rendered only in HTML, outside the aggregate JSON.
    #[serde(skip)]
    pub summary_markdown: String,
    // Only the Markdown summary publishes the run notes and end time.
    #[serde(skip)]
    pub description: String,
    #[serde(skip)]
    pub ended_ms: Option<i64>,
    pub seconds: f64,
    pub max_vus: Option<u64>,
    pub logical_cpus: Option<f64>,
    pub raw_cleared: bool,
    pub errors_cleared: bool,
    pub metrics_precision: Option<String>,
    /// The first part of the load that the request and transaction thresholds leave out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub threshold_warmup_seconds: Option<f64>,
    pub script_errors: Option<u64>,
    pub dropped_arrivals: Option<u64>,
    pub interrupted: Option<u64>,
    pub browser_resources: Option<String>,
}

/// Only the load configuration is portable. Never serialize the profile itself.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scenario {
    /// Absent in older snapshots whose load descriptions summarize only the peak.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_format: Option<u32>,
    pub profile: Option<String>,
    pub duration_seconds: f64,
    pub max_users: Option<u32>,
    pub sequence: bool,
    pub setup: Vec<String>,
    pub teardown: Vec<String>,
    pub workloads: Vec<Workload>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workload {
    pub name: String,
    pub flow: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub browser: bool,
    pub open: bool,
    pub load: String,
    pub pacing: Option<String>,
    pub max_users: Option<u32>,
    pub new_user_each_iteration: bool,
}

/// The recorded verdict, including individual results of an unpooled rule.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Threshold {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tags: BTreeMap<String, String>,
    pub scope: String,
    pub name: Option<String>,
    pub transaction: Option<String>,
    pub aggregation: Option<String>,
    pub metric: String,
    #[serde(default = "default_condition")]
    pub condition: String,
    pub limit: f64,
    pub observed: Option<f64>,
    #[serde(rename = "sampleCount", skip_serializing_if = "Option::is_none")]
    pub sample_count: Option<u64>,
    #[serde(rename = "limitedBelow", skip_serializing_if = "Option::is_none")]
    pub limited_below: Option<u64>,
    pub passed: bool,
    pub reason: Option<String>,
}

fn default_condition() -> String {
    "<=".into()
}

/// An interval ending at `seconds` since the run's start. Requests and errors
/// are cumulative counters. Bytes, grouped errors and series rows describe the
/// interval only. Users and resources are gauges.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tick {
    pub seconds: f64,
    pub users: u64,
    pub requests: u64,
    pub errors: u64,
    pub sent_bytes: u64,
    pub received_bytes: u64,
    pub resources: BTreeMap<String, f64>,
    pub error_types: BTreeMap<String, u64>,
    /// (series index, count, errors, average ms, minimum ms, maximum ms).
    pub rows: Vec<(usize, u64, u64, Option<f64>, Option<f64>, Option<f64>)>,
}

// Deserialize the compact dashboard directly. Its width already adapts to both
// duration and series count (3,600 intervals and 48,000 cells as targets). This
// avoids expanding names per tick or walking the underlying individual samples.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Dashboard {
    start_ms: i64,
    interval_seconds: f64,
    final_statistics: Statistics,
    series: Vec<Series>,
    ticks: Vec<Tick>,
    summary: Summary,
}

#[derive(Deserialize)]
struct Summary {
    #[serde(rename = "tagBreakdown")]
    tag_breakdown: Option<bt_results::TagBreakdown>,
    #[serde(rename = "logicalCpus")]
    logical_cpus: Option<f64>,
    seconds: f64,
}

/// Load a sealed result from a results directory. No test project or scripts
/// are required, so this also accepts runs imported from a portable archive.
pub fn load(root: &Path, id: &str) -> Result<Report, String> {
    let (record, dashboard) = bt_results::snapshot(root, id)?;
    let mut report = project(&record, dashboard.json())?;
    // The performance results are worth reporting without them.
    report.servers = bt_results::monitoring::servers(root, id, None).unwrap_or_else(|e| {
        eprintln!("The report has no server metrics: {e}");
        vec![]
    });
    report.servers.iter_mut().for_each(thin);
    Ok(report)
}

/// Averages the readings of a long run, which a chart cannot show one by one.
fn thin(series: &mut ServerSeries) {
    const POINTS: f64 = 1000.;
    let end = series.points.last().map_or(0., |p| p.0);
    let interval = series.interval.max(1) as f64;
    let factor = (end / interval / POINTS).ceil().max(1.);
    let width = interval * factor;
    let mut buckets = BTreeMap::<u64, (f64, f64, u32)>::new();
    for &(time, value) in &series.points {
        let bucket = if factor > 1. {
            (time / width).ceil() as u64
        } else {
            buckets.len() as u64
        };
        let (last, sum, count) = buckets.entry(bucket).or_default();
        *last = time;
        *sum += value;
        *count += 1;
    }
    series.interval = width as u64;
    series.points = buckets
        .into_values()
        .map(|(time, sum, count)| (time, (sum / f64::from(count) * 1000.).round() / 1000.))
        .collect();
}

fn project(record: &RunRecord, dashboard: &str) -> Result<Report, String> {
    let totals = record.totals().ok_or("Missing final run totals")?;
    let data: Dashboard = serde_json::from_str(dashboard)
        .map_err(|e| format!("Cannot read saved report data: {e}"))?;
    if data.interval_seconds <= 0.0
        || data
            .ticks
            .iter()
            .flat_map(|t| &t.rows)
            .any(|r| r.0 >= data.series.len())
    {
        return Err("Invalid saved chart data".into());
    }
    let mut thresholds: Vec<Threshold> = match record.get("thresholds") {
        Some(value) if !value.is_null() => {
            Vec::deserialize(value).map_err(|e| format!("Cannot read saved thresholds: {e}"))?
        }
        _ => vec![],
    };
    if let Some(value) = record.get("serverLimits") {
        thresholds.extend(
            Vec::<Threshold>::deserialize(value)
                .map_err(|e| format!("Cannot read saved server limits: {e}"))?,
        );
    }
    // Match Studio's savedVerdict for older results stopped before the end.
    for rule in &mut thresholds {
        if rule.reason.as_deref() == Some("run stopped early") {
            rule.passed = rule
                .observed
                .is_some_and(|v| match rule.condition.as_str() {
                    "<=" => v <= rule.limit,
                    "<" => v < rule.limit,
                    ">=" => v >= rule.limit,
                    ">" => v > rule.limit,
                    "==" => v == rule.limit,
                    "!=" => v != rule.limit,
                    _ => false,
                });
            rule.reason = rule
                .observed
                .is_none()
                .then(|| "no matching samples".into());
        }
    }
    let flag = |key| record.get(key).is_some_and(|v| v == true);
    let count = |key| record.get(key)?.as_u64();
    let text = |key| Some(record.get(key)?.as_str()?.to_owned());
    let mut report = Report {
        schema_version: 1,
        generators: record
            .get("generators")
            .and_then(|v| Vec::deserialize(v).ok())
            .unwrap_or_default(),
        scenario: record
            .get("scenario")
            .and_then(|v| Scenario::deserialize(v).ok()),
        run: Run {
            metadata: record
                .get("runMetadata")
                .and_then(|v| RunMetadata::deserialize(v).ok()),
            id: record.id().to_owned(),
            name: record.name().to_owned(),
            test: record.test().map(str::to_owned),
            status: record.status().to_string(),
            started_ms: record.started_ms().or(Some(data.start_ms)),
            ended_ms: record.ended_ms(),
            summary_markdown: text("summaryMarkdown").unwrap_or_default(),
            description: record.description().trim().to_owned(),
            seconds: record.seconds().unwrap_or(data.summary.seconds),
            max_vus: record.max_users(),
            logical_cpus: data.summary.logical_cpus.filter(|n| *n > 0.),
            raw_cleared: flag("rawCleared"),
            errors_cleared: flag("errorsCleared"),
            metrics_precision: text("metricsPrecision"),
            threshold_warmup_seconds: record
                .get("thresholdWarmupSeconds")
                .and_then(|v| v.as_f64())
                .filter(|_| thresholds.iter().any(|rule| rule.scope != "server")),
            script_errors: count("scriptErrors"),
            dropped_arrivals: count("droppedArrivals"),
            interrupted: count("interrupted"),
            browser_resources: text("browserResources"),
        },
        totals,
        thresholds,
        tag_breakdown: data.summary.tag_breakdown,
        final_statistics: data.final_statistics,
        interval_seconds: data.interval_seconds,
        series: data.series,
        ticks: data.ticks,
        servers: vec![],
    };
    redact_labels(&mut report);
    Ok(report)
}

// An unnamed HTTP request can inherit its full target as its display name.
// Keep URL credentials, queries and fragments out of all three formats. Use
// the same alias everywhere a series appears, without merging distinct rows.
fn redact_labels(report: &mut Report) {
    let mut aliases = BTreeMap::new();
    let mut redact = |label: &mut String| {
        let target = label
            .split_once(['?', '#'])
            .map_or(label.as_str(), |(prefix, _)| prefix);
        let userinfo = target.split_once("//").and_then(|(prefix, rest)| {
            let authority = rest.split('/').next()?;
            let start = prefix.len() + 2;
            Some(start..start + authority.rfind('@')? + 1)
        });
        let suffix = &label[target.len()..];
        let url_suffix = !suffix.is_empty()
            && (target.contains('/') || (suffix.starts_with('?') && suffix.contains('=')));
        if userinfo.is_none() && !url_suffix {
            return;
        }
        let mut visible = target.to_owned();
        if let Some(range) = userinfo {
            visible.replace_range(range, "");
        }
        let next = aliases.len() + 1;
        let index = aliases.entry(std::mem::take(label)).or_insert(next);
        *label = format!("{visible} [redacted {index}]");
    };
    if let Some(s) = &mut report.scenario {
        for name in s
            .profile
            .iter_mut()
            .chain(&mut s.setup)
            .chain(&mut s.teardown)
        {
            redact(name);
        }
        for w in &mut s.workloads {
            redact(&mut w.name);
            if let Some(profile) = &mut w.profile {
                redact(profile);
            }
            // The compiled flow ID ends in a module export fragment.
            if let Some((module, _)) = w.flow.split_once('#') {
                w.flow = module.to_owned();
            }
            redact(&mut w.flow);
        }
    }
    redact(&mut report.run.name);
    if let Some(test) = &mut report.run.test {
        redact(test);
    }
    for (_, name, parent) in &mut report.series {
        redact(name);
        if let Some(parent) = parent {
            redact(parent);
        }
    }
    let stats = &mut report.final_statistics;
    for row in stats.requests.iter_mut().chain(&mut stats.transactions) {
        redact(&mut row.name);
        if let Some(parent) = &mut row.parent {
            redact(parent);
        }
    }
    if let Some(tags) = &mut report.tag_breakdown {
        for value in tags.sets.iter_mut().flatten().flatten() {
            redact(value);
        }
    }
    for rule in &mut report.thresholds {
        for value in rule.tags.values_mut() {
            redact(value);
        }
        if let Some(name) = &mut rule.name {
            redact(name);
        }
        if let Some(parent) = &mut rule.transaction {
            redact(parent);
        }
    }
    // Redact URLs in prose individually so surrounding notes stay readable.
    report.run.description = report
        .run
        .description
        .split_whitespace()
        .map(|word| {
            let mut word = word.to_owned();
            redact(&mut word);
            word
        })
        .collect::<Vec<_>>()
        .join(" ");
}

/// Render the machine-readable report. This is JSON, not escaped HTML.
pub fn json(report: &Report) -> Result<String, String> {
    serde_json::to_string(report).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_aggregate_counts_and_missing_timings_without_expanding_samples() {
        let record = serde_json::from_value(json!({
            "id": "test", "name": "Run #42", "status": "incomplete",
            "totals": {"requests": {"count": 1000000000, "errors": 1000000000}, "transactions": {}},
            "thresholds": [{"scope": "transaction", "metric": "p95Ms", "limit": 1,
                "passed": false, "observed": null, "reason": "no matching samples"}]
        }))
        .unwrap();
        let mut dashboard = json!({
            "startMs": 123, "intervalSeconds": 60, "summary": {"seconds": 60},
            "runErrors": [{"message": "sensitive"}],
            "series": [["request","Has account?",null]],
            "ticks": [{"seconds":60,"users":3,"requests":1000000000,"errors":1000000000,
                "sentBytes":0,"receivedBytes":0,"resources":{},"errorTypes":{},
                "recentErrors":[{"message":"sensitive"}],
                "rows":[[0,1000000000,1000000000,null,null,null]]}],
            "finalStatistics":{"requests":[{"name":"Has account?","count":1000000000,
                "errors":1000000000,"secret":"sensitive"}],"transactions":[]}
        });
        let result = project(&record, &dashboard.to_string()).unwrap();
        assert_eq!(result.run.status, "incomplete");
        assert_eq!(result.run.started_ms, Some(123));
        assert_eq!(result.run.name, "Run #42");
        assert_eq!(result.final_statistics.requests[0].name, "Has account?");
        assert_eq!(
            result.thresholds[0].reason.as_deref(),
            Some("no matching samples")
        );
        assert_eq!(result.thresholds[0].observed, None);
        assert_eq!(result.ticks[0].rows[0].3, None);
        assert_eq!(result.totals.requests.count, 1_000_000_000);
        let text = json(&result).unwrap();
        assert!(!text.contains("sensitive"));
        assert!(text.len() < 2048);
        dashboard["ticks"][0]["rows"][0][0] = json!(1);
        assert!(project(&record, &dashboard.to_string()).is_err());
    }

    #[test]
    fn legacy_scenarios_round_trip_without_a_load_format() {
        let old = json!({"durationSeconds":60,"profile":null,"maxUsers":null,"sequence":false,
            "setup":[],"teardown":[],"workloads":[{"name":"A","flow":"a","browser":false,
            "open":false,"load":"4 users, ramp-up 1s","pacing":null,"maxUsers":null,"newUserEachIteration":true}]});
        let scenario: Scenario = serde_json::from_value(old).unwrap();
        assert_eq!(scenario.load_format, None);
        let saved = serde_json::to_value(scenario).unwrap();
        assert!(saved.get("loadFormat").is_none());
        assert!(saved["workloads"][0].get("profile").is_none());
        assert_eq!(saved["workloads"][0]["load"], "4 users, ramp-up 1s");
    }

    #[test]
    fn stopped_run_has_independent_saved_threshold_verdicts() {
        let record = serde_json::from_value(json!({
            "id":"run","status":"stopped","totals":{"requests":{},"transactions":{}},
            "thresholds":[
                {"scope":"request","metric":"failedCount","limit":0,"observed":0,"passed":false,"reason":"run stopped early"},
                {"scope":"request","metric":"p95Ms","limit":100,"condition":"<","observed":100,"passed":false,"reason":"run stopped early"},
                {"scope":"transaction","metric":"avgMs","limit":100,"observed":null,"passed":false,"reason":"run stopped early"}
            ]
        })).unwrap();
        let data = json!({"startMs":123,"intervalSeconds":1,"ticks":[],"series":[],"summary":{"seconds":1},
            "finalStatistics":{"requests":[],"transactions":[]}});
        let report = project(&record, &data.to_string()).unwrap();
        assert_eq!(report.run.status, "stopped");
        assert!(report.scenario.is_none());
        assert!(report.thresholds[0].passed);
        assert!(report.thresholds[0].reason.is_none());
        assert!(!report.thresholds[1].passed);
        assert_eq!(
            report.thresholds[2].reason.as_deref(),
            Some("no matching samples")
        );
    }

    #[test]
    fn long_runs_keep_a_bounded_number_of_server_readings() {
        let mut series = ServerSeries {
            machine: "web".into(),
            metric: "cpu",
            label: "CPU",
            device: None,
            unit: "%",
            statistics: Default::default(),
            interval: 5,
            points: (0..4000)
                .map(|i| (f64::from(i) * 5., f64::from(i % 2)))
                .collect(),
        };
        let mut short = series.clone();
        short.points.truncate(3);
        thin(&mut short);
        assert_eq!(short.points, [(0., 0.), (5., 1.), (10., 0.)]);
        thin(&mut series);
        assert_eq!(series.interval, 20);
        assert_eq!(series.points.len(), 1001);
        assert_eq!(series.points[1], (20., 0.5));
    }

    #[test]
    fn distinct_urls_have_distinct_aliases() {
        let mut report = Report {
            series: [
                "/path?a=1",
                "/path?a=2",
                "/path?a=1",
                "https://user:pass@example.org path",
            ]
            .map(|s| ("request".into(), s.into(), None))
            .to_vec(),
            ..Default::default()
        };
        report.scenario = Some(
            serde_json::from_value(json!({"durationSeconds":60,"sequence":false,
            "setup":[],"teardown":[],"workloads":[{"name":"A","flow":"a","browser":false,
            "open":false,"load":"1 user","profile":"/path?a=1","newUserEachIteration":true}]}))
            .unwrap(),
        );
        redact_labels(&mut report);
        assert_eq!(
            report.scenario.unwrap().workloads[0].profile.as_deref(),
            Some(report.series[0].1.as_str())
        );
        assert_ne!(report.series[0], report.series[1]);
        assert_eq!(report.series[0], report.series[2]);
        assert!(!report.series[3].1.contains("pass"));
    }
}

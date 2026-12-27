//! Merge the same histograms used by local thresholds. Per-generator percentiles
//! cannot be averaged to get a percentile across all samples.
use super::*;
use bt_plan::model::Threshold;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct SeriesSnapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tag_rule: Option<usize>,
    name: String,
    transaction: bool,
    parent: Option<String>,
    seconds: BTreeMap<u64, u64>,
    successful_ms: BTreeMap<i32, u64>,
    buckets: Vec<(u64, u64)>,
    errors: u64,
    ticks: u128,
}

pub(crate) fn snapshot(
    entries: &SeriesEntries,
    tag_stats: &BTreeMap<usize, Stats>,
) -> Vec<SeriesSnapshot> {
    entries
        .iter()
        .filter(|((k, _, _), _)| matches!(k, Kind::Request | Kind::Transaction))
        .map(|((kind, name, parent), s)| (*kind, name.clone(), parent.clone(), s, None))
        .chain(
            tag_stats
                .iter()
                .map(|(i, s)| (Kind::Request, String::new(), None, s, Some(*i))),
        )
        .map(|(kind, name, parent, s, tag_rule)| SeriesSnapshot {
            tag_rule,
            name,
            transaction: kind == Kind::Transaction,
            parent,
            seconds: s.successful_by_second.clone(),
            successful_ms: s.successful_ms.clone(),
            buckets: s
                .times
                .iter_recorded()
                .map(|b| (b.value_iterated_to(), b.count_at_value()))
                .collect(),
            errors: s.errors,
            ticks: s.total_ticks,
        })
        .collect()
}

pub fn distributed_thresholds(
    snapshots: Vec<SeriesSnapshot>,
    precision: MetricsPrecision,
    rules: &[Threshold],
    dropped_arrivals: Option<u64>,
    incomplete: bool,
) -> Result<crate::thresholds::ThresholdReport, String> {
    let mut tag_stats = BTreeMap::new();
    let mut data = SeriesEntries::new();
    for row in snapshots {
        let kind = if row.transaction {
            Kind::Transaction
        } else {
            Kind::Request
        };
        let mut s = Stats::new(precision);
        // Reject nonsensical or overflowing counts before pooling remote data.
        let count = row
            .buckets
            .iter()
            .try_fold(0u64, |sum, (_, n)| sum.checked_add(*n))
            .ok_or("invalid histogram")?;
        if count > 1_000_000_000_000
            || row.errors > count
            || row.successful_ms.keys().any(|&ms| ms < 0)
            || row
                .successful_ms
                .values()
                .try_fold(0u64, |sum, n| sum.checked_add(*n))
                != Some(count - row.errors)
            || row.ticks > u128::from(count) * u128::from(u64::MAX)
            || row
                .seconds
                .values()
                .try_fold(0u64, |sum, n| sum.checked_add(*n))
                .is_none_or(|n| n > count)
        {
            return Err("invalid generator counters".into());
        }
        for (value, n) in row.buckets {
            s.times.record_n(value, n).map_err(|e| e.to_string())?;
        }
        s.successful_ms = row.successful_ms;
        s.count = count;
        s.errors = row.errors;
        s.total_ticks = row.ticks;
        s.successful_by_second = row.seconds;
        if let Some(index) = row.tag_rule {
            if rules.get(index).is_none_or(|r| r.tags.is_empty()) {
                return Err("unknown tag threshold".into());
            }
            tag_stats
                .entry(index)
                .or_insert_with(|| Stats::new(precision))
                .merge_timings(&s);
            continue;
        }
        data.entry((kind, row.name, row.parent))
            .or_insert_with(|| Stats::new(precision))
            .merge_timings(&s);
    }
    let reason = incomplete.then_some("incomplete distributed run");
    let scoped = crate::thresholds::scoped_requests(&data, rules, !incomplete, reason);
    let entries = pool_names(data, precision);
    let mut report = crate::thresholds::evaluate(
        &entries,
        precision,
        rules,
        dropped_arrivals,
        !incomplete,
        reason,
    );
    report.results.extend(scoped.results);
    report
        .results
        .extend(crate::thresholds::tagged(rules, &tag_stats, reason));
    report.baseline.extend(scoped.baseline);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bt_plan::model::{ThresholdCondition, ThresholdMetric, ThresholdScope};

    #[test]
    fn percentile_gates_match_successful_timings_locally_and_across_generators() {
        for precision in [
            MetricsPrecision::Milliseconds,
            MetricsPrecision::Microseconds,
        ] {
            let mut snapshots = Vec::new();
            let mut pooled = Stats::new(precision);
            for (us, ok) in [(10_300, true), (20_400, true), (900_000, false)] {
                let mut recorder = Recorder::new(Default::default(), false, precision);
                recorder.record(&Sample {
                    elapsed: Duration::from_micros(us),
                    ok,
                    ..Sample::new(Kind::Request, "GET")
                });
                pooled.merge_timings(recorder.entries.values().next().unwrap());
                let bytes =
                    serde_json::to_vec(&snapshot(&recorder.entries, &BTreeMap::new())).unwrap();
                snapshots.extend(serde_json::from_slice::<Vec<SeriesSnapshot>>(&bytes).unwrap());
            }
            assert_eq!(
                pooled.reported_percentiles(),
                [Some(15.), Some(19.5), Some(19.9)]
            );
            use ThresholdMetric::*;
            let rules = [
                (P50Ms, 15.),
                (P75Ms, 17.5),
                (P90Ms, 19.),
                (P95Ms, 19.5),
                (P99Ms, 19.9),
                (FailedCount, 1.),
            ]
            .map(|(metric, limit)| Threshold {
                tags: Default::default(),
                scope: ThresholdScope::Request,
                name: None,
                transaction: None,
                aggregation: None,
                metric,
                condition: ThresholdCondition::Equal,
                limit,
            });
            let failed = snapshots.pop().unwrap();
            let only_errors =
                distributed_thresholds(vec![failed], precision, &rules, Some(0), false).unwrap();
            assert_eq!(only_errors.results[3].reason, Some("no successful samples"));
            assert!(!only_errors.results[3].passed);
            assert_eq!(only_errors.results[3].sample_count, Some(0));
            assert_eq!(only_errors.results[3].limited_below, None);
            assert!(only_errors.results[5].passed);
            assert!(
                serde_json::to_value(&only_errors.baseline).unwrap()[0]["values"]
                    .get("p95Ms")
                    .is_none()
            );
            let entries = Entries::from([((Kind::Request, "GET".into()), pooled)]);
            let local =
                crate::thresholds::evaluate(&entries, precision, &rules, Some(0), true, None);
            let mut failures = Recorder::new(Default::default(), false, precision);
            failures.record(&Sample::failed_request("GET", "error"));
            snapshots.extend(snapshot(&failures.entries, &BTreeMap::new()));
            let remote =
                distributed_thresholds(snapshots, precision, &rules, Some(0), false).unwrap();
            for report in [local, remote] {
                assert_eq!(report.results[3].sample_count, Some(2));
                assert_eq!(report.results[3].limited_below, Some(20));
                assert_eq!(report.results[5].sample_count, Some(3));
                assert_eq!(report.results[5].limited_below, None);
                for result in report.results {
                    assert_eq!(result.observed, Some(result.rule.limit));
                    assert!(result.passed);
                }
            }
        }
    }
}

#[test]
fn pooled_tag_rules_do_not_change_baselines() {
    let precision = MetricsPrecision::Milliseconds;
    let rule:Threshold=serde_json::from_value(serde_json::json!({"scope":"request","metric":"avgMs","condition":"==","limit":25,"tags":{"service":"shop"}})).unwrap();
    let mut all = vec![];
    for (n, x) in [(1, 10), (3, 30)] {
        let mut stats = Stats::new(precision);
        stats.count = n;
        stats.total_ticks = u128::from(n * x);
        stats.times.record_n(x, n).unwrap();
        stats.successful_ms.insert(x as i32, n);
        let data = snapshot(&SeriesEntries::new(), &BTreeMap::from([(0, stats)]));
        all.extend(
            serde_json::from_value::<Vec<SeriesSnapshot>>(serde_json::to_value(data).unwrap())
                .unwrap(),
        );
    }
    let report = distributed_thresholds(all, precision, &[rule], Some(0), false).unwrap();
    assert!(report.baseline.is_empty());
    assert_eq!(report.results.len(), 1);
    assert_eq!(report.results[0].observed, Some(25.));
    assert!(report.results[0].passed);
}

#[test]
fn tagged_percentiles_use_successful_timings_locally_and_across_generators() {
    let precision = MetricsPrecision::Milliseconds;
    let rule: Threshold = serde_json::from_value(serde_json::json!({
        "scope": "request", "metric": "p95Ms", "condition": "==", "limit": 19.5,
        "tags": {"service": "shop"}
    }))
    .unwrap();
    let labels = std::sync::Arc::new(bt_sink::Labels {
        tags: vec![("service".into(), "shop".into())],
        metadata: vec![],
    });
    let record = |samples: &[(u64, bool)]| {
        let mut recorder = Recorder::new(Default::default(), false, precision);
        recorder.tag_rules = vec![(0, rule.clone())];
        for &(ms, ok) in samples {
            recorder.record(&Sample {
                elapsed: Duration::from_millis(ms),
                ok,
                labels: Some(&labels),
                ..Sample::new(Kind::Request, "GET")
            });
        }
        recorder
    };
    let rules = std::slice::from_ref(&rule);
    // The slow failure counts as a sample but never as a timing.
    let all = record(&[(10, true), (20, true), (900, false)]);
    let local = crate::thresholds::tagged(rules, &all.tag_stats, None).collect();
    let mut rows = Vec::new();
    for part in [&[(10, true)][..], &[(20, true), (900, false)]] {
        let sent = snapshot(&SeriesEntries::new(), &record(part).tag_stats);
        rows.extend(
            serde_json::from_value::<Vec<SeriesSnapshot>>(serde_json::to_value(sent).unwrap())
                .unwrap(),
        );
    }
    let remote = distributed_thresholds(rows, precision, rules, Some(0), false)
        .unwrap()
        .results;
    for results in [local, remote] {
        let results: Vec<crate::thresholds::ThresholdResult> = results;
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].observed, Some(19.5));
        assert_eq!(results[0].sample_count, Some(2));
        assert!(results[0].passed);
    }
}

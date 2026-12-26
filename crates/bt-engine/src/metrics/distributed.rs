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
    let mut entries = Entries::new();
    for ((kind, name, _), s) in data {
        entries
            .entry((kind, name))
            .or_insert_with(|| Stats::new(precision))
            .merge_timings(&s);
    }
    let mut report = crate::thresholds::evaluate(&entries, precision, rules, !incomplete, reason);
    report.results.extend(scoped.results);
    report
        .results
        .extend(crate::thresholds::tagged(rules, &tag_stats, reason));
    report.baseline.extend(scoped.baseline);
    Ok(report)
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
        let data = snapshot(&SeriesEntries::new(), &BTreeMap::from([(0, stats)]));
        all.extend(
            serde_json::from_value::<Vec<SeriesSnapshot>>(serde_json::to_value(data).unwrap())
                .unwrap(),
        );
    }
    let report = distributed_thresholds(all, precision, &[rule], false).unwrap();
    assert!(report.baseline.is_empty());
    assert_eq!(report.results.len(), 1);
    assert_eq!(report.results[0].observed, Some(25.));
    assert!(report.results[0].passed);
}

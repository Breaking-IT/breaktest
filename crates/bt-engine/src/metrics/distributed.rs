//! Merge the same histograms used by local thresholds. Per-generator percentiles
//! cannot be averaged to get a percentile across all samples.
use super::*;
use bt_plan::model::Threshold;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct SeriesSnapshot {
    name: String,
    transaction: bool,
    parent: Option<String>,
    seconds: BTreeMap<u64, u64>,
    buckets: Vec<(u64, u64)>,
    errors: u64,
    ticks: u128,
}

pub(crate) fn snapshot(entries: &SeriesEntries) -> Vec<SeriesSnapshot> {
    entries
        .iter()
        .filter(|((k, _, _), _)| matches!(k, Kind::Request | Kind::Transaction))
        .map(|((kind, name, parent), s)| SeriesSnapshot {
            name: name.clone(),
            transaction: *kind == Kind::Transaction,
            parent: parent.clone(),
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
    report.baseline.extend(scoped.baseline);
    Ok(report)
}

//! End-of-run rules use pooled histograms so each sample has equal weight.
use crate::metrics::{Kind, Stats};
use bt_plan::model::{
    MetricsPrecision, Threshold, ThresholdAggregation, ThresholdCondition, ThresholdMetric,
    ThresholdScope,
};
use indexmap::IndexMap;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Serialize)]
pub struct ThresholdResult {
    #[serde(flatten)]
    pub rule: Threshold,
    pub observed: Option<f64>,
    pub passed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
}

#[derive(Serialize)]
pub struct Baseline {
    scope: ThresholdScope,
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    transaction: Option<String>,
    count: u64,
    values: BTreeMap<ThresholdMetric, f64>,
}

#[derive(Default)]
pub struct ThresholdReport {
    pub results: Vec<ThresholdResult>,
    pub baseline: Vec<Baseline>,
}

fn measure(stats: &Stats, metric: ThresholdMetric) -> f64 {
    use ThresholdMetric::*;
    match metric {
        MinMs => stats.min_ms(),
        AvgMs => stats.mean_ms(),
        P50Ms => stats.percentile_ms(0.50),
        P75Ms => stats.percentile_ms(0.75),
        P90Ms => stats.percentile_ms(0.90),
        P95Ms => stats.percentile_ms(0.95),
        P99Ms => stats.percentile_ms(0.99),
        MaxMs => stats.max_ms(),
        FailedCount => stats.errors as f64,
        PeakRpm => stats.peak_rpm() as f64,
        ErrorPct => stats.errors as f64 * 100.0 / stats.count as f64,
    }
}

fn baseline(scope: ThresholdScope, name: Option<String>, stats: &Stats) -> Baseline {
    use ThresholdMetric::*;
    let values = [
        MinMs,
        AvgMs,
        P50Ms,
        P75Ms,
        P90Ms,
        P95Ms,
        P99Ms,
        MaxMs,
        FailedCount,
        ErrorPct,
        PeakRpm,
    ]
    .into_iter()
    .map(|metric| (metric, measure(stats, metric)))
    .collect();
    Baseline {
        scope,
        name,
        transaction: None,
        count: stats.count,
        values,
    }
}

pub(crate) fn scoped_requests(
    entries: &crate::metrics::SeriesEntries,
    rules: &[Threshold],
    capture: bool,
    incomplete: Option<&'static str>,
) -> ThresholdReport {
    let mut report = ThresholdReport::default();
    if capture {
        for ((kind, name, parent), stats) in entries {
            if *kind == Kind::Request
                && let Some(transaction) = parent
            {
                let mut row = baseline(ThresholdScope::Request, Some(name.clone()), stats);
                row.transaction = Some(transaction.clone());
                report.baseline.push(row);
            }
        }
    }
    for rule in rules.iter().filter(|r| r.transaction.is_some()) {
        let stats = rule
            .name
            .as_ref()
            .and_then(|name| entries.get(&(Kind::Request, name.clone(), rule.transaction.clone())));
        report
            .results
            .push(evaluate_one(rule.clone(), stats, incomplete));
    }
    report
}

pub(crate) fn evaluate(
    entries: &IndexMap<(Kind, String), Stats>,
    precision: MetricsPrecision,
    rules: &[Threshold],
    include_baseline: bool,
    incomplete: Option<&'static str>,
) -> ThresholdReport {
    let mut report = ThresholdReport::default();
    for (scope, kind) in [
        (ThresholdScope::Request, Kind::Request),
        (ThresholdScope::Transaction, Kind::Transaction),
    ] {
        if !include_baseline && !rules.iter().any(|rule| rule.scope == scope) {
            continue;
        }
        let pool = include_baseline
            || rules.iter().any(|r| {
                r.scope == scope
                    && r.name.is_none()
                    && r.aggregation != Some(ThresholdAggregation::Individual)
            });
        let mut total = Stats::new(precision);
        for ((_, name), stats) in entries.iter().filter(|((k, _), _)| *k == kind) {
            if pool {
                total.merge_timings(stats);
            }
            if include_baseline {
                report
                    .baseline
                    .push(baseline(scope, Some(name.clone()), stats));
            }
        }
        if include_baseline && total.count > 0 {
            report.baseline.push(baseline(scope, None, &total));
        }
        for rule in rules
            .iter()
            .filter(|r| r.scope == scope && r.transaction.is_none())
        {
            if rule.aggregation == Some(ThresholdAggregation::Individual) {
                let mut matches = entries.iter().filter(|((k, _), _)| *k == kind).peekable();
                if matches.peek().is_none() {
                    report
                        .results
                        .push(evaluate_one(rule.clone(), None, incomplete));
                }
                for ((_, name), stats) in matches {
                    let mut member = rule.clone();
                    member.name = Some(name.clone());
                    report
                        .results
                        .push(evaluate_one(member, Some(stats), incomplete));
                }
            } else {
                let stats = match &rule.name {
                    Some(name) => entries.get(&(kind, name.clone())),
                    None => Some(&total),
                };
                report
                    .results
                    .push(evaluate_one(rule.clone(), stats, incomplete));
            }
        }
    }
    report
}

fn evaluate_one(
    rule: Threshold,
    stats: Option<&Stats>,
    incomplete: Option<&'static str>,
) -> ThresholdResult {
    let observed = stats
        .filter(|s| s.count > 0)
        .map(|s| measure(s, rule.metric));
    let reason = incomplete.or_else(|| observed.is_none().then_some("no matching samples"));
    let passed = reason.is_none()
        && observed.is_some_and(|value| match rule.condition {
            ThresholdCondition::AtMost => value <= rule.limit,
            ThresholdCondition::Less => value < rule.limit,
            ThresholdCondition::AtLeast => value >= rule.limit,
            ThresholdCondition::Greater => value > rule.limit,
            ThresholdCondition::Equal => value == rule.limit,
            ThresholdCondition::Unequal => value != rule.limit,
        });
    ThresholdResult {
        rule,
        observed,
        passed,
        reason,
    }
}

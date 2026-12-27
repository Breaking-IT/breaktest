//! End-of-run rules use pooled sample counts so each sample has equal weight.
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
    #[serde(rename = "sampleCount", skip_serializing_if = "Option::is_none")]
    pub sample_count: Option<u64>,
    /// Advisory only. Never used to determine the verdict.
    #[serde(rename = "limitedBelow", skip_serializing_if = "Option::is_none")]
    pub limited_below: Option<u64>,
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

fn measure(stats: &Stats, metric: ThresholdMetric) -> Option<f64> {
    use ThresholdMetric::*;
    Some(match metric {
        MinMs => stats.min_ms(),
        AvgMs => stats.mean_ms(),
        P50Ms => return stats.percentile_ms(0.50),
        P75Ms => return stats.percentile_ms(0.75),
        P90Ms => return stats.percentile_ms(0.90),
        P95Ms => return stats.percentile_ms(0.95),
        P99Ms => return stats.percentile_ms(0.99),
        MaxMs => stats.max_ms(),
        FailedCount => stats.errors as f64,
        DroppedArrivals => return None,
        PeakRpm => stats.peak_rpm() as f64,
        ErrorPct => stats.errors as f64 * 100.0 / stats.count as f64,
    })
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
    .filter_map(|metric| Some((metric, measure(stats, metric)?)))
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
    for rule in rules
        .iter()
        .filter(|r| r.tags.is_empty() && r.transaction.is_some())
    {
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
    dropped_arrivals: Option<u64>,
    include_baseline: bool,
    incomplete: Option<&'static str>,
) -> ThresholdReport {
    let mut report = ThresholdReport::default();
    for rule in rules
        .iter()
        .filter(|rule| rule.scope == ThresholdScope::Test)
    {
        report.results.push(verdict(
            rule.clone(),
            dropped_arrivals.map(|n| n as f64),
            incomplete.or(dropped_arrivals.is_none().then_some("no matching samples")),
        ));
    }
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
            .filter(|r| r.tags.is_empty() && r.scope == scope && r.transaction.is_none())
        {
            if rule.aggregation == Some(ThresholdAggregation::Individual) {
                let mut matches = entries.iter().filter(|((k, _), _)| *k == kind).peekable();
                if matches.peek().is_none() {
                    report
                        .results
                        .push(evaluate_one(rule.clone(), None, incomplete));
                }
                for ((_, name), stats) in matches {
                    if rules.iter().any(|other| overrides(other, rule, name)) {
                        continue;
                    }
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

/// Upper bounds, lower bounds and exact matches are separate kinds of limit.
fn bound(condition: ThresholdCondition) -> u8 {
    use ThresholdCondition::*;
    match condition {
        AtMost | Less => 0,
        AtLeast | Greater => 1,
        Equal | Unequal => 2,
    }
}

/// A rule for one name replaces an individual rule's limit for that name, so a
/// strict generic limit can coexist with looser limits for known slow names.
fn overrides(specific: &Threshold, individual: &Threshold, name: &str) -> bool {
    specific.tags.is_empty()
        && specific.name.as_deref() == Some(name)
        && specific.transaction.is_none()
        && specific.aggregation != Some(ThresholdAggregation::Individual)
        && specific.scope == individual.scope
        && specific.metric == individual.metric
        && bound(specific.condition) == bound(individual.condition)
}

pub(crate) fn tagged<'a>(
    rules: &'a [Threshold],
    stats: &'a BTreeMap<usize, Stats>,
    incomplete: Option<&'static str>,
) -> impl Iterator<Item = ThresholdResult> + 'a {
    rules
        .iter()
        .enumerate()
        .filter(|(_, r)| !r.tags.is_empty())
        .map(move |(i, rule)| evaluate_one(rule.clone(), stats.get(&i), incomplete))
}

fn evaluate_one(
    rule: Threshold,
    stats: Option<&Stats>,
    incomplete: Option<&'static str>,
) -> ThresholdResult {
    let stats = stats.filter(|s| s.count > 0);
    let observed = stats.and_then(|s| measure(s, rule.metric));
    let reason = incomplete.or(match (stats, observed) {
        (None, _) => Some("no matching samples"),
        (Some(_), None) => Some("no successful samples"),
        _ => None,
    });
    use ThresholdMetric::*;
    let count = stats.map_or(0, |s| match rule.metric {
        P50Ms | P75Ms | P90Ms | P95Ms | P99Ms | PeakRpm => s.count - s.errors,
        _ => s.count,
    });
    let minimum = match rule.metric {
        P90Ms => 10,
        P95Ms => 20,
        P99Ms => 100,
        _ => 0,
    };
    let mut result = verdict(rule, observed, reason);
    result.sample_count = Some(count);
    result.limited_below = (count > 0 && count < minimum).then_some(minimum);
    result
}

fn verdict(
    rule: Threshold,
    observed: Option<f64>,
    reason: Option<&'static str>,
) -> ThresholdResult {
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
        sample_count: None,
        limited_below: None,
        rule,
        observed,
        passed,
        reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(
        name: Option<&str>,
        aggregation: Option<ThresholdAggregation>,
        limit: f64,
    ) -> Threshold {
        Threshold {
            tags: Default::default(),
            scope: ThresholdScope::Transaction,
            aggregation,
            name: name.map(str::to_owned),
            transaction: None,
            metric: ThresholdMetric::ErrorPct,
            condition: ThresholdCondition::AtMost,
            limit,
        }
    }

    fn stats(errors: u64) -> Stats {
        let mut stats = Stats::new(MetricsPrecision::Milliseconds);
        stats.count = 100;
        stats.errors = errors;
        stats
    }

    #[test]
    fn named_rule_overrides_individual_rule_for_that_name() {
        let entries: IndexMap<_, _> = [
            ((Kind::Transaction, "Fast".to_owned()), stats(5)),
            ((Kind::Transaction, "Slow".to_owned()), stats(30)),
        ]
        .into_iter()
        .collect();
        let mut lower = rule(Some("Slow"), None, 50.0);
        lower.condition = ThresholdCondition::AtLeast;
        let rules = [
            rule(None, Some(ThresholdAggregation::Individual), 10.0),
            rule(Some("Slow"), None, 40.0),
            lower,
        ];
        let report = evaluate(
            &entries,
            MetricsPrecision::Milliseconds,
            &rules,
            Some(0),
            false,
            None,
        );
        let rows: Vec<_> = report
            .results
            .iter()
            .map(|r| (r.rule.name.as_deref().unwrap(), r.rule.limit, r.passed))
            .collect();
        // A lower bound on the same name does not replace the generic upper bound.
        assert_eq!(
            rows,
            [
                ("Fast", 10.0, true),
                ("Slow", 40.0, true),
                ("Slow", 50.0, false)
            ]
        );
    }
}

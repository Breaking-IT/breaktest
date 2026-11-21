//! Peak passed requests per rolling minute, the max_rpm of tests_aggregated and
//! requests_run_aggregated. Saved in the sealed summary so trends never rescan
//! every second of every sampler; older sealed bundles calculate it on read.
use super::*;

/// Largest sum over any 60 consecutive one-second buckets, as PostgreSQL's
/// RANGE BETWEEN 59 PRECEDING window and the backend's peak_minute.
pub(super) fn peak_minute(seconds: &BTreeMap<i64, i64>) -> i64 {
    let mut window = std::collections::VecDeque::new();
    let (mut total, mut peak) = (0i64, 0i64);
    for (&t, &n) in seconds {
        while window.front().is_some_and(|&(old, _)| old < t - 59) {
            let (_, n) = window.pop_front().unwrap();
            total -= n;
        }
        window.push_back((t, n));
        total += n;
        peak = peak.max(total);
    }
    peak
}

fn bounds(b: Option<(i64, i64)>) -> Value {
    b.map_or(Value::Null, |(min, max)| json!([min, max]))
}

pub(super) fn calculate(s: &State) -> Result<Value> {
    if !s.sealed {
        return Err("409 run peaks require a sealed run".into());
    }
    let engine = s.engine.as_ref().ok_or("409 shared engine required")?;
    let mut by_label = BTreeMap::<u32, BTreeMap<i64, i64>>::new();
    let mut requests = BTreeMap::<i64, i64>::new();
    let mut request_bounds = None::<(i64, i64)>;
    engine.scan_projected("aggregate_state", 0, i64::MAX, &[0,1,2,3], |r| {
        let t = int64(&r[0]);
        request_bounds = Some(request_bounds.map_or((t, t), |(a, b)| (a.min(t), b.max(t))));
        let passed = int64(&r[2]) - int64(&r[3]);
        let second = t.div_euclid(1_000_000);
        *by_label.entry(i32v(r[1].as_ref().unwrap()) as u32).or_default().entry(second).or_default() += passed;
        *requests.entry(second).or_default() += passed;
    });
    let mut transactions = BTreeMap::<i64, i64>::new();
    let mut transaction_bounds = None::<(i64, i64)>;
    engine.scan_projected("transactions", 0, i64::MAX, &[0, 4], |r| {
        let t = int64(&r[0]);
        transaction_bounds = Some(transaction_bounds.map_or((t, t), |(a, b)| (a.min(t), b.max(t))));
        if r[4].as_ref().is_some_and(|v| v[0] != 0) {
            *transactions.entry(t.div_euclid(1_000_000)).or_default() += 1;
        }
    });
    let items: Vec<Value> = by_label
        .iter()
        .map(|(id, seconds)| {
            let label = &engine.labels[id];
            json!([text(&label[0]), text(&label[1]), peak_minute(seconds)])
        })
        .collect();
    Ok(json!({
        "requests": {"columns": ["sampler_name", "transaction_name", "max_rpm"], "rows": items},
        "requests_max_rpm": peak_minute(&requests),
        "transactions_max_rpm": peak_minute(&transactions),
        "requests_bounds": bounds(request_bounds),
        "transactions_bounds": bounds(transaction_bounds),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rolling_minute_matches_range_59_preceding() {
        let s = BTreeMap::from([(0, 5), (59, 1), (60, 7), (119, 2), (200, 3)]);
        // Second 0 leaves the window at 60; 119 still includes 60 but not 59.
        assert_eq!(peak_minute(&s), 9);
        assert_eq!(peak_minute(&BTreeMap::new()), 0);
        assert_eq!(peak_minute(&BTreeMap::from([(-3, 4), (-2, 0)])), 4);
    }
}

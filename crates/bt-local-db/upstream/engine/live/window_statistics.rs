//! Exact response-time histograms for an arbitrary [start_us, end_us) window,
//! reduced from raw rows inside storage. The backend applies the same
//! percentile_cont as before, without transferring every raw request.
use super::*;


#[derive(Default)]
struct Group {
    count: i64,
    failed: i64,
    hist: BTreeMap<i32, u64>,
}

impl Group {
    fn add(&mut self, success: Option<bool>, response_time: Option<i64>) {
        self.count += 1;
        self.failed += i64::from(success == Some(false));
        if let Some(x) = response_time {
            let slot = self.hist.entry(x as i32).or_default();
            *slot += 1;
        }
    }
    fn merge(&mut self, b: Group) {
        self.count += b.count;
        self.failed += b.failed;
        for (x, n) in b.hist {
            let slot = self.hist.entry(x).or_default();
            *slot += n;
        }
    }
}

pub(super) fn query(s: &State, q: &Value) -> Result<Value> {
    let engine = s.engine.as_ref().ok_or("409 shared engine required")?;
    let start = q["start_us"].as_i64().ok_or("400 start_us")?;
    let end = q["end_us"].as_i64().ok_or("400 end_us")?;
    let mut groups = BTreeMap::<(Option<String>, Option<String>), Group>::new();
    match q["source"].as_str() {
        Some("requests") => {
            // Group by series id while scanning, then merge to labels once.
            let mut by_series = HashMap::<usize, Group>::new();
            engine.scan_numeric("requests_raw", start, end, &[0, 1, 6], |r| {
                let series = r[1].unwrap() as usize;
                let success = engine.series.rows[series][2].as_ref().map(|b| b[0] != 0);
                by_series.entry(series).or_default().add(success, r[2]);
            });
            for (series, g) in by_series {
                let row = &engine.series.rows[series];
                groups.entry((text(&row[1]), text(&row[0]))).or_default().merge(g);
            }
        }
        Some("transactions") => {
            engine.scan_projected("transactions", start, end, &[0, 3, 4, 7], |r| {
                groups.entry((text(&r[3]), None)).or_default().add(
                    r[4].as_ref().map(|v| v[0] != 0),
                    r[7].as_ref().map(|v| i32v(v) as i64),
                );
            });
        }
        _ => return Err("400 source".into()),
    }
    let rows: Vec<Value> = groups
        .into_iter()
        .map(|((transaction, sampler), g)| {
            let hist: Vec<Value> = g.hist.into_iter().map(|(x, n)| json!([x, n])).collect();
            json!([transaction, sampler, g.count, g.failed, hist])
        })
        .collect();
    Ok(json!({
        "columns": ["transaction_name", "sampler_name", "count", "failed_count", "histogram"],
        "rows": rows,
        "coverage": {"frontier_us": s.frontier * 1_000_000, "sealed": s.sealed, "gaps": s.gaps, "unknown": s.unknown},
    }))
}

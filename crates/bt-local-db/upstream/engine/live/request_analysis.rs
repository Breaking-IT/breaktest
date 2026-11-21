//! Reduce request drill-downs over numeric columns before crossing the service boundary.
use super::*;
#[derive(Default)]
struct Bucket {
    count: i64,
    failed: i64,
    sums: [i64; 4],
    counts: [i64; 4],
    min: Option<i64>,
    max: Option<i64>,
}
pub(super) fn query(s: &State, q: &Value) -> Result<Value> {
    if matches!(
        q["mode"].as_str(),
        Some("sampler-statistics" | "sampler-counts" | "response-times-by-response-code")
    ) {
        return grouped(s, q);
    }
    let engine = s.engine.as_ref().ok_or("409 shared engine required")?;
    let start = q["start_us"].as_i64().ok_or("400 start")?;
    let end = q["end_us"].as_i64().ok_or("400 end")?;
    let width = q["bucket_us"]
        .as_i64()
        .filter(|w| *w > 0)
        .ok_or("400 bucket")?;
    let mode = q["mode"].as_str().ok_or("400 mode")?;
    if ![
        "scatter",
        "rps",
        "response-size",
        "response-times-over-time",
        "rps-by-response-code",
        "response-times-by-location",
    ]
    .contains(&mode)
    {
        return Err("400 mode".into());
    }
    let sampler = q["sampler"].as_str().ok_or("400 sampler")?;
    let labels: Vec<_> = engine
        .series
        .rows
        .iter()
        .map(|r| {
            let loc = text(&r[4])
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| "Unknown".into());
            let selected = r[0].as_deref() == Some(sampler.as_bytes())
                && q["transaction"]
                    .as_str()
                    .is_none_or(|t| r[1].as_deref() == Some(t.as_bytes()))
                && q["locations"]
                    .as_array()
                    .filter(|a| !a.is_empty())
                    .is_none_or(|a| a.contains(&json!(loc)));
            let ok = r[2].as_deref().map(|b| b[0] != 0);
            let label = if mode == "rps-by-response-code" {
                text(&r[3]).unwrap_or_default()
            } else if mode == "response-times-by-location" {
                loc
            } else {
                String::new()
            };
            (selected, ok, label)
        })
        .collect();
    let columns: &[usize] = match mode {
        "rps" | "rps-by-response-code" => &[0, 1],
        "response-size" => &[0, 1, 3],
        "response-times-by-location" | "scatter" => &[0, 1, 6],
        _ => &[0, 1, 3, 4, 5, 6],
    };
    let mut buckets = BTreeMap::<(i64, String), Bucket>::new();
    let mut points = vec![];
    engine.scan_numeric("requests_raw", start, end, columns, |values| {
        let mut row = [None; 7];
        for (&col, &value) in columns.iter().zip(values) {
            row[col] = value;
        }
        let (selected, ok, label) = &labels[row[1].unwrap() as usize];
        if !selected || (mode == "response-size" && *ok != Some(true)) {
            return;
        }
        if mode == "scatter" {
            points.push((row[0].unwrap(), *ok == Some(true), row[6]));
            return;
        }
        let key = (row[0].unwrap().div_euclid(width) * width, label.clone());
        let b = buckets.entry(key).or_default();
        b.count += 1;
        b.failed += i64::from(*ok == Some(false));
        for (i, col) in [3, 4, 5, 6].iter().enumerate() {
            if let Some(v) = row[*col].filter(|v| *col != 4 || *v >= 0) {
                b.sums[i] += v;
                b.counts[i] += 1;
            }
        }
        if let Some(v) = row[3] {
            b.min = Some(b.min.map_or(v, |x| x.min(v)));
            b.max = Some(b.max.map_or(v, |x| x.max(v)));
        }
    });
    if mode == "scatter" {
        points.sort_by_key(|p| p.0);
        return Ok(
            json!({"ok":points.iter().filter(|p|p.1).map(|p|json!([p.0/1000+946684800000,p.2])).collect::<Vec<_>>(),
            "error":points.iter().filter(|p|!p.1).map(|p|json!([p.0/1000+946684800000,p.2])).collect::<Vec<_>>()}),
        );
    }
    Ok(
        json!({"rows":buckets.into_iter().map(|((t,label),b)|json!([t,label,b.count,b.failed,b.sums,b.counts,b.min,b.max])).collect::<Vec<_>>()}),
    )
}

// Only numeric time/series/response-time columns cross the scan boundary.
// Histograms preserve exact percentiles; counts include null response times.
fn grouped(s: &State, q: &Value) -> Result<Value> {
    let engine = s.engine.as_ref().ok_or("409 shared engine required")?;
    let start = q["start_us"].as_i64().ok_or("400 start")?;
    let end = q["end_us"].as_i64().ok_or("400 end")?;
    let mode = q["mode"].as_str().ok_or("400 mode")?;
    let width = q["bucket_us"]
        .as_i64()
        .filter(|w| *w > 0)
        .ok_or("400 bucket")?;
    let labels: Vec<_> = engine
        .series
        .rows
        .iter()
        .map(|r| {
            let sampler = text(&r[0]);
            let transaction = text(&r[1]);
            let location = text(&r[4])
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| "Unknown".into());
            let selected = q["sampler"]
                .as_str()
                .is_none_or(|v| sampler.as_deref() == Some(v))
                && q["transaction"]
                    .as_str()
                    .is_none_or(|v| transaction.as_deref() == Some(v))
                && q["locations"]
                    .as_array()
                    .filter(|a| !a.is_empty())
                    .is_none_or(|a| a.contains(&json!(location)));
            (
                selected,
                sampler,
                transaction,
                r[2].as_ref().map(|v| v[0] != 0),
                text(&r[3]).unwrap_or_default(),
            )
        })
        .collect();
    #[derive(Default)]
    struct Group {
        count: u64,
        errors: u64,
        success: u64,
        hist: BTreeMap<i64, u64>,
        sum: i128,
        n: u64,
    }
    let mut groups = BTreeMap::<(i64, Option<String>, Option<String>, bool), Group>::new();
    let columns: &[usize] = if mode == "sampler-counts" {
        &[0, 1]
    } else {
        &[0, 1, 6]
    };
    engine.scan_numeric("requests_raw", start, end, columns, |values| {
        let (selected, sampler, transaction, ok, code) = &labels[values[1].unwrap() as usize];
        if !selected || (mode == "sampler-counts" && ok.is_none()) {
            return;
        }
        let key = match mode {
            "sampler-counts" => (
                values[0].unwrap().div_euclid(width) * width,
                sampler.clone(),
                transaction.clone(),
                false,
            ),
            "sampler-statistics" => (0, sampler.clone(), transaction.clone(), false),
            _ => (0, Some(code.clone()), None, *ok == Some(true)),
        };
        let g = groups.entry(key).or_default();
        g.count += 1;
        g.errors += u64::from(*ok == Some(false));
        g.success += u64::from(*ok == Some(true));
        if mode != "sampler-counts"
            && let Some(v) = values[2]
        {
            g.sum += i128::from(v);
            g.n += 1;
            if mode == "sampler-statistics" {
                *g.hist.entry(v).or_default() += 1;
            }
        }
    });
    let rows: Vec<_> = groups
        .into_iter()
        .map(|((t, a, b, ok), g)| match mode {
            "sampler-counts" => json!([t, a, b, g.errors, g.success]),
            "sampler-statistics" => json!([a, b, g.count, g.errors, g.hist]),
            _ => json!([a, ok, g.count, g.sum.to_string(), g.n]),
        })
        .collect();
    let columns = match mode {
        "sampler-counts" => json!([
            "time",
            "sampler_name",
            "transaction_name",
            "errors",
            "success"
        ]),
        "sampler-statistics" => json!([
            "sampler_name",
            "transaction_name",
            "count",
            "errors",
            "histogram"
        ]),
        _ => json!(["response_code", "success", "count", "sum", "n"]),
    };
    Ok(json!({"columns":columns,"rows":rows}))
}

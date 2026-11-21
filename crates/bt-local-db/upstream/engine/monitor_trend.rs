//! Scan each retained hourly block once per multi-scenario dashboard. Detail is
//! only needed for an unaligned first/last hour while that detail is retained.
use super::*;
use std::collections::BTreeSet;
const HOUR: i64 = 3_600_000_000;
const DAY: i64 = 24 * HOUR;
type Key = (String, String);
type ErrorKey = (i64, Option<String>);
type SeriesKey = (i64, Option<String>, Option<String>, Option<String>);
#[derive(Default)]
struct Point {
    sum: f64,
    observations: i64,
    count: i64,
    errors: i64,
    archived: bool,
}
#[derive(Default)]
struct Group {
    series: [BTreeMap<SeriesKey, Point>; 2],
    errors: BTreeMap<ErrorKey, (i64, Option<String>)>,
}
fn periods<'a>(catalog: &'a Value, stream: &str) -> impl Iterator<Item = (&'a String, &'a Value)> {
    catalog["parts"][stream].as_object().into_iter().flatten()
}
fn text_cell(row: &Row, i: usize) -> Option<String> {
    row[i]
        .as_ref()
        .map(|v| String::from_utf8_lossy(v).into_owned())
}
fn integer(row: &Row, i: usize) -> i64 {
    row[i].as_ref().map_or(0, |v| i64v(v))
}
fn foreach(
    tenant: &Path,
    catalog: &Value,
    stream: &str,
    lo: i64,
    hi: i64,
    mut consume: impl FnMut(&Row),
) -> Result<(), String> {
    if lo > hi {
        return Ok(());
    }
    for (key, parts) in periods(catalog, stream) {
        if let Ok(day) = key.parse::<i64>() {
            if day < lo.div_euclid(DAY) || day > hi.div_euclid(DAY) {
                continue;
            }
        } else if key.starts_with("m-") {
            let month = |ts| {
                chrono::DateTime::from_timestamp_micros(ts)
                    .unwrap()
                    .format("m-%Y-%m")
                    .to_string()
            };
            if key < &month(lo) || key > &month(hi) {
                continue;
            }
        }
        for part in parts.as_array().ok_or("invalid monitoring inventory")? {
            let name = part.as_str().ok_or("invalid monitoring segment")?;
            if name.len() != 32 || !name.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err("invalid monitoring segment".into());
            }
            monitor_segments::blocks(
                &tenant.join("segments").join(name),
                Some(lo),
                Some(hi),
                |_, source| {
                    codec::read_stream(source, |row| {
                        if row[0].is_some() && (lo..=hi).contains(&integer(&row, 0)) {
                            consume(&row);
                        }
                    });
                    Ok(())
                },
            )?;
        }
    }
    Ok(())
}
fn add_error(group: &mut Group, time: i64, name: Option<String>, count: i64, code: Option<String>) {
    let e = group
        .errors
        .entry((time.div_euclid(HOUR) * HOUR, name))
        .or_default();
    e.0 += count;
    if code > e.1 {
        e.1 = code;
    }
}
pub(crate) fn query(root: &Path, cid: &str, body: &[u8]) -> Result<Value, String> {
    let q: Value = serde_json::from_slice(body).map_err(|_| "400 trend payload")?;
    let lo = q["start"].as_i64().ok_or("400 trend start")?;
    let hi = q["end"].as_i64().ok_or("400 trend end")?;
    if hi
        .checked_sub(lo)
        .filter(|d| (0..=730 * DAY).contains(d))
        .is_none()
        || chrono::DateTime::from_timestamp_micros(lo).is_none()
        || chrono::DateTime::from_timestamp_micros(hi).is_none()
    {
        return Err("400 trend range".into());
    }
    let names: BTreeSet<&str> = q["names"]
        .as_array()
        .ok_or("400 trend scenarios")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let tenant = root.join(".monitoring").join(cid);
    let lock = File::open(tenant.join(".sweep.lock")).map_err(|_| "404 monitoring dataset")?;
    if lock.lock_shared().is_err() {
        return Err("503 monitoring lock".into());
    }
    let catalog: Value = serde_json::from_reader(
        File::open(tenant.join("native.json")).map_err(|_| "404 native monitoring dataset")?,
    )
    .map_err(|_| "503 monitoring catalog")?;
    if catalog["customer_id"] != cid || catalog["version"] != 2 {
        return Err("409 monitoring catalog identity".into());
    }
    let mut groups = BTreeMap::<Key, Group>::new();
    for (slot, (legacy, live)) in [
        ("requests_aggregated_1h_sm", "hours_requests_raw_sm"),
        ("transactions_aggregated_1h_sm", "hours_transactions_sm"),
    ]
    .into_iter()
    .enumerate()
    {
        for (archived, stream) in [(true, legacy), (false, live)] {
            foreach(&tenant, &catalog, stream, lo, hi, |r| {
                let scenario = text_cell(r, 1).unwrap_or_default();
                if !names.contains(scenario.as_str()) {
                    return;
                }
                let group = text_cell(r, 2);
                let tx = text_cell(r, 3);
                let name = if slot == 1 {
                    tx.clone()
                } else {
                    text_cell(r, 4)
                };
                if name.is_none() && slot == 0 {
                    return;
                }
                let group_key = (scenario.clone(), group.clone().unwrap_or(scenario));
                let p = groups.entry(group_key).or_default().series[slot]
                    .entry((integer(r, 0), name, group, tx))
                    .or_default();
                let i = if slot == 0 { 5 } else { 4 };
                if archived {
                    p.sum = text_cell(r, i).and_then(|s| s.parse().ok()).unwrap_or(0.0);
                    p.observations = 1;
                    let n = if slot == 0 { 8 } else { 5 };
                    p.count = integer(r, n);
                    p.errors = integer(r, n + 1);
                    p.archived = true;
                } else if !p.archived {
                    p.count += integer(r, i + 1);
                    p.errors += integer(r, i + 2);
                    p.sum += integer(r, i + 3) as f64;
                    p.observations += integer(r, i + 4);
                }
            })?;
        }
    }
    let mut edge_hours = BTreeSet::new();
    if lo.rem_euclid(HOUR) != 0 {
        edge_hours.insert(lo.div_euclid(HOUR) * HOUR);
    }
    if hi.rem_euclid(HOUR) != HOUR - 1 {
        edge_hours.insert(hi.div_euclid(HOUR) * HOUR);
    }
    let expired = catalog["expired"]["requests_error_sm"]
        .as_i64()
        .unwrap_or(i64::MIN);
    let mut rounded = false;
    foreach(
        &tenant,
        &catalog,
        "monitor_error_hours",
        lo.div_euclid(HOUR) * HOUR,
        hi,
        |r| {
            let t = integer(r, 0);
            if edge_hours.contains(&t) {
                if t.div_euclid(DAY) >= expired {
                    return;
                }
                rounded = true;
            }
            let scenario = text_cell(r, 1).unwrap_or_default();
            let key = (scenario.clone(), text_cell(r, 2).unwrap_or(scenario));
            if let Some(g) = groups.get_mut(&key) {
                add_error(g, t, text_cell(r, 4), integer(r, 5), text_cell(r, 6));
            }
        },
    )?;
    for t in edge_hours {
        if t.div_euclid(DAY) < expired {
            continue;
        }
        foreach(
            &tenant,
            &catalog,
            "requests_error_sm",
            lo.max(t),
            hi.min(t + HOUR - 1),
            |r| {
                let s = text_cell(r, 1).unwrap_or_default();
                if let Some(g) = groups.get_mut(&(s.clone(), text_cell(r, 4).unwrap_or(s))) {
                    add_error(g, integer(r, 0), text_cell(r, 6), 1, text_cell(r, 7));
                }
            },
        )?;
    }
    let mut result = Vec::new();
    for ((scenario, group), data) in groups {
        let series = data.series.map(|points| {
            if hi - lo > 90 * DAY {
                let mut days = BTreeMap::new();
                for ((t, name, _, _), point) in points {
                    let day = days.entry((t.div_euclid(DAY) * DAY, name)).or_insert((
                        0.,
                        0i64,
                        0i64,
                        f64::INFINITY,
                        f64::NEG_INFINITY,
                    ));
                    let mean = if point.observations > 0 {
                        point.sum / point.observations as f64
                    } else {
                        0.
                    };
                    day.0 += mean * point.count as f64;
                    day.1 += point.count;
                    day.2 += point.errors;
                    day.3 = day.3.min(mean);
                    day.4 = day.4.max(mean);
                }
                return days
                    .into_iter()
                    .map(|((t, name), (sum, count, errors, min, max))| {
                        json!([
                            t,
                            name,
                            if count > 0 { sum / count as f64 } else { 0. },
                            count,
                            errors,
                            min,
                            max
                        ])
                    })
                    .collect();
            }
            points
                .into_iter()
                .map(|((t, n, _, _), p)| {
                    json!([
                        t,
                        n,
                        if p.observations > 0 {
                            p.sum / p.observations as f64
                        } else {
                            0.
                        },
                        p.count,
                        p.errors
                    ])
                })
                .collect::<Vec<_>>()
        });
        let mut buckets = BTreeMap::new();
        for ((t, name), (count, code)) in data.errors {
            let bucket = if hi - lo > 90 * DAY {
                t.div_euclid(DAY) * DAY
            } else {
                t
            };
            let entry = buckets.entry((bucket, name)).or_insert((0, None));
            entry.0 += count;
            if code > entry.1 {
                entry.1 = code;
            }
        }
        let errors: Vec<_> = buckets
            .into_iter()
            .map(|((t, name), (count, code))| json!([t, name, count, code]))
            .collect();
        result.push(json!({"scenario":scenario,"group":group,"series":series,"errors":errors}));
    }
    Ok(json!({"groups":result,"rounded_error_hours":rounded}))
}

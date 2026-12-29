//! The few server metrics that reports, the CLI and limits use, out of all recorded series.
//! The values are those of Studio's charts: see `series` in `apps/studio/src/lib/monitoring.ts`.
use super::{Result, selected};
use serde::Serialize;
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

pub struct Metric {
    pub name: &'static str,
    pub label: &'static str,
    pub unit: &'static str,
}
const fn metric(name: &'static str, label: &'static str, unit: &'static str) -> Metric {
    Metric { name, label, unit }
}
/// Every metric, in the order they are shown.
pub const METRICS: &[Metric] = &[
    metric("cpu", "CPU", "%"),
    metric("memory", "memory", "%"),
    metric("load", "load (1 minute)", ""),
    metric("diskSpace", "disk space used", "%"),
    metric("networkReceived", "network received", "MiB/s"),
    metric("networkSent", "network sent", "MiB/s"),
    // 100% is one core.
    metric("processCpu", "process CPU", "%"),
    metric("processMemory", "process memory", "MiB"),
    metric("appCpu", "application CPU", "%"),
    metric("heap", "JVM heap used", "MiB"),
];
const MIB: f64 = 1_048_576.;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSeries {
    pub machine: String,
    pub metric: &'static str,
    pub label: &'static str,
    /// The network interface, mount or process.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    pub unit: &'static str,
    #[serde(flatten)]
    pub statistics: Statistics,
    /// Seconds between readings.
    pub interval: u64,
    /// (seconds since the start of the run, value). Omitted where only the totals matter.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<(f64, f64)>,
}

/// Over all readings of a run or a part of it. A percentile is the reading that this share of
/// them does not exceed.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Statistics {
    pub min: f64,
    pub avg: f64,
    pub p50: f64,
    pub p75: f64,
    pub p90: f64,
    pub p95: f64,
    pub p99: f64,
    pub max: f64,
}
impl Statistics {
    fn of(mut values: Vec<f64>) -> Self {
        values.sort_by(f64::total_cmp);
        let Some(last) = values.len().checked_sub(1) else {
            return Self::default();
        };
        let at = |percent: usize| values[(percent * values.len()).div_ceil(100).max(1) - 1];
        Self {
            min: values[0],
            avg: values.iter().sum::<f64>() / values.len() as f64,
            p50: at(50),
            p75: at(75),
            p90: at(90),
            p95: at(95),
            p99: at(99),
            max: values[last],
        }
    }
    /// The label and value of a statistic by its name in `monitoring.json`.
    pub fn named(&self, name: &str) -> Option<(&'static str, f64)> {
        Some(match name {
            "min" => ("Minimum", self.min),
            "avg" => ("Average", self.avg),
            "p50" => ("P50", self.p50),
            "p75" => ("P75", self.p75),
            "p90" => ("P90", self.p90),
            "p95" => ("P95", self.p95),
            "p99" => ("P99", self.p99),
            "max" => ("Maximum", self.max),
            _ => return None,
        })
    }
}

type Row = [Value];
/// Counters arrive as text when they exceed what JSON numbers hold exactly.
fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|n| n.is_finite())
}
fn cell(row: &Row, column: usize) -> Option<f64> {
    number(row.get(column + 2)?)
}
/// How much a counter grew. One that restarted says nothing about the interval.
fn growth(before: &Row, row: &Row, column: usize) -> Option<f64> {
    let grown = cell(row, column)? - cell(before, column)?;
    (grown >= 0.).then_some(grown)
}

/// The metrics of one stream: the name, and its value from a row, the one before it and the
/// seconds between them.
type Read = fn(&Row, Option<(&Row, f64)>) -> Option<f64>;
fn metrics(table: &str, metric: &str, labels: &Value) -> &'static [(&'static str, Read)] {
    match (table, metric) {
        ("linux_cpu", _) => &[("cpu", |row, before| {
            let (before, _) = before?;
            let grown = (0..8)
                .map(|i| growth(before, row, i))
                .collect::<Option<Vec<_>>>()?;
            let total: f64 = grown.iter().sum();
            // Idle and I/O wait are not use.
            (total > 0.).then(|| 100. * (total - grown[3] - grown[4]) / total)
        })],
        ("linux_memory", _) => &[("memory", |row, _| {
            let total = cell(row, 0)?;
            (total > 0.).then_some(100. * (total - cell(row, 1)?) / total)
        })],
        ("linux_load", _) => &[("load", |row, _| cell(row, 0))],
        ("linux_filesystem", _) => &[("diskSpace", |row, _| cell(row, 0))],
        ("linux_network", _) => &[
            ("networkReceived", |row, before| {
                let (before, seconds) = before?;
                Some(growth(before, row, 0)? / seconds / MIB)
            }),
            ("networkSent", |row, before| {
                let (before, seconds) = before?;
                Some(growth(before, row, 4)? / seconds / MIB)
            }),
        ],
        ("linux_process", _) => &[
            // Milliseconds of CPU time per second, as a percentage of one core.
            ("processCpu", |row, before| {
                let (before, seconds) = before?;
                Some(growth(before, row, 0)? / seconds / 10.)
            }),
            ("processMemory", |row, _| Some(cell(row, 1)? / MIB)),
        ],
        // Spring Boot reports a fraction, negative while it is unknown.
        ("prometheus", "system_cpu_usage") => &[("cpu", |row, _| {
            cell(row, 0).filter(|n| *n >= 0.).map(|n| n * 100.)
        })],
        ("prometheus", "process_cpu_usage") => &[("appCpu", |row, _| {
            cell(row, 0).filter(|n| *n >= 0.).map(|n| n * 100.)
        })],
        ("prometheus", "jvm_memory_used_bytes") if labels["area"] == "heap" => {
            &[("heap", |row, _| Some(cell(row, 0)? / MIB))]
        }
        _ => &[],
    }
}

const MAX_GAP_INTERVALS: f64 = 1.6;

/// The server metrics of a run between two moments, in seconds since its start. Without
/// monitoring data there are none.
pub fn servers(root: &Path, id: &str, range: Option<[f64; 2]>) -> Result<Vec<ServerSeries>> {
    collect(root, id, range, true)
}

/// Same readings and exact percentiles as servers, without retaining chart points.
pub fn server_statistics(
    root: &Path,
    id: &str,
    range: Option<[f64; 2]>,
) -> Result<Vec<ServerSeries>> {
    collect(root, id, range, false)
}

fn collect(
    root: &Path,
    id: &str,
    range: Option<[f64; 2]>,
    with_points: bool,
) -> Result<Vec<ServerSeries>> {
    let catalog = selected(root, id, Some(&[]))?;
    let Some(entries) = catalog["data"]["catalog"].as_array() else {
        return Ok(vec![]);
    };
    let entries: Vec<_> = entries
        .iter()
        .filter_map(|row| {
            let d = &row[2];
            let table = d["table"].as_str()?;
            let read = metrics(table, d["fields"][0]["metric"].as_str()?, &d["labels"]);
            (!read.is_empty()).then_some((table, row[1].as_str()?, d, read))
        })
        .collect();
    if entries.is_empty() {
        return Ok(vec![]);
    }
    let streams: Vec<_> = entries
        .iter()
        .map(|(table, id, ..)| format!("{table}/{id}"))
        .collect();
    // Fetch enough history to compute the first rate, even after a late poll.
    // A previous sample further away is rejected by the gap check below.
    let read_range = range.map(|[from, to]| {
        let interval = entries
            .iter()
            .map(|(_, _, d, _)| d["interval"].as_u64().unwrap_or(5))
            .max()
            .unwrap_or(5);
        [from - interval as f64 * MAX_GAP_INTERVALS, to]
    });
    let snapshot = super::selected_range(root, id, Some(&streams), read_range, None)?;
    let origin = snapshot["origin"].as_f64().unwrap_or_default();
    let mut rows = BTreeMap::<(&str, &str), Vec<&Row>>::new();
    for (table, _) in super::TABLES {
        for row in snapshot["data"][table].as_array().into_iter().flatten() {
            if let Some(row) = row.as_array()
                && let Some(stream) = row.get(1).and_then(Value::as_str)
            {
                rows.entry((table, stream)).or_default().push(row);
            }
        }
    }
    let mut outages = BTreeMap::<&str, Vec<f64>>::new();
    for event in snapshot["data"]["events"].as_array().into_iter().flatten() {
        if event[2]["available"] == false
            && let (Some(time), Some(machine)) = (event[0].as_f64(), event[1].as_str())
        {
            outages.entry(machine).or_default().push(time);
        }
    }
    type Key<'a> = (&'a str, usize, Option<&'a str>);
    type Source<'a> = (u64, Read, &'a [&'a Row]);
    let mut sources = BTreeMap::<Key, Vec<Source>>::new();
    for (table, stream, d, read) in &entries {
        let machine = d["target"].as_str().unwrap_or_default();
        let interval = d["interval"].as_u64().unwrap_or(5);
        let device = (*table != "prometheus")
            .then(|| d["labels"].as_object()?.values().next()?.as_str())
            .flatten();
        for (metric, value) in *read {
            let order = METRICS.iter().position(|m| m.name == *metric);
            let samples = rows
                .get(&(*table, *stream))
                .map(Vec::as_slice)
                .unwrap_or_default();
            sources
                .entry((machine, order.unwrap_or_default(), device))
                .or_default()
                .push((interval, *value, samples));
        }
    }
    let mut result = Vec::new();
    for ((machine, order, device), inputs) in sources {
        let interval = inputs[0].0;
        // Only a single, strictly ordered source can bypass timestamp pooling.
        // Heap pools and duplicate polls must still be summed before ranking.
        // Stay in the range of exact integers for the f64 timestamp conversion below.
        let direct = !with_points
            && inputs.len() == 1
            && inputs[0].2.windows(2).all(|pair| {
                let times = (pair[0][0].as_i64(), pair[1][0].as_i64());
                matches!(times, (Some(a), Some(b)) if a < b && b <= (1_i64 << 53) && a >= 0)
            });
        let mut pooled = BTreeMap::<i64, f64>::new();
        let mut values = Vec::new();
        let in_range = |t: i64| {
            let time = (t as f64 - origin) / 1000.;
            range
                .is_none_or(|[from, to]| time >= from && time <= to)
                .then_some(time)
        };
        for (interval, value, samples) in inputs {
            let mut before: Option<(&Row, f64)> = None;
            for &row in samples {
                let Some(time) = row[0].as_f64() else {
                    continue;
                };
                // No reading spans a gap in the collection.
                let previous = before.and_then(|(last, at)| {
                    let seconds = (time - at) / 1000.;
                    let missed = seconds <= 0.
                        || seconds > interval as f64 * MAX_GAP_INTERVALS
                        || outages
                            .get(machine)
                            .is_some_and(|o| o.iter().any(|e| *e > at && *e <= time));
                    (!missed).then_some((last, seconds))
                });
                before = Some((row, time));
                if let Some(value) = value(row, previous) {
                    if direct {
                        if in_range(time as i64).is_some() {
                            // Match the first addition to a zero-initialized bucket, even for -0.0.
                            values.push(0.0 + value);
                        }
                    } else {
                        *pooled.entry(time as i64).or_default() += value;
                    }
                }
            }
        }
        let mut points = Vec::new();
        for (t, value) in pooled {
            if let Some(time) = in_range(t) {
                values.push(value);
                if with_points {
                    points.push((time, value));
                }
            }
        }
        let metric = &METRICS[order];
        if !values.is_empty() {
            result.push(ServerSeries {
                machine: machine.to_owned(),
                metric: metric.name,
                label: metric.label,
                device: device.map(str::to_owned),
                unit: metric.unit,
                statistics: Statistics::of(values),
                interval,
                points,
            });
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitoring::{Store, fields};
    use serde_json::json;

    fn catalog(id: &str, table: &str, metric: &str, labels: Value) -> Value {
        let fields: Vec<_> = fields(table)
            .unwrap()
            .iter()
            .map(|column| {
                let metric = if table == "prometheus" {
                    metric
                } else {
                    column
                };
                json!({"metric":metric,"column":column,"kind":"gauge","unit":""})
            })
            .collect();
        json!([0,id,{"target":"web","table":table,"source":"ssh","instance":"","interval":5,"labels":labels,"fields":fields}])
    }

    #[test]
    fn percentiles_are_readings() {
        let points = |n: u32| (1..=n).rev().map(f64::from).collect::<Vec<_>>();
        let s = Statistics::of(points(200));
        assert_eq!((s.min, s.avg, s.max), (1., 100.5, 200.));
        assert_eq!(
            (s.p50, s.p75, s.p90, s.p95, s.p99),
            (100., 150., 180., 190., 198.)
        );
        let s = Statistics::of(points(1));
        assert_eq!((s.min, s.p50, s.p99), (1., 1., 1.));
        assert_eq!(s.named("p95"), Some(("P95", 1.)));
        assert_eq!(s.named("p42"), None);
    }

    #[test]
    fn statistics_pool_duplicate_live_timestamps_before_ranking() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("run");
        std::fs::create_dir(&dir).unwrap();
        let store = Store::create(&dir, 0).unwrap();
        store
            .publish(&json!({
                "catalog": [catalog("a","prometheus","system_cpu_usage",json!({}))],
                "prometheus": [[2000,"a",0.125],[1000,"a",0.5],[2000,"a",0.25]]
            }))
            .unwrap();
        let summary = server_statistics(tmp.path(), "run", None).unwrap();
        assert_eq!(summary.len(), 1);
        assert_eq!(summary[0].statistics.p50, 37.5);
        assert_eq!(summary[0].statistics.avg, 43.75);
        assert!(summary[0].points.is_empty());
    }

    #[test]
    fn rates_skip_outages_and_restarts_and_gauges_do_not() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("run");
        std::fs::create_dir(&dir).unwrap();
        assert!(servers(tmp.path(), "run", None).unwrap().is_empty());
        let store = Store::create(&dir, 1000).unwrap();
        store
            .append(
                "catalog",
                &[
                    catalog("c", "linux_cpu", "", json!({})),
                    catalog("m", "linux_memory", "", json!({})),
                    catalog("n", "linux_network", "", json!({"interface":"eth0"})),
                    catalog(
                        "a",
                        "prometheus",
                        "jvm_memory_used_bytes",
                        json!({"area":"heap","id":"Eden"}),
                    ),
                    catalog(
                        "b",
                        "prometheus",
                        "jvm_memory_used_bytes",
                        json!({"area":"heap","id":"Old"}),
                    ),
                    catalog(
                        "x",
                        "prometheus",
                        "jvm_memory_used_bytes",
                        json!({"area":"nonheap","id":"Code"}),
                    ),
                    catalog("u", "prometheus", "system_cpu_usage", json!({})),
                ],
            )
            .unwrap();
        let mib = MIB as u64;
        // 5 s apart. A failed poll at 13 s, and the counters restart before 21 s.
        let cpu = |t: u64, user: u64, idle: u64| json!([t, "c", user, 0, 0, idle, 0, 0, 0, 0]);
        store
            .append(
                "linux_cpu",
                &[
                    cpu(1000, 0, 0),
                    cpu(6000, 25, 75),
                    cpu(11000, 100, 100),
                    cpu(16000, 200, 100),
                    cpu(21000, 1, 1),
                ],
            )
            .unwrap();
        store
            .append(
                "events",
                &[json!([13000,"web",{"message":"timeout","available":false}])],
            )
            .unwrap();
        let network = |t: u64, sent: u64| json!([t, "n", 0, 0, 0, 0, sent, 0, 0, 0]);
        store
            .append(
                "linux_network",
                &[
                    network(1000, 0),
                    network(6000, 10 * mib),
                    network(26000, 90 * mib),
                ],
            )
            .unwrap();
        store
            .append(
                "linux_memory",
                &[
                    json!([1000, "m", 100, 60, 0, 0, 0, 0]),
                    json!([26000, "m", 100, 20, 0, 0, 0, 0]),
                ],
            )
            .unwrap();
        store
            .append(
                "prometheus",
                &[
                    json!([1000, "a", MIB]),
                    json!([1000, "b", 2. * MIB]),
                    json!([1000, "x", 9. * MIB]),
                    json!([1000, "u", 0.5]),
                    json!([6000, "u", -1.0]),
                ],
            )
            .unwrap();
        store.seal().unwrap();

        for range in [
            None,
            Some([5., 15.]),
            Some([24.999, 25.]),
            Some([90., 100.]),
        ] {
            let mut expected = servers(tmp.path(), "run", range).unwrap();
            for s in &mut expected {
                s.points.clear();
            }
            let stats = server_statistics(tmp.path(), "run", range).unwrap();
            assert_eq!(json!(stats), json!(expected));
            assert!(stats.iter().all(|s| s.points.capacity() == 0));
        }
        let all = servers(tmp.path(), "run", None).unwrap();
        let of = |metric: &str| {
            all.iter()
                .filter(|s| s.metric == metric)
                .collect::<Vec<_>>()
        };
        assert_eq!(of("memory")[0].points, [(0., 40.), (25., 80.)]);
        assert_eq!(
            (
                of("memory")[0].statistics.avg,
                of("memory")[0].statistics.max
            ),
            (60., 80.)
        );
        let sent = of("networkSent")[0];
        assert_eq!(sent.device.as_deref(), Some("eth0"));
        assert_eq!(sent.points, [(5., 2.)]);
        assert_eq!(of("heap").len(), 1);
        assert_eq!(of("heap")[0].points, [(0., 3.)]);
        // SSH and Spring Boot agree on what this is, so one machine has one line.
        let cpu = of("cpu");
        assert_eq!(cpu.len(), 1);
        assert_eq!(cpu[0].points, [(0., 50.), (5., 25.), (10., 75.)]);

        // The first point needs its predecessor, the upper edge is inclusive,
        // and the outage prevents a rate at 15 seconds.
        let edge = servers(tmp.path(), "run", Some([5., 15.])).unwrap();
        let cpu = edge.iter().find(|s| s.metric == "cpu").unwrap();
        assert_eq!(cpu.points, [(5., 25.), (10., 75.)]);
        let last = servers(tmp.path(), "run", Some([24.999, 25.])).unwrap();
        assert_eq!(last[0].points, [(25., 80.)]);
        let part = servers(tmp.path(), "run", Some([8., 12.])).unwrap();
        assert_eq!(part.len(), 1);
        assert_eq!((part[0].metric, part[0].statistics.avg), ("cpu", 75.));
    }
}

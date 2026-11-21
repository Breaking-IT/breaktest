//! On-demand buckets for historical JVM and load-generator charts.
use super::*;
use bigdecimal::BigDecimal;
use num_traits::ToPrimitive;

const JVM_COLUMNS: &[usize] = &[0, 2, 3, 4, 5, 6, 7];
const HARDWARE_COLUMNS: &[usize] = &[0, 2, 5, 11, 13, 15, 16, 17, 20];

pub(super) fn supports(table: &str) -> bool {
    matches!(table, "runtime_chart_buckets" | "hardware_chart_buckets")
}

pub(super) fn plan(engine: &storage::live::LiveFiles, q: &Value) -> Result<read::Deferred> {
    let start = q["start_us"].as_i64().ok_or("400 start_us")?;
    let end = q["end_us"].as_i64().ok_or("400 end_us")?;
    let width = q["bucket_us"]
        .as_i64()
        .filter(|&w| w > 0)
        .ok_or("400 bucket_us")?;
    let origin = q["bucket_origin_us"]
        .as_i64()
        .ok_or("400 bucket_origin_us")?;
    if start < 0 || end <= start || end > MAX_SECONDS * 1_000_000 || width > 86_400_000_000 {
        return Err("400 query range".into());
    }
    let window = Window {
        start,
        end,
        width,
        origin,
    };
    let comparison = q["comparison"] == true;
    if q["table"] == "runtime_chart_buckets" {
        let history = q["gc_start_us"]
            .as_i64()
            .filter(|&t| t >= 0)
            .ok_or("400 gc_start_us")?;
        let plan = engine.plan_projected("runtime_metrics", history.min(start), end, JVM_COLUMNS);
        return Ok(Box::new(move || jvm(window, history, comparison, plan)));
    }
    let first = q["samples_start_us"]
        .as_i64()
        .ok_or("400 samples_start_us")?;
    let last = q["samples_end_us"].as_i64().ok_or("400 samples_end_us")?;
    if first < 0 || last <= first || last > MAX_SECONDS * 1_000_000 {
        return Err("400 sample range".into());
    }
    let plan = engine.plan_projected("load_generator_metrics", first, last, HARDWARE_COLUMNS);
    Ok(Box::new(move || {
        hardware(window, first, last, comparison, plan)
    }))
}

#[derive(Clone, Copy)]
struct Window {
    start: i64,
    end: i64,
    width: i64,
    origin: i64,
}

impl Window {
    fn bucket(self, t: i64) -> i64 {
        let delta = i128::from(t) - i128::from(self.origin);
        i64::try_from(i128::from(t) - delta.rem_euclid(i128::from(self.width))).unwrap()
    }
}

fn str_cell(value: Option<&[u8]>) -> Option<&str> {
    value.map(|b| std::str::from_utf8(b).unwrap())
}
fn number(value: Option<&[u8]>) -> Option<f64> {
    value
        .map(|b| f64::from_be_bytes(b.try_into().unwrap()))
        .filter(|x| x.is_finite())
}
fn series<'a>(
    node: Option<&'a [u8]>,
    place: Option<&'a [u8]>,
    runtime: Option<&'a [u8]>,
) -> &'a str {
    str_cell(node)
        .filter(|s| !s.is_empty())
        .or_else(|| str_cell(place).filter(|s| !s.is_empty()))
        .or_else(|| str_cell(runtime).filter(|s| !s.is_empty()))
        .unwrap_or("runtime")
}

#[derive(Default)]
struct Mean {
    sum: f64,
    correction: f64,
    count: u64,
}

impl Mean {
    fn add(&mut self, x: Option<f64>) {
        let Some(x) = x else { return };
        let next = self.sum + x;
        self.correction += if self.sum.abs() >= x.abs() {
            (self.sum - next) + x
        } else {
            (x - next) + self.sum
        };
        self.sum = next;
        self.count += 1;
    }
    fn value(&self) -> std::result::Result<Option<f64>, ()> {
        if self.count == 0 {
            return Ok(None);
        }
        let mean = (self.sum + self.correction) / self.count as f64;
        if mean.is_finite() {
            Ok(Some(mean))
        } else {
            Err(())
        }
    }
}

#[derive(Default)]
struct Names {
    index: HashMap<String, usize>,
    names: Vec<String>,
}

impl Names {
    fn id(&mut self, name: &str) -> usize {
        if let Some(&id) = self.index.get(name) {
            return id;
        }
        let id = self.names.len();
        self.index.insert(name.into(), id);
        self.names.push(name.into());
        id
    }
}

type Counters = [Option<f64>; 2];

struct Runtime {
    window: Window,
    history: i64,
    comparison: bool,
    generators: Names,
    metrics: Names,
    buckets: HashMap<(i64, usize, usize), Mean>,
    units: BTreeMap<usize, String>,
    mixed_units: bool,
    counters: BTreeMap<(usize, i64), Counters>,
    prefix: HashMap<usize, (i64, Counters)>,
}

fn merge(target: &mut Counters, values: Counters) {
    for (slot, value) in target.iter_mut().zip(values) {
        if let Some(x) = value {
            *slot = Some(slot.map_or(x, |old| old.max(x)));
        }
    }
}

impl Runtime {
    fn add(
        &mut self,
        bucket: i64,
        generator: usize,
        metric: usize,
        value: Option<f64>,
        unit: &str,
    ) {
        let saved = self.units.entry(metric).or_insert_with(|| unit.into());
        if saved != unit {
            if self.comparison {
                if unit > saved.as_str() {
                    saved.clear();
                    saved.push_str(unit);
                }
            } else {
                // The legacy summary chooses labels according to row order.
                // Preserve that behavior for runs that changed a metric's unit.
                self.mixed_units = true;
            }
        }
        self.buckets
            .entry((bucket, generator, metric))
            .or_default()
            .add(value);
    }

    fn gc(&mut self, time: i64, generator: usize, values: Counters) {
        if time < self.history || values == [None, None] {
            return;
        }
        if time >= self.window.start {
            merge(self.counters.entry((generator, time)).or_default(), values);
        } else {
            let prior = self.prefix.entry(generator).or_insert((time, [None, None]));
            if time > prior.0 {
                *prior = (time, [None, None]);
            }
            if time == prior.0 {
                merge(&mut prior.1, values);
            }
        }
    }

    fn finish(mut self) -> Result<Value> {
        let mut rows = vec![];
        if self.mixed_units {
            return Ok(json!({"fallback":true}));
        }
        for ((time, generator, metric), entry) in self.buckets {
            let Ok(value) = entry.value() else {
                return Ok(json!({"fallback":true}));
            };
            rows.push((
                false,
                time,
                self.metrics.names[metric].as_str(),
                self.generators.names[generator].as_str(),
                value,
            ));
        }
        let mut deltas = BTreeMap::<(i64, usize), (f64, f64)>::new();
        for ((generator, t), values) in self.counters {
            let prior = self.prefix.insert(generator, (t, values));
            if let Some((_, [Some(duration), Some(count)])) = prior
                && let [Some(d), Some(c)] = values
                && d >= duration
                && c >= count
            {
                let total = deltas
                    .entry((self.window.bucket(t), generator))
                    .or_default();
                total.0 += d - duration;
                total.1 += c - count;
            }
        }
        let mut units: BTreeMap<_, _> = self
            .units
            .into_iter()
            .map(|(id, unit)| (self.metrics.names[id].as_str(), unit))
            .collect();
        for ((t, generator), (duration, count)) in deltas {
            let name = self.generators.names[generator].as_str();
            rows.push((
                true,
                t,
                "jvm_gc_avg_duration_ms",
                name,
                (count != 0.).then(|| duration / count),
            ));
            rows.push((true, t, "jvm_gc_collections", name, Some(count)));
            units.insert("jvm_gc_avg_duration_ms", "ms".into());
            units.insert("jvm_gc_collections", "count".into());
        }
        rows.sort_unstable_by(|a, b| (a.0, a.1, a.2, a.3).cmp(&(b.0, b.1, b.2, b.3)));
        let rows: Vec<_> = rows
            .into_iter()
            .map(|(_, t, m, g, v)| (t, m, g, v))
            .collect();
        Ok(json!({"rows":rows,"metric_units":units}))
    }
}

fn jvm(
    window: Window,
    history: i64,
    comparison: bool,
    plan: storage::live::ScanPlan,
) -> Result<Value> {
    let mut state = Runtime {
        window,
        history,
        comparison,
        generators: Names::default(),
        metrics: Names::default(),
        buckets: HashMap::new(),
        units: BTreeMap::new(),
        mixed_units: false,
        counters: BTreeMap::new(),
        prefix: HashMap::new(),
    };
    let canonical = codec::jvm::METRICS.map(|(name, unit)| {
        (
            state.metrics.id(str_cell(Some(name)).unwrap()),
            str_cell(Some(unit)).unwrap(),
        )
    });
    plan.scan_jvm(|row| match row {
        codec::JvmRow::Packed(t, place, node, cells) => {
            let g = state.generators.id(series(node, place, Some(b"jmeter")));
            let values = cells.map(number);
            if t >= window.start {
                let bucket = window.bucket(t);
                for (i, cell) in cells.iter().enumerate() {
                    if cell.is_some() {
                        let (m, unit) = canonical[i];
                        state.add(bucket, g, m, values[i], unit);
                    }
                }
            }
            state.gc(t, g, [values[7], values[6]]);
        }
        codec::JvmRow::Named(row) => {
            let cell = |i: usize| row[i].as_deref();
            let time = int64(&row[0]);
            let metric = str_cell(cell(5)).unwrap_or("");
            if comparison && metric.is_empty() {
                return;
            }
            let value = number(cell(6));
            let g = state.generators.id(series(cell(3), cell(2), cell(4)));
            if time >= window.start {
                let m = state.metrics.id(metric);
                state.add(
                    window.bucket(time),
                    g,
                    m,
                    value,
                    str_cell(cell(7)).unwrap_or(""),
                );
            }
            match metric {
                "jvm_gc_time_ms" => state.gc(time, g, [value, None]),
                "jvm_gc_count" => state.gc(time, g, [None, value]),
                _ => (),
            }
        }
    });
    state.finish()
}

fn hardware(
    window: Window,
    first: i64,
    last: i64,
    comparison: bool,
    plan: storage::live::ScanPlan,
) -> Result<Value> {
    let mut specs = BTreeMap::<String, (i64, f64, f64)>::new();
    let mut buckets = BTreeMap::<(i64, String), [(BigDecimal, u64); 4]>::new();
    let mut seen = false;
    plan.scan(first, last, |r| {
        if r[5].as_deref() != Some(b"agent") {
            return;
        }
        seen = true;
        let mut n = str_cell(r[2].as_deref()).unwrap_or("");
        if comparison && n.is_empty() {
            n = "loadgenerator";
        }
        let time = int64(&r[0]);
        if let (Some(cpu), Some(memory)) = (number(r[13].as_deref()), number(r[15].as_deref()))
            && specs.get(n).is_none_or(|old| old.0 <= time)
        {
            specs.insert(n.into(), (time, cpu, memory));
        }
        if time < window.start || time >= window.end {
            return;
        }
        let bucket = buckets.entry((window.bucket(time), n.into())).or_default();
        for ((sum, count), i) in bucket.iter_mut().zip([11, 17, 16, 20]) {
            if let Some(decimal) = number(r[i].as_deref())
                .and_then(serde_json::Number::from_f64)
                .and_then(|v| v.to_string().parse::<BigDecimal>().ok())
            {
                *sum += decimal;
                *count += 1;
            }
        }
    });
    let mut rows = Vec::with_capacity(buckets.len());
    for ((time, name), means) in buckets {
        let [cpu, memory, used, network] = means.map(|(sum, n)| {
            if n == 0 {
                None
            } else if comparison {
                (sum / BigDecimal::from(n)).to_f64()
            } else {
                Some(sum.to_f64().unwrap_or(0.) / n as f64)
            }
        });
        rows.push((time, name, cpu, memory, used, network));
    }
    let specs: BTreeMap<_, _> = specs
        .into_iter()
        .map(|(name, (_, cpu, memory))| (name, json!({"cpu_count":cpu,"memory_total_mb":memory})))
        .collect();
    Ok(json!({"rows":rows,"specs":specs,"seen":seen}))
}

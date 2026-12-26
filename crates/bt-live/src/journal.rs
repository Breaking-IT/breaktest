//! What is needed to follow a load run from the middle: by a Studio whose interface lost its
//! state, or by one that did not start the run and asks the engine for it.
//!
//! A journal is bounded: the last minute of ticks as reported and older ones merged into wider
//! intervals, as the interface keeps them (`compactLiveTicks` in `live-chart.ts`), without
//! samples; the latest errors and log lines; and the events that change the run's state.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

/// Ticks of one source above which older ones are merged, and those kept as reported.
const MAX_TICKS: usize = 720;
const RECENT_TICKS: usize = 60;
const MAX_ERRORS: usize = 20;
/// As many log lines as the interface shows.
const MAX_LOG: usize = 500;

#[derive(Default)]
pub struct Journal(Mutex<Slot>);

#[derive(Default)]
struct Slot {
    run: Option<Record>,
    /// The controller's last answer about a test's flows, which name the stages of its run.
    plan: Option<Value>,
}

/// Numbers the events across runs, so that one read with the journal is not applied twice.
static SEQUENCE: AtomicU64 = AtomicU64::new(1);

#[derive(Serialize, Deserialize)]
struct Record {
    path: String,
    test: String,
    name: String,
    description: String,
    /// The last event in this journal; later ones reach the interface as they are emitted.
    seq: u64,
    entries: Vec<Entry>,
    /// Engine time of the first measurement, which starts the charts' clock.
    origin: Option<f64>,
    /// By generator; an own engine's under the empty name.
    ticks: BTreeMap<String, Vec<Tick>>,
    /// The latest state of each generator.
    items: BTreeMap<String, Value>,
    /// The latest errors, the newest first.
    errors: Vec<Value>,
    #[serde(skip)]
    start_ms: Option<f64>,
    #[serde(skip)]
    series: HashMap<Series, Arc<Series>>,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    at: u64,
    #[serde(flatten)]
    what: What,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum What {
    Event(Value),
    Line(String),
}

impl Entry {
    fn kind(&self) -> &str {
        match &self.what {
            What::Event(event) => event["type"].as_str().unwrap_or_default(),
            What::Line(_) => "line",
        }
    }
    fn is_log(&self) -> bool {
        matches!(self.kind(), "line" | "phase" | "diagnostic" | "monitorLog")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct Series {
    kind: String,
    name: String,
    parent: Option<String>,
}

/// A reporting interval. `rest` holds what is not added up: the clock and the run's totals.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Tick {
    at: u64,
    seconds: f64,
    #[serde(flatten)]
    rest: Map<String, Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sent_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    received_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    resources: Map<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    error_types: BTreeMap<String, u64>,
    rows: Vec<Row>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    #[serde(flatten)]
    series: Arc<Series>,
    count: u64,
    errors: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    avg_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    min_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    p50_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    p95_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    p99_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    latency_bins: Option<Vec<(f64, u64)>>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

impl Journal {
    /// Starts the journal of a run. One that is under way is kept: a second start is refused.
    pub fn begin(&self, path: &str, test: &str, name: &str, description: &str) {
        let mut slot = self.0.lock().unwrap();
        if slot.run.is_some() {
            return;
        }
        let mut record = Record {
            path: path.into(),
            test: test.into(),
            name: name.into(),
            description: description.into(),
            seq: 0,
            entries: Vec::new(),
            origin: None,
            ticks: BTreeMap::new(),
            items: BTreeMap::new(),
            errors: Vec::new(),
            start_ms: None,
            series: HashMap::new(),
        };
        if let Some(plan) = &slot.plan
            && plan["path"] == path
            && plan["test"] == test
        {
            record.push(now(), What::Event(plan.clone()));
        }
        slot.run = Some(record);
    }

    pub fn end(&self) {
        self.0.lock().unwrap().run = None;
    }

    /// Keeps what a reattached interface needs of `event`, and numbers it (`seq`) before it is
    /// emitted. Outside a run nothing is numbered.
    pub fn event(&self, event: &mut Value) {
        let mut slot = self.0.lock().unwrap();
        if let Some(record) = &mut slot.run {
            event["seq"] = record.next().into();
            record.event(event, now());
        } else if event["type"] == "plan" {
            slot.plan = Some(event.clone());
        }
    }

    /// As `event`, for one that is passed on without a number.
    pub fn keep(&self, event: &Value) {
        if let Some(record) = &mut self.0.lock().unwrap().run {
            record.next();
            record.event(event, now());
        }
    }

    /// The payload of a log line, which the run's journal keeps.
    pub fn line(&self, line: String) -> Value {
        match &mut self.0.lock().unwrap().run {
            Some(record) => {
                record.push(now(), What::Line(line.clone()));
                json!({"seq": record.next(), "line": line})
            }
            None => json!({"line": line}),
        }
    }

    /// Whether the run got past its preparation; a start the controller refuses did not.
    pub fn prepared(&self) -> bool {
        let slot = self.0.lock().unwrap();
        slot.run
            .as_ref()
            .is_some_and(|record| record.entries.iter().any(|e| e.kind() == "running"))
    }

    /// Takes over the run another process keeps, as its `read` gave it, for the project at
    /// `path`. Its events are numbered here from now on.
    pub fn adopt(&self, run: Value, path: &str) -> Result<(), String> {
        let mut record: Record = serde_json::from_value(run).map_err(|e| e.to_string())?;
        path.clone_into(&mut record.path);
        record.start_ms = record.entries.iter().find_map(|entry| match &entry.what {
            What::Event(event) if event["type"] == "runClock" => event["startMs"].as_f64(),
            _ => None,
        });
        record.next();
        self.0.lock().unwrap().run = Some(record);
        Ok(())
    }

    /// The stored run under way whose results were not reported as saved yet.
    pub fn unsaved(&self) -> Option<String> {
        let slot = self.0.lock().unwrap();
        let entries = &slot.run.as_ref()?.entries;
        let id = |kind: &str| {
            entries.iter().find_map(|entry| match &entry.what {
                What::Event(event) if event["type"] == kind => event["id"].as_str(),
                _ => None,
            })
        };
        match id("savedRun") {
            Some(_) => None,
            None => id("runCreated").map(str::to_owned),
        }
    }

    /// The run under way as JSON, or `null`.
    pub fn read(&self) -> Result<String, String> {
        serde_json::to_string(&self.0.lock().unwrap().run).map_err(|e| e.to_string())
    }
}

impl Record {
    fn next(&mut self) -> u64 {
        self.seq = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        self.seq
    }

    fn push(&mut self, at: u64, what: What) {
        self.entries.push(Entry { at, what });
        // Nearly every push past the limit is one line too many, the oldest of which is near
        // the start.
        if self.entries.len() > MAX_LOG
            && self.entries.iter().filter(|e| e.is_log()).count() > MAX_LOG
            && let Some(oldest) = self.entries.iter().position(Entry::is_log)
        {
            self.entries.remove(oldest);
        }
    }

    fn event(&mut self, event: &Value, at: u64) {
        let kind = event["type"].as_str().unwrap_or_default();
        match kind {
            "tick" => return self.tick("", event, at),
            "progress" => {
                let Some(id) = event["item"]["id"].as_str() else {
                    return;
                };
                self.items.insert(id.to_owned(), event["item"].clone());
                if event["tick"].is_object() {
                    self.tick(id, &event["tick"], at);
                }
                return;
            }
            "rawPoints" => {
                // An own engine's first sample precedes its first tick.
                if let (None, Some(start)) = (self.origin, self.start_ms) {
                    self.origin = event["rows"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .flat_map(|row| row["points"].as_array().into_iter().flatten())
                        .filter_map(|point| point[0].as_f64())
                        .reduce(f64::min)
                        .map(|first| (first - start) / 1000.0);
                }
                return;
            }
            "runClock" => self.start_ms = event["startMs"].as_f64(),
            // Only the latest of these counts.
            "plan" | "startup" | "state" => self.entries.retain(|e| e.kind() != kind),
            "reconnecting" | "recovered" => self
                .entries
                .retain(|e| !matches!(e.kind(), "reconnecting" | "recovered")),
            // The first starts the clock, the last is under way.
            "stage" => {
                let mut stages = 0;
                self.entries.retain(|e| {
                    stages += usize::from(e.kind() == "stage");
                    e.kind() != "stage" || stages == 1
                });
            }
            "engine" | "phase" | "diagnostic" | "runCreated" | "workloadStarted" | "stopping"
            | "paused" | "resumed" | "savedRun" | "summary" | "ready" | "running" | "degraded"
            | "monitorLog" => {}
            _ => return,
        }
        self.push(at, What::Event(event.clone()));
    }

    fn tick(&mut self, source: &str, event: &Value, at: u64) {
        let (Some(fields), Some(seconds)) = (event.as_object(), event["seconds"].as_f64()) else {
            return;
        };
        let rows = event["rows"].as_array().map_or(&[][..], Vec::as_slice);
        if let Some(found) = event["recentErrors"].as_array().filter(|e| !e.is_empty()) {
            self.errors.extend(found.iter().cloned());
            self.errors
                .sort_by_key(|e| std::cmp::Reverse(e["endMs"].as_i64()));
            self.errors.truncate(MAX_ERRORS);
        }
        // Before the first user there is nothing to chart (`addTick` in App.svelte).
        let idle = |key: &str| event[key].as_f64().unwrap_or_default() == 0.0;
        if self.origin.is_none()
            && event["finished"] != true
            && rows.is_empty()
            && ["users", "requests", "errors"].into_iter().all(idle)
        {
            return;
        }
        self.origin.get_or_insert(seconds);
        let rows = rows
            .iter()
            .map(|row| {
                let text = |key: &str| row[key].as_str().map(str::to_owned);
                let series = Series {
                    kind: text("kind").unwrap_or_default(),
                    name: text("name").unwrap_or_default(),
                    parent: text("parent"),
                };
                let shared = self
                    .series
                    .entry(series)
                    .or_insert_with_key(|series| Arc::new(series.clone()));
                Row {
                    series: shared.clone(),
                    count: row["count"].as_u64().unwrap_or_default(),
                    errors: row["errors"].as_u64().unwrap_or_default(),
                    avg_ms: row["avgMs"].as_f64(),
                    min_ms: row["minMs"].as_f64(),
                    max_ms: row["maxMs"].as_f64(),
                    p50_ms: row["p50Ms"].as_f64(),
                    p95_ms: row["p95Ms"].as_f64(),
                    p99_ms: row["p99Ms"].as_f64(),
                    latency_bins: row["latencyBins"].as_array().map(|bins| {
                        bins.iter()
                            .filter_map(|bin| Some((bin[0].as_f64()?, bin[1].as_u64()?)))
                            .collect()
                    }),
                }
            })
            .collect();
        let tick = Tick {
            at,
            seconds,
            rest: fields
                .iter()
                .filter(|(key, _)| {
                    !matches!(
                        key.as_str(),
                        "seq"
                            | "seconds"
                            | "rows"
                            | "recentErrors"
                            | "sentBytes"
                            | "receivedBytes"
                            | "resources"
                            | "errorTypes"
                    )
                })
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
            sent_bytes: event["sentBytes"].as_u64(),
            received_bytes: event["receivedBytes"].as_u64(),
            resources: event["resources"].as_object().cloned().unwrap_or_default(),
            error_types: event["errorTypes"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(name, count)| Some((name.clone(), count.as_u64()?)))
                .collect(),
            rows,
        };
        let ticks = self.ticks.entry(source.to_owned()).or_default();
        ticks.push(tick);
        if ticks.len() > MAX_TICKS {
            compact(ticks);
        }
    }
}

/// Merges all but the latest ticks into intervals that widen as the run goes on.
fn compact(ticks: &mut Vec<Tick>) {
    let recent = ticks.split_off(ticks.len() - RECENT_TICKS);
    let width = (recent[0].seconds / 300.0).log2().ceil().exp2().max(2.0);
    let mut bucket = None;
    let mut at: HashMap<Arc<Series>, usize> = HashMap::new();
    let mut merged: Vec<Tick> = Vec::new();
    for tick in ticks.drain(..) {
        let index = (tick.seconds / width).floor();
        if bucket != Some(index) {
            bucket = Some(index);
            at.clear();
            merged.push(Tick {
                sent_bytes: None,
                received_bytes: None,
                resources: Map::new(),
                error_types: BTreeMap::new(),
                rows: Vec::new(),
                ..tick.clone()
            });
        }
        let into = merged.last_mut().expect("a bucket was just opened");
        into.at = tick.at;
        into.seconds = tick.seconds;
        into.rest = tick.rest;
        into.rest.remove("startup");
        let add = |a: Option<u64>, b: Option<u64>| b.map_or(a, |b| Some(a.unwrap_or(0) + b));
        into.sent_bytes = add(into.sent_bytes, tick.sent_bytes);
        into.received_bytes = add(into.received_bytes, tick.received_bytes);
        into.resources.extend(tick.resources);
        for (name, count) in tick.error_types {
            *into.error_types.entry(name).or_default() += count;
        }
        for mut row in tick.rows {
            row.latency_bins = None;
            let Some(&known) = at.get(&row.series) else {
                at.insert(row.series.clone(), into.rows.len());
                into.rows.push(row);
                continue;
            };
            let sum = &mut into.rows[known];
            let count = sum.count + row.count;
            if let (Some(a), Some(b)) = (sum.avg_ms, row.avg_ms) {
                let total = a * sum.count as f64 + b * row.count as f64;
                sum.avg_ms = Some(if count == 0 {
                    0.0
                } else {
                    total / count as f64
                });
            }
            sum.count = count;
            sum.errors += row.errors;
            sum.min_ms = [sum.min_ms, row.min_ms]
                .into_iter()
                .flatten()
                .reduce(f64::min);
            sum.max_ms = [sum.max_ms, row.max_ms]
                .into_iter()
                .flatten()
                .reduce(f64::max);
            // Percentiles are of the whole run so far.
            sum.p50_ms = row.p50_ms.or(sum.p50_ms);
            sum.p95_ms = row.p95_ms.or(sum.p95_ms);
            sum.p99_ms = row.p99_ms.or(sum.p99_ms);
        }
    }
    merged.extend(recent);
    *ticks = merged;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn journal() -> Journal {
        let journal = Journal::default();
        journal.begin("/p/breaktest.config.ts", "Stress", "Night run", "");
        journal
    }
    fn read(journal: &Journal) -> Value {
        serde_json::from_str(&journal.read().unwrap()).unwrap()
    }
    fn send(journal: &Journal, mut event: Value) -> u64 {
        journal.event(&mut event);
        event["seq"].as_u64().unwrap()
    }
    fn tick(second: u64) -> Value {
        json!({"type":"tick","seconds":second as f64 + 0.5,"users":10,"requests":second * 4,"errors":second,
            "sentBytes":100,"resources":{"cpu_percent":second},"errorTypes":{"HTTP 500":1},
            "rows":[{"kind":"request","name":"Home","parent":"Open","count":4,"errors":1,"avgMs":second,
                "minMs":second,"maxMs":second + 5,"p95Ms":9.0,"latencyBins":[[3,4]],"points":[[1,2,true]]},
                {"kind":"message","name":"feed","parent":null,"count":2,"errors":0}]})
    }
    fn kinds(run: &Value) -> Vec<String> {
        run["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["event"]["type"].as_str().unwrap_or("line").to_owned())
            .collect()
    }

    #[test]
    fn without_a_run_nothing_is_kept_or_numbered() {
        let journal = Journal::default();
        let mut event = json!({"type":"tick","seconds":1,"rows":[]});
        journal.event(&mut event);
        assert!(event["seq"].is_null());
        assert_eq!(journal.line("x".into()), json!({"line":"x"}));
        assert_eq!(read(&journal), Value::Null);
    }

    #[test]
    fn a_run_is_read_back_up_to_its_last_event_until_it_ends() {
        let journal = journal();
        send(&journal, json!({"type":"runCreated","id":"bt-1"}));
        send(&journal, json!({"type":"scatterHistory","points":[]}));
        send(&journal, json!({"type":"paused"}));
        send(&journal, tick(1));
        let line = journal.line("warn: slow".into());
        let run = read(&journal);
        assert_eq!(run["name"], "Night run");
        assert_eq!(run["seq"], line["seq"]);
        assert_eq!(kinds(&run), ["runCreated", "paused", "line"]);
        assert_eq!(run["entries"][2]["line"], "warn: slow");
        let row = &run["ticks"][""][0]["rows"][0];
        assert_eq!(row["latencyBins"], json!([[3.0, 4]]));
        assert!(row["points"].is_null(), "samples stay with the engine");
        assert!(send(&journal, json!({"type":"resumed"})) > run["seq"].as_u64().unwrap());
        journal.end();
        assert_eq!(read(&journal), Value::Null);
    }

    #[test]
    fn a_long_run_keeps_its_totals_and_its_last_minute_in_detail() {
        let journal = journal();
        let last = 5000;
        for second in 1..=last {
            send(&journal, tick(second));
        }
        let run = read(&journal);
        let ticks = run["ticks"][""].as_array().unwrap();
        assert!(ticks.len() <= MAX_TICKS, "{}", ticks.len());
        assert_eq!(run["origin"], 1.5);
        let sum = |row: usize| -> u64 {
            let counts = ticks.iter().map(|t| t["rows"][row]["count"].as_u64());
            counts.map(Option::unwrap).sum()
        };
        assert_eq!((sum(0), sum(1)), (4 * last, 2 * last));
        let failures = ticks.iter().map(|t| t["errorTypes"]["HTTP 500"].as_u64());
        assert_eq!(failures.map(Option::unwrap).sum::<u64>(), last);
        let first = &ticks[0];
        let seconds = first["seconds"].as_f64().unwrap() - 0.5;
        assert!(seconds > 1.0);
        assert_eq!(first["requests"], 4.0 * seconds, "the interval's end");
        assert_eq!(first["rows"][0]["minMs"], 1.0);
        assert_eq!(first["rows"][0]["maxMs"], seconds + 5.0);
        assert_eq!(first["rows"][0]["avgMs"], (1.0 + seconds) / 2.0);
        assert!(first["rows"][0]["latencyBins"].is_null());
        assert!(
            ticks[ticks.len() - RECENT_TICKS..]
                .iter()
                .all(|t| t["rows"][0]["latencyBins"].is_array())
        );
    }

    #[test]
    fn the_chart_clock_starts_at_the_first_measurement() {
        let journal = journal();
        send(&journal, json!({"type":"runClock","startMs":1000}));
        send(
            &journal,
            json!({"type":"tick","seconds":0.4,"users":0,"requests":0,"errors":0,"rows":[]}),
        );
        assert!(read(&journal)["origin"].is_null());
        send(
            &journal,
            json!({"type":"rawPoints","rows":[{"points":[[3500,1,true],[3000,1,true]]}]}),
        );
        send(&journal, tick(3));
        let run = read(&journal);
        assert_eq!(run["origin"], 2.0);
        assert_eq!(run["ticks"][""].as_array().unwrap().len(), 1);
    }

    #[test]
    fn errors_and_log_lines_are_bounded_without_losing_state() {
        let journal = journal();
        send(&journal, json!({"type":"runCreated","id":"bt-1"}));
        for n in 0..MAX_LOG as u64 + 50 {
            journal.line(format!("line {n}"));
            send(
                &journal,
                json!({"type":"tick","seconds":1,"users":1,"rows":[],"recentErrors":[{"endMs":n}]}),
            );
        }
        let run = read(&journal);
        assert_eq!(run["entries"].as_array().unwrap().len(), MAX_LOG + 1);
        assert_eq!(kinds(&run)[0], "runCreated");
        assert_eq!(run["entries"][1]["line"], "line 50");
        assert_eq!(run["errors"].as_array().unwrap().len(), MAX_ERRORS);
        assert_eq!(run["errors"][0]["endMs"], MAX_LOG as u64 + 49);
    }

    #[test]
    fn a_distributed_run_keeps_each_generator_and_its_present_state() {
        let journal = Journal::default();
        journal.event(&mut json!({"type":"plan","path":"/p","test":"Stress","flows":[]}));
        journal.begin("/p", "Stress", "Night run", "");
        send(&journal, json!({"type":"startup","step":"scripts"}));
        send(&journal, json!({"type":"startup","step":"transfer"}));
        assert!(!journal.prepared());
        send(
            &journal,
            json!({"type":"running","run":"bt-1","workers":["a","b"]}),
        );
        assert!(journal.prepared());
        for stage in ["setup:0", "main", "teardown:0"] {
            send(&journal, json!({"type":"stage","stage":stage}));
        }
        for action in ["pause", "resume"] {
            send(&journal, json!({"type":"state","action":action}));
        }
        send(
            &journal,
            json!({"type":"monitorLog","run":"bt-1","message":"[info] Monitoring: web started"}),
        );
        send(
            &journal,
            json!({"type":"progress","item":{"id":"a","cpu":4},"tick":tick(1)}),
        );
        send(
            &journal,
            json!({"type":"progress","item":{"id":"b","cpu":8},"tick":tick(2)}),
        );
        send(
            &journal,
            json!({"type":"progress","item":{"id":"a","cpu":4,"users":7}}),
        );
        let run = read(&journal);
        assert_eq!(
            kinds(&run),
            [
                "plan",
                "startup",
                "running",
                "stage",
                "stage",
                "state",
                "monitorLog"
            ]
        );
        assert_eq!(run["entries"][1]["event"]["step"], "transfer");
        assert_eq!(run["entries"][3]["event"]["stage"], "setup:0");
        assert_eq!(run["entries"][4]["event"]["stage"], "teardown:0");
        assert_eq!(run["entries"][5]["event"]["action"], "resume");
        assert_eq!(run["items"]["a"]["users"], 7);
        assert_eq!(run["ticks"]["a"].as_array().unwrap().len(), 1);
        assert_eq!(run["ticks"]["b"][0]["seconds"], 2.5);
    }

    #[test]
    fn a_run_taken_over_goes_on_where_the_other_process_was() {
        let engine = journal();
        send(&engine, json!({"type":"runClock","startMs":1000}));
        send(&engine, json!({"type":"runCreated","id":"bt-1"}));
        engine.line("warn: slow".into());
        for second in 1..=MAX_TICKS as u64 + 5 {
            send(&engine, tick(second));
        }
        let before = read(&engine);
        let studio = Journal::default();
        studio.adopt(before.clone(), "/mine/config.ts").unwrap();
        let mut after = read(&studio);
        assert_eq!(after["path"], "/mine/config.ts");
        assert!(after["seq"].as_u64() > before["seq"].as_u64());
        for key in ["path", "seq"] {
            after[key] = before[key].clone();
        }
        assert_eq!(after, before);
        assert_eq!(studio.unsaved().as_deref(), Some("bt-1"));
        let ticks = |journal: &Journal| read(journal)["ticks"][""].as_array().unwrap().len();
        let count = ticks(&studio);
        send(&studio, tick(MAX_TICKS as u64 + 6));
        assert_eq!(ticks(&studio), count + 1);
        send(&studio, json!({"type":"savedRun","id":"bt-1"}));
        assert_eq!(studio.unsaved(), None);
        assert!(studio.adopt(json!({"seq":1}), "/p").is_err());
    }
}

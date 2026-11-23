//! A load test's run in the catalog while it runs, and the queries of a sealed run's database.
use super::*;
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
struct Database {
    store: bt_local_db::Embedded,
    committed_through_us: std::sync::atomic::AtomicI64,
}
impl std::fmt::Debug for Database {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Local BreakTest DB")
    }
}
impl bt_writer_db::LocalEndpoint for Database {
    fn committed(&self, through_us: i64) {
        self.committed_through_us
            .fetch_max(through_us, std::sync::atomic::Ordering::Release);
    }
    fn post(&self, path: &str, headers: &HashMap<String, String>, body: &[u8]) -> Result<Value> {
        self.store.dispatch(path, headers, body)
    }
}
pub(super) fn key() -> Result<String> {
    let mut bytes = [0; 24];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(hex::encode(bytes))
}
/// A load test's run being saved in a results directory. The engine writes its samples
/// through the `bt_writer_db::Config` that [`Run::start`] fills in; [`Run::finish`] seals it.
pub struct Run {
    db: Arc<Database>,
    root: PathBuf,
    entry: Value,
    location: String,
}
impl Run {
    /// Opens the results directory `root`, creates the run in its database and lists it as
    /// `unfinalized`, and points `config` at it.
    pub fn start(
        root: PathBuf,
        test: &str,
        name: &str,
        description: &str,
        config: &mut bt_writer_db::Config,
    ) -> Result<Self, Error> {
        let db = Arc::new(Database {
            store: bt_local_db::Embedded::open(&root, key()?, false)?,
            committed_through_us: Default::default(),
        });
        let id = format!("bt-{}", key()?);
        let token = key()?;
        let entry = json!({"id":id,"test":test,"name":name,"description":description,"startedMs":millis(),"status":"unfinalized"});
        db.store.admin("/runs/create", &json!({"run_id":id,"origin_us":bt_writer_db::pg_micros(SystemTime::now()),"source_tokens":[token],"block_seconds":10}))?;
        persist(&root, &entry, true)?;
        config.token = token;
        config.run_id = id;
        config.local = Some(db.clone());
        Ok(Self {
            db,
            root,
            entry,
            location: config.location.clone(),
        })
    }

    pub fn id(&self) -> &str {
        self.entry["id"].as_str().unwrap_or_default()
    }

    /// The run's folder.
    pub fn directory(&self) -> PathBuf {
        self.root.join(self.id())
    }

    /// When the run started, in milliseconds since 1970.
    pub fn started_ms(&self) -> i64 {
        self.entry["startedMs"].as_i64().unwrap_or_default()
    }

    /// Reads the stored samples of each series sent to the returned channel, and passes them
    /// to `points`: at once, and again once the database has committed the samples up to the
    /// moment of the request. `None` ends the current selection.
    ///
    /// The run's own database answers, which sees both compressed blocks and buffered rows;
    /// control and ingestion keep running while it prepares the points.
    pub fn scatter_history(
        &self,
        points: impl Fn(&Series, Result<Vec<ScatterPoint>, Error>) + Send + 'static,
    ) -> std::sync::mpsc::Sender<Option<Series>> {
        let origin = (self.started_ms() - PG_EPOCH_MS) * 1000;
        self.history_selection(
            |_| bt_writer_db::pg_micros(SystemTime::now()) + 250_000,
            move |db, path, series, until| {
                points(
                    series,
                    scatter_points(db, path, series, origin, until).map_err(Error::from),
                );
            },
        )
    }

    /// Read the latest error details from an active run, bounded by epoch milliseconds.
    pub fn error_history(
        &self,
        publish: impl Fn([i64; 2], Result<Vec<Value>, Error>) + Send + 'static,
    ) -> std::sync::mpsc::Sender<Option<[i64; 2]>> {
        let pg_time = |ms: i64| ms.saturating_sub(PG_EPOCH_MS).saturating_mul(1000);
        self.history_selection(
            move |range: &[i64; 2]| pg_time(range[1]),
            move |db, path, range, until| {
                publish(
                    *range,
                    super::dashboard::latest_errors(db, path, pg_time(range[0]), until)
                        .map_err(Error::from),
                );
            },
        )
    }

    fn history_selection<T: Send + 'static>(
        &self,
        through: impl Fn(&T) -> i64 + Send + 'static,
        query: impl Fn(&bt_local_db::Embedded, &str, &T, i64) + Send + 'static,
    ) -> std::sync::mpsc::Sender<Option<T>> {
        use std::sync::mpsc::{RecvTimeoutError, channel};
        let (send, receive) = channel::<Option<T>>();
        let db = self.db.clone();
        let path = format!("/runs/{}/query", self.id());
        std::thread::spawn(move || {
            let mut next = receive.recv();
            while let Ok(selection) = next {
                let Some(series) = selection else {
                    next = receive.recv();
                    continue;
                };
                let until = through(&series);
                let read = || query(&db.store, &path, &series, until);
                read();
                let mut provisional = true;
                next = loop {
                    match receive.recv_timeout(Duration::from_secs(1)) {
                        Ok(new) => break Ok(new),
                        Err(RecvTimeoutError::Disconnected) => return,
                        Err(RecvTimeoutError::Timeout) => {
                            if db
                                .committed_through_us
                                .load(std::sync::atomic::Ordering::Acquire)
                                >= until
                            {
                                read();
                                break receive.recv();
                            }
                            if provisional {
                                read();
                                provisional = false;
                            }
                        }
                    }
                };
            }
        });
        send
    }

    /// Seals the run's data and records how it ended: `stopped` when the user stopped it.
    /// The run is listed whatever happens; an error says why it could not be sealed (an engine
    /// failure in `outcome` included).
    pub fn finish(
        mut self,
        outcome: &std::result::Result<bt_engine::Summary, bt_engine::EngineError>,
        stopped: bool,
    ) -> Result<(), Error> {
        let id = self.entry["id"].as_str().unwrap().to_owned();
        let end = millis();
        self.entry["endedMs"] = json!(end);
        let delivery = outcome
            .as_ref()
            .map_err(ToString::to_string)
            .and_then(|summary| {
                self.entry["seconds"] = json!(summary.elapsed.as_secs_f64());
                self.entry["metricsPrecision"] = json!(summary.metrics_precision);
                self.entry["maxVus"] = json!(summary.max_users);
                self.entry["scriptErrors"] = json!(summary.script_errors);
                if !summary.thresholds.baseline.is_empty() {
                    self.entry["thresholdBaseline"] = json!(summary.thresholds.baseline);
                }
                if !summary.thresholds.results.is_empty() {
                    self.entry["thresholds"] = json!(summary.thresholds.results);
                }
                if let Some(custom) = summary.custom_series() {
                    self.entry["customSeries"] = json!(custom);
                }
                self.entry["droppedArrivals"] = json!(summary.dropped_arrivals);
                self.entry["interrupted"] = json!(summary.interrupted);
                summary
                    .written
                    .as_ref()
                    .ok_or("missing writer outcome")?
                    .as_ref()
                    .map(|_| ())
                    .map_err(Clone::clone)
            });
        let result = (|| {
            let hardware = hardware(&self.location);
            let deadline = Instant::now() + Duration::from_secs(15);
            let payload = json!({"coverage_only":true, "allow_incomplete":delivery.is_err(), "generator_hardware":hardware});
            loop {
                match self
                    .db
                    .store
                    .admin(&format!("/runs/{id}/prepare-finalize"), &payload)
                {
                    Err(e) if e.starts_with("409 pending samples") && Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(100))
                    }
                    other => {
                        other?;
                        break;
                    }
                }
            }
            let coverage = self
                .db
                .store
                .admin(&format!("/runs/{id}/finalize"), &payload)?;
            let (totals, _) = statistics(&self.db.store, &id)?;
            self.entry["totals"] = totals;
            self.entry["coverage"] = coverage.clone();
            let bounds = self.db.store.admin(
                &format!("/runs/{id}/query"),
                &json!({"table":"summary_bounds"}),
            )?;
            for (key, field) in [("firstSampleMs", "min_us"), ("lastSampleMs", "max_us")] {
                self.entry[key] = json!(bounds[field].as_i64().map(|us| us / 1000 + 946684800000));
            }
            self.entry["status"] = json!(if coverage["run_complete"] != true {
                "incomplete"
            } else if outcome.as_ref().is_ok_and(|s| {
                s.script_errors > 0 || s.failure.is_some() || matches!(s.csv_written, Some(Err(_)))
            }) {
                "failed"
            } else if stopped {
                "stopped"
            } else if outcome.as_ref().is_ok_and(|s| s
                .thresholds
                .results
                .iter()
                .any(|rule| !rule.passed))
            {
                "failed"
            } else {
                "finished"
            });
            Ok(())
        })();
        let result: Result<()> = result.and(delivery);
        if let Err(error) = &result {
            self.entry["status"] = json!("failed");
            self.entry["error"] = json!(error);
        }
        persist(&self.root, &self.entry, true)?;
        if self.entry["totals"].is_object() {
            // The dashboard is derived. A failed cache write can be retried on open.
            let _ = super::dashboard(&self.root, &id);
        }
        result.map_err(Error::from)
    }
}

const PG_EPOCH_MS: i64 = 946_684_800_000;
const SCATTER_LIMIT: usize = 100_000;

pub(super) fn scatter_points(
    db: &bt_local_db::Embedded,
    path: &str,
    series: &Series,
    mut start: i64,
    end: i64,
) -> Result<Vec<ScatterPoint>> {
    let (kind, name, parent) = series;
    let (table, mut filters) = match kind.as_str() {
        "transaction" => ("transactions", json!({"transaction_name":name})),
        "request" | "custom" => (
            "requests_raw",
            json!({"sampler_name":name,"transaction_name":parent}),
        ),
        _ => return Err("Unknown scatter series kind".into()),
    };
    // A request and a custom sample may share a name. The store marks a custom sample
    // that has no HTTP status with this response code.
    let mut columns = vec!["time", "response_time", "success"];
    if kind == "custom" {
        filters["response_code"] = json!("CUSTOM");
    } else if kind == "request" {
        columns.push("response_code");
    }
    let wanted = |row: &Value| kind != "request" || row[3] != "CUSTOM";
    let mut points = Vec::new();
    let mut span = 1_000_000i64;
    // Read consecutive windows. A limited store query sorts only its returned rows,
    // so split an overflowing window before selecting its earliest timestamps.
    while end > start && points.len() < SCATTER_LIMIT {
        let right = start.saturating_add(span).min(end);
        let remaining = SCATTER_LIMIT - points.len();
        let batch = remaining.min(8192);
        let mut query = json!({"table":table, "filters":filters, "columns":columns,
            "start_us":start, "end_us":right});
        // At a single timestamp HTTP and custom samples may share a name.
        // Apply the HTTP-only predicate before truncating those ties.
        if right - start > 1 || kind != "request" {
            query["limit"] = json!(if right - start == 1 {
                remaining
            } else {
                batch + 1
            });
        }
        let answer = db.admin(path, &query)?;
        let rows = answer["rows"].as_array().ok_or("Missing scatter rows")?;
        if rows.len() > batch && right - start > 1 {
            span = ((right - start) / 2).max(1);
            continue;
        }
        for row in rows.iter().filter(|row| wanted(row)).take(remaining) {
            let time = row[0].as_i64().ok_or("Missing sample timestamp")?;
            let duration = row[1].as_i64().ok_or("Missing sample duration")?;
            let ok = row[2].as_bool().ok_or("Missing sample outcome")?;
            points.push(ScatterPoint {
                at_ms: time / 1000 + PG_EPOCH_MS,
                duration_us: duration * 1000,
                ok,
            });
        }
        start = right;
        if rows.len() < batch / 2 || rows.is_empty() {
            span = span.saturating_mul(2);
        }
    }
    Ok(points)
}

fn hardware(location: &str) -> Value {
    let cpu = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1);
    #[cfg(windows)]
    let memory = bt_local_db::host_memory_bytes().map(|(total, _)| total as f64 / 1_073_741_824.0);
    #[cfg(unix)]
    // Both sysconf selectors return a scalar or -1 when unavailable.
    let memory = unsafe {
        libc::sysconf(libc::_SC_PHYS_PAGES).max(0) as f64
            * libc::sysconf(libc::_SC_PAGESIZE).max(0) as f64
            / 1_073_741_824.0
    };
    let node = json!({"count":1,"total_cpu":cpu,"total_memory_gb":memory});
    json!({"totals":node,"by_location":{(location):node},"has_location_data":true})
}

// Overall fields match Enterprise lifecycle_finalize/overall.sql, including
// its count-weighted per-series percentiles and successful latency samples.
fn aggregate(rows: &[Value], peak: &Value, sampler: bool) -> Value {
    let count: u64 = rows.iter().map(|r| r["count"].as_u64().unwrap_or(0)).sum();
    let errors: u64 = rows.iter().map(|r| r["errors"].as_u64().unwrap_or(0)).sum();
    let mut out = json!({"count":count,"errors":errors,"maxRpm":peak});
    for field in ["avg", "p50", "p75", "p90", "p95", "p99"] {
        let mut weighted = None;
        for row in rows {
            if let Some(value) = row[field].as_f64() {
                *weighted.get_or_insert(0.0) += value * row["count"].as_u64().unwrap_or(0) as f64;
            }
        }
        out[field] = json!(weighted.filter(|_| count > 0).map(|sum| sum / count as f64));
    }
    out["min"] = json!(
        rows.iter()
            .filter_map(|r| r["min"].as_f64())
            .reduce(f64::min)
    );
    out["max"] = json!(
        rows.iter()
            .filter_map(|r| r["max"].as_f64())
            .reduce(f64::max)
    );
    if sampler {
        for field in ["min", "max", "avg", "p50", "p75", "p90", "p95", "p99"] {
            if out[field].is_null() {
                out[field] = json!(0);
            }
        }
    }
    out
}
pub(super) fn statistics(db: &bt_local_db::Embedded, id: &str) -> Result<(Value, Value)> {
    let query = |table: &str, mut params: Value| {
        params["table"] = json!(table);
        params["start_us"] = json!(0);
        params["end_us"] = json!(i64::MAX / 2);
        db.admin(&format!("/runs/{id}/query"), &params)
    };
    let requests = query(
        "requests_aggregated_1s",
        json!({"collapse_time":true,"histograms":true,"final_statistics":true}),
    )?;
    let transactions = query("transactions_run_aggregated", json!({}))?;
    let peaks = query("run_peaks", json!({}))?;
    let requests: Vec<_> = requests["rows"].as_array().ok_or("missing final request statistics")?.iter().map(|r| {
        let p = &r[7];
        let time = |i:usize| if p.is_array() {r[i].clone()} else {Value::Null};
        json!({"name":r[0],"parent":r[1],"count":r[2],"errors":r[3],"min":time(4),"max":time(5),"avg":time(6),"p50":p[0],"p75":p[1],"p90":p[2],"p95":p[3],"p99":p[4]})
    }).collect();
    let transactions: Vec<_> = transactions["rows"].as_array().ok_or("missing final transaction statistics")?.iter().map(|r|
        json!({"name":r[1],"min":r[2],"avg":r[3],"p50":r[4],"p75":r[5],"p90":r[6],"p95":r[7],"p99":r[8],"max":r[9],"maxRpm":r[10],"count":r[11],"errors":r[12]})
    ).collect();
    Ok((
        json!({"requests":aggregate(&requests,&peaks["requests_max_rpm"],true),"transactions":aggregate(&transactions,&peaks["transactions_max_rpm"],false)}),
        json!({"requests":requests,"transactions":transactions}),
    ))
}

/// Reopen the native writer to replay the last durable checkpoint. The store
/// obtains the same exclusive writer lock as a live generator before replay.
pub(super) fn recover_dashboard(root: &Path, id: &str) -> Result<()> {
    if !valid_id(id) || root.join(id).is_symlink() {
        return Err("Invalid run ID".into());
    }
    let dir = root.join(id);
    let metadata = dir.join("run.json");
    if !metadata.is_file() || dir.join("bundle.json").is_file() {
        return check_bundle(root, id);
    }
    let mut entry = read(&metadata)?;
    if dir.join("data/bundle.json").is_file() && entry["totals"].is_object() {
        return Ok(());
    }
    if entry["id"] != id || dir.join("data").is_symlink() {
        return Err("Invalid local run".into());
    }
    let _repair = lock_file(&dir.join(".recover.lock"))?;
    entry = read(&metadata)?;
    if entry["totals"].is_object() && check_bundle(root, id).is_ok() {
        return Ok(());
    }
    let store;
    let _owner;
    if !dir.join("data/bundle.json").is_file() {
        store = bt_local_db::Embedded::open(root, key()?, false)?;
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            match store.admin(
                &format!("/runs/{id}/finalize"),
                &json!({"allow_incomplete":true,"coverage_only":true}),
            ) {
                Err(e) if e.starts_with("409 pending samples") && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(e) if e.contains("already owned") => {
                    return Err("This run is still being written.".into());
                }
                result => {
                    entry["coverage"] = result?;
                    break;
                }
            }
        }
    } else {
        // A writer may have sealed the bundle and still be finishing its metadata.
        _owner = edit::interrupted_writer(&dir)?.ok_or("This run is still being written.")?;
        entry = read(&metadata)?;
        if entry["totals"].is_object() {
            return Ok(());
        }
    }
    let recovered = inspect(root, id)?.0;
    entry["totals"] = recovered["totals"].clone();
    for field in ["seconds", "maxVus"] {
        if entry[field].is_null() {
            entry[field] = recovered[field].clone();
        }
    }
    if entry["status"] == "unfinalized" {
        entry["status"] = json!("interrupted");
    }
    entry["recovered"] = json!(true);
    persist(root, &entry, true)
}

pub(super) fn detail(root: &Path, id: &str) -> Result<Value> {
    let db = bt_local_db::Embedded::open(root, key()?, true)?;
    statistics(&db, id).map(|(_, rows)| rows)
}
pub(super) fn inspect(root: &Path, id: &str) -> Result<(Value, Value)> {
    let db = bt_local_db::Embedded::open(root, key()?, true)?;
    let bundle = db.admin(&format!("/runs/{id}/bundle"), &json!({}))?;
    let (totals, details) = statistics(&db, id)?;
    let vus = db.admin(&format!("/runs/{id}/query"), &json!({"table":"virtual_users_totals","bucket_us":1000000,"start_us":0,"end_us":i64::MAX/2}))?;
    let max_vus = vus["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r[1].as_i64())
        .max();
    let start = bundle["origin_us"].as_i64().ok_or("missing bundle start")?;
    Ok((
        json!({"id":id,"name":id,"description":"","test":"","rawCleared":totals["requests"]["count"].as_u64().unwrap_or(0)>0 && !bt_local_db::Embedded::has_request_blocks(&super::archive::bundle_dir(root,id))?,"seconds":bundle["frontier_us"].as_i64().map(|end|(end-start) as f64/1e6),"startedMs":start/1000+946684800000i64,"maxVus":max_vus,"totals":totals,
        "status":if bundle["unknown"]==true || bundle["gaps"].as_array().is_some_and(|v| !v.is_empty()) {"incomplete"}else{"finished"}}),
        details,
    ))
}

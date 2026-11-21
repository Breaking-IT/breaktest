//! Project catalog alongside portable Enterprise bundles. Readers only open the
//! selected run. A catalog write holds an interprocess lock across read/rename.
mod dashboard;
pub(crate) use dashboard::chart_window;
mod dashboard_cache;
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub mod archive;
mod edit;
pub use edit::edit_history;

type Result<T> = std::result::Result<T, String>;
pub fn directory(project: &Path) -> PathBuf {
    if project.is_dir() {
        project
    } else {
        project.parent().unwrap_or(Path::new("."))
    }
    .join("results")
}

fn read(path: &Path) -> Result<Value> {
    if path.is_symlink() {
        return Err(format!("invalid metadata link: {}", path.display()));
    }
    serde_json::from_reader(File::open(path).map_err(|e| format!("{}: {e}", path.display()))?)
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn catalog(root: &Path) -> Result<Vec<Value>> {
    let path = root.join("index.json");
    if path.is_symlink() {
        return Err("Invalid catalog symlink".into());
    }
    match File::open(&path) {
        Ok(file) => serde_json::from_reader(file).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn atomic_json(path: &Path, value: &impl serde::Serialize) -> Result<()> {
    let dir = path.parent().ok_or("missing result directory")?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut tmp, value).map_err(|e| e.to_string())?;
    tmp.flush()
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    tmp.persist(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    #[cfg(unix)]
    File::open(dir)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn lock_file(path: &Path) -> Result<File> {
    let lock = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    Ok(lock)
}

fn lock_catalog(root: &Path) -> Result<File> {
    let lock = lock_file(&root.join(".index.lock"))?;
    edit::recover_index(root)?;
    Ok(lock)
}

fn catalog_entry(mut record: Value) -> Value {
    if let Some(fields) = record.as_object_mut() {
        fields.remove("thresholdBaseline");
    }
    record
}

fn persist(root: &Path, entry: &Value, write_metadata: bool) -> Result<()> {
    let id = entry["id"].as_str().ok_or("missing run ID")?;
    let _lock = lock_catalog(root)?;
    let mut list = catalog(root)?;
    if write_metadata {
        atomic_json(&root.join(id).join("run.json"), entry)?;
    } else if !root.join(id).is_dir()
        || list
            .iter()
            .any(|r| r["id"] == id && r["status"] != "unfinalized")
    {
        return Ok(());
    }
    list.retain(|row| row["id"] != id);
    list.push(catalog_entry(entry.clone()));
    list.sort_by_key(|row| std::cmp::Reverse(row["startedMs"].as_i64()));
    atomic_json(&root.join("index.json"), &list)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

mod native {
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
        fn post(
            &self,
            path: &str,
            headers: &HashMap<String, String>,
            body: &[u8],
        ) -> Result<Value> {
            self.store.dispatch(path, headers, body)
        }
    }
    pub(super) fn key() -> Result<String> {
        let mut bytes = [0; 24];
        getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
        Ok(hex::encode(bytes))
    }
    pub struct Run {
        db: Arc<Database>,
        root: PathBuf,
        entry: Value,
        location: String,
    }
    impl Run {
        pub fn start(
            root: PathBuf,
            test: &str,
            name: &str,
            description: &str,
            config: &mut bt_writer_db::Config,
        ) -> Result<Self> {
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
            eprintln!("BreakTest DB run: {}", root.join(&config.run_id).display());
            Ok(Self {
                db,
                root,
                entry,
                location: config.location.clone(),
            })
        }

        pub fn saved_event(&self) -> Value {
            json!({"type":"savedRun","id":self.entry["id"],"startMs":self.entry["startedMs"]})
        }

        /// Query the owning service, which can see both compressed blocks and buffered rows.
        /// Control and ingestion keep running while this reader prepares the points.
        pub fn scatter_history(&self) -> std::sync::mpsc::Sender<Option<bt_engine::ScatterSeries>> {
            use std::sync::mpsc::{RecvTimeoutError, channel};
            let (send, receive) = channel::<Option<bt_engine::ScatterSeries>>();
            let db = self.db.clone();
            let path = format!("/runs/{}/query", self.entry["id"].as_str().unwrap());
            let origin = (self.entry["startedMs"].as_i64().unwrap() - PG_EPOCH_MS) * 1000;
            std::thread::spawn(move || {
                let mut next = receive.recv();
                while let Ok(selection) = next {
                    let Some(series) = selection else {
                        next = receive.recv();
                        continue;
                    };
                    // Include the subscription handoff. The UI reconciles the overlap
                    // with live events and keeps their higher timing precision.
                    let until = bt_writer_db::pg_micros(SystemTime::now()) + 250_000;
                    let read = || match scatter_points(&db.store, &path, &series, origin, until) {
                        Ok(points) => println!(
                            "{}",
                            json!({"type":"scatterHistory","series":series,"points":points})
                        ),
                        Err(error) => eprintln!("Scatter history: {error}"),
                    };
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

        pub fn finish(
            mut self,
            outcome: &std::result::Result<bt_engine::Summary, bt_engine::EngineError>,
            stopped: bool,
        ) -> Result<()> {
            let id = self.entry["id"].as_str().unwrap().to_owned();
            let end = millis();
            self.entry["endedMs"] = json!(end);
            let delivery = outcome
                .as_ref()
                .map_err(ToString::to_string)
                .and_then(|summary| {
                    self.entry["seconds"] = json!(summary.elapsed.as_secs_f64());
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
                        Err(e)
                            if e.starts_with("409 pending samples")
                                && Instant::now() < deadline =>
                        {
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
                    self.entry[key] =
                        json!(bounds[field].as_i64().map(|us| us / 1000 + 946684800000));
                }
                self.entry["status"] = json!(if coverage["run_complete"] != true {
                    "incomplete"
                } else if outcome.as_ref().is_ok_and(|s| {
                    s.script_errors > 0
                        || s.failure.is_some()
                        || matches!(s.csv_written, Some(Err(_)))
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
                let _ = super::studio_dashboard(&self.root, &id);
            }
            result
        }
    }

    const PG_EPOCH_MS: i64 = 946_684_800_000;
    const SCATTER_LIMIT: usize = 4096;

    pub(super) fn scatter_points(
        db: &bt_local_db::Embedded,
        path: &str,
        series: &bt_engine::ScatterSeries,
        start: i64,
        mut end: i64,
    ) -> Result<Vec<(i64, i64, bool)>> {
        let (kind, name, parent) = series;
        let (table, filters) = match kind.as_str() {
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
        if table == "requests_raw" {
            columns.push("response_code");
        }
        let wanted =
            |row: &Value| table != "requests_raw" || (row[3] == "CUSTOM") == (kind == "custom");
        let mut points = Vec::new();
        let mut span = 1_000_000;
        // Search backwards so a late-opening chart shows the most recent samples.
        // Split dense windows and project only the three columns the plot needs.
        while end > start && points.len() < SCATTER_LIMIT {
            let left = (end - span).max(start);
            let remaining = SCATTER_LIMIT - points.len();
            let answer = db.admin(
                path,
                &json!({"table":table, "filters":filters,
                "columns":columns, "start_us":left, "end_us":end, "limit":remaining+1}),
            )?;
            let rows = answer["rows"].as_array().ok_or("Missing scatter rows")?;
            if rows.len() > remaining && end - left > 1 {
                span = ((end - left) / 2).max(1);
                continue;
            }
            for row in rows.iter().filter(|row| wanted(row)).take(remaining) {
                let time = row[0].as_i64().ok_or("Missing sample timestamp")?;
                let duration = row[1].as_i64().ok_or("Missing sample duration")?;
                let ok = row[2].as_bool().ok_or("Missing sample outcome")?;
                points.push((time / 1000 + PG_EPOCH_MS, duration * 1000, ok));
            }
            end = left;
            span = span.saturating_mul(2);
        }
        points.sort_unstable_by_key(|point| point.0);
        Ok(points)
    }

    fn hardware(location: &str) -> Value {
        let cpu = std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1);
        #[cfg(windows)]
        let memory =
            bt_local_db::host_memory_bytes().map(|(total, _)| total as f64 / 1_073_741_824.0);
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
                    *weighted.get_or_insert(0.0) +=
                        value * row["count"].as_u64().unwrap_or(0) as f64;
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

    pub fn detail(root: &Path, id: &str) -> Result<Value> {
        let db = bt_local_db::Embedded::open(root, key()?, true)?;
        statistics(&db, id).map(|(_, rows)| rows)
    }
    pub fn inspect(root: &Path, id: &str) -> Result<(Value, Value)> {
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
}

pub use native::{Run, detail, inspect};

fn check_bundle(root: &Path, id: &str) -> Result<()> {
    if !valid_id(id) {
        return Err("invalid run ID".into());
    }
    let dir = root.join(id);
    if dir.is_symlink()
        || !(dir.join("bundle.json").is_file() || dir.join("data/bundle.json").is_file())
    {
        return Err("This run has no sealed bundle".into());
    }
    Ok(())
}

pub fn dashboard(
    root: &Path,
    id: &str,
    series: Option<&bt_engine::ScatterSeries>,
    window: Option<[f64; 2]>,
) -> Result<Value> {
    let _view = edit::read_publication(root)?;
    check_bundle(root, id)?;
    dashboard::load(root, id, series, window, false)
}

pub fn studio_dashboard(root: &Path, id: &str) -> Result<Box<serde_json::value::RawValue>> {
    let _view = edit::read_publication(root)?;
    check_bundle(root, id)?;
    dashboard_cache::get(root, id)
}

pub fn history(root: &Path, selected: Option<&str>) -> Result<Value> {
    let _view = edit::read_publication(root)?;
    if let Some(id) = selected {
        check_bundle(root, id)?;
        return detail(root, id);
    }
    if root.join(edit::PENDING).exists() {
        drop(lock_catalog(root)?);
    }
    let list = catalog(root)?;
    if !root.is_dir() {
        return Ok(json!(list));
    }
    let cached: std::collections::HashMap<_, _> = list
        .into_iter()
        .filter_map(|row| Some((row["id"].as_str()?.to_owned(), row)))
        .collect();
    let mut list = Vec::new();
    // Discover published bundles and reconcile interrupted catalog writes.
    for dir in fs::read_dir(root).map_err(|e| e.to_string())? {
        let dir = dir.map_err(|e| e.to_string())?;
        if !dir.file_type().map_err(|e| e.to_string())?.is_dir() {
            continue;
        }
        let id = dir.file_name().to_string_lossy().into_owned();
        if !valid_id(&id) {
            continue;
        }
        if let Some(row) = cached.get(&id).filter(|row| row["status"] != "unfinalized") {
            list.push(row.clone());
            continue;
        }
        let path = dir.path();
        let metadata = path.join("run.json");
        let sealed = path.join("bundle.json").is_file() || path.join("data/bundle.json").is_file();
        if !metadata.is_file() && !sealed {
            continue;
        }
        let record = (|| {
            let mut row = if metadata.is_file() {
                read(&metadata)?
            } else {
                inspect(root, &id)?.0
            };
            if row["id"] != id {
                return Err(format!("metadata identity mismatch in {id}"));
            }
            if row["status"] == "unfinalized" {
                let Some(_owner) = edit::interrupted_writer(&path)? else {
                    return Ok(row);
                };
                row = read(&metadata)?;
                if row["status"] != "unfinalized" {
                    return Ok(row);
                }
                if !path.join("bundle.json").is_file() && !path.join("data/bundle.json").is_file() {
                    row["status"] = json!("interrupted");
                    return Ok(row);
                }
                let imported = inspect(root, &id)?.0;
                for field in ["totals", "maxVus", "status"] {
                    row[field] = imported[field].clone();
                }
            }
            if row["status"] != "unfinalized" {
                persist(root, &row, false)?;
            }
            Ok(row)
        })();
        list.push(catalog_entry(record.unwrap_or_else(
            |error| json!({"id":id,"name":id,"status":"unreadable","error":error}),
        )));
    }
    list.sort_by_key(|row| std::cmp::Reverse(row["startedMs"].as_i64()));
    Ok(json!(list))
}

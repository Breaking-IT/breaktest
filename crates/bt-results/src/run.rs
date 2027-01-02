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
    fn supports_typed(&self) -> bool {
        true
    }
    fn ingest_typed(
        &self,
        path: &str,
        headers: &HashMap<String, String>,
        batch: &bt_writer_db::TypedBatch,
    ) -> Result<Value, String> {
        self.store.ingest_typed(path, headers, batch)
    }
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
/// How the engine's run ended, as the run's record keeps it. The engine's own summary stays
/// with `bt run`, so that reading saved runs (Studio) does not build the engine.
pub struct Outcome {
    /// What the engine measured, by the record's field (`seconds`, `maxVus`, ...), in the
    /// record's order.
    pub fields: Vec<(&'static str, Value)>,
    /// The samples reached the run's database, or why they did not.
    pub delivered: std::result::Result<(), String>,
    /// A script failed, the run itself failed or its CSV was not written.
    pub failed: bool,
    /// A threshold did not hold.
    pub thresholds_failed: bool,
}

/// A load test's run being saved in a results directory. The engine writes its samples
/// through the `bt_writer_db::Config` that [`Run::start`] fills in; [`Run::finish`] seals it.
pub struct Run {
    db: Arc<Database>,
    root: PathBuf,
    entry: Value,
    location: String,
    publication: Option<(tempfile::TempDir, PathBuf)>,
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
        Self::start_with_scenario(root, test, name, description, config, None)
    }

    /// Save the effective workload settings at creation, even if execution never
    /// produces a summary. Only supply the public settings, never profile values.
    pub fn start_with_scenario(
        root: PathBuf,
        test: &str,
        name: &str,
        description: &str,
        config: &mut bt_writer_db::Config,
        scenario: Option<Value>,
    ) -> Result<Self, Error> {
        let (run, tokens) = Self::start_sources(
            root,
            test,
            name,
            description,
            config,
            scenario,
            bt_writer_db::standalone_lane_count()?,
        )?;
        // A standalone writer owns all lanes. The controller splits them across generators.
        config.token = tokens.join(",");
        Ok(run)
    }

    /// Separate producer credentials for independently sequenced writer lanes.
    pub fn start_sources(
        root: PathBuf,
        test: &str,
        name: &str,
        description: &str,
        config: &mut bt_writer_db::Config,
        scenario: Option<Value>,
        count: usize,
    ) -> Result<(Self, Vec<String>), Error> {
        Self::create(root, test, name, description, config, scenario, count, None)
    }

    /// Provision a replay with the same time origin in both the catalog and DB.
    pub fn historical(
        root: PathBuf,
        test: &str,
        name: &str,
        description: &str,
        config: &mut bt_writer_db::Config,
        started_ms: i64,
    ) -> Result<Self, Error> {
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let temp = tempfile::tempdir_in(&root).map_err(|e| e.to_string())?;
        let (mut run, tokens) = Self::create(
            temp.path().to_owned(),
            test,
            name,
            description,
            config,
            None,
            bt_writer_db::standalone_lane_count()?,
            Some(started_ms),
        )?;
        config.token = tokens.join(",");
        run.publication = Some((temp, root));
        Ok(run)
    }

    #[allow(clippy::too_many_arguments)]
    fn create(
        root: PathBuf,
        test: &str,
        name: &str,
        description: &str,
        config: &mut bt_writer_db::Config,
        scenario: Option<Value>,
        count: usize,
        started_ms: Option<i64>,
    ) -> Result<(Self, Vec<String>), Error> {
        if count == 0 {
            return Err("no result sources".to_string().into());
        }
        // DB 0.5.1 always writes canonical columns. Keep validating the old
        // setting for scripts that rely on a bad value failing before load.
        if !matches!(
            std::env::var("BT_DB_COMPACT_REQUEST_COLUMNS").as_deref(),
            Err(std::env::VarError::NotPresent) | Ok("0" | "1")
        ) {
            return Err("BT_DB_COMPACT_REQUEST_COLUMNS must be 0 or 1"
                .to_string()
                .into());
        }
        let db = Arc::new(Database {
            store: bt_local_db::Embedded::open(&root, key()?, false)?,
            committed_through_us: Default::default(),
        });
        let id = format!("bt-{}", key()?);
        let tokens = (0..count)
            .map(|_| key())
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let token = tokens[0].clone();
        let mut entry = json!({"id":id,"test":test,"name":name,"description":description,"startedMs":started_ms.unwrap_or_else(||millis() as i64),"status":"unfinalized"});
        entry["breaktestDbVersion"] = json!(bt_local_db::VERSION);
        if let Some(settings) = scenario {
            entry["scenario"] = settings;
        }
        bt_writer_db::provision_run(&id, &token, |path, body| {
            let mut body = body.clone();
            if let Some(start) = started_ms {
                body["origin_us"] = json!(
                    start
                        .checked_sub(PG_EPOCH_MS)
                        .and_then(|ms| ms.checked_mul(1000))
                        .ok_or("invalid run origin")?
                );
            }
            body["source_tokens"] = json!(tokens);
            db.store.admin(path, &body).map(|_| ())
        })?;
        persist(&root, &entry, true)?;
        config.token = token;
        config.run_id = id;
        config.local = Some(db.clone());
        Ok((
            Self {
                db,
                root,
                entry,
                location: config.location.clone(),
                publication: None,
            },
            tokens,
        ))
    }

    /// Records the folder of the run's test, so that its results can still be found by folder
    /// after the test is renamed or deleted.
    pub fn set_folder(&mut self, folder: Option<&str>) -> Result<(), Error> {
        if let Some(folder) = folder {
            self.entry["folder"] = json!(folder);
            persist(&self.root, &self.entry, true)?;
        }
        Ok(())
    }

    pub fn id(&self) -> &str {
        self.entry["id"].as_str().unwrap_or_default()
    }

    /// The results directory containing this run.
    pub fn root(&self) -> &std::path::Path {
        &self.root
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
            move |db, id, series, until| {
                points(
                    series,
                    scatter_points(
                        db,
                        &format!("/runs/{id}/query"),
                        series,
                        origin,
                        until,
                        SCATTER_LIMIT,
                    )
                    .map_err(Error::from),
                );
            },
        )
    }

    /// Distributed workers send raw samples through the DB lane. Refresh only
    /// the selected series off the ingestion thread, with bounded IPC traffic.
    pub fn live_scatter(
        &self,
        publish: impl Fn(&Series, Result<Vec<ScatterPoint>>) + Send + 'static,
    ) -> std::sync::mpsc::Sender<Option<Series>> {
        use std::sync::mpsc::{RecvTimeoutError, channel};
        let (send, receive) = channel::<Option<Series>>();
        let db = self.db.clone();
        let path = format!("/runs/{}/query", self.id());
        let origin = (self.started_ms() - PG_EPOCH_MS) * 1000;
        std::thread::spawn(move || {
            let mut selected = receive.recv();
            while let Ok(selection) = selected {
                let Some(series) = selection else {
                    selected = receive.recv();
                    continue;
                };
                let mut previous = None;
                selected = loop {
                    let until = bt_writer_db::pg_micros(SystemTime::now()) + 250_000;
                    let result = scatter_points(&db.store, &path, &series, origin, until, 8192);
                    if previous.as_ref() != Some(&result) {
                        publish(&series, result.clone());
                        previous = Some(result);
                    }
                    match receive.recv_timeout(Duration::from_millis(500)) {
                        Err(RecvTimeoutError::Timeout) => continue,
                        next => break next.map_err(|_| std::sync::mpsc::RecvError),
                    }
                };
            }
        });
        send
    }

    /// Read the latest error details from an active run, bounded by epoch milliseconds, and
    /// of the given types only when there are any (the errors chart's series).
    #[allow(clippy::type_complexity)]
    pub fn error_history(
        &self,
        publish: impl Fn(&([i64; 2], Vec<String>), Result<Vec<Value>, Error>) + Send + 'static,
    ) -> std::sync::mpsc::Sender<Option<([i64; 2], Vec<String>)>> {
        let pg_time = |ms: i64| ms.saturating_sub(PG_EPOCH_MS).saturating_mul(1000);
        self.history_selection(
            move |(range, _): &([i64; 2], Vec<String>)| pg_time(range[1]),
            move |db, id, selection, until| {
                let (range, types) = selection;
                publish(
                    selection,
                    super::dashboard::latest_errors(db, id, pg_time(range[0]), until, types)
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
        let id = self.id().to_owned();
        std::thread::spawn(move || {
            let mut next = receive.recv();
            while let Ok(selection) = next {
                let Some(series) = selection else {
                    next = receive.recv();
                    continue;
                };
                let until = through(&series);
                let read = || query(&db.store, &id, &series, until);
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
        outcome: &std::result::Result<Outcome, String>,
        stopped: bool,
    ) -> Result<(), Error> {
        let id = self.entry["id"].as_str().unwrap().to_owned();
        let end = millis();
        self.entry["endedMs"] = json!(end);
        let delivery = outcome.as_ref().map_err(Clone::clone).and_then(|outcome| {
            for (field, value) in &outcome.fields {
                self.entry[*field] = value.clone();
            }
            outcome.delivered.clone()
        });
        let result = (|| {
            let mut payload = json!({"coverage_only":true, "allow_incomplete":delivery.is_err() || self.entry["degraded"] == true});
            if self.publication.is_none() {
                payload["generator_hardware"] = self
                    .entry
                    .get("generatorHardware")
                    .cloned()
                    .unwrap_or_else(|| hardware(&self.location));
            }
            let coverage = finalize(&self.db.store, &id, &payload)?;
            let totals = totals(&self.db.store, &id, &self.entry)?;
            if self.entry["generators"].is_array() {
                self.entry["maxVus"] = json!(peak_users(&self.db.store, &id)?);
            }
            self.entry["totals"] = totals;
            self.entry["coverage"] = coverage.clone();
            let bounds = self.db.store.admin(
                &format!("/runs/{id}/query"),
                &json!({"table":"summary_bounds"}),
            )?;
            for (key, field) in [("firstSampleMs", "min_us"), ("lastSampleMs", "max_us")] {
                self.entry[key] = json!(bounds[field].as_i64().map(|us| us / 1000 + 946684800000));
            }
            self.entry["status"] = json!(if coverage["run_complete"] != true
                || self.entry["degraded"] == true
            {
                "incomplete"
            } else if outcome.as_ref().is_ok_and(|outcome| outcome.failed) {
                "failed"
            } else if stopped {
                "stopped"
            } else if outcome
                .as_ref()
                .is_ok_and(|outcome| outcome.thresholds_failed)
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
        if let Some((stage, root)) = self.publication {
            result?;
            drop(self.db);
            let _lock = lock_catalog(&root)?;
            edit::ids_to_repair(&root, std::slice::from_ref(&id))?;
            std::fs::rename(stage.path().join(&id), root.join(&id)).map_err(|e| e.to_string())?;
            return edit::recover_index(&root).map_err(Error::from);
        }
        if self.entry["totals"].is_object() {
            // The dashboard is derived. A failed cache write can be retried on open.
            let _ = super::dashboard(&self.root, &id);
        }
        result.map_err(Error::from)
    }
}

pub(super) fn finalize(db: &bt_local_db::Embedded, id: &str, payload: &Value) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match db.admin(&format!("/runs/{id}/prepare-finalize"), payload) {
            Err(e) if e.starts_with("409 pending samples") && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
            }
            result => {
                result?;
                return db.admin(&format!("/runs/{id}/finalize"), payload);
            }
        }
    }
}

const PG_EPOCH_MS: i64 = 946_684_800_000;
/// Same rolling window as Studio's live scatter.
const SCATTER_LIMIT: usize = 250_000;

fn scatter_points(
    db: &bt_local_db::Embedded,
    path: &str,
    series: &Series,
    start: i64,
    end: i64,
    capacity: usize,
) -> Result<Vec<ScatterPoint>> {
    let (kind, name, parent) = series;
    let (table, filters) = match kind.as_str() {
        "transaction" => ("transactions", json!({"transaction_name":name})),
        "request" | "custom" => (
            "requests_raw",
            json!({"sampler_name":name,"transaction_name":parent}),
        ),
        _ => return Err("Unknown scatter series kind".into()),
    };
    latest_scatter(start, end, capacity, |left, right, limit| {
        db.admin(
            path,
            &json!({
                "table": table, "filters": filters, "columns": ["time", "response_time", "success"],
                "start_us": left, "end_us": right, "limit": limit,
            }),
        )
    })
}

fn latest_scatter(
    start: i64,
    mut end: i64,
    capacity: usize,
    mut query: impl FnMut(i64, i64, usize) -> Result<Value>,
) -> Result<Vec<ScatterPoint>> {
    let mut points = Vec::new();
    let mut span = 1_000_000i64;
    // Work backwards through disjoint [left, end) windows. The store sorts
    // only the rows it returns, so retry an overflowing window from the right.
    const BATCH: usize = 8192;
    while end > start && points.len() < capacity {
        let left = end.saturating_sub(span).max(start);
        let remaining = capacity - points.len();
        let limit = if end - left == 1 {
            remaining
        } else {
            BATCH + 1
        };
        let answer = query(left, end, limit)?;
        let rows = answer["rows"].as_array().ok_or("Missing scatter rows")?;
        if rows.len() > BATCH && end - left > 1 {
            span = (end - left) / 2;
            continue;
        }
        for row in rows.iter().rev().take(remaining) {
            let time = row[0].as_i64().ok_or("Missing sample timestamp")?;
            let duration = row[1].as_i64().ok_or("Missing sample duration")?;
            let ok = row[2].as_bool().ok_or("Missing sample outcome")?;
            points.push(ScatterPoint {
                at_ms: time / 1000 + PG_EPOCH_MS,
                duration_us: duration * 1000,
                ok,
            });
        }
        end = left;
        if rows.len() < BATCH / 2 {
            span = span.saturating_mul(2);
        }
    }
    points.reverse();
    Ok(points)
}

#[test]
fn live_scatter_reads_newest_windows_and_preserves_timestamp_ties() {
    let samples = [
        (0, 1),
        (999_999, 2),
        (999_999, 3),
        (1_000_000, 4),
        (1_999_999, 5),
    ];
    let mut overflow = true;
    let points = latest_scatter(0, 2_000_000, 4, |left, end, limit| {
        if std::mem::take(&mut overflow) {
            assert_eq!((left, end), (1_000_000, 2_000_000));
            // A truncated store response does not necessarily include the newest rows.
            return Ok(json!({"rows":vec![json!([left, 4, true]);limit]}));
        }
        let rows: Vec<_> = samples
            .iter()
            .filter(|(at, _)| (left..end).contains(at))
            .map(|(at, ms)| json!([at, ms, true]))
            .collect();
        Ok(json!({"rows":rows}))
    })
    .unwrap();
    assert_eq!(
        points.iter().map(|p| p.duration_us).collect::<Vec<_>>(),
        [2000, 3000, 4000, 5000]
    );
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

fn aggregate(rows: &[Value], peak: &Value, timings: &Value, sampler: bool) -> Value {
    let count: u64 = rows.iter().map(|r| r["count"].as_u64().unwrap_or(0)).sum();
    let errors: u64 = rows.iter().map(|r| r["errors"].as_u64().unwrap_or(0)).sum();
    let mut out = json!({"count":count,"errors":errors,"maxRpm":peak});
    out["avg"] = if timings.is_null() {
        // Retained aggregate-only runs have no histogram. Their series means
        // describe successful samples, so failed requests carry no weight.
        let mut weighted = 0.0;
        let mut n = 0;
        for row in rows {
            if let Some(avg) = row["avg"].as_f64() {
                let success = row["count"]
                    .as_u64()
                    .unwrap_or(0)
                    .saturating_sub(row["errors"].as_u64().unwrap_or(0));
                weighted += avg * success as f64;
                n += success;
            }
        }
        json!((n > 0).then_some(weighted / n as f64))
    } else {
        timings["avg"].clone()
    };
    for (i, field) in ["p50", "p75", "p90", "p95", "p99"].into_iter().enumerate() {
        out[field] = timings["percentiles"][i].clone();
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
        for field in ["min", "max", "avg"] {
            if out[field].is_null() {
                out[field] = json!(0);
            }
        }
    }
    out
}
// Native runs report successful durations. NeoLoad includes failures, even
// when a timeout is the longest observation in the run.
pub(super) fn include_failed(metadata: &Value) -> bool {
    (metadata["includeFailedTimings"] == true || metadata["neoLoadMetrics"].is_boolean())
        && metadata["rawCleared"] != true
}

pub(super) fn inclusive_histograms(
    db: &bt_local_db::Embedded,
    id: &str,
    start: i64,
    end: i64,
) -> Result<Vec<Value>> {
    let mut groups = Vec::new();
    for source in ["requests", "transactions"] {
        let result = db.admin(
            &format!("/runs/{id}/query"),
            &json!({"table":"window_statistics","source":source,"start_us":start,"end_us":end}),
        )?;
        for r in result["rows"]
            .as_array()
            .ok_or("missing window statistics")?
        {
            groups.push(
                json!({"transaction":r[0],"sampler":r[1],"count":r[2],"failed":r[3],"bins":r[4]}),
            );
        }
    }
    Ok(groups)
}

fn apply_timings(row: &mut Value, bins: &[(i64, u64)]) {
    let n: u64 = bins.iter().map(|b| b.1).sum();
    if n == 0 {
        return;
    }
    let sum: f64 = bins.iter().map(|b| b.0 as f64 * b.1 as f64).sum();
    row["min"] = json!(bins[0].0);
    row["max"] = json!(bins.last().unwrap().0);
    row["avg"] = json!(sum / n as f64);
    let at = |rank: u64| {
        let mut seen = 0;
        bins.iter()
            .find(|b| {
                seen += b.1;
                seen > rank
            })
            .unwrap()
            .0 as f64
    };
    for pct in [50, 75, 90, 95, 99] {
        let pos = (n - 1) as f64 * pct as f64 / 100.;
        let lo = at(pos.floor() as u64);
        row[format!("p{pct}")] = json!((at(pos.ceil() as u64) - lo).mul_add(pos.fract(), lo));
    }
}

fn include_failures(
    db: &bt_local_db::Embedded,
    id: &str,
    metadata: &Value,
    requests: &mut [Value],
    transactions: &mut [Value],
    mut totals: Option<&mut Value>,
) -> Result<()> {
    if !include_failed(metadata) {
        return Ok(());
    }
    let bound = |key: &str, offset: i64| {
        metadata[key]
            .as_i64()
            .and_then(|ms| ms.checked_sub(PG_EPOCH_MS))
            .and_then(|ms| ms.checked_add(offset))
            .and_then(|ms| ms.checked_mul(1000))
            .ok_or("invalid timing bounds")
    };
    let start = bound("startedMs", 0)?;
    let end = bound("endedMs", 1)?;
    let mut groups = std::collections::BTreeMap::new();
    for r in inclusive_histograms(db, id, start, end)? {
        let bins: Vec<(i64, u64)> =
            serde_json::from_value(r["bins"].clone()).map_err(|e| e.to_string())?;
        let tx = r["transaction"].as_str().map(str::to_owned);
        let key = match r["sampler"].as_str() {
            Some(name) => (false, name.to_owned(), tx),
            None => (true, tx.unwrap_or_default(), None),
        };
        groups.insert(key, bins);
    }
    for (kind, rows) in [("requests", requests), ("transactions", transactions)] {
        let mut pooled = std::collections::BTreeMap::<i64, u64>::new();
        for row in rows {
            let key = (
                kind == "transactions",
                row["name"].as_str().unwrap_or_default().to_owned(),
                row["parent"].as_str().map(str::to_owned),
            );
            if let Some(bins) = groups.remove(&key) {
                apply_timings(row, &bins);
                if totals.is_some() {
                    for (ms, count) in bins {
                        *pooled.entry(ms).or_default() += count;
                    }
                }
            }
        }
        if let Some(out) = totals.as_deref_mut() {
            apply_timings(&mut out[kind], &pooled.into_iter().collect::<Vec<_>>());
        }
    }
    Ok(())
}

fn totals(db: &bt_local_db::Embedded, id: &str, metadata: &Value) -> Result<Value> {
    let (mut requests, mut transactions) = series_statistics(db, id)?;
    let peaks = db.admin(
        &format!("/runs/{id}/query"),
        &json!({"table":"run_peaks","start_us":0,"end_us":i64::MAX/2}),
    )?;
    let (request_timings, transaction_timings) = db.pooled_timings(id)?;
    let mut out = json!({
        "requests": aggregate(&requests, &peaks["requests_max_rpm"], &request_timings, true),
        "transactions": aggregate(&transactions, &peaks["transactions_max_rpm"], &transaction_timings, false),
    });
    include_failures(
        db,
        id,
        metadata,
        &mut requests,
        &mut transactions,
        Some(&mut out),
    )?;
    Ok(out)
}

fn series_statistics(db: &bt_local_db::Embedded, id: &str) -> Result<(Vec<Value>, Vec<Value>)> {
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
    let requests: Vec<_> = requests["rows"].as_array().ok_or("missing final request statistics")?.iter().map(|r| {
        let p = &r[7];
        let time = |i:usize| if p.is_array() {r[i].clone()} else {Value::Null};
        json!({"name":r[0],"parent":r[1],"count":r[2],"errors":r[3],"min":time(4),"max":time(5),"avg":time(6),"p50":p[0],"p75":p[1],"p90":p[2],"p95":p[3],"p99":p[4]})
    }).collect();
    let transactions: Vec<_> = transactions["rows"].as_array().ok_or("missing final transaction statistics")?.iter().map(|r|
        json!({"name":r[1],"min":r[2],"avg":r[3],"p50":r[4],"p75":r[5],"p90":r[6],"p95":r[7],"p99":r[8],"max":r[9],"maxRpm":r[10],"count":r[11],"errors":r[12]})
    ).collect();
    Ok((requests, transactions))
}

pub(super) fn statistics(db: &bt_local_db::Embedded, id: &str, metadata: &Value) -> Result<Value> {
    let (mut requests, mut transactions) = series_statistics(db, id)?;
    include_failures(db, id, metadata, &mut requests, &mut transactions, None)?;
    Ok(json!({"requests":requests,"transactions":transactions}))
}

pub(super) fn detail(root: &Path, id: &str) -> Result<Value> {
    let db = super::stores::sealed(root, id)?;
    statistics(
        &db,
        id,
        &read(&root.join(id).join("run.json")).unwrap_or_default(),
    )
}
fn peak_users(db: &bt_local_db::Embedded, id: &str) -> Result<Option<i64>> {
    let vus = db.admin(&format!("/runs/{id}/query"), &json!({"table":"virtual_users_totals","bucket_us":1000000,"start_us":0,"end_us":i64::MAX/2}))?;
    let max_vus = vus["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r[1].as_i64())
        .max();
    Ok(max_vus)
}

pub(super) fn inspect(root: &Path, id: &str) -> Result<Value> {
    let db = bt_local_db::Embedded::open(root, key()?, true)?;
    let bundle = db.admin(&format!("/runs/{id}/bundle"), &json!({}))?;
    let totals = totals(
        &db,
        id,
        &read(&root.join(id).join("run.json")).unwrap_or_default(),
    )?;
    let max_vus = peak_users(&db, id)?;
    let start = bundle["origin_us"].as_i64().ok_or("missing bundle start")?;
    Ok(
        json!({"id":id,"name":id,"description":"","test":"","rawCleared":totals["requests"]["count"].as_u64().unwrap_or(0)>0 && !bt_local_db::Embedded::has_request_blocks(&super::archive::bundle_dir(root,id))?,"seconds":bundle["frontier_us"].as_i64().map(|end|(end-start).max(0) as f64/1e6),"startedMs":start/1000+946684800000i64,"maxVus":max_vus,"totals":totals,
        "status":if bundle["unknown"]==true || bundle["gaps"].as_array().is_some_and(|v| !v.is_empty()) {"incomplete"}else{"finished"}}),
    )
}

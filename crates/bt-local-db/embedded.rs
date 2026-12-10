// This adapter is included inside Enterprise's service module by the sync tool.
pub struct Embedded(
    Arc<Service>,
    Option<(std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>)>,
);
impl Drop for Embedded {
    fn drop(&mut self) {
        if let Some((stop, worker)) = self.1.take() {
            drop(stop);
            let _ = worker.join();
        }
    }
}

#[derive(Default)]
pub struct RequestTiming {
    pub sent: i64,
    pub received: i64,
    pub count: i64,
    pub errors: i64,
    /// Sum and denominator of the non-null response times (milliseconds).
    pub sum: i64,
    pub observed: i64,
    pub min: Option<i64>,
    pub max: Option<i64>,
}

impl Embedded {
    pub fn open(root: &Path, admin: String, readonly: bool) -> Result<Self> {
        if !readonly {
            fs::create_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?;
        }
        let service = Arc::new(Service {
            root: root.to_owned(),
            admin,
            readonly,
            runs: Default::default(),
            load_gate: Default::default(),
            sealed_answers: Default::default(),
        });
        // Advance watermarks and publish periodic checkpoints during idle intervals too.
        if readonly {
            return Ok(Self(service, None));
        }
        let weak = Arc::downgrade(&service);
        let (stop, shutdown) = std::sync::mpsc::channel::<()>();
        let worker = std::thread::Builder::new()
            .name("bt-db-checkpoints".into())
            .spawn(move || {
                while matches!(
                    shutdown.recv_timeout(Duration::from_millis(100)),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                ) {
                    let Some(service) = weak.upgrade() else { break };
                    let runs: Vec<_> = service.runs.lock().unwrap().values().cloned().collect();
                    for run in runs {
                        if let Ok(mut state) = run.state.try_write() {
                            if !matches!(
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                                    || state.tick()
                                )),
                                Ok(Ok(()))
                            ) {
                                state.halted = true;
                            }
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self(service, Some((stop, worker))))
    }

    /// Pin only the verified portable inventory for offline maintenance. The Studio
    /// metadata and indexes can then be published alongside the new bundle in one swap.
    pub fn snapshot_bundle(root: &Path, id: &str, dest: &Path) -> Result<Value> {
        let source = bundle::locate(&root.join(id)).ok_or("Run has no sealed bundle")?;
        let marker = bundle::inspect(&source, id)?;
        fs::create_dir(dest).map_err(|e| e.to_string())?;
        for name in marker["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap())
            .chain(std::iter::once("bundle.json"))
        {
            if fs::hard_link(source.join(name), dest.join(name)).is_err() {
                fs::copy(source.join(name), dest.join(name)).map_err(|e| e.to_string())?;
            }
        }
        Ok(marker)
    }

    /// Verify that every checkpoint only refers to segments inside the supplied inventory.
    pub fn validate_import(dir: &Path, id: &str) -> Result<()> {
        let marker = bundle::inspect(dir, id)?;
        let segments: BTreeMap<_, _> = marker["files"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| entry["metadata"] != true)
            .map(|entry| {
                (
                    entry["name"].as_str().unwrap(),
                    entry["bytes"].as_u64().unwrap(),
                )
            })
            .collect();
        std::panic::catch_unwind(|| -> Result<()> {
            for n in 0..storage::live::delta_count(dir) {
                let delta = storage::live::read_delta(dir, n);
                for key in ["files", "blocks"] {
                    for entry in delta[key]
                        .as_array()
                        .ok_or("Invalid checkpoint inventory")?
                    {
                        let name = entry["file"].as_str().ok_or("Missing segment name")?;
                        let size = segments.get(name).ok_or("Unlisted checkpoint segment")?;
                        let end = if key == "files" {
                            entry["bytes"].as_u64()
                        } else {
                            entry["offset"]
                                .as_u64()
                                .zip(entry["length"].as_u64())
                                .and_then(|(offset, length)| offset.checked_add(length))
                        };
                        if end.is_none_or(|end| end > *size) {
                            return Err("Invalid checkpoint segment extent".into());
                        }
                    }
                }
            }
            Ok(())
        })
        .map_err(|_| "Invalid checkpoint inventory".to_string())?
    }

    /// The raw stream can be removed while its one-second aggregates remain.
    /// Check checkpoint inventories without reading any samples.
    pub fn has_request_blocks(bundle: &Path) -> Result<bool> {
        std::panic::catch_unwind(|| {
            (0..storage::live::delta_count(bundle)).any(|n| {
                let delta = storage::live::read_delta(bundle, n);
                delta["blocks"]
                    .as_array()
                    .is_some_and(|blocks| blocks.iter().any(|b| b["stream"] == "requests_raw"))
            })
        })
        .map_err(|_| "Invalid checkpoint inventory".into())
    }

    /// Use Enterprise's sealed-to-new-directory rewrite directly. The caller
    /// publishes the new bundle and run metadata together after verification.
    pub fn rewrite_snapshot(
        source: &Path,
        dest: &Path,
        id: &str,
        target: &str,
        range: Option<(i64, i64)>,
        streams: &[&str],
    ) -> Result<Value> {
        std::panic::catch_unwind(|| {
            if source.join(retained::NAME).exists() {
                return Err("Editing retained TimescaleDB snapshots is unsupported".into());
            }
            if let Some((start, end)) = range {
                let needed = super::optimize::retained_bytes(source, id, &[])
                    .saturating_add(super::optimize::CLEAR_HEADROOM_BYTES);
                if Self::available_bytes(source)? < needed {
                    return Err("Insufficient disk space for trimming".into());
                }
                super::trim::trim(source, dest, id, target, start, end)
            } else {
                super::optimize::clear(
                    source,
                    dest,
                    id,
                    &streams.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
                )
            }
        })
        .map_err(|_| "Unable to rewrite sealed result")?
    }

    pub fn available_bytes(path: &Path) -> Result<u64> {
        operations::disk(path)["available_bytes"]
            .as_u64()
            .ok_or_else(|| "Unable to determine free disk space".into())
    }

    pub fn replace_directory(staged: &Path, published: &Path) -> Result<()> {
        super::trim::exchange(staged, published)
    }

    /// Read sampler identities from the dictionary once, without decoding every
    /// request in an older sealed bundle that predates Studio's run metadata.
    pub fn custom_series(
        &self,
        id: &str,
    ) -> Result<std::collections::BTreeSet<(String, Option<String>)>> {
        let run = self.0.load(id)?;
        let state = run.state.read().map_err(|_| "503 run lock poisoned")?;
        let files = state
            .engine
            .as_ref()
            .ok_or("missing bundle series dictionary")?;
        Ok(files
            .series
            .rows
            .iter()
            .filter(|r| r[3].as_deref() == Some(b"CUSTOM"))
            .filter_map(|r| Some((text(&r[0])?, text(&r[1]))))
            .collect())
    }

    /// Visit the persisted one-second aggregates for a sealed native bundle.
    /// False selects the general query for retained SQL snapshots.
    pub fn visit_request_seconds(
        &self,
        id: &str,
        start: i64,
        end: i64,
        mut visit: impl FnMut(i64, &str, Option<&str>, &RequestTiming),
    ) -> Result<bool> {
        crate::engine::memory::admit("/query")?;
        let _profile = crate::engine::profile::span("q_studio_request_seconds");
        let run = self.0.load(id)?;
        let state = run.state.read().map_err(|_| "503 run lock poisoned")?;
        if state.halted {
            return Err("503 run halted; restart required".into());
        }
        if !state.sealed
            || state.root.join(retained::NAME).exists()
            || !state.open_groups.is_empty()
        {
            return Ok(false);
        }
        let files = state.engine.as_ref().ok_or("missing sealed bundle")?;
        let mut labels = HashMap::with_capacity(files.labels.len());
        for (&id, row) in &files.labels {
            let label = |i: usize| -> Result<Option<String>> {
                row.get(i)
                    .ok_or("missing request chart label")?
                    .as_deref()
                    .map(|bytes| std::str::from_utf8(bytes).map(str::to_owned))
                    .transpose()
                    .map_err(|e| e.to_string())
            };
            labels.insert(id, (label(0)?.unwrap_or_default(), label(1)?));
        }
        // Limit temporary state for long runs, even when the chart interval spans
        // minutes. Late blocks for the same series/second must be summed first.
        let seconds_per_batch = (48_000 / labels.len().max(1)).clamp(1, 3600) as i64;
        let mut left = start;
        while left < end {
            let right = left.saturating_add(seconds_per_batch * 1_000_000).min(end);
            let mut seconds = BTreeMap::<(i64, u32), RequestTiming>::new();
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                // Enterprise aggregate_state: bucket, group_id, count, errors,
                // rt_sum, rt_n, received, sent, min, max. scan_numeric preserves nullable cells.
                files.scan_numeric(
                    "aggregate_state",
                    left,
                    right,
                    &[0, 1, 2, 3, 5, 6, 11, 13, 15, 16],
                    |v| {
                        let key = (v[0].unwrap(), v[1].unwrap() as u32);
                        let s = seconds.entry(key).or_default();
                        s.sent += v[7].unwrap_or(0);
                        s.received += v[6].unwrap_or(0);
                        s.count += v[2].unwrap();
                        s.errors += v[3].unwrap();
                        s.sum += v[4].unwrap();
                        s.observed += v[5].unwrap();
                        if let Some(x) = v[8] {
                            s.min = Some(s.min.map_or(x, |old| old.min(x)));
                        }
                        if let Some(x) = v[9] {
                            s.max = Some(s.max.map_or(x, |old| old.max(x)));
                        }
                    },
                );
            }))
            .map_err(|_| "503 storage read failed")?;
            for ((time, id), stats) in seconds {
                // Legacy streams without a label dictionary use the numeric name.
                let (name, parent) = labels.entry(id).or_insert_with(|| (id.to_string(), None));
                visit(time, name, parent.as_deref(), &stats);
            }
            left = right;
        }
        Ok(true)
    }

    /// Visit completion times, outcomes, response durations and byte counts for a zoom window.
    pub fn visit_raw_timings(
        &self,
        id: &str,
        start: i64,
        end: i64,
        mut visit: impl FnMut(i64, &str, Option<&str>, bool, Option<i64>, i64, i64),
    ) -> Result<()> {
        crate::engine::memory::admit("/query")?;
        let run = self.0.load(id)?;
        let state = run.state.read().map_err(|_| "503 run lock poisoned")?;
        if state.halted {
            return Err("503 run halted".into());
        }
        let engine = state.engine.as_ref().ok_or("409 shared engine required")?;
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let labels: Vec<_> = engine
                .series
                .rows
                .iter()
                .map(|row| {
                    (
                        text(&row[0]).unwrap_or_default(),
                        text(&row[1]),
                        row[2].as_deref() == Some(&[0]),
                    )
                })
                .collect();
            engine.scan_numeric("requests_raw", start, end, &[0, 1, 2, 3, 6], |r| {
                let (name, parent, failed) = &labels[r[1].unwrap() as usize];
                visit(
                    r[0].unwrap(),
                    name,
                    parent.as_deref(),
                    *failed,
                    r[4],
                    r[2].unwrap_or(0),
                    r[3].unwrap_or(0),
                );
            });
        }))
        .map_err(|_| "503 invalid raw timing data".into())
    }

    /// Visit the completion time, outcome and response time (milliseconds) of each raw sample
    /// from `start` to `end` of the series `wanted` accepts by sampler name, transaction name
    /// and response code. Series are chosen once from the run's dictionary, so the scan reads
    /// three numeric columns and builds nothing per sample it skips.
    pub fn visit_series_timings(
        &self,
        id: &str,
        start: i64,
        end: i64,
        wanted: impl Fn(&str, Option<&str>, Option<&str>) -> bool,
        mut visit: impl FnMut(i64, bool, Option<i64>),
    ) -> Result<()> {
        crate::engine::memory::admit("/query")?;
        let run = self.0.load(id)?;
        let state = run.state.read().map_err(|_| "503 run lock poisoned")?;
        if state.halted {
            return Err("503 run halted".into());
        }
        let engine = state.engine.as_ref().ok_or("409 shared engine required")?;
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // Some(ok) for a series of the samples asked for; None for any other.
            let picked: Vec<Option<bool>> = engine
                .series
                .rows
                .iter()
                .map(|row| {
                    let sampler = text(&row[0]).unwrap_or_default();
                    let transaction = text(&row[1]);
                    let code = text(&row[3]);
                    wanted(&sampler, transaction.as_deref(), code.as_deref())
                        .then(|| row[2].as_deref() != Some(&[0]))
                })
                .collect();
            if picked.iter().all(Option::is_none) {
                return;
            }
            engine.scan_numeric("requests_raw", start, end, &[0, 1, 6], |r| {
                if let Some(Some(ok)) = picked.get(r[1].unwrap() as usize) {
                    visit(r[0].unwrap(), *ok, r[2]);
                }
            });
        }))
        .map_err(|_| "503 invalid raw timing data".into())
    }

    /// Visit the completion time, outcome and response time (milliseconds) of each sample of
    /// the transaction `name` from `start` to `end`, as [`Self::visit_series_timings`] does
    /// for requests.
    pub fn visit_transaction_timings(
        &self,
        id: &str,
        start: i64,
        end: i64,
        name: &str,
        mut visit: impl FnMut(i64, bool, Option<i64>),
    ) -> Result<()> {
        crate::engine::memory::admit("/query")?;
        let run = self.0.load(id)?;
        let state = run.state.read().map_err(|_| "503 run lock poisoned")?;
        if state.halted {
            return Err("503 run halted".into());
        }
        let engine = state.engine.as_ref().ok_or("409 shared engine required")?;
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            engine.scan_projected("transactions", start, end, &[0, 3, 4, 7], |r| {
                if r[3].as_deref() == Some(name.as_bytes()) {
                    visit(
                        i64v(r[0].as_deref().unwrap()),
                        r[4].as_deref().is_some_and(|v| v[0] != 0),
                        r[7].as_deref().map(|v| i64::from(i32v(v))),
                    );
                }
            });
        }))
        .map_err(|_| "503 invalid transaction timing data".into())
    }

    /// The distinct (response code, response message) pairs of the errors from `start` to
    /// `end`: what the error chart's types are made of. A run that wrote per-second error
    /// counts beside its errors is read from those for the whole seconds of the range; only
    /// the partial seconds at its edges, or an older run's whole range, read the error rows.
    /// None for a run that is not sealed yet.
    pub fn error_pairs(
        &self,
        id: &str,
        start: i64,
        end: i64,
    ) -> Result<Option<std::collections::BTreeSet<(Option<String>, Option<String>)>>> {
        crate::engine::memory::admit("/query")?;
        let run = self.0.load(id)?;
        let state = run.state.read().map_err(|_| "503 run lock poisoned")?;
        if state.halted {
            return Err("503 run halted".into());
        }
        // A run still being written: its `error_groups` query scans outside the run lock,
        // which ingestion needs, so it is asked instead.
        if !state.sealed {
            return Ok(None);
        }
        let engine = state.engine.as_ref().ok_or("409 shared engine required")?;
        let mut pairs = std::collections::BTreeSet::new();
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut raw = |from: i64, to: i64| {
                if from < to {
                    engine.scan_projected("requests_error", from, to, &[0, 6, 11], |r| {
                        pairs.insert((text(&r[6]), text(&r[11])));
                    });
                }
            };
            let left = (start + 999_999).div_euclid(1_000_000) * 1_000_000;
            let right = end.div_euclid(1_000_000) * 1_000_000;
            if state.config[error_groups::FLAG] != true || left >= right {
                raw(start, end);
                return;
            }
            raw(start, left);
            raw(right, end);
            engine.scan_projected(error_groups::STREAM, left, right, &[0, 3, 4], |r| {
                pairs.insert((text(&r[3]), text(&r[4])));
            });
        }))
        .map_err(|_| "503 invalid error data")?;
        Ok(Some(pairs))
    }

    pub fn dispatch(
        &self,
        path: &str,
        headers: &HashMap<String, String>,
        body: &[u8],
    ) -> Result<Value> {
        crate::engine::memory::admit(path)?;
        // Enterprise catches panics per HTTP connection. In process, this call is that boundary.
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.0.dispatch(path, headers, body)
        }))
        .unwrap_or_else(|_| Err("500 storage engine panicked".into()))
    }

    /// Run-wide means and percentiles of successful timings, for samplers and transactions respectively.
    /// Retained SQL snapshots contain final aggregates but no latency distributions.
    pub fn pooled_timings(&self, id: &str) -> Result<(Value, Value)> {
        crate::engine::memory::admit("/query")?;
        let run = self.0.load(id)?;
        let state = run.state.read().map_err(|_| "503 run lock poisoned")?;
        if state.halted {
            return Err("503 run halted".into());
        }
        if state.root.join(retained::NAME).exists() {
            return Ok((Value::Null, Value::Null));
        }
        let engine = state.engine.as_ref().ok_or("409 shared engine required")?;
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut requests = Hist::default();
            // Read the same success histograms as the per-sampler final statistics.
            // They remain available when the raw requests are cleared.
            for stream in ["histograms_1s", storage::live::SUCCESS_HISTOGRAMS] {
                engine.scan_projected(stream, 0, i64::MAX, &[0, 3], |row| {
                    for (ms, count) in stats::hist_decode(row[3].as_ref().unwrap()) {
                        requests.add(ms, count);
                    }
                });
            }
            for groups in state.open_groups.values() {
                for group in groups.values() {
                    requests.merge(&group.success);
                }
            }
            let mut transactions = Hist::default();
            engine.scan_projected("transactions", 0, i64::MAX, &[0, 3, 4, 7], |row| {
                if row[3].is_some()
                    && row[4].as_deref() == Some(&[1])
                    && let Some(ms) = &row[7]
                {
                    transactions.add(i32v(ms), 1);
                }
            });
            let summary = |hist: &Hist| {
                let (sum, count) = hist.iter().fold((0i128, 0u64), |(sum, count), (ms, n)| {
                    (sum + i128::from(ms) * i128::from(n), count + n)
                });
                json!({"avg": (count > 0).then(|| sum as f64 / count as f64),
                       "percentiles": stats::percentiles(hist)})
            };
            (summary(&requests), summary(&transactions))
        }))
        .map_err(|_| "503 invalid latency distribution".into())
    }

    /// Counts and exact histograms for [start_us, end_us), per (transaction, sampler), or per
    /// transaction with `sampler` absent. Enterprise's `window_statistics` also bins failed
    /// timings; final statistics use successful timings only, and so do these.
    pub fn window_histograms(&self, id: &str, start: i64, end: i64) -> Result<Vec<Value>> {
        crate::engine::memory::admit("/query")?;
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.read_histograms(id, start, end)
        }))
        .map_err(|_| "503 invalid window data")?
    }

    fn read_histograms(&self, id: &str, start: i64, end: i64) -> Result<Vec<Value>> {
        #[derive(Default)]
        struct Group {
            count: i64,
            failed: i64,
            bins: BTreeMap<i64, u64>,
        }
        impl Group {
            fn add(&mut self, success: Option<bool>, time: Option<i64>) {
                self.count += 1;
                if success == Some(false) {
                    self.failed += 1;
                } else if let Some(time) = time {
                    *self.bins.entry(time).or_default() += 1;
                }
            }
        }
        let run = self.0.load(id)?;
        let state = run.state.read().map_err(|_| "503 run lock poisoned")?;
        if state.halted {
            return Err("503 run halted".into());
        }
        let engine = state.engine.as_ref().ok_or("409 shared engine required")?;
        let mut by_series = HashMap::<usize, Group>::new();
        engine.scan_numeric("requests_raw", start, end, &[0, 1, 6], |r| {
            let series = r[1].unwrap() as usize;
            let success = engine.series.rows[series][2].as_ref().map(|b| b[0] != 0);
            by_series.entry(series).or_default().add(success, r[2]);
        });
        let mut groups = BTreeMap::<(Option<String>, Option<String>), Group>::new();
        for (series, part) in by_series {
            let row = &engine.series.rows[series];
            let group = groups.entry((text(&row[1]), text(&row[0]))).or_default();
            group.count += part.count;
            group.failed += part.failed;
            for (time, n) in part.bins {
                *group.bins.entry(time).or_default() += n;
            }
        }
        let mut transactions = BTreeMap::<Option<String>, Group>::new();
        engine.scan_projected("transactions", start, end, &[0, 3, 4, 7], |r| {
            transactions.entry(text(&r[3])).or_default().add(
                r[4].as_ref().map(|v| v[0] != 0),
                r[7].as_ref().map(|v| i32v(v) as i64),
            );
        });
        let row = |transaction: Option<String>, sampler: Option<String>, g: Group| {
            json!({"transaction":transaction,"sampler":sampler,"count":g.count,"failed":g.failed,
                "bins":g.bins.into_iter().collect::<Vec<_>>()})
        };
        Ok(groups
            .into_iter()
            .map(|((transaction, sampler), g)| row(transaction, sampler, g))
            .chain(transactions.into_iter().map(|(name, g)| row(name, None, g)))
            .collect())
    }

    pub fn admin(&self, path: &str, body: &Value) -> Result<Value> {
        self.dispatch(
            path,
            &HashMap::from([("authorization".into(), format!("Bearer {}", self.0.admin))]),
            &serde_json::to_vec(body).map_err(|e| e.to_string())?,
        )
    }
}

#[cfg(test)]
mod compatibility {
    use super::*;

    #[test]
    fn sealed_request_seconds_merge_late_fragments_and_missing_timings() {
        let root = std::env::temp_dir().join(format!("bt-chart-seconds-{}", now_inc()));
        let token = "admin".repeat(8);
        let db = Embedded::open(&root, token.clone(), false).unwrap();
        db.admin(
            "/runs/create",
            &json!({"run_id":"chart","source_tokens":["token".repeat(8)],"origin_us":0}),
        )
        .unwrap();
        let run = db.0.load("chart").unwrap();
        {
            let mut state = run.state.write().unwrap();
            let files = state.engine.as_mut().unwrap();
            files
                .labels
                .insert(7, vec![Some(b"GET".to_vec()), Some(b"Browse".to_vec())]);
            let timed = Stats {
                count: 2,
                min: Some(4),
                max: Some(9),
                sum: [13, 0, 0, 0, 0],
                n: [2, 0, 0, 0, 0],
                ..Default::default()
            };
            let missing = Stats {
                count: 1,
                errors: 1,
                ..Default::default()
            };
            for row in [
                timed.row(0, 7, false),
                missing.row(0, 7, false),
                missing.row(1_000_000, 7, false),
                timed.row(2_000_000, 7, false),
            ] {
                files.auxiliary("aggregate_state", vec![row], stats::columns(false));
            }
        }
        db.admin(
            "/runs/chart/finalize",
            &json!({"allow_incomplete":true,"coverage_only":true}),
        )
        .unwrap();
        drop(run);
        drop(db);
        let db = Embedded::open(&root, token, true).unwrap();
        let mut rows = Vec::new();
        assert!(
            db.visit_request_seconds("chart", 0, 2_000_000, |time, name, parent, s| {
                assert_eq!((name, parent), ("GET", Some("Browse")));
                rows.push((time, s.count, s.errors, s.sum, s.observed, s.min, s.max));
            })
            .unwrap()
        );
        assert_eq!(
            rows,
            vec![
                (0, 3, 1, 13, 2, Some(4), Some(9)),
                (1_000_000, 1, 1, 0, 0, None, None)
            ]
        );
        drop(db);
        fs::remove_dir_all(root).unwrap();
    }

    // Studio keeps a sealed run open between reads (bt-results' `stores`). A run directory
    // replaced meanwhile, as a trim or a re-import does, is read anew, not from the old index.
    #[test]
    fn a_kept_open_store_reads_a_replaced_run_directory_anew() {
        let base = std::env::temp_dir().join(format!("bt-kept-open-{}", now_inc()));
        let token = "admin".repeat(8);
        let seal = |root: &Path, errors: i64| {
            let db = Embedded::open(root, token.clone(), false).unwrap();
            db.admin(
                "/runs/create",
                &json!({"run_id":"kept","source_tokens":["token".repeat(8)],"origin_us":0}),
            )
            .unwrap();
            let run = db.0.load("kept").unwrap();
            {
                let mut state = run.state.write().unwrap();
                let files = state.engine.as_mut().unwrap();
                files
                    .labels
                    .insert(7, vec![Some(b"GET".to_vec()), Some(b"Browse".to_vec())]);
                let stats = Stats {
                    count: 3,
                    errors,
                    ..Default::default()
                };
                files.auxiliary(
                    "aggregate_state",
                    vec![stats.row(0, 7, false)],
                    stats::columns(false),
                );
            }
            db.admin(
                "/runs/kept/finalize",
                &json!({"allow_incomplete":true,"coverage_only":true}),
            )
            .unwrap();
        };
        let (shown, replacement) = (base.join("shown"), base.join("replacement"));
        seal(&shown, 1);
        seal(&replacement, 2);
        let kept = Embedded::open(&shown, token.clone(), true).unwrap();
        let errors = |db: &Embedded| {
            let mut errors = 0;
            db.visit_request_seconds("kept", 0, 1_000_000, |_, _, _, s| errors += s.errors)
                .unwrap();
            errors
        };
        assert_eq!(errors(&kept), 1);
        fs::rename(shown.join("kept"), base.join("old")).unwrap();
        fs::rename(replacement.join("kept"), shown.join("kept")).unwrap();
        assert_eq!(errors(&kept), 2);
        fs::remove_dir_all(shown.join("kept")).unwrap();
        assert!(
            kept.visit_request_seconds("kept", 0, 1, |_, _, _, _| {})
                .is_err()
        );
        drop(kept);
        fs::remove_dir_all(base).unwrap();
    }

    // Enterprise uses serde_json's default sorted keys. Studio uses preserve_order.
    // Checking against explicitly sorted JSON catches accidental Cargo feature drift.
    #[test]
    fn sealed_checkpoints_have_enterprise_checksums() {
        let root = std::env::temp_dir().join(format!("bt-embedded-checksum-{}", now_inc()));
        let db = Embedded::open(&root, "admin".repeat(8), false).unwrap();
        db.admin("/runs/create", &json!({"run_id":"order","source_tokens":["token".repeat(8)],"block_seconds":10,"origin_us":1000000})).unwrap();
        db.admin(
            "/runs/order/finalize",
            &json!({"allow_incomplete":true,"coverage_only":true}),
        )
        .unwrap();
        let data = root.join("order/data");
        for i in 0..storage::checkpoints::count(&data).unwrap() {
            let bytes = storage::checkpoints::read(&data, i);
            let raw = zstd::decode_all(bytes.as_slice()).unwrap();
            let mut record: Value = serde_json::from_slice(&raw).unwrap();
            record["payload"].sort_all_objects();
            let digest = Sha256::digest(serde_json::to_vec(&record["payload"]).unwrap());
            assert_eq!(record["sha256"], hex::encode(digest));
        }
        drop(db);
        fs::remove_dir_all(root).unwrap();
    }
}

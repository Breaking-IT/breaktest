//! Multi-run BreakTest DB service. Each producer token is scoped to one
//! immutable run/source binding; application operations require the admin token.
use super::*;
use std::sync::RwLock;
#[cfg(windows)]
use crate::platform::windows::directory_identity;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
#[cfg(unix)]
fn directory_identity(p:&Path)->Option<(u64,u64)> {fs::metadata(p).ok().map(|m|(m.dev(),m.ino()))}
struct Run {
    directory: PathBuf,
    directory_identity: (u64,u64),
    state: RwLock<State>,
    writer_gate: Mutex<()>,
    sealing_metrics: Mutex<Option<Arc<metric_charts::Snapshot>>>,
    source_by_hash: HashMap<String, usize>,
    /// Queries waiting for `state`. The lock lets a waiting writer block new
    /// readers; with several producer lanes a writer is nearly always waiting.
    readers_waiting: AtomicUsize,
    summary_cache: Mutex<std::collections::VecDeque<(String, Value)>>,
    _lock: Option<File>,
}
impl Drop for Run {
    fn drop(&mut self) {
        // A publication worker owns file handles independently of State. Join
        // its writes before releasing writer.lock or allowing directory cleanup.
        // Queued encodes only touch memory; teardown need not publish new data.
        let state=self.state.get_mut().unwrap_or_else(|e|e.into_inner());
        if let Some(engine)=&state.engine {engine.wait_publication();}
    }
}
// Clear the published sealing view on success, error and unwind.
struct SealingMetrics<'a>(&'a Mutex<Option<Arc<metric_charts::Snapshot>>>);
impl Drop for SealingMetrics<'_> {fn drop(&mut self){*self.0.lock().unwrap_or_else(|e|e.into_inner())=None;}}
struct WaitingReader<'a>(&'a AtomicUsize);
impl Drop for WaitingReader<'_> {fn drop(&mut self){self.0.fetch_sub(1,Ordering::SeqCst);}}
struct RunWrite<'a> {
    state: std::sync::RwLockWriteGuard<'a,State>,
    _gate: std::sync::MutexGuard<'a,()>,
}
impl std::ops::Deref for RunWrite<'_> {type Target=State;fn deref(&self)->&State {&self.state}}
impl std::ops::DerefMut for RunWrite<'_> {fn deref_mut(&mut self)->&mut State {&mut self.state}}
impl Run {
    fn write(&self) -> RunWrite<'_> {
        // Only one writer may wait on the RwLock. A backlog of producers must
        // not queue ahead of every live reader on writer-preferring platforms.
        let gate=self.writer_gate.lock().unwrap_or_else(|e|e.into_inner());
        let deadline = Instant::now() + Duration::from_millis(50);
        while self.readers_waiting.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_micros(200));
        }
        RunWrite {state:self.state.write().unwrap(),_gate:gate}
    }
}

struct Service {
    root: PathBuf,
    admin: String,
    readonly: bool,
    runs: Mutex<HashMap<String, Arc<Run>>>,
    load_gate: Mutex<()>,
    /// Immutable-run answers that outlive resident-run eviction, so sweeps over
    /// more published runs than the resident budget never reopen bundles.
    sealed_answers: Mutex<SealedAnswers>,
}
/// Keyed by run id, bundle directory identity and the complete request; a
/// replaced bundle has a new directory identity and never matches.
#[derive(Default)]
struct SealedAnswers {
    entries: std::collections::VecDeque<(String, (u64, u64), String, Value, usize)>,
    bytes: usize,
}
impl SealedAnswers {
    const BYTES: usize = 16 * 1024 * 1024;
    const ENTRIES: usize = 1024;
    fn get(&mut self, id: &str, identity: (u64, u64), key: &str) -> Option<Value> {
        let index = self.entries.iter().position(|e| e.0 == id && e.1 == identity && e.2 == key)?;
        let entry = self.entries.remove(index).unwrap();
        let value = entry.3.clone();
        self.entries.push_back(entry);
        Some(value)
    }
    fn put(&mut self, id: &str, identity: (u64, u64), key: String, value: Value, size: usize) {
        if let Some(index) = self.entries.iter().position(|e| e.0 == id && e.1 == identity && e.2 == key) {
            self.bytes -= self.entries.remove(index).unwrap().4;
        }
        while !self.entries.is_empty() && (self.bytes + size > Self::BYTES || self.entries.len() >= Self::ENTRIES) {
            self.bytes -= self.entries.pop_front().unwrap().4;
        }
        self.bytes += size;
        self.entries.push_back((id.into(), identity, key, value, size));
    }
}
/// Reductions of a sealed run whose answer never changes.
fn immutable_reduction(v: &Value) -> bool {
    (v["table"]=="request_analysis" && v["mode"]!="scatter") || v["table"]=="summary_bounds" || v["table"]=="run_peaks" || v["final_statistics"]==true
        || (v["table"]=="requests_aggregated_1s" && v["metrics_bucket_us"].as_i64().is_some_and(|w|w>=1_000_000))
        || (v["distinct"]==true && v["columns"]==json!(["location"]))
}
fn source_index(config: &Value) -> HashMap<String, usize> {
    config["source_token_hashes"].as_array().into_iter().flatten()
        .enumerate().filter_map(|(i,v)|v.as_str().map(|h|(h.to_owned(),i))).collect()
}
fn equal(a: &str, b: &str) -> bool {
    let a = Sha256::digest(a.as_bytes());
    let b = Sha256::digest(b.as_bytes());
    a.iter().zip(b).fold(0u8, |x, (a, b)| x | (*a ^ b)) == 0
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}
impl Service {
    fn load(&self, id: &str) -> Result<Arc<Run>> {
        if !valid_id(id) {
            return Err("400 run id".into());
        }
        if !self.root.join(id).is_dir() { return Err("404 run".into()); }
        // Opening a large historical bundle must not stall already resident
        // ingestion runs through the global registry mutex. Serialize misses
        // separately and double-check after acquiring the open gate.
        {
            let runs=self.runs.lock().unwrap();
            if let Some(r)=runs.get(id) {
                if directory_identity(&r.directory)==Some(r.directory_identity) {return Ok(r.clone());}
            }
        }
        let _opening=self.load_gate.lock().unwrap();
        let mut runs = self.runs.lock().unwrap();
        if let Some(r) = runs.get(id) {
            if directory_identity(&r.directory)==Some(r.directory_identity) {return Ok(r.clone());}
            runs.remove(id);
        }
        if runs.len() >= 64 {
            let evict = runs.iter().find_map(|(id, r)| {
                (Arc::strong_count(r) == 1 && r.state.try_read().is_ok_and(|s| s.sealed))
                    .then(|| id.clone())
            });
            if let Some(id) = evict {
                runs.remove(&id);
            }
        }
        drop(runs);
        let root = self.root.join(id);
        if let Some(data) = bundle::locate(&root) {
            let marker = bundle::inspect(&data, id)?;
            let attempt =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<State> {
                    let config = storage::live::sealed_config(&data);
                    // Ownership lives in the application; a bundle carries only its storage key.
                    if config["run_id"] != id {
                        return Err("409 bundle identity mismatch".into());
                    }
                    let state = State::restore_mode(&data, config, false)?;
                    if state.generation
                        != marker["generation"]
                            .as_u64()
                            .ok_or("409 bundle generation")?
                    {
                        return Err("409 bundle generation mismatch".into());
                    }
                    Ok(state)
                }))
                .map_err(|_| "409 invalid published bundle")??;
            let run = Arc::new(Run {
                directory:data.clone(),
                directory_identity:directory_identity(&data).ok_or("404 bundle directory")?,
                source_by_hash: source_index(&attempt.config),
                state: RwLock::new(attempt),
                writer_gate: Mutex::new(()),
                sealing_metrics: Mutex::new(None),
                readers_waiting: AtomicUsize::new(0),
                summary_cache: Mutex::new(std::collections::VecDeque::new()),
                _lock: None,
            });
            self.runs.lock().unwrap().insert(id.into(), run.clone());
            return Ok(run);
        }
        if self.readonly {
            return Err("404 published run not found".into());
        }
        let config: Value =
            serde_json::from_slice(&fs::read(root.join("config.json")).map_err(|_| "404 run")?)
                .map_err(|_| "503 run config")?;
        let lock = crate::platform::private_options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join("data/writer.lock"))
            .map_err(|e| e.to_string())?;
        if lock.try_lock().is_err() {
            return Err("409 run already owned".into());
        }
        let run = Arc::new(Run {
            directory:root.join("data"),
            directory_identity:directory_identity(&root.join("data")).ok_or("404 run directory")?,
            source_by_hash: source_index(&config),
            state: RwLock::new(std::panic::catch_unwind(std::panic::AssertUnwindSafe(||State::restore(&root.join("data"), config)))
                .map_err(|_| "503 invalid run")??),
            writer_gate: Mutex::new(()),
                sealing_metrics: Mutex::new(None),
            readers_waiting: AtomicUsize::new(0),
                summary_cache: Mutex::new(std::collections::VecDeque::new()),
            _lock: Some(lock),
        });
        run.state.write().unwrap().enable_async_checkpoints();
        self.runs.lock().unwrap().insert(id.into(), run.clone());
        Ok(run)
    }
    fn dispatch(&self, path: &str, h: &HashMap<String, String>, body: &[u8]) -> Result<Value> {
        let token = h
            .get("authorization")
            .and_then(|s| s.strip_prefix("Bearer "))
            .ok_or("401 bearer token required")?;
        let admin = equal(token, &self.admin);
        if path.starts_with("/monitoring/") || path == "/ingest/batch" || path.starts_with("/upsert/") {
            return crate::monitoring::dispatch(&self.root, path, h, body, admin, token, self.readonly);
        }
        let token_hash = hex::encode(Sha256::digest(token.as_bytes()));
        let json = || serde_json::from_slice::<Value>(body).map_err(|_| "400 JSON".to_string());
        if path == "/profile" && std::env::var("BT_STORAGE_PROFILE").as_deref()==Ok("1") {
            if !admin {return Err("403 admin required".into());}
            return Ok(crate::engine::profile::snapshot());
        }
        if path == "/status" || path == "/ready" {
            if !admin {return Err("403 admin required".into());}
            let disk=operations::disk(&self.root);
            // Last-resort readiness floor so checkpoints and seals can still write;
            // the backend refuses new runs well before this.
            let minimum=std::env::var("BT_MIN_FREE_BYTES").ok().and_then(|v|v.parse::<u64>().ok()).unwrap_or(64*1024*1024);
            let memory=crate::engine::memory::status();
            let memory_ready=memory["working_bytes"].as_u64().unwrap_or(u64::MAX)<memory["admission_limit_bytes"].as_u64().unwrap_or(0);
            let ready=memory_ready && !operations::STOP.load(Ordering::SeqCst) && disk["available_bytes"].as_u64().is_some_and(|n|self.readonly || n>=minimum) && disk["available_inodes"].as_u64().is_none_or(|n|self.readonly || n>0);
            if path=="/ready" {return if ready {Ok(json!({"ready":true}))}else{Err("503 draining or insufficient memory/disk headroom; inspect /status".into())};}
            let runs=self.runs.try_lock().map(|runs|runs.iter().map(|(id,r)| {
                let status=r.state.try_read().map(|s|operations::run(&s)).unwrap_or_else(|_|json!({"busy":true}));
                json!({"run_id":id,"status":status})
            }).collect::<Vec<_>>()).ok();
            return Ok(json!({"ready":ready,"draining":operations::STOP.load(Ordering::SeqCst),"role":if self.readonly {"main"}else{"live"},"disk":disk,"minimum_free_bytes":minimum,"memory":crate::engine::memory::status(),"counters":operations::counters(),"resident_runs":runs,"scope":"resident runs only; counters reset on process restart; producer outbox is not included"}));
        }
        if path == "/health" {
            if !admin {
                return Err("403 admin required".into());
            }
            return Ok(
                json!({"ready":!operations::STOP.load(Ordering::SeqCst),"memory":crate::engine::memory::status(),"protocol":"breaktest-db-v1","engines":["BreakTest"],"full_schema":true,"role":if self.readonly {"main"} else {"live"},"directory_handoff":"breaktest-run-bundle-v2","readable_bundle_versions":[1,2,3],"block_seconds_supported":storage::live::BLOCK_SECONDS,"retained_timescaledb_v1":true,"watermarks":"explicit source barriers; BreakTest start/completion barriers","scope":"local-development"}),
            );
        }
        if path == "/runs/list" {
            if !admin {
                return Err("403 admin required".into());
            }
            let mut rows = vec![];
            for entry in fs::read_dir(&self.root).map_err(|_| "503 catalog")? {
                let entry = entry.map_err(|_| "503 catalog entry")?;
                let id = entry.file_name().to_string_lossy().to_string();
                if !valid_id(&id) {
                    continue;
                }
                if let Some(data) = bundle::locate(&entry.path()) {
                    if bundle::inspect(&data, &id).is_ok() {
                        rows.push(
                            json!({"run_id":id,"sealed":true}),
                        );
                    }
                }
            }
            return Ok(json!({"runs":rows,"discovery":"published directories; no import"}));
        }
        if path == "/runs/create" {
            if self.readonly {
                return Err("403 main storage is read-only".into());
            }
            if !admin {
                return Err("403 admin required".into());
            }
            let mut config = json()?;
            let id = config["run_id"].as_str().ok_or("400 run_id")?.to_string();
            if !valid_id(&id) {
                return Err("400 run_id".into());
            }
            let tokens = config["source_tokens"]
                .as_array()
                .ok_or("400 source_tokens")?;
            if tokens.is_empty()
                || tokens
                    .iter()
                    .any(|s| s.as_str().is_none_or(|t| t.len() < 32))
            {
                return Err("400 source tokens".into());
            }
            let unique: std::collections::BTreeSet<_> =
                tokens.iter().map(|s| s.as_str().unwrap()).collect();
            if unique.len() != tokens.len() {
                return Err("400 duplicate source tokens".into());
            }
            let count = tokens.len();
            config["source_token_hashes"] = json!(
                tokens
                    .iter()
                    .map(|t| hex::encode(Sha256::digest(t.as_str().unwrap().as_bytes())))
                    .collect::<Vec<_>>()
            );
            config.as_object_mut().unwrap().remove("source_tokens");
            config["epochs"] = json!(vec![1; count]);
            config["recovery_contract"] = json!("checkpoint-gap-v1");
            // Flush thresholds control batching, not admission or run cardinality.
            // Holds ~4s of 1M rows/s, so blocks are not flushed in small pieces.
            config["block_buffer_bytes"] = json!(512 * 1024 * 1024);
            config["aligned_checkpoints"] = json!(true);
            config["connect_null_aggregates"] = json!(true);
            config["jvm_aggregates_v1"] = json!(true);
            config["error_aggregates_v1"] = json!(true);
            config["checkpoint_ms"] = json!(10000);
            config["checkpoint_exposure_bytes"] = json!(512 * 1024 * 1024);
            // Controlled profiling ablation; never changes normal service defaults.
            if std::env::var("BT_STORAGE_PROFILE").as_deref()==Ok("1") && std::env::var("BT_STORAGE_PROFILE_LEGACY_BUDGETS").as_deref()==Ok("1") {
                config["exposure_bytes"]=json!(256*1024*1024);
                config["checkpoint_exposure_bytes"]=json!(128*1024*1024);
                config["block_buffer_bytes"]=json!(16*1024*1024);
                config["aligned_checkpoints"]=json!(false);
            }
            config["grace_ms"] = json!(2000);
            State::empty(&self.root, config.clone())?;
            let root = self.root.join(&id);
            // Cooperate with directory publishers; never race a handoff for this ID.
            let publication_lock = crate::platform::private_options().write(true).create(true).truncate(false).open(self.root.join(format!(".publish-{id}.lock")))
                .map_err(|_| "503 publication lock")?;
            if publication_lock.try_lock().is_err() {
                return Err("409 run publication in progress".into());
            }
            fs::create_dir(&root).map_err(|_| "409 run exists")?;
            fs::create_dir(root.join("data")).map_err(|e| e.to_string())?;
            let mut f = crate::platform::private_options()
                .write(true)
                .create_new(true)
                .open(root.join("config.json"))
                .map_err(|e| e.to_string())?;
            f.write_all(&serde_json::to_vec(&config).unwrap())
                .and_then(|_| f.sync_all())
                .map_err(|e| e.to_string())?;
            let run = self.load(&id)?;
            let state = run.state.write().unwrap();
            return Ok(json!({"run_id":id,"incarnation":state.inc,"sources":state.sources.len()}));
        }
        let parts: Vec<_> = path.split('/').collect();
        if parts.len() < 4 || parts[1] != "runs" {
            return Err("404 route".into());
        }
        let id = parts[2];
        // Reject foreign credentials before opening the writer or recording recovery gaps.
        if !valid_id(id) {
            return Err("400 run id".into());
        }
        if !admin {
            if self.readonly {
                return Err("403 main storage accepts application readers only".into());
            }
            let cached = self.runs.lock().unwrap().get(id).filter(|run|
                directory_identity(&run.directory)==Some(run.directory_identity))
                .map(|run|run.source_by_hash.contains_key(&token_hash));
            let authorized = match cached {
                Some(value) => value,
                None => {
                    let config: Value = serde_json::from_slice(
                        &fs::read(self.root.join(id).join("config.json"))
                            .map_err(|_| "403 token outside run scope")?)
                        .map_err(|_| "503 run config")?;
                    source_index(&config).contains_key(&token_hash)
                }
            };
            if !authorized { return Err("403 token outside run scope".into()); }
        }

        let sealed_key = if admin && parts[3..] == ["query"] {
            let v = json()?;
            Some(serde_json::to_string(&v).unwrap()).filter(|k| k.len() <= 4096 && immutable_reduction(&v))
        } else {None};
        if let Some(key) = &sealed_key {
            let identity = bundle::locate(&self.root.join(id)).and_then(|d| directory_identity(&d));
            if let Some(answer) = identity.and_then(|i| self.sealed_answers.lock().unwrap().get(id, i, key)) {
                return Ok(answer);
            }
        }
        let run = self.load(id)?;
        if admin && parts[3..]==["query"] {
            let q=json()?;
            if metric_charts::spec(q["table"].as_str().unwrap_or("")).is_some() {
                // Do not queue behind a seal: also check the view while waiting,
                // covering the race where finalization acquired state first.
                run.readers_waiting.fetch_add(1,Ordering::SeqCst);
                let waiting=WaitingReader(&run.readers_waiting);
                let wait=crate::engine::profile::span("system_query_lock_wait");
                loop {
                    let snapshot=run.sealing_metrics.lock().unwrap().clone();
                    if let Some(snapshot)=snapshot {drop(waiting);drop(wait);return metric_charts::guarded(||snapshot.query(&q));}
                    let state=run.state.try_read();
                    match state {
                        Ok(state)=>{
                            drop(waiting);drop(wait);
                            if state.halted {return Err("503 run halted; restart required".into());}
                            let plan=metric_charts::guarded(||state.read_deferred(&q))?.ok_or("400 invalid system chart range")?;
                            drop(state);
                            let result=metric_charts::guarded(plan);
                            if directory_identity(&run.directory)!=Some(run.directory_identity) {
                                return Err("409 run changed during read; retry".into());
                            }
                            return result;
                        }
                        Err(std::sync::TryLockError::Poisoned(_))=>return Err("503 run lock poisoned".into()),
                        Err(std::sync::TryLockError::WouldBlock)=>std::thread::sleep(Duration::from_millis(1)),
                    }
                }
            }
        }
        // Independent application reads share the state; mutations still require
        // exclusive access. The existing 32-connection admission bound still applies.
        if admin && (parts[3..] == ["query"] || parts[3..] == ["verify"]) {
            let verify=parts[3..] == ["verify"];
            let wait=crate::engine::profile::span("query_lock_wait");
            run.readers_waiting.fetch_add(1, Ordering::SeqCst);
            let s = run.state.read();
            run.readers_waiting.fetch_sub(1, Ordering::SeqCst);
            let s = s.map_err(|_| "503 run lock poisoned")?;
            drop(wait);
            let _read=crate::engine::profile::span("query_read");
            if s.halted { return Err("503 run halted; restart required".into()); }
            let v = json()?;
            let _table=crate::engine::profile::span(match v["table"].as_str().unwrap_or("") {
                "requests_aggregated_1s"=>"q_requests_aggregated_1s","requests_reduced"=>"q_requests_reduced",
                "virtual_users"=>"q_virtual_users","virtual_users_totals"=>"q_virtual_users_totals","jvm_chart"=>"q_jvm_chart","hardware_chart"=>"q_hardware_chart","requests_error"=>"q_requests_error","error_groups"=>"q_error_groups",
                "transaction_live"=>"q_transaction_live","runtime_metrics"=>"q_runtime_metrics",
                "request_locations"=>"q_request_locations","transaction_charts"=>"q_transaction_charts",_=>"q_other"});
            if verify && !s.sealed {return Err("409 seal before verification".into());}
            // Immutable-run reductions only, keyed by the complete request.
            // Eight entries of at most 256 KiB (2 MiB serialized maximum); no raw/sampler cache and no
            // stale live results. Replacing the bundle replaces this Run too.
            let key=serde_json::to_string(&v).unwrap();
            let cacheable=s.sealed && key.len()<=4096 &&
                immutable_reduction(&v);
            if cacheable {
                let mut cache=run.summary_cache.lock().unwrap();
                if let Some(index)=cache.iter().position(|(k,_)|k==&key) {
                    let entry=cache.remove(index).unwrap();let value=entry.1.clone();
                    cache.push_back(entry);return Ok(value);
                }
            }
            if !verify {
                // Hot live dashboard reads: plan under the lock, compute without it.
                let planned=std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.read_deferred(&v)))
                    .unwrap_or_else(|_| Err("503 storage read failed".into()));
                match planned {
                    Ok(Some(deferred)) => {
                        drop(s);
                        let _deferred=crate::engine::profile::span("query_deferred");
                        // Published segment bytes are append-only; a run deleted or
                        // replaced meanwhile is a retryable miss, never a halt.
                        let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(deferred))
                            .unwrap_or_else(|_| Err("409 run changed during read; retry".into()));
                        if directory_identity(&run.directory)!=Some(run.directory_identity) {
                            return Err("409 run changed during read; retry".into());
                        }
                        return result;
                    }
                    Ok(None) => {}
                    Err(e) => {
                        drop(s);
                        if e.starts_with("503") {run.state.write().unwrap().halted=true;}
                        return Err(e);
                    }
                }
            }
            let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| if verify {Ok(s.verify_full())}else{s.read(&v)}))
                .unwrap_or_else(|_| Err("503 storage read failed".into()));
            if cacheable {
                if let Ok(value)=&result {
                    let size=serde_json::to_vec(value).unwrap().len();
                    if size<=256*1024 {
                        self.sealed_answers.lock().unwrap().put(id,run.directory_identity,key.clone(),value.clone(),size);
                        let mut cache=run.summary_cache.lock().unwrap();
                        // Concurrent misses for the same key must not consume extra slots.
                        if let Some(index)=cache.iter().position(|(k,_)|k==&key) {cache.remove(index);}
                        if cache.len()>=8 {cache.pop_front();}
                        cache.push_back((key,value.clone()));
                    }
                }
            }
            drop(s);
            if result.as_ref().is_err_and(|e|e.starts_with("503")) {
                run.state.write().unwrap().halted=true;
            }
            return result;
        }
        if admin && parts[3..] == ["trim-capabilities"] {
            return Ok(json!({"atomic_publication":!run.state.read().map_err(|_|"503 run lock")?.root.join(retained::NAME).exists(),"operation_id_replay":true}));
        }
        if admin && parts[3..] == ["trim"] {
            if self.readonly { return Err("403 main storage is read-only".into()); }
            // Trims run concurrently; the shared lease only keeps crash cleanup
            // away from this trim's staging directories.
            let _replay = super::trim::lease(&self.root)?;
            let v = json()?;
            let start = v["start_us"].as_i64().ok_or("400 start_us")?;
            let end = v["end_us"].as_i64().ok_or("400 end_us")?;
            let target = match &v["target_run_id"] {
                Value::Null => id.to_string(),
                t => t.as_str().filter(|t| valid_id(t)).ok_or("400 target_run_id")?.to_string(),
            };
            let publication_lock = crate::platform::private_options().write(true).create(true).truncate(false).open(self.root.join(format!(".publish-{target}.lock")))
                .map_err(|_| "503 publication lock")?;
            if publication_lock.try_lock().is_err() {
                return Err("409 target publication is in progress".into());
            }
            let operation = v["operation_id"].as_str().filter(|id| valid_id(id));
            if v.get("operation_id").is_some() && operation.is_none() { return Err("400 operation_id".into()); }
            if let Some(operation) = operation {
                if let Ok(marker) = bundle::inspect(&self.root.join(&target), &target) {
                    if marker["trim_operation_id"] == operation {
                        return Ok(marker["trim_result"].clone());
                    }
                }
            }
            if target != id && fs::symlink_metadata(self.root.join(&target)).is_ok() {
                return Err("409 target run exists".into());
            }
            let snapshot = super::trim::Temporary(self.root.join(format!(".trim-source-{id}-{}", now_inc())));
            {
                let state = run.state.read().map_err(|_| "503 run lock poisoned")?;
                if state.root.join(retained::NAME).exists() {return Err("409 trimming retained TimescaleDB snapshots is not supported".into());}
                if state.halted || !state.sealed { return Err("409 finalize before trimming".into()); }
                let available = operations::disk(&self.root)["available_bytes"].as_u64().unwrap_or(0);
                let needed = super::optimize::retained_bytes(&state.root, id, &[]).saturating_add(super::optimize::CLEAR_HEADROOM_BYTES);
                if available < needed { return Err(format!("507 trimming needs up to {needed} free bytes; {available} available")); }
                // Pin immutable files by inode. Queries continue during replay,
                // and a concurrent delete/clear cannot invalidate the source.
                super::trim::snapshot(&state.root, &snapshot.0)?;
            }
            let staging = super::trim::Temporary(self.root.join(format!(".trim-{id}-{}", now_inc())));
            let result = super::trim::trim(&snapshot.0, &staging.0, id, &target, start, end)?;
            if let Some(operation) = operation {
                let mut marker = result["bundle"].clone();
                marker["trim_operation_id"] = json!(operation);
                marker["trim_result"] = result.clone();
                let file = File::create(staging.0.join("bundle.json")).map_err(|_| "503 trim journal")?;
                serde_json::to_writer(&file, &marker).map_err(|_| "503 trim journal")?;
                file.sync_all().map_err(|_| "503 trim journal sync")?;
            }
            let root = self.root.join(&target);
            if target == id {
                let mut state = run.write();
                if state.halted || directory_identity(&run.directory) != Some(run.directory_identity) {
                    return Err("409 source changed during trim; retry".into());
                }
                super::trim::exchange(&staging.0, &root)?;
                state.halted = true;
                self.runs.lock().unwrap().remove(id);
            } else {
                crate::platform::publish(&staging.0, &root).map_err(|_| "500 could not publish the trimmed run")?;
            }
            crate::platform::sync_directory(&self.root).map_err(|_| "503 storage directory sync")?;
            return Ok(result);
        }
        // Decode producer batches before the exclusive lock: queries and other
        // sources proceed meanwhile. The token was checked against this run above.
        let decoded = (!admin && !self.readonly && parts[3..] == ["ingest", "batch"]).then(|| {
            let boundary = h.get("content-type").and_then(|c| c.split(';').find_map(|v| v.trim().strip_prefix("boundary=")));
            boundary.map_or_else(|| Err("400 boundary".into()), |b| super::full::decode_full(id, b, body))
        });
        let wait=crate::engine::profile::span("write_lock_wait");
        let mut s = run.write();
        drop(wait);
        let source = if admin {None} else {run.source_by_hash.get(&token_hash).copied()};
        if !admin && source.is_none() {
            return Err("403 token outside run scope".into());
        }
        let op = format!("/{}", parts[3..].join("/"));
        if self.readonly && !["/query", "/verify", "/bundle", "/snapshot"].contains(&op.as_str()) {
            return Err("403 main storage is read-only".into());
        }
        if s.sealed
            && ![
                "/query",
                "/verify",
                "/bundle",
                "/snapshot",
                "/finalize",
                "/prepare-finalize",
                "/hello",
                "/delete",
                "/clear",
                "/trim",
            ]
            .contains(&op.as_str())
        {
            return Err("409 sealed run is immutable".into());
        }
        let attempted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
            || -> Result<Value> {
                if s.halted && op != "/delete" {
                    return Err("503 run halted; restart required".into());
                }
                if op == "/hello" {
                    let i = source.ok_or("403 producer token required")?;
                    let v = json()?;
                    if !s.sealed
                        && s.gaps
                            .iter()
                            .any(|g| g["source"] == i && g["max_second"].is_null())
                    {
                        let request = json!({"incarnation":s.inc,"source":i,"epoch":s.sources[i].epoch,"source_clock_us":v["source_clock_us"],"clock_contract":v["clock_contract"],"compact":true});
                        s.control("/hello", request)?;
                    }
                    return Ok(
                        json!({"incarnation":s.inc,"source":i,"epoch":s.sources[i].epoch,"accepted_sequence":s.sources[i].seq,"checkpoint_sequence":s.checkpoint_seq[i],"sealed":s.sealed}),
                    );
                }
                if op == "/ingest/batch" || op == "/finish" || (op == "/watermark" && !admin) {
                    let i = source.ok_or("403 producer token required")?;
                    if h.get("x-incarnation") != Some(&s.inc) {
                        return Err("409 stale incarnation".into());
                    }
                    if s.sealed {
                        return Err("409 sealed run".into());
                    }
                    let seq = h
                        .get("x-sequence")
                        .and_then(|s| s.parse::<u64>().ok())
                        .ok_or("400 X-Sequence")?;
                    if op == "/watermark" {
                        let v = json()?;
                        let request = json!({"incarnation":s.inc,"source":i,"epoch":s.sources[i].epoch,"through":seq,"before_us":v["before_us"],"compact":true});
                        s.control("/watermark", request)?;
                        return Ok(
                            json!({"accepted_sequence":seq,"watermark_us":s.sources[i].watermark}),
                        );
                    }
                    if op == "/finish" {
                        if seq != s.sources[i].seq {
                            return Err("409 unaccepted final barrier".into());
                        }
                        s.sources[i].finished = true;
                        s.sources[i].watermark =
                            (s.sources[i].last_time / 1_000_000 + 1) * 1_000_000;
                        s.advance()?;
                        s.checkpoint_soon()?;
                        return Ok(json!({"accepted_sequence":seq,"finished":true}));
                    }
                    let content = h.get("content-type").ok_or("400 content-type")?;
                    let boundary = content
                        .split(';')
                        .find_map(|v| v.trim().strip_prefix("boundary="))
                        .ok_or("400 boundary")?;
                    // A batch may carry its safe event-time barrier. Validate before
                    // accepting any bytes; commit after acceptance under the same lock.
                    let watermark=h.get("x-watermark-us").map(|v|v.parse::<i64>().map_err(|_|"400 X-Watermark-Us")).transpose()?;
                    if let Some(t)=watermark {
                        if t<0 || t>MAX_SECONDS*1_000_000
                            || (seq>s.sources[i].seq && t<s.sources[i].watermark) {
                            return Err("409 invalid batch watermark".into());
                        }
                    }
                    let samples=decoded.as_ref().and_then(|d|d.as_ref().ok()).map_or(0,|d|d.request_count());
                    let mut result=match decoded {
                        Some(decoded) => s.accept_decoded(i, 1, seq, boundary, body, Some(decoded)),
                        None => s.accept_full(i, 1, seq, boundary, body),
                    };
                    if let (Ok(v),Some(t))=(&mut result,watermark) {
                        // An old acknowledged retry cannot roll the barrier back or
                        // claim coverage of later sequences.
                        if seq==s.sources[i].seq && t>s.sources[i].watermark {
                            let request=json!({"incarnation":s.inc,"source":i,"epoch":s.sources[i].epoch,"through":seq,"before_us":t,"compact":true});
                            s.control("/watermark",request)?;
                        }
                        v["watermark_us"]=json!(s.sources[i].watermark);
                    }
                    if let Ok(v)=&result {operations::accepted(body.len(),samples,v["duplicate"]==true);}
                    return result;
                }
                if !admin {
                    return Err("403 application operation".into());
                }
                let mut v = json()?;
                v["incarnation"] = json!(s.inc);
                if op == "/delete" {
                    if !s.sealed && v["allow_unsealed"] != true { return Err("409 stop the run before deleting its results".into()); }
                    let root=self.root.join(id);
                    if fs::symlink_metadata(&root).map_err(|_|"404 run")?.file_type().is_symlink() {return Err("409 invalid run directory".into());}
                    if let Some(engine)=&s.engine {engine.wait_publication();}
                    let _staging=super::trim::lease(&self.root)?;
                    let removed=self.root.join(format!(".deleted-{id}-{}",now_inc()));
                    // The run lock is held, so no writer interleaves. A failed
                    // rename leaves the run intact and readable.
                    crate::platform::publish(&root,&removed).map_err(|_|"503 remove run")?;
                    // Admin-only discard: prevent queued writers from using the old
                    // state. Publication has drained; remaining encoders own memory only.
                    s.halted = true;
                    s.engine.take();
                    self.runs.lock().unwrap().remove(id);
                    fs::remove_dir_all(removed).map_err(|_|"503 cleanup removed run")?;
                    // The publication lock from /runs/create is not needed once the run is gone.
                    let _=fs::remove_file(self.root.join(format!(".publish-{id}.lock")));
                    return Ok(json!({"deleted":id}));
                }
                if op == "/clear" {
                    // Sealed runs are immutable: write a verified copy without the
                    // cleared streams, then replace the run directory with it.
                    if !admin { return Err("403 admin required".into()); }
                    if !s.sealed { return Err("409 finalize before clearing data".into()); }
                    if s.root.join(retained::NAME).exists() {return Err("409 clearing retained TimescaleDB snapshots is not supported".into());}
                    let streams: Vec<String> = serde_json::from_value(v["streams"].clone()).map_err(|_| "400 streams")?;
                    let _staging = super::trim::lease(&self.root)?;
                    let staging = self.root.join(format!(".clear-{id}-{}", now_inc()));
                    let marker = super::optimize::clear(&s.root, &staging, id, &streams)?;
                    let root = self.root.join(id);
                    super::trim::exchange(&staging, &root)?;
                    s.halted = true;
                    self.runs.lock().unwrap().remove(id);
                    crate::platform::sync_directory(&self.root).map_err(|_| "503 storage directory sync")?;
                    let _ = fs::remove_dir_all(&staging);
                    return Ok(json!({"cleared": streams, "bundle": marker}));
                }
                if op == "/bundle" {
                    return bundle::inspect(&s.root, id);
                }
                if op == "/verify" {
                    if !s.sealed {
                        return Err("409 seal before full verification".into());
                    }
                    return Ok(s.verify_full());
                }
                if op == "/monitoring" { return monitoring::ingest(&mut s,&v); }
                if op == "/query" {
                    return s.read(&v);
                }
                if op == "/finalize" || op == "/prepare-finalize" {
                    if !s.sealed && s.sources.iter().any(|x| !x.finished) && v["allow_incomplete"] != true {
                        return Err("409 waiting for producer final barriers".into());
                    }
                    s.advance()?;
                    if !s.pending.is_empty() {
                        return Err("409 pending samples; wait for grace closure".into());
                    }
                    if op == "/prepare-finalize" { return Ok(json!({"ready":true,"sealed":s.sealed})); }
                    retained::verify(&s)?;
                    let _sealing_metrics=SealingMetrics(&run.sealing_metrics);
                    *run.sealing_metrics.lock().unwrap()=Some(Arc::new(metric_charts::Snapshot::capture(&s)?));
                    if !s.sealed {
                        if let Some(stats)=v.get("generator_hardware") {sealed_summary::snapshot_hardware(&s,stats)?;}
                    }
                    let incomplete =
                        s.sources.iter().any(|x| !x.finished) || !s.gaps.is_empty() || s.unknown;
                    if !s.sealed {
                        // A watermark only closes a prefix. An absent final barrier
                        // leaves the rest of that producer's run unknown, even empty runs.
                        if s.sources.iter().any(|x| !x.finished) { s.unknown = true; }
                        let request = json!({"incarnation":s.inc,"before_us":s.frontier*1_000_000,"allow_incomplete":incomplete,"compact":true});
                        s.control("/seal", request)?;
                    }
                    bundle::publish(&s)?;
                    return Ok(s.requested_snapshot(&v));
                }
                s.control(&op, v)
            },
        ));
        match attempted {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => {
                if e.starts_with("503") {
                    s.halted = true;
                }
                Err(e)
            }
            Err(_) => {
                s.halted = true;
                Err("503 storage operation failed".into())
            }
        }
    }
}
fn connection(r: &mut BufReader<TcpStream>, service: &Service, remaining: u32) -> bool {
    let mut keep_alive=false;
    let _ = r.get_mut().set_read_timeout(Some(Duration::from_secs(10)));
    let _ = r.get_mut().set_write_timeout(Some(Duration::from_secs(30)));
    let result = (|| -> Result<Value> {
        let mut line = String::new();
        r.by_ref()
            .take(8193)
            .read_line(&mut line)
            .map_err(|_| "400 request")?;
        let words: Vec<_> = line.split_whitespace().collect();
        if words.len() != 3 || words[0] != "POST" || !["HTTP/1.1","HTTP/1.0"].contains(&words[2]) {
            return Err("400 POST required".into());
        }
        let path = words[1].to_string();
        let http11=words[2]=="HTTP/1.1";
        let mut headers = HashMap::new();
        let mut size = line.len();
        loop {
            line.clear();
            let n = r
                .by_ref()
                .take(8193)
                .read_line(&mut line)
                .map_err(|_| "400 headers")?;
            size += n;
            if size > 8192 || n == 0 {
                return Err("400 headers budget".into());
            }
            if line == "\r\n" {
                break;
            }
            let (k, v) = line.split_once(':').ok_or("400 header")?;
            let k=k.to_lowercase();
            if k=="transfer-encoding" || (k=="content-length" && headers.contains_key(&k)) {return Err("400 ambiguous body framing".into());}
            headers.insert(k, v.trim().into());
        }
        let len = headers
            .get("content-length")
            .and_then(|n: &String| n.parse::<usize>().ok())
            .ok_or("400 content length")?;
        // Bodies are read before authorization: never size an allocation from
        // an unchecked client header. Producers split work into many batches.
        if len > full::FULL_WIRE {
            return Err("413 body budget".into());
        }
        if let Err(error)=crate::engine::memory::admit(&path) {
            let _=r.get_mut().set_read_timeout(Some(Duration::from_millis(100)));
            let _=std::io::copy(&mut r.by_ref().take(len as u64),&mut std::io::sink());
            return Err(error);
        }
        let mut body = vec![0; len];
        r.read_exact(&mut body).map_err(|_| "400 body")?;
        keep_alive=http11 && remaining>1 && !headers.get("connection").is_some_and(|v:&String|v.split(',').any(|x|x.trim().eq_ignore_ascii_case("close")));
        service.dispatch(&path, &headers, &body)
    })();
    let (mut code, value) = match result {
        Ok(v) => (200, v),
        Err(e) => (
            e.get(..3).and_then(|c| c.parse().ok()).unwrap_or(503),
            json!({"error":e}),
        ),
    };
    let bytes=match crate::engine::memory::encode(&value) {
        Ok(bytes)=>bytes,
        Err(error)=>{code=error[..3].parse().unwrap();serde_json::to_vec(&json!({"error":error})).unwrap()}
    };
    operations::response(code);
    drop(value);
    // Protocol errors close the connection; a complete application response can be reused.
    keep_alive &= code==200;
    let socket=r.get_mut();
    let sent=write!(socket,"HTTP/1.1 {code} Result\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: {}\r\n\r\n",bytes.len(),if keep_alive {"keep-alive"} else {"close"})
        .and_then(|_|socket.write_all(&bytes));
    keep_alive && sent.is_ok()
}

// Only a complete loopback health request may use the reserved worker. It
// still passes normal authentication. Ingestion cannot consume this worker.
#[cfg(unix)]
fn local_health_ready(reader: &BufReader<TcpStream>, loopback: bool) -> bool {
    if !loopback {return false;}
    let mut bytes=[0u8;4096];
    let data=if !reader.buffer().is_empty() {reader.buffer()} else {
        let n=unsafe {libc::recv(reader.get_ref().as_raw_fd(),bytes.as_mut_ptr() as *mut libc::c_void,bytes.len(),libc::MSG_PEEK|libc::MSG_DONTWAIT)};
        if n<=0 {return false;} &bytes[..n as usize]
    };
    data.starts_with(b"POST /health HTTP/1.1\r\n") && data.windows(4).position(|b|b==b"\r\n\r\n").is_some_and(|p|data.len()>=p+6)
}

// Producer requests may all be waiting on the same writer gate. Reserve a
// bounded four workers for authenticated reads so readers can reach Run's lock
// fairness policy. This is admission only; dispatch still checks authorization.
fn reserved_read_headers(data: &[u8], admin: &str) -> bool {
    let Some(end)=data.windows(4).position(|b|b==b"\r\n\r\n") else {return false;};
    let Ok(text)=std::str::from_utf8(&data[..end]) else {return false;};
    let mut lines=text.split("\r\n");
    let parts=lines.next().unwrap_or("").split_whitespace().collect::<Vec<_>>();
    if parts.len()!=3 || parts[0]!="POST" || !["HTTP/1.1","HTTP/1.0"].contains(&parts[2]) {return false;}
    let path=parts[1].split('/').collect::<Vec<_>>();
    if path.len()!=4 || path[1]!="runs" || path[2].is_empty() || path[3]!="query" {return false;}
    let mut auth=None;
    for line in lines {
        let Some((key,value))=line.split_once(':') else {return false;};
        if key.eq_ignore_ascii_case("authorization") {
            if auth.is_some() {return false;}
            auth=Some(value.trim());
        }
    }
    auth.and_then(|v|v.strip_prefix("Bearer "))==Some(admin)
}
#[cfg(unix)]
fn reserved_read_ready(reader: &BufReader<TcpStream>, admin: &str) -> bool {
    let mut bytes=[0u8;8192];
    let buffered=reader.buffer().len().min(bytes.len());
    bytes[..buffered].copy_from_slice(&reader.buffer()[..buffered]);
    let n=unsafe {libc::recv(reader.get_ref().as_raw_fd(),bytes[buffered..].as_mut_ptr() as *mut libc::c_void,bytes.len()-buffered,libc::MSG_PEEK|libc::MSG_DONTWAIT)};
    reserved_read_headers(&bytes[..buffered+n.max(0) as usize],admin)
}

// Idle sockets occupy neither a request slot nor a worker thread. A wake socket
// makes completed responses immediately eligible for reuse without a polling delay.
#[cfg(unix)]
fn serve(listener:TcpListener, service:Arc<Service>, timeout:Duration)->Duration {
    use std::os::unix::net::UnixStream;
    let (mut wake_read,wake_write)=UnixStream::pair().unwrap();
    wake_read.set_nonblocking(true).unwrap();wake_write.set_nonblocking(true).unwrap();
    let wake_write=Arc::new(wake_write);
    listener.set_nonblocking(true).unwrap();
    let (returned_tx,returned_rx)=std::sync::mpsc::channel();
    let mut idle:std::collections::VecDeque<(BufReader<TcpStream>,Instant,u32,bool)>=Default::default();
    // Bound connection buffers independently of generator count. Reserve 16 KiB
    // per connection (8 KiB reader plus bookkeeping); kernel socket buffers are
    // additional. At capacity leave new connections in the listen backlog rather
    // than accepting and silently resetting them, or dropping reusable sockets.
    let connection_budget = std::env::var("BREAKTEST_DB_CONNECTION_BUFFER_BYTES")
        .ok().and_then(|s|s.parse::<usize>().ok()).unwrap_or(64*1024*1024);
    let connection_slots = (connection_budget / (16*1024)).max(37);
    // accept() failing for another reason (EMFILE/ENFILE) leaves the listener
    // readable; pause it briefly instead of spinning on poll.
    let mut accept_paused_until:Option<Instant>=None;
    let active=&operations::ACTIVE;
    let health_active=Arc::new(AtomicUsize::new(0));
    let read_active=Arc::new(AtomicUsize::new(0));
    let normal_active=Arc::new(AtomicUsize::new(0));
    let mut draining=None;
    loop {
        if operations::STOP.load(Ordering::SeqCst) {
            let since=*draining.get_or_insert_with(Instant::now);idle.clear();
            if active.load(Ordering::SeqCst)==0 {return timeout.saturating_sub(since.elapsed());}
            if since.elapsed()>=timeout {eprintln!("storage_shutdown_failed: active requests exceeded deadline");std::process::exit(1);}
            std::thread::sleep(Duration::from_millis(20));continue;
        }
        idle.extend(returned_rx.try_iter());
        idle.retain(|(reader,since,_,_)| {
            if since.elapsed()<Duration::from_secs(5) || !reader.buffer().is_empty() {return true;}
            // A queued request is not an idle keep-alive connection. Inspect
            // without blocking even while every request worker is occupied.
            let mut byte=0u8;
            unsafe {libc::recv(reader.get_ref().as_raw_fd(), &mut byte as *mut u8 as *mut libc::c_void,
                1,libc::MSG_PEEK|libc::MSG_DONTWAIT)>0}
        });
        if accept_paused_until.is_some_and(|t|Instant::now()>=t) {accept_paused_until=None;}
        // The quantum dispatches existing work between accept batches so a
        // connection flood cannot starve readers.
        for _ in 0..256 {
            if accept_paused_until.is_some() || idle.len()+active.load(Ordering::SeqCst)>=connection_slots {break;}
            let (socket,peer)=match listener.accept() {
                Ok(accepted)=>accepted,
                Err(error) if error.kind()==std::io::ErrorKind::WouldBlock=>break,
                Err(_)=>{accept_paused_until=Some(Instant::now()+Duration::from_millis(100));break;}
            };
            {
                // BSD/macOS can inherit the listener's O_NONBLOCK flag. Request
                // workers use blocking read_exact/write_all with timeouts.
                if socket.set_nonblocking(false).is_err() {continue;}
                let _=socket.set_nodelay(true);
                idle.push_back((BufReader::new(socket),Instant::now(),0,peer.ip().is_loopback()));
            }
        }
        let accepting=accept_paused_until.is_none() && idle.len()+active.load(Ordering::SeqCst)<connection_slots;
        let mut polls=vec![libc::pollfd{fd:listener.as_raw_fd(),events:if accepting {libc::POLLIN} else {0},revents:0},libc::pollfd{fd:wake_read.as_raw_fd(),events:libc::POLLIN,revents:0}];
        let normal_available=|| normal_active.load(Ordering::SeqCst)<32;
        let eligible=|r:&BufReader<TcpStream>,local:bool| if local_health_ready(r,local) {health_active.load(Ordering::SeqCst)<1} else {normal_available() || (read_active.load(Ordering::SeqCst)<4 && reserved_read_ready(r,&service.admin))};
        polls.extend(idle.iter().map(|(r,_,_,local)|libc::pollfd{fd:r.get_ref().as_raw_fd(),events:if eligible(r,*local){libc::POLLIN}else{0},revents:0}));
        let timeout=if idle.iter().any(|(r,_,_,local)|!r.buffer().is_empty() && eligible(r,*local)) {0} else {100};
        unsafe {libc::poll(polls.as_mut_ptr(),polls.len() as libc::nfds_t,timeout);}
        let mut drain=[0u8;128];while wake_read.read(&mut drain).is_ok_and(|n|n>0) {}
        // FIFO: freshly returned producer sockets cannot jump ahead of queued
        // monitoring/query requests. The poll indexes describe this exact batch.
        for i in 0..idle.len() {
            let item=idle.pop_front().unwrap();
            if (polls[i+2].revents==0 && item.0.buffer().is_empty()) || !eligible(&item.0,item.3) {
                idle.push_back(item);continue;
            }
            let (mut reader,_,count,local)=item;
            if reader.buffer().is_empty() {
                let mut byte=[0];
                if reader.get_ref().peek(&mut byte).is_ok_and(|n|n==0) {continue;}
            }
            let health=local_health_ready(&reader,local);
            let reserved_read=!health && !normal_available();
            if reserved_read {read_active.fetch_add(1,Ordering::SeqCst);}
            if !health && !reserved_read {normal_active.fetch_add(1,Ordering::SeqCst);}
            if health {health_active.fetch_add(1,Ordering::SeqCst);}
            active.fetch_add(1,Ordering::SeqCst);
            let health_active=health_active.clone();
            let read_active=read_active.clone();
            let normal_active=normal_active.clone();
            let service=service.clone();let done=returned_tx.clone();let wake=wake_write.clone();
            std::thread::spawn(move || {
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| connection(&mut reader,&service,100-count))).unwrap_or(false) {let _=done.send((reader,Instant::now(),count+1,local));}
                if !health && !reserved_read {normal_active.fetch_sub(1,Ordering::SeqCst);}
                if reserved_read {read_active.fetch_sub(1,Ordering::SeqCst);}
                active.fetch_sub(1,Ordering::SeqCst);
                if health {health_active.fetch_sub(1,Ordering::SeqCst);}
                let mut notification=&*wake;let _=notification.write(&[1]);
            });
        }
    }
}
#[cfg(unix)]
pub(super) fn main(a: &[String]) {
    assert_eq!(a.len(), 3, "serve ROOT ADDRESS");
    let root = PathBuf::from(&a[1]);
    fs::create_dir_all(&root).unwrap();
    let token = std::env::var("BREAKTEST_DB_ADMIN_TOKEN").expect("admin token required");
    assert!(token.len() >= 32);
    let service = Arc::new(Service {
        root,
        admin: token,
        readonly: std::env::var("BREAKTEST_DB_ROLE").is_ok_and(|r| r == "main"),
        runs: Mutex::new(HashMap::new()), load_gate: Mutex::new(()),
        sealed_answers: Mutex::new(SealedAnswers::default()),
    });
    operations::install();
    if let Err(error) = super::trim::cleanup(&service.root) { eprintln!("Trim staging cleanup deferred: {error}"); }
    let timer = service.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(100));
            if operations::STOP.load(Ordering::SeqCst) {break;}
            let runs = timer
                .runs
                .lock()
                .unwrap()
                .values()
                .cloned()
                .collect::<Vec<_>>();
            for run in runs {
                if let Ok(mut s) = run.state.try_write() {
                    if !matches!(
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.tick())),
                        Ok(Ok(()))
                    ) {
                        s.halted = true;
                    }
                }
            }
        }
    });
    let timeout=Duration::from_secs(std::env::var("BT_SHUTDOWN_TIMEOUT_SECONDS").ok().and_then(|v|v.parse::<u64>().ok()).unwrap_or(30).clamp(1,300));
    let remaining=serve(TcpListener::bind(&a[2]).unwrap(),service.clone(),timeout);
    let (done,wait)=std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<usize> {
            let runs=service.runs.lock().unwrap().values().cloned().collect::<Vec<_>>();let mut saved=0;
            if !service.readonly {for run in runs {let mut s=run.state.write().unwrap();if !s.sealed {if s.halted {return Err("halted run requires recovery".into());}s.checkpoint()?;s.mark_clean_shutdown()?;saved+=1;}}}
            Ok(saved)
        })).unwrap_or_else(|_|Err("checkpoint failed".into()));
        let _=done.send(result);
    });
    match wait.recv_timeout(remaining) {
        Ok(Ok(n))=>eprintln!("storage_shutdown_complete: checkpointed_runs={n}; live runs remain unsealed"),
        other=>{eprintln!("storage_shutdown_failed: {other:?}");std::process::exit(1);}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // Run alone: the production server's shutdown counters are process-global.
    #[test]
#[cfg(unix)]
    #[ignore = "isolated TCP admission benchmark; run with --ignored --test-threads=1"]
    fn query_admission_with_32_blocked_writers() {
        let root=std::env::temp_dir().join(format!("bt-admission-{}",now_inc()));fs::create_dir(&root).unwrap();
        let admin="a".repeat(48);
        let service=Arc::new(Service{root:root.clone(),admin:admin.clone(),readonly:false,runs:Mutex::new(HashMap::new()),load_gate:Mutex::new(()),sealed_answers:Default::default()});
        let headers=HashMap::from([("authorization".into(),format!("Bearer {admin}"))]);
        service.dispatch("/runs/create",&headers,&serde_json::to_vec(&json!({"run_id":"admission","source_tokens":["b".repeat(48)],"origin_us":0})).unwrap()).unwrap();
        let run=service.load("admission").unwrap();
        let gate=run.writer_gate.lock().unwrap();
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();let address=listener.local_addr().unwrap();
        operations::STOP.store(false,Ordering::SeqCst);
        let server=std::thread::spawn(move || serve(listener,service,Duration::from_secs(5)));
        let request=|path:&str,body:&str| {
            let mut socket=TcpStream::connect(address).unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            write!(socket,"POST {path} HTTP/1.1\r\nAuthorization: Bearer {admin}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();socket
        };
        let writers=(0..32).map(|_|request("/runs/admission/watermark","{}")).collect::<Vec<_>>();
        let started=Instant::now();
        while operations::ACTIVE.load(Ordering::SeqCst)<32 && started.elapsed()<Duration::from_secs(3) {std::thread::sleep(Duration::from_millis(5));}
        let occupied=operations::ACTIVE.load(Ordering::SeqCst);
        let mut query=request("/runs/admission/query",r#"{"table":"live_window"}"#);
        let (tx,rx)=std::sync::mpsc::channel();let started=Instant::now();
        let client=std::thread::spawn(move || {let mut response=String::new();query.read_to_string(&mut response).unwrap();tx.send((started.elapsed(),response)).unwrap();});
        let early=rx.recv_timeout(Duration::from_millis(750));
        // Even when reads themselves block, overflow is bounded to four.
        // Keep producers waiting on their gate while queries wait on state.
        let state=run.state.write().unwrap();
        let overflow=(0..5).map(|_|request("/runs/admission/query",r#"{"table":"live_window"}"#)).collect::<Vec<_>>();
        let deadline=Instant::now()+Duration::from_millis(250);
        while operations::ACTIVE.load(Ordering::SeqCst)<36 && Instant::now()<deadline {std::thread::sleep(Duration::from_millis(2));}
        let bounded=operations::ACTIVE.load(Ordering::SeqCst);
        drop(state);drop(overflow);
        drop(gate);
        let (elapsed,response)=early.unwrap_or_else(|_|rx.recv_timeout(Duration::from_secs(3)).unwrap());
        eprintln!("ADMISSION writers={occupied} query_ms={:.2} completed_before_release={}",elapsed.as_secs_f64()*1000.,elapsed<Duration::from_millis(750));
        drop(writers);client.join().unwrap();
        operations::STOP.store(true,Ordering::SeqCst);server.join().unwrap();operations::STOP.store(false,Ordering::SeqCst);
        fs::remove_dir_all(root).unwrap();
        assert_eq!(bounded,36,"only four overflow read workers");assert_eq!(occupied,32);assert!(response.starts_with("HTTP/1.1 200"),"{response}");
        // The response must not wait for producer writer-gate ownership.
        assert!(elapsed<Duration::from_millis(750));
    }

    #[test]
    fn oversized_bodies_are_refused_before_allocation_or_authorization() {
        let service=Service{root:std::env::temp_dir().join(format!("bt-body-{}",now_inc())),admin:"a".repeat(48),readonly:false,runs:Mutex::new(HashMap::new()),load_gate:Mutex::new(()),sealed_answers:Default::default()};
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client=TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        // 1 TiB claimed by an unauthenticated client on the public ingest route.
        write!(client,"POST /runs/x/ingest/batch HTTP/1.1\r\nContent-Length: 1099511627776\r\n\r\n").unwrap();
        let mut reader=BufReader::new(listener.accept().unwrap().0);
        assert!(!connection(&mut reader,&service,100));drop(reader);
        let mut response=String::new();client.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 413"),"{response}");
    }

    #[test]
    fn reserved_reads_require_complete_unambiguous_admin_headers() {
        let valid=b"POST /runs/a/query HTTP/1.1\r\nAuthorization: Bearer secret\r\nContent-Length: 2\r\n\r\n{}";
        assert!(reserved_read_headers(valid,"secret"));
        assert!(!reserved_read_headers(valid,"producer"));
        assert!(!reserved_read_headers(&valid[..valid.len()-4],"secret"));
        for path in ["/runs/a/ingest/batch","/runs/a/finalize","/health","/runs/a/query/extra"] {
            let value=String::from_utf8(valid.to_vec()).unwrap().replace("/runs/a/query",path);
            assert!(!reserved_read_headers(value.as_bytes(),"secret"));
        }
        let duplicate=String::from_utf8(valid.to_vec()).unwrap().replace("Content-Length", "Authorization: Bearer producer\r\nContent-Length");
        assert!(!reserved_read_headers(duplicate.as_bytes(),"secret"));
    }

    #[test]
    fn finalize_preflight_waits_for_sources_without_sealing() {
        let root=std::env::temp_dir().join(format!("bt-preseal-{}",now_inc()));fs::create_dir(&root).unwrap();
        let service=Service{root:root.clone(),admin:"a".repeat(48),readonly:false,runs:Mutex::new(HashMap::new()),load_gate:Mutex::new(()),sealed_answers:Default::default()};
        let h=HashMap::from([("authorization".into(),format!("Bearer {}",service.admin))]);
        service.dispatch("/runs/create",&h,&serde_json::to_vec(&json!({"run_id":"preseal","source_tokens":["b".repeat(48)],"origin_us":0})).unwrap()).unwrap();
        assert!(service.dispatch("/runs/preseal/prepare-finalize",&h,b"{}").unwrap_err().starts_with("409"));
        let run=service.load("preseal").unwrap();
        assert!(!run.state.read().unwrap().sealed);
        assert_eq!(service.dispatch("/runs/preseal/prepare-finalize",&h,br#"{"allow_incomplete":true}"#).unwrap()["ready"],true);
        assert!(!run.state.read().unwrap().sealed);
        run.state.write().unwrap().sources[0].finished=true;
        assert_eq!(service.dispatch("/runs/preseal/prepare-finalize",&h,b"{}").unwrap()["ready"],true);
        assert!(!run.state.read().unwrap().sealed);
        drop(run);drop(service);fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn combined_batch_barrier_is_ordered_validated_and_retry_safe() {
        let root=std::env::temp_dir().join(format!("bt-combined-{}",now_inc()));fs::create_dir(&root).unwrap();
        let admin="a".repeat(48);let token="b".repeat(48);
        let service=Service{root:root.clone(),admin:admin.clone(),readonly:false,runs:Mutex::new(HashMap::new()),load_gate:Mutex::new(()),sealed_answers:Default::default()};
        let ah=HashMap::from([("authorization".into(),format!("Bearer {admin}"))]);
        let cfg=service.dispatch("/runs/create",&ah,&serde_json::to_vec(&json!({"run_id":"batch","source_tokens":[token],"origin_us":0})).unwrap()).unwrap();
        let wire=b"--b\r\nX-Table: public.requests_raw\r\nX-Format: binary\r\n\r\nPGCOPY\n\xff\r\n\0\0\0\0\0\0\0\0\0\xff\xff\r\n--b--\r\n";
        let mut encoder=zstd::stream::Encoder::new(Vec::new(),1).unwrap();encoder.window_log(18).unwrap();encoder.write_all(wire).unwrap();let body=encoder.finish().unwrap();
        let mut h=HashMap::from([("authorization".into(),format!("Bearer {token}")),("x-incarnation".into(),cfg["incarnation"].as_str().unwrap().into()),("x-sequence".into(),"1".into()),("content-type".into(),"multipart/mixed; boundary=b".into()),("x-watermark-us".into(),"invalid".into())]);
        assert!(service.dispatch("/runs/batch/ingest/batch",&h,&body).unwrap_err().starts_with("400"));
        assert_eq!(service.load("batch").unwrap().state.read().unwrap().sources[0].seq,0);
        h.insert("x-watermark-us".into(),"1000000".into());
        let accepted=service.dispatch("/runs/batch/ingest/batch",&h,&body).unwrap();assert_eq!(accepted["watermark_us"],1_000_000);
        assert_eq!(service.dispatch("/runs/batch/ingest/batch",&h,&body).unwrap()["duplicate"],true);
        h.insert("x-sequence".into(),"2".into());h.insert("x-watermark-us".into(),"2000000".into());
        service.dispatch("/runs/batch/ingest/batch",&h,&body).unwrap();
        h.insert("x-sequence".into(),"1".into());h.insert("x-watermark-us".into(),"1000000".into());
        assert_eq!(service.dispatch("/runs/batch/ingest/batch",&h,&body).unwrap()["watermark_us"],2_000_000);
        h.insert("x-sequence".into(),"3".into());h.insert("x-watermark-us".into(),"100000000".into());
        assert_eq!(service.dispatch("/runs/batch/ingest/batch",&h,&body).unwrap()["watermark_us"],100_000_000);
        assert_eq!(service.dispatch("/runs/batch/watermark",&h,br#"{"before_us":200000000}"#).unwrap()["watermark_us"],200_000_000);
        drop(service);fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn system_charts_read_while_seal_holds_exclusive_lock() {
        let root=std::env::temp_dir().join(format!("bt-metrics-seal-{}",now_inc()));fs::create_dir(&root).unwrap();
        let service=Service {root:root.clone(),admin:"a".repeat(48),readonly:false,runs:Mutex::new(HashMap::new()),load_gate:Mutex::new(()),sealed_answers:Default::default()};
        let headers=HashMap::from([("authorization".into(),format!("Bearer {}",service.admin))]);
        service.dispatch("/runs/create",&headers,&serde_json::to_vec(&json!({"run_id":"metrics","source_tokens":["b".repeat(48)],"origin_us":0})).unwrap()).unwrap();
        let run=service.load("metrics").unwrap();
        std::thread::scope(|scope| {
            let gate=service.load_gate.lock().unwrap();
            let (tx,rx)=std::sync::mpsc::channel();let service_ref=&service;
            scope.spawn(move || {let _=tx.send(service_ref.load("metrics").is_ok());});
            let result=rx.recv_timeout(Duration::from_secs(1));drop(gate);
            assert_eq!(result,Ok(true),"resident reads must bypass unrelated bundle opens");
        });
        {
            let mut state=run.state.write().unwrap();
            let row=vec![i64cell(100_000),Some(b"metrics".to_vec()),None,Some(b"lg-1".to_vec()),Some(b"jmeter".to_vec()),Some(b"jvm_heap_used_percent".to_vec()),Some(42f64.to_be_bytes().to_vec()),None,None];
            // Same path as producer batches, including the per-second JVM aggregate.
            let decoded=super::full::Decoded::prepare(BTreeMap::from([("runtime_metrics".into(),vec![row])]),"metrics");
            state.accept_decoded(0,1,1,"b",b"body",Some(Ok(decoded))).unwrap();
        }
        let q=serde_json::to_vec(&json!({"table":"jvm_chart","start_us":0,"end_us":1_000_000,"bucket_us":1_000_000})).unwrap();
        let expected=service.dispatch("/runs/metrics/query",&headers,&q).unwrap();
        let state=run.state.write().unwrap();
        *run.sealing_metrics.lock().unwrap()=Some(Arc::new(metric_charts::Snapshot::capture(&state).unwrap()));
        let cleanup=SealingMetrics(&run.sealing_metrics);
        std::thread::scope(|scope| {
            let (tx,rx)=std::sync::mpsc::channel();
            let service_ref=&service;
            scope.spawn(move || {tx.send(service_ref.dispatch("/runs/metrics/query",&headers,&q)).unwrap();});
            let answer=rx.recv_timeout(Duration::from_secs(1));
            // Release the lock even on failure, so a regression cannot hang the suite.
            drop(state);
            let answer=answer.expect("system chart waited behind seal").unwrap();
            assert_eq!(answer["rows"],expected["rows"]);assert_eq!(answer["rows"],json!([[0,"lg-1",42.]]));assert_eq!(answer["coverage"]["finalizing"],true);
        });
        drop(cleanup);assert!(run.sealing_metrics.lock().unwrap().is_none());
        drop(run);drop(service);fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn writer_backlog_does_not_exclude_a_waiting_reader() {
        let root=std::env::temp_dir().join(format!("bt-fair-writers-{}",now_inc()));
        fs::create_dir(&root).unwrap();
        let run=Run {directory:root.clone(),directory_identity:(0,0),source_by_hash:HashMap::new(),
            state:RwLock::new(State::empty(&root,json!({"epochs":[1]})).unwrap()),writer_gate:Mutex::new(()),sealing_metrics:Mutex::new(None),
            readers_waiting:AtomicUsize::new(0),summary_cache:Default::default(),_lock:None};
        let held=run.write();let order=Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            let (tx,rx)=std::sync::mpsc::channel();
            for _ in 0..8 {let tx=tx.clone();let run=&run;let order=&order;scope.spawn(move|| {
                tx.send(()).unwrap();let _guard=run.write();order.lock().unwrap().push("writer");
                std::thread::sleep(Duration::from_millis(10));
            });}
            for _ in 0..8 {rx.recv().unwrap();}
            run.readers_waiting.fetch_add(1,Ordering::SeqCst);
            scope.spawn(|| {let _read=run.state.read().unwrap();run.readers_waiting.fetch_sub(1,Ordering::SeqCst);order.lock().unwrap().push("reader");});
            drop(held);
        });
        assert_eq!(order.lock().unwrap()[0],"reader");
        drop(run);fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn thousands_of_sources_create_and_recover_without_membership_cap() {
        // 2,000 generators, including the four-lane configuration.
        for count in [2000usize, 8000] {
            let root = std::env::temp_dir().join(format!("bt-many-sources-{}", now_inc()));
            fs::create_dir(&root).unwrap();
            let admin = "a".repeat(48);
            let service = Service { root: root.clone(), admin: admin.clone(), readonly: false,
                runs: Mutex::new(HashMap::new()), load_gate: Mutex::new(()), sealed_answers: Default::default() };
            let headers = HashMap::from([("authorization".into(), format!("Bearer {admin}"))]);
            let tokens: Vec<_> = (0..count).map(|i| format!("producer-token-{i:048}")).collect();
            let body = serde_json::to_vec(&json!({"run_id":"many", "source_tokens":tokens, "origin_us":0})).unwrap();
            assert_eq!(service.dispatch("/runs/create", &headers, &body).unwrap()["sources"], count);
            let run = service.load("many").unwrap();
            {
                let mut state = run.state.write().unwrap();
                for source in &mut state.sources { source.watermark = 1_000_000; }
                state.sources[count - 1].watermark = 0;
                state.advance().unwrap();
                assert_eq!(state.frontier, 0);
                state.sources[count - 1].watermark = 1_000_000;
                state.advance().unwrap();
                assert_eq!(state.frontier, 1);
                state.checkpoint().unwrap();
            }
            drop(run);
            drop(service);
            let reopened = Service { root:root.clone(), admin, readonly:false,
                runs:Mutex::new(HashMap::new()),load_gate:Mutex::new(()), sealed_answers:Default::default() };
            let run = reopened.load("many").unwrap();
            let state = run.state.read().unwrap();
            assert_eq!(state.sources.len(), count);
            assert_eq!(state.sources[count - 1].watermark, 1_000_000);
            assert_eq!(state.frontier, 1);
            drop(state); drop(run);
            let producer = HashMap::from([("authorization".into(), format!("Bearer {}", tokens[count - 1]))]);
            let hello = reopened.dispatch("/runs/many/hello", &producer,
                br#"{"source_clock_us":1000000,"clock_contract":"sample-end-monotonic-v1"}"#).unwrap();
            assert_eq!(hello["source"], count - 1);
            drop(reopened);
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn credentials_are_scoped_hashed_and_checked_before_recovery() {
        let root = std::env::temp_dir().join(format!("bt-service-auth-{}", now_inc()));
        fs::create_dir(&root).unwrap();
        let admin = "a".repeat(48);
        let producer = "b".repeat(48);
        let service = Service {
            root: root.clone(),
            admin: admin.clone(),
            readonly: false,
            runs: Mutex::new(HashMap::new()), load_gate: Mutex::new(()),
            sealed_answers: Mutex::new(SealedAnswers::default()),
        };
        let headers =
            |token: &str| HashMap::from([("authorization".to_string(), format!("Bearer {token}"))]);
        let body =
            serde_json::to_vec(&json!({"run_id":"test","source_tokens":[producer],"origin_us":0}))
                .unwrap();
        service
            .dispatch("/runs/create", &headers(&admin), &body)
            .unwrap();
        assert!(
            !fs::read_to_string(root.join("test/config.json"))
                .unwrap()
                .contains(&producer)
        );
        assert!(
            service
                .dispatch("/runs/test/query", &headers(&producer), b"{}")
                .unwrap_err()
                .starts_with("403")
        );
        drop(service);
        let before = fs::read_dir(root.join("test/data")).unwrap().count();
        let reopened = Service {
            root: root.clone(),
            admin: admin.clone(),
            readonly: false,
            runs: Mutex::new(HashMap::new()), load_gate: Mutex::new(()),
            sealed_answers: Mutex::new(SealedAnswers::default()),
        };
        assert!(
            reopened
                .dispatch("/runs/test/hello", &headers(&"c".repeat(48)), b"{}")
                .unwrap_err()
                .starts_with("403")
        );
        assert!(reopened.runs.lock().unwrap().is_empty());
        assert_eq!(
            before,
            fs::read_dir(root.join("test/data")).unwrap().count()
        );
        assert!(
            reopened
                .dispatch("/runs/../query", &headers(&admin), b"{}")
                .unwrap_err()
                .starts_with("400")
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn stopped_unsealed_run_can_be_discarded_without_finalizing() {
        let root=std::env::temp_dir().join(format!("bt-discard-{}",now_inc()));
        fs::create_dir(&root).unwrap();
        let admin="a".repeat(48); let producer="b".repeat(48);
        let h=HashMap::from([("authorization".into(),format!("Bearer {admin}"))]);
        let service=Service {root:root.clone(),admin,readonly:false,runs:Mutex::new(HashMap::new()),load_gate:Mutex::new(()),sealed_answers:Default::default()};
        service.dispatch("/runs/create",&h,&serde_json::to_vec(&json!({"run_id":"test","source_tokens":[producer],"origin_us":0})).unwrap()).unwrap();
        assert!(service.dispatch("/runs/test/delete",&h,b"{}").unwrap_err().starts_with("409"));
        let ph=HashMap::from([("authorization".into(),format!("Bearer {producer}"))]);
        assert!(service.dispatch("/runs/test/delete",&ph,br#"{"allow_unsealed":true}"#).unwrap_err().starts_with("403"));
        assert_eq!(service.dispatch("/runs/test/delete",&h,br#"{"allow_unsealed":true}"#).unwrap()["deleted"],"test");
        assert!(!root.join("test").exists());
        assert!(service.dispatch("/runs/test/snapshot",&h,b"{}").unwrap_err().starts_with("404"));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn trim_publication_is_idempotent_after_service_reopen() {
        let root=std::env::temp_dir().join(format!("bt-trim-retry-{}",now_inc()));
        fs::create_dir(&root).unwrap();
        let data=root.join("source");fs::create_dir(&data).unwrap();
        let mut state=State::empty(&data,json!({"epochs":[1],"run_id":"source","origin_us":0})).unwrap();
        state.checkpoint().unwrap();
        state.accept_full(0,1,1,"test-boundary",&crate::engine::live::tests::full_batch("source",123)).unwrap();
        state.sources[0].finished=true; state.sources[0].watermark=1_000_000;state.advance().unwrap();
        state.control("/seal",json!({"incarnation":state.inc,"before_us":1_000_000,"allow_incomplete":true,"compact":true})).unwrap();
        bundle::publish(&state).unwrap();drop(state);
        let admin="a".repeat(48);
        let headers=HashMap::from([("authorization".to_string(),format!("Bearer {admin}"))]);
        let make=||Service {root:root.clone(),admin:admin.clone(),readonly:false,runs:Mutex::new(HashMap::new()),load_gate:Mutex::new(()),sealed_answers:Default::default()};
        for copy in [true,false] {
            let service=make();
            let request=if copy {json!({"start_us":0,"end_us":i64::MAX,"target_run_id":"copy","operation_id":"copy-operation"})}
                else {json!({"start_us":0,"end_us":i64::MAX,"operation_id":"inplace-operation"})};
            let body=serde_json::to_vec(&request).unwrap();
            let result=if copy {
                let held=service.load("source").unwrap();
                let read=held.state.read().unwrap();
                let (tx,rx)=std::sync::mpsc::channel();
                std::thread::scope(|scope| {
                    scope.spawn(|| {tx.send(service.dispatch("/runs/source/trim",&headers,&body)).unwrap();});
                    let result=rx.recv_timeout(Duration::from_secs(5));
                    drop(read);
                    result.expect("copy trim must proceed while source readers hold the lock").unwrap()
                })
            } else { service.dispatch("/runs/source/trim",&headers,&body).unwrap() };
            drop(service);
            let reopened=make();
            assert_eq!(reopened.dispatch("/runs/source/trim",&headers,&body).unwrap(),result);
            let target=if copy {"copy"}else{"source"};
            assert_eq!(bundle::inspect(&root.join(target),target).unwrap()["trim_operation_id"],request["operation_id"]);
        }
        assert!(fs::read_dir(&root).unwrap().all(|e| { let e=e.unwrap(); !e.file_type().unwrap().is_dir() || !e.file_name().to_string_lossy().starts_with(".trim-") }));
        let abandoned=root.join(".trim-abandoned");fs::create_dir(&abandoned).unwrap();fs::write(abandoned.join("partial"),b"partial").unwrap();
        let cleared=root.join(".clear-source-1");fs::create_dir(&cleared).unwrap();fs::write(cleared.join("old"),b"old").unwrap();
        let deleted=root.join(".deleted-source-2");fs::create_dir(&deleted).unwrap();
        { let _a=trim::lease(&root).unwrap(); let _b=trim::lease(&root).expect("staging operations share the lease"); assert!(trim::cleanup(&root).is_err()); assert!(abandoned.exists()); }
        trim::cleanup(&root).unwrap();assert!(!abandoned.exists()&&!cleared.exists()&&!deleted.exists());assert!(root.join("source/bundle.json").is_file());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn incomplete_finalization_is_explicit_and_main_preserves_coverage() {
        let root = std::env::temp_dir().join(format!("bt-service-handoff-{}", now_inc()));
        fs::create_dir(&root).unwrap();
        let admin = "a".repeat(48);
        let headers = HashMap::from([("authorization".to_string(), format!("Bearer {admin}"))]);
        let live = Service { root:root.clone(),admin:admin.clone(),readonly:false,runs:Mutex::new(HashMap::new()),load_gate:Mutex::new(()),sealed_answers:Default::default() };
        let config = json!({"run_id":"test","source_tokens":["b".repeat(48)],"origin_us":0});
        live.dispatch("/runs/create", &headers, &serde_json::to_vec(&config).unwrap()).unwrap();
        assert!(live.dispatch("/runs/test/finalize", &headers, b"{}").unwrap_err().starts_with("409"));
        assert!(!root.join("test/data/bundle.json").exists());
        let hardware=json!({"by_location":{"Local":{"count":1,"total_cpu":14,"total_memory_gb":11.7}},"totals":{"count":1,"total_cpu":14,"total_memory_gb":11.7},"has_location_data":true});
        let finalize=json!({"allow_incomplete":true,"generator_hardware":hardware});
        let finalized = live.dispatch("/runs/test/finalize", &headers, &serde_json::to_vec(&finalize).unwrap()).unwrap();
        let hardware_query=br#"{"table":"generator_hardware"}"#;
        assert_eq!(live.dispatch("/runs/test/query", &headers, hardware_query).unwrap()["statistics"],hardware);
        // A finalize retry cannot replace a published snapshot.
        live.dispatch("/runs/test/finalize", &headers, br#"{"generator_hardware":{}}"#).unwrap();
        assert_eq!(live.dispatch("/runs/test/query", &headers, hardware_query).unwrap()["statistics"],hardware);
        assert_eq!(finalized["sealed"],true);
        assert_eq!(finalized["run_complete"],false);
        let before = fs::read_dir(root.join("test/data")).unwrap().count();
        let main = Service { root:root.clone(),admin,readonly:true,runs:Mutex::new(HashMap::new()),load_gate:Mutex::new(()),sealed_answers:Default::default() };
        let opened = main.dispatch("/runs/test/snapshot", &headers, b"{}").unwrap();
        let coverage = main.dispatch("/runs/test/snapshot", &headers, br#"{"coverage_only":true}"#).unwrap();
        assert!(coverage.get("rows").is_none());
        for key in ["frontier","sealed","gaps","unknown_coverage","run_complete"] {
            assert_eq!(coverage[key], opened[key]);
        }
        assert_eq!(main.dispatch("/runs/test/query", &headers, hardware_query).unwrap()["statistics"],hardware);
        // A real route can finish while another read holds the run lock.
        let held_run=main.load("test").unwrap();
        let held_read=held_run.state.read().unwrap();
        let (tx,rx)=std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                tx.send(main.dispatch("/runs/test/query",&headers,br#"{"table":"requests_aggregated_1s","start_us":0,"end_us":1000000}"#)).unwrap();
            });
            let result=rx.recv_timeout(Duration::from_secs(3));
            // Release before asserting so a regression cannot deadlock the test.
            drop(held_read);
            assert!(result.unwrap().is_ok());
        });

        let location_query=br#"{"table":"requests_raw","start_us":0,"end_us":1000000,"columns":["location"],"distinct":true}"#;
        let first=main.dispatch("/runs/test/query",&headers,location_query).unwrap();
        let repeat=main.dispatch("/runs/test/query",&headers,location_query).unwrap();
        assert_eq!(first,repeat);
        assert_eq!(held_run.summary_cache.lock().unwrap().len(),1);
        let other=br#"{"table":"requests_raw","start_us":0,"end_us":2000000,"columns":["location"],"distinct":true}"#;
        main.dispatch("/runs/test/query",&headers,other).unwrap();
        assert_eq!(held_run.summary_cache.lock().unwrap().len(),2);
        for end in 3..12 {
            let q=json!({"table":"requests_raw","start_us":0,"end_us":end*1_000_000,"columns":["location"],"distinct":true});
            main.dispatch("/runs/test/query",&headers,&serde_json::to_vec(&q).unwrap()).unwrap();
        }
        let cache=held_run.summary_cache.lock().unwrap();
        assert_eq!(cache.len(),8);
        assert_eq!(serde_json::from_str::<Value>(&cache.front().unwrap().0).unwrap()["end_us"],4_000_000);
        drop(cache);
        // Sealed answers outlive resident-run eviction: no reopen for a cached query.
        let last=json!({"table":"requests_raw","start_us":0,"end_us":11_000_000,"columns":["location"],"distinct":true});
        let cached=main.dispatch("/runs/test/query",&headers,&serde_json::to_vec(&last).unwrap()).unwrap();
        drop(held_run);
        main.runs.lock().unwrap().clear();
        assert_eq!(main.dispatch("/runs/test/query",&headers,&serde_json::to_vec(&last).unwrap()).unwrap(),cached);
        assert!(main.runs.lock().unwrap().is_empty());
        assert_eq!(opened["sealed"],true);
        assert_eq!(opened["run_complete"],false);
        assert_eq!(before, fs::read_dir(root.join("test/data")).unwrap().count());
        assert!(main.dispatch("/runs/test/finalize", &headers,b"{}").unwrap_err().starts_with("403"));
        let hardware_path=root.join("test/data").join(sealed_summary::HARDWARE);
        let original_hardware=fs::read(&hardware_path).unwrap();
        let mut corrupt_hardware=original_hardware.clone();corrupt_hardware[0]^=1;
        fs::write(&hardware_path,corrupt_hardware).unwrap();
        assert!(bundle::inspect(&root.join("test/data"),"test").unwrap_err().contains("checksum"));
        fs::write(&hardware_path,original_hardware).unwrap();
        // Clearing errors replaces the run directory with a verified copy that the
        // service reopens, keeping the hardware snapshot and every other answer.
        let summary=br#"{"table":"requests_aggregated_1s","start_us":0,"end_us":1000000,"histograms":true,"collapse_time":true,"final_statistics":true}"#;
        let before_summary=live.dispatch("/runs/test/query",&headers,summary).unwrap();
        assert!(live.dispatch("/runs/test/clear",&headers,br#"{"streams":["transactions"]}"#).unwrap_err().starts_with("400"));
        let producer=HashMap::from([("authorization".to_string(), format!("Bearer {}", "b".repeat(48)))]);
        assert!(live.dispatch("/runs/test/clear",&producer,br#"{"streams":["requests_error"]}"#).unwrap_err().starts_with("403"));
        let cleared=live.dispatch("/runs/test/clear",&headers,br#"{"streams":["requests_error"]}"#).unwrap();
        assert_eq!(cleared["cleared"],json!(["requests_error"]));
        assert!(root.join("test/bundle.json").is_file() && !root.join("test/data").exists());
        let leftovers:Vec<_>=fs::read_dir(&root).unwrap().map(|e|e.unwrap().file_name().to_string_lossy().to_string()).filter(|n|n.starts_with(".clear-")||n.starts_with(".deleted-")).collect();
        assert!(leftovers.is_empty(),"no staging or old copy is left: {leftovers:?}");
        assert_eq!(live.dispatch("/runs/test/query",&headers,summary).unwrap(),before_summary);
        assert_eq!(live.dispatch("/runs/test/query", &headers, hardware_query).unwrap()["statistics"],hardware);
        let path = root.join("test/bundle.json");
        let mut bad: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        bad["files"] = json!([]);
        fs::write(path, serde_json::to_vec(&bad).unwrap()).unwrap();
        assert!(bundle::inspect(&root.join("test"),"test").is_err());
        fs::remove_dir_all(root).unwrap();
    }

}

include!("../../../embedded.rs");

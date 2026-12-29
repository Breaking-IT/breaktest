//! A run owns one writer. Pollers may fail or lag without blocking load.
pub(crate) mod askpass;
pub(crate) mod collect;
mod identity;
use bt_live::eprintln;
use bt_results::monitoring::{Store, fields, limits};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
type Result<T> = std::result::Result<T, &'static str>;
/// A poll's failure. A remote collector supplies its own text.
pub(crate) type Failure = std::borrow::Cow<'static, str>;

// Collectors send these texts to the controller, which compares them. Keep them stable.
const PASSWORD_REJECTED: &str =
    "SSH password rejected. Check the username, password and server password authentication.";
const PASSWORD_UNCONFIRMED: &str = "SSH password sent, but the server gave no answer";
/// The assignment left the controller and no result came back.
pub(crate) const NO_RESULT: &str = "Collector gave no result";
/// Older collectors report failures without a reason.
pub(crate) const NO_REASON: &str = "Remote collection failed";

/// Decides when password polling must end, so a run cannot lock the account.
/// Failures that never reached the login are retried.
#[derive(Default)]
struct PasswordGuard {
    unanswered: u8,
}
impl PasswordGuard {
    fn halt(&mut self, error: Option<&str>) -> bool {
        match error {
            None => self.unanswered = 0,
            Some(PASSWORD_REJECTED) => return true,
            Some(PASSWORD_UNCONFIRMED | NO_RESULT | NO_REASON) => self.unanswered += 1,
            Some(_) => {}
        }
        self.unanswered >= 2
    }
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Target {
    id: String,
    source: String,
    address: String,
    #[serde(default)]
    credential: String,
    #[serde(default)]
    via: String,
    #[serde(default)]
    preset: String,
    #[serde(default)]
    include: Vec<String>,
    #[serde(default)]
    exclude: Vec<String>,
    // An absent device list follows all devices, including newly attached ones.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    devices: BTreeMap<String, Vec<String>>,
    #[serde(default = "interval")]
    interval_seconds: u64,
}
fn interval() -> u64 {
    5
}
impl Target {
    fn timeout(&self) -> Duration {
        Duration::from_millis(self.interval_seconds.clamp(1, 10) * 900)
    }
    fn selected(&self, metric: &str, family: &str) -> bool {
        let matches = |list: &[String]| list.iter().any(|n| n == metric || n == family);
        !matches(&self.exclude)
            && (matches(&self.include)
                || match self.preset.as_str() {
                    "custom" => false,
                    "all" => true,
                    _ => {
                        metric.starts_with("linux_")
                            || matches!(
                                metric,
                                "node_cpu_seconds_total"
                                    | "node_memory_MemTotal_bytes"
                                    | "node_memory_MemAvailable_bytes"
                                    | "node_network_receive_bytes_total"
                                    | "node_network_transmit_bytes_total"
                                    | "node_disk_read_bytes_total"
                                    | "node_disk_written_bytes_total"
                                    | "process_cpu_usage"
                                    | "system_cpu_usage"
                                    | "jvm_memory_used_bytes"
                                    | "jvm_memory_max_bytes"
                                    | "process_resident_memory_bytes"
                                    | "process_cpu_seconds_total"
                                    | "http_server_requests_seconds_count"
                                    | "http_server_requests_seconds_sum"
                                    | "jvm_gc_pause_seconds_sum"
                                    | "jvm_gc_pause_seconds_count"
                            )
                    }
                })
    }
    /// The name Studio shows. The stored source names the format it reads.
    fn label(&self) -> &str {
        match self.source.as_str() {
            "prometheus" => "Spring Boot",
            "ssh" => "SSH",
            other => other,
        }
    }
    fn local(&self) -> bool {
        self.via.is_empty() || self.via == "controller"
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Credentials {
    address: String,
    via: String,
    token: Option<String>,
    user: Option<String>,
    password: Option<String>,
    key: Option<String>,
    known_hosts: Option<String>,
    // Never allow a remote assignment to select identities owned by the agent.
    #[serde(skip)]
    local_identity: bool,
}
#[derive(Serialize, Deserialize)]
pub(crate) struct Reading {
    table: String,
    metric: String,
    kind: String,
    unit: String,
    labels: BTreeMap<String, String>,
    instance: String,
    values: Vec<Value>,
}

fn project(path: &Path) -> &Path {
    if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(Path::new("."))
    }
}
fn entry(path: &Path, name: &str) -> Result<keyring::Entry> {
    let id = identity::binding(path, name)?;
    keyring::Entry::new("BreakTest Monitoring", &id).map_err(|_| "Credential store unavailable")
}
fn secret(path: &Path, file: Option<&Value>, name: &str) -> Result<Value> {
    if let Some(file) = file {
        return file
            .get(name)
            .cloned()
            .ok_or("Missing monitoring credential");
    }
    if name.starts_with(identity::PREFIX) {
        return identity::read(path, name);
    }
    let s = entry(path, name)?
        .get_password()
        .map_err(|err| match err {
        keyring::Error::NoEntry if name.starts_with("agent:")=>"Collector credential missing. Check Collect via in Connect.",
        keyring::Error::NoEntry=>"Monitoring credential missing. Enter credentials in Connect and discover metrics again.",
        keyring::Error::NoStorageAccess(_)=>"Access denied to the system credential store. Check its permissions and unlock it.",
        _=>"Monitoring credential unavailable. Check system credential access and reconnect in Studio.",
    })?;
    serde_json::from_str(&s).map_err(|_| "Invalid credential")
}
fn resolve(path: &Path, file: Option<&Value>, t: &Target) -> Result<(Credentials, Option<Value>)> {
    let c = if !t.credential.is_empty() {
        if t.credential.starts_with("agent:") {
            return Err("Reserved credential name");
        }
        let mut value = secret(path, file, &t.credential)?;
        if file.is_some() {
            for (field, key) in [("keyFile", "key"), ("tokenFile", "token")] {
                if let Some(f) = value[field].as_str() {
                    let mut data = std::fs::read_to_string(f)
                        .map_err(|_| "Cannot read monitoring credential file")?;
                    if key == "token" {
                        data.truncate(data.trim_end().len())
                    }
                    value[key] = json!(data);
                }
            }
        }
        let local_identity = value["useLocalIdentity"] == true;
        if local_identity && !t.local() {
            return Err("Local SSH identities require controller collection");
        }
        let mut c: Credentials = serde_json::from_value(value).map_err(|_| "Invalid credential")?;
        c.local_identity = local_identity;
        if t.source == "ssh" {
            c.token = None
        } else {
            c.password = None;
            c.key = None;
            c.known_hosts = None;
            c.user = None;
        }
        if c.address != t.address || c.via != t.via {
            return Err("Credential not approved for this destination or collector");
        }
        c
    } else {
        Credentials::default()
    };
    if t.source == "ssh" && !c.local_identity && c.key.is_none() && c.password.is_none() {
        return Err("Missing SSH credential");
    }
    if !t.credential.is_empty() && t.source == "prometheus" && c.token.is_none() {
        return Err("Missing bearer credential");
    }
    let remote = if t.local() {
        None
    } else {
        Some(secret(path, file, &format!("agent:{}", t.via))?)
    };
    Ok((c, remote))
}
pub(crate) fn poll_local(t: &Target, c: &Credentials, stop: &AtomicBool) -> Result<Vec<Reading>> {
    let rows = collect::poll(t, c, stop)?;
    if rows.is_empty() {
        return Err("No selected metrics available");
    }
    Ok(rows)
}
fn poll(
    t: &Target,
    auth: &Result<(Credentials, Option<Value>)>,
    stop: &AtomicBool,
) -> std::result::Result<Vec<Reading>, Failure> {
    let (c, remote) = auth.as_ref().map_err(|e| *e)?;
    if let Some(v) = remote {
        let mut rows: Vec<Reading> = super::generator::monitor_poll(v, &t.via, t, c, false)?;
        // Older agents do not apply the device filter.
        rows.retain(|r| {
            t.devices
                .get(&r.table)
                .is_none_or(|ids| r.labels.values().any(|id| ids.contains(id)))
        });
        return if rows.is_empty() {
            Err("No selected metrics available".into())
        } else {
            Ok(rows)
        };
    }
    Ok(poll_local(t, c, stop)?)
}

#[derive(clap::Args)]
pub struct Setup {
    project: std::path::PathBuf,
    #[arg(long)]
    action: String,
}
impl Setup {
    pub fn run(self) -> std::process::ExitCode {
        match self.execute() {
            Ok(v) => {
                println!("{v}");
                std::process::ExitCode::SUCCESS
            }
            Err(e) => super::failed(e),
        }
    }
    fn execute(self) -> std::result::Result<Value, Failure> {
        let mut v: Value =
            serde_json::from_reader(std::io::stdin()).map_err(|_| "Invalid monitoring input")?;
        match self.action.as_str() {
            "credential" => {
                let name = v["name"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("Missing credential name")?;
                if name.starts_with(identity::PREFIX) {
                    identity::update(&self.project, name, v["value"].clone())?;
                    return Ok(json!(true));
                }
                let e = entry(&self.project, name)?;
                if v["value"].is_null() {
                    e.delete_credential()
                        .map_err(|_| "Cannot remove credential")?
                } else {
                    e.set_password(&v["value"].to_string())
                        .map_err(|_| "Cannot store credential")?
                }
                Ok(json!(true))
            }
            "discover" => {
                v["preset"] = json!("all");
                v["exclude"] = json!([]);
                v["devices"] = json!({});
                let t: Target =
                    serde_json::from_value(v).map_err(|_| "Invalid monitoring target")?;
                let (c, remote) = resolve(&self.project, None, &t)?;
                let names: Value = if let Some(v) = remote {
                    super::generator::monitor_poll(&v, &t.via, &t, &c, true)?
                } else {
                    collect::discover(&t, &c)?
                };
                Ok(names)
            }
            _ => Err("Unknown monitoring action".into()),
        }
    }
}

#[derive(Default, Deserialize)]
struct Project {
    configurations: BTreeMap<String, Vec<Target>>,
    tests: BTreeMap<String, Vec<String>>,
    #[serde(default, rename = "selectedMachines")]
    selected_machines: BTreeMap<String, BTreeMap<String, Vec<String>>>,
}
fn targets(config: &Project, test: &str) -> Vec<Target> {
    let mut list = BTreeMap::new();
    for name in config.tests.get(test).into_iter().flatten() {
        let Some(items) = config.configurations.get(name) else {
            eprintln!("Monitoring warning: unknown configuration {name}");
            continue;
        };
        let selection = config
            .selected_machines
            .get(test)
            .and_then(|groups| groups.get(name));
        for t in items {
            if selection.is_some_and(|ids| !ids.contains(&t.id)) {
                continue;
            }
            if t.id.is_empty() || t.id.len() > 128 || !(1..=3600).contains(&t.interval_seconds) {
                eprintln!("Monitoring warning: invalid target or interval");
                continue;
            }
            let item = list.entry(t.id.clone()).or_insert_with(|| Some(t.clone()));
            if item.as_ref() != Some(t) {
                *item = None;
                eprintln!("Monitoring warning: conflicting definitions for {}", t.id)
            }
        }
    }
    if list.len() > 64 {
        eprintln!("Monitoring warning: at most 64 targets can be polled per run")
    }
    list.into_values().flatten().take(64).collect()
}
#[derive(Clone, Default)]
struct MonitorLog {
    id: String,
    emit: Option<fn(Value)>,
}
impl MonitorLog {
    fn send(&self, level: &str, message: impl std::fmt::Display) {
        let line = format!("[{level}] Monitoring: {message}").replace(['\n', '\r'], " ");
        bt_engine::run_log::record(format_args!("{line}"));
        if let Some(emit) = self.emit {
            emit(json!({"type":"monitorLog","run":self.id,"message":line}));
        } else {
            // Also reaches a Studio that follows this run.
            bt_live::log(format_args!("{line}"));
        }
    }
}

pub struct Session {
    capture: Option<bt_engine::run_log::Capture>,
    cancel: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
    log: MonitorLog,
    root: std::path::PathBuf,
    limits: Vec<Value>,
    /// Every machine of the project. `None`: its settings cannot be read.
    configured: Option<BTreeSet<String>>,
    selected: BTreeSet<String>,
}
impl Session {
    /// Ends the collection and checks the test's limits on what it recorded.
    pub fn finish(mut self) -> Vec<Value> {
        self.stop();
        if self.limits.is_empty() {
            return vec![];
        }
        let servers = bt_results::monitoring::server_statistics(&self.root, &self.log.id, None)
            .unwrap_or_else(|e| {
                self.log
                    .send("warn", format_args!("Cannot check the limits: {e}"));
                vec![]
            });
        let results = limits::evaluate(
            &self.limits,
            self.configured.as_ref(),
            &self.selected,
            &servers,
        );
        for result in &results {
            let level = if result["passed"] == true {
                "info"
            } else {
                "error"
            };
            self.log.send(level, limits::describe(result));
        }
        results
    }
    fn stop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(task) = self.worker.take() {
            task.thread().unpark();
            let _ = task.join();
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
        if let Some(capture) = self.capture.take()
            && let Err(e) = capture.finish()
        {
            eprintln!("Monitoring log could not be finalized: {e}");
        }
    }
}
pub fn start(
    path: &Path,
    test: &str,
    secrets: Option<&Path>,
    run: &bt_results::Run,
    emit: Option<fn(Value)>,
) -> Option<Session> {
    let file = project(path).join("monitoring.json");
    if !file.is_file() {
        return None;
    }
    let log = MonitorLog {
        id: run.id().into(),
        emit,
    };
    // Ordinary CLI runs already capture diagnostics. A generator controller
    // stays alive between tests, so scope its capture to this session only.
    let capture = emit.and_then(|_| {
        bt_engine::run_log::Capture::start(&run.directory())
            .map_err(|e| log.send("warn", format_args!("Cannot save run log: {e}")))
            .ok()
    });
    let text = std::fs::read(file).unwrap_or_default();
    let config = serde_json::from_slice::<Project>(&text);
    let limits = limits::of(&text, test);
    let valid = config.is_ok();
    let config = config.unwrap_or_else(|_| {
        log.send("warn", "Invalid monitoring.json");
        Project::default()
    });
    let targets = targets(&config, test);
    if targets.is_empty() && limits.is_empty() {
        return None;
    }
    let mut session = Session {
        capture,
        cancel: Arc::new(AtomicBool::new(false)),
        worker: None,
        log: log.clone(),
        root: run.root().to_owned(),
        limits,
        configured: valid.then(|| {
            let machines = config.configurations.values().flatten();
            machines.map(|t| t.id.clone()).collect()
        }),
        selected: targets.iter().map(|t| t.id.clone()).collect(),
    };
    if targets.is_empty() {
        return Some(session);
    }
    let secrets = secrets.map(|s| {
        serde_json::from_slice(&std::fs::read(s).unwrap_or_default()).unwrap_or_else(|_| {
            log.send("warn", "Invalid or missing secrets file");
            json!({})
        })
    });
    let dir = run.directory();
    let origin = run.started_ms();
    let project = path.to_owned();
    let stop = session.cancel.clone();
    let worker = thread::Builder::new()
        .name("monitoring".into())
        .spawn(move || {
            let mut view = View {
                log,
                ..Default::default()
            };
            let mut tasks = vec![];
            let result = (|| -> std::result::Result<(), String> {
                let db = Store::create(&dir, origin)?;
                let (tx, rx) = mpsc::sync_channel(32);
                let mut resolving = Vec::new();
                let secrets = Arc::new(secrets);
                for t in targets {
                    let via = if t.local() {
                        "controller"
                    } else {
                        t.via.as_str()
                    };
                    view.log.send(
                        "info",
                        format_args!("{} · connecting via {} ({})", t.id, via, t.label()),
                    );
                    let (tx, stop, path, secrets) =
                        (tx.clone(), stop.clone(), project.clone(), secrets.clone());
                    let pending = Arc::new(AtomicBool::new(true));
                    resolving.push((t.id.clone(), pending.clone(), Instant::now()));
                    let holds_files = t.source == "ssh" && t.local();
                    let resolved = pending.clone();
                    let task = thread::Builder::new()
                        .name("monitor-poll".into())
                        .spawn(move || {
                            let mut auth = resolve(&path, secrets.as_ref().as_ref(), &t);
                            pending.store(false, Ordering::Release);
                            let mut failures = 0;
                            let mut guard = PasswordGuard::default();
                            while !stop.load(Ordering::Acquire) {
                                let now = Instant::now();
                                // A local approval can be corrected while a test is running.
                                if failures > 0
                                    && auth.is_err()
                                    && t.credential.starts_with(identity::PREFIX)
                                {
                                    auth = resolve(&path, secrets.as_ref().as_ref(), &t);
                                }
                                let result = poll(&t, &auth, &stop);
                                if stop.load(Ordering::Acquire) {
                                    break;
                                }
                                failures = if result.is_err() {
                                    (failures + 1).min(4)
                                } else {
                                    0
                                };
                                let halt = auth.as_ref().is_ok_and(|(c, _)| c.password.is_some())
                                    && guard.halt(result.as_ref().err().map(AsRef::as_ref));
                                let ms = SystemTime::now()
                                    .duration_since(UNIX_EPOCH)
                                    .unwrap_or_default()
                                    .as_millis() as i64;
                                if tx.try_send((t.clone(), ms, result)).is_err() {
                                    eprintln!("Monitoring warning: sample dropped")
                                }
                                if halt {
                                    break;
                                }
                                let wait =
                                    Duration::from_secs(t.interval_seconds * (1 << failures));
                                thread::park_timeout(
                                    wait.saturating_sub(now.elapsed())
                                        .max(Duration::from_millis(100)),
                                );
                            }
                        })
                        .map_err(|e| e.to_string())?;
                    tasks.push((task, holds_files.then_some(resolved)));
                }
                drop(tx);
                let mut published = Instant::now() - Duration::from_secs(2);
                let mut dirty = false;
                while !stop.load(Ordering::Acquire) {
                    match rx.recv_timeout(Duration::from_millis(100)) {
                        Ok((t, time, result)) => {
                            view.write(&db, &t, time, result)?;
                            dirty = true;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        _ => {}
                    }
                    resolving.retain(|(id, pending, since)| {
                        if !pending.load(Ordering::Acquire) {
                            return false;
                        }
                        if since.elapsed() < Duration::from_secs(3) {
                            return true;
                        }
                        view.log.send(
                            "warn",
                            format_args!(
                                "{id} · waiting for credential lookup. Check for a system prompt."
                            ),
                        );
                        false
                    });
                    if dirty && published.elapsed() >= Duration::from_secs(1) {
                        if let Err(e) = db.publish(&json!(view.live)) {
                            view.log
                                .send("warn", format_args!("Preview unavailable: {e}"))
                        }
                        published = Instant::now();
                        dirty = false;
                    }
                }
                for (task, _) in &tasks {
                    task.thread().unpark()
                }
                while let Ok((t, time, result)) = rx.try_recv() {
                    view.write(&db, &t, time, result)?
                }
                db.seal()
            })();
            stop.store(true, Ordering::Release);
            if let Err(e) = result {
                view.log.send("warn", e)
            }
            // The process may exit right after this. Wait for local SSH polls to
            // stop, so they remove their private key files. A thread still waiting
            // for the credential store has none and may be behind a system prompt.
            for (task, resolving) in tasks {
                task.thread().unpark();
                if resolving
                    .is_some_and(|pending: Arc<AtomicBool>| !pending.load(Ordering::Acquire))
                {
                    let _ = task.join();
                }
            }
        })
        .map_err(|e| eprintln!("Monitoring warning: {e}"))
        .ok();
    session.worker = worker;
    Some(session)
}
/// The metric name, kind and unit of a Linux column.
fn linux_field<'a>(table: &str, name: &'a str) -> (&'a str, &'static str, &'static str) {
    match (table, name) {
        ("linux_cpu", _) => (name, "counter", "ticks"),
        ("linux_memory", _) => (name, "gauge", "B"),
        ("linux_load", _) => (name, "gauge", ""),
        ("linux_filesystem", "used_pct") => (name, "gauge", "%"),
        ("linux_filesystem", _) => (name, "gauge", "B"),
        ("linux_tcp", "established" | "time_wait") => (name, "gauge", ""),
        // Studio shows the rate as a percentage of one core.
        ("linux_process", "cpu_ms") => ("cpu", "counter", "cpu_ms"),
        ("linux_process", "memory") => (name, "gauge", "B"),
        ("linux_process", _) => (name, "gauge", ""),
        (_, n) if n.ends_with("bytes") => (name, "counter", "B"),
        (_, n) if n.ends_with("_ms") => (name, "counter", "ms"),
        _ => (name, "counter", ""),
    }
}
const MAX_SERIES: usize = 4096;
#[derive(Default)]
struct View {
    log: MonitorLog,
    limited: bool,
    ids: HashMap<String, String>,
    states: HashMap<String, String>,
    live: BTreeMap<String, std::collections::VecDeque<Value>>,
}
impl View {
    fn write(
        &mut self,
        db: &Store,
        t: &Target,
        time: i64,
        result: std::result::Result<Vec<Reading>, Failure>,
    ) -> std::result::Result<(), String> {
        let state = match &result {
            Ok(_) => "Connected",
            Err(reason) => reason.as_ref(),
        };
        let mut batches = BTreeMap::<String, Vec<Value>>::new();
        if self.states.get(&t.id).map(String::as_str) != Some(state) {
            match &result {
                Ok(rows) => {
                    let action = if self.states.contains_key(&t.id) {
                        "reconnected"
                    } else {
                        "connected"
                    };
                    self.log.send(
                        "info",
                        format_args!("{} · {action} · {} streams", t.id, rows.len()),
                    );
                }
                Err(reason) => self.log.send(
                    "warn",
                    format_args!("{} · collection failed · {reason}", t.id),
                ),
            }
            self.states.insert(t.id.clone(), state.into());
            batches.insert(
                "events".into(),
                vec![json!([time,t.id,{"message":state,"available":result.is_ok()}])],
            );
        }
        for row in result.unwrap_or_default() {
            let Some(cols) = fields(&row.table) else {
                continue;
            };
            if !(row.table == "prometheus" || row.table.starts_with("linux_"))
                || row.values.len() != cols.len()
            {
                continue;
            }
            let key = json!([
                t.id,
                row.table,
                row.metric,
                row.labels,
                row.instance,
                row.kind,
                row.unit
            ])
            .to_string();
            if !self.ids.contains_key(&key) {
                // Series already in the catalog keep recording past the limit.
                if self.ids.len() >= MAX_SERIES {
                    if !std::mem::replace(&mut self.limited, true) {
                        self.log.send(
                            "warn",
                            format_args!(
                                "Series limit of {MAX_SERIES} reached. New series are skipped."
                            ),
                        );
                    }
                    continue;
                }
                let id = self.ids.len().to_string();
                let metrics: Vec<_> = cols
                    .iter()
                    .map(|name| {
                        let (metric, kind, unit) = match row.table.as_str() {
                            "prometheus" => {
                                (row.metric.as_str(), row.kind.as_str(), row.unit.as_str())
                            }
                            table => linux_field(table, name),
                        };
                        json!({"metric":metric,"kind":kind,"unit":unit,"column":name})
                    })
                    .collect();
                let descriptor = json!({
                  "target":t.id,"source":t.source,"via":t.via,"table":row.table,
                  "instance":row.instance,"labels":row.labels,"interval":t.interval_seconds,
                  "fields":metrics
                });
                batches
                    .entry("catalog".into())
                    .or_default()
                    .push(json!([time, id, descriptor]));
                self.ids.insert(key.clone(), id);
            }
            let mut values = vec![json!(time), json!(self.ids[&key])];
            values.extend(row.values);
            batches
                .entry(row.table)
                .or_default()
                .push(Value::Array(values));
        }
        for (table, rows) in batches {
            for chunk in rows.chunks(128) {
                db.append(&table, chunk)?
            }
            let history = self.live.entry(table.clone()).or_default();
            history.extend(rows);
            if table != "catalog" {
                while history.len() > 16384 {
                    history.pop_front();
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_assignments_are_polled_once_and_conflicts_are_skipped() {
        let target =
            json!({"id":"app","source":"prometheus","address":"https://app.example/metrics"});
        let mut config: Project = serde_json::from_value(json!({
        "configurations":{"a":[target],"b":[target]},"tests":{"load":["a","b"]}
        }))
        .unwrap();
        assert_eq!(targets(&config, "load").len(), 1);
        assert!(targets(&config, "smoke").is_empty());
        config.configurations.get_mut("b").unwrap()[0].via = "agent".into();
        assert!(targets(&config, "load").is_empty());
    }

    #[test]
    fn secret_binding_requires_the_approved_destination_and_collector() {
        let mut t:Target=serde_json::from_value(json!({"id":"app","source":"prometheus","credential":"read","address":"https://app.example/metrics"})).unwrap();
        let file = json!({"read":{"address":t.address,"token":"example","key":"unrelated","password":"unrelated"}});
        let lookup = |target: &Target| resolve(Path::new("."), Some(&file), target);
        let (c, _) = lookup(&t).unwrap();
        assert!(c.key.is_none() && c.password.is_none());
        assert_eq!(c.token.as_deref(), Some("example"));
        t.via = "remote".into();
        assert!(lookup(&t).is_err());
        t.via.clear();
        t.address.push_str("/other");
        assert!(lookup(&t).is_err());
    }

    #[test]
    fn ssh_password_only_goes_to_approved_collector_and_never_into_target() {
        let target: Target = serde_json::from_value(json!({
            "source":"ssh","id":"app","address":"host","via":"lg","credential":"reader"
        }))
        .unwrap();
        let file = json!({
            "reader":{"address":"host","via":"lg","user":"reader","password":"secret-value","knownHosts":"verified"},
            "agent:lg":{"url":"wss://lg"}
        });
        let (auth, _) = resolve(Path::new("."), Some(&file), &target).unwrap();
        assert_eq!(auth.password.as_deref(), Some("secret-value"));
        assert!(
            !serde_json::to_string(&target)
                .unwrap()
                .contains("secret-value")
        );
        let mut changed = target.clone();
        changed.via.clear();
        assert!(resolve(Path::new("."), Some(&file), &changed).is_err());
        let forged: Credentials = serde_json::from_value(json!({"useLocalIdentity":true})).unwrap();
        assert!(!forged.local_identity);
    }

    #[test]
    fn availability_changes_and_metric_definitions_round_trip() {
        static MESSAGES: std::sync::Mutex<Vec<Value>> = std::sync::Mutex::new(Vec::new());
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("test");
        std::fs::create_dir(&dir).unwrap();
        let db = Store::create(&dir, 0).unwrap();
        let t:Target=serde_json::from_value(json!({"id":"app","source":"prometheus","preset":"all","address":"https://app.example/metrics"})).unwrap();
        let mut view = View {
            log: MonitorLog {
                id: "test".into(),
                emit: Some(|e| MESSAGES.lock().unwrap().push(e)),
            },
            ..View::default()
        };
        let rows = || {
            Ok(vec![Reading {
                metric: "used".into(),
                kind: "gauge".into(),
                unit: "B".into(),
                labels: BTreeMap::new(),
                table: "prometheus".into(),
                values: vec![json!(1234.0)],
                instance: "one".into(),
            }])
        };
        view.write(&db, &t, 1000, rows()).unwrap();
        view.write(&db, &t, 6000, Err("timeout".into())).unwrap();
        view.write(&db, &t, 11000, Err("timeout".into())).unwrap();
        view.write(&db, &t, 16000, rows()).unwrap();
        let logs = MESSAGES.lock().unwrap();
        assert_eq!(logs.len(), 3);
        assert!(
            logs.iter()
                .all(|e| e["run"] == "test" && e["type"] == "monitorLog")
        );
        assert!(logs[0]["message"].as_str().unwrap().contains("connected"));
        assert!(logs[1]["message"].as_str().unwrap().starts_with("[warn]"));
        assert!(logs[2]["message"].as_str().unwrap().contains("reconnected"));
        db.publish(&json!(view.live)).unwrap();
        let snap = || bt_results::monitoring::snapshot(tmp.path(), "test").unwrap();
        let live = snap();
        assert_eq!(live["data"]["events"].as_array().unwrap().len(), 3);
        assert_eq!(live["data"]["catalog"].as_array().unwrap().len(), 1);
        db.seal().unwrap();
        assert_eq!(snap(), live);
    }
}

#[cfg(test)]
mod failure_tests {
    use super::*;
    #[test]
    fn password_polling_survives_failures_that_never_reached_the_login() {
        let mut guard = PasswordGuard::default();
        for _ in 0..10 {
            assert!(!guard.halt(Some("Monitoring agent unavailable")));
        }
        assert!(!guard.halt(Some(PASSWORD_UNCONFIRMED)));
        assert!(!guard.halt(None));
        assert!(!guard.halt(Some(NO_RESULT)));
        assert!(!guard.halt(Some("Monitoring agent unavailable")));
        assert!(guard.halt(Some(NO_REASON)));
        assert!(PasswordGuard::default().halt(Some(PASSWORD_REJECTED)));
    }

    #[test]
    fn known_series_keep_recording_past_the_limit() {
        static WARNINGS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("test");
        std::fs::create_dir(&dir).unwrap();
        let db = Store::create(&dir, 0).unwrap();
        let t: Target = serde_json::from_value(
            json!({"id":"app","source":"prometheus","address":"https://app.example/metrics"}),
        )
        .unwrap();
        let mut view = View {
            log: MonitorLog {
                id: "test".into(),
                emit: Some(|e| {
                    if e["message"].as_str().unwrap().contains("Series limit") {
                        WARNINGS.fetch_add(1, Ordering::Relaxed);
                    }
                }),
            },
            ..View::default()
        };
        let row = |name: String| Reading {
            metric: name,
            kind: "gauge".into(),
            unit: String::new(),
            labels: BTreeMap::new(),
            table: "prometheus".into(),
            values: vec![json!(1.0)],
            instance: String::new(),
        };
        view.write(&db, &t, 1000, Ok(vec![row("known".into())]))
            .unwrap();
        for i in view.ids.len()..MAX_SERIES {
            view.ids.insert(format!("filler {i}"), i.to_string());
        }
        for time in [2000, 3000] {
            // The new series sorts ahead of the known one.
            let rows = vec![row(format!("new {time}")), row("known".into())];
            view.write(&db, &t, time, Ok(rows)).unwrap();
        }
        assert_eq!(view.live["prometheus"].len(), 3);
        assert_eq!(view.live["catalog"].len(), 1);
        assert_eq!(WARNINGS.load(Ordering::Relaxed), 1);
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;
    #[test]
    fn machines_are_selected_per_test() {
        let config:Project=serde_json::from_value(json!({"configurations":{"pair":[{"id":"a","source":"ssh","address":"host1"},{"id":"b","source":"ssh","address":"host2"}]},"tests":{"load":["pair"],"smoke":["pair"]},"selectedMachines":{"smoke":{"pair":["b"]}}})).unwrap();
        assert_eq!(targets(&config, "load").len(), 2);
        assert_eq!(targets(&config, "smoke").len(), 1);
        assert_eq!(targets(&config, "smoke")[0].id, "b");
    }
}

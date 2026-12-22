//! A run owns one writer. Pollers may fail or lag without blocking load.
pub(crate) mod collect;
use bt_results::monitoring::{Store, fields};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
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
    use sha2::{Digest, Sha256};
    let root = project(path)
        .canonicalize()
        .map_err(|_| "Unknown project")?;
    let id = hex::encode(Sha256::digest(format!("{}\0{name}", root.display())));
    keyring::Entry::new("BreakTest Monitoring", &id).map_err(|_| "Credential store unavailable")
}
fn secret(path: &Path, file: Option<&Value>, name: &str) -> Result<Value> {
    if let Some(file) = file {
        return file
            .get(name)
            .cloned()
            .ok_or("Missing monitoring credential");
    }
    let s = entry(path, name)?
        .get_password()
        .map_err(|_| "Monitoring credential unavailable")?;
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
    if t.source == "ssh" && !c.local_identity && c.key.is_none() {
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
pub(crate) fn poll_local(t: &Target, c: &Credentials) -> Result<Vec<Reading>> {
    let rows = collect::poll(t, c)?;
    if rows.is_empty() {
        return Err("No selected metrics available");
    }
    Ok(rows)
}
fn poll(t: &Target, auth: &Result<(Credentials, Option<Value>)>) -> Result<Vec<Reading>> {
    let (c, remote) = auth.as_ref().map_err(|e| *e)?;
    if let Some(v) = remote {
        return super::generator::monitor_poll(v, &t.via, t, c, false);
    }
    poll_local(t, c)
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
    fn execute(self) -> Result<Value> {
        let mut v: Value =
            serde_json::from_reader(std::io::stdin()).map_err(|_| "Invalid monitoring input")?;
        match self.action.as_str() {
            "credential" => {
                let name = v["name"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("Missing credential name")?;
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
                let t: Target =
                    serde_json::from_value(v).map_err(|_| "Invalid monitoring target")?;
                let (c, remote) = resolve(&self.project, None, &t)?;
                let names: BTreeMap<String, usize> = if let Some(v) = remote {
                    super::generator::monitor_poll(&v, &t.via, &t, &c, true)?
                } else {
                    collect::discover(&t, &c)?
                };
                Ok(json!(names))
            }
            _ => Err("Unknown monitoring action"),
        }
    }
}

#[derive(Deserialize)]
struct Project {
    configurations: BTreeMap<String, Vec<Target>>,
    tests: BTreeMap<String, Vec<String>>,
}
fn targets(config: &Project, test: &str) -> Vec<Target> {
    let mut list = BTreeMap::new();
    for name in config.tests.get(test).into_iter().flatten() {
        let Some(items) = config.configurations.get(name) else {
            eprintln!("Monitoring warning: unknown configuration {name}");
            continue;
        };
        for t in items {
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
pub struct Session {
    cancel: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(task) = self.worker.take() {
            task.thread().unpark();
            let _ = task.join();
        }
    }
}
pub fn start(
    path: &Path,
    test: &str,
    secrets: Option<&Path>,
    run: &bt_results::Run,
) -> Option<Session> {
    let file = project(path).join("monitoring.json");
    if !file.is_file() {
        return None;
    }
    let config: Project = serde_json::from_slice(&std::fs::read(file).unwrap_or_default())
        .map_err(|_| eprintln!("Monitoring warning: invalid monitoring.json"))
        .ok()?;
    let targets = targets(&config, test);
    if targets.is_empty() {
        return None;
    }
    let secrets = secrets.map(|s| {
        serde_json::from_slice(&std::fs::read(s).unwrap_or_default()).unwrap_or_else(|_| {
            eprintln!("Monitoring warning: invalid or missing secrets file");
            json!({})
        })
    });
    let dir = run.directory();
    let origin = run.started_ms();
    let project = path.to_owned();
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = cancel.clone();
    let worker = thread::Builder::new()
        .name("monitoring".into())
        .spawn(move || {
            let result = (|| -> std::result::Result<(), String> {
                let db = Store::create(&dir, origin)?;
                let (tx, rx) = mpsc::sync_channel(32);
                let mut tasks = vec![];
                let secrets = Arc::new(secrets);
                let mut view = View::default();
                for t in targets {
                    let (tx, stop, path, secrets) =
                        (tx.clone(), stop.clone(), project.clone(), secrets.clone());
                    let task = thread::Builder::new()
                        .name("monitor-poll".into())
                        .spawn(move || {
                            let auth = resolve(&path, secrets.as_ref().as_ref(), &t);
                            let mut failures = 0;
                            while !stop.load(Ordering::Acquire) {
                                let now = Instant::now();
                                let result = poll(&t, &auth);
                                if stop.load(Ordering::Acquire) {
                                    break;
                                }
                                failures = if result.is_err() {
                                    (failures + 1).min(4)
                                } else {
                                    0
                                };
                                let ms = SystemTime::now()
                                    .duration_since(UNIX_EPOCH)
                                    .unwrap_or_default()
                                    .as_millis() as i64;
                                if tx.try_send((t.clone(), ms, result)).is_err() {
                                    eprintln!("Monitoring warning: sample dropped")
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
                    tasks.push(task);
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
                    if dirty && published.elapsed() >= Duration::from_secs(1) {
                        if let Err(e) = db.publish(&json!(view.live)) {
                            eprintln!("Monitoring preview warning: {e}")
                        }
                        published = Instant::now();
                        dirty = false;
                    }
                }
                for task in tasks {
                    task.thread().unpark()
                }
                while let Ok((t, time, result)) = rx.try_recv() {
                    view.write(&db, &t, time, result)?
                }
                db.seal()
            })();
            stop.store(true, Ordering::Release);
            if let Err(e) = result {
                eprintln!("Monitoring warning: {e}")
            }
        })
        .map_err(|e| eprintln!("Monitoring warning: {e}"))
        .ok()?;
    Some(Session {
        cancel,
        worker: Some(worker),
    })
}
#[derive(Default)]
struct View {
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
        result: Result<Vec<Reading>>,
    ) -> std::result::Result<(), String> {
        let state = result.as_ref().err().copied().unwrap_or("Connected");
        let mut batches = BTreeMap::<String, Vec<Value>>::new();
        if self.states.get(&t.id).map(String::as_str) != Some(state) {
            if result.is_err() {
                eprintln!("Monitoring warning for {}: {state}", t.id)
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
            if !matches!(
                row.table.as_str(),
                "prometheus" | "linux_cpu" | "linux_disk" | "linux_memory" | "linux_network"
            ) || row.values.len() != cols.len()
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
                if self.ids.len() >= 4096 {
                    eprintln!("Monitoring warning: series limit reached");
                    break;
                }
                let id = self.ids.len().to_string();
                let metrics: Vec<_> = cols
                    .iter()
                    .map(|name| {
                        let (metric, kind, unit) = match row.table.as_str() {
                            "prometheus" => {
                                (row.metric.as_str(), row.kind.as_str(), row.unit.as_str())
                            }
                            "linux_memory" => (*name, "gauge", "B"),
                            "linux_cpu" => (*name, "counter", "ticks"),
                            _ => (
                                *name,
                                "counter",
                                if name.ends_with("bytes") {
                                    "B"
                                } else if name.ends_with("_ms") {
                                    "ms"
                                } else {
                                    ""
                                },
                            ),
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
        let file = json!({"read":{"address":t.address,"token":"example","key":"unrelated"}});
        let lookup = |target: &Target| resolve(Path::new("."), Some(&file), target);
        let (c, _) = lookup(&t).unwrap();
        assert!(c.key.is_none());
        assert_eq!(c.token.as_deref(), Some("example"));
        t.via = "remote".into();
        assert!(lookup(&t).is_err());
        t.via.clear();
        t.address.push_str("/other");
        assert!(lookup(&t).is_err());
    }

    #[test]
    fn availability_changes_and_metric_definitions_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("test");
        std::fs::create_dir(&dir).unwrap();
        let db = Store::create(&dir, 0).unwrap();
        let t:Target=serde_json::from_value(json!({"id":"app","source":"prometheus","preset":"all","address":"https://app.example/metrics"})).unwrap();
        let mut view = View::default();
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
        view.write(&db, &t, 6000, Err("timeout")).unwrap();
        view.write(&db, &t, 11000, Err("timeout")).unwrap();
        view.write(&db, &t, 16000, rows()).unwrap();
        db.publish(&json!(view.live)).unwrap();
        let snap = || bt_results::monitoring::snapshot(tmp.path(), "test").unwrap();
        let live = snap();
        assert_eq!(live["data"]["events"].as_array().unwrap().len(), 3);
        assert_eq!(live["data"]["catalog"].as_array().unwrap().len(), 1);
        db.seal().unwrap();
        assert_eq!(snap(), live);
    }
}

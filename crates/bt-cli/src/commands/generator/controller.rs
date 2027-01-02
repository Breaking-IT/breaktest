//! One coordinator owns the run, including the barrier for all participating
//! workers. Commands and results are scoped to a reservation, not the socket.
use super::*;
use futures_util::{StreamExt, future::BoxFuture, stream::FuturesUnordered};
use std::{cell::RefCell, collections::VecDeque, path::Path};
const MAX_PENDING: usize = 64;

type Writes = FuturesUnordered<BoxFuture<'static, (String, usize, Value, bool)>>;

// Keep the reservation outside the blocking task so a panic or cancellation
// still settles the correct lane and cannot unwind the controller.
async fn ingest_reply(
    id: String,
    lane: usize,
    request: Value,
    task: tokio::task::JoinHandle<std::result::Result<Value, String>>,
) -> (String, usize, Value, bool) {
    let mut ack = json!({"type":"ack","id":request});
    let result = task.await;
    let failed = result.is_err();
    match result {
        Ok(Ok(reply)) => ack["reply"] = reply,
        Ok(Err(message)) => ack["error"] = json!(message),
        // A 5xx would cause the writer to keep retrying the panicked task.
        Err(_) => ack["error"] = json!("422 Controller ingest task failed"),
    }
    (id, lane, ack, failed)
}
struct WriteLane {
    token: String,
    writing: Option<Value>,
    last_ack: Option<Value>,
}
// These are sampled at the worker, so the recorded peak is a lower bound.
fn record_delivery(info: &mut Value, delivery: &Value) {
    let Some(bytes) = delivery["queuedBytes"].as_u64() else {
        return;
    };
    let peak = info["delivery"]["peakQueuedBytes"].as_u64().unwrap_or(0);
    info["delivery"] = delivery.clone();
    info["delivery"]["peakQueuedBytes"] = json!(peak.max(bytes));
}

struct Source {
    claim: String,
    lanes: Vec<WriteLane>,
    stats: Option<Vec<bt_engine::SeriesSnapshot>>,
    steps: HashMap<String, usize>,
    waiting: Option<String>,
    released: Option<String>,
    first_release: Option<f64>,
    first_sample: Option<f64>,
    scatter_pending: bool,
    lost: Option<Instant>,
    finished: bool,
    removed: bool,
    failure: Option<String>,
    info: Value,
}
struct Run {
    db: bt_results::Run,
    monitoring: Option<crate::commands::monitoring::Session>,
    selected_series: Option<bt_results::Series>,
    scatter: Option<std::sync::mpsc::Sender<Option<bt_results::Series>>>,
    endpoint: Arc<dyn bt_writer_db::LocalEndpoint>,
    workers: HashMap<String, Source>,
    stages: Vec<String>,
    current: usize,
    started: Instant,
    chart_start: Option<Instant>,
    /// When the load began, after setup, on the clock that stands still during a pause.
    load_start: Option<Instant>,
    load_end: Option<Instant>,
    pause: bt_engine::Pause,
    stopped: bool,
    failed: bool,
    original: Value,
    metadata: Value,
}
pub(super) fn emit(v: Value) {
    println!("{v}")
}
fn report(e: impl std::fmt::Display) {
    emit(json!({"type":"error","message":e.to_string()}))
}
async fn bridge(mut rx: mpsc::Receiver<Packet>, bus: Bus) {
    while let Some(packet) = rx.recv().await {
        if bus.send(Event::Message(0, packet)).await.is_err() {
            break;
        }
    }
}

fn local(bus: Bus) {
    let (b, rx) = mpsc::channel(32);
    let (to_worker, commands) = mpsc::channel(8);
    let (to_controller, responses) = mpsc::channel(8);
    let b2 = b.clone();
    tokio::spawn(async move {
        let info = agent::describe(LOCAL, "Local");
        let _ = agent::supervise(info, b2, rx).await;
    });
    tokio::spawn(async move {
        if bus
            .send(Event::Online(
                0,
                to_worker,
                "local".into(),
                Addresses::default(),
            ))
            .await
            .is_err()
        {
            return;
        }
        let _ = b
            .send(Event::Online(
                0,
                to_controller,
                String::new(),
                Addresses::default(),
            ))
            .await;
        // A full command queue must never prevent draining worker output.
        tokio::select! {
            _ = bridge(commands, b.clone()) => {},
            _ = bridge(responses, bus) => {},
        }
        let _ = b.send(Event::Exit).await;
    });
}
#[derive(Default)]
struct Registry {
    traffic: HashMap<u64, (Arc<transport::Traffic>, Instant)>,
    // Key by socket, not generator. Reattachment replays the current
    // reservation and outstanding writes on a fresh socket.
    pending: RefCell<HashMap<u64, VecDeque<Packet>>>,
    links: HashMap<u64, (Link, String, Option<std::net::IpAddr>)>,
    sockets: HashMap<String, u64>,
    info: HashMap<String, Value>,
    tasks: HashMap<String, tokio::task::JoinHandle<()>>,
    listeners: HashMap<String, std::net::SocketAddr>,
}
impl Registry {
    fn send(&self, id: &str, p: Packet) -> Result<()> {
        let socket = *self.sockets.get(id).ok_or("offline")?;
        let tx = &self.links.get(&socket).ok_or("offline")?.0;
        let mut pending = self.pending.borrow_mut();
        let packet = if pending.contains_key(&socket) {
            p
        } else {
            match tx.try_send(p) {
                Ok(()) => return Ok(()),
                Err(mpsc::error::TrySendError::Closed(_)) => return Err("offline".into()),
                Err(mpsc::error::TrySendError::Full(p)) => p,
            }
        };
        // Scatter subscriptions already retry just the latest selection.
        if packet.kind() == "scatter" {
            return Err("busy".into());
        }
        pending.entry(socket).or_default().push_back(packet);
        Ok(())
    }

    // Never await a congested link in the coordinator. It also has to drain
    // incoming messages and service other generators. Retry on every event
    // and timer tick, even after finalization (release can still be queued).
    fn flush(&mut self) -> Vec<u64> {
        let mut failed = Vec::new();
        self.pending.get_mut().retain(|&socket, queue| {
            let tx = &self.links[&socket].0;
            while let Some(packet) = queue.pop_front() {
                match tx.try_send(packet) {
                    Ok(()) => continue,
                    Err(mpsc::error::TrySendError::Full(packet)) => {
                        queue.push_front(packet);
                        // A peer normally has at most four outstanding writes
                        // and one barrier. Bound memory on a stalled socket
                        // and use the normal disconnect/replay protocol.
                        if queue.len() < MAX_PENDING {
                            return true;
                        }
                    }
                    Err(mpsc::error::TrySendError::Closed(_)) => {}
                }
                failed.push(socket);
                break;
            }
            false
        });
        failed
    }

    fn status(&self) {
        emit(json!({"type":"generators","items":self.info,"listeners":self.listeners}))
    }
    fn offline(&mut self, n: u64) -> Option<String> {
        self.pending.get_mut().remove(&n);
        self.links.remove(&n);
        self.traffic.remove(&n);
        let id = self.sockets.iter().find(|(_, s)| **s == n)?.0.clone();
        self.sockets.remove(&id);
        self.info.remove(&id);
        self.status();
        Some(id)
    }
    fn hello(&mut self, n: u64, v: Value) -> Result<String> {
        let id = v["id"].as_str().ok_or("No generator ID")?.to_owned();
        if !(valid_id(&id) || id.parse::<std::net::Ipv6Addr>().is_ok())
            || (id == LOCAL) != (n == 0)
            || v["protocol"] != 1
            || v["archive"] != bt_plan::archive::FORMAT
        {
            return Err("Incompatible generator identity, protocol or package version".into());
        }
        if self.sockets.get(&id).is_some_and(|s| *s != n) {
            return Err(format!("Duplicate generator ID: {id}").into());
        }
        if self.sockets.iter().any(|(i, s)| *s == n && i != &id) {
            return Err("Generator changed identity".into());
        }
        let mut info = json!({});
        for field in [
            "id",
            "version",
            "capabilities",
            "interfaces",
            "protocol",
            "writerLanes",
            "archive",
            "location",
            "cpu",
            "memory",
            "os",
            "browser",
            "busy",
            "listenAddress",
        ] {
            info[field] = v[field].clone()
        }
        info["connection"] = json!(self.links[&n].1);
        let ip = self.links[&n].2.or_else(|| v["ip"].as_str()?.parse().ok());
        if let Some(ip) = ip {
            info["ip"] = json!(ip.to_canonical());
        }
        self.sockets.insert(id.clone(), n);
        self.info.insert(id.clone(), info);
        self.status();
        Ok(id)
    }
}
impl Run {
    fn start(v: Value, reg: &Registry) -> Result<Self> {
        let phase = |step: &str| emit(json!({"type":"startup","step":step}));
        let plan = plan::build(&v, &reg.info, phase)?;
        let test = v["test"].as_str().ok_or("Missing test")?;
        let root = v["resultsDir"]
            .as_str()
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| bt_results::directory(Path::new(v["path"].as_str().unwrap())));
        let name = v["name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(test);
        let mut config = bt_writer_db::Config {
            url: String::new(),
            local: None,
            run_id: String::new(),
            token: String::new(),
            node_name: String::new(),
            location: String::new(),
            error_details: true,
            response_bodies: false,
            queue_bytes: 0,
        };
        let (mut db, tokens) = bt_results::Run::start_sources(
            root,
            test,
            name,
            v["description"].as_str().unwrap_or_default(),
            &mut config,
            Some(plan.scenario),
            plan.assignments
                .iter()
                .map(|a| writer_lanes(&reg.info[&a.target.id]))
                .sum(),
        )?;
        db.set_folder(plan.folder.as_deref())?;
        phase("transfer");
        let generator_count = plan.assignments.len();
        let mut workers = HashMap::new();
        let mut tokens = tokens.into_iter();
        for a in plan.assignments {
            let id = a.target.id;
            let mut info = reg.info[&id].clone();
            info.as_object_mut().unwrap().remove("connection");
            info.as_object_mut().unwrap().remove("listenAddress");
            // Keep the selected sources in results, without publishing the full interface list.
            info.as_object_mut().unwrap().remove("interfaces");
            if !a.target.source_ips.is_empty() {
                info["sourceIps"] = json!(a.target.source_ips);
            }
            if !a.target.location.is_empty() {
                info["location"] = json!(a.target.location)
            }
            info["weight"] = json!(a.target.weight);
            info["reconnects"] = json!(0);
            let claim = secret();
            let mut p = a.packet;
            let count = writer_lanes(&info);
            p.meta["writerLanes"] = json!(count);
            p.meta["claim"] = json!(claim);
            p.meta["run"] = json!(db.id());
            let lost = reg.send(&id, p).err().map(|_| Instant::now());
            workers.insert(
                id,
                Source {
                    lanes: tokens
                        .by_ref()
                        .take(count)
                        .map(|token| WriteLane {
                            token,
                            writing: None,
                            last_ack: None,
                        })
                        .collect(),
                    claim,
                    stats: None,
                    steps: a.steps,
                    waiting: None,
                    released: None,
                    first_release: None,
                    first_sample: None,
                    scatter_pending: false,
                    lost,
                    finished: false,
                    removed: false,
                    failure: None,
                    info,
                },
            );
        }
        emit(json!({"type":"running","run":db.id(),"workers":workers.keys().collect::<Vec<_>>()}));
        let monitoring = crate::commands::monitoring::start(
            Path::new(v["path"].as_str().unwrap()),
            test,
            // Only the controller reads this file. Workers never receive the path.
            v["monitoringSecretsFile"].as_str().map(Path::new),
            &db,
            Some(emit),
        );
        Ok(Self {
            monitoring,
            db,
            scatter: None,
            selected_series: None,
            workers,
            endpoint: config.local.unwrap(),
            stages: plan.stages,
            current: 0,
            started: Instant::now(),
            chart_start: None,
            load_start: None,
            load_end: None,
            pause: Default::default(),
            stopped: false,
            failed: false,
            metadata: {
                let mut m = crate::commands::banner::metadata(
                    Path::new(v["path"].as_str().unwrap()),
                    generator_count,
                );
                m["httpVersion"] = json!(
                    plan.http
                        .version
                        .unwrap_or(bt_plan::model::HttpVersion::Auto)
                );
                m["keepAlive"] = json!(plan.http.keep_alive.unwrap_or(true));
                m["verifyTls"] = json!(plan.verify_tls);
                m["connectionsPerHost"] = json!(plan.http.max_connections_per_host.unwrap_or(6));
                m
            },
            original: plan.original,
        })
    }
    fn send(&self, reg: &Registry, id: &str, mut v: Value) {
        v["run"] = json!(self.db.id());
        v["claim"] = json!(self.workers[id].claim);
        let _ = reg.send(id, v.into());
    }
    fn control(&mut self, reg: &Registry, action: &str) {
        if self.stopped {
            return;
        }
        self.pause.set(action == "pause");
        if action == "stop" {
            self.load_end.get_or_insert(self.pause.schedule_now());
            self.stopped = true;
            for source in self.workers.values_mut() {
                if source
                    .waiting
                    .as_ref()
                    .is_some_and(|key| !key.starts_with("teardown:"))
                {
                    source.waiting = None;
                }
            }
        }
        let command = secret();
        for (id, s) in &self.workers {
            if !s.finished {
                self.send(reg, id, json!({"type":action,"id":command}))
            }
        }
        emit(json!({"type":"state","action":action}));
    }
    fn reconnect(&mut self, reg: &Registry, id: &str) {
        if let Some(s) = self.workers.get_mut(id)
            && !s.finished
            && s.lost.is_some()
        {
            self.send(reg, id, json!({"type":"reattach"}));
            self.send(
                reg,
                id,
                json!({"type":if self.stopped{"stop"}else if self.pause.is_paused(){"pause"}else{"resume"}}),
            );
        }
    }
    fn ingest(
        endpoint: &dyn bt_writer_db::LocalEndpoint,
        run: &str,
        token: &str,
        p: &Packet,
    ) -> std::result::Result<Value, String> {
        let path = p.meta["path"].as_str().ok_or("Missing producer route")?;
        let suffix = path
            .strip_prefix(&format!("/runs/{run}"))
            .ok_or("Wrong run")?;
        if !matches!(
            suffix,
            "/hello" | "/watermark" | "/ingest/batch" | "/checkpoint-replay" | "/finish"
        ) {
            return Err("Invalid producer route".into());
        }
        let mut headers: HashMap<String, String> =
            serde_json::from_value(p.meta["headers"].clone()).map_err(|e| e.to_string())?;
        headers.retain(|k, _| {
            matches!(
                k.as_str(),
                "content-type"
                    | "content-encoding"
                    | "x-checkpoint-replay"
                    | "x-incarnation"
                    | "x-sequence"
                    | "x-watermark-us"
            )
        });
        headers.insert("authorization".into(), format!("Bearer {token}"));
        headers.insert("x-run-id".into(), run.to_owned());
        endpoint.post(path, &headers, &p.data)
    }
    fn message(&mut self, reg: &Registry, id: &str, p: Packet, writes: &mut Writes) {
        if p.meta["run"] != self.db.id() {
            return;
        }
        let Some(s) = self.workers.get_mut(id).filter(|s| !s.finished) else {
            return;
        };
        if s.lost.is_some() && p.kind() != "attached" {
            return;
        }
        if p.kind() == "attached" {
            s.lost = None;
            s.info["reconnects"] = json!(s.info["reconnects"].as_u64().unwrap_or(0) + 1);
            s.scatter_pending = self.selected_series.is_some();
            emit(json!({"type":"recovered","generator":id}));
            return;
        }
        match p.kind() {
            "sourceIps" => {
                s.info["sourceIps"] = p.meta["accepted"].clone();
                emit(json!({"type":"sourceIps","generator":id,"run":self.db.id(),
                    "accepted":p.meta["accepted"],"rejected":p.meta["rejected"],"strict":p.meta["strict"]}));
            }
            "rawPoints" => {
                if self.selected_series.is_some()
                    && let Ok(rows) = serde_json::from_slice::<Value>(&p.data)
                    && selected_rows(&rows, &self.selected_series)
                {
                    emit(json!({"type":"rawPoints","run":self.db.id(),"rows":rows}));
                }
            }
            "waiting" => {
                let key = p.meta["step"].as_str().unwrap_or_default().to_owned();
                if self.stopped && !key.starts_with("teardown:") {
                    return;
                }
                if !s.steps.contains_key(&key) {
                    self.failed = true;
                    self.control(reg, "stop");
                    return;
                }
                if s.first_release.is_none() && s.waiting.is_none() {
                    emit(json!({"type":"ready","generator":id}));
                }
                if s.released.as_ref() == Some(&key) {
                    // The release was lost with the connection. The load went on meanwhile.
                    let load_elapsed = self.load_elapsed();
                    self.send(
                        reg,
                        id,
                        json!({"type":"start","step":key,"loadElapsed":load_elapsed}),
                    );
                } else {
                    s.waiting = Some(key);
                }
            }
            "db" => {
                let lane_id = p.meta["lane"].as_u64().unwrap_or(0) as usize;
                let Some(lane) = s.lanes.get_mut(lane_id) else {
                    self.send(
                        reg,
                        id,
                        json!({"type":"ack","id":p.meta["id"],"error":"Invalid writer lane"}),
                    );
                    return;
                };
                // Each lane issues one request at a time. If the socket
                // closed after commit but before the reply, replay that reply.
                if let Some(ack) = &lane.last_ack
                    && ack["id"] == p.meta["id"]
                {
                    let ack = ack.clone();
                    self.send(reg, id, ack);
                    return;
                }
                // Keep one write in flight per lane, including across reconnects.
                // Database decoding and ingestion must not block other sources or controls.
                if let Some(active) = &mut lane.writing {
                    // Older workers can issue a fresh pipe ID on timeout.
                    // Identical producer route and sequence still denote the
                    // same outstanding operation; answer its latest attempt.
                    if active["path"] == p.meta["path"] && active["headers"] == p.meta["headers"] {
                        active["id"] = p.meta["id"].clone();
                    } else {
                        self.send(
                            reg,
                            id,
                            json!({"type":"ack","id":p.meta["id"],"error":"429 Writer lane busy"}),
                        );
                    }
                    return;
                }
                lane.writing = Some(p.meta.clone());
                let endpoint = self.endpoint.clone();
                let run = self.db.id().to_owned();
                let token = lane.token.clone();
                let request = p.meta["id"].clone();
                let task = tokio::task::spawn_blocking(move || {
                    Self::ingest(endpoint.as_ref(), &run, &token, &p)
                });
                writes.push(Box::pin(ingest_reply(
                    id.to_owned(),
                    lane_id,
                    request,
                    task,
                )));
            }
            "statistics" => {
                s.stats = serde_json::from_slice(&p.data).ok();
            }
            "tick" | "counters" | "delivery" => {
                record_delivery(&mut s.info, &p.meta["delivery"]);
                for key in [
                    "requests",
                    "errors",
                    "users",
                    "peak",
                    "scriptErrors",
                    "droppedArrivals",
                    "thresholdDroppedArrivals",
                    "interrupted",
                ] {
                    if let Some(value) = p.meta[key].as_u64() {
                        s.info[key] = json!(value)
                    }
                }
                let mut event = json!({"type":"progress","item":s.info});
                // Anchor each worker's monotonic clock at its first barrier.
                // Packet delivery latency and machine clock skew must not move samples.
                if p.kind() == "tick"
                    && let Some(released) = s.first_release
                    && let Some(seconds) = p.meta["seconds"].as_f64()
                {
                    // Older peers sent only the counters in the tick header.
                    let mut tick = serde_json::from_slice::<Value>(&p.data).unwrap_or_else(|_| {
                        json!({"type":"tick","users":s.info["users"],"requests":s.info["requests"],"errors":s.info["errors"],"rows":[]})
                    });
                    if !tick["rows"].is_array() {
                        return;
                    }
                    let origin = *s.first_sample.get_or_insert(seconds);
                    tick["seconds"] = json!(released + (seconds - origin).max(0.));
                    event["tick"] = tick;
                }
                emit(event);
            }
            "controlled" => {
                emit(json!({"type":"controlled","generator":id,"action":p.meta["action"]}))
            }
            "done" | "rejected" => {
                s.finished = true;
                let failed = p.meta["success"] != true;
                if failed {
                    s.removed = true;
                    self.failed = true;
                    s.failure = Some(
                        p.meta["error"]
                            .as_str()
                            .unwrap_or("worker failed, see its console")
                            .to_owned(),
                    );
                    // Studio shows the latest error. Include all affected generators.
                    let mut failures = std::collections::BTreeMap::<_, Vec<_>>::new();
                    for (name, worker) in &self.workers {
                        if let Some(reason) = &worker.failure {
                            failures.entry(reason).or_default().push(name.as_str());
                        }
                    }
                    report(
                        failures
                            .into_iter()
                            .map(|(reason, mut names)| {
                                names.sort_unstable();
                                format!("{}: {reason}", names.join(", "))
                            })
                            .collect::<Vec<_>>()
                            .join("\n"),
                    );
                }
                let worker = &mut self.workers.get_mut(id).unwrap().info;
                worker["settled"] = json!(true);
                worker["lost"] = json!(failed);
                emit(json!({"type":"progress","item":worker}));
                self.send(reg, id, json!({"type":"release"}));
                if failed {
                    self.control(reg, "stop")
                }
            }
            _ => {}
        }
    }
    fn advance(&mut self, reg: &Registry) {
        for (id, s) in &mut self.workers {
            // Stop still runs teardown and flushes every writer lane. Only a
            // disconnected worker is subject to the reconnect deadline.
            if !s.finished && s.lost.is_some_and(|t| t.elapsed() >= GRACE) {
                s.finished = true;
                s.removed = true;
                emit(json!({"type":"degraded","generator":id}));
            }
        }
        // Retry a full control queue with only the latest selection, including
        // unsubscribe. Disconnected workers resubscribe after reattachment.
        for (id, s) in &mut self.workers {
            if s.scatter_pending && s.info["capabilities"]["liveScatter"] == false {
                s.scatter_pending = false;
            }
            if s.scatter_pending && !s.finished && s.lost.is_none() {
                let command = json!({"type":"scatter","run":self.db.id(),"claim":s.claim,"series":self.selected_series});
                s.scatter_pending = reg.send(id, command.into()).is_err();
            }
        }
        // A barrier already released can lose every participant before that step
        // finishes. Do not release the next step on the strength of other waiters.
        if !self.stopped
            && self.current > 0
            && self.current < self.stages.len()
            && self
                .workers
                .values()
                .filter(|s| s.steps.values().any(|i| *i == self.current - 1))
                .all(|s| s.removed)
        {
            self.failed = true;
            report(format!(
                "Sequence incomplete: lost all participants for {}",
                self.stages[self.current - 1]
            ));
            self.control(reg, "stop");
        }
        if !self.failed
            && self.workers.values().all(|s| s.finished)
            && self.current < self.stages.len()
            && !self.stopped
        {
            self.failed = true;
            report(format!(
                "Sequence incomplete at {}",
                self.stages[self.current]
            ));
        }
        if self.pause.is_paused()
            || self
                .workers
                .values()
                .any(|s| !s.finished && (s.waiting.is_none() || s.lost.is_some()))
        {
            return;
        }
        while let Some(stage) = self.stages.get(self.current) {
            if self.stopped && !stage.starts_with("teardown:") {
                self.current += 1;
                continue;
            }
            let active: Vec<_> = self
                .workers
                .iter()
                .filter(|(_, s)| {
                    !s.finished
                        && s.waiting
                            .as_ref()
                            .is_some_and(|step| s.steps.get(step) == Some(&self.current))
                })
                .map(|(id, _)| id.clone())
                .collect();
            if active.is_empty() {
                if !self.stopped {
                    self.failed = true;
                    report(format!("Sequence incomplete: no participants for {stage}"));
                    self.control(reg, "stop");
                }
                self.current += 1;
                continue;
            }
            let elapsed = self
                .chart_start
                .get_or_insert_with(Instant::now)
                .elapsed()
                .as_secs_f64();
            // A generator whose first flow starts later still leaves out the same warm-up.
            let now = self.pause.schedule_now();
            if stage.starts_with("flows") {
                self.load_start.get_or_insert(now);
            } else if stage.starts_with("teardown:") {
                // All teardown steps see the same load duration, including after a stop.
                self.load_end.get_or_insert(now);
            }
            let load_elapsed = self.load_elapsed();
            emit(json!({"type":"stage","stage":stage,"generators":active}));
            for id in active {
                let s = self.workers.get_mut(&id).unwrap();
                let step = s.waiting.take().unwrap();
                s.released = Some(step.clone());
                s.first_release.get_or_insert(elapsed);
                self.send(
                    reg,
                    &id,
                    json!({"type":"start","step":step,"loadElapsed":load_elapsed}),
                );
            }
            self.current += 1;
            break;
        }
    }
    /// Seconds of load so far, without pauses. It stops counting when teardown begins.
    fn load_elapsed(&self) -> f64 {
        self.load_start.map_or(0., |start| {
            self.load_end
                .unwrap_or_else(|| self.pause.schedule_now())
                .duration_since(start)
                .as_secs_f64()
        })
    }
    fn finish(self) -> Result<Value> {
        let limits = self
            .monitoring
            .map_or_else(Vec::new, crate::commands::monitoring::Session::finish);
        let id = self.db.id().to_string();
        let root = self.db.root().to_owned();
        let mut cpu = 0.;
        let mut memory = 0.;
        let mut by_location = json!({});
        let mut generators = Vec::new();
        let mut snapshots = Vec::new();
        let mut missing = false;
        let test: bt_plan::model::LoadTest = serde_json::from_value(self.original.clone())?;
        for (id, mut s) in self.workers {
            if let Some(rows) = s.stats {
                snapshots.extend(rows)
            } else {
                missing = true;
            }
            s.info["lost"] = json!(s.removed);
            if let Some(reason) = s.failure {
                s.info["failure"] = json!(reason);
            }
            let c = s.info["cpu"].as_f64().unwrap_or_default();
            let m = s.info["memory"].as_f64().unwrap_or_default() / 1073741824.;
            cpu += c;
            memory += m;
            by_location[id] = json!({"count":1,"total_cpu":c,"total_memory_gb":m});
            generators.push(s.info)
        }
        let hardware = json!({"totals":{"count":generators.len(),"total_cpu":cpu,"total_memory_gb":memory},"by_location":by_location,"has_location_data":true});
        generators.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
        let degraded = generators.iter().any(|v| v["lost"] == true);
        let sum = |key: &str| {
            generators
                .iter()
                .filter_map(|s| s[key].as_u64())
                .fold(0u64, u64::saturating_add)
        };
        // Generators that never got past the warm-up have no measured part to add.
        let warmup = test.threshold_warmup.filter(|w| !w.0.is_zero());
        let judged_drops = match warmup {
            None => Some(sum("droppedArrivals")),
            Some(_) => generators
                .iter()
                .filter_map(|s| s["thresholdDroppedArrivals"].as_u64())
                .reduce(u64::saturating_add),
        };
        let seconds = self.started.elapsed().as_secs_f64();
        let mut outcome = bt_results::Outcome {
            fields: vec![
                ("runMetadata", self.metadata),
                ("generators", json!(generators)),
                ("degraded", json!(degraded)),
                ("generatorHardware", hardware),
                ("seconds", json!(seconds)),
                (
                    "metricsPrecision",
                    self.original["metricsPrecision"].clone(),
                ),
                ("scriptErrors", json!(sum("scriptErrors"))),
                ("interrupted", json!(sum("interrupted"))),
                ("droppedArrivals", json!(sum("droppedArrivals"))),
            ],
            failed: self.failed || sum("scriptErrors") > 0,
            thresholds_failed: false,
            delivered: Ok(()),
        };
        if !test.thresholds.is_empty() {
            match bt_engine::distributed_thresholds(
                snapshots,
                test.metrics_precision,
                &test.thresholds,
                judged_drops,
                degraded || self.failed || missing,
            ) {
                Ok(t) => {
                    outcome.thresholds_failed = t.results.iter().any(|r| !r.passed);
                    outcome.fields.push(("thresholds", json!(t.results)));
                    outcome
                        .fields
                        .push(("thresholdBaseline", json!(t.baseline)));
                    if let Some(warmup) = warmup {
                        outcome
                            .fields
                            .push(("thresholdWarmupSeconds", json!(warmup.0.as_secs_f64())));
                        outcome
                            .fields
                            .push(("thresholdDroppedArrivals", json!(judged_drops)));
                    }
                }
                Err(e) => {
                    outcome.failed = true;
                    report(e)
                }
            }
        }
        if !limits.is_empty() {
            outcome.thresholds_failed |= limits.iter().any(|r| r["passed"] == false);
            outcome.fields.push(("serverLimits", json!(limits)));
        }
        drop(self.scatter);
        drop(self.endpoint);
        self.db.finish(&Ok(outcome), self.stopped)?;
        let summary = bt_results::list(&root)?
            .into_iter()
            .find(|r| r.id() == id)
            .map(|r| r.into_json());
        Ok(json!({"type":"finished","run":id,"summary":summary}))
    }
}
/// A generator that becomes available during a run may connect: it takes part in the next one.
/// A label already in use could be a worker's, whose connection must stay as it is.
fn adds_endpoint(v: &Value, reg: &Registry) -> bool {
    v["type"] == "connect"
        && v["label"].as_str().is_some_and(|label| {
            !reg.tasks.contains_key(label) && !reg.links.values().any(|(_, used, _)| used == label)
        })
}

async fn input(v: Value, reg: &mut Registry, run: &mut Option<Run>, bus: &Bus) -> Result<()> {
    match v["type"].as_str().unwrap_or_default() {
        "token" => emit(json!({"type":"token","value":secret()})),
        "status" => {
            reg.status();
            emit(
                json!({"type":"state","action":match run{None=>"idle",Some(r) if r.pause.is_paused()=>"pause",Some(r) if r.stopped=>"stop",_=>"resume"}}),
            )
        }
        "refreshInterfaces" => {
            let id = v["id"].as_str().ok_or("Missing generator ID")?;
            reg.send(id, json!({"type":"refreshInterfaces"}).into())?;
        }
        "inspect" => emit(plan::inspect(&v)?),
        "scatter" => {
            let Some(r) = run.as_mut().filter(|r| v["run"] == r.db.id()) else {
                return Ok(());
            };
            let series = serde_json::from_value::<Option<bt_results::Series>>(v["series"].clone())?;
            r.selected_series = series.clone();
            for worker in r.workers.values_mut() {
                worker.scatter_pending = true;
            }
            // Keep the database snapshot for backfill and older generators.
            let sender = r.scatter.get_or_insert_with(|| {
                let id = r.db.id().to_owned();
                r.db.live_scatter(move |series, result| match result {
                    Ok(points) => {
                        emit(json!({"type":"scatter","run":id,"series":series,"points":points}))
                    }
                    Err(message) => {
                        emit(json!({"type":"scatter","run":id,"series":series,"message":message}))
                    }
                })
            });
            sender.send(series).map_err(|_| "Scatter reader stopped")?;
        }
        action @ ("pause" | "resume" | "stop") => {
            // Reserve room for acknowledgments, stage releases and Stop.
            // A local participant has no socket it could reconnect through.
            if action != "stop"
                && reg
                    .pending
                    .borrow()
                    .values()
                    .any(|q| q.len() >= MAX_PENDING / 2)
            {
                return Err("Generator control queue is busy. Retry when it drains.".into());
            }
            run.as_mut().ok_or("No active test")?.control(reg, action)
        }
        _ if run.is_some() && !adds_endpoint(&v, reg) => {
            return Err("A distributed test is already running".into());
        }
        "preview" => {
            let plan = plan::build(&v, &reg.info, |_| {})?;
            emit(json!({"type":"preview","path":v["path"],"test":v["test"],"rows":plan.preview}));
        }
        "start" => *run = Some(Run::start(v, reg)?),
        action @ ("listen" | "connect" | "remove") => {
            let label = v["label"].as_str().ok_or("Missing label")?.to_owned();
            if label == LOCAL || label.is_empty() {
                return Err("Reserved connection label".into());
            }
            if let Some(t) = reg.tasks.remove(&label) {
                t.abort();
                let _ = t.await;
            }
            if reg.listeners.remove(&label).is_some() {
                reg.status();
            }
            let links = reg
                .links
                .iter()
                .filter(|(_, (_, l, _))| l == &label)
                .map(|(i, _)| *i)
                .collect::<Vec<_>>();
            for n in links {
                reg.offline(n);
            }
            if action != "remove" {
                let mut config: Network = serde_json::from_value(v.clone())?;
                let task = if action == "listen" {
                    if config.token.trim().is_empty() {
                        return Err("Controller token required".into());
                    }
                    if config.url.trim().is_empty() {
                        config.url = default_listen(CONTROLLER_PORT);
                    }
                    let (task, bound) =
                        transport::listen(config, bus.clone(), label.clone(), CONTROLLER_PORT)
                            .await?;
                    reg.listeners.insert(label.clone(), bound);
                    reg.status();
                    task
                } else {
                    if config.proxy.is_empty()
                        && let Ok(url) = url::Url::parse(&config.url)
                        && reg.listeners.values().any(|addr| {
                            url.port_or_known_default() == Some(addr.port())
                                && match url.host() {
                                    Some(url::Host::Domain("localhost")) => {
                                        addr.ip().is_loopback() || addr.ip().is_unspecified()
                                    }
                                    Some(url::Host::Ipv4(ip)) => {
                                        addr.ip() == ip
                                            || (addr.ip().is_unspecified() && ip.is_loopback())
                                    }
                                    Some(url::Host::Ipv6(ip)) => {
                                        addr.ip() == ip
                                            || (addr.ip().is_unspecified() && ip.is_loopback())
                                    }
                                    _ => false,
                                }
                        })
                    {
                        emit(
                            json!({"type":"connectionError","command":"connect","label":label,"message":"This address belongs to the controller. Enter the generator’s listening address instead."}),
                        );
                        return Ok(());
                    }
                    transport::connect(config, bus.clone(), label.clone())
                };
                reg.tasks.insert(label.clone(), task);
            }
            let address = reg.listeners.get(&label);
            let hostname = address
                .filter(|addr| addr.ip().is_unspecified())
                .and_then(|_| sysinfo::System::host_name().ok());
            // Correlate the active listener with Studio's submitted settings.
            // Never echo the bearer credential in the event.
            emit(json!({
                "type":"configured", "label":label, "listenAddress":address,
                "hostname":hostname, "revision":v["revision"].as_u64()
            }));
        }
        _ => return Err("Unknown controller command".into()),
    }
    Ok(())
}

fn disconnected(reg: &mut Registry, run: &mut Option<Run>, n: u64) {
    if let Some(id) = reg.offline(n)
        && let Some(s) = run.as_mut().and_then(|r| r.workers.get_mut(&id))
        && !s.finished
    {
        s.lost.get_or_insert_with(Instant::now);
        emit(json!({"type":"reconnecting","generator":id}));
    }
}

pub(super) async fn serve(bus: Bus, mut rx: mpsc::Receiver<Event>) -> Result<()> {
    spawn_stdin(bus.clone());
    local(bus.clone());
    let mut reg = Registry::default();
    let mut run: Option<Run> = None;
    let mut writes = Writes::new();
    let mut exiting = false;
    let mut finalizer: Option<tokio::task::JoinHandle<Result<Value>>> = None;
    let mut timer = tokio::time::interval(Duration::from_millis(200));
    loop {
        let event = tokio::select! {
            _ = timer.tick() => {
                // Sample even when idle so the first rate of a new run does
                // not include minutes of waiting for a test.
                for (id,n) in &reg.sockets {
                    if let Some((traffic,at))=reg.traffic.get_mut(n)
                        && at.elapsed()>=Duration::from_secs(1) {
                        let (rx,tx)=traffic.sample(at.elapsed().as_secs_f64());
                        *at=Instant::now();
                        if let Some(s)=run.as_mut().and_then(|r| r.workers.get_mut(id))
                            && !s.finished {
                            s.info["wsRxBps"]=json!(rx);
                            s.info["wsTxBps"]=json!(tx);
                        }
                    }
                }
                None
            },
            // Keep servicing sockets and heartbeats while the DB seals the
            // run and calculates peaks. Do not admit a second run meanwhile.
            result = async { finalizer.as_mut().unwrap().await }, if finalizer.is_some() => {
                finalizer = None;
                match result.map_err(Box::<dyn std::error::Error + Send + Sync>::from).and_then(|r| r) {
                    Ok(event) => emit(event),
                    Err(e) => {
                        report(e);
                        emit(json!({"type":"finished","error":"Could not finalize run"}))
                    }
                }
                if exiting { break }
                continue;
            }
            ev = rx.recv() => ev,
            Some((id, lane_id, mut ack, failed)) = writes.next(), if !writes.is_empty() => {
                if let Some(r) = run.as_mut() {
                    let source = r.workers.get_mut(&id).unwrap();
                    let lane = &mut source.lanes[lane_id];
                    if let Some(mut request) = lane.writing.take() {
                        ack["id"] = request["id"].take();
                    }
                    if failed {
                        source.failure = Some("Controller ingest task failed".to_owned());
                        source.removed = true;
                        r.failed = true;
                        report(format!("{id}: controller ingest task failed on lane {lane_id}"));
                    }
                    lane.last_ack = Some(ack.clone());
                    if source.lost.is_none() && !source.finished {
                        r.send(&reg, &id, ack);
                    }
                }
                None
            }
        };
        match event {
            Some(Event::Input(v)) if finalizer.is_some() && !adds_endpoint(&v, &reg) => {
                match v["type"].as_str() {
                    Some("status") => {
                        reg.status();
                        emit(json!({"type":"state","action":"finalize"}));
                    }
                    Some("pause" | "resume" | "stop" | "scatter") => {}
                    _ => emit(
                        json!({"type":"error","command":v["type"],"message":"Still saving test results"}),
                    ),
                }
            }
            Some(Event::Input(v)) => {
                let command = v["type"].clone();
                let context = matches!(command.as_str(), Some("inspect" | "preview"))
                    .then(|| (v["path"].clone(), v["test"].clone()));
                if let Err(e) = input(v, &mut reg, &mut run, &bus).await {
                    if let Some((path, test)) = context {
                        emit(
                            json!({"type":"error","message":e.to_string(),"path":path,"test":test}),
                        );
                    } else {
                        emit(json!({"type":"error","command":command,"message":e.to_string()}))
                    }
                }
            }
            Some(Event::Exit) if finalizer.is_some() => exiting = true,
            Some(Event::Exit) => {
                if let Some(r) = run.as_mut() {
                    r.control(&reg, "stop");
                    exiting = true;
                } else {
                    break;
                }
            }
            Some(Event::Online(n, tx, label, addresses)) => {
                if let Some(t) = addresses.traffic {
                    reg.traffic.insert(n, (t, Instant::now()));
                }
                reg.links.insert(n, (tx, label, addresses.peer));
            }
            Some(Event::Offline(n)) => disconnected(&mut reg, &mut run, n),
            Some(Event::Message(n, p)) if reg.links.contains_key(&n) => {
                if matches!(p.kind(), "busy" | "interfaces") {
                    if let Some((id, _)) = reg.sockets.iter().find(|(_, s)| **s == n)
                        && let Some(info) = reg.info.get_mut(id)
                    {
                        if p.kind() == "interfaces" {
                            info["interfaces"] = p.meta["interfaces"].clone();
                        } else {
                            info["busy"] = json!(p.meta["busy"] == true);
                        }
                        reg.status();
                    }
                } else if p.kind() == "hello" {
                    match reg.hello(n, p.meta) {
                        Ok(id) => {
                            if let Some(r) = run.as_mut() {
                                r.reconnect(&reg, &id)
                            }
                        }
                        Err(e) => {
                            report(e);
                            reg.offline(n);
                        }
                    }
                } else if let Some(r) = run.as_mut()
                    && let Some((id, _)) = reg.sockets.iter().find(|(_, s)| **s == n)
                {
                    r.message(&reg, id, p, &mut writes)
                }
            }
            Some(Event::NetworkError(label, e)) => {
                emit(json!({"type":"connectionError","label":label,"message":e}))
            }
            _ => {}
        }
        for n in reg.flush() {
            disconnected(&mut reg, &mut run, n);
        }
        if let Some(r) = run.as_mut() {
            r.advance(&reg);
            if writes.is_empty() && r.workers.values().all(|s| s.finished) {
                let r = run.take().unwrap();
                emit(json!({"type":"state","action":"finalize"}));
                finalizer = Some(tokio::task::spawn_blocking(move || r.finish()));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_forwards_the_checkpoint_barrier_only_for_the_assigned_run_and_lane() {
        #[derive(Debug)]
        struct Probe;
        impl bt_writer_db::LocalEndpoint for Probe {
            fn post(
                &self,
                path: &str,
                headers: &HashMap<String, String>,
                _body: &[u8],
            ) -> std::result::Result<Value, String> {
                assert_eq!(path, "/runs/r/checkpoint-replay");
                assert_eq!(headers["x-checkpoint-replay"], "1");
                assert_eq!(headers["x-sequence"], "42");
                assert_eq!(headers["authorization"], "Bearer assigned");
                assert_eq!(headers["x-run-id"], "r");
                assert!(!headers.contains_key("x-other"));
                Ok(json!({"checkpoint_sequence":42}))
            }
        }
        let mut packet = Packet::from(json!({
            "path":"/runs/r/checkpoint-replay",
            "headers":{
                "x-checkpoint-replay":"1", "x-sequence":"42",
                "authorization":"Bearer other", "x-run-id":"other", "x-other":"ignored"
            }
        }));
        let ack = Run::ingest(&Probe, "r", "assigned", &packet).unwrap();
        assert_eq!(ack["checkpoint_sequence"], 42);
        for path in ["/runs/other/checkpoint-replay", "/runs/r/checkpoint"] {
            packet.meta["path"] = json!(path);
            assert!(Run::ingest(&Probe, "r", "assigned", &packet).is_err());
        }
    }

    #[tokio::test]
    async fn panic_settles_only_the_failing_ingest_lane() {
        let task = tokio::task::spawn_blocking(|| panic!("fixture"));
        let (id, lane, ack, failed) = ingest_reply("a".into(), 2, json!(42), task).await;
        assert!(failed);
        assert_eq!((id.as_str(), lane), ("a", 2));
        assert_eq!(ack["id"], 42);
        assert!(ack["error"].as_str().unwrap().starts_with("422"));
        let task = tokio::task::spawn_blocking(|| Ok(json!(true)));
        let (_, _, ack, failed) = ingest_reply("b".into(), 0, json!(8), task).await;
        assert!(!failed);
        assert_eq!(ack["reply"], true);
    }

    #[tokio::test]
    async fn only_a_new_endpoint_can_be_added_while_a_run_is_active() {
        let mut reg = Registry::default();
        let connect = json!({"type":"connect","label":"new"});
        assert!(adds_endpoint(&connect, &reg));
        assert!(!adds_endpoint(
            &json!({"type":"remove","label":"new"}),
            &reg
        ));
        assert!(!adds_endpoint(&json!({"type":"connect"}), &reg));
        // Connected, and still connecting.
        let (tx, _rx) = mpsc::channel(1);
        reg.links.insert(1, (tx, "worker".into(), None));
        assert!(!adds_endpoint(
            &json!({"type":"connect","label":"worker"}),
            &reg
        ));
        reg.tasks.insert("new".into(), tokio::spawn(async {}));
        assert!(!adds_endpoint(&connect, &reg));
    }

    #[test]
    fn delivery_peak_survives_drain_and_ticks_without_delivery() {
        let mut info = json!({});
        for bytes in [100, 300, 200, 0] {
            record_delivery(&mut info, &json!({"queuedBytes":bytes}));
        }
        record_delivery(&mut info, &Value::Null);
        assert_eq!(info["delivery"]["peakQueuedBytes"], 300);
        assert_eq!(info["delivery"]["queuedBytes"], 0);
    }

    #[test]
    fn stalled_socket_cannot_leak_commands_to_its_replacement() {
        let mut reg = Registry::default();
        let (tx, _rx) = mpsc::channel(1);
        reg.links.insert(1, (tx, String::new(), None));
        reg.sockets.insert("A".into(), 1);
        for _ in 0..=MAX_PENDING {
            reg.send("A", json!({"type":"ack"}).into()).unwrap();
        }
        assert_eq!(reg.flush(), [1]);
        reg.offline(1);
        let (tx, mut rx) = mpsc::channel(1);
        reg.links.insert(2, (tx, String::new(), None));
        reg.sockets.insert("A".into(), 2);
        reg.send("A", json!({"type":"reattach"}).into()).unwrap();
        assert_eq!(rx.try_recv().unwrap().kind(), "reattach");
        assert!(reg.flush().is_empty());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn congested_link_retries_critical_packets_in_order() {
        let mut reg = Registry::default();
        let (tx, mut rx) = mpsc::channel(1);
        reg.links.insert(1, (tx, String::new(), None));
        reg.sockets.insert("A".into(), 1);
        for kind in ["pause", "ack", "start", "resume"] {
            reg.send("A", json!({"type":kind}).into()).unwrap();
        }
        assert!(reg.send("A", json!({"type":"scatter"}).into()).is_err());
        assert_eq!(rx.try_recv().unwrap().kind(), "pause");
        reg.send("A", json!({"type":"release"}).into()).unwrap();
        for kind in ["ack", "start", "resume", "release"] {
            assert!(reg.flush().is_empty());
            assert_eq!(rx.try_recv().unwrap().kind(), kind);
        }
        assert!(reg.pending.borrow().is_empty());
    }
}

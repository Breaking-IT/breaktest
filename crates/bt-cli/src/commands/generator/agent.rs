use super::*;
use crate::commands::network::interfaces;
use std::process::Stdio;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
};

fn capacity() -> (f64, u64) {
    let mut system = sysinfo::System::new().ok();
    let memory = system.as_mut().map_or(0, |system| {
        system.refresh_memory();
        let mut memory = system.total_memory();
        if let Some(c) = system.cgroup_limits() {
            memory = memory.min(c.total_memory)
        }
        memory
    });
    let cpu = std::thread::available_parallelism().map_or(1., |v| v.get() as f64);
    #[cfg(target_os = "linux")]
    let (cpu, memory) = super::capacity::limited(cpu, memory);
    (cpu, memory)
}
pub(super) fn describe(id: &str, location: &str) -> Value {
    let (cpu, memory) = capacity();
    let browser = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["browser", "status", "--no-probe"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    let lanes = bt_writer_db::standalone_lane_count().unwrap_or(1);
    json!({
        "type":"hello", "protocol":1, "archive":bt_plan::archive::FORMAT,
        "version":bt_plan::VERSION, "writerLanes":lanes,
        "id":id, "location":location, "cpu":cpu, "memory":memory,
        "os":std::env::consts::OS, "browser":browser,
        "capabilities":{
            "workerOptions":true, "runtimeParameters":true,
            "strictSourceIps":true, "liveScatter":true, "thresholdWarmup":true, "successfulTimings":true, "maxIterations":true, "durationOverride":true, "browser":browser
        }
    })
}
pub(super) async fn serve(a: Args, bus: Bus, rx: mpsc::Receiver<Event>) -> Result<()> {
    let id = a.id.as_deref().unwrap_or_default();
    if a.id.is_some() && (!valid_id(id) || id == LOCAL) {
        return Err(
            "Use a unique --id with letters, digits, dot, dash or underscore. 'local' is reserved."
                .into(),
        );
    }
    let mut info = if a.monitor_only {
        json!({"type":"hello","id":id,"version":bt_plan::VERSION})
    } else {
        describe(id, &a.location.unwrap_or_default())
    };
    if a.monitoring {
        if a.no_auth || a.cert.is_none() || a.key.is_none() || a.id.is_none() || a.connect.is_some()
        {
            return Err("Monitoring requires --id and a TLS listener with --cert and --key".into());
        }
        info["monitoring"] = json!(1);
        if a.monitor_only {
            info["protocol"] = json!("monitoring-v1");
        }
    }
    let token = match a.token {
        Some(v) if !v.trim().is_empty() => v,
        Some(_) => {
            return Err(
                "Empty token refused. Use --no-auth to explicitly allow open access".into(),
            );
        }
        None if a.no_auth => {
            eprintln!("WARNING: anyone reaching this listener can run test packages.");
            String::new()
        }
        None if a.connect.is_some() => {
            return Err("Pass the controller token via BT_LOAD_GENERATOR_TOKEN or --token".into());
        }
        None => {
            let v = secret();
            eprintln!("Generated bearer token: {v}");
            v
        }
    };
    if let Some(url) = a.connect {
        let url = super::cli::controller_endpoint(&url)?;
        transport::connect(
            Network {
                url,
                token,
                proxy: a.proxy.unwrap_or_default(),
                insecure: a.insecure,
                ..Default::default()
            },
            bus.clone(),
            String::new(),
        );
    } else {
        let address = a.listen.unwrap_or_else(|| {
            if a.monitor_only {
                default_listen(GENERATOR_PORT)
            } else {
                format!("0.0.0.0:{GENERATOR_PORT}")
            }
        });
        let (_, bound) = transport::listen(
            Network {
                url: address,
                token,
                cert: a.cert.unwrap_or_default(),
                key: a.key.unwrap_or_default(),
                ..Default::default()
            },
            bus.clone(),
            String::new(),
            GENERATOR_PORT,
        )
        .await?;
        info["listenAddress"] = json!(bound);
    }
    let shutdown = bus.clone();
    tokio::spawn(async move {
        #[cfg(unix)]
        {
            let mut term =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                    .expect("termination signal");
            tokio::select! {_=term.recv()=>{},_=tokio::signal::ctrl_c()=>{}}
        }
        #[cfg(not(unix))]
        let _ = tokio::signal::ctrl_c().await;
        let _ = shutdown.send(Event::Exit).await;
    });
    supervise(info, bus, rx).await
}
struct Job {
    task: tokio::task::JoinHandle<()>,
    run: String,
    claim: String,
    owner: u64,
    lost: Option<Instant>,
    input: mpsc::Sender<Value>,
    scatter: Option<bt_results::Series>,
    stats: Option<Packet>,
    counters: Option<Packet>,
    pending: HashMap<u64, Packet>,
    waiting: Option<Packet>,
    finished: Option<Packet>,
}
impl Job {
    async fn close(self) {
        drop(self.input);
        let mut task = self.task;
        if tokio::time::timeout(Duration::from_secs(3), &mut task)
            .await
            .is_err()
        {
            task.abort();
            let _ = task.await;
        }
    }
}
fn worker_packet(line: &str, run: &str) -> Result<Option<Packet>> {
    let Ok(mut meta) = serde_json::from_str::<Value>(line) else {
        return Ok(None);
    };
    let data = match meta["type"].as_str() {
        Some("db") => Vec::new(),
        Some("statistics") => serde_json::to_vec(&meta["rows"].take())?,
        Some("tick") => {
            // The interval can exceed the transport's 64 KiB header. Raw points
            // are already delivered by the DB lane, not needed in live charts.
            if let Some(rows) = meta["rows"].as_array_mut() {
                for row in rows {
                    if let Some(fields) = row.as_object_mut() {
                        fields.remove("points");
                    }
                }
            }
            let data = serde_json::to_vec(&meta)?;
            meta = json!({"type":"tick","users":meta["users"],"requests":meta["requests"],"errors":meta["errors"],"seconds":meta["seconds"]});
            data
        }
        Some("sourceIps" | "controlled" | "delivery" | "counters" | "waiting" | "rawPoints") => {
            Vec::new()
        }
        _ => return Ok(None),
    };
    meta["run"] = json!(run);
    Ok(Some(Packet {
        meta,
        data: data.into(),
    }))
}

async fn worker(
    bus: Bus,
    run: String,
    id: String,
    p: Packet,
    mut input: mpsc::Receiver<Value>,
) -> Result<()> {
    if p.data.len() > MAX_PACKAGE || p.meta["sha"] != bt_plan::archive::sha256(&p.data) {
        return Err("Package integrity check failed".into());
    }
    let param_len = usize::try_from(p.meta["paramBytes"].as_u64().unwrap_or(0))?;
    let split = p
        .data
        .len()
        .checked_sub(param_len)
        .ok_or("Invalid parameter size")?;
    let (archive, parameters) = p.data.split_at(split);
    let package = bt_plan::archive::Archive::from_bytes(archive)?;
    if !package.manifest.external.is_empty() {
        return Err("Package references external files".into());
    }
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("test.btz");
    std::fs::write(&path, archive)?;
    let test = p.meta["test"].as_str().ok_or("Missing test")?.to_owned();
    // These are lane indices for the private pipe. DB credentials stay on the controller.
    let lanes = (0..writer_lanes(&p.meta))
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let statistics = p.meta["statistics"] == true;
    let lifecycle_only = p.meta["lifecycleOnly"] == true;
    // Keep parameters out of process listings. The worker validates the file
    // with the same configuration parser as a standalone run.
    let params = (!parameters.is_empty()).then(|| temp.path().join("params.json"));
    if let Some(file) = &params {
        std::fs::write(file, parameters)?;
    }
    let duration: Option<bt_plan::duration::Dur> =
        serde_json::from_value(p.meta["durationOverride"].clone())?;
    let sources: Vec<std::net::IpAddr> = serde_json::from_value(
        p.meta
            .get("sourceIps")
            .cloned()
            .unwrap_or_else(|| json!([])),
    )?;
    let strict = p.meta["strictSourceIps"] == true;
    let options = p.meta["workerOptions"].clone();
    drop(package);
    drop(p);
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.current_dir(temp.path())
        .arg("run")
        .arg(&path)
        .args(["--quiet", "--events", "--control"])
        .arg(format!("--test={test}"))
        .env("BT_GENERATOR_WORKER", "1")
        .env("BT_DB_URL", "generator:pipe")
        .env("BT_DB_TOKEN", lanes)
        .env("BT_DB_RUN_ID", &run)
        .env("BT_DB_LOCATION", &id)
        .env("BT_DB_NODE_NAME", &id)
        .env_remove("BT_LOAD_GENERATOR_TOKEN")
        .env_remove("BT_LOAD_GENERATOR_PROXY")
        .env_remove("BT_CLOUD_TOKEN")
        .env_remove("BREAKTEST_DB_ADMIN_TOKEN")
        .env_remove("BT_STUDIO_PROXY")
        .env_remove("BT_STUDIO_RUN_DETAILS")
        .env_remove("BT_GENERATOR_LIFECYCLE_ONLY");
    // Run the same discovery and validation as a standalone platform worker.
    if !sources.is_empty() {
        for ip in sources {
            cmd.arg(format!("--source-ip={ip}"));
        }
        if strict {
            cmd.arg("--strict-source-ips");
        }
    }
    if let Some(file) = params {
        cmd.arg("--param-file").arg(file);
    }
    // Never accept arbitrary CLI flags from a controller.
    for key in [
        "workers",
        "on-error",
        "base-url",
        "users-per-browser",
        "browser-low-memory",
        "db-error-details",
        "db-response-bodies",
        "db-queue-mb",
    ] {
        let v = &options[key];
        if v.is_string() || v.is_number() || v.is_boolean() {
            let val = v
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| v.to_string());
            cmd.arg(format!("--{key}={val}"));
        }
    }
    if let Some(duration) = duration {
        cmd.arg(format!(
            "--duration={}",
            bt_plan::duration::format(duration.0)
        ));
    }
    if options["verify-tls"] == true {
        cmd.arg("--verify-tls");
    }
    cmd.env_remove("BT_GENERATOR_STATISTICS");
    if statistics {
        cmd.env("BT_GENERATOR_STATISTICS", "1");
    }
    if lifecycle_only {
        cmd.env("BT_GENERATOR_LIFECYCLE_ONLY", "1");
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut writer = child.stdin.take().unwrap();
    let mut lines = BufReader::with_capacity(64 * 1024, child.stdout.take().unwrap()).lines();
    let mut failure = None;
    let mut completed = false;
    // Keep draining commands if the supervisor is waiting to forward one.
    let mut pending = None;
    loop {
        tokio::select! {
            slot = bus.reserve(), if pending.is_some() => {
                slot?.send(Event::Worker(run.clone(),pending.take().unwrap()));
            }
            line = lines.next_line(), if pending.is_none() => {
                let Some(line) = line? else {break};
                if let Some(mut packet)=worker_packet(&line,&run)?{
                    if packet.kind()=="db" {
                        let len=packet.meta["bodyBytes"].take().as_u64()
                            .filter(|&n|n<=MAX_PACKAGE as u64).ok_or("Invalid database batch length")?;
                        let mut data=vec![0;len as usize];
                        lines.get_mut().read_exact(&mut data).await?;
                        packet.data=data.into();
                    } else if packet.kind()=="counters" {
                        completed=true;
                        failure=packet.meta["failure"].take().as_str().map(str::to_owned);
                    }
                    pending=Some(packet);
                }else{eprintln!("{line}")}
            }
            command = input.recv() => {
                let Some(value) = command else {
                    child.kill().await?;
                    break
                };
                writer.write_all(format!("{value}\n").as_bytes()).await?;
            }
        }
    }
    let status = child.wait().await?;
    temp.close()?;
    if let Some(message) = failure {
        return Err(message.into());
    }
    if !completed && status.success() {
        return Err("Worker exited without final counters".into());
    }
    if !status.success() {
        return Err(format!("Worker exited with {status}").into());
    }
    Ok(())
}
pub(super) async fn supervise(
    mut info: Value,
    bus: Bus,
    mut rx: mpsc::Receiver<Event>,
) -> Result<()> {
    let limit = Arc::new(tokio::sync::Semaphore::new(16));
    let mut links = HashMap::<u64, Link>::new();
    let mut active: Option<Job> = None;
    let notify_busy = |links: &HashMap<u64, Link>, busy: bool| {
        for link in links.values() {
            let _ = link.try_send(json!({"type":"busy","busy":busy}).into());
        }
    };
    let mut timer = tokio::time::interval(Duration::from_millis(250));
    loop {
        let event = tokio::select! {
            _ = timer.tick() => {
                if active.as_ref().and_then(|j|j.lost).is_some_and(|t|t.elapsed()>=GRACE) {
                    eprintln!("Controller lost for 30 seconds. Stopping worker.");
                    active.take().unwrap().close().await;
                    notify_busy(&links,false);
                }
                continue;
            }
            ev = rx.recv() => match ev {Some(ev)=>ev,None=>break}
        };
        match event {
            Event::NetworkError(_, e) => eprintln!("Controller: {e}"),
            Event::Exit => break,
            Event::Online(n, tx, _, addresses) => {
                // Keep the first address as the ID across reconnects and network changes.
                if info["id"] == "" {
                    info["id"] = json!(
                        addresses
                            .local
                            .ok_or("Cannot determine generator IP. Pass --id.")?
                    );
                }
                let mut hello = info.clone();
                if hello["protocol"] == 1 {
                    hello["interfaces"] = json!(interfaces().ok());
                }
                hello["ip"] = json!(addresses.local);
                hello["busy"] = json!(active.is_some());
                if tx.send(hello.into()).await.is_ok() {
                    links.insert(n, tx);
                }
            }
            Event::Offline(n) => {
                links.remove(&n);
                if let Some(j) = active.as_mut()
                    && j.owner == n
                {
                    j.lost = Some(Instant::now());
                    if j.scatter.take().is_some() {
                        let _ = j.input.send(json!({"type":"scatter","series":null})).await;
                    }
                }
            }
            Event::Message(n, p) => {
                let Some(tx) = links.get(&n) else { continue };
                if p.kind() == "monitorPoll" && info["monitoring"] == 1 {
                    monitor::handle(tx.clone(), p, limit.clone());
                    continue;
                }
                if info["protocol"] == "monitoring-v1" {
                    continue;
                }
                if p.kind() == "refreshInterfaces" {
                    let _ = tx
                        .send(json!({"type":"interfaces", "interfaces":interfaces().ok()}).into())
                        .await;
                    continue;
                }
                let run = p.meta["run"].as_str().unwrap_or_default().to_owned();
                let claim = p.meta["claim"].as_str().unwrap_or_default().to_owned();
                if p.kind() == "prepare" {
                    if active.is_some() || claim.len() < 32 || !valid_id(&run) {
                        let _=tx.send(json!({"type":"rejected","run":run,"error":"Busy or invalid reservation"}).into()).await;
                        continue;
                    }
                    let (input, commands) = mpsc::channel(16);
                    notify_busy(&links, true);
                    let b = bus.clone();
                    let id = info["id"].as_str().unwrap().to_string();
                    let run_id = run.clone();
                    let task = tokio::spawn(async move {
                        let run = run_id;
                        let result = worker(b.clone(), run.clone(), id, p, commands).await;
                        let done = json!({"type":"done","run":run,"success":result.is_ok(),"error":result.err().map(|e|e.to_string())});
                        let _ = b.send(Event::Worker(run, done.into())).await;
                    });
                    active = Some(Job {
                        task,
                        run,
                        claim,
                        owner: n,
                        lost: None,
                        input,
                        scatter: None,
                        stats: None,
                        counters: None,
                        pending: HashMap::new(),
                        waiting: None,
                        finished: None,
                    });
                    continue;
                }
                let Some(j) = active.as_mut().filter(|j| j.run == run && j.claim == claim) else {
                    continue;
                };
                // Authentication plus the reservation claim proves ownership.
                // A new connection can win the race with Offline(old).
                if p.kind() == "reattach" && (j.lost.is_some() || j.owner != n) {
                    j.owner = n;
                    j.lost = None;
                    let _ = tx.send(json!({"type":"attached","run":run}).into()).await;
                    for v in j.pending.values().chain(
                        [&j.waiting, &j.stats, &j.counters, &j.finished]
                            .into_iter()
                            .flatten(),
                    ) {
                        let _ = tx.send(v.clone()).await;
                    }
                }
                if j.owner != n {
                    continue;
                }
                match p.kind() {
                    "release" => {
                        active.take().unwrap().close().await;
                        notify_busy(&links, false);
                    }
                    "ack" => {
                        if let Some(id) = p.meta["id"].as_u64()
                            && let Some((&lane, _)) =
                                j.pending.iter().find(|(_, sent)| sent.meta["id"] == id)
                            && let Some(sent) = j.pending.remove(&lane)
                        {
                            let mut ack = p.meta;
                            ack["lane"] = sent.meta["lane"].clone();
                            let _ = j.input.send(ack).await;
                        }
                    }
                    "start"
                        if j.waiting
                            .as_ref()
                            .is_some_and(|v| v.meta["step"] == p.meta["step"]) =>
                    {
                        j.waiting = None;
                        let _ = j.input.send(p.meta).await;
                    }
                    "scatter" => {
                        if let Ok(series) = serde_json::from_value(p.meta["series"].clone()) {
                            j.scatter = series;
                            let _ = j.input.send(p.meta).await;
                        }
                    }
                    "pause" | "resume" | "stop" => {
                        let _ = j.input.send(p.meta).await;
                    }
                    _ => {}
                }
            }
            Event::Worker(run, p) => {
                if let Some(j) = active.as_mut().filter(|j| j.run == run) {
                    match p.kind() {
                        "sourceIps"
                            if p.meta["rejected"]
                                .as_array()
                                .is_some_and(|ips| !ips.is_empty()) =>
                        {
                            if let Some(tx) = links.get(&j.owner) {
                                let update =
                                    json!({"type":"interfaces","interfaces":interfaces().ok()});
                                let _ = tx.send(update.into()).await;
                            }
                        }
                        "rawPoints" => {
                            // A worker can produce more than the 64 KiB header limit.
                            // Send rows in the compressed body. Under backpressure
                            // prefer durable DB batches and controls over previews.
                            if let Some(tx) = links.get(&j.owner)
                                && tx.capacity() > 1
                                && selected_rows(&p.meta["rows"], &j.scatter)
                            {
                                let _ = tx.try_send(Packet {
                                    meta: json!({"type":"rawPoints","run":run}),
                                    data: serde_json::to_vec(&p.meta["rows"])?.into(),
                                });
                            }
                            continue;
                        }
                        "delivery" => {
                            if let Some(tx) = links.get(&j.owner)
                                && tx.capacity() > 1
                            {
                                let _ = tx.try_send(p);
                            }
                            continue;
                        }
                        "statistics" => j.stats = Some(p.clone()),
                        "counters" => j.counters = Some(p.clone()),
                        "db" => {
                            // Each writer lane issues one request at a time. Never
                            // replay an abandoned attempt after a timeout.
                            let lane = p.meta["lane"].as_u64().unwrap_or(0);
                            j.pending.insert(lane, p.clone());
                        }
                        "waiting" => j.waiting = Some(p.clone()),
                        "done" => j.finished = Some(p.clone()),
                        _ => {}
                    }
                    if let Some(tx) = links.get(&j.owner) {
                        let _ = tx.send(p).await;
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(job) = active {
        job.close().await;
    }
    Ok(())
}

#[tokio::test]
async fn takeover_before_offline_replays_only_latest_batch_per_lane() {
    let (bus, rx) = mpsc::channel(32);
    let task = tokio::spawn(supervise(json!({"type":"hello","id":"a"}), bus.clone(), rx));
    let (old, _old_rx) = mpsc::channel(16);
    let (new, mut new_rx) = mpsc::channel(16);
    let claim = secret();
    bus.send(Event::Online(1, old, String::new(), Addresses::default()))
        .await
        .unwrap();
    // An empty package finishes immediately but retains its reservation
    // until release. Inject two attempts and a stale acknowledgment.
    bus.send(Event::Message(
        1,
        json!({"type":"prepare","run":"r","claim":claim}).into(),
    ))
    .await
    .unwrap();
    for id in [1, 2] {
        bus.send(Event::Worker(
            "r".into(),
            json!({"type":"db","lane":0,"id":id}).into(),
        ))
        .await
        .unwrap();
    }
    bus.send(Event::Message(
        1,
        json!({"type":"ack","run":"r","claim":claim,"id":1}).into(),
    ))
    .await
    .unwrap();
    bus.send(Event::Online(2, new, String::new(), Addresses::default()))
        .await
        .unwrap();
    bus.send(Event::Message(
        2,
        json!({"type":"reattach","run":"r","claim":claim}).into(),
    ))
    .await
    .unwrap();
    bus.send(Event::Offline(1)).await.unwrap();
    bus.send(Event::Worker("r".into(), json!({"type":"tick"}).into()))
        .await
        .unwrap();
    bus.send(Event::Exit).await.unwrap();
    task.await.unwrap().unwrap();
    let mut replies = Vec::new();
    while let Some(p) = new_rx.recv().await {
        if p.kind() != "done" {
            replies.push((p.kind().to_owned(), p.meta["id"].as_u64()));
        }
    }
    assert_eq!(
        replies,
        vec![
            ("hello".into(), None),
            ("attached".into(), None),
            ("db".into(), Some(2)),
            ("tick".into(), None)
        ]
    );
}

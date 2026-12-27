//! Private worker pipe. Each DB lane keeps at most one batch awaiting
//! acknowledgment. The normal bounded writer queue absorbs a short outage.
use super::*;
use std::io::Write;
use std::sync::{
    Mutex,
    atomic::{AtomicU64, AtomicUsize, Ordering},
    mpsc as sync,
};

#[derive(Debug)]
struct Lane {
    rx: sync::Receiver<Value>,
    pending: Option<Attempt>,
}
#[derive(Debug)]
struct Attempt {
    path: String,
    headers: HashMap<String, String>,
    id: u64,
    started: Instant,
}
impl Lane {
    fn begin(&mut self, seq: &AtomicU64, path: &str, headers: &HashMap<String, String>) -> u64 {
        // A timeout is ambiguous. Keep the same identity until a definitive
        // reply or a change of request (including incarnation or sequence).
        if let Some(a) = &self.pending
            && a.path == path
            && &a.headers == headers
        {
            return a.id;
        }
        let id = seq.fetch_add(1, Ordering::Relaxed);
        self.pending = Some(Attempt {
            path: path.to_owned(),
            headers: headers.clone(),
            id,
            started: Instant::now(),
        });
        id
    }
}
#[derive(Debug, Default)]
pub(crate) struct Delivery {
    queued: Arc<AtomicUsize>,
    limit: usize,
    outstanding: AtomicUsize,
    retries: AtomicUsize,
    ack_us: AtomicU64,
}
impl Delivery {
    pub(crate) fn snapshot(&self) -> Value {
        let us = self.ack_us.load(Ordering::Relaxed);
        json!({"queuedBytes":self.queued.load(Ordering::Relaxed),"limitBytes":self.limit,
               "outstanding":self.outstanding.load(Ordering::Relaxed),
               "retries":self.retries.load(Ordering::Relaxed),"ackMs":(us>0).then_some(us as f64/1000.)})
    }
}
#[derive(Debug)]
pub(crate) struct Pipe {
    delivery: Arc<Delivery>,
    seq: AtomicU64,
    ack: Vec<Mutex<Lane>>,
}
impl bt_writer_db::LocalEndpoint for Pipe {
    fn queued_bytes(&self) -> Option<Arc<AtomicUsize>> {
        Some(self.delivery.queued.clone())
    }
    fn retrying(&self) {
        self.delivery.retries.fetch_add(1, Ordering::Relaxed);
    }
    fn forwards_native(&self) -> bool {
        true
    }
    fn post(
        &self,
        path: &str,
        headers: &HashMap<String, String>,
        body: &[u8],
    ) -> std::result::Result<Value, String> {
        let lane = headers
            .get("authorization")
            .and_then(|v| v.strip_prefix("Bearer "))
            .and_then(|v| v.parse::<usize>().ok())
            .ok_or("Missing writer lane")?;
        let mut ack = self
            .ack
            .get(lane)
            .ok_or("Invalid writer lane")?
            .lock()
            .unwrap();

        let mut headers = headers.clone();
        headers.remove("authorization");
        let batch = path.ends_with("/ingest/batch");
        let was_batch = ack
            .pending
            .as_ref()
            .is_some_and(|a| a.path.ends_with("/ingest/batch"));
        let id = ack.begin(&self.seq, path, &headers);
        if batch && !was_batch {
            self.delivery.outstanding.fetch_add(1, Ordering::Relaxed);
        }
        if !batch && was_batch {
            self.delivery.outstanding.fetch_sub(1, Ordering::Relaxed);
        }
        // A single stdout lock keeps the length header and opaque DB body
        // together even when another thread prints a tick or a control event.
        {
            let mut out = std::io::stdout().lock();
            let header = json!({"type":"db","id":id,"lane":lane,"path":path,"headers":headers,"bodyBytes":body.len()});
            writeln!(out, "{header}")
                .and_then(|_| out.write_all(body))
                .and_then(|_| out.flush())
                .map_err(|e| format!("Cannot forward database batch: {e}"))?;
        }
        let deadline = Instant::now() + Duration::from_secs(40);
        loop {
            let v = ack
                .rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map_err(|_| "controller did not acknowledge results")?;
            if v["id"] == id {
                let attempt = ack.pending.take().unwrap();
                if batch {
                    self.delivery.outstanding.fetch_sub(1, Ordering::Relaxed);
                    self.delivery.ack_us.store(
                        attempt.started.elapsed().as_micros().max(1) as u64,
                        Ordering::Relaxed,
                    );
                }
                return match v["error"].as_str() {
                    Some(e) => Err(e.into()),
                    None => Ok(v["reply"].clone()),
                };
            }
        }
    }
}
pub(crate) fn configure(
    config: &mut bt_writer_db::Config,
    options: &mut bt_engine::Options,
    switch: Arc<super::super::control::Switch>,
    scatter: tokio::sync::watch::Sender<Option<bt_engine::ScatterSeries>>,
) -> Arc<Delivery> {
    use std::io::BufRead;
    if std::env::var_os("BT_GENERATOR_STATISTICS").is_some() {
        options.send_statistics =
            Some(|rows| println!("{}", json!({"type":"statistics","rows":rows})));
    }
    let (ack_tx, ack): (Vec<_>, Vec<_>) = config
        .token
        .split(',')
        .map(|_| {
            let (tx, rx) = sync::channel();
            (tx, Mutex::new(Lane { rx, pending: None }))
        })
        .unzip();
    let (step_tx, steps) = sync::channel();
    let steps = Mutex::new(steps);
    let delivery = Arc::new(Delivery {
        limit: config.queue_bytes,
        ..Default::default()
    });
    let monitor = Arc::downgrade(&delivery);
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let Some(d) = monitor.upgrade() else { break };
            println!("{}", json!({"type":"delivery","delivery":d.snapshot()}));
        }
    });
    config.local = Some(Arc::new(Pipe {
        delivery: delivery.clone(),
        seq: AtomicU64::new(1),
        ack,
    }));
    let stop = options.stop.clone();
    options.step_barrier = Some(Arc::new(move |group, index| {
        if group != "teardown" && stop.as_ref().is_some_and(|s| s.load(Ordering::Acquire)) {
            return Duration::ZERO;
        }
        let key = format!("{group}:{index}");
        println!("{}", json!({"type":"waiting","step":key}));
        while let Ok((next, load_elapsed)) = steps.lock().unwrap().recv() {
            if next == key || next == "stop" && group != "teardown" {
                return load_elapsed;
            }
        }
        Duration::ZERO
    }));
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(|r| r.ok()) {
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            match v["type"].as_str().unwrap_or_default() {
                "ack" => {
                    if let Some(tx) = v["lane"].as_u64().and_then(|n| ack_tx.get(n as usize)) {
                        let _ = tx.send(v);
                    }
                }
                "scatter" => {
                    if let Ok(series) = serde_json::from_value(v["series"].clone()) {
                        scatter.send_replace(series);
                    }
                }
                "start" => {
                    if let Some(step) = v["step"].as_str() {
                        let elapsed = v["loadElapsed"].as_f64().unwrap_or_default();
                        let elapsed = Duration::try_from_secs_f64(elapsed).unwrap_or_default();
                        let _ = step_tx.send((step.to_owned(), elapsed));
                    }
                }
                action @ ("stop" | "pause" | "resume") => {
                    let _ = switch.apply(action, false);
                    if action == "stop" {
                        let _ = step_tx.send(("stop".into(), Duration::ZERO));
                    }
                    println!(
                        "{}",
                        json!({"type":"controlled","action":action,"id":v["id"]})
                    );
                }
                _ => {}
            }
        }
        // The supervisor pipe closed. No process may keep generating load.
        std::process::exit(1)
    });
    delivery
}
#[test]
fn timeout_reuses_only_same_request() {
    let mut lane = Lane {
        rx: sync::channel().1,
        pending: None,
    };
    let seq = AtomicU64::new(1);
    let mut h = HashMap::from([("x-sequence".into(), "1".into())]);
    assert_eq!(lane.begin(&seq, "/ingest/batch", &h), 1);
    assert_eq!(lane.begin(&seq, "/ingest/batch", &h), 1);
    h.insert("x-sequence".into(), "2".into());
    assert_eq!(lane.begin(&seq, "/ingest/batch", &h), 2);
    lane.pending = None;
    assert_eq!(lane.begin(&seq, "/ingest/batch", &h), 3);
}

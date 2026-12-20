//! Private worker pipe. Each DB lane keeps at most one batch awaiting
//! acknowledgment. The normal bounded writer queue absorbs a short outage.
use super::*;
use std::io::Write;
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
    mpsc as sync,
};

#[derive(Debug)]
pub(crate) struct Pipe {
    seq: AtomicU64,
    ack: Vec<Mutex<sync::Receiver<Value>>>,
}
impl bt_writer_db::LocalEndpoint for Pipe {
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
        let ack = self
            .ack
            .get(lane)
            .ok_or("Invalid writer lane")?
            .lock()
            .unwrap();
        let id = self.seq.fetch_add(1, Ordering::Relaxed);
        let mut headers = headers.clone();
        headers.remove("authorization");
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
        loop {
            let v = ack
                .recv_timeout(Duration::from_secs(40))
                .map_err(|_| "controller did not acknowledge results")?;
            if v["id"] == id {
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
) {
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
            (tx, Mutex::new(rx))
        })
        .unzip();
    let (step_tx, steps) = sync::channel();
    let steps = Mutex::new(steps);
    config.local = Some(Arc::new(Pipe {
        seq: AtomicU64::new(1),
        ack,
    }));
    let stop = options.stop.clone();
    options.step_barrier = Some(Arc::new(move |group, index| {
        if group != "teardown" && stop.as_ref().is_some_and(|s| s.load(Ordering::Acquire)) {
            return;
        }
        let key = format!("{group}:{index}");
        println!("{}", json!({"type":"waiting","step":key}));
        while let Ok(next) = steps.lock().unwrap().recv() {
            if next == key || next == "stop" && group != "teardown" {
                break;
            }
        }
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
                        let _ = step_tx.send(step.to_owned());
                    }
                }
                action @ ("stop" | "pause" | "resume") => {
                    let _ = switch.apply(action, false);
                    if action == "stop" {
                        let _ = step_tx.send("stop".into());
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
}

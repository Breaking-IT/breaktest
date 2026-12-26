//! The same supervisor handles a listening generator, a dialling generator and
//! the controller's optional local participant. Only the controller owns the DB.
mod agent;
mod monitor;
pub(crate) use monitor::monitor_poll;
pub fn monitor_only(mut args: Args) -> ExitCode {
    args.monitor_only = true;
    args.monitoring = true;
    run(Some(args))
}
#[cfg(any(target_os = "linux", test))]
mod capacity;
pub(super) mod cli;
mod controller;
mod plan;
mod transport;
pub(super) mod worker;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    process::ExitCode,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
type Interfaces = std::collections::BTreeMap<String, Vec<std::net::IpAddr>>;

fn retain_sources(ips: &mut Vec<std::net::IpAddr>, interfaces: &Interfaces) {
    let mut available: HashSet<_> = interfaces.values().flatten().copied().collect();
    // A repeated address must not give it additional weight.
    ips.retain(|ip| available.remove(ip));
}

const GRACE: Duration = Duration::from_secs(30);
const MAX_PACKAGE: usize = 128 * 1024 * 1024;
const LOCAL: &str = "local";
// Protocol 1 peers without writerLanes use a single ordered source.
fn writer_lanes(meta: &Value) -> usize {
    meta["writerLanes"].as_u64().unwrap_or(1).clamp(1, 4) as usize
}
const CONTROLLER_PORT: u16 = 7357;
const GENERATOR_PORT: u16 = CONTROLLER_PORT;
fn default_listen(port: u16) -> String {
    format!("127.0.0.1:{port}")
}
fn secret() -> String {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).expect("system randomness");
    hex::encode(b)
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}

#[derive(clap::Args)]
pub struct Args {
    /// Also accept monitoring polls on this authenticated TLS listener.
    #[arg(long)]
    monitoring: bool,
    #[arg(skip)]
    monitor_only: bool,
    /// Listen address (default 127.0.0.1:7357). If 7357 is busy, try successive ports.
    /// Use 0.0.0.0:7357 to expose on all IPv4 interfaces.
    #[arg(long, conflicts_with = "connect")]
    listen: Option<String>,
    /// Dial the controller instead of listening.
    #[arg(long,conflicts_with_all=["cert","key","no_auth"])]
    connect: Option<String>,
    /// Stable name for this machine. Defaults to the IP used to reach the controller.
    #[arg(long, env = "BT_LOAD_GENERATOR_ID")]
    id: Option<String>,
    #[arg(long, env = "BT_LOAD_GENERATOR_LOCATION")]
    location: Option<String>,
    /// Shared bearer credential. Prefer the environment over shell history.
    #[arg(
        long,
        env = "BT_LOAD_GENERATOR_TOKEN",
        hide_env_values = true,
        conflicts_with = "no_auth"
    )]
    token: Option<String>,
    /// Allow anyone with network access to run test packages.
    #[arg(long)]
    no_auth: bool,
    /// PEM certificate chain for wss.
    #[arg(long, requires = "key")]
    cert: Option<String>,
    /// PEM private key for wss.
    #[arg(long, requires = "cert")]
    key: Option<String>,
    /// HTTP CONNECT proxy URL (optional Basic credentials).
    #[arg(
        long,
        requires = "connect",
        env = "BT_LOAD_GENERATOR_PROXY",
        hide_env_values = true
    )]
    proxy: Option<String>,
    /// Disable TLS peer verification for this controller connection only.
    #[arg(long, requires = "connect")]
    insecure: bool,
}
#[derive(Clone, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Network {
    #[serde(skip)]
    monitoring_ca: Option<String>,
    trusted_cert: String,
    fixed_port: bool,
    url: String,
    token: String,
    proxy: String,
    insecure: bool,
    cert: String,
    key: String,
}
#[derive(Clone)]
struct Packet {
    meta: Value,
    data: Arc<[u8]>,
}
impl From<Value> for Packet {
    fn from(meta: Value) -> Self {
        Self {
            meta,
            data: Arc::default(),
        }
    }
}
impl Packet {
    fn kind(&self) -> &str {
        self.meta["type"].as_str().unwrap_or("")
    }
}
// Only samples matching the current subscription can cross the link or
// reach Studio. Ignore queued batches after a selection change.
fn selected_rows(rows: &Value, series: &Option<bt_results::Series>) -> bool {
    let Some((kind, name, parent)) = series else {
        return false;
    };
    rows.as_array().is_some_and(|rows| {
        !rows.is_empty()
            && rows.iter().all(|row| {
                row["kind"] == *kind
                    && row["name"] == *name
                    && row["parent"].as_str() == parent.as_deref()
                    && row["points"].is_array()
            })
    })
}

type Link = mpsc::Sender<Packet>;
#[derive(Default, Clone)]
struct Addresses {
    traffic: Option<Arc<transport::Traffic>>,
    local: Option<std::net::IpAddr>,
    peer: Option<std::net::IpAddr>,
}
enum Event {
    Online(u64, Link, String, Addresses),
    Message(u64, Packet),
    Offline(u64),
    Input(Value),
    Exit,
    Worker(String, Packet),
    NetworkError(String, String),
}
type Bus = mpsc::Sender<Event>;
fn spawn_stdin(bus: Bus) {
    std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::stdin().lock().lines().map_while(|r| r.ok()) {
            if let Ok(v) = serde_json::from_str(&line)
                && bus.blocking_send(Event::Input(v)).is_err()
            {
                return;
            }
        }
        let _ = bus.blocking_send(Event::Exit);
    });
}
pub fn run(args: Option<Args>) -> ExitCode {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (bus, rx) = mpsc::channel(64);
    match rt.block_on(async {
        match args {
            Some(a) => agent::serve(a, bus, rx).await,
            None => controller::serve(bus, rx).await,
        }
    }) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => super::failed(e),
    }
}

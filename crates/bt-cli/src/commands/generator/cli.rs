//! One-shot distributed runs. Speak the same JSON protocol as Studio so that
//! packaging, allocation, barriers, reconnects and finalization have one owner.
use super::*;
use std::{io::BufRead, path::PathBuf, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, Command},
};
use url::Url;

#[derive(clap::Args)]
pub(crate) struct Fleet {
    /// Generator host[:port], ws(s):// URL or local. Repeat or comma-separate. Default port 7357.
    #[arg(long, value_delimiter = ',', value_name = "HOST")]
    lg: Vec<String>,
    /// JSON file containing generators, weights, optional flow assignments and CSV settings.
    #[arg(long, conflicts_with = "lg_config")]
    lg_file: Option<PathBuf>,
    /// Inline equivalent of --lg-file. Keep credentials in environment variables.
    #[arg(long, value_name = "JSON")]
    lg_config: Option<String>,
    /// Use saved Studio credentials and proxy/TLS settings for matching endpoints.
    #[arg(long)]
    lg_studio: bool,
    /// Shared bearer token. Prefer BT_LOAD_GENERATOR_TOKEN.
    #[arg(long)]
    lg_token: Option<String>,
    /// Use wss for addresses without a scheme.
    #[arg(long)]
    lg_tls: bool,
    /// Skip TLS certificate checks on generator connections.
    #[arg(long)]
    lg_insecure: bool,
    /// HTTP CONNECT proxy for connections to generators. Defaults to BT_LOAD_GENERATOR_PROXY.
    #[arg(long)]
    lg_proxy: Option<String>,
    /// Accept generators with --lg-listen[=HOST:PORT]. Requires a token. Defaults to loopback port 7357.
    #[arg(long,num_args=0..=1,require_equals=true,default_missing_value="127.0.0.1:7357")]
    lg_listen: Option<String>,
    /// Number of inbound generators required in addition to outbound connections.
    #[arg(long,requires="lg_listen",value_parser=clap::value_parser!(u32).range(1..))]
    lg_wait: Option<u32>,
    /// Maximum time to wait for all generators before starting (default 60s).
    #[arg(long,value_parser=bt_plan::duration::parse)]
    lg_timeout: Option<Duration>,
    /// Incoming bearer token when different from the shared token. Prefer BT_CONTROLLER_TOKEN.
    #[arg(long, requires = "lg_listen")]
    lg_listen_token: Option<String>,
    /// TLS certificate chain for incoming connections.
    #[arg(long,requires_all=["lg_listen","lg_key"])]
    lg_cert: Option<String>,
    /// TLS private key for incoming connections.
    #[arg(long,requires_all=["lg_listen","lg_cert"])]
    lg_key: Option<String>,
}
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Config {
    generators: Vec<Entry>,
    assign: HashMap<String, Vec<String>>,
    csv: HashMap<String, Csv>,
}
#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Csv {
    #[serde(default = "yes")]
    split: bool,
    #[serde(default)]
    shuffle: bool,
}
fn yes() -> bool {
    true
}
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
struct Entry {
    url: String,
    id: Option<String>,
    location: String,
    weight: Option<f64>,
    source_ips: Vec<std::net::IpAddr>,
    token: Option<String>,
    token_env: Option<String>,
    proxy: Option<String>,
    insecure: Option<bool>,
    tls: Option<bool>,
}
// Preserve standard WebSocket ports in existing --connect URLs.
pub(super) fn controller_endpoint(input: &str) -> Result<String> {
    if input.contains("://") {
        return Ok(input.to_owned());
    }
    endpoint(input, false)
}

pub(super) fn endpoint(input: &str, tls: bool) -> Result<String> {
    let s = input.trim();
    let scheme = if tls { "wss" } else { "ws" };
    let raw = if s.contains("://") {
        s.to_owned()
    } else if s.parse::<std::net::Ipv6Addr>().is_ok() {
        format!("{scheme}://[{s}]")
    } else {
        format!("{scheme}://{s}")
    };
    let mut url = Url::parse(&raw).map_err(|_| "Invalid generator URL")?;
    if !matches!(url.scheme(), "ws" | "wss")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || s.contains(['\\', ' '])
    {
        return Err(
            "Expected a generator hostname, IP or ws(s) URL without credentials or fragment".into(),
        );
    }
    // URL normalization removes explicit :80 and :443. Preserve them.
    let authority = raw
        .split_once("://")
        .unwrap()
        .1
        .split(['/', '?', '#'])
        .next()
        .unwrap();
    if authority.is_empty() || authority.ends_with(':') {
        return Err("Missing generator host or port".into());
    }
    if !authority.rsplit(']').next().unwrap().contains(':') {
        url.set_port(Some(GENERATOR_PORT))
            .map_err(|_| "Invalid generator port")?;
    }
    if url.port() == Some(0) {
        return Err("Invalid generator port".into());
    }
    Ok(url.into())
}
struct Selection {
    label: String,
    entry: Entry,
}
struct Setup {
    commands: Vec<Value>,
    selected: Vec<Selection>,
    incoming: usize,
    start: Value,
}
impl Fleet {
    pub fn enabled(&self) -> bool {
        !self.lg.is_empty()
            || self.lg_file.is_some()
            || self.lg_config.is_some()
            || self.lg_listen.is_some()
            || self.lg_token.is_some()
            || self.lg_proxy.is_some()
            || self.lg_studio
            || self.lg_timeout.is_some()
            || self.lg_tls
            || self.lg_insecure
    }
    fn setup(&self, mut start: Value) -> Result<Setup> {
        let mut cfg: Config = match (&self.lg_file, &self.lg_config) {
            (Some(file), _) => serde_json::from_slice(&std::fs::read(file)?)?,
            (_, Some(raw)) => serde_json::from_str(raw)?,
            _ => Config::default(),
        };
        cfg.generators.extend(self.lg.iter().map(|url| Entry {
            url: url.trim().into(),
            ..Default::default()
        }));
        let saved: Value = if self.lg_studio {
            let path = std::env::home_dir()
                .ok_or("Missing home directory")?
                .join(".bt/load-generators.json");
            serde_json::from_slice(
                &std::fs::read(path)
                    .map_err(|_| "Cannot read ~/.bt/load-generators.json for --lg-studio")?,
            )?
        } else {
            Value::Null
        };
        let shared = self
            .lg_token
            .clone()
            .or_else(|| std::env::var("BT_LOAD_GENERATOR_TOKEN").ok());
        let proxy_default = self
            .lg_proxy
            .clone()
            .or_else(|| std::env::var("BT_LOAD_GENERATOR_PROXY").ok());
        let mut commands = Vec::new();
        let mut selected = Vec::new();
        let mut urls = HashSet::new();
        let mut ids = HashSet::new();
        let mut named = 0;
        for (i, mut e) in cfg.generators.into_iter().enumerate() {
            if e.weight.is_some_and(|w| !w.is_finite() || w <= 0.) {
                return Err("Generator weights must be positive".into());
            }
            if e.url == LOCAL {
                if e.id.as_deref().is_some_and(|id| id != LOCAL) {
                    return Err("The local generator ID is local".into());
                }
                e.id = Some(LOCAL.into());
            }
            if let Some(id) = &e.id
                && (id.is_empty() || !ids.insert(id.clone()))
            {
                return Err("Generator IDs must be nonempty and distinct".into());
            }
            let label = match e.url.as_str() {
                LOCAL => LOCAL.into(),
                "incoming" => {
                    if e.id.is_none() || self.lg_listen.is_none() {
                        return Err("Named incoming generators require id and --lg-listen".into());
                    }
                    named += 1;
                    "incoming".into()
                }
                _ => {
                    let label = format!("lg-{}", i + 1);
                    let item = if self.lg_studio {
                        Some(
                            saved["outgoing"]
                                .as_array()
                                .and_then(|list| {
                                    list.iter().find(|item| {
                                        if let Some(label) = e.url.strip_prefix("studio:") {
                                            item["label"] == label
                                        } else {
                                            item["url"] == e.url
                                        }
                                    })
                                })
                                .ok_or("Generator not found in saved Studio settings")?,
                        )
                    } else {
                        None
                    };
                    let url = if let Some(item) = item {
                        // Honor the actual saved URL, including legacy defaults of 80/443.
                        let saved_url =
                            item["url"].as_str().ok_or("Missing saved generator URL")?;
                        endpoint(saved_url, false)?;
                        Url::parse(saved_url)?.to_string()
                    } else {
                        endpoint(&e.url, e.tls.unwrap_or(self.lg_tls))?
                    };
                    if !urls.insert(url.clone()) {
                        return Err("Duplicate generator URL".into());
                    }
                    let mut proxy = e
                        .proxy
                        .take()
                        .or_else(|| proxy_default.clone())
                        .unwrap_or_default();
                    let mut insecure = e.insecure.unwrap_or(self.lg_insecure);
                    if e.token.is_some() && e.token_env.is_some() {
                        return Err("Choose token or tokenEnv".into());
                    }
                    let token = if let Some(item) = item {
                        proxy = item["proxy"].as_str().unwrap_or_default().into();
                        insecure = item["insecure"] == true;
                        (if item["shared"] == true {
                            &saved["shared"]
                        } else {
                            &item["token"]
                        })
                        .as_str()
                        .unwrap_or_default()
                        .to_owned()
                    } else if let Some(var) = e.token_env.take() {
                        std::env::var(&var)
                            .map_err(|_| format!("Missing token environment variable {var}"))?
                    } else {
                        e.token
                            .take()
                            .or_else(|| shared.clone())
                            .unwrap_or_default()
                    };
                    if !proxy.is_empty()
                        && !Url::parse(&proxy)
                            .is_ok_and(|p| p.scheme() == "http" && p.host().is_some())
                    {
                        return Err("Expected an http:// proxy for generator connections".into());
                    }
                    commands.push(json!({
                        "type":"connect", "label":label, "url":url,
                        "token":token, "proxy":proxy, "insecure":insecure
                    }));
                    label
                }
            };
            selected.push(Selection { label, entry: e });
        }
        let mut incoming = 0;
        if let Some(address) = &self.lg_listen {
            incoming = self.lg_wait.map(|n| n as usize).unwrap_or(named.max(1));
            if incoming < named {
                return Err("--lg-wait is smaller than the named incoming selection".into());
            }
            let setting = |key: &str| {
                saved["incoming"][key]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            };
            let token = if self.lg_studio {
                setting("token")
            } else {
                self.lg_listen_token
                    .clone()
                    .or_else(|| std::env::var("BT_CONTROLLER_TOKEN").ok())
                    .or_else(|| shared.clone())
                    .unwrap_or_default()
            };
            if token.trim().is_empty() {
                return Err(
                    "--lg-listen requires BT_LOAD_GENERATOR_TOKEN or BT_CONTROLLER_TOKEN".into(),
                );
            }
            commands.insert(
                0,
                json!({
                    "type":"listen", "fixedPort":true, "label":"incoming", "url":address, "token":token,
                    "cert":self.lg_cert.clone().unwrap_or_else(||setting("cert")),
                    "key":self.lg_key.clone().unwrap_or_else(||setting("key"))
                }),
            );
        }
        if selected.is_empty() && incoming == 0 {
            return Err("Select generators with --lg, --lg-file or --lg-listen".into());
        }
        start["assign"] = json!(cfg.assign);
        start["csv"] = json!(cfg.csv);
        Ok(Setup {
            commands,
            selected,
            incoming,
            start,
        })
    }
}
impl Setup {
    // Match by controller connection, not a generator's self-reported name.
    fn ready(&mut self, items: &Value) -> Result<bool> {
        let peers = items.as_object().ok_or("Missing generator registry")?;
        if peers.len() < self.selected.len() {
            return Ok(false);
        }
        let by_label: HashMap<_, _> = peers
            .iter()
            .filter_map(|(id, p)| Some((p["connection"].as_str()?, id)))
            .collect();
        let mut targets = Vec::new();
        let mut named = 0;
        let mut selected_ids = HashSet::new();
        for s in &self.selected {
            let e = &s.entry;
            let id = if s.label == "incoming" {
                e.id.as_ref().filter(|id| {
                    peers
                        .get(*id)
                        .is_some_and(|p| p["connection"] == "incoming")
                })
            } else {
                by_label.get(s.label.as_str()).copied()
            };
            let Some(id) = id else { return Ok(false) };
            if e.id.as_ref().is_some_and(|expected| expected != id) {
                return Err(format!("Unexpected generator ID {id} for {}", s.label).into());
            }
            if peers[id]["busy"] == true {
                return Ok(false);
            }
            selected_ids.insert(id);
            if s.label == "incoming" {
                named += 1
            }
            targets.push(json!({"id":id,"weight":e.weight.unwrap_or(1.),"location":e.location,"sourceIps":e.source_ips}));
        }
        for (id, p) in peers {
            if named >= self.incoming {
                break;
            }
            if p["connection"] == "incoming" && p["busy"] != true && selected_ids.insert(id) {
                targets.push(json!({"id":id,"weight":1}));
                named += 1;
            }
        }
        if named < self.incoming {
            return Ok(false);
        }
        for id in self.start["assign"]
            .as_object()
            .unwrap()
            .values()
            .filter_map(Value::as_array)
            .flatten()
        {
            if !targets.iter().any(|t| t["id"] == *id) {
                return Err(format!("Assignment references unselected generator {id}").into());
            }
        }
        self.start["targets"] = json!(targets);
        Ok(true)
    }
}

async fn send(pipe: &mut ChildStdin, msg: &Value) -> Result<()> {
    let mut line = serde_json::to_vec(msg)?;
    line.push(b'\n');
    pipe.write_all(&line).await?;
    Ok(())
}
/// Use controller-aligned tick times so network jitter and buffered deliveries
/// don't shift the reporting windows. Each generator gets its own row.
#[derive(Default)]
struct ProgressRows {
    last_window: HashMap<String, u64>,
}

impl ProgressRows {
    fn due(&mut self, event: &Value, interval: Duration) -> bool {
        if event["type"] != "progress" {
            return true;
        }
        let (Some(id), Some(seconds)) = (
            event["item"]["id"].as_str(),
            event["tick"]["seconds"].as_f64(),
        ) else {
            return false;
        };
        let window = (seconds / interval.as_secs_f64()).floor() as u64;
        if window <= self.last_window.get(id).copied().unwrap_or(0) {
            return false;
        }
        self.last_window.insert(id.to_owned(), window);
        true
    }
}

fn display(event: &Value, quiet: bool, events: bool) {
    if events {
        println!("{event}");
        return;
    }
    let text = |key: &str| event[key].as_str().unwrap_or_default();
    match text("type") {
        "error" => eprintln!("{}", text("message")),
        "connectionError" => eprintln!("{}: {}", text("label"), text("message")),
        "configured" if event["listenAddress"].is_string() => {
            eprintln!("Controller listening on {}", text("listenAddress"))
        }
        "finished" => {
            let s = &event["summary"];
            println!(
                "{} · {} · {} requests · run {}",
                s["name"].as_str().unwrap_or_default(),
                s["status"].as_str().unwrap_or("failed"),
                s["totals"]["requests"]["count"],
                text("run")
            );
        }
        // A test can finish normally without monitoring, so always show its warnings.
        "monitorLog" if !quiet || !text("message").starts_with("[info]") => {
            eprintln!("{}", text("message"))
        }
        _ if quiet => {}
        "sourceIps" => eprintln!(
            "{}: source IPs accepted {}, rejected {}",
            text("generator"),
            event["accepted"],
            event["rejected"]
        ),
        "running" => eprintln!("Running on {}", event["workers"]),
        "stage" => eprintln!("{}", text("stage")),
        "reconnecting" | "degraded" | "recovered" => {
            eprintln!("{}: {}", text("generator"), text("type"))
        }
        "progress" if event.get("tick").is_some() => {
            let g = &event["item"];
            let d = &g["delivery"];
            eprint!(
                "{} · {} users · {} requests · {} errors",
                g["id"].as_str().unwrap_or_default(),
                g["users"],
                g["requests"],
                g["errors"]
            );
            if d.is_object() {
                eprint!(
                    " · queue {:.1}/{:.1} MiB · {} pending · ack {} ms · {} retries · {} reconnects",
                    d["queuedBytes"].as_f64().unwrap_or_default() / 1048576.,
                    d["limitBytes"].as_f64().unwrap_or_default() / 1048576.,
                    d["outstanding"],
                    d["ackMs"]
                        .as_f64()
                        .map_or_else(|| "—".into(), |v| format!("{v:.1}")),
                    d["retries"],
                    g["reconnects"]
                );
            }
            if let Some(rx) = g["wsRxBps"].as_f64() {
                eprint!(
                    " · WS in/out {:.1}/{:.1} KiB/s",
                    rx / 1024.,
                    g["wsTxBps"].as_f64().unwrap_or_default() / 1024.
                );
            }
            eprintln!();
        }
        _ => {}
    }
}
async fn interrupt() {
    #[cfg(unix)]
    if let Ok(mut term) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! {_=term.recv()=>{},_=tokio::signal::ctrl_c()=>{}}
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}
impl Fleet {
    pub fn run(
        self,
        start: Value,
        quiet: bool,
        interval: Option<Duration>,
        events: bool,
        control: bool,
    ) -> Result<Value> {
        let setup = self.setup(start)?;
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(drive(
                setup,
                self.lg_timeout.unwrap_or(Duration::from_secs(60)),
                quiet,
                interval,
                events,
                control,
            ))
    }
}
async fn drive(
    mut setup: Setup,
    wait: Duration,
    quiet: bool,
    interval: Option<Duration>,
    events: bool,
    control: bool,
) -> Result<Value> {
    let mut command = Command::new(std::env::current_exe()?);
    // Let the parent translate terminal interruption into a graceful stop.
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    command.creation_flags(0x00000200);
    let mut child = command
        .arg("controller")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .env_remove("BT_LOAD_GENERATOR_TOKEN")
        .env_remove("BT_CONTROLLER_TOKEN")
        .env_remove("BT_LOAD_GENERATOR_PROXY")
        .kill_on_drop(true)
        .spawn()?;
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut input = child.stdin.take().unwrap();
    // Read concurrently while configuring a large fleet, since both pipes are bounded.
    let commands = std::mem::take(&mut setup.commands);
    // A short CLI deadline can expire before the first dial attempt fails.
    let legacy_labels: Vec<String> = commands
        .iter()
        .filter(|cmd| {
            cmd["type"] == "connect" && cmd["url"].as_str().is_some_and(transport::legacy_port)
        })
        .filter_map(|cmd| cmd["label"].as_str().map(String::from))
        .collect();
    let configure = tokio::spawn(async move {
        for command in commands {
            send(&mut input, &command).await?;
        }
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(input)
    });
    let mut configure = configure;
    let mut pipe = None;
    let (tx, mut actions) = mpsc::channel(8);
    if control {
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(|r| r.ok()) {
                let action = line.trim();
                if matches!(action, "pause" | "resume" | "stop")
                    && tx.blocking_send(action.to_owned()).is_err()
                {
                    break;
                }
            }
        });
    } else {
        drop(tx)
    }
    let deadline = tokio::time::sleep(wait);
    tokio::pin!(deadline);
    let mut progress = ProgressRows::default();
    let mut started = false;
    let mut peers = json!({});
    if !quiet && !events {
        eprintln!("Waiting for generators (timeout {wait:?})…");
    }
    let signal = interrupt();
    tokio::pin!(signal);
    loop {
        tokio::select! {
            _ = &mut signal => {
                if !started {
                    return Err("Cancelled while waiting for load generators".into());
                }
                send(pipe.as_mut().unwrap(), &json!({"type":"stop"})).await?;
                signal.set(interrupt());
            }
            Some(action) = actions.recv() => {
                if started {
                    send(pipe.as_mut().unwrap(), &json!({"type":action})).await?;
                } else if action == "stop" {
                    return Err("Cancelled while waiting for load generators".into());
                }
            }
            _ = &mut deadline, if !started => {
                let missing_legacy = legacy_labels.iter().any(|label| {
                    !peers.as_object().is_some_and(|items| items.values().any(|peer| peer["connection"] == *label))
                });
                let mut message = format!("Timed out waiting for the selected load generators after {wait:?}.");
                if missing_legacy {
                    message.push(' ');
                    message.push_str(transport::PORT_HINT);
                }
                return Err(message.into());
            }
            result = &mut configure, if pipe.is_none() => pipe = Some(result??),
            line = lines.next_line() => {
                let line = line?.ok_or("Distributed controller exited unexpectedly")?;
                let event: Value = serde_json::from_str(&line)?;
                let command_failed = matches!(event["type"].as_str(), Some("error" | "connectionError"))
                    && matches!(event["command"].as_str(), Some("listen" | "connect" | "start"));
                if events || (!command_failed && interval.is_none_or(|period| progress.due(&event, period))) {
                    display(&event, quiet, events);
                }
                match event["type"].as_str().unwrap_or_default() {
                    "generators" if !started => peers = event["items"].clone(),
                    // A rejected hello is a peer problem, not a failed CLI command.
                    _ if command_failed => {
                        return Err(event["message"].as_str().unwrap_or("Controller error").to_owned().into());
                    }
                    "finished" => {
                        drop(pipe);
                        // Drain the stream before waiting, even for large registries.
                        while lines.next_line().await?.is_some() {}
                        if !child.wait().await?.success() || !event["summary"].is_object() {
                            return Err("Failed to finalize distributed run".into());
                        }
                        return Ok(event["summary"].clone());
                    }
                    _ => {}
                }
            }
        }
        if !started
            && let Some(input) = pipe.as_mut()
            && setup.ready(&peers)?
        {
            // An action may have arrived in the same poll as the last hello.
            // Discard pre-start pause/resume and give cancellation priority.
            while let Ok(action) = actions.try_recv() {
                if action == "stop" {
                    return Err("Cancelled while waiting for load generators".into());
                }
            }
            if !events {
                for target in setup.start["targets"].as_array().unwrap() {
                    let id = target["id"].as_str().unwrap();
                    if let Some(version) = peers[id]["version"].as_str()
                        && version != bt_plan::VERSION
                    {
                        eprintln!(
                            "Warning: generator {id} runs bt {version}, controller runs bt {}",
                            bt_plan::VERSION
                        );
                    }
                }
            }
            send(input, &setup.start).await?;
            started = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distributed_progress_interval_is_per_generator_and_only_filters_ticks() {
        let mut rows = ProgressRows::default();
        let period = Duration::from_secs(10);
        let tick = |id: &str, seconds: f64| json!({"type":"progress","item":{"id":id},"tick":{"seconds":seconds}});
        assert!(!rows.due(&tick("A", 9.9), period));
        assert!(rows.due(&tick("A", 10.0), period));
        assert!(rows.due(&tick("B", 10.1), period));
        assert!(!rows.due(&tick("A", 19.9), period));
        assert!(rows.due(&tick("A", 20.1), period));
        assert!(!rows.due(&tick("A", 12.0), period));
        assert!(rows.due(&tick("B", 35.0), period));
        for kind in ["stage", "error", "reconnecting", "finished"] {
            assert!(rows.due(&json!({"type":kind}), period));
        }
    }

    #[test]
    fn listener_does_not_consume_the_project() {
        #[derive(clap::Parser)]
        struct Args {
            #[command(flatten)]
            fleet: Fleet,
            project: String,
        }
        use clap::Parser;
        for (flag, expected) in [
            ("--lg-listen", "127.0.0.1:7357"),
            ("--lg-listen=localhost:9000", "localhost:9000"),
        ] {
            let args = Args::try_parse_from(["bt", flag, "myproj"]).unwrap();
            assert_eq!(args.project, "myproj");
            assert_eq!(args.fleet.lg_listen.as_deref(), Some(expected));
        }
    }

    #[test]
    fn reverse_connection_preserves_standard_websocket_ports() {
        for url in ["wss://host/path", "ws://host"] {
            assert_eq!(controller_endpoint(url).unwrap(), url);
        }
        assert_eq!(controller_endpoint("host").unwrap(), "ws://host:7357/");
    }

    #[test]
    fn selected_generators_must_be_idle() {
        for label in ["incoming", "lg-1"] {
            let mut setup = Setup {
                commands: vec![],
                selected: vec![Selection {
                    label: label.into(),
                    entry: Entry {
                        id: Some("A".into()),
                        ..Default::default()
                    },
                }],
                incoming: usize::from(label == "incoming"),
                start: json!({"assign": {}}),
            };
            let mut peers = json!({"A":{"connection":label, "busy":true}});
            assert!(!setup.ready(&peers).unwrap());
            peers["A"]["busy"] = json!(false);
            assert!(setup.ready(&peers).unwrap());
        }
    }

    #[test]
    fn address_defaults_and_explicit_ports() {
        for (input, tls, want) in [
            ("worker", false, "ws://worker:7357/"),
            ("127.0.0.1", true, "wss://127.0.0.1:7357/"),
            ("::1", false, "ws://[::1]:7357/"),
            ("wss://worker/path", false, "wss://worker:7357/path"),
            ("ws://worker:7358", true, "ws://worker:7358/"),
            ("wss://[::1]:443", false, "wss://[::1]/"),
            ("worker:80", false, "ws://worker/"),
        ] {
            assert_eq!(endpoint(input, tls).unwrap(), want);
        }
        for input in [
            "",
            "ws://",
            "http://host",
            "worker:0",
            "host:65536",
            "user:pass@host",
            "host#fragment",
        ] {
            assert!(endpoint(input, false).is_err(), "{input}");
        }
    }
}

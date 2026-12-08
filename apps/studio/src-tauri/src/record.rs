//! Recording through `bt_recorder::proxy` from the import wizard: start, transaction markers,
//! stop. The recording is written as a HAR file and continues through the HAR import steps.

use bt_recorder::proxy::{Authority, ProxyOptions};
use serde::Serialize;
use std::sync::{Arc, Mutex};
use tauri::State;

#[derive(Default)]
pub struct Recorder {
    active: Mutex<Option<bt_recorder::proxy::Recording>>,
    prepared: Mutex<Option<Prepared>>,
}

/// The authority opened for one wizard's setup, and the settings it was opened with.
struct Prepared {
    setup: String,
    ca_dir: std::path::PathBuf,
    ca_days: u16,
    authority: Arc<Authority>,
}

impl Prepared {
    fn matches(&self, setup: &str, options: &ProxyOptions) -> bool {
        self.setup == setup && self.ca_dir == options.ca_dir && self.ca_days == options.ca_days
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Started {
    /// Bound listener address and port.
    address: String,
    /// The certificate authority to trust.
    ca_path: String,
}

fn hosts(list: &str) -> Vec<String> {
    list.split([',', ' ', '\n'])
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .map(str::to_owned)
        .collect()
}

fn options(
    port: u16,
    ca_dir: Option<String>,
    ca_days: Option<u16>,
) -> Result<ProxyOptions, String> {
    let mut options = ProxyOptions::new(port);
    if let Some(dir) = ca_dir.filter(|dir| !dir.is_empty()) {
        let path = std::path::PathBuf::from(dir);
        if !path.is_absolute() {
            return Err("Choose an absolute recording certificate folder".into());
        }
        options.ca_dir = path;
    }
    if let Some(days) = ca_days {
        options.ca_days = days;
    }
    Ok(options)
}

fn open_certificate_folder(path: &std::path::Path) -> Result<(), String> {
    let folder = path.parent().ok_or("Certificate folder is unavailable")?;
    super::open_external(folder.as_os_str())
}

#[tauri::command(async)]
pub fn record_prepare_certificate(
    state: State<Recorder>,
    setup: String,
    ca_dir: Option<String>,
    ca_days: Option<u16>,
) -> Result<String, String> {
    let options = options(0, ca_dir, ca_days)?;
    let mut prepared = state.prepared.lock().map_err(|e| e.to_string())?;
    // Prepared again when the certificate settings changed since: the folder opened must be the
    // one the recording will sign with.
    if prepared
        .as_ref()
        .is_none_or(|p| !p.matches(&setup, &options) || p.authority.expired())
    {
        let authority = Arc::new(Authority::load_or_create(&options.ca_dir, options.ca_days)?);
        *prepared = Some(Prepared {
            setup,
            ca_dir: options.ca_dir,
            ca_days: options.ca_days,
            authority,
        });
    }
    let path = prepared.as_ref().unwrap().authority.cert_path().to_owned();
    drop(prepared);
    open_certificate_folder(&path)?;
    Ok(path.display().to_string())
}

#[derive(Serialize)]
pub struct RecorderInterface {
    name: String,
    address: std::net::Ipv4Addr,
}

#[tauri::command(async)]
pub fn record_interfaces() -> Result<Vec<RecorderInterface>, String> {
    let networks = sysinfo::Networks::new_with_refreshed_list().map_err(|e| e.to_string())?;
    let mut interfaces = Vec::new();
    for (name, network) in &networks {
        for ip in network.ip_networks() {
            if let std::net::IpAddr::V4(address) = ip.addr {
                interfaces.push(RecorderInterface {
                    name: name.to_string_lossy().into_owned(),
                    address,
                });
            }
        }
    }
    interfaces.sort_by(|a, b| (a.address, &a.name).cmp(&(b.address, &b.name)));
    interfaces.dedup_by_key(|i| i.address);
    Ok(interfaces)
}

#[tauri::command]
pub fn record_start(
    state: State<Recorder>,
    port: u16,
    listen_address: Option<std::net::Ipv4Addr>,
    include: String,
    exclude: String,
    setup: Option<String>,
    ca_dir: Option<String>,
    ca_days: Option<u16>,
) -> Result<Started, String> {
    let mut current = state.active.lock().map_err(|e| e.to_string())?;
    if current.is_some() {
        return Err("A recording is already running".into());
    }
    let mut options = options(port, ca_dir, ca_days)?;
    if let Some(address) = listen_address {
        options.listen_address = address;
    }
    options.monitor_requests = true;
    options.include = hosts(&include);
    options.exclude = hosts(&exclude);
    let mut prepared = state.prepared.lock().map_err(|e| e.to_string())?;
    let authority = match setup {
        Some(setup) => Some(prepared.as_ref().filter(|p| p.matches(&setup, &options))
            .ok_or("The certificate settings changed, or this certificate is no longer prepared. Open the certificate folder again before starting")?
            .authority.clone()),
        None => None,
    };
    let recording = bt_recorder::proxy::start_with_authority(options, authority)?;
    prepared.take();
    let started = Started {
        address: recording.address.to_string(),
        ca_path: recording.ca_path().display().to_string(),
    };
    *current = Some(recording);
    Ok(started)
}

#[tauri::command(async)]
pub fn record_open_certificate(state: State<Recorder>) -> Result<(), String> {
    let current = state.active.lock().map_err(|e| e.to_string())?;
    let path = current
        .as_ref()
        .ok_or("No recording is running")?
        .ca_path()
        .to_owned();
    drop(current);
    open_certificate_folder(&path)
}

/// Starts a transaction: requests from now on belong to it.
#[tauri::command]
pub fn record_mark(state: State<Recorder>, name: String) -> Result<(), String> {
    state
        .active
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .ok_or("No recording is running")?
        .mark(&name);
    Ok(())
}

#[tauri::command(async)]
pub fn record_request_detail(
    state: State<Recorder>,
    id: usize,
    revision: Option<usize>,
) -> Result<Option<serde_json::Value>, String> {
    state
        .active
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .ok_or("Recording has ended")?
        .request_detail(id, revision)
}

/// Live request changes since the caller's last poll.
#[tauri::command]
pub fn record_status(
    state: State<Recorder>,
    cursor: usize,
) -> Result<Vec<bt_recorder::proxy::RequestUpdate>, String> {
    Ok(state
        .active
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .map(|r| r.request_updates(cursor))
        .unwrap_or_default())
}

/// Stops and writes the recording to `~/.bt/recordings/recording-<time>.har`; returns its path.
#[tauri::command]
pub fn record_stop(state: State<Recorder>) -> Result<String, String> {
    let recording = state
        .active
        .lock()
        .map_err(|e| e.to_string())?
        .take()
        .ok_or("No recording is running")?;
    let text = recording.stop();
    let dir = bt_recorder::proxy::default_ca_dir()
        .parent()
        .map(|p| p.join("recordings"))
        .unwrap_or_else(|| "recordings".into());
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = dir.join(format!("recording-{stamp}.har"));
    std::fs::write(&path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(path.display().to_string())
}

/// Stops without keeping anything.
#[tauri::command]
pub fn record_cancel(state: State<Recorder>, setup: Option<String>) -> Result<(), String> {
    if let Some(setup) = setup {
        let mut prepared = state.prepared.lock().map_err(|e| e.to_string())?;
        if prepared.as_ref().is_some_and(|p| p.setup == setup) {
            prepared.take();
        }
        return Ok(());
    }
    if let Some(recording) = state.active.lock().map_err(|e| e.to_string())?.take() {
        recording.stop();
    }
    Ok(())
}

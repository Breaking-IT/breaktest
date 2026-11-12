//! Recording through `bt_recorder::proxy` from the import wizard: start, transaction markers,
//! stop. The recording is written as a HAR file and continues through the HAR import steps.

use serde::Serialize;
use std::sync::Mutex;
use tauri::State;

#[derive(Default)]
pub struct Recorder(Mutex<Option<bt_recorder::proxy::Recording>>);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Started {
    /// `127.0.0.1:<port>`: the browser's HTTP and HTTPS proxy.
    address: String,
    /// The certificate authority to trust.
    ca_path: String,
}

fn hosts(list: &str) -> Vec<String> {
    list.split([',', ' ', '\n']).map(str::trim).filter(|h| !h.is_empty()).map(str::to_owned).collect()
}

#[tauri::command]
pub fn record_start(state: State<Recorder>, port: u16, include: String, exclude: String) -> Result<Started, String> {
    let mut current = state.0.lock().map_err(|e| e.to_string())?;
    if current.is_some() {
        return Err("A recording is already running".into());
    }
    let mut options = bt_recorder::proxy::ProxyOptions::new(port);
    options.include = hosts(&include);
    options.exclude = hosts(&exclude);
    let recording = bt_recorder::proxy::start(options)?;
    let started = Started { address: recording.address.to_string(), ca_path: recording.ca_path().display().to_string() };
    *current = Some(recording);
    Ok(started)
}

/// Starts a transaction: requests from now on belong to it.
#[tauri::command]
pub fn record_mark(state: State<Recorder>, name: String) -> Result<(), String> {
    state.0.lock().map_err(|e| e.to_string())?.as_ref().ok_or("No recording is running")?.mark(&name);
    Ok(())
}

/// Requests recorded so far.
#[tauri::command]
pub fn record_status(state: State<Recorder>) -> Result<usize, String> {
    Ok(state.0.lock().map_err(|e| e.to_string())?.as_ref().map(|r| r.requests()).unwrap_or(0))
}

/// Stops and writes the recording to `~/.bt/recordings/recording-<time>.har`; returns its path.
#[tauri::command]
pub fn record_stop(state: State<Recorder>) -> Result<String, String> {
    let recording = state.0.lock().map_err(|e| e.to_string())?.take().ok_or("No recording is running")?;
    let text = recording.stop();
    let dir = bt_recorder::proxy::default_ca_dir().parent().map(|p| p.join("recordings")).unwrap_or_else(|| "recordings".into());
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let path = dir.join(format!("recording-{stamp}.har"));
    std::fs::write(&path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(path.display().to_string())
}

/// Stops without keeping anything.
#[tauri::command]
pub fn record_cancel(state: State<Recorder>) -> Result<(), String> {
    if let Some(recording) = state.0.lock().map_err(|e| e.to_string())?.take() {
        recording.stop();
    }
    Ok(())
}

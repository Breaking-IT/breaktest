//! BreakTest Studio: the desktop shell.
//!
//! Plans are parsed and checked here, in process, so the editor gets feedback without a
//! round trip. Running load is left to the `bt` engine, started as a separate process whose
//! events are passed on to the window: the interface can never take CPU from the load.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde::Serialize;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Serialize)]
struct Checked {
    name: Option<String>,
    diagnostics: Vec<bt_plan::Diagnostic>,
    outline: Vec<bt_plan::outline::Node>,
    /// Scenario ids, with whether each is enabled.
    scenarios: Vec<(String, bool)>,
}

fn checked(loaded: bt_plan::Loaded) -> Checked {
    Checked {
        name: loaded.plan.as_ref().map(|p| p.name.clone()),
        outline: bt_plan::outline::outline(&loaded),
        scenarios: loaded.plan.as_ref().map(|p| p.scenarios.iter().map(|(id, s)| (id.clone(), s.enabled)).collect()).unwrap_or_default(),
        diagnostics: loaded.diagnostics,
    }
}

#[derive(Serialize)]
struct Opened {
    path: String,
    text: String,
    checked: Checked,
}

#[tauri::command]
fn open_plan(path: String) -> Result<Opened, String> {
    let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let checked = checked(bt_plan::check_text(Path::new(&path), &text));
    Ok(Opened { path, text, checked })
}

/// Checks the text in the editor, saved or not.
#[tauri::command]
fn check_text(path: String, text: String) -> Checked {
    checked(bt_plan::check_text(Path::new(&path), &text))
}

#[tauri::command]
fn save_plan(path: String, text: String) -> Result<(), String> {
    std::fs::write(&path, text).map_err(|e| format!("cannot save {path}: {e}"))
}

/// The plan given on the command line, if any.
#[tauri::command]
fn initial_path() -> Option<String> {
    std::env::args().skip(1).find(|a| !a.starts_with('-')).and_then(|a| std::fs::canonicalize(a).ok()).map(|p| p.to_string_lossy().into_owned())
}

/// Lets the interface write to this program's error output: start-up progress and failures
/// that would otherwise only show as a blank window.
#[tauri::command]
fn note(message: String) {
    eprintln!("[interface] {message}");
}

#[derive(Default)]
struct Running(Mutex<Option<Child>>);

/// Finds the engine: `BT_BIN`, next to this program, in a Cargo target directory above it,
/// or on the PATH.
fn engine() -> PathBuf {
    if let Ok(path) = std::env::var("BT_BIN") {
        return PathBuf::from(path);
    }
    let name = if cfg!(windows) { "bt.exe" } else { "bt" };
    if let Ok(exe) = std::env::current_exe() {
        for dir in exe.ancestors().skip(1).take(6) {
            for candidate in [dir.join(name), dir.join("target/release").join(name), dir.join("target/debug").join(name)] {
                if candidate.is_file() {
                    return candidate;
                }
            }
        }
    }
    PathBuf::from(name)
}

#[tauri::command]
fn start(app: AppHandle, running: State<Running>, path: String, scenario: Option<String>, validate: bool, insecure: bool) -> Result<(), String> {
    let mut slot = running.0.lock().unwrap();
    if let Some(child) = slot.as_mut() {
        if child.try_wait().ok().flatten().is_none() {
            return Err("a run is already in progress".into());
        }
    }
    let engine = engine();
    let mut command = Command::new(&engine);
    command.arg(if validate { "validate" } else { "run" }).arg(&path).arg("--events");
    if let Some(scenario) = scenario {
        command.args(["--scenario", &scenario]);
    }
    if insecure {
        command.arg("--insecure");
    }
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("cannot start the engine ({}): {e}", engine.display()))?;
    let stdout = child.stdout.take().expect("stdout");
    let stderr = child.stderr.take().expect("stderr");
    *slot = Some(child);

    let events = app.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(event) = serde_json::from_str::<serde_json::Value>(&line) {
                let _ = events.emit("bt-event", event);
            }
        }
        // Standard output closing means the engine is done.
        let state = events.state::<Running>();
        let code = state.0.lock().unwrap().as_mut().and_then(|child| child.wait().ok()).and_then(|status| status.code());
        let _ = events.emit("bt-exit", code);
    });
    let logs = app;
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            let _ = logs.emit("bt-log", line);
        }
    });
    Ok(())
}

#[tauri::command]
fn stop(running: State<Running>) {
    if let Some(child) = running.0.lock().unwrap().as_mut() {
        let _ = child.kill();
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Running::default())
        .on_page_load(|webview, payload| eprintln!("[page] {:?} {}", payload.event(), webview.url().map(|u| u.to_string()).unwrap_or_default()))
        .invoke_handler(tauri::generate_handler![open_plan, check_text, save_plan, initial_path, start, stop, note])
        .run(tauri::generate_context!())
        .expect("the Studio could not start");
}

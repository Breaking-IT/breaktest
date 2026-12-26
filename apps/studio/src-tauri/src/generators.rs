//! Own the coordinator for the lifetime of a Studio window, not of a single run.
use crate::run_journal::Journals;
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    sync::Mutex,
};
use tauri::{AppHandle, Emitter, Manager, State};
#[derive(Default)]
pub struct Controller(Mutex<Option<Child>>);

#[tauri::command]
pub fn generator_command(
    app: AppHandle,
    state: State<Controller>,
    message: Value,
) -> Result<(), String> {
    let handle = app.clone();
    let journals = handle.state::<Journals>();
    let mut guard = state.0.lock().map_err(|e| e.to_string())?;
    if let Some(child) = guard.as_mut()
        && child.try_wait().map_err(|e| e.to_string())?.is_some()
    {
        *guard = None
    }
    if guard.is_none() {
        let mut command = Command::new(crate::engine());
        crate::engine::without_console(&mut command);
        crate::agents::offer_node(&mut command);
        let mut child = command
            .arg("controller")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let stdout = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(mut value) = serde_json::from_str::<Value>(&line) {
                    let journal = &app.state::<Journals>().distributed;
                    journal.event(&mut value);
                    if value["type"] == "finished"
                        || (value["type"] == "error"
                            && value["command"] == "start"
                            && !journal.prepared())
                    {
                        journal.end();
                    }
                    let _ = app.emit_to("main", "generator-event", value);
                }
            }
            app.state::<Journals>().distributed.end();
            let _ = app.emit_to(
                "main",
                "generator-event",
                serde_json::json!({"type":"exit"}),
            );
        });
        *guard = Some(child);
    }
    if message["type"] == "start" {
        // An interface that reloads during the run finds it again (`run_attach`).
        let text = |key: &str| message[key].as_str().unwrap_or_default();
        journals.distributed.begin(
            text("path"),
            text("test"),
            text("name"),
            text("description"),
        );
    }
    let pipe = guard.as_mut().unwrap().stdin.as_mut().unwrap();
    writeln!(pipe, "{message}").map_err(|e| {
        if !journals.distributed.prepared() {
            journals.distributed.end();
        }
        e.to_string()
    })
}

/// Credentials are private to the user. Never include these in project settings.
#[tauri::command]
pub fn generator_settings(settings: Option<Value>) -> Result<Value, String> {
    let dir = std::env::home_dir()
        .ok_or("Missing home directory")?
        .join(".bt");
    let path = dir.join("load-generators.json");
    if let Some(v) = settings {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mut tmp = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
        serde_json::to_writer_pretty(tmp.as_file_mut(), &v).map_err(|e| e.to_string())?;
        tmp.as_file().sync_all().map_err(|e| e.to_string())?;
        tmp.persist(&path).map_err(|e| e.to_string())?;
        return Ok(v);
    }
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
        Err(e) => Err(e.to_string()),
    }
}

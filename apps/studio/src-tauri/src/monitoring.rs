use super::*;
use serde_json::Value;

#[tauri::command]
pub async fn monitoring_read(
    path: String,
    id: String,
    streams: Vec<String>,
    overview_seconds: Option<i64>,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if streams.len() > 256 {
            return Err("Too many monitoring streams for one chart".into());
        }
        let mut snapshot = bt_results::monitoring::chart(
            &bt_results::directory(Path::new(&path)),
            &id,
            &streams,
            overview_seconds,
        )?;
        // Keep large unsigned counters exact until the client computes changes.
        if let Some(data) = snapshot.get_mut("data").and_then(Value::as_object_mut) {
            for (table, rows) in data {
                if !table.starts_with("linux_") {
                    continue;
                }
                for row in rows.as_array_mut().into_iter().flatten() {
                    for value in row.as_array_mut().into_iter().flatten().skip(2) {
                        if let Some(n) = value.as_u64() {
                            *value = Value::String(n.to_string())
                        }
                    }
                }
            }
        }
        Ok(snapshot)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command(async)]
pub fn monitoring_settings(
    path: String,
    expected: Option<String>,
    text: Option<String>,
) -> Result<String, String> {
    let root = bt_results::directory(Path::new(&path));
    let config = root
        .parent()
        .ok_or("Missing project")?
        .join("monitoring.json");
    if config.is_symlink() {
        return Err("Refusing linked monitoring settings".into());
    }
    if let Some(text) = text {
        let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        if !v["configurations"].is_object() || !v["tests"].is_object() {
            return Err("Expected configurations and tests".into());
        }
        if expected.is_none() {
            let mut f = std::fs::File::create_new(&config).map_err(|e| e.to_string())?;
            f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
        } else {
            save_plan(config.to_string_lossy().into_owned(), text, expected)?
        }
    }
    match std::fs::read_to_string(config) {
        Ok(v) => Ok(v),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e.to_string()),
    }
}

#[tauri::command]
pub async fn monitoring_setup(path: String, action: String, input: Value) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut cmd = Command::new(engine());
        engine::without_console(&mut cmd);
        let mut child = cmd
            .arg("monitoring-setup")
            .arg(path)
            .arg("--action")
            .arg(action)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let write = serde_json::to_writer(
            child.stdin.take().ok_or("Missing monitoring input")?,
            &input,
        );
        let output = child.wait_with_output().map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
        }
        write.map_err(|e| e.to_string())?;
        serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn monitoring_import_perfmon(
    path: String,
    id: String,
    offset: Option<i32>,
) -> Result<Option<Value>, String> {
    let extensions = ["csv", "tsv", "blg"];
    let Some(files) = rfd::AsyncFileDialog::new()
        .set_title("Import PerfMon logs into this result")
        .add_filter("PerfMon logs", &extensions)
        .pick_files()
        .await
    else {
        return Ok(None);
    };
    let files = files
        .into_iter()
        .map(|f| f.path().to_owned())
        .collect::<Vec<_>>();
    tauri::async_runtime::spawn_blocking(move || {
        bt_results::monitoring::import_perfmon(
            &bt_results::directory(Path::new(&path)),
            &id,
            &files,
            offset,
        )
        .map(Some)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The main server metrics of a saved run, without their readings.
#[tauri::command]
pub async fn monitoring_servers(
    path: String,
    id: String,
) -> Result<Vec<bt_results::monitoring::ServerSeries>, String> {
    tauri::async_runtime::spawn_blocking(move || measured(&path, &id))
        .await
        .map_err(|e| e.to_string())?
}

/// Judges a saved run by these limits, as `bt run` does at the end of a test.
#[tauri::command]
pub async fn monitoring_limits(
    path: String,
    id: String,
    limits: Vec<Value>,
) -> Result<Vec<Value>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        // A machine that this run did not monitor has no data. Its name can still be right.
        let machines = limits
            .iter()
            .filter_map(|l| l["machine"].as_str().map(str::to_owned))
            .collect();
        Ok(bt_results::monitoring::limits::evaluate(
            &limits,
            Some(&machines),
            &machines,
            &measured(&path, &id)?,
        ))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn measured(path: &str, id: &str) -> Result<Vec<bt_results::monitoring::ServerSeries>, String> {
    let root = bt_results::directory(Path::new(path));
    let mut servers = bt_results::monitoring::servers(&root, id, None)?;
    servers.iter_mut().for_each(|s| s.points.clear());
    Ok(servers)
}

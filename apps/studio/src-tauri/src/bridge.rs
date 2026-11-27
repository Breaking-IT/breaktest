//! Authenticated local bridge: the chat agent's MCP server reads Studio's state (the open
//! project, its unsaved text) and hands it the validations it runs, for the Results panel.
#[path = "agent_chat.rs"]
pub mod chat;

use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::{AppHandle, Emitter, State};

const MAX: u64 = 8 * 1024 * 1024;
/// A snapshot holds the unsaved text of every changed file.
const MAX_REPLY: u64 = 16 * 1024 * 1024;
#[derive(Default)]
struct Inner {
    snapshot: Value,
    chats: BTreeMap<String, chat::Chat>,
    discovery: Option<PathBuf>,
    token: String,
    port: u16,
}
#[derive(Clone, Default)]
pub struct Bridge(Arc<Mutex<Inner>>);
fn private_dir(path: &Path) -> Result<(), String> {
    if let Ok(meta) = fs::symlink_metadata(path)
        && (meta.file_type().is_symlink() || !meta.is_dir())
    {
        return Err("Bridge folder must be a real directory".into());
    }
    fs::create_dir_all(path).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    let ignore = path.join(".gitignore");
    if !ignore.exists() {
        private_file(&ignore, b"*\n")?;
    }
    Ok(())
}
fn private_file(path: &Path, text: &[u8]) -> Result<(), String> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|e| e.to_string())?;
    file.write_all(text).map_err(|e| e.to_string())
}
fn remove_owned_discovery(path: &Path, token: &str) {
    let owned = fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .is_some_and(|value| value["token"].as_str() == Some(token));
    if owned {
        let _ = fs::remove_file(path);
    }
}
fn request(inner: &mut Inner, value: &Value) -> Result<Value, String> {
    if value["token"].as_str() != Some(&inner.token) {
        return Err("Unauthorized".into());
    }
    if inner.snapshot.is_null() {
        return Err("No saved project is open in Studio".into());
    }
    let params = &value["params"];
    match value["method"].as_str().unwrap_or("") {
        "snapshot" => Ok(inner.snapshot.clone()),
        "validation" => {
            if params["path"] != inner.snapshot["path"] {
                return Err("Validation belongs to another project".into());
            }
            inner.snapshot["agentValidation"] = params["result"].clone();
            Ok(json!({"status":"validation","path":params["path"],"result":params["result"]}))
        }
        _ => Err("Unknown bridge method".into()),
    }
}
fn connection(mut stream: TcpStream, state: &Bridge, app: &AppHandle) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let mut line = String::new();
    let read = BufReader::new(&stream).take(MAX + 1).read_line(&mut line);
    let result = if read.is_err() || line.len() as u64 > MAX || !line.ends_with('\n') {
        Err("Invalid or oversized request".into())
    } else {
        serde_json::from_str::<Value>(&line)
            .map_err(|e| e.to_string())
            .and_then(|v| request(&mut state.0.lock().unwrap(), &v))
    };
    if let Ok(validation) = &result
        && validation["status"] == "validation"
    {
        let _ = app.emit("bt-agent-validation", validation);
    }
    let response = match result {
        Ok(result) => json!({"result":result}),
        Err(error) => json!({"error":error}),
    };
    let _ = writeln!(stream, "{response}");
}
impl Bridge {
    pub fn cleanup(&self) {
        if let Ok(mut inner) = self.0.lock() {
            for chat in inner.chats.values_mut() {
                chat.stop();
            }
            if let Some(path) = inner.discovery.take() {
                remove_owned_discovery(&path, &inner.token);
            }
        }
    }
    pub fn start(&self, app: AppHandle) -> Result<(), String> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        {
            let mut inner = self.0.lock().unwrap();
            inner.port = listener.local_addr().map_err(|e| e.to_string())?.port();
            inner.token = format!("{}{}", uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        }
        let state = self.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                connection(stream, &state, &app);
            }
        });
        Ok(())
    }
}
/// The state of the Studio that runs with the project of `plan` open, read over its bridge as
/// the agent's MCP server reads it: a restarted Studio takes over the unsaved text of the
/// window it replaces. `None` when no Studio published the project.
pub fn running_snapshot(plan: &Path) -> Result<Option<Value>, String> {
    let err = |e: std::io::Error| e.to_string();
    let plan = bt_plan::load::resolve(plan).canonicalize().map_err(err)?;
    let root = plan.parent().ok_or("Missing project folder")?;
    let discovery = root.join(".bt/studio.json");
    if !discovery.exists() {
        return Ok(None);
    }
    // The project's own file, not a link out of its folder.
    let discovery = discovery.canonicalize().map_err(err)?;
    if !discovery.starts_with(root) {
        return Err("Studio discovery is outside the project folder".into());
    }
    let meta = fs::metadata(&discovery).map_err(err)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err("Studio discovery must be readable only by its owner".into());
        }
    }
    if meta.len() > MAX {
        return Err("Studio discovery is too large".into());
    }
    let found: Value = serde_json::from_str(&fs::read_to_string(&discovery).map_err(err)?)
        .map_err(|e| e.to_string())?;
    let port = found["port"]
        .as_u64()
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port > 0)
        .ok_or("Invalid Studio port")?;
    let token = found["token"].as_str().ok_or("Missing Studio token")?;
    let mut stream = TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_secs(2),
    )
    .map_err(|e| format!("Studio bridge unavailable ({e})"))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(8)))
        .map_err(err)?;
    stream
        .set_write_timeout(Some(Duration::from_secs(8)))
        .map_err(err)?;
    writeln!(
        stream,
        "{}",
        json!({"token":token,"method":"snapshot","params":{}})
    )
    .map_err(err)?;
    let mut line = String::new();
    BufReader::new(stream)
        .take(MAX_REPLY + 1)
        .read_line(&mut line)
        .map_err(err)?;
    if line.len() as u64 > MAX_REPLY {
        return Err("Studio response too large".into());
    }
    let reply: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
    if let Some(error) = reply.get("error") {
        return Err(error.to_string());
    }
    let snapshot = &reply["result"];
    let open = snapshot["path"].as_str().ok_or("Missing Studio plan")?;
    if Path::new(open).canonicalize().map_err(err)? != plan {
        return Err("Studio has a different plan open".into());
    }
    Ok(Some(snapshot.clone()))
}
/// Whether `next` is an older state than `current`, published late: a lower revision of the
/// same project from the same page. A page loaded again (or another project) counts its
/// revisions from 0, so its snapshots are never held back by the ones before it.
fn stale(current: &Value, next: &Value) -> bool {
    current["session"] == next["session"]
        && current["path"] == next["path"]
        && next["revision"].as_u64().unwrap_or(0) < current["revision"].as_u64().unwrap_or(0)
}
#[tauri::command]
pub fn bridge_publish(state: State<Bridge>, snapshot: Value) -> Result<(), String> {
    #[cfg(not(unix))]
    {
        let _ = (state, snapshot);
        return Err("Studio agent bridge currently requires Unix file permissions".into());
    }
    #[cfg(unix)]
    {
        let plan = fs::canonicalize(snapshot["path"].as_str().ok_or("Plan path is required")?)
            .map_err(|e| e.to_string())?;
        let folder = plan.parent().ok_or("Plan folder is required")?.join(".bt");
        let mut inner = state.0.lock().unwrap();
        if stale(&inner.snapshot, &snapshot) {
            return Ok(());
        }
        let discovery = folder.join("studio.json");
        if inner.discovery.as_ref() != Some(&discovery) {
            private_dir(&folder)?;
            let temp = folder.join(format!("studio-{}.tmp", uuid::Uuid::new_v4()));
            private_file(
                &temp,
                json!({"port":inner.port,"token":inner.token,"pid":std::process::id(),"plan":plan})
                    .to_string()
                    .as_bytes(),
            )?;
            fs::rename(&temp, &discovery).map_err(|e| e.to_string())?;
            if let Some(old) = inner.discovery.replace(discovery) {
                remove_owned_discovery(&old, &inner.token);
            }
        }
        if inner.snapshot["path"] != snapshot["path"] {
            for chat in inner.chats.values_mut() {
                chat.stop();
            }
        }
        inner.snapshot = snapshot;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_late_snapshot_of_the_same_page_and_project_is_ignored() {
        let current = json!({"session":"a","path":"/p/breaktest.config.ts","revision":40});
        assert!(stale(
            &current,
            &json!({"session":"a","path":"/p/breaktest.config.ts","revision":39})
        ));
        assert!(!stale(
            &current,
            &json!({"session":"a","path":"/p/breaktest.config.ts","revision":41})
        ));
        // The page was loaded again, or another project opened: its revisions start over.
        assert!(!stale(
            &current,
            &json!({"session":"b","path":"/p/breaktest.config.ts","revision":2})
        ));
        assert!(!stale(
            &current,
            &json!({"session":"a","path":"/q/breaktest.config.ts","revision":2})
        ));
    }
    #[test]
    fn requests_need_the_token_and_a_validation_belongs_to_the_open_project() {
        let mut inner = Inner {
            token: "secret".into(),
            snapshot: json!({"path":"/p/breaktest.config.ts","text":"old"}),
            ..Default::default()
        };
        assert!(request(&mut inner, &json!({"method":"snapshot"})).is_err());
        assert_eq!(
            request(&mut inner, &json!({"token":"secret","method":"snapshot"})).unwrap()["text"],
            "old"
        );
        assert!(request(&mut inner, &json!({"token":"secret","method":"validation","params":{"path":"/q/breaktest.config.ts","result":{}}})).is_err());
        let relayed = request(&mut inner, &json!({"token":"secret","method":"validation","params":{"path":"/p/breaktest.config.ts","result":{"state":"finished"}}})).unwrap();
        assert_eq!(relayed["status"], "validation");
        assert_eq!(inner.snapshot["agentValidation"]["state"], "finished");
        // The edit methods of the old plan format are gone.
        for method in ["propose_edit", "proposal_status", "files_changed"] {
            assert!(
                request(
                    &mut inner,
                    &json!({"token":"secret","method":method,"params":{}})
                )
                .is_err(),
                "{method}"
            );
        }
    }
    #[cfg(unix)]
    #[test]
    fn a_restarted_studio_reads_the_running_one_over_its_bridge() {
        let root = bt_test_support::TestDir::new("bridge-snapshot");
        let plan = root.join(bt_plan::typescript::MANIFEST);
        fs::write(&plan, "").unwrap();
        // No Studio published this project.
        assert_eq!(running_snapshot(&plan), Ok(None));

        // The running Studio's side: its bridge answers as `connection` does.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let path = plan.canonicalize().unwrap();
        let snapshot = json!({"path":path,"file":path,"text":"unsaved","dirtyFiles":{}});
        let mut inner = Inner {
            token: "secret".into(),
            snapshot: snapshot.clone(),
            ..Default::default()
        };
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                let response = match request(&mut inner, &serde_json::from_str(&line).unwrap()) {
                    Ok(result) => json!({"result":result}),
                    Err(error) => json!({"error":error}),
                };
                writeln!(stream, "{response}").unwrap();
            }
        });
        let folder = root.join(".bt");
        private_dir(&folder).unwrap();
        let discovery = folder.join("studio.json");
        let publish = |token: &str| {
            let _ = fs::remove_file(&discovery);
            private_file(
                &discovery,
                json!({"port":port,"token":token}).to_string().as_bytes(),
            )
            .unwrap();
        };
        publish("secret");
        assert_eq!(running_snapshot(&plan), Ok(Some(snapshot.clone())));
        // The project folder names the same project.
        assert_eq!(running_snapshot(&root), Ok(Some(snapshot)));

        publish("guessed");
        assert_eq!(running_snapshot(&plan), Err("\"Unauthorized\"".into()));
        // Another project's Studio answers at this address.
        let other = bt_test_support::TestDir::new("bridge-snapshot-other");
        let elsewhere = other.join(bt_plan::typescript::MANIFEST);
        fs::write(&elsewhere, "").unwrap();
        private_dir(&other.join(".bt")).unwrap();
        private_file(
            &other.join(".bt/studio.json"),
            json!({"port":port,"token":"secret"}).to_string().as_bytes(),
        )
        .unwrap();
        assert_eq!(
            running_snapshot(&elsewhere),
            Err("Studio has a different plan open".into())
        );
        // A discovery file others can read is not trusted.
        use std::os::unix::fs::PermissionsExt;
        publish("secret");
        fs::set_permissions(&discovery, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            running_snapshot(&plan),
            Err("Studio discovery must be readable only by its owner".into())
        );
    }
    #[cfg(unix)]
    #[test]
    fn discovery_files_are_private_and_symlink_folders_refused() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let root = bt_test_support::TestDir::new("bridge");
        private_dir(&root).unwrap();
        let file = root.join("endpoint.json");
        private_file(&file, b"secret").unwrap();
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(private_file(&file, b"replacement").is_err());
        let link = root.join("linked");
        symlink(&root, &link).unwrap();
        assert!(private_dir(&link).is_err());
    }
    #[test]
    fn cleanup_only_removes_own_discovery_and_folder_self_ignores() {
        let root = bt_test_support::TestDir::new("cleanup");
        private_dir(&root).unwrap();
        assert_eq!(fs::read_to_string(root.join(".gitignore")).unwrap(), "*\n");
        fs::write(root.join(".gitignore"), "custom\n").unwrap();
        private_dir(&root).unwrap();
        assert_eq!(
            fs::read_to_string(root.join(".gitignore")).unwrap(),
            "custom\n"
        );
        let endpoint = root.join("studio.json");
        private_file(&endpoint, br#"{"token":"new-owner"}"#).unwrap();
        remove_owned_discovery(&endpoint, "old-owner");
        assert!(endpoint.exists());
        remove_owned_discovery(&endpoint, "new-owner");
        assert!(!endpoint.exists());
    }
}

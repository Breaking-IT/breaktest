//! Authenticated local bridge: the chat agent's MCP server reads Studio's state (the open
//! project, its unsaved text), hands it the validations it runs, for the Results panel, and
//! asks it to act (`action`: open, validate, save_http) or to tell what it shows (`view`), which
//! the main window does.
#[path = "agent_chat.rs"]
pub mod chat;

use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};
use tauri::{AppHandle, Emitter, State};

const MAX: u64 = 8 * 1024 * 1024;
/// A snapshot holds the editor's text and every unsaved file's: the editor opens files up to
/// 64 MB.
const MAX_REPLY: u64 = 256 * 1024 * 1024;
#[derive(Default)]
struct Inner {
    snapshot: Value,
    chats: BTreeMap<String, chat::Chat>,
    discovery: Option<PathBuf>,
    token: String,
    port: u16,
    /// The action the main window is doing for the chat: its id and where its answer goes.
    pending: Option<(u64, mpsc::Sender<Result<Value, String>>)>,
    actions: u64,
}
/// What the chat may ask Studio to do (`action`), and how long Studio has to answer each:
/// `validate` and `run` answer once the run has started; `stop` ends the run the window has
/// going (a load run or its validation); `view` changes nothing and answers with what the
/// window shows (the tab, the live run's numbers, the saved run or comparison open).
const ACTIONS: &[(&str, u64)] = &[
    ("open", 5),
    ("screenshot", 5),
    ("validate", 15),
    ("save_http", 120),
    ("view", 5),
    ("run", 15),
    ("stop", 10),
];
/// How long an action waits for one of another chat (tab) to finish. The agent server waits 5 s
/// longer than the kind's time, so this fits inside its patience.
const SLOT_WAIT: Duration = Duration::from_secs(4);
const BUSY: &str = "Studio is busy with another request from the chat";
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
fn authorize(inner: &Inner, value: &Value) -> Result<(), String> {
    if value["token"].as_str() != Some(&inner.token) {
        return Err("Unauthorized".into());
    }
    if inner.snapshot.is_null() {
        return Err("No saved project is open in Studio".into());
    }
    Ok(())
}
fn request(inner: &mut Inner, value: &Value) -> Result<Value, String> {
    authorize(inner, value)?;
    let params = &value["params"];
    match value["method"].as_str().unwrap_or("") {
        "snapshot" if params["texts"] == false => Ok(without_texts(&inner.snapshot)),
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
/// The snapshot without the editor's text and the unsaved files (`texts: false`): what a
/// question about the run or the validation needs, without copying a large file each time.
#[cfg(any(unix, test))]
fn without_texts(snapshot: &Value) -> Value {
    match snapshot {
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .filter(|(key, _)| !matches!(key.as_str(), "text" | "dirtyFiles"))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        ),
        other => other.clone(),
    }
}
/// An action awaiting the main window's answer: the event that asks for it, how long it may
/// take, and where the answer arrives.
struct Asked {
    id: u64,
    event: Value,
    timeout: Duration,
    answer: mpsc::Receiver<Result<Value, String>>,
}
/// Checks an `action` request as `validation` is checked (the token, the open project) and
/// registers it; one at a time.
fn begin_action(inner: &mut Inner, value: &Value) -> Result<Asked, String> {
    authorize(inner, value)?;
    let params = &value["params"];
    if params["path"] != inner.snapshot["path"] {
        return Err("Studio has another project open".into());
    }
    let kind = params["kind"].as_str().unwrap_or("");
    let Some((_, seconds)) = ACTIONS.iter().find(|(name, _)| *name == kind) else {
        let kinds: Vec<_> = ACTIONS.iter().map(|(name, _)| *name).collect();
        return Err(format!(
            "Unknown action {kind:?}: Studio does {}",
            kinds.join(", ")
        ));
    };
    if inner.pending.is_some() {
        return Err(BUSY.into());
    }
    let mut params = params.as_object().cloned().unwrap_or_default();
    params.remove("path");
    params.remove("kind");
    inner.actions += 1;
    let (sender, answer) = mpsc::channel();
    inner.pending = Some((inner.actions, sender));
    Ok(Asked {
        id: inner.actions,
        event: json!({"id":inner.actions,"kind":kind,"params":params}),
        timeout: Duration::from_secs(*seconds),
        answer,
    })
}
/// Does an action: `emit` hands it to the main window, whose answer comes back through
/// [`Bridge::done`]. The lock is not held meanwhile, so other requests are answered. An action
/// that arrives while another chat's is under way waits for it, up to `SLOT_WAIT`. `limit`
/// replaces the kind's time limit and shortens that wait (tests).
fn action(
    state: &Bridge,
    value: &Value,
    emit: impl FnOnce(&Value) -> Result<(), String>,
    limit: Option<Duration>,
) -> Result<Value, String> {
    let waited = std::time::Instant::now();
    let wait = limit.map_or(SLOT_WAIT, |l| l.min(SLOT_WAIT));
    let asked = loop {
        // The lock is released before waiting, so the action under way can finish.
        let begun = begin_action(&mut state.0.lock().unwrap(), value);
        match begun {
            Err(e) if e == BUSY && waited.elapsed() < wait => {
                std::thread::sleep(Duration::from_millis(20));
            }
            other => break other?,
        }
    };
    let outcome = emit(&asked.event).and_then(|()| {
        asked
            .answer
            .recv_timeout(limit.unwrap_or(asked.timeout))
            .unwrap_or_else(|_| {
                Err(format!(
                    "Studio did not answer the chat's {} request within {} s",
                    asked.event["kind"].as_str().unwrap_or(""),
                    asked.timeout.as_secs()
                ))
            })
    });
    let mut inner = state.0.lock().unwrap();
    if inner
        .pending
        .as_ref()
        .is_some_and(|(id, _)| *id == asked.id)
    {
        inner.pending = None;
    }
    outcome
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
            .and_then(|v| {
                if v["method"] == "action" {
                    let emit = |event: &Value| {
                        app.emit_to("main", "bt-agent-action", event)
                            .map_err(|e| e.to_string())
                    };
                    action(state, &v, emit, None)
                } else {
                    request(&mut state.0.lock().unwrap(), &v)
                }
            })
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
    /// Completes the pending action `id` with the main window's answer.
    fn done(&self, id: u64, outcome: Result<Value, String>) -> Result<(), String> {
        let mut inner = self.0.lock().unwrap();
        match inner.pending.take() {
            Some((pending, answer)) if pending == id => {
                let _ = answer.send(outcome);
                Ok(())
            }
            other => {
                inner.pending = other;
                Err("The chat's request is no longer waiting: it took too long".into())
            }
        }
    }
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
            // An action waits for the main window: each connection has a thread of its own.
            for stream in listener.incoming().flatten() {
                let (state, app) = (state.clone(), app.clone());
                std::thread::spawn(move || connection(stream, &state, &app));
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
#[cfg(any(unix, test))]
fn stale(current: &Value, next: &Value) -> bool {
    current["session"] == next["session"]
        && current["path"] == next["path"]
        && next["revision"].as_u64().unwrap_or(0) < current["revision"].as_u64().unwrap_or(0)
}
/// Studio's answer to [`RESEND`] is the snapshot again with every text whole
/// (bridge-texts.ts has the same words).
#[cfg(any(unix, test))]
const RESEND: &str = "Studio bridge: send the texts whole";
/// Puts back the whole texts of a snapshot. Studio sends a large text once: after that, as an
/// edit (`textEdits`, by where it goes: "" is `text`, others are `dirtyFiles` keys) of a text
/// of `current`, named by its id in `textIds`, with the UTF-16 range replaced. An edit of a
/// text `current` does not hold fails with [`RESEND`].
#[cfg(any(unix, test))]
fn whole_texts(current: &Value, next: &mut Value) -> Result<(), String> {
    let Some(Value::Object(edits)) = next.as_object_mut().and_then(|n| n.remove("textEdits"))
    else {
        return Ok(());
    };
    let same = current["session"] == next["session"] && current["path"] == next["path"];
    for (key, edit) in edits {
        let text = same
            .then(|| held_text(current, &edit["base"]))
            .flatten()
            .and_then(|base| splice(base, &edit))
            .ok_or(RESEND)?;
        let slot = if key.is_empty() {
            &mut next["text"]
        } else {
            &mut next["dirtyFiles"][key.as_str()]
        };
        *slot = Value::String(text);
    }
    Ok(())
}
/// The text of `snapshot` with this id.
#[cfg(any(unix, test))]
fn held_text<'a>(snapshot: &'a Value, id: &Value) -> Option<&'a str> {
    let (key, _) = snapshot["textIds"]
        .as_object()?
        .iter()
        .find(|(_, held)| !id.is_null() && *held == id)?;
    if key.is_empty() {
        snapshot["text"].as_str()
    } else {
        snapshot["dirtyFiles"][key.as_str()].as_str()
    }
}
#[cfg(any(unix, test))]
fn splice(base: &str, edit: &Value) -> Option<String> {
    let from = byte_offset(base, edit["from"].as_u64()?)?;
    let to = byte_offset(base, edit["to"].as_u64()?)?;
    let insert = edit["insert"].as_str()?;
    if from > to {
        return None;
    }
    let mut text = String::with_capacity(base.len() - (to - from) + insert.len());
    text.push_str(&base[..from]);
    text.push_str(insert);
    text.push_str(&base[to..]);
    Some(text)
}
/// Where a UTF-16 offset (as JavaScript counts) falls in `text`, if between two characters.
#[cfg(any(unix, test))]
fn byte_offset(text: &str, units: u64) -> Option<usize> {
    let units = usize::try_from(units).ok()?;
    let bytes = text.as_bytes();
    let (mut at, mut counted) = (0, 0);
    while counted < units {
        // A run of ASCII, most of a large data file, is a unit a byte: checked a block at a
        // time, so one accent early in 50 MB does not mean a walk over every character.
        let span = (units - counted).min(64 * 1024).min(bytes.len() - at);
        let ascii = if bytes[at..at + span].is_ascii() {
            span
        } else {
            bytes[at..at + span]
                .iter()
                .position(|byte| !byte.is_ascii())
                .unwrap_or(span)
        };
        at += ascii;
        counted += ascii;
        if counted < units {
            let char = text[at..].chars().next()?;
            at += char.len_utf8();
            counted += char.len_utf16();
        }
    }
    (counted == units).then_some(at)
}
#[tauri::command]
pub fn bridge_publish(state: State<Bridge>, mut snapshot: Value) -> Result<(), String> {
    #[cfg(not(unix))]
    {
        let _ = (state, &mut snapshot);
        Err("Studio agent bridge currently requires Unix file permissions".into())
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
        whole_texts(&inner.snapshot, &mut snapshot)?;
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
/// The main window's answer to an action of the chat (`bt-agent-action`): `error`, or else
/// `result`.
#[tauri::command]
pub fn bridge_action_done(
    state: State<Bridge>,
    id: u64,
    result: Option<Value>,
    error: Option<String>,
) -> Result<(), String> {
    state.done(
        id,
        match error {
            Some(error) => Err(error),
            None => Ok(result.unwrap_or(Value::Null)),
        },
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    fn studio() -> Bridge {
        Bridge(Arc::new(Mutex::new(Inner {
            token: "secret".into(),
            snapshot: json!({"path":"/p/breaktest.config.ts","text":"old"}),
            ..Default::default()
        })))
    }
    fn ask(kind: &str, path: &str) -> Value {
        json!({"token":"secret","method":"action","params":{"path":path,"kind":kind,"flow":"shop"}})
    }
    #[test]
    fn an_action_goes_to_the_main_window_and_comes_back_with_its_answer() {
        let bridge = studio();
        let answering = bridge.clone();
        let emitted = Arc::new(Mutex::new(Value::Null));
        let seen = emitted.clone();
        let reply = action(
            &bridge,
            &ask("open", "/p/breaktest.config.ts"),
            move |event| {
                *seen.lock().unwrap() = event.clone();
                let id = event["id"].as_u64().unwrap();
                std::thread::spawn(move || {
                    answering.done(id, Ok(json!({"opened":{"flow":"shop"}})))
                });
                Ok(())
            },
            None,
        )
        .unwrap();
        assert_eq!(reply["opened"]["flow"], "shop");
        // The window gets the kind and the parameters, not the project path.
        let event = emitted.lock().unwrap().clone();
        assert_eq!(event["kind"], "open");
        assert_eq!(event["params"], json!({"flow":"shop"}));
        // Studio's error is the reply's error; the next action may come.
        let answering = bridge.clone();
        let failed = action(
            &bridge,
            &ask("save_http", "/p/breaktest.config.ts"),
            move |event| {
                answering.done(event["id"].as_u64().unwrap(), Err("Nothing to save".into()))
            },
            None,
        );
        assert_eq!(failed, Err("Nothing to save".into()));
        assert!(bridge.0.lock().unwrap().pending.is_none());
        // `view` is an action too: the window's answer goes back as it is.
        let answering = bridge.clone();
        let shown = action(
            &bridge,
            &ask("view", "/p/breaktest.config.ts"),
            move |event| {
                assert_eq!(event["kind"], "view");
                answering.done(
                    event["id"].as_u64().unwrap(),
                    Ok(json!({"section":"results","results":{"shown":"list"}})),
                )
            },
            None,
        );
        assert_eq!(shown.unwrap()["results"]["shown"], "list");
        // So are `run` and `stop`: the parameters go to the window, its answer comes back.
        for (kind, params, reply) in [
            (
                "run",
                json!({"test":"smoke","name":"Baseline"}),
                json!({"started":true,"state":"running"}),
            ),
            (
                "stop",
                json!({"force":true}),
                json!({"stopping":true,"kind":"run","force":true}),
            ),
        ] {
            let answering = bridge.clone();
            let mut request = ask(kind, "/p/breaktest.config.ts");
            for (key, value) in params.as_object().unwrap() {
                request["params"][key] = value.clone();
            }
            let mut expected = params.clone();
            expected["flow"] = json!("shop");
            let answer = reply.clone();
            let done = action(
                &bridge,
                &request,
                move |event| {
                    assert_eq!(event["kind"], kind);
                    assert_eq!(event["params"], expected);
                    answering.done(event["id"].as_u64().unwrap(), Ok(answer.clone()))
                },
                None,
            );
            assert_eq!(done.unwrap(), reply);
        }
    }
    #[test]
    fn an_action_needs_the_token_the_open_project_and_a_known_kind() {
        let bridge = studio();
        let never = |_: &Value| -> Result<(), String> { panic!("not handed to the window") };
        let mut wrong = ask("open", "/p/breaktest.config.ts");
        wrong["token"] = json!("guessed");
        assert_eq!(
            action(&bridge, &wrong, never, None),
            Err("Unauthorized".into())
        );
        assert_eq!(
            action(&bridge, &ask("open", "/q/breaktest.config.ts"), never, None),
            Err("Studio has another project open".into())
        );
        assert_eq!(
            action(
                &bridge,
                &ask("delete", "/p/breaktest.config.ts"),
                never,
                None
            ),
            Err(
                "Unknown action \"delete\": Studio does open, screenshot, validate, save_http, view, run, stop"
                    .into()
            )
        );
        assert!(bridge.0.lock().unwrap().pending.is_none());
    }
    #[test]
    fn an_unanswered_action_times_out_and_a_late_answer_is_refused() {
        let bridge = studio();
        let id = Arc::new(Mutex::new(0));
        let seen = id.clone();
        let reply = action(
            &bridge,
            &ask("validate", "/p/breaktest.config.ts"),
            move |event| {
                *seen.lock().unwrap() = event["id"].as_u64().unwrap();
                Ok(())
            },
            Some(Duration::from_millis(20)),
        );
        assert_eq!(
            reply,
            Err("Studio did not answer the chat's validate request within 15 s".into())
        );
        let late = *id.lock().unwrap();
        assert!(bridge.done(late, Ok(Value::Null)).is_err());
        // A window that cannot be reached is said at once.
        let unreachable = action(
            &bridge,
            &ask("open", "/p/breaktest.config.ts"),
            |_| Err("no main window".into()),
            None,
        );
        assert_eq!(unreachable, Err("no main window".into()));
        assert!(bridge.0.lock().unwrap().pending.is_none());
    }
    #[test]
    fn one_action_at_a_time_and_the_bridge_answers_meanwhile() {
        let bridge = studio();
        let (sender, handed) = mpsc::channel();
        let waiting = bridge.clone();
        let first = std::thread::spawn(move || {
            action(
                &waiting,
                &ask("save_http", "/p/breaktest.config.ts"),
                move |event| {
                    sender.send(event["id"].as_u64().unwrap()).unwrap();
                    Ok(())
                },
                None,
            )
        });
        let id = handed.recv().unwrap();
        let never = |_: &Value| -> Result<(), String> { panic!("not handed to the window") };
        assert_eq!(
            action(
                &bridge,
                &ask("open", "/p/breaktest.config.ts"),
                never,
                Some(Duration::from_millis(60))
            ),
            Err(BUSY.into())
        );
        // The snapshot is read while the save goes on.
        let snapshot = request(
            &mut bridge.0.lock().unwrap(),
            &json!({"token":"secret","method":"snapshot"}),
        )
        .unwrap();
        assert_eq!(snapshot["text"], "old");
        // Only the pending action's id completes it.
        assert!(bridge.done(id + 1, Ok(Value::Null)).is_err());
        bridge.done(id, Ok(json!({"flow":"shop-http"}))).unwrap();
        assert_eq!(first.join().unwrap().unwrap()["flow"], "shop-http");
    }
    /// Two chats (tabs) asking at once: the second waits for the first instead of failing.
    #[test]
    fn an_action_of_another_chat_waits_for_the_one_under_way() {
        let bridge = studio();
        let (sender, handed) = mpsc::channel();
        let (first_sender, second_sender) = (sender.clone(), sender);
        let (a, b) = (bridge.clone(), bridge.clone());
        let first = std::thread::spawn(move || {
            action(
                &a,
                &ask("open", "/p/breaktest.config.ts"),
                move |event| {
                    first_sender.send(event["id"].as_u64().unwrap()).unwrap();
                    Ok(())
                },
                None,
            )
        });
        let first_id = handed.recv().unwrap();
        let second = std::thread::spawn(move || {
            action(
                &b,
                &ask("open", "/p/breaktest.config.ts"),
                move |event| {
                    second_sender.send(event["id"].as_u64().unwrap()).unwrap();
                    Ok(())
                },
                None,
            )
        });
        std::thread::sleep(Duration::from_millis(100));
        bridge.done(first_id, Ok(json!("first"))).unwrap();
        let second_id = handed.recv().unwrap();
        assert_ne!(first_id, second_id);
        bridge.done(second_id, Ok(json!("second"))).unwrap();
        assert_eq!(first.join().unwrap().unwrap(), "first");
        assert_eq!(second.join().unwrap().unwrap(), "second");
    }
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
    fn a_text_studio_sent_before_comes_back_whole_from_its_edit() {
        let current = json!({"session":"a","path":"/p/breaktest.config.ts","file":"/p/data.csv",
            "text":"id,name\n1,é😀x\n","dirtyFiles":{"/p/users.csv":"a\nb\n"},
            "textIds":{"":7,"/p/users.csv":3}});
        let whole = |next: &str| {
            let mut next: Value = serde_json::from_str(next).unwrap();
            whole_texts(&current, &mut next).map(|()| next)
        };
        // Unchanged, edited after a character outside the BMP (two UTF-16 units), and a file
        // moved from the editor to the unsaved files.
        let next = whole(
            r#"{"session":"a","path":"/p/breaktest.config.ts","file":"/p/users.csv",
            "dirtyFiles":{"/p/data.csv":"new"},"textIds":{"":3,"/p/other.csv":7},
            "textEdits":{"":{"base":3,"from":0,"to":0,"insert":""},
                "/p/other.csv":{"base":7,"from":13,"to":14,"insert":"y,z"}}}"#,
        )
        .unwrap();
        assert_eq!(next["text"], "a\nb\n");
        assert_eq!(next["dirtyFiles"]["/p/other.csv"], "id,name\n1,é😀y,z\n");
        assert_eq!(next["dirtyFiles"]["/p/data.csv"], "new");
        // Past blocks of ASCII on either side of a character of two units.
        let long = format!("{}😀{}é", "a".repeat(70_000), "b".repeat(140_000));
        assert_eq!(byte_offset(&long, 70_000), Some(70_000));
        assert_eq!(byte_offset(&long, 70_001), None);
        assert_eq!(byte_offset(&long, 70_002), Some(70_004));
        assert_eq!(byte_offset(&long, 210_002), Some(210_004));
        assert_eq!(byte_offset(&long, 210_003), Some(long.len()));
        assert_eq!(byte_offset(&long, 210_004), None);
        assert!(next.get("textEdits").is_none());
        // A text the bridge does not hold, of another page, or a range inside a character.
        for next in [
            r#"{"session":"a","path":"/p/breaktest.config.ts","textEdits":{"":{"base":9,"from":0,"to":0,"insert":""}}}"#,
            r#"{"session":"b","path":"/p/breaktest.config.ts","textEdits":{"":{"base":7,"from":0,"to":0,"insert":""}}}"#,
            r#"{"session":"a","path":"/p/breaktest.config.ts","textEdits":{"":{"base":7,"from":12,"to":12,"insert":""}}}"#,
            r#"{"session":"a","path":"/p/breaktest.config.ts","textEdits":{"":{"base":7,"from":3,"to":99,"insert":""}}}"#,
        ] {
            assert_eq!(whole(next), Err(RESEND.into()), "{next}");
        }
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
        let brief = request(
            &mut inner,
            &json!({"token":"secret","method":"snapshot","params":{"texts":false}}),
        )
        .unwrap();
        assert_eq!(brief, json!({"path":"/p/breaktest.config.ts"}));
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

//! Codex exec streams tool activity over stdout and records its effective model and
//! reasoning effort in the matching session's turn_context record.
use chrono::{DateTime, Local, Utc};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

pub(super) fn codex_session(id: &str) -> Option<PathBuf> {
    let uuid = uuid::Uuid::parse_str(id).ok()?;
    if uuid.get_version_num() != 7 {
        return None;
    }
    let millis = (uuid.as_u128() >> 80) as i64;
    let date = DateTime::from_timestamp_millis(millis)?;
    let home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".codex")))?;
    let suffix = format!("-{uuid}.jsonl");
    let dirs = [
        date.with_timezone(&Local).format("%Y/%m/%d").to_string(),
        date.format("%Y/%m/%d").to_string(),
    ];
    dirs.iter().find_map(|dir| {
        fs::read_dir(home.join("sessions").join(dir))
            .ok()?
            .flatten()
            .find(|entry| entry.file_name().to_string_lossy().ends_with(&suffix))
            .map(|entry| entry.path())
    })
}

// Start at the previous end on resume. Keep reads bounded even for large tool results.
pub(super) fn context(file: &mut File, since_ms: i64) -> Option<Value> {
    let end = file.metadata().ok()?.len();
    let start = file
        .stream_position()
        .ok()?
        .max(end.saturating_sub(512 * 1024));
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.take(end.saturating_sub(start))
        .read_to_end(&mut bytes)
        .ok()?;
    let complete = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    file.seek(SeekFrom::Start(start + complete as u64)).ok()?;
    bytes[..complete]
        .split(|b| *b == b'\n')
        .rev()
        .find_map(|line| {
            if !line.windows(14).any(|w| w == b"\"turn_context\"") {
                return None;
            }
            let record: Value = serde_json::from_slice(line).ok()?;
            let time: DateTime<Utc> = record["timestamp"].as_str()?.parse().ok()?;
            (record["type"] == "turn_context" && time.timestamp_millis() >= since_ms)
                .then(|| record["payload"].clone())
        })
}

/// OpenCode's JSON events name no model; its session export does, on each assistant message.
/// Asked of a private server after the turn, bounded to a few seconds.
pub(super) fn opencode(executable: &Path, root: &Path, session: &str) -> Option<Value> {
    opencode_model(&opencode_export(executable, root, session)?)
}
/// An OpenCode 2 session keeps the folder it was created in, whatever the later turns run in.
pub(super) fn opencode_directory(executable: &Path, root: &Path, session: &str) -> Option<String> {
    opencode_export(executable, root, session)?["info"]["location"]["directory"]
        .as_str()
        .map(str::to_owned)
}
fn opencode_export(executable: &Path, root: &Path, session: &str) -> Option<Value> {
    let mut child = crate::agents::command(executable)
        .args(["session", "export", "--standalone", session])
        .env("PWD", root)
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        (&mut stdout)
            .take(64 * 1024 * 1024)
            .read_to_end(&mut bytes)
            .ok()
            .map(|_| bytes)
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while child.try_wait().ok()?.is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    serde_json::from_slice(&reader.join().ok()??).ok()
}
/// Whether two folder names are the same folder (symlinks such as /tmp resolved when they exist).
pub(super) fn same_folder(a: &Path, b: &Path) -> bool {
    a == b || matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(x), Ok(y)) if x == y)
}
/// Whether an OpenCode session may be continued for `root`: the folder recorded when Studio
/// first saw the session, else the one the session itself reports. An unknown folder (a failed
/// or empty export) keeps the session, as before.
pub(super) fn opencode_session_fits(
    recorded: Option<&str>,
    root: &Path,
    reported: impl FnOnce() -> Option<String>,
) -> bool {
    recorded
        .map(str::to_owned)
        .or_else(reported)
        .is_none_or(|dir| same_folder(Path::new(&dir), root))
}
fn opencode_model(export: &Value) -> Option<Value> {
    let model = export["messages"]
        .as_array()?
        .iter()
        .rev()
        .find(|m| m["type"] == "assistant" && m["model"]["id"].is_string())
        .map(|m| &m["model"])?;
    let id = model["id"].as_str()?;
    Some(json!({"model": match model["providerID"].as_str() {
        Some(provider) => format!("{provider}/{id}"),
        None => id.to_owned(),
    }}))
}

/// Older Studio checkpoints lack metadata. Recover it only for uniquely matched Studio
/// prompts in a small session. Leave ambiguous or unavailable history alone.
pub(super) fn restore(session: &str, turns: &mut [Value]) {
    if !turns.iter().any(|turn| turn["model"].is_null()) {
        return;
    }
    let Some(mut file) = codex_session(session).and_then(|p| File::open(p).ok()) else {
        return;
    };
    const LIMIT: u64 = 4 * 1024 * 1024;
    if file.metadata().map_or(true, |m| m.len() > LIMIT) {
        return;
    }
    let mut text = String::new();
    if (&mut file).take(LIMIT).read_to_string(&mut text).is_err() {
        return;
    }
    let mut info = Value::Null;
    let mut matches = std::collections::BTreeMap::new();
    for line in text.lines() {
        let Ok(record) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let payload = &record["payload"];
        if record["type"] == "event_msg" && payload["type"] == "task_started" {
            info = Value::Null;
        }
        if record["type"] == "turn_context" {
            info = payload.clone();
        }
        if record["type"] != "response_item" || payload["role"] != "user" {
            continue;
        }
        let Some((prompt, _)) = payload["content"][0]["text"]
            .as_str()
            .and_then(|s| s.split_once("\n\nThis is a BreakTest TypeScript project in "))
        else {
            continue;
        };
        matches
            .entry(prompt.to_owned())
            .and_modify(|old| *old = Value::Null)
            .or_insert_with(|| info.clone());
    }
    for turn in turns {
        if let Some(found) = turn["prompt"].as_str().and_then(|p| matches.get(p)) {
            for field in ["model", "effort"] {
                if turn[field].is_null() && found[field].is_string() {
                    turn[field] = found[field].clone();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reports_only_the_current_turn_on_resume() {
        let dir = bt_test_support::TestDir::new("chat-model");
        let path = dir.join("session.jsonl");
        fs::write(&path, concat!(
            "{\"timestamp\":\"2026-11-17T12:00:00Z\",\"type\":\"turn_context\",\"payload\":{\"model\":\"first\",\"effort\":\"low\"}}\n",
            "{\"timestamp\":\"2026-11-17T12:05:00Z\",\"type\":\"turn_context\",\"payload\":{\"model\":\"second\",\"effort\":\"medium\"}}\n"
        )).unwrap();
        let mut file = File::open(&path).unwrap();
        let since = "2026-11-17T12:04:59Z"
            .parse::<DateTime<Utc>>()
            .unwrap()
            .timestamp_millis();
        let value = context(&mut file, since).unwrap();
        assert_eq!(value["model"], "second");
        assert_eq!(value["effort"], "medium");
        assert!(context(&mut file, since).is_none());
    }
    #[test]
    fn opencode_session_fits_only_its_own_folder() {
        let root = Path::new("/proj");
        let never = || panic!("a recorded folder needs no export");
        assert!(opencode_session_fits(Some("/proj"), root, never));
        assert!(!opencode_session_fits(Some("/other"), root, never));
        assert!(opencode_session_fits(None, root, || Some("/proj".into())));
        assert!(!opencode_session_fits(None, root, || Some("/a".into())));
        assert!(opencode_session_fits(None, root, || None));
    }
    /// Manual check against an installed OpenCode 2: BT_OPENCODE_SESSION (a session created in
    /// another folder), BT_OPENCODE_ROOT (the folder to continue in).
    #[test]
    #[ignore]
    fn real_opencode_session_is_for_another_folder() {
        let (session, root) = (
            std::env::var("BT_OPENCODE_SESSION").unwrap(),
            std::env::var("BT_OPENCODE_ROOT").unwrap(),
        );
        let exe = crate::agents::find("opencode")
            .unwrap()
            .executable()
            .unwrap();
        let reported = opencode_directory(&exe, Path::new(&root), &session);
        println!("reported directory: {reported:?}");
        assert!(!opencode_session_fits(None, Path::new(&root), || reported));
    }
    #[test]
    fn folders_compare_through_symlinks() {
        let dir = bt_test_support::TestDir::new("chat-folder");
        std::fs::create_dir(dir.join("real")).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).unwrap();
            assert!(same_folder(&dir.join("link"), &dir.join("real")));
        }
        assert!(!same_folder(&dir.join("real"), &dir.join("nope")));
    }
    #[test]
    fn opencode_reports_the_last_assistant_model() {
        let export = serde_json::json!({"info":{"id":"ses_1"},"messages":[
            {"type":"user"},
            {"type":"assistant","model":{"id":"first","providerID":"ollama"}},
            {"type":"assistant","model":{"id":"inkling-2-mini:latest","providerID":"ollama"}},
            {"type":"user"}
        ]});
        assert_eq!(
            opencode_model(&export).unwrap()["model"],
            "ollama/inkling-2-mini:latest"
        );
        assert!(opencode_model(&serde_json::json!({"messages":[{"type":"user"}]})).is_none());
    }
}

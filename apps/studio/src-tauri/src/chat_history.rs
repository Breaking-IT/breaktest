//! Private, atomic, versioned conversation checkpoints beside each plan.
use super::super::private_dir;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
const MAX_HISTORY: u64 = 24 * 1024 * 1024;

#[derive(Deserialize)]
pub(super) struct History {
    version: u32,
    path: String,
    agent: String,
    pub session: Option<String>,
    /// The project folder the session was created for (absent in older checkpoints).
    #[serde(default, rename = "sessionRoot")]
    pub session_root: Option<String>,
    pub turns: Vec<Value>,
}
#[derive(Deserialize)]
#[allow(dead_code)]
struct Turn {
    id: String,
    prompt: String,
    text: String,
    status: Status,
    error: Option<String>,
    activity: Vec<Activity>,
}
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Running,
    Completed,
    Failed,
    Stopped,
}
#[derive(Deserialize)]
#[allow(dead_code)]
struct Activity {
    id: String,
    label: String,
    status: Status,
}

fn location(path: &str, agent: &str, create: bool) -> Result<PathBuf, String> {
    if crate::agents::find(agent).is_none() {
        return Err("Unknown chat provider".into());
    }
    let plan = Path::new(path);
    if !plan.is_absolute() {
        return Err("Chat history requires an absolute plan path".into());
    }
    let mut folder = plan.parent().ok_or("Plan folder unavailable")?.to_owned();
    for component in [
        std::ffi::OsStr::new(".bt"),
        std::ffi::OsStr::new("chats"),
        plan.file_name().ok_or("Plan name unavailable")?,
    ] {
        folder.push(component);
        if create {
            private_dir(&folder)?;
        } else if let Ok(meta) = fs::symlink_metadata(&folder)
            && (meta.file_type().is_symlink() || !meta.is_dir())
        {
            return Err("Chat history folder must be a real directory".into());
        }
    }
    Ok(folder.join(format!("{agent}.json")))
}
pub(super) fn load(path: &str, agent: &str) -> Result<Option<History>, String> {
    let file = location(path, agent, false)?;
    let meta = match fs::symlink_metadata(&file) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Cannot read chat history: {e}")),
    };
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > MAX_HISTORY {
        return Err("Chat history is not a regular file or exceeds 24 MiB".into());
    }
    let bytes = fs::read(file).map_err(|e| e.to_string())?;
    let mut history: History = serde_json::from_slice(&bytes).map_err(|e| {
        format!("Cannot read saved chat history: {e}. Start a new chat to reset it.")
    })?;
    if history.version != 1
        || history.path != path
        || history.agent != agent
        || history.turns.len() > 100
    {
        return Err("Saved chat history has an unsupported version or belongs to another plan. Start a new chat to reset it.".into());
    }
    for turn in &mut history.turns {
        serde_json::from_value::<Turn>(turn.clone())
            .map_err(|e| format!("Invalid saved chat message: {e}"))?;
        // A process from the previous app lifetime cannot still own this chat.
        if turn["status"] == "running" {
            turn["status"] = json!("stopped");
        }
        for activity in turn["activity"].as_array_mut().unwrap() {
            if activity["status"] == "running" {
                activity["status"] = json!("stopped");
            }
        }
    }
    Ok(Some(history))
}
pub(super) fn save(
    path: &str,
    agent: &str,
    session: &Option<String>,
    turns: &[Value],
    session_root: Option<&str>,
) -> Result<(), String> {
    let file = location(path, agent, true)?;
    let bytes = serde_json::to_vec(
        &json!({"version":1,"path":path,"agent":agent,"session":session,"sessionRoot":session_root,"turns":turns}),
    )
    .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_HISTORY {
        return Err("Chat history exceeds 24 MiB".into());
    }
    let temp = file.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut output = options.open(&temp).map_err(|e| e.to_string())?;
        output.write_all(&bytes).map_err(|e| e.to_string())?;
        output.sync_all().map_err(|e| e.to_string())?;
        fs::rename(&temp, &file).map_err(|e| e.to_string())?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result.map_err(|e: String| format!("Cannot save chat history: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixture(bt_test_support::TestDir);
    impl Fixture {
        fn new() -> Self {
            Self(bt_test_support::TestDir::new("chat-history"))
        }
        fn plan(&self, name: &str) -> String {
            self.0.join(name).to_string_lossy().into_owned()
        }
    }
    fn turn(status: &str) -> Value {
        json!({"id":"turn","prompt":"Remember cobalt","text":"**Reply**","status":status,"error":null,"activity":[{"id":"tool","label":"validate","status":status}]})
    }
    #[test]
    fn restart_restores_transcript_and_exact_provider_sessions() {
        let f = Fixture::new();
        let plan = f.plan("breaktest.config.ts");
        for agent in crate::agents::AGENTS.iter().map(|a| a.id.as_str()) {
            save(
                &plan,
                agent,
                &Some(format!("{agent}-session")),
                &[turn("completed")],
                None,
            )
            .unwrap();
        }
        for agent in crate::agents::AGENTS.iter().map(|a| a.id.as_str()) {
            let restored = load(&plan, agent).unwrap().unwrap();
            assert_eq!(restored.session, Some(format!("{agent}-session")));
            assert_eq!(restored.turns[0]["text"], "**Reply**");
            assert_eq!(restored.turns[0]["prompt"], "Remember cobalt");
        }
        assert!(load(&f.plan("other.ts"), "codex").unwrap().is_none());
    }
    #[test]
    fn session_root_round_trips_and_is_optional() {
        let f = Fixture::new();
        let plan = f.plan("breaktest.config.ts");
        save(&plan, "opencode", &Some("s".into()), &[], Some("/proj")).unwrap();
        let h = load(&plan, "opencode").unwrap().unwrap();
        assert_eq!(h.session_root.as_deref(), Some("/proj"));
        save(&plan, "opencode", &Some("s".into()), &[], None).unwrap();
        assert!(
            load(&plan, "opencode")
                .unwrap()
                .unwrap()
                .session_root
                .is_none()
        );
    }
    #[test]
    fn interrupted_reply_becomes_stopped_but_session_survives() {
        let f = Fixture::new();
        let plan = f.plan("breaktest.config.ts");
        save(
            &plan,
            "codex",
            &Some("resume-me".into()),
            &[turn("running")],
            None,
        )
        .unwrap();
        let h = load(&plan, "codex").unwrap().unwrap();
        assert_eq!(h.session.as_deref(), Some("resume-me"));
        assert_eq!(h.turns[0]["status"], "stopped");
        assert_eq!(h.turns[0]["activity"][0]["status"], "stopped");
    }
    #[test]
    fn new_chat_overwrites_checkpoint_and_corruption_is_reported() {
        let f = Fixture::new();
        let plan = f.plan("breaktest.config.ts");
        save(
            &plan,
            "claude",
            &Some("old".into()),
            &[turn("completed")],
            None,
        )
        .unwrap();
        save(&plan, "claude", &None, &[], None).unwrap();
        let h = load(&plan, "claude").unwrap().unwrap();
        assert!(h.session.is_none());
        assert!(h.turns.is_empty());
        fs::write(location(&plan, "claude", false).unwrap(), "{broken").unwrap();
        assert!(load(&plan, "claude").is_err());
        save(&plan, "claude", &None, &[], None).unwrap();
        assert!(load(&plan, "claude").is_ok());
    }
    #[cfg(unix)]
    #[test]
    fn history_is_private_and_symlink_directories_are_refused() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let f = Fixture::new();
        let plan = f.plan("breaktest.config.ts");
        save(&plan, "codex", &None, &[], None).unwrap();
        assert_eq!(
            fs::metadata(location(&plan, "codex", false).unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert!(f.0.join(".bt/.gitignore").exists());
        symlink(
            f.0.join(".bt/chats/breaktest.config.ts"),
            f.0.join(".bt/chats/other.ts"),
        )
        .unwrap();
        assert!(load(&f.plan("other.ts"), "codex").is_err());
        assert!(save(&f.plan("other.ts"), "codex", &None, &[], None).is_err());
    }
}

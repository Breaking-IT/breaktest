//! Private, atomic, versioned conversation checkpoints beside each plan.
//!
//! A plan has several conversations (the chat's tabs), under `.bt/chats/<plan file>/`:
//! `index.json` lists them (id, title, agent, created and updated times), which are open as tabs
//! and which tab was shown last; `<id>.json` holds one conversation's turns and CLI session.
//! Version 1 kept one conversation per agent in `<agent>.json`; the first read of the index moves
//! those into conversations of their own, open as tabs.
use super::super::private_dir;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
const MAX_HISTORY: u64 = 24 * 1024 * 1024;
const MAX_INDEX: u64 = 1024 * 1024;
/// Open tabs at most, and closed conversations kept for reopening (the oldest go first).
pub(super) const MAX_OPEN: usize = 20;
pub(super) const MAX_CLOSED: usize = 30;

#[derive(Deserialize)]
pub(super) struct History {
    version: u32,
    path: String,
    #[serde(default)]
    id: Option<String>,
    pub agent: String,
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

/// One conversation of the plan, as its tab and the list of closed chats show it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(super) struct Entry {
    pub id: String,
    /// The user's name for it, else the start of its first message ("" before that).
    pub title: String,
    /// Whether the user named it (an automatic title follows the first message).
    #[serde(default)]
    pub renamed: bool,
    pub agent: String,
    /// Milliseconds since the epoch.
    pub created: i64,
    pub updated: i64,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(super) struct Index {
    version: u32,
    path: String,
    /// Every conversation kept, open or closed.
    pub chats: Vec<Entry>,
    /// The ids of the open tabs, in tab order.
    pub open: Vec<String>,
    /// The tab shown last.
    pub active: Option<String>,
}

/// A conversation id is a UUID, so it is a safe file name and never `index`.
pub(super) fn valid_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|u| u.hyphenated().to_string() == id)
}
pub(super) fn new_id() -> String {
    uuid::Uuid::new_v4().hyphenated().to_string()
}
pub(super) fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
/// A tab's automatic title: the first line of the first message, at most 48 characters.
pub(super) fn auto_title(prompt: &str) -> String {
    let line = prompt
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let words = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.chars().count() <= 48 {
        return words;
    }
    let mut cut: String = words.chars().take(47).collect();
    if let Some(space) = cut.rfind(' ').filter(|&at| at > 24) {
        cut.truncate(space);
    }
    format!("{}…", cut.trim_end())
}

fn folder(path: &str, create: bool) -> Result<PathBuf, String> {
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
    Ok(folder)
}
fn location(path: &str, id: &str, create: bool) -> Result<PathBuf, String> {
    if !valid_id(id) {
        return Err("Unknown chat".into());
    }
    Ok(folder(path, create)?.join(format!("{id}.json")))
}
/// The version 1 checkpoint of `agent`'s conversation.
fn legacy_location(path: &str, agent: &str) -> Result<PathBuf, String> {
    if crate::agents::find(agent).is_none() {
        return Err("Unknown chat provider".into());
    }
    Ok(folder(path, false)?.join(format!("{agent}.json")))
}
/// The bytes of a regular file of at most `limit`, or None when there is none.
fn read_file(file: &Path, limit: u64) -> Result<Option<Vec<u8>>, String> {
    let meta = match fs::symlink_metadata(file) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Cannot read chat history: {e}")),
    };
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > limit {
        return Err(format!(
            "Chat history is not a regular file or exceeds {} MiB",
            limit / 1024 / 1024
        ));
    }
    fs::read(file).map(Some).map_err(|e| e.to_string())
}
/// Replaces `file` with `bytes` at once, readable by this user only.
fn write_file(file: &Path, bytes: &[u8]) -> Result<(), String> {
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
        output.write_all(bytes).map_err(|e| e.to_string())?;
        output.sync_all().map_err(|e| e.to_string())?;
        fs::rename(&temp, file).map_err(|e| e.to_string())?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result.map_err(|e: String| format!("Cannot save chat history: {e}"))
}
/// Reads a checkpoint; a reply that was running in an earlier Studio is stopped now.
fn parse(bytes: &[u8]) -> Result<History, String> {
    let mut history: History = serde_json::from_slice(bytes).map_err(|e| {
        format!("Cannot read saved chat history: {e}. Close this tab to start over.")
    })?;
    if history.turns.len() > 100 {
        return Err("Saved chat history has more than 100 messages".into());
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
    Ok(history)
}
// Chat files live beside the plan. A directory copy keeps the plan filename,
// but only the original absolute path may resume the provider session.
fn matches_plan(saved: &str, path: &str) -> bool {
    let saved = Path::new(saved);
    saved.is_absolute() && saved.file_name() == Path::new(path).file_name()
}

impl History {
    fn detach_if_relocated(&mut self, path: &str) {
        if self.path != path {
            self.session = None;
            self.session_root = None;
        }
    }
}

pub(super) fn load(path: &str, id: &str) -> Result<Option<History>, String> {
    let Some(bytes) = read_file(&location(path, id, false)?, MAX_HISTORY)? else {
        return Ok(None);
    };
    let mut history = parse(&bytes)?;
    if history.version != 2
        || !matches_plan(&history.path, path)
        || history.id.as_deref() != Some(id)
    {
        return Err("Saved chat history has an unsupported version or belongs to another plan. Close this tab to start over.".into());
    }
    history.detach_if_relocated(path);
    Ok(Some(history))
}
pub(super) fn save(
    path: &str,
    id: &str,
    agent: &str,
    session: &Option<String>,
    turns: &[Value],
    session_root: Option<&str>,
) -> Result<(), String> {
    let file = location(path, id, true)?;
    let bytes = serde_json::to_vec(
        &json!({"version":2,"path":path,"id":id,"agent":agent,"session":session,"sessionRoot":session_root,"turns":turns}),
    )
    .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_HISTORY {
        return Err("Chat history exceeds 24 MiB".into());
    }
    write_file(&file, &bytes)
}
/// Forgets a conversation's checkpoint.
fn remove(path: &str, id: &str) -> Result<(), String> {
    match fs::remove_file(location(path, id, false)?) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("Cannot remove chat history: {e}"))
        }
        _ => Ok(()),
    }
}

impl Index {
    fn new(path: &str) -> Self {
        Self {
            version: 2,
            path: path.into(),
            chats: Vec::new(),
            open: Vec::new(),
            active: None,
        }
    }
    pub(super) fn entry(&self, id: &str) -> Option<&Entry> {
        self.chats.iter().find(|e| e.id == id)
    }
    pub(super) fn entry_mut(&mut self, id: &str) -> Option<&mut Entry> {
        self.chats.iter_mut().find(|e| e.id == id)
    }
    /// Drops what does not hold together (an unknown id, a tab twice, a lost active tab).
    fn repair(&mut self) {
        self.chats.retain(|e| valid_id(&e.id));
        let mut seen = std::collections::BTreeSet::new();
        self.chats.retain(|e| seen.insert(e.id.clone()));
        let mut open = std::collections::BTreeSet::new();
        let known = seen;
        self.open
            .retain(|id| known.contains(id) && open.insert(id.clone()));
        self.open.truncate(MAX_OPEN);
        if self.active.as_ref().is_none_or(|a| !self.open.contains(a)) {
            self.active = self.open.last().cloned();
        }
    }
    /// Keeps the `MAX_CLOSED` most recently updated closed conversations; returns the others.
    fn prune(&mut self) -> Vec<String> {
        let mut closed: Vec<&Entry> = self
            .chats
            .iter()
            .filter(|e| !self.open.contains(&e.id))
            .collect();
        if closed.len() <= MAX_CLOSED {
            return Vec::new();
        }
        closed.sort_by_key(|e| std::cmp::Reverse(e.updated));
        let gone: Vec<String> = closed[MAX_CLOSED..].iter().map(|e| e.id.clone()).collect();
        self.chats.retain(|e| !gone.contains(&e.id));
        gone
    }
    /// A new, empty conversation with `agent`, opened as a tab after the active one.
    pub(super) fn add(&mut self, agent: &str) -> Result<Entry, String> {
        if self.open.len() >= MAX_OPEN {
            return Err(format!(
                "At most {MAX_OPEN} chats can be open; close one first"
            ));
        }
        let time = now();
        let entry = Entry {
            id: new_id(),
            title: String::new(),
            renamed: false,
            agent: agent.into(),
            created: time,
            updated: time,
        };
        self.chats.push(entry.clone());
        let at = self
            .active
            .as_ref()
            .and_then(|a| self.open.iter().position(|id| id == a))
            .map_or(self.open.len(), |at| at + 1);
        self.open.insert(at, entry.id.clone());
        self.active = Some(entry.id.clone());
        Ok(entry)
    }
    /// Closes a tab; the tab beside it becomes active. A conversation without a message is
    /// forgotten (`empty`), the others are kept to reopen.
    pub(super) fn close(&mut self, id: &str, empty: bool) {
        if let Some(at) = self.open.iter().position(|o| o == id) {
            self.open.remove(at);
            if self.active.as_deref() == Some(id) {
                self.active = self
                    .open
                    .get(at)
                    .or_else(|| self.open.get(at.wrapping_sub(1)))
                    .cloned();
            }
        }
        if empty {
            self.chats.retain(|e| e.id != id);
        }
    }
    pub(super) fn reopen(&mut self, id: &str) -> Result<(), String> {
        if self.entry(id).is_none() {
            return Err("That chat is no longer kept".into());
        }
        if !self.open.iter().any(|o| o == id) {
            if self.open.len() >= MAX_OPEN {
                return Err(format!(
                    "At most {MAX_OPEN} chats can be open; close one first"
                ));
            }
            self.open.push(id.into());
        }
        self.active = Some(id.into());
        Ok(())
    }
}

/// The plan's conversations; the first read moves version 1 checkpoints into it.
pub(super) fn load_index(path: &str) -> Result<Index, String> {
    let file = folder(path, false)?.join("index.json");
    if let Some(bytes) = read_file(&file, MAX_INDEX)? {
        let mut index: Index = serde_json::from_slice(&bytes)
            .map_err(|e| format!("Cannot read the list of saved chats: {e}"))?;
        if index.version != 2 || !matches_plan(&index.path, path) {
            return Err(
                "The list of saved chats has an unsupported version or belongs to another plan"
                    .into(),
            );
        }
        index.path = path.into();
        index.repair();
        return Ok(index);
    }
    migrate(path)
}
/// Saves the list, and forgets the closed conversations beyond what is kept.
pub(super) fn save_index(path: &str, index: &mut Index) -> Result<(), String> {
    index.repair();
    let gone = index.prune();
    let file = folder(path, true)?.join("index.json");
    let bytes = serde_json::to_vec(&index).map_err(|e| e.to_string())?;
    write_file(&file, &bytes)?;
    for id in gone {
        let _ = remove(path, &id);
    }
    Ok(())
}
/// Removes a closed conversation's checkpoint when it is forgotten.
pub(super) fn forget(path: &str, id: &str) -> Result<(), String> {
    remove(path, id)
}
/// Each agent's version 1 conversation becomes a conversation of its own, open as a tab (the
/// most recently changed one active); the old files go once the new ones are saved. A file
/// that cannot be read stays where it is, so nothing is lost.
fn migrate(path: &str) -> Result<Index, String> {
    let mut index = Index::new(path);
    let mut moved = Vec::new();
    for agent in crate::agents::AGENTS.iter().map(|a| a.id.as_str()) {
        let Ok(file) = legacy_location(path, agent) else {
            continue;
        };
        let Ok(Some(bytes)) = read_file(&file, MAX_HISTORY) else {
            continue;
        };
        let Ok(mut history) = parse(&bytes) else {
            continue;
        };
        if history.version != 1 || !matches_plan(&history.path, path) || history.agent != agent {
            continue;
        }
        if history.turns.is_empty() {
            moved.push(file);
            continue;
        }
        history.detach_if_relocated(path);
        let changed = fs::metadata(&file)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or_else(now, |d| d.as_millis() as i64);
        let first = &history.turns[0];
        let id = new_id();
        save(
            path,
            &id,
            agent,
            &history.session,
            &history.turns,
            history.session_root.as_deref(),
        )?;
        index.chats.push(Entry {
            id,
            title: auto_title(first["prompt"].as_str().unwrap_or("")),
            renamed: false,
            agent: agent.into(),
            created: first["startedAt"].as_i64().unwrap_or(changed),
            updated: changed,
        });
        moved.push(file);
    }
    if moved.is_empty() {
        return Ok(index);
    }
    index.chats.sort_by_key(|e| e.updated);
    index.open = index.chats.iter().map(|e| e.id.clone()).collect();
    index.active = index.open.last().cloned();
    save_index(path, &mut index)?;
    for file in moved {
        let _ = fs::remove_file(file);
    }
    Ok(index)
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
    /// A version 1 checkpoint, as Studio wrote one per agent before chats had tabs.
    fn legacy(plan: &str, agent: &str, turns: &[Value]) {
        let dir = folder(plan, true).unwrap();
        fs::write(
            dir.join(format!("{agent}.json")),
            json!({"version":1,"path":plan,"agent":agent,"session":format!("{agent}-session"),"sessionRoot":"/proj","turns":turns}).to_string(),
        )
        .unwrap();
    }
    #[test]
    fn restart_restores_transcript_and_exact_provider_sessions() {
        let f = Fixture::new();
        let plan = f.plan("breaktest.config.ts");
        let ids: Vec<(String, &str)> = crate::agents::AGENTS
            .iter()
            .map(|a| (new_id(), a.id.as_str()))
            .collect();
        for (id, agent) in &ids {
            save(
                &plan,
                id,
                agent,
                &Some(format!("{agent}-session")),
                &[turn("completed")],
                None,
            )
            .unwrap();
        }
        for (id, agent) in &ids {
            let restored = load(&plan, id).unwrap().unwrap();
            assert_eq!(restored.agent, *agent);
            assert_eq!(restored.session, Some(format!("{agent}-session")));
            assert_eq!(restored.turns[0]["text"], "**Reply**");
            assert_eq!(restored.turns[0]["prompt"], "Remember cobalt");
        }
        assert!(load(&f.plan("other.ts"), &ids[0].0).unwrap().is_none());
        // A checkpoint belongs to its own id and plan.
        assert!(load(&plan, "../index").is_err());
        fs::copy(
            location(&plan, &ids[0].0, false).unwrap(),
            location(&plan, &ids[1].0, false).unwrap(),
        )
        .unwrap();
        assert!(load(&plan, &ids[1].0).is_err());
    }
    #[test]
    fn copied_project_keeps_transcripts_and_can_start_an_independent_chat() {
        let source = Fixture::new();
        let copy = Fixture::new();
        let plan = source.plan("plan.ts");
        let copied = copy.plan("plan.ts");
        let mut index = Index::new(&plan);
        let id = index.add("codex").unwrap().id;
        save_index(&plan, &mut index).unwrap();
        save(
            &plan,
            &id,
            "codex",
            &Some("original".into()),
            &[turn("completed")],
            Some("/proj"),
        )
        .unwrap();
        let from = folder(&plan, false).unwrap();
        let to = folder(&copied, true).unwrap();
        for name in ["index.json", &format!("{id}.json")] {
            fs::copy(from.join(name), to.join(name)).unwrap();
        }

        let mut relocated = load_index(&copied).unwrap();
        assert_eq!(relocated.active.as_ref(), Some(&id));
        let new = relocated.add("codex").unwrap();
        save_index(&copied, &mut relocated).unwrap();
        assert_eq!(load_index(&copied).unwrap().active, Some(new.id));
        let restored = load(&copied, &id).unwrap().unwrap();
        assert_eq!(restored.turns[0]["text"], "**Reply**");
        assert!(restored.session.is_none() && restored.session_root.is_none());
        assert_eq!(load_index(&plan).unwrap(), index);
        assert_eq!(
            load(&plan, &id).unwrap().unwrap().session.as_deref(),
            Some("original")
        );
    }

    #[test]
    fn relocation_still_rejects_other_plan_names_and_unknown_versions() {
        let f = Fixture::new();
        let plan = f.plan("plan.ts");
        let file = folder(&plan, true).unwrap().join("index.json");
        let mut index = Index::new(&f.plan("other.ts"));
        fs::write(&file, serde_json::to_vec(&index).unwrap()).unwrap();
        assert!(load_index(&plan).is_err());
        index.path = f.plan("original/plan.ts");
        index.version = 3;
        fs::write(&file, serde_json::to_vec(&index).unwrap()).unwrap();
        assert!(load_index(&plan).is_err());
    }

    #[test]
    fn copied_legacy_chat_migrates_without_resuming_the_original_session() {
        let f = Fixture::new();
        let plan = f.plan("plan.ts");
        let copied = f.plan("copy/plan.ts");
        fs::create_dir(f.0.join("copy")).unwrap();
        legacy(&plan, "codex", &[turn("completed")]);
        fs::copy(
            legacy_location(&plan, "codex").unwrap(),
            folder(&copied, true).unwrap().join("codex.json"),
        )
        .unwrap();
        let id = load_index(&copied).unwrap().active.unwrap();
        let chat = load(&copied, &id).unwrap().unwrap();
        assert!(chat.session.is_none() && chat.session_root.is_none());
        assert_eq!(chat.turns.len(), 1);
    }

    #[test]
    fn session_root_round_trips_and_is_optional() {
        let f = Fixture::new();
        let plan = f.plan("breaktest.config.ts");
        let id = new_id();
        save(
            &plan,
            &id,
            "opencode",
            &Some("s".into()),
            &[],
            Some("/proj"),
        )
        .unwrap();
        let h = load(&plan, &id).unwrap().unwrap();
        assert_eq!(h.session_root.as_deref(), Some("/proj"));
        save(&plan, &id, "opencode", &Some("s".into()), &[], None).unwrap();
        assert!(load(&plan, &id).unwrap().unwrap().session_root.is_none());
    }
    #[test]
    fn interrupted_reply_becomes_stopped_but_session_survives() {
        let f = Fixture::new();
        let plan = f.plan("breaktest.config.ts");
        let id = new_id();
        save(
            &plan,
            &id,
            "codex",
            &Some("resume-me".into()),
            &[turn("running")],
            None,
        )
        .unwrap();
        let h = load(&plan, &id).unwrap().unwrap();
        assert_eq!(h.session.as_deref(), Some("resume-me"));
        assert_eq!(h.turns[0]["status"], "stopped");
        assert_eq!(h.turns[0]["activity"][0]["status"], "stopped");
    }
    #[test]
    fn corruption_is_reported_and_a_new_save_replaces_it() {
        let f = Fixture::new();
        let plan = f.plan("breaktest.config.ts");
        let id = new_id();
        save(
            &plan,
            &id,
            "claude",
            &Some("old".into()),
            &[turn("completed")],
            None,
        )
        .unwrap();
        fs::write(location(&plan, &id, false).unwrap(), "{broken").unwrap();
        assert!(load(&plan, &id).is_err());
        save(&plan, &id, "claude", &None, &[], None).unwrap();
        assert!(load(&plan, &id).unwrap().unwrap().turns.is_empty());
    }
    #[cfg(unix)]
    #[test]
    fn history_is_private_and_symlink_directories_are_refused() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let f = Fixture::new();
        let plan = f.plan("breaktest.config.ts");
        let id = new_id();
        save(&plan, &id, "codex", &None, &[], None).unwrap();
        assert_eq!(
            fs::metadata(location(&plan, &id, false).unwrap())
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
        assert!(load(&f.plan("other.ts"), &id).is_err());
        assert!(save(&f.plan("other.ts"), &id, "codex", &None, &[], None).is_err());
        assert!(load_index(&f.plan("other.ts")).is_err());
    }
    #[test]
    fn tabs_open_close_and_reopen_and_the_list_survives_a_restart() {
        let f = Fixture::new();
        let plan = f.plan("breaktest.config.ts");
        let mut index = load_index(&plan).unwrap();
        assert!(index.chats.is_empty() && index.active.is_none());
        let a = index.add("claude").unwrap();
        let b = index.add("codex").unwrap();
        assert_eq!(index.open, [a.id.clone(), b.id.clone()]);
        // A new tab opens beside the active one.
        index.active = Some(a.id.clone());
        let c = index.add("pi").unwrap();
        assert_eq!(index.open, [a.id.clone(), c.id.clone(), b.id.clone()]);
        assert_eq!(index.active.as_deref(), Some(c.id.as_str()));
        index.entry_mut(&a.id).unwrap().title = "Fix login".into();
        save_index(&plan, &mut index).unwrap();
        let mut again = load_index(&plan).unwrap();
        assert_eq!(again, index);
        // Closing the active tab shows the next one; an empty chat is forgotten.
        again.close(&c.id, true);
        assert_eq!(again.active.as_deref(), Some(b.id.as_str()));
        assert!(again.entry(&c.id).is_none());
        again.close(&b.id, false);
        assert_eq!(again.active.as_deref(), Some(a.id.as_str()));
        assert_eq!(again.open, std::slice::from_ref(&a.id));
        assert!(again.entry(&b.id).is_some());
        again.reopen(&b.id).unwrap();
        assert_eq!(again.open, [a.id.clone(), b.id.clone()]);
        assert!(again.reopen(&c.id).is_err());
        // A list that lost track (an unknown or repeated tab) is repaired on reading.
        again.open.push("not-an-id".into());
        again.open.push(a.id.clone());
        again.active = Some("gone".into());
        let file = folder(&plan, false).unwrap().join("index.json");
        fs::write(&file, serde_json::to_vec(&again).unwrap()).unwrap();
        let repaired = load_index(&plan).unwrap();
        assert_eq!(repaired.open, [a.id.clone(), b.id.clone()]);
        assert_eq!(repaired.active.as_deref(), Some(b.id.as_str()));
    }
    #[test]
    fn only_so_many_tabs_open_and_old_closed_chats_are_forgotten() {
        let f = Fixture::new();
        let plan = f.plan("breaktest.config.ts");
        let mut index = load_index(&plan).unwrap();
        for _ in 0..MAX_OPEN {
            index.add("codex").unwrap();
        }
        assert!(index.add("codex").is_err());
        let first = index.open[0].clone();
        save(&plan, &first, "codex", &None, &[turn("completed")], None).unwrap();
        index.entry_mut(&first).unwrap().updated = 0;
        for id in index.open.clone() {
            index.close(&id, false);
        }
        for _ in 0..MAX_CLOSED - MAX_OPEN + 1 {
            let added = index.add("codex").unwrap();
            index.close(&added.id, false);
        }
        save_index(&plan, &mut index).unwrap();
        assert_eq!(index.chats.len(), MAX_CLOSED);
        assert!(index.entry(&first).is_none());
        assert!(load(&plan, &first).unwrap().is_none());
    }
    #[test]
    fn each_agents_old_chat_becomes_a_tab_of_its_own() {
        let f = Fixture::new();
        let plan = f.plan("breaktest.config.ts");
        let mut first = turn("running");
        first["prompt"] = json!("Explain   what this plan does\nand more");
        first["startedAt"] = json!(1000);
        legacy(&plan, "claude", &[first, turn("completed")]);
        std::thread::sleep(std::time::Duration::from_millis(20));
        legacy(&plan, "codex", &[turn("completed")]);
        legacy(&plan, "pi", &[]);
        let dir = folder(&plan, false).unwrap();
        fs::write(dir.join("opencode.json"), "{broken").unwrap();
        let index = load_index(&plan).unwrap();
        assert_eq!(index.chats.len(), 2);
        assert_eq!(index.open.len(), 2);
        let claude = &index.chats[0];
        assert_eq!(
            (claude.agent.as_str(), claude.title.as_str(), claude.created),
            ("claude", "Explain what this plan does", 1000)
        );
        assert_eq!(index.chats[1].agent, "codex");
        assert_eq!(index.active.as_deref(), Some(index.chats[1].id.as_str()));
        let moved = load(&plan, &claude.id).unwrap().unwrap();
        assert_eq!(moved.session.as_deref(), Some("claude-session"));
        assert_eq!(moved.session_root.as_deref(), Some("/proj"));
        assert_eq!(moved.turns.len(), 2);
        assert_eq!(moved.turns[0]["status"], "stopped");
        // The old files go; one that could not be read stays.
        assert!(!dir.join("claude.json").exists());
        assert!(!dir.join("codex.json").exists());
        assert!(!dir.join("pi.json").exists());
        assert!(dir.join("opencode.json").exists());
        // Once moved, the list is what is read.
        assert_eq!(load_index(&plan).unwrap(), index);
    }
    #[test]
    fn titles_are_the_first_line_shortened_at_a_word() {
        assert_eq!(
            auto_title("\n  Fix   the login flow \nmore"),
            "Fix the login flow"
        );
        let long = auto_title(
            "Translate all remaining JMeter script markers in these files into working TypeScript",
        );
        assert!(long.ends_with('…') && long.chars().count() <= 48, "{long}");
        assert_eq!(long, "Translate all remaining JMeter script markers…");
        assert_eq!(auto_title(""), "");
    }
}

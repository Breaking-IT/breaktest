//! Codex exec streams tool activity over stdout and records its effective model and
//! reasoning effort in the matching session's turn_context record.
use chrono::{DateTime, Local, Utc};
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::PathBuf,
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
        let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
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
        fs::remove_file(path).unwrap();
    }
}

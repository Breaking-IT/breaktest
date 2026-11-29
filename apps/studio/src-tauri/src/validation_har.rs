// "Save as HTTP flow…": the HAR of a browser validation is written beside the recorder's
// files, and Studio's HAR import wizard opens on it. The HAR holds no secret (the converter
// replaces every secret value by a token), but it is a temporary file all the same: the
// frontend discards it when the wizard closes.

use serde_json::Value;
use std::path::{Path, PathBuf};

/// Where the recorder keeps its HAR files.
fn recordings_dir() -> PathBuf {
    bt_recorder::proxy::default_ca_dir()
        .parent()
        .map(|p| p.join("recordings"))
        .unwrap_or_else(|| "recordings".into())
}

/// A flow id as a part of a file name: letters, digits, `_` and `-` only.
fn file_safe(flow: &str) -> String {
    let safe: String = flow
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let safe = safe.trim_matches('-');
    if safe.is_empty() {
        "flow".into()
    } else {
        safe.chars().take(60).collect()
    }
}

fn write_har(dir: &Path, events: &[Value], flow: Option<&str>) -> Result<String, String> {
    let har = bt_import::validation::har(events, flow).map_err(|e| e.to_string())?;
    let text = serde_json::to_string(&har).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let name = format!(
        "validation-{}-{stamp}.har",
        file_safe(flow.unwrap_or("all"))
    );
    let path = dir.join(name);
    std::fs::write(&path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(path.display().to_string())
}

/// Deletes only a `validation-*.har` file directly inside `dir`.
fn discard_har(dir: &Path, path: &str) -> Result<(), String> {
    let path = Path::new(path);
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("not a validation HAR")?;
    let in_dir = match (path.parent().map(Path::canonicalize), dir.canonicalize()) {
        (Some(Ok(parent)), Ok(dir)) => parent == dir,
        // A file that is gone is already discarded.
        (_, Err(_)) | (Some(Err(_)), _) => return Ok(()),
        (None, _) => false,
    };
    if !in_dir || !name.starts_with("validation-") || !name.ends_with(".har") {
        return Err(format!("{} is not a validation HAR", path.display()));
    }
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("cannot delete {}: {e}", path.display())),
    }
}

/// The HAR of one flow of a browser validation (`flow` its id; none for the only one), from
/// the validation's events; written as `validation-<flow>-<time>.har`. Returns its path.
#[tauri::command(async)]
pub fn validation_har(events: Vec<Value>, flow: Option<String>) -> Result<String, String> {
    write_har(&recordings_dir(), &events, flow.as_deref())
}

/// Deletes a file `validation_har` wrote; anything else is refused.
#[tauri::command]
pub fn validation_har_discard(path: String) -> Result<(), String> {
    discard_har(&recordings_dir(), &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_safe() {
        assert_eq!(file_safe("shop"), "shop");
        assert_eq!(file_safe("../etc/passwd"), "etc-passwd");
        assert_eq!(file_safe("a b/c"), "a-b-c");
        assert_eq!(file_safe("///"), "flow");
    }

    #[test]
    fn discards_only_its_own_files() {
        let dir = tempfile::tempdir().unwrap();
        let mine = dir.path().join("validation-shop-1.har");
        std::fs::write(&mine, "{}").unwrap();
        let other = dir.path().join("recording-1.har");
        std::fs::write(&other, "{}").unwrap();
        let outside = tempfile::tempdir().unwrap();
        let elsewhere = outside.path().join("validation-x-1.har");
        std::fs::write(&elsewhere, "{}").unwrap();

        assert!(discard_har(dir.path(), other.to_str().unwrap()).is_err());
        assert!(other.exists());
        assert!(discard_har(dir.path(), elsewhere.to_str().unwrap()).is_err());
        assert!(elsewhere.exists());
        // A name that climbs out of the folder is no file of it.
        let climbing = dir
            .path()
            .join("..")
            .join(outside.path().file_name().unwrap())
            .join("validation-x-1.har");
        assert!(discard_har(dir.path(), climbing.to_str().unwrap()).is_err());
        assert!(elsewhere.exists());

        discard_har(dir.path(), mine.to_str().unwrap()).unwrap();
        assert!(!mine.exists());
        // Gone already: nothing to do.
        discard_har(dir.path(), mine.to_str().unwrap()).unwrap();
    }

    #[test]
    fn a_validation_without_browser_requests_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("recordings");
        assert!(write_har(&sub, &[], None).is_err());
        assert!(!sub.exists() || std::fs::read_dir(&sub).unwrap().next().is_none());
    }

    #[test]
    fn writes_a_har_named_after_the_flow() {
        let dir = tempfile::tempdir().unwrap();
        let events = vec![serde_json::json!({
            "type": "sample", "kind": "request", "name": "GET /", "ok": true, "status": 200,
            "ms": 12.0, "sent": 0, "received": 5, "transaction": "Home",
            "transactionId": "t1", "flowId": "shop", "flowName": "Shop",
            "url": "https://example.com/", "method": "GET", "resourceType": "document",
            "requestHeaders": "", "responseHeaders": "", "startMs": 1.0, "startEpochMs": 1_700_000_000_000u64,
            "requestId": "r1"
        })];
        let path = write_har(dir.path(), &events, Some("shop")).unwrap();
        let name = Path::new(&path).file_name().unwrap().to_str().unwrap();
        assert!(
            name.starts_with("validation-shop-") && name.ends_with(".har"),
            "{name}"
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("example.com"));
        discard_har(dir.path(), &path).unwrap();
        assert!(!Path::new(&path).exists());
    }
}

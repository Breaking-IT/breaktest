//! Publish the edited bundle and its run metadata together. The small journal
//! reconciles the derived catalog if Studio exits between publication and indexing.
use super::*;
use serde::{Deserialize, Serialize};

/// A change to saved runs, as Studio sends it: `{"action": "rename", ...}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum Edit {
    /// Gives a run a new name and description.
    Rename {
        id: String,
        name: String,
        description: String,
    },
    /// Keeps only the samples between `start` and `end` (seconds from the run start), in a
    /// copy of the run when `copy`.
    Trim {
        id: String,
        start: f64,
        end: f64,
        copy: bool,
    },
    /// Deletes the run's raw requests (`raw`, which trimming needs) or its error details.
    Clear { id: String, raw: bool, errors: bool },
    /// Deletes runs.
    Delete { ids: Vec<String> },
}

// Caller owns .edit.lock, including while importing, so all marked older
// stages are abandoned. Unrelated temporary directories are left alone.
pub(super) fn staging_directory(root: &Path) -> Result<tempfile::TempDir> {
    for entry in fs::read_dir(root).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with(".bt-result-stage-")
            && entry.file_type().map_err(|e| e.to_string())?.is_dir()
            && entry.path().join(".bt-stage").is_file()
        {
            fs::remove_dir_all(entry.path()).map_err(|e| e.to_string())?;
        }
    }
    let stage = tempfile::Builder::new()
        .prefix(".bt-result-stage-")
        .tempdir_in(root)
        .map_err(|e| e.to_string())?;
    File::create_new(stage.path().join(".bt-stage")).map_err(|e| e.to_string())?;
    Ok(stage)
}

pub(super) const PENDING: &str = ".index-edits.json";

pub(super) fn ids_to_repair(root: &Path, ids: &[String]) -> Result<()> {
    atomic_json(&root.join(PENDING), &ids)
}

// Called with the catalog lock held. A crashed batch deletion may have moved
// only a subset of its directories. The published directories determine membership.
pub(super) fn recover_index(root: &Path) -> Result<()> {
    recover_replacement(root)?;
    let journal = root.join(PENDING);
    if !journal.exists() {
        return Ok(());
    }
    let ids: Vec<String> = serde_json::from_value(read(&journal)?).map_err(|e| e.to_string())?;
    let mut list = catalog(root)?;
    for id in ids {
        if !valid_id(&id) {
            return Err("Invalid ID in edit journal".into());
        }
        let path = root.join(&id);
        if path.exists() && !path.join("run.json").is_file() {
            continue;
        } // Unmodified import
        list.retain(|row| row["id"] != id);
        if path.is_dir() {
            list.push(catalog_entry(read(&path.join("run.json"))?));
        }
    }
    list.sort_by_key(|row| std::cmp::Reverse(row["startedMs"].as_i64()));
    atomic_json(&root.join("index.json"), &list)?;
    fs::remove_file(journal).map_err(|e| e.to_string())
}

/// Publish metadata and make its index update replayable. Caller holds the catalog lock.
pub(super) fn publish_record(root: &Path, id: &str, row: &Value) -> Result<()> {
    ids_to_repair(root, &[id.to_owned()])?;
    atomic_json(&root.join(id).join("run.json"), row)?;
    recover_index(root)
}

pub(super) fn record(root: &Path, id: &str) -> Result<Value> {
    let row = stored_record(root, id)?;
    if row["status"] == "unfinalized" {
        check_bundle(root, id).map_err(|_| "Run has no finalized data to edit")?;
        let _owner = interrupted_writer(&root.join(id))?.ok_or("Run is still finalizing")?;
        let mut row = stored_record(root, id)?;
        if row["status"] != "unfinalized" {
            return Ok(row);
        }
        let sealed = inspect(root, id)?.0;
        for field in ["status", "totals", "maxVus"] {
            row[field] = sealed[field].clone();
        }
        return Ok(row);
    }
    Ok(row)
}

// The DB holds this same exclusive lock throughout a live run.
pub(super) fn interrupted_writer(dir: &Path) -> Result<Option<File>> {
    let lock = File::options()
        .write(true)
        .open(dir.join("data/writer.lock"))
        .map_err(|e| e.to_string())?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(lock)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e.to_string()),
    }
}

pub(super) fn stored_record(root: &Path, id: &str) -> Result<Value> {
    if !valid_id(id) {
        return Err("Invalid run ID".into());
    }
    let dir = root.join(id);
    if dir.is_symlink() || !dir.is_dir() {
        return Err("Saved run no longer exists".into());
    }
    let row = if dir.join("run.json").is_file() {
        read(&dir.join("run.json"))?
    } else {
        check_bundle(root, id)?;
        inspect(root, id)?.0
    };
    if row["id"] != id {
        return Err("Run identity mismatch".into());
    }
    Ok(row)
}

pub(super) fn edit_history(root: &Path, edit: Edit) -> Result<()> {
    if root.is_symlink() || !root.is_dir() {
        return Err("Invalid results directory".into());
    }
    // Replays can take time. Run start and finalization need only the catalog
    // lock, which this editor takes briefly when publishing its finished work.
    let _editing = lock_file(&root.join(".edit.lock"))?;
    if root.join(REPLACING).exists() {
        drop(lock_catalog(root)?);
    }
    match edit {
        Edit::Rename {
            id,
            name,
            description,
        } => {
            let _catalog = lock_catalog(root)?;
            let mut row = record(root, &id)?;
            if name.trim().is_empty() {
                return Err("Enter a run name".into());
            }
            row["name"] = json!(name.trim());
            row["description"] = json!(description);
            publish_record(root, &id, &row)?;
        }
        Edit::Delete { ids } => {
            if ids.is_empty() {
                return Err("Select at least one run".into());
            }
            let _view = lock_file(&root.join(PUBLICATION_LOCK))?;
            let _catalog = lock_catalog(root)?;
            let mut unique = std::collections::HashSet::new();
            for id in &ids {
                if !unique.insert(id) {
                    return Err("Duplicate run ID".into());
                }
                if stored_record(root, id)?["status"] == "unfinalized" {
                    // Local runs acquire their writer lock before publishing metadata and
                    // never reopen an interrupted ID. The catalog and publication locks
                    // serialize edits. Release this probe before moving the directory:
                    // Windows cannot rename a tree containing an open child file.
                    drop(
                        interrupted_writer(&root.join(id))?
                            .ok_or("Wait for the run to finish before deleting it")?,
                    );
                }
            }
            let trash = staging_directory(root)?;
            ids_to_repair(root, &ids)?;
            for id in &ids {
                fs::rename(root.join(id), trash.path().join(id))
                    .map_err(|e| format!("Moving run {id} to trash: {e}"))?;
                dashboard_cache::remove_external(root, id)?;
            }
            recover_index(root)?;
            drop(_catalog);
            trash.close().map_err(|e| e.to_string())?;
            return Ok(());
        }
        Edit::Clear { id, raw, errors } => {
            let mut streams = Vec::new();
            if raw {
                streams.push("requests_raw");
            }
            if errors {
                streams.push("requests_error");
            }
            if streams.is_empty() {
                return Err("Select data to clear".into());
            }
            rewrite(root, &id, None, &streams)?;
        }
        Edit::Trim {
            id,
            start,
            end,
            copy,
        } => {
            if !start.is_finite() || !end.is_finite() || start < 0.0 || end <= start {
                return Err("End must be after start, in elapsed seconds".into());
            }
            rewrite(root, &id, Some((start, end, copy)), &[])?;
        }
    }
    Ok(())
}

fn rewrite(root: &Path, id: &str, trim: Option<(f64, f64, bool)>, streams: &[&str]) -> Result<()> {
    let mut row = record(root, id)?;
    let staging = staging_directory(root)?;
    let stage = staging.path();
    let source = stage.join(".source");
    let bundle = bt_local_db::Embedded::snapshot_bundle(root, id, &source)?;
    let mut target = id.to_owned();
    if let Some((start, end, copy)) = trim {
        let origin = row["trimOriginUs"]
            .as_i64()
            .or_else(|| bundle["origin_us"].as_i64())
            .ok_or("Missing run origin")?;
        let duration = row["seconds"].as_f64().unwrap_or_else(|| {
            (bundle["frontier_us"].as_i64().unwrap_or(origin) - origin) as f64 / 1e6
        });
        let duration = if row["trimOriginUs"].is_null() {
            let started = row["startedMs"]
                .as_i64()
                .unwrap_or(origin / 1000 + 946_684_800_000);
            let ended = row["endedMs"].as_i64().unwrap_or(started);
            duration.max((ended - started) as f64 / 1000.0)
        } else {
            duration
        };
        if end > duration + 0.000001 {
            return Err(format!("End exceeds the run duration ({duration:.3} s)"));
        }
        if row["rawCleared"] == true {
            return Err("Trimming requires the original raw requests".into());
        }
        if row["totals"]["requests"]["count"].as_u64().unwrap_or(0) > 0
            && !bt_local_db::Embedded::has_request_blocks(&source)?
        {
            return Err("Trimming requires the original raw requests".into());
        }
        if copy {
            target = format!("bt-{}", run::key()?);
        }
        let at = |t: f64| origin.saturating_add((t * 1e6).round() as i64);
        let result = bt_local_db::Embedded::rewrite_snapshot(
            &source,
            &stage.join(&target),
            id,
            &target,
            Some((at(start), at(end))),
            &[],
        )?;
        let db = bt_local_db::Embedded::open(stage, run::key()?, true)?;
        let from = result["start_us"].as_i64().ok_or("Missing trimmed start")?;
        let to = result["end_us"].as_i64().ok_or("Missing trimmed end")?;
        let (info, _) = inspect(stage, &target)?;
        let bounds = db.admin(
            &format!("/runs/{target}/query"),
            &json!({"table":"summary_bounds"}),
        )?;
        for field in ["status", "totals", "maxVus"] {
            row[field] = info[field].clone();
        }
        for field in ["droppedArrivals", "scriptErrors", "error", "interrupted"] {
            row.as_object_mut().unwrap().remove(field);
        }
        let marker = &result["bundle"];
        row["coverage"] = json!({
            "frontier":marker["frontier_us"].as_i64().map(|us| us / 1_000_000),
            "sealed":true,"gaps":marker["gaps"],"unknown_coverage":marker["unknown"],
            "run_complete":row["status"] != "incomplete"
        });
        row.as_object_mut().unwrap().remove("thresholdBaseline");
        row["trimOriginUs"] = json!(from);
        row["id"] = json!(target);
        if copy {
            row["name"] = json!(format!("{} (trimmed)", row["name"].as_str().unwrap_or(id)));
        }
        const PG_MS: i64 = 946_684_800_000;
        row["seconds"] = json!((to - from) as f64 / 1e6);
        row["startedMs"] = json!(from / 1000 + PG_MS);
        row["endedMs"] = json!(to / 1000 + PG_MS);
        for (field, key) in [("firstSampleMs", "min_us"), ("lastSampleMs", "max_us")] {
            row[field] = json!(bounds[key].as_i64().map(|us| us / 1000 + PG_MS));
        }
    } else {
        bt_local_db::Embedded::rewrite_snapshot(&source, &stage.join(id), id, id, None, streams)?;
        if streams.contains(&"requests_raw") {
            row["rawCleared"] = json!(true);
        }
        if streams.contains(&"requests_error") {
            row["errorsCleared"] = json!(true);
        }
    }
    let published = stage.join("published.run");
    fs::create_dir(&published).map_err(|e| e.to_string())?;
    fs::rename(stage.join(&target), published.join("data")).map_err(|e| e.to_string())?;
    let log_name = bt_sink::RUN_LOG_FILE;
    let original = root.join(id).join(log_name);
    if fs::symlink_metadata(&original).is_ok_and(|m| m.is_file()) {
        fs::copy(original, published.join(log_name)).map_err(|e| e.to_string())?;
    }
    atomic_json(&published.join("run.json"), &row)?;
    let _publication = lock_file(&root.join(PUBLICATION_LOCK))?;
    let _catalog = lock_catalog(root)?;
    ids_to_repair(root, std::slice::from_ref(&target))?;
    if target == id {
        if bt_local_db::Embedded::replace_directory(&published, &root.join(id)).is_err() {
            portable_replace(root, id, &published)?;
        }
        dashboard_cache::remove_external(root, id)?;
    } else {
        fs::rename(published, root.join(target)).map_err(|e| e.to_string())?;
    }
    recover_index(root)
}

const REPLACING: &str = ".bt-replacement.json";
const PUBLICATION_LOCK: &str = ".bt-publication.lock";

/// Share an existing editor's lock without creating files or replaying a journal.
pub(super) fn existing_publication_lock(root: &Path) -> Result<Option<File>> {
    let file = match File::open(root.join(PUBLICATION_LOCK)) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    file.lock_shared().map_err(|e| e.to_string())?;
    Ok(Some(file))
}

pub(super) fn read_publication(root: &Path) -> Result<Option<File>> {
    if !root.is_dir() {
        return Ok(None);
    }
    let path = root.join(PUBLICATION_LOCK);
    let file = match File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
    {
        Ok(file) => file,
        Err(e)
            if e.kind() == ErrorKind::PermissionDenied
                || e.kind() == ErrorKind::ReadOnlyFilesystem =>
        {
            match File::open(&path) {
                Ok(file) => file,
                Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e.to_string()),
            }
        }
        Err(e) => return Err(e.to_string()),
    };
    file.lock_shared().map_err(|e| e.to_string())?;
    if root.join(REPLACING).exists() {
        drop(lock_catalog(root)?);
    }
    Ok(Some(file))
}

// Filesystems without atomic directory exchange use the catalog journal and a
// reserved backup. All dashboard readers share the publication lock; the editor
// takes it exclusively only for publication. A crash before the new directory
// appears restores the old one on next access.
fn portable_replace(root: &Path, id: &str, staged: &Path) -> Result<()> {
    let backup = root.join(format!(".bt-previous-{id}"));
    if fs::symlink_metadata(&backup).is_ok() {
        return Err("A replacement backup already exists".into());
    }
    atomic_json(&root.join(REPLACING), &id)?;
    fs::rename(root.join(id), &backup).map_err(|e| e.to_string())?;
    let result = fs::rename(staged, root.join(id));
    recover_replacement(root)?;
    result.map_err(|e| e.to_string())
}

fn recover_replacement(root: &Path) -> Result<()> {
    let journal = root.join(REPLACING);
    if !journal.exists() {
        return Ok(());
    }
    let value = read(&journal)?;
    let id = value
        .as_str()
        .filter(|id| valid_id(id))
        .ok_or("Invalid replacement journal")?;
    let dest = root.join(id);
    let backup = root.join(format!(".bt-previous-{id}"));
    if dest.is_dir() {
        #[cfg(unix)]
        File::open(root)
            .and_then(|dir| dir.sync_all())
            .map_err(|e| e.to_string())?;
        if backup.is_dir() {
            fs::remove_dir_all(backup).map_err(|e| e.to_string())?;
        }
    } else {
        fs::rename(backup, dest).map_err(|e| e.to_string())?;
    }
    fs::remove_file(journal).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_one_record_leaves_pending_edits_and_other_runs_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for id in ["wanted", "other"] {
            fs::create_dir(root.join(id)).unwrap();
            atomic_json(
                &root.join(id).join("run.json"),
                &json!({"id":id,"status":"finished"}),
            )
            .unwrap();
        }
        ids_to_repair(root, &["other".into()]).unwrap();
        atomic_json(&root.join(REPLACING), &json!("other")).unwrap();
        assert_eq!(super::super::record(root, "wanted").unwrap().id(), "wanted");
        assert!(root.join(PENDING).is_file());
        assert!(root.join(REPLACING).is_file());
        assert!(!root.join("index.json").exists());
        assert!(!root.join(PUBLICATION_LOCK).exists());
        assert!(!root.join(".index.lock").exists());
    }

    #[test]
    fn a_held_directory_names_the_runs_to_copy_and_not_one_being_written() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        assert!(hold(&root.join("missing")).unwrap().is_none());
        for id in ["done", "live"] {
            fs::create_dir_all(root.join(id).join("data")).unwrap();
            atomic_json(
                &root.join(id).join("run.json"),
                &json!({"id":id,"status":"finished"}),
            )
            .unwrap();
            File::create(root.join(id).join("data/writer.lock")).unwrap();
        }
        // Not runs: a folder of the user's, and an edit's stage.
        fs::create_dir(root.join("notes")).unwrap();
        fs::create_dir(root.join(".bt-result-stage-x")).unwrap();
        // What an interrupted edit left is settled first, as listing does.
        ids_to_repair(root, &["done".into()]).unwrap();
        let writer = File::options()
            .write(true)
            .open(root.join("live/data/writer.lock"))
            .unwrap();
        writer.lock().unwrap();
        let held = hold(root).unwrap().unwrap();
        assert!(!root.join(PENDING).exists());
        assert_eq!(
            held.runs().unwrap(),
            HeldRuns {
                saved: vec!["done".into()],
                writing: vec!["live".into()]
            }
        );
        drop(writer);
        assert_eq!(held.runs().unwrap().saved, ["done", "live"]);
        for name in [
            ".index.lock",
            ".edit.lock",
            PUBLICATION_LOCK,
            PENDING,
            REPLACING,
            ".bt-result-stage-x",
            ".bt-previous-done",
            ".publish-done.lock",
            ".tmpAbC123",
        ] {
            assert!(working_entry(name), "{name}");
        }
        for name in [
            "index.json",
            "done",
            ".done-studio-dashboard-v1.zst",
            "notes",
        ] {
            assert!(!working_entry(name), "{name}");
        }
    }

    #[test]
    fn portable_publication_recovers_interrupted_moves() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let id = "sample";
        let dest = root.join(id);
        let staged = root.join("staged");
        for (dir, value) in [(&dest, "old"), (&staged, "new")] {
            fs::create_dir(dir).unwrap();
            fs::write(dir.join("version"), value).unwrap();
        }
        let backup = root.join(".bt-previous-sample");
        atomic_json(&root.join(REPLACING), &id).unwrap();
        fs::rename(&dest, backup).unwrap();
        drop(read_publication(root).unwrap());
        assert_eq!(fs::read(dest.join("version")).unwrap(), b"old");
        portable_replace(root, id, &staged).unwrap();
        assert_eq!(fs::read(dest.join("version")).unwrap(), b"new");
        assert!(portable_replace(root, id, &staged).is_err());
        assert_eq!(fs::read(dest.join("version")).unwrap(), b"new");
    }
}

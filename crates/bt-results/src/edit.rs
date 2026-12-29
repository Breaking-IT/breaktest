//! Publish the edited bundle and its run metadata together. The small journal
//! reconciles the derived catalog if Studio exits between publication and indexing.
use super::*;
use serde::{Deserialize, Serialize};

/// A change to saved runs, as Studio sends it: `{"action": "rename", ...}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum Edit {
    /// Replace the Markdown the editor opened, or append under the same lock for Chat.
    Summary {
        id: String,
        previous: String,
        markdown: String,
    },
    AppendSummary {
        id: String,
        markdown: String,
    },
    /// Gives a run a new name and description.
    Rename {
        id: String,
        name: String,
        description: String,
    },
    /// Studio's evaluation of the saved measurements, in the engine's verdict format.
    #[serde(rename_all = "camelCase")]
    Thresholds {
        id: String,
        trim_origin_us: Option<i64>,
        seconds: Option<f64>,
        results: Vec<Value>,
        /// Verdicts on server metrics. Absent: the run keeps those it has.
        #[serde(default)]
        server_limits: Option<Vec<Value>>,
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
    Clear {
        id: String,
        raw: bool,
        errors: bool,
    },
    /// Deletes runs.
    Delete {
        ids: Vec<String>,
    },
    /// Pins a note to a point of a graph. Works while the run is still live.
    #[serde(rename_all = "camelCase")]
    AddAnnotation {
        id: String,
        graph: String,
        annotation: NewAnnotation,
    },
    /// Changes the text of a note.
    #[serde(rename_all = "camelCase")]
    UpdateAnnotation {
        id: String,
        graph: String,
        annotation_id: String,
        text: String,
    },
    /// Removes a note.
    #[serde(rename_all = "camelCase")]
    DeleteAnnotation {
        id: String,
        graph: String,
        annotation_id: String,
    },
}

/// A note as Studio sends it: the frontend's ID and the point it is pinned to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewAnnotation {
    pub id: String,
    pub text: String,
    pub timestamp: String,
    pub value: f64,
    pub y_axis_index: u8,
    /// Seconds on a graph whose time axis is elapsed time (a comparison), as enterprise stores
    /// a note on a value x-axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_value: Option<f64>,
}

/// UTC ISO 8601 with milliseconds, like `2026-12-04T10:11:12.345Z`.
fn iso_utc(ms: u64) -> String {
    let days = (ms / 86_400_000) as i64;
    let rest = ms % 86_400_000;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rest / 3_600_000,
        rest / 60_000 % 60,
        rest / 1000 % 60,
        rest % 1000
    )
}

fn user() -> String {
    ["USER", "USERNAME"]
        .iter()
        .find_map(|name| std::env::var(name).ok())
        .unwrap_or_default()
}

fn note_text(text: &str) -> Result<&str> {
    let text = text.trim();
    match text.chars().count() {
        0 => Err("Enter a note".into()),
        1..=5000 => Ok(text),
        _ => Err("A note can have at most 5000 characters".into()),
    }
}

/// Changes `graphAnnotations` in the run's run.json. Unlike `record`, this accepts a live run:
/// the engine's writer lock is not needed, only the catalog lock that `Run::finish` also takes.
fn annotate(
    root: &Path,
    id: &str,
    graph: &str,
    create: bool,
    change: impl FnOnce(&mut Vec<Value>) -> Result<()>,
) -> Result<()> {
    if graph.is_empty() || graph.chars().count() > 128 {
        return Err("Invalid graph".into());
    }
    let _catalog = lock_catalog(root)?;
    let mut row = stored_record(root, id)?;
    if !row["graphAnnotations"].is_object() {
        row["graphAnnotations"] = json!({});
    }
    let entry = &mut row["graphAnnotations"][graph];
    if !entry.is_object() {
        if !create {
            return Err("Annotation not found".into());
        }
        *entry = json!({"comment":"","authors":[],"annotations":[]});
    }
    if !entry["annotations"].is_array() {
        entry["annotations"] = json!([]);
    }
    let Some(list) = entry["annotations"].as_array_mut() else {
        return Err("Invalid annotations".into());
    };
    change(list)?;
    atomic_json(&root.join(id).join("run.json"), &row)
}

fn find<'a>(list: &'a mut [Value], id: &str) -> Result<&'a mut Value> {
    list.iter_mut()
        .find(|note| note["id"] == id)
        .ok_or_else(|| "Annotation not found".into())
}

fn annotation_edit(root: &Path, edit: Edit) -> Result<()> {
    match edit {
        Edit::AddAnnotation {
            id,
            graph,
            annotation: note,
        } => {
            let text = note_text(&note.text)?.to_owned();
            if note.id.is_empty() || note.id.chars().count() > 64 {
                return Err("Invalid annotation ID".into());
            }
            if !note.value.is_finite() {
                return Err("Invalid annotation value".into());
            }
            if note.y_axis_index > 1 {
                return Err("Invalid annotation axis".into());
            }
            if note.timestamp.is_empty() || note.x_value.is_some_and(|x| !x.is_finite()) {
                return Err("Invalid annotation time".into());
            }
            annotate(root, &id, &graph, true, |list| {
                if list.iter().any(|existing| existing["id"] == note.id) {
                    return Err("Annotation already exists".into());
                }
                let (by, at) = (user(), iso_utc(millis()));
                let mut stored = json!({
                    "id":note.id,"text":text,"timestamp":note.timestamp,"value":note.value,
                    "yAxisIndex":note.y_axis_index,
                    "createdBy":by,"createdAt":at
                });
                if let Some(x) = note.x_value {
                    stored["xValue"] = json!(x);
                }
                list.push(stored);
                Ok(())
            })
        }
        Edit::UpdateAnnotation {
            id,
            graph,
            annotation_id,
            text,
        } => {
            let text = note_text(&text)?.to_owned();
            annotate(root, &id, &graph, false, |list| {
                let note = find(list, &annotation_id)?;
                note["text"] = json!(text);
                note["updatedBy"] = json!(user());
                note["updatedAt"] = json!(iso_utc(millis()));
                Ok(())
            })
        }
        Edit::DeleteAnnotation {
            id,
            graph,
            annotation_id,
        } => annotate(root, &id, &graph, false, |list| {
            find(list, &annotation_id)?;
            list.retain(|note| note["id"] != annotation_id);
            Ok(())
        }),
        _ => unreachable!(),
    }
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
        let sealed = inspect(root, id)?;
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
        inspect(root, id)?
    };
    if row["id"] != id {
        return Err("Run identity mismatch".into());
    }
    Ok(row)
}

fn write_summary(root: &Path, id: &str, previous: Option<String>, markdown: String) -> Result<()> {
    let _catalog = lock_catalog(root)?;
    let mut row = stored_record(root, id)?;
    if row["status"] == "unfinalized" {
        return Err("Wait for the run to finish before editing the summary".into());
    }
    let current = row["summaryMarkdown"].as_str().unwrap_or_default();
    let text = match previous {
        Some(original) if original != current => {
            return Err(
                "Summary changed. Copy your draft and reopen the summary to see the latest text."
                    .into(),
            );
        }
        None if markdown.trim().is_empty() => return Err("Enter text to append".into()),
        None if !current.is_empty() => format!("{current}\n\n{markdown}"),
        _ => markdown,
    };
    if text.len() > 64 * 1024 {
        return Err("Summary exceeds 64 KiB".into());
    }
    row["summaryMarkdown"] = json!(text);
    atomic_json(&root.join(id).join("run.json"), &row)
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
    if let Edit::AddAnnotation { .. }
    | Edit::UpdateAnnotation { .. }
    | Edit::DeleteAnnotation { .. } = edit
    {
        return annotation_edit(root, edit);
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
        Edit::Thresholds {
            id,
            trim_origin_us,
            seconds,
            results,
            server_limits,
        } => {
            let _catalog = lock_catalog(root)?;
            let mut row = stored_record(root, &id)?;
            let threshold_failure = row["thresholds"].as_array().is_some_and(|rules| {
                rules.iter().any(|r| {
                    r["passed"] == false
                        && (r["reason"].is_null()
                            || matches!(
                                r["reason"].as_str(),
                                Some("no matching samples" | "no successful samples")
                            ))
                })
            });
            let limit_failed = |row: &Value| {
                row["serverLimits"]
                    .as_array()
                    .is_some_and(|rules| rules.iter().any(|r| r["passed"] == false))
            };
            let stopped = row["status"] == "stopped";
            if !row["totals"].is_object()
                || row["recovered"] == true
                || !row["error"].is_null()
                || row["scriptErrors"].as_u64().unwrap_or(0) > 0
                || !(stopped
                    || row["status"] == "finished"
                    || (row["status"] == "failed" && (threshold_failure || limit_failed(&row))))
            {
                return Err(
                    "Cannot evaluate an incomplete run or a run with execution errors".into(),
                );
            }
            if row["trimOriginUs"].as_i64() != trim_origin_us
                || row["seconds"]
                    .as_f64()
                    .zip(seconds)
                    .is_some_and(|(a, b)| (a - b).abs() > 0.0000005)
            {
                return Err("Run duration changed. Reopen the run to evaluate it again.".into());
            }
            let limits = server_limits.as_deref().unwrap_or_default();
            if (results.is_empty() && limits.is_empty())
                || limits.iter().any(|r| {
                    r["scope"] != "server"
                        || !r["passed"].is_boolean()
                        || !r["limit"].is_number()
                        || !r["name"].is_string()
                        || !r["metric"].is_string()
                        || !(r["observed"].is_number() || r["passed"] == false)
                })
                || results.iter().any(|r| {
                    !r["passed"].is_boolean()
                        || !r["limit"].is_number()
                        || !r["metric"].is_string()
                        || !matches!(
                            r["scope"].as_str(),
                            Some("transaction" | "request" | "test")
                        )
                        || !(r["observed"].is_number()
                            || (r["passed"] == false
                                && matches!(
                                    r["reason"].as_str(),
                                    Some("no matching samples" | "no successful samples")
                                )))
                })
            {
                return Err("Invalid threshold results".into());
            }
            if let Some(limits) = server_limits {
                row["serverLimits"] = Value::Array(limits);
                if row["serverLimits"] == json!([]) {
                    row.as_object_mut().unwrap().remove("serverLimits");
                }
            }
            if !stopped {
                row["status"] =
                    if limit_failed(&row) || results.iter().any(|r| r["passed"] == false) {
                        json!("failed")
                    } else {
                        json!("finished")
                    };
            }
            row["thresholds"] = Value::Array(results);
            // Only measurements without the warm-up can back the edited verdicts.
            let drops = row["thresholdDroppedArrivals"].is_number();
            if row["thresholdBaseline"]
                .as_array()
                .is_none_or(|rows| rows.is_empty() && !drops)
            {
                row.as_object_mut()
                    .unwrap()
                    .remove("thresholdWarmupSeconds");
            }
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
        Edit::Summary {
            id,
            previous,
            markdown,
        } => write_summary(root, &id, Some(previous), markdown)?,
        Edit::AppendSummary { id, markdown } => write_summary(root, &id, None, markdown)?,
        Edit::AddAnnotation { .. }
        | Edit::UpdateAnnotation { .. }
        | Edit::DeleteAnnotation { .. } => unreachable!(),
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
        // The store ends its copy at its last whole second of data, which can
        // come before the run's recorded end. The copy lasts the window asked
        // for, as the original lasts its recorded time.
        let to = result["end_us"]
            .as_i64()
            .ok_or("Missing trimmed end")?
            .max(at(end));
        let info = inspect(stage, &target)?;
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
        // These describe the whole run, not the part that is left.
        for field in [
            "thresholdBaseline",
            "thresholdDroppedArrivals",
            "serverLimits",
        ] {
            row.as_object_mut().unwrap().remove(field);
        }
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
    super::monitoring::rewrite(&root.join(id), &published, &row, trim.is_some())?;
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
pub(super) const PUBLICATION_LOCK: &str = ".bt-publication.lock";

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

    fn plain_run(root: &Path, id: &str) {
        fs::create_dir(root.join(id)).unwrap();
        atomic_json(
            &root.join(id).join("run.json"),
            &json!({"id":id,"status":"finished"}),
        )
        .unwrap();
    }

    fn act(root: &Path, edit: Value) -> Result<()> {
        edit_history(
            root,
            serde_json::from_value(edit).map_err(|e| e.to_string())?,
        )
    }

    fn add(id: &str, note: &str, text: &str) -> Value {
        json!({"action":"addAnnotation","id":id,"graph":"virtualUsers","annotation":
            {"id":note,"text":text,"timestamp":"2026-12-04T10:11:12.345Z","value":412.5,"yAxisIndex":0}})
    }

    fn notes(root: &Path, id: &str) -> Value {
        super::super::annotations(root, id).unwrap()["virtualUsers"]["annotations"].clone()
    }

    #[test]
    fn iso_time_has_milliseconds_and_utc() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_utc(1_780_568_472_345), "2026-06-04T10:21:12.345Z");
        assert_eq!(iso_utc(951_782_400_000), "2000-02-29T00:00:00.000Z");
    }

    #[test]
    fn annotations_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        plain_run(root, "r1");
        assert_eq!(super::super::annotations(root, "r1").unwrap(), json!({}));
        act(root, add("r1", "n1", "  first  ")).unwrap();
        let list = notes(root, "r1");
        assert_eq!(list[0]["text"], "first");
        assert_eq!(list[0]["yAxisIndex"], 0);
        assert!(list[0]["createdAt"].as_str().unwrap().ends_with('Z'));
        assert!(list[0]["updatedAt"].is_null());
        let graph = &super::super::annotations(root, "r1").unwrap()["virtualUsers"];
        assert_eq!(graph["comment"], "");
        assert_eq!(graph["authors"], json!([]));
        act(root, add("r1", "n2", "second")).unwrap();
        act(root, json!({"action":"updateAnnotation","id":"r1","graph":"virtualUsers","annotationId":"n1","text":"changed"})).unwrap();
        let list = notes(root, "r1");
        assert_eq!(list[0]["text"], "changed");
        assert!(list[0]["updatedAt"].is_string());
        assert!(list[1]["updatedAt"].is_null());
        for note in ["n1", "n2"] {
            act(root, json!({"action":"deleteAnnotation","id":"r1","graph":"virtualUsers","annotationId":note})).unwrap();
        }
        assert_eq!(notes(root, "r1"), json!([]));
        assert!(!root.join("index.json").exists());
        // A comparison's note: kept on test A under enterprise's "comparison:<B>:<graph>",
        // with the elapsed second it was made at.
        let mut compared = add("r1", "n3", "compared");
        compared["graph"] = json!("comparison:r2:virtualUsers");
        compared["annotation"]["xValue"] = json!(12.5);
        act(root, compared).unwrap();
        let stored = &super::super::annotations(root, "r1").unwrap()["comparison:r2:virtualUsers"];
        assert_eq!(stored["annotations"][0]["xValue"], 12.5);
        assert_eq!(notes(root, "r1"), json!([]));
    }

    #[test]
    fn annotation_validation() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        plain_run(root, "r1");
        act(root, add("r1", "n1", "ok")).unwrap();
        let error = |edit: Value| act(root, edit).unwrap_err();
        assert_eq!(error(add("r1", "n2", "   ")), "Enter a note");
        assert!(error(add("r1", "n2", &"x".repeat(5001))).contains("5000"));
        assert_eq!(error(add("r1", "n1", "dup")), "Annotation already exists");
        assert!(error(add("r1", "", "x")).contains("ID"));
        assert!(error(add("r1", &"i".repeat(65), "x")).contains("ID"));
        let mut bad = add("r1", "n2", "x");
        bad["annotation"]["yAxisIndex"] = json!(2);
        assert!(error(bad).contains("axis"));
        let mut bad = add("r1", "n2", "x");
        bad["annotation"]["timestamp"] = json!("");
        assert!(error(bad).contains("time"));
        let mut bad = add("r1", "n2", "x");
        bad["graph"] = json!("");
        assert!(error(bad).contains("graph"));
        let mut bad = add("r1", "n2", "x");
        bad["annotation"]["value"] = json!(f64::NAN);
        assert!(act(root, bad).is_err());
        for edit in [
            json!({"action":"updateAnnotation","id":"r1","graph":"virtualUsers","annotationId":"nope","text":"x"}),
            json!({"action":"updateAnnotation","id":"r1","graph":"other","annotationId":"n1","text":"x"}),
            json!({"action":"deleteAnnotation","id":"r1","graph":"virtualUsers","annotationId":"nope"}),
            json!({"action":"deleteAnnotation","id":"r1","graph":"other","annotationId":"n1"}),
        ] {
            assert_eq!(error(edit), "Annotation not found");
        }
        assert!(super::super::annotations(root, "r1").unwrap()["other"].is_null());
        assert!(
            serde_json::from_value::<Edit>(json!({"action":"deleteAnnotation","id":"r1","graph":"g","annotationId":"a","extra":1}))
                .is_err()
        );
        assert_eq!(notes(root, "r1").as_array().unwrap().len(), 1);
    }

    /// A live run whose writer has sent nothing yet; `finish` hands over one sample.
    fn start(root: &Path) -> (Run, bt_writer_db::Writer, bt_writer_db::Config) {
        let mut config = bt_writer_db::Config {
            url: String::new(),
            local: None,
            run_id: String::new(),
            token: String::new(),
            location: "test".into(),
            node_name: "test".into(),
            error_details: false,
            response_bodies: false,
            queue_bytes: bt_writer_db::DEFAULT_QUEUE_BYTES,
        };
        let run = Run::start(root.to_owned(), "load", "Run", "", &mut config).unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let writer = bt_writer_db::Writer::start(config.clone(), 1, stop).unwrap();
        (run, writer, config)
    }

    fn finish((run, writer, config): (Run, bt_writer_db::Writer, bt_writer_db::Config)) {
        let mut rows = bt_writer_db::Rows::new(&config);
        rows.request(
            &bt_writer_db::RequestRow {
                // Keep the sample inside the first half-second even when setup is slow.
                end: SystemTime::UNIX_EPOCH
                    + std::time::Duration::from_millis(run.started_ms() as u64 + 10),
                transaction: None,
                name: "Sample",
                ok: true,
                sent: 1,
                received: 2,
                code: "200",
                connect: None,
                latency: std::time::Duration::from_millis(1),
                elapsed: std::time::Duration::from_millis(2),
            },
            None,
        );
        let chunk = rows.take();
        let message = bt_writer_db::Message::Rows {
            worker: 0,
            chunk,
            last: true,
        };
        writer.sender().send(message).unwrap();
        writer.finish().unwrap();
        let outcome = Outcome {
            fields: vec![("seconds", json!(1.0))],
            delivered: Ok(()),
            failed: false,
            thresholds_failed: false,
        };
        run.finish(&Ok(outcome), false).unwrap();
    }

    #[test]
    fn thresholds_can_be_added_and_replaced_without_changing_samples() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let live = start(root);
        let id = live.0.id().to_owned();
        let evaluate = |limit: u32| {
            act(
                root,
                json!({"action":"thresholds","id":id,"seconds":1.0,
                "results":[{"scope":"request","metric":"p95Ms","condition":"<=",
                    "limit":limit,"observed":2,"passed":2 <= limit}]}),
            )
        };
        assert!(evaluate(1).is_err());
        finish(live);
        let dashboard = || -> Value {
            serde_json::from_str(super::super::dashboard(root, &id).unwrap().json()).unwrap()
        };
        let before = dashboard();
        assert!(before["summary"]["thresholds"].is_null());
        act(
            root,
            json!({"action":"thresholds","id":id,"seconds":1.0,
            "results":[{"scope":"request","metric":"p95Ms","condition":"<=",
                "limit":2,"observed":null,"passed":false,"reason":"no successful samples"}]}),
        )
        .unwrap();
        assert_eq!(stored_record(root, &id).unwrap()["status"], "failed");
        for (limit, status) in [(1, "failed"), (3, "finished")] {
            evaluate(limit).unwrap();
            let after = dashboard();
            let list = super::super::list(root).unwrap();
            assert_eq!(list[0].status().as_str(), status);
            assert_eq!(
                after["summary"]["thresholds"],
                *list[0].get("thresholds").unwrap()
            );
            assert_eq!(after["summary"]["thresholds"][0]["passed"], limit >= 2);
            assert_eq!(before["ticks"], after["ticks"]);
            assert_eq!(before["finalStatistics"], after["finalStatistics"]);
        }
        // A failed limit on a server keeps the run failed, whatever the thresholds say.
        let mut row = stored_record(root, &id).unwrap();
        row["status"] = json!("failed");
        row["serverLimits"] = json!([{"scope":"server","name":"db","metric":"Average CPU (%)",
            "condition":"<=","limit":80,"observed":91,"passed":false}]);
        atomic_json(&root.join(&id).join("run.json"), &row).unwrap();
        evaluate(3).unwrap();
        assert_eq!(stored_record(root, &id).unwrap()["status"], "failed");
        assert_eq!(dashboard()["summary"]["serverLimits"][0]["observed"], 91);
        // The warm-up describes the verdicts while the measurements without it are there.
        for (baseline, drops, retained) in [
            (json!([{}]), Value::Null, true),
            (json!([]), Value::Null, false),
            (json!([]), json!(0), true),
            (Value::Null, json!(0), false),
        ] {
            let mut row = stored_record(root, &id).unwrap();
            row["thresholdWarmupSeconds"] = json!(60.0);
            row["thresholdBaseline"] = baseline;
            row["thresholdDroppedArrivals"] = drops;
            atomic_json(&root.join(&id).join("run.json"), &row).unwrap();
            evaluate(3).unwrap();
            let after = dashboard();
            assert_eq!(
                after["summary"]["thresholdWarmupSeconds"].is_number(),
                retained
            );
        }
        // Limits can be judged again, also without thresholds.
        let judge = |limits: Value| {
            act(
                root,
                json!({"action":"thresholds","id":id,"seconds":1.0,"results":[],"serverLimits":limits}),
            )
        };
        assert!(judge(json!([])).is_err());
        assert!(
            judge(json!([{"scope":"request","metric":"cpu","limit":1,"passed":true}])).is_err()
        );
        judge(
            json!([{"scope":"server","name":"db","metric":"Average CPU (%)","condition":"<=",
            "limit":95,"observed":91,"passed":true}]),
        )
        .unwrap();
        assert_eq!(stored_record(root, &id).unwrap()["status"], "finished");
        evaluate(3).unwrap();
        assert_eq!(
            stored_record(root, &id).unwrap()["serverLimits"][0]["limit"],
            95
        );
        row["status"] = json!("stopped");
        atomic_json(&root.join(&id).join("run.json"), &row).unwrap();
        evaluate(1).unwrap();
        assert_eq!(stored_record(root, &id).unwrap()["status"], "stopped");
        row["status"] = json!("failed");
        row["scriptErrors"] = json!(1);
        atomic_json(&root.join(&id).join("run.json"), &row).unwrap();
        assert!(evaluate(3).is_err());
    }

    #[test]
    fn annotations_survive_the_live_run_and_its_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let live = start(root);
        let id = live.0.id().to_owned();
        act(root, add(&id, "n1", "during the run")).unwrap();
        assert_eq!(notes(root, &id)[0]["text"], "during the run");
        finish(live);
        assert_eq!(notes(root, &id)[0]["text"], "during the run");
        let index = fs::read_to_string(root.join("index.json")).unwrap();
        assert!(index.contains(&id) && !index.contains("graphAnnotations"));
        assert!(super::super::list(root).unwrap().len() == 1);
        act(
            root,
            json!({"action":"rename","id":id,"name":"Named","description":""}),
        )
        .unwrap();
        assert_eq!(notes(root, &id)[0]["text"], "during the run");
        let index = fs::read_to_string(root.join("index.json")).unwrap();
        assert!(!index.contains("graphAnnotations"));
        // Trimmed copy and in-place trim keep them.
        for copy in [true, false] {
            act(
                root,
                json!({"action":"trim","id":id,"start":0,"end":0.5,"copy":copy}),
            )
            .unwrap();
        }
        assert_eq!(notes(root, &id)[0]["text"], "during the run");
        let copy = super::super::list(root)
            .unwrap()
            .into_iter()
            .map(|r| r.id().to_owned())
            .find(|other| *other != id)
            .unwrap();
        assert_eq!(notes(root, &copy)[0]["text"], "during the run");
        // Export and import.
        let file = root.join("run.btresult");
        super::super::export(root, &id, &file).unwrap();
        let fresh = tempfile::tempdir().unwrap();
        super::super::import(fresh.path(), &file).unwrap();
        assert_eq!(notes(fresh.path(), &id)[0]["text"], "during the run");
        let index = fs::read_to_string(fresh.path().join("index.json")).unwrap();
        assert!(!index.contains("graphAnnotations"));
    }

    #[test]
    fn a_trimmed_copy_lasts_the_selected_window() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let live = start(root);
        let id = live.0.id().to_owned();
        finish(live);
        let origin = record(root, &id).unwrap()["startedMs"].as_i64().unwrap();
        let db = crate::monitoring::Store::create(&root.join(&id), origin).unwrap();
        db.append(
            "prometheus",
            &[
                json!([origin + 50, "a", 13.5]),
                json!([origin + 1500, "a", 50]),
            ],
        )
        .unwrap();
        db.seal().unwrap();
        // The run records one second, but its data ends milliseconds in, so
        // the store's last whole second can fall before the selected end.
        act(
            root,
            json!({"action":"trim","id":id,"start":0,"end":1.0,"copy":true}),
        )
        .unwrap();
        let copy = super::super::list(root)
            .unwrap()
            .into_iter()
            .map(|r| r.id().to_owned())
            .find(|other| *other != id)
            .unwrap();
        let row = record(root, &copy).unwrap();
        let readings = crate::monitoring::snapshot(root, &copy).unwrap();
        assert_eq!(
            readings["data"]["prometheus"],
            json!([[origin + 50, "a", 13.5]])
        );
        assert_eq!(row["seconds"], 1.0);
        let started = row["startedMs"].as_i64().unwrap();
        assert_eq!(row["endedMs"].as_i64().unwrap() - started, 1000);
    }

    fn two_runs(root: &Path) -> Vec<String> {
        let ids: Vec<String> = (0..2)
            .map(|n| {
                let live = start(root);
                let id = live.0.id().to_owned();
                act(root, add(&id, "n1", &format!("note {n}"))).unwrap();
                finish(live);
                id
            })
            .collect();
        assert_ne!(ids[0], ids[1]);
        ids
    }

    fn zip_of(file: &Path, entries: &[(&str, &str)]) {
        let mut zip = zip::ZipWriter::new(File::create(file).unwrap());
        for (name, body) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn several_runs_round_trip_through_one_archive() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let ids = two_runs(root);
        let file = root.join("both.btresult");
        super::super::export_many(root, &ids, &file).unwrap();
        let mut zip = zip::ZipArchive::new(File::open(&file).unwrap()).unwrap();
        assert_eq!(zip.len(), 3);
        assert_eq!(zip.by_index(0).unwrap().name().unwrap(), "results.json");
        drop(zip);
        let fresh = tempfile::tempdir().unwrap();
        let records = super::super::import_all(fresh.path(), &file).unwrap();
        let got: Vec<&str> = records.iter().map(|r| r.id()).collect();
        assert_eq!(got, ids);
        for (n, id) in ids.iter().enumerate() {
            assert_eq!(notes(fresh.path(), id)[0]["text"], format!("note {n}"));
        }
        let again = super::super::import_all(fresh.path(), &file).unwrap();
        assert_eq!(again.len(), 2);
        assert_eq!(super::super::list(fresh.path()).unwrap().len(), 2);
    }

    #[test]
    fn import_all_reads_a_single_run_archive() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let ids = two_runs(root);
        let db = crate::monitoring::Store::create(&root.join(&ids[0]), 1000).unwrap();
        db.append("prometheus", &[json!([1000, "a", 13.5])])
            .unwrap();
        db.seal().unwrap();
        let file = root.join("one.btresult");
        super::super::export(root, &ids[0], &file).unwrap();
        let fresh = tempfile::tempdir().unwrap();
        let records = super::super::import_all(fresh.path(), &file).unwrap();
        assert_eq!(
            crate::monitoring::snapshot(fresh.path(), &ids[0]).unwrap()["data"]["prometheus"][0][2],
            13.5
        );
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].id(), ids[0]);
    }

    #[test]
    fn export_many_rejects_bad_requests_and_leaves_no_file() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let ids = two_runs(root);
        let file = root.join("bad.btresult");
        let twice = vec![ids[0].clone(), ids[0].clone()];
        assert!(super::super::export_many(root, &twice, &file).is_err());
        assert!(super::super::export_many(root, &[], &file).is_err());
        let wrong = root.join("bad.zip");
        assert!(super::super::export_many(root, &ids, &wrong).is_err());
        let missing = vec![ids[0].clone(), "nope".to_owned()];
        let error = super::super::export_many(root, &missing, &file).unwrap_err();
        assert!(error.message().starts_with("nope: "));
        assert!(!file.exists() && !wrong.exists());
    }

    #[test]
    fn import_all_rejects_malformed_multi_archives() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("results");
        let file = tmp.path().join("bad.btresult");
        let list = |ids: &[&str]| {
            let runs: Vec<Value> = ids.iter().map(|id| json!({"id":id,"name":"x"})).collect();
            json!({"format":"breaktest-results-v1","runs":runs}).to_string()
        };
        let cases: Vec<(String, Vec<(&str, &str)>)> = vec![
            (list(&["a"]), vec![("a.btresult", "x"), ("extra.txt", "x")]),
            (list(&["a"]), vec![("b.btresult", "x")]),
            (
                list(&["a", "A"]),
                vec![("a.btresult", "x"), ("A.btresult", "x")],
            ),
            (list(&["../a"]), vec![("../a.btresult", "x")]),
            (list(&[]), vec![]),
            (
                json!({"format":"other","runs":[{"id":"a"}]}).to_string(),
                vec![("a.btresult", "x")],
            ),
        ];
        for (index, entries) in cases {
            let mut all = vec![("results.json", index.as_str())];
            all.extend(entries);
            zip_of(&file, &all);
            assert!(super::super::import_all(&root, &file).is_err(), "{all:?}");
        }
        // A listed run that is not a run archive names itself in the error.
        zip_of(
            &file,
            &[("results.json", &list(&["a"])), ("a.btresult", "x")],
        );
        let error = super::super::import_all(&root, &file).unwrap_err();
        assert!(error.message().starts_with("a: "), "{error}");
    }
}

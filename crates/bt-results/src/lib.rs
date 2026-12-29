//! The saved runs of a results directory (by default `results/` beside a project): the
//! catalog (`index.json` and each run's `run.json`) over the sealed run databases of
//! `bt-local-db`, their dashboards, edits, and portable `.btresult` archives.
//!
//! `bt run` saves a run with [`Run`]; `bt results` and Studio read and change the catalog
//! with the functions here. Readers open only the selected run. A catalog write holds an
//! interprocess lock across read and rename, so several processes may use one directory.
mod archive;
mod dashboard;
mod dashboard_cache;
mod edit;
pub mod monitoring;
mod record;
mod run;
mod stores;

pub use dashboard::tags::TagBreakdown;
pub use edit::Edit;
pub use record::{
    Aggregate, ChartWindow, Dashboard, RunRecord, RunStatus, Scatter, ScatterPoint, Series,
    SeriesStatistics, Statistics, Totals, WindowStatistics,
};
pub use run::{Outcome, Run};
use run::{detail, inspect};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// Inside the crate a failure is its message; the public functions return [`Error`].
type Result<T, E = String> = std::result::Result<T, E>;

/// Why reading or changing saved results failed, as a message for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(String);

impl Error {
    pub fn message(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<String> for Error {
    fn from(message: String) -> Error {
        Error(message)
    }
}

impl From<&str> for Error {
    fn from(message: &str) -> Error {
        Error(message.to_owned())
    }
}

impl From<Error> for String {
    fn from(error: Error) -> String {
        error.0
    }
}

/// The results directory of a project (its folder or a file in it): `results/` beside it.
pub fn directory(project: &Path) -> PathBuf {
    if project.is_dir() {
        project
    } else {
        project.parent().unwrap_or(Path::new("."))
    }
    .join("results")
}

fn read(path: &Path) -> Result<Value> {
    if path.is_symlink() {
        return Err(format!("invalid metadata link: {}", path.display()));
    }
    serde_json::from_reader(File::open(path).map_err(|e| format!("{}: {e}", path.display()))?)
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn catalog(root: &Path) -> Result<Vec<Value>> {
    let path = root.join("index.json");
    if path.is_symlink() {
        return Err("Invalid catalog symlink".into());
    }
    match File::open(&path) {
        Ok(file) => serde_json::from_reader(file).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn atomic_json(path: &Path, value: &impl serde::Serialize) -> Result<()> {
    let dir = path.parent().ok_or("missing result directory")?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    // Serde writes each token separately. Buffer them, or a live preview costs
    // hundreds of thousands of system calls per second.
    let mut out = std::io::BufWriter::with_capacity(64 * 1024, &mut tmp);
    serde_json::to_writer(&mut out, value).map_err(|e| e.to_string())?;
    out.flush().map_err(|e| e.to_string())?;
    drop(out);
    tmp.as_file().sync_all().map_err(|e| e.to_string())?;
    tmp.persist(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    #[cfg(unix)]
    File::open(dir)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn lock_file(path: &Path) -> Result<File> {
    let lock = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    Ok(lock)
}

fn lock_catalog(root: &Path) -> Result<File> {
    let lock = lock_file(&root.join(".index.lock"))?;
    edit::recover_index(root)?;
    Ok(lock)
}

fn catalog_entry(mut record: Value) -> Value {
    if let Some(fields) = record.as_object_mut() {
        fields.remove("scenario");
        fields.remove("thresholdBaseline");
        fields.remove("graphAnnotations");
        fields.remove("summaryMarkdown");
    }
    record
}

fn persist(root: &Path, entry: &Value, write_metadata: bool) -> Result<()> {
    let id = entry["id"].as_str().ok_or("missing run ID")?;
    let _lock = lock_catalog(root)?;
    let mut list = catalog(root)?;
    if write_metadata {
        let path = root.join(id).join("run.json");
        let mut entry = entry.clone();
        // Notes pinned while the run was live exist only on disk.
        if entry["graphAnnotations"].is_null()
            && let Ok(stored) = read(&path)
            && stored["graphAnnotations"].is_object()
        {
            entry["graphAnnotations"] = stored["graphAnnotations"].clone();
        }
        atomic_json(&path, &entry)?;
    } else if !root.join(id).is_dir()
        || list
            .iter()
            .any(|r| r["id"] == id && r["status"] != "unfinalized")
    {
        return Ok(());
    }
    list.retain(|row| row["id"] != id);
    list.push(catalog_entry(entry.clone()));
    list.sort_by_key(|row| std::cmp::Reverse(row["startedMs"].as_i64()));
    atomic_json(&root.join("index.json"), &list)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn check_bundle(root: &Path, id: &str) -> Result<()> {
    if !valid_id(id) {
        return Err("invalid run ID".into());
    }
    let dir = root.join(id);
    if dir.is_symlink()
        || !(dir.join("bundle.json").is_file() || dir.join("data/bundle.json").is_file())
    {
        return Err("This run has no sealed bundle".into());
    }
    Ok(())
}

/// Read a page of the run log. Older results have no log file.
pub fn log_page(root: &Path, id: &str, offset: u64) -> Result<Value, Error> {
    use std::io::Read;
    let _view = edit::read_publication(root)?;
    if !valid_id(id) || root.join(id).is_symlink() {
        return Err("Invalid run ID".into());
    }
    let path = root.join(id).join(bt_sink::RUN_LOG_FILE);
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(json!({"lines":[],"next":null})),
        Ok(meta) if meta.is_file() && meta.len() == 0 => {
            return Ok(json!({"lines":[],"next":null}));
        }
        Ok(meta) if meta.is_file() => (),
        _ => return Err("Invalid run log file".into()),
    }
    let ioerr = |e: std::io::Error| Error::from(e.to_string());
    let mut decoder = zstd::Decoder::new(File::open(path).map_err(ioerr)?).map_err(ioerr)?;
    if offset > 0 {
        std::io::copy(&mut decoder.by_ref().take(offset), &mut std::io::sink()).map_err(ioerr)?;
    }
    const PAGE: usize = 256 * 1024;
    let mut bytes = Vec::new();
    decoder
        .take((PAGE + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(ioerr)?;
    let more = bytes.len() > PAGE;
    if more {
        bytes.truncate(PAGE);
        if let Some(end) = bytes.iter().rposition(|&b| b == b'\n') {
            bytes.truncate(end + 1);
        } else if let Err(err) = std::str::from_utf8(&bytes) {
            if err.error_len().is_some() {
                return Err("Invalid UTF-8 in run log".into());
            }
            bytes.truncate(err.valid_up_to());
        }
    }
    let next = more.then_some(offset + bytes.len() as u64);
    let text = std::str::from_utf8(&bytes).map_err(|e| e.to_string())?;
    Ok(json!({"lines":text.lines().collect::<Vec<_>>(),"next":next}))
}

/// A sealed run's dashboard, from the cache beside the run when it is current.
pub fn dashboard(root: &Path, id: &str) -> Result<Dashboard, Error> {
    let _view = edit::read_publication(root)?;
    check_bundle(root, id)?;
    Ok(Dashboard(dashboard_cache::get(root, id)?))
}

/// Read a sealed run and its dashboard together so that a concurrent trim cannot
/// pair a new timeline with the previous run's metadata and totals.
pub fn snapshot(root: &Path, id: &str) -> Result<(RunRecord, Dashboard), Error> {
    let _view = edit::read_publication(root)?;
    check_bundle(root, id)?;
    let record = RunRecord::from_value(observed_record(root, id)?);
    let dashboard = Dashboard(dashboard_cache::get(root, id)?);
    Ok((record, dashboard))
}

/// A sealed run's final statistics per request and per transaction.
pub fn statistics(root: &Path, id: &str) -> Result<Statistics, Error> {
    let _view = edit::read_publication(root)?;
    check_bundle(root, id)?;
    serde_json::from_value(detail(root, id)?).map_err(|e| Error(e.to_string()))
}

/// Statistics of the samples between `range[0]` and `range[1]`, in seconds from the run start.
pub fn window_statistics(
    root: &Path,
    id: &str,
    range: [f64; 2],
) -> Result<WindowStatistics, Error> {
    let _view = edit::read_publication(root)?;
    check_bundle(root, id)?;
    match dashboard::load(root, id, Some(range), false)? {
        Value::Array(rows) => Ok(WindowStatistics(rows)),
        _ => Err("missing window statistics".into()),
    }
}

/// The screenshot of a failed browser transaction of a saved run, which its error (`atUs`,
/// `screenshotHash`) names: `{ mimeType, base64 }`, or null when the store no longer has it.
pub fn screenshot(root: &Path, id: &str, hash: &str, at_us: i64) -> Result<Option<Value>, Error> {
    let _view = edit::read_publication(root)?;
    check_bundle(root, id)?;
    Ok(dashboard::screenshot(root, id, hash, at_us)?)
}

/// Latest error details within a saved run's selected interval; with `types`, only errors of
/// these types (the errors chart's series).
pub fn window_errors(
    root: &Path,
    id: &str,
    range: [f64; 2],
    types: &[String],
) -> Result<Vec<Value>, Error> {
    let _view = edit::read_publication(root)?;
    check_bundle(root, id)?;
    Ok(dashboard::window_errors(root, id, range, types)?)
}

/// The stored samples of one series by completion time, within `range` (seconds from the run
/// start) or the whole run: all of them up to 3,000,000, or that many spread over the period
/// with its errors and slowest samples kept.
pub fn scatter(
    root: &Path,
    id: &str,
    series: &Series,
    range: Option<[f64; 2]>,
) -> Result<Scatter, Error> {
    let _view = edit::read_publication(root)?;
    check_bundle(root, id)?;
    Ok(dashboard::scatter(root, id, series, range)?)
}

/// The chart of `range` (seconds from the run start) in intervals of `width` seconds.
pub fn chart_window(
    root: &Path,
    id: &str,
    range: [f64; 2],
    width: f64,
) -> Result<ChartWindow, Error> {
    Ok(ChartWindow(dashboard::chart_window(
        root, id, range, width,
    )?))
}

/// One saved run's record, as [`list`] gives it. Reading never changes the store; see
/// [`recover`] to seal a run whose engine exited before finalization.
pub fn record(root: &Path, id: &str) -> Result<RunRecord, Error> {
    let read = || observed_record(root, id).map(|row| RunRecord::from_value(catalog_entry(row)));
    if let Some(_view) = edit::existing_publication_lock(root)? {
        return Ok(read()?);
    }
    // Older stores may have no publication lock. If the first edit started during
    // the read, take its lock and read again against the published directory.
    let snapshot = read();
    if let Some(_view) = edit::existing_publication_lock(root)? {
        return Ok(read()?);
    }
    Ok(snapshot?)
}

/// Project an interrupted run's status without finalizing it or updating the index.
fn observed_record(root: &Path, id: &str) -> Result<Value> {
    let mut row = edit::stored_record(root, id)?;
    if row["status"] == "unfinalized" {
        let dir = root.join(id);
        let writer = File::open(dir.join("data/writer.lock")).map_err(|e| e.to_string())?;
        match writer.try_lock_shared() {
            Ok(()) => (),
            Err(std::fs::TryLockError::WouldBlock) => return Ok(row),
            Err(std::fs::TryLockError::Error(e)) => return Err(e.to_string()),
        }
        row = edit::stored_record(root, id)?;
        if row["status"] == "unfinalized" {
            if dir.join("bundle.json").is_file() || dir.join("data/bundle.json").is_file() {
                let sealed = inspect(root, id)?;
                for field in ["totals", "maxVus", "status"] {
                    row[field] = sealed[field].clone();
                }
            } else {
                row["status"] = json!("interrupted");
            }
        }
    }
    Ok(row)
}

/// Open a saved run, sealing durable checkpoints if the engine exited before finalization.
/// This writes to the store: the run's database, its metadata and the catalog.
pub fn recover(root: &Path, id: &str) -> Result<RunRecord, Error> {
    {
        let _view = edit::read_publication(root)?;
        let row = edit::stored_record(root, id)?;
        if row["totals"].is_object() {
            return Ok(RunRecord::from_value(catalog_entry(row)));
        }
    }
    // Serialize recovery with edits and other recoveries. Re-read after taking the lock.
    let _editing = lock_file(&root.join(".edit.lock"))?;
    let _view = edit::read_publication(root)?;
    let dir = root.join(id);
    if dir.join("data").is_symlink() || dir.join("data/writer.lock").is_symlink() {
        return Err("Invalid result database link".into());
    }
    let owner = edit::interrupted_writer(&dir)?.ok_or("The engine is still writing this run")?;
    let mut row = edit::stored_record(root, id)?;
    // The writable database takes the same lock when restoring the checkpoints.
    drop(owner);
    if !row["totals"].is_object() {
        if check_bundle(root, id).is_err() {
            let db = bt_local_db::Embedded::open(root, run::key()?, false)?;
            row["coverage"] = run::finalize(
                &db,
                id,
                &json!({"coverage_only":true, "allow_incomplete":true}),
            )?;
        }
        let sealed = inspect(root, id)?;
        row["recovered"] = json!(true);
        row["totals"] = sealed["totals"].clone();
        for field in ["maxVus", "seconds"] {
            if row[field].is_null() {
                row[field] = sealed[field].clone();
            }
        }
        if matches!(row["status"].as_str(), Some("unfinalized" | "interrupted")) {
            row["status"] = sealed["status"].clone();
        }
        let _catalog = lock_catalog(root)?;
        edit::publish_record(root, id, &row)?;
    }
    Ok(RunRecord::from_value(catalog_entry(row)))
}

/// Markdown written by the user or Chat, kept outside the history index.
pub fn summary_markdown(root: &Path, id: &str) -> Result<String, Error> {
    let _view = edit::read_publication(root)?;
    let row = edit::stored_record(root, id)?;
    Ok(row["summaryMarkdown"]
        .as_str()
        .unwrap_or_default()
        .to_owned())
}

/// The graph annotations of a saved run, by graph: `{}` when it has none.
pub fn annotations(root: &Path, id: &str) -> Result<Value, Error> {
    let _view = edit::read_publication(root)?;
    let row = edit::stored_record(root, id)?;
    Ok(match &row["graphAnnotations"] {
        notes @ Value::Object(_) => notes.clone(),
        _ => json!({}),
    })
}

/// Renames, trims, clears data of or deletes saved runs.
pub fn edit(root: &Path, edit: Edit) -> Result<(), Error> {
    stores::forget(root);
    Ok(edit::edit_history(root, edit)?)
}

/// Opens the saved run `id` for the reads of its results view (a period's statistics, chart,
/// errors and samples), which then need not open it each. Studio calls it as it shows a run.
pub fn prepare(root: &Path, id: &str) -> Result<(), Error> {
    let _view = edit::read_publication(root)?;
    check_bundle(root, id)?;
    Ok(stores::prepare(root, id)?)
}

/// Writes one saved run to the portable archive `file` (`.btresult`).
pub fn export(root: &Path, id: &str, file: &Path) -> Result<(), Error> {
    Ok(archive::export_file(root, id, file)?)
}

/// Writes several saved runs to one portable archive `file` (`.btresult`) that
/// [`import_all`] reads back.
pub fn export_many(root: &Path, ids: &[String], file: &Path) -> Result<(), Error> {
    Ok(archive::export_many(root, ids, file)?)
}

/// Adds every run of the archive `file`, a single run's or several, to the results directory
/// `root` and gives their records in archive order. Stops at the first run that fails; the
/// runs before it stay, and importing again is safe.
pub fn import_all(root: &Path, file: &Path) -> Result<Vec<RunRecord>, Error> {
    Ok(archive::import_all(root, file)?
        .into_iter()
        .map(RunRecord::from_value)
        .collect())
}

/// Adds the run in the archive `file` to the results directory `root` (created when missing)
/// and gives its record. Importing the same run again changes nothing.
pub fn import(root: &Path, file: &Path) -> Result<RunRecord, Error> {
    let archive = File::open(file).map_err(|e| Error(format!("{}: {e}", file.display())))?;
    Ok(RunRecord::from_value(archive::import(root, archive, None)?))
}

/// A results directory held still while its files are read as they are, to copy or pack them:
/// while this lives no edit, import or recovery changes it, and what an interrupted edit left
/// is settled first, as [`list`] does. The engine can still start or end a run; [`Hold::runs`]
/// leaves out the runs it is writing.
pub struct Hold {
    root: PathBuf,
    _edit: Option<File>,
    _view: Option<File>,
}

/// Holds the results directory `root` still; `None` when there is no such directory. A
/// directory that cannot be written (a read-only disk) is read without the lock: nothing can
/// edit it either.
pub fn hold(root: &Path) -> Result<Option<Hold>, Error> {
    if root.is_symlink() || !root.is_dir() {
        return Ok(None);
    }
    let edit = match File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(".edit.lock"))
    {
        Ok(lock) => {
            lock.lock().map_err(|e| e.to_string())?;
            Some(lock)
        }
        Err(e)
            if matches!(
                e.kind(),
                ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem
            ) =>
        {
            None
        }
        Err(e) => return Err(Error(format!("{}: {e}", root.display()))),
    };
    let view = edit::read_publication(root)?;
    if edit.is_some() && root.join(edit::PENDING).exists() {
        drop(lock_catalog(root)?);
    }
    Ok(Some(Hold {
        root: root.to_owned(),
        _edit: edit,
        _view: view,
    }))
}

impl Hold {
    /// The ids of the saved runs whose folders can be copied as they are, and of the runs the
    /// engine is still writing (`writing`), which cannot.
    pub fn runs(&self) -> Result<HeldRuns, Error> {
        let mut runs = HeldRuns::default();
        for entry in fs::read_dir(&self.root).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let id = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            if !valid_id(&id)
                || !entry.file_type().map_err(|e| e.to_string())?.is_dir()
                || !(path.join("run.json").is_file()
                    || path.join("bundle.json").is_file()
                    || path.join("data/bundle.json").is_file())
            {
                continue;
            }
            // The database holds this lock throughout a live run.
            let live = File::options()
                .write(true)
                .open(path.join("data/writer.lock"))
                .is_ok_and(|lock| matches!(lock.try_lock(), Err(fs::TryLockError::WouldBlock)));
            if live {
                runs.writing.push(id);
            } else {
                runs.saved.push(id);
            }
        }
        runs.saved.sort();
        runs.writing.sort();
        Ok(runs)
    }
}

/// The runs of a held results directory, by id.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct HeldRuns {
    pub saved: Vec<String>,
    pub writing: Vec<String>,
}

/// Whether `name`, directly inside a results directory, is the store's own working file: a
/// lock (the catalog's, the editor's, the database's per run), a journal, a staged or replaced
/// run, a temporary file. A copy leaves these out.
pub fn working_entry(name: &str) -> bool {
    matches!(
        name,
        ".index.lock"
            | ".edit.lock"
            | ".bt-publication.lock"
            | ".index-edits.json"
            | ".bt-replacement.json"
    ) || [".bt-result-stage-", ".bt-previous-", ".publish-", ".tmp"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

/// The saved runs, the latest first. Listing also reconciles what an interrupted run or edit
/// left: an ended run that never finalized is listed as `interrupted` (or by its sealed data),
/// and a run that cannot be read as `unreadable`.
pub fn list(root: &Path) -> Result<Vec<RunRecord>, Error> {
    let _view = edit::read_publication(root)?;
    if root.join(edit::PENDING).exists() {
        drop(lock_catalog(root)?);
    }
    let list = catalog(root)?;
    if !root.is_dir() {
        return Ok(list.into_iter().map(RunRecord::from_value).collect());
    }
    let cached: std::collections::HashMap<_, _> = list
        .into_iter()
        .filter_map(|row| Some((row["id"].as_str()?.to_owned(), row)))
        .collect();
    let mut list = Vec::new();
    // Discover published bundles and reconcile interrupted catalog writes.
    for dir in fs::read_dir(root).map_err(|e| e.to_string())? {
        let dir = dir.map_err(|e| e.to_string())?;
        if !dir.file_type().map_err(|e| e.to_string())?.is_dir() {
            continue;
        }
        let id = dir.file_name().to_string_lossy().into_owned();
        if !valid_id(&id) {
            continue;
        }
        if let Some(row) = cached.get(&id).filter(|row| row["status"] != "unfinalized") {
            list.push(row.clone());
            continue;
        }
        let path = dir.path();
        let metadata = path.join("run.json");
        let sealed = path.join("bundle.json").is_file() || path.join("data/bundle.json").is_file();
        if !metadata.is_file() && !sealed {
            continue;
        }
        let record: Result<Value> = (|| {
            let row = observed_record(root, &id)?;
            if !matches!(row["status"].as_str(), Some("unfinalized" | "interrupted")) {
                persist(root, &row, false)?;
            }
            Ok(row)
        })();
        list.push(catalog_entry(record.unwrap_or_else(
            |error| json!({"id":id,"name":id,"status":"unreadable","error":error}),
        )));
    }
    list.sort_by_key(|row| std::cmp::Reverse(row["startedMs"].as_i64()));
    Ok(list.into_iter().map(RunRecord::from_value).collect())
}

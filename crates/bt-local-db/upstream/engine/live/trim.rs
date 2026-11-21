//! Trims a sealed run to a time window by replaying its canonical rows through
//! the normal ingest path into a new run directory, then sealing and publishing
//! it. Every derived structure (aggregates, histograms, chart reductions,
//! transaction index, error groups, JVM charts, sealed summary) is therefore
//! rebuilt by the same code that built it during the test, never patched.
//!
//! The source run is never modified. The caller swaps the staged directory in
//! (trim in place) or publishes it under a new run ID (trimmed copy).
use super::*;

/// Streams that carry test results; every one has `time` at 0 and `run_id` at 1.
const REPLAYED: [&str; 6] = ["requests_raw", "requests_error", "transactions", "virtual_users", "runtime_metrics", "browser_screenshots"];
const MONITORING: &str = "load_generator_metrics";
/// Replay granularity. Each window becomes one ingest batch and then closes,
/// so only one window of rows is held in memory at a time.
const WINDOW_US: i64 = 1_000_000;
const REPLAY_BYTES: usize = 4 * 1024 * 1024;

fn with_run(mut row: Row, run: &[u8]) -> Row {
    if row.len() > 1 {
        row[1] = Some(run.to_vec());
    }
    row
}

/// Rows of `stream` in `[left, right)`, rebuilt to the canonical wire layout.
fn rows(src: &State, stream: &str, left: i64, right: i64, run: &[u8], mut consume: impl FnMut(Vec<Row>) -> Result<()>) -> Result<u64> {
    let engine = src.engine.as_ref().unwrap();
    let mut out = vec![];
    let mut bytes = 0usize;
    let mut count = 0u64;
    let mut failure = None;
    engine.scan_range(stream, left, right, |r| {
        if failure.is_some() { return; }
        let t = int64(&r[0]);
        if t < left || t >= right {
            return;
        }
        let row = if stream == "requests_raw" {
            // Same reconstruction as full verification: packed values plus the
            // series dictionary give the original 12 wire columns.
            let series = &engine.series.rows[i32v(r[1].as_ref().unwrap()) as usize];
            vec![
                r[0].clone(),
                series[6].clone(),
                series[4].clone(),
                series[1].clone(),
                series[0].clone(),
                series[2].clone(),
                r[2].clone(),
                r[3].clone(),
                series[3].clone(),
                r[4].clone(),
                r[5].clone(),
                r[6].clone(),
            ]
        } else {
            r
        };
        bytes += row.iter().map(|c| c.as_ref().map_or(0, Vec::len) + std::mem::size_of::<Option<Vec<u8>>>()).sum::<usize>();
        count += 1;
        out.push(with_run(row, run));
        if bytes >= REPLAY_BYTES {
            failure = crate::engine::memory::admit("/trim/query").and_then(|_| consume(std::mem::take(&mut out))).err();
            bytes = 0;
        }
    });
    if let Some(error) = failure { return Err(error); }
    if !out.is_empty() {
        crate::engine::memory::admit("/trim/query")?;
        consume(out)?;
    }
    Ok(count)
}

/// Builds the trimmed copy of the sealed run at `source` in the new directory
/// `dest`. `start_us`/`end_us` are storage times (microseconds since
/// 2000-01-01); rows with `start_us <= time < end_us` are kept.
pub(super) fn trim(
    source: &Path,
    dest: &Path,
    source_id: &str,
    target_id: &str,
    start_us: i64,
    end_us: i64,
) -> Result<Value> {
    if end_us <= start_us {
        return Err("400 end_us must be after start_us".into());
    }
    if bundle::locate(source).is_none() || bundle::inspect(source, source_id).is_err() {
        return Err("409 finalize before trimming".into());
    }
    let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<Value> {
        let config = storage::live::sealed_config(source);
        let src = State::restore_mode(source, config.clone(), false)?;
        if !src.sealed {
            return Err("409 finalize before trimming".into());
        }
        let end_us = end_us.min(src.frontier.saturating_mul(1_000_000));
        let origin = config["origin_us"].as_i64().unwrap_or(0);
        let start = start_us.max(origin);
        if start >= end_us {
            return Err("400 trim window is outside the run".into());
        }
        let mut target = config.clone();
        target["run_id"] = json!(target_id);
        // One internal replay source; no producer may write to the copy.
        target["epochs"] = json!([1]);
        target["source_token_hashes"] = json!([]);
        target["origin_us"] = json!(start.div_euclid(1_000_000) * 1_000_000);
        fs::create_dir(dest).map_err(|_| "500 trim staging directory")?;
        let mut dst = State::empty(dest, target.clone())?;
        dst.checkpoint()?;
        let run = target_id.as_bytes().to_vec();
        let mut seq = 0u64;
        let mut retained = serde_json::Map::new();
        let mut left = start;
        while left < end_us {
            let right = (left.div_euclid(WINDOW_US) + 1).saturating_mul(WINDOW_US).min(end_us);
            crate::engine::memory::admit("/trim/query")?;
            for stream in REPLAYED {
                let count = rows(&src, stream, left, right, &run, |found| {
                    let mut tables = BTreeMap::new();
                    tables.insert(stream.to_string(), found);
                    seq += 1;
                    let prepared = full::Decoded::prepare(tables, target_id);
                    let identity = format!("trim-{source_id}-{seq}");
                    dst.accept_decoded(0, 1, seq, "trim", identity.as_bytes(), Some(Ok(prepared)))?;
                    Ok(())
                })?;
                if count > 0 {
                    let total = retained.get(stream).and_then(Value::as_u64).unwrap_or(0) + count;
                    retained.insert(stream.to_string(), json!(total));
                }
            }
            let count = rows(&src, MONITORING, left, right, &run, |monitoring| {
                let (a, b) = monitoring.iter().map(|r| int64(&r[0])).fold((i64::MAX, i64::MIN), |(a, b), t| (a.min(t), b.max(t + 1)));
                dst.engine.as_mut().ok_or("500 trim engine")?.auxiliary(MONITORING, monitoring, monitoring::columns());
                dst.chart_changes.note(a, b);
                Ok(())
            })?;
            if count > 0 {
                let total = retained.get(MONITORING).and_then(Value::as_u64).unwrap_or(0) + count;
                retained.insert(MONITORING.to_string(), json!(total));
            }
            // Everything before `right` has been replayed: close it.
            dst.sources[0].watermark = dst.sources[0].watermark.max(right.div_euclid(1_000_000) * 1_000_000);
            dst.advance()?;
            left = right;
        }
        if retained.get("requests_raw").and_then(Value::as_u64).unwrap_or(0) == 0
            && retained.get("transactions").and_then(Value::as_u64).unwrap_or(0) == 0
        {
            return Err("400 no test results in the selected trim range".into());
        }
        // Data-loss markers that overlap the window stay visible on the copy.
        let (first, last) = (start.div_euclid(1_000_000), (end_us - 1).div_euclid(1_000_000));
        dst.gaps = src
            .gaps
            .iter()
            .filter(|g| {
                let min = g["min_second"].as_i64().unwrap_or(i64::MIN);
                let max = g["max_second"].as_i64().unwrap_or(i64::MAX);
                min <= last && max >= first
            })
            .cloned()
            .collect();
        dst.unknown = src.unknown;
        // The hardware snapshot names its run: re-issue it for the target.
        let hardware = sealed_summary::hardware(&src)?;
        drop(src);
        if !hardware.is_null() {
            sealed_summary::snapshot_hardware(&dst, &hardware)?;
        }
        // Same barrier and seal sequence a finishing producer and /finalize use.
        dst.sources[0].finished = true;
        let tail = (dst.sources[0].last_time.max(end_us - 1) / 1_000_000 + 1) * 1_000_000;
        dst.sources[0].watermark = dst.sources[0].watermark.max(tail);
        dst.advance()?;
        if !dst.pending.is_empty() {
            return Err("500 trim replay left pending rows".into());
        }
        let incomplete = !dst.gaps.is_empty() || dst.unknown;
        let request = json!({"incarnation":dst.inc,"before_us":dst.frontier*1_000_000,"allow_incomplete":incomplete,"compact":true});
        dst.control("/seal", request)?;
        bundle::publish(&dst)?;
        let marker = bundle::inspect(dest, target_id)?;
        Ok(json!({"run_id":target_id,"start_us":start,"end_us":end_us,"rows":retained,"bundle":marker}))
    }));
    let result = attempt.unwrap_or_else(|_| Err("500 trimming failed".into()));
    if result.is_err() && dest.exists() {
        let _ = fs::remove_dir_all(dest);
    }
    result
}

/// Atomically exchange two complete directories. Never fall back to a pair of
/// renames: a crash between them would hide the only published result.
#[cfg(windows)]
pub(super) fn exchange(staged: &Path, published: &Path) -> Result<()> {
    crate::platform::windows::exchange(staged, published).map_err(|e| format!("Could not replace result on this volume: {e}"))
}
#[cfg(unix)]
pub(super) fn exchange(staged: &Path, published: &Path) -> Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let a = std::ffi::CString::new(staged.as_os_str().as_bytes()).map_err(|_| "400 staging path")?;
    let b = std::ffi::CString::new(published.as_os_str().as_bytes()).map_err(|_| "400 published path")?;
    #[cfg(target_os = "linux")]
    let code = unsafe { libc::renameat2(libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), libc::RENAME_EXCHANGE) };
    #[cfg(target_os = "macos")]
    let code = unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) };
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let code = -1;
    if code != 0 {
        return Err("503 atomic result replacement failed; original result preserved".into());
    }
    Ok(())
}

#[cfg(test)]
mod publication_tests {
    use super::*;
    #[test]
    fn replacement_keeps_both_complete_versions_and_failed_swap_preserves_original() {
        let root = std::env::temp_dir().join(format!("bt-trim-swap-{}-{}", std::process::id(), now_inc()));
        let staged = root.join("staged"); let published = root.join("published");
        fs::create_dir_all(&staged).unwrap(); fs::create_dir(&published).unwrap();
        fs::write(staged.join("value"), b"new").unwrap(); fs::write(published.join("value"), b"old").unwrap();
        exchange(&staged, &published).unwrap();
        assert_eq!(fs::read(published.join("value")).unwrap(), b"new");
        assert_eq!(fs::read(staged.join("value")).unwrap(), b"old");
        assert!(exchange(&root.join("missing"), &published).is_err());
        assert_eq!(fs::read(published.join("value")).unwrap(), b"new");
        fs::remove_dir_all(root).unwrap();
    }
}

/// RAII cleanup also covers failures after replay but before publication.
pub(super) struct Temporary(pub PathBuf);
impl Drop for Temporary { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
pub(super) fn snapshot(source: &Path, dest: &Path) -> Result<()> {
    fs::create_dir(dest).map_err(|_| "503 trim snapshot directory")?;
    for entry in fs::read_dir(source).map_err(|_| "503 trim snapshot")? {
        let entry = entry.map_err(|_| "503 trim snapshot entry")?;
        let kind = entry.file_type().map_err(|_| "503 trim snapshot type")?;
        if kind.is_file() {
            fs::hard_link(entry.path(), dest.join(entry.file_name())).map_err(|_| "503 trim snapshot link")?;
        } else { return Err("409 unexpected directory in sealed run".into()); }
    }
    Ok(())
}

fn maintenance_lock(root: &Path, exclusive: bool) -> Result<File> {
    let file = File::options().write(true).create(true).truncate(false).open(root.join(".trim-maintenance.lock")).map_err(|_| "503 trim maintenance lock")?;
    let locked = if exclusive { file.try_lock().is_ok() } else { file.lock_shared().is_ok() };
    if !locked {
        return Err("503 storage maintenance is cleaning up; retry".into());
    }
    Ok(file)
}
/// Held by every operation that stages a copy of a run (trim, clear, delete).
/// Shared, so any number of them run at once; it only excludes crash cleanup,
/// which would otherwise remove a staging directory that is still in use.
pub(super) fn lease(root: &Path) -> Result<File> {
    maintenance_lock(root, false)
}
/// Crash leftovers: an interrupted trim, clear or delete leaves a staging copy
/// (`.trim-*`, `.clear-*`) or an unlinked old run (`.deleted-*`). None of them
/// is a live run, so all are removed once no staging operation is in flight.
pub(super) fn cleanup(root: &Path) -> Result<()> {
    let _lease = maintenance_lock(root, true)?;
    for entry in fs::read_dir(root).map_err(|_| "503 trim cleanup")? {
        let entry = entry.map_err(|_| "503 trim cleanup entry")?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if [".trim-", ".clear-", ".deleted-"].iter().any(|p| name.starts_with(p))
            && entry.file_type().map_err(|_| "503 trim cleanup type")?.is_dir()
        {
            fs::remove_dir_all(entry.path()).map_err(|_| "503 trim cleanup directory")?;
        }
    }
    Ok(())
}

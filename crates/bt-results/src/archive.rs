//! A .btresult is a ZIP of a single sealed DB inventory plus Studio metadata.
//! Read by inventory name and verify payloads before publishing a run.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::{self, Read, Seek};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

pub(super) const DASHBOARD: &str = "dashboard.json";
const MAX_METADATA: u64 = 64 * 1024 * 1024;
const VERSION: &str = "breaktest-result-v1";
const MULTI_VERSION: &str = "breaktest-results-v1";
const MULTI_INDEX: &str = "results.json";
const MAX_RUNS: usize = 10_000;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub(super) fn bundle_dir(root: &Path, id: &str) -> PathBuf {
    let dir = root.join(id);
    if dir.join("bundle.json").is_file() {
        dir
    } else {
        dir.join("data")
    }
}

fn portable_name(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    !matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !matches!(
            base.as_bytes(),
            [b'C', b'O', b'M', b'1'..=b'9'] | [b'L', b'P', b'T', b'1'..=b'9']
        )
}

fn inventory<'a>(marker: &'a Value, id: &str) -> Result<Vec<(&'a str, u64, &'a str)>> {
    // Match the database reader. Only historical v1 markers can omit the number.
    let version = match marker["format"].as_str() {
        Some("breaktest-run-bundle-v1") => 1,
        Some("breaktest-run-bundle-v2") => 2,
        Some("breaktest-run-bundle-v3") => 3,
        Some("breaktest-run-bundle-v4") => 4,
        Some("breaktest-run-bundle-v5") => 5,
        _ => return Err("Invalid sealed result bundle".into()),
    };
    let supported = marker
        .get("storage_format_version")
        .map_or(version == 1, |v| v == version);
    if marker["run_id"] != id || marker["sealed"] != true || !supported {
        return Err("Invalid sealed result bundle".into());
    }
    let mut names = HashSet::new();
    let mut entries = Vec::new();
    for item in marker["files"]
        .as_array()
        .ok_or("Missing bundle inventory")?
    {
        let name = item["name"].as_str().ok_or("Missing file name")?;
        if name.is_empty()
            || !portable_name(name)
            || name.starts_with('.')
            || name.ends_with('.')
            || name.len() > 255
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            || name.eq_ignore_ascii_case("bundle.json")
            || !names.insert(name.to_ascii_lowercase())
        {
            return Err("Invalid or repeated archive file name".into());
        }
        entries.push((
            name,
            item["bytes"].as_u64().ok_or("Missing file size")?,
            item["sha256"].as_str().ok_or("Missing file checksum")?,
        ));
    }
    if !names.contains("manifest.json") {
        return Err("Missing DB manifest".into());
    }
    Ok(entries)
}

fn options(size: u64) -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .compression_level(Some(1))
        .large_file(size >= u32::MAX as u64)
}

fn export(root: &Path, id: &str, output: &mut File) -> Result<()> {
    if !valid_id(id) || !portable_name(id) {
        return Err("Invalid run ID".into());
    }
    let _lock = lock_file(&root.join(".edit.lock"))?;
    let _view = edit::read_publication(root)?;
    check_bundle(root, id)?;
    let record = edit::record(root, id)?;
    let dir = bundle_dir(root, id);
    if dir.is_symlink() {
        return Err("Invalid bundle directory".into());
    }
    let marker = read(&dir.join("bundle.json"))?;
    let mut archive = ZipWriter::new(output);
    for (name, data) in [
        ("result.json", json!({"format":VERSION,"run":record})),
        ("data/bundle.json", marker.clone()),
    ] {
        archive.start_file(name, options(0)).map_err(err)?;
        serde_json::to_writer(&mut archive, &data).map_err(err)?;
    }
    let monitoring_dir = root.join(id).join("monitoring");
    if monitoring_dir.join("manifest.json").is_file() {
        archive
            .start_file(monitoring::ENTRY, options(0).large_file(true))
            .map_err(err)?;
        monitoring::export(&monitoring_dir, &mut archive)?;
    }
    let log = root.join(id).join(bt_sink::RUN_LOG_FILE);
    if let Ok(meta) = fs::symlink_metadata(&log)
        && meta.is_file()
    {
        archive
            .start_file(
                bt_sink::RUN_LOG_FILE,
                options(meta.len())
                    .compression_method(zip::CompressionMethod::Stored)
                    .compression_level(None),
            )
            .map_err(err)?;
        io::copy(&mut File::open(log).map_err(err)?, &mut archive).map_err(err)?;
    }
    let dashboard = dashboard_cache::get(root, id)?;
    archive
        .start_file(DASHBOARD, options(dashboard.get().len() as u64))
        .map_err(err)?;
    archive.write_all(dashboard.get().as_bytes()).map_err(err)?;
    for (name, size, _) in inventory(&marker, id)? {
        let path = dir.join(name);
        let meta = fs::symlink_metadata(&path).map_err(err)?;
        if !meta.is_file() || meta.len() != size {
            return Err(format!("Invalid bundle file {name}"));
        }
        archive
            .start_file(format!("data/{name}"), options(size))
            .map_err(err)?;
        io::copy(&mut File::open(path).map_err(err)?, &mut archive).map_err(err)?;
    }
    archive.finish().map_err(err)?;
    Ok(())
}

pub(super) fn export_file(root: &Path, id: &str, out: &Path) -> Result<()> {
    check_extension(out)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent(out)).map_err(err)?;
    export(root, id, tmp.as_file_mut())?;
    tmp.as_file().sync_all().map_err(err)?;
    tmp.persist(out).map_err(err)?;
    Ok(())
}

fn parent(out: &Path) -> &Path {
    out.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

fn check_extension(out: &Path) -> Result<()> {
    if !out
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("btresult"))
    {
        return Err("Choose a file with the .btresult extension".into());
    }
    Ok(())
}

fn check_run_list(ids: &[&str]) -> Result<()> {
    if ids.is_empty() || ids.len() > MAX_RUNS {
        return Err(format!("Choose between 1 and {MAX_RUNS} runs"));
    }
    let mut seen = HashSet::new();
    for &id in ids {
        if !valid_id(id) || !portable_name(id) {
            return Err("Invalid run ID".into());
        }
        if !seen.insert(id.to_ascii_lowercase()) {
            return Err(format!("{id}: Listed more than once"));
        }
    }
    Ok(())
}

/// Writes several runs to one archive: `results.json` listing them, then each run's own
/// single-run archive stored as `<id>.btresult`.
pub(super) fn export_many(root: &Path, ids: &[String], out: &Path) -> Result<()> {
    check_extension(out)?;
    check_run_list(&ids.iter().map(String::as_str).collect::<Vec<_>>())?;
    let dir = parent(out);
    let mut runs = Vec::new();
    {
        let _view = edit::read_publication(root)?;
        for id in ids {
            let record = edit::record(root, id).map_err(|e| format!("{id}: {e}"))?;
            runs.push(json!({"id":id,"name":record["name"]}));
        }
    }
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(err)?;
    let mut archive = ZipWriter::new(tmp.as_file_mut());
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    archive.start_file(MULTI_INDEX, stored).map_err(err)?;
    serde_json::to_writer(&mut archive, &json!({"format":MULTI_VERSION,"runs":runs}))
        .map_err(err)?;
    for id in ids {
        let mut single = tempfile::tempfile_in(dir).map_err(err)?;
        export(root, id, &mut single).map_err(|e| format!("{id}: {e}"))?;
        let size = single.metadata().map_err(err)?.len();
        single.rewind().map_err(err)?;
        archive
            .start_file(
                format!("{id}.btresult"),
                stored.large_file(size >= u32::MAX as u64),
            )
            .map_err(err)?;
        io::copy(&mut single, &mut archive).map_err(err)?;
    }
    archive.finish().map_err(err)?;
    tmp.as_file().sync_all().map_err(err)?;
    tmp.persist(out).map_err(err)?;
    Ok(())
}

fn metadata(zip: &mut ZipArchive<File>, name: &str) -> Result<Value> {
    let mut input = zip
        .by_name(name)
        .map_err(|_| format!("Missing {name} in result archive"))?;
    if input.size() > MAX_METADATA {
        return Err(format!("Invalid {name} size"));
    }
    let mut bytes = Vec::new();
    (&mut input)
        .take(MAX_METADATA + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.len() as u64 != input.size() {
        return Err(format!("Incomplete {name}"));
    }
    serde_json::from_slice(&bytes).map_err(err)
}

pub(super) fn import(root: &Path, file: File, expected_id: Option<&str>) -> Result<Value> {
    let mut zip = ZipArchive::new(file).map_err(|e| format!("Invalid result archive: {e}"))?;
    let envelope = metadata(&mut zip, "result.json")?;
    if envelope["format"] != VERSION {
        return Err("Unsupported test result archive version".into());
    }
    let record = &envelope["run"];
    let id = record["id"]
        .as_str()
        .filter(|id| valid_id(id) && portable_name(id))
        .ok_or("Invalid run ID")?;
    if expected_id.is_some_and(|expected| expected != id) {
        return Err("The run archive holds a different run".into());
    }
    if !record["name"].is_string()
        || !matches!(
            record["status"].as_str(),
            Some("finished" | "failed" | "stopped" | "incomplete")
        )
        || !record["startedMs"].is_number()
        || !record["totals"].is_object()
    {
        return Err("Missing saved run metadata".into());
    }
    let marker = metadata(&mut zip, "data/bundle.json")?;
    let entries = inventory(&marker, id)?;
    let has_log = zip.index_for_name(bt_sink::RUN_LOG_FILE).is_some();
    let monitored = zip.index_for_name(monitoring::ENTRY).is_some();
    if zip.len() != entries.len() + 3 + usize::from(has_log) + usize::from(monitored) {
        return Err("Unexpected files in result archive".into());
    }
    fs::create_dir_all(root).map_err(err)?;
    let expanded = entries
        .iter()
        .try_fold(0u64, |sum, (_, size, _)| sum.checked_add(*size))
        .ok_or("Invalid inventory size")?;
    if expanded >= bt_local_db::Embedded::available_bytes(root)? {
        return Err("Insufficient disk space for the imported run".into());
    }
    let _edit = lock_file(&root.join(".edit.lock"))?;
    let tmp = edit::staging_directory(root)?;
    let staged = tmp.path().join(id);
    let data = staged.join("data");
    fs::create_dir_all(&data).map_err(err)?;
    if monitored {
        let input = zip.by_name(monitoring::ENTRY).map_err(err)?;
        let size = input.size();
        if size.saturating_add(expanded) >= bt_local_db::Embedded::available_bytes(root)? {
            return Err("Insufficient space for monitoring".into());
        }
        monitoring::import(
            &staged,
            io::BufReader::new(input.take(size.saturating_add(1))),
        )?;
    }
    if has_log {
        let input = zip.by_name(bt_sink::RUN_LOG_FILE).map_err(err)?;
        let size = input.size();
        if size.saturating_add(expanded) >= bt_local_db::Embedded::available_bytes(root)? {
            return Err("Insufficient disk space for the run log".into());
        }
        let mut file = File::create_new(staged.join(bt_sink::RUN_LOG_FILE)).map_err(err)?;
        if io::copy(&mut input.take(size.saturating_add(1)), &mut file).map_err(err)? != size {
            return Err("Incomplete run log".into());
        }
        file.sync_all().map_err(err)?;
    }
    atomic_json(&data.join("bundle.json"), &marker)?;
    for (name, size, hash) in entries {
        let mut input = zip.by_name(&format!("data/{name}")).map_err(err)?;
        if input.size() != size {
            return Err(format!("Incorrect size for {name}"));
        }
        let mut out = File::create_new(data.join(name)).map_err(err)?;
        let mut digest = Sha256::new();
        let mut buf = [0; 64 * 1024];
        let mut left = size;
        loop {
            let n = input.read(&mut buf).map_err(err)?;
            if n == 0 {
                break;
            }
            left = left.checked_sub(n as u64).ok_or("Incorrect bundle size")?;
            out.write_all(&buf[..n]).map_err(err)?;
            digest.update(&buf[..n]);
        }
        if left != 0 || hex::encode(digest.finalize()) != hash {
            return Err(format!("Checksum mismatch for {name}"));
        }
        out.sync_all().map_err(err)?;
    }
    // The portable dashboard remains in v1 archives for older viewers.
    // This viewer queries the sealed DB directly on all supported platforms.
    {
        let input = zip.by_name(DASHBOARD).map_err(err)?;
        let expected = input.size();
        if io::copy(&mut input.take(expected.saturating_add(1)), &mut io::sink()).map_err(err)?
            != expected
        {
            return Err("Incomplete dashboard".into());
        }
        bt_local_db::Embedded::validate_import(&data, id)?;
        let db = bt_local_db::Embedded::open(tmp.path(), run::key()?, true)?;
        db.admin(&format!("/runs/{id}/bundle"), &json!({}))?;
    }
    atomic_json(&staged.join("run.json"), record)?;
    let _catalog = lock_catalog(root)?;
    let dest = root.join(id);
    if dest.exists() {
        if edit::record(root, id)? == *record
            && read(&bundle_dir(root, id).join("bundle.json"))? == marker
        {
            if monitored && !dest.join("monitoring").exists() {
                fs::rename(staged.join("monitoring"), dest.join("monitoring")).map_err(err)?;
            }
            let log = bt_sink::RUN_LOG_FILE;
            if has_log
                && fs::symlink_metadata(dest.join(log))
                    .is_err_and(|e| e.kind() == ErrorKind::NotFound)
            {
                fs::rename(staged.join(log), dest.join(log)).map_err(err)?;
            }
            return Ok(record.clone());
        }
        return Err("A different version of this run already exists in these results".into());
    }
    edit::ids_to_repair(root, &[id.to_owned()])?;
    fs::rename(staged, dest).map_err(err)?;
    edit::recover_index(root)?;
    Ok(record.clone())
}

/// Imports every run of an archive: a multi-run archive one run at a time in its order, or a
/// single-run archive as its only run. Stops at the first failing run; earlier ones stay.
pub(super) fn import_all(root: &Path, file: &Path) -> Result<Vec<Value>> {
    let open = || File::open(file).map_err(|e| format!("{}: {e}", file.display()));
    let mut zip = ZipArchive::new(open()?).map_err(|e| format!("Invalid result archive: {e}"))?;
    if zip.by_name(MULTI_INDEX).is_err() {
        return Ok(vec![import(root, open()?, None)?]);
    }
    let index = metadata(&mut zip, MULTI_INDEX)?;
    if index["format"] != MULTI_VERSION {
        return Err("Unsupported test result archive version".into());
    }
    let runs = index["runs"]
        .as_array()
        .filter(|runs| !runs.is_empty() && runs.len() <= MAX_RUNS)
        .ok_or("Invalid run list in result archive")?;
    let ids = runs
        .iter()
        .map(|run| run["id"].as_str().ok_or("Invalid run ID"))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    check_run_list(&ids)?;
    if zip.len() != ids.len() + 1 {
        return Err("Unexpected files in result archive".into());
    }
    for id in &ids {
        if zip.by_name(&format!("{id}.btresult")).is_err() {
            return Err(format!("{id}: Missing from result archive"));
        }
    }
    fs::create_dir_all(root).map_err(err)?;
    let mut records = Vec::new();
    for id in ids {
        let mut one = || -> Result<Value> {
            let mut input = zip.by_name(&format!("{id}.btresult")).map_err(err)?;
            let size = input.size();
            if size >= bt_local_db::Embedded::available_bytes(root)? {
                return Err("Insufficient disk space for the run archive".into());
            }
            let mut copy = tempfile::tempfile_in(root).map_err(err)?;
            if io::copy(&mut (&mut input).take(size.saturating_add(1)), &mut copy).map_err(err)?
                != size
            {
                return Err("Incomplete run archive".into());
            }
            copy.rewind().map_err(err)?;
            import(root, copy, Some(id))
        };
        records.push(one().map_err(|e| format!("{id}: {e}"))?);
    }
    Ok(records)
}

#[cfg(test)]
mod archive_name_tests {
    use super::*;
    #[test]
    fn run_lists_round_trip_on_case_insensitive_filesystems() {
        assert!(check_run_list(&["run-1", "run-2"]).is_ok());
        assert!(check_run_list(&["run-A", "run-a"]).is_err());
        assert!(check_run_list(&["con"]).is_err());
        assert!(check_run_list(&vec!["run"; MAX_RUNS + 1]).is_err());
    }
}

#[test]
fn archives_require_matching_versions() {
    for version in 1..=6 {
        let mut marker = json!({
            "format": format!("breaktest-run-bundle-v{version}"),
            "sealed":true, "run_id":"demo",
            "files":[{"name":"manifest.json","bytes":12,"sha256":"test"}]
        });
        assert_eq!(inventory(&marker, "demo").is_ok(), version == 1);
        marker["storage_format_version"] = json!(version);
        assert_eq!(inventory(&marker, "demo").is_ok(), version <= 5);
        if version <= 5 {
            marker["storage_format_version"] = json!(version.to_string());
            assert!(inventory(&marker, "demo").is_err());
            marker["storage_format_version"] = json!(version % 5 + 1);
            assert!(inventory(&marker, "demo").is_err());
        }
    }
}

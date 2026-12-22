//! Import binary and formatted Performance Monitor logs into a completed run.
use super::{Result, Store, visit};
use crate::{edit, lock_catalog, lock_file};
use chrono::{DateTime, NaiveDateTime};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

const MAX_LOG: u64 = 128 * 1024 * 1024;
const MAX_VALUES: usize = 2_000_000;

mod blg;
fn read_log(path: &Path) -> Result<Vec<u8>> {
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("Select a regular PerfMon log".into());
    }
    let mut buf = Vec::new();
    file.take(MAX_LOG + 1)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    if buf.len() as u64 > MAX_LOG {
        return Err("PerfMon file exceeds 128 MiB. Split it into smaller logs.".into());
    }
    Ok(buf)
}
fn text(buf: Vec<u8>) -> Result<String> {
    if let Some((enc, n)) = encoding_rs::Encoding::for_bom(&buf) {
        let (s, errors) = enc.decode_without_bom_handling(&buf[n..]);
        if errors {
            return Err("Invalid Unicode log".into());
        }
        return Ok(s.into_owned());
    }
    Ok(String::from_utf8(buf).unwrap_or_else(|e| {
        encoding_rs::WINDOWS_1252
            .decode(e.as_bytes())
            .0
            .into_owned()
    }))
}

fn timestamp(s: &str, offset: Option<i32>) -> Result<i64> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Ok(dt.timestamp_millis());
    }
    let offset =
        offset.ok_or("Missing PerfMon time-zone bias. Specify the log's UTC offset in minutes.")?;
    for format in [
        "%m/%d/%Y %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%m/%d/%Y %I:%M:%S%.f %p",
        "%d.%m.%Y %H:%M:%S%.f",
    ] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(s, format) {
            return Ok(dt.and_utc().timestamp_millis() - i64::from(offset) * 60_000);
        }
    }
    Err(format!(
        "Invalid PerfMon timestamp: {}",
        s.chars().take(64).collect::<String>()
    ))
}
fn unit(path: &str) -> &'static str {
    let name = path.rsplit('\\').next().unwrap_or("").to_ascii_lowercase();
    if name.contains('%') {
        "%"
    } else if name.ends_with("/sec") && name.contains("bytes") {
        "B/s"
    } else if name.ends_with("mbytes") {
        "MiB"
    } else if name.ends_with("kbytes") {
        "KiB"
    } else if name.ends_with("bytes") {
        "B"
    } else if name.ends_with("/sec") {
        "/s"
    } else if name.contains("sec/") || name == "system up time" {
        "s"
    } else {
        ""
    }
}

#[derive(Default)]
struct Log {
    // One series per fully qualified counter path. Preserve arbitrary instance names.
    series: BTreeMap<String, Series>,
    recovered: usize,
    matched: usize,
    skipped: usize,
    missing: usize,
    values: usize,
}
struct Series {
    host: String,
    metric: String,
    unit: &'static str,
    interval: i64,
    points: BTreeMap<i64, f64>,
}
fn iso(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .map(|d| d.to_rfc3339())
        .unwrap_or_else(|| ms.to_string())
}
impl Log {
    fn register(
        &mut self,
        host: &str,
        metric: &str,
        inferred: Option<&'static str>,
    ) -> Result<String> {
        if host.is_empty() || host.len() + metric.len() > 4096 {
            return Err("Invalid PerfMon path".into());
        }
        let key = format!(
            "p-{}",
            hex::encode(Sha256::digest(format!("{host}\\{metric}").as_bytes()))
        );
        self.series.entry(key.clone()).or_insert_with(|| Series {
            host: host.into(),
            metric: metric.into(),
            unit: inferred.unwrap_or_else(|| unit(metric)),
            interval: 0,
            points: BTreeMap::new(),
        });

        if self.series.len() > 4096 {
            return Err("Too many PerfMon series (maximum 4096)".into());
        }
        Ok(key)
    }
    fn point(&mut self, key: &str, time: i64, value: f64) -> Result<()> {
        if let Some(old) = self.series.get_mut(key).unwrap().points.insert(time, value)
            && old != value
        {
            return Err(format!(
                "Conflicting readings for the same counter at {}",
                iso(time)
            ));
        }
        self.values += 1;
        if self.values > MAX_VALUES {
            return Err("Too many PerfMon readings. Split the import into smaller files.".into());
        }
        Ok(())
    }

    fn add(
        &mut self,
        data: &str,
        start: i64,
        end: i64,
        override_offset: Option<i32>,
    ) -> Result<()> {
        let first = data.lines().next().ok_or("Empty PerfMon file")?;
        let delimiter = first
            .bytes()
            .find(|c| matches!(c, b',' | b';' | b'\t'))
            .ok_or("Expected a PerfMon CSV or TSV header")?;
        let mut reader = csv::ReaderBuilder::new()
            .delimiter(delimiter)
            .trim(csv::Trim::All)
            .from_reader(data.as_bytes());
        let header = reader.headers().map_err(|e| e.to_string())?.clone();
        if !(2..=4097).contains(&header.len()) {
            return Err("Select a log with 1 to 4096 counters".into());
        }
        // PDH writes the bias in minutes to ADD to the local timestamp to obtain UTC.
        let offset = override_offset.or_else(|| {
            header[0]
                .strip_suffix(')')?
                .rsplit_once('(')?
                .1
                .trim()
                .parse::<i32>()
                .ok()?
                .checked_neg()
        });
        if offset.is_some_and(|n| !(-840..=840).contains(&n)) {
            return Err("Invalid UTC offset in minutes".into());
        }
        let mut keys = vec![];
        for path in header.iter().skip(1) {
            let (host, metric) = if let Some(rest) = path.strip_prefix(r"\\") {
                rest.split_once('\\')
                    .ok_or("Missing PerfMon counter name")?
            } else {
                ("localhost", path.trim_start_matches('\\'))
            };
            if host.is_empty() || !metric.contains('\\') || path.len() > 4096 {
                return Err("Invalid PerfMon counter path".into());
            }
            let key = self.register(host, metric, None)?;
            keys.push(key);
        }
        let before = self.values;
        let mut lo = i64::MAX;
        let mut hi = i64::MIN;
        let mut interval = i64::MAX;
        for record in reader.records() {
            let row = record.map_err(|e| format!("Invalid PerfMon row: {e}"))?;
            let time = timestamp(&row[0], offset)?;
            if time > hi && hi != i64::MIN {
                interval = interval.min(time - hi);
            }
            lo = lo.min(time);
            hi = hi.max(time);
            if time < start || time > end {
                self.skipped += 1;
                continue;
            }
            self.matched += 1;
            for (key, s) in keys.iter().zip(row.iter().skip(1)) {
                let Ok(value) = s.replace(',', ".").parse::<f64>() else {
                    self.missing += 1;
                    continue;
                };
                if !value.is_finite() {
                    self.missing += 1;
                    continue;
                }
                self.point(key, time, value)?;
            }
        }
        if hi == i64::MIN {
            return Err("No PerfMon samples in file".into());
        }
        if lo > end || hi < start || (self.values == before && !(lo >= start && hi <= end)) {
            return Err(format!(
                "No usable overlap. Log {} to {}, test {} to {}. Check the recording time and UTC offset.",
                iso(lo),
                iso(hi),
                iso(start),
                iso(end)
            ));
        }
        if self.values == before {
            return Err("No numeric readings in the test window".into());
        }
        let seconds = if interval == i64::MAX {
            1
        } else {
            ((interval + 500) / 1000).clamp(1, 3600)
        };
        for key in keys {
            self.series.get_mut(&key).unwrap().interval = seconds;
        }
        Ok(())
    }
}

pub fn import_perfmon(
    root: &Path,
    id: &str,
    files: &[PathBuf],
    offset: Option<i32>,
) -> Result<Value> {
    if !root.is_dir() || root.is_symlink() || files.is_empty() {
        return Err("Select a saved run and PerfMon log".into());
    }
    let _editing = lock_file(&root.join(".edit.lock"))?;
    let record = {
        let _catalog = lock_catalog(root)?;
        edit::record(root, id)?
    };
    let start = record["startedMs"].as_i64().ok_or("Missing test start")?;
    let end = record["endedMs"]
        .as_i64()
        .or_else(|| start.checked_add((record["seconds"].as_f64()? * 1000.).round() as i64))
        .ok_or("Missing test end")?;
    let mut log = Log::default();
    for file in files {
        let data = read_log(file)?;
        if file
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("blg"))
        {
            blg::decode(&mut log, &data, start, end, offset)
        } else {
            log.add(&text(data)?, start, end, offset)
        }
        .map_err(|e| {
            format!(
                "{}: {e}",
                file.file_name().unwrap_or_default().to_string_lossy()
            )
        })?;
    }
    let stage = edit::staging_directory(root)?;
    let dir = root.join(id).join("monitoring");
    if dir.is_symlink() {
        return Err("Invalid monitoring directory".into());
    }
    let mut tables = super::tables_for(&dir)?;
    tables["perfmon"] = super::schema()["perfmon"].take();
    let db = Store::create_with_tables(stage.path(), start, tables)?;
    let mut existing = HashSet::new();
    if dir.is_dir() {
        visit(&dir, None, |table, rows| {
            for row in rows {
                let stream = row[1].as_str().ok_or("Missing monitoring stream")?;
                if !log.series.contains_key(stream) {
                    continue;
                }
                match table {
                    "catalog" => {
                        existing.insert(stream.to_owned());
                    }
                    "perfmon" => {
                        let time = row[0].as_i64().ok_or("Invalid sample time")?;
                        if let Some(new) = log.series.get_mut(stream).unwrap().points.remove(&time)
                            && Some(new) != row[2].as_f64()
                        {
                            return Err(format!(
                                "Another value already exists at {}. Original result kept.",
                                iso(time)
                            ));
                        }
                    }
                    _ => {}
                }
            }
            for batch in rows.chunks(128) {
                db.append(table, batch)?;
            }
            Ok(())
        })?;
    }
    let mut values = 0;
    let mut counters = 0;
    let mut first_stream = None;
    for (key, series) in log.series {
        let Some((&first, _)) = series.points.first_key_value() else {
            continue;
        };
        if !existing.contains(&key) {
            let def = json!({"target":series.host,"source":"perfmon","table":"perfmon","instance":"","labels":{},"interval":series.interval,
                "fields":[{"metric":series.metric,"column":"value","kind":"gauge","unit":series.unit}]});
            db.append("catalog", &[json!([first, key, def])])?;
        }
        first_stream.get_or_insert_with(|| format!("perfmon/{key}"));
        counters += 1;
        values += series.points.len();
        let mut batch = Vec::new();
        for (time, value) in series.points {
            batch.push(json!([time, key, value]));
            if batch.len() == 1024 {
                db.append("perfmon", &batch)?;
                batch.clear();
            }
        }
        db.append("perfmon", &batch)?;
    }
    db.seal()?;
    if values > 0 {
        let _publication = lock_file(&root.join(edit::PUBLICATION_LOCK))?;
        let staged = stage.path().join("monitoring");
        if dir.exists() {
            bt_local_db::Embedded::replace_directory(&staged, &dir)?;
        } else {
            fs::rename(staged, dir).map_err(|e| e.to_string())?;
        }
    }
    let mut report = json!({"firstStream":first_stream,"values":values,"series":counters,"matched":log.matched,"outside":log.skipped,"missing":log.missing});
    if log.recovered > 0 {
        report["recovered"] = json!(log.recovered);
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitoring::snapshot;
    const CSV: &str = r#""(PDH-CSV 4.0) (Pacific Standard Time)(480)","\\web\Processor(_Total)\% Processor Time","\\web\Network Interface(NIC, 2)\Bytes Received/sec"
"12/22/2026 01:59:59.999","90","1"
"12/22/2026 02:00:00.000","2.5","123"
"12/22/2026 02:00:01.000","3"," "
"12/22/2026 02:00:02.000","3.75","5.5e2"
"12/22/2026 02:00:02.001","70","10"
"#;
    fn setup() -> (tempfile::TempDir, PathBuf, i64) {
        let tmp = tempfile::tempdir().unwrap();
        let start = timestamp("2026-12-22T10:00:00Z", None).unwrap();
        let run = tmp.path().join("test");
        fs::create_dir(&run).unwrap();
        let file = tmp.path().join("example.csv");
        fs::write(&file, CSV).unwrap();
        crate::atomic_json(
            &run.join("run.json"),
            &json!({"id":"test","status":"finished","startedMs":start,"endedMs":start+2000}),
        )
        .unwrap();
        (tmp, file, start)
    }
    #[test]
    fn exact_window_quoted_instances_and_retry() {
        let (tmp, file, start) = setup();
        let root = tmp.path();
        let import = || import_perfmon(root, "test", std::slice::from_ref(&file), None);
        let mut report = import().unwrap();
        assert!(
            report
                .as_object_mut()
                .unwrap()
                .remove("firstStream")
                .unwrap()
                .as_str()
                .unwrap()
                .starts_with("perfmon/")
        );
        assert_eq!(
            report,
            json!({"values":5,"series":2,"matched":3,"outside":2,"missing":1})
        );
        let view = snapshot(root, "test").unwrap();
        let data = &view["data"];
        assert_eq!(view["origin"], start);
        let cat = data["catalog"].as_array().unwrap();
        let network = cat
            .iter()
            .find(|r| r[2]["fields"][0]["unit"] == "B/s")
            .unwrap();
        assert_eq!(network[2]["fields"][0]["kind"], "gauge");
        assert_eq!(network[2]["target"], "web");
        assert_eq!(
            network[2]["fields"][0]["metric"],
            r"Network Interface(NIC, 2)\Bytes Received/sec"
        );
        let points = data["perfmon"].as_array().unwrap();
        assert_eq!(points.len(), 5);
        assert_eq!(points[0][0], start);
        assert_eq!(points[4][0], start + 2000);
        assert!(points.iter().any(|r| r[1] == network[1] && r[2] == 550.0));
        assert_eq!(import().unwrap()["values"], 0);
        fs::write(&file, CSV.replace("2.5", "4.25")).unwrap();
        assert!(import().unwrap_err().contains("already exists"));
        assert_eq!(snapshot(root, "test").unwrap(), view);
    }
    #[test]
    fn multiple_logs_preserve_other_sources_and_failed_import_is_atomic() {
        let (tmp, file, start) = setup();
        let root = tmp.path();
        let db = Store::create(&root.join("test"), start).unwrap();
        db.append("prometheus", &[json!([start, "0", 9.25])])
            .unwrap();
        db.seal().unwrap();
        let original = snapshot(root, "test").unwrap();
        let other = root.join("local.tsv");
        let tsv = "(PDH-TSV 4.0) (CET)(-60)\t\\\\db\\Memory\\Available MBytes\r\n12/22/2026 11:00:01.500\t23,5\r\n";
        let write = |s: &str| {
            fs::write(
                &other,
                "\u{feff}"
                    .encode_utf16()
                    .chain(s.encode_utf16())
                    .flat_map(u16::to_le_bytes)
                    .collect::<Vec<_>>(),
            )
            .unwrap()
        };
        let files = [file, other.clone()];
        write(&tsv.replace("2026", "2025"));
        assert!(
            import_perfmon(root, "test", &files, None)
                .unwrap_err()
                .contains("overlap")
        );
        assert_eq!(snapshot(root, "test").unwrap(), original);
        write(tsv);
        let result = import_perfmon(root, "test", &files, None).unwrap();
        assert_eq!(result["values"], 6);
        let data = &snapshot(root, "test").unwrap()["data"];
        assert_eq!(data["prometheus"], original["data"]["prometheus"]);
        assert!(
            data["perfmon"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r[0] == start + 1500 && r[2] == 23.5)
        );
    }
    #[test]
    fn offset_override_and_invalid_files() {
        let (tmp, file, _) = setup();
        let root = tmp.path();
        fs::write(&file, CSV.replace("(480)", "")).unwrap();
        let import = |offset| import_perfmon(root, "test", std::slice::from_ref(&file), offset);
        assert!(import(None).is_err());
        assert!(import(Some(0)).is_err());
        assert!(!root.join("test/monitoring").exists());
        assert_eq!(import(Some(-480)).unwrap()["values"], 5);
        fs::write(&file, CSV.replace("12/22/2026", "invalid")).unwrap();
        assert!(import(None).is_err());
    }
}

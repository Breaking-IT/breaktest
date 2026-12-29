//! Run-owned bounded dataset. Portable archives carry logical rows, never DB paths.
pub mod limits;
mod overview;
mod perfmon;
mod servers;
use super::{atomic_json, read, run, valid_id};
use bt_local_db::Embedded;
pub use perfmon::import_perfmon;
use serde_json::{Value, json};
pub use servers::{METRICS, ServerSeries, Statistics, server_statistics, servers};
use std::{
    fs,
    io::{BufRead, Read, Write},
    path::Path,
};

type Result<T> = std::result::Result<T, String>;
pub(crate) const ENTRY: &str = "monitoring-v1.jsonl";
const TABLES: &[(&str, &[&str])] = &[
    ("catalog", &["descriptor"]),
    ("events", &["state"]),
    ("prometheus", &["value"]),
    ("perfmon", &["value"]),
    // Legacy table definitions keep already exported results readable.
    (
        "windows_cpu",
        &["utilization_pct", "user_pct", "privileged_pct"],
    ),
    (
        "windows_memory",
        &[
            "available_bytes",
            "committed_bytes",
            "commit_limit_bytes",
            "cache_bytes",
            "pages_per_second",
        ],
    ),
    (
        "windows_system",
        &[
            "processes",
            "threads",
            "processor_queue",
            "context_switches_per_second",
            "uptime_seconds",
        ],
    ),
    (
        "windows_disk",
        &[
            "read_bytes_per_second",
            "write_bytes_per_second",
            "reads_per_second",
            "writes_per_second",
            "queue_length",
        ],
    ),
    (
        "windows_network",
        &[
            "rx_bytes_per_second",
            "tx_bytes_per_second",
            "rx_packets_per_second",
            "tx_packets_per_second",
        ],
    ),
    (
        "linux_cpu",
        &[
            "user", "nice", "system", "idle", "iowait", "irq", "softirq", "steal",
        ],
    ),
    (
        "linux_memory",
        &[
            "total",
            "available",
            "free",
            "cached",
            "swap_total",
            "swap_free",
        ],
    ),
    (
        "linux_network",
        &[
            "rx_bytes",
            "rx_packets",
            "rx_errors",
            "rx_drops",
            "tx_bytes",
            "tx_packets",
            "tx_errors",
            "tx_drops",
        ],
    ),
    (
        "linux_disk",
        &[
            "reads",
            "sectors_read",
            "read_ms",
            "writes",
            "sectors_written",
            "write_ms",
            "busy_ms",
        ],
    ),
    (
        "linux_load",
        &["load1", "load5", "load15", "cores", "runnable", "tasks"],
    ),
    (
        "linux_paging",
        &["swap_in", "swap_out", "major_faults", "oom_kills"],
    ),
    (
        "linux_filesystem",
        &["used_pct", "used", "available", "total"],
    ),
    (
        "linux_tcp",
        &[
            "established",
            "time_wait",
            "opened_out",
            "opened_in",
            "segments_in",
            "segments_out",
            "retransmits",
            "failed",
            "resets",
            "listen_overflows",
            "listen_drops",
        ],
    ),
    (
        "linux_process",
        &["cpu_ms", "memory", "threads", "processes"],
    ),
];
// Results recorded before a group existed lack its tables.
const LATER_GROUPS: &[&[&str]] = &[
    &["perfmon"],
    &[
        "windows_cpu",
        "windows_memory",
        "windows_system",
        "windows_disk",
        "windows_network",
    ],
    &[
        "linux_load",
        "linux_paging",
        "linux_filesystem",
        "linux_tcp",
        "linux_process",
    ],
];
pub fn fields(name: &str) -> Option<&'static [&'static str]> {
    TABLES.iter().find(|t| t.0 == name).map(|t| t.1)
}
fn schema() -> Value {
    let mut tables = json!({});
    for &(name, cols) in TABLES {
        let mut columns = vec![
            json!(["time", "timestamp_ms", false]),
            json!(["stream", "text", false]),
        ];
        for field in cols {
            let kind = match name {
                "catalog" | "events" => "json",
                "prometheus" | "perfmon" | "linux_load" | "linux_filesystem" => "float64",
                n if n.starts_with("windows_") => "float64",
                _ => "uint64",
            };
            columns.push(json!([field, kind, kind != "json"]));
        }
        tables[name] = Value::Array(columns);
    }
    tables
}
fn supported_schema(tables: &Value) -> bool {
    let mut expected = schema();
    for group in LATER_GROUPS {
        if tables.get(group[0]).is_none() {
            expected
                .as_object_mut()
                .unwrap()
                .retain(|name, _| !group.contains(&name.as_str()));
        }
    }
    tables == &expected
}

fn tables_for(dir: &Path) -> Result<Value> {
    if dir.is_dir() {
        let mut manifest = read(&dir.join("manifest.json"))?;
        if manifest["version"] != 1 || !supported_schema(&manifest["tables"]) {
            return Err("Unsupported monitoring schema".into());
        }
        return Ok(manifest["tables"].take());
    }
    let mut tables = schema();
    tables
        .as_object_mut()
        .unwrap()
        .retain(|name, _| !name.starts_with("windows_") && name != "perfmon");
    Ok(tables)
}
// The read path accepts metadata from other installations. Restrict bindings to
// known numeric columns and declarative calculations, including on archive import.
fn valid_descriptor(d: &Value) -> bool {
    let Some(table) = d["table"].as_str() else {
        return false;
    };
    let Some(cols) = fields(table) else {
        return false;
    };
    !matches!(table, "catalog" | "events")
        && d["target"].is_string()
        && d["instance"].is_string()
        && d["interval"]
            .as_u64()
            .is_some_and(|s| (1..=3600).contains(&s))
        && d["labels"]
            .as_object()
            .is_some_and(|labels| labels.values().all(Value::is_string))
        && d["fields"].as_array().is_some_and(|items| {
            items.len() == cols.len()
                && items.iter().zip(cols).all(|(item, col)| {
                    item["column"] == *col
                        && item["metric"].is_string()
                        && item["unit"].is_string()
                        && matches!(
                            item["kind"].as_str(),
                            Some("gauge" | "sum" | "counter" | "unknown")
                        )
                })
        })
}

/// The dataset a run collects into, and the one its rows are compacted into when it ends.
const COLLECTED: &str = "monitoring";
const COMPACTED: &str = "compact";
/// Rows of one query.
const PAGE: usize = 16_384;
/// Tables read at once. The time goes to opening files, which more threads only slow down.
const READERS: usize = 3;
/// Flushes a finished dataset may keep. Each is a directory with three files per table,
/// all of which a chart has to open.
const MAX_FLUSHES: usize = 8;

fn dataset(manifest: &Value) -> &'static str {
    if manifest["dataset"] == COMPACTED {
        COMPACTED
    } else {
        COLLECTED
    }
}

fn create_dataset(db: &Embedded, name: &str, tables: &Value, settings: Value) -> Result<()> {
    let profile = json!({"version":1,"lifecycle":"bounded","tables":tables,"settings":settings});
    db.admin(&format!("/datasets/{name}/create"), &profile)
        .map(|_| ())
}

fn append_rows(db: &Embedded, name: &str, table: &str, rows: &[Value]) -> Result<()> {
    let path = format!("/datasets/{name}/append");
    let body = json!({"table":table,"rows":rows});
    // A busy flush rejects this batch before insertion. Never replay ambiguous errors.
    let mut delay = 5;
    loop {
        match db.admin(&path, &body) {
            Err(e) if e == "429 dataset flush backlog" && delay <= 640 => {
                std::thread::sleep(std::time::Duration::from_millis(delay));
                delay *= 2;
            }
            result => return result.map(|_| ()),
        }
    }
}

pub struct Store {
    continuity: std::sync::Mutex<overview::Tracker>,
    db: Embedded,
    dir: std::path::PathBuf,
}
impl Store {
    pub fn create(run_dir: &Path, origin: i64) -> Result<Self> {
        Self::create_with_tables(run_dir, origin, tables_for(&run_dir.join("monitoring"))?)
    }
    fn create_with_tables(run_dir: &Path, origin: i64, tables: Value) -> Result<Self> {
        let dir = run_dir.join("monitoring");
        fs::create_dir(&dir).map_err(|e| e.to_string())?;
        let db = Embedded::open(&dir, run::key()?, false)?;
        // A crash loses at most the last flush interval. The live view does not wait for it.
        create_dataset(
            &db,
            COLLECTED,
            &tables,
            json!({"flush_ms":10_000,"flush_rows":4096,"flush_bytes":1_048_576}),
        )?;
        atomic_json(
            &dir.join("manifest.json"),
            &json!({"version":1,"origin":origin,"tables":tables}),
        )?;
        Ok(Self {
            db,
            dir,
            continuity: Default::default(),
        })
    }
    pub fn append(&self, table: &str, rows: &[Value]) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let width = fields(table).ok_or("Unknown monitoring table")?.len() + 2;
        if rows.iter().any(|r| {
            r.as_array().is_none_or(|a| a.len() != width)
                || r[0].as_i64().is_none_or(|t| !(0..i64::MAX).contains(&t))
                || !r[1].is_string()
                || (table == "catalog" && !valid_descriptor(&r[2]))
                || (table == "events"
                    && (!r[2]["message"].is_string() || !r[2]["available"].is_boolean()))
        }) {
            return Err("Invalid monitoring row".into());
        }
        append_rows(&self.db, COLLECTED, table, rows)?;
        if table == "prometheus" {
            self.continuity.lock().unwrap().observe(rows);
        }
        Ok(())
    }
    pub fn seal(self) -> Result<()> {
        self.db.admin("/datasets/monitoring/seal", &json!({}))?;
        let Self {
            db,
            dir,
            continuity,
        } = self;
        // The rows are safe by now: if this fails, reading them is only slower.
        if let Err(e) = compact(db, &dir) {
            eprintln!("Monitoring data was not compacted: {e}");
        }
        // An absent index only disables acceleration. Raw rows stay authoritative.
        if let Err(e) = continuity.into_inner().unwrap().publish(&dir) {
            eprintln!("Monitoring continuity index was not saved: {e}");
        }
        let _ = fs::remove_file(dir.join("live.json"));
        Ok(())
    }
    pub fn publish(&self, snapshot: &Value) -> Result<()> {
        atomic_json(&self.dir.join("live.json"), snapshot)
    }
}
/// Copies a sealed dataset of many flushes into one of a few, which then replaces it.
fn compact(db: Embedded, dir: &Path) -> Result<()> {
    let collected = dir.join(".datasets").join(format!("dataset-{COLLECTED}"));
    let flushes = fs::read_dir(&collected)
        .map_err(|e| e.to_string())?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("generation-"))
        .count();
    if flushes <= MAX_FLUSHES {
        return Ok(());
    }
    let path = dir.join("manifest.json");
    let mut manifest = read(&path)?;
    let copy = || {
        create_dataset(
            &db,
            COMPACTED,
            &manifest["tables"],
            json!({"flush_ms":60_000,"flush_rows":65_536,"flush_bytes":8_388_608}),
        )?;
        each_table(&manifest, None, |table, streams| {
            visit_table(&db, COLLECTED, table, streams, 0..i64::MAX, |rows| {
                rows.chunks(1000)
                    .try_for_each(|part| append_rows(&db, COMPACTED, table, part))
            })
        })?;
        db.admin(&format!("/datasets/{COMPACTED}/seal"), &json!({}))
    };
    let copied = copy();
    drop(db);
    if let Err(e) = copied {
        let _ = fs::remove_dir_all(collected.with_file_name(format!("dataset-{COMPACTED}")));
        return Err(e);
    }
    // Readers go by the manifest, so they find either dataset complete.
    manifest["dataset"] = json!(COMPACTED);
    atomic_json(&path, &manifest)?;
    fs::remove_dir_all(collected).map_err(|e| e.to_string())
}

/// The tables a selection needs, each with its streams (`None`: all of them).
fn wanted<'a>(
    manifest: &Value,
    selection: Option<&'a [String]>,
) -> Vec<(&'static str, Option<Vec<&'a str>>)> {
    TABLES
        .iter()
        .filter(|(table, _)| manifest["tables"].get(table).is_some())
        .filter_map(|&(table, _)| match selection {
            Some(ids) if !matches!(table, "catalog" | "events") => {
                let streams: Vec<_> = ids
                    .iter()
                    .filter_map(|s| s.split_once('/'))
                    .filter_map(|(name, id)| (name == table).then_some(id))
                    .collect();
                (!streams.is_empty()).then_some((table, Some(streams)))
            }
            _ => Some((table, None)),
        })
        .collect()
}

/// Runs `read` for every selected table, several at a time, and returns the results in order.
fn each_table<T: Send>(
    manifest: &Value,
    selection: Option<&[String]>,
    read: impl Fn(&'static str, Option<&[&str]>) -> Result<T> + Sync,
) -> Result<Vec<(&'static str, T)>> {
    let tables = wanted(manifest, selection);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..READERS.min(tables.len()) {
            scope.spawn(|| {
                while let Some((table, streams)) =
                    tables.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    let result = read(table, streams.as_deref());
                    done.lock().unwrap().push((*table, result));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    done.sort_by_key(|(table, _)| TABLES.iter().position(|t| t.0 == *table));
    done.into_iter()
        .map(|(table, result)| result.map(|value| (table, value)))
        .collect()
}

/// Passes on the rows of a table by time, in pages.
fn visit_table(
    db: &Embedded,
    dataset: &str,
    table: &str,
    streams: Option<&[&str]>,
    times: std::ops::Range<i64>,
    mut apply: impl FnMut(Vec<Value>) -> Result<()>,
) -> Result<()> {
    let path = format!("/datasets/{dataset}/query");
    let mut start = times.start;
    loop {
        let mut query = json!({"table":table,"start":start,"end":times.end,"limit":PAGE,"order_by":["time","asc"]});
        // One scan for all streams: each has to open every flush of the table.
        if let Some(ids) = streams {
            query["filters"] = json!([["stream", "in", ids]])
        }
        let mut page = db.admin(&path, &query)?;
        // Transfer ownership to snapshot readers instead of cloning every cell.
        let Value::Array(mut rows) = page["rows"].take() else {
            return Err("Missing monitoring rows".into());
        };
        if rows.len() < PAGE {
            return if rows.is_empty() { Ok(()) } else { apply(rows) };
        }
        // Keep equal timestamps together, even across a page boundary.
        start = rows.last().unwrap()[0]
            .as_i64()
            .ok_or("Invalid sample time")?;
        let split = rows.partition_point(|r| r[0].as_i64().unwrap_or_default() < start);
        if split == 0 {
            return Err("Too many monitoring rows at one timestamp".into());
        }
        rows.truncate(split);
        apply(rows)?;
    }
}

/// Every row, a table at a time and without holding a whole one in memory.
fn visit(dir: &Path, mut apply: impl FnMut(&str, &[Value]) -> Result<()>) -> Result<()> {
    let manifest = read(&dir.join("manifest.json"))?;
    let db = Embedded::open(dir, run::key()?, true)?;
    for (table, _) in wanted(&manifest, None) {
        visit_table(&db, dataset(&manifest), table, None, 0..i64::MAX, |rows| {
            apply(table, &rows)
        })?;
    }
    Ok(())
}
pub(crate) fn export(dir: &Path, mut out: impl Write) -> Result<()> {
    if dir.is_symlink() {
        return Err("Invalid monitoring directory".into());
    }
    let mut m = read(&dir.join("manifest.json"))?;
    // How this copy is stored says nothing about the exported rows.
    m.as_object_mut()
        .ok_or("Invalid monitoring manifest")?
        .remove("dataset");
    writeln!(out, "{m}").map_err(|e| e.to_string())?;
    visit(dir, |table, rows| {
        for row in rows {
            writeln!(out, "[\"{table}\",{row}]").map_err(|e| e.to_string())?
        }
        Ok(())
    })
}
pub(crate) fn import(run_dir: &Path, mut input: impl BufRead) -> Result<()> {
    let mut buf = String::new();
    let mut store = None;
    let mut table = String::new();
    let mut rows = Vec::new();
    let mut bytes = 0;
    loop {
        buf.clear();
        if (&mut input)
            .take(131073)
            .read_line(&mut buf)
            .map_err(|e| e.to_string())?
            == 0
        {
            break;
        }
        if buf.len() > 131072 {
            return Err("Oversized monitoring row".into());
        }
        let v: Value = serde_json::from_str(&buf).map_err(|e| e.to_string())?;
        let Some(db): Option<&Store> = store.as_ref() else {
            if v["version"] != 1 || !supported_schema(&v["tables"]) {
                return Err("Unsupported monitoring schema".into());
            }
            store = Some(Store::create_with_tables(
                run_dir,
                v["origin"].as_i64().ok_or("Missing monitoring origin")?,
                v["tables"].clone(),
            )?);
            continue;
        };
        let next = v[0].as_str().ok_or("Invalid monitoring table")?;
        if next != table || bytes > 1048576 || rows.len() >= 4096 {
            db.append(&table, &rows)?;
            rows.clear();
            bytes = 0;
            table = next.into()
        }
        rows.push(v[1].clone());
        bytes += buf.len();
    }
    let db = store.ok_or("Empty monitoring stream")?;
    db.append(&table, &rows)?;
    db.seal()
}
pub(crate) fn rewrite(original: &Path, published: &Path, record: &Value, trim: bool) -> Result<()> {
    let dir = original.join("monitoring");
    if !dir.is_dir() {
        return Ok(());
    }
    let start = record["startedMs"].as_i64().ok_or("Missing start")?;
    let end = record["endedMs"].as_i64().unwrap_or(i64::MAX);
    let db = Store::create_with_tables(published, start, tables_for(&dir)?)?;
    visit(&dir, |t, rows| {
        let kept: Vec<_> = rows
            .iter()
            .filter(|r| {
                !trim || t == "catalog" || r[0].as_i64().is_some_and(|x| x >= start && x < end)
            })
            .cloned()
            .collect();
        for part in kept.chunks(100) {
            db.append(t, part)?
        }
        Ok(())
    })?;
    db.seal()
}
pub fn snapshot(root: &Path, id: &str) -> Result<Value> {
    selected(root, id, None)
}
/// A catalog-only request passes an empty list. A chart needs only its bound streams.
pub fn selected(root: &Path, id: &str, streams: Option<&[String]>) -> Result<Value> {
    selected_range(root, id, streams, None, None)
}

/// Studio chart selection. Only request an overview for independent raw gauges.
/// Returns a normal snapshot when the stored data cannot be safely bucketed.
pub fn chart(
    root: &Path,
    id: &str,
    streams: &[String],
    width_seconds: Option<i64>,
) -> Result<Value> {
    selected_range(root, id, Some(streams), None, width_seconds)
}

// A publication replaces the entire file. Read one generation per request,
// including its catalog and outage events, even when no samples are wanted.
fn live_data(path: &Path, streams: Option<&[String]>) -> Option<Value> {
    if path.is_symlink() {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let Some(streams) = streams else {
        return serde_json::from_slice(&bytes).ok();
    };
    // Skip decoding unrequested tables. A stream ID can contain another slash.
    let tables: std::collections::BTreeMap<String, &serde_json::value::RawValue> =
        serde_json::from_slice(&bytes).ok()?;
    let mut data = serde_json::Map::new();
    for (table, raw) in tables {
        if matches!(table.as_str(), "catalog" | "events") {
            data.insert(table, serde_json::from_str(raw.get()).ok()?);
            continue;
        }
        let ids: std::collections::HashSet<_> = streams
            .iter()
            .filter_map(|s| s.split_once('/'))
            .filter_map(|(name, id)| (name == table).then_some(id))
            .collect();
        if ids.is_empty() {
            continue;
        }
        // Reuse the metadata decoder and filter its array in place.
        let mut samples: Value = serde_json::from_str(raw.get()).ok()?;
        let rows = samples.as_array_mut()?;
        rows.retain(|row| row[1].as_str().is_some_and(|id| ids.contains(id)));
        if !rows.is_empty() {
            data.insert(table, samples);
        }
    }
    Some(Value::Object(data))
}

fn selected_range(
    root: &Path,
    id: &str,
    streams: Option<&[String]>,
    range: Option<[f64; 2]>,
    width_seconds: Option<i64>,
) -> Result<Value> {
    if !valid_id(id) {
        return Err("Invalid run ID".into());
    }
    let _publication = super::edit::read_publication(root)?;
    let dir = root.join(id).join("monitoring");
    if !dir.is_dir() {
        return Ok(Value::Null);
    }
    if dir.is_symlink() || root.join(id).is_symlink() {
        return Err("Invalid monitoring directory".into());
    }
    let mut view = read(&dir.join("manifest.json"))?;
    let source = dataset(&view);
    if view["version"] != 1 {
        return Err("Unsupported monitoring schema".into());
    }
    if let Some(view) = view.as_object_mut() {
        view.remove("dataset");
    }
    if let Some(data) = live_data(&dir.join("live.json"), streams) {
        view["data"] = data;
        return Ok(view);
    }
    // The DB uses absolute milliseconds and an exclusive end. Round outwards
    // and leave the exact inclusive seconds filter to the caller.
    let origin = view["origin"].as_f64().unwrap_or_default();
    let times = match range {
        Some([from, to]) if from.is_finite() && to.is_finite() && from <= to => {
            let start = (origin + from * 1000.).floor() as i64;
            let end = (origin + to * 1000.).ceil() as i64;
            start.max(0)..end.saturating_add(1).max(1)
        }
        _ => 0..i64::MAX,
    };
    let db = Embedded::open(&dir, run::key()?, true)?;
    if let (Some(width), Some(ids), Some(origin)) =
        (width_seconds, streams, view["origin"].as_i64())
        && let Ok(data) = overview::query(&db, &dir, source, origin, ids, width)
    {
        view["data"] = data;
        return Ok(view);
    }
    let tables = each_table(&view, streams, |table, streams| {
        let mut all = Vec::new();
        // Catalog entries and outage events can predate the selected window.
        let bounds = if streams.is_some() {
            times.clone()
        } else {
            0..i64::MAX
        };
        visit_table(&db, source, table, streams, bounds, |rows| {
            if all.is_empty() {
                all = rows;
            } else {
                all.extend(rows);
            }
            Ok(())
        })?;
        Ok(all)
    })?;
    view["data"] = tables
        .into_iter()
        .filter(|(_, rows)| !rows.is_empty())
        .map(|(table, rows)| (table.to_owned(), Value::Array(rows)))
        .collect::<serde_json::Map<_, _>>()
        .into();
    Ok(view)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_selection_tracks_replaced_history_and_sealing() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("run");
        fs::create_dir(&dir).unwrap();
        let store = Store::create(&dir, 0).unwrap();
        let read = |ids: &[String]| selected(tmp.path(), "run", Some(ids)).unwrap()["data"].take();
        let metadata = json!({"catalog":[[0,"a/b",{}]],"events":[[20,"m",{"available":false}]]});
        let mut live = metadata.clone();
        live["linux_network"] = json!([[11, "a/b", u64::MAX], [12, "x", 3], [22, "a/b", 0]]);
        live["prometheus"] = json!([[11, "a/b", null]]);
        store.publish(&live).unwrap();
        assert_eq!(snapshot(tmp.path(), "run").unwrap()["data"], live);
        assert_eq!(read(&[]), metadata);
        let ids = ["linux_network/a/b".to_owned()];
        let mut expected = metadata.clone();
        expected["linux_network"] = json!([[11, "a/b", u64::MAX], [22, "a/b", 0]]);
        assert_eq!(read(&ids), expected);
        expected["prometheus"] = json!([[11, "a/b", null]]);
        assert_eq!(
            read(&["linux_network/a/b".into(), "prometheus/a/b".into()]),
            expected
        );
        store
            .publish(&json!({"prometheus":[[33,"new",1]]}))
            .unwrap();
        assert_eq!(read(&ids), json!({}));
        store
            .append("prometheus", &[json!([44, "new", 2])])
            .unwrap();
        store.seal().unwrap();
        assert_eq!(
            read(&["prometheus/new".into()]),
            json!({"prometheus":[[44,"new",2.0]]})
        );
    }

    #[test]
    fn bulk_import_preserves_every_sample_once() {
        let tmp = tempfile::tempdir().unwrap();
        let mut bytes = vec![];
        writeln!(
            bytes,
            "{}",
            json!({"origin":0,"version":1,"tables":schema()})
        )
        .unwrap();
        for i in 0..25000 {
            writeln!(bytes, r#"["prometheus",[{i},"a",1.5]]"#).unwrap();
        }
        let dest = tmp.path().join("copy");
        fs::create_dir(&dest).unwrap();
        import(&dest, bytes.as_slice()).unwrap();
        let data = snapshot(tmp.path(), "copy").unwrap();
        let rows = data["data"]["prometheus"].as_array().unwrap();
        assert_eq!(rows.len(), 25000);
        assert!(rows.iter().enumerate().all(|(i, row)| row[0] == i));
    }
    #[test]
    fn selected_page_boundary_keeps_equal_timestamps_together() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("run");
        fs::create_dir(&dir).unwrap();
        let store = Store::create(&dir, 0).unwrap();
        // PAGE is not divisible by three. The last poll on page one
        // must be returned in full by the next query.
        for start in (0..PAGE + 5).step_by(500) {
            let rows: Vec<_> = (start..(start + 500).min(PAGE + 5))
                .map(|n| json!([n / 3, (n % 3).to_string(), n as f64]))
                .collect();
            store.append("prometheus", &rows).unwrap();
        }
        store.seal().unwrap();
        let ids = ["0", "1", "2"].map(|s| format!("prometheus/{s}"));
        let data = selected(tmp.path(), "run", Some(&ids)).unwrap();
        let rows = data["data"]["prometheus"].as_array().unwrap();
        assert_eq!(rows.len(), PAGE + 5);
        for (t, poll) in rows.chunks(3).enumerate() {
            for id in 0..3 {
                assert!(poll.contains(&json!([t, id.to_string(), (3 * t + id) as f64])));
            }
        }
    }

    #[test]
    fn a_finished_run_is_compacted_without_changing_its_rows() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let polls = 12;
        let flushes = |dir: &Path, name: &str| {
            fs::read_dir(dir.join(".datasets").join(format!("dataset-{name}")))
                .map(|d| {
                    d.flatten()
                        .filter(|e| e.file_name().to_string_lossy().starts_with("generation-"))
                        .count()
                })
                .ok()
        };
        // Every poll fills the buffer. Waiting for its flush keeps it from joining the next.
        let record = |id: &str, seal: bool| {
            let dir = root.join(id);
            fs::create_dir(&dir).unwrap();
            let store = Store::create(&dir, 0).unwrap();
            for poll in 0..polls {
                let rows = |table: &str| -> Vec<Value> {
                    (0..2100)
                        .map(|n| match table {
                            "prometheus" => json!([poll, format!("p{n}"), n]),
                            _ => json!([poll, format!("m{n}"), n, 2, 3, 4, 5, 6]),
                        })
                        .collect()
                };
                store.append("prometheus", &rows("prometheus")).unwrap();
                store.append("linux_memory", &rows("linux_memory")).unwrap();
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
                while flushes(&dir.join("monitoring"), COLLECTED) <= Some(poll) {
                    assert!(std::time::Instant::now() < deadline, "no flush");
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
            if seal {
                store.seal().unwrap();
            } else {
                store
                    .db
                    .admin("/datasets/monitoring/seal", &json!({}))
                    .unwrap();
            }
            dir.join("monitoring")
        };
        let plain = record("plain", false);
        let compacted = record("compacted", true);
        assert!(flushes(&plain, COLLECTED).unwrap() > MAX_FLUSHES);
        assert_eq!(flushes(&compacted, COLLECTED), None, "replaced");
        assert!(flushes(&compacted, COMPACTED).unwrap() <= MAX_FLUSHES);

        let streams = ["prometheus/p7", "prometheus/p2099", "linux_memory/m3"].map(String::from);
        for streams in [None, Some(&streams[..])] {
            assert_eq!(
                selected(root, "plain", streams).unwrap(),
                selected(root, "compacted", streams).unwrap()
            );
        }
        let some = selected(root, "compacted", Some(&streams)).unwrap();
        assert_eq!(some["data"]["prometheus"].as_array().unwrap().len(), 24);
        assert_eq!(some["data"]["linux_memory"].as_array().unwrap().len(), 12);

        let mut bytes = vec![];
        export(&compacted, &mut bytes).unwrap();
        fs::create_dir(root.join("copy")).unwrap();
        import(&root.join("copy"), bytes.as_slice()).unwrap();
        assert_eq!(
            snapshot(root, "copy").unwrap(),
            snapshot(root, "plain").unwrap()
        );
    }
    #[test]
    fn legacy_manifest_and_perfmon_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let mut tables = schema();
        tables
            .as_object_mut()
            .unwrap()
            .retain(|name, _| !name.starts_with("windows_"));
        tables.as_object_mut().unwrap().remove("perfmon");
        for name in LATER_GROUPS[2] {
            tables.as_object_mut().unwrap().remove(*name);
        }
        let old = json!({"version":1,"origin":0,"tables":tables}).to_string();
        let legacy = tmp.path().join("legacy");
        fs::create_dir(&legacy).unwrap();
        import(&legacy, old.as_bytes()).unwrap();
        let dir = tmp.path().join("windows");
        fs::create_dir(&dir).unwrap();
        let db = Store::create_with_tables(&dir, 0, schema()).unwrap();
        db.append(
            "windows_disk",
            &[json!([1000, "a", 1.5, 2.0, null, 0.0, 1.0])],
        )
        .unwrap();
        db.seal().unwrap();
        let mut out = vec![];
        export(&dir.join("monitoring"), &mut out).unwrap();
        let copy = tmp.path().join("copy");
        fs::create_dir(&copy).unwrap();
        import(&copy, out.as_slice()).unwrap();
        assert_eq!(
            snapshot(tmp.path(), "copy").unwrap(),
            snapshot(tmp.path(), "windows").unwrap()
        );
    }
    #[test]
    fn portable() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Store::create(tmp.path(), 1000).unwrap();
        assert!(
            db.append("catalog", &[json!([1000,"a",{"name":"invalid"}])])
                .is_err()
        );
        let descriptor = json!({
            "target":"app","instance":"one","interval":5,"labels":{},
            "table":"prometheus","fields":[{"metric":"heap","kind":"gauge","unit":"B","column":"value"}]
        });
        db.append("catalog", &[json!([1000, "a", descriptor])])
            .unwrap();
        db.append(
            "prometheus",
            &[json!([1000, "a", 1.25]), json!([2000, "a", null])],
        )
        .unwrap();
        db.append(
            "linux_network",
            &[json!([1000, "b", 9007199254740993u64, 1, 2, 3, 4, 5, 6, 7])],
        )
        .unwrap();
        db.seal().unwrap();
        let mut bytes = vec![];
        export(&tmp.path().join("monitoring"), &mut bytes).unwrap();
        let dest = tmp.path().join("copy");
        fs::create_dir(&dest).unwrap();
        import(&dest, bytes.as_slice()).unwrap();
        let catalog = selected(tmp.path(), "copy", Some(&[])).unwrap();
        assert!(catalog["data"]["prometheus"].is_null());
        let selected = selected(tmp.path(), "copy", Some(&["prometheus/a".into()])).unwrap();
        assert_eq!(selected["data"]["prometheus"][0][2], 1.25);
        assert!(selected["data"]["linux_network"].is_null());
        let data = snapshot(tmp.path(), "copy").unwrap();
        assert_eq!(data["data"]["prometheus"][0][2], 1.25);
        assert_eq!(data["data"]["linux_network"][0][2], 9007199254740993u64);
    }
}

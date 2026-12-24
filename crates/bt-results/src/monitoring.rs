//! Run-owned bounded dataset. Portable archives carry logical rows, never DB paths.
mod perfmon;
use super::{atomic_json, read, run, valid_id};
use bt_local_db::Embedded;
pub use perfmon::import_perfmon;
use serde_json::{Value, json};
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

pub struct Store {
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
        let profile = json!({
           "version":1,"lifecycle":"bounded","tables":tables,
           "settings":{"flush_ms":2000,"flush_rows":4096,"flush_bytes":1048576}
        });
        db.admin("/datasets/monitoring/create", &profile)?;
        atomic_json(
            &dir.join("manifest.json"),
            &json!({"version":1,"origin":origin,"tables":tables}),
        )?;
        Ok(Self { db, dir })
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
        let body = json!({"table":table,"rows":rows});
        // A busy flush rejects this batch before insertion. Never replay ambiguous errors.
        let mut delay = 5;
        loop {
            match self.db.admin("/datasets/monitoring/append", &body) {
                Err(e) if e == "429 dataset flush backlog" && delay <= 640 => {
                    std::thread::sleep(std::time::Duration::from_millis(delay));
                    delay *= 2;
                }
                result => return result.map(|_| ()),
            }
        }
    }
    pub fn seal(self) -> Result<()> {
        self.db.admin("/datasets/monitoring/seal", &json!({}))?;
        let _ = fs::remove_file(self.dir.join("live.json"));
        Ok(())
    }
    pub fn publish(&self, snapshot: &Value) -> Result<()> {
        atomic_json(&self.dir.join("live.json"), snapshot)
    }
}
fn visit(
    dir: &Path,
    selection: Option<&[String]>,
    mut apply: impl FnMut(&str, &[Value]) -> Result<()>,
) -> Result<()> {
    let manifest = read(&dir.join("manifest.json"))?;
    let db = Embedded::open(dir, run::key()?, true)?;
    for &(table, _) in TABLES {
        if manifest["tables"].get(table).is_none() {
            continue;
        }
        let streams = match selection {
            Some(ids) if !matches!(table, "catalog" | "events") => ids
                .iter()
                .filter_map(|s| s.split_once('/'))
                .filter_map(|(name, id)| (name == table).then_some(Some(id)))
                .collect::<Vec<_>>(),
            _ => vec![None],
        };
        for stream in streams {
            let mut start = 0;
            loop {
                let mut query = json!({"table":table,"start":start,"end":i64::MAX,"limit":8192,"order_by":["time","asc"]});
                if let Some(id) = stream {
                    query["filters"] = json!([["stream", "eq", id]])
                }
                let page = db.admin("/datasets/monitoring/query", &query)?;
                let rows = page["rows"].as_array().ok_or("Missing monitoring rows")?;
                if rows.len() < 8192 {
                    if !rows.is_empty() {
                        apply(table, rows)?
                    }
                    break;
                }
                // Keep equal timestamps together, even across a page boundary.
                start = rows.last().unwrap()[0]
                    .as_i64()
                    .ok_or("Invalid sample time")?;
                let split = rows.partition_point(|r| r[0].as_i64().unwrap_or_default() < start);
                if split == 0 {
                    return Err("Too many monitoring rows at one timestamp".into());
                }
                apply(table, &rows[..split])?;
            }
        }
    }
    Ok(())
}
pub(crate) fn export(dir: &Path, mut out: impl Write) -> Result<()> {
    if dir.is_symlink() {
        return Err("Invalid monitoring directory".into());
    }
    let m = read(&dir.join("manifest.json"))?;
    writeln!(out, "{m}").map_err(|e| e.to_string())?;
    visit(dir, None, |table, rows| {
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
    visit(&dir, None, |t, rows| {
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
    if view["version"] != 1 {
        return Err("Unsupported monitoring schema".into());
    }
    if let Ok(data) = read(&dir.join("live.json")) {
        view["data"] = data;
        return Ok(view);
    }
    let mut data = json!({});
    visit(&dir, streams, |table, rows| {
        if data[table].is_null() {
            data[table] = json!([])
        }
        data[table].as_array_mut().unwrap().extend_from_slice(rows);
        Ok(())
    })?;
    view["data"] = data;
    Ok(view)
}
#[cfg(test)]
mod tests {
    use super::*;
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

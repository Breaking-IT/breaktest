//! Optional acceleration for sealed, uninterrupted Prometheus gauge lines.
use super::{Result, atomic_json, visit_table};
use bt_local_db::Embedded;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

const INDEX: &str = "gauge-continuity-v1.json";
const MAX_STREAMS: usize = 16384;

#[derive(Default, Deserialize, Serialize)]
struct Span {
    first: i64,
    last: i64,
    gap: i64,
    count: i64,
}

#[derive(Default)]
pub(super) struct Tracker(BTreeMap<String, Span>);

impl Tracker {
    pub(super) fn observe(&mut self, rows: &[Value]) {
        for row in rows {
            let id = row[1].as_str().unwrap();
            let time = row[0].as_i64().unwrap();
            // Never start tracking a stream midway through its history.
            if !self.0.contains_key(id) {
                if self.0.len() >= MAX_STREAMS || id.len() > 128 {
                    continue;
                }
                self.0.insert(
                    id.to_owned(),
                    Span {
                        first: time,
                        ..Default::default()
                    },
                );
            }
            let span = self.0.get_mut(id).unwrap();
            if !row[2].is_number() || (span.count > 0 && time <= span.last) {
                span.gap = i64::MAX;
            } else if span.count > 0 {
                span.gap = span.gap.max(time - span.last);
            }
            span.last = time;
            span.count += 1;
        }
    }

    pub(super) fn publish(mut self, dir: &Path) -> Result<()> {
        self.0.retain(|_, s| s.gap != i64::MAX);
        if !self.0.is_empty() {
            atomic_json(&dir.join(INDEX), &self.0)?;
        }
        Ok(())
    }
}

pub(super) fn query(
    db: &Embedded,
    dir: &Path,
    dataset: &str,
    origin: i64,
    streams: &[String],
    width: i64,
) -> Result<Value> {
    // Use whole seconds so JS ceil(time / width) and integer DB boundaries agree.
    if !(5..=86400).contains(&width) || streams.is_empty() || streams.len() > 256 || origin < 0 {
        return Err("Not a gauge overview".into());
    }
    let ids: Vec<_> = streams
        .iter()
        .map(|s| s.strip_prefix("prometheus/"))
        .collect::<Option<_>>()
        .ok_or("Mixed selection")?;
    let path = dir.join(INDEX);
    if path.is_symlink()
        || !path.is_file()
        || path.metadata().map_err(|e| e.to_string())?.len() > 16 * 1024 * 1024
    {
        return Err("No sealed continuity index".into());
    }
    let spans: BTreeMap<String, Span> = serde_json::from_reader(std::io::BufReader::new(
        std::fs::File::open(path).map_err(|e| e.to_string())?,
    ))
    .map_err(|e| e.to_string())?;
    let mut expected = BTreeMap::new();
    let mut end = origin;
    let mut total = 0i64;
    for &id in &ids {
        let span = spans.get(id).ok_or("Missing continuity")?;
        if span.first < origin
            || span.last < span.first
            || span.count <= 0
            || span.last >= (1_i64 << 53)
            || expected.insert(id, span.count).is_some()
        {
            return Err("Invalid span".into());
        }
        end = end.max(span.last + 1);
        total = total.checked_add(span.count).ok_or("Invalid count")?;
    }
    let interval = width * 1000;
    let groups = ((end - origin) / interval + 1) * ids.len() as i64;
    if total < 1000 || groups > 100_000 || groups > total / 4 {
        return Err("Insufficient reduction".into());
    }
    let mut catalog = Vec::new();
    let mut matched = std::collections::BTreeSet::new();
    visit_table(db, dataset, "catalog", None, 0..i64::MAX, |rows| {
        for row in rows {
            let id = row[1].as_str().ok_or("Invalid stream")?;
            let d = &row[2];
            if d["table"] == "prometheus" && expected.contains_key(id) {
                let seconds = d["interval"].as_i64().ok_or("Missing interval")?;
                if !matched.insert(id.to_owned())
                    || d["fields"][0]["kind"] != "gauge"
                    || !(1..=3600).contains(&seconds)
                    || width < 5 * seconds
                    || spans[id].gap > 1600 * seconds
                {
                    return Err("Requires raw samples".into());
                }
            }
        }
        catalog.extend_from_slice(rows);
        Ok(())
    })?;
    if matched.len() != ids.len() {
        return Err("Incomplete catalog".into());
    }
    // Every successful collector emits an initial Connected event. Only an
    // outage can introduce a break, even if sample timestamps look regular.
    let mut events = Vec::new();
    visit_table(db, dataset, "events", None, 0..i64::MAX, |page| {
        if page.iter().any(|r| r[2]["available"] != true) {
            return Err("Collection outage".into());
        }
        events.extend_from_slice(page);
        Ok(())
    })?;

    // Studio uses [0,width], then (width,2*width]. The DB uses [start,end).
    // Limit simultaneous groups and split only at complete bucket edges.
    let buckets = 8192 / ids.len() as i64;
    let path = format!("/datasets/{dataset}/aggregate");
    let mut start = origin;
    let mut rows = Vec::new();
    while start < end {
        let (step, span) = if start == origin {
            (interval + 1, interval + 1)
        } else {
            (interval, interval * buckets)
        };
        let stop = (start + span).min(end);
        let query = json!({
            "table":"prometheus","start":start,"end":stop,"origin":start,"interval":step,
            "filters":[["stream","in",ids]],"group_by":["stream"],
            "aggregates":[["last","time"],["avg","value"],["min","value"],["max","value"],["count","*"]]
        });
        let mut answer = db.admin(&path, &query)?;
        let page = answer["rows"].as_array_mut().ok_or("Missing aggregates")?;
        for row in page.iter() {
            let id = row[1].as_str().ok_or("Missing stream")?;
            let remaining = expected.get_mut(id).ok_or("Unexpected stream")?;
            let count = row[6].as_i64().ok_or("Missing count")?;
            if count <= 0
                || count > *remaining
                || !row[2].is_i64()
                || !(3..6).all(|i| row[i].is_number())
            {
                return Err("Invalid aggregate".into());
            }
            *remaining -= count;
        }
        rows.append(page);
        start = stop;
    }
    if expected.values().any(|&count| count != 0) {
        return Err("Incomplete aggregates".into());
    }
    let mut data = json!({});
    data["catalog"] = Value::Array(catalog);
    if !events.is_empty() {
        data["events"] = Value::Array(events);
    }
    data["overview"] = Value::Array(rows);
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitoring::{Store, chart, export, import, selected};

    #[test]
    fn sealed_gauges_use_right_edges_and_rebuild_after_import() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let dir = root.join("bench");
        std::fs::create_dir(&dir).unwrap();
        let origin = 12345;
        let store = Store::create(&dir, origin).unwrap();
        let ids = ["prometheus/a".to_string()];
        let descriptor = json!({
            "table":"prometheus", "target":"app", "instance":"", "labels":{},
            "interval":1, "fields":[{"metric":"bytes","column":"value","kind":"gauge","unit":"B"}]
        });
        store
            .append("catalog", &[json!([origin, "a", descriptor])])
            .unwrap();
        store
            .append(
                "events",
                &[json!([origin,"app",{"available":true,"message":"Connected"}])],
            )
            .unwrap();
        let rows: Vec<_> = (0..1003)
            .map(|i| json!([origin + i * 1000, "a", i]))
            .collect();
        for part in rows.chunks(100) {
            store.append("prometheus", part).unwrap();
        }
        store.publish(&json!({"prometheus":[rows[0]]})).unwrap();
        let query = |id| chart(root, id, &ids, Some(5)).unwrap();
        assert_eq!(query("bench")["data"]["prometheus"], json!([rows[0]]));
        store.seal().unwrap();
        let view = query("bench");
        let buckets = view["data"]["overview"].as_array().unwrap();
        assert_eq!(buckets.len(), 201);
        assert_eq!(
            buckets[0],
            json!([origin, "a", origin + 5000, 2.5, 0.0, 5.0, 6])
        );
        assert_eq!(
            buckets[1],
            json!([origin + 5001, "a", origin + 10000, 8.0, 6.0, 10.0, 5])
        );
        assert_eq!(buckets[200][2], origin + 1002000);
        assert_eq!(buckets[200][6], 2);
        let raw = selected(root, "bench", Some(&ids)).unwrap();
        assert_eq!(raw["data"]["events"], view["data"]["events"]);
        assert_eq!(chart(root, "bench", &ids, Some(1)).unwrap(), raw);
        let monitoring = dir.join("monitoring");
        let mut bytes = Vec::new();
        export(&monitoring, &mut bytes).unwrap();
        std::fs::create_dir(root.join("copy")).unwrap();
        import(&root.join("copy"), bytes.as_slice()).unwrap();
        assert_eq!(query("copy"), view);
        std::fs::write(monitoring.join(INDEX), b"broken").unwrap();
        assert_eq!(query("bench"), raw);
        std::fs::remove_file(monitoring.join(INDEX)).unwrap();
        assert_eq!(query("bench"), raw);
    }

    #[test]
    fn track_each_stream_across_flushes_without_hiding_discontinuities() {
        let tmp = tempfile::tempdir().unwrap();
        let mut tracker = Tracker::default();
        for time in [1000, 2000, 3000] {
            tracker.observe(&[
                json!([time, "a", 12]),
                json!([time * 2, "gap", 1]),
                json!([1000, "duplicate", 1]),
                json!([4000 - time, "backwards", 1]),
                json!([time, "missing", if time == 2000 { None } else { Some(3) }]),
            ]);
        }
        tracker.publish(tmp.path()).unwrap();
        let spans = crate::read(&tmp.path().join(INDEX)).unwrap();
        assert_eq!(spans["a"]["gap"], 1000);
        assert_eq!(spans["gap"]["gap"], 2000);
        assert_eq!(spans.as_object().unwrap().len(), 2);
    }
}

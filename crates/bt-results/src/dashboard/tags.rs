//! Bounded, aggregate-only tag matrix shared by Studio and the offline viewer.
//! Do not add metadata or sample bodies to this projection.
use super::{Embedded, Result, Window, json};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

#[derive(Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagBreakdown {
    pub cardinality: BTreeMap<String, usize>,
    pub keys: Vec<String>,
    pub sets: Vec<Vec<Option<String>>>,
    /// Elapsed seconds at bucket start, set index, samples, errors, mean ms.
    pub buckets: Vec<(f64, usize, u64, u64, Option<f64>)>,
    pub interval_seconds: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

const BUILTIN: [&str; 7] = [
    "sampler",
    "transaction",
    "success",
    "status",
    "location",
    "source",
    "run_id",
];

pub(super) fn project(db: &Embedded, id: &str, window: &Window) -> Result<Option<TagBreakdown>> {
    let path = format!("/runs/{id}/query");
    let tags = db.admin(&path, &json!({"table":"tags"}))?;
    let Some(catalog) = tags["tags"].as_object() else {
        return Ok(None);
    };
    let mut result = TagBreakdown::default();
    for (key, values) in catalog {
        if !BUILTIN.contains(&key.as_str()) {
            result
                .cardinality
                .insert(key.clone(), values.as_array().map_or(0, Vec::len));
        }
    }
    if result.cardinality.is_empty() {
        return Ok(None);
    }
    // Prefer varying, low-cardinality keys. Excluded dimensions are pooled
    // in the DB rather than truncating a tag's values or discarding samples.
    let mut keys: Vec<_> = result
        .cardinality
        .iter()
        .filter(|(_, n)| **n <= 512)
        .collect();
    keys.sort_by_key(|(_, n)| (**n < 2, **n));
    result.keys = keys.into_iter().take(16).map(|(k, _)| k.clone()).collect();
    if result.keys.is_empty() {
        result.warning =
            Some("All tags exceed 512 values. Use metadata for unique identifiers.".into());
        return Ok(Some(result));
    }
    let series = tags["series"].as_i64().unwrap_or(1).max(1);
    let periods = (24_000 / series).clamp(1, 180);
    let width = window
        .width
        .max((window.end - window.origin - 1) / periods + 1);
    result.interval_seconds = width as f64 / 1e6;
    let data = db.admin(
        &path,
        &json!({"table":"requests_by_tag","group_by":result.keys,
        "start_us":window.origin,"end_us":window.end,"bucket_us":width}),
    )?;
    let mut ids = HashMap::new();
    for row in data["rows"].as_array().ok_or("missing tag buckets")? {
        let n = result.keys.len();
        let fields = row
            .as_array()
            .filter(|r| r.len() == n + 6)
            .ok_or("invalid tag row")?;
        let set: Vec<_> = fields[1..=n]
            .iter()
            .map(|value| value.as_str().map(str::to_owned))
            .collect();
        let index = *ids.entry(set.clone()).or_insert_with(|| {
            result.sets.push(set);
            result.sets.len() - 1
        });
        if result.buckets.len() >= 24_000 {
            return Err("tag projection budget".into());
        }
        result.buckets.push((
            (fields[0].as_i64().ok_or("missing bucket time")? - window.origin) as f64 / 1e6,
            index,
            fields[n + 1].as_u64().ok_or("missing count")?,
            fields[n + 2].as_u64().ok_or("missing error count")?,
            fields[n + 3].as_f64(),
        ));
    }
    if result.buckets.is_empty() {
        result.warning =
            Some("No retained request samples are available for this breakdown.".into());
    }
    Ok(Some(result))
}

//! The typed views of what the catalog stores and the statistics it reads.
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Map, Value};

/// One saved run as the catalog lists it: its `run.json`, without the threshold baseline.
///
/// The record is an open JSON object: what a run writes depends on how it ended, and records
/// from other BreakTest versions (or Enterprise bundles) may carry more. It is kept as stored, so
/// listing, exporting and importing never drop a field, and read through the accessors.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RunRecord(Map<String, Value>);

impl RunRecord {
    pub(crate) fn from_value(value: Value) -> RunRecord {
        match value {
            Value::Object(fields) => RunRecord(fields),
            _ => RunRecord::default(),
        }
    }

    fn text(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(Value::as_str)
    }

    /// The run's ID, also its folder in the results directory.
    pub fn id(&self) -> &str {
        self.text("id").unwrap_or_default()
    }

    /// The display name: `--run-name`, the test, or the ID of a bundle without metadata.
    pub fn name(&self) -> &str {
        self.text("name").unwrap_or_default()
    }

    /// The test that ran, when known.
    pub fn test(&self) -> Option<&str> {
        self.text("test").filter(|test| !test.is_empty())
    }

    /// The folder the test was in when it ran.
    pub fn folder(&self) -> Option<&str> {
        self.text("folder")
    }

    pub fn description(&self) -> &str {
        self.text("description").unwrap_or_default()
    }

    pub fn status(&self) -> RunStatus {
        RunStatus::of(self.text("status").unwrap_or_default())
    }

    /// When the run started, in milliseconds since 1970.
    pub fn started_ms(&self) -> Option<i64> {
        self.0.get("startedMs").and_then(Value::as_i64)
    }

    pub fn ended_ms(&self) -> Option<i64> {
        self.0.get("endedMs").and_then(Value::as_i64)
    }

    /// How long the run took, in seconds.
    pub fn seconds(&self) -> Option<f64> {
        self.0.get("seconds").and_then(Value::as_f64)
    }

    /// The most virtual users that were active at once.
    pub fn max_users(&self) -> Option<u64> {
        self.0.get("maxVus").and_then(Value::as_u64)
    }

    /// The run's totals, once it was finalized.
    pub fn totals(&self) -> Option<Totals> {
        serde_json::from_value(self.0.get("totals")?.clone()).ok()
    }

    /// Why the run failed or cannot be read.
    pub fn error(&self) -> Option<&str> {
        self.text("error")
    }

    /// Any other stored field, as stored.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key)
    }

    pub fn into_json(self) -> Value {
        Value::Object(self.0)
    }
}

/// Where a saved run is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunStatus {
    /// Still running or finalizing, or its process ended before it could finalize.
    Unfinalized,
    /// Its process ended before it sealed any data.
    Interrupted,
    Finished,
    /// Stopped by the user before its planned end.
    Stopped,
    /// A threshold failed, scripts failed, or its results could not all be written.
    Failed,
    /// Some data is missing from the sealed run.
    Incomplete,
    /// Its metadata cannot be read.
    Unreadable,
    /// A status this version does not know.
    Unknown,
}

impl RunStatus {
    fn of(text: &str) -> RunStatus {
        match text {
            "unfinalized" => RunStatus::Unfinalized,
            "interrupted" => RunStatus::Interrupted,
            "finished" => RunStatus::Finished,
            "stopped" => RunStatus::Stopped,
            "failed" => RunStatus::Failed,
            "incomplete" => RunStatus::Incomplete,
            "unreadable" => RunStatus::Unreadable,
            _ => RunStatus::Unknown,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            RunStatus::Unfinalized => "unfinalized",
            RunStatus::Interrupted => "interrupted",
            RunStatus::Finished => "finished",
            RunStatus::Stopped => "stopped",
            RunStatus::Failed => "failed",
            RunStatus::Incomplete => "incomplete",
            RunStatus::Unreadable => "unreadable",
            RunStatus::Unknown => "unknown",
        }
    }
}

impl std::fmt::Display for RunStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A finalized run's totals over all requests and over all transactions.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Totals {
    pub requests: Aggregate,
    pub transactions: Aggregate,
}

/// Counts and response times (milliseconds) over a set of samples.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Aggregate {
    pub count: u64,
    pub errors: u64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub avg: Option<f64>,
    pub p50: Option<f64>,
    pub p75: Option<f64>,
    pub p90: Option<f64>,
    pub p95: Option<f64>,
    pub p99: Option<f64>,
    /// The highest rate in a minute.
    pub max_rpm: Option<f64>,
}

/// A sealed run's final statistics, per request and per transaction.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Statistics {
    pub requests: Vec<SeriesStatistics>,
    pub transactions: Vec<SeriesStatistics>,
}

/// The final statistics of one request (under its transaction) or one transaction. Times are
/// in milliseconds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesStatistics {
    pub name: String,
    /// The transaction a request ran in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub count: u64,
    pub errors: u64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub avg: Option<f64>,
    pub p50: Option<f64>,
    pub p75: Option<f64>,
    pub p90: Option<f64>,
    pub p95: Option<f64>,
    pub p99: Option<f64>,
    /// The highest rate in a minute, for a transaction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_rpm: Option<f64>,
}

/// A series of samples: its kind (`request`, `transaction` or `custom`), name and, for a
/// request or custom sample, the transaction it ran in.
pub type Series = bt_sink::ScatterSeries;

/// One stored sample of a series. On the wire it is `[atMs, durationUs, ok]`, as the live
/// `scatter` events of a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScatterPoint {
    /// When the sample ended, in milliseconds since 1970.
    pub at_ms: i64,
    /// Its response time in microseconds.
    pub duration_us: i64,
    pub ok: bool,
}

impl Serialize for ScatterPoint {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        (self.at_ms, self.duration_us, self.ok).serialize(serializer)
    }
}

/// The stored samples of a series in a period, by completion time: all of them, or, when
/// there are more than the chart takes, a subset spread over the whole period that keeps its
/// errors and the slowest samples of each part of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scatter {
    pub points: Vec<ScatterPoint>,
    /// The samples of the series in the period, `points` included.
    pub total: u64,
}

impl Scatter {
    /// The compact form Studio reads (`decodeRawSamples` in its `raw-samples.ts`), in little
    /// endian: a header of the point count (u32), 4 zero bytes, the earliest completion time
    /// in milliseconds since 1970 (f64) and `total` (f64); then the completion times as
    /// milliseconds after the earliest (u32 each), the response times in whole milliseconds,
    /// as stored (u32 each), and the outcomes (one byte each, 1 for success).
    pub fn to_bytes(&self) -> Vec<u8> {
        let base = self.points.iter().map(|p| p.at_ms).min().unwrap_or(0);
        let mut out = Vec::with_capacity(24 + 9 * self.points.len());
        out.extend_from_slice(&(self.points.len() as u32).to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&(base as f64).to_le_bytes());
        out.extend_from_slice(&(self.total as f64).to_le_bytes());
        let clamp = |v: i64| v.clamp(0, u32::MAX.into()) as u32;
        for p in &self.points {
            out.extend_from_slice(&clamp(p.at_ms - base).to_le_bytes());
        }
        for p in &self.points {
            out.extend_from_slice(&clamp(p.duration_us / 1000).to_le_bytes());
        }
        out.extend(self.points.iter().map(|p| u8::from(p.ok)));
        out
    }
}

/// A run's dashboard: its reporting intervals, summary, final statistics and latest errors, in
/// the compact form Studio's results view reads (`StoredDashboard` in its `backend.ts`): each
/// interval row is `[series, count, errors, avgMs, minMs, maxMs]`, `series` indexing `series`.
///
/// It is cached beside the run and handed on as the JSON text it is, so it is never parsed on
/// its way to Studio; [`Dashboard::expanded`] gives rows with named fields.
#[derive(Debug)]
pub struct Dashboard(pub(crate) Box<serde_json::value::RawValue>);

impl Dashboard {
    pub fn json(&self) -> &str {
        self.0.get()
    }

    pub fn into_json(self) -> Box<serde_json::value::RawValue> {
        self.0
    }

    /// The dashboard with every interval row as an object
    /// (`{kind, name, parent, count, errors, avgMs, minMs, maxMs}`) and without `series`.
    pub fn expanded(&self) -> Result<Value, crate::Error> {
        let mut value: Value =
            serde_json::from_str(self.json()).map_err(|e| crate::Error::from(e.to_string()))?;
        let series = value
            .as_object_mut()
            .and_then(|fields| fields.remove("series"))
            .unwrap_or_default();
        let series = series.as_array().cloned().unwrap_or_default();
        for tick in value["ticks"].as_array_mut().into_iter().flatten() {
            for row in tick["rows"].as_array_mut().into_iter().flatten() {
                let label = row[0].as_u64().and_then(|i| series.get(i as usize));
                let label = label.cloned().unwrap_or_default();
                *row = serde_json::json!({"kind":label[0],"name":label[1],"parent":label[2],
                    "count":row[1],"errors":row[2],"avgMs":row[3],"minMs":row[4],"maxMs":row[5]});
            }
        }
        Ok(value)
    }
}

impl Serialize for Dashboard {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

/// Statistics of the samples in a time window of a run, one row per series:
/// `{kind, name, parent, count, errors, avgMs, maxMs, perSecond, reasons}` plus `p50Ms`, `p95Ms`
/// and `p99Ms` from the raw samples, or `minMs` from the per-second aggregates of a run whose
/// raw samples were cleared. This is the row shape of Studio's results table.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct WindowStatistics(pub Vec<Value>);

/// A chart's intervals for a zoomed time window: `{start, width, ticks, observed}`, seconds from
/// the run start, `observed` holding the sample times of a deep zoom. Studio's chart reads it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct ChartWindow(pub Value);

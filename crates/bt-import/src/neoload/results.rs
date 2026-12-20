//! NeoLoad 9.0.1 and 2026.2 local run files. All numeric fields are big endian.
//! Use the snapshot inside each run since object IDs change between executions.
use super::{Files, N, Outer};
use bt_writer_db::{Config, Message, RequestRow, Writer};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read},
    path::Path,
    time::{Duration, UNIX_EPOCH},
};

type Result<T> = std::result::Result<T, String>;

/// Validate each run with the import decoder without writing to the destination.
#[derive(serde::Serialize)]
pub struct Preview {
    pub available: usize,
    pub skipped: usize,
}

pub fn preview(source: &Path) -> Result<Preview> {
    preview_with_progress(source, |_, _| {})
}

pub fn preview_with_progress(source: &Path, progress: impl FnMut(usize, usize)) -> Result<Preview> {
    let (available, skipped) = visit(source, progress, |_| Ok(()))?;
    Ok(Preview {
        available,
        skipped: skipped.len(),
    })
}

fn visit(
    source: &Path,
    mut progress: impl FnMut(usize, usize),
    mut accept: impl FnMut(Run) -> Result<()>,
) -> Result<(usize, Vec<String>)> {
    let files = Files::open(source, None).map_err(|e| e.to_string())?;
    let prefix = format!("{}results/", files.root);
    let mut runs = BTreeSet::new();
    match &files.outer {
        Outer::Folder { root, .. } => {
            let dir = root.join(&prefix);
            if dir.try_exists().map_err(|e| e.to_string())? {
                for item in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
                    let entry = item.map_err(|e| e.to_string())?;
                    if entry.file_type().is_ok_and(|t| t.is_dir()) {
                        runs.insert(entry.file_name().to_string_lossy().into_owned());
                    }
                }
            }
        }
        Outer::Zip { names, .. } => {
            for path in names {
                if let Some((dir, _)) = path.strip_prefix(&prefix).and_then(|s| s.split_once('/')) {
                    runs.insert(dir.to_owned());
                }
            }
        }
    }
    let mut skipped = Vec::new();
    let mut count = 0;
    runs.retain(|n| n.starts_with("result_"));
    let total = runs.len();
    progress(0, total);
    for (i, dir) in runs.into_iter().enumerate() {
        let read = |file: &str| -> Result<Vec<u8>> {
            let name = format!("{prefix}{dir}/{file}");
            const LIMIT: u64 = 256 << 20;
            let mut bytes = Vec::new();
            let mut load = |r: &mut dyn Read| -> Result<()> {
                r.take(LIMIT + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|e| e.to_string())?;
                if bytes.len() as u64 > LIMIT {
                    return Err(format!("{file} exceeds 256 MiB"));
                }
                Ok(())
            };
            match &files.outer {
                Outer::Folder { root, .. } => load(
                    &mut std::fs::File::open(root.join(name))
                        .map_err(|e| format!("{file}: {e}"))?,
                )?,
                Outer::Zip { zip, .. } => load(
                    &mut zip
                        .borrow_mut()
                        .by_name(&name)
                        .map_err(|e| format!("{file}: {e}"))?,
                )?,
            }
            Ok(bytes)
        };
        match decode(read).and_then(&mut accept) {
            Ok(()) => count += 1,
            Err(e) => skipped.push(format!("{dir}: {e}")),
        }
        progress(i + 1, total);
    }
    Ok((count, skipped))
}

/// Return a report even if one of the source runs could not be decoded.
pub fn import(source: &Path, manifest: &Path) -> Result<String> {
    import_with_progress(source, manifest, |_, _| {})
}

pub fn import_with_progress(
    source: &Path,
    manifest: &Path,
    progress: impl FnMut(usize, usize),
) -> Result<String> {
    let mut warnings = Vec::new();
    let (count, skipped) = visit(source, progress, |run| {
        let notes = run
            .warnings
            .iter()
            .map(|note| format!("{} · {note}", run.name))
            .collect::<Vec<_>>();
        run.save(manifest)?;
        warnings.extend(notes);
        Ok(())
    })?;
    let noun = if count == 1 { "run" } else { "runs" };
    let mut report = format!(
        "Imported {count} NeoLoad {noun}. Request timings and percentiles reconstructed from interval statistics are approximate."
    );
    if !skipped.is_empty() {
        report.push_str(&format!(
            " Skipped {}. {}",
            skipped.len(),
            skipped.join(" · ")
        ))
    } else if count == 0 {
        return Ok("No NeoLoad result folders found.".into());
    }
    if !warnings.is_empty() {
        report.push(' ');
        report.push_str(&warnings.join(" · "));
    }
    Ok(report)
}

struct Data<'a>(&'a [u8]);
impl<'a> Data<'a> {
    fn open(bytes: &'a [u8]) -> Result<Self> {
        let mut data = Self(bytes);
        let version = data.string()?;
        if version != "9.0.1" && !version.starts_with("2026.2.") {
            return Err(format!("unsupported NeoLoad version {version}"));
        }
        Ok(data)
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (head, rest) = self
            .0
            .split_at_checked(n)
            .ok_or("truncated NeoLoad record")?;
        self.0 = rest;
        Ok(head)
    }
    fn short(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn number(&mut self) -> Result<f64> {
        Ok(match self.take(1)?[0] {
            0 => self.take(1)?[0] as i8 as f64,
            1 => f64::from_bits(self.long()?),
            2 => self.int()? as i32 as f64,
            3 => self.long()? as i64 as f64,
            4 => f32::from_bits(self.int()?) as f64,
            5 => self.short()? as i16 as f64,
            _ => return Err("unknown numeric encoding".into()),
        })
    }
    fn int(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn long(&mut self) -> Result<u64> {
        Ok(u64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn string(&mut self) -> Result<String> {
        let n = self.int()?;
        if n == u32::MAX {
            return Ok(String::new());
        }
        if n > 4_000_000 {
            return Err("invalid NeoLoad string length".into());
        }
        Ok(char::decode_utf16(
            self.take(n as usize * 2)?
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| u16::from_be_bytes(*p)),
        )
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect())
    }
}

#[derive(Default)]
struct Run {
    start: u64,
    duration: u64,
    rate_duration: u64,
    name: String,
    test: String,
    requests: BTreeMap<u32, String>,
    containers: BTreeMap<u32, String>,
    parents: BTreeMap<u32, String>,
    users: Vec<(u64, i32)>,
    samples: Vec<Sample>,
    errors: Vec<Failure>,
    original: BTreeMap<String, Vec<u8>>,
    metrics: Vec<Metric>,
    warnings: Vec<String>,
    custom: BTreeSet<u32>,
}
struct Sample {
    at: u64,
    id: u32,
    ok: bool,
    stats: Stats,
    detail: Option<usize>,
}
struct Metric {
    monitor: bool,
    at: u64,
    name: String,
    value: Option<f64>,
    error: Option<Failure>,
}
#[derive(Default)]
struct Failure {
    request: String,
    response: String,
    response_headers: String,
    assertions: String,
    latency: u32,
    code: String,
    line: String,
    headers: String,
    message: String,
    container: u32,
}
#[derive(Clone, Copy)]
struct Stats {
    count: u32,
    total: u64,
    min: u64,
    max: u64,
    bytes: u64,
}
impl Stats {
    fn single(ms: u32, bytes: u32) -> Self {
        Self {
            count: 1,
            total: ms.into(),
            min: ms.into(),
            max: ms.into(),
            bytes: bytes.into(),
        }
    }
    // Keep the two extrema, then spread the remaining total over integral milliseconds.
    fn elapsed(&self, i: u32) -> u64 {
        if i == 0 {
            return self.min;
        }
        if i == 1 {
            return self.max;
        }
        let rest = self.total - self.min - self.max;
        let n = u64::from(self.count - 2);
        rest / n + u64::from(u64::from(i - 2) < rest % n)
    }
}
fn stats(data: &mut Data, needed: bool) -> Result<Option<Stats>> {
    let count = data.int()?;
    let result = if count == 0 {
        None
    } else if !needed {
        // Pages and containers with raw observations need no interval data.
        data.take(9 * 8)?;
        None
    } else {
        // TTFB may be negative even when the elapsed duration is valid.
        let record = data.take(9 * 8)?;
        let mut fields = [0u64; 4];
        for (v, index) in fields.iter_mut().zip([0, 1, 2, 8]) {
            let value = f64::from_be_bytes(record[index * 8..][..8].try_into().unwrap());
            if !value.is_finite() || !(0.0..=1e16).contains(&value) {
                return Err("invalid timing statistics".into());
            }
            *v = value.round() as u64;
        }
        let [total, min, max, bytes] = fields;
        if max > i32::MAX as u64
            || min > max
            || total < min * u64::from(count - 1) + max
            || total > max * u64::from(count - 1) + min
        {
            return Err("inconsistent interval timings".into());
        }
        Some(Stats {
            count,
            total,
            min,
            max,
            bytes,
        })
    };
    if data.take(1)? != [0] {
        return Err("unsupported extended statistics".into());
    }
    Ok(result)
}

fn monitor_key(uid: &str) -> Option<String> {
    let (host, counter) = uid.split_once("$NeoLoad$")?;
    let (metric, label) = if host == "NeoLoad" {
        (
            match counter {
                "UserLoad" => return Some("users".into()),
                "cpu" => "cpu",
                "memory" => "jvm",
                "memoryos" => "os",
                _ => return None,
            },
            "Controller".to_string(),
        )
    } else {
        let (counter, instance) = counter.split_once('.')?;
        (
            match counter {
                "lgcpu" => "cpu",
                "lgmemory" => "jvm",
                "lgosmemory" => "os",
                _ => return None,
            },
            format!("Load generator {instance}"),
        )
    };
    Some(format!("neoload-monitor/{metric}/{label}"))
}

fn read_monitors(run: &mut Run, monitors: &BTreeMap<u32, String>, bytes: &[u8]) -> Result<()> {
    let mut d = Data::open(bytes)?;
    while !d.0.is_empty() {
        let id = d.int()?;
        let at = u64::from(d.int()?);
        let value = d.number()?;
        let Some(key) = monitors.get(&id) else {
            continue;
        };
        if !value.is_finite() || value < 0.0 {
            continue;
        }
        if key == "users" {
            run.users.push((at, value as i32));
        } else {
            run.metrics.push(Metric {
                at,
                name: key.clone(),
                value: Some(value),
                error: None,
                monitor: true,
            });
        }
    }
    Ok(())
}

fn decode(read: impl Fn(&str) -> Result<Vec<u8>>) -> Result<Run> {
    let summary = read("summary.db")?;
    let mut data = Data::open(&summary)?;
    data.string()?; // run UUID
    data.take(28)?; // summary rates and timing statistics
    let start = data.long()?;
    data.long()?; // secondary start time
    data.string()?; // optional run description
    let end = data.long()?;
    let finished = data.long()?;
    if !(946684800000..4102444800000).contains(&start) || end < start || end - start > 31 * 86400000
    {
        return Err("invalid run dates".into());
    }
    // Slow requests can finish after the period NeoLoad uses for Elt/s.
    let rate_duration = if (end..=start + 31 * 86400000).contains(&finished) {
        finished - start
    } else {
        end - start
    };
    let mut run = Run {
        start,
        rate_duration,
        duration: rate_duration,
        name: data.string()?,
        ..Default::default()
    };
    data.string()?; // project name
    run.test = data.string()?;
    let mut zip =
        zip::ZipArchive::new(Cursor::new(read("project.zip")?)).map_err(|e| e.to_string())?;
    let mut xml = |file: &str| -> Result<N> {
        let mut text = String::new();
        zip.by_name(file)
            .map_err(|e| e.to_string())?
            .take(64 << 20)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        N::parse(&text, file).map_err(|e| e.to_string())
    };
    let repo = xml("repository.xml")?;
    let names: BTreeMap<_, _> = repo
        .children
        .iter()
        .map(|n| (n.a("uid", ""), n.a("name", n.a("path", ""))))
        .collect();
    let project = xml("project.xml")?;
    // A request commonly sits inside an HTTP page inside a named container.
    // Shared actions can have several parents. Leave those unassigned.
    let mut parents = BTreeMap::new();
    for node in &repo.children {
        let parent = node.a("uid", "");
        for child in &node.children {
            let uid = match child.tag.as_str() {
                "weighted-embedded-action" => child.a("uid", ""),
                "embedded-action" => child.text.trim(),
                _ => continue,
            };
            parents.entry(uid).and_modify(|p| *p = "").or_insert(parent);
        }
    }
    let mut monitors = BTreeMap::new();
    let paths: BTreeMap<_, _> = repo
        .all("http-action")
        .filter_map(|n| {
            n.attrs
                .get("path")
                .map(|path| (n.a("uid", ""), super::build::label(path)))
        })
        .collect();
    let custom_actions: BTreeSet<_> = repo.all("custom-action").map(|n| n.a("uid", "")).collect();
    let mut labels = BTreeMap::new();
    let mut actions = Vec::new();
    let mut transactions = BTreeMap::new();
    for n in project
        .child("objectids-table")
        .ok_or("missing object IDs")?
        .all("objectids-entry")
    {
        let id = n
            .a("objectid", "")
            .parse()
            .map_err(|_| "invalid object ID")?;
        let uid = n.a("value", "");
        let name = names
            .get(uid)
            .copied()
            .filter(|s| !s.is_empty())
            .unwrap_or(uid);
        labels.insert(id, name);
        match n.a("type", "") {
            "ACTION" => {
                if custom_actions.contains(uid) {
                    run.custom.insert(id);
                }
                actions.push((id, uid));
                let label = paths.get(uid).filter(|_| {
                    name.starts_with("http_request_") || name.is_empty() || name == uid
                });
                run.requests
                    .insert(id, label.cloned().unwrap_or_else(|| name.to_owned()));
            }
            "BASIC_LOGICAL_CONTAINER" if !uid.starts_with("$parent=") => {
                transactions.insert(uid, name);
                run.containers.insert(id, name.to_owned());
            }
            "MONITOR" => {
                if let Some(key) = monitor_key(uid) {
                    monitors.insert(id, key);
                }
            }
            _ => {}
        }
    }
    for (id, mut uid) in actions {
        for _ in 0..256 {
            let Some(&parent) = parents.get(uid).filter(|p| !p.is_empty()) else {
                break;
            };
            if let Some(&name) = transactions.get(parent) {
                run.parents.insert(id, name.to_owned());
                break;
            }
            uid = parent;
        }
    }
    for shard in monitors.keys().map(|id| id % 10).collect::<BTreeSet<_>>() {
        let file = format!("monitors_db/monitors_db{shard}.db");
        let result = read(&file).and_then(|b| read_monitors(&mut run, &monitors, &b));
        if let Err(e) = result {
            run.warnings
                .push(format!("{file} could not be fully read ({e})."));
        }
    }
    let period = project
        .child("aggregation-period")
        .and_then(|n| n.a("value", "").parse::<u64>().ok())
        .filter(|n| *n > 0)
        .ok_or("missing interval length")?;
    read_samples(&mut run, &read)?;
    match read("errors.db") {
        Ok(errors) => {
            let saved = (run.samples.len(), run.errors.len());
            if let Err(e) = read_errors(&mut run, &errors, period) {
                // Keep the interval counts intact if we cannot reconcile the details.
                run.samples.truncate(saved.0);
                run.errors.truncate(saved.1);
                run.warnings.push(format!("Kept the original errors.db and interval counts. Could not decode details ({e})."));
            }
            if !Data::open(&errors).is_ok_and(|d| d.0.is_empty()) {
                run.original.insert("errors.db".into(), errors);
            }
        }
        Err(e) => run
            .warnings
            .push(format!("Request failure counts only ({e}).")),
    }
    for shard in 0..10 {
        let file = format!("thirdpartydata_db{shard}.db");
        let Ok(bytes) = read(&format!("thirdpartydata_db/{file}")) else {
            continue;
        };
        if Data::open(&bytes).is_ok_and(|d| d.0.is_empty()) {
            continue;
        }
        match metrics(&bytes, &labels, start) {
            Ok((mut series, skipped)) => {
                run.metrics.append(&mut series);
                if skipped > 0 {
                    let noun = if skipped == 1 { "record" } else { "records" };
                    run.warnings.push(format!(
                        "Skipped {skipped} metric {noun} in {file} with timestamps outside the supported range. Check the generator clocks."
                    ));
                }
            }
            Err(e) => run
                .warnings
                .push(format!("{file} saved without decoding ({e})")),
        }
        run.original.insert(file, bytes);
    }
    run.metrics.sort_by_key(|m| m.at);
    run.duration = run.duration.max(run.metrics.last().map_or(0, |m| m.at));
    run.samples.sort_by_key(|s| s.at);
    run.users.sort_unstable_by_key(|v| v.0);
    run.duration = run
        .duration
        .max(run.samples.last().map_or(0, |s| s.at))
        .max(run.users.last().map_or(0, |s| s.0));
    if run.duration > 31 * 86400000
        || run
            .samples
            .iter()
            .map(|s| u64::from(s.stats.count))
            .sum::<u64>()
            > 100_000_000
    {
        return Err("run exceeds import limits".into());
    }
    if run.samples.is_empty() && run.users.is_empty() && run.metrics.is_empty() {
        return Err("no supported samples".into());
    }
    Ok(run)
}

fn read_samples(run: &mut Run, read: impl Fn(&str) -> Result<Vec<u8>>) -> Result<()> {
    // Raw records contain separate VU and generator IDs before the millisecond offset.
    // The final two shorts are an error reference and a trace variable count.
    let mut raw = BTreeSet::new();
    let mut invalid = 0;
    let mut overlong = 0;
    let mut codes = BTreeMap::new();
    if let Ok(bytes) = read("errordictionary.db") {
        let mut d = Data::open(&bytes)?;
        for _ in 0..d.int()? {
            codes.insert(d.short()?, d.string()?);
        }
        if !codes.is_empty() {
            run.original.insert("errordictionary.db".into(), bytes);
        }
    }
    for shard in 0..10 {
        let b = read(&format!("rawresults_db/rawresults_db{shard}.db"))?;
        let mut d = Data::open(&b)?;
        while !d.0.is_empty() {
            let id = d.int()?;
            let vu = d.int()?;
            let generator = d.int()?;
            let at = u64::from(d.int()?);
            let latency = d.int()?;
            let ms = d.int()?;
            let bytes = d.int()?;
            let error = d.short()?;
            let mut trace = Vec::new();
            for _ in 0..d.short()? {
                trace.push(d.string()?);
            }
            if run.containers.contains_key(&id) {
                // NeoLoad 9 can store negative signed offsets or durations after
                // a clock jump. Never turn those into 49-day timestamps.
                if at > i32::MAX as u64 || ms > i32::MAX as u32 {
                    invalid += 1;
                    continue;
                }
                raw.insert(id);
                if run.rate_duration > 0 && u64::from(ms) > run.rate_duration {
                    overlong += 1;
                }
                let detail = if error == 0 {
                    None
                } else {
                    let reason = codes
                        .get(&error)
                        .filter(|s| s.as_str() != "RAW_DATA_ERROR_CODE")
                        .map_or("Container failed", String::as_str);
                    let mut message = format!(
                        "{reason} (VU {vu}, generator {generator}, error reference {error})"
                    );
                    for value in trace {
                        message.push('\n');
                        message.push_str(&value);
                    }
                    run.errors.push(Failure {
                        message,
                        latency,
                        ..Default::default()
                    });
                    Some(run.errors.len() - 1)
                };
                run.samples.push(Sample {
                    at,
                    id,
                    ok: error == 0,
                    stats: Stats::single(ms, bytes),
                    detail,
                });
            }
        }
    }
    // Each interval starts with the object and time offset, a type marker,
    // a map of error codes to counts, then failed and successful statistics.
    for shard in 0..10 {
        let b = read(&format!("results_db/results_db{shard}.db"))?;
        let mut d = Data::open(&b)?;
        while !d.0.is_empty() {
            let id = d.int()?;
            let at = d.int()? as u64;
            // Both flag values use the same record layout in 9.0.1.
            if d.take(1)?[0] > 1 {
                return Err("unsupported interval format".into());
            }
            for _ in 0..d.int()? {
                let n = u16::from_be_bytes(d.take(2)?.try_into().unwrap());
                d.take(n as usize + 4)?;
            }
            let needed = run.requests.contains_key(&id)
                || run.containers.contains_key(&id) && !raw.contains(&id);
            for ok in [false, true] {
                if let Some(stats) = stats(&mut d, needed)? {
                    if run.rate_duration > 0 && stats.max > run.rate_duration {
                        overlong += 1;
                    }
                    run.samples.push(Sample {
                        at,
                        id,
                        ok,
                        stats,
                        detail: None,
                    });
                }
            }
        }
    }
    if invalid > 0 {
        run.warnings.push(format!(
            "Skipped {invalid} transaction records with negative times."
        ));
    }
    if overlong > 0 {
        run.warnings.push(format!("{overlong} source records contain durations longer than the test. Check the generator clocks."));
    }
    Ok(())
}

fn read_errors(run: &mut Run, bytes: &[u8], period: u64) -> Result<()> {
    // The diagnostic file can be capped. Use exact stored failures first and
    // retain interval counts for any missing failures without double counting.
    let mut d = Data::open(bytes)?;
    let mut details: BTreeMap<_, (u32, u64)> = run
        .samples
        .iter()
        .filter(|s| !s.ok && run.requests.contains_key(&s.id))
        .map(|s| ((s.id, s.at / period), (0, 0)))
        .collect();
    let mut unmatched = 0;
    let mut transaction_details = BTreeMap::new();
    while !d.0.is_empty() {
        let id = d.int()?;
        d.int()?;
        let at = d.int()?;
        let vu = d.int()?;
        d.take(8)?; // iteration
        let failed = d.take(1)?[0] != 0;
        let code = d.string()?;
        let line = d.string()?;
        let request = d.string()?;
        let headers = d.string()?;
        let status = d.string()?;
        let response = d.string()?;
        let response_headers = format!("{}\r\n{}", status, d.string()?);
        d.int()?; // preceding object ID and its stored exchange
        for _ in 0..7 {
            d.string()?;
        }
        let generator = d.int()?;
        let population = d.string()?;
        let user = d.string()?;
        d.string()?; // page UID
        let container = d.int()?;
        let ms = d.int()?;
        let latency = d.int()?;
        let bytes = d.int()?;
        let mut checks = Vec::new();
        for _ in 0..d.take(1)?[0] {
            let mut reason = d.string()?.trim_start_matches('\u{a0}').to_owned();
            let n = d.number()?;
            if !(0.0..=65535.).contains(&n) {
                return Err("invalid assertion argument count".into());
            }
            for _ in 0..n as usize {
                reason.push(' ');
                reason.push_str(&d.string()?);
            }
            checks.push(reason);
        }
        let assertions = checks.join("\n");
        let size = d.int()?;
        d.take(size as usize)?; // preserve screenshot bytes in the original file
        if !failed {
            continue;
        }
        let mut message = code.clone();
        if !status.is_empty() {
            message.push(' ');
            message.push_str(&status);
        } else if !response.is_empty() {
            message.push(' ');
            message.extend(response.chars().take(2048));
        }
        if !assertions.is_empty() {
            message.push('\n');
            message.push_str(&assertions);
        }
        message.push_str(&format!(
            "\n{population} / {user} · VU {vu}, generator {generator}"
        ));
        if run.containers.contains_key(&id) {
            transaction_details.insert((id, u64::from(at)), message);
        } else if run.requests.contains_key(&id) {
            // Some 9.0.1 diagnostics have clock offsets outside any failed
            // interval. Keep the original file and attach only verified matches.
            let Some(stored) = details.get_mut(&(id, u64::from(at) / period)) else {
                unmatched += 1;
                continue;
            };
            stored.0 += 1;
            stored.1 += u64::from(ms);
            run.samples.push(Sample {
                at: at.into(),
                id,
                ok: false,
                stats: Stats::single(ms, bytes),
                detail: Some(run.errors.len()),
            });
            run.errors.push(Failure {
                request,
                response,
                response_headers,
                assertions,
                latency,
                code,
                line,
                headers,
                message,
                container,
            });
        }
    }

    let mut updates = Vec::new();
    for (index, s) in run.samples.iter().enumerate() {
        if s.ok || s.detail.is_some() || !run.requests.contains_key(&s.id) {
            continue;
        }
        let Some((count, sum)) = details
            .remove(&(s.id, s.at / period))
            .filter(|(count, _)| *count > 0)
        else {
            continue;
        };
        let mut stats = s.stats;
        stats.count = stats
            .count
            .checked_sub(count)
            .ok_or("more diagnostics than failed requests")?;
        if stats.count > 0 {
            // Only a prefix of the errors was retained. The remaining extrema are unknown.
            stats.total = stats
                .total
                .checked_sub(sum)
                .ok_or("inconsistent error durations")?;
            let n = u64::from(stats.count);
            stats.min = stats.total / n;
            stats.max = stats.total.div_ceil(n);
        }
        updates.push((index, stats));
    }
    if unmatched > 0 {
        run.warnings.push(format!(
            "Kept {unmatched} unmatched request diagnostics in the original errors.db file."
        ));
    }
    for (index, stats) in updates {
        run.samples[index].stats = stats;
    }
    for sample in &run.samples {
        if let Some(i) = sample.detail
            && let Some(message) = transaction_details.remove(&(sample.id, sample.at))
        {
            run.errors[i].message.push('\n');
            run.errors[i].message.push_str(&message);
        }
    }
    run.samples.retain(|s| s.stats.count > 0);
    Ok(())
}

impl Run {
    fn save(self, manifest: &Path) -> Result<()> {
        let root = bt_results::directory(manifest);
        let mut config = Config {
            url: String::new(),
            local: None,
            run_id: String::new(),
            token: String::new(),
            location: "NeoLoad".into(),
            node_name: "NeoLoad".into(),
            error_details: true,
            response_bodies: true,
            queue_bytes: 64 << 20,
        };
        let description = "Imported from NeoLoad. Individual request timings and percentiles are estimated from interval statistics. VU starts and finishes are inferred from active counts.";
        let run = bt_results::Run::historical(
            root,
            &self.test,
            &self.name,
            description,
            &mut config,
            self.start as i64,
        )?;
        for (file, bytes) in &self.original {
            std::fs::write(run.directory().join(format!("neoload-{file}")), bytes)
                .map_err(|e| e.to_string())?;
        }
        let delivered = self.write(config);
        run.finish(
            &Ok(bt_results::Outcome {
                fields: vec![
                    ("includeFailedTimings", json!(true)),
                    (
                        "neoLoadRateSeconds",
                        json!(self.rate_duration as f64 / 1000.),
                    ),
                    ("neoLoadMetrics", json!(!self.metrics.is_empty())),
                    (
                        "customSeries",
                        json!(
                            self.custom
                                .iter()
                                .map(|id| (&self.requests[id], self.parents.get(id)))
                                .collect::<Vec<_>>()
                        ),
                    ),
                    ("endedMs", json!(self.start + self.duration)),
                    ("seconds", json!(self.duration as f64 / 1000.)),
                    (
                        "maxVus",
                        json!(self.users.iter().map(|u| u.1).max().unwrap_or(0)),
                    ),
                ],
                delivered,
                failed: false,
                thresholds_failed: false,
            }),
            false,
        )
        .map_err(|e| e.to_string())
    }
    fn write(&self, config: Config) -> Result<()> {
        let time = |ms| UNIX_EPOCH + Duration::from_millis(self.start + ms);
        let writer = Writer::historical(config.clone(), time(self.duration + 1))?;
        let sender = writer.sender();
        let mut rows = writer.worker_rows(&config, Default::default());
        let mut previous = 0;
        let mut started = 0i32;
        for &(at, active) in &self.users {
            started = started.saturating_add((active - previous).max(0));
            previous = active;
            sender.send(Message::Users {
                at: time(at),
                active,
                started,
                finished: started - active,
            })?;
        }
        let mut pending = 0;
        for m in &self.metrics {
            let at = time(m.at);
            if let Some(value) = m.value {
                sender.send(Message::Resource {
                    at,
                    name: if m.monitor {
                        m.name.clone()
                    } else {
                        format!("neoload/{}", m.name)
                    }
                    .into(),
                    value,
                    unit: if m.monitor { "%" } else { "" },
                })?;
            }
            if let Some(f) = &m.error {
                pending += 1;
                rows.diagnostic(
                    &RequestRow {
                        end: at,
                        name: &m.name,
                        transaction: None,
                        ok: false,
                        sent: 0,
                        received: 0,
                        code: "NeoLoad metric",
                        connect: None,
                        latency: Duration::ZERO,
                        elapsed: Duration::ZERO,
                    },
                    &bt_sink::ErrorDetail {
                        url: &f.line,
                        assertions: "",
                        message: &f.message,
                        request_headers: "",
                        response_headers: "",
                        request_body: None,
                        response_body: None,
                        protocol: "",
                        screenshot: None,
                    },
                );
            }
            if pending == 4096 {
                sender.send(Message::Rows {
                    worker: 0,
                    chunk: rows.take_pending(),
                    last: false,
                })?;
                pending = 0;
            }
        }
        for s in &self.samples {
            let end = time(s.at);
            let failure = s.detail.map(|i| &self.errors[i]);
            let request_headers = failure
                .map(|f| format!("{}\r\n{}", f.line, f.headers))
                .unwrap_or_default();
            let detail = failure.map(|f| bt_sink::ErrorDetail {
                url: f.line.split_whitespace().nth(1).unwrap_or(""),
                assertions: &f.assertions,
                message: &f.message,
                request_headers: &request_headers,
                response_headers: &f.response_headers,
                response_body: Some(&f.response)
                    .filter(|s| !s.is_empty())
                    .map(String::as_str),
                request_body: Some(&f.request),
                protocol: "HTTP",
                screenshot: None,
            });
            for i in 0..s.stats.count {
                let elapsed = Duration::from_millis(s.stats.elapsed(i));
                let n = u64::from(s.stats.count);
                let bytes = s.stats.bytes / n + u64::from(u64::from(i) < s.stats.bytes % n);
                let tx = self.containers.get(&s.id);
                let row = RequestRow {
                    end,
                    name: tx.unwrap_or_else(|| &self.requests[&s.id]),
                    transaction: tx
                        .or_else(|| failure.and_then(|f| self.containers.get(&f.container)))
                        .or_else(|| self.parents.get(&s.id))
                        .map(String::as_str),
                    ok: s.ok,
                    sent: 0,
                    received: bytes,
                    code: if tx.is_some() {
                        "NeoLoad transaction"
                    } else if self.custom.contains(&s.id) {
                        "CUSTOM"
                    } else {
                        failure.map_or("", |f| &f.code)
                    },
                    connect: None,
                    latency: Duration::from_millis(failure.map_or(0, |f| u64::from(f.latency))),
                    elapsed,
                };
                if let Some(name) = tx {
                    rows.transaction(end, name, s.ok, 0, bytes, elapsed);
                    if let Some(detail) = &detail {
                        rows.diagnostic(&row, detail);
                    }
                } else if self.custom.contains(&s.id) {
                    rows.custom_metric(&row, detail.as_ref());
                } else {
                    rows.request(&row, detail.as_ref());
                }
                pending += 1;
                if pending == 4096 {
                    sender.send(Message::Rows {
                        worker: 0,
                        chunk: rows.take_pending(),
                        last: false,
                    })?;
                    pending = 0
                }
            }
        }
        sender.send(Message::Rows {
            worker: 0,
            chunk: rows.take_pending(),
            last: true,
        })?;
        drop(sender);
        writer.finish().map(|_| ())
    }
}

// Third-party values are floating-point observations, not HTTP timings. Retain
// negative and fractional values without contributing to throughput.
fn metrics(bytes: &[u8], labels: &BTreeMap<u32, &str>, start: u64) -> Result<(Vec<Metric>, usize)> {
    let mut d = Data::open(bytes)?;
    let mut out = Vec::new();
    let mut skipped = 0;
    while !d.0.is_empty() {
        let id = d.int()?;
        let offset = d.long()?;
        let present = d.take(1)?[0] != 0;
        let number = f64::from_bits(d.long()?);
        let state = d.take(1)?[0];
        let code = d.string()?;
        let message = d.string()?;
        let url = d.string()?;
        let instance = d.string()?;
        // Consume the whole variable-length record before skipping it. Times
        // may be relative or absolute, even within the same shard.
        let at = offset.checked_sub(start).unwrap_or(offset);
        if at > 31 * 86400000 {
            skipped += 1;
            continue;
        }
        let name = labels
            .get(&id)
            .map_or_else(|| format!("Metric {id}"), |s| s.to_string());
        let error = (state == 1).then(|| Failure {
            line: url,
            message: format!("{code} {message} {instance}"),
            ..Default::default()
        });
        out.push(Metric {
            monitor: false,
            at,
            name,
            value: (present && number.is_finite()).then_some(number),
            error,
        });
    }
    Ok((out, skipped))
}

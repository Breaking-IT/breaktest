//! Bounded multi-source live protocol probe. Fixed numeric identities, requests and
//! transactions only. No production routing or generator callback barrier claim.
mod chart_changes;
use super::*;
use std::io::{BufRead, BufReader};
#[cfg(any(unix, test))]
use std::net::TcpListener;
use std::net::TcpStream;
#[cfg(unix)]
use std::os::fd::AsRawFd;
use std::sync::{
    Mutex,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;
type Result<T> = std::result::Result<T, String>;
const WIRE: usize = 64 * 1024;
const DECODED: usize = 256 * 1024;
const RECORD_CHARGE: usize = 512;
const MAX_RECORDS: usize = 8192;
const MAX_GROUPS: usize = 4096;
const MAX_RECEIPTS: usize = 8192;
const MAX_SECONDS: i64 = i64::MAX / 1_000_000 - 1;
#[derive(Clone)]
struct Record {
    source: usize,
    seq: u64,
    offset: u32,
    kind: u8,
    time: i64,
    sampler: u32,
    value: Option<i32>,
    success: Option<bool>,
    full: Option<Row>,
}
impl Record {
    fn second(&self) -> i64 {
        self.time.div_euclid(1_000_000)
    }
    fn group(&self) -> u32 {
        self.kind as u32 * 4096 + self.sampler
    }
    fn row(&self) -> Row {
        vec![
            i32cell(self.source as i32),
            i64cell(self.seq as i64),
            i32cell(self.offset as i32),
            i32cell(self.kind as i32),
            i64cell(self.time),
            i32cell(self.sampler as i32),
            self.value.and_then(i32cell),
            self.success.map(|v| vec![v as u8]),
        ]
    }
    fn from_row(r: Row) -> Self {
        Self {
            source: i32v(r[0].as_ref().unwrap()) as usize,
            seq: int64(&r[1]) as u64,
            offset: i32v(r[2].as_ref().unwrap()) as u32,
            kind: i32v(r[3].as_ref().unwrap()) as u8,
            time: int64(&r[4]),
            sampler: i32v(r[5].as_ref().unwrap()) as u32,
            value: r[6].as_ref().map(|v| i32v(v)),
            success: r[7].as_ref().map(|v| v[0] != 0),
            full: r
                .get(8)
                .and_then(|v| v.as_ref())
                .map(|v| serde_json::from_slice(v).unwrap()),
        }
    }
}
fn raw_columns() -> Vec<(String, String)> {
    columns(&[
        ("source", "integer"),
        ("sequence", "bigint"),
        ("offset", "integer"),
        ("kind", "integer"),
        ("time", "timestamp with time zone"),
        ("sampler", "integer"),
        ("response_time", "integer"),
        ("success", "boolean"),
    ])
}
fn decode(body: &[u8], source: usize, seq: u64) -> Result<Vec<Record>> {
    if body.len() > WIRE {
        return Err("413 wire budget".into());
    }
    let mut d = zstd::stream::read::Decoder::new(body).map_err(|_| "400 zstd")?;
    d.window_log_max(18).map_err(|_| "400 zstd window")?;
    let mut bytes = vec![];
    d.take((DECODED + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "400 zstd decode")?;
    if bytes.len() > DECODED || bytes.len() < 8 || &bytes[..4] != b"BTL1" {
        return Err("400 binary envelope".into());
    }
    let n = u32::from_be_bytes(bytes[4..8].try_into().unwrap()) as usize;
    if n == 0 || n > 2048 || bytes.len() != 8 + n * 19 {
        return Err("400 binary record count".into());
    }
    let mut out = Vec::with_capacity(n);
    for (i, b) in bytes[8..].chunks_exact(19).enumerate() {
        let kind = b[0];
        let time = i64::from_be_bytes(b[1..9].try_into().unwrap());
        let sampler = u32::from_be_bytes(b[9..13].try_into().unwrap());
        if kind > 1
            || sampler >= 4096
            || b[13] > 1
            || b[18] > 2
            || time < 0
            || time >= MAX_SECONDS * 1_000_000
        {
            return Err("400 unsupported record".into());
        }
        out.push(Record {
            source,
            seq,
            full: None,
            offset: i as u32,
            kind,
            time,
            sampler,
            value: if b[13] == 1 {
                Some(i32::from_be_bytes(b[14..18].try_into().unwrap()))
            } else {
                None
            },
            success: match b[18] {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            },
        });
    }
    Ok(out)
}
#[derive(Clone)]
struct Source {
    epoch: u64,
    seq: u64,
    watermark: i64,
    reconciled: bool,
    retired: bool,
    finished: bool,
    last_time: i64,
}
#[derive(Clone)]
struct Bucket {
    groups: BTreeMap<u32, Stats>,
    missing: Vec<usize>,
    revision: u64,
    file: Option<String>,
}
struct State {
    root: PathBuf,
    engine: Option<storage::live::LiveFiles>,
    config: Value,
    inc: String,
    sources: Vec<Source>,
    raw: Vec<Value>,
    receipts: BTreeMap<(usize, u64), Value>,
    open_groups: BTreeMap<i64, BTreeMap<u32, Stats>>,
    chart_cache: BTreeMap<i64, BTreeMap<u32, Stats>>,
    chart_cache_floor: i64,
    transaction_index: Option<transaction_summary::LiveIndex>,
    request_totals: Mutex<request_totals::Cache>,
    pending: BTreeMap<i64, usize>,
    opened: BTreeMap<i64, Instant>,
    closed: BTreeMap<i64, Bucket>,
    frontier: i64,
    gaps: Vec<Value>,
    unknown: bool,
    sealed: bool,
    halted: bool,
    generation: u64,
    checkpoint_seq: Vec<u64>,
    exposure: usize,
    oldest: Option<Instant>,
    last_checkpoint: Instant,
    // A finish barrier asked for a checkpoint that was coalesced with others.
    checkpoint_due: bool,
    checkpoint_frontier:i64,
    bound_exceeded: bool,
    event: u64,
    events: std::collections::VecDeque<Value>,
    normal_closures: u64,
    corrections: u64,
    chart_changes: chart_changes::Changes,
    fault: Option<String>,
    checkpoint_paused: bool,
    async_checkpoints:bool,
    checkpoint_cut:Option<(Vec<u64>,usize,i64)>,
    chart_aggregates: bool,
    prepared_charts: chart_aggregates::Pending,
    recovered: bool,
    previous_checkpoint: Option<u64>,
    file_meta: BTreeMap<String, Value>,
    synced: std::collections::BTreeSet<String>,
    recovery_started: Instant,
}
fn now_inc() -> String {
    format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )
}
fn hash(path: &Path) -> Result<String> {
    Ok(hex::encode(Sha256::digest(
        fs::read(path).map_err(|e| e.to_string())?,
    )))
}
fn num(v: &Value, key: &str) -> Result<u64> {
    v[key].as_u64().ok_or_else(|| format!("400 {key}"))
}
impl State {
    fn empty(root: &Path, config: Value) -> Result<Self> {
        let epochs = config["epochs"].as_array().ok_or("400 epochs")?;
        if epochs.is_empty() || epochs.iter().any(|v| v.as_u64().is_none()) {
            return Err("400 membership".into());
        }
        let origin = config["origin_us"]
            .as_i64()
            .unwrap_or(0)
            .div_euclid(1_000_000)
            * 1_000_000;
        if origin < 0 || origin > MAX_SECONDS * 1_000_000 {
            return Err("400 origin_us".into());
        }
        let sources = epochs
            .iter()
            .map(|e| Source {
                epoch: e.as_u64().unwrap(),
                seq: 0,
                watermark: origin,
                reconciled: true,
                retired: false,
                finished: false,
                last_time: origin,
            })
            .collect::<Vec<_>>();
        let unified = config["recovery_contract"] != "receipt-ledger-v1"
            && config["storage_engine"] != "legacy";
        let block = config["block_seconds"].as_i64().unwrap_or(10);
        if !storage::live::BLOCK_SECONDS.contains(&block) {
            return Err("400 block_seconds must be 1, 5, 10 or 300".into());
        }
        let cap = config["block_buffer_bytes"]
            .as_u64()
            .unwrap_or(16 * 1024 * 1024) as usize;
        if !(1024..=512 * 1024 * 1024).contains(&cap) {
            return Err("400 block_buffer_bytes".into());
        }
        Ok(Self {
            engine: unified.then(|| storage::live::LiveFiles::new(root, block, cap)),
            root: root.into(),
            chart_aggregates: unified && config["run_id"].is_string(),
            prepared_charts: Default::default(),
            config,
            inc: now_inc(),
            checkpoint_seq: vec![0; sources.len()],
            sources,
            raw: vec![],
            receipts: BTreeMap::new(),
            open_groups: BTreeMap::new(),
            chart_cache: BTreeMap::new(),
            chart_cache_floor: 0,
            transaction_index: Some(Default::default()),
            request_totals: Mutex::new(Default::default()),
            pending: BTreeMap::new(),
            opened: BTreeMap::new(),
            closed: BTreeMap::new(),
            frontier: origin / 1_000_000,
            gaps: vec![],
            unknown: false,
            sealed: false,
            halted: false,
            generation: 0,
            exposure: 0,
            oldest: None,
            last_checkpoint: Instant::now(),
            checkpoint_due: false,
            checkpoint_frontier:origin / 1_000_000,
            bound_exceeded: false,
            event: 0,
            events: Default::default(),
            normal_closures: 0,
            corrections: 0,
            chart_changes: Default::default(),
            fault: None,
            checkpoint_paused: false,
            async_checkpoints:false,checkpoint_cut:None,
            recovered: false,
            previous_checkpoint: None,
            file_meta: BTreeMap::new(),
            synced: Default::default(),
            recovery_started: Instant::now(),
        })
    }
    fn uses_receipt_ledger(&self) -> bool {
        // Retained only to reproduce the earlier recovery evidence. New runs
        // default to the owner's simpler checkpoint-gap contract.
        self.config["recovery_contract"].as_str() == Some("receipt-ledger-v1")
    }

    /// Written only after the final checkpoint of a clean shutdown, when no
    /// acknowledged batch can be outside that checkpoint.
    pub(super) fn mark_clean_shutdown(&self) -> Result<()> {
        let marker = json!({"run_id": self.config["run_id"], "generation": self.generation, "checkpoint_seq": self.checkpoint_seq});
        let tmp = self.root.join(format!("{CLEAN_SHUTDOWN}.tmp"));
        let mut f = File::create(&tmp).map_err(|_| "503 clean shutdown staging")?;
        f.write_all(&serde_json::to_vec(&marker).unwrap()).and_then(|_| f.sync_all()).map_err(|_| "503 clean shutdown sync")?;
        crate::platform::publish(&tmp, self.root.join(CLEAN_SHUTDOWN)).map_err(|_| "503 clean shutdown publication")?;
        crate::platform::sync_directory(&self.root).map_err(|_| "503 clean shutdown directory sync")?;
        Ok(())
    }
    /// True when this restore loaded exactly the checkpoint a clean shutdown
    /// wrote. The marker is removed durably before new data can be accepted, so
    /// a later crash is again treated conservatively.
    fn take_clean_shutdown(&self) -> Result<bool> {
        let path = self.root.join(CLEAN_SHUTDOWN);
        let Ok(bytes) = fs::read(&path) else { return Ok(false) };
        fs::remove_file(&path).map_err(|_| "503 clean shutdown marker removal")?;
        crate::platform::sync_directory(&self.root).map_err(|_| "503 clean shutdown directory sync")?;
        let marker: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Ok(marker["run_id"] == self.config["run_id"]
            && marker["generation"] == json!(self.generation)
            && marker["checkpoint_seq"] == json!(self.checkpoint_seq))
    }

    fn record_restart_gaps(&mut self) -> Result<()> {
        if self.sealed || self.uses_receipt_ledger() {
            return Ok(());
        }
        // Nothing acknowledged is outside the restored checkpoint: sources resume
        // from checkpoint_seq without a coverage gap.
        let clean = self.take_clean_shutdown()?;
        for (source, state) in self.sources.iter_mut().enumerate() {
            if state.finished {
                continue;
            }
            state.reconciled = true;
            state.retired = false;
            if clean {
                continue;
            }
            // Wall-clock restart time is not an event-time upper bound: the
            // discarded tail could contain late or ahead-of-watermark data.
            // A later watermark alone cannot bound already-lost records.
            // Preserve an already-open source gap rather than invent precision.
            if !self.gaps.iter().any(|g| {
                g["kind"] == "restart_unknown_tail"
                    && g["source"] == source
                    && g["max_second"].is_null()
            }) {
                self.gaps.push(json!({
                    "kind": "restart_unknown_tail", "source": source,
                    "after_checkpoint_sequence": state.seq,
                    "min_second": state.watermark / 1_000_000,
                    "max_second": null, "sample_count": null,
                    "coverage": "unknown", "restart_incarnation": self.inc
                }));
            }
        }
        // Publish the gap before serving new reads/acceptance. No source ledger
        // or all-source reconciliation barrier is needed.
        self.checkpoint()
    }

    fn setting(&self, name: &str, default: u64) -> u64 {
        self.config[name].as_u64().unwrap_or(default)
    }
    fn fault(&mut self, point: &str) {
        if self.fault.as_deref() == Some(point) {
            fs::write(self.root.join("fault-hit"), point).unwrap();
            #[cfg(unix)]
            unsafe {
                libc::raise(libc::SIGSTOP);
            }
        }
    }
    fn notify(&mut self, second: i64, kind: &str) {
        self.event += 1;
        self.events.push_back(json!({
"cursor":self.event,
"second":second,
"kind":kind}));
        while self.events.len() > 64 {
            self.events.pop_front();
        }
    }
    fn write(&mut self, prefix: &str, rows: &[Row], cols: &[(String, String)]) -> Result<String> {
        if self.fault.as_deref() == Some("io_error") {
            return Err("503 injected write failure".into());
        }
        let name = format!("{prefix}-{}-{}.btc", self.inc, now_inc());
        let path = self.root.join(&name);
        let mut f = File::options()
            .create_new(true)
            .write(true)
            .open(&path)
            .map_err(|e| e.to_string())?;
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            codec::write(&mut f, rows, cols, 3)
        }))
        .map_err(|_| "503 compressed write failed".to_string())?;
        self.file_meta.insert(
            name.clone(),
            json!({
"file":name,
"bytes":fs::metadata(&path).map_err(|e|e.to_string())?.len(),
"sha256":hash(&path)?}),
        );
        Ok(name)
    }
    fn write_bucket(&mut self, second: i64, b: &Bucket) -> Result<Option<String>> {
        if let Some(engine) = &mut self.engine {
            engine.aggregate(second, &b.groups);
            return Ok(Some(format!("@{second}")));
        }
        if b.groups.is_empty() {
            return Ok(None);
        }
        self.write(
            "agg",
            &b.groups
                .iter()
                .map(|(&id, s)| s.row(second * 1_000_000, id, true))
                .collect::<Vec<_>>(),
            &stats::columns(true),
        )
        .map(Some)
    }
    fn add(groups: &mut BTreeMap<u32, Stats>, r: &Record) {
        let values=if let Some(full)=&r.full {[11,10,9,7,6].map(|i|full[i].as_ref().map(|v|i32v(v)))}else{[r.value,None,None,None,None]};
        groups.entry(r.group()).or_default().add_values(values,r.success);
    }

    fn groups(&self, b: &Bucket) -> BTreeMap<u32, Stats> {
        if !b.groups.is_empty() || b.file.is_none() {
            return b.groups.clone();
        }
        if let Some(engine) = &self.engine {
            return engine.groups(b.file.as_ref().unwrap()[1..].parse().unwrap());
        }
        let mut groups = BTreeMap::new();
        codec::read(&self.root.join(b.file.as_ref().unwrap()), |r| {
            groups.insert(
                i32v(r[1].as_ref().unwrap()) as u32,
                Stats::from_row(&r, true),
            );
        });
        groups
    }
    fn cache_chart(&mut self, second: i64) {
        if second < self.chart_cache_floor {
            return;
        }
        let bucket=&self.closed[&second];
        let restored;
        let groups=if !bucket.groups.is_empty() || bucket.file.is_none() {&bucket.groups} else {
            restored=self.groups(bucket);&restored
        };
        let values = groups.iter().filter(|(g,_)|self.engine.is_some() || **g<4096).map(|(&g,s)| (g,Stats {
            count:s.count,errors:s.errors,successful:s.successful,sum:s.sum,n:s.n,min:s.min,max:s.max,..Default::default()
        })).collect();
        self.chart_cache.insert(second, values);
        // At most 64 seconds and 8192 scalar aggregate groups, independently of histograms.
        while self.chart_cache.len() > 64
            || self.chart_cache.values().map(BTreeMap::len).sum::<usize>() > 8192
        {
            if let Some((second, _)) = self.chart_cache.pop_first() {
                self.chart_cache_floor = self.chart_cache_floor.max(second + 1);
            }
        }
    }
    fn evict(&mut self) {
        for b in self.closed.values_mut() {
            if b.file.is_some() {
                b.groups.clear();
            }
        }
    }
    fn loss(&self, second: i64) -> bool {
        self.unknown
            || self.gaps.iter().any(|g| {
                g["min_second"].as_i64().is_none_or(|a| a <= second)
                    && g["max_second"].as_i64().is_none_or(|b| b >= second)
            })
    }
    fn close(&mut self, second: i64, missing: Vec<usize>) -> Result<()> {
        let mut b = Bucket {
            groups: self.open_groups.remove(&second).unwrap_or_default(),
            missing,
            revision: 0,
            file: None,
        };
        chart_aggregates::close(self,second);
        if let Some(engine) = &mut self.engine {
            // One bulk copy per group instead of re-inserting every histogram
            // value into the (normally empty) per-second engine aggregate.
            // An empty second has no aggregate payload to reload after eviction.
            if !b.groups.is_empty() {
                engine.aggregate_owned(second, b.groups.clone());
                b.file = Some(format!("@{second}"));
            }
        } else {
            b.file = self.write_bucket(second, &b)?;
        }
        self.fault("after_aggregate");
        self.pending.remove(&second);
        self.opened.remove(&second);
        self.closed.insert(second, b);
        self.cache_chart(second);
        self.normal_closures += 1;
        self.frontier = second + 1;
        if let Some(engine) = &mut self.engine {
            // Late corrections may target older physical blocks. Coalesce them
            // until the next block boundary instead of rewriting tiny deltas
            // at every 1s closure. Queries include the in-memory deltas now;
            // pressure/checkpoints still bound memory and recovery exposure.
            if self.frontier.rem_euclid(engine.block_seconds)==0 {engine.flush(self.frontier);}
        }
        if self.engine.is_some() {
            let floor = (self.frontier - 64).max(0);
            self.closed
                .retain(|&sec, b| sec >= floor || !b.missing.is_empty());
        }
        self.notify(second, "closed");
        Ok(())
    }
    fn advance(&mut self) -> Result<()> {
        if self.sources.iter().any(|s| !s.reconciled) {
            return Ok(());
        }
        let grace = Duration::from_millis(self.setting("grace_ms", 10_000));
        let ahead = self
            .sources
            .iter()
            .map(|s| s.watermark.div_euclid(1_000_000))
            .max()
            .unwrap_or(self.frontier)
            .max(
                self.pending
                    .last_key_value()
                    .map_or(self.frontier, |(&sec, _)| sec + 1),
            );
        for second in self.frontier..ahead {
            self.opened.entry(second).or_insert_with(Instant::now);
        }
        loop {
            if self.frontier >= MAX_SECONDS || self.frontier >= ahead {
                break;
            }
            let missing: Vec<_> = self
                .sources
                .iter()
                .enumerate()
                .filter(|(_, s)| !s.finished && s.watermark < (self.frontier + 1) * 1_000_000)
                .map(|(i, _)| i)
                .collect();
            let proved = missing.is_empty();
            // Observed data can start a grace deadline, never prove source completeness.
            let expired = self
                .opened
                .get(&self.frontier)
                .is_some_and(|t| t.elapsed() >= grace);
            if !proved && !expired {
                break;
            }
            self.close(self.frontier, missing)?;
        }
        // Backfill progress can prove an incomplete second complete, without reaggregating it.
        let mut changed = vec![];
        for (&second, b) in &mut self.closed {
            let old = b.missing.len();
            b.missing.retain(|&i| {
                !self.sources[i].finished && self.sources[i].watermark < (second + 1) * 1_000_000
            });
            if old != b.missing.len() {
                b.revision += 1;
                changed.push(second);
            }
        }
        for second in changed {
            self.notify(second, "completeness");
        }
        Ok(())
    }
    fn accept(&mut self, source: usize, epoch: u64, seq: u64, body: &[u8]) -> Result<Value> {
        let rows = decode(body, source, seq)?;
        self.accept_records(source, epoch, seq, body, rows)
    }
    fn accept_records(
        &mut self,
        source: usize,
        epoch: u64,
        seq: u64,
        body: &[u8],
        rows: Vec<Record>,
    ) -> Result<Value> {
        self.accept_prepared_records(source,epoch,seq,body,rows,None)
    }
    fn accept_prepared_records(
        &mut self, source:usize, epoch:u64, seq:u64, body:&[u8], rows:Vec<Record>,
        prepared:Option<(Vec<Row>,Vec<u64>,Vec<storage::live::PackedRaw>,BTreeMap<i64,BTreeMap<u32,Stats>>)>,
    )->Result<Value> {
        if source >= self.sources.len() || epoch != self.sources[source].epoch {
            return Err("409 source epoch".into());
        }
        if self.sources.iter().any(|s| !s.reconciled)
            || self.sources[source].retired
            || self.sources[source].finished
        {
            return Err("409 reconcile before ingestion".into());
        }
        let digest = hex::encode(Sha256::digest(body));
        if let Some(old) = self.receipts.get(&(source, seq)) {
            return if old["hash"] == digest {
                Ok(json!({
"accepted":seq,
"duplicate":true,
"durable":seq<=self.checkpoint_seq[source]}))
            } else {
                Err("409 conflicting sequence".into())
            };
        }
        if let Some(old) = self
            .raw
            .iter()
            .find(|r| r["source"] == source && r["seq"] == seq)
        {
            return if old["hash"] == digest {
                Ok(json!({
"accepted":seq,
"duplicate":true,
"durable":seq<=self.checkpoint_seq[source]}))
            } else {
                Err("409 conflicting covered sequence".into())
            };
        }
        if seq != self.sources[source].seq + 1 || seq > i64::MAX as u64 {
            return Err("409 sequence gap or retired sequence".into());
        }
        if let Some(row) = rows.iter().find(|r| r.time < self.sources[source].watermark) {
            return Err(format!("409 contradicts source watermark: source={source} sequence={seq} offset={} timestamp_us={} watermark_us={}",row.offset,row.time,self.sources[source].watermark));
        }
        // A batch spans a few seconds: do map work per second, not per row.
        let mut seconds: Vec<(i64, usize)> = vec![];
        for r in &rows {
            let sec = r.second();
            match seconds.iter_mut().rev().find(|(s, _)| *s == sec) {
                Some((_, n)) => *n += 1,
                None => seconds.push((sec, 1)),
            }
        }
        seconds.sort_unstable();
        if seconds.iter().any(|&(sec, _)| {
            sec < self.frontier
                && !self
                    .closed
                    .get(&sec)
                    .is_some_and(|b| b.missing.contains(&source))
        }) {
            return Err("409 late data requires incomplete bucket and missing source".into());
        }
        let admission_span=crate::engine::profile::span("apply_admission");
        self.evict();
        let late_seconds: std::collections::BTreeSet<_> = seconds
            .iter()
            .map(|&(sec, _)| sec)
            .filter(|&sec| sec < self.frontier)
            .collect();
        // The shared engine stores additive corrections and budgets their buffers.
        // No historical histogram needs to be reconstructed for a delta write.
        let charge = rows.len() * self.record_charge();
        // Retry-history pressure requests a checkpoint; it never rejects valid data.
        let receipt_budget=MAX_RECEIPTS.saturating_add(self.sources.len().saturating_mul(32));
        if self.receipts.len()>=receipt_budget && !self.checkpoint_paused {self.request_checkpoint()?;}
        drop(admission_span);
        if prepared.is_none() {if let Some(t)=rows.iter().map(|r|r.time).max() {self.prepared_charts.reset_through(t);}}
        let (prepared_raw,prepared_groups)=match prepared {Some((keys,hashes,packed,groups))=>(Some((keys,hashes,packed)),Some(groups)),None=>(None,None)};
        let raw_span=crate::engine::profile::span("apply_raw");
        let file = if let Some(engine) = &mut self.engine {
            if let Some((keys,hashes,packed))=prepared_raw {engine.prepared_raw(keys,&hashes,source,packed);} else {for r in &rows {
                if let Some(full) = &r.full {
                    engine.raw_full(r.group(), r.source, full);
                } else {
                    engine.raw(r.time, r.group(), r.source, r.value, r.success);
                }
            }
            }
            String::new()
        } else {
            self.write(
                "raw",
                &rows.iter().map(Record::row).collect::<Vec<_>>(),
                &raw_columns(),
            )?
        };
        drop(raw_span);
        self.fault("after_raw");
        if self.engine.is_some() {
            let _correction_span=crate::engine::profile::span("correction_delta");
            for &sec in &late_seconds {
                let fallback;
                let delta=if let Some(groups)=&prepared_groups { &groups[&sec] } else {
                    fallback={let mut g=BTreeMap::new();for r in rows.iter().filter(|r|r.second()==sec) {Self::add(&mut g,r);}g};
                    &fallback
                };
                self.engine.as_mut().unwrap().aggregate(sec,delta);
                let b=self.closed.get_mut(&sec).unwrap();
                b.revision+=1;
                if b.file.is_none() && !delta.is_empty() {
                    b.file = Some(format!("@{sec}"));
                }
                b.groups.clear(); // canonical histograms live in the additive engine
                if let Some(chart)=self.chart_cache.get_mut(&sec) {
                    for (&id,s) in delta {if self.engine.is_some() || id<4096 {chart.entry(id).or_default().merge(&Stats {
                        count:s.count,errors:s.errors,successful:s.successful,sum:s.sum,n:s.n,min:s.min,max:s.max,..Default::default()
                    });}}
                }
                self.corrections+=1;
                self.notify(sec,"correction");
            }
        } else {
        let mut revisions = BTreeMap::<i64, Bucket>::new();
        for r in &rows {
            if r.second() < self.frontier {
                let b = revisions.entry(r.second()).or_insert_with(|| {
                    let mut b = self.closed[&r.second()].clone();
                    b.groups = self.groups(&b);
                    b
                });
                if prepared_groups.is_none() {Self::add(&mut b.groups, r);}
            }
        }
        if let Some(groups)=&prepared_groups {for (sec,b) in &mut revisions {for (id,stats) in &groups[sec] {b.groups.entry(*id).or_default().merge(stats);}}}
        for (&sec, b) in &mut revisions {
            b.revision += 1;
            if let Some(engine) = &mut self.engine {
                if let Some(groups)=&prepared_groups {engine.aggregate(sec,&groups[&sec]);} else {
                    let mut delta = BTreeMap::new();
                    for r in rows.iter().filter(|r| r.second() == sec) {Self::add(&mut delta, r);}
                    engine.aggregate(sec, &delta);
                }
            } else {
                b.file = self.write_bucket(sec, b)?;
            }
        }
        for (sec, b) in revisions {
            self.closed.insert(sec, b);
            self.cache_chart(sec);
            self.corrections += 1;
            self.notify(sec, "correction");
        }
        }
        self.fault("after_correction");
        let min = seconds.first().map_or(self.frontier, |&(sec, _)| sec);
        let max = seconds.last().map_or(self.frontier, |&(sec, _)| sec);
        if let Some(t) = rows.iter().map(|r| r.time).max() {
            self.sources[source].last_time = self.sources[source].last_time.max(t);
        }
        let n = rows.len();
        let provisional_seconds: Vec<_> = seconds
            .iter()
            .map(|&(sec, _)| sec)
            .filter(|&sec| sec >= self.frontier)
            .collect();
        let _open_span=crate::engine::profile::span("apply_open");
        request_totals::update(self,prepared_groups.as_ref(),&rows);
        if prepared_groups.is_none() {
            for r in &rows {
                if r.second() >= self.frontier {Self::add(self.open_groups.entry(r.second()).or_default(), r);}
            }
        }
        for &(sec, count) in &seconds {
            if sec >= self.frontier {
                self.opened.entry(sec).or_insert_with(Instant::now);
                *self.pending.entry(sec).or_default() += count;
            }
        }
        if let Some(groups)=prepared_groups {for (sec,groups) in groups {if sec>=self.frontier {let target=self.open_groups.entry(sec).or_default();for (id,stats) in groups {target.entry(id).or_default().merge(&stats);}}}}
        if self.engine.is_none() {
            self.raw.push(json!({
"file":file,
"source":source,
"seq":seq,
"hash":digest,
"min_second":min,
"max_second":max}));
        }
        self.receipts.insert(
            (source, seq),
            json!({
"source":source,
"seq":seq,
"hash":digest,
"count":n,
"min_second":min,
"max_second":max}),
        );
        self.sources[source].seq = seq;
        if n>0 {self.chart_changes.note(min*1_000_000,(max+1)*1_000_000);}
        for sec in provisional_seconds {
            self.notify(sec, "provisional");
        }
        self.exposure += charge;
        self.oldest.get_or_insert_with(Instant::now);
        Ok(json!({
"accepted":seq,
"duplicate":false,
"durable":false}))
    }
    /// Exposure per accepted sample. The shared engine retains a packed row
    /// until the block flushes, not the decoded record, so charging the legacy
    /// 512 bytes forced a checkpoint every ~1.7s at 600k samples/s.
    /// Persist a finish barrier. Hundreds of lanes finish together; each
    /// full checkpoint flushes and syncs everything under the run lock, so
    /// barriers within `finish_checkpoint_ms` share the next checkpoint.
    pub(super) fn checkpoint_soon(&mut self) -> Result<()> {
        self.checkpoint_due = true;
        if self.coalesced_checkpoint_due() {self.request_checkpoint()} else {Ok(())}
    }
    pub(super) fn coalesced_checkpoint_due(&self) -> bool {
        self.checkpoint_due && self.last_checkpoint.elapsed().as_millis() >= self.setting("finish_checkpoint_ms", 1000) as u128
    }
    fn record_charge(&self) -> usize {
        if self.engine.is_some() {storage::live::PACKED_CHARGE} else {RECORD_CHARGE}
    }
    fn checkpoint(&mut self) -> Result<()> {
        if self.engine.is_some() {
            return self.unified_checkpoint();
        }
        if self.fault.as_deref() == Some("checkpoint_io_error") {
            return Err("503 injected synchronization failure".into());
        }
        self.bound_exceeded |= self
            .oldest
            .is_some_and(|t| t.elapsed().as_millis() > self.setting("hard_age_ms", 60_000) as u128);
        let names: std::collections::BTreeSet<_> = self
            .raw
            .iter()
            .map(|r| r["file"].as_str().unwrap().to_string())
            .chain(self.closed.values().filter_map(|b| b.file.clone()))
            .collect();
        let mut dependencies = vec![];
        for name in names {
            if !self.synced.contains(&name) {
                File::open(self.root.join(&name))
                    .and_then(|f| f.sync_all())
                    .map_err(|e| e.to_string())?;
                self.synced.insert(name.clone());
            }
            dependencies.push(
                self.file_meta
                    .get(&name)
                    .ok_or("503 missing file metadata")?
                    .clone(),
            );
        }
        crate::platform::sync_directory(&self.root)
            .map_err(|e| e.to_string())?;
        self.fault("after_sync");
        let mut payload = json!({
"version":"live-probe-1",
"generation":self.generation,
"config":self.config,
"sources":self.sources.iter().map(|s|json!({
"epoch":s.epoch,
"seq":s.seq,
"watermark":s.watermark,
"retired":s.retired,"finished":s.finished,"last_time":s.last_time})).collect::<Vec<_>>(),
"raw":self.raw,
"receipts":self.receipts.values().collect::<Vec<_>>(),
"closed":self.closed.iter().map(|(sec,
b)|json!({
"second":sec,
"revision":b.revision,
"missing":b.missing,
"file":b.file})).collect::<Vec<_>>(),
"frontier":self.frontier,
"gaps":self.gaps,
"unknown":self.unknown,
"sealed":self.sealed,
"normal_closures":self.normal_closures,
"corrections":self.corrections,
"exposure_bound_exceeded":self.bound_exceeded,
"dependencies":dependencies});
        payload.sort_all_objects();
        let bytes = serde_json::to_vec(&payload).unwrap();
        let wrapped = serde_json::to_vec(&json!({
"payload":payload,
"sha256":hex::encode(Sha256::digest(&bytes))}))
        .unwrap();
        let name = format!("checkpoint-{:08}.json", self.generation);
        let tmp = self.root.join(format!("{name}.{}.tmp", self.inc));
        let mut f = File::options()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| e.to_string())?;
        f.write_all(&wrapped)
            .and_then(|_| f.sync_all())
            .map_err(|e| e.to_string())?;
        self.fault("after_manifest_temp");
        if self.root.join(&name).exists() {
            return Err("503 checkpoint name collision".into());
        }
        crate::platform::publish(&tmp, self.root.join(&name)).map_err(|e| e.to_string())?;
        self.fault("after_rename");
        crate::platform::sync_directory(&self.root)
            .map_err(|e| e.to_string())?;
        let previous = self.previous_checkpoint;
        self.previous_checkpoint = Some(self.generation);
        // Keep two completed generations. Raw files and previous aggregate versions
        // stay immutable; orphan cleanup on recovery preserves both generations.
        for e in fs::read_dir(&self.root).map_err(|e| e.to_string())? {
            let e = e.map_err(|e| e.to_string())?;
            let n = e.file_name().to_string_lossy().to_string();
            if let Some(g) = n
                .strip_prefix("checkpoint-")
                .and_then(|x| x.strip_suffix(".json"))
                .and_then(|x| x.parse::<u64>().ok())
            {
                if g != self.generation && Some(g) != previous {
                    fs::remove_file(e.path()).map_err(|e| e.to_string())?;
                }
            }
        }
        crate::platform::sync_directory(&self.root)
            .map_err(|e| e.to_string())?;
        self.generation += 1;
        self.checkpoint_seq = self.sources.iter().map(|s| s.seq).collect();
        let coverage = self.checkpoint_seq.clone();
        self.receipts
            .retain(|&(source, seq), _| seq > coverage[source].saturating_sub(32));
        self.exposure = 0;
        self.oldest = None;
        self.checkpoint_due = false;
        self.last_checkpoint = Instant::now();
        self.notify(-1, "checkpoint");
        Ok(())
    }
    fn restore(root: &Path, config: Value) -> Result<Self> {
        if config["recovery_contract"] != "receipt-ledger-v1"
            && config["storage_engine"] != "legacy"
        {
            return Self::unified_restore(root, config);
        }
        let mut candidates = vec![];
        for e in fs::read_dir(root).map_err(|e| e.to_string())? {
            let p = e.map_err(|e| e.to_string())?.path();
            if p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("checkpoint-")
                && p.extension().is_some_and(|s| s == "json")
            {
                candidates.push(p);
            }
        }
        if candidates.is_empty() {
            if fs::read_dir(root)
                .unwrap()
                .filter_map(|e| e.ok())
                .any(|e| e.file_name() != "writer.lock")
            {
                return Err("503 no checkpoint: explicit recovery failure".into());
            }
            let mut s = Self::empty(root, config)?;
            s.checkpoint()?;
            return Ok(s);
        }
        candidates.sort();
        candidates.reverse();
        let highest = candidates[0].file_stem().unwrap().to_str().unwrap()[11..]
            .parse::<u64>()
            .map_err(|_| "503 generation")?;
        let mut usable = vec![];
        let mut retained = std::collections::BTreeSet::new();
        for path in &candidates {
            let valid = std::panic::catch_unwind(|| -> Option<Value> {
                let w: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
                let p = w.get("payload")?;
                if w["sha256"] != hex::encode(Sha256::digest(serde_json::to_vec(p).ok()?))
                    || p["version"] != "live-probe-1"
                {
                    return None;
                }
                for d in p["dependencies"].as_array()? {
                    let n = d["file"].as_str()?;
                    if Path::new(n).components().count() != 1
                        || !(n.starts_with("raw-") || n.starts_with("agg-"))
                    {
                        return None;
                    }
                    let file = root.join(n);
                    if fs::symlink_metadata(&file).ok()?.file_type().is_symlink()
                        || fs::metadata(&file).ok()?.len() != d["bytes"].as_u64()?
                        || hash(&file).ok()? != d["sha256"].as_str()?
                    {
                        return None;
                    }
                }
                Some(p.clone())
            })
            .ok()
            .flatten();
            if let Some(v) = valid {
                for d in v["dependencies"].as_array().unwrap() {
                    retained.insert(d["file"].as_str().unwrap().to_string());
                }
                usable.push(v);
            }
        }
        let p = usable
            .first()
            .ok_or("503 no usable checkpoint: explicit recovery failure")?;
        if p["config"] != config {
            return Err("409 configuration or membership changed".into());
        }
        let mut s = Self::empty(root, config)?;
        s.generation = highest + 1;
        s.frontier = p["frontier"].as_i64().unwrap();
        s.sealed = p["sealed"].as_bool().unwrap();
        s.unknown = p["unknown"].as_bool().unwrap();
        s.gaps = p["gaps"].as_array().unwrap().clone();
        s.raw = p["raw"].as_array().unwrap().clone();
        s.normal_closures = p["normal_closures"].as_u64().unwrap();
        s.corrections = p["corrections"].as_u64().unwrap();
        s.bound_exceeded = p["exposure_bound_exceeded"].as_bool().unwrap();
        s.recovered = true;
        s.previous_checkpoint = p["generation"].as_u64();
        for d in p["dependencies"].as_array().unwrap() {
            let n = d["file"].as_str().unwrap().to_string();
            s.file_meta.insert(n.clone(), d.clone());
            s.synced.insert(n);
        }
        for (i, v) in p["sources"].as_array().unwrap().iter().enumerate() {
            s.sources[i].seq = v["seq"].as_u64().unwrap();
            s.sources[i].watermark = v["watermark"].as_i64().unwrap();
            s.sources[i].reconciled = s.sealed;
            s.sources[i].retired = v["retired"].as_bool().unwrap_or(false);
            s.sources[i].finished = v["finished"].as_bool().unwrap_or(false);
            s.sources[i].last_time = v["last_time"].as_i64().unwrap_or(s.sources[i].watermark);
            s.checkpoint_seq[i] = s.sources[i].seq;
        }
        for v in p["receipts"].as_array().unwrap() {
            s.receipts.insert(
                (
                    v["source"].as_u64().unwrap() as usize,
                    v["seq"].as_u64().unwrap(),
                ),
                v.clone(),
            );
        }
        for v in p["closed"].as_array().unwrap() {
            let mut b = Bucket {
                groups: BTreeMap::new(),
                missing: serde_json::from_value(v["missing"].clone()).unwrap(),
                revision: v["revision"].as_u64().unwrap(),
                file: v["file"].as_str().map(str::to_string),
            };
            if let Some(file) = &b.file {
                codec::read(&root.join(file), |r| {
                    b.groups.insert(
                        i32v(r[1].as_ref().unwrap()) as u32,
                        Stats::from_row(&r, true),
                    );
                });
            }
            s.closed.insert(v["second"].as_i64().unwrap(), b);
        }
        // Only open rows are reconstructed; finalized buckets restore compressed state directly.
        for batch in &s.raw {
            if batch["max_second"].as_i64().unwrap() < s.frontier {
                continue;
            }
            codec::read(&root.join(batch["file"].as_str().unwrap()), |r| {
                let r = Record::from_row(r);
                if r.second() >= s.frontier {
                    Self::add(s.open_groups.entry(r.second()).or_default(), &r);
                    s.opened.entry(r.second()).or_insert_with(Instant::now);
                    *s.pending.entry(r.second()).or_default()+=1;
                }
            });
        }
        if p["generation"].as_u64().unwrap() != highest {
            s.gaps.push(json!({
"kind":"checkpoint_fallback",
"coverage":"unknown until receipt reconciliation"}));
            s.unknown = true;
        }
        // Retain dependencies of every valid generation, including prior correction versions.
        for e in fs::read_dir(root).unwrap() {
            let e = e.unwrap();
            let n = e.file_name().to_string_lossy().to_string();
            if n.ends_with(".tmp")
                || ((n.starts_with("raw-") || n.starts_with("agg-")) && !retained.contains(&n))
            {
                let q = root.join("quarantine");
                fs::create_dir_all(&q).map_err(|e| e.to_string())?;
                crate::platform::publish(e.path(), q.join(format!("{}-{n}", s.inc)))
                    .map_err(|e| e.to_string())?;
            }
        }
        for sec in s
            .closed
            .keys()
            .rev()
            .take(64)
            .copied()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            s.cache_chart(sec);
        }
        s.evict();
        s.record_restart_gaps()?;
        Ok(s)
    }
    // Bounded chart kernel for matched live benchmarks. A lagged read is an
    // explicit experimental control, not a second production aggregation policy.
    fn chart(&self, v: &Value) -> Result<Value> {
        let end = i64::try_from(num(v, "end_second")?).map_err(|_| "400 end_second")?;
        let start = i64::try_from(num(v, "start_second")?).map_err(|_| "400 start_second")?;
        let lag = v["raw_tail_seconds"].as_u64().unwrap_or(0);
        let provisional = v["include_provisional"].as_bool().unwrap_or(false);
        if self.engine.is_some() && lag > 0 {
            return Err("400 raw-tail control is legacy-only".into());
        }
        let observed_end = self
            .pending
            .last_key_value()
            .map_or(self.frontier, |(&s, _)| s + 1)
            .max(self.frontier + 1)
            .min(MAX_SECONDS);
        if start >= end
            || end
                > if provisional {
                    observed_end
                } else {
                    self.frontier
                }
            || end - start > 64
            || lag > 64
        {
            return Err("400 chart range exceeds available coverage or 64 seconds".into());
        }
        let boundary = (self.frontier - lag as i64).max(start).min(end);
        // count, errors, response sum, non-null response count; exact integer states.
        let mut rows = BTreeMap::<(i64, u32), [i64; 4]>::new();
        let mut raw_rows = 0u64;
        let mut aggregate_rows = 0u64;
        let mut provisional_rows = 0u64;
        let historical;
        let closed = if self.engine.is_some() && start < (self.frontier - 64).max(0) {
            historical = (start..boundary)
                .map(|sec| {
                    (
                        sec,
                        self.closed.get(&sec).cloned().unwrap_or(Bucket {
                            groups: BTreeMap::new(),
                            missing: vec![],
                            revision: 0,
                            file: Some(format!("@{sec}")),
                        }),
                    )
                })
                .collect::<BTreeMap<_, _>>();
            &historical
        } else {
            &self.closed
        };
        for (&sec, b) in closed.range(start..boundary) {
            if let Some(cached) = self.chart_cache.get(&sec) {
                for (&g, a) in cached {
                    rows.insert((sec, g), [a.count, a.errors, a.sum[0], a.n[0]]);
                    aggregate_rows += 1;
                }
            } else {
                for (g, a) in self.groups(b) {
                    if self.engine.is_none() && g >= 4096 {
                        continue;
                    }
                    rows.insert(
                        (sec, g),
                        [a.count as i64, a.errors as i64, a.sum[0], a.n[0] as i64],
                    );
                    aggregate_rows += 1;
                }
            }
        }
        if lag > 0 {
            for batch in &self.raw {
                if batch["max_second"].as_i64().unwrap() < boundary
                    || batch["min_second"].as_i64().unwrap() >= end
                {
                    continue;
                }
                codec::read(&self.root.join(batch["file"].as_str().unwrap()), |r| {
                    let r = Record::from_row(r);
                    if r.kind != 0 || r.second() < boundary || r.second() >= end {
                        return;
                    }
                    raw_rows += 1;
                    let a = rows.entry((r.second(), r.sampler)).or_default();
                    a[0] += 1;
                    a[1] += i64::from(r.success == Some(false));
                    if let Some(v) = r.value {
                        a[2] += v as i64;
                        a[3] += 1;
                    }
                });
            }
        } else if provisional && end > self.frontier {
            for (&sec, groups) in self.open_groups.range(start.max(self.frontier)..end) {
                for (&g, a) in groups {
                    if self.engine.is_none() && g >= 4096 {
                        continue;
                    }
                    rows.insert(
                        (sec, g),
                        [a.count as i64, a.errors as i64, a.sum[0], a.n[0] as i64],
                    );
                    provisional_rows += 1;
                }
            }
        }
        let buckets: Vec<_> = (start..end)
            .map(|sec| {
                if let Some(b) = closed.get(&sec) {
                    let complete = b.missing.is_empty() && !self.loss(sec);
                    json!({
"second":sec,
"status":if complete{
"final"}else{
"incomplete"},
"complete":complete,
"missing_sources":b.missing,
"coverage_unknown_or_lost":self.loss(sec),
"revision":b.revision})
                } else {
                    let missing: Vec<_> = self
                        .sources
                        .iter()
                        .enumerate()
                        .filter(|(_, s)| s.watermark < (sec + 1) * 1000000)
                        .map(|(i, _)| i)
                        .collect();
                    json!({
"second":sec,
"status":if self.pending.contains_key(&sec){
"provisional"}else{
"pending"},
"complete":false,
"missing_sources":missing,
"coverage_unknown_or_lost":self.loss(sec)})
                }
            })
            .collect();
        Ok(json!({
"incarnation":self.inc,
"cursor":self.event,
"rows":rows.into_iter().map(|((s,
g),
a)|json!([s,
g,
a[0],
a[1],
a[2],
a[3]])).collect::<Vec<_>>(),
"raw_rows":raw_rows,
"aggregate_rows":aggregate_rows,
"provisional_rows":provisional_rows,
"buckets":buckets,
"event_time_complete_is_not_durable":true,
"aggregate_before_second":boundary,
"frontier":self.frontier}))
    }
    fn run_complete(&self) -> bool {
        self.sealed && !self.unknown && self.gaps.is_empty()
            && self.sources.iter().all(|s| s.finished || s.watermark >= self.frontier * 1_000_000)
            && self.closed.iter().all(|(&sec, b)| b.missing.is_empty() && !self.loss(sec))
    }
    fn requested_snapshot(&self, request: &Value) -> Value {
        if request["coverage_only"] == true {
            return json!({"frontier": self.frontier, "sealed": self.sealed, "gaps": self.gaps,
                "unknown_coverage": self.unknown, "run_complete": self.run_complete()});
        }
        self.snapshot()
    }
    fn snapshot(&self) -> Value {
        let requested_start = (self.frontier - 64).max(0);
        let mut window_start = requested_start;
        let mut selected = vec![];
        let mut charge = 0;
        for (&sec, b) in self.closed.range(requested_start..).rev() {
            let groups = self.groups(b);
            let cost = groups.len()
                + groups
                    .values()
                    .map(|s| s.all.len() + s.success.len())
                    .sum::<usize>();
            if charge + cost > MAX_GROUPS {
                window_start = sec + 1;
                break;
            }
            charge += cost;
            selected.push((sec, b, groups));
        }
        selected.reverse();
        let rows: Vec<_> = selected
            .into_iter()
            .flat_map(|(sec, b, groups)| {
                groups.into_iter().map(move |(g, s)| {
                    json!({
"second":sec,
"kind":if self.engine.is_some(){0}else{g/4096},
"sampler":if self.engine.is_some(){g}else{g%4096},
"count":s.count,
"errors":s.errors,
"sum":s.sum[0],
"n":s.n[0],
"min":s.min,
"max":s.max,
"all_histogram":s.all.to_json(),
"success_histogram":s.success.to_json(),
"percentiles":stats::percentiles(&s.success),
"revision":b.revision,
"complete":b.missing.is_empty()&&!self.loss(sec)})
                })
            })
            .collect();
        json!({
"incarnation":self.inc,
"cursor":self.event,
"recovery_contract":if self.uses_receipt_ledger(){
"receipt-ledger-v1"}else{
"checkpoint-gap-v1"},
"generator_receipt_ledger_required":self.uses_receipt_ledger(),
"storage_engine":if self.engine.is_some(){"shared-v3"}else{"legacy-live"},
"block_seconds":self.engine.as_ref().map(|e|e.block_seconds),
"usage":usage(),
"block_buffer_bytes":self.engine.as_ref().map(|e|e.buffered_bytes),
"peak_block_buffer_bytes":self.engine.as_ref().map(|e|e.peak_buffered_bytes),"backlog_bytes":self.engine.as_ref().map(|e|e.backlog_bytes()),
"resume_instruction":"After an incarnation change, send HELLO with source_clock_us on the non-regressing sample-end clock. Discard held batches covered by checkpoint_seq; renumber remaining unacknowledged batches contiguously from checkpoint_seq+1. Do not replay acknowledged payloads.",
"event_time_complete_is_not_durable":true,
"window_start":window_start,
"requested_window_start":requested_start,
"window_limited":window_start!=requested_start,
"checkpoint_seq_semantics":"retained batches plus explicit retired gaps; not a sample count",
"checkpoint_next_generation":self.generation,
"checkpoint_generation":self.previous_checkpoint,
"checkpoint_seq":self.checkpoint_seq,
"sources":self.sources.iter().map(|s|json!({
"epoch":s.epoch,
"seq":s.seq,
"watermark":s.watermark,
"reconciled":s.reconciled,
"retired":s.retired,"finished":s.finished,"last_time":s.last_time})).collect::<Vec<_>>(),
"frontier":self.frontier,
"buckets":self.closed.range(window_start..).map(|(&sec,
b)|json!({
"second":sec,
"revision":b.revision,
"missing":b.missing,
"complete":b.missing.is_empty()&&!self.loss(sec)})).collect::<Vec<_>>(),
"rows":rows,
"pending_records":self.pending.values().sum::<usize>(),
"exposure_bytes":self.exposure,
"oldest_uncheckpointed_ms":self.oldest.map(|t|t.elapsed().as_millis()),
"exposure_bound_exceeded":self.bound_exceeded||self.oldest.is_some_and(|t|t.elapsed().as_millis()>self.setting("hard_age_ms",
60_000) as u128),
"normal_closures":self.normal_closures,
"corrections":self.corrections,
"gaps":self.gaps,
"unknown_coverage":self.unknown,
"sealed":self.sealed,
"run_complete":self.run_complete(),
"halted":self.halted,
"recovered":self.recovered})
    }
    fn tick(&mut self) -> Result<()> {
        self.poll_checkpoint();
        if self.sealed || self.halted {
            return Ok(());
        }
        if self.recovered
            && self.sources.iter().any(|s| !s.reconciled)
            && self.recovery_started.elapsed().as_millis()
                >= self.setting("resume_grace_ms", 10_000) as u128
        {
            for (i, s) in self.sources.iter_mut().enumerate() {
                if !s.reconciled {
                    s.reconciled = true;
                    s.retired = true;
                    if !self
                        .gaps
                        .iter()
                        .any(|g| g["kind"] == "source_did_not_reconcile" && g["source"] == i)
                    {
                        self.gaps.push(json!({
"kind":"source_did_not_reconcile",
"source":i,
"coverage":"unknown"}));
                    }
                }
            }
            self.unknown = true;
            self.notify(-1, "coverage");
            self.checkpoint()?;
        }
        self.advance()?;
        self.bound_exceeded |= self
            .oldest
            .is_some_and(|t| t.elapsed().as_millis() > self.setting("hard_age_ms", 60_000) as u128);
        if !self.checkpoint_paused
            && self.sources.iter().all(|s| s.reconciled)
            && (self.last_checkpoint.elapsed().as_millis()
                >= self.setting("checkpoint_ms", 10_000) as u128
                || self.coalesced_checkpoint_due()
                || self.exposure as u64 >= self.setting("checkpoint_exposure_bytes", u64::MAX))
        {
            self.request_checkpoint()?;
        }
        Ok(())
    }
    fn control(&mut self, path: &str, v: Value) -> Result<Value> {
        if path == "/snapshot" {
            return Ok(self.requested_snapshot(&v));
        }
        if path == "/chart" {
            if self.halted {
                return Err("503 halted".into());
            }
            return self.chart(&v);
        }
        if v["incarnation"] != self.inc {
            return Err("409 stale incarnation; resnapshot".into());
        }
        if path == "/events" {
            let cursor = num(&v, "cursor")?;
            if cursor > self.event
                || self
                    .events
                    .front()
                    .is_some_and(|e| cursor + 1 < e["cursor"].as_u64().unwrap())
            {
                return Err("409 cursor expired; resnapshot".into());
            }
            return Ok(json!({
"incarnation":self.inc,
"cursor":self.event,
"events":self.events.iter().filter(|e|e["cursor"].as_u64().unwrap()>cursor).collect::<Vec<_>>()}));
        }
        if self.halted {
            return Err("503 storage halted; restart required".into());
        }
        if self.sealed {
            return Err("409 sealed; explicit new revision workflow required".into());
        }
        match path {
            "/hello" => {
                let i = num(&v, "source")? as usize;
                let clock = num(&v, "source_clock_us")?;
                if i >= self.sources.len()
                    || num(&v, "epoch")? != self.sources[i].epoch
                    || clock > MAX_SECONDS as u64 * 1_000_000
                    || clock < self.sources[i].watermark as u64
                    || v["clock_contract"] != "sample-end-monotonic-v1"
                {
                    return Err(
                        "409 HELLO needs source epoch and non-regressing sample clock contract"
                            .into(),
                    );
                }
                for g in &mut self.gaps {
                    if g["kind"] == "restart_unknown_tail"
                        && g["source"] == i
                        && g["max_second"].is_null()
                    {
                        g["max_second"] = json!(clock / 1_000_000);
                        g["bound_basis"] = json!("source reconnect sample clock");
                    }
                }
                self.notify(-1, "coverage");
                self.checkpoint()?;
            }
            "/watermark" => {
                let i = num(&v, "source")? as usize;
                let seq = num(&v, "through")?;
                let t = num(&v, "before_us")?;
                let epoch = num(&v, "epoch")?;
                if i >= self.sources.len()
                    || epoch != self.sources[i].epoch
                    || !self.sources[i].reconciled
                    || self.sources[i].retired
                    || seq != self.sources[i].seq
                    || t > MAX_SECONDS as u64 * 1_000_000
                    || t < self.sources[i].watermark as u64
                {
                    return Err("409 invalid or unaccepted barrier".into());
                }
                self.sources[i].watermark = t as i64;
                self.advance()?;
                // A watermark makes 1s results visible immediately. Checkpoint at
                // a complete physical boundary, without flushing a normal partial
                // block merely because the exposure counter crossed a small limit.
                if self.config["aligned_checkpoints"]==true && !self.checkpoint_paused
                    && self.pending.is_empty() && self.sources.iter().all(|s|s.reconciled)
                    && self.engine.as_ref().is_some_and(|e|self.frontier.div_euclid(e.block_seconds)>self.checkpoint_frontier.div_euclid(e.block_seconds)) {
                    self.request_checkpoint()?;
                }
            }
            "/reconcile" => {
                let i = num(&v, "source")? as usize;
                if i >= self.sources.len()
                    || (self.sources[i].reconciled && !self.sources[i].retired)
                    || num(&v, "epoch")? != self.sources[i].epoch
                {
                    return Err("409 reconciliation state/epoch".into());
                }
                let through = num(&v, "accepted_through")?;
                if through > i64::MAX as u64 || through < self.sources[i].seq {
                    return Err("409 receipt behind checkpoint".into());
                }
                let unknown = v["ledger_unknown"].as_bool().unwrap_or(false);
                let lost = v["lost"].as_array().ok_or("400 lost ledger array")?;
                if (!unknown && through - self.sources[i].seq != lost.len() as u64)
                    || (unknown && !lost.is_empty())
                {
                    return Err("409 each lost sequence needs receipt metadata".into());
                }
                let mut gaps = vec![];
                for (offset, r) in lost.iter().enumerate() {
                    if num(r, "seq")? != self.sources[i].seq + offset as u64 + 1 {
                        return Err("409 lost ledger sequence".into());
                    }
                    let count = num(r, "count")?;
                    let min = num(r, "min_second")?;
                    let max = num(r, "max_second")?;
                    if count == 0
                        || min > max
                        || max >= MAX_SECONDS as u64
                        || min < (self.sources[i].watermark / 1_000_000) as u64
                    {
                        return Err("400 lost ledger bounds".into());
                    }
                    gaps.push(json!({
"kind":"accepted_but_lost",
"source":i,
"seq":r["seq"],
"count":count,
"min_second":min,
"max_second":max,
"bounds_are_conservative":true}));
                }
                if unknown {
                    gaps.push(json!({
"kind":"unknown_receipt_coverage",
"source":i,
"from":self.sources[i].seq+1,
"through":through}));
                }
                self.gaps.extend(gaps);
                self.unknown |= unknown;
                self.sources[i].seq = through;
                self.sources[i].reconciled = true;
                self.sources[i].retired = false;
                self.notify(-1, "coverage");
                if self.sources.iter().all(|s| s.reconciled) {
                    self.checkpoint()?;
                }
            }
            "/checkpoint" => {
                if self.sources.iter().any(|s| !s.reconciled) {
                    return Err("409 reconcile all sources".into());
                }
                self.checkpoint()?;
            }
            "/seal" => {
                let end = num(&v, "before_us")?;
                let incomplete = v["allow_incomplete"].as_bool() == Some(true);
                self.advance()?;
                if end > MAX_SECONDS as u64 * 1_000_000
                    || end % 1_000_000 != 0
                    || end / 1_000_000 != self.frontier as u64
                    || self.sources.iter().any(|s| !s.reconciled)
                    || !self.pending.is_empty()
                {
                    return Err("409 end must match closed frontier with no pending rows".into());
                }
                if !incomplete
                    && (self.unknown
                        || !self.gaps.is_empty()
                        || self
                            .sources
                            .iter()
                            .any(|s| !s.finished && s.watermark < end as i64)
                        || self
                            .closed
                            .iter()
                            .any(|(&sec, b)| !b.missing.is_empty() || self.loss(sec)))
                {
                    return Err("409 incomplete run requires explicit allow_incomplete".into());
                }
                for g in &mut self.gaps {
                    if g["kind"] == "restart_unknown_tail" && g["max_second"].is_null() {
                        g["max_second"] = json!((end / 1_000_000).saturating_sub(1));
                        g["bound_basis"] = json!("sealed run domain; source did not reconnect");
                    }
                }
                self.sealed = true;
                self.checkpoint()?;
            }
            "/fault" if std::env::var("BT_LIVE_FAULTS").as_deref() == Ok("1") => {
                self.fault = v["point"].as_str().map(str::to_string);
                self.checkpoint_paused = v["pause_checkpoint"].as_bool().unwrap_or(false);
            }
            _ => return Err("404 operation".into()),
        }
        if v["compact"].as_bool() == Some(true) {
            return Ok(
                json!({"incarnation":self.inc,"frontier":self.frontier,"checkpoint_seq":self.checkpoint_seq}),
            );
        }
        Ok(self.snapshot())
    }
}
const CLEAN_SHUTDOWN: &str = "clean-shutdown.json";
mod bundle;
mod monitoring;
mod metric_charts;
mod history_metrics;
mod full;
mod persistence;
mod read;
mod sealed_summary;
mod retained;
mod transaction_summary;
mod run_peaks;
mod window_statistics;
mod request_totals;
mod chart_aggregates;
mod sampler_response;
mod service;
#[cfg(feature = "experiments")]
#[path = "../../experiments/live_transport.rs"]
mod transport;

#[cfg(test)]
mod tests;

#[cfg(unix)]
pub fn service(a: &[String]) {
    service::main(a);
}

#[cfg(feature = "experiments")]
pub fn main(a: &[String]) {
    transport::main(a);
}

pub(super) fn inspect_full(root: &Path) -> Value {
    let config = storage::live::sealed_config(root);
    let s = State::restore(root, config).expect("invalid copied full-schema bundle");
    s.verify_full()
}

mod error_groups;

mod transaction_analysis;

mod optimize;
mod trim;
pub(super) fn optimize(a:&[String]) {optimize::run(a);}

mod operations;

pub fn service_probe() {operations::probe();}

mod request_analysis;

#[cfg(feature = "histogram-bench")]
pub(crate) mod histogram_bench;

#[cfg(feature = "histogram-bench")]
pub(crate) mod histogram_cardinality;

pub use service::{Embedded, RequestTiming};

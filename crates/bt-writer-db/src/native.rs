//! Build typed requests directly on workers. Auxiliary values keep the storage
//! schema's binary cell representation without a COPY or multipart envelope.
use super::*;
use bt_ingest::{Batch as Typed, Request, Series};
use std::collections::{HashMap, hash_map::RandomState};
use std::hash::BuildHasher;

// Only writers in this process share its CPU allowance. Each writer owns
// independent source tokens, even if several are replaying the same run.
static ACTIVE_WRITERS: AtomicUsize = AtomicUsize::new(0);

pub(super) fn core_limit() -> usize {
    std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(4)
}

pub(super) fn plain_requested() -> Result<bool, String> {
    match std::env::var("BT_DB_NATIVE_COMPRESSION") {
        Err(std::env::VarError::NotPresent) => Ok(false),
        Ok(v) if v == "on" => Ok(false),
        Ok(v) if v == "off" => Ok(true),
        _ => Err("BT_DB_NATIVE_COMPRESSION must be on or off".into()),
    }
}

pub(super) fn fixed_width() -> Result<Option<usize>, String> {
    match std::env::var("BT_DB_WRITER_LANES") {
        Err(std::env::VarError::NotPresent) => Ok(None),
        Ok(v) if v == "auto" => Ok(None),
        Ok(v) if matches!(v.as_str(), "1" | "2" | "3" | "4") => {
            Ok(Some(usize::from(v.as_bytes()[0] - b'0')))
        }
        _ => Err("BT_DB_WRITER_LANES must be auto or 1 through 4".into()),
    }
}

pub(super) struct Parallelism {
    sources: usize,
    cores: usize,
    fixed: Option<usize>,
}
impl Parallelism {
    pub(super) fn new(sources: usize, fixed: Option<usize>) -> Self {
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        ACTIVE_WRITERS.fetch_add(1, Ordering::Relaxed);
        Self {
            sources,
            cores,
            fixed,
        }
    }
    pub(super) fn width(&self, queued: usize, control: &feedback::Control) -> usize {
        let writers = ACTIVE_WRITERS.load(Ordering::Relaxed);
        if !control.probing && self.fixed.is_none() {
            return choose_width(
                self.sources.min(control.cap(self.sources)),
                self.cores,
                writers,
                queued,
                None,
            );
        }
        let width = choose_width(self.sources, self.cores, writers, queued, self.fixed);
        if self.fixed.is_some() {
            return width;
        }
        let ceiling = choose_width(self.sources, self.cores, writers, usize::MAX, None);
        width.min(control.cap(ceiling))
    }
}
impl Drop for Parallelism {
    fn drop(&mut self) {
        ACTIVE_WRITERS.fetch_sub(1, Ordering::Relaxed);
    }
}

// One lane per batch budget of outstanding work. Only drain handoffs
// already in the queue, so sparse traffic keeps the normal flush deadline.
fn choose_width(
    sources: usize,
    cores: usize,
    writers: usize,
    queued: usize,
    fixed: Option<usize>,
) -> usize {
    let share = cores.div_ceil(writers.max(1));
    let demand = queued.div_ceil(MAX_BATCH_BYTES);
    fixed.unwrap_or_else(|| share.min(demand)).clamp(1, sources)
}

#[derive(Default)]
pub(super) struct Pending {
    ready: Vec<(Typed, usize)>,
    batch: Typed,
    series: HashMap<u64, Vec<u32>>,
    tag_sets: HashMap<u64, Vec<u32>>,
    // Exact-series hints for immutable prepared requests. The owned Arc prevents
    // allocator address reuse and metadata-bearing requests never enter the cache.
    recent_labels: Vec<Option<(Arc<bt_sink::Labels>, u32)>>,
    keys: RandomState,
    // Speculative series indices for common sampler names. Only an exact
    // comparison can hit, so the hint never needs to own worker strings.
    recent: [u32; 32],
    used: usize,
    queued: usize,
    rows: usize,
}
impl Pending {
    pub(super) fn group_count(&self) -> usize {
        self.ready.len() + usize::from(self.used != 0)
    }
    pub(super) fn charge(&self) -> usize {
        // The channel owns the worker buffers until the pump drains them.
        // Count unused vector space and the worker's series lookup too.
        fn spare<T>(v: &Vec<T>) -> usize {
            (v.capacity() - v.len()) * std::mem::size_of::<T>()
        }
        fn extra(b: &Typed) -> usize {
            spare(&b.requests)
                + spare(&b.series)
                + b.tables.capacity() * std::mem::size_of::<(String, Vec<bt_ingest::Row>)>()
                + b.tables
                    .iter()
                    .map(|(k, rows)| k.capacity() + spare(rows))
                    .sum::<usize>()
        }
        self.queued
            + self.used
            + std::mem::size_of::<Self>()
            + self.recent_labels.capacity()
                * std::mem::size_of::<Option<(Arc<bt_sink::Labels>, u32)>>()
            + extra(&self.batch)
            + self.ready.capacity() * std::mem::size_of::<(Typed, usize)>()
            + self.ready.iter().map(|(b, _)| extra(b)).sum::<usize>()
            + self.series.capacity() * 2 * std::mem::size_of::<(u64, Vec<u32>)>()
            + self
                .series
                .values()
                .map(|ids| ids.capacity() * 4)
                .sum::<usize>()
    }
    fn close(&mut self) {
        if self.used > 0 {
            self.ready
                .push((std::mem::take(&mut self.batch), self.used));
            self.queued += std::mem::take(&mut self.used);
            self.series.clear();
            self.tag_sets.clear();
            self.recent_labels.clear();
        }
    }
    fn request_series(&mut self, run: &[u8], location: &[u8], r: &RequestRow, tag_set: u32) -> u32 {
        let size = std::mem::size_of::<Request>();
        if self.used + size > MAX_BATCH_BYTES {
            self.close();
        }
        let key = (r.name, r.transaction, r.ok, r.code);
        let matches = |s: &Series| {
            s.tag_set == tag_set
                && (
                    s.sampler.as_str(),
                    s.transaction.as_deref(),
                    s.success,
                    s.code.as_str(),
                ) == key
        };
        // Most worker batches reuse a small sampler set. Use the name suffix
        // and length to pick a hint, falling back to the keyed map on a miss.
        // Old hints after a batch rotation are harmless because we check both
        // the index and the entire series key against the current batch.
        let suffix = match r.name.as_bytes() {
            [.., a, b] => usize::from(*a) * 11 + usize::from(*b),
            [a] => usize::from(*a),
            [] => 0,
        };
        let slot = (suffix ^ r.name.len()) % self.recent.len();
        let hint = self.recent[slot];
        if self.batch.series.get(hint as usize).is_some_and(matches) {
            return hint;
        }
        let hash = if tag_set == 0 {
            self.keys.hash_one(key)
        } else {
            self.keys.hash_one((key, tag_set))
        };
        if let Some(id) = self.series.get(&hash).and_then(|ids| {
            ids.iter()
                .copied()
                .find(|i| matches(&self.batch.series[*i as usize]))
        }) {
            self.recent[slot] = id;
            return id;
        }
        let cost = std::mem::size_of::<Series>()
            + run.len()
            + location.len()
            + r.name.len()
            + r.transaction.map_or(0, str::len)
            + r.code.len();
        if self.used + size + cost > MAX_BATCH_BYTES {
            self.close();
        }
        let idx = self.batch.series.len() as u32;
        self.series.entry(hash).or_default().push(idx);
        self.batch.series.push(Series {
            run_id: std::str::from_utf8(run).unwrap().to_owned(),
            location: std::str::from_utf8(location).unwrap().to_owned(),
            sampler: r.name.into(),
            transaction: r.transaction.map(str::to_owned),
            success: r.ok,
            code: r.code.into(),
            tag_set,
        });
        self.used += cost;
        self.recent[slot] = idx;
        idx
    }
    pub(super) fn request(
        &mut self,
        run: &[u8],
        location: &[u8],
        time: i64,
        r: &RequestRow,
        precision: TimestampPrecision,
    ) {
        let size = std::mem::size_of::<Request>();
        let id = self.request_series(run, location, r, 0);
        self.push_request(id, time, r, precision, size);
    }

    pub(super) fn tagged_request(
        &mut self,
        run: &[u8],
        location: &[u8],
        time: i64,
        r: &RequestRow,
        precision: TimestampPrecision,
        labels: &Arc<bt_sink::Labels>,
    ) {
        fn charge(set: &bt_ingest::TagSet) -> usize {
            std::mem::size_of::<bt_ingest::TagSet>()
                + set
                    .iter()
                    .map(|(k, v)| 48 + k.len() + v.len())
                    .sum::<usize>()
        }
        let size = std::mem::size_of::<Request>();
        // A direct-mapped hint thrashes if two frequently used labels collide.
        // Leave three slots of padding so a short linear probe never wraps.
        const PROBES: usize = 4;
        const SLOTS: usize = 509;
        let home = (Arc::as_ptr(labels) as usize >> 4) % SLOTS;
        let mut slot = home;
        if !self.recent_labels.is_empty() && self.used + size <= MAX_BATCH_BYTES {
            for i in home..home + PROBES {
                let Some((l, id)) = &self.recent_labels[i] else {
                    slot = i;
                    break;
                };
                if Arc::ptr_eq(l, labels) {
                    let s = &self.batch.series[*id as usize];
                    if (
                        s.sampler.as_str(),
                        s.transaction.as_deref(),
                        s.success,
                        s.code.as_str(),
                    ) == (r.name, r.transaction, r.ok, r.code)
                    {
                        return self.push_request(*id, time, r, precision, size);
                    }
                }
            }
        }
        // Reserve room for a possible new series before interning batch-local IDs.
        let reserve = size
            + std::mem::size_of::<Series>()
            + run.len()
            + location.len()
            + r.name.len()
            + r.transaction.map_or(0, str::len)
            + r.code.len();
        let metadata = if labels.metadata.is_empty() {
            0
        } else {
            charge(&labels.metadata) + 8
        };
        let id = {
            if self.used + reserve + metadata + charge(&labels.tags) + 64 > MAX_BATCH_BYTES {
                self.close();
            }
            if labels.tags.is_empty() {
                0
            } else {
                let hash = self.keys.hash_one(&labels.tags);
                let ids = self.tag_sets.entry(hash).or_default();
                ids.iter()
                    .copied()
                    .find(|&id| self.batch.tag_sets[id as usize - 1] == labels.tags)
                    .unwrap_or_else(|| {
                        self.batch.tag_sets.push(labels.tags.clone());
                        self.used += charge(&labels.tags) + 64;
                        let id = self.batch.tag_sets.len() as u32;
                        ids.push(id);
                        id
                    })
            }
        };
        let series = self.request_series(run, location, r, id);
        if metadata != 0 {
            self.batch
                .metadata
                .push((self.batch.requests.len() as u32, labels.metadata.clone()));
            self.used += metadata;
        } else {
            if self.recent_labels.is_empty() {
                self.recent_labels.resize(SLOTS + PROBES - 1, None);
                slot = home;
            }
            self.recent_labels[slot] = Some((labels.clone(), series));
        }
        self.push_request(series, time, r, precision, size);
    }

    fn push_request(
        &mut self,
        id: u32,
        time: i64,
        r: &RequestRow,
        precision: TimestampPrecision,
        size: usize,
    ) {
        self.batch.requests.push(Request {
            series: id,
            time,
            sent: r.sent.min(i32::MAX as u64) as i32,
            received: r.received.min(i32::MAX as u64) as i32,
            connect: r.connect.map(millis),
            latency: millis(r.latency),
            elapsed: precision.elapsed_ms(r.elapsed),
        });
        self.used += size;
        self.rows += 1;
    }
    fn aux(&mut self, name: &str, row: bt_ingest::Row) {
        let size = std::mem::size_of::<bt_ingest::Row>()
            + row.capacity() * std::mem::size_of::<Option<Vec<u8>>>()
            + row.iter().flatten().map(Vec::capacity).sum::<usize>();
        if self.used + size > MAX_BATCH_BYTES {
            self.close()
        }
        self.used += size;
        let tables = &mut self.batch.tables;
        if let Some((_, rows)) = tables.iter_mut().find(|(t, _)| t == name) {
            rows.push(row)
        } else {
            tables.push((name.into(), vec![row]))
        }
    }
    pub(super) fn merge(&mut self, mut other: Self) -> u64 {
        let rows = other.rows;
        other.close();
        for (mut b, bytes) in other.ready {
            if self.used + bytes > MAX_BATCH_BYTES {
                self.close();
            }
            if self.used == 0 {
                self.batch = b
            } else {
                let base = self.batch.series.len() as u32;
                for r in &mut b.requests {
                    r.series += base;
                }
                let tag_base = self.batch.tag_sets.len() as u32;
                if tag_base != 0 {
                    for s in &mut b.series {
                        if s.tag_set != 0 {
                            s.tag_set += tag_base;
                        }
                    }
                }
                self.batch.tag_sets.append(&mut b.tag_sets);
                let request_base = self.batch.requests.len() as u32;
                for (idx, _) in &mut b.metadata {
                    *idx += request_base;
                }
                self.batch.metadata.append(&mut b.metadata);
                self.batch.requests.append(&mut b.requests);
                self.batch.series.append(&mut b.series);
                for (name, mut rows) in b.tables {
                    if let Some((_, dst)) = self.batch.tables.iter_mut().find(|(t, _)| *t == name) {
                        dst.append(&mut rows)
                    } else {
                        self.batch.tables.push((name, rows))
                    }
                }
            }
            self.used += bytes;
        }
        rows as u64
    }
    pub(super) fn take(&mut self) -> Vec<Typed> {
        self.close();
        self.queued = 0;
        std::mem::take(&mut self.ready)
            .into_iter()
            .map(|(b, _)| b)
            .collect()
    }
}

pub(super) enum Fields<'a> {
    Copy(&'a mut Vec<u8>),
    Native(&'a mut Pending, &'static str, bt_ingest::Row),
}
impl<'a> Fields<'a> {
    pub(super) fn new(
        dst: &'a mut Vec<u8>,
        p: Option<&'a mut Pending>,
        name: &'static str,
        width: i16,
    ) -> Self {
        if let Some(p) = p {
            Self::Native(p, name, Vec::with_capacity(width as usize))
        } else {
            dst.extend_from_slice(&width.to_be_bytes());
            Self::Copy(dst)
        }
    }
}
impl Drop for Fields<'_> {
    fn drop(&mut self) {
        if let Self::Native(p, name, row) = self {
            p.aux(name, std::mem::take(row))
        }
    }
}
pub(super) trait Cell {
    fn cell(&mut self, v: Option<&[u8]>);
}
impl Cell for Vec<u8> {
    fn cell(&mut self, v: Option<&[u8]>) {
        self.extend_from_slice(&v.map_or(-1, |b| b.len() as i32).to_be_bytes());
        if let Some(b) = v {
            self.extend_from_slice(b);
        }
    }
}
impl Cell for Fields<'_> {
    fn cell(&mut self, v: Option<&[u8]>) {
        match self {
            Self::Copy(b) => b.cell(v),
            Self::Native(_, _, r) => r.push(v.map(<[u8]>::to_vec)),
        }
    }
}

// Merged worker dictionaries can repeat entries. Check actual distinct
// sets only on unusually dense batches and stop once the warning is certain.
fn high_cardinality(batch: &Typed) -> bool {
    if batch.tag_sets.len() < 128 || batch.tag_sets.len() * 2 < batch.requests.len() {
        return false;
    }
    let mut distinct = std::collections::HashSet::with_capacity(128);
    for set in &batch.tag_sets {
        distinct.insert(set);
        if distinct.len() >= 128 {
            return true;
        }
    }
    false
}

impl Lane {
    fn send_native(
        &mut self,
        groups: Vec<Typed>,
        watermark: Option<i64>,
        final_flush: bool,
        encoder: &mut bt_ingest::Encoder,
    ) -> Result<(), String> {
        let watermark = watermark.filter(|w| *w > self.watermark);
        if groups.is_empty()
            && let Some(w) = watermark
        {
            // Remote coverage closes whole seconds. Keep the FIFO completion
            // for this flush, but defer subsecond idle updates until the next
            // boundary, payload or final flush. Only an ACK moves self.watermark.
            if self.config.uses_wire()
                && !final_flush
                && w.div_euclid(1_000_000) == self.watermark.div_euclid(1_000_000)
            {
                return Ok(());
            }
            return self.advance(w);
        }
        let count = groups.len();
        for (i, batch) in groups.into_iter().enumerate() {
            if batch.content_type() == bt_ingest::CONTENT_TYPE_V2 && !self.native_v2 {
                return Err("The database did not negotiate native_v2 for request tags".into());
            }
            if batch.tag_sets.len() >= 128
                && !self.state.warned_tag_count.load(Ordering::Relaxed)
                && high_cardinality(&batch)
                && !self.state.warned_tag_count.swap(true, Ordering::Relaxed)
            {
                super::eprintln!(
                    "BREAKTEST_DB_WARNING High tag cardinality in a request batch. Move unique identifiers into metadata."
                );
            }
            let seq = self.sequence + 1;
            let barrier = if i + 1 == count { watermark } else { None };
            if !self.config.uses_wire() && self.replay.is_none() {
                self.deliver(
                    "/ingest/batch",
                    b"",
                    batch.content_type(),
                    seq,
                    barrier,
                    Some(&batch),
                    0,
                )?;
            } else {
                let body = if self.native_plain {
                    encoder.encode_plain(&batch)?
                } else {
                    encoder.encode(&batch)?
                };
                self.deliver(
                    "/ingest/batch",
                    body,
                    batch.content_type(),
                    seq,
                    barrier,
                    None,
                    batch.requests.len() as u64,
                )?;
                self.totals.wire_bytes += body.len() as u64;
            }
            self.totals.batches += 1;
        }
        Ok(())
    }
}
// One persistent worker owns each ordered source until all its work drains.
// At most one extra handoff can wait behind a request in flight per source.
// Queue bytes remain charged until the last lane acknowledges a flush.
struct Completion {
    remaining: AtomicUsize,
    width: usize,
    rows: usize,
    bytes: usize,
    through: Option<i64>,
}

struct Job {
    groups: Vec<Typed>,
    watermark: Option<i64>,
    final_flush: bool,
    completion: Arc<Completion>,
}

pub(super) struct Pipeline(Vec<std::sync::mpsc::SyncSender<Job>>);

impl Pipeline {
    pub(super) fn run<T>(
        lanes: &mut [Lane],
        submit: impl FnOnce(Self) -> Result<T, String>,
    ) -> Result<T, String> {
        std::thread::scope(|scope| {
            let mut workers = Vec::new();
            let mut senders = Vec::new();
            for lane in lanes {
                let (tx, rx) = std::sync::mpsc::sync_channel::<Job>(1);
                senders.push(tx);
                workers.push(scope.spawn(move || {
                    let mut encoder = bt_ingest::Encoder::default();
                    for job in rx {
                        if let Some(reason) = lane.state.failure.lock().unwrap().clone() {
                            return Err(reason);
                        }
                        if let Err(e) = lane.send_native(
                            job.groups,
                            job.watermark,
                            job.final_flush,
                            &mut encoder,
                        ) {
                            lane.state.fail(&e);
                            return Err(e);
                        }
                        // Even idle lanes receive a FIFO marker. Thus no later
                        // flush can complete before this flush is acknowledged.
                        let ack = job.completion;
                        if ack.remaining.fetch_sub(1, Ordering::AcqRel) == 1 {
                            lane.state.feedback.completed(ack.width, ack.rows);
                            lane.state.queued.fetch_sub(ack.bytes, Ordering::Relaxed);
                            if let (Some(local), Some(t)) = (&lane.config.local, ack.through) {
                                local.committed(t);
                            }
                        }
                    }
                    Ok(())
                }));
            }
            // Dropping the pipeline closes every FIFO, including on early errors.
            let result = submit(Self(senders));
            for worker in workers {
                worker.join().map_err(|_| "native writer lane panicked")??;
            }
            result
        })
    }

    pub(super) fn enqueue(
        &self,
        width: usize,
        groups: Vec<Typed>,
        watermark: Option<i64>,
        through: Option<i64>,
        bytes: usize,
        final_flush: bool,
    ) -> Result<(), String> {
        let mut assigned: Vec<Vec<Typed>> = (0..self.0.len()).map(|_| vec![]).collect();
        // Keep payloads on the active prefix. Rotating across idle sources
        // would exceed a reduced width when successive flushes overlap.
        let rows = groups.iter().map(|batch| batch.requests.len()).sum();
        for (i, b) in groups.into_iter().enumerate() {
            assigned[i % width].push(b);
        }
        let completion = Arc::new(Completion {
            remaining: AtomicUsize::new(self.0.len()),
            width,
            rows,
            bytes,
            through,
        });
        for (tx, groups) in self.0.iter().zip(assigned) {
            tx.send(Job {
                groups,
                watermark,
                final_flush,
                completion: completion.clone(),
            })
            .map_err(|_| "native writer lane closed")?;
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> RequestRow<'static> {
        RequestRow {
            end: UNIX_EPOCH,
            transaction: Some("purchase"),
            name: "checkout",
            ok: true,
            sent: 160,
            received: 388,
            code: "200",
            connect: None,
            latency: Duration::ZERO,
            elapsed: Duration::from_millis(17),
        }
    }
    fn labels(device: &str) -> Arc<bt_sink::Labels> {
        Arc::new(bt_sink::Labels {
            tags: vec![
                ("device".into(), device.into()),
                ("service".into(), "shop".into()),
            ],
            metadata: vec![],
        })
    }
    #[test]
    fn warning_deduplicates_worker_sets_and_skips_recurring_dimensions() {
        let mut batch = Typed::default();
        batch.requests.resize(256, Request::default());
        batch.tag_sets = vec![labels("phone").tags.clone(); 128];
        assert!(!high_cardinality(&batch));
        batch.tag_sets = (0..128)
            .map(|i| labels(&i.to_string()).tags.clone())
            .collect();
        assert!(high_cardinality(&batch));
        batch.requests.resize(1000, Request::default());
        assert!(!high_cardinality(&batch));
    }

    #[test]
    fn tags_survive_rotation_and_worker_merge() {
        let row = fixture();
        let mut p = Pending::default();
        for device in ["desktop", "mobile"] {
            let mut worker = Pending::default();
            let set = labels(device);
            let meta = Arc::new(bt_sink::Labels {
                tags: set.tags.clone(),
                metadata: vec![("trace".into(), device.into())],
            });
            worker.request(b"r", b"x", 0, &row, TimestampPrecision::default());
            for l in [&set, &meta, &set] {
                worker.tagged_request(b"r", b"x", 1, &row, TimestampPrecision::default(), l);
            }
            assert_eq!(worker.batch.series.len(), 2);
            p.merge(worker);
        }
        let b = &p.batch;
        assert_eq!(b.metadata[0].0, 2);
        assert_eq!(b.metadata[1].0, 6);
        assert_eq!(
            b.series.iter().map(|s| s.tag_set).collect::<Vec<_>>(),
            [0, 1, 0, 2]
        );
        assert_eq!(
            bt_ingest::decode(&bt_ingest::encode(b).unwrap()).unwrap(),
            *b
        );
        p.used = MAX_BATCH_BYTES;
        p.tagged_request(
            b"r",
            b"x",
            2,
            &row,
            TimestampPrecision::default(),
            &labels("tablet"),
        );
        assert_eq!(p.batch.series[0].tag_set, 1);
        assert_eq!(p.batch.tag_sets[0][0].1, "tablet");
    }

    #[test]
    fn colliding_hints_check_the_whole_series_across_batch_boundaries() {
        let mut p = Pending::default();
        let mut row = fixture();
        let set = labels("phone");
        // Every variant shares one label pointer, forcing the same home slot.
        for _ in 0..2 {
            for (name, transaction, ok, code) in [
                ("checkout", Some("purchase"), true, "200"),
                ("checkout", Some("purchase"), true, "201"),
                ("checkout", Some("purchase"), false, "200"),
                ("checkout", None, true, "200"),
                ("login", Some("purchase"), true, "200"),
                ("checkout", Some("purchase"), true, "200"),
            ] {
                row.name = name;
                row.transaction = transaction;
                row.ok = ok;
                row.code = code;
                p.tagged_request(b"r", b"x", 0, &row, TimestampPrecision::default(), &set);
            }
            assert_eq!(p.batch.tag_sets.len(), 1);
            assert_eq!(p.batch.series.len(), 5);
            assert_eq!(
                p.batch
                    .requests
                    .iter()
                    .map(|r| r.series)
                    .collect::<Vec<_>>(),
                [0, 1, 2, 3, 4, 0]
            );
            p.used = MAX_BATCH_BYTES;
        }
    }

    /// Measures worker collection including batch-local series lookup. No wire or database.
    #[test]
    #[ignore = "manual release benchmark"]
    fn bench_tag_collection() {
        const N: i64 = 2_000_000;
        let row = fixture();
        let sets: Vec<_> = (0..100).map(|i| labels(&i.to_string())).collect();
        let mut times = [Vec::new(), Vec::new(), Vec::new()];
        for round in 0..9 {
            for j in 0..3 {
                let mode = (round + j) % 3;
                let start = std::time::Instant::now();
                let mut p = Pending::default();
                for i in 0..N {
                    let r = std::hint::black_box(&row);
                    if mode == 0 {
                        p.request(b"r", b"x", i, r, TimestampPrecision::default());
                    } else {
                        p.tagged_request(
                            b"r",
                            b"x",
                            i,
                            r,
                            TimestampPrecision::default(),
                            &sets[if mode == 1 { 0 } else { (i % 100) as usize }],
                        );
                    }
                    if !p.ready.is_empty() {
                        std::hint::black_box(p.ready.pop());
                    }
                }
                std::hint::black_box(&p);
                times[mode].push(start.elapsed().as_nanos());
            }
        }
        for (case, mut v) in ["untagged", "static", "100 rotating"]
            .into_iter()
            .zip(times)
        {
            v.sort_unstable();
            println!("{case} median {:.2} ns/row", v[4] as f64 / N as f64);
        }
    }

    #[test]
    fn adaptive_width_tracks_backlog_and_shared_cpu_budget() {
        let width = |queued| choose_width(4, 14, 1, queued, None);
        assert_eq!(width(0), 1);
        assert_eq!(width(MAX_BATCH_BYTES), 1);
        assert_eq!(width(MAX_BATCH_BYTES + 1), 2);
        assert_eq!(width(usize::MAX), 4);
        assert_eq!(width(1), 1);
        assert_eq!(choose_width(4, 14, 8, usize::MAX, None), 2);
        assert_eq!(choose_width(4, 1, 8, usize::MAX, None), 1);
        assert_eq!(choose_width(2, 14, 1, usize::MAX, None), 2);
        assert_eq!(choose_width(4, 1, 1, 1, Some(3)), 3);
        assert_eq!(choose_width(2, 14, 1, 1, Some(4)), 2);
    }
    #[test]
    fn series_hints_verify_all_dimensions_and_batch_boundaries() {
        let mut p = Pending::default();
        let mut row = RequestRow {
            end: UNIX_EPOCH,
            transaction: None,
            name: "add",
            ok: true,
            sent: 0,
            received: 0,
            code: "200",
            connect: None,
            latency: Duration::ZERO,
            elapsed: Duration::ZERO,
        };
        for (name, transaction, ok, code) in [
            ("add", None, true, "200"),
            ("odd", None, true, "200"),
            ("add", Some(""), true, "200"),
            ("add", None, false, "200"),
            ("add", None, true, "201"),
            ("add", None, true, "200"),
            ("add", None, true, "200"),
        ] {
            row.name = name;
            row.transaction = transaction;
            row.ok = ok;
            row.code = code;
            p.request(b"r", b"x", 0, &row, TimestampPrecision::default());
        }
        assert_eq!(
            p.batch
                .requests
                .iter()
                .map(|r| r.series)
                .collect::<Vec<_>>(),
            [0, 1, 2, 3, 4, 0, 0]
        );
        p.used = MAX_BATCH_BYTES;
        p.request(b"r", b"x", 0, &row, TimestampPrecision::default());
        assert_eq!(p.ready.len(), 1);
        assert_eq!(p.batch.series.len(), 1);
        assert_eq!(p.batch.requests[0].series, 0);
    }

    #[test]
    fn merged_workers_keep_series_and_batch_sizes() {
        let mut pending = Pending::default();
        for name in ["login", "checkout"] {
            let mut worker = Pending::default();
            let row = RequestRow {
                end: SystemTime::now(),
                transaction: Some("Buy"),
                name,
                ok: true,
                sent: 120,
                received: 2048,
                code: "200",
                connect: None,
                latency: Duration::from_millis(12),
                elapsed: Duration::from_millis(15),
            };
            for t in 1..=2 {
                worker.request(b"run", b"ams", t, &row, TimestampPrecision::default());
            }
            assert_eq!(worker.batch.series.len(), 1);
            assert_eq!(pending.merge(worker), 2);
        }
        assert_eq!(
            pending
                .batch
                .requests
                .iter()
                .map(|r| r.series)
                .collect::<Vec<_>>(),
            [0, 0, 1, 1]
        );
        assert_eq!(pending.batch.series[1].sampler, "checkout");
        let mut worker = Pending::default();
        worker.aux("a", vec![None, Some(vec![1; MAX_BATCH_BYTES])]);
        worker.aux("a", vec![Some(vec![])]);
        let total = pending.used + worker.queued + worker.used;
        pending.merge(worker);
        assert_eq!(pending.used + pending.queued, total);
        let batches = pending.take();
        assert_eq!(batches.len(), 3);
        assert_eq!(batches[1].tables[0].1[0][0], None);
        assert_eq!(batches[2].tables[0].1[0][0], Some(vec![]));
        assert!(pending.take().is_empty());
    }
}

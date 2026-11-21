//! Incremental publication of the shared column streams. Payloads are never rewritten.
//! A checkpoint syncs appended extents and publishes an immutable compressed delta.
//! A bounded stream/time index avoids re-reading checkpoint metadata per query.
use super::*;
use std::io::{Seek, SeekFrom};

pub(crate) const BLOCK_SECONDS: [i64; 4] = [1, 5, 10, 300];

// Metadata only: never cache decoded samples. Beyond the cap, retain the
// streaming reader, so endurance runs cannot grow this index without bound.
const INDEX_BUDGET: usize = 4 * 1024 * 1024;
struct ReadBlock { file: std::sync::Arc<str>, offset: u64, length: u64, min: i64, max: i64 }
#[derive(Default)]
struct ReadIndex { streams: BTreeMap<String, Vec<ReadBlock>>, filenames: BTreeMap<String,std::sync::Arc<str>>, bytes: usize, overflow: bool }
impl ReadIndex {
    fn extend(&mut self, blocks: &[Value]) {
        if self.overflow { return; }
        for b in blocks {
            let file=b["file"].as_str().unwrap();
            let stream=b["stream"].as_str().unwrap();
            // Vec capacity grows geometrically: charge twice the compact entry
            // size. Intern each filename once, charging both its map key and Arc
            // allocation plus conservative map/allocator overhead. No raw cache.
            self.bytes += 2*std::mem::size_of::<ReadBlock>();
            if !self.filenames.contains_key(file) {self.bytes+=256+file.len()*2;}
            if !self.streams.contains_key(stream) {self.bytes+=256+stream.len()*2;}
            if self.bytes > INDEX_BUDGET {
                self.streams.clear(); self.filenames.clear(); self.overflow=true; return;
            }
            let shared=self.filenames.entry(file.into()).or_insert_with(||std::sync::Arc::from(file)).clone();
            self.streams.entry(stream.into()).or_default().push(ReadBlock {
                file:shared,offset:b["offset"].as_u64().unwrap(),length:b["length"].as_u64().unwrap(),
                min:b["min_time"].as_i64().unwrap_or(i64::MIN),max:b["max_time"].as_i64().unwrap_or(i64::MAX),
            });
        }
    }
}
// Fixed-width canonical request fields: avoid a heap allocation for every cell
// while a physical block is being assembled. Disk encoding/schema is unchanged.
#[derive(Clone, Copy)]
pub(crate) struct PackedRaw { pub(crate) time:i64, pub(crate) series:i32, values:[Option<i32>;5] }
impl PackedRaw {
    pub(super) fn value(&self,col:usize)->Option<i64> {match col {0=>Some(self.time),1=>Some(self.series as i64),_=>self.values[col-2].map(i64::from)}}
    pub(crate) fn full_row(&self,key:&Row)->Row {
        vec![i64cell(self.time),key[5].clone(),key[4].clone(),key[1].clone(),key[0].clone(),key[2].clone(),self.values[0].and_then(i32cell),self.values[1].and_then(i32cell),key[3].clone(),self.values[2].and_then(i32cell),self.values[3].and_then(i32cell),self.values[4].and_then(i32cell)]
    }
    pub(crate) fn response(&self)->Option<i32> {self.values[4]}
    pub(crate) fn from_borrowed(r:&[Option<&[u8]>],series:i32)->Self {Self {time:i64::from_be_bytes(r[0].unwrap().try_into().unwrap()),series,values:[6,7,9,10,11].map(|i|r[i].map(i32v))}}
    pub(crate) fn from_full(r:&Row,series:i32)->Self {Self {time:int64(&r[0]),series,values:[6,7,9,10,11].map(|i|r[i].as_ref().map(|v|i32v(v)))}}
    pub(crate) fn from_row(r:&Row)->Self {Self {time:int64(&r[0]),series:i32v(r[1].as_ref().unwrap()),values:std::array::from_fn(|i|r[i+2].as_ref().map(|v|i32v(v)))}}
    fn row(&self,selected:Option<&[usize]>)->Row {
        let len=selected.map_or(7,|v|v.last().unwrap()+1);let mut r=vec![None;len];
        for i in 0..len {if selected.is_none_or(|v|v.contains(&i)) {r[i]=match i {0=>i64cell(self.time),1=>i32cell(self.series),_=>self.values[i-2].and_then(i32cell)};}}r
    }
}
// Doubled for Vec capacity growth; an accounting budget, not total process RSS.
/// Hash of a series key's cells, shared by decoding and series lookup.
pub(crate) fn key_hash<'a>(cells: impl Iterator<Item = Option<&'a [u8]>>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = FxHasher::default();
    for c in cells {c.hash(&mut h);}
    h.finish()
}
/// Row order by (series, time). Series ids are dense, so group them with a
/// counting sort; each series then arrives from one producer almost in time
/// order, which the run-aware stable sort finishes in near-linear time.
fn series_time_order(rows: &[PackedRaw]) -> Vec<u32> {
    let mut order: Vec<u32> = (0..rows.len() as u32).collect();
    let (Some(min), Some(max)) = (rows.iter().map(|r| r.series).min(), rows.iter().map(|r| r.series).max()) else {return order;};
    let span = (max as i64 - min as i64 + 1) as usize;
    if rows.len() < 4096 || span > rows.len() * 4 {
        order.sort_unstable_by_key(|&i| (rows[i as usize].series, rows[i as usize].time));
        return order;
    }
    let mut starts = vec![0usize; span + 1];
    for r in rows {starts[(r.series - min) as usize + 1] += 1;}
    for i in 1..=span {starts[i] += starts[i - 1];}
    let mut next = starts.clone();
    for (i, r) in rows.iter().enumerate() {
        let slot = &mut next[(r.series - min) as usize];
        order[*slot] = i as u32;
        *slot += 1;
    }
    for w in starts.windows(2) {order[w[0]..w[1]].sort_by_key(|&i| rows[i as usize].time);}
    order
}
/// A raw block encoded in memory, ready to append to its segment.
pub(crate) struct EncodedBlock {
    pub(crate) bytes: Vec<u8>,
    pub(crate) rows: usize,
    pub(crate) min_time: Option<i64>,
    pub(crate) max_time: Option<i64>,
    pub(crate) ids: std::collections::BTreeSet<i32>,
}
/// Encode `rows` in `order` (at most `codec::MAX_ROWS`). Needs no run state.
pub(crate) fn encode_packed(level: i32, rows: &[PackedRaw], order: Vec<u32>) -> EncodedBlock {
    let _profile = crate::engine::profile::span("encode_block");
    let c = raw_columns();
    let bytes = codec::encode_numeric(order.len(), &c, level, |r, col| rows[order[r] as usize].value(col));
    EncodedBlock {
        bytes, rows: order.len(),
        min_time: order.iter().map(|&i| rows[i as usize].time).min(),
        max_time: order.iter().map(|&i| rows[i as usize].time).max(),
        ids: order.iter().map(|&i| rows[i as usize].series).collect(),
    }
}
/// Sort and encode a whole raw buffer into decoder-bounded blocks.
fn encode_buffer(level: i32, rows: &[PackedRaw]) -> Vec<EncodedBlock> {
    let order = series_time_order(rows);
    let parts: Vec<_> = order.chunks(codec::MAX_ROWS).collect();
    if parts.len() < 2 {return parts.into_iter().map(|part| encode_packed(level, rows, part.to_vec())).collect();}
    // Blocks are independent; encode them side by side so a checkpoint waiting
    // for this buffer is not held up by one block after another.
    std::thread::scope(|scope| {
        let tasks: Vec<_> = parts.into_iter().map(|part| scope.spawn(move || encode_packed(level, rows, part.to_vec()))).collect();
        tasks.into_iter().map(|t| t.join().unwrap()).collect()
    })
}
/// Raw rows encoded by a background thread, outside the run lock. Readers see
/// the rows until the blocks are appended; checkpoints wait for every job.
struct PackedJob {
    stream: String,
    rows: Vec<PackedRaw>,
    aux: Vec<Row>,
    columns: Vec<(String,String)>,
    charge: usize,
    blocks: std::sync::Mutex<Option<std::thread::Result<Vec<EncodedBlock>>>>,
    done: std::sync::Condvar,
}
impl PackedJob {
    fn ready(&self)->bool {self.blocks.lock().unwrap().is_some()}
    fn take(&self, wait: bool) -> Option<Vec<EncodedBlock>> {
        let mut blocks = self.blocks.lock().unwrap();
        while wait && blocks.is_none() {blocks = self.done.wait(blocks).unwrap();}
        // An encoder panic halts the run like a synchronous encode failure would.
        match blocks.take() {
            Some(Err(e))=>{drop(blocks);std::panic::resume_unwind(e)}
            other=>other.map(|r|r.unwrap()),
        }
    }
}
// Shared worker pool sized to the hardware: queued jobs retain their readable
// input buffers, but do not create one OS thread per stream or lagging block.
// Checkpoint publication is urgent: while it is pending, finished encodes cannot
// be appended, so it must not queue behind encode work submitted after its cut.
type Task=Box<dyn FnOnce()+Send>;
struct Pool {queue:std::sync::Mutex<(std::collections::VecDeque<Task>,std::collections::VecDeque<Task>)>,ready:std::sync::Condvar}
impl Pool {
    fn start(threads:usize)->std::sync::Arc<Self> {
        let pool=std::sync::Arc::new(Pool {queue:Default::default(),ready:Default::default()});
        for _ in 0..threads.max(1) {
            let pool=pool.clone();
            std::thread::spawn(move || loop {
                let task={
                    let mut q=pool.queue.lock().unwrap();
                    loop {
                        if let Some(t)=q.0.pop_front().or_else(||q.1.pop_front()) {break t;}
                        q=pool.ready.wait(q).unwrap();
                    }
                };
                task();
            });
        }
        pool
    }
    fn submit(&self,urgent:bool,task:Task) {
        let mut q=self.queue.lock().unwrap();
        if urgent {q.0.push_back(task)} else {q.1.push_back(task)}
        drop(q);self.ready.notify_one();
    }
}
fn pool()->&'static Pool {
    static POOL:std::sync::OnceLock<std::sync::Arc<Pool>>=std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        // No fixed cap: compression throughput scales with the cores available.
        let threads=std::env::var("BREAKTEST_DB_ENCODE_THREADS").ok().and_then(|v|v.parse::<usize>().ok()).filter(|n|*n>0)
            .unwrap_or_else(||std::thread::available_parallelism().map_or(2,usize::from));
        Pool::start(threads)
    })
}
fn encode_later(task:impl FnOnce()+Send+'static) {pool().submit(false,Box::new(task));}
fn publish_later(task:impl FnOnce()+Send+'static) {pool().submit(true,Box::new(task));}
struct Publication {
    files:Files, hashes:BTreeMap<String,Sha256>, blocks:Vec<Value>, next_delta:u64,
    series_end:usize, labels:std::collections::BTreeSet<u32>,
}
struct PublishJob {
    result:std::sync::Mutex<Option<std::thread::Result<Publication>>>,
    done:std::sync::Condvar,
}
struct PendingCheckpoint {
    publishing:Option<std::sync::Arc<PublishJob>>,
    jobs:usize, state:Value, labels:Value, label_ids:Vec<u32>, series:Value, series_end:usize,
}
/// Synchronous writers wait at this threshold; asynchronous pressure flushes defer.
const MAX_INFLIGHT: usize = 4;
pub(crate) const PACKED_CHARGE:usize=2*std::mem::size_of::<PackedRaw>();
pub(crate) struct LiveFiles {
    read_index: ReadIndex,
    segment_hashes: BTreeMap<String,Sha256>,
    pub files: Files,
    pub block_seconds: i64,
    raw: BTreeMap<(i64, String), Vec<Row>>,
    // Charged bytes per `raw` key, so pressure and flushes do not walk every cell.
    raw_bytes: BTreeMap<(i64, String), usize>,
    packed: BTreeMap<(i64,String),Vec<PackedRaw>>,
    aggregates: BTreeMap<(i64, u32), Stats>,
    pub series: Dict,
    pub labels: BTreeMap<u32, Row>,
    label_ids: HashMap<Row, u32, FxBuild>,
    // (source, decode-side key hash) -> series ids; a cache over `series`.
    series_by_hash: HashMap<(usize, u64), Vec<u32>, FxBuild>,
    published_labels: std::collections::BTreeSet<u32>,
    aux_schemas: BTreeMap<String, Vec<(String, String)>>,
    published_series: usize,
    pub next_delta: u64,
    pub buffered_bytes: usize,
    pub peak_buffered_bytes: usize,
    pub buffer_cap: usize,
    inflight: Vec<std::sync::Arc<PackedJob>>,
    inflight_bytes: usize,
    pub asynchronous:bool,
    pending_checkpoint:Option<PendingCheckpoint>,
}
// Byte arrays represented as JSON numbers cost one Value allocation per byte.
// Keep checkpoint dictionaries compact in memory as well as on compressed disk.
fn encoded_row(row: &Row) -> Value {
    json!(
        row.iter()
            .map(|cell| cell.as_ref().map(hex::encode))
            .collect::<Vec<_>>()
    )
}
fn decoded_row(row: &Value, encoding: &Value) -> Row {
    if encoding == "hex-v1" {
        row.as_array()
            .unwrap()
            .iter()
            .map(|cell| cell.as_str().map(|s| hex::decode(s).unwrap()))
            .collect()
    } else {
        serde_json::from_value(row.clone()).unwrap()
    }
}
fn decoded_series(delta: &Value) -> Vec<Row> {
    delta["series"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| decoded_row(row, &delta["dictionary_encoding"]))
        .collect()
}
pub(crate) fn range_hash(path:&Path,start:u64,end:u64)->String {range_hash_update(path,start,end,None)}
fn range_hash_update(path:&Path,start:u64,end:u64,mut whole:Option<&mut Sha256>)->String {
    assert!(end>=start);
    let mut f=File::open(path).unwrap();f.seek(SeekFrom::Start(start)).unwrap();
    let mut remaining=end-start;let mut hash=Sha256::new();let mut buf=[0u8;65536];
    while remaining>0 {
        let n=(remaining as usize).min(buf.len());f.read_exact(&mut buf[..n]).unwrap();
        hash.update(&buf[..n]);if let Some(h)=whole.as_deref_mut(){h.update(&buf[..n]);}remaining-=n as u64;
    }
    hex::encode(hash.finalize())
}
fn writer(root: &Path) -> Files {
    Files {
        shared_segments: true,
        segment: None,
        out: root.into(),
        mode: "breaktest-db".into(),
        level: 3,
        open: BTreeMap::new(),
        entries: vec![],
        schemas: BTreeMap::new(),
        blocks: vec![],
    }
}
pub(crate) fn delta_path(root: &Path, n: u64) -> PathBuf {
    root.join(format!("delta-{n:012}.json.zstd"))
}
pub(crate) fn read_delta(root: &Path, n: u64) -> Value {
        let _profile=crate::engine::profile::span("delta_decode");
    let bytes = if root.join(super::checkpoints::NAME).exists(){super::checkpoints::read(root,n)}else{fs::read(delta_path(root, n)).unwrap()};
    let mut raw = vec![];
    zstd::stream::read::Decoder::new(bytes.as_slice())
        .unwrap()

        .read_to_end(&mut raw)
        .unwrap();
    crate::engine::memory::allocation(raw.len().saturating_mul(8));
    let w: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(
        w["sha256"],
        hex::encode(Sha256::digest(serde_json::to_vec(&w["payload"]).unwrap()))
    );
    assert_eq!(w["payload"]["generation"], n);
    w["payload"].clone()
}
pub(crate) fn delta_count(root: &Path) -> u64 {
    super::checkpoints::validate_bundle_version(root);
    if let Some(n)=super::checkpoints::count(root){return n;}
    let mut n = 0;
    while delta_path(root, n).exists() {
        n += 1;
    }
    n
}
fn groups() -> Vec<Row> {
    (0..8192)
        .map(|g| {
            if g < 4096 {
                vec![Some(g.to_string().into_bytes()), None]
            } else {
                vec![None, Some((g - 4096).to_string().into_bytes())]
            }
        })
        .collect()
}
impl LiveFiles {
    pub fn new(root: &Path, seconds: i64, cap: usize) -> Self {
        assert!(BLOCK_SECONDS.contains(&seconds));
        Self {
            files: writer(root),
            read_index: ReadIndex::default(),
            segment_hashes: BTreeMap::new(),
            block_seconds: seconds,
            raw: BTreeMap::new(),
            raw_bytes: BTreeMap::new(),
            packed: BTreeMap::new(),
            aggregates: BTreeMap::new(),
            series: Dict::default(),
            labels: BTreeMap::new(),
            label_ids: HashMap::default(),
            series_by_hash: HashMap::default(),
            published_labels: Default::default(),
            aux_schemas: BTreeMap::new(),
            published_series: 0,
            next_delta: 0,
            buffered_bytes: 0,
            peak_buffered_bytes: 0,
            buffer_cap: cap,
            inflight: vec![],
            inflight_bytes: 0,
            asynchronous:false, pending_checkpoint:None,
        }
    }
    pub fn initialize(&self) {
        let p = self.files.out.join("manifest.json");
        if !p.exists() {
            let bytes=serde_json::to_vec(&json!({"version":3,"index_version":4,"mode":"breaktest-db","block_seconds":self.block_seconds,"timestamp_unit":"microseconds","timestamp_epoch":"2000-01-01T00:00:00Z","wire_scope":"canonical streams; schema and producer identity configured per run","publication":"immutable checkpoint deltas"})).unwrap();
            let mut f = File::options()
                .write(true)
                .create_new(true)
                .open(p)
                .unwrap();
            f.write_all(&bytes).unwrap();
            f.sync_all().unwrap();
            crate::platform::sync_directory(&self.files.out).unwrap();
        }
    }
    pub fn raw(
        &mut self,
        time: i64,
        group: u32,
        source: usize,
        value: Option<i32>,
        success: Option<bool>,
    ) {
        let d = if group < 4096 {
            vec![Some(group.to_string().into_bytes()), None]
        } else {
            vec![None, Some((group - 4096).to_string().into_bytes())]
        };
        let id = self.series.intern(vec![
            d[0].clone(),
            d[1].clone(),
            success.map(|x| vec![x as u8]),
            None,
            Some(source.to_string().into_bytes()),
        ]);
        let stream = if group < 4096 {
            "requests_raw"
        } else {
            "transactions_raw"
        };
        let row = vec![
            i64cell(time),
            i32cell(id as i32),
            None,
            None,
            None,
            None,
            value.and_then(i32cell),
        ];
        self.packed_insert(stream,&row);
    }
    fn packed_insert(&mut self,stream:&str,row:&Row) {
        self.packed_push(stream,PackedRaw::from_row(row));
    }
    fn packed_push(&mut self,stream:&str,r:PackedRaw) {
        self.packed.entry((r.time.div_euclid(self.block_seconds*1_000_000),stream.into())).or_default().push(r);
        self.buffered_bytes+=PACKED_CHARGE;
        self.peak_buffered_bytes=self.peak_buffered_bytes.max(self.buffered_bytes);
        self.pressure();
    }
    fn pressure(&mut self) {
        self.publish_encoded(false);
        while self.buffered_bytes>=self.buffer_cap {
            // Never wait for compression while owning the run lock. Retained
            // inputs remain charged; process memory admission supplies backpressure.
            if self.asynchronous && self.inflight.len()>=MAX_INFLIGHT {break;}
            let _profile=crate::engine::profile::span("pressure_flush");
            let mut sizes=BTreeMap::<(i64,String),usize>::new();
            for (k,v) in &self.packed {sizes.insert(k.clone(),v.len()*PACKED_CHARGE);}
            for (k,&v) in &self.raw_bytes {sizes.insert(k.clone(),v);}
            for (&(sec,_),v) in &self.aggregates {*sizes.entry((sec.div_euclid(self.block_seconds),"__aggregates".into())).or_default()+=256+48*(v.all.len()+v.success.len());}
            let Some((key,_))=sizes.into_iter().max_by_key(|(_,size)|*size) else {break;};
            self.flush_selected(i64::MAX,Some(&key));
        }
    }

    pub fn aggregate(&mut self, second: i64, groups: &BTreeMap<u32, Stats>) {
        // Charge retained growth, not the full incoming histogram on every
        // correction. Repeated keys merge without allocating another entry.
        for (&id, s) in groups {
            let key=(second,id);
            let existed=self.aggregates.contains_key(&key);
            let target=self.aggregates.entry(key).or_default();
            let before=target.all.len()+target.success.len();
            target.merge(s);
            self.buffered_bytes += if existed {0} else {256};
            self.buffered_bytes += 48*(target.all.len()+target.success.len()-before);
        }
        self.peak_buffered_bytes = self.peak_buffered_bytes.max(self.buffered_bytes);
        self.pressure();
    }
    /// `aggregate` for groups the caller no longer needs: a group without an
    /// earlier correction for this second moves in without merging.
    pub fn aggregate_owned(&mut self, second: i64, groups: BTreeMap<u32, Stats>) {
        for (id, s) in groups {
            let size=s.all.len()+s.success.len();
            match self.aggregates.entry((second,id)) {
                std::collections::btree_map::Entry::Vacant(e)=>{e.insert(s);self.buffered_bytes+=256+48*size;}
                std::collections::btree_map::Entry::Occupied(mut e)=>{
                    let target=e.get_mut();let before=target.all.len()+target.success.len();
                    target.merge(&s);self.buffered_bytes+=48*(target.all.len()+target.success.len()-before);
                }
            }
        }
        self.peak_buffered_bytes = self.peak_buffered_bytes.max(self.buffered_bytes);
        self.pressure();
    }
    pub fn flush(&mut self, frontier: i64) {self.flush_selected(frontier,None);}
    /// Raw rows still in memory or being encoded, not yet in the block index.
    pub(crate) fn raw_buffered(&self) -> bool {
        !self.inflight.is_empty() || self.packed.values().any(|rows| !rows.is_empty())
    }
    /// Append the blocks of finished background encodes; with `wait`, of all.
    pub fn publish_encoded(&mut self, wait: bool) {
        if self.pending_checkpoint.is_some() {return;}
        let mut i=0;
        while i<self.inflight.len() {
            match self.inflight[i].take(wait) {
                Some(blocks)=>{
                    let job=self.inflight.remove(i);
                    for block in blocks {self.files.append_columns(&job.stream,block,job.columns.clone());}
                    self.inflight_bytes-=job.charge;
                }
                None=>i+=1,
            }
        }
    }
    fn publish_oldest(&mut self) {
        let job=self.inflight.remove(0);
        for block in job.take(true).unwrap() {self.files.append_columns(&job.stream,block,job.columns.clone());}
        self.inflight_bytes-=job.charge;
    }
    fn flush_selected(&mut self, frontier:i64, selected:Option<&(i64,String)>) {
        let _profile=crate::engine::profile::span("flush");
        let block_seconds=self.block_seconds;
        let ready =
            |block: i64| frontier == i64::MAX || (block + 1) * block_seconds <= frontier;
        // A full flush (checkpoint, seal) must publish everything it accepted.
        let synchronous=!self.asynchronous && frontier==i64::MAX && selected.is_none();
        self.publish_encoded(synchronous);
        let packed:Vec<_>=self.packed.keys().filter(|k|ready(k.0) && selected.is_none_or(|s|s==*k)).cloned().collect();
        for key in packed {
            // A full flush encodes every buffer in parallel, then waits below.
            if !synchronous && !self.asynchronous {while self.inflight.len()>=MAX_INFLIGHT {self.publish_oldest();}}
            let rows=self.packed.remove(&key).unwrap();let charge=rows.len()*PACKED_CHARGE;
            let job=std::sync::Arc::new(PackedJob {stream:key.1.clone(),rows,aux:vec![],columns:raw_columns(),charge,blocks:Default::default(),done:Default::default()});
            self.inflight_bytes+=job.rows.len()*PACKED_CHARGE;
            let (worker,level)=(job.clone(),self.files.level);
            encode_later(move || {
                let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| encode_buffer(level,&worker.rows)));
                *worker.blocks.lock().unwrap()=Some(result);
                worker.done.notify_all();
            });
            self.inflight.push(job);
        }
        if synchronous {self.publish_encoded(true);}
        let keys: Vec<_> = self
            .raw
            .keys()
            .filter(|k| ready(k.0) && selected.is_none_or(|s|s==*k))
            .cloned()
            .collect();
        for k in keys {
            let mut rows = self.raw.remove(&k).unwrap();
            self.raw_bytes.remove(&k);
            if !self.aux_schemas.contains_key(&k.1) {
                rows.sort_unstable_by_key(|r| (i32v(r[1].as_ref().unwrap()), int64(&r[0])));
            }
            let cols = self
                .aux_schemas
                .get(&k.1)
                .cloned()
                .unwrap_or_else(raw_columns);
            if self.aux_schemas.contains_key(&k.1) {
                rows.sort_unstable_by_key(|r| int64(&r[0]));
            }
            if self.asynchronous {self.queue_aux(k.1.clone(),rows,cols);} else {self.files.write(&k.1,&rows,cols);}
        }
        let mut states = BTreeMap::<(i64, String), Vec<Row>>::new();
        let keys: Vec<_> = self
            .aggregates
            .keys()
            .filter(|(sec, _)| ready(sec.div_euclid(self.block_seconds)) && selected.is_none_or(|s|s.1=="__aggregates" && s.0==sec.div_euclid(self.block_seconds)))
            .copied()
            .collect();
        // Percentiles are only ever computed over the whole test, from the
        // successful-request histogram: one additive row per group per block.
        // Each row takes its block's earliest second with data, so a whole-test
        // range starting mid-block still includes it.
        let mut block_histograms = BTreeMap::<(i64, u32), (i64, Stats)>::new();
        for k in keys {
            let s = self.aggregates.remove(&k).unwrap();
            let block = k.0.div_euclid(self.block_seconds);
            let prefix = if !self.labels.is_empty() || k.1 < 4096 { "" } else { "transaction_" };
            states
                .entry((block, format!("{prefix}aggregate_state")))
                .or_default()
                .push(s.row(k.0 * 1_000_000, k.1, false));
            let (first, h) = block_histograms.entry((block, k.1)).or_insert((k.0, Stats::default()));
            *first = (*first).min(k.0);
            h.success.merge(&s.success);
            h.successful += s.successful;
        }
        for ((block, id), (first, h)) in block_histograms {
            let prefix = if !self.labels.is_empty() || id < 4096 { "" } else { "transaction_" };
            states
                .entry((block, format!("{prefix}{SUCCESS_HISTOGRAMS}")))
                .or_default()
                .push(hist_row(first * 1_000_000, id, &h));
        }
        for ((_, name), mut rows) in states {
            rows.sort_unstable_by_key(|r| (i32v(r[1].as_ref().unwrap()), int64(&r[0])));
            let cols = if name.ends_with("aggregate_state") {
                stats::columns(false)
            } else {
                hist_columns()
            };
            if self.asynchronous {self.queue_aux(name,rows,cols);} else {self.files.write(&name,&rows,cols);}
        }
        self.buffered_bytes = self.packed.values().map(|v|v.len()*PACKED_CHARGE).sum::<usize>()
            + self.raw_bytes.values().sum::<usize>()
            + self
                .aggregates
                .values()
                .map(|s| 256 + 48 * (s.all.len() + s.success.len()))
                .sum::<usize>();
    }
    fn queue_aux(&mut self,stream:String,rows:Vec<Row>,columns:Vec<(String,String)>) {
        let charge=rows.iter().map(|r|24+r.len()*24+r.iter().flatten().map(Vec::len).sum::<usize>()).sum();
        let job=std::sync::Arc::new(PackedJob {stream,rows:vec![],aux:rows,columns,charge,blocks:Default::default(),done:Default::default()});
        self.inflight_bytes+=charge;let (worker,level)=(job.clone(),self.files.level);
        encode_later(move || {
            let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut blocks=vec![];
                // Keep aggregate group pruning as precise as the synchronous writer.
                let mut begin=0;
                while begin<worker.aux.len() {
                    let mut end=(begin+codec::MAX_ROWS).min(worker.aux.len());
                    if worker.stream=="aggregate_state" {
                        let group=i32v(worker.aux[begin][1].as_ref().unwrap())/32;
                        end=begin+worker.aux[begin..end].iter().take_while(|r|i32v(r[1].as_ref().unwrap())/32==group).count();
                    }
                    let rows=&worker.aux[begin..end];let mut bytes=vec![];
                    codec::write(&mut bytes,rows,&worker.columns,level);
                    let ids=if worker.columns.get(1).is_some_and(|c|c.0=="group_id"||c.0=="series_id") {rows.iter().map(|r|i32v(r[1].as_ref().unwrap())).collect()} else {Default::default()};
                    blocks.push(EncodedBlock {bytes,rows:rows.len(),min_time:rows.iter().map(|r|int64(&r[0])).min(),max_time:rows.iter().map(|r|int64(&r[0])).max(),ids});begin=end;
                }
                blocks
            }));
            *worker.blocks.lock().unwrap()=Some(result);worker.done.notify_all();
        });self.inflight.push(job);
    }
    /// Accepted bytes not yet in published blocks: buffered rows plus rows
    /// retained by queued or running encodes and a pending checkpoint.
    pub fn backlog_bytes(&self)->usize {self.buffered_bytes+self.inflight_bytes}
    pub fn begin_checkpoint(&mut self,state:Value)->bool {
        if self.pending_checkpoint.is_some() {return false;}
        self.initialize();
        self.pending_checkpoint=Some(PendingCheckpoint {
            publishing:None,jobs:self.inflight.len(),state,
            labels:json!(self.labels.iter().filter(|(id,_)|!self.published_labels.contains(id)).map(|(id,row)|json!([id,encoded_row(row)])).collect::<Vec<_>>()),
            label_ids:self.labels.keys().copied().collect(),
            series:json!(self.series.rows[self.published_series..].iter().map(encoded_row).collect::<Vec<_>>()),series_end:self.series.rows.len(),
        });
        self.flush(i64::MAX);
        self.pending_checkpoint.as_mut().unwrap().jobs=self.inflight.len();
        true
    }
    pub fn finish_checkpoint(&mut self,wait:bool)->bool {
        let Some(p)=self.pending_checkpoint.as_mut() else {return false;};
        let jobs=p.jobs;
        if p.publishing.is_none() {
            if !wait && !self.inflight[..p.jobs].iter().all(|j|j.ready()) {return false;}
            let mut batches=vec![];
            for job in &self.inflight[..p.jobs] {batches.push((job.stream.clone(),job.columns.clone(),job.take(wait).unwrap()));}
            let mut frozen=LiveFiles::new(&self.files.out,self.block_seconds,self.buffer_cap);
            // Readers retain the old immutable extents and frozen input rows.
            // Only the publication worker owns writable file handles.
            frozen.files.blocks=self.files.blocks.clone();frozen.files.schemas=self.files.schemas.clone();
            std::mem::swap(&mut frozen.files,&mut self.files);
            frozen.segment_hashes=std::mem::take(&mut self.segment_hashes);
            frozen.next_delta=self.next_delta;frozen.published_series=self.published_series;
            let cut=PendingCheckpoint {publishing:None,jobs:0,state:std::mem::take(&mut p.state),
                labels:std::mem::take(&mut p.labels),label_ids:std::mem::take(&mut p.label_ids),
                series:std::mem::take(&mut p.series),series_end:p.series_end};
            let output=std::sync::Arc::new(PublishJob {result:Default::default(),done:Default::default()});
            p.publishing=Some(output.clone());
            publish_later(move || {
                let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let _span=crate::engine::profile::span("checkpoint_background_publish");
                    for (stream,columns,blocks) in batches {for block in blocks {frozen.files.append_columns(&stream,block,columns.clone());}}
                    let blocks=frozen.files.blocks.clone();
                    frozen.publish_checkpoint(cut);
                    Publication {files:frozen.files,hashes:frozen.segment_hashes,blocks,next_delta:frozen.next_delta,
                        series_end:frozen.published_series,labels:frozen.published_labels}
                }));
                *output.result.lock().unwrap()=Some(result);output.done.notify_all();
            });
        }
        let output=p.publishing.as_ref().unwrap();let mut guard=output.result.lock().unwrap();
        while wait && guard.is_none() {guard=output.done.wait(guard).unwrap();}
        let Some(result)=guard.take() else {return false;};
        drop(guard);
        let result=match result {Ok(result)=>result,Err(error)=>{
            self.pending_checkpoint=None;std::panic::resume_unwind(error)
        }};
        self.files=result.files;self.segment_hashes=result.hashes;self.next_delta=result.next_delta;
        self.published_series=result.series_end;self.published_labels.extend(result.labels);
        self.read_index.extend(&result.blocks);
        let retired:Vec<_>=self.inflight.drain(..jobs).collect();
        self.inflight_bytes-=retired.iter().map(|j|j.charge).sum::<usize>();
        // Releasing millions of cells is also work: do it outside the run lock.
        encode_later(move || drop(retired));
        self.pending_checkpoint=None;true
    }
    /// Administrative discard may race publication, but must never rename a
    /// directory while a worker still writes its checkpoint into that directory.
    pub fn wait_publication(&self) {
        if let Some(output)=self.pending_checkpoint.as_ref().and_then(|p|p.publishing.as_ref()) {
            let mut result=output.result.lock().unwrap();
            while result.is_none() {result=output.done.wait(result).unwrap();}
        }
    }
    pub fn checkpoint(&mut self, state: Value) {
        self.finish_checkpoint(true);
        let asynchronous=self.asynchronous;self.asynchronous=true;
        self.begin_checkpoint(state);self.finish_checkpoint(true);
        self.asynchronous=asynchronous;
    }
    fn publish_checkpoint(&mut self, p:PendingCheckpoint) {
        let sync_span=crate::engine::profile::span("checkpoint_sync_hash");
        if self.files.shared_segments {
            for writer in self.files.open.values() {
                match writer { Writer::Columns(f) => f.sync_all().unwrap(), #[cfg(feature = "experiments")] _ => {} }
            }
        } else {
            for n in self.files.open.keys().cloned().collect::<Vec<_>>() { self.files.close(&n); }
        }
        let deps:Vec<_>=self.files.entries.iter().map(|(stream,p)| {
            let name=p.file_name().unwrap().to_str().unwrap();
            let end=fs::metadata(p).unwrap().len();
            let offset=if self.files.shared_segments {
                self.files.blocks.iter().filter(|b|b["file"]==name).map(|b|b["offset"].as_u64().unwrap()).min().unwrap()
            } else {0};
            let whole=self.segment_hashes.entry(name.to_string()).or_default();
            let digest=range_hash_update(p,offset,end,Some(whole));
            let mut meta=json!({"stream":stream,"file":name,"bytes":end,"sha256":digest});
            if self.files.shared_segments {meta["extent_start"]=json!(offset);meta["full_sha256"]=json!(hex::encode(whole.clone().finalize()));}
            meta
        }).collect();
        drop(sync_span);
        let _encode_span=crate::engine::profile::span("checkpoint_encode_publish");
        let mut payload = json!({"generation":self.next_delta,"blocks":self.files.blocks,"files":deps,"schemas":self.files.schemas,"labels":p.labels,"series_base":self.published_series,"dictionary_encoding":"hex-v1","series":p.series,"state":p.state});
        payload.sort_all_objects();
        let encoded = serde_json::to_vec(&payload).unwrap();
        let wrapped = serde_json::to_vec(
            &json!({"sha256":hex::encode(Sha256::digest(&encoded)),"payload":payload}),
        )
        .unwrap();
        let compressed = zstd::encode_all(wrapped.as_slice(), 3).unwrap();
        let dest = delta_path(&self.files.out, self.next_delta);
        let tmp = dest.with_extension("tmp");
        let mut f = File::options()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .unwrap();
        f.write_all(&compressed).unwrap();
        f.sync_all().unwrap();
        crate::platform::sync_directory(&self.files.out).unwrap();
        assert!(!dest.exists());
        crate::platform::publish(tmp, dest).unwrap();
        crate::platform::sync_directory(&self.files.out).unwrap();
        self.next_delta += 1;
        self.published_series = p.series_end;
        self.published_labels.extend(p.label_ids);
        self.label_ids = self
            .labels
            .iter()
            .map(|(&id, row)| (row.clone(), id))
            .collect();
        self.read_index.extend(&self.files.blocks);
        self.files.blocks.clear();
        self.files.entries.clear();
        let active=self.files.segment.as_ref().and_then(|p|p.file_name()).and_then(|p|p.to_str());
        self.segment_hashes.retain(|name,_|self.files.open.contains_key("segment") && Some(name.as_str())==active);
    }
    pub fn restore(&mut self) -> Option<Value> {
        self.restore_checked(true)
    }
    pub fn restore_checked(&mut self, writable: bool) -> Option<Value> {
        self.next_delta = delta_count(&self.files.out);
        let mut state = None;
        let mut referenced = std::collections::BTreeSet::new();
        let mut committed = BTreeMap::<String,u64>::new();
        self.read_index = ReadIndex::default();
        // Validate once on open, then retain bounded metadata for reads.
        for n in 0..self.next_delta {
            let d = read_delta(&self.files.out, n);
            self.read_index.extend(d["blocks"].as_array().unwrap());
            assert_eq!(
                d["series_base"].as_u64().unwrap() as usize,
                self.series.rows.len()
            );
            for row in decoded_series(&d) {
                self.series.intern(row);
            }
            for f in d["files"].as_array().unwrap() {
                let name = f["file"].as_str().unwrap();
                assert_eq!(Path::new(name).components().count(), 1);
                let path = self.files.out.join(name);
                assert!(
                    !fs::symlink_metadata(&path)
                        .unwrap()
                        .file_type()
                        .is_symlink()
                );
                let end=f["bytes"].as_u64().unwrap();
                if let Some(start)=f["extent_start"].as_u64() {
                    assert_eq!(start,committed.get(name).copied().unwrap_or(0),"noncontiguous segment extent");
                    assert!(fs::metadata(&path).unwrap().len()>=end && end>=start,"truncated segment");
                    if writable {assert_eq!(range_hash(&path,start,end),f["sha256"]);}
                    committed.insert(name.into(),end);
                } else {
                    assert_eq!(fs::metadata(&path).unwrap().len(),end);
                    if writable {assert_eq!(range_hash(&path,0,end),f["sha256"]);}
                }
                referenced.insert(name.to_string());
            }
            if let Some(labels) = d["labels"].as_array() {
                for entry in labels {
                    self.labels.insert(
                        entry[0].as_u64().unwrap() as u32,
                        decoded_row(&entry[1], &d["dictionary_encoding"]),
                    );
                }
            }
            if let Some(schemas) = d["schemas"].as_object() {
                for (name, c) in schemas {
                    self.files
                        .schemas
                        .insert(name.clone(), serde_json::from_value(c.clone()).unwrap());
                }
            }
            state = Some(d["state"].clone());
        }
        self.published_series = self.series.rows.len();
        self.published_labels.extend(self.labels.keys());
        self.label_ids = self
            .labels
            .iter()
            .map(|(&id, row)| (row.clone(), id))
            .collect();
        if !writable {
            return state;
        }
        // Unpublished appended tails are outside the checkpoint contract.
        // Read-only readers ignore them; recovery discards only those tails.
        for (name,end) in committed {
            let f=File::options().write(true).open(self.files.out.join(name)).unwrap();
            if f.metadata().unwrap().len()>end {f.set_len(end).unwrap();f.sync_all().unwrap();}
        }
        for e in fs::read_dir(&self.files.out).unwrap() {
            let e = e.unwrap();
            let n = e.file_name().to_string_lossy().to_string();
            if n.ends_with(".tmp") || (n.ends_with(".breaktest-db") && !referenced.contains(&n)) {
                let q = self.files.out.join("quarantine");
                fs::create_dir_all(&q).unwrap();
                crate::platform::publish(e.path(), q.join(n)).unwrap();
            }
        }
        state
    }
    pub fn groups(&self, second: i64) -> BTreeMap<u32, Stats> {
        let mut out = BTreeMap::<u32, Stats>::new();
        // Scalar reads and recovery use the bounded block index. Late ingestion
        // writes additive deltas without reconstructing this historical state.
        // Pending extents and aggregate buffers still participate in reads.
        let time = second * 1_000_000;
        let mut read = |name: &str, file: &str, offset: u64, length: u64| {
            let mut f = File::open(self.files.out.join(file)).unwrap();
            f.seek(SeekFrom::Start(offset)).unwrap();
            codec::read_stream(f.take(length), |r| {
                if int64(&r[0]) != time { return; }
                let s = out.entry(i32v(r[1].as_ref().unwrap()) as u32).or_default();
                if name.ends_with("aggregate_state") {
                    s.merge(&Stats::from_row(&r, false));
                } else {
                    for (k, v) in stats::hist_decode(r[2].as_ref().unwrap()) {
                        s.all.add(k, v);
                    }
                    for (k, v) in stats::hist_decode(r[3].as_ref().unwrap()) {
                        s.success.add(k, v);
                    }
                }
            });
        };
        // Block histograms are not per second; corrections never need histograms.
        let relevant = |name: &str| name.ends_with("aggregate_state") || name.ends_with("histograms_1s");
        let mut scan = |blocks: &[Value]| {
            for b in blocks {
                let name = b["stream"].as_str().unwrap();
                if relevant(name) && b["min_time"].as_i64().unwrap() <= time && b["max_time"].as_i64().unwrap() >= time {
                    read(name, b["file"].as_str().unwrap(), b["offset"].as_u64().unwrap(), b["length"].as_u64().unwrap());
                }
            }
        };
        if self.read_index.overflow {
            for n in 0..self.next_delta {
                scan(read_delta(&self.files.out, n)["blocks"].as_array().unwrap());
            }
        }
        scan(&self.files.blocks);
        if !self.read_index.overflow {
            for (name, blocks) in &self.read_index.streams {
                if relevant(name) {
                    for b in blocks.iter().filter(|b| b.min <= time && b.max >= time) {
                        read(name, &b.file, b.offset, b.length);
                    }
                }
            }
        }
        for job in &self.inflight {
            if job.stream.ends_with("aggregate_state") {for r in &job.aux {
                if int64(&r[0])==time {out.entry(i32v(r[1].as_ref().unwrap()) as u32).or_default().merge(&Stats::from_row(r,false));}
            }}
        }
        for (&(sec, id), s) in &self.aggregates {
            if sec == second {
                out.entry(id).or_default().merge(s);
            }
        }
        out
    }
}
/// The existing indexed reader consumes the same canonical aggregate blocks,
/// directly from copied delta bundles. No re-encoding, import or index rebuild.
pub(crate) fn reader_manifest(root: &Path, mut manifest: Value) -> (Value, Vec<Row>) {
    let mut blocks = vec![];
    let mut files = vec![];
    let mut labels = groups();
    for n in 0..delta_count(root) {
        let d = read_delta(root, n);
        blocks.extend(d["blocks"].as_array().unwrap().iter().cloned());
        files.extend(d["files"].as_array().unwrap().iter().cloned());
        manifest["schemas"] = d["schemas"].clone();
        if let Some(defs) = d["labels"].as_array() {
            for entry in defs {
                let id=entry[0].as_u64().unwrap() as usize;
                if id>=labels.len() {labels.resize(id+1,vec![None,None]);}
                labels[id] =
                    decoded_row(&entry[1], &d["dictionary_encoding"]);
            }
        }
    }
    manifest["blocks"] = json!(blocks);
    let mut unique=BTreeMap::new();
    for f in files {unique.insert(f["file"].as_str().unwrap().to_string(),f);}
    manifest["files"] = json!(unique.into_values().collect::<Vec<_>>());
    (manifest, labels)
}

/// Independent persisted raw projection for the fixture harness. All fields
/// admitted by BTL1, including source identity and nulls, participate in the hash.
pub(crate) fn inspect(root: &Path) -> Value {
    let mut series = Vec::<Row>::new();
    let mut fingerprint = Finger::default();
    for n in 0..delta_count(root) {
        let d = read_delta(root, n);
        let added: Vec<Row> = decoded_series(&d);
        series.extend(added);
        for b in d["blocks"].as_array().unwrap() {
            let kind = match b["stream"].as_str().unwrap() {
                "requests_raw" => 0,
                "transactions_raw" => 1,
                _ => continue,
            };
            let mut f = File::open(root.join(b["file"].as_str().unwrap())).unwrap();
            f.seek(SeekFrom::Start(b["offset"].as_u64().unwrap()))
                .unwrap();
            codec::read_stream(f.take(b["length"].as_u64().unwrap()), |r| {
                let s = &series[i32v(r[1].as_ref().unwrap()) as usize];
                let sampler = text(&s[if kind == 0 { 0 } else { 1 }])
                    .unwrap()
                    .parse::<i32>()
                    .unwrap();
                let source = text(&s[4]).unwrap().parse::<i32>().unwrap();
                fingerprint.add(&vec![
                    i32cell(kind),
                    r[0].clone(),
                    i32cell(sampler),
                    i32cell(source),
                    r[6].clone(),
                    s[2].clone(),
                ]);
            });
        }
    }
    fingerprint.value()
}

impl LiveFiles {
    /// Rebuild only unfinished seconds from the canonical compressed raw blocks.
    /// Checkpoints do not carry a duplicate raw payload/replay journal.
    /// Streams the rows to `consume` one at a time: a restart during a backlog
    /// must not hold every pending request in memory at once.
    pub fn open_rows(&self, frontier: i64, mut consume: impl FnMut(Row)) {
        // One lookup per row, not a scan of the whole dictionary.
        let label_ids: HashMap<(&Option<Vec<u8>>, &Option<Vec<u8>>), u32> =
            self.labels.iter().map(|(&id, g)| ((&g[0], &g[1]), id)).collect();
        for n in 0..self.next_delta {
            let d = read_delta(&self.files.out, n);
            for b in d["blocks"].as_array().unwrap() {
                let kind = match b["stream"].as_str().unwrap() {
                    "requests_raw" => 0,
                    "transactions_raw" => 1,
                    _ => continue,
                };
                if b["max_time"].as_i64().unwrap() < frontier * 1_000_000 {
                    continue;
                }
                let mut f = File::open(self.files.out.join(b["file"].as_str().unwrap())).unwrap();
                f.seek(SeekFrom::Start(b["offset"].as_u64().unwrap()))
                    .unwrap();
                codec::read_stream(f.take(b["length"].as_u64().unwrap()), |r| {
                    if int64(&r[0]) < frontier * 1_000_000 {
                        return;
                    }
                    let series = &self.series.rows[i32v(r[1].as_ref().unwrap()) as usize];
                    let full = series.len() > 5;
                    let source = text(&series[if full { 5 } else { 4 }])
                        .unwrap()
                        .parse::<i32>()
                        .unwrap();
                    let sampler = if full {
                        label_ids[&(&series[0], &series[1])]
                    } else {
                        text(&series[if kind == 0 { 0 } else { 1 }])
                            .unwrap()
                            .parse::<u32>()
                            .unwrap()
                    };
                    let mut record = vec![
                        i32cell(source),
                        i64cell(0),
                        i32cell(0),
                        i32cell(kind),
                        r[0].clone(),
                        i32cell(sampler as i32),
                        r[6].clone(),
                        series[2].clone(),
                    ];
                    if full {
                        let raw = vec![
                            r[0].clone(),
                            series[6].clone(),
                            series[4].clone(),
                            series[1].clone(),
                            series[0].clone(),
                            series[2].clone(),
                            r[2].clone(),
                            r[3].clone(),
                            series[3].clone(),
                            r[4].clone(),
                            r[5].clone(),
                            r[6].clone(),
                        ];
                        record.push(Some(serde_json::to_vec(&raw).unwrap()));
                    }
                    consume(record);
                });
            }
        }
    }
}

impl LiveFiles {
    pub fn label(&mut self, key: Row) -> std::result::Result<u32, String> {
        if let Some(&id) = self.label_ids.get(&key) {
            return Ok(id);
        }
        let id = self.labels.len() as u32;

        self.label_ids.insert(key.clone(), id);
        self.labels.insert(id, key);
        Ok(id)
    }
    /// Prepared outside the run lock. Dictionary remapping is per distinct series,
    /// and insertion is batched while retaining the existing pressure-flush bound.
    pub(crate) fn prepared_raw(&mut self, keys:Vec<Row>, hashes:&[u64], source:usize, rows:Vec<PackedRaw>) {
        self.publish_encoded(false);
        let source_cell=Some(source.to_string().into_bytes());
        // Producers repeat the same series every batch: find them by the hash
        // computed while decoding, comparing cells without building a key.
        let mut ids=Vec::with_capacity(keys.len());
        for (mut key,&hash) in keys.into_iter().zip(hashes) {
            let bucket=self.series_by_hash.entry((source,hash)).or_default();
            let rows=&self.series.rows;
            let found=bucket.iter().copied().find(|&id| {
                let row=&rows[id as usize];
                row.len()==key.len()+1 && row[..5]==key[..5] && row[5]==source_cell && row[6..]==key[5..]
            });
            ids.push(found.unwrap_or_else(|| {
                key.insert(5,source_cell.clone());
                let id=self.series.intern(key);bucket.push(id);id
            }) as i32);
        }
        let mut batch=Vec::with_capacity(4096);let mut bucket=None;
        for mut row in rows {
            row.series=ids[row.series as usize];let next=row.time.div_euclid(self.block_seconds*1_000_000);
            if !batch.is_empty() && (bucket!=Some(next) || batch.len()==4096) {
                let n=batch.len();self.packed.entry((bucket.unwrap(),"requests_raw".into())).or_default().append(&mut batch);
                self.buffered_bytes+=n*PACKED_CHARGE;self.peak_buffered_bytes=self.peak_buffered_bytes.max(self.buffered_bytes);self.pressure();
            }
            bucket=Some(next);batch.push(row);
        }
        if !batch.is_empty() {let n=batch.len();self.packed.entry((bucket.unwrap(),"requests_raw".into())).or_default().append(&mut batch);self.buffered_bytes+=n*PACKED_CHARGE;self.peak_buffered_bytes=self.peak_buffered_bytes.max(self.buffered_bytes);self.pressure();}
    }
    pub fn raw_full(&mut self, _group: u32, source: usize, r: &Row) {
        let id = self.series.intern(vec![
            r[4].clone(),
            r[3].clone(),
            r[5].clone(),
            r[8].clone(),
            r[2].clone(),
            Some(source.to_string().into_bytes()),
            r[1].clone(),
        ]);
        self.packed_push("requests_raw",PackedRaw {
            time:int64(&r[0]),series:id as i32,
            values:[6,7,9,10,11].map(|i|r[i].as_ref().map(|v|i32v(v))),
        });
    }

    pub fn auxiliary(&mut self, name: &str, rows: Vec<Row>, columns: Vec<(String, String)>) {
        self.aux_schemas.insert(name.into(), columns);
        // A batch spans few blocks: insert per block, not per row.
        let mut blocks: Vec<(i64, Vec<Row>, usize)> = vec![];
        for row in rows {
            let block = int64(&row[0]).div_euclid(self.block_seconds * 1_000_000);
            let size = 24 + row.len() * 24 + row.iter().flatten().map(Vec::len).sum::<usize>();
            match blocks.iter_mut().find(|(b, _, _)| *b == block) {
                Some((_, rows, bytes)) => {rows.push(row);*bytes += size;}
                None => blocks.push((block, vec![row], size)),
            }
        }
        for (block, mut rows, bytes) in blocks {
            let key = (block, name.to_string());
            *self.raw_bytes.entry(key.clone()).or_default() += bytes;
            self.raw.entry(key).or_default().append(&mut rows);
            self.buffered_bytes += bytes;
            self.peak_buffered_bytes = self.peak_buffered_bytes.max(self.buffered_bytes);
            self.pressure();
        }
    }
}

impl LiveFiles {
    pub fn scan_range(&self, name: &str, start: i64, end: i64, consume: impl FnMut(Row)) {
        self.scan_selected(name,start,end,None,consume);
    }
    /// Physical projection; omitted cells are null placeholders at their original indices.
    /// Time is always selected, including for live buffers and the index-budget fallback.
    pub fn scan_projected(&self,name:&str,start:i64,end:i64,selected:&[usize],consume:impl FnMut(Row)) {
        assert_eq!(selected.first(),Some(&0));
        assert!(selected.windows(2).all(|w|w[0]<w[1]));
        self.scan_selected(name,start,end,Some(selected),consume);
    }
    /// Collects one projected scan under the run lock; `ScanPlan::scan` runs it
    /// after the lock is released. Disk ranges are published append-only bytes;
    /// buffered rows are copied, projected to the selected columns.
    pub fn plan_projected(&self,name:&str,start:i64,end:i64,selected:&[usize])->ScanPlan {
        assert_eq!(selected.first(),Some(&0));
        assert!(selected.windows(2).all(|w|w[0]<w[1]));
        let mut disk=vec![];
        let mut add=|blocks:&[Value]| {
            for b in blocks {
                let (min,max)=(b["min_time"].as_i64().unwrap_or(i64::MIN),b["max_time"].as_i64().unwrap_or(i64::MAX));
                if b["stream"]!=name || max<start || min>=end {continue;}
                disk.push((std::sync::Arc::<str>::from(b["file"].as_str().unwrap()),b["offset"].as_u64().unwrap(),b["length"].as_u64().unwrap(),min,max));
            }
        };
        if self.read_index.overflow {
            for n in 0..self.next_delta {add(read_delta(&self.files.out,n)["blocks"].as_array().unwrap());}
            add(&self.files.blocks);
        } else {
            add(&self.files.blocks);
            if let Some(blocks)=self.read_index.streams.get(name) {
                for b in blocks.iter().filter(|b|b.max>=start && b.min<end) {disk.push((b.file.clone(),b.offset,b.length,b.min,b.max));}
            }
        }
        let mut memory=vec![];
        self.scan_memory(name,start,end,Some(selected),|r|memory.push(r));
        ScanPlan {out:self.files.out.clone(),selected:selected.to_vec(),start,end,disk,memory}
    }
    /// Numeric projection without per-row or per-cell heap allocations on disk.
    pub fn scan_numeric(&self,name:&str,start:i64,end:i64,selected:&[usize],mut consume:impl FnMut(&[Option<i64>])) {
        assert_eq!(selected.first(),Some(&0));
        let mut disk=|file:&str,offset:u64,length:u64| {
            crate::engine::memory::allocation(4*1024*1024);
            codec::read_numeric_range(&self.files.out.join(file),offset,offset+length,selected,|values| {
                let t=values[0].unwrap();if t>=start && t<end {consume(values);}
            });
        };
        let mut scan = |blocks: &[Value]| {
            for b in blocks {
                if b["stream"] != name
                    || b["max_time"].as_i64().is_some_and(|t| t < start)
                    || b["min_time"].as_i64().is_some_and(|t| t >= end)
                {
                    continue;
                }
                disk(b["file"].as_str().unwrap(),b["offset"].as_u64().unwrap(),b["length"].as_u64().unwrap());
            }
        };
        if self.read_index.overflow {
            for n in 0..self.next_delta {
                let d = read_delta(&self.files.out, n);
                scan(d["blocks"].as_array().unwrap());
            }
            scan(&self.files.blocks);
        } else {
            scan(&self.files.blocks);
            if let Some(blocks)=self.read_index.streams.get(name) {
                for b in blocks.iter().filter(|b| b.max>=start && b.min<end) {
                    disk(&b.file,b.offset,b.length);
                }
            }
        }
        self.scan_memory(name,start,end,Some(selected),|row| {
            let values:Vec<_>=selected.iter().map(|&i|row[i].as_ref().map(|b|if b.len()==4 {i32v(b) as i64}else{i64v(b)})).collect();consume(&values);
        });
    }
    fn scan_selected(&self,name:&str,start:i64,end:i64,selected:Option<&[usize]>,mut consume:impl FnMut(Row)) {
        let mut disk=|file:&str,offset:u64,length:u64| {
            crate::engine::memory::allocation(4*1024*1024);
            let path=self.files.out.join(file);
            if let Some(indices)=selected {
                codec::read_projected_range(&path,offset,offset+length,indices,|r| {
                    let t=int64(&r[0]);
                    if t>=start && t<end {
                        let mut full=vec![None;indices.last().unwrap()+1];
                        for (&i,value) in indices.iter().zip(r) {full[i]=value;}
                        consume(full);
                    }
                });
            } else {
                let mut f=File::open(path).unwrap();f.seek(SeekFrom::Start(offset)).unwrap();
                codec::read_stream(f.take(length),|r| {let t=int64(&r[0]);if t>=start && t<end {consume(r);}});
            }
        };
        let mut scan = |blocks: &[Value]| {
            for b in blocks {
                if b["stream"] != name
                    || b["max_time"].as_i64().is_some_and(|t| t < start)
                    || b["min_time"].as_i64().is_some_and(|t| t >= end)
                {
                    continue;
                }
                disk(b["file"].as_str().unwrap(),b["offset"].as_u64().unwrap(),b["length"].as_u64().unwrap());
            }
        };
        if self.read_index.overflow {
            for n in 0..self.next_delta {
                let d = read_delta(&self.files.out, n);
                scan(d["blocks"].as_array().unwrap());
            }
            scan(&self.files.blocks);
        } else {
            scan(&self.files.blocks);
            if let Some(blocks)=self.read_index.streams.get(name) {
                for b in blocks.iter().filter(|b| b.max>=start && b.min<end) {
                    disk(&b.file,b.offset,b.length);
                }
            }
        }
        self.scan_memory(name,start,end,selected,consume);
    }
    fn scan_memory(&self,name:&str,start:i64,end:i64,selected:Option<&[usize]>,mut consume:impl FnMut(Row)) {
        for ((_,stream),rows) in &self.packed {
            if stream==name {for row in rows {if row.time>=start && row.time<end {consume(row.row(selected));}}}
        }
        for job in &self.inflight {
            if job.stream==name {for row in &job.rows {if row.time>=start && row.time<end {consume(row.row(selected));}}}
        }
        let mut consume_pending=|r:&Row| {
            if let Some(indices)=selected {
                let mut row=vec![None;indices.last().unwrap()+1];
                for &i in indices {row[i]=r[i].clone();}consume(row);
            } else {consume(r.clone());}
        };
        for job in &self.inflight {
            if job.stream==name {for r in &job.aux {let t=int64(&r[0]);if t>=start && t<end {consume_pending(r);}}}
        }
        for ((_, stream), rows) in &self.raw {
            if stream == name {
                for r in rows {
                    let t = int64(&r[0]);
                    if t >= start && t < end {
                        consume_pending(r);
                    }
                }
            }
        }
        for (&(second, id), s) in &self.aggregates {
            let t = second * 1_000_000;
            if (!self.labels.is_empty() || id < 4096) && t >= start && t < end {
                match name {
                    "aggregate_state" => consume_pending(&s.row(t, id, false)),
                    "histograms_1s" | SUCCESS_HISTOGRAMS => consume_pending(&hist_row(t, id, s)),
                    _ => {}
                }
            }
        }
    }
}

/// Successful-request response-time histograms, one additive row per group per
/// block (the all-request histogram is left empty). Runs written before this
/// stream existed keep per-second `histograms_1s` rows; readers sum both.
pub const SUCCESS_HISTOGRAMS: &str = "success_histograms";

pub struct ScanPlan {
    out: PathBuf,
    selected: Vec<usize>,
    start: i64,
    end: i64,
    disk: Vec<(std::sync::Arc<str>, u64, u64, i64, i64)>,
    memory: Vec<Row>,
}
impl ScanPlan {
    pub(crate) fn scan_jvm(&self, mut consume: impl FnMut(codec::JvmRow<'_>)) {
        for (file,offset,length,_,_) in &self.disk {
            codec::read_jvm_range(&self.out.join(&**file), *offset, offset+length, &mut |row| {
                let time = match &row {
                    codec::JvmRow::Packed(time,..) => *time,
                    codec::JvmRow::Named(row) => int64(&row[0]),
                };
                if time >= self.start && time < self.end {consume(row);}
            });
        }
        for row in &self.memory {
            consume(codec::JvmRow::Named(row));
        }
    }

    /// Same rows and order as `scan_projected` over [left,right) within the plan.
    pub fn scan(&self,left:i64,right:i64,mut consume:impl FnMut(Row)) {
        let (left,right)=(left.max(self.start),right.min(self.end));
        let width=self.selected.last().unwrap()+1;
        for (file,offset,length,min,max) in &self.disk {
            if *max<left || *min>=right {continue;}
            crate::engine::memory::allocation(4*1024*1024);
            codec::read_projected_range(&self.out.join(&**file),*offset,offset+length,&self.selected,|r| {
                let t=int64(&r[0]);
                if t>=left && t<right {
                    let mut full=vec![None;width];
                    for (&i,value) in self.selected.iter().zip(r) {full[i]=value;}
                    consume(full);
                }
            });
        }
        for r in &self.memory {
            let t=int64(&r[0]);
            if t>=left && t<right {consume(r.clone());}
        }
    }
}

pub(crate) fn sealed_config(root: &Path) -> Value {
    let n = delta_count(root);
    assert!(n > 0, "no checkpoint");
    let state = read_delta(root, n - 1)["state"].clone();
    assert_eq!(
        state["sealed"], true,
        "read-only inspection requires a sealed bundle"
    );
    state["config"].clone()
}

#[cfg(test)]
mod read_index_tests {
    use super::*;
    #[test]
    fn correction_groups_index_matches_streaming_and_block_histograms_sum_exactly() {
        let root=std::env::temp_dir().join(format!("bt-group-index-{}",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&root).unwrap();
        let mut f=LiveFiles::new(&root,10,1024*1024);
        let mut expected=BTreeMap::<u32,Stats>::new();
        for n in 0..24 {
            let mut delta=BTreeMap::new();
            for id in [0,4096] {
                let mut s=Stats::default();s.add_values([Some(n),Some(2),Some(-1),None,Some(4)],Some(n%3!=0));
                expected.entry(id).or_default().merge(&s);delta.insert(id,s);
            }
            f.aggregate(7,&delta);f.checkpoint(json!({}));
        }
        let mut restored=LiveFiles::new(&root,10,1024*1024);restored.restore_checked(false);
        // Corrections read per-second counts and sums; histograms are kept per block.
        let fingerprint=|g:BTreeMap<u32,Stats>| g.into_iter().map(|(id,s)|s.row(7_000_000,id,false)).collect::<Vec<_>>();
        let want=fingerprint(expected.clone());
        for files in [&mut f,&mut restored] {
            // The successful-request histograms over all block rows equal the originals exactly.
            for (stream,id) in [(SUCCESS_HISTOGRAMS.to_string(),0u32),(format!("transaction_{SUCCESS_HISTOGRAMS}"),4096)] {
                let mut success=BTreeMap::<i32,u64>::new();let mut rows=0;
                files.scan_range(&stream,0,i64::MAX,|r| {rows+=1;assert!(stats::hist_decode(r[2].as_ref().unwrap()).is_empty(),"no all-request histogram");
                    for (k,n) in stats::hist_decode(r[3].as_ref().unwrap()) {*success.entry(k).or_default()+=n;}});
                assert_eq!(Hist::from(success),expected[&id].success,"{stream}");
                assert_eq!(rows,24,"one additive row per checkpoint write");
            }
            assert_eq!(fingerprint(files.groups(7)),want);
            files.read_index.overflow=true;
            assert_eq!(fingerprint(files.groups(7)),want);
            files.read_index.overflow=false;
            let mut extra=Stats::default();extra.add_values([Some(99),None,None,None,None],Some(true));
            files.aggregate(7,&BTreeMap::from([(0,extra)]));
            let pending=fingerprint(files.groups(7));
            files.read_index.overflow=true;assert_eq!(fingerprint(files.groups(7)),pending);
            assert!(files.groups(8).is_empty());
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn indexed_pending_checkpoint_restore_and_budget_fallback_match() {
        let root=std::env::temp_dir().join(format!("bt-read-index-{}",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&root).unwrap();
        let mut files=LiveFiles::new(&root,1,1024*1024);
        files.raw(100,0,0,Some(7),Some(true));
        files.checkpoint(json!({}));
        files.raw(1_000_100,0,0,Some(9),Some(false));
        let scan=|f:&LiveFiles| {let mut rows=vec![];f.scan_range("requests_raw",0,2_000_000,|r|rows.push(r));rows.sort();rows};
        let expected=scan(&files);
        let check_projection=|f:&LiveFiles| {
            for (start,end) in [(0,2_000_000),(100,1_000_100),(1_000_100,2_000_000)] {
                let mut full=vec![];f.scan_range("requests_raw",start,end,|mut r| {for i in [2,3,4,5] {r[i]=None;}full.push(r);});full.sort();
                let mut projected=vec![];f.scan_projected("requests_raw",start,end,&[0,1,6],|r|projected.push(r));projected.sort();
                assert_eq!(full,projected);
                let mut numeric=vec![];f.scan_numeric("requests_raw",start,end,&[0,1,6],|r|numeric.push(r.to_vec()));numeric.sort();
                let mut expected:Vec<_>=full.iter().map(|r|vec![r[0].as_ref().map(|v|i64v(v)),r[1].as_ref().map(|v|i32v(v) as i64),r[6].as_ref().map(|v|i32v(v) as i64)]).collect();expected.sort();
                assert_eq!(numeric,expected);
            }
        };
        check_projection(&files);
        files.checkpoint(json!({}));
        assert_eq!(scan(&files),expected);
        let mut restored=LiveFiles::new(&root,1,1024*1024);
        restored.restore_checked(false);
        assert_eq!(scan(&restored),expected);check_projection(&restored);
        restored.read_index.overflow=true;
        assert_eq!(scan(&restored),expected);check_projection(&restored);
        let mut index=ReadIndex::default();
        let block=json!({"stream":"requests_raw","file":"test.breaktest-db","offset":0,"length":1});
        for _ in 0..100000 {index.extend(std::slice::from_ref(&block));}
        assert!(index.overflow && index.streams.is_empty() && index.filenames.is_empty());
        let mut compact=ReadIndex::default();
        for _ in 0..22000 {compact.extend(std::slice::from_ref(&block));}
        assert!(!compact.overflow && compact.bytes<INDEX_BUDGET);
        assert_eq!(compact.filenames.len(),1);
        let entries=&compact.streams["requests_raw"];
        assert!(std::sync::Arc::ptr_eq(&entries[0].file,&entries[21999].file));
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)] mod packing_tests {
    use super::*;
    #[test] fn packed_cells_and_projection_preserve_null_zero_and_extremes() {
        let row=vec![i64cell(123456789),i32cell(42),None,i32cell(0),i32cell(i32::MIN),i32cell(-1),i32cell(i32::MAX)];
        let packed=PackedRaw::from_row(&row);assert_eq!(packed.row(None),row);
        let projected=packed.row(Some(&[0,1,6]));assert_eq!(projected[6],row[6]);assert!(projected[2..6].iter().all(Option::is_none));
    }
    #[test] fn pressure_does_not_flush_unrelated_one_second_aggregates() {
        let root=std::env::temp_dir().join(format!("bt-pressure-{}",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));fs::create_dir(&root).unwrap();
        let mut f=LiveFiles::new(&root,10,2048);let mut stats=Stats::default();let mut row=vec![None;7];row[6]=i32cell(7);stats.add(&row,Some(true));
        f.aggregate(0,&BTreeMap::from([(0,stats)]));
        for i in 0..30 {f.raw(i,0,0,Some(i as i32),Some(true));}
        // Pressure hands raw rows to background encoders; they stay readable meanwhile.
        let mut count=0;f.scan_range("requests_raw",0,1_000_000,|_|count+=1);assert_eq!(count,30);
        f.publish_encoded(true);assert!(f.inflight.is_empty());
        assert!(!f.files.blocks.is_empty());assert!(f.files.blocks.iter().all(|b|b["stream"]!="aggregate_state"));
        assert!(f.aggregates.contains_key(&(0,0)));
        let mut count=0;f.scan_range("requests_raw",0,1_000_000,|_|count+=1);assert_eq!(count,30);
        f.checkpoint(json!({}));let mut restored=LiveFiles::new(&root,10,2048);restored.restore_checked(false);
        let mut count=0;restored.scan_range("requests_raw",0,1_000_000,|_|count+=1);assert_eq!(count,30);assert_eq!(restored.groups(0)[&0].count,1);
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod segment_tests {
    use super::*;
    #[test]
    fn rotated_segments_in_one_checkpoint_remain_readable() {
        let root=std::env::temp_dir().join(format!("bt-rotate-{}",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&root).unwrap();let mut f=LiveFiles::new(&root,1,1024*1024);
        f.raw(0,0,0,Some(1),Some(true));f.flush(i64::MAX);f.files.close("segment");
        f.raw(1_000_000,0,0,Some(2),Some(true));f.checkpoint(json!({}));drop(f);
        assert_eq!(read_delta(&root,0)["files"].as_array().unwrap().len(),2);
        let mut restored=LiveFiles::new(&root,1,1024*1024);restored.restore();
        let mut rows=vec![];restored.scan_range("requests_raw",0,2_000_000,|r|rows.push(r));assert_eq!(rows.len(),2);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn shared_extents_preserve_prefixes_streams_and_recover_unpublished_tail() {
        let root=std::env::temp_dir().join(format!("bt-segments-{}",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&root).unwrap();
        let mut f=LiveFiles::new(&root,1,1024*1024);
        let schema=vec![("time".into(),"timestamp with time zone".into()),("value".into(),"integer".into())];
        for n in 0..20 {
            f.raw(n*1_000_000,0,0,Some(n as i32),Some(true));
            f.auxiliary("aux",vec![vec![i64cell(n*1_000_000),i32cell(n as i32)]],schema.clone());
            f.checkpoint(json!({"n":n}));
        }
        let segments:Vec<_>=fs::read_dir(&root).unwrap().flatten().filter(|e|e.path().extension().is_some_and(|x|x=="breaktest-db")).collect();
        assert_eq!(segments.len(),1);

        let path=segments[0].path();let published=fs::read(&path).unwrap();
        assert_eq!(read_delta(&root,19)["files"][0]["full_sha256"],hex::encode(Sha256::digest(&published)));
        let mut reader=LiveFiles::new(&root,1,1024*1024);reader.restore_checked(false);
        for stream in ["requests_raw","aux"] {
            let mut rows=vec![];reader.scan_range(stream,0,20_000_000,|r|rows.push(r));assert_eq!(rows.len(),20);
            for (n,row) in rows.iter().enumerate() {assert_eq!(int64(&row[0]),n as i64*1_000_000);}
        }
        f.raw(21_000_000,0,0,Some(99),Some(false));f.flush(i64::MAX);
        assert!(fs::metadata(&path).unwrap().len()>published.len() as u64);
        assert_eq!(&fs::read(&path).unwrap()[..published.len()],published.as_slice());
        drop(f);drop(reader);
        let mut read_only=LiveFiles::new(&root,1,1024*1024);read_only.restore_checked(false);
        let mut read_only_count=0;read_only.scan_range("requests_raw",0,30_000_000,|_|read_only_count+=1);
        assert_eq!(read_only_count,20);assert!(fs::metadata(&path).unwrap().len()>published.len() as u64);
        drop(read_only);
        let mut recovered=LiveFiles::new(&root,1,1024*1024);assert_eq!(recovered.restore(),Some(json!({"n":19})));
        assert_eq!(fs::read(&path).unwrap(),published);
        recovered.raw(22_000_000,0,0,Some(22),Some(true));recovered.checkpoint(json!({"n":22}));
        let mut count=0;recovered.scan_range("requests_raw",0,30_000_000,|_|count+=1);assert_eq!(count,21);
        drop(recovered);
        // Corruption of committed bytes must fail recovery, not be treated as a tail.
        let mut bytes=published;bytes[0]^=1;fs::write(&path,bytes).unwrap();
        assert!(std::panic::catch_unwind(||LiveFiles::new(&root,1,1024*1024).restore()).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)] mod async_checkpoint_tests {
    use super::*;
    #[test]
    fn urgent_publication_runs_before_queued_encodes() {
        let pool=Pool::start(1);
        let (gate,blocked)=std::sync::mpsc::channel::<()>();
        let (done,finished)=std::sync::mpsc::channel();
        let order=std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        pool.submit(false,Box::new(move||{blocked.recv().unwrap();}));
        for (urgent,name) in [(false,"encode-1"),(false,"encode-2"),(true,"publish")] {
            let (order,done)=(order.clone(),done.clone());
            pool.submit(urgent,Box::new(move||{order.lock().unwrap().push(name);done.send(()).unwrap();}));
        }
        gate.send(()).unwrap();
        for _ in 0..3 {finished.recv_timeout(std::time::Duration::from_secs(10)).unwrap();}
        assert_eq!(*order.lock().unwrap(),["publish","encode-1","encode-2"]);
    }
    #[test]
    fn encoder_panic_keeps_its_original_message() {
        let job=PackedJob {stream:"s".into(),rows:vec![],aux:vec![],columns:vec![],charge:0,blocks:Default::default(),done:Default::default()};
        *job.blocks.lock().unwrap()=Some(std::panic::catch_unwind(||->Vec<EncodedBlock>{panic!("disk full while encoding")}));
        let Err(payload)=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||job.take(true))) else {panic!("encoder failure was swallowed")};
        assert_eq!(payload.downcast_ref::<&str>().copied(),Some("disk full while encoding"));
    }
    #[test]
    fn failed_publication_does_not_strand_administrative_discard() {
        let root=std::env::temp_dir().join(format!("bt-async-fail-{}",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));fs::create_dir(&root).unwrap();
        let moved=root.with_extension("moved");
        let mut f=LiveFiles::new(&root,10,usize::MAX);f.asynchronous=true;
        f.raw(100,0,0,Some(7),Some(true));f.begin_checkpoint(json!({}));
        // Real I/O failure: the destination disappears before publication.
        crate::platform::publish(&root,&moved).unwrap();
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(||f.finish_checkpoint(true))).is_err());
        assert!(f.pending_checkpoint.is_none());f.wait_publication();
        fs::remove_dir_all(moved).unwrap();
    }
    #[test]
    fn checkpoint_cut_keeps_live_tail_visible_and_recovery_exact() {
        let root=std::env::temp_dir().join(format!("bt-async-cut-{}",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));fs::create_dir(&root).unwrap();
        let mut f=LiveFiles::new(&root,10,usize::MAX);f.asynchronous=true;
        f.raw(100,0,0,Some(7),Some(true));
        let mut stats=Stats::default();stats.add_values([Some(7),None,None,None,None],Some(true));
        f.aggregate(0,&BTreeMap::from([(0,stats)]));
        f.begin_checkpoint(json!({"cut":1}));
        // Hold a job's ready result back deterministically. Polling must not wait.
        let job=f.inflight[0].clone();let held=job.take(true).unwrap();
        assert!(!f.finish_checkpoint(false));
        f.raw(1_000_100,1,1,Some(9),Some(false));
        let scan=|f:&LiveFiles|{let mut rows=vec![];f.scan_range("requests_raw",0,2_000_000,|r|rows.push(r));rows.sort();rows};
        assert_eq!(scan(&f).len(),2);assert_eq!(f.groups(0)[&0].count,1);
        *job.blocks.lock().unwrap()=Some(Ok(held));job.done.notify_all();
        f.finish_checkpoint(true);
        assert_eq!(scan(&f).len(),2);assert_eq!(f.groups(0)[&0].count,1);
        // Read-only reopening sees precisely the cut, not the newer accepted row.
        let mut old=LiveFiles::new(&root,10,usize::MAX);
        assert_eq!(old.restore_checked(false).unwrap()["cut"],1);
        assert_eq!(scan(&old).len(),1);assert_eq!(old.series.rows.len(),1);
        f.checkpoint(json!({"cut":2}));
        let mut new=LiveFiles::new(&root,10,usize::MAX);
        assert_eq!(new.restore_checked(false).unwrap()["cut"],2);
        assert_eq!(scan(&new),scan(&f));assert_eq!(new.series.rows.len(),2);
        fs::remove_dir_all(root).unwrap();
    }
}

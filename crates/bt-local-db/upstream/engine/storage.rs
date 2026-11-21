//! Shared block, segment and persisted-index writer used by offline and direct ingestion.
use super::*;
use std::io::{Seek, SeekFrom};

pub(super) struct Files {
    pub(super) shared_segments: bool,
    pub(super) segment: Option<PathBuf>,
    pub(super) out: PathBuf,
    pub(super) mode: String,
    pub(super) level: i32,
    pub(super) open: BTreeMap<String, Writer>,
    pub(super) entries: Vec<(String, PathBuf)>,
    pub(super) schemas: BTreeMap<String, Vec<(String, String)>>,
    pub(super) blocks: Vec<Value>,
}
impl Files {
    pub(super) fn persist_index(&self) -> Value {
        let mut by_stream = BTreeMap::<String, Vec<&Value>>::new();
        for b in &self.blocks {
            by_stream
                .entry(b["stream"].as_str().unwrap().into())
                .or_default()
                .push(b);
        }
        let mut streams = BTreeMap::new();
        let mut total = 0;
        for (stream, blocks) in by_stream {
            let raw = serde_json::to_vec(&blocks).unwrap();
            let encoded = zstd::encode_all(raw.as_slice(), 3).unwrap();
            let name = format!("index-{stream}.json.zstd");
            let mut f = File::options()
                .write(true)
                .create_new(true)
                .open(self.out.join(&name))
                .unwrap();
            f.write_all(&encoded).unwrap();
            f.sync_all().unwrap();
            total += encoded.len();
            streams.insert(stream,json!({"file":name,"bytes":encoded.len(),"decoded_bytes":raw.len(),"sha256":hex::encode(Sha256::digest(&encoded))}));
        }
        json!({"streams":streams,"bytes":total})
    }
    pub(super) fn write(&mut self, name: &str, rows: &[Row], c: Vec<(String, String)>) {
        // Physical group ranges only; no coarser temporal aggregates.
        if self.mode == "breaktest-db" && name == "aggregate_state" {
            let mut ranges = BTreeMap::<i32, Vec<Row>>::new();
            for row in rows {
                ranges
                    .entry(i32v(row[1].as_ref().unwrap()) / 32)
                    .or_default()
                    .push(row.clone());
            }
            for (_, mut rows) in ranges {
                rows.sort_unstable_by_key(|r| (i32v(r[1].as_ref().unwrap()), int64(&r[0])));
                self.write_block(name, &rows, c.clone());
            }
        } else {
            self.write_block(name, rows, c);
        }
    }
    pub(super) fn write_block(&mut self, name: &str, rows: &[Row], c: Vec<(String, String)>) {
        let _profile=crate::engine::profile::span("encode_block");
        if rows.is_empty() {
            return;
        }
        // One-second aggregation is already complete. Split only the physical
        // encoding so every block obeys the decoder's allocation bound.
        if self.mode == "breaktest-db" && rows.len() > codec::MAX_ROWS {
            for part in rows.chunks(codec::MAX_ROWS) {
                self.write_block(name, part, c.clone());
            }
            return;
        }
        self.schemas.insert(name.into(), c.clone());
        self.ensure_open(name,&c);
        let key = if self.shared_segments { "segment" } else { name };
        let size = match self.open.get_mut(key).unwrap() {
            Writer::Columns(f) => {
                let offset = f.metadata().unwrap().len();
                codec::write(f, rows, &c, self.level);
                let end = f.metadata().unwrap().len();
                let path = &self
                    .entries
                    .iter()
                    .rev()
                    .find(|(n, _)| n == key)
                    .unwrap()
                    .1;
                let times: Vec<_> = if c[0].1 == "timestamp with time zone" {
                    rows.iter()
                        .filter_map(|r| r[0].as_ref().map(|x| i64v(x)))
                        .collect()
                } else {
                    vec![]
                };
                let ids = if c
                    .get(1)
                    .is_some_and(|x| x.0 == "group_id" || x.0 == "series_id")
                {
                    rows.iter()
                        .map(|r| i32v(r[1].as_ref().unwrap()))
                        .collect::<std::collections::BTreeSet<_>>()
                } else {
                    Default::default()
                };
                self.blocks.push(json!({"stream":name,"file":path.file_name().unwrap().to_str().unwrap(),"offset":offset,"length":end-offset,"rows":rows.len(),"min_time":times.iter().min(),"max_time":times.iter().max(),"ids":ids}));
                end
            }
            #[cfg(feature = "experiments")]
            Writer::Parquet(w) => {
                parquet_append(w, rows, &c);
                w.bytes_written() as u64
            }
        };
        if size >= 128 * 1024 * 1024 {
            self.close(key)
        }
    }
    fn ensure_open(&mut self,name:&str,_c:&[(String,String)]) {
        let name = if self.shared_segments { "segment" } else { name };
        if !self.open.contains_key(name) {
            let p = self.out.join(format!(
                "{name}-{}-{}.{}",
                self.entries.len(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                self.mode
            ));
            let w = if self.mode == "breaktest-db" {
                Writer::Columns(
                    File::options()
                        .write(true)
                        .create_new(true)
                        .open(&p)
                        .unwrap(),
                )
            } else {
                #[cfg(feature = "experiments")]
                { Writer::Parquet(parquet_level(&p, &_c, self.level)) }
                #[cfg(not(feature = "experiments"))]
                { panic!("only BreakTest DB columns are supported") }
            };
            if self.shared_segments { self.segment = Some(p.clone()); }
            self.entries.push((name.into(), p));
            self.open.insert(name.into(), w);
        }
        // The active segment survives checkpoints, but each delta lists only
        // the newly appended extent. Never overwrite a published byte.
        if self.shared_segments {
            let p = self.segment.as_ref().unwrap();
            if !self.entries.iter().any(|(_, path)| path == p) {
                self.entries.push((name.into(), p.clone()));
            }
        }
    }
    pub(super) fn write_packed(&mut self,name:&str,rows:&[live::PackedRaw]) {
        if rows.is_empty() {return;}
        let block=live::encode_packed(self.level,rows,(0..rows.len() as u32).collect());
        self.append_encoded(name,block);
    }
    /// Append a block encoded by `live::encode_packed` and publish its metadata.
    pub(super) fn append_encoded(&mut self,name:&str,block:live::EncodedBlock) {
        self.append_columns(name,block,raw_columns());
    }
    pub(super) fn append_columns(&mut self,name:&str,block:live::EncodedBlock,c:Vec<(String,String)>) {
        let _profile=crate::engine::profile::span("append_block");
        assert_eq!(self.mode,"breaktest-db");self.schemas.insert(name.into(),c.clone());self.ensure_open(name,&c);
        let key=if self.shared_segments {"segment"} else {name};
        let f = match self.open.get_mut(key).unwrap() { Writer::Columns(f) => f, #[cfg(feature = "experiments")] _ => unreachable!() };
        let offset=f.metadata().unwrap().len();f.write_all(&block.bytes).unwrap();let end=offset+block.bytes.len() as u64;
        let path=&self.entries.iter().rev().find(|(n,_)|n==key).unwrap().1;
        self.blocks.push(json!({"stream":name,"file":path.file_name().unwrap().to_str().unwrap(),"offset":offset,"length":end-offset,"rows":block.rows,"min_time":block.min_time,"max_time":block.max_time,"ids":block.ids}));
        if end>=128*1024*1024 {self.close(key);}
    }
    pub(super) fn close(&mut self, name: &str) {
        match self.open.remove(name).unwrap() {
            Writer::Columns(f) => f.sync_all().unwrap(),
            #[cfg(feature = "experiments")]
            Writer::Parquet(w) => {
                w.close().unwrap();
                let p = &self
                    .entries
                    .iter()
                    .rev()
                    .find(|(n, _)| n == name)
                    .unwrap()
                    .1;
                File::open(p).unwrap().sync_all().unwrap();
            }
        }
    }
    pub(super) fn scan(&self, name: &str, mut f: impl FnMut(Row)) {
        if self.mode == "breaktest-db" && !self.blocks.is_empty() {
            for b in self.blocks.iter().filter(|b| b["stream"] == name) {
                let mut file=File::open(self.out.join(b["file"].as_str().unwrap())).unwrap();
                file.seek(SeekFrom::Start(b["offset"].as_u64().unwrap())).unwrap();
                codec::read_stream(file.take(b["length"].as_u64().unwrap()), &mut f);
            }
            return;
        }
        for (_, p) in self.entries.iter().filter(|(n, _)| n == name) {
            if self.mode == "breaktest-db" {
                codec::read(p, &mut f)
            } else {
                #[cfg(not(feature = "experiments"))]
                panic!("only BreakTest DB columns are supported");
                #[cfg(feature = "experiments")]
                { let reader = SerializedFileReader::new(File::open(p).unwrap()).unwrap();
                for r in reader.get_row_iter(None).unwrap() {
                    f(r.unwrap()
                        .into_columns()
                        .into_iter()
                        .map(|(_, v)| match v {
                            Field::Null => None,
                            Field::Int(x) => i32cell(x),
                            Field::Long(x) => i64cell(x),
                            Field::Bool(x) => Some(vec![x as u8]),
                            Field::Double(x) => Some(x.to_be_bytes().to_vec()),
                            Field::Bytes(x) => Some(x.data().to_vec()),
                            _ => panic!("field"),
                        })
                        .collect())
                } }
            }
        }
    }
}

pub(super) mod live;

pub(crate) mod checkpoints;

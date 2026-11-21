//! Full BreakTest binary COPY multipart ingress into the watermark state machine.
//! No SQL connection and no alternate persistence engine.
use super::*;
// Untrusted transport bounds, not run-size limits: producers split work into
// many batches. The HTTP layer enforces the body cap before allocating it.
pub(super) const FULL_WIRE: usize = 8 * 1024 * 1024;
const FULL_DECODED: usize = 32 * 1024 * 1024;
const FULL_WINDOW_LOG: u32 = 18;
pub(super) struct Decoded {
    tables:BTreeMap<String,Vec<Row>>,
    labels:Vec<Row>, label_ids:Vec<u32>,
    records:Vec<Record>,
    series:Vec<Row>, series_hash:Vec<u64>, packed:Vec<storage::live::PackedRaw>,
    groups:BTreeMap<i64,BTreeMap<u32,Stats>>,
    charts:(chart_aggregates::Groups,chart_aggregates::Groups),
    jvm:Vec<Row>,
    errors:Vec<Row>,
}
impl Decoded {
    fn decode(body:&[u8],schema:&Value)->Self {

        // Hash buckets retain owned keys only once. Always compare actual keys
        // after hashing, so collisions cannot merge distinct series.
        fn id(cells:&[Option<&[u8]>],indices:&[usize],keys:&mut Vec<Row>,hashes:&mut Vec<u64>,map:&mut HashMap<u64,Vec<u32>,crate::engine::FxBuild>)->u32 {
            let hash=storage::live::key_hash(indices.iter().map(|&i|cells[i]));
            let bucket=map.entry(hash).or_default();
            if let Some(&id)=bucket.iter().find(|&&id|keys[id as usize].iter().zip(indices).all(|(v,&i)|v.as_deref()==cells[i])){return id;}
            let id=keys.len() as u32;keys.push(indices.iter().map(|&i|cells[i].map(<[u8]>::to_vec)).collect());hashes.push(hash);bucket.push(id);id
        }
        let mut d=Self{tables:BTreeMap::new(),labels:vec![],label_ids:vec![],records:vec![],series:vec![],series_hash:vec![],packed:vec![],groups:BTreeMap::new(),charts:Default::default(),jvm:vec![],errors:vec![]};
        let mut label_hashes=vec![];
        let mut labels=HashMap::default();let mut series=HashMap::default();
        let mut expanded_bytes = 0;
        crate::wire::visit(body,schema,FULL_DECODED,FULL_WINDOW_LOG,|table,r| {
            if table == "jvm_samples" {
                let out = d.tables.entry("runtime_metrics".into()).or_default();
                let dimensions = r[..5].iter().flatten().map(|v| v.len()).sum::<usize>();
                for (index, &(name, unit)) in codec::jvm::METRICS.iter().enumerate() {
                    if let Some(value) = r[5 + index] {
                        expanded_bytes += dimensions + name.len() + unit.len() + 8 + 6 + 9 * std::mem::size_of::<Option<Vec<u8>>>();
                        assert!(expanded_bytes <= FULL_DECODED, "JVM sample batch budget");
                        out.push([r[0],r[1],r[2],r[3],Some(b"jmeter"),Some(name),Some(value),Some(unit),r[4]]
                            .into_iter().map(|v| v.map(<[u8]>::to_vec)).collect());
                    }
                }
                return;
            }
            if table!="requests_raw" {d.tables.entry(table.into()).or_default().push(r.iter().map(|v|v.map(<[u8]>::to_vec)).collect());return;}
            let label=id(r,&[4,3],&mut d.labels,&mut label_hashes,&mut labels);let series=id(r,&[4,3,5,8,2,1],&mut d.series,&mut d.series_hash,&mut series);
            let packed=storage::live::PackedRaw::from_borrowed(r,series as i32);
            d.groups.entry(packed.time.div_euclid(1_000_000)).or_default().entry(label).or_default().add_values([11,10,9,7,6].map(|i|r[i].map(i32v)),r[5].map(|v|v[0]!=0));
            d.label_ids.push(label);d.packed.push(packed);
        });
        d.charts=chart_aggregates::prepare(&d.packed,&d.series,d.tables.get("transactions").map_or(&[],Vec::as_slice));
        d.jvm=metric_charts::jvm_rows(d.tables.get("runtime_metrics").map_or(&[],Vec::as_slice));
        d.errors=error_groups::stream_rows(d.tables.get("requests_error").map_or(&[],Vec::as_slice));d.prepare_records();d
    }
    fn prepare_records(&mut self) {
        self.records=self.packed.iter().enumerate().map(|(offset,r)|Record{
            source:0,seq:0,offset:offset as u32,kind:0,time:r.time,sampler:self.label_ids[offset],value:r.response(),success:self.series[r.series as usize][2].as_ref().map(|v|v[0]!=0),full:None
        }).collect();
        self.label_ids.clear();self.label_ids.shrink_to_fit();
    }
    pub(super) fn request_count(&self)->usize {self.packed.len()}
    pub(super) fn prepare(mut tables:BTreeMap<String,Vec<Row>>,run_id:&str)->Self {
        let _profile=crate::engine::profile::span("batch_prepare");
        let mut labels=vec![];let mut label_ids=vec![];let mut series=vec![];let mut packed=vec![];
        let mut groups=BTreeMap::<i64,BTreeMap<u32,Stats>>::new();
        let mut label_map=HashMap::new();let mut series_map=HashMap::new();
        let raw=tables.remove("requests_raw").unwrap_or_default();
        for r in &raw {
            assert_eq!(r[1].as_deref(),Some(run_id.as_bytes()),"run identity");
            let label_key=[4,3].map(|i|r[i].as_deref());
            let label=*label_map.entry(label_key).or_insert_with(|| {let id=labels.len() as u32;labels.push(vec![r[4].clone(),r[3].clone()]);id});
            label_ids.push(label);
            let series_key=[4,3,5,8,2,1].map(|i|r[i].as_deref());
            let id=*series_map.entry(series_key).or_insert_with(|| {let id=series.len() as i32;series.push([4,3,5,8,2,1].map(|i|r[i].clone()).to_vec());id});
            packed.push(storage::live::PackedRaw::from_full(r,id));
            groups.entry(int64(&r[0]).div_euclid(1_000_000)).or_default().entry(label).or_default()
                .add_values([11,10,9,7,6].map(|i|r[i].as_ref().map(|v|i32v(v))),r[5].as_ref().map(|v|v[0]!=0));
            crate::engine::memory::row();
        }
        let charts=chart_aggregates::prepare(&packed,&series,tables.get("transactions").map_or(&[],Vec::as_slice));
        let series_hash=series.iter().map(|k:&Row|storage::live::key_hash(k.iter().map(Option::as_deref))).collect();
        let jvm=metric_charts::jvm_rows(tables.get("runtime_metrics").map_or(&[],Vec::as_slice));
        let errors=error_groups::stream_rows(tables.get("requests_error").map_or(&[],Vec::as_slice));
        let mut d=Self{tables,labels,label_ids,series,series_hash,packed,groups,charts,jvm,errors,records:vec![]};d.prepare_records();d
    }
}

/// Decompress and validate a batch without run state, so the service can run it
/// outside the run's write lock (concurrent with queries and other sources).
pub(super) fn decode_full(run_id: &str, boundary: &str, body: &[u8]) -> Result<Decoded> {
    let _profile=crate::engine::profile::span("full_decode");
    if body.len() > FULL_WIRE {
        return Err("413 batch budget".into());
    }
    if boundary.len() > 128 || boundary.is_empty() {
        return Err("400 invalid multipart boundary".into());
    }
    let mut schema: Value = serde_json::from_str(include_str!("wire-schema.json")).unwrap();
    schema["boundary"] = json!(boundary);
    schema["fixture_manifest"]["run_id"] = json!(run_id);
    std::panic::catch_unwind(|| {
        crate::engine::memory::allocation(64*1024*1024);
        Decoded::decode(body,&schema)
    })
    .map_err(|_| "400 invalid full binary batch".into())
}
impl State {
    pub(super) fn accept_full(
        &mut self,
        source: usize,
        epoch: u64,
        seq: u64,
        boundary: &str,
        body: &[u8],
    ) -> Result<Value> {
        let decoded=self.config["run_id"].as_str().map(|run|decode_full(run,boundary,body));
        self.accept_decoded(source, epoch, seq, boundary, body, decoded)
    }
    /// `decoded` is `decode_full` of this body for this run; its error is reported
    /// only after the retry check, so an acknowledged retry still succeeds.
    pub(super) fn accept_decoded(
        &mut self,
        source: usize,
        epoch: u64,
        seq: u64,
        boundary: &str,
        body: &[u8],
        decoded: Option<Result<Decoded>>,
    ) -> Result<Value> {
        let _profile=crate::engine::profile::span("full_ingest");
        if self.engine.is_none() || self.config["run_id"].as_str().is_none() {
            return Err("409 full-schema run required".into());
        }
        if body.len() > FULL_WIRE {
            return Err("413 batch budget".into());
        }
        if boundary.len() > 128 || boundary.is_empty() {
            return Err("400 invalid multipart boundary".into());
        }
        if source >= self.sources.len() || self.sources[source].epoch != epoch {
            return Err("409 source epoch".into());
        }
        let digest_input = [boundary.as_bytes(), body].concat();
        // An acknowledged retry must not fail because later batches filled admission.
        if let Some(old) = self.receipts.get(&(source, seq)) {
            return if old["hash"] == hex::encode(Sha256::digest(&digest_input)) {
                Ok(
                    json!({"accepted":seq,"duplicate":true,"durable":seq<=self.checkpoint_seq[source]}),
                )
            } else {
                Err("409 conflicting sequence".into())
            };
        }
        // Adopt a finished background checkpoint first: it releases backlog.
        self.poll_checkpoint();
        self.backlog_admits()?;
        let prepared = decoded.ok_or("409 full-schema run required")??;
        let jvm=prepared.jvm;let errors=prepared.errors;
        let decoded=prepared.tables;
        let schema: Value = serde_json::from_str(include_str!("wire-schema.json")).unwrap();
        let run = self.config["run_id"].as_str().unwrap().as_bytes();
        let origin = self.config["origin_us"].as_i64().unwrap_or(0);
        for rows in decoded.values() {
            for row in rows {
                if row.len() < 2
                    || row[0].as_ref().is_none_or(|r| r.len() != 8)
                    || row[1].as_deref() != Some(run)
                {
                    return Err("400 run identity or timestamp".into());
                }
                let t = int64(&row[0]);
                if t < origin
                    || t >= MAX_SECONDS * 1_000_000
                {
                    return Err("400 event time outside run".into());
                }
            }
        }
        if prepared.packed.iter().any(|r|r.time<origin || r.time>=MAX_SECONDS*1_000_000) {return Err("400 event time outside run".into());}
        let last_time = decoded.values().flatten().map(|r| int64(&r[0])).chain(prepared.packed.iter().map(|r|r.time)).max();
        let aux_charge = decoded
            .values()
            .flatten()
            .map(|r| 24 + r.len() * 24 + r.iter().flatten().map(Vec::len).sum::<usize>())
            .sum::<usize>();
        // A busy run can starve the timer's try_write. Make byte/age-triggered
        // checkpoints progress from the ingestion owner before rejecting a
        // batch for exposure that a checkpoint would release.
        if !self.checkpoint_paused && self.sources.iter().all(|s|s.reconciled)
            && (self.exposure as u64 >= self.setting("checkpoint_exposure_bytes",u64::MAX)
                || self.last_checkpoint.elapsed().as_millis() >= self.setting("checkpoint_ms",10000) as u128
                || self.coalesced_checkpoint_due()) {
            self.request_checkpoint()?;
        }
        self.poll_checkpoint();
        let label_span=crate::engine::profile::span("full_label");
        let mut records = prepared.records;
        // One global dictionary lookup per distinct label, not per sample.
        let ids:Vec<_>=prepared.labels.into_iter().map(|key|self.engine.as_mut().unwrap().label(key)).collect::<Result<_>>()?;
        let groups=prepared.groups.into_iter().map(|(sec,g)|(sec,g.into_iter().map(|(id,s)|(ids[id as usize],s)).collect())).collect();
        for r in &mut records {r.source=source;r.seq=seq;r.sampler=ids[r.sampler as usize];}
        // Boundary is part of the retry identity, not just the compressed bytes.
        drop(label_span);
        let apply_span=crate::engine::profile::span("full_apply");
        let result = self.accept_prepared_records(source, epoch, seq, &digest_input, records, Some((prepared.series,prepared.series_hash,prepared.packed,groups)))?;
        drop(apply_span);
        let _aux_span=crate::engine::profile::span("full_aux");
        if result["duplicate"] != true {
            chart_aggregates::late_prepared(self,prepared.charts.0,prepared.charts.1);
            for (name, rows) in decoded {
                let range=rows.iter().map(|r|int64(&r[0])).fold(None,|range:Option<(i64,i64)>,t|Some(range.map_or((t,t+1),|(a,b)|(a.min(t),b.max(t+1)))));
                if name=="transactions" {transaction_summary::index_rows(self,&rows);}
                self.engine
                    .as_mut()
                    .unwrap()
                    .auxiliary(&name, rows, cols(&schema, &name));
                if let Some((a,b))=range {self.chart_changes.note(a,b);}
            }
            if self.config[metric_charts::JVM_FLAG]==true && !jvm.is_empty() {
                self.engine.as_mut().unwrap().auxiliary(metric_charts::JVM_STREAM,jvm,metric_charts::jvm_columns());
            }
            if self.config[error_groups::FLAG]==true && !errors.is_empty() {
                self.engine.as_mut().unwrap().auxiliary(error_groups::STREAM,errors,error_groups::stream_columns());
            }
            if let Some(t) = last_time {
                self.sources[source].last_time = self.sources[source].last_time.max(t);
            }
            self.exposure += aux_charge;
            self.oldest.get_or_insert_with(Instant::now);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod prepared_tests {
    use super::*;
    #[test]
    fn jvm_and_virtual_user_chart_reductions_match_raw_rows_live_and_after_restore() {
        let root=std::env::temp_dir().join(format!("bt-jvm-agg-{}",now_inc()));fs::create_dir(&root).unwrap();
        let cfg=json!({"epochs":[1,1],"run_id":"tail","origin_us":0,"block_seconds":10,"grace_ms":600_000,"jvm_aggregates_v1":true});
        let mut s=State::empty(&root,cfg.clone()).unwrap();s.checkpoint().unwrap();s.enable_async_checkpoints();
        let metric=|t:i64,node:&str,name:&str,value:Option<f64>|vec![i64cell(t),Some(b"tail".to_vec()),Some(b"loc".to_vec()),(!node.is_empty()).then(||node.as_bytes().to_vec()),
            Some(b"jmeter".to_vec()),Some(name.as_bytes().to_vec()),value.map(|v|v.to_be_bytes().to_vec()),Some(b"percent".to_vec()),Some(b"jmeter".to_vec())];
        let vu=|t:i64,node:&str,active:i32|vec![i64cell(t),Some(b"tail".to_vec()),Some(b"loc".to_vec()),Some(node.as_bytes().to_vec()),i32cell(active),i32cell(0),i32cell(0)];
        let heap="jvm_heap_used_percent";
        let batches=[
            (0,1,vec![metric(100_000,"a",heap,Some(10.)),metric(600_000,"a",heap,Some(30.)),metric(700_000,"a","jvm_thread_count",Some(999.)),metric(1_200_000,"a",heap,None)],vec![vu(100_000,"a",5),vu(500_000,"a",7)]),
            (1,1,vec![metric(1_500_000,"b",heap,Some(50.)),metric(2_100_000,"",heap,Some(20.)),metric(2_200_000,"b",heap,Some(f64::NAN))],vec![vu(200_000,"b",3),vu(1_100_000,"b",4)]),
            // A later batch for an already-seen node-second merges into it.
            (0,2,vec![metric(900_000,"a",heap,Some(50.)),metric(2_400_000,"a",heap,Some(70.))],vec![vu(1_100_000,"a",2)]),
        ];
        for (source,seq,metrics,vus) in batches {
            let d=Decoded::prepare(BTreeMap::from([("runtime_metrics".into(),metrics),("virtual_users".into(),vus)]),"tail");
            s.accept_decoded(source,1,seq,"b",&[source as u8,seq as u8],Some(Ok(d))).unwrap();
        }
        let run=|s:&State,q:&Value|s.read_deferred(q).unwrap().expect("deferred chart")().unwrap()["rows"].clone();
        let check=|s:&State| {
            let mut stored=0;s.engine.as_ref().unwrap().scan_range(metric_charts::JVM_STREAM,0,i64::MAX,|_|stored+=1);
            assert_eq!(stored,7,"one row per node-second per batch, not per metric row; reads merge them");
            for (start,end,width) in [(0,3_000_000,1_000_000),(250_000,2_700_000,1_000_000),(0,3_000_000,2_000_000),(0,3_000_000,500_000)] {
                let q=json!({"table":"jvm_chart","start_us":start,"end_us":end,"bucket_us":width});
                let mut raw=q.clone();raw["force_raw"]=json!(true);
                assert_eq!(run(s,&q),run(s,&raw),"{q}");
            }
            let q=json!({"table":"jvm_chart","start_us":0,"end_us":3_000_000,"bucket_us":1_000_000});
            assert_eq!(run(s,&q),json!([[0,"a",30.],[1_000_000,"a",null],[1_000_000,"b",50.],[2_000_000,"a",70.],[2_000_000,"b",null],[2_000_000,"loc",20.]]));
            let q=json!({"table":"virtual_users_totals","start_us":0,"end_us":2_000_000,"bucket_us":1_000_000});
            assert_eq!(run(s,&q),json!([[0,10,2],[1_000_000,6,2]]));
            assert_eq!(s.read(&q).unwrap()["rows"],run(s,&q));
        };
        check(&s);
        s.checkpoint().unwrap();drop(s);
        check(&State::restore(&root,cfg).unwrap());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn error_chart_counts_match_raw_rows_live_and_after_restore() {
        let root=std::env::temp_dir().join(format!("bt-error-agg-{}",now_inc()));fs::create_dir(&root).unwrap();
        let cfg=json!({"epochs":[1,1],"run_id":"tail","origin_us":0,"block_seconds":10,"grace_ms":600_000,"error_aggregates_v1":true});
        let mut s=State::empty(&root,cfg.clone()).unwrap();s.checkpoint().unwrap();s.enable_async_checkpoints();
        let error=|t:i64,location:Option<&str>,node:&str,sampler:&str,code:&str,message:Option<&str>|{
            let mut r=vec![None;16];r[0]=i64cell(t);r[1]=Some(b"tail".to_vec());r[2]=location.map(|x|x.as_bytes().to_vec());r[3]=Some(node.as_bytes().to_vec());
            r[4]=Some(b"tx".to_vec());r[5]=Some(sampler.as_bytes().to_vec());r[6]=Some(code.as_bytes().to_vec());r[7]=i32cell(10);r[11]=message.map(|x|x.as_bytes().to_vec());
            r[14]=Some(b"large body never needed by charts".to_vec());r
        };
        let batches=[
            (0,1,vec![error(100_000,Some("ams"),"a","s1","500",Some("boom")),error(300_000,Some("ams"),"a","s2","500",Some("boom")),error(900_000,None,"a","s1","404",None),error(1_400_000,Some("ams"),"a","s1","500",Some("boom"))]),
            (1,1,vec![error(200_000,Some("cpt"),"b","s1","500",Some("boom")),error(2_500_000,Some("cpt"),"b","s3","503",Some("busy"))]),
            (0,2,vec![error(150_000,Some("ams"),"a","s9","500",Some("boom")),error(2_900_000,Some("ams"),"a","s1","500",Some(""))]),
        ];
        for (source,seq,rows) in batches {
            let d=Decoded::prepare(BTreeMap::from([("requests_error".into(),rows)]),"tail");
            s.accept_decoded(source,1,seq,"b",&[source as u8,seq as u8],Some(Ok(d))).unwrap();
        }
        let run=|s:&State,q:&Value|s.read_deferred(q).unwrap().expect("deferred chart")().unwrap();
        let check=|s:&State| {
            let mut stored=0;s.engine.as_ref().unwrap().scan_range(error_groups::STREAM,0,i64::MAX,|_|stored+=1);
            assert_eq!(stored,7,"one row per second, node and error type per batch; samplers are not keys");
            for group in ["node","type"] {
                for (start,end,width) in [(0,3_000_000,1_000_000),(250_000,2_700_000,1_000_000),(0,3_000_000,2_000_000),(0,3_000_000,500_000)] {
                    let q=json!({"table":"error_groups","group_by":group,"start_us":start,"end_us":end,"bucket_us":width});
                    let mut raw=q.clone();raw["force_raw"]=json!(true);
                    assert_eq!(run(s,&q),run(s,&raw),"{q}");
                }
            }
            let q=json!({"table":"error_groups","group_by":"type","start_us":0,"end_us":3_000_000,"bucket_us":1_000_000});
            assert_eq!(run(s,&q)["columns"],json!(["time","response_code","response_message","count"]));
            assert_eq!(run(s,&q)["rows"],json!([[0,"404",null,1],[0,"500","boom",4],[1_000_000,"500","boom",1],[2_000_000,"500","",1],[2_000_000,"503","busy",1]]));
            let q=json!({"table":"error_groups","group_by":"node","start_us":0,"end_us":3_000_000,"bucket_us":1_000_000});
            assert_eq!(run(s,&q)["rows"],json!([[0,null,"a",1],[0,"ams","a",3],[0,"cpt","b",1],[1_000_000,"ams","a",1],[2_000_000,"ams","a",1],[2_000_000,"cpt","b",1]]));
            // The full grouping keeps its existing raw-row shape and result.
            let q=json!({"table":"error_groups","start_us":0,"end_us":3_000_000,"bucket_us":1_000_000});
            assert_eq!(run(s,&q)["columns"].as_array().unwrap().len(),7);
        };
        check(&s);
        s.checkpoint().unwrap();drop(s);
        check(&State::restore(&root,cfg).unwrap());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn default_backlog_limit_scales_with_memory_budget() {
        use super::super::persistence::default_backlog_limit;
        const GIB:u64=1<<30;
        // A large server is not held to a fixed buffer-derived gigabyte.
        assert_eq!(default_backlog_limit(512<<20,64*GIB),32*GIB);
        // Small machines still double-buffer one flush.
        assert_eq!(default_backlog_limit(512<<20,GIB),GIB);
    }
    #[test]
    fn unpublished_backlog_refuses_ingest_with_retryable_429_until_published() {
        let root=std::env::temp_dir().join(format!("bt-backlog-{}",now_inc()));fs::create_dir(&root).unwrap();
        let cfg=json!({"epochs":[1],"run_id":"tail","origin_us":0,"block_seconds":10,"grace_ms":600_000,"max_backlog_bytes":1});
        let mut s=State::empty(&root,cfg).unwrap();s.checkpoint().unwrap();s.enable_async_checkpoints();
        let row=|t|vec![i64cell(t),Some(b"tail".to_vec()),Some(b"loc".to_vec()),Some(b"tx".to_vec()),Some(b"sampler".to_vec()),Some(vec![1]),i32cell(1),i32cell(2),Some(b"200".to_vec()),i32cell(3),i32cell(4),i32cell(99)];
        let accept=|s:&mut State,seq:u64|s.accept_decoded(0,1,seq,"b",&seq.to_be_bytes(),Some(Ok(Decoded::prepare(BTreeMap::from([("requests_raw".into(),vec![row(100_000)])]),"tail"))));
        accept(&mut s,1).unwrap();
        let refused=accept(&mut s,2).unwrap_err();
        assert!(refused.starts_with("429 storage backlog"),"{refused}");
        assert_eq!(s.sources[0].seq,1,"a refused batch changes no state");
        assert_eq!(accept(&mut s,1).unwrap()["duplicate"],true,"acknowledged retries still succeed");
        s.checkpoint().unwrap();
        assert_eq!(s.engine.as_ref().unwrap().backlog_bytes(),0);
        accept(&mut s,2).unwrap();
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn stalled_watermark_does_not_hide_live_tail_during_checkpoint() {
        let root=std::env::temp_dir().join(format!("bt-live-tail-cut-{}",now_inc()));fs::create_dir(&root).unwrap();
        let cfg=json!({"epochs":[1,1],"run_id":"tail","origin_us":0,"block_seconds":10,"grace_ms":600_000});
        let mut s=State::empty(&root,cfg.clone()).unwrap();s.checkpoint().unwrap();s.enable_async_checkpoints();
        let row=|t|vec![i64cell(t),Some(b"tail".to_vec()),Some(b"loc".to_vec()),Some(b"tx".to_vec()),Some(b"sampler".to_vec()),Some(vec![1]),i32cell(1),i32cell(2),Some(b"200".to_vec()),i32cell(3),i32cell(4),i32cell(99)];
        for (seq,t) in [(1,100_000),(2,5_100_000)] {
            let decoded=Decoded::prepare(BTreeMap::from([("requests_raw".into(),vec![row(t)])]),"tail");
            s.accept_decoded(0,1,seq,"b",&seq.to_be_bytes(),Some(Ok(decoded))).unwrap();
            if seq==1 {s.request_checkpoint().unwrap();}
        }
        assert!(s.checkpoint_seq[0]<=1,"newer accepted sequence cannot be covered by the earlier checkpoint");
        s.sources[0].watermark=6_000_000;s.advance().unwrap();
        assert_eq!(s.frontier,0,"other source has not closed any second");
        let q=json!({"table":"request_locations","start_us":0,"end_us":6_000_000,"bucket_us":1_000_000});
        let latest=chart_aggregates::query(&s,&q).unwrap();let mut raw=q.clone();raw["force_raw"]=json!(true);
        assert_eq!(latest["rows"],chart_aggregates::query(&s,&raw).unwrap()["rows"]);
        assert_eq!(latest["rows"].as_array().unwrap().len(),2,"newest raw tail remains queryable");
        // A watermark exposes aggregates immediately, without waiting for disk.
        s.sources[1].watermark=6_000_000;s.advance().unwrap();assert_eq!(s.frontier,6);
        assert_eq!(chart_aggregates::query(&s,&q).unwrap()["rows"],latest["rows"]);
        s.checkpoint().unwrap();drop(s);
        let restored=State::restore(&root,cfg).unwrap();
        assert_eq!(chart_aggregates::query(&restored,&q).unwrap()["rows"],latest["rows"]);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn full_schema_labels_above_8192_survive_live_reads_recovery_and_seal() {
        let root=std::env::temp_dir().join(format!("bt-large-labels-{}",now_inc()));fs::create_dir(&root).unwrap();
        let cfg=json!({"epochs":[1],"run_id":"labels","origin_us":0,"block_seconds":10,"max_pending_groups":1,"exposure_bytes":1});
        let mut s=State::empty(&root,cfg.clone()).unwrap();s.checkpoint().unwrap();
        let rows=(0..9001).map(|i|vec![i64cell(i),Some(b"labels".to_vec()),Some(b"loc".to_vec()),Some(b"tx".to_vec()),Some(format!("sampler-{i}").into_bytes()),Some(vec![1]),i32cell(1),i32cell(2),Some(b"200".to_vec()),i32cell(3),i32cell(4),i32cell(i as i32)]).collect();
        s.accept_decoded(0,1,1,"b",b"body",Some(Ok(Decoded::prepare(BTreeMap::from([("requests_raw".into(),rows)]),"labels")))).unwrap();
        let q=json!({"table":"requests_aggregated_1s","start_us":0,"end_us":1_000_000,"histograms":true});
        assert_eq!(s.read(&q).unwrap()["rows"].as_array().unwrap().len(),9001);
        s.checkpoint().unwrap();s.mark_clean_shutdown().unwrap();drop(s);
        let mut s=State::restore(&root,cfg).unwrap();
        assert_eq!(s.open_groups[&0].len(),9001);
        assert_eq!(s.open_groups[&0][&9000].sum[0],9000);
        s.sources[0].reconciled=true;s.sources[0].watermark=1_000_000;s.sources[0].finished=true;s.advance().unwrap();s.checkpoint().unwrap();
        assert_eq!(s.read(&q).unwrap()["rows"].as_array().unwrap().len(),9001);
        let (manifest,labels)=storage::live::reader_manifest(&root,json!({}));
        assert_eq!(labels[9000][0],Some(b"sampler-9000".to_vec()));
        assert!(!manifest["blocks"].as_array().unwrap().iter().any(|b|b["stream"].as_str().unwrap().starts_with("transaction_")));
        s.control("/seal",json!({"incarnation":s.inc,"before_us":1_000_000,"compact":true})).unwrap();bundle::publish(&s).unwrap();
        let summary:Value=serde_json::from_slice(&zstd::decode_all(File::open(root.join(sealed_summary::NAME)).unwrap()).unwrap()).unwrap();
        assert_eq!(summary["queries"]["statistics"]["response"]["rows"].as_array().unwrap().len(),9001);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn late_chart_deltas_match_raw_with_nulls_multiple_series_and_retry() {
        let root=std::env::temp_dir().join(format!("bt-late-charts-{}",now_inc()));fs::create_dir(&root).unwrap();
        let mut s=State::empty(&root,json!({"epochs":[1,1],"run_id":"late","origin_us":0,"block_seconds":10,"exposure_bytes":512*1024*1024,"max_pending_records":100000,"max_pending_groups":100000})).unwrap();
        s.checkpoint().unwrap();s.close(0,vec![0,1]).unwrap();
        for source in 0..2 {
            let rows=(0..1000).map(|i|vec![i64cell(i),Some(b"late".to_vec()),Some(format!("loc{}",i%3).into_bytes()),Some(b"tx".to_vec()),Some(format!("sample{}",i%5).into_bytes()),Some(vec![1]),i32cell(1),i32cell(2),i32cell(200),None,i32cell(3),if i%7==0{None}else{i32cell(i as i32)}]).collect();
            let d=Decoded::prepare(BTreeMap::from([("requests_raw".into(),rows)]),"late");
            s.accept_decoded(source,1,1,"b",b"body",Some(Ok(d))).unwrap();
            let q=json!({"table":"request_locations","start_us":0,"end_us":1_000_000,"bucket_us":1_000_000});
            let fast=chart_aggregates::query(&s,&q).unwrap();let mut raw=q;raw["force_raw"]=json!(true);
            assert_eq!(fast["rows"],chart_aggregates::query(&s,&raw).unwrap()["rows"]);
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn prepared_charts_match_raw_across_checkpoint_recovery_and_eviction() {
        let root=std::env::temp_dir().join(format!("bt-prepared-charts-{}",now_inc()));fs::create_dir(&root).unwrap();
        let cfg=json!({"epochs":[1],"run_id":"chart","origin_us":0,"block_seconds":10,"exposure_bytes":512*1024*1024,"checkpoint_exposure_bytes":1,"max_pending_records":1,"max_pending_groups":100000});
        let mut s=State::empty(&root,cfg.clone()).unwrap();s.checkpoint().unwrap();
        for sec in 0..4 {
            let rows=(0..1000).map(|i|vec![i64cell(sec*1_000_000+i),Some(b"chart".to_vec()),Some(format!("loc{}",i%3).into_bytes()),Some(b"tx".to_vec()),Some(format!("sample{}",i%5).into_bytes()),Some(vec![1]),i32cell(1),i32cell(2),Some(b"200".to_vec()),None,i32cell(3),if i%7==0{None}else{i32cell(i as i32)}]).collect();
            let tx=vec![vec![i64cell(sec*1_000_000),Some(b"chart".to_vec()),Some(b"loc".to_vec()),Some(b"tx".to_vec()),None,None,None,i32cell(17)]];
            let d=Decoded::prepare(BTreeMap::from([("requests_raw".into(),rows),("transactions".into(),tx)]),"chart");
            // The shared writer bounds retained bytes, not logical pending rows.
            let generation=s.generation;
            s.accept_decoded(0,1,(sec+1) as u64,"b",b"body",Some(Ok(d))).unwrap();
            if sec==1 {assert!(s.generation>generation,"ingestion must checkpoint without a timer tick");}
            if sec==1 {s.checkpoint().unwrap();s=State::restore(&root,cfg.clone()).unwrap();}
            if sec==2 {s.prepared_charts.reset_through(sec*1_000_000);}
            s.close(sec,vec![]).unwrap();
            for table in ["request_locations","transaction_charts"] {
                let q=json!({"table":table,"start_us":0,"end_us":(sec+1)*1_000_000,"bucket_us":1_000_000});
                let fast=chart_aggregates::query(&s,&q).unwrap();let mut raw=q;raw["force_raw"]=json!(true);
                assert_eq!(fast["rows"],chart_aggregates::query(&s,&raw).unwrap()["rows"],"{table} second {sec}");
            }
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn cumulative_prefix_matches_canonical_cutoffs_and_restart() {
        let root=std::env::temp_dir().join(format!("bt-cumulative-{}",now_inc()));fs::create_dir(&root).unwrap();
        let cfg=json!({"epochs":[1],"run_id":"totals","origin_us":0,"block_seconds":10,"exposure_bytes":512*1024*1024,"max_pending_records":100000,"max_pending_groups":100000});
        let mut s=State::empty(&root,cfg.clone()).unwrap();s.checkpoint().unwrap();
        let check=|s:&State,end:i64| {
            let q=json!({"table":"requests_aggregated_1s","start_us":0,"end_us":end,"collapse_time":true});
            let expected=s.read(&q).unwrap();let mut fast=q;fast["cumulative"]=json!(true);
            assert_eq!(s.read(&fast).unwrap(),expected);
        };
        check(&s,1_000_000); // Initialize before ingest; every later acceptance updates it.
        for sec in 0..150i64 {
            let row=vec![i64cell(sec*1_000_000),Some(b"totals".to_vec()),Some(b"loc".to_vec()),Some(b"tx".to_vec()),Some(b"sampler".to_vec()),Some(vec![(sec%3!=0) as u8]),i32cell(1),i32cell(2),i32cell(3),i32cell(-1),i32cell(4),if sec%7==0{None}else{i32cell(sec as i32)}];
            let prepared=Decoded::prepare(BTreeMap::from([("requests_raw".into(),vec![row])]),"totals");
            s.accept_decoded(0,1,(sec+1) as u64,"boundary",b"body",Some(Ok(prepared))).unwrap();
            s.control("/watermark",json!({"incarnation":s.inc,"source":0,"epoch":1,"through":sec+1,"before_us":(sec+1)*1_000_000})).unwrap();
            if sec%20==0 {check(&s,sec*1_000_000+1);check(&s,1_000_000);if sec>2 {check(&s,(sec-1)*1_000_000);}}
        }
        check(&s,151_000_000);s.checkpoint().unwrap();
        let restored=State::restore(&root,cfg).unwrap();check(&restored,151_000_000);check(&restored,148_500_000);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn one_second_above_200k_accepts_before_watermark_without_timeout_closure() {
        let root=std::env::temp_dir().join(format!("bt-one-second-{}",now_inc()));fs::create_dir(&root).unwrap();
        let cfg=json!({"epochs":[1,1,1],"run_id":"fast","origin_us":0,"block_seconds":10,"exposure_bytes":512*1024*1024,"max_pending_records":4_000_000,"max_pending_groups":1000});
        let mut s=State::empty(&root,cfg.clone()).unwrap();s.checkpoint().unwrap();
        for batch in 0..63 {
            let rows=(0..5000).map(|i|vec![i64cell(i),Some(b"fast".to_vec()),Some(b"loc".to_vec()),Some(b"tx".to_vec()),Some(b"sample".to_vec()),Some(vec![1]),i32cell(100),i32cell(10),i32cell(3),i32cell(-1),i32cell(2),i32cell(5)]).collect();
            let prepared=Decoded::prepare(BTreeMap::from([("requests_raw".into(),rows)]),"fast");
            s.accept_decoded(batch%3,1,(batch/3+1) as u64,"boundary",b"body",Some(Ok(prepared))).unwrap();
        }
        assert_eq!(s.pending.values().sum::<usize>(),315_000);assert_eq!(s.normal_closures,0);assert_eq!(s.corrections,0);
        // Checkpoint/restart must retain exact pending counts and histograms.
        s.checkpoint().unwrap();let mut s=State::restore(&root,cfg).unwrap();assert_eq!(s.pending.values().sum::<usize>(),315_000);
        for source in &mut s.sources {source.watermark=1_000_000;source.reconciled=true;}
        s.advance().unwrap();assert_eq!(s.frontier,1);assert_eq!(s.normal_closures,1);assert_eq!(s.corrections,0);assert!(s.pending.is_empty());
        let q=json!({"table":"requests_aggregated_1s","start_us":0,"end_us":1_000_000,"histograms":true});
        assert_eq!(s.read(&q).unwrap()["rows"][0][3],315_000);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn prepared_batches_equal_serial_rows_across_sources_and_restart() {
        let root=std::env::temp_dir().join(format!("bt-prepared-{}",now_inc()));
        let config=json!({"epochs":[1,1],"run_id":"prepared","origin_us":0,"block_seconds":10,"exposure_bytes":64*1024*1024,"max_pending_records":100000,"max_pending_groups":1000000});
        let mut states:Vec<_>=["serial","prepared"].iter().map(|name|{let p=root.join(name);fs::create_dir_all(&p).unwrap();let mut s=State::empty(&p,config.clone()).unwrap();s.checkpoint().unwrap();s}).collect();
        for source in 0..2 {
            // A lagging source backfills already closed, explicitly incomplete
            // seconds. Prepared histogram deltas must equal the serial path.
            if source==1 {for state in &mut states {for sec in 0..3 {state.close(sec,vec![1]).unwrap();}}}
            let rows:Vec<Row>=(0..5000).map(|i|vec![i64cell((i%3)*1_000_000+i),Some(b"prepared".to_vec()),Some(b"loc".to_vec()),Some(format!("tx{}",i%2).into_bytes()),Some(format!("sample{}",i%5).into_bytes()),if i%7==0{None}else{Some(vec![(i%3!=0) as u8])},i32cell(i as i32),i32cell(9),i32cell(3),if i%2==0{i32cell(-1)}else{Some(2i32.to_be_bytes().to_vec())},i32cell(7),if i%13==0{None}else{i32cell(i as i32%17)}]).collect();
            let digest_input=[b"boundary".as_slice(),b"body"].concat();
            let serial=&mut states[0];let records=rows.iter().enumerate().map(|(offset,r)|Record{source,seq:1,offset:offset as u32,kind:0,time:int64(&r[0]),sampler:serial.engine.as_mut().unwrap().label(vec![r[4].clone(),r[3].clone()]).unwrap(),value:r[11].as_ref().map(|v|i32v(v)),success:r[5].as_ref().map(|v|v[0]!=0),full:Some(r.clone())}).collect();
            serial.accept_records(source,1,1,&digest_input,records).unwrap();
            let prepared=Decoded::prepare(BTreeMap::from([("requests_raw".into(),rows)]),"prepared");
            states[1].accept_decoded(source,1,1,"boundary",b"body",Some(Ok(prepared))).unwrap();
            assert_eq!(states[1].accept_decoded(source,1,1,"boundary",b"body",Some(Err("400 decode".into()))).unwrap()["duplicate"],true);
            for state in &states {
                for end in [1_000_000,1_500_000,4_000_000] {
                    let q=json!({"table":"requests_aggregated_1s","start_us":0,"end_us":end,"collapse_time":true});
                    let baseline=state.read(&q).unwrap();let mut fast=q;fast["cumulative"]=json!(true);
                    assert_eq!(state.read(&fast).unwrap(),baseline);
                }
            }

        }
        let query=json!({"table":"requests_aggregated_1s","start_us":0,"end_us":4_000_000,"histograms":true});
        assert_eq!(states[0].read(&query).unwrap()["rows"],states[1].read(&query).unwrap()["rows"]);
        assert_eq!(states[0].verify_full(),states[1].verify_full());
        for s in &mut states {s.checkpoint().unwrap();}
        let restored:Vec<_>=["serial","prepared"].iter().map(|name|State::restore(&root.join(name),config.clone()).unwrap()).collect();
        assert_eq!(restored[0].read(&query).unwrap()["rows"],restored[1].read(&query).unwrap()["rows"]);
        assert_eq!(restored[0].verify_full(),restored[1].verify_full());
        for state in &restored {
            let q=json!({"table":"requests_aggregated_1s","start_us":0,"end_us":4_000_000,"collapse_time":true});
            let baseline=state.read(&q).unwrap();let mut fast=q;fast["cumulative"]=json!(true);
            assert_eq!(state.read(&fast).unwrap(),baseline);
        }

        fs::remove_dir_all(root).unwrap();
    }
    fn pending_rows(rows:usize,run:&str,second:i64)->Vec<Row> {
        (0..rows).map(|i|vec![i64cell(second*1_000_000+i as i64),Some(run.as_bytes().to_vec()),Some(format!("loc{}",i%2).into_bytes()),Some(format!("tx{}",i%3).into_bytes()),Some(format!("sample{}",i%40).into_bytes()),if i%11==0{None}else{Some(vec![(i%4!=0) as u8])},i32cell((i%900) as i32),i32cell(9),i32cell(3),if i%2==0{i32cell(-1)}else{i32cell(2)},i32cell(7),i32cell((i%500) as i32)]).collect()
    }
    fn open_fingerprint(s:&State)->(Vec<Row>,BTreeMap<i64,usize>) {
        (s.open_groups.iter().flat_map(|(&sec,g)|g.iter().map(move |(&id,st)|st.row(sec*1_000_000,id,true))).collect(),s.pending.clone())
    }
    #[test]
    fn restore_streams_pending_rows_into_identical_open_state() {
        // Many labels, several sources and seconds, nothing closed yet: restore
        // rebuilds open histograms and counts row by row from the raw blocks.
        let root=std::env::temp_dir().join(format!("bt-restore-stream-{}",now_inc()));fs::create_dir(&root).unwrap();
        let cfg=json!({"epochs":[1,1,1],"run_id":"restore","origin_us":0,"block_seconds":10,"exposure_bytes":512*1024*1024,"max_pending_records":4_000_000,"max_pending_groups":1_000_000});
        let mut s=State::empty(&root,cfg.clone()).unwrap();s.checkpoint().unwrap();
        for batch in 0..9 {
            let prepared=Decoded::prepare(BTreeMap::from([("requests_raw".into(),pending_rows(4000,"restore",batch as i64%3))]),"restore");
            s.accept_decoded(batch%3,1,(batch/3+1) as u64,"boundary",b"body",Some(Ok(prepared))).unwrap();
        }
        s.checkpoint().unwrap();
        let before=open_fingerprint(&s);assert_eq!(before.1.values().sum::<usize>(),36_000);
        drop(s);
        let mut s=State::restore(&root,cfg).unwrap();
        assert_eq!(open_fingerprint(&s),before);
        for source in &mut s.sources {source.watermark=3_000_000;source.reconciled=true;}
        s.advance().unwrap();assert_eq!(s.frontier,3);assert_eq!(s.corrections,0);assert!(s.pending.is_empty());
        let q=json!({"table":"requests_aggregated_1s","start_us":0,"end_us":3_000_000,"collapse_time":true});
        assert_eq!(s.read(&q).unwrap()["rows"].as_array().unwrap().iter().map(|r|r[3].as_i64().unwrap()).sum::<i64>(),36_000);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn chart_invalidations_cover_requests_auxiliary_and_monitoring_without_retry_noise() {
        let root=std::env::temp_dir().join(format!("bt-chart-changes-{}",now_inc()));fs::create_dir(&root).unwrap();
        let cfg=json!({"epochs":[1],"run_id":"changes","origin_us":0,"block_seconds":10,"exposure_bytes":512*1024*1024,"max_pending_records":100000,"max_pending_groups":100000});
        let mut s=State::empty(&root,cfg).unwrap();s.checkpoint().unwrap();
        let prepared=Decoded::prepare(BTreeMap::from([("requests_raw".into(),pending_rows(10,"changes",2))]),"changes");
        s.accept_decoded(0,1,1,"boundary",b"raw",Some(Ok(prepared))).unwrap();
        let first=s.read(&json!({"table":"live_window"})).unwrap();
        assert_eq!(first["changes"]["revision"],1);
        assert_eq!(first["changes"]["ranges"][0]["start_us"],2_000_000);
        assert_eq!(first["changes"]["ranges"][0]["end_us"],3_000_000);
        // An idempotent retry returns before decoding and must not invalidate.
        s.accept_decoded(0,1,1,"boundary",b"raw",None).unwrap();
        assert_eq!(s.chart_changes.snapshot()["revision"],1);
        let row=vec![i64cell(250_000),Some(b"changes".to_vec()),Some(b"local".to_vec()),Some(b"node".to_vec()),i32cell(1),i32cell(1),i32cell(0)];
        let prepared=Decoded::prepare(BTreeMap::from([("virtual_users".into(),vec![row])]),"changes");
        s.accept_decoded(0,1,2,"boundary",b"vu",Some(Ok(prepared))).unwrap();
        assert_eq!(s.chart_changes.snapshot()["ranges"].as_array().unwrap().len(),2);
        assert_eq!(s.chart_changes.snapshot()["ranges"][0]["start_us"],2_000_000);
        assert_eq!(s.chart_changes.snapshot()["ranges"][1]["start_us"],250_000);
        let mut monitor=vec![Value::Null;21];monitor[0]=json!(125_000);monitor[1]=json!("changes");
        monitoring::ingest(&mut s,&json!({"rows":[monitor]})).unwrap();
        assert_eq!(s.chart_changes.snapshot()["revision"],3);
        assert_eq!(s.chart_changes.snapshot()["ranges"].as_array().unwrap().len(),3);
        assert_eq!(s.chart_changes.snapshot()["ranges"][2]["start_us"],125_000);
        let revision=s.chart_changes.snapshot();
        assert!(monitoring::ingest(&mut s,&json!({"rows":[[0,"wrong"]]})).is_err());
        assert_eq!(s.chart_changes.snapshot(),revision);
        fs::remove_dir_all(root).unwrap();
    }
    /// Memory probe, run by hand in two processes (see the report):
    /// BT_RESTORE_DIR=<dir> BT_RESTORE_PHASE=build|restore BT_RESTORE_ROWS=<n>.
    #[test]
    #[ignore]
    fn restore_memory_probe() {
        let root=std::path::PathBuf::from(std::env::var("BT_RESTORE_DIR").unwrap());
        let rows:usize=std::env::var("BT_RESTORE_ROWS").map_or(1_000_000,|v|v.parse().unwrap());
        let cfg=json!({"epochs":[1,1,1],"run_id":"probe","origin_us":0,"block_seconds":10,"exposure_bytes":1024*1024*1024,"max_pending_records":4_000_000,"max_pending_groups":1_000_000,"block_buffer_bytes":128*1024*1024});
        if std::env::var("BT_RESTORE_PHASE").unwrap()=="build" {
            fs::create_dir_all(&root).unwrap();
            let mut s=State::empty(&root,cfg).unwrap();s.checkpoint().unwrap();
            for (n,chunk) in (0..rows).step_by(16_000).enumerate() {
                let prepared=Decoded::prepare(BTreeMap::from([("requests_raw".into(),pending_rows(16_000.min(rows-chunk),"probe",(n/20) as i64))]),"probe");
                s.accept_decoded(n%3,1,(n/3+1) as u64,"boundary",b"body",Some(Ok(prepared))).unwrap();
                // As the service does periodically; checkpoints release exposure.
                if n%30==29 {s.checkpoint().unwrap();}
            }
            s.checkpoint().unwrap();
        } else {
            let s=State::restore(&root,cfg).unwrap();
            assert_eq!(s.pending.values().sum::<usize>(),rows);
        }
    }
}

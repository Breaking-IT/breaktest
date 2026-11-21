//! Prepared, bounded replay with genuine per-source sequencing and watermark state.
//! Feature-gated experiment; source transformation/preparation runs separately.
use super::*;
use std::io::BufWriter;
const STREAMS:[&str;6]=["requests_raw","transactions","requests_error","runtime_metrics","load_generator_metrics","virtual_users"];
fn cpu()->f64 {usage()["cpu_seconds"].as_f64().unwrap()}
fn mix(mut x:u64)->u64{x=x.wrapping_add(0x9e3779b97f4a7c15);x=(x^(x>>30)).wrapping_mul(0xbf58476d1ce4e5b9);x=(x^(x>>27)).wrapping_mul(0x94d049bb133111eb);x^(x>>31)}
fn label(r:&Row,i:usize,prefix:&str)->usize {text(&r[i]).unwrap().strip_prefix(prefix).unwrap().parse().unwrap()}
fn write_batch(out:&mut BufWriter<File>,table:usize,source:usize,rows:&mut Vec<Row>) {
    if rows.is_empty(){return;}
    let count=rows.len();let mut raw=vec![];for r in rows.drain(..){raw.extend(canon(&r));}
    let compressed=zstd::encode_all(raw.as_slice(),1).unwrap();
    for x in [table,source,count,compressed.len()] {out.write_all(&u32b(x)).unwrap();}out.write_all(&compressed).unwrap();
}
pub(crate) fn prepare(a:&[String]) {
    assert_eq!(a.len(),4,"SOURCE OUTPUT LABEL_FACTOR AGENTS");let src=Path::new(&a[0]);let out=Path::new(&a[1]);assert!(!out.exists());fs::create_dir_all(out).unwrap();
    let factor:usize=a[2].parse().unwrap();let agents:usize=a[3].parse().unwrap();assert!([1,10].contains(&factor));assert!([100,1000].contains(&agents));
    let mut input=storage::live::LiveFiles::new(src,10,536870912);input.restore_checked(false).unwrap();
    let (man,_)=storage::live::reader_manifest(src,serde_json::from_slice(&fs::read(src.join("manifest.json")).unwrap()).unwrap());
    let blocks=man["blocks"].as_array().unwrap();let first=blocks.iter().filter(|b|STREAMS.contains(&b["stream"].as_str().unwrap())).filter_map(|b|b["min_time"].as_i64()).min().unwrap().div_euclid(1000000);
    let last=blocks.iter().filter(|b|STREAMS.contains(&b["stream"].as_str().unwrap())).filter_map(|b|b["max_time"].as_i64()).max().unwrap().div_euclid(1000000)+1;
    let last=std::env::var("BT_HIST_BENCH_SECONDS").ok().map_or(last,|n|last.min(first+n.parse::<i64>().unwrap()));
    let mut counts=BTreeMap::<String,u64>::new();let mut samplers=std::collections::BTreeSet::new();let mut transactions=std::collections::BTreeSet::new();let mut agent_requests=vec![0u64;agents];let mut checksum=0u64;let mut files=vec![];
    for sec in first..last {
        let path=out.join(format!("{sec}.frames"));let mut f=BufWriter::new(File::create(&path).unwrap());
        for (table,name) in STREAMS.iter().enumerate() {
            let mut queues:Vec<Vec<Row>>=(0..agents).map(|_|vec![]).collect();
            let mut accept=|mut r:Row| {
                let time=int64(&r[0]);checksum=checksum.wrapping_add(time as u64);*counts.entry((*name).into()).or_default()+=1;r[1]=Some(b"histogram-cardinality".to_vec());
                let seed=if *name=="requests_raw" {label(&r,4,"Request_") as u64} else if *name=="requests_error" {label(&r,5,"Request_") as u64} else if *name=="transactions" {label(&r,3,"Transaction_") as u64+10000} else {table as u64+20000};
                let h=mix((time as u64).wrapping_add(seed.wrapping_mul(0x9e3779b97f4a7c15)));let variant=h as usize%factor;let source=mix(h^0x43b0d7e5) as usize%agents;
                let node=Some(format!("agent-{source:04}").into_bytes());
                match *name {
                    "requests_raw"=>{let sample=label(&r,4,"Request_")+100*variant;let tx=label(&r,3,"Transaction_")+5*variant;r[4]=Some(format!("Request_{sample}").into_bytes());r[3]=Some(format!("Transaction_{tx}").into_bytes());samplers.insert(sample);transactions.insert(tx);agent_requests[source]+=1;},
                    "requests_error"=>{let sample=label(&r,5,"Request_")+100*variant;let tx=label(&r,4,"Transaction_")+5*variant;r[5]=Some(format!("Request_{sample}").into_bytes());r[4]=Some(format!("Transaction_{tx}").into_bytes());r[3]=node;},
                    "transactions"=>{let tx=label(&r,3,"Transaction_")+5*variant;r[3]=Some(format!("Transaction_{tx}").into_bytes());},
                    "load_generator_metrics"=>{r[2]=node.clone();r[4]=node;},
                    _=>r[3]=node,
                }
                queues[source].push(r);if queues[source].len()==256 {write_batch(&mut f,table,source,&mut queues[source]);}
            };
            if *name=="requests_raw" {
                input.scan_numeric(name,sec*1000000,(sec+1)*1000000,&[0,1,2,3,4,5,6],|v| {let k=&input.series.rows[v[1].unwrap() as usize];accept(vec![i64cell(v[0].unwrap()),k[6].clone(),k[4].clone(),k[1].clone(),k[0].clone(),k[2].clone(),v[2].and_then(|x|i32cell(x as i32)),v[3].and_then(|x|i32cell(x as i32)),k[3].clone(),v[4].and_then(|x|i32cell(x as i32)),v[5].and_then(|x|i32cell(x as i32)),v[6].and_then(|x|i32cell(x as i32))]);});
            } else {input.scan_range(name,sec*1000000,(sec+1)*1000000,accept);}
            for (source,q) in queues.iter_mut().enumerate(){write_batch(&mut f,table,source,q);}
        }
        f.flush().unwrap();drop(f);let bytes=fs::read(&path).unwrap();files.push(json!({"second":sec,"bytes":bytes.len(),"sha256":hex::encode(Sha256::digest(&bytes))}));
        if (sec-first)%30==0 {eprintln!("prepare factor={factor} agents={agents} second={} requests={}",sec-first,counts.get("requests_raw").unwrap_or(&0));}
    }
    assert_eq!(samplers.len(),100*factor);assert_eq!(transactions.len(),5*factor);assert!(agent_requests.iter().all(|&n|n>0));
    let meta=json!({"factor":factor,"agents":agents,"samplers":samplers.len(),"transactions":transactions.len(),"counts":counts,"first":first,"last":last,"timestamp_checksum":checksum,"schemas":man["schemas"],"agent_requests":agent_requests,"files":files});
    fs::write(out.join("fixture.json"),serde_json::to_vec(&meta).unwrap()).unwrap();println!("prepared {} requests",meta["counts"]["requests_raw"]);
}
fn read_rows(bytes:&[u8],count:usize)->Vec<Row> {
    let raw=zstd::decode_all(bytes).unwrap();let mut b=raw.as_slice();let mut rows=Vec::with_capacity(count);
    for _ in 0..count {let n=i16::from_be_bytes(take(&mut b,2).try_into().unwrap());let mut row=vec![];for _ in 0..n {let len=i32v(take(&mut b,4));row.push(if len<0{None}else{Some(take(&mut b,len as usize).to_vec())});}rows.push(row);}assert!(b.is_empty());rows
}
pub(crate) fn run(a:&[String]) {
    assert_eq!(a.len(),3,"FIXTURE OUTPUT on|off");let input=Path::new(&a[0]);let out=Path::new(&a[1]);assert!(!out.exists());fs::create_dir_all(out).unwrap();
    let enabled=match a[2].as_str(){"on"=>true,"off"=>false,_=>panic!("on|off")};histogram_bench::ENABLED.store(enabled,Ordering::Relaxed);
    let meta:Value=serde_json::from_slice(&fs::read(input.join("fixture.json")).unwrap()).unwrap();let agents=meta["agents"].as_u64().unwrap() as usize;let first=meta["first"].as_i64().unwrap();let last=meta["last"].as_i64().unwrap();
    let cfg=json!({"epochs":vec![1;agents],"run_id":"histogram-cardinality","origin_us":first*1000000,"block_seconds":10,"block_buffer_bytes":536870912,"exposure_bytes":1073741824u64,"checkpoint_exposure_bytes":536870912,"checkpoint_ms":3600000,"aligned_checkpoints":true,"max_pending_records":4000000,"max_pending_groups":std::env::var("BT_HIST_BENCH_GROUPS").ok().map(|v|v.parse::<u64>().unwrap()).unwrap_or(1000000),"grace_ms":3600000,"chart_aggregates_v1":true,"connect_null_aggregates":true});
    let mut s=State::empty(out,cfg).unwrap();s.checkpoint().unwrap();let mut seq=vec![0u64;agents];let mut counts=BTreeMap::<String,u64>::new();let mut checksum=0u64;
    let wall=Instant::now();let c=cpu();
    for sec in first..last {
        let mut f=BufReader::new(File::open(input.join(format!("{sec}.frames"))).unwrap());
        loop {let mut header=[0u8;16];match f.read_exact(&mut header){Ok(())=>{},Err(e) if e.kind()==std::io::ErrorKind::UnexpectedEof=>break,Err(e)=>panic!("{e}")};let v:Vec<_>=header.chunks_exact(4).map(|v|u32::from_be_bytes(v.try_into().unwrap()) as usize).collect();let (table,source,n,len)=(v[0],v[1],v[2],v[3]);assert!(table<6&&source<agents&&n<=256&&len<16*1024*1024);let mut bytes=vec![0;len];f.read_exact(&mut bytes).unwrap();let rows=read_rows(&bytes,n);let name=STREAMS[table];
            *counts.entry(name.into()).or_default()+=n as u64;for r in &rows {checksum=checksum.wrapping_add(int64(&r[0]) as u64);}
            if name=="load_generator_metrics" {s.engine.as_mut().unwrap().auxiliary(name,rows,serde_json::from_value(meta["schemas"][name].clone()).unwrap());}
            else {seq[source]+=1;let d=full::Decoded::prepare(BTreeMap::from([(name.into(),rows)]),"histogram-cardinality");if let Err(error)=s.accept_decoded(source,1,seq[source],"replay",&seq[source].to_be_bytes(),Some(Ok(d))) {eprintln!("ADMISSION_DIAGNOSTIC {}",json!({"error":error,"second":sec-first,"counts":counts,"exposure":s.exposure,"receipts":s.receipts.len(),"closed_seconds":s.closed.len(),"frontier":s.frontier,"incoming_second":sec,"open_group_charge":s.open_groups.values().flat_map(|g|g.values()).map(|s|1+s.all.len()+s.success.len()).sum::<usize>(),"group_budget":s.setting("max_pending_groups",1000000),"usage":usage()}));panic!("{error}");}}
        }
        for source in 0..agents {s.control("/watermark",json!({"incarnation":s.inc,"source":source,"epoch":1,"through":seq[source],"before_us":(sec+1)*1000000,"compact":true})).unwrap();}
        if (sec-first)%30==0 {eprintln!("{} agents={agents} second={} requests={}",a[2],sec-first,counts.get("requests_raw").unwrap_or(&0));}
    }
    s.checkpoint().unwrap();let ingest_cpu=cpu()-c;let ingest_wall=wall.elapsed().as_secs_f64();let ingest_usage=usage();
    histogram_bench::ENABLED.store(true,Ordering::Relaxed);let wall=Instant::now();let c=cpu();let mut rebuild=0.;
    if !enabled {
        let w=Instant::now();let e=s.engine.as_ref().unwrap();let labels:HashMap<_,_>=e.labels.iter().map(|(&id,k)|((k[0].as_deref(),k[1].as_deref()),id)).collect();
        let keys:Vec<_>=e.series.rows.iter().map(|r|(*labels.get(&(r[0].as_deref(),r[1].as_deref())).unwrap(),r[2].as_deref()==Some(&[1]))).collect();let mut hist=BTreeMap::<u32,Stats>::new();
        e.scan_numeric("requests_raw",0,i64::MAX,&[0,1,6],|r| {let (id,ok)=keys[r[1].unwrap() as usize];if ok {if let Some(v)=r[2] {hist.entry(id).or_default().success.add(v as i32,1);}}});
        let mut start=i64::MAX;e.scan_projected("aggregate_state",0,i64::MAX,&[0],|r|start=start.min(int64(&r[0])));let rows:Vec<_>=hist.iter().map(|(&id,s)|hist_row(start,id,s)).collect();s.engine.as_mut().unwrap().files.write(storage::live::SUCCESS_HISTOGRAMS,&rows,hist_columns());rebuild=w.elapsed().as_secs_f64();
    }
    for source in &mut s.sources {source.finished=true;}
    let finalization_error=s.control("/seal",json!({"incarnation":s.inc,"before_us":last*1000000,"compact":true})).and_then(|_|bundle::publish(&s).map(|_|json!(null))).err();
    let finalize_cpu=cpu()-c;let finalize_wall=wall.elapsed().as_secs_f64();let final_usage=usage();assert_eq!(json!(counts),meta["counts"]);assert_eq!(json!(checksum),meta["timestamp_checksum"]);
    if finalization_error.is_none() {
    let mut summary:Value=serde_json::from_slice(&zstd::decode_all(File::open(out.join("summary-v1.json.zstd")).unwrap()).unwrap()).unwrap();summary.as_object_mut().unwrap().remove("generation");if let Some(q)=summary["queries"].as_object_mut(){for v in q.values_mut(){if let Some(r)=v["response"].as_object_mut(){r.remove("coverage");}}}
    assert_eq!(summary["queries"]["statistics"]["response"]["rows"].as_array().unwrap().len(),meta["samplers"].as_u64().unwrap() as usize);
    assert_eq!(summary["transactions_run_aggregated"]["rows"].as_array().unwrap().len(),meta["transactions"].as_u64().unwrap() as usize);
    fs::write(out.join("comparison-summary.json"),serde_json::to_vec(&summary).unwrap()).unwrap();
    }
    let result=json!({"finalization_error":finalization_error,"histograms":enabled,"group_budget":s.setting("max_pending_groups",1000000),"agents":agents,"samplers":meta["samplers"],"transactions":meta["transactions"],"counts":counts,"timestamp_checksum":checksum,"ingestion_cpu_s":ingest_cpu,"ingestion_wall_s":ingest_wall,"ingestion_usage":ingest_usage,"finalization_cpu_s":finalize_cpu,"finalization_wall_s":finalize_wall,"histogram_rebuild_wall_s":rebuild,"final_usage":final_usage,"peak_block_buffer_bytes":s.engine.as_ref().unwrap().peak_buffered_bytes,"stored_series":s.engine.as_ref().unwrap().series.rows.len(),"source_sequences":seq,"complete":s.snapshot()["run_complete"]});fs::write(out.join("benchmark.json"),serde_json::to_vec_pretty(&result).unwrap()).unwrap();println!("{result}");
}

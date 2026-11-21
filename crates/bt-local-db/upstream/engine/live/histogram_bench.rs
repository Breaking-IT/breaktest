//! Benchmark-only offline replay. Never compiled into normal service builds.
use super::*;
pub(crate) static ENABLED:std::sync::atomic::AtomicBool=std::sync::atomic::AtomicBool::new(true);
fn cpu()->f64 {usage()["cpu_seconds"].as_f64().unwrap()}
fn send(s:&mut State,table:&str,rows:&mut Vec<Row>,seq:&mut u64,schemas:&Value) {
    if rows.is_empty(){return;}
    if table=="load_generator_metrics" {
        let columns:Vec<(String,String)>=serde_json::from_value(schemas[table].clone()).unwrap();
        s.engine.as_mut().unwrap().auxiliary(table,std::mem::take(rows),columns);return;
    }
    *seq+=1;
    let d=full::Decoded::prepare(BTreeMap::from([(table.into(),std::mem::take(rows))]),"histogram-bench");
    s.accept_decoded(0,1,*seq,"replay",&seq.to_be_bytes(),Some(Ok(d))).unwrap();
}
pub(crate) fn run(a:&[String]) {
    assert_eq!(a.len(),3,"SOURCE OUTPUT on|off");let src=Path::new(&a[0]);let dst=Path::new(&a[1]);assert!(!dst.exists());fs::create_dir_all(dst).unwrap();
    let enabled=match a[2].as_str(){"on"=>true,"off"=>false,_=>panic!("on|off")};
    ENABLED.store(enabled,Ordering::Relaxed);
    let mut input=storage::live::LiveFiles::new(src,10,512*1024*1024);input.restore_checked(false).unwrap();
    let (man,_)=storage::live::reader_manifest(src,serde_json::from_slice(&fs::read(src.join("manifest.json")).unwrap()).unwrap());
    let blocks=man["blocks"].as_array().unwrap();
    let streams=["requests_raw","transactions","requests_error","runtime_metrics","load_generator_metrics","virtual_users"];
    let first=blocks.iter().filter(|b|streams.contains(&b["stream"].as_str().unwrap())).filter_map(|b|b["min_time"].as_i64()).min().unwrap().div_euclid(1_000_000);
    let last=blocks.iter().filter(|b|streams.contains(&b["stream"].as_str().unwrap())).filter_map(|b|b["max_time"].as_i64()).max().unwrap().div_euclid(1_000_000)+1;
    let last=std::env::var("BT_HIST_BENCH_SECONDS").ok().map_or(last,|n|last.min(first+n.parse::<i64>().unwrap()));
    let cfg=json!({"epochs":[1],"run_id":"histogram-bench","origin_us":first*1_000_000,"block_seconds":10,"block_buffer_bytes":536870912,"exposure_bytes":1073741824u64,"checkpoint_exposure_bytes":536870912,"checkpoint_ms":3600000,"aligned_checkpoints":true,"max_pending_records":4000000,"max_pending_groups":1000000,"grace_ms":3600000,"chart_aggregates_v1":true,"connect_null_aggregates":true});
    let mut s=State::empty(dst,cfg).unwrap();s.checkpoint().unwrap();let mut seq=0;let mut counts=BTreeMap::<String,u64>::new();let mut checksum=0u64;
    let wall=Instant::now();let c=cpu();let mut processing_cpu=0.;
    for sec in first..last {
        for table in streams {
            let mut rows=Vec::new();
            let mut accept=|mut r:Row| {r[1]=Some(b"histogram-bench".to_vec());*counts.entry(table.into()).or_default()+=1;checksum=checksum.wrapping_add(int64(&r[0]) as u64);rows.push(r);if rows.len()==8192 {let c=cpu();send(&mut s,table,&mut rows,&mut seq,&man["schemas"]);processing_cpu+=cpu()-c;}};
            if table=="requests_raw" {
                input.scan_numeric(table,sec*1_000_000,(sec+1)*1_000_000,&[0,1,2,3,4,5,6],|v| {
                    let k=&input.series.rows[v[1].unwrap() as usize];
                    accept(vec![i64cell(v[0].unwrap()),k[6].clone(),k[4].clone(),k[1].clone(),k[0].clone(),k[2].clone(),v[2].and_then(|x|i32cell(x as i32)),v[3].and_then(|x|i32cell(x as i32)),k[3].clone(),v[4].and_then(|x|i32cell(x as i32)),v[5].and_then(|x|i32cell(x as i32)),v[6].and_then(|x|i32cell(x as i32))]);
                });
            } else {input.scan_range(table,sec*1_000_000,(sec+1)*1_000_000,accept);}
            let c=cpu();send(&mut s,table,&mut rows,&mut seq,&man["schemas"]);processing_cpu+=cpu()-c;
        }
        let c=cpu();s.control("/watermark",json!({"incarnation":s.inc,"source":0,"epoch":1,"through":seq,"before_us":(sec+1)*1_000_000,"compact":true})).unwrap();processing_cpu+=cpu()-c;
        if (sec-first)%30==0 {eprintln!("{} seconds {} requests {}",a[2],sec-first,counts.get("requests_raw").unwrap_or(&0));}
    }
    // Flush all ingestion work before taking phase boundary measurements.
    s.checkpoint().unwrap();let ingest_cpu=cpu()-c;let ingest_wall=wall.elapsed().as_secs_f64();let ingest_usage=usage();
    ENABLED.store(true,Ordering::Relaxed);let wall=Instant::now();let c=cpu();let mut rebuild_seconds=0.;
    if !enabled {
        let w=Instant::now();let e=s.engine.as_ref().unwrap();let mut groups=BTreeMap::<u32,Stats>::new();
        let keys:Vec<_>=e.series.rows.iter().map(|r| {let label=e.labels.iter().find(|(_,v)|v[0]==r[0]&&v[1]==r[1]).unwrap().0;( *label,r[2].as_deref()==Some(&[1]))}).collect();
        e.scan_numeric("requests_raw",0,i64::MAX,&[0,1,6],|r| {let (id,ok)=keys[r[1].unwrap() as usize];if ok {if let Some(v)=r[2]{groups.entry(id).or_default().success.add(v as i32,1);}}});
        let mut hist_start=i64::MAX;
        s.engine.as_ref().unwrap().scan_projected("aggregate_state",0,i64::MAX,&[0],|r|hist_start=hist_start.min(int64(&r[0])));
        assert!(hist_start<i64::MAX);
        let rows:Vec<_>=groups.iter().map(|(&id,s)|hist_row(hist_start,id,s)).collect();
        s.engine.as_mut().unwrap().files.write(storage::live::SUCCESS_HISTOGRAMS,&rows,hist_columns());rebuild_seconds=w.elapsed().as_secs_f64();
    }
    s.sources[0].finished=true;
    s.control("/seal",json!({"incarnation":s.inc,"before_us":last*1_000_000,"compact":true})).unwrap();
    bundle::publish(&s).unwrap();let finalize_cpu=cpu()-c;let finalize_wall=wall.elapsed().as_secs_f64();
    let summary=zstd::decode_all(File::open(dst.join("summary-v1.json.zstd")).unwrap()).unwrap();let mut summary:Value=serde_json::from_slice(&summary).unwrap();summary.as_object_mut().unwrap().remove("generation");
    // Generation-dependent coverage is excluded; numeric results are compared.
    if let Some(q)=summary["queries"].as_object_mut(){for v in q.values_mut(){if let Some(r)=v["response"].as_object_mut(){r.remove("coverage");}}}
    fs::write(dst.join("comparison-summary.json"),serde_json::to_vec(&summary).unwrap()).unwrap();
    let result=json!({"histograms":enabled,"counts":counts,"timestamp_checksum":checksum,"ingestion_cpu_s_including_replay_decode":ingest_cpu,"ingestion_wall_s":ingest_wall,"synchronous_processing_cpu_s":processing_cpu,"ingestion_usage":ingest_usage,"finalization_cpu_s":finalize_cpu,"finalization_wall_s":finalize_wall,"histogram_rebuild_wall_s":rebuild_seconds,"final_usage":usage(),"peak_block_buffer_bytes":s.engine.as_ref().unwrap().peak_buffered_bytes});
    fs::write(dst.join("benchmark.json"),serde_json::to_vec_pretty(&result).unwrap()).unwrap();println!("{result}");
}

//! Rewrites a sealed run into a new directory, never in place: the offline
//! optimizer experiment, and clearing selected streams from a sealed run.
use super::*;
use std::io::{Seek,SeekFrom};
fn flush(files:&mut storage::Files,stream:&str,rows:&mut Vec<Row>,schema:&[(String,String)]) {
    if rows.is_empty(){return;}
    if schema.get(1).is_some_and(|c|c.0=="group_id"||c.0=="series_id") {
        rows.sort_unstable_by_key(|r|(i32v(r[1].as_ref().unwrap()),int64(&r[0])));
    } else {rows.sort_unstable_by_key(|r|int64(&r[0]));}
    files.write_block(stream,rows,schema.to_vec());rows.clear();
}
pub(super) fn run(a:&[String]) {
    assert_eq!(a.len(),5,"optimize-copy SOURCE NEW_DIRECTORY metadata|payload|payload-time|jvm LEVEL");
    let source=Path::new(&a[1]);let dest=Path::new(&a[2]);assert!(!dest.exists(),"destination must be new");
    let level:i32=a[4].parse().unwrap();assert!((1..=9).contains(&level));
    let config=storage::live::sealed_config(source);let id=config["run_id"].as_str().unwrap();bundle::inspect(source,id).unwrap();
    let before=State::restore_mode(source,config.clone(),false).unwrap();assert!(before.sealed);
    let verify_start=Instant::now();let expected=before.verify_full();let retained_before=retained::verify(&before).unwrap();let verify_source_seconds=verify_start.elapsed().as_secs_f64();drop(before);
    let wall=Instant::now();let cpu=usage();
    let parent = dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let staging = (a[3] == "jvm").then(|| trim::Temporary(parent.join(format!(".jvm-copy-{}", now_inc()))));
    let output = staging.as_ref().map_or(dest, |stage| stage.0.as_path());
    let (state,peak_buffer)=rewrite(source,output,&a[3],level,&|_|true);
    let optimize_seconds=wall.elapsed().as_secs_f64();let after=usage();let verify=Instant::now();let actual=state.verify_full();assert_eq!(retained::verify(&state).unwrap(),retained_before);assert_eq!(actual,expected,"all raw/auxiliary fingerprints must match");
    if let Some(stage) = &staging {
        drop(state);
        assert!(!dest.exists(), "destination appeared during compaction");
        crate::platform::publish(&stage.0, dest).unwrap();
        crate::platform::sync_directory(parent).unwrap();
    }
    let report=json!({"mode":a[3],"level":level,"source":source,"destination":dest,"optimization_seconds":optimize_seconds,"optimization_cpu_seconds":after["cpu_seconds"].as_f64().unwrap()-cpu["cpu_seconds"].as_f64().unwrap(),"verify_source_seconds":verify_source_seconds,"verify_result_seconds":verify.elapsed().as_secs_f64(),"peak_buffer_charge_bytes":peak_buffer,"usage":usage(),"files":fs::read_dir(dest).unwrap().count(),"bytes":fs::read_dir(dest).unwrap().flatten().map(|e|e.metadata().unwrap().len()).sum::<u64>(),"fingerprints":actual,"verified":true});
    println!("{report}");
}

/// Copies the sealed run at `source` into the new directory `dest` and publishes
/// it. Metadata, summary and hardware snapshot are copied unchanged; payload
/// blocks are re-encoded for every stream `keep` accepts. Panics on failure.
pub(super) fn rewrite(source:&Path,dest:&Path,mode:&str,level:i32,keep:&dyn Fn(&str)->bool)->(State,usize) {
    assert!(mode=="jvm" || !source.join(retained::NAME).exists(),"rewriting retained TimescaleDB snapshots is not supported");
    let payload=match mode{"metadata"=>false,"payload"|"payload-time"|"compressed-copy"|"jvm"=>true,_=>panic!("unknown optimization")};
    let config=storage::live::sealed_config(source);
    fs::create_dir(dest).unwrap();
    fs::copy(source.join("manifest.json"),dest.join("manifest.json")).unwrap();
    if source.join(sealed_summary::NAME).exists(){fs::copy(source.join(sealed_summary::NAME),dest.join(sealed_summary::NAME)).unwrap();}
    if source.join(sealed_summary::HARDWARE).exists(){fs::copy(source.join(sealed_summary::HARDWARE),dest.join(sealed_summary::HARDWARE)).unwrap();}
    if mode=="jvm" && source.join(retained::NAME).exists() {
        fs::copy(source.join(retained::NAME),dest.join(retained::NAME)).unwrap();
    }
    let generation=storage::live::delta_count(source);
    let man=storage::live::reader_manifest(source,serde_json::from_slice(&fs::read(source.join("manifest.json")).unwrap()).unwrap()).0;
    let mut files=storage::Files {shared_segments:true,segment:None,out:dest.into(),mode:"breaktest-db".into(),level,open:BTreeMap::new(),entries:vec![],schemas:serde_json::from_value(man["schemas"].clone()).unwrap(),blocks:vec![]};
    let mut peak_buffer=0usize;
    if mode=="compressed-copy" || mode=="jvm" {
        // Preserve encoded columns exactly. Clearing one stream must not decode,
        // sort or recompress hundreds of millions of unrelated request rows.
        for stream in files.schemas.keys().cloned().collect::<Vec<_>>() {
            if !keep(&stream) {continue;}
            let blocks:Vec<_>=man["blocks"].as_array().unwrap().iter().filter(|b|b["stream"]==stream).collect();
            if blocks.is_empty() {continue;}
            assert!(!stream.contains('/') && !stream.contains('\\'));
            let path=dest.join(format!("retained-{stream}.breaktest-db"));
            let mut output=File::create(&path).unwrap();let mut hasher=Sha256::new();let mut offset=0u64;
            let mut buffer=vec![0u8;1024*1024];peak_buffer=peak_buffer.max(buffer.len());
            for block in blocks {
                let mut input=File::open(source.join(block["file"].as_str().unwrap())).unwrap();
                input.seek(SeekFrom::Start(block["offset"].as_u64().unwrap())).unwrap();
                let old_length = block["length"].as_u64().unwrap();
                let length = if mode == "jvm" && stream == "runtime_metrics" {
                    let mut rows = Vec::new();
                    codec::read_stream(input.take(old_length), |row| rows.push(row));
                    rows.sort_by_key(|r| int64(&r[0]));
                    let mut encoded = Vec::new();
                    codec::write(&mut encoded, &rows, &files.schemas[&stream], level);
                    let row_bytes = rows.iter().map(|r| r.len() * std::mem::size_of::<Option<Vec<u8>>>()
                        + r.iter().flatten().map(Vec::len).sum::<usize>()).sum::<usize>();
                    peak_buffer = peak_buffer.max(buffer.len() + row_bytes + encoded.len());
                    output.write_all(&encoded).unwrap();
                    hasher.update(&encoded);
                    encoded.len() as u64
                } else {
                    let mut remaining = old_length;
                    while remaining > 0 {
                        let count = remaining.min(buffer.len() as u64) as usize;
                        input.read_exact(&mut buffer[..count]).unwrap();
                        output.write_all(&buffer[..count]).unwrap();
                        hasher.update(&buffer[..count]);
                        remaining -= count as u64;
                    }
                    old_length
                };
                let mut copied=block.clone();copied["file"]=json!(path.file_name().unwrap().to_str().unwrap());copied["offset"]=json!(offset);
                copied["length"] = json!(length);
                files.blocks.push(copied);offset+=length;
            }
            output.sync_all().unwrap();drop(output);
            assert_eq!(storage::live::range_hash(&path,0,offset),hex::encode(hasher.finalize()),"retained compressed bytes changed");
            files.entries.push((stream,path));
        }
    } else if payload {
        for (stream,schema) in files.schemas.clone() {
            if !keep(&stream) {continue;}
            if stream=="requests_raw" {
                let mut packed=Vec::<storage::live::PackedRaw>::new();
                let mut blocks:Vec<_>=man["blocks"].as_array().unwrap().iter().filter(|b|b["stream"]==stream).collect();
                let time_blocks=mode=="payload-time";let mut bucket=None;
                if time_blocks {blocks.sort_by_key(|b|b["min_time"].as_i64().unwrap());}
                for block in blocks {
                    if time_blocks {
                        let next=block["min_time"].as_i64().unwrap().div_euclid(10_000_000);
                        assert_eq!(next,block["max_time"].as_i64().unwrap().div_euclid(10_000_000),"time-preserving experiment needs input blocks within 10s");
                        if bucket.is_some_and(|old|old!=next) && !packed.is_empty() {packed.sort_unstable_by_key(|r|(r.series,r.time));files.write_packed(&stream,&packed);packed.clear();}
                        bucket=Some(next);
                    }
                    let mut input=File::open(source.join(block["file"].as_str().unwrap())).unwrap();input.seek(SeekFrom::Start(block["offset"].as_u64().unwrap())).unwrap();
                    codec::read_stream(input.take(block["length"].as_u64().unwrap()),|row| {
                        packed.push(storage::live::PackedRaw::from_row(&row));peak_buffer=peak_buffer.max(packed.capacity()*std::mem::size_of::<storage::live::PackedRaw>());
                        if packed.len()==codec::MAX_ROWS {packed.sort_unstable_by_key(|r|(r.series,r.time));files.write_packed(&stream,&packed);packed.clear();}
                    });
                }
                if !packed.is_empty(){packed.sort_unstable_by_key(|r|(r.series,r.time));files.write_packed(&stream,&packed);}
                continue;
            }
            let mut rows=vec![];let mut charge=0;
            for block in man["blocks"].as_array().unwrap().iter().filter(|b|b["stream"]==stream) {
                let mut input=File::open(source.join(block["file"].as_str().unwrap())).unwrap();input.seek(SeekFrom::Start(block["offset"].as_u64().unwrap())).unwrap();
                codec::read_stream(input.take(block["length"].as_u64().unwrap()),|row| {
                    charge+=24+24*row.len()+row.iter().flatten().map(Vec::len).sum::<usize>();rows.push(row);peak_buffer=peak_buffer.max(charge);
                    if rows.len()>=128_000 || charge>=32*1024*1024 {flush(&mut files,&stream,&mut rows,&schema);charge=0;}
                });
            }
            flush(&mut files,&stream,&mut rows,&schema);
        }
        for key in files.open.keys().cloned().collect::<Vec<_>>(){files.close(&key);}
    } else {
        for f in man["files"].as_array().unwrap(){let name=f["file"].as_str().unwrap();fs::copy(source.join(name),dest.join(name)).unwrap();}
    }
    let deps:Vec<_>=files.entries.iter().map(|(stream,p)| {let bytes=fs::metadata(p).unwrap().len();json!({"stream":stream,"file":p.file_name().unwrap().to_str().unwrap(),"bytes":bytes,"sha256":storage::live::range_hash(p,0,bytes)})}).collect();
    for n in 0..generation {
        let mut delta=storage::live::read_delta(source,n);
        if payload {delta["blocks"]=if n+1==generation {json!(files.blocks)} else {json!([])};delta["files"]=if n+1==generation {json!(deps)}else{json!([])};}
        delta.sort_all_objects();
        let raw=serde_json::to_vec(&delta).unwrap();let wrapped=json!({"sha256":hex::encode(Sha256::digest(&raw)),"payload":delta});
        let encoded=zstd::encode_all(serde_json::to_vec(&wrapped).unwrap().as_slice(),3).unwrap();fs::write(storage::live::delta_path(dest,n),encoded).unwrap();
    }
    let state=State::restore_mode(dest,config,false).unwrap();bundle::publish(&state).unwrap();
    (state,peak_buffer)
}

/// Streams a sealed run may drop. Summaries, charts, statistics and trends are
/// served from aggregates, histograms and the sealed summary, which stay.
pub(super) const CLEARABLE:[&str;3]=["requests_raw","requests_error","browser_screenshots"];
/// Browser screenshots belong to error rows: clearing errors clears them too.
pub(super) fn with_dependents(streams:&[String])->Vec<String> {
    let mut all=streams.to_vec();
    if all.iter().any(|s|s=="requests_error") && !all.iter().any(|s|s=="browser_screenshots") {all.push("browser_screenshots".into());}
    all
}

/// Writes a verified copy of the sealed run without `streams` into the new
/// directory `dest`. Every remaining stream must keep its exact fingerprint.
/// Failures never use 503, which would halt the still-intact original run.
pub(super) fn clear(source:&Path,dest:&Path,id:&str,streams:&[String])->Result<Value> {
    let parent=dest.parent().unwrap_or(source);
    let available=operations::disk(parent)["available_bytes"].as_u64().unwrap_or(0);
    clear_with_space(source,dest,id,streams,available)
}
// The staged copy coexists with the original until the swap. Keep the same
// headroom the backend requires to start a run, so a clear (often the nightly
// retention job) never takes the last free space from a running test or from
// MongoDB on the same disk.
pub(super) const CLEAR_HEADROOM_BYTES:u64=1024*1024*1024;
pub(super) fn clear_with_space(source:&Path,dest:&Path,id:&str,streams:&[String],available:u64)->Result<Value> {
    if streams.is_empty() || streams.iter().any(|s|!CLEARABLE.contains(&s.as_str())) {
        return Err("400 only requests_raw, requests_error and browser_screenshots can be cleared".into());
    }
    let streams=&with_dependents(streams);
    // Only a published, sealed bundle is rewritten.
    if bundle::locate(source).is_none() || bundle::inspect(source,id).is_err() {
        return Err("409 finalize before clearing data".into());
    }
    let needed=retained_bytes(source,id,streams).saturating_add(CLEAR_HEADROOM_BYTES);
    if available<needed {
        return Err(format!("507 clearing needs {needed} free bytes (copy plus 1 GiB headroom); {available} available"));
    }
    let attempt=std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<Value> {
        let config=storage::live::sealed_config(source);
        let before=State::restore_mode(source,config,false)?;
        if !before.sealed {return Err("409 finalize before clearing data".into());}
        drop(before);
        // Validate source transfer checksums once, then verify copied encoded
        // bytes. This proves preservation without two full row-decoding scans.
        let marker=bundle::inspect(source,id)?;
        for file in marker["files"].as_array().unwrap().iter().filter(|f|f["metadata"]!=true) {
            let path=source.join(file["name"].as_str().unwrap());
            if storage::live::range_hash(&path,0,file["bytes"].as_u64().unwrap())!=file["sha256"].as_str().unwrap() {
                return Err("500 source payload checksum mismatch".into());
            }
        }
        let (_state,_)=rewrite(source,dest,"compressed-copy",3,&|stream|!streams.iter().any(|c|c==stream));
        bundle::inspect(dest,id)
    }));
    let result=attempt.unwrap_or_else(|_|Err("500 clearing data failed".into()));
    if result.is_err() && dest.exists() {let _=fs::remove_dir_all(dest);}
    result
}
/// Bytes the staged copy writes: retained payload blocks plus metadata files.
pub(super) fn retained_bytes(source:&Path,id:&str,streams:&[String])->u64 {
    let man=storage::live::reader_manifest(source,serde_json::from_slice(&fs::read(source.join("manifest.json")).unwrap_or_default()).unwrap_or_default()).0;
    let blocks:u64=man["blocks"].as_array().into_iter().flatten()
        .filter(|b|!streams.iter().any(|c|b["stream"]==c.as_str()))
        .filter_map(|b|b["length"].as_u64()).sum();
    let metadata:u64=bundle::inspect(source,id).ok().and_then(|m|m["files"].as_array().map(|f|f.iter()
        .filter(|f|f["metadata"]==true).filter_map(|f|f["bytes"].as_u64()).sum())).unwrap_or(0);
    blocks.saturating_add(metadata)
}

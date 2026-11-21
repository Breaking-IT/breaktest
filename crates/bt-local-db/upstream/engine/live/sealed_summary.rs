//! Optional, write-once derived summary. Old bundles remain readable unchanged.
use super::*;
pub(super) const NAME: &str = "summary-v1.json.zstd";
pub(super) const HARDWARE: &str = "generator-hardware-v1.json";
fn validate_hardware(v: &Value) -> Result<()> {
    if !v["by_location"].is_object() || !v["totals"].is_object() || !v["has_location_data"].is_boolean() {
        return Err("400 invalid generator hardware statistics".into());
    }
    for stats in std::iter::once(&v["totals"]).chain(v["by_location"].as_object().unwrap().values()) {
        for key in ["count", "total_cpu", "total_memory_gb"] {
            if !stats[key].as_f64().is_some_and(|n| n.is_finite() && n >= 0.0) {
                return Err("400 invalid generator hardware totals".into());
            }
        }
    }
    Ok(())
}
pub(super) fn hardware(s:&State) -> Result<Value> {
    let path=s.root.join(HARDWARE);
    if !path.exists() {return Ok(Value::Null);}
    let v:Value=serde_json::from_slice(&fs::read(path).map_err(|_|"503 hardware read")?).map_err(|_|"503 hardware JSON")?;
    if v["format"]!="breaktest-generator-hardware-v1" || v["run_id"]!=s.config["run_id"] {
        return Err("503 hardware identity".into());
    }
    validate_hardware(&v["statistics"])?;
    Ok(v["statistics"].clone())
}
pub(super) fn snapshot_hardware(s:&State, stats:&Value) -> Result<()> {
    validate_hardware(stats)?;
    if s.root.join(HARDWARE).exists() {
        if hardware(s)? != *stats {return Err("409 hardware snapshot already exists".into());}
        return Ok(());
    }
    if s.sealed {return Err("409 cannot alter sealed hardware".into());}
    let value=json!({"format":"breaktest-generator-hardware-v1","run_id":s.config["run_id"],"statistics":stats});
    let bytes=serde_json::to_vec(&value).map_err(|_|"400 hardware JSON")?;
    let tmp=s.root.join(format!("{HARDWARE}.tmp"));
    let mut f=File::create(&tmp).map_err(|_|"503 hardware staging")?;
    f.write_all(&bytes).and_then(|_|f.sync_all()).map_err(|_|"503 hardware sync")?;
    crate::platform::publish(tmp,s.root.join(HARDWARE)).map_err(|_|"503 hardware rename")?;
    crate::platform::sync_directory(&s.root).map_err(|_|"503 hardware directory sync")?;
    Ok(())
}
fn load(s:&State)->Result<Value> {
    let bytes=fs::read(s.root.join(NAME)).map_err(|_|"503 sealed summary read")?;
    let mut raw=vec![];
    zstd::stream::read::Decoder::new(bytes.as_slice()).map_err(|_|"503 summary compression")?
        .read_to_end(&mut raw).map_err(|_|"503 summary decode")?;
    let v:Value=serde_json::from_slice(&raw).map_err(|_|"503 summary JSON")?;
    if v["format"]!="breaktest-sealed-summary-v1" || v["run_id"]!=s.config["run_id"] || v["generation"]!=s.generation {
        return Err("503 summary identity".into());
    }
    Ok(v)
}
pub(super) fn answer(s:&State,q:&Value)->Result<Option<Value>> {
    if q["table"]=="summary_bounds" {
        if !s.sealed || !s.root.join(NAME).exists() {return Ok(Some(json!({})));}
        let v=load(s)?;
        let bounds:Vec<_>=["requests_raw","transactions"].iter().filter_map(|k| {
            let b=&v["queries"][k];
            if b["empty"]==true {None} else {Some((b["min"].as_i64()?,b["max"].as_i64()?))}
        }).collect();
        let stats=&v["queries"]["statistics"]["response"];
        let totals=|name:&str| -> Option<i64> {
            let index=stats["columns"].as_array()?.iter().position(|x|x==name)?;
            stats["rows"].as_array()?.iter().map(|r|r[index].as_i64()).sum()
        };
        return Ok(Some(json!({"min_us":bounds.iter().map(|b|b.0).min(),"max_us":bounds.iter().map(|b|b.1).max(),
            "total_requests":totals("total_count"),"total_errors":totals("total_errors")})));
    }
    if q["table"]=="generator_hardware" {
        return Ok(Some(json!({"statistics":if s.sealed {hardware(s)?} else {Value::Null}})));
    }
    if !s.sealed || q["filters"].as_object().is_some_and(|v|!v.is_empty()) {return Ok(None);}
    if q["table"]=="transactions_run_aggregated" && s.root.join(NAME).exists() {
        let v=load(s)?;
        if let Some(response)=v.get("transactions_run_aggregated") {return Ok(Some(response.clone()));}
        return Ok(None); // Older immutable bundles calculate on read, never rewrite.
    }
    if q["table"]=="requests_aggregated_1s" && q["correct_connect"]==true && q["metrics_bucket_us"].as_i64().is_some_and(|w|w>=1_000_000 && w%1_000_000==0) && q["metric_states"]!=true && s.root.join(NAME).exists() {
        let v=load(s)?;let start=q["start_us"].as_i64().ok_or("400 start_us")?;let end=q["end_us"].as_i64().ok_or("400 end_us")?;
        if let Some(rows)=v["metrics_1s"].as_array() {
            // The last partial second still requires read-time connect repair unless
            // the range contains the entire raw stream.
            if end%1_000_000==0 || v["queries"]["requests_raw"]["max"].as_i64().is_some_and(|t|end>t) {
                let width=q["metrics_bucket_us"].as_i64().unwrap();
                let mut buckets=BTreeMap::<i64,(i64,indexed::DecimalMean,indexed::DecimalMean)>::new();
                for row in rows {
                    let t=row[0].as_i64().ok_or("503 metric time")?;
                    if t<start || t>=end {continue;}
                    let b=buckets.entry(t.div_euclid(width)*width).or_default();b.0+=row[1].as_i64().ok_or("503 metric count")?;
                    let rt:Row=serde_json::from_value(row[4].clone()).map_err(|_|"503 metric state")?;
                    let tcp:Row=serde_json::from_value(row[5].clone()).map_err(|_|"503 metric state")?;
                    b.1.merge_state(&rt);b.2.merge_state(&tcp);
                }
                return Ok(Some(json!({"columns":["time","count","response_mean","connect_mean"],"rows":buckets.into_iter().map(|(t,(n,rt,tcp))|json!([t,n,rt.decimal(),tcp.decimal()])).collect::<Vec<_>>(),"coverage":v["queries"]["statistics"]["response"]["coverage"]})));
            }
        }
    }
    let kind=if q["table"]=="requests_aggregated_1s" && q["collapse_time"]==true && q["histograms"]==true {
        if q["final_statistics"]==true {"statistics"} else {"groups"}
    } else if q["distinct"]==true && q["columns"]==json!(["location"]) {
        match q["table"].as_str() {Some("requests_raw")=>"requests_raw",Some("transactions")=>"transactions",_=>return Ok(None)}
    } else {return Ok(None)};
    if !s.root.join(NAME).exists() {return Ok(None);}
    let v=load(s)?;let item=&v["queries"][kind];
    if item.is_null() {return Ok(None);} // Not saved: calculate on read.
    let start=q["start_us"].as_i64().ok_or("400 start_us")?;let end=q["end_us"].as_i64().ok_or("400 end_us")?;
    if item["empty"]==true || (start<=item["min"].as_i64().ok_or("503 summary bounds")? && end>item["max"].as_i64().ok_or("503 summary bounds")?) {
        return Ok(Some(item["response"].clone()));
    }
    Ok(None)
}
/// Saved at seal; bundles sealed before run peaks existed calculate on read
/// and are never rewritten (the service caches the answer per sealed run).
pub(super) fn run_peaks(s:&State)->Result<Value> {
    if s.sealed && s.root.join(NAME).exists() {
        if let Some(peaks)=load(s)?.get("run_peaks") {return Ok(peaks.clone());}
    }
    run_peaks::calculate(s)
}
struct SummaryBuffer(Vec<u8>);
impl Write for SummaryBuffer {
    fn write(&mut self,b:&[u8])->std::io::Result<usize> {
        self.0.extend_from_slice(b);Ok(b.len())
    }
    fn flush(&mut self)->std::io::Result<()> {Ok(())}
}
pub(super) fn publish(s:&State)->Result<()> {
    if s.root.join(NAME).exists() {load(s)?;return Ok(());}
    let engine=s.engine.as_ref().ok_or("503 shared engine")?;
    let mut queries=serde_json::Map::new();
    let mut req_bounds=None::<(i64,i64)>;
    engine.scan_projected("aggregate_state",0,i64::MAX,&[0],|r| {
        let t=int64(&r[0]);req_bounds=Some(req_bounds.map_or((t,t),|(a,b)|(a.min(t),b.max(t))));
    });
    let (min,max)=req_bounds.unwrap_or((s.frontier*1_000_000,s.frontier*1_000_000));
    // Only final statistics are served from here; per-group histograms ("groups")
    // were never read by the application and are no longer saved.
    for (key,final_stats) in [("statistics",true)] {
        let response=s.read(&json!({"table":"requests_aggregated_1s","start_us":min,"end_us":max+1,"histograms":true,"collapse_time":true,"final_statistics":final_stats}))?;
        queries.insert(key.into(),json!({"min":min,"max":max,"empty":req_bounds.is_none(),"response":response}));
    }
    for table in ["requests_raw","transactions"] {
        let mut bounds=None::<(i64,i64)>;let mut locations=std::collections::BTreeSet::new();
        if table=="requests_raw" {
            // The immutable block index has exact timestamp bounds and only the
            // series actually in each block, but only once every buffer is flushed.
            if engine.raw_buffered() {return Err("409 raw rows not flushed before summary".into());}
            for block in &engine.files.blocks {
                if block["stream"]!=table {continue;}
                if let (Some(a),Some(b))=(block["min_time"].as_i64(),block["max_time"].as_i64()) {
                    bounds=Some(bounds.map_or((a,b),|(x,y)|(x.min(a),y.max(b))));
                }
                for id in block["ids"].as_array().ok_or("503 raw block series")? {
                    let row=engine.series.rows.get(id.as_u64().ok_or("503 raw series id")? as usize).ok_or("503 raw series")?;
                    locations.insert(text(&row[4]));
                }
            }
        } else {
            engine.scan_projected(table,0,i64::MAX,&[0,2],|r| {
                let t=int64(&r[0]);bounds=Some(bounds.map_or((t,t),|(a,b)|(a.min(t),b.max(t))));
                locations.insert(text(&r[2]));
            });
        }
        let (min,max)=bounds.unwrap_or((0,0));
        let coverage=queries["statistics"]["response"]["coverage"].clone();
        queries.insert(table.into(),json!({"min":min,"max":max,"empty":bounds.is_none(),"response":{"columns":["location"],"rows":locations.into_iter().map(|x|json!([x])).collect::<Vec<_>>(),"coverage":coverage}}));
    }
    // Only 1-second states. Mergeable decimal states retain the exact legacy
    // mean-of-means weighting for any requested coarser view.
    let mut metrics=vec![];
    // Imported runs serve these charts from their authoritative retained snapshot.
    // Building a native cache would scan that whole snapshot for each time window.
    if let Some((mut left,max))=req_bounds.filter(|_| !s.root.join(retained::NAME).exists()) {
    while left<=max {
        let right=(left+40_000_000).min(max+1_000_000);
        let response=s.read(&json!({"table":"requests_aggregated_1s","start_us":left,"end_us":right,"metrics_bucket_us":1_000_000,"metric_states":true,"correct_connect":true}))?;
        metrics.extend(response["rows"].as_array().ok_or("503 metric rows")?.iter().cloned());left=right;
    }
    }
    let transactions=transaction_summary::calculate(s)?;
    let peaks=run_peaks::calculate(s)?;
    let v=json!({"transactions_run_aggregated":transactions,"run_peaks":peaks,"format":"breaktest-sealed-summary-v1","run_id":s.config["run_id"],"generation":s.generation,"queries":queries,"metrics_1s":metrics});
    let mut raw=SummaryBuffer(vec![]);serde_json::to_writer(&mut raw,&v).map_err(|_|"503 summary encoding")?;
    let compressed=zstd::encode_all(raw.0.as_slice(),3).map_err(|_|"503 summary compress")?;
    let tmp=s.root.join(format!("{NAME}.tmp"));
    if tmp.exists() {fs::remove_file(&tmp).map_err(|_|"503 stale summary staging")?;}
    let mut file=File::options().create_new(true).write(true).open(&tmp).map_err(|_|"503 summary staging")?;
    file.write_all(&compressed).and_then(|_|file.sync_all()).map_err(|_|"503 summary sync")?;
    crate::platform::publish(tmp,s.root.join(NAME)).map_err(|_|"503 summary publication")?;
    crate::platform::sync_directory(&s.root).map_err(|_|"503 summary directory sync")?;
    Ok(())
}

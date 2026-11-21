//! Run-scoped generator observations from the authenticated application.
use super::*;
pub(super) fn columns()->Vec<(String,String)> {
    let names=["time","run_id","generator_name","location","node_name","source","container_id","container_name","container_image","app","status","cpu_percent","load_1m","cpu_count","memory_free_mb","memory_total_mb","memory_used_mb","memory_used_percent","network_bytes_in_per_sec","network_bytes_out_per_sec","network_bits_per_sec"];
    names.iter().enumerate().map(|(i,n)|(n.to_string(),if i==0 {"timestamp with time zone"} else if i>=11 {"double precision"} else {"text"}.to_string())).collect()
}
pub(super) fn ingest(s:&mut State,v:&Value)->Result<Value> {
    let input=v["rows"].as_array().ok_or("400 monitoring rows")?;
    let mut rows=vec![];
    for r in input {
        let r=r.as_array().ok_or("400 monitoring row")?;
        if r.len()!=21 || r[1]!=s.config["run_id"] {return Err("400 monitoring scope or shape".into());}
        let t=r[0].as_i64().ok_or("400 monitoring time")?;
        if t<0 {return Err("400 monitoring time".into());}
        let mut row=vec![Some(t.to_be_bytes().to_vec())];
        for (i,value) in r.iter().enumerate().skip(1) {
            row.push(if value.is_null(){None} else if i>=11 {
                Some(value.as_f64().filter(|n|n.is_finite()).ok_or("400 monitoring number")?.to_be_bytes().to_vec())
            } else {let text=value.as_str().ok_or("400 monitoring text")?;Some(text.as_bytes().to_vec())});
        }
        rows.push(row);
    }
    let range=rows.iter().map(|r|int64(&r[0])).fold(None,|range:Option<(i64,i64)>,t|Some(range.map_or((t,t.saturating_add(1)),|(a,b)|(a.min(t),b.max(t.saturating_add(1))))));
    s.engine.as_mut().ok_or("409 shared engine")?.auxiliary("load_generator_metrics",rows,columns());
    if let Some((a,b))=range {s.chart_changes.note(a,b);}
    Ok(json!({"accepted":input.len()}))
}

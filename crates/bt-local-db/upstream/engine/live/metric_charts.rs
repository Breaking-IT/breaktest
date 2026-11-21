//! Projected, bounded system chart reductions. Never return unrelated runtime metrics.
use super::*;
pub(super) fn guarded<T>(f:impl FnOnce()->Result<T>)->Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_|
        Err("409 run changed during read; retry".into()))
}
pub(super) fn spec(table:&str)->Option<(&'static str,&'static [usize])> {
    match table {
        "jvm_chart"=>Some(("runtime_metrics", &[0,2,3,4,5,6])),
        "hardware_chart"=>Some(("load_generator_metrics", &[0,2,5,11,17,20])),
        _=>None,
    }
}
pub(super) fn reduce(q:&Value,scan:&mut dyn FnMut(i64,i64,&mut dyn FnMut(Row)),coverage:Value)->Result<Value> {
    reduce_with(q,scan,None,coverage)
}
/// JVM heap per (second, chart node): one row per generator-second instead of
/// every runtime metric row. Prepared outside the run lock and written beside
/// the raw rows, so it is visible as soon as the batch is (no frontier wait).
pub(super) const JVM_STREAM:&str="jvm_heap_1s";
/// Run config flag: every runtime_metrics batch of this run also wrote JVM_STREAM.
pub(super) const JVM_FLAG:&str="jvm_aggregates_v1";
pub(super) fn jvm_columns()->Vec<(String,String)> {
    [("time","bigint"),("node_name","text"),("sum","double precision"),("count","bigint")].into_iter().map(|(a,b)|(a.into(),b.into())).collect()
}
fn jvm_value(r:&Row)->Option<String> {
    if text(&r[4]).as_deref()!=Some("jmeter") || text(&r[5]).as_deref()!=Some("jvm_heap_used_percent") {return None;}
    Some(text(&r[3]).filter(|x|!x.is_empty()).or_else(||text(&r[2]).filter(|x|!x.is_empty())).unwrap_or_else(||"JMeter".into()))
}
fn finite(cell:&Option<Vec<u8>>)->Option<f64> {
    cell.as_ref().map(|b|f64::from_be_bytes(b.as_slice().try_into().unwrap())).filter(|v|v.is_finite())
}
/// Reduce raw runtime_metrics rows to JVM_STREAM rows. A node-second whose
/// heap values are all null keeps a zero-count row: the chart shows it as null.
pub(super) fn jvm_rows(rows:&[Row])->Vec<Row> {
    let mut groups=BTreeMap::<(i64,String),(f64,i64)>::new();
    for r in rows {
        let Some(name)=jvm_value(r) else {continue;};
        let g=groups.entry((int64(&r[0]).div_euclid(1_000_000)*1_000_000,name)).or_insert((0.,0));
        if let Some(v)=finite(&r[6]) {g.0+=v;g.1+=1;}
    }
    groups.into_iter().map(|((t,name),(sum,n))|vec![i64cell(t),Some(name.into_bytes()),Some(sum.to_be_bytes().to_vec()),i64cell(n)]).collect()
}
/// Whole seconds of a JVM chart query that the aggregate stream can answer;
/// partial seconds at either edge still come from raw rows.
pub(super) fn jvm_span(config:&Value,q:&Value,start:i64,end:i64)->Option<(i64,i64)> {
    if config[JVM_FLAG]!=true || q["table"]!="jvm_chart" || q["force_raw"]==true {return None;}
    q["bucket_us"].as_i64().filter(|w|*w>0 && w%1_000_000==0)?;
    let left=(start+999_999).div_euclid(1_000_000)*1_000_000;let right=end.div_euclid(1_000_000)*1_000_000;
    (left<right).then_some((left,right))
}
pub(super) fn reduce_with(q:&Value,scan:&mut dyn FnMut(i64,i64,&mut dyn FnMut(Row)),aggregated:Option<&mut dyn FnMut(&mut dyn FnMut(Row))>,coverage:Value)->Result<Value> {
    let _profile=crate::engine::profile::span("system_chart_reduce");
    let start=q["start_us"].as_i64().ok_or("400 start_us")?;
    let end=q["end_us"].as_i64().ok_or("400 end_us")?;
    let width=q["bucket_us"].as_i64().filter(|x|*x>0).ok_or("400 bucket_us")?;
    if start<0 || end<=start || end>MAX_SECONDS*1_000_000 {return Err("400 query range".into());}
    let jvm=q["table"]=="jvm_chart";
    let mut groups=BTreeMap::<(i64,String),[(f64,u64);3]>::new();
    scan(start,end,&mut |r| {
        let name=if jvm {
            let Some(name)=jvm_value(&r) else {return;};name
        } else {
            if text(&r[5]).as_deref()!=Some("agent") {return;}
            text(&r[2]).unwrap_or_default()
        };
        let key=(int64(&r[0]).div_euclid(width)*width,name);
        let sums=groups.entry(key).or_insert([(0.,0);3]);
        let cols:&[usize]=if jvm {&[6]} else {&[11,17,20]};
        for (i,&col) in cols.iter().enumerate() {
            if let Some(b)=&r[col] {let value=f64::from_be_bytes(b.as_slice().try_into().unwrap());if value.is_finite(){sums[i].0+=value;sums[i].1+=1;}}
        }
    });
    if let Some(aggregated)=aggregated {
        aggregated(&mut |r| {
            let sums=groups.entry((int64(&r[0]).div_euclid(width)*width,text(&r[1]).unwrap_or_default())).or_insert([(0.,0);3]);
            if let (Some(sum),Some(n))=(finite(&r[2]),r[3].as_ref()) {sums[0].0+=sum;sums[0].1+=i64v(n) as u64;}
        });
    }
    let rows:Vec<Value>=groups.into_iter().map(|((time,name),sums)|{
        let mut row=vec![json!(time),json!(name)];
        for (sum,n) in sums.iter().take(if jvm {1}else{3}) {row.push(if *n==0 {Value::Null}else{json!(sum/(*n as f64))});}
        json!(row)
    }).collect();
    Ok(json!({"columns":if jvm {vec!["time","node_name","value"]}else{vec!["time","node_name","cpu","memory","network"]},"rows":rows,"coverage":coverage}))
}

/// A fixed view of telemetry while seal holds the exclusive run lock. Scan plans
/// own buffered projected rows and refer only to append-only published bytes.
pub(super) struct Snapshot {
    jvm:storage::live::ScanPlan,
    hardware:storage::live::ScanPlan,
    coverage:Value,
}
impl Snapshot {
    pub(super) fn capture(s:&State)->Result<Self> {
        let engine=s.engine.as_ref().ok_or("409 shared engine required")?;
        Ok(Self {
            jvm:engine.plan_projected("runtime_metrics",0,i64::MAX,&[0,2,3,4,5,6]),
            hardware:engine.plan_projected("load_generator_metrics",0,i64::MAX,&[0,2,5,11,17,20]),
            coverage:json!({"frontier_us":s.frontier*1_000_000,"sealed":s.sealed,"unknown":s.unknown,"finalizing":true}),
        })
    }
    pub(super) fn query(&self,q:&Value)->Result<Value> {
        let plan=if q["table"]=="jvm_chart" {&self.jvm}else{&self.hardware};
        reduce(q,&mut |a,b,c|plan.scan(a,b,c),self.coverage.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hardware_filters_sources_and_averages_nonnull_values() {
        let row=|source:&str,cpu:Option<f64>| {
            let mut r=vec![None;21];r[0]=i64cell(100_000);r[2]=Some(b"lg".to_vec());r[5]=Some(source.as_bytes().to_vec());
            r[11]=cpu.map(|x|x.to_be_bytes().to_vec());r[20]=Some(1048576f64.to_be_bytes().to_vec());r
        };
        let rows=vec![row("agent",Some(10.)),row("agent",Some(30.)),row("agent",None),row("container",Some(100.))];
        let q=json!({"table":"hardware_chart","start_us":0,"end_us":1_000_000,"bucket_us":1_000_000});
        let result=reduce(&q,&mut |_,_,c|for r in &rows {c(r.clone());},json!({})).unwrap();
        assert_eq!(result["rows"],json!([[0,"lg",20.,null,1048576.]]));
    }
    #[test]
    fn filters_nulls_boundaries_and_multiple_generators() {
        let make=|t,name:&str,metric:&str,value:Option<f64>|vec![i64cell(t),None,Some(b"Cape Town".to_vec()),Some(name.as_bytes().to_vec()),Some(b"jmeter".to_vec()),Some(metric.as_bytes().to_vec()),value.map(|x|x.to_be_bytes().to_vec())];
        let rows=vec![make(100_000,"a","jvm_heap_used_percent",Some(10.)),make(200_000,"a","jvm_heap_used_percent",None),make(300_000,"a","jvm_heap_used_percent",Some(30.)),make(400_000,"a","threads",Some(999.)),make(500_000,"b","jvm_heap_used_percent",None),make(1_000_000,"a","jvm_heap_used_percent",Some(90.))];
        let q=json!({"table":"jvm_chart","start_us":0,"end_us":1_000_000,"bucket_us":1_000_000});
        let answer=reduce(&q,&mut |a,b,c|for r in &rows {if int64(&r[0])>=a && int64(&r[0])<b {c(r.clone());}},json!({})).unwrap();
        assert_eq!(answer["rows"],json!([[0,"a",20.],[0,"b",null]]));
        let mut bad=q;bad["bucket_us"]=json!(0);
        assert!(reduce(&bad,&mut |_,_,_|panic!("invalid query scanned"),json!({})).is_err());
    }
}

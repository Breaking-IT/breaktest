//! Additive 1s chart states published at the watermark; no raw payload rewrites.
use super::*;
pub(super) type Groups=BTreeMap<(i64,Row),(i64,i64)>;
// Optional bounded accelerator. Raw data remains canonical, including after
// recovery or cache eviction; never infer completeness from this cache.
#[derive(Default)]
pub(super) struct Pending { floor:i64, bytes:usize, seconds:BTreeMap<i64,(Groups,Groups)> }
impl Pending {
    pub(super) fn reset_through(&mut self,time:i64) {self.seconds.clear();self.bytes=0;self.floor=time.div_euclid(1_000_000)*1_000_000+1_000_000;}
    fn take(&mut self,time:i64)->Option<(Groups,Groups)> {
        if time<self.floor {return None;}
        let groups=self.seconds.remove(&time).unwrap_or_default();
        self.bytes=self.bytes.saturating_sub(charge(&groups.0)+charge(&groups.1));Some(groups)
    }
}
fn charge(g:&Groups)->usize {g.keys().map(|(_,k)|128+k.len()*24+k.iter().flatten().map(Vec::len).sum::<usize>()).sum()}
fn add(groups:&mut Groups,t:i64,key:Row,value:Option<i32>) {
    let g=groups.entry((t.div_euclid(1_000_000)*1_000_000,key)).or_default();
    if let Some(v)=value {g.0+=v as i64;g.1+=1;}
}
fn rows(groups:Groups)->Vec<Row> {
    groups.into_iter().map(|((t,key),(sum,n))| {let mut r=vec![i64cell(t)];r.extend(key);r.extend([i64cell(sum),i64cell(n)]);r}).collect()
}
fn columns(location:bool)->Vec<(String,String)> {
    let names=if location {vec!["time","sampler_name","transaction_name","location","sum","count"]} else {vec!["time","transaction_name","sum","count"]};
    let last=names.len()-2;
    names.into_iter().enumerate().map(|(i,n)|(n.into(),if i==0 || i>=last {"bigint"}else{"text"}.into())).collect()
}
fn write(s:&mut State,loc:Groups,tx:Groups) {
    let engine=s.engine.as_mut().unwrap();
    if !loc.is_empty() {
        let mut totals=Groups::new();
        for ((t,key),(sum,n)) in &loc {let g=totals.entry((*t,vec![key[2].clone()])).or_default();g.0+=sum;g.1+=n;}
        let mut cols=columns(false);cols[1].0="location".into();
        engine.auxiliary("location_totals_1s",rows(totals),cols);
        engine.auxiliary("request_locations_1s",rows(loc),columns(true));
    }
    if !tx.is_empty() {engine.auxiliary("transaction_charts_1s",rows(tx),columns(false));}
}
pub(super) fn close(s:&mut State,second:i64) {
        let _profile=crate::engine::profile::span("chart_close");
    if !s.chart_aggregates {return;}
    let start=second*1_000_000;let end=start+1_000_000;
    if let Some((loc,tx))=s.prepared_charts.take(start) {write(s,loc,tx);return;}
    let engine=s.engine.as_ref().unwrap();
    let mut by_series=BTreeMap::<usize,(i64,i64)>::new();
    engine.scan_projected("requests_raw",start,end,&[0,1,6],|r| {
        let g=by_series.entry(i32v(r[1].as_ref().unwrap()) as usize).or_default();
        if let Some(v)=&r[6] {g.0+=i32v(v) as i64;g.1+=1;}
    });
    let mut loc=Groups::new();
    for (id,(sum,n)) in by_series {
        let d=&engine.series.rows[id];let key=vec![d[0].clone(),d[1].clone(),d[4].clone()];
        let g=loc.entry((start,key)).or_default();g.0+=sum;g.1+=n;
    }
    let mut tx=Groups::new();
    engine.scan_projected("transactions",start,end,&[0,3,7],|r|add(&mut tx,int64(&r[0]),vec![r[3].clone()],r[7].as_ref().map(|v|i32v(v))));
    write(s,loc,tx);
}
// Prepared outside the run lock; keys are allocated once per series/second,
// never once per late sample. Classify against the current frontier at commit.
pub(super) fn prepare(raw:&[storage::live::PackedRaw],series:&[Row],transactions:&[Row])->(Groups,Groups) {
    let _profile=crate::engine::profile::span("chart_prepare");
    let mut numeric=BTreeMap::<(i64,i32),(i64,i64)>::new();
    for r in raw {let g=numeric.entry((r.time.div_euclid(1_000_000)*1_000_000,r.series)).or_default();if let Some(v)=r.response(){g.0+=v as i64;g.1+=1;}}
    let mut loc=Groups::new();
    for ((t,id),(sum,n)) in numeric {let d=&series[id as usize];let g=loc.entry((t,vec![d[0].clone(),d[1].clone(),d[4].clone()])).or_default();g.0+=sum;g.1+=n;}
    let mut tx=Groups::new();
    for r in transactions {add(&mut tx,int64(&r[0]),vec![r[3].clone()],r[7].as_ref().map(|v|i32v(v)));}
    (loc,tx)
}
pub(super) fn late_prepared(s:&mut State,mut loc:Groups,mut tx:Groups) {
    let _profile=crate::engine::profile::span("chart_late_commit");
    if !s.chart_aggregates {return;}
    let end=s.frontier*1_000_000;
    let newest=loc.keys().chain(tx.keys()).map(|(t,_)|*t).max().unwrap_or(end);
    let mut future_loc=Groups::new();let mut future_tx=Groups::new();
    loc.retain(|(t,k),v| {if *t>=end {future_loc.insert((*t,k.clone()),*v);false}else{true}});
    tx.retain(|(t,k),v| {if *t>=end {future_tx.insert((*t,k.clone()),*v);false}else{true}});
    for (which,groups) in [future_loc,future_tx].into_iter().enumerate() {
        for ((t,k),v) in groups {
            if t<s.prepared_charts.floor {continue;}
            let pair=s.prepared_charts.seconds.entry(t).or_default();let g=if which==0 {&mut pair.0}else{&mut pair.1};
            if !g.contains_key(&(t,k.clone())) {s.prepared_charts.bytes+=128+k.len()*24+k.iter().flatten().map(Vec::len).sum::<usize>();}
            let a=g.entry((t,k)).or_default();a.0+=v.0;a.1+=v.1;
        }
    }
    if s.prepared_charts.bytes>8*1024*1024 {s.prepared_charts.reset_through(newest);}

    write(s,loc,tx);
}
fn matches(q:&Value,names:&[&str],key:&Row)->bool {
    q["filters"].as_object().is_none_or(|filters| filters.iter().all(|(name,wanted)| {
        let actual=names.iter().position(|&n|n==name).map(|i| {
            if name=="location" {json!(text(&key[i]).filter(|s|!s.is_empty()).unwrap_or_else(||"Unknown".into()))}else{json!(text(&key[i]))}
        }).unwrap_or(Value::Null);
        wanted.as_array().map_or(wanted==&actual,|v|v.contains(&actual))
    }))
}
pub(super) fn query(s:&State,q:&Value)->Result<Value> {
    let engine=s.engine.as_ref().ok_or("409 engine")?;
    let start=q["start_us"].as_i64().unwrap();let end=q["end_us"].as_i64().unwrap();
    let width=q["bucket_us"].as_i64().filter(|&w|w>0).ok_or("400 bucket_us")?;
    let location=q["table"]=="request_locations";
    let left=((start+999_999)/1_000_000)*1_000_000;
    let right=(end/1_000_000*1_000_000).min(s.frontier*1_000_000);
    let use_agg=s.chart_aggregates && q["force_raw"]!=true && width>=1_000_000 && width%1_000_000==0 && left<right;
    let aggregate_rows=std::cell::Cell::new(0usize);let raw_rows=std::cell::Cell::new(0usize);
    let mut groups=BTreeMap::<(i64,String),(i64,i64)>::new();
    let location_only=location && q["filters"].as_object().is_none_or(|f|f.keys().all(|k|k=="location"));
    let mut add=|t:i64,key:Row,sum:i64,n:i64| {
        let names=if location {vec!["sampler_name","transaction_name","location"]}else{vec!["transaction_name"]};
        if !matches(q,&names,&key) {return;}
        let name=text(key.last().unwrap()).filter(|s|!s.is_empty()).unwrap_or_else(||"Unknown".into());
        let k=(t.div_euclid(width)*width,name);
        let g=groups.entry(k).or_default();g.0+=sum;g.1+=n;
    };
    if use_agg {
        engine.scan_range(if location_only {"location_totals_1s"}else if location {"request_locations_1s"}else{"transaction_charts_1s"},left,right,|r| {
            aggregate_rows.set(aggregate_rows.get()+1);let n=r.len();
            let key=if location_only {vec![None,None,r[1].clone()]}else{r[1..n-2].to_vec()};
            add(int64(&r[0]),key,int64(&r[n-2]),int64(&r[n-1]));
        });
    }
    let ranges=if use_agg {vec![(start,left.min(end)),(right.max(start),end)]} else {vec![(start,end)]};
    for (a,b) in ranges.into_iter().filter(|(a,b)|a<b) {
        if location {
            // Precompute filters and labels once; the raw tail groups integer series IDs.
            let mut labels=Vec::<Row>::new();let mut locations=BTreeMap::<String,usize>::new();
            let ids:Vec<_>=engine.series.rows.iter().map(|d| {
                let key=vec![d[0].clone(),d[1].clone(),d[4].clone()];
                if !matches(q,&["sampler_name","transaction_name","location"],&key) {return None;}
                let name=text(&d[4]).filter(|x|!x.is_empty()).unwrap_or_else(||"Unknown".into());
                Some(*locations.entry(name).or_insert_with(|| {let id=labels.len();labels.push(key);id}))
            }).collect();
            // Short, dense charts use bounded numeric buckets, without allocating a
            // row/cell or searching a tree for every sample. Keep a sparse fallback
            // for wide ranges or many locations; neither path changes resolution.
            let first=a.div_euclid(width);let count=(b-1).div_euclid(width)-first+1;
            let dense_size=(count as usize).checked_mul(labels.len()).filter(|n|*n<=200_000);
            let mut dense=dense_size.map(|n|vec![(0i64,0i64,false);n]);
            let mut raw=BTreeMap::<(i64,usize),(i64,i64)>::new();
            let common=ids.first().copied().flatten().filter(|id|ids.iter().all(|x|*x==Some(*id)));
            let columns:&[usize]=if common.is_some() {&[0,6]}else{&[0,1,6]};
            engine.scan_numeric("requests_raw",a,b,columns,|r| {
                raw_rows.set(raw_rows.get()+1);
                let Some(id)=common.or_else(||ids[r[1].unwrap() as usize]) else {return;};
                let time=r[0].unwrap().div_euclid(width);let value=r[r.len()-1];
                if let Some(buckets)=dense.as_mut() {
                    let g=&mut buckets[(time-first) as usize*labels.len()+id];g.2=true;
                    if let Some(v)=value {g.0+=v;g.1+=1;}
                } else {
                    let k=(time*width,id);
                    let g=raw.entry(k).or_default();if let Some(v)=value {g.0+=v;g.1+=1;}
                }
            });
            if let Some(buckets)=dense {
                for (i,(sum,n,present)) in buckets.into_iter().enumerate() {
                    if present {add((first+(i/labels.len()) as i64)*width,labels[i%labels.len()].clone(),sum,n);}
                }
            } else {
                for ((t,id),(sum,n)) in raw {add(t,labels[id].clone(),sum,n);}
            }
        } else {
            engine.scan_projected("transactions",a,b,&[0,3,7],|r| {raw_rows.set(raw_rows.get()+1);add(int64(&r[0]),vec![r[3].clone()],r[7].as_ref().map_or(0,|v|i32v(v) as i64),i64::from(r[7].is_some()));});
        }
    }
    Ok(json!({"read_stats":{"aggregate_rows":aggregate_rows.get(),"raw_rows":raw_rows.get()},"coverage":{"frontier_us":s.frontier*1_000_000,"sealed":s.sealed,"gaps":s.gaps,"unknown":s.unknown},"columns":["time",if location {"location"}else{"transaction_name"},"sum","count"],"rows":groups.into_iter().map(|((t,name),(sum,n))|json!([t,name,sum,n])).collect::<Vec<_>>()}))
}

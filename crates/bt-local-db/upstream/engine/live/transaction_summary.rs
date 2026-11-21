//! Same result fields as PostgreSQL transactions_run_aggregated, before API rounding.
use super::*;
#[derive(Default)]
struct Group { count:i64, failed:i64, hist:BTreeMap<i32,u64>, seconds:BTreeMap<i64,i64> }
impl Group {
    fn add(&mut self,t:i64,ok:Option<bool>,rt:Option<i32>) {
        self.count+=1;self.failed+=i64::from(ok==Some(false));
        if ok==Some(true) {
            let second=t.div_euclid(1_000_000);
            *self.seconds.entry(second).or_default()+=1;
            if let Some(rt)=rt {
                *self.hist.entry(rt).or_default()+=1;
            }
        }
    }
    fn row(&self,run:&Value,name:&str)->Value {
        let mut window=std::collections::VecDeque::new();let(mut total,mut peak)=(0i64,0i64);
        for (&t,&n) in &self.seconds {
            while window.front().is_some_and(|&(old,_)|old<t-59) {let (_,n)=window.pop_front().unwrap();total-=n;}
            window.push_back((t,n));total+=n;peak=peak.max(total);
        }
        let n:u64=self.hist.values().sum();
        let sum:i128=self.hist.iter().map(|(&v,&n)|v as i128*n as i128).sum();
        // AVG(integer) is numeric in PG, then cast to the table's float8 column.
        let mut mean=indexed::DecimalMean::default();
        mean.merge_state(&vec![Some(sum.to_string().into_bytes()),i32cell(0),i64cell(n as i64)]);
        let avg=mean.decimal().map(|s|s.parse::<f64>().unwrap());
        let percentiles=stats::percentiles(&self.hist);
        json!([run,name,self.hist.first_key_value().map(|(&v,_)|v as f64),avg,
            percentiles[0],percentiles[1],percentiles[2],percentiles[3],percentiles[4],
            self.hist.last_key_value().map(|(&v,_)|v as f64),peak as f64,self.count,self.failed])
    }
}
pub(super) fn calculate(s:&State)->Result<Value> {
    let engine=s.engine.as_ref().ok_or("409 shared engine required")?;
    let mut groups=BTreeMap::<String,Group>::new();
    engine.scan_projected("transactions",0,i64::MAX,&[0,3,4,7],|r| {
        let Some(name)=text(&r[3]) else {return;};
        groups.entry(name).or_default().add(int64(&r[0]),r[4].as_ref().map(|v|v[0]!=0),r[7].as_ref().map(|v|i32v(v)));
    });
    Ok(json!({"columns":["run_id","transaction_name","min_response_time","avg_response_time","p50_response_time","p75_response_time","p90_response_time","p95_response_time","p99_response_time","max_response_time","max_rpm","count","failed_count"],
        "rows":groups.iter().map(|(name,g)|g.row(&s.config["run_id"],name)).collect::<Vec<_>>()}))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transaction_summary_exceeds_former_64_mib_state_without_dropping_rows() {
        let root=std::env::temp_dir().join(format!("bt-large-transactions-{}",now_inc()));fs::create_dir(&root).unwrap();
        let mut s=State::empty(&root,json!({"epochs":[1],"run_id":"large","origin_us":0,"block_seconds":10})).unwrap();
        let columns=vec![("time","timestamp with time zone"),("run_id","text"),("location","text"),("transaction_name","text"),("success","boolean"),("request_size","integer"),("response_size","integer"),("response_time","integer")].into_iter().map(|(a,b)|(a.into(),b.into())).collect::<Vec<_>>();
        for batch in 0..60 {
            let rows=(0..10_000).map(|j| {let i=batch*10_000+j;vec![i64cell(0),Some(b"large".to_vec()),Some(b"loc".to_vec()),Some(b"tx".to_vec()),Some(vec![1]),i32cell(1),i32cell(2),i32cell(i)]}).collect();
            s.engine.as_mut().unwrap().auxiliary("transactions",rows,columns.clone());
        }
        let result=calculate(&s).unwrap();let row=&result["rows"][0];
        assert_eq!(row[11],600_000);assert_eq!(row[4],299_999.5);assert_eq!(row[9],599_999.0);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn success_nulls_interpolation_and_rolling_boundary() {
        let mut g=Group::default();
        g.add(0,Some(true),Some(0));g.add(59_999_999,Some(true),Some(1));
        g.add(60_000_000,Some(true),Some(1));g.add(60_000_001,Some(true),None);
        g.add(60_000_002,Some(false),Some(900));g.add(60_000_003,None,Some(999));
        let r=g.row(&json!("run"),"tx");
        assert_eq!(r[3].as_f64(),Some(0.6666666666666666));
        assert_eq!(&r.as_array().unwrap()[4..9],vec![json!(1.0);5].as_slice());
        assert_eq!(r[10],3.0);assert_eq!(r[11],6);assert_eq!(r[12],1);
        let mut failed=Group::default();failed.add(0,Some(false),Some(3));
        let r=failed.row(&json!("run"),"failed");assert!(r.as_array().unwrap()[2..10].iter().all(Value::is_null));assert_eq!(r[10],0.0);
        let mut fractional=Group::default();fractional.add(0,Some(true),Some(10));fractional.add(0,Some(true),Some(11));
        let r=fractional.row(&json!("run"),"tx");assert_eq!(r[4],10.5);assert_eq!(r[5],10.75);assert_eq!(r[8],10.99);
    }
}

// Live charts/tables need small grouped reductions, never raw transaction JSON.
pub(super) fn live(s:&State,q:&Value)->Result<Value> {
    let engine=s.engine.as_ref().unwrap();
    let coverage=json!({"frontier_us":s.frontier*1_000_000,"sealed":s.sealed,"gaps":s.gaps,"unknown":s.unknown});
    live_from(q,&mut |start,end,consume| engine.scan_projected("transactions",start,end,&LIVE_COLUMNS,consume),coverage)
}
pub(super) const LIVE_COLUMNS:[usize;4]=[0,3,4,7];
pub(super) fn bucket_origin(q:&Value)->Result<i64> {
    match q.get("bucket_origin_us") {None|Some(Value::Null)=>Ok(0),Some(v)=>v.as_i64().ok_or_else(||"400 bucket_origin_us".into())}
}
/// The 1s transaction index can serve a query only when its buckets are unions of
/// whole, aligned seconds.
pub(super) fn index_aligned(width:i64,origin:i64)->bool {
    width==0 || (width>0 && width%1_000_000==0 && origin.rem_euclid(1_000_000)==0)
}
#[derive(Default,Clone)]
pub(super) struct Live {count:i64,passed:i64,failed:i64,n:i64,sum:i64,min:Option<i32>,max:Option<i32>}
impl Live {
    fn add(&mut self,r:&Row) {
        self.count+=1;self.passed+=i64::from(r[4].as_ref().is_some_and(|v|v[0]!=0));self.failed+=i64::from(r[4].as_ref().is_some_and(|v|v[0]==0));
        if let Some(v)=&r[7] {let x=i32v(v);self.sum+=x as i64;self.n+=1;self.min=Some(self.min.map_or(x,|v|v.min(x)));self.max=Some(self.max.map_or(x,|v|v.max(x)));}
    }
    fn merge(&mut self,b:&Self) {self.count+=b.count;self.passed+=b.passed;self.failed+=b.failed;self.n+=b.n;self.sum+=b.sum;if let Some(v)=b.min {self.min=Some(self.min.map_or(v,|a|a.min(v)));}if let Some(v)=b.max {self.max=Some(self.max.map_or(v,|a|a.max(v)));}}
}
pub(super) type LiveGroups=BTreeMap<(i64,Option<String>),Live>;
#[derive(Default)]
pub(super) struct LiveIndex {groups:LiveGroups,charge:usize}
impl LiveIndex {
    pub(super) fn snapshot(&self,start:i64,end:i64)->LiveGroups {self.groups.range((start,None)..(end,None)).map(|(k,v)|(k.clone(),v.clone())).collect()}
}
pub(super) fn index_rows(s:&mut State,rows:&[Row]) {
    let Some(index)=&mut s.transaction_index else {return;};
    for r in rows {
        let key=(int64(&r[0]).div_euclid(1_000_000)*1_000_000,text(&r[3]));
        if !index.groups.contains_key(&key) {index.charge+=256+key.1.as_ref().map_or(0,String::len);}
        if index.charge>32*1024*1024 {s.transaction_index=None;return;}
        index.groups.entry(key).or_default().add(r);
    }
}

/// Shared by the locked path and the plan read after the run lock is released.
pub(super) fn live_from(q:&Value,scan:&mut dyn FnMut(i64,i64,&mut dyn FnMut(Row)),coverage:Value)->Result<Value> {
    live_with(q,scan,coverage,None)
}
pub(super) fn live_with(q:&Value,scan:&mut dyn FnMut(i64,i64,&mut dyn FnMut(Row)),coverage:Value,index:Option<LiveGroups>)->Result<Value> {
    let start=q["start_us"].as_i64().ok_or("400 start_us")?;let end=q["end_us"].as_i64().ok_or("400 end_us")?;
    let width=q["bucket_us"].as_i64().ok_or("400 bucket_us")?;if width<0 {return Err("400 bucket_us".into());}
    // Optional bucket origin: buckets start at `origin + k*width` (e.g. at a test's
    // own start for comparisons) instead of at whole multiples of the width.
    let origin=bucket_origin(q)?;
    let key_of=|t:i64| if width==0 {0} else {(t-origin).div_euclid(width)*width+origin};
    let mut groups=BTreeMap::<(i64,Option<String>),Live>::new();
    let indexed=index.is_some() && index_aligned(width,origin);
    let left=((start+999_999)/1_000_000*1_000_000).min(end);let right=(end/1_000_000*1_000_000).max(left);
    if indexed {for ((t,name),g) in index.unwrap() {if t>=left && t<right {groups.entry((key_of(t),name)).or_default().merge(&g);}}}
    let ranges=if indexed && right<=end {vec![(start,left),(right,end)]}else{vec![(start,end)]};
    for (a,b) in ranges.into_iter().filter(|(a,b)|a<b) {scan(a,b,&mut |r| {
        let key=(key_of(int64(&r[0])),text(&r[3]));
        groups.entry(key).or_default().add(&r);
    });}
    Ok(json!({"columns":["time","transaction_name","count","sum","n","min","max","passed","failed"],"rows":groups.into_iter().map(|((t,name),g)|json!([t,name,g.count,g.sum,g.n,g.min,g.max,g.passed,g.failed])).collect::<Vec<_>>(),"coverage":coverage}))
}

//! Filter and reduce transaction drill-downs before crossing the service boundary.
use super::*;
pub(super) fn query(s:&State,q:&Value)->Result<Value> {
    let engine=s.engine.as_ref().unwrap();let start=q["start_us"].as_i64().unwrap();let end=q["end_us"].as_i64().unwrap();
    let transaction=q["transaction"].as_str().ok_or("400 transaction")?;
    let mode=q["mode"].as_str().ok_or("400 analysis mode")?;
    if !["scatter","tps","stats","response-times-per-sampler"].contains(&mode) {return Err("400 analysis mode".into());}
    let width=q["bucket_us"].as_i64().filter(|w|*w>0).ok_or("400 analysis bucket")?;
    let matches=|name:&Option<Vec<u8>>,location:&Option<Vec<u8>>| {
        if name.as_deref()!=Some(transaction.as_bytes()) {return false;}
        if let Some(locations)=q["locations"].as_array().filter(|a|!a.is_empty()) {
            let loc=text(location).filter(|v|!v.is_empty()).unwrap_or_else(||"Unknown".into());
            if !locations.contains(&json!(loc)){return false;}
        }
        true
    };
    let mut points=vec![];let mut buckets=BTreeMap::<i64,(i64,i64)>::new();let mut hist=BTreeMap::<i32,u64>::new();
    let (mut count,mut failed,mut sum,mut n)=(0i64,0i64,0i64,0i64);
    if mode!="response-times-per-sampler" {
        engine.scan_projected("transactions",start,end,&[0,2,3,4,7],|r| {
            if !matches(&r[3],&r[2]) {return;}
            let t=int64(&r[0]);let ok=r[4].as_ref().map(|v|v[0]!=0);let rt=r[7].as_ref().map(|v|i32v(v));
            match mode {
                "scatter"=>{points.push((t,ok==Some(true),rt));},
                "tps"=>{let key=t.div_euclid(width)*width;if !buckets.contains_key(&key){}
                    let v=buckets.entry(key).or_default();v.0+=1;v.1+=i64::from(ok==Some(false));},
                _=>{count+=1;failed+=i64::from(ok==Some(false));if let Some(rt)=rt {sum+=rt as i64;n+=1;
                    if !hist.contains_key(&rt){}*hist.entry(rt).or_default()+=1;}},
            }
        });
    }
    let mut sampler=BTreeMap::<(i64,String),(i64,i64)>::new();let (mut size_sum,mut size_n)=(0i64,0i64);
    if mode=="stats" || mode=="response-times-per-sampler" {
        // Whole finalized seconds come from the 1s aggregates; only partial edge
        // seconds and seconds past the frontier scan raw requests.
        let left=(start+999_999).div_euclid(1_000_000)*1_000_000;
        let right=(end.div_euclid(1_000_000)*1_000_000).min(s.frontier*1_000_000);
        // Existing aggregate_state has response sizes for all outcomes, while
        // the application contract requires successful requests only. Old
        // immutable bundles need a projected raw scan for that statistic.
        let use_agg=s.chart_aggregates && q["force_raw"]!=true && left<right
            && mode=="response-times-per-sampler" && width%1_000_000==0;
        if use_agg {
            engine.scan_range("request_locations_1s",left,right,|r| {
                if !matches(&r[2],&r[3]) {return;}
                let name=text(&r[1]).unwrap_or_default();let key=(int64(&r[0]).div_euclid(width)*width,name);
                if !sampler.contains_key(&key){}
                let v=sampler.entry(key).or_default();v.0+=int64(&r[4]);v.1+=int64(&r[5]);
            });
        }
        let labels:Vec<_>=engine.series.rows.iter().map(|r|(matches(&r[1],&r[4]) && (mode!="stats" || r[2].as_deref()==Some(&[1])),text(&r[0]).unwrap_or_default())).collect();
        let metric=if mode=="stats" {3} else {6};
        let ranges=if use_agg {vec![(start,left.min(end)),(right.max(start),end)]} else {vec![(start,end)]};
        for (a,b) in ranges.into_iter().filter(|(a,b)|a<b) {
            engine.scan_numeric("requests_raw",a,b,&[0,1,metric],|r| {
                let (selected,name)=&labels[r[1].unwrap() as usize];if !selected {return;}
                if mode=="stats" {if let Some(v)=r[2] {size_sum+=v;size_n+=1;}}
                else {let key=(r[0].unwrap().div_euclid(width)*width,name.clone());
                    if !sampler.contains_key(&key){}
                    let v=sampler.entry(key).or_default();if let Some(x)=r[2] {v.0+=x;v.1+=1;}}
            });
        }
    }
    let answer=match mode {
        "scatter"=>{points.sort_by_key(|p|p.0);json!({"ok":points.iter().filter(|p|p.1).map(|p|json!([p.0/1000+946684800000,p.2])).collect::<Vec<_>>(),
            "error":points.iter().filter(|p|!p.1).map(|p|json!([p.0/1000+946684800000,p.2])).collect::<Vec<_>>()})},
        "tps"=>json!({"rows":buckets.into_iter().map(|(t,(n,e))|json!([t,n,e])).collect::<Vec<_>>()}),
        "response-times-per-sampler"=>json!({"rows":sampler.into_iter().map(|((t,name),(sum,n))|json!([t,name,sum,n])).collect::<Vec<_>>()}),
        _=>json!({"count":count,"failed":failed,"sum":sum,"n":n,"histogram":hist,"size_sum":size_sum,"size_n":size_n}),
    };Ok(answer)
}

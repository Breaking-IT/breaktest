//! Browser sampler response, retaining the SQL route's mean weighting and rounding.
use super::*;
struct Timed {
    index:Arc<BTreeMap<i64,usize>>,
    columns:BTreeMap<String,Vec<(usize,Value)>>,
}
impl Timed {
    fn new(index:&Arc<BTreeMap<i64,usize>>)->Self {Self {index:index.clone(),columns:BTreeMap::new()}}
}
fn quoted(s:&str)->String {
    let mut out=String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {out.push(b as char);}else{out.push_str(&format!("%{b:02X}"));}
    }out
}
fn round2(v:f64)->f64 {format!("{v:.2}").parse().unwrap()}
fn put(map:&mut Timed,t:i64,key:&str,value:Value) {
    crate::engine::memory::row();
    let Some(&i)=map.index.get(&t) else {return;};
    let values=map.columns.entry(key.into()).or_default();
    if values.last().is_none_or(|(last,_)|*last<i) {values.push((i,value));return;}
    match values.binary_search_by_key(&i,|(index,_)|*index) {Ok(j)=>values[j].1=value,Err(j)=>values.insert(j,(i,value))}

}
fn get(map:&Timed,t:i64,key:&str)->f64 {
    map.index.get(&t).and_then(|&i|map.columns.get(key).and_then(|v|v.binary_search_by_key(&i,|(index,_)|*index).ok().map(|j|&v[j].1))).and_then(Value::as_f64).unwrap_or(0.0)
}
fn shape(map:Timed,domain:&[(i64,String)],key:&str)->Value {
    let mut rows:Vec<_>=(0..domain.len()).map(|_|serde_json::Map::new()).collect();
    for (name,values) in map.columns {
        for (i,value) in values {rows[i].insert(name.clone(),value);}
    }
    Value::Array(rows.into_iter().zip(domain).map(|(values,(_,label))| {
        let mut row=serde_json::Map::new();row.insert("time".into(),json!(label));row.insert(key.into(),Value::Object(values));Value::Object(row)
    }).collect())
}
fn compact(map:Timed,domain:&[(i64,String)],key:&str,names:&mut Vec<String>,ids:&mut BTreeMap<String,usize>)->Value {
    let mut series=vec![];
    for (name,values) in map.columns {
        let id=*ids.entry(name.clone()).or_insert_with(|| {let id=names.len();names.push(name);id});
        let full=values.len()==domain.len();let sparse=!full && values.len()*4<domain.len().div_ceil(8)*2;
        let mut bits=if full || sparse {vec![]}else{vec![0u8;domain.len().div_ceil(8)]};
        let mut indices=vec![];let mut present=Vec::with_capacity(values.len());
        for (i,value) in values {if sparse {indices.push(i);}else if !full {bits[i/8]|=1<<(i%8);}present.push(value);}
        let mask=if full {Value::Null}else if sparse {json!(indices)}else{json!(hex::encode(bits))};
        series.push(Value::Array(vec![json!(id),mask,Value::Array(present)]));
    }
    let mut result=serde_json::Map::new();result.insert("key".into(),json!(key));
    result.insert("time_ids".into(),json!((0..domain.len()).collect::<Vec<_>>()));result.insert("series".into(),Value::Array(series));Value::Object(result)
}
pub(super) fn query(s:&State,q:&Value)->Result<Value> {
    let start=q["start_us"].as_i64().unwrap();let end=q["end_us"].as_i64().unwrap();
    let width=q["bucket_us"].as_i64().filter(|w|*w>=1_000_000 && *w%1_000_000==0).ok_or("400 sampler bucket")?;
    let domain:Vec<(i64,String)>=serde_json::from_value(q["domain"].clone()).map_err(|_|"400 sampler domain")?;
    let index=Arc::new(domain.iter().enumerate().map(|(i,(t,_))|(*t,i)).collect::<BTreeMap<_,_>>());
    if index.len()!=domain.len(){return Err("400 duplicate sampler domain".into());}
    let step=width as f64/1_000_000.0;
    let (mut rates,mut errors,mut req_rates,mut req_errors,mut response,mut req_response)=(Timed::new(&index),Timed::new(&index),Timed::new(&index),Timed::new(&index),Timed::new(&index),Timed::new(&index));
    let mut weighted=BTreeMap::<(i64,String),(f64,i64)>::new();
    let engine=s.engine.as_ref().unwrap();
    let labels:BTreeMap<_,_>=engine.labels.iter().map(|(&id,row)| {
        let name=text(&row[0]).unwrap_or_default();let tx=text(&row[1]).unwrap_or_default();
        (id,(name.clone(),format!("{}::{}",quoted(&tx),quoted(&name))))
    }).collect();
    let span=(40_000_000/width).max(1)*width;let mut left=start;
    while left<end {
        let right=(((left/span)+1)*span).min(end);
        // Merge additive corrections within each second before mean-of-means.
        let mut seconds=BTreeMap::<(i64,u32),(i64,i64,i64,i64)>::new();

        engine.scan_projected("aggregate_state",left,right,&[0,1,2,3,5,6],|r| {
            let key=(int64(&r[0]),i32v(r[1].as_ref().unwrap()) as u32);
            let v=seconds.entry(key).or_default();v.0+=int64(&r[2]);v.1+=int64(&r[3]);v.2+=int64(&r[5]);v.3+=int64(&r[6]);
        });
        for (&sec,groups) in s.open_groups.range(left.div_euclid(1_000_000)..(right+999999).div_euclid(1_000_000)) {
            if sec*1_000_000<left || sec*1_000_000>=right {continue;}
            for (&id,state) in groups.iter() {
                let v=seconds.entry((sec*1_000_000,id)).or_default();v.0+=state.count;v.1+=state.errors;v.2+=state.sum[0];v.3+=state.n[0];
            }
        }
        let mut reduced=BTreeMap::<(i64,u32),(i64,i64,indexed::DecimalMean)>::new();
        for ((t,id),(count,errors,sum,n)) in seconds {
            let v=reduced.entry((t.div_euclid(width)*width,id)).or_default();v.0+=count;v.1+=errors;v.2.add(sum,n);
        }
        let mut rows:Vec<_>=reduced.into_iter().collect();
        rows.sort_by(|a,b| {
            let x=&engine.labels[&a.0.1];let y=&engine.labels[&b.0.1];
            a.0.0.cmp(&b.0.0).then_with(||x[1].is_none().cmp(&y[1].is_none())).then_with(||x[1].cmp(&y[1]))
                .then_with(||x[0].is_none().cmp(&y[0].is_none())).then_with(||x[0].cmp(&y[0]))
        });
        for ((t,id),(n,failed,mean)) in rows {
            let (name,key)=&labels[&id];if name.is_empty(){continue;}
            let avg=mean.decimal().map(|v|v.parse::<f64>().unwrap()).unwrap_or(0.0);
            let w=weighted.entry((t,name.clone())).or_default();w.0+=avg*n as f64;w.1+=n;
            put(&mut req_response,t,&key,json!(if n==0 {0}else{(avg*n as f64/n as f64).round_ties_even() as i64}));
            let rate=(n-failed) as f64/step;
            if rate>0.0 {let total=get(&rates,t,name)+rate;put(&mut rates,t,name,json!(round2(total)));put(&mut req_rates,t,&key,json!(round2(rate)));}
            if failed>0 {let total=get(&errors,t,name) as i64+failed;put(&mut errors,t,name,json!(total));put(&mut req_errors,t,&key,json!(failed));}
        }
        for ((t,name),(sum,n)) in std::mem::take(&mut weighted) {put(&mut response,t,&name,json!(if n==0 {0}else{(sum/n as f64).round_ties_even() as i64}));}
        left=right;
    }
    let mut types=Timed::new(&index);
    s.engine.as_ref().unwrap().scan_projected("requests_error",start,end,&[0,6,11],|r| {
        let code=text(&r[6]).unwrap_or_default();let msg=text(&r[11]).unwrap_or_default();
        let key=format!("{} - {}",code.trim(),msg.trim());let key=key.trim_matches([' ','-']);let key=if key.is_empty(){"Unknown error"}else{key};
        let t=int64(&r[0]).div_euclid(width)*width;let n=get(&types,t,key) as i64+1;put(&mut types,t,key,json!(n));
    });
    let mut result=serde_json::Map::new();let mut names=vec![];let mut ids=BTreeMap::new();
    for (name,map,key) in [("response_times_by_sampler",response,"samplers"),("response_times_by_request",req_response,"requests"),
        ("successful_requests_by_sampler",rates,"samplers"),("successful_requests_by_request",req_rates,"requests"),
        ("error_count_by_sampler",errors,"samplers"),("error_count_by_request",req_errors,"requests"),("error_count_by_type",types,"errorTypes")] {
        result.insert(name.into(),if q["compact"]==true {compact(map,&domain,key,&mut names,&mut ids)}else{shape(map,&domain,key)});
    }
    if q["compact"]==true {
        let mut envelope=serde_json::Map::new();envelope.insert("encoding".into(),json!("sampler-columns-v1"));
        envelope.insert("times".into(),json!(domain.iter().map(|(_,label)|label).collect::<Vec<_>>()));envelope.insert("names".into(),json!(names));
        envelope.insert("sections".into(),Value::Object(result));envelope.insert("metadata".into(),json!({"raw_data_available":Value::Null}));
        Ok(Value::Object(envelope))
    } else {result.insert("raw_data_available".into(),Value::Null);Ok(Value::Object(result))}
}
#[cfg(test)] mod tests {
    use super::*;
    #[test] fn compact_presence_keeps_zero_null_and_sorted_sparse_updates() {
        let domain=vec![(0,"a".into()),(1,"b".into()),(2,"c".into())];
        let index=Arc::new(BTreeMap::from([(0,0),(1,1),(2,2)]));let mut map=Timed::new(&index);
        put(&mut map,2,"__proto__",json!(17));put(&mut map,0,"__proto__",Value::Null);put(&mut map,2,"__proto__",json!(0));
        let mut names=vec![];let mut ids=BTreeMap::new();let r=compact(map,&domain,"samplers",&mut names,&mut ids);
        assert_eq!(r["series"],json!([[0,"05",[null,0]]]));assert_eq!(names,vec!["__proto__"]);
    }
    #[test] fn python_quote_and_rounding() {
        assert_eq!(quoted("a/b: café"),"a%2Fb%3A%20caf%C3%A9");
        assert_eq!(round2(2.675),2.67);assert_eq!(round2(2.685),2.69);
        assert_eq!(412.5f64.round_ties_even(),412.0);
    }
}

//! Small error-chart reductions; response bodies and identifiers are never decoded.
use super::*;
pub(super) fn query(s:&State,q:&Value)->Result<Value> {
    let coverage=json!({"frontier_us":s.frontier*1_000_000,"sealed":s.sealed,"gaps":s.gaps,"unknown":s.unknown});
    from_scan(q,&mut |a,b,c|s.engine.as_ref().unwrap().scan_projected("requests_error",a,b,columns(q),c),coverage)
}
pub(super) fn columns(q:&Value)->&'static [usize] {
    match q["group_by"].as_str() {Some("node")=>&[0,2,3],Some("type")=>&[0,6,11],_=>&COLUMNS}
}
pub(super) const COLUMNS:[usize;6]=[0,2,3,5,6,11];
/// Error counts per (second, location, node, response code, response message):
/// both live error charts read this instead of every raw error row. Prepared
/// outside the run lock and written beside the raw rows, so it is immediate.
pub(super) const STREAM:&str="error_counts_1s";
/// Run config flag: every requests_error batch of this run also wrote STREAM.
pub(super) const FLAG:&str="error_aggregates_v1";
pub(super) fn stream_columns()->Vec<(String,String)> {
    [("time","bigint"),("location","text"),("node_name","text"),("response_code","text"),("response_message","text"),("count","bigint")]
        .into_iter().map(|(a,b)|(a.into(),b.into())).collect()
}
pub(super) fn stream_rows(rows:&[Row])->Vec<Row> {
    let mut groups=BTreeMap::<(i64,[Option<Vec<u8>>;4]),i64>::new();
    for r in rows {
        *groups.entry((int64(&r[0]).div_euclid(1_000_000)*1_000_000,[2,3,6,11].map(|i|r[i].clone()))).or_default()+=1;
    }
    groups.into_iter().map(|((t,labels),n)|{let mut row=vec![i64cell(t)];row.extend(labels);row.push(i64cell(n));row}).collect()
}
/// Whole seconds a node/type chart can read from STREAM; edges stay raw.
pub(super) fn span(config:&Value,q:&Value,start:i64,end:i64)->Option<(i64,i64)> {
    if config[FLAG]!=true || q["force_raw"]==true || !matches!(q["group_by"].as_str(),Some("node"|"type")) {return None;}
    q["bucket_us"].as_i64().filter(|w|*w>0 && w%1_000_000==0)?;
    let left=(start+999_999).div_euclid(1_000_000)*1_000_000;let right=end.div_euclid(1_000_000)*1_000_000;
    (left<right).then_some((left,right))
}
pub(super) fn from_scan(q:&Value,scan:&mut dyn FnMut(i64,i64,&mut dyn FnMut(Row)),coverage:Value)->Result<Value> {
    from_scan_with(q,scan,None,coverage)
}
pub(super) fn from_scan_with(q:&Value,scan:&mut dyn FnMut(i64,i64,&mut dyn FnMut(Row)),aggregated:Option<&mut dyn FnMut(&mut dyn FnMut(Row))>,coverage:Value)->Result<Value> {
    let start=q["start_us"].as_i64().unwrap();let end=q["end_us"].as_i64().unwrap();
    let width=q["bucket_us"].as_i64().filter(|x|*x>0).ok_or("400 error bucket")?;
    let mut groups=BTreeMap::<(i64,Vec<Option<String>>),i64>::new();
    scan(start,end,&mut |r| {
        let key=(int64(&r[0]).div_euclid(width)*width,columns(q)[1..].iter().map(|&i|text(&r[i])).collect::<Vec<_>>());
        *groups.entry(key).or_default()+=1;
    });
    if let Some(aggregated)=aggregated {
        let labels:&[usize]=if q["group_by"]=="node" {&[1,2]} else {&[3,4]};
        aggregated(&mut |r| {
            let key=(int64(&r[0]).div_euclid(width)*width,labels.iter().map(|&i|text(&r[i])).collect::<Vec<_>>());
            *groups.entry(key).or_default()+=r[5].as_ref().map_or(0,|v|i64v(v));
        });
    }
    let names=match q["group_by"].as_str() {
        Some("node")=>json!(["time","location","node_name","count"]),
        Some("type")=>json!(["time","response_code","response_message","count"]),
        _=>json!(["time","location","node_name","sampler_name","response_code","response_message","count"]),
    };
    Ok(json!({"columns":names,
        "rows":groups.into_iter().map(|((t,labels),n)| {let mut row=vec![json!(t)];row.extend(labels.into_iter().map(|x|json!(x)));row.push(json!(n));row}).collect::<Vec<_>>(),
        "coverage":coverage}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn node_reduction_ignores_high_cardinality_error_details() {
        let q=json!({"start_us":0,"end_us":2_000_000,"bucket_us":100_000,"group_by":"node"});
        assert_eq!(columns(&q),&[0,2,3]);
        let result=from_scan(&q,&mut |_,_,consume| {
            for i in 0..250_000 {
                let mut row=vec![None;12];
                row[0]=Some((i as i64%2*100_000).to_be_bytes().to_vec());
                row[2]=Some(b"Cape Town".to_vec());row[3]=Some(b"generator".to_vec());
                row[5]=Some(format!("sampler-{i}").into_bytes());
                row[11]=Some(format!("unique response {i}").into_bytes());
                consume(row);
            }
        },json!({})).unwrap();
        assert_eq!(result["rows"].as_array().unwrap().len(),2);
        assert_eq!(result["rows"][0][3],125_000);
        assert_eq!(result["rows"][1][3],125_000);
    }
}

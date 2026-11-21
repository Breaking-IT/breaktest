//! Sealed-run indexed request-chart kernel. Not a live service or public file parser.
use super::*;
use std::io::{Seek, SeekFrom};
use std::collections::BTreeSet;
use num_bigint::BigInt;
use num_traits::{Signed, ToPrimitive};
#[derive(Default)] pub(super) struct DecimalMean { sum: i128, scale: u32, n: u64, wide: Option<BigInt> }
impl DecimalMean {
    pub(super) fn add(&mut self, sum:i64, n:i64) {
        if n==0 {return;}
        let digit=|mut x:i128| {let mut w=0;while x>=10000{x/=10000;w+=1;}(w,x)};
        let a=(sum as i128).abs();let (w1,d1)=digit(a);let (w2,d2)=digit(n as i128);
        let scale=(16-(w1-w2-if d1<=d2 {1}else{0})*4).max(0) as u32;
        let factor=10i128.checked_pow(scale).unwrap();
        let mut value=(a.checked_mul(factor).unwrap()+n as i128/2)/n as i128;
        if sum<0 {value=-value;}
        let target=self.scale.max(scale);let left=10i128.checked_pow(target-self.scale).unwrap();let right=10i128.checked_pow(target-scale).unwrap();
        if let Some(w)=&mut self.wide {*w= &*w*BigInt::from(left)+BigInt::from(value)*BigInt::from(right);}
        else if let Some(next)=self.sum.checked_mul(left).and_then(|x|value.checked_mul(right).and_then(|v|x.checked_add(v))) {self.sum=next;}
        else {self.wide=Some(BigInt::from(self.sum)*BigInt::from(left)+BigInt::from(value)*BigInt::from(right));}
        self.scale=target;self.n+=1;
    }
    pub(super) fn add_decimal(&mut self,v:&Value)->std::result::Result<(),String> {
        if v.is_null() {return Ok(());}
        let text=v.as_str().ok_or("503 retained decimal string")?;
        let (whole,fraction)=text.split_once('.').unwrap_or((text,""));
        if fraction.len()>38 || text.len()>80 || !fraction.bytes().all(|b|b.is_ascii_digit()) {return Err("503 retained decimal precision".into());}
        let number:BigInt=format!("{whole}{fraction}").parse().map_err(|_|"503 retained decimal")?;
        let row=vec![Some(number.to_string().into_bytes()),i32cell(fraction.len() as i32),i64cell(1)];
        self.merge_state(&row);Ok(())
    }
    pub(super) fn decimal(&self)->Option<String> {
        if self.n==0{return None;}
        if self.wide.is_none() {
            let abs=self.sum.abs();let weight=if abs==0 {0}else{(abs.to_string().len() as i32-1-self.scale as i32).div_euclid(4)};
            let exponent=self.scale as i32+weight*4;
            let first=if exponent>=0 {abs/10i128.checked_pow(exponent as u32).unwrap()}else{abs*10i128.checked_pow((-exponent) as u32).unwrap()};
            let dw=(self.n.to_string().len() as i32-1)/4;let df=self.n as i128/10i128.pow((dw*4) as u32);
            let qw=weight-dw-if first<=df {1}else{0};let scale=self.scale.max((16-qw*4).clamp(0,1000) as u32);
            if let Some((value,factor))=10i128.checked_pow(scale-self.scale).and_then(|f|abs.checked_mul(f)).and_then(|v|v.checked_add(self.n as i128/2)).zip(10i128.checked_pow(scale)) {
                let avg=value/self.n as i128;
                return Some(format!("{}{}.{:0width$}",if self.sum<0{"-"}else{""},avg/factor,avg%factor,width=scale as usize));
            }
        }
        // Match numeric division's significant-digit scale selection, including
        // a larger final scale than the individual group means used as inputs.
        let sum=self.wide.clone().unwrap_or_else(||BigInt::from(self.sum));let abs=sum.abs();
        let digits=abs.to_string().len() as i32;let weight=if abs==BigInt::from(0) {0}else{(digits-1-self.scale as i32).div_euclid(4)};
        let exponent=self.scale as i32+weight*4;
        let first=if exponent>=0 {&abs/BigInt::from(10u8).pow(exponent as u32)}else{&abs*BigInt::from(10u8).pow((-exponent) as u32)};
        let divisor=BigInt::from(self.n);let dw=(self.n.to_string().len() as i32-1)/4;
        let df=&divisor/BigInt::from(10u8).pow((dw*4) as u32);
        let qw=weight-dw-if first<=df {1}else{0};
        let scale=self.scale.max((16-qw*4).clamp(0,1000) as u32);
        let scaled=abs*BigInt::from(10u8).pow(scale-self.scale);
        let avg=(scaled+BigInt::from(self.n/2))/divisor;let factor=BigInt::from(10u8).pow(scale);
        Some(format!("{}{}.{:0>width$}",if sum.is_negative(){"-"}else{""},&avg/&factor,(&avg%&factor).to_string(),width=scale as usize))
    }
    pub(super) fn state(&self)->Row {
        vec![Some(self.wide.as_ref().map_or_else(||self.sum.to_string(),ToString::to_string).into_bytes()),i32cell(self.scale as i32),i64cell(self.n as i64)]
    }
    pub(super) fn merge_state(&mut self,r:&[Option<Vec<u8>>]) {
        let sum:BigInt=String::from_utf8(r[0].clone().unwrap()).unwrap().parse().unwrap();
        let scale=i32v(r[1].as_ref().unwrap()) as u32;let n=int64(&r[2]);assert!(scale<=38 && n>=0);
        if n==0 {return;}
        let target=self.scale.max(scale);let old=self.wide.take().unwrap_or_else(||BigInt::from(self.sum));
        self.wide=Some(old*BigInt::from(10u8).pow(target-self.scale)+sum*BigInt::from(10u8).pow(target-scale));
        self.scale=target;self.n=self.n.checked_add(n as u64).unwrap();
    }
    fn rounded(&self)->Option<i64> {
        let value=self.decimal()?;let negative=value.starts_with('-');let unsigned=value.trim_start_matches('-');
        let (whole,fraction)=unsigned.split_once('.').unwrap();let mut n:BigInt=whole.parse().unwrap();
        if fraction.as_bytes().first().is_some_and(|&c|c>=b'5') {n+=1;}
        if negative {n=-n;}Some(n.to_i64().unwrap())
    }

}
#[derive(Default)] struct Bucket {s:Stats,means:[DecimalMean;3]}
fn accumulate(buckets:&mut BTreeMap<(i64,Option<String>),Bucket>, key:(i64,i32),s:Stats,groups:&[Row],gran:i64,per_sampler:bool,per_group:bool,legacy:bool) {
    let (t,id)=key;
    let key=((t-172_800_000_000).div_euclid(gran*1_000_000)*gran*1_000_000+172_800_000_000,if per_group {Some(id.to_string())}else if per_sampler{text(&groups[id as usize][0])}else{None});
    let b=buckets.entry(key).or_default();
    if legacy {for i in 0..3 {b.means[i].add(s.sum[i],s.n[i]);}}
    b.s.merge(&s);
}
pub(super) struct Reader {
    pub(super) root: PathBuf,
    pub(super) manifest: Value,
    pub(super) groups: Vec<Row>,
}
fn local(root: &Path, name: &str) -> PathBuf {
    assert!(!name.is_empty() && Path::new(name).components().count() == 1);
    assert_eq!(Path::new(name).file_name().unwrap(), name);
    let p = root.join(name);
    assert!(!fs::symlink_metadata(&p).unwrap().file_type().is_symlink());
    p
}
impl Reader {
    pub(super) fn open(root: &Path) -> Self {
        let mut manifest: Value = serde_json::from_slice(&fs::read(local(root,"manifest.json")).unwrap()).unwrap();
        assert!(manifest["version"] == 3 || manifest["version"] == "jmeter-probe-1");
        assert!(manifest["index_version"]==1 || manifest["index_version"]==2 || manifest["index_version"]==3 || manifest["index_version"]==4,"indexed bundle required; no raw index rebuild");
        let mut live_groups=None;
        if manifest["index_version"]==4 { let (m,g)=storage::live::reader_manifest(root,manifest);manifest=m;live_groups=Some(g); }
        if manifest["index_version"]==2 || manifest["index_version"]==3 {
            let meta=if manifest["index_version"]==3 {&manifest["block_index"]["streams"]["aggregate_state"]}else{&manifest["block_index"]};
            let bytes=fs::read(local(root,meta["file"].as_str().unwrap())).unwrap();
            assert_eq!(bytes.len() as u64,meta["bytes"].as_u64().unwrap());
            assert_eq!(hex::encode(Sha256::digest(&bytes)),meta["sha256"].as_str().unwrap());
            let mut raw=vec![];
            zstd::stream::read::Decoder::new(bytes.as_slice()).unwrap().take((CAP+1) as u64).read_to_end(&mut raw).unwrap();
            assert!(raw.len()<=CAP);assert_eq!(raw.len() as u64,meta["decoded_bytes"].as_u64().unwrap());
            manifest["blocks"]=serde_json::from_slice(&raw).unwrap();
        }
        // Earlier probe manifests omit these fields; both recognized versions define PG microseconds.
        if !manifest["timestamp_epoch"].is_null() {assert_eq!(manifest["timestamp_epoch"],"2000-01-01T00:00:00Z");}
        if !manifest["timestamp_unit"].is_null() {assert_eq!(manifest["timestamp_unit"],"microseconds");}
        if manifest["version"] == 3 { assert_eq!(manifest["mode"], "breaktest-db"); }
        let files: BTreeMap<_,_> = manifest["files"].as_array().unwrap().iter().map(|f| {
            let name=f["file"].as_str().unwrap();
            let size=fs::metadata(local(root,name)).unwrap().len();
            assert_eq!(size,f["bytes"].as_u64().unwrap());
            (name,size)
        }).collect();
        for b in manifest["blocks"].as_array().unwrap() {
            let end=b["offset"].as_u64().unwrap().checked_add(b["length"].as_u64().unwrap()).unwrap();
            assert!(end<=files[b["file"].as_str().unwrap()]);
        }
        let groups = live_groups.unwrap_or_else(||dict_read(&local(root,"groups.zstd")));
        Self {root:root.into(),manifest,groups}
    }
    pub(super) fn query(&self, q: &Value) -> Value {
        let start=q["start_us"].as_i64().unwrap();let end=q["end_us"].as_i64().unwrap();
        let gran=q["granularity_seconds"].as_i64().unwrap();
        assert!(start<end && (1..=86400).contains(&gran));
        // Aligned aggregate-window semantics, exactly as RealtimeTest filters bucket.
        assert!(start.rem_euclid(1_000_000)==0 && end.rem_euclid(1_000_000)==0);
        let per_sampler=q["by_sampler"].as_bool().unwrap_or(false);
        let per_group=q["by_group"].as_bool().unwrap_or(false);let legacy=q["legacy"].as_bool().unwrap_or(true);
        let selected:BTreeSet<i32>=self.groups.iter().enumerate().filter(|(_,g)| {
            ["sampler","transaction"].iter().enumerate().all(|(i,key)| !q.as_object().unwrap().contains_key(*key) || text(&g[i]).map_or(Value::Null,Value::String)==q[*key])
        }).map(|(i,_)|i as i32).collect();
        // Coalesce partial aggregate fragments before computing legacy means. A byte-cap
        // flush can split the same group/second across multiple compressed blocks.
        let mut states=BTreeMap::<(i64,i32),Stats>::new();
        let mut considered=0;let mut read=0;let mut bytes=0;let mut rows=0;
        let mut buckets=BTreeMap::<(i64,Option<String>),Bucket>::new();
        let mut direct=Vec::new();
        let direct_sql=q["sql_rows"].as_bool()==Some(true) && per_group && gran==1;
        let emit=|k:(i64,i32),s:Stats,buckets:&mut BTreeMap<(i64,Option<String>),Bucket>,direct:&mut Vec<Value>| {
            if direct_sql {let g=&self.groups[k.1 as usize];direct.push(json!([k.0,text(&g[1]),text(&g[0]),crate::numeric::mean(s.sum[0],s.n[0]).map(|b|String::from_utf8(b).unwrap()),s.errors,s.count-s.errors,s.count]));}
            else {accumulate(buckets,k,s,&self.groups,gran,per_sampler,per_group,legacy);}
        };
        let mut blocks:Vec<_>=self.manifest["blocks"].as_array().unwrap().iter().filter(|b| b["stream"]=="aggregate_state").collect();
        blocks.sort_by_key(|b|b["min_time"].as_i64().unwrap());
        let mut peak_states=0;
        for b in blocks {
            let min_time=b["min_time"].as_i64().unwrap();
            while states.first_key_value().is_some_and(|(k,_)|k.0<min_time) {
                let (k,s)=states.pop_first().unwrap();emit(k,s,&mut buckets,&mut direct);
            }
            considered+=1;
            if b["max_time"].as_i64().unwrap()<start || b["min_time"].as_i64().unwrap()>=end || !b["ids"].as_array().unwrap().iter().any(|id|selected.contains(&(id.as_i64().unwrap() as i32))) {continue;}
            let mut f=File::open(local(&self.root,b["file"].as_str().unwrap())).unwrap();
            f.seek(SeekFrom::Start(b["offset"].as_u64().unwrap())).unwrap();
            read+=1;
            // Charts don't need min/max or histogram columns. All five sums/counts
            // remain in diagnostic output for the independent raw SQL oracle.
            let projected=match q["projection"].as_str() {Some("requests")=>vec![0,1,2,3,5,6,9,10],Some("sampler")=>vec![0,1,2,3,5,6],_ => (0..15).collect()};
            let (cols,physical_bytes)=codec::numeric_block(&mut f,&projected);bytes+=physical_bytes;
            for i in 0..cols[0].len() {
                rows+=1;let t=cols[0][i].unwrap();let id=cols[1][i].unwrap() as i32;
                if t>=start && t<end && selected.contains(&id) {
                    let mut st=Stats{count:cols[2][i].unwrap(),errors:cols[3][i].unwrap(),successful:cols[4].get(i).copied().flatten().unwrap_or(0),..Default::default()};
                    for j in 0..5 {st.sum[j]=cols[5+2*j].get(i).copied().flatten().unwrap_or(0);st.n[j]=cols[6+2*j].get(i).copied().flatten().unwrap_or(0);}
                    states.entry((t,id)).or_default().merge(&st);
                }
            }
            peak_states=peak_states.max(states.len());
        }
        for (k,s) in states {emit(k,s,&mut buckets,&mut direct);}
        let result:Vec<_>=if direct_sql {direct}else{buckets.into_iter().map(|((t,sampler),b)| {
            if q["sql_rows"].as_bool()==Some(true) {
                if per_group {let group=&self.groups[sampler.as_ref().unwrap().parse::<usize>().unwrap()];return json!([t,text(&group[1]),text(&group[0]),b.means[0].decimal(),b.s.errors,(b.s.count-b.s.errors) as f64/gran as f64,b.s.count]);}
                return json!([t,b.s.count as f64/gran as f64,b.means[0].decimal(),b.means[2].decimal()]);
            }
            let legacy:Vec<_>=(0..3).map(|i|b.means[i].rounded()).collect();
            let weighted:Vec<_>=(0..3).map(|i|if b.s.n[i]>0 {Some(b.s.sum[i] as f64/b.s.n[i] as f64)}else{None}).collect();
            let transaction=if per_group {text(&self.groups[sampler.as_ref().unwrap().parse::<usize>().unwrap()][1])}else{None};
            let sampler=if per_group {text(&self.groups[sampler.as_ref().unwrap().parse::<usize>().unwrap()][0])}else{sampler};
            json!({"time_us":t,"sampler":sampler,"transaction":transaction,"legacy_decimal_means":b.means.iter().map(|x|x.decimal()).collect::<Vec<_>>(),"count":b.s.count,"errors":b.s.errors,"rps":b.s.count as f64/gran as f64,"successful_rps":(b.s.count-b.s.errors) as f64/gran as f64,"sums":b.s.sum,"non_null_counts":b.s.n,"legacy_rounded_means":legacy,"weighted_means":weighted})
        }).collect()};
        let mut output=json!({"io":{"aggregate_blocks_considered":considered,"aggregate_blocks_read":read,"compressed_bytes_read":bytes,"aggregate_rows_decoded":rows,"raw_blocks_read":0,"peak_pending_group_seconds":peak_states}});
        output["rows"]=Value::Array(result);output
    }
}
pub fn main(a:&[String]) {
    assert_eq!(a.len(),3,"indexed-query DIRECTORY REQUESTS_JSON");
    let before=Instant::now();let r=Reader::open(Path::new(&a[1]));let open=before.elapsed().as_secs_f64();
    let requests:Value=serde_json::from_slice(&fs::read(&a[2]).unwrap()).unwrap();let mut results=vec![];
    for q in requests.as_array().unwrap() {
        let mut times=vec![];let mut answer=Value::Null;
        for _ in 0..7 {drop(std::mem::take(&mut answer));let start=Instant::now();answer=r.query(q);times.push(start.elapsed().as_secs_f64());}
        results.push(json!({"request":q,"answer":answer,"wall_seconds":times}));
    }
    println!("{}",json!({"open_seconds":open,"usage":usage(),"queries":results,"scope":"sealed indexed aggregate kernel; warm OS cache possible; no HTTP/WebSocket or live finality"}));
}
#[cfg(test)] mod tests {
    use super::*;
    #[test] fn integer_rounding_uses_final_division_scale() {
        let mut d=DecimalMean{sum:149999999999999999500,scale:16,n:10000,wide:None};
        assert_eq!(d.decimal().unwrap(),"1.49999999999999999500");assert_eq!(d.rounded(),Some(1));
        d.sum=-d.sum;assert_eq!(d.rounded(),Some(-1));
        let mut wide=DecimalMean::default();wide.merge_state(&d.state());assert_eq!(wide.rounded(),Some(-1));
    }
    #[test] fn final_mean_matches_postgres_large_divisor_scale() {
        let mut d=DecimalMean::default();for _ in 0..10000 {d.add(101,100);}d.add(102,100);
        assert_eq!(d.decimal().unwrap(),"1.01000099990000999900");
        let mut copied=DecimalMean::default();copied.merge_state(&d.state());assert_eq!(copied.decimal(),d.decimal());
    }
    #[test] fn decimal_rounding_and_null_means() {
        let mut mean=DecimalMean::default();assert_eq!(mean.rounded(),None);
        mean.add(1,3);mean.add(2,3);assert_eq!(mean.rounded(),Some(1));
        let mut negative=DecimalMean::default();negative.add(-1,3);negative.add(-2,3);assert_eq!(negative.rounded(),Some(-1));
        let mut mixed=DecimalMean::default();mixed.add(10000,1);mixed.add(1,1);assert_eq!(mixed.rounded(),Some(5001));
        let mut buckets=BTreeMap::new();
        accumulate(&mut buckets,(0,0),Stats::default(),&[vec![None,None]],7,false,false,true);
        assert_eq!(buckets.first_key_value().unwrap().0.0,-2_000_000);
        let mut null=DecimalMean::default();null.add(0,0);assert_eq!(null.rounded(),None);
    }
    #[test] fn split_groups_null_filters_half_open_and_skip() {
        let root=std::env::temp_dir().join(format!("bt-indexed-{}",std::process::id()));fs::create_dir(&root).unwrap();
        let mut files=Files{shared_segments:false,segment:None,out:root.clone(),mode:"breaktest-db".into(),level:3,open:BTreeMap::new(),entries:vec![],schemas:BTreeMap::new(),blocks:vec![]};
        let a=Stats{count:2,sum:[20,0,0,0,0],n:[2,0,0,0,0],..Default::default()};
        let b=Stats{count:1,sum:[100,0,0,0,0],n:[1,0,0,0,0],..Default::default()};
        files.write("aggregate_state",&[a.row(0,0,false)],stats::columns(false));
        files.write("aggregate_state",&[a.row(0,0,false),b.row(0,1,false)],stats::columns(false));
        files.write("aggregate_state",&[b.row(1_000_000,1,false)],stats::columns(false));
        files.close("aggregate_state");dict_write(&root.join("groups.zstd"),&[vec![Some(b"a".to_vec()),None],vec![Some(b"b".to_vec()),None]],3);
        let entries:Vec<_>=files.entries.iter().map(|(s,p)|json!({"stream":s,"file":p.file_name().unwrap().to_str().unwrap(),"bytes":fs::metadata(p).unwrap().len()})).collect();
        fs::write(root.join("manifest.json"),serde_json::to_vec(&json!({"version":3,"mode":"breaktest-db","index_version":3,"files":entries,"block_index":files.persist_index()})).unwrap()).unwrap();
        let r=Reader::open(&root);let q=json!({"start_us":0,"end_us":1_000_000,"granularity_seconds":1});let result=r.query(&q);
        assert_eq!(result["io"]["aggregate_blocks_read"],2);assert_eq!(result["rows"][0]["count"],5);
        assert_eq!(result["rows"][0]["legacy_rounded_means"][0],55);assert_eq!(result["rows"][0]["weighted_means"][0],28.0);
        assert_eq!(result["rows"][0]["weighted_means"][1],Value::Null);
        let mut sql=q.clone();sql["by_group"]=json!(true);sql["sql_rows"]=json!(true);sql["projection"]=json!("sampler");
        let rows=r.query(&sql)["rows"].as_array().unwrap().clone();assert_eq!(rows.len(),2);assert_eq!(rows[0][6],4);assert_eq!(rows[0][3],"10.0000000000000000");
        let mut q=q;q["sampler"]=json!("b");q["transaction"]=Value::Null;assert_eq!(r.query(&q)["rows"][0]["count"],1);
        q["sampler"]=json!("missing");assert_eq!(r.query(&q)["io"]["aggregate_blocks_read"],0);
        fs::remove_dir_all(root).unwrap();
    }
}

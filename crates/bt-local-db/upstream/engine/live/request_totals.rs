//! Optional scalar accelerator. Canonical aggregates remain recovery truth.
use super::*;
type Groups=BTreeMap<u32,Stats>;
#[derive(Default)]
pub(super) struct Cache { built:bool, index:Option<Index> }
#[derive(Default)]
struct Index { prefix:Groups, recent:BTreeMap<i64,Groups>, floor:i64 }
fn scalar(s:&Stats)->Stats {Stats {count:s.count,errors:s.errors,successful:s.successful,sum:s.sum,n:s.n,min:s.min,max:s.max,..Default::default()}}
impl Index {
    fn add(&mut self,sec:i64,id:u32,s:&Stats) {
        self.floor=self.floor.max(sec.saturating_sub(63));
        while self.recent.first_key_value().is_some_and(|(&t,_)|t<self.floor) {
            let (_,g)=self.recent.pop_first().unwrap();
            for (id,s) in g {self.prefix.entry(id).or_default().merge(&s);}
        }
        let g=if sec<self.floor {&mut self.prefix} else {self.recent.entry(sec).or_default()};
        g.entry(id).or_default().merge(&scalar(s));
    }
    fn bounded(&self)->bool {
        // Conservative 512-byte charge per scalar group; no histograms retained.
        self.prefix.len()+self.recent.values().map(Groups::len).sum::<usize>()<=16_384
    }
}
pub(super) fn update(s:&mut State,prepared:Option<&BTreeMap<i64,Groups>>,rows:&[Record]) {
    let cache=s.request_totals.get_mut().unwrap_or_else(|p|p.into_inner());
    let Some(index)=&mut cache.index else {return;};
    if let Some(groups)=prepared {
        for (&sec,g) in groups {for (&id,stats) in g {index.add(sec,id,stats);if !index.bounded(){cache.index=None;return;}}}
    } else {
        for r in rows {let mut g=Groups::new();State::add(&mut g,r);for (id,stats) in g {index.add(r.second(),id,&stats);if !index.bounded(){cache.index=None;return;}}}
    }
    if !index.bounded() {cache.index=None;}
}
pub(super) fn query(s:&State,q:&Value)->Result<Option<Value>> {
    if q["table"]!="requests_aggregated_1s" || q["cumulative"]!=true || q["collapse_time"]!=true || q["histograms"]==true || q["correct_connect"]==true || q.get("filters").is_some() || q["final_statistics"]==true || q.get("sampler_bucket_us").is_some() || q.get("metrics_bucket_us").is_some() || q["compact_series"]==true {return Ok(None);}
    let start=q["start_us"].as_i64().ok_or("400 start_us")?;
    let end=q["end_us"].as_i64().ok_or("400 end_us")?;
    let origin=s.config["origin_us"].as_i64().unwrap_or(0).div_euclid(1_000_000)*1_000_000;
    if start>origin {return Ok(None);}
    let engine=s.engine.as_ref().unwrap();
    let mut cache=s.request_totals.lock().unwrap_or_else(|p|p.into_inner());
    if !cache.built {
        let mut index=Some(Index::default());
        let mut add=|sec,id,stats:&Stats| {
            if let Some(i)=&mut index {i.add(sec,id,stats);if !i.bounded(){index=None;}}
        };
        engine.scan_range("aggregate_state",0,i64::MAX,|r|add(int64(&r[0]).div_euclid(1_000_000),i32v(r[1].as_ref().unwrap()) as u32,&Stats::from_row(&r,false)));
        for (&sec,g) in &s.open_groups {for (&id,stats) in g {add(sec,id,stats);}}
        cache.index=index;cache.built=true;
    }
    let Some(index)=&cache.index else {return Ok(None);};
    // Keep boundary seconds separate: accepted future-dated rows must not leak
    // into a query ending at 'now'. Older explicit cutoffs use the canonical path.
    if end<index.floor*1_000_000 {return Ok(None);}
    let mut groups=index.prefix.clone();
    for (&sec,g) in &index.recent {if sec*1_000_000<end {for (&id,stats) in g {groups.entry(id).or_default().merge(stats);}}}
    let rows:Vec<_>=groups.into_iter().map(|(id,s)| {let label=&engine.labels[&id];json!([0,text(&label[0]),text(&label[1]),s.count,s.errors,s.successful,s.sum,s.n,s.min,s.max,null,null])}).collect();
    Ok(Some(json!({"columns":["time","sampler_name","transaction_name","count","error_count","successful","sums","counts","min","max","all_histogram","success_histogram"],"rows":rows,
        "coverage":{"frontier_us":s.frontier*1_000_000,"sealed":s.sealed,"gaps":s.gaps,"unknown":s.unknown,"sources":s.sources.iter().map(|s|json!({"watermark_us":s.watermark,"finished":s.finished})).collect::<Vec<_>>()}})))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prefix_late_corrections_and_recent_cutoffs_keep_exact_scalars() {
        let mut i=Index::default();let mut s=Stats::default();s.add_values([Some(3),None,Some(-1),None,None],Some(true));
        for sec in 0..200 {i.add(sec,0,&s);}
        assert!(i.recent.len()<=64 && i.bounded());assert_eq!(i.prefix[&0].count,136);
        i.add(0,0,&s);assert_eq!(i.prefix[&0].count,137);
        assert!(i.prefix[&0].all.is_empty());assert!(i.prefix[&0].success.is_empty());
        assert_eq!(i.prefix[&0].n[2],0);
        assert_eq!(i.prefix[&0].count+i.recent.values().map(|g|g[&0].count).sum::<i64>(),201);
    }
}

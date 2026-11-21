//! Typed internal data adapter; the application retains its browser API contract.
use super::*;
fn cell(value: &Option<Vec<u8>>, kind: &str) -> Value {
    let Some(v) = value else {
        return Value::Null;
    };
    match kind {
        "integer" => json!(i32v(v)),
        "bigint" | "timestamp with time zone" => json!(i64v(v)),
        "boolean" => json!(v[0] != 0),
        "double precision" => json!(f64::from_be_bytes(v.as_slice().try_into().unwrap())),
        "uuid" => {
            let h = hex::encode(v);
            json!(format!(
                "{}-{}-{}-{}-{}",
                &h[..8],
                &h[8..12],
                &h[12..16],
                &h[16..20],
                &h[20..]
            ))
        }
        "bytea" => json!(hex::encode(v)),
        _ => json!(String::from_utf8(v.clone()).unwrap()),
    }
}
pub(super) type Deferred = Box<dyn FnOnce() -> Result<Value> + Send>;
/// Live VU chart: the highest active thread count each node reported within a
/// bucket, summed over nodes, plus the number of reporting nodes. Returns one
/// row per bucket instead of one row per node-second.
fn virtual_user_totals(width:i64,scan:&mut dyn FnMut(&mut dyn FnMut(Row)),coverage:Value)->Value {
    let mut nodes=BTreeMap::<i64,HashMap<Vec<u8>,i64>>::new();
    scan(&mut |r| {
        let active=r[4].as_ref().map_or(0,|v|i32v(v) as i64);
        let slot=nodes.entry(int64(&r[0]).div_euclid(width)*width).or_default().entry(r[3].clone().unwrap_or_default()).or_insert(0);
        *slot=(*slot).max(active);
    });
    let rows:Vec<Value>=nodes.into_iter().map(|(t,n)|json!([t,n.values().sum::<i64>(),n.len()])).collect();
    json!({"columns":["time","total","nodes"],"rows":rows,"coverage":coverage})
}
impl State {
    /// The expensive live dashboard reads, split so that only collecting their
    /// scan plan holds the run lock; the returned closure decodes and reduces
    /// after the lock is released, so ingestion never waits for it. Same
    /// answers as `read`. `None` means: use `read` under the lock.
    pub(super) fn read_deferred(&self, v: &Value) -> Result<Option<Deferred>> {
        let (Some(engine), Some(start), Some(end), Some(table)) =
            (self.engine.as_ref(), v["start_us"].as_i64(), v["end_us"].as_i64(), v["table"].as_str()) else {return Ok(None)};
        if history_metrics::supports(table) {
            return history_metrics::plan(engine, v).map(Some);
        }
        if (self.sealed && metric_charts::spec(table).is_none()) || start < 0 || end <= start || end > MAX_SECONDS * 1_000_000 {
            return Ok(None);
        }
        let q = v.clone();
        if let Some((stream,cols))=metric_charts::spec(table) {
            let coverage=json!({"frontier_us":self.frontier*1_000_000,"sealed":self.sealed,"unknown":self.unknown});
            if let Some((left,right))=metric_charts::jvm_span(&self.config,&q,start,end) {
                // Under the lock only partial edge seconds copy raw buffered rows.
                let raw:Vec<_>=[(start,left),(right,end)].into_iter().filter(|(a,b)|a<b).map(|(a,b)|engine.plan_projected(stream,a,b,cols)).collect();
                let aggregated=engine.plan_projected(metric_charts::JVM_STREAM,left,right,&[0,1,2,3]);
                return Ok(Some(Box::new(move || metric_charts::reduce_with(&q,&mut |a,b,c|for p in &raw {p.scan(a,b,&mut *c);},
                    Some(&mut |c:&mut dyn FnMut(Row)|aggregated.scan(left,right,c)),coverage))));
            }
            let plan=engine.plan_projected(stream,start,end,cols);
            return Ok(Some(Box::new(move || metric_charts::reduce(&q,&mut |a,b,c|plan.scan(a,b,c),coverage))));
        }
        if table=="virtual_users_totals" {
            let width=v["bucket_us"].as_i64().filter(|w|*w>0).ok_or("400 bucket_us")?;
            let plan=engine.plan_projected("virtual_users",start,end,&[0,3,4]);
            let coverage=json!({"frontier_us":self.frontier*1_000_000,"sealed":self.sealed,"gaps":self.gaps,"unknown":self.unknown});
            return Ok(Some(Box::new(move || Ok(virtual_user_totals(width,&mut |c|plan.scan(start,end,c),coverage)))));
        }
        match table {
            "error_groups" => {
                let coverage=json!({"frontier_us":self.frontier*1_000_000,"sealed":self.sealed,"gaps":self.gaps,"unknown":self.unknown});
                if let Some((left,right))=error_groups::span(&self.config,&q,start,end) {
                    let cols=error_groups::columns(&q);
                    let raw:Vec<_>=[(start,left),(right,end)].into_iter().filter(|(a,b)|a<b).map(|(a,b)|engine.plan_projected("requests_error",a,b,cols)).collect();
                    let aggregated=engine.plan_projected(error_groups::STREAM,left,right,&[0,1,2,3,4,5]);
                    return Ok(Some(Box::new(move || error_groups::from_scan_with(&q,&mut |a,b,c|for p in &raw {p.scan(a,b,&mut *c);},
                        Some(&mut |c:&mut dyn FnMut(Row)|aggregated.scan(left,right,c)),coverage))));
                }
                let plan=engine.plan_projected("requests_error",start,end,error_groups::columns(&q));
                Ok(Some(Box::new(move || error_groups::from_scan(&q,&mut |a,b,c|plan.scan(a,b,c),coverage))))
            }
            "transaction_live" => {
                let origin=transaction_summary::bucket_origin(v)?;
                let indexed=self.transaction_index.as_ref().filter(|_|v["bucket_us"].as_i64().is_some_and(|w|transaction_summary::index_aligned(w,origin)));
                let left=((start+999_999)/1_000_000*1_000_000).min(end);let right=(end/1_000_000*1_000_000).max(left);
                let index=indexed.map(|i|i.snapshot(left,right));
                let ranges=if indexed.is_some() {vec![(start,left),(right,end)]}else{vec![(start,end)]};
                let plans:Vec<_>=ranges.into_iter().filter(|(a,b)|a<b).map(|(a,b)|engine.plan_projected("transactions",a,b,&transaction_summary::LIVE_COLUMNS)).collect();
                let coverage = json!({"frontier_us":self.frontier*1_000_000,"sealed":self.sealed,"gaps":self.gaps,"unknown":self.unknown});
                Ok(Some(Box::new(move || transaction_summary::live_with(&q, &mut |l, r, c| {for plan in &plans {plan.scan(l,r,&mut *c);}}, coverage,index))))
            }
            "requests_error" if !(v["compact_series"] == true && v["sampler_bucket_us"].is_i64()) => {
                let schema: Value = serde_json::from_str(include_str!("wire-schema.json")).unwrap();
                let p = projection(v, table, &schema)?;
                let plan = engine.plan_projected(table, start, end, &p.physical);
                let coverage = json!({"frontier_us":self.frontier*1_000_000,"sealed":self.sealed,"gaps":self.gaps,"unknown":self.unknown,"sources":self.sources.iter().map(|s|json!({"watermark_us":s.watermark,"finished":s.finished})).collect::<Vec<_>>()});
                Ok(Some(Box::new(move || {
                    let rows = stream_rows(&q, "requests_error", start, end, &p, &mut |l, r, c| plan.scan(l, r, c), None)?;
                    Ok(json!({"columns":p.columns,"rows":rows,"coverage":coverage}))
                })))
            }
            _ => Ok(None),
        }
    }
    pub(super) fn read(&self, v: &Value) -> Result<Value> {
        if let Some(answer)=retained::answer(self,v)? {return Ok(answer);}
        if v["table"]=="live_window" {
            let origin=self.config["origin_us"].as_i64().unwrap_or(0);
            let latest=self.sources.iter().map(|s|s.last_time).max().unwrap_or(origin).max(origin);
            let stable=self.sources.iter().filter(|s|!s.finished && !s.retired).map(|s|s.watermark).min().unwrap_or(latest).max(origin);
            return Ok(json!({"latest_us":latest,"stable_before_us":stable,"sealed":self.sealed,"incarnation":self.inc,"changes":self.chart_changes.snapshot()}));
        }
        if v["table"]=="generator_hardware" || v["table"]=="summary_bounds" {return Ok(sealed_summary::answer(self,v)?.unwrap());}
        if v["table"]=="run_peaks" {return sealed_summary::run_peaks(self);}
        let engine = self.engine.as_ref().ok_or("409 shared engine required")?;
        let start = v["start_us"].as_i64().ok_or("400 start_us")?;
        let end = v["end_us"].as_i64().ok_or("400 end_us")?;
        if start < 0 || end <= start || end > MAX_SECONDS * 1_000_000 {
            return Err("400 query range".into());
        }
        let table = v["table"].as_str().ok_or("400 table")?;
        if history_metrics::supports(table) {
            return history_metrics::plan(engine, v)?();
        }
        if let Some((stream,cols))=metric_charts::spec(table) {
            let coverage=json!({"frontier_us":self.frontier*1_000_000,"sealed":self.sealed,"unknown":self.unknown});
            return metric_charts::reduce(v,&mut |a,b,c|engine.scan_projected(stream,a,b,cols,c),coverage);
        }
        if table=="virtual_users_totals" {
            let width=v["bucket_us"].as_i64().filter(|w|*w>0).ok_or("400 bucket_us")?;
            let coverage=json!({"frontier_us":self.frontier*1_000_000,"sealed":self.sealed,"gaps":self.gaps,"unknown":self.unknown});
            return Ok(virtual_user_totals(width,&mut |c|engine.scan_projected("virtual_users",start,end,&[0,3,4],c),coverage));
        }
        if table=="requests_reduced" && v["metrics_bucket_us"].as_i64().is_some() {
            return raw_metrics(self,v,start,end);
        }
        if let Some(answer)=request_totals::query(self,v)? {return Ok(answer);}
        if let Some(answer)=sealed_summary::answer(self,v)? {return Ok(answer);}
        if table=="sampler_response" {return sampler_response::query(self,v);}
        if table=="error_groups" {return error_groups::query(self,v);}
        if table=="request_analysis" {return request_analysis::query(self,v);}
        if table=="transaction_analysis" {return transaction_analysis::query(self,v);}
        if table=="window_statistics" {return window_statistics::query(self,v);}
        if table=="transaction_live" {return transaction_summary::live(self,v);}
        if table=="transactions_run_aggregated" {return transaction_summary::calculate(self);}
        let mut rows = vec![];
        let columns;
        if table == "request_locations" || table=="transaction_charts" {
            return chart_aggregates::query(self,v);
        } else if table == "requests_aggregated_1s" || table == "requests_reduced" {
            let mut groups = BTreeMap::<(i64, u32), Stats>::new();
            let hist = v["histograms"].as_bool() == Some(true);
            let collapse = v["collapse_time"].as_bool() == Some(true);
            let key = |t, id| (if collapse {0} else {t}, id);
            if table == "requests_reduced" {
                let width=v["bucket_us"].as_i64().filter(|n| *n>=0).ok_or("400 bucket_us")?;
                let labels:HashMap<_,_>=engine.labels.iter().map(|(&id,r)| ((r[0].clone(),r[1].clone()),id)).collect();
                let series_labels:Vec<_>=engine.series.rows.iter().map(|series|labels.get(&(series[0].clone(),series[1].clone())).copied()).collect();
                // Specialized reductions only consume these metrics. Avoid
                // decoding/allocating unused columns for every raw request.
                let projected:&[usize]=if v["sampler_bucket_us"].is_i64() {&[0,1,6]}
                    else if v["metrics_bucket_us"].is_i64() {&[0,1,4,6]} else {&[0,1,2,3,4,5,6]};

                engine.scan_numeric("requests_raw",start,end,projected,|values| {
                    let mut r=[None;7];for (&i,&value) in projected.iter().zip(values) {r[i]=value;}
                    let series=&engine.series.rows[r[1].unwrap() as usize];
                    if let Some(filters)=v["filters"].as_object() {
                        if filters.iter().any(|(name,wanted)| {
                            let actual=match name.as_str() {
                                "sampler_name"=>json!(text(&series[0])), "transaction_name"=>json!(text(&series[1])),
                                "location"=>json!(text(&series[4]).filter(|x|!x.is_empty()).unwrap_or_else(||"Unknown".into())),
                                _=>Value::Null,
                            };
                            if let Some(options)=wanted.as_array() {!options.contains(&actual)} else {*wanted!=actual}
                        }) {return;}
                    }
                    let id=series_labels[r[1].unwrap() as usize].unwrap();
                    let t=r[0].unwrap();let t=if width==0 {t} else {t.div_euclid(width)*width};
                    // Unavailable connect times in old immutable bundles remain
                    // unchanged on disk; exclude their sentinel from all reductions.
                    if r[4].is_some_and(|x|x<0) {r[4]=None;}
                    let s=groups.entry(key(t,id)).or_default();
                    let success=series[2].as_ref().map(|b|b[0]!=0);
                    s.count+=1;s.errors+=(success==Some(false)) as i64;s.successful+=(success==Some(true)) as i64;
                    for (i,j) in [6,5,4,3,2].iter().enumerate() {
                        if let Some(x)=&r[*j] {s.sum[i]+=*x;s.n[i]+=1;}
                    }
                });
            } else {
            let cached = !hist
                && (start >= self.frontier * 1_000_000
                    || self
                        .chart_cache
                        .first_key_value()
                        .is_some_and(|(&t, _)| start >= t * 1_000_000));
            if cached {
                for (&second, states) in self
                    .chart_cache
                    .range(start.div_euclid(1_000_000)..(end + 999999).div_euclid(1_000_000))
                {
                    for (&id, state) in states {
                        if second * 1_000_000 >= start && second * 1_000_000 < end {
                            groups.entry(key(second * 1_000_000, id)).or_default().merge(state);
                        }
                    }
                }
            } else {
                engine.scan_range("aggregate_state", start, end, |r| {
                    groups
                        .entry(key(int64(&r[0]), i32v(r[1].as_ref().unwrap()) as u32))
                        .or_default()
                        .merge(&Stats::from_row(&r, false));
                });
            }
            if hist {
                for stream in ["histograms_1s", storage::live::SUCCESS_HISTOGRAMS] {
                engine.scan_range(stream, start, end, |r| {
                    let s = groups
                        .entry(key(int64(&r[0]), i32v(r[1].as_ref().unwrap()) as u32))
                        .or_default();
                    for (k, n) in stats::hist_decode(r[2].as_ref().unwrap()) {
                        s.all.add(k, n);
                    }
                    for (k, n) in stats::hist_decode(r[3].as_ref().unwrap()) {
                        s.success.add(k, n);
                    }
                });
                }
            }
            for (&sec, states) in self
                .open_groups
                .range(start.div_euclid(1_000_000)..(end + 999999).div_euclid(1_000_000))
            {
                for (&id, s) in states {
                    if sec * 1_000_000 >= start && sec * 1_000_000 < end {
                        let target=groups.entry(key(sec * 1_000_000, id)).or_default();
                        if hist {target.merge(s);} else {target.merge_scalar(s);}
                    }
                }
            }
            }
            if v["correct_connect"]==true && table=="requests_aggregated_1s" && self.config["connect_null_aggregates"]!=true {
                for s in groups.values_mut() {s.sum[2]=0;s.n[2]=0;}
                let labels:HashMap<_,_>=engine.labels.iter().map(|(&id,r)| ((r[0].clone(),r[1].clone()),id)).collect();
                engine.scan_range("requests_raw",start,end,|r| {
                    if let Some(value)=r[4].as_ref().map(|b|i32v(b)).filter(|x|*x>=0) {
                        let series=&engine.series.rows[i32v(r[1].as_ref().unwrap()) as usize];
                        let id=labels[&(series[0].clone(),series[1].clone())];
                        if let Some(s)=groups.get_mut(&key(int64(&r[0])/1_000_000*1_000_000,id)) {
                            s.sum[2]+=value as i64;s.n[2]+=1;
                        }
                    }
                });
            }
            if let Some(width)=v["metrics_bucket_us"].as_i64() {
                if width<=0 {return Err("400 metrics_bucket_us".into());}
                let mut metrics=BTreeMap::<i64,(i64,indexed::DecimalMean,indexed::DecimalMean)>::new();
                for ((t,_),s) in groups {
                    let entry=metrics.entry(t.div_euclid(width)*width).or_default();
                    entry.0+=s.count;entry.1.add(s.sum[0],s.n[0]);entry.2.add(s.sum[2],s.n[2]);
                }
                columns=if v["metric_states"]==true {json!(["time","count","response_mean","connect_mean","response_state","connect_state"])} else {json!(["time","count","response_mean","connect_mean"])};
                rows=metrics.into_iter().map(|(t,(n,rt,tcp))|if v["metric_states"]==true {json!([t,n,rt.decimal(),tcp.decimal(),rt.state(),tcp.state()])} else {json!([t,n,rt.decimal(),tcp.decimal()])}).collect();
            } else if let Some(width)=v["sampler_bucket_us"].as_i64() {
                if width<0 {return Err("400 sampler_bucket_us".into());}
                let mut reduced=BTreeMap::<(i64,u32),(i64,i64,Vec<(i64,i64)>)>::new();
                for ((t,id),s) in groups {
                    let t=if width==0 {t} else {t.div_euclid(width)*width};
                    let entry=reduced.entry((t,id)).or_default();
                    entry.0+=s.count;entry.1+=s.errors;if s.n[0]>0 {entry.2.push((s.sum[0],s.n[0]));}
                }
                columns=if v["compact_series"]==true {json!(["time","series_id","count","error_count","response_ratios"])} else {json!(["time","sampler_name","transaction_name","count","error_count","response_ratios"])};
                rows=reduced.into_iter().map(|((t,id),(n,errors,mean))| {
                    let label=&engine.labels[&id];
                    if v["compact_series"]==true {json!([t,id,n,errors,mean])} else {json!([t,text(&label[0]),text(&label[1]),n,errors,mean])}
                }).collect();
            } else if v["final_statistics"]==true {
                if !hist || !collapse {return Err("400 statistics require whole histograms".into());}
                columns=json!(["sampler_name","transaction_name","total_count","total_errors","min","max","avg","percentiles"]);
                for ((_,id),s) in groups {
                    let label=&engine.labels[&id];
                    let n:u64=s.success.total();
                    let sum:i128=s.success.iter().map(|(x,n)|x as i128 * n as i128).sum();
                    rows.push(json!([text(&label[0]),text(&label[1]),s.count,s.errors,
                        s.success.first().map_or(0,|(x,_)|x),s.success.last().map_or(0,|(x,_)|x),
                        if n==0 {0.0}else{sum as f64/n as f64},stats::percentiles(&s.success)]));
                }
            } else {
            columns = json!([
                "time",
                "sampler_name",
                "transaction_name",
                "count",
                "error_count",
                "successful",
                "sums",
                "counts",
                "min",
                "max",
                "all_histogram",
                "success_histogram"
            ]);
            for ((t, id), s) in groups {
                let label = engine
                    .labels
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| vec![Some(id.to_string().into_bytes()), None]);
                rows.push(json!([
                    t,
                    text(&label[0]),
                    text(&label[1]),
                    s.count,
                    s.errors,
                    s.successful,
                    s.sum,
                    s.n,
                    s.min,
                    s.max,
                    if hist { s.all.to_json() } else { Value::Null },
                    if hist { s.success.to_json() } else { Value::Null }
                ]));
            }
            }
        } else {
            let schema: Value = serde_json::from_str(include_str!("wire-schema.json")).unwrap();
            if table != "load_generator_metrics" && schema["fixture_manifest"]["tables"][table].is_null() {
                return Err("400 unsupported stream".into());
            }
            let p=projection(v,table,&schema)?;
            columns=p.columns.clone();
            rows=stream_rows(v,table,start,end,&p,&mut |left,right,consume| engine.scan_projected(table,left,right,&p.physical,consume),Some(&engine.series.rows))?;
        }
        let compact=v["compact_series"]==true && v["sampler_bucket_us"].is_i64();
        let mut result=if compact {
            let fields=columns.as_array().unwrap().len();
            json!({"encoding":"series-columns-v1","columns":columns,"data":(0..fields).map(|i|rows.iter().map(|r|r[i].clone()).collect::<Vec<_>>()).collect::<Vec<_>>(),"series":engine.labels.iter().map(|(id,r)|(id.to_string(),json!([text(&r[0]),text(&r[1])]))).collect::<serde_json::Map<_,_>>()})
        } else {json!({"columns":columns,"rows":rows})};
        result["coverage"]=json!({"frontier_us":self.frontier*1_000_000,"sealed":self.sealed,"gaps":self.gaps,"unknown":self.unknown,"sources":self.sources.iter().map(|s|json!({"watermark_us":s.watermark,"finished":s.finished})).collect::<Vec<_>>()});
        Ok(result)
    }
}

impl State {
    pub(super) fn verify_full(&self) -> Value {
        let engine = self.engine.as_ref().unwrap();
        let mut result = serde_json::Map::new();
        for name in [
            "requests_raw",
            "requests_error",
            "transactions",
            "virtual_users",
            "runtime_metrics",
        ] {
            let mut fingerprint = Finger::default();
            engine.scan_range(name, 0, i64::MAX, |r| {
                if name == "requests_raw" {
                    let series = &engine.series.rows[i32v(r[1].as_ref().unwrap()) as usize];
                    let full = vec![
                        r[0].clone(),
                        series[6].clone(),
                        series[4].clone(),
                        series[1].clone(),
                        series[0].clone(),
                        series[2].clone(),
                        r[2].clone(),
                        r[3].clone(),
                        series[3].clone(),
                        r[4].clone(),
                        r[5].clone(),
                        r[6].clone(),
                    ];
                    fingerprint.add(&full);
                } else {
                    fingerprint.add(&r);
                }
            });
            result.insert(name.into(), fingerprint.value());
        }
        Value::Object(result)
    }
}

/// Column choice for a stream query; computed under the run lock.
pub(super) struct Projection { c: Vec<(String,String)>, selected: Vec<usize>, needed: Vec<usize>, pub(super) physical: Vec<usize>, columns: Value }
pub(super) fn projection(v:&Value,table:&str,schema:&Value)->Result<Projection> {
    let c = if table == "load_generator_metrics" {monitoring::columns()} else {cols(schema, table)};
            let selected:Vec<usize>=if let Some(names)=v["columns"].as_array() {
                if names.is_empty() || names.len()>c.len() {return Err("400 projection".into());}
                let mut selected=vec![];
                for name in names {
                    let i=c.iter().position(|(n,_)|Some(n.as_str())==name.as_str()).ok_or("400 projection column")?;
                    if selected.contains(&i){return Err("400 duplicate projection".into());}selected.push(i);
                }
                selected
            } else {(0..c.len()).collect()};
            let columns = json!(selected.iter().map(|&i|&c[i].0).collect::<Vec<_>>());
            let limit = v["limit"].as_u64().map_or(usize::MAX,|n|usize::try_from(n).unwrap_or(usize::MAX));
            let latest=v["latest"]==true;
            if latest && (table!="requests_error" || limit==0 || v["distinct"]==true) {return Err("400 latest error query".into());}
            let mut needed=selected.clone();
            if latest {for i in [0,15] {if !needed.contains(&i) {needed.push(i);}}}
            if let Some(filters)=v["filters"].as_object() {
                for name in filters.keys() {if let Some(i)=c.iter().position(|(n,_)|n==name) {if !needed.contains(&i) {needed.push(i);}}}
            }
            let mut physical=if table=="requests_raw" {
                let mut p=vec![0,1];
                for &i in &needed {if let Some(j)=match i {6=>Some(2),7=>Some(3),9=>Some(4),10=>Some(5),11=>Some(6),_=>None} {p.push(j);}}
                p
            } else {let mut p=needed.clone();p.push(0);p};
            if latest && v["error_types"].is_array() {physical.extend([6,11]);}
            physical.sort_unstable();physical.dedup();
            Ok(Projection{c,selected,needed,physical,columns})
}
type Scanner<'a>=dyn FnMut(i64,i64,&mut dyn FnMut(Row))+'a;
/// Filters, limits and orders stream rows from any scanner: the engine under the
/// lock, or a `ScanPlan` after it is released.
pub(super) fn stream_rows(v:&Value,table:&str,start:i64,end:i64,p:&Projection,scanner:&mut Scanner,series:Option<&Vec<Row>>)->Result<Vec<Value>> {
            let c=&p.c;let selected=&p.selected;let needed=&p.needed;
            let limit = v["limit"].as_u64().map_or(usize::MAX,|n|usize::try_from(n).unwrap_or(usize::MAX));
            let latest=v["latest"]==true;
            let mut rows=vec![];
            let mut newest=BTreeMap::<(std::cmp::Reverse<(i64,bool,Vec<u8>)>,u64),Value>::new();let mut ordinal=0u64;let matched=std::cell::Cell::new(0usize);

            let mut distinct=std::collections::HashSet::new();
            let mut consume = |r: Row| {
                let mut values=vec![Value::Null;c.len()];
                for &i in needed {values[i]=cell(&r[i],&c[i].1);}
                if let Some(filters)=v["filters"].as_object() {
                    if filters.iter().any(|(name,wanted)| {
                        c.iter().position(|(n,_)|n==name).is_none_or(|i| {
                            let actual=if latest && name=="location" && values[i].as_str().is_none_or(str::is_empty) {json!("Unknown")} else {values[i].clone()};
                            if let Some(options)=wanted.as_array() {!options.contains(&actual)} else {wanted!=&actual}
                        })
                    }) {return;}
                }
                if latest {
                    if let Some(types)=v["error_types"].as_array() {
                        let code=text(&r[6]).unwrap_or_default();let msg=text(&r[11]).unwrap_or_default();
                        let joined=format!("{} - {}",code.trim(),msg.trim());let name=joined.trim_matches([' ','-']);
                        let name=if name.is_empty(){"Unknown error"}else{name};
                        if !types.is_empty() && !types.contains(&json!(name)) {return;}
                    }
                }
                let result=Value::Array(selected.iter().map(|&i|values[i].clone()).collect());
                if latest {
                    newest.insert((std::cmp::Reverse((int64(&r[0]),r[15].is_none(),r[15].clone().unwrap_or_default())),ordinal),result);ordinal+=1;matched.set(matched.get()+1);
                    if newest.len()>limit {newest.pop_last();}return;
                }
                if v["distinct"]==true {
                    let key=serde_json::to_string(&result).unwrap();
                    if distinct.contains(&key) {return;}
                    if rows.len()>=limit {return;}
                    distinct.insert(key);
                }
                if rows.len() >= limit {  return; }
                rows.push(result);
            };
            let mut scan = |left,right| scanner(left, right, &mut |mut r: Row| {
                r.resize(if table=="requests_raw" {7} else {c.len()},None);
                if table == "requests_raw" {
                    let series=&series.expect("requests_raw needs the series dictionary")[i32v(r[1].as_ref().unwrap()) as usize];
                    consume(vec![r[0].clone(),series[6].clone(),series[4].clone(),series[1].clone(),series[0].clone(),series[2].clone(),r[2].clone(),r[3].clone(),series[3].clone(),r[4].clone(),r[5].clone(),r[6].clone()]);
                } else {consume(r);}
            });
            if latest {
                // Search newest time windows first. Once a window supplies the
                // limit, older windows cannot change the answer. No full-run sort.
                let mut right=end;let mut span=1_000_000i64;
                while right>start {
                    let left=right.saturating_sub(span).max(start);scan(left,right);
                    if matched.get()>=limit {break;}
                    right=left;span=span.saturating_mul(2);
                }
                drop(scan);drop(consume);
                rows=newest.into_values().collect();
            } else {scan(start,end);}
            if !latest {if let Some(time_index)=selected.iter().position(|&i|c[i].0=="time") {rows.sort_by_key(|r| r[time_index].as_i64().unwrap());}}
            Ok(rows)
}

// Raw metrics use sample-weighted sums, not an average of sampler means.
fn raw_metrics(s:&State,q:&Value,start:i64,end:i64)->Result<Value> {
    let width=q["metrics_bucket_us"].as_i64().filter(|w|*w>0).ok_or("400 metrics_bucket_us")?;
    let engine=s.engine.as_ref().ok_or("409 shared engine required")?;
    let first=start.div_euclid(width);let count=(end-1).div_euclid(width)-first+1;
    let allowed:Vec<bool>=engine.series.rows.iter().map(|series| {
        q["filters"].as_object().is_none_or(|filters|filters.iter().all(|(name,wanted)| {
            let actual=match name.as_str() {
                "sampler_name"=>json!(text(&series[0])),"transaction_name"=>json!(text(&series[1])),
                "location"=>json!(text(&series[4]).filter(|x|!x.is_empty()).unwrap_or_else(||"Unknown".into())),_=>Value::Null};
            wanted.as_array().map_or(*wanted==actual,|values|values.contains(&actual))
        }))
    }).collect();
    let mut buckets=vec![[0i64;5];count as usize];
    let filtered=q["filters"].as_object().is_some_and(|f|!f.is_empty());
    let selected:&[usize]=if filtered {&[0,1,4,6]}else{&[0,4,6]};
    engine.scan_numeric("requests_raw",start,end,selected,|values| {
        let mut r=[None;7];for (&i,&value) in selected.iter().zip(values) {r[i]=value;}
        if filtered && !allowed[r[1].unwrap() as usize] {return;}
        let b=&mut buckets[(r[0].unwrap().div_euclid(width)-first) as usize];b[0]+=1;
        if let Some(x)=&r[6] {b[1]+=*x;b[2]+=1;}
        if let Some(x)=&r[4] {let n=*x;if n>=0 {b[3]+=n as i64;b[4]+=1;}}
    });
    let rows:Vec<_>=buckets.into_iter().enumerate().filter(|(_,b)|b[0]>0).map(|(i,b)| {
        let mut rt=indexed::DecimalMean::default();rt.add(b[1],b[2]);
        let mut tcp=indexed::DecimalMean::default();tcp.add(b[3],b[4]);
        json!([(first+i as i64)*width,b[0],rt.decimal(),tcp.decimal()])
    }).collect();
    Ok(json!({"columns":["time","count","response_mean","connect_mean"],"rows":rows,"coverage":{"frontier_us":s.frontier*1_000_000,"sealed":s.sealed,"gaps":s.gaps,"unknown":s.unknown,"sources":s.sources.iter().map(|source|json!({"watermark_us":source.watermark,"finished":source.finished})).collect::<Vec<_>>()}}))
}

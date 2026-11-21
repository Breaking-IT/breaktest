//! Checkpoint state for the watermark receiver. Canonical sample/aggregate data
//! is published by the shared v3 writer; this bounded state covers open seconds.
use super::*;
impl State {
    pub(super) fn unified_checkpoint(&mut self) -> Result<()> {
        let _profile=crate::engine::profile::span("checkpoint");
        self.bound_exceeded |= self
            .oldest
            .is_some_and(|t| t.elapsed().as_millis() > self.setting("hard_age_ms", 60_000) as u128);
        let coverage: Vec<_> = self.sources.iter().map(|s| s.seq).collect();
        self.receipts
            .retain(|&(source, seq), _| seq > coverage[source].saturating_sub(32));
        let state=self.checkpoint_state();
        self.engine.as_mut().unwrap().checkpoint(state);
        self.checkpoint_cut=None;
        self.generation = self.engine.as_ref().unwrap().next_delta;
        self.previous_checkpoint = self.generation.checked_sub(1);
        self.checkpoint_seq = coverage;
        self.exposure = 0;
        self.oldest = None;
        self.last_checkpoint = Instant::now();
        self.checkpoint_due = false;
        self.checkpoint_frontier=self.frontier;
        self.notify(-1, "checkpoint");
        Ok(())
    }
    fn checkpoint_state(&self)->Value {
        let state_span=crate::engine::profile::span("checkpoint_state");
        let state = json!({"chart_aggregates_v1":self.chart_aggregates,"config":self.config,"sources":self.sources.iter().map(|s|json!({"seq":s.seq,"watermark":s.watermark,"retired":s.retired,"finished":s.finished,"last_time":s.last_time})).collect::<Vec<_>>(),
            "receipts":self.receipts.values().collect::<Vec<_>>(),"pending_count":self.pending.values().sum::<usize>(),
            "closed":self.closed.iter().map(|(s,b)|json!({"second":s,"empty":b.file.is_none(),"missing":b.missing,"revision":b.revision})).collect::<Vec<_>>(),
            "frontier":self.frontier,"gaps":self.gaps,"unknown":self.unknown,"sealed":self.sealed,"normal_closures":self.normal_closures,"corrections":self.corrections,"bound_exceeded":self.bound_exceeded});
        drop(state_span);
        state
    }
    pub(super) fn enable_async_checkpoints(&mut self) {
        self.async_checkpoints=true;
        if let Some(engine)=&mut self.engine {engine.asynchronous=true;}
    }
    pub(super) fn poll_checkpoint(&mut self) {
        if !self.engine.as_mut().is_some_and(|e|e.finish_checkpoint(false)) {return;}
        let (coverage,exposure,frontier)=self.checkpoint_cut.take().expect("checkpoint cut");
        self.generation=self.engine.as_ref().unwrap().next_delta;
        self.previous_checkpoint=self.generation.checked_sub(1);
        self.checkpoint_seq=coverage;
        self.exposure=self.exposure.saturating_sub(exposure);
        if self.exposure==0 {self.oldest=None;}
        self.last_checkpoint=Instant::now();self.checkpoint_frontier=frontier;
        self.notify(-1,"checkpoint");
    }
    /// Background encoding and publication never wait under the run lock, so
    /// accepted-but-unpublished bytes are bounded here instead. The default
    /// follows the machine: half of the process memory budget (cgroup limit or
    /// host RAM), never below two flush buffers. Bursts ride on spare memory;
    /// only a sustained compression/disk shortfall reaches it. Writers get a
    /// retryable 429 before any state changes; barriers and queries continue.
    /// Process-wide memory admission remains the backstop across runs.
    pub(super) fn backlog_admits(&self)->Result<()> {
        let Some(engine)=self.engine.as_ref().filter(|_|self.async_checkpoints) else {return Ok(());};
        let limit=self.setting("max_backlog_bytes",default_backlog_limit(engine.buffer_cap as u64,crate::engine::memory::limit()));
        let backlog=engine.backlog_bytes() as u64;
        if backlog>=limit {
            super::operations::backlog_rejected();
            return Err(format!("429 storage backlog: {backlog} accepted bytes await encoding or publication (limit {limit}); retry"));
        }
        Ok(())
    }
    pub(super) fn request_checkpoint(&mut self)->Result<()> {
        if !self.async_checkpoints || self.engine.is_none() {return self.checkpoint();}
        self.poll_checkpoint();
        if self.checkpoint_cut.is_some() {return Ok(());}
        let _span=crate::engine::profile::span("checkpoint_prepare_lock");
        let coverage:Vec<_>=self.sources.iter().map(|s|s.seq).collect();
        self.receipts.retain(|&(source,seq),_|seq>coverage[source].saturating_sub(32));
        let state=self.checkpoint_state();
        if self.engine.as_mut().unwrap().begin_checkpoint(state) {
            self.checkpoint_cut=Some((coverage,self.exposure,self.frontier));
            self.checkpoint_due=false;
        }
        Ok(())
    }
    pub(super) fn unified_restore(root: &Path, config: Value) -> Result<Self> {
        Self::restore_mode(root, config, true)
    }
    pub(super) fn restore_mode(root: &Path, config: Value, writable: bool) -> Result<Self> {
        let mut s = Self::empty(root, config.clone())?;
        let loaded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            s.engine.as_mut().unwrap().restore_checked(writable)
        }))
        .map_err(|_| "503 invalid unified checkpoint")?;
        // Optional query accelerator, not persisted truth. A restored run uses
        // the exact raw path until a future persisted aggregate index exists.
        if loaded.is_some() {s.transaction_index=None;}
        let Some(p) = loaded else {
            if !writable {
                return Err("409 unpublished bundle".into());
            }
            // Existing legacy files must never be silently treated as an empty run.
            if fs::read_dir(root)
                .map_err(|e| e.to_string())?
                .filter_map(|e| e.ok())
                .any(|e| {
                    let n = e.file_name();
                    n != "writer.lock" && n != "quarantine"
                })
            {
                return Err("409 nonempty directory without unified checkpoint".into());
            }
            s.checkpoint()?;
            return Ok(s);
        };
        if p["config"] != config {
            return Err("409 configuration or membership changed".into());
        }
        s.generation = s.engine.as_ref().unwrap().next_delta;
        s.previous_checkpoint = s.generation.checked_sub(1);
        s.frontier = p["frontier"].as_i64().unwrap();
        s.checkpoint_frontier=s.frontier;
        s.chart_aggregates = p["chart_aggregates_v1"]==true;
        s.gaps = p["gaps"].as_array().unwrap().clone();
        s.unknown = p["unknown"].as_bool().unwrap();
        s.sealed = p["sealed"].as_bool().unwrap();
        s.normal_closures = p["normal_closures"].as_u64().unwrap();
        s.corrections = p["corrections"].as_u64().unwrap();
        s.bound_exceeded = p["bound_exceeded"].as_bool().unwrap();
        for (i, v) in p["sources"].as_array().unwrap().iter().enumerate() {
            s.sources[i].seq = v["seq"].as_u64().unwrap();
            s.sources[i].watermark = v["watermark"].as_i64().unwrap();
            s.sources[i].retired = v["retired"].as_bool().unwrap();
            s.sources[i].finished = v["finished"].as_bool().unwrap_or(false);
            s.sources[i].last_time = v["last_time"].as_i64().unwrap_or(s.sources[i].watermark);
            s.checkpoint_seq[i] = s.sources[i].seq;
        }
        for r in p["receipts"].as_array().unwrap() {
            s.receipts.insert(
                (
                    r["source"].as_u64().unwrap() as usize,
                    r["seq"].as_u64().unwrap(),
                ),
                r.clone(),
            );
        }
        s.prepared_charts.reset_through(s.sources.iter().map(|s|s.last_time).max().unwrap_or(0));
        if !writable {
            if !s.sealed || p["pending_count"] != 0 {
                return Err("409 bundle is not sealed".into());
            }
            // Published aggregates are read directly. No raw replay, recovery writes,
            // cache warm-up scan or payload-wide checksum scan on attachment.
            return Ok(s);
        }
        let mut restored = 0u64;
        let (engine, open_groups, opened, pending) = (s.engine.as_ref().unwrap(), &mut s.open_groups, &mut s.opened, &mut s.pending);
        engine.open_rows(s.frontier, |row| {
            let r = Record::from_row(row);
            Self::add(open_groups.entry(r.second()).or_default(), &r);
            opened.entry(r.second()).or_insert_with(Instant::now);
            *pending.entry(r.second()).or_default()+=1;
            restored += 1;
        });
        assert_eq!(restored, p["pending_count"].as_u64().unwrap());
        for b in p["closed"].as_array().unwrap() {
            let sec = b["second"].as_i64().unwrap();
            s.closed.insert(
                sec,
                Bucket {
                    groups: BTreeMap::new(),
                    missing: serde_json::from_value(b["missing"].clone()).unwrap(),
                    revision: b["revision"].as_u64().unwrap(),
                    // Older checkpoints omitted the flag and require the ordinary disk lookup.
                    file: (b["empty"] != true).then(|| format!("@{sec}")),
                },
            );
        }
        for sec in s
            .closed
            .keys()
            .rev()
            .take(64)
            .copied()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            s.cache_chart(sec);
        }
        s.recovered = true;
        s.record_restart_gaps()?;
        Ok(s)
    }
}

/// Default unpublished-backlog bound: half the process memory budget, at least
/// two flush buffers so small machines still double-buffer.
pub(super) fn default_backlog_limit(buffer_cap:u64,memory_budget:u64)->u64 {
    (memory_budget/2).max(buffer_cap.saturating_mul(2))
}

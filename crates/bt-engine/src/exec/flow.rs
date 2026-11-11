//! Running steps: groups, loops, branches, pauses.

use super::*;

impl<'p> User<'p> {
    pub async fn iteration(&self, steps: &'p [Node]) -> Result<(), Abort> {
        self.run(steps, None).await
    }

    pub(super) fn pause_duration(&self, delay: &RuntimeDelay) -> Result<Duration, String> {
        match delay {
            RuntimeDelay::Static(d) => Ok(d.pick(&mut self.rng.borrow_mut())),
            RuntimeDelay::Template(t) => bt_plan::duration::parse(&self.render(t)),
            RuntimeDelay::Range { min, max, gaussian } => {
                let min = bt_plan::duration::parse(&self.render(min))?;
                let max = bt_plan::duration::parse(&self.render(max))?;
                if max < min { return Err("delay max must be at least min".into()); }
                let delay = if *gaussian { Delay::Gaussian(min, max) } else { Delay::Random(min, max) };
                Ok(delay.pick(&mut self.rng.borrow_mut()))
            }
        }
    }
    async fn pause(&self, delay: &RuntimeDelay, elapsed: Duration, tx: Option<&Tx>) -> Result<(), Abort> {
        match self.pause_duration(delay) {
            Ok(duration) => { if !self.verbose { tokio::time::sleep(duration.saturating_sub(elapsed)).await; } Ok(()) },
            Err(error) => {
                self.recorder.borrow_mut().record(&Sample { source_path: None, kind: Kind::Request, name: "Think time", parent: tx.map(|t| t.name.as_str()), detail: None, ok: false, elapsed: Duration::ZERO, latency: Duration::ZERO, connect: None, sent: 0, received: 0, status: 0, error: Some(&error) });
                if let Some(tx) = tx { tx.failed.set(true); }
                Err(Abort::StopTest)
            }
        }
    }

    pub(super) fn run<'a>(&'a self, steps: &'a [Node], tx: Option<&'a Tx>) -> Step<'a> {
        Box::pin(async move {
            for node in steps {
                match node {
                    Node::Request(request) => self.request(request, tx).await?,
                    Node::Transaction { name, steps, source_path, delay, pacing } => {
                        let cycle_started = Instant::now();
                        if let Some(delay) = delay { self.pause(delay, Duration::ZERO, tx).await?; }
                        let inner = Tx { name: self.render(name), failed: Cell::new(false), sent: Cell::new(0), received: Cell::new(0) };
                        let started = Instant::now();
                        let result = self.run(steps, Some(&inner)).await;
                        self.recorder.borrow_mut().record(&Sample {
                            source_path: Some(source_path),
                            kind: Kind::Transaction,
                            name: &inner.name,
                            parent: None,
                            detail: None,
                            ok: !inner.failed.get(),
                            elapsed: started.elapsed(),
                            latency: Duration::ZERO,
                            connect: None,
                            sent: inner.sent.get(),
                            received: inner.received.get(),
                            status: 0,
                            error: None,
                        });
                        if let Some(outer) = tx {
                            outer.failed.set(outer.failed.get() || inner.failed.get());
                            outer.sent.set(outer.sent.get() + inner.sent.get());
                            outer.received.set(outer.received.get() + inner.received.get());
                        }
                        result?;
                        if let Some(pacing) = pacing { self.pause(pacing, cycle_started.elapsed(), tx).await?; }
                    }
                    Node::Parallel { max, steps } => {
                        let branches = steps.iter().map(|step| self.run(std::slice::from_ref(step), tx));
                        let results: Vec<Result<(), Abort>> = futures_util::stream::iter(branches).buffer_unordered(*max).collect().await;
                        for result in results {
                            result?;
                        }
                    }
                    Node::Repeat { count, steps } => {
                        let times = match count {
                            Count::Fixed(n) => *n,
                            Count::Dynamic(tpl) => self.render(tpl).trim().parse().unwrap_or(0),
                        };
                        for _ in 0..times {
                            self.run(steps, tx).await?;
                        }
                    }
                    Node::ForEach { items, slot, steps } => {
                        let values: Vec<String> = match items {
                            Items::Variable(source) => self.vars.borrow()[*source].as_deref().map(|v| v.lines().map(str::to_owned).collect()).unwrap_or_default(),
                            Items::List(list) => list.iter().map(|tpl| self.render(tpl)).collect(),
                        };
                        for value in values {
                            self.set(*slot, value);
                            self.run(steps, tx).await?;
                        }
                    }
                    Node::Think(delay) => self.pause(delay, Duration::ZERO, tx).await?,
                    Node::Csv(source) => {
                        let index = if source.shared {
                            source.cursor.fetch_add(1, Ordering::Relaxed)
                        } else {
                            let mut cursors = self.csv_cursors.borrow_mut();
                            cursors[source.id] += 1;
                            cursors[source.id] - 1
                        };
                        if index >= source.rows.len() && !source.recycle {
                            return Err(Abort::StopUser);
                        }
                        let row = &source.rows[index % source.rows.len()];
                        for (slot, value) in source.slots.iter().zip(row) {
                            self.set(*slot, value.clone());
                        }
                    }
                    Node::Set(pairs) => {
                        for (slot, tpl) in pairs {
                            let value = self.render(tpl);
                            self.set(*slot, value);
                        }
                    }
                    Node::Script(id) => {
                        if let Err(error) = self.script(*id, None, None) {
                            self.script_failed(*id, &error, tx)?;
                        }
                    }
                    Node::If { condition, then, otherwise } => match self.script(*condition, None, None) {
                        Ok(true) => self.run(then, tx).await?,
                        Ok(false) => self.run(otherwise, tx).await?,
                        Err(error) => self.script_failed(*condition, &error, tx)?,
                    },
                    Node::While { condition, max, steps } => {
                        for _ in 0..*max {
                            match self.script(*condition, None, None) {
                                Ok(true) => self.run(steps, tx).await?,
                                Ok(false) => break,
                                Err(error) => {
                                    self.script_failed(*condition, &error, tx)?;
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            Ok(())
        })
    }
}

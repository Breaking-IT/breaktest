//! Running steps: groups, loops, branches, pauses.

use super::*;

impl<'p> User<'p> {
    pub async fn iteration(&self, steps: &'p [Node]) -> Result<(), Abort> {
        self.failed.set(false);
        match self.with_branches(self.run(steps, None)).await {
            Err(Abort::BreakLoop | Abort::ContinueLoop) => {
                self.execution_failed("Flow control", "loop control used outside a loop", None)?;
                Err(Abort::StopUser)
            }
            other => other,
        }
    }

    fn synthetic(
        &self,
        name: &str,
        source: &[String],
        status: u16,
        body: Option<&str>,
        elapsed: Duration,
        error: Option<&str>,
        tx: Option<&Tx>,
    ) -> Result<(), Abort> {
        let ok = error.is_none();
        let received = body.map_or(0, |s| s.len() as u64);
        let detail = bt_writer_db::ErrorDetail {
            url: "synthetic:",
            assertions: "",
            message: error.unwrap_or(""),
            request_headers: "",
            response_headers: "",
            response_body: body,
            request_body: None,
            protocol: "synthetic",
        };
        self.recorder.borrow_mut().record(&Sample { transaction_id: tx.map(|t| t.id.as_str()), transaction_started: tx.map(|t| t.started),
            response_stats: None,
            source_path: Some(source),
            kind: Kind::Request,
            name,
            ok,
            elapsed,
            latency: elapsed,
            connect: None,
            sent: 0,
            received,
            status,
            error,
            parent: tx.map(|t| t.name.as_str()),
            detail: (self.verbose || !ok).then_some(&detail),
        });
        if let Some(tx) = tx {
            tx.failed.set(tx.failed.get() || !ok);
            tx.received.set(tx.received.get() + received);
        }
        if ok {
            return Ok(());
        }
        self.error_abort()
    }

    pub(super) fn pause_duration(&self, delay: &RuntimeDelay) -> Result<Duration, String> {
        // A template is named with what it became, so a bad think-time variable is easy to find.
        let parse = |tpl: &Tpl, source: &str| {
            let value = self.render(tpl);
            bt_plan::duration::parse(&value).map(|d| (d, value.clone())).map_err(|error| {
                let error = if value.trim().is_empty() {
                    "it is empty".to_owned()
                } else if bt_plan::duration::parse(&format!("{}s", value.trim())).is_ok() {
                    format!("a duration needs a unit, e.g. {}s", value.trim())
                } else {
                    error
                };
                format!("think time `{source}` = `{value}`: {error}")
            })
        };
        match delay {
            RuntimeDelay::Static(d) => Ok(d.pick(&mut self.rng.borrow_mut())),
            RuntimeDelay::Template(t, source) => parse(t, source).map(|(d, _)| d),
            RuntimeDelay::Range { min, max, gaussian } => {
                let (low, low_text) = parse(&min.0, &min.1)?;
                let (high, high_text) = parse(&max.0, &max.1)?;
                if high < low {
                    return Err(format!(
                        "think time max `{}` = `{high_text}` is below min `{}` = `{low_text}`",
                        max.1, min.1
                    ));
                }
                let delay = if *gaussian {
                    Delay::Gaussian(low, high)
                } else {
                    Delay::Random(low, high)
                };
                Ok(delay.pick(&mut self.rng.borrow_mut()))
            }
        }
    }
    async fn pause(
        &self,
        delay: &RuntimeDelay,
        elapsed: Duration,
        tx: Option<&Tx>,
    ) -> Result<(), Abort> {
        // A run that does not wait does not work out how long it would have waited, so a bad
        // think-time value cannot fail a validation run that skips pauses.
        if self.skips_pauses() {
            return Ok(());
        }
        match self.pause_duration(delay) {
            Ok(duration) => {
                self.sleep(duration.saturating_sub(elapsed)).await;
                Ok(())
            }
            Err(error) => {
                self.recorder.borrow_mut().record(&Sample { transaction_id: tx.map(|t| t.id.as_str()), transaction_started: tx.map(|t| t.started), response_stats: None, source_path: None, kind: Kind::Request, name: "Think time", parent: tx.map(|t| t.name.as_str()), detail: None, ok: false, elapsed: Duration::ZERO, latency: Duration::ZERO, connect: None, sent: 0, received: 0, status: 0, error: Some(&error) });
                if let Some(tx) = tx { tx.failed.set(true); }
                Err(Abort::StopTest)
            }
        }
    }

    pub(super) fn run<'a>(&'a self, steps: &'p [Node], tx: Option<&'a Tx>) -> Step<'a> {
        Box::pin(async move {
            for node in steps {
                if let Some(abort) = self.interrupted() {
                    return Err(abort);
                }
                match node {
                    Node::Background(step) => self.start_background(step).await?,
                    Node::Retry(retry) => self.retry(retry, tx).await?,
                    Node::EndIfFailed(level) => self.end_if_failed(*level)?,
                    Node::Call(id) => self.run(&self.program.fragments[id], tx).await?,
                    Node::Group(steps) => self.run(steps, tx).await?,
                    Node::Once { cursor, steps } => {
                        let first = {
                            let mut state = self.csv_cursors.borrow_mut();
                            let first = state[*cursor] == 0;
                            state[*cursor] = 1;
                            first
                        };
                        if first && self.iteration.get() == 0 {
                            self.run(steps, tx).await?;
                        }
                    }
                    Node::Percent { of, steps } => {
                        let selected = self.rng.borrow_mut().f64() * 100.0 < *of;
                        if selected {
                            self.run(steps, tx).await?;
                        }
                    }
                    Node::Choose {
                        by,
                        value,
                        options,
                        cursor,
                    } => {
                        use bt_plan::model::ChoiceMode;
                        let selected = match by {
                            ChoiceMode::Random => {
                                Some(self.rng.borrow_mut().usize(..options.len()))
                            }
                            ChoiceMode::RoundRobin => {
                                let mut state = self.csv_cursors.borrow_mut();
                                let n = &mut state[cursor.unwrap()];
                                let selected = *n % options.len();
                                *n = n.wrapping_add(1);
                                Some(selected)
                            }
                            ChoiceMode::Weight => {
                                let total: f64 = options.iter().map(|o| o.weight).sum();
                                let mut n = self.rng.borrow_mut().f64() * total;
                                options.iter().position(|o| {
                                    if n < o.weight {
                                        true
                                    } else {
                                        n -= o.weight;
                                        false
                                    }
                                })
                            }
                            ChoiceMode::Switch => {
                                let value =
                                    value.as_ref().map(|s| self.render(s)).unwrap_or_default();
                                let value = value.trim();
                                let index = if value.is_empty() {
                                    Some(0)
                                } else if value.bytes().all(|b| b.is_ascii_digit()) {
                                    value.parse::<i32>().ok().map(|i| i as usize)
                                } else {
                                    None
                                };
                                match index {
                                    Some(i) => Some(if i < options.len() { i } else { 0 }),
                                    None => options
                                        .iter()
                                        .position(|o| {
                                            o.when.as_ref().is_some_and(|s| self.render(s) == value)
                                        })
                                        .or_else(|| options.iter().rposition(|o| o.default)),
                                }
                            }
                            ChoiceMode::Value => {
                                let value =
                                    value.as_ref().map(|s| self.render(s)).unwrap_or_default();
                                options
                                    .iter()
                                    .position(|o| {
                                        o.when.as_ref().is_some_and(|s| self.render(s) == value)
                                    })
                                    .or_else(|| options.iter().position(|o| o.default))
                            }
                        };
                        if let Some(i) = selected {
                            self.run(&options[i].steps, tx).await?;
                        }
                    }
                    Node::TimeBox { duration, steps } => {
                        let deadline = tokio::time::Instant::now() + *duration;
                        while tokio::time::Instant::now() < deadline {
                            // A pass that finishes on its first poll never waited (no request,
                            // no pause: say an `if` that was false). Rerunning it at once would
                            // spin a core until the deadline, so such a pass waits 1 ms.
                            let mut pass = std::pin::pin!(tokio::time::timeout_at(deadline, self.run(steps, tx)));
                            let first = std::future::poll_fn(|cx| std::task::Poll::Ready(pass.as_mut().poll(cx))).await;
                            let (result, waited) = match first {
                                std::task::Poll::Ready(result) => (result, false),
                                std::task::Poll::Pending => (pass.await, true),
                            };
                            match result {
                                Err(_) | Ok(Err(Abort::BreakLoop)) => break,
                                Ok(Ok(())) | Ok(Err(Abort::ContinueLoop)) => {}
                                Ok(Err(abort)) => return Err(abort),
                            }
                            if waited {
                                tokio::task::yield_now().await;
                            } else {
                                tokio::time::sleep_until(deadline.min(tokio::time::Instant::now() + Duration::from_millis(1))).await;
                            }
                        }
                    }
                    Node::Stop(s) => {
                        return Err(match s {
                            bt_plan::model::Stop::Iteration => Abort::NextIteration,
                            bt_plan::model::Stop::User => Abort::StopUser,
                            bt_plan::model::Stop::Test => Abort::StopTest,
                            bt_plan::model::Stop::Loop => Abort::BreakLoop,
                            bt_plan::model::Stop::Next => Abort::ContinueLoop,
                        });
                    }
                    Node::Sample {
                        name,
                        script,
                        source_path,
                    } => {
                        let start = Instant::now();
                        let outcome = RefCell::new(crate::script::Outcome::new(self.render(name), true));
                        let result = self.script_with(*script, None, None, Some(&outcome));
                        let ended = Instant::now();
                        let outcome = outcome.into_inner();
                        // `result.ignore()`: the sample is not recorded, as JMeter's
                        // SampleResult.setIgnore().
                        if !outcome.ignored {
                            let ok = outcome.ok && result.is_ok();
                            let status = if result.is_ok() { outcome.status.unwrap_or(if ok { 200 } else { 500 }) } else { 500 };
                            let error = match result {
                                Err(error) => Some(error),
                                Ok(_) if !ok => Some(outcome.message.clone().unwrap_or_else(|| "the script set result.ok = false".into())),
                                Ok(_) => None,
                            };
                            let elapsed = outcome.ended.unwrap_or(ended).saturating_duration_since(outcome.started.unwrap_or(start));
                            self.synthetic(&outcome.name, source_path, status, outcome.body.as_deref(), elapsed, error.as_deref(), tx)?;
                        }
                    }
                    Node::Dummy {
                        name,
                        status,
                        body,
                        latency,
                        source_path,
                    } => {
                        let name = self.render(name);
                        let body = self.render(body);
                        let start = Instant::now();
                        if !latency.is_zero() {
                            tokio::time::sleep(*latency).await;
                        }
                        self.synthetic(
                            &name,
                            source_path,
                            *status,
                            Some(&body),
                            start.elapsed(),
                            (*status >= 400).then_some("dummy failure status"),
                            tx,
                        )?;
                    }
                    Node::Request(request) => {
                        if let Some(limit) = &self.max_rate {
                            self.throttle(limit).await;
                        }
                        self.request(request, tx).await?
                    }
                    Node::Throttle(limit) => self.throttle(limit).await,
                    Node::Transaction {
                        name,
                        steps,
                        source_path,
                        delay,
                        pacing,
                    } => {
                        let cycle_started = Instant::now();
                        if let Some(delay) = delay {
                            self.pause(delay, Duration::ZERO, tx).await?;
                        }
                        let inner = Tx {
                            started: Instant::now(),
                            id: format!("{:016x}", fastrand::u64(..)),
                            name: self.render(name),
                            failed: Cell::new(false),
                            sent: Cell::new(0),
                            received: Cell::new(0),
                        };
                        let result = self.run(steps, Some(&inner)).await;
                        self.recorder.borrow_mut().record(&Sample { transaction_id: Some(&inner.id), transaction_started: Some(inner.started),
                            response_stats: None,
                            source_path: Some(source_path),
                            kind: Kind::Transaction,
                            name: &inner.name,
                            parent: None,
                            detail: None,
                            ok: !inner.failed.get(),
                            elapsed: inner.started.elapsed(),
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
                            outer
                                .received
                                .set(outer.received.get() + inner.received.get());
                        }
                        result?;
                        if let Some(pacing) = pacing {
                            self.pause(pacing, cycle_started.elapsed(), tx).await?;
                        }
                    }
                    Node::Parallel { max, steps } => {
                        let branches = steps
                            .iter()
                            .map(|step| self.run(std::slice::from_ref(step), tx));
                        let results: Vec<Result<(), Abort>> = futures_util::stream::iter(branches)
                            .buffer_unordered(*max)
                            .collect()
                            .await;
                        let abort =
                            results
                                .into_iter()
                                .filter_map(Result::err)
                                .max_by_key(|a| match a {
                                    Abort::StopTest => 6,
                                    Abort::StopUser => 5,
                                    Abort::NextIteration => 4,
                                    Abort::FailedAttempt => 3,
                                    Abort::BreakLoop => 2,
                                    Abort::ContinueLoop => 1,
                                });
                        if let Some(abort) = abort {
                            return Err(abort);
                        }
                    }
                    Node::Repeat {
                        count,
                        index,
                        steps,
                    } => {
                        let times = match count {
                            Count::Fixed(n) => *n,
                            Count::Dynamic(tpl) => self.render(tpl).trim().parse().unwrap_or(0),
                        };
                        for i in 0..times {
                            if i.is_multiple_of(256) {
                                tokio::task::yield_now().await;
                            }
                            if let Some(slot) = index {
                                self.set(*slot, i.to_string());
                            }
                            match self.run(steps, tx).await {
                                Err(Abort::BreakLoop) => break,
                                Ok(()) | Err(Abort::ContinueLoop) => {}
                                Err(abort) => return Err(abort),
                            }
                        }
                    }
                    Node::ForEach { items, slot, steps } => {
                        let values: Vec<String> = match items {
                            Items::Variable(source) => {
                                let vars = self.vars.borrow();
                                let lists = self.lists.borrow();
                                match (vars[*source].as_deref(), lists.get(source)) {
                                    // Still the value a `which: all` extractor wrote: its
                                    // matches, whole, even those holding a newline.
                                    (Some(value), Some(list)) if list.join("\n") == value => list.clone(),
                                    (Some(value), _) => value.lines().map(str::to_owned).collect(),
                                    (None, _) => Vec::new(),
                                }
                            }
                            Items::List(list) => list.iter().map(|tpl| self.render(tpl)).collect(),
                        };
                        for value in values {
                            self.set(*slot, value);
                            match self.run(steps, tx).await {
                                Err(Abort::BreakLoop) => break,
                                Ok(()) | Err(Abort::ContinueLoop) => {}
                                Err(abort) => return Err(abort),
                            }
                        }
                    }
                    Node::Think(delay) => self.pause(delay, Duration::ZERO, tx).await?,
                    Node::Csv(source) => self.csv(source)?,
                    Node::Counter(source) => self.counter(source)?,
                    Node::Random(source) => self.random(source),
                    Node::Set(pairs) => {
                        for (slot, tpl) in pairs {
                            let value = self.render(tpl);
                            self.set(*slot, value);
                        }
                    }
                    Node::JsFlow(flow) => self.js_flow(flow, tx).await?,
                    Node::Script(id) => {
                        if let Err(error) = self.script(*id, None, None) {
                            self.script_failed(*id, &error, tx)?;
                        }
                    }
                    Node::If {
                        condition,
                        then,
                        otherwise,
                    } => match self.condition(condition) {
                        Ok(true) => self.run(then, tx).await?,
                        Ok(false) => self.run(otherwise, tx).await?,
                        Err(error) => self.condition_failed(condition, &error, tx)?,
                    },
                    Node::While {
                        condition,
                        max,
                        steps,
                    } => {
                        for i in 0..*max {
                            if i.is_multiple_of(256) {
                                tokio::task::yield_now().await;
                            }
                            match self.condition(condition) {
                                Ok(true) => match self.run(steps, tx).await {
                                    Err(Abort::BreakLoop) => break,
                                    Ok(()) | Err(Abort::ContinueLoop) => {}
                                    Err(abort) => return Err(abort),
                                },
                                Ok(false) => break,
                                Err(error) => {
                                    self.condition_failed(condition, &error, tx)?;
                                    break;
                                }
                            }
                        }
                    }
                }
                // `stop.iteration()`, `stop.user()` or `stop.test()` in a script of that step.
                if let Some(abort) = self.script_stop() {
                    return Err(abort);
                }
            }
            Ok(())
        })
    }
}

//! The reporter thread: progress lines, the Studio's ticks and the user counts for the store.

use super::*;
use bt_sink::Users;

/// What the reporter thread reads and how it reports.
pub(super) struct Reporter {
    pub(super) progress: Arc<Progress>,
    /// The sinks that count users, when one does.
    pub(super) users_to: Option<Arc<Vec<(Role, Box<dyn RunSink>)>>>,
    pub(super) live_receiver: std::sync::mpsc::Receiver<LiveWindow>,
    pub(super) signals: std::sync::mpsc::Receiver<Report>,
    pub(super) events: bool,
    pub(super) final_tick: bool,
    pub(super) range_details: bool,
    pub(super) precision: MetricsPrecision,
    pub(super) run_started: Instant,
}

impl Reporter {
    /// Starts the thread. It returns the histograms it accumulated for the final summary.
    pub(super) fn spawn(self) -> std::thread::JoinHandle<SeriesEntries> {
        let Reporter {
            progress,
            users_to,
            live_receiver,
            signals,
            events,
            final_tick,
            range_details,
            precision,
            run_started,
        } = self;
        std::thread::spawn(move || {
            let mut last = crate::metrics::RequestTotals::default();
            let mut last_report = run_started;
            let mut ticks = 0u64;
            let send_users = |users: Users| {
                if let Some(sinks) = &users_to {
                    for (_, sink) in sinks.iter() {
                        sink.users(users);
                    }
                }
            };
            let report_users = |progress: &Progress| {
                if users_to.is_some() {
                    // Both clocks are read under the peak's lock, so rows leave in time order.
                    let (peak, now) = {
                        let mut pending = progress
                            .pending_peak
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        (pending.take(), std::time::SystemTime::now())
                    };
                    let current = progress.users.load(Ordering::Relaxed) as i32;
                    // A peak the regular row already shows needs no row of its own.
                    if let Some((at, active, started, finished)) =
                        peak.filter(|peak| peak.1 > current)
                    {
                        send_users(Users {
                            at,
                            active,
                            started,
                            finished,
                        });
                    }
                    send_users(Users {
                        at: now,
                        active: current,
                        started: progress.users_started.load(Ordering::Relaxed) as i32,
                        finished: progress.users_finished.load(Ordering::Relaxed) as i32,
                    });
                }
            };
            // The same accumulated histograms serve live percentiles and the final summary.
            let mut cumulative = SeriesEntries::new();
            let mut report_tick = |finished: bool, first_request: bool| {
                // Join what every worker saw in the last second.
                let mut joined: std::collections::HashMap<SeriesKey, Window> = Default::default();
                let mut interval = SeriesEntries::new();
                let mut errors = Vec::new();
                while let Ok((window, failures, entries)) = live_receiver.try_recv() {
                    merge_series(
                        if range_details {
                            &mut interval
                        } else {
                            &mut cumulative
                        },
                        entries,
                    );
                    errors.extend(failures);
                    for (key, value) in window {
                        let entry = joined.entry(key).or_default();
                        entry.points.extend(value.points);
                        entry.min_us = if entry.count == 0 {
                            value.min_us
                        } else {
                            entry.min_us.min(value.min_us)
                        };
                        entry.count += value.count;
                        entry.errors += value.errors;
                        entry.total_us += value.total_us;
                        entry.max_us = entry.max_us.max(value.max_us);
                    }
                }
                // Studio can merge these sparse interval histograms for an arbitrary zoom.
                let mut bins: std::collections::HashMap<_, _> = interval
                    .iter()
                    .map(|(key, stats)| (key.clone(), stats.latency_bins()))
                    .collect();
                merge_series(&mut cumulative, interval);
                let users = progress.users.load(Ordering::Relaxed);
                if first_request && joined.is_empty() {
                    return;
                }
                errors.sort_by_key(|e| std::cmp::Reverse(e["endMs"].as_u64()));
                errors.truncate(20);
                let rows: Vec<serde_json::Value> = joined
                    .into_iter()
                    .map(|(key, mut w)| {
                        let (kind, name, parent) = &key;
                        let stats = cumulative.get(&key);
                        let points = w.points.make_contiguous();
                        points.sort_by_key(|p| p.0);
                        let mut row = serde_json::json!({
                            "points": &points[points.len().saturating_sub(128)..],
                            "kind": kind.as_str(),
                            "name": name,
                            "parent": parent,
                            "count": w.count,
                            "errors": w.errors,
                            "avgMs": w.total_us as f64 / w.count.max(1) as f64 / 1000.0,
                            "minMs": w.min_us as f64 / 1000.0,
                            "maxMs": w.max_us as f64 / 1000.0,
                            "p50Ms": stats.map(|s| s.percentile_ms(0.50)),
                            "p95Ms": stats.map(|s| s.percentile_ms(0.95)),
                            "p99Ms": stats.map(|s| s.percentile_ms(0.99)),
                        });
                        if let Some(values) = bins.remove(&key) {
                            row["latencyBins"] = serde_json::json!(values);
                        }
                        row
                    })
                    .collect();
                println!(
                    "{}",
                    serde_json::json!({
                        "type": "tick",
                        "metricsPrecision": precision,
                        "finished": finished,
                        "recentErrors": errors,
                        "seconds": run_started.elapsed().as_secs_f64(),
                        "users": users,
                        "droppedArrivals": progress.dropped_arrivals.load(Ordering::Relaxed),
                        "requests": progress.requests.load(Ordering::Relaxed),
                        "errors": progress.errors.load(Ordering::Relaxed),
                        "rows": rows,
                    })
                );
            };
            let period = Duration::from_millis(200);
            let mut next_tick = Instant::now() + period;
            let mut next_ui =
                (events && !range_details).then(|| Instant::now() + Duration::from_secs(1));
            loop {
                let wake = next_ui.map_or(next_tick, |ui| ui.min(next_tick));
                match signals.recv_timeout(wake.saturating_duration_since(Instant::now())) {
                    Ok(Report::FirstUser { instant, at }) => {
                        send_users(Users {
                            at,
                            active: 1,
                            started: 1,
                            finished: 0,
                        });
                        if final_tick {
                            println!(
                                "{}",
                                serde_json::json!({
                                    "type":"tick", "startup":range_details, "finished":false, "metricsPrecision":precision,
                                    "seconds":instant.duration_since(run_started).as_secs_f64(),
                                    "users":1, "requests":0, "errors":0, "rows":[], "droppedArrivals":0, "recentErrors":[],
                                })
                            );
                        }
                        if range_details {
                            next_ui = Some(instant + Duration::from_secs(1));
                        }
                        continue;
                    }
                    Ok(Report::FirstRequest) => {
                        report_tick(false, true);
                        continue;
                    }
                    Ok(Report::Finished) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        break;
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                }
                let now = Instant::now();
                if let Some(ui) = next_ui
                    && now >= ui
                {
                    report_tick(false, false);
                    next_ui = Some(now + Duration::from_secs(1));
                }
                if now < next_tick {
                    continue;
                }
                next_tick = now + period;
                ticks += 1;
                if ticks.is_multiple_of(5) {
                    report_users(&progress);
                }
                if ticks.is_multiple_of(25)
                    && let Some(workers) = &progress.text_workers
                {
                    let mut total = crate::metrics::RequestTotals::default();
                    for worker in workers.lock().unwrap().iter() {
                        let worker = worker.lock().unwrap();
                        total.count += worker.count;
                        total.elapsed += worker.elapsed;
                        total.errors += worker.errors;
                    }
                    let count = total.count - last.count;
                    let rps = count as f64 / (now - last_report).as_secs_f64();
                    let avg = if count == 0 {
                        "—".to_owned()
                    } else {
                        format!(
                            "{:.1}",
                            (total.elapsed - last.elapsed).as_secs_f64() * 1000.0 / count as f64
                        )
                    };
                    let errors = total.errors - last.errors;
                    let percent = 100.0 * total.errors as f64 / total.count.max(1) as f64;
                    let seconds = (now - run_started).as_secs();
                    let elapsed = format!("{:02}:{:02}", seconds / 60, seconds % 60);
                    if ticks == 25 {
                        crate::run_log::stderr(format_args!(
                            "{:<19}  {:>7}  {:>7}  {:>11}  {:>10}  {:>10}  Total errors (%)",
                            "Timestamp (local)",
                            "Elapsed",
                            "Users",
                            "Avg RT (ms)",
                            "Cur RPS",
                            "Cur errors"
                        ));
                    }
                    crate::run_log::stderr(format_args!(
                        "{}  {elapsed:>7}  {:>7}  {avg:>11}  {rps:>10.1}  {errors:>10}  {} ({percent:.2}%)",
                        chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
                        progress.users.load(Ordering::Relaxed),
                        total.errors
                    ));
                    last = total;
                    last_report = now;
                }
            }
            // Flush the workers' partial interval, including runs shorter than one second.
            if final_tick {
                report_tick(true, false);
            }
            // One last count, so the store sees the users end.
            report_users(&progress);
            cumulative
        })
    }
}

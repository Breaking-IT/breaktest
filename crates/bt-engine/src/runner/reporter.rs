//! The reporter thread: progress lines, the Studio's ticks and the user counts for the store.

mod host_cpu;

use super::browser_processes;
use super::*;
use bt_live::eprintln;
use bt_sink::Users;

use std::collections::BTreeMap;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

/// The browsers of a run, as the resource samples see them.
pub(super) enum Browsers {
    /// No browser flow.
    None,
    /// `--browser-endpoint`: the browsers run elsewhere and are not measured.
    External,
    /// Started by bt: the launchers' process ids.
    Managed(Vec<u32>),
}

impl Browsers {
    /// What a tick says about the browsers' resources, when the run has browsers.
    fn state(&self) -> Option<&'static str> {
        match self {
            Browsers::None => None,
            Browsers::External => Some("external"),
            Browsers::Managed(_) => Some("measured"),
        }
    }
}

struct ProcessSampler {
    host: host_cpu::Sampler,
    system: System,
    pids: Vec<Pid>,
    previous: BTreeMap<Pid, (Instant, u64)>,
    /// The browsers bt started: only then is the system's process table read.
    browsers: Option<(browser_processes::Tree, browser_processes::System)>,
}

impl ProcessSampler {
    fn new(browsers: &Browsers) -> Option<Self> {
        let mut pids = vec![Pid::from_u32(std::process::id())];
        if let Some(pid) = std::env::var("BT_CONTROLLER_PID")
            .ok()
            .and_then(|v| v.parse().ok())
        {
            pids.push(Pid::from_u32(pid));
        }
        let mut sampler = Self {
            host: host_cpu::Sampler::default(),
            system: System::new().ok()?,
            pids,
            previous: BTreeMap::new(),
            browsers: match browsers {
                Browsers::Managed(launchers) => browser_processes::system()
                    .map(|table| (browser_processes::Tree::new(launchers.clone()), table)),
                _ => None,
            },
        };
        sampler.sample(|_, _, _| {});
        Some(sampler)
    }

    fn sample(&mut self, mut emit: impl FnMut(&'static str, f64, &'static str)) {
        if let Some((total, user, system)) = self.host.sample() {
            emit("host_cpu_percent", total, "%");
            emit("host_user_cpu_percent", user, "%");
            emit("host_system_cpu_percent", system, "%");
        }
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&self.pids),
            true,
            ProcessRefreshKind::nothing()
                .with_cpu()
                .with_memory()
                .without_tasks(),
        );
        let now = Instant::now();
        for (&pid, (cpu, memory)) in self.pids.iter().zip([
            ("generator_cpu_percent", "generator_rss_bytes"),
            ("controller_cpu_percent", "controller_rss_bytes"),
        ]) {
            let Some(process) = self.system.process(pid) else {
                continue;
            };
            emit(memory, process.memory() as f64, "bytes");
            let total = process.accumulated_cpu_time();
            if let Some((at, last)) = self.previous.insert(pid, (now, total)) {
                let seconds = now.duration_since(at).as_secs_f64();
                if seconds > 0.0 && total >= last {
                    emit(cpu, (total - last) as f64 / (10.0 * seconds), "%");
                }
            }
        }
        if let Some((tree, table)) = &mut self.browsers
            && let Some(sample) = tree.sample(table, now)
        {
            emit(browser_processes::MEMORY, sample.memory as f64, "bytes");
            emit("browser_processes", sample.processes as f64, "count");
            if let Some(cpu) = sample.cpu_percent {
                emit("browser_cpu_percent", cpu, "%");
            }
        }
    }
}

/// Keep at most one window from each worker here. An early worker's next
/// window stays on its own channel until every worker has closed this one.
pub(super) struct StudioReceiver {
    start: Arc<OnceLock<u64>>,
    receiver: std::sync::mpsc::Receiver<(u64, LiveWindow)>,
    through: u64,
    pending: Option<LiveWindow>,
}

impl StudioReceiver {
    pub(super) fn new(
        receiver: std::sync::mpsc::Receiver<(u64, LiveWindow)>,
        start: Arc<OnceLock<u64>>,
    ) -> Self {
        Self {
            start,
            receiver,
            through: 0,
            pending: None,
        }
    }

    fn ready(&mut self, second: u64) -> bool {
        use std::sync::mpsc::TryRecvError;
        if self.start.get().is_none_or(|start| second <= *start) {
            return true;
        }
        if self.through < second {
            match self.receiver.try_recv() {
                Ok((through, window)) => {
                    self.through = through;
                    self.pending = Some(window);
                }
                Err(TryRecvError::Disconnected) => self.through = u64::MAX,
                Err(TryRecvError::Empty) => return false,
            }
        }
        true
    }
}

/// A progress row for people, which a follower's charts show better.
fn console_row(row: std::fmt::Arguments<'_>) {
    crate::run_log::record(row);
    eprintln!("{row}");
}

/// What the reporter thread reads and how it reports.
pub(super) struct Reporter {
    pub(super) text_period: Duration,
    pub(super) progress: Arc<Progress>,
    /// The sinks that count users, when one does.
    pub(super) users_to: Option<Arc<Vec<(Role, Box<dyn RunSink>)>>>,
    pub(super) studio_receivers: Vec<StudioReceiver>,
    pub(super) live_receiver: std::sync::mpsc::Receiver<LiveWindow>,
    pub(super) signals: std::sync::mpsc::Receiver<Report>,
    pub(super) events: bool,
    pub(super) final_tick: bool,
    pub(super) distributed: bool,
    pub(super) range_details: bool,
    pub(super) precision: MetricsPrecision,
    pub(super) run_started: Instant,
    pub(super) browsers: Browsers,
}

impl Reporter {
    /// Starts the thread. It returns the histograms it accumulated for the final summary.
    pub(super) fn spawn(self) -> std::thread::JoinHandle<SeriesEntries> {
        let Reporter {
            text_period,
            progress,
            users_to,
            live_receiver,
            mut studio_receivers,
            signals,
            events,
            final_tick,
            distributed,
            range_details,
            precision,
            run_started,
            browsers,
        } = self;
        std::thread::spawn(move || {
            let mut last = crate::metrics::RequestTotals::default();
            let mut last_report = run_started;
            let send_users = |users: Users| {
                if let Some(sinks) = &users_to {
                    for (_, sink) in sinks.iter() {
                        sink.users(users);
                    }
                }
            };
            let report_users = |finished| {
                if let Some(samples) = &progress.user_samples {
                    let mut samples = samples.lock().unwrap_or_else(|e| e.into_inner());
                    let (next, rows) = samples.drain(Instant::now(), finished);
                    drop(samples);
                    for row in rows {
                        send_users(row);
                    }
                    next
                } else {
                    Instant::now() + Duration::from_secs(1)
                }
            };
            // The same accumulated histograms serve live percentiles and the final summary.
            let mut cumulative = SeriesEntries::new();
            let mut sampler = (users_to.is_some() || final_tick)
                .then(|| ProcessSampler::new(&browsers))
                .flatten();
            let browser_state = browsers.state();
            let logical_cpus = std::thread::available_parallelism().ok().map(usize::from);
            let mut previous_sample = run_started;
            let mut sample_resources = |sent: u64, received: u64| {
                let mut values = BTreeMap::new();
                let at = std::time::SystemTime::now();
                let mut record = |name, value, unit| {
                    values.insert(name, value);
                    if let Some(sinks) = &users_to {
                        for (_, sink) in sinks.iter() {
                            sink.resource(at, name, value, unit);
                        }
                    }
                };
                if let Some(sampler) = &mut sampler {
                    sampler.sample(&mut record);
                }
                if distributed {
                    let now = Instant::now();
                    let interval = now.duration_since(previous_sample).as_secs_f64();
                    previous_sample = now;
                    if interval > 0. {
                        record(
                            "generator_sent_bytes_per_second",
                            sent as f64 / interval,
                            "B/s",
                        );
                        record(
                            "generator_received_bytes_per_second",
                            received as f64 / interval,
                            "B/s",
                        );
                    }
                }
                values
            };
            let mut sent_first = false;
            let (mut requests, mut failures_seen) = (0u64, 0u64);
            let mut report_tick = |finished: bool, first_request: bool, second: Option<u64>| {
                if let Some(second) = second
                    && !studio_receivers
                        .iter_mut()
                        .all(|worker| worker.ready(second))
                {
                    return false;
                }
                // Each engine thread can announce its first request. Only
                // flush one early interval per generator, then use the timer.
                if distributed && first_request && sent_first {
                    return true;
                }
                // Join what every worker saw in the last second.
                let mut joined: std::collections::HashMap<SeriesKey, Window> = Default::default();
                let mut interval = SeriesEntries::new();
                let mut errors = Vec::new();
                let mut error_types = BTreeMap::<String, u64>::new();
                let (mut sent, mut received) = (0u64, 0u64);
                let studio = studio_receivers.iter_mut().flat_map(|worker| {
                    worker.pending.take().into_iter().chain(
                        worker
                            .receiver
                            .try_iter()
                            .take(if finished { usize::MAX } else { 0 })
                            .map(|(_, window)| window),
                    )
                });
                for (window, failures, entries) in live_receiver.try_iter().chain(studio) {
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
                        // Current atomics may already include the next interval
                        // on faster workers. Keep Studio totals with their rows.
                        if key.0 == bt_sink::Kind::Request {
                            requests += value.count;
                        }
                        if key.0 != bt_sink::Kind::Transaction {
                            failures_seen += value.errors;
                        }
                        let entry = joined.entry(key).or_default();
                        sent += value.sent;
                        received += value.received;
                        for (label, n) in value.error_types {
                            *error_types.entry(label).or_default() += n;
                        }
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
                    return true;
                }
                sent_first |= !joined.is_empty();
                let resources = sample_resources(sent, received);
                if !events {
                    return true;
                }
                errors.sort_by_key(|e| std::cmp::Reverse(e["endMs"].as_u64()));
                errors.truncate(20);
                let rows: Vec<serde_json::Value> = joined
                    .into_iter()
                    .map(|(key, mut w)| {
                        let (kind, name, parent) = &key;
                        if *kind == bt_sink::Kind::Message {
                            return serde_json::json!({"kind":"message","name":name,"parent":parent,"count":w.count,"errors":0});
                        }
                        let [p50, p95, p99] = cumulative
                            .get(&key)
                            .map(|s| s.reported_percentiles())
                            .unwrap_or_default();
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
                            "p50Ms": p50,
                            "p95Ms": p95,
                            "p99Ms": p99,
                        });
                        if let Some(values) = bins.remove(&key) {
                            row["latencyBins"] = serde_json::json!(values);
                        }
                        row
                    })
                    .collect();
                let mut tick = serde_json::json!({
                        "type": "tick",
                        "metricsPrecision": precision,
                        "finished": finished,
                        "recentErrors": errors,
                        "resources": resources,
                        "logicalCpus": logical_cpus,
                        "errorTypes": error_types,
                        "sentBytes": sent,
                        "receivedBytes": received,
                        "seconds": second.and_then(|n| progress.first_user.get().map(|first|
                            first.duration_since(run_started).as_secs_f64() + n as f64))
                            .unwrap_or_else(|| run_started.elapsed().as_secs_f64()),
                        "users": users,
                        "droppedArrivals": progress.dropped_arrivals.load(Ordering::Relaxed),
                        "requests": if range_details { requests } else { progress.requests.load(Ordering::Relaxed) },
                        "errors": if range_details { failures_seen } else { progress.errors.load(Ordering::Relaxed) },
                        "rows": rows,
                });
                if let Some(state) = browser_state {
                    tick["browserResources"] = state.into();
                }
                bt_live::event(&tick);
                true
            };
            let mut next_text = progress
                .text_workers
                .as_ref()
                .and_then(|_| run_started.checked_add(text_period));
            let mut next_users = report_users(false);
            let mut studio_second = 1;
            let mut next_ui = ((events || users_to.is_some()) && !range_details && !distributed)
                .then(|| Instant::now() + Duration::from_secs(1));
            loop {
                let wake = next_ui
                    .into_iter()
                    .chain(next_text)
                    .fold(next_users, Instant::min);
                match signals.recv_timeout(wake.saturating_duration_since(Instant::now())) {
                    Ok(Report::GeneratorStarted { instant }) => {
                        report_tick(false, false, None);
                        next_ui = Some(instant + Duration::from_secs(1));
                        continue;
                    }
                    Ok(Report::FirstUser { instant }) => {
                        next_users = report_users(false);
                        if final_tick {
                            bt_live::event(&serde_json::json!({
                                "type":"tick", "startup":range_details, "finished":false, "metricsPrecision":precision,
                                "seconds":instant.duration_since(run_started).as_secs_f64(),
                                "users":1, "requests":0, "errors":0, "rows":[], "droppedArrivals":0, "recentErrors":[],
                            }));
                        }
                        if range_details && !distributed {
                            next_ui = Some(instant + Duration::from_secs(1));
                        }
                        continue;
                    }
                    Ok(Report::FirstRequest) => {
                        report_tick(false, true, None);
                        continue;
                    }
                    Ok(Report::Finished) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        break;
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                }
                let now = Instant::now();
                if now >= next_users {
                    next_users = report_users(false);
                }
                if let Some(ui) = next_ui
                    && now >= ui
                {
                    if range_details {
                        if report_tick(false, false, Some(studio_second)) {
                            studio_second += 1;
                            next_ui = progress
                                .first_user
                                .get()
                                .map(|first| *first + Duration::from_secs(studio_second));
                        } else {
                            // Wait for late workers without blocking stop or user sampling.
                            next_ui = Some(now + SCATTER_PERIOD);
                        }
                    } else {
                        report_tick(false, false, None);
                        // Do not accumulate scheduler jitter across a long distributed run.
                        let period = Duration::from_secs(1);
                        next_ui = Some(if distributed && now < ui + period {
                            ui + period
                        } else {
                            now + period
                        });
                    }
                }
                if next_text.is_some_and(|deadline| now >= deadline)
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
                    if last_report == run_started {
                        console_row(format_args!(
                            "{:<19}  {:>7}  {:>7}  {:>11}  {:>10}  {:>10}  Total errors (%)",
                            "Timestamp (local)",
                            "Elapsed",
                            "Users",
                            "Avg RT (ms)",
                            "Cur RPS",
                            "Cur errors"
                        ));
                    }
                    console_row(format_args!(
                        "{}  {elapsed:>7}  {:>7}  {avg:>11}  {rps:>10.1}  {errors:>10}  {} ({percent:.2}%)",
                        chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
                        progress.users.load(Ordering::Relaxed),
                        total.errors
                    ));
                    last = total;
                    last_report = now;
                    next_text = now.checked_add(text_period);
                }
            }
            report_users(true);
            // Flush the workers' partial interval, including runs shorter than one second.
            if final_tick || users_to.is_some() {
                if range_details && let Some(first) = progress.first_user.get() {
                    let elapsed = first.elapsed().as_secs();
                    while studio_second <= elapsed && report_tick(false, false, Some(studio_second))
                    {
                        studio_second += 1;
                    }
                }
                report_tick(true, false, None);
            }
            cumulative
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_worker_cannot_mix_two_reports_or_cause_a_false_empty_interval() {
        let (a, rx) = std::sync::mpsc::channel();
        let mut fast = StudioReceiver::new(rx, Arc::new(OnceLock::from(0)));
        let (b, rx) = std::sync::mpsc::channel();
        let mut slow = StudioReceiver::new(rx, Arc::new(OnceLock::from(0)));
        let window = |n: u64| {
            let mut rows = indexmap::IndexMap::new();
            rows.insert(
                (bt_sink::Kind::Custom, "Timing".to_string(), None),
                Window {
                    count: n,
                    ..Default::default()
                },
            );
            (rows, Default::default(), Default::default())
        };
        a.send((1, window(10))).unwrap();
        a.send((2, window(20))).unwrap();
        assert!(fast.ready(1));
        assert!(!slow.ready(1));
        b.send((1, window(4))).unwrap();
        b.send((2, window(8))).unwrap();
        for (second, expected) in [(1, 14), (2, 28)] {
            assert!(fast.ready(second) && slow.ready(second));
            let total: u64 = [&mut fast, &mut slow]
                .into_iter()
                .map(|w| w.pending.take().unwrap().0.values().next().unwrap().count)
                .sum();
            assert_eq!(total, expected);
        }
        drop(b);
        assert!(slow.ready(3));
        assert!(slow.pending.is_none());
    }

    /// The names one sample emits.
    fn emitted(sampler: &mut ProcessSampler) -> Vec<&'static str> {
        let mut names = Vec::new();
        sampler.sample(|name, _, _| names.push(name));
        names
    }

    #[test]
    fn only_browsers_bt_started_are_measured() {
        // Without a browser, or with one elsewhere, no process table is read at all.
        for browsers in [Browsers::None, Browsers::External] {
            let mut sampler = ProcessSampler::new(&browsers).unwrap();
            assert!(sampler.browsers.is_none());
            std::thread::sleep(Duration::from_millis(20));
            let names = emitted(&mut sampler);
            assert!(names.contains(&"generator_cpu_percent"), "{names:?}");
            assert!(
                !names.iter().any(|n| n.starts_with("browser_")),
                "{names:?}"
            );
        }
        assert_eq!(Browsers::None.state(), None);
        assert_eq!(Browsers::External.state(), Some("external"));
        // A launcher (here: this test process) and its children are.
        let mut sampler =
            ProcessSampler::new(&Browsers::Managed(vec![std::process::id()])).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        let names = emitted(&mut sampler);
        for name in [
            "browser_cpu_percent",
            browser_processes::MEMORY,
            "browser_processes",
        ] {
            assert!(names.contains(&name), "{names:?}");
        }
        assert_eq!(Browsers::Managed(Vec::new()).state(), Some("measured"));
    }
}

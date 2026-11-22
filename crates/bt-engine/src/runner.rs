//! Runs a test: one single-threaded async runtime per worker thread, every virtual user an
//! async task pinned to one worker.

use crate::error::EngineError;
use crate::exec::{Abort, User};
use crate::http::{Client, Dns, Tls, Versions};
use crate::metrics::{Progress, Recorder, SeriesEntries, SeriesKey, Summary, Window, merge_series};
use crate::program::{LoadTest, OnError, Program, Shape, Workload};
use bt_plan::model::{HttpVersion, MetricsPrecision};
use bt_sink::{Handover, Role, RunInfo, RunSink, Sink, Users, Wants, WorkerSink};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// How to run a test. Start from [`Options::new`] (or `Default`) and set what differs;
/// every field defaults to off or absent.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct Options {
    /// Test to run. A load run needs one; a validation run without one runs every flow.
    pub test: Option<String>,
    /// Worker threads; one per core when absent.
    pub workers: Option<usize>,
    /// Accept any TLS certificate.
    pub insecure: bool,
    /// Run test flows, or all flows in a plan without tests, once with one user.
    pub validate: bool,
    /// No progress lines.
    pub quiet: bool,
    /// Where results go besides the summary: BreakTest DB, a CSV file. Database sinks are
    /// not started for validation runs.
    pub sinks: Vec<Arc<dyn Sink>>,
    /// Print what happens as JSON lines on standard output: one `tick` a second during a run,
    /// one `sample` per request during validation. For the Studio.
    pub events: bool,
    /// External stop: cancel validation immediately; drain in-flight load-test requests.
    pub stop: Option<Arc<AtomicBool>>,
    /// Also print what only the Studio shows: the clock a run started on, and per-range
    /// details in the final tick. Needs `events`.
    pub run_details: bool,
}

impl Options {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn test(mut self, name: impl Into<String>) -> Self {
        self.test = Some(name.into());
        self
    }
    pub fn workers(mut self, workers: usize) -> Self {
        self.workers = Some(workers);
        self
    }
    pub fn insecure(mut self, insecure: bool) -> Self {
        self.insecure = insecure;
        self
    }
    pub fn validate(mut self, validate: bool) -> Self {
        self.validate = validate;
        self
    }
    pub fn quiet(mut self, quiet: bool) -> Self {
        self.quiet = quiet;
        self
    }
    pub fn sink(mut self, sink: Arc<dyn Sink>) -> Self {
        self.sinks.push(sink);
        self
    }
    pub fn events(mut self, events: bool) -> Self {
        self.events = events;
        self
    }
    pub fn stop(mut self, stop: Arc<AtomicBool>) -> Self {
        self.stop = Some(stop);
        self
    }
    pub fn run_details(mut self, run_details: bool) -> Self {
        self.run_details = run_details;
        self
    }
}

/// What one worker thread has to start. Times count from the workload's start.
#[derive(Clone)]
enum Task {
    /// A closed-model user, starting `after`, leaving at the end of its iteration from `until`.
    User {
        workload: usize,
        after: Duration,
        until: Option<Duration>,
    },
    /// This worker's share of an open workload's arrivals: one in every `share`.
    Arrivals { workload: usize, share: u32 },
}

type LiveWindow = (
    std::collections::HashMap<SeriesKey, Window>,
    std::collections::VecDeque<serde_json::Value>,
    SeriesEntries,
);

fn publish_live(recorder: &mut Recorder, live: &std::sync::mpsc::Sender<LiveWindow>) {
    if let Some(window) = &mut recorder.window {
        let _ = live.send((
            std::mem::take(window),
            std::mem::take(&mut recorder.recent_errors),
            std::mem::take(&mut recorder.entries),
        ));
    }
}

pub(crate) enum Report {
    FirstUser {
        instant: Instant,
        at: std::time::SystemTime,
    },
    FirstRequest,
    Finished,
}

fn first_request_handover(
    recorder: &mut Recorder,
    live: Option<std::sync::mpsc::Sender<LiveWindow>>,
    report: std::sync::mpsc::Sender<Report>,
) {
    if recorder.sinks.is_empty() && live.is_none() {
        return;
    }
    recorder.on_first_request = Some(Box::new(move |recorder| {
        recorder.hand_over(Handover::FirstRequest);
        if let Some(live) = live {
            publish_live(recorder, &live);
            if !recorder.studio_details {
                let _ = report.send(Report::FirstRequest);
            }
        }
    }));
}

/// In a sequence: the next workload starts when every task of this one has ended.
struct Gate {
    tasks: usize,
    left: std::sync::atomic::AtomicUsize,
    ended: std::sync::OnceLock<Instant>,
    notify: tokio::sync::Notify,
}

// Let the reporter collect the first full second across workers, even if their
// regular handover timers start later. Raw points are only for the scatter stream.
async fn stream_studio(
    recorder: Rc<RefCell<Recorder>>,
    live: std::sync::mpsc::Sender<LiveWindow>,
    mut scatter: Option<ScatterSubscription>,
) {
    loop {
        tokio::time::sleep(Duration::from_millis(40)).await;
        let mut recorder = recorder.borrow_mut();
        recorder.flush_studio_points();
        if recorder
            .progress
            .first_user
            .get()
            .is_some_and(|first| first.elapsed() < Duration::from_secs(1))
            && recorder.window.as_ref().is_some_and(|w| !w.is_empty())
        {
            publish_live(&mut recorder, &live);
        }
        if let Some(subscription) = &mut scatter
            && subscription.has_changed().unwrap_or(false)
        {
            recorder.scatter = subscription.borrow_and_update().clone();
        }
    }
}

pub fn run(program: Arc<Program>, options: &Options) -> Result<Summary, EngineError> {
    run_selected(program, options, None, false)
}

pub fn run_selected(
    program: Arc<Program>,
    options: &Options,
    flow: Option<&str>,
    parallel: bool,
) -> Result<Summary, EngineError> {
    run_controlled(program, options, flow, parallel, None)
}

/// Interactive Studio sends the selected scatter series on the existing control pipe.
pub type ScatterSeries = (String, String, Option<String>);
pub type ScatterSubscription = tokio::sync::watch::Receiver<Option<ScatterSeries>>;
pub fn scatter_channel() -> (
    tokio::sync::watch::Sender<Option<ScatterSeries>>,
    ScatterSubscription,
) {
    tokio::sync::watch::channel(None)
}

pub fn run_controlled(
    program: Arc<Program>,
    options: &Options,
    flow: Option<&str>,
    parallel: bool,
    scatter: Option<ScatterSubscription>,
) -> Result<Summary, EngineError> {
    if let Some(id) = flow
        && !program.flows.contains_key(id)
    {
        return Err(EngineError::Plan(format!("flow `{id}` does not exist")));
    }
    // Flow-only plans are useful while authoring. Validation needs no load model,
    // and must not mutate the plan or silently ignore an explicit test name.
    let validation_test = (options.validate && options.test.is_none()).then(|| {
        Arc::new(LoadTest {
            thresholds: Vec::new(),
            duration: Duration::ZERO,
            profile: None,
            metrics_precision: MetricsPrecision::default(),
            setup: Vec::new(),
            teardown: Vec::new(),
            sequence: false,
            workloads: program
                .flows
                .keys()
                .filter(|id| flow.is_none_or(|f| f == id.as_str()))
                .map(|flow| Workload {
                    name: flow.clone(),
                    flow: flow.clone(),
                    shape: Shape::Closed {
                        users: Vec::new(),
                        loops: Some(1),
                        user_duration: None,
                        pacing: None,
                    },
                    new_user_each_iteration: false,
                    start_after: Duration::ZERO,
                    max_rate: None,
                })
                .collect(),
        })
    });
    let validation_name = String::from("validation");
    let known = || {
        program
            .tests
            .keys()
            .map(|k| format!("`{k}`"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let (test_name, test) = match &options.test {
        Some(name) => program.tests.get_key_value(name).ok_or_else(|| {
            EngineError::Plan(format!(
                "test `{name}` does not exist; defined: {}",
                known()
            ))
        })?,
        None if validation_test.is_some() => {
            (&validation_name, validation_test.as_deref().unwrap())
        }
        None if program.tests.is_empty() => {
            return Err(EngineError::Plan(
                "the plan has no tests; add one under `tests`, or validate its flows".into(),
            ));
        }
        None => {
            return Err(EngineError::Plan(format!(
                "pass --test to say which test to run; this plan has: {}",
                known()
            )));
        }
    };
    // Validation captures diagnostic timings, independent of a load test's storage precision.
    let precision = if options.validate {
        MetricsPrecision::Microseconds
    } else {
        test.metrics_precision
    };
    // A test's profile is compiled in: a program compiled for another test, or without
    // knowing the test, may hold another profile than this test's (its own, or the default).
    if !options.validate && program.compiled_for.is_some() {
        let profile = test.profile.as_ref().or(program.default_profile.as_ref());
        if profile != program.profile.as_ref() {
            let name = |profile: Option<&String>| {
                profile.map_or("no profile".to_owned(), |name| format!("profile `{name}`"))
            };
            return Err(EngineError::Plan(format!(
                "test `{test_name}` runs with {}, and the plan was compiled for {}; compile it for this test",
                name(profile),
                name(program.profile.as_ref())
            )));
        }
    }

    let workers = if options.validate {
        1
    } else {
        options
            .workers
            .unwrap_or_else(|| {
                std::thread::available_parallelism()
                    .map(usize::from)
                    .unwrap_or(1)
            })
            .max(1)
    };
    let mut plans: Vec<Vec<Task>> = vec![Vec::new(); workers];
    let mut next = 0;
    let mut seen_flows = Vec::new();
    let mut tasks_of = vec![0usize; test.workloads.len()];
    for (index, workload) in test.workloads.iter().enumerate() {
        if options.validate {
            if !seen_flows.contains(&&workload.flow) {
                seen_flows.push(&workload.flow);
                plans[0].push(Task::User {
                    workload: index,
                    after: Duration::ZERO,
                    until: None,
                });
            }
            continue;
        }
        match &workload.shape {
            Shape::Closed { users, .. } => {
                for slot in users {
                    plans[next % workers].push(Task::User {
                        workload: index,
                        after: slot.start,
                        until: slot.stop,
                    });
                    next += 1;
                }
                tasks_of[index] = users.len();
            }
            Shape::Open { rate, .. } => {
                // Low rates run on one worker; higher ones are split evenly.
                let share = if rate.peak() < workers as f64 {
                    1
                } else {
                    workers
                };
                for worker in 0..share {
                    plans[(next + worker) % workers].push(Task::Arrivals {
                        workload: index,
                        share: share as u32,
                    });
                }
                next += share;
                tasks_of[index] = share;
            }
        }
    }
    // Users alive per workload, for `maxUsers`: one count shared by the workers, touched when
    // a user of an open workload starts or ends.
    let alive: Arc<[AtomicU32]> = test.workloads.iter().map(|_| AtomicU32::new(0)).collect();
    let gates: Option<Arc<[Gate]>> = (test.sequence && !options.validate).then(|| {
        tasks_of
            .iter()
            .map(|&tasks| Gate {
                tasks,
                left: tasks.into(),
                ended: Default::default(),
                notify: Default::default(),
            })
            .collect()
    });

    let versions = match program.http_version {
        HttpVersion::Http11 => Versions::Http11,
        HttpVersion::Http2 => Versions::Http2,
        HttpVersion::Http3 => Versions::Http3,
        _ => Versions::Auto,
    };
    // What the script engines of this run share; V8 starts only when the plan has a script.
    let stop = options
        .stop
        .clone()
        .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
    let script_runtime = (!program.scripts.is_empty())
        .then(|| crate::script::Runtime::for_run(&program.script_dir, stop.clone()));
    // Compile every script up front, so a mistake is reported before any load starts. This
    // engine runs setup and teardown; the worker threads start from its compiled code.
    let mut checked = match &script_runtime {
        Some(runtime) => Some(
            crate::script::Engine::new(&program.scripts, runtime).map_err(EngineError::Script)?,
        ),
        None => None,
    };
    crate::startup::phase("engine ready");
    let next_user = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let client_certificate = (|| match &program.client_certificate {
        Some((cert, key)) => {
            use rustls::pki_types::pem::PemObject;
            let pem = |path: &std::path::Path| {
                bt_plan::archive::read(path).map_err(rustls::pki_types::pem::Error::Io)
            };
            let chain: Vec<_> = pem(cert)
                .and_then(|bytes| {
                    rustls::pki_types::CertificateDer::pem_slice_iter(&bytes)
                        .collect::<Result<Vec<_>, _>>()
                })
                .map_err(|e| {
                    format!("cannot read the client certificate {}: {e}", cert.display())
                })?;
            if chain.is_empty() {
                return Err(format!("{} holds no certificate", cert.display()));
            }
            let key = pem(key)
                .and_then(|bytes| rustls::pki_types::PrivateKeyDer::from_pem_slice(&bytes))
                .map_err(|e| format!("cannot read the client key {}: {e}", key.display()))?;
            Ok(Some((chain, key)))
        }
        None => Ok(None),
    })()
    .map_err(EngineError::Setup)?;
    let tls = Arc::new(
        Tls::new(versions, options.insecure, client_certificate).map_err(EngineError::Setup)?,
    );
    let script_stop = Arc::new(AtomicBool::new(false));

    let mut started = Instant::now();
    let run_started = started;
    let start_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    if options.events && !options.validate && options.run_details {
        println!(
            "{}",
            serde_json::json!({"type":"runClock","startMs":start_ms,"metricsPrecision":precision})
        );
    }
    let test_name = test_name.clone();
    let plans: Vec<Vec<Task>> = plans
        .into_iter()
        .filter(|tasks| !tasks.is_empty())
        .collect();
    // Starting the sinks first means a wrong URL or token, or a CSV file that already
    // exists, stops the run before any load. Validation runs write no database.
    let roles: Vec<Role> = options.sinks.iter().map(|sink| sink.role()).collect();
    let csv_stdout = roles.contains(&Role::Csv { stdout: true });
    let run_info = RunInfo {
        workers: plans.len() + usize::from(!test.setup.is_empty() || !test.teardown.is_empty()),
        precision: match precision {
            MetricsPrecision::Milliseconds => bt_sink::Precision::Milliseconds,
            MetricsPrecision::Microseconds => bt_sink::Precision::Microseconds,
        },
        attempts: program.has_flows(),
        backdated_samples: program
            .scripts
            .iter()
            .any(|script| script.code.contains("sample")),
        stop: stop.clone(),
    };
    let mut opened: Vec<(Role, Box<dyn RunSink>)> = Vec::new();
    let mut wants = Wants::default();
    for (sink, &role) in options.sinks.iter().zip(&roles) {
        if options.validate && matches!(role, Role::Database { .. }) {
            continue;
        }
        opened.push((role, sink.start(&run_info).map_err(EngineError::Sink)?));
        let more = sink.wants();
        wants.error_details |= more.error_details;
        wants.response_bodies |= more.response_bodies;
    }
    let counts_users = opened
        .iter()
        .any(|(role, _)| matches!(role, Role::Database { .. }));
    let sinks = Arc::new(opened);
    let worker_sinks = |index: usize| -> Vec<Box<dyn WorkerSink>> {
        sinks.iter().map(|(_, sink)| sink.worker(index)).collect()
    };
    let rules = if options.validate {
        &[][..]
    } else {
        &test.thresholds
    };
    // Local CLI runs print a final per-series table even with --quiet.
    let retain_summary = !rules.is_empty()
        || !roles.contains(&Role::Database { local: false })
        || options.events
        || roles.iter().any(|role| matches!(role, Role::Csv { .. }));
    crate::startup::phase("results store ready");

    let (live_sender, live_receiver) = std::sync::mpsc::channel::<LiveWindow>();
    let live_sender = options.events.then_some(live_sender);
    let (report, signals) = std::sync::mpsc::channel();

    let print = !(options.quiet || options.validate || options.events || csv_stdout);
    let events = options.events;
    let final_tick = events && !options.validate;
    let capture_baseline =
        !options.validate && (final_tick || roles.contains(&Role::Database { local: true }));
    let track_rpm = capture_baseline
        || rules
            .iter()
            .any(|r| r.metric == bt_plan::model::ThresholdMetric::PeakRpm);
    let range_details = final_tick && options.run_details;
    let users_to = counts_users.then(|| sinks.clone());
    let report = Arc::new(report);
    let progress = Arc::new(Progress {
        first_user_signal: if final_tick || users_to.is_some() {
            Arc::downgrade(&report)
        } else {
            Default::default()
        },
        ..Progress::default()
    });
    let reporter = if !print && users_to.is_none() && !events {
        None
    } else {
        let progress = progress.clone();
        let handle = std::thread::spawn(move || {
            let mut last = 0;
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
                if print && ticks.is_multiple_of(25) {
                    let requests = progress.requests.load(Ordering::Relaxed);
                    let seconds = run_started.elapsed().as_secs();
                    eprintln!(
                        "[{:02}:{:02}] users {:>5}  requests {:>9} ({:.1}/s)  errors {}",
                        seconds / 60,
                        seconds % 60,
                        progress.users.load(Ordering::Relaxed),
                        requests,
                        (requests - last) as f64 / 5.0,
                        progress.errors.load(Ordering::Relaxed)
                    );
                    last = requests;
                }
            }
            // Flush the workers' partial interval, including runs shorter than one second.
            if final_tick {
                report_tick(true, false);
            }
            // One last count, so the store sees the users end.
            report_users(&progress);
            cumulative
        });
        Some(handle)
    };

    // Lifecycle flows run on one coordinator before/after workload threads. Nothing is
    // allocated for this path when the test has no setup or teardown.
    let lifecycle = if test.setup.is_empty() && test.teardown.is_empty() {
        None
    } else {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| EngineError::Setup(format!("cannot start the lifecycle runtime: {e}")))?;
        let recorder = Rc::new(RefCell::new(Recorder::new(
            progress.clone(),
            options.validate && !csv_stdout,
            precision,
        )));
        recorder.borrow_mut().retain_summary = retain_summary;
        recorder.borrow_mut().track_rpm = track_rpm;
        recorder.borrow_mut().retry = program.has_flows();
        recorder.borrow_mut().json = options.events;
        recorder
            .borrow_mut()
            .set_sinks(worker_sinks(plans.len()), wants);
        if !options.validate {
            let mut recorder = recorder.borrow_mut();
            recorder.studio_details = range_details;
            recorder.all_scatter = scatter.is_none();
            recorder.window = options.events.then(Default::default);
            first_request_handover(&mut recorder, live_sender.clone(), report.as_ref().clone());
        }
        let scripts = checked.take().map(|engine| Rc::new(RefCell::new(engine)));
        let worker = Worker {
            script_stop: script_stop.clone(),
            run_stop: crate::exec::RunStop::new(stop.clone()),
            program: program.clone(),
            tls: tls.clone(),
            dns: Dns::default(),
            recorder: recorder.clone(),
            stop: stop.clone(),
            started,
            validate: options.validate,
            test: test_name.clone(),
            validation_test: validation_test.clone(),
            scripts,
            users: next_user.clone(),
            gates: None,
            alive: alive.clone(),
            failure: Default::default(),
        };
        let local = tokio::task::LocalSet::new();
        if let Some(live) = live_sender.clone().filter(|_| range_details) {
            local.spawn_local(stream_studio(recorder.clone(), live, scatter.clone()));
        }
        local.block_on(&runtime, worker.lifecycle(&test.setup, false));
        if let Some(live) = &live_sender {
            publish_live(&mut recorder.borrow_mut(), live);
        }
        Some((runtime, local, worker, recorder, plans.len()))
    };
    // Workload durations start after setup, rather than consuming the setup time.
    if lifecycle.is_some() {
        started = Instant::now();
    }

    if range_details {
        let workload_start_ms = start_ms + started.duration_since(run_started).as_millis() as u64;
        println!(
            "{}",
            serde_json::json!({"type":"workloadStarted","startMs":workload_start_ms,"durationSeconds":test.duration.as_secs_f64()})
        );
    }

    let handles: Vec<_> = plans
        .into_iter()
        .enumerate()
        .map(|(index, tasks)| {
            let sinks = worker_sinks(index);
            let scatter = scatter.clone();
            let script_stop = script_stop.clone();
            let (events, live_to) = (options.events, live_sender.clone());
            let report = report.as_ref().clone();
            let (program, tls, progress, stop, test_name) = (
                program.clone(),
                tls.clone(),
                progress.clone(),
                stop.clone(),
                test_name.clone(),
            );
            let (validate, next_user, gates, alive) = (
                options.validate,
                next_user.clone(),
                gates.clone(),
                alive.clone(),
            );
            let validation_test = validation_test.clone();
            let script_runtime = script_runtime.clone();
            std::thread::spawn(move || -> (Recorder, Option<String>) {
                let _cancel_on_panic = CancelOnWorkerPanic(stop.clone());
                let recorder = Rc::new(RefCell::new(Recorder::new(
                    progress.clone(),
                    validate && !csv_stdout,
                    precision,
                )));
                recorder.borrow_mut().retain_summary = retain_summary;
                recorder.borrow_mut().track_rpm = track_rpm;
                recorder.borrow_mut().set_sinks(sinks, wants);
                recorder.borrow_mut().retry = program.has_flows();
                // A worker that cannot start ends the run; what the others measured is kept.
                let fail = |message: String| {
                    stop.store(true, Ordering::Release);
                    let mut recorder = recorder.borrow_mut();
                    recorder.hand_over(Handover::Last);
                    let recorder = std::mem::replace(
                        &mut *recorder,
                        Recorder::new(progress.clone(), false, precision),
                    );
                    (recorder, Some(format!("worker {index}: {message}")))
                };
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(e) => return fail(format!("cannot start its runtime: {e}")),
                };
                let local = tokio::task::LocalSet::new();
                // Compiled once here, shared by every user of this thread. The coordinator
                // compiled the same scripts already, so this fails only when V8 does.
                let scripts = match script_runtime
                    .map(|runtime| crate::script::Engine::new(&program.scripts, &runtime))
                    .transpose()
                {
                    Ok(engine) => engine.map(|engine| Rc::new(RefCell::new(engine))),
                    Err(e) => return fail(format!("cannot compile the scripts: {e}")),
                };
                let has_sinks = !recorder.borrow().sinks.is_empty();
                let worker = Rc::new(Worker {
                    script_stop,
                    run_stop: crate::exec::RunStop::new(stop.clone()),
                    program,
                    tls,
                    dns: Dns::default(),
                    recorder: recorder.clone(),
                    stop,
                    started,
                    validate,
                    test: test_name,
                    validation_test,
                    scripts,
                    users: next_user,
                    gates,
                    alive,
                    failure: Default::default(),
                });
                if events {
                    let mut recorder = recorder.borrow_mut();
                    recorder.json = true;
                    recorder.all_scatter = scatter.is_none();
                    recorder.studio_details = range_details;
                    if !validate {
                        recorder.window = Some(Default::default());
                    }
                }
                if !validate {
                    first_request_handover(&mut recorder.borrow_mut(), live_to.clone(), report);
                }
                local.block_on(&runtime, async {
                    let points = live_to.clone().filter(|_| range_details).map(|live| {
                        tokio::task::spawn_local(stream_studio(recorder.clone(), live, scatter))
                    });
                    // For the live view: what this thread saw in the last second.
                    let live = live_to.clone().filter(|_| !validate).map(|live_to| {
                        let recorder = recorder.clone();
                        tokio::task::spawn_local(async move {
                            loop {
                                tokio::time::sleep(Duration::from_secs(1)).await;
                                let mut recorder = recorder.borrow_mut();
                                // Keep raw points on the faster stream before handing off the aggregates.
                                if recorder.studio_details {
                                    recorder.flush_studio_points();
                                }
                                publish_live(&mut recorder, &live_to);
                            }
                        })
                    });
                    // Hand this thread's results to the sinks once a second.
                    let handover = has_sinks.then(|| {
                        let recorder = recorder.clone();
                        tokio::task::spawn_local(async move {
                            loop {
                                tokio::time::sleep(Duration::from_secs(1)).await;
                                recorder.borrow_mut().hand_over(Handover::Periodic);
                            }
                        })
                    });
                    let mut running = Vec::new();
                    for task in tasks {
                        if validate && worker.stopping() {
                            break;
                        }
                        let user = worker.clone();
                        let handle = tokio::task::spawn_local(async move {
                            let index = match task {
                                Task::User {
                                    workload,
                                    after,
                                    until,
                                } => {
                                    user.closed_user(workload, after, until).await;
                                    workload
                                }
                                Task::Arrivals { workload, share } => {
                                    user.arrivals(workload, share).await;
                                    workload
                                }
                            };
                            user.task_ended(index);
                        });
                        if validate && !parallel {
                            // A validation run shows one flow after the other.
                            worker.joined(handle.await);
                        } else {
                            running.push(handle);
                        }
                    }
                    for task in running {
                        worker.joined(task.await);
                    }
                    if let Some(handover) = handover {
                        handover.abort();
                    }
                    if let Some(points) = points {
                        points.abort();
                        recorder.borrow_mut().flush_studio_points();
                    }
                    if let Some(live) = live {
                        live.abort();
                        if let Some(sender) = live_to {
                            publish_live(&mut recorder.borrow_mut(), &sender);
                        }
                    }
                    recorder.borrow_mut().hand_over(Handover::Last);
                });
                let failure = worker
                    .failure
                    .take()
                    .map(|message| format!("worker {index}: {message}"));
                drop(worker);
                drop(local);
                (take_recorder(recorder, &progress, precision), failure)
            })
        })
        .collect();
    // Without setup or teardown the checking engine has done its work (the worker threads
    // start from its compiled code); freed only now, so it does not delay the first request.
    drop(checked);

    let mut merged = Recorder::new(progress.clone(), false, precision);
    let mut failures = Vec::new();
    for (index, handle) in handles.into_iter().enumerate() {
        match handle.join() {
            Ok((recorder, failure)) => {
                merged.merge(recorder);
                failures.extend(failure);
            }
            Err(panic) => failures.push(format!(
                "worker {index} failed and its results are lost: {}",
                panic_message(panic.as_ref())
            )),
        }
    }
    if let Some((runtime, local, worker, recorder, _)) = lifecycle {
        local.block_on(&runtime, worker.lifecycle(&test.teardown, true));
        if let Some(live) = &live_sender {
            publish_live(&mut recorder.borrow_mut(), live);
        }
        recorder.borrow_mut().hand_over(Handover::Last);
        failures.extend(
            worker
                .failure
                .take()
                .map(|m| format!("setup or teardown: {m}")),
        );
        drop(worker);
        drop(local);
        merged.merge(take_recorder(recorder, &progress, precision));
    }
    let elapsed = run_started.elapsed();
    let live_entries = reporter.map(|handle| {
        let _ = report.send(Report::Finished);
        handle.join()
    });
    let mut written = None;
    let mut csv_written = None;
    // Every worker has handed over its last batch, and the reporter has sent its last count.
    match Arc::into_inner(sinks) {
        Some(sinks) => {
            for (role, sink) in sinks {
                let outcome = sink.finish();
                match role {
                    Role::Database { .. } => written = Some(outcome),
                    Role::Csv { .. } => csv_written = Some(outcome.map(|w| w.rows)),
                }
            }
        }
        None => failures.push("the result sinks are still in use".into()),
    }
    match live_entries {
        Some(Ok(entries)) => merge_series(&mut merged.entries, entries),
        Some(Err(panic)) => failures.push(format!(
            "the metrics reporter failed: {}",
            panic_message(panic.as_ref())
        )),
        None => {}
    }
    let failure = (!failures.is_empty()).then(|| failures.join("; "));
    let (entries, event_rows) = merged.finish_entries(elapsed, final_tick);
    let incomplete = if failure.is_some() {
        Some("a worker failed")
    } else if stop.load(Ordering::Relaxed) || script_stop.load(Ordering::Relaxed) {
        Some("run stopped early")
    } else if merged.script_errors > 0
        || matches!(written, Some(Err(_)))
        || matches!(csv_written, Some(Err(_)))
    {
        Some("run or result collection failed")
    } else {
        None
    };
    let thresholds = crate::thresholds::evaluate(
        &entries,
        precision,
        rules,
        capture_baseline && incomplete.is_none(),
        incomplete,
    );
    Ok(Summary {
        thresholds,
        metrics_precision: precision,
        max_users: progress.max_users.load(Ordering::Relaxed),
        written,
        csv_written,
        failure,
        entries,
        event_rows,
        requests: progress.requests.load(Ordering::Relaxed),
        errors: progress.errors.load(Ordering::Relaxed),
        request_bytes: merged.request_bytes,
        script_errors: merged.script_errors,
        interrupted: merged.interrupted,
        elapsed,
        dropped_arrivals: progress.dropped_arrivals.load(Ordering::Relaxed),
        time_to_first_byte: crate::startup::time_to_first_byte(),
        startup_phases: crate::startup::phases(),
    })
}

/// A worker's results, also when something still holds its recorder.
fn take_recorder(
    recorder: Rc<RefCell<Recorder>>,
    progress: &Arc<Progress>,
    precision: MetricsPrecision,
) -> Recorder {
    Rc::try_unwrap(recorder)
        .map(RefCell::into_inner)
        .unwrap_or_else(|shared| shared.replace(Recorder::new(progress.clone(), false, precision)))
}

/// Why a virtual-user task ended without finishing.
fn user_failure(error: tokio::task::JoinError) -> String {
    if error.is_panic() {
        let panic = error.into_panic();
        format!("a virtual user failed: {}", panic_message(panic.as_ref()))
    } else {
        format!("a virtual user was cancelled: {error}")
    }
}

/// The text of a panic, for the message that ends the run.
fn panic_message(panic: &(dyn std::any::Any + Send)) -> &str {
    panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("panicked")
}

// Signal sibling workers immediately, even if the coordinator is still joining
// an earlier thread that depends on work assigned to the failed one.
struct CancelOnWorkerPanic(Arc<AtomicBool>);
impl Drop for CancelOnWorkerPanic {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.store(true, Ordering::Release);
        }
    }
}

/// Reap completed arrivals even while the next scheduled arrival is far in the future.
async fn wait_for_arrival(
    running: &mut tokio::task::JoinSet<()>,
    wait: impl std::future::Future<Output = bool>,
) -> Result<bool, tokio::task::JoinError> {
    tokio::pin!(wait);
    loop {
        tokio::select! {
            biased;
            Some(result) = running.join_next(), if !running.is_empty() => result?,
            arrived = &mut wait => return Ok(arrived),
        }
    }
}

/// Owns a slot from admission until the arrival finishes, unwinds or is cancelled.
struct ArrivalSlot {
    alive: Arc<[AtomicU32]>,
    index: usize,
    progress: Arc<Progress>,
}

impl ArrivalSlot {
    fn reserve(
        alive: &Arc<[AtomicU32]>,
        index: usize,
        max: u32,
        progress: Arc<Progress>,
    ) -> Option<Self> {
        if alive[index]
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n < max).then(|| n + 1)
            })
            .is_err()
        {
            progress.dropped_arrivals.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        progress.start_user();
        Some(Self {
            alive: alive.clone(),
            index,
            progress,
        })
    }
}

impl Drop for ArrivalSlot {
    fn drop(&mut self) {
        self.progress.users.fetch_sub(1, Ordering::Relaxed);
        self.progress.users_finished.fetch_add(1, Ordering::Relaxed);
        self.alive[self.index].fetch_sub(1, Ordering::Relaxed);
    }
}

struct Worker {
    script_stop: Arc<AtomicBool>,
    run_stop: crate::exec::RunStop,
    program: Arc<Program>,
    tls: Arc<Tls>,
    dns: Dns,
    recorder: Rc<RefCell<Recorder>>,
    stop: Arc<AtomicBool>,
    started: Instant,
    validate: bool,
    test: String,
    validation_test: Option<Arc<LoadTest>>,
    scripts: Option<Rc<RefCell<crate::script::Engine>>>,
    /// Numbers users across all workers, starting at 1.
    users: Arc<std::sync::atomic::AtomicU64>,
    /// Per workload, when the test runs them in sequence.
    gates: Option<Arc<[Gate]>>,
    /// Per workload: its users alive on all workers together, counted for open workloads.
    alive: Arc<[AtomicU32]>,
    /// The first virtual user that failed (panicked) on this worker.
    failure: RefCell<Option<String>>,
}

impl Worker {
    /// A virtual-user task has ended. One that panicked ends the run: the others stop, and
    /// what was measured is kept.
    fn joined(&self, outcome: Result<(), tokio::task::JoinError>) {
        if let Err(error) = outcome {
            self.stop.store(true, Ordering::Release);
            self.failure
                .borrow_mut()
                .get_or_insert_with(|| user_failure(error));
        }
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed) || self.script_stop.load(Ordering::Relaxed)
    }

    fn test(&self) -> &LoadTest {
        self.validation_test
            .as_deref()
            .unwrap_or_else(|| &self.program.tests[&self.test])
    }

    fn workload(&self, index: usize) -> &Workload {
        &self.test().workloads[index]
    }

    fn user(&self, workload: &Workload, index: usize) -> User<'_> {
        let mut user = self.create_user(&workload.flow, None, index);
        if let Some(state) = user.script.as_mut() {
            state.workload = workload.name.clone();
        }
        if !self.validate {
            user.max_rate = workload.max_rate.clone();
        }
        user
    }

    /// When the load must have stopped; none in a validation run.
    fn deadline(&self) -> Option<tokio::time::Instant> {
        (!self.validate)
            .then(|| tokio::time::Instant::from_std(self.started + self.test().duration))
    }

    /// A user of `flow`, under the flow's profile and overrides. `on_error` replaces the flow's.
    fn create_user(&self, flow: &str, on_error: Option<OnError>, index: usize) -> User<'_> {
        let (flow_id, flow) = self
            .program
            .flows
            .get_key_value(flow)
            .expect("compiled flow");
        let client = Client::new(
            self.tls.clone(),
            self.dns.clone(),
            self.program.http.clone(),
            flow.cookies,
            self.program.connect_timeout,
        );
        // A validation run for the Studio shows each exchange as it went over the wire, and so
        // does a Studio load run that shows failures live. DB error details are put together
        // only for requests that fail, so a load run without the Studio keeps capture off.
        client.capture.set(
            (self.validate && self.recorder.borrow().json) || self.recorder.borrow().studio_details,
        );
        let id = self.users.fetch_add(1, Ordering::Relaxed) + 1;
        let mut user = User::new(
            &self.program,
            client,
            self.recorder.clone(),
            on_error.unwrap_or(flow.on_error),
            self.scripts.clone(),
            id,
            self.validate,
        );
        if !self.validate {
            user.run_stop = Some(&self.run_stop);
        }
        if self.validate {
            user.validation_flow = Some((flow_id, &flow.name));
        }
        if !user.csv_cursors.borrow().is_empty() {
            user.csv_cursors.borrow_mut()[0] = index;
        }
        if let Some(profile) = flow
            .profile
            .as_deref()
            .and_then(|name| self.program.profiles.get(name))
        {
            for (slot, value) in &profile.values {
                user.set(*slot, user.render(value));
            }
            user.profile_data = &profile.data;
        }
        // The flow's own variables win from the profile's.
        for (slot, value) in &flow.variables {
            user.set(*slot, user.render(value));
        }
        user
    }

    async fn lifecycle(&self, flows: &[String], teardown: bool) {
        for (i, name) in flows.iter().enumerate() {
            if (self.validate || !teardown) && self.stopping() {
                break;
            }
            let test = self.test();
            let index = test.workloads.len() + i + if teardown { test.setup.len() } else { 0 };
            let user =
                crate::exec::Held::new(self.create_user(name, Some(OnError::StopTest), index));
            let flow = &self.program.flows[name];
            let progress = self.recorder.borrow().progress.clone();
            progress.start_user();
            let setup = match user.profile_rows() {
                Ok(()) => self.iteration(&user, &flow.setup).await,
                ended => ended,
            };
            let result = if setup.is_ok() {
                self.iteration(&user, &flow.steps).await
            } else {
                setup
            };
            let stopped = self.validate && self.stopping();
            end_background(&user, stopped, stopped).await;
            let cleanup = self.iteration(&user, &flow.teardown).await;
            if matches!(result, Err(Abort::StopTest)) || matches!(cleanup, Err(Abort::StopTest)) {
                self.script_stop.store(true, Ordering::Relaxed);
            }
            progress.users.fetch_sub(1, Ordering::Relaxed);
            progress.users_finished.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Validation cancellation drops the active flow future, including all parallel requests.
    /// Load runs observe Stop at request boundaries and during pauses.
    async fn iteration<'p>(
        &self,
        user: &User<'p>,
        steps: &'p crate::program::JsFlow,
    ) -> Result<(), Abort> {
        if !self.validate {
            return user.iteration(steps).await;
        }
        tokio::select! {
            biased;
            _ = async {
                while !self.stopping() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                // Set before the flow is dropped: what it has in flight is interrupted.
                user.ending.set(true);
            } => Err(Abort::StopTest),
            result = user.iteration(steps) => result,
        }
    }

    /// Scheduling delays must not hold up an externally requested stop.
    async fn wait_until(&self, deadline: tokio::time::Instant) -> bool {
        loop {
            if self.stopping() {
                return false;
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return true;
            }
            tokio::time::sleep_until(deadline.min(now + Duration::from_millis(100))).await;
        }
    }

    /// When workload `index` starts: the run start, or in a sequence the end of the workload
    /// before it, plus its `startAfter`. `None` when the run is stopped while waiting.
    async fn start_of(&self, index: usize) -> Option<tokio::time::Instant> {
        let mut base = self.started;
        if let Some(gates) = &self.gates
            && let Some(before) = (0..index).rev().find(|&j| gates[j].tasks > 0)
        {
            let gate = &gates[before];
            loop {
                let notified = gate.notify.notified();
                if let Some(ended) = gate.ended.get() {
                    base = *ended;
                    break;
                }
                if self.stopping() {
                    return None;
                }
                tokio::select! {
                    _ = notified => {}
                    _ = tokio::time::sleep(Duration::from_millis(100)) => {}
                }
            }
        }
        Some(tokio::time::Instant::from_std(
            base + self.workload(index).start_after,
        ))
    }

    fn task_ended(&self, index: usize) {
        if let Some(gate) = self.gates.as_ref().map(|gates| &gates[index])
            && gate.left.fetch_sub(1, Ordering::AcqRel) == 1
        {
            let _ = gate.ended.set(Instant::now());
            gate.notify.notify_waiters();
        }
    }

    async fn closed_user(&self, index: usize, after: Duration, until: Option<Duration>) {
        let workload = self.workload(index);
        let steps = &self.program.flows[&workload.flow].steps;
        let (user_duration, iterations, pacing) = match &workload.shape {
            Shape::Closed {
                loops,
                user_duration,
                pacing,
                ..
            } => (*user_duration, *loops, *pacing),
            Shape::Open { .. } => (None, Some(1), None),
        };
        let base = if self.validate {
            tokio::time::Instant::now()
        } else {
            match self.start_of(index).await {
                Some(base) => base,
                None => return,
            }
        };
        // The test's duration is the hard stop; a stage that removes this user, or the user's
        // own duration, ends it after its iteration.
        let own_end = user_duration.map(|d| base + after + d);
        let until = match (until.map(|u| base + u), own_end) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let (deadline, until, iterations, pacing) = if self.validate {
            (None, None, Some(1), None)
        } else {
            (self.deadline(), until, iterations, pacing)
        };
        if deadline.is_some_and(|d| base + after >= d) {
            return;
        }
        if self.validate {
            if self.recorder.borrow().json {
                println!(
                    "{}",
                    serde_json::json!({ "type": "flow", "name": self.program.flows[&workload.flow].name })
                );
            } else if self.recorder.borrow().trace {
                println!("\nFlow `{}`", self.program.flows[&workload.flow].name);
            }
        }
        if !self.wait_until(base + after).await {
            return;
        }
        let user = crate::exec::Held::new(self.user(workload, index));
        if let Some(background) = &user.background {
            background.keep.set(!workload.new_user_each_iteration);
        }
        let progress = self.recorder.borrow().progress.clone();
        progress.start_user();
        let flow = &self.program.flows[&workload.flow];
        // The profile's CSV files give their first row before the flow's setup, and the next
        // one at the start of every later iteration.
        let setup = match user.profile_rows() {
            Ok(()) => self.iteration(&user, &flow.setup).await,
            other => other,
        };
        if matches!(setup, Err(Abort::StopTest)) {
            self.script_stop.store(true, Ordering::Relaxed);
        }
        let mut done = 0u64;
        loop {
            let now = tokio::time::Instant::now();
            if setup.is_err()
                || self.stopping()
                || iterations.is_some_and(|n| done >= n)
                || deadline.is_some_and(|d| now >= d)
                || until.is_some_and(|u| now >= u)
            {
                break;
            }
            let began = tokio::time::Instant::now();
            if workload.new_user_each_iteration && done > 0 {
                user.client.reset();
            }
            user.iteration.set(done);
            let rows = if done > 0 {
                user.profile_rows()
            } else {
                Ok(())
            };
            let result = match deadline {
                _ if rows.is_err() => rows,
                // At the end of the run, a user stops where it is.
                Some(deadline) => {
                    until_deadline(&user, deadline, self.iteration(&user, steps)).await
                }
                None => self.iteration(&user, steps).await,
            };
            done += 1;
            match result {
                Err(Abort::StopUser) => break,
                Err(Abort::StopTest) => {
                    self.script_stop.store(true, Ordering::Relaxed);
                    break;
                }
                Ok(()) | Err(Abort::NextIteration | Abort::FailedAttempt) => {}
            }
            // Pacing is the time to the start of the next iteration: none after the last.
            if iterations.is_some_and(|n| done >= n) {
                break;
            }
            if let Some(pacing) = pacing {
                let next = began + pacing.pick(&mut user.rng.borrow_mut());
                let next = deadline.map_or(next, |d| next.min(d));
                let next = until.map_or(next, |u| next.min(u));
                // `keep` background branches go on between iterations.
                if !user.drive(self.wait_until(next)).await {
                    break;
                }
            }
        }
        let stopped = self.stopping();
        let ending = stopped || deadline.is_some_and(|d| tokio::time::Instant::now() >= d);
        end_background(&user, self.validate && stopped, ending).await;
        if matches!(
            self.iteration(&user, &flow.teardown).await,
            Err(Abort::StopTest)
        ) {
            self.script_stop.store(true, Ordering::Relaxed);
        }
        progress.users.fetch_sub(1, Ordering::Relaxed);
        progress.users_finished.fetch_add(1, Ordering::Relaxed);
    }

    /// Open model: users arrive at a rate, each runs the flow once.
    async fn arrivals(self: &Rc<Self>, index: usize, share: u32) {
        let workload = self.workload(index);
        let Shape::Open {
            rate,
            random,
            max_users,
        } = &workload.shape
        else {
            return;
        };
        let max_users = *max_users;
        let Some(base) = self.start_of(index).await else {
            return;
        };
        let deadline = self.deadline();
        let mut rng = fastrand::Rng::new();
        // Arrivals are counted over the whole workload; this worker takes one in `share`.
        let share = share as f64;
        let gap = |rng: &mut fastrand::Rng| {
            if *random {
                -(1.0 - rng.f64()).ln() * share
            } else {
                share
            }
        };
        let mut due = if *random {
            gap(&mut rng)
        } else {
            rng.f64() * share
        };
        let mut cursor = 0;
        let mut running = tokio::task::JoinSet::new();
        while !self.stopping() {
            let Some(at) = rate.time_of(due, &mut cursor) else {
                break;
            };
            let arrival = base + Duration::from_secs_f64(at);
            if deadline.is_some_and(|d| arrival >= d) {
                break;
            }
            match wait_for_arrival(&mut running, self.wait_until(arrival)).await {
                Ok(true) => {}
                Ok(false) => break,
                Err(error) => {
                    self.joined(Err(error));
                    break;
                }
            }
            due += gap(&mut rng);
            let progress = self.recorder.borrow().progress.clone();
            // `maxUsers` holds for the workload as a whole, whatever worker a user runs on.
            let Some(slot) = ArrivalSlot::reserve(&self.alive, index, max_users, progress) else {
                continue;
            };
            let worker = self.clone();
            running.spawn_local(async move {
                let _slot = slot;
                let workload = worker.workload(index);
                let steps = &worker.program.flows[&workload.flow].steps;
                let user = crate::exec::Held::new(worker.user(workload, index));
                let flow = &worker.program.flows[&workload.flow];
                let setup = match user.profile_rows() {
                    Ok(()) => user.iteration(&flow.setup).await,
                    other => other,
                };
                let result = match (setup, deadline) {
                    // At the end of the test, a user stops where it is.
                    (Ok(()), Some(deadline)) => {
                        until_deadline(&user, deadline, user.iteration(steps)).await
                    }
                    (Ok(()), None) => user.iteration(steps).await,
                    (failed, _) => failed,
                };
                let ending =
                    worker.stopping() || deadline.is_some_and(|d| tokio::time::Instant::now() >= d);
                end_background(&user, false, ending).await;
                let cleanup = user.iteration(&flow.teardown).await;
                if matches!(result, Err(Abort::StopTest)) || matches!(cleanup, Err(Abort::StopTest))
                {
                    worker.script_stop.store(true, Ordering::Relaxed);
                }
            });
        }
        // Users that already arrived finish their flow, or stop at the end of the test.
        while let Some(result) = running.join_next().await {
            self.joined(result);
        }
    }
}

/// Runs `iteration` until the test's hard stop. At the deadline the user stops where it is:
/// [`User::ending`] is set before the iteration is dropped, so a request it has in flight is
/// counted as interrupted rather than failed. Once per iteration, not per request.
async fn until_deadline<'p>(
    user: &User<'p>,
    deadline: tokio::time::Instant,
    iteration: impl std::future::Future<Output = Result<(), Abort>>,
) -> Result<(), Abort> {
    tokio::pin!(iteration);
    tokio::select! {
        biased;
        result = &mut iteration => result,
        _ = tokio::time::sleep_until(deadline) => {
            if user.run_stopped() {
                // An explicit Stop is already draining in-flight requests.
                iteration.await
            } else {
                user.ending.set(true);
                Ok(())
            }
        }
    }
}

/// Ends the user's background branches (at once, or as their `onTestEnd` says). `ending`: the
/// test is over (its hard stop or a stop), so a branch's request cut off now is interrupted,
/// not failed. Cleared afterwards: the user's teardown is judged as usual.
async fn end_background(user: &User<'_>, at_once: bool, ending: bool) {
    if ending {
        user.ending.set(true);
    }
    user.end_background(at_once).await;
    user.ending.set(false);
}

#[cfg(test)]
mod failure_tests {
    use super::*;

    #[tokio::test(flavor = "current_thread")]
    async fn an_arrival_panic_is_observed_before_the_next_arrival_and_releases_its_slot() {
        let alive: Arc<[AtomicU32]> = Arc::new([AtomicU32::new(0)]);
        let progress = Arc::new(Progress::default());
        let slot = ArrivalSlot::reserve(&alive, 0, 1, progress.clone()).unwrap();
        let mut running = tokio::task::JoinSet::new();
        running.spawn(async move {
            let _slot = slot;
            panic!("arrival failed");
        });
        tokio::task::yield_now().await;
        let result = wait_for_arrival(&mut running, std::future::ready(true)).await;
        assert!(result.unwrap_err().is_panic());
        assert_eq!(alive[0].load(Ordering::Relaxed), 0);
        assert_eq!(progress.users.load(Ordering::Relaxed), 0);
        assert_eq!(progress.users_finished.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_panicking_virtual_user_becomes_a_message() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let local = tokio::task::LocalSet::new();
        let (panicked, formatted) = local.block_on(&runtime, async {
            let panicked = tokio::task::spawn_local(async { panic!("index out of bounds") }).await;
            let id = 7;
            let formatted =
                tokio::task::spawn_local(async move { panic!("user {id} broke") }).await;
            (panicked, formatted)
        });
        assert_eq!(
            user_failure(panicked.unwrap_err()),
            "a virtual user failed: index out of bounds"
        );
        assert_eq!(
            user_failure(formatted.unwrap_err()),
            "a virtual user failed: user 7 broke"
        );
    }
}

//! Runs a test: one single-threaded async runtime per worker thread, every virtual user an
//! async task pinned to one worker.

use crate::error::EngineError;
use crate::exec::{Abort, User};
use crate::http::{Client, Dns, Tls, Versions};
use crate::metrics::{
    Progress, Recorder, SeriesEntries, SeriesKey, Summary, Warmup, Window, merge_series,
};
use crate::program::{LoadTest, OnError, Program, Shape, Workload};
use bt_live::{eprintln, println};
use bt_plan::model::{HttpVersion, MetricsPrecision};
use bt_sink::{Handover, Role, RunInfo, RunSink, Sink, Wants, WorkerSink};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

mod browser_processes;
mod reporter;
mod schedule;
mod worker;

use reporter::{Browsers, Reporter};
use worker::Worker;

/// Distributed workers wait for the controller between locally assigned steps. Returns how
/// long the load was already running on other generators when the step was released.
type StepBarrier = Arc<dyn Fn(&str, usize) -> Duration + Send + Sync>;

/// How to run a test. Start from [`Options::new`] (or `Default`) and set what differs;
/// every field defaults to off or absent.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct Options {
    /// Export mergeable observations for controller-side threshold evaluation.
    pub send_statistics: Option<fn(Vec<crate::SeriesSnapshot>)>,
    /// Called once per setup, workload group and teardown, outside request execution.
    pub step_barrier: Option<StepBarrier>,
    /// Test to run. A load run needs one; a validation run without one runs every flow.
    pub test: Option<String>,
    /// Worker threads; one per core when absent.
    pub workers: Option<usize>,
    /// Check server certificates (`--verify-tls`), whatever the profile says. Off by default,
    /// as in JMeter and NeoLoad: any certificate is accepted unless this or the profile's
    /// `http.verifyCertificates` asks for checks.
    pub verify_tls: bool,
    /// Run test flows, or all flows in a plan without tests, once with one user.
    pub validate: bool,
    /// No progress lines.
    pub quiet: bool,
    /// Local console progress rows only. Defaults to five seconds.
    pub progress_interval: Option<Duration>,
    /// Where results go besides the summary: BreakTest DB, a CSV file. Database sinks are
    /// not started for validation runs.
    pub sinks: Vec<Arc<dyn Sink>>,
    /// Print what happens as JSON lines on standard output: one `tick` a second during a run,
    /// one `sample` per request during validation. For the Studio.
    pub events: bool,
    /// Collect the same during a load run for `bt_live`'s followers, whatever is printed.
    pub live: bool,
    /// External stop: cancel validation immediately; drain in-flight load-test requests.
    pub stop: Option<Arc<AtomicBool>>,
    /// Also print what only the Studio shows: the clock a run started on, and per-range
    /// details in the final tick. Needs `events` or `live`.
    pub run_details: bool,
    /// Playwright browser server endpoints (`ws://…`), or comma lists of them, for the
    /// browser flows of the run. A run with a browser flow needs these or `browser_launch`.
    pub browser_endpoints: Vec<String>,
    /// How to start browser servers for a run with a browser flow and no endpoints: they
    /// start before any user and stop when the run ends.
    pub browser_launch: Option<crate::browser::Launch>,
    /// Holds a load run's schedule or a validation's steps.
    pub pause: Option<Arc<crate::Pause>>,
    /// The page size of every browser flow's context, instead of its `viewport` setting
    /// (`--viewport`). Contexts a flow makes itself (`newContext`) are not changed.
    pub viewport: Option<bt_plan::model::BrowserViewport>,
    /// The throttling of every browser flow, instead of its `network` setting (`--network`).
    /// A flow's `vu.browserNetwork()` still sets its own.
    pub network: Option<bt_plan::model::BrowserNetwork>,
    /// A validation's browser flows capture their pages' frames for a filmstrip
    /// (`--filmstrip`); a load run never does.
    pub filmstrip: bool,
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
    pub fn verify_tls(mut self, verify: bool) -> Self {
        self.verify_tls = verify;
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
    pub fn browser_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.browser_endpoints.push(endpoint.into());
        self
    }
    pub fn browser_launch(mut self, launch: crate::browser::Launch) -> Self {
        self.browser_launch = Some(launch);
        self
    }
    pub fn pause(mut self, pause: Arc<crate::Pause>) -> Self {
        self.pause = Some(pause);
        self
    }
    pub fn viewport(mut self, viewport: bt_plan::model::BrowserViewport) -> Self {
        self.viewport = Some(viewport);
        self
    }
}

/// The browser servers a run started, and why one stopped during it.
struct ManagedBrowsers {
    servers: crate::browser::Servers,
    died: Arc<std::sync::Mutex<Option<String>>>,
}

/// The certificate chain and key of a profile's `http.clientCertificate`, read from their PEM
/// files.
fn client_certificate(
    cert: &std::path::Path,
    key: &std::path::Path,
) -> Result<
    (
        Vec<rustls::pki_types::CertificateDer<'static>>,
        rustls::pki_types::PrivateKeyDer<'static>,
    ),
    String,
> {
    use rustls::pki_types::pem::PemObject;
    let pem = |path: &std::path::Path| {
        bt_plan::archive::read(path).map_err(rustls::pki_types::pem::Error::Io)
    };
    let chain: Vec<_> = pem(cert)
        .and_then(|bytes| {
            rustls::pki_types::CertificateDer::pem_slice_iter(&bytes).collect::<Result<Vec<_>, _>>()
        })
        .map_err(|e| format!("cannot read the client certificate {}: {e}", cert.display()))?;
    if chain.is_empty() {
        return Err(format!("{} holds no certificate", cert.display()));
    }
    let key = pem(key)
        .and_then(|bytes| rustls::pki_types::PrivateKeyDer::from_pem_slice(&bytes))
        .map_err(|e| format!("cannot read the client key {}: {e}", key.display()))?;
    Ok((chain, key))
}

/// The browser servers of a run whose flows include a browser flow, each checked to take a
/// connection from this Playwright version: the endpoints given, or else servers started
/// from `options.browser_launch`, which stop the run when one exits during it. None for a
/// run without a browser flow.
fn browser_config(
    program: &Program,
    test: &LoadTest,
    options: &Options,
    stop: &Arc<AtomicBool>,
) -> Result<Option<(Arc<crate::browser::Config>, Option<ManagedBrowsers>)>, EngineError> {
    // The flow's own name: a flow entry with its own profile runs under an internal key.
    let Some(flow) = test
        .workloads
        .iter()
        .map(|w| &w.flow)
        .chain(&test.setup)
        .chain(&test.teardown)
        .filter_map(|id| program.flows.get(id))
        .find(|f| f.browser)
        .map(|f| &f.name)
    else {
        return Ok(None);
    };
    // Contexts accept any certificate unless `--verify-tls` asks, or the profile their flow
    // runs with checks certificates: that flow's compiled browser settings say so.
    let mut config = crate::browser::Config::new(&options.browser_endpoints, !options.verify_tls)
        .map_err(EngineError::Setup)?;
    config.viewport = options.viewport;
    config.network = options.network;
    config.filmstrip = options.filmstrip && options.validate;
    // The flows' `http.hosts`: switches of the browser bt starts; one started elsewhere has
    // its own.
    let (host_rules, warnings) = crate::browser::host_rules(program, test);
    for warning in warnings {
        eprintln!("warning: {warning}");
    }
    let mut managed = None;
    if !config.endpoints.is_empty()
        && let Some(rules) = &host_rules
    {
        eprintln!(
            "warning: http.hosts is not applied to a browser at --browser-endpoint, which bt does not start: start that browser with --host-resolver-rules=\"{rules}\""
        );
    }
    if config.endpoints.is_empty() {
        let Some(launch) = &options.browser_launch else {
            return Err(EngineError::Setup(format!(
                "flow `{flow}` drives a browser: run `bt browser install`, or pass --browser-endpoint with the ws:// endpoint of a Playwright {} browser server",
                crate::browser::PLAYWRIGHT
            )));
        };
        let (count, warnings) =
            crate::browser::browsers_for(program, test, options.validate, launch.users_per_browser);
        config.low_memory = launch.low_memory && !launch.headed && !options.validate;
        for warning in warnings {
            eprintln!("warning: {warning}");
        }
        let message = match count {
            1 => "Starting the browser…".to_owned(),
            n => format!("Starting {n} browsers…"),
        };
        if options.events {
            bt_live::event(&serde_json::json!({"type": "phase", "message": message}));
        } else if options.validate || !options.quiet {
            eprintln!("{message}");
        }
        let died = Arc::new(std::sync::Mutex::new(None::<String>));
        let on_exit = {
            let (died, stop) = (died.clone(), stop.clone());
            Arc::new(move |message: String| {
                died.lock().unwrap().get_or_insert(message);
                stop.store(true, Ordering::Release);
            })
        };
        let mut launch = launch.clone();
        let mut browser_workloads = test
            .workloads
            .iter()
            .filter(|w| program.flows.get(&w.flow).is_some_and(|flow| flow.browser))
            .peekable();
        launch.early_idle_gc = config.low_memory
            && browser_workloads.peek().is_some()
            && browser_workloads.all(|w| w.new_user_each_iteration);
        if let Some(rules) = host_rules {
            launch.args.push(format!("--host-resolver-rules={rules}"));
        }
        let servers =
            crate::browser::Servers::start(&launch, count, on_exit).map_err(EngineError::Setup)?;
        config.endpoints = servers.endpoints();
        crate::startup::phase("browsers started");
        managed = Some(ManagedBrowsers { servers, died });
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| EngineError::Setup(format!("cannot start a runtime: {e}")))?;
    runtime
        .block_on(futures_util::future::try_join_all(
            config.endpoints.iter().map(crate::browser::probe),
        ))
        .map_err(EngineError::Setup)?;
    Ok(Some((Arc::new(config), managed)))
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
    indexmap::IndexMap<SeriesKey, Window>,
    std::collections::VecDeque<serde_json::Value>,
    SeriesEntries,
);

fn take_live(recorder: &mut Recorder) -> Option<LiveWindow> {
    recorder.flush_studio_points();
    Some((
        std::mem::take(recorder.window.as_mut()?),
        std::mem::take(&mut recorder.recent_errors),
        std::mem::take(&mut recorder.entries),
    ))
}

fn publish_live(recorder: &mut Recorder, live: &std::sync::mpsc::Sender<LiveWindow>) {
    if let Some(window) = take_live(recorder) {
        let _ = live.send(window);
    }
}

/// Feed the one-second reporter between its deadlines. Two independent
/// one-second timers can otherwise give it an empty window followed by two.
/// Smaller sink batches also spread out the work of encoding and sending rows.
async fn stream_generator(
    recorder: Rc<RefCell<Recorder>>,
    live: std::sync::mpsc::Sender<LiveWindow>,
    start: Instant,
) {
    let period = Duration::from_millis(100);
    let mut timer = tokio::time::interval_at((start + period / 2).into(), period);
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        timer.tick().await;
        let mut recorder = recorder.borrow_mut();
        // Keep cumulative histograms on the worker for the final merge.
        // The live distributed charts only consume interval totals.
        // Preserve points collected since the most recent scatter flush
        // before the independent generator timer takes the interval.
        recorder.flush_studio_points();
        if let Some(window) = recorder.window.as_mut().filter(|w| !w.is_empty()) {
            let window = std::mem::take(window);
            let errors = std::mem::take(&mut recorder.recent_errors);
            let _ = live.send((window, errors, SeriesEntries::new()));
        }
        recorder.hand_over(Handover::Periodic);
    }
}

pub(crate) enum Report {
    GeneratorStarted { instant: Instant },
    FirstUser { instant: Instant },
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
        if !recorder.studio_details
            && let Some(live) = live
        {
            publish_live(recorder, &live);
            let _ = report.send(Report::FirstRequest);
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

const SCATTER_PERIOD: Duration = Duration::from_millis(40);

/// One ordered stream per Studio worker. The timestamp is the last whole
/// interval closed by this handoff. A gap means no samples in the intervening
/// seconds: recording a sample itself closes any previous window first.
pub(crate) struct StudioStream {
    start: Arc<OnceLock<u64>>,
    through: u64,
    sender: std::sync::mpsc::Sender<(u64, LiveWindow)>,
}

impl StudioStream {
    fn channel(receivers: &mut Vec<reporter::StudioReceiver>) -> Self {
        let (sender, receiver) = std::sync::mpsc::channel();
        let start = Arc::new(OnceLock::new());
        receivers.push(reporter::StudioReceiver::new(receiver, start.clone()));
        Self {
            start,
            through: 0,
            sender,
        }
    }

    // Setup, load and teardown run sequentially. A future phase must never
    // hold up the current one or contribute samples to a previous interval.
    fn activate(&mut self, progress: &Progress) {
        self.through = *self.start.get_or_init(|| {
            progress
                .first_user
                .get()
                .map_or(0, |first| first.elapsed().as_secs())
        });
    }
}

impl Recorder {
    fn finish_studio(&mut self) {
        self.close_studio_interval();
        self.close_studio_through(u64::MAX);
        self.studio.take();
    }

    pub(crate) fn close_studio_interval(&mut self) {
        if let Some(first) = self.progress.first_user.get() {
            self.close_studio_through(first.elapsed().as_secs());
        }
    }

    fn close_studio_through(&mut self, second: u64) {
        if self
            .studio
            .as_ref()
            .is_none_or(|stream| second <= stream.through)
        {
            return;
        }
        if let Some(window) = take_live(self) {
            let stream = self.studio.as_mut().unwrap();
            stream.through = second;
            let _ = stream.sender.send((second, window));
        }
    }
}

async fn stream_studio(recorder: Rc<RefCell<Recorder>>, mut scatter: Option<ScatterSubscription>) {
    loop {
        // Generator reporting has its own timer. Sleep until a series is
        // requested instead of waking every worker at 25 Hz while idle.
        if let Some(subscription) = &mut scatter
            && recorder.borrow().studio.is_none()
            && recorder.borrow().scatter.is_none()
        {
            if subscription.changed().await.is_err() {
                return;
            }
            recorder.borrow_mut().scatter = subscription.borrow_and_update().clone();
            continue;
        }
        tokio::time::sleep(SCATTER_PERIOD).await;
        let mut recorder = recorder.borrow_mut();
        recorder.flush_studio_points();
        // Keep reporting idle workers, too.
        recorder.close_studio_interval();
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
pub use bt_sink::ScatterSeries;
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
            max_users: None,
            thresholds: Vec::new(),
            threshold_warmup: None,
            duration: Duration::ZERO,
            profile: None,
            metrics_precision: MetricsPrecision::default(),
            save_failed_response_bodies: true,
            setup: Vec::new(),
            teardown: Vec::new(),
            sequence: false,
            workloads: program
                .flows
                .keys()
                .filter(|id| flow.is_none_or(|f| f == id.as_str()))
                .map(|flow| Workload {
                    max_iterations: None,
                    max_users: None,
                    name: flow.clone(),
                    flow: flow.clone(),
                    shape: Shape::Closed {
                        users: Vec::new(),
                        loops: Some(1),
                        user_duration: None,
                        pacing: None,
                    },
                    new_user_each_iteration: false,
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

    // A flow entry with its own profile runs a flow compiled for its test only.
    if let Some(w) = test
        .workloads
        .iter()
        .find(|w| !program.flows.contains_key(&w.flow))
    {
        return Err(EngineError::Plan(format!(
            "test `{test_name}` was not compiled with the profile of its flow entry `{}`; compile it for this test",
            w.name
        )));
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
    let test_limit = test.max_users.map(worker::user_limit);
    let limits: Arc<[worker::UserLimits]> = test
        .workloads
        .iter()
        .map(|w| worker::UserLimits {
            iterations: w.max_iterations.map(worker::IterationLimit::new),
            flow: w.max_users.map(worker::user_limit),
            test: test_limit.clone(),
        })
        .collect();
    let slots: Arc<[worker::SlotNumbers]> =
        test.workloads.iter().map(|_| Default::default()).collect();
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
    // Started browsers stop when this function returns, also on an early error.
    let (browser, mut managed) = match browser_config(&program, test, options, &stop)? {
        Some((config, managed)) => (Some(config), managed),
        None => (None, None),
    };
    let script_runtime = (!program.scripts.is_empty()).then(|| {
        crate::script::Runtime::for_run(&program.script_dir, stop.clone(), browser.clone())
    });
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
    // Each flow's users connect with the TLS settings of the profile it runs with: flow
    // entries of one test may name different profiles. Flows with the same settings share one
    // configuration. Only the flows this test reaches are set up, so a client certificate of a
    // profile only another test uses need not exist here.
    let mut configs: std::collections::HashMap<&crate::program::TlsSettings, Arc<Tls>> =
        Default::default();
    let mut tls = std::collections::HashMap::new();
    let reached = test
        .workloads
        .iter()
        .map(|w| &w.flow)
        .chain(&test.setup)
        .chain(&test.teardown);
    for (id, flow) in reached.filter_map(|id| program.flows.get_key_value(id)) {
        if tls.contains_key(id) {
            continue;
        }
        let config = match configs.get(&flow.tls) {
            Some(config) => config.clone(),
            None => {
                let client = flow
                    .tls
                    .client_certificate
                    .as_ref()
                    .map(|(cert, key)| client_certificate(cert, key))
                    .transpose()
                    .map_err(EngineError::Setup)?;
                let verify = options.verify_tls || flow.tls.verify_certificates;
                let config =
                    Arc::new(Tls::new(versions, !verify, client).map_err(EngineError::Setup)?);
                configs.insert(&flow.tls, config.clone());
                config
            }
        };
        tls.insert(id.clone(), config);
    }
    let tls = Arc::new(tls);
    let script_stop = Arc::new(AtomicBool::new(false));

    let schedule_now = || {
        options
            .pause
            .as_deref()
            .map_or_else(Instant::now, crate::Pause::schedule_now)
    };
    let mut started = schedule_now();
    let run_started = Instant::now();
    let start_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    if let Some(runtime) = &script_runtime {
        runtime.test_started_ms.store(start_ms, Ordering::Relaxed);
    }
    let events = options.events || options.live;
    if events && !options.validate && options.run_details {
        bt_live::event(
            &serde_json::json!({"type":"runClock","startMs":start_ms,"metricsPrecision":precision}),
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
    let mut mirror = None;
    let mut wants = Wants::default();
    for (sink, &role) in options.sinks.iter().zip(&roles) {
        if options.validate && matches!(role, Role::Database { .. } | Role::Mirror) {
            continue;
        }
        if role == Role::Mirror {
            let independent = RunInfo {
                stop: Arc::new(AtomicBool::new(false)),
                ..run_info
            };
            match sink.start(&independent) {
                Ok(started) => opened.push((role, started)),
                Err(reason) => {
                    mirror = Some(Err(reason));
                    continue;
                }
            }
        } else {
            opened.push((role, sink.start(&run_info).map_err(EngineError::Sink)?));
        }
        let more = sink.wants();
        wants.error_details |= more.error_details;
        wants.response_bodies |= more.response_bodies;
    }
    // Workers have not started yet. Publish the real baseline even when an open
    // workload schedules its first arrival several seconds into the run.
    let vu_origin = Instant::now();
    let vu_wall = std::time::SystemTime::now();
    for (role, sink) in &opened {
        if matches!(role, Role::Database { .. } | Role::Mirror) {
            sink.users(bt_sink::Users {
                at: vu_wall,
                active: 0,
                started: 0,
                finished: 0,
            });
        }
    }
    let counts_users = opened
        .iter()
        .any(|(role, _)| matches!(role, Role::Database { .. } | Role::Mirror));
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
    let tag_rules: Vec<_> = rules
        .iter()
        .enumerate()
        .filter(|(_, rule)| !rule.tags.is_empty())
        .map(|(i, r)| (i, r.clone()))
        .collect();
    let retain_summary = !rules.is_empty()
        || !roles.contains(&Role::Database { local: false })
        || events
        || roles.iter().any(|role| matches!(role, Role::Csv { .. }));
    let warmup = test.threshold_warmup.filter(|_| !options.validate);
    // A duration override can leave no measurement window. Keep the warm-up
    // active through teardown even if the hard stop and warm-up would race.
    let reachable_warmup = warmup.filter(|&w| w < test.duration);
    let warmup_ended = Arc::new(OnceLock::new());
    let warmup_record = || {
        warmup.map(|_| Warmup {
            ended: warmup_ended.clone(),
            entries: SeriesEntries::new(),
        })
    };
    if let Some(warmup) = warmup
        && warmup >= test.duration
        && !rules.is_empty()
    {
        eprintln!(
            "warning: the thresholds leave out the first {} of the load, and this run lasts {}: no sample is left for them",
            bt_plan::duration::format(warmup),
            bt_plan::duration::format(test.duration)
        );
    }
    crate::startup::phase("results store ready");

    let (live_sender, live_receiver) = std::sync::mpsc::channel::<LiveWindow>();
    let live_sender = events.then_some(live_sender);
    let (report, signals) = std::sync::mpsc::channel();

    let print = !(options.quiet || options.validate || options.events || csv_stdout);
    let final_tick = events && !options.validate;
    let capture_baseline =
        !options.validate && (final_tick || roles.contains(&Role::Database { local: true }));
    let track_rpm = capture_baseline
        || rules
            .iter()
            .any(|r| r.metric == bt_plan::model::ThresholdMetric::PeakRpm);
    let range_details = final_tick && options.run_details;
    let mut studio_receivers = Vec::new();
    let mut channel = || StudioStream::channel(&mut studio_receivers);
    let setup_stream = (range_details && !test.setup.is_empty()).then(&mut channel);
    let mut studio_streams: Vec<_> = (0..plans.len())
        .filter(|_| range_details)
        .map(|_| channel())
        .collect();
    let teardown_stream = (range_details && !test.teardown.is_empty()).then(channel);
    let users_to = counts_users.then(|| sinks.clone());
    let report = Arc::new(report);
    let progress = Arc::new(Progress {
        text_workers: print.then(Default::default),
        user_samples: counts_users
            .then(|| std::sync::Mutex::new(crate::metrics::UserSamples::new(vu_origin, vu_wall))),
        first_user_signal: if final_tick || users_to.is_some() {
            Arc::downgrade(&report)
        } else {
            Default::default()
        },
        warmup_ended: warmup.map(|_| warmup_ended.clone()),
        ..Progress::default()
    });
    if options.validate && !events && !csv_stdout {
        println!(
            "  {:4} {:>11} {:>9} {:>12}  Name",
            "Result", "Status/kind", "Time", "Received"
        );
    }
    let reporter = if !print && users_to.is_none() && !events {
        None
    } else {
        Some(
            Reporter {
                text_period: options
                    .progress_interval
                    .unwrap_or(Duration::from_secs(5))
                    .max(Duration::from_secs(1)),
                progress: progress.clone(),
                users_to,
                live_receiver,
                studio_receivers,
                signals,
                events,
                final_tick,
                distributed: options.step_barrier.is_some(),
                range_details,
                precision,
                run_started,
                browsers: match (&browser, &managed) {
                    (None, _) => Browsers::None,
                    (Some(_), None) => Browsers::External,
                    (Some(_), Some(managed)) => Browsers::Managed(managed.servers.pids()),
                },
            }
            .spawn(),
        )
    };

    // A worker can be assigned only setup or teardown, or wait a long time
    // for the first scheduled user. Sample from its first released step.
    let step_barrier: Option<StepBarrier> = options.step_barrier.clone().map(|wait| {
        let signal = report.clone();
        let started = std::sync::Once::new();
        let ended = warmup_ended.clone();
        Arc::new(move |group: &str, index| {
            let load_elapsed = wait(group, index);
            // This generator may have finished early or only run lifecycle flows.
            if group == "teardown" && reachable_warmup.is_some_and(|w| load_elapsed >= w) {
                let _ = ended.set(std::time::SystemTime::now());
            }
            started.call_once(|| {
                let _ = signal.send(Report::GeneratorStarted {
                    instant: Instant::now(),
                });
            });
            load_elapsed
        }) as StepBarrier
    });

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
        recorder.borrow_mut().warmup = warmup_record();
        recorder.borrow_mut().tag_rules = tag_rules.clone();
        recorder.borrow_mut().track_rpm = track_rpm;
        recorder.borrow_mut().retry = program.has_flows();
        recorder.borrow_mut().json = options.events;
        recorder
            .borrow_mut()
            .set_sinks(worker_sinks(plans.len()), wants);
        if !options.validate {
            let mut recorder = recorder.borrow_mut();
            recorder.sampler_name_rewrites = program.sampler_name_rewrites.clone();
            recorder.studio_details = range_details;
            recorder.all_scatter = scatter.is_none();
            recorder.window = events.then(Default::default);
            first_request_handover(&mut recorder, live_sender.clone(), report.as_ref().clone());
        }
        let scripts = checked.take().map(|engine| Rc::new(RefCell::new(engine)));
        let worker = Worker {
            schedule_stop: crate::exec::RunStop::for_schedule(stop.clone(), script_stop.clone()),
            script_stop: script_stop.clone(),
            run_stop: crate::exec::RunStop::new(stop.clone()),
            pause: options.pause.clone(),
            schedule: None,
            local_hard_stop: None,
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
            browser: browser.clone(),
            users: next_user.clone(),
            gates: None,
            step_barrier: step_barrier.clone(),
            limits: limits.clone(),
            slots: slots.clone(),
            failure: Default::default(),
            browsers: Default::default(),
        };
        let local = tokio::task::LocalSet::new();
        if let Some(mut stream) = setup_stream {
            stream.activate(&progress);
            recorder.borrow_mut().studio = Some(stream);
        }
        if range_details || (options.step_barrier.is_some() && scatter.is_some()) {
            local.spawn_local(stream_studio(recorder.clone(), scatter.clone()));
        }
        local.block_on(&runtime, worker.lifecycle(&test.setup, false));
        if range_details {
            recorder.borrow_mut().finish_studio();
        } else if let Some(live) = &live_sender {
            publish_live(&mut recorder.borrow_mut(), live);
        }
        Some((runtime, local, worker, recorder, plans.len()))
    };
    // Workload durations start after setup, rather than consuming the setup time.
    let load_elapsed = match &step_barrier {
        Some(wait) if !plans.is_empty() => wait("flows", 0),
        _ => Duration::ZERO,
    };
    let workload_start = if lifecycle.is_some() || options.step_barrier.is_some() {
        started = schedule_now();
        Instant::now()
    } else {
        run_started
    };

    if range_details {
        for stream in &mut studio_streams {
            stream.activate(&progress);
        }
        let workload_start_ms =
            start_ms + workload_start.duration_since(run_started).as_millis() as u64;
        bt_live::event(
            &serde_json::json!({"type":"workloadStarted","startMs":workload_start_ms,"durationSeconds":test.duration.as_secs_f64()}),
        );
    }

    let schedule = if options.validate {
        None
    } else {
        Some(Arc::new(
            schedule::Schedule::new((started + test.duration).into(), options.pause.clone())
                .map_err(|e| EngineError::Setup(format!("cannot start workload scheduler: {e}")))?,
        ))
    };
    let warmup_end = schedule
        .as_ref()
        .filter(|_| !plans.is_empty())
        .zip(reachable_warmup)
        .map(|(schedule, warmup)| {
            let left = warmup.saturating_sub(load_elapsed);
            schedule.note_at((started + left).into(), warmup_ended.clone())
        });
    let handles: Vec<_> = plans
        .into_iter()
        .enumerate()
        .map(|(index, tasks)| {
            let tag_rules = tag_rules.clone();
            let sinks = worker_sinks(index);
            let studio = studio_streams.pop();
            let scatter = scatter.clone();
            let script_stop = script_stop.clone();
            let (json, live_to) = (options.events, live_sender.clone());
            let report = report.as_ref().clone();
            let (program, tls, progress, stop, test_name) = (
                program.clone(),
                tls.clone(),
                progress.clone(),
                stop.clone(),
                test_name.clone(),
            );
            let (validate, next_user, gates, limits) = (
                options.validate,
                next_user.clone(),
                gates.clone(),
                limits.clone(),
            );
            let validation_test = validation_test.clone();
            let slots = slots.clone();
            let script_runtime = script_runtime.clone();
            let browser = browser.clone();
            let pause = options.pause.clone();
            let step_barrier = step_barrier.clone();
            let schedule = schedule.clone();
            let warmup = warmup_record();
            std::thread::spawn(move || -> (Recorder, Option<String>) {
                let _cancel_on_panic = CancelOnWorkerPanic(stop.clone());
                let recorder = Rc::new(RefCell::new(Recorder::new(
                    progress.clone(),
                    validate && !csv_stdout,
                    precision,
                )));
                recorder.borrow_mut().retain_summary = retain_summary;
                recorder.borrow_mut().warmup = warmup;
                if !validate {
                    recorder.borrow_mut().sampler_name_rewrites =
                        program.sampler_name_rewrites.clone();
                }
                recorder.borrow_mut().tag_rules = tag_rules.clone();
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
                    schedule_stop: crate::exec::RunStop::for_schedule(
                        stop.clone(),
                        script_stop.clone(),
                    ),
                    script_stop,
                    run_stop: crate::exec::RunStop::new(stop.clone()),
                    pause,
                    local_hard_stop: schedule
                        .as_ref()
                        .map(|_| crate::exec::LocalSignal::default()),
                    schedule,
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
                    browser,
                    users: next_user,
                    gates,
                    step_barrier,
                    limits,
                    slots,
                    failure: Default::default(),
                    browsers: Default::default(),
                });
                if events {
                    let mut recorder = recorder.borrow_mut();
                    recorder.json = json;
                    recorder.studio = studio;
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
                    let hard_stop_forwarder = worker
                        .schedule
                        .as_ref()
                        .zip(worker.local_hard_stop.as_ref())
                        .map(|(schedule, local)| {
                            let end = schedule.hard_stop.end.clone();
                            let local = local.clone();
                            tokio::task::spawn_local(async move {
                                end.wait().await;
                                local.trigger();
                            })
                        });
                    // For the live view: what this thread saw in the last second.
                    let distributed = worker.step_barrier.is_some();
                    let live = live_to.clone().filter(|_| !validate).map(|live_to| {
                        let recorder = recorder.clone();
                        if range_details {
                            return tokio::task::spawn_local(stream_studio(recorder, scatter));
                        }
                        tokio::task::spawn_local(async move {
                            if distributed {
                                if scatter.is_some() {
                                    tokio::select! {
                                        _ = stream_studio(recorder.clone(), scatter) => (),
                                        _ = stream_generator(recorder.clone(), live_to, workload_start) => (),
                                    }
                                    return;
                                }
                                return stream_generator(recorder, live_to, workload_start).await;
                            }
                            loop {
                                tokio::time::sleep(Duration::from_secs(1)).await;
                                publish_live(&mut recorder.borrow_mut(), &live_to);
                            }
                        })
                    });
                    // The generator stream already hands off its own sink batches.
                    let handover = (has_sinks && !(distributed && live.is_some())).then(|| {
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
                        // An open-model arrival loop has its own, larger task state.
                        // Don't reserve that space in every closed user.
                        let handle = match task {
                            Task::User {
                                workload,
                                after,
                                until,
                            } => tokio::task::spawn_local(async move {
                                user.closed_user(workload, after, until).await;
                                user.task_ended(workload).await;
                            }),
                            Task::Arrivals { workload, share } => {
                                tokio::task::spawn_local(async move {
                                    user.arrivals(workload, share).await;
                                    user.task_ended(workload).await;
                                })
                            }
                        };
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
                    if let Some(forwarder) = hard_stop_forwarder {
                        forwarder.abort();
                    }
                    if let Some(handover) = handover {
                        handover.abort();
                    }
                    if let Some(live) = live {
                        live.abort();
                        if range_details {
                            // Include the last partial second, then disconnect this worker.
                            recorder.borrow_mut().finish_studio();
                        } else if let Some(sender) = live_to {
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
    // Teardown time cannot finish a warm-up. Distributed teardown gets the
    // global load duration at its barrier, even if the local load was shorter.
    drop(warmup_end);
    if let Some((runtime, local, worker, recorder, _)) = lifecycle {
        if let Some(mut stream) = teardown_stream {
            stream.activate(&progress);
            recorder.borrow_mut().studio = Some(stream);
        }
        local.block_on(&runtime, worker.lifecycle(&test.teardown, true));
        if range_details {
            recorder.borrow_mut().finish_studio();
        } else if let Some(live) = &live_sender {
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
    // Every user has ended, and the last tick has measured the browsers: they can go.
    if let Some(managed) = &mut managed {
        // How they stop does not change the run's results; one that ended during the run is in
        // `died`.
        let _ = managed.servers.stop();
        failures.extend(managed.died.lock().unwrap().take());
    }
    let mut written = None;
    let mut csv_written = None;
    // Every worker has handed over its last batch, and the reporter has sent its last count.
    match Arc::into_inner(sinks) {
        Some(sinks) => {
            for (role, sink) in sinks {
                let outcome = sink.finish();
                match role {
                    Role::Mirror => mirror = Some(outcome),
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
    let incomplete = if failure.is_some() {
        Some("a worker failed")
    } else if merged.script_errors > 0
        || matches!(written, Some(Err(_)))
        || matches!(csv_written, Some(Err(_)))
    {
        Some("run or result collection failed")
    } else {
        None
    };
    let measured = merged
        .warmup
        .take()
        .map(|warmup| crate::metrics::without_warmup(&merged.entries, &warmup.entries, precision));
    let series = measured.as_ref().unwrap_or(&merged.entries);
    if let Some(send) = options.send_statistics {
        send(crate::metrics::distributed::snapshot(
            series,
            &merged.tag_stats,
        ));
    }
    let scoped = crate::thresholds::scoped_requests(
        series,
        rules,
        capture_baseline && incomplete.is_none(),
        incomplete,
    );
    let (entries, event_rows) = merged.finish_entries(elapsed, final_tick);
    let dropped_arrivals = progress.dropped_arrivals.load(Ordering::Relaxed);
    let threshold_dropped_arrivals = progress.measured_drops();
    let measured = measured.map(|series| crate::metrics::pool_names(series, precision));
    let mut thresholds = crate::thresholds::evaluate(
        measured.as_ref().unwrap_or(&entries),
        precision,
        rules,
        threshold_dropped_arrivals,
        capture_baseline && incomplete.is_none(),
        incomplete,
    );
    thresholds.results.extend(scoped.results);
    thresholds.results.extend(crate::thresholds::tagged(
        rules,
        &merged.tag_stats,
        incomplete,
    ));
    thresholds.baseline.extend(scoped.baseline);
    Ok(Summary {
        validation: options.validate,
        thresholds,
        threshold_warmup: warmup,
        metrics_precision: precision,
        max_users: progress.max_users.load(Ordering::Relaxed),
        written,
        mirror,
        csv_written,
        failure,
        entries,
        event_rows,
        requests: progress.requests.load(Ordering::Relaxed),
        errors: progress.errors.load(Ordering::Relaxed),
        browser_errors: progress.browser_errors.load(Ordering::Relaxed),
        request_bytes: merged.request_bytes,
        script_errors: merged.script_errors,
        interrupted: merged.interrupted,
        elapsed,
        dropped_arrivals,
        threshold_dropped_arrivals,
        time_to_first_byte: crate::startup::time_to_first_byte(),
        startup_phases: crate::startup::phases(),
        browser_resources: match (&browser, &managed) {
            (None, _) => None,
            (Some(_), None) => Some("external"),
            (Some(_), Some(_)) => Some("measured"),
        },
        server_limits: false,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::{Kind, Sample};

    #[test]
    fn studio_batches_custom_timings_once_per_second_from_startup() {
        let mut recorder = Recorder::new(Default::default(), false, MetricsPrecision::Milliseconds);
        recorder.window = Some(Default::default());
        recorder.studio_details = true;
        let (sender, received) = std::sync::mpsc::channel();
        recorder.studio = Some(StudioStream {
            start: Default::default(),
            through: 0,
            sender,
        });
        for ms in (40..=2000).step_by(40) {
            recorder.close_studio_through(ms / 1000);
            recorder.record(&Sample::new(Kind::Custom, "Dummy"));
        }
        let counts: Vec<_> = received
            .try_iter()
            .map(|(through, (window, _, entries))| {
                let count = window.values().next().unwrap().count;
                assert_eq!(entries.values().next().unwrap().count, count);
                (through, count)
            })
            .collect();
        assert_eq!(counts, [(1, 24), (2, 25)]);
        assert_eq!(recorder.entries.values().next().unwrap().count, 1);
    }

    #[test]
    fn recording_closes_the_previous_second_even_when_the_worker_timer_is_late() {
        let mut recorder = Recorder::new(Default::default(), false, MetricsPrecision::Milliseconds);
        recorder.window = Some(Default::default());
        let (sender, received) = std::sync::mpsc::channel();
        recorder.studio = Some(StudioStream {
            start: Default::default(),
            through: 0,
            sender,
        });
        recorder.record(&Sample::new(Kind::Custom, "before"));
        recorder
            .progress
            .first_user
            .set(Instant::now() - Duration::from_secs(3))
            .unwrap();
        recorder.record(&Sample::new(Kind::Custom, "after"));
        let (through, (_, _, entries)) = received.try_recv().unwrap();
        assert!(through >= 3);
        assert_eq!(entries.keys().next().unwrap().1, "before");
        assert_eq!(recorder.entries.keys().next().unwrap().1, "after");
        assert!(received.try_recv().is_err());
    }
}

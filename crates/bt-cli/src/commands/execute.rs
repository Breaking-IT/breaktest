//! `bt validate` and `bt run`: both load the project and run it through [`execute`].
use super::Format;
use crate::{parameters, project};
use bt_live::{eprintln, println};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(clap::Args)]
pub struct Validate {
    /// A project folder, breaktest.config.ts, .btz or cloud://[project/]scenario[@version].
    #[arg(default_value = ".")]
    project: PathBuf,
    #[command(flatten)]
    target: Target,
    /// Wait for `vu.sleep` pauses and the waits between `vu.retry` attempts as a load run
    /// would. By default a validation run skips them and runs as fast as possible. A
    /// workload's `pacing` never applies to a validation run.
    #[arg(long)]
    think_time: bool,
    /// Print the values of the secrets the flows read in their `inputs` events: for Studio's
    /// "Save as HTTP flow", which keeps them in memory; never for logs or CI.
    #[arg(long, hide = true)]
    secret_inputs: bool,
    /// Validate a flow by exact name or ID. Run `bt list flows` to see both.
    #[arg(long, conflicts_with = "test")]
    flow: Option<String>,
    /// Start all selected flows concurrently.
    #[arg(long)]
    parallel: bool,
    /// Browser flows: capture the page's frames as the flow runs, for a filmstrip along the
    /// request waterfall (`filmstripFrame` events with --events). Small JPEGs of the frames
    /// that changed, at most 10 a second and 600 per flow.
    #[arg(long)]
    filmstrip: bool,
}

impl Validate {
    pub fn run(self, format: Format) -> ExitCode {
        let Self {
            project,
            mut target,
            think_time,
            secret_inputs,
            flow,
            parallel,
            filmstrip,
        } = self;
        target.events |= matches!(format, Format::Json);
        target.filmstrip = filmstrip;
        execute(
            &project,
            target,
            Default::default(),
            None,
            true,
            Progress {
                quiet: true,
                interval: None,
            },
            None,
            Default::default(),
            think_time,
            secret_inputs,
            flow,
            parallel,
        )
    }
}

#[derive(clap::Args)]
pub struct Run {
    /// A project folder, breaktest.config.ts, .btz or cloud://[project/]scenario[@version].
    #[arg(default_value = ".")]
    project: PathBuf,
    #[command(flatten)]
    target: Target,
    /// Worker threads. Default: one per core.
    #[arg(long)]
    workers: Option<usize>,
    #[command(flatten)]
    progress: Progress,
    #[command(flatten)]
    store: Store,
    #[command(flatten)]
    load: Load,
    #[command(flatten)]
    fleet: super::generator::cli::Fleet,
    #[command(flatten)]
    sources: super::network::Sources,
}

#[derive(clap::Args)]
struct Progress {
    /// No progress lines while running.
    #[arg(long)]
    quiet: bool,
    /// Time between console progress rows, e.g. 10s or 1m (minimum 1s).
    /// Defaults to 5s locally and every generator tick for distributed runs.
    #[arg(long = "progress-interval", value_parser = parse_progress_interval)]
    interval: Option<std::time::Duration>,
}

fn parse_progress_interval(text: &str) -> Result<std::time::Duration, String> {
    let interval = bt_plan::duration::parse(text)?;
    if interval.as_secs() == 0 {
        return Err("progress interval must be at least 1s".into());
    }
    if std::time::Instant::now().checked_add(interval).is_none() {
        return Err("progress interval is too large".into());
    }
    Ok(interval)
}

impl Run {
    fn distributed(self, format: Format) -> Result<bool, Box<dyn std::error::Error + Send + Sync>> {
        let Self {
            project,
            target,
            workers,
            progress,
            mut store,
            load,
            fleet,
            sources,
        } = self;
        if !sources.ips.is_empty() {
            return Err("Use sourceIps on each generator in --lg-file or --lg-config instead of --source-ip for distributed runs".into());
        }
        let test = target
            .test
            .as_deref()
            .ok_or("Distributed runs require --test")?;
        if store.no_db
            || store.url.is_some()
            || store.run_id.is_some()
            || store.token.is_some()
            || store.admin_token.is_some()
        {
            return Err("Distributed runs require the controller results database. Use --results-dir to change its location.".into());
        }
        if target.cloud_source.cloud
            || target.cloud_source.cloud_required
            || project.to_string_lossy().starts_with("cloud://")
        {
            return Err(
                "Distributed runs require a local project or .btz without Cloud publishing".into(),
            );
        }
        if target.csv.is_some()
            || !target.data_files.is_empty()
            || !target.secrets.is_empty()
            || target.secret_file.is_some()
            || !target.browser_endpoints.is_empty()
            || target.viewport.is_some()
            || target.network.is_some()
            || target.browser.headed
        {
            return Err("Distributed runs do not support --csv, --data-file, --secret, --secret-file, --browser-endpoint, --viewport, --network or --headed".into());
        }
        let params = parameters::configuration(target.param_file.as_deref(), &target.parameters)?;
        store.outputs.prepare(None)?;
        let root = store
            .results_dir
            .unwrap_or_else(|| bt_results::directory(&project));
        let mut request = serde_json::json!({
            "type":"start","path":project,"test":test,"name":store.run_name,"description":store.description,"resultsDir":root,
            "params":params,"profile":target.profile,"strictSourceIps":sources.strict,
            "monitoringSecretsFile":target.monitoring_secrets_file,
            "load":{"duration":load.duration.map(bt_plan::duration::Dur),"users":load.users,"ramp":load.ramp_up.map(bt_plan::duration::Dur),"rate":load.rate,"workload":load.workload},
            "workerOptions":{"workers":workers,"on-error":target.on_error,"verify-tls":target.verify_tls,"base-url":target.base_url,
                "users-per-browser":target.users_per_browser,"browser-low-memory":target.browser.low_memory,
                "db-error-details":store.error_details,"db-response-bodies":store.response_bodies,
                "db-queue-mb":(store.queue_mb!=1024).then_some(store.queue_mb)}
        });
        // A run using just the defaults stays compatible with older generators.
        if let Some(options) = request["workerOptions"].as_object_mut() {
            options.retain(|key, v| match key.as_str() {
                "users-per-browser" => v != 50,
                "db-error-details" => v != true,
                "verify-tls" => v == true,
                _ => !v.is_null(),
            });
        }
        let result = fleet.run(
            request,
            progress.quiet,
            progress.interval,
            target.events || matches!(format, Format::Json),
            target.control,
        )?;
        store.outputs.write(
            &root,
            result["id"].as_str().ok_or("Missing distributed run ID")?,
        )?;
        Ok(result["status"] == "finished")
    }
    pub fn run(self, format: Format) -> ExitCode {
        if self.fleet.enabled() {
            return match self.distributed(format) {
                Ok(true) => ExitCode::SUCCESS,
                Ok(false) => ExitCode::FAILURE,
                Err(e) => super::failed(format!("error: {e}")),
            };
        }
        let Self {
            project,
            mut target,
            workers,
            progress,
            store,
            fleet: _,
            sources,
            load,
        } = self;
        target.events |= matches!(format, Format::Json);
        let overrides = bt_engine::Overrides {
            users: load.users,
            ramp_up: load.ramp_up,
            duration: load.duration,
            rate: load.rate,
            workload: load.workload,
        };
        execute(
            &project,
            target,
            sources,
            workers,
            false,
            progress,
            Some(store),
            overrides,
            false,
            false,
            None,
            false,
        )
    }
}

/// Where results go besides the screen.
#[derive(clap::Args)]
struct Store {
    #[command(flatten)]
    capture: super::publish::Capture,
    #[command(flatten)]
    outputs: super::report::Outputs,
    /// Local results root. Defaults to results/ beside the project.
    #[arg(long, conflicts_with_all = ["url", "no_db"])]
    results_dir: Option<PathBuf>,
    /// Disable the local result database.
    #[arg(long, conflicts_with = "url")]
    no_db: bool,
    /// Display name for the stored run. Defaults to the selected test.
    #[arg(long)]
    run_name: Option<String>,
    /// Notes about this execution, included in Markdown and GitHub job summaries.
    #[arg(long, default_value = "")]
    description: String,
    /// Write results to this BreakTest DB, for example http://localhost:8099.
    #[arg(long = "db-url", env = "BT_DB_URL")]
    url: Option<String>,
    /// Run to write to. The platform supplies it; with --db-admin-token a new run is created.
    #[arg(long = "db-run-id", env = "BT_DB_RUN_ID")]
    run_id: Option<String>,
    /// Producer token, or up to four comma-separated lane tokens. Prefer BT_DB_TOKEN.
    /// BT_DB_WRITER_LANES defaults to auto, adapting to available cores and queued data.
    /// Set it to 1 through 4 for fixed parallelism, capped by the number of tokens.
    #[arg(long = "db-token", env = "BT_DB_TOKEN", hide_env_values = true)]
    token: Option<String>,
    /// Admin token of the store: creates the run instead of expecting an existing one.
    #[arg(
        long = "db-admin-token",
        env = "BREAKTEST_DB_ADMIN_TOKEN",
        hide_env_values = true
    )]
    admin_token: Option<String>,
    /// Location name stored with every result.
    #[arg(long, env = "BT_DB_LOCATION", default_value = "Local")]
    location: String,
    /// Name of this load generator. Default: the host name.
    #[arg(long = "node-name", env = "BT_DB_NODE_NAME")]
    node_name: Option<String>,
    /// Store failed HTTP exchange details. Failure counts are always written.
    #[arg(long = "db-error-details", env = "BT_DB_ERROR_DETAILS", action = clap::ArgAction::Set, default_value_t = true)]
    error_details: bool,
    /// Store the response body of failed requests, whatever the test's
    /// `saveFailedResponseBodies` says. Without a value: true.
    #[arg(long = "db-response-bodies", env = "BT_DB_RESPONSE_BODIES", num_args = 0..=1,
        require_equals = true, default_missing_value = "true")]
    response_bodies: Option<bool>,
    /// Memory in MiB for results not yet delivered to the DB; the run fails when the store falls further behind.
    #[arg(long = "db-queue-mb", env = "BT_DB_QUEUE_MB", default_value_t = 1024, value_parser = clap::value_parser!(u64).range(1..=1 << 30))]
    queue_mb: u64,
}

/// Change the load without editing the project.
#[derive(clap::Args)]
struct Load {
    /// Closed flows of the test: this many users (replaces their `stages`).
    #[arg(long)]
    users: Option<u32>,
    /// Closed flows of the test: start the users over this time, for example 1m.
    #[arg(long = "ramp-up", value_parser = bt_plan::duration::parse)]
    ramp_up: Option<std::time::Duration>,
    /// How long the test runs, for example 10m (replaces its `duration`).
    #[arg(long, value_parser = bt_plan::duration::parse)]
    duration: Option<std::time::Duration>,
    /// Open flows of the test: arrivals at this rate, for example 20/s (replaces their `stages`).
    #[arg(long, value_parser = bt_plan::duration::parse_rate)]
    rate: Option<f64>,
    /// Apply --users, --ramp-up and --rate to this flow of the test only (by its name).
    #[arg(long)]
    workload: Option<String>,
}

#[derive(clap::Args)]
struct Target {
    #[command(flatten)]
    cloud_source: super::cloud::Source,
    /// Override the HTTP and browser base URL for relative requests in every flow.
    #[arg(long)]
    base_url: Option<String>,
    /// Replace a profile data file for this execution (repeatable). Keep the file extension.
    #[arg(long = "data-file", value_name = "PROJECT_PATH=LOCAL_FILE")]
    data_files: Vec<String>,
    /// Configuration input as NAME=VALUE (repeatable), read by `env()`; overrides
    /// --param-file and earlier flags.
    #[arg(long = "param", value_name = "NAME=VALUE")]
    parameters: Vec<String>,
    /// Configuration inputs from a JSON name/value mapping.
    #[arg(long, value_name = "FILE")]
    param_file: Option<PathBuf>,
    /// Runtime secret binding as NAME=VALUE (repeatable), read by `vu.secret()`; never used to
    /// evaluate or pack the configuration. Overrides --secret-file.
    #[arg(long = "secret", value_name = "NAME=VALUE")]
    secrets: Vec<String>,
    /// Runtime secret bindings from a JSON name/value mapping; never packed.
    #[arg(long, value_name = "FILE")]
    secret_file: Option<PathBuf>,
    /// Separate JSON credentials for monitoring targets, never exposed to flows.
    #[arg(long, value_name = "FILE")]
    monitoring_secrets_file: Option<PathBuf>,
    /// Test name from `bt list tests`. Required for `bt run`. Validation defaults to all flows.
    #[arg(long)]
    test: Option<String>,
    /// Profile to run with, instead of the test's (or, validating, the flow's).
    #[arg(long)]
    profile: Option<String>,
    /// Check server certificates (browser flows too), whatever the profile's
    /// `http.verifyCertificates` says. Without it, any certificate is accepted (self-signed,
    /// private CA), as in JMeter and NeoLoad, unless the profile asks for checks.
    #[arg(long)]
    verify_tls: bool,
    /// Accepted for compatibility: certificates are not checked unless --verify-tls (or the
    /// profile) asks.
    #[arg(long, hide = true, conflicts_with = "verify_tls")]
    #[allow(dead_code)]
    insecure: bool,
    #[command(flatten)]
    browser: super::browser::LaunchOptions,
    /// Browser flows: users that share one browser. A run starts one browser for every this
    /// many browser users at its peak; a validation starts one.
    #[arg(long, value_name = "N", default_value_t = 50, value_parser = clap::value_parser!(u32).range(1..))]
    users_per_browser: u32,
    /// Browser flows: the page size of every browser flow in this run, as WIDTHxHEIGHT in
    /// pixels (for example 390x844), instead of its `viewport` setting. The project is not
    /// changed.
    #[arg(long, value_name = "WxH", value_parser = viewport)]
    viewport: Option<bt_plan::model::BrowserViewport>,
    /// Browser flows: the network throttling of every browser flow in this run, instead of
    /// its `network` setting: a preset (`none`, `3g`, `slow4g`, `fast4g`) or the setting's
    /// object as JSON, for example '{"latency":"150ms","downloadKbps":1600}'. A flow's
    /// `vu.browserNetwork()` still sets its own. The project is not changed.
    #[arg(long, value_name = "PRESET|JSON", value_parser = network)]
    network: Option<bt_plan::model::BrowserNetwork>,
    /// `bt validate --filmstrip`.
    #[arg(skip)]
    filmstrip: bool,
    /// Playwright browser server for browser flows, as the ws:// endpoint its `launchServer`
    /// prints; repeat it or give a comma list for several, which users share in turn. Without
    /// it bt starts the browsers itself, from `bt browser install`.
    #[arg(
        long = "browser-endpoint",
        env = "BT_BROWSER_ENDPOINT",
        value_name = "WS-URL",
        value_delimiter = ','
    )]
    browser_endpoints: Vec<String>,
    /// Print what happens as JSON lines instead of text (for the Studio and other tools).
    #[arg(long)]
    events: bool,
    /// Stream samples to a new CSV file, or `-` for CSV-only stdout.
    #[arg(long, value_name = "FILE")]
    csv: Option<PathBuf>,
    /// Accept stop, pause and resume on stdin. Pause holds load stages or validation steps.
    #[arg(long)]
    control: bool,
    /// Override every flow's `onError` for this run: `continue`, `stop` (end the iteration),
    /// `stopUser` (end the user) or `stopTest`.
    #[arg(long, value_parser = ["continue", "stop", "stopUser", "stopTest"])]
    on_error: Option<String>,
}

/// Apply only native per-flow base URLs and existing profile data references.
/// Never rewrite script source, absolute requests or the cached archive.
fn apply_inputs(
    plan: &mut bt_plan::model::Plan,
    base: Option<&str>,
    files: &[String],
) -> Result<(), String> {
    use bt_plan::model::ProfileFile;
    if let Some(value) = base {
        let url = url::Url::parse(value).map_err(|_| "invalid --base-url")?;
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || value.contains("${")
        {
            return Err("--base-url requires an HTTP(S) URL without credentials, query, fragment or templates".into());
        }
        for flow in plan.flows.values_mut() {
            let settings = flow.overrides.get_or_insert_default();
            settings.http.base_url = Some(url.to_string());
            settings.browser.context.base_url = Some(url.to_string());
        }
    }
    for mapping in files {
        let (source, local) = mapping
            .split_once('=')
            .ok_or("--data-file expects PROJECT_PATH=LOCAL_FILE")?;
        let path = Path::new(local)
            .canonicalize()
            .map_err(|e| format!("cannot open data file {local}: {e}"))?;
        if !path.is_file() || path.extension() != Path::new(source).extension() {
            return Err(format!(
                "expected a local file matching the extension of {source}"
            ));
        }
        let mut found = false;
        for entry in plan
            .profiles
            .values_mut()
            .flat_map(|profile| &mut profile.files)
        {
            if entry.path() == source {
                let target = match entry {
                    ProfileFile::Path(name) => name,
                    ProfileFile::Csv(csv) => &mut csv.file,
                    ProfileFile::Records(records) => &mut records.records,
                };
                *target = path
                    .to_str()
                    .ok_or("data file path must be UTF-8")?
                    .to_owned();
                found = true;
            }
        }
        if !found {
            return Err(format!("unknown profile data file: {source}"));
        }
    }
    Ok(())
}

/// `--viewport`: `WIDTHxHEIGHT`, each at least 1.
fn viewport(text: &str) -> Result<bt_plan::model::BrowserViewport, String> {
    text.parse()
}

/// `--network`: a preset name, or the `network` setting's object as JSON.
fn network(text: &str) -> Result<bt_plan::model::BrowserNetwork, String> {
    let text = text.trim();
    let value = if text.starts_with('{') {
        serde_json::from_str(text).map_err(|e| format!("not a JSON object: {e}"))?
    } else {
        serde_json::Value::String(text.to_string())
    };
    bt_plan::model::BrowserNetwork::try_from(value)
}

/// Sets `flag` on Ctrl+C (and on SIGTERM on Unix); a second one exits at once.
pub(crate) fn on_interrupt(
    flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> std::io::Result<()> {
    #[cfg(unix)]
    for signal in [libc::SIGINT, libc::SIGTERM] {
        let flag = flag.clone();
        // The handler only touches an atomic.
        unsafe {
            signal_hook_registry::register(signal, move || {
                if flag.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    libc::_exit(130);
                }
            })
        }?;
    }
    #[cfg(windows)]
    handle_console_stop(flag)?;
    #[cfg(not(any(unix, windows)))]
    let _ = flag;
    Ok(())
}

#[cfg(windows)]
fn handle_console_stop(flag: std::sync::Arc<std::sync::atomic::AtomicBool>) -> std::io::Result<()> {
    use std::sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    };
    use windows_sys::Win32::System::Console::{
        CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler,
    };

    static STOP: OnceLock<Arc<AtomicBool>> = OnceLock::new();
    unsafe extern "system" fn stop(event: u32) -> i32 {
        if !matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT) {
            return 0;
        }
        if let Some(flag) = STOP.get()
            && flag.swap(true, Ordering::Relaxed)
        {
            std::process::exit(130);
        }
        1
    }
    let _ = STOP.set(flag);
    if unsafe { SetConsoleCtrlHandler(Some(stop), 1) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Works out where to write, creating the run when an admin token was given.
fn writer(
    program: &bt_engine::Program,
    store: Store,
    project: &Path,
    test: Option<&str>,
    scenario: Option<&bt_report::Scenario>,
    require_local: bool,
    announce: bool,
) -> Result<(Option<bt_writer_db::Config>, Option<bt_results::Run>), String> {
    if store.url.is_none() && (store.run_id.is_some() || store.token.is_some()) {
        return Err("a DB run ID or producer token requires --db-url or BT_DB_URL".into());
    }
    if (store.url.is_some() || store.no_db)
        && (store.run_name.is_some() || !store.description.is_empty())
    {
        return Err("--run-name and --description require local result storage".into());
    }
    if store.no_db {
        return Ok((None, None));
    }
    let node_name = store.node_name.unwrap_or_else(|| {
        std::process::Command::new("hostname")
            .env_remove("BT_CLOUD_TOKEN")
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|h| h.trim().to_owned())
            .filter(|h| !h.is_empty())
            .unwrap_or_else(|| "bt".into())
    });
    let mut config = bt_writer_db::Config {
        local: None,
        url: store.url.clone().unwrap_or_default(),
        run_id: String::new(),
        token: String::new(),
        location: store.location,
        node_name,
        error_details: store.error_details,
        response_bodies: store.response_bodies.unwrap_or_else(|| {
            test.and_then(|id| program.tests.get(id))
                .is_none_or(|test| test.save_failed_response_bodies)
        }),
        queue_bytes: (store.queue_mb as usize).saturating_mul(1024 * 1024),
    };
    let Some(url) = store.url else {
        let Some(test) = test else {
            return Ok((None, None));
        };
        // Storage the user asked for, or that Studio reads back (--events), must work. The
        // implicit default must not stop a run, for example from a read-only CI checkout.
        let required = require_local
            || std::env::var_os("BT_DB_COMPACT_REQUEST_COLUMNS").is_some()
            || store.results_dir.is_some()
            || store.run_name.is_some()
            || !store.description.is_empty();
        let root = store
            .results_dir
            .unwrap_or_else(|| bt_results::directory(project));
        let name = store
            .run_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(test);
        return match bt_results::Run::start_with_scenario(
            root.clone(),
            test,
            name,
            &store.description,
            &mut config,
            scenario.map(|settings| serde_json::json!(settings)),
        ) {
            Ok(run) => {
                if announce {
                    eprintln!("BreakTest DB run: {}", run.directory().display());
                }
                Ok((Some(config), Some(run)))
            }
            Err(error) if !required => {
                eprintln!(
                    "warning: running without local results: cannot open {}: {error}. Pass --no-db to skip local storage.",
                    root.display()
                );
                Ok((None, None))
            }
            Err(error) => Err(error.into()),
        };
    };
    let (run_id, token) =
        match (store.run_id, store.token, store.admin_token) {
            (Some(run_id), Some(token), _) => (run_id, token),
            (run_id, None, Some(admin)) => {
                let mut tokens = Vec::new();
                for _ in 0..bt_writer_db::standalone_lane_count()? {
                    let mut bytes = [0u8; 32];
                    getrandom::fill(&mut bytes)
                        .map_err(|e| format!("cannot generate a DB producer token: {e}"))?;
                    tokens.push(hex::encode(bytes));
                }
                let token = tokens.join(",");
                let run_id = match run_id {
                    Some(id) => id,
                    None => {
                        let mut id = [0u8; 8];
                        getrandom::fill(&mut id)
                            .map_err(|e| format!("cannot generate a DB run ID: {e}"))?;
                        format!("bt-{}", hex::encode(id))
                    }
                };
                bt_writer_db::create_run(&url, &admin, &run_id, &token)?;
                if announce {
                    eprintln!("BreakTest DB run: {run_id}");
                }
                (run_id, token)
            }
            _ => return Err(
                "--db-url needs --db-run-id and --db-token, or --db-admin-token to create a run"
                    .into(),
            ),
        };
    config.run_id = run_id;
    config.token = token;
    Ok((Some(config), None))
}

/// The first flow of the run that drives a browser: the test's, or in a validation without
/// one, the flow asked for or every flow.
fn browser_flow<'p>(
    program: &'p bt_engine::Program,
    test: Option<&str>,
    flow: Option<&'p str>,
) -> Option<&'p str> {
    let browser = |id: &&str| program.flows.get(*id).is_some_and(|f| f.browser);
    match test.and_then(|test| program.tests.get(test)) {
        Some(test) => test
            .workloads
            .iter()
            .map(|w| w.flow.as_str())
            .chain(test.setup.iter().map(String::as_str))
            .chain(test.teardown.iter().map(String::as_str))
            .find(browser),
        None => match flow {
            Some(flow) => Some(flow).filter(browser),
            None => program.flows.keys().map(String::as_str).find(browser),
        },
    }
}

fn execute(
    plan: &Path,
    mut target: Target,
    sources: super::network::Sources,
    workers: Option<usize>,
    validate: bool,
    progress: Progress,
    mut store: Option<Store>,
    overrides: bt_engine::Overrides,
    think_time: bool,
    secret_inputs: bool,
    flow: Option<String>,
    parallel: bool,
) -> ExitCode {
    let csv_stdout = target.csv.as_deref() == Some(Path::new("-"));
    if target.events && csv_stdout {
        return super::failed(
            "--csv - cannot be combined with --events: stdout must contain only CSV",
        );
    }
    let source_ips = match sources.resolve(target.events, progress.quiet) {
        Ok(ips) => ips,
        Err(e) => return super::failed(format!("error: {e}")),
    };
    let mut outputs = store
        .as_mut()
        .map(|s| std::mem::take(&mut s.outputs))
        .unwrap_or_default();
    if let Err(e) = outputs.prepare(target.csv.as_deref()) {
        return super::failed(e);
    }
    if target.events {
        println!(
            "{}",
            serde_json::json!({"type": "phase", "message": "Checking and compiling the project…"})
        );
    }
    let inputs = match parameters::configuration(target.param_file.as_deref(), &target.parameters) {
        Ok(values) => values,
        Err(error) => return super::failed(format!("error: {error}")),
    };
    let secrets = match parameters::load(target.secret_file.as_deref(), &target.secrets) {
        Ok(values) => values,
        // The file's own error could quote a secret; only the format is named.
        Err(_) => {
            eprintln!(
                "cannot read runtime secrets; expected a JSON name/value mapping or NAME=VALUE override"
            );
            return ExitCode::FAILURE;
        }
    };
    for name in secrets.keys() {
        if name.is_empty()
            || !name
                .bytes()
                .enumerate()
                .all(|(i, b)| b.is_ascii_alphabetic() || b == b'_' || (i > 0 && b.is_ascii_digit()))
        {
            eprintln!("invalid runtime secret binding name");
            return ExitCode::FAILURE;
        }
    }
    // A Cloud package lives in a private temporary directory for this execution.
    // Saved results must survive its removal even when caching is disabled.
    let package =
        match target
            .cloud_source
            .prepare(plan, &inputs, &mut target.test, validate, flow.is_some())
        {
            Ok(value) => value,
            Err(error) => return super::failed(error),
        };
    let plan = if let Some(package) = &package {
        if let Some(store) = &mut store {
            store
                .results_dir
                .get_or_insert_with(|| PathBuf::from("results"));
        }
        package.path.as_path()
    } else {
        plan
    };
    // Without a test the plan has every flow of the project: they are validated, and a run
    // says which tests there are rather than that the plan has no flow.
    let mut loaded = match project::load_for_execution(plan, &inputs, target.test.is_none()) {
        Ok(loaded) => loaded,
        Err(errors) => {
            for error in errors {
                eprintln!("{error}");
            }
            return ExitCode::FAILURE;
        }
    };
    for diagnostic in &loaded.diagnostics {
        eprintln!("{diagnostic}");
    }
    for name in secrets.keys() {
        if !loaded.required_secrets.contains(name) {
            eprintln!("runtime secret binding is not declared by the project: {name}");
            return ExitCode::FAILURE;
        }
    }
    for name in &loaded.required_secrets {
        if !secrets.contains_key(name) {
            eprintln!("missing runtime secret binding: {name}");
            return ExitCode::FAILURE;
        }
    }
    bt_engine::startup::phase("plan checked");
    if loaded.has_errors() {
        eprintln!("the project has errors; nothing was run");
        return ExitCode::FAILURE;
    }
    if let Some(plan) = loaded.plan.as_mut()
        && let Err(error) = apply_inputs(plan, target.base_url.as_deref(), &target.data_files)
    {
        return super::failed(error);
    }
    // The Studio configures the `bt` it spawns through the environment; the engine itself
    // reads none of it.
    let studio_proxy = std::env::var("BT_STUDIO_PROXY").ok();
    let studio_run_details = std::env::var_os("BT_STUDIO_RUN_DETAILS").is_some();
    let studio_info_log = std::env::var("BT_STUDIO_INFO_LOG").as_deref() == Ok("1");
    let program = match bt_engine::compile_for(
        &loaded,
        &bt_engine::Target {
            test: target.test.as_deref(),
            profile: target.profile.as_deref(),
            validate,
            proxy: studio_proxy.as_deref(),
        },
    ) {
        Ok(mut program) => {
            program.source_ips = source_ips;
            program.params = inputs.clone();
            program.params.extend(
                secrets
                    .iter()
                    .map(|(k, v)| (format!("{}{k}", bt_check::SECRET_PREFIX), v.clone())),
            );
            if let Some(policy) = &target.on_error {
                use bt_engine::OnError;
                let policy = match policy.as_str() {
                    "continue" => OnError::Continue,
                    "stop" => OnError::NextIteration,
                    "stopUser" => OnError::StopUser,
                    _ => OnError::StopTest,
                };
                for flow in program.flows.values_mut() {
                    flow.on_error = policy;
                }
            }
            if std::env::var_os("BT_GENERATOR_LIFECYCLE_ONLY").is_some()
                && store.as_ref().and_then(|s| s.url.as_deref()) == Some("generator:pipe")
                && let Some(test) = target.test.as_ref().and_then(|t| program.tests.get_mut(t))
            {
                test.workloads.clear();
            }
            // Without --test the run itself says which tests there are.
            if let Some(test) = &target.test
                && let Err(message) = program.apply(test, &overrides)
            {
                eprintln!("error: {message}");
                return ExitCode::FAILURE;
            }
            if validate
                && target.test.is_none()
                && flow.is_none()
                && !loaded.flow_sources.is_empty()
            {
                let unique: std::collections::HashSet<_> = loaded.flow_sources.values().collect();
                program.flows.retain(|id, _| unique.contains(id));
            }
            program.think_time = think_time;
            program.secret_inputs = secret_inputs;
            program.info_log = studio_info_log;
            std::sync::Arc::new(program)
        }
        Err(error) => {
            for message in error.messages() {
                eprintln!("error: {message}");
            }
            return ExitCode::FAILURE;
        }
    };
    // The engine starts or checks the browser servers before any user starts; what a
    // browser flow is missing is reported here already, before a run is stored for it.
    // Preserve explicit IDs and Studio source references before matching display names.
    // Resolve before browser detection so only the selected flow can trigger a launch.
    let mut flow = flow;
    if let Some(selector) = &flow
        && !program.flows.contains_key(selector)
    {
        if let Some(id) = loaded
            .flow_sources
            .get(selector)
            .filter(|id| program.flows.contains_key(*id))
        {
            flow = Some(id.clone());
        } else {
            let matches = program
                .flows
                .iter()
                .filter(|(_, f)| f.name == *selector)
                .map(|(id, _)| id.as_str())
                .collect::<Vec<_>>();
            match matches.as_slice() {
                [id] => flow = Some((*id).to_owned()),
                [] => {
                    return super::failed(format!(
                        "error: flow `{selector}` does not exist. Use `bt list flows` to see the available names and IDs."
                    ));
                }
                _ => {
                    return super::failed(format!(
                        "error: flow name `{selector}` is ambiguous. Use --flow with one of these IDs: {}",
                        matches.join(", ")
                    ));
                }
            }
        }
    }
    // As the engine reads them: a blank `BT_BROWSER_ENDPOINT` (or `,`) names no server, and
    // must not keep the installed browser from being used.
    let browser_endpoints: Vec<String> = target
        .browser_endpoints
        .iter()
        .flat_map(|list| list.split(','))
        .map(str::trim)
        .filter(|endpoint| !endpoint.is_empty())
        .map(str::to_owned)
        .collect();
    let mut browser_launch = None;
    if let Some(id) = browser_flow(&program, target.test.as_deref(), flow.as_deref()) {
        if browser_endpoints.is_empty() {
            match target.browser.launch(target.users_per_browser, !validate) {
                Ok(launch) => browser_launch = Some(launch),
                Err(message) => {
                    let name = &program.flows[id].name;
                    eprintln!(
                        "error: flow `{name}` drives a browser, and {message}. Or pass --browser-endpoint with the ws:// endpoint of a Playwright {} browser server",
                        bt_engine::PLAYWRIGHT
                    );
                    return ExitCode::FAILURE;
                }
            }
        } else {
            if target.browser.headed {
                eprintln!(
                    "warning: --headed has no effect with --browser-endpoint: the browser server decides"
                );
            }
            if target.browser.low_memory == Some(true) {
                eprintln!(
                    "warning: --browser-low-memory has no effect with --browser-endpoint: set it on the browser server"
                );
            }
        }
    } else {
        if let Some(size) = target.viewport {
            eprintln!(
                "warning: --viewport {size} has no effect: no flow of this run drives a browser"
            );
        }
        if target.network.is_some() {
            eprintln!("warning: --network has no effect: no flow of this run drives a browser");
        }
        if target.filmstrip {
            eprintln!("warning: --filmstrip has no effect: no flow of this run drives a browser");
        }
    }
    let snapshot = loaded.plan.as_ref().filter(|_| !validate).and_then(|plan| {
        let name = target
            .test
            .as_ref()
            .or_else(|| program.tests.keys().next())?;
        Some(super::banner::snapshot(
            plan,
            plan.tests.get(name)?,
            target.profile.as_deref(),
            target.verify_tls,
            &overrides,
        ))
    });
    let scenario = snapshot.as_ref().map(|(scenario, _)| scenario);
    let cloud = if !validate && target.cloud_source.cloud {
        let config = store.as_ref().expect("run has storage options");
        if config.url.is_some() || config.no_db {
            return super::failed(
                "--cloud requires local storage and cannot be combined with --db-url or --no-db",
            );
        }
        let Some(test) = target.test.as_deref() else {
            return super::failed("Select a test with --test for Cloud publishing");
        };
        match super::publish::Run::start(
            &target.cloud_source,
            &program,
            test,
            scenario,
            &config.capture,
            config.queue_mb,
            serde_json::json!({
                "configuredFlows": loaded.plan.as_ref().and_then(|p|p.tests.get(test)).map(|t|&t.flows),
                "workload": overrides.workload,
                "users": overrides.users,
                "rampSeconds": overrides.ramp_up.map(|d|d.as_secs_f64()),
                "durationSeconds": overrides.duration.map(|d|d.as_secs_f64()),
                "rate": overrides.rate,
                "profile": target.profile,
                "browser": {"usersPerBrowser":target.users_per_browser,"viewport":target.viewport,"network":target.network},
                "baseOrigin":target.base_url.as_deref().and_then(|base|url::Url::parse(base).ok()).map(|url|url.origin().ascii_serialization()),
                "dataFiles":target.data_files.iter().filter_map(|s|s.split_once('=').map(|(key,_)|key)).collect::<Vec<_>>(),
                "verifyTls":target.verify_tls,
                "workers":workers,
            }),
        ) {
            Ok(run) => run,
            Err(error) => return super::failed(error),
        }
    } else {
        None
    };
    // `bt run` for people: the logo and what is about to run, where the location of the
    // results is said too.
    let banner = (!validate && !progress.quiet && !target.events && !csv_stdout)
        .then_some(target.test.as_deref())
        .flatten();
    let (run_name, description) = store.as_ref().map_or_else(Default::default, |store| {
        let name = store.run_name.as_deref().map(str::trim);
        let name = name.filter(|name| !name.is_empty()).map(str::to_owned);
        (name, store.description.clone())
    });
    let (writer, mut local_run) = match store
        .map(|store| {
            writer(
                &program,
                store,
                plan,
                target.test.as_deref(),
                scenario,
                target.events || outputs.requested() || target.cloud_source.cloud,
                banner.is_none(),
            )
        })
        .transpose()
    {
        Ok(writer) => writer.unwrap_or_default(),
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
    if let Some(run) = &mut local_run {
        let plan = loaded.plan.as_ref();
        let test = plan.and_then(|plan| plan.tests.get(target.test.as_deref()?));
        if let Err(error) = run.set_folder(test.and_then(|test| test.folder.as_deref())) {
            eprintln!("warning: the folder of the test is not saved with the run: {error}");
        }
    }
    if let Some(test) = banner {
        let mut output: Vec<String> = Vec::new();
        if let Some(run) = &local_run {
            output.push(format!("BreakTest DB ({})", run.directory().display()));
        } else if let Some(config) = writer.as_ref().filter(|c| !c.url.is_empty()) {
            output.push(format!(
                "BreakTest DB {} (run {})",
                config.url, config.run_id
            ));
        }
        if let Some(path) = &target.csv {
            output.push(format!("CSV ({})", path.display()));
        }
        super::banner::Banner {
            program: &program,
            test,
            project: plan,
            output: if output.is_empty() {
                "none".into()
            } else {
                output.join(", ")
            },
        }
        .print();
    }
    let distributed = !validate
        && target.control
        && writer.as_ref().is_some_and(|c| c.url == "generator:pipe")
        && std::env::var_os("BT_GENERATOR_WORKER").is_some();
    // The test this run is of, also when it is the project's only one.
    let test_name = target
        .test
        .clone()
        .or_else(|| program.tests.keys().next().cloned());
    if !validate && !distributed {
        // Whoever follows the run later (`bt control follow`) gets it from here on.
        let test = test_name.as_deref().unwrap_or_default();
        bt_live::begin(
            &plan.to_string_lossy(),
            test,
            run_name.as_deref().unwrap_or(test),
            &description,
            target.events,
        );
        if let Ok(path) = std::env::current_exe() {
            bt_live::publish(
                &serde_json::json!({"type":"engine","path":path,"pid":std::process::id()}),
            );
        }
        if let Some(run) = &local_run {
            bt_live::event(&serde_json::json!({"type":"runCreated","id":run.id()}));
        }
    }
    let capture = match local_run
        .as_ref()
        .map(|run| bt_engine::run_log::Capture::start(&run.directory()))
        .transpose()
    {
        Ok(capture) => capture,
        Err(error) => {
            eprintln!("Cannot create run log: {error}");
            None
        }
    };
    if capture.is_some() {
        bt_engine::run_log::record(format_args!(
            "[info] Starting load test {}",
            target.test.as_deref().unwrap_or("default")
        ));
        for diagnostic in &loaded.diagnostics {
            bt_engine::run_log::record(format_args!("{diagnostic}"));
        }
    }
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    #[cfg(unix)]
    if local_run.is_some() {
        let flag = stop.clone();
        // This process executes one CLI command. The handler only touches an atomic.
        let interrupt = unsafe {
            signal_hook_registry::register(libc::SIGINT, move || {
                if flag.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    libc::_exit(130);
                }
            })
        };
        if let Err(error) = interrupt {
            eprintln!("Cannot handle terminal stop: {error}");
            return ExitCode::FAILURE;
        }
    }
    #[cfg(windows)]
    if local_run.is_some()
        && !target.control
        && let Err(error) = handle_console_stop(stop.clone())
    {
        eprintln!("Cannot handle terminal stop: {error}");
        return ExitCode::FAILURE;
    }
    let (scatter, subscription) = bt_engine::scatter_channel();
    let switch = std::sync::Arc::new(super::control::Switch::new(
        stop.clone(),
        target.events,
        validate,
    ));
    // What the run's own output or a follower asks for beside pausing and stopping: the errors
    // and samples a dashboard shows.
    let queries: std::sync::Arc<dyn Fn(&serde_json::Value) + Send + Sync> = {
        let scatter = scatter.clone();
        let errors = local_run.as_ref().map(|run| {
            run.error_history(|(range, types), result| {
                bt_live::event(&match result {
                    Ok(rows) => serde_json::json!({"type":"errorHistory","range":range,"types":types,"errors":rows}),
                    Err(e) => serde_json::json!({"type":"errorHistory","range":range,"types":types,"message":e.to_string()}),
                });
            })
        });
        let history = local_run.as_ref().map(|run| {
            run.scatter_history(|series, points| match points {
                Ok(points) => bt_live::event(
                    &serde_json::json!({"type":"scatterHistory","series":series,"points":points}),
                ),
                Err(error) => bt_live::log(format_args!("Scatter history: {error}")),
            })
        });
        std::sync::Arc::new(move |value| {
            if let Some(range) = value.get("errorRange")
                && let Ok(selected) = serde_json::from_value::<Option<[i64; 2]>>(range.clone())
                && let Some(errors) = &errors
            {
                // Of the errors chart's series picked, if any.
                let types = serde_json::from_value::<Vec<String>>(value["errorTypes"].clone())
                    .unwrap_or_default();
                let _ = errors.send(selected.map(|range| (range, types)));
            }
            if let Some(series) = value.get("scatter")
                && let Ok(selected) =
                    serde_json::from_value::<Option<bt_engine::ScatterSeries>>(series.clone())
            {
                scatter.send_replace(selected.clone());
                if let Some(history) = &history {
                    let _ = history.send(selected);
                }
            }
        })
    };
    let registration = if validate || distributed {
        None
    } else {
        let run = local_run.as_ref().map(|run| run.id());
        match super::control::Registration::start(
            plan,
            test_name.as_deref(),
            run,
            switch.clone(),
            queries.clone(),
        ) {
            Ok(registration) => Some(registration),
            Err(error) => {
                eprintln!("warning: external run control unavailable: {error}");
                None
            }
        }
    };
    if target.control && !distributed {
        let switch = switch.clone();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                let command = line.trim();
                if matches!(command, "stop" | "pause" | "resume") {
                    let _ = switch.apply(command, false);
                    if command == "stop" {
                        break;
                    }
                } else if let Ok(value) = serde_json::from_str(&line) {
                    queries(&value);
                }
            }
        });
    }
    let events = target.events;
    let mut options = bt_engine::Options::new()
        .verify_tls(target.verify_tls)
        .validate(validate)
        .quiet(progress.quiet)
        .events(events)
        .stop(stop.clone())
        .run_details(studio_run_details || (registration.is_some() && !events));
    // Printed or not, a run that can be followed collects what a dashboard shows.
    options.live = registration.is_some();
    options.progress_interval = progress.interval;
    if validate
        && !events
        && !csv_stdout
        && let Some(test) = &target.test
        && program.tests.contains_key(test)
    {
        println!("Test `{test}`");
    }
    options.test = target.test;
    options.workers = workers;
    options.browser_endpoints = browser_endpoints;
    options.browser_launch = browser_launch;
    options.viewport = target.viewport;
    options.network = target.network;
    options.filmstrip = target.filmstrip;
    options.pause = (target.control || registration.is_some()).then(|| switch.pause.clone());
    let mut delivery = None;
    if let Some(mut config) = writer {
        if distributed {
            delivery = Some(super::generator::worker::configure(
                &mut config,
                &mut options,
                switch.clone(),
                scatter,
            ));
        }
        options = options.sink(std::sync::Arc::new(bt_writer_db::Sink::new(config)));
    }
    if let Some(run) = &cloud {
        options = options.sink(run.writer.clone());
    }
    if let Some(path) = target.csv {
        options = options.sink(std::sync::Arc::new(bt_writer_csv::Sink::new(path)));
    }
    let monitoring = local_run.as_ref().and_then(|run| {
        super::monitoring::start(
            plan,
            options.test.as_deref()?,
            target.monitoring_secrets_file.as_deref(),
            run,
            None,
        )
    });
    let mut metadata = if validate || distributed {
        serde_json::Value::Null
    } else {
        super::banner::metadata(plan, 1)
    };
    if metadata.is_object() {
        let profile = program
            .profile
            .as_ref()
            .or(program.default_profile.as_ref());
        let http = loaded
            .plan
            .as_ref()
            .and_then(|p| p.profiles.get(profile?))
            .map(|p| &p.http);
        metadata["keepAlive"] = serde_json::json!(http.and_then(|h| h.keep_alive).unwrap_or(true));
        metadata["httpVersion"] = serde_json::json!(program.http_version);
        metadata["connectionsPerHost"] = serde_json::json!(program.http.max_connections_per_host);
        if let Some((_, policy)) = &snapshot {
            metadata["verifyTls"] = serde_json::json!(policy);
        }
    }
    let mut outcome = bt_engine::run_controlled(
        program,
        &options,
        flow.as_deref(),
        parallel,
        // `--events` alone prints every sample; otherwise only those of the series asked for.
        (target.control || (options.live && !events)).then_some(subscription),
    );
    let limits = monitoring.map_or_else(Vec::new, super::monitoring::Session::finish);
    let limits_failed = limits.iter().any(|r| r["passed"] == false);
    if let Ok(summary) = &mut outcome {
        summary.server_limits = !limits.is_empty();
    }
    drop(registration);
    switch.flush();
    if let Some(log) = capture {
        use bt_engine::run_log::record;
        match &outcome {
            Ok(summary) => {
                record(format_args!(
                    "[info] {} requests completed, {} failed",
                    summary.requests(),
                    summary.errors()
                ));
                if summary.dropped_arrivals > 0 {
                    record(format_args!(
                        "[warn] {} arrivals dropped at the user limit",
                        summary.dropped_arrivals
                    ));
                }
                if let Some(error) = &summary.failure {
                    record(format_args!("[error] {error}"));
                }
                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                    record(format_args!("[info] Test stopped"));
                }
                let failed = summary
                    .thresholds
                    .results
                    .iter()
                    .filter(|r| !r.passed)
                    .count();
                if failed > 0 {
                    record(format_args!("[error] {failed} threshold(s) failed"));
                }
                record(format_args!("[info] Engine finished"));
            }
            Err(error) => record(format_args!("[error] {error}")),
        }
        if let Err(error) = log.finish() {
            eprintln!("Cannot finalize run log: {error}");
        }
    }
    let mut output_failed = false;
    if let Some(run) = cloud {
        outputs.cloud_link = Some(run.link.clone());
        if let Err(error) = run.finish(
            outcome.as_ref().ok(),
            limits_failed,
            stop.load(std::sync::atomic::Ordering::Relaxed),
        ) {
            output_failed = target.cloud_source.cloud_required;
            eprintln!(
                "{}: Cloud delivery failed: {error}",
                if output_failed { "error" } else { "warning" }
            );
        }
    }
    if let Some(run) = local_run {
        // Capture the exact run before finish consumes it. Concurrent CI jobs can
        // share a results root, so never select a run by timestamp.
        let source = outputs
            .requested()
            .then(|| (run.root().to_owned(), run.id().to_owned()));
        let saved = serde_json::json!({"type":"savedRun","id":run.id(),"startMs":run.started_ms()});
        let recorded = outcome
            .as_ref()
            .map(|summary| {
                let mut recorded = recorded_outcome(summary);
                recorded.fields.push(("runMetadata", metadata.clone()));
                if !limits.is_empty() {
                    recorded
                        .fields
                        .push(("serverLimits", serde_json::json!(limits)));
                    recorded.thresholds_failed |= limits_failed;
                }
                recorded
            })
            .map_err(ToString::to_string);
        if let Err(message) = run.finish(&recorded, stop.load(std::sync::atomic::Ordering::Relaxed))
        {
            output_failed = true;
            // The catalog records an engine failure too; it is reported once, below.
            if outcome
                .as_ref()
                .err()
                .is_none_or(|error| error.to_string() != message.message())
            {
                eprintln!("Cannot finalize local results: {message}");
            }
        } else {
            bt_live::event(&saved);
        }
        // A failed threshold still leaves a sealed, reportable run. Try the
        // requested artifacts even when delivery itself reported an error.
        if let Some((root, id)) = source
            && let Err(error) = outputs.write(&root, &id)
        {
            eprintln!("error: {error}");
            output_failed = true;
        }
    }
    let failed = match outcome {
        Ok(summary) => {
            if let Some(failure) = &summary.failure {
                bt_live::log(format_args!("error: {failure}"));
            }
            let mut finished = summary.to_json();
            if metadata.is_object() {
                finished["runMetadata"] = metadata;
                finished["scenario"] = serde_json::json!(scenario);
            }
            if !limits.is_empty() {
                finished["serverLimits"] = serde_json::json!(limits);
            }
            if distributed {
                // Pass the worker's failure through to Studio even in quiet mode.
                let failure = summary
                    .written
                    .as_ref()
                    .and_then(|r| r.as_ref().err())
                    .or(summary.failure.as_ref());
                println!(
                    "{}",
                    serde_json::json!({"type":"counters","delivery":delivery.as_ref().map(|d| d.snapshot()),"failure":failure,"requests":summary.requests(),"errors":summary.errors(),"peak":summary.max_users,"scriptErrors":summary.script_errors,"droppedArrivals":summary.dropped_arrivals,"thresholdDroppedArrivals":summary.threshold_dropped_arrivals,"interrupted":summary.interrupted})
                );
            } else if events {
                bt_live::event(&finished);
            } else if csv_stdout {
                bt_live::eprint(format_args!("{summary}"));
            } else {
                bt_live::print(format_args!("{summary}"));
            }
            if options.live && !events {
                bt_live::publish(&finished);
            }
            let unwritten = matches!(summary.written, Some(Err(_)))
                || matches!(summary.csv_written, Some(Err(_)));
            limits_failed
                || summary.thresholds.results.iter().any(|rule| !rule.passed)
                // A validation fails on a failed sample, but not on a failed request of a
                // browser: a browser flow fails only by what it throws (a script error).
                || (validate && summary.errors() > summary.browser_errors)
                || (!distributed && summary.script_errors > 0)
                || summary.failure.is_some()
                || unwritten
        }
        Err(error) => {
            for message in error.messages() {
                bt_live::log(format_args!("error: {message}"));
            }
            true
        }
    };
    let code = u8::from(output_failed || failed);
    bt_live::finish(code);
    ExitCode::from(code)
}

/// What a saved run's record keeps of the engine's summary.
fn recorded_outcome(summary: &bt_engine::Summary) -> bt_results::Outcome {
    use serde_json::json;
    let mut fields = vec![
        ("seconds", json!(summary.elapsed.as_secs_f64())),
        ("metricsPrecision", json!(summary.metrics_precision)),
        ("maxVus", json!(summary.max_users)),
        ("scriptErrors", json!(summary.script_errors)),
    ];
    // An empty warm-up baseline means no eligible samples. Missing baselines
    // let Studio fall back to whole-run statistics for older or trimmed runs.
    if summary.threshold_warmup.is_some() || !summary.thresholds.baseline.is_empty() {
        fields.push(("thresholdBaseline", json!(summary.thresholds.baseline)));
    }
    if !summary.thresholds.results.is_empty() {
        fields.push(("thresholds", json!(summary.thresholds.results)));
    }
    if let Some(warmup) = summary.threshold_warmup {
        fields.push(("thresholdWarmupSeconds", json!(warmup.as_secs_f64())));
        fields.push((
            "thresholdDroppedArrivals",
            json!(summary.threshold_dropped_arrivals),
        ));
    }
    if let Some(custom) = summary.custom_series() {
        fields.push(("customSeries", json!(custom)));
    }
    fields.push(("droppedArrivals", json!(summary.dropped_arrivals)));
    fields.push(("interrupted", json!(summary.interrupted)));
    if let Some(state) = summary.browser_resources {
        fields.push(("browserResources", json!(state)));
    }
    bt_results::Outcome {
        fields,
        delivered: match &summary.written {
            None => Err("missing writer outcome".into()),
            Some(written) => written.as_ref().map(|_| ()).map_err(Clone::clone),
        },
        failed: summary.script_errors > 0
            || summary.failure.is_some()
            || matches!(summary.csv_written, Some(Err(_))),
        thresholds_failed: summary.thresholds.results.iter().any(|rule| !rule.passed),
    }
}

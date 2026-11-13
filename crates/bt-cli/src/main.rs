//! `bt`: the command line of the engine.
mod parameters;

use bt_plan::Severity;
use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "bt", version, about = "Performance testing: check, validate and run plans")]
struct Cli {
    /// Structured JSON output (JSON lines for execution).
    #[arg(long, global = true, value_enum, default_value_t = Format::Text)]
    format: Format,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(hide = true)]
    ScriptProbe {},
    /// Serve bounded plan tools over MCP stdio (stdout is protocol only).
    Mcp {
        #[arg(long, default_value = ".")]
        root: PathBuf,
        /// Permit explicit load runs, still bounded by a timeout.
        #[arg(long)]
        allow_load: bool,
        /// Permit execution of trusted JavaScript (not an OS sandbox).
        #[arg(long)]
        allow_scripts: bool,
    },
    /// Print the agent workflow guide.
    Guide {},
    /// Create agent guides and MCP configuration without overwriting existing files.
    InitAgent {
        #[arg(default_value = ".")]
        directory: PathBuf,
        /// Configure the server with --allow-scripts, so the agent can validate plans with
        /// scripts and use script_run (trusted code, not an OS sandbox).
        #[arg(long)]
        allow_scripts: bool,
    },
    /// Check a plan without running it: syntax, references, files, values.
    Check {
        /// The plan file, or a plan archive (.btz).
        plan: PathBuf,
        /// Treat warnings as errors.
        #[arg(long)]
        strict: bool,
    },
    /// Run scenario flows (or all flows when no scenarios exist) once and show each request.
    Validate {
        plan: PathBuf,
        #[command(flatten)]
        target: Target,
    },
    /// Run a scenario and print the results.
    Run {
        plan: PathBuf,
        #[command(flatten)]
        target: Target,
        /// Worker threads. Default: one per core.
        #[arg(long)]
        workers: Option<usize>,
        /// No progress lines while running.
        #[arg(long)]
        quiet: bool,
        #[command(flatten)]
        store: Store,
        #[command(flatten)]
        load: Load,
    },
    /// Create a plan from a JMeter or BreakTest test plan (.jmx, or a BreakTest archive).
    ImportJmx {
        /// The .jmx file.
        jmx: PathBuf,
        /// Folder to write the plan into; it must not exist. Default: next to the JMX, named after it.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Print the whole import report as JSON instead of a summary.
        #[arg(long)]
        report: bool,
        /// Convert and report only; write nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Create a plan from a HAR recording (browser network tab or a HAR recorder).
    ImportHar {
        /// The .har file.
        har: PathBuf,
        /// Where to write the plan. Default: next to the HAR file, with the same name.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Only show what the recording contains (requests per host), as JSON.
        #[arg(long)]
        info: bool,
        /// Name of the plan. Default: the file name.
        #[arg(long)]
        name: Option<String>,
        /// Host to include; repeat for more. Default: all hosts.
        #[arg(long = "host")]
        hosts: Vec<String>,
        /// Fail on requests that were recorded with a 4xx or 5xx status, instead of accepting it.
        #[arg(long)]
        keep_errors: bool,
        /// Add -001, -002… to request names.
        #[arg(long)]
        add_index: bool,
        /// Start a new transaction after this many seconds without requests.
        #[arg(long, default_value_t = 4)]
        idle: u32,
        /// Pause between transactions.
        #[arg(long, value_enum, default_value_t = DelayMode::AsRecorded)]
        delay: DelayMode,
        /// With `as-recorded`: random spread, plus and minus this percentage.
        #[arg(long, default_value_t = 50)]
        spread: u32,
        /// With `fixed`: the pause in milliseconds.
        #[arg(long, default_value_t = 1000)]
        fixed_ms: u64,
        /// With `random` and `gaussian`: shortest and longest pause in milliseconds.
        #[arg(long, default_value_t = 5000)]
        min_ms: u64,
        #[arg(long, default_value_t = 25000)]
        max_ms: u64,
        /// Uploaded files: save them next to the plan, only refer to them, or keep the recorded body.
        #[arg(long, value_enum, default_value_t = UploadMode::Save)]
        uploads: UploadMode,
    },
    /// Pack a plan and every file it reads into one archive (.btz) that run, check and
    /// validate open directly.
    Pack {
        /// The plan file.
        plan: PathBuf,
        /// Where to write. Default: next to the plan, named after it, with `.btz`.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Also pack files matching this glob, relative to the plan folder (for paths a plan
        /// builds at run time); repeat for more.
        #[arg(long = "include", value_name = "GLOB")]
        include: Vec<String>,
        /// Pack this parameter file; running the archive starts from its values. Values from
        /// --param and the environment are never packed.
        #[arg(long, value_name = "FILE")]
        params: Option<PathBuf>,
        /// Pack files that look like private keys or certificates.
        #[arg(long)]
        include_secrets: bool,
    },
    /// Print the JSON Schema of the plan format, for editors.
    Schema {
        /// Schema of an included file (a list of steps) instead of a whole plan.
        #[arg(long)]
        fragment: bool,
    },
}

/// Where results go besides the screen.
#[derive(clap::Args)]
struct Store {
    /// Write results to this BreakTest DB, for example http://localhost:8099.
    #[arg(long = "db-url", env = "BT_DB_URL")]
    url: Option<String>,
    /// Run to write to. The platform supplies it; with --db-admin-token a new run is created.
    #[arg(long = "db-run-id", env = "BT_DB_RUN_ID")]
    run_id: Option<String>,
    /// Producer token of the run.
    #[arg(long = "db-token", env = "BT_DB_TOKEN", hide_env_values = true)]
    token: Option<String>,
    /// Admin token of the store: creates the run instead of expecting an existing one.
    #[arg(long = "db-admin-token", env = "BREAKTEST_DB_ADMIN_TOKEN", hide_env_values = true)]
    admin_token: Option<String>,
    /// Location name stored with every result.
    #[arg(long, default_value = "Local")]
    location: String,
    /// Name of this load generator. Default: the host name.
    #[arg(long = "node-name")]
    node_name: Option<String>,
    /// Also store the response body of failed requests.
    #[arg(long = "db-response-bodies")]
    response_bodies: bool,
}

/// Change the load without editing the plan.
#[derive(clap::Args)]
struct Load {
    /// Closed workloads: this many users (replaces `users` or `stages`).
    #[arg(long)]
    users: Option<u32>,
    /// Closed workloads: start the users over this time, for example 1m.
    #[arg(long = "ramp-up", value_parser = bt_plan::duration::parse)]
    ramp_up: Option<std::time::Duration>,
    /// How long each workload runs, for example 10m.
    #[arg(long, value_parser = bt_plan::duration::parse)]
    duration: Option<std::time::Duration>,
    /// Open workloads: arrivals at this rate, for example 20/s (replaces `rate` or `stages`).
    #[arg(long, value_parser = bt_plan::duration::parse_rate)]
    rate: Option<f64>,
    /// Apply the above to this workload only (by name).
    #[arg(long)]
    workload: Option<String>,
}

#[derive(clap::Args)]
struct Target {
    /// Parameters as NAME=VALUE; repeated values override --params and earlier flags.
    #[arg(long = "param", value_name = "NAME=VALUE")]
    parameters: Vec<String>,
    /// Parameter mapping in a JSON or YAML file.
    #[arg(long, value_name = "FILE")]
    params: Option<PathBuf>,
    /// Scenario to use. Default: the enabled one.
    #[arg(long)]
    scenario: Option<String>,
    /// Profile for every workload, overriding the plan.
    #[arg(long)]
    profile: Option<String>,
    /// Accept any TLS certificate.
    #[arg(long)]
    insecure: bool,
    /// Print what happens as JSON lines instead of text (for the Studio and other tools).
    #[arg(long)]
    events: bool,
    /// Stream samples to a new CSV file, or `-` for CSV-only stdout.
    #[arg(long, value_name = "FILE")]
    csv: Option<PathBuf>,
    /// Accept `stop` on stdin: cancel validation, or drain load-test iterations, then flush results.
    #[arg(long)]
    control: bool,
    /// Override the workload error policy for this execution.
    #[arg(long, value_parser = ["continue", "nextIteration", "stopUser", "stopTest"])]
    on_error: Option<String>,
}

#[derive(Clone, Copy, ValueEnum)]
enum DelayMode {
    AsRecorded,
    Fixed,
    Random,
    Gaussian,
    None,
}

#[derive(Clone, Copy, ValueEnum)]
enum UploadMode {
    Save,
    Reference,
    Body,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Text,
    Json,
}

fn main() -> ExitCode {
    bt_engine::startup::launched();
    let cli = Cli::parse();
    let format = cli.format;
    match cli.command {
        Command::ScriptProbe {} => { match bt_agent::script_probe() { Ok(v) => { println!("{v}"); ExitCode::SUCCESS }, Err(e) => { eprintln!("{e}"); ExitCode::FAILURE } } }
        Command::Mcp { root, allow_load, allow_scripts } => {
            match std::env::current_exe().map_err(|e| e.to_string()).and_then(|exe| bt_agent::serve(&root, exe, allow_load, allow_scripts)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => { eprintln!("{e}"); ExitCode::FAILURE }
            }
        }
        Command::Guide {} => { match format { Format::Text => print!("{}", bt_agent::GUIDE), Format::Json => println!("{}", serde_json::json!({"guide":bt_agent::GUIDE})) }; ExitCode::SUCCESS }
        Command::InitAgent { directory, allow_scripts } => {
            match std::env::current_exe().map_err(|e| e.to_string()).and_then(|exe| bt_agent::init_agent(&directory, &exe, allow_scripts)) {
                Ok(v) => { println!("{v}"); ExitCode::SUCCESS }
                Err(e) => { eprintln!("{e}"); ExitCode::FAILURE }
            }
        }
        Command::Check { plan, strict } => check(&plan, format, strict),
        Command::Validate { plan, mut target } => { target.events |= matches!(format, Format::Json); execute(&plan, target, None, true, true, None, Default::default()) },
        Command::Run { plan, mut target, workers, quiet, store, load } => {
            target.events |= matches!(format, Format::Json);
            let overrides = bt_engine::program::Overrides { users: load.users, ramp_up: load.ramp_up, duration: load.duration, rate: load.rate, workload: load.workload };
            execute(&plan, target, workers, false, quiet, Some(store), overrides)
        }
        Command::ImportJmx { jmx, out, report, dry_run } => {
            let out = out.unwrap_or_else(|| jmx.with_extension(""));
            let imported = if dry_run {
                bt_import::jmx::read(&jmx).map(|source| bt_import::convert(&source, jmx.parent(), &jmx.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()))
            } else {
                bt_import::import(&jmx, &out)
            };
            match imported {
                Ok(imported) => {
                    if report || matches!(format, Format::Json) {
                        println!("{}", serde_json::to_string_pretty(&imported.report).expect("json"));
                    } else {
                        if !dry_run {
                            println!("{}", out.join("plan.yaml").display());
                        }
                        println!("{}", imported.report.summary());
                        let (review, unsupported) = (imported.report.review.len(), imported.report.unsupported.len());
                        if review + unsupported > 0 && !dry_run {
                            println!("{review} to review and {unsupported} not converted: see {}", out.join("import-report.json").display());
                        }
                    }
                    ExitCode::SUCCESS
                }
                Err(message) => {
                    eprintln!("{message}");
                    ExitCode::from(2)
                }
            }
        }
        Command::ImportHar { har, out, info, name, hosts, keep_errors, add_index, idle, delay, spread, fixed_ms, min_ms, max_ms, uploads } => {
            use bt_recorder::har as recorder;
            if info {
                let analysis = std::fs::read_to_string(&har).map_err(|e| format!("cannot read {}: {e}", har.display())).and_then(|json| recorder::parse(&json)).map(|parsed| recorder::analyze(&parsed));
                return match analysis {
                    Ok(analysis) => {
                        println!("{}", serde_json::to_string_pretty(&analysis).expect("json"));
                        ExitCode::SUCCESS
                    }
                    Err(message) => {
                        eprintln!("error: {message}");
                        ExitCode::FAILURE
                    }
                };
            }
            let stem = har.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "recorded".into());
            let out = out.unwrap_or_else(|| har.with_extension("yaml"));
            let options = recorder::Options {
                name: name.unwrap_or(stem),
                hosts: if hosts.is_empty() { None } else { Some(hosts) },
                ignore_errors: !keep_errors,
                add_index,
                idle_seconds: idle,
                delay: match delay {
                    DelayMode::AsRecorded => recorder::Delay::AsRecorded { percent: spread },
                    DelayMode::Fixed => recorder::Delay::Fixed { ms: fixed_ms },
                    DelayMode::Random => recorder::Delay::Random { min_ms, max_ms },
                    DelayMode::Gaussian => recorder::Delay::Gaussian { min_ms, max_ms },
                    DelayMode::None => recorder::Delay::None,
                },
                uploads: match uploads {
                    UploadMode::Save => recorder::Uploads::SaveFiles,
                    UploadMode::Reference => recorder::Uploads::ReferenceOnly,
                    UploadMode::Body => recorder::Uploads::RecordedBody,
                },
            };
            match recorder::import(&har, &out, &options) {
                Ok(converted) => {
                    if matches!(format, Format::Json) {
                        println!("{}", serde_json::json!({"path":out,"requests":converted.requests,"transactions":converted.transactions,"files":converted.files.len(),"notes":converted.notes}));
                    } else {
                        for note in &converted.notes { eprintln!("note: {note}"); }
                        eprintln!("{}: {} request(s) in {} transaction(s), {} file(s) saved", out.display(), converted.requests, converted.transactions, converted.files.len());
                    }
                    ExitCode::SUCCESS
                }
                Err(message) => {
                    eprintln!("error: {message}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::Pack { plan, output, include, params, include_secrets } => {
            let options = bt_plan::pack::Options { output, include, params, include_secrets, engine: env!("CARGO_PKG_VERSION").into() };
            let result = bt_plan::pack::pack(&plan, &options);
            if matches!(format, Format::Json) {
                let value = match &result { Ok(packed) => serde_json::to_value(packed), Err(refused) => serde_json::to_value(refused) };
                println!("{}", serde_json::to_string_pretty(&value.expect("json")).expect("json"));
            }
            match result {
                Ok(packed) => {
                    if matches!(format, Format::Text) {
                        for warning in &packed.warnings { eprintln!("warning: {warning}"); }
                        let kib = |bytes: u64| bytes.div_ceil(1024);
                        println!("{}", packed.output.display());
                        eprintln!("{} file(s), {} KiB packed into {} KiB", packed.files.len(), kib(packed.total_size), kib(packed.archive_size));
                    }
                    ExitCode::SUCCESS
                }
                Err(refused) => {
                    if matches!(format, Format::Text) {
                        for warning in &refused.warnings { eprintln!("warning: {warning}"); }
                        for error in &refused.errors { eprintln!("error: {error}"); }
                        eprintln!("nothing was packed");
                    }
                    ExitCode::FAILURE
                }
            }
        }
        Command::Schema { fragment } => {
            let schema = if fragment { bt_plan::fragment_schema() } else { bt_plan::schema() };
            println!("{}", serde_json::to_string_pretty(&schema).expect("schema"));
            ExitCode::SUCCESS
        }
    }
}

fn check(plan: &std::path::Path, format: Format, strict: bool) -> ExitCode {
    let loaded = bt_plan::check(plan);
    let parameters = parameters::used(&loaded);
    let errors = loaded.diagnostics.iter().filter(|d| d.severity == Severity::Error).count();
    let warnings = loaded.diagnostics.len() - errors;
    match format {
        Format::Text => {
            if !parameters.is_empty() { eprintln!("Parameters: {}", parameters.join(", ")); }
            for diagnostic in &loaded.diagnostics {
                eprintln!("{diagnostic}");
            }
            if let Some(plan) = &loaded.plan {
                eprintln!(
                    "{}: {} flow(s), {} scenario(s), {} included file(s): {errors} error(s), {warnings} warning(s)",
                    plan.name,
                    plan.flows.len(),
                    plan.scenarios.len(),
                    loaded.fragments.len()
                );
            } else {
                eprintln!("{errors} error(s), {warnings} warning(s)");
            }
        }
        Format::Json => {
            let items: Vec<serde_json::Value> = loaded
                .diagnostics
                .iter()
                .map(|d| {
                    serde_json::json!({
                        "severity": if d.severity == Severity::Error { "error" } else { "warning" },
                        "code": d.code,
                        "message": d.message,
                        "file": d.file,
                        "line": d.line,
                        "column": d.column,
                        "path": d.path,
                    })
                })
                .collect();
            println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "errors": errors, "warnings": warnings, "diagnostics": items, "parameters": parameters })).expect("json"));
        }
    }
    if errors > 0 || (strict && warnings > 0) { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

/// Works out where to write, creating the run when an admin token was given.
fn writer(store: Store) -> Result<Option<bt_writer_db::Config>, String> {
    let Some(url) = store.url else { return Ok(None) };
    let node_name = store.node_name.unwrap_or_else(|| std::process::Command::new("hostname").output().ok().and_then(|o| String::from_utf8(o.stdout).ok()).map(|h| h.trim().to_owned()).filter(|h| !h.is_empty()).unwrap_or_else(|| "bt".into()));
    let random = || format!("{:032x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0) ^ ((std::process::id() as u128) << 64));
    let (run_id, token) = match (store.run_id, store.token, store.admin_token) {
        (Some(run_id), Some(token), _) => (run_id, token),
        (run_id, _, Some(admin)) => {
            let run_id = run_id.unwrap_or_else(|| format!("bt-{}", &random()[..16]));
            let token = format!("{}{}", random(), random());
            bt_writer_db::create_run(&url, &admin, &run_id, &token)?;
            eprintln!("BreakTest DB run: {run_id}");
            (run_id, token)
        }
        _ => return Err("--db-url needs --db-run-id and --db-token, or --db-admin-token to create a run".into()),
    };
    Ok(Some(bt_writer_db::Config { url, run_id, token, location: store.location, node_name, response_bodies: store.response_bodies }))
}

fn execute(plan: &std::path::Path, target: Target, workers: Option<usize>, validate: bool, quiet: bool, store: Option<Store>, overrides: bt_engine::program::Overrides) -> ExitCode {
    let csv_stdout = target.csv.as_deref() == Some(std::path::Path::new("-"));
    if csv_stdout && target.events {
        eprintln!("--csv - cannot be combined with --events: stdout must contain only CSV");
        return ExitCode::FAILURE;
    }
    if target.events { println!("{}", serde_json::json!({"type": "phase", "message": "Checking and compiling plan…"})); }
    let loaded = bt_plan::check(plan);
    for diagnostic in &loaded.diagnostics {
        eprintln!("{diagnostic}");
    }
    bt_engine::startup::phase("plan checked");
    if loaded.has_errors() {
        eprintln!("the plan has errors; nothing was run");
        return ExitCode::FAILURE;
    }
    let program = match bt_engine::compile(&loaded) {
        Ok(mut program) => {
            program.params = match parameters::packed(&loaded).and_then(|mut packed| { packed.extend(parameters::load(target.params.as_deref(), &target.parameters)?); Ok(packed) }) {
                Ok(values) => values, Err(error) => { eprintln!("error: {error}"); return ExitCode::FAILURE; }
            };
            if let Some(policy) = &target.on_error {
                let policy = match policy.as_str() { "continue" => bt_plan::model::OnError::Continue, "nextIteration" => bt_plan::model::OnError::NextIteration, "stopUser" => bt_plan::model::OnError::StopUser, _ => bt_plan::model::OnError::StopTest };
                for scenario in program.scenarios.values_mut() { for workload in &mut scenario.workloads { workload.on_error = policy; } }
            }
            if let Err(message) = program.apply(&overrides) {
                eprintln!("error: {message}");
                return ExitCode::FAILURE;
            }
            std::sync::Arc::new(program)
        },
        Err(errors) => {
            for error in errors {
                eprintln!("error: {error}");
            }
            return ExitCode::FAILURE;
        }
    };
    let writer = match store.map(writer).transpose() {
        Ok(writer) => writer.flatten(),
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    if target.control {
        let flag = stop.clone();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if line.trim() == "stop" {
                    flag.store(true, std::sync::atomic::Ordering::Relaxed);
                    break;
                }
            }
        });
    }
    let events = target.events;
    let options = bt_engine::Options { scenario: target.scenario, profile: target.profile, workers, insecure: target.insecure, validate, quiet, writer, events, csv: target.csv, stop: Some(stop) };
    match bt_engine::run(program, &options) {
        Ok(summary) => {
            if events {
                println!("{}", summary.to_json());
            } else if csv_stdout {
                eprint!("{summary}");
            } else {
                print!("{summary}");
            }
            let unwritten = matches!(summary.written, Some(Err(_))) || matches!(summary.csv_written, Some(Err(_)));
            if (validate && summary.errors() > 0) || unwritten { ExitCode::FAILURE } else { ExitCode::SUCCESS }
        }
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

//! `bt`: the command line of the engine.
mod parameters;
mod project;
mod results;

use bt_plan::Severity;
use clap::{Parser, Subcommand, ValueEnum};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "bt",
    version,
    about = "Performance testing: check, validate and run TypeScript projects (breaktest.config.ts)"
)]
struct Cli {
    /// Structured JSON output (JSON lines for execution).
    #[arg(long, global = true, value_enum, default_value_t = Format::Text)]
    format: Format,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List stored runs, or read one sealed run's final request and transaction statistics (JSON).
    Results {
        #[arg(default_value = ".")]
        project: PathBuf,
        #[arg(long)]
        results_dir: Option<PathBuf>,
        #[arg(long)]
        run_id: Option<String>,
        /// Export one saved run to a portable .btresult file.
        #[arg(long, requires="run_id", conflicts_with_all=["dashboard","studio_dashboard","scatter","window"])]
        export: Option<PathBuf>,
        /// Import a portable .btresult file into the results catalog.
        #[arg(long, conflicts_with_all=["run_id","edit"])]
        import: Option<PathBuf>,
        /// Apply a Studio run edit supplied as JSON on standard input.
        #[arg(long, hide = true, conflicts_with = "run_id")]
        edit: bool,
        /// Read the time series used by Studio's run dashboard.
        #[arg(long, requires = "run_id")]
        dashboard: bool,
        #[arg(long, hide = true, requires = "run_id", conflicts_with_all = ["scatter", "window", "dashboard"])]
        studio_dashboard: bool,
        /// Read raw points for one [kind, name, parent] series.
        #[arg(long, requires = "run_id", conflicts_with = "dashboard")]
        scatter: Option<String>,
        /// Show statistics for a selected [start, end] window in seconds from run start.
        #[arg(long, requires = "run_id", conflicts_with = "dashboard")]
        window: Option<String>,
        #[arg(long, requires = "window", conflicts_with = "scatter")]
        chart_width: Option<f64>,
    },
    /// Write editor declarations and a TypeScript configuration for a project.
    InitTypes {
        /// The project folder.
        #[arg(default_value = ".")]
        directory: PathBuf,
    },
    /// Serve bounded project tools over MCP stdio (stdout is protocol only).
    Mcp {
        /// The folder the tools may read and write.
        #[arg(long, default_value = ".")]
        root: PathBuf,
        /// The project open in the editor, inside the root: its folder or breaktest.config.ts.
        #[arg(long)]
        plan: Option<PathBuf>,
        /// Permit explicit load runs, still bounded by a timeout.
        #[arg(long)]
        allow_load: bool,
    },
    /// Print the agent guide: the project layout, the `breaktest` API how-to, the repair
    /// recipe and the API declarations.
    Guide {},
    /// Create agent guides and MCP configuration without overwriting existing files.
    InitAgent {
        /// The project folder.
        #[arg(default_value = ".")]
        directory: PathBuf,
    },
    /// Check a project without running it: syntax, imports, references, files, values.
    Check {
        /// The project folder or its breaktest.config.ts, or a packed project (.btz).
        #[arg(value_name = "PROJECT")]
        plan: PathBuf,
        /// Treat warnings as errors.
        #[arg(long)]
        strict: bool,
        /// Configuration input as NAME=VALUE (repeatable).
        #[arg(long = "param", value_name = "NAME=VALUE")]
        parameters: Vec<String>,
        /// Read configuration inputs from a JSON name/value mapping.
        #[arg(long, value_name = "FILE")]
        params: Option<PathBuf>,
        /// Also run the project's installed TypeScript compiler (tsc --noEmit).
        #[arg(long)]
        typecheck: bool,
    },
    /// Run every flow once (with `--test`, the flows of that test) and show each request.
    Validate {
        /// The project folder or its breaktest.config.ts, or a packed project (.btz).
        #[arg(value_name = "PROJECT")]
        plan: PathBuf,
        #[command(flatten)]
        target: Target,
        /// Wait for `vu.sleep` pauses and the waits between `vu.retry` attempts as a load run
        /// would. By default a validation run skips them and runs as fast as possible. A
        /// workload's `pacing` and `maxRate` never apply to a validation run.
        #[arg(long)]
        think_time: bool,
        /// Validate only this flow ID.
        #[arg(long, conflicts_with = "test")]
        flow: Option<String>,
        /// Start all selected flows concurrently.
        #[arg(long)]
        parallel: bool,
    },
    /// Run the test named by `--test` and print the results.
    Run {
        /// The project folder or its breaktest.config.ts, or a packed project (.btz).
        #[arg(value_name = "PROJECT")]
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
    /// Convert the supported k6 subset to TypeScript; unsupported semantics are diagnosed.
    ImportK6 {
        /// The k6 script (.js).
        script: PathBuf,
        /// Where to write the project file (.ts). Default: next to the script, with `.ts`.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Create a TypeScript project from a JMeter test plan (.jmx).
    ImportJmx {
        /// The .jmx file.
        jmx: PathBuf,
        /// Folder to write the project into; it must not exist. Default: next to the JMX, named after it.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Print the whole import report as JSON instead of a summary.
        #[arg(long)]
        report: bool,
        /// Convert and report only; write nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Create a TypeScript project from a HAR recording (browser network tab or a HAR recorder):
    /// breaktest.config.ts and the flow flows/<id>.ts.
    ImportHar {
        /// The .har file.
        har: PathBuf,
        /// The new project's folder. Default: a new folder beside the HAR file, `<name>-plan`.
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
        /// Add the recording to this project as a new flow instead of making a new project: the
        /// TypeScript project folder or its breaktest.config.ts.
        #[arg(long, value_name = "PROJECT", conflicts_with = "out")]
        into: Option<PathBuf>,
        /// The id of the flow (flows/<id>.ts). Default: from the HAR file's name.
        #[arg(long, value_name = "ID")]
        flow: Option<String>,
        /// Only show what the recording contains (requests per host), as JSON.
        #[arg(long)]
        info: bool,
        /// Name of the project (`name` in defineProject). Default: the file name.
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
        #[command(flatten)]
        pause: PauseArgs,
        /// Omit Sec-* request headers (Sec-WebSocket-* handshake headers stay).
        #[arg(long, alias = "no-sec-fetch")]
        no_sec_headers: bool,
        /// Uploaded files: save them in the project (files/<flow>/), only refer to them, or keep the recorded body.
        #[arg(long, value_enum, default_value_t = UploadMode::Save)]
        uploads: UploadMode,
        /// Only list the proposed correlations, as JSON, and write nothing.
        #[arg(long)]
        correlations: bool,
        /// Apply no correlation rules.
        #[arg(long)]
        no_correlate: bool,
        /// Also apply the generic candidates: values from responses that later requests send.
        #[arg(long)]
        correlate_generic: bool,
        /// A custom correlation rule file (JSON); repeat for more. Read after the built-in rules.
        #[arg(long = "rules")]
        rule_files: Vec<PathBuf>,
        /// Skip the user's and project's automatic correlation rule files.
        #[arg(long)]
        no_user_rules: bool,
        /// Leave out the correlation with this id (see --correlations); repeat for more.
        #[arg(long = "skip")]
        skip: Vec<String>,
        /// Apply the correlation with this id although it is off by default; repeat for more.
        #[arg(long = "include")]
        include: Vec<String>,
    },
    /// Create a TypeScript project from curl commands, as browsers copy them ("Copy as cURL"):
    /// breaktest.config.ts and the flow flows/<id>.ts.
    ImportCurl {
        /// The command, quoted as one argument: `bt import-curl 'curl -H … https://…'`.
        /// Several commands may be given, one per line. Omit it to use `--file`.
        command: Option<String>,
        /// Read the commands from this file; `-` reads standard input.
        #[arg(long)]
        file: Option<PathBuf>,
        /// The new project's folder. Default: a new folder `<name>-plan` here.
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
        /// Add the requests to this project as a new flow instead of making a new project: the
        /// TypeScript project folder or its breaktest.config.ts.
        #[arg(long, value_name = "PROJECT", conflicts_with = "out")]
        into: Option<PathBuf>,
        /// The id of the flow (flows/<id>.ts). Default: from the name.
        #[arg(long, value_name = "ID")]
        flow: Option<String>,
        /// Name of the project (`name` in defineProject) and the flow.
        #[arg(long, default_value = "curl")]
        name: String,
    },
    /// Record a TypeScript project through a local proxy. Set the browser's HTTP and HTTPS proxy to
    /// 127.0.0.1:<port> and trust the certificate authority it prints. Type a transaction name
    /// and Enter to start a transaction; `stop`, Ctrl+D or Ctrl+C ends the recording, which is
    /// then imported like a HAR file.
    Record {
        #[command(flatten)]
        pause: PauseArgs,
        /// Port to listen on, on 127.0.0.1.
        #[arg(long, default_value_t = 8888)]
        port: u16,
        /// The new project's folder; it must not have a project yet.
        #[arg(long, value_name = "DIR", default_value = ".")]
        out: PathBuf,
        /// Add the recording to this project as a new flow instead of making a new project: the
        /// TypeScript project folder or its breaktest.config.ts.
        #[arg(long, value_name = "PROJECT", conflicts_with = "out")]
        into: Option<PathBuf>,
        /// The id of the flow (flows/<id>.ts). Default: from the name.
        #[arg(long, value_name = "ID")]
        flow: Option<String>,
        /// Also keep the recording as HAR here. Default: `<flow>.har` in the project folder.
        #[arg(long)]
        har: Option<PathBuf>,
        /// Name of the project (`name` in defineProject).
        #[arg(long, default_value = "Recorded")]
        name: String,
        /// Record only this host (or `.example.com` for a domain); repeat for more.
        #[arg(long = "host")]
        hosts: Vec<String>,
        /// Do not record this host, and pass its HTTPS through unopened; repeat for more.
        #[arg(long = "exclude-host")]
        exclude: Vec<String>,
        /// Folder for the reusable recorder CA. Default: ~/.bt/recorder-ca.
        #[arg(long)]
        ca_dir: Option<PathBuf>,
        /// Recording root certificate lifetime in days.
        #[arg(long, default_value_t = bt_recorder::proxy::DEFAULT_CA_DAYS, value_parser = clap::value_parser!(u16).range(1..=365))]
        ca_days: u16,
        /// Accept any server certificate (self-signed test servers).
        #[arg(long)]
        insecure: bool,
        /// Apply no correlation rules.
        #[arg(long)]
        no_correlate: bool,
        /// Also apply the generic correlation candidates.
        #[arg(long)]
        correlate_generic: bool,
        /// A custom correlation rule file (JSON); repeat for more.
        #[arg(long = "rules")]
        rule_files: Vec<PathBuf>,
        /// Skip the user's and project's automatic correlation rule files.
        #[arg(long)]
        no_user_rules: bool,
    },
    /// Pack a TypeScript project and every file it reads into one archive (.btz) that run,
    /// check and validate open directly.
    Pack {
        /// The project folder or its breaktest.config.ts.
        #[arg(value_name = "PROJECT")]
        plan: PathBuf,
        /// Where to write. Default: next to the project's breaktest.config.ts, with `.btz`.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Also pack the project files matching this glob, relative to the project folder:
        /// `recorded/*` for the recordings, or files a flow builds the path of at run time.
        /// Repeat for more.
        #[arg(long = "include", value_name = "GLOB")]
        include: Vec<String>,
        /// Evaluate the configuration with this parameter file (JSON name/value mapping), so
        /// `env(...)` gives its values; the archive runs with them. `--param` on a run of the
        /// archive does not change them.
        #[arg(long, value_name = "FILE")]
        params: Option<PathBuf>,
        /// Pack files that look like private keys or certificates (a client certificate);
        /// a warning names each one. Secret values (`--secret`) are never packed.
        #[arg(long)]
        include_secrets: bool,
        /// Leave the data files (the CSV files the project reads) out of the archive. The
        /// archive lists them; a run reads each from beside the archive, at its path in the
        /// project folder (`data/users.csv` next to `shop.btz`).
        #[arg(long)]
        no_data: bool,
    },
    /// Print the JSON Schema of the plan data a project's configuration resolves to.
    Schema {},
}

/// Where results go besides the screen.
#[derive(clap::Args)]
struct Store {
    /// Local results root. Defaults to results/ beside the project.
    #[arg(long, conflicts_with_all = ["url", "no_db"])]
    results_dir: Option<PathBuf>,
    /// Disable the local result database.
    #[arg(long, conflicts_with = "url")]
    no_db: bool,
    /// Display name for the stored run. Defaults to the selected test.
    #[arg(long)]
    run_name: Option<String>,
    /// Notes about this execution.
    #[arg(long, default_value = "")]
    description: String,
    /// Write results to this BreakTest DB, for example http://localhost:8099.
    #[arg(long = "db-url", env = "BT_DB_URL")]
    url: Option<String>,
    /// Run to write to. The platform supplies it; with --db-admin-token a new run is created.
    #[arg(long = "db-run-id", env = "BT_DB_RUN_ID")]
    run_id: Option<String>,
    /// Producer token, or up to four comma-separated lane tokens. Prefer BT_DB_TOKEN.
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
    /// Also store the response body of failed requests.
    #[arg(long = "db-response-bodies", env = "BT_DB_RESPONSE_BODIES")]
    response_bodies: bool,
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
    /// Runtime secret binding; never used to evaluate or pack configuration.
    #[arg(long = "secret", value_name = "NAME=VALUE")]
    secret_values: Vec<String>,
    /// Runtime secret mapping in a JSON file; excluded from packed projects.
    #[arg(long, value_name = "FILE")]
    secrets: Option<PathBuf>,
    /// Parameters as NAME=VALUE; repeated values override --params and earlier flags.
    #[arg(long = "param", value_name = "NAME=VALUE")]
    parameters: Vec<String>,
    /// Parameter mapping in a JSON file.
    #[arg(long, value_name = "FILE")]
    params: Option<PathBuf>,
    /// Test to run; `bt run` needs it. `bt validate` without it runs every flow once.
    #[arg(long)]
    test: Option<String>,
    /// Profile to run with, instead of the test's (or, validating, the flow's).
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
    /// Override every flow's `onError` for this run: `continue`, `stop` (end the iteration),
    /// `stopUser` (end the user) or `stopTest`.
    #[arg(long, value_parser = ["continue", "stop", "stopUser", "stopTest"])]
    on_error: Option<String>,
}

#[derive(clap::Args)]
struct PauseArgs {
    /// Pause between transactions.
    #[arg(long, value_enum, default_value_t = DelayMode::AsRecorded)]
    delay: DelayMode,
    /// With `as-recorded`: random spread, plus and minus this percentage.
    #[arg(long)]
    spread: Option<u32>,
    /// With `fixed`: the pause in milliseconds.
    #[arg(long, default_value_t = 1000)]
    fixed_ms: u64,
    /// With `random` and `gaussian`: shortest and longest pause in milliseconds.
    #[arg(long, default_value_t = 5000)]
    min_ms: u64,
    #[arg(long, default_value_t = 25000)]
    max_ms: u64,
    /// Write the pause as profile variables instead of numbers, so the think time can be
    /// changed in one place or per profile: `thinkMin` and `thinkMax` for `random` and
    /// `gaussian`, `thinkTime` for `fixed`. They hold durations such as 5s or 1500ms and are
    /// defined in the project's profile with the values of --min-ms/--max-ms/--fixed-ms.
    #[arg(long)]
    think_variables: bool,
    /// Name of the variable for the shortest pause with `random` and `gaussian` (implies
    /// --think-variables; an error with another delay).
    #[arg(long, value_name = "NAME")]
    think_min_var: Option<String>,
    /// Name of the variable for the longest pause with `random` and `gaussian` (implies
    /// --think-variables; an error with another delay).
    #[arg(long, value_name = "NAME")]
    think_max_var: Option<String>,
    /// Name of the variable for the pause with `fixed` (implies --think-variables; an error
    /// with another delay).
    #[arg(long, value_name = "NAME")]
    think_var: Option<String>,
}

impl PauseArgs {
    fn resolve(
        self,
        default_spread: u32,
    ) -> Result<
        (
            bt_import::har::Delay,
            Option<bt_import::har::ThinkVariables>,
        ),
        String,
    > {
        use bt_import::har as recorder;
        let Self {
            delay,
            spread,
            fixed_ms,
            min_ms,
            max_ms,
            think_variables,
            think_min_var,
            think_max_var,
            think_var,
        } = self;
        let delay = match delay {
            DelayMode::AsRecorded => recorder::Delay::AsRecorded {
                percent: spread.unwrap_or(default_spread),
            },
            DelayMode::Fixed => recorder::Delay::Fixed { ms: fixed_ms },
            DelayMode::Random => recorder::Delay::Random { min_ms, max_ms },
            DelayMode::Gaussian => recorder::Delay::Gaussian { min_ms, max_ms },
            DelayMode::None => recorder::Delay::None,
        };
        let names = recorder::think_variable_names(
            &delay,
            think_variables,
            (think_min_var, "--think-min-var"),
            (think_max_var, "--think-max-var"),
            (think_var, "--think-var"),
        )?;
        recorder::check_think_variables(&recorder::Options {
            delay: delay.clone(),
            think_variables: names.clone(),
            ..Default::default()
        })?;
        Ok((delay, names))
    }
}

/// Where a recording goes: a new project in a folder, or an open project as a new flow.
enum RecordingTarget {
    New(PathBuf),
    Into(PathBuf),
}

impl RecordingTarget {
    /// The target of `--out` or `--into`; refused before anything is converted or recorded.
    fn of(out: PathBuf, into: Option<PathBuf>) -> Result<RecordingTarget, String> {
        match into {
            Some(into) => {
                let manifest = bt_plan::load::resolve(&into);
                if bt_plan::typescript::is_typescript(&manifest) && manifest.is_file() {
                    Ok(RecordingTarget::Into(manifest))
                } else {
                    Err(format!(
                        "{} is not a TypeScript project (a folder with {})",
                        into.display(),
                        bt_plan::typescript::MANIFEST
                    ))
                }
            }
            None => {
                let out = bt_import::har_project::project_folder(&out)?;
                if out.join(bt_plan::typescript::MANIFEST).exists() {
                    return Err(format!(
                        "{} is already a project; add the recording to it with --into {}",
                        out.display(),
                        out.display()
                    ));
                }
                Ok(RecordingTarget::New(out))
            }
        }
    }

    /// The project's folder.
    fn folder(&self) -> &Path {
        match self {
            RecordingTarget::New(folder) => folder,
            RecordingTarget::Into(manifest) => manifest.parent().unwrap_or(Path::new(".")),
        }
    }

    /// Imports `source` as the flow `flow` and reports it.
    fn import(
        &self,
        format: Format,
        source: bt_import::har_project::Source,
        flow: &str,
    ) -> ExitCode {
        use bt_import::har_project;
        let result = match self {
            RecordingTarget::New(folder) => har_project::create(source, folder, flow),
            RecordingTarget::Into(manifest) => har_project::add(source, manifest, flow),
        };
        let manifest = self.folder().join(bt_plan::typescript::MANIFEST);
        match result {
            Ok(imported) => {
                if matches!(format, Format::Json) {
                    let mut json = serde_json::to_value(&imported).expect("json");
                    json["project"] = serde_json::json!(manifest);
                    println!("{json}");
                } else {
                    for note in &imported.notes {
                        eprintln!("note: {note}");
                    }
                    let verb = match self {
                        RecordingTarget::New(_) => "in the new project",
                        RecordingTarget::Into(_) => "added to",
                    };
                    eprintln!(
                        "{}: {} request(s) in {} transaction(s), {verb} {}",
                        imported.path,
                        imported.requests,
                        imported.transactions,
                        manifest.display()
                    );
                }
                ExitCode::SUCCESS
            }
            Err(message) => {
                eprintln!("error: {message}");
                ExitCode::FAILURE
            }
        }
    }
}

fn correlation_files(project: &std::path::Path, skip: bool, extra: Vec<PathBuf>) -> Vec<PathBuf> {
    let root = if project.is_dir() {
        project
    } else {
        project.parent().unwrap_or(std::path::Path::new("."))
    };
    let mut files = if skip {
        Vec::new()
    } else {
        bt_import::correlate::default_rule_files(root)
    };
    files.extend(extra);
    files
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
        Command::Results {
            project,
            results_dir,
            run_id,
            dashboard,
            studio_dashboard,
            scatter,
            window,
            chart_width,
            edit,
            export,
            import,
        } => {
            let root = results_dir.unwrap_or_else(|| results::directory(&project));
            if studio_dashboard {
                return match results::studio_dashboard(&root, run_id.as_deref().unwrap()) {
                    Ok(json) => {
                        println!("{json}");
                        ExitCode::SUCCESS
                    }
                    Err(error) => {
                        eprintln!("{error}");
                        ExitCode::FAILURE
                    }
                };
            }
            let result = (|| {
                if let Some(file) = import {
                    return results::archive::import(
                        &root,
                        std::fs::File::open(file).map_err(|e| e.to_string())?,
                    );
                }
                if let Some(file) = export {
                    return results::archive::export_file(&root, run_id.as_deref().unwrap(), &file);
                }
                if edit {
                    let change = serde_json::from_reader(std::io::stdin().lock())
                        .map_err(|e| e.to_string())?;
                    return results::edit_history(&root, change);
                }
                let series = scatter
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()
                    .map_err(|e| e.to_string())?;
                let range = window
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()
                    .map_err(|e| e.to_string())?;
                if let (Some(id), Some(range), Some(width)) =
                    (run_id.as_deref(), range, chart_width)
                {
                    return results::chart_window(&root, id, range, width);
                }
                if let Some(id) = run_id.as_deref()
                    && (dashboard || series.is_some() || range.is_some())
                {
                    results::dashboard(&root, id, series.as_ref(), range)
                } else {
                    results::history(&root, run_id.as_deref())
                }
            })();
            match result {
                Ok(data) => {
                    println!("{data}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::InitTypes { directory } => match bt_plan::editor_support::enable(&directory) {
            Ok(status) => {
                println!("{status}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        },
        Command::Mcp {
            root,
            plan,
            allow_load,
        } => {
            match std::env::current_exe()
                .map_err(|e| e.to_string())
                .and_then(|exe| bt_agent::serve(&root, plan.as_deref(), exe, allow_load))
            {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::Guide {} => {
            let exe = std::env::current_exe().unwrap_or_else(|_| "bt".into());
            let guide = bt_agent::typescript::reference(&exe, bt_plan::typescript::MANIFEST);
            match format {
                Format::Text => print!("{guide}"),
                Format::Json => println!("{}", serde_json::json!({"guide":guide})),
            };
            ExitCode::SUCCESS
        }
        Command::InitAgent { directory } => {
            match std::env::current_exe()
                .map_err(|e| e.to_string())
                .and_then(|exe| bt_agent::init_agent(&directory, &exe))
            {
                Ok(v) => {
                    println!("{v}");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::Check {
            plan,
            strict,
            typecheck,
            parameters,
            params,
        } => {
            let inputs = match parameters::load(params.as_deref(), &parameters) {
                Ok(inputs) => inputs.into_iter().collect(),
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
            };
            let status = check(&plan, format, strict, &inputs);
            if status == ExitCode::SUCCESS && typecheck {
                match project::typecheck(&plan) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(error) => {
                        eprintln!("{error}");
                        ExitCode::FAILURE
                    }
                }
            } else {
                status
            }
        }
        Command::Validate {
            plan,
            mut target,
            think_time,
            flow,
            parallel,
        } => {
            target.events |= matches!(format, Format::Json);
            execute(
                &plan,
                target,
                None,
                true,
                true,
                None,
                Default::default(),
                think_time,
                flow,
                parallel,
            )
        }
        Command::Run {
            plan,
            mut target,
            workers,
            quiet,
            store,
            load,
        } => {
            target.events |= matches!(format, Format::Json);
            let overrides = bt_engine::Overrides {
                users: load.users,
                ramp_up: load.ramp_up,
                duration: load.duration,
                rate: load.rate,
                workload: load.workload,
            };
            execute(
                &plan,
                target,
                workers,
                false,
                quiet,
                Some(store),
                overrides,
                false,
                None,
                false,
            )
        }
        Command::ImportK6 { script, out } => {
            let result = (|| -> Result<(), String> {
                let source = std::fs::read_to_string(&script).map_err(|e| e.to_string())?;
                let converted =
                    bt_import::k6::convert(&source).map_err(|errors| errors.join("\n"))?;
                let out = out.unwrap_or_else(|| script.with_extension("ts"));
                use std::io::Write;
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&out)
                    .map_err(|e| format!("{}: {e}", out.display()))?;
                file.write_all(converted.source.as_bytes())
                    .map_err(|e| e.to_string())?;
                println!("{}", out.display());
                for note in converted.notes {
                    eprintln!("review: {note}");
                }
                Ok(())
            })();
            match result {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::from(2)
                }
            }
        }
        Command::ImportJmx {
            jmx,
            out,
            report,
            dry_run,
        } => {
            let out = out.unwrap_or_else(|| jmx.with_extension(""));
            let imported = if dry_run {
                bt_import::jmx::read(&jmx).map(|source| {
                    bt_import::convert(
                        &source,
                        jmx.parent(),
                        &jmx.file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                    )
                })
            } else {
                bt_import::import_typescript(&jmx, &out)
            };
            match imported {
                Ok(imported) => {
                    if report || matches!(format, Format::Json) {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&imported.report).expect("json")
                        );
                    } else {
                        if !dry_run {
                            println!("{}", out.join(bt_plan::typescript::MANIFEST).display());
                        }
                        println!("{}", imported.report.summary());
                        let (review, unsupported) = (
                            imported.report.review.len(),
                            imported.report.unsupported.len(),
                        );
                        if review + unsupported > 0 && !dry_run {
                            println!(
                                "{review} to review and {unsupported} not converted: see {}",
                                out.join("import-report.json").display()
                            );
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
        Command::Record {
            port,
            out,
            into,
            flow,
            har,
            name,
            hosts,
            exclude,
            ca_dir,
            ca_days,
            insecure,
            no_correlate,
            correlate_generic,
            rule_files,
            no_user_rules,
            pause,
        } => {
            use bt_import::har as recorder;
            use bt_recorder::proxy;
            // Refused before anything is recorded.
            let (delay, think_variables) = match pause.resolve(0) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
            };
            let target = match RecordingTarget::of(out, into) {
                Ok(target) => target,
                Err(message) => {
                    eprintln!("error: {message}");
                    return ExitCode::FAILURE;
                }
            };
            let flow = flow.unwrap_or_else(|| bt_import::har_project::flow_id_from(&name));
            let rule_files = correlation_files(target.folder(), no_user_rules, rule_files);
            let mut options = proxy::ProxyOptions::new(port);
            options.include = hosts;
            options.exclude = exclude;
            options.insecure_upstream = insecure;
            options.stop_on_interrupt = true;
            options.ca_days = ca_days;
            if let Some(dir) = ca_dir {
                options.ca_dir = dir;
            }
            let recording = match proxy::start(options) {
                Ok(recording) => recording,
                Err(message) => {
                    eprintln!("error: {message}");
                    return ExitCode::FAILURE;
                }
            };
            eprintln!("Recording on {} (HTTP and HTTPS proxy).", recording.address);
            eprintln!(
                "Trust the certificate authority {} in the browser, or open http://bt.recorder/ca.cer through the proxy.",
                recording.ca_path().display()
            );
            eprintln!(
                "Type a transaction name and Enter to start a transaction; `stop`, Ctrl+D, Ctrl+C or http://bt.recorder/stop ends the recording."
            );
            let stopper = recording.stopper();
            let names = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
            {
                let names = names.clone();
                std::thread::spawn(move || {
                    use std::io::{BufRead, IsTerminal};
                    let terminal = std::io::stdin().is_terminal();
                    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                        let line = line.trim().to_owned();
                        if matches!(line.as_str(), "stop" | "q" | "quit") {
                            stopper();
                            return;
                        }
                        if let Ok(mut names) = names.lock() {
                            names.push(line);
                        }
                    }
                    // Ctrl+D at a terminal ends the recording; without one (a background run),
                    // `/__bt/stop` or Ctrl+C does.
                    if terminal {
                        stopper();
                    }
                });
            }
            // Marks are taken from the input thread here, so `Recording` stays on this thread.
            let recording = loop {
                for name in names
                    .lock()
                    .map(|mut n| std::mem::take(&mut *n))
                    .unwrap_or_default()
                {
                    recording.mark(&name);
                    eprintln!(
                        "transaction `{name}` started ({} request(s) so far)",
                        recording.requests()
                    );
                }
                if recording.stopped() {
                    break recording;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            };
            let text = recording.stop();
            let har_path = har.unwrap_or_else(|| target.folder().join(format!("{flow}.har")));
            let written = har_path
                .parent()
                .filter(|dir| !dir.as_os_str().is_empty())
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&har_path, &text));
            if let Err(e) = written {
                eprintln!("error: cannot write {}: {e}", har_path.display());
                return ExitCode::FAILURE;
            }
            let options = recorder::Options {
                name,
                delay,
                think_variables,
                correlation: bt_import::correlate::Choice {
                    no_rules: no_correlate,
                    generic: correlate_generic,
                    rule_files,
                    ..Default::default()
                },
                ..Default::default()
            };
            let source = bt_import::har_project::Source::Har {
                path: &har_path,
                options,
            };
            let code = target.import(format, source, &flow);
            eprintln!("recording kept in {}", har_path.display());
            code
        }
        Command::ImportCurl {
            command,
            file,
            out,
            into,
            flow,
            name,
        } => {
            let text = match (&file, command) {
                (Some(path), _) if path.as_os_str() == "-" => {
                    let mut text = String::new();
                    std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)
                        .map(|_| text)
                        .map_err(|e| format!("cannot read standard input: {e}"))
                }
                (Some(path), _) => std::fs::read_to_string(path)
                    .map_err(|e| format!("cannot read {}: {e}", path.display())),
                (None, Some(command)) => Ok(command),
                (None, None) => Err("give the curl command, quoted, or --file".to_owned()),
            };
            let text = match text {
                // `bt import-curl -X POST https://…` without the leading word.
                Ok(text)
                    if !text.trim_start().starts_with("curl")
                        && !text.trim_start().starts_with("$ curl")
                        && !text.trim_start().starts_with("'curl") =>
                {
                    Ok(format!("curl {text}"))
                }
                other => other,
            };
            let dir = file
                .as_ref()
                .filter(|f| f.as_os_str() != "-")
                .and_then(|f| f.parent().map(std::path::Path::to_path_buf))
                .unwrap_or_else(|| PathBuf::from("."));
            let text = match text {
                Ok(text) => text,
                Err(message) => {
                    eprintln!("error: {message}");
                    return ExitCode::FAILURE;
                }
            };
            let out = out.unwrap_or_else(|| bt_import::free_folder(Path::new("."), &name));
            let target = match RecordingTarget::of(out, into) {
                Ok(target) => target,
                Err(message) => {
                    eprintln!("error: {message}");
                    return ExitCode::FAILURE;
                }
            };
            let flow = flow.unwrap_or_else(|| bt_import::har_project::flow_id_from(&name));
            let source = bt_import::har_project::Source::Curl {
                text: &text,
                dir: &dir,
                name: &name,
            };
            target.import(format, source, &flow)
        }
        Command::ImportHar {
            har,
            out,
            into,
            flow,
            info,
            name,
            hosts,
            keep_errors,
            add_index,
            idle,
            pause,
            no_sec_headers,
            uploads,
            correlations,
            no_correlate,
            correlate_generic,
            rule_files,
            no_user_rules,
            skip,
            include,
        } => {
            use bt_import::har as recorder;
            if info {
                let analysis = std::fs::read_to_string(&har)
                    .map_err(|e| format!("cannot read {}: {e}", har.display()))
                    .and_then(|json| recorder::parse(&json))
                    .map(|parsed| recorder::analyze(&parsed));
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
            let stem = har
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "recorded".into());
            let out = out.unwrap_or_else(|| bt_import::folder_beside(&har));
            let (delay, think_variables) = match pause.resolve(50) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
            };
            let target = match RecordingTarget::of(out, into) {
                Ok(target) => target,
                Err(message) => {
                    eprintln!("error: {message}");
                    return ExitCode::FAILURE;
                }
            };
            let rule_files = correlation_files(target.folder(), no_user_rules, rule_files);
            let options = recorder::Options {
                name: name.unwrap_or_else(|| stem.clone()),
                hosts: if hosts.is_empty() { None } else { Some(hosts) },
                ignore_errors: !keep_errors,
                add_index,
                idle_seconds: idle,
                include_sec_headers: !no_sec_headers,
                delay,
                think_variables,
                uploads: match uploads {
                    UploadMode::Save => recorder::Uploads::SaveFiles,
                    UploadMode::Reference => recorder::Uploads::ReferenceOnly,
                    UploadMode::Body => recorder::Uploads::RecordedBody,
                },
                correlation: bt_import::correlate::Choice {
                    no_rules: no_correlate,
                    generic: correlate_generic,
                    skip,
                    include,
                    rule_files,
                    ..Default::default()
                },
                record_ids: true,
                ..Default::default()
            };
            if correlations {
                let listed = std::fs::read_to_string(&har)
                    .map_err(|e| format!("cannot read {}: {e}", har.display()))
                    .and_then(|json| recorder::parse(&json))
                    .and_then(|parsed| recorder::proposals(&parsed, &options));
                return match listed {
                    Ok(mut proposals) => {
                        for proposal in &mut proposals {
                            proposal.enabled = options.correlation.applies(proposal);
                        }
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&proposals).expect("json")
                        );
                        ExitCode::SUCCESS
                    }
                    Err(message) => {
                        eprintln!("error: {message}");
                        ExitCode::FAILURE
                    }
                };
            }
            let flow = flow.unwrap_or_else(|| bt_import::har_project::flow_id_from(&stem));
            let source = bt_import::har_project::Source::Har {
                path: &har,
                options,
            };
            target.import(format, source, &flow)
        }
        Command::Pack {
            plan,
            output,
            include,
            params,
            include_secrets,
            no_data,
        } => {
            let options = bt_plan::pack::Options {
                output,
                include,
                params,
                include_secrets,
                exclude_data: no_data,
                engine: env!("CARGO_PKG_VERSION").into(),
            };
            let result = project::pack(&plan, &options);
            if matches!(format, Format::Json) {
                let value = match &result {
                    Ok(packed) => serde_json::to_value(packed),
                    Err(refused) => serde_json::to_value(refused),
                };
                println!(
                    "{}",
                    serde_json::to_string_pretty(&value.expect("json")).expect("json")
                );
            }
            match result {
                Ok(packed) => {
                    if matches!(format, Format::Text) {
                        for warning in &packed.warnings {
                            eprintln!("warning: {warning}");
                        }
                        let kib = |bytes: u64| bytes.div_ceil(1024);
                        println!("{}", packed.output.display());
                        eprintln!(
                            "{} file(s), {} KiB packed into {} KiB",
                            packed.files.len(),
                            kib(packed.total_size),
                            kib(packed.archive_size)
                        );
                        if !packed.external.is_empty() {
                            eprintln!(
                                "data left out, read from beside the archive: {}",
                                packed.external.join(", ")
                            );
                        }
                    }
                    ExitCode::SUCCESS
                }
                Err(refused) => {
                    if matches!(format, Format::Text) {
                        for warning in &refused.warnings {
                            eprintln!("warning: {warning}");
                        }
                        for error in &refused.errors {
                            eprintln!("error: {error}");
                        }
                        eprintln!("nothing was packed");
                    }
                    ExitCode::FAILURE
                }
            }
        }
        Command::Schema {} => {
            let schema = bt_plan::schema();
            println!("{}", serde_json::to_string_pretty(&schema).expect("schema"));
            ExitCode::SUCCESS
        }
    }
}

fn check(
    plan: &std::path::Path,
    format: Format,
    strict: bool,
    inputs: &std::collections::BTreeMap<String, String>,
) -> ExitCode {
    let (mut loaded, resolved) = bt_agent::check::project(plan, Default::default(), inputs);
    let typescript = bt_plan::typescript::is_typescript(plan);
    let evaluated = resolved.is_some();
    if let Some(resolved) = resolved {
        loaded.plan = resolved.plan;
        loaded.diagnostics.extend(resolved.diagnostics);
    }
    let parameters = parameters::used(&loaded);
    let errors = loaded
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .count();
    let warnings = loaded
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .count();
    match format {
        Format::Text => {
            if typescript {
                eprintln!(
                    "Checked TypeScript and project configuration. Flow bodies were not run."
                );
            }
            if !parameters.is_empty() {
                eprintln!("Parameters: {}", parameters.join(", "));
            }
            for diagnostic in &loaded.diagnostics {
                eprintln!("{diagnostic}");
            }
            if let Some(plan) = &loaded.plan {
                eprintln!(
                    "{}: {} flow(s), {} test(s), {} file(s): {errors} error(s), {warnings} warning(s)",
                    plan.name,
                    plan.flows.len(),
                    plan.tests.len(),
                    loaded.files.len()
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
                        "severity": d.severity,
                        "code": d.code,
                        "message": d.message,
                        "file": d.file,
                        "line": d.line,
                        "column": d.column,
                        "path": d.path,
                    })
                })
                .collect();
            println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "errors": errors, "warnings": warnings, "diagnostics": items, "parameters": parameters, "checks": {"syntax":true,"imports":true,"resolvedConfiguration":evaluated || !typescript,"typeChecking":false} })).expect("json"));
        }
    }
    if errors > 0 || (strict && warnings > 0) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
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
    store: Store,
    project: &std::path::Path,
    test: Option<&str>,
    events: bool,
) -> Result<(Option<bt_writer_db::Config>, Option<results::Run>), String> {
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
        response_bodies: store.response_bodies,
        queue_bytes: (store.queue_mb as usize).saturating_mul(1024 * 1024),
    };
    let Some(url) = store.url else {
        let Some(test) = test else {
            return Ok((None, None));
        };
        // Storage the user asked for, or that Studio reads back (--events), must work. The
        // implicit default must not stop a run, for example from a read-only CI checkout.
        let required = events
            || store.results_dir.is_some()
            || store.run_name.is_some()
            || !store.description.is_empty();
        let root = store
            .results_dir
            .unwrap_or_else(|| results::directory(project));
        let name = store
            .run_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(test);
        return match results::Run::start(root.clone(), test, name, &store.description, &mut config)
        {
            Ok(run) => Ok((Some(config), Some(run))),
            Err(error) if !required => {
                eprintln!(
                    "warning: running without local results: cannot open {}: {error}. Pass --no-db to skip local storage.",
                    root.display()
                );
                Ok((None, None))
            }
            Err(error) => Err(error),
        };
    };
    let (run_id, token) =
        match (store.run_id, store.token, store.admin_token) {
            (Some(run_id), Some(token), _) => (run_id, token),
            (run_id, None, Some(admin)) => {
                let mut bytes = [0u8; 32];
                getrandom::fill(&mut bytes)
                    .map_err(|e| format!("cannot generate a DB producer token: {e}"))?;
                let token = hex::encode(bytes);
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
                eprintln!("BreakTest DB run: {run_id}");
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

fn execute(
    plan: &std::path::Path,
    target: Target,
    workers: Option<usize>,
    validate: bool,
    quiet: bool,
    store: Option<Store>,
    overrides: bt_engine::Overrides,
    think_time: bool,
    flow: Option<String>,
    parallel: bool,
) -> ExitCode {
    let csv_stdout = target.csv.as_deref() == Some(std::path::Path::new("-"));
    if csv_stdout && target.events {
        eprintln!("--csv - cannot be combined with --events: stdout must contain only CSV");
        return ExitCode::FAILURE;
    }
    if target.events {
        println!(
            "{}",
            serde_json::json!({"type": "phase", "message": "Checking and compiling the project…"})
        );
    }
    let inputs = match parameters::load(target.params.as_deref(), &target.parameters) {
        Ok(values) => values,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::FAILURE;
        }
    };
    if inputs.keys().any(|key| key.starts_with("__bt_secret_")) {
        eprintln!(
            "reserved parameter prefix; supply runtime credentials with --secret or --secrets"
        );
        return ExitCode::FAILURE;
    }
    let secrets = match parameters::load(target.secrets.as_deref(), &target.secret_values) {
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
    let loaded = match project::load_for_execution(plan, &inputs, validate && target.test.is_none())
    {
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
            program.params = inputs.clone();
            program.params.extend(
                secrets
                    .iter()
                    .map(|(k, v)| (format!("__bt_secret_{k}"), v.clone())),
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
    let (writer, local_run) = match store
        .map(|store| writer(store, plan, target.test.as_deref(), target.events))
        .transpose()
    {
        Ok(writer) => writer.unwrap_or_default(),
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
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
    if target.control {
        let history = local_run.as_ref().map(results::Run::scatter_history);
        let flag = stop.clone();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if line.trim() == "stop" {
                    flag.store(true, std::sync::atomic::Ordering::Relaxed);
                    break;
                }
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&line)
                    && let Some(series) = value.get("scatter")
                    && let Ok(selected) =
                        serde_json::from_value::<Option<bt_engine::ScatterSeries>>(series.clone())
                {
                    scatter.send_replace(selected.clone());
                    if let Some(history) = &history {
                        let _ = history.send(selected);
                    }
                }
            }
        });
    }
    let events = target.events;
    let mut options = bt_engine::Options::new()
        .insecure(target.insecure)
        .validate(validate)
        .quiet(quiet)
        .events(events)
        .stop(stop.clone())
        .run_details(studio_run_details);
    options.test = target.test;
    options.workers = workers;
    if let Some(config) = writer {
        options = options.sink(std::sync::Arc::new(bt_writer_db::Sink::new(config)));
    }
    if let Some(path) = target.csv {
        options = options.sink(std::sync::Arc::new(bt_writer_csv::Sink::new(path)));
    }
    let flow = flow.map(|id| {
        if program.flows.contains_key(&id) {
            id
        } else {
            loaded.flow_sources.get(&id).cloned().unwrap_or(id)
        }
    });
    let outcome = bt_engine::run_controlled(
        program,
        &options,
        flow.as_deref(),
        parallel,
        target.control.then_some(subscription),
    );
    let mut unfinalized = false;
    if let Some(run) = local_run {
        let saved = events.then(|| run.saved_event());
        if let Err(message) = run.finish(&outcome, stop.load(std::sync::atomic::Ordering::Relaxed))
        {
            unfinalized = true;
            // The catalog records an engine failure too; it is reported once, below.
            if outcome
                .as_ref()
                .err()
                .is_none_or(|error| error.to_string() != message)
            {
                eprintln!("Cannot finalize local results: {message}");
            }
        } else if let Some(event) = saved {
            println!("{event}");
        }
    }
    let status = match outcome {
        Ok(summary) => {
            if events {
                println!("{}", summary.to_json());
            } else if csv_stdout {
                eprint!("{summary}");
            } else {
                print!("{summary}");
            }
            let unwritten = matches!(summary.written, Some(Err(_)))
                || matches!(summary.csv_written, Some(Err(_)));
            if let Some(failure) = &summary.failure {
                eprintln!("error: {failure}");
            }
            if summary.thresholds.results.iter().any(|rule| !rule.passed)
                || (validate && summary.errors() > 0)
                || summary.script_errors > 0
                || summary.failure.is_some()
                || unwritten
            {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(error) => {
            for message in error.messages() {
                eprintln!("error: {message}");
            }
            ExitCode::FAILURE
        }
    };
    if unfinalized {
        ExitCode::FAILURE
    } else {
        status
    }
}

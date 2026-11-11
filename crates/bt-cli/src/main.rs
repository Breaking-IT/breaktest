//! `bt`: the command line of the engine.

use bt_plan::Severity;
use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "bt", version, about = "Performance testing: check, validate and run plans")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check a plan without running it: syntax, references, files, values.
    Check {
        /// The plan file.
        plan: PathBuf,
        #[arg(long, value_enum, default_value_t = Format::Text)]
        format: Format,
        /// Treat warnings as errors.
        #[arg(long)]
        strict: bool,
    },
    /// Run every flow of a scenario once with one user and show each request.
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

#[derive(clap::Args)]
struct Target {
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
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Text,
    Json,
}

fn main() -> ExitCode {
    bt_engine::startup::launched();
    match Cli::parse().command {
        Command::Check { plan, format, strict } => check(&plan, format, strict),
        Command::Validate { plan, target } => execute(&plan, target, None, true, true, None),
        Command::Run { plan, target, workers, quiet, store } => execute(&plan, target, workers, false, quiet, Some(store)),
        Command::Schema { fragment } => {
            let schema = if fragment { bt_plan::fragment_schema() } else { bt_plan::schema() };
            println!("{}", serde_json::to_string_pretty(&schema).expect("schema"));
            ExitCode::SUCCESS
        }
    }
}

fn check(plan: &std::path::Path, format: Format, strict: bool) -> ExitCode {
    let loaded = bt_plan::check(plan);
    let errors = loaded.diagnostics.iter().filter(|d| d.severity == Severity::Error).count();
    let warnings = loaded.diagnostics.len() - errors;
    match format {
        Format::Text => {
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
            println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "errors": errors, "warnings": warnings, "diagnostics": items })).expect("json"));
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

fn execute(plan: &std::path::Path, target: Target, workers: Option<usize>, validate: bool, quiet: bool, store: Option<Store>) -> ExitCode {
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
        Ok(program) => std::sync::Arc::new(program),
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
    let events = target.events;
    let options = bt_engine::Options { scenario: target.scenario, profile: target.profile, workers, insecure: target.insecure, validate, quiet, writer, events };
    match bt_engine::run(program, &options) {
        Ok(summary) => {
            if events {
                println!("{}", summary.to_json());
            } else {
                print!("{summary}");
            }
            let unwritten = matches!(summary.written, Some(Err(_)));
            if (validate && summary.errors() > 0) || unwritten { ExitCode::FAILURE } else { ExitCode::SUCCESS }
        }
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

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
    /// Print the JSON Schema of the plan format, for editors.
    Schema {
        /// Schema of an included file (a list of steps) instead of a whole plan.
        #[arg(long)]
        fragment: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Text,
    Json,
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Check { plan, format, strict } => check(&plan, format, strict),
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

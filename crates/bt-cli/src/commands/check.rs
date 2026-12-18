//! `bt check`: a project's diagnostics, without running a flow. `bt check-server` gives
//! Studio the same check, request after request.
use super::Format;
use crate::{parameters, project};
use bt_plan::Severity;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(clap::Args)]
pub struct Check {
    /// The project folder or its breaktest.config.ts, or a packed project (.btz).
    #[arg(default_value = ".")]
    project: PathBuf,
    /// Treat warnings as errors.
    #[arg(long)]
    strict: bool,
    /// Configuration input as NAME=VALUE (repeatable); overrides --param-file.
    #[arg(long = "param", value_name = "NAME=VALUE")]
    parameters: Vec<String>,
    /// Configuration inputs from a JSON name/value mapping.
    #[arg(long, value_name = "FILE")]
    param_file: Option<PathBuf>,
    /// Also run the project's installed TypeScript compiler (tsc --noEmit).
    #[arg(long)]
    typecheck: bool,
}

impl Check {
    pub fn run(self, format: Format) -> ExitCode {
        let Self {
            project,
            strict,
            parameters,
            param_file,
            typecheck,
        } = self;
        let inputs = match parameters::load(param_file.as_deref(), &parameters) {
            Ok(inputs) => inputs.into_iter().collect(),
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        };
        let status = check(&project, format, strict, &inputs);
        if status == ExitCode::SUCCESS && typecheck {
            match project::typecheck(&project) {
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
}

/// Studio's side of the check: it has no V8 of its own, so it keeps this process running
/// and asks it (`bt_plan::check_server`). Standard output is replies only.
#[derive(clap::Args)]
pub struct CheckServer {}

impl CheckServer {
    pub fn run(self) -> ExitCode {
        match bt_check::serve(std::io::stdin().lock(), std::io::stdout().lock()) {
            Ok(()) => ExitCode::SUCCESS,
            // Studio went away (quit or closed the window) while a check ran: its end of the
            // pipe is closed, and so most likely is standard error, where `eprintln!` would
            // panic. Nobody waits for a reply: end quietly.
            Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
            Err(error) => {
                use std::io::Write as _;
                let _ = writeln!(std::io::stderr(), "{error}");
                ExitCode::FAILURE
            }
        }
    }
}

fn check(
    plan: &Path,
    format: Format,
    strict: bool,
    inputs: &std::collections::BTreeMap<String, String>,
) -> ExitCode {
    let (mut loaded, resolved) = bt_check::project(plan, Default::default(), inputs);
    let typescript = bt_plan::typescript::is_typescript(plan);
    let evaluated = resolved.is_some();
    if let Some(resolved) = resolved {
        loaded.plan = resolved.plan;
        loaded.diagnostics.extend(resolved.diagnostics);
    }
    let parameters = bt_check::parameters(&loaded);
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

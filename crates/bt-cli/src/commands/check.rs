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
    /// Fail on unresolved import markers and unsupported items in migration reports.
    #[arg(long)]
    migration_strict: bool,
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
            migration_strict,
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
        let status = check(&project, format, strict, migration_strict, &inputs);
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
    migration_strict: bool,
    inputs: &std::collections::BTreeMap<String, String>,
) -> ExitCode {
    let (mut loaded, resolved) = bt_check::project(plan, Default::default(), inputs);
    let typescript = bt_plan::typescript::is_typescript(plan);
    let evaluated = resolved.is_some();
    if let Some(resolved) = resolved {
        loaded.plan = resolved.plan;
        loaded.diagnostics.extend(resolved.diagnostics);
    }
    if migration_strict {
        if typescript {
            migration(&mut loaded);
        } else {
            loaded.report(
                Severity::Error,
                "migration-source",
                0,
                &[],
                "Check the unpacked TypeScript project so its migration reports can be inspected",
            );
        }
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

fn migration(loaded: &mut bt_plan::Loaded) {
    use std::fs;
    let mut findings = Vec::new();
    let mut issue = |file: &Path, line, severity, code, message| {
        findings.push(bt_plan::Diagnostic {
            file: file.to_owned(),
            line,
            column: usize::from(line > 0),
            severity,
            code,
            message,
            path: String::new(),
        });
    };
    for file in &loaded.files {
        let path = &file.path;
        let Ok(source) = fs::read_to_string(path) else {
            issue(
                path,
                0,
                Severity::Error,
                "migration-source",
                "Could not read migration source".into(),
            );
            continue;
        };
        for (line, comment) in bt_plan::typescript::migration_markers(&source) {
            issue(
                path,
                line,
                Severity::Error,
                "migration-marker",
                comment.into(),
            );
        }
    }
    let root = loaded.dir_of(0);
    let mut reports = vec![root.join("import-report.json")];
    let imports = root.join("imports");
    if imports.is_dir() {
        match fs::read_dir(&imports) {
            Ok(paths) => {
                for item in paths {
                    match item {
                        Ok(dir) if dir.file_type().is_ok_and(|t| t.is_dir()) => {
                            reports.push(dir.path().join("import-report.json"))
                        }
                        Err(err) => issue(
                            &imports,
                            0,
                            Severity::Error,
                            "migration-report",
                            err.to_string(),
                        ),
                        _ => {}
                    }
                }
            }
            Err(err) => issue(
                &imports,
                0,
                Severity::Error,
                "migration-report",
                err.to_string(),
            ),
        }
    }
    reports.sort();
    for path in reports {
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                issue(&path, 0, Severity::Error, "migration-report", e.to_string());
                continue;
            }
        };
        let report = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap_or_default();
        if !report.is_object() {
            issue(
                &path,
                0,
                Severity::Error,
                "migration-report",
                "Invalid import report".into(),
            );
            continue;
        }
        for (key, severity) in [
            ("unsupported", Severity::Error),
            ("scripts", Severity::Error),
            ("review", Severity::Warning),
        ] {
            let Some(items) = report.get(key) else {
                continue;
            };
            let Some(items) = items.as_array() else {
                issue(
                    &path,
                    0,
                    Severity::Error,
                    "migration-report",
                    format!("Invalid {key} list"),
                );
                continue;
            };
            for item in items.iter().filter(|v| v["resolved"] != true) {
                if key == "scripts" {
                    if item["status"] == "untranslated" {
                        issue(
                            &path,
                            0,
                            Severity::Error,
                            "migration-script",
                            format!(
                                "Untranslated script: {}",
                                item["file"].as_str().unwrap_or("unknown")
                            ),
                        );
                    }
                    continue;
                }
                let location = item["path"].as_str().unwrap_or("Import");
                let reason = item["reason"]
                    .as_str()
                    .unwrap_or("Unresolved migration item");
                issue(
                    &path,
                    0,
                    severity,
                    "migration-report",
                    format!("{location} — {reason}"),
                );
            }
        }
    }
    loaded.diagnostics.extend(findings);
}

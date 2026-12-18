//! Discover the same flow IDs and test names that validate and run accept.
use super::{Format, Table, failed};
use crate::{parameters, project};
use clap::{Args, Subcommand};
use serde_json::json;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct List {
    #[command(subcommand)]
    command: Option<Selection>,
    #[command(flatten)]
    all: Project,
}

#[derive(Subcommand)]
enum Selection {
    /// Show flow names and IDs for `bt validate --flow`.
    Flows(Project),
    /// Show test names for `bt validate --test` and `bt run --test`, with their flows.
    Tests(Project),
}

#[derive(Args)]
struct Project {
    /// The project folder or its breaktest.config.ts, or a packed project (.btz).
    #[arg(default_value = ".")]
    project: PathBuf,
    /// Configuration input as NAME=VALUE (repeatable). Overrides --param-file.
    #[arg(long = "param", value_name = "NAME=VALUE")]
    parameters: Vec<String>,
    /// Configuration inputs from a JSON name/value mapping.
    #[arg(long, value_name = "FILE")]
    param_file: Option<PathBuf>,
}

impl List {
    pub fn run(self, format: Format) -> ExitCode {
        let (source, flows, tests) = match self.command {
            None => (self.all, true, true),
            Some(Selection::Flows(source)) => (source, true, false),
            Some(Selection::Tests(source)) => (source, false, true),
        };
        let inputs =
            match parameters::configuration(source.param_file.as_deref(), &source.parameters) {
                Ok(inputs) => inputs,
                Err(error) => return failed(error),
            };
        let loaded = match project::load_for_execution(&source.project, &inputs, true) {
            Ok(loaded) => loaded,
            Err(errors) => return failed(errors.join("\n")),
        };
        for diagnostic in &loaded.diagnostics {
            eprintln!("{diagnostic}");
        }
        if loaded.has_errors() {
            return ExitCode::FAILURE;
        }
        let Some(plan) = loaded.plan else {
            return failed("Could not resolve the project");
        };
        let flow_name = |id: &String| {
            plan.flows
                .get(id)
                .and_then(|f| f.name.as_ref())
                .unwrap_or(id)
                .clone()
        };
        match format {
            Format::Json => {
                let mut listing = json!({"project": plan.name});
                if flows {
                    listing["flows"] = plan
                        .flows
                        .keys()
                        .map(|id| {
                            json!({
                                "id": id, "name": flow_name(id)
                            })
                        })
                        .collect();
                }
                if tests {
                    listing["tests"] = plan
                        .tests
                        .iter()
                        .map(|(name, t)| {
                            json!({
                                "name": name, "duration": t.duration,
                                "flows": t.flows.iter().map(|w| &w.flow).collect::<Vec<_>>(),
                                "setup": t.setup, "teardown": t.teardown
                            })
                        })
                        .collect();
                }
                println!("{listing}");
            }
            Format::Text => {
                if flows {
                    if plan.flows.is_empty() {
                        println!("No flows defined.");
                    } else {
                        let mut table = Table::new(["Flow name (--flow)", "Flow ID"]);
                        for id in plan.flows.keys() {
                            table.row([flow_name(id), id.clone()]);
                        }
                        print!("{table}");
                    }
                }
                if flows && tests {
                    println!();
                }
                if tests {
                    if plan.tests.is_empty() {
                        println!("No tests defined.");
                    } else {
                        let mut table = Table::new(["Test (--test)", "Duration", "Flows"]);
                        for (name, test) in &plan.tests {
                            let names = test
                                .setup
                                .iter()
                                .map(|id| format!("{} (setup)", flow_name(id)))
                                .chain(test.flows.iter().map(|w| flow_name(&w.flow)))
                                .chain(
                                    test.teardown
                                        .iter()
                                        .map(|id| format!("{} (teardown)", flow_name(id))),
                                )
                                .collect::<Vec<_>>();
                            table.row([
                                name.clone(),
                                bt_plan::duration::format(test.duration.0),
                                names.join(", "),
                            ]);
                        }
                        print!("{table}");
                    }
                }
            }
        }
        ExitCode::SUCCESS
    }
}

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
    /// Only what is in this folder and the folders inside it, such as "Checkout benchmark".
    #[arg(long, value_name = "FOLDER")]
    folder: Option<String>,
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
        let wanted = source.folder.as_deref();
        let shown = |folder: Option<&str>| {
            wanted.is_none_or(|wanted| folder.is_some_and(|f| bt_plan::folder::within(f, wanted)))
        };
        let listed_flows: Vec<(&String, Option<&str>)> = plan
            .flows
            .keys()
            .map(|id| (id, bt_plan::folder::of_flow(id)))
            .filter(|(_, folder)| flows && shown(*folder))
            .collect();
        let listed_tests: Vec<_> = plan
            .tests
            .iter()
            .filter(|(_, test)| tests && shown(test.folder.as_deref()))
            .collect();
        if let Some(wanted) = wanted
            && listed_flows.is_empty()
            && listed_tests.is_empty()
        {
            let mut known = std::collections::BTreeMap::new();
            let test_folders = plan.tests.values().filter_map(|t| t.folder.as_deref());
            let flow_folders = plan
                .flows
                .keys()
                .filter_map(|id| bt_plan::folder::of_flow(id));
            for folder in test_folders
                .filter(|_| tests)
                .chain(flow_folders.filter(|_| flows))
            {
                known
                    .entry(bt_plan::folder::key(folder))
                    .or_insert_with(|| format!("`{folder}`"));
            }
            return failed(if known.is_empty() {
                format!("Nothing is in folder `{wanted}`: the project has no folders here")
            } else {
                let known = known.into_values().collect::<Vec<_>>().join(", ");
                format!("Nothing is in folder `{wanted}`. Folders: {known}")
            });
        }
        let flow_name = |id: &String| {
            plan.flows
                .get(id)
                .and_then(|f| f.name.as_ref())
                .unwrap_or(id)
                .clone()
        };
        let none = |what: &str| match wanted {
            Some(folder) => format!("No {what} in folder `{folder}`."),
            None => format!("No {what} defined."),
        };
        match format {
            Format::Json => {
                let mut listing = json!({"project": plan.name});
                if flows {
                    listing["flows"] = listed_flows
                        .iter()
                        .map(|(id, folder)| {
                            in_folder(json!({"id": id, "name": flow_name(id)}), *folder)
                        })
                        .collect();
                }
                if tests {
                    listing["tests"] = listed_tests
                        .iter()
                        .map(|(name, t)| {
                            in_folder(
                                json!({
                                    "name": name, "duration": t.duration,
                                    "flows": t.flows.iter().map(|w| &w.flow).collect::<Vec<_>>(),
                                    "setup": t.setup, "teardown": t.teardown
                                }),
                                t.folder.as_deref(),
                            )
                        })
                        .collect();
                }
                println!("{listing}");
            }
            Format::Text => {
                if flows {
                    if listed_flows.is_empty() {
                        println!("{}", none("flows"));
                    } else {
                        // The flow ID shows the folder.
                        let mut table = Table::new(["Flow name (--flow)", "Flow ID"]);
                        for (id, _) in &listed_flows {
                            table.row([flow_name(id), (*id).clone()]);
                        }
                        print!("{table}");
                    }
                }
                if flows && tests {
                    println!();
                }
                if tests {
                    if listed_tests.is_empty() {
                        println!("{}", none("tests"));
                    } else {
                        let folders = listed_tests.iter().any(|(_, test)| test.folder.is_some());
                        let mut head = vec!["Test (--test)", "Duration", "Flows"];
                        if folders {
                            head.insert(1, "Folder");
                        }
                        let mut table = Table::new(head);
                        for (name, test) in &listed_tests {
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
                            let mut row = vec![
                                (*name).clone(),
                                bt_plan::duration::format(test.duration.0),
                                names.join(", "),
                            ];
                            if folders {
                                row.insert(1, test.folder.clone().unwrap_or_default());
                            }
                            table.row(row);
                        }
                        print!("{table}");
                    }
                }
            }
        }
        ExitCode::SUCCESS
    }
}

/// A listed flow or test, with its folder when it is in one.
fn in_folder(mut entry: serde_json::Value, folder: Option<&str>) -> serde_json::Value {
    if let Some(folder) = folder {
        entry["folder"] = json!(folder);
    }
    entry
}

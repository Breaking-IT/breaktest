//! Project setup and agent support: `bt schema`, `bt guide`, `bt init-types`, `bt init-agent`
//! and `bt mcp`.
use super::{Format, failed};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(clap::Args)]
pub struct Schema {}

impl Schema {
    pub fn run(self) -> ExitCode {
        let schema = bt_plan::schema();
        println!("{}", serde_json::to_string_pretty(&schema).expect("schema"));
        ExitCode::SUCCESS
    }
}

#[derive(clap::Args)]
pub struct Guide {}

impl Guide {
    pub fn run(self, format: Format) -> ExitCode {
        let exe = std::env::current_exe().unwrap_or_else(|_| "bt".into());
        let guide = bt_agent::typescript::reference(&exe, bt_plan::typescript::MANIFEST);
        match format {
            Format::Text => print!("{guide}"),
            Format::Json => println!("{}", serde_json::json!({"guide":guide})),
        };
        ExitCode::SUCCESS
    }
}

#[derive(clap::Args)]
pub struct InitTypes {
    /// The project folder.
    #[arg(default_value = ".")]
    project: PathBuf,
}

impl InitTypes {
    pub fn run(self, format: Format) -> ExitCode {
        match bt_plan::editor_support::enable(&self.project) {
            Ok(status) => {
                match format {
                    Format::Text => println!("{status}"),
                    Format::Json => println!(
                        "{}",
                        serde_json::json!({"project": self.project, "status": status})
                    ),
                }
                ExitCode::SUCCESS
            }
            Err(error) => failed(error),
        }
    }
}

#[derive(clap::Args)]
pub struct InitAgent {
    /// The project folder.
    #[arg(default_value = ".")]
    project: PathBuf,
}

impl InitAgent {
    pub fn run(self, format: Format) -> ExitCode {
        match std::env::current_exe()
            .map_err(|e| e.to_string())
            .and_then(|exe| bt_agent::init_agent(&self.project, &exe))
        {
            Ok(created) => {
                match format {
                    Format::Json => println!("{created}"),
                    Format::Text => {
                        for file in created["created"].as_array().into_iter().flatten() {
                            println!("created {}", file.as_str().unwrap_or_default());
                        }
                        if let Some(note) = created["note"].as_str() {
                            eprintln!("{note}");
                        }
                    }
                }
                ExitCode::SUCCESS
            }
            Err(error) => failed(error),
        }
    }
}

#[derive(clap::Args)]
pub struct Mcp {
    /// The folder the tools may read and write.
    #[arg(long, default_value = ".")]
    root: PathBuf,
    /// The project open in the editor, inside the root: its folder or breaktest.config.ts.
    #[arg(long, value_name = "PROJECT")]
    project: Option<PathBuf>,
    /// Permit explicit load runs, still bounded by a timeout.
    #[arg(long)]
    allow_load: bool,
}

impl Mcp {
    /// Standard output is the protocol, whatever `--format` says.
    pub fn run(self) -> ExitCode {
        match std::env::current_exe()
            .map_err(|e| e.to_string())
            .and_then(|exe| {
                bt_agent::serve(&self.root, self.project.as_deref(), exe, self.allow_load)
            }) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => failed(error),
        }
    }
}

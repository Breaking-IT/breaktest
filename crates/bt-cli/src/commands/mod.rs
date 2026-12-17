//! One module per command (or family of commands); `main` parses and dispatches.
pub mod agent;
mod banner;
pub mod browser;
pub mod check;
pub mod cloud;
pub mod control;
pub mod execute;
pub mod import;
pub mod pack;
mod publish;
pub mod record;
mod report;
pub mod results;
pub mod starter;

use std::process::ExitCode;

/// What a command prints on standard output: text for people, or JSON. Commands whose output
/// is data for a program (`schema`, `results dashboard`, `import-har --info`) print JSON either
/// way; errors and progress always go to standard error as text.
#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Format {
    Text,
    Json,
}

/// Reports a failure on standard error.
pub(crate) fn failed(error: impl std::fmt::Display) -> ExitCode {
    eprintln!("{error}");
    ExitCode::FAILURE
}

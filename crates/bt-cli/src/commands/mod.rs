//! One module per command (or family of commands); `main` parses and dispatches.
pub mod agent;
mod banner;
pub mod browser;
pub mod check;
pub mod cloud;
pub mod control;
pub mod execute;
pub mod generator;
pub mod import;
pub mod list;
pub mod monitoring;
pub mod network;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub mod network_helper;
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

/// Columns aligned to their widest cell.
struct Table {
    rows: Vec<Vec<String>>,
}

impl Table {
    fn new<S: Into<String>>(header: impl IntoIterator<Item = S>) -> Table {
        Table {
            rows: vec![header.into_iter().map(Into::into).collect()],
        }
    }

    fn row(&mut self, cells: impl IntoIterator<Item = String>) {
        self.rows.push(cells.into_iter().collect());
    }
}

impl std::fmt::Display for Table {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let columns = self.rows.iter().map(Vec::len).max().unwrap_or(0);
        let widths: Vec<usize> = (0..columns)
            .map(|i| {
                self.rows
                    .iter()
                    .filter_map(|row| row.get(i))
                    .map(|cell| cell.chars().count())
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        for row in &self.rows {
            let line: Vec<String> = row
                .iter()
                .zip(&widths)
                .map(|(cell, width)| format!("{cell:width$}"))
                .collect();
            writeln!(f, "{}", line.join("  ").trim_end())?;
        }
        Ok(())
    }
}

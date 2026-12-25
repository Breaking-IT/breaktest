//! `bt results`: the saved runs of a project, through `bt-results`.
use super::{Format, Table, failed};
use bt_results::{RunRecord, SeriesStatistics};
use clap::{Args, Subcommand};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct Results {
    #[command(subcommand)]
    command: Option<ResultsCommand>,
    #[command(flatten)]
    list: Location,
}

#[derive(Subcommand)]
enum ResultsCommand {
    /// List the saved runs, the latest first (the default).
    List(Location),
    /// Show one saved run and its final statistics per transaction and request, or the
    /// statistics of a time window of the run.
    Show(Show),
    /// Write one saved run to a portable .btresult file.
    Export(Export),
    /// Render a saved run or single-run .btresult as HTML, JSON or Markdown.
    Report(Report),
    /// Add the run in a .btresult file to the saved runs.
    Import(Import),
    /// Attach a PerfMon CSV, TSV or binary BLG log to a saved test.
    ImportPerfmon(Perfmon),
    /// Print one saved run's dashboard as JSON: its reporting intervals per series, summary,
    /// final statistics and latest errors.
    Dashboard(Dashboard),
}

/// Whose results: a project's (`results/` beside it) or a results directory.
#[derive(Args)]
struct Location {
    /// The project folder or its breaktest.config.ts; its runs are saved in results/ beside it.
    #[arg(default_value = ".")]
    project: PathBuf,
    /// The results directory to use instead of the project's.
    #[arg(long, value_name = "DIR", conflicts_with = "project")]
    results_dir: Option<PathBuf>,
}

impl Location {
    fn root(&self) -> PathBuf {
        self.results_dir
            .clone()
            .unwrap_or_else(|| bt_results::directory(&self.project))
    }
}

#[derive(Args)]
struct Perfmon {
    run_id: String,
    file: PathBuf,
    /// Override the log's UTC offset, in minutes east of UTC (e.g. -480 for UTC-08).
    #[arg(long, allow_hyphen_values = true)]
    utc_offset_minutes: Option<i32>,
    #[command(flatten)]
    location: Location,
}
impl Perfmon {
    fn run(self, format: Format) -> Result<(), bt_results::Error> {
        let result = bt_results::monitoring::import_perfmon(
            &self.location.root(),
            &self.run_id,
            &[self.file],
            self.utc_offset_minutes,
        )?;
        match format {
            Format::Json => println!("{result}"),
            Format::Text => eprintln!(
                "Added {} readings across {} series. {} rows in the test window, {} outside, {} missing values.{}",
                result["values"],
                result["series"],
                result["matched"],
                result["outside"],
                result["missing"],
                if result.get("recovered").is_some() {
                    " Recovered BLG alignment in memory. Verify readings against the source."
                } else {
                    ""
                }
            ),
        }
        Ok(())
    }
}

#[derive(Args)]
struct Show {
    /// The run's ID, as `bt results` lists it.
    run_id: String,
    #[command(flatten)]
    location: Location,
    /// Statistics of the samples from this time on, in seconds from the run start.
    #[arg(long, value_name = "SECONDS")]
    from: Option<f64>,
    /// Statistics of the samples until this time, in seconds from the run start.
    #[arg(long, value_name = "SECONDS")]
    to: Option<f64>,
}

#[derive(Args)]
struct Export {
    /// The run's ID, as `bt results` lists it.
    run_id: String,
    /// The file to write, ending in .btresult.
    file: PathBuf,
    #[command(flatten)]
    location: Location,
}

#[derive(Args)]
struct Report {
    /// A saved run ID or a single-run .btresult archive.
    source: String,
    /// Compare against this second saved run ID or .btresult (HTML only).
    #[arg(long)]
    compare: Option<String>,
    #[command(flatten)]
    location: Location,
    /// Report file (.html, .json or .md). Repeatable. Use FORMAT:FILE for other extensions.
    #[arg(long, short, required = true, value_name = "[FORMAT:]FILE")]
    output: Vec<super::report::Destination>,
}

#[derive(Args)]
struct Import {
    /// The .btresult file.
    file: PathBuf,
    #[command(flatten)]
    location: Location,
}

#[derive(Args)]
struct Dashboard {
    /// The run's ID, as `bt results` lists it.
    run_id: String,
    #[command(flatten)]
    location: Location,
}

impl Results {
    pub fn run(self, format: Format) -> ExitCode {
        let result = match self.command {
            None => list(&self.list, format),
            Some(ResultsCommand::List(location)) => list(&location, format),
            Some(ResultsCommand::Show(show)) => show.run(format),
            Some(ResultsCommand::Export(export)) => export.run(format),
            Some(ResultsCommand::Report(report)) => report.run(format),
            Some(ResultsCommand::ImportPerfmon(args)) => args.run(format),
            Some(ResultsCommand::Import(import)) => import.run(format),
            Some(ResultsCommand::Dashboard(dashboard)) => dashboard.run(),
        };
        result.map_or_else(failed, |()| ExitCode::SUCCESS)
    }
}

fn list(location: &Location, format: Format) -> Result<(), bt_results::Error> {
    let runs = bt_results::list(&location.root())?;
    match format {
        Format::Json => println!("{}", json!(runs)),
        Format::Text if runs.is_empty() => {
            eprintln!("No saved runs in {}", location.root().display())
        }
        Format::Text => {
            let mut table = Table::new([
                "ID", "Name", "Test", "Status", "Started", "Duration", "Users", "Requests",
                "Errors",
            ]);
            for run in &runs {
                let totals = run.totals().unwrap_or_default();
                table.row([
                    run.id().to_owned(),
                    run.name().to_owned(),
                    run.test().unwrap_or("").to_owned(),
                    run.status().to_string(),
                    started(run),
                    run.seconds().map(duration).unwrap_or_default(),
                    run.max_users().map(|n| n.to_string()).unwrap_or_default(),
                    totals.requests.count.to_string(),
                    totals.requests.errors.to_string(),
                ]);
            }
            print!("{table}");
        }
    }
    Ok(())
}

impl Show {
    fn run(self, format: Format) -> Result<(), bt_results::Error> {
        let root = self.location.root();
        let run = bt_results::record(&root, &self.run_id)?;
        let window = (self.from.is_some() || self.to.is_some())
            .then(|| [self.from.unwrap_or(0.), self.to.unwrap_or(f64::MAX / 4.)]);
        // What the table shows needs no readings.
        let mut servers = bt_results::monitoring::servers(&root, &self.run_id, window)
            .unwrap_or_else(|e| {
                eprintln!("warning: no server metrics: {e}");
                vec![]
            });
        servers.iter_mut().for_each(|s| s.points.clear());
        if let Some(range) = window {
            let rows = bt_results::window_statistics(&root, &self.run_id, range)?;
            match format {
                Format::Json => println!(
                    "{}",
                    json!({"run": run, "from": range[0], "to": self.to, "rows": rows, "servers": servers})
                ),
                Format::Text => {
                    describe(&run);
                    let to = self.to.map_or("the end".to_owned(), |to| format!("{to} s"));
                    println!("\nFrom {} s to {to}:", range[0]);
                    let mut table = statistics_table(true);
                    for row in &rows.0 {
                        table.row(window_row(row));
                    }
                    print!("{table}");
                    print_servers(&servers);
                }
            }
            return Ok(());
        }
        let statistics = bt_results::statistics(&root, &self.run_id)?;
        match format {
            Format::Json => println!(
                "{}",
                json!({"run": run, "requests": statistics.requests, "transactions": statistics.transactions, "servers": servers})
            ),
            Format::Text => {
                describe(&run);
                for (title, rows) in [
                    ("Transactions", &statistics.transactions),
                    ("Requests", &statistics.requests),
                ] {
                    if rows.is_empty() {
                        continue;
                    }
                    println!("\n{title}:");
                    let mut table = statistics_table(false);
                    for row in rows {
                        table.row(statistics_row(row));
                    }
                    print!("{table}");
                }
                print_servers(&servers);
            }
        }
        Ok(())
    }
}

impl Export {
    fn run(self, format: Format) -> Result<(), bt_results::Error> {
        bt_results::export(&self.location.root(), &self.run_id, &self.file)?;
        match format {
            Format::Json => println!("{}", json!({"id": self.run_id, "file": self.file})),
            Format::Text => eprintln!("Exported {} to {}", self.run_id, self.file.display()),
        }
        Ok(())
    }
}

impl Report {
    fn run(self, format: Format) -> Result<(), bt_results::Error> {
        let mut outputs = super::report::Outputs::reports(self.output);
        let file = std::path::Path::new(&self.source);
        // Use the ordinary archive validation path. Keep the temporary catalog
        // alive through rendering without adding a run to the user's project.
        let temp;
        let archive = file
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("btresult"));
        outputs.prepare(archive.then_some(file))?;
        let (root, id) = if archive {
            if self.location.results_dir.is_some()
                || self.location.project != std::path::Path::new(".")
            {
                return Err("a .btresult file does not need a project or --results-dir".into());
            }
            temp = tempfile::tempdir().map_err(|e| e.to_string())?;
            let saved = bt_results::import(temp.path(), file)?;
            (temp.path().to_owned(), saved.id().to_owned())
        } else {
            (self.location.root(), self.source)
        };
        if let Some(other) = self.compare {
            let path = std::path::Path::new(&other);
            let second;
            let b = if path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("btresult"))
            {
                outputs.prepare(Some(path))?;
                second = tempfile::tempdir().map_err(|e| e.to_string())?;
                let run = bt_results::import(second.path(), path)?;
                bt_report::load(second.path(), run.id())?
            } else {
                bt_report::load(&self.location.root(), &other)?
            };
            outputs.compare(&root, &id, &b)?;
        } else {
            outputs.write(&root, &id)?;
        }
        match format {
            Format::Json => println!(
                "{}",
                json!({"id":id,"files":outputs.paths().collect::<Vec<_>>()})
            ),
            Format::Text => {
                for file in outputs.paths() {
                    eprintln!("Wrote {}", file.display())
                }
            }
        }
        Ok(())
    }
}

impl Import {
    fn run(self, format: Format) -> Result<(), bt_results::Error> {
        let root = self.location.root();
        for run in bt_results::import_all(&root, &self.file)? {
            match format {
                Format::Json => println!("{}", json!(run)),
                Format::Text => eprintln!(
                    "Imported {} ({}) into {}",
                    run.id(),
                    run.name(),
                    root.display()
                ),
            }
        }
        Ok(())
    }
}

impl Dashboard {
    /// The dashboard is data for charts: JSON whatever `--format` says.
    fn run(self) -> Result<(), bt_results::Error> {
        let dashboard = bt_results::dashboard(&self.location.root(), &self.run_id)?;
        println!("{}", dashboard.expanded()?);
        Ok(())
    }
}

fn describe(run: &RunRecord) {
    println!("{} ({})", run.name(), run.id());
    let mut facts = vec![("Status", run.status().to_string())];
    if let Some(test) = run.test() {
        facts.push(("Test", test.to_owned()));
    }
    facts.push(("Started", started(run)));
    if let Some(seconds) = run.seconds() {
        facts.push(("Duration", duration(seconds)));
    }
    if let Some(users) = run.max_users() {
        facts.push(("Users", users.to_string()));
    }
    if !run.description().is_empty() {
        facts.push(("Description", run.description().to_owned()));
    }
    if let Some(error) = run.error() {
        facts.push(("Error", error.to_owned()));
    }
    for (name, value) in facts {
        println!("  {name}: {value}");
    }
}

fn statistics_table(kind: bool) -> Table {
    let mut columns = vec!["Name"];
    if kind {
        columns.push("Kind");
    }
    columns.extend([
        "Count", "Errors", "Avg ms", "P50 ms", "P95 ms", "P99 ms", "Max ms",
    ]);
    Table::new(columns)
}

fn statistics_row(row: &SeriesStatistics) -> Vec<String> {
    let name = match &row.parent {
        Some(parent) => format!("{parent} / {}", row.name),
        None => row.name.clone(),
    };
    [name, row.count.to_string(), row.errors.to_string()]
        .into_iter()
        .chain(
            [row.avg, row.p50, row.p95, row.p99, row.max]
                .into_iter()
                .map(milliseconds),
        )
        .collect()
}

fn print_servers(servers: &[bt_results::monitoring::ServerSeries]) {
    if servers.is_empty() {
        return;
    }
    println!("\nServers:");
    let mut table = Table::new([
        "Machine", "Metric", "Device", "Unit", "Avg", "P50", "P90", "P95", "P99", "Max",
    ]);
    for s in servers {
        let text = |n: f64| format!("{n:.2}");
        let of = &s.statistics;
        table.row([
            s.machine.clone(),
            s.metric.to_owned(),
            s.device.clone().unwrap_or_default(),
            s.unit.to_owned(),
            text(of.avg),
            text(of.p50),
            text(of.p90),
            text(of.p95),
            text(of.p99),
            text(of.max),
        ]);
    }
    print!("{table}");
}

fn window_row(row: &Value) -> Vec<String> {
    let text = |key: &str| row[key].as_str().unwrap_or_default().to_owned();
    let name = match row["parent"].as_str() {
        Some(parent) => format!("{parent} / {}", text("name")),
        None => text("name"),
    };
    [
        name,
        text("kind"),
        row["count"].to_string(),
        row["errors"].to_string(),
    ]
    .into_iter()
    .chain(
        ["avgMs", "p50Ms", "p95Ms", "p99Ms", "maxMs"]
            .into_iter()
            .map(|key| milliseconds(row[key].as_f64())),
    )
    .collect()
}

fn milliseconds(value: Option<f64>) -> String {
    value.map(|ms| format!("{ms:.2}")).unwrap_or_default()
}

fn started(run: &RunRecord) -> String {
    run.started_ms()
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

fn duration(seconds: f64) -> String {
    let whole = seconds.round() as u64;
    match whole {
        0..60 => format!("{seconds:.1}s"),
        60..3600 => format!("{}m{:02}s", whole / 60, whole % 60),
        _ => format!("{}h{:02}m", whole / 3600, whole / 60 % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_read_at_a_glance() {
        assert_eq!(duration(4.25), "4.2s");
        assert_eq!(duration(75.0), "1m15s");
        assert_eq!(duration(7260.0), "2h01m");
    }

    #[test]
    fn tables_align_their_columns() {
        let mut table = Table::new(["ID", "Name"]);
        table.row(["bt-1".to_owned(), "Baseline".to_owned()]);
        assert_eq!(table.to_string(), "ID    Name\nbt-1  Baseline\n");
    }
}

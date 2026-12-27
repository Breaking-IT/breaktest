//! `bt`: the command line of the engine.
mod commands;
mod parameters;
mod project;

use clap::{Parser, Subcommand};
use commands::{
    Format, agent, browser, check, cloud, control, execute, import, list, pack, record, results,
    starter,
};
use std::process::ExitCode;

// glibc's malloc showed as about 12% of a load run's CPU on Linux.
#[cfg(target_os = "linux")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[derive(Parser)]
#[command(
    name = "bt",
    version = bt_plan::VERSION,
    about = "Performance testing: check, validate and run TypeScript projects (breaktest.config.ts)",
    after_help = "BreakTest is free and open source under the Apache License 2.0.\n\
                  https://breaktest.io  ·  Run `bt license` for the full text.\n\n\
                  Need help with performance testing? Breaking IT can write scripts,\n\
                  run load tests at scale and help you find bottlenecks.\n\
                  https://www.breakingit.nl/contact  ·  info@breakingit.nl"
)]
struct Cli {
    /// Output for people (text) or programs (JSON; JSON lines for validate and run).
    #[arg(long, global = true, value_enum, default_value_t = Format::Text)]
    format: Format,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serve monitoring polls over authenticated TLS without accepting load tests.
    MonitoringAgent(commands::generator::Args),
    #[command(hide = true)]
    MonitoringSetup(commands::monitoring::Setup),
    /// Wait for a controller to send a distributed load test.
    LoadGenerator(commands::generator::Args),
    /// Inspect local network interfaces and selectable source addresses.
    #[command(subcommand)]
    Network(commands::network::Network),
    /// Preview or temporarily add static IPv4 aliases on this generator.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    NetworkHelper(commands::network_helper::Args),
    /// Studio's long-lived distributed run coordinator.
    #[command(hide = true)]
    Controller,
    /// Print the Apache License 2.0 shipped with BreakTest.
    License,
    /// Create a project in a folder (the current one by default), as Studio's New Project does.
    ///
    /// Writes breaktest.config.ts, the example flow flows/main.ts and the editor declarations
    /// (as `bt init-types`). A folder that is not there is made; one that already holds files
    /// is used only after you confirm (or with `--yes`); one that holds a project is left alone.
    /// The project is named after the folder unless `--name` says otherwise.
    Init(starter::Init),
    /// Check a project without running it: syntax, imports, references, files, values.
    Check(check::Check),
    /// Answer Studio's project checks over standard input and output.
    #[command(hide = true)]
    CheckServer(check::CheckServer),
    /// List flow names, IDs and tests without running flows.
    List(list::List),
    /// Run every flow once, or select a flow with --flow or a test with --test.
    Validate(execute::Validate),
    /// Run the test named by `--test` and print the results.
    Run(execute::Run),
    /// List, inspect, download or publish BreakTest Cloud scenarios.
    Cloud(cloud::Cloud),
    /// Discover and control running local load tests.
    Control(control::Control),
    /// The browser of browser flows: `install` it, check its `status`, or `serve` it to
    /// other machines.
    Browser(browser::Browser),
    /// The saved runs of a project: list them (the default), show, report, export, import, or read a
    /// run's dashboard.
    Results(results::Results),
    /// Create a TypeScript project from a HAR recording (browser network tab or a HAR recorder):
    /// breaktest.config.ts and the flow flows/<id>.ts.
    ImportHar(import::ImportHar),
    /// Create a TypeScript project from curl commands, as browsers copy them ("Copy as cURL"):
    /// breaktest.config.ts and the flow flows/<id>.ts.
    ImportCurl(import::ImportCurl),
    /// Create a TypeScript project from a JMeter test plan (.jmx).
    ImportJmx(import::ImportJmx),
    /// Create a TypeScript project from a NeoLoad project (its .nlp, its folder or a ZIP): each
    /// User Path becomes a flow.
    #[command(name = "import-neoload")]
    ImportNeoLoad(import::ImportNeoLoad),
    /// Convert a Gatling project directory without executing it.
    ImportGatling(import::ImportGatling),
    /// Convert the supported k6 subset to TypeScript; unsupported semantics are diagnosed.
    ImportK6(import::ImportK6),
    /// Create a TypeScript project of browser flows from Playwright tests: a spec, a folder of
    /// them or its playwright.config.ts. Each test becomes a flow; what is not converted is a
    /// TODO(bt import) in the project and in the report.
    ImportPlaywright(import::ImportPlaywright),
    /// Create a TypeScript project from an OpenAPI or Swagger JSON document (a file or its
    /// URL), or add to one:
    /// each operation becomes a request function with sample values, in a module per tag.
    #[command(name = "import-openapi")]
    ImportOpenapi(import::ImportOpenapi),
    /// Record a TypeScript project through a local proxy. Set the browser's HTTP and HTTPS proxy to
    /// 127.0.0.1:<port> and trust the certificate authority it prints. Type a transaction name
    /// and Enter to start a transaction; `stop`, Ctrl+D or Ctrl+C ends the recording, which is
    /// then imported like a HAR file.
    Record(record::Record),
    /// Pack a TypeScript project and every file it reads into one archive (.btz) that run,
    /// check and validate open directly.
    Pack(pack::Pack),
    /// Unpack a packed project (.btz) into a project folder to edit: its sources and data
    /// files, without the source maps and metadata `bt pack` added.
    Unpack(pack::Unpack),
    /// Print the JSON Schema of the plan data a project's configuration resolves to.
    Schema(agent::Schema),
    /// Print the agent guide: the project layout, the `breaktest` API how-to, the repair
    /// recipe and the API declarations.
    Guide(agent::Guide),
    /// Write editor declarations and a TypeScript configuration for a project.
    InitTypes(agent::InitTypes),
    /// Create agent guides and MCP configuration without overwriting existing files.
    InitAgent(agent::InitAgent),
    /// Serve bounded project tools over MCP stdio (stdout is protocol only).
    Mcp(agent::Mcp),
}

fn main() -> ExitCode {
    if let Some(code) = commands::monitoring::askpass::helper() {
        return code;
    }
    bt_engine::startup::launched();
    let Cli { format, command } = Cli::parse();
    match command {
        Command::MonitoringSetup(setup) => setup.run(),
        Command::MonitoringAgent(args) => commands::generator::monitor_only(args),
        Command::Network(network) => network.run(format),
        Command::LoadGenerator(args) => commands::generator::run(Some(args)),
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        Command::NetworkHelper(args) => commands::network_helper::run(args),
        Command::Controller => commands::generator::run(None),
        Command::License => {
            let text = include_str!("../../../LICENSE");
            match format {
                Format::Text => print!("{text}"),
                Format::Json => println!(
                    "{}",
                    serde_json::json!({"license": "Apache-2.0", "text": text})
                ),
            }
            ExitCode::SUCCESS
        }
        Command::Init(command) => command.run(format),
        Command::Check(command) => command.run(format),
        Command::CheckServer(command) => command.run(),
        Command::List(command) => command.run(format),
        Command::Validate(command) => command.run(format),
        Command::Cloud(command) => command.run(),
        Command::Control(command) => command.run(format),
        Command::Run(command) => command.run(format),
        Command::Browser(command) => command.run(format),
        Command::Results(command) => command.run(format),
        Command::ImportHar(command) => command.run(format),
        Command::ImportCurl(command) => command.run(format),
        Command::ImportJmx(command) => command.run(format),
        Command::ImportNeoLoad(command) => command.run(format),
        Command::ImportGatling(command) => command.run(format),
        Command::ImportK6(command) => command.run(format),
        Command::ImportPlaywright(command) => command.run(format),
        Command::ImportOpenapi(command) => command.run(format),
        Command::Record(command) => command.run(format),
        Command::Pack(command) => command.run(format),
        Command::Unpack(command) => command.run(format),
        Command::Schema(command) => command.run(),
        Command::Guide(command) => command.run(format),
        Command::InitTypes(command) => command.run(format),
        Command::InitAgent(command) => command.run(format),
        Command::Mcp(command) => command.run(),
    }
}

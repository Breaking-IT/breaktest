//! `bt browser`: install the browser of browser flows, check it, or serve it to other machines.
mod install;

use super::{Format, failed};
use install::{CHROMIUM, Folder, HEADLESS_SHELL, Layout, Source, State};
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(clap::Args)]
pub struct Browser {
    #[command(subcommand)]
    command: Command,
}

#[derive(clap::Subcommand)]
enum Command {
    /// Download Chromium for browser flows into ~/.bt/browser (BT_BROWSER_DIR), or with
    /// --system into the machine-wide folder: Chromium's headless shell and full Chromium
    /// through Playwright's own installer, and the pinned playwright-core from the npm registry
    /// (checksum verified) unless bt has it bundled. Needs Node. Skips what is already there;
    /// running it again repairs a partial install.
    Install(Install),
    /// Show what is installed and where, the Node found, and start a browser once to check
    /// that a run would work. Fails when a headless run would not.
    Status(Status),
    /// Run browser servers until Ctrl+C or the end of standard input, and print their
    /// endpoints for `bt run --browser-endpoint` on another machine or in a container.
    Serve(Serve),
}

#[derive(clap::Args)]
struct Install {
    /// Only the headless shell: no full Chromium, so no `--headed` runs.
    #[arg(long)]
    headless_only: bool,
    /// For all users of this machine: into /Library/Application Support/BreakTest/browser
    /// (macOS), %ProgramData%\BreakTest\browser (Windows) or /opt/breaktest/browser (Linux).
    /// Needs the rights to write there: sudo, or a terminal run as administrator.
    #[arg(long)]
    system: bool,
}

#[derive(clap::Args)]
struct Status {
    /// Do not start a browser to check it: report only what is installed.
    #[arg(long)]
    no_probe: bool,
}

#[derive(clap::Args)]
struct Serve {
    /// The address to listen on. Anything but loopback lets other machines drive the browser.
    #[arg(long, default_value = "127.0.0.1")]
    host: String,
    /// The port of the first server, the next one up for each further one. Default: any.
    #[arg(long, default_value_t = 0)]
    port: u16,
    /// Browser servers to run; give their endpoints as a comma list.
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=256))]
    count: u32,
    #[command(flatten)]
    browser: LaunchOptions,
}

/// Options shared by run, validate and browser serve when starting Chromium.
#[derive(clap::Args)]
pub(super) struct LaunchOptions {
    /// Show the browser's window (full Chromium) instead of running the headless shell.
    /// Needs `bt browser install` without --headless-only.
    #[arg(long)]
    pub headed: bool,
    /// Reduce JavaScript memory use in headless Chromium. On for managed runs, off for
    /// validate and browser serve. Use --browser-low-memory=false for Chromium's usual GC.
    /// Can change CPU use and page timings.
    #[arg(
        long = "browser-low-memory",
        env = "BT_BROWSER_LOW_MEMORY",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "true",
        value_parser = clap::builder::BoolishValueParser::new()
    )]
    pub low_memory: Option<bool>,
}

impl LaunchOptions {
    pub fn launch(
        &self,
        users_per_browser: u32,
        default_low_memory: bool,
    ) -> Result<bt_engine::BrowserLaunch, String> {
        let mut launch = install::launch(self.headed, users_per_browser)?;
        if self.headed && self.low_memory == Some(true) {
            eprintln!("warning: --browser-low-memory has no effect with --headed");
        }
        launch.low_memory = !self.headed && self.low_memory.unwrap_or(default_low_memory);
        Ok(launch)
    }
}

impl Browser {
    pub fn run(self, format: Format) -> ExitCode {
        match self.command {
            Command::Install(command) => command.run(format),
            Command::Status(command) => status(format, !command.no_probe),
            Command::Serve(command) => command.run(format),
        }
    }
}

/// How status and install name a browser.
fn title(name: &str) -> &'static str {
    if name == HEADLESS_SHELL {
        "Headless shell"
    } else {
        "Chromium"
    }
}

impl Install {
    fn run(self, format: Format) -> ExitCode {
        let (folder, layout) = if self.system {
            (Folder::System, Layout::system())
        } else {
            install::folders()
                .into_iter()
                .next()
                .expect("a browser folder")
        };
        let root = layout.root.clone();
        match install(folder, layout, self.headless_only, format) {
            Ok(record) => {
                if format == Format::Json {
                    println!("{record}");
                } else {
                    println!(
                        "Installed Playwright {} for browser flows in {}",
                        bt_engine::PLAYWRIGHT,
                        root.display()
                    );
                    for browser in State::only(folder, Layout { root }).browsers {
                        if browser.installed {
                            println!("  {}", browser.dir.display());
                        }
                    }
                }
                ExitCode::SUCCESS
            }
            Err(message) => failed(format!("error: {message}")),
        }
    }
}

/// Makes sure the machine-wide folder can be written, before anything is downloaded, and
/// that what is written there can be read and run by every user.
fn prepare_system(root: &Path) -> Result<(), String> {
    #[cfg(unix)]
    // SAFETY: umask only sets this process's file mode mask; the installer inherits it.
    unsafe {
        libc::umask(0o022);
    }
    let refused = |e: std::io::Error| {
        let how = if cfg!(windows) {
            "run `bt browser install --system` in a terminal run as administrator"
        } else {
            "run `sudo bt browser install --system`"
        };
        format!(
            "cannot write to {}, the machine-wide browser folder ({e}): {how}, or `bt browser install` without --system to install for yourself only",
            root.display()
        )
    };
    std::fs::create_dir_all(root).map_err(refused)?;
    let probe = root.join(format!(".bt-write-check-{}", std::process::id()));
    std::fs::write(&probe, b"").map_err(refused)?;
    let _ = std::fs::remove_file(&probe);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o755));
    }
    Ok(())
}

/// Downloads and unpacks the package unless bt has it bundled or it is there, runs
/// Playwright's installer for the browsers not yet in the folder, and writes
/// `installed.json`, which it returns.
/// The `NN% of SIZE` of a line of Playwright's download bar (`|■■■   |  30% of 172.8 MiB`).
fn download_progress(line: &str) -> Option<&str> {
    let (bar, after) = line.trim_start().strip_prefix('|')?.split_once('|')?;
    let progress = after.trim();
    (bar.chars().all(|c| c == '■' || c == ' ') && progress.contains('%')).then_some(progress)
}

fn install(
    folder: Folder,
    layout: Layout,
    headless_only: bool,
    format: Format,
) -> Result<serde_json::Value, String> {
    if folder == Folder::System {
        prepare_system(&layout.root)?;
    }
    let node = install::node()?;
    let root = layout.root.clone();
    let read = || State::only(folder, Layout { root: root.clone() });
    let state = read();
    eprintln!(
        "Installing browser support into {}{}:",
        root.display(),
        if folder == Folder::System {
            " (for all users)"
        } else {
            ""
        }
    );
    match state.package_source {
        Some(Source::Bundled) => eprintln!(
            "  playwright-core {}: bundled with bt ({}), nothing to download",
            bt_engine::PLAYWRIGHT,
            state.package_dir.display()
        ),
        Some(_) => eprintln!("  playwright-core {}: already there", bt_engine::PLAYWRIGHT),
        None => {
            eprintln!(
                "  playwright-core {}: downloading from {}…",
                bt_engine::PLAYWRIGHT,
                bt_engine::PLAYWRIGHT_TARBALL
            );
            let package = layout.package();
            let bytes = download(bt_engine::PLAYWRIGHT_TARBALL)?;
            install::verify(&bytes, bt_engine::PLAYWRIGHT_INTEGRITY)?;
            let version_dir = layout.version_dir();
            let made = |e: std::io::Error| format!("cannot write {}: {e}", version_dir.display());
            std::fs::create_dir_all(&version_dir).map_err(made)?;
            // Unpacked beside it and moved in place, so a broken unpack leaves no package.
            let partial = version_dir.join(format!("package.partial-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&partial);
            install::unpack(&bytes, &partial).inspect_err(|_| {
                let _ = std::fs::remove_dir_all(&partial);
            })?;
            if package.exists() {
                std::fs::remove_dir_all(&package).map_err(made)?;
            }
            std::fs::rename(&partial, &package).map_err(made)?;
        }
    }
    let state = read();
    if !state.package_ok() {
        return Err(state.missing(false).unwrap_or_default());
    }
    node.check(state.node_required.as_deref())?;
    let mut wanted = vec![HEADLESS_SHELL];
    if !headless_only {
        wanted.push(CHROMIUM);
    }
    if install::chromium_executable().is_some() {
        wanted.clear();
    }
    let mut browsers = Vec::new();
    for name in wanted {
        let browser = state.browser(name);
        let version = browser
            .and_then(|b| b.version.clone())
            .map_or(String::new(), |v| format!(" {v}"));
        if browser.is_some_and(|b| b.installed) {
            eprintln!("  {}{version}: already there", title(name));
        } else {
            eprintln!(
                "  {}{version}: downloading, about {} MB on disk…",
                title(name),
                install::browser_mb(name)
            );
            browsers.push(name);
        }
    }
    if !browsers.is_empty() {
        let installer = Installer {
            node: &node,
            cli: state.package_dir.join("cli.js"),
            browsers: layout.browsers(),
            json: format == Format::Json,
        };
        let mut run = installer.run(&browsers, false)?;
        // Behind a proxy that inspects TLS (such as Zscaler) the downloads fail on the proxy's
        // certificate, which the machine trusts and Node does not: once more with the machine's.
        let system_ca = node.has_system_ca();
        if !run.status.success() && run.certificate && system_ca && !system_ca_in_node_options() {
            eprintln!(
                "  The download failed on a certificate Node does not trust, as behind a proxy that inspects TLS: trying again with this machine's certificates (Node --use-system-ca)…"
            );
            run = installer.run(&browsers, true)?;
        }
        if !run.status.success() {
            let again = if folder == Folder::System {
                "bt browser install --system"
            } else {
                "bt browser install"
            };
            return Err(if !run.certificate {
                format!(
                    "Playwright's installer failed ({}); its output above says why. Run `{again}` again to resume",
                    run.status
                )
            } else if system_ca {
                format!(
                    "Playwright's installer could not download Chromium: neither Node nor this machine trusts a certificate on the way. Behind a proxy that inspects TLS, set NODE_EXTRA_CA_CERTS to the proxy's CA certificate (a PEM file) and run `{again}` again"
                )
            } else {
                format!(
                    "Playwright's installer could not download Chromium: Node {} ({}) does not trust a certificate on the way, as behind a proxy that inspects TLS. Node 22.15 or later can use this machine's certificates: set BT_NODE to one, or set NODE_EXTRA_CA_CERTS to the proxy's CA certificate (a PEM file), and run `{again}` again",
                    node.version,
                    node.path.display()
                )
            });
        }
    }
    let state = read();
    if let Some(missing) = state.missing(!headless_only) {
        return Err(format!("the installer finished, but {missing}"));
    }
    let record = serde_json::json!({
        "playwright": bt_engine::PLAYWRIGHT,
        "package": state.package_dir,
        "packageSource": state.package_source.map(Source::name),
        "browsersPath": layout.browsers(),
        "chromiumExecutable": install::chromium_executable(),
        "node": {"path": node.path, "version": node.version, "source": node.source.name()},
        "browsers": state.browsers.iter().filter(|b| b.installed).map(|b| serde_json::json!({
            "name": b.name,
            "revision": b.revision,
            "browserVersion": b.version,
            "path": b.dir,
        })).collect::<Vec<_>>(),
        "installedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
    });
    let text = serde_json::to_string_pretty(&record).unwrap_or_default();
    let made = |e: std::io::Error| format!("cannot write {}: {e}", layout.record().display());
    std::fs::create_dir_all(layout.version_dir()).map_err(made)?;
    std::fs::write(layout.record(), text + "\n").map_err(made)?;
    Ok(record)
}

/// Playwright's installer (`node cli.js install`) for some browsers.
struct Installer<'a> {
    node: &'a install::Node,
    cli: std::path::PathBuf,
    browsers: std::path::PathBuf,
    /// JSON output: its progress goes to standard error, so standard output stays JSON.
    json: bool,
}

/// How a run of Playwright's installer ended.
struct Installed {
    status: std::process::ExitStatus,
    /// A download failed on a TLS certificate Node does not trust.
    certificate: bool,
}

impl Installer<'_> {
    /// Runs it, its progress shown; with `system_ca`, Node also trusts the machine's
    /// certificates. Its standard error is passed on line by line and read for certificate
    /// errors: a failed download prints the reason there, and only `Download failure` on
    /// standard output.
    fn run(&self, browsers: &[&str], system_ca: bool) -> Result<Installed, String> {
        let mut installer = std::process::Command::new(&self.node.path);
        if system_ca {
            installer.arg("--use-system-ca");
        }
        installer
            .env_remove("BT_CLOUD_TOKEN")
            .arg(&self.cli)
            .arg("install")
            .args(browsers)
            .env("PLAYWRIGHT_BROWSERS_PATH", &self.browsers)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped());
        let json = self.json;
        let terminal = if json {
            std::io::IsTerminal::is_terminal(&std::io::stderr())
        } else {
            std::io::IsTerminal::is_terminal(&std::io::stdout())
        };
        let cannot_run = |e: std::io::Error| {
            format!(
                "cannot run Playwright's installer with {}: {e}",
                self.node.path.display()
            )
        };
        if terminal {
            if json {
                installer.stdout(std::io::stderr());
            }
        } else {
            installer.stdout(std::process::Stdio::piped());
        }
        let mut child = installer.spawn().map_err(cannot_run)?;
        let errors = child.stderr.take().map(|err| {
            std::thread::spawn(move || {
                use std::io::BufRead;
                let mut certificate = false;
                for line in std::io::BufReader::new(err).split(b'\n') {
                    let Ok(line) = line else { break };
                    let line = String::from_utf8_lossy(&line);
                    let line = line.trim_end_matches('\r');
                    certificate |= certificate_error(line);
                    eprintln!("{line}");
                }
                certificate
            })
        });
        // Off a terminal (an installer's details pane, a log) Playwright prints a whole `■`
        // bar every 10%, which a Windows setup shows as `â– â– …`: pass its lines on with
        // each bar cut to its `NN% of SIZE`.
        if let Some(out) = child.stdout.take() {
            use std::io::BufRead;
            for line in std::io::BufReader::new(out).split(b'\n') {
                let Ok(line) = line else { break };
                let line = String::from_utf8_lossy(&line);
                let line = line.trim_end_matches('\r');
                let shown = match download_progress(line) {
                    Some(progress) => format!("    {progress}"),
                    None => line.to_owned(),
                };
                if json {
                    eprintln!("{shown}");
                } else {
                    println!("{shown}");
                }
            }
        }
        let status = child.wait().map_err(cannot_run)?;
        let certificate = errors.is_some_and(|errors| errors.join().unwrap_or(false));
        Ok(Installed {
            status,
            certificate,
        })
    }
}

/// Whether a line of output is Node refusing a TLS certificate as it does behind a proxy that
/// inspects TLS: one whose issuer it does not know, or a self-signed one. By message, as a
/// failed download prints it, or by OpenSSL's code.
fn certificate_error(line: &str) -> bool {
    let line = line.to_ascii_lowercase();
    [
        "unable to get local issuer certificate",
        "unable to get issuer certificate",
        "unable to verify the first certificate",
        "self-signed certificate",
        "self signed certificate",
        "unable_to_get_issuer_cert",
        "unable_to_verify_leaf_signature",
        "self_signed_cert",
    ]
    .iter()
    .any(|known| line.contains(known))
}

/// Whether `NODE_OPTIONS` has Node use the machine's certificates already.
fn system_ca_in_node_options() -> bool {
    std::env::var("NODE_OPTIONS")
        .is_ok_and(|options| options.split_whitespace().any(|o| o == "--use-system-ca"))
}

fn download(url: &str) -> Result<Vec<u8>, String> {
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(300)))
            .build(),
    );
    let mut response = agent
        .get(url)
        .call()
        .map_err(|e| format!("cannot download {url}: {e}"))?;
    response
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_vec()
        .map_err(|e| format!("cannot download {url}: {e}"))
}

/// The browser servers `BT_BROWSER_ENDPOINT` names, as `bt run`/`bt validate` read it (their
/// `--browser-endpoint`): how many, or why the value is not usable; none when it is unset.
/// With one, runs use those servers and need nothing installed here.
fn external_endpoints() -> Option<Result<usize, String>> {
    let raw = std::env::var("BT_BROWSER_ENDPOINT").ok()?;
    if raw.trim().is_empty() {
        return None;
    }
    Some(
        bt_engine::BrowserConfig::new(&[raw], false)
            .map(|config| config.endpoints.len())
            .and_then(|count| {
                if count == 0 {
                    Err("BT_BROWSER_ENDPOINT names no endpoint".to_owned())
                } else {
                    Ok(count)
                }
            }),
    )
}

/// `bt browser status`; with `probe`, a headless browser is started once to check it. With
/// `BT_BROWSER_ENDPOINT` set, runs use the servers it names and nothing else, so its value
/// decides: usable endpoints are ready whatever is installed, and a value the engine refuses is
/// not ready whatever is installed. `endpoint` says which; nothing is probed then.
fn status(format: Format, probe_it: bool) -> ExitCode {
    let external = external_endpoints();
    let external_ok = matches!(external, Some(Ok(_)));
    let probe_it = probe_it && external.is_none();
    let layout = Layout::new();
    let state = State::find();
    let node =
        install::node().and_then(|node| node.check(state.node_required.as_deref()).map(|()| node));
    let missing = state.missing(false);
    // The probe: one headless server started, connected to and stopped.
    let probe = match (&missing, &node) {
        (None, Ok(_)) if probe_it => Some(probe()),
        _ => None,
    };
    let ready = match &external {
        Some(endpoints) => endpoints.is_ok(),
        None => missing.is_none() && node.is_ok() && (!probe_it || matches!(probe, Some(Ok(_)))),
    };
    let browser = |name: &str| state.browser(name);
    let system = state
        .folders
        .iter()
        .find(|(folder, _)| *folder == Folder::System)
        .map(|(_, layout)| layout.root.clone());
    let runtime = install::Runtime::current();
    if format == Format::Json {
        let browsers: serde_json::Map<_, _> = [HEADLESS_SHELL, CHROMIUM]
            .into_iter()
            .map(|name| {
                let value = browser(name).map_or(serde_json::Value::Null, |b| {
                    serde_json::json!({
                        "revision": b.revision,
                        "browserVersion": b.version,
                        "path": b.dir,
                        "installed": b.installed,
                        "folder": b.folder.map(Folder::name),
                        "sizeMb": install::browser_mb(name),
                    })
                });
                (name.to_owned(), value)
            })
            .collect();
        let record = std::fs::read(layout.record())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
        println!(
            "{}",
            serde_json::json!({
                "playwright": bt_engine::PLAYWRIGHT,
                "root": layout.root,
                "systemRoot": system,
                "folders": state.folders.iter().map(|(folder, layout)| serde_json::json!({"name": folder.name(), "path": layout.root})).collect::<Vec<_>>(),
                "runtime": runtime.as_ref().map(|r| serde_json::json!({"path": r.root, "present": r.root.is_dir()})),
                "package": {
                    "path": state.package_dir,
                    "version": state.package,
                    "installed": state.package_ok(),
                    "source": state.package_source.map(Source::name),
                    "ignored": state.ignored,
                },
                "browsers": browsers,
                "chromiumExecutable": install::chromium_executable(),
                "node": match &node {
                    Ok(node) => serde_json::json!({"path": node.path, "version": node.version, "required": state.node_required, "source": node.source.name()}),
                    Err(error) => serde_json::json!({"error": error, "required": state.node_required}),
                },
                "installed": record,
                "missing": missing,
                "missingHeaded": state.missing(true),
                "probe": probe.as_ref().map(|p| match p {
                    Ok(seconds) => serde_json::json!({"ok": true, "seconds": seconds}),
                    Err(error) => serde_json::json!({"ok": false, "error": error}),
                }),
                "endpoint": external.as_ref().map(|e| match e {
                    Ok(count) => serde_json::json!({"source": "BT_BROWSER_ENDPOINT", "count": count}),
                    Err(error) => serde_json::json!({"source": "BT_BROWSER_ENDPOINT", "error": error}),
                }),
                "ready": ready,
            })
        );
    } else {
        println!("Playwright {} (bt's client)", bt_engine::PLAYWRIGHT);
        match &external {
            Some(Ok(count)) => println!(
                "Browser servers   {count} from BT_BROWSER_ENDPOINT: runs use {}, nothing below is needed",
                if *count == 1 { "it" } else { "them" }
            ),
            Some(Err(error)) => println!(
                "Browser servers   not usable: {error}; runs fail until BT_BROWSER_ENDPOINT is fixed or unset"
            ),
            None => {}
        }
        println!("Install folder    {}", layout.root.display());
        if let Some(system) = &system {
            println!(
                "Machine-wide      {}{}",
                system.display(),
                if system.is_dir() { "" } else { " (none)" }
            );
        }
        println!(
            "playwright-core   {}",
            match (&state.package, state.package_source) {
                (Some(v), Some(source)) =>
                    format!("{v}  {} ({})", state.package_dir.display(), source.label()),
                (Some(v), None) => format!(
                    "{v}, not {} (run `bt browser install`)",
                    bt_engine::PLAYWRIGHT
                ),
                (None, _) => "missing (run `bt browser install`)".into(),
            }
        );
        if let Some(ignored) = &state.ignored {
            println!("                  note: {ignored}");
        }
        if let Some(path) = install::chromium_executable() {
            println!(
                "Chromium          {} (BT_CHROMIUM_EXECUTABLE)",
                path.display()
            );
        } else {
            for (name, needed) in [(HEADLESS_SHELL, "headless runs"), (CHROMIUM, "--headed")] {
                let line = match browser(name) {
                    Some(b) if b.installed => {
                        format!(
                            "{} (revision {})  {}{}",
                            b.version.as_deref().unwrap_or("installed"),
                            b.revision,
                            b.dir.display(),
                            b.folder
                                .map_or(String::new(), |f| format!(" ({})", f.label()))
                        )
                    }
                    Some(b) => format!(
                        "missing, needed for {needed}: revision {}, about {} MB (run `bt browser install`)",
                        b.revision,
                        install::browser_mb(name)
                    ),
                    None => format!("unknown, needed for {needed}"),
                };
                println!("{:<17} {line}", title(name));
            }
        }
        match &node {
            Ok(node) => println!(
                "Node              {}  {} ({}){}",
                node.version,
                node.path.display(),
                match node.source {
                    install::NodeSource::Bundled => "bundled with bt",
                    other => other.name(),
                },
                state
                    .node_required
                    .as_deref()
                    .map_or(String::new(), |r| format!(" (Playwright needs {r})"))
            ),
            Err(error) => println!("Node              {error}"),
        }
        match &probe {
            Some(Ok(seconds)) => {
                println!("Launch probe      ok, a headless browser started in {seconds:.1}s")
            }
            Some(Err(error)) => println!("Launch probe      failed: {error}"),
            None if external_ok => {
                println!("Launch probe      not run: the browsers run on the servers")
            }
            None if external.is_some() => {
                println!("Launch probe      not run: BT_BROWSER_ENDPOINT is set")
            }
            None if !probe_it => println!("Launch probe      not run (--no-probe)"),
            None => println!(
                "Launch probe      not run: {}",
                missing.as_deref().unwrap_or("Node is missing")
            ),
        }
    }
    if ready {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Starts one headless browser server, connects to it and stops it, which must end it
/// successfully; the seconds it took.
fn probe() -> Result<f64, String> {
    let started = Instant::now();
    let launch = install::launch(false, 1)?;
    let mut servers = bt_engine::BrowserServers::start(&launch, 1, Arc::new(|_| {}))?;
    servers.probe()?;
    servers.stop()?;
    Ok(started.elapsed().as_secs_f64())
}

impl Serve {
    fn run(self, format: Format) -> ExitCode {
        let mut launch = match self.browser.launch(1, false) {
            Ok(launch) => launch,
            Err(message) => return failed(format!("error: {message}")),
        };
        let loopback = self
            .host
            .trim_matches(['[', ']'])
            .parse::<std::net::IpAddr>()
            .map_or(self.host == "localhost", |ip| ip.is_loopback());
        if !loopback {
            eprintln!(
                "warning: listening on {}: anyone who can reach this machine on these ports can drive the browser, and through it this network. Use it on a trusted network only. Other machines connect with this machine's address in the endpoint",
                self.host
            );
        }
        launch.host = self.host;
        launch.port = self.port;
        let stop = Arc::new(AtomicBool::new(false));
        let died = Arc::new(std::sync::Mutex::new(None::<String>));
        let on_exit = {
            let (died, stop) = (died.clone(), stop.clone());
            Arc::new(move |message: String| {
                died.lock().unwrap().get_or_insert(message);
                stop.store(true, Ordering::Release);
            })
        };
        if let Err(error) = super::execute::on_interrupt(stop.clone()) {
            return failed(format!("Cannot handle terminal stop: {error}"));
        }
        let count = self.count as usize;
        eprintln!(
            "Starting {}…",
            if count == 1 {
                "the browser".to_owned()
            } else {
                format!("{count} browsers")
            }
        );
        let mut servers = match bt_engine::BrowserServers::start(&launch, count, on_exit) {
            Ok(servers) => servers,
            Err(message) => return failed(format!("error: {message}")),
        };
        let endpoints: Vec<String> = servers.endpoints().iter().map(|e| e.to_string()).collect();
        if format == Format::Json {
            println!(
                "{}",
                serde_json::json!({"playwright": bt_engine::PLAYWRIGHT, "endpoints": endpoints})
            );
        } else {
            for endpoint in &endpoints {
                println!("{endpoint}");
            }
            eprintln!(
                "Playwright {} browser server{} ready: bt run … --browser-endpoint {}\nCtrl+C or the end of standard input stops {}.",
                bt_engine::PLAYWRIGHT,
                if count == 1 { "" } else { "s" },
                endpoints.join(","),
                if count == 1 { "it" } else { "them" }
            );
        }
        if stdin_ends() {
            let stop = stop.clone();
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
                stop.store(true, Ordering::Release);
            });
        }
        while !stop.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let stopped = servers.stop();
        match died.lock().unwrap().take() {
            Some(message) => failed(format!("error: {message}")),
            None => {
                if let Err(message) = stopped {
                    eprintln!("warning: {message}");
                }
                eprintln!("Stopped.");
                ExitCode::SUCCESS
            }
        }
    }
}

/// Whether standard input is something that ends when the process feeding it does: a
/// terminal or a pipe. `/dev/null`, as a container without `-i` has it, ends at once and is
/// not watched.
#[cfg(unix)]
fn stdin_ends() -> bool {
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(0, &mut stat) } != 0 {
        return false;
    }
    let kind = stat.st_mode & libc::S_IFMT;
    std::io::IsTerminal::is_terminal(&std::io::stdin())
        || kind == libc::S_IFIFO
        || kind == libc::S_IFSOCK
}

#[cfg(not(unix))]
fn stdin_ends() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::{certificate_error, download_progress};

    #[test]
    fn certificate_errors_read_from_download_failures() {
        for line in [
            "Error: Download failed: unable to get local issuer certificate. URL: https://cdn.playwright.dev/x.zip",
            "Error: Download failed: self-signed certificate in certificate chain. URL: https://cdn.playwright.dev/x.zip",
            "Error: Download failed: unable to verify the first certificate. URL: https://cdn.playwright.dev/x.zip",
            "  code: 'SELF_SIGNED_CERT_IN_CHAIN'",
        ] {
            assert!(certificate_error(line), "{line}");
        }
        for line in [
            "Error: Download failed: server returned code 404 body ''. URL: https://cdn.playwright.dev/x.zip",
            "Error: Download failed: certificate has expired. URL: https://cdn.playwright.dev/x.zip",
            "Failed to install browsers",
            "Error: Download failure, code=1",
        ] {
            assert!(!certificate_error(line), "{line}");
        }
    }

    #[test]
    fn download_bars_read_as_their_percentage() {
        assert_eq!(
            download_progress(
                "|■■■■■■■■                                                                        |  10% of 172.8 MiB"
            ),
            Some("10% of 172.8 MiB")
        );
        assert_eq!(
            download_progress(
                "|■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■| 100% of 172.8 MiB"
            ),
            Some("100% of 172.8 MiB")
        );
        assert_eq!(
            download_progress(
                "Downloading Chromium 159.0.8154.6 (playwright build v1255) from https://cdn.playwright.dev/x.zip"
            ),
            None
        );
        assert_eq!(download_progress("| a table | row |"), None);
    }
}

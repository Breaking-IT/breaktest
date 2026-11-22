//! `bt record`: record a flow through the local proxy, then import it like a HAR file.
use super::Format;
use super::import::{PauseArgs, RecordingTarget, correlation_files};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(clap::Args)]
pub struct Record {
    #[command(flatten)]
    pause: PauseArgs,
    /// Port to listen on, on 127.0.0.1.
    #[arg(long, default_value_t = 8888)]
    port: u16,
    /// The new project's folder; it must not have a project yet.
    #[arg(long, value_name = "DIR", default_value = ".")]
    out: PathBuf,
    /// Add the recording to this project as a new flow instead of making a new project: the
    /// TypeScript project folder or its breaktest.config.ts.
    #[arg(long, value_name = "PROJECT", conflicts_with = "out")]
    into: Option<PathBuf>,
    /// The id of the flow (flows/<id>.ts). Default: from the name.
    #[arg(long, value_name = "ID")]
    flow: Option<String>,
    /// Also keep the recording as HAR here. Default: `<flow>.har` in the project folder.
    #[arg(long)]
    har: Option<PathBuf>,
    /// Name of the project (`name` in defineProject).
    #[arg(long, default_value = "Recorded")]
    name: String,
    /// Record only this host (or `.example.com` for a domain); repeat for more.
    #[arg(long = "host")]
    hosts: Vec<String>,
    /// Do not record this host, and pass its HTTPS through unopened; repeat for more.
    #[arg(long = "exclude-host")]
    exclude: Vec<String>,
    /// Folder for the reusable recorder CA. Default: ~/.bt/recorder-ca.
    #[arg(long)]
    ca_dir: Option<PathBuf>,
    /// Recording root certificate lifetime in days.
    #[arg(long, default_value_t = bt_recorder::proxy::DEFAULT_CA_DAYS, value_parser = clap::value_parser!(u16).range(1..=365))]
    ca_days: u16,
    /// Accept any server certificate (self-signed test servers).
    #[arg(long)]
    insecure: bool,
    /// Apply no correlation rules.
    #[arg(long)]
    no_correlate: bool,
    /// Also apply the generic correlation candidates.
    #[arg(long)]
    correlate_generic: bool,
    /// A custom correlation rule file (JSON); repeat for more.
    #[arg(long = "rules")]
    rule_files: Vec<PathBuf>,
    /// Skip the user's and project's automatic correlation rule files.
    #[arg(long)]
    no_user_rules: bool,
}

impl Record {
    pub fn run(self, format: Format) -> ExitCode {
        let Self {
            pause,
            port,
            out,
            into,
            flow,
            har,
            name,
            hosts,
            exclude,
            ca_dir,
            ca_days,
            insecure,
            no_correlate,
            correlate_generic,
            rule_files,
            no_user_rules,
        } = self;
        use bt_import::har as recorder;
        use bt_recorder::proxy;
        // Refused before anything is recorded.
        let (delay, think_variables) = match pause.resolve(0) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        };
        let target = match RecordingTarget::of(out, into) {
            Ok(target) => target,
            Err(message) => {
                eprintln!("error: {message}");
                return ExitCode::FAILURE;
            }
        };
        let flow = flow.unwrap_or_else(|| bt_import::har_project::flow_id_from(&name));
        let flow = match bt_import::har_project::recording_flow_id(target.folder(), &flow) {
            Ok(id) => id,
            Err(message) => {
                eprintln!("error: {message}");
                return ExitCode::FAILURE;
            }
        };
        let har_path = har.unwrap_or_else(|| target.folder().join(format!("{flow}.har")));
        if har_path.symlink_metadata().is_ok() {
            eprintln!(
                "error: {} already exists; choose another --har path",
                har_path.display()
            );
            return ExitCode::FAILURE;
        }
        let rule_files = correlation_files(target.folder(), no_user_rules, rule_files);
        let mut options = proxy::ProxyOptions::new(port);
        options.include = hosts;
        options.exclude = exclude;
        options.insecure_upstream = insecure;
        options.stop_on_interrupt = true;
        options.ca_days = ca_days;
        if let Some(dir) = ca_dir {
            options.ca_dir = dir;
        }
        let recording = match proxy::start(options) {
            Ok(recording) => recording,
            Err(message) => {
                eprintln!("error: {message}");
                return ExitCode::FAILURE;
            }
        };
        eprintln!("Recording on {} (HTTP and HTTPS proxy).", recording.address);
        eprintln!(
            "Trust the certificate authority {} in the browser, or open http://bt.recorder/ca.cer through the proxy.",
            recording.ca_path().display()
        );
        eprintln!(
            "Type a transaction name and Enter to start a transaction; `stop`, Ctrl+D, Ctrl+C or http://bt.recorder/stop ends the recording."
        );
        let stopper = recording.stopper();
        let names = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        {
            let names = names.clone();
            std::thread::spawn(move || {
                use std::io::{BufRead, IsTerminal};
                let terminal = std::io::stdin().is_terminal();
                for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                    let line = line.trim().to_owned();
                    if matches!(line.as_str(), "stop" | "q" | "quit") {
                        stopper();
                        return;
                    }
                    if let Ok(mut names) = names.lock() {
                        names.push(line);
                    }
                }
                // Ctrl+D at a terminal ends the recording; without one (a background run),
                // `/__bt/stop` or Ctrl+C does.
                if terminal {
                    stopper();
                }
            });
        }
        // Marks are taken from the input thread here, so `Recording` stays on this thread.
        let recording = loop {
            for name in names
                .lock()
                .map(|mut n| std::mem::take(&mut *n))
                .unwrap_or_default()
            {
                recording.mark(&name);
                eprintln!(
                    "transaction `{name}` started ({} request(s) so far)",
                    recording.requests()
                );
            }
            if recording.stopped() {
                break recording;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        };
        let text = recording.stop();
        if let Err(e) = bt_import::har_project::write_all(&[(har_path.clone(), text.into_bytes())])
        {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
        let options = recorder::Options {
            name,
            delay,
            think_variables,
            correlation: bt_import::correlate::Choice {
                no_rules: no_correlate,
                generic: correlate_generic,
                rule_files,
                ..Default::default()
            },
            ..Default::default()
        };
        let source = bt_import::har_project::Source::Har {
            path: &har_path,
            options,
        };
        let code = target.import(format, source, &flow);
        eprintln!("recording kept in {}", har_path.display());
        code
    }
}

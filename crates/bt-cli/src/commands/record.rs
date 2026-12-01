//! `bt record`: record a flow through the local proxy, then import it like a HAR file.
use super::Format;
use super::import::{PauseArgs, RecordingTarget, correlation_files};
use std::path::{Path, PathBuf};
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
    /// Check the recorded servers' certificates. Without it, any certificate is accepted
    /// (self-signed, private CA), as in JMeter and NeoLoad.
    #[arg(long)]
    verify_tls: bool,
    /// Accepted for compatibility: certificates are not checked unless --verify-tls asks.
    #[arg(long, hide = true, conflicts_with = "verify_tls")]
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
            verify_tls,
            insecure: _,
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
        options.verify_upstream = verify_tls;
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
        // The capture cannot be made again: never lose it to a file that appeared meanwhile.
        let har_path = match keep_capture(&har_path, text.as_bytes()) {
            Ok(kept) => {
                if kept != har_path {
                    eprintln!(
                        "note: {} could not be written; the recording was saved as {} instead",
                        har_path.display(),
                        kept.display()
                    );
                }
                kept
            }
            Err(e) => {
                eprintln!("error: cannot save the recording: {e}");
                return ExitCode::FAILURE;
            }
        };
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
        if code != ExitCode::SUCCESS {
            eprintln!(
                "import it again with `bt import-har {}`",
                har_path.display()
            );
        }
        code
    }
}

/// Writes the capture to `wanted` without replacing anything: if `wanted` is taken or cannot
/// be written, to `<stem>-2.har`, `<stem>-3.har`… beside it, and as a last resort to the
/// temporary directory. Returns where it went.
fn keep_capture(wanted: &Path, bytes: &[u8]) -> std::io::Result<PathBuf> {
    use std::io::Write;
    let stem = wanted
        .file_stem()
        .map_or_else(|| "recording".into(), |s| s.to_string_lossy().into_owned());
    let ext = wanted
        .extension()
        .map_or_else(|| "har".into(), |e| e.to_string_lossy().into_owned());
    let siblings = (2..100).map(|n| wanted.with_file_name(format!("{stem}-{n}.{ext}")));
    for path in std::iter::once(wanted.to_path_buf()).chain(siblings) {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty())
            && std::fs::create_dir_all(dir).is_err()
        {
            continue;
        }
        let Ok(mut file) = std::fs::File::create_new(&path) else {
            continue;
        };
        if file.write_all(bytes).and_then(|()| file.sync_all()).is_ok() {
            return Ok(path);
        }
        drop(file);
        let _ = std::fs::remove_file(path);
    }
    let mut fallback = tempfile::Builder::new()
        .prefix("bt-recording-")
        .suffix(&format!(".{ext}"))
        .tempfile()?;
    fallback.write_all(bytes)?;
    fallback.as_file().sync_all()?;
    Ok(fallback.into_temp_path().keep()?)
}

#[cfg(test)]
mod tests {
    use super::keep_capture;

    #[test]
    fn a_taken_destination_keeps_the_capture_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let wanted = dir.path().join("flows/shop.har");
        assert_eq!(keep_capture(&wanted, b"first").unwrap(), wanted);
        let second = keep_capture(&wanted, b"second").unwrap();
        assert_eq!(second, dir.path().join("flows/shop-2.har"));
        assert_eq!(std::fs::read(&wanted).unwrap(), b"first");
        assert_eq!(std::fs::read(&second).unwrap(), b"second");
    }

    #[cfg(unix)]
    #[test]
    fn open_failure_preserves_existing_captures() {
        // Limit descriptors only in a child, leaving the parallel test runner unaffected.
        const CHILD_DIR: &str = "BT_RECORD_TEST_FD_LIMIT_DIR";
        if let Some(dir) = std::env::var_os(CHILD_DIR) {
            let wanted = std::path::Path::new(&dir).join("capture.har");
            let mut descriptors = Vec::new();
            while let Ok(file) = std::fs::File::open("/dev/null") {
                descriptors.push(file);
            }
            assert!(keep_capture(&wanted, b"new").is_err());
            drop(descriptors);
            std::fs::write(wanted.with_extension("tested"), b"").unwrap();
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let wanted = dir.path().join("capture.har");
        std::fs::write(&wanted, b"original").unwrap();
        let status = std::process::Command::new("sh")
            .args(["-c", r#"ulimit -n 32 && exec "$@""#, "sh"])
            .arg(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg(std::thread::current().name().unwrap())
            .env(CHILD_DIR, dir.path())
            .status()
            .unwrap();
        assert!(status.success());
        assert!(wanted.with_extension("tested").exists());
        assert_eq!(std::fs::read(wanted).unwrap(), b"original");
    }

    #[test]
    fn an_unwritable_folder_falls_back_to_the_temporary_directory() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("not-a-dir");
        std::fs::write(&blocker, "").unwrap();
        let kept = keep_capture(&blocker.join("x.har"), b"capture").unwrap();
        assert!(kept.starts_with(std::env::temp_dir()), "{}", kept.display());
        assert_eq!(std::fs::read(&kept).unwrap(), b"capture");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&kept).unwrap().permissions().mode() & 0o077,
                0
            );
        }
        std::fs::remove_file(kept).unwrap();
    }
}

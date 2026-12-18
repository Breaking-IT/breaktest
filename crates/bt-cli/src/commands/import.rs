//! `bt import-har`, `bt import-curl`, `bt import-jmx`, `bt import-neoload`, `bt import-gatling`, `bt import-k6` and
//! `bt import-playwright`, and what `bt record`
//! shares with them: the pauses and where the new flow goes.
use super::Format;
use clap::ValueEnum;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn trace_prompt(format: Format) -> bt_import::TracePrompt {
    use bt_import::Traceparent;
    use std::io::{self, IsTerminal, Write};
    if matches!(format, Format::Json) || !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return Traceparent::default;
    }
    || {
        eprintln!(
            "Found traceparent headers. Generate a new trace per virtual user and iteration and a new span per request? Matching request-id headers follow this choice."
        );
        loop {
            eprint!("[g]enerate unique IDs, [r]emove, or [a]s recorded (default)? ");
            let _ = io::stderr().flush();
            let mut line = String::new();
            if io::stdin().read_line(&mut line).is_err() {
                return Traceparent::Recorded;
            }
            match line.trim().to_ascii_lowercase().as_str() {
                "g" | "generate" => return Traceparent::Generate,
                "r" | "remove" => return Traceparent::Remove,
                "" | "a" | "as recorded" => return Traceparent::Recorded,
                _ => continue,
            }
        }
    }
}

#[derive(clap::Args)]
pub(super) struct PauseArgs {
    /// Pause between transactions.
    #[arg(long, value_enum, default_value_t = DelayMode::AsRecorded)]
    delay: DelayMode,
    /// With `as-recorded`: random spread, plus and minus this percentage.
    #[arg(long)]
    spread: Option<u32>,
    /// With `fixed`: the pause in milliseconds.
    #[arg(long, default_value_t = 1000)]
    fixed_ms: u64,
    /// With `random` and `gaussian`: shortest and longest pause in milliseconds.
    #[arg(long, default_value_t = 5000)]
    min_ms: u64,
    #[arg(long, default_value_t = 25000)]
    max_ms: u64,
    /// Write the pause as profile variables instead of numbers, so the think time can be
    /// changed in one place or per profile: `thinkMin` and `thinkMax` for `random` and
    /// `gaussian`, `thinkTime` for `fixed`. They hold durations such as 5s or 1500ms and are
    /// defined in the project's profile with the values of --min-ms/--max-ms/--fixed-ms.
    #[arg(long)]
    think_variables: bool,
    /// Name of the variable for the shortest pause with `random` and `gaussian` (implies
    /// --think-variables; an error with another delay).
    #[arg(long, value_name = "NAME")]
    think_min_var: Option<String>,
    /// Name of the variable for the longest pause with `random` and `gaussian` (implies
    /// --think-variables; an error with another delay).
    #[arg(long, value_name = "NAME")]
    think_max_var: Option<String>,
    /// Name of the variable for the pause with `fixed` (implies --think-variables; an error
    /// with another delay).
    #[arg(long, value_name = "NAME")]
    think_var: Option<String>,
}

impl PauseArgs {
    pub(super) fn resolve(
        self,
        default_spread: u32,
    ) -> Result<
        (
            bt_import::har::Delay,
            Option<bt_import::har::ThinkVariables>,
        ),
        String,
    > {
        use bt_import::har as recorder;
        let Self {
            delay,
            spread,
            fixed_ms,
            min_ms,
            max_ms,
            think_variables,
            think_min_var,
            think_max_var,
            think_var,
        } = self;
        let delay = match delay {
            DelayMode::AsRecorded => recorder::Delay::AsRecorded {
                percent: spread.unwrap_or(default_spread),
            },
            DelayMode::Fixed => recorder::Delay::Fixed { ms: fixed_ms },
            DelayMode::Random => recorder::Delay::Random { min_ms, max_ms },
            DelayMode::Gaussian => recorder::Delay::Gaussian { min_ms, max_ms },
            DelayMode::None => recorder::Delay::None,
        };
        let names = recorder::think_variable_names(
            &delay,
            think_variables,
            (think_min_var, "--think-min-var"),
            (think_max_var, "--think-max-var"),
            (think_var, "--think-var"),
        )?;
        recorder::check_think_variables(&recorder::Options {
            delay: delay.clone(),
            think_variables: names.clone(),
            ..Default::default()
        })?;
        Ok((delay, names))
    }
}

/// Where a recording goes: a new project in a folder, or an open project as a new flow.
pub(super) enum RecordingTarget {
    New(PathBuf),
    Into(PathBuf),
}

impl RecordingTarget {
    /// The target of `--out` or `--into`; refused before anything is converted or recorded.
    pub(super) fn of(out: PathBuf, into: Option<PathBuf>) -> Result<RecordingTarget, String> {
        match into {
            Some(into) => {
                let manifest = bt_plan::load::resolve(&into);
                if bt_plan::typescript::is_typescript(&manifest) && manifest.is_file() {
                    Ok(RecordingTarget::Into(manifest))
                } else {
                    Err(format!(
                        "{} is not a TypeScript project (a folder with {})",
                        into.display(),
                        bt_plan::typescript::MANIFEST
                    ))
                }
            }
            None => {
                let out = bt_import::har_project::project_folder(&out)?;
                if out.join(bt_plan::typescript::MANIFEST).exists() {
                    return Err(format!(
                        "{} is already a project; add the recording to it with --into {}",
                        out.display(),
                        out.display()
                    ));
                }
                Ok(RecordingTarget::New(out))
            }
        }
    }

    /// The project's folder.
    pub(super) fn folder(&self) -> &Path {
        match self {
            RecordingTarget::New(folder) => folder,
            RecordingTarget::Into(manifest) => manifest.parent().unwrap_or(Path::new(".")),
        }
    }

    /// Imports `source` as the flow `flow` and reports it.
    pub(super) fn import(
        &self,
        format: Format,
        source: bt_import::har_project::Source,
        flow: &str,
    ) -> ExitCode {
        use bt_import::har_project;
        let result = match self {
            RecordingTarget::New(folder) => {
                har_project::create_with_traces(source, folder, flow, trace_prompt(format))
            }
            RecordingTarget::Into(manifest) => {
                har_project::add_with_traces(source, manifest, flow, trace_prompt(format))
            }
        };
        let manifest = self.folder().join(bt_plan::typescript::MANIFEST);
        match result {
            Ok(imported) => {
                if matches!(format, Format::Json) {
                    let mut json = serde_json::to_value(&imported).expect("json");
                    json["project"] = serde_json::json!(manifest);
                    println!("{json}");
                } else {
                    for note in &imported.notes {
                        eprintln!("note: {note}");
                    }
                    let verb = match self {
                        RecordingTarget::New(_) => "in the new project",
                        RecordingTarget::Into(_) => "added to",
                    };
                    eprintln!(
                        "{}: {} request(s) in {} transaction(s), {verb} {}",
                        imported.path,
                        imported.requests,
                        imported.transactions,
                        manifest.display()
                    );
                }
                ExitCode::SUCCESS
            }
            Err(message) => {
                eprintln!("error: {message}");
                ExitCode::FAILURE
            }
        }
    }
}

pub(super) fn correlation_files(project: &Path, skip: bool, extra: Vec<PathBuf>) -> Vec<PathBuf> {
    let root = if project.is_dir() {
        project
    } else {
        project.parent().unwrap_or(Path::new("."))
    };
    let mut files = if skip {
        Vec::new()
    } else {
        bt_import::correlate::default_rule_files(root)
    };
    files.extend(extra);
    files
}

#[derive(Clone, Copy, ValueEnum)]
pub(super) enum DelayMode {
    AsRecorded,
    Fixed,
    Random,
    Gaussian,
    None,
}

#[derive(Clone, Copy, ValueEnum)]
enum UploadMode {
    Save,
    Reference,
    Body,
}

#[derive(clap::Args)]
pub struct ImportHar {
    /// The .har file.
    har: PathBuf,
    /// The new project's folder. Default: a new folder beside the HAR file, `<name>-plan`.
    #[arg(long, value_name = "DIR")]
    out: Option<PathBuf>,
    /// Add the recording to this project as a new flow instead of making a new project: the
    /// TypeScript project folder or its breaktest.config.ts.
    #[arg(long, value_name = "PROJECT", conflicts_with = "out")]
    into: Option<PathBuf>,
    /// The id of the flow (flows/<id>.ts). Default: from the HAR file's name.
    #[arg(long, value_name = "ID")]
    flow: Option<String>,
    /// Only show what the recording contains (requests per host), as JSON.
    #[arg(long)]
    info: bool,
    /// Name of the project (`name` in defineProject). Default: the file name.
    #[arg(long)]
    name: Option<String>,
    /// Host to include; repeat for more. Default: all hosts.
    #[arg(long = "host")]
    hosts: Vec<String>,
    /// Fail on requests that were recorded with a 4xx or 5xx status, instead of accepting it.
    #[arg(long)]
    keep_errors: bool,
    /// Add -001, -002… to request names.
    #[arg(long)]
    add_index: bool,
    /// Start a new transaction after this many seconds without requests.
    #[arg(long, default_value_t = 4)]
    idle: u32,
    #[command(flatten)]
    pause: PauseArgs,
    /// Omit Sec-* request headers (Sec-WebSocket-* handshake headers stay).
    #[arg(long, alias = "no-sec-fetch")]
    no_sec_headers: bool,
    /// Keep matched OPTIONS preflights as separate recorded requests.
    #[arg(long)]
    separate_preflights: bool,
    /// Uploaded files: save them in the project (files/<flow>/), only refer to them, or keep the recorded body.
    #[arg(long, value_enum, default_value_t = UploadMode::Save)]
    uploads: UploadMode,
    /// Only list the proposed correlations, as JSON, and write nothing.
    #[arg(long)]
    correlations: bool,
    /// Apply no correlation rules.
    #[arg(long)]
    no_correlate: bool,
    /// Also apply the generic candidates: values from responses that later requests send.
    #[arg(long)]
    correlate_generic: bool,
    /// A custom correlation rule file (JSON); repeat for more. Read after the built-in rules.
    #[arg(long = "rules")]
    rule_files: Vec<PathBuf>,
    /// Skip the user's and project's automatic correlation rule files.
    #[arg(long)]
    no_user_rules: bool,
    /// Leave out the correlation with this id (see --correlations); repeat for more.
    #[arg(long = "skip")]
    skip: Vec<String>,
    /// Apply the correlation with this id although it is off by default; repeat for more.
    #[arg(long = "include")]
    include: Vec<String>,
}

impl ImportHar {
    pub fn run(self, format: Format) -> ExitCode {
        let Self {
            har,
            out,
            into,
            flow,
            info,
            name,
            hosts,
            keep_errors,
            add_index,
            idle,
            pause,
            no_sec_headers,
            separate_preflights,
            uploads,
            correlations,
            no_correlate,
            correlate_generic,
            rule_files,
            no_user_rules,
            skip,
            include,
        } = self;
        use bt_import::har as recorder;
        if info {
            let analysis = std::fs::read_to_string(&har)
                .map_err(|e| format!("cannot read {}: {e}", har.display()))
                .and_then(|json| Ok(recorder::parse(&json)?))
                .map(|parsed| recorder::analyze(&parsed));
            return match analysis {
                Ok(analysis) => {
                    println!("{}", serde_json::to_string_pretty(&analysis).expect("json"));
                    ExitCode::SUCCESS
                }
                Err(message) => {
                    eprintln!("error: {message}");
                    ExitCode::FAILURE
                }
            };
        }
        let stem = har
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "recorded".into());
        let out = out.unwrap_or_else(|| bt_import::folder_beside(&har));
        let (delay, think_variables) = match pause.resolve(50) {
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
        let rule_files = correlation_files(target.folder(), no_user_rules, rule_files);
        let options = recorder::Options {
            name: name.unwrap_or_else(|| stem.clone()),
            hosts: if hosts.is_empty() { None } else { Some(hosts) },
            ignore_errors: !keep_errors,
            add_index,
            idle_seconds: idle,
            include_sec_headers: !no_sec_headers,
            separate_preflights,
            delay,
            think_variables,
            uploads: match uploads {
                UploadMode::Save => recorder::Uploads::SaveFiles,
                UploadMode::Reference => recorder::Uploads::ReferenceOnly,
                UploadMode::Body => recorder::Uploads::RecordedBody,
            },
            correlation: bt_import::correlate::Choice {
                no_rules: no_correlate,
                generic: correlate_generic,
                skip,
                include,
                rule_files,
                ..Default::default()
            },
            record_ids: true,
            ..Default::default()
        };
        if correlations {
            let listed = std::fs::read_to_string(&har)
                .map_err(|e| format!("cannot read {}: {e}", har.display()))
                .and_then(|json| Ok(recorder::proposals(&recorder::parse(&json)?, &options)?));
            return match listed {
                Ok(mut proposals) => {
                    for proposal in &mut proposals {
                        proposal.enabled = options.correlation.applies(proposal);
                    }
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&proposals).expect("json")
                    );
                    ExitCode::SUCCESS
                }
                Err(message) => {
                    eprintln!("error: {message}");
                    ExitCode::FAILURE
                }
            };
        }
        let flow = flow.unwrap_or_else(|| bt_import::har_project::flow_id_from(&stem));
        let source = bt_import::har_project::Source::Har {
            path: &har,
            options,
        };
        target.import(format, source, &flow)
    }
}

#[derive(clap::Args)]
pub struct ImportCurl {
    /// The command, quoted as one argument: `bt import-curl 'curl -H … https://…'`.
    /// Several commands may be given, one per line. Omit it to use `--file`.
    command: Option<String>,
    /// Read the commands from this file; `-` reads standard input.
    #[arg(long)]
    file: Option<PathBuf>,
    /// The new project's folder. Default: a new folder `<name>-plan` here.
    #[arg(long, value_name = "DIR")]
    out: Option<PathBuf>,
    /// Add the requests to this project as a new flow instead of making a new project: the
    /// TypeScript project folder or its breaktest.config.ts.
    #[arg(long, value_name = "PROJECT", conflicts_with = "out")]
    into: Option<PathBuf>,
    /// The id of the flow (flows/<id>.ts). Default: from the name.
    #[arg(long, value_name = "ID")]
    flow: Option<String>,
    /// Name of the project (`name` in defineProject) and the flow.
    #[arg(long, default_value = "curl")]
    name: String,
}

impl ImportCurl {
    pub fn run(self, format: Format) -> ExitCode {
        let Self {
            command,
            file,
            out,
            into,
            flow,
            name,
        } = self;
        let text = match (&file, command) {
            (Some(path), _) if path.as_os_str() == "-" => {
                let mut text = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)
                    .map(|_| text)
                    .map_err(|e| format!("cannot read standard input: {e}"))
            }
            (Some(path), _) => std::fs::read_to_string(path)
                .map_err(|e| format!("cannot read {}: {e}", path.display())),
            (None, Some(command)) => Ok(command),
            (None, None) => Err("give the curl command, quoted, or --file".to_owned()),
        };
        let text = match text {
            // `bt import-curl -X POST https://…` without the leading word.
            Ok(text)
                if !text.trim_start().starts_with("curl")
                    && !text.trim_start().starts_with("$ curl")
                    && !text.trim_start().starts_with("'curl") =>
            {
                Ok(format!("curl {text}"))
            }
            other => other,
        };
        let dir = file
            .as_ref()
            .filter(|f| f.as_os_str() != "-")
            .and_then(|f| f.parent().map(std::path::Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."));
        let text = match text {
            Ok(text) => text,
            Err(message) => {
                eprintln!("error: {message}");
                return ExitCode::FAILURE;
            }
        };
        let out = out.unwrap_or_else(|| bt_import::free_folder(Path::new("."), &name));
        let target = match RecordingTarget::of(out, into) {
            Ok(target) => target,
            Err(message) => {
                eprintln!("error: {message}");
                return ExitCode::FAILURE;
            }
        };
        let flow = flow.unwrap_or_else(|| bt_import::har_project::flow_id_from(&name));
        let source = bt_import::har_project::Source::Curl {
            text: &text,
            dir: &dir,
            name: &name,
        };
        target.import(format, source, &flow)
    }
}

#[derive(clap::Args)]
pub struct ImportJmx {
    /// The .jmx file.
    jmx: PathBuf,
    /// Folder to write the project into; it must not exist. Default: next to the JMX, named after it.
    #[arg(long)]
    out: Option<PathBuf>,
    /// Print the whole import report as JSON instead of a summary.
    #[arg(long)]
    report: bool,
    /// Convert and report only; write nothing.
    #[arg(long)]
    dry_run: bool,
}

#[derive(clap::Args)]
pub struct ImportGatling {
    /// Root of the Scala, Java or Kotlin project.
    project: PathBuf,
    /// New project folder. Defaults to a free folder beside the source.
    #[arg(long)]
    out: Option<PathBuf>,
    /// Print the full JSON import report.
    #[arg(long)]
    report: bool,
    /// Inspect sources without writing a project.
    #[arg(long)]
    dry_run: bool,
}

impl ImportGatling {
    pub fn run(self, format: Format) -> ExitCode {
        let project = match self.project.canonicalize() {
            Ok(path) if path.is_dir() && !bt_import::neoload::is_project(&path) => path,
            _ => {
                eprintln!(
                    "Expected a Gatling project directory: {}",
                    self.project.display()
                );
                return ExitCode::from(2);
            }
        };
        let out = self
            .out
            .unwrap_or_else(|| bt_import::folder_beside(&project));
        let imported = if self.dry_run {
            bt_import::gatling::read(&project)
        } else {
            bt_import::import_typescript(&project, &out)
        };
        print_import(imported, format, self.report, self.dry_run, &out)
    }
}

impl ImportJmx {
    pub fn run(self, format: Format) -> ExitCode {
        let Self {
            jmx,
            out,
            report,
            dry_run,
        } = self;
        let out = out.unwrap_or_else(|| jmx.with_extension(""));
        let imported = if dry_run {
            bt_import::jmx::read(&jmx).map(|source| {
                bt_import::convert(
                    &source,
                    jmx.parent(),
                    &jmx.file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                )
            })
        } else {
            bt_import::import_typescript_with_traces(&jmx, &out, trace_prompt(format))
        };
        print_import(imported, format, report, dry_run, &out)
    }
}

fn print_import(
    imported: Result<bt_import::Imported, bt_import::Error>,
    format: Format,
    report: bool,
    dry_run: bool,
    out: &std::path::Path,
) -> ExitCode {
    match imported {
        Ok(imported) => {
            if report || matches!(format, Format::Json) {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&imported.report).expect("json")
                );
            } else {
                if !dry_run {
                    println!("{}", out.join(bt_plan::typescript::MANIFEST).display());
                }
                println!("{}", imported.report.summary());
                let (review, unsupported) = (
                    imported.report.review.len(),
                    imported.report.unsupported.len(),
                );
                if review + unsupported > 0 && !dry_run {
                    println!(
                        "{review} to review and {unsupported} not converted: see {}",
                        out.join("import-report.json").display()
                    );
                }
            }
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(2)
        }
    }
}

#[derive(clap::Args)]
pub struct ImportNeoLoad {
    /// The NeoLoad project: its .nlp file, its folder, or a ZIP export of it.
    project: PathBuf,
    /// Folder to write the project into; it must not exist. Default: next to the NeoLoad
    /// project, named after it.
    #[arg(long)]
    out: Option<PathBuf>,
    /// In a ZIP of several NeoLoad projects, the one to convert (its .nlp name).
    #[arg(long, value_name = "NAME")]
    project_name: Option<String>,
    /// Convert only this User Path (its uid); repeat for more. Default: all of them.
    #[arg(long = "user-path", value_name = "UID")]
    user_paths: Vec<String>,
    /// Connect timeout of every request, in seconds.
    #[arg(long, default_value_t = 10)]
    connect_timeout: u64,
    /// Response timeout of every request, in seconds.
    #[arg(long, default_value_t = 60)]
    response_timeout: u64,
    /// List the project's User Paths and write nothing.
    #[arg(long)]
    list: bool,
    /// Write the intermediate BreakTest JMX to this file as well (for checking the conversion).
    #[arg(long, value_name = "FILE")]
    jmx: Option<PathBuf>,
    /// Print the whole import report as JSON instead of a summary.
    #[arg(long)]
    report: bool,
}

impl ImportNeoLoad {
    pub fn run(self, format: Format) -> ExitCode {
        let result = (|| -> Result<(), String> {
            let Self {
                project,
                out,
                project_name,
                user_paths,
                connect_timeout,
                response_timeout,
                list,
                jmx,
                report,
            } = self;
            if list {
                let paths = bt_import::neoload::user_paths(&project, project_name.as_deref())
                    .map_err(|e| e.to_string())?;
                match format {
                    Format::Json => {
                        println!("{}", serde_json::to_string_pretty(&paths).expect("json"))
                    }
                    Format::Text => {
                        for path in paths {
                            println!(
                                "{}\t{} transactions, {} requests, {} scripts{}",
                                path.uid,
                                path.transactions,
                                path.requests,
                                path.scripts.len(),
                                if path.name == path.uid {
                                    String::new()
                                } else {
                                    format!(" ({})", path.name)
                                }
                            );
                        }
                    }
                }
                return Ok(());
            }
            let options = bt_import::neoload::Options {
                user_paths,
                connect_timeout_ms: connect_timeout.saturating_mul(1000),
                response_timeout_ms: response_timeout.saturating_mul(1000),
                project: project_name,
            };
            if let Some(jmx) = &jmx {
                let read =
                    bt_import::neoload::read(&project, &options).map_err(|e| e.to_string())?;
                std::fs::write(jmx, read.jmx)
                    .map_err(|e| format!("cannot write {}: {e}", jmx.display()))?;
            }
            let out = match out {
                Some(out) => out,
                None => bt_import::folder_beside(&project),
            };
            let imported = bt_import::import_neoload_with_traces(
                &project,
                &out,
                &options,
                trace_prompt(format),
            )
            .map_err(|e| e.to_string())?;
            if report || matches!(format, Format::Json) {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&imported.report).expect("json")
                );
            } else {
                println!("{}", out.join(bt_plan::typescript::MANIFEST).display());
                println!("{}", imported.report.summary());
                let (review, unsupported) = (
                    imported.report.review.len(),
                    imported.report.unsupported.len(),
                );
                if review + unsupported > 0 {
                    println!(
                        "{review} to review and {unsupported} not converted: see {}",
                        out.join("import-report.json").display()
                    );
                }
            }
            Ok(())
        })();
        match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::from(2)
            }
        }
    }
}

#[derive(clap::Args)]
pub struct ImportK6 {
    /// The k6 script (.js). A browser script (`k6/browser`) becomes browser flows.
    script: PathBuf,
    /// Project folder or configuration path (.ts). Defaults to <script>-plan/ beside the script.
    #[arg(long)]
    out: Option<PathBuf>,
}

impl ImportK6 {
    pub fn run(self, format: Format) -> ExitCode {
        let Self { script, out } = self;
        let result = (|| -> Result<(), String> {
            let out = out.unwrap_or_else(|| bt_import::folder_beside(&script));
            let (path, converted) =
                bt_import::k6::convert_file_with_traces(&script, &out, trace_prompt(format))?;
            match format {
                Format::Text => {
                    println!("{}", path.display());
                    for note in &converted.notes {
                        eprintln!("review: {note}");
                    }
                    let todos = converted
                        .report
                        .iter()
                        .filter(|f| f.level == bt_import::k6::browser::Level::Warning)
                        .count();
                    if todos > 0 {
                        eprintln!(
                            "{todos} warning(s): search the project for \"(bt import)\" for the TODOs left in it"
                        );
                    }
                }
                Format::Json => println!(
                    "{}",
                    serde_json::json!({
                        "path": path,
                        "review": converted.notes,
                        "report": converted.report,
                        "annotations": converted.annotations,
                    })
                ),
            }
            Ok(())
        })();
        match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::from(2)
            }
        }
    }
}

#[derive(clap::Args)]
pub struct ImportPlaywright {
    /// A Playwright test (`*.spec.ts`), a folder of them, or its `playwright.config.ts`. A
    /// folder is converted whole: its configuration's `use` and projects become profiles and
    /// tests, and the modules the specs import (page objects, helpers) come along.
    source: PathBuf,
    /// The new project's folder; it must not exist. Default: a new folder beside the source,
    /// `<name>-plan`.
    #[arg(long, value_name = "DIR")]
    out: Option<PathBuf>,
}

impl ImportPlaywright {
    pub fn run(self, format: Format) -> ExitCode {
        let Self { source, out } = self;
        let out = out.unwrap_or_else(|| bt_import::folder_beside(&source));
        match bt_import::playwright::import_with_traces(&source, &out, trace_prompt(format)) {
            Ok((path, project)) => {
                match format {
                    Format::Text => {
                        println!("{}", path.display());
                        for note in project.notes() {
                            eprintln!("{note}");
                        }
                        let warnings = project
                            .report
                            .iter()
                            .filter(|f| f.level == bt_import::playwright::Level::Warning)
                            .count();
                        if warnings > 0 {
                            eprintln!(
                                "{warnings} warning(s): search the project for \"(bt import)\" for the TODOs left in it"
                            );
                        }
                    }
                    Format::Json => println!(
                        "{}",
                        serde_json::json!({
                            "path": path,
                            "folder": out,
                            "files": project.files.iter().map(|(p, _)| p).collect::<Vec<_>>(),
                            "flows": project.flows,
                            "review": project.notes(),
                            "report": project.report,
                        })
                    ),
                }
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::from(2)
            }
        }
    }
}

#[derive(clap::Args)]
pub struct ImportOpenapi {
    /// The OpenAPI 3.x or Swagger 2.0 document, as JSON: a file, or the URL it is served at
    /// (`https://api.example/swagger/v1/swagger.json`).
    document: PathBuf,
    /// The new project's folder; it must not exist. Default: a new folder beside the
    /// document, `<name>-plan`; for a URL, in the current folder, named after its host.
    #[arg(long, value_name = "DIR")]
    out: Option<PathBuf>,
    /// Add the request functions to this project instead of making a new one: the TypeScript
    /// project folder or its breaktest.config.ts.
    #[arg(long, value_name = "PROJECT", conflicts_with = "out")]
    into: Option<PathBuf>,
}

impl ImportOpenapi {
    pub fn run(self, format: Format) -> ExitCode {
        let Self {
            document,
            out,
            into,
        } = self;
        let imported = match into {
            Some(project) => {
                let config = bt_plan::load::resolve(&project);
                bt_import::openapi::project::import_into_with_traces(
                    &document,
                    &config,
                    trace_prompt(format),
                )
            }
            None => {
                let out =
                    out.unwrap_or_else(|| match bt_import::openapi::project::url(&document) {
                        Some(_) => {
                            let (_, name) = bt_import::openapi::project::names(&document);
                            bt_import::free_folder(Path::new("."), &name)
                        }
                        None => bt_import::folder_beside(&document),
                    });
                bt_import::openapi::project::import_with_traces(
                    &document,
                    &out,
                    trace_prompt(format),
                )
            }
        };
        match imported {
            Ok(imported) => {
                match format {
                    Format::Text => {
                        println!("{}", imported.config.display());
                        for note in &imported.notes {
                            println!("{note}");
                        }
                    }
                    Format::Json => println!(
                        "{}",
                        serde_json::json!({
                            "path": imported.config,
                            "folder": imported.folder,
                            "modules": imported.modules,
                            "functions": imported.functions,
                            "notes": imported.notes,
                        })
                    ),
                }
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::from(2)
            }
        }
    }
}

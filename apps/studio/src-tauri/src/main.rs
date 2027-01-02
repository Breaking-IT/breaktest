//! BreakTest Studio: the desktop shell.
//!
//! The interface opens and checks a TypeScript project itself, reading its files through the
//! commands here. Evaluating a project's configuration and running load are left to the `bt`
//! engine: Studio has no V8 of its own. A check asks an engine process that stays running
//! (`check`); a run is a separate process whose events are passed on to the window. Engine
//! execution is independent of the UI event loop; both processes still share the machine’s
//! CPU and memory. Saved runs (history, dashboards, edits, export and import) are read and
//! changed here, through `bt-results`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agents;
mod app_nap;
mod bridge;
mod browser_support;
mod chat_models;
mod chat_window;
mod check;
mod cloud;
mod engine;
mod file_head;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod file_limit;
mod generators;
mod har_project;
mod k6;
mod log_limit;
mod menu;
mod monitoring;
mod pack_open;
mod playwright;
mod project_files;
mod record;
mod recorded;
mod recorder_settings;
mod report;
mod rules;
mod run_journal;
mod save_as;
mod translate;
mod updater;
mod validation_har;
mod validation_window;

use k6::k6_import;
use playwright::playwright_import;
use serde::Serialize;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};

/// Every diagnostic of the project, static and of its evaluated configuration, as the
/// engine's check wrote them, and which flows and tests drive a browser.
#[tauri::command]
async fn configuration_check(
    checker: State<'_, check::Checker>,
    plan: PathBuf,
    buffers: bt_plan::Buffers,
) -> Result<check::Checked, String> {
    let checker = checker.inner().clone();
    tauri::async_runtime::spawn_blocking(move || checker.check(&engine(), &plan, buffers))
        .await
        .map_err(|e| e.to_string())?
}

/// The browser settings' `block` and `ignore` patterns as `bt check` reads them: for each, why
/// it is not a valid pattern, or none. The profile form checks a pattern as it is typed.
#[tauri::command]
fn browser_pattern_check(patterns: Vec<String>) -> Vec<Option<String>> {
    patterns
        .iter()
        .map(|pattern| bt_plan::url_pattern::UrlPattern::parse(pattern).err())
        .collect()
}

/// Count matching request samples, including repeated requests to the same URL.
#[tauri::command]
async fn sampler_match_count(pattern: String, names: Vec<String>) -> Result<usize, String> {
    let regex = regex::Regex::new(&pattern).map_err(|error| error.to_string())?;
    Ok(names.iter().filter(|name| regex.is_match(name)).count())
}

/// Reads one of a project's files to edit it.
#[tauri::command]
fn read_file(path: String) -> Result<String, String> {
    std::fs::read_to_string(&path).map_err(|e| format!("cannot read {path}: {e}"))
}

#[tauri::command]
fn create_project(parent: PathBuf, name: String) -> Result<PathBuf, String> {
    bt_codegen::starter::create(&parent, &name).map_err(|e| e.to_string())
}

/// A file or folder beside the plan, for the explorer's file tree.
#[derive(Serialize)]
struct FileEntry {
    name: String,
    /// Relative to the listed folder, with `/`.
    path: String,
    dir: bool,
    size: u64,
    /// When the file last changed, in milliseconds since 1970, when the system says.
    modified: Option<u64>,
    children: Vec<FileEntry>,
}

fn list_dir(root: &Path, dir: &Path, depth: usize, budget: &mut usize) -> Vec<FileEntry> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        if *budget == 0 {
            break;
        }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        // Hidden files and build output are not part of a test project.
        if name.starts_with('.')
            || name == "node_modules"
            || name == "target"
            || bt_plan::stored_result_entry(root, &path)
        {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        *budget -= 1;
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let children = if meta.is_dir() && depth < 8 {
            list_dir(root, &path, depth + 1, budget)
        } else {
            Vec::new()
        };
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64);
        out.push(FileEntry {
            name,
            path: relative,
            dir: meta.is_dir(),
            size: meta.len(),
            modified,
            children,
        });
    }
    out.sort_by(|a, b| {
        b.dir
            .cmp(&a.dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

#[tauri::command]
fn enable_editor_support(dir: String, refresh_only: Option<bool>) -> Result<String, String> {
    if refresh_only == Some(true) {
        return bt_plan::editor_support::refresh(Path::new(&dir)).map_err(|e| e.to_string());
    }
    bt_plan::editor_support::enable(Path::new(&dir)).map_err(|e| e.to_string())
}

/// The files and folders under `dir` (the project folder, or the folder of a plan file).
#[tauri::command]
fn list_files(dir: String) -> Vec<FileEntry> {
    let root = Path::new(&dir);
    list_dir(root, root, 0, &mut 5000)
}

/// Add one directory or copy one dropped file without replacing an existing entry.
#[tauri::command]
fn add_project_entry(
    root: String,
    folder: String,
    name: String,
    source: Option<String>,
) -> Result<(), String> {
    let root = Path::new(&root).canonicalize().map_err(|e| e.to_string())?;
    let dir = root
        .join(folder)
        .canonicalize()
        .map_err(|e| e.to_string())?;
    if !dir.starts_with(&root)
        || Path::new(&name).file_name().and_then(|s| s.to_str()) != Some(name.as_str())
    {
        return Err("Choose a name inside the project folder".into());
    }
    let target = dir.join(name);
    if let Some(source) = source {
        let mut file = std::fs::File::open(source).map_err(|e| e.to_string())?;
        let metadata = file.metadata().map_err(|e| e.to_string())?;
        if !metadata.is_file() {
            return Err("Drop individual files".into());
        }
        let mut staged = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        std::io::copy(&mut file, &mut staged).map_err(|e| e.to_string())?;
        // Preserve executable and ordinary access bits, excluding privileged mode bits.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let permissions =
                std::fs::Permissions::from_mode(metadata.permissions().mode() & 0o777);
            staged
                .as_file()
                .set_permissions(permissions)
                .map_err(|e| e.to_string())?;
        }
        staged
            .persist_noclobber(&target)
            .map_err(|e| format!("{}: {e}", target.display()))?;
    } else {
        std::fs::create_dir(&target).map_err(|e| format!("{}: {e}", target.display()))?;
    }
    Ok(())
}

#[derive(serde::Deserialize)]
struct DeleteEntry {
    root: String,
    manifest: String,
    directory: bool,
}

/// Recursive deletion is available only for a directory selected within the project.
#[tauri::command]
fn delete_file(path: String, entry: Option<DeleteEntry>) -> Result<(), String> {
    let target = Path::new(&path);
    if let Some(entry) = entry {
        let canonical = |p: &Path| {
            p.canonicalize()
                .map_err(|e| format!("{}: {e}", p.display()))
        };
        let root = canonical(Path::new(&entry.root))?;
        let parent = canonical(target.parent().ok_or("Missing project folder")?)?;
        let name = target
            .file_name()
            .ok_or("Choose an entry inside the project")?;
        let candidate = parent.join(name);
        let manifest = canonical(Path::new(&entry.manifest))?;
        if !parent.starts_with(&root)
            || manifest.starts_with(&candidate)
            || Path::new(&entry.manifest) == target
        {
            return Err("Choose an entry inside the project other than its manifest".into());
        }
        let meta = candidate
            .symlink_metadata()
            .map_err(|e| format!("{path}: {e}"))?;
        if meta.is_symlink() || (meta.is_file() && !entry.directory) {
            return std::fs::remove_file(candidate)
                .map_err(|e| format!("cannot delete {path}: {e}"));
        }
        if meta.is_dir() && entry.directory {
            return std::fs::remove_dir_all(candidate)
                .map_err(|e| format!("cannot delete {path}: {e}"));
        }
        return Err(format!("{path} changed type; select it again"));
    }
    if !target.is_file() {
        return Err(format!("{path} is not a file"));
    }
    std::fs::remove_file(target).map_err(|e| format!("cannot delete {path}: {e}"))
}

/// The refusal of a save over a file that changed since the editor read it (the browser
/// transport says the same); the interface recognises it and asks what to do.
const STALE: &str = "file changed on disk; reload before saving";

/// Saves `text` at `path`. With `expected`, the text the editor last read or saved there, a
/// file that no longer has that text (the chat agent or another program changed it) is not
/// overwritten. Without it the file is written as it is (a new file, or one never read).
#[tauri::command]
fn save_plan(path: String, text: String, expected: Option<String>) -> Result<(), String> {
    if let Some(expected) = expected
        && std::fs::read_to_string(&path).ok().as_deref() != Some(expected.as_str())
    {
        return Err(format!("{path}: {STALE}"));
    }
    // A new flow or shared block may be the first file in its folder.
    if let Some(dir) = Path::new(&path).parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot save {path}: {e}"))?;
    }
    std::fs::write(&path, text).map_err(|e| format!("cannot save {path}: {e}"))
}

/// What a HAR recording contains: requests per host, uploads, recorder markers.
#[tauri::command(async)]
fn har_analyze(path: String) -> Result<bt_import::har::Analysis, String> {
    let json = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
    Ok(bt_import::har::analyze(&bt_import::har::parse(&json)?))
}

#[derive(Serialize)]
struct Imported {
    /// The new project's `breaktest.config.ts`.
    path: String,
    requests: usize,
    transactions: usize,
    notes: Vec<String>,
}

// The synchronous converters run on worker threads. Keep the parsed import in place
// while Studio asks for a choice, including for documents fetched from a URL.
static STUDIO: std::sync::OnceLock<AppHandle> = std::sync::OnceLock::new();

fn ask_traceparent() -> bt_import::Traceparent {
    use bt_import::Traceparent;
    use tauri::Listener;
    let Some(app) = STUDIO.get() else {
        return Traceparent::Cancel;
    };
    let reply = format!("trace-choice-{}", uuid::Uuid::new_v4());
    let (send, receive) = std::sync::mpsc::channel();
    let listener = app.once(reply.clone(), move |event| {
        let choice = match serde_json::from_str::<String>(event.payload()).as_deref() {
            Ok("generate") => Traceparent::Generate,
            Ok("remove") => Traceparent::Remove,
            Ok("recorded") => Traceparent::Recorded,
            _ => Traceparent::Cancel,
        };
        let _ = send.send(choice);
    });
    if app.emit_to("main", "traceparent-detected", &reply).is_ok()
        && let Ok(choice) = receive.recv_timeout(std::time::Duration::from_secs(600))
    {
        return choice;
    }
    app.unlisten(listener);
    let _ = app.emit_to("main", "traceparent-expired", reply);
    Traceparent::Cancel
}

/// A recording imported into a new project in `folder` as the flow `flow`.
fn create_project_from(
    source: bt_import::har_project::Source,
    folder: &Path,
    flow: &str,
) -> Result<Imported, String> {
    let imported =
        bt_import::har_project::create_with_traces(source, folder, flow, ask_traceparent)?;
    Ok(Imported {
        path: folder
            .join(bt_plan::typescript::MANIFEST)
            .to_string_lossy()
            .into_owned(),
        requests: imported.requests,
        transactions: imported.transactions,
        notes: imported.notes,
    })
}

/// Converts a HAR recording into a new TypeScript project at `out` (its folder or its
/// `breaktest.config.ts`): the configuration and the flow `flows/<id>.ts`, as an import into an
/// open project lays it out.
#[tauri::command(async)]
fn har_import(
    path: String,
    out: String,
    options: bt_import::har::Options,
) -> Result<Imported, String> {
    let folder = bt_import::har_project::project_folder(Path::new(&out))?;
    let path = Path::new(&path);
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let flow = bt_import::har_project::flow_id_from(&stem);
    create_project_from(
        bt_import::har_project::Source::Har { path, options },
        &folder,
        &flow,
    )
}

/// The correlations proposed for a HAR recording with these options, for review.
#[tauri::command(async)]
fn har_correlations(
    path: String,
    options: bt_import::har::Options,
) -> Result<Vec<bt_import::correlate::Proposal>, String> {
    let json = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
    bt_import::har::proposals(&bt_import::har::parse(&json)?, &options).map_err(|e| e.to_string())
}

/// Converts pasted curl commands into a new TypeScript project at `out` (its folder or its
/// `breaktest.config.ts`), laid out as a HAR import. Files the command names with `@file` are
/// read relative to the project's folder.
#[tauri::command(async)]
fn curl_import(text: String, out: String, name: String) -> Result<Imported, String> {
    let folder = bt_import::har_project::project_folder(Path::new(&out))?;
    let flow = bt_import::har_project::flow_id_from(&name);
    create_project_from(
        bt_import::har_project::Source::Curl {
            text: &text,
            dir: &folder,
            name: &name,
        },
        &folder,
        &flow,
    )
}

/// Import into an existing editor buffer without writing a project or performing a request.
#[tauri::command(async)]
fn curl_requests(text: String, plan: String) -> Result<serde_json::Value, String> {
    use serde_json::{Map, Value, json};
    let parsed = bt_import::curl::parse(
        &text,
        Path::new(&plan).parent().ok_or("Missing project folder")?,
    )?;
    let http = &parsed.har.connection;
    let mut notes = parsed.notes;
    if http.proxy.is_some()
        || !http.auth.is_empty()
        || !http.hosts.is_empty()
        || http.client_certificate.is_some()
    {
        notes.push("Configure the curl authentication, proxy, host mappings or client certificate on the active profile.".into());
    }
    let mut calls = Vec::new();
    for entry in parsed.har.entries {
        let mut options = Map::new();
        let headers: Map<_, _> = entry
            .headers
            .into_iter()
            .map(|(k, v)| (k.to_lowercase(), Value::String(v)))
            .collect();
        if !headers.is_empty() {
            options.insert("headers".into(), headers.into());
        }
        if let Some(post) = entry.post {
            if let Some(text) = post.text {
                options.insert("body".into(), text.into());
            } else if !post.params.is_empty() {
                let mut fields = Map::new();
                let mut files = Vec::new();
                for p in post.params {
                    if let Some(file) = p.source_file {
                        files.push(json!({"name":p.name,"file":file,"filename":p.file_name,"contentType":p.content_type}));
                    } else {
                        fields.insert(p.name, p.value.into());
                    }
                }
                options.insert(
                    "body".into(),
                    json!({"multipart":{"fields":fields,"files":files}}),
                );
            }
        }
        if http.follow_redirects {
            options.insert("followRedirects".into(), true.into());
        }
        if let Some(ms) = http.connect_timeout_ms {
            options.insert("connectTimeout".into(), format!("{ms}ms").into());
        }
        if let Some(ms) = http.response_timeout_ms {
            options.insert("timeout".into(), format!("{ms}ms").into());
        }
        if let Some(version) = &http.version {
            options.insert("version".into(), json!(version));
        }
        calls.push(format!(
            "vu.request({}, {}, {})",
            json!(entry.method),
            json!(entry.url),
            Value::Object(options)
        ));
    }
    if calls.is_empty() {
        return Err("No requests found in the curl commands.".into());
    }
    bt_import::apply_trace_choice(&mut calls, ask_traceparent)?;
    Ok(json!({"calls":calls,"notes":notes}))
}

#[tauri::command]
async fn neoload_results_preview(
    path: String,
    progress: tauri::ipc::Channel<(usize, usize)>,
) -> Result<bt_import::neoload::results::Preview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        bt_import::neoload::results::preview_with_progress(Path::new(&path), |done, total| {
            let _ = progress.send((done, total));
        })
    })
    .await
    .map_err(|e| format!("Could not check the saved runs ({e})"))?
}

#[derive(Serialize)]
struct JmxImported {
    #[serde(skip_serializing_if = "Option::is_none")]
    results: Option<String>,
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    module: Option<PathBuf>,
    /// One line: requests, flows, and what needs review.
    summary: String,
    report: bt_import::Report,
}

type ImportChannel = tauri::ipc::Channel<(&'static str, usize, usize)>;

fn import_notifier(channel: ImportChannel) -> impl Fn(&'static str, usize, usize) {
    move |stage, done, total| {
        let _ = channel.send((stage, done, total));
    }
}

/// Adds a JMeter plan to the supplied project or converts it beside the JMX from the start screen.
///
/// A command that is not `async` runs on the main thread, where the window waits for it and
/// cannot show that the conversion runs: the conversion runs on a thread of its own.
#[tauri::command]
async fn jmx_import(
    path: String,
    manifest: Option<String>,
    results: Option<bool>,
    progress: ImportChannel,
) -> Result<JmxImported, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let notify = import_notifier(progress);
        let observer = bt_import::ImportProgress(&notify);
        let mut imported = if let Some(manifest) = manifest {
            let (module, report) = bt_import::import_typescript_into_with_progress(
                Path::new(&path),
                Path::new(&manifest),
                ask_traceparent,
                observer,
            )?;
            JmxImported {
                results: None,
                path: manifest,
                module: Some(module),
                summary: report.summary(),
                report,
            }
        } else {
            convert_jmx(&path, observer)?
        };
        if results == Some(true) {
            imported.results = Some(
                bt_import::neoload::results::import_with_progress(
                    Path::new(&path),
                    Path::new(&imported.path),
                    |done, total| {
                        notify("Processing saved test runs", done, total);
                    },
                )
                .unwrap_or_else(|e| format!("Could not import results. {e}")),
            );
        }
        Ok(imported)
    })
    .await
    .map_err(|e| format!("the conversion stopped: {e}"))?
}

#[derive(serde::Serialize)]
struct OpenApiImported {
    /// The project's configuration: the open project's as Studio gave it, or the new one's.
    path: String,
    /// The first module of request functions, relative to the project with `/` between its
    /// parts, when they were added to an open project.
    module: Option<String>,
    notes: Vec<String>,
}

/// Imports OpenAPI JSON from a file, URL or pasted text into an existing or new project.
#[tauri::command]
async fn openapi_import(
    path: Option<String>,
    text: Option<String>,
    manifest: Option<String>,
    folder: Option<String>,
    progress: ImportChannel,
) -> Result<OpenApiImported, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use bt_import::openapi::project;
        let notify = import_notifier(progress);
        let observer = bt_import::ImportProgress(&notify);
        let imported = match (path, text) {
            (None, Some(text)) if !text.trim().is_empty() => project::import_pasted_with_progress(
                &text,
                manifest.as_deref().map(Path::new),
                folder.as_deref().map(Path::new),
                ask_traceparent,
                observer,
            )?,
            (Some(path), None) => {
                let source = Path::new(&path);
                if let Some(config) = &manifest {
                    project::import_into_with_progress(
                        source,
                        Path::new(config),
                        ask_traceparent,
                        observer,
                    )?
                } else {
                    let out = if project::url(source).is_some() {
                        let folder = folder.ok_or("Choose a folder for the new project")?;
                        bt_import::free_folder(Path::new(&folder), &project::names(source).1)
                    } else {
                        bt_import::folder_beside(source)
                    };
                    project::import_with_progress(source, &out, ask_traceparent, observer)?
                }
            }
            _ => return Err("Choose an OpenAPI file, enter a URL or paste JSON".into()),
        };
        Ok(OpenApiImported {
            module: manifest
                .as_ref()
                .and_then(|_| imported.modules.first().cloned()),
            path: manifest.unwrap_or_else(|| imported.config.to_string_lossy().into_owned()),
            notes: imported.notes,
        })
    })
    .await
    .map_err(|e| format!("the conversion stopped: {e}"))?
}

fn convert_jmx(path: &str, progress: bt_import::ImportProgress<'_>) -> Result<JmxImported, String> {
    let out = bt_import::folder_beside(Path::new(path));
    let imported = bt_import::import_typescript_with_progress(
        Path::new(path),
        &out,
        ask_traceparent,
        progress,
    )?;
    let config = out.join(bt_plan::typescript::MANIFEST);
    Ok(JmxImported {
        results: None,
        path: config.to_string_lossy().into_owned(),
        module: None,
        summary: imported.report.summary(),
        report: imported.report,
    })
}

/// Packs the project of `plan` into the archive `out` with the engine (`bt pack`); without
/// `include_data` its CSV data files are left out (`--no-data`). With `include_results` its
/// saved runs are packed too, at their place in the project folder (`results/`), so unpacking
/// the archive gives the project with its results. The engine's JSON report is the result
/// (with `results`: the runs packed and those left out), its errors the failure.
#[tauri::command]
async fn export_pack(
    plan: String,
    out: String,
    include_data: bool,
    include_results: Option<bool>,
) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let engine = engine();
        let mut command = Command::new(&engine);
        engine::without_console(&mut command);
        command
            .args(["--format", "json", "pack"])
            .arg(&plan)
            .arg("--output")
            .arg(&out);
        if !include_data {
            command.arg("--no-data");
        }
        // The saved runs stay as they are while the engine reads them.
        let results = bt_results::directory(Path::new(&plan));
        let held = if include_results == Some(true) {
            bt_results::hold(&results)?
        } else {
            None
        };
        let runs = held.as_ref().map(|held| held.runs()).transpose()?;
        if let Some(runs) = &runs {
            for pattern in result_patterns(runs, results.join("index.json").is_file()) {
                command.arg("--include").arg(pattern);
            }
        }
        let output = command
            .output()
            .map_err(|e| format!("cannot start the engine ({}): {e}", engine.display()))?;
        let mut report = pack_report(output.status.success(), &output.stdout, &output.stderr)?;
        if let (Some(runs), Some(report)) = (runs, report.as_object_mut()) {
            report.insert(
                "results".into(),
                serde_json::json!({"runs": runs.saved.len(), "leftOut": runs.writing}),
            );
        }
        Ok(report)
    })
    .await
    .map_err(|e| format!("packing stopped: {e}"))?
}

/// What `bt pack --include` takes to pack saved runs: each run's folder (a run the engine is
/// still writing is not among them) and, with any run, the catalog. The store's locks and
/// staging are hidden files, which `--include` never packs.
fn result_patterns(runs: &bt_results::HeldRuns, catalog: bool) -> Vec<String> {
    let mut patterns: Vec<String> = runs
        .saved
        .iter()
        .map(|id| format!("results/{id}/**"))
        .collect();
    if catalog && !patterns.is_empty() {
        patterns.push("results/index.json".into());
    }
    patterns
}

/// The result of `bt --format json pack`: its report when it packed, else its errors.
fn pack_report(success: bool, stdout: &[u8], stderr: &[u8]) -> Result<serde_json::Value, String> {
    let report = serde_json::from_slice::<serde_json::Value>(stdout).ok();
    if success {
        return report.ok_or_else(|| {
            format!(
                "the engine gave no pack report: {}",
                String::from_utf8_lossy(stderr).trim()
            )
        });
    }
    let errors: Vec<&str> = report
        .as_ref()
        .and_then(|r| r["errors"].as_array())
        .map(|e| e.iter().filter_map(|e| e.as_str()).collect())
        .unwrap_or_default();
    Err(if errors.is_empty() {
        String::from_utf8_lossy(stderr).trim().to_owned()
    } else {
        errors.join("\n")
    })
}

/// The project (or file) given on the command line, if any.
#[tauri::command]
fn initial_path() -> Option<String> {
    std::env::args()
        .skip(1)
        .find(|a| !a.starts_with('-'))
        .and_then(|a| std::fs::canonicalize(a).ok())
        .map(|p| p.to_string_lossy().into_owned())
}

/// File › Open Project…: a project folder or a packed project (`.btz`). macOS's open panel
/// picks either; the Windows and Linux pickers take folders or files, not both, so there the
/// project's configuration (which opens its folder) or a pack is picked.
#[tauri::command]
async fn pick_project(
    window: tauri::WebviewWindow,
    default_path: Option<String>,
) -> Option<String> {
    let mut dialog = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Open Project");
    if let Some(path) = default_path.filter(|path| !path.is_empty()) {
        dialog = dialog.set_directory(path);
    }
    #[cfg(target_os = "macos")]
    let picked = dialog
        .add_filter("Projects and packs", &["btz"])
        .pick_file_or_folder()
        .await;
    #[cfg(not(target_os = "macos"))]
    let picked = dialog
        .add_filter("Projects and packs", &["config.ts", "config.js", "btz"])
        .pick_file()
        .await;
    picked.map(|file| file.path().to_string_lossy().into_owned())
}

/// On an explicit desktop restart, transfer editor buffers from the still-running window.
#[tauri::command]
fn initial_editor() -> Result<Option<serde_json::Value>, String> {
    if !std::env::args().any(|arg| arg == "--resume-editor") {
        return Ok(None);
    }
    let path = PathBuf::from(initial_path().ok_or("Missing project to resume")?);
    Ok(bridge::running_snapshot(&path)?.map(
        |s| serde_json::json!({"file":s["file"],"text":s["text"],"dirtyFiles":s["dirtyFiles"]}),
    ))
}

/// Lets the interface write to this program's error output: start-up progress and failures
/// that would otherwise only show as a blank window.
#[tauri::command]
fn note(message: String) {
    eprintln!("[interface] {message}");
}

#[derive(Default)]
struct Running(Mutex<Option<ActiveEngine>>);

struct ActiveEngine {
    child: Child,
    validate: bool,
    /// The child only follows a run that another process started (`follow_run`).
    follows: bool,
    /// The process has ended; Studio may still be recovering its results.
    exited: bool,
}

/// Finds the engine: `BT_BIN`, next to this program, in the Cargo target directory it was
/// built into (`engine::find`), or on the PATH.
pub(crate) fn engine() -> PathBuf {
    if let Ok(path) = std::env::var("BT_BIN") {
        return PathBuf::from(path);
    }
    let name = if cfg!(windows) { "bt.exe" } else { "bt" };
    if let Ok(exe) = std::env::current_exe()
        && let Some(path) = engine::find(&exe, name, Path::is_file)
    {
        return path;
    }
    engine::on_path(name).unwrap_or_else(|| PathBuf::from(name))
}

/// Sends an event of Studio's own engine to the interface, and keeps it for one that reloads.
fn emit_event(app: &AppHandle, mut event: serde_json::Value) {
    app.state::<run_journal::Journals>().local.event(&mut event);
    let _ = app.emit("bt-event", event);
}

fn emit_log(app: &AppHandle, line: String) {
    let line = app.state::<run_journal::Journals>().local.line(line);
    let _ = app.emit("bt-log", line);
}

#[tauri::command]
fn start(
    app: AppHandle,
    running: State<Running>,
    journals: State<run_journal::Journals>,
    path: String,
    test: Option<String>,
    validate: bool,
    on_error: Option<String>,
    think_time: Option<bool>,
    flow: Option<String>,
    profile: Option<String>,
    parallel: Option<bool>,
    proxy: Option<String>,
    run_name: Option<String>,
    description: Option<String>,
    headed: Option<bool>,
    viewport: Option<String>,
    filmstrip: Option<bool>,
    network: Option<String>,
) -> Result<(), String> {
    let mut slot = running.0.lock().unwrap();
    if slot.is_some() {
        return Err("a run is already in progress or draining results".into());
    }
    let engine = engine();
    let mut command = Command::new(&engine);
    engine::without_console(&mut command);
    if let Some(proxy) = proxy {
        command.env("BT_STUDIO_PROXY", proxy);
    }
    command
        .env("BT_CONTROLLER_PID", std::process::id().to_string())
        .env("BT_STUDIO_INFO_LOG", "1")
        .env("BT_STUDIO_RUN_DETAILS", "1");
    // Browser flows need Node, which Studio opened from Finder does not have on its PATH.
    agents::offer_node(&mut command);
    command
        .arg(if validate { "validate" } else { "run" })
        .arg(&path)
        .arg("--control");
    command.arg("--events");
    if !validate {
        // Studio history and raw sample queries use the open project's database.
        command
            .env_remove("BT_DB_URL")
            .env_remove("BT_DB_RUN_ID")
            .env_remove("BT_DB_TOKEN")
            .env_remove("BREAKTEST_DB_ADMIN_TOKEN");
        if let Some(name) = &run_name {
            command.arg(format!("--run-name={name}"));
        }
        if let Some(notes) = &description {
            command.arg(format!("--description={notes}"));
        }
    }
    if validate {
        // The values of the secrets the flows read, for "Save as HTTP flow" to replace: Studio
        // reads them from this pipe and keeps them in memory only.
        command.arg("--secret-inputs");
        if let Some(profile) = profile.filter(|id| !id.is_empty()) {
            command.arg(format!("--profile={profile}"));
        }
        if let Some(flow) = flow {
            command.args(["--flow", &flow]);
        }
        if parallel == Some(true) {
            command.arg("--parallel");
        }
    }
    if let Some(test) = &test {
        command.args(["--test", test]);
    }
    if let Some(policy) = on_error {
        command.args(["--on-error", &policy]);
    }
    if validate && think_time == Some(true) {
        command.arg("--think-time");
    }
    if validate && headed == Some(true) {
        command.arg("--headed");
    }
    // The validation toolbar's resolution: for this run only, never a load run's.
    if validate && let Some(size) = viewport.filter(|size| !size.is_empty()) {
        command.arg(format!("--viewport={size}"));
    }
    // The validation toolbar's network throttling: for this run only, as the resolution.
    if validate && let Some(network) = network.filter(|network| !network.is_empty()) {
        command.arg(format!("--network={network}"));
    }
    if validate && filmstrip == Some(true) {
        command.arg("--filmstrip");
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot start the engine ({}): {e}", engine.display()))?;
    let stdout = child.stdout.take().expect("stdout");
    let stderr = child.stderr.take().expect("stderr");
    // Held until the engine's output closes: a hidden Studio must not slow the engine down.
    let activity = app_nap::Activity::begin(if validate {
        "Validating flows"
    } else {
        "Running a load test"
    });
    if !validate {
        // An interface that reloads during the run finds it again (`run_attach`).
        let test = test.as_deref().unwrap_or_default();
        journals.local.begin(
            &path,
            test,
            run_name.as_deref().unwrap_or(test),
            description.as_deref().unwrap_or_default(),
        );
    }
    emit_event(
        &app,
        serde_json::json!({"type": "engine", "path": engine, "pid": child.id()}),
    );
    *slot = Some(ActiveEngine {
        child,
        validate,
        follows: false,
        exited: false,
    });
    drop(slot);
    watch(app, stdout, stderr, activity, path, None);
    Ok(())
}

/// Follows a load run that another process started: a Studio that has closed or crashed since,
/// another window, or `bt run`. It then is this Studio's run, with its history (`run_attach`),
/// events and controls.
#[tauri::command]
async fn follow_run(app: AppHandle, path: String, id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Running>();
        let mut slot = state.0.lock().unwrap();
        if slot.is_some() {
            return Err("another test is running in this window".to_owned());
        }
        let engine = engine();
        let mut command = Command::new(&engine);
        engine::without_console(&mut command);
        let mut child = command
            .args(["control", "follow", &id])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot start the engine ({}): {e}", engine.display()))?;
        let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));
        let mut stderr = child.stderr.take().expect("stderr");
        // The run so far comes first, or the reason there is none.
        let mut first = String::new();
        let read = stdout.read_line(&mut first);
        let attached = read.map_err(|e| e.to_string()).and_then(|_| {
            let mut message: serde_json::Value =
                serde_json::from_str(&first).map_err(|e| e.to_string())?;
            let run = message["run"].take();
            app.state::<run_journal::Journals>().local.adopt(run, &path)
        });
        if let Err(error) = attached {
            let _ = child.kill();
            let mut said = String::new();
            let _ = std::io::Read::read_to_string(&mut stderr, &mut said);
            let _ = child.wait();
            let said = said.trim();
            return Err(if said.is_empty() { error } else { said.into() });
        }
        *slot = Some(ActiveEngine {
            child,
            validate: false,
            follows: true,
            exited: false,
        });
        drop(slot);
        let created = app.state::<run_journal::Journals>().local.unsaved();
        let activity = app_nap::Activity::begin("Following a load test");
        watch(app.clone(), stdout, stderr, activity, path, created);
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Passes what the engine writes on to the interface until it ends. `created_run` is the stored
/// run whose results are not saved yet.
fn watch(
    app: AppHandle,
    stdout: impl std::io::Read + Send + 'static,
    stderr: std::process::ChildStderr,
    activity: app_nap::Activity,
    path: String,
    mut created_run: Option<String>,
) {
    let logs = app.clone();
    let log_thread = std::thread::spawn(move || {
        let mut limit = log_limit::LogLimit::new(std::time::Instant::now());
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            let (skipped, show) = limit.line(std::time::Instant::now());
            if let Some(note) = skipped {
                emit_log(&logs, note);
            }
            if show {
                emit_log(&logs, line);
            }
        }
        if let Some(note) = limit.end() {
            emit_log(&logs, note);
        }
    });
    let events = app;
    std::thread::spawn(move || {
        // Diagnostics become log lines in the window: the same limit as the log's.
        let mut diagnostics = log_limit::LogLimit::new(std::time::Instant::now());
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(event) = serde_json::from_str::<serde_json::Value>(&line) {
                match event["type"].as_str() {
                    Some("runCreated") => created_run = event["id"].as_str().map(str::to_owned),
                    Some("savedRun") => created_run = None,
                    Some("diagnostic") => {
                        let (skipped, show) = diagnostics.line(std::time::Instant::now());
                        if let Some(note) = skipped {
                            emit_log(&events, note);
                        }
                        if !show {
                            continue;
                        }
                    }
                    _ => (),
                }
                emit_event(&events, event);
            }
        }
        if let Some(note) = diagnostics.end() {
            emit_log(&events, note);
        }
        // Standard output closing means the engine is done.
        let _ = log_thread.join();
        drop(activity);
        let state = events.state::<Running>();
        let mut follows = false;
        let code = state.0.lock().unwrap().as_mut().and_then(|active| {
            follows = active.follows;
            let status = active.child.wait().ok();
            // Control commands must not write to the ended process while results recover.
            active.exited = true;
            active.child.stdin = None;
            status?.code()
        });
        if let Some(id) = created_run {
            emit_log(
                &events,
                "Engine exited; finalizing its saved results…".into(),
            );
            let root = bt_results::directory(Path::new(&path));
            let mut recovered = bt_results::recover(&root, &id);
            // A followed run's process can still be ending when its connection closes.
            for _ in 0..10 {
                if !follows || recovered.is_ok() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
                recovered = bt_results::recover(&root, &id);
            }
            match recovered {
                Ok(run) => {
                    emit_event(
                        &events,
                        serde_json::json!({"type":"savedRun","id":id,"startMs":run.started_ms()}),
                    );
                }
                Err(error) => {
                    emit_log(&events, format!("Cannot finalize local results: {error}"));
                }
            }
        }
        // Keep the slot occupied until recovery has published this run's results.
        let mut slot = state.0.lock().unwrap();
        *slot = None;
        events.state::<run_journal::Journals>().local.end();
        let _ = events.emit("bt-exit", code);
    });
}

#[tauri::command]
fn open_recorder_store(store: String) -> Result<(), String> {
    let stores: std::collections::HashMap<String, String> =
        serde_json::from_str(include_str!("../../src/lib/recorder-stores.json"))
            .map_err(|e| e.to_string())?;
    let url = stores.get(&store).ok_or("Unknown recorder store")?;
    open_external(std::ffi::OsStr::new(url))
}

fn open_external(target: &std::ffi::OsStr) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut c = Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = Command::new("xdg-open");
    let mut child = command.arg(target).spawn().map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn result_size(path: &Path) -> Option<u64> {
    let meta = path.symlink_metadata().ok()?;
    if meta.is_symlink() {
        return Some(0);
    }
    if meta.is_file() {
        return Some(meta.len());
    }
    std::fs::read_dir(path).ok()?.try_fold(0u64, |size, entry| {
        size.checked_add(result_size(&entry.ok()?.path())?)
    })
}

/// The saved runs of the project at `path` (its results directory), or what Studio's results
/// view reads of one of them: its dashboard, the samples of one `series`, or the statistics or
/// chart of a time `range`.
#[tauri::command]
async fn result_history(
    path: String,
    sizes: Option<bool>,
    record: Option<bool>,
    log_offset: Option<u64>,
    id: Option<String>,
    series: Option<bt_results::Series>,
    range: Option<[f64; 2]>,
    chart_width: Option<f64>,
    errors: Option<bool>,
    types: Option<Vec<String>>,
    screenshot: Option<String>,
    at_us: Option<i64>,
) -> Result<tauri::ipc::Response, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = bt_results::directory(Path::new(&path));
        // The screenshot a failed browser transaction's error names.
        if let (Some(id), Some(hash), Some(at)) = (id.as_deref(), screenshot.as_deref(), at_us) {
            return Ok(tauri::ipc::Response::new(json(&bt_results::screenshot(
                &root, id, hash, at,
            )?)?));
        }
        if let (Some(offset), Some(id)) = (log_offset, id.as_deref()) {
            return Ok(tauri::ipc::Response::new(json(&bt_results::log_page(
                &root, id, offset,
            )?)?));
        }
        let text = match (id, series, range, chart_width) {
            (Some(id), ..) if record == Some(true) => json(&bt_results::recover(&root, &id)?)?,
            // Only reads: tells a run being written from one whose process ended.
            (Some(id), ..) if record == Some(false) => json(&bt_results::record(&root, &id)?)?,
            (None, ..) if sizes == Some(true) => {
                let mut rows = Vec::new();
                for record in bt_results::list(&root)? {
                    let bytes = result_size(&root.join(record.id()));
                    let mut row = serde_json::to_value(record).map_err(|e| e.to_string())?;
                    row["sizeBytes"] = bytes.into();
                    rows.push(row);
                }
                json(&rows)?
            }
            (None, ..) => json(&bt_results::list(&root)?)?,
            // The samples of a series travel as bytes (`Scatter::to_bytes`), an ArrayBuffer to
            // the page: a tenth of their JSON, with nothing to parse.
            (Some(id), Some(series), range, _) => {
                return Ok(tauri::ipc::Response::new(
                    bt_results::scatter(&root, &id, &series, range)?.to_bytes(),
                ));
            }
            (Some(id), None, Some(range), Some(width)) => {
                json(&bt_results::chart_window(&root, &id, range, width)?)?
            }
            (Some(id), None, Some(range), None) if errors == Some(true) => json(
                &bt_results::window_errors(&root, &id, range, &types.unwrap_or_default())?,
            )?,
            (Some(id), None, Some(range), None) => {
                json(&bt_results::window_statistics(&root, &id, range)?)?
            }
            (Some(id), None, None, _) => {
                // The run is shown: open it now for the zooms, errors and samples that follow,
                // which otherwise wait for it the first time (the dashboard is cached apart).
                let (dir, run) = (root.clone(), id.clone());
                std::thread::spawn(move || {
                    let _ = bt_results::prepare(&dir, &run);
                });
                bt_results::dashboard(&root, &id)?
                    .into_json()
                    .get()
                    .to_owned()
            }
        };
        Ok(tauri::ipc::Response::new(text))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A result as JSON text, which the window receives as it is.
fn json(value: &impl Serialize) -> Result<String, String> {
    serde_json::to_string(value).map_err(|e| e.to_string())
}

#[tauri::command]
fn result_library(app: AppHandle) -> Result<String, String> {
    let dir = app
        .path()
        .app_local_data_dir()
        .map_err(|e| e.to_string())?
        .join("imported");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.to_string_lossy().into_owned())
}

/// Exports the saved run `id`, or the runs `ids` into one archive, of the project at `path`
/// to `file`; with neither imports every run of `file` into its results. Gives the imported
/// runs' records (none for an export).
#[tauri::command]
async fn transfer_result(
    path: String,
    file: String,
    id: Option<String>,
    ids: Option<Vec<String>>,
) -> Result<Vec<bt_results::RunRecord>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = bt_results::directory(Path::new(&path));
        let file = Path::new(&file);
        Ok(match (ids, id) {
            (Some(ids), _) => {
                bt_results::export_many(&root, &ids, file)?;
                vec![]
            }
            (None, Some(id)) => {
                bt_results::export(&root, &id, file)?;
                vec![]
            }
            (None, None) => bt_results::import_all(&root, file)?,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Renames, trims, clears or deletes saved runs of the project at `path`.
#[tauri::command]
async fn edit_result(path: String, edit: bt_results::Edit) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        Ok(bt_results::edit(
            &bt_results::directory(Path::new(&path)),
            edit,
        )?)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn result_summary(path: String, id: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        Ok(bt_results::summary_markdown(
            &bt_results::directory(Path::new(&path)),
            &id,
        )?)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The graph annotations of the saved run `id` of the project at `path`.
#[tauri::command]
async fn result_annotations(path: String, id: String) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        Ok(bt_results::annotations(
            &bt_results::directory(Path::new(&path)),
            &id,
        )?)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn error_range(
    running: State<Running>,
    range: Option<[i64; 2]>,
    types: Option<Vec<String>>,
) -> Result<(), String> {
    if let Some(engine) = running.0.lock().unwrap().as_mut()
        && let Some(stdin) = &mut engine.child.stdin
    {
        writeln!(
            stdin,
            "{}",
            serde_json::json!({"errorRange":range,"errorTypes":types.unwrap_or_default()})
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn scatter(
    running: State<Running>,
    series: Option<(String, String, Option<String>)>,
) -> Result<(), String> {
    if let Some(engine) = running.0.lock().unwrap().as_mut()
        && let Some(stdin) = &mut engine.child.stdin
    {
        writeln!(stdin, "{}", serde_json::json!({"scatter":series})).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Controls the active engine. It acknowledges the change with `paused` or `resumed`.
#[tauri::command]
fn validation_pause(running: State<Running>, paused: bool) -> Result<(), String> {
    if let Some(active) = running.0.lock().unwrap().as_mut()
        && !active.exited
        && let Some(stdin) = &mut active.child.stdin
    {
        stdin
            .write_all(if paused { b"pause\n" } else { b"resume\n" })
            .and_then(|_| stdin.flush())
            .map_err(|e| format!("cannot update pause state: {e}"))?;
    }
    Ok(())
}

#[tauri::command]
fn stop(
    app: AppHandle,
    running: State<Running>,
    journals: State<run_journal::Journals>,
    force: Option<bool>,
) -> Result<(), String> {
    if let Some(active) = running.0.lock().unwrap().as_mut() {
        if active.exited {
            // Nothing is left to stop; the slot frees once its results are published.
            return Ok(());
        }
        let child = &mut active.child;
        if force == Some(true) {
            match &mut child.stdin {
                // Ending the child would only end the following.
                Some(stdin) if active.follows => {
                    stdin.write_all(b"kill\n").and_then(|_| stdin.flush())
                }
                _ => child.kill(),
            }
            .map_err(|e| format!("cannot force stop engine: {e}"))?;
            journals
                .local
                .event(&mut serde_json::json!({"type":"stopping","force":true}));
            return Ok(());
        }
        let stdin = child
            .stdin
            .as_mut()
            .ok_or("engine control pipe is unavailable")?;
        stdin
            .write_all(b"stop\n")
            .and_then(|_| stdin.flush())
            .map_err(|e| format!("cannot stop engine: {e}"))?;
        // The engine acknowledges only a stop from outside Studio.
        journals
            .local
            .event(&mut serde_json::json!({"type":"stopping"}));
        if active.validate {
            let pid = child.id();
            // Normally the engine cancels within one poll and flushes results. A synchronous
            // script can block its runtime; never let that make Studio's Stop ineffective.
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(200));
                let state = app.state::<Running>();
                if let Some(active) = state.0.lock().unwrap().as_mut()
                    && active.validate
                    && active.child.id() == pid
                {
                    let _ = active.child.kill();
                }
            });
        }
    }
    Ok(())
}

/// Start with an empty command line so the new Studio opens on its start screen.
fn new_studio_window() {
    std::thread::spawn(|| {
        let launched = std::env::current_exe().and_then(|exe| Command::new(exe).spawn());
        match launched {
            Ok(mut child) => {
                let _ = child.wait();
            }
            Err(error) => {
                rfd::MessageDialog::new()
                    .set_title("Cannot open a new Studio window")
                    .set_description(error.to_string())
                    .set_level(rfd::MessageLevel::Error)
                    .show();
            }
        }
    });
}

fn main() {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if let Err(error) = file_limit::raise() {
        eprintln!("Warning: cannot raise Studio's open-file limit: {error}");
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Running::default())
        .manage(run_journal::Journals::default())
        .manage(cloud::Cloud::default())
        .manage(generators::Controller::default())
        .manage(record::Recorder::default())
        .manage(bridge::Bridge::default())
        .manage(menu::MenuState::default())
        .manage(validation_window::Closing::default())
        .manage(check::Checker::default())
        .manage(browser_support::Support::default())
        .manage(updater::Updater::default())
        .manage(report::Saved::default())
        .setup(|app| {
            let _ = STUDIO.set(app.handle().clone());
            app.state::<bridge::Bridge>()
                .start(app.handle().clone())
                .map_err(std::io::Error::other)?;
            menu::install(app.handle())?;
            validation_window::install(app.handle());
            agents::find_node_soon();
            // The first check of a project asks the engine's check server. Start it while
            // Studio opens, without blocking the UI: a newly built bt can take over a second
            // to launch on macOS.
            let checker = app.state::<check::Checker>().inner().clone();
            let _ = tauri::async_runtime::spawn_blocking(move || checker.warm(&engine()));
            Ok(())
        })
        .on_page_load(|webview, payload| {
            eprintln!(
                "[page] {:?} {}",
                payload.event(),
                webview.url().map(|u| u.to_string()).unwrap_or_default()
            )
        })
        .invoke_handler(tauri::generate_handler![
            cloud::cloud_close,
            cloud::cloud_documentation,
            cloud::cloud_setup,
            cloud::cloud_profiles,
            cloud::cloud_test_connection,
            cloud::cloud_groups,
            cloud::cloud_group,
            cloud::cloud_launch,
            cloud::cloud_connect,
            cloud::cloud_terminate,
            generators::generator_command,
            generators::generator_settings,
            bridge::bridge_publish,
            bridge::bridge_action_done,
            bridge::chat::agent_list,
            bridge::chat::agent_send,
            bridge::chat::agent_follow_up,
            bridge::chat::agent_file_review,
            bridge::chat::agent_undo,
            bridge::chat::agent_chat_state,
            bridge::chat::agent_chats,
            bridge::chat::agent_chat_new,
            bridge::chat::agent_chat_close,
            bridge::chat::agent_chat_reopen,
            bridge::chat::agent_chat_activate,
            bridge::chat::agent_chat_rename,
            bridge::chat::agent_chat_agent,
            bridge::chat::agent_stop,
            bridge::chat::agent_permission,
            bridge::chat::agent_permissions_load,
            bridge::chat::agent_permissions_save,
            chat_models::chat_models,
            configuration_check,
            browser_pattern_check,
            sampler_match_count,
            browser_support::browser_status,
            browser_support::browser_install,
            browser_support::browser_install_cancel,
            updater::update_check,
            updater::update_install,
            updater::update_install_cancel,
            updater::update_open_page,
            updater::update_reported,
            read_file,
            file_head::read_file_head,
            create_project,
            list_files,
            enable_editor_support,
            add_project_entry,
            delete_file,
            project_files::create_project_file,
            project_files::rename_project_entry,
            project_files::prune_project_folder,
            save_plan,
            initial_path,
            pick_project,
            initial_editor,
            start,
            stop,
            validation_pause,
            run_journal::run_attach,
            follow_run,
            validation_har::validation_har,
            validation_har::validation_har_discard,
            result_history,
            monitoring::monitoring_read,
            monitoring::monitoring_servers,
            monitoring::monitoring_limits,
            monitoring::monitoring_import_perfmon,
            monitoring::monitoring_settings,
            monitoring::monitoring_setup,
            error_range,
            result_library,
            transfer_result,
            report::export_report,
            report::open_report,
            edit_result,
            result_summary,
            result_annotations,
            scatter,
            open_recorder_store,
            note,
            har_analyze,
            har_import,
            curl_import,
            curl_requests,
            har_correlations,
            recorder_settings::recorder_settings_load,
            recorder_settings::recorder_settings_save,
            record::record_prepare_certificate,
            record::record_interfaces,
            record::record_start,
            record::record_open_certificate,
            record::record_mark,
            record::record_status,
            record::record_request_detail,
            record::record_stop,
            record::record_cancel,
            neoload_results_preview,
            jmx_import,
            openapi_import,
            k6_import,
            playwright_import,
            export_pack,
            save_as::save_as_target,
            save_as::save_as,
            pack_open::pack_unpack_target,
            pack_open::pack_unpack,
            pack_open::pack_import,
            translate::translate_script,
            har_project::har_import_project,
            recorded::recorded_read,
            recorded::recorded_status,
            recorded::recorded_clean,
            rules::rules_load,
            rules::rules_save,
            rules::rules_test,
            rules::rules_files,
            menu::menu_recent,
            menu::menu_state,
            menu::open_help_link,
            chat_window::chat_window,
            chat_window::chat_window_close,
            validation_window::validation_window,
            validation_window::validation_window_title,
            validation_window::validation_window_close,
            validation_window::focus_main
        ])
        .build(tauri::generate_context!())
        .expect("the Studio could not start")
        .run(|app, event| {
            // A Dock click also sends Reopen. Let macOS activate visible windows and
            // restore the editor ourselves when all windows are hidden or minimized.
            #[cfg(target_os = "macos")]
            if matches!(
                event,
                tauri::RunEvent::Reopen {
                    has_visible_windows: false,
                    ..
                }
            ) {
                validation_window::focus_main(app.clone());
            }
            if matches!(event, tauri::RunEvent::ExitRequested { .. }) {
                validation_window::closing(app);
            }
            if matches!(event, tauri::RunEvent::Exit) {
                app.state::<cloud::Cloud>().cleanup();
                app.state::<bridge::Bridge>().cleanup();
            }
        });
}

#[cfg(test)]
mod browser_pattern_tests {
    use super::browser_pattern_check;

    /// The same answers as `bt check`: its own table of malformed patterns, and good ones.
    #[test]
    fn patterns_are_checked_as_bt_check_reads_them() {
        let table: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../crates/bt-plan/tests/url-patterns.json"
        ))
        .unwrap();
        for case in table["malformed"].as_array().unwrap() {
            let pattern = case["pattern"].as_str().unwrap();
            let [answer] = browser_pattern_check(vec![pattern.into()])
                .try_into()
                .unwrap();
            let message = answer.unwrap_or_else(|| panic!("`{pattern}` passed"));
            assert!(
                message.contains(case["says"].as_str().unwrap()),
                "{pattern}: {message}"
            );
        }
        let good: Vec<String> = table["matches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|case| case["pattern"].as_str().unwrap().to_owned())
            .collect();
        assert!(browser_pattern_check(good).iter().all(Option::is_none));
    }
}

#[cfg(test)]
mod version_tests {
    /// The product version is written in three places: the workspace's Cargo.toml (bt, Studio's
    /// executable and the installers' default), Studio's package.json and tauri.conf.json (the
    /// bundle Tauri builds). They must say the same.
    #[test]
    fn cargo_package_json_and_tauri_conf_agree_on_the_version() {
        let version = |text: &str| -> String {
            let json: serde_json::Value = serde_json::from_str(text).unwrap();
            json["version"].as_str().unwrap().to_owned()
        };
        let workspace = env!("CARGO_PKG_VERSION");
        assert_eq!(
            version(include_str!("../../package.json")),
            workspace,
            "apps/studio/package.json and the workspace Cargo.toml disagree"
        );
        assert_eq!(
            version(include_str!("../tauri.conf.json")),
            workspace,
            "apps/studio/src-tauri/tauri.conf.json and the workspace Cargo.toml disagree"
        );
    }

    /// A release is built with `--version`, which reaches the executables only through
    /// `BT_RELEASE_VERSION` (bt_plan::VERSION): without it Studio would compare the workspace
    /// version with the site's and offer its own release again. Each build script sets it and
    /// checks what the built bt says.
    #[test]
    fn the_installer_builds_give_the_release_version_to_cargo() {
        let sh = r#"export BT_RELEASE_VERSION="$VERSION""#;
        for (script, text, set, build, check) in [
            (
                "tools/installer/build-macos.sh",
                include_str!("../../../../tools/installer/build-macos.sh"),
                sh,
                "cargo build",
                r#""bt $VERSION""#,
            ),
            (
                "tools/installer/linux/build-in-container.sh",
                include_str!("../../../../tools/installer/linux/build-in-container.sh"),
                sh,
                "cargo build",
                r#""bt $VERSION""#,
            ),
            (
                "tools/installer/build-windows.ps1",
                include_str!("../../../../tools/installer/build-windows.ps1"),
                "$env:BT_RELEASE_VERSION = $Version",
                "'cargo' @('build'",
                r#""bt $Version""#,
            ),
        ] {
            let at = |what: &str| {
                text.find(what)
                    .unwrap_or_else(|| panic!("{script} has no `{what}`"))
            };
            assert!(
                at(set) < at(build),
                "{script} sets BT_RELEASE_VERSION after it builds"
            );
            at(check);
        }
    }
}

#[cfg(test)]
mod script_file_tests {
    use super::*;
    #[test]
    fn a_save_over_a_file_changed_on_disk_is_refused() {
        let dir = bt_test_support::TestDir::new("save-plan");
        let path = dir.join("flows/a.ts").to_string_lossy().into_owned();
        // A new file, in a folder that does not exist yet.
        save_plan(path.clone(), "one".into(), None).unwrap();
        save_plan(path.clone(), "two".into(), Some("one".into())).unwrap();
        // The agent changed it after the editor saved "two".
        std::fs::write(&path, "agent").unwrap();
        let error = save_plan(path.clone(), "mine".into(), Some("two".into())).unwrap_err();
        assert!(error.ends_with(STALE), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "agent");
        // Deleted on disk: also not what the editor read.
        std::fs::remove_file(&path).unwrap();
        assert!(save_plan(path.clone(), "mine".into(), Some("two".into())).is_err());
        assert!(!Path::new(&path).exists());
        // Once the editor has read the new text, its save goes through.
        std::fs::write(&path, "agent").unwrap();
        save_plan(path.clone(), "mine".into(), Some("agent".into())).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
    }
}

#[cfg(test)]
mod pack_tests {
    use super::*;

    #[test]
    fn saved_runs_are_packed_by_folder_with_the_catalog() {
        let runs = |saved: &[&str]| bt_results::HeldRuns {
            saved: saved.iter().map(|id| (*id).to_owned()).collect(),
            writing: vec!["live".into()],
        };
        assert_eq!(
            result_patterns(&runs(&["a-1", "b_2"]), true),
            ["results/a-1/**", "results/b_2/**", "results/index.json"]
        );
        assert_eq!(result_patterns(&runs(&["a-1"]), false), ["results/a-1/**"]);
        // Without a run to pack there is nothing to include: no pattern that matches no file.
        assert!(result_patterns(&runs(&[]), true).is_empty());
    }

    #[test]
    fn the_pack_report_is_the_result_and_its_errors_the_failure() {
        let packed = pack_report(
            true,
            br#"{"output":"/p/shop.btz","files":[],"external":["data/users.csv"]}"#,
            b"",
        )
        .unwrap();
        assert_eq!(packed["external"][0], "data/users.csv");
        assert_eq!(
            pack_report(false, br#"{"errors":["one","two"],"warnings":[]}"#, b"").unwrap_err(),
            "one\ntwo"
        );
        assert_eq!(
            pack_report(false, b"", b"error: unexpected argument\n").unwrap_err(),
            "error: unexpected argument"
        );
        assert!(
            pack_report(true, b"", b"boom")
                .unwrap_err()
                .contains("boom")
        );
    }
}

#[cfg(test)]
mod jmx_tests {
    use super::*;
    #[test]
    fn opening_a_jmx_converts_it_beside_itself_and_opens_the_plan() {
        let dir = bt_test_support::TestDir::new("studio-jmx");
        let fixtures =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../crates/bt-import/tests/fixtures");
        let source = dir.join("shop.jmx");
        std::fs::copy(fixtures.join("assertions.jmx"), &source).unwrap();
        let imported = convert_jmx(
            &source.to_string_lossy(),
            bt_import::ImportProgress(&|_, _, _| {}),
        )
        .unwrap();
        assert_eq!(
            Path::new(&imported.path),
            dir.join("shop-plan/breaktest.config.ts")
        );
        assert!(
            imported.summary.contains("requests"),
            "{}",
            imported.summary
        );
        assert!(!imported.report.review.is_empty());
        // A TypeScript project: the code is accepted without running it.
        let text = read_file(imported.path.clone()).unwrap();
        assert!(text.contains("defineProject"), "{text}");
        assert!(bt_plan::typescript::prepare(Path::new(&imported.path)).is_ok());
        assert!(dir.join("shop-plan/import-report.json").is_file());
        // A second open makes a second folder; the first, maybe edited, is left alone.
        assert!(
            Path::new(
                &convert_jmx(
                    &source.to_string_lossy(),
                    bt_import::ImportProgress(&|_, _, _| {})
                )
                .unwrap()
                .path
            )
            .ends_with("shop-plan-2/breaktest.config.ts")
        );
        // The command, which converts on a thread of its own. What TypeScript cannot say as the
        // JMX did (a script, a disabled sampler) is marked in the project, not refused.
        let classic = dir.join("classic.jmx");
        std::fs::copy(fixtures.join("classic.jmx"), &classic).unwrap();
        std::fs::copy(fixtures.join("customers.csv"), dir.join("customers.csv")).unwrap();
        let imported = tauri::async_runtime::block_on(jmx_import(
            classic.to_string_lossy().into_owned(),
            None,
            None,
            tauri::ipc::Channel::new(|_| Ok(())),
        ))
        .unwrap();
        // Each flow a module of its own; the report says which file holds each marker.
        let marked = imported
            .report
            .manual
            .iter()
            .find_map(|note| note.file.clone())
            .expect("a marker's file");
        let project = Path::new(&imported.path).parent().unwrap();
        assert!(
            read_file(project.join(&marked).to_string_lossy().into_owned())
                .unwrap()
                .contains("(bt import)"),
            "{marked}"
        );
        assert!(!imported.report.manual.is_empty());
        // A JMX it cannot convert gives the error the window shows, and no folder.
        let included = dir.join("included.jmx");
        std::fs::copy(fixtures.join("included.jmx"), &included).unwrap();
        let error = tauri::async_runtime::block_on(jmx_import(
            included.to_string_lossy().into_owned(),
            None,
            None,
            tauri::ipc::Channel::new(|_| Ok(())),
        ))
        .err()
        .unwrap();
        assert!(error.contains("has no enabled thread group"), "{error}");
        assert!(!dir.join("included-plan").exists());
    }
}

#[cfg(test)]
mod project_tests {
    use super::*;
    #[test]
    fn explorer_creates_directories_and_imports_binary_files_without_overwriting() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path().to_string_lossy().into_owned();
        let source = project.path().join("original.bin");
        std::fs::write(&source, [0xff, 0, 1]).unwrap();
        add_project_entry(root.clone(), String::new(), "nested".into(), None).unwrap();
        let copy = || {
            add_project_entry(
                root.clone(),
                "nested".into(),
                "copy.bin".into(),
                Some(source.to_string_lossy().into_owned()),
            )
        };
        copy().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let copied = project.path().join("nested/copy.bin").metadata().unwrap();
            assert_eq!(
                copied.permissions().mode() & 0o777,
                source.metadata().unwrap().permissions().mode() & 0o777
            );
        }
        std::fs::write(&source, [3]).unwrap();
        assert!(copy().is_err());
        assert_eq!(
            std::fs::read(project.path().join("nested/copy.bin")).unwrap(),
            [0xff, 0, 1]
        );
        assert!(add_project_entry(root, "..".into(), "outside".into(), None).is_err());
    }

    #[test]
    fn explorer_deletion_removes_directory_contents_and_protects_the_project() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let manifest = root.join("breaktest.config.ts");
        std::fs::write(&manifest, "").unwrap();
        let delete = |target: &Path, directory| {
            delete_file(
                target.to_string_lossy().into_owned(),
                Some(DeleteEntry {
                    root: root.to_string_lossy().into_owned(),
                    manifest: manifest.to_string_lossy().into_owned(),
                    directory,
                }),
            )
        };
        let dir = root.join("data");
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        std::fs::write(dir.join("nested/users.txt"), "hello").unwrap();
        let external = tempfile::tempdir().unwrap();
        let outside = external.path().join("keep");
        std::fs::write(&outside, "").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(external.path(), dir.join("link")).unwrap();
        assert!(delete(&outside, false).is_err());
        assert!(delete(&manifest, false).is_err());
        assert!(delete(root, true).is_err());
        assert!(delete(&dir, false).is_err());
        delete(&dir, true).unwrap();
        assert!(!dir.exists());
        assert!(outside.exists() && manifest.exists());
    }

    #[test]
    fn the_file_tree_lists_folders_first_and_skips_hidden_files() {
        let dir = bt_test_support::TestDir::new("studio-files");
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(dir.join("breaktest.config.ts"), "export default {};\n").unwrap();
        std::fs::write(dir.join("data/users.csv"), "name\nanna\n").unwrap();
        let listed = list_files(dir.to_string_lossy().into_owned());
        assert_eq!(
            listed.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            ["data", "breaktest.config.ts"]
        );
        assert_eq!(listed[0].children[0].path, "data/users.csv");
        assert_eq!(listed[0].children[0].size, 10);
        delete_file(
            dir.join("data/users.csv").to_string_lossy().into_owned(),
            None,
        )
        .unwrap();
        assert!(delete_file(dir.join("data").to_string_lossy().into_owned(), None).is_err());
        assert!(
            list_files(dir.to_string_lossy().into_owned())[0]
                .children
                .is_empty()
        );
    }
}

#[cfg(test)]
mod typescript_import_tests {
    use super::*;

    fn scratch(name: &str) -> bt_test_support::TestDir {
        bt_test_support::TestDir::new(&format!("studio-ts-{name}"))
    }

    fn har(dir: &Path) -> String {
        let entry = |second: u32, url: &str| {
            serde_json::json!({
                "startedDateTime": format!("2026-11-10T10:00:{second:02}.000Z"), "time": 50.0, "serverIPAddress": "10.0.0.1",
                "request": {"method": "GET", "url": url, "headers": [{"name": "Accept", "value": "application/json"}]},
                "response": {"status": 200, "headers": [{"name": "Content-Type", "value": "application/json"}], "content": {"mimeType": "application/json", "text": "{}"}},
            })
        };
        let path = dir.join("shop.har");
        let log = serde_json::json!({"log": {"entries": [entry(0, "https://shop.example.com/api/home"), entry(1, "https://shop.example.com/api/products")]}});
        std::fs::write(&path, log.to_string()).unwrap();
        path.to_string_lossy().into_owned()
    }

    /// The project at `config` is accepted as TypeScript and its recordings are found.
    fn accepted(config: &Path, requests: usize) {
        let project = bt_plan::typescript::prepare(config).unwrap_or_else(|e| panic!("{e:?}"));
        // (`dynamic` is true when requests share a header set through a spread; cleaning the
        // store is then refused, but every recording is still found.)
        let used = project.recording_uses().ids;
        assert_eq!(used.len(), requests, "{used:?}");
        let status = bt_import::recorded::status(&bt_import::recorded::dir_for(config), &used);
        assert_eq!(status.stored.len(), requests);
        assert!(
            status.missing.is_empty() && status.orphaned.is_empty(),
            "{status:?}"
        );
        // A project is found by its folder too.
        if config.ends_with("breaktest.config.ts") {
            assert_eq!(
                bt_import::recorded::dir_for(config.parent().unwrap()),
                bt_import::recorded::dir_for(config)
            );
        }
    }

    #[test]
    fn a_har_import_makes_a_project_with_a_flow_module_and_its_recordings() {
        let dir = scratch("har");
        let source = har(&dir);
        // A new project folder, which the import creates: the flow is `flows/shop.ts`, its
        // recordings are in `recorded/`.
        let config = dir.join("project/breaktest.config.ts");
        let imported = har_import(
            source.clone(),
            config.to_string_lossy().into(),
            Default::default(),
        )
        .unwrap();
        assert_eq!(imported.requests, 2);
        assert_eq!(Path::new(&imported.path), config);
        let text = std::fs::read_to_string(&config).unwrap();
        assert!(
            // Imported, which makes it a flow of the project: no test is added for it.
            text.contains("import { shop } from \"./flows/shop\";")
                && !text.contains("flow: shop,"),
            "{text}"
        );
        assert!(dir.join("project/flows/shop.ts").is_file());
        assert_eq!(
            bt_import::recorded::dir_for(&config),
            dir.join("project/recorded")
        );
        accepted(&config, 2);
        assert_eq!(bt_plan::load::resolve(&dir.join("project")), config);
        // The folder itself works too; a folder with a project is refused, nothing written.
        let other = dir.join("other");
        har_import(
            source.clone(),
            other.to_string_lossy().into(),
            Default::default(),
        )
        .unwrap();
        accepted(&other.join("breaktest.config.ts"), 2);
        let stored = || {
            std::fs::read_dir(dir.join("project/recorded"))
                .unwrap()
                .count()
        };
        let before = stored();
        let error = har_import(
            source.clone(),
            config.to_string_lossy().into(),
            Default::default(),
        )
        .err()
        .unwrap();
        assert!(error.contains("already a project"), "{error}");
        assert_eq!(stored(), before);
        // A file that is not a project's configuration is refused.
        let error = har_import(
            source,
            dir.join("shop.json").to_string_lossy().into(),
            Default::default(),
        )
        .err()
        .unwrap();
        assert!(error.contains("an import makes a project"), "{error}");
        assert!(!dir.join("shop.json").exists());
    }

    #[test]
    fn curl_paste_returns_only_request_calls() {
        let dir = tempfile::tempdir().unwrap();
        let plan = dir.path().join("breaktest.config.ts");
        let result = curl_requests(
            "curl --max-time 2 -H 'X-Test: yes' --data-raw hello https://example.test/a".into(),
            plan.display().to_string(),
        )
        .unwrap();
        let call = result["calls"][0].as_str().unwrap();
        assert!(call.contains(r#""POST", "https://example.test/a""#));
        assert!(call.contains(r#""timeout":"2000ms""#));
        assert!(call.contains(r#""body":"hello""#));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_curl_import_makes_a_project_laid_out_as_a_har_import() {
        let dir = scratch("curl");
        let config = dir.join("api/breaktest.config.ts");
        let imported = curl_import(
            "curl 'https://api.example.com/items?x=1' -H 'accept: application/json'".into(),
            config.to_string_lossy().into(),
            "api".into(),
        )
        .unwrap();
        assert_eq!(imported.requests, 1);
        let module = std::fs::read_to_string(dir.join("api/flows/api.ts")).unwrap();
        assert!(
            module.contains("\"/items\"") && module.contains("x: \"1\""),
            "{module}"
        );
        let text = std::fs::read_to_string(&config).unwrap();
        assert!(
            text.contains("defineProject")
                && text.contains("import { api } from \"./flows/api\";")
                && !text.contains("flow: api,"),
            "{text}"
        );
        assert!(bt_plan::typescript::prepare(&config).is_ok());
    }
}

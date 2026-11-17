//! BreakTest Studio: the desktop shell.
//!
//! Plans are parsed and checked here, in process, so the editor gets feedback without a
//! round trip. Running load is left to the `bt` engine, started as a separate process whose
//! events are passed on to the window. Engine execution is independent of the UI event loop;
//! both processes still share the machine’s CPU and memory.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod engine;
mod record;
mod translate;
mod bridge;
mod har_project;
mod recorded;
mod menu;
mod rules;
mod validation_window;

use serde::Serialize;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Serialize)]
struct Checked {
    name: Option<String>,
    diagnostics: Vec<bt_plan::Diagnostic>,
    outline: Vec<bt_plan::outline::Node>,
    /// Test ids. The flag is always true: format version 3 has no enabled or default test.
    tests: Vec<(String, bool)>,
    /// The project folder when the plan is a project's manifest; outline `file`s are relative
    /// to it.
    root: Option<String>,
}

fn checked(loaded: bt_plan::Loaded) -> Checked {
    Checked {
        root: loaded.root.as_ref().map(|r| r.to_string_lossy().into_owned()),
        name: loaded.plan.as_ref().map(|p| p.name.clone()),
        outline: bt_plan::outline::outline(&loaded),
        tests: loaded.plan.as_ref().map(|p| p.tests.iter().map(|(id, _)| (id.clone(), true)).collect()).unwrap_or_default(),
        diagnostics: loaded.diagnostics,
    }
}

#[derive(Serialize)]
struct Opened {
    path: String,
    text: String,
    checked: Checked,
}

/// Opens a plan file, or a project: its folder, its `breaktest.config.ts` or its `breaktest.yaml`.
#[tauri::command]
fn open_plan(path: String) -> Result<Opened, String> {
    let resolved = bt_plan::load::resolve(Path::new(&path));
    if !resolved.is_file() {
        return Err(format!("{path} is not a plan file or a project folder (a folder with {} or {})", bt_plan::typescript::MANIFEST, bt_plan::load::MANIFEST));
    }
    let path = resolved.to_string_lossy().into_owned();
    let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let checked = checked(bt_plan::check_text(Path::new(&path), &text));
    Ok(Opened { path, text, checked })
}

/// Checks the plan with the editor's text for any of its files, saved or not. Async, so it runs
/// on a worker thread rather than the main thread, which also handles the window's events.
#[tauri::command]
async fn check_files(plan: String, buffers: std::collections::HashMap<String, String>) -> Checked {
    checked(bt_plan::check_buffers(Path::new(&plan), buffers.into_iter().map(|(p, t)| (PathBuf::from(p), t)).collect()))
}

/// Reads one of a project's files to edit it.
#[tauri::command]
fn read_file(path: String) -> Result<String, String> {
    std::fs::read_to_string(&path).map_err(|e| format!("cannot read {path}: {e}"))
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
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        if *budget == 0 { break; }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        // Hidden files and build output are not part of a test project.
        if name.starts_with('.') || name == "node_modules" || name == "target" { continue; }
        let Ok(meta) = entry.metadata() else { continue };
        *budget -= 1;
        let relative = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        let children = if meta.is_dir() && depth < 8 { list_dir(root, &path, depth + 1, budget) } else { Vec::new() };
        let modified = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64);
        out.push(FileEntry { name, path: relative, dir: meta.is_dir(), size: meta.len(), modified, children });
    }
    out.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

/// The files and folders under `dir` (the project folder, or the folder of a plan file).
#[tauri::command]
fn list_files(dir: String) -> Vec<FileEntry> {
    let root = Path::new(&dir);
    list_dir(root, root, 0, &mut 5000)
}

/// Deletes one file of the project; the interface asks first.
#[tauri::command]
fn delete_file(path: String) -> Result<(), String> {
    let target = Path::new(&path);
    if !target.is_file() { return Err(format!("{path} is not a file")); }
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
    if let Some(expected) = expected {
        if std::fs::read_to_string(&path).ok().as_deref() != Some(expected.as_str()) {
            return Err(format!("{path}: {STALE}"));
        }
    }
    // A new flow or shared block may be the first file in its folder.
    if let Some(dir) = Path::new(&path).parent() { std::fs::create_dir_all(dir).map_err(|e| format!("cannot save {path}: {e}"))?; }
    std::fs::write(&path, text).map_err(|e| format!("cannot save {path}: {e}"))
}

fn script_path(plan: &str, reference: &str) -> PathBuf {
    let reference = Path::new(reference);
    if reference.is_absolute() { reference.to_owned() } else { Path::new(plan).parent().unwrap_or(Path::new(".")).join(reference) }
}
#[tauri::command]
fn read_script(plan: String, reference: String) -> Result<String, String> {
    let path=script_path(&plan,&reference);
    std::fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))
}
#[tauri::command]
fn write_script(plan: String, reference: String, text: String, expected: Option<String>) -> Result<String, String> {
    let path=script_path(&plan,&reference);
    match expected {
        Some(previous) => {
            let current=std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
            if current!=previous { return Err("The script changed on disk. Reload it before saving.".into()); }
            std::fs::write(&path,text).map_err(|e| e.to_string())?;
        },
        None => {
            if let Some(dir)=path.parent() { std::fs::create_dir_all(dir).map_err(|e| e.to_string())?; }
            let mut file=std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e| format!("Choose a new script file: {e}"))?;
            file.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
        }
    }
    Ok(path.strip_prefix(Path::new(&plan).parent().unwrap_or(Path::new("."))).unwrap_or(&path).to_string_lossy().into_owned())
}

/// What a HAR recording contains: requests per host, uploads, recorder markers.
#[tauri::command]
fn har_analyze(path: String) -> Result<bt_recorder::har::Analysis, String> {
    let json = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
    Ok(bt_recorder::har::analyze(&bt_recorder::har::parse(&json)?))
}

#[derive(Serialize)]
struct Imported {
    path: String,
    requests: usize,
    transactions: usize,
    notes: Vec<String>,
}

/// Converts a HAR recording into a plan file (and its upload files) at `out`: TypeScript, unless
/// `out` ends in `.yaml` or `.yml`.
#[tauri::command]
fn har_import(path: String, out: String, options: bt_recorder::har::Options) -> Result<Imported, String> {
    let converted = bt_recorder::har::import(Path::new(&path), Path::new(&out), &options)?;
    Ok(Imported { path: out, requests: converted.requests, transactions: converted.transactions, notes: converted.notes })
}

/// The correlations proposed for a HAR recording with these options, for review.
#[tauri::command]
fn har_correlations(path: String, options: bt_recorder::har::Options) -> Result<Vec<bt_recorder::correlate::Proposal>, String> {
    let json = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
    bt_recorder::har::proposals(&bt_recorder::har::parse(&json)?, &options)
}

/// Converts pasted curl commands into a plan file (and any files it uploads) at `out`.
/// Files the command names with `@file` are read relative to the plan's folder.
#[tauri::command]
fn curl_import(text: String, out: String, name: String) -> Result<Imported, String> {
    let out_path = Path::new(&out);
    let dir = out_path.parent().unwrap_or(Path::new("."));
    let converted = bt_recorder::curl::convert(&text, dir, &name)?;
    bt_recorder::har::write(out_path, &converted)?;
    Ok(Imported { path: out, requests: converted.requests, transactions: converted.transactions, notes: converted.notes })
}

#[derive(Serialize)]
struct JmxImported {
    /// The converted project, `breaktest.config.ts` in a new folder beside the JMX.
    path: String,
    /// One line: requests, flows, and what needs review.
    summary: String,
    report: bt_import::Report,
}

/// Opens a JMeter or BreakTest test plan by converting it to a TypeScript project: the config, its
/// data files and the import report go to a new folder beside the JMX (`<name>-plan`); the JMX
/// is never written to.
#[tauri::command]
fn jmx_import(path: String) -> Result<JmxImported, String> {
    let (config, imported) = bt_import::import_typescript_beside(Path::new(&path))?;
    Ok(JmxImported { path: config.to_string_lossy().into_owned(), summary: imported.report.summary(), report: imported.report })
}

/// The plan given on the command line, if any.
#[tauri::command]
fn initial_path() -> Option<String> {
    std::env::args().skip(1).find(|a| !a.starts_with('-')).and_then(|a| std::fs::canonicalize(a).ok()).map(|p| p.to_string_lossy().into_owned())
}

/// Lets the interface write to this program's error output: start-up progress and failures
/// that would otherwise only show as a blank window.
#[tauri::command]
fn note(message: String) {
    eprintln!("[interface] {message}");
}

#[derive(Default)]
struct Running(Mutex<Option<ActiveEngine>>);

struct ActiveEngine { child: Child, validate: bool }

/// Finds the engine: `BT_BIN`, next to this program, in a Cargo target directory above it,
/// or on the PATH.
fn engine() -> PathBuf {
    if let Ok(path) = std::env::var("BT_BIN") {
        return PathBuf::from(path);
    }
    let name = if cfg!(windows) { "bt.exe" } else { "bt" };
    if let Ok(exe) = std::env::current_exe() {
        if let Some(path) = engine::find(&exe, name, Path::is_file) { return path; }
    }
    PathBuf::from(name)
}

#[tauri::command]
fn start(app: AppHandle, running: State<Running>, path: String, test: Option<String>, validate: bool, insecure: bool, csv: Option<String>, on_error: Option<String>, think_time: Option<bool>) -> Result<(), String> {
    let mut slot = running.0.lock().unwrap();
    if slot.is_some() {
        return Err("a run is already in progress or draining results".into());
    }
    let engine = engine();
    let mut command = Command::new(&engine);
    command.arg(if validate { "validate" } else { "run" }).arg(&path).arg("--events").arg("--control");
    if let Some(csv) = csv { command.arg("--csv").arg(csv); }
    if let Some(test) = test {
        command.args(["--test", &test]);
    }
    if insecure {
        command.arg("--insecure");
    }
    if let Some(policy) = on_error { command.args(["--on-error", &policy]); }
    if validate && think_time == Some(true) { command.arg("--think-time"); }
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("cannot start the engine ({}): {e}", engine.display()))?;
    let stdout = child.stdout.take().expect("stdout");
    let stderr = child.stderr.take().expect("stderr");
    let _ = app.emit("bt-event", serde_json::json!({"type": "engine", "path": engine, "pid": child.id()}));
    *slot = Some(ActiveEngine { child, validate });

    let events = app.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(event) = serde_json::from_str::<serde_json::Value>(&line) {
                let _ = events.emit("bt-event", event);
            }
        }
        // Standard output closing means the engine is done.
        let state = events.state::<Running>();
        let code = state.0.lock().unwrap().take().and_then(|mut active| active.child.wait().ok()).and_then(|status| status.code());
        let _ = events.emit("bt-exit", code);
    });
    let logs = app;
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            let _ = logs.emit("bt-log", line);
        }
    });
    Ok(())
}

#[tauri::command]
fn stop(app: AppHandle, running: State<Running>) -> Result<(), String> {
    if let Some(active) = running.0.lock().unwrap().as_mut() {
        let child = &mut active.child;
        let stdin = child.stdin.as_mut().ok_or("engine control pipe is unavailable")?;
        stdin.write_all(b"stop\n").and_then(|_| stdin.flush()).map_err(|e| format!("cannot stop engine: {e}"))?;
        if active.validate {
            let pid = child.id();
            // Normally the engine cancels within one poll and flushes results. A synchronous
            // script can block its runtime; never let that make Studio's Stop ineffective.
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(200));
                let state = app.state::<Running>();
                if let Some(active) = state.0.lock().unwrap().as_mut() {
                    if active.validate && active.child.id() == pid { let _ = active.child.kill(); }
                }
            });
        }
    }
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Running::default())
        .manage(record::Recorder::default())
        .manage(bridge::Bridge::default())
        .manage(menu::MenuState::default())
        .manage(validation_window::Closing::default())
        .setup(|app| { app.state::<bridge::Bridge>().start(app.handle().clone()).map_err(std::io::Error::other)?; menu::install(app.handle())?; validation_window::install(app.handle()); Ok(()) })
        .on_page_load(|webview, payload| eprintln!("[page] {:?} {}", payload.event(), webview.url().map(|u| u.to_string()).unwrap_or_default()))
        .invoke_handler(tauri::generate_handler![bridge::bridge_publish, bridge::bridge_proposals, bridge::bridge_resolve, bridge::chat::agent_list, bridge::chat::agent_send, bridge::chat::agent_chat_state, bridge::chat::agent_new_chat, bridge::chat::agent_stop, open_plan, check_files, read_file, list_files, delete_file, save_plan, read_script, write_script, initial_path, start, stop, note, har_analyze, har_import, curl_import, har_correlations, record::record_start, record::record_mark, record::record_status, record::record_stop, record::record_cancel, jmx_import, translate::translate_script, har_project::har_import_project, recorded::recorded_read, recorded::recorded_status, recorded::recorded_clean, rules::rules_load, rules::rules_save, rules::rules_test, rules::rules_files, menu::menu_recent, menu::menu_state, validation_window::validation_window, validation_window::validation_window_title, validation_window::validation_window_close, validation_window::focus_main])
        .build(tauri::generate_context!())
        .expect("the Studio could not start")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::ExitRequested { .. }) { validation_window::closing(app); }
            if matches!(event, tauri::RunEvent::Exit) { app.state::<bridge::Bridge>().cleanup(); }
        });
}

#[cfg(test)]
mod script_file_tests {
    use super::*;
    #[test]
    fn referenced_scripts_roundtrip_and_reject_external_changes() {
        let dir=std::env::temp_dir().join(format!("bt-script-editor-{}",std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plan=dir.join("plan.yaml").to_string_lossy().into_owned();
        let file="test.js".to_owned();
        let _=std::fs::remove_file(dir.join(&file));
        assert_eq!(write_script(plan.clone(),file.clone(),"log.info('a');".into(),None).unwrap(),file);
        assert_eq!(read_script(plan.clone(),file.clone()).unwrap(),"log.info('a');");
        assert!(write_script(plan.clone(),file.clone(),"overwrite".into(),None).is_err());
        write_script(plan.clone(),file.clone(),"log.info('b');".into(),Some("log.info('a');".into())).unwrap();
        assert!(write_script(plan.clone(),file.clone(),"stale".into(),Some("log.info('a');".into())).is_err());
        assert_eq!(read_script(plan,file).unwrap(),"log.info('b');");
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn a_save_over_a_file_changed_on_disk_is_refused() {
        let dir=std::env::temp_dir().join(format!("bt-save-plan-{}",std::process::id()));
        let _=std::fs::remove_dir_all(&dir);
        let path=dir.join("flows/a.ts").to_string_lossy().into_owned();
        // A new file, in a folder that does not exist yet.
        save_plan(path.clone(),"one".into(),None).unwrap();
        save_plan(path.clone(),"two".into(),Some("one".into())).unwrap();
        // The agent changed it after the editor saved "two".
        std::fs::write(&path,"agent").unwrap();
        let error=save_plan(path.clone(),"mine".into(),Some("two".into())).unwrap_err();
        assert!(error.ends_with(STALE),"{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(),"agent");
        // Deleted on disk: also not what the editor read.
        std::fs::remove_file(&path).unwrap();
        assert!(save_plan(path.clone(),"mine".into(),Some("two".into())).is_err());
        assert!(!Path::new(&path).exists());
        // Once the editor has read the new text, its save goes through.
        std::fs::write(&path,"agent").unwrap();
        save_plan(path.clone(),"mine".into(),Some("agent".into())).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(),"mine");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod jmx_tests {
    use super::*;
    #[test]
    fn opening_a_jmx_converts_it_beside_itself_and_opens_the_plan() {
        let dir = std::env::temp_dir().join(format!("bt-studio-jmx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../crates/bt-import/tests/fixtures");
        let source = dir.join("shop.jmx");
        std::fs::copy(fixtures.join("assertions.jmx"), &source).unwrap();
        let imported = jmx_import(source.to_string_lossy().into_owned()).unwrap();
        assert_eq!(Path::new(&imported.path), dir.join("shop-plan/breaktest.config.ts"));
        assert!(imported.summary.contains("requests"), "{}", imported.summary);
        assert!(!imported.report.review.is_empty());
        // A TypeScript project: the folder opens, and the code is accepted without running it.
        let opened = open_plan(imported.path.clone()).unwrap();
        assert!(opened.text.contains("defineProject"), "{}", opened.text);
        assert!(bt_plan::typescript::prepare(Path::new(&imported.path)).is_ok());
        assert!(dir.join("shop-plan/import-report.json").is_file());
        // A second open makes a second folder; the first, maybe edited, is left alone.
        assert!(jmx_import(source.to_string_lossy().into_owned()).unwrap().path.ends_with("shop-plan-2/breaktest.config.ts"));
        // What cannot be written as TypeScript yet (a CSV data set, a for-each controller) is
        // refused before a folder is made, the same as in the browser transport.
        let classic = dir.join("classic.jmx");
        std::fs::copy(fixtures.join("classic.jmx"), &classic).unwrap();
        std::fs::copy(fixtures.join("customers.csv"), dir.join("customers.csv")).unwrap();
        let error = jmx_import(classic.to_string_lossy().into_owned()).err().unwrap();
        assert!(error.contains("manual TypeScript conversion"), "{error}");
        assert!(!dir.join("classic-plan").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod project_tests {
    use super::*;
    #[test]
    fn the_file_tree_lists_folders_first_and_skips_hidden_files() {
        let dir = std::env::temp_dir().join(format!("bt-studio-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(dir.join("breaktest.yaml"), "version: 3\n").unwrap();
        std::fs::write(dir.join("data/users.csv"), "name\nanna\n").unwrap();
        let listed = list_files(dir.to_string_lossy().into_owned());
        assert_eq!(listed.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["data", "breaktest.yaml"]);
        assert_eq!(listed[0].children[0].path, "data/users.csv");
        assert_eq!(listed[0].children[0].size, 10);
        delete_file(dir.join("data/users.csv").to_string_lossy().into_owned()).unwrap();
        assert!(delete_file(dir.join("data").to_string_lossy().into_owned()).is_err());
        assert!(list_files(dir.to_string_lossy().into_owned())[0].children.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn a_legacy_project_opens_and_checks_unsaved_files() {
        let shop = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../examples/shop");
        let opened = open_plan(shop.join("breaktest.yaml").to_string_lossy().into_owned()).unwrap();
        assert!(opened.path.ends_with("breaktest.yaml"), "{}", opened.path);
        assert!(opened.checked.diagnostics.is_empty(), "{:?}", opened.checked.diagnostics);
        assert!(opened.checked.root.is_some());
        let browse = opened.checked.outline.iter().find(|n| n.kind == "flow" && n.detail == "browse").unwrap();
        assert_eq!(browse.file, "flows/browse.yaml");
        let file = shop.join("flows/browse.yaml").to_string_lossy().into_owned();
        let buffers = [(file, "name: Browse\nsteps: []\n".to_owned())].into_iter().collect();
        let checked = tauri::async_runtime::block_on(check_files(opened.path, buffers));
        assert!(checked.diagnostics.iter().any(|d| d.code == "empty-steps" && d.file.ends_with("flows/browse.yaml")), "{:?}", checked.diagnostics);
    }
}

#[cfg(test)]
mod typescript_import_tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bt-studio-ts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn har(dir: &Path) -> String {
        let entry = |second: u32, url: &str| serde_json::json!({
            "startedDateTime": format!("2026-11-10T10:00:{second:02}.000Z"), "time": 50.0, "serverIPAddress": "10.0.0.1",
            "request": {"method": "GET", "url": url, "headers": [{"name": "Accept", "value": "application/json"}]},
            "response": {"status": 200, "headers": [{"name": "Content-Type", "value": "application/json"}], "content": {"mimeType": "application/json", "text": "{}"}},
        });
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
        let used = project.recording_uses().0;
        assert_eq!(used.len(), requests, "{used:?}");
        let status = bt_recorder::recorded::status(&bt_recorder::recorded::dir_for(config), &used);
        assert_eq!(status.stored.len(), requests);
        assert!(status.missing.is_empty() && status.orphaned.is_empty(), "{status:?}");
        // A project is found by its folder too.
        if config.ends_with("breaktest.config.ts") {
            assert_eq!(bt_recorder::recorded::dir_for(config.parent().unwrap()), bt_recorder::recorded::dir_for(config));
        }
    }

    #[test]
    fn a_har_import_to_a_ts_path_makes_a_typescript_project_with_its_recordings() {
        let dir = scratch("har");
        let source = har(&dir);
        // A single file: its recordings are in `<name>.recorded`.
        let single = dir.join("shop.ts");
        let imported = har_import(source.clone(), single.to_string_lossy().into(), Default::default()).unwrap();
        assert_eq!(imported.requests, 2);
        assert!(std::fs::read_to_string(&single).unwrap().contains("defineProject"));
        assert_eq!(bt_recorder::recorded::dir_for(&single), dir.join("shop.recorded"));
        accepted(&single, 2);
        // A new project folder, which the import creates: its recordings are in `recorded/`.
        let config = dir.join("project/breaktest.config.ts");
        har_import(source.clone(), config.to_string_lossy().into(), Default::default()).unwrap();
        assert_eq!(bt_recorder::recorded::dir_for(&config), dir.join("project/recorded"));
        accepted(&config, 2);
        assert_eq!(open_plan(dir.join("project").to_string_lossy().into()).unwrap().path, config.to_string_lossy());
        // A YAML output file asked for by name is still YAML.
        let yaml = dir.join("shop.yaml");
        har_import(source, yaml.to_string_lossy().into(), Default::default()).unwrap();
        assert!(std::fs::read_to_string(&yaml).unwrap().contains("version: 3"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_curl_import_to_a_ts_path_makes_a_typescript_file() {
        let dir = scratch("curl");
        let out = dir.join("api.ts");
        let imported = curl_import("curl 'https://api.example.com/items?x=1' -H 'accept: application/json'".into(), out.to_string_lossy().into(), "api".into()).unwrap();
        assert_eq!(imported.requests, 1);
        let text = std::fs::read_to_string(&out).unwrap();
        assert!(text.contains("defineProject") && text.contains("\"/items\"") && text.contains("x: \"1\""), "{text}");
        assert!(bt_plan::typescript::prepare(&out).is_ok());
        let yaml = dir.join("api.yaml");
        curl_import("curl https://api.example.com/".into(), yaml.to_string_lossy().into(), "api".into()).unwrap();
        assert!(std::fs::read_to_string(&yaml).unwrap().contains("version: 3"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

//! Export a whole saved result through the same HTML renderer as the CLI. The webview never
//! receives the report contents, or a command to open arbitrary files.
use rfd::AsyncFileDialog;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Mutex,
};

/// The reports exported since Studio started.
#[derive(Default)]
pub(crate) struct Saved(Mutex<HashSet<PathBuf>>);

impl Saved {
    fn target<'a>(&self, file: &'a Path, folder: bool) -> Result<&'a Path, String> {
        if !self.0.lock().unwrap().contains(file) {
            return Err("Studio did not export this report".into());
        }
        Ok(if folder {
            file.parent().unwrap_or(file)
        } else {
            file
        })
    }
}

fn suggestion(name: &str, started_ms: i64) -> String {
    let stem: String = name
        .chars()
        .take(50)
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let stem = stem.trim_matches('-');
    let stem = if stem.is_empty() { "result" } else { stem };
    let stamp = chrono::DateTime::from_timestamp_millis(started_ms)
        .map(|t| t.format("%Y-%m-%d-%H%M%SZ").to_string())
        .unwrap_or_else(|| "report".into());
    format!("{stem}-{stamp}.html")
}

fn save(
    root: &Path,
    id: &str,
    compare: Option<&str>,
    clock: Option<bt_report::Clock>,
    file: &Path,
) -> Result<(), String> {
    // Some desktop file dialogs allow a different suffix. Don't silently change the
    // destination after overwrite confirmation, or open a file with a different handler.

    if !file
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("html"))
    {
        return Err("Choose a filename ending in .html".into());
    }
    bt_report::check_destination(root, file)?;
    let report = bt_report::load(root, id)?;
    let text = if let Some(other) = compare {
        bt_report::comparison_html(&report, &bt_report::load(root, other)?, clock)
    } else {
        bt_report::html(&report, clock)
    }?;
    bt_report::write_file(file, &text)
}

/// Asks where to save the report and writes it there; none when the user cancels.
#[tauri::command]
pub(crate) async fn export_report(
    window: tauri::WebviewWindow,
    saved: tauri::State<'_, Saved>,
    path: PathBuf,
    id: String,
    name: String,
    started_ms: i64,
    compare: Option<String>,
    clock: Option<bt_report::Clock>,
) -> Result<Option<PathBuf>, String> {
    let Some(picked) = AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Export HTML report")
        .add_filter("HTML report", &["html"])
        .set_file_name(suggestion(&name, started_ms))
        .save_file()
        .await
    else {
        return Ok(None);
    };
    let file = picked.path().to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        save(
            &bt_results::directory(&path),
            &id,
            compare.as_deref(),
            clock,
            &file,
        )
    })
    .await
    .map_err(|e| e.to_string())??;

    let file = picked.path().to_owned();
    saved.0.lock().unwrap().insert(file.clone());
    Ok(Some(file))
}

/// Opens a report exported since Studio started, or its folder. Any other path is refused, so
/// the webview cannot open arbitrary files.
#[tauri::command]
pub(crate) fn open_report(
    saved: tauri::State<'_, Saved>,
    file: PathBuf,
    folder: bool,
) -> Result<(), String> {
    let target = saved.target(&file, folder)?;
    super::open_external(target.as_os_str())
        .map_err(|e| format!("Could not open {}: {e}", target.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_file_names_are_portable_and_identify_the_run() {
        assert_eq!(
            suggestion("../../Checkout load?", 5000),
            "Checkout-load-1970-01-01-000005Z.html"
        );
        assert_eq!(suggestion("..", 0), "result-1970-01-01-000000Z.html");
    }

    #[test]
    fn only_exported_reports_and_their_folders_are_opened() {
        let saved = Saved::default();
        let file = Path::new("reports").join("a.html");
        saved.0.lock().unwrap().insert(file.clone());
        assert_eq!(saved.target(&file, false).unwrap(), file);
        assert_eq!(saved.target(&file, true).unwrap(), Path::new("reports"));
        assert!(saved.target(Path::new("reports"), false).is_err());
        assert!(saved.target(Path::new("other.html"), true).is_err());
    }

    #[test]
    fn refuse_wrong_extension_and_preserve_existing_output_on_load_failure() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("report.json");
        std::fs::write(&file, "existing").unwrap();
        let root = dir.path().join("results");
        std::fs::create_dir(&root).unwrap();
        assert!(
            save(&root, "missing", None, None, &file)
                .unwrap_err()
                .contains(".html")
        );
        let file = file.with_extension("html");
        std::fs::write(&file, "existing").unwrap();
        assert!(save(&root, "missing", None, None, &file).is_err());
        assert_eq!(std::fs::read_to_string(file).unwrap(), "existing");
    }
}

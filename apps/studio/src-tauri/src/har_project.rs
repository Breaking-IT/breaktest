//! A HAR recording added to the open TypeScript project as a new flow, `flows/<id>.ts`. The
//! import itself is `bt_import::har_project`, which `bt import-har --into` uses too.

pub use bt_import::har_project::ProjectImported;

/// Converts a HAR recording and adds it to the project whose configuration
/// (`breaktest.config.ts`) is `manifest` as the flow `flow`.
#[tauri::command]
pub fn har_import_project(
    path: String,
    manifest: String,
    flow: String,
    options: bt_import::har::Options,
) -> Result<ProjectImported, String> {
    bt_import::har_project::import(
        std::path::Path::new(&path),
        std::path::Path::new(&manifest),
        &flow,
        options,
    )
    .map_err(|e| e.to_string())
}

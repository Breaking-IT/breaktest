//! A HAR recording added to the open project as a new flow: `flows/<id>.yaml` in a YAML
//! project, `flows/<id>.ts` in a TypeScript one. The import itself is `bt_import::har_project`,
//! which the browser transport (`bt studio`) and `bt import-har --into` use too.

pub use bt_import::har_project::ProjectImported;

/// Converts a HAR recording and adds it to the project whose manifest or configuration is
/// `manifest` as the flow `flow`.
#[tauri::command]
pub fn har_import_project(path: String, manifest: String, flow: String, options: bt_recorder::har::Options) -> Result<ProjectImported, String> {
    bt_import::har_project::import(std::path::Path::new(&path), std::path::Path::new(&manifest), &flow, options)
}

//! A HAR recording added to the open TypeScript project as a new flow, `flows/<id>.ts`. The
//! import itself is `bt_import::har_project`, which `bt import-har --into` uses too.

pub use bt_import::har_project::ProjectImported;

/// Converts a HAR recording and adds it to the project whose configuration
/// (`breaktest.config.ts`) is `manifest` as the flow `flow`.
#[tauri::command(async)]
pub fn har_import_project(
    path: String,
    manifest: String,
    flow: String,
    options: bt_import::har::Options,
) -> Result<ProjectImported, String> {
    bt_import::har_project::add_with_traces(
        bt_import::har_project::Source::Har {
            path: std::path::Path::new(&path),
            options,
        },
        std::path::Path::new(&manifest),
        &flow,
        crate::ask_traceparent,
    )
    .map_err(|e| e.to_string())
}

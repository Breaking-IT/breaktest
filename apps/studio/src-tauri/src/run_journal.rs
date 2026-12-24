//! The journals of the load runs Studio's child processes are on, for an interface that lost its
//! state: the webview reloaded, or a development build replaced its code. The engine, or the
//! controller of a distributed run, goes on meanwhile; its events are emitted once and only the
//! interface kept them.
use bt_live::journal::Journal;

/// One of its own engine, or of a run it follows, and one of its controller.
#[derive(Default)]
pub struct Journals {
    pub local: Journal,
    pub distributed: Journal,
}

/// The load run this Studio is on, for an interface that starts while it is: its own engine's,
/// or its controller's (`distributed`). `null` without one.
#[tauri::command]
pub async fn run_attach(
    journals: tauri::State<'_, Journals>,
    distributed: bool,
) -> Result<tauri::ipc::Response, String> {
    let journal = if distributed {
        &journals.distributed
    } else {
        &journals.local
    };
    Ok(tauri::ipc::Response::new(journal.read()?))
}

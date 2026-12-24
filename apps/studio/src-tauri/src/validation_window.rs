//! The validation window detached from the main window: a second window of the same
//! interface, which shows a copy of the main window's validation state. The two talk over
//! events (`bt-validation-state` out, `bt-validation-command` back); the engine stays with
//! the main window. Closing the window tells the main window, which shows the validation as
//! its floating panel again.

use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

pub const LABEL: &str = "validation";
const MAIN: &str = "main";
const DEFAULT_TITLE: &str = "Validation";

/// Set once the Studio is closing: the validation window then goes with it, and is not
/// reported as closed by the user (which would forget that it was detached).
#[derive(Default)]
pub struct Closing(AtomicBool);

/// The title to show: the one asked for, or the default when it is blank.
fn shown_title(title: &str) -> &str {
    let title = title.trim();
    if title.is_empty() {
        DEFAULT_TITLE
    } else {
        title
    }
}

/// Opens the validation window, or brings it to the front when it is open.
#[tauri::command]
pub async fn validation_window(app: AppHandle, title: String) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.set_title(shown_title(&title));
        let _ = window.unminimize();
        let _ = window.show();
        return window
            .set_focus()
            .map_err(|e| format!("cannot show the validation window: {e}"));
    }
    let window = WebviewWindowBuilder::new(&app, LABEL, WebviewUrl::default())
        .title(shown_title(&title))
        .inner_size(1200.0, 800.0)
        .min_inner_size(640.0, 400.0)
        .build()
        .map_err(|e| format!("cannot open the validation window: {e}"))?;
    let handle = app.clone();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed)
            && !handle.state::<Closing>().0.load(Ordering::SeqCst)
        {
            let _ = handle.emit_to(MAIN, "bt-validation-closed", ());
        }
    });
    Ok(())
}

#[tauri::command]
pub fn validation_window_title(app: AppHandle, title: String) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.set_title(shown_title(&title));
    }
}

#[tauri::command]
pub fn validation_window_close(app: AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.close();
    }
}

/// Restores the editor for a Dock click or a request from the detached window.
#[tauri::command]
pub fn focus_main(app: AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// The Studio is its main window: when that closes, the validation window closes with it.
pub fn install(app: &AppHandle) {
    let Some(main) = app.get_webview_window(MAIN) else {
        return;
    };
    let handle = app.clone();
    main.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event
            && crate::cloud::ask_before_closing(&handle)
        {
            api.prevent_close();
            return;
        }
        if matches!(
            event,
            WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed
        ) {
            closing(&handle);
        }
    });
}

/// Marks the Studio as closing and closes the validation window.
pub fn closing(app: &AppHandle) {
    crate::chat_window::chat_window_close(app.clone());
    if let Some(window) = app.get_webview_window(crate::cloud::GUIDE) {
        let _ = window.close();
    }
    app.state::<Closing>().0.store(true, Ordering::SeqCst);
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_title_shows_the_default() {
        assert_eq!(shown_title("Validation — Shop"), "Validation — Shop");
        assert_eq!(shown_title("  "), "Validation");
        assert_eq!(shown_title(""), "Validation");
    }

    const COMMANDS: &[&str] = include!("../app-commands.in");

    fn capability(text: &str) -> (Vec<String>, Vec<String>) {
        let capability: serde_json::Value = serde_json::from_str(text).unwrap();
        let list = |key: &str| {
            capability[key]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        (list("windows"), list("permissions"))
    }
    fn allow(command: &str) -> String {
        format!("allow-{}", command.replace('_', "-"))
    }

    #[test]
    fn the_build_knows_every_command_of_the_handler() {
        // A command that is not in app-commands.in gets no permission, and no window may call it.
        let main = include_str!("main.rs");
        let start = main.find("generate_handler![").unwrap() + "generate_handler![".len();
        let list = &main[start..start + main[start..].find(']').unwrap()];
        let mut handled: Vec<&str> = list
            .split(',')
            .map(|path| path.trim().rsplit("::").next().unwrap())
            .filter(|name| !name.is_empty())
            .collect();
        let mut known = COMMANDS.to_vec();
        handled.sort_unstable();
        known.sort_unstable();
        assert_eq!(handled, known);
    }

    #[test]
    fn the_main_window_may_call_every_command() {
        let (windows, permissions) = capability(include_str!("../capabilities/default.json"));
        assert_eq!(windows, [MAIN]);
        for command in COMMANDS {
            assert!(permissions.contains(&allow(command)), "{command}");
        }
    }

    #[test]
    fn the_validation_window_may_call_only_what_it_uses() {
        // It follows the main window over events, reads a recording for a request's details,
        // titles itself and notes that it loaded. The engine, the plan, the files, the agent
        // chat and the dialogs are the main window's.
        let (windows, mut permissions) =
            capability(include_str!("../capabilities/validation.json"));
        assert_eq!(windows, [LABEL]);
        permissions.sort_unstable();
        assert_eq!(
            permissions,
            [
                "allow-note",
                "allow-recorded-read",
                "allow-sampler-match-count",
                "allow-validation-window-title",
                "core:event:default"
            ]
        );
    }
}

//! One companion window per Studio instance. Only the main window creates or destroys it.
//! Its private channel carries UI state, including unsent attachments, between the two views.
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

const LABEL: &str = "chat";

#[tauri::command]
pub async fn chat_window(app: AppHandle, channel: String) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.unminimize();
        return window.set_focus().map_err(|e| e.to_string());
    }
    let window = WebviewWindowBuilder::new(&app, LABEL, WebviewUrl::default())
        .title("Chat — BreakTest Studio")
        .inner_size(520.0, 760.0)
        .min_inner_size(340.0, 380.0)
        .initialization_script(format!(
            "window.__BT_CHAT__ = {};",
            serde_json::Value::String(channel)
        ))
        .build()
        .map_err(|e| format!("Cannot open Chat: {e}"))?;
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            let _ = app.emit_to("main", "bt-chat-closed", ());
        }
    });
    Ok(())
}

#[tauri::command]
pub fn chat_window_close(app: AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.destroy();
    }
}

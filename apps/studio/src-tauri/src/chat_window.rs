//! One companion window per Studio instance. Only the main window creates it; it closes itself
//! through `chat_window_close` when it cannot hand Chat back.
//! Its private channel carries UI state, including unsent attachments, between the two views.
//! Each opening has its own window label, `chat-<channel>`, so a window still closing from an
//! earlier opening is never taken for the new one, and its closing is reported with its channel.
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

const PREFIX: &str = "chat-";

fn valid_channel(channel: &str) -> bool {
    !channel.is_empty()
        && channel.len() <= 64
        && channel.bytes().all(|b| b.is_ascii_digit() || b == b'-')
}

/// Opens the Chat window of `channel`, or shows it when it is open. With `create` false, a window
/// that is gone is not opened again: the caller learns that it closed.
#[tauri::command]
pub async fn chat_window(
    app: AppHandle,
    channel: String,
    create: Option<bool>,
) -> Result<(), String> {
    if !valid_channel(&channel) {
        return Err("Invalid chat channel.".into());
    }
    let label = format!("{PREFIX}{channel}");
    if let Some(window) = app.get_webview_window(&label) {
        let _ = window.unminimize();
        return window.set_focus().map_err(|e| e.to_string());
    }
    if create == Some(false) {
        return Err("The Chat window was closed.".into());
    }
    // Windows of earlier openings go: there is one Chat window.
    chat_window_close(app.clone());
    let window = WebviewWindowBuilder::new(&app, &label, WebviewUrl::default())
        .title("Chat — BreakTest Studio")
        .inner_size(520.0, 760.0)
        .min_inner_size(340.0, 380.0)
        .initialization_script(format!(
            "window.__BT_CHAT__ = {};",
            serde_json::Value::String(channel.clone())
        ))
        .build()
        .map_err(|e| format!("Cannot open Chat: {e}"))?;
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            let _ = app.emit_to("main", "bt-chat-closed", channel.clone());
        }
    });
    Ok(())
}

/// Closes every Chat window.
#[tauri::command]
pub fn chat_window_close(app: AppHandle) {
    for (label, window) in app.webview_windows() {
        if label.starts_with(PREFIX) {
            let _ = window.destroy();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::valid_channel;

    #[test]
    fn channels_are_digits_and_dashes() {
        assert!(valid_channel("123-4567-89-0"));
        assert!(!valid_channel(""));
        assert!(!valid_channel("../main"));
        assert!(!valid_channel(&"1".repeat(65)));
    }
}

//! The application menu. Editor actions send their ids to the window as `menu` events.
//! The interface runs the same action as its button, shortcut or palette command. The
//! interface keeps Open Recent and which items are available up to date.

use std::collections::HashMap;
use std::sync::Mutex;
use tauri::menu::{
    IsMenuItem, Menu, MenuItem, MenuItemBuilder, PredefinedMenuItem, Submenu, SubmenuBuilder,
};
use tauri::{AppHandle, Emitter, Manager, Wry};

/// Items that need an open plan.
const NEED_PLAN: [&str; 14] = [
    "enable-editor-support",
    "close-project",
    "export-pack",
    "export-single-file",
    "save",
    "save-as",
    "save-all",
    "find-replace",
    "toggle-mode",
    "toggle-chat",
    "next-problem",
    "validate",
    "run",
    "palette",
];

#[derive(Default)]
pub struct MenuState(Mutex<Option<Handles>>);

struct Handles {
    recent: Submenu<Wry>,
    items: HashMap<String, MenuItem<Wry>>,
}

const MAIN: &str = "main";
/// Studio's own item: the system's would quit without asking about running EC2 machines.
const QUIT: &str = "quit";

/// Chosen while the detached validation window has the keys: whether the action leaves that
/// window in front. Validate and Stop are what that window is for, and saving and the
/// appearance need nothing looked at. Everything else shows something in the main window (the
/// palette, the editor, a dialog, the load run's results), so that window comes to the front
/// first: the action then happens where the user sees it.
fn stays_in_validation_window(id: &str) -> bool {
    matches!(id, "validate" | "stop" | "save" | "save-all") || id.starts_with("theme-")
}

/// One item: id, label and shortcut (`CmdOrCtrl+…`), as the keyboard shortcuts of the window.
const FILE: &[(&str, &str, Option<&str>)] = &[
    ("new-window", "New Window", None),
    ("new-project", "New Project…", None),
    ("new-single-file", "New Single-File Plan…", None),
    ("open-project", "Open Project…", None),
    ("open-plan", "Open Plan File…", Some("CmdOrCtrl+O")),
];
const FILE_AFTER_RECENT: &[(&str, &str, Option<&str>)] =
    &[("close-project", "Close Project", None)];
const IMPORT: &[(&str, &str, Option<&str>)] = &[("import-har", "Import…", Some("CmdOrCtrl+I"))];
const SAVE: &[(&str, &str, Option<&str>)] = &[
    ("save", "Save", Some("CmdOrCtrl+S")),
    ("save-as", "Save As…", Some("CmdOrCtrl+Shift+S")),
    ("save-all", "Save All", Some("CmdOrCtrl+Alt+S")),
];
const EXPORT: &[(&str, &str, Option<&str>)] = &[
    ("export-pack", "Export Pack…", None),
    ("export-single-file", "Export Single File…", None),
];
const EDIT: &[(&str, &str, Option<&str>)] = &[(
    "find-replace",
    "Search and Replace…",
    Some("CmdOrCtrl+Shift+F"),
)];
const VIEW: &[(&str, &str, Option<&str>)] = &[
    ("palette", "Command Palette…", Some("CmdOrCtrl+K")),
    ("toggle-mode", "Switch UI / Code", Some("CmdOrCtrl+E")),
    ("toggle-chat", "Show or Hide Agent Chat", None),
    ("next-problem", "Go to Next Problem", None),
];
const THEMES: &[(&str, &str, Option<&str>)] = &[
    ("theme-system", "Follow the System", None),
    ("theme-light", "Light", None),
    ("theme-dark", "Dark", None),
    ("theme-evergreen", "Evergreen", None),
    ("theme-amethyst", "Amethyst", None),
    ("theme-parchment", "Parchment", None),
    ("theme-glacier", "Glacier", None),
    ("theme-blueprint", "Blueprint", None),
    ("theme-ember", "Ember", None),
    ("theme-sakura", "Sakura", None),
    ("theme-citron", "Citron", None),
];
const RUN: &[(&str, &str, Option<&str>)] = &[
    ("validate", "Validate", Some("CmdOrCtrl+Enter")),
    ("run", "Run", Some("CmdOrCtrl+R")),
    ("stop", "Stop", Some("CmdOrCtrl+.")),
];
const TOOLS: &[(&str, &str, Option<&str>)] = &[
    ("enable-editor-support", "Enable editor support", None),
    ("correlation-rules", "Correlation Rules…", None),
    ("jmx-report", "Show JMX Import Report", None),
];
const HELP: &[(&str, &str, Option<&str>)] = &[
    ("shortcuts", "Keyboard Shortcuts", None),
    ("support", "Performance Testing Help…", None),
    ("license", "Apache License 2.0", None),
];

fn items(
    app: &AppHandle,
    list: &[(&str, &str, Option<&str>)],
    all: &mut HashMap<String, MenuItem<Wry>>,
) -> tauri::Result<Vec<MenuItem<Wry>>> {
    list.iter()
        .map(|(id, label, keys)| {
            let mut builder = MenuItemBuilder::with_id(*id, *label)
                .enabled(!NEED_PLAN.contains(id) && !matches!(*id, "stop" | "jmx-report"));
            if let Some(keys) = keys {
                builder = builder.accelerator(*keys);
            }
            let item = builder.build(app)?;
            all.insert((*id).to_owned(), item.clone());
            Ok(item)
        })
        .collect()
}

fn refs(list: &[MenuItem<Wry>]) -> Vec<&dyn IsMenuItem<Wry>> {
    list.iter().map(|i| i as &dyn IsMenuItem<Wry>).collect()
}

/// Builds the menu, sets it on the app and passes its clicks on to the window.
pub fn install(app: &AppHandle) -> tauri::Result<()> {
    let mut all = HashMap::new();
    let separator = || PredefinedMenuItem::separator(app);
    let recent = SubmenuBuilder::new(app, "Open Recent")
        .item(
            &MenuItemBuilder::with_id("recent-none", "No Recent Plans")
                .enabled(false)
                .build(app)?,
        )
        .build()?;

    let file_items = items(app, FILE, &mut all)?;
    let close = items(app, FILE_AFTER_RECENT, &mut all)?;
    let import = items(app, IMPORT, &mut all)?;
    let save = items(app, SAVE, &mut all)?;
    let export = items(app, EXPORT, &mut all)?;
    let settings = items(
        app,
        &[("studio-settings", "Studio Settings…", None)],
        &mut all,
    )?;
    let mut file = SubmenuBuilder::new(app, "File")
        .items(&refs(&file_items))
        .item(&recent)
        .items(&refs(&close))
        .item(&separator()?)
        .items(&refs(&import))
        .item(&separator()?)
        .items(&refs(&save))
        .item(&separator()?)
        .items(&refs(&export))
        .item(&separator()?)
        .items(&refs(&settings));
    if !cfg!(target_os = "macos") {
        file = file
            .item(&separator()?)
            .item(&MenuItemBuilder::with_id(QUIT, "Exit").build(app)?);
    }
    let file = file.build()?;

    // On macOS the text fields only get copy and paste from an Edit menu with these items;
    // elsewhere the web view handles those keys itself.
    let find = items(app, EDIT, &mut all)?;
    let mut edit = SubmenuBuilder::new(app, "Edit");
    if cfg!(target_os = "macos") {
        edit = edit
            .item(&PredefinedMenuItem::undo(app, None)?)
            .item(&PredefinedMenuItem::redo(app, None)?)
            .item(&separator()?)
            .item(&PredefinedMenuItem::cut(app, None)?)
            .item(&PredefinedMenuItem::copy(app, None)?)
            .item(&PredefinedMenuItem::paste(app, None)?)
            .item(&PredefinedMenuItem::select_all(app, None)?)
            .item(&separator()?);
    }
    let edit = edit.items(&refs(&find)).build()?;

    let view_items = items(app, VIEW, &mut all)?;
    let themes = items(app, THEMES, &mut all)?;
    let appearance = SubmenuBuilder::new(app, "Appearance")
        .items(&refs(&themes))
        .build()?;
    let view = SubmenuBuilder::new(app, "View")
        .items(&refs(&view_items))
        .item(&separator()?)
        .item(&appearance)
        .item(&separator()?)
        .item(&PredefinedMenuItem::fullscreen(app, None)?)
        .build()?;

    let run_items = items(app, RUN, &mut all)?;
    let run = SubmenuBuilder::new(app, "Run")
        .items(&refs(&run_items))
        .build()?;
    let tools_items = items(app, TOOLS, &mut all)?;
    let tools = SubmenuBuilder::new(app, "Tools")
        .items(&refs(&tools_items))
        .build()?;
    let help_items = items(app, HELP, &mut all)?;
    let mut help = SubmenuBuilder::new(app, "Help").items(&refs(&help_items));
    if !cfg!(target_os = "macos") {
        help = help.item(&separator()?).item(&PredefinedMenuItem::about(
            app,
            Some("About BreakTest Studio"),
            None,
        )?);
    }
    let help = help.build()?;

    let menu = Menu::new(app)?;
    if cfg!(target_os = "macos") {
        let name = "BreakTest Studio";
        let application = SubmenuBuilder::new(app, name)
            .item(&PredefinedMenuItem::about(app, None, None)?)
            .item(&separator()?)
            .item(&PredefinedMenuItem::services(app, None)?)
            .item(&separator()?)
            .item(&PredefinedMenuItem::hide(app, None)?)
            .item(&PredefinedMenuItem::hide_others(app, None)?)
            .item(&PredefinedMenuItem::show_all(app, None)?)
            .item(&separator()?)
            .item(
                &MenuItemBuilder::with_id(QUIT, "Quit BreakTest Studio")
                    .accelerator("CmdOrCtrl+Q")
                    .build(app)?,
            )
            .build()?;
        menu.append(&application)?;
    }
    menu.append_items(&[&file, &edit, &view, &run, &tools])?;
    if cfg!(target_os = "macos") {
        let window = SubmenuBuilder::new(app, "Window")
            .item(&PredefinedMenuItem::minimize(app, None)?)
            .item(&PredefinedMenuItem::maximize(app, None)?)
            .build()?;
        menu.append(&window)?;
    }
    menu.append(&help)?;
    app.set_menu(menu)?;
    app.on_menu_event(|app, event| {
        let id = event.id().as_ref();
        if id == "new-window" {
            crate::new_studio_window();
            return;
        }
        if id == QUIT {
            if !crate::cloud::ask_before_closing(app) {
                app.exit(0);
            }
            return;
        }
        // The menu is the application's, whichever window has the keys. Its actions are the
        // main window's: only that one hears them.
        let from_validation = app
            .get_webview_window(crate::validation_window::LABEL)
            .is_some_and(|window| window.is_focused().unwrap_or(false));
        if from_validation && !stays_in_validation_window(id) {
            crate::validation_window::focus_main(app.clone());
        }
        let action = if from_validation && id == "validate" {
            "start-validation"
        } else {
            id
        };
        let _ = app.emit_to(MAIN, "menu", action);
    });
    *app.state::<MenuState>().0.lock().unwrap() = Some(Handles { recent, items: all });
    Ok(())
}

/// Only open destinations shipped with Studio, never a URL supplied by a project.
#[tauri::command]
pub fn open_help_link(link: String) -> Result<(), String> {
    if link == "awsMarketplace" {
        let url = crate::cloud::listing_url().ok_or("Marketplace listing unavailable")?;
        return crate::open_external(std::ffi::OsStr::new(url));
    }
    let links: HashMap<String, String> =
        serde_json::from_str(include_str!("../../src/lib/help-links.json"))
            .map_err(|e| e.to_string())?;
    let url = links.get(&link).ok_or("Unknown help link")?;
    crate::open_external(std::ffi::OsStr::new(url))
}

#[derive(serde::Deserialize)]
pub struct Recent {
    name: String,
    path: String,
}

/// Fills Open Recent; an item's id is `recent:<index>` in the list given.
#[tauri::command]
pub fn menu_recent(
    app: AppHandle,
    state: tauri::State<MenuState>,
    items: Vec<Recent>,
) -> Result<(), String> {
    let guard = state.0.lock().unwrap();
    let Some(handles) = guard.as_ref() else {
        return Ok(());
    };
    let fail = |e: tauri::Error| e.to_string();
    for old in handles.recent.items().map_err(fail)? {
        handles.recent.remove(&old).map_err(fail)?;
    }
    if items.is_empty() {
        handles
            .recent
            .append(
                &MenuItemBuilder::with_id("recent-none", "No Recent Plans")
                    .enabled(false)
                    .build(&app)
                    .map_err(fail)?,
            )
            .map_err(fail)?;
        return Ok(());
    }
    for (index, item) in items.iter().enumerate() {
        let label = format!("{} — {}", item.name, item.path);
        handles
            .recent
            .append(
                &MenuItemBuilder::with_id(format!("recent:{index}"), label)
                    .build(&app)
                    .map_err(fail)?,
            )
            .map_err(fail)?;
    }
    handles
        .recent
        .append(&PredefinedMenuItem::separator(&app).map_err(fail)?)
        .map_err(fail)?;
    handles
        .recent
        .append(
            &MenuItemBuilder::with_id("recent-clear", "Clear Recent")
                .build(&app)
                .map_err(fail)?,
        )
        .map_err(fail)?;
    Ok(())
}

/// Which items can be used: those that need a plan, Stop while running, the JMX report.
#[tauri::command]
pub fn menu_state(
    state: tauri::State<MenuState>,
    has_plan: bool,
    running: bool,
    has_jmx: bool,
) -> Result<(), String> {
    let guard = state.0.lock().unwrap();
    let Some(handles) = guard.as_ref() else {
        return Ok(());
    };
    for (id, item) in &handles.items {
        let enabled = match id.as_str() {
            "stop" => running,
            "validate" => has_plan && !running,
            "jmx-report" => has_jmx,
            other if NEED_PLAN.contains(&other) => has_plan,
            _ => true,
        };
        item.set_enabled(enabled).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_the_validation_window_is_for_leaves_it_in_front() {
        for id in [
            "validate",
            "stop",
            "save",
            "save-all",
            "theme-dark",
            "theme-system",
        ] {
            assert!(stays_in_validation_window(id), "{id}");
        }
        for id in [
            "palette",
            "toggle-mode",
            "run",
            "open-plan",
            "import-har",
            "find-replace",
            "shortcuts",
            "support",
            "license",
            "close-project",
            "export-pack",
            "export-single-file",
            "save-as",
            "recent:0",
            "correlation-rules",
        ] {
            assert!(!stays_in_validation_window(id), "{id}");
        }
    }

    #[test]
    fn every_item_with_a_shortcut_is_routed_on_purpose() {
        // A new shortcut is either one the validation window keeps, or one that brings the main
        // window forward: this lists which, so that adding one is a decision.
        let keep = ["validate", "stop", "save", "save-all"];
        let forward = [
            "open-plan",
            "import-har",
            "import-jmx",
            "save-as",
            "find-replace",
            "palette",
            "toggle-mode",
            "run",
        ];
        for list in [
            FILE,
            FILE_AFTER_RECENT,
            IMPORT,
            SAVE,
            EXPORT,
            EDIT,
            VIEW,
            THEMES,
            RUN,
            TOOLS,
            HELP,
        ] {
            for (id, _, keys) in list {
                if keys.is_some() {
                    assert!(
                        keep.contains(id) || forward.contains(id),
                        "{id} has a shortcut and no route"
                    );
                    assert_eq!(stays_in_validation_window(id), keep.contains(id), "{id}");
                }
            }
        }
    }
}

/// The Studio's own commands. Naming them here makes each a permission (`allow-<command>`), so
/// that a window calls only the commands its capability grants: the main window all of them
/// (capabilities/default.json), the detached validation window the few it uses
/// (capabilities/validation.json).
const COMMANDS: &[&str] = include!("app-commands.in");

fn main() {
    println!("cargo:rerun-if-changed=app-commands.in");
    // Nothing binds to the Studio's symbols: on macOS it is linked without exporting them.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg-bins=-Wl,-no_exported_symbols");
    }
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("the Studio's build script failed");
}

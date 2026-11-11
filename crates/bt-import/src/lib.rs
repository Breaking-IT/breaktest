//! Converts a JMeter or BreakTest JMX into a BreakTest Engine plan.
//!
//! `jmx` reads the file into a tree; `registry` says what each element is; `convert` builds
//! the plan as data and `bt_plan::write` turns it into YAML. Nothing is dropped silently:
//! an element that is not converted is listed in the [`Report`].

pub mod convert;
pub mod jmx;
pub mod registry;
pub mod report;

pub use convert::{Imported, convert};
pub use report::Report;

use std::path::Path;

/// Reads `source`, converts it and writes the plan folder `out` (which must not exist):
/// `plan.yaml`, the files it refers to, and `import-report.json`.
pub fn import(source: &Path, out: &Path) -> Result<Imported, String> {
    if out.exists() {
        return Err(format!("{} exists; give a new folder", out.display()));
    }
    let read = jmx::read(source)?;
    let name = source.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Imported".into());
    let imported = convert(&read, source.parent(), &name);
    let write = |relative: &str, bytes: &[u8]| -> Result<(), String> {
        let path = out.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        std::fs::write(&path, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))
    };
    write("plan.yaml", imported.yaml.as_bytes())?;
    for (relative, bytes) in &imported.files {
        write(relative, bytes)?;
    }
    write("import-report.json", serde_json::to_string_pretty(&imported.report).map_err(|e| e.to_string())?.as_bytes())?;
    Ok(imported)
}

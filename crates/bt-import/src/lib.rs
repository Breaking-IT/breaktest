//! Converts a JMeter or BreakTest JMX into a BreakTest Engine plan.
//!
//! `jmx` reads the file into a tree; `registry` says what each element is; `convert` builds
//! the plan as data and `bt_plan::write` turns it into YAML. Nothing is dropped silently:
//! an element that is not converted is listed in the [`Report`].

pub mod convert;
pub mod har_project;
pub mod jmx;
pub mod k6;
pub mod registry;
pub mod report;

pub use convert::{Imported, convert};
pub use report::Report;

use std::path::{Path, PathBuf};

/// A new folder beside `source` for its converted plan: `<name>-plan`, or `<name>-plan-2`, …
/// when that exists. The JMX itself is never written.
pub fn folder_beside(source: &Path) -> PathBuf {
    let stem = source.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "imported".into());
    let dir = source.parent().unwrap_or(Path::new("."));
    std::iter::once(format!("{stem}-plan"))
        .chain((2..).map(|n| format!("{stem}-plan-{n}")))
        .map(|name| dir.join(name))
        .find(|path| !path.exists())
        .expect("a free folder name")
}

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

/// Converts `source` into a new folder beside it (`folder_beside`) as a TypeScript project;
/// returns the project's `breaktest.config.ts` with what was imported.
pub fn import_typescript_beside(source: &Path) -> Result<(PathBuf, Imported), String> {
    let out = folder_beside(source);
    let imported = import_typescript(source, &out)?;
    Ok((out.join("breaktest.config.ts"), imported))
}

/// Converts supported JMX semantics to a structured TypeScript project. Unsupported flow
/// steps/hooks fail before creating the destination, preserving the original JMX untouched.
pub fn import_typescript(source: &Path, out: &Path) -> Result<Imported, String> {
    if out.exists() { return Err(format!("{} exists; give a new folder", out.display())); }
    let read = jmx::read(source)?;
    let name = source.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Imported".into());
    let imported = convert(&read, source.parent(), &name);
    let typescript = bt_recorder::typescript::from_yaml(&imported.yaml)?;
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    std::fs::write(out.join("breaktest.config.ts"), typescript).map_err(|e| e.to_string())?;
    for (relative, bytes) in &imported.files {
        let path = out.join(relative);
        if let Some(parent) = path.parent() { std::fs::create_dir_all(parent).map_err(|e| e.to_string())?; }
        std::fs::write(path, bytes).map_err(|e| e.to_string())?;
    }
    std::fs::write(out.join("import-report.json"), serde_json::to_vec_pretty(&imported.report).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    Ok(imported)
}

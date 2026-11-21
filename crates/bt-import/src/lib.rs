//! Converts a JMeter or BreakTest JMX into a BreakTest TypeScript project.
//!
//! `jmx` reads the file into a tree; `registry` says what each element is; `convert` builds
//! the plan as data and `bt_recorder::typescript` prints it as a TypeScript project. Nothing
//! is dropped silently: an element that is not converted is listed in the [`Report`].

pub mod convert;
pub mod har_project;
pub mod jmx;
pub mod k6;
pub mod registry;
pub mod report;

pub use convert::{Imported, convert};
pub use har_project::import_typescript_into;
pub use report::Report;

use std::path::{Path, PathBuf};

/// A new folder beside `source` for its converted plan: `<name>-plan`, or `<name>-plan-2`, …
/// when that exists. The JMX itself is never written.
pub fn folder_beside(source: &Path) -> PathBuf {
    let stem = source
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "imported".into());
    let dir = source.parent().unwrap_or(Path::new("."));
    std::iter::once(format!("{stem}-plan"))
        .chain((2..).map(|n| format!("{stem}-plan-{n}")))
        .map(|name| dir.join(name))
        .find(|path| !path.exists())
        .expect("a free folder name")
}

/// Converts `source` into a new folder beside it (`folder_beside`) as a TypeScript project;
/// returns the project's `breaktest.config.ts` with what was imported.
pub fn import_typescript_beside(source: &Path) -> Result<(PathBuf, Imported), String> {
    let out = folder_beside(source);
    let imported = import_typescript(source, &out)?;
    Ok((out.join("breaktest.config.ts"), imported))
}

/// Converts a JMX into a TypeScript project in `out`, which must not exist. What TypeScript
/// cannot say as the JMX did is written as code that runs, or left out, with a `TODO(bt import)`
/// or `REVIEW(bt import)` comment at its place and an entry in the report's `manual`; the import
/// fails only for a JMX it cannot read.
pub fn import_typescript(source: &Path, out: &Path) -> Result<Imported, String> {
    if out.exists() {
        return Err(format!("{} exists; give a new folder", out.display()));
    }
    let mut imported = read_jmx(source)?;
    let hints = hints(&imported);
    let emitted = bt_recorder::typescript::emit_project(&imported.plan, &hints)?;
    imported.report.manual = emitted.manual;
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    std::fs::write(out.join("breaktest.config.ts"), emitted.source).map_err(|e| e.to_string())?;
    for (relative, bytes) in &imported.files {
        // A script's stand-in: the TypeScript says what is left to translate.
        if hints.scripts.contains_key(relative) {
            continue;
        }
        let path = out.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, bytes).map_err(|e| e.to_string())?;
    }
    bt_plan::editor_support::enable(out)?;
    std::fs::write(
        out.join("import-report.json"),
        serde_json::to_vec_pretty(&imported.report).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok(imported)
}

fn read_jmx(source: &Path) -> Result<Imported, String> {
    let read = jmx::read(source)?;
    let name = source
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Imported".into());
    let imported = convert(&read, source.parent(), &name);
    if imported.report.flows == 0 {
        return Err(format!(
            "{} has no enabled thread group: there is no flow to convert",
            source.display()
        ));
    }
    Ok(imported)
}

/// What the TypeScript printer needs to know beyond the plan: where each script came from, and
/// what was left out outside the flows.
pub fn hints(imported: &Imported) -> bt_recorder::typescript::Hints {
    let scripts = imported
        .report
        .scripts
        .iter()
        .map(|script| {
            let stem = script
                .file
                .rsplit_once('.')
                .map(|(stem, _)| stem.trim_end_matches(".jmeter"))
                .unwrap_or(&script.file);
            let hint = bt_recorder::typescript::ScriptHint {
                original: script.file.clone(),
                language: script.language.clone(),
                lines: script.lines,
                element: script.element.clone(),
                name: script.name.clone(),
            };
            (format!("{stem}.js"), hint)
        })
        .collect();
    bt_recorder::typescript::Hints {
        scripts,
        comments: imported.comments.clone(),
    }
}

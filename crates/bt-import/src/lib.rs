//! Every conversion into a BreakTest TypeScript project: HAR recordings ([`har`]) and curl
//! commands ([`curl`]), with the correlation of dynamic values ([`correlate`]) and the store of
//! what was recorded for each request ([`recorded`]); JMeter and BreakTest JMX plans
//! ([`jmx`], [`registry`], [`convert`]); and k6 scripts ([`k6`]).
//!
//! The converters build the plan as data; `bt_codegen` prints it as TypeScript. A recording
//! (HAR or curl) always becomes a flow module `flows/<id>.ts` of a project, a new one or an open
//! one, see [`har_project`]. Nothing is dropped silently: what is not converted is listed in a
//! note or in the JMX [`Report`].

pub mod convert;
pub mod correlate;
pub mod curl;
mod error;
pub mod har;
pub mod har_project;
pub mod jmx;
pub mod k6;
pub(crate) mod percent;
pub mod recorded;
pub mod registry;
pub mod report;

pub use convert::{Imported, convert};
pub use error::Error;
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
    free_folder(source.parent().unwrap_or(Path::new(".")), &stem)
}

/// A new folder in `dir` for the plan `name`: `<name>-plan`, or `<name>-plan-2`, … when that
/// exists.
pub fn free_folder(dir: &Path, name: &str) -> PathBuf {
    std::iter::once(format!("{name}-plan"))
        .chain((2..).map(|n| format!("{name}-plan-{n}")))
        .map(|folder| dir.join(folder))
        .find(|path| !path.exists())
        .expect("a free folder name")
}

/// Converts `source` into a new folder beside it (`folder_beside`) as a TypeScript project;
/// returns the project's `breaktest.config.ts` with what was imported.
pub fn import_typescript_beside(source: &Path) -> Result<(PathBuf, Imported), Error> {
    let out = folder_beside(source);
    let imported = import_typescript(source, &out)?;
    Ok((out.join("breaktest.config.ts"), imported))
}

/// Converts a JMX into a TypeScript project in `out`, which must not exist. What TypeScript
/// cannot say as the JMX did is written as code that runs, or left out, with a `TODO(bt import)`
/// or `REVIEW(bt import)` comment at its place and an entry in the report's `manual`; the import
/// fails only for a JMX it cannot read.
pub fn import_typescript(source: &Path, out: &Path) -> Result<Imported, Error> {
    if out.exists() {
        return Err(Error::AlreadyExists {
            path: out.to_owned(),
            detail: "exists; give a new folder",
        });
    }
    let mut imported = read_jmx(source, "")?;
    let hints = hints(&imported);
    let emitted = bt_codegen::emit_project(&bt_codegen::ir::decode(&imported.plan)?, &hints)?;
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

fn read_jmx(source: &Path, namespace: &str) -> Result<Imported, Error> {
    let read = jmx::read(source)?;
    let name = source
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Imported".into());
    let prefix = convert::recording_prefix(namespace);
    let mut imported = convert::convert_for_project(&read, source.parent(), &name, &prefix);
    // Module expansion can produce several call sites for one original exchange.
    // Each gets its own request id. Also keep uncited exchanges from selected captures.
    let mut linked = vec![false; read.history.len()];
    for (_, index) in &imported.recording_links {
        linked[*index] = true;
    }
    for (index, _) in linked.iter().enumerate().filter(|(_, used)| !**used) {
        imported.recording_links.push((
            convert::recording_id(&prefix, imported.recording_links.len()),
            index,
        ));
    }
    for (id, index) in &imported.recording_links {
        let mut record = read.history[*index].clone();
        record.id.clone_from(id);
        for (file, bytes) in recorded::files(std::slice::from_ref(&record))? {
            imported
                .files
                .push((format!("recorded/history/{file}"), bytes));
        }
    }
    if imported.report.flows == 0 {
        return Err(format!(
            "{} has no enabled thread group: there is no flow to convert",
            source.display()
        )
        .into());
    }
    Ok(imported)
}

/// What the TypeScript printer needs to know beyond the plan: where each script came from, and
/// what was left out outside the flows.
pub fn hints(imported: &Imported) -> bt_codegen::Hints {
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
            let hint = bt_codegen::ScriptHint {
                original: script.file.clone(),
                language: script.language.clone(),
                lines: script.lines,
                element: script.element.clone(),
                name: script.name.clone(),
            };
            (format!("{stem}.js"), hint)
        })
        .collect();
    bt_codegen::Hints {
        scripts,
        comments: imported.comments.clone(),
    }
}

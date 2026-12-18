//! Every conversion into a BreakTest TypeScript project: HAR recordings ([`har`]) and curl
//! commands ([`curl`]), with the correlation of dynamic values ([`correlate`]) and the store of
//! what was recorded for each request ([`recorded`]); JMeter and BreakTest JMX plans
//! ([`jmx`], [`registry`], [`convert`]); NeoLoad projects, by way of a BreakTest JMX
//! ([`neoload`]); k6 scripts ([`k6`]); and Playwright tests ([`playwright`]).
//!
//! The converters build the plan as data; `bt_codegen` prints it as TypeScript. A recording
//! (HAR or curl) always becomes a flow module `flows/<id>.ts` of a project, a new one or an open
//! one, see [`har_project`]. Nothing is dropped silently: what is not converted is listed in a
//! note or in the JMX [`Report`].

pub mod btz;
pub mod convert;
pub mod correlate;
pub mod curl;
mod error;
pub mod har;
pub mod har_project;
pub mod jmx;
pub mod k6;
pub mod neoload;
pub mod openapi;
pub(crate) mod percent;
pub mod playwright;
pub mod recorded;
pub mod registry;
pub mod report;
mod traces;
pub mod validation;

pub use bt_codegen::Traceparent;
pub use convert::{Imported, convert};
pub use error::Error;
pub use har_project::{import_typescript_into, import_typescript_into_with_traces};
pub use report::Report;

use std::path::{Path, PathBuf};

/// Called once per conversion, only when a traceparent request header is present.
pub type TracePrompt = fn() -> Traceparent;

/// Apply one choice to generated TypeScript calls being pasted into a flow.
pub fn apply_trace_choice(calls: &mut [String], ask: TracePrompt) -> Result<(), String> {
    let mut choice = None;
    let groups = bt_codegen::TraceGroups::default();
    for call in calls {
        traces::apply(call, &groups, || *choice.get_or_insert_with(ask))?;
    }
    Ok(())
}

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

/// Converts a JMX, or a NeoLoad project (see [`neoload::is_project`]), into a TypeScript
/// project in `out`, which must not exist: `breaktest.config.ts`, each flow a module in `flows/`,
/// and what the flows share in `flows/shared.ts`. What TypeScript cannot say as the JMX did is written
/// as code that runs, or left out, with a `TODO(bt import)` or `REVIEW(bt import)` comment at
/// its place and an entry in the report's `manual`; the import fails only for a source it
/// cannot read.
pub fn import_typescript(source: &Path, out: &Path) -> Result<Imported, Error> {
    import_typescript_with_traces(source, out, crate::Traceparent::default)
}

pub fn import_typescript_with_traces(
    source: &Path,
    out: &Path,
    ask: crate::TracePrompt,
) -> Result<Imported, Error> {
    import_project(source, out, &neoload::Options::default(), ask)
}

/// Converts a NeoLoad project into a TypeScript project in `out`, as [`import_typescript`]
/// does, with the choice of User Paths and timeouts in `options`.
pub fn import_neoload(
    source: &Path,
    out: &Path,
    options: &neoload::Options,
) -> Result<Imported, Error> {
    import_neoload_with_traces(source, out, options, crate::Traceparent::default)
}

pub fn import_neoload_with_traces(
    source: &Path,
    out: &Path,
    options: &neoload::Options,
    ask: crate::TracePrompt,
) -> Result<Imported, Error> {
    if !neoload::is_project(source) {
        return Err(format!(
            "{} is not a NeoLoad project: give its .nlp file, its folder, or a ZIP of it",
            source.display()
        )
        .into());
    }
    import_project(source, out, options, ask)
}

fn import_project(
    source: &Path,
    out: &Path,
    options: &neoload::Options,
    ask: TracePrompt,
) -> Result<Imported, Error> {
    if out.exists() {
        return Err(Error::AlreadyExists {
            path: out.to_owned(),
            detail: "exists; give a new folder",
        });
    }
    let mut imported = read_jmx(source, "", options)?;
    let mut hints = hints(&imported);
    let decoded = bt_codegen::ir::decode(&imported.plan)?;
    hints.traceparent = decoded.traceparent(ask);
    let emitted = bt_codegen::emit_files(&decoded, &hints, "flows")?;
    imported.report.manual = emitted.manual;
    std::fs::create_dir_all(out.join("flows")).map_err(|e| e.to_string())?;
    std::fs::write(out.join("breaktest.config.ts"), emitted.config).map_err(|e| e.to_string())?;
    for (relative, source) in &emitted.modules {
        std::fs::write(out.join(relative), source).map_err(|e| e.to_string())?;
    }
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

/// Reads a JMX or a BreakTest archive, or converts a NeoLoad project into a JMX with
/// `options`. What the NeoLoad project holds that the JMX does not carry comes back as notes.
pub fn read_source(
    source: &Path,
    options: &neoload::Options,
) -> Result<(jmx::Source, Vec<neoload::Note>), Error> {
    if !neoload::is_project(source) {
        return Ok((jmx::read(source)?, Vec::new()));
    }
    let converted = neoload::read(source, options)?;
    let mut read = jmx::read_bytes(converted.jmx.as_bytes())?;
    read.archive = converted.files;
    // NeoLoad's recordings, linked by the uid each sampler names as its exchange id.
    read.correlated = true;
    for (uid, recording) in converted.recordings {
        let headers = recording
            .response
            .headers
            .iter()
            .filter_map(|h| h.split_once(':'))
            .map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned()))
            .collect();
        let history_index = read.history.len();
        read.recorded.insert(
            uid,
            jmx::Recorded {
                history_index,
                headers,
                body: None,
            },
        );
        read.history.push(recording);
    }
    Ok((read, converted.notes))
}

fn read_jmx(source: &Path, namespace: &str, options: &neoload::Options) -> Result<Imported, Error> {
    let (read, notes) = read_source(source, options)?;
    let name = source
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Imported".into());
    let prefix = convert::recording_prefix(namespace);
    let mut imported = convert::convert_for_project(&read, source.parent(), &name, &prefix);
    for note in notes {
        let outcome = if note.review {
            report::Outcome::Review(note.reason)
        } else {
            report::Outcome::Unsupported(note.reason)
        };
        imported.report.record(&note.element, &note.path, outcome);
    }
    // Module expansion can produce several call sites for one original exchange.
    // Each gets its own request id. Also keep uncited exchanges from selected captures.
    let mut linked = vec![read.correlated; read.history.len()];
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
            "{} has no enabled thread group or User Path: there is no flow to convert",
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
        ..Default::default()
    }
}

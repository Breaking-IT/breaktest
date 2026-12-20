//! Every conversion into a BreakTest TypeScript project: HAR recordings ([`har`]) and curl
//! commands ([`curl`]), with the correlation of dynamic values ([`correlate`]) and the store of
//! what was recorded for each request ([`recorded`]); JMeter and BreakTest JMX plans
//! ([`jmx`], [`registry`], [`convert`]); NeoLoad projects, by way of a BreakTest JMX
//! ([`neoload`]); Gatling directories ([`gatling`]); k6 scripts ([`k6`]); and Playwright tests ([`playwright`]).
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
pub mod gatling;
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
pub use har_project::{
    import_typescript_into, import_typescript_into_with_progress,
    import_typescript_into_with_traces,
};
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

/// Reports the current conversion stage and the number of items completed.
/// A zero total means the stage has no known item count.
#[derive(Clone, Copy)]
pub struct ImportProgress<'a>(pub &'a dyn Fn(&'static str, usize, usize));

impl ImportProgress<'_> {
    pub const SILENT: Self = Self(&|_, _, _| {});
    pub fn stage(self, label: &'static str) {
        (self.0)(label, 0, 0);
    }
    pub fn count(self, label: &'static str, done: usize, total: usize) {
        // Keep IPC bounded even when a project has thousands of recorded files.
        if total > 0 && (done == total || done.is_multiple_of(total.div_ceil(200))) {
            (self.0)(label, done, total);
        }
    }
}

/// Converts a JMX, NeoLoad project or Gatling source directory into a TypeScript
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
    import_typescript_with_progress(source, out, ask, ImportProgress::SILENT)
}

pub fn import_typescript_with_progress(
    source: &Path,
    out: &Path,
    ask: TracePrompt,
    progress: ImportProgress<'_>,
) -> Result<Imported, Error> {
    import_project(source, out, &neoload::Options::default(), ask, progress)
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
    import_project(source, out, options, ask, ImportProgress::SILENT)
}

fn import_project(
    source: &Path,
    out: &Path,
    options: &neoload::Options,
    ask: TracePrompt,
    progress: ImportProgress<'_>,
) -> Result<Imported, Error> {
    if out.exists() {
        return Err(Error::AlreadyExists {
            path: out.to_owned(),
            detail: "exists; give a new folder",
        });
    }
    let mut imported = read_project(source, "", options, progress)?;
    progress.stage("Generating TypeScript");
    let hints = hints(&imported);
    let decoded = bt_codegen::ir::decode(&imported.plan)?;
    let hints = bt_codegen::Hints {
        traceparent: decoded.traceparent(ask),
        ..hints
    };
    let emitted = bt_codegen::emit_files(&decoded, &hints, "flows")?;
    imported.report.manual = emitted.manual;
    std::fs::create_dir_all(out.join("flows")).map_err(|e| e.to_string())?;
    std::fs::write(out.join("breaktest.config.ts"), emitted.config).map_err(|e| e.to_string())?;
    for (relative, source) in &emitted.modules {
        std::fs::write(out.join(relative), source).map_err(|e| e.to_string())?;
    }
    let total = imported.files.len();
    progress.count("Writing project files", 0, total);
    for (index, (relative, bytes)) in imported.files.iter().enumerate() {
        // A script's stand-in: the TypeScript says what is left to translate.
        if hints.scripts.contains_key(relative) {
            progress.count("Writing project files", index + 1, total);
            continue;
        }
        let path = out.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, bytes).map_err(|e| e.to_string())?;
        progress.count("Writing project files", index + 1, total);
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
    read_source_with_progress(source, options, ImportProgress::SILENT)
}

fn read_source_with_progress(
    source: &Path,
    options: &neoload::Options,
    progress: ImportProgress<'_>,
) -> Result<(jmx::Source, Vec<neoload::Note>), Error> {
    if !neoload::is_project(source) {
        return Ok((jmx::read_with_progress(source, progress)?, Vec::new()));
    }
    let converted = neoload::read_with_progress(source, options, progress)?;
    progress.stage("Building the test plan");
    let mut read = jmx::read_bytes(converted.jmx.as_bytes())?;
    read.archive = converted.files;
    // NeoLoad's recordings, linked by the uid each sampler names as its exchange id.
    read.from_neoload = true;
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

fn read_project(
    source: &Path,
    namespace: &str,
    options: &neoload::Options,
    progress: ImportProgress<'_>,
) -> Result<Imported, Error> {
    progress.stage("Reading the project");
    if source.is_dir() && !neoload::is_project(source) {
        return gatling::read_with_progress(source, progress);
    }
    let (read, notes) = read_source_with_progress(source, options, progress)?;
    progress.stage("Converting flows and requests");
    let name = source
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Imported".into());
    let prefix = convert::recording_prefix(&read, namespace);
    let mut imported =
        convert::convert_for_project(&read, source.parent(), &name, &prefix, progress);
    if read.from_neoload {
        convert::neoload_headers(&mut imported.plan);
    }
    promote_csv(&mut imported.plan, "default", "/steps");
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
    let mut linked = vec![read.from_neoload; read.history.len()];
    for (_, index) in &imported.recording_links {
        linked[*index] = true;
    }
    for (index, _) in linked.iter().enumerate().filter(|(_, used)| !**used) {
        imported.recording_links.push((
            convert::recording_id(&prefix, imported.recording_links.len()),
            index,
        ));
    }
    let total = imported.recording_links.len();
    progress.count("Preparing recordings", 0, total);
    for (i, (id, index)) in imported.recording_links.iter().enumerate() {
        let mut record = read.history[*index].clone();
        record.id.clone_from(id);
        for (file, bytes) in recorded::files(std::slice::from_ref(&record))? {
            imported
                .files
                .push((format!("recorded/history/{file}"), bytes));
        }
        progress.count("Preparing recordings", i + 1, total);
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

/// A new profile can own the leading CSV reads shared by every flow. Keep reads
/// local when a source is used again, since separate cursors would replay rows.
fn promote_csv(plan: &mut serde_json::Value, profile: &str, path: &str) {
    use serde_json::Value;

    fn count_reads<'a>(value: &'a Value, counts: &mut std::collections::HashMap<&'a str, usize>) {
        match value {
            Value::Array(items) => items.iter().for_each(|item| count_reads(item, counts)),
            Value::Object(map) => {
                if let Some(file) = value["csv"]["file"].as_str() {
                    *counts.entry(file).or_default() += 1;
                }
                map.values().for_each(|item| count_reads(item, counts));
            }
            _ => {}
        }
    }

    let Some(flows) = plan["flows"].as_object() else {
        return;
    };
    let Some(first) = flows
        .values()
        .next()
        .and_then(|f| f.pointer(path))
        .and_then(Value::as_array)
    else {
        return;
    };
    if first.first().is_none_or(|step| step.get("csv").is_none()) {
        return;
    }
    let mut reads = std::collections::HashMap::new();
    count_reads(&plan["flows"], &mut reads);
    count_reads(&plan["shared"], &mut reads);
    let mut files = plan["profiles"][profile]["files"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut count = 0;
    for step in first {
        let Some(file) = step["csv"]["file"].as_str() else {
            break;
        };
        if file.is_empty()
            || file.contains("${")
            || step.get("enabled").is_some()
            || files
                .iter()
                .any(|entry| entry == file || entry["file"] == file)
            || reads.get(file) != Some(&flows.len())
            || !flows
                .values()
                .all(|flow| flow.pointer(path).and_then(|s| s.get(count)) == Some(step))
        {
            break;
        }
        files.push(step["csv"].clone());
        count += 1;
    }
    if count > 0 {
        for flow in plan["flows"].as_object_mut().unwrap().values_mut() {
            flow.pointer_mut(path)
                .unwrap()
                .as_array_mut()
                .unwrap()
                .drain(..count);
        }
        plan["profiles"][profile]["files"] = files.into();
    }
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

#[cfg(test)]
mod tests {
    use super::promote_csv;
    use serde_json::json;

    #[test]
    fn only_a_common_single_read_moves_to_the_profile() {
        let common = json!({"csv": {"file": "users.csv", "advance": "user"}});
        let local = json!({"csv": {"file": "orders.csv"}});
        let mut plan = json!({
            "profiles": {"default": {"files": ["regions.csv"]}},
            "flows": {"a": {"steps": [common, local]}, "b": {"steps": [common]}}
        });
        promote_csv(&mut plan, "default", "/steps");
        assert_eq!(
            plan["profiles"]["default"]["files"],
            json!(["regions.csv", common["csv"]])
        );
        assert_eq!(plan["flows"]["a"]["steps"], json!([local]));
        assert_eq!(plan["flows"]["b"]["steps"], json!([]));

        plan["flows"] = json!({"a": {"steps": [local, {"transaction": {"steps": [local]}}]}});
        let before = plan.clone();
        promote_csv(&mut plan, "default", "/steps");
        assert_eq!(plan, before);
    }
}

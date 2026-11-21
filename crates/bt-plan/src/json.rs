//! Plans as JSON: the form a TypeScript project's configuration is lowered into, and what a
//! packed TypeScript project (`.btz`) holds as `breaktest.resolved.json`.
//!
//! [`from_json`] is the loader for plan data that is not a file of a project: it decodes the
//! data into the plan model and runs the same static checks a TypeScript project's resolved
//! plan gets ([`crate::validate::validate`]). [`script_flow`] and [`flow_script`] build the
//! flow a TypeScript flow becomes (its `"use flow"` script), for tests that run flows without a
//! project. [`decode`] also reads the importers' plans into the import representation of
//! `bt-codegen`, with the same messages.

use crate::diag::Severity;
use crate::load::Loaded;
use serde_json::{Value, json};
use std::path::Path;

/// The name of the resolved plan in a packed TypeScript project.
pub const RESOLVED: &str = "breaktest.resolved.json";
/// The package metadata next to it: required secret bindings, modules and checksums.
pub const PROJECT_METADATA: &str = "breaktest.project.json";

/// A plan given as JSON data, decoded and checked as a TypeScript project's plan is. `path`
/// is where the plan stands: relative files it names (CSV data, bodies, uploads) are resolved
/// from its folder, and diagnostics name it. Nothing is read from `path` itself.
pub fn from_json(path: &Path, plan: &Value) -> Loaded {
    let mut loaded = decoded(path, plan.clone());
    crate::finish_checks(&mut loaded);
    loaded
}

/// As [`from_json`], for JSON text; text that is not JSON is an error diagnostic.
pub fn from_json_text(path: &Path, text: &str) -> Loaded {
    let mut loaded = match serde_json::from_str::<Value>(text) {
        Ok(plan) => decoded(path, plan),
        Err(e) => not_json(path, &e),
    };
    crate::finish_checks(&mut loaded);
    loaded
}

/// Decodes data as `T` (the plan model, or another model built on its types), without the
/// static checks: the error says which place in the data does not fit, for example
/// `profiles.local.http: unknown field \`cache\``. For producers that build a plan as data
/// (the importers).
pub fn decode<T: serde::de::DeserializeOwned>(plan: &Value) -> Result<T, String> {
    crate::load::decode_value(plan.clone()).map_err(|(path, message)| {
        if path.is_empty() {
            message
        } else {
            format!("{}: {message}", crate::diag::display_path(&path))
        }
    })
}

/// The flow a TypeScript flow becomes in the plan: its `script` is `source`, a flow script,
/// for example from [`flow_script`].
pub fn script_flow(source: &str) -> Value {
    json!({ "script": { "inline": source } })
}

/// A `"use flow"` script whose `main(vu)` runs `body`, as a TypeScript flow's code runs:
/// `flow_script("await vu.get('/');")`.
pub fn flow_script(body: &str) -> String {
    format!("\"use flow\";\nasync function main(vu) {{\n{body}\n}}\n")
}

/// Loads the resolved plan of a packed TypeScript project (`<archive>/breaktest.resolved.json`)
/// with the secret bindings its metadata requires; not yet checked.
pub(crate) fn load_resolved(path: &Path) -> Loaded {
    let mut loaded = match crate::archive::read(path) {
        Err(e) => {
            let mut loaded = Loaded::empty_for(path);
            loaded.report(
                Severity::Error,
                "unreadable-file",
                0,
                &[],
                format!("cannot read file: {e}"),
            );
            loaded
        }
        Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
            Ok(plan) => decoded(path, plan),
            Err(e) => not_json(path, &e),
        },
    };
    let metadata = path.with_file_name(PROJECT_METADATA);
    if crate::archive::is_file(&metadata) {
        let names = crate::archive::read(&metadata)
            .map_err(|e| e.to_string())
            .and_then(|bytes| {
                let value: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                serde_json::from_value::<Vec<String>>(
                    value
                        .get("requiredSecretBindings")
                        .cloned()
                        .unwrap_or(json!([])),
                )
                .map_err(|e| e.to_string())
            });
        match names {
            Ok(names) => loaded.required_secrets = names,
            Err(message) => loaded.report(
                Severity::Error,
                "archive",
                0,
                &[],
                format!("invalid TypeScript package metadata: {message}"),
            ),
        }
    }
    loaded
}

fn decoded(path: &Path, plan: Value) -> Loaded {
    let mut loaded = Loaded::empty_for(path);
    loaded.plan = loaded.decode_value(0, plan);
    loaded
}

/// The text a flow's script starts with: the engine runs only scripts that start with it (what
/// a TypeScript flow becomes, see [`script_flow`]).
pub const FLOW_MARKER: &str = "\"use flow\"";

fn not_json(path: &Path, error: &serde_json::Error) -> Loaded {
    let mut loaded = Loaded::empty_for(path);
    loaded.diagnostics.push(crate::Diagnostic {
        severity: Severity::Error,
        code: "json-syntax",
        message: format!("not valid JSON: {error}"),
        file: path.to_path_buf(),
        line: error.line(),
        column: error.column(),
        path: String::new(),
    });
    loaded
}

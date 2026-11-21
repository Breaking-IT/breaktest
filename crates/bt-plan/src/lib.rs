//! Plan format: the plan model, loading TypeScript and packed projects, and static checks.

pub mod archive;
pub mod diag;
pub mod duration;
pub mod functions;
pub mod json;
pub mod load;
pub mod model;
pub mod pack;
pub mod pattern;
pub mod template;
pub mod sse;
pub mod validate;
pub mod values;

pub use diag::{Diagnostic, Severity};
pub use json::{from_json, from_json_text};
pub use load::{Buffers, Loaded, load, load_buffers, load_text};

/// Loads a TypeScript project (its folder or `breaktest.config.ts`) or a packed project, and
/// runs every static check on it.
pub fn check(path: &std::path::Path) -> Loaded {
    finish(load(path))
}

/// As [`check`], with unsaved text for the project's `breaktest.config.ts`.
pub fn check_text(path: &std::path::Path, text: &str) -> Loaded {
    finish(load_text(path, Some(text)))
}

/// As [`check`], with unsaved editor text for any of the project's files.
pub fn check_buffers(path: &std::path::Path, buffers: Buffers) -> Loaded {
    finish(load_buffers(path, buffers))
}

fn finish(mut loaded: Loaded) -> Loaded {
    finish_checks(&mut loaded);
    loaded
}

/// Every static check, diagnostics in file order and each once.
pub(crate) fn finish_checks(loaded: &mut Loaded) {
    validate::validate(loaded);
    loaded.diagnostics.sort_by(|a, b| (&a.file, a.line, a.column, a.severity, a.code, &a.message).cmp(&(&b.file, b.line, b.column, b.severity, b.code, &b.message)));
    loaded.diagnostics.dedup();
}

/// The JSON Schema of the plan data (what a project's configuration resolves to).
pub fn schema() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(model::Plan)).expect("schema")
}

pub mod condition;

pub mod editor_support;
pub mod starter_project;
pub mod typescript;

//! Plan format: the YAML model, loading with includes, and static checks.

pub mod archive;
pub mod diag;
pub mod duration;
pub mod functions;
pub mod load;
pub mod model;
pub mod outline;
pub mod pack;
pub mod pattern;
pub mod source;
pub mod template;
pub mod validate;
pub mod write;

pub use diag::{Diagnostic, Severity};
pub use load::{Loaded, load, load_text};

/// Loads a plan and runs every static check on it.
pub fn check(path: &std::path::Path) -> Loaded {
    let mut loaded = load(path);
    validate::validate(&mut loaded);
    loaded.diagnostics.sort_by(|a, b| (&a.file, a.line, a.column, a.severity).cmp(&(&b.file, b.line, b.column, b.severity)));
    loaded
}

/// As [`check`], for text that is being edited and may not be saved yet.
pub fn check_text(path: &std::path::Path, text: &str) -> Loaded {
    let mut loaded = load_text(path, Some(text));
    validate::validate(&mut loaded);
    loaded.diagnostics.sort_by(|a, b| (&a.file, a.line, a.column, a.severity).cmp(&(&b.file, b.line, b.column, b.severity)));
    loaded
}

/// The JSON Schema of the plan format, for editors.
pub fn schema() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(model::Plan)).expect("schema")
}

/// The JSON Schema of an included file.
pub fn fragment_schema() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(model::Fragment)).expect("schema")
}

pub mod condition;

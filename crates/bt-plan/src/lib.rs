//! Plan format: the YAML model, loading with includes, and static checks.

pub mod archive;
pub mod diag;
pub mod duration;
pub mod functions;
pub mod include;
pub mod load;
pub mod model;
pub mod outline;
pub mod pack;
pub mod pattern;
pub mod profile_variables;
pub mod source;
pub mod template;
pub mod validate;
pub mod values;
pub mod write;

pub use diag::{Diagnostic, Severity};
pub use load::{Buffers, Loaded, load, load_buffers, load_text};

/// Loads a plan, or a project folder, and runs every static check on it.
pub fn check(path: &std::path::Path) -> Loaded {
    finish(load(path))
}

/// As [`check`], for text that is being edited and may not be saved yet.
pub fn check_text(path: &std::path::Path, text: &str) -> Loaded {
    finish(load_text(path, Some(text)))
}

/// As [`check`], with unsaved editor text for any of the plan's files.
pub fn check_buffers(path: &std::path::Path, buffers: Buffers) -> Loaded {
    finish(load_buffers(path, buffers))
}

fn finish(mut loaded: Loaded) -> Loaded {
    validate::validate(&mut loaded);
    loaded.diagnostics.sort_by(|a, b| (&a.file, a.line, a.column, a.severity, a.code, &a.message).cmp(&(&b.file, b.line, b.column, b.severity, b.code, &b.message)));
    // A shared block that is also included is checked twice.
    loaded.diagnostics.dedup();
    loaded
}

/// The JSON Schema of the plan format, for editors.
pub fn schema() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(model::Plan)).expect("schema")
}

/// The JSON Schema of a flow file in a project's `flows/` folder.
pub fn flow_schema() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(model::Flow)).expect("schema")
}

/// The JSON Schema of a header set file in a project's `shared/headers/` folder.
pub fn headers_schema() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(model::Map<String>)).expect("schema")
}

/// The JSON Schema of a shared transaction file, or an included file.
pub fn fragment_schema() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(model::Fragment)).expect("schema")
}

pub mod condition;

pub mod typescript;

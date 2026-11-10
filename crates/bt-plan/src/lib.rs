//! Plan format: the YAML model, loading with includes, and static checks.

pub mod diag;
pub mod duration;
pub mod load;
pub mod model;
pub mod source;
pub mod template;
pub mod validate;

pub use diag::{Diagnostic, Severity};
pub use load::{Loaded, load};

/// Loads a plan and runs every static check on it.
pub fn check(path: &std::path::Path) -> Loaded {
    let mut loaded = load(path);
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

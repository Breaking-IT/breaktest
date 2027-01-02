//! Plan format: the plan model, loading TypeScript and packed projects, and static checks.

pub mod archive;
pub mod check_server;
pub mod diag;
pub mod duration;
mod error;
pub mod folder;
pub mod functions;
pub mod json;
pub mod load;
pub mod model;
pub mod pack;
pub mod pattern;
pub mod request_name;
pub mod sse;
pub mod template;
pub mod unpack;
pub mod url_pattern;
pub mod validate;
pub mod values;

pub use diag::{Diagnostic, Severity};
pub use error::Error;
pub use json::{from_json, from_json_text};
pub use load::{Buffers, Loaded, load, load_buffers, load_text};

/// The product version this build states and compares (bt, Studio, its updater): the release's
/// version when the installer scripts build it (they set `BT_RELEASE_VERSION` to their
/// `--version`), else the workspace's Cargo.toml. Cargo rebuilds what reads it when the
/// variable changes (rustc records `option_env!` reads in its dep-info).
pub const VERSION: &str = match option_env!("BT_RELEASE_VERSION") {
    Some(version) if !version.is_empty() => version,
    _ => env!("CARGO_PKG_VERSION"),
};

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
    loaded.diagnostics.sort_by(|a, b| {
        (&a.file, a.line, a.column, a.severity, a.code, &a.message)
            .cmp(&(&b.file, b.line, b.column, b.severity, b.code, &b.message))
    });
    loaded.diagnostics.dedup();
}

/// The JSON Schema of the plan data (what a project's configuration resolves to), with the
/// types a flow's requests and pauses take in TypeScript (`Request`, `Think`), which the
/// plan itself does not hold.
pub fn schema() -> serde_json::Value {
    let mut generator = schemars::SchemaGenerator::default();
    let mut schema =
        serde_json::to_value(generator.root_schema_for::<model::Plan>()).expect("schema");
    generator.subschema_for::<model::Request>();
    generator.subschema_for::<model::Think>();
    let definitions = schema["$defs"].as_object_mut().expect("definitions");
    for (name, definition) in generator.take_definitions(true) {
        definitions.entry(name).or_insert(definition);
    }
    // Runtime capabilities are annotations, never fields in a project.
    schema["x-breaktest"]["capabilities"]["network"] = serde_json::json!({
        "list": true, "sourceIps": true, "strictSourceIps": true,
        "selection": "randomPerVirtualUser", "protocols": ["http", "ws", "sse", "udp"],
        "startupEvent": "sourceIps"
    });
    schema
}

pub mod editor_support;

/// Database-owned entries directly inside a project's results directory.
pub fn stored_result_entry(root: &std::path::Path, path: &std::path::Path) -> bool {
    let results = root.join("results");
    path.parent() == Some(results.as_path())
        && ((path.file_name().is_some_and(|n| n == "index.json")
            && results.join(".index.lock").is_file())
            || path.join("bundle.json").is_file()
            || path.join("data/bundle.json").is_file()
            || (path.join("run.json").is_file() && path.join("data/writer.lock").is_file()))
}
pub mod ts_syntax;
pub mod typescript;

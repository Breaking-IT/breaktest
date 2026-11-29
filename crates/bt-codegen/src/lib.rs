//! Writing TypeScript projects: the import representation ([`ir`]), the emitter that prints it
//! as a project ([`emit`]), the editing of an existing `breaktest.config.ts` ([`config`]), and
//! the starter project ([`starter`]). The importers in `bt-import` convert recordings and test
//! plans into plans as data in the shape of [`ir::Plan`], which [`ir::decode`] reads; this crate
//! is where they become TypeScript. The small syntax helpers (quoting,
//! identifiers) are `bt_plan::ts_syntax`, which the declaration files of `bt-plan` use too.

pub mod config;
pub mod emit;
mod error;
pub mod ir;
pub mod starter;

pub use emit::comment_text;
pub use emit::{
    Emitted, EmittedFiles, Hints, Manual, ScriptHint, Status, emit, emit_files, emit_project,
    flow_module, identifier, project_config,
};
pub use error::Error;

/// A plan variable named with this prefix is the secret after it: `${__bt_secret.API_KEY}` in a
/// template is written as `vu.secret("API_KEY")`. Importers use it for values a project keeps
/// as secrets; no plan names a variable so. [`SECRET_ENCODINGS`] name the secret encoded.
pub const SECRET_PREFIX: &str = "__bt_secret.";

/// How a secret stood in recorded text, with the prefix of its plan variable:
/// `${__bt_secret_url.API_KEY}` is `encodeURIComponent(vu.secret("API_KEY"))`.
pub const SECRET_ENCODINGS: [(&str, &str); 5] = [
    ("raw", "__bt_secret."),
    ("url", "__bt_secret_url."),
    ("form", "__bt_secret_form."),
    ("json", "__bt_secret_json."),
    ("html", "__bt_secret_html."),
];

/// The TypeScript that reads the secret a plan variable names, encoded as the variable says;
/// none for another variable.
pub fn secret_expression(variable: &str) -> Option<String> {
    let (kind, name) = SECRET_ENCODINGS
        .iter()
        .find_map(|(kind, prefix)| Some((*kind, variable.strip_prefix(prefix)?)))?;
    let read = format!("vu.secret({})", bt_plan::ts_syntax::quote(name));
    Some(match kind {
        "url" => format!("encodeURIComponent({read})"),
        "form" => format!("encodeURIComponent({read}).replace(/%20/g, \"+\")"),
        "json" => format!("JSON.stringify({read}).slice(1, -1)"),
        "html" => format!(
            "{read}.replace(/&/g, \"&amp;\").replace(/</g, \"&lt;\").replace(/>/g, \"&gt;\").replace(/\"/g, \"&quot;\")"
        ),
        _ => read,
    })
}

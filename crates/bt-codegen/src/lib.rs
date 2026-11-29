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
/// as secrets; no plan names a variable so. A secret the recording held encoded is
/// `${__bt_secret_<kind>.API_KEY}`, see [`secret_variable`].
pub const SECRET_PREFIX: &str = "__bt_secret.";

/// The plan variable of secret `name` encoded as `kind` says: `raw` (as it is), or an encoding
/// (`url`: percent-encoded, `json`: JSON-escaped, `html`: HTML-escaped) as its canonical form
/// does it (`encodeURIComponent`, `JSON.stringify`, `& < > "` as entities), optionally followed
/// by `-` and the hex of a JSON list of `[canonical, recorded]` pairs: the characters the
/// recording spelled otherwise, replaced in the canonical text.
pub fn secret_variable(kind: &str, name: &str) -> String {
    if kind == "raw" {
        format!("{SECRET_PREFIX}{name}")
    } else {
        format!("__bt_secret_{kind}.{name}")
    }
}

/// The kind and the name of a secret's plan variable.
pub fn secret_parts(variable: &str) -> Option<(&str, &str)> {
    if let Some(name) = variable.strip_prefix(SECRET_PREFIX) {
        return Some(("raw", name));
    }
    let (kind, name) = variable.strip_prefix("__bt_secret_")?.split_once('.')?;
    matches!(kind.split('-').next(), Some("url" | "json" | "html")).then_some((kind, name))
}

/// The encoding of a secret's kind: `raw`, `url`, `json` or `html`.
pub fn secret_encoding(kind: &str) -> &str {
    kind.split('-').next().unwrap_or(kind)
}

/// The `[canonical, recorded]` spellings of a kind.
fn spellings(kind: &str) -> Vec<(String, String)> {
    let Some((_, hex)) = kind.split_once('-') else {
        return Vec::new();
    };
    let bytes: Option<Vec<u8>> = (0..hex.len() / 2)
        .map(|i| u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok())
        .collect();
    bytes
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// The TypeScript that reads the secret a plan variable names, encoded as the variable says;
/// none for another variable.
pub fn secret_expression(variable: &str) -> Option<String> {
    let (kind, name) = secret_parts(variable)?;
    let read = format!("vu.secret({})", bt_plan::ts_syntax::quote(name));
    let mut code = match secret_encoding(kind) {
        "url" => format!("encodeURIComponent({read})"),
        "json" => format!("JSON.stringify({read}).slice(1, -1)"),
        "html" => format!(
            "{read}.replace(/&/g, \"&amp;\").replace(/</g, \"&lt;\").replace(/>/g, \"&gt;\").replace(/\"/g, \"&quot;\")"
        ),
        _ => read,
    };
    for (canonical, recorded) in spellings(kind) {
        code.push_str(&format!(
            ".split({}).join({})",
            bt_plan::ts_syntax::quote(&canonical),
            bt_plan::ts_syntax::quote(&recorded)
        ));
    }
    Some(code)
}

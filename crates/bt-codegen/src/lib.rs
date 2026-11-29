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
/// as secrets; no plan names a variable so.
pub const SECRET_PREFIX: &str = "__bt_secret.";

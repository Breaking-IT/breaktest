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
mod secret;
pub mod starter;

pub use emit::comment_text;
pub use emit::{
    Emitted, EmittedFiles, Hints, Manual, ScriptHint, Status, TraceGroups, Traceparent, emit,
    emit_files, emit_project, flow_module, flow_module_with_hints, identifier, project_config,
};
pub use error::Error;

pub use secret::{
    SECRET_KINDS, SECRET_PREFIX, secret_encoding, secret_expression, secret_kind, secret_parts,
    secret_spelling, secret_variable,
};

//! What Studio and the engine's check server (`bt check-server`) say to each other: one JSON
//! request per line on the server's standard input, one JSON reply per line on its standard
//! output. Evaluating a configuration needs V8, which only the engine has; the server keeps
//! it and the parsed modules of the last check ready between requests.

use crate::Buffers;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize)]
pub struct Request {
    /// The project's `breaktest.config.ts`.
    pub plan: PathBuf,
    /// Unsaved editor text, read instead of the files on disk.
    pub buffers: Buffers,
    /// Asks for the names of the tests the configuration resolves to, instead of the
    /// project's diagnostics.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tests: bool,
}

/// The reply to a [`Request`]: `diagnostics` to a check, `tests` when they were asked for, or
/// the `error` that kept the server from answering. The server writes the diagnostics
/// themselves (`D` is `Vec<Diagnostic>`); Studio hands them to its interface as they came.
#[derive(Serialize, Deserialize)]
pub struct Reply<D> {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<D>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl<D> Reply<D> {
    pub fn diagnostics(diagnostics: D) -> Self {
        Self {
            diagnostics: Some(diagnostics),
            tests: None,
            error: None,
        }
    }

    pub fn tests(tests: Vec<String>) -> Self {
        Self {
            diagnostics: None,
            tests: Some(tests),
            error: None,
        }
    }

    pub fn error(error: String) -> Self {
        Self {
            diagnostics: None,
            tests: None,
            error: Some(error),
        }
    }
}

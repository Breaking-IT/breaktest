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

/// The flows of a project that drive a browser, and the tests that run one of them: what
/// Studio needs to know to offer installing browser support before a run fails for it.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BrowserUse {
    pub flows: Vec<String>,
    pub tests: Vec<String>,
}

/// The reply to a [`Request`]: `diagnostics` to a check (with `browser` when the configuration
/// resolved, its lists empty when no flow drives a browser), `tests` when they were asked for, or the `error` that kept the server from
/// answering. The server writes the diagnostics
/// themselves (`D` is `Vec<Diagnostic>`); Studio hands them to its interface as they came.
#[derive(Serialize, Deserialize)]
pub struct Reply<D> {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<D>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser: Option<BrowserUse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl<D> Reply<D> {
    pub fn diagnostics(diagnostics: D) -> Self {
        Self {
            diagnostics: Some(diagnostics),
            tests: None,
            browser: None,
            error: None,
        }
    }

    pub fn tests(tests: Vec<String>) -> Self {
        Self {
            diagnostics: None,
            tests: Some(tests),
            browser: None,
            error: None,
        }
    }

    pub fn error(error: String) -> Self {
        Self {
            diagnostics: None,
            tests: None,
            browser: None,
            error: Some(error),
        }
    }
}

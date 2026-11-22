//! Why a project could not be written or a configuration could not be changed.

use std::{fmt, io, path::PathBuf};

/// An error at the public boundary of `bt-codegen`. The text of each variant is the message to
/// show, without a prefix.
#[derive(Debug)]
pub enum Error {
    /// The starter project's folder is already there.
    AlreadyExists { path: PathBuf },
    /// A file or folder could not be made: `action` says what was being done, as in
    /// `Cannot create`.
    Io {
        action: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    /// The project's `breaktest.config.ts` does not parse.
    Syntax { message: String },
    /// Anything else: plan data the printer cannot write, a configuration it cannot change.
    Invalid(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyExists { path } => write!(
                f,
                "{} already exists. Choose a different name or location.",
                path.display()
            ),
            Self::Io {
                action,
                path,
                source,
            } => write!(f, "{action} {}: {source}", path.display()),
            Self::Syntax { message } => write!(
                f,
                "{} does not parse ({message}); fix it first",
                bt_plan::typescript::MANIFEST
            ),
            Self::Invalid(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl From<String> for Error {
    fn from(message: String) -> Self {
        Self::Invalid(message)
    }
}

impl From<&str> for Error {
    fn from(message: &str) -> Self {
        Self::Invalid(message.to_owned())
    }
}

impl From<Error> for String {
    fn from(error: Error) -> Self {
        error.to_string()
    }
}

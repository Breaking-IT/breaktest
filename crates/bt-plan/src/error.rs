//! Why a plan archive could not be read or written, a project could not be packed, or editor
//! support could not be installed.

use crate::Diagnostic;
use std::{fmt, io, path::PathBuf};

/// An error at the public boundary of `bt-plan`. The text of each variant is the message to
/// show, without a prefix.
#[derive(Debug)]
pub enum Error {
    /// A file or folder could not be read or written.
    Io { path: PathBuf, source: io::Error },
    /// The archive file could not be read.
    ReadArchive { path: PathBuf, source: io::Error },
    /// The archive is a JMeter archive (it holds `testplan.jmx`): import it instead.
    JmeterArchive,
    /// The archive was packed in another format: repack the project.
    ArchiveFormat { format: u64, engine: String },
    /// The project does not resolve: one diagnostic per problem.
    Diagnostics(Vec<Diagnostic>),
    /// Anything else, an archive that is not readable or damaged among it.
    Invalid(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Self::ReadArchive { path, source } => {
                write!(f, "cannot read archive {}: {source}", path.display())
            }
            Self::JmeterArchive => f.write_str(
                "this is a JMeter archive (it holds testplan.jmx); convert it with `bt import-jmx`",
            ),
            Self::ArchiveFormat { format, engine } => write!(
                f,
                "the archive has format {format}; this engine reads format {} (packed by engine {engine}). Repack the TypeScript project with `bt pack`",
                crate::archive::FORMAT
            ),
            Self::Diagnostics(diagnostics) => {
                for (index, diagnostic) in diagnostics.iter().enumerate() {
                    if index > 0 {
                        f.write_str("\n")?;
                    }
                    write!(f, "{diagnostic}")?;
                }
                Ok(())
            }
            Self::Invalid(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } | Self::ReadArchive { source, .. } => Some(source),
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

//! Why a recording, curl command or JMeter plan could not be imported.

use std::{fmt, io, path::PathBuf};

/// An error at the public boundary of `bt-import`. The text of each variant is the message to
/// show, without a prefix.
#[derive(Debug)]
pub enum Error {
    /// A file or folder could not be read, written, made or removed: `action` says which, as
    /// in `cannot read`.
    Io {
        action: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    /// The import would replace `path`; `detail` says what to do, after the path.
    AlreadyExists { path: PathBuf, detail: &'static str },
    /// `path` is not the `breaktest.config.ts` of a TypeScript project.
    NotAProject { path: PathBuf },
    /// The folder of a new project already holds one: add the recording to it instead.
    AlreadyAProject { path: PathBuf },
    /// `id` cannot name a flow.
    InvalidFlowId { id: String },
    /// The file is not a HAR recording.
    NotAHar { detail: String },
    /// The JMeter plan is not well-formed XML.
    Xml {
        line: u32,
        column: u32,
        source: roxmltree::Error,
    },
    /// The XML is not a JMeter test plan: its root element is `root`.
    NotAJmeterPlan { root: String },
    /// The archive is a BreakTest plan archive (`bt pack`), which runs as it is.
    PlanArchive,
    /// The TypeScript could not be written.
    Codegen(bt_codegen::Error),
    /// Editor support or another part of the plan library failed.
    Plan(bt_plan::Error),
    /// Anything else.
    Invalid(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io {
                action,
                path,
                source,
            } => write!(f, "{action} {}: {source}", path.display()),
            Self::AlreadyExists { path, detail } => write!(f, "{} {detail}", path.display()),
            Self::NotAProject { path } => write!(
                f,
                "{} is not the {} of a TypeScript project",
                path.display(),
                bt_plan::typescript::MANIFEST
            ),
            Self::AlreadyAProject { path } => write!(
                f,
                "{} is already a project; add the recording to it instead",
                path.display()
            ),
            Self::InvalidFlowId { id } => {
                write!(
                    f,
                    "`{id}` cannot be a flow id: use letters, digits, - and _"
                )
            }
            Self::NotAHar { detail } => write!(f, "not a HAR file: {detail}"),
            Self::Xml { source, .. } => write!(f, "not valid XML: {source}"),
            Self::NotAJmeterPlan { root } => {
                write!(f, "not a JMeter test plan: the root element is <{root}>")
            }
            Self::PlanArchive => f.write_str(
                "this is a BreakTest plan archive (.btz) made by `bt pack`; run it with `bt run`",
            ),
            Self::Codegen(error) => error.fmt(f),
            Self::Plan(error) => error.fmt(f),
            Self::Invalid(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Xml { source, .. } => Some(source),
            // Shown as their own message, so the chain goes on from what they wrap.
            Self::Codegen(error) => error.source(),
            Self::Plan(error) => error.source(),
            _ => None,
        }
    }
}

impl From<bt_codegen::Error> for Error {
    fn from(error: bt_codegen::Error) -> Self {
        Self::Codegen(error)
    }
}

impl From<bt_plan::Error> for Error {
    fn from(error: bt_plan::Error) -> Self {
        Self::Plan(error)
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

/// Maps an IO error on `path` to [`Error::Io`], as in `.map_err(io("cannot read", path))`.
pub(crate) fn io(action: &'static str, path: &std::path::Path) -> impl FnOnce(io::Error) -> Error {
    let path = path.to_owned();
    move |source| Error::Io {
        action,
        path,
        source,
    }
}

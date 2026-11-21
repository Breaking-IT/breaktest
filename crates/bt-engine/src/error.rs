//! Why the engine could not compile a plan or start a run.

use std::fmt;

/// An error at the engine's public boundary. The text of each variant is the message to show,
/// without a prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    /// The plan does not compile: one message per problem.
    Compile(Vec<String>),
    /// The run does not fit the plan: an unknown test or flow, no test named, overrides that do
    /// not apply, or a program compiled for another profile.
    Plan(String),
    /// A script of the plan does not compile.
    Script(String),
    /// What the run needs before load starts: TLS, the client certificate, a runtime.
    Setup(String),
    /// A result sink (BreakTest DB, CSV) could not be started.
    Sink(String),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Compile(errors) => f.write_str(&errors.join("\n")),
            Self::Plan(message)
            | Self::Script(message)
            | Self::Setup(message)
            | Self::Sink(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for EngineError {}

impl EngineError {
    /// One line per problem.
    pub fn messages(&self) -> Vec<String> {
        match self {
            Self::Compile(errors) => errors.clone(),
            other => vec![other.to_string()],
        }
    }
}

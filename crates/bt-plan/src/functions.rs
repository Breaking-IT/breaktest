//! The built-in functions of `${function(...)}`: their names and argument counts.
//!
//! This list is what `bt check` and the editor know. The engine holds the implementations
//! (`bt-engine/src/functions.rs`) and has a test that both lists agree. To add a function,
//! add a line here, the implementation there, and an entry in `docs/FEATURES.md`.

pub struct Signature {
    pub name: &'static str,
    /// Fewest and most arguments accepted.
    pub arguments: (usize, usize),
    /// One line for completion and documentation, with an example.
    pub summary: &'static str,
}

pub const SIGNATURES: &[Signature] = &[
    Signature { name: "lower", arguments: (1, 1), summary: "The text in lower case: `${lower(${name})}`" },
    Signature { name: "upper", arguments: (1, 1), summary: "The text in upper case: `${upper(${name})}`" },
];

pub fn signature(name: &str) -> Option<&'static Signature> {
    SIGNATURES.iter().find(|s| s.name == name)
}

/// What is wrong with a call, if anything.
pub fn problem(name: &str, arguments: usize) -> Option<String> {
    match signature(name) {
        None => Some(format!("`{name}` is not a function; the functions are: {}", SIGNATURES.iter().map(|s| s.name).collect::<Vec<_>>().join(", "))),
        Some(s) if arguments < s.arguments.0 || arguments > s.arguments.1 => {
            let wanted = if s.arguments.0 == s.arguments.1 { s.arguments.0.to_string() } else { format!("{} to {}", s.arguments.0, s.arguments.1) };
            Some(format!("`{name}` takes {wanted} argument(s), {arguments} given. {}", s.summary))
        }
        Some(_) => None,
    }
}

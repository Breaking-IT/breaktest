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
    Signature {
        name: "lower",
        arguments: (1, 1),
        summary: "Lowercase text: ${lower(HELLO)}.",
    },
    Signature {
        name: "upper",
        arguments: (1, 1),
        summary: "Uppercase text: ${upper(hello)}.",
    },
    Signature {
        name: "random",
        arguments: (2, 2),
        summary: "Inclusive random integer: ${random(1, 10)}.",
    },
    Signature {
        name: "randomString",
        arguments: (1, 2),
        summary: "Random characters: ${randomString(8, abc123)}; default alphabet is ASCII letters and digits.",
    },
    Signature {
        name: "uuid",
        arguments: (0, 0),
        summary: "Random version-4 identifier: ${uuid()}.",
    },
    Signature {
        name: "time",
        arguments: (0, 1),
        summary: "Local Java-style date pattern or epoch milliseconds: ${time(yyyy-MM-dd)}.",
    },
    Signature {
        name: "timeShift",
        arguments: (2, 3),
        summary: "Shift now or an optional base date by an ISO duration: ${timeShift(yyyy-MM-dd, P2D)}.",
    },
    Signature {
        name: "epochMs",
        arguments: (0, 0),
        summary: "Current Unix timestamp in milliseconds: ${epochMs()}.",
    },
    Signature {
        name: "epochSeconds",
        arguments: (0, 0),
        summary: "Current Unix timestamp in seconds: ${epochSeconds()}.",
    },
    Signature {
        name: "urlEncode",
        arguments: (1, 1),
        summary: "Form URL-encode UTF-8 text: ${urlEncode(a b)}.",
    },
    Signature {
        name: "urlDecode",
        arguments: (1, 1),
        summary: "Decode form URL text including plus-as-space: ${urlDecode(a+b)}.",
    },
    Signature {
        name: "base64",
        arguments: (1, 1),
        summary: "Base64-encode UTF-8 text: ${base64(hello)}.",
    },
    Signature {
        name: "base64Decode",
        arguments: (1, 1),
        summary: "Decode Base64 to UTF-8 text: ${base64Decode(aGVsbG8=)}.",
    },
    Signature {
        name: "digest",
        arguments: (2, 2),
        summary: "Lowercase hexadecimal MD5/SHA digest: ${digest(SHA-256, hello)}.",
    },
    Signature {
        name: "unescapeHtml",
        arguments: (1, 1),
        summary: "Decode HTML entities: ${unescapeHtml(&amp;)}.",
    },
    Signature {
        name: "escapeHtml",
        arguments: (1, 1),
        summary: "Escape HTML-special characters: ${escapeHtml(<x>)}.",
    },
    Signature {
        name: "char",
        arguments: (1, 256),
        summary: "Unicode scalar values to text: ${char(65, 66)}.",
    },
    Signature {
        name: "substring",
        arguments: (2, 3),
        summary: "Slice Unicode characters with an exclusive end: ${substring(hello, 1, 4)}.",
    },
    Signature {
        name: "replace",
        arguments: (3, 3),
        summary: "Replace all literal occurrences: ${replace(hello, l, L)}.",
    },
    Signature {
        name: "__strReplace",
        arguments: (3, 4),
        summary: "JMeter-compatible literal replacement; optional fourth argument stores the result. Prefer replace in new plans.",
    },
    Signature {
        name: "length",
        arguments: (1, 1),
        summary: "Count Unicode characters: ${length(hello)}.",
    },
    Signature {
        name: "sum",
        arguments: (1, 256),
        summary: "Sum finite numbers: ${sum(1, 2, 3)}.",
    },
    Signature {
        name: "pick",
        arguments: (1, 256),
        summary: "Choose one argument randomly: ${pick(red, blue)}.",
    },
    Signature {
        name: "env",
        arguments: (1, 2),
        summary: "Read an environment variable with an optional fallback: ${env(REGION, local)}.",
    },
    Signature {
        name: "param",
        arguments: (1, 2),
        summary: "Read a CLI parameter with an optional fallback: ${param(region, local)}.",
    },
    Signature {
        name: "var",
        arguments: (1, 2),
        summary: "Read a computed variable name: ${var(item_${n})}; optional second argument is a fallback.",
    },
    Signature {
        name: "defined",
        arguments: (1, 1),
        summary: "Whether a variable exists, including an empty value: ${defined(token)}.",
    },
    Signature {
        name: "iteration",
        arguments: (0, 0),
        summary: "Zero-based iteration of this virtual user: ${iteration()}.",
    },
    Signature {
        name: "user",
        arguments: (0, 0),
        summary: "One-based virtual user identifier: ${user()}.",
    },
    Signature {
        name: "store",
        arguments: (2, 2),
        summary: "Assign a variable and return its value: ${store(token, ${uuid()})}.",
    },
];

pub fn signature(name: &str) -> Option<&'static Signature> {
    SIGNATURES.iter().find(|s| s.name == name)
}

/// What is wrong with a call, if anything.
pub fn problem(name: &str, arguments: usize) -> Option<String> {
    match signature(name) {
        None => Some(format!(
            "`{name}` is not a function; the functions are: {}",
            SIGNATURES
                .iter()
                .map(|s| s.name)
                .collect::<Vec<_>>()
                .join(", ")
        )),
        Some(s) if arguments < s.arguments.0 || arguments > s.arguments.1 => {
            let wanted = if s.arguments.0 == s.arguments.1 {
                s.arguments.0.to_string()
            } else {
                format!("{} to {}", s.arguments.0, s.arguments.1)
            };
            Some(format!(
                "`{name}` takes {wanted} argument(s), {arguments} given. {}",
                s.summary
            ))
        }
        Some(_) => None,
    }
}

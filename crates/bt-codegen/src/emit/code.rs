//! The printer: TypeScript values on one line when they fit, one item per line when not.
use bt_plan::ts_syntax::{property, quote};

/// Longest line the printer aims for; a value that does not fit goes one item per line.
const WIDTH: usize = 120;
pub(super) const INDENT: &str = "    ";

/// A piece of TypeScript that is printed on one line when it fits.
pub(super) enum Code {
    /// An expression as it is written; code of more than one line keeps its own layout.
    Text(String),
    List(Vec<Code>),
    /// Members: `key: value`, or a member written whole (`...spread`, a method).
    Object(Vec<(Option<String>, Code)>),
    /// Headers: an object whose names are always quoted.
    Headers(Vec<(Option<String>, Code)>),
}

impl Code {
    pub(super) fn flat(&self) -> Option<String> {
        match self {
            Code::Text(text) => (!text.contains('\n')).then(|| text.clone()),
            Code::List(items) => {
                let items = items.iter().map(Code::flat).collect::<Option<Vec<_>>>()?;
                Some(format!("[{}]", items.join(", ")))
            }
            Code::Object(members) | Code::Headers(members) if members.is_empty() => {
                Some("{}".into())
            }
            Code::Object(members) | Code::Headers(members) => {
                let members = members
                    .iter()
                    .map(|(key, value)| {
                        let value = value.flat()?;
                        Some(match key {
                            Some(key) => format!("{}: {value}", self.key(key)),
                            None => value,
                        })
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(format!("{{ {} }}", members.join(", ")))
            }
        }
    }
    fn key(&self, key: &str) -> String {
        if matches!(self, Code::Headers(_)) {
            quote(key)
        } else {
            property(key)
        }
    }
    /// Printed at `depth` levels of indentation, after `used` characters on its first line.
    pub(super) fn print(&self, depth: usize, used: usize) -> String {
        if let Some(flat) = self.flat()
            && (used + flat.len() <= WIDTH || matches!(self, Code::Text(_)))
        {
            return flat;
        }
        self.broken(depth)
    }
    /// Printed at `depth` levels of indentation with one item or member per line.
    pub(super) fn broken(&self, depth: usize) -> String {
        let inner = INDENT.repeat(depth + 1);
        let close = INDENT.repeat(depth);
        match self {
            Code::Text(text) => text
                .lines()
                .enumerate()
                .map(|(i, line)| {
                    if i == 0 || line.is_empty() {
                        line.to_owned()
                    } else {
                        format!("{close}{line}")
                    }
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Code::List(items) => {
                let items: String = items
                    .iter()
                    .map(|item| format!("{inner}{},\n", item.print(depth + 1, inner.len() + 1)))
                    .collect();
                format!("[\n{items}{close}]")
            }
            Code::Object(members) | Code::Headers(members) => {
                let members: String = members
                    .iter()
                    .map(|(key, value)| match key {
                        Some(key) => {
                            let key = self.key(key);
                            format!(
                                "{inner}{key}: {},\n",
                                value.print(depth + 1, inner.len() + key.len() + 3)
                            )
                        }
                        None => format!("{inner}{},\n", value.print(depth + 1, inner.len() + 1)),
                    })
                    .collect();
                format!("{{\n{members}{close}}}")
            }
        }
    }
}

pub(super) fn line(out: &mut String, depth: usize, text: &str) {
    for (i, part) in text.lines().enumerate() {
        if !part.is_empty() || i == 0 {
            out.push_str(&INDENT.repeat(depth));
        }
        out.push_str(part);
        out.push('\n');
    }
}
/// Text for a one-line comment: line breaks (also U+2028 and U+2029, which end a comment in
/// JavaScript) and other control characters are spaces.
pub fn one_line(text: &str) -> String {
    text.split(|c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

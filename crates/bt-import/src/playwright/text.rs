//! Source text helpers of the Playwright conversion: edits on the original text, indentation,
//! and code left as a `TODO(bt import)` comment.

/// A replacement of `start..end` of the source (an insertion when they are equal).
#[derive(Debug, Clone)]
pub(super) struct Edit {
    pub start: usize,
    pub end: usize,
    pub text: String,
    /// Among insertions at one place, lower first.
    pub order: u8,
}

/// Put at the start of a line that is inside a multi-line template literal: its indentation is
/// part of the string and stays as it is.
pub(super) const VERBATIM: char = '\u{E000}';

/// The source of `start..end` with the edits that lie inside it applied.
pub(super) fn render(
    src: &str,
    start: usize,
    end: usize,
    edits: &[Edit],
) -> Result<String, String> {
    let mut inner: Vec<&Edit> = edits
        .iter()
        .filter(|e| e.start >= start && e.end <= end)
        .collect();
    inner.sort_by_key(|e| (e.start, e.end, e.order));
    let mut out = String::new();
    let mut cursor = start;
    for e in inner {
        if e.start < cursor {
            return Err(format!(
                "Overlapping conversion around line {}; simplify the script there first",
                line_of(src, e.start)
            ));
        }
        out.push_str(&src[cursor..e.start]);
        out.push_str(&e.text);
        cursor = e.end;
    }
    out.push_str(&src[cursor..end]);
    Ok(out)
}

pub(super) fn line_of(src: &str, pos: usize) -> usize {
    src[..pos.min(src.len())].matches('\n').count() + 1
}

/// The whitespace in front of the line that `pos` is on, up to its first character.
pub(super) fn indent_at(src: &str, pos: usize) -> &str {
    let start = src[..pos].rfind('\n').map_or(0, |i| i + 1);
    let line = &src[start..];
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// Whether `start..end` is all a line holds (apart from whitespace and a trailing `;`).
fn alone_on_lines(src: &str, start: usize, end: usize) -> bool {
    let before = &src[src[..start].rfind('\n').map_or(0, |i| i + 1)..start];
    let after = &src[end..src[end..].find('\n').map_or(src.len(), |i| end + i)];
    before.trim().is_empty() && after.trim().trim_start_matches(';').trim().is_empty()
}

/// The range that removes a statement: its whole lines when it has them to itself.
pub(super) fn statement_cut(src: &str, start: usize, end: usize) -> (usize, usize) {
    if !alone_on_lines(src, start, end) {
        return (start, end);
    }
    let from = src[..start].rfind('\n').map_or(0, |i| i + 1);
    let to = src[end..].find('\n').map_or(src.len(), |i| end + i + 1);
    (from, to)
}

/// A statement as a `TODO(bt import)` comment that holds its code, indented as it was.
pub(super) fn todo(src: &str, start: usize, end: usize, reason: &str) -> String {
    let indent = indent_at(src, start);
    let mut out = format!("// TODO(bt import): {reason}");
    for (i, line) in src[start..end].split('\n').enumerate() {
        out.push('\n');
        out.push_str(indent);
        let line = if i == 0 {
            line
        } else {
            line.strip_prefix(indent).unwrap_or(line.trim_start())
        };
        out.push_str("// ");
        out.push_str(line.trim_end());
    }
    out
}

/// Re-indent a block of code so its least indented line starts at `indent` spaces. Lines that
/// start with [`VERBATIM`] are part of a template literal and keep their text.
pub(super) fn reindent(text: &str, indent: usize) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let width = |l: &str| l.len() - l.trim_start_matches([' ', '\t']).len();
    let base = lines
        .iter()
        .filter(|l| !l.trim().is_empty() && !l.starts_with(VERBATIM))
        .map(|l| width(l))
        .min()
        .unwrap_or(0);
    let pad = " ".repeat(indent);
    let mut out = Vec::new();
    for line in lines {
        if let Some(rest) = line.strip_prefix(VERBATIM) {
            out.push(rest.to_owned());
        } else if line.trim().is_empty() {
            out.push(String::new());
        } else {
            let own = width(line);
            out.push(
                format!("{pad}{}", &line[own.min(base)..])
                    .trim_end()
                    .to_owned(),
            );
        }
    }
    out.join("\n")
}

/// The code inside a block's braces, without the empty lines at either end.
pub(super) fn trim_lines(text: &str) -> &str {
    let text = text.trim_end();
    let mut start = 0;
    for (i, c) in text.char_indices() {
        if c == '\n' {
            start = i + 1;
        } else if !c.is_whitespace() {
            break;
        }
    }
    &text[start.min(text.len())..]
}

/// At most one empty line in a row, and none right after an opening or before a closing brace.
pub(super) fn tidy(text: &str) -> String {
    let mut out = String::new();
    let mut empty = 0;
    for line in text.split('\n') {
        if line.trim().is_empty() {
            empty += 1;
            continue;
        }
        let closing = line.trim_start().starts_with(['}', ')', ']']);
        let opened = out.trim_end().ends_with(['{', '(', '[']);
        if empty > 0 && !out.is_empty() && !closing && !opened {
            out.push('\n');
        }
        empty = 0;
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

/// A JavaScript regular expression literal that matches `text` literally: whitespace runs
/// match any whitespace, as Playwright's text matching normalises it.
pub(super) fn regex_literal(text: &str, whole: bool, ignore_case: bool) -> String {
    let mut body = String::new();
    let mut space = false;
    for c in text.trim().chars() {
        if c.is_whitespace() {
            if !space {
                body.push_str("\\s+");
            }
            space = true;
            continue;
        }
        space = false;
        if "\\^$.|?*+()[]{}/".contains(c) {
            body.push('\\');
        }
        match c {
            '\n' => body.push_str("\\n"),
            '\r' => body.push_str("\\r"),
            '\t' => body.push_str("\\t"),
            c => body.push(c),
        }
    }
    let body = if whole {
        format!("^\\s*{body}\\s*$")
    } else {
        body
    };
    format!("/{body}/{}", if ignore_case { "i" } else { "" })
}

/// A duration as bt writes it, from Playwright's milliseconds.
pub(super) fn duration(ms: f64) -> String {
    if ms >= 1000.0 && (ms / 1000.0).fract() == 0.0 {
        format!("{}s", ms / 1000.0)
    } else {
        format!("{ms}ms")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regex_literals_escape_and_normalise_whitespace() {
        assert_eq!(
            regex_literal("Total: $4.20", true, false),
            r"/^\s*Total:\s+\$4\.20\s*$/"
        );
        assert_eq!(regex_literal("a/b", false, true), r"/a\/b/i");
    }

    #[test]
    fn reindent_keeps_template_lines() {
        let text = format!("    a();\n      b();\n{VERBATIM}  raw\n    c();");
        assert_eq!(reindent(&text, 2), "  a();\n    b();\n  raw\n  c();");
    }

    #[test]
    fn durations() {
        assert_eq!(duration(30000.0), "30s");
        assert_eq!(duration(1500.0), "1500ms");
    }
}

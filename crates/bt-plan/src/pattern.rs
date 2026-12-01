//! Regular expressions as plans write them.
//!
//! Plans come from JMeter, whose extractors and assertions use Perl 5 syntax (Jakarta ORO)
//! and Java's `java.util.regex`. Rust's `regex` crate rejects a few things those accept:
//! a `{` that is not a repetition (`"data":{"id":(\d+)`), a `-` next to a class such as `\w`
//! inside brackets (`[\w-_.]`), a `[` inside brackets, look-around and back-references.
//!
//! [`Pattern::new`] tries, in order: the text as written with `regex`; the text with those
//! literal characters escaped, with `regex`; the escaped text with `fancy-regex`, which adds
//! look-around, back-references, atomic groups and possessive quantifiers. Most patterns end
//! up on the fast `regex` engine; only the ones that need it pay for backtracking.

/// A compiled regular expression.
#[derive(Debug, Clone)]
pub enum Pattern {
    /// The `regex` crate: linear time.
    Plain(regex::Regex),
    /// `fancy-regex`, for look-around and back-references.
    Fancy(Box<fancy_regex::Regex>),
}

impl Pattern {
    /// Compiles a pattern; the error is a one-line reason.
    pub fn new(pattern: &str) -> Result<Pattern, String> {
        // Always the escaped text: some Java patterns also compile as written but mean something
        // else in Rust (`\<` and `\>` are word boundaries there, literal characters in Java).
        let escaped = escape_literals(pattern);
        let first = match regex::Regex::new(&escaped) {
            Ok(regex) => return Ok(Pattern::Plain(regex)),
            Err(error) => error,
        };
        match fancy_regex::Regex::new(&escaped) {
            Ok(regex) => Ok(Pattern::Fancy(Box::new(regex))),
            Err(_) => {
                // Report against what was written, not the escaped form.
                let reason = regex::Regex::new(pattern)
                    .err()
                    .unwrap_or(first)
                    .to_string();
                Err(reason
                    .lines()
                    .last()
                    .unwrap_or("invalid")
                    .trim()
                    .trim_start_matches("error: ")
                    .to_owned())
            }
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Pattern::Plain(regex) => regex.as_str(),
            Pattern::Fancy(regex) => regex.as_str(),
        }
    }

    /// Number of groups, the whole match included.
    pub fn captures_len(&self) -> usize {
        match self {
            Pattern::Plain(regex) => regex.captures_len(),
            Pattern::Fancy(regex) => regex.captures_len(),
        }
    }

    /// Whether the text holds a match. A backtracking pattern that gives up counts as no match.
    pub fn is_match(&self, text: &str) -> bool {
        match self {
            Pattern::Plain(regex) => regex.is_match(text),
            Pattern::Fancy(regex) => regex.is_match(text).unwrap_or(false),
        }
    }

    /// Group `group` of every match, in order. Matches without that group are skipped.
    pub fn group_of_each(&self, text: &str, group: usize, out: &mut Vec<String>) {
        self.group_of_up_to(text, group, usize::MAX, out);
    }

    /// Collects at most `limit` participating captures, without searching for a later match.
    /// Missing optional groups do not count, matching `group_of_each` semantics.
    pub fn group_of_up_to(&self, text: &str, group: usize, limit: usize, out: &mut Vec<String>) {
        match self {
            Pattern::Plain(regex) => out.extend(
                regex
                    .captures_iter(text)
                    .filter_map(|c| c.get(group).map(|m| m.as_str().to_owned()))
                    .take(limit),
            ),
            Pattern::Fancy(regex) => out.extend(
                regex
                    .captures_iter(text)
                    .map_while(Result::ok)
                    .filter_map(|c| c.get(group).map(|m| m.as_str().to_owned()))
                    .take(limit),
            ),
        }
    }

    /// Every group of every match, the whole match first: what JMeter keeps as `name_N_gK`.
    /// A group that took no part in the match is empty.
    pub fn groups_of_each(&self, text: &str, out: &mut Vec<Vec<String>>) {
        let groups = |get: &dyn Fn(usize) -> Option<String>| -> Vec<String> {
            (0..self.captures_len())
                .map(|n| get(n).unwrap_or_default())
                .collect()
        };
        match self {
            Pattern::Plain(regex) => out.extend(
                regex
                    .captures_iter(text)
                    .map(|c| groups(&|n| c.get(n).map(|m| m.as_str().to_owned()))),
            ),
            Pattern::Fancy(regex) => out.extend(
                regex
                    .captures_iter(text)
                    .map_while(Result::ok)
                    .map(|c| groups(&|n| c.get(n).map(|m| m.as_str().to_owned()))),
            ),
        }
    }

    /// Every match written through a JMeter template (see [`parse_template`]). A group that
    /// took no part in the match adds nothing.
    pub fn template_of_each(&self, text: &str, parts: &[TemplatePart], out: &mut Vec<String>) {
        self.template_of_up_to(text, parts, usize::MAX, out);
    }

    /// Formats at most `limit` matches, retaining empty optional template groups.
    pub fn template_of_up_to(
        &self,
        text: &str,
        parts: &[TemplatePart],
        limit: usize,
        out: &mut Vec<String>,
    ) {
        let fill = |get: &dyn Fn(usize) -> Option<String>| -> String {
            parts
                .iter()
                .map(|part| match part {
                    TemplatePart::Text(text) => text.clone(),
                    TemplatePart::Group(n) => get(*n).unwrap_or_default(),
                })
                .collect()
        };
        match self {
            Pattern::Plain(regex) => out.extend(
                regex
                    .captures_iter(text)
                    .map(|c| fill(&|n| c.get(n).map(|m| m.as_str().to_owned())))
                    .take(limit),
            ),
            Pattern::Fancy(regex) => out.extend(
                regex
                    .captures_iter(text)
                    .map_while(Result::ok)
                    .map(|c| fill(&|n| c.get(n).map(|m| m.as_str().to_owned())))
                    .take(limit),
            ),
        }
    }

    /// Replaces every match; `$1` and `${name}` in the replacement refer to groups.
    pub fn replace_all(&self, text: &str, replacement: &str) -> String {
        match self {
            Pattern::Plain(regex) => regex.replace_all(text, replacement).into_owned(),
            Pattern::Fancy(regex) => regex.replace_all(text, replacement).into_owned(),
        }
    }
}

/// A piece of a JMeter extractor template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplatePart {
    Text(String),
    Group(usize),
}

/// Reads a JMeter regular expression extractor template: `$1$` is group 1, everything else
/// is literal text, so `$1$,$2$` is group 1, a comma and group 2.
pub fn parse_template(template: &str) -> Vec<TemplatePart> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut rest = template;
    while let Some(start) = rest.find('$') {
        let after = &rest[start + 1..];
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0
            && after[digits..].starts_with('$')
            && let Ok(group) = after[..digits].parse()
        {
            text.push_str(&rest[..start]);
            if !text.is_empty() {
                parts.push(TemplatePart::Text(std::mem::take(&mut text)));
            }
            parts.push(TemplatePart::Group(group));
            rest = &after[digits + 1..];
        } else {
            text.push_str(&rest[..=start]);
            rest = after;
        }
    }
    text.push_str(rest);
    if !text.is_empty() {
        parts.push(TemplatePart::Text(text));
    }
    parts
}

/// Escapes what Perl and Java read as literal characters but Rust's `regex` rejects or reads
/// differently. Everything else is left exactly as written.
pub fn escape_literals(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len() + 8);
    let mut i = 0;
    // Inside brackets: the index just after the `[` (and `^`), and whether the previous item
    // was a class escape such as `\w`.
    let mut class: Option<usize> = None;
    let mut after_class_escape = false;
    let is_class_escape = |c: char| {
        matches!(
            c,
            'w' | 'W' | 'd' | 'D' | 's' | 'S' | 'p' | 'P' | 'h' | 'H' | 'v' | 'V'
        )
    };
    while i < chars.len() {
        let c = chars[i];
        match class {
            None => match c {
                '\\' if chars.get(i + 1) == Some(&'Q') => {
                    // \Q...\E quotes everything in between.
                    let start = i + 2;
                    let mut end = start;
                    while end < chars.len()
                        && !(chars[end] == '\\' && chars.get(end + 1) == Some(&'E'))
                    {
                        end += 1;
                    }
                    out.push_str(&regex::escape(
                        &chars[start..end].iter().collect::<String>(),
                    ));
                    i = end + 2;
                    continue;
                }
                '\\' => {
                    match chars.get(i + 1) {
                        // `\<` and `\>` are plain characters in Java; word boundaries in Rust.
                        Some('<') | Some('>') => out.push(chars[i + 1]),
                        // \p{Name}, \x{41}: the braces belong to the escape.
                        Some(&next)
                            if matches!(next, 'p' | 'P' | 'x')
                                && chars.get(i + 2) == Some(&'{') =>
                        {
                            let mut j = i;
                            while j < chars.len() && chars[j] != '}' {
                                out.push(chars[j]);
                                j += 1;
                            }
                            if j < chars.len() {
                                out.push('}');
                            }
                            i = j + 1;
                            continue;
                        }
                        Some(&next) => {
                            out.push('\\');
                            out.push(next);
                        }
                        None => out.push('\\'),
                    }
                    i += 2;
                    continue;
                }
                '[' => {
                    out.push('[');
                    i += 1;
                    if chars.get(i) == Some(&'^') {
                        out.push('^');
                        i += 1;
                    }
                    // A `]` straight after the opening bracket is a literal.
                    if chars.get(i) == Some(&']') {
                        out.push_str("\\]");
                        i += 1;
                    }
                    class = Some(i);
                    after_class_escape = false;
                    continue;
                }
                '{' if !is_repetition(&chars[i..]) || out.is_empty() => out.push_str("\\{"),
                '}' if !closes_repetition(&out) => out.push_str("\\}"),
                _ => out.push(c),
            },
            Some(_) => match c {
                '\\' => {
                    let next = chars.get(i + 1).copied();
                    match next {
                        Some(n) => {
                            out.push('\\');
                            out.push(n);
                            after_class_escape = is_class_escape(n);
                            if matches!(n, 'p' | 'P') && chars.get(i + 2) == Some(&'{') {
                                // \p{Name}
                                let mut j = i + 2;
                                while j < chars.len() && chars[j] != '}' {
                                    out.push(chars[j]);
                                    j += 1;
                                }
                                if j < chars.len() {
                                    out.push('}');
                                }
                                i = j + 1;
                                continue;
                            }
                        }
                        None => out.push('\\'),
                    }
                    i += 2;
                    continue;
                }
                ']' => {
                    out.push(']');
                    class = None;
                }
                '[' if chars.get(i + 1) == Some(&':') => {
                    // [:alpha:] stays a POSIX class.
                    let mut j = i;
                    while j < chars.len() && chars[j] != ']' {
                        out.push(chars[j]);
                        j += 1;
                    }
                    if j < chars.len() {
                        out.push(']');
                    }
                    i = j + 1;
                    after_class_escape = false;
                    continue;
                }
                '[' | '&' | '~' => {
                    out.push('\\');
                    out.push(c);
                    after_class_escape = false;
                }
                '-' => {
                    let next_is_class = chars.get(i + 1) == Some(&'\\')
                        && chars.get(i + 2).is_some_and(|&n| is_class_escape(n));
                    let next_ends = chars.get(i + 1) == Some(&']');
                    let at_start = class == Some(i);
                    if after_class_escape
                        || next_is_class
                        || chars.get(i + 1) == Some(&'-')
                        || (out.ends_with('-') && !next_ends && !at_start)
                    {
                        out.push_str("\\-");
                    } else {
                        out.push('-');
                    }
                    after_class_escape = false;
                }
                _ => {
                    out.push(c);
                    after_class_escape = false;
                }
            },
        }
        i += 1;
    }
    out
}

/// Whether the text starts with `{n}`, `{n,}` or `{n,m}`.
fn is_repetition(text: &[char]) -> bool {
    let mut i = 1;
    let digits = |i: &mut usize| {
        let start = *i;
        while text.get(*i).is_some_and(char::is_ascii_digit) {
            *i += 1;
        }
        *i > start
    };
    if !digits(&mut i) {
        return false;
    }
    if text.get(i) == Some(&',') {
        i += 1;
        digits(&mut i);
    }
    text.get(i) == Some(&'}')
}

/// Whether the `}` about to be written closes a `{n,m}` already written.
fn closes_repetition(out: &str) -> bool {
    let Some(open) = out.rfind('{') else {
        return false;
    };
    if out[..open].ends_with('\\') {
        return false;
    }
    let inside = &out[open + 1..];
    !inside.is_empty()
        && inside.chars().all(|c| c.is_ascii_digit() || c == ',')
        && inside.starts_with(|c: char| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(p: &str) -> bool {
        matches!(Pattern::new(p), Ok(Pattern::Plain(_)))
    }

    #[test]
    fn jmeter_templates_join_groups() {
        assert_eq!(
            parse_template("$1$,$2$"),
            vec![
                TemplatePart::Group(1),
                TemplatePart::Text(",".into()),
                TemplatePart::Group(2)
            ]
        );
        assert_eq!(
            parse_template("$1$1"),
            vec![TemplatePart::Group(1), TemplatePart::Text("1".into())]
        );
        assert_eq!(
            parse_template("a$b$"),
            vec![TemplatePart::Text("a$b$".into())]
        );
        let mut out = Vec::new();
        Pattern::new(r"(\w)=(\d)(x)?").unwrap().template_of_each(
            "a=1 b=2x",
            &parse_template("$2$_$1$$3$"),
            &mut out,
        );
        assert_eq!(out, ["1_a", "2_bx"]);
    }

    #[test]
    fn limited_captures_preserve_optional_groups_and_templates() {
        for expression in [r"(a)?b", r"(?=a?b)(a)?b"] {
            let pattern = Pattern::new(expression).unwrap();
            let mut all = Vec::new();
            pattern.group_of_each("b ab b ab ab", 1, &mut all);
            assert_eq!(all, ["a", "a", "a"]);
            for limit in [0, 1, 2, 3, 8] {
                let mut found = Vec::new();
                pattern.group_of_up_to("b ab b ab ab", 1, limit, &mut found);
                assert_eq!(found, all.iter().take(limit).cloned().collect::<Vec<_>>());
                let template = parse_template("[$1$]");
                let mut found = Vec::new();
                pattern.template_of_up_to("b ab b ab ab", &template, limit, &mut found);
                assert_eq!(
                    found,
                    ["[]", "[a]", "[]", "[a]", "[a]"]
                        .into_iter()
                        .take(limit)
                        .collect::<Vec<_>>()
                );
            }
        }
    }

    #[test]
    fn limited_zero_width_matches_terminate() {
        for expression in [r"()", r"(?=.)()"] {
            let pattern = Pattern::new(expression).unwrap();
            let mut found = Vec::new();
            pattern.group_of_up_to("abc", 1, 2, &mut found);
            assert_eq!(found, ["", ""]);
        }
    }

    #[test]
    fn java_literals_are_accepted() {
        for p in [
            r#""data":{"id":(\d+)"#,
            r"([\w-_]+\.css)",
            r"[/\w-~_]+",
            r"([\w-=:]+)",
            r#"{"id":"(.*?)"}"#,
            r"\Q1+1\E=(\d)",
            r"a{2,3}b",
            r"x{3}",
            r"[a-z]{2}",
            r"\p{L}+",
            r"[\p{L}-]+",
        ] {
            assert!(plain(p), "{p} -> {}", escape_literals(p));
        }
        let p = Pattern::new(r#""data":{"id":(\d+)"#).unwrap();
        let mut out = Vec::new();
        p.group_of_each(r#"{"data":{"id":42}}"#, 1, &mut out);
        assert_eq!(out, ["42"]);
        let mut out = Vec::new();
        Pattern::new(r"([\w-_]+)\.css")
            .unwrap()
            .group_of_each("x/my-file_1.css", 1, &mut out);
        assert_eq!(out, ["my-file_1"]);
        assert!(Pattern::new(r"a{2,3}b").unwrap().is_match("aab"));
        assert!(Pattern::new(r"\Q1+1\E").unwrap().is_match("1+1"));
        assert!(!Pattern::new(r"\Q1+1\E").unwrap().is_match("11"));
        // Ranges keep working.
        assert!(Pattern::new(r"^[a-c-]+$").unwrap().is_match("ab-c"));
    }

    #[test]
    fn escaped_angle_brackets_are_literal_as_in_java() {
        // Rust's `regex` compiles `\<` and `\>` as word boundaries; Java reads `<` and `>`.
        let p = Pattern::new(r#"\<input value="(\w+)"\>"#).unwrap();
        assert!(matches!(p, Pattern::Plain(_)));
        let mut out = Vec::new();
        p.group_of_each(r#"<input value="abc">"#, 1, &mut out);
        assert_eq!(out, ["abc"]);
        assert!(!p.is_match(r#"input value="abc""#));
    }

    #[test]
    fn look_around_and_back_references_use_the_backtracking_engine() {
        let p = Pattern::new(r"(?<=id=)\d+(?=&)").unwrap();
        assert!(matches!(p, Pattern::Fancy(_)));
        let mut out = Vec::new();
        p.group_of_each("a?id=12&id=7&", 0, &mut out);
        assert_eq!(out, ["12", "7"]);
        assert!(Pattern::new(r"(\w)\1").unwrap().is_match("look"));
    }

    #[test]
    fn real_errors_are_reported() {
        assert!(Pattern::new("(unclosed").is_err());
        assert!(Pattern::new("[unclosed").is_err());
    }
}

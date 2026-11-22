//! Text with `${...}` references. `$$` writes a literal `$`.
//!
//! Inside the braces:
//! - `${name}`: a variable
//! - `${function(argument, ...)}`: a built-in function (see [`crate::functions`]). An
//!   argument is text that may hold further `${...}`; quote it (`'...'` or `"..."`) to keep
//!   commas, brackets or outer spaces
//! - `${= expression}`: a JavaScript expression

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    Text(String),
    Variable(String),
    /// A built-in function with its arguments, each a template of its own.
    Call {
        name: String,
        arguments: Vec<Vec<Segment>>,
    },
    /// A JavaScript expression.
    Expression(String),
}

/// A variable name: letters, digits, `_`, and inside the name also `-` and `.` (JMeter plans
/// use names such as `token-1` and `user.id`). It starts with a letter or `_`.
pub fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// A function name: letters, digits and `_`.
fn is_function_name(text: &str) -> bool {
    is_name(text) && !text.contains(['-', '.'])
}

/// Where the `}` is that closes a `${` whose content starts at the beginning of `text`.
/// Nested `${...}` and quoted text are skipped.
fn closing(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let (mut depth, mut quote, mut i) = (0usize, None::<u8>, 0);
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) => {
                if b == b'\\' {
                    i += 1;
                } else if b == q {
                    quote = None;
                }
            }
            None => match b {
                b'\'' | b'"' => quote = Some(b),
                b'{' => depth += 1,
                b'}' if depth == 0 => return Some(i),
                b'}' => depth -= 1,
                _ => {}
            },
        }
        i += 1;
    }
    None
}

/// `text` as a quoted function argument, as [`parse`] reads it back: single quotes, with `\\`
/// and `'` escaped.
pub fn quote_argument(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// Splits the text between a function's brackets at top-level commas.
fn arguments(text: &str) -> Result<Vec<Vec<Segment>>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let bytes = text.as_bytes();
    let (mut parts, mut start, mut depth, mut quote, mut i) =
        (Vec::new(), 0, 0usize, None::<u8>, 0);
    while i < bytes.len() {
        let b = bytes[i];
        if quote.is_none() && b == b'\\' && bytes.get(i + 1) == Some(&b',') {
            i += 2;
            continue;
        }
        match quote {
            Some(q) => {
                if b == b'\\' {
                    i += 1;
                } else if b == q {
                    quote = None;
                }
            }
            None => match b {
                b'\'' | b'"' => quote = Some(b),
                b'{' | b'(' => depth += 1,
                b'}' | b')' => depth = depth.saturating_sub(1),
                b',' if depth == 0 => {
                    parts.push(&text[start..i]);
                    start = i + 1;
                }
                _ => {}
            },
        }
        i += 1;
    }
    parts.push(&text[start..]);
    parts
        .into_iter()
        .map(|part| {
            let part = part.trim();
            let quoted = part.len() >= 2
                && (part.starts_with('\'') && part.ends_with('\'')
                    || part.starts_with('"') && part.ends_with('"'));
            if quoted {
                let quote = &part[..1];
                let mut decoded = String::new();
                let mut chars = part[1..part.len() - 1].chars().peekable();
                while let Some(c) = chars.next() {
                    if c == '\\'
                        && chars.peek().is_some_and(|next| {
                            *next == '\\' || *next == ',' || quote.starts_with(*next)
                        })
                    {
                        decoded.push(chars.next().unwrap());
                    } else {
                        decoded.push(c);
                    }
                }
                parse(&decoded)
            } else {
                parse(&part.replace("\\,", ","))
            }
        })
        .collect()
}

fn reference(inner: &str, whole: &str) -> Result<Segment, String> {
    let trimmed = inner.trim();
    if let Some(expression) = trimmed.strip_prefix('=') {
        return if expression.trim().is_empty() {
            Err(format!("`${{=}}` has no expression in `{whole}`"))
        } else {
            Ok(Segment::Expression(expression.trim().to_owned()))
        };
    }
    if is_name(trimmed) {
        return Ok(Segment::Variable(trimmed.to_owned()));
    }
    if let Some(open) = trimmed.find('(')
        && trimmed.ends_with(')')
        && is_function_name(trimmed[..open].trim())
    {
        return Ok(Segment::Call {
            name: trimmed[..open].trim().to_owned(),
            arguments: arguments(&trimmed[open + 1..trimmed.len() - 1])?,
        });
    }
    Err(format!(
        "`${{{inner}}}` is not a variable, a function call such as `${{uuid()}}`, or an expression `${{= ...}}`"
    ))
}

/// Splits text into literal parts and references.
pub fn parse(text: &str) -> Result<Vec<Segment>, String> {
    let mut segments = Vec::new();
    let mut literal = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('$') {
        literal.push_str(&rest[..at]);
        let tail = &rest[at + 1..];
        if let Some(after) = tail.strip_prefix('$') {
            literal.push('$');
            rest = after;
        } else if let Some(after) = tail.strip_prefix('{') {
            let end = closing(after).ok_or_else(|| format!("`${{` is not closed in `{text}`"))?;
            if !literal.is_empty() {
                segments.push(Segment::Text(std::mem::take(&mut literal)));
            }
            segments.push(reference(&after[..end], text)?);
            rest = &after[end + 1..];
        } else {
            literal.push('$');
            rest = tail;
        }
    }
    literal.push_str(rest);
    if !literal.is_empty() {
        segments.push(Segment::Text(literal));
    }
    Ok(segments)
}

fn collect<'a>(
    segments: &'a [Segment],
    variables: &mut Vec<String>,
    calls: &mut Vec<(&'a str, usize)>,
) {
    for segment in segments {
        match segment {
            Segment::Variable(name) => variables.push(name.clone()),
            Segment::Call { name, arguments } => {
                calls.push((name, arguments.len()));
                for argument in arguments {
                    collect(argument, variables, calls);
                }
            }
            Segment::Text(_) | Segment::Expression(_) => {}
        }
    }
}

/// The variables a text refers to, also inside function arguments.
pub fn variables(text: &str) -> Result<Vec<String>, String> {
    let segments = parse(text)?;
    let (mut variables, mut calls) = (Vec::new(), Vec::new());
    collect(&segments, &mut variables, &mut calls);
    Ok(variables)
}

/// What is wrong with the function calls in a text: unknown names, wrong argument counts.
pub fn call_problems(text: &str) -> Vec<String> {
    let Ok(segments) = parse(text) else {
        return Vec::new();
    };
    let (mut variables, mut calls) = (Vec::new(), Vec::new());
    collect(&segments, &mut variables, &mut calls);
    calls
        .into_iter()
        .filter_map(|(name, count)| crate::functions::problem(name, count))
        .collect()
}

/// Literal variable names assigned by store(name, value), including nested calls.
pub fn assigned(text: &str) -> Vec<String> {
    fn visit(parts: &[Segment], out: &mut Vec<String>) {
        for part in parts {
            if let Segment::Call { name, arguments } = part {
                if name == "store"
                    && let Some([Segment::Text(name)]) = arguments.first().map(Vec::as_slice)
                {
                    out.push(name.clone());
                }
                for arg in arguments {
                    visit(arg, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    if let Ok(parts) = parse(text) {
        visit(&parts, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(t: &str) -> Segment {
        Segment::Text(t.into())
    }
    fn var(v: &str) -> Segment {
        Segment::Variable(v.into())
    }

    #[test]
    fn splits_text_and_variables() {
        assert_eq!(
            parse("/api/${id}/x$$y").unwrap(),
            vec![text("/api/"), var("id"), text("/x$y")]
        );
        assert_eq!(parse("costs $5").unwrap(), vec![text("costs $5")]);
        assert!(parse("${open").unwrap_err().contains("not closed"));
        assert!(parse("${a b}").unwrap_err().contains("not a variable"));
        assert_eq!(
            parse("${token-1}/${user.id}").unwrap(),
            vec![var("token-1"), text("/"), var("user.id")]
        );
        assert!(parse("${-a}").is_err() && parse("${1a}").is_err());
    }

    #[test]
    fn reads_function_calls_with_nested_references() {
        assert_eq!(
            parse("${uuid()}").unwrap(),
            vec![Segment::Call {
                name: "uuid".into(),
                arguments: vec![]
            }]
        );
        assert_eq!(
            parse("id-${upper(a${n}, 'x, y', \"${lower(Z)}\")}").unwrap(),
            vec![
                text("id-"),
                Segment::Call {
                    name: "upper".into(),
                    arguments: vec![
                        vec![text("a"), var("n")],
                        vec![text("x, y")],
                        vec![Segment::Call {
                            name: "lower".into(),
                            arguments: vec![vec![text("Z")]]
                        }]
                    ],
                }
            ]
        );
        assert_eq!(
            variables("${upper(${a}, ${lower(${b})})} ${c}").unwrap(),
            vec!["a", "b", "c"]
        );
    }

    #[test]
    fn escaped_arguments_preserve_backslashes_and_commas() {
        for (source, expected) in [
            (r"${upper(a\,b)}", "a,b"),
            (r"${upper('a\\,b')}", r"a\,b"),
            (r"${upper('a\'b')}", "a'b"),
            (r"${upper('a\\\'b')}", r"a\'b"),
        ] {
            let parts = parse(source).unwrap();
            let Segment::Call { arguments, .. } = &parts[0] else {
                panic!("not a call")
            };
            assert_eq!(arguments, &vec![vec![text(expected)]], "{source}");
        }
    }

    #[test]
    fn reads_expressions() {
        assert_eq!(
            parse("${= vars.get('a') + '}' }").unwrap(),
            vec![Segment::Expression("vars.get('a') + '}'".into())]
        );
        assert_eq!(
            parse("${= ({a: 1}).a }").unwrap(),
            vec![Segment::Expression("({a: 1}).a".into())]
        );
        assert!(parse("${=}").is_err());
    }

    #[test]
    fn reports_unknown_functions_and_argument_counts() {
        assert!(call_problems("${upper(a)}").is_empty());
        assert!(call_problems("${nope(1)}")[0].contains("not a function"));
        assert!(call_problems("${upper()}")[0].contains("argument"));
    }
}

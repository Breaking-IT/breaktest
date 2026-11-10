//! Text with `${variable}` references. `$$` writes a literal `$`.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    Text(String),
    Variable(String),
}

pub fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Splits text into literal parts and variable references.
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
            let end = after.find('}').ok_or_else(|| format!("`${{` is not closed in `{text}`"))?;
            let name = after[..end].trim();
            if !is_name(name) {
                return Err(format!(
                    "`${{{}}}` is not a variable name; names use letters, digits and `_`. For an expression, use a script",
                    &after[..end]
                ));
            }
            if !literal.is_empty() {
                segments.push(Segment::Text(std::mem::take(&mut literal)));
            }
            segments.push(Segment::Variable(name.to_owned()));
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

/// The variables a text refers to.
pub fn variables(text: &str) -> Result<Vec<String>, String> {
    Ok(parse(text)?.into_iter().filter_map(|s| if let Segment::Variable(name) = s { Some(name) } else { None }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_text_and_variables() {
        assert_eq!(
            parse("/api/${id}/x$$y").unwrap(),
            vec![Segment::Text("/api/".into()), Segment::Variable("id".into()), Segment::Text("/x$y".into())]
        );
        assert_eq!(parse("costs $5").unwrap(), vec![Segment::Text("costs $5".into())]);
        assert!(parse("${open").unwrap_err().contains("not closed"));
        assert!(parse("${a b}").unwrap_err().contains("not a variable name"));
    }
}

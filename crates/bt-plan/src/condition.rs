//! Conservative native condition grammar. Anything outside it remains JavaScript.
#[derive(Debug, Clone)]
pub enum Expr {
    Or(Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    /// Left, operator, right, and whether `==`/`!=` compare as numbers (one side is a bare
    /// number literal, as `${n} == 0`; JavaScript and JEXL compare those numerically).
    Compare(String, String, String, bool),
    Bool(String),
}
fn split<'a>(s: &'a str, op: &str) -> Option<(&'a str, &'a str)> {
    let b = s.as_bytes();
    let (mut quote, mut braces, mut parens, mut i) = (None, 0usize, 0usize, 0usize);
    while i < b.len() {
        let c = b[i];
        if let Some(q) = quote {
            if c == b'\\' {
                i += 2;
                continue;
            }
            if c == q {
                quote = None
            }
        } else {
            match c {
                b'\'' | b'"' => quote = Some(c),
                b'{' => braces += 1,
                b'}' => braces = braces.saturating_sub(1),
                b'(' if braces == 0 => parens += 1,
                b')' if braces == 0 => parens = parens.saturating_sub(1),
                _ => {}
            }
            if quote.is_none() && braces == 0 && parens == 0 && s[i..].starts_with(op) {
                return Some((&s[..i], &s[i + op.len()..]));
            }
        }
        i += if c.is_ascii() {
            1
        } else {
            s[i..].chars().next()?.len_utf8()
        };
    }
    None
}
fn operand(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(quote @ ('"' | '\'')) = s.chars().next() {
        let mut chars = s.chars().skip(1);
        let mut value = String::new();
        while let Some(c) = chars.next() {
            if c == quote {
                return chars.next().is_none().then_some(value);
            }
            if c == '\\' {
                let escaped = chars.next()?;
                match escaped {
                    '\\' | '\'' | '"' => value.push(escaped),
                    _ => {
                        value.push('\\');
                        value.push(escaped);
                    }
                }
            } else {
                value.push(c);
            }
        }
        return None;
    }
    if s == "true" || s == "false" || s.parse::<f64>().is_ok() {
        return Some(s.into());
    }
    if s.starts_with("${")
        && s.ends_with('}')
        && matches!(crate::template::parse(s).as_deref(), Ok([_]))
    {
        return Some(s.into());
    }
    None
}
pub fn parse(s: &str) -> Option<Expr> {
    parse_inner(s.trim(), 0)
}
fn parse_inner(s: &str, depth: usize) -> Option<Expr> {
    if depth > 64 {
        return None;
    }
    let s = s.trim();
    for op in ["||", "&&"] {
        if let Some((a, b)) = split(s, op) {
            let (a, b) = (
                Box::new(parse_inner(a, depth + 1)?),
                Box::new(parse_inner(b, depth + 1)?),
            );
            return Some(if op == "||" {
                Expr::Or(a, b)
            } else {
                Expr::And(a, b)
            });
        }
    }
    if s.starts_with('(') && s.ends_with(')') {
        return parse_inner(&s[1..s.len() - 1], depth + 1);
    }
    for op in ["==", "!=", "<=", ">=", "<", ">", " contains ", " matches "] {
        if let Some((a, b)) = split(s, op) {
            let numeric = [a, b].iter().any(|s| s.trim().parse::<f64>().is_ok());
            return Some(Expr::Compare(
                operand(a)?,
                op.trim().into(),
                operand(b)?,
                numeric,
            ));
        }
    }
    if let Some(name) = s.strip_prefix("defined(").and_then(|s| s.strip_suffix(')')) {
        let name = name.trim().trim_matches(['\'', '"']);
        if crate::template::is_name(name) {
            return Some(Expr::Bool(format!("${{defined({name})}}")));
        }
    }
    Some(Expr::Bool(operand(s)?))
}
pub fn texts(expr: &Expr) -> Vec<&str> {
    match expr {
        Expr::And(a, b) | Expr::Or(a, b) => texts(a).into_iter().chain(texts(b)).collect(),
        Expr::Compare(a, _, b, _) => vec![a, b],
        Expr::Bool(a) => vec![a],
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grammar() {
        for s in [
            "${x} == 'yes' && (${n} >= 2 || defined(token))",
            "true",
            "${text} contains 'é'",
            "${text} matches '^a.*$'",
        ] {
            assert!(parse(s).is_some(), "{s}");
        }
        for s in [
            "vars.get('x') == 'yes'",
            "Math.random() > .5",
            "x === 2",
            "\"a\" + \"b\" == \"ab\"",
            "'",
            "'unterminated",
        ] {
            assert!(parse(s).is_none(), "{s}");
        }
    }
}

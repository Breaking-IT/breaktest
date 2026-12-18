//! A small lexical tree. Keep argument lists and blocks intact so commas, dots
//! and apparent DSL calls inside comments and payloads never become actions.
use regex::Regex;
use std::sync::LazyLock;

#[derive(Debug)]
pub(super) struct Token {
    pub word: String,
    pub literal: Option<String>,
    pub children: Vec<Token>,
    pub line: usize,
    pub file: usize,
    pub offset: usize,
}

impl Token {
    pub fn id(&self) -> (usize, usize) {
        (self.file, self.offset)
    }
}

pub(super) fn parse(source: &str, file: usize) -> Result<Vec<Token>, String> {
    static LEX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r#"(?s)\s+|//[^\n]*|/\*.*?\*/|""".*?"""+|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])'|[\w$]+|=>|->|==|."#
    ).unwrap()
    });
    let mut stack = vec![Vec::<Token>::new()];
    let mut line = 1;
    for m in LEX.find_iter(source) {
        let s = m.as_str();
        let start = line;
        line += s.matches('\n').count();
        if s.trim().is_empty() || s.starts_with("//") || s.starts_with("/*") {
            continue;
        }
        if matches!(s, ")" | "}" | "]") {
            if stack.len() == 1 {
                return Err(format!("unexpected {s} at line {line}"));
            }
            let children = stack.pop().unwrap();
            let open = stack.last_mut().unwrap().last_mut().unwrap();
            if !matches!(
                (open.word.as_str(), s),
                ("(", ")") | ("{", "}") | ("[", "]")
            ) {
                return Err(format!("unbalanced delimiters at line {line}"));
            }
            open.children = children;
            continue;
        }
        let literal = if s.starts_with("\"\"\"") {
            Some(s[3..s.len() - 3].to_owned())
        } else if s.starts_with('"') {
            serde_json::from_str(s).ok()
        } else {
            None
        };
        stack.last_mut().unwrap().push(Token {
            word: if literal.is_some() {
                "string literal"
            } else {
                s
            }
            .into(),
            literal,
            children: vec![],
            line: start,
            file,
            offset: m.start(),
        });
        if matches!(s, "(" | "{" | "[") {
            if stack.len() > 128 {
                return Err("nesting limit reached".into());
            }
            stack.push(vec![]);
        }
    }
    if stack.len() != 1 {
        return Err("unclosed delimiter".into());
    }
    Ok(stack.pop().unwrap())
}

pub(super) type Expr<'a> = &'a [Token];

pub(super) fn word(tokens: Expr<'_>) -> &str {
    tokens.first().map_or("", |t| t.word.as_str())
}

pub(super) fn args(tokens: Expr<'_>) -> impl Iterator<Item = Expr<'_>> {
    tokens.split(|t| t.word == ",").filter(|a| !a.is_empty())
}

#[derive(Clone, Copy)]
pub(super) struct Call<'a> {
    pub name: &'a Token,
    pub params: Expr<'a>,
    pub block: Option<Expr<'a>>,
}

/// Read a.b(...).c(...), including Scala's group("x"){...} and Java's .on(...).
pub(super) fn chain(mut tokens: Expr<'_>) -> Vec<Call<'_>> {
    let mut calls = vec![];
    while let Some((name, rest)) = tokens.split_first() {
        tokens = rest;
        let mut take_list = || {
            if matches!(word(tokens), "(" | "{") {
                let body = &tokens[0].children[..];
                tokens = &tokens[1..];
                Some(body)
            } else {
                None
            }
        };
        let params = take_list().unwrap_or_default();
        let mut block = take_list();
        if let [dot, on, body, ..] = tokens
            && dot.word == "."
            && on.word == "on"
            && body.word == "("
        {
            block = Some(&body.children);
            tokens = &tokens[3..];
        }
        calls.push(Call {
            name,
            params,
            block,
        });
        if word(tokens) != "." {
            break;
        }
        tokens = &tokens[1..];
    }
    calls
}

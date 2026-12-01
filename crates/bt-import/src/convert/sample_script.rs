//! A JSR223 or BeanShell post-processor that sets its sample's response time, latency or
//! status code (`prev.setElapsed`, `setLatency`, `setResponseCode`, or the same on
//! `SampleResult`) becomes the request's `after`, with `sample.setDuration`, `setLatency` and
//! `setStatus`.
//!
//! Only a script made entirely of what is known here is translated: those setters, failing the
//! sample (`setSuccessful(false)` with its `setResponseMessage`), local variables, `vars.get`
//! and `vars.put`, `log`, and plain arithmetic over the previous sample's times, numbers and
//! text. Anything else (control flow, other Java, `setSuccessful(true)`) leaves the whole script
//! to translate by hand, as before.

/// The script as the body of `after(received, sample)`, as the TypeScript import writes it
/// (with `vars` and `log` of the JMeter API), or `None` when it is not one translated here.
pub(super) fn translate(source: &str) -> Option<String> {
    if !sets_sample(source) {
        return None;
    }
    let tokens = tokenize(source)?;
    let mut translator = Translator::default();
    let mut statements = Vec::new();
    for statement in split(&tokens) {
        if let Some(code) = translator.statement(statement)? {
            statements.push(code);
        }
    }
    // A message is a failure's reason; without a failure it has nothing to say in bt.
    if translator.message.is_some() && !translator.failed {
        return None;
    }
    let message = translator.message.clone();
    let code: Vec<String> = statements
        .into_iter()
        .map(|s| match s {
            Out::Code(code) => code,
            Out::Fail => format!(
                "sample.fail({});",
                message
                    .as_deref()
                    .unwrap_or("\"the post-processor marked the sample failed\"")
            ),
        })
        .collect();
    Some(code.join("\n"))
}

/// Whether the script sets its sample's times or status at all.
pub(super) fn sets_sample(source: &str) -> bool {
    regex::Regex::new(r"(?:\bprev|\bSampleResult|\bgetPreviousResult\s*\(\s*\))\s*\.\s*set(?:Elapsed|Latency|ResponseCode)\s*\(")
        .expect("pattern")
        .is_match(source)
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Ident(String),
    Number(String),
    Text(String),
    Punct(char),
    /// The end of a line, outside parentheses: the end of a statement.
    Newline,
}

fn tokenize(source: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = source.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\n' => {
                tokens.push(Token::Newline);
                i += 1;
            }
            c if c.is_whitespace() => i += 1,
            '/' if chars.get(i + 1) == Some(&'/') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '/' if chars.get(i + 1) == Some(&'*') => {
                i += 2;
                while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                    i += 1;
                }
                i += 2;
            }
            '"' | '\'' => {
                let quote = c;
                let mut text = String::new();
                i += 1;
                loop {
                    let c = *chars.get(i)?;
                    i += 1;
                    match c {
                        c if c == quote => break,
                        '\\' => {
                            let escaped = *chars.get(i)?;
                            i += 1;
                            text.push(match escaped {
                                'n' => '\n',
                                't' => '\t',
                                'r' => '\r',
                                '"' | '\'' | '\\' => escaped,
                                _ => return None,
                            });
                        }
                        // A Groovy GString interpolates; not translated here.
                        '$' if quote == '"' => return None,
                        '\n' => return None,
                        c => text.push(c),
                    }
                }
                tokens.push(Token::Text(text));
            }
            c if c.is_ascii_digit() => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                    i += 1;
                }
                let number: String = chars[start..i].iter().collect();
                number.parse::<f64>().ok()?;
                // Groovy and Java number suffixes.
                if i < chars.len() && "lLdDfF".contains(chars[i]) {
                    i += 1;
                }
                tokens.push(Token::Number(number));
            }
            c if c.is_alphabetic() || c == '_' || c == '$' => {
                let start = i;
                while i < chars.len()
                    && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$')
                {
                    i += 1;
                }
                tokens.push(Token::Ident(chars[start..i].iter().collect()));
            }
            '(' | ')' | '.' | ',' | '+' | '-' | '*' | '/' | '%' | ';' | '=' => {
                tokens.push(Token::Punct(c));
                i += 1;
            }
            _ => return None,
        }
    }
    Some(tokens)
}

/// The statements: split at `;` and at line ends outside parentheses. A line that ends in an
/// operator or a dot goes on, as in Groovy.
fn split(tokens: &[Token]) -> Vec<&[Token]> {
    let mut statements = Vec::new();
    let (mut depth, mut start) = (0i32, 0);
    for (i, token) in tokens.iter().enumerate() {
        match token {
            Token::Punct('(') => depth += 1,
            Token::Punct(')') => depth -= 1,
            Token::Punct(';') if depth == 0 => {
                statements.push(&tokens[start..i]);
                start = i + 1;
            }
            Token::Newline if depth == 0 => {
                let continues = matches!(
                    tokens[start..i].last(),
                    Some(Token::Punct('+' | '-' | '*' | '/' | '%' | '.' | '=' | ','))
                ) || matches!(tokens.get(i + 1), Some(Token::Punct('.')));
                if !continues {
                    statements.push(&tokens[start..i]);
                    start = i + 1;
                }
            }
            _ => {}
        }
    }
    statements.push(&tokens[start..]);
    statements.retain(|s| s.iter().any(|t| *t != Token::Newline));
    statements
}

enum Out {
    Code(String),
    /// `sample.fail` with the script's message, which may come later in the script.
    Fail,
}

/// What an expression gives, as far as it matters for the setters.
#[derive(Clone, Copy, PartialEq)]
enum Type {
    Number,
    Text,
    Unknown,
}

#[derive(Default)]
struct Translator {
    locals: std::collections::HashMap<String, Type>,
    message: Option<String>,
    failed: bool,
}

const DECLARATIONS: [&str; 13] = [
    "def", "var", "let", "const", "long", "Long", "int", "Integer", "double", "Double", "float",
    "String", "Object",
];

impl Translator {
    fn statement(&mut self, tokens: &[Token]) -> Option<Option<Out>> {
        let tokens: Vec<Token> = tokens
            .iter()
            .filter(|t| **t != Token::Newline)
            .cloned()
            .collect();
        // Imports name Java classes; what is translated needs none.
        if matches!(tokens.first(), Some(Token::Ident(word)) if word == "import") {
            return Some(None);
        }
        let mut p = Parser {
            tokens: &tokens,
            at: 0,
            locals: &self.locals,
        };
        // A local variable, declared or assigned.
        let declared = matches!(
            (tokens.first(), tokens.get(1), tokens.get(2)),
            (Some(Token::Ident(word)), Some(Token::Ident(_)), Some(Token::Punct('=')))
                if DECLARATIONS.contains(&word.as_str()) || (word == "final")
        ) || matches!(
            (tokens.first(), tokens.get(1), tokens.get(2), tokens.get(3)),
            (Some(Token::Ident(f)), Some(Token::Ident(word)), Some(Token::Ident(_)), Some(Token::Punct('=')))
                if f == "final" && DECLARATIONS.contains(&word.as_str())
        );
        if declared {
            let at = tokens
                .iter()
                .position(|t| *t == Token::Punct('='))
                .expect("checked");
            let Token::Ident(name) = &tokens[at - 1] else {
                return None;
            };
            let declared_as = match &tokens[at - 2] {
                Token::Ident(t)
                    if [
                        "long", "Long", "int", "Integer", "double", "Double", "float",
                    ]
                    .contains(&t.as_str()) =>
                {
                    Some(Type::Number)
                }
                Token::Ident(t) if t == "String" => Some(Type::Text),
                _ => None,
            };
            p.at = at + 1;
            let (code, kind) = p.expression()?;
            p.end()?;
            let (code, kind) = match declared_as {
                Some(Type::Number) if kind != Type::Number => {
                    (format!("Number({code})"), Type::Number)
                }
                Some(Type::Text) if kind != Type::Text => (format!("String({code})"), Type::Text),
                _ => (code, kind),
            };
            self.locals.insert(name.clone(), kind);
            return Some(Some(Out::Code(format!("let {} = {code};", js_name(name)))));
        }
        if let (Some(Token::Ident(name)), Some(Token::Punct('='))) = (tokens.first(), tokens.get(1))
        {
            let kind = *self.locals.get(name)?;
            p.at = 2;
            let (code, given) = p.expression()?;
            p.end()?;
            let code = match kind {
                Type::Number if given != Type::Number => format!("Number({code})"),
                _ => code,
            };
            return Some(Some(Out::Code(format!("{} = {code};", js_name(name)))));
        }
        // A call: on the sample, on vars or on log.
        let (receiver, method, args) = p.call()?;
        p.end()?;
        let one = |args: &[(String, Type)]| (args.len() == 1).then(|| args[0].clone());
        let number = |(code, kind): (String, Type)| match kind {
            Type::Number => code,
            _ => format!("Number({code})"),
        };
        let code = match (receiver.as_str(), method.as_str()) {
            ("prev" | "SampleResult", "setElapsed") => {
                format!("sample.setDuration({});", number(one(&args)?))
            }
            ("prev" | "SampleResult", "setLatency") => {
                format!("sample.setLatency({});", number(one(&args)?))
            }
            ("prev" | "SampleResult", "setResponseCode") => {
                let arg = one(&args)?;
                let status = match arg.0.trim_matches('"').parse::<u16>() {
                    Ok(code) if arg.1 == Type::Text => code.to_string(),
                    _ => number(arg),
                };
                format!("sample.setStatus({status});")
            }
            ("prev" | "SampleResult", "setResponseMessage") => {
                if self.message.is_some() {
                    return None;
                }
                self.message = Some(one(&args)?.0);
                return Some(None);
            }
            ("prev" | "SampleResult", "setSuccessful") => {
                // Only a failure: a script cannot make a failed bt sample pass.
                if one(&args)?.0 != "false" {
                    return None;
                }
                self.failed = true;
                return Some(Some(Out::Fail));
            }
            ("vars", "put") if args.len() == 2 => {
                format!("vars.put({}, {});", args[0].0, args[1].0)
            }
            ("vars", "remove") => format!("vars.remove({});", one(&args)?.0),
            ("log", level @ ("info" | "warn" | "error" | "debug")) => {
                format!("log.{level}({});", one(&args)?.0)
            }
            _ => return None,
        };
        Some(Some(Out::Code(code)))
    }
}

/// A name as JavaScript can have it: not one of its reserved words.
fn js_name(name: &str) -> String {
    const RESERVED: [&str; 8] = [
        "function", "new", "delete", "typeof", "in", "of", "class", "await",
    ];
    if RESERVED.contains(&name) {
        format!("{name}_")
    } else {
        name.to_owned()
    }
}

struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
    locals: &'a std::collections::HashMap<String, Type>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn eat(&mut self, c: char) -> Option<()> {
        (self.peek() == Some(&Token::Punct(c))).then(|| self.at += 1)
    }

    fn end(&self) -> Option<()> {
        (self.at == self.tokens.len()).then_some(())
    }

    fn ident(&mut self) -> Option<String> {
        match self.peek()? {
            Token::Ident(name) => {
                let name = name.clone();
                self.at += 1;
                Some(name)
            }
            _ => None,
        }
    }

    fn arguments(&mut self) -> Option<Vec<(String, Type)>> {
        self.eat('(')?;
        let mut args = Vec::new();
        if self.eat(')').is_some() {
            return Some(args);
        }
        loop {
            args.push(self.expression()?);
            if self.eat(')').is_some() {
                return Some(args);
            }
            self.eat(',')?;
        }
    }

    /// `receiver.method(args)` as a statement; `ctx.getPreviousResult()` is `prev`.
    fn call(&mut self) -> Option<(String, String, Vec<(String, Type)>)> {
        let mut receiver = self.ident()?;
        if receiver == "ctx" {
            self.eat('.')?;
            (self.ident()? == "getPreviousResult").then_some(())?;
            self.arguments()?.is_empty().then_some(())?;
            receiver = "prev".into();
        }
        self.eat('.')?;
        let method = self.ident()?;
        let args = self.arguments()?;
        Some((receiver, method, args))
    }

    fn expression(&mut self) -> Option<(String, Type)> {
        let (mut code, mut kind) = self.term()?;
        while let Some(Token::Punct(op @ ('+' | '-'))) = self.peek().cloned() {
            self.at += 1;
            let (right, right_kind) = self.term()?;
            kind = match (op, kind, right_kind) {
                (_, Type::Number, Type::Number) => Type::Number,
                ('+', Type::Text, _) | ('+', _, Type::Text) => Type::Text,
                // Groovy's `-` on text removes; JavaScript's subtracts. Not translated.
                ('-', Type::Text, _) | ('-', _, Type::Text) => return None,
                _ => Type::Unknown,
            };
            code = format!("{code} {op} {right}");
        }
        Some((code, kind))
    }

    fn term(&mut self) -> Option<(String, Type)> {
        let (mut code, mut kind) = self.unary()?;
        while let Some(Token::Punct(op @ ('*' | '/' | '%'))) = self.peek().cloned() {
            self.at += 1;
            let (right, right_kind) = self.unary()?;
            (kind != Type::Text && right_kind != Type::Text).then_some(())?;
            code = format!("{code} {op} {right}");
            kind = if kind == Type::Number && right_kind == Type::Number {
                Type::Number
            } else {
                Type::Unknown
            };
        }
        Some((code, kind))
    }

    fn unary(&mut self) -> Option<(String, Type)> {
        if self.eat('-').is_some() {
            let (code, kind) = self.unary()?;
            (kind != Type::Text).then_some(())?;
            return Some((format!("-{code}"), kind));
        }
        let (mut code, mut kind) = self.primary()?;
        // Methods of the value: Groovy's conversions, and text's own.
        while self.eat('.').is_some() {
            let method = self.ident()?;
            let args = self.arguments()?;
            (code, kind) = match (method.as_str(), args.len()) {
                ("toString", 0) => (format!("String({code})"), Type::Text),
                ("toLong" | "toInteger" | "toDouble" | "toFloat" | "toBigDecimal", 0)
                | ("longValue" | "intValue" | "doubleValue", 0) => {
                    (format!("Number({code})"), Type::Number)
                }
                ("trim", 0) if kind != Type::Number => (format!("{code}.trim()"), Type::Text),
                _ => return None,
            };
        }
        Some((code, kind))
    }

    fn primary(&mut self) -> Option<(String, Type)> {
        match self.peek()?.clone() {
            Token::Number(n) => {
                self.at += 1;
                Some((n, Type::Number))
            }
            Token::Text(text) => {
                self.at += 1;
                Some((serde_json::to_string(&text).ok()?, Type::Text))
            }
            Token::Punct('(') => {
                self.at += 1;
                // A Java cast: `(long) x`.
                if let (Some(Token::Ident(t)), Some(Token::Punct(')'))) =
                    (self.peek().cloned(), self.tokens.get(self.at + 1))
                    && [
                        "long", "int", "double", "float", "Long", "Integer", "Double",
                    ]
                    .contains(&t.as_str())
                {
                    self.at += 2;
                    let (code, _) = self.unary()?;
                    return Some((format!("Number({code})"), Type::Number));
                }
                let (code, kind) = self.expression()?;
                self.eat(')')?;
                Some((format!("({code})"), kind))
            }
            Token::Ident(name) => {
                self.at += 1;
                self.named(&name)
            }
            _ => None,
        }
    }

    /// A name, and the call on it: a local, or the JMeter and Java API known here.
    fn named(&mut self, name: &str) -> Option<(String, Type)> {
        if let Some(kind) = self.locals.get(name) {
            return Some((js_name(name), *kind));
        }
        match name {
            "true" | "false" => return Some((name.to_owned(), Type::Unknown)),
            "null" => return Some(("undefined".into(), Type::Unknown)),
            _ => {}
        }
        self.eat('.')?;
        let mut receiver = name.to_owned();
        let mut method = self.ident()?;
        if receiver == "ctx" && method == "getPreviousResult" {
            self.arguments()?.is_empty().then_some(())?;
            self.eat('.')?;
            receiver = "prev".into();
            method = self.ident()?;
        }
        let args = self.arguments()?;
        let one = || (args.len() == 1).then(|| args[0].clone());
        Some(match (receiver.as_str(), method.as_str(), args.len()) {
            ("prev" | "SampleResult", "getTime", 0) => ("received.duration".into(), Type::Number),
            ("prev" | "SampleResult", "getLatency", 0) => ("received.latency".into(), Type::Number),
            ("prev" | "SampleResult", "getResponseCode", 0) => {
                ("String(received.status)".into(), Type::Text)
            }
            ("prev" | "SampleResult", "getResponseDataAsString", 0) => {
                ("received.text()".into(), Type::Text)
            }
            ("vars", "get", 1) => (format!("vars.get({})", one()?.0), Type::Unknown),
            (
                "Long" | "Integer" | "Double" | "Float",
                "parseLong" | "parseInt" | "parseDouble" | "parseFloat" | "valueOf",
                1,
            ) => (format!("Number({})", one()?.0), Type::Number),
            ("String", "valueOf", 1) => (format!("String({})", one()?.0), Type::Text),
            ("System", "currentTimeMillis", 0) => ("Date.now()".into(), Type::Number),
            ("Math", "round" | "abs" | "floor" | "ceil", 1) => {
                let arg = one()?;
                (arg.1 != Type::Text).then_some(())?;
                (format!("Math.{method}({})", arg.0), Type::Number)
            }
            ("Math", "max" | "min", 2) => {
                (args.iter().all(|a| a.1 != Type::Text)).then_some(())?;
                (
                    format!("Math.{method}({}, {})", args[0].0, args[1].0),
                    Type::Number,
                )
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::translate;

    #[test]
    fn the_sample_setters_become_after_setters() {
        assert_eq!(
            translate(
                "import org.apache.jmeter.samplers.SampleResult;\n\
                 // The server's own time, without the queue in front of it.\n\
                 long server = Long.parseLong(vars.get(\"serverMs\"))\n\
                 prev.setElapsed(server);\n\
                 prev.setLatency(prev.getLatency() - 5)\n\
                 prev.setResponseCode(\"201\")"
            )
            .unwrap(),
            "let server = Number(vars.get(\"serverMs\"));\n\
             sample.setDuration(server);\n\
             sample.setLatency(received.latency - 5);\n\
             sample.setStatus(201);"
        );
        assert_eq!(
            translate("SampleResult.setElapsed(vars.get('t') as long)"),
            None,
            "a Groovy `as` is not translated"
        );
        assert_eq!(
            translate("ctx.getPreviousResult().setElapsed(vars.get('t').toLong() * 1000)").unwrap(),
            "sample.setDuration(Number(vars.get(\"t\")) * 1000);"
        );
        assert_eq!(
            translate("def code = vars.get('code')\nSampleResult.setResponseCode(code)").unwrap(),
            "let code = vars.get(\"code\");\nsample.setStatus(Number(code));"
        );
    }

    #[test]
    fn a_failure_takes_its_message_from_anywhere_in_the_script() {
        assert_eq!(
            translate(
                "SampleResult.setResponseCode(500); SampleResult.setResponseMessage('bad'); SampleResult.setSuccessful(false)"
            )
            .unwrap(),
            "sample.setStatus(500);\nsample.fail(\"bad\");"
        );
        assert_eq!(
            translate("prev.setSuccessful(false)\nprev.setElapsed(prev.getTime() + 10)").unwrap(),
            "sample.fail(\"the post-processor marked the sample failed\");\nsample.setDuration(received.duration + 10);"
        );
    }

    #[test]
    fn what_is_not_known_here_is_left_to_translate_by_hand() {
        for script in [
            // Nothing set on the sample: the import's usual TODO.
            "vars.put('a', '1')",
            // Control flow.
            "if (prev.getTime() > 100) prev.setElapsed(100)",
            // A pass, which bt cannot record over a failed check.
            "prev.setResponseCode('200'); prev.setSuccessful(true)",
            // A message without a failure.
            "prev.setElapsed(1); prev.setResponseMessage('x')",
            // A GString.
            "prev.setResponseCode(\"${code}\")",
            // Other Java.
            "prev.setElapsed(new Date().getTime())",
            "prev.setElapsed(prev.getEndTime() - prev.getStartTime())",
            // Text arithmetic that differs between Groovy and JavaScript.
            "prev.setElapsed(vars.get('a') - 'b')",
        ] {
            assert_eq!(translate(script), None, "{script}");
        }
    }

    #[test]
    fn vars_and_log_lines_beside_the_setters_are_kept() {
        assert_eq!(
            translate(
                "String total = prev.getTime() + 2\n\
                 vars.put('total', total)\n\
                 log.info('total ' + total)\n\
                 prev.setElapsed(Math.max(0, prev.getTime() - 3))"
            )
            .unwrap(),
            "let total = String(received.duration + 2);\n\
             vars.put(\"total\", total);\n\
             log.info(\"total \" + total);\n\
             sample.setDuration(Math.max(0, received.duration - 3));"
        );
    }
}

//! Plan text, functions, data and conditions as TypeScript expressions.
use super::code::{Code, INDENT, one_line};
use super::names::vars_member;
use super::{Emitter, Status};
use crate::ir;
use bt_plan::template::Segment;
use bt_plan::ts_syntax::quote;
use serde::Serialize;
use serde_json::Value;

/// An optional value as plan data.
pub(super) fn optional<T: Serialize>(value: &Option<T>) -> Result<Option<Value>, String> {
    value.as_ref().map(data_of).transpose()
}
/// A template as it was written, for a message.
fn render(segments: &[Segment]) -> String {
    segments
        .iter()
        .map(|segment| match segment {
            Segment::Text(text) => text.clone(),
            Segment::Variable(name) => format!("${{{name}}}"),
            Segment::Call { name, arguments } => format!(
                "${{{name}({})}}",
                arguments
                    .iter()
                    .map(|a| render(a))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Segment::Expression(code) => format!("${{= {code}}}"),
        })
        .collect()
}

/// A value as plan data.
pub(super) fn data_of<T: Serialize>(value: &T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|e| e.to_string())
}

impl Emitter<'_> {
    /// A text with `${...}` as a string, a variable, an expression or a template literal.
    /// Plan text: `$$` is a `$`.
    pub(super) fn text(&self, s: &str) -> Result<String, String> {
        if !s.contains("${") && !s.contains("$$") {
            return Ok(quote(s));
        }
        match bt_plan::template::parse(s) {
            Ok(segments) => Ok(self.segments(&segments)),
            Err(problem) => {
                self.note(
                    Status::Approximated,
                    "text",
                    &format!("{problem}; it is sent as written"),
                );
                Ok(quote(s))
            }
        }
    }
    fn segments(&self, segments: &[Segment]) -> String {
        match segments {
            [] => "\"\"".into(),
            [Segment::Text(text)] => quote(text),
            [one] => self.segment(one),
            _ => {
                let mut body = String::new();
                for segment in segments {
                    match segment {
                        Segment::Text(text) => {
                            for c in text.chars() {
                                match c {
                                    '`' | '\\' => {
                                        body.push('\\');
                                        body.push(c);
                                    }
                                    '$' => body.push_str("\\$"),
                                    '\n' => body.push_str("\\n"),
                                    '\r' => body.push_str("\\r"),
                                    c => body.push(c),
                                }
                            }
                        }
                        other => body.push_str(&format!("${{{}}}", self.segment(other))),
                    }
                }
                format!("`{body}`")
            }
        }
    }
    fn segment(&self, segment: &Segment) -> String {
        match segment {
            Segment::Text(text) => quote(text),
            Segment::Variable(name) => self.read(name),
            Segment::Call { name, arguments } => self
                .call(name, arguments)
                .unwrap_or_else(|| self.untranslated(&render(std::slice::from_ref(segment)))),
            Segment::Expression(_) => self.untranslated(&render(std::slice::from_ref(segment))),
        }
    }
    /// A variable of the user: extracted, or from the profile; a secret, `${__bt_secret.NAME}`,
    /// as `vu.secret("NAME")` (encoded as [`crate::secret_variable`] says).
    pub(super) fn read(&self, key: &str) -> String {
        crate::secret_expression(key).unwrap_or_else(|| vars_member(key))
    }
    /// A plan function as the TypeScript that gives the same text, when there is one.
    fn call(&self, name: &str, arguments: &[Vec<Segment>]) -> Option<String> {
        let argument = |i: usize| arguments.get(i).map(|a| self.segments(a));
        let literal = |i: usize| match arguments.get(i).map(Vec::as_slice) {
            Some([Segment::Text(text)]) => Some(text.trim().to_owned()),
            Some([]) => Some(String::new()),
            _ => None,
        };
        let number = |i: usize| literal(i).and_then(|t| t.parse::<i64>().ok());
        Some(match (name, arguments.len()) {
            ("uuid", 0) => "crypto.randomUUID()".into(),
            ("random", 2) => match (number(0), number(1)) {
                (Some(min), Some(max)) if min <= max => format!(
                    "String({min} + Math.floor(Math.random() * {}))",
                    max - min + 1
                ),
                _ => {
                    let (min, max) = (argument(0)?, argument(1)?);
                    format!(
                        "String(Math.floor(Number({min}) + Math.random() * (Number({max}) - Number({min}) + 1)))"
                    )
                }
            },
            ("timeShift", count @ (2 | 3)) => {
                let args = (0..count).map(argument).collect::<Option<Vec<_>>>()?;
                format!("timeShift({})", args.join(", "))
            }
            ("store", 2) => format!("({} = {})", self.read(&literal(0)?), argument(1)?),
            ("epochMs", 0) => "String(Date.now())".into(),
            ("time", 0) => "String(Date.now())".into(),
            ("time", 1) if literal(0).as_deref() == Some("") => "String(Date.now())".into(),
            ("time", 1) if literal(0).as_deref() == Some("/1000") => {
                "String(Math.floor(Date.now() / 1000))".into()
            }
            // A Java date pattern, which the runtime's `format` takes as it is.
            ("time", 1) => format!("format(undefined, {})", argument(0)?),
            ("randomString", 2) => {
                let length = match number(0) {
                    Some(n) => n.to_string(),
                    None => format!("Number({})", argument(0)?),
                };
                let chars = argument(1)?;
                format!(
                    "Array.from({{ length: {length} }}, () => {chars}.charAt(Math.floor(Math.random() * {chars}.length))).join(\"\")"
                )
            }
            // Character codes, decimal or 0x hex as JMeter's __char takes them.
            ("char", count) if count > 0 => {
                let codes = (0..count)
                    .map(|i| {
                        let raw = literal(i)?;
                        let code = match raw.strip_prefix("0x").or(raw.strip_prefix("0X")) {
                            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                            None => raw.parse::<u32>().ok()?,
                        };
                        char::from_u32(code).map(|_| code.to_string())
                    })
                    .collect::<Option<Vec<_>>>()?;
                format!("String.fromCharCode({})", codes.join(", "))
            }
            ("urlEncode", 1) => format!("{}({})", self.helper("formEncode"), argument(0)?),
            ("urlDecode", 1) => format!(
                "decodeURIComponent(String({}).replace(/\\+/g, \" \"))",
                argument(0)?
            ),
            ("unescapeHtml", 1) => format!("{}({})", self.helper("unescapeHtml"), argument(0)?),
            // JMeter's __V: the variable named by the text, or the name when there is none.
            ("var", 2) if arguments[0] == arguments[1] => {
                let name = argument(0)?;
                format!("String(vu.vars[{name}] ?? {name})")
            }
            ("lower", 1) => format!("String({}).toLowerCase()", argument(0)?),
            ("upper", 1) => format!("String({}).toUpperCase()", argument(0)?),
            ("base64", 1) => format!("btoa({})", argument(0)?),
            ("defined", 1) => format!("String({} !== undefined)", self.read(&literal(0)?)),
            ("sum", count) if count > 0 => format!(
                "String({})",
                (0..count)
                    .map(|i| argument(i).map(|a| format!("Number({a})")))
                    .collect::<Option<Vec<_>>>()?
                    .join(" + ")
            ),
            _ => return None,
        })
    }
    /// The name of a helper function of the module, declared the first time it is used.
    fn helper(&self, what: &'static str) -> String {
        if let Some(function) = self.helpers.borrow().get(what) {
            return function.clone();
        }
        let function = self.symbol(what, what);
        let code = match what {
            "formEncode" => format!(
                "// JMeter's __urlencode, and an HTTP argument JMeter encodes: form encoding, `+` for a space.\nfunction {function}(text: string): string {{\n{INDENT}return new URLSearchParams([[\"\", String(text)]]).toString().slice(1);\n}}\n"
            ),
            "unescapeHtml" => format!(
                "// JMeter's __unescapeHtml: character references (`&#60;`, `&#x3c;`) and the common named ones\n// (`&amp; &lt; &gt; &quot; &apos; &nbsp;`) as the characters they stand for; other names stay as written.\nfunction {function}(text: string): string {{\n{INDENT}const named: Record<string, string> = {{ amp: \"&\", lt: \"<\", gt: \">\", quot: \"\\\"\", apos: \"'\", nbsp: \"\\u00a0\" }};\n{INDENT}return String(text).replace(/&(#[xX][0-9a-fA-F]+|#[0-9]+|[a-zA-Z]+);/g, (whole: string, name: string) =>\n{INDENT}{INDENT}name[0] !== \"#\" ? named[name] ?? whole\n{INDENT}{INDENT}: String.fromCodePoint(name[1] === \"x\" || name[1] === \"X\" ? parseInt(name.slice(2), 16) : parseInt(name.slice(1), 10)));\n}}\n"
            ),
            _ => unreachable!("no helper {what}"),
        };
        self.declarations.borrow_mut().push(code);
        self.helpers.borrow_mut().insert(what, function.clone());
        function
    }
    /// A call to the helper that fails with `what`: the run says what is left to translate.
    fn untranslated(&self, what: &str) -> String {
        let declared = self.untranslated.borrow().clone();
        let function = match declared {
            Some(function) => function,
            None => {
                let function = self.symbol("untranslated", "untranslated");
                self.declarations.borrow_mut().push(format!(
                    "// JMeter functions and expressions the import could not write in TypeScript call this:\n// what uses one fails, with this error, until it is translated.\nfunction {function}(what: string): string {{\n{INDENT}throw new Error(`not translated: ${{what}}`);\n}}\n"
                ));
                *self.untranslated.borrow_mut() = Some(function.clone());
                function
            }
        };
        let reason = format!("translate `{what}`; until then what uses it fails when it runs");
        self.note(Status::Todo, "function", &reason);
        self.pending.borrow_mut().push(reason);
        format!("{function}({})", quote(what))
    }
    pub(super) fn data(&self, v: &Value) -> Result<Code, String> {
        Ok(match v {
            Value::String(s) => Code::Text(self.text(s)?),
            Value::Array(items) => Code::List(
                items
                    .iter()
                    .map(|item| self.data(item))
                    .collect::<Result<_, _>>()?,
            ),
            Value::Object(fields) => Code::Object(
                fields
                    .iter()
                    .map(|(key, value)| Ok((Some(key.clone()), self.data(value)?)))
                    .collect::<Result<_, String>>()?,
            ),
            other => Code::Text(other.to_string()),
        })
    }
    /// A value of the plan model as data.
    pub(super) fn value<T: Serialize>(&self, value: &T) -> Result<Code, String> {
        self.data(&data_of(value)?)
    }

    /// A plan condition as a TypeScript expression, and whether it needs the `vars` of a plan
    /// script around it. A condition that is neither is written as `false`, with a comment.
    pub(super) fn condition(
        &self,
        raw: &str,
        out: &mut String,
        depth: usize,
        element: &str,
    ) -> (String, bool) {
        if let Some(expression) = ir::condition::parse(raw) {
            // A function in it that TypeScript does not have makes it a condition to translate.
            let checkpoint = self.checkpoint();
            let native = self.native(&expression);
            if self.pending.borrow().len() == checkpoint.1 {
                return (native, false);
            }
            self.rewind(checkpoint);
        }
        if !raw.contains("${") && bt_plan::typescript::parses(raw, true) {
            return (raw.trim().to_owned(), true);
        }
        let consequence = if element == "while" {
            "the loop never runs"
        } else {
            "the steps below never run"
        };
        self.mark(
            out,
            depth,
            Status::Todo,
            element,
            &format!(
                "translate the condition `{}`; it is written as false, so {consequence}",
                one_line(raw)
            ),
        );
        ("false".into(), false)
    }
    /// The native condition grammar as TypeScript: `==` compares text, or numbers when one side
    /// is a number; `<` and the like compare numbers.
    fn native(&self, expression: &ir::condition::Expr) -> String {
        use ir::condition::Expr;
        let operand = |text: &str| self.text(text).unwrap_or_else(|_| quote(text));
        // A literal is text already.
        let string = |code: String| {
            if code.starts_with('"') {
                code
            } else {
                format!("String({code})")
            }
        };
        match expression {
            Expr::Or(a, b) => format!("({} || {})", self.native(a), self.native(b)),
            Expr::And(a, b) => format!("({} && {})", self.native(a), self.native(b)),
            Expr::Compare(a, op, b, numeric) => {
                let (a, b) = (operand(a), operand(b));
                match op.as_str() {
                    "==" | "!=" if *numeric => format!("Number({a}) {op}= Number({b})"),
                    "==" | "!=" => format!("{} {op}= {}", string(a), string(b)),
                    "<" | ">" | "<=" | ">=" => format!("Number({a}) {op} Number({b})"),
                    "contains" => format!("{}.includes({})", string(a), string(b)),
                    "matches" => format!("new RegExp({}).test({})", string(b), string(a)),
                    _ => "false".into(),
                }
            }
            Expr::Bool(text) => {
                if let Some(name) = text
                    .strip_prefix("${defined(")
                    .and_then(|rest| rest.strip_suffix(")}"))
                {
                    return format!("({} !== undefined)", self.read(name.trim()));
                }
                match text.as_str() {
                    "true" | "false" => text.clone(),
                    _ => format!("{} === \"true\"", string(operand(text))),
                }
            }
        }
    }
}

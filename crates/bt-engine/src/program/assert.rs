//! Compiled assertions.

use super::*;

/// One `assert` entry: every condition must come out as wanted.
#[derive(Default)]
pub struct Check {
    pub conds: Vec<Cond>,
}

pub struct Cond {
    /// False inside `not`: the test must fail.
    pub want: bool,
    pub test: Test,
}

pub enum Test {
    /// Accepted codes, as inclusive ranges.
    Status(Vec<(u16, u16)>),
    Header(HeaderName, Option<TextOp>),
    Text(In, TextOp),
    JsonPath(In, JsonPath, Option<Tpl>),
    /// Bytes received: at least, at most.
    Size(Option<u64>, Option<u64>),
    Duration(Duration),
}

pub enum TextOp {
    Contains(Tpl),
    Equals(Tpl),
    Regex(Rx),
}

impl Check {
    pub fn needs_body(&self) -> bool {
        self.conds.iter().any(|c| matches!(c.test, Test::Text(In::Body, _) | Test::JsonPath(In::Body, ..)))
    }

    pub fn needs_wire(&self) -> bool {
        self.conds.iter().any(|c| matches!(c.test, Test::Text(In::RequestHeaders, _)))
    }

    /// Whether this check decides which statuses pass: a `status` that must hold. A status
    /// inside `not` only excludes, so 4xx and 5xx still fail, as in JMeter without
    /// "Ignore Status".
    pub fn tests_status(&self) -> bool {
        self.conds.iter().any(|c| c.want && matches!(c.test, Test::Status(_)))
    }
}

impl Compiler<'_> {
    pub(super) fn check(&mut self, a: &m::Assert) -> Check {
        let mut conds = Vec::new();
        self.conds(a, true, &mut conds);
        Check { conds }
    }

    fn conds(&mut self, a: &m::Assert, want: bool, out: &mut Vec<Cond>) {
        let input = a.input.as_ref().map(|i| self.input(i)).unwrap_or(In::Body);
        if let Some(status) = &a.status {
            out.push(Cond { want, test: Test::Status(status.codes().into_iter().filter_map(|c| c.range().ok()).collect()) });
        }
        if let Some(header) = &a.header {
            match HeaderName::from_bytes(header.name.trim().as_bytes()) {
                Ok(name) => {
                    let op = if let Some(text) = &header.contains {
                        Some(TextOp::Contains(self.tpl(text)))
                    } else if let Some(text) = &header.equals {
                        Some(TextOp::Equals(self.tpl(text)))
                    } else if let Some(pattern) = &header.regex {
                        self.rx("header check", pattern).map(TextOp::Regex)
                    } else {
                        None
                    };
                    out.push(Cond { want, test: Test::Header(name, op) });
                }
                Err(_) => self.errors.push(format!("`{}` is not a valid header name", header.name)),
            }
        }
        if let Some(text) = &a.contains {
            out.push(Cond { want, test: Test::Text(input, TextOp::Contains(self.tpl(text))) });
        }
        if let Some(text) = &a.not_contains {
            out.push(Cond { want: !want, test: Test::Text(input, TextOp::Contains(self.tpl(text))) });
        }
        if let Some(pattern) = &a.regex
            && let Some(rx) = self.rx("check", pattern) {
                out.push(Cond { want, test: Test::Text(input, TextOp::Regex(rx)) });
            }
        match (&a.jsonpath, &a.equals) {
            (Some(path), equals) => {
                if let Some(path) = self.jsonpath(path) {
                    let equals = equals.as_ref().map(|v| self.tpl(&v.as_text()));
                    out.push(Cond { want, test: Test::JsonPath(input, path, equals) });
                }
            }
            (None, Some(expected)) => out.push(Cond { want, test: Test::Text(input, TextOp::Equals(self.tpl(&expected.as_text()))) }),
            (None, None) => {}
        }
        let size = a.size.as_ref();
        let min = size.and_then(|s| s.min.as_ref()).and_then(|s| s.bytes().ok());
        let max = size.and_then(|s| s.max.as_ref()).and_then(|s| s.bytes().ok()).or(a.max_size);
        if min.is_some() || max.is_some() {
            out.push(Cond { want, test: Test::Size(min, max) });
        }
        if let Some(limit) = a.duration.as_ref().and_then(|d| d.max).or(a.max_duration) {
            out.push(Cond { want, test: Test::Duration(limit.0) });
        }
        if let Some(inner) = &a.not {
            self.conds(inner, !want, out);
        }
    }
}

//! Compiled assertions.

use super::*;

#[derive(Default)]
pub struct Check {
    pub status: Vec<u16>,
    pub contains: Option<Tpl>,
    pub not_contains: Option<Tpl>,
    pub regex: Option<Regex>,
    pub jsonpath: Option<JsonPath>,
    pub equals: Option<Tpl>,
    pub max_duration: Option<Duration>,
    pub max_size: Option<u64>,
}

impl Compiler<'_> {
    pub(super) fn check(&mut self, a: &m::Assert) -> Check {
        Check {
            status: match &a.status {
                Some(m::StatusCheck::One(code)) => vec![*code],
                Some(m::StatusCheck::Any(codes)) => codes.clone(),
                None => Vec::new(),
            },
            contains: a.contains.as_ref().map(|t| self.tpl(t)),
            not_contains: a.not_contains.as_ref().map(|t| self.tpl(t)),
            regex: a.regex.as_ref().and_then(|p| Regex::new(p).ok()),
            jsonpath: a.jsonpath.as_ref().and_then(|p| self.jsonpath(p)),
            equals: a.equals.as_ref().map(|v| self.tpl(&v.as_text())),
            max_duration: a.max_duration.map(|d| d.0),
            max_size: a.max_size,
        }
    }
}

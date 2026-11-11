//! Compiled extractors.

use super::*;

pub struct Extractor {
    pub input: m::ExtractInput,
    pub slot: usize,
    pub source: Source,
    pub which: Which,
    pub default: Option<Tpl>,
}

pub enum Source {
    Regex(Regex, usize),
    JsonPath(JsonPath),
    Header(HeaderName),
    Css(scraper::Selector, Option<String>),
    Boundary(String, String),
}

#[derive(Clone, Copy)]
pub enum Which {
    First,
    Random,
    All,
    Nth(usize),
}

impl Compiler<'_> {
    pub(super) fn extractor(&mut self, name: &str, e: &m::Extract) -> Option<Extractor> {
        let source = if let Some(pattern) = &e.regex {
            let group = match &e.group {
                Some(m::Scalar::Number(n)) => n.as_u64().unwrap_or(1) as usize,
                _ => 1,
            };
            match Regex::new(pattern) {
                Ok(regex) => {
                    let group = if regex.captures_len() > group { group } else { 0 };
                    Source::Regex(regex, group)
                }
                Err(err) => {
                    self.errors.push(format!("extractor `{name}`: {err}"));
                    return None;
                }
            }
        } else if let Some(path) = &e.jsonpath {
            Source::JsonPath(self.jsonpath(path)?)
        } else if let Some(header) = &e.header {
            match HeaderName::from_bytes(header.as_bytes()) {
                Ok(header) => Source::Header(header),
                Err(_) => {
                    self.errors.push(format!("extractor `{name}`: `{header}` is not a valid header name"));
                    return None;
                }
            }
        } else if let Some(css) = &e.css {
            match scraper::Selector::parse(css) {
                Ok(selector) => Source::Css(selector, e.group.as_ref().map(|v| v.as_text())),
                Err(error) => { self.errors.push(format!("extractor `{name}`: invalid CSS selector: {error}")); return None; }
            }
        } else if let Some(boundary) = &e.boundary {
            Source::Boundary(boundary.left.clone(), boundary.right.clone())
        } else {
            self.errors.push(format!("extractor `{name}`: `xpath` is not available yet; use `css`, `regex`, `jsonpath`, `header` or `boundary`"));
            return None;
        };
        let which = match &e.which {
            Some(m::Scalar::Text(text)) if text == "random" => Which::Random,
            Some(m::Scalar::Text(text)) if text == "all" => Which::All,
            Some(m::Scalar::Number(n)) => Which::Nth(n.as_u64().unwrap_or(1).max(1) as usize),
            _ => Which::First,
        };
        Some(Extractor { input: e.source.unwrap_or(m::ExtractInput::Body), slot: self.slot(name), source, which, default: e.default.as_ref().map(|d| self.tpl(d)) })
    }
}

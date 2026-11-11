//! Compiled extractors.

use super::*;
use bt_plan::pattern::Pattern;

pub struct Extractor {
    pub from: In,
    pub slot: usize,
    pub source: Source,
    pub which: Which,
    pub default: Option<Tpl>,
    /// Finding nothing (and no default) fails the request; otherwise the variable stays.
    pub required: bool,
    /// Also write `name_1` … `name_<n>` and `name_matchNr` (with `Which::All`).
    pub jmeter_names: bool,
    /// What the extractor does, for the message when it finds nothing.
    pub what: String,
}

/// The text an extractor reads or an assertion tests.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum In {
    Body,
    Headers,
    Status,
    Url,
    RequestHeaders,
    Variable(usize),
}

pub enum Source {
    Regex(Rx, usize),
    /// A regex whose value is built from its groups (JMeter template).
    RegexTemplate(Rx, Vec<bt_plan::pattern::TemplatePart>),
    JsonPath(JsonPath),
    Header(HeaderName),
    Css(scraper::Selector, Option<String>),
    XPath(crate::xpath::XPathQuery),
    Boundary(String, String),
    /// The whole input.
    Whole,
}

/// A regular expression; one that holds `${...}` is filled in and compiled per use.
pub enum Rx {
    Static(Pattern),
    Dynamic(Tpl),
}

#[derive(Clone, Copy)]
pub enum Which {
    First,
    Random,
    All,
    Nth(usize),
}

impl Extractor {
    pub fn needs_body(&self) -> bool {
        self.from == In::Body && !matches!(self.source, Source::Header(_))
    }

    pub fn needs_wire(&self) -> bool {
        self.from == In::RequestHeaders
    }
}

impl In {
    /// How messages name this input.
    pub fn describe(&self, vars: &[String]) -> String {
        match self {
            In::Body => "the body".into(),
            In::Headers => "the response headers".into(),
            In::Status => "the status".into(),
            In::Url => "the URL".into(),
            In::RequestHeaders => "the request headers".into(),
            In::Variable(slot) => format!("variable `{}`", vars[*slot]),
        }
    }
}

impl Compiler<'_> {
    pub(super) fn input(&mut self, input: &m::Input) -> In {
        match input {
            m::Input::Named(m::InputName::Body) => In::Body,
            m::Input::Named(m::InputName::Headers) => In::Headers,
            m::Input::Named(m::InputName::Status) => In::Status,
            m::Input::Named(m::InputName::Url) => In::Url,
            m::Input::Named(m::InputName::RequestHeaders) => In::RequestHeaders,
            m::Input::Variable(v) => In::Variable(self.slot(&v.variable)),
        }
    }

    pub(super) fn rx(&mut self, context: &str, pattern: &str) -> Option<Rx> {
        if pattern.contains("${") {
            return Some(Rx::Dynamic(self.tpl(pattern)));
        }
        match Pattern::new(pattern) {
            Ok(pattern) => Some(Rx::Static(pattern)),
            Err(err) => {
                self.errors.push(format!("{context}: `{pattern}` is not a valid regular expression: {err}"));
                None
            }
        }
    }

    pub(super) fn extractor(&mut self, name: &str, e: &m::Extract) -> Option<Extractor> {
        let input = e.input();
        let context = format!("extractor `{name}`");
        let (source, what) = if let Some(pattern) = &e.regex {
            let group = match &e.group {
                Some(m::Scalar::Number(n)) => n.as_u64().unwrap_or(1) as usize,
                _ => 1,
            };
            let rx = self.rx(&context, pattern)?;
            let group = match &rx {
                Rx::Static(p) if p.captures_len() <= group => 0,
                _ => group,
            };
            match &e.template {
                Some(template) => (Source::RegexTemplate(rx, bt_plan::pattern::parse_template(template)), format!("regex `{pattern}`")),
                None => (Source::Regex(rx, group), format!("regex `{pattern}`")),
            }
        } else if let Some(path) = &e.jsonpath {
            (Source::JsonPath(self.jsonpath(path)?), format!("JSONPath `{path}`"))
        } else if let Some(header) = &e.header {
            match HeaderName::from_bytes(header.as_bytes()) {
                Ok(name) => (Source::Header(name), format!("header `{header}`")),
                Err(_) => {
                    self.errors.push(format!("{context}: `{header}` is not a valid header name"));
                    return None;
                }
            }
        } else if let Some(css) = &e.css {
            match scraper::Selector::parse(css) {
                Ok(selector) => (Source::Css(selector, e.group.as_ref().map(|v| v.as_text())), format!("CSS selector `{css}`")),
                Err(error) => {
                    self.errors.push(format!("{context}: invalid CSS selector: {error}"));
                    return None;
                }
            }
        } else if let Some(query) = &e.xpath {
            match crate::xpath::XPathQuery::new(query, e.namespaces.iter().map(|(p, u)| (p.clone(), u.clone())), e.fragment) {
                Ok(xpath) => (Source::XPath(xpath), format!("XPath `{query}`")),
                Err(error) => {
                    self.errors.push(format!("{context}: {error}"));
                    return None;
                }
            }
        } else if let Some(boundary) = &e.boundary {
            (Source::Boundary(boundary.left.clone(), boundary.right.clone()), format!("boundaries `{}` … `{}`", boundary.left, boundary.right))
        } else {
            (Source::Whole, "a value".to_owned())
        };
        let which = match &e.which {
            Some(m::Scalar::Text(text)) if text == "random" => Which::Random,
            Some(m::Scalar::Text(text)) if text == "all" => Which::All,
            Some(m::Scalar::Number(n)) => Which::Nth(n.as_u64().unwrap_or(1).max(1) as usize),
            _ => Which::First,
        };
        let from = self.input(&input);
        let what = format!("{what} in {}", input.describe());
        Some(Extractor {
            from,
            slot: self.slot(name),
            source,
            which,
            default: e.default.as_ref().map(|d| self.tpl(d)),
            required: e.required.unwrap_or(e.default.is_none()),
            jmeter_names: e.compat == Some(m::Compat::JmeterNames),
            what,
        })
    }
}

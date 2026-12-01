//! Compiled extractors.

use super::*;
use bt_plan::pattern::Pattern;

#[derive(Clone)]
pub struct Extractor {
    pub from: In,
    pub slot: usize,
    pub source: Source,
    pub which: Which,
    pub default: Option<Tpl>,
    /// Finding nothing (and no default) fails the request; otherwise the variable stays.
    pub required: bool,
    /// What the extractor does, for the message when it finds nothing.
    pub what: String,
    /// `compat: jmeterNames`: JMeter's numbered names are written too.
    pub jmeter_names: bool,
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

#[derive(Clone)]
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

/// A regular expression.
#[derive(Clone)]
pub enum Rx {
    Static(Pattern),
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
            In::Variable(slot) => format!(
                "variable `{}`",
                vars.get(*slot)
                    .map(String::as_str)
                    .unwrap_or("flow extraction")
            ),
        }
    }
}

/// Dynamic JavaScript options use the existing extractor schema and native implementations.
pub fn flow_extractor(
    name: &str,
    e: &m::Extract,
    slot_of: &impl Fn(String) -> usize,
) -> Result<Extractor, String> {
    let source = if let Some(p) = &e.regex {
        let pattern = Pattern::new(p)?;
        let group = match &e.group {
            Some(m::Scalar::Number(n)) => n.as_u64().unwrap_or(1) as usize,
            _ => 1,
        };
        let group = if pattern.captures_len() <= group {
            0
        } else {
            group
        };
        if let Some(t) = &e.template {
            Source::RegexTemplate(Rx::Static(pattern), bt_plan::pattern::parse_template(t))
        } else {
            Source::Regex(Rx::Static(pattern), group)
        }
    } else if let Some(p) = &e.jsonpath {
        Source::JsonPath(JsonPath::parse(p).map_err(|e| e.to_string())?)
    } else if let Some(h) = &e.header {
        Source::Header(HeaderName::from_bytes(h.as_bytes()).map_err(|e| e.to_string())?)
    } else if let Some(p) = &e.css {
        Source::Css(
            scraper::Selector::parse(p).map_err(|e| e.to_string())?,
            e.group.as_ref().map(|v| v.as_text()),
        )
    } else if let Some(p) = &e.xpath {
        Source::XPath(crate::xpath::XPathQuery::new(
            p,
            e.namespaces.iter().map(|(k, v)| (k.clone(), v.clone())),
            e.fragment,
        )?)
    } else if let Some(b) = &e.boundary {
        Source::Boundary(b.left.clone(), b.right.clone())
    } else {
        Source::Whole
    };
    let from = match e.input() {
        m::Input::Variable(v) => In::Variable(slot_of(v.variable)),
        m::Input::Named(n) => match n {
            m::InputName::Body => In::Body,
            m::InputName::Headers => In::Headers,
            m::InputName::Status => In::Status,
            m::InputName::Url => In::Url,
            m::InputName::RequestHeaders => In::RequestHeaders,
        },
    };
    let which = match &e.which {
        Some(m::Scalar::Text(s)) if s == "all" => Which::All,
        Some(m::Scalar::Text(s)) if s == "random" => Which::Random,
        Some(m::Scalar::Number(n)) => Which::Nth(n.as_u64().unwrap_or(1).max(1) as usize),
        _ => Which::First,
    };
    let jmeter_names = e.compat == Some(m::Compat::JmeterNames);
    Ok(Extractor {
        from,
        slot: slot_of(name.to_owned()),
        source,
        which,
        default: e.default.as_ref().map(|v| Tpl::literal(v)),
        required: e.required.unwrap_or(e.default.is_none()),
        // A TypeScript flow gets every match of `which: "all"` as an array; with `compat`,
        // also JMeter's numbered and group names, which imported scripts read.
        what: format!("extractor {name}"),
        jmeter_names,
    })
}

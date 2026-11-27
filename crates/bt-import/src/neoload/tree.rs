//! A small owned XML tree: what the NeoLoad repository is read into, and what the JMX is built
//! from before it is printed.

use crate::Error;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default)]
pub(super) struct N {
    pub tag: String,
    pub attrs: BTreeMap<String, String>,
    pub text: String,
    pub children: Vec<N>,
}

impl N {
    pub fn new(tag: &str) -> Self {
        Self {
            tag: tag.into(),
            ..Default::default()
        }
    }

    /// Parses NeoLoad XML: version 1.1 and an inline DTD, as NeoLoad writes them.
    pub fn parse(text: &str, what: &str) -> Result<Self, Error> {
        let text = text.replacen("<?xml version=\"1.1\"", "<?xml version=\"1.0\"", 1);
        let options = roxmltree::ParsingOptions {
            allow_dtd: true,
            nodes_limit: 5_000_000,
            ..Default::default()
        };
        let document = roxmltree::Document::parse_with_options(&text, options)
            .map_err(|e| format!("{what} is not readable XML: {e}"))?;
        fn walk(n: roxmltree::Node, depth: usize, what: &str) -> Result<N, Error> {
            if depth > 256 {
                return Err(format!("{what} nests deeper than 256 levels").into());
            }
            Ok(N {
                tag: n.tag_name().name().into(),
                attrs: n
                    .attributes()
                    .map(|a| (a.name().into(), a.value().into()))
                    .collect(),
                text: n
                    .children()
                    .filter(|n| n.is_text())
                    .filter_map(|n| n.text())
                    .collect(),
                children: n
                    .children()
                    .filter(|n| n.is_element())
                    .map(|n| walk(n, depth + 1, what))
                    .collect::<Result<_, _>>()?,
            })
        }
        walk(document.root_element(), 0, what)
    }

    /// An attribute, or `default` when it is absent.
    pub fn a<'a>(&'a self, key: &str, default: &'a str) -> &'a str {
        self.attrs.get(key).map(String::as_str).unwrap_or(default)
    }

    pub fn with(mut self, key: &str, value: impl ToString) -> Self {
        self.attrs.insert(key.into(), value.to_string());
        self
    }

    pub fn txt(mut self, value: impl ToString) -> Self {
        self.text = value.to_string();
        self
    }

    pub fn child(&self, tag: &str) -> Option<&N> {
        self.children.iter().find(|n| n.tag == tag)
    }

    pub fn all<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = &'a N> {
        self.children.iter().filter(move |n| n.tag == tag)
    }

    /// Adds a JMeter property: `<kind name="key">value</kind>`.
    pub fn prop(&mut self, kind: &str, key: &str, value: impl ToString) {
        self.children
            .push(N::new(kind).with("name", key).txt(value));
    }

    pub fn xml(&self, out: &mut String) {
        out.push('<');
        out.push_str(&self.tag);
        for (k, v) in &self.attrs {
            out.push(' ');
            out.push_str(k);
            out.push_str("=\"");
            escape(v, out);
            out.push('"');
        }
        out.push('>');
        escape(&self.text, out);
        for n in &self.children {
            n.xml(out);
        }
        out.push_str("</");
        out.push_str(&self.tag);
        out.push('>');
    }

    /// Replaces text everywhere below, in text and attributes.
    pub fn replace(&mut self, replacements: &BTreeMap<String, String>) {
        for (from, to) in replacements {
            self.text = self.text.replace(from, to);
            for v in self.attrs.values_mut() {
                *v = v.replace(from, to);
            }
        }
        for n in &mut self.children {
            n.replace(replacements);
        }
    }
}

/// XML text escaping. A character XML 1.0 cannot hold (a control character such as the record
/// separator SignalR ends each message with) is written as the JMeter function that gives it.
fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(c),
            _ if c >= ' ' && c != '\u{fffe}' && c != '\u{ffff}' => out.push(c),
            _ => out.push_str(&format!("${{__char({})}}", c as u32)),
        }
    }
}

//! XPath for extractors: XPath 1.0 (sxd-xpath), plus what JMeter plans use from XPath 2:
//! `*:name` (any namespace) and a handful of functions.
//!
//! A compiled sxd XPath cannot be shared between threads, so the query is checked once when
//! the plan is compiled and parsed again per response. Parsing the document costs far more.

use bt_plan::pattern::Pattern;
use std::sync::LazyLock;
use sxd_document::dom;
use sxd_xpath::function::{Error as FnError, Function};
use sxd_xpath::nodeset::Node;
use sxd_xpath::{Context, Factory, Value};

#[derive(Clone)]
pub struct XPathQuery {
    query: String,
    /// Prefixes given by the plan. Empty: the document's own prefixes are used and default
    /// namespaces are ignored, as JMeter does without "use namespaces".
    namespaces: Vec<(String, String)>,
    fragment: bool,
}

impl XPathQuery {
    pub fn new(
        query: &str,
        namespaces: impl IntoIterator<Item = (String, String)>,
        fragment: bool,
    ) -> Result<XPathQuery, String> {
        let query = any_namespace(query);
        match Factory::new().build(&query) {
            Ok(Some(_)) => Ok(XPathQuery {
                query,
                namespaces: namespaces.into_iter().collect(),
                fragment,
            }),
            Ok(None) => Err("the XPath is empty".into()),
            Err(error) => Err(format!("not a valid XPath: {error}")),
        }
    }

    /// Appends the text (or XML, with `fragment`) of every node selected, in document order.
    /// A body that is not well-formed XML selects nothing.
    pub fn select(&self, text: &str, out: &mut Vec<String>) {
        static DEFAULT_NS: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new(r#"\sxmlns\s*=\s*("[^"]*"|'[^']*')"#).unwrap());
        static PREFIXES: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r#"xmlns:([\w.-]+)\s*=\s*(?:"([^"]*)"|'([^']*)')"#).unwrap()
        });
        let plain = self.namespaces.is_empty();
        let source = if plain && text.contains("xmlns") {
            DEFAULT_NS.replace_all(text, "")
        } else {
            text.into()
        };
        let Ok(package) = sxd_document::parser::parse(&source) else {
            return;
        };
        let document = package.as_document();
        let mut context = Context::new();
        register_functions(&mut context);
        if plain {
            for found in PREFIXES.captures_iter(&source) {
                let uri = found
                    .get(2)
                    .or(found.get(3))
                    .map(|m| m.as_str())
                    .unwrap_or("");
                context.set_namespace(&found[1], uri);
            }
        } else {
            for (prefix, uri) in &self.namespaces {
                context.set_namespace(prefix, uri);
            }
        }
        let Ok(Some(xpath)) = Factory::new().build(&self.query) else {
            return;
        };
        match xpath.evaluate(&context, document.root()) {
            Ok(Value::Nodeset(nodes)) => {
                for node in nodes.document_order() {
                    out.push(if self.fragment {
                        fragment(node)
                    } else {
                        node.string_value()
                    });
                }
            }
            Ok(other) => out.push(other.string()),
            Err(_) => {}
        }
    }
}

/// `*:name` (XPath 2: any namespace) as `*[local-name()='name']`, outside string literals.
fn any_namespace(query: &str) -> String {
    let mut out = String::with_capacity(query.len());
    let chars: Vec<char> = query.chars().collect();
    let mut i = 0;
    let mut quote: Option<char> = None;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            out.push(c);
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if c == '\'' || c == '"' {
            quote = Some(c);
        }
        if c == '*'
            && chars.get(i + 1) == Some(&':')
            && chars
                .get(i + 2)
                .is_some_and(|n| n.is_alphabetic() || *n == '_')
        {
            let mut j = i + 2;
            while j < chars.len()
                && (chars[j].is_alphanumeric() || matches!(chars[j], '_' | '-' | '.'))
            {
                j += 1;
            }
            let name: String = chars[i + 2..j].iter().collect();
            out.push_str(&format!("*[local-name()='{name}']"));
            i = j;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

fn escape(text: &str, attribute: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

fn qualified(prefix: Option<&str>, local: &str) -> String {
    match prefix {
        Some(prefix) if !prefix.is_empty() => format!("{prefix}:{local}"),
        _ => local.to_owned(),
    }
}

fn element_xml(element: dom::Element<'_>, out: &mut String) {
    let name = qualified(element.preferred_prefix(), element.name().local_part());
    out.push('<');
    out.push_str(&name);
    // The parser does not keep attribute order; sort them so the text is stable.
    let mut attributes = element.attributes();
    attributes.sort_by_key(|a| {
        (
            a.name().namespace_uri().unwrap_or(""),
            a.name().local_part(),
        )
    });
    for attribute in attributes {
        out.push(' ');
        out.push_str(&qualified(
            attribute.preferred_prefix(),
            attribute.name().local_part(),
        ));
        out.push_str("=\"");
        out.push_str(&escape(attribute.value(), true));
        out.push('"');
    }
    let children = element.children();
    if children.is_empty() {
        out.push_str("/>");
        return;
    }
    out.push('>');
    for child in children {
        match child {
            dom::ChildOfElement::Element(e) => element_xml(e, out),
            dom::ChildOfElement::Text(t) => out.push_str(&escape(t.text(), false)),
            dom::ChildOfElement::Comment(c) => {
                out.push_str("<!--");
                out.push_str(c.text());
                out.push_str("-->");
            }
            dom::ChildOfElement::ProcessingInstruction(_) => {}
        }
    }
    out.push_str("</");
    out.push_str(&name);
    out.push('>');
}

/// A node as XML: elements with their content; other nodes as their text.
fn fragment(node: Node<'_>) -> String {
    match node {
        Node::Element(element) => {
            let mut out = String::new();
            element_xml(element, &mut out);
            out
        }
        Node::Root(root) => {
            let mut out = String::new();
            for child in root.children() {
                if let dom::ChildOfRoot::Element(element) = child {
                    element_xml(element, &mut out);
                }
            }
            out
        }
        other => other.string_value(),
    }
}

/// An XPath 2 function on XPath 1 values.
struct Xp2(for<'d> fn(Vec<Value<'d>>) -> Result<Value<'d>, FnError>);

impl Function for Xp2 {
    fn evaluate<'c, 'd>(
        &self,
        _context: &sxd_xpath::context::Evaluation<'c, 'd>,
        args: Vec<Value<'d>>,
    ) -> Result<Value<'d>, FnError> {
        (self.0)(args)
    }
}

fn count(args: &[Value<'_>], min: usize, max: usize) -> Result<(), FnError> {
    if args.len() < min {
        return Err(FnError::NotEnoughArguments {
            expected: min,
            actual: args.len(),
        });
    }
    if args.len() > max {
        return Err(FnError::TooManyArguments {
            expected: max,
            actual: args.len(),
        });
    }
    Ok(())
}

fn pattern(text: &str) -> Result<Pattern, FnError> {
    Pattern::new(text)
        .map_err(|e| FnError::Other(format!("`{text}` is not a regular expression: {e}")))
}

fn register_functions(context: &mut Context<'_>) {
    context.set_function(
        "lower-case",
        Xp2(|args| {
            count(&args, 1, 1)?;
            Ok(Value::String(args[0].string().to_lowercase()))
        }),
    );
    context.set_function(
        "upper-case",
        Xp2(|args| {
            count(&args, 1, 1)?;
            Ok(Value::String(args[0].string().to_uppercase()))
        }),
    );
    context.set_function(
        "ends-with",
        Xp2(|args| {
            count(&args, 2, 2)?;
            Ok(Value::Boolean(
                args[0].string().ends_with(&args[1].string()),
            ))
        }),
    );
    context.set_function(
        "matches",
        Xp2(|args| {
            count(&args, 2, 2)?;
            Ok(Value::Boolean(
                pattern(&args[1].string())?.is_match(&args[0].string()),
            ))
        }),
    );
    context.set_function(
        "replace",
        Xp2(|args| {
            count(&args, 3, 3)?;
            Ok(Value::String(
                pattern(&args[1].string())?.replace_all(&args[0].string(), &args[2].string()),
            ))
        }),
    );
    context.set_function(
        "string-join",
        Xp2(|args| {
            count(&args, 1, 2)?;
            let separator = args.get(1).map(|v| v.string()).unwrap_or_default();
            let parts: Vec<String> = match &args[0] {
                Value::Nodeset(nodes) => nodes
                    .document_order()
                    .into_iter()
                    .map(|n| n.string_value())
                    .collect(),
                other => vec![other.string()],
            };
            Ok(Value::String(parts.join(&separator)))
        }),
    );
    context.set_function(
        "exists",
        Xp2(|args| {
            count(&args, 1, 1)?;
            Ok(Value::Boolean(match &args[0] {
                Value::Nodeset(nodes) => nodes.size() > 0,
                _ => true,
            }))
        }),
    );
    context.set_function(
        "empty",
        Xp2(|args| {
            count(&args, 1, 1)?;
            Ok(Value::Boolean(match &args[0] {
                Value::Nodeset(nodes) => nodes.size() == 0,
                _ => false,
            }))
        }),
    );
    context.set_function(
        "abs",
        Xp2(|args| {
            count(&args, 1, 1)?;
            Ok(Value::Number(args[0].number().abs()))
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn select(query: &str, namespaces: &[(&str, &str)], fragment: bool, xml: &str) -> Vec<String> {
        let query = XPathQuery::new(
            query,
            namespaces
                .iter()
                .map(|(p, u)| (p.to_string(), u.to_string())),
            fragment,
        )
        .unwrap();
        let mut out = Vec::new();
        query.select(xml, &mut out);
        out
    }

    const MPD: &str = r#"<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" xmlns:cenc="urn:mpeg:cenc:2013">
  <Period id="p0">
    <AdaptationSet contentType="audio" id="1"><SegmentTemplate><SegmentTimeline><S t="0" d="96256"/><S d="95232"/></SegmentTimeline></SegmentTemplate></AdaptationSet>
    <AdaptationSet contentType="video" id="2"><cenc:pssh>AAAA</cenc:pssh><SegmentTemplate><SegmentTimeline><S t="0" d="90000" r="3"/></SegmentTimeline></SegmentTemplate></AdaptationSet>
  </Period>
</MPD>"#;

    #[test]
    fn any_namespace_wildcard() {
        let found = select(
            "//*:MPD/*:Period[1]/*:AdaptationSet[@contentType='audio']/*:SegmentTemplate[1]/*:SegmentTimeline/*:S/@d",
            &[],
            false,
            MPD,
        );
        assert_eq!(found, ["96256", "95232"]);
        // A literal that looks like a wildcard stays as written.
        assert_eq!(
            any_namespace("//a[@x='*:b']/*:c"),
            "//a[@x='*:b']/*[local-name()='c']"
        );
    }

    #[test]
    fn default_namespace_is_ignored_without_namespaces() {
        assert_eq!(
            select("//AdaptationSet[@contentType='video']/@id", &[], false, MPD),
            ["2"]
        );
        assert_eq!(select("//cenc:pssh", &[], false, MPD), ["AAAA"]);
    }

    #[test]
    fn declared_namespaces() {
        let ns = [("d", "urn:mpeg:dash:schema:mpd:2011")];
        assert_eq!(select("//d:AdaptationSet/@id", &ns, false, MPD), ["1", "2"]);
        // Namespace-aware: an unprefixed name does not match an element in a namespace.
        assert!(select("//AdaptationSet/@id", &ns, false, MPD).is_empty());
    }

    #[test]
    fn xpath2_functions() {
        let xml = "<r><a>Hello</a><a>World</a><n>-4</n></r>";
        assert_eq!(select("lower-case(//a[1])", &[], false, xml), ["hello"]);
        assert_eq!(select("upper-case(//a[2])", &[], false, xml), ["WORLD"]);
        assert_eq!(
            select("string-join(//a, ',')", &[], false, xml),
            ["Hello,World"]
        );
        assert_eq!(
            select("//a[ends-with(., 'ld')]", &[], false, xml),
            ["World"]
        );
        assert_eq!(
            select("//a[matches(., '^H.l+o$')]", &[], false, xml),
            ["Hello"]
        );
        assert_eq!(
            select("replace(//a[1], 'l+', 'L')", &[], false, xml),
            ["HeLo"]
        );
        assert_eq!(select("exists(//b)", &[], false, xml), ["false"]);
        assert_eq!(select("empty(//b)", &[], false, xml), ["true"]);
        assert_eq!(select("abs(//n)", &[], false, xml), ["4"]);
    }

    #[test]
    fn fragments_and_bad_input() {
        let found = select(
            "//*:AdaptationSet[@id='1']/*:SegmentTemplate",
            &[],
            true,
            MPD,
        );
        assert_eq!(
            found,
            [
                r#"<SegmentTemplate><SegmentTimeline><S d="96256" t="0"/><S d="95232"/></SegmentTimeline></SegmentTemplate>"#
            ]
        );
        assert!(select("//a", &[], false, "<not xml").is_empty());
        assert!(XPathQuery::new("//a[", std::iter::empty(), false).is_err());
    }
}

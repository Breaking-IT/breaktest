//! Reads a JMX file, or a BreakTest archive (a ZIP with `testplan.jmx` inside), into a tree
//! of elements with their properties.

use std::io::Read;

/// A property value: text, a nested element, or a list of named properties.
#[derive(Debug, Clone)]
pub enum Prop {
    Text(String),
    Element(Element),
    List(Vec<(String, Prop)>),
}

/// A test element: `HTTPSamplerProxy`, `ThreadGroup`, a nested `Arguments`, and so on.
#[derive(Debug, Clone, Default)]
pub struct Element {
    /// The JMeter class without its package, for example `HTTPSamplerProxy`.
    pub class: String,
    /// The name the author gave it.
    pub name: String,
    pub enabled: bool,
    pub props: Vec<(String, Prop)>,
    pub children: Vec<Element>,
}

static NOTHING: Vec<(String, Prop)> = Vec::new();

impl Element {
    pub fn prop(&self, name: &str) -> Option<&Prop> {
        self.props.iter().find(|(known, _)| known == name).map(|(_, prop)| prop)
    }

    /// A text property; empty when it is absent.
    pub fn text(&self, name: &str) -> &str {
        match self.prop(name) {
            Some(Prop::Text(text)) => text,
            _ => "",
        }
    }

    /// A text property that is present and not blank.
    pub fn given(&self, name: &str) -> Option<&str> {
        Some(self.text(name)).filter(|text| !text.trim().is_empty())
    }

    pub fn flag(&self, name: &str, default: bool) -> bool {
        match self.text(name).trim() {
            "true" => true,
            "false" => false,
            _ => default,
        }
    }

    pub fn element(&self, name: &str) -> Option<&Element> {
        match self.prop(name) {
            Some(Prop::Element(element)) => Some(element),
            _ => None,
        }
    }

    pub fn list(&self, name: &str) -> &[(String, Prop)] {
        match self.prop(name) {
            Some(Prop::List(items)) => items,
            _ => &NOTHING,
        }
    }

    /// The nested elements of a list property, such as the arguments of a request.
    pub fn elements(&self, name: &str) -> impl Iterator<Item = &Element> {
        self.list(name).iter().filter_map(|(_, prop)| if let Prop::Element(e) = prop { Some(e) } else { None })
    }
}

/// What a source file holds: the plan, and the files packed with it when it is an archive.
#[derive(Debug)]
pub struct Source {
    pub root: Element,
    /// Files inside a BreakTest archive (`files/...`), by path.
    pub archive: Vec<(String, Vec<u8>)>,
}

pub fn read(path: &std::path::Path) -> Result<Source, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    read_bytes(&bytes)
}

pub fn read_bytes(bytes: &[u8]) -> Result<Source, String> {
    if !bytes.starts_with(b"PK") {
        return Ok(Source { root: parse(bytes)?, archive: Vec::new() });
    }
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| format!("not a readable archive: {e}"))?;
    let (mut plan, mut archive) = (None, Vec::new());
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(|e| format!("archive entry {index}: {e}"))?;
        let name = entry.name().to_owned();
        // Recorded exchanges are large and not needed to convert the plan.
        if name == "testplan.jmx" || name.starts_with("files/") && !name.ends_with('/') {
            let mut content = Vec::new();
            entry.read_to_end(&mut content).map_err(|e| format!("{name}: {e}"))?;
            if name == "testplan.jmx" { plan = Some(content) } else { archive.push((name, content)) }
        }
    }
    let plan = plan.ok_or_else(|| if zip.file_names().any(|n| n == "manifest.json") { "this is a BreakTest plan archive (.btz) made by `bt pack`; run it with `bt run`".to_owned() } else { "the archive has no testplan.jmx".to_owned() })?;
    Ok(Source { root: parse(&plan)?, archive })
}

fn parse(bytes: &[u8]) -> Result<Element, String> {
    let text = String::from_utf8_lossy(bytes);
    // XML 1.1 and a few control characters JMeter writes are not accepted by the parser.
    let text = text.replacen("<?xml version=\"1.1\"", "<?xml version=\"1.0\"", 1);
    let reference = regex::Regex::new(r"&#(x[0-9a-fA-F]+|[0-9]+);").expect("pattern");
    let text = reference.replace_all(&text, |found: &regex::Captures| {
        let code = match found[1].strip_prefix('x') {
            Some(hex) => u32::from_str_radix(hex, 16).ok(),
            None => found[1].parse().ok(),
        };
        let allowed = code.and_then(char::from_u32).is_some_and(|c| matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && !matches!(c, '\u{fffe}' | '\u{ffff}')));
        if allowed { found[0].to_owned() } else { "\u{fffd}".to_owned() }
    });
    let options = roxmltree::ParsingOptions { allow_dtd: true, nodes_limit: u32::MAX, ..Default::default() };
    let document = roxmltree::Document::parse_with_options(&text, options).map_err(|e| format!("not valid XML: {e}"))?;
    let root = document.root_element();
    if root.tag_name().name() != "jmeterTestPlan" {
        return Err(format!("not a JMeter test plan: the root element is <{}>", root.tag_name().name()));
    }
    let tree = root.children().find(|n| n.has_tag_name("hashTree")).ok_or("the test plan is empty")?;
    let mut top = children(tree);
    match top.len() {
        0 => Err("the test plan is empty".into()),
        1 => Ok(top.remove(0)),
        _ => Ok(Element { class: "TestPlan".into(), name: "Test Plan".into(), enabled: true, props: Vec::new(), children: top }),
    }
}

/// The elements in a `hashTree`: each element is followed by the `hashTree` of its children.
fn children(tree: roxmltree::Node) -> Vec<Element> {
    let mut out: Vec<Element> = Vec::new();
    for node in tree.children().filter(|n| n.is_element()) {
        if node.has_tag_name("hashTree") {
            if let Some(last) = out.last_mut() {
                last.children = children(node);
            }
        } else {
            out.push(element(node));
        }
    }
    out
}

fn short(class: &str) -> String {
    class.rsplit('.').next().unwrap_or(class).to_owned()
}

fn element(node: roxmltree::Node) -> Element {
    let class = node.attribute("testclass").or(node.attribute("elementType")).unwrap_or(node.tag_name().name());
    Element {
        class: short(class),
        name: node.attribute("testname").or(node.attribute("name")).unwrap_or("").to_owned(),
        enabled: node.attribute("enabled") != Some("false"),
        props: props(node),
        children: Vec::new(),
    }
}

fn props(node: roxmltree::Node) -> Vec<(String, Prop)> {
    node.children()
        .filter(|n| n.is_element())
        .map(|child| {
            // `<doubleProp><name>throughput</name><value>60.0</value>…</doubleProp>`: the name
            // and value are elements, not an attribute and text.
            if child.attribute("name").is_none() && child.tag_name().name().ends_with("Prop") {
                let part = |tag: &str| child.children().find(|n| n.has_tag_name(tag)).map(|n| n.text().unwrap_or("").to_owned());
                if let (Some(name), Some(value)) = (part("name"), part("value")) {
                    return (name, Prop::Text(value));
                }
            }
            let name = child.attribute("name").unwrap_or(child.tag_name().name()).to_owned();
            let prop = match child.tag_name().name() {
                "elementProp" => Prop::Element(element(child)),
                "collectionProp" | "mapProp" => Prop::List(props(child)),
                _ if child.children().any(|n| n.is_element()) => Prop::List(props(child)),
                _ => Prop::Text(child.text().unwrap_or("").to_owned()),
            };
            (name, prop)
        })
        .collect()
}

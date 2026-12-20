//! Reads a JMX file, or a BreakTest archive (a ZIP with `testplan.jmx` inside), into a tree
//! of elements with their properties.

use crate::Error;
use std::collections::BTreeSet;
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
        self.props
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, prop)| prop)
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
        self.list(name).iter().filter_map(|(_, prop)| {
            if let Prop::Element(e) = prop {
                Some(e)
            } else {
                None
            }
        })
    }
}

/// What a source file holds: the plan, and the files packed with it when it is an archive.
#[derive(Debug)]
pub struct Source {
    pub root: Element,
    /// Files inside a BreakTest archive (`files/...`), by path.
    pub archive: Vec<(String, Vec<u8>)>,
    /// Responses a BreakTest archive recorded, by exchange id (`BreakTest.recording.exchangeId`
    /// of a sampler); they let the import correlate dynamic values.
    pub recorded: std::collections::HashMap<String, Recorded>,
    pub history: Vec<crate::recorded::Recording>,
    pub recording_warnings: Vec<String>,
    /// The plan is correlated already (a NeoLoad project): its recordings are kept for the
    /// requests that have one, without proposing correlations from them or keeping the others.
    pub from_neoload: bool,
}

/// A recorded response.
#[derive(Debug, Clone, Default)]
pub struct Recorded {
    pub history_index: usize,
    pub headers: Vec<(String, String)>,
    /// The body as text, when it is text.
    pub body: Option<String>,
}

#[derive(Default)]
struct ArchiveRecordings {
    active: std::collections::HashMap<String, Recorded>,
    history: Vec<crate::recorded::Recording>,
    warnings: Vec<String>,
}

fn capture_json<R: std::io::Read + std::io::Seek>(
    zip: &mut zip::ZipArchive<R>,
    path: &str,
    warnings: &mut Vec<String>,
) -> Option<serde_json::Value> {
    let result = zip
        .by_name(path)
        .map_err(|e| e.to_string())
        .and_then(|file| serde_json::from_reader(file).map_err(|e| e.to_string()));
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            warnings.push(format!("{path}: {error}"));
            None
        }
    }
}

#[derive(Default)]
struct RecordingRefs<'a> {
    manifests: BTreeSet<&'a str>,
    legacy_ids: BTreeSet<&'a str>,
}

impl<'a> RecordingRefs<'a> {
    fn collect(&mut self, element: &'a Element, inherited_manifest: bool) {
        let manifest = element.given("BreakTest.recording.manifest");
        if let Some(path) = manifest {
            self.manifests.insert(path.trim());
        }
        let scoped = inherited_manifest || manifest.is_some();
        if !scoped && let Some(id) = element.given("BreakTest.recording.exchangeId") {
            self.legacy_ids.insert(id);
        }
        for child in &element.children {
            self.collect(child, scoped);
        }
    }
}

fn recordings<R: std::io::Read + std::io::Seek>(
    zip: &mut zip::ZipArchive<R>,
    plan: &Element,
    archive_manifests: &[String],
    progress: crate::ImportProgress<'_>,
) -> ArchiveRecordings {
    let mut refs = RecordingRefs::default();
    refs.collect(plan, false);
    let mut manifests = refs.manifests.clone();
    if !refs.legacy_ids.is_empty() {
        manifests.extend(archive_manifests.iter().map(String::as_str));
    }
    let mut captures = ArchiveRecordings::default();
    let total = manifests.len();
    for (i, manifest) in manifests.into_iter().enumerate() {
        progress.count("Reading recording manifests", i, total);
        let linked = refs.manifests.contains(manifest);
        if !(manifest.starts_with("recordings/manifests/") && manifest.ends_with(".json")) {
            captures
                .warnings
                .push(format!("Invalid recording manifest path: {manifest}"));
            continue;
        }
        let Some(root) = capture_json(zip, manifest, &mut captures.warnings) else {
            continue;
        };
        let Some(versions) = root["captures"].as_array() else {
            continue;
        };
        let capture = match root["activeCaptureId"].as_str().filter(|id| !id.is_empty()) {
            Some(active) => versions.iter().find(|v| v["id"].as_str() == Some(active)),
            None => versions.last(),
        };
        let Some(capture) = capture else {
            if linked {
                captures
                    .warnings
                    .push(format!("{manifest}: no current capture found"));
            }
            continue;
        };
        let Some(path) = capture["exchanges"].as_str() else {
            continue;
        };
        let Some(entries) = capture_json(zip, path, &mut captures.warnings) else {
            continue;
        };
        for exchange in entries["exchanges"].as_array().into_iter().flatten() {
            let Some(id) = exchange["id"].as_str() else {
                continue;
            };
            if !linked && !refs.legacy_ids.contains(id) {
                continue;
            }
            let title = capture["sourceName"].as_str().unwrap_or("JMX capture");
            let capture_id = capture["id"].as_str().unwrap_or(path);
            let source = format!("{title} / {capture_id} / {id}");
            let mut entry = crate::recorded::recording(id, exchange, &source);
            let request = &exchange["request"]["postData"];
            let response = &exchange["response"]["content"];
            for (metadata, body) in [
                (request, &mut entry.request.body),
                (response, &mut entry.response.body),
            ] {
                if let Some(reference) = metadata["_breaktestBodyRef"].as_str() {
                    let mime = metadata["mimeType"].as_str().unwrap_or("");
                    let mut size = metadata["size"].as_u64().unwrap_or(0);
                    let bytes =
                        zip.by_name(reference)
                            .map_err(|e| e.to_string())
                            .and_then(|file| {
                                size = size.max(file.size());
                                if file.size() > crate::recorded::BODY_LIMIT as u64 {
                                    return Err("exceeds the recording store body limit".into());
                                }
                                let mut bytes = Vec::new();
                                file.take(crate::recorded::BODY_LIMIT as u64 + 1)
                                    .read_to_end(&mut bytes)
                                    .map_err(|e| e.to_string())?;
                                if bytes.is_empty() && size > 0 {
                                    return Err(
                                        "source archive contains no bytes for this body".into()
                                    );
                                }
                                Ok(bytes)
                            });
                    // Archive references contain decoded bytes even for base64 HAR content.
                    *body = Some(match bytes {
                        Ok(bytes) => crate::recorded::Body::new(mime, bytes),
                        Err(reason) => crate::recorded::Body {
                            size,
                            mime_type: mime.into(),
                            omitted: Some(reason),
                            ..Default::default()
                        },
                    });
                }
            }

            let headers = exchange["response"]["headers"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|h| {
                    Some((
                        h["name"].as_str()?.to_owned(),
                        h["value"].as_str()?.to_owned(),
                    ))
                })
                .collect();
            let body = entry
                .response
                .body
                .as_ref()
                .and_then(|b| b.as_text())
                .map(str::to_owned);
            captures.active.insert(
                id.to_owned(),
                Recorded {
                    history_index: captures.history.len(),
                    headers,
                    body,
                },
            );
            captures.history.push(entry);
        }
    }
    progress.count("Reading recording manifests", total, total);
    captures
}

pub fn read(path: &std::path::Path) -> Result<Source, Error> {
    read_with_progress(path, crate::ImportProgress::SILENT)
}

pub(crate) fn read_with_progress(
    path: &std::path::Path,
    progress: crate::ImportProgress<'_>,
) -> Result<Source, Error> {
    let bytes = std::fs::read(path).map_err(crate::error::io("cannot read", path))?;
    read_bytes_with_progress(&bytes, progress)
}

pub fn read_bytes(bytes: &[u8]) -> Result<Source, Error> {
    read_bytes_with_progress(bytes, crate::ImportProgress::SILENT)
}

fn read_bytes_with_progress(
    bytes: &[u8],
    progress: crate::ImportProgress<'_>,
) -> Result<Source, Error> {
    if !bytes.starts_with(b"PK") {
        progress.stage("Parsing JMeter test plan");
        return Ok(Source {
            root: parse(bytes)?,
            archive: Vec::new(),
            recorded: Default::default(),
            history: Vec::new(),
            recording_warnings: Vec::new(),
            from_neoload: false,
        });
    }
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| format!("not a readable archive: {e}"))?;
    let (mut plan, mut archive) = (None, Vec::new());
    let mut paths = Vec::new();
    let mut manifests = Vec::new();
    for name in zip.file_names() {
        let name = name.map_err(|e| format!("invalid archive entry name: {e}"))?;
        if name == "testplan.jmx" || name.starts_with("files/") && !name.ends_with('/') {
            paths.push(name.into_owned());
        } else if name.starts_with("recordings/manifests/") && name.ends_with(".json") {
            manifests.push(name.into_owned());
        }
    }
    let total = paths.len();
    progress.count("Reading JMeter archive files", 0, total);
    for (i, name) in paths.into_iter().enumerate() {
        let mut entry = zip.by_name(&name).map_err(|e| format!("{name}: {e}"))?;
        let mut content = Vec::new();
        entry
            .read_to_end(&mut content)
            .map_err(|e| format!("{name}: {e}"))?;
        if name == "testplan.jmx" {
            plan = Some(content)
        } else {
            archive.push((name, content))
        }
        progress.count("Reading JMeter archive files", i + 1, total);
    }
    let plan = plan.ok_or_else(|| {
        if zip.index_for_name("manifest.json").is_some() {
            Error::PlanArchive
        } else {
            "the archive has no testplan.jmx".into()
        }
    })?;
    progress.stage("Parsing JMeter test plan");
    let root = parse(&plan)?;
    let captures = recordings(&mut zip, &root, &manifests, progress);
    Ok(Source {
        root,
        archive,
        recorded: captures.active,
        history: captures.history,
        recording_warnings: captures.warnings,
        from_neoload: false,
    })
}

fn parse(bytes: &[u8]) -> Result<Element, Error> {
    let text = String::from_utf8_lossy(bytes);
    // XML 1.1 and a few control characters JMeter writes are not accepted by the parser.
    let text = text.replacen("<?xml version=\"1.1\"", "<?xml version=\"1.0\"", 1);
    let reference = regex::Regex::new(r"&#(x[0-9a-fA-F]+|[0-9]+);").expect("pattern");
    let text = reference.replace_all(&text, |found: &regex::Captures| {
        let code = match found[1].strip_prefix('x') {
            Some(hex) => u32::from_str_radix(hex, 16).ok(),
            None => found[1].parse().ok(),
        };
        let allowed = code.and_then(char::from_u32).is_some_and(|c| {
            matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && !matches!(c, '\u{fffe}' | '\u{ffff}'))
        });
        if allowed {
            found[0].to_owned()
        } else {
            "\u{fffd}".to_owned()
        }
    });
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        nodes_limit: u32::MAX,
        ..Default::default()
    };
    let document = roxmltree::Document::parse_with_options(&text, options).map_err(|source| {
        let at = source.pos();
        Error::Xml {
            line: at.row,
            column: at.col,
            source,
        }
    })?;
    let root = document.root_element();
    if root.tag_name().name() != "jmeterTestPlan" {
        return Err(Error::NotAJmeterPlan {
            root: root.tag_name().name().to_owned(),
        });
    }
    let tree = root
        .children()
        .find(|n| n.has_tag_name("hashTree"))
        .ok_or("the test plan is empty")?;
    let mut top = children(tree);
    match top.len() {
        0 => Err("the test plan is empty".into()),
        1 => Ok(top.remove(0)),
        _ => Ok(Element {
            class: "TestPlan".into(),
            name: "Test Plan".into(),
            enabled: true,
            props: Vec::new(),
            children: top,
        }),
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
    let class = node
        .attribute("testclass")
        .or(node.attribute("elementType"))
        .unwrap_or(node.tag_name().name());
    Element {
        class: short(class),
        name: node
            .attribute("testname")
            .or(node.attribute("name"))
            .unwrap_or("")
            .to_owned(),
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
                let part = |tag: &str| {
                    child
                        .children()
                        .find(|n| n.has_tag_name(tag))
                        .map(|n| n.text().unwrap_or("").to_owned())
                };
                if let (Some(name), Some(value)) = (part("name"), part("value")) {
                    return (name, Prop::Text(value));
                }
            }
            let name = child
                .attribute("name")
                .unwrap_or(child.tag_name().name())
                .to_owned();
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

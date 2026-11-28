//! Turns an OpenAPI 3.x or Swagger 2.0 JSON document into sample requests, one function per
//! operation, without contacting the API.
//!
//! Each operation becomes a request with sample values: the document's examples, defaults and
//! enums where it has them, and otherwise placeholders that are the same for the same field
//! everywhere (see [`sample`]). The functions are grouped by the operation's first tag, as the
//! API's own documentation groups them; [`project`] writes each group as a module.

use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashSet};

pub mod project;
mod sample;

const METHODS: [&str; 8] = [
    "get", "put", "post", "delete", "options", "head", "patch", "trace",
];
/// OpenAPI 3 says header parameters with these names SHALL be ignored.
const IGNORED_HEADERS: [&str; 3] = ["accept", "content-type", "authorization"];
const FORM: &str = "application/x-www-form-urlencoded";
const MULTIPART: &str = "multipart/form-data";
const DEPTH: usize = 40;
/// The values one request's samples may hold together, and the items of a sampled list.
const BUDGET: usize = 20_000;
const ITEMS: u64 = 20;
/// What all the values of one request may hold together.
const POOL: usize = 4 * BUDGET;
/// The schemas one request's samples may walk through.
const STEPS: usize = 200_000;

/// One operation as a request function.
#[derive(Debug, Clone)]
pub struct Operation {
    /// The function's name, unique in the document.
    pub function: String,
    /// `GET /pets/{petId}`: the operation as the document names it, and the request's name
    /// in the results.
    pub label: String,
    /// The operation's summary, or its description.
    pub summary: String,
    /// What the import could not write for this request and is left to do.
    pub todo: Vec<String>,
    /// The request step's options, as plan data.
    pub request: Value,
}

/// The operations of one tag.
#[derive(Debug, Clone)]
pub struct Group {
    pub name: String,
    pub operations: Vec<Operation>,
}

#[derive(Debug, Clone)]
pub struct Converted {
    /// The API's title, or the file's name.
    pub title: String,
    /// Where the API is served, `https://api.example.com`, when the document says.
    pub server: Option<String>,
    /// Whether `server` is where the document was fetched from, the document naming none.
    pub fetched: bool,
    pub groups: Vec<Group>,
    /// What holds for the document as a whole and the functions do not show: credentials the
    /// API asks for, and parts of the document that were not read.
    pub notes: Vec<String>,
}

impl Converted {
    pub fn operations(&self) -> impl Iterator<Item = &Operation> {
        self.groups.iter().flat_map(|group| &group.operations)
    }
}

/// Reads `text`, the document `name`, into its operations.
pub fn convert(text: &str, name: &str) -> Result<Converted, String> {
    convert_at(text, name, None)
}

/// Reads a document as [`convert`] does, resolving relative server URLs against its
/// final retrieval URL.
pub fn convert_at(text: &str, name: &str, location: Option<&str>) -> Result<Converted, String> {
    let document: Value = serde_json::from_str(text).map_err(|e| {
        format!("{name} is not JSON ({e}); an OpenAPI document in YAML has to be converted to JSON first")
    })?;
    let swagger = document["swagger"].as_str() == Some("2.0");
    let openapi = document["openapi"]
        .as_str()
        .is_some_and(|version| version.starts_with("3."));
    let Some(paths) = document["paths"].as_object().filter(|_| swagger || openapi) else {
        return Err(format!(
            "{name} is not an OpenAPI 3.x or Swagger 2.0 JSON document with paths"
        ));
    };
    let mut converter = Converter {
        document: &document,
        location: location.and_then(|address| url::Url::parse(address).ok()),
        swagger,
        samples: sample::Samples::default(),
        names: ["exports", "require", "module"].map(String::from).into(),
        modern: document["openapi"]
            .as_str()
            .is_some_and(|version| version.starts_with("3.") && !version.starts_with("3.0")),
        budget: BUDGET,
        pool: POOL,
        granted: BUDGET,
        steps: STEPS,
        checks: std::cell::Cell::new(STEPS),
        unsure: std::cell::Cell::new(false),
        cut: false,
        pending: Vec::new(),
    };
    let mut groups: Vec<Group> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    for (path, written) in paths.iter().filter(|(path, _)| path.starts_with('/')) {
        // OpenAPI 3.1 reads what a path says beside its `$ref`, at every step to its
        // target; this import reads the target.
        let mut item = written;
        let mut beside = false;
        for _ in 0..DEPTH {
            let Some(reference) = item["$ref"].as_str() else {
                break;
            };
            beside |= item.as_object().is_some_and(|fields| fields.len() > 1);
            item = converter.reference(reference)?;
        }
        if item.get("$ref").is_some() {
            return Err(format!(
                "{path}: its references go round or are more than {DEPTH} long"
            ));
        }
        if beside {
            notes.push(format!(
                "Not read: what the path {path} says beside its `$ref`. Check its operations, parameters and server"
            ));
        }
        // OpenAPI 3.2's further operations have no request function.
        for more in ["query", "additionalOperations"] {
            if item.get(more).is_some() {
                notes.push(format!("Not imported: `{more}` of the path {path}"));
            }
        }
        for (method, operation) in item.as_object().into_iter().flatten() {
            if !METHODS.contains(&method.as_str()) {
                continue;
            }
            for credential in converter.credentials(operation) {
                if !notes.contains(&credential) {
                    notes.push(credential);
                }
            }
            let group = operation["tags"][0]
                .as_str()
                .filter(|tag| !tag.trim().is_empty())
                .or_else(|| path.split('/').nth(1).filter(|part| !part.is_empty()))
                .unwrap_or("Endpoints");
            let converted = converter
                .operation(path, method, item, operation)
                .map_err(|why| format!("{} {path}: {why}", method.to_uppercase()))?;
            match groups.iter_mut().find(|g| g.name == group) {
                Some(found) => found.operations.push(converted),
                None => groups.push(Group {
                    name: group.to_owned(),
                    operations: vec![converted],
                }),
            }
        }
    }
    if groups.is_empty() {
        return Err(format!("{name} contains no HTTP operations"));
    }
    if !notes
        .iter()
        .any(|note| note.starts_with("Authentication not included"))
    {
        notes.extend(converter.defined());
    }
    Ok(Converted {
        title: document["info"]["title"]
            .as_str()
            .filter(|title| !title.trim().is_empty())
            .unwrap_or(name)
            .to_owned(),
        server: converter.server(),
        fetched: converter.named().is_none() && converter.location.is_some(),
        groups,
        notes,
    })
}

struct Converter<'a> {
    document: &'a Value,
    /// The final retrieval URL for resolving relative server references.
    location: Option<url::Url>,
    swagger: bool,
    samples: sample::Samples,
    /// The function names given out.
    names: BTreeSet<String>,
    /// OpenAPI 3.1 and later, where a schema's `$ref` does not replace what stands beside it.
    modern: bool,
    /// How many more values the samples of the current operation may hold, and whether one
    /// ended there.
    budget: usize,
    /// What is left for the operation's values together, and what the current one got of it.
    pool: usize,
    granted: usize,
    steps: usize,
    /// The schemas the search for file fields may still look at.
    checks: std::cell::Cell<usize>,
    /// Whether that search was ended before it knew.
    unsure: std::cell::Cell<bool>,
    cut: bool,
    /// What sampling found left to do for the current operation.
    pending: Vec<String>,
}

/// A scalar as text; anything else as JSON.
fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "null".into(),
        other => other.to_string(),
    }
}

/// An object as its keys and values, a list as its items, joined by `delimiter`.
fn flatten(value: &Value, delimiter: &str) -> String {
    match value {
        Value::Object(fields) => fields
            .iter()
            .flat_map(|(name, value)| [name.clone(), text(value)])
            .collect::<Vec<_>>()
            .join(delimiter),
        Value::Array(items) => items.iter().map(text).collect::<Vec<_>>().join(delimiter),
        other => text(other),
    }
}

fn encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The scheme and host of an absolute URL, in one spelling (as a URL parser writes them:
/// lower case, without the scheme's own port, an IPv6 address in its short form) and without
/// credentials. A `://` further on (in a query) does not make a relative URL absolute.
fn origin(url: &str) -> Option<String> {
    let absolute = match url.strip_prefix("//") {
        // A network-path reference names a host too: `//files.example/v2`.
        Some(rest) => format!("https://{rest}"),
        None => {
            let (scheme, _) = url.split_once("://")?;
            let named = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c));
            if !named {
                return None;
            }
            url.to_owned()
        }
    };
    if let Ok(parsed) = url::Url::parse(&absolute)
        && let Some(host) = parsed.host_str()
    {
        let port = parsed
            .port()
            .map(|port| format!(":{port}"))
            .unwrap_or_default();
        return Some(format!("{}://{host}{port}", parsed.scheme()));
    }
    // Not a URL a parser reads (a `{variable}` without a default): as it is written.
    let (scheme, rest) = absolute.split_once("://")?;
    let host = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    (!host.is_empty()).then(|| format!("{scheme}://{host}"))
}

/// How a Swagger 2 list is joined, by its `collectionFormat`.
fn collection_delimiter(parameter: &Value) -> &'static str {
    match parameter["collectionFormat"].as_str() {
        Some("ssv") => " ",
        Some("tsv") => "\t",
        Some("pipes") => "|",
        _ => ",",
    }
}

/// Writes every text value of plan data so it is sent as it is: `$$` is a `$` there.
fn literal(value: &mut Value) {
    match value {
        Value::String(text) if text.contains('$') => *text = text.replace('$', "$$"),
        Value::Array(items) => items.iter_mut().for_each(literal),
        // Names are written as they are; only values are plan text.
        Value::Object(fields) => fields.values_mut().for_each(literal),
        _ => {}
    }
}

/// A path parameter as its `style` and `explode` write it (RFC 6570): `simple` by default,
/// `label` (`.a.b`) or `matrix` (`;id=a`). The values are encoded, not what joins them.
fn path_value(name: &str, value: &Value, parameter: &Value) -> String {
    let style = parameter["style"].as_str().unwrap_or("simple");
    let explode = parameter["explode"].as_bool().unwrap_or(false);
    let item = |value: &Value| encode(&text(value));
    let key = encode(name);
    let (prefix, separator) = match style {
        "label" => (".", if explode { "." } else { "," }),
        "matrix" => (";", if explode { ";" } else { "," }),
        _ => ("", ","),
    };
    let named = |body: String| match style {
        // RFC 6570: an empty value is the name alone.
        "matrix" if body.is_empty() => format!(";{key}"),
        "matrix" => format!(";{key}={body}"),
        _ => format!("{prefix}{body}"),
    };
    match value {
        Value::Array(items) if explode && style == "matrix" => {
            items.iter().map(|value| named(item(value))).collect()
        }
        Value::Array(items) => named(items.iter().map(item).collect::<Vec<_>>().join(separator)),
        Value::Object(fields) if explode => format!(
            "{prefix}{}",
            fields
                .iter()
                .map(|(field, value)| format!("{}={}", encode(field), item(value)))
                .collect::<Vec<_>>()
                .join(separator)
        ),
        Value::Object(fields) => named(
            fields
                .iter()
                .flat_map(|(field, value)| [encode(field), item(value)])
                .collect::<Vec<_>>()
                .join(","),
        ),
        other => named(item(other)),
    }
}

fn media_type(content_type: &str) -> String {
    content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

fn is_json(content_type: &str) -> bool {
    let kind = media_type(content_type);
    kind == "application/json" || kind.ends_with("+json")
}

fn set_header(headers: &mut Map<String, Value>, name: &str, value: String) {
    let existing = headers
        .keys()
        .find(|key| key.eq_ignore_ascii_case(name))
        .cloned();
    if let Some(existing) = existing {
        headers.shift_remove(&existing);
    }
    headers.insert(name.to_owned(), value.into());
}

fn default_header(headers: &mut Map<String, Value>, name: &str, value: &str) {
    if !headers.keys().any(|key| key.eq_ignore_ascii_case(name)) {
        headers.insert(name.to_owned(), value.into());
    }
}

/// The media type to send of the ones an operation accepts: JSON when there is one.
fn choose_media(content: &Value) -> Option<(&String, &Value)> {
    let content = content.as_object()?;
    let supported = |kind: &str| {
        let kind = media_type(kind);
        kind == FORM || kind == MULTIPART || kind.starts_with("text/")
    };
    content
        .iter()
        .find(|(kind, _)| is_json(kind))
        .or_else(|| content.iter().find(|(kind, _)| supported(kind)))
        .or_else(|| content.iter().next())
}

impl<'a> Converter<'a> {
    fn reference(&self, reference: &str) -> Result<&'a Value, String> {
        let Some(pointer) = reference.strip_prefix('#').filter(|p| p.starts_with('/')) else {
            return Err(format!(
                "only references within this JSON file are supported: {reference}"
            ));
        };
        self.document
            .pointer(pointer)
            .ok_or_else(|| format!("unresolved reference {reference}"))
    }

    fn resolve(&self, mut node: &'a Value) -> Result<&'a Value, String> {
        // A chain of references is followed as far as a schema is deep; one that goes round,
        // or on and on, ends there.
        let start = node["$ref"].as_str().unwrap_or_default();
        for _ in 0..DEPTH {
            match node["$ref"].as_str() {
                Some(reference) => node = self.reference(reference)?,
                None => return Ok(node),
            }
        }
        match node.get("$ref") {
            None => Ok(node),
            Some(_) => Err(format!(
                "the references from {start} go round or are more than {DEPTH} long"
            )),
        }
    }

    /// The scheme and host the document itself names: Swagger's `host`, or the first OpenAPI
    /// server when it is a full URL.
    fn named(&self) -> Option<String> {
        if self.swagger {
            let host = self.document["host"].as_str().filter(|h| !h.is_empty())?;
            let scheme = self.document["schemes"][0]
                .as_str()
                .or_else(|| self.location.as_ref().map(url::Url::scheme))
                .unwrap_or("https");
            return Some(format!("{scheme}://{host}"));
        }
        origin(&self.server_url(&self.document["servers"]))
    }

    /// Where the API is: the server the document names, or else the host it was fetched
    /// from (for Swagger with the scheme the document asks for).
    fn server(&self) -> Option<String> {
        self.named().or_else(|| {
            let location = origin(self.location.as_ref()?.as_str())?;
            let scheme = self.document["schemes"][0]
                .as_str()
                .filter(|_| self.swagger);
            Some(match (scheme, location.split_once("://")) {
                (Some(scheme), Some((_, host))) => format!("{scheme}://{host}"),
                _ => location,
            })
        })
    }

    /// The servers that hold for an operation: its own, its path's, or the document's.
    fn servers(&self, item: &'a Value, operation: &'a Value) -> &'a Value {
        [operation, item, self.document]
            .into_iter()
            .map(|holder| &holder["servers"])
            .find(|servers| servers.as_array().is_some_and(|list| !list.is_empty()))
            .unwrap_or(&Value::Null)
    }

    /// The first server's URL with its variables' defaults.
    fn server_url(&self, servers: &Value) -> String {
        let server = &servers[0];
        let template = server["url"].as_str().unwrap_or_default();
        // One pass over the URL as written: a default that holds braces is not read again.
        let mut url = String::new();
        let mut rest = template;
        while let Some(open) = rest.find('{') {
            let Some(close) = rest[open..].find('}') else {
                break;
            };
            let name = &rest[open + 1..open + close];
            url.push_str(&rest[..open]);
            match server["variables"].get(name) {
                Some(variable) => url.push_str(&text(&variable["default"])),
                None => url.push_str(&rest[open..=open + close]),
            }
            rest = &rest[open + close + 1..];
        }
        url.push_str(rest);
        if !url.is_empty()
            && url::Url::parse(&url) == Err(url::ParseError::RelativeUrlWithoutBase)
            && let Some(resolved) = self.location.as_ref().and_then(|base| base.join(&url).ok())
        {
            // Keep a path-only server relative to the active profile. A network-path
            // reference names its own host and inherits only the document's scheme.
            return if url.starts_with("//") {
                resolved.to_string()
            } else {
                resolved[url::Position::BeforePath..].to_owned()
            };
        }
        url
    }

    /// The path part of Swagger's `basePath` or the operation's first server; the host and
    /// scheme are the profile's.
    fn base_path(&self, item: &'a Value, operation: &'a Value) -> String {
        let mut base = if self.swagger {
            self.document["basePath"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        } else {
            let url = self.server_url(self.servers(item, operation));
            match (origin(&url), url.find("//")) {
                // What follows the host, as written: the operation's path is appended to it.
                (Some(_), Some(slashes)) => {
                    let rest = &url[slashes + 2..];
                    rest.find(['/', '?', '#'])
                        .map_or("", |at| &rest[at..])
                        .to_owned()
                }
                _ => url,
            }
        };
        base.truncate(base.trim_end_matches('/').len());
        if base.is_empty() || base.starts_with('/') {
            base
        } else {
            format!("/{base}")
        }
    }

    fn example(&self, node: &Value) -> Option<Value> {
        if let Some(example) = node.get("example") {
            return Some(example.clone());
        }
        match &node["examples"] {
            Value::Array(examples) => examples.first().cloned(),
            Value::Object(examples) => {
                let first = examples.values().next()?;
                let first = match first["$ref"].as_str() {
                    Some(reference) => self.reference(reference).ok()?,
                    None => first,
                };
                first.get("value").cloned()
            }
            _ => None,
        }
    }

    fn sample(
        &mut self,
        schema: &'a Value,
        supplied: Option<&Value>,
        refs: &mut HashSet<String>,
        depth: usize,
        field: &str,
    ) -> Result<Value, String> {
        // A schema whose parts share components can grow far beyond its depth: the sample
        // ends where it would become too large to be one.
        if depth > DEPTH {
            return Ok(supplied.cloned().unwrap_or(Value::Null));
        }
        // Parts that share components are walked once per way to them, whatever the size
        // of the value: the walk itself has an end, and what it had not reached is left out.
        if self.steps == 0 {
            self.cut = true;
            return Ok(Value::Null);
        }
        self.steps -= 1;
        // A value the document supplied was counted where it came in (`afford`), and is
        // worked through to its end; a value to make up counts here.
        if supplied.is_none() {
            if self.budget == 0 {
                self.cut = true;
                return Ok(Value::Null);
            }
            self.budget -= 1;
        }
        if let Some(reference) = schema["$ref"].as_str() {
            // OpenAPI 3.1 reads the keywords beside a `$ref` too: its example or default
            // is this use's value.
            let own = self
                .example(schema)
                .or_else(|| schema.get("default").cloned());
            let local = match (supplied, own) {
                (Some(supplied), _) => Some(supplied.clone()),
                (None, Some(own)) if self.afford(&own) => Some(own),
                (None, Some(_)) => return Ok(Value::Null),
                (None, None) => None,
            };
            if !refs.insert(reference.to_owned()) {
                return Ok(local.unwrap_or(Value::Null));
            }
            let value = self.sample(
                self.reference(reference)?,
                local.as_ref(),
                refs,
                depth + 1,
                field,
            );
            refs.remove(reference);
            // OpenAPI 3.1 lets a schema say more beside its `$ref`; that is not sampled.
            if self.modern
                && ["properties", "allOf", "oneOf", "anyOf", "items", "type"]
                    .iter()
                    .any(|keyword| schema.get(keyword).is_some())
            {
                let note = format!(
                    "`{field}` has schema keywords beside its `$ref` ({reference}) that the sample does not apply: check its fields"
                );
                if !self.pending.contains(&note) {
                    self.pending.push(note);
                }
            }
            return value;
        }
        let own = self
            .example(schema)
            .or_else(|| schema.get("default").cloned())
            .or_else(|| schema.get("const").cloned())
            .or_else(|| schema["enum"].get(0).cloned());
        let explicit = match (supplied, own) {
            (Some(supplied), _) => Some(supplied.clone()),
            // An example is as large as the document wrote it, and counts as that.
            (None, Some(own)) if self.afford(&own) => Some(own),
            (None, Some(_)) => return Ok(Value::Null),
            (None, None) => None,
        };
        // A discriminator's mapping says which schemas the value is one of, and what its
        // property holds for each. Reached through one of them (which then refers back to
        // this schema), the property names that one. Reached directly, with no `oneOf` or
        // `anyOf` to choose by, the first of them is sampled, with its name there.
        let discriminator = &schema["discriminator"];
        let property = discriminator["propertyName"].as_str();
        let mapping: Vec<(&String, String)> = discriminator["mapping"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(key, target)| Some((key, mapped(target.as_str()?))))
            // A schema in another file is not read: such an entry is as if not there.
            .filter(|(_, target)| target.starts_with("#/"))
            .collect();
        let inside = mapping
            .iter()
            .find(|(_, target)| refs.contains(target))
            .map(|(key, _)| (*key).clone());
        // A discriminator property this schema marks read-only is not sent: the mapping
        // still says which schema is sampled, but the name is not written.
        let named = property.filter(|property| {
            let declared = &schema["properties"][*property];
            let read_only = |node: &Value| node["readOnly"].as_bool() == Some(true);
            !read_only(declared) && !self.resolve(declared).is_ok_and(read_only)
        });
        let alternatives = ["oneOf", "anyOf"].iter().any(|choice| {
            schema[*choice]
                .as_array()
                .is_some_and(|list| !list.is_empty())
        });
        if explicit.is_none()
            && inside.is_none()
            && !alternatives
            && let Some(property) = property
            && let Some((key, reference)) = mapping.first()
        {
            refs.insert(reference.clone());
            let value = self.sample(self.reference(reference)?, None, refs, depth + 1, field);
            refs.remove(reference);
            let mut value = value?;
            let given = self
                .reference(reference)
                .is_ok_and(|target| self.has_object_example(target));
            if !given && named == Some(property) {
                name_in(&mut value, property, key);
            }
            return Ok(value);
        }
        let composed = schema.get("properties").is_some() || schema.get("allOf").is_some();
        for choice in ["oneOf", "anyOf"] {
            // The first alternative that describes a value: one that only constrains
            // (`required: [email]`) is a rule about the schema beside it.
            if let Some(first) = self.alternative(schema, choice) {
                let chosen = self.sample(first, explicit.as_ref(), refs, depth + 1, field)?;
                // An example of the whole object, here or on the alternative, is complete.
                let given = explicit.is_some() || self.has_object_example(first);
                // What the schema says beside its alternatives holds for each of them.
                let mut value = if composed && chosen.is_object() {
                    self.object(schema, Some(chosen), !given, refs, depth, field)?
                } else {
                    chosen
                };
                // Last, so nothing made up beside it stands in its place: the alternative
                // sampled, by its name in the discriminator's mapping.
                if !given
                    && let Some(property) = named
                    && let Some(reference) = first["$ref"].as_str()
                    && let Some((key, _)) = mapping.iter().find(|(_, target)| target == reference)
                {
                    name_in(&mut value, property, key);
                }
                return Ok(value);
            }
        }
        // Alternatives that only constrain (`required: [email]` or `required: [phone]`)
        // choose among the fields beside them.
        let choosing = ["oneOf", "anyOf"].iter().any(|choice| {
            schema[*choice]
                .as_array()
                .is_some_and(|alternatives| !alternatives.is_empty())
        });
        // OpenAPI 3.1 nullable types such as ["null", "string"]: sample the non-null one.
        let kind = match &schema["type"] {
            Value::Array(kinds) => kinds
                .iter()
                .filter_map(Value::as_str)
                .find(|kind| *kind != "null")
                .or_else(|| kinds.first().and_then(Value::as_str)),
            other => other.as_str(),
        }
        .unwrap_or_default();
        if composed || kind == "object" {
            let fill = explicit.is_none();
            let mut value = self.object(schema, explicit, fill, refs, depth, field)?;
            // The schema this one was reached through, by its name in the mapping.
            if fill && let (Some(property), Some(key)) = (named, inside) {
                name_in(&mut value, property, &key);
            }
            // An object made up under such alternatives has all the fields, and says so.
            if choosing && fill && value.as_object().is_some_and(|fields| !fields.is_empty()) {
                let note = format!(
                    "`{field}` allows one of several sets of fields and the sample has all of them: remove the ones that do not go together"
                );
                if !self.pending.contains(&note) {
                    self.pending.push(note);
                }
            }
            return Ok(value);
        }
        if kind == "array"
            && let Some(Value::Array(entries)) = &explicit
        {
            return entries
                .iter()
                .map(|entry| self.sample(&schema["items"], Some(entry), refs, depth + 1, field))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Array);
        }
        if let Some(explicit) = explicit {
            return Ok(explicit);
        }
        if kind != "array" {
            let made = self.samples.create(schema, kind, field);
            // A long text counts for its length: a request is bounded in bytes, not only
            // in how many values it has.
            let cost = weight(&made) - 1;
            if cost > self.budget {
                self.cut = true;
                return Ok(Value::Null);
            }
            self.budget -= cost;
            return Ok(made);
        }
        // As many items as the schema asks for at least, one when it does not say.
        let most = schema["maxItems"].as_u64().unwrap_or(u64::MAX);
        let least = schema["minItems"].as_u64().unwrap_or(1).max(1).min(most);
        if least > ITEMS {
            self.pending.push(format!(
                "`{field}` needs {least} items and has {ITEMS}: add the rest"
            ));
        }
        // Each item is sampled, so each counts; items that must differ are sampled as
        // fields of their own.
        let unique = schema["uniqueItems"].as_bool() == Some(true);
        let mut items = Vec::new();
        for index in 0..least.min(ITEMS) {
            let name = match index {
                0 => field.to_owned(),
                _ if unique => format!("{field}{}", index + 1),
                _ => field.to_owned(),
            };
            let item = self.sample(&schema["items"], None, refs, depth + 1, &name)?;
            if unique && items.contains(&item) {
                self.pending.push(format!(
                    "the items of `{field}` must differ: change the repeated ones"
                ));
            }
            items.push(item);
        }
        Ok(Value::Array(items))
    }

    /// Whether the schema, one it refers to along its `$ref`s, or the alternative sampled of
    /// it, has an object as example.
    fn has_object_example(&self, mut node: &'a Value) -> bool {
        for _ in 0..DEPTH {
            if self
                .example(node)
                .is_some_and(|example| example.is_object())
            {
                return true;
            }
            // On along its `$ref`, and then the alternative that is sampled of it.
            let next = match node["$ref"].as_str() {
                Some(reference) => self.reference(reference).ok(),
                None => self
                    .alternative(node, "oneOf")
                    .or_else(|| self.alternative(node, "anyOf")),
            };
            match next {
                Some(next) => node = next,
                None => return false,
            }
        }
        false
    }

    /// An example of a parameter or a body, counted like any other; one too large to count
    /// is left out, and the sample is made from the schema and marked as cut short.
    fn supplied(&mut self, example: Option<Value>) -> Option<Value> {
        // The value itself counts here first: no sampling call pays for what was supplied.
        let example = example?;
        if self.budget == 0 {
            self.cut = true;
            return None;
        }
        self.budget -= 1;
        self.afford(&example).then_some(example)
    }

    /// Counts the name of a made-up field against the budget; false, with the sample marked
    /// as cut short, when it no longer fits.
    fn keyed(&mut self, name: &str) -> bool {
        let cost = name.len() / 64;
        if cost > self.budget {
            self.cut = true;
            return false;
        }
        self.budget -= cost;
        true
    }

    /// Counts a value the document supplies against what a request's samples may hold.
    /// False, with the sample marked as cut short, when it no longer fits.
    fn afford(&mut self, value: &Value) -> bool {
        // A scalar is the call that reads it, which is counted already.
        let cost = weight(value) - 1;
        if cost > self.budget {
            self.cut = true;
            return false;
        }
        self.budget -= cost;
        true
    }

    /// An object of the schema's properties. `base` is what there is of it already; with
    /// `fill`, the properties it lacks are sampled, and without (the document gave the object
    /// as an example) it keeps the fields it was given.
    fn object(
        &mut self,
        schema: &'a Value,
        base: Option<Value>,
        fill: bool,
        refs: &mut HashSet<String>,
        depth: usize,
        field: &str,
    ) -> Result<Value, String> {
        let mut value = match base.clone() {
            Some(Value::Object(fields)) => fields,
            Some(other) => return Ok(other),
            None => Map::new(),
        };
        let given = base.as_ref().filter(|_| !fill);
        // What any part took out of the example (a read-only field) stays out, whatever
        // the parts after it say.
        let mut removed: HashSet<String> = HashSet::new();
        let several = schema["allOf"]
            .as_array()
            .is_some_and(|parts| parts.len() > 1)
            || schema.get("properties").is_some();
        for part in schema["allOf"].as_array().into_iter().flatten() {
            if self.shapeless(part) {
                continue;
            }
            match self.sample(part, given, refs, depth + 1, field)? {
                Value::Object(fields) => {
                    let example = given.and_then(Value::as_object);
                    if let Some(example) = example {
                        removed.extend(
                            example
                                .keys()
                                .filter(|name| !fields.contains_key(*name))
                                .cloned(),
                        );
                    }
                    for (name, field) in fields {
                        // A part that left a field of the example as it was says nothing
                        // about it: what an earlier part made of it stays.
                        let untouched = example.is_some_and(|e| e.get(&name) == Some(&field));
                        match value.get_mut(&name) {
                            Some(_) if untouched => {}
                            // Made up, not given: what two parts say of one object adds up.
                            Some(known) if example.is_none() => merge(known, field),
                            _ => {
                                value.insert(name, field);
                            }
                        }
                    }
                }
                // Beside other parts, a part that leads back to where the sample came from
                // adds nothing; alone, null is the value (`type: null`).
                Value::Null if several => {}
                // allOf also wraps scalar and enum references, especially in .NET APIs.
                other if schema.get("properties").is_none() && value.is_empty() => {
                    return Ok(other);
                }
                _ => {}
            }
        }
        value.retain(|name, _| !removed.contains(name));
        for (name, property) in schema["properties"].as_object().into_iter().flatten() {
            // Read-only where the property is used, or where its schema is defined.
            if property["readOnly"].as_bool() == Some(true)
                || self.resolve(property)?["readOnly"].as_bool() == Some(true)
            {
                value.shift_remove(name);
            } else if fill || value.contains_key(name) {
                let current = value.get(name).cloned();
                // A made-up field's name counts for its length, as an example's does.
                if current.is_none() && !self.keyed(name) {
                    continue;
                }
                let sampled = self.sample(property, current.as_ref(), refs, depth + 1, name)?;
                value.insert(name.clone(), sampled);
            }
        }
        // A dictionary's required entries have no property of their own: they are sampled
        // as `additionalProperties` describes them.
        let entries = &schema["additionalProperties"];
        if fill && entries.is_object() && schema.get("patternProperties").is_none() {
            // Required here, or by a part that only constrains.
            let parts = schema["allOf"].as_array().into_iter().flatten();
            let required: Vec<&Value> = std::iter::once(schema)
                .chain(parts)
                .flat_map(|holder| holder["required"].as_array().into_iter().flatten())
                .collect();
            for name in required {
                let Some(name) = name.as_str().filter(|name| !value.contains_key(*name)) else {
                    continue;
                };
                if schema["properties"].get(name).is_none() && self.keyed(name) {
                    let sampled = self.sample(entries, None, refs, depth + 1, name)?;
                    value.insert(name.to_owned(), sampled);
                }
            }
        }
        Ok(Value::Object(value))
    }

    /// The alternative of `oneOf` or `anyOf` that is sampled: the first that describes a
    /// value. One that only constrains is a rule about the schema beside it.
    fn alternative(&self, schema: &'a Value, choice: &str) -> Option<&'a Value> {
        let alternatives = schema[choice].as_array()?;
        alternatives
            .iter()
            .find(|alternative| !self.shapeless(alternative))
    }

    /// Whether a schema says nothing of what its value is: it only constrains the schema it
    /// stands in (`required`, `minProperties`, a description).
    fn shapeless(&self, node: &'a Value) -> bool {
        const SHAPES: [&str; 14] = [
            "$ref",
            "type",
            "enum",
            "const",
            "properties",
            "additionalProperties",
            "items",
            "allOf",
            "oneOf",
            "anyOf",
            "example",
            "examples",
            "default",
            "format",
        ];
        node.is_object() && !SHAPES.iter().any(|keyword| node.get(keyword).is_some())
    }

    /// Before each value of a request (a parameter, the body): allowances of its own, so what
    /// one schema costs is not taken from the next. The value budget comes out of one pool
    /// for the operation, which bounds what a request can hold in all.
    fn fresh(&mut self) {
        self.pool = self.pool.saturating_sub(self.granted - self.budget);
        self.granted = self.pool.min(BUDGET);
        self.budget = self.granted;
        self.steps = STEPS;
    }

    /// The read-only pass over one finished value, with an allowance of its own: what one
    /// parameter's schema costs is not taken from the body's.
    fn clean(&mut self, value: &mut Value, schema: &'a Value) {
        self.checks.set(STEPS);
        self.strip(value, schema, 0);
        self.cut |= self.unsure.replace(false);
    }

    /// Takes out of a body what the schema marks read-only, wherever it is: a last pass over
    /// the finished value, so what one part of a schema put in and another forbids is out.
    fn strip(&self, value: &mut Value, node: &'a Value, depth: usize) {
        if depth > DEPTH || node.is_null() {
            return;
        }
        let Some(left) = self.checks.get().checked_sub(1) else {
            self.unsure.set(true);
            return;
        };
        self.checks.set(left);
        let Ok(schema) = self.resolve(node) else {
            return;
        };
        // The schema's own fields first: they are what it says itself, and are looked at
        // whatever its parts and alternatives then cost.
        match value {
            Value::Object(fields) => {
                let entries = &schema["additionalProperties"];
                let names: Vec<String> = fields.keys().cloned().collect();
                for name in names {
                    // With `patternProperties` a name may be one of those: not an entry.
                    let patterned = schema.get("patternProperties").is_some();
                    let property = match schema["properties"].get(&name) {
                        Some(property) => property,
                        None if entries.is_object() && !patterned => entries,
                        None => continue,
                    };
                    let read_only = |node: &Value| node["readOnly"].as_bool() == Some(true);
                    if read_only(property) || self.resolve(property).is_ok_and(read_only) {
                        fields.shift_remove(&name);
                    } else if let Some(child) = fields.get_mut(&name) {
                        self.strip(child, property, depth + 1);
                    }
                }
            }
            Value::Array(items) => {
                for item in items {
                    self.strip(item, &schema["items"], depth + 1);
                }
            }
            _ => {}
        }
        for part in schema["allOf"].as_array().into_iter().flatten() {
            self.strip(value, part, depth + 1);
        }
        // Under both keywords: a value satisfies an alternative of each, and a field either
        // marks read-only is not sent. What that costs is this value's own allowance.
        for choice in ["oneOf", "anyOf"] {
            if let Some(first) = self.alternative(schema, choice) {
                self.strip(value, first, depth + 1);
            }
        }
    }

    /// What a security scheme asks a request to carry.
    fn scheme(&self, name: &str) -> String {
        let scheme = [
            &self.document["components"]["securitySchemes"][name],
            &self.document["securityDefinitions"][name],
        ]
        .into_iter()
        .find(|scheme| scheme.is_object())
        .and_then(|scheme| self.resolve(scheme).ok());
        match scheme.and_then(|scheme| Some((scheme, scheme["type"].as_str()?))) {
            Some((scheme, "apiKey")) => format!(
                "an API key in the {} `{}`",
                text(&scheme["in"]),
                text(&scheme["name"])
            ),
            Some((scheme, "http")) => match text(&scheme["scheme"]).to_ascii_lowercase().as_str() {
                "bearer" => "a bearer token in the `Authorization` header".to_owned(),
                "basic" => "a user name and password in the `Authorization` header".to_owned(),
                other => format!("an `Authorization` header ({other})"),
            },
            Some((_, "basic")) => {
                "a user name and password in the `Authorization` header".to_owned()
            }
            Some((_, "mutualTLS")) => "a TLS client certificate".to_owned(),
            Some((_, other)) => format!("a token in the `Authorization` header ({other})"),
            // Defined in another file, or not at all: the name is what there is.
            None => "credentials".to_owned(),
        }
    }

    /// The credentials an operation asks for, which no sample holds: one remark per scheme.
    fn credentials(&self, operation: &'a Value) -> Vec<String> {
        let required = match operation.get("security") {
            Some(security) => security,
            None => &self.document["security"],
        };
        let schemes = required[0].as_object().into_iter().flatten();
        schemes
            .map(|(name, _)| {
                format!(
                    "Authentication not included: the API asks for {} (scheme `{name}`). Add it to the profile or the requests",
                    self.scheme(name)
                )
            })
            .collect()
    }

    /// The security schemes the document defines, for when it requires none of them: many
    /// documents say how to sign in without saying which operations need it.
    fn defined(&self) -> Vec<String> {
        [
            &self.document["components"]["securitySchemes"],
            &self.document["securityDefinitions"],
        ]
        .into_iter()
        .flat_map(|schemes| schemes.as_object().into_iter().flatten())
        .map(|(name, _)| {
            format!(
                "Authentication may be needed: the document defines {} (scheme `{name}`) without saying which operations use it",
                self.scheme(name)
            )
        })
        .collect()
    }

    /// Whether the field `name` of a multipart body is a file, following the alternatives
    /// `sample` takes.
    fn is_file(&self, node: &'a Value, name: &str, find_property: bool, depth: usize) -> bool {
        if depth > DEPTH || node.is_null() {
            return false;
        }
        // The same end as sampling has: shared parts are looked at once per way to them.
        let Some(left) = self.checks.get().checked_sub(1) else {
            self.unsure.set(true);
            return false;
        };
        self.checks.set(left);
        let Ok(schema) = self.resolve(node) else {
            return false;
        };
        // What the schema says itself first, whatever its alternatives then cost.
        if find_property {
            if self.is_file(&schema["properties"][name], name, false, depth + 1) {
                return true;
            }
        } else {
            let format = schema["format"].as_str().unwrap_or_default();
            if schema["type"].as_str() == Some("file")
                || matches!(format, "binary" | "base64")
                || schema.get("contentMediaType").is_some()
                || self.is_file(&schema["items"], name, false, depth + 1)
            {
                return true;
            }
        }
        // Then under both keywords, as the read-only pass looks.
        for choice in ["oneOf", "anyOf"] {
            if let Some(first) = self.alternative(schema, choice)
                && self.is_file(first, name, find_property, depth + 1)
            {
                return true;
            }
        }
        schema["allOf"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|part| self.is_file(part, name, find_property, depth + 1))
    }

    fn parameter_value(&mut self, parameter: &'a Value, name: &str) -> Result<Value, String> {
        self.fresh();
        let supplied = self.example(parameter);
        let supplied = self.supplied(supplied);
        let Some((kind, media)) = parameter["content"]
            .as_object()
            .and_then(|content| content.iter().next())
        else {
            // Swagger 2 describes the value on the parameter itself.
            let schema = parameter.get("schema").unwrap_or(parameter);
            let mut value = self.sample(schema, supplied.as_ref(), &mut HashSet::new(), 0, name)?;
            // What the schema marks read-only is out of a parameter as it is of a body.
            self.clean(&mut value, schema);
            return Ok(value);
        };
        // A content parameter is one value in its media type, such as JSON in a query string.
        // OpenAPI 3.2: the media type may be a reference.
        let media = self.resolve(media)?;
        let supplied = match supplied {
            Some(supplied) => Some(supplied),
            None => {
                let example = self.example(media);
                self.supplied(example)
            }
        };
        let mut value = self.sample(
            &media["schema"],
            supplied.as_ref(),
            &mut HashSet::new(),
            0,
            name,
        )?;
        self.clean(&mut value, &media["schema"]);
        if !is_json(kind) && (value.is_object() || value.is_array()) {
            self.pending.push(format!(
                "the parameter `{name}` is {kind}: it is written as JSON here, write it in that type"
            ));
        }
        Ok(if is_json(kind) || value.is_object() || value.is_array() {
            Value::String(value.to_string())
        } else {
            value
        })
    }

    fn consumes(&self, operation: &'a Value) -> impl Iterator<Item = &'a str> {
        let consumes = match operation.get("consumes") {
            Some(consumes) => consumes,
            None => &self.document["consumes"],
        };
        consumes
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
    }

    fn accept(&self, operation: &'a Value) -> Result<String, String> {
        let produces = match operation.get("produces") {
            Some(produces) => produces,
            None => &self.document["produces"],
        };
        let mut kinds: Vec<&str> = produces
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let content = |response: &'a Value| -> Result<Vec<&'a str>, String> {
            let content = self.resolve(response)?["content"].as_object();
            Ok(content
                .into_iter()
                .flatten()
                .map(|(kind, _)| kind.as_str())
                .collect())
        };
        let mut success = false;
        for (status, response) in operation["responses"].as_object().into_iter().flatten() {
            if status.starts_with('2') {
                success = true;
                kinds.extend(content(response)?);
            }
        }
        // `default` stands for the answer only when no success is described: beside a
        // `204` without a body it is the error, and its type is not what the request asks
        // for.
        if kinds.is_empty() && !success {
            kinds = content(&operation["responses"]["default"])?;
        }
        let mut unique: Vec<&str> = Vec::new();
        for kind in kinds {
            if !unique.contains(&kind) {
                unique.push(kind);
            }
        }
        Ok(unique.join(", "))
    }

    /// A free function name for the operation: its `operationId`, or its method and path.
    fn name(&mut self, method: &str, path: &str, operation: &Value) -> String {
        let wanted = operation["operationId"]
            .as_str()
            .filter(|id| id.chars().any(char::is_alphanumeric))
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{method} {path}"));
        // `__bt…` is the loader's own; a module's `exports` and `require` are its wrapper's.
        let wanted = match wanted.starts_with("__bt") {
            true => wanted.trim_start_matches('_').to_owned(),
            false => wanted,
        };
        let mut name = bt_codegen::identifier(&wanted, &self.names);
        if name.starts_with("__bt") {
            name = bt_codegen::identifier(name.trim_start_matches('_'), &self.names);
        }
        self.names.insert(name.clone());
        name
    }

    fn operation(
        &mut self,
        path: &str,
        method: &str,
        item: &'a Value,
        operation: &'a Value,
    ) -> Result<Operation, String> {
        let label = format!("{} {path}", method.to_uppercase());
        self.pool = POOL;
        self.granted = 0;
        self.budget = 0;
        self.steps = STEPS;
        self.checks.set(STEPS);
        self.cut = false;
        self.pending.clear();
        let mut todo = Vec::new();
        let mut headers = Map::new();
        // The operation's parameters replace the path's of the same place and name.
        let mut parameters: Vec<(String, &'a Value)> = Vec::new();
        for parameter in [item, operation]
            .into_iter()
            .flat_map(|holder| holder["parameters"].as_array().into_iter().flatten())
        {
            let parameter = self.resolve(parameter)?;
            let key = format!("{}:{}", text(&parameter["in"]), text(&parameter["name"]));
            match parameters.iter_mut().find(|(known, _)| *known == key) {
                Some(found) => found.1 = parameter,
                None => parameters.push((key, parameter)),
            }
        }
        let mut sent = path.to_owned();
        let mut query = Vec::new();
        let mut cookies = Vec::new();
        let mut fields = Map::new();
        let mut files: Vec<String> = Vec::new();
        let mut form_data = false;
        let mut body = None;
        for (_, parameter) in parameters {
            let name = parameter["name"].as_str().unwrap_or_default();
            let place = parameter["in"].as_str().unwrap_or_default();
            if !self.swagger
                && place == "header"
                && IGNORED_HEADERS.contains(&name.to_ascii_lowercase().as_str())
            {
                continue;
            }
            let value = self.parameter_value(parameter, name)?;
            match place {
                "path" => {
                    let written = match &value {
                        Value::Array(items) if self.swagger => {
                            // The items are encoded; what joins them is not, but for
                            // what a path cannot hold as it is.
                            let between = match collection_delimiter(parameter) {
                                " " => "%20",
                                "\t" => "%09",
                                other => other,
                            };
                            let items: Vec<String> =
                                items.iter().map(|item| encode(&text(item))).collect();
                            items.join(between)
                        }
                        _ => path_value(name, &value, parameter),
                    };
                    sent = sent.replace(&format!("{{{name}}}"), &written);
                }
                "query" => self.query(&mut query, name, &value, parameter),
                "header" => {
                    // A header is `simple` style: an exploded object is `x=1,y=2`.
                    let written = match &value {
                        Value::Object(fields) if parameter["explode"].as_bool() == Some(true) => {
                            fields
                                .iter()
                                .map(|(field, value)| format!("{field}={}", text(value)))
                                .collect::<Vec<_>>()
                                .join(",")
                        }
                        other if self.swagger => flatten(other, collection_delimiter(parameter)),
                        other => flatten(other, ","),
                    };
                    set_header(&mut headers, name, written);
                }
                "cookie" => cookies.push(format!(
                    "{}={}",
                    encode(name),
                    encode(&flatten(&value, ","))
                )),
                "body" => {
                    let kind = self
                        .consumes(operation)
                        .find(|kind| is_json(kind))
                        .or_else(|| self.consumes(operation).next())
                        .unwrap_or("application/json");
                    if writable(kind, &value) {
                        body = Some(raw_body(&mut headers, value, kind));
                    } else {
                        // A sample of the schema is not this media type (XML, binary).
                        default_header(&mut headers, "Content-Type", kind);
                        todo.push(format!("add the {kind} request body"));
                    }
                }
                "formData" => {
                    form_data = true;
                    if parameter["type"].as_str() == Some("file") {
                        files.push(name.to_owned());
                    } else {
                        if value.is_object() || value.is_array() {
                            todo.push(structured(name));
                        }
                        fields.insert(name.to_owned(), flatten(&value, ",").into());
                    }
                }
                other => return Err(format!("unsupported parameter location `{other}`")),
            }
        }
        let mut multipart = form_data
            && (!files.is_empty()
                || self
                    .consumes(operation)
                    .any(|kind| media_type(kind) == MULTIPART));
        let request_body = self.resolve(&operation["requestBody"])?;
        match choose_media(&request_body["content"]) {
            Some((declared, media)) => {
                let kind = media_type(declared);
                if !is_json(&kind)
                    && !kind.starts_with("text/")
                    && kind != FORM
                    && kind != MULTIPART
                {
                    // The request is kept so the rest of the API imports; its body is added by hand.
                    default_header(&mut headers, "Content-Type", declared);
                    todo.push(format!("add the {declared} request body"));
                } else {
                    // OpenAPI 3.2: a media type may be a reference itself.
                    let media = self.resolve(media)?;
                    let schema = self.resolve(&media["schema"])?;
                    self.fresh();
                    let supplied = self.example(media);
                    let supplied = self.supplied(supplied);
                    // The schema as written: what stands beside its `$ref` counts.
                    let mut value = self.sample(
                        &media["schema"],
                        supplied.as_ref(),
                        &mut HashSet::new(),
                        0,
                        "body",
                    )?;
                    self.clean(&mut value, &media["schema"]);
                    // The search for file fields has an allowance of its own as well.
                    self.checks.set(STEPS);
                    for (part, encoding) in media["encoding"].as_object().into_iter().flatten() {
                        if encoding.get("headers").is_some() {
                            todo.push(format!(
                                "the field `{part}` has headers of its own in the document, which are not sent: check that the API does without them"
                            ));
                        }
                    }
                    if kind != FORM && kind != MULTIPART && !writable(declared, &value) {
                        // An object is not text of this type (text/xml, text/csv).
                        default_header(&mut headers, "Content-Type", declared);
                        todo.push(format!("add the {declared} request body"));
                    } else if kind == FORM || kind == MULTIPART {
                        form_data = true;
                        multipart = kind == MULTIPART;
                        for (name, value) in value.as_object().into_iter().flatten() {
                            let file = multipart && self.is_file(schema, name, true, 0);
                            // A search that ran out does not know: the request says so.
                            self.cut |= self.unsure.replace(false);
                            if file {
                                files.push(name.clone());
                            } else if multipart && (value.is_object() || value.is_array()) {
                                // A structured part of a multipart body is JSON by default.
                                // The engine sends it as a plain field, and a list as one.
                                fields.insert(name.clone(), value.to_string().into());
                                todo.push(format!(
                                    "the multipart field `{name}` is sent as one text field holding JSON: check that the API reads it so"
                                ));
                            } else {
                                if value.is_object() || value.is_array() {
                                    todo.push(structured(name));
                                }
                                fields.insert(name.clone(), flatten(value, ",").into());
                            }
                        }
                    } else {
                        body = Some(raw_body(&mut headers, value, declared));
                    }
                }
            }
            None if request_body.get("content").is_some() => {
                todo.push("the request body has no media type".into());
            }
            None => {}
        }
        if form_data {
            body = Some(if multipart {
                json!({"multipart": {"fields": fields}})
            } else {
                json!({"form": fields})
            });
        }
        if !files.is_empty() {
            todo.push(format!(
                "add the file{} for {} to the multipart body's `files`",
                if files.len() == 1 { "" } else { "s" },
                files.join(", ")
            ));
        }
        if !cookies.is_empty() {
            headers.insert("Cookie".into(), cookies.join("; ").into());
        }
        let accept = self.accept(operation)?;
        if !accept.is_empty() {
            default_header(&mut headers, "Accept", &accept);
        }
        // The query is an object of its own, unless a name occurs twice (a list sent as
        // repeated parameters), which only the path can say.
        let base = self.base_path(item, operation);
        let names: HashSet<&String> = query.iter().map(|(name, _, _)| name).collect();
        // A server URL with a query of its own takes the parameters after it; so does a
        // value that is written in a way of its own.
        let joined = base.contains('?');
        let in_path = names.len() < query.len()
            || joined
            || query.iter().any(|(_, _, exact)| exact.is_some());
        let written: Vec<String> = query
            .iter()
            .filter(|_| in_path)
            .map(|(name, value, exact)| {
                let value = exact.clone().unwrap_or_else(|| encode(value));
                format!("{}={value}", encode(name))
            })
            .collect();
        let target = format!(
            "{base}{sent}{}{}",
            match (written.is_empty(), joined) {
                (true, _) => "",
                (false, true) => "&",
                (false, false) => "?",
            },
            written.join("&")
        );
        let mut request = json!({"name": label, "method": method.to_uppercase()});
        // A server of the operation's own that is not the document's is said in full: the
        // profile's address is the document's.
        let own = if self.swagger {
            // Swagger: an operation may name its own schemes for the document's host.
            let host = self.document["host"].as_str().filter(|h| !h.is_empty());
            let scheme = operation["schemes"][0].as_str();
            host.zip(scheme)
                .map(|(host, scheme)| format!("{scheme}://{host}"))
        } else {
            let servers = self.servers(item, operation);
            let written = self.server_url(servers);
            // A server of the operation's own that is a path is at the host the document
            // is at, which need not be the server the document names.
            let its_own = servers.is_array() && !std::ptr::eq(servers, &self.document["servers"]);
            let own = origin(&written).or_else(|| {
                self.location
                    .as_ref()
                    .filter(|_| its_own)
                    .and_then(|base| origin(base.as_str()))
            });
            if own.is_none() && its_own {
                // Read from a file, or from a host that cannot be addressed: where that
                // is, is not known, and the request goes to the profile's address.
                // The path alone: a query on it may hold a key, and is in the request anyway.
                let path = &written[..written.find(['?', '#']).unwrap_or(written.len())];
                todo.push(format!(
                    "this operation has a server of its own given as a path (`{path}`), relative to where the document is served, which is not known here: check that the profile's address is the right host for it"
                ));
            }
            own
        };
        match own {
            // Compared with the server the document names: where it was fetched from is only
            // where requests go when nothing else is said, in a new project.
            Some(own) if Some(&own) != self.named().as_ref() => {
                request["url"] = format!("{own}{target}").into();
            }
            _ => request["path"] = target.into(),
        }
        if !in_path && !query.is_empty() {
            request["query"] = query
                .into_iter()
                .map(|(name, value, _)| (name, Value::String(value)))
                .collect::<Map<_, _>>()
                .into();
        }
        if !headers.is_empty() {
            request["headers"] = headers.into();
        }
        if let Some(body) = body {
            request["body"] = body;
        }
        todo.append(&mut self.pending);
        if std::mem::take(&mut self.cut) {
            todo.push(format!(
"the sample values were cut short: the schema or its example is too large for a sample (more than {BUDGET} values or their size in text, or {STEPS} schemas to walk through); complete or trim them, and check for fields and files that are missing"
            ));
        }
        // The document's texts are literal: in plan data `${…}` reads a variable.
        literal(&mut request);
        Ok(Operation {
            function: self.name(method, path, operation),
            label,
            summary: operation["summary"]
                .as_str()
                .or_else(|| operation["description"].as_str())
                .unwrap_or_default()
                .to_owned(),
            todo,
            request,
        })
    }

    /// The parameter as it is written in a query string, by its `style` and `explode`
    /// (Swagger 2: `collectionFormat`).
    fn query(
        &self,
        query: &mut Vec<(String, String, Option<String>)>,
        name: &str,
        value: &Value,
        parameter: &Value,
    ) {
        let style = parameter["style"].as_str().unwrap_or("form");
        let format = parameter["collectionFormat"]
            .as_str()
            .unwrap_or(if self.swagger { "csv" } else { "" });
        let explode = if format.is_empty() {
            parameter["explode"].as_bool().unwrap_or(style == "form")
        } else {
            format == "multi"
        };
        let pair = |name: &str, value: &str| (name.to_owned(), value.to_owned(), None);
        match value {
            Value::Object(fields) if explode || style == "deepObject" => {
                for (field, value) in fields {
                    let key = if style == "deepObject" {
                        format!("{name}[{field}]")
                    } else {
                        field.clone()
                    };
                    query.push(pair(&key, &text(value)));
                }
            }
            Value::Object(_) => query.push(pair(name, &flatten(value, ","))),
            Value::Array(items) if explode => {
                query.extend(items.iter().map(|item| pair(name, &text(item))));
            }
            _ => {
                let delimiter = match (style, format) {
                    ("spaceDelimited", _) | (_, "ssv") => " ",
                    ("pipeDelimited", _) | (_, "pipes") => "|",
                    (_, "tsv") => "\t",
                    _ => ",",
                };
                // An item that holds the separator itself: each item is encoded on its own,
                // so the separators between them stay what they are.
                let exact = value
                    .as_array()
                    .filter(|items| items.iter().any(|item| text(item).contains(delimiter)))
                    .map(|items| {
                        let between = match delimiter {
                            " " => "%20",
                            "\t" => "%09",
                            other => other,
                        };
                        let items: Vec<String> =
                            items.iter().map(|item| encode(&text(item))).collect();
                        items.join(between)
                    });
                query.push((name.to_owned(), flatten(value, delimiter), exact));
            }
        }
    }
}

/// What is left to do for a form field that holds a list or an object.
fn structured(name: &str) -> String {
    format!(
        "the form field `{name}` holds a list or an object, written as one value joined by commas: check how the API reads it (repeated fields, JSON)"
    )
}

/// A discriminator mapping's target as a reference: it may be a schema's name alone.
fn mapped(target: &str) -> String {
    match target.contains('/') {
        true => target.to_owned(),
        false => format!("#/components/schemas/{target}"),
    }
}

/// Writes the mapping's `key` into an object's discriminator property. Only made-up values
/// are named so: an example is left as the document gave it.
fn name_in(value: &mut Value, property: &str, key: &str) {
    if let Value::Object(fields) = value {
        fields.insert(property.to_owned(), key.into());
    }
}

/// What a value counts for against the budget: one per value, and a text for its length.
fn weight(value: &Value) -> usize {
    match value {
        Value::Array(items) => 1 + items.iter().map(weight).sum::<usize>(),
        Value::Object(fields) => {
            1 + fields
                .iter()
                .map(|(name, value)| name.len() / 64 + weight(value))
                .sum::<usize>()
        }
        Value::String(text) => 1 + text.len() / 64,
        _ => 1,
    }
}

/// Adds `more` to `known`: objects field by field, anything else replaced.
fn merge(known: &mut Value, more: Value) {
    match (known, more) {
        (Value::Object(known), Value::Object(more)) => {
            for (name, value) in more {
                match known.get_mut(&name) {
                    Some(present) => merge(present, value),
                    None => {
                        known.insert(name, value);
                    }
                }
            }
        }
        (known, more) => *known = more,
    }
}

/// Whether a sample can be written as a body of this type: anything as JSON, and a text as
/// a text type. An object is not XML or CSV.
fn writable(content_type: &str, value: &Value) -> bool {
    is_json(content_type)
        || media_type(content_type).starts_with("text/") && !value.is_object() && !value.is_array()
}

/// A JSON or text body, with the content type the engine does not set by itself.
fn raw_body(headers: &mut Map<String, Value>, value: Value, content_type: &str) -> Value {
    if is_json(content_type) {
        // `json` sends application/json; a vendor type (+json, a charset) is said.
        if content_type != "application/json" {
            default_header(headers, "Content-Type", content_type);
        }
        json!({"json": value})
    } else {
        default_header(headers, "Content-Type", content_type);
        Value::String(text(&value))
    }
}

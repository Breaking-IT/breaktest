//! Correlation: values a server hands out that later requests send back.
//!
//! A recording replays only if dynamic values such as session tokens, ViewStates, CSRF tokens
//! and authorization codes are taken from the responses of the run instead of being sent as
//! recorded. Two kinds of proposal are made:
//!
//! - **Rules** (`rules/correlation-rules.json`, plus custom rule files in the same format): a
//!   rule finds a value in a response's body or headers with a regular expression or a JSON
//!   path. When a later request sends that value, the source request gets an `extract` and
//!   the value in the later requests becomes the variable. On by default.
//! - **Generic candidates**: values from JSON responses, form fields and redirect URLs that a
//!   later request sends and no earlier request did. Off by default; they are proposals to
//!   review.
//!
//! The work is on [`Exchange`]s (a request as recorded and its response), so HAR import, curl,
//! the recording proxy and JMX import of BreakTest archives share it. Each importer applies the
//! result to its own output with [`Applied`].

use crate::Error;
use bt_plan::pattern::{Pattern, TemplatePart, parse_template};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

/// The rule file that ships with the engine.
pub const BUILTIN_RULES: &str = include_str!("../rules/correlation-rules.json");

/// Values shorter than this are not correlated: they match by accident too often.
pub const MIN_VALUE_LENGTH: usize = 6;

#[derive(Debug, Clone)]
pub enum Find {
    /// A regular expression and the JMeter template that builds the value from its groups.
    Regex {
        pattern: Pattern,
        expression: String,
        template: String,
        parts: Vec<TemplatePart>,
    },
    JsonPath {
        path: serde_json_path::JsonPath,
        expression: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Body,
    Headers,
}

#[derive(Debug, Clone)]
pub struct Rule {
    pub id: String,
    pub name: String,
    pub group: String,
    pub variable: String,
    pub field: Field,
    pub find: Find,
    /// How many matches are looked at; values from the second one on are taken with `which`.
    pub max_matches: usize,
    /// The same search without look-ahead, for the common "tag with this name, take its value"
    /// rules: the backtracking engine is slow on large pages.
    tag: Option<TagFind>,
}

/// `<input …>` or `<meta …>` tags whose `name` matches, and the group of their value attribute.
#[derive(Debug, Clone)]
struct TagFind {
    tag: regex::Regex,
    name: regex::Regex,
    value: regex::Regex,
}

impl TagFind {
    /// Recognises `(?i)<input(?=[^>]{0,600}\sname=["']NAME["'])[^>]{0,600}\svalue=["'](VALUE)["']`.
    fn of(expression: &str, template: &str) -> Option<TagFind> {
        static SHAPE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let shape = SHAPE.get_or_init(|| {
            regex::Regex::new(r#"^\(\?i\)<(input|meta)\(\?=\[\^>\]\{0,600\}\\s(name)=\["'\](.+?)\["'\]\)\[\^>\]\{0,600\}\\s(value|content)=\["'\]\(([^()]+)\)(\["'\])?$"#).expect("pattern")
        });
        if template != "$1$" {
            return None;
        }
        let found = shape.captures(expression)?;
        let close = if found.get(6).is_some() {
            r#"["']"#
        } else {
            ""
        };
        Some(TagFind {
            tag: regex::Regex::new(&format!(r"(?is)<{}\b[^>]*>", &found[1])).ok()?,
            name: regex::Regex::new(&format!(r#"(?i)\s{}=["'](?:{})["']"#, &found[2], &found[3]))
                .ok()?,
            value: regex::Regex::new(&format!(
                r#"(?i)\s{}=["']({}){close}"#,
                &found[4], &found[5]
            ))
            .ok()?,
        })
    }

    fn values(&self, text: &str, out: &mut Vec<String>) {
        for tag in self.tag.find_iter(text).map(|m| m.as_str()) {
            if self.name.is_match(tag)
                && let Some(value) = self.value.captures(tag).and_then(|c| c.get(1))
            {
                out.push(value.as_str().to_owned());
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawRule {
    id: String,
    #[serde(default)]
    name: String,
    variable_name: String,
    #[serde(default = "regex_type")]
    extractor_type: String,
    #[serde(default = "body_field")]
    response_field: String,
    expression: String,
    #[serde(default)]
    template: Option<String>,
    #[serde(default)]
    max_matches: Option<usize>,
    #[serde(default)]
    group: Option<String>,
    /// A rule switched off in a user's or project's rule file is not used.
    #[serde(default = "yes")]
    enabled: bool,
}

fn yes() -> bool {
    true
}

fn regex_type() -> String {
    "REGEX".into()
}
fn body_field() -> String {
    "BODY".into()
}

#[derive(Deserialize)]
struct RawGroup {
    name: String,
    rules: Vec<RawRule>,
}

/// The rules shipped with the engine.
pub fn builtin_rules() -> Vec<Rule> {
    static RULES: std::sync::OnceLock<Vec<Rule>> = std::sync::OnceLock::new();
    RULES
        .get_or_init(|| {
            parse_rules(BUILTIN_RULES).expect("the built-in correlation rules are valid")
        })
        .clone()
}

/// Reads a rule file: `{"groups": [{"name", "rules": [...]}]}` (BreakTest's format), or
/// `{"rules": [...]}`, or a plain list of rules. A rule has `id`, `name`, `variableName`,
/// `extractorType` (`REGEX` or `JSON_PATH`), `responseField` (`BODY` or `HEADERS`),
/// `expression`, and optionally `template` (default `$1$`), `maxMatches` (default 1) and
/// `enabled` (default true; a rule switched off is left out).
pub fn parse_rules(text: &str) -> Result<Vec<Rule>, Error> {
    let root: Value =
        serde_json::from_str(text).map_err(|e| format!("not a correlation rule file: {e}"))?;
    let mut raw: Vec<(String, RawRule)> = Vec::new();
    let rule = |v: &Value| {
        serde_json::from_value::<RawRule>(v.clone())
            .map_err(|e| format!("rule {}: {e}", v["id"].as_str().unwrap_or("?")))
    };
    if let Some(groups) = root.get("groups") {
        let groups: Vec<RawGroup> = serde_json::from_value(groups.clone())
            .map_err(|e| format!("not a correlation rule file: {e}"))?;
        raw.extend(
            groups
                .into_iter()
                .flat_map(|g| g.rules.into_iter().map(move |r| (g.name.clone(), r))),
        );
    } else {
        let list = root
            .get("rules")
            .unwrap_or(&root)
            .as_array()
            .ok_or("not a correlation rule file: expected `groups` or `rules`")?;
        for value in list {
            raw.push(("Custom".into(), rule(value)?));
        }
    }
    let mut rules = Vec::with_capacity(raw.len());
    let mut seen = HashSet::new();
    for (group, r) in raw {
        if !seen.insert(r.id.clone()) {
            return Err(format!("rule `{}` appears twice", r.id).into());
        }
        if !r.enabled {
            continue;
        }
        if !is_variable(&r.variable_name) {
            return Err(format!(
                "rule `{}`: `{}` is not a variable name",
                r.id, r.variable_name
            )
            .into());
        }
        let field = match r.response_field.to_ascii_uppercase().as_str() {
            "BODY" => Field::Body,
            "HEADERS" => Field::Headers,
            other => {
                return Err(format!(
                    "rule `{}`: responseField `{other}` is not BODY or HEADERS",
                    r.id
                )
                .into());
            }
        };
        let find = match r.extractor_type.to_ascii_uppercase().as_str() {
            "REGEX" => {
                let pattern =
                    Pattern::new(&r.expression).map_err(|e| format!("rule `{}`: {e}", r.id))?;
                let template = r.template.clone().unwrap_or_else(|| "$1$".into());
                Find::Regex {
                    parts: parse_template(&template),
                    pattern,
                    expression: r.expression.clone(),
                    template,
                }
            }
            "JSON_PATH" | "JSONPATH" => {
                let path = serde_json_path::JsonPath::parse(&r.expression).map_err(|e| {
                    format!(
                        "rule `{}`: `{}` is not a JSON path: {e}",
                        r.id, r.expression
                    )
                })?;
                Find::JsonPath {
                    path,
                    expression: r.expression.clone(),
                }
            }
            other => {
                return Err(format!(
                    "rule `{}`: extractorType `{other}` is not REGEX or JSON_PATH",
                    r.id
                )
                .into());
            }
        };
        let tag = match &find {
            Find::Regex {
                expression,
                template,
                ..
            } => TagFind::of(expression, template),
            Find::JsonPath { .. } => None,
        };
        rules.push(Rule {
            tag,
            name: if r.name.is_empty() {
                r.id.clone()
            } else {
                r.name
            },
            id: r.id,
            group: r.group.unwrap_or(group),
            variable: r.variable_name,
            field,
            find,
            max_matches: r.max_matches.unwrap_or(1).max(1),
        });
    }
    Ok(rules)
}

/// How many rules search tags without look-ahead (for tests).
pub fn fast_rules(rules: &[Rule]) -> usize {
    rules.iter().filter(|r| r.tag.is_some()).count()
}

/// Rule ids a rule file switches off: its top-level `disabledRules` list (built-in rules the
/// user or project does not want).
pub fn disabled_rules(text: &str) -> Vec<String> {
    let root: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    root["disabledRules"]
        .as_array()
        .map(|ids| {
            ids.iter()
                .filter_map(|id| id.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// The built-in rules followed by those of each file, a later rule replacing one with the same id.
/// A file's `disabledRules` removes those rules from what came before it.
pub fn load_rules(files: &[std::path::PathBuf]) -> Result<Vec<Rule>, Error> {
    let mut rules = builtin_rules();
    for file in files {
        let text = std::fs::read_to_string(file).map_err(crate::error::io("cannot read", file))?;
        let disabled = disabled_rules(&text);
        rules.retain(|r| !disabled.contains(&r.id));
        for rule in parse_rules(&text).map_err(|e| format!("{}: {e}", file.display()))? {
            rules.retain(|r| r.id != rule.id);
            rules.push(rule);
        }
    }
    Ok(rules)
}

/// A rule's variable: an identifier without `$`, so it reads the same in a template.
fn is_variable(name: &str) -> bool {
    bt_plan::ts_syntax::is_identifier(name) && !name.contains('$')
}

/// How a request field holds its text in the importer's output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Context {
    /// Sent as written: a path with its query, a full URL, a header value, a raw body.
    Raw,
    /// Encoded by the engine when sent: a query table, form and multipart fields.
    Decoded,
    /// Inside a JSON body the plan writes as `json`, which the engine serializes when sent.
    Json,
}

/// The template of secret `name` recorded as `kind` for `context`: where the engine encodes the
/// text when it sends it, a secret recorded URL-encoded (or JSON-escaped in a `json` body) is
/// read as it is.
fn secret_template(kind: &str, name: &str, context: Context) -> String {
    let encoding = bt_codegen::secret_encoding(kind);
    let raw = matches!(
        (context, encoding),
        (Context::Decoded, "url") | (Context::Json, "json")
    );
    let kind = if raw { "raw" } else { kind };
    format!("${{{}}}", bt_codegen::secret_variable(kind, name))
}

/// Each token of a secret in `text`: the secret's token base followed by its kind and `__`.
pub fn secret_tokens<'t>(text: &'t str, base: &str) -> Vec<(&'t str, &'t str)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find(base) {
        let start = from + at;
        let rest = &text[start + base.len()..];
        match rest.find("__") {
            Some(end) if !rest[..end].is_empty() => {
                let token = &text[start..start + base.len() + end + 2];
                out.push((token, &rest[..end]));
                from = start + token.len();
            }
            _ => from = start + base.len(),
        }
    }
    out
}

/// One request as recorded, with its response.
#[derive(Debug, Clone, Default)]
pub struct Exchange {
    /// What the request sends: each text with how it is written in the plan.
    pub request: Vec<(Context, String)>,
    pub response_headers: Vec<(String, String)>,
    pub response_body: Option<String>,
    /// Shown in proposals: method and path.
    pub label: String,
}

/// A proposed correlation.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    /// Stable for the same recording and options: the wizard sends it back to switch it.
    pub id: String,
    /// Rule id, or `generic`.
    pub rule: String,
    pub group: String,
    pub name: String,
    /// The variable; may get a `_2` suffix when applied, when another value already uses it.
    pub variable: String,
    pub value: String,
    /// Index of the source in the exchanges.
    pub source: usize,
    pub source_label: String,
    /// Indexes of the requests that send the value, after the source.
    pub targets: Vec<usize>,
    pub target_labels: Vec<String>,
    pub generic: bool,
    /// Whether it is applied unless switched: rules yes, generic candidates no.
    pub enabled: bool,
    /// The extractor, as plan data: `{regex, template?, from?, which?}` or `{jsonpath, which?}`;
    /// null for input data.
    pub extract: Value,
    /// For input data of a browser validation, where the value comes from: `variables`, `data`
    /// or `secret`. Such a proposal replaces the value by its variable and extracts nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<&'static str>,
}

/// Which proposals to apply.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Choice {
    /// Do not apply the rules (no correlation at all unless `include` names some).
    pub no_rules: bool,
    /// Apply every generic candidate.
    pub generic: bool,
    /// Proposal ids to leave out.
    pub skip: Vec<String>,
    /// Proposal ids to apply although they are off by default.
    pub include: Vec<String>,
    /// Custom rule files, read after the built-in rules.
    pub rule_files: Vec<std::path::PathBuf>,
}

impl Choice {
    /// Whether a proposal is applied. A secret always is: its value is not in the recording.
    pub fn applies(&self, proposal: &Proposal) -> bool {
        if proposal.input == Some("secret") {
            return true;
        }
        if self.skip.contains(&proposal.id) {
            return false;
        }
        if self.include.contains(&proposal.id) {
            return true;
        }
        if proposal.input.is_some() {
            proposal.enabled
        } else if proposal.generic {
            self.generic
        } else {
            !self.no_rules
        }
    }
}

/// Whether a response body of this content type can hold correlated values (not media,
/// fonts, style sheets or archives).
pub fn scannable(content_type: &str) -> bool {
    const BINARY: [&str; 10] = [
        "image/",
        "audio/",
        "video/",
        "font/",
        "text/css",
        "application/octet-stream",
        "application/pdf",
        "application/zip",
        "application/font",
        "application/x-font",
    ];
    let lower = content_type.trim().to_ascii_lowercase();
    !BINARY.iter().any(|b| lower.starts_with(b))
}

/// Response headers as one text, `Name: value` per line, as the engine's `from: headers` reads them.
pub fn header_text(headers: &[(String, String)]) -> String {
    headers.iter().map(|(n, v)| format!("{n}: {v}\n")).collect()
}

fn json_values(found: Vec<&Value>, out: &mut Vec<String>) {
    for value in found {
        match value {
            Value::String(s) => out.push(s.clone()),
            Value::Number(n) => out.push(n.to_string()),
            _ => {}
        }
    }
}

/// The values a rule finds in a response, in match order.
fn rule_values(
    rule: &Rule,
    exchange: &Exchange,
    headers: &str,
    json: Option<&Value>,
) -> Vec<String> {
    let text = match rule.field {
        Field::Body => match &exchange.response_body {
            Some(body) => body.as_str(),
            None => return Vec::new(),
        },
        Field::Headers => headers,
    };
    let mut out = Vec::new();
    match &rule.find {
        Find::Regex { .. } if rule.tag.is_some() => {
            rule.tag.as_ref().expect("tag").values(text, &mut out)
        }
        Find::Regex { pattern, parts, .. } => pattern.template_of_each(text, parts, &mut out),
        Find::JsonPath { path, .. } => {
            let parsed;
            let document = match (rule.field, json) {
                (Field::Body, Some(json)) => json,
                _ => {
                    let Ok(value) = serde_json::from_str::<Value>(text) else {
                        return Vec::new();
                    };
                    parsed = value;
                    &parsed
                }
            };
            json_values(path.query(document).all(), &mut out);
        }
    }
    out.truncate(rule.max_matches);
    out
}

/// The values a rule takes from a sample response text: the body, or for a `HEADERS` rule
/// the headers as `Name: value` lines. For trying a rule out before using it.
pub fn sample_values(rule: &Rule, sample: &str) -> Vec<String> {
    let exchange = Exchange {
        response_body: Some(sample.to_owned()),
        ..Default::default()
    };
    let json = if rule.field == Field::Body {
        json_document(&exchange)
    } else {
        None
    };
    rule_values(rule, &exchange, sample, json.as_ref())
}

pub fn unescape_html(value: &str) -> String {
    if !value.contains('&') {
        return value.to_owned();
    }
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let end = after.find(';').filter(|e| *e <= 10);
        let decoded = end.and_then(|e| {
            let entity = &after[..e];
            match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => entity
                    .strip_prefix("#x")
                    .or_else(|| entity.strip_prefix("#X"))
                    .map(|h| u32::from_str_radix(h, 16).ok())
                    .unwrap_or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()))
                    .and_then(char::from_u32),
            }
        });
        match (decoded, end) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &after[e + 1..];
            }
            _ => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The forms in which a request can carry a response value, with the template that rebuilds
/// each from the variable.
fn forms(value: &str, variable: &str, context: Context) -> Vec<(String, String)> {
    let plain = format!("${{{variable}}}");
    let mut out = vec![(value.to_owned(), plain.clone())];
    let mut add = |literal: String, template: String| {
        if literal.len() >= MIN_VALUE_LENGTH.min(value.len())
            && !out.iter().any(|(l, _)| *l == literal)
        {
            out.push((literal, template));
        }
    };
    add(
        crate::percent::decode_form(value),
        format!("${{urlDecode({plain})}}"),
    );
    add(unescape_html(value), format!("${{unescapeHtml({plain})}}"));
    if context != Context::Decoded {
        add(
            crate::curl::form_encode(value),
            format!("${{urlEncode({plain})}}"),
        );
    }
    out
}

/// The literal forms of a value a request part can carry, built once per value: the forms of
/// a decoded part, and those of any other, which add the form-encoded spelling.
struct Literals {
    decoded: Vec<String>,
    encoded: Vec<String>,
}

impl Literals {
    fn new(value: &str) -> Literals {
        let literals = |context| {
            forms(value, "v", context)
                .into_iter()
                .map(|(literal, _)| literal)
                .collect()
        };
        Literals {
            decoded: literals(Context::Decoded),
            encoded: literals(Context::Raw),
        }
    }

    fn sent_by(&self, exchange: &Exchange) -> bool {
        exchange.request.iter().any(|(context, text)| {
            let literals = if *context == Context::Decoded {
                &self.decoded
            } else {
                &self.encoded
            };
            literals
                .iter()
                .any(|literal| text.contains(literal.as_str()))
        })
    }
}

/// Indexes after `source` whose request sends `value`.
fn uses(exchanges: &[Exchange], source: usize, value: &str) -> Vec<usize> {
    let literals = Literals::new(value);
    (source + 1..exchanges.len())
        .filter(|&i| literals.sent_by(&exchanges[i]))
        .collect()
}

fn json_document(exchange: &Exchange) -> Option<Value> {
    let body = exchange.response_body.as_deref()?.trim_start();
    if !body.starts_with(['{', '[']) {
        return None;
    }
    serde_json::from_str(body).ok()
}

fn regex_extract(rule: &Rule, which: usize) -> Value {
    let mut map = serde_json::Map::new();
    if rule.field == Field::Headers {
        map.insert("from".into(), json!("headers"));
    }
    match &rule.find {
        Find::Regex {
            expression,
            template,
            ..
        } => {
            map.insert("regex".into(), json!(expression));
            if template != "$1$" {
                map.insert("template".into(), json!(template));
            }
        }
        Find::JsonPath { expression, .. } => {
            map.insert("jsonpath".into(), json!(expression));
        }
    }
    if which > 1 {
        map.insert("which".into(), json!(which));
    }
    Value::Object(map)
}

fn label_list(exchanges: &[Exchange], targets: &[usize]) -> Vec<String> {
    targets
        .iter()
        .map(|&t| exchanges[t].label.clone())
        .collect()
}

/// Every proposal for these exchanges, in source order: rule matches first, then generic
/// candidates for values no rule found.
pub fn propose(exchanges: &[Exchange], rules: &[Rule]) -> Vec<Proposal> {
    let mut proposals: Vec<Proposal> = Vec::new();
    let mut by_rule: HashSet<String> = HashSet::new();
    let mut generic: Vec<Proposal> = Vec::new();
    let index = TokenIndex::new(exchanges);
    for (source, exchange) in exchanges.iter().enumerate() {
        let headers = header_text(&exchange.response_headers);
        let json = json_document(exchange);
        // One proposal per value of a response, from the first rule that finds it.
        let mut seen = HashSet::new();
        for rule in rules {
            let values = rule_values(rule, exchange, &headers, json.as_ref());
            for (position, value) in values.iter().enumerate() {
                let value = value.trim();
                if value.len() < MIN_VALUE_LENGTH || !seen.insert(value.to_owned()) {
                    continue;
                }
                let targets = uses(exchanges, source, value);
                if targets.is_empty() {
                    continue;
                }
                by_rule.insert(value.to_owned());
                proposals.push(Proposal {
                    id: format!("{}@{source}:{}", rule.id, position + 1),
                    rule: rule.id.clone(),
                    group: rule.group.clone(),
                    name: rule.name.clone(),
                    variable: rule.variable.clone(),
                    value: value.to_owned(),
                    source,
                    source_label: exchange.label.clone(),
                    target_labels: label_list(exchanges, &targets),
                    targets,
                    generic: false,
                    enabled: true,
                    extract: regex_extract(rule, position + 1),
                    input: None,
                });
            }
        }
        generic.extend(generic_candidates(exchanges, &index, source, json.as_ref()));
    }
    // A value a rule already takes is not proposed again.
    let mut taken: HashSet<(usize, String)> = HashSet::new();
    for candidate in generic {
        if by_rule.contains(&candidate.value)
            || !taken.insert((candidate.source, candidate.value.clone()))
        {
            continue;
        }
        proposals.push(candidate);
    }
    proposals.sort_by_key(|p| (p.source, p.generic));
    proposals
}

/// Values that look generated: not a plain word, number below six digits, or a constant.
fn looks_dynamic(value: &str) -> bool {
    let value = value.trim();
    if value.len() < MIN_VALUE_LENGTH || value.len() > 2048 || value.contains(['\n', '\r']) {
        return false;
    }
    if matches!(
        value.to_ascii_lowercase().as_str(),
        "true" | "false" | "null" | "undefined"
    ) {
        return false;
    }
    // Paths of static files are links, not tokens.
    const STATIC: [&str; 12] = [
        ".svg", ".png", ".jpg", ".jpeg", ".gif", ".webp", ".css", ".js", ".woff", ".woff2", ".ico",
        ".html",
    ];
    let lower = value.to_ascii_lowercase();
    if lower.contains('/')
        && STATIC
            .iter()
            .any(|ext| lower.split(['?', '#']).next().unwrap_or("").ends_with(ext))
    {
        return false;
    }
    let digits = value.chars().filter(char::is_ascii_digit).count();
    let letters = value.chars().filter(char::is_ascii_alphabetic).count();
    // Mixed letters and digits, a long number, or a long opaque string.
    (digits > 0 && letters > 0)
        || (digits >= 6 && letters == 0)
        || (value.len() >= 16 && !value.contains(' '))
}

fn variable_from(key: &str) -> String {
    let mut name: String = key
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    name = name.trim_matches('_').to_owned();
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
        name = format!("value_{name}");
    }
    name
}

/// JSON leaves with their RFC 9535 path and the nearest key.
fn json_leaves(value: &Value, path: String, key: &str, out: &mut Vec<(String, String, String)>) {
    if out.len() >= 2000 {
        return;
    }
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                let simple = !k.is_empty()
                    && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && !k.starts_with(|c: char| c.is_ascii_digit());
                let next = if simple {
                    format!("{path}.{k}")
                } else {
                    format!(
                        "{path}[{}]",
                        serde_json::to_string(k)
                            .unwrap_or_default()
                            .replace('"', "'")
                    )
                };
                json_leaves(v, next, k, out);
            }
        }
        Value::Array(items) => {
            for (i, v) in items.iter().enumerate() {
                json_leaves(v, format!("{path}[{i}]"), key, out);
            }
        }
        Value::String(s) => out.push((path, key.to_owned(), s.clone())),
        Value::Number(n) => out.push((path, key.to_owned(), n.to_string())),
        _ => {}
    }
}

fn escape_regex(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Which requests send a token, so generic candidates (thousands of JSON leaves) are looked up
/// instead of searched for.
struct TokenIndex {
    tokens: HashMap<String, Vec<usize>>,
}

const DELIMITERS: &[char] = &[
    '&', '?', '=', '/', ':', '"', '\'', ',', ';', '<', '>', '{', '}', '[', ']', '(', ')', '\\',
    ' ', '\t', '\n', '\r', '#',
];

impl TokenIndex {
    fn new(exchanges: &[Exchange]) -> TokenIndex {
        let mut tokens: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, exchange) in exchanges.iter().enumerate() {
            for (_, text) in &exchange.request {
                for form in [
                    text.clone(),
                    crate::percent::decode_form(text),
                    unescape_html(text),
                ] {
                    for token in form
                        .split(DELIMITERS)
                        .filter(|t| t.len() >= MIN_VALUE_LENGTH)
                    {
                        let list = tokens.entry(token.to_owned()).or_default();
                        if list.last() != Some(&i) {
                            list.push(i);
                        }
                    }
                }
            }
        }
        TokenIndex { tokens }
    }

    /// Exchanges that send `value`: by lookup for a single token, by search otherwise.
    fn senders(&self, exchanges: &[Exchange], value: &str) -> Vec<usize> {
        if value.contains(DELIMITERS) {
            let literals = Literals::new(value);
            return (0..exchanges.len())
                .filter(|&i| literals.sent_by(&exchanges[i]))
                .collect();
        }
        self.tokens.get(value).cloned().unwrap_or_default()
    }
}

fn generic_candidates(
    exchanges: &[Exchange],
    index: &TokenIndex,
    source: usize,
    json: Option<&Value>,
) -> Vec<Proposal> {
    let exchange = &exchanges[source];
    let mut out = Vec::new();
    let push = |kind: &str,
                key: &str,
                place: &str,
                value: String,
                extract: Value,
                out: &mut Vec<Proposal>| {
        if !looks_dynamic(&value) {
            return;
        }
        let senders = index.senders(exchanges, &value);
        // A value the browser sent before (or in this very request) did not come from this response.
        if senders.first().is_none_or(|first| *first <= source) {
            return;
        }
        let targets = senders;
        out.push(Proposal {
            id: format!("generic-{}:{place}@{source}", kind.replace(' ', "-")),
            rule: "generic".into(),
            group: "Generic".into(),
            name: format!("{kind} `{key}`"),
            variable: variable_from(key.rsplit(['.', '[']).next().unwrap_or(key)),
            value,
            source,
            source_label: exchange.label.clone(),
            target_labels: label_list(exchanges, &targets),
            targets,
            generic: true,
            enabled: false,
            extract,
            input: None,
        });
    };
    if let Some(json) = json {
        let mut leaves = Vec::new();
        json_leaves(json, "$".into(), "value", &mut leaves);
        for (path, key, value) in leaves {
            push(
                "JSON",
                &key,
                &path,
                value,
                json!({"jsonpath": path}),
                &mut out,
            );
        }
    }
    if let Some(body) = &exchange.response_body {
        // Form fields: <input name=… value=…>.
        static INPUT: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let input = INPUT
            .get_or_init(|| regex::Regex::new(r#"(?is)<input\b[^>]{0,800}>"#).expect("pattern"));
        static ATTRIBUTES: std::sync::OnceLock<(regex::Regex, regex::Regex)> =
            std::sync::OnceLock::new();
        let (name_attribute, value_attribute) = ATTRIBUTES.get_or_init(|| {
            let attribute = |name: &str| {
                regex::Regex::new(&format!(r#"(?i)\s{name}\s*=\s*(?:"([^"]*)"|'([^']*)')"#))
                    .expect("pattern")
            };
            (attribute("name"), attribute("value"))
        });
        let attribute = |tag: &str, name: &str| -> Option<String> {
            let re = if name == "name" {
                name_attribute
            } else {
                value_attribute
            };
            re.captures(tag)
                .and_then(|c| c.get(1).or(c.get(2)))
                .map(|m| m.as_str().to_owned())
        };
        let mut counts: HashMap<String, usize> = HashMap::new();
        for tag in input.find_iter(body).map(|m| m.as_str()) {
            let (Some(name), Some(value)) = (attribute(tag, "name"), attribute(tag, "value"))
            else {
                continue;
            };
            let n = counts.entry(name.clone()).or_default();
            *n += 1;
            let mut extract = json!({"regex": format!(r#"(?i)<input(?=[^>]{{0,600}}\sname=["']{}["'])[^>]{{0,600}}\svalue=["']([^"']+)["']"#, escape_regex(&name))});
            if *n > 1 {
                extract["which"] = json!(*n);
            }
            push(
                "form field",
                &name,
                &format!("{name}#{n}"),
                unescape_html(&value),
                extract,
                &mut out,
            );
        }
    }
    // Query parameters of a redirect.
    if let Some((_, location)) = exchange
        .response_headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case("location"))
        && let Some((_, query)) = location.split_once('?')
    {
        for pair in query.split(['&', '#']) {
            let Some((key, value)) = pair.split_once('=') else {
                continue;
            };
            let extract = json!({"from": "headers", "regex": format!(r"(?im)^location:[^\r\n]*[?&]{}=([^&\s#]+)", escape_regex(key))});
            push(
                "redirect parameter",
                key,
                key,
                value.to_owned(),
                extract,
                &mut out,
            );
        }
    }
    // Custom response headers that carry tokens.
    for (name, value) in &exchange.response_headers {
        let lower = name.to_ascii_lowercase();
        if lower.starts_with("x-")
            && ["token", "csrf", "xsrf", "session", "nonce", "id"]
                .iter()
                .any(|w| lower.contains(w))
        {
            push(
                "response header",
                name,
                name,
                value.clone(),
                json!({"header": name}),
                &mut out,
            );
        }
    }
    out
}

/// A correlation as applied: its final variable and where it acts.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedCorrelation {
    pub id: String,
    pub name: String,
    pub variable: String,
    pub source: usize,
    pub targets: Vec<usize>,
}

/// What an importer does to its output.
#[derive(Debug, Clone, Default)]
pub struct Applied {
    /// Extractors to add to a source request: variable and extractor.
    pub extracts: BTreeMap<usize, Vec<(String, Value)>>,
    /// Values to replace in a target request, as (value, variable), longest first.
    pub replacements: BTreeMap<usize, Vec<(String, String)>>,
    pub correlations: Vec<AppliedCorrelation>,
    /// Input data to replace in a target request, as (value, template, exact): an exact value
    /// (a secret's token) wherever it occurs, any other only where no letter or digit is right
    /// before or after it.
    pub inputs: BTreeMap<usize, Vec<(String, String, bool)>>,
}

impl Applied {
    /// `text`, as written in the plan (with `$${` for a literal `${`), with correlated values
    /// and input data replaced by their variables, the longest value first and never inside
    /// a variable put in before. Input data wins over a correlation of the same length. A header
    /// value that is base64 of text (`Basic` credentials, or all of it) is replaced inside.
    pub fn substitute(&self, target: usize, text: &str, context: Context) -> String {
        if context == Context::Raw
            && let Some(encoded) = self.base64(target, text)
        {
            return encoded;
        }
        let mut all: Vec<(String, String, bool)> = Vec::new();
        for (value, template, exact) in self.inputs.get(&target).into_iter().flatten() {
            // A secret's token base: each token of it in the text, encoded as its kind says.
            if let Some(name) = template
                .strip_prefix("${")
                .and_then(|t| t.strip_suffix('}'))
                .and_then(|t| t.strip_prefix(bt_codegen::SECRET_PREFIX))
                .filter(|_| *exact)
            {
                for (token, kind) in secret_tokens(text, value) {
                    all.push((
                        token.to_owned(),
                        secret_template(kind, name, context),
                        false,
                    ));
                }
                continue;
            }
            all.push((value.replace("${", "$${"), template.clone(), !exact));
        }
        for (value, variable) in self.replacements.get(&target).into_iter().flatten() {
            all.extend(
                forms(value, variable, context)
                    .into_iter()
                    .map(|(literal, template)| (literal.replace("${", "$${"), template, false)),
            );
        }
        if all.is_empty() {
            return text.to_owned();
        }
        all.sort_by_key(|(literal, _, _)| std::cmp::Reverse(literal.len()));
        // Pieces of the text, and whether each is a variable put in.
        let mut pieces = vec![(text.to_owned(), false)];
        for (literal, template, whole) in &all {
            if literal.is_empty() {
                continue;
            }
            let mut next = Vec::with_capacity(pieces.len());
            for (piece, put) in pieces {
                if put || !piece.contains(literal.as_str()) {
                    next.push((piece, put));
                    continue;
                }
                let mut rest = piece.as_str();
                let mut kept = String::new();
                while let Some(at) = rest.find(literal.as_str()) {
                    let before = rest[..at]
                        .chars()
                        .last()
                        .or_else(|| kept.chars().last())
                        .or_else(|| {
                            next.last()
                                .and_then(|(p, _): &(String, bool)| p.chars().last())
                        });
                    let after = rest[at + literal.len()..].chars().next();
                    let alone = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
                    if *whole && !(alone(before) && alone(after)) {
                        kept.push_str(&rest[..at + literal.len()]);
                    } else {
                        kept.push_str(&rest[..at]);
                        if !kept.is_empty() {
                            next.push((std::mem::take(&mut kept), false));
                        }
                        next.push((template.clone(), true));
                    }
                    rest = &rest[at + literal.len()..];
                }
                kept.push_str(rest);
                if !kept.is_empty() {
                    next.push((kept, false));
                }
            }
            pieces = next;
        }
        pieces.into_iter().map(|(piece, _)| piece).collect()
    }

    /// A header value that is base64 of text, `Basic` credentials or all of it, with the input
    /// data replaced inside: `${base64('...')}` after the scheme, the text a quoted argument so
    /// that no character of it ends the call.
    fn base64(&self, target: usize, text: &str) -> Option<String> {
        let inputs = self.inputs.get(&target)?;
        let (scheme, decoded) = match basic_header(text) {
            Some((scheme, credentials)) => (scheme, credentials),
            None => ("", base64_text(text)?),
        };
        let inner = Applied {
            inputs: BTreeMap::from([(0, inputs.clone())]),
            ..Default::default()
        };
        let escaped = decoded.replace("${", "$${");
        let replaced = inner.substitute(0, &escaped, Context::Decoded);
        (replaced != escaped).then(|| {
            format!(
                "{scheme}${{base64({})}}",
                bt_plan::template::quote_argument(&replaced)
            )
        })
    }

    /// Source of each target's correlations, for keeping a source and its target out of one parallel group.
    pub fn sources_of(&self, target: usize) -> Vec<usize> {
        self.correlations
            .iter()
            .filter(|c| c.targets.contains(&target))
            .map(|c| c.source)
            .collect()
    }
}

/// Turns the chosen proposals into extractors and replacements. A value used by a request is
/// taken from the nearest source before it; variable names stay those of the rules unless two
/// different values would be in one variable at once, then a `_2`, `_3`… suffix is added.
pub fn apply(proposals: &[Proposal], choice: &Choice) -> Applied {
    let chosen: Vec<&Proposal> = proposals
        .iter()
        .filter(|p| p.input.is_none() && choice.applies(p))
        .collect();
    // Nearest source per (target, value).
    let mut nearest: HashMap<(usize, &str), usize> = HashMap::new();
    for (index, proposal) in chosen.iter().enumerate() {
        for &target in &proposal.targets {
            let entry = nearest
                .entry((target, proposal.value.as_str()))
                .or_insert(index);
            if chosen[*entry].source < proposal.source {
                *entry = index;
            }
        }
    }
    let mut applied = Applied::default();
    // name -> (value, last use) of correlations already given that name.
    let mut names: HashMap<String, Vec<(String, usize, usize)>> = HashMap::new();
    for (index, proposal) in chosen.iter().enumerate() {
        let targets: Vec<usize> = proposal
            .targets
            .iter()
            .copied()
            .filter(|t| nearest.get(&(*t, proposal.value.as_str())) == Some(&index))
            .collect();
        let Some(&last) = targets.last() else {
            continue;
        };
        let mut variable = proposal.variable.clone();
        let mut n = 1;
        loop {
            let free = names.get(&variable).is_none_or(|used| {
                used.iter().all(|(value, source, last_use)| {
                    *value == proposal.value || *last_use <= proposal.source || last < *source
                })
            });
            if free {
                break;
            }
            n += 1;
            variable = format!("{}_{n}", proposal.variable);
        }
        names.entry(variable.clone()).or_default().push((
            proposal.value.clone(),
            proposal.source,
            last,
        ));
        let list = applied.extracts.entry(proposal.source).or_default();
        if !list.iter().any(|(v, _)| *v == variable) {
            list.push((variable.clone(), proposal.extract.clone()));
        }
        for &target in &targets {
            applied
                .replacements
                .entry(target)
                .or_default()
                .push((proposal.value.clone(), variable.clone()));
        }
        applied.correlations.push(AppliedCorrelation {
            id: proposal.id.clone(),
            name: proposal.name.clone(),
            variable,
            source: proposal.source,
            targets,
        });
    }
    for list in applied.replacements.values_mut() {
        list.sort_by_key(|(value, _)| std::cmp::Reverse(value.len()));
    }
    applied
}

/// A `Basic` authorization value: its scheme as written (with the space after it) and the
/// credentials, `user:password`. The scheme is matched in any case.
pub fn basic_header(value: &str) -> Option<(&str, String)> {
    let head = value.get(..5).filter(|s| s.eq_ignore_ascii_case("basic"))?;
    let after = &value[head.len()..];
    if !after.starts_with(char::is_whitespace) {
        return None;
    }
    let encoded = after.trim_start();
    let scheme = &value[..value.len() - encoded.len()];
    Some((scheme, basic_credentials(encoded)?))
}

/// The text a header value is base64 of, when all of it is (at least 8 characters).
pub fn base64_text(value: &str) -> Option<String> {
    if value.len() < 8
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
    {
        return None;
    }
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(value)
        .ok()?;
    String::from_utf8(bytes).ok()
}

/// The text of `Basic` credentials (`user:password`), when they are base64 of UTF-8.
pub fn basic_credentials(encoded: &str) -> Option<String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .ok()?;
    String::from_utf8(bytes).ok().filter(|t| t.contains(':'))
}

/// The user's rule file. `BT_CORRELATION_RULES` points elsewhere (for tests and shared setups).
pub fn user_file() -> std::path::PathBuf {
    if let Some(path) = std::env::var_os("BT_CORRELATION_RULES") {
        return std::path::PathBuf::from(path);
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    home.join(".bt").join("correlation-rules.json")
}

/// The rule file of the project in `root` (its folder).
pub fn project_file(root: &std::path::Path) -> std::path::PathBuf {
    root.join("correlation-rules.json")
}

pub fn default_rule_files(root: &std::path::Path) -> Vec<std::path::PathBuf> {
    [user_file(), project_file(root)]
        .into_iter()
        .filter(|p| p.is_file())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tag_fast_path_finds_what_the_rule_expression_finds() {
        let html = r#"<html><head><meta name="csrf-token" content="meta-token-123456"><meta content="x" name="_csrf"></head>
            <form><INPUT type="hidden" name="__VIEWSTATE" id="__VIEWSTATE" value="/wEPDw+abc==" />
            <input value="first-777777" name='csrf_token'><input name="csrf_token" value="second-888888">
            <input type="hidden" name="javax.faces.ClientWindow" value="cw-123456">
            <input type="hidden" name="jakarta.faces.ClientWindow" value="cw-654321">
            <input type="hidden" name="lt" value="LT-1-abcdef"><input name="lt" value="nope-123456">
            <input name="__VIEWSTATEGENERATOR" value=""></form></html>"#;
        let rules = builtin_rules();
        let mut checked = 0;
        for rule in rules.iter().filter(|r| r.tag.is_some()) {
            let Find::Regex { pattern, parts, .. } = &rule.find else {
                unreachable!()
            };
            let (mut slow, mut fast) = (Vec::new(), Vec::new());
            pattern.template_of_each(html, parts, &mut slow);
            rule.tag.as_ref().unwrap().values(html, &mut fast);
            assert_eq!(fast, slow, "{}", rule.id);
            checked += usize::from(!slow.is_empty());
        }
        assert!(checked >= 6, "{checked}");
    }
}

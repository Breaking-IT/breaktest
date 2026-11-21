//! Taking values out of a response.

use super::*;

/// Older spelling of `from`: `body` or `responseHeaders`.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ExtractInput {
    Body,
    ResponseHeaders,
}

/// The text an extractor reads, or an assertion tests.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Input {
    /// `body`, `headers` (response headers), `status`, `url` (after redirects) or
    /// `requestHeaders` (the request head as sent, cookies included).
    Named(InputName),
    /// The value of a variable, for example `{ variable: "page" }`.
    Variable(VariableInput),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum InputName {
    /// The response body (the default).
    Body,
    /// The response headers, one `Name: value` per line.
    Headers,
    /// The status code, as text.
    Status,
    /// The URL that answered, after redirects.
    Url,
    /// The request as sent: request line and headers, cookies included.
    RequestHeaders,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VariableInput {
    /// Name of the variable.
    pub variable: String,
}

impl Input {
    /// How messages name this input.
    pub fn describe(&self) -> String {
        match self {
            Input::Named(InputName::Body) => "the body".into(),
            Input::Named(InputName::Headers) => "the response headers".into(),
            Input::Named(InputName::Status) => "the status".into(),
            Input::Named(InputName::Url) => "the URL".into(),
            Input::Named(InputName::RequestHeaders) => "the request headers".into(),
            Input::Variable(v) => format!("variable `{}`", v.variable),
        }
    }
}

/// Variable names written besides the extractor's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Compat {
    /// With `which: all`, also write JMeter's `name_1`, `name_2`, … and `name_matchNr`.
    JmeterNames,
}

/// Where a value comes from. Give one of `regex`, `jsonpath`, `header`, `css`, `xpath`,
/// `boundary`; or only `from`, to take that whole text. Extractors of a request run in the
/// order written, so a later one can read what an earlier one set.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Extract {
    /// The text to search: `body` (default), `headers`, `status`, `url`, `requestHeaders`, or
    /// `{ variable: "name" }`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Input>,
    /// Older spelling of `from` (`responseHeaders` is `from: headers`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ExtractInput>,
    /// Regular expression; Perl and Java syntax (look-around, literal `{`) is accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regex: Option<String>,
    /// JSONPath expression selecting a value from the input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jsonpath: Option<String>,
    /// Name of a response header (of a sent header with `from: requestHeaders`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    /// CSS selector. Use group to read an attribute.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub css: Option<String>,
    /// XPath 1.0, plus `*:name` for any namespace and the XPath 2 functions `lower-case`,
    /// `upper-case`, `ends-with`, `matches`, `replace`, `string-join`, `exists`, `empty`, `abs`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xpath: Option<String>,
    /// Prefixes for `xpath`, as `prefix: namespace URI`. Without them, the document's own
    /// prefixes work and elements in a default namespace match by plain name.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub namespaces: Map<String>,
    /// With `xpath`: take the matched node as XML, not its text.
    #[serde(default, skip_serializing_if = "is_false")]
    pub fragment: bool,
    /// Extract text between the left and right delimiters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundary: Option<Boundary>,
    /// Capture group for `regex` (default 1), attribute name for `css`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<Scalar>,
    /// With `regex`: the value built from the groups of a match, JMeter style: `$1$,$2$` is
    /// group 1, a comma and group 2. Instead of `group`. JMeter: Regular Expression Extractor
    /// template.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// Which match to take: `first` (default), `random`, `all` (an array in match order),
    /// or a number starting at 1. `match` is the older spelling.
    #[serde(
        default,
        rename = "which",
        alias = "match",
        skip_serializing_if = "Option::is_none"
    )]
    pub which: Option<Scalar>,
    /// Whether finding nothing fails the request. Default: true, unless `default` is given.
    /// `false` leaves the variable as it was, as JMeter does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required: Option<bool>,
    /// Value when nothing matches; may be empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    /// `jmeterNames`: with `which: all`, also write `name_1` … `name_<n>` and `name_matchNr`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compat: Option<Compat>,
}

impl Extract {
    /// The input as `from`, whichever way it was written.
    pub fn input(&self) -> Input {
        match (&self.from, self.source) {
            (Some(from), _) => from.clone(),
            (None, Some(ExtractInput::ResponseHeaders)) => Input::Named(InputName::Headers),
            (None, _) => Input::Named(InputName::Body),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Boundary {
    /// Text immediately before the match.
    pub left: String,
    /// Text immediately after the match.
    pub right: String,
}

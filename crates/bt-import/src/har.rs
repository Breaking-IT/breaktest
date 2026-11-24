//! Turns a HAR recording into a plan.
//!
//! The rules follow BreakTest's HAR import: requests are filtered by host, grouped into
//! transactions (the recorder's own markers when the HAR has them, otherwise a new transaction
//! after an idle gap), requests that overlapped in time become a parallel step, headers every
//! request shares move to shared header sets, and the pause between transactions is kept in
//! the chosen form. Correlation rules (`correlate`) turn values a response hands out into
//! extractors and variables.

mod correlation;
mod headers;
mod options;
mod parse;
mod plan;
mod preflight;
mod request;
mod streams;

use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub use correlation::proposals;
pub use options::{
    Delay, Options, ThinkVariables, Uploads, check_think_variables, duration_text,
    think_variable_names,
};
pub(crate) use parse::base64_decode;
pub use parse::{from_root, host_of, parse, root};
pub use plan::convert;

#[derive(Debug, Clone)]
pub struct Param {
    /// Original local upload path when parsed from curl.
    pub source_file: Option<String>,
    pub name: String,
    pub value: String,
    pub file_name: Option<String>,
    pub content_type: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Post {
    pub mime: String,
    pub text: Option<String>,
    pub base64_encoded: bool,
    pub params: Vec<Param>,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub index: usize,
    /// HAR index of the OPTIONS exchange replayed with this request.
    pub preflight: Option<usize>,
    pub start_ms: f64,
    pub end_ms: f64,
    pub method: String,
    pub url: String,
    pub host: String,
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub post: Option<Post>,
    pub redirect: String,
    pub from_cache: bool,
    pub has_server_ip: bool,
    pub has_timing: bool,
    pub transaction_id: String,
    pub transaction_name: String,
    /// Streaming exchanges need protocol-specific replay.
    pub streaming: bool,
    pub websocket: Option<std::sync::Arc<Vec<Value>>>,
    pub websocket_truncated: bool,
    pub sse: Option<std::sync::Arc<Vec<Value>>>,
    pub sse_truncated: bool,
    /// Response headers as recorded, for correlation.
    pub response_headers: Vec<(String, String)>,
    /// Response body as text, when the recording has it and it is not binary.
    pub response_body: Option<String>,
    pub response_mime: String,
    /// The browser's kind of request (`document`, `fetch`, `image`, …), lowercase; empty when
    /// the recording does not say.
    pub resource_type: String,
}

#[derive(Clone, Default)]
pub struct Har {
    pub entries: Vec<Entry>,
    /// Connection settings that come with the requests (from a curl command; empty for a HAR).
    pub connection: Connection,
}

/// Connection settings, written under the profile's `http`.
#[derive(Debug, Clone, Default)]
pub struct Connection {
    pub follow_redirects: bool,
    /// Send `Cookie` headers as given instead of leaving cookies to the cookie manager.
    pub keep_cookie_headers: bool,
    pub connect_timeout_ms: Option<u64>,
    pub response_timeout_ms: Option<u64>,
    /// `1.1`, `2` or `3`.
    pub version: Option<String>,
    pub proxy: Option<ProxySetting>,
    /// Host name to fixed address.
    pub hosts: Vec<(String, String)>,
    pub auth: Vec<AuthSetting>,
    /// Certificate and key file (PEM).
    pub client_certificate: Option<(String, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct ProxySetting {
    pub url: String,
    pub username: Option<String>,
    pub password: Option<String>,
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct AuthSetting {
    pub url: String,
    pub username: String,
    pub password: String,
    pub digest: bool,
}

/// The last two labels of a host name: `api.example.com` is in `example.com`.
fn base_domain(host: &str) -> String {
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() <= 2 {
        host.to_owned()
    } else {
        labels[labels.len() - 2..].join(".")
    }
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Analysis {
    pub requests: usize,
    /// Host names with their number of requests, sorted by domain and then by name.
    pub hosts: Vec<(String, usize)>,
    /// HTTP origins in recording order, paired with their selectable hostname.
    pub origins: Vec<(String, String)>,
    /// File names of uploads found in the recording.
    pub uploads: Vec<String>,
    /// Whether the recording carries the recorder's own transaction markers.
    pub explicit_transactions: bool,
}

pub fn analyze(har: &Har) -> Analysis {
    let mut counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut origins = Vec::new();
    let mut seen = BTreeSet::new();
    // Parsing sorts requests by timestamp for replay. Use HAR file order for the picker.
    let mut entries: Vec<_> = har.entries.iter().collect();
    entries.sort_unstable_by_key(|entry| entry.index);
    for entry in entries {
        let origin = http_origin(split_url(&entry.url).0);
        if (origin.starts_with("https://") || origin.starts_with("http://"))
            && !origin.contains('@')
            && seen.insert(origin.clone())
        {
            origins.push((entry.host.clone(), origin.into_owned()));
        }
        *counts
            .entry((base_domain(&entry.host), entry.host.clone()))
            .or_default() += 1;
    }
    let uploads = har
        .entries
        .iter()
        .flat_map(|e| e.post.iter())
        .flat_map(|p| p.params.iter())
        .filter_map(|p| p.file_name.clone())
        .filter(|n| !n.is_empty())
        .collect();
    Analysis {
        requests: har.entries.len(),
        origins,
        hosts: counts.into_iter().map(|((_, host), n)| (host, n)).collect(),
        uploads,
        explicit_transactions: har
            .entries
            .iter()
            .any(|e| !e.transaction_id.trim().is_empty()),
    }
}

pub struct Converted {
    /// The plan, as data: what the TypeScript printer writes as a project.
    pub plan: Value,
    /// Files to write next to the plan: relative path and contents.
    pub files: Vec<(String, Vec<u8>)>,
    /// What was left out or needs attention.
    pub notes: Vec<String>,
    pub requests: usize,
    pub transactions: usize,
    /// The correlations applied, with their variables.
    pub correlations: Vec<crate::correlate::AppliedCorrelation>,
    /// The `id` written on each request, with the index of its entry in the recording.
    pub recorded: Vec<(String, usize)>,
    /// The profile variables the plan defines for the think time (name and duration), in the
    /// default profile; empty unless `Options::think_variables` is set and a pause is written.
    pub variables: Vec<(String, String)>,
}

fn http_origin(origin: &str) -> std::borrow::Cow<'_, str> {
    if let Some(suffix) = origin.strip_prefix("wss://") {
        return format!("https://{suffix}").into();
    }
    if let Some(suffix) = origin.strip_prefix("ws://") {
        return format!("http://{suffix}").into();
    }
    origin.into()
}

const DROPPED_HEADERS: [&str; 3] = ["content-length", "cookie", "host"];

fn exportable(name: &str) -> bool {
    !name.starts_with(':') && !DROPPED_HEADERS.contains(&name.to_ascii_lowercase().as_str())
}

/// `exportable`, except that a curl command's `Cookie` header is sent as given.
fn exportable_in(name: &str, connection: &Connection) -> bool {
    exportable(name) || (connection.keep_cookie_headers && name.eq_ignore_ascii_case("cookie"))
}

fn is_multipart(value: &str) -> bool {
    value.to_ascii_lowercase().starts_with("multipart/")
}

fn is_form(mime: &str) -> bool {
    mime.to_ascii_lowercase()
        .starts_with("application/x-www-form-urlencoded")
}

/// Recorded text as plan text: `${` is escaped as `$${`, so it is not read as a variable.
fn escape(value: &str) -> String {
    value.replace("${", "$${")
}

/// Recorded text as a plan value; see [`escape`].
fn literal(value: &str) -> Value {
    Value::String(escape(value))
}

/// Recorded names and values as a plan table, both escaped; a name given twice keeps its
/// first place and its last value.
fn literals(pairs: &[(String, String)]) -> Value {
    let mut map = Map::new();
    for (name, value) in pairs {
        map.insert(escape(name), literal(value));
    }
    Value::Object(map)
}

/// Scheme, host and port of a URL, and what follows.
fn split_url(url: &str) -> (&str, &str) {
    let after = url.find("://").map(|i| i + 3).unwrap_or(0);
    let end = url[after..]
        .find(['/', '?', '#'])
        .map(|i| after + i)
        .unwrap_or(url.len());
    (
        &url[..end],
        if end == url.len() { "/" } else { &url[end..] },
    )
}

/// The requests an import keeps, in order, with notes on what it leaves out.
fn kept<'a>(har: &'a Har, options: &Options) -> (Vec<&'a Entry>, Vec<String>) {
    let mut notes = Vec::new();
    let selected = |entry: &Entry| {
        options
            .hosts
            .as_ref()
            .is_none_or(|hosts| hosts.iter().any(|h| h == &entry.host))
    };
    let mut cached = 0;
    let mut streaming = 0;
    let kept: Vec<&Entry> = har
        .entries
        .iter()
        .filter(|e| selected(e))
        .filter(|e| {
            if e.websocket.is_some() || e.sse.is_some() {
                return true;
            }
            if e.streaming {
                streaming += 1;
                return false;
            }
            // Served from the browser cache, or never actually sent.
            let skip = e.from_cache || (!e.has_server_ip && !e.has_timing);
            cached += usize::from(skip);
            !skip
        })
        .collect();
    if cached > 0 {
        notes.push(format!("{cached} request(s) were answered from the browser cache or never sent, and are left out"));
    }
    if streaming > 0 {
        notes.push(format!(
            "{streaming} unsupported streaming exchange(s) are left out"
        ));
    }
    (kept, notes)
}

/// Use the same replay timeline for correlation previews and conversion. Raw HAR indices
/// stay intact for the recording store and the import wizard.
fn for_replay<'a>(har: &'a Har, options: &Options) -> std::borrow::Cow<'a, Har> {
    let probes: BTreeSet<_> = har.entries.iter().filter_map(|e| e.preflight).collect();
    if probes.is_empty() && options.include_sec_headers {
        return std::borrow::Cow::Borrowed(har);
    }
    let intervals: BTreeMap<_, _> = har
        .entries
        .iter()
        .filter(|e| probes.contains(&e.index))
        .map(|e| (e.index, (e.start_ms, e.end_ms)))
        .collect();
    let mut entries: Vec<_> = har
        .entries
        .iter()
        .filter(|e| options.separate_preflights || !probes.contains(&e.index))
        .cloned()
        .collect();
    for entry in &mut entries {
        if let Some(interval) = entry.preflight.and_then(|index| intervals.get(&index)) {
            entry.start_ms = if options.separate_preflights {
                entry.start_ms.max(interval.1)
            } else {
                entry.start_ms.min(interval.0)
            };
            entry.end_ms = entry.end_ms.max(interval.1);
        }
        if !options.include_sec_headers {
            entry.headers.retain(|(name, _)| {
                let name = name.to_ascii_lowercase();
                !name.starts_with("sec-")
                    || (entry.websocket.is_some() && name.starts_with("sec-websocket-"))
            });
        }
    }
    if !probes.is_empty() {
        entries.sort_by(|a, b| {
            a.start_ms
                .total_cmp(&b.start_ms)
                .then_with(|| a.preflight.is_some().cmp(&b.preflight.is_some()))
        });
    }
    std::borrow::Cow::Owned(Har {
        entries,
        connection: har.connection.clone(),
    })
}

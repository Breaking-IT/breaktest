//! Turns a HAR recording into a plan.
//!
//! The rules follow BreakTest's HAR import: requests are filtered by host, grouped into
//! transactions (the recorder's own markers when the HAR has them, otherwise a new transaction
//! after an idle gap), requests that overlapped in time become a parallel step, headers every
//! request shares move to shared header sets, and the pause between transactions is kept in
//! the chosen form. Correlation rules (`correlate`) turn values a response hands out into
//! extractors and variables.

use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug, Clone)]
pub struct Param {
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

#[derive(Default)]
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

fn text(value: &Value) -> String {
    value.as_str().unwrap_or("").to_owned()
}

/// Milliseconds since the epoch from an ISO 8601 time such as `2026-11-10T09:15:02.123+01:00`.
fn timestamp_ms(iso: &str) -> Option<f64> {
    let (date, rest) = iso.split_once('T')?;
    let mut ymd = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, d) = (ymd.next()??, ymd.next()??, ymd.next()??);
    let zone_at = rest
        .find(['Z', '+'])
        .or_else(|| rest.rfind('-').filter(|i| *i > 5))
        .unwrap_or(rest.len());
    let (clock, zone) = rest.split_at(zone_at);
    let mut hms = clock.split(':');
    let hours: f64 = hms.next()?.parse().ok()?;
    let minutes: f64 = hms.next()?.parse().ok()?;
    let seconds: f64 = hms.next().unwrap_or("0").parse().ok()?;
    let offset_minutes = match zone.chars().next() {
        Some(sign @ ('+' | '-')) => {
            let digits: String = zone[1..].chars().filter(char::is_ascii_digit).collect();
            let value = digits
                .get(..2)
                .and_then(|h| h.parse::<f64>().ok())
                .unwrap_or(0.0)
                * 60.0
                + digits
                    .get(2..4)
                    .and_then(|m| m.parse::<f64>().ok())
                    .unwrap_or(0.0);
            if sign == '-' { -value } else { value }
        }
        _ => 0.0,
    };
    // Days since 1970-01-01 (civil-from-days, Howard Hinnant).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(
        days as f64 * 86_400_000.0 + (hours * 3600.0 + minutes * 60.0 + seconds) * 1000.0
            - offset_minutes * 60_000.0,
    )
}

pub fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    if host.starts_with('[') {
        host.split(']')
            .next()
            .map(|h| format!("{h}]"))
            .unwrap_or_default()
    } else {
        host.split(':').next().unwrap_or("").to_owned()
    }
}

pub fn parse(json: &str) -> Result<Har, String> {
    from_root(&root(json)?)
}

/// The HAR file as JSON: what [`from_root`] reads and the store of recordings is made from.
pub fn root(json: &str) -> Result<Value, String> {
    serde_json::from_str(json).map_err(|e| format!("not a HAR file: {e}"))
}

pub fn from_root(root: &Value) -> Result<Har, String> {
    let list = root["log"]["entries"]
        .as_array()
        .ok_or("not a HAR file: it has no log.entries")?;
    let mut entries = Vec::with_capacity(list.len());
    for (index, node) in list.iter().enumerate() {
        let request = &node["request"];
        let response = &node["response"];
        let url = text(&request["url"]);
        if url.is_empty() {
            continue;
        }
        let start_ms =
            timestamp_ms(node["startedDateTime"].as_str().unwrap_or("")).unwrap_or(index as f64);
        let duration = node["time"].as_f64().unwrap_or(0.0).max(0.0);
        let timings = &node["timings"];
        let has_timing = duration > 0.0
            || ["send", "wait", "receive"]
                .iter()
                .any(|k| timings[*k].as_f64().unwrap_or(0.0) > 0.0);
        let recorder = &node["_breaktest"];
        let pick = |a: &Value, b: &Value| if a.is_string() { text(a) } else { text(b) };
        let resource = node["_resourceType"]
            .as_str()
            .unwrap_or("")
            .to_ascii_lowercase();
        let post = request
            .get("postData")
            .filter(|p| p.is_object())
            .map(|p| Post {
                mime: text(&p["mimeType"]),
                text: p["text"].as_str().map(str::to_owned),
                base64_encoded: p["_encoding"] == "base64",
                params: p["params"]
                    .as_array()
                    .map(|params| {
                        params
                            .iter()
                            .map(|param| Param {
                                name: text(&param["name"]),
                                value: text(&param["value"]),
                                file_name: param["fileName"].as_str().map(str::to_owned),
                                content_type: param["contentType"].as_str().map(str::to_owned),
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            });
        entries.push(Entry {
            index,
            start_ms,
            end_ms: start_ms + duration,
            method: text(&request["method"]).to_ascii_uppercase(),
            sse: (response["status"] == 200
                && (resource == "eventsource"
                    || node["_serverSentEvents"].is_array()
                    || bt_plan::sse::is_event_stream(
                        response["content"]["mimeType"].as_str().unwrap_or(""),
                    )
                    || response["headers"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|h| {
                            h["name"]
                                .as_str()
                                .is_some_and(|s| s.eq_ignore_ascii_case("content-type"))
                                && bt_plan::sse::is_event_stream(h["value"].as_str().unwrap_or(""))
                        })))
            .then(|| {
                std::sync::Arc::new(
                    node["_serverSentEvents"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default(),
                )
            }),
            sse_truncated: node["_serverSentEventsTruncated"] == true,
            websocket_truncated: node["_webSocketMessagesTruncated"] == true,
            websocket: (response["status"].as_u64() == Some(101)
                && (resource == "websocket"
                    || url.starts_with("ws://")
                    || url.starts_with("wss://")
                    || node["_webSocketMessages"].is_array()))
            .then(|| {
                std::sync::Arc::new(
                    node["_webSocketMessages"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default(),
                )
            }),
            streaming: resource == "websocket"
                || resource == "eventsource"
                || node.get("_webSocketMessages").is_some()
                || node.get("_serverSentEvents").is_some()
                || url.starts_with("ws://")
                || url.starts_with("wss://"),
            host: host_of(&url),
            url,
            status: response["status"].as_u64().unwrap_or(0) as u16,
            headers: request["headers"]
                .as_array()
                .map(|h| {
                    h.iter()
                        .map(|x| (text(&x["name"]), text(&x["value"])))
                        .collect()
                })
                .unwrap_or_default(),
            post,
            redirect: {
                let direct = text(&response["redirectURL"]);
                if !direct.is_empty() {
                    direct
                } else {
                    response["headers"]
                        .as_array()
                        .and_then(|h| {
                            h.iter().find(|x| {
                                x["name"]
                                    .as_str()
                                    .is_some_and(|n| n.eq_ignore_ascii_case("location"))
                            })
                        })
                        .map(|x| text(&x["value"]))
                        .unwrap_or_default()
                }
            },
            from_cache: node
                .get("_fromCache")
                .is_some_and(|v| !v.is_null() && v.as_str() != Some("")),
            has_server_ip: node["serverIPAddress"]
                .as_str()
                .is_some_and(|ip| !ip.is_empty()),
            has_timing,
            transaction_id: pick(&recorder["transactionId"], &node["_breaktestTransactionId"]),
            transaction_name: pick(
                &recorder["transactionName"],
                &node["_breaktestTransactionName"],
            ),
            response_headers: response["headers"]
                .as_array()
                .map(|h| {
                    h.iter()
                        .map(|x| (text(&x["name"]), text(&x["value"])))
                        .collect()
                })
                .unwrap_or_default(),
            response_mime: text(&response["content"]["mimeType"]),
            response_body: response_text(&response["content"]),
            resource_type: resource,
        });
    }
    entries.sort_by(|a, b| {
        a.start_ms
            .total_cmp(&b.start_ms)
            .then(a.index.cmp(&b.index))
    });
    Ok(Har {
        entries,
        connection: Connection::default(),
    })
}

/// The response body as text: plain, or base64 when that decodes to UTF-8.
fn response_text(content: &Value) -> Option<String> {
    let raw = content["text"].as_str()?;
    if content["encoding"]
        .as_str()
        .is_some_and(|e| e.eq_ignore_ascii_case("base64"))
    {
        return base64_decode(raw).and_then(|bytes| String::from_utf8(bytes).ok());
    }
    Some(raw.to_owned())
}

pub(crate) fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\n' | b'\r' | b' ' => continue,
            _ => return None,
        };
        buffer = (buffer << 6) | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(out)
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

#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(
    tag = "mode",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Delay {
    /// The recorded pause, spread by plus and minus this percentage.
    AsRecorded {
        percent: u32,
    },
    Fixed {
        ms: u64,
    },
    Random {
        min_ms: u64,
        max_ms: u64,
    },
    Gaussian {
        min_ms: u64,
        max_ms: u64,
    },
    None,
}

/// Names of the profile variables that hold the think time, for `Options::think_variables`.
/// The variables are durations with a unit (`5s`, `1500ms`), written in the plan's default
/// profile under `variables`; each pause is the template `"${name}"` of them.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ThinkVariables {
    /// With `Random` and `Gaussian`: the variable of the shortest pause.
    pub min: String,
    /// With `Random` and `Gaussian`: the variable of the longest pause.
    pub max: String,
    /// With `Fixed`: the variable of the pause.
    pub fixed: String,
}

impl Default for ThinkVariables {
    fn default() -> Self {
        ThinkVariables {
            min: "thinkMin".into(),
            max: "thinkMax".into(),
            fixed: "thinkTime".into(),
        }
    }
}

/// The think-time variable names a caller asked for: whether variables are on at all, and
/// the names given for the shortest, longest and fixed pause, each with how the caller calls
/// that option (`--think-min-var`, `thinkMinVar`) so an error names what was written. A name
/// the delay mode does not use is an error, not silently ignored: `fixed` uses only the fixed
/// name, `random` and `gaussian` only the shortest and longest. Giving any name turns
/// variables on. The names themselves are checked by [`check_think_variables`].
pub fn think_variable_names(
    delay: &Delay,
    on: bool,
    min: (Option<String>, &str),
    max: (Option<String>, &str),
    fixed: (Option<String>, &str),
) -> Result<Option<ThinkVariables>, String> {
    if !on && min.0.is_none() && max.0.is_none() && fixed.0.is_none() {
        return Ok(None);
    }
    let unused: Vec<&str> = match delay {
        Delay::Fixed { .. } => [&min, &max]
            .iter()
            .filter(|(v, _)| v.is_some())
            .map(|(_, flag)| *flag)
            .collect(),
        Delay::Random { .. } | Delay::Gaussian { .. } => [&fixed]
            .iter()
            .filter(|(v, _)| v.is_some())
            .map(|(_, flag)| *flag)
            .collect(),
        Delay::AsRecorded { .. } | Delay::None => Vec::new(),
    };
    if !unused.is_empty() {
        let (mode, uses) = match delay {
            Delay::Fixed { .. } => ("fixed", format!("`{}`", fixed.1)),
            Delay::Gaussian { .. } => ("gaussian", format!("`{}` and `{}`", min.1, max.1)),
            _ => ("random", format!("`{}` and `{}`", min.1, max.1)),
        };
        let names = unused
            .iter()
            .map(|f| format!("`{f}`"))
            .collect::<Vec<_>>()
            .join(" and ");
        let verb = if unused.len() == 1 { "does" } else { "do" };
        return Err(format!(
            "{names} {verb} not apply to the {mode} delay, which uses {uses}"
        ));
    }
    let defaults = ThinkVariables::default();
    Ok(Some(ThinkVariables {
        min: min.0.unwrap_or(defaults.min),
        max: max.0.unwrap_or(defaults.max),
        fixed: fixed.0.unwrap_or(defaults.fixed),
    }))
}

/// A duration as the plan writes it: whole seconds as `5s`, else milliseconds.
pub fn duration_text(ms: u64) -> String {
    if ms >= 1000 && ms % 1000 == 0 {
        format!("{}s", ms / 1000)
    } else {
        format!("{ms}ms")
    }
}

/// Whether the think-time variable options can be used: the delay is `Fixed`, `Random` or
/// `Gaussian`, the names are variable names of the template language (and differ), and the
/// shortest pause is not longer than the longest. Nothing is checked when the option is off.
pub fn check_think_variables(options: &Options) -> Result<(), String> {
    let Some(names) = &options.think_variables else {
        return Ok(());
    };
    let valid = |name: &str, what: &str| {
        if bt_plan::template::is_name(name) {
            Ok(())
        } else {
            Err(format!(
                "`{name}` cannot be the {what} variable: start with a letter or _, then use letters, digits, _, - or ."
            ))
        }
    };
    match &options.delay {
        Delay::Fixed { .. } => valid(&names.fixed, "think time"),
        Delay::Random { min_ms, max_ms } | Delay::Gaussian { min_ms, max_ms } => {
            valid(&names.min, "minimum think time")?;
            valid(&names.max, "maximum think time")?;
            if names.min == names.max {
                return Err(format!(
                    "the minimum and maximum think time need different variables; both are `{}`",
                    names.min
                ));
            }
            if min_ms > max_ms {
                return Err(format!(
                    "the minimum think time ({}) is longer than the maximum ({})",
                    duration_text(*min_ms),
                    duration_text(*max_ms)
                ));
            }
            Ok(())
        }
        Delay::AsRecorded { .. } | Delay::None => Err(
            "think time variables only apply to the fixed, random and gaussian delay modes".into(),
        ),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Uploads {
    /// Write the uploaded files next to the plan and refer to them.
    SaveFiles,
    /// Refer to the file names only; the files are supplied separately.
    ReferenceOnly,
    /// Keep the recorded request body as it was sent.
    RecordedBody,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Options {
    pub name: String,
    /// Hosts to include; all when absent.
    pub hosts: Option<Vec<String>>,
    /// Origin whose requests become relative to the replay base URL.
    pub recorded_origin: Option<String>,
    /// Replay base URL. An empty string keeps absolute recorded URLs; omission enables automatic selection.
    pub base_url: Option<String>,
    /// Accept the recorded 4xx/5xx status of a request instead of failing on it.
    pub ignore_errors: bool,
    /// Add `-001`, `-002`… to request names.
    pub add_index: bool,
    /// A new transaction starts after this many seconds without requests.
    pub idle_seconds: u32,
    pub delay: Delay,
    /// Write the pause between transactions as profile variables instead of numbers: the
    /// pause refers to them and the profile defines them with the values of `delay`. Only
    /// for `Fixed`, `Random` and `Gaussian`; see `check_think_variables`.
    pub think_variables: Option<ThinkVariables>,
    pub uploads: Uploads,
    /// Which correlations to apply: rules by default, generic candidates when asked.
    pub correlation: crate::correlate::Choice,
    /// Keep the browser's `Sec-*` request headers; when off they are dropped (`Sec-WebSocket-*` always stays).
    #[serde(alias = "includeSecFetch")]
    pub include_sec_headers: bool,
    /// Give every request a readable `id` that names its recorded request and response.
    pub record_ids: bool,
    /// Request ids already in use where the import goes (the project or plan it is added to,
    /// see `bt_plan::load::Loaded::rec_ids`); the new ids avoid them.
    pub used_ids: std::collections::BTreeSet<String>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            name: "Recorded".into(),
            hosts: None,
            recorded_origin: None,
            base_url: None,
            ignore_errors: true,
            add_index: false,
            idle_seconds: 4,
            delay: Delay::AsRecorded { percent: 50 },
            think_variables: None,
            uploads: Uploads::SaveFiles,
            correlation: Default::default(),
            include_sec_headers: true,
            record_ids: true,
            used_ids: Default::default(),
        }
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

/// A readable id for a recorded exchange, derived from the request: the method when it is not
/// GET, then the last two meaningful path segments (not numbers, hashes or uuids, extension
/// dropped): `/api/csrf` is `api-csrf`, `POST /api/orders` is `post-api-orders`, `/` is `home`.
/// Lowercase `[a-z0-9-]`, at most 32 characters, made unique among `taken` with `-2`, `-3`, …
/// No randomness: the same recording gives the same ids on every import into an empty plan.
fn record_id(entry: &Entry, taken: &mut std::collections::BTreeSet<String>) -> String {
    let path = entry.url.split(['?', '#']).next().unwrap_or("");
    let path = path
        .split_once("://")
        .map_or(path, |(_, rest)| rest.find('/').map_or("", |i| &rest[i..]));
    let words = |segment: &str| -> Vec<String> {
        let segment = percent_decode(segment).to_ascii_lowercase();
        let stem = match segment.rsplit_once('.') {
            Some((stem, ext))
                if !stem.is_empty()
                    && ext.len() <= 5
                    && ext.bytes().all(|b| b.is_ascii_alphanumeric()) =>
            {
                stem
            }
            _ => &segment,
        };
        stem.split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
            .collect()
    };
    // A segment is meaningful unless it is a number, a hash or a uuid: it has no letters, or it is
    // a long run of hex digits or of letters and digits.
    let meaningful = |segment: &&str| {
        let text: String = segment
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        let digits = text.bytes().any(|b| b.is_ascii_digit());
        text.bytes().any(|b| b.is_ascii_alphabetic())
            && !(digits
                && ((text.len() >= 8 && text.bytes().all(|b| b.is_ascii_hexdigit()))
                    || text.len() >= 20))
    };
    let segments: Vec<&str> = path
        .split('/')
        .filter(|s| !s.is_empty())
        .filter(meaningful)
        .collect();
    let mut parts: Vec<String> = Vec::new();
    if entry.method != "GET" {
        parts.push(entry.method.to_ascii_lowercase());
    }
    let tail = &segments[segments.len().saturating_sub(2)..];
    let before = parts.len();
    parts.extend(tail.iter().flat_map(|s| words(s)));
    if parts.len() == before {
        parts.push("home".into());
    }
    let mut base = parts.join("-");
    base.truncate(26);
    let mut base = base.trim_matches('-').to_owned();
    // A bare number would read as a number, not as an id.
    if base.parse::<f64>().is_ok() || base.is_empty() {
        base = format!("r-{base}");
    }
    let id = std::iter::once(base.clone())
        .chain((2u64..).map(|n| format!("{base}-{n}")))
        .find(|id| !taken.contains(id))
        .expect("an endless series");
    taken.insert(id.clone());
    id
}

struct Transaction<'a> {
    name: String,
    gap_ms: f64,
    entries: Vec<&'a Entry>,
}

fn redirect_target(entry: &Entry) -> Option<String> {
    if !matches!(entry.status, 301 | 302 | 303 | 307 | 308) || entry.redirect.is_empty() {
        return None;
    }
    if entry.redirect.contains("://") {
        return Some(entry.redirect.clone());
    }
    let origin_end = entry
        .url
        .find("://")
        .map(|i| i + 3)
        .and_then(|i| entry.url[i..].find('/').map(|j| i + j))
        .unwrap_or(entry.url.len());
    if entry.redirect.starts_with('/') {
        Some(format!("{}{}", &entry.url[..origin_end], entry.redirect))
    } else {
        let base = entry.url.split(['?', '#']).next().unwrap_or(&entry.url);
        Some(format!(
            "{}/{}",
            base.rsplit_once('/').map(|(b, _)| b).unwrap_or(base),
            entry.redirect
        ))
    }
}

fn stream_replay_url(entry: &Entry, options: &Options) -> String {
    let (Some(source), Some(target)) = (&options.recorded_origin, &options.base_url) else {
        return entry.url.clone();
    };
    let (origin, path) = split_url(&entry.url);
    if !target.is_empty() && http_origin(origin) == *source {
        format!("{}{path}", target.trim_end_matches('/'))
    } else {
        entry.url.clone()
    }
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

fn stream_events(
    options: &Options,
    har: &Har,
    kept: &[&Entry],
    notes: &mut Vec<String>,
) -> (HashMap<usize, Value>, Vec<Entry>) {
    // Interleave recorded SSE arrivals and outgoing WebSocket messages with HTTP exchanges.
    let mut socket_steps = HashMap::new();
    let mut events = Vec::new();
    let mut next_index = har.entries.iter().map(|e| e.index).max().unwrap_or(0) + 1;
    let mut socket_number = 0;
    let mut sse_number = 0;
    for e in kept {
        if let Some(messages) = &e.sse {
            sse_number += 1;
            let id = format!("sse-{sse_number}");
            let mut connect = json!({"socketId":id, "url":stream_replay_url(e, options)});
            if e.method != "GET" {
                connect["method"] = json!(e.method);
            }
            if let Some(post) = &e.post
                && let Some(body) = &post.text
            {
                if post.base64_encoded {
                    if let Some(bytes) = base64_decode(body) {
                        connect["body"] = json!(bytes);
                    } else {
                        notes.push(format!("Invalid base64 request body for {id}"));
                    }
                } else {
                    connect["body"] = json!(body);
                }
            }
            let headers: Map<String, Value> = e
                .headers
                .iter()
                .filter(|(k, _)| {
                    exportable(k)
                        && !matches!(
                            k.to_ascii_lowercase().as_str(),
                            "transfer-encoding"
                                | "connection"
                                | "accept-encoding"
                                | "proxy-authorization"
                                | "proxy-connection"
                        )
                })
                .map(|(k, v)| (k.clone(), json!(v)))
                .collect();
            if !headers.is_empty() {
                connect["headers"] = Value::Object(headers);
            }
            socket_steps.insert(e.index, json!({"sseConnect":connect}));
            if e.sse_truncated {
                notes.push(format!("{id} has an incomplete recorded event trail."));
            }
            let mut previous = e.start_ms;
            // Only scheduling and transaction metadata are needed for generated receive steps.
            // In particular, a binary subscription body can be larger than the entire event trail.
            let mut receive_template = (*e).clone();
            receive_template.post = None;
            receive_template.headers.clear();
            receive_template.response_headers.clear();
            receive_template.response_body = None;
            for m in messages.iter() {
                let mut event = receive_template.clone();
                event.index = next_index;
                next_index += 1;
                event.start_ms = m["time"]
                    .as_f64()
                    .map_or(previous, |t| t * 1000.0)
                    .max(previous);
                event.end_ms = event.start_ms;
                let timeout = (event.start_ms - previous).ceil() as u64;
                previous = event.start_ms;
                if let Some(marker) = m.get("_breaktest") {
                    event.transaction_id = text(&marker["transactionId"]);
                    event.transaction_name = text(&marker["transactionName"]);
                } else if let Some(last) = kept
                    .iter()
                    .rev()
                    .find(|other| other.start_ms <= event.start_ms)
                {
                    // As an outgoing WebSocket message: the transaction of the work it arrived during,
                    // not that of a connect made long before.
                    event.transaction_id = last.transaction_id.clone();
                    event.transaction_name = last.transaction_name.clone();
                }
                let name = m["event"].as_str().unwrap_or("message");
                socket_steps.insert(event.index,json!({"sseReceive":{"socketId":id,"match":{"eventName":name},"timeout":format!("{}ms",timeout.saturating_add(10000))}}));
                events.push(event);
            }
            continue;
        }
        let Some(messages) = &e.websocket else {
            continue;
        };
        socket_number += 1;
        let id = format!("websocket-{socket_number}");
        if e.websocket_truncated {
            notes.push(format!(
                "{id} has an incomplete recorded message trail. Review the generated flow before replay."
            ));
        }
        let mut headers = Map::new();
        for (k, v) in &e.headers {
            if exportable(k)
                && !matches!(
                    k.to_ascii_lowercase().as_str(),
                    "connection"
                        | "upgrade"
                        | "sec-websocket-key"
                        | "sec-websocket-version"
                        | "sec-websocket-extensions"
                        | "proxy-authorization"
                        | "proxy-connection"
                        | "content-length"
                )
            {
                headers.insert(k.clone(), json!(v));
            }
        }
        let replay_url = stream_replay_url(e, options);
        let url = replay_url
            .strip_prefix("https://")
            .map_or_else(|| replay_url.clone(), |rest| format!("wss://{rest}"));
        let url = if let Some(rest) = url.strip_prefix("http://") {
            format!("ws://{rest}")
        } else {
            url
        };
        let mut connect = json!({"socketId":id,"url":url});
        if !headers.is_empty() {
            connect["headers"] = Value::Object(headers);
        }
        if e.response_headers.iter().any(|(k, v)| {
            k.eq_ignore_ascii_case("sec-websocket-extensions") && v.contains("permessage-deflate")
        }) {
            connect["compression"] = json!(true);
        }
        socket_steps.insert(e.index, json!({"wsConnect":connect}));
        for m in messages.iter().filter(|m| m["type"] == "send") {
            let action = match m["opcode"].as_u64() {
                Some(1) | Some(2) => "wsSend",
                Some(8) => "wsClose",
                _ => continue,
            };
            let timestamp = m["time"].as_f64().unwrap_or(e.start_ms / 1000.0) * 1000.0;
            let mut opt = json!({"socketId":id});
            if action == "wsSend" {
                let data = m["data"].as_str().unwrap_or("");
                if m["opcode"] == 2 || m["_encoding"] == "base64" {
                    let Some(bytes) = base64_decode(data) else {
                        let offset = (timestamp - e.start_ms).max(0.0);
                        notes.push(format!("Invalid base64 in {id} at {offset:.0}ms"));
                        continue;
                    };
                    if m["opcode"] != 1 {
                        opt["payload"] = json!(bytes);
                    } else {
                        opt["payload"] = json!(String::from_utf8_lossy(&bytes));
                    }
                } else {
                    opt["payload"] = json!(data);
                }
            }
            let mut event = (*e).clone();
            event.index = next_index;
            next_index += 1;
            event.start_ms = timestamp.max(e.start_ms);
            event.end_ms = event.start_ms;
            if let Some(marker) = m.get("_breaktest") {
                event.transaction_id = text(&marker["transactionId"]);
                event.transaction_name = text(&marker["transactionName"]);
            } else if let Some(last) = kept
                .iter()
                .rev()
                .find(|other| other.start_ms <= event.start_ms)
            {
                event.transaction_id = last.transaction_id.clone();
                event.transaction_name = last.transaction_name.clone();
            }
            socket_steps.insert(event.index, json!({action:opt}));
            events.push(event);
        }
    }
    (socket_steps, events)
}

/// Requests that were in flight together form a wave; a wave ends at the earliest completion
/// in it, and the target of a redirect always starts a new one.
fn waves<'a>(entries: &[&'a Entry], correlated: &Correlated) -> Vec<Vec<&'a Entry>> {
    let mut groups: Vec<Vec<&Entry>> = Vec::new();
    let mut current: Vec<&Entry> = Vec::new();
    let mut boundary = f64::INFINITY;
    let mut pending: HashMap<String, usize> = HashMap::new();
    for &entry in entries {
        if entry.websocket.is_some() || entry.sse.is_some() {
            if !current.is_empty() {
                groups.push(std::mem::take(&mut current));
            }
            groups.push(vec![entry]);
            boundary = f64::INFINITY;
            continue;
        }
        let follows_redirect = match pending.get_mut(&entry.url) {
            Some(count) => {
                *count -= 1;
                if *count == 0 {
                    pending.remove(&entry.url);
                }
                true
            }
            None => false,
        };
        // A request that sends a value extracted from one still in this wave must wait for it.
        let needs_earlier = correlated
            .sources_of(entry)
            .iter()
            .any(|source| current.iter().any(|e| e.index == *source));
        if !current.is_empty() && (entry.start_ms > boundary || follows_redirect || needs_earlier) {
            groups.push(std::mem::take(&mut current));
            boundary = f64::INFINITY;
        }
        current.push(entry);
        boundary = boundary.min(entry.end_ms);
        if let Some(target) = redirect_target(entry) {
            *pending.entry(target).or_default() += 1;
        }
    }
    if !current.is_empty() {
        groups.push(current);
    }
    groups
}

const DROPPED_HEADERS: [&str; 3] = ["content-length", "cookie", "host"];

fn exportable(name: &str) -> bool {
    !name.starts_with(':') && !DROPPED_HEADERS.contains(&name.to_ascii_lowercase().as_str())
}

/// `exportable`, except that a curl command's `Cookie` header is sent as given.
fn exportable_in(name: &str, connection: &Connection) -> bool {
    exportable(name) || (connection.keep_cookie_headers && name.eq_ignore_ascii_case("cookie"))
}

/// Whether a content type is JSON: `application/json`, `text/json` or a `+json` type, with any parameters.
fn says_json(content_type: &str) -> bool {
    let essence = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    essence == "application/json"
        || essence == "text/json"
        || (essence.starts_with("application/") && essence.ends_with("+json"))
}

/// The body as the JSON a plan's `json` writes, when sending that gives exactly the bytes that were
/// recorded: compact text of one value, keys once, numbers that print the same everywhere (whole
/// numbers up to 2^53 or short decimals, never `1.0`, `1e3` or a number too big for JavaScript) and no
/// `${` in the recorded text. `templated` is the body with its correlated values as `${name}`; they
/// must sit inside strings. None keeps the body as text.
fn exact_json(recorded: &str, templated: &str) -> Option<Value> {
    fn representable(value: &Value) -> bool {
        match value {
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    i.unsigned_abs() <= 1 << 53
                } else if n.as_u64().is_some() {
                    false
                } else {
                    let text = n.to_string();
                    !text.contains(['e', 'E'])
                        && !text.ends_with(".0")
                        && text.chars().filter(char::is_ascii_digit).count() <= 15
                }
            }
            Value::Array(items) => items.iter().all(representable),
            Value::Object(fields) => {
                fields.keys().all(|k| !k.contains("${")) && fields.values().all(representable)
            }
            _ => true,
        }
    }
    if recorded.contains("${") || recorded.trim() != recorded {
        return None;
    }
    let value: Value = serde_json::from_str(templated).ok()?;
    (matches!(value, Value::Object(_) | Value::Array(_))
        && representable(&value)
        && serde_json::to_string(&value).ok()? == templated)
        .then_some(value)
}

fn is_multipart(value: &str) -> bool {
    value.to_ascii_lowercase().starts_with("multipart/")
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

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(byte) = std::str::from_utf8(&bytes[i + 1..(i + 3).min(bytes.len())])
                .ok()
                .filter(|h| h.len() == 2)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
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

/// Refuses an output path that is not a TypeScript file, before anything is written.
pub fn typescript_file(out: &std::path::Path) -> Result<(), String> {
    if out.extension().is_some_and(|ext| ext == "ts") {
        Ok(())
    } else {
        Err(format!(
            "bt writes TypeScript projects: give a .ts file (for example plan.ts), not {}",
            out.display()
        ))
    }
}

/// Reads a HAR file, converts it and writes the plan and any upload files next to it, and
/// what was recorded for each request into the plan's store of recordings. The new ids
/// avoid every id the store already has a file for, and no recording in it is replaced; when
/// the import fails, the recordings it added are removed again.
pub fn import(
    har_path: &std::path::Path,
    out: &std::path::Path,
    options: &Options,
) -> Result<Converted, String> {
    typescript_file(out)?;
    check_think_variables(options)?;
    let json = std::fs::read_to_string(har_path)
        .map_err(|e| format!("cannot read {}: {e}", har_path.display()))?;
    let root = root(&json)?;
    drop(json);
    let store = crate::recorded::dir_for(out);
    let mut options = options.clone();
    options.used_ids.extend(crate::recorded::taken(&store));
    let mut converted = convert(&from_root(&root)?, &options);
    let source = har_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    // The recordings first: a plan is never left naming recordings that were not written.
    let added = crate::recorded::add(
        &store,
        &crate::recorded::from_har(&root, &converted.recorded, &source),
    )?;
    if let Err(error) = write(out, &converted) {
        added.undo();
        return Err(error);
    }
    if let Err(error) = bt_plan::editor_support::enable_for_plan(out) {
        converted.notes.push(format!("Editor support: {error}"));
    }
    Ok(converted)
}

/// Writes a converted plan to `out` as a TypeScript project file, and its files next to it.
/// `out` is a `.ts` file: bt writes TypeScript projects.
pub fn write(out: &std::path::Path, converted: &Converted) -> Result<(), String> {
    typescript_file(out)?;
    let text = crate::typescript::emit(&converted.plan)?;
    let dir = out
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_default();
    // A project folder made for this plan may not exist yet.
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    for (relative, bytes) in &converted.files {
        let target = dir.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        std::fs::write(&target, bytes)
            .map_err(|e| format!("cannot write {}: {e}", target.display()))?;
    }
    std::fs::write(out, &text).map_err(|e| format!("cannot write {}: {e}", out.display()))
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

/// The kept requests as correlation exchanges: what each sends, as the plan will write it.
fn exchanges(kept: &[&Entry], connection: &Connection) -> Vec<crate::correlate::Exchange> {
    use crate::correlate::{Context, Exchange};
    kept.iter()
        .map(|entry| {
            let (_, rest) = split_url(&entry.url);
            let mut request = vec![(Context::Raw, rest.to_owned())];
            if let Some((_, query)) = rest.split_once('?') {
                for pair in query.split('&') {
                    request.push((
                        Context::Decoded,
                        percent_decode(pair.split_once('=').map(|(_, v)| v).unwrap_or("")),
                    ));
                }
            }
            request.extend(
                entry
                    .headers
                    .iter()
                    .filter(|(n, _)| exportable_in(n, connection))
                    .map(|(_, v)| (Context::Raw, v.clone())),
            );
            if let Some(post) = &entry.post {
                if let Some(text) = &post.text {
                    request.push((Context::Raw, text.clone()));
                    if post
                        .mime
                        .to_ascii_lowercase()
                        .starts_with("application/x-www-form-urlencoded")
                    {
                        request.extend(text.split('&').map(|p| {
                            (
                                Context::Decoded,
                                percent_decode(p.split_once('=').map(|(_, v)| v).unwrap_or("")),
                            )
                        }));
                    }
                }
                request.extend(
                    post.params
                        .iter()
                        .filter(|p| p.file_name.is_none())
                        .map(|p| (Context::Decoded, p.value.clone())),
                );
            }
            let (path, _) = rest.split_once('?').unwrap_or((rest, ""));
            Exchange {
                request,
                response_headers: entry.response_headers.clone(),
                response_body: entry.response_body.clone().filter(|_| {
                    let header = entry
                        .response_headers
                        .iter()
                        .find(|(n, _)| n.eq_ignore_ascii_case("content-type"))
                        .map(|(_, v)| v.as_str());
                    crate::correlate::scannable(header.unwrap_or(&entry.response_mime))
                }),
                label: format!("{} {path}", entry.method),
            }
        })
        .collect()
}

/// The correlations proposed for a recording with these options (hosts decide what is kept).
pub fn proposals(har: &Har, options: &Options) -> Result<Vec<crate::correlate::Proposal>, String> {
    let stripped;
    let har = if options.include_sec_headers {
        har
    } else {
        stripped = without_sec_headers(har);
        &stripped
    };
    let rules = crate::correlate::load_rules(&options.correlation.rule_files)?;
    let (kept, _) = kept(har, options);
    Ok(crate::correlate::propose(
        &exchanges(&kept, &har.connection),
        &rules,
    ))
}

/// The applied correlations, by entry.
#[derive(Default)]
struct Correlated {
    applied: crate::correlate::Applied,
    /// Entry index to position among the kept entries.
    position: HashMap<usize, usize>,
}

impl Correlated {
    fn position(&self, entry: &Entry) -> usize {
        self.position
            .get(&entry.index)
            .copied()
            .unwrap_or(usize::MAX)
    }

    /// Entry indexes of the sources whose values this entry sends.
    fn sources_of(&self, entry: &Entry) -> Vec<usize> {
        let sources = self.applied.sources_of(self.position(entry));
        if sources.is_empty() {
            return sources;
        }
        self.position
            .iter()
            .filter(|(_, position)| sources.contains(position))
            .map(|(index, _)| *index)
            .collect()
    }

    /// Recorded text as a plan template, correlated values replaced.
    fn text(&self, entry: &Entry, text: &str, context: crate::correlate::Context) -> String {
        self.applied
            .substitute(self.position(entry), &text.replace("${", "$${"), context)
    }
}

/// The recording without `Sec-*` request headers (any case), except `Sec-WebSocket-*`.
fn without_sec_headers(har: &Har) -> Har {
    let entries = har.entries.iter().cloned().map(|mut entry| {
        // WebSocket handshake headers (`Sec-WebSocket-Protocol` and the like) are protocol, not
        // browser metadata: dropping them breaks subprotocol negotiation on replay.
        entry.headers.retain(|(name, _)| {
            let name = name.to_ascii_lowercase();
            !name.starts_with("sec-")
                || (entry.websocket.is_some() && name.starts_with("sec-websocket-"))
        });
        entry
    });
    Har {
        entries: entries.collect(),
        connection: har.connection.clone(),
    }
}

/// What kind of request an entry is, for its header set: a page navigation, an API call, or a
/// static asset by type. From `Sec-Fetch-Dest`/`Sec-Fetch-Mode` when recorded, else from the
/// browser's resource type, the `Accept` header and the file extension.
fn kind(entry: &Entry) -> &'static str {
    let header = |name: &str| {
        entry
            .headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.to_ascii_lowercase())
            .unwrap_or_default()
    };
    let path = entry
        .url
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let extension = path
        .rsplit_once('.')
        .map(|(_, e)| e)
        .filter(|e| !e.contains('/'))
        .unwrap_or("");
    let accept = header("accept");
    match (
        header("sec-fetch-dest").as_str(),
        header("sec-fetch-mode").as_str(),
        entry.resource_type.as_str(),
    ) {
        ("document" | "iframe" | "frame", ..) | ("", "navigate", _) | ("", _, "document") => "page",
        ("empty", ..) | ("", _, "xhr" | "fetch") => "api",
        ("image", ..) | ("", _, "image") => "image",
        ("script" | "worker" | "sharedworker" | "serviceworker", ..) | ("", _, "script") => {
            "script"
        }
        ("style", ..) | ("", _, "stylesheet") => "style",
        ("font", ..) | ("", _, "font") => "font",
        ("", ..) if accept.contains("text/html") => "page",
        ("", ..)
            if accept.starts_with("image/")
                || ["png", "jpg", "jpeg", "gif", "webp", "avif", "svg", "ico"]
                    .contains(&extension) =>
        {
            "image"
        }
        ("", ..) if accept.starts_with("text/css") || extension == "css" => "style",
        ("", ..) if extension == "js" || extension == "mjs" => "script",
        ("", ..) if ["woff", "woff2", "ttf", "otf"].contains(&extension) => "font",
        ("", ..) => "api",
        _ => "asset",
    }
}

/// Headers that say where a request comes from: they differ per page, so a set holds one only
/// when every request that uses the set sends the same value.
const PAGE_HEADERS: [&str; 2] = ["referer", "origin"];

/// The headers of a request a header set can hold, by lowercase name: not the dropped ones, not
/// the `Content-Type` of a form or multipart body (the engine writes that one), not a value with
/// a correlated variable in it (a set is literal text: the variable would be frozen in it) and
/// not a name sent twice.
fn groupable(
    entry: &Entry,
    connection: &Connection,
    correlated: &Correlated,
) -> BTreeMap<String, String> {
    let structured = entry.post.as_ref().is_some_and(|p| {
        is_multipart(&p.mime)
            || p.mime
                .to_ascii_lowercase()
                .starts_with("application/x-www-form-urlencoded")
    });
    let mut seen: BTreeMap<String, Option<String>> = BTreeMap::new();
    for (name, value) in entry
        .headers
        .iter()
        .filter(|(n, _)| exportable_in(n, connection))
    {
        let key = name.to_ascii_lowercase();
        let literal = correlated.text(entry, value, crate::correlate::Context::Raw)
            == value.replace("${", "$${");
        let keep = !(key == "content-type" && structured) && literal && !seen.contains_key(&key);
        seen.insert(key, keep.then(|| value.clone()));
    }
    seen.into_iter()
        .filter_map(|(name, value)| Some((name, value?)))
        .collect()
}

type Set = (String, Vec<(String, String)>);

/// The headers most of `users` share, apart from the names in `skip`, and the users that send
/// every name of them. A request that sends a name with another value still uses the set: its
/// own value is written in the request and wins. A header joins while 90% of the users (of those
/// that send the first header, with `from_first`) still send every name and 80% of them that
/// value; a page header only when every user sends that value.
fn shared(
    users: &[usize],
    headers: &[BTreeMap<String, String>],
    skip: &BTreeSet<String>,
    from_first: bool,
) -> Option<(Vec<(String, String)>, Vec<usize>)> {
    let mut counts: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for &user in users {
        for (name, value) in headers[user]
            .iter()
            .filter(|(name, _)| !skip.contains(*name))
        {
            *counts.entry((name.as_str(), value.as_str())).or_default() += 1;
        }
    }
    let mut candidates: Vec<((&str, &str), usize)> = counts
        .into_iter()
        .filter(|(_, count)| *count >= 2 && count * 2 >= users.len())
        .collect();
    candidates.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let (mut set, mut current): (Vec<(String, String)>, Vec<usize>) = (Vec::new(), users.to_vec());
    let mut need = (users.len() * 9).div_ceil(10);
    for ((name, value), _) in candidates {
        let with: Vec<usize> = current
            .iter()
            .copied()
            .filter(|&user| headers[user].contains_key(name))
            .collect();
        if set.is_empty() && from_first {
            need = (with.len() * 9).div_ceil(10);
        }
        let same = with
            .iter()
            .filter(|&&user| headers[user][name] == value)
            .count();
        let page = PAGE_HEADERS.contains(&name);
        if set.iter().any(|(n, _)| n == name)
            || with.len() < need.max(2)
            || same * 5 < with.len() * 4
            || (page && same < current.len())
        {
            continue;
        }
        set.push((name.to_owned(), value.to_owned()));
        current = with;
    }
    (!set.is_empty() && current.len() >= 2).then_some((set, current))
}

/// The header sets of a recording and, per entry index, the sets each request uses, in order.
/// Sets build on each other: one of what (nearly) every request sends (`browser-headers`); on it
/// one per kind of request (`page-headers`, `api-headers`, `image-headers`…); on that one per
/// method that sends a body (`api-post-headers`). Besides those, the `Referer` of a page that at
/// least three requests come from (`from-checkout-delivery`), named first. A request uses a set
/// only when it sends every name in it, so each request sends exactly what it recorded.
fn header_sets(
    kept: &[&Entry],
    connection: &Connection,
    correlated: &Correlated,
) -> (Vec<Set>, HashMap<usize, Vec<usize>>) {
    let headers: Vec<BTreeMap<String, String>> = kept
        .iter()
        .map(|e| groupable(e, connection, correlated))
        .collect();
    let mut sets: Vec<Set> = Vec::new();
    let mut chains: Vec<Vec<usize>> = vec![Vec::new(); kept.len()];
    let add = |sets: &mut Vec<Set>,
               chains: &mut Vec<Vec<usize>>,
               name: String,
               set: Vec<(String, String)>,
               users: &[usize]| {
        let unique = std::iter::once(name.clone())
            .chain((2..).map(|n| format!("{name}-{n}")))
            .find(|n| !sets.iter().any(|(s, _)| s == n))
            .unwrap();
        sets.push((unique, set));
        users
            .iter()
            .for_each(|&user| chains[user].push(sets.len() - 1));
        sets.len() - 1
    };
    let mut users: Vec<usize> = (0..kept.len()).collect();
    let mut skip = BTreeSet::new();
    if let Some((base, based)) = shared(&users, &headers, &skip, true) {
        skip.extend(base.iter().map(|(name, _)| name.clone()));
        add(
            &mut sets,
            &mut chains,
            "browser-headers".into(),
            base,
            &based,
        );
        users = based;
    }
    // The page a request comes from is a set of its own (below), not part of its kind.
    skip.insert("referer".to_owned());
    let mut kinds: Vec<&str> = users.iter().map(|&user| kind(kept[user])).collect();
    kinds.dedup();
    let mut seen = BTreeSet::new();
    kinds.retain(|kind| seen.insert(*kind));
    for name in kinds {
        let of_kind: Vec<usize> = users
            .iter()
            .copied()
            .filter(|&user| kind(kept[user]) == name)
            .collect();
        let Some((set, of_kind)) = shared(&of_kind, &headers, &skip, false) else {
            continue;
        };
        let mut skip = skip.clone();
        skip.extend(set.iter().map(|(name, _)| name.clone()));
        add(
            &mut sets,
            &mut chains,
            format!("{name}-headers"),
            set,
            &of_kind,
        );
        // Requests of this kind that send a body, by method: what they send more.
        let mut methods: Vec<&str> = of_kind
            .iter()
            .map(|&user| kept[user].method.as_str())
            .filter(|m| !matches!(*m, "GET" | "HEAD" | "OPTIONS"))
            .collect();
        methods.sort();
        methods.dedup();
        for method in methods {
            let senders: Vec<usize> = of_kind
                .iter()
                .copied()
                .filter(|&user| kept[user].method == method)
                .collect();
            if let Some((set, senders)) = shared(&senders, &headers, &skip, false) {
                add(
                    &mut sets,
                    &mut chains,
                    format!("{name}-{}-headers", method.to_ascii_lowercase()),
                    set,
                    &senders,
                );
            }
        }
    }
    // The page a request comes from, unless a set it uses says so already.
    let mut pages: Vec<(&str, Vec<usize>)> = Vec::new();
    for (user, chain) in chains.iter().enumerate() {
        let said = chain
            .iter()
            .any(|&set| sets[set].1.iter().any(|(name, _)| name == "referer"));
        if let Some(referer) = headers[user].get("referer").filter(|_| !said) {
            match pages.iter_mut().find(|(page, _)| page == referer) {
                Some((_, users)) => users.push(user),
                None => pages.push((referer, vec![user])),
            }
        }
    }
    for (referer, users) in pages.into_iter().filter(|(_, users)| users.len() >= 3) {
        let at = add(
            &mut sets,
            &mut chains,
            format!("from-{}", page_name(referer)),
            vec![("referer".into(), referer.to_owned())],
            &[],
        );
        users.iter().for_each(|&user| chains[user].insert(0, at));
    }
    (
        sets,
        kept.iter()
            .zip(chains)
            .map(|(entry, chain)| (entry.index, chain))
            .collect(),
    )
}

/// A page by its address, for a set name: the last two segments of its path, `home` for `/`.
fn page_name(url: &str) -> String {
    let (_, rest) = split_url(url);
    let path = rest.split(['?', '#']).next().unwrap_or("");
    let words: Vec<String> = path
        .split('/')
        .map(|s| {
            percent_decode(s)
                .to_ascii_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                .collect::<String>()
                .trim_matches('-')
                .to_owned()
        })
        .filter(|s| !s.is_empty())
        .collect();
    let name: String = words[words.len().saturating_sub(2)..]
        .join("-")
        .chars()
        .take(40)
        .collect();
    if name.is_empty() {
        "home".into()
    } else {
        name.trim_end_matches('-').to_owned()
    }
}

pub fn convert(har: &Har, options: &Options) -> Converted {
    let stripped;
    let har = if options.include_sec_headers {
        har
    } else {
        stripped = without_sec_headers(har);
        &stripped
    };
    let (kept, mut notes) = kept(har, options);
    let connection = &har.connection;
    let mut correlated = Correlated {
        position: kept.iter().enumerate().map(|(p, e)| (e.index, p)).collect(),
        ..Default::default()
    };
    let choice = &options.correlation;
    let check_correlations = !choice.no_rules || choice.generic || !choice.include.is_empty();
    if check_correlations
        && kept
            .iter()
            .any(|e| e.response_body.is_some() || !e.response_headers.is_empty())
    {
        let rules =
            crate::correlate::load_rules(&options.correlation.rule_files).unwrap_or_else(|error| {
                notes.push(format!("custom correlation rules are not used: {error}"));
                crate::correlate::builtin_rules()
            });
        let proposals = crate::correlate::propose(&exchanges(&kept, connection), &rules);
        correlated.applied = crate::correlate::apply(&proposals, &options.correlation);
        let applied = correlated.applied.correlations.len();
        let left = proposals
            .iter()
            .filter(|p| !options.correlation.applies(p))
            .count();
        if applied > 0 {
            let list: Vec<String> = correlated
                .applied
                .correlations
                .iter()
                .map(|c| format!("`{}` ({})", c.variable, c.name))
                .collect();
            notes.push(format!(
                "{applied} correlation(s) applied: {}",
                list.join(", ")
            ));
        }
        if left > 0 {
            notes.push(format!("{left} correlation candidate(s) not applied; list them with `bt import-har --correlations` or in the import wizard"));
        }
    }

    let (mut socket_steps, events) = stream_events(options, har, &kept, &mut notes);
    let mut timeline = kept.clone();
    timeline.extend(events.iter());
    timeline.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
    // Transactions: the recorder's markers when present, otherwise a new one after an idle gap.
    let explicit = timeline.iter().any(|e| !e.transaction_id.trim().is_empty());
    let idle_ms = options.idle_seconds as f64 * 1000.0;
    let mut transactions: Vec<Transaction> = Vec::new();
    let mut previous_end: Option<f64> = None;
    let mut current_id: Option<String> = None;
    for &entry in &timeline {
        let new_one = if explicit {
            let id = if entry.transaction_id.trim().is_empty() {
                current_id.clone().unwrap_or_else(|| "unassigned-1".into())
            } else {
                entry.transaction_id.clone()
            };
            let changed = current_id.as_deref() != Some(&id);
            current_id = Some(id);
            changed
        } else {
            transactions.is_empty()
                || previous_end.is_some_and(|end| entry.start_ms - end > idle_ms)
        };
        if new_one {
            let number = transactions.len() + 1;
            let named = entry.transaction_name.trim();
            let name = if explicit && !named.is_empty() {
                named.to_owned()
            } else {
                format!("{number:02}_Transaction")
            };
            transactions.push(Transaction {
                name,
                gap_ms: previous_end
                    .map(|end| (entry.start_ms - end).max(0.0))
                    .unwrap_or(0.0),
                entries: Vec::new(),
            });
        }
        transactions
            .last_mut()
            .expect("a transaction")
            .entries
            .push(entry);
        previous_end = Some(previous_end.map_or(entry.end_ms, |end| end.max(entry.end_ms)));
    }

    let (groups, chains) = header_sets(&kept, connection, &correlated);

    // Imports without an explicit base keep the most frequently used HTTP origin.
    let recorded_origin = options
        .recorded_origin
        .clone()
        .or_else(|| options.base_url.clone())
        .unwrap_or_else(|| {
            let mut origins: HashMap<&str, usize> = HashMap::new();
            for entry in kept
                .iter()
                .filter(|e| e.websocket.is_none() && e.sse.is_none())
            {
                *origins.entry(split_url(&entry.url).0).or_default() += 1;
            }
            origins
                .iter()
                .max_by_key(|(origin, count)| (**count, std::cmp::Reverse(**origin)))
                .map(|(origin, _)| (*origin).to_owned())
                .unwrap_or_default()
        });

    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    // The plan's order: the test and the profile first, the flow last.
    let mut plan = Map::new();
    plan.insert("version".into(), json!(3));
    plan.insert("name".into(), literal(&options.name));
    plan.insert(
        "tests".into(),
        json!({ "recorded": { "duration": "1h", "flows": [{ "flow": "recorded", "loops": 1 }] } }),
    );
    let mut http = Map::new();
    let base = options.base_url.as_deref().unwrap_or(&recorded_origin);
    if !base.is_empty() {
        http.insert("baseUrl".into(), literal(base));
    }
    // Redirects are not followed unless asked: the recording holds each hop as a request.
    if connection.follow_redirects {
        http.insert("followRedirects".into(), Value::Bool(true));
    }
    connection_settings(&mut http, connection);
    let mut profile = Map::new();
    profile.insert("default".into(), Value::Bool(true));
    profile.insert("http".into(), Value::Object(http));
    // With variables, the think time lives here: one place to change it for the whole script.
    let variables: Vec<(String, String)> = match (&options.think_variables, &options.delay) {
        (Some(names), Delay::Fixed { ms }) if transactions.len() > 1 => {
            vec![(names.fixed.clone(), duration_text(*ms))]
        }
        (Some(names), Delay::Random { min_ms, max_ms } | Delay::Gaussian { min_ms, max_ms })
            if transactions.len() > 1 =>
        {
            vec![
                (names.min.clone(), duration_text(*min_ms)),
                (names.max.clone(), duration_text(*max_ms)),
            ]
        }
        _ => Vec::new(),
    };
    if options.think_variables.is_some() && variables.is_empty() {
        notes.push("think time variables were not written: the recording has a single transaction, so there is no pause to set".into());
    } else if !variables.is_empty() {
        let list: Vec<String> = variables
            .iter()
            .map(|(name, value)| format!("`{name}` ({value})"))
            .collect();
        notes.push(format!("the pause between transactions is set by the profile variables {}; change them there or per profile (durations, e.g. 5s or 1500ms)", list.join(" and ")));
    }
    if !variables.is_empty() {
        profile.insert("variables".into(), literals(&variables));
    }
    plan.insert("profiles".into(), json!({ "recorded": profile }));
    if !groups.is_empty() {
        let sets: Map<String, Value> = groups
            .iter()
            .map(|(name, headers)| (name.clone(), literals(headers)))
            .collect();
        plan.insert("shared".into(), json!({ "headers": sets }));
    }
    let mut recorded: Vec<(String, usize)> = Vec::new();
    let mut taken = options.used_ids.clone();

    let mut steps = Vec::new();
    let mut open_sockets = Vec::new();
    let mut counter = 0;
    let mut previous_wave_end = None::<f64>;
    for (number, transaction) in transactions.iter().enumerate() {
        let mut transaction_delay = None;
        if number > 0 {
            let gap = transaction.gap_ms.round() as u64;
            let range =
                |kind: &str, min: String, max: String| json!({ kind: { "min": min, "max": max } });
            let pause = match &options.delay {
                Delay::None => None,
                Delay::Fixed { .. } if options.think_variables.is_some() => options
                    .think_variables
                    .as_ref()
                    .map(|v| json!(format!("${{{}}}", v.fixed))),
                Delay::Random { .. } if options.think_variables.is_some() => {
                    options.think_variables.as_ref().map(|v| {
                        range(
                            "random",
                            format!("${{{}}}", v.min),
                            format!("${{{}}}", v.max),
                        )
                    })
                }
                Delay::Gaussian { .. } if options.think_variables.is_some() => {
                    options.think_variables.as_ref().map(|v| {
                        range(
                            "gaussian",
                            format!("${{{}}}", v.min),
                            format!("${{{}}}", v.max),
                        )
                    })
                }
                Delay::Fixed { ms } => Some(json!(format!("{ms}ms"))),
                Delay::Random { min_ms, max_ms } => Some(range(
                    "random",
                    format!("{min_ms}ms"),
                    format!("{max_ms}ms"),
                )),
                Delay::Gaussian { min_ms, max_ms } => Some(range(
                    "gaussian",
                    format!("{min_ms}ms"),
                    format!("{max_ms}ms"),
                )),
                Delay::AsRecorded { .. } if gap == 0 => None,
                Delay::AsRecorded { percent: 0 } => Some(json!(format!("{gap}ms"))),
                Delay::AsRecorded { percent } => {
                    let spread = *percent as f64 / 100.0;
                    Some(range(
                        "random",
                        format!("{}ms", (gap as f64 * (1.0 - spread)).max(0.0) as u64),
                        format!("{}ms", (gap as f64 * (1.0 + spread)) as u64),
                    ))
                }
            };
            transaction_delay = pause;
        }
        let mut inner = Vec::new();
        for (wave_number, wave) in waves(&transaction.entries, &correlated)
            .into_iter()
            .enumerate()
        {
            let mut requests = Vec::new();
            for entry in &wave {
                counter += 1;
                if let Some(mut step) = socket_steps.remove(&entry.index) {
                    let connect_kind = if step.get("sseConnect").is_some() {
                        "sseConnect"
                    } else {
                        "wsConnect"
                    };
                    if let Some(connect) = step.get_mut(connect_kind)
                        && options.record_ids
                    {
                        let rec = record_id(entry, &mut taken);
                        connect["id"] = json!(rec);
                        recorded.push((rec, entry.index));
                    }
                    let (method, options) = step.as_object().unwrap().iter().next().unwrap();
                    // WebSocket frames are singleton waves. Keep the recorded idle time
                    // after the preceding work, unless the transaction already has a pause.
                    if matches!(method.as_str(), "wsSend" | "wsClose")
                        && (wave_number > 0 || transaction_delay.is_none())
                        && let Some(end) = previous_wave_end
                    {
                        let gap = (entry.start_ms - end).max(0.0).round() as u64;
                        if gap > 0 {
                            inner.push(json!({"think":format!("{gap}ms")}));
                        }
                    }
                    match method.as_str() {
                        "wsConnect" => open_sockets.push(("wsClose", options["socketId"].clone())),
                        "sseConnect" => {
                            open_sockets.push(("sseClose", options["socketId"].clone()))
                        }
                        "wsClose" => open_sockets.retain(|(_, id)| id != &options["socketId"]),
                        _ => {}
                    }
                    let fields = options
                        .as_object()
                        .unwrap()
                        .iter()
                        .map(|(key, value)| {
                            if matches!(key.as_str(), "payload" | "body") && value.is_array() {
                                format!("{key}: new Uint8Array({value})")
                            } else {
                                format!("{key}: {value}")
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    requests.push(
                        json!({"script":{"inline":format!("await vu.{method}({{ {fields} }});")}}),
                    );
                    continue;
                }
                let rec = options.record_ids.then(|| record_id(entry, &mut taken));
                let sets: Vec<&(String, Vec<(String, String)>)> = chains
                    .get(&entry.index)
                    .into_iter()
                    .flatten()
                    .map(|&set| &groups[set])
                    .collect();
                requests.push(json!({ "request": request(entry, counter, options, connection, &correlated, if base.is_empty() { "" } else { &recorded_origin }, &sets, rec.as_deref(), &mut files, &mut notes) }));
                recorded.extend(rec.map(|id| (id, entry.index)));
            }
            for entry in &wave {
                previous_wave_end =
                    Some(previous_wave_end.map_or(entry.end_ms, |end| end.max(entry.end_ms)));
            }
            if wave.len() > 1 {
                inner.push(json!({ "parallel": { "steps": requests } }));
            } else {
                inner.extend(requests);
            }
        }
        let mut step = Map::new();
        step.insert("name".into(), literal(&transaction.name));
        if let Some(delay) = transaction_delay {
            step.insert("delay".into(), delay);
        }
        step.insert("steps".into(), Value::Array(inner));
        steps.push(json!({ "transaction": step }));
    }
    // A browser often still has live connections when the operator stops capture.
    // Finish their close handshakes before the next iteration or the VU tears down.
    for (close, socket_id) in open_sockets {
        steps.push(
            json!({"script":{"inline":format!("await vu.{close}({{ socketId: {socket_id} }});")}}),
        );
    }
    plan.insert(
        "flows".into(),
        json!({ "recorded": { "name": literal(&options.name), "steps": steps } }),
    );
    let plan = Value::Object(plan);
    Converted {
        plan,
        files,
        notes,
        requests: counter,
        transactions: transactions.len(),
        correlations: correlated.applied.correlations,
        recorded,
        variables,
    }
}

/// The profile's `http` settings beyond the base URL and redirects.
fn connection_settings(http: &mut Map<String, Value>, c: &Connection) {
    if let Some(ms) = c.connect_timeout_ms {
        http.insert("connectTimeout".into(), json!(format!("{ms}ms")));
    }
    if let Some(ms) = c.response_timeout_ms {
        http.insert("responseTimeout".into(), json!(format!("{ms}ms")));
    }
    // `auto` is the default and is left out.
    if let Some(version) = c.version.as_ref().filter(|v| v.as_str() != "auto") {
        http.insert("version".into(), json!(version));
    }
    if let Some(proxy) = &c.proxy {
        let mut setting = Map::new();
        setting.insert("url".into(), literal(&proxy.url));
        if let Some(user) = &proxy.username {
            setting.insert("username".into(), literal(user));
        }
        if let Some(password) = &proxy.password {
            setting.insert("password".into(), literal(password));
        }
        if !proxy.exclude.is_empty() {
            setting.insert(
                "exclude".into(),
                proxy.exclude.iter().map(|host| literal(host)).collect(),
            );
        }
        http.insert("proxy".into(), Value::Object(setting));
    }
    if !c.hosts.is_empty() {
        http.insert("hosts".into(), literals(&c.hosts));
    }
    if !c.auth.is_empty() {
        let auth = c.auth.iter().map(|auth| {
            let mut setting = Map::new();
            setting.insert("url".into(), literal(&auth.url));
            setting.insert("username".into(), literal(&auth.username));
            setting.insert("password".into(), literal(&auth.password));
            if auth.digest {
                setting.insert("mechanism".into(), json!("digest"));
            }
            Value::Object(setting)
        });
        http.insert("auth".into(), auth.collect());
    }
    if let Some((cert, key)) = &c.client_certificate {
        http.insert(
            "clientCertificate".into(),
            json!({ "cert": literal(cert), "key": literal(key) }),
        );
    }
}

/// A recorded request as a plan request.
#[allow(clippy::too_many_arguments)]
fn request(
    entry: &Entry,
    counter: usize,
    options: &Options,
    connection: &Connection,
    correlated: &Correlated,
    base: &str,
    used: &[&(String, Vec<(String, String)>)],
    rec: Option<&str>,
    files: &mut Vec<(String, Vec<u8>)>,
    notes: &mut Vec<String>,
) -> Value {
    use crate::correlate::Context::{Decoded, Raw};
    let (origin, rest) = split_url(&entry.url);
    let rest = rest.split('#').next().unwrap_or(rest);
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let has_body = matches!(entry.method.as_str(), "POST" | "PUT" | "PATCH" | "DELETE");
    let mut name = if options.add_index {
        format!("{path}-{counter:03}")
    } else {
        path.to_owned()
    };
    if entry.method == "OPTIONS" {
        name.push_str("_preflight");
    }
    // Query parameters become a table, unless the request has a body (then they stay in the
    // path, as recorded) or a name repeats (a table cannot hold that).
    let pairs: Vec<(String, String)> = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| p.split_once('=').unwrap_or((p, "")))
        .map(|(k, v)| (percent_decode(k), percent_decode(v)))
        .collect();
    let unique = pairs
        .iter()
        .map(|(k, _)| k)
        .collect::<std::collections::HashSet<_>>()
        .len()
        == pairs.len();
    let as_table = !has_body && unique && !pairs.is_empty();
    let target = if as_table || query.is_empty() {
        path.to_owned()
    } else {
        format!("{path}?{query}")
    };
    let recorded = if origin == base {
        target.clone()
    } else {
        format!("{origin}{target}")
    };
    let address = correlated.text(entry, &recorded, Raw);
    let mut out = Map::new();
    // A request is named after its path; a name is written only when it says more, or when
    // the address holds a variable: unnamed, such a request would get a result name per value.
    if name != path || address != recorded {
        out.insert("name".into(), literal(&name));
    }
    if entry.method != "GET" {
        out.insert("method".into(), json!(entry.method));
    }
    out.insert(
        if origin == base { "path" } else { "url" }.into(),
        json!(address),
    );
    if as_table {
        let table: Map<String, Value> = pairs
            .iter()
            .map(|(key, value)| (escape(key), json!(correlated.text(entry, value, Decoded))))
            .collect();
        out.insert("query".into(), Value::Object(table));
    }

    let post = entry.post.as_ref();
    let multipart = post.is_some_and(|p| is_multipart(&p.mime));
    let form = post.is_some_and(|p| {
        p.mime
            .to_ascii_lowercase()
            .starts_with("application/x-www-form-urlencoded")
    });
    let keep_recorded_body = multipart
        && options.uploads == Uploads::RecordedBody
        && post.is_some_and(|p| p.text.is_some());
    let structured_multipart =
        multipart && !keep_recorded_body && post.is_some_and(|p| !p.params.is_empty());
    let form_fields: Option<Vec<(String, String)>> = post.filter(|_| form).map(|p| {
        if !p.params.is_empty() {
            p.params
                .iter()
                .map(|x| (x.name.clone(), x.value.clone()))
                .collect()
        } else {
            p.text
                .as_deref()
                .unwrap_or("")
                .split('&')
                .filter(|x| !x.is_empty())
                .map(|x| x.split_once('=').unwrap_or((x, "")))
                .map(|(k, v)| (percent_decode(k), percent_decode(v)))
                .collect()
        }
    });
    let form_table = form_fields.as_ref().filter(|f| {
        !f.is_empty()
            && f.iter()
                .map(|(k, _)| k)
                .collect::<std::collections::HashSet<_>>()
                .len()
                == f.len()
    });

    if !used.is_empty() {
        out.insert(
            "useHeaders".into(),
            used.iter().map(|(name, _)| json!(name)).collect(),
        );
    }
    // The request's `id` (docs/TYPESCRIPT.md#requests), after the target and the header sets.
    if let Some(rec) = rec {
        out.insert("id".into(), literal(rec));
    }
    // What the sets send, the later set winning; the request writes what differs from that.
    let mut from_sets: HashMap<&str, &str> = HashMap::new();
    for (_, set) in used {
        from_sets.extend(set.iter().map(|(n, v)| (n.as_str(), v.as_str())));
    }
    let headers: Vec<(String, &String)> = entry
        .headers
        .iter()
        .filter(|(n, _)| exportable_in(n, connection))
        .map(|(n, v)| (n.to_ascii_lowercase(), v))
        .filter(|(n, v)| from_sets.get(n.as_str()) != Some(&v.as_str()))
        // The engine writes the Content-Type of structured bodies itself.
        .filter(|(n, _)| !(n == "content-type" && (structured_multipart || form_table.is_some())))
        .collect();
    if !headers.is_empty() {
        let mut map = Map::new();
        for (name, value) in headers {
            map.insert(escape(&name), json!(correlated.text(entry, value, Raw)));
        }
        out.insert("headers".into(), Value::Object(map));
    }

    if let Some(post) = post {
        if structured_multipart {
            let mut body = Map::new();
            let fields: Vec<&Param> = post
                .params
                .iter()
                .filter(|p| p.file_name.is_none())
                .collect();
            if !fields.is_empty() {
                let mut map = Map::new();
                for field in fields {
                    map.insert(
                        escape(&field.name),
                        json!(correlated.text(entry, &field.value, Decoded)),
                    );
                }
                body.insert("fields".into(), Value::Object(map));
            }
            let uploads: Vec<&Param> = post
                .params
                .iter()
                .filter(|p| p.file_name.is_some())
                .collect();
            if !uploads.is_empty() {
                let mut list = Vec::new();
                for upload in uploads {
                    let file_name = upload.file_name.clone().unwrap_or_default();
                    let safe: String = file_name
                        .chars()
                        .map(|c| {
                            if c.is_ascii_alphanumeric() || "._-".contains(c) {
                                c
                            } else {
                                '_'
                            }
                        })
                        .collect();
                    let relative = format!(
                        "files/{}",
                        if safe.is_empty() {
                            format!("upload-{counter}")
                        } else {
                            safe
                        }
                    );
                    if options.uploads == Uploads::SaveFiles {
                        if upload.value.is_empty() {
                            notes.push(format!("the recording does not contain the content of `{file_name}`; put the file at `{relative}` before running"));
                        } else if !files.iter().any(|(path, _)| *path == relative) {
                            files.push((relative.clone(), upload.value.clone().into_bytes()));
                        }
                    } else {
                        notes.push(format!("`{relative}` is referenced but not saved; supply the file before running"));
                    }
                    let mut file = Map::new();
                    file.insert("name".into(), literal(&upload.name));
                    file.insert("file".into(), literal(&relative));
                    file.insert("filename".into(), literal(&file_name));
                    if let Some(content_type) =
                        upload.content_type.as_deref().filter(|c| !c.is_empty())
                    {
                        file.insert("contentType".into(), literal(content_type));
                    }
                    list.push(Value::Object(file));
                }
                body.insert("files".into(), Value::Array(list));
            }
            out.insert("body".into(), json!({ "multipart": body }));
        } else if let Some(fields) = form_table {
            let mut map = Map::new();
            for (key, value) in fields {
                map.insert(escape(key), json!(correlated.text(entry, value, Decoded)));
            }
            out.insert("body".into(), json!({ "form": map }));
        } else if let Some(body) = post.text.as_deref().filter(|t| !t.is_empty()) {
            let content_type = entry
                .headers
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case("content-type"))
                .map(|(_, v)| v.as_str());
            let templated = correlated.text(entry, body, Raw);
            if let Some(json) = content_type
                .filter(|c| says_json(c))
                .and_then(|_| exact_json(body, &templated))
            {
                // The content type is written with the headers as recorded, so the request sends it unchanged.
                out.insert("body".into(), json!({ "json": json }));
            } else {
                // The body is sent exactly as it was recorded.
                out.insert("body".into(), json!(templated));
            }
        }
    }
    if let Some(extracts) = correlated.applied.extracts.get(&correlated.position(entry)) {
        let mut map = Map::new();
        for (name, extract) in extracts.iter().cloned() {
            map.insert(name, extract);
        }
        out.insert("extract".into(), Value::Object(map));
    }
    if options.ignore_errors && entry.status >= 400 {
        out.insert("assert".into(), json!([{ "status": entry.status }]));
    }
    Value::Object(out)
}

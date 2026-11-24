//! The recording as a plan: transactions, waves of parallel requests, sockets and pauses.
use super::correlation::{Correlated, exchanges};
use super::headers::header_sets;
use super::request::request;
use super::streams::stream_events;
use super::{
    Connection, Converted, Delay, Entry, Har, Options, duration_text, for_replay, kept, literal,
    literals, split_url,
};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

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
        let segment = crate::percent::decode_component(segment).to_ascii_lowercase();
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
        if !current.is_empty()
            && (entry.start_ms > boundary
                || follows_redirect
                || needs_earlier
                || entry
                    .preflight
                    .is_some_and(|p| current.iter().any(|e| e.index == p)))
        {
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

pub fn convert(har: &Har, options: &Options) -> Converted {
    let recorded_options: HashMap<_, _> = har
        .entries
        .iter()
        .filter(|entry| entry.method == "OPTIONS")
        .map(|entry| (entry.index, entry))
        .collect();
    let replay = for_replay(har, options);
    let har = replay.as_ref();
    let (kept, mut notes) = kept(har, options);
    let paired = kept.iter().filter(|e| e.preflight.is_some()).count();
    if paired > 0 && !options.separate_preflights {
        notes.push(format!(
            "Enabled preflight on {paired} matching HTTP request(s)."
        ));
    }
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
        let transaction_delay = (number > 0)
            .then(|| pause(options, transaction.gap_ms.round() as u64))
            .flatten();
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
                let mut fields = request(
                    entry,
                    counter,
                    options,
                    connection,
                    &correlated,
                    if base.is_empty() {
                        ""
                    } else {
                        &recorded_origin
                    },
                    &sets,
                    rec.as_deref(),
                    &mut files,
                    &mut notes,
                );
                if !options.separate_preflights
                    && let Some(probe) = entry.preflight.and_then(|id| recorded_options.get(&id))
                {
                    fields["preflight"] = json!(true);
                    fields["preflightCors"] = super::preflight::recorded_cors(probe);
                }
                requests.push(json!({"request": fields}));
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

/// The pause before a transaction that came `gap` milliseconds after the one before it, in
/// the form `options` asks for; with think-time variables, made of those.
fn pause(options: &Options, gap: u64) -> Option<Value> {
    let range = |kind: &str, min: String, max: String| json!({ kind: { "min": min, "max": max } });
    let variable = |name: &str| format!("${{{name}}}");
    match (&options.delay, &options.think_variables) {
        (Delay::None, _) => None,
        (Delay::Fixed { .. }, Some(v)) => Some(json!(variable(&v.fixed))),
        (Delay::Random { .. }, Some(v)) => {
            Some(range("random", variable(&v.min), variable(&v.max)))
        }
        (Delay::Gaussian { .. }, Some(v)) => {
            Some(range("gaussian", variable(&v.min), variable(&v.max)))
        }
        (Delay::Fixed { ms }, None) => Some(json!(format!("{ms}ms"))),
        (Delay::Random { min_ms, max_ms }, None) => Some(range(
            "random",
            format!("{min_ms}ms"),
            format!("{max_ms}ms"),
        )),
        (Delay::Gaussian { min_ms, max_ms }, None) => Some(range(
            "gaussian",
            format!("{min_ms}ms"),
            format!("{max_ms}ms"),
        )),
        (Delay::AsRecorded { .. }, _) if gap == 0 => None,
        (Delay::AsRecorded { percent: 0 }, _) => Some(json!(format!("{gap}ms"))),
        (Delay::AsRecorded { percent }, _) => {
            let spread = *percent as f64 / 100.0;
            Some(range(
                "random",
                format!("{}ms", (gap as f64 * (1.0 - spread)).max(0.0) as u64),
                format!("{}ms", (gap as f64 * (1.0 + spread)) as u64),
            ))
        }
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

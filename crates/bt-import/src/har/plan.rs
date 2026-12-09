//! The recording as a plan: transactions, waves of parallel requests, sockets and pauses.
use super::correlation::{Correlated, exchanges};
use super::headers::header_sets;
use super::request::request;
use super::streams::stream_events;
use super::{
    Connection, Converted, Delay, Entry, Har, Options, Outside, duration_text, for_replay, kept,
    literal, literals, split_url,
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

pub(super) struct Transaction<'a> {
    pub(super) id: String,
    pub(super) name: String,
    /// From the end of the own requests of the transaction before.
    gap_ms: f64,
    /// Sent before the first transaction started.
    pub(super) before: Vec<&'a Entry>,
    pub(super) entries: Vec<&'a Entry>,
    /// Sent outside every transaction, after this one ended.
    pub(super) after: Vec<&'a Entry>,
}

/// The transactions of a timeline: the recorder's markers when present, otherwise a new one
/// after an idle gap. A request marked as sent outside a transaction goes before or after the
/// own requests of the transaction its marker names (made when it has none), so the pause
/// before the next transaction counts from the end of the own requests.
pub(super) fn transactions<'a>(timeline: &[&'a Entry], options: &Options) -> Vec<Transaction<'a>> {
    let explicit = timeline.iter().any(|e| !e.transaction_id.trim().is_empty());
    let idle_ms = options.idle_seconds as f64 * 1000.0;
    let mut transactions: Vec<Transaction> = Vec::new();
    let mut previous_end: Option<f64> = None;
    let mut current_id: Option<String> = None;
    let start = |transactions: &mut Vec<Transaction<'a>>,
                 entry: &Entry,
                 id: String,
                 previous_end: Option<f64>| {
        let number = transactions.len() + 1;
        let named = entry.transaction_name.trim();
        let name = if explicit && !named.is_empty() {
            named.to_owned()
        } else {
            format!("{number:02}_Transaction")
        };
        transactions.push(Transaction {
            id,
            name,
            gap_ms: previous_end
                .map(|end| (entry.start_ms - end).max(0.0))
                .unwrap_or(0.0),
            before: Vec::new(),
            entries: Vec::new(),
            after: Vec::new(),
        });
    };
    for &entry in timeline {
        if explicit && let Some(outside) = entry.outside {
            let id = entry.transaction_id.clone();
            let found = match outside {
                Outside::Before => transactions.iter().position(|t| t.id == id),
                Outside::After => transactions.iter().rposition(|t| t.id == id),
            };
            let at = found.unwrap_or_else(|| {
                start(&mut transactions, entry, id.clone(), previous_end);
                current_id = Some(id);
                transactions.len() - 1
            });
            let last = at + 1 == transactions.len();
            let transaction = &mut transactions[at];
            match outside {
                Outside::Before => transaction.before.push(entry),
                Outside::After => transaction.after.push(entry),
            }
            // A transaction of outside requests only is a step of its own: the next pause
            // counts from its end.
            if transaction.entries.is_empty() && last {
                previous_end = Some(previous_end.map_or(entry.end_ms, |end| end.max(entry.end_ms)));
            }
            continue;
        }
        let (new_one, id) = if explicit {
            let id = if entry.transaction_id.trim().is_empty() {
                current_id.clone().unwrap_or_else(|| "unassigned-1".into())
            } else {
                entry.transaction_id.clone()
            };
            (current_id.as_deref() != Some(&id), id)
        } else {
            (
                transactions.is_empty()
                    || previous_end.is_some_and(|end| entry.start_ms - end > idle_ms),
                String::new(),
            )
        };
        if new_one {
            start(&mut transactions, entry, id.clone(), previous_end);
        }
        if explicit {
            current_id = Some(id);
        }
        transactions
            .last_mut()
            .expect("a transaction")
            .entries
            .push(entry);
        previous_end = Some(previous_end.map_or(entry.end_ms, |end| end.max(entry.end_ms)));
    }
    transactions
}

/// The comment before the requests sent outside a transaction.
fn outside_comment(outside: Outside, transaction: &str) -> String {
    match outside {
        Outside::After => format!(
            "Captured outside a transaction: the browser sent the following requests after \"{transaction}\" ended."
        ),
        Outside::Before => format!(
            "Captured outside a transaction: the browser sent the following requests before \"{transaction}\" started."
        ),
    }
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
/// in it, and the target of a redirect, a request sending a value extracted in the wave and a
/// resource whose initiator is in the wave always start a new one.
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
        // A resource the document or script still in this wave asked for waits for it.
        let initiated = entry
            .initiator
            .as_ref()
            .is_some_and(|url| current.iter().any(|e| e.url == *url));
        if !current.is_empty()
            && (entry.start_ms > boundary
                || follows_redirect
                || needs_earlier
                || initiated
                // Its cookie steps go right before it: after everything that started earlier.
                || !entry.set_cookies.is_empty()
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
    if let Some(validation) = &har.validation {
        notes.extend(validation.notes.iter().cloned());
    }
    let connection = &har.connection;
    let mut correlated = Correlated {
        position: kept.iter().enumerate().map(|(p, e)| (e.index, p)).collect(),
        ..Default::default()
    };
    let (mut socket_steps, events) = stream_events(options, har, &kept, &mut notes);
    let mut timeline = kept.clone();
    timeline.extend(events.iter());
    timeline.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
    let transactions = transactions(&timeline, options);

    let exchanges = exchanges(&kept, connection);
    let inputs = super::inputs::proposals(har, &kept, &transactions, &exchanges);
    let choice = &options.correlation;
    let chosen_inputs: Vec<_> = inputs.iter().filter(|p| choice.applies(p)).collect();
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
        let mut proposals = crate::correlate::propose(&exchanges, &rules);
        super::inputs::prefer(&chosen_inputs, &mut proposals);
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
    correlated.applied.inputs = super::inputs::substitutions(&chosen_inputs);
    let reads = super::inputs::reads(har, &transactions, &chosen_inputs);
    super::inputs::notes(har, &inputs, &chosen_inputs, &mut notes);
    if har.validation.as_ref().is_some_and(|v| !v.think_time)
        && matches!(options.delay, Delay::AsRecorded { .. })
        && transactions.len() > 1
    {
        notes.push("the pauses between transactions are the gaps of the validation, which skips `vu.sleep`: they are execution and browser time, not think time; choose a fixed or random delay to model a person".into());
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

    // Requests whose path names requests of two hosts: those not to the base get their host
    // in the name.
    let base_host = super::host_of(&recorded_origin);
    let mut hosts_of: HashMap<String, std::collections::BTreeSet<String>> = HashMap::new();
    let mut named: Vec<(usize, String, String)> = Vec::new();
    for entry in kept
        .iter()
        .filter(|e| e.websocket.is_none() && e.sse.is_none())
    {
        let readable = bt_plan::request_name::request_name(&super::escape(&entry.url));
        hosts_of
            .entry(readable.name.clone())
            .or_default()
            .insert(entry.host.clone());
        named.push((entry.index, readable.name, entry.host.clone()));
    }
    let labelled: std::collections::HashSet<usize> = named
        .into_iter()
        .filter(|(_, name, host)| *host != base_host && hosts_of[name].len() > 1)
        .map(|(index, _, _)| index)
        .collect();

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
    let mut set_literally: Vec<String> = Vec::new();
    let mut open_sockets = Vec::new();
    let mut counter = 0;
    let mut previous_wave_end = None::<f64>;
    for (number, transaction) in transactions.iter().enumerate() {
        let transaction_delay = (number > 0)
            .then(|| pause(options, transaction.gap_ms.round() as u64))
            .flatten();
        let mut inner: Vec<Value> = Vec::new();
        // Each data-file read before the first wave with a request sent at or after it.
        let mut pending = reads.get(&number).cloned().unwrap_or_default();
        pending.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut wave_number = 0;
        for (outside, entries) in [
            (Some(Outside::Before), &transaction.before),
            (None, &transaction.entries),
            (Some(Outside::After), &transaction.after),
        ] {
            let mut part = Vec::new();
            for wave in waves(entries, &correlated) {
                let latest = wave
                    .iter()
                    .map(|e| e.start_ms)
                    .fold(f64::NEG_INFINITY, f64::max);
                while pending.first().is_some_and(|(at, _)| *at <= latest) {
                    part.push(pending.remove(0).1);
                }
                // The cookie steps of the wave's first request (only the first has any), in
                // their recorded order, each run of removals or sets under its comment.
                let mut runs: Vec<(bool, Vec<Value>)> = Vec::new();
                for entry in &wave {
                    for cookie in &entry.set_cookies {
                        let step = if cookie.removed {
                            super::inputs::cookie_call(cookie, "")
                        } else {
                            let (value, literal) = super::inputs::cookie_value(
                                &correlated.text(
                                    entry,
                                    &cookie.value,
                                    crate::correlate::Context::Raw,
                                ),
                                &cookie.value,
                                &chosen_inputs,
                            );
                            if literal {
                                set_literally.push(cookie.name.clone());
                            }
                            super::inputs::cookie_call(cookie, &value)
                        };
                        let step = json!({"script": {"inline": step}});
                        match runs.last_mut() {
                            Some((removed, steps)) if *removed == cookie.removed => {
                                steps.push(step)
                            }
                            _ => runs.push((cookie.removed, vec![step])),
                        }
                    }
                }
                for (removed, steps) in runs {
                    let name = if removed {
                        "Removed by the page's script in the browser."
                    } else {
                        "Set by the page's script in the browser, not by a response."
                    };
                    part.push(json!({ "group": { "name": name, "steps": steps } }));
                }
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
                                part.push(json!({"think":format!("{gap}ms")}));
                            }
                        }
                        match method.as_str() {
                            "wsConnect" => {
                                open_sockets.push(("wsClose", options["socketId"].clone()))
                            }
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
                                format!(
                                    "{key}: {}",
                                    super::inputs::stream_field(key, value, &chosen_inputs)
                                )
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
                        labelled.contains(&entry.index),
                        &sets,
                        rec.as_deref(),
                        &mut files,
                        &mut notes,
                    );
                    if !options.separate_preflights
                        && let Some(probe) =
                            entry.preflight.and_then(|id| recorded_options.get(&id))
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
                    part.push(json!({ "parallel": { "steps": requests } }));
                } else {
                    part.extend(requests);
                }
                wave_number += 1;
            }
            match outside {
                // One comment before the group, which the TypeScript writes as its steps.
                Some(outside) if !part.is_empty() => inner.push(json!({ "group": {
                    "name": outside_comment(outside, &transaction.name),
                    "steps": part,
                }})),
                _ => inner.extend(part),
            }
        }
        inner.extend(pending.into_iter().map(|(_, step)| step));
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
    set_literally.sort();
    set_literally.dedup();
    if !set_literally.is_empty() {
        notes.push(format!(
            "{} cookie(s) the page's script set are set with their recorded values: {}",
            set_literally.len(),
            set_literally.join(", ")
        ));
    }
    let mut plan = Value::Object(plan);
    super::inputs::no_tokens(har, &mut plan, &files, &mut notes);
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

/// Recorded pauses shorter than this are left out.
const MIN_RECORDED_PAUSE_MS: u64 = 100;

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
        // A gap this short is the browser's own pace, not a person thinking.
        (Delay::AsRecorded { .. }, _) if gap < MIN_RECORDED_PAUSE_MS => None,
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

//! Identify browser CORS preflights before building transactions and header sets.
use super::Entry;
use serde_json::Value;
use std::collections::HashMap;

fn header<'a>(entry: &'a Entry, name: &str) -> Option<&'a str> {
    entry
        .headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim())
}

/// Only the probe can distinguish author-supplied headers from browser additions such
/// as DevTools' Cache-Control. An absent requested-header list is meaningful too.
pub(super) fn recorded_cors(probe: &Entry) -> Value {
    let names: Vec<_> = probe
        .headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("access-control-request-headers"))
        .flat_map(|(_, value)| value.split(','))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(super::literal)
        .collect();
    let mut cors = serde_json::json!({"requestHeaders": names});
    if let Some(origin) = header(probe, "origin") {
        cors["origin"] = super::literal(origin);
    }
    cors
}

fn sent_http(entry: &Entry) -> bool {
    !entry.streaming
        && entry.sse.is_none()
        && !entry.from_cache
        && (entry.has_timing || entry.has_server_ip)
}

/// Prefer the browser's initiator request ID. Without a usable ID, require one compatible
/// exchange near the OPTIONS. Browsers can start the main HAR timer while waiting for OPTIONS.
pub(super) fn match_entries(entries: &mut [Entry], raw: &[Value]) {
    let mut targets: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut by_id: HashMap<&str, Vec<usize>> = HashMap::new();
    for (pos, entry) in entries.iter().enumerate() {
        if entry.method != "OPTIONS" && sent_http(entry) {
            targets.entry(&entry.url).or_default().push(pos);
            if let Some(id) = raw[entry.index]["_requestId"].as_str() {
                by_id.entry(id).or_default().push(pos);
            }
        }
    }
    let mut matches: HashMap<usize, Vec<usize>> = HashMap::new();
    for probe in entries
        .iter()
        .filter(|e| e.method == "OPTIONS" && (200..300).contains(&e.status) && sent_http(e))
    {
        let method = header(probe, "access-control-request-method");
        let node = &raw[probe.index];
        if method.is_none()
            && probe.resource_type != "preflight"
            && node["_initiator"]["type"] != "preflight"
        {
            continue;
        }
        let Some(targets) = targets.get(probe.url.as_str()) else {
            continue;
        };
        let link = node["_initiator"]["requestId"].as_str();
        let linked = link.and_then(|id| by_id.get(id));
        let possible = if let Some(linked) = linked {
            linked.as_slice()
        } else {
            // A long idle gap is insufficient evidence of a pair. The entries for each
            // URL are already sorted by start time, including for busy endpoints.
            let first = targets.partition_point(|&p| entries[p].start_ms < probe.start_ms - 1000.0);
            let end = targets.partition_point(|&p| entries[p].start_ms <= probe.end_ms + 1000.0);
            &targets[first..end]
        };
        let mut candidates = possible.iter().copied().filter(|&pos| {
            let main = &entries[pos];
            let recorded = &raw[main.index];
            if main.url != probe.url
                || method.is_some_and(|method| !method.eq_ignore_ascii_case(&main.method))
                || main.transaction_id != probe.transaction_id
                || node["pageref"] != recorded["pageref"]
                || header(probe, "origin")
                    .zip(header(main, "origin"))
                    .is_some_and(|(a, b)| a != b)
            {
                return false;
            }
            if let Some((link, id)) = link.zip(recorded["_requestId"].as_str()) {
                return link == id;
            }
            main.end_ms >= probe.end_ms
        });
        if let Some(pos) = candidates.next()
            && candidates.next().is_none()
        {
            matches.entry(pos).or_default().push(probe.index);
        }
    }
    for (pos, probes) in matches {
        if let [probe] = probes.as_slice() {
            entries[pos].preflight = Some(*probe);
        }
    }
}

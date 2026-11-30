//! Reading a HAR file: its entries, sorted by when they started.
use super::{Connection, Entry, Har, Input, Outside, Param, Post, ScriptCookie, Validation};
use crate::Error;
use serde_json::Value;

pub(super) fn text(value: &Value) -> String {
    value.as_str().unwrap_or("").to_owned()
}

/// A HAR list of `name` and `value` objects as pairs.
fn pairs(list: &Value) -> Vec<(String, String)> {
    list.as_array()
        .map(|h| {
            h.iter()
                .map(|x| (text(&x["name"]), text(&x["value"])))
                .collect()
        })
        .unwrap_or_default()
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

pub fn parse(json: &str) -> Result<Har, Error> {
    from_root(&root(json)?)
}

/// The HAR file as JSON: what [`from_root`] reads and the store of recordings is made from.
pub fn root(json: &str) -> Result<Value, Error> {
    serde_json::from_str(json).map_err(|e| Error::NotAHar {
        detail: e.to_string(),
    })
}

pub fn from_root(root: &Value) -> Result<Har, Error> {
    let list = root["log"]["entries"]
        .as_array()
        .ok_or_else(|| Error::NotAHar {
            detail: "it has no log.entries".into(),
        })?;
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
                                source_file: None,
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
            preflight: None,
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
            headers: pairs(&request["headers"]),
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
            response_headers: pairs(&response["headers"]),
            response_mime: text(&response["content"]["mimeType"]),
            response_body: response_text(&response["content"]),
            resource_type: resource,
            initiator: initiator_url(&node["_initiator"]),
            outside: outside_of(recorder),
            set_cookies: recorder["setCookies"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|c| c["name"].is_string())
                .map(|c| ScriptCookie {
                    name: text(&c["name"]),
                    value: text(&c["value"]),
                    domain: text(&c["domain"]).trim_start_matches('.').to_owned(),
                    path: c["path"].as_str().unwrap_or("/").to_owned(),
                    secure: c["secure"] == true,
                    removed: c["removed"] == true,
                })
                .collect(),
        });
    }
    entries.sort_by(|a, b| {
        a.start_ms
            .total_cmp(&b.start_ms)
            .then(a.index.cmp(&b.index))
    });
    super::preflight::match_entries(&mut entries, list);
    Ok(Har {
        entries,
        connection: Connection::default(),
        validation: validation(&root["log"]["_breaktest"]),
    })
}

/// Where a marker puts a request sent outside every transaction.
pub(super) fn outside_of(marker: &Value) -> Option<Outside> {
    match (marker["outside"] == true, marker["before"] == true) {
        (true, true) => Some(Outside::Before),
        (true, false) => Some(Outside::After),
        _ => None,
    }
}

/// The document or script that sent a request: `_initiator.url` (a parser), else the first
/// script on its call stack, as Chrome writes it.
fn initiator_url(initiator: &Value) -> Option<String> {
    if let Some(url) = initiator["url"].as_str().filter(|u| !u.is_empty()) {
        return Some(url.to_owned());
    }
    let mut stack = &initiator["stack"];
    while stack.is_object() {
        if let Some(url) = stack["callFrames"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|frame| frame["url"].as_str())
            .find(|url| !url.is_empty())
        {
            return Some(url.to_owned());
        }
        stack = &stack["parent"];
    }
    None
}

/// `log._breaktest` of a HAR made of a browser validation.
fn validation(node: &Value) -> Option<Validation> {
    if node["source"] != "validation" {
        return None;
    }
    let values = |values: &Value| -> Vec<(String, String)> {
        values
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(name, value)| value.as_str().map(|v| (name.clone(), v.to_owned())))
            .collect()
    };
    let inputs = node["inputs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|input| match input["source"].as_str()? {
            "variables" => Some(Input::Variables {
                values: values(&input["values"]),
            }),
            "data" => Some(Input::Data {
                file: text(&input["file"]),
                options: input["options"].as_object().cloned().unwrap_or_default(),
                transaction_id: text(&input["transactionId"]),
                at_ms: input["startedDateTime"].as_str().and_then(timestamp_ms),
                values: values(&input["values"]),
            }),
            "secret" => Some(Input::Secret {
                name: text(&input["name"]),
                token: input["token"]
                    .as_str()
                    .filter(|t| !t.is_empty())?
                    .to_owned(),
            }),
            _ => None,
        })
        .collect();
    Some(Validation {
        flow_id: text(&node["flowId"]),
        flow_name: text(&node["flowName"]),
        think_time: node["thinkTime"] == true,
        inputs,
        notes: node["notes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| n.as_str().map(str::to_owned))
            .collect(),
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

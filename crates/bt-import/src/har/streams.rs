//! WebSocket and server-sent event exchanges as socket steps among the requests.
use super::parse::{base64_decode, text};
use super::{Entry, Har, Options, exportable, http_origin, split_url};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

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

/// The transaction of a recorded message: the recorder's marker on it, else that of the last
/// kept request that started before it.
fn place(event: &mut Entry, message: &Value, kept: &[&Entry]) {
    event.set_cookies.clear();
    if let Some(marker) = message.get("_breaktest") {
        event.transaction_id = text(&marker["transactionId"]);
        event.transaction_name = text(&marker["transactionName"]);
        event.outside = super::parse::outside_of(marker);
    } else if let Some(last) = kept
        .iter()
        .rev()
        .find(|other| other.start_ms <= event.start_ms)
    {
        event.transaction_id = last.transaction_id.clone();
        event.transaction_name = last.transaction_name.clone();
        event.outside = last.outside;
    }
}

pub(super) fn stream_events(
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
                // As an outgoing WebSocket message: the transaction of the work it arrived during,
                // not that of a connect made long before.
                place(&mut event, m, kept);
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
            place(&mut event, m, kept);
            socket_steps.insert(event.index, json!({action:opt}));
            events.push(event);
        }
    }
    (socket_steps, events)
}

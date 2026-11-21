//! Inspect each frame as the downstream client polls it. Dropping a browser
//! connection also drops the upstream body, including a completely idle stream.
use super::*;
use bt_plan::sse::{DEFAULT_EVENT_BYTES, Decoder, Event, QUEUE_BYTES, QUEUE_EVENTS};
use futures_util::stream;
use http_body_util::StreamBody;

/// Save the handshake before the first event arrives so an idle stream is recordable.
pub(super) fn record_open(
    shared: &Shared,
    parts: &http::request::Parts,
    url: &str,
    host: &str,
    body: &[u8],
    started_wall: u128,
    started: Instant,
    version: &str,
    response_headers: &http::HeaderMap,
) -> usize {
    let mut request = json!({
        "method": parts.method.as_str(), "url":url, "httpVersion":format!("{:?}", parts.version),
        "headers":header_list(&parts.headers), "headersSize":-1, "bodySize":body.len(), "queryString":[], "cookies":[]
    });
    if !body.is_empty() {
        let mime = parts
            .headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        request["postData"] = match std::str::from_utf8(body) {
            Ok(text) => json!({"text":text, "mimeType":mime}),
            Err(_) => json!({"text":base64(body), "_encoding":"base64", "mimeType":mime}),
        };
    }
    let mime = response_headers["content-type"]
        .to_str()
        .unwrap_or("text/event-stream");
    let elapsed = started.elapsed().as_secs_f64() * 1000.0;
    let mut entry = json!({
        "startedDateTime":iso_time(started_wall), "time":elapsed, "cache":{}, "timings":{"send":0, "wait":elapsed, "receive":0},
        "_resourceType":"eventsource", "_serverSentEvents":[], "serverIPAddress":host, "request":request,
        "response":{"status":200,"statusText":"OK","httpVersion":version,"headers":header_list(response_headers),"headersSize":-1,"bodySize":-1,"redirectURL":"","cookies":[],"content":{"mimeType":mime,"size":0}}
    });
    if let Some((id, name)) = shared.transaction.lock().unwrap().as_ref() {
        entry["_breaktest"] = json!({"transactionId":id.to_string(),"transactionName":name});
    }
    let mut entries = shared.entries.lock().unwrap();
    let index = entries.len();
    entries.push(entry);
    index
}

pub(super) fn observe(
    body: Incoming,
    shared: Arc<Shared>,
    index: usize,
    encoding: &str,
) -> ProxyBody {
    let archive = shared.clone();
    let mut remaining = QUEUE_BYTES;
    let mut count = 0;
    let mut decoder = Decoder::new(encoding, DEFAULT_EVENT_BYTES, move |e: Event| {
        if count >= QUEUE_EVENTS || e.data.len() + e.name.len() + e.id.len() > remaining {
            if count <= QUEUE_EVENTS {
                archive.entries.lock().unwrap()[index]["_serverSentEventsTruncated"] = json!(true);
            }
            count = QUEUE_EVENTS + 1;
            return;
        }
        remaining -= e.data.len() + e.name.len() + e.id.len();
        count += 1;
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();
        let mut event = json!({"time":time,"event":e.name,"id":e.id,"data":e.data});
        if let Some((id, name)) = archive.transaction.lock().unwrap().as_ref() {
            event["_breaktest"] = json!({"transactionId":id.to_string(),"transactionName":name});
        }
        archive.entries.lock().unwrap()[index]["_serverSentEvents"]
            .as_array_mut()
            .unwrap()
            .push(event);
    })
    .ok();
    if decoder.is_none() {
        shared.entries.lock().unwrap()[index]["_serverSentEventsTruncated"] = json!(true);
    }
    let frames = stream::unfold(
        (body, decoder.take(), shared),
        move |(mut body, mut decoder, shared)| async move {
            let frame = body.frame().await;
            let failed = if let Some(parser) = decoder.as_mut() {
                match &frame {
                    Some(Ok(f)) => f.data_ref().is_some_and(|b| parser.feed(b).is_err()),
                    Some(Err(_)) => true,
                    None => parser.finish().is_err(),
                }
            } else {
                false
            };
            if failed {
                decoder = None;
                shared.entries.lock().unwrap()[index]["_serverSentEventsTruncated"] = json!(true);
            }
            frame.map(|f| (f, (body, decoder, shared)))
        },
    );
    StreamBody::new(frames).boxed_unsync()
}

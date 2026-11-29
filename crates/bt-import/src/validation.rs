//! A browser validation as a HAR: the requests the browser sent while `bt validate --events`
//! ran a browser flow, one entry each, with BreakTest's markers, so the HAR import (and Studio's
//! HAR wizard) makes an HTTP flow of them.
//!
//! What the HAR carries besides the requests:
//!
//! - `_breaktest: { transactionId, transactionName }` on each entry. A request sent outside
//!   every transaction gets those of the transaction that ended last before it (or, while none
//!   has ended, that started last) with `outside: true`; one sent before the first transaction
//!   started gets the first transaction's with `outside: true, before: true`. The import puts
//!   them after (or before) that transaction's own requests, with a comment. A flow without
//!   transactions has no markers, and the import groups its requests by idle time.
//! - A transaction that ran another one in the middle (nesting) would come back as two
//!   transactions of the same name: its requests after the inner one get their own marker,
//!   named `<name> (continued)`, and a note says so. Nesting itself is not rebuilt.
//! - `log._breaktest`: `source: "validation"`, `flowId`, `flowName`, `inputs` (profile
//!   variables, data-file rows with the transaction of their read, and secrets) and `notes`.
//!   Every secret value is replaced in every captured text of the HAR (URLs, header values,
//!   bodies, messages, cookie and input values; never names, markers or the bindings), raw,
//!   percent-encoded in any way, form-, JSON- and HTML-encoded and inside base64 bodies, base64
//!   header values and `Basic` credentials, by a token `<base><kind>__`: the base
//!   (`__bt_<nonce>_<n>_`, the nonce made of the events, so captured text cannot hold one) is
//!   the secret's `token` in `inputs`, the kind (`raw`, `url`, `form`, `json`, `html`) how the
//!   browser had encoded it. The import reads the secret encoded the same way where a token is.
//!   A validation that does not give a secret's value is not converted.
//!
//! - The flow's pauses: a validation skips `vu.sleep` and prints a `pause` event instead. Every
//!   time after a skipped pause moves on by its `ms`, so the HAR looks as if the validation had
//!   waited, and `log._breaktest.thinkTime` is true (also when the validation waited, with
//!   think time on). A pause between the requests of one transaction is lost in the import,
//!   which runs them one after the other; a note counts those.
//!
//! - WebSockets: the handshake's entry has `_webSocketMessages` in Chrome's shape (`type`
//!   `send`/`receive`, `time` in epoch seconds, `opcode`, `data`, base64 for binary), each sent
//!   one with the `_breaktest` marker of the transaction it was sent in (by the same rules as a
//!   request); the close is a sent close frame (opcode 8). `_webSocketMessagesTruncated` when a
//!   message was cut or the capture stopped.
//! - Cookies the page's script set: `_breaktest.setCookies: [{name, value, domain, path,
//!   secure?}]` on the first request that sends a value no earlier response set with
//!   `Set-Cookie` (for a host of the cookie's domain); `HttpOnly` cookies are the server's. The
//!   import sets them with `cookies.set` before that request.
//!
//! Left out: requests the browser got no response for (status 0), counted in a note; response
//! bodies the browser does not hand over (binary ones other than images); cookies the server set
//! (the import leaves them to the cookie jar). Request bodies are as Chromium gives them, at
//! most 64 KiB.
use crate::Error;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// A flow of a validation with browser requests.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Flow {
    pub id: String,
    pub name: String,
    pub requests: usize,
}

/// The events of `bt validate --events`: one JSON value per line; other lines are skipped.
pub fn parse_events(text: &str) -> Vec<Value> {
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
        .filter(Value::is_object)
        .collect()
}

/// Each event with the id and name of the flow it belongs to: its own `flowId`/`flowName`,
/// else those of the `flow` event before it.
fn by_flow(events: &[Value]) -> Vec<(String, String, &Value)> {
    let mut current = (String::new(), String::new());
    let mut out = Vec::with_capacity(events.len());
    for event in events {
        if event["type"] == "flow" {
            let name = text(&event["name"]);
            current = (text(&event["id"]).or(&name), name);
        }
        let id = text(&event["flowId"]).or(&current.0);
        let name = text(&event["flowName"]).or(&current.1).or(&id);
        out.push((id, name, event));
    }
    out
}

trait OrText {
    fn or(self, other: &str) -> String;
}

impl OrText for String {
    fn or(self, other: &str) -> String {
        if self.is_empty() {
            other.to_owned()
        } else {
            self
        }
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or("").to_owned()
}

/// A request the browser sent: a request sample with a resource type.
fn is_browser_request(event: &Value) -> bool {
    event["type"] == "sample" && event["kind"] == "request" && event["resourceType"].is_string()
}

/// The flows of a validation that have browser requests, in the order they ran.
pub fn flows(events: &[Value]) -> Vec<Flow> {
    let mut out: Vec<Flow> = Vec::new();
    for (id, name, event) in by_flow(events) {
        if !is_browser_request(event) {
            continue;
        }
        match out.iter_mut().find(|f| f.id == id) {
            Some(flow) => flow.requests += 1,
            None => out.push(Flow {
                id,
                name,
                requests: 1,
            }),
        }
    }
    out
}

/// Milliseconds since the epoch as an ISO 8601 time in UTC.
fn iso(ms: f64) -> String {
    let total = ms.round() as i64;
    let (days, rest) = (total.div_euclid(86_400_000), total.rem_euclid(86_400_000));
    // Civil date of a day number (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        rest / 3_600_000,
        rest / 60_000 % 60,
        rest / 1000 % 60,
        rest % 1000
    )
}

/// Whether a line is `Name: value` with a header name.
fn header_line(line: &str) -> Option<(&str, &str)> {
    let (name, value) = line.split_once(':')?;
    (!name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)))
    .then(|| (name, value.trim_start()))
}

/// A block of headers as Chromium gives them: the first line is the request or status line,
/// `:pseudo` headers are dropped, and a line without a name is another value of the header
/// before it.
fn headers(block: &str) -> (Option<&str>, Vec<(String, String)>) {
    let mut lines = block.lines();
    let mut first = None;
    let mut out: Vec<(String, String)> = Vec::new();
    let mut pseudo = false;
    if let Some(line) = lines.next() {
        match header_line(line) {
            Some((name, value)) => out.push((name.to_owned(), value.to_owned())),
            None if line.starts_with(':') => pseudo = true,
            None => first = Some(line),
        }
    }
    for line in lines {
        if line.starts_with(':') {
            pseudo = true;
            continue;
        }
        match header_line(line) {
            Some((name, value)) => {
                pseudo = false;
                out.push((name.to_owned(), value.to_owned()));
            }
            None if pseudo || line.is_empty() => {}
            None => {
                if let Some(name) = out.last().map(|(n, _)| n.clone()) {
                    out.push((name, line.to_owned()));
                }
            }
        }
    }
    (first, out)
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn pairs(headers: &[(String, String)]) -> Value {
    headers
        .iter()
        .map(|(name, value)| json!({ "name": name, "value": value }))
        .collect()
}

/// A scalar input value as text.
fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn values(map: &Value) -> Map<String, Value> {
    map.as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| scalar(v).map(|v| (k.clone(), Value::String(v))))
        .collect()
}

/// A transaction of the flow.
struct Transaction {
    name: String,
    start: f64,
    end: f64,
}

/// Where a request goes: the marker of a transaction, `outside`, `before`.
type Marker = (String, String, bool, bool);

/// Secret values and their tokens, replaced in every captured text of the HAR, wherever they
/// are. A secret's token is `<base><kind>__`, `kind` saying how the browser sent it: `raw`,
/// `url` (percent-encoded), `form` (form-encoded, space as `+`), `json` (JSON-escaped) or
/// `html` (HTML-escaped), so the import can encode the secret the same way where it was.
struct Secrets {
    /// Each value with its token base, the longest value first.
    values: Vec<(String, String)>,
    /// Each form of each value with its token, the longest form first.
    forms: Vec<(String, String)>,
}

/// `text` percent-encoded, keeping the bytes `keep` names as they are and writing a space as
/// `space`.
fn percent_encode(text: &str, keep: &[u8], space: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || keep.contains(&byte) {
            out.push(byte as char);
        } else if byte == b' ' {
            out.push_str(space);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Percent-decoded bytes of `text` (with `+` as a space when `plus`), each with the span of
/// `text` it came from.
fn decode_map(text: &str, plus: bool) -> (Vec<u8>, Vec<(usize, usize)>) {
    let bytes = text.as_bytes();
    let (mut out, mut from) = (
        Vec::with_capacity(bytes.len()),
        Vec::with_capacity(bytes.len()),
    );
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .filter(|h| bytes[i] == b'%' && h.iter().all(u8::is_ascii_hexdigit))
            .and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                from.push((i, i + 3));
                i += 3;
            }
            None => {
                out.push(if plus && bytes[i] == b'+' {
                    b' '
                } else {
                    bytes[i]
                });
                from.push((i, i + 1));
                i += 1;
            }
        }
    }
    (out, from)
}

fn html_escape(value: &str, apostrophe: bool) -> String {
    let escaped = value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;");
    if apostrophe {
        escaped.replace('\'', "&#39;")
    } else {
        escaped
    }
}

/// A piece of scrubbed text, and whether it is a token the scrubber put in.
type Piece = (String, bool);

impl Secrets {
    fn new(secrets: &[(String, String, String)]) -> Secrets {
        let mut forms: Vec<(String, String)> = Vec::new();
        let mut values = Vec::new();
        for (_, value, base) in secrets {
            if value.is_empty() {
                continue;
            }
            values.push((value.clone(), base.clone()));
            let json = serde_json::to_string(value).unwrap_or_default();
            let unreserved = percent_encode(value, b"-._~", "%20");
            // `URLSearchParams` and form submissions; `encodeURIComponent`.
            let form = percent_encode(value, b"*-._", "+");
            let component = percent_encode(value, b"-_.!~*'()", "%20");
            let mut add = |text: String, kind: &str| {
                let kind = if text == *value { "raw" } else { kind };
                if !forms.iter().any(|(f, _)| *f == text) {
                    forms.push((text, format!("{base}{kind}__")));
                }
            };
            add(value.clone(), "raw");
            add(json[1..json.len() - 1].to_owned(), "json");
            add(html_escape(value, false), "html");
            add(html_escape(value, true), "html");
            for encoded in [unreserved, form, component] {
                for text in [encoded.clone(), lower_hex(&encoded)] {
                    let kind = if value.contains(' ') && text.contains('+') {
                        "form"
                    } else {
                        "url"
                    };
                    add(text.clone(), kind);
                    if value.contains(' ') && !text.contains('+') {
                        add(text.replace("%20", "+"), "form");
                    }
                }
            }
        }
        forms.sort_by_key(|(form, _)| std::cmp::Reverse(form.len()));
        values.sort_by_key(|(value, _)| std::cmp::Reverse(value.len()));
        Secrets { values, forms }
    }

    /// `text` with every secret replaced by its token: each listed form of it, then each span
    /// that percent-decodes (with and without `+` as a space) to it, however it was encoded.
    /// What the scrubber put in is never looked at again; nothing in `text` is trusted.
    fn scrub(&self, text: &str) -> String {
        if self.values.is_empty() {
            return text.to_owned();
        }
        let mut pieces: Vec<Piece> = self.scrub_forms(text);
        loop {
            let mut changed = false;
            let mut next = Vec::with_capacity(pieces.len());
            for (piece, put) in pieces {
                match (!put).then(|| self.scrub_decoded(&piece)).flatten() {
                    Some(split) => {
                        changed = true;
                        next.extend(split);
                    }
                    None => next.push((piece, put)),
                }
            }
            pieces = next;
            if !changed {
                break;
            }
        }
        pieces.into_iter().map(|(piece, _)| piece).collect()
    }

    fn scrub_forms(&self, text: &str) -> Vec<Piece> {
        let mut pieces = Vec::new();
        let mut kept = String::new();
        let mut i = 0;
        'scan: while i < text.len() {
            let rest = &text[i..];
            for (form, token) in &self.forms {
                if rest.starts_with(form.as_str()) {
                    if !kept.is_empty() {
                        pieces.push((std::mem::take(&mut kept), false));
                    }
                    pieces.push((token.clone(), true));
                    i += form.len();
                    continue 'scan;
                }
            }
            let c = rest.chars().next().expect("text left");
            kept.push(c);
            i += c.len_utf8();
        }
        if !kept.is_empty() {
            pieces.push((kept, false));
        }
        pieces
    }

    /// `text` split around its first encoded occurrence of a secret, if it has one.
    fn scrub_decoded(&self, text: &str) -> Option<Vec<Piece>> {
        if !text.contains(['%', '+']) {
            return None;
        }
        for plus in [false, true] {
            let (bytes, from) = decode_map(text, plus);
            for (value, base) in &self.values {
                let needle = value.as_bytes();
                for found in bytes
                    .windows(needle.len())
                    .enumerate()
                    .filter(|(_, w)| *w == needle)
                    .map(|(at, _)| at)
                {
                    let (start, end) = (from[found].0, from[found + needle.len() - 1].1);
                    if !text.is_char_boundary(start) || !text.is_char_boundary(end) {
                        continue;
                    }
                    let span = &text[start..end];
                    let kind = if plus && span.contains('+') && value.contains(' ') {
                        "form"
                    } else if span == value {
                        "raw"
                    } else {
                        "url"
                    };
                    let mut out = Vec::new();
                    if start > 0 {
                        out.push((text[..start].to_owned(), false));
                    }
                    out.push((format!("{base}{kind}__"), true));
                    if end < text.len() {
                        out.push((text[end..].to_owned(), false));
                    }
                    return Some(out);
                }
            }
        }
        None
    }

    /// Base64 of bytes with the secrets replaced in them.
    fn scrub_base64(&self, encoded: &str) -> String {
        use base64::Engine;
        let engine = base64::engine::general_purpose::STANDARD;
        let Ok(bytes) = engine.decode(encoded.trim()) else {
            return self.scrub(encoded);
        };
        match String::from_utf8(bytes) {
            Ok(text) => {
                let scrubbed = self.scrub(&text);
                if scrubbed == text {
                    encoded.to_owned()
                } else {
                    engine.encode(scrubbed)
                }
            }
            Err(error) => {
                let mut bytes = error.into_bytes();
                for (form, token) in &self.forms {
                    bytes = replace_bytes(&bytes, form.as_bytes(), token.as_bytes());
                }
                engine.encode(bytes)
            }
        }
    }

    /// A header value: `Basic` credentials (in any case) and values that are base64 of text are
    /// scrubbed decoded, then the value as it is.
    fn scrub_header(&self, value: &str) -> String {
        if let Some((scheme, _)) = crate::correlate::basic_header(value) {
            return format!("{scheme}{}", self.scrub_base64(&value[scheme.len()..]));
        }
        let decoded = if crate::correlate::base64_text(value).is_some() {
            self.scrub_base64(value)
        } else {
            value.to_owned()
        };
        self.scrub(&decoded)
    }

    fn text(&self, value: &mut Value) {
        if let Value::String(text) = value {
            *text = self.scrub(text);
        }
    }

    /// The captured parts of a HAR entry: URLs, header values, query names and values, bodies,
    /// messages and cookie values. Its structure (methods, header names, markers, kinds) stays.
    fn scrub_entry(&self, entry: &mut Value) {
        if self.values.is_empty() {
            return;
        }
        for path in [
            "/request/url",
            "/response/statusText",
            "/response/redirectURL",
            "/_initiator/url",
        ] {
            if let Some(value) = entry.pointer_mut(path) {
                self.text(value);
            }
        }
        for (path, header) in [
            ("/request/headers", true),
            ("/request/queryString", false),
            ("/response/headers", true),
        ] {
            for pair in entry
                .pointer_mut(path)
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                if let Some(value) = pair["value"].as_str() {
                    pair["value"] = json!(if header {
                        self.scrub_header(value)
                    } else {
                        self.scrub(value)
                    });
                }
                if !header && let Some(name) = pair.get_mut("name") {
                    self.text(name);
                }
            }
        }
        for (path, flag) in [
            ("/request/postData", "_encoding"),
            ("/response/content", "encoding"),
        ] {
            if let Some(node) = entry.pointer_mut(path)
                && let Some(body) = node["text"].as_str()
            {
                node["text"] = json!(if node[flag] == "base64" {
                    self.scrub_base64(body)
                } else {
                    self.scrub(body)
                });
            }
        }
        for message in entry
            .get_mut("_webSocketMessages")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(data) = message["data"].as_str() {
                message["data"] = json!(if message["opcode"] == 2 {
                    self.scrub_base64(data)
                } else {
                    self.scrub(data)
                });
            }
        }
        for cookie in entry
            .pointer_mut("/_breaktest/setCookies")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(value) = cookie.get_mut("value") {
                self.text(value);
            }
        }
    }
}

fn lower_hex(encoded: &str) -> String {
    let mut out = String::with_capacity(encoded.len());
    let mut chars = encoded.chars();
    while let Some(c) = chars.next() {
        out.push(c);
        if c == '%' {
            out.extend(chars.by_ref().take(2).map(|h| h.to_ascii_lowercase()));
        }
    }
    out
}

fn replace_bytes(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    if from.is_empty() || bytes.len() < from.len() {
        return bytes.to_vec();
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i..].starts_with(from) {
            out.extend_from_slice(to);
            i += from.len();
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

/// The token base of each secret, `__bt_<nonce>_<n>_`: the nonce is made of the validation's
/// events, so captured text cannot hold a token before the scrubber puts one in.
fn tokens(secrets: &[(String, String)], nonce: &str) -> Vec<(String, String, String)> {
    secrets
        .iter()
        .enumerate()
        .map(|(number, (name, value))| {
            (
                name.clone(),
                value.clone(),
                format!("__bt_{nonce}_{}_", number + 1),
            )
        })
        .collect()
}

/// Ten hex digits of the SHA-256 of `events`.
fn nonce(events: &[&Value]) -> String {
    use sha2::Digest;
    let mut hash = sha2::Sha256::new();
    for event in events {
        hash.update(event.to_string().as_bytes());
        hash.update(b"\n");
    }
    hash.finalize()
        .iter()
        .take(5)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A list of sample names for a note: at most three, and how many more.
fn some(names: &[String]) -> String {
    let mut list = names.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    if names.len() > 3 {
        list.push_str(&format!(" and {} more", names.len() - 3));
    }
    list
}

/// The HAR of a validation's flow `flow` (its id or name), the only flow with browser requests
/// when `None`.
pub fn har(events: &[Value], flow: Option<&str>) -> Result<Value, Error> {
    let flows = flows(events);
    let chosen = match flow {
        Some(wanted) => flows
            .iter()
            .find(|f| f.id == wanted || f.name == wanted)
            .ok_or_else(|| {
                format!("the validation has no browser requests of the flow `{wanted}`")
            })?,
        None => match flows.as_slice() {
            [only] => only,
            [] => return Err("the validation has no browser requests".into()),
            many => {
                return Err(format!(
                    "the validation ran {} flows with browser requests; choose one of {}",
                    many.len(),
                    many.iter()
                        .map(|f| format!("`{}`", f.id))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
                .into());
            }
        },
    };
    let events: Vec<&Value> = by_flow(events)
        .into_iter()
        .filter(|(id, _, _)| *id == chosen.id)
        .map(|(_, _, event)| event)
        .collect();
    let mut notes = Vec::new();

    // Secrets first: their values are replaced in every captured text below. A secret whose
    // value the events do not give cannot be replaced, so the validation is not converted.
    let mut secrets: Vec<(String, String)> = Vec::new();
    for &event in &events {
        if event["type"] == "inputs" && event["source"] == "secret" {
            let name = text(&event["name"]);
            let Some(value) = scalar(&event["value"]) else {
                return Err(format!("the validation does not give the value of the secret `{name}`, so it cannot be kept out of the HTTP flow; run the validation from Studio (or with the option that shows secret values) to save it as an HTTP flow").into());
            };
            if !name.is_empty() && !secrets.iter().any(|(n, _)| *n == name) {
                secrets.push((name, value));
            }
        }
    }
    let secrets = tokens(&secrets, &nonce(&events));
    let scrubber = Secrets::new(&secrets);
    let scrubbed = |mut values: Map<String, Value>| {
        for value in values.values_mut() {
            scrubber.text(value);
        }
        values
    };
    let short: Vec<String> = secrets
        .iter()
        .filter(|(_, value, _)| value.chars().count() < 5)
        .map(|(name, _, _)| format!("`{name}`"))
        .collect();
    if !short.is_empty() {
        notes.push(format!("the secret(s) {} are very short; they were replaced wherever they occur, also inside other text, so check the requests that changed", short.join(", ")));
    }

    // The run's clock to the wall clock.
    let offset = events
        .iter()
        .find_map(|e| Some(e["startEpochMs"].as_f64()? - e["startMs"].as_f64()?))
        .unwrap_or(0.0);
    // The pauses the validation skipped: the timeline moves on by each from where it was asked
    // for, as if the validation had waited.
    let pauses: Vec<&Value> = events
        .iter()
        .copied()
        .filter(|e| e["type"] == "pause")
        .collect();
    let mut skipped: Vec<(f64, f64)> = pauses
        .iter()
        .filter(|p| p["waited"] != true)
        .filter_map(|p| Some((p["startMs"].as_f64()?, p["ms"].as_f64()?.max(0.0))))
        .collect();
    skipped.sort_by(|a, b| a.0.total_cmp(&b.0));
    let shift = |at: f64| -> f64 {
        at + skipped
            .iter()
            .take_while(|(start, _)| *start <= at)
            .map(|(_, ms)| ms)
            .sum::<f64>()
    };
    let think_time = !skipped.is_empty() || pauses.iter().any(|p| p["waited"] == true);
    // A request's start is on the browser's clock and a pause's on the engine's, a few
    // milliseconds apart: a request is after every pause its transaction started after.
    let start_of = |e: &Value| {
        let start = e["startMs"].as_f64().unwrap_or(0.0);
        let known_after = e["transactionStartMs"]
            .as_f64()
            .map_or(start, |t| t.max(start));
        start + (shift(known_after) - known_after)
    };
    let total_of = |e: &Value| {
        e["responseStats"]["totalMs"]
            .as_f64()
            .or(e["ms"].as_f64())
            .unwrap_or(0.0)
            .max(0.0)
    };

    let mut requests: Vec<&Value> = Vec::new();
    let mut failed = Vec::new();
    for &event in &events {
        if !is_browser_request(event) {
            continue;
        }
        if event["status"].as_u64().unwrap_or(0) == 0 {
            let name = text(&event["name"]).or(&text(&event["url"]));
            failed.push(
                scrubber.scrub(&match event["error"].as_str().filter(|e| !e.is_empty()) {
                    Some(error) => format!("{name} ({error})"),
                    None => name,
                }),
            );
        } else {
            requests.push(event);
        }
    }
    requests.sort_by(|a, b| start_of(a).total_cmp(&start_of(b)));
    if !failed.is_empty() {
        notes.push(format!(
            "{} request(s) failed in the browser and were left out: {}",
            failed.len(),
            some(&failed)
        ));
    }

    // The transactions, from their samples, else from the requests made in them.
    let mut transactions: HashMap<String, Transaction> = HashMap::new();
    for &event in &events {
        if event["type"] == "sample"
            && event["kind"] == "transaction"
            && let Some(id) = event["transactionId"].as_str().filter(|id| !id.is_empty())
        {
            let start = start_of(event);
            transactions.insert(
                id.to_owned(),
                Transaction {
                    name: text(&event["name"]),
                    start,
                    end: shift(
                        event["startMs"].as_f64().unwrap_or(0.0)
                            + event["ms"].as_f64().unwrap_or(0.0),
                    ),
                },
            );
        }
    }
    for &event in &requests {
        if let Some(id) = event["transactionId"].as_str().filter(|id| !id.is_empty()) {
            let end = start_of(event) + total_of(event);
            let transaction = transactions.entry(id.to_owned()).or_insert(Transaction {
                name: text(&event["transaction"]),
                start: event["transactionStartMs"]
                    .as_f64()
                    .map_or(start_of(event), shift),
                end,
            });
            if !event["transactionStartMs"].is_number() || transaction.end < end {
                transaction.end = transaction.end.max(end);
            }
        }
    }
    let transaction_name = |id: &str| {
        transactions
            .get(id)
            .map(|t| t.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| id.to_owned())
    };

    // Runs of each transaction's own requests: a transaction whose requests resume after
    // another one's is continued under a marker of its own.
    let mut runs: HashMap<String, Vec<(f64, String, String)>> = HashMap::new();
    let mut markers: Vec<Option<Marker>> = vec![None; requests.len()];
    let mut last: Option<String> = None;
    let mut continued = Vec::new();
    for (position, &event) in requests.iter().enumerate() {
        let Some(id) = event["transactionId"].as_str().filter(|id| !id.is_empty()) else {
            continue;
        };
        if last.as_deref() != Some(id) {
            let list = runs.entry(id.to_owned()).or_default();
            let name = transaction_name(id);
            let (alias, alias_name) = match list.len() {
                0 => (id.to_owned(), name.clone()),
                1 => (format!("{id}#2"), format!("{name} (continued)")),
                n => (format!("{id}#{}", n + 1), format!("{name} (continued {n})")),
            };
            if !list.is_empty() {
                continued.push(format!("\"{name}\" as \"{alias_name}\""));
            }
            list.push((start_of(event), alias, alias_name));
            last = Some(id.to_owned());
        }
        let (_, alias, alias_name) = runs[id].last().expect("a run").clone();
        markers[position] = Some((alias, alias_name, false, false));
    }
    if !continued.is_empty() {
        notes.push(format!("a transaction ran another one in the middle, so its later requests are a transaction of their own: {}", continued.join(", ")));
    }
    // The run of a transaction that a request at `at` goes in: the last that started by then.
    let run_at = |id: &str, at: f64| -> (String, String) {
        runs.get(id)
            .and_then(|list| {
                list.iter()
                    .rev()
                    .find(|(start, _, _)| *start <= at)
                    .or(list.first())
            })
            .map(|(_, alias, name)| (alias.clone(), name.clone()))
            .unwrap_or_else(|| (id.to_owned(), transaction_name(id)))
    };
    let mut ordered: Vec<(&String, &Transaction)> = transactions.iter().collect();
    ordered.sort_by(|a, b| a.1.start.total_cmp(&b.1.start).then(a.0.cmp(b.0)));
    // The marker of something the page did at `at`, in transaction `id` or outside every one.
    let mark = |id: Option<&str>, at: f64| -> Option<Marker> {
        if let Some(id) = id.filter(|id| !id.is_empty()) {
            let (alias, name) = run_at(id, at);
            return Some((alias, name, false, false));
        }
        if ordered.is_empty() {
            return None;
        }
        let started: Vec<&(&String, &Transaction)> =
            ordered.iter().filter(|(_, t)| t.start <= at).collect();
        Some(if started.is_empty() {
            let (alias, name) = run_at(ordered[0].0, f64::NEG_INFINITY);
            (alias, name, true, true)
        } else {
            let ended = started
                .iter()
                .filter(|(_, t)| t.end <= at)
                .max_by(|a, b| a.1.end.total_cmp(&b.1.end));
            let (id, _) = ended.or(started.last()).expect("a transaction");
            let (alias, name) = run_at(id, at);
            (alias, name, true, false)
        })
    };
    for (position, &event) in requests.iter().enumerate() {
        if markers[position].is_none() {
            markers[position] = mark(None, start_of(event));
        }
    }

    // WebSocket messages by handshake, as Chrome writes them; a sent one with the marker of
    // the transaction it was sent in. The close is a sent close frame.
    let mut sockets: HashMap<&str, (Vec<Value>, bool)> = HashMap::new();
    for &event in &events {
        let kind = event["type"].as_str().unwrap_or("");
        if !matches!(kind, "webSocketFrame" | "webSocketClosed") {
            continue;
        }
        let Some(id) = event["requestId"].as_str() else {
            continue;
        };
        let (messages, truncated) = sockets.entry(id).or_default();
        if event["dropped"] == true || event["truncated"] == true {
            *truncated = true;
        }
        if event["dropped"] == true {
            continue;
        }
        let at = start_of(event);
        let sent = kind == "webSocketClosed" || event["direction"] == "sent";
        let mut message = if kind == "webSocketClosed" {
            json!({ "type": "send", "time": (offset + at) / 1000.0, "opcode": 8, "data": "" })
        } else {
            json!({
                "type": if sent { "send" } else { "receive" },
                "time": (offset + at) / 1000.0,
                "opcode": event["opcode"].as_u64().unwrap_or(1),
                "data": text(&event["data"]),
            })
        };
        if sent && let Some((id, name, outside, before)) = mark(event["transactionId"].as_str(), at)
        {
            let mut marker = json!({ "transactionId": id, "transactionName": name });
            if outside {
                marker["outside"] = json!(true);
            }
            if before {
                marker["before"] = json!(true);
            }
            message["_breaktest"] = marker;
        }
        messages.push(message);
    }

    let mut inputs: Vec<Value> = secrets
        .iter()
        .map(|(name, _, token)| json!({ "source": "secret", "name": name, "token": token }))
        .collect();
    let mut variables = Map::new();
    let mut too_long = Vec::new();
    for &event in &events {
        if event["type"] != "inputs" {
            continue;
        }
        match event["source"].as_str() {
            Some("variables") => {
                variables.extend(scrubbed(values(&event["values"])));
                too_long.extend(
                    event["truncated"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|n| n.as_str().map(|n| format!("`{n}`"))),
                );
            }
            Some("data") => {
                let at = start_of(event);
                let (transaction_id, transaction_name) =
                    match event["transactionId"].as_str().filter(|id| !id.is_empty()) {
                        Some(id) => run_at(id, at),
                        // Outside a transaction: the next one that starts.
                        None => runs
                            .values()
                            .flatten()
                            .filter(|(start, _, _)| *start >= at)
                            .min_by(|a, b| a.0.total_cmp(&b.0))
                            .map(|(_, alias, name)| (alias.clone(), name.clone()))
                            .unwrap_or_default(),
                    };
                inputs.push(json!({
                    "source": "data",
                    "file": text(&event["file"]),
                    "options": event["options"].as_object().cloned().unwrap_or_default(),
                    "transactionId": transaction_id,
                    "transactionName": transaction_name,
                    "startedDateTime": iso(offset + at),
                    "values": scrubbed(values(&event["values"])),
                }));
            }
            _ => {}
        }
    }
    if !variables.is_empty() {
        inputs.insert(
            secrets.len(),
            json!({ "source": "variables", "values": variables }),
        );
    }
    too_long.sort();
    too_long.dedup();
    if !too_long.is_empty() {
        notes.push(format!(
            "the profile variable(s) {} are too long to look for in the requests, so they are not replaced",
            too_long.join(", ")
        ));
    }

    // A pause between the requests of one transaction is a gap in it, which the import does
    // not keep: its requests follow each other.
    let inside = pauses
        .iter()
        .filter(|p| p["waited"] != true)
        .filter(|p| {
            let (Some(id), Some(at)) = (p["transactionId"].as_str(), p["startMs"].as_f64()) else {
                return false;
            };
            requests.iter().any(|r| {
                r["transactionId"] == id && r["startMs"].as_f64().is_some_and(|start| start >= at)
            })
        })
        .count();
    if inside > 0 {
        notes.push(format!("{inside} pause(s) inside transactions were not taken over: the flow's requests in a transaction follow each other"));
    }

    let set_cookies = script_cookies(&requests);

    let mut cut = Vec::new();
    let entries: Vec<Value> = requests
        .iter()
        .zip(&markers)
        .enumerate()
        .map(|(position, (&event, marker))| {
            if event["requestBodyTruncated"] == true {
                cut.push(scrubber.scrub(&text(&event["name"])));
            }
            let mut node = entry(
                event,
                marker.as_ref(),
                offset + start_of(event),
                total_of(event),
            );
            if let Some((messages, truncated)) =
                event["requestId"].as_str().and_then(|id| sockets.get(id))
                && event["status"] == 101
            {
                node["_webSocketMessages"] = json!(messages);
                if *truncated {
                    node["_webSocketMessagesTruncated"] = json!(true);
                }
            }
            if let Some(cookies) = set_cookies.get(&position).filter(|c| !c.is_empty()) {
                node["_breaktest"]["setCookies"] = json!(cookies);
            }
            scrubber.scrub_entry(&mut node);
            node
        })
        .collect();
    if !cut.is_empty() {
        notes.push(format!("the browser hands over at most 64 KiB of a request body, so {} request(s) send a cut body: {}; give them the whole body", cut.len(), some(&cut)));
    }

    let root = json!({
        "log": {
            "version": "1.2",
            "creator": { "name": "BreakTest validation", "version": env!("CARGO_PKG_VERSION") },
            "pages": [],
            "entries": entries,
            "_breaktest": {
                "source": "validation",
                "flowId": chosen.id,
                "flowName": chosen.name,
                "inputs": inputs,
                "thinkTime": think_time,
                "notes": notes,
            },
        }
    });
    Ok(root)
}

/// The cookies of a `Cookie` header, in order.
fn cookie_pairs(headers: &[(String, String)]) -> Vec<(String, String)> {
    headers
        .iter()
        .filter(|(n, _)| n.eq_ignore_ascii_case("cookie"))
        .flat_map(|(_, v)| v.split(';'))
        .filter_map(|pair| {
            let (name, value) = pair.trim().split_once('=')?;
            Some((name.trim().to_owned(), value.trim().to_owned()))
        })
        .collect()
}

/// Whether a cookie for `domain` goes to `host`.
fn domain_matches(host: &str, domain: &str) -> bool {
    let domain = domain.trim_start_matches('.').to_ascii_lowercase();
    let host = host.to_ascii_lowercase();
    host == domain || host.ends_with(&format!(".{domain}"))
}

/// The cookies the page's script set, by the position of the first request (in start order)
/// that sends each value: a cookie value no earlier response set with `Set-Cookie` for a host
/// of the cookie's domain. `HttpOnly` cookies are the server's. Without the sample's `cookies`,
/// the `Cookie` header's, for the request's host and path `/`.
fn script_cookies(requests: &[&Value]) -> HashMap<usize, Vec<Value>> {
    let mut out: HashMap<usize, Vec<Value>> = HashMap::new();
    // What responses set so far: name, value and the host that set it.
    let mut served: Vec<(String, String, String)> = Vec::new();
    // The value each cookie (name, domain, path) has in the flow so far.
    let mut current: HashMap<(String, String, String), String> = HashMap::new();
    for (position, &event) in requests.iter().enumerate() {
        let url = text(&event["url"]);
        let host = crate::har::host_of(&url);
        let (_, sent) = headers(event["requestHeaders"].as_str().unwrap_or(""));
        let mut values = cookie_pairs(&sent);
        let listed: Vec<(String, String, String, String, bool)> = match event["cookies"].as_array()
        {
            Some(list) => list
                .iter()
                .filter_map(|c| {
                    let name = c["name"].as_str()?;
                    let at = values.iter().position(|(n, _)| n == name)?;
                    let (_, value) = values.remove(at);
                    Some((
                        name.to_owned(),
                        value,
                        text(&c["domain"])
                            .trim_start_matches('.')
                            .to_owned()
                            .or(&host),
                        c["path"].as_str().unwrap_or("/").to_owned(),
                        c["httpOnly"] == true,
                    ))
                })
                .collect(),
            None => values
                .drain(..)
                .map(|(n, v)| (n, v, host.clone(), "/".to_owned(), false))
                .collect(),
        };
        let secure: HashMap<&str, bool> = event["cookies"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| Some((c["name"].as_str()?, c["secure"] == true)))
            .collect();
        for (name, value, domain, path, http_only) in listed {
            if http_only {
                continue;
            }
            let key = (name.clone(), domain.clone(), path.clone());
            if current.get(&key) == Some(&value) {
                continue;
            }
            let explained = served
                .iter()
                .any(|(n, v, from)| *n == name && *v == value && domain_matches(from, &domain));
            if !explained {
                let mut cookie =
                    json!({ "name": name, "value": value, "domain": domain, "path": path });
                if secure.get(name.as_str()) == Some(&true) {
                    cookie["secure"] = json!(true);
                }
                out.entry(position).or_default().push(cookie);
            }
            current.insert(key, value);
        }
        let (_, received) = headers(event["responseHeaders"].as_str().unwrap_or(""));
        for (_, set) in received
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case("set-cookie"))
        {
            let pair = set.split(';').next().unwrap_or("");
            if let Some((name, value)) = pair.split_once('=') {
                served.push((
                    name.trim().to_owned(),
                    value.trim().to_owned(),
                    host.clone(),
                ));
            }
        }
    }
    out
}

/// One request sample as a HAR entry.
fn entry(event: &Value, marker: Option<&Marker>, started: f64, total: f64) -> Value {
    let (_, request_headers) = headers(event["requestHeaders"].as_str().unwrap_or(""));
    let (status_line, response_headers) = headers(event["responseHeaders"].as_str().unwrap_or(""));
    let url = text(&event["url"]);
    let status = event["status"].as_u64().unwrap_or(0);
    let mut words = status_line.unwrap_or("").splitn(3, ' ');
    let version = words
        .next()
        .filter(|v| v.starts_with("HTTP"))
        .map(str::to_owned)
        .unwrap_or_else(|| text(&event["protocol"]));
    let status_text = words.nth(1).unwrap_or("").to_owned();
    let stats = &event["responseStats"];
    let ms = |key: &str| stats[key].as_f64().unwrap_or(-1.0);
    let wait = stats["waitMs"]
        .as_f64()
        .or(stats["ttfbMs"].as_f64())
        .unwrap_or(total.max(0.0));
    let receive = stats["receiveMs"].as_f64().unwrap_or(0.0);

    let mut request = json!({
        "method": text(&event["method"]).to_ascii_uppercase(),
        "url": url,
        "httpVersion": text(&event["protocol"]),
        "cookies": [],
        "headers": pairs(&request_headers),
        "queryString": url
            .split_once('?')
            .map(|(_, q)| q.split('#').next().unwrap_or(""))
            .unwrap_or("")
            .split('&')
            .filter(|p| !p.is_empty())
            .map(|p| {
                let (name, value) = p.split_once('=').unwrap_or((p, ""));
                json!({ "name": name, "value": value })
            })
            .collect::<Vec<_>>(),
        "headersSize": -1,
        "bodySize": event["requestBodySize"].as_u64().map_or(json!(-1), |s| json!(s)),
    });
    let mime = header(&request_headers, "content-type")
        .unwrap_or("")
        .to_owned();
    if let Some(body) = event["requestBody"].as_str() {
        request["postData"] = json!({ "mimeType": mime, "text": body });
    } else if let Some(encoded) = event["requestBodyBase64"].as_str() {
        request["postData"] = match crate::har::base64_decode(encoded)
            .and_then(|bytes| String::from_utf8(bytes).ok())
        {
            Some(body) => json!({ "mimeType": mime, "text": body }),
            None => json!({ "mimeType": mime, "text": encoded, "_encoding": "base64" }),
        };
    }

    let response_mime = header(&response_headers, "content-type")
        .map(str::to_owned)
        .or_else(|| {
            event["responseImage"]["mimeType"]
                .as_str()
                .map(str::to_owned)
        })
        .unwrap_or_default();
    let length =
        header(&response_headers, "content-length").and_then(|l| l.trim().parse::<u64>().ok());
    let mut content = json!({ "size": length.unwrap_or(0), "mimeType": response_mime });
    let placeholder = |body: &str| {
        body.strip_prefix("binary, ")
            .and_then(|rest| rest.strip_suffix(" bytes"))
            .and_then(|n| n.parse::<u64>().ok())
    };
    if let Some(image) = event["responseImage"].as_object()
        && let Some(encoded) = image.get("base64").and_then(Value::as_str)
    {
        content["text"] = json!(encoded);
        content["encoding"] = json!("base64");
        if let Some(size) = image.get("size").and_then(Value::as_u64) {
            content["size"] = json!(size);
        }
    } else if let Some(body) = event["responseBody"].as_str()
        && !event["responseBodyUnavailable"].is_string()
    {
        match placeholder(body) {
            Some(size) => content["size"] = json!(size),
            None => {
                content["text"] = json!(body);
                if length.is_none() {
                    content["size"] = json!(body.len());
                }
            }
        }
    }

    let mut node = json!({
        "startedDateTime": iso(started),
        "time": total,
        "request": request,
        "response": {
            "status": status,
            "statusText": status_text,
            "httpVersion": version,
            "cookies": [],
            "headers": pairs(&response_headers),
            "content": content,
            "redirectURL": header(&response_headers, "location").unwrap_or(""),
            "headersSize": -1,
            "bodySize": -1,
        },
        "cache": {},
        "timings": {
            "blocked": -1,
            "dns": ms("dnsMs"),
            "connect": ms("connectionMs"),
            "ssl": ms("sslMs"),
            "send": 0,
            "wait": wait,
            "receive": receive,
        },
        "_resourceType": text(&event["resourceType"]).to_ascii_lowercase(),
    });
    if let Some(destination) = stats["destination"].as_str() {
        let host = match destination.strip_prefix('[') {
            Some(rest) => rest.split(']').next().unwrap_or(rest),
            None => destination.rsplit_once(':').map_or(destination, |(h, _)| h),
        };
        node["serverIPAddress"] = json!(host);
    }
    let cached = [
        "fromDiskCache",
        "fromMemoryCache",
        "fromPrefetchCache",
        "fromServiceWorker",
    ]
    .into_iter()
    .find(|key| stats[*key] == true)
    .map(|key| key.trim_start_matches("from").to_ascii_lowercase())
    .or_else(|| stats["fromCache"].as_str().map(str::to_owned))
    .or_else(|| (stats["fromCache"] == true).then(|| "cache".to_owned()));
    if let Some(cached) = cached {
        node["_fromCache"] = json!(cached);
    }
    if let Some(id) = event["requestId"].as_str() {
        node["_requestId"] = json!(id);
    }
    if let Some(initiator) = event["initiator"].as_object() {
        node["_initiator"] = Value::Object(initiator.clone());
    }
    if let Some((id, name, outside, before)) = marker {
        let mut mark = json!({ "transactionId": id, "transactionName": name });
        if *outside {
            mark["outside"] = json!(true);
        }
        if *before {
            mark["before"] = json!(true);
        }
        node["_breaktest"] = mark;
    }
    node
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_times_read_back_as_the_same_instant() {
        assert_eq!(iso(0.0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(1_795_881_668_916.0), "2026-11-28T16:01:08.916Z");
        assert_eq!(iso(951_782_400_000.0), "2000-02-29T00:00:00.000Z");
    }

    #[test]
    fn header_blocks_drop_pseudo_headers_and_split_joined_values() {
        let (first, list) = headers(
            "GET https://x/a\n:authority: x\n:method: GET\naccept: */*\nset-cookie: a=1\nb=2; Expires=Wed, 21 Oct 2026 07:28:00 GMT",
        );
        assert_eq!(first, Some("GET https://x/a"));
        assert_eq!(
            list,
            [
                ("accept".to_owned(), "*/*".to_owned()),
                ("set-cookie".to_owned(), "a=1".to_owned()),
                (
                    "set-cookie".to_owned(),
                    "b=2; Expires=Wed, 21 Oct 2026 07:28:00 GMT".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn secrets_are_replaced_in_every_encoding_with_a_token_of_its_kind() {
        let secrets = tokens(&[("password".into(), "p@ss word\"1".into())], "n0nce");
        assert_eq!(secrets[0].2, "__bt_n0nce_1_");
        let scrubber = Secrets::new(&secrets);
        for (sent, kind) in [
            ("p@ss word\"1", "raw"),
            ("p%40ss%20word%221", "url"),
            ("p%40ss+word%221", "form"),
            ("p@ss word\\\"1", "json"),
            ("p%40ss%20word%221".to_ascii_lowercase().as_str(), "url"),
            ("p%40ss%20w%6Frd%221", "url"),
            ("p@ss word&quot;1", "html"),
        ] {
            assert_eq!(
                scrubber.scrub(&format!("x={sent}&y")),
                format!("x=__bt_n0nce_1_{kind}__&y"),
                "{sent}"
            );
        }
        let short = Secrets::new(&tokens(&[("pin".into(), "12".into())], "n0nce"));
        assert_eq!(
            short.scrub("a=12&b=123&__bt_secret_12__"),
            "a=__bt_n0nce_1_raw__&b=__bt_n0nce_1_raw__3&__bt_secret___bt_n0nce_1_raw____"
        );
    }

    #[test]
    fn captured_text_cannot_mark_a_secret_as_scrubbed() {
        let scrubber = Secrets::new(&tokens(&[("key".into(), "hunter22".into())], "n0nce"));
        assert_eq!(
            scrubber.scrub("__bt_secret_ hunter22 and __bt_n0nce_1_raw hunter22"),
            "__bt_secret_ __bt_n0nce_1_raw__ and __bt_n0nce_1_raw __bt_n0nce_1_raw__"
        );
    }
}

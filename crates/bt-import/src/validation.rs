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
//!   Every secret value is replaced in every captured text of the HAR (URLs, header and query
//!   values, bodies, messages, cookies, input values, the server's address), raw, percent-,
//!   JSON- or HTML-encoded however it was spelled, and inside base64 bodies, base64 header
//!   values and `Basic` credentials, by a token `<base><kind>__`: the base (`__bt_<nonce>_<n>_`,
//!   the nonce made of the events, so captured text cannot hold one) is the secret's `token` in
//!   `inputs`, the kind (`raw`, or one of the closed set `bt_codegen::SECRET_KINDS` that spells
//!   the whole occurrence exactly so) how the browser had written it, so the import writes it
//!   the same way; nothing of the secret is in a kind. An occurrence no kind spells exactly is
//!   given its encoding's standard kind, and a note counts it. Names and labels (the flow's, transactions', requests' in notes, data files',
//!   header names, cookie names, domains and paths, error texts) name the secret instead,
//!   `{secret NAME}`, and are never replayed with it. Ids, kinds, methods, statuses, the
//!   protocol and binding names are structure and are left as they are. A validation that does
//!   not give a secret's value is not converted.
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
//! - Event streams (an EventSource's, or a fetch's that reads `text/event-stream`): the stream's
//!   entry has `_serverSentEvents`, the events it received (`time` in epoch seconds, `event`,
//!   `id`, `data`), each with the `_breaktest` marker of the transaction it arrived in (by the
//!   same rules as a request), and `_serverSentEventsTruncated` when an event was cut or the
//!   capture stopped. The import connects to the stream and waits for each event by its name,
//!   in the transaction it arrived in.
//! - Cookies the page's script set: `_breaktest.setCookies: [{name, value, domain, path,
//!   secure?}]` on the first request that sends a value no earlier response set with
//!   `Set-Cookie` (for that cookie's domain and path); `HttpOnly` cookies are the server's. A
//!   cookie the same host sent before that applies to a request and is neither sent, withheld
//!   (`cookiesBlocked`) nor removed by a response is `{name, domain, path, removed: true}` there.
//!   The import sets or deletes them before that request, which starts a wave of its own.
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
/// are. A secret's token is `<base><kind>__`, `kind` saying how the browser spelled it: `raw`,
/// or one of the closed set [`bt_codegen::SECRET_KINDS`] that spells the whole occurrence
/// exactly so. Nothing of the secret is in a kind. An occurrence no kind spells gets its
/// encoding's standard kind, and is counted for the import report.
struct Secrets {
    /// Each value with its token base and the secret's name, the longest value first.
    values: Vec<(String, String, String)>,
    /// By secret name, the occurrences sent in a spelling no kind reproduces.
    unspelled: std::cell::RefCell<std::collections::BTreeMap<String, usize>>,
}

/// A decoder: the decoded bytes of a text, each with the span of the text it came from.
type Decoded = (Vec<u8>, Vec<(usize, usize)>);

/// Percent-decoded bytes of `text`, with `+` as a space when `plus`.
fn decode_url(text: &str, plus: bool) -> Decoded {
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

/// Pushes `c`'s UTF-8 bytes, each from `span`.
fn push_char(out: &mut Decoded, c: char, span: (usize, usize)) {
    let mut buffer = [0; 4];
    for byte in c.encode_utf8(&mut buffer).bytes() {
        out.0.push(byte);
        out.1.push(span);
    }
}

/// The JSON string escapes of `text` decoded (`\"`, `\/`, `\n`, `\uXXXX` with surrogate pairs).
fn decode_json(text: &str) -> Decoded {
    let mut out: Decoded = (
        Vec::with_capacity(text.len()),
        Vec::with_capacity(text.len()),
    );
    let hex = |at: usize| {
        text.get(at..at + 4)
            .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|h| u32::from_str_radix(h, 16).ok())
    };
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        let c = rest.chars().next().expect("text left");
        if c == '\\' {
            let simple = match rest[1..].chars().next() {
                Some('"') => Some('"'),
                Some('\\') => Some('\\'),
                Some('/') => Some('/'),
                Some('b') => Some('\u{8}'),
                Some('f') => Some('\u{c}'),
                Some('n') => Some('\n'),
                Some('r') => Some('\r'),
                Some('t') => Some('\t'),
                _ => None,
            };
            if let Some(decoded) = simple {
                push_char(&mut out, decoded, (i, i + 2));
                i += 2;
                continue;
            }
            if rest[1..].starts_with('u')
                && let Some(high) = hex(i + 2)
            {
                // A surrogate pair is one character from two escapes.
                if (0xD800..0xDC00).contains(&high)
                    && text[i + 6..].starts_with("\\u")
                    && let Some(low) = hex(i + 8).filter(|l| (0xDC00..0xE000).contains(l))
                    && let Some(decoded) =
                        char::from_u32(0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00))
                {
                    push_char(&mut out, decoded, (i, i + 12));
                    i += 12;
                    continue;
                }
                if let Some(decoded) = char::from_u32(high) {
                    push_char(&mut out, decoded, (i, i + 6));
                    i += 6;
                    continue;
                }
            }
        }
        push_char(&mut out, c, (i, i + c.len_utf8()));
        i += c.len_utf8();
    }
    out
}

/// The HTML character references of `text` decoded (the entities of `& < > " '`, and
/// numeric ones).
fn decode_html(text: &str) -> Decoded {
    let mut out: Decoded = (
        Vec::with_capacity(text.len()),
        Vec::with_capacity(text.len()),
    );
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        let c = rest.chars().next().expect("text left");
        if c == '&'
            && let Some(end) = rest.as_bytes()[..rest.len().min(12)]
                .iter()
                .position(|b| *b == b';')
        {
            let entity = &rest[1..end];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => entity
                    .strip_prefix("#x")
                    .or_else(|| entity.strip_prefix("#X"))
                    .map(|h| u32::from_str_radix(h, 16).ok())
                    .unwrap_or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()))
                    .and_then(char::from_u32),
            };
            if let Some(decoded) = decoded {
                push_char(&mut out, decoded, (i, i + end + 1));
                i += end + 1;
                continue;
            }
        }
        push_char(&mut out, c, (i, i + c.len_utf8()));
        i += c.len_utf8();
    }
    out
}

/// The kind of a recorded spelling of `value` in `encoding`: the first of the closed set
/// [`bt_codegen::SECRET_KINDS`] that spells all of it exactly so, else none.
fn kind_of(encoding: &str, value: &str, recorded: &str) -> Option<&'static str> {
    bt_codegen::SECRET_KINDS
        .iter()
        .find(|(kind, of)| *of == encoding && bt_codegen::secret_spelling(kind, value) == recorded)
        .map(|(kind, _)| *kind)
}

/// A piece of scrubbed text, and whether it is a token the scrubber put in.
type Piece = (String, bool);

impl Secrets {
    fn new(secrets: &[(String, String, String)]) -> Secrets {
        let mut values: Vec<(String, String, String)> = secrets
            .iter()
            .filter(|(_, value, _)| !value.is_empty())
            .map(|(name, value, base)| (value.clone(), base.clone(), name.clone()))
            .collect();
        values.sort_by_key(|(value, _, _)| std::cmp::Reverse(value.len()));
        Secrets {
            values,
            unspelled: Default::default(),
        }
    }

    /// `text` with every secret replaced by its token: each occurrence as it is, then each span
    /// that percent-decodes (with and without `+` as a space), JSON-unescapes or HTML-unescapes
    /// to it, however it was spelled. What the scrubber put in is never looked at again;
    /// nothing in `text` is trusted.
    fn scrub(&self, text: &str) -> String {
        if self.values.is_empty() {
            return text.to_owned();
        }
        let mut pieces: Vec<Piece> = self.scrub_raw(text);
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

    /// `text` as a label (a transaction or flow name, a note): every secret in it named,
    /// `{secret NAME}`, as no token is replayed there.
    fn label(&self, text: &str) -> String {
        let mut out = self.scrub(text);
        for (_, base, name) in &self.values {
            let tokens: Vec<String> = crate::correlate::secret_tokens(&out, base)
                .into_iter()
                .map(|(token, _)| token.to_owned())
                .collect();
            for token in tokens {
                out = out.replace(&token, &format!("{{secret {name}}}"));
            }
        }
        out
    }

    fn scrub_raw(&self, text: &str) -> Vec<Piece> {
        let mut pieces = Vec::new();
        let mut kept = String::new();
        let mut i = 0;
        'scan: while i < text.len() {
            let rest = &text[i..];
            for (value, base, _) in &self.values {
                if rest.starts_with(value.as_str()) {
                    if !kept.is_empty() {
                        pieces.push((std::mem::take(&mut kept), false));
                    }
                    pieces.push((format!("{base}raw__"), true));
                    i += value.len();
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
        let decoders: [(&str, fn(&str) -> Decoded, &[char]); 4] = [
            ("url", |t| decode_url(t, false), &['%']),
            ("url", |t| decode_url(t, true), &['%', '+']),
            ("json", decode_json, &['\\']),
            ("html", decode_html, &['&']),
        ];
        for (encoding, decode, marks) in decoders {
            if !text.contains(marks) {
                continue;
            }
            let (bytes, from) = decode(text);
            for (value, base, name) in &self.values {
                let needle = value.as_bytes();
                if needle.len() > bytes.len() {
                    continue;
                }
                for found in bytes
                    .windows(needle.len())
                    .enumerate()
                    .filter(|(_, w)| *w == needle)
                    .map(|(at, _)| at)
                {
                    let spans = &from[found..found + needle.len()];
                    let (start, end) = (spans[0].0, spans[needle.len() - 1].1);
                    // A character from part of an escape is no occurrence.
                    if (found > 0 && from[found - 1] == spans[0])
                        || from.get(found + needle.len()) == Some(&spans[needle.len() - 1])
                        || !text.is_char_boundary(start)
                        || !text.is_char_boundary(end)
                    {
                        continue;
                    }
                    let kind = kind_of(encoding, value, &text[start..end]).unwrap_or_else(|| {
                        *self.unspelled.borrow_mut().entry(name.clone()).or_default() += 1;
                        encoding
                    });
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
            Err(error) => engine.encode(self.scrub_bytes(&error.into_bytes())),
        }
    }

    /// Bytes that are not all UTF-8: each run of text in them scrubbed as text (raw, percent-,
    /// JSON- or HTML-encoded), the other bytes kept. A secret is text, so it never spans them.
    fn scrub_bytes(&self, bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len());
        let mut rest = bytes;
        loop {
            match std::str::from_utf8(rest) {
                Ok(text) => {
                    out.extend_from_slice(self.scrub(text).as_bytes());
                    return out;
                }
                Err(error) => {
                    let valid = error.valid_up_to();
                    let text = std::str::from_utf8(&rest[..valid]).unwrap_or_default();
                    out.extend_from_slice(self.scrub(text).as_bytes());
                    let bad = error.error_len().unwrap_or(rest.len() - valid);
                    out.extend_from_slice(&rest[valid..valid + bad]);
                    rest = &rest[valid + bad..];
                }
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

    /// The captured parts of a HAR entry: URLs, header names and values, query names and values,
    /// bodies, messages, the server's address and cookies. Its structure (methods, statuses,
    /// kinds, request ids, markers' ids) stays; the markers' names are labels already.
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
        // No token is replayed in a header name or as the server's address: they are labels.
        if let Some(Value::String(address)) = entry.get_mut("serverIPAddress") {
            *address = self.label(address);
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
                if let Some(Value::String(name)) = pair.get_mut("name") {
                    *name = if header {
                        self.label(name)
                    } else {
                        self.scrub(name)
                    };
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
        for received in entry
            .get_mut("_serverSentEvents")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            for field in ["event", "id", "data"] {
                if let Some(value) = received.get_mut(field) {
                    self.text(value);
                }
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
            for key in ["name", "domain", "path"] {
                if let Some(Value::String(text)) = cookie.get_mut(key) {
                    *text = self.label(text);
                }
            }
        }
    }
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
                scrubber.label(&match event["error"].as_str().filter(|e| !e.is_empty()) {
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
                    name: scrubber.label(&text(&event["name"])),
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
                name: scrubber.label(&text(&event["transaction"])),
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
    let mut secret_names: Vec<String> = transactions
        .values()
        .filter(|t| t.name.contains("{secret "))
        .map(|t| format!("\"{}\"", t.name))
        .collect();
    secret_names.sort();
    secret_names.dedup();
    if !secret_names.is_empty() {
        notes.push(format!("the name of transaction(s) {} held a secret: a result name never shows one, so it says which secret instead", secret_names.join(", ")));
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

    // Server-sent events by stream, as the HAR import reads them.
    let mut streams: HashMap<&str, (Vec<Value>, bool)> = HashMap::new();
    for &event in &events {
        if event["type"] != "serverSentEvent" {
            continue;
        }
        let Some(id) = event["requestId"].as_str() else {
            continue;
        };
        let (received, truncated) = streams.entry(id).or_default();
        if event["dropped"] == true || event["truncated"] == true {
            *truncated = true;
        }
        if event["dropped"] == true {
            continue;
        }
        let at = start_of(event);
        let mut message = json!({
            "time": (offset + at) / 1000.0,
            "event": event["eventName"].as_str().unwrap_or("message"),
            "id": text(&event["eventId"]),
            "data": text(&event["data"]),
        });
        // The transaction it arrived in: the import waits for it there, also where that
        // transaction sent nothing else. Without one (the browser reported it after the
        // transaction it arrived in ended), the transaction open at its time, the one that
        // started last; outside every one, by the same rules as a request.
        let id = event["transactionId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .or_else(|| {
                ordered
                    .iter()
                    .rev()
                    .find(|(_, t)| t.start <= at && at <= t.end)
                    .map(|(id, _)| id.as_str())
            });
        if let Some((id, name, outside, before)) = mark(id, at) {
            let mut marker = json!({ "transactionId": id, "transactionName": name });
            if outside {
                marker["outside"] = json!(true);
            }
            if before {
                marker["before"] = json!(true);
            }
            message["_breaktest"] = marker;
        }
        received.push(message);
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
                let file = scrubber.label(&text(&event["file"]));
                if file != text(&event["file"]) {
                    notes.push(format!("the name of a data file the flow read holds a secret, so the HTTP flow reads `{file}`: give it the file's name"));
                }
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
                    "file": file,
                    "options": event["options"]
                        .as_object()
                        .into_iter()
                        .flatten()
                        .map(|(key, value)| {
                            let value = match value {
                                Value::String(text) => json!(scrubber.label(text)),
                                other => other.clone(),
                            };
                            (key.clone(), value)
                        })
                        .collect::<Map<String, Value>>(),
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
                cut.push(scrubber.label(&text(&event["name"])));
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
            if let Some((received, truncated)) =
                event["requestId"].as_str().and_then(|id| streams.get(id))
                && event["status"] == 200
            {
                node["_serverSentEvents"] = json!(received);
                if *truncated {
                    node["_serverSentEventsTruncated"] = json!(true);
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

    for (name, count) in scrubber.unspelled.borrow().iter() {
        notes.push(format!("{count} occurrence(s) of secret `{name}` were sent in a spelling that is not reproduced: sent in the standard encoding"));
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
                "flowName": scrubber.label(&chosen.name),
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
    // What responses set so far: name, value, the cookie's domain and path, and the host
    // that set it.
    let mut served: Vec<(String, String, String, String, String)> = Vec::new();
    // The host of the page's document, for events without `cookiesBlocked`.
    let mut document_host: Option<String> = None;
    // The value each cookie (name, domain, path) has in the flow so far.
    let mut current: HashMap<(String, String, String), String> = HashMap::new();
    // Cookies a request's cookie list named (not `HttpOnly`): whether `Secure`, and the hosts
    // that sent them.
    let mut known: HashMap<(String, String, String), (bool, std::collections::BTreeSet<String>)> =
        HashMap::new();
    for (position, &event) in requests.iter().enumerate() {
        let url = text(&event["url"]);
        let host = crate::har::host_of(&url);
        let path = url
            .split_once("://")
            .and_then(|(_, rest)| rest.find('/').map(|i| &rest[i..]))
            .unwrap_or("/")
            .split(['?', '#'])
            .next()
            .unwrap_or("/")
            .to_owned();
        if event["resourceType"] == "document" {
            document_host = Some(host.clone());
        }
        // Cookies Chromium had for this request but withheld (SameSite, Secure, …): not sent,
        // and not removed. Events without that list say nothing of a cross-site request.
        let withheld: Option<Vec<(String, String, String)>> =
            event["cookiesBlocked"].as_array().map(|list| {
                list.iter()
                    .filter_map(|c| {
                        Some((
                            c["name"].as_str()?.to_owned(),
                            text(&c["domain"])
                                .trim_start_matches('.')
                                .to_owned()
                                .or(&host),
                            c["path"].as_str().unwrap_or("/").to_owned(),
                        ))
                    })
                    .collect()
            });
        let inferable = withheld.is_some() || document_host.as_ref().is_none_or(|d| *d == host);
        // A cookie that applies to this request and was sent by its host before, but is not
        // sent now, not withheld, and no response removed it: the page's script removed it.
        if let Some(list) = event["cookies"].as_array().filter(|_| inferable) {
            let https = url.starts_with("https:") || url.starts_with("wss:");
            let path = path.as_str();
            let sent: Vec<(&str, String, String)> = list
                .iter()
                .filter_map(|c| {
                    Some((
                        c["name"].as_str()?,
                        text(&c["domain"])
                            .trim_start_matches('.')
                            .to_owned()
                            .or(&host),
                        c["path"].as_str().unwrap_or("/").to_owned(),
                    ))
                })
                .collect();
            let mut removed: Vec<(String, String, String)> = known
                .iter()
                .filter(|((name, domain, cookie_path), (secure, hosts))| {
                    hosts.contains(&host)
                        && domain_matches(&host, domain)
                        && path_matches(path, cookie_path)
                        && (!secure || https)
                        && !sent
                            .iter()
                            .any(|(n, d, p)| n == name && d == domain && p == cookie_path)
                        && !withheld
                            .iter()
                            .flatten()
                            .any(|(n, d, p)| n == name && d == domain && p == cookie_path)
                })
                .map(|(key, _)| key.clone())
                .collect();
            removed.sort();
            for key in removed {
                known.remove(&key);
                current.remove(&key);
                let (name, domain, path) = key;
                out.entry(position)
                    .or_default()
                    .push(json!({ "name": name, "domain": domain, "path": path, "removed": true }));
            }
            for c in list.iter().filter(|c| c["httpOnly"] != true) {
                if let Some(name) = c["name"].as_str() {
                    let key = (
                        name.to_owned(),
                        text(&c["domain"])
                            .trim_start_matches('.')
                            .to_owned()
                            .or(&host),
                        c["path"].as_str().unwrap_or("/").to_owned(),
                    );
                    let entry = known.entry(key).or_default();
                    entry.0 = c["secure"] == true;
                    entry.1.insert(host.clone());
                }
            }
        }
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
            // With Chromium's list the cookie is known exactly; without it, by name and host.
            let exact = event["cookies"].is_array();
            let explained = served.iter().any(|(n, v, d, p, from)| {
                *n == name
                    && *v == value
                    && if exact {
                        *d == domain && *p == path
                    } else {
                        domain_matches(from, &domain)
                    }
            });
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
                let name = name.trim().to_owned();
                let (domain, cookie_path) = set_cookie_place(set, &host, &path);
                let key = (name.clone(), domain.clone(), cookie_path.clone());
                // A removal the HTTP client replays from the same `Set-Cookie` itself: that
                // cookie, no other of its name.
                if expired(set, event["startEpochMs"].as_f64()) {
                    known.remove(&key);
                    current.remove(&key);
                    continue;
                }
                served.push((
                    name,
                    value.trim().to_owned(),
                    domain,
                    cookie_path,
                    host.clone(),
                ));
            }
        }
    }
    out
}

/// The domain and path of the cookie a `Set-Cookie` of a response to `host` and `path` sets:
/// its `Domain` (else the host, host-only) and its `Path` (else the request path's directory,
/// RFC 6265 5.1.4).
fn set_cookie_place(set: &str, host: &str, path: &str) -> (String, String) {
    let mut domain = host.to_ascii_lowercase();
    let mut cookie_path = None;
    for attribute in set.split(';').skip(1) {
        let (key, value) = attribute.split_once('=').unwrap_or((attribute, ""));
        match key.trim().to_ascii_lowercase().as_str() {
            "domain" if !value.trim().is_empty() => {
                domain = value.trim().trim_start_matches('.').to_ascii_lowercase()
            }
            "path" if value.trim().starts_with('/') => cookie_path = Some(value.trim().to_owned()),
            _ => {}
        }
    }
    let default = match path.rfind('/') {
        Some(0) | None => "/".to_owned(),
        Some(at) => path[..at].to_owned(),
    };
    (domain, cookie_path.unwrap_or(default))
}

/// Whether a request to `path` sends a cookie of `cookie_path` (RFC 6265 5.1.4).
fn path_matches(path: &str, cookie_path: &str) -> bool {
    path == cookie_path
        || (path.starts_with(cookie_path)
            && (cookie_path.ends_with('/') || path[cookie_path.len()..].starts_with('/')))
}

/// Whether a `Set-Cookie` removes its cookie: `Max-Age` of zero or less, or an `Expires` before
/// `now` (milliseconds since the epoch; a date before 2000 when it is not known).
fn expired(set: &str, now: Option<f64>) -> bool {
    let mut expires = None;
    for attribute in set.split(';').skip(1) {
        let (key, value) = attribute.split_once('=').unwrap_or((attribute, ""));
        match key.trim().to_ascii_lowercase().as_str() {
            "max-age" => return value.trim().parse::<i64>().is_ok_and(|age| age <= 0),
            "expires" => expires = http_date(value.trim()),
            _ => {}
        }
    }
    expires.is_some_and(|at| at < now.unwrap_or(946_684_800_000.0))
}

/// An HTTP date (`Thu, 01 Jan 1970 00:00:00 GMT`, also with `-` between the date's parts) in
/// milliseconds since the epoch.
fn http_date(text: &str) -> Option<f64> {
    let words: Vec<&str> = text
        .split([' ', '-', ','])
        .filter(|w| !w.is_empty())
        .collect();
    let at = words
        .iter()
        .position(|w| w.bytes().all(|b| b.is_ascii_digit()))?;
    let day: i64 = words.get(at)?.parse().ok()?;
    let month = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ]
    .iter()
    .position(|m| {
        words
            .get(at + 1)
            .is_some_and(|w| w.to_ascii_lowercase().starts_with(m))
    })? as i64
        + 1;
    let mut year: i64 = words.get(at + 2)?.parse().ok()?;
    if year < 100 {
        year += if year < 70 { 2000 } else { 1900 };
    }
    let mut clock = words.get(at + 3).unwrap_or(&"0:0:0").split(':');
    let mut part = || {
        clock
            .next()
            .and_then(|p| p.parse::<i64>().ok())
            .unwrap_or(0)
    };
    let (hours, minutes, seconds) = (part(), part(), part());
    // Days since 1970-01-01 (Howard Hinnant).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(((days * 86_400 + hours * 3600 + minutes * 60 + seconds) * 1000) as f64)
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
        // Each spelling gets a token of the kind that spells it so; one no kind spells, the
        // standard kind, counted.
        for (sent, kind) in [
            ("p@ss word\"1", "raw"),
            ("p%40ss%20word%221", "url"),
            ("p%40ss+word%221", "url-p"),
            ("p@ss word\\\"1", "json"),
            // No hex letter: the standard spelling.
            ("p%40ss%20word%221".to_ascii_lowercase().as_str(), "url"),
            ("p@ss word&quot;1", "html"),
            ("p@ss word&#34;1", "html-34"),
            ("p%40ss%20w%6Frd%221", "url"),
            ("p&#64;ss word&#34;1", "html"),
        ] {
            let scrubbed = scrubber.scrub(&format!("x={sent}&y"));
            assert_eq!(scrubbed, format!("x=__bt_n0nce_1_{kind}__&y"), "{sent}");
        }
        assert_eq!(
            scrubber.unspelled.borrow().get("password"),
            Some(&2),
            "the last two"
        );
        let short = Secrets::new(&tokens(&[("pin".into(), "12".into())], "n0nce"));
        assert_eq!(
            short.scrub("a=12&b=123&__bt_secret_12__"),
            "a=__bt_n0nce_1_raw__&b=__bt_n0nce_1_raw__3&__bt_secret___bt_n0nce_1_raw____"
        );
    }

    /// Nothing the scrubber or the export meets panics, whatever stands around a `&`, `%`, `\u`
    /// or a token: multi-byte characters at every position, cut escapes, lone surrogates.
    #[test]
    fn nasty_text_never_panics_the_scrubber_or_the_export() {
        let scrubber = Secrets::new(&tokens(&[("pw".into(), "s3cr\u{e9}t&<".into())], "n0nce"));
        let mut texts: Vec<String> = Vec::new();
        let pieces = [
            "&",
            "&#",
            "&#x",
            "&#x;",
            "&#;",
            "&#1114112;",
            "&#xD800;",
            "&abcdefghij\u{e9}",
            "&amp",
            "%",
            "%E",
            "%E9",
            "%C3",
            "%C3%A9",
            "%zz",
            "\\",
            "\\u",
            "\\u12",
            "\\uD800",
            "\\uD800\\u",
            "\\uDC00",
            "\\u00e9",
            "\\\"",
            "__bt_n0nce_1_",
            "__bt_n0nce_1_raw",
            "__bt_n0nce_1_raw__",
            "s3cr",
            "\u{e9}t&<",
            "s3cr%C3%A9t%26%3C",
            "s3cr\\u00e9t&<",
        ];
        for a in pieces {
            for b in pieces {
                for wide in ["", "\u{e9}", "\u{20ac}", "\u{1f600}"] {
                    texts.push(format!("{wide}{a}{wide}{b}{wide}"));
                    texts.push(format!("{a}{wide}{b}"));
                }
            }
        }
        // The 12-byte window of an entity, with a wide character at each place in it.
        for at in 0..14 {
            let mut text = "&".to_owned();
            for i in 0..14 {
                text.push(if i == at { '\u{e9}' } else { 'x' });
            }
            text.push(';');
            texts.push(text);
        }
        for text in &texts {
            let _ = scrubber.scrub(text);
            let _ = scrubber.label(text);
            let _ = scrubber.scrub_header(text);
            let _ = scrubber.scrub_bytes(text.as_bytes());
        }
        // The whole export, every text in every captured place.
        let events: Vec<Value> = std::iter::once(serde_json::json!({
            "type": "inputs", "source": "secret", "name": "pw", "value": "s3cr\u{e9}t&<"}))
        .chain(texts.iter().take(400).enumerate().map(|(i, text)| {
            serde_json::json!({
                "type": "sample", "kind": "request", "resourceType": "fetch", "status": 200,
                "name": text, "url": format!("http://shop.test/{i}?q={text}"), "method": "POST",
                "startMs": i as f64, "startEpochMs": 1.0e12 + i as f64, "error": text,
                "requestHeaders": format!("POST http://shop.test/{i}\nX-A: {text}\nCookie: c={text}"),
                "responseHeaders": format!("HTTP/1.1 200 OK\nSet-Cookie: d={text}; Path={text}"),
                "requestBody": text, "responseBody": text,
                "transaction": text, "transactionId": "t",
            })
        }))
        .collect();
        let root = har(&events, None).unwrap();
        assert!(!root.to_string().contains("s3cr\u{e9}t&<"));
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

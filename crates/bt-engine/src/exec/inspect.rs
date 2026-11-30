//! What a validation run for the Studio shows of a request beyond the exchange itself: the
//! user's variables as they were when the request finished, with the ones the request
//! changed marked, and the request's `id`.
//!
//! Only a validation run that prints events comes here. A load run never does: the snapshot
//! before a request is taken where such a run announces the request, and the one after it
//! where it puts the exchange into its event. [`SNAPSHOTS`] counts them, so a test can tell.

use super::*;
use std::sync::atomic::AtomicU64;

/// How many variable snapshots were taken in this process. Stays 0 in load runs.
pub static SNAPSHOTS: AtomicU64 = AtomicU64::new(0);

/// A variable's value in an event is cut at this many bytes.
const VALUE_LIMIT: usize = 4096;

pub(super) fn image_type(body: &[u8], content_type: Option<&str>) -> Option<&'static str> {
    if body.starts_with(b"\xff\xd8\xff") {
        return Some("image/jpeg");
    }
    if body.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("image/png");
    }
    if body.starts_with(b"GIF87a") || body.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if body.starts_with(b"RIFF") && body.get(8..12) == Some(b"WEBP") {
        return Some("image/webp");
    }
    if body.get(4..12) == Some(b"ftypavif") || body.get(4..12) == Some(b"ftypavis") {
        return Some("image/avif");
    }
    if body.starts_with(b"BM") && body.get(6..10) == Some(&[0; 4]) {
        return Some("image/bmp");
    }
    if body.starts_with(b"\0\0\x01\0") && body.get(4..6).is_some_and(|count| count != [0, 0]) {
        return Some("image/x-icon");
    }

    let content_type = content_type?.split(';').next()?.trim();
    [
        "image/jpeg",
        "image/png",
        "image/gif",
        "image/webp",
        "image/avif",
        "image/bmp",
        "image/x-icon",
        "image/vnd.microsoft.icon",
        "image/svg+xml",
    ]
    .into_iter()
    .find(|mime| content_type.eq_ignore_ascii_case(mime))
}

/// Whether a body is not text in `encoding`: only checked for UTF-8, the default.
pub(super) fn is_binary(bytes: &[u8], encoding: Option<&'static encoding_rs::Encoding>) -> bool {
    encoding.is_none_or(|e| e == encoding_rs::UTF_8) && std::str::from_utf8(bytes).is_err()
}

/// A user's variables by name, sorted.
type Snapshot = Vec<(String, String)>;

/// What the recorder of a validation run keeps for this; empty and untouched in a load run.
#[derive(Default)]
pub struct Inspect {
    /// The variables before a request that is under way, by user and request.
    before: std::collections::HashMap<(u64, usize), Snapshot>,
    /// What the next request event carries: `variables` and `rec`.
    shown: Cell<Option<serde_json::Map<String, serde_json::Value>>>,
}

impl Inspect {
    /// What the request event being written carries, once.
    pub(crate) fn take(&self) -> Option<serde_json::Map<String, serde_json::Value>> {
        self.shown.take()
    }

    /// What the next request event carries: for a browser request, which has no variables.
    pub(super) fn show(&self, shown: serde_json::Map<String, serde_json::Value>) {
        self.shown.set(Some(shown));
    }
}

impl User<'_> {
    fn snapshot(&self) -> Snapshot {
        SNAPSHOTS.fetch_add(1, Ordering::Relaxed);
        let vars = self.vars.borrow();
        let mut out: Snapshot = vars
            .iter()
            .enumerate()
            .filter_map(|(slot, value)| {
                value.as_ref().map(|value| {
                    (
                        self.program
                            .vars
                            .get(slot)
                            .cloned()
                            .or_else(|| self.js_names.borrow().get(&slot).cloned())
                            .unwrap_or_else(|| format!("flow:{slot}")),
                        value.clone(),
                    )
                })
            })
            .collect();
        out.extend(
            self.extra
                .borrow()
                .iter()
                .map(|(name, value)| (name.clone(), value.clone())),
        );
        out.sort();
        out
    }

    /// The user's variables as an `inputs` event shows them: `values` by name, each cut at
    /// [`VALUE_LIMIT`] bytes, and `truncated`, the names of those that were cut, when any were.
    pub(super) fn input_variables(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut values = serde_json::Map::new();
        let mut truncated = Vec::new();
        for (name, value) in self.snapshot() {
            let mut end = value.len().min(VALUE_LIMIT);
            while !value.is_char_boundary(end) {
                end -= 1;
            }
            if end < value.len() {
                truncated.push(serde_json::Value::from(name.as_str()));
            }
            values.insert(name, value[..end].into());
        }
        let mut event = serde_json::Map::new();
        event.insert("source".into(), "variables".into());
        event.insert("values".into(), values.into());
        if !truncated.is_empty() {
            event.insert("truncated".into(), truncated.into());
        }
        event
    }

    /// Notes the variables before `request` is prepared and sent.
    pub(super) fn inspect_before(&self, request: &Request) {
        let snapshot = self.snapshot();
        self.recorder
            .borrow_mut()
            .inspect
            .before
            .insert((self.id, request as *const Request as usize), snapshot);
    }

    pub(super) fn inspect_cancel(&self, request: &Request) {
        self.recorder
            .borrow_mut()
            .inspect
            .before
            .remove(&(self.id, request as *const Request as usize));
    }

    /// Hands the variables after `request`, and which of them it set or changed, to the
    /// request's event.
    pub(super) fn inspect_after(
        &self,
        request: &Request,
        sent: Option<&crate::http::Prepared>,
        response: Option<&crate::http::Response>,
        image_type: Option<&str>,
    ) {
        let after = self.snapshot();
        let mut recorder = self.recorder.borrow_mut();
        let before = recorder
            .inspect
            .before
            .remove(&(self.id, request as *const Request as usize))
            .unwrap_or_default();
        let variables: Vec<serde_json::Value> = after
            .iter()
            .map(|(name, value)| {
                let changed = before
                    .binary_search_by(|(known, _)| known.as_str().cmp(name))
                    .map_or(true, |at| before[at].1 != *value);
                let mut end = value.len().min(VALUE_LIMIT);
                while !value.is_char_boundary(end) {
                    end -= 1;
                }
                let mut variable =
                    serde_json::json!({"name": name, "value": value[..end], "changed": changed});
                if end < value.len() {
                    variable["truncated"] = true.into();
                }
                variable
            })
            .collect();
        let mut shown = serde_json::Map::new();
        shown.insert("variables".into(), variables.into());
        let truncated = response.is_some_and(|r| {
            !r.body.is_empty()
                && r.stats
                    .as_ref()
                    .is_some_and(|stats| stats.decoded_bytes.is_none())
        });
        shown.insert("responseBodyTruncated".into(), truncated.into());
        if let (Some(response), Some(mime_type)) = (response, image_type) {
            use base64::Engine as _;
            let mut image = serde_json::json!({"mimeType": mime_type, "size": response.body.len()});
            if !truncated {
                image["base64"] = base64::engine::general_purpose::STANDARD
                    .encode(&response.body)
                    .into();
            }
            shown.insert("responseImage".into(), image);
        }
        // The request as sent: its method, and a body that is not text in the request's
        // character set as base64 (the event's `requestBody` is then absent).
        if let Some(sent) = sent {
            shown.insert("method".into(), sent.method.as_str().into());
            if !sent.body.is_empty() {
                shown.insert("requestBodySize".into(), sent.body.len().into());
                shown.insert("requestBodyTruncated".into(), false.into());
                if is_binary(&sent.body, request.encoding) {
                    use base64::Engine as _;
                    shown.insert(
                        "requestBodyBase64".into(),
                        base64::engine::general_purpose::STANDARD
                            .encode(&sent.body)
                            .into(),
                    );
                }
            }
        }
        if let Some(id) = &request.id {
            // On the wire the sample keeps its field name `rec`: Studio and the agents read it.
            shown.insert("rec".into(), (&**id).into());
        }
        recorder.inspect.shown.set(Some(shown));
    }
}

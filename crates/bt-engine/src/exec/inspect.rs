//! What a validation run for the Studio shows of a request beyond the exchange itself: the
//! user's variables as they were when the request finished, with the ones the request
//! changed marked, and the request's `id`.
//!
//! Only a validation run that prints events comes here. A load run never does: the snapshot
//! before a request is taken where such a run announces the request, and the one after it
//! where it puts the exchange into its event. [`SNAPSHOTS`] counts them, so a test can tell.

use super::*;
use std::sync::atomic::AtomicU64;
use super::request::SHOWN_BODY;

/// How many variable snapshots were taken in this process. Stays 0 in load runs.
pub static SNAPSHOTS: AtomicU64 = AtomicU64::new(0);

/// A variable's value in an event is cut at this many bytes.
const VALUE_LIMIT: usize = 4096;

/// Whether a body (cut at a limit, so possibly in the middle of a character) is not text in
/// `encoding`: only checked for UTF-8, the default; other character sets show as text.
pub(super) fn is_binary(bytes: &[u8], encoding: Option<&'static encoding_rs::Encoding>) -> bool {
    encoding.is_none_or(|e| e == encoding_rs::UTF_8) && std::str::from_utf8(bytes).is_err_and(|e| e.error_len().is_some())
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
}

impl User<'_> {
    fn snapshot(&self) -> Snapshot {
        SNAPSHOTS.fetch_add(1, Ordering::Relaxed);
        let vars = self.vars.borrow();
        let mut out: Snapshot = vars.iter().enumerate().filter_map(|(slot, value)| value.as_ref().map(|value| (self.program.vars.get(slot).cloned().or_else(||self.js_names.borrow().get(&slot).cloned()).unwrap_or_else(||format!("flow:{slot}")), value.clone()))).collect();
        out.extend(self.extra.borrow().iter().map(|(name, value)| (name.clone(), value.clone())));
        out.sort();
        out
    }

    /// Notes the variables before `request` is prepared and sent.
    pub(super) fn inspect_before(&self, request: &Request) {
        let snapshot = self.snapshot();
        self.recorder.borrow_mut().inspect.before.insert((self.id, request as *const Request as usize), snapshot);
    }

    pub(super) fn inspect_cancel(&self, request: &Request) {
        self.recorder.borrow_mut().inspect.before.remove(&(self.id, request as *const Request as usize));
    }

    /// Hands the variables after `request`, and which of them it set or changed, to the
    /// request's event.
    pub(super) fn inspect_after(&self, request: &Request, sent: Option<&crate::http::Prepared>) {
        let after = self.snapshot();
        let mut recorder = self.recorder.borrow_mut();
        let before = recorder.inspect.before.remove(&(self.id, request as *const Request as usize)).unwrap_or_default();
        let variables: Vec<serde_json::Value> = after
            .iter()
            .map(|(name, value)| {
                let changed = before.binary_search_by(|(known, _)| known.as_str().cmp(name)).map_or(true, |at| before[at].1 != *value);
                let mut end = value.len().min(VALUE_LIMIT);
                while !value.is_char_boundary(end) {
                    end -= 1;
                }
                let mut variable = serde_json::json!({"name": name, "value": value[..end], "changed": changed});
                if end < value.len() {
                    variable["truncated"] = true.into();
                }
                variable
            })
            .collect();
        let mut shown = serde_json::Map::new();
        shown.insert("variables".into(), variables.into());
        // The request as sent: its method, and a body that is not text in the request's
        // character set as base64 (the event's `requestBody` is then absent).
        if let Some(sent) = sent {
            shown.insert("method".into(), sent.method.as_str().into());
            if !sent.body.is_empty() {
                shown.insert("requestBodySize".into(), sent.body.len().into());
                if sent.body.len() > SHOWN_BODY {
                    shown.insert("requestBodyTruncated".into(), true.into());
                }
                if is_binary(&sent.body[..sent.body.len().min(SHOWN_BODY)], request.encoding) {
                    use base64::Engine as _;
                    shown.insert("requestBodyBase64".into(), base64::engine::general_purpose::STANDARD.encode(&sent.body[..sent.body.len().min(SHOWN_BODY)]).into());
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

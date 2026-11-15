//! What a validation run for the Studio shows of a request beyond the exchange itself: the
//! user's variables as they were when the request finished, with the ones the request
//! changed marked, and the request's `rec` id.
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
        let mut out: Snapshot = vars.iter().enumerate().filter_map(|(slot, value)| value.as_ref().map(|value| (self.program.vars[slot].clone(), value.clone()))).collect();
        out.extend(self.extra.borrow().iter().map(|(name, value)| (name.clone(), value.clone())));
        out.sort();
        out
    }

    /// Notes the variables before `request` is prepared and sent.
    pub(super) fn inspect_before(&self, request: &Request) {
        let snapshot = self.snapshot();
        self.recorder.borrow_mut().inspect.before.insert((self.id, request as *const Request as usize), snapshot);
    }

    /// Hands the variables after `request`, and which of them it set or changed, to the
    /// request's event.
    pub(super) fn inspect_after(&self, request: &Request) {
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
        if let Some(rec) = &request.rec {
            shown.insert("rec".into(), (&**rec).into());
        }
        recorder.inspect.shown.set(Some(shown));
    }
}

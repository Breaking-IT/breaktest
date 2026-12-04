//! The sealed runs being read, kept open between reads.
//!
//! Opening a sealed run restores its block index from the bundle's checkpoints: about half a
//! second for an hour of 20 million requests in a release build, several seconds in a debug
//! build. Studio asks for a zoomed period's statistics, chart, errors and samples one call
//! at a time, so each of them paid that again. The store keeps a run it opened and notices
//! by itself when the run's directory was replaced (a trim, a re-import), so a kept run never
//! answers from data that is gone.
use super::{Result, run::key};
use bt_local_db::Embedded;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// How many runs stay open. An open run holds its index (tens of megabytes for an hour-long
/// run), so a few: the run shown and those it was just compared with.
const KEPT: usize = 4;

type Key = (PathBuf, String);
static OPEN: Mutex<Vec<(Key, Arc<Embedded>)>> = Mutex::new(Vec::new());

/// The store of the sealed run `id` of `root`, read-only, the most recently used kept last.
/// The run itself is loaded by the first query, which the store does once even when several
/// arrive together.
pub(super) fn sealed(root: &Path, id: &str) -> Result<Arc<Embedded>> {
    let wanted = (root.to_owned(), id.to_owned());
    let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(at) = open.iter().position(|(k, _)| *k == wanted) {
        let entry = open.remove(at);
        let db = entry.1.clone();
        open.push(entry);
        return Ok(db);
    }
    let db = Arc::new(Embedded::open(root, key()?, true)?);
    if open.len() >= KEPT {
        open.remove(0);
    }
    open.push((wanted, db.clone()));
    Ok(db)
}

/// Loads the run `id` now, so that the reads that follow need not.
pub(super) fn prepare(root: &Path, id: &str) -> Result<()> {
    sealed(root, id)?
        .admin(&format!("/runs/{id}/bundle"), &serde_json::json!({}))
        .map(drop)
}

/// Closes the runs of `root`: an edit is about to change or remove them.
pub(super) fn forget(root: &Path) {
    OPEN.lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|((dir, _), _)| dir != root);
}

#[cfg(test)]
pub(super) fn kept(root: &Path) -> Vec<String> {
    OPEN.lock()
        .unwrap()
        .iter()
        .filter(|((dir, _), _)| dir == root)
        .map(|((_, id), _)| id.clone())
        .collect()
}

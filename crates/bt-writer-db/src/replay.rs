//! One live producer lane retains immutable batch frames until the store proves
//! checkpoint coverage. This is deliberately volatile: restarting the producer
//! cannot recover an uncheckpointed suffix.

use sha2::{Digest, Sha256, digest::Output};
use std::collections::VecDeque;
use std::sync::Arc;

pub(super) fn limit() -> Result<usize, String> {
    match std::env::var("BT_DB_CHECKPOINT_REPLAY_BYTES") {
        Err(std::env::VarError::NotPresent) => Ok(0),
        value => value.ok().and_then(|v| v.parse().ok()).ok_or_else(|| {
            "BT_DB_CHECKPOINT_REPLAY_BYTES must be a byte count per lane (0 disables replay)".into()
        }),
    }
}

type Prefix = Output<Sha256>;

#[derive(Clone)]
pub(super) struct Frame {
    pub seq: u64,
    pub content_type: String,
    pub body: Arc<[u8]>,
    pub watermark: Option<i64>,
    pub request_rows: u64,
    through_rows: u64,
    prefix: Prefix,
}

impl Frame {
    // Include per-frame metadata so tiny batches can't grow an unlimited queue.
    // The limit counts live entries, excluding allocator and spare deque capacity.
    fn cost(content_type: &str, body: &[u8]) -> usize {
        size_of::<Self>() + 2 * size_of::<usize>() + content_type.len() + body.len()
    }
}

pub(super) struct Journal {
    limit: usize,
    bytes: usize,
    // Keep the checkpoint receipt even once all those frames are gone.
    low: u64,
    checkpoint_rows: u64,
    prefix: Prefix,
    frames: VecDeque<Frame>,
}

impl Journal {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            bytes: 0,
            low: 0,
            checkpoint_rows: 0,
            prefix: Prefix::default(),
            frames: VecDeque::new(),
        }
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn high(&self) -> u64 {
        self.frames.back().map_or(self.low, |frame| frame.seq)
    }

    pub fn get(&self, seq: u64) -> Option<&Frame> {
        let index = seq.checked_sub(self.low)?.checked_sub(1)?;
        self.frames.get(usize::try_from(index).ok()?)
    }

    pub fn rows_through(&self, sequence: u64) -> Option<u64> {
        if sequence == self.low {
            Some(self.checkpoint_rows)
        } else {
            self.get(sequence).map(|frame| frame.through_rows)
        }
    }

    /// Stage before the first send. On Ok(false), request a checkpoint and
    /// retry staging the same batch. Never evict an unverified frame.
    pub fn stage(
        &mut self,
        seq: u64,
        content_type: &str,
        body: &[u8],
        watermark: Option<i64>,
        request_rows: u64,
    ) -> Result<bool, String> {
        if self.high().checked_add(1) != Some(seq) {
            return Err(format!(
                "noncontiguous replay sequence {seq} after {}",
                self.high()
            ));
        }
        let cost = Frame::cost(content_type, body);
        if cost > self.limit {
            return Err(format!(
                "batch {seq} needs {cost} bytes, exceeding BT_DB_CHECKPOINT_REPLAY_BYTES={}",
                self.limit
            ));
        }
        if cost > self.limit - self.bytes {
            return Ok(false);
        }

        let through_rows = self
            .frames
            .back()
            .map_or(self.checkpoint_rows, |frame| frame.through_rows)
            .checked_add(request_rows)
            .ok_or("replay request row count overflow")?;
        let previous = self.frames.back().map_or(&self.prefix, |f| &f.prefix);
        let prefix = Sha256::new()
            .chain_update(previous)
            .chain_update(seq.to_le_bytes())
            .chain_update(Sha256::digest(body))
            .finalize();
        self.frames.push_back(Frame {
            seq,
            content_type: content_type.to_owned(),
            body: Arc::from(body),
            watermark,
            request_rows,
            through_rows,
            prefix,
        });
        self.bytes += cost;
        Ok(true)
    }

    /// Verify the store's accepted prefix *before* freeing any frames. A store
    /// restart can roll back accepted state, but never a proven checkpoint.
    pub fn reconcile(
        &mut self,
        accepted: u64,
        checkpoint: u64,
        replay_hash: &str,
    ) -> Result<(), String> {
        if checkpoint < self.low || checkpoint > accepted || accepted > self.high() {
            return Err(format!(
                "cannot reconcile checkpoint {checkpoint} and accepted sequence {accepted} with replay window {}..={}",
                self.low,
                self.high()
            ));
        }
        let expected = if accepted == self.low {
            &self.prefix
        } else {
            &self.get(accepted).ok_or("missing replay frame")?.prefix
        };
        if replay_hash != format!("{expected:x}") {
            return Err(format!("replay hash mismatch at sequence {accepted}"));
        }
        while self.low < checkpoint {
            let frame = self.frames.pop_front().expect("verified contiguous prefix");
            self.bytes -= Frame::cost(&frame.content_type, &frame.body);
            self.low = frame.seq;
            self.checkpoint_rows = frame.through_rows;
            self.prefix = frame.prefix;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Independent wire vectors for "first", "second", "third" (in that order).
    const ZERO: &str = "0000000000000000000000000000000000000000000000000000000000000000";
    const ONE: &str = "a22f4639c7039eb3438adf57028cf8735ad54316333316802b346203e14db1be";
    const TWO: &str = "c9ce928620145ad5e6578223aa0b1920585046d65e51a790b72a2c5daf99e266";
    const THREE: &str = "e0b7dcac0bc2d91e417552d4ecaec01a6d219818673660e18acf0c867931a01c";

    #[test]
    fn restart_replays_only_uncovered_frames_with_original_wire_metadata() {
        let mut journal = Journal::new(4096);
        journal.reconcile(0, 0, ZERO).unwrap();
        assert!(journal.stage(1, "plain", b"first", None, 1).unwrap());
        let mut buffer = *b"second";
        assert!(
            journal
                .stage(2, "compressed", &buffer, Some(99), 17)
                .unwrap()
        );
        buffer.fill(0);
        journal.reconcile(2, 1, TWO).unwrap();
        assert!(journal.get(1).is_none());
        journal.reconcile(1, 1, ONE).unwrap();
        let frame = journal.get(2).unwrap();
        assert_eq!(&*frame.body, b"second");
        assert_eq!(frame.content_type, "compressed");
        assert_eq!(frame.watermark, Some(99));
        assert_eq!(frame.request_rows, 17);
        assert_eq!(journal.rows_through(1), Some(1));
        assert_eq!(journal.rows_through(2), Some(18));
        journal.reconcile(2, 2, TWO).unwrap();
        journal.reconcile(2, 2, TWO).unwrap();
        assert_eq!(journal.bytes(), 0);
        assert!(journal.stage(3, "plain", b"third", None, 1).unwrap());
        journal.reconcile(3, 3, THREE).unwrap();
        assert_eq!((journal.low, journal.high()), (3, 3));
        assert_eq!(journal.rows_through(3), Some(19));
    }

    #[test]
    fn invalid_receipts_and_sequence_gaps_never_discard_frames() {
        let mut journal = Journal::new(4096);
        assert!(journal.stage(0, "x", b"first", None, 1).is_err());
        assert!(journal.stage(1, "x", b"first", None, 1).unwrap());
        assert!(journal.stage(1, "x", b"first", None, 1).is_err());
        assert!(journal.stage(3, "x", b"third", None, 1).is_err());
        assert!(journal.stage(2, "x", b"second", None, 1).unwrap());
        journal.reconcile(1, 1, ONE).unwrap();
        let bytes = journal.bytes();
        for (accepted, checkpoint, receipt) in [
            (0, 0, ZERO), // lost an acknowledged checkpoint
            (2, 0, TWO),
            (1, 2, ONE),   // checkpoint beyond accepted
            (3, 2, THREE), // unknown suffix
            (2, 2, ONE),   // different accepted prefix
            (2, 2, ""),
            (1, 1, ZERO),
        ] {
            assert!(journal.reconcile(accepted, checkpoint, receipt).is_err());
            assert_eq!(journal.bytes(), bytes);
            assert_eq!((journal.low, journal.high()), (1, 2));
            assert_eq!(&*journal.get(2).unwrap().body, b"second");
        }
    }

    #[test]
    fn budget_exhaustion_preserves_even_acknowledged_frames() {
        let mut journal = Journal::new(Frame::cost("x", b"second"));
        assert!(journal.stage(1, "x", b"too large", None, 1).is_err());
        assert!(journal.stage(1, "x", b"first", None, 1).unwrap());
        journal.reconcile(1, 0, ONE).unwrap();
        assert!(!journal.stage(2, "x", b"second", None, 1).unwrap());
        assert_eq!(journal.high(), 1);
        assert_eq!(&*journal.get(1).unwrap().body, b"first");
        journal.reconcile(1, 1, ONE).unwrap();
        assert!(journal.stage(2, "x", b"second", None, 1).unwrap());
        assert_eq!(journal.bytes(), journal.limit);
        journal.reconcile(2, 2, TWO).unwrap();
        assert_eq!(journal.bytes(), 0);
    }
}

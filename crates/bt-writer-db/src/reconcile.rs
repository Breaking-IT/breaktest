//! Replay is a property of a single, continuously running producer lane.
//! Preserve the original sequence and bytes, even if the store restarts again
//! while an earlier suffix is being sent.
use super::{Delivery, Lane, Reply, replay::Journal};
use serde_json::Value;
use std::time::Instant;

fn finish_deferred(reply: &Value) -> Result<bool, String> {
    match reply.get("finish_deferred") {
        None => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err("invalid finish_deferred flag in checkpoint replay receipt".into()),
    }
}

#[derive(PartialEq)]
struct Identity {
    generation: String,
    source: u64,
    epoch: u64,
}

pub(super) struct Replay {
    identity: Option<Identity>,
    journal: Journal,
    pub verified_request_rows: u64,
    pub deferred_finish: bool,
}

impl Replay {
    pub fn new(limit: usize) -> Self {
        Self {
            identity: None,
            journal: Journal::new(limit),
            verified_request_rows: 0,
            deferred_finish: false,
        }
    }

    /// One writer must never combine sources from two different runs or
    /// accidentally use the same source twice.
    pub fn check_lane(&self, previous: &[Lane]) -> Result<(), String> {
        let identity = self.identity.as_ref().ok_or("missing replay source")?;
        for lane in previous {
            let other = lane
                .replay
                .as_ref()
                .and_then(|r| r.identity.as_ref())
                .ok_or("missing replay source")?;
            if identity.generation != other.generation || identity.source == other.source {
                return Err("checkpoint replay requires distinct sources from the same run".into());
            }
        }
        Ok(())
    }

    fn verify(&mut self, reply: &Value, accepted: u64, durable: bool) -> Result<(), String> {
        let checkpoint = reply["checkpoint_sequence"]
            .as_u64()
            .ok_or("missing replay checkpoint sequence")?;
        if durable && checkpoint != accepted {
            return Err(format!(
                "checkpoint {checkpoint} does not cover sequence {accepted}"
            ));
        }
        let hash = reply["replay_hash"]
            .as_str()
            .ok_or("missing replay receipt")?;
        let stored = reply["replay_request_rows"]
            .as_u64()
            .ok_or("missing replay request count")?;
        let expected = self
            .journal
            .rows_through(accepted)
            .ok_or("unknown replay sequence")?;
        if expected != stored {
            return Err(format!(
                "replay request count mismatch at sequence {accepted}: expected {expected}, store reported {stored}"
            ));
        }
        self.journal.reconcile(accepted, checkpoint, hash)?;
        self.verified_request_rows = stored;
        Ok(())
    }

    pub fn hello(&mut self, reply: &Value, accepted: u64, finishing: bool) -> Result<i64, String> {
        if reply["checkpoint_replay"] != true {
            return Err(
                "BT_DB_CHECKPOINT_REPLAY_BYTES requires server support for checkpoint replay"
                    .into(),
            );
        }
        let identity = Identity {
            generation: reply["run_generation"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("missing run generation")?
                .to_owned(),
            source: reply["source"].as_u64().ok_or("missing source")?,
            epoch: reply["epoch"].as_u64().ok_or("missing epoch")?,
        };
        match &self.identity {
            Some(original) if *original != identity => {
                return Err("checkpoint replay identity changed".into());
            }
            None if accepted != 0 => return Err("checkpoint replay requires a fresh source".into()),
            _ => {}
        }
        let watermark = reply["watermark_us"]
            .as_i64()
            .ok_or("missing replay watermark")?;
        let finished = reply["finished"]
            .as_bool()
            .ok_or("missing replay finish state")?;
        if finish_deferred(reply)? {
            return Err("checkpoint replay cannot confirm a deferred finish".into());
        }
        if finished && !(finishing && accepted == self.journal.high()) {
            return Err("unexpected finished source during checkpoint replay".into());
        }
        self.verify(reply, accepted, finished)?;
        self.identity = Some(identity);
        self.deferred_finish = reply["deferred_finish"] == true;
        Ok(watermark)
    }

    pub fn ack(&mut self, request: Delivery<'_>, reply: &Value) -> Result<(), String> {
        let finish = request.path == "/finish";
        if finish && request.deferred_finish() != finish_deferred(reply)? {
            return Err("unexpected deferred finish acknowledgement".into());
        }
        let durable =
            request.path == "/checkpoint-replay" || (finish && !request.deferred_finish());
        self.verify(reply, request.sequence, durable)
    }
}

impl Lane {
    /// At most one batch is uncertain per lane. A reconnect can cover that
    /// batch, rewind to any retained prefix, or leave just a watermark to
    /// restore. Never move a watermark past a missing payload.
    pub(super) fn deliver_replay(
        &mut self,
        target: Delivery<'_>,
        request_rows: u64,
        deadline: Instant,
    ) -> Result<(), String> {
        if target.typed.is_some() {
            return Err("checkpoint replay requires encoded batches".into());
        }
        let mut staged = false;
        let wanted = self.watermark.max(target.watermark.unwrap_or(i64::MIN));
        loop {
            let frame;
            let watermark_body;
            let replay = self.replay.as_mut().unwrap();
            let journal = &mut replay.journal;
            let request = if self.sequence < journal.high() {
                frame = journal
                    .get(self.sequence + 1)
                    .ok_or("missing checkpoint replay frame")?
                    .clone();
                self.totals.replayed_batches += 1;
                self.totals.replayed_bytes += frame.body.len() as u64;
                self.totals.replayed_request_rows += frame.request_rows;
                Delivery {
                    path: "/ingest/batch",
                    sequence: frame.seq,
                    content_type: &frame.content_type,
                    body: &frame.body,
                    watermark: frame.watermark,
                    typed: None,
                }
            } else if target.path == "/ingest/batch" && !staged {
                if journal.stage(
                    target.sequence,
                    target.content_type,
                    target.body,
                    target.watermark,
                    request_rows,
                )? {
                    self.totals.replay_peak_bytes =
                        self.totals.replay_peak_bytes.max(journal.bytes());
                    staged = true;
                    target
                } else {
                    // Backpressure: don't send the new frame or drop older
                    // bytes until the store proves publication.
                    self.totals.replay_checkpoints += 1;
                    Delivery {
                        path: "/checkpoint-replay",
                        sequence: self.sequence,
                        content_type: "application/json",
                        body: b"{}",
                        watermark: None,
                        typed: None,
                    }
                }
            } else if self.watermark < wanted {
                // A standalone barrier can be lost even when every batch
                // survived. Restore it only after the entire prefix is back.
                watermark_body = serde_json::json!({"before_us":wanted}).to_string();
                Delivery {
                    path: "/watermark",
                    sequence: self.sequence,
                    content_type: "application/json",
                    body: watermark_body.as_bytes(),
                    watermark: Some(wanted),
                    typed: None,
                }
            } else if target.path == "/finish" {
                if target.deferred_finish() && !replay.deferred_finish {
                    // A restart renegotiated an older server. Require the
                    // synchronous barrier instead of sending an unknown option.
                    Delivery {
                        body: b"",
                        content_type: "application/octet-stream",
                        ..target
                    }
                } else {
                    target
                }
            } else {
                return Ok(());
            };
            match self.exchange(request, deadline)? {
                Reply::Ack(reply) => {
                    self.acknowledge(request, &reply)?;
                    if request.path == "/finish" {
                        return Ok(());
                    }
                }
                Reply::Conflict(detail) => {
                    let before = self.incarnation.clone();
                    let body = self.hello_body();
                    let hello = Delivery {
                        path: "/hello",
                        sequence: 0,
                        content_type: "application/json",
                        body: body.as_bytes(),
                        watermark: None,
                        typed: None,
                    };
                    let Reply::Ack(reply) = self.exchange(hello, deadline)? else {
                        return Err("BreakTest DB refused checkpoint replay hello".into());
                    };
                    // An administrator may seal after publication, before
                    // this lane gets its confirmation. Only the exact sealed
                    // finish may resolve a same-incarnation conflict. Register
                    // still checks identity, final prefix and durable coverage.
                    let changed = reply["incarnation"] != before;
                    let sealed_finish = request.path == "/finish"
                        && reply["sealed"] == true
                        && reply["finished"] == true;
                    if !changed && !sealed_finish {
                        return Err(format!(
                            "BreakTest DB rejected sequence {} in the same incarnation: 409 {detail}",
                            request.sequence
                        ));
                    }
                    self.register(&reply, request.path == "/finish")?;
                    self.totals.reconciliations += u64::from(changed);
                    if reply["finished"] == true {
                        return Ok(());
                    }
                }
            }
        }
    }
}

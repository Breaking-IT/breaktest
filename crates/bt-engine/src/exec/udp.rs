//! Publish UDP sends and receives through the same request, transaction and retry recorders as HTTP.
use super::*;
use crate::script::{FlatHeaders, NativeResponse};
use crate::udp::{Operation, Transfer};
use std::borrow::Cow;

struct UdpSample<'a, 'p> {
    user: &'a User<'p>,
    op: &'a Operation,
    tx: Option<&'a Tx>,
    started: Instant,
    transfer: Transfer,
    finished: bool,
}

impl UdpSample<'_, '_> {
    fn record(&self, elapsed: Duration, status: u16, received: u64, body: Option<&[u8]>, error: Option<&str>) {
        let sent = self.transfer.sent as u64;
        if let Some(tx) = self.tx {
            if error.is_some() {
                tx.failed.set(true);
            }
            tx.sent.set(tx.sent.get() + sent);
            tx.received.set(tx.received.get() + received);
        }
        let mut recorder = self.user.recorder.borrow_mut();
        let inspect = self.user.verbose && recorder.json;
        let show = inspect
            || error.is_some()
                && (recorder.studio_details
                    || recorder.rows.as_ref().is_some_and(|r| r.records_errors()));
        let url = show.then(|| {
            self.transfer
                .peer
                .map(|peer| format!("udp://{peer}"))
                .unwrap_or_default()
        });
        let request = show
            .then(|| self.op.payload.as_deref().map(display_body))
            .flatten();
        let response = show.then(|| body.map(display_body)).flatten();
        let detail = url.as_ref().map(|url| bt_writer_db::ErrorDetail {
            url,
            protocol: "UDP",
            message: error.unwrap_or(""),
            assertions: "",
            request_headers: "",
            response_headers: "",
            request_body: request.as_deref(),
            response_body: response.as_deref(),
        });
        recorder.record(&Sample {
            kind: Kind::Request,
            name: self.op.label(),
            elapsed,
            ok: error.is_none(),
            status,
            error,
            latency: elapsed,
            connect: None,
            sent,
            received,
            flow: self.user.validation_flow,
            parent: self.tx.map(|tx| tx.name.as_str()),
            transaction_id: self.tx.map(|tx| tx.id.as_str()),
            transaction_started: self.tx.map(|tx| tx.started),
            detail: detail.as_ref(),
            response_stats: None,
            recording_id: None,
            source_path: None,
        });
    }
}

fn display_body(data: &[u8]) -> Cow<'_, str> {
    if let Ok(text) = std::str::from_utf8(data)
        && !data.contains(&0)
    {
        return Cow::Borrowed(text);
    }
    use base64::Engine as _;
    Cow::Owned(format!(
        "base64:{}",
        base64::engine::general_purpose::STANDARD.encode(data)
    ))
}

impl Drop for UdpSample<'_, '_> {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        if self.user.ending.get() || self.user.run_stopped() {
            self.user.recorder.borrow_mut().interrupted += 1;
        } else {
            self.record(
                self.started.elapsed(),
                0,
                0,
                None,
                Some("UDP operation cancelled"),
            );
        }
    }
}

impl User<'_> {
    pub(super) async fn udp_sample(
        &self,
        op: &Operation,
        tx: Option<&Tx>,
    ) -> Option<(NativeResponse, Option<String>)> {
        if let Some(limit) = &self.max_rate {
            self.throttle(limit).await;
        }
        if self.run_stopped() {
            return None;
        }
        let inspect = self.verbose && self.recorder.borrow().json;
        if inspect {
            println!(
                "{}",
                serde_json::json!({"type": "requestStart", "name": op.label()})
            );
        }
        let mut sample = UdpSample {
            user: self,
            op,
            tx,
            started: Instant::now(),
            transfer: Transfer::default(),
            finished: false,
        };
        let exchange = self.udp.exchange(op, &mut sample.transfer, inspect);
        let result = match self.run_stop {
            Some(stop) => {
                tokio::select! { result = exchange => result, _ = stop.wait() => return None }
            }
            None => exchange.await,
        };
        let elapsed = sample.started.elapsed();
        let (packet, status, error) = match result {
            Ok(Some(packet)) => (Some(packet), 200, None),
            Ok(None) => (None, 204, None),
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                if op.optional_timeout() {
                    (None, 204, None)
                } else {
                    (None, 408, Some(e.to_string()))
                }
            }
            Err(e) => (None, 0, Some(format!("UDP: {e}"))),
        };
        let size = packet.as_ref().map_or(0, |p| p.size as u64);
        let body = packet.and_then(|p| p.body);
        sample.record(elapsed, status, size, body.as_deref(), error.as_deref());
        sample.finished = true;
        let ms = elapsed.as_secs_f64() * 1000.0;
        Some((
            NativeResponse {
                ok: error.is_none(),
                status,
                latency: ms,
                duration: ms,
                size,
                headers: FlatHeaders::default(),
                extracted: Default::default(),
                read_once: op.read_once,
                body: op.keep_body().then(|| body.unwrap_or_default()),
            },
            error,
        ))
    }
}

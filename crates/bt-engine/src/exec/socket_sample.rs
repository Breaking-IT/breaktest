//! Publish UDP, WebSocket and SSE operations through the same request, transaction and retry recorders as HTTP.
use super::*;
use crate::script::SocketOperation;
use crate::script::{FlatHeaders, NativeResponse};
use crate::udp::Transfer;
use crate::websocket::Action;
use std::borrow::Cow;

struct SocketSample<'a, 'p> {
    user: &'a User<'p>,
    name: &'a str,
    protocol: &'static str,
    payload: Option<&'a [u8]>,
    url: Option<&'a str>,
    id: Option<&'a str>,
    ws_sent: Option<Rc<Cell<usize>>>,
    handshake: Option<std::sync::Arc<std::sync::Mutex<crate::websocket::Handshake>>>,
    tx: Option<&'a Tx>,
    started: Instant,
    transfer: Transfer,
    finished: bool,
}

impl SocketSample<'_, '_> {
    fn record(
        &self,
        elapsed: Duration,
        status: u16,
        received: u64,
        body: Option<&[u8]>,
        error: Option<&str>,
    ) {
        let sent = self
            .ws_sent
            .as_ref()
            .map_or(self.transfer.sent, |s| s.get()) as u64;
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
            self.url
                .map(str::to_owned)
                .or_else(|| self.transfer.peer.map(|peer| format!("udp://{peer}")))
                .unwrap_or_default()
        });
        let request = show.then(|| self.payload.map(display_body)).flatten();
        let response = show.then(|| body.map(display_body)).flatten();
        let handshake = self.handshake.as_ref().map(|h| h.lock().unwrap());
        let request_head = handshake
            .as_ref()
            .map(|h| String::from_utf8_lossy(&h.request).into_owned())
            .unwrap_or_default();
        let response_head = handshake
            .as_ref()
            .map(|h| {
                let bytes = &h.response;
                let end = bytes
                    .windows(4)
                    .position(|w| w == b"\r\n\r\n")
                    .map_or(bytes.len(), |i| i + 4);
                String::from_utf8_lossy(&bytes[..end]).into_owned()
            })
            .unwrap_or_default();
        let handshake_body = handshake
            .as_ref()
            .and_then(|h| {
                h.response
                    .windows(4)
                    .position(|w| w == b"\r\n\r\n")
                    .map(|i| &h.response[i + 4..])
            })
            .filter(|b| status != 101 && !b.is_empty())
            .map(display_body);
        let detail = url.as_ref().map(|url| bt_writer_db::ErrorDetail {
            url,
            protocol: self.protocol,
            message: error.unwrap_or(""),
            assertions: "",
            request_headers: &request_head,
            response_headers: &response_head,
            request_body: request.as_deref(),
            response_body: response.as_deref().or(handshake_body.as_deref()),
        });
        recorder.record(&Sample {
            kind: Kind::Request,
            name: self.name,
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
            recording_id: self.id,
            source_path: None,
        });
    }
}

pub(crate) fn display_body(data: &[u8]) -> Cow<'_, str> {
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

impl Drop for SocketSample<'_, '_> {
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
                Some(&format!("{} operation cancelled", self.protocol)),
            );
        }
    }
}

impl User<'_> {
    pub(super) async fn socket_sample(
        &self,
        op: &SocketOperation,
        tx: Option<&Tx>,
    ) -> Option<(NativeResponse, Option<String>)> {
        if let Some(limit) = &self.max_rate {
            self.throttle(limit).await;
        }
        if self.run_stopped() {
            return None;
        }
        let inspect = self.verbose && self.recorder.borrow().json;
        let (protocol, name, payload, url, id, keep, read_once, optional_timeout, empty_status) =
            match op {
                SocketOperation::Udp(u) => (
                    "UDP",
                    u.label(),
                    u.payload.as_deref(),
                    None,
                    None,
                    u.keep_body(),
                    u.read_once,
                    u.optional_timeout(),
                    204,
                ),
                SocketOperation::Sse(s) => (
                    "SSE",
                    s.label(),
                    s.body.as_deref(),
                    s.url.as_deref(),
                    s.id.as_deref(),
                    true,
                    false,
                    s.action == crate::sse::Action::Receive && s.fail_on_timeout == Some(false),
                    if s.action == crate::sse::Action::Connect {
                        200
                    } else {
                        204
                    },
                ),
                SocketOperation::Ws(w) => (
                    "WebSocket",
                    w.label(),
                    (w.action == Action::Send).then_some(w.payload.as_ref()),
                    w.url.as_deref(),
                    w.id.as_deref(),
                    !w.discard,
                    w.read_once,
                    false,
                    if w.action == Action::Connect {
                        101
                    } else {
                        204
                    },
                ),
            };
        if inspect {
            println!(
                "{}",
                serde_json::json!({"type": "requestStart", "name": name})
            );
        }
        let mut sample = SocketSample {
            user: self,
            protocol,
            name,
            payload,
            url,
            id,
            ws_sent: None,
            handshake: ((inspect || self.recorder.borrow().studio_details)
                && matches!(op, SocketOperation::Ws(w) if w.action == Action::Connect))
            .then(|| Default::default()),
            tx,
            started: Instant::now(),
            transfer: Transfer::default(),
            finished: false,
        };
        let mut status_code = 0;
        let mut headers = ::http::HeaderMap::new();
        let mut extracted = std::collections::HashMap::new();
        let exchange = async {
            match op {
                SocketOperation::Udp(u) => {
                    self.udp.exchange(u, &mut sample.transfer, inspect).await
                }
                SocketOperation::Sse(s) => self
                    .sse
                    .exchange(
                        s,
                        &self.client,
                        self.recorder.clone(),
                        self.validation_flow,
                        &mut status_code,
                        &mut headers,
                    )
                    .await
                    .map(|event| {
                        event.map(|e| {
                            extracted
                                .insert("eventName".into(), crate::script::Extracted::Text(e.name));
                            extracted
                                .insert("eventId".into(), crate::script::Extracted::Text(e.id));
                            crate::udp::Datagram {
                                size: e.data.len(),
                                body: Some(e.data.into()),
                            }
                        })
                    }),
                SocketOperation::Ws(w) => {
                    let sent = Rc::new(Cell::new(0));
                    sample.ws_sent = Some(sent.clone());
                    self.websockets
                        .exchange(
                            w,
                            sent,
                            &self.client,
                            sample.handshake.clone(),
                            &mut status_code,
                            &self.recorder,
                            self.validation_flow,
                        )
                        .await
                }
            }
        };
        let result = match self.run_stop {
            Some(stop) => {
                tokio::select! { result = exchange => result, _ = stop.wait() => return None }
            }
            None => exchange.await,
        };
        if status_code != 0 {
            // The stream opening request received HTTP response headers.
            sample.transfer.sent = payload.map_or(0, <[u8]>::len);
        }
        let elapsed = sample.started.elapsed();
        let (packet, status, error) = match result {
            Ok(Some(packet)) => (Some(packet), 200, None),
            Ok(None) => (None, empty_status, None),
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                if optional_timeout {
                    (None, 204, None)
                } else {
                    (None, 408, Some(e.to_string()))
                }
            }
            Err(e) => (None, status_code, Some(format!("{protocol}: {e}"))),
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
                headers: if headers.is_empty() {
                    FlatHeaders::default()
                } else {
                    FlatHeaders::new(&headers)
                },
                extracted,
                read_once,
                body: keep.then(|| body.unwrap_or_default()),
            },
            error,
        ))
    }
}

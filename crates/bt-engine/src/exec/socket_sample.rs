//! Publish UDP, WebSocket and SSE operations through the same request, transaction and retry recorders as HTTP.
use super::*;
use crate::script::SocketOperation;
use crate::script::{FlatHeaders, NativeResponse};
use crate::udp::Transfer;
use crate::websocket::Action;
use bt_plan::model::ReportPolicy;
use std::borrow::Cow;

struct SocketSample<'a, 'p> {
    user: &'a User<'p>,
    name: &'a str,
    protocol: &'static str,
    report: ReportPolicy,
    payload: Option<&'a [u8]>,
    url: Option<&'a str>,
    id: Option<&'a str>,
    ws_sent: Option<Rc<Cell<usize>>>,
    sse: crate::sse::Trace,
    handshake: Option<crate::websocket::Handshake>,
    tx: Option<&'a Tx>,
    started: Instant,
    transfer: Transfer,
    finished: bool,
    attempted_ip: Option<std::net::IpAddr>,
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
            tx.add_sample(elapsed);
            if error.is_some() {
                tx.failed.set(true);
            }
            tx.sent.set(tx.sent.get() + sent);
            tx.received.set(tx.received.get() + received);
        }
        if self.report == ReportPolicy::Never
            || (self.report == ReportPolicy::OnError && error.is_none())
        {
            return;
        }
        let mut recorder = self.user.recorder.borrow_mut();
        let inspect = self.user.verbose && recorder.json;
        let show =
            inspect || error.is_some() && (recorder.studio_details || recorder.wants.error_details);
        let url = show.then(|| {
            self.url
                .map(str::to_owned)
                .or_else(|| self.transfer.peer.map(|peer| format!("udp://{peer}")))
                .unwrap_or_default()
        });
        let request = show.then(|| self.payload.map(display_body)).flatten();
        let response = show.then(|| body.map(display_body)).flatten();
        let wire = self.handshake.as_ref().and_then(|h| h.wire.as_ref());
        let detail = url.as_ref().map(|url| bt_sink::ErrorDetail {
            url,
            protocol: self.protocol,
            screenshot: None,
            message: error.unwrap_or(""),
            assertions: "",
            request_headers: wire.map_or(self.sse.request.as_str(), |w| w.request.as_str()),
            response_headers: wire.map_or(self.sse.response.as_str(), |w| w.response.as_str()),
            request_body: request.as_deref(),
            response_body: response.as_deref(),
        });
        recorder.record(&Sample {
            elapsed,
            attempted_ip: self
                .transfer
                .peer
                .map(|peer| peer.ip())
                .or(self.attempted_ip),
            ok: error.is_none(),
            status,
            error,
            latency: elapsed,
            sent,
            received,
            flow: self.user.validation_flow,
            detail: detail.as_ref(),
            sse_opening: self.sse.opening,
            sse_source: self.sse.source,
            recording_id: self.id,
            ..Sample::new(Kind::Request, self.name).in_transaction(self.tx)
        });
    }
}

/// Incoming messages have counts but no response times. Only validation needs their contents.
pub(crate) fn record_arrival(
    recorder: &mut Recorder,
    name: &str,
    flow: Option<&(String, String)>,
    protocol: &str,
    url: &str,
    data: &[u8],
    sse_source: Option<u64>,
) {
    let body = (flow.is_some() && recorder.json).then(|| display_body(data));
    let detail = body.as_ref().map(|body| bt_sink::ErrorDetail {
        url,
        protocol,
        screenshot: None,
        message: "",
        assertions: "",
        request_headers: "",
        response_headers: "",
        request_body: None,
        response_body: Some(body),
    });
    recorder.record(&Sample {
        detail: detail.as_ref(),
        flow: flow.map(|(id, name)| (id.as_str(), name.as_str())),
        sse_source,
        ..Sample::arrival(name, data.len() as u64)
    });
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

impl Drop for SocketSample<'_, '_> {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        if self.user.ending.get() || self.user.run_stopped() {
            if self.report != ReportPolicy::Never {
                self.user.recorder.borrow_mut().interrupted += 1;
            }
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
        if self.run_stopped() {
            return None;
        }
        let recorder = self.recorder.borrow();
        let inspect = self.verbose && recorder.json;
        let capture_handshake = inspect || recorder.studio_details || recorder.wants.error_details;
        drop(recorder);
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
        let report = match op {
            SocketOperation::Udp(u) => u.report,
            _ => ReportPolicy::Always,
        };
        if inspect && report == ReportPolicy::Always {
            println!(
                "{}",
                serde_json::json!({"type": "requestStart", "name": name})
            );
        }
        let mut sample = SocketSample {
            user: self,
            report,
            protocol,
            name,
            payload,
            url,
            id,
            ws_sent: None,
            sse: Default::default(),
            handshake: matches!(op, SocketOperation::Ws(w) if w.action == Action::Connect)
                .then(|| crate::websocket::Handshake::new(capture_handshake)),
            tx,
            started: Instant::now(),
            transfer: Transfer::default(),
            finished: false,
            attempted_ip: None,
        };
        let mut extracted = std::collections::HashMap::new();
        let exchange = async {
            match op {
                SocketOperation::Udp(u) => {
                    self.udp
                        .exchange_routed(
                            u,
                            &mut sample.transfer,
                            inspect,
                            &self.client.settings,
                            self.client.dns(&self.client.settings),
                        )
                        .await
                }
                SocketOperation::Sse(s) => self
                    .sse
                    .exchange(
                        s,
                        &self.client,
                        self.recorder.clone(),
                        self.validation_flow,
                        &mut sample.sse,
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
                            sample.handshake.as_mut(),
                            &self.recorder,
                            self.validation_flow,
                        )
                        .await
                }
            }
        };
        let exchange = crate::http::measure_network_operation(capture_handshake, exchange);
        let (result, destination, resolver_setup) = match self.run_stop {
            Some(stop) => {
                tokio::select! { result = exchange => result, _ = stop.wait() => return None }
            }
            None => exchange.await,
        };
        sample.attempted_ip = destination;
        let (status_code, headers) = if let Some(handshake) = sample.handshake.as_mut() {
            (handshake.status, std::mem::take(&mut handshake.headers))
        } else {
            (sample.sse.status, std::mem::take(&mut sample.sse.headers))
        };
        if status_code != 0 {
            // The stream opening request received HTTP response headers.
            sample.transfer.sent = payload.map_or(0, <[u8]>::len);
        }
        let elapsed = sample.started.elapsed().saturating_sub(resolver_setup);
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
        let (size, body) = match packet {
            Some(packet) => (packet.size as u64, packet.body),
            None => {
                let body = sample.handshake.as_mut().and_then(|h| h.body.take());
                (body.as_ref().map_or(0, |b| b.len() as u64), body)
            }
        };
        sample.record(elapsed, status, size, body.as_deref(), error.as_deref());
        sample.finished = true;
        let ms = elapsed.as_secs_f64() * 1000.0;
        Some((
            NativeResponse {
                request: None,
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
                body_unavailable: None,
            },
            error,
        ))
    }
}

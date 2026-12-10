//! Sending a request: preparing it, sending, recording the result.

use super::inspect::{image_type, is_binary};
use super::*;

/// Form encoding of already-encoded bytes: letters, digits and `*-._` stay, a space becomes
/// `+`, everything else `%XX`.
pub(super) fn form_encode(bytes: &[u8], out: &mut Vec<u8>) {
    for &byte in bytes {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => out.push(byte),
            b' ' => out.push(b'+'),
            _ => out.extend_from_slice(format!("%{byte:02X}").as_bytes()),
        }
    }
}

/// A name or file name inside a quoted multipart parameter, escaped as browsers do.
pub(super) fn quote(text: &str) -> String {
    text.replace('"', "%22")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

/// How much of a body the load-run error details keep.
const ERROR_BODY_LIMIT: usize = crate::http::DIAGNOSTIC_LIMIT;

/// The character set a `Content-Type` value names (`text/html; charset=ISO-8859-1`), when it
/// names one this build knows.
pub(super) fn charset_of(content_type: &str) -> Option<&'static encoding_rs::Encoding> {
    content_type.split(';').skip(1).find_map(|param| {
        let (name, value) = param.split_once('=')?;
        name.trim()
            .eq_ignore_ascii_case("charset")
            .then(|| value.trim().trim_matches(|c| c == '"' || c == '\''))
            .and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes()))
    })
}

/// At most the first `limit` bytes of `bytes` as text in `encoding` (a byte order mark wins);
/// a character the cut would split is left out rather than shown as U+FFFD.
pub(super) fn decode_text(
    bytes: &[u8],
    encoding: &'static encoding_rs::Encoding,
    limit: usize,
) -> String {
    let whole = bytes.len() <= limit;
    let part = &bytes[..bytes.len().min(limit)];
    let mut decoder = encoding.new_decoder();
    let mut out = String::with_capacity(
        decoder
            .max_utf8_buffer_length(part.len())
            .unwrap_or(part.len() * 3),
    );
    // Not the last part when the body goes on: an incomplete character at the end is held back.
    let _ = decoder.decode_to_string(part, &mut out, whole);
    out
}

/// Text for requests_error.response_data, or the marker used by the JMeter writer.
fn diagnostic_body(body: &[u8], content_type: &str) -> String {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let bytes = &body[..body.len().min(ERROR_BODY_LIMIT)];
    let charset = encoding_rs::Encoding::for_bom(bytes)
        .map(|(encoding, _)| encoding)
        .or_else(|| charset_of(content_type));
    if mime == "application/octet-stream"
        || mime.starts_with("audio/")
        || mime.starts_with("video/")
        || (mime.starts_with("image/") && mime != "image/svg+xml")
        || (charset.is_none() && bytes.contains(&0))
        || is_binary(bytes, charset)
    {
        return "binary".into();
    }
    decode_text(
        body,
        charset.unwrap_or(encoding_rs::UTF_8),
        ERROR_BODY_LIMIT,
    )
}

// A dispatched TypeScript request publishes exactly once even when its scope is canceled:
// as a failed sample, unless the test is ending (its hard stop, or Stop), when it is only
// counted as interrupted. Decided here, on the cancellation path, never per request.
struct CanceledFlowRequest<'a, 'p> {
    user: &'a User<'p>,
    request: &'a Request,
    tx: Option<&'a Tx>,
    name: &'a str,
    started: Option<Instant>,
}
impl Drop for CanceledFlowRequest<'_, '_> {
    fn drop(&mut self) {
        let Some(started) = self.started else { return };
        self.user.inspect_cancel(self.request);
        if self.user.ending.get() {
            // Cut off because the test is ending: not a failure of the system under test, and
            // not a sample; its transaction is not failed by it.
            if self.request.report != bt_plan::model::ReportPolicy::Never {
                self.user.recorder.borrow_mut().interrupted += 1;
            }
            return;
        }
        if let Some(tx) = self.tx {
            tx.failed.set(true);
        }
        if self.request.report != bt_plan::model::ReportPolicy::Never {
            self.user.recorder.borrow_mut().record(&Sample {
                recording_id: self.request.id.as_deref(),
                flow: self.user.validation_flow,
                source_path: Some(&self.request.source_path),
                elapsed: started.elapsed(),
                ..Sample::failed_request(self.name, "request canceled when flow scope closed")
                    .in_transaction(self.tx)
            });
        }
    }
}

/// What a flow's part of a request (its values, its `after`) gives back.
#[derive(Default)]
pub(crate) struct Hooked {
    /// How long `after` ran, when it did.
    pub after: Option<Duration>,
    /// The times and status `after` set on the sample.
    pub set: crate::http::SampleOverride,
}

/// One HTTP operation, including the final request after any redirects.
struct Exchange {
    prepared: Option<Prepared>,
    outcome: Result<Response, String>,
    attempted_ip: Option<std::net::IpAddr>,
    elapsed: Duration,
    excluded: Duration,
}

impl<'p> User<'p> {
    pub(super) fn prepare(&self, request: &Request) -> Result<Prepared, String> {
        let mut url = match request.literal_prepared_url() {
            Some(url) => url?,
            None => {
                let target = self.render(&request.url);
                crate::http::PreparedUrl::owned(
                    url::Url::parse(&target)
                        .map_err(|e| format!("`{target}` is not a valid URL: {e}"))?,
                )
            }
        };
        if !request.query.is_empty() {
            let mut pairs = url.to_mut().query_pairs_mut();
            for (key, value) in &request.query {
                pairs.append_pair(key, &self.render_cow(value));
            }
        }
        let mut headers = if let Some(shared) = &request.static_headers {
            crate::http::PreparedHeaders::Shared(shared.clone())
        } else {
            let mut headers = Vec::with_capacity(request.headers.len());
            for (name, value) in &request.headers {
                let header = match value {
                    HeaderTemplate::Literal(value) => value.clone(),
                    HeaderTemplate::Template(tpl) => {
                        let text = self.render_cow(tpl);
                        HeaderValue::from_str(&text).map_err(|_| {
                            format!("header `{name}` has a value that cannot be sent: {text:?}")
                        })?
                    }
                };
                headers.push((name.clone(), header));
            }
            crate::http::PreparedHeaders::Owned(headers)
        };
        // Text is sent in the request's character set: UTF-8 unless the plan names another.
        let encode = |text: String| -> Vec<u8> {
            match request.encoding {
                Some(encoding) => encoding.encode(&text).0.into_owned(),
                None => text.into_bytes(),
            }
        };
        let body = match &request.body {
            Body::None => Bytes::new(),
            Body::Text(tpl) => Bytes::from(encode(self.render(tpl))),
            Body::Json(json) => Bytes::from(encode(json.to_string())),
            Body::Form(fields) => {
                let mut form = Vec::new();
                for (key, value) in fields {
                    if !form.is_empty() {
                        form.push(b'&');
                    }
                    form_encode(&encode(key.clone()), &mut form);
                    form.push(b'=');
                    form_encode(&encode(self.render(value)), &mut form);
                }
                Bytes::from(form)
            }
            Body::File(bytes) => bytes.clone(),
            Body::Multipart {
                fields,
                files,
                browser_compatible,
            } => {
                let boundary = format!(
                    "----BreakTestBoundary{:016x}",
                    self.rng.borrow_mut().u64(..)
                );
                let charset = request.charset.as_deref().unwrap_or("UTF-8");
                let mut out = Vec::with_capacity(
                    files.iter().map(|f| f.bytes.len() + 256).sum::<usize>() + fields.len() * 128,
                );
                for (name, value) in fields {
                    out.extend_from_slice(
                        format!(
                            "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"\r\n",
                            quote(name)
                        )
                        .as_bytes(),
                    );
                    if !browser_compatible {
                        out.extend_from_slice(format!("Content-Type: text/plain; charset={charset}\r\nContent-Transfer-Encoding: 8bit\r\n").as_bytes());
                    }
                    out.extend_from_slice(b"\r\n");
                    out.extend_from_slice(&encode(self.render(value)));
                    out.extend_from_slice(b"\r\n");
                }
                for upload in files {
                    let filename = self.render(&upload.filename);
                    out.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: {}\r\n", quote(&upload.name), quote(&filename), upload.content_type).as_bytes());
                    if !browser_compatible {
                        out.extend_from_slice(b"Content-Transfer-Encoding: binary\r\n");
                    }
                    out.extend_from_slice(b"\r\n");
                    out.extend_from_slice(&upload.bytes);
                    out.extend_from_slice(b"\r\n");
                }
                out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
                headers.push((
                    http::header::CONTENT_TYPE,
                    HeaderValue::from_str(&format!("multipart/form-data; boundary={boundary}"))
                        .map_err(|_| "invalid multipart boundary".to_owned())?,
                ));
                Bytes::from(out)
            }
        };
        // Tell the server which character set the body is in, as a browser form does.
        if let (Some(charset), Body::Form(_) | Body::Text(_)) = (&request.charset, &request.body)
            && headers.iter().any(|(name, value)| {
                *name == http::header::CONTENT_TYPE
                    && !value
                        .as_bytes()
                        .windows(8)
                        .any(|w| w.eq_ignore_ascii_case(b"charset="))
            })
        {
            for (name, value) in headers.iter_mut() {
                if *name == http::header::CONTENT_TYPE
                    && !value
                        .as_bytes()
                        .windows(8)
                        .any(|w| w.eq_ignore_ascii_case(b"charset="))
                    && let Ok(with_charset) = HeaderValue::from_str(&format!(
                        "{}; charset={charset}",
                        value.to_str().unwrap_or("")
                    ))
                {
                    *value = with_charset;
                }
            }
        }
        // The first credentials whose URL prefix matches, filled in for this user: the
        // request's own, else those the user registered (`vu.auth`), else the profile's.
        let first = |rules: &[crate::program::AuthRule]| {
            rules.iter().find_map(|rule| {
                let credentials = crate::settings::Credentials {
                    prefix: self.render(&rule.prefix),
                    username: String::new(),
                    password: String::new(),
                    mechanism: rule.mechanism,
                    domain: None,
                };
                credentials
                    .apply_to(&url)
                    .then(|| crate::settings::Credentials {
                        username: self.render(&rule.username),
                        password: self.render(&rule.password),
                        domain: rule.domain.as_ref().map(|domain| self.render(domain)),
                        ..credentials
                    })
            })
        };
        let credentials = match request.auth.as_deref() {
            Some(own) => first(own),
            None => self
                .client
                .registered_auth(&url)
                .or_else(|| first(&self.program.auth)),
        };
        let version = request.version.map(|v| match v {
            bt_plan::model::HttpVersion::Http11 => crate::http::Versions::Http11,
            bt_plan::model::HttpVersion::Http2 => crate::http::Versions::Http2,
            bt_plan::model::HttpVersion::Http3 => crate::http::Versions::Http3,
            bt_plan::model::HttpVersion::Auto => crate::http::Versions::Auto,
        });
        Ok(Prepared {
            is_preflight: false,
            header_names: request.header_names.clone(),
            route: request.route.clone(),
            response_timeout: request.timeout.unwrap_or(self.program.response_timeout),
            queued: Cell::new(Duration::ZERO),
            method: request.method.clone(),
            url,
            headers,
            body,
            keep_alive: request.keep_alive,
            connect_timeout: request.connect_timeout,
            version,
            credentials,
        })
    }

    /// Sends a flow's request; `hook` (the flow's part: its values, its `after`) contributes
    /// to the verdict before the result is recorded.
    pub(super) async fn request_with_hook(
        &self,
        request: &Request,
        flow_base: &str,
        tx: Option<&Tx>,
        has_after: bool,
        keep_for_script: bool,
        mut hook: Option<&mut dyn FnMut(&Response, &Prepared, &mut Vec<String>) -> Hooked>,
    ) -> Result<(), Abort> {
        let flow_request = hook.is_some();
        let main_name = self.render_cow(&request.name);
        let suffix = request.preflight_suffix.as_deref().unwrap_or("_preflight");
        let preflight_name =
            (request.preflight && !suffix.is_empty()).then(|| format!("{main_name}{suffix}"));
        let mut name: &str = preflight_name.as_deref().unwrap_or(main_name.as_ref());
        let mut cancellation = CanceledFlowRequest {
            user: self,
            request,
            tx,
            name,
            started: None,
        };
        self.start_http_sample(request, name);
        let mut started = Instant::now();
        // A validation run for the Studio keeps every response, to show it.
        let run_details = self.recorder.borrow().studio_details;
        let capture = self.verbose && self.recorder.borrow().json;
        let inspect_success_body =
            run_details && (has_after || !request.checks.is_empty() || !request.extract.is_empty());
        let db_body = self.recorder.borrow().wants.response_bodies;
        let mode = if request.needs_body || (capture && !keep_for_script) {
            crate::http::BodyMode::Keep
        } else if keep_for_script {
            crate::http::BodyMode::Retain
        } else if inspect_success_body {
            crate::http::BodyMode::ErrorPreview
        } else if run_details {
            crate::http::BodyMode::OnError
        } else if db_body {
            crate::http::BodyMode::Diagnostics
        } else {
            crate::http::BodyMode::Discard
        };
        let mut prior_bytes = (0, 0);
        let mut exchange = 'send: {
            let main = match self.prepare(request) {
                Ok(main) => main,
                Err(message) => {
                    break 'send Exchange {
                        prepared: None,
                        outcome: Err(message),
                        attempted_ip: None,
                        elapsed: Duration::ZERO,
                        excluded: Duration::ZERO,
                    };
                }
            };
            let sending = Instant::now();
            cancellation.started = flow_request.then_some(sending);
            let capture_peer = capture || run_details;
            let mut prior = None;
            // Where the main request's clock starts: the reading above, or one after a preflight.
            let mut main_from = sending;
            if request.preflight {
                let body_mode = match mode {
                    crate::http::BodyMode::OnError => crate::http::BodyMode::ErrorPreview,
                    other => other,
                };
                let mut probe = std::pin::pin!(self.send_http(
                    main.preflight(flow_base, request.preflight_cors.as_deref()),
                    Instant::now(),
                    body_mode,
                    false,
                    false,
                    capture_peer,
                ))
                .await;
                let Ok(response) = &mut probe.outcome else {
                    break 'send probe;
                };
                if !(200..300).contains(&response.status) {
                    break 'send probe;
                }
                if preflight_name.is_some() {
                    if let Some(stats) = &mut response.stats {
                        stats.finish_sample(started.elapsed().saturating_sub(probe.excluded));
                    }
                    self.record_http(request, name, tx, flow_request, &probe, None, (0, 0));
                    name = main_name.as_ref();
                    self.start_http_sample(request, name);
                    started = Instant::now();
                    main_from = started;
                    cancellation.name = name;
                    cancellation.started = flow_request.then_some(started);
                } else {
                    prior_bytes = (response.sent, response.received);
                    prior = Some((probe.excluded, response.connect));
                    main_from = Instant::now();
                }
            }
            let mut main = std::pin::pin!(self.send_http(
                main,
                main_from,
                mode,
                request.follow_redirects,
                request.needs_wire,
                capture_peer,
            ))
            .await;
            if let Some((excluded, connect)) = prior {
                main.excluded += excluded;
                let total = sending.elapsed().saturating_sub(main.excluded);
                if let Ok(response) = &mut main.outcome {
                    let prior_duration = total.saturating_sub(response.elapsed);
                    response.elapsed = total;
                    response.latency += prior_duration;
                    response.connect = connect.or(response.connect);
                    if let Some(stats) = &mut response.stats {
                        stats.started = Some(sending);
                        stats.prior_ms += prior_duration.as_secs_f64() * 1000.0;
                        stats.ttfb_ms = response.latency.as_secs_f64() * 1000.0;
                        stats.total_ms = total.as_secs_f64() * 1000.0;
                    }
                }
                main.elapsed = total;
            }
            main
        };
        let elapsed = exchange.elapsed;
        let prepared = exchange.prepared.as_ref();
        let excluded = exchange.excluded;
        let mut overridden = None;
        let error = match &mut exchange.outcome {
            Ok(response) => {
                // Only a capture reports the wall time, so only it reads the clock.
                if let Some(stats) = response.stats.as_mut() {
                    stats.finish_sample(started.elapsed().saturating_sub(excluded));
                }
                let mut problems = if prepared.is_some_and(|p| p.is_preflight) {
                    vec![format!(
                        "OPTIONS preflight returned HTTP {}",
                        response.status
                    )]
                } else {
                    self.evaluate(request, response, elapsed, prepared)
                };
                if let Some(hook) = hook.as_mut() {
                    let Hooked { after, set } = hook(
                        response,
                        prepared.expect("successful send has a prepared request"),
                        &mut problems,
                    );
                    if let Some(duration) = after {
                        let stats =
                            response
                                .stats
                                .get_or_insert_with(|| crate::http::ResponseStats {
                                    total_ms: elapsed.as_secs_f64() * 1000.0,
                                    ..Default::default()
                                });
                        stats.after_duration_ms = Some(duration.as_secs_f64() * 1000.0);
                    }
                    // What `after` set is what is recorded: the sample, its transaction's
                    // sum, the validation event, the results store and the thresholds.
                    set.apply(response);
                    if set.duration_ms.is_some() {
                        overridden = Some(response.elapsed);
                    }
                }
                (!problems.is_empty()).then(|| problems.join("\n       "))
            }
            Err(message) => Some(message.clone()),
        };
        if let Some(elapsed) = overridden {
            exchange.elapsed = elapsed;
        }
        let ok = error.is_none();
        self.record_http(
            request,
            name,
            tx,
            flow_request,
            &exchange,
            error.as_deref(),
            prior_bytes,
        );
        cancellation.started = None;
        if ok { Ok(()) } else { self.error_abort() }
    }

    async fn send_http(
        &self,
        mut prepared: Prepared,
        started: Instant,
        mode: crate::http::BodyMode,
        follow_redirects: bool,
        needs_wire: bool,
        capture_peer: bool,
    ) -> Exchange {
        let wire = needs_wire && !self.client.capture.get();
        if wire {
            self.client.capture.set(true);
        }
        let needs_dns_setup = prepared
            .route
            .as_deref()
            .unwrap_or(&self.client.settings)
            .dns_server
            .is_some();
        let (outcome, attempted_ip, resolver_setup) = if capture_peer || needs_dns_setup {
            let send = std::pin::pin!(self.client.send_from_with_peer(
                &mut prepared,
                mode,
                follow_redirects,
                started,
                capture_peer,
            ));
            crate::http::measure_network_operation(capture_peer, send).await
        } else {
            let outcome = std::pin::pin!(self.client.send_from_with_peer(
                &mut prepared,
                mode,
                follow_redirects,
                started,
                false,
            ))
            .await;
            (outcome, None, Duration::ZERO)
        };
        if wire {
            self.client.capture.set(false);
        }
        let excluded = prepared.queued.get() + resolver_setup;
        let elapsed = outcome.as_ref().map_or_else(
            |_| started.elapsed().saturating_sub(excluded),
            |r| r.elapsed,
        );
        Exchange {
            prepared: Some(prepared),
            outcome,
            attempted_ip,
            elapsed,
            excluded,
        }
    }

    fn start_http_sample(&self, request: &Request, name: &str) {
        if self.verbose && self.recorder.borrow().json {
            if request.report == bt_plan::model::ReportPolicy::Always {
                println!(
                    "{}",
                    serde_json::json!({"type": "requestStart", "name": name})
                );
            }
            // The Studio shows which variables the request changed.
            self.inspect_before(request);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_http(
        &self,
        request: &Request,
        name: &str,
        tx: Option<&Tx>,
        flow_request: bool,
        exchange: &Exchange,
        error: Option<&str>,
        prior_bytes: (u64, u64),
    ) {
        let prepared = exchange.prepared.as_ref();
        let response = exchange.outcome.as_ref().ok();
        let elapsed = exchange.elapsed;
        let ok = error.is_none();
        let run_details = self.recorder.borrow().studio_details;
        let db_body = self.recorder.borrow().wants.response_bodies;
        let (sent, received) = response.map(|r| (r.sent, r.received)).unwrap_or((0, 0));
        let sent = sent + prior_bytes.0;
        let received = received + prior_bytes.1;
        // The results store keeps what was sent and received for every failed request.
        let inspect = self.verbose && self.recorder.borrow().json;
        let report = request.report == bt_plan::model::ReportPolicy::Always
            || (!ok && request.report == bt_plan::model::ReportPolicy::OnError);
        let texts = if (!ok && (run_details || self.recorder.borrow().wants.error_details))
            || inspect
        {
            let content_type = response
                .and_then(|r| r.headers.get(http::header::CONTENT_TYPE))
                .and_then(|v| v.to_str().ok());
            let image = response
                .filter(|r| inspect && !r.body.is_empty())
                .and_then(|r| image_type(&r.body, content_type));
            // A validation run for the Studio: the variables as this request left them.
            if inspect && report {
                self.inspect_after(request, prepared, response, image);
            }
            let url = prepared.map(|p| p.url.to_string()).unwrap_or_default();
            // What really went over the wire when the client kept it; otherwise put together
            // from what was prepared.
            let wire = response.and_then(|r| r.wire.as_ref());
            let sent_headers = match wire {
                Some(wire) => wire.request.clone(),
                None => prepared
                    .map(|p| self.client.describe_request(p))
                    .unwrap_or_default(),
            };
            let mut received_headers = wire.map(|w| w.response.clone()).unwrap_or_default();
            if wire.is_none()
                && let Some(r) = response
            {
                received_headers = format!("{} {}\n", protocol_of(r), r.status);
                for (header, value) in &r.headers {
                    received_headers
                        .push_str(&format!("{header}: {}\n", value.to_str().unwrap_or("")));
                }
            }
            let (body, sent_body) = if inspect {
                // Validation shows the complete body in its own character set.
                let charset = content_type.and_then(charset_of);
                (
                    response
                        .filter(|r| image.is_none() && !r.body.is_empty())
                        .map(|r| {
                            decode_text(
                                &r.body,
                                charset.unwrap_or(encoding_rs::UTF_8),
                                r.body.len(),
                            )
                        }),
                    prepared
                        .filter(|p| !p.body.is_empty() && !is_binary(&p.body, request.encoding))
                        .map(|p| {
                            decode_text(
                                &p.body,
                                request.encoding.unwrap_or(encoding_rs::UTF_8),
                                p.body.len(),
                            )
                        }),
                )
            } else {
                // The body was kept (undecoded, for the DB) for a possible failure; decode its start now.
                let body = response.filter(|_| db_body || run_details).and_then(|r| {
                    let content_type = r
                        .headers
                        .get(http::header::CONTENT_TYPE)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    let text = if r.diagnostic.is_empty() {
                        r.body.clone()
                    } else {
                        crate::http::diagnostic_text(&r.headers, &r.diagnostic, ERROR_BODY_LIMIT)
                    };
                    (!text.is_empty()).then(|| diagnostic_body(&text, content_type))
                });
                let sent_body = prepared.filter(|p| !p.body.is_empty()).map(|p| {
                    let content_type = p
                        .headers
                        .iter()
                        .find(|(name, _)| name == http::header::CONTENT_TYPE)
                        .and_then(|(_, v)| v.to_str().ok())
                        .unwrap_or("");
                    diagnostic_body(&p.body, content_type)
                });
                (body, sent_body)
            };
            let protocol = wire
                .map(|w| w.protocol)
                .or_else(|| response.map(protocol_of))
                .unwrap_or("");
            Some((
                url,
                sent_headers,
                received_headers,
                body,
                sent_body,
                protocol,
            ))
        } else {
            None
        };
        let message = error.unwrap_or("");
        let detail = texts.as_ref().map(
            |(url, sent_headers, received_headers, body, sent_body, protocol)| {
                bt_sink::ErrorDetail {
                    url,
                    assertions: if response.is_some() { message } else { "" },
                    message: if response.is_some() { "" } else { message },
                    request_headers: sent_headers,
                    response_headers: received_headers,
                    response_body: body.as_deref(),
                    request_body: sent_body.as_deref(),
                    protocol,
                    screenshot: None,
                }
            },
        );
        if report {
            self.recorder.borrow_mut().record(&Sample {
                recording_id: request.id.as_deref(),
                flow: self.validation_flow,
                attempted_ip: exchange.attempted_ip,
                response_stats: response.and_then(|r| r.stats.as_ref()),
                source_path: Some(&request.source_path),
                detail: detail.as_ref(),
                ok,
                elapsed,
                latency: response.map(|r| r.latency).unwrap_or(elapsed),
                connect: response.and_then(|r| r.connect),
                sent,
                received,
                status: response.map(|r| r.status).unwrap_or(0),
                error,
                ..Sample::new(Kind::Request, name).in_transaction(tx)
            });
        }
        if let Some(tx) = tx.filter(|_| report || flow_request) {
            if report {
                tx.add_sample(elapsed);
            }
            tx.sent.set(tx.sent.get() + sent);
            tx.received.set(tx.received.get() + received);
            if !ok {
                tx.failed.set(true);
            }
        }
    }
}

/// The HTTP version a response came over, as the error rows name it.
fn protocol_of(response: &crate::http::Response) -> &'static str {
    if response.http3 {
        "HTTP/3"
    } else if response.http2 {
        "HTTP/2"
    } else {
        "HTTP/1.1"
    }
}

#[cfg(test)]
mod tests {
    use super::{charset_of, decode_text};

    #[test]
    fn a_body_is_shown_in_the_character_set_it_was_sent_in() {
        // "café crème" in ISO-8859-1 / windows-1252.
        let latin = b"caf\xe9 cr\xe8me";
        assert_eq!(
            decode_text(
                latin,
                charset_of("text/html; charset=ISO-8859-1").unwrap(),
                64
            ),
            "café crème"
        );
        assert_eq!(
            decode_text(
                latin,
                charset_of("text/html;charset=\"windows-1252\"").unwrap(),
                64
            ),
            "café crème"
        );
        assert_eq!(
            decode_text(latin, charset_of("text/plain; Charset=latin1").unwrap(), 64),
            "café crème"
        );
        // Without a charset it is UTF-8, as before.
        assert_eq!(charset_of("text/html"), None);
        assert_eq!(charset_of("text/html; charset=no-such-thing"), None);
        assert_eq!(
            decode_text("café".as_bytes(), encoding_rs::UTF_8, 64),
            "café"
        );
    }

    #[test]
    fn the_cut_never_splits_a_character() {
        let text = "aé€😀".as_bytes(); // 1 + 2 + 3 + 4 bytes
        for (limit, shown) in [
            (1, "a"),
            (2, "a"),
            (3, "aé"),
            (4, "aé"),
            (5, "aé"),
            (6, "aé€"),
            (9, "aé€"),
            (10, "aé€😀"),
            (64, "aé€😀"),
        ] {
            assert_eq!(
                decode_text(text, encoding_rs::UTF_8, limit),
                shown,
                "limit {limit}"
            );
        }
        // Bytes that are not UTF-8 inside the cut still show as U+FFFD.
        assert_eq!(decode_text(b"a\xffb", encoding_rs::UTF_8, 64), "a\u{fffd}b");
    }
}

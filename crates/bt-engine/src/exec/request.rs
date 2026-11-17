//! Sending a request: preparing it, sending, recording the result.

use super::*;
use super::inspect::is_binary;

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
    text.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A")
}

/// How much of a body the results keep: 64 KiB.
pub(super) const SHOWN_BODY: usize = 64 * 1024;

/// The character set a `Content-Type` value names (`text/html; charset=ISO-8859-1`), when it
/// names one this build knows.
pub(super) fn charset_of(content_type: &str) -> Option<&'static encoding_rs::Encoding> {
    content_type.split(';').skip(1).find_map(|param| {
        let (name, value) = param.split_once('=')?;
        name.trim().eq_ignore_ascii_case("charset").then(|| value.trim().trim_matches(|c| c == '"' || c == '\'')).and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes()))
    })
}

/// At most the first `limit` bytes of `bytes` as text in `encoding` (a byte order mark wins);
/// a character the cut would split is left out rather than shown as U+FFFD.
pub(super) fn decode_text(bytes: &[u8], encoding: &'static encoding_rs::Encoding, limit: usize) -> String {
    let whole = bytes.len() <= limit;
    let part = &bytes[..bytes.len().min(limit)];
    let mut decoder = encoding.new_decoder();
    let mut out = String::with_capacity(decoder.max_utf8_buffer_length(part.len()).unwrap_or(part.len() * 3));
    // Not the last part when the body goes on: an incomplete character at the end is held back.
    let _ = decoder.decode_to_string(part, &mut out, whole);
    out
}

pub(super) fn render_json(user: &User<'_>, json: &Json) -> serde_json::Value {
    match json {
        Json::Literal(value) => value.clone(),
        Json::Text(tpl) => serde_json::Value::String(user.render(tpl)),
        Json::Array(items) => serde_json::Value::Array(items.iter().map(|j| render_json(user, j)).collect()),
        Json::Object(fields) => serde_json::Value::Object(fields.iter().map(|(k, j)| (k.clone(), render_json(user, j))).collect()),
    }
}

// A dispatched TypeScript request publishes exactly once even when its scope is canceled.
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
        if let Some(tx) = self.tx {
            tx.failed.set(true);
        }
        if self.request.report != bt_plan::model::ReportPolicy::Never {
            self.user.recorder.borrow_mut().record(&Sample {
                transaction_id: self.tx.map(|t| t.id.as_str()),
                transaction_started: self.tx.map(|t| t.started),
                response_stats: None,
                source_path: Some(&self.request.source_path),
                kind: Kind::Request,
                name: self.name,
                parent: self.tx.map(|t| t.name.as_str()),
                detail: None,
                ok: false,
                elapsed: started.elapsed(),
                latency: Duration::ZERO,
                connect: None,
                sent: 0,
                received: 0,
                status: 0,
                error: Some("request canceled when flow scope closed"),
            });
        }
    }
}

impl<'p> User<'p> {
    pub(super) fn prepare(&self, request: &Request) -> Result<Prepared, String> {
        let target = self.render(&request.url);
        let mut url = url::Url::parse(&target).map_err(|e| format!("`{target}` is not a valid URL: {e}"))?;
        if !request.query.is_empty() {
            let mut pairs = url.query_pairs_mut();
            for (key, value) in &request.query {
                pairs.append_pair(key, &self.render(&value));
            }
        }
        let mut headers = Vec::with_capacity(request.headers.len());
        for (name, value) in &request.headers {
            let text = self.render(&value);
            headers.push((name.clone(), HeaderValue::from_str(&text).map_err(|_| format!("header `{name}` has a value that cannot be sent: {text:?}"))?));
        }
        // Text is sent in the request's character set: UTF-8 unless the plan names another.
        let encode = |text: String| -> Vec<u8> {
            match request.encoding {
                Some(encoding) => encoding.encode(&text).0.into_owned(),
                None => text.into_bytes(),
            }
        };
        let body = match &request.body {
            Body::None => Bytes::new(),
            Body::Text(tpl) => Bytes::from(encode(self.render(&tpl))),
            Body::Json(json) => Bytes::from(encode(render_json(self, json).to_string())),
            Body::Form(fields) => {
                let mut form = Vec::new();
                for (key, value) in fields {
                    if !form.is_empty() {
                        form.push(b'&');
                    }
                    form_encode(&encode(key.clone()), &mut form);
                    form.push(b'=');
                    form_encode(&encode(self.render(&value)), &mut form);
                }
                Bytes::from(form)
            }
            Body::File(bytes) => bytes.clone(),
            Body::Multipart { fields, files, browser_compatible } => {
                let boundary = format!("----BreakTestBoundary{:016x}", self.rng.borrow_mut().u64(..));
                let charset = request.charset.as_deref().unwrap_or("UTF-8");
                let mut out = Vec::with_capacity(files.iter().map(|f| f.bytes.len() + 256).sum::<usize>() + fields.len() * 128);
                for (name, value) in fields {
                    out.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"\r\n", quote(name)).as_bytes());
                    if !browser_compatible {
                        out.extend_from_slice(format!("Content-Type: text/plain; charset={charset}\r\nContent-Transfer-Encoding: 8bit\r\n").as_bytes());
                    }
                    out.extend_from_slice(b"\r\n");
                    out.extend_from_slice(&encode(self.render(&value)));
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
                headers.push((http::header::CONTENT_TYPE, HeaderValue::from_str(&format!("multipart/form-data; boundary={boundary}")).map_err(|_| "invalid multipart boundary".to_owned())?));
                Bytes::from(out)
            }
        };
        // Tell the server which character set the body is in, as a browser form does.
        if let (Some(charset), Body::Form(_) | Body::Text(_)) = (&request.charset, &request.body) {
            for (name, value) in headers.iter_mut() {
                if *name == http::header::CONTENT_TYPE && !value.as_bytes().windows(8).any(|w| w.eq_ignore_ascii_case(b"charset=")) {
                    if let Ok(with_charset) = HeaderValue::from_str(&format!("{}; charset={charset}", value.to_str().unwrap_or(""))) {
                        *value = with_charset;
                    }
                }
            }
        }
        // The first credentials whose URL prefix matches, filled in for this user.
        let credentials = request.auth.as_deref().unwrap_or(&self.program.auth).iter().find(|rule| url.as_str().starts_with(&self.render(&rule.prefix))).map(|rule| crate::settings::Credentials {
            username: self.render(&rule.username),
            password: self.render(&rule.password),
            digest: rule.digest,
        });
        let version = request.version.map(|v| match v {
            bt_plan::model::HttpVersion::Http11 => crate::http::Versions::Http11,
            bt_plan::model::HttpVersion::Http2 => crate::http::Versions::Http2,
            bt_plan::model::HttpVersion::Http3 => crate::http::Versions::Http3,
            bt_plan::model::HttpVersion::Auto => crate::http::Versions::Auto,
        });
        Ok(Prepared { header_names: request.header_names.clone(), route: request.route.clone(), response_timeout: request.timeout.unwrap_or(self.program.response_timeout), queued: Cell::new(Duration::ZERO), method: request.method.clone(), url, headers, body, keep_alive: request.keep_alive, connect_timeout: request.connect_timeout, version, credentials })
    }

    /// Runs the `after` scripts. They see the verdict so far as `response.ok` and can change
    /// it: `response.ok = false` fails the request, `response.ok = true` passes it whatever
    /// the assertions found (JMeter's `prev.setSuccessful`).
    fn after_scripts(&self, request: &Request, response: &Response, problems: Vec<String>) -> Vec<String> {
        let verdict = RefCell::new(crate::script::Outcome::new(String::new(), problems.is_empty()));
        let errors: Vec<String> = request.after.iter().filter_map(|id| self.script_with(*id, None, Some(response), Some(&verdict)).err()).collect();
        let verdict = verdict.into_inner();
        let mut out = match (verdict.ok_set, verdict.ok) {
            (true, true) => Vec::new(),
            (true, false) if problems.is_empty() => vec![verdict.message.unwrap_or_else(|| "an `after` script set response.ok = false".into())],
            (true, false) => verdict.message.into_iter().chain(problems).collect(),
            (false, _) => problems,
        };
        out.extend(errors);
        out
    }

    pub(super) async fn request(&self, request: &Request, tx: Option<&Tx>) -> Result<(), Abort> {
        self.request_with_hook(request, tx, None).await
    }

    /// The flow callback contributes to the verdict before recording; native-only YAML is unchanged.
    pub(super) async fn request_with_hook(
        &self,
        request: &Request,
        tx: Option<&Tx>,
        mut hook: Option<&mut dyn FnMut(&Response, &mut Vec<String>) -> Option<Duration>>,
    ) -> Result<(), Abort> {
        let flow_request = hook.is_some();
        let name = self.render(&request.name);
        let mut cancellation = CanceledFlowRequest {
            user: self,
            request,
            tx,
            name: &name,
            started: None,
        };
        if self.verbose && self.recorder.borrow().json {
            if request.report == bt_plan::model::ReportPolicy::Always {
                println!("{}", serde_json::json!({"type": "requestStart", "name": name}));
            }
            // The Studio shows which variables the request changed.
            self.inspect_before(request);
        }
        let started = Instant::now();
        // A validation run for the Studio keeps every response, to show it.
        let capture = self.verbose && self.recorder.borrow().json;
        let mut failed_elapsed = Duration::ZERO;
        // `before` scripts that do not use `request` run first, as JMeter's PreProcessors run
        // before their sampler is filled in: variables they set reach this request.
        let (early, late) = request.before.split_at(request.fill_after);
        let mut refused = early.iter().find_map(|id| self.script(*id, None, None).err());
        if let Some(abort) = self.script_stop() {
            return Err(abort);
        }
        let outcome = match self.prepare(request) {
            Ok(prepared) => {
                // The rest can change the request that is about to be sent.
                let prepared = RefCell::new(prepared);
                if refused.is_none() {
                    refused = late.iter().find_map(|id| self.script(*id, Some(&prepared), None).err());
                }
                // `stop.*()` in a `before` script: the request is not sent.
                if let Some(abort) = self.script_stop() {
                    return Err(abort);
                }
                let mut prepared = prepared.into_inner();
                // Extracting from or checking the request head needs it as sent.
                let wire = request.needs_wire && !self.client.capture.get();
                if wire {
                    self.client.capture.set(true);
                }
                let sent_request = refused.is_none();
                let sending = Instant::now();
                if flow_request && sent_request {
                    cancellation.started = Some(sending);
                }
                let result = match refused {
                    Some(error) => Err(error),
                    None => self.client.send(&mut prepared, if request.needs_body || capture || request.response == Some(bt_plan::model::ResponsePolicy::Keep) { crate::http::BodyMode::Keep } else if request.response == Some(bt_plan::model::ResponsePolicy::KeepOnError) { crate::http::BodyMode::OnError } else { crate::http::BodyMode::Discard }, request.follow_redirects).await,
                };
                if sent_request { failed_elapsed = sending.elapsed().saturating_sub(prepared.queued.get()); }
                if wire {
                    self.client.capture.set(false);
                }
                (result, Some(prepared))
            }
            Err(message) => (Err(message), None),
        };
        let (outcome, prepared) = outcome;
        let wall_elapsed = started.elapsed().saturating_sub(prepared.as_ref().map_or(Duration::ZERO, |p| p.queued.get()));
        let elapsed = outcome.as_ref().map_or(failed_elapsed, |r| r.elapsed);
        let (ok, error, mut response) = match outcome {
            Ok(mut response) => {
                if let Some(stats) = response.stats.as_mut() { stats.finish_sample(wall_elapsed); }
                let mut problems = self.evaluate(request, &response, elapsed, prepared.as_ref());
                if !request.after.is_empty() {
                    problems = self.after_scripts(request, &response, problems);
                }
                if let Some(hook) = hook.as_mut() {
                    let duration = hook(&response, &mut problems);
                    if let Some(duration) = duration {
                        let stats =
                            response
                                .stats
                                .get_or_insert_with(|| crate::http::ResponseStats {
                                    total_ms: elapsed.as_secs_f64() * 1000.0,
                                    ..Default::default()
                                });
                        stats.after_duration_ms = Some(duration.as_secs_f64() * 1000.0);
                    }
                }
                (problems.is_empty(), if problems.is_empty() { None } else { Some(problems.join("\n       ")) }, Some(response))
            }
            Err(message) => (false, Some(message), None),
        };
        if request.response == Some(bt_plan::model::ResponsePolicy::Discard) || (ok && request.response == Some(bt_plan::model::ResponsePolicy::KeepOnError)) {
            if let Some(response) = &mut response { response.body = Bytes::new(); }
        }
        let (sent, received) = response.as_ref().map(|r| (r.sent, r.received)).unwrap_or((0, 0));
        // The results store keeps what was sent and received for every failed request.
        let inspect = self.verbose && self.recorder.borrow().json;
        let report = request.report == bt_plan::model::ReportPolicy::Always || (!ok && request.report == bt_plan::model::ReportPolicy::OnError);
        let texts = if (!ok && self.recorder.borrow().rows.is_some()) || inspect {
            // A validation run for the Studio: the variables as this request left them.
            if inspect && report {
                self.inspect_after(request, prepared.as_ref());
            }
            let url = prepared.as_ref().map(|p| p.url.to_string()).unwrap_or_default();
            // What really went over the wire when the client kept it; otherwise put together
            // from what was prepared.
            let wire = response.as_ref().and_then(|r| r.wire.as_ref());
            let mut sent_headers = match wire {
                Some(wire) => wire.request.clone(),
                None => prepared.as_ref().map(|p| format!("{} {}\n", p.method, p.url)).unwrap_or_default(),
            };
            if wire.is_none() {
                for (header, value) in prepared.iter().flat_map(|p| p.headers.iter()) {
                    sent_headers.push_str(&format!("{header}: {}\n", value.to_str().unwrap_or("")));
                }
            }
            let mut received_headers = wire.map(|w| w.response.clone()).unwrap_or_default();
            if wire.is_none() {
                for (header, value) in response.iter().flat_map(|r| r.headers.iter()) {
                    received_headers.push_str(&format!("{header}: {}\n", value.to_str().unwrap_or("")));
                }
            }
            let (body, sent_body) = if inspect {
                // The Studio compares the body with the recording: read it in its own character
                // set, and never cut a character in two.
                let charset = response.as_ref().and_then(|r| r.headers.get(http::header::CONTENT_TYPE)).and_then(|v| v.to_str().ok()).and_then(charset_of);
                (
                    response.as_ref().filter(|r| !r.body.is_empty()).map(|r| decode_text(&r.body, charset.unwrap_or(encoding_rs::UTF_8), SHOWN_BODY)),
                    prepared.as_ref().filter(|p| !p.body.is_empty() && !is_binary(&p.body[..p.body.len().min(SHOWN_BODY)], request.encoding)).map(|p| decode_text(&p.body, request.encoding.unwrap_or(encoding_rs::UTF_8), SHOWN_BODY)),
                )
            } else {
                (
                    response.as_ref().filter(|r| !r.body.is_empty()).map(|r| String::from_utf8_lossy(&r.body[..r.body.len().min(SHOWN_BODY)]).into_owned()),
                    prepared.as_ref().filter(|p| !p.body.is_empty()).map(|p| String::from_utf8_lossy(&p.body[..p.body.len().min(SHOWN_BODY)]).into_owned()),
                )
            };
            let protocol = wire.map(|w| w.protocol).unwrap_or("");
            Some((url, sent_headers, received_headers, body, sent_body, protocol))
        } else {
            None
        };
        let message = error.as_deref().unwrap_or("");
        let detail = texts.as_ref().map(|(url, sent_headers, received_headers, body, sent_body, protocol)| bt_writer_db::ErrorDetail {
            url,
            assertions: if response.is_some() { message } else { "" },
            message: if response.is_some() { "" } else { message },
            request_headers: sent_headers,
            response_headers: received_headers,
            response_body: body.as_deref(),
            request_body: sent_body.as_deref(),
            protocol,
        });
        if report {
        self.recorder.borrow_mut().record(&Sample { transaction_id: tx.map(|t| t.id.as_str()), transaction_started: tx.map(|t| t.started),
            response_stats: response.as_ref().and_then(|r| r.stats.as_ref()),
            source_path: Some(&request.source_path),
            kind: Kind::Request,
            name: &name,
            parent: tx.map(|t| t.name.as_str()),
            detail: detail.as_ref(),
            ok,
            elapsed,
            latency: response.as_ref().map(|r| r.latency).unwrap_or(elapsed),
            connect: response.as_ref().and_then(|r| r.connect),
            sent,
            received,
            status: response.as_ref().map(|r| r.status).unwrap_or(0),
            error: error.as_deref(),
        });
        }
        if let Some(tx) = tx.filter(|_| report || flow_request) {
            tx.sent.set(tx.sent.get() + sent);
            tx.received.set(tx.received.get() + received);
            if !ok {
                tx.failed.set(true);
            }
        }
        cancellation.started = None;
        if ok {
            return Ok(());
        }
        self.error_abort()
    }
}

#[cfg(test)]
mod tests {
    use super::{charset_of, decode_text};

    #[test]
    fn a_body_is_shown_in_the_character_set_it_was_sent_in() {
        // "café crème" in ISO-8859-1 / windows-1252.
        let latin = b"caf\xe9 cr\xe8me";
        assert_eq!(decode_text(latin, charset_of("text/html; charset=ISO-8859-1").unwrap(), 64), "café crème");
        assert_eq!(decode_text(latin, charset_of("text/html;charset=\"windows-1252\"").unwrap(), 64), "café crème");
        assert_eq!(decode_text(latin, charset_of("text/plain; Charset=latin1").unwrap(), 64), "café crème");
        // Without a charset it is UTF-8, as before.
        assert_eq!(charset_of("text/html"), None);
        assert_eq!(charset_of("text/html; charset=no-such-thing"), None);
        assert_eq!(decode_text("café".as_bytes(), encoding_rs::UTF_8, 64), "café");
    }

    #[test]
    fn the_cut_never_splits_a_character() {
        let text = "aé€😀".as_bytes(); // 1 + 2 + 3 + 4 bytes
        for (limit, shown) in [(1, "a"), (2, "a"), (3, "aé"), (4, "aé"), (5, "aé"), (6, "aé€"), (9, "aé€"), (10, "aé€😀"), (64, "aé€😀")] {
            assert_eq!(decode_text(text, encoding_rs::UTF_8, limit), shown, "limit {limit}");
        }
        // Bytes that are not UTF-8 inside the cut still show as U+FFFD.
        assert_eq!(decode_text(b"a\xffb", encoding_rs::UTF_8, 64), "a\u{fffd}b");
    }
}

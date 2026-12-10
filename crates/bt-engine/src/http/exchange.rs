//! One request from start to finish: redirects, authentication retries and the exchange
//! itself over HTTP/1.1, HTTP/2 or HTTP/3.

use super::*;

impl Client {
    /// Sends a request and reads the whole response, following redirects when asked.
    /// `request` is left as it was last sent, so after a redirect it holds the final URL.
    pub async fn send(
        &self,
        request: &mut Prepared,
        mode: BodyMode,
        follow: bool,
    ) -> Result<Response, String> {
        self.send_from(request, mode, follow, Instant::now()).await
    }

    /// `send`, with the time the caller started: the response timeout counts from there.
    pub async fn send_from(
        &self,
        request: &mut Prepared,
        mode: BodyMode,
        follow: bool,
        started: Instant,
    ) -> Result<Response, String> {
        let mut connect = None;
        let mut sent = 0;
        let mut received = 0;
        let mut elapsed = Duration::ZERO;
        let mut first_started = None;
        let mut challenged = false;
        for _ in 0..10 {
            let _ = ATTEMPTED_PEER.try_with(|peer| peer.set(None));
            let mut response = std::pin::pin!(self.once(request, mode, started)).await?;
            elapsed += response.elapsed;
            first_started =
                first_started.or(response.stats.as_ref().and_then(|stats| stats.started));
            // A server that asks for Digest credentials gets them on a second try.
            if response.status == 401
                && !challenged
                && request
                    .credentials
                    .as_ref()
                    .is_some_and(|c| c.mechanism == AuthMechanism::Digest)
            {
                let challenge = response
                    .headers
                    .get_all("www-authenticate")
                    .iter()
                    .filter_map(|v| v.to_str().ok())
                    .find_map(Challenge::parse);
                if let Some(challenge) = challenge {
                    challenged = true;
                    sent += response.sent;
                    received += response.received;
                    connect = connect.or(response.connect);
                    self.challenges
                        .borrow_mut()
                        .insert(request.url.authority().to_owned(), challenge);
                    continue;
                }
            }
            connect = connect.or(response.connect);
            sent += response.sent;
            received += response.received;
            let redirect = follow && matches!(response.status, 301 | 302 | 303 | 307 | 308);
            let location = redirect
                .then(|| {
                    response
                        .headers
                        .get(LOCATION)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|l| request.url.join(l).ok())
                })
                .flatten();
            match location {
                Some(next) => {
                    if matches!(response.status, 301..=303)
                        && request.method != Method::GET
                        && request.method != Method::HEAD
                    {
                        request.method = Method::GET;
                        request.body = Bytes::new();
                        request.headers.retain(|(name, _)| {
                            name != http::header::CONTENT_TYPE
                                && name != http::header::CONTENT_LENGTH
                        });
                    }
                    if request.credentials.as_ref().is_some_and(|c| {
                        c.mechanism == AuthMechanism::Ntlm
                            && (next.origin() != request.url.origin()
                                || !next.as_str().starts_with(&c.prefix))
                    }) {
                        request.credentials = None;
                        request
                            .headers
                            .retain(|(name, _)| name != http::header::AUTHORIZATION);
                    }
                    request.url = next;
                }
                _ => {
                    response.elapsed = elapsed;
                    if let Some(stats) = response.stats.as_mut() {
                        stats.started = first_started;
                        stats.prior_ms = (elapsed.as_secs_f64() * 1000.0 - stats.total_ms).max(0.0);
                        stats.total_ms = elapsed.as_secs_f64() * 1000.0;
                    }
                    response.connect = connect;
                    response.sent = sent;
                    response.received = received;
                    return Ok(response);
                }
            }
        }
        Err("more than 10 redirects".into())
    }

    async fn once(
        &self,
        request: &Prepared,
        mode: BodyMode,
        started: Instant,
    ) -> Result<Response, String> {
        let settings = request.route.as_deref().unwrap_or(&self.settings);
        let ntlm = request.credentials.as_ref().filter(|c| {
            c.mechanism == AuthMechanism::Ntlm
                && !request
                    .headers
                    .iter()
                    .any(|(k, _)| k == http::header::AUTHORIZATION)
        });
        let mut version = request.version.unwrap_or(self.tls.versions);
        if ntlm.is_some() {
            if !matches!(version, Versions::Auto | Versions::Http11) {
                return Err("NTLM requires HTTP/1.1. Set HTTP version to auto or 1.1.".into());
            }
            version = Versions::Http11;
        }
        let https = match request.url.scheme() {
            "https" => true,
            "http" => false,
            other => return Err(format!("unsupported URL scheme `{other}`")),
        };
        let host = request.url.host_str().ok_or("the URL has no host")?;
        let port = request.url.port_or_known_default().unwrap_or(80);
        let route = request
            .route
            .as_ref()
            .map_or(0, |r| Arc::as_ptr(r) as usize);
        let (origin, gate) = self.pool_for(https, host, port, version, route, ntlm);
        let mut acquired = None;
        let mut permit = match gate {
            Some(gate) => match gate.clone().try_acquire_owned() {
                Ok(permit) => Some(permit),
                Err(_) => {
                    let waiting = Instant::now();
                    let permit = gate
                        .acquire_owned()
                        .await
                        .map_err(|_| "connection pool closed")?;
                    // The same reading ends the wait and starts the timeout below.
                    let now = *acquired.insert(Instant::now());
                    request
                        .queued
                        .set(request.queued.get() + now.saturating_duration_since(waiting));
                    Some(permit)
                }
            },
            None => None,
        };
        let now = acquired.unwrap_or_else(Instant::now);
        let remaining = request.response_timeout.saturating_sub(
            now.saturating_duration_since(started)
                .saturating_sub(request.queued.get()),
        );
        // A cell: the pinned exchange below still borrows it when the timeout is reported.
        let connecting = std::cell::Cell::new(true);
        // Pinned in place, not moved into the timeout: it is most of this future's size.
        let exchange = std::pin::pin!(async {
            let mut prior = Duration::ZERO;
            // A kept-alive connection can have been closed by the server; retry on another one.
            let mut attempt = 0;
            let mut force_dedicated = false;
            loop {
                attempt += 1;
                connecting.set(true);
                let connect_timeout = request.connect_timeout.unwrap_or(self.connect_timeout);
                let (mut conn, connect) = if let Some(result) = self
                    .advertised_h3(&origin, settings, connect_timeout.min(remaining / 2))
                    .await
                {
                    result
                } else {
                    let pooled = if force_dedicated {
                        force_dedicated = false;
                        None
                    } else {
                        // Probe before sending a request that cannot safely be repeated.
                        let probe = !request.method.is_idempotent();
                        match self.checkout(&origin, probe) {
                            Some(conn) => Some(conn),
                            // Boxed: it runs only before a new connection.
                            None => {
                                Box::pin(self.coalesce(&origin, settings, connect_timeout)).await
                            }
                        }
                    };
                    match pooled {
                        Some(conn) => (conn, None),
                        None => {
                            let conn = tokio::time::timeout(
                                connect_timeout,
                                Box::pin(self.connect(&origin, settings)),
                            )
                            .await
                            .map_err(|_| {
                                format!("connect to {}:{} timed out", origin.host, origin.port)
                            })??;
                            let elapsed = conn.started.elapsed();
                            (conn, Some(elapsed))
                        }
                    }
                };
                connecting.set(false);
                if let Some(peer) = conn.info.destination {
                    attempted_peer(peer);
                }
                // A reused connection's `begin` is read where sending starts, except for
                // HTTP/3, which retries from it before that.
                let mut begin = if connect.is_none() && matches!(&conn.transport, Transport::H3(_))
                {
                    Instant::now()
                } else {
                    conn.started
                };
                let mut reused = connect.is_none();
                let mut stats = ResponseStats {
                    connection: if self.capture.get() {
                        conn.info.clone()
                    } else {
                        ConnectionInfo::default()
                    },
                    reused,
                    ..Default::default()
                };
                if reused {
                    stats.connection.dns_ms = None;
                    stats.connection.connection_ms = None;
                    stats.connection.ssl_ms = None;
                }
                if !reused {
                    let multiplexed =
                        matches!(&conn.transport, Transport::H2(_) | Transport::H3(_));
                    self.with_pool_or_insert(&origin, |pool| {
                        if !pool.negotiated {
                            pool.negotiated = true;
                            if !multiplexed
                                && let Some(gate) = &pool.gate
                            {
                                gate.add_permits(
                                    settings.max_connections_per_host.saturating_sub(1),
                                );
                            }
                        }
                        pool.multiplexed = multiplexed;
                        if let Some(shared) = conn.share() {
                            pool.connections.push(shared);
                            reused = true;
                        }
                    });
                }
                if matches!(&conn.transport, Transport::H2(_) | Transport::H3(_)) {
                    drop(permit.take());
                }
                if let Transport::H3(sender) = &mut conn.transport {
                    // Boxed so HTTP/3's large exchange does not size every request.
                    match Box::pin(self.exchange_h3(
                        sender,
                        &origin,
                        request,
                        mode,
                        connect.map(|_| begin),
                        stats,
                    ))
                    .await
                    {
                        Ok(mut response) => {
                            self.note_alt_svc(&origin, &response.headers);
                            if !request.is_preflight && self.use_cookies {
                                self.store_cookies(&origin, request.url.path(), &response.headers);
                            }
                            response.connect = connect;
                            response.elapsed += prior;
                            self.checkin(&origin, conn, reused);
                            return Ok(response);
                        }
                        Err(_) if connect.is_none() && attempt == 1 => {
                            prior += begin.elapsed();
                            // The connection died while idle: forget it and open a new one.
                            self.with_pool(&origin, |conns| {
                                conns
                                    .connections
                                    .retain(|c| !matches!(&c.transport, Transport::H3(_)));
                            });
                            continue;
                        }
                        Err(message) => return Err(message),
                    }
                }
                if let Transport::Lean(lean) = &mut conn.transport {
                    let (mut head, close_after_reply) = self.write_http11_head(
                        request,
                        &origin,
                        settings,
                        ntlm.is_some(),
                        request.body.len(),
                    )?;
                    let capture = self.capture.get();
                    if connect.is_none() {
                        begin = Instant::now();
                    }
                    stats.started = Some(begin);
                    // The gap is only reported with a capture.
                    if capture {
                        stats.sending(begin.elapsed());
                    }
                    match lean
                        .exchange(
                            &self.net.buffers,
                            &head,
                            &request.body,
                            request.method == Method::HEAD,
                            mode,
                            capture,
                        )
                        .await
                    {
                        Ok(mut reply) => {
                            if let Some(credentials) = ntlm
                                && reply.status == 401
                                && ntlm_auth::offered(&reply.headers)
                            {
                                // The bare 401 may close its socket. Only Types 1, 2 and 3
                                // are tied to the same physical connection.
                                if lean.closed {
                                    connecting.set(true);
                                    let fresh = tokio::time::timeout(
                                        connect_timeout,
                                        Box::pin(self.connect(&origin, settings)),
                                    )
                                    .await
                                    .map_err(|_| "NTLM reconnect timed out")??;
                                    connecting.set(false);
                                    let Transport::Lean(socket) = fresh.transport else {
                                        unreachable!("NTLM requires HTTP/1.1")
                                    };
                                    *lean = socket;
                                    conn.info = fresh.info;
                                }
                                (reply, head) = Box::pin(self.ntlm_handshake(
                                    request,
                                    &origin,
                                    settings,
                                    lean,
                                    mode,
                                    credentials,
                                    reply,
                                ))
                                .await?;
                            }
                            let received_in = reply.last_byte.saturating_duration_since(begin);
                            if !request.is_preflight && self.use_cookies {
                                self.store_cookies(&origin, request.url.path(), &reply.headers);
                            }
                            let latency = reply.first_byte.saturating_duration_since(begin);
                            let want_body = mode.keeps(reply.status);
                            let encoded = reply.body_bytes;
                            let complete = want_body && encoded == reply.body.len() as u64;
                            let KeptBody {
                                body,
                                diagnostic,
                                unavailable: body_unavailable,
                            } = mode.body(
                                reply.status,
                                &reply.headers,
                                Bytes::from(reply.body),
                                encoded,
                            )?;
                            if self.capture.get() {
                                stats.finish(
                                    received_in,
                                    latency,
                                    &reply.headers,
                                    encoded,
                                    mode.decoded_bytes(
                                        &reply.headers,
                                        encoded,
                                        &body,
                                        complete && body_unavailable.is_none(),
                                    ),
                                );
                            }
                            self.note_alt_svc(&origin, &reply.headers);
                            if close_after_reply || (ntlm.is_some() && reply.status == 401) {
                                lean.closed = true;
                            }
                            let (status, headers, sent, received) =
                                (reply.status, reply.headers, reply.sent, reply.received);
                            self.checkin(&origin, conn, reused);
                            let wire = reply.head.map(|response| Wire {
                                protocol: "HTTP/1.1",
                                request: String::from_utf8_lossy(&head).into_owned(),
                                response,
                            });
                            return Ok(Response {
                                elapsed: prior + received_in,
                                stats: self.capture.get().then_some(stats),
                                status,
                                headers,
                                body,
                                diagnostic,
                                body_unavailable,
                                latency,
                                connect,
                                sent,
                                received,
                                http2: false,
                                http3: false,
                                wire,
                            });
                        }
                        // The server may already have processed the request, even with no body.
                        Err(Failure::ReusedConnection(_)) if request.method.is_idempotent() => {
                            prior += begin.elapsed();
                            continue;
                        }
                        Err(Failure::ReusedConnection(message) | Failure::Error(message)) => {
                            return Err(message);
                        }
                    }
                }
                let (built, sent) = self.build_h2(request, &origin)?;
                let sent_headers = if self.capture.get() {
                    built.headers().clone()
                } else {
                    HeaderMap::new()
                };
                if connect.is_none() {
                    begin = Instant::now();
                }
                stats.started = Some(begin);
                if self.capture.get() {
                    stats.sending(begin.elapsed());
                }
                let result = match &mut conn.transport {
                    Transport::Lean(_) | Transport::H3(_) => {
                        unreachable!("handled above")
                    }
                    Transport::H2(sender) => sender.send(built).await,
                };
                let response = match result {
                    Ok(response) => response,
                    Err(_) if reused && attempt == 1 => {
                        prior += begin.elapsed();
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                if response.status() == http::StatusCode::MISDIRECTED_REQUEST
                    && conn
                        .h2_authority
                        .as_ref()
                        .is_some_and(|authority| authority.host != origin.host)
                {
                    // Dropping the body cancels this stream without closing the shared connection.
                    // 421 explicitly permits retrying even a non-idempotent request (RFC 9110).
                    self.dedicated.borrow_mut().insert((*origin).clone());
                    self.with_pool(&origin, |pool| {
                        pool.connections.retain(|c| {
                            !c.h2_authority
                                .as_ref()
                                .is_some_and(|a| a.host != origin.host)
                        });
                    });
                    prior += begin.elapsed();
                    drop(response);
                    force_dedicated = true;
                    continue;
                }
                let mut last_received = Instant::now();
                let latency = last_received.saturating_duration_since(begin);
                let (parts, mut body) = response.into_parts();
                let mut received: u64 = 20 + header_bytes(&parts.headers);
                let want_body = mode.keeps(parts.status.as_u16());
                let limit = mode.limit(&parts.headers);
                let content_len = parts
                    .headers
                    .get(http::header::CONTENT_LENGTH)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.trim().parse::<usize>().ok())
                    .map(|n| n.min(limit));
                enum BodyAcc {
                    Empty,
                    Single(Bytes),
                    Multi(BytesMut),
                }
                let mut kept = BodyAcc::Empty;
                let mut kept_len = 0usize;
                let mut encoded = 0u64;
                let mut unreleased = 0usize;
                let mut got_data = false;
                // A successful CONNECT hands the connection to the caller. The HTTP
                // sampler records the head and closes the tunnel without consuming it.
                if request.method != Method::CONNECT || parts.status != http::StatusCode::OK {
                    while let Some(data) = body.data().await {
                        let data = match data {
                            Ok(data) => data,
                            Err(error) if error.reason() == Some(h2::Reason::NO_ERROR) => break,
                            Err(error) => return Err(error.to_string()),
                        };
                        got_data = true;
                        let n = data.len();
                        received += n as u64;
                        encoded += n as u64;
                        if want_body && kept_len < limit && n > 0 {
                            let take = n.min(limit - kept_len);
                            match &mut kept {
                                BodyAcc::Empty => {
                                    let chunk = if take == n {
                                        data
                                    } else {
                                        data.slice(..take)
                                    };
                                    kept_len = take;
                                    kept = BodyAcc::Single(chunk);
                                }
                                BodyAcc::Single(first) => {
                                    let cap = content_len.unwrap_or(0).max(kept_len + take);
                                    let mut buf = BytesMut::with_capacity(cap);
                                    buf.extend_from_slice(first);
                                    buf.extend_from_slice(&data[..take]);
                                    kept_len += take;
                                    kept = BodyAcc::Multi(buf);
                                }
                                BodyAcc::Multi(buf) => {
                                    buf.extend_from_slice(&data[..take]);
                                    kept_len += take;
                                }
                            }
                        }
                        unreleased += n;
                        if unreleased >= 256 * 1024 {
                            body.flow_control()
                                .release_capacity(unreleased)
                                .map_err(|e| e.to_string())?;
                            unreleased = 0;
                        }
                    }
                    if got_data {
                        last_received = Instant::now();
                    }
                    if !body.is_end_stream() {
                        match body.trailers().await {
                            Ok(Some(_)) => last_received = Instant::now(),
                            Ok(None) => {}
                            Err(error) if error.reason() == Some(h2::Reason::NO_ERROR) => {}
                            Err(error) => return Err(error.to_string()),
                        }
                    }
                }
                if !request.is_preflight && self.use_cookies {
                    self.store_cookies(&origin, request.url.path(), &parts.headers);
                }
                self.note_alt_svc(&origin, &parts.headers);
                self.checkin(&origin, conn, reused);
                let received_in = last_received.saturating_duration_since(begin);
                let complete = want_body && encoded == kept_len as u64;
                let kept_bytes = match kept {
                    BodyAcc::Empty => Bytes::new(),
                    BodyAcc::Single(b) => b,
                    BodyAcc::Multi(b) => b.freeze(),
                };
                let KeptBody {
                    body,
                    diagnostic,
                    unavailable: body_unavailable,
                } = mode.body(
                    parts.status.as_u16(),
                    &parts.headers,
                    kept_bytes,
                    encoded,
                )?;
                if self.capture.get() {
                    stats.finish(
                        received_in,
                        latency,
                        &parts.headers,
                        encoded,
                        mode.decoded_bytes(
                            &parts.headers,
                            encoded,
                            &body,
                            complete && body_unavailable.is_none(),
                        ),
                    );
                }
                let wire = self.capture.get().then(|| {
                    let status = parts.status.as_u16().to_string();
                    Wire {
                        protocol: "HTTP/2",
                        request: fields(
                            &[
                                (":method", request.method.as_str()),
                                (":scheme", request.url.scheme()),
                                (":authority", request.url.authority()),
                                (":path", &request.url[url::Position::BeforePath..]),
                            ],
                            &sent_headers,
                        ),
                        response: fields(&[(":status", &status)], &parts.headers),
                    }
                });
                return Ok(Response {
                    elapsed: prior + received_in,
                    stats: self.capture.get().then_some(stats),
                    status: parts.status.as_u16(),
                    headers: parts.headers,
                    body,
                    diagnostic,
                    body_unavailable,
                    latency,
                    connect,
                    sent,
                    received,
                    http2: true,
                    http3: false,
                    wire,
                });
            }
        });
        let result = tokio::time::timeout(remaining, exchange).await;
        result.unwrap_or_else(|_| {
            if connecting.get() {
                return Err(format!(
                    "connection timed out before a response from {}",
                    request.url.origin().ascii_serialization()
                ));
            }
            Err(format!(
                "no complete response within {}",
                crate::metrics::human(request.response_timeout)
            ))
        })
    }

    async fn exchange_h3(
        &self,
        sender: &mut H3Sender,
        origin: &Origin,
        request: &Prepared,
        mode: BodyMode,
        begin: Option<Instant>,
        mut stats: ResponseStats,
    ) -> Result<Response, String> {
        use bytes::Buf;
        let headers = self.multiplexed_headers(request, origin)?;
        let sent =
            (request.method.as_str().len() + request.url.path().len() + 12 + request.body.len())
                as u64
                + header_bytes(&headers);
        let mut built = Request::builder()
            .method(request.method.clone())
            .uri(request.url.as_str());
        let sent_headers = if self.capture.get() {
            headers.clone()
        } else {
            HeaderMap::new()
        };
        *built.headers_mut().ok_or("invalid request")? = headers;
        let built = built
            .body(())
            .map_err(|e| format!("invalid request: {e}"))?;
        let begin = begin.unwrap_or_else(Instant::now);
        stats.started = Some(begin);
        stats.sending(begin.elapsed());
        let mut stream = sender
            .send_request(built)
            .await
            .map_err(|e| format!("HTTP/3 request failed: {e}"))?;
        if !request.body.is_empty() {
            stream
                .send_data(request.body.clone())
                .await
                .map_err(|e| format!("HTTP/3 request failed: {e}"))?;
        }
        stream
            .finish()
            .await
            .map_err(|e| format!("HTTP/3 request failed: {e}"))?;
        let response = stream
            .recv_response()
            .await
            .map_err(|e| format!("HTTP/3 response failed: {e}"))?;
        let latency = begin.elapsed();
        let (parts, ()) = response.into_parts();
        let mut received: u64 = 20 + header_bytes(&parts.headers);
        let want_body = mode.keeps(parts.status.as_u16());
        let limit = mode.limit(&parts.headers);
        let mut kept = BytesMut::new();
        let mut encoded = 0u64;
        while let Some(mut chunk) = stream
            .recv_data()
            .await
            .map_err(|e| format!("HTTP/3 response failed: {e}"))?
        {
            received += chunk.remaining() as u64;
            encoded += chunk.remaining() as u64;
            while chunk.has_remaining() {
                let piece = chunk.chunk();
                let length = piece.len();
                if want_body && kept.len() < limit {
                    kept.extend_from_slice(&piece[..piece.len().min(limit - kept.len())]);
                }
                chunk.advance(length);
            }
        }
        let received_in = begin.elapsed();
        let complete = want_body && encoded == kept.len() as u64;
        let KeptBody {
            body,
            diagnostic,
            unavailable: body_unavailable,
        } = mode.body(
            parts.status.as_u16(),
            &parts.headers,
            kept.freeze(),
            encoded,
        )?;
        if self.capture.get() {
            stats.finish(
                received_in,
                latency,
                &parts.headers,
                encoded,
                mode.decoded_bytes(
                    &parts.headers,
                    encoded,
                    &body,
                    complete && body_unavailable.is_none(),
                ),
            );
        }
        let wire = self.capture.get().then(|| {
            let status = parts.status.as_u16().to_string();
            Wire {
                protocol: "HTTP/3",
                request: fields(
                    &[
                        (":method", request.method.as_str()),
                        (":scheme", "https"),
                        (":authority", request.url.authority()),
                        (":path", &request.url[url::Position::BeforePath..]),
                    ],
                    &sent_headers,
                ),
                response: fields(&[(":status", &status)], &parts.headers),
            }
        });
        Ok(Response {
            elapsed: received_in,
            stats: self.capture.get().then_some(stats),
            status: parts.status.as_u16(),
            headers: parts.headers,
            body,
            diagnostic,
            body_unavailable,
            latency,
            connect: None,
            sent,
            received,
            http2: false,
            http3: true,
            wire,
        })
    }
}

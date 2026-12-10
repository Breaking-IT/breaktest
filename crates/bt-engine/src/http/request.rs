//! Putting a request together: its headers, the HTTP/1.1 head and the HTTP/2 request.

use super::*;

impl Client {
    /// HTTP/2 and HTTP/3 do not carry HTTP/1 connection-specific fields.
    pub(super) fn multiplexed_headers(
        &self,
        request: &Prepared,
        origin: &Origin,
    ) -> Result<HeaderMap, String> {
        let mut headers = self.headers(request, origin, false, true)?;
        strip_connection_headers(&mut headers);
        Ok(headers)
    }

    pub(super) fn build_h2(
        &self,
        request: &Prepared,
        origin: &Origin,
    ) -> Result<(Request<Bytes>, u64), String> {
        let mut headers = self.multiplexed_headers(request, origin)?;
        let sent = (request.method.as_str().len()
            + request.url[url::Position::BeforePath..url::Position::AfterQuery].len()
            + 12) as u64
            + request.body.len() as u64
            + header_bytes(&headers);
        if !request.body.is_empty()
            || !matches!(
                request.method,
                Method::GET | Method::HEAD | Method::DELETE | Method::CONNECT | Method::OPTIONS
            )
        {
            headers
                .entry(http::header::CONTENT_LENGTH)
                .or_insert_with(|| request.body.len().into());
        }
        let uri = match request.url.cached_uri() {
            Some(uri) => uri.clone(),
            None => http::Uri::try_from(request.url.as_str())
                .map_err(|e| format!("invalid request: {e}"))?,
        };
        let mut built = Request::builder()
            .method(request.method.clone())
            .uri(uri)
            .version(http::Version::HTTP_2)
            .body(request.body.clone())
            .map_err(|e| format!("invalid request: {e}"))?;
        *built.headers_mut() = headers;
        Ok((built, sent))
    }

    pub(super) fn http11_head(
        request: &Prepared,
        origin: &Origin,
        settings: &HttpSettings,
        headers: &HeaderMap,
        body_len: usize,
    ) -> Vec<u8> {
        let mut head = Vec::with_capacity(512);
        head.extend_from_slice(request.method.as_str().as_bytes());
        head.push(b' ');
        // Through a proxy, a plain HTTP request names the whole URL.
        let proxied = !origin.https
            && !settings.hosts.contains_key(origin.host.as_ref())
            && proxied(settings, &origin.host);
        if proxied {
            head.extend_from_slice(request.url[..url::Position::BeforePath].as_bytes());
        }
        head.extend_from_slice(request.url.path().as_bytes());
        if let Some(query) = request.url.query() {
            head.push(b'?');
            head.extend_from_slice(query.as_bytes());
        }
        head.extend_from_slice(b" HTTP/1.1\r\n");
        for (name, value) in headers {
            head.extend_from_slice(
                request
                    .header_names
                    .as_ref()
                    .and_then(|names| names.get(name))
                    .map(String::as_str)
                    .unwrap_or(name.as_str())
                    .as_bytes(),
            );
            head.extend_from_slice(b": ");
            head.extend_from_slice(value.as_bytes());
            head.extend_from_slice(b"\r\n");
        }
        if let Some(authorization) = settings
            .proxy
            .as_ref()
            .filter(|_| proxied)
            .and_then(|p| p.authorization.as_deref())
        {
            head.extend_from_slice(format!("proxy-authorization: {authorization}\r\n").as_bytes());
        }
        if !headers.contains_key(http::header::CONTENT_LENGTH)
            && (body_len > 0
                || matches!(request.method, Method::POST | Method::PUT | Method::PATCH))
        {
            head.extend_from_slice(format!("content-length: {}\r\n", body_len).as_bytes());
        }
        head.extend_from_slice(b"\r\n");
        head
    }

    /// The request line and headers of a request that failed, put together again only then so
    /// that requests that pass pay nothing for it. Cookies are the jar as it is now, so they
    /// include any the failed response set; a digest answer is not computed again.
    pub fn describe_request(&self, request: &Prepared) -> String {
        let mut out = format!("{} {}\n", request.method, request.url);
        let origin = Origin {
            ntlm: None,
            https: request.url.scheme() == "https",
            host: request.url.host_str().unwrap_or("").into(),
            port: request.url.port_or_known_default().unwrap_or(80),
            version: request.version.unwrap_or(self.tls.versions),
            route: 0,
        };
        let headers = self
            .headers(request, &origin, true, false)
            .unwrap_or_else(|_| request.headers.iter().cloned().collect());
        for (name, value) in &headers {
            let name = request
                .header_names
                .as_ref()
                .and_then(|names| names.get(name))
                .map(String::as_str)
                .unwrap_or(name.as_str());
            out.push_str(&format!("{name}: {}\n", value.to_str().unwrap_or("")));
        }
        out
    }

    /// The headers to send: the request's own, plus Host, Accept-Encoding and cookies.
    /// `answer` computes a digest answer; it changes the challenge's nonce count.
    pub(super) fn headers(
        &self,
        request: &Prepared,
        origin: &Origin,
        host: bool,
        answer: bool,
    ) -> Result<HeaderMap, String> {
        let mut headers = HeaderMap::with_capacity(request.headers.len() + 3);
        for (name, value) in &request.headers {
            headers.append(name.clone(), value.clone());
        }
        if host && !headers.contains_key(HOST) {
            let default_port = if origin.https { 443 } else { 80 };
            let host = if origin.port == default_port {
                origin.host.to_string()
            } else {
                format!("{}:{}", origin.host, origin.port)
            };
            headers.insert(
                HOST,
                HeaderValue::from_str(&host).map_err(|_| "invalid host")?,
            );
        }
        if !headers.contains_key(ACCEPT_ENCODING) {
            headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("gzip"));
        }
        if !request.keep_alive && host {
            headers.insert(http::header::CONNECTION, HeaderValue::from_static("close"));
        }
        if let Some(credentials) = request
            .credentials
            .as_ref()
            .filter(|_| !headers.contains_key(http::header::AUTHORIZATION))
        {
            let value = if credentials.mechanism == AuthMechanism::Ntlm {
                None
            } else if credentials.mechanism == AuthMechanism::Digest && !answer {
                Some("Digest (answer to the server's challenge)".to_owned())
            } else if credentials.mechanism == AuthMechanism::Digest {
                // Answer the challenge this server gave earlier, if it gave one.
                let target = &request.url[url::Position::BeforePath..];
                self.challenges
                    .borrow_mut()
                    .get_mut(request.url.authority())
                    .map(|challenge| {
                        challenge.answer(
                            credentials,
                            request.method.as_str(),
                            target,
                            fastrand::u64(..),
                        )
                    })
            } else {
                Some(crate::settings::basic(
                    &credentials.username,
                    &credentials.password,
                ))
            };
            if let Some(value) = value {
                headers.insert(
                    http::header::AUTHORIZATION,
                    HeaderValue::from_str(&value)
                        .map_err(|_| "the credentials contain characters that cannot be sent")?,
                );
            }
        }
        if !request.is_preflight
            && self.use_cookies
            && !headers.contains_key(COOKIE)
            && let Some(cookies) = self.cookie_header(origin, request.url.path())
        {
            headers.insert(
                COOKIE,
                HeaderValue::from_str(&cookies).map_err(|_| "invalid cookie value")?,
            );
        }
        Ok(headers)
    }
}

fn strip_connection_headers(headers: &mut HeaderMap) {
    for name in [
        "keep-alive",
        "proxy-connection",
        "transfer-encoding",
        "upgrade",
    ] {
        headers.remove(name);
    }
    if headers.get_all(http::header::TE).iter().any(|value| {
        !value
            .as_bytes()
            .trim_ascii()
            .eq_ignore_ascii_case(b"trailers")
    }) {
        headers.remove(http::header::TE);
    } else if headers.contains_key(http::header::TE) {
        headers.insert(http::header::TE, HeaderValue::from_static("trailers"));
    }
    let names: Vec<_> = headers
        .get_all(http::header::CONNECTION)
        .iter()
        .flat_map(|value| value.as_bytes().split(|b| *b == b','))
        .filter_map(|token| HeaderName::from_bytes(token.trim_ascii()).ok())
        .collect();
    headers.remove(http::header::CONNECTION);
    for name in names {
        headers.remove(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiplexed_requests_strip_fields_named_by_each_connection_value() {
        let mut h = HeaderMap::new();
        h.append("connection", HeaderValue::from_static("first"));
        h.append("connection", HeaderValue::from_static("second, third"));
        for key in ["first", "second", "third"] {
            h.insert(key, HeaderValue::from_static("hop"));
        }
        h.append("te", HeaderValue::from_static("trailers"));
        h.append("te", HeaderValue::from_static("deflate"));
        strip_connection_headers(&mut h);
        assert!(h.is_empty());
        h.insert("te", HeaderValue::from_static("Trailers"));
        strip_connection_headers(&mut h);
        assert_eq!(h["te"], "trailers");
    }
}

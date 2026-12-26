//! A dedicated streaming HTTP connection using the VU's DNS, proxy, TLS and cookie settings.
use super::*;
use std::io;
pub(crate) struct Driver(tokio::task::JoinHandle<()>);
impl Drop for Driver {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Client {
    /// The TCP connection for a WebSocket, opened as an HTTP connection is: through the
    /// plan's proxy, host addresses, source address and this VU's resolved names.
    pub(crate) async fn websocket_tcp(&self, host: &str, port: u16) -> io::Result<TcpStream> {
        let origin = Origin {
            // A proxy cannot forward an upgrade: it tunnels ws:// as it does wss://.
            https: true,
            host: host.into(),
            port,
            version: self.tls.versions,
            ntlm: None,
            route: 0,
        };
        let (tcp, _) = self
            .open(&origin, &self.settings, &mut ConnectionInfo::default())
            .await
            .map_err(io::Error::other)?;
        Ok(tcp)
    }

    pub(crate) async fn event_stream(
        &self,
        url: &Url,
        method: Method,
        mut headers: HeaderMap,
        body: Bytes,
        capture: Option<&mut String>,
    ) -> io::Result<(http::Response<hyper::body::Incoming>, Driver)> {
        let secure = url.scheme() == "https";
        let host = url
            .host_str()
            .ok_or_else(|| io::Error::other("missing SSE hostname"))?;
        let origin = Origin {
            https: secure,
            host: host.trim_matches(['[', ']']).into(),
            port: url
                .port_or_known_default()
                .ok_or_else(|| io::Error::other("invalid HTTP URL"))?,
            version: self.tls.versions,
            ntlm: None,
            route: 0,
        };
        let (tcp, _) = self
            .open(&origin, &self.settings, &mut ConnectionInfo::default())
            .await
            .map_err(io::Error::other)?;
        let (stream, h2): (Box<dyn Stream>, bool) = if secure {
            let cfg = match self.tls.versions {
                Versions::Http11 => &self.tls.http11,
                Versions::Http2 => &self.tls.http2,
                _ => &self.tls.config,
            };
            let name = ServerName::try_from(origin.host.to_string()).map_err(io::Error::other)?;
            let tls = tokio_rustls::TlsConnector::from(cfg.clone())
                .connect(name, tcp)
                .await?;
            let h2 = tls.get_ref().1.alpn_protocol() == Some(b"h2");
            (Box::new(tls), h2)
        } else {
            (Box::new(tcp), false)
        };
        if self.use_cookies
            && !headers.contains_key(COOKIE)
            && let Some(value) = self.cookie_header(&origin, url.path())
        {
            headers.insert(
                COOKIE,
                HeaderValue::from_str(&value).map_err(io::Error::other)?,
            );
        }
        headers
            .entry("accept")
            .or_insert(HeaderValue::from_static("text/event-stream"));
        headers
            .entry("accept-encoding")
            .or_insert(HeaderValue::from_static("gzip, deflate"));
        let proxy = self.settings.proxy.as_ref().filter(|p| {
            !secure
                && !self.settings.hosts.contains_key(origin.host.as_ref())
                && p.applies(&origin.host)
        });
        if let Some(auth) = proxy.and_then(|p| p.authorization.as_ref()) {
            headers.insert(
                "proxy-authorization",
                HeaderValue::from_str(auth).map_err(io::Error::other)?,
            );
        }
        let uri = if h2 || proxy.is_some() {
            url.as_str()
        } else {
            &url[url::Position::BeforePath..]
        };
        if !h2 {
            headers.insert(
                HOST,
                HeaderValue::from_str(url.authority()).map_err(io::Error::other)?,
            );
        }
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .body(Full::new(body))
            .map_err(io::Error::other)?;
        if let Some(head) = capture {
            // Diagnostics describe the origin request, never the proxy credentials.
            let mut shown = headers.clone();
            shown.remove("proxy-authorization");
            *head = if h2 {
                fields(
                    &[
                        (":method", req.method().as_str()),
                        (":scheme", url.scheme()),
                        (":authority", url.authority()),
                        (":path", &url[url::Position::BeforePath..]),
                    ],
                    &shown,
                )
            } else {
                format!("{} {} HTTP/1.1\n{}", req.method(), uri, fields(&[], &shown))
            };
        }
        *req.headers_mut() = headers;
        let io = TokioIo::new(stream);
        let (response, driver) = if h2 {
            let (mut sender, conn) = http2::handshake(LocalExec, io)
                .await
                .map_err(io::Error::other)?;
            let driver = Driver(tokio::task::spawn_local(async move {
                let _ = conn.await;
            }));
            (
                sender.send_request(req).await.map_err(io::Error::other)?,
                driver,
            )
        } else {
            let (mut sender, conn) = http1::handshake(io).await.map_err(io::Error::other)?;
            let driver = Driver(tokio::task::spawn_local(async move {
                let _ = conn.await;
            }));
            (
                sender.send_request(req).await.map_err(io::Error::other)?,
                driver,
            )
        };
        if self.use_cookies {
            self.store_cookies(&origin, url.path(), response.headers());
        }
        Ok((response, driver))
    }
}

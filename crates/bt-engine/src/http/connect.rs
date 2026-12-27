//! Opening connections: name resolution, TCP, proxy tunnels, TLS and QUIC.

use super::*;

impl Client {
    // The last successful peer is shared across users, which can have different source families.
    async fn connection_addresses(
        &self,
        key: &dns::AddressKey,
        settings: &HttpSettings,
        source: Option<std::net::IpAddr>,
    ) -> Result<(Vec<SocketAddr>, Option<Instant>, Option<SocketAddr>), String> {
        let host = key.1.as_ref();
        let port = key.2;
        let compatible = |addr: &SocketAddr| source.is_none_or(|ip| ip.is_ipv4() == addr.is_ipv4());
        let cached = self
            .dns(settings)
            .names
            .borrow()
            .get(key)
            .copied()
            .filter(compatible);
        let (mut candidates, dns_start) = match cached {
            Some(address) => (vec![address], None),
            None => self
                .dns(settings)
                .timed_lookup(host, port, settings)
                .await
                .map_err(|e| format!("cannot resolve {host}: {e}"))?,
        };
        if let Some(ip) = source {
            candidates.retain(compatible);
            if candidates.is_empty() {
                return Err(format!(
                    "{host} has no address compatible with source IP {ip}"
                ));
            }
        }
        Ok((candidates, dns_start, cached))
    }

    pub(super) async fn connect(
        &self,
        origin: &Origin,
        settings: &HttpSettings,
    ) -> Result<Conn, String> {
        let version = origin.version;
        if origin.https && !proxied(settings, &origin.host) && version == Versions::Http3 {
            return Box::pin(self.connect_h3(origin, origin.port, settings)).await;
        }
        let mut info = ConnectionInfo::default();
        let (tcp, started) = self.open(origin, settings, &mut info).await?;
        // Plain HTTP, and HTTPS servers known to speak HTTP/1.1, get the lean connection.
        let lean = !origin.https
            || version == Versions::Http11
            || (version == Versions::Auto && self.net.http2.borrow().get(origin) == Some(&false));
        if lean {
            let tls = if origin.https {
                let name = ServerName::try_from(origin.host.to_string())
                    .map_err(|_| format!("`{}` is not a valid server name", origin.host))?;
                Some((
                    self.sessions.config(&self.tls, Offer::Http11, origin.port),
                    name,
                ))
            } else {
                None
            };
            let start = Instant::now();
            let conn = LeanConn::connect(tcp, tls, &self.net.buffers).await?;
            if origin.https {
                info.ssl_ms = Some(start.elapsed().as_secs_f64() * 1000.0);
                info.tls_version = conn.tls_version();
            }
            return Ok(Conn {
                transport: Transport::Lean(Box::new(conn)),
                info,
                started,
                h2_authority: None,
            });
        }
        // hyper writes from here on: the TLS hello goes out next.
        crate::startup::byte_sent();
        let name = ServerName::try_from(origin.host.to_string())
            .map_err(|_| format!("`{}` is not a valid server name", origin.host))?;
        let offer = if matches!(version, Versions::Http2 | Versions::Http3) {
            Offer::Http2
        } else {
            Offer::Any
        };
        let config = self.sessions.config(&self.tls, offer, origin.port);
        let start = Instant::now();
        let mut tls = tokio_rustls::TlsConnector::from(config)
            .connect(name, read_ahead::ReadAhead::new(tcp))
            .await
            .map_err(|e| format!("TLS handshake with {} failed: {e}", origin.host))?;
        info.ssl_ms = Some(start.elapsed().as_secs_f64() * 1000.0);
        info.tls_version = tls
            .get_ref()
            .1
            .protocol_version()
            .map(crate::lean::tls_version_name);
        let http2 = tls.get_ref().1.alpn_protocol() == Some(b"h2");
        self.net.http2.borrow_mut().insert(origin.clone(), http2);
        if !http2 {
            let (tcp, session) = tls.into_inner();
            return Ok(Conn {
                transport: Transport::Lean(Box::new(LeanConn::from_tls(tcp.tcp, session))),
                info,
                started,
                h2_authority: None,
            });
        }
        let h2_authority = Some(self.net.h2_authority(
            &origin.host,
            tls.get_ref().1.peer_certificates().unwrap_or_default(),
        ));
        tls.get_mut().0.enabled = true;
        let sender = h2_client::H2Client::handshake(tls).await?;
        Ok(Conn {
            transport: Transport::H2(sender),
            info,
            started,
            h2_authority,
        })
    }

    pub(super) async fn connect_h3(
        &self,
        origin: &Origin,
        port: u16,
        settings: &HttpSettings,
    ) -> Result<Conn, String> {
        // QUIC gets no "connection refused": an address nobody listens on just stays silent.
        // So each address but the last gets a short time to answer, and the one that does is
        // remembered. `localhost` is the usual case: IPv6 first, server on IPv4 only.
        let mut info = ConnectionInfo::default();
        let host = settings
            .hosts
            .get(origin.host.as_ref())
            .map_or(origin.host.as_ref(), String::as_str);
        let key = (
            (settings.dns_server, settings.dns_family),
            host.into(),
            port,
        );
        let source = self.generator_source.or(settings.source);
        let (candidates, dns_start, _) = self.connection_addresses(&key, settings, source).await?;
        let start = Instant::now();
        info.dns_ms = dns_start.map(|dns| (start - dns).as_secs_f64() * 1000.0);
        let started = dns_start.unwrap_or(start);
        let mut connection = Err(format!("{} has no address", origin.host));
        for (index, address) in candidates.iter().enumerate() {
            let local: SocketAddr = match source {
                Some(ip) => SocketAddr::new(ip, 0),
                None if address.is_ipv6() => "[::]:0".parse().unwrap(),
                None => "0.0.0.0:0".parse().unwrap(),
            };
            let existing = self.net.quic.borrow().get(&local).cloned();
            let endpoint = match existing {
                Some(endpoint) => endpoint,
                None => {
                    let endpoint = quinn::Endpoint::client(local)
                        .map_err(|e| format!("cannot open a UDP socket for HTTP/3: {e}"))?;
                    self.net.quic.borrow_mut().insert(local, endpoint.clone());
                    endpoint
                }
            };
            info.source = endpoint.local_addr().ok();
            attempted_peer(*address);
            let connecting = endpoint
                .connect_with(self.sessions.quic(&self.tls, port), *address, &origin.host)
                .map_err(|e| format!("cannot start HTTP/3 to {}: {e}", origin.host))?;
            crate::startup::byte_sent();
            let last = index + 1 == candidates.len();
            let patience = if last {
                self.connect_timeout
            } else {
                std::time::Duration::from_millis(400)
            };
            connection = match tokio::time::timeout(patience, connecting).await {
                Ok(Ok(connection)) => Ok(connection),
                Ok(Err(e)) => Err(format!(
                    "HTTP/3 connection to {}:{port} ({address}) failed: {e}",
                    origin.host
                )),
                Err(_) => Err(format!(
                    "HTTP/3 connection to {}:{port} ({address}) got no answer",
                    origin.host
                )),
            };
            if connection.is_ok() {
                self.dns(settings)
                    .names
                    .borrow_mut()
                    .insert(key.clone(), *address);
                break;
            }
        }
        let connection = connection?;
        info.connection_ms = Some(start.elapsed().as_secs_f64() * 1000.0);
        // QUIC integrates TLS into connection establishment; no separate SSL phase.
        info.tls_version = Some(std::borrow::Cow::Borrowed("TLSv1_3"));
        info.destination = Some(connection.remote_address());
        if let Some(local) = info.source.as_mut() {
            // Quinn may report no local IP on a client wildcard socket. Ask the OS
            // which interface routes to this peer, without sending any packets.
            let ip = connection.local_ip().or_else(|| {
                let route = std::net::UdpSocket::bind(SocketAddr::new(local.ip(), 0)).ok()?;
                route.connect(connection.remote_address()).ok()?;
                Some(route.local_addr().ok()?.ip())
            });
            if let Some(ip) = ip {
                local.set_ip(ip);
            }
            if local.ip().is_unspecified() {
                info.source = None;
            }
        }
        let (mut driver, sender) = h3::client::new(h3_quinn::Connection::new(connection))
            .await
            .map_err(|e| format!("HTTP/3 set-up with {} failed: {e}", origin.host))?;
        tokio::task::spawn_local(async move {
            let _ = std::future::poll_fn(|cx| driver.poll_close(cx)).await;
        });
        Ok(Conn {
            transport: Transport::H3(sender),
            info,
            started,
            h2_authority: None,
        })
    }

    /// Opens a TCP connection. A name can have several addresses (`localhost` is often both
    /// IPv6 and IPv4); they are tried in order and the one that answers is remembered.
    pub(super) async fn open(
        &self,
        origin: &Origin,
        settings: &HttpSettings,
        info: &mut ConnectionInfo,
    ) -> Result<(TcpStream, Instant), String> {
        // Through a proxy the connection goes to the proxy; for HTTPS it is then asked to
        // open a tunnel to the server.
        let proxy = settings.proxy.as_ref().filter(|p| p.applies(&origin.host));
        let (host, port): (&str, u16) = match proxy {
            Some(proxy) => (&proxy.host, proxy.port),
            None => (&origin.host, origin.port),
        };
        let host = settings.hosts.get(host).map_or(host, String::as_str);
        let key = (
            (settings.dns_server, settings.dns_family),
            host.into(),
            port,
        );
        let source = self.generator_source.or(settings.source);
        let (candidates, dns_start, cached) =
            self.connection_addresses(&key, settings, source).await?;
        let start = Instant::now();
        info.dns_ms = dns_start.map(|dns| (start - dns).as_secs_f64() * 1000.0);
        let started = dns_start.unwrap_or(start);
        let mut last = format!("{host} has no address");
        for address in candidates {
            attempted_peer(address);
            let attempt = match source {
                Some(source) => {
                    let socket = if address.is_ipv6() {
                        tokio::net::TcpSocket::new_v6()
                    } else {
                        tokio::net::TcpSocket::new_v4()
                    };
                    match socket
                        .and_then(|socket| socket.bind(SocketAddr::new(source, 0)).map(|()| socket))
                    {
                        Ok(socket) => socket.connect(address).await,
                        Err(e) => Err(e),
                    }
                }
                None => TcpStream::connect(address).await,
            };
            match attempt {
                Ok(tcp) => {
                    info.connection_ms = Some(start.elapsed().as_secs_f64() * 1000.0);
                    // The peer is the address just connected to, so it needs no system call.
                    // The source does: a later request on this connection may capture it.
                    info.source = tcp.local_addr().ok();
                    info.destination = Some(address);
                    let _ = tcp.set_nodelay(true);
                    self.dns(settings).names.borrow_mut().insert(key, address);
                    let mapped = settings.hosts.get(origin.host.as_ref());
                    if let Some(proxy) = proxy.filter(|_| origin.https || mapped.is_some()) {
                        tunnel(
                            &tcp,
                            mapped.map_or(origin.host.as_ref(), String::as_str),
                            origin.port,
                            proxy.authorization.as_deref(),
                        )
                        .await?;
                    }
                    return Ok((tcp, started));
                }
                Err(e) => {
                    last = format!("cannot connect to {host}:{port} ({address}): {e}");
                    // Opening another socket or resolving the host again cannot free descriptors.
                    #[cfg(unix)]
                    if matches!(e.raw_os_error(), Some(libc::EMFILE | libc::ENFILE)) {
                        return Err(last);
                    }
                }
            }
        }
        // Another connection may have populated this entry while ours was pending.
        let mut names = self.dns(settings).names.borrow_mut();
        if cached.is_some() && names.get(&key).copied() == cached {
            names.remove(&key);
        }
        Err(last)
    }
}

/// Asks a proxy to open a tunnel to `host:port` (HTTP CONNECT) and waits for its answer.
async fn tunnel(
    tcp: &TcpStream,
    host: &str,
    port: u16,
    authorization: Option<&str>,
) -> Result<(), String> {
    let authority = if host.parse::<std::net::Ipv6Addr>().is_ok() {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    authority
        .parse::<http::uri::Authority>()
        .map_err(|_| "invalid proxy tunnel destination")?;
    let mut request = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n");
    if let Some(authorization) = authorization {
        request.push_str(&format!("Proxy-Authorization: {authorization}\r\n"));
    }
    request.push_str("\r\n");
    let mut out = request.as_bytes();
    while !out.is_empty() {
        tcp.writable().await.map_err(|e| e.to_string())?;
        match tcp.try_write(out) {
            Ok(n) => out = &out[n..],
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(format!("the proxy closed the connection: {e}")),
        }
    }
    // Read exactly up to the blank line: what follows belongs to the tunnel.
    let mut answer = Vec::with_capacity(128);
    let mut byte = [0u8; 1];
    while !answer.ends_with(b"\r\n\r\n") {
        tcp.readable().await.map_err(|e| e.to_string())?;
        match tcp.try_read(&mut byte) {
            Ok(0) => return Err("the proxy closed the connection before opening a tunnel".into()),
            Ok(_) => answer.push(byte[0]),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(format!("the proxy closed the connection: {e}")),
        }
        if answer.len() > 8192 {
            return Err("the proxy sent an answer that is too long".into());
        }
    }
    let status = String::from_utf8_lossy(&answer);
    let line = status.lines().next().unwrap_or("");
    if line.split(' ').nth(1) == Some("200") {
        Ok(())
    } else {
        Err(format!(
            "the proxy refused the tunnel to {authority}: {line}"
        ))
    }
}

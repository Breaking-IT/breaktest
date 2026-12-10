//! Reusing connections: the per-origin pool, HTTP/2 coalescing and HTTP/3 upgrades.

use super::*;

impl Client {
    pub(super) fn pool_for(
        &self,
        https: bool,
        host: &str,
        port: u16,
        version: Versions,
        route: usize,
        ntlm: Option<&Credentials>,
    ) -> (Rc<Origin>, Option<Arc<tokio::sync::Semaphore>>) {
        let mut idle = self.idle.borrow_mut();
        if let Some((origin, pool)) = idle.iter_mut().find(|(o, _)| {
            o.https == https
                && o.port == port
                && o.version == version
                && o.route == route
                && o.host.as_ref() == host
                && o.ntlm.as_deref() == ntlm
        }) {
            let gate = if pool.multiplexed {
                None
            } else {
                Some(
                    pool.gate
                        .get_or_insert_with(|| Arc::new(tokio::sync::Semaphore::new(1)))
                        .clone(),
                )
            };
            return (origin.clone(), gate);
        }
        let origin = Rc::new(Origin {
            ntlm: ntlm.cloned().map(Arc::new),
            https,
            host: host.into(),
            port,
            version,
            route,
        });
        let mut pool = Pool::default();
        let gate = pool
            .gate
            .get_or_insert_with(|| Arc::new(tokio::sync::Semaphore::new(1)))
            .clone();
        idle.push((origin.clone(), pool));
        (origin, Some(gate))
    }

    pub(super) fn with_pool<R>(
        &self,
        origin: &Origin,
        f: impl FnOnce(&mut Pool) -> R,
    ) -> Option<R> {
        let mut idle = self.idle.borrow_mut();
        idle.iter_mut()
            .find(|(o, _)| o.as_ref() == origin)
            .map(|(_, pool)| f(pool))
    }

    pub(super) fn with_pool_or_insert<R>(
        &self,
        origin: &Rc<Origin>,
        f: impl FnOnce(&mut Pool) -> R,
    ) -> R {
        let mut idle = self.idle.borrow_mut();
        if let Some((_, pool)) = idle.iter_mut().find(|(o, _)| o.as_ref() == origin.as_ref()) {
            return f(pool);
        }
        idle.push((origin.clone(), Pool::default()));
        f(&mut idle.last_mut().unwrap().1)
    }

    /// `probe`: read the socket for real instead of trusting the reactor's readiness (see
    /// `LeanConn::is_alive`).
    pub(super) fn checkout(&self, origin: &Origin, probe: bool) -> Option<Conn> {
        let mut idle = self.idle.borrow_mut();
        let conns = &mut idle
            .iter_mut()
            .find(|(o, _)| o.as_ref() == origin)?
            .1
            .connections;
        loop {
            let conn = conns.last_mut()?;
            let usable = match &mut conn.transport {
                Transport::H2(sender) => !sender.is_closed(),
                Transport::H3(_) => origin.version == Versions::Http3,
                // Drop sockets the server already closed, so no request is spent finding out.
                Transport::Lean(lean) => !lean.closed && lean.is_alive(probe),
            };
            if usable {
                return match &conn.transport {
                    Transport::Lean(_) => conns.pop(),
                    _ => conn.share(),
                };
            }
            conns.pop();
        }
    }

    /// Reuse a direct TLS HTTP/2 connection only when DNS and the TLS identity agree.
    pub(super) async fn coalesce(
        &self,
        origin: &Origin,
        settings: &HttpSettings,
        connect_timeout: Duration,
    ) -> Option<Conn> {
        if !origin.https
            || !matches!(origin.version, Versions::Auto | Versions::Http2)
            || self.tls.client_auth
            || self.dedicated.borrow().contains(origin)
            || proxied(settings, &origin.host)
        {
            return None;
        }
        let shareable = |other: &Origin| {
            other.https
                && other.host != origin.host
                && other.port == origin.port
                && other.version == origin.version
                && other.route == origin.route
                && !proxied(settings, &other.host)
        };
        let has_candidates = self
            .idle
            .borrow()
            .iter()
            .filter(|(other, _)| shareable(other))
            .flat_map(|(_, pool)| &pool.connections)
            .any(|conn| matches!(&conn.transport, Transport::H2(sender) if !sender.is_closed()));
        if !has_candidates {
            return None;
        }
        let host = settings
            .hosts
            .get(origin.host.as_ref())
            .map_or(origin.host.as_ref(), String::as_str);
        let cached = self
            .dns(settings)
            .names
            .borrow()
            .get(&(
                (settings.dns_server, settings.dns_family),
                host.into(),
                origin.port,
            ))
            .copied();
        let addresses: Vec<_> = match cached {
            Some(address) => vec![address],
            None => tokio::time::timeout(
                connect_timeout,
                self.dns(settings).lookup(host, origin.port, settings),
            )
            .await
            .ok()?
            .ok()?,
        };
        // Another request may have established or rejected an alias while DNS was pending.
        if let Some(conn) = self.checkout(origin, false) {
            return Some(conn);
        }
        if self.dedicated.borrow().contains(origin) {
            return None;
        }
        let conn = self
            .idle
            .borrow()
            .iter()
            .filter(|(other, _)| shareable(other))
            .flat_map(|(_, pool)| &pool.connections)
            .find(|conn| {
                matches!(&conn.transport, Transport::H2(sender) if !sender.is_closed())
                    && conn
                        .info
                        .destination
                        .is_some_and(|peer| addresses.contains(&peer))
                    && conn
                        .h2_authority
                        .as_ref()
                        .is_some_and(|authority| authority.covers(&self.tls, &origin.host))
            })
            .and_then(Conn::share)?;
        // Every candidate is HTTP/2, so it can be shared.
        let shared = conn.share()?;
        // Cache the authorized alias so subsequent requests do not repeat DNS/certificate work.
        let mut idle = self.idle.borrow_mut();
        let pool = if let Some((_, pool)) = idle.iter_mut().find(|(o, _)| o.as_ref() == origin) {
            pool
        } else {
            idle.push((Rc::new(origin.clone()), Pool::default()));
            &mut idle.last_mut().unwrap().1
        };
        pool.negotiated = true;
        pool.multiplexed = true;
        pool.connections.push(shared);
        Some(conn)
    }

    pub(super) fn checkin(&self, origin: &Rc<Origin>, conn: Conn, reused: bool) {
        let keep = match &conn.transport {
            Transport::H2(_) | Transport::H3(_) => !reused,
            Transport::Lean(lean) => !lean.closed,
        };
        if keep {
            self.with_pool_or_insert(origin, |pool| pool.connections.push(conn));
        }
    }

    /// Prefer the advertised protocol even when this VU already has a warm TCP connection.
    /// Serialize just the handshake so concurrent requests can share its first QUIC session.
    pub(super) async fn advertised_h3(
        &self,
        origin: &Rc<Origin>,
        settings: &HttpSettings,
        timeout: Duration,
    ) -> Option<(Conn, Option<Duration>)> {
        if origin.version != Versions::Auto
            || self.net.http3.borrow().is_empty()
            || proxied(settings, &origin.host)
        {
            return None;
        }
        let advertised_port = || {
            self.net
                .http3
                .borrow()
                .get(origin.as_ref())
                .and_then(|(port, expires)| (Instant::now() < *expires).then_some(*port))
        };
        let port = advertised_port()?;
        let backed_off = || {
            self.net
                .h3_retry_after
                .borrow()
                .get(origin.as_ref())
                .is_some_and(|(failed, until)| *failed == port && Instant::now() < *until)
        };
        let pooled = || {
            self.idle
                .borrow()
                .iter()
                .find(|(o, _)| o.as_ref() == origin.as_ref())?
                .1
                .connections
                .iter()
                .rev()
                .find_map(|conn| {
                    let Transport::H3(_) = &conn.transport else {
                        return None;
                    };
                    if conn.info.destination?.port() != port {
                        return None;
                    }
                    conn.share()
                })
        };
        if let Some(conn) = pooled() {
            return Some((conn, None));
        }
        if backed_off() {
            return None;
        }
        let lock = self.with_pool_or_insert(origin, |pool| {
            pool.upgrade.get_or_insert_with(Default::default).clone()
        });
        let _guard = lock.lock().await;
        if advertised_port() != Some(port) {
            return None;
        }
        if let Some(conn) = pooled() {
            return Some((conn, None));
        }
        if backed_off() {
            return None;
        }
        // Leave time for TCP fallback on networks that silently drop UDP.
        match tokio::time::timeout(
            timeout.min(Duration::from_secs(2)),
            Box::pin(self.connect_h3(origin, port, settings)),
        )
        .await
        {
            Ok(Ok(conn)) => {
                let elapsed = conn.started.elapsed();
                Some((conn, Some(elapsed)))
            }
            _ => {
                self.net.h3_retry_after.borrow_mut().insert(
                    (**origin).clone(),
                    (port, Instant::now() + Duration::from_secs(60)),
                );
                None
            }
        }
    }

    /// Remembers that a server offers HTTP/3, from its `Alt-Svc` header (`h3=":443"`).
    pub(super) fn note_alt_svc(&self, origin: &Origin, headers: &HeaderMap) {
        if origin.version != Versions::Auto || !origin.https {
            return;
        }
        for value in headers
            .get_all("alt-svc")
            .iter()
            .filter_map(|v| v.to_str().ok())
        {
            if value.trim() == "clear" {
                self.net.http3.borrow_mut().remove(origin);
            }
            for entry in value.split(',') {
                let Some(rest) = entry.trim().strip_prefix("h3=\"") else {
                    continue;
                };
                let Some(authority) = rest.split('"').next() else {
                    continue;
                };
                // Only the same host on another port is followed; another host would need its own certificate check.
                if let Some(port) = authority
                    .strip_prefix(':')
                    .and_then(|p| p.parse::<u16>().ok())
                {
                    let max_age = rest
                        .split(';')
                        .skip(1)
                        .filter_map(|param| param.trim().split_once('='))
                        .find(|(name, _)| name.eq_ignore_ascii_case("ma"))
                        .map_or(Some(86400), |(_, value)| {
                            value.trim().trim_matches('"').parse::<u64>().ok()
                        });
                    if let Some(expires) =
                        max_age.and_then(|s| Instant::now().checked_add(Duration::from_secs(s)))
                    {
                        self.net
                            .http3
                            .borrow_mut()
                            .insert(origin.clone(), (port, expires));
                    }
                }
            }
        }
    }
}

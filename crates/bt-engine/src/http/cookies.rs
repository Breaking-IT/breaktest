//! The cookie jar of one user.

use super::*;

pub(super) struct Cookie {
    name: String,
    value: String,
    domain: String,
    host_only: bool,
    path: String,
    secure: bool,
    /// Kept for a copy into the browser (`vu.cookiesToBrowser()`); the HTTP client sends a
    /// cookie whatever this and `same_site` say.
    http_only: bool,
    /// When it expires, in seconds since the Unix epoch; none for a session cookie. From that
    /// moment it is neither sent, read by scripts, nor copied to the browser, and it leaves the
    /// jar at the next request.
    expires: Option<f64>,
    same_site: Option<&'static str>,
}

impl Cookie {
    /// Whether it has not expired at `now` (seconds since the Unix epoch).
    fn live(&self, now: f64) -> bool {
        self.expires.is_none_or(|at| at > now)
    }

    /// Whether this cookie goes with a request to `host` and `path` (whatever its expiry).
    #[inline]
    fn matches(&self, host: &str, path: &str, secure: bool) -> bool {
        let domain_ok = if self.host_only {
            host == self.domain
        } else {
            host == self.domain
                || (host.len() > self.domain.len()
                    && host.ends_with(&self.domain)
                    && host.as_bytes()[host.len() - self.domain.len() - 1] == b'.')
        };
        domain_ok && path.starts_with(&self.path) && (!self.secure || secure)
    }
}

impl Client {
    pub(crate) fn websocket_cookie(&self, url: &url::Url) -> Option<String> {
        if !self.use_cookies {
            return None;
        }
        self.cookies_for(url.host_str()?, url.path(), url.scheme() == "wss")
    }

    pub(super) fn cookie_header(&self, origin: &Origin, path: &str) -> Option<String> {
        self.cookies_for(&origin.host, path, origin.https)
    }

    /// Writes `cookie: k=v; ...` directly into `out` without allocating an intermediate `String`.
    pub(super) fn write_cookie_header(
        &self,
        host: &str,
        path: &str,
        secure: bool,
        out: &mut Vec<u8>,
    ) -> Result<(), String> {
        let mut cookies = self.cookies.borrow_mut();
        if cookies.is_empty() {
            return Ok(());
        }
        if cookies.iter().any(|c| c.expires.is_some()) {
            let now = now_seconds();
            cookies.retain(|c| c.live(now));
        }
        let mut wrote = false;
        for cookie in cookies.iter() {
            if cookie.matches(host, path, secure) {
                if !is_valid_header_bytes(cookie.name.as_bytes())
                    || !is_valid_header_bytes(cookie.value.as_bytes())
                {
                    return Err("invalid cookie value".into());
                }
                if !wrote {
                    out.extend_from_slice(b"cookie: ");
                    wrote = true;
                } else {
                    out.extend_from_slice(b"; ");
                }
                out.extend_from_slice(cookie.name.as_bytes());
                out.push(b'=');
                out.extend_from_slice(cookie.value.as_bytes());
            }
        }
        if wrote {
            out.extend_from_slice(b"\r\n");
        }
        Ok(())
    }

    fn cookies_for(&self, host: &str, path: &str, secure: bool) -> Option<String> {
        let mut cookies = self.cookies.borrow_mut();
        if cookies.is_empty() {
            return None;
        }
        if cookies.iter().any(|c| c.expires.is_some()) {
            let now = now_seconds();
            // Expired cookies go before a request: none is sent.
            cookies.retain(|c| c.live(now));
        }
        let mut out = String::new();
        for cookie in cookies.iter() {
            if cookie.matches(host, path, secure) {
                if !out.is_empty() {
                    out.push_str("; ");
                }
                out.push_str(&cookie.name);
                out.push('=');
                out.push_str(&cookie.value);
            }
        }
        if out.is_empty() { None } else { Some(out) }
    }

    pub(crate) fn store_websocket_cookies(&self, url: &Url, headers: &HeaderMap) {
        if self.use_cookies
            && let Some(host) = url.host_str()
        {
            self.store_cookies_for(host, url.path(), headers);
        }
    }

    pub(super) fn store_cookies(&self, origin: &Origin, request_path: &str, headers: &HeaderMap) {
        self.store_cookies_for(&origin.host, request_path, headers);
    }

    fn store_cookies_for(&self, host: &str, request_path: &str, headers: &HeaderMap) {
        let mut set_cookies = headers.get_all(SET_COOKIE).iter().peekable();
        if set_cookies.peek().is_none() {
            return;
        }
        let now = now_seconds();
        for header in set_cookies {
            let Ok(text) = header.to_str() else { continue };
            let mut parts = text.split(';');
            let Some((name, value)) = parts.next().and_then(|pair| pair.split_once('=')) else {
                continue;
            };
            let mut cookie = Cookie {
                name: name.trim().to_owned(),
                value: value.trim().to_owned(),
                domain: host.to_owned(),
                host_only: true,
                path: request_path
                    .rsplit_once('/')
                    .map(|(dir, _)| if dir.is_empty() { "/" } else { dir })
                    .unwrap_or("/")
                    .to_owned(),
                secure: false,
                http_only: false,
                expires: None,
                same_site: None,
            };
            let mut max_age = false;
            for attribute in parts {
                let (key, value) = attribute
                    .split_once('=')
                    .map(|(k, v)| (k.trim(), v.trim()))
                    .unwrap_or((attribute.trim(), ""));
                if key.eq_ignore_ascii_case("domain") && !value.is_empty() {
                    cookie.domain = value.trim_start_matches('.').to_ascii_lowercase();
                    cookie.host_only = false;
                } else if key.eq_ignore_ascii_case("path") && value.starts_with('/') {
                    cookie.path = value.to_owned();
                } else if key.eq_ignore_ascii_case("secure") {
                    cookie.secure = true;
                } else if key.eq_ignore_ascii_case("httponly") {
                    cookie.http_only = true;
                } else if key.eq_ignore_ascii_case("samesite") {
                    cookie.same_site = if value.eq_ignore_ascii_case("strict") {
                        Some("Strict")
                    } else if value.eq_ignore_ascii_case("lax") {
                        Some("Lax")
                    } else if value.eq_ignore_ascii_case("none") {
                        Some("None")
                    } else {
                        None
                    };
                } else if key.eq_ignore_ascii_case("max-age") {
                    if let Ok(age) = value.parse::<i64>() {
                        // Zero or less: expired now (RFC 6265 5.2.2).
                        cookie.expires =
                            Some(if age <= 0 { f64::MIN } else { now + age as f64 });
                        max_age = true;
                    }
                } else if key.eq_ignore_ascii_case("expires") && !max_age {
                    // Max-Age wins over Expires, whatever their order.
                    cookie.expires = http_date(value).or(cookie.expires);
                }
            }
            let mut cookies = self.cookies.borrow_mut();
            cookies.retain(|c| {
                !(c.name == cookie.name && c.domain == cookie.domain && c.path == cookie.path)
            });
            // An expiry in the past (Max-Age=0, or an Expires date gone by) removes it.
            if cookie.live(now) {
                cookies.push(cookie);
            }
        }
    }
}

#[inline]
fn is_valid_header_bytes(bytes: &[u8]) -> bool {
    bytes.iter().all(|&b| b == b'\t' || (0x20..=0x7e).contains(&b) || b >= 0x80)
}

/// The cookie jar as scripts see it (`cookies.*`).
impl Client {
    /// The value of cookie `name`: the one that would be sent to `url`, or the first of that
    /// name when no URL is given.
    pub fn script_cookie(&self, name: &str, url: Option<&url::Url>) -> Option<String> {
        let now = now_seconds();
        let cookies = self.cookies.borrow();
        let mut matching = cookies.iter().filter(|c| c.name == name && c.live(now));
        match url {
            None => matching.next(),
            Some(url) => {
                let host = url.host_str().unwrap_or("").to_ascii_lowercase();
                let https = url.scheme() == "https";
                matching.find(|c| c.matches(&host, url.path(), https))
            }
        }
        .map(|c| c.value.clone())
    }

    /// Adds or replaces a cookie, as a `Set-Cookie` with `Domain` would.
    pub fn script_set_cookie(
        &self,
        name: String,
        value: String,
        domain: String,
        path: String,
        secure: bool,
    ) {
        let domain = domain.trim_start_matches('.').to_ascii_lowercase();
        let mut cookies = self.cookies.borrow_mut();
        cookies.retain(|c| !(c.name == name && c.domain == domain && c.path == path));
        cookies.push(Cookie {
            name,
            value,
            domain,
            host_only: false,
            path,
            secure,
            http_only: false,
            expires: None,
            same_site: None,
        });
    }

    /// The user's cookies as Playwright's `context.addCookies()` takes them, for
    /// `vu.cookiesToBrowser()`. A cookie for a domain and its subdomains gets the leading dot
    /// that tells Chromium so; a host-only cookie its host without one. Cookies that have
    /// expired are left out.
    pub fn browser_cookies(&self) -> Vec<serde_json::Value> {
        let now = now_seconds();
        self.cookies
            .borrow()
            .iter()
            .filter(|c| c.live(now))
            .map(|c| {
                let mut out = serde_json::json!({
                    "name": c.name,
                    "value": c.value,
                    "domain": if c.host_only { c.domain.clone() } else { format!(".{}", c.domain) },
                    "path": c.path,
                    "secure": c.secure,
                    "httpOnly": c.http_only,
                });
                if let Some(at) = c.expires {
                    out["expires"] = at.into();
                }
                // Chromium refuses `SameSite=None` without `Secure`, as for a response.
                if let Some(same_site) = c.same_site.filter(|s| *s != "None" || c.secure) {
                    out["sameSite"] = same_site.into();
                }
                out
            })
            .collect()
    }

    /// Takes the cookies of the user's browser context (Playwright's `context.cookies()`)
    /// into the jar, for `vu.cookiesFromBrowser()`: a domain with a leading dot is a cookie for
    /// its subdomains too, one without is host-only. Each replaces a cookie of the same name,
    /// domain and path; an expired one removes it.
    pub fn take_browser_cookies(&self, cookies: &[serde_json::Value]) -> usize {
        let now = now_seconds();
        let mut jar = self.cookies.borrow_mut();
        let mut taken = 0;
        for c in cookies {
            let (Some(name), Some(domain)) = (c["name"].as_str(), c["domain"].as_str()) else {
                continue;
            };
            let host_only = !domain.starts_with('.');
            let domain = domain.trim_start_matches('.').to_ascii_lowercase();
            let path = c["path"].as_str().unwrap_or("/").to_owned();
            // Playwright gives a session cookie `expires: -1`; any expiry is seconds since
            // the Unix epoch, which the jar keeps and checks at every request.
            let expires = c["expires"]
                .as_f64()
                .filter(|at| at.is_finite() && *at >= 0.0);
            jar.retain(|k| !(k.name == name && k.domain == domain && k.path == path));
            if expires.is_some_and(|at| at <= now) {
                continue;
            }
            jar.push(Cookie {
                name: name.to_owned(),
                value: c["value"].as_str().unwrap_or("").to_owned(),
                domain,
                host_only,
                path,
                secure: c["secure"] == true,
                http_only: c["httpOnly"] == true,
                expires,
                same_site: match c["sameSite"].as_str() {
                    Some("Strict") => Some("Strict"),
                    Some("Lax") => Some("Lax"),
                    Some("None") => Some("None"),
                    _ => None,
                },
            });
            taken += 1;
        }
        taken
    }

    /// Removes the cookie with this name, domain and path, host-only or not.
    pub fn script_delete_cookie(&self, name: &str, domain: &str, path: &str) {
        let domain = domain.trim_start_matches('.').to_ascii_lowercase();
        self.cookies
            .borrow_mut()
            .retain(|c| !(c.name == name && c.domain == domain && c.path == path));
    }

    pub fn script_clear_cookies(&self) {
        self.cookies.borrow_mut().clear();
    }
}

/// The jar's clock: seconds since the Unix epoch. Tests set it with [`tests::at`].
fn now_seconds() -> f64 {
    #[cfg(test)]
    if let Some(now) = tests::NOW.get() {
        return now;
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

/// An `Expires` date (`Wed, 21 Oct 2026 07:28:00 GMT`, also with dashes in the date), in
/// seconds since the Unix epoch.
fn http_date(value: &str) -> Option<f64> {
    let text = value.trim().replace('-', " ").replace("GMT", "+0000");
    chrono::DateTime::parse_from_rfc2822(&text)
        .or_else(|_| chrono::DateTime::parse_from_str(&text, "%A, %d %b %Y %H:%M:%S %z"))
        .ok()
        .map(|at| at.timestamp() as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// The jar's clock in this test, when it sets one.
        pub(super) static NOW: std::cell::Cell<Option<f64>> = const { std::cell::Cell::new(None) };
    }
    /// Sets the jar's clock of this test's thread.
    pub(super) fn at(seconds: f64) {
        NOW.set(Some(seconds));
    }
    fn sent(client: &Client, url: &str) -> Option<String> {
        let url = url::Url::parse(url).unwrap();
        client.cookies_for(url.host_str().unwrap(), url.path(), url.scheme() == "https")
    }

    fn client() -> Client {
        Client::new(
            Arc::new(Tls::new(Versions::Http2, true, None).unwrap()),
            Default::default(),
            Default::default(),
            true,
            Duration::from_secs(1),
        )
    }

    fn store(client: &Client, host: &str, path: &str, cookies: &[&str]) {
        let mut headers = HeaderMap::new();
        for cookie in cookies {
            headers.append(SET_COOKIE, cookie.parse().unwrap());
        }
        client.store_cookies_for(host, path, &headers);
    }

    fn by_name<'a>(cookies: &'a [serde_json::Value], name: &str) -> &'a serde_json::Value {
        cookies.iter().find(|c| c["name"] == name).unwrap()
    }

    #[test]
    fn cookies_go_to_the_browser_with_their_scope_and_attributes() {
        let client = client();
        // Nothing to copy before a response set one.
        assert!(client.browser_cookies().is_empty());
        store(
            &client,
            "www.example.com",
            "/account/login",
            &[
                "host=1",
                "wide=2; Domain=example.com; Path=/; Secure; HttpOnly; SameSite=Lax",
                "dotted=3; Domain=.Example.com",
                "dated=4; Expires=Wed, 21 Oct 2037 07:28:00 GMT",
                "aged=5; Max-Age=3600; Expires=Wed, 21 Oct 2037 07:28:00 GMT",
                "gone=6; Expires=Thu, 01-Jan-1970 00:00:01 GMT",
                "lax=7; SameSite=None",
            ],
        );
        let cookies = client.browser_cookies();
        let host = by_name(&cookies, "host");
        // A host-only cookie keeps its host, without the dot, and the path of its request.
        assert_eq!(host["domain"], "www.example.com");
        assert_eq!(host["path"], "/account");
        assert_eq!(host["secure"], false);
        assert_eq!(host["httpOnly"], false);
        assert!(host.get("expires").is_none(), "a session cookie");
        let wide = by_name(&cookies, "wide");
        // A domain cookie gets the dot that tells Chromium it is for subdomains too.
        assert_eq!(wide["domain"], ".example.com");
        assert_eq!(wide["path"], "/");
        assert_eq!(wide["secure"], true);
        assert_eq!(wide["httpOnly"], true);
        assert_eq!(wide["sameSite"], "Lax");
        assert_eq!(by_name(&cookies, "dotted")["domain"], ".example.com");
        assert_eq!(by_name(&cookies, "dated")["expires"], 2139722880.0);
        // Max-Age wins over Expires.
        let aged = by_name(&cookies, "aged")["expires"].as_f64().unwrap();
        assert!((aged - now_seconds() - 3600.0).abs() < 60.0, "{aged}");
        // An expired cookie is not copied; SameSite=None without Secure is left to the default.
        assert!(cookies.iter().all(|c| c["name"] != "gone"));
        assert!(by_name(&cookies, "lax").get("sameSite").is_none());
    }

    #[test]
    fn expiry_from_the_browser_is_kept_checked_at_send_and_copied_back() {
        let client = client();
        at(1_000.0);
        let taken = client.take_browser_cookies(&[
            serde_json::json!({"name":"gone","value":"0","domain":"shop.test","path":"/","expires":999.5}),
            serde_json::json!({"name":"soon","value":"1","domain":"shop.test","path":"/","expires":1_010.5}),
            serde_json::json!({"name":"session","value":"2","domain":"shop.test","path":"/","expires":-1}),
            serde_json::json!({"name":"later","value":"3","domain":"shop.test","path":"/","expires":5_000.0}),
        ]);
        // An expired browser cookie is not copied.
        assert_eq!(taken, 3);
        assert_eq!(
            sent(&client, "https://shop.test/").as_deref(),
            Some("soon=1; session=2; later=3")
        );
        // The round trip keeps each expiry, and a session cookie stays one.
        let back = client.browser_cookies();
        assert_eq!(by_name(&back, "soon")["expires"], 1_010.5);
        assert_eq!(by_name(&back, "later")["expires"], 5_000.0);
        assert!(by_name(&back, "session").get("expires").is_none());
        // One that expires between the copy and the request is not sent, read or copied
        // back, and leaves the jar.
        at(1_010.5);
        assert_eq!(
            sent(&client, "https://shop.test/").as_deref(),
            Some("session=2; later=3")
        );
        assert_eq!(client.script_cookie("soon", None), None);
        assert!(client.browser_cookies().iter().all(|c| c["name"] != "soon"));
        assert_eq!(client.cookies.borrow().len(), 2);
        // Much later the session cookie is still sent.
        at(1.0e9);
        assert_eq!(
            sent(&client, "https://shop.test/").as_deref(),
            Some("session=2")
        );
    }

    #[test]
    fn a_set_cookie_expiry_is_enforced_when_sending() {
        let client = client();
        at(2_000_000_000.0);
        store(
            &client,
            "shop.test",
            "/",
            &[
                "aged=1; Max-Age=10",
                "past=2; Expires=Wed, 21 Oct 2015 07:28:00 GMT",
                "kept=3; Expires=Wed, 21 Oct 2015 07:28:00 GMT; Max-Age=100",
                "zero=4; Max-Age=0",
                "first=5; Max-Age=100; Expires=Wed, 21 Oct 2015 07:28:00 GMT",
            ],
        );
        // An Expires in the past is not stored; Max-Age wins over Expires either way.
        assert_eq!(
            sent(&client, "http://shop.test/").as_deref(),
            Some("aged=1; kept=3; first=5")
        );
        at(2_000_000_010.0);
        assert_eq!(
            sent(&client, "http://shop.test/").as_deref(),
            Some("kept=3; first=5")
        );
        // A later Max-Age=0 removes one.
        store(&client, "shop.test", "/", &["kept=x; Max-Age=0"]);
        assert_eq!(
            sent(&client, "http://shop.test/").as_deref(),
            Some("first=5")
        );
    }

    #[test]
    fn cookies_from_the_browser_keep_their_scope() {
        let client = client();
        let taken = client.take_browser_cookies(&[
            serde_json::json!({"name":"sid","value":"a","domain":".example.com","path":"/","expires":-1,"httpOnly":true,"secure":true,"sameSite":"Lax"}),
            serde_json::json!({"name":"host","value":"b","domain":"www.example.com","path":"/","expires":-1}),
            serde_json::json!({"name":"old","value":"c","domain":"www.example.com","path":"/","expires":1.0}),
        ]);
        assert_eq!(taken, 2);
        let www = url::Url::parse("https://www.example.com/").unwrap();
        let api = url::Url::parse("https://api.example.com/").unwrap();
        assert_eq!(
            client.script_cookie("sid", Some(&api)).as_deref(),
            Some("a")
        );
        assert_eq!(
            client.script_cookie("host", Some(&www)).as_deref(),
            Some("b")
        );
        assert_eq!(client.script_cookie("host", Some(&api)), None);
        assert_eq!(client.script_cookie("old", None), None);
        // And back again as they came.
        let back = client.browser_cookies();
        assert_eq!(by_name(&back, "sid")["domain"], ".example.com");
        assert_eq!(by_name(&back, "host")["domain"], "www.example.com");
    }
}

//! The cookie jar of one user.

use super::*;

pub(super) struct Cookie {
    name: String,
    value: String,
    domain: String,
    host_only: bool,
    path: String,
    secure: bool,
}

impl Cookie {
    /// Whether this cookie goes with a request to `host` and `path`.
    fn matches(&self, host: &str, path: &str, secure: bool) -> bool {
        let domain_ok = if self.host_only {
            host == self.domain
        } else {
            host == self.domain || host.ends_with(&format!(".{}", self.domain))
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

    fn cookies_for(&self, host: &str, path: &str, secure: bool) -> Option<String> {
        let cookies = self.cookies.borrow();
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
        for header in headers.get_all(SET_COOKIE) {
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
            };
            let mut expired = false;
            for attribute in parts {
                let (key, value) = attribute
                    .split_once('=')
                    .map(|(k, v)| (k.trim(), v.trim()))
                    .unwrap_or((attribute.trim(), ""));
                match key.to_ascii_lowercase().as_str() {
                    "domain" if !value.is_empty() => {
                        cookie.domain = value.trim_start_matches('.').to_ascii_lowercase();
                        cookie.host_only = false;
                    }
                    "path" if value.starts_with('/') => cookie.path = value.to_owned(),
                    "secure" => cookie.secure = true,
                    "max-age" => expired = value.parse::<i64>().is_ok_and(|age| age <= 0),
                    _ => {}
                }
            }
            let mut cookies = self.cookies.borrow_mut();
            cookies.retain(|c| {
                !(c.name == cookie.name && c.domain == cookie.domain && c.path == cookie.path)
            });
            if !expired {
                cookies.push(cookie);
            }
        }
    }
}

/// The cookie jar as scripts see it (`cookies.*`).
impl Client {
    /// The value of cookie `name`: the one that would be sent to `url`, or the first of that
    /// name when no URL is given.
    pub fn script_cookie(&self, name: &str, url: Option<&url::Url>) -> Option<String> {
        let cookies = self.cookies.borrow();
        let mut matching = cookies.iter().filter(|c| c.name == name);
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
        });
    }

    pub fn script_clear_cookies(&self) {
        self.cookies.borrow_mut().clear();
    }
}

//! A compiled request.

use super::*;

#[derive(Clone)]
pub struct Request {
    pub labels: Option<Arc<bt_sink::Labels>>,
    pub auth: Option<Vec<AuthRule>>,
    pub report: m::ReportPolicy,
    pub route: Option<Arc<crate::settings::HttpSettings>>,
    pub header_names: Option<Arc<std::collections::HashMap<HeaderName, String>>>,
    pub source_path: Vec<String>,
    /// The `id` option; only a validation run shows it.
    pub id: Option<Box<str>>,
    pub name: Tpl,
    pub method: Method,
    /// A change should also reset `parsed_url`, so the new address is kept; a kept URL of other
    /// text is never used, but it would stay unused until reset.
    pub url: Tpl,
    pub(crate) parsed_url: ParsedUrl,
    pub query: Vec<(String, Tpl)>,
    pub headers: Vec<(HeaderName, HeaderTemplate)>,
    pub body: Body,
    pub extract: Arc<[Extractor]>,
    pub checks: Arc<[Check]>,
    pub timeout: Option<Duration>,
    pub preflight: bool,
    pub(crate) preflight_cors: Option<Arc<crate::http::PreflightCors>>,
    pub preflight_suffix: Option<Box<str>>,
    pub follow_redirects: bool,
    /// Whether anything reads the response body. When nothing does, it is discarded as it
    /// arrives and never decompressed.
    pub needs_body: bool,
    /// Whether an extractor or check reads the request head as sent.
    pub needs_wire: bool,
    /// Character set for the body and form fields; UTF-8 when absent.
    pub encoding: Option<&'static encoding_rs::Encoding>,
    /// The character set as the plan names it, for the Content-Type header.
    pub charset: Option<String>,
    pub keep_alive: bool,
    pub connect_timeout: Option<Duration>,
    pub version: Option<m::HttpVersion>,
}

/// What a template without variable parts parses to, with the text it was parsed from. A
/// request's address is parsed again for every send otherwise, host processing included; this
/// keeps the result from the second send on (an address used once is not worth keeping).
#[derive(Default)]
pub(crate) struct ParsedUrl {
    seen: std::sync::atomic::AtomicBool,
    url: std::sync::OnceLock<(Box<str>, url::Url)>,
}

#[cfg(test)]
impl ParsedUrl {
    /// The text of the kept URL.
    pub(crate) fn kept_text(&self) -> Option<&str> {
        self.url.get().map(|(text, _)| &**text)
    }
}

impl Clone for ParsedUrl {
    fn clone(&self) -> Self {
        let clone = ParsedUrl::default();
        if let Some(kept) = self.url.get() {
            let _ = clone.url.set(kept.clone());
            clone.seen.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        clone
    }
}

impl Request {
    /// Rebinding already resolved the path and query. Keep that parse for the send.
    pub(crate) fn set_resolved_url(&mut self, url: url::Url) {
        let text = url.as_str();
        if self
            .parsed_url
            .url
            .get()
            .is_some_and(|(key, _)| &**key == text)
            && matches!(self.url.0.as_slice(), [Seg::Text(current)] if &**current == text)
        {
            return;
        }
        self.url = Tpl::literal(text);
        self.parsed_url = ParsedUrl {
            seen: true.into(),
            url: (Box::from(text), url).into(),
        };
    }

    /// The parsed address when the template has no variable parts; None when it has some.
    pub(crate) fn literal_url(&self) -> Option<Result<url::Url, String>> {
        let [Seg::Text(text)] = self.url.0.as_slice() else {
            return None;
        };
        let kept = self.parsed_url.url.get();
        if let Some((kept, url)) = kept
            && **kept == **text
        {
            return Some(Ok(url.clone()));
        }
        let parsed = url::Url::parse(text).map_err(|e| format!("`{text}` is not a valid URL: {e}"));
        // A kept URL of other text cannot be replaced from here: it stays until a reset.
        if let Ok(url) = &parsed
            && kept.is_none()
            && self
                .parsed_url
                .seen
                .swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            let _ = self.parsed_url.url.set((text.clone(), url.clone()));
        }
        Some(parsed)
    }
}

/// Reuse parsed literal bytes when a call site sends the same HTTP headers across VUs.
#[derive(Clone)]
pub enum HeaderTemplate {
    Literal(http::HeaderValue),
    Template(Tpl),
}
impl HeaderTemplate {
    fn from_tpl(tpl: Tpl) -> Self {
        if let [Seg::Text(text)] = tpl.0.as_slice()
            && let Ok(value) = http::HeaderValue::from_str(text)
        {
            return Self::Literal(value);
        }
        Self::Template(tpl)
    }
    pub(crate) fn literal(text: &str) -> Self {
        // Invalid literals follow the ordinary preparation path so the request records
        // the same error as an invalid rendered variable.
        http::HeaderValue::from_str(text)
            .map_or_else(|_| Self::Template(Tpl::literal(text)), Self::Literal)
    }
    pub(crate) fn set_literal(&mut self, text: &str) {
        if !matches!(self, Self::Literal(value) if value.as_bytes() == text.as_bytes()) {
            *self = Self::literal(text);
        }
    }
}

#[derive(Clone)]
pub enum Body {
    None,
    Text(Tpl),
    Json(serde_json::Value),
    /// Pre-serialized UTF-8 JSON bytes (e.g. from V8's native `JSON.stringify`).
    JsonBytes(Bytes),
    Form(Vec<(String, Tpl)>),
    File(Bytes),
    Multipart {
        fields: Vec<(String, Tpl)>,
        files: Vec<Upload>,
        browser_compatible: bool,
    },
}

#[derive(Clone)]
pub struct Upload {
    pub name: String,
    pub filename: Tpl,
    pub content_type: String,
    /// Read once when the plan is compiled and shared by every request.
    pub bytes: Bytes,
}

impl Compiler<'_> {
    /// The request a flow's requests start from: the flow's settings (its profile with its
    /// overrides) and headers, sent to the base URL. Each request of the flow copies it and
    /// sets its own address, name, headers, body, extractors and checks.
    pub(super) fn template(&mut self) -> Option<Request> {
        // The settings of the flow this request is compiled in, and whether they are the run's.
        let settings = self.contexts[self.context].settings.clone();
        let own = self.context != 0;
        let target = format!(
            "{}/",
            settings
                .http
                .base_url
                .as_deref()
                .unwrap_or("")
                .trim_end_matches('/')
        );
        // Later sources replace earlier ones: the profile with the flow's overrides.
        let mut merged: IndexMap<String, (HeaderName, String, String)> = IndexMap::new();
        for (key, value) in settings.headers.iter() {
            match HeaderName::from_bytes(key.as_bytes()) {
                Ok(header) => {
                    merged.insert(
                        key.to_ascii_lowercase(),
                        (header, key.clone(), value.clone()),
                    );
                }
                Err(_) => self
                    .errors
                    .push(format!("`{key}` is not a valid header name")),
            }
        }
        let header_names = merged
            .values()
            .any(|(header, name, _)| header.as_str() != name)
            .then(|| {
                Arc::new(
                    merged
                        .values()
                        .map(|(header, name, _)| (header.clone(), name.clone()))
                        .collect(),
                )
            });
        let headers: Vec<(HeaderName, HeaderTemplate)> = merged
            .into_values()
            .map(|(header, _, value)| (header, HeaderTemplate::from_tpl(self.tpl(&value))))
            .collect();
        let flow_route = self.contexts[self.context].route.clone();
        // The flow overrides connection settings of the run's profile.
        let route = (!Arc::ptr_eq(&flow_route, &self.contexts[0].route)).then_some(flow_route);
        let base = &self.contexts[0].settings.http;
        let flow_auth =
            (own && settings.http.auth != base.auth).then(|| settings.http.auth.clone());
        // Where the flow's settings differ from the run's, the request carries the flow's
        // value. A value the flow's profile leaves unset is the built-in default, not what
        // the run's profile says: profiles stand alone.
        let flow_connect =
            (own && settings.http.connect_timeout != base.connect_timeout).then(|| {
                settings
                    .http
                    .connect_timeout
                    .map_or(CONNECT_TIMEOUT, |d| d.0)
            });
        let flow_timeout =
            (own && settings.http.response_timeout != base.response_timeout).then(|| {
                settings
                    .http
                    .response_timeout
                    .map_or(RESPONSE_TIMEOUT, |d| d.0)
            });
        let flow_version = (own && settings.http.version != base.version)
            .then(|| settings.http.version.unwrap_or(m::HttpVersion::Auto));
        let auth = flow_auth.map(|rules| self.auth(&rules));
        Some(Request {
            labels: None,
            auth,
            report: m::ReportPolicy::Always,
            route,
            header_names,
            source_path: Vec::new(),
            id: None,
            name: Tpl::literal("/"),
            method: Method::GET,
            url: self.tpl(&target),
            parsed_url: ParsedUrl::default(),
            query: Vec::new(),
            headers,
            body: Body::None,
            extract: Vec::new().into(),
            checks: Vec::new().into(),
            timeout: flow_timeout,
            preflight: false,
            preflight_cors: None,
            preflight_suffix: None,
            follow_redirects: settings.http.follow_redirects.unwrap_or(false),
            needs_body: false,
            needs_wire: false,
            charset: None,
            keep_alive: settings.http.keep_alive.unwrap_or(true),
            connect_timeout: flow_connect,
            version: flow_version,
            encoding: None,
        })
    }
}

impl Compiler<'_> {
    pub(super) fn http_settings(
        &mut self,
        http: &m::HttpSettings,
    ) -> crate::settings::HttpSettings {
        let proxy = http
            .proxy
            .as_ref()
            .map(|p| {
                crate::settings::ProxySetting::parse(
                    &p.url,
                    p.username.as_deref(),
                    p.password.as_deref(),
                    &p.exclude,
                )
            })
            .or_else(|| {
                self.default_proxy
                    .map(|url| crate::settings::ProxySetting::parse(url, None, None, &[]))
            })
            .and_then(|result| match result {
                Ok(p) => Some(p),
                Err(e) => {
                    self.errors.push(e);
                    None
                }
            });
        crate::settings::HttpSettings {
            // Script flows can issue concurrent requests even without an explicit limit.
            // Use the HTTP/1 pool default and negotiate multiplexing for HTTP/2 and HTTP/3.
            max_connections_per_host: http
                .max_connections_per_host
                .map_or(crate::settings::DEFAULT_MAX_CONNECTIONS_PER_HOST, |n| {
                    n as usize
                }),
            source: http.source_address.as_deref().and_then(|a| a.parse().ok()),
            proxy,
            dns_family: http.dns_family.unwrap_or_default(),
            dns_per_user: http.dns_per_user.unwrap_or(false),
            dns_server: http.dns_endpoint(),
            hosts: http
                .hosts
                .iter()
                .map(|(name, address)| (name.to_ascii_lowercase(), address.clone()))
                .collect(),
        }
    }
}

//! A compiled request.

use super::*;

pub struct Request {
    pub auth: Option<Vec<AuthRule>>,
    pub response: Option<m::ResponsePolicy>,
    pub report: m::ReportPolicy,
    pub route: Option<Arc<crate::settings::HttpSettings>>,
    pub header_names: Option<Arc<std::collections::HashMap<HeaderName, String>>>,
    pub source_path: Vec<String>,
    /// The id of the recording the request was made from; only a validation run shows it.
    pub rec: Option<Box<str>>,
    pub name: Tpl,
    pub method: Method,
    pub url: Tpl,
    pub query: Vec<(String, Tpl)>,
    pub headers: Vec<(HeaderName, Tpl)>,
    pub body: Body,
    pub extract: Vec<Extractor>,
    pub checks: Vec<Check>,
    pub timeout: Option<Duration>,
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
    /// Scripts run before sending and after the response, by index.
    pub before: Vec<usize>,
    /// How many `before` scripts run before the request is filled in: those up to the first
    /// that uses `request`. Variables they set reach this request (JMeter PreProcessors).
    pub fill_after: usize,
    pub after: Vec<usize>,
}

pub enum Body {
    None,
    Text(Tpl),
    Json(Json),
    Form(Vec<(String, Tpl)>),
    File(Bytes),
    Multipart { fields: Vec<(String, Tpl)>, files: Vec<Upload>, browser_compatible: bool },
}

pub struct Upload {
    pub name: String,
    pub filename: Tpl,
    pub content_type: String,
    /// Read once when the plan is compiled and shared by every request.
    pub bytes: Bytes,
}

pub enum Json {
    Literal(serde_json::Value),
    Text(Tpl),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Compiler<'_> {
    pub(super) fn request(&mut self, file: usize, r: &m::Request) -> Option<Request> {
        let plan = self.plan;
        // The settings of the flow this request is compiled in, and whether they are the run's.
        let settings = self.contexts[self.context].settings.clone();
        let own = self.context != 0;
        let target = match (&r.url, &r.path) {
            (Some(url), _) => url.clone(),
            (None, Some(path)) => format!("{}{path}", settings.http.base_url.as_deref().unwrap_or("").trim_end_matches('/')),
            (None, None) => return None,
        };
        let method_text = r.method.as_deref().unwrap_or("GET");
        let Ok(method) = Method::from_bytes(method_text.as_bytes()) else {
            self.errors.push(format!("`{method_text}` is not an HTTP method"));
            return None;
        };
        let name = match &r.name {
            Some(name) => self.tpl(name),
            // The path as written: a `${variable}` in it stays as it is in the results.
            None => Tpl::literal(&r.default_name()),
        };

        // Later sources replace earlier ones: the profile with the flow's overrides, then
        // header sets in order, then the request.
        let mut merged: IndexMap<String, (HeaderName, String, String)> = IndexMap::new();
        let profile_headers = r.use_headers.iter().filter_map(|p| plan.shared.headers.get(p)).flat_map(|h| h.iter());
        for (key, value) in settings.headers.iter().chain(profile_headers).chain(r.headers.iter()) {
            match HeaderName::from_bytes(key.as_bytes()) {
                Ok(header) => {
                    merged.insert(key.to_ascii_lowercase(), (header, key.clone(), value.clone()));
                }
                Err(_) => self.errors.push(format!("`{key}` is not a valid header name")),
            }
        }
        let header_names = merged.values().any(|(header,name,_)| header.as_str() != name).then(|| Arc::new(merged.values().map(|(header, name, _)| (header.clone(), name.clone())).collect()));
        let mut headers: Vec<(HeaderName, Tpl)> = merged.into_values().map(|(header, _, value)| (header, self.tpl(&value))).collect();
        let has = |headers: &[(HeaderName, Tpl)], name: &HeaderName| headers.iter().any(|(h, _)| h == name);

        let body = match &r.body {
            None => Body::None,
            Some(m::Body::Text(text)) => Body::Text(self.tpl(text)),
            Some(m::Body::Structured(m::StructuredBody::Json(value))) => {
                if !has(&headers, &http::header::CONTENT_TYPE) {
                    headers.push((http::header::CONTENT_TYPE, Tpl::literal("application/json")));
                }
                Body::Json(self.json(value))
            }
            Some(m::Body::Structured(m::StructuredBody::Form(fields))) => {
                if !has(&headers, &http::header::CONTENT_TYPE) {
                    headers.push((http::header::CONTENT_TYPE, Tpl::literal("application/x-www-form-urlencoded")));
                }
                Body::Form(fields.iter().map(|(k, v)| (k.clone(), self.tpl(&v.as_text()))).collect())
            }
            Some(m::Body::Structured(m::StructuredBody::File(path))) => {
                let full = self.loaded.dir_of(file).join(path);
                match bt_plan::archive::read(&full) {
                    Ok(bytes) => Body::File(Bytes::from(bytes)),
                    Err(e) => {
                        self.errors.push(format!("cannot read body file {}: {e}", full.display()));
                        Body::None
                    }
                }
            }
            Some(m::Body::Structured(m::StructuredBody::Multipart(multipart))) => {
                // The boundary is chosen per request, so the Content-Type is set when sending.
                headers.retain(|(name, _)| name != http::header::CONTENT_TYPE);
                let mut files = Vec::new();
                for upload in &multipart.files {
                    let full = self.loaded.dir_of(file).join(&upload.file);
                    match bt_plan::archive::read(&full) {
                        Ok(bytes) => {
                            let default_name = full.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                            files.push(Upload {
                                name: upload.name.clone(),
                                filename: self.tpl(upload.filename.as_deref().unwrap_or(&default_name)),
                                content_type: upload.content_type.clone().unwrap_or_else(|| "application/octet-stream".into()),
                                bytes: Bytes::from(bytes),
                            });
                        }
                        Err(e) => self.errors.push(format!("cannot read upload file {}: {e}", full.display())),
                    }
                }
                Body::Multipart { fields: multipart.fields.iter().map(|(k, v)| (k.clone(), self.tpl(&v.as_text()))).collect(), files, browser_compatible: multipart.browser_compatible.unwrap_or(true) }
            }
        };
        let before: Vec<usize> = r.before.iter().filter_map(|hook| self.script(file, &hook.script)).collect();
        let fill_after = before.iter().position(|id| crate::script::uses_request(&self.scripts[*id].code)).unwrap_or(before.len());
        let after: Vec<usize> = r.after.iter().filter_map(|hook| self.script(file, &hook.script)).collect();

        let extract: Vec<Extractor> = r.extract.iter().filter_map(|(name, e)| self.extractor(name, e)).collect();
        let checks: Vec<Check> = r.assert.iter().map(|a| self.check(a)).collect();
        let needs_body = extract.iter().any(Extractor::needs_body) || checks.iter().any(Check::needs_body);
        let needs_wire = extract.iter().any(Extractor::needs_wire) || checks.iter().any(Check::needs_wire);
        let flow_route = self.contexts[self.context].route.clone();
        let route = if r.proxy.is_some() || r.source_address.is_some() || !r.hosts.is_empty() || r.cache.is_some() || r.cache_expires.is_some() {
            let mut settings = (*flow_route).clone();
            if let Some(proxy) = &r.proxy {
                match crate::settings::ProxySetting::parse(&proxy.url, proxy.username.as_deref(), proxy.password.as_deref(), &proxy.exclude) {
                    Ok(proxy) => settings.proxy = Some(proxy), Err(e) => self.errors.push(e),
                }
            }
            if let Some(source) = &r.source_address { settings.source = source.parse().ok(); }
            settings.hosts.extend(r.hosts.iter().filter_map(|(name,address)| address.parse().ok().map(|ip| (name.clone(),ip))));
            if let Some(cache) = r.cache { settings.cache = cache; }
            if let Some(expires) = r.cache_expires { settings.cache_expires = expires; }
            let route = self.routes.iter().find(|known| ***known == settings).cloned().unwrap_or_else(|| { let route = Arc::new(settings); self.routes.push(route.clone()); route });
            Some(route)
        } else if !Arc::ptr_eq(&flow_route, &self.contexts[0].route) {
            // The flow overrides connection settings of the run's profile.
            Some(flow_route)
        } else { None };
        let base = &self.contexts[0].settings.http;
        let flow_auth = (own && settings.http.auth != base.auth).then(|| settings.http.auth.clone());
        // Where the flow's settings differ from the run's, the request carries the flow's
        // value. A value the flow's profile leaves unset is the built-in default, not what
        // the run's profile says: profiles stand alone.
        let flow_connect = (own && settings.http.connect_timeout != base.connect_timeout).then(|| settings.http.connect_timeout.map_or(CONNECT_TIMEOUT, |d| d.0));
        let flow_timeout = (own && settings.http.response_timeout != base.response_timeout).then(|| settings.http.response_timeout.map_or(RESPONSE_TIMEOUT, |d| d.0));
        let flow_version = (own && settings.http.version != base.version).then(|| settings.http.version.unwrap_or(m::HttpVersion::Auto));
        let auth = r.auth.clone().or(flow_auth).map(|rules| self.auth(&rules));
        Some(Request {
            auth,
            response: r.response.or(settings.http.response),
            report: r.report.unwrap_or(m::ReportPolicy::Always),
            route,
            header_names,
            source_path: Vec::new(),
            rec: r.rec.as_deref().map(Into::into),
            name,
            method,
            url: self.tpl(&target),
            query: r.query.iter().map(|(k, v)| (k.clone(), self.tpl(&v.as_text()))).collect(),
            headers,
            body,
            extract,
            checks,
            timeout: r.timeout.map(|d| d.0).or(flow_timeout),
            follow_redirects: r.follow_redirects.or(settings.http.follow_redirects).unwrap_or(false),
            needs_body: needs_body || !after.is_empty(),
            needs_wire,
            charset: r.encoding.clone(),
            keep_alive: r.keep_alive.or(settings.http.keep_alive).unwrap_or(true),
            connect_timeout: r.connect_timeout.map(|d| d.0).or(flow_connect),
            version: r.version.or(flow_version),
            encoding: r.encoding.as_deref().and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes())).filter(|e| *e != encoding_rs::UTF_8),
            before,
            fill_after,
            after,
        })
    }

    pub(super) fn json(&mut self, value: &serde_json::Value) -> Json {
        match value {
            serde_json::Value::String(text) if text.contains("${") => Json::Text(self.tpl(text)),
            serde_json::Value::Array(items) => Json::Array(items.iter().map(|v| self.json(v)).collect()),
            serde_json::Value::Object(map) => Json::Object(map.iter().map(|(k, v)| (k.clone(), self.json(v))).collect()),
            other => Json::Literal(other.clone()),
        }
    }
}

impl Compiler<'_> {
    pub(super) fn http_settings(&mut self, http: &m::HttpSettings) -> crate::settings::HttpSettings {
        let proxy = http.proxy.as_ref().and_then(|p| match crate::settings::ProxySetting::parse(&p.url, p.username.as_deref(), p.password.as_deref(), &p.exclude) {
            Ok(p) => Some(p), Err(e) => { self.errors.push(e); None }
        });
        crate::settings::HttpSettings {
            keep_alive: http.keep_alive.unwrap_or(true),
            max_connections_per_host: http.max_connections_per_host.map(|n| n as usize).or(self.concurrent.then_some(6)),
            source: http.source_address.as_deref().and_then(|a| a.parse().ok()),
            proxy,
            hosts: http.hosts.iter().filter_map(|(name,address)| address.parse().ok().map(|ip| (name.clone(),ip))).collect(),
            cache: http.cache.unwrap_or(false),
            cache_expires: http.cache_expires.unwrap_or(true),
        }
    }
}

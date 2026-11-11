//! A compiled request.

use super::*;

pub struct Request {
    pub source_path: Vec<String>,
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
        let target = match (&r.url, &r.path) {
            (Some(url), _) => url.clone(),
            (None, Some(path)) => format!("{}{path}", plan.defaults.http.base_url.as_deref().unwrap_or("").trim_end_matches('/')),
            (None, None) => return None,
        };
        let method_text = r.method.as_deref().unwrap_or("GET");
        let Ok(method) = Method::from_bytes(method_text.as_bytes()) else {
            self.errors.push(format!("`{method_text}` is not an HTTP method"));
            return None;
        };
        let name = match &r.name {
            Some(name) => self.tpl(name),
            None => self.tpl(&format!("{method_text} {}", r.path.as_deref().or(r.url.as_deref()).unwrap_or(""))),
        };

        // Later sources replace earlier ones: defaults, then header profiles in order, then the request.
        let mut merged: IndexMap<String, (HeaderName, String)> = IndexMap::new();
        let profile_headers = r.use_headers.iter().filter_map(|p| plan.header_profiles.get(p)).flat_map(|h| h.iter());
        for (key, value) in plan.defaults.headers.iter().chain(profile_headers).chain(r.headers.iter()) {
            match HeaderName::from_bytes(key.as_bytes()) {
                Ok(header) => {
                    merged.insert(key.to_ascii_lowercase(), (header, value.clone()));
                }
                Err(_) => self.errors.push(format!("`{key}` is not a valid header name")),
            }
        }
        let mut headers: Vec<(HeaderName, Tpl)> = merged.into_values().map(|(header, value)| (header, self.tpl(&value))).collect();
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
                match std::fs::read(&full) {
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
                    match std::fs::read(&full) {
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
        let after: Vec<usize> = r.after.iter().filter_map(|hook| self.script(file, &hook.script)).collect();

        let extract: Vec<Extractor> = r.extract.iter().filter_map(|(name, e)| self.extractor(name, e)).collect();
        let checks: Vec<Check> = r.assert.iter().map(|a| self.check(a)).collect();
        let needs_body = extract.iter().any(Extractor::needs_body) || checks.iter().any(Check::needs_body);
        let needs_wire = extract.iter().any(Extractor::needs_wire) || checks.iter().any(Check::needs_wire);
        Some(Request {
            source_path: Vec::new(),
            name,
            method,
            url: self.tpl(&target),
            query: r.query.iter().map(|(k, v)| (k.clone(), self.tpl(&v.as_text()))).collect(),
            headers,
            body,
            extract,
            checks,
            timeout: r.timeout.map(|d| d.0),
            follow_redirects: r.follow_redirects.or(plan.defaults.http.follow_redirects).unwrap_or(true),
            needs_body: needs_body || !after.is_empty(),
            needs_wire,
            charset: r.encoding.clone(),
            keep_alive: r.keep_alive.or(plan.defaults.http.keep_alive).unwrap_or(true),
            connect_timeout: r.connect_timeout.map(|d| d.0),
            version: r.version,
            encoding: r.encoding.as_deref().and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes())).filter(|e| *e != encoding_rs::UTF_8),
            before,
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

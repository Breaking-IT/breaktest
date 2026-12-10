//! Turning a call's request options into a prepared request, cached by the options' structure.

use super::*;

impl<'p> User<'p> {
    pub(super) fn flow_shape(
        &self,
        flow: &JsFlow,
        method: &str,
        path: &str,
        o: &Value,
    ) -> Result<Shape, String> {
        for key in [
            "name",
            "response",
            "report",
            "encoding",
            "preflightSuffix",
            "sourceAddress",
            "version",
        ] {
            if let Some(value) = o.get(key)
                && !value.is_string()
            {
                return Err(format!("request {key} must be a string"));
            }
        }
        for key in ["headers", "hosts", "query", "proxy"] {
            if let Some(value) = o.get(key)
                && !value.is_object()
            {
                return Err(format!("request {key} must be an object"));
            }
        }
        for key in ["followRedirects", "keepAlive", "preflight"] {
            if let Some(value) = o.get(key)
                && !value.is_boolean()
            {
                return Err(format!("request {key} must be a boolean"));
            }
        }
        if let Some(fields) = o.as_object() {
            for key in fields.keys() {
                if ![
                    "name",
                    "headers",
                    "json",
                    "body",
                    "extract",
                    "check",
                    "query",
                    "response",
                    "report",
                    "id",
                    "__source",
                    "__discard",
                    "timeout",
                    "preflight",
                    "preflightSuffix",
                    "preflightCors",
                    "followRedirects",
                    "version",
                    "keepAlive",
                    "connectTimeout",
                    "auth",
                    "hosts",
                    "proxy",
                    "sourceAddress",
                    "encoding",
                ]
                .contains(&key.as_str())
                {
                    return Err(format!("unsupported TypeScript request option: {key}"));
                }
            }
        }
        let mut structural = serde_json::Map::new();
        if let Some(fields) = o.as_object() {
            for (key, value) in fields {
                if [
                    "name",
                    "body",
                    "json",
                    "query",
                    "__source",
                    "__discard",
                    "id",
                ]
                .contains(&key.as_str())
                {
                    continue;
                }
                let value = if key == "headers" {
                    Value::Object(
                        value
                            .as_object()
                            .unwrap()
                            .keys()
                            .map(|k| (k.clone(), Value::Null))
                            .collect(),
                    )
                } else {
                    value.clone()
                };
                structural.insert(key.clone(), value);
            }
        }
        structural.insert(
            "__bodyKind".into(),
            Value::String(
                if o.get("json").is_some() || o.pointer("/body/json").is_some() {
                    "json"
                } else if o.pointer("/body/form").is_some() {
                    "form"
                } else {
                    "other"
                }
                .into(),
            ),
        );
        let structural = Value::Object(structural);
        let cache_key = (flow.id, method.to_owned(), structural);
        let cached = FLOW_SHAPES.with(|c| c.borrow().get(&cache_key).cloned());
        let mut shape = if let Some(shape) = cached {
            shape
        } else {
            let mut shape = self.compile_flow_shape(flow, method, path, o)?;
            // Cache a structural template, never the first request's dynamic payload.
            // Assertions/extractors are shared immutable slices when the template is cloned.
            shape.request.body = Body::None;
            shape.request.url = Tpl::literal("");
            shape.request.parsed_url = Default::default();
            shape.request.name = Tpl::literal("");
            shape.request.source_path.clear();
            shape.request.id = None;
            if let Some(headers) = o.get("headers").and_then(Value::as_object) {
                for (name, value) in &mut shape.request.headers {
                    if headers
                        .keys()
                        .any(|key| name.as_str().eq_ignore_ascii_case(key))
                    {
                        *value = HeaderTemplate::literal("");
                    }
                }
                shape.request.refresh_static_headers();
            }
            FLOW_SHAPES.with(|c| {
                let mut c = c.borrow_mut();
                if c.len() >= 4096 {
                    c.clear();
                }
                c.insert(cache_key, shape.clone());
            });
            shape
        };
        // Dynamic values never participate in cache identity and cannot grow it with URL IDs.
        shape.request.url = flow_target(flow, path, o.get("query").and_then(Value::as_object))?;
        shape.request.parsed_url = Default::default();
        shape.request.name = Tpl::literal(o.get("name").and_then(Value::as_str).unwrap_or(path));
        shape.request.source_path = source_path(o.get("__source"));
        shape.request.id = request_id(o);
        let mut headers_changed = false;
        if let Some(h) = o.get("headers").and_then(Value::as_object) {
            for (k, v) in h {
                if let Some((_, value)) = shape
                    .request
                    .headers
                    .iter_mut()
                    .find(|(n, _)| n.as_str().eq_ignore_ascii_case(k))
                {
                    *value = HeaderTemplate::literal(&scalar(v));
                    headers_changed = true;
                }
            }
        }
        let headers_before = shape.request.headers.len();
        shape.request.body = flow_body(o, &mut shape.request.headers, &self.program.script_dir)?;
        if headers_changed || shape.request.headers.len() != headers_before {
            shape.request.refresh_static_headers();
        }
        Ok(shape)
    }
    fn compile_flow_shape(
        &self,
        flow: &JsFlow,
        method: &str,
        path: &str,
        o: &Value,
    ) -> Result<Shape, String> {
        let t = &flow.template;
        let slot_of = |var: String| {
            let mut slots = flow.slots.lock().unwrap();
            let next = self.program.vars.len() + slots.len();
            *slots.entry(var).or_insert(next)
        };
        let method = http::Method::from_bytes(method.as_bytes()).map_err(|e| e.to_string())?;
        let url = flow_target(flow, path, o.get("query").and_then(Value::as_object))?;
        let mut headers = t.headers.clone();
        if let Some(h) = o.get("headers").and_then(Value::as_object) {
            for (k, v) in h {
                let name = http::HeaderName::from_bytes(k.as_bytes()).map_err(|e| e.to_string())?;
                headers.retain(|(n, _)| n != name);
                headers.push((name, HeaderTemplate::literal(&scalar(v))));
            }
        }
        let body = flow_body(o, &mut headers, &self.program.script_dir)?;
        let mut extracted = Vec::new();
        let mut extract = Vec::new();
        if let Some(fields) = o.get("extract").and_then(Value::as_object) {
            for (name, e) in fields {
                let mut e = e.clone();
                if let Some(m) = e.as_object_mut() {
                    if let Some(v) = m.remove("match") {
                        m.insert("which".into(), v);
                    }
                    if let Some(v) = m.remove("attribute") {
                        m.insert("group".into(), v);
                    }
                }
                let model: bt_plan::model::Extract = serde_json::from_value(e)
                    .map_err(|e| format!("invalid extractor {name}: {e}"))?;
                let extractor = crate::program::flow_extractor(name, &model, &slot_of)?;
                extracted.push((
                    name.clone(),
                    extractor.slot,
                    matches!(extractor.which, crate::program::Which::All),
                ));
                extract.push(extractor);
            }
        }
        let mut checks = Vec::new();
        if let Some(check) = o.get("check") {
            let list = match check {
                Value::Array(a) => a.clone(),
                v => vec![v.clone()],
            };
            for c in list {
                let model: bt_plan::model::Assert =
                    serde_json::from_value(c).map_err(|e| format!("invalid check: {e}"))?;
                checks.push(crate::program::flow_check(&model, &slot_of)?);
            }
        }
        let needs_body =
            extract.iter().any(Extractor::needs_body) || checks.iter().any(Check::needs_body);
        let last_slot = self.program.vars.len() + flow.slots.lock().unwrap().len();
        // Older scripts may still specify a response policy. Retention follows handle use.
        if let Some(value) = o.get("response")
            && !matches!(value.as_str(), Some("discard" | "keepOnError"))
        {
            return Err("invalid legacy HTTP response policy".into());
        }
        let report = match o.get("report") {
            Some(v) => serde_json::from_value(v.clone())
                .map_err(|e| format!("invalid report policy: {e}"))?,
            None => t.report,
        };
        let name = o.get("name").and_then(Value::as_str).unwrap_or(path);
        let source_path = source_path(o.get("__source"));
        let auth = o
            .get("auth")
            .map(|v| {
                serde_json::from_value::<Vec<bt_plan::model::Auth>>(v.clone())
                    .map_err(|e| e.to_string())
                    .map(|rules| {
                        rules
                            .into_iter()
                            .map(|r| AuthRule {
                                prefix: Tpl::literal(&r.url),
                                username: Tpl::literal(&r.username),
                                password: Tpl::literal(&r.password),
                                mechanism: r
                                    .mechanism
                                    .unwrap_or(bt_plan::model::AuthMechanism::Basic),
                                domain: r.domain.as_deref().map(Tpl::literal),
                            })
                            .collect()
                    })
            })
            .transpose()?;
        let route = if ["hosts", "proxy", "sourceAddress"]
            .iter()
            .any(|k| o.get(k).is_some())
        {
            let mut route = t.route.as_deref().unwrap_or(&self.program.http).clone();
            if let Some(hosts) = o.get("hosts").and_then(Value::as_object) {
                for (k, v) in hosts {
                    route.hosts.insert(k.to_ascii_lowercase(), scalar(v));
                }
            }
            if let Some(proxy) = o.get("proxy") {
                let p: bt_plan::model::Proxy =
                    serde_json::from_value(proxy.clone()).map_err(|e| e.to_string())?;
                route.proxy = Some(crate::settings::ProxySetting::parse(
                    &p.url,
                    p.username.as_deref(),
                    p.password.as_deref(),
                    &p.exclude,
                )?);
            }
            if let Some(source) = o.get("sourceAddress") {
                route.source = Some(
                    scalar(source)
                        .parse()
                        .map_err(|e| format!("invalid source address: {e}"))?,
                );
            }
            Some(std::sync::Arc::new(route))
        } else {
            t.route.clone()
        };
        let charset = o
            .get("encoding")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| t.charset.clone());
        let encoding = charset
            .as_deref()
            .map(|e| {
                encoding_rs::Encoding::for_label(e.as_bytes())
                    .ok_or_else(|| format!("unknown encoding: {e}"))
            })
            .transpose()?
            .filter(|e| *e != encoding_rs::UTF_8)
            .or(t.encoding);
        let request = Request {
            auth,
            report,
            route,
            header_names: t.header_names.clone(),
            source_path,
            id: request_id(o),
            name: Tpl::literal(name),
            method,
            url,
            parsed_url: Default::default(),
            query: Vec::new(),
            static_headers: crate::program::build_static_headers(&headers),
            headers,
            body,
            extract: extract.clone().into(),
            checks: checks.clone().into(),
            timeout: parse_duration(o.get("timeout"))?.or(t.timeout),
            preflight: o.get("preflight").and_then(Value::as_bool).unwrap_or(false),
            preflight_cors: o
                .get("preflightCors")
                .filter(|v| !v.is_null())
                .map(crate::http::PreflightCors::parse)
                .transpose()?
                .map(Into::into),
            preflight_suffix: o
                .get("preflightSuffix")
                .and_then(Value::as_str)
                .map(Into::into),
            follow_redirects: o
                .get("followRedirects")
                .and_then(Value::as_bool)
                .unwrap_or(t.follow_redirects),
            needs_body,
            needs_wire: checks.iter().any(Check::needs_wire)
                || extract.iter().any(Extractor::needs_wire),
            encoding,
            charset,
            keep_alive: o
                .get("keepAlive")
                .and_then(Value::as_bool)
                .unwrap_or(t.keep_alive),
            connect_timeout: parse_duration(o.get("connectTimeout"))?.or(t.connect_timeout),
            version: match o.get("version") {
                Some(v) => Some(serde_json::from_value(v.clone()).map_err(|e| e.to_string())?),
                None => t.version,
            },
        };
        Ok(Shape {
            request,
            extracted: extracted.into(),
            last_slot,
        })
    }
}

/// The `id` option of a request call.
fn request_id(options: &Value) -> Option<Box<str>> {
    options.get("id").and_then(Value::as_str).map(Into::into)
}
/// The address of a request call: `path` on the flow's base, with `query` appended.
pub(super) fn flow_url(
    flow: &JsFlow,
    path: &str,
    query: Option<&serde_json::Map<String, Value>>,
) -> Result<url::Url, String> {
    let target = if absolute(path) {
        path.to_owned()
    } else {
        format!("{}{path}", flow.base)
    };
    let mut url = url::Url::parse(&target).map_err(|e| e.to_string())?;
    if let Some(query) = query {
        for (k, v) in query {
            url.query_pairs_mut().append_pair(k, &scalar(v));
        }
    }
    Ok(url)
}
fn absolute(path: &str) -> bool {
    path.starts_with("http://") || path.starts_with("https://")
}
/// The address of a request call as the request's template. On a base with variables in it
/// (`https://${host}`) the path and query are written as a URL writes them and the base is
/// left to fill in for each user; otherwise it is the literal address.
pub(super) fn flow_target(
    flow: &JsFlow,
    path: &str,
    query: Option<&serde_json::Map<String, Value>>,
) -> Result<Tpl, String> {
    let Some(base) = flow.base_tpl.as_ref().filter(|_| !absolute(path)) else {
        return Ok(Tpl::literal(flow_url(flow, path, query)?.as_str()));
    };
    let mut url = url::Url::parse(&format!(
        "http://base.invalid/{}",
        path.trim_start_matches('/')
    ))
    .map_err(|e| e.to_string())?;
    if let Some(query) = query {
        for (k, v) in query {
            url.query_pairs_mut().append_pair(k, &scalar(v));
        }
    }
    let mut segments = base.0.clone();
    segments.push(crate::program::Seg::Text(
        url[url::Position::BeforePath..].into(),
    ));
    Ok(Tpl(segments))
}
pub(super) fn scalar(v: &Value) -> String {
    v.as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string())
}
#[derive(Clone)]
pub(super) struct Shape {
    pub(super) request: Request,
    /// Name, slot, and whether the extractor keeps every match (`which: "all"`).
    pub(super) extracted: Rc<[(String, usize, bool)]>,
    pub(super) last_slot: usize,
}

thread_local! {static FLOW_SHAPES:RefCell<std::collections::HashMap<(u64,String,Value),Shape>>=RefCell::default();}
fn flow_body(
    o: &Value,
    headers: &mut Vec<(http::HeaderName, HeaderTemplate)>,
    dir: &std::path::Path,
) -> Result<Body, String> {
    let native = o.get("body");
    if let Some(json) = o.get("json").or_else(|| native.and_then(|v| v.get("json"))) {
        if !headers.iter().any(|(h, _)| h == http::header::CONTENT_TYPE) {
            headers.push((
                http::header::CONTENT_TYPE,
                HeaderTemplate::literal("application/json"),
            ));
        }
        return Ok(Body::Json(json.clone()));
    }
    if let Some(form) = native
        .and_then(|v| v.get("form"))
        .and_then(Value::as_object)
    {
        if !headers.iter().any(|(h, _)| h == http::header::CONTENT_TYPE) {
            headers.push((
                http::header::CONTENT_TYPE,
                HeaderTemplate::literal("application/x-www-form-urlencoded"),
            ));
        }
        return Ok(Body::Form(
            form.iter()
                .map(|(k, v)| (k.clone(), Tpl::literal(&scalar(v))))
                .collect(),
        ));
    }
    if let Some(body) = native {
        if let Some(file) = body.get("file").and_then(Value::as_str) {
            return Ok(Body::File(flow_asset(&dir.join(file))?));
        }
        if let Some(multipart) = body.get("multipart") {
            let m: bt_plan::model::Multipart =
                serde_json::from_value(multipart.clone()).map_err(|e| e.to_string())?;
            headers.retain(|(h, _)| h != http::header::CONTENT_TYPE);
            let mut files = Vec::new();
            for f in m.files {
                let path = dir.join(&f.file);
                files.push(Upload {
                    name: f.name,
                    filename: Tpl::literal(f.filename.as_deref().unwrap_or_else(|| {
                        std::path::Path::new(&f.file)
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("upload")
                    })),
                    content_type: f
                        .content_type
                        .unwrap_or_else(|| "application/octet-stream".into()),
                    bytes: flow_asset(&path)?,
                });
            }
            return Ok(Body::Multipart {
                fields: m
                    .fields
                    .iter()
                    .map(|(k, v)| (k.clone(), Tpl::literal(&v.as_text())))
                    .collect(),
                files,
                browser_compatible: m.browser_compatible.unwrap_or(true),
            });
        }
        if let Some(a) = body.as_array() {
            return Ok(Body::File(bytes::Bytes::from(
                a.iter()
                    .map(|v| v.as_u64().unwrap_or(0) as u8)
                    .collect::<Vec<_>>(),
            )));
        }
        return Ok(Body::Text(Tpl::literal(&scalar(
            body.get("text").unwrap_or(body),
        ))));
    }
    Ok(Body::None)
}

fn parse_duration(v: Option<&Value>) -> Result<Option<Duration>, String> {
    v.map(|v| {
        serde_json::from_value::<bt_plan::duration::Dur>(v.clone())
            .map(|d| d.0)
            .map_err(|e| e.to_string())
    })
    .transpose()
}

fn source_path(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(a)) => a.iter().map(scalar).collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    }
}

thread_local! {static FLOW_ASSETS:RefCell<std::collections::HashMap<std::path::PathBuf,bytes::Bytes>>=RefCell::default();}
fn flow_asset(path: &std::path::Path) -> Result<bytes::Bytes, String> {
    if let Some(bytes) = FLOW_ASSETS.with(|cache| cache.borrow().get(path).cloned()) {
        return Ok(bytes);
    }
    let bytes = bytes::Bytes::from(
        bt_plan::archive::read(path)
            .map_err(|e| format!("cannot read asset {}: {e}", path.display()))?,
    );
    FLOW_ASSETS.with(|cache| {
        let mut c = cache.borrow_mut();
        if c.len() >= 128 {
            c.clear();
        }
        c.insert(path.to_owned(), bytes.clone());
    });
    Ok(bytes)
}

pub(super) fn reset() {
    FLOW_ASSETS.with(|c| c.borrow_mut().clear());
    FLOW_SHAPES.with(|c| c.borrow_mut().clear());
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The flow of a plan whose profile has `base` as its base URL.
    fn program_with_base(base: &str) -> crate::Program {
        let dir = bt_test_support::TestDir::new("url-parse");
        let flow =
            bt_plan::json::script_flow(&bt_plan::json::flow_script("await vu.sleep('1ms');"));
        let plan = json!({
            "version": 3,
            "name": "urls",
            "profiles": {"p": {"default": true, "http": {"baseUrl": base}}},
            "flows": {"main": flow},
            "tests": {"t": {"duration": "1m", "flows": [{"flow": "main", "loops": 1}]}},
        });
        let loaded = bt_plan::from_json(&dir.join("plan.json"), &plan);
        crate::compile(&loaded).unwrap_or_else(|e| panic!("{e:?}: {:?}", loaded.diagnostics))
    }

    #[test]
    fn a_kept_address_is_what_a_full_parse_of_the_request_target_gives() {
        let bases = [
            "http://example.test",
            "https://example.test:8443/api/",
            "https://example.test:443",
            "http://example.test:80/base",
            "https://münchen.example/ü",
            "https://xn--mnchen-3ya.example",
            "http://[::1]:8080",
            "https://[2001:db8::1]/v1",
            "http://user:p%40ss@host.test:81/x",
            "https://EXAMPLE.Test/A/../b/./c",
            "http://127.0.0.1:18080",
            "http://0x7f.1",
            "http://example.test/a%2Fb?x=1#frag",
            "http://exa mple.test",
            "not a url",
            "",
        ];
        let paths = [
            "",
            "/",
            "/data",
            "data",
            "/request/42",
            "/a/./b/../c",
            "/%7Euser/a%20b",
            "/ü/日本",
            "/a b/c",
            "?x=1",
            "/p?q=1&r=%20#frag",
            "/p#frag",
            "/p?q=ü",
            ":81/p",
            "@other.test/p",
            "/\\back",
            "https://other.test/abs",
            "http://münchen.example:8080/x?y=z",
            "https://[::1]:9/abs",
            "http://user:pw@other.test",
            "https://",
            "//proto-relative.test/p",
            "/%zz",
            "/\t\n",
        ];
        let mut compared = 0;
        let mut rejected = 0;
        for base in bases {
            let program = program_with_base(base);
            let flow = &program.flows["main"].steps;
            for path in paths {
                for query in [
                    None,
                    Some(
                        json!({"a": "b c", "ü": 1, "k": null})
                            .as_object()
                            .unwrap()
                            .clone(),
                    ),
                ] {
                    let target = flow_target(flow, path, query.as_ref());
                    // What the old path sent: the address `flow_url` gives, parsed again.
                    let old = flow_url(flow, path, query.as_ref())
                        .map(|url| url::Url::parse(url.as_str()).unwrap());
                    let Ok(tpl) = target else {
                        assert!(old.is_err(), "{base:?} + {path:?}");
                        rejected += 1;
                        continue;
                    };
                    let old = old.unwrap();
                    let mut request = flow.template.clone();
                    request.url = tpl;
                    request.parsed_url = Default::default();
                    // First use parses and keeps nothing, the second keeps, the third reads it.
                    for use_number in 1..=3 {
                        let new = request.literal_url().expect("a literal address").unwrap();
                        assert_eq!(
                            new.as_str(),
                            old.as_str(),
                            "{base:?} + {path:?} #{use_number}"
                        );
                        assert_eq!(
                            format!("{new:?}"),
                            format!("{old:?}"),
                            "{base:?} + {path:?}"
                        );
                    }
                    // Copies of the request keep it, and the kept one does not leak into a
                    // request given another address.
                    let copy = request.clone();
                    assert_eq!(copy.literal_url().unwrap().unwrap().as_str(), old.as_str());
                    compared += 1;
                }
            }
        }
        assert!(compared > 100 && rejected > 10, "{compared} {rejected}");
    }

    #[test]
    fn rebinding_keeps_the_resolved_path_and_query_for_the_send() {
        let program = program_with_base("https://example.test");
        let flow = &program.flows["main"].steps;
        let mut request = flow.template.clone();
        for (path, value) in [("/a", "1"), ("/b", "1"), ("/b", "two words"), ("/a", "1")] {
            let query = json!({"q": value});
            let url = flow_url(flow, path, query.as_object()).unwrap();
            request.set_resolved_url(url.clone());
            assert_eq!(request.parsed_url.kept_text(), Some(url.as_str()));
            assert_eq!(request.literal_url().unwrap().unwrap(), url);
        }
    }

    #[test]
    fn an_address_that_is_not_a_url_is_reported_on_every_use() {
        let program = program_with_base("http://example.test");
        let mut request = program.flows["main"].steps.template.clone();
        request.url = Tpl::literal("http://exa mple.test/");
        let expected = format!(
            "`http://exa mple.test/` is not a valid URL: {}",
            url::Url::parse("http://exa mple.test/").unwrap_err()
        );
        for _ in 0..4 {
            assert_eq!(request.literal_url().unwrap().unwrap_err(), expected);
        }
    }

    #[test]
    fn a_kept_address_is_never_used_for_other_text() {
        let program = program_with_base("http://example.test");
        let mut request = program.flows["main"].steps.template.clone();
        request.url = Tpl::literal("http://first.test/a");
        for _ in 0..3 {
            request.literal_url().unwrap().unwrap();
        }
        assert!(request.parsed_url.kept_text().is_some());
        // Another address without a reset: every use gives the new one.
        request.url = Tpl::literal("http://second.test/b?x=1");
        for _ in 0..4 {
            let url = request.literal_url().unwrap().unwrap();
            assert_eq!(url.as_str(), "http://second.test/b?x=1");
        }
        // Not kept while the old one is in the way; after a reset it is.
        assert_eq!(
            request.parsed_url.kept_text().unwrap(),
            "http://first.test/a"
        );
        request.parsed_url = Default::default();
        for _ in 0..4 {
            let url = request.literal_url().unwrap().unwrap();
            assert_eq!(url.as_str(), "http://second.test/b?x=1");
        }
        assert_eq!(
            request.parsed_url.kept_text().unwrap(),
            "http://second.test/b?x=1"
        );
        // A copy keeps the text with the URL.
        let mut copy = request.clone();
        copy.url = Tpl::literal("http://third.test/");
        assert_eq!(
            copy.literal_url().unwrap().unwrap().as_str(),
            "http://third.test/"
        );
    }

    #[test]
    fn an_address_with_variable_parts_is_not_kept() {
        let program = program_with_base("https://${host}:8443");
        let flow = &program.flows["main"].steps;
        assert!(flow.base_tpl.is_some());
        let mut request = flow.template.clone();
        request.url = flow_target(flow, "/data", None).unwrap();
        for _ in 0..3 {
            assert!(request.literal_url().is_none());
        }
    }
}

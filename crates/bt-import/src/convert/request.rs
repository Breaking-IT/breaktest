//! HTTP samplers, HTTP Request Defaults and headers.

use super::*;

/// `scheme://host[:port]`, or `None` without a server name.
pub(super) fn origin(protocol: &str, domain: &str, port: &str) -> Option<String> {
    let domain = domain.trim();
    if domain.is_empty() {
        return None;
    }
    let protocol = if protocol.trim().is_empty() {
        "http"
    } else {
        protocol.trim()
    };
    let port = port.trim();
    let usual = port.is_empty()
        || port == "0"
        || (protocol.eq_ignore_ascii_case("http") && port == "80")
        || (protocol.eq_ignore_ascii_case("https") && port == "443");
    Some(if usual {
        format!("{}://{}", text(protocol), text(domain))
    } else {
        format!("{}://{}:{}", text(protocol), text(domain), text(port))
    })
}

/// The plan's name for a protocol version setting.
pub(super) fn version(setting: &str) -> Option<&'static str> {
    match setting.trim().trim_start_matches("HTTP/") {
        "1.1" | "1.0" => Some("1.1"),
        "2" | "2.0" => Some("2"),
        "3" => Some("3"),
        _ => None,
    }
}

pub(super) fn headers_of(element: &Element, list: &str) -> Vec<(String, String)> {
    element
        .elements(list)
        .map(|h| {
            (
                h.text("Header.name").to_owned(),
                h.text("Header.value").to_owned(),
            )
        })
        .filter(|(name, _)| !name.trim().is_empty())
        .collect()
}

/// Later headers replace earlier ones of the same name, whatever the case.
fn merged(headers: &[(String, String)]) -> Map<String, Value> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (name, value) in headers {
        match out
            .iter_mut()
            .find(|(known, _)| known.eq_ignore_ascii_case(name))
        {
            Some(entry) => *entry = (name.clone(), value.clone()),
            None => out.push((name.clone(), value.clone())),
        }
    }
    out.into_iter()
        .map(|(name, value)| (text(&name), json!(text(&value))))
        .collect()
}

pub(super) fn requests<'v>(value: &'v mut Value, out: &mut Vec<&'v mut Map<String, Value>>) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(|item| requests(item, out)),
        Value::Object(map) => {
            for (key, inner) in map.iter_mut() {
                if key == "request" && inner.is_object() {
                    out.push(inner.as_object_mut().expect("checked"));
                } else {
                    requests(inner, out);
                }
            }
        }
        _ => {}
    }
}

/// Moves the headers every request has, with the same value, out of the requests; returns
/// them for the profile's `headers`.
pub(super) fn factor_headers(flows: &mut Value) -> Map<String, Value> {
    let mut all = Vec::new();
    requests(flows, &mut all);
    if all.len() < 2 {
        return Map::new();
    }
    let headers = |request: &Map<String, Value>| {
        request
            .get("headers")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    };
    let mut shared = headers(all[0]);
    // Trace context must remain at the request site so replay can generate a span per call.
    if all.iter().any(|r| {
        r.get("headers")
            .and_then(Value::as_object)
            .is_some_and(|h| h.keys().any(|k| k.eq_ignore_ascii_case("traceparent")))
    }) {
        shared.retain(|name, _| {
            !name.eq_ignore_ascii_case("traceparent") && !name.eq_ignore_ascii_case("request-id")
        });
    }
    for request in &all[1..] {
        let own = headers(request);
        shared.retain(|name, value| {
            own.iter()
                .any(|(n, v)| n.eq_ignore_ascii_case(name) && v == value)
        });
    }
    for request in all {
        if let Some(Value::Object(own)) = request.get_mut("headers") {
            own.retain(|name, _| !shared.keys().any(|s| s.eq_ignore_ascii_case(name)));
            if own.is_empty() {
                request.shift_remove("headers");
            }
        }
    }
    shared
}

/// NeoLoad reaches codegen via JMX. The profile already owns universal headers.
/// Factor the remaining literal headers after inheritance and variable translation.
pub(crate) fn neoload_headers(plan: &mut Value) {
    use crate::har::headers::{kind, layers};
    use std::collections::BTreeMap;
    let mut all = Vec::new();
    requests(plan, &mut all);
    let mut headers = Vec::new();
    let mut kinds = Vec::new();
    let mut verbs = Vec::new();
    for request in &all {
        let own: BTreeMap<_, _> = request
            .get("headers")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(name, value)| {
                let value = value.as_str()?;
                let key = name.to_ascii_lowercase();
                if name.contains("${")
                    || value.contains("${")
                    || matches!(
                        key.as_str(),
                        "traceparent"
                            | "tracestate"
                            | "request-id"
                            | "authorization"
                            | "proxy-authorization"
                            | "cookie"
                    )
                {
                    return None;
                }
                Some((key, value.to_owned()))
            })
            .collect();
        let url = request
            .get("url")
            .or_else(|| request.get("path"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        kinds.push(kind(url, "", |name| {
            own.get(name)
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default()
        }));
        verbs.push(
            request
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("GET"),
        );
        headers.push(own);
    }
    // User Paths may have been recorded with different browsers. Keep each
    // repeated agent once, independently of the page and resource type.
    let mut agents = BTreeMap::<String, Vec<usize>>::new();
    for (i, own) in headers.iter_mut().enumerate() {
        if let Some(agent) = own.remove("user-agent") {
            agents.entry(agent).or_default().push(i);
        }
    }
    let (mut sets, mut chains) = layers(&headers, &kinds, &verbs);
    for (i, (agent, users)) in agents.into_iter().filter(|(_, u)| u.len() >= 2).enumerate() {
        for user in users {
            chains[user].push(sets.len());
        }
        sets.push((
            format!("user-agent-{}", i + 1),
            vec![("user-agent".into(), agent)],
        ));
    }
    if sets.is_empty() {
        return;
    }
    for (request, chain) in all.into_iter().zip(chains) {
        if chain.is_empty() {
            continue;
        }
        let inherited: BTreeMap<_, _> = chain
            .iter()
            .flat_map(|&i| sets[i].1.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .collect();
        if let Some(Value::Object(own)) = request.get_mut("headers") {
            own.retain(|name, value| {
                inherited
                    .get(name.to_ascii_lowercase().as_str())
                    .is_none_or(|v| value != *v)
            });
            if own.is_empty() {
                request.shift_remove("headers");
            }
        }
        request.insert(
            "useHeaders".into(),
            chain.iter().map(|&i| json!(sets[i].0)).collect(),
        );
    }
    plan["shared"]["headers"] = sets
        .into_iter()
        .map(|(name, set)| (name, json!(set.into_iter().collect::<BTreeMap<_, _>>())))
        .collect();
}

struct Argument {
    name: String,
    value: String,
    encode: bool,
}

fn unreserved(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
}

fn form_encode(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        match b {
            b if b.is_ascii_alphanumeric() || b"-._*".contains(&b) => out.push(b as char),
            b' ' => out.push('+'),
            b => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The arguments as a `name: value` table, when that sends the same bytes: names are unique
/// and every value is either encoded by JMeter too or needs no encoding.
fn table(arguments: &[Argument]) -> Option<Map<String, Value>> {
    let mut out = Map::new();
    for argument in arguments {
        let representable = !argument.name.is_empty()
            && unreserved(&argument.name)
            && (argument.encode || unreserved(&argument.value))
            && !out.contains_key(&argument.name);
        if !representable {
            return None;
        }
        out.insert(argument.name.clone(), json!(text(&argument.value)));
    }
    Some(out)
}

/// An argument JMeter encodes: its text encoded now, and each `${…}` in it encoded when it
/// is filled in, as JMeter encodes the value it sends (`${__urlencode(…)}`).
fn encode_argument(value: &str) -> String {
    let mut out = String::new();
    let mut rest = value;
    while let Some(start) = rest.find("${") {
        let mut depth = 0usize;
        let end = rest[start..].char_indices().find_map(|(i, c)| {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(start + i + 1);
                    }
                }
                _ => {}
            }
            None
        });
        let Some(end) = end else { break };
        out.push_str(&form_encode(&rest[..start]));
        out.push_str(&format!("${{__urlencode({})}}", &rest[start..end]));
        rest = &rest[end..];
    }
    out.push_str(&form_encode(rest));
    out
}

/// The arguments as they go on the wire: `a=b&c=d`.
fn pairs(arguments: &[Argument]) -> String {
    arguments
        .iter()
        .map(|a| {
            let (name, value) = if a.encode {
                (encode_argument(&a.name), encode_argument(&a.value))
            } else {
                (a.name.clone(), a.value.clone())
            };
            if name.is_empty() {
                value
            } else {
                format!("{name}={value}")
            }
        })
        .collect::<Vec<_>>()
        .join("&")
}

impl Converter<'_> {
    pub(super) fn http_defaults(&mut self, element: &Element, scope: &mut Scope) {
        if !element
            .props
            .iter()
            .any(|(name, _)| name.starts_with("HTTPSampler.") || name.starts_with("HTTPsampler."))
        {
            return self.other(element);
        }
        let http = &mut scope.http;
        http.follow_redirects = element.flag("HTTPSampler.follow_redirects", http.follow_redirects);
        http.auto_redirects = element.flag("HTTPSampler.auto_redirects", http.auto_redirects);
        for (field, name) in [
            (&mut http.protocol, "HTTPSampler.protocol"),
            (&mut http.domain, "HTTPSampler.domain"),
            (&mut http.port, "HTTPSampler.port"),
            (&mut http.connect_timeout, "HTTPSampler.connect_timeout"),
            (&mut http.response_timeout, "HTTPSampler.response_timeout"),
            (&mut http.encoding, "HTTPSampler.contentEncoding"),
            (&mut http.version, "HTTPSampler.http_protocol"),
        ] {
            if let Some(value) = element.given(name) {
                *field = value.to_owned();
            }
        }
        scope
            .headers
            .extend(headers_of(element, "HTTPSampler.headers"));
        let mut notes = Vec::new();
        if element
            .element("HTTPsampler.Arguments")
            .is_some_and(|a| a.elements("Arguments.arguments").next().is_some())
        {
            notes.push("default parameters are not added to the requests");
        }
        if element.given("HTTPSampler.path").is_some() {
            notes.push("the default path is not applied");
        }
        let mut transport_notes = Vec::new();
        transport(element, &mut scope.request_settings, &mut transport_notes);
        let mut notes: Vec<String> = notes.into_iter().map(str::to_owned).collect();
        notes.extend(transport_notes);
        self.record(
            element,
            if notes.is_empty() {
                Outcome::Converted
            } else {
                Outcome::Review(notes.join("; "))
            },
        );
    }

    pub(super) fn request(&mut self, element: &Element, outer: &Scope) -> Vec<Value> {
        let protocol = element
            .text("HTTPSampler.protocol")
            .trim()
            .to_ascii_lowercase();
        if !matches!(protocol.as_str(), "" | "http" | "https") && !protocol.contains("${") {
            self.record(
                element,
                Outcome::Unsupported(format!("`{protocol}:` requests are not HTTP")),
            );
            return Vec::new();
        }
        let mut scope = outer.clone();
        scope.throttles.clear();
        scope
            .headers
            .extend(headers_of(element, "HTTPSampler.headers"));
        self.path.push(element.name.clone());
        self.collect(&element.children, &mut scope);
        for child in &element.children {
            if !matches!(
                kind(&child.class),
                Kind::Config
                    | Kind::Timer
                    | Kind::PreProcessor
                    | Kind::PostProcessor
                    | Kind::Assertion
            ) {
                if child.enabled {
                    self.other(child)
                } else {
                    self.report.disabled(&child.class)
                }
            }
        }
        self.path.pop();

        let mut notes: Vec<String> = Vec::new();
        let mut request = scope.request_settings.clone();
        transport(element, &mut request, &mut notes);

        // Removed again after correlation (`correlate::recorded`).
        let exchange = element.text("BreakTest.recording.exchangeId").trim();
        if !exchange.is_empty() {
            request.insert(super::correlate::EXCHANGE.into(), json!(exchange));
        }
        let method = element
            .given("HTTPSampler.method")
            .unwrap_or("GET")
            .trim()
            .to_ascii_uppercase();
        if method != "GET" {
            request.insert("method".into(), json!(method));
        }

        // Where it goes.
        let pick = |own: &str, inherited: &str| {
            if own.trim().is_empty() {
                inherited.to_owned()
            } else {
                own.to_owned()
            }
        };
        let raw_path = element.text("HTTPSampler.path").trim().to_owned();
        // A sampler named after its address should aggregate across recordings. Keep
        // descriptive sampler labels (including deliberate JMeter expressions) intact.
        let label = text(&element.name);
        let name = if label.is_empty() || element.name.trim() == raw_path {
            bt_plan::request_name::request_name(&text(&raw_path)).name
        } else {
            label
        };
        request.insert("name".into(), json!(name));
        let own_origin = origin(
            &pick(element.text("HTTPSampler.protocol"), &scope.http.protocol),
            &pick(element.text("HTTPSampler.domain"), &scope.http.domain),
            &pick(element.text("HTTPSampler.port"), &scope.http.port),
        );
        let absolute = raw_path.starts_with("http://") || raw_path.starts_with("https://");
        let mut target = if absolute || raw_path.starts_with('/') || raw_path.starts_with("${") {
            text(&raw_path)
        } else {
            format!("/{}", text(&raw_path))
        };
        let key = if absolute {
            "url"
        } else {
            match (&own_origin, &self.base) {
                (Some(own), Some(base)) if own != base => {
                    target = format!("{own}{target}");
                    "url"
                }
                (Some(own), None) => {
                    target = format!("{own}{target}");
                    "url"
                }
                (None, None) => {
                    notes.push(
                        "the request has no server name and the plan has no default one".into(),
                    );
                    "path"
                }
                _ => "path",
            }
        };

        // What it sends.
        let arguments: Vec<Argument> = element
            .element("HTTPsampler.Arguments")
            .map(|list| {
                list.elements("Arguments.arguments")
                    .map(|a| Argument {
                        name: a.text("Argument.name").to_owned(),
                        value: a.text("Argument.value").to_owned(),
                        encode: a.flag("HTTPArgument.always_encode", false),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let files: Vec<&Element> = element
            .element("HTTPsampler.Files")
            .map(|list| list.elements("HTTPFileArgs.files").collect())
            .unwrap_or_default();
        let sends_body = matches!(method.as_str(), "POST" | "PUT" | "PATCH");
        let mut query = None;
        let mut body = None;
        let mut form_header = false;
        if element.flag("HTTPSampler.postBodyRaw", false) {
            let raw: String = arguments.iter().map(|a| a.value.as_str()).collect();
            if !raw.is_empty() {
                body = Some(json!(text(&raw)));
            }
        } else if sends_body
            && (element.flag("HTTPSampler.DO_MULTIPART_POST", false)
                || files.iter().any(|f| f.given("File.paramname").is_some()))
        {
            let mut multipart = Map::new();
            match table(&arguments) {
                Some(fields) if !fields.is_empty() => {
                    multipart.insert("fields".into(), Value::Object(fields));
                }
                Some(_) => {}
                None => notes
                    .push("multipart fields with repeated or unusual names were left out".into()),
            }
            let uploads: Vec<Value> = files
                .iter()
                .map(|f| {
                    let mut upload = Map::new();
                    upload.insert("name".into(), json!(text(f.text("File.paramname"))));
                    upload.insert(
                        "file".into(),
                        json!(self.file(f.text("File.path"), "files", &mut notes)),
                    );
                    if let Some(mime) = f.given("File.mimetype") {
                        upload.insert("contentType".into(), json!(text(mime)));
                    }
                    Value::Object(upload)
                })
                .collect();
            if !uploads.is_empty() {
                multipart.insert("files".into(), Value::Array(uploads));
            }
            if element.flag("HTTPSampler.BROWSER_COMPATIBLE_MULTIPART", false) {
                multipart.insert("browserCompatible".into(), json!(true));
            }
            body = Some(json!({ "multipart": multipart }));
        } else if sends_body && arguments.is_empty() && files.len() == 1 {
            body =
                Some(json!({ "file": self.file(files[0].text("File.path"), "files", &mut notes) }));
        } else if sends_body && !arguments.is_empty() {
            match table(&arguments) {
                Some(fields) => body = Some(json!({ "form": fields })),
                None => {
                    body = Some(json!(text(&pairs(&arguments))));
                    form_header = true;
                }
            }
        } else if !arguments.is_empty() {
            match table(&arguments) {
                Some(fields) => query = Some(fields),
                None => {
                    target.push(if target.contains('?') { '&' } else { '?' });
                    target.push_str(&text(&pairs(&arguments)));
                }
            }
        }
        request.insert(key.into(), json!(target));
        if let Some(query) = query {
            request.insert("query".into(), Value::Object(query));
        }

        if !element.flag("HTTPSampler.use_keepalive", true) {
            scope.headers.push(("Connection".into(), "close".into()));
        }
        let mut headers = merged(&scope.headers);
        if form_header
            && !headers
                .keys()
                .any(|name| name.eq_ignore_ascii_case("content-type"))
        {
            headers.insert(
                "Content-Type".into(),
                json!("application/x-www-form-urlencoded"),
            );
        }
        if !headers.is_empty() {
            request.insert("headers".into(), Value::Object(headers));
        }
        if let Some(body) = body {
            request.insert("body".into(), body);
        }

        // How it behaves.
        let follows = element.flag("HTTPSampler.follow_redirects", scope.http.follow_redirects)
            || element.flag("HTTPSampler.auto_redirects", scope.http.auto_redirects);
        // Resolve both JMeter flags before removing settings identical to the profile.
        request.insert("followRedirects".into(), json!(follows));
        for (key, name, inherited) in [
            (
                "connectTimeout",
                "HTTPSampler.connect_timeout",
                &outer.http.connect_timeout,
            ),
            (
                "timeout",
                "HTTPSampler.response_timeout",
                &outer.http.response_timeout,
            ),
        ] {
            if let Some(own) = element
                .given(name)
                .filter(|own| own.trim() != inherited.trim() && own.trim() != "0")
            {
                match millis(own) {
                    Some(value) => {
                        request.insert(key.into(), json!(value));
                    }
                    None => notes.push(format!("{key} `{own}` is not a number of milliseconds")),
                }
            }
        }
        if let Some(encoding) = element
            .given("HTTPSampler.contentEncoding")
            .filter(|e| !e.eq_ignore_ascii_case("utf-8"))
        {
            if encoding_rs::Encoding::for_label(encoding.trim().as_bytes()).is_some() {
                request.insert("encoding".into(), json!(text(encoding.trim())));
            } else {
                notes.push(format!(
                    "`{encoding}` is not a character set; UTF-8 is used"
                ));
            }
        }
        if let Some(own) = element
            .given("HTTPSampler.http_protocol")
            .and_then(version)
            .filter(|own| Some(*own) != version(&outer.http.version))
        {
            request.insert("version".into(), json!(own));
        }
        if element.flag("HTTPSampler.image_parser", false) {
            notes.push("embedded resources are not fetched".into());
        }

        // What happens around it.
        if !scope.before.is_empty() {
            request.insert("before".into(), Value::Array(scope.before.clone()));
        }
        if !scope.after.is_empty() || !scope.assert_hooks.is_empty() {
            request.insert(
                "after".into(),
                Value::Array(
                    scope
                        .after
                        .iter()
                        .chain(&scope.assert_hooks)
                        .cloned()
                        .collect(),
                ),
            );
        }
        if !scope.extract.is_empty() {
            request.insert(
                "extract".into(),
                Value::Object(scope.extract.iter().cloned().collect()),
            );
        }
        if !scope.asserts.is_empty() {
            request.insert("assert".into(), Value::Array(scope.asserts.clone()));
        }

        self.report.requests += 1;
        self.record(
            element,
            if notes.is_empty() {
                Outcome::Converted
            } else {
                Outcome::Review(notes.join("; "))
            },
        );
        // A rate limit inside the sampler applies to it alone.
        let mut steps: Vec<Value> = std::mem::take(&mut scope.throttles)
            .into_iter()
            .map(throttle_step)
            .collect();
        steps.extend(scope.timers.iter().map(|pause| json!({ "think": pause })));
        steps.push(json!({ "request": request }));
        if !scope.restore.is_empty() {
            steps.push(
                json!({ "set": scope.restore.iter().cloned().collect::<Map<String, Value>>() }),
            );
            // One step, so that inside a parallel block the `set` still follows the request.
            return vec![json!({ "group": { "name": text(&element.name), "steps": steps } })];
        }
        steps
    }
}

/// Sampler transport properties, also inherited from HTTP Request Defaults.
fn transport(element: &Element, request: &mut Map<String, Value>, notes: &mut Vec<String>) {
    if let Some(host) = element.given("HTTPSampler.proxyHost") {
        let scheme = element.given("HTTPSampler.proxyScheme").unwrap_or("http");
        let port = element.given("HTTPSampler.proxyPort").unwrap_or("8080");
        if scheme != "http"
            || host.contains("${")
            || port.parse::<u16>().is_err()
            || element.text("HTTPSampler.proxyUser").contains("${")
            || element.text("HTTPSampler.proxyPass").contains("${")
        {
            notes
                .push("proxy needs review: only literal HTTP proxy addresses are supported".into());
        } else {
            let mut proxy = Map::new();
            proxy.insert("url".into(), json!(format!("http://{host}:{port}")));
            for (key, prop) in [
                ("username", "HTTPSampler.proxyUser"),
                ("password", "HTTPSampler.proxyPass"),
            ] {
                if let Some(value) = element.given(prop) {
                    proxy.insert(key.into(), json!(text(value)));
                }
            }
            request.insert("proxy".into(), Value::Object(proxy));
        }
    }
    if let Some(source) = element.given("HTTPSampler.ipSource") {
        if element.text("HTTPSampler.ipSourceType").trim().is_empty()
            || element.text("HTTPSampler.ipSourceType") == "0"
        {
            if source.parse::<std::net::IpAddr>().is_ok() {
                request.insert("sourceAddress".into(), json!(source));
            } else {
                notes.push(
                    "source address must be a literal IP; host/interface names need review".into(),
                );
            }
        } else {
            notes.push(
                "source interface selection needs review; sourceAddress requires an IP".into(),
            );
        }
    }
    if let Some(mode) = element.given("HTTPSampler.responseProcessingMode") {
        match mode {
            "STORE_COMPRESSED"
            | "response_processing_store_compressed"
            | "FETCH_AND_DISCARD"
            | "response_processing_fetch_discard"
            | "STORE_ON_ERROR"
            | "response_processing_store_on_error" => {}
            _ => notes.push(
                "response processing mode is unsupported (MD5 response modes are out of scope)"
                    .into(),
            ),
        }
    }
    match element.text("Sampler.ignore_policy") {
        "" => {}
        "on_success" => {
            request.insert("report".into(), json!("onError"));
        }
        "always" => {
            request.insert("report".into(), json!("never"));
        }
        _ => notes.push("unknown sampler ignore policy; review reporting".into()),
    }
}
impl Converter<'_> {
    /// Resolve managers to request scope, preserving different settings in sibling groups.
    pub(super) fn request_manager(&mut self, element: &Element, scope: &mut Scope) {
        let mut notes: Vec<String> = Vec::new();
        match element.class.as_str() {
            "DNSCacheManager" => {
                let mut hosts = scope
                    .request_settings
                    .get("hosts")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                for host in element.elements("DNSCacheManager.hosts") {
                    let name = host.text("StaticHost.Name");
                    let address = host.text("StaticHost.Address");
                    if address.parse::<std::net::IpAddr>().is_ok() {
                        hosts.insert(name.into(), json!(address));
                    } else {
                        notes.push("DNS static-host entry needs a literal IP address".into());
                    }
                }
                if !hosts.is_empty() {
                    scope
                        .request_settings
                        .insert("hosts".into(), Value::Object(hosts));
                }
                if element.flag("DNSCacheManager.isCustomResolver", false)
                    || !element.list("DNSCacheManager.servers").is_empty()
                {
                    notes.push(
                        "custom DNS resolvers are not supported; fixed hosts were retained".into(),
                    );
                }
                if element.flag("DNSCacheManager.clearEachIteration", false) {
                    notes.push(
                        "DNS cache clearing each iteration needs review; DNS is cached per worker"
                            .into(),
                    );
                }
            }
            "AuthManager" => {
                let mut auth = Vec::new();
                for item in element.elements("AuthManager.auth_list") {
                    let mechanism = item.text("Authorization.mechanism");
                    let domain = item.text("Authorization.domain");
                    let mapped = match mechanism {
                        "NTLM" => Some("ntlm"),
                        "" | "BASIC_DIGEST" | "DIGEST" if !domain.is_empty() => {
                            notes.push("domain credentials were mapped to NTLM; verify the server's challenge".into());
                            Some("ntlm")
                        }
                        "" | "BASIC" => Some("basic"),
                        "DIGEST" => Some("digest"),
                        "BASIC_DIGEST" => {
                            notes.push("legacy BASIC_DIGEST was mapped to basic; verify the server's challenge".into());
                            Some("basic")
                        }
                        _ => None,
                    };
                    if let Some(mechanism) = mapped {
                        let mut value = json!({"url":text(item.text("Authorization.url")),"username":text(item.text("Authorization.username")),"password":text(item.text("Authorization.password"))});
                        if mechanism != "basic" {
                            value["mechanism"] = json!(mechanism);
                        }
                        if mechanism == "ntlm" && !domain.is_empty() {
                            value["domain"] = json!(text(domain));
                        }
                        auth.push(value);
                    } else {
                        notes.push("authorization mechanism needs review; Basic, Digest and NTLM are supported".into());
                    }
                    if (!domain.is_empty() && mapped != Some("ntlm"))
                        || !item.text("Authorization.realm").is_empty()
                    {
                        notes.push("authorization domain/realm restrictions need review".into());
                    }
                }
                // JMeter's manager is a registry of each thread: the user registers the
                // credentials once where the scope starts, and its requests under their URLs
                // carry them (`vu.auth.add`).
                if !auth.is_empty() {
                    scope.data_steps.push(json!({ "auth": auth }));
                }
                if element.flag("AuthManager.clearEachIteration", false) {
                    notes.push(
                        "clearing cached Digest challenges each iteration needs review".into(),
                    );
                }
            }
            _ => unreachable!(),
        }
        self.record(
            element,
            if notes.is_empty() {
                Outcome::Converted
            } else {
                Outcome::Review(notes.join("; "))
            },
        );
    }
}

#[test]
fn shared_trace_headers_stay_on_jmeter_requests() {
    let request =
        json!({"request":{"headers":{"TraceParent":"group", "Request-ID":"id", "Accept":"*/*"}}});
    let mut flows = json!([request, request]);
    let profile = factor_headers(&mut flows);
    assert_eq!(json!(profile), json!({"Accept":"*/*"}));
    for step in flows.as_array().unwrap() {
        assert_eq!(
            step["request"]["headers"],
            json!({"TraceParent":"group","Request-ID":"id"})
        );
    }
}

#[test]
fn neoload_header_sets_preserve_parallel_overrides_and_omissions() {
    let scripts: Vec<_> = (0..5)
        .map(|i| {
            json!({"request":{
                "path":format!("/{i}.js"),
                "headers":{
                    "User-Agent": if i<3 {"A"} else {"B"},
                    "Sec-Fetch-Dest":"script",
                    "Sec-Fetch-Mode":if i==4 {"no-cors"} else {"cors"},
                    "Referer":"https://example.test/",
                    "X-Token":"${token}",
                    "Traceparent":"recorded",
                }
            }})
        })
        .collect();
    let mut plan = json!({
        "flows":{"browse":{"steps":[{"parallel":scripts},{"request":{"path":"/empty"}}]}},
        "shared":{"transactions":{"page":{"steps":[{"request":{"path":"/","headers":{"user-agent":"A"}}}]}}}
    });
    neoload_headers(&mut plan);
    let sets = &plan["shared"]["headers"];
    assert_eq!(
        sets.as_object()
            .unwrap()
            .values()
            .filter(|s| s.get("user-agent").is_some())
            .count(),
        2
    );
    let steps = &plan["flows"]["browse"]["steps"];
    assert!(steps[1]["request"].get("useHeaders").is_none());
    for (before, after) in scripts.iter().zip(steps[0]["parallel"].as_array().unwrap()) {
        let req = &after["request"];
        let own = &req["headers"];
        assert_eq!(own["X-Token"], "${token}");
        assert_eq!(own["Traceparent"], "recorded");
        assert!(own.get("User-Agent").is_none());
        assert!(own.get("Referer").is_none());
        let mut sent = Map::new();
        for name in req["useHeaders"].as_array().unwrap() {
            sent.extend(sets[name.as_str().unwrap()].as_object().unwrap().clone());
        }
        let lower = |headers: &Value| {
            headers
                .as_object()
                .unwrap()
                .iter()
                .map(|(n, v)| (n.to_ascii_lowercase(), v.clone()))
                .collect::<Map<_, _>>()
        };
        sent.extend(lower(own));
        assert_eq!(sent, lower(&before["request"]["headers"]));
    }
    let page = &plan["shared"]["transactions"]["page"]["steps"][0]["request"];
    assert_eq!(page["useHeaders"].as_array().unwrap().len(), 1);
    assert_eq!(
        sets[page["useHeaders"][0].as_str().unwrap()],
        json!({"user-agent":"A"})
    );
}

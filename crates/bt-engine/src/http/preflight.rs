//! CORS request headers for a bodyless OPTIONS exchange (Fetch, CORS-preflight fetch).
use super::*;
use http::header::{
    ACCEPT, ACCESS_CONTROL_REQUEST_HEADERS, ACCESS_CONTROL_REQUEST_METHOD, ORIGIN, REFERER,
    USER_AGENT,
};
use std::collections::BTreeSet;

pub(crate) struct PreflightCors {
    origin: Option<HeaderValue>,
    request_headers: Option<HeaderValue>,
}

impl PreflightCors {
    pub(crate) fn parse(value: &serde_json::Value) -> Result<Self, String> {
        let recorded: bt_plan::model::PreflightCors = serde_json::from_value(value.clone())
            .map_err(|e| format!("invalid preflightCors: {e}"))?;
        let origin = recorded
            .origin
            .map(|s| HeaderValue::from_str(&s))
            .transpose()
            .map_err(|_| "invalid preflightCors.origin".to_owned())?;
        let names = recorded
            .request_headers
            .iter()
            .map(|s| {
                HeaderName::from_bytes(s.as_bytes())
                    .map(|name| name.as_str().to_owned())
                    .map_err(|_| format!("invalid preflightCors.requestHeaders name: {s:?}"))
            })
            .collect::<Result<BTreeSet<_>, _>>()?;
        let request_headers = (!names.is_empty()).then(|| {
            HeaderValue::from_str(&names.into_iter().collect::<Vec<_>>().join(","))
                .expect("validated header names")
        });
        Ok(Self {
            origin,
            request_headers,
        })
    }
}

pub(super) fn headers(
    main: &Prepared,
    flow_base: &str,
    cors: Option<&PreflightCors>,
) -> Vec<(HeaderName, HeaderValue)> {
    let get = |name: &HeaderName| {
        main.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, v)| v)
    };
    let origin = cors
        .and_then(|c| c.origin.as_ref())
        .or_else(|| get(&ORIGIN))
        .cloned()
        .unwrap_or_else(|| {
            let origin = get(&REFERER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| Url::parse(v).ok())
                .or_else(|| Url::parse(flow_base).ok())
                .map_or_else(|| "null".to_owned(), |u| u.origin().ascii_serialization());
            HeaderValue::from_str(&origin).expect("serialized URL origin")
        });
    let mut headers = vec![
        (ORIGIN, origin),
        (
            ACCESS_CONTROL_REQUEST_METHOD,
            HeaderValue::from_str(main.method.as_str()).expect("HTTP method token"),
        ),
        (ACCEPT, HeaderValue::from_static("*/*")),
    ];
    for name in [REFERER, USER_AGENT] {
        if let Some(value) = get(&name) {
            headers.push((name, value.clone()));
        }
    }

    if let Some(cors) = cors {
        if let Some(value) = &cors.request_headers {
            headers.push((ACCESS_CONTROL_REQUEST_HEADERS, value.clone()));
        }
        return headers;
    }

    let mut unsafe_names = BTreeSet::new();
    let mut safe_names = Vec::new();
    let mut safe_bytes = 0;
    for (name, value) in &main.headers {
        let name = name.as_str();
        if browser_header(name) {
            continue;
        }
        if safelisted(name, value.as_bytes()) {
            safe_bytes += value.as_bytes().len();
            safe_names.push(name);
        } else {
            unsafe_names.insert(name);
        }
    }
    if safe_bytes > 1024 {
        unsafe_names.extend(safe_names);
    }
    if !unsafe_names.is_empty() {
        let names = unsafe_names.into_iter().collect::<Vec<_>>().join(",");
        headers.push((
            ACCESS_CONTROL_REQUEST_HEADERS,
            HeaderValue::from_str(&names).expect("HTTP header names"),
        ));
    }
    headers
}

fn browser_header(name: &str) -> bool {
    name.starts_with("sec-")
        || name.starts_with("proxy-")
        || matches!(
            name,
            "accept-charset"
                | "accept-encoding"
                | "access-control-request-headers"
                | "access-control-request-method"
                | "connection"
                | "content-length"
                | "cookie"
                | "cookie2"
                | "date"
                | "dnt"
                | "expect"
                | "host"
                | "keep-alive"
                | "origin"
                | "permissions-policy"
                | "referer"
                | "te"
                | "trailer"
                | "transfer-encoding"
                | "upgrade"
                | "user-agent"
                | "via"
        )
}

fn safelisted(name: &str, value: &[u8]) -> bool {
    if value.len() > 128 {
        return false;
    }
    let unsafe_byte = |&b: &u8| {
        (b < 0x20 && b != b'\t') || b == 0x7f || b"\"():<>?@[\\]{}".contains(&b) || b == 0x60
    };
    match name {
        "accept" => !value.iter().any(unsafe_byte),
        "accept-language" | "content-language" => value
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b" *,-.;=".contains(b)),
        "content-type" if !value.iter().any(unsafe_byte) => {
            let essence = value
                .split(|b| *b == b';')
                .next()
                .unwrap_or_default()
                .trim_ascii();
            [
                b"application/x-www-form-urlencoded".as_slice(),
                b"multipart/form-data",
                b"text/plain",
            ]
            .iter()
            .any(|mime| essence.eq_ignore_ascii_case(mime))
        }
        "range" => std::str::from_utf8(value)
            .ok()
            .and_then(|v| v.strip_prefix("bytes="))
            .and_then(|v| v.split_once('-'))
            .is_some_and(|(start, end)| {
                !start.is_empty()
                    && start.bytes().all(|b| b.is_ascii_digit())
                    && end.bytes().all(|b| b.is_ascii_digit())
                    && (end.is_empty()
                        || start
                            .parse::<u64>()
                            .ok()
                            .zip(end.parse::<u64>().ok())
                            .is_some_and(|(a, b)| a <= b))
            }),
        _ => false,
    }
}

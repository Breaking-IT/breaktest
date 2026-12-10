//! Native responses and their JavaScript handles: registered, read field by field, released.

use super::*;

pub struct HttpRequestSnapshot {
    method: http::Method,
    url: String,
    headers: FlatHeaders,
    body: Option<Bytes>,
}
impl HttpRequestSnapshot {
    pub fn new(request: &crate::http::Prepared) -> Self {
        Self {
            method: request.method.clone(),
            url: request.url.to_string(),
            headers: FlatHeaders::from_pairs(
                request.headers.iter().map(|(name, value)| (name, value)),
            ),
            body: Some(request.body.clone()),
        }
    }
    fn holds_body(&self) -> bool {
        self.body.as_ref().is_some_and(|body| !body.is_empty())
    }
    fn retained_size(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.url.len()
            + self.headers.retained_size()
            + self.body.as_ref().map_or(0, Bytes::len)
    }
}

pub struct NativeResponse {
    pub request: Option<Box<HttpRequestSnapshot>>,
    pub status: u16,
    pub duration: f64,
    pub ok: bool,
    pub latency: f64,
    pub size: u64,
    pub headers: FlatHeaders,
    pub body: Option<Bytes>,
    /// Why a body the script could otherwise read was not kept.
    pub body_unavailable: Option<String>,
    pub read_once: bool,
    /// Each extracted name that has a value.
    pub extracted: HashMap<String, Extracted>,
}
impl NativeResponse {
    pub(super) fn retained_size(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.body.as_ref().map_or(0, |b| b.len())
            + self.body_unavailable.as_ref().map_or(0, String::len)
            + self.headers.retained_size()
            + self.request.as_ref().map_or(0, |r| r.retained_size())
            + self
                .extracted
                .iter()
                .map(|(k, v)| k.len() + v.len() + 64)
                .sum::<usize>()
    }
}
/// Response headers copied for a handle into one buffer: one allocation, not one per value.
#[derive(Default)]
pub struct FlatHeaders {
    bytes: Vec<u8>,
    /// Per header, in the map's order: where its name ends and where its value ends.
    ends: Vec<(u32, u32)>,
}
impl FlatHeaders {
    pub fn new(map: &http::HeaderMap) -> Self {
        Self::from_pairs(map.iter())
    }
    fn from_pairs<'a>(
        pairs: impl Iterator<Item = (&'a http::HeaderName, &'a http::HeaderValue)>,
    ) -> Self {
        let mut bytes = Vec::with_capacity(256);
        let mut ends = Vec::with_capacity(pairs.size_hint().0);
        for (name, value) in pairs {
            bytes.extend_from_slice(name.as_str().as_bytes());
            let name_end = bytes.len() as u32;
            bytes.extend_from_slice(value.as_bytes());
            ends.push((name_end, bytes.len() as u32));
        }
        Self { bytes, ends }
    }
    /// The first value of a header, as `HeaderMap::get(name)` and `HeaderValue::to_str` give it:
    /// names compare without case, and a value that is not visible ASCII is none.
    pub fn get(&self, name: &str) -> Option<&str> {
        let mut start = 0;
        for &(name_end, value_end) in &self.ends {
            let (name_end, value_end) = (name_end as usize, value_end as usize);
            if self.bytes[start..name_end].eq_ignore_ascii_case(name.as_bytes()) {
                let value = &self.bytes[name_end..value_end];
                if !value.iter().all(|&b| b == b'\t' || (32..127).contains(&b)) {
                    return None;
                }
                return std::str::from_utf8(value).ok();
            }
            start = value_end;
        }
        None
    }
    fn retained_size(&self) -> usize {
        self.bytes.len() + 64 * self.ends.len()
    }
}
/// The JavaScript object of a response: not made yet, held until the scope closes, or weak.
pub(super) enum Handle {
    Pending,
    Scoped,
    Weak(v8::Weak<v8::Object>),
}
/// Handles a scope keeps without a weak handle before it tracks them weakly again.
const UNTRACKED_HANDLES: usize = 1024;
pub(super) struct ResponseEntry {
    pub(super) payload: Rc<RefCell<Option<NativeResponse>>>,
    pub(super) handle: Handle,
    /// Whether its size was reported to V8 as external memory.
    pub(super) external: bool,
}
fn body_unavailable(response: &NativeResponse) -> String {
    match &response.body_unavailable {
        Some(reason) => format!("BodyUnavailableError: {reason}"),
        None => "BodyUnavailableError: response body is unavailable".into(),
    }
}
fn response_error(scope: &mut v8::PinScope, message: &str) {
    let function = global_function(scope, "__flowError");
    let message = v8::String::new(scope, message).unwrap();
    let undef = v8::undefined(scope).into();
    if let Some(error) = function.call(scope, undef, &[message.into()]) {
        scope.throw_exception(error);
    }
}
pub(in crate::script) fn read_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else {
        return response_error(scope, "ResponseExpiredError: response scope ended");
    };
    let id = args.get(0).number_value(scope).unwrap_or(-1.0) as u64;
    // The field is a number the prelude passes; only header and extract have a key.
    let field = index_arg(&args, 1);
    let key = if matches!(field, 7 | 8 | 14) {
        host::arg(scope, &args, 2)
    } else {
        String::new()
    };
    let (payload, _root) = {
        let responses = ops.responses.borrow();
        let Some(entry) = responses.get(&id) else {
            return response_error(scope, "ResponseExpiredError: response scope ended");
        };
        // Root the receiver during allocations in this callback. A weak finalizer must
        // never race a borrow of the native payload it owns.
        let _root = match &entry.handle {
            Handle::Weak(handle) => match handle.to_local(scope) {
                Some(root) => Some(root),
                None => {
                    return response_error(scope, "ResponseExpiredError: response was collected");
                }
            },
            Handle::Scoped => None,
            Handle::Pending => {
                return response_error(scope, "ResponseExpiredError: response was collected");
            }
        };
        (entry.payload.clone(), _root)
    };
    let mut payload = payload.borrow_mut();
    let Some(response) = payload.as_mut() else {
        return response_error(scope, "ResponseExpiredError: response was collected");
    };
    // A proven one-time bytes() read may take ownership just like takeBytes().
    let field = if field == 10 && response.read_once {
        11
    } else {
        field
    };
    match field {
        0 => rv.set(v8::Boolean::new(scope, true).into()),
        1 => rv.set(v8::Boolean::new(scope, response.ok).into()),
        2 => rv.set(v8::Number::new(scope, response.latency).into()),
        3 => rv.set(v8::Number::new(scope, response.size as f64).into()),
        4 => rv.set(v8::Integer::new(scope, response.status.into()).into()),
        5 => rv.set(v8::Number::new(scope, response.duration).into()),
        6 | 11 => {
            if let Some(body) = response.body.take() {
                ops.retained_bytes
                    .set(ops.retained_bytes.get().saturating_sub(body.len()));
                // A response with a body is always weak and reported.
                scope.adjust_amount_of_external_allocated_memory(-(body.len() as i64));
                if field == 11 {
                    // Bytes hands its allocation to Vec when uniquely owned (UDP).
                    // Shared HTTP bodies are copied before exposing mutable JS memory.
                    rv.set(host::bytes_value(scope, body.into()));
                }
            } else if field == 11 {
                response_error(scope, &body_unavailable(response));
            }
        }
        7 => {
            if let Some(value) = response.extracted.get(&key)
                && let Some(value) = value.to_v8(scope)
            {
                rv.set(value)
            }
        }
        8 => {
            if let Some(value) = response.headers.get(&key)
                && let Some(s) = v8::String::new(scope, value)
            {
                rv.set(s.into())
            }
        }
        9 => match &response.body {
            Some(body) => {
                if let Some(s) = v8::String::new(scope, &String::from_utf8_lossy(body)) {
                    rv.set(s.into())
                }
            }
            None => response_error(scope, &body_unavailable(response)),
        },
        10 => match &response.body {
            Some(body) => rv.set(host::bytes_value(scope, body.to_vec())),
            None => response_error(scope, &body_unavailable(response)),
        },
        17 => rv.set(v8::Boolean::new(scope, response.request.is_some()).into()),
        12..=16 => {
            let Some(request) = &response.request else {
                return;
            };
            let value = match field {
                12 => Some(request.method.as_str()),
                13 => Some(request.url.as_str()),
                14 => request.headers.get(&key),
                15 | 16 => {
                    let Some(body) = &request.body else {
                        return response_error(
                            scope,
                            "BodyUnavailableError: request body is unavailable",
                        );
                    };
                    if field == 15 {
                        if let Some(s) = v8::String::new(scope, &String::from_utf8_lossy(body)) {
                            rv.set(s.into());
                        }
                    } else {
                        rv.set(host::bytes_value(scope, body.to_vec()));
                    }
                    return;
                }
                _ => unreachable!(),
            };
            if let Some(s) = value.and_then(|s| v8::String::new(scope, s)) {
                rv.set(s.into());
            }
        }
        _ => host::throw(scope, "unknown response field"),
    }
}
/// Constructs a lightweight JS response handle carrying only inline scalar fields (no native entry).
pub(super) fn metadata_response_object<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    ok: bool,
    status: u16,
    latency: f64,
    duration: f64,
    size: u64,
) -> Option<v8::Local<'s, v8::Object>> {
    let factory = global_function(scope, "__flowResponse");
    let undef = v8::undefined(scope).into();
    let user = current_user(scope);
    let args = [
        v8::Integer::new(scope, 0).into(),
        user,
        v8::Boolean::new(scope, ok).into(),
        v8::Integer::new(scope, status.into()).into(),
        v8::Number::new(scope, latency).into(),
        v8::Number::new(scope, duration).into(),
        v8::Number::new(scope, size as f64).into(),
    ];
    factory
        .call(scope, undef, &args)
        .and_then(|v| v8::Local::<v8::Object>::try_from(v).ok())
}

/// The JavaScript object of a registered response. A response with a body, or past the
/// scope's bound of untracked handles, is held weakly: an unreachable one releases its native
/// data before the scope closes. Others are released when the scope closes.
/// When `inline_scalars` is true (`after` is absent), scalar fields are stamped directly on the
/// handle so JS reads (`res.ok`, `res.status`, etc.) need no FFI call.
pub(super) fn response_object<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    ops: &FlowOps,
    id: u64,
    inline_scalars: bool,
) -> Option<v8::Local<'s, v8::Object>> {
    let payload = ops.responses.borrow().get(&id)?.payload.clone();
    let (weak, bytes, scalars) = match payload.borrow().as_ref() {
        Some(native) => (
            // Track a handle weakly when it holds a body. The request's method, URL and
            // headers are small, like the response metadata of a scoped handle.
            native.body.is_some()
                || native.request.as_ref().is_some_and(|r| r.holds_body())
                || ops.untracked.get() >= UNTRACKED_HANDLES,
            native.retained_size(),
            inline_scalars.then_some((
                native.ok,
                native.status,
                native.latency,
                native.duration,
                native.size,
            )),
        ),
        None => (false, 0, None),
    };
    let factory = global_function(scope, "__flowResponse");
    let n = v8::Number::new(scope, id as f64);
    let undef = v8::undefined(scope).into();
    let user = current_user(scope);
    let response = if let Some((ok, status, latency, duration, size)) = scalars {
        let args = [
            n.into(),
            user,
            v8::Boolean::new(scope, ok).into(),
            v8::Integer::new(scope, status.into()).into(),
            v8::Number::new(scope, latency).into(),
            v8::Number::new(scope, duration).into(),
            v8::Number::new(scope, size as f64).into(),
        ];
        factory
            .call(scope, undef, &args)
            .and_then(|v| v8::Local::<v8::Object>::try_from(v).ok())?
    } else {
        factory
            .call(scope, undef, &[n.into(), user])
            .and_then(|v| v8::Local::<v8::Object>::try_from(v).ok())?
    };
    if payload.borrow().is_none() {
        return Some(response);
    }
    let handle = if weak {
        scope.adjust_amount_of_external_allocated_memory(bytes as i64);
        let retained = ops.retained_bytes.clone();
        Handle::Weak(v8::Weak::with_finalizer(
            scope,
            response,
            Box::new(move |isolate| {
                let native = payload.borrow_mut().take();
                if let Some(native) = native {
                    let bytes = native.retained_size();
                    retained.set(retained.get().saturating_sub(bytes));
                    isolate.adjust_amount_of_external_allocated_memory(-(bytes as i64));
                }
            }),
        ))
    } else {
        ops.untracked.set(ops.untracked.get() + 1);
        Handle::Scoped
    };
    if let Some(entry) = ops.responses.borrow_mut().get_mut(&id) {
        entry.external = weak;
        entry.handle = handle;
    }
    Some(response)
}

#[cfg(test)]
mod header_tests {
    use super::FlatHeaders;
    /// A handle's copied headers answer as `HeaderMap::get` and `HeaderValue::to_str` did.
    #[test]
    fn flat_headers_read_like_the_header_map() {
        let mut map = http::HeaderMap::new();
        map.append("x-multi", "a".parse().unwrap());
        map.insert("content-type", "application/json".parse().unwrap());
        map.append("x-multi", "b".parse().unwrap());
        map.insert(
            "x-binary",
            http::HeaderValue::from_bytes(b"caf\xe9").unwrap(),
        );
        map.insert("x-tab", "a\tb".parse().unwrap());
        map.insert("x-empty", "".parse().unwrap());
        let flat = FlatHeaders::new(&map);
        for name in [
            "x-multi",
            "X-Multi",
            "content-type",
            "Content-Type",
            "x-binary",
            "x-tab",
            "x-empty",
            "absent",
            "",
            "x multi",
            "x-multi ",
        ] {
            assert_eq!(
                flat.get(name),
                map.get(name).and_then(|v| v.to_str().ok()),
                "{name}"
            );
        }
        assert_eq!(flat.get("X-MULTI"), Some("a"));
    }
}

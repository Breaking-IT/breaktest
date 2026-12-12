//! `__send`: a request's options, moved from JavaScript into the native queue.

use super::*;

pub(in crate::script) fn send_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else {
        return host::throw(scope, "requests require an active flow");
    };
    let method = host::arg(scope, &args, 0);
    let path = host::arg(scope, &args, 1);
    v8::tc_scope!(let scope, scope);
    // A call site whose options never change is read once per worker; after that only the
    // method, the address and `after` cross from JavaScript.
    let site = args.get(6).int32_value(scope).unwrap_or(0).max(0) as u32;
    let mode = if site == 0 {
        SiteMode::Unprepared
    } else {
        SiteMode::from_script(args.get(7).int32_value(scope).unwrap_or(0))
    };
    let known = if mode == SiteMode::Unprepared {
        None
    } else {
        crate::exec::site_known(site)
    };
    let mut binary_body = None;
    let mut json_body = None;
    let mut changing = Vec::new();
    let mut keys = Vec::new();
    let options = if let Some(names) = known {
        // Only the options that can differ at this site are read again.
        if !names.is_empty() {
            let Ok(object) = v8::Local::<v8::Object>::try_from(args.get(2)) else {
                host::throw(scope, "request options must be an object");
                scope.rethrow();
                return;
            };
            for name in names.iter() {
                let key = v8::String::new(scope, name).unwrap();
                let read = object
                    .get(scope, key.into())
                    .ok_or_else(|| "cannot read request options".to_owned())
                    .and_then(|value| {
                        request_json(
                            scope,
                            value,
                            name,
                            &mut Vec::new(),
                            1,
                            &mut binary_body,
                            &mut json_body,
                        )
                    });
                match read {
                    Ok(value) => changing.push(value),
                    Err(error) => {
                        if !scope.has_caught() {
                            if error.starts_with("BigInt") || error.starts_with("circular") {
                                host::throw_type(scope, &error);
                            } else {
                                host::throw(scope, &error);
                            }
                        }
                        scope.rethrow();
                        return;
                    }
                }
            }
        }
        None
    } else {
        let input = v8::Local::new(scope, args.get(2));
        let converted = if input.is_null_or_undefined() {
            Ok(Some(serde_json::Value::Object(Default::default())))
        } else {
            request_json(
                scope,
                input,
                "",
                &mut Vec::new(),
                0,
                &mut binary_body,
                &mut json_body,
            )
        };
        let mut value = match converted {
            Ok(Some(serde_json::Value::Object(fields))) => fields,
            Ok(_) => {
                host::throw(scope, "request options must be an object");
                scope.rethrow();
                return;
            }
            Err(error) => {
                if !scope.has_caught() {
                    if error.starts_with("BigInt") || error.starts_with("circular") {
                        host::throw_type(scope, &error);
                    } else {
                        host::throw(scope, &error);
                    }
                }
                scope.rethrow();
                return;
            }
        };
        value.remove("after");
        if site != 0
            && let Ok(object) = v8::Local::<v8::Object>::try_from(args.get(8))
        {
            let key = v8::String::new(scope, "source").unwrap();
            if let Some(source) = object
                .get(scope, key.into())
                .and_then(|v| v8::Local::<v8::Array>::try_from(v).ok())
            {
                let parts = (0..source.length())
                    .filter_map(|i| source.get_index(scope, i))
                    .map(|part| serde_json::Value::String(part.to_rust_string_lossy(scope)))
                    .collect();
                value.insert("__source".into(), serde_json::Value::Array(parts));
            }
            let key = v8::String::new(scope, "discard").unwrap();
            let discard = object.get(scope, key.into()).is_some_and(|v| v.is_true());
            value.insert("__discard".into(), serde_json::Value::Bool(discard));
            if mode == SiteMode::Changing {
                let key = v8::String::new(scope, "changing").unwrap();
                if let Some(names) = object
                    .get(scope, key.into())
                    .and_then(|v| v8::Local::<v8::Array>::try_from(v).ok())
                {
                    keys = (0..names.length())
                        .filter_map(|i| names.get_index(scope, i))
                        .map(|name| name.to_rust_string_lossy(scope))
                        .collect();
                }
            }
        }
        Some(serde_json::Value::Object(value))
    };
    let after = v8::Local::<v8::Function>::try_from(args.get(3))
        .ok()
        .map(|f| v8::Global::new(scope, f));
    let tx = args.get(4).int32_value(scope).unwrap_or(-1);
    let retry = args.get(5).int32_value(scope).unwrap_or(-1);
    let Some(resolver) = promise(scope, &mut rv, ops, tx, retry) else {
        return;
    };
    ops.ops.borrow_mut().push(Op::Send {
        resolver,
        method,
        path,
        options,
        binary_body,
        json_body,
        response_mask: args
            .get(9)
            .int32_value(scope)
            .map_or(15, |v| (v & 15) as u8),
        after,
        tx,
        retry,
        site,
        mode,
        changing,
        keys,
    });
}
/// Serializes a top-level `json` request option directly through V8's native `JSON.stringify`,
/// avoiding an intermediate `serde_json::Value` tree while preserving V8's exact TypeError /
/// getter / `toJSON` / `JSON.rawJSON` semantics and lone-surrogate validation.
fn stringify_json_option(
    scope: &mut v8::PinScope<'_, '_>,
    value: v8::Local<'_, v8::Value>,
) -> Result<Option<Bytes>, String> {
    v8::tc_scope!(let tc, scope);
    // Preserve the option key passed to toJSON and let V8 omit unsupported
    // values. A null prototype keeps user-defined Object.prototype hooks out.
    let key = v8::String::new(tc, "json").unwrap();
    let wrapper =
        v8::Object::with_prototype_and_properties(tc, v8::null(tc).into(), &[key.into()], &[value]);
    let Some(serialized) = v8::json::stringify(tc, wrapper.into()) else {
        if tc.has_caught() {
            tc.rethrow();
        }
        return Err("cannot serialize request JSON".into());
    };
    let text = serialized.to_rust_string_lossy(tc);
    if text == "{}" {
        return Ok(None);
    }
    if has_escaped_lone_surrogate(text.as_bytes()) {
        return Err("invalid Unicode surrogate in request options".into());
    }
    let bytes = Bytes::from(text);
    Ok(Some(bytes.slice(r#"{"json":"#.len()..bytes.len() - 1)))
}

/// ECMA-262 `JSON.stringify` escapes lone UTF-16 surrogates as `\ud800`..`\udfff` while escaping
/// literal backslashes as `\\`. Fast-paths to a single `memchr` scan when no backslash exists.
fn has_escaped_lone_surrogate(bytes: &[u8]) -> bool {
    let mut i = 0;
    while let Some(rel) = memchr::memchr(b'\\', &bytes[i..]) {
        let pos = i + rel;
        if pos + 1 >= bytes.len() {
            return false;
        }
        match bytes[pos + 1] {
            b'\\' => i = pos + 2,
            b'u' if pos + 5 < bytes.len()
                && bytes[pos + 2].eq_ignore_ascii_case(&b'd')
                && matches!(bytes[pos + 3], b'8'..=b'9' | b'a'..=b'f' | b'A'..=b'F')
                && bytes[pos + 4].is_ascii_hexdigit()
                && bytes[pos + 5].is_ascii_hexdigit() =>
            {
                return true;
            }
            _ => i = pos + 2,
        }
    }
    false
}

/// Transfer JSON-compatible options directly, preserving getters, toJSON, omissions and
/// array holes. No JSON text is allocated or parsed on the ordinary request path. `depth` is 0
/// for the options, 1 for the value of one option and 2 below that.
fn request_json<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    mut value: v8::Local<'s, v8::Value>,
    key: &str,
    stack: &mut Vec<v8::Local<'s, v8::Object>>,
    depth: u8,
    binary_body: &mut Option<Bytes>,
    json_body: &mut Option<Bytes>,
) -> Result<Option<serde_json::Value>, String> {
    use serde_json::Value as J;
    // Top-level `json` is serialized straight to UTF-8 bytes via V8 `JSON.stringify`.
    if depth == 1 && key == "json" {
        *json_body = stringify_json_option(scope, value)?;
        // Return a sentinel `Null` when present so the options object records that `json`
        // was set (for `Content-Type: application/json` and `Body::JsonBytes`).
        return Ok(json_body.is_some().then_some(J::Null));
    }
    // Only the HTTP body has byte semantics. Nested typed arrays in JSON keep their
    // normal serialization. Snapshot the view before the async request can yield.
    if depth == 1 && key == "body" && value.is_uint8_array() {
        *binary_body = Some(Bytes::from(host::bytes_arg(scope, value)));
        return Ok(None);
    }
    if stack.len() >= 128 {
        return Err("request options exceed JSON nesting limit".into());
    }
    if value.is_object() || value.is_big_int() {
        let object = value
            .to_object(scope)
            .ok_or("cannot read request options")?;
        let name = v8::String::new(scope, "toJSON").unwrap();
        let method = object.get(scope, name.into()).ok_or("cannot read toJSON")?;
        if let Ok(function) = v8::Local::<v8::Function>::try_from(method) {
            let key = v8::String::new(scope, key).ok_or("request key is too large")?;
            value = function
                .call(scope, value, &[key.into()])
                .ok_or("request toJSON failed")?;
        }
    }
    if value.is_number_object() {
        let n = value.number_value(scope).ok_or("invalid boxed number")?;
        value = v8::Number::new(scope, n).into();
    } else if value.is_string_object() {
        value = value.to_string(scope).ok_or("invalid boxed string")?.into();
    } else if value.is_boolean_object() {
        let f = global_function(scope, "__flowBooleanValue");
        let undefined = v8::undefined(scope).into();
        value = f
            .call(scope, undefined, &[value])
            .ok_or("invalid boxed boolean")?;
    }
    if value.is_big_int() || value.is_big_int_object() {
        return Err("BigInt cannot be serialized as request JSON".into());
    }
    if value.is_null() {
        return Ok(Some(J::Null));
    }
    if value.is_undefined() || value.is_function() || value.is_symbol() {
        return Ok(None);
    }
    if value.is_boolean() {
        return Ok(Some(J::Bool(value.boolean_value(scope))));
    }
    if value.is_string() {
        return Ok(Some(J::String(request_string(scope, value)?)));
    }
    if value.is_number() {
        let n = value.number_value(scope).ok_or("invalid number")?;
        if n.is_finite() && n.abs() > 9_007_199_254_740_991.0 {
            // Preserve JS's decimal spelling beyond the safe integer range.
            return serde_json::from_str(&value.to_rust_string_lossy(scope))
                .map(Some)
                .map_err(|e| e.to_string());
        }
        // JSON.stringify emits integral numbers without a fractional part. Keep that
        // representation for native integer options and byte arrays as well.
        if n.fract() == 0.0 {
            if n >= i64::MIN as f64 && n < 9_223_372_036_854_775_808.0 {
                return Ok(Some(J::from(n as i64)));
            }
            if (0.0..18_446_744_073_709_551_616.0).contains(&n) {
                return Ok(Some(J::from(n as u64)));
            }
        }
        return Ok(Some(
            serde_json::Number::from_f64(n)
                .map(J::Number)
                .unwrap_or(J::Null),
        ));
    }
    let object =
        v8::Local::<v8::Object>::try_from(value).map_err(|_| "unsupported request value")?;
    // Raw JSON objects have a null prototype. Avoid the JS type probe for ordinary
    // option objects, and never introduce a getPrototypeOf trap for user proxies.
    if !value.is_proxy() && object.get_prototype(scope).is_some_and(|v| v.is_null()) {
        let is_raw = global_function(scope, "__flowRawJSON");
        let undefined = v8::undefined(scope).into();
        if is_raw
            .call(scope, undefined, &[value])
            .is_some_and(|v| v.is_true())
        {
            let key = v8::String::new(scope, "rawJSON").unwrap();
            let raw = object.get(scope, key.into()).ok_or("invalid raw JSON")?;
            return serde_json::from_str(&raw.to_rust_string_lossy(scope))
                .map(Some)
                .map_err(|e| e.to_string());
        }
    }
    if stack.iter().any(|ancestor| ancestor.strict_equals(value)) {
        return Err("circular request options".into());
    }
    stack.push(object);
    let result = if let Ok(array) = v8::Local::<v8::Array>::try_from(value) {
        let mut items = Vec::with_capacity(array.length() as usize);
        for index in 0..array.length() {
            let value = array
                .get_index(scope, index)
                .ok_or("cannot read request array")?;
            items.push(
                request_json(
                    scope,
                    value,
                    &index.to_string(),
                    stack,
                    2,
                    binary_body,
                    json_body,
                )?
                .unwrap_or(J::Null),
            );
        }
        J::Array(items)
    } else {
        let names = object
            .get_own_property_names(
                scope,
                v8::GetPropertyNamesArgs {
                    mode: v8::KeyCollectionMode::OwnOnly,
                    key_conversion: v8::KeyConversionMode::ConvertToString,
                    ..Default::default()
                },
            )
            .ok_or("cannot enumerate request options")?;
        let mut fields = serde_json::Map::new();
        let field = key;
        let strict = depth == 1 && (key == "headers" || key == "query");
        for index in 0..names.length() {
            let key = names
                .get_index(scope, index)
                .ok_or("cannot read request key")?;
            let child = object
                .get(scope, key)
                .ok_or("cannot read request property")?;
            let key = request_string(scope, key)?;
            // A header or query value that is undefined is a mistake (a variable never set),
            // not an omitted value: sending nothing, or the text "undefined", would hide it.
            if strict && child.is_undefined() {
                return Err(format!(
                    "{} \"{key}\" is undefined",
                    if field == "headers" {
                        "header"
                    } else {
                        "query parameter"
                    }
                ));
            }
            if let Some(value) = request_json(
                scope,
                child,
                &key,
                stack,
                (depth + 1).min(2),
                binary_body,
                json_body,
            )? {
                fields.insert(key, value);
            }
        }
        J::Object(fields)
    };
    stack.pop();
    Ok(Some(result))
}

fn request_string(scope: &mut v8::PinScope, value: v8::Local<v8::Value>) -> Result<String, String> {
    let text = value.to_rust_string_lossy(scope);
    if text.contains('\u{fffd}') {
        let string = value.to_string(scope).ok_or("invalid request string")?;
        let mut units = vec![0u16; string.length()];
        string.write_v2(scope, 0, &mut units, v8::WriteFlags::empty());
        if char::decode_utf16(units).any(|c| c.is_err()) {
            return Err("invalid Unicode surrogate in request options".into());
        }
    }
    Ok(text)
}

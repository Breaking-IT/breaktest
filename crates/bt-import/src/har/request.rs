//! One recorded request as a plan request.
use super::correlation::Correlated;
use super::{
    Connection, Entry, Options, Param, Uploads, escape, exportable_in, is_form, is_multipart,
    literal, split_url,
};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// Whether a content type is JSON: `application/json`, `text/json` or a `+json` type, with any parameters.
fn says_json(content_type: &str) -> bool {
    let essence = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    essence == "application/json"
        || essence == "text/json"
        || (essence.starts_with("application/") && essence.ends_with("+json"))
}

/// The body as the JSON a plan's `json` writes, when sending that gives exactly the bytes that were
/// recorded: compact text of one value, keys once, numbers that print the same everywhere (whole
/// numbers up to 2^53 or short decimals, never `1.0`, `1e3` or a number too big for JavaScript) and no
/// `${` in the recorded text. `templated` is the body with its correlated values as `${name}`; they
/// must sit inside strings. None keeps the body as text.
fn exact_json(recorded: &str, templated: &str) -> Option<Value> {
    fn representable(value: &Value) -> bool {
        match value {
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    i.unsigned_abs() <= 1 << 53
                } else if n.as_u64().is_some() {
                    false
                } else {
                    let text = n.to_string();
                    !text.contains(['e', 'E'])
                        && !text.ends_with(".0")
                        && text.chars().filter(char::is_ascii_digit).count() <= 15
                }
            }
            Value::Array(items) => items.iter().all(representable),
            Value::Object(fields) => {
                fields.keys().all(|k| !k.contains("${")) && fields.values().all(representable)
            }
            _ => true,
        }
    }
    if recorded.contains("${") || recorded.trim() != recorded {
        return None;
    }
    let value: Value = serde_json::from_str(templated).ok()?;
    (matches!(value, Value::Object(_) | Value::Array(_))
        && representable(&value)
        && serde_json::to_string(&value).ok()? == templated)
        .then_some(value)
}

/// `a=1&b=2` as decoded names and values.
fn form_pairs(text: &str) -> Vec<(String, String)> {
    text.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| p.split_once('=').unwrap_or((p, "")))
        .map(|(k, v)| {
            (
                crate::percent::decode_form(k),
                crate::percent::decode_form(v),
            )
        })
        .collect()
}

/// Whether no name is given twice: a table cannot hold that.
fn unique_names(pairs: &[(String, String)]) -> bool {
    pairs
        .iter()
        .map(|(k, _)| k)
        .collect::<std::collections::HashSet<_>>()
        .len()
        == pairs.len()
}

/// A recorded request as a plan request.
#[allow(clippy::too_many_arguments)]
pub(super) fn request(
    entry: &Entry,
    counter: usize,
    options: &Options,
    connection: &Connection,
    correlated: &Correlated,
    base: &str,
    labelled: bool,
    used: &[&(String, Vec<(String, String)>)],
    rec: Option<&str>,
    files: &mut Vec<(String, Vec<u8>)>,
    notes: &mut Vec<String>,
) -> Value {
    use crate::correlate::Context::{Decoded, Raw};
    let (origin, rest) = split_url(&entry.url);
    let rest = rest.split('#').next().unwrap_or(rest);
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let has_body = matches!(entry.method.as_str(), "POST" | "PUT" | "PATCH" | "DELETE");
    // Query parameters become a table, unless the request has a body (then they stay in the
    // path, as recorded) or a name repeats (a table cannot hold that).
    let pairs = form_pairs(query);
    let as_table = !has_body && unique_names(&pairs) && !pairs.is_empty();
    let target = if as_table || query.is_empty() {
        path.to_owned()
    } else {
        format!("{path}?{query}")
    };
    let recorded = if origin == base {
        target.clone()
    } else {
        format!("{origin}{target}")
    };
    let address = correlated.text(entry, &recorded, Raw);
    // A request is named after its path, what changes in it replaced (`bt_plan::request_name`);
    // another host than the base's is named when the path alone would name requests of two
    // hosts. The name is written when it is not the address the engine would name it after.
    let readable = bt_plan::request_name::request_name(&address);
    let host = readable.host.clone().unwrap_or_default();
    let mut name = match (readable.name.as_str(), origin == base) {
        ("/", false) if !host.is_empty() => host.clone(),
        (path, false) if labelled && !host.is_empty() => format!("{host} {path}"),
        (path, _) => path.to_owned(),
    };
    if options.add_index {
        name = format!("{name}-{counter:03}");
    }
    if entry.method == "OPTIONS" {
        name.push_str("_preflight");
    }
    let mut out = Map::new();
    // A query kept in the path (a request with a body) leaves the name as it was.
    let written = address.split('?').next().unwrap_or(&address);
    if literal(&name) != json!(written) || readable.varies {
        out.insert("name".into(), literal(&name));
    }
    if entry.method != "GET" {
        out.insert("method".into(), json!(entry.method));
    }
    out.insert(
        if origin == base { "path" } else { "url" }.into(),
        json!(address),
    );
    if as_table {
        let table: Map<String, Value> = pairs
            .iter()
            .map(|(key, value)| (escape(key), json!(correlated.text(entry, value, Decoded))))
            .collect();
        out.insert("query".into(), Value::Object(table));
    }

    let post = entry.post.as_ref();
    let multipart = post.is_some_and(|p| !p.base64_encoded && is_multipart(&p.mime));
    let form = post.is_some_and(|p| !p.base64_encoded && is_form(&p.mime));
    let keep_recorded_body = multipart
        && options.uploads == Uploads::RecordedBody
        && post.is_some_and(|p| p.text.is_some());
    let structured_multipart =
        multipart && !keep_recorded_body && post.is_some_and(|p| !p.params.is_empty());
    let form_fields: Option<Vec<(String, String)>> = post.filter(|_| form).map(|p| {
        if !p.params.is_empty() {
            p.params
                .iter()
                .map(|x| (x.name.clone(), x.value.clone()))
                .collect()
        } else {
            form_pairs(p.text.as_deref().unwrap_or(""))
        }
    });
    let form_table = form_fields
        .as_ref()
        .filter(|f| !f.is_empty() && unique_names(f));

    if !used.is_empty() {
        out.insert(
            "useHeaders".into(),
            used.iter().map(|(name, _)| json!(name)).collect(),
        );
    }
    // The request's `id` (docs/TYPESCRIPT.md#requests), after the target and the header sets.
    if let Some(rec) = rec {
        out.insert("id".into(), literal(rec));
    }
    // What the sets send, the later set winning; the request writes what differs from that.
    let mut from_sets: HashMap<&str, &str> = HashMap::new();
    for (_, set) in used {
        from_sets.extend(set.iter().map(|(n, v)| (n.as_str(), v.as_str())));
    }
    let headers: Vec<(String, &String)> = entry
        .headers
        .iter()
        .filter(|(n, _)| exportable_in(n, connection))
        .map(|(n, v)| (n.to_ascii_lowercase(), v))
        .filter(|(n, v)| from_sets.get(n.as_str()) != Some(&v.as_str()))
        // The engine writes the Content-Type of structured bodies itself.
        .filter(|(n, _)| !(n == "content-type" && (structured_multipart || form_table.is_some())))
        .collect();
    if !headers.is_empty() {
        let mut map = Map::new();
        for (name, value) in headers {
            map.insert(escape(&name), json!(correlated.text(entry, value, Raw)));
        }
        out.insert("headers".into(), Value::Object(map));
    }

    if let Some(post) = post {
        if post.base64_encoded {
            if let Some(bytes) = post.text.as_deref().and_then(super::base64_decode) {
                let relative = format!("files/request-bodies/{}.bin", entry.index);
                out.insert("body".into(), json!({ "file": relative }));
                files.push((relative, bytes));
            } else {
                notes.push(format!(
                    "Request {} has an invalid base64 body in the HAR",
                    entry.index
                ));
            }
        } else if structured_multipart {
            let mut body = Map::new();
            let fields: Vec<&Param> = post
                .params
                .iter()
                .filter(|p| p.file_name.is_none())
                .collect();
            if !fields.is_empty() {
                let mut map = Map::new();
                for field in fields {
                    map.insert(
                        escape(&field.name),
                        json!(correlated.text(entry, &field.value, Decoded)),
                    );
                }
                body.insert("fields".into(), Value::Object(map));
            }
            let uploads: Vec<&Param> = post
                .params
                .iter()
                .filter(|p| p.file_name.is_some())
                .collect();
            if !uploads.is_empty() {
                let mut list = Vec::new();
                for upload in uploads {
                    let file_name = upload.file_name.clone().unwrap_or_default();
                    let safe: String = file_name
                        .chars()
                        .map(|c| {
                            if c.is_ascii_alphanumeric() || "._-".contains(c) {
                                c
                            } else {
                                '_'
                            }
                        })
                        .collect();
                    let relative = format!(
                        "files/{}",
                        if safe.is_empty() {
                            format!("upload-{counter}")
                        } else {
                            safe
                        }
                    );
                    if options.uploads == Uploads::SaveFiles {
                        if upload.value.is_empty() {
                            notes.push(format!("the recording does not contain the content of `{file_name}`; put the file at `{relative}` before running"));
                        } else if !files.iter().any(|(path, _)| *path == relative) {
                            files.push((relative.clone(), upload.value.clone().into_bytes()));
                        }
                    } else {
                        notes.push(format!("`{relative}` is referenced but not saved; supply the file before running"));
                    }
                    let mut file = Map::new();
                    file.insert("name".into(), literal(&upload.name));
                    file.insert("file".into(), literal(&relative));
                    file.insert("filename".into(), literal(&file_name));
                    if let Some(content_type) =
                        upload.content_type.as_deref().filter(|c| !c.is_empty())
                    {
                        file.insert("contentType".into(), literal(content_type));
                    }
                    list.push(Value::Object(file));
                }
                body.insert("files".into(), Value::Array(list));
            }
            out.insert("body".into(), json!({ "multipart": body }));
        } else if let Some(fields) = form_table {
            let mut map = Map::new();
            for (key, value) in fields {
                map.insert(escape(key), json!(correlated.text(entry, value, Decoded)));
            }
            out.insert("body".into(), json!({ "form": map }));
        } else if let Some(body) = post.text.as_deref().filter(|t| !t.is_empty()) {
            let content_type = entry
                .headers
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case("content-type"))
                .map(|(_, v)| v.as_str());
            let templated = correlated.text(entry, body, Raw);
            let in_json = correlated.text(entry, body, crate::correlate::Context::Json);
            if let Some(json) = content_type
                .filter(|c| says_json(c))
                .and_then(|_| exact_json(body, &in_json))
            {
                // The content type is written with the headers as recorded, so the request sends it unchanged.
                out.insert("body".into(), json!({ "json": json }));
            } else {
                // The body is sent exactly as it was recorded.
                out.insert("body".into(), json!(templated));
            }
        }
    }
    if let Some(extracts) = correlated.applied.extracts.get(&correlated.position(entry)) {
        let mut map = Map::new();
        for (name, extract) in extracts.iter().cloned() {
            map.insert(name, extract);
        }
        out.insert("extract".into(), Value::Object(map));
    }
    if options.ignore_errors && entry.status >= 400 {
        out.insert("assert".into(), json!([{ "status": entry.status }]));
    }
    Value::Object(out)
}

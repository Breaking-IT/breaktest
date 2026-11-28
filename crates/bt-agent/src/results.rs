//! Reading a validation run in pieces an agent's context can hold: a digest that leads with the
//! failures, paged event lines, one event with its bodies in windows, snippet search, and the
//! comparison of a request with what was recorded for it (its `id`, carried by events as `rec`, in the store of
//! recordings). Whole events with every body never go back to the agent in one answer: agent
//! clients cut long tool results, and the failure is nearly always at the end.

use serde_json::{Value, json};

/// A body or header text kept in the capture is cut at this many bytes.
pub const FIELD_CAP: usize = 1024 * 1024;
/// Captured detail kept in full up to this many bytes; past it, passed requests keep only
/// their result line (failures keep their detail until [`HARD_BYTES`]).
pub const FULL_BYTES: usize = 48 * 1024 * 1024;
pub const HARD_BYTES: usize = 96 * 1024 * 1024;
/// What Studio's Results panel is sent at most (its bridge reads lines up to 8 MiB).
pub const STUDIO_BYTES: usize = 6 * 1024 * 1024;

const DETAIL: [&str; 8] = [
    "requestHeaders",
    "responseHeaders",
    "responseBody",
    "responseImage",
    "requestBody",
    "requestBodyBase64",
    "variables",
    // A browser transaction's page in a validation run.
    "screenshot",
];

fn cut(text: &str, max: usize) -> (&str, bool) {
    if text.len() <= max {
        return (text, false);
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (&text[..end], true)
}
fn short(text: &str, max: usize) -> String {
    match cut(text, max) {
        (t, false) => t.to_owned(),
        (t, true) => format!("{t}… ({} bytes)", text.len()),
    }
}
pub fn failed(event: &Value) -> bool {
    event["type"] == "sample" && event["ok"] == false
}
fn is_request(event: &Value) -> bool {
    event["type"] == "sample" && event["kind"] != "transaction"
}

/// Cuts the long text fields of a captured event; returns the event's size.
pub fn cap_fields(event: &mut Value) -> usize {
    let mut cut_fields = Vec::new();
    if let Some(fields) = event.as_object_mut() {
        for name in [
            "requestHeaders",
            "responseHeaders",
            "responseBody",
            "requestBody",
            "message",
        ] {
            if let Some(Value::String(text)) = fields.get_mut(name)
                && text.len() > FIELD_CAP
            {
                let total = text.len();
                let (kept, _) = cut(text, FIELD_CAP);
                *text = kept.to_owned();
                cut_fields.push(json!({"field":name,"bytes":total}));
                if name == "responseBody" || name == "requestBody" {
                    fields.insert(format!("{name}Truncated"), true.into());
                }
            }
        }
        if !cut_fields.is_empty() {
            fields.insert("capturedCut".into(), cut_fields.into());
        }
    }
    event.to_string().len()
}

/// The event without its wire detail, marked so readers know it was there.
pub fn slim(event: &Value) -> Value {
    let mut out = event.clone();
    if let Some(fields) = out.as_object_mut() {
        let had = DETAIL
            .iter()
            .any(|k| fields.get(*k).is_some_and(|v| !v.is_null()));
        for k in DETAIL {
            fields.remove(k);
        }
        if had {
            fields.insert("detailDropped".into(), true.into());
        }
    }
    out
}

/// `GET /path HTTP/1.1` from the request header block, or from HTTP/2 pseudo headers.
fn request_line(event: &Value) -> Option<String> {
    let headers = event["requestHeaders"].as_str()?;
    let first = headers.lines().next()?.trim();
    if !first.starts_with(':') && first.contains(' ') {
        return Some(first.to_owned());
    }
    let pseudo = |name: &str| {
        headers.lines().find_map(|l| {
            l.strip_prefix(name)
                .map(|v| v.trim_start_matches(':').trim().to_owned())
        })
    };
    Some(format!(
        "{} {}",
        pseudo(":method")?,
        pseudo(":path").unwrap_or_default()
    ))
}
fn method(event: &Value) -> Option<String> {
    request_line(event).and_then(|l| l.split_whitespace().next().map(str::to_owned))
}

/// One line about an event: enough to pick which one to read in full.
pub fn line(index: usize, event: &Value) -> Value {
    let mut out = json!({"index":index,"type":event["type"]});
    let o = out.as_object_mut().unwrap();
    if event["type"] == "sample" {
        for k in [
            "kind",
            "name",
            "ok",
            "status",
            "transaction",
            "rec",
            "sourceFile",
            "sourceFilePath",
            "attempt",
        ] {
            if !event[k].is_null() {
                o.insert(k.into(), event[k].clone());
            }
        }
        if event["sourceFile"].is_null() && !event["sourcePath"].is_null() {
            o.insert("sourcePath".into(), event["sourcePath"].clone());
        }
        if let Some(ms) = event["ms"].as_f64() {
            o.insert("ms".into(), json!((ms * 10.0).round() / 10.0));
        }
        if let Some(m) = method(event) {
            o.insert("method".into(), m.into());
        }
        if let Some(url) = event["url"].as_str() {
            o.insert("url".into(), short(url, 300).into());
        }
        if let Some(e) = event["error"].as_str() {
            o.insert("error".into(), short(e, 600).into());
        }
        if let Some(changed) = event["variables"].as_array() {
            let set: Vec<&str> = changed
                .iter()
                .filter(|v| v["changed"] == true)
                .filter_map(|v| v["name"].as_str())
                .collect();
            if !set.is_empty() {
                o.insert("setVariables".into(), json!(set));
            }
        }
        if let Some(b) = event["responseBody"].as_str() {
            o.insert("responseBytes".into(), b.len().into());
        }
        if event["detailDropped"] == true {
            o.insert("detailDropped".into(), true.into());
        }
    } else {
        for k in ["name", "message", "requests", "errors"] {
            if let Some(v) = event[k].as_str() {
                o.insert(k.into(), short(v, 600).into());
            } else if !event[k].is_null() {
                o.insert(k.into(), event[k].clone());
            }
        }
    }
    out
}

/// A window of a long text: `offset` and `max` in bytes, snapped to characters.
fn window(text: &str, offset: usize, max: usize) -> Value {
    let mut start = offset.min(text.len());
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    let (part, more) = cut(&text[start..], max);
    let mut out = json!({"text":part,"offset":start,"totalBytes":text.len()});
    if more {
        out["more"] = true.into();
        out["nextOffset"] = (start + part.len()).into();
    }
    out
}

/// What run_status hands the agent: state, counts, the failures and what they say, the summary,
/// a request that started but never finished, the process's own messages.
pub fn digest(
    events: &[Value],
    state: &str,
    exit: &Option<String>,
    truncated: bool,
    slimmed: usize,
    dropped: usize,
) -> Value {
    let samples = events.iter().filter(|e| e["type"] == "sample");
    let requests = samples.clone().filter(|e| is_request(e)).count();
    let failed_requests = samples
        .clone()
        .filter(|e| is_request(e) && failed(e))
        .count();
    let transactions = samples
        .clone()
        .filter(|e| e["kind"] == "transaction")
        .count();
    let failed_transactions = samples
        .filter(|e| e["kind"] == "transaction" && failed(e))
        .count();
    let failures: Vec<(usize, &Value)> = events
        .iter()
        .enumerate()
        .filter(|(_, e)| failed(e))
        .collect();
    let mut out = json!({
        "state":state,"exit":exit,
        "counts":{"events":events.len(),"requests":requests,"requestsFailed":failed_requests,"transactions":transactions,"transactionsFailed":failed_transactions},
    });
    if truncated || slimmed > 0 || dropped > 0 {
        out["captureLimits"] = json!({"truncated":truncated,"detailDroppedFromPassedRequests":slimmed,"eventsDropped":dropped});
    }
    // The first failed request, with enough to act on.
    if let Some((index, first)) = failures
        .iter()
        .find(|(_, e)| is_request(e))
        .or(failures.first())
    {
        let mut f = line(*index, first);
        if let Some(body) = first["responseBody"].as_str() {
            f["responseBodyStart"] = window(body, 0, 1500);
        }
        if let Some(h) = first["responseHeaders"].as_str() {
            f["responseHeaders"] = short(h, 1500).into();
        }
        out["firstFailure"] = f;
    }
    if !failures.is_empty() {
        out["failures"] = json!(
            failures
                .iter()
                .take(15)
                .map(|(i, e)| line(*i, e))
                .collect::<Vec<_>>()
        );
        if failures.len() > 15 {
            out["moreFailures"] = (failures.len() - 15).into();
        }
    }
    if let Some(summary) = events.iter().rev().find(|e| e["type"] == "summary") {
        let rows: Vec<Value> = summary["rows"].as_array().map(|rows| rows.iter().filter(|r| r["errors"].as_u64().unwrap_or(0) > 0).take(20).map(|r| json!({"kind":r["kind"],"name":r["name"],"count":r["count"],"errors":r["errors"],"reasons":r["reasons"]})).collect()).unwrap_or_default();
        out["summary"] = json!({"requests":summary["requests"],"errors":summary["errors"],"seconds":summary["seconds"],"rowsWithErrors":rows});
    }
    // A request announced but never finished: what the run was doing when it ended.
    let mut open: Vec<(usize, String)> = Vec::new();
    for (i, e) in events.iter().enumerate() {
        match e["type"].as_str() {
            Some("requestStart") => open.push((i, e["name"].as_str().unwrap_or("").to_owned())),
            Some("sample") if is_request(e) => {
                if let Some(at) = open
                    .iter()
                    .rposition(|(_, n)| e["name"].as_str() == Some(n.as_str()))
                {
                    open.remove(at);
                }
            }
            _ => {}
        }
    }
    if let Some((i, name)) = open.last()
        && state != "running"
    {
        out["unfinishedRequest"] = json!({"index":i,"name":name,"note":"Started but no result was written: the run ended (exit, crash, timeout or stop) during this request. Check `log` and the exit code."});
    }
    let log: Vec<Value> = events
        .iter()
        .filter(|e| {
            !matches!(
                e["type"].as_str(),
                Some("sample" | "tick" | "requestStart" | "summary")
            )
        })
        .filter_map(|e| {
            e["message"].as_str().map(|m| {
                json!(format!(
                    "{}: {}",
                    e["type"].as_str().unwrap_or(""),
                    short(m, 500)
                ))
            })
        })
        .collect();
    if !log.is_empty() {
        let skip = log.len().saturating_sub(30);
        out["log"] = json!(log[skip..]);
    }
    let last: Vec<Value> = events
        .iter()
        .enumerate()
        .filter(|(_, e)| e["type"] != "tick")
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .take(3)
        .rev()
        .map(|(i, e)| line(i, e))
        .collect();
    out["lastEvents"] = json!(last);
    out["next"] = json!(if state == "running" {
        "Still running: poll run_status again (it stays short)."
    } else if failures.is_empty()
        && exit
            .as_deref()
            .is_some_and(|e| e.contains("exit status: 0"))
    {
        "Passed. run_events lists every request; run_event {index} reads one."
    } else {
        "run_event {index} reads a request in full (bodies in windows); recorded_compare {index} compares it with its recording; run_events {failedOnly:true} lists failures; response_search finds where a value first appeared."
    });
    out
}

/// Event lines, filtered and paged.
pub fn list(events: &[Value], args: &Value) -> Value {
    let from = args["from"].as_u64().unwrap_or(0) as usize;
    let limit = args["limit"].as_u64().unwrap_or(40).clamp(1, 200) as usize;
    let failed_only = args["failedOnly"] == true;
    let kind = args["type"].as_str();
    let query = args["query"].as_str().map(str::to_lowercase);
    let mut out = Vec::new();
    let mut next = None;
    for (i, e) in events.iter().enumerate().skip(from) {
        if e["type"] == "tick" && kind != Some("tick") {
            continue;
        }
        if failed_only && !failed(e) {
            continue;
        }
        if kind.is_some_and(|k| e["type"] != k && e["kind"] != k) {
            continue;
        }
        if let Some(q) = &query {
            let hay = format!(
                "{} {} {} {}",
                e["name"].as_str().unwrap_or(""),
                e["url"].as_str().unwrap_or(""),
                e["error"].as_str().unwrap_or(""),
                e["message"].as_str().unwrap_or("")
            )
            .to_lowercase();
            if !hay.contains(q.as_str()) {
                continue;
            }
        }
        if out.len() == limit {
            next = Some(i);
            break;
        }
        out.push(line(i, e));
    }
    json!({"total":events.len(),"events":out,"next":next})
}

/// One event in full, its long texts in windows.
pub fn one(events: &[Value], args: &Value, recorded: Option<bool>) -> Result<Value, String> {
    let index = args["index"]
        .as_u64()
        .ok_or("index is required (from run_status or run_events)")? as usize;
    let event = events
        .get(index)
        .ok_or_else(|| format!("No event {index}; the run has {}", events.len()))?;
    let max = args["maxBodyBytes"]
        .as_u64()
        .unwrap_or(6000)
        .clamp(200, 100_000) as usize;
    let offset = args["bodyOffset"].as_u64().unwrap_or(0) as usize;
    let parts: Vec<String> = args["parts"]
        .as_array()
        .map(|p| {
            p.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let want = |p: &str| parts.is_empty() || parts.iter().any(|x| x == p);
    let mut out = line(index, event);
    if event["type"] != "sample" {
        return Ok(event.clone());
    }
    if let Some(sp) = event.get("sourcePath") {
        out["sourcePath"] = sp.clone();
    }
    if want("request") {
        if let Some(h) = event["requestHeaders"].as_str() {
            out["requestHeaders"] = short(h, 16_000).into();
        }
        if let Some(b) = event["requestBody"].as_str() {
            out["requestBody"] = window(b, if parts.len() == 1 { offset } else { 0 }, max);
        }
    }
    if want("response") {
        if let Some(h) = event["responseHeaders"].as_str() {
            out["responseHeaders"] = short(h, 16_000).into();
        }
        if let Some(b) = event["responseBody"].as_str() {
            out["responseBody"] = window(b, offset, max);
        }
    }
    if want("variables")
        && let Some(vars) = event["variables"].as_array()
    {
        let changed_only = args["changedOnly"] == true;
        let shown: Vec<Value> = vars
            .iter()
            .filter(|v| !changed_only || v["changed"] == true)
            .map(|v| {
                let mut v = v.clone();
                if let Some(s) = v["value"].as_str() {
                    v["value"] = short(s, 600).into();
                }
                v
            })
            .collect();
        out["variables"] = json!(shown);
    }
    for k in ["responseStats", "protocol", "capturedCut"] {
        if !event[k].is_null() {
            out[k] = event[k].clone();
        }
    }
    if let Some(r) = recorded {
        out["hasRecording"] = r.into();
    }
    Ok(out)
}

/// Where `query` occurs: per event, which fields and a snippet around each hit.
pub fn search(events: &[Value], args: &Value) -> Result<Value, String> {
    let query = args["query"]
        .as_str()
        .filter(|q| !q.is_empty())
        .ok_or("query is required")?;
    let limit = args["limit"].as_u64().unwrap_or(20).clamp(1, 100) as usize;
    let around = 160;
    let mut matches = Vec::new();
    let mut more = false;
    for (i, e) in events.iter().enumerate() {
        if e["type"] == "tick" {
            continue;
        }
        let mut hits = Vec::new();
        let mut fields: Vec<(String, String)> = [
            "name",
            "url",
            "error",
            "message",
            "requestHeaders",
            "requestBody",
            "responseHeaders",
            "responseBody",
        ]
        .iter()
        .filter_map(|k| e[*k].as_str().map(|s| ((*k).to_owned(), s.to_owned())))
        .collect();
        if let Some(vars) = e["variables"].as_array() {
            for v in vars {
                if let (Some(n), Some(val)) = (v["name"].as_str(), v["value"].as_str()) {
                    fields.push((format!("variables.{n}"), val.to_owned()));
                }
            }
        }
        for (field, text) in &fields {
            for (at, _) in text.match_indices(query).take(2) {
                let mut start = at.saturating_sub(around);
                while !text.is_char_boundary(start) {
                    start -= 1;
                }
                let mut end = (at + query.len() + around).min(text.len());
                while !text.is_char_boundary(end) {
                    end += 1;
                }
                hits.push(json!({"field":field,"offset":at,"snippet":&text[start..end]}));
            }
        }
        if !hits.is_empty() {
            if matches.len() == limit {
                more = true;
                break;
            }
            let mut m = line(i, e);
            if let Some(sp) = e.get("sourcePath") {
                m["sourcePath"] = sp.clone();
            }
            m["hits"] = json!(hits);
            matches.push(m);
        }
    }
    Ok(
        json!({"matches":matches,"more":more,"note":"Matches are in run order: the first response hit is where a value appeared; a later request header/body hit is where it is sent back."}),
    )
}

// ---- Recordings --------------------------------------------------------------------------

fn header_pairs<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<(String, String)> {
    lines
        .filter_map(|l| {
            let l = l.trim_end_matches('\r');
            let (name, value) = if let Some(rest) = l.strip_prefix(':') {
                let (n, v) = rest.split_once(':')?;
                (format!(":{n}"), v)
            } else {
                let (n, v) = l.split_once(':')?;
                (n.to_owned(), v)
            };
            Some((name.trim().to_lowercase(), value.trim().to_owned()))
        })
        .collect()
}
fn path_and_query(url: &str) -> (String, Vec<(String, String)>) {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let path = rest.find('/').map(|i| &rest[i..]).unwrap_or("/");
    let path = path.split('#').next().unwrap_or(path);
    let (p, q) = path.split_once('?').unwrap_or((path, ""));
    let query = q
        .split('&')
        .filter(|s| !s.is_empty())
        .map(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            (k.to_owned(), v.to_owned())
        })
        .collect();
    (p.to_owned(), query)
}

/// A recording for the agent: request and response, bodies in windows.
pub fn recording(r: &bt_import::recorded::Recording, max: usize, offset: usize) -> Value {
    let body = |b: &Option<bt_import::recorded::Body>| match b {
        None => Value::Null,
        Some(b) => match b.as_text() {
            Some(t) => {
                let mut w = window(t, offset, max);
                w["mimeType"] = b.mime_type.clone().into();
                w
            }
            None => {
                json!({"mimeType":b.mime_type,"size":b.size,"binary":b.bytes.is_some(),"omitted":b.omitted})
            }
        },
    };
    json!({
        "id":r.id,"source":r.source,"startedAt":r.started_at,
        "request":{"method":r.request.method,"url":r.request.url,"headers":r.request.headers,"body":body(&r.request.body)},
        "response":{"status":r.response.status,"statusText":r.response.status_text,"headers":r.response.headers,"body":body(&r.response.body)},
    })
}

/// Normalised lines of a body, so minified JSON and HTML still compare line by line.
fn body_lines(text: &str) -> Vec<String> {
    let trimmed = text.trim_start();
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && let Ok(v) = serde_json::from_str::<Value>(text)
        && let Ok(p) = serde_json::to_string_pretty(&v)
    {
        return p.lines().map(str::to_owned).collect();
    }
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() < 5 && text.len() > 300 {
        return text
            .replace('>', ">\n")
            .replace('&', "\n&")
            .lines()
            .map(|l| l.trim().to_owned())
            .filter(|l| !l.is_empty())
            .collect();
    }
    lines.into_iter().map(|l| l.trim_end().to_owned()).collect()
}
/// The lines that differ between `a` (recorded) and `b` (run), with a little context, cut.
fn line_diff(a: &str, b: &str, max_lines: usize) -> Value {
    let a = body_lines(a);
    let b = body_lines(b);
    let mut start = 0;
    while start < a.len() && start < b.len() && a[start] == b[start] {
        start += 1;
    }
    let (mut ea, mut eb) = (a.len(), b.len());
    while ea > start && eb > start && a[ea - 1] == b[eb - 1] {
        ea -= 1;
        eb -= 1;
    }
    if start == ea && start == eb {
        return json!({"same":true,"lines":a.len()});
    }
    // Lines only on one side of the differing middle (a set comparison keeps it cheap).
    let set_a: std::collections::HashSet<&String> = a[start..ea].iter().collect();
    let set_b: std::collections::HashSet<&String> = b[start..eb].iter().collect();
    let removed: Vec<String> = a[start..ea]
        .iter()
        .filter(|l| !set_b.contains(l))
        .take(max_lines)
        .map(|l| short(l, 400))
        .collect();
    let added: Vec<String> = b[start..eb]
        .iter()
        .filter(|l| !set_a.contains(l))
        .take(max_lines)
        .map(|l| short(l, 400))
        .collect();
    json!({"same":false,"recordedLines":a.len(),"runLines":b.len(),"firstDifferentLine":start + 1,"onlyRecorded":removed,"onlyRun":added})
}

/// Volatile headers that differ in every run and say nothing about a script problem.
const NOISE: [&str; 14] = [
    "date",
    "expires",
    "last-modified",
    "etag",
    "age",
    "x-request-id",
    "x-amzn-requestid",
    "x-amz-cf-id",
    "cf-ray",
    "server-timing",
    "content-length",
    "report-to",
    "nel",
    "traceparent",
];

fn header_diff(recorded: &[(String, String)], run: &[(String, String)]) -> Value {
    let names = |h: &[(String, String)]| {
        h.iter()
            .map(|(n, _)| n.clone())
            .collect::<std::collections::BTreeSet<_>>()
    };
    let (rn, un) = (names(recorded), names(run));
    let get = |h: &[(String, String)], n: &str| {
        h.iter()
            .filter(|(k, _)| k == n)
            .map(|(_, v)| v.as_str())
            .collect::<Vec<_>>()
            .join(" | ")
    };
    let changed: Vec<Value> = rn.intersection(&un).filter(|n| !NOISE.contains(&n.as_str()) && !n.starts_with(':')).filter(|n| get(recorded, n) != get(run, n)).take(30).map(|n| json!({"name":n,"recorded":short(&get(recorded, n), 300),"run":short(&get(run, n), 300)})).collect();
    json!({
        "onlyRecorded": rn.difference(&un).filter(|n| !NOISE.contains(&n.as_str())).collect::<Vec<_>>(),
        "onlyRun": un.difference(&rn).filter(|n| !NOISE.contains(&n.as_str())).collect::<Vec<_>>(),
        "changed": changed,
    })
}

/// A run's request against its recording: method, path, query, status, headers, bodies.
pub fn compare(index: usize, event: &Value, r: &bt_import::recorded::Recording) -> Value {
    let run_status = event["status"].as_u64();
    let (rp, rq) = path_and_query(&r.request.url);
    let (up, uq) = path_and_query(event["url"].as_str().unwrap_or(""));
    let query_diff: Vec<Value> = {
        let keys: std::collections::BTreeSet<&String> = rq
            .iter()
            .map(|(k, _)| k)
            .chain(uq.iter().map(|(k, _)| k))
            .collect();
        keys.into_iter()
            .filter_map(|k| {
                let a = rq.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone());
                let b = uq.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone());
                (a != b).then(|| json!({"name":k,"recorded":a,"run":b}))
            })
            .collect()
    };
    let run_req_headers = event["requestHeaders"]
        .as_str()
        .map(|h| {
            let mut lines = h.lines().peekable();
            if lines
                .peek()
                .is_some_and(|l| !l.starts_with(':') && l.contains(" HTTP/"))
            {
                lines.next();
            }
            header_pairs(lines)
        })
        .unwrap_or_default();
    let run_resp_headers = event["responseHeaders"]
        .as_str()
        .map(|h| header_pairs(h.lines().filter(|l| !l.starts_with("HTTP/"))))
        .unwrap_or_default();
    let rec_req_headers = header_pairs(r.request.headers.iter().map(String::as_str));
    let rec_resp_headers = header_pairs(r.response.headers.iter().map(String::as_str));
    let body = |b: &Option<bt_import::recorded::Body>| {
        b.as_ref().and_then(|b| b.as_text().map(str::to_owned))
    };
    let run_method = method(event);
    let mut out = json!({
        "index":index,"name":event["name"],"rec":r.id,
        "method":{"recorded":r.request.method,"run":run_method,"same":run_method.as_deref().is_none_or(|m| m.eq_ignore_ascii_case(&r.request.method))},
        "path":{"recorded":rp,"run":up,"same":rp == up},
        "queryDifferences":query_diff,
        "status":{"recorded":r.response.status,"run":run_status,"same":run_status == Some(r.response.status as u64)},
        "requestHeaders":header_diff(&rec_req_headers, &run_req_headers),
        "responseHeaders":header_diff(&rec_resp_headers, &run_resp_headers),
    });
    if event["detailDropped"] == true {
        out["note"] = "The run's wire detail for this request was not kept (capture limit); validate only the flow it is in (a test with that flow) to capture it.".into();
    }
    match (body(&r.request.body), event["requestBody"].as_str()) {
        (None, None) => {}
        (a, b) => out["requestBody"] = line_diff(a.as_deref().unwrap_or(""), b.unwrap_or(""), 25),
    }
    match (body(&r.response.body), event["responseBody"].as_str()) {
        (None, None) => {}
        (a, b) => out["responseBody"] = line_diff(a.as_deref().unwrap_or(""), b.unwrap_or(""), 25),
    }
    if let Some(e) = event["error"].as_str() {
        out["runError"] = short(e, 600).into();
    }
    out
}

/// Every request with a recording whose status, method or path differs from it, in run order:
/// the first is usually where a missing correlation starts.
pub fn divergences(
    events: &[Value],
    load: impl Fn(&str) -> Option<bt_import::recorded::Recording>,
    limit: usize,
) -> Value {
    let mut out = Vec::new();
    let (mut compared, mut without) = (0, 0);
    for (i, e) in events.iter().enumerate().filter(|(_, e)| is_request(e)) {
        let Some(id) = e["rec"].as_str() else {
            without += 1;
            continue;
        };
        let Some(r) = load(id) else {
            without += 1;
            continue;
        };
        compared += 1;
        let status_same = e["status"].as_u64() == Some(r.response.status as u64);
        let (rp, _) = path_and_query(&r.request.url);
        let (up, _) = path_and_query(e["url"].as_str().unwrap_or(""));
        let redirect = |h: &[(String, String)]| {
            h.iter()
                .find(|(n, _)| n == "location")
                .map(|(_, v)| path_and_query(v).0)
        };
        let rec_loc = redirect(&header_pairs(r.response.headers.iter().map(String::as_str)));
        let run_loc = e["responseHeaders"]
            .as_str()
            .and_then(|h| redirect(&header_pairs(h.lines())));
        let loc_differs = rec_loc.is_some() && run_loc.is_some() && rec_loc != run_loc;
        if (!status_same || rp != up || failed(e) || loc_differs) && out.len() < limit {
            let mut l = line(i, e);
            l["recordedStatus"] = r.response.status.into();
            if rp != up {
                l["recordedPath"] = rp.into();
            }
            if loc_differs {
                l["redirect"] = json!({"recorded":rec_loc,"run":run_loc});
            }
            out.push(l);
        }
    }
    json!({"compared":compared,"withoutRecording":without,"divergences":out,"note":"In run order. Start with the first: a later divergence is often caused by an earlier one (missing extractor, stale literal token, lost cookie). recorded_compare {index} shows the detail."})
}

/// The events for Studio's Results panel within [`STUDIO_BYTES`]: every result line, then the
/// wire detail of failures first and of passed requests in run order while it fits. `sizes`
/// holds each event's size in full and without detail, as captured.
pub fn for_studio(events: &[Value], sizes: &[(usize, usize)]) -> Vec<Value> {
    let mut total: usize = sizes.iter().map(|(_, slim)| slim).sum();
    let mut keep = vec![false; events.len()];
    let order = events
        .iter()
        .enumerate()
        .filter(|(_, e)| failed(e))
        .chain(events.iter().enumerate().filter(|(_, e)| !failed(e)));
    for (i, _) in order {
        let (full, slim) = sizes[i];
        if total + full - slim <= STUDIO_BYTES {
            total += full - slim;
            keep[i] = true;
        }
    }
    events
        .iter()
        .zip(keep)
        .map(|(e, k)| if k { e.clone() } else { slim(e) })
        .collect()
}

/// Values worth tracing: parts of what a request sent that look generated (long, or with digits).
fn tokens(event: &Value) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut add = |place: String, value: &str| {
        let value = value.trim_matches(|c: char| c == '"' || c == '\'' || c.is_whitespace());
        let interesting = value.len() >= 8
            || (value.len() >= 5
                && value.chars().any(|c| c.is_ascii_digit())
                && value.chars().any(|c| c.is_ascii_alphabetic()));
        if interesting && value.len() <= 4096 && !out.iter().any(|(_, v)| v == value) {
            out.push((place, value.to_owned()));
        }
    };
    let url = event["url"].as_str().unwrap_or("");
    let (path, query) = path_and_query(url);
    for segment in path.split('/').filter(|s| !s.is_empty()) {
        add(format!("path segment {segment}"), segment);
    }
    for (k, v) in query {
        add(format!("query {k}"), &v);
    }
    if let Some(h) = event["requestHeaders"].as_str() {
        for (name, value) in header_pairs(h.lines().skip(1)) {
            if NOISE.contains(&name.as_str())
                || matches!(
                    name.as_str(),
                    "host"
                        | "user-agent"
                        | "accept"
                        | "accept-encoding"
                        | "accept-language"
                        | "content-type"
                        | "referer"
                        | "origin"
                )
                || name.starts_with(':')
            {
                continue;
            }
            for part in value.split([';', ',', ' ']).filter(|p| !p.is_empty()) {
                let v = part.split_once('=').map(|(_, v)| v).unwrap_or(part);
                add(format!("header {name}"), v);
            }
        }
    }
    if let Some(body) = event["requestBody"].as_str() {
        for part in body
            .split(|c: char| !(c.is_ascii_alphanumeric() || "-_.%~+/=".contains(c)))
            .filter(|p| !p.is_empty())
        {
            let v = part.split_once('=').map(|(_, v)| v).unwrap_or(part);
            add("body".into(), v);
        }
    }
    out.truncate(60);
    out
}
fn snippet(text: &str, at: usize, len: usize) -> String {
    let mut start = at.saturating_sub(80);
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = (at + len + 80).min(text.len());
    while !text.is_char_boundary(end) {
        end += 1;
    }
    text[start..end].to_owned()
}

/// Values the request at `index` sent that an earlier request's recorded response returned but
/// its response in this run did not: literals left from the recording that need correlating.
pub fn stale_values(
    index: usize,
    events: &[Value],
    load: &dyn Fn(&str) -> Option<bt_import::recorded::Recording>,
) -> Vec<Value> {
    let Some(event) = events.get(index) else {
        return Vec::new();
    };
    let earlier: Vec<(usize, &Value, bt_import::recorded::Recording)> = events[..index]
        .iter()
        .enumerate()
        .filter(|(_, e)| is_request(e))
        .filter_map(|(i, e)| e["rec"].as_str().and_then(load).map(|r| (i, e, r)))
        .collect();
    let mut out = Vec::new();
    for (place, value) in tokens(event) {
        for (i, e, r) in &earlier {
            let recorded_text = format!(
                "{}\n{}",
                r.response.headers.join("\n"),
                r.response
                    .body
                    .as_ref()
                    .and_then(|b| b.as_text())
                    .unwrap_or("")
            );
            let Some(at) = recorded_text.find(&value) else {
                continue;
            };
            let run_text = format!(
                "{}\n{}",
                e["responseHeaders"].as_str().unwrap_or(""),
                e["responseBody"].as_str().unwrap_or("")
            );
            if e["detailDropped"] == true || run_text.contains(&value) {
                break; // Returned in this run as well (or unknown): not stale.
            }
            let mut found = json!({"value":short(&value, 200),"sentAs":place,"recordedIn":{"index":i,"name":e["name"],"rec":r.id,"snippet":snippet(&recorded_text, at, value.len())}});
            for (k, place) in ["sourceFile", "sourceFilePath", "sourcePath"]
                .iter()
                .map(|k| (*k, &e[*k]))
            {
                if !place.is_null() {
                    found["recordedIn"][k] = place.clone();
                }
            }
            // Where the run's response has the same text just before it, show what is there now.
            let prefix: Vec<char> = recorded_text[..at].chars().collect();
            for n in [32, 20, 12, 6] {
                if prefix.len() < n {
                    continue;
                }
                let anchor: String = prefix[prefix.len() - n..].iter().collect();
                if let Some(p) = run_text.find(&anchor) {
                    let start = p + anchor.len();
                    let end = run_text[start..]
                        .find(|c: char| {
                            matches!(c, '"' | '\'' | '&' | ';' | '<' | ',' | '\n' | ' ')
                        })
                        .map_or(run_text.len().min(start + 200), |e| start + e);
                    found["runValue"] = run_text[start..end].into();
                    break;
                }
            }
            out.push(found);
            break;
        }
        if out.len() == 10 {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slim_event_drops_a_browser_transactions_screenshot() {
        let event = json!({"type": "sample", "kind": "transaction", "name": "Checkout", "ok": true,
            "screenshot": {"mimeType": "image/jpeg", "width": 1280, "height": 720, "size": 3, "base64": "AAAA"}});
        let slim = slim(&event);
        assert!(slim.get("screenshot").is_none());
        assert_eq!(slim["detailDropped"], true);
        assert_eq!(slim["name"], "Checkout");
    }
}
